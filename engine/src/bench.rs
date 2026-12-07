// SPDX-License-Identifier: Apache-2.0
//! Recipes put to the test: each recipe of a job is run on the job's test boards, measured, held
//! to what it promises, and set against the best result so far on each board.
//!
//! A recipe is a shell script on `$BOARD` (see `recipes/README.md`). A job is a kind of work with
//! its own test boards (`recipes/jobs/JOB.targets`): every recipe of the job meets the same boards,
//! so their figures can be compared. The best result so far on each board is the job's record
//! (`recipes/jobs/JOB.record.json`); a recipe is better, the same or worse than the record by the
//! order that matters: links left open, rule errors, other nets' copper touched, copper that was
//! there taken up, then copper used
//! (track length, a via counted as 2 mm), then time.

use crate::board::Board;
use crate::json::Json;
use crate::{changes, drc, kicad};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

/// One test board: how it is made, and what is done to it before the recipe.
#[derive(Clone, Debug)]
pub struct Target {
    pub name: String,
    pub synth: Vec<String>,
    pub setup: Vec<Vec<String>>,
}

/// What a recipe left on one board.
#[derive(Clone, Debug, Default)]
pub struct Score {
    pub open: usize,
    pub errors: usize,
    /// Nets that had all their links before the recipe and whose copper it changed.
    pub others: usize,
    /// Pieces of copper that were on the board and are gone: work taken up rather than built on.
    pub taken: usize,
    /// For a recipe that lays an impedance line (`# line: NET`): mm of it over broken ground, and
    /// its longest stretch without a ground via beside it.
    pub line_broken: f64,
    pub line_bare: f64,
    pub mm: f64,
    pub vias: usize,
    pub seconds: f64,
    /// The recipe ended with an error (exit 2 or worse).
    pub broke: bool,
}

impl Score {
    /// Copper used, a via counted as 2 mm of track.
    pub fn copper(&self) -> f64 {
        self.mm + 2.0 * self.vias as f64
    }

    /// Better (-1), the same (0) or worse (1) than `o`, by the order that matters. Copper within
    /// half a percent is the same, and time unless it doubles and differs by a second.
    pub fn against(&self, o: &Score) -> i32 {
        let ord = |a: usize, b: usize| (a as i64 - b as i64).signum() as i32;
        for c in [ord(self.broke as usize, o.broke as usize), ord(self.open, o.open), ord(self.errors, o.errors)] {
            if c != 0 {
                return c;
            }
        }
        // The line's ground: a tenth of a millimetre either way is the same.
        for (a, b) in [(self.line_broken, o.line_broken), (self.line_bare, o.line_bare)] {
            if (a - b).abs() > 0.1 {
                return if a < b { -1 } else { 1 };
            }
        }
        for c in [ord(self.others, o.others), ord(self.taken, o.taken)] {
            if c != 0 {
                return c;
            }
        }
        let (a, b) = (self.copper(), o.copper());
        if (a - b).abs() > 0.005 * b.max(1.0) {
            return if a < b { -1 } else { 1 };
        }
        // Time differs between machines and with what else they do: only twice as fast or slow, and by a
        // second or more, counts.
        let (fast, slow) = (self.seconds.min(o.seconds), self.seconds.max(o.seconds));
        if slow > 2.0 * fast && slow - fast > 1.0 {
            return if self.seconds < o.seconds { -1 } else { 1 };
        }
        0
    }

    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("open", self.open.into()),
            ("errors", self.errors.into()),
            ("others", self.others.into()),
            ("taken", self.taken.into()),
            ("line_broken", ((self.line_broken * 10.0).round() / 10.0).into()),
            ("line_bare", ((self.line_bare * 10.0).round() / 10.0).into()),
            ("mm", ((self.mm * 10.0).round() / 10.0).into()),
            ("vias", self.vias.into()),
            ("seconds", ((self.seconds * 10.0).round() / 10.0).into()),
            ("broke", self.broke.into()),
        ])
    }

    pub fn from_json(j: &Json) -> Option<Score> {
        let n = |k: &str| j.get(k).and_then(|v| v.as_f64());
        Some(Score {
            open: n("open")? as usize,
            errors: n("errors")? as usize,
            others: n("others").unwrap_or(0.0) as usize,
            taken: n("taken").unwrap_or(0.0) as usize,
            line_broken: n("line_broken").unwrap_or(0.0),
            line_bare: n("line_bare").unwrap_or(0.0),
            mm: n("mm")?,
            vias: n("vias")? as usize,
            seconds: n("seconds").unwrap_or(0.0),
            broke: matches!(j.get("broke"), Some(Json::Bool(true))),
        })
    }
}

