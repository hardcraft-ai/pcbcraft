// SPDX-License-Identifier: Apache-2.0
//! Board project: a directory under git where every result is a restore point.
//!
//! A restore point is a commit of the board file together with one line in `pcbcraft-log.jsonl`
//! that says which stage made it, with which parameters, and how the result measures up. Going
//! back to a point brings its board file back and records that as a new point, so history only
//! grows. Only the board, the log and the settings are committed; other files in the repository
//! are left alone.
//!
//! All of this happens only inside the workspace (see `workspace`): a board anywhere else is not
//! PCBCraft's to keep history of. Branches of the repository hold different takes on one board:
//! another layout, another outline. Leaving a branch commits everything as it stands, so nothing
//! is lost by looking at another.

use crate::board::Board;
use crate::drc;
use crate::json::Json;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const LOG_FILE: &str = "pcbcraft-log.jsonl";
/// Where restore points that were not saved to the board file are kept, and the name the board
/// has in them.
const DRAFT_REF: &str = "refs/pcbcraft/points";
const DRAFT_FILE: &str = "board.kicad_pcb";

#[derive(Clone, Debug)]
pub struct Point {
    pub id: usize,
    pub time: String,
    pub stage: String,
    pub note: String,
    pub params: Json,
    pub metrics: Json,
    /// The command line that made it (without the program's name), when it came from the
    /// pcbcraft command: what `session` writes out to be run again.
    pub cmd: Vec<String>,
}

/// The command line of this run, set by the pcbcraft command; the app leaves it empty.
static COMMAND: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Set by the pcbcraft command at start, and by `try --keep` to the command it tried.
pub fn set_command(argv: Vec<String>) {
    if let Ok(mut c) = COMMAND.lock() {
        *c = argv;
    }
}

fn command() -> Vec<String> {
    COMMAND.lock().map(|c| c.clone()).unwrap_or_default()
}

impl Point {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("id", self.id.into()),
            ("time", self.time.clone().into()),
            ("stage", self.stage.clone().into()),
            ("note", self.note.clone().into()),
            ("params", self.params.clone()),
            ("metrics", self.metrics.clone()),
            ("cmd", Json::Arr(self.cmd.iter().map(|a| a.as_str().into()).collect())),
        ])
    }

    fn from_json(j: &Json) -> Option<Point> {
        Some(Point {
            id: j.get("id")?.as_f64()? as usize,
            time: j.get("time")?.as_str()?.to_string(),
            stage: j.get("stage")?.as_str()?.to_string(),
            note: j.get("note").and_then(|n| n.as_str()).unwrap_or("").to_string(),
            params: j.get("params").cloned().unwrap_or(Json::Null),
            metrics: j.get("metrics").cloned().unwrap_or(Json::Null),
            cmd: match j.get("cmd") {
                Some(Json::Arr(v)) => v.iter().filter_map(|a| a.as_str().map(String::from)).collect(),
                _ => Vec::new(),
            },
        })
    }
}

pub struct Project {
    pub dir: PathBuf,
    pub board_file: PathBuf,
}

/// What `Project::reset` does to the branch: brings it to `upstream`, dropping `points` restore
/// points and `commits` other commits not on the remote and `changed` files not committed, and
/// taking in `behind` commits from the remote.
#[derive(Debug, Clone)]
pub struct ResetPlan {
    pub branch: String,
    pub upstream: String,
    pub points: usize,
    pub commits: usize,
    pub changed: usize,
    pub behind: usize,
}

impl ResetPlan {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("branch", self.branch.as_str().into()),
            ("upstream", self.upstream.as_str().into()),
            ("points", self.points.into()),
            ("commits", self.commits.into()),
            ("changed", self.changed.into()),
            ("behind", self.behind.into()),
        ])
    }

    /// One line: what goes and what comes.
    pub fn describe(&self) -> String {
        let mut goes = Vec::new();
        if self.points > 0 {
            goes.push(format!("{} restore point(s)", self.points));
        }
        if self.commits > 0 {
            goes.push(format!("{} other commit(s) not on the remote", self.commits));
        }
        if self.changed > 0 {
            goes.push(format!("{} file(s) changed and not committed", self.changed));
        }
        let goes = if goes.is_empty() { "nothing of its own goes".to_string() } else { format!("{} go", goes.join(", ")) };
        let comes = if self.behind > 0 { format!(", {} commit(s) come from the remote", self.behind) } else { String::new() };
        format!("{} to {}: {goes}{comes}", self.branch, self.upstream)
    }
}

