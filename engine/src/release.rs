// SPDX-License-Identifier: Apache-2.0
//! Revisions and releases: what a board is called, and when that name is final.
//!
//! A revision is r1, r2, r3 … A release gives the board as it stands the next one: the
//! revision is printed on it, the manufacturing files are made from exactly that, both are
//! committed and the commit is named with a tag of the same name. From then on a board that
//! says r3 can be traced to one state of the project.
//!
//! Between releases the board is a trial of the next revision and says so: r4-x. Boards made
//! from it carry that, so that nobody takes one for the real r4, or for r3.

use crate::board::Board;
use crate::fab::FabReport;
use crate::kicad::{self, Doc};
use crate::marks::{self, MarkParams, MarkReport};
use crate::project::{self, Project};
use crate::{drc, workspace};
use std::path::{Path, PathBuf};

/// Today, as a title block writes it: the day where the person is, not in UTC. A note written in
/// Finland at one in the night belongs to the day that has begun there, which in UTC is still the
/// day before. Where the system gives no local day (the sandbox in a browser), the UTC day.
pub fn today() -> String {
    match local_day::now() {
        Some((y, m, d)) => ymd(y, m, d),
        None => project::now_iso()[..10].to_string(),
    }
}

fn ymd(y: i32, m: u32, d: u32) -> String {
    format!("{y:04}-{m:02}-{d:02}")
}

/// The date of the machine's own time zone, from the C library or the system.
#[cfg(unix)]
mod local_day {
    use std::os::raw::{c_char, c_int, c_long};

    // struct tm as macOS, the BSDs and Linux (glibc, musl) lay it out: nine ints, then the offset
    // from UTC and the zone's name. time_t is a long on all of them.
    #[repr(C)]
    struct Tm {
        sec: c_int,
        min: c_int,
        hour: c_int,
        mday: c_int,
        mon: c_int,
        year: c_int,
        wday: c_int,
        yday: c_int,
        isdst: c_int,
        gmtoff: c_long,
        zone: *const c_char,
    }

    extern "C" {
        fn time(t: *mut c_long) -> c_long;
        fn localtime_r(t: *const c_long, tm: *mut Tm) -> *mut Tm;
    }

    pub fn now() -> Option<(i32, u32, u32)> {
        let mut tm = Tm { sec: 0, min: 0, hour: 0, mday: 0, mon: 0, year: 0, wday: 0, yday: 0, isdst: 0, gmtoff: 0, zone: std::ptr::null() };
        // SAFETY: both pointers are to locals that live through the calls; localtime_r writes only
        // into the struct it is given, laid out as the C library's struct tm.
        let ok = unsafe {
            let t = time(std::ptr::null_mut());
            !localtime_r(&t, &mut tm).is_null()
        };
        (ok && (1..=31).contains(&tm.mday) && (0..12).contains(&tm.mon)).then(|| (tm.year + 1900, tm.mon as u32 + 1, tm.mday as u32))
    }
}

#[cfg(windows)]
mod local_day {
    #[repr(C)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocalTime(t: *mut SystemTime);
    }

    pub fn now() -> Option<(i32, u32, u32)> {
        let mut t = SystemTime { year: 0, month: 0, day_of_week: 0, day: 0, hour: 0, minute: 0, second: 0, milliseconds: 0 };
        // SAFETY: GetLocalTime fills the SYSTEMTIME it is given, a local that lives through the call.
        unsafe { GetLocalTime(&mut t) };
        (t.year > 0 && (1..=12).contains(&t.month) && (1..=31).contains(&t.day)).then(|| (t.year as i32, t.month as u32, t.day as u32))
    }
}

#[cfg(not(any(unix, windows)))]
mod local_day {
    pub fn now() -> Option<(i32, u32, u32)> {
        None
    }
}