/// A recipe as its first lines describe it.
#[derive(Clone, Debug)]
pub struct Recipe {
    pub name: String,
    pub dir: PathBuf,
    pub job: String,
    /// What the board must be after it: `open N`, `errors N`, `new-errors N`, `same-copper-except open`,
    /// `line-broken MM`.
    pub expect: Vec<(String, String)>,
    /// The impedance line it lays, measured after it (`# line: NET`).
    pub line: Option<String>,
}

fn header(text: &str, key: &str) -> Vec<String> {
    text.lines().filter_map(|l| l.strip_prefix(&format!("# {key}: "))).map(|v| v.split("  ").next().unwrap_or("").trim().to_string()).collect()
}

/// Every recipe under `dir` (one folder each, with a recipe.sh).
pub fn recipes(dir: &Path) -> Result<Vec<Recipe>, String> {
    let mut out = Vec::new();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.join("recipe.sh").is_file()).collect();
    entries.sort();
    for d in entries {
        let text = std::fs::read_to_string(d.join("recipe.sh")).map_err(|e| e.to_string())?;
        let name = d.file_name().unwrap().to_string_lossy().to_string();
        let job = header(&text, "job").into_iter().next().unwrap_or_else(|| name.clone());
        let expect = header(&text, "expect")
            .iter()
            .flat_map(|l| l.split(',').map(|e| e.trim().to_string()).collect::<Vec<_>>())
            .filter(|e| !e.is_empty())
            .map(|e| match e.split_once(' ') {
                Some((k, v)) => (k.to_string(), v.trim().to_string()),
                None => (e, String::new()),
            })
            .collect();
        let line = header(&text, "line").into_iter().next();
        out.push(Recipe { name, dir: d, job, expect, line });
    }
    Ok(out)
}

/// The test boards of a job: `recipes/jobs/JOB.targets`, a board a line, `name: synth ARGS ; setup
/// COMMAND ; setup COMMAND`. Blank lines and lines starting with # are left out.
pub fn targets(dir: &Path, job: &str) -> Result<Vec<Target>, String> {
    let f = dir.join("jobs").join(format!("{job}.targets"));
    let text = std::fs::read_to_string(&f).map_err(|e| format!("{}: {e} (every job needs its test boards)", f.display()))?;
    let mut out = Vec::new();
    for line in text.lines().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (name, rest) = line.split_once(':').ok_or_else(|| format!("{}: '{line}': name: synth … ; setup …", f.display()))?;
        let mut parts = rest.split(';').map(|p| p.trim());
        let synth = parts.next().unwrap_or("").strip_prefix("synth").ok_or_else(|| format!("{}: '{line}': the board is made by synth", f.display()))?;
        out.push(Target {
            name: name.trim().to_string(),
            synth: synth.split_whitespace().map(String::from).collect(),
            setup: parts.filter(|p| !p.is_empty()).map(|p| p.split_whitespace().map(String::from).collect()).collect(),
        });
    }
    Ok(out)
}

fn open_nets(b: &Board) -> BTreeSet<String> {
    drc::check(b).unconnected.iter().map(|u| b.net_name(u.0).to_string()).collect()
}