impl Project {
    /// The project of a board file is the directory the file lives in.
    pub fn of(board_file: &Path) -> Project {
        let abs = std::fs::canonicalize(board_file).unwrap_or_else(|_| board_file.to_path_buf());
        Project { dir: abs.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from(".")), board_file: abs }
    }

    fn git(&self, args: &[&str]) -> Result<String, String> {
        Ok(String::from_utf8_lossy(&self.git_raw(args, None)?).trim().to_string())
    }

    /// Git with bytes in and bytes out, nothing trimmed.
    fn git_raw(&self, args: &[&str], stdin: Option<&[u8]>) -> Result<Vec<u8>, String> {
        use std::io::Write;
        use std::process::Stdio;
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(&self.dir).args(args);
        cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| format!("git: {e}"))?;
        if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
            let data = data.to_vec();
            std::thread::spawn(move || {
                let _ = pipe.write_all(&data);
            });
        }
        let out = child.wait_with_output().map_err(|e| format!("git: {e}"))?;
        if !out.status.success() {
            return Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(out.stdout)
    }

    pub fn is_repo(&self) -> bool {
        self.git(&["rev-parse", "--is-inside-work-tree"]).map(|s| s == "true").unwrap_or(false)
    }

    /// Make the directory a git repository when it is not inside one yet. Refused outside the
    /// workspace: there PCBCraft neither starts a repository nor commits to one it finds.
    pub fn ensure_repo(&self) -> Result<(), String> {
        crate::workspace::guard(&self.dir)?;
        if self.is_repo() {
            // A project that came here some other way than by being taken in (cloned, or made
            // on another machine) still needs somebody to commit as.
            if crate::workspace::holds(&self.dir) {
                crate::workspace::ensure_identity(&self.dir)?;
            }
            return Ok(());
        }
        // A folder of the person's own is not made a repository behind their back.
        if !crate::workspace::holds(&self.dir) {
            return Err(format!("{} is in no git repository: the restore points are kept in one (git init there)", self.dir.display()));
        }
        self.git(&["init", "-q", "-b", "main"])?;
        crate::workspace::ensure_identity(&self.dir)?;
        let ignore = self.dir.join(".gitignore");
        if !ignore.exists() {
            let _ = std::fs::write(&ignore, crate::workspace::IGNORE);
            self.git(&["add", ".gitignore"])?;
        }
        Ok(())
    }

    /// The number of the next restore point: one more than any the repository has seen, on
    /// whichever branch, so that a number names one point for good.
    fn next_id(&self, points: &[Point]) -> usize {
        let logged = points.iter().map(|p| p.id).max().unwrap_or(0);
        let committed = self
            .git(&["log", "--all", "--format=%b", "--grep", "^PCBCraft-Point: "])
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.strip_prefix("PCBCraft-Point: ").and_then(|n| n.trim().parse::<usize>().ok()))
            .max()
            .unwrap_or(0);
        logged.max(committed) + 1
    }

    /// Worked on in place, outside the workspace (`pcbcraft serve --here`): the folder and its
    /// branches are the person's own, so the restore points go on a line of commits of the board's
    /// own beside the branches, and their list into the repository's git folder.
    pub fn here(&self) -> bool {
        !crate::workspace::holds(&self.dir) && crate::workspace::in_place(&self.dir)
    }

    fn stem(&self) -> String {
        self.board_file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "board".into())
    }

    fn draft_ref(&self) -> String {
        if self.here() {
            let name: String = self.stem().chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
            format!("refs/pcbcraft/here/{name}")
        } else {
            DRAFT_REF.to_string()
        }
    }

    fn log_path(&self) -> PathBuf {
        if self.here() {
            if let Ok(git) = self.git(&["rev-parse", "--absolute-git-dir"]) {
                return Path::new(&git).join("pcbcraft").join(format!("{}.jsonl", self.stem()));
            }
        }
        self.dir.join(LOG_FILE)
    }

    pub fn points(&self) -> Vec<Point> {
        let txt = std::fs::read_to_string(self.log_path()).unwrap_or_default();
        txt.lines().filter_map(|l| Json::parse(l).ok()).filter_map(|j| Point::from_json(&j)).collect()
    }

    /// Record the board file as it is now as a new restore point.
    pub fn save_point(&self, stage: &str, note: &str, params: Json, metrics: Json) -> Result<Point, String> {
        self.ensure_repo()?;
        if self.here() {
            // In place the person's branch is not committed to: the board as written, beside it.
            let text = std::fs::read_to_string(&self.board_file).map_err(|e| format!("{}: {e}", self.board_file.display()))?;
            return self.side_point(stage, note, params, metrics, &text, true);
        }
        let mut points = self.points();
        let id = self.next_id(&points);
        let point = Point { id, time: now_iso(), stage: stage.to_string(), note: note.to_string(), params, metrics, cmd: command() };
        points.push(point.clone());
        let log: String = points.iter().map(|p| p.to_json().write() + "\n").collect();
        std::fs::write(self.log_path(), log).map_err(|e| format!("{}: {e}", self.log_path().display()))?;

        let board = self.board_file.to_string_lossy().to_string();
        let mut files = vec![board.clone(), LOG_FILE.to_string()];
        // The project file carries the design rules the result was made with, and a fixture's
        // pin map says what its probes touch.
        for ext in ["kicad_pro", "kicad_dru", "kicad_sch", "pins.json"] {
            let f = self.board_file.with_extension(ext);
            if f.exists() {
                files.push(f.to_string_lossy().to_string());
            }
        }
        // The schematic's other sheets, and the project's JSON files git already keeps (classes,
        // measuring points: an update carries renamed nets into them), go with the board.
        let dir = self.board_file.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let mut beside: Vec<PathBuf> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default();
        beside.sort();
        for f in beside {
            let s = f.to_string_lossy().to_string();
            if files.contains(&s) {
                continue;
            }
            let sheet = f.extension().is_some_and(|x| x == "kicad_sch");
            let kept = f.extension().is_some_and(|x| x == "json") && self.git(&["ls-files", "--", &s]).is_ok_and(|o| !o.trim().is_empty());
            if sheet || kept {
                files.push(s);
            }
        }
        let mut add = vec!["add", "--"];
        add.extend(files.iter().map(|s| s.as_str()));
        self.git(&add)?;
        let m = &point.metrics;
        let n = |k: &str| m.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
        let subject = format!(
            "pcbcraft #{id} {stage}: {} open, {} errors, {:.0} mm, {} vias{}",
            n("unconnected_links"),
            n("clearance") + n("edge") + n("courtyard"),
            n("track_mm"),
            n("vias"),
            if note.is_empty() { String::new() } else { format!(" ({note})") }
        );
        let trailer = format!("PCBCraft-Point: {id}");
        let mut commit = vec!["commit", "-q", "--allow-empty", "-m", subject.as_str(), "-m", trailer.as_str(), "--"];
        commit.extend(files.iter().map(|s| s.as_str()));
        self.git(&commit)?;
        Ok(point)
    }

    /// Whether the board, or the project and rules files beside it, differ from what the last
    /// commit holds: edited outside PCBCraft since, or never recorded.
    pub fn changed_outside(&self) -> bool {
        if !self.is_repo() {
            return false;
        }
        let mut args = vec!["status".to_string(), "--porcelain".to_string(), "--".to_string(), self.board_file.to_string_lossy().to_string()];
        args.extend(["kicad_pro", "kicad_dru"].iter().map(|e| self.board_file.with_extension(e).to_string_lossy().to_string()));
        let args: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        self.git(&args).map(|s| !s.is_empty()).unwrap_or(false)
    }

    /// A file of the project as the last commit holds it. None: it was not there, or there is
    /// no commit yet.
    pub fn last_text(&self, file: &Path) -> Option<String> {
        let prefix = self.git(&["rev-parse", "--show-prefix"]).ok()?;
        let name = file.file_name()?.to_string_lossy().to_string();
        String::from_utf8(self.git_raw(&["show", &format!("HEAD:{prefix}{name}")], None).ok()?).ok()
    }

    /// Record one more file of the project, as it is now.
    pub fn commit_file(&self, file: &Path, subject: &str) -> Result<(), String> {
        self.ensure_repo()?;
        if self.here() {
            // Written, left for the person to commit with their own work.
            return Ok(());
        }
        let f = file.to_string_lossy().to_string();
        self.git(&["add", "--", &f])?;
        if self.git(&["status", "--porcelain", "--", &f])?.is_empty() {
            return Ok(());
        }
        self.git(&["commit", "-q", "-m", subject, "--", &f]).map(|_| ())
    }

    /// Call before the board file is written over. What is in the file now, when no restore
    /// point holds it yet (a board never touched by PCBCraft, or edited by hand since), becomes a
    /// point first: nothing a person made is lost to a run that went wrong.
    pub fn keep_before_change(&self) -> Result<Option<Point>, String> {
        if !self.board_file.exists() {
            return Ok(None);
        }
        self.ensure_repo()?;
        let board = self.board_file.to_string_lossy().to_string();
        if self.here() {
            // In place: what the last point holds, not what the person's branch holds.
            let now = std::fs::read_to_string(&self.board_file).unwrap_or_default();
            if self.points().last().and_then(|p| self.point_text(p.id).ok()).is_some_and(|t| t == now) {
                return Ok(None);
            }
        } else if self.git(&["status", "--porcelain", "--", &board])?.is_empty() {
            return Ok(None);
        }
        let (b, _) = crate::kicad::load(&self.board_file)?;
        let rep = drc::check_poured(&b);
        self.save_point("before", "the board as it was before PCBCraft changed it", Json::Null, characterize(&b, &rep)).map(Some)
    }

    /// Record a result as a restore point without touching the board file. The board goes into
    /// git as it is given here, on a line of commits of its own (`refs/pcbcraft/points`), outside
    /// the branches: the file on disk stays the person's until they save.
    pub fn save_draft(&self, stage: &str, note: &str, params: Json, metrics: Json, board_text: &str) -> Result<Point, String> {
        self.side_point(stage, note, params, metrics, board_text, false)
    }

    /// A restore point on the line beside the branches; `saved`: the board file holds it too.
    fn side_point(&self, stage: &str, note: &str, params: Json, metrics: Json, board_text: &str, saved: bool) -> Result<Point, String> {
        self.ensure_repo()?;
        let mut points = self.points();
        let id = self.next_id(&points);
        let point = Point { id, time: now_iso(), stage: stage.to_string(), note: note.to_string(), params, metrics, cmd: command() };
        let blob = String::from_utf8_lossy(&self.git_raw(&["hash-object", "-w", "--stdin"], Some(board_text.as_bytes()))?).trim().to_string();
        let tree = String::from_utf8_lossy(&self.git_raw(&["mktree"], Some(format!("100644 blob {blob}\t{DRAFT_FILE}\n").as_bytes()))?).trim().to_string();
        let n = |k: &str| point.metrics.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
        let subject = format!("pcbcraft #{id} {stage}: {} open, {:.0} mm, {} vias{}", n("unconnected_links"), n("track_mm"), n("vias"), if saved { "" } else { " (not saved to the board file)" });
        let trailer = format!("PCBCraft-Point: {id}");
        let mut args = vec!["commit-tree", tree.as_str(), "-m", subject.as_str(), "-m", trailer.as_str()];
        let draft_ref = self.draft_ref();
        let parent = self.git(&["rev-parse", "-q", "--verify", &draft_ref]).ok().filter(|p| !p.is_empty());
        if let Some(p) = &parent {
            args.extend(["-p", p.as_str()]);
        }
        let commit = self.git(&args)?;
        self.git(&["update-ref", &draft_ref, &commit])?;
        points.push(point.clone());
        let log: String = points.iter().map(|p| p.to_json().write() + "\n").collect();
        if let Some(dir) = self.log_path().parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        std::fs::write(self.log_path(), log).map_err(|e| format!("{}: {e}", self.log_path().display()))?;
        Ok(point)
    }

    /// The board of a restore point, as text.
    pub fn point_text(&self, id: usize) -> Result<String, String> {
        let hash = self.commit_of(id)?;
        let draft = self.git_raw(&["show", &format!("{hash}:{DRAFT_FILE}")], None);
        let bytes = match draft {
            Ok(b) => b,
            Err(_) => {
                // A point saved with the board file: the file is where it lies in the repository.
                let prefix = self.git(&["rev-parse", "--show-prefix"])?;
                let name = self.board_file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                self.git_raw(&["show", &format!("{hash}:{prefix}{name}")], None)?
            }
        };
        String::from_utf8(bytes).map_err(|_| "the restore point does not hold a board".to_string())
    }

    fn commit_of(&self, id: usize) -> Result<String, String> {
        let pat = format!("^PCBCraft-Point: {id}$");
        let h = self.git(&["log", "--all", "--format=%H", "-n", "1", "--grep", &pat])?;
        if h.is_empty() {
            return Err(format!("no restore point #{id} in the git history"));
        }
        Ok(h)
    }

    /// Bring back the board file of a restore point. The return itself becomes a new point.
    pub fn restore(&self, id: usize) -> Result<Point, String> {
        let old = self.points().into_iter().find(|p| p.id == id).ok_or_else(|| format!("no restore point #{id}"))?;
        let text = self.point_text(id)?;
        crate::changes::not_open(&self.board_file)?;
        self.keep_before_change()?;
        std::fs::write(&self.board_file, text).map_err(|e| format!("{}: {e}", self.board_file.display()))?;
        self.save_point("restore", &format!("back to #{id} {}", old.stage), old.params.clone(), old.metrics.clone())
    }

    /// Back to the board as it was taken in: the board, project and rules files of the first
    /// commit, and an empty list of restore points. The git history keeps every point there was.
    pub fn start_over(&self) -> Result<(), String> {
        crate::workspace::guard(&self.dir)?;
        if self.here() {
            return Err("the board is worked on in place: go back to one of its restore points instead".into());
        }
        let first = self.git(&["rev-list", "--max-parents=0", "HEAD"])?;
        let first = first.lines().last().ok_or("the project has no history to start over from")?.to_string();
        let prefix = self.git(&["rev-parse", "--show-prefix"])?;
        let mut files = vec![LOG_FILE.to_string()];
        for ext in ["kicad_pcb", "kicad_pro", "kicad_dru"] {
            let f = self.board_file.with_extension(ext);
            let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            match self.git_raw(&["show", &format!("{first}:{prefix}{name}")], None) {
                Ok(bytes) => std::fs::write(&f, bytes).map_err(|e| format!("{}: {e}", f.display()))?,
                // Rules written later than the taking in go: the board had none then.
                Err(_) if ext == "kicad_dru" && f.exists() => std::fs::remove_file(&f).map_err(|e| format!("{}: {e}", f.display()))?,
                Err(_) => continue,
            }
            files.push(f.to_string_lossy().to_string());
        }
        std::fs::write(self.log_path(), "").map_err(|e| format!("{}: {e}", self.log_path().display()))?;
        let mut add = vec!["add", "-A", "--"];
        add.extend(files.iter().map(|s| s.as_str()));
        self.git(&add)?;
        let mut commit = vec!["commit", "-q", "--allow-empty", "-m", "pcbcraft start over: the board as it was taken in, no restore points", "--"];
        commit.extend(files.iter().map(|s| s.as_str()));
        self.git(&commit)?;
        Ok(())
    }

    /// What `reset` would do: the branch it brings in line with its remote, and what goes.
    /// Fetches from the remote first, so that "behind" is what is there now.
    pub fn reset_plan(&self) -> Result<ResetPlan, String> {
        crate::workspace::guard(&self.dir)?;
        if self.here() {
            return Err("the board is worked on in place, in a repository of your own: reset is for projects of the workspace".into());
        }
        if !self.is_repo() {
            return Err(format!("{} is in no git repository", self.dir.display()));
        }
        let branch = self.branch().map_err(|_| "the project is on no branch (a detached HEAD): switch to one first".to_string())?;
        // The branch's upstream, or the remote's branch of the same name.
        let upstream = match self.git(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]) {
            Ok(u) if !u.is_empty() => u,
            _ => {
                let remotes = self.git(&["remote"]).unwrap_or_default();
                let remote = if remotes.lines().any(|r| r == "origin") { "origin".to_string() } else { remotes.lines().next().unwrap_or("").to_string() };
                if remote.is_empty() {
                    return Err("the project has no remote repository: there is nothing to bring it in line with (pcbcraft home --remote sets one for new projects; git remote add origin URL for this one)".into());
                }
                format!("{remote}/{branch}")
            }
        };
        let remote = upstream.split('/').next().unwrap_or("origin").to_string();
        self.git(&["fetch", "-q", &remote]).map_err(|e| format!("could not fetch from {remote}: {e}"))?;
        if self.git(&["rev-parse", "-q", "--verify", &format!("refs/remotes/{upstream}")]).map(|h| h.is_empty()).unwrap_or(true) {
            return Err(format!("{upstream} is not on the remote: the branch was never pushed, so there is no state of the remote to bring it to"));
        }
        let count = |range: &str, grep: bool| -> usize {
            let mut args = vec!["rev-list", "--count", range];
            if grep {
                args.extend(["--grep", "^PCBCraft-Point: "]);
            }
            self.git(&args).ok().and_then(|n| n.parse().ok()).unwrap_or(0)
        };
        let ahead = format!("{upstream}..HEAD");
        let points = count(&ahead, true);
        let commits = count(&ahead, false).saturating_sub(points);
        let behind = count(&format!("HEAD..{upstream}"), false);
        let changed = self.git(&["status", "--porcelain", "--untracked-files=no"]).unwrap_or_default().lines().count();
        Ok(ResetPlan { branch, upstream, points, commits, changed, behind })
    }

    /// Bring the branch in line with its remote: the restore points made here and anything else
    /// not on the remote (commits, changes not committed) go; the board, project and list of
    /// points become the remote's. The whole history as it was is kept first in a bundle in the
    /// repository's git folder, from where it can be taken back (`git fetch BUNDLE`). Other
    /// branches, and files git does not track, stay as they are.
    pub fn reset(&self) -> Result<(ResetPlan, PathBuf), String> {
        let plan = self.reset_plan()?;
        crate::changes::not_open(&self.board_file)?;
        let git_dir = PathBuf::from(self.git(&["rev-parse", "--absolute-git-dir"])?);
        let keep = git_dir.join("pcbcraft").join("reset");
        std::fs::create_dir_all(&keep).map_err(|e| format!("{}: {e}", keep.display()))?;
        let stamp: String = now_iso().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let bundle = keep.join(format!("{}-{stamp}.bundle", plan.branch.replace('/', "_")));
        // What was not committed goes into the bundle too, as a commit of its own on a side ref.
        if plan.changed > 0 {
            let stash = self.git(&["stash", "create", "pcbcraft reset: not committed"])?;
            if !stash.is_empty() {
                self.git(&["update-ref", &format!("refs/pcbcraft-reset/{stamp}"), &stash])?;
            }
        }
        self.git(&["bundle", "create", &bundle.to_string_lossy(), "--all"])?;
        self.git(&["reset", "-q", "--hard", &plan.upstream])?;
        Ok((plan, bundle))
    }

    /// The branch the project is on.
    pub fn branch(&self) -> Result<String, String> {
        self.git(&["symbolic-ref", "--short", "HEAD"])
    }

    /// Every branch of the project, the one in use first, with the last restore point each holds.
    pub fn branches(&self) -> Result<Vec<Branch>, String> {
        let current = self.branch()?;
        let prefix = self.git(&["rev-parse", "--show-prefix"]).unwrap_or_default();
        let mut out = Vec::new();
        for line in self.git(&["for-each-ref", "--format=%(refname:short)\t%(committerdate:iso-strict)", "refs/heads/"])?.lines() {
            let (name, time) = line.split_once('\t').unwrap_or((line, ""));
            // The branch in use shows its log as it is on disk, results not yet committed and all.
            let log = if name == current { std::fs::read_to_string(self.log_path()).unwrap_or_default() } else { self.git(&["show", &format!("{name}:{prefix}{LOG_FILE}")]).unwrap_or_default() };
            let points: Vec<Point> = log.lines().filter_map(|l| Json::parse(l).ok()).filter_map(|j| Point::from_json(&j)).collect();
            out.push(Branch { name: name.to_string(), current: name == current, time: time.to_string(), points: points.len(), last: points.last().cloned() });
        }
        // A repository without a commit has its branch in name only.
        if !out.iter().any(|b| b.current) {
            out.push(Branch { name: current, current: true, time: String::new(), points: self.points().len(), last: self.points().last().cloned() });
        }
        out.sort_by(|a, b| b.current.cmp(&a.current).then(a.name.cmp(&b.name)));
        Ok(out)
    }

    /// The restore points of every branch, by branch name: the one in use as it is on disk.
    pub fn all_points(&self) -> Result<Vec<(String, Point)>, String> {
        if !self.is_repo() {
            return Ok(self.points().into_iter().map(|p| (String::new(), p)).collect());
        }
        let current = self.branch()?;
        let prefix = self.git(&["rev-parse", "--show-prefix"]).unwrap_or_default();
        let mut out = Vec::new();
        let mut names: Vec<String> = self.git(&["for-each-ref", "--format=%(refname:short)", "refs/heads/"])?.lines().map(str::to_string).collect();
        if !names.contains(&current) {
            names.push(current.clone());
        }
        for name in names {
            let log = if name == current { std::fs::read_to_string(self.log_path()).unwrap_or_default() } else { self.git(&["show", &format!("{name}:{prefix}{LOG_FILE}")]).unwrap_or_default() };
            out.extend(log.lines().filter_map(|l| Json::parse(l).ok()).filter_map(|j| Point::from_json(&j)).map(|p| (name.clone(), p)));
        }
        Ok(out)
    }

    fn top(&self) -> Result<PathBuf, String> {
        self.git(&["rev-parse", "--show-toplevel"]).map(PathBuf::from)
    }

    /// Commit everything in the project as it stands, when anything differs from the last commit.
    fn keep_all(&self, subject: &str) -> Result<bool, String> {
        let top = self.top()?;
        let top = top.to_string_lossy().to_string();
        let born = self.git(&["rev-parse", "-q", "--verify", "HEAD"]).is_ok();
        if born && self.git(&["-C", &top, "status", "--porcelain"])?.is_empty() {
            return Ok(false);
        }
        self.git(&["-C", &top, "add", "-A"])?;
        self.git(&["-C", &top, "commit", "-q", "--allow-empty", "-m", subject])?;
        Ok(true)
    }

    /// Start a branch from where the project stands and go on working on it. What is on disk
    /// comes along as it is; the branch left behind keeps its last commit.
    pub fn branch_new(&self, name: &str) -> Result<(), String> {
        self.ensure_repo()?;
        if name.starts_with('-') || self.git(&["check-ref-format", "--branch", name]).is_err() {
            return Err(format!("'{name}' is no name for a branch: letters, digits, - and / without spaces"));
        }
        if self.git(&["rev-parse", "-q", "--verify", &format!("refs/heads/{name}")]).is_ok() {
            return Err(format!("there is a branch {name} already"));
        }
        // The branch being left needs a commit to its name, or it would not exist.
        if self.git(&["rev-parse", "-q", "--verify", "HEAD"]).is_err() {
            self.keep_all("pcbcraft: the project as it stood")?;
        }
        self.git(&["switch", "-q", "-c", name]).map(|_| ())
    }

    /// Go over to another branch. Everything on disk is committed to the branch being left
    /// first, so coming back finds it as it was. Returns whether such a commit was made.
    pub fn branch_switch(&self, name: &str) -> Result<bool, String> {
        self.ensure_repo()?;
        let now = self.branch()?;
        if now == name {
            return Ok(false);
        }
        if self.git(&["rev-parse", "-q", "--verify", &format!("refs/heads/{name}")]).is_err() {
            return Err(format!("no branch {name}"));
        }
        let kept = self.keep_all(&format!("pcbcraft: {now} as it stood when {name} was taken up"))?;
        self.git(&["switch", "-q", name])?;
        Ok(kept)
    }

    /// Remove a branch that is not in use. Its restore points go with it.
    pub fn branch_delete(&self, name: &str) -> Result<(), String> {
        self.ensure_repo()?;
        if self.branch()? == name {
            return Err(format!("{name} is the branch in use: go over to another first"));
        }
        self.git(&["branch", "-q", "-D", "--", name]).map(|_| ())
    }
}