/// What a board made from the file now is: its revision, and whether that is a release.
pub fn standing(board: &Board, path: &Path) -> (String, bool) {
    if !workspace::holds(path) {
        let rev = board.rev.trim();
        return (if rev.is_empty() { "r1-x".to_string() } else { rev.to_string() }, false);
    }
    let proj = Project::of(path);
    if proj.is_release(&board.rev) {
        return (board.rev.clone(), true);
    }
    // A candidate under review, unchanged since: boards made from it say which.
    if let Some(c) = proj.candidate_now() {
        return (c, false);
    }
    let w = proj.working_rev(&board.rev);
    (if w.ends_with("-x") { w } else { format!("{w}-x") }, false)
}

/// The marks a board gets when nothing else is asked for: what it has, and on a board without
/// room kept for a sticker yet, room for the sticker of the workspace.
pub fn usual(board: &Board) -> MarkParams {
    let label = if board.marks.iter().any(|m| m.kind == "label") { None } else { workspace::Settings::load().label.and_then(|l| marks::parse_size(&l).ok()) };
    MarkParams { label, ..Default::default() }
}

/// A board that was released is not that revision any more once it is changed. Call this before
/// such a board is written: it hands back the board saying it is a trial of the next revision,
/// with that revision. None: the board was not released, or says nothing of itself in print.
pub fn moved_on(board: &Board, doc: &Doc, path: &Path) -> Result<Option<(Board, Doc, String)>, String> {
    if !workspace::holds(path) || !board.marks.iter().any(|m| m.kind == "name") || !Project::of(path).has_rev(&board.rev) {
        return Ok(None);
    }
    // The released board itself, brought back as it was, is still that revision.
    if Project::of(path).rev_text(&board.rev).is_some_and(|t| t == kicad::to_string(board, doc, &Default::default())) {
        return Ok(None);
    }
    let rev = Project::of(path).working_rev(&board.rev);
    let name = marks::name_of(board, path);
    let mut doc = doc.clone();
    doc.set_identity(&name, &rev, &today())?;
    let (b, d, _) = marks::stamp(board, &doc, &MarkParams { name, rev: rev.clone(), ..Default::default() })?;
    Ok(Some((b, d, rev)))
}

/// Manufacturing files of a board under the name and revision it is to carry: a copy of the
/// board is made in `dir` by that name, marked so, plotted and taken away again.
pub fn fab_as(board: &Board, doc: &Doc, path: &Path, dir: &Path, name: &str, rev: &str) -> Result<(FabReport, MarkReport), String> {
    fab_as_variant(board, doc, path, dir, name, rev, "")
}

/// The same for a design variant of the board: the files are made of the board as fitted in it,
/// and named after it (board-r2-Lite-bom.csv). The print on the board is the same for all.
pub fn fab_as_variant(board: &Board, doc: &Doc, path: &Path, dir: &Path, name: &str, rev: &str, variant: &str) -> Result<(FabReport, MarkReport), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let base = board;
    let fitted = crate::variant::apply(board, variant)?;
    let variant = crate::variant::find(board, variant)?;
    let mut doc = doc.clone();
    if !variant.is_empty() {
        crate::variant::into_doc(&fitted, &mut doc, &variant);
    }
    let (board, doc) = (&fitted, &doc);
    let named = if variant.is_empty() { format!("{name}-{rev}") } else { format!("{name}-{rev}-{variant}") };
    let stem: String = named.chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect();
    let copy = dir.join(format!("{stem}.kicad_pcb"));
    let mut doc = doc.clone();
    doc.set_identity(name, rev, &today())?;
    let (nb, nd, rep) = marks::stamp(board, &doc, &MarkParams { name: name.to_string(), rev: rev.to_string(), ..Default::default() })?;
    kicad::save(&nb, &nd, &copy, &kicad::SaveOptions::default())?;
    let mut beside = vec![copy.clone(), copy.with_extension("kicad_prl")];
    for ext in ["kicad_pro", "kicad_dru"] {
        if path.with_extension(ext).exists() {
            let _ = std::fs::copy(path.with_extension(ext), copy.with_extension(ext));
            beside.push(copy.with_extension(ext));
        }
    }
    let made = crate::fab::fab_with(&copy, dir, &variant, (!variant.is_empty()).then_some(base));
    for f in beside {
        let _ = std::fs::remove_file(f);
    }
    Ok((made?, rep))
}