/// Run one recipe on one test board in a workspace of its own, and measure what it left.
pub fn run(exe: &Path, r: &Recipe, t: &Target) -> Result<(Score, Vec<String>), String> {
    let tmp = std::env::temp_dir().join(format!("pcbcraft-bench-{}-{}-{}", std::process::id(), r.name, t.name));
    let _ = std::fs::remove_dir_all(&tmp);
    let src = tmp.join("src");
    std::fs::create_dir_all(&src).map_err(|e| e.to_string())?;
    let home = tmp.join("home");
    let pc = |args: &[String]| -> Result<i32, String> {
        let o = Command::new(exe).args(args).env("PCBCRAFT_HOME", &home).env(crate::service::NO_DAEMON_ENV, "1").output().map_err(|e| e.to_string())?;
        Ok(o.status.code().unwrap_or(3))
    };
    let mut synth = vec!["synth".to_string(), "-o".into(), src.join("board.kicad_pcb").to_string_lossy().to_string()];
    synth.extend(t.synth.iter().cloned());
    if pc(&synth)? > 1 {
        return Err(format!("{}: synth {} failed", t.name, t.synth.join(" ")));
    }
    if pc(&["adopt".into(), src.to_string_lossy().to_string(), "--name".into(), "bench".into()])? > 1 {
        return Err(format!("{}: adopt failed", t.name));
    }
    for s in &t.setup {
        let args: Vec<String> = s.iter().map(|w| if w == "$BOARD" || w == "\"$BOARD\"" { "bench".to_string() } else { w.clone() }).collect();
        if pc(&args)? > 1 {
            return Err(format!("{}: setup '{}' failed", t.name, s.join(" ")));
        }
    }
    let board = home.join("bench").join("kicad").join("board.kicad_pcb");
    let (before, _) = kicad::load(&board)?;
    let open_before = open_nets(&before);
    let rb = drc::check(&before);
    let errors_before = rb.count("clearance") + rb.count("edge") + rb.count("courtyard") + rb.count("keepout");
    let path = format!("{}:{}", exe.parent().unwrap_or(Path::new(".")).display(), std::env::var("PATH").unwrap_or_default());
    // The check that KiCad loads what a command wrote costs each command the same and says nothing
    // of the recipe: it is left out of the time. The board is loaded and checked here afterwards.
    let t0 = Instant::now();
    let o = Command::new("sh").arg(r.dir.join("recipe.sh")).env("BOARD", "bench").env("PCBCRAFT_HOME", &home).env("PATH", path).env(crate::service::NO_DAEMON_ENV, "1").env("PCBCRAFT_NO_KICAD_CHECK", "1").output().map_err(|e| format!("sh: {e}"))?;
    let seconds = t0.elapsed().as_secs_f64();
    let (after, _) = kicad::load(&board)?;
    let rep = drc::check(&after);
    let c = changes::between(&before, &after);
    let others = c.nets.iter().filter(|n| !open_before.contains(&n.name)).count();
    let score = Score {
        open: rep.unconnected.iter().map(|u| u.1).sum(),
        errors: rep.count("clearance") + rep.count("edge") + rep.count("courtyard") + rep.count("keepout"),
        others,
        taken: c.nets.iter().map(|n| n.removed).sum(),
        line_broken: 0.0,
        line_bare: 0.0,
        mm: after.track_length(),
        vias: after.vias.len(),
        seconds,
        broke: !o.status.success(),
    };
    let mut score = score;
    if let Some(l) = &r.line {
        let net = after.net_id(l).or_else(|| after.net_id(&format!("/{l}")));
        let ground = after.net_id("GND").or_else(|| after.net_id("/GND"));
        if let (Some(n), Some(g)) = (net, ground) {
            let lr = crate::lines::report(&after, n, g, None, 1.0);
            score.line_broken = lr.broken;
            score.line_bare = lr.longest_bare;
        }
    }
    // What it promised.
    let mut unmet = Vec::new();
    if score.broke {
        let tail: Vec<String> = String::from_utf8_lossy(&o.stderr).lines().rev().take(3).map(String::from).collect();
        unmet.push(format!("the recipe stopped with an error: {}", tail.into_iter().rev().collect::<Vec<_>>().join(" / ")));
    }
    for (k, v) in &r.expect {
        let n: usize = v.parse().unwrap_or(0);
        match k.as_str() {
            "open" if score.open > n => unmet.push(format!("open {} > {n}", score.open)),
            "errors" if score.errors > n => unmet.push(format!("errors {} > {n}", score.errors)),
            "new-errors" if score.errors > errors_before + n => unmet.push(format!("errors {} where the board had {errors_before}", score.errors)),
            "same-copper-except" => {
                let allowed: BTreeSet<String> = if v == "open" { open_before.clone() } else { v.split([' ', ';']).map(String::from).collect() };
                let touched: Vec<&str> = c.nets.iter().map(|n| n.name.as_str()).filter(|n| !allowed.contains(*n) && !allowed.contains(n.trim_start_matches('/'))).collect();
                if !touched.is_empty() {
                    unmet.push(format!("copper of {} changed", touched.join(" ")));
                }
            }
            "line-broken" => {
                let mm: f64 = v.parse().unwrap_or(0.0);
                if score.line_broken > mm + 1e-6 {
                    unmet.push(format!("the line has no whole ground under {:.1} mm", score.line_broken));
                }
            }
            "open" | "errors" | "new-errors" => {}
            other => unmet.push(format!("unknown expectation '{other}'")),
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    Ok((score, unmet))
}

/// The best result so far on each test board of a job: target name -> (recipe, score).
pub fn record(dir: &Path, job: &str) -> Vec<(String, String, Score)> {
    let f = dir.join("jobs").join(format!("{job}.record.json"));
    let Ok(text) = std::fs::read_to_string(&f) else { return Vec::new() };
    let Ok(Json::Arr(rows)) = Json::parse(&text) else { return Vec::new() };
    rows.iter()
        .filter_map(|r| Some((r.get("target")?.as_str()?.to_string(), r.get("recipe")?.as_str()?.to_string(), Score::from_json(r.get("score")?)?)))
        .collect()
}

pub fn write_record(dir: &Path, job: &str, rows: &[(String, String, Score)]) -> Result<(), String> {
    let f = dir.join("jobs").join(format!("{job}.record.json"));
    let j = Json::Arr(rows.iter().map(|(t, r, s)| Json::obj(vec![("target", t.as_str().into()), ("recipe", r.as_str().into()), ("score", s.to_json())])).collect());
    std::fs::write(&f, j.pretty() + "\n").map_err(|e| format!("{}: {e}", f.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(open: usize, errors: usize, others: usize, taken: usize, mm: f64, vias: usize, seconds: f64) -> Score {
        Score { open, errors, others, taken, line_broken: 0.0, line_bare: 0.0, mm, vias, seconds, broke: false }
    }

    #[test]
    fn what_matters_first_decides() {
        let base = s(0, 0, 0, 0, 1000.0, 50, 1.0);
        // Fewer links open wins whatever the copper.
        assert_eq!(s(0, 0, 0, 0, 2000.0, 90, 9.0).against(&s(1, 0, 0, 0, 500.0, 10, 0.1)), -1);
        // Touching other nets or taking up copper loses to a recipe that does not.
        assert_eq!(s(0, 0, 1, 0, 900.0, 40, 1.0).against(&base), 1);
        assert_eq!(s(0, 0, 0, 39, 990.0, 50, 1.0).against(&base), 1);
        // Copper within half a percent, and time short of double and a second, are the same.
        assert_eq!(s(0, 0, 0, 0, 1004.0, 50, 1.1).against(&base), 0);
        assert_eq!(s(0, 0, 0, 0, 1000.0, 50, 1.8).against(&base), 0);
        assert_eq!(s(0, 0, 0, 0, 1000.0, 50, 3.0).against(&base), 1);
        assert_eq!(s(0, 0, 0, 0, 980.0, 50, 1.0).against(&base), -1);
        let mut broke = base.clone();
        broke.broke = true;
        assert_eq!(broke.against(&s(9, 9, 9, 9, 9999.0, 999, 99.0)), 1);
    }

    #[test]
    fn test_boards_are_read_from_their_lines() {
        let dir = std::env::temp_dir().join(format!("pcbcraft-bench-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("jobs")).unwrap();
        std::fs::write(dir.join("jobs/j.targets"), "# a comment\n\nsmall: synth --parts 20 --seed 1 ; route $BOARD --quiet ; move $BOARD U1 --by 0,0 --no-route\n").unwrap();
        let t = targets(&dir, "j").unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].synth, vec!["--parts", "20", "--seed", "1"]);
        assert_eq!(t[0].setup.len(), 2);
        assert_eq!(t[0].setup[1][0], "move");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