/// The number of a revision written as r1, r2 …
pub fn rev_number(rev: &str) -> Option<u32> {
    rev.strip_prefix('r').filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))?.parse().ok().filter(|n| *n > 0)
}

/// The revision and number of a candidate written as r2-rc1.
pub fn candidate_of(tag: &str) -> Option<(String, u32)> {
    let (rev, k) = tag.split_once("-rc")?;
    rev_number(rev)?;
    let k: u32 = k.parse().ok().filter(|k| *k > 0)?;
    (format!("{rev}-rc{k}") == tag).then(|| (rev.to_string(), k))
}

impl Project {
    /// The revisions released so far, ascending. A release is a tag r1, r2 … in the repository.
    pub fn revs(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.git(&["tag", "--list", "r[0-9]*"]).unwrap_or_default().lines().filter_map(rev_number).collect();
        v.sort();
        v
    }

    /// The revision the next release gets.
    pub fn next_rev(&self) -> String {
        format!("r{}", self.revs().last().copied().unwrap_or(0) + 1)
    }

    pub fn has_rev(&self, rev: &str) -> bool {
        rev_number(rev).is_some() && self.git(&["rev-parse", "-q", "--verify", &format!("refs/tags/{rev}")]).is_ok()
    }

    /// Is the board file as it is on disk the one that was released as `rev`?
    pub fn is_release(&self, rev: &str) -> bool {
        self.has_rev(rev) && self.git(&["diff", "--quiet", rev, "--", &self.board_file.to_string_lossy()]).is_ok()
    }