/// Manufacturing files of a board as it stands. A board of the workspace is made under what
/// it is: a released revision as that, anything else as a trial of the next, and the boards say
/// so in print. Returns the revision they carry and whether it is a release.
pub fn fab(path: &Path, dir: &Path) -> Result<(String, bool, FabReport, MarkReport), String> {
    fab_variant(path, dir, "")
}

/// Manufacturing files of a design variant of the board ("" for the default).
pub fn fab_variant(path: &Path, dir: &Path, variant: &str) -> Result<(String, bool, FabReport, MarkReport), String> {
    let (b, doc) = kicad::load(path)?;
    let name = marks::name_of(&b, path);
    if !workspace::holds(path) && crate::variant::find(&b, variant)?.is_empty() {
        let mut made = crate::fab::fab(path, dir)?;
        papers(&b, path, &name, &b.rev, false, dir, &mut made);
        return Ok((b.rev.clone(), false, made, MarkReport::default()));
    }
    let (rev, released) = if workspace::holds(path) { standing(&b, path) } else { (b.rev.clone(), false) };
    let (mut made, marked) = fab_as_variant(&b, &doc, path, dir, &name, &rev, variant)?;
    papers(&crate::variant::apply(&b, variant)?, path, &name, &rev, released, dir, &mut made);
    Ok((rev, released, made, marked))
}

/// A file name's beginning for a board's name and revision.
pub(crate) fn stem_of(name: &str, rev: &str) -> String {
    let s: String = format!("{name}-{rev}").chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect();
    s.trim_matches('-').to_string()
}

