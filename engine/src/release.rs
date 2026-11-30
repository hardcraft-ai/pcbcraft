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

/// Today, as a title block writes it.
pub fn today() -> String {
    project::now_iso()[..10].to_string()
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
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let stem: String = format!("{name}-{rev}").chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect();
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
    let made = crate::fab::fab(&copy, dir);
    for f in beside {
        let _ = std::fs::remove_file(f);
    }
    Ok((made?, rep))
}

/// Manufacturing files of a board as it stands. A board of the workspace is made under what
/// it is: a released revision as that, anything else as a trial of the next, and the boards say
/// so in print. Returns the revision they carry and whether it is a release.
pub fn fab(path: &Path, dir: &Path) -> Result<(String, bool, FabReport, MarkReport), String> {
    let (b, doc) = kicad::load(path)?;
    if !workspace::holds(path) {
        return Ok((b.rev.clone(), false, crate::fab::fab(path, dir)?, MarkReport::default()));
    }
    let (rev, released) = standing(&b, path);
    let (made, marked) = fab_as(&b, &doc, path, dir, &marks::name_of(&b, path), &rev)?;
    Ok((rev, released, made, marked))
}

/// A proof of the board on paper, written into `dir` under the board's name and revision.
pub fn write_proof(board: &Board, name: &str, rev: &str, paper: crate::proof::Paper, dir: &Path) -> Result<(PathBuf, crate::proof::Proof), String> {
    let airwires = drc::check(board).airwires;
    let made = crate::proof::proof(board, paper, format!("{name} {rev}").trim(), &today(), &airwires)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let stem: String = format!("{name}-{rev}").chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect();
    let file = dir.join(format!("{stem}-proof-{}.pdf", paper.name()));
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
/// `accept` says they are as they should be.
pub fn release(path: &Path, rev: Option<&str>, name: Option<&str>, mut marked: MarkParams, note: &str, accept: bool) -> Result<Released, String> {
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
    let chk = drc::check(&b);
    let near = chk.count("clearance") + chk.count("edge");
    if (chk.missing_links() > 0 || near > 0) && !accept {
        return Err(format!("not released: {} missing links and {near} places where copper is too near. Put them right, or accept them when they are as they should be", chk.missing_links()));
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
    let (made, _) = fab_as(&nb, &nd, path, &dir, &name, &rev).map_err(|e| format!("{e}\nThe board says {rev} now but is not released: release it again when this is put right"))?;
    // The zip holds the plots; the loose copies of them are not kept twice.
    if made.files.iter().any(|f| f.extension().is_some_and(|e| e == "zip")) {
        let _ = std::fs::remove_dir_all(dir.join("gerber"));
    }
    // And the board on paper as it was released, on the smallest sheet that holds it.
    let (shown, _) = kicad::load(path)?;
    if write_proof(&shown, &name, &rev, crate::proof::Paper::A4, &dir).is_err() {
        let _ = write_proof(&shown, &name, &rev, crate::proof::Paper::A3, &dir);
    }
    proj.release(&rev, note, &dir)?;
    Ok(Released { name, rev, dir, marks: rep, fab: made, point: point.id })
}