    /// The board file as it was released as `rev`.
    pub fn rev_text(&self, rev: &str) -> Option<String> {
        let name = self.board_file.file_name()?.to_string_lossy().to_string();
        self.has_rev(rev).then(|| self.git_raw(&["show", &format!("{rev}:./{name}")], None).ok()).flatten().map(|b| String::from_utf8_lossy(&b).to_string())
    }

    /// What a board made from the file now is to be called. A board whose revision has been
    /// released, or that has none, is on its way to the next one: r4-x, a trial of what will be
    /// r4. Anything else it says of itself stands.
    pub fn working_rev(&self, rev: &str) -> String {
        if rev.trim().is_empty() || self.has_rev(rev) {
            format!("{}-x", self.next_rev())
        } else {
            rev.trim().to_string()
        }
    }

    /// The candidates of the next revision tagged so far (r2-rc1, r2-rc2 …), by number, ascending.
    pub fn candidates(&self) -> Vec<u32> {
        let next = self.next_rev();
        let mut v: Vec<u32> = self
            .git(&["tag", "--list", &format!("{next}-rc*")])
            .unwrap_or_default()
            .lines()
            .filter_map(|t| candidate_of(t).filter(|(r, _)| *r == next).map(|(_, k)| k))
            .collect();
        v.sort();
        v
    }