/// The schematic of the board's project as a PDF, every sheet in one file, written into `dir`
/// under the board's name and revision. None when there is no schematic beside the board.
pub fn write_schematic(path: &Path, name: &str, rev: &str, dir: &Path) -> Result<Option<PathBuf>, String> {
    let root = path.with_extension("kicad_sch");
    if !root.exists() {
        return Ok(None);
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = dir.join(format!("{}-schematic.pdf", stem_of(name, rev)));
    let _ = std::fs::remove_file(&file);
    kicad::run_cli(&["sch", "export", "pdf", "--no-background-color", "-o", &file.to_string_lossy(), &root.to_string_lossy()])?;
    if !file.exists() {
        return Err(format!("KiCad wrote no PDF of {}", root.display()));
    }
    Ok(Some(file))
}

/// The papers that go with the manufacturing files, for whoever reviews the design before it is
/// ordered: the schematic, the board at its true size on the smallest sheet that holds it, and
/// the report of the board: why it exists, what was decided, how it stands and what is done
/// with it once it is made. A paper that cannot be made is a warning, not the end of the run.
pub fn papers(board: &Board, path: &Path, name: &str, rev: &str, released: bool, dir: &Path, rep: &mut FabReport) {
    match write_schematic(path, name, rev, dir) {
        Ok(Some(f)) => rep.files.push(f),
        Ok(None) => {}
        Err(e) => rep.warnings.push(format!("no PDF of the schematic: {e}")),
    }
    let proof = write_proof(board, name, rev, crate::proof::Paper::A4, dir).or_else(|_| write_proof(board, name, rev, crate::proof::Paper::A3, dir));
    match proof {
        Ok((f, _)) => rep.files.push(f),
        Err(e) => rep.warnings.push(format!("no proof of the board on paper: {e}")),
    }
    // The report last: it lists the files that are there.
    let date = today();
    let made = crate::board_report::write(board, path, &crate::board_report::Subject { name, rev, released, date: &date, fab_dir: dir, fab: Some(rep) });
    match made {
        Ok((f, made)) => {
            rep.files.push(f);
            rep.untold = made.missing.iter().map(|(what, kind)| (what.to_string(), kind.to_string())).collect();
        }
        Err(e) => rep.warnings.push(format!("no report of the board: {e}")),
    }
}

/// A proof of the board on paper, written into `dir` under the board's name and revision.
pub fn write_proof(board: &Board, name: &str, rev: &str, paper: crate::proof::Paper, dir: &Path) -> Result<(PathBuf, crate::proof::Proof), String> {
    let airwires = drc::check_poured(board).airwires;
    let made = crate::proof::proof(board, paper, format!("{name} {rev}").trim(), &today(), &airwires)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = dir.join(format!("{}-proof-{}.pdf", stem_of(name, rev), paper.name()));
    std::fs::write(&file, &made.pdf).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok((file, made))
}

#[derive(Debug)]
pub struct Released {
    pub name: String,
    pub rev: String,
    /// Where the manufacturing files are, inside the project.
    pub dir: PathBuf,
    pub marks: MarkReport,
    pub fab: FabReport,
    /// The restore point that holds the released board.
    pub point: usize,
}

/// Release the board in the file as the revision `rev`, or as the next one. `marks` says what
/// the board is to carry in print; its name and revision are filled in here. A board with
/// missing links, or copper too near other copper or the edge, is released only when
/// `accept` says they are as they should be. A board with no way in for a probe (no logic header,
/// no test points: `access`) is released only with a reason why (`no_probe`), which is kept in the
/// board's notes and the release's own.
pub fn release(path: &Path, rev: Option<&str>, name: Option<&str>, mut marked: MarkParams, note: &str, accept: bool, no_probe: Option<&str>) -> Result<Released, String> {
    workspace::guard(path)?;
    let proj = Project::of(path);
    let rev = rev.map(|r| r.trim().to_string()).unwrap_or_else(|| proj.next_rev());
    if project::rev_number(&rev).is_none() {
        return Err(format!("'{rev}' is no revision: r and a number, as in r3"));
    }
    if proj.has_rev(&rev) {
        return Err(format!("{rev} has been released already: the next one is {}", proj.next_rev()));
    }
    let (b, mut doc) = kicad::load(path)?;
    let chk = drc::check_poured(&b);
    let near = chk.count("clearance") + chk.count("edge");
    if (chk.missing_links() > 0 || near > 0) && !accept {
        return Err(format!("not released: {} missing links and {near} places where copper is too near. Put them right, or accept them when they are as they should be", chk.missing_links()));
    }
    let way = crate::access::review(&b, &crate::access::Settings::of_workspace());
    let why = no_probe.map(str::trim).filter(|w| !w.is_empty()).filter(|_| !way.way_in());
    if !way.way_in() && why.is_none() {
        return Err(format!("not released: {}. Give it a logic header (the logic-header skill) or test points for a fixture (pcbcraft jig), or say why it goes without: --no-probe \"why\"", way.summary()));
    }
    let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| marks::name_of(&b, path));
    marked.name = name.clone();
    marked.rev = rev.clone();
    doc.set_identity(&name, &rev, &today())?;
    let (nb, nd, rep) = marks::stamp(&b, &doc, &marked)?;
    if !rep.no_room.is_empty() {
        return Err(format!("not released: no room on the board for {}. A board must say what it is: make room, or leave out what does not fit", rep.no_room.join(", ")));
    }
    proj.keep_before_change()?;
    kicad::save(&nb, &nd, path, &kicad::SaveOptions::default())?;
    // Read from the file again: the design rules come with it.
    let (nb, nd) = kicad::load(path)?;
    let point = proj.save_point("release", &format!("{rev}{}", if note.is_empty() { String::new() } else { format!(": {note}") }), crate::json::Json::Null, project::characterize(&nb, &drc::check(&nb)))?;
    // The files the board house gets are kept with the release: they are what was ordered.
    let dir = workspace::project_root(path).unwrap_or_else(|| proj.dir.clone()).join("releases").join(&rev);
    let (mut made, _) = fab_as(&nb, &nd, path, &dir, &name, &rev).map_err(|e| format!("{e}\nThe board says {rev} now but is not released: release it again when this is put right"))?;
    // The zip holds the plots; the loose copies of them are not kept twice.
    if made.files.iter().any(|f| f.extension().is_some_and(|e| e == "zip")) {
        let _ = std::fs::remove_dir_all(dir.join("gerber"));
    }
    // Every design variant is released with it: the copper is the same, each its own files beside.
    for v in crate::variant::all(&nb) {
        let vdir = dir.join(&v);
        let (vmade, _) = fab_as_variant(&nb, &nd, path, &vdir, &name, &rev, &v).map_err(|e| format!("variant {v}: {e}\nThe board says {rev} now but is not released: release it again when this is put right"))?;
        if vmade.files.iter().any(|f| f.extension().is_some_and(|e| e == "zip")) {
            let _ = std::fs::remove_dir_all(vdir.join("gerber"));
        }
        made.warnings.extend(vmade.warnings.into_iter().map(|w| format!("{v}: {w}")));
        made.files.extend(vmade.files);
    }
    // And the papers of what was released: the schematic and the board at its true size.
    let (shown, _) = kicad::load(path)?;
    papers(&shown, path, &name, &rev, true, &dir, &mut made);
    let note = match why {
        Some(w) => {
            let mut n = crate::notes::Notes::read(path)?;
            n.add("decision", Vec::new(), &crate::notes::default_by(path), &format!("{rev} released with no way in for a probe (no logic header, no test points): {w}"), path);
            n.save()?;
            format!("{note}{}no way in for a probe: {w}", if note.is_empty() { "" } else { "; " })
        }
        None => note.to_string(),
    };
    proj.release(&rev, &note, &dir)?;
    Ok(Released { name, rev, dir, marks: rep, fab: made, point: point.id })
}