    /// The candidate the board file on disk is: the newest tag of the next revision whose board
    /// file is the same as this one. None when the board has changed since, or there is none.
    pub fn candidate_now(&self) -> Option<String> {
        let next = self.next_rev();
        let file = self.board_file.to_string_lossy().to_string();
        self.candidates().into_iter().rev().map(|k| format!("{next}-rc{k}")).find(|t| self.git(&["diff", "--quiet", t, "--", &file]).is_ok())
    }

    /// Name the project as it stands a candidate of the next revision, for others to review: the
    /// project is committed and the commit tagged r2-rc1, r2-rc2 … A board that has not changed
    /// since the last candidate is that candidate still. Returns the tag, whether it is new, and
    /// its commit.
    pub fn candidate(&self, note: &str) -> Result<(String, bool, String), String> {
        self.ensure_repo()?;
        if let Some(tag) = self.candidate_now() {
            let commit = self.git(&["rev-list", "-n", "1", &tag])?;
            return Ok((tag, false, commit));
        }
        let next = self.next_rev();
        let tag = format!("{next}-rc{}", self.candidates().last().copied().unwrap_or(0) + 1);
        let subject = format!("pcbcraft: candidate {tag} for review{}", if note.is_empty() { String::new() } else { format!(" ({note})") });
        self.keep_all(&subject)?;
        self.git(&["tag", "-a", &tag, "-m", &subject])?;
        let commit = self.git(&["rev-list", "-n", "1", &tag])?;
        Ok((tag, true, commit))
    }