// ---------------------------------------------------------------------------------------------
// A release in the database
// ---------------------------------------------------------------------------------------------

fn git_in(dir: &Path, args: &[&str]) -> Option<String> {
    let o = std::process::Command::new("git").arg("-C").arg(dir).args(args).stderr(std::process::Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// What the database keeps of the release `rev` of a board: the project, the board, the tag and
/// its commit, the files made, the board's figures and every part on it, fitted or not and why.
/// Read from the tag, not the file on disk: the same whether the release is a moment old or
/// years, so that the releases of the past are taken in the same way (`pcbcraft db import`).
pub fn record(path: &Path, rev: &str) -> Result<crate::json::Json, String> {
    use crate::json::Json;
    let proj = Project::of(path);
    let text = proj.rev_text(rev).ok_or_else(|| format!("{rev}: no such release of {}", path.display()))?;
    let (b, _) = kicad::parse(&text)?;
    let root = workspace::project_root(path).filter(|r| r.is_dir()).unwrap_or_else(|| proj.dir.clone());
    let root = std::fs::canonicalize(&root).unwrap_or(root);
    let project = root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let board = proj.board_file.strip_prefix(&root).map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| proj.board_file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
    let commit = git_in(&root, &["rev-list", "-n", "1", rev]).unwrap_or_default();
    let tag_ref = format!("refs/tags/{rev}");
    let meta = git_in(&root, &["for-each-ref", "--format=%(creatordate:iso-strict)%09%(taggername)%(authorname)%09%(contents:subject)", &tag_ref]).unwrap_or_default();
    let mut m = meta.splitn(3, '\t');
    let (released, who, subject) = (m.next().unwrap_or("").to_string(), m.next().unwrap_or("").to_string(), m.next().unwrap_or("").to_string());
    // "pcbcraft: release r3 (what it says)"
    let note = subject.split_once(" (").map(|(_, n)| n.trim_end_matches(')').to_string()).unwrap_or_default();
    let dir = format!("releases/{rev}");
    let files: Vec<Json> = git_in(&root, &["ls-tree", "-r", "--name-only", rev, "--", &dir])
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| l.strip_prefix(&format!("{dir}/")).unwrap_or(l).into())
        .collect();
    let left: std::collections::HashMap<String, &str> = crate::fab::left_out(&b).into_iter().collect();
    let parts: Vec<Json> = b
        .parts
        .iter()
        .filter(|p| !p.pads.is_empty())
        .map(|p| {
            let (supplier, number) = crate::fab::source(p);
            Json::obj(vec![
                ("ref", p.refdes.as_str().into()),
                ("value", p.value.as_str().into()),
                ("footprint", p.footprint.as_str().into()),
                ("supplier", supplier.into()),
                ("number", number.into()),
                ("mpn", crate::parts::manufacturer_number(p).unwrap_or("").into()),
                ("fitted", crate::fab::fitted(p).into()),
                ("why", left.get(&p.refdes).copied().unwrap_or("").into()),
                ("side", if p.back { "bottom" } else { "top" }.into()),
            ])
        })
        .collect();
    Ok(Json::obj(vec![
        ("project", project.into()),
        ("board", board.into()),
        ("rev", rev.into()),
        ("name", marks::name_of(&b, path).into()),
        ("note", note.into()),
        ("tag", rev.into()),
        ("commit", commit.into()),
        ("released", released.into()),
        ("who", who.into()),
        ("path", root.to_string_lossy().to_string().into()),
        ("dir", dir.into()),
        ("files", Json::Arr(files)),
        ("lines", crate::fab::bom_lines(&b).0.len().into()),
        ("metrics", project::characterize(&b, &drc::check(&b))),
        ("parts", Json::Arr(parts)),
    ]))
}

/// Keep the release `rev` in the database, when one is set: None when none is, else whether it
/// was written (false: it was there already and `replace` was not asked).
pub fn to_database(db: &mut crate::service::Db, path: &Path, rev: &str, replace: bool) -> Result<bool, String> {
    let r = record(path, rev)?;
    let ans = db.ask(&crate::json::Json::obj(vec![("op", "release".into()), ("release", r), ("replace", replace.into())]), std::time::Duration::from_secs(60))?;
    Ok(ans.get("written").and_then(|v| v.as_bool()).unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// The day `date` gives under a time zone, or None where there is no `date`.
    fn date_in(tz: Option<&str>) -> Option<String> {
        let mut c = Command::new("date");
        c.arg("+%Y-%m-%d");
        if let Some(tz) = tz {
            c.env("TZ", tz);
        }
        let out = c.output().ok().filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    #[test]
    fn the_day_is_the_one_where_the_machine_is() {
        let Some(want) = date_in(None) else { return };
        assert_eq!(today(), want);
    }

    /// Run by the test below in a process of its own, with the zone it sets.
    #[test]
    #[ignore]
    fn print_today() {
        println!("DAY={}", today());
    }

    #[test]
    #[cfg(unix)]
    fn zones_a_day_apart_give_their_own_days() {
        // UTC+14 and UTC-12 are 26 hours apart, so their days differ at any moment, and at least
        // one of them is not the UTC day.
        let exe = std::env::current_exe().unwrap();
        let mut days = vec![];
        for tz in ["Pacific/Kiritimati", "Etc/GMT+12"] {
            let Some(want) = date_in(Some(tz)) else { return };
            let out = Command::new(&exe).args(["release::tests::print_today", "--exact", "--ignored", "--nocapture"]).env("TZ", tz).output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            // With one test thread the harness writes the test's name on the same line before it.
            let day = text.lines().find_map(|l| l.split_once("DAY=").map(|x| x.1.trim())).unwrap_or_else(|| panic!("no day under {tz}: {text}")).to_string();
            assert_eq!(day, want, "under {tz}");
            days.push(day);
        }
        assert_ne!(days[0], days[1]);
    }

    #[test]
    fn a_day_is_written_with_its_zeros() {
        assert_eq!(ymd(2026, 1, 5), "2026-01-05");
    }
}