    /// Release: commit the files in `folder` (the manufacturing files made from the board as
    /// committed) and name that commit with the revision. From then on the tag says for good
    /// what a board with that revision printed on it was made from.
    pub fn release(&self, rev: &str, note: &str, folder: &Path) -> Result<(), String> {
        self.ensure_repo()?;
        if rev_number(rev).is_none() {
            return Err(format!("'{rev}' is no revision: r and a number, as in r3"));
        }
        if self.has_rev(rev) {
            return Err(format!("{rev} has been released already"));
        }
        let folder = folder.to_string_lossy().to_string();
        self.git(&["add", "-f", "--", &folder])?;
        // Everything in the project as it stands belongs to the release, not the board alone.
        let subject = format!("pcbcraft: release {rev}{}", if note.is_empty() { String::new() } else { format!(" ({note})") });
        self.keep_all(&subject)?;
        self.git(&["tag", "-a", rev, "-m", &subject]).map(|_| ())
    }
}

/// One branch of a project: a take on the board with a history of its own.
#[derive(Clone, Debug)]
pub struct Branch {
    pub name: String,
    pub current: bool,
    /// When it was last committed to.
    pub time: String,
    pub points: usize,
    pub last: Option<Point>,
}

impl Branch {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("name", self.name.as_str().into()),
            ("current", self.current.into()),
            ("time", self.time.as_str().into()),
            ("points", self.points.into()),
            ("last", self.last.as_ref().map(|p| p.to_json()).unwrap_or(Json::Null)),
        ])
    }
}

/// The numbers a result is judged by.
pub fn characterize(board: &Board, rep: &drc::Report) -> Json {
    let bb = board.bbox();
    let mut j = rep.to_json(board);
    if let Json::Obj(v) = &mut j {
        v.retain(|(k, _)| k != "violations" && k != "unconnected");
    }
    j.set("parts", board.parts.len().into());
    j.set("layers", board.layers.len().into());
    j.set("board_w", ((bb.w() * 100.0).round() / 100.0).into());
    j.set("board_h", ((bb.h() * 100.0).round() / 100.0).into());
    j.set("airwire_mm", ((board.airwire_length() * 10.0).round() / 10.0).into());
    // How full the board is (the fuller side's courtyards against the room inside the outline).
    if let Some(f) = crate::place::fill(board) {
        j.set("fill", f.to_json());
    }
    // How a hand would rate the copper (PCB-273): what ranks results equal in errors and open links.
    if !board.tracks.is_empty() {
        j.set("style", ((crate::style::measure(board).score * 10.0).round() / 10.0).into());
    }
    // Tidiness: small two-pad parts that share a row or a column exactly with a near neighbour.
    let small: Vec<&crate::board::Part> = board.parts.iter().filter(|p| crate::place::is_small(p)).collect();
    let lined = small
        .iter()
        .filter(|a| {
            small.iter().any(|b| {
                let (p, q) = (a.center(), b.center());
                let (dx, dy) = ((p.x - q.x).abs(), (p.y - q.y).abs());
                a.back == b.back && dx.max(dy) > 1e-9 && dx.max(dy) < crate::place::ALIGN_REACH && dx.min(dy) < 1e-4
            })
        })
        .count();
    j.set("small_parts", small.len().into());
    j.set("small_in_line", lined.into());
    // Where the open links gather, and the parts they are left open at (GitHub #13): kept with
    // every restore point, so that the trials can be compared by where their trouble is.
    let hot = hot_cells(board, rep, HOT_CELL);
    if !hot.is_empty() {
        j.set("hot", Json::Arr(hot.iter().take(5).map(|h| h.to_json()).collect()));
        let by_part = open_by_part(board, rep);
        j.set("open_by_part", Json::Arr(by_part.iter().take(8).map(|(r, n)| Json::Arr(vec![r.as_str().into(), (*n).into()])).collect()));
    }
    j
}

/// Parts by reference with a count each.
type PartCounts = Vec<(String, usize)>;

/// The side of a cell of `hot_cells` that restore points keep, mm.
pub const HOT_CELL: f64 = 3.0;

/// A square of the board where ends of open links gather.
#[derive(Clone, Debug)]
pub struct Hot {
    /// Its lower corner, mm; it is `cell` mm on a side.
    pub x: f64,
    pub y: f64,
    pub cell: f64,
    /// Ends of open links in it.
    pub ends: usize,
    /// The parts whose pads hold those ends, the most first.
    pub parts: Vec<(String, usize)>,
}

impl Hot {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("x0", self.x.into()),
            ("y0", self.y.into()),
            ("x1", (self.x + self.cell).into()),
            ("y1", (self.y + self.cell).into()),
            ("ends", self.ends.into()),
            ("parts", Json::Arr(self.parts.iter().map(|(r, n)| Json::Arr(vec![r.as_str().into(), (*n).into()])).collect())),
        ])
    }
    /// As `place --area` takes it.
    pub fn area(&self) -> String {
        format!("{},{},{},{}", self.x, self.y, self.x + self.cell, self.y + self.cell)
    }
}

/// The part whose pad holds a point, by its reference.
fn part_at(board: &Board, pads: &[crate::board::AbsPad], p: crate::geom::Pt, net: usize) -> Option<String> {
    pads.iter().find(|ap| ap.net == net && ap.shape.sdf(p) <= 1e-6).map(|ap| board.parts[ap.part].refdes.clone())
}

/// The ends of the open links counted on a grid of `cell` mm, the fullest cells first.
pub fn hot_cells(board: &Board, rep: &drc::Report, cell: f64) -> Vec<Hot> {
    let pads = board.abs_pads();
    let mut cells: std::collections::HashMap<(i64, i64), (usize, PartCounts)> = std::collections::HashMap::new();
    for &(p, q, n) in &rep.airwires {
        for e in [p, q] {
            let k = ((e.x / cell).floor() as i64, (e.y / cell).floor() as i64);
            let c = cells.entry(k).or_default();
            c.0 += 1;
            if let Some(r) = part_at(board, &pads, e, n) {
                match c.1.iter_mut().find(|x| x.0 == r) {
                    Some(x) => x.1 += 1,
                    None => c.1.push((r, 1)),
                }
            }
        }
    }
    let mut out: Vec<Hot> = cells
        .into_iter()
        .map(|((ix, iy), (ends, mut parts))| {
            parts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            Hot { x: ix as f64 * cell, y: iy as f64 * cell, cell, ends, parts }
        })
        .collect();
    out.sort_by(|a, b| b.ends.cmp(&a.ends).then(a.y.total_cmp(&b.y)).then(a.x.total_cmp(&b.x)));
    out
}

/// Ends of open links per part, the most first.
pub fn open_by_part(board: &Board, rep: &drc::Report) -> Vec<(String, usize)> {
    let pads = board.abs_pads();
    let mut v: Vec<(String, usize)> = Vec::new();
    for &(p, q, n) in &rep.airwires {
        for e in [p, q] {
            if let Some(r) = part_at(board, &pads, e, n) {
                match v.iter_mut().find(|x| x.0 == r) {
                    Some(x) => x.1 += 1,
                    None => v.push((r, 1)),
                }
            }
        }
    }
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v
}

/// UTC time as `2026-11-28T14:05:09Z`.
pub fn now_iso() -> String {
    iso(std::time::SystemTime::now())
}

/// A moment as UTC time, `2026-11-28T14:05:09Z`.
pub fn iso(t: std::time::SystemTime) -> String {
    let secs = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Civil date from the day count (proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}
