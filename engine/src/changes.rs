// SPDX-License-Identifier: Apache-2.0
//! What a person changed by hand: the board as it lies on disk against the board as the last
//! restore point holds it.
//!
//! A board is opened in KiCad, something is moved or drawn anew, the file is saved. That is the
//! person showing how they want it. This module says what was shown, in the board's own terms:
//! which parts stand elsewhere, which nets have other copper, what else is different. What is
//! done about it (taken as it is, put back, or made a habit that later runs follow) is decided
//! by the person; see `habits`.

use crate::board::{Board, Part, SilkText};
use crate::geom::Pt;
use crate::json::Json;
use crate::project::Project;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// One part that is not as it was.
#[derive(Clone, Debug)]
pub struct PartChange {
    pub refdes: String,
    /// "moved", "turned", "moved and turned", "to the other side", "added", "removed",
    /// "locked", "unlocked", or "texts moved" for a part whose name stands elsewhere.
    pub what: String,
    /// Where it stood and stands: position, rotation, on the back.
    pub from: Option<(Pt, f64, bool)>,
    pub to: Option<(Pt, f64, bool)>,
}

/// The copper of one net, counted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Copper {
    pub tracks: usize,
    pub length: f64,
    pub vias: usize,
    /// The widths its tracks have, narrowest first.
    pub widths: Vec<f64>,
    /// Length of track per layer, in layer order, layers without any left out.
    pub layers: Vec<(String, f64)>,
}

/// One net whose copper is not as it was.
#[derive(Clone, Debug)]
pub struct NetChange {
    pub name: String,
    pub class: String,
    pub before: Copper,
    pub after: Copper,
    /// Pieces of copper (tracks and vias) that stayed as they were, came and went.
    pub kept: usize,
    pub added: usize,
    pub removed: usize,
}

/// The copper that came and the copper that went, piece by piece, between two boards.
#[derive(Clone, Debug, Default)]
pub struct Pieces {
    pub added_tracks: Vec<crate::board::Track>,
    pub removed_tracks: Vec<crate::board::Track>,
    pub added_vias: Vec<crate::board::Via>,
    pub removed_vias: Vec<crate::board::Via>,
}

fn track_key(t: &crate::board::Track) -> PieceKey {
    let (p, q) = ((key(t.a.x), key(t.a.y)), (key(t.b.x), key(t.b.y)));
    let (p, q) = if p <= q { (p, q) } else { (q, p) };
    (p.0, p.1, q.0, q.1, key(t.width), t.layer as i64)
}

fn via_key(v: &crate::board::Via) -> PieceKey {
    (key(v.pos.x), key(v.pos.y), key(v.dia), key(v.drill), -1, -1)
}

/// Every track and via that is in one board and not in the other, nets matched by name.
pub fn pieces(before: &Board, after: &Board) -> Pieces {
    let named = |b: &Board, net: usize| b.nets.get(net).cloned().unwrap_or_default();
    let mut p = Pieces::default();
    let tracks = |b: &Board| -> BTreeSet<(String, PieceKey)> { b.tracks.iter().map(|t| (named(b, t.net), track_key(t))).collect() };
    let vias = |b: &Board| -> BTreeSet<(String, PieceKey)> { b.vias.iter().map(|v| (named(b, v.net), via_key(v))).collect() };
    let (tb, ta, vb, va) = (tracks(before), tracks(after), vias(before), vias(after));
    p.added_tracks = after.tracks.iter().filter(|t| !tb.contains(&(named(after, t.net), track_key(t)))).cloned().collect();
    p.removed_tracks = before.tracks.iter().filter(|t| !ta.contains(&(named(before, t.net), track_key(t)))).cloned().collect();
    p.added_vias = after.vias.iter().filter(|v| !vb.contains(&(named(after, v.net), via_key(v)))).cloned().collect();
    p.removed_vias = before.vias.iter().filter(|v| !va.contains(&(named(before, v.net), via_key(v)))).cloned().collect();
    p
}

#[derive(Clone, Debug, Default)]
pub struct Changes {
    pub parts: Vec<PartChange>,
    pub nets: Vec<NetChange>,
    /// Everything else, a line each: the outline, zones, drawings, marks, design rules, classes.
    pub notes: Vec<String>,
}

/// Shapes as something to compare: points, strokes and texts in ten-thousandths of a millimetre.
type Outline = Vec<(i64, i64)>;
type Stroke = (i64, i64, i64, i64, bool);
type Lettering = (String, i64, i64, i64, bool);
/// One track or via as something to compare.
type PieceKey = (i64, i64, i64, i64, i64, i64);

fn key(v: f64) -> i64 {
    (v * 1e4).round() as i64
}

fn turn(a: f64, b: f64) -> f64 {
    let d = (b - a).rem_euclid(360.0);
    if d > 180.0 {
        d - 360.0
    } else {
        d
    }
}

fn copper_of(b: &Board, net: usize) -> Copper {
    let mut c = Copper::default();
    let mut widths = BTreeSet::new();
    let mut layers = vec![0.0; b.layers.len()];
    for t in b.tracks.iter().filter(|t| t.net == net) {
        c.tracks += 1;
        let len = t.a.dist(t.b);
        c.length += len;
        widths.insert(key(t.width));
        if let Some(l) = layers.get_mut(t.layer) {
            *l += len;
        }
    }
    c.vias = b.vias.iter().filter(|v| v.net == net).count();
    c.widths = widths.into_iter().map(|w| w as f64 / 1e4).collect();
    c.layers = layers.into_iter().enumerate().filter(|(_, l)| *l > 0.0).map(|(i, l)| (b.layers[i].clone(), l)).collect();
    c
}

/// The copper of a net as something to compare: every track and via, wherever in the file.
fn shape_of(b: &Board, net: usize) -> BTreeSet<PieceKey> {
    let mut s: BTreeSet<_> = b.tracks.iter().filter(|t| t.net == net).map(track_key).collect();
    s.extend(b.vias.iter().filter(|v| v.net == net).map(via_key));
    s
}

fn texts_of(p: &Part) -> Vec<(String, i64, i64, i64, i64, bool)> {
    let one = |t: &SilkText| (t.text.clone(), key(t.pos.x), key(t.pos.y), key(t.rot.rem_euclid(360.0)), key(t.height), t.hidden);
    p.texts.iter().map(one).collect()
}

/// What differs between two states of one board.
pub fn between(before: &Board, after: &Board) -> Changes {
    let mut c = Changes::default();

    // Parts, by their names.
    let old: BTreeMap<&str, &Part> = before.parts.iter().rev().map(|p| (p.refdes.as_str(), p)).collect();
    let new: BTreeMap<&str, &Part> = after.parts.iter().rev().map(|p| (p.refdes.as_str(), p)).collect();
    for p in &after.parts {
        let Some(o) = old.get(p.refdes.as_str()) else {
            c.parts.push(PartChange { refdes: p.refdes.clone(), what: "added".into(), from: None, to: Some((p.pos, p.rot, p.back)) });
            continue;
        };
        let (moved, turned) = (o.pos.dist(p.pos) > 0.005, turn(o.rot, p.rot).abs() > 0.01);
        let mut what: Vec<&str> = Vec::new();
        if o.back != p.back {
            what.push("to the other side");
        } else if moved && turned {
            what.push("moved and turned");
        } else if moved {
            what.push("moved");
        } else if turned {
            what.push("turned");
        }
        if o.locked != p.locked {
            what.push(if p.locked { "locked" } else { "unlocked" });
        }
        if what.is_empty() && texts_of(o) != texts_of(p) {
            what.push("texts moved");
        }
        if !what.is_empty() {
            c.parts.push(PartChange { refdes: p.refdes.clone(), what: what.join(", "), from: Some((o.pos, o.rot, o.back)), to: Some((p.pos, p.rot, p.back)) });
        }
    }
    for p in before.parts.iter().filter(|p| !new.contains_key(p.refdes.as_str())) {
        c.parts.push(PartChange { refdes: p.refdes.clone(), what: "removed".into(), from: Some((p.pos, p.rot, p.back)), to: None });
    }

    // Nets, by their names.
    let index = |b: &Board| -> BTreeMap<String, usize> { b.nets.iter().enumerate().filter(|(_, n)| !n.is_empty()).map(|(i, n)| (n.clone(), i)).collect() };
    let (on, nn) = (index(before), index(after));
    for (name, &i) in &nn {
        let Some(&o) = on.get(name) else { continue };
        let (sb, sa) = (shape_of(before, o), shape_of(after, i));
        if sb != sa {
            let kept = sb.intersection(&sa).count();
            c.nets.push(NetChange {
                name: name.clone(),
                class: after.class_of(i).name,
                before: copper_of(before, o),
                after: copper_of(after, i),
                kept,
                added: sa.len() - kept,
                removed: sb.len() - kept,
            });
        }
    }
    let gone: Vec<&str> = on.keys().filter(|n| !nn.contains_key(*n)).map(|n| n.as_str()).collect();
    let came: Vec<&str> = nn.keys().filter(|n| !on.contains_key(*n)).map(|n| n.as_str()).collect();
    let few = |v: &[&str]| format!("{}{}", v.iter().take(8).cloned().collect::<Vec<_>>().join(" "), if v.len() > 8 { format!(" … {} more", v.len() - 8) } else { String::new() });
    if !came.is_empty() {
        c.notes.push(format!("nets that were not there: {}", few(&came)));
    }
    if !gone.is_empty() {
        c.notes.push(format!("nets that are gone: {}", few(&gone)));
    }

    // The board itself.
    if before.layers != after.layers {
        c.notes.push(format!("copper layers: {} → {}", before.layers.join(" "), after.layers.join(" ")));
    }
    let edges = |b: &Board| -> BTreeSet<(i64, i64, i64, i64)> {
        b.edges
            .iter()
            .map(|(p, q)| {
                let (p, q) = ((key(p.x), key(p.y)), (key(q.x), key(q.y)));
                if p <= q {
                    (p.0, p.1, q.0, q.1)
                } else {
                    (q.0, q.1, p.0, p.1)
                }
            })
            .collect()
    };
    if edges(before) != edges(after) {
        let size = |b: &Board| {
            let bb = b.bbox();
            format!("{:.1} × {:.1} mm", bb.w(), bb.h())
        };
        c.notes.push(format!("the outline of the board: {} → {}", size(before), size(after)));
    }
    let zones = |b: &Board| -> Vec<(String, u32, i64, Outline)> {
        let mut z: Vec<_> = b.zones.iter().map(|z| (b.net_name(z.net).to_string(), z.layers, z.priority, z.polys.iter().flatten().map(|p| (key(p.x), key(p.y))).collect::<Outline>())).collect();
        z.sort();
        z
    };
    if zones(before) != zones(after) {
        c.notes.push(format!("zones: {} → {}, or drawn anew", before.zones.len(), after.zones.len()));
    }
    let keepouts = |b: &Board| -> Vec<Outline> { b.keepouts.iter().map(|k| k.poly.iter().map(|p| (key(p.x), key(p.y))).collect()).collect() };
    if keepouts(before) != keepouts(after) {
        c.notes.push(format!("keep-out areas: {} → {}, or drawn anew", before.keepouts.len(), after.keepouts.len()));
    }
    let ink = |b: &Board| -> (BTreeSet<Stroke>, Vec<Lettering>, usize) {
        (
            b.silk.iter().map(|l| (key(l.a.x), key(l.a.y), key(l.b.x), key(l.b.y), l.back)).collect(),
            b.texts.iter().map(|t| (t.text.clone(), key(t.pos.x), key(t.pos.y), key(t.height), t.back)).collect(),
            b.ink.len(),
        )
    };
    if ink(before) != ink(after) {
        c.notes.push("drawings or texts on the board itself".into());
    }
    for m in &after.marks {
        match before.marks.iter().find(|o| o.kind == m.kind) {
            None => c.notes.push(format!("a mark that was not there: {}", m.kind)),
            Some(o) if o.back != m.back || o.area.center().dist(m.area.center()) > 0.005 => c.notes.push(format!("the mark '{}' stands elsewhere", m.kind)),
            Some(_) => {}
        }
    }
    for o in before.marks.iter().filter(|o| !after.marks.iter().any(|m| m.kind == o.kind)) {
        c.notes.push(format!("the mark '{}' is gone", o.kind));
    }

    // The rules the board is made by.
    let (r, s) = (&before.rules, &after.rules);
    for (name, a, b) in [
        ("clearance", r.clearance, s.clearance),
        ("track width", r.track_width, s.track_width),
        ("via diameter", r.via_dia, s.via_dia),
        ("via drill", r.via_drill, s.via_drill),
        ("clearance to the edge", r.edge_clearance, s.edge_clearance),
        ("clearance to holes", r.hole_clearance, s.hole_clearance),
    ] {
        if key(a) != key(b) {
            c.notes.push(format!("design rules: {name} {a} → {b} mm"));
        }
    }
    for k in &after.classes {
        match before.classes.iter().find(|o| o.name == k.name) {
            None => c.notes.push(format!("a net class that was not there: {} (track {}, clearance {})", k.name, k.track_width, k.clearance)),
            Some(o) if o != k => c.notes.push(format!("net class {}: track {} → {}, clearance {} → {}, via {}/{} → {}/{}", k.name, o.track_width, k.track_width, o.clearance, k.clearance, o.via_dia, o.via_drill, k.via_dia, k.via_drill)),
            Some(_) => {}
        }
    }
    for o in before.classes.iter().filter(|o| !after.classes.iter().any(|k| k.name == o.name)) {
        c.notes.push(format!("the net class {} is gone", o.name));
    }
    let mut moved: Vec<String> = Vec::new();
    for (name, &i) in &nn {
        if let Some(&o) = on.get(name) {
            let (a, b) = (before.class_of(o).name, after.class_of(i).name);
            if a != b {
                moved.push(format!("{name} ({a} → {b})"));
            }
        }
    }
    if !moved.is_empty() {
        let v: Vec<&str> = moved.iter().map(|s| s.as_str()).collect();
        c.notes.push(format!("nets in another class: {}", few(&v)));
    }
    if before.apart != after.apart || before.among != after.among || before.part_apart != after.part_apart {
        c.notes.push("what the classes wish to keep apart".into());
    }
    c
}

fn copper_text(c: &Copper) -> String {
    if c.tracks == 0 && c.vias == 0 {
        return "no copper".into();
    }
    let widths: Vec<String> = c.widths.iter().map(|w| format!("{w}")).collect();
    let layers: Vec<String> = c.layers.iter().map(|(l, mm)| format!("{} {:.1}", l.trim_end_matches(".Cu"), mm)).collect();
    format!("{} track(s) {:.1} mm ({}), width {}, {} via(s)", c.tracks, c.length, layers.join(" + "), widths.join("/"), c.vias)
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty() && self.nets.is_empty() && self.notes.is_empty()
    }

    /// The parts that stand elsewhere than they did.
    pub fn moved(&self) -> Vec<&str> {
        self.parts.iter().filter(|p| p.from.is_some() && p.to.is_some() && !p.what.starts_with("texts") && !p.what.starts_with("locked") && !p.what.starts_with("unlocked")).map(|p| p.refdes.as_str()).collect()
    }

    /// All of it in a few words.
    pub fn headline(&self) -> String {
        let mut v = Vec::new();
        if !self.parts.is_empty() {
            v.push(format!("{} part(s)", self.parts.len()));
        }
        if !self.nets.is_empty() {
            v.push(format!("the copper of {} net(s)", self.nets.len()));
        }
        if !self.notes.is_empty() {
            v.push(format!("{} other thing(s)", self.notes.len()));
        }
        if v.is_empty() {
            "nothing".into()
        } else {
            v.join(", ")
        }
    }

    /// One line per change, for a person to read.
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        for p in &self.parts {
            let detail = match (p.from, p.to) {
                (Some(a), Some(b)) if a.0.dist(b.0) > 0.005 || turn(a.1, b.1).abs() > 0.01 => {
                    let mut d = format!(": ({:.2}, {:.2}) → ({:.2}, {:.2}), {:.2} mm", a.0.x, a.0.y, b.0.x, b.0.y, a.0.dist(b.0));
                    if turn(a.1, b.1).abs() > 0.01 {
                        d.push_str(&format!(", {:.0}° → {:.0}°", a.1, b.1));
                    }
                    d
                }
                _ => String::new(),
            };
            out.push(format!("part  {} {}{}", p.refdes, p.what, detail));
        }
        for n in &self.nets {
            let class = if n.class == "Default" || n.class.is_empty() { String::new() } else { format!(" ({})", n.class) };
            out.push(format!("net   {}{}: {} → {}; pieces kept {}, new {}, gone {}", n.name, class, copper_text(&n.before), copper_text(&n.after), n.kept, n.added, n.removed));
        }
        out.extend(self.notes.iter().map(|n| format!("else  {n}")));
        out
    }

    pub fn to_json(&self) -> Json {
        let at = |s: Option<(Pt, f64, bool)>| match s {
            Some((p, rot, back)) => Json::obj(vec![("x", p.x.into()), ("y", p.y.into()), ("rot", rot.into()), ("back", back.into())]),
            None => Json::Null,
        };
        let copper = |c: &Copper| {
            Json::obj(vec![
                ("tracks", c.tracks.into()),
                ("mm", ((c.length * 100.0).round() / 100.0).into()),
                ("vias", c.vias.into()),
                ("widths", Json::Arr(c.widths.iter().map(|w| (*w).into()).collect())),
                ("layers", Json::Arr(c.layers.iter().map(|(l, mm)| Json::Arr(vec![l.as_str().into(), ((mm * 100.0).round() / 100.0).into()])).collect())),
            ])
        };
        Json::obj(vec![
            ("headline", self.headline().into()),
            ("lines", Json::Arr(self.lines().into_iter().map(Json::from).collect())),
            ("parts", Json::Arr(self.parts.iter().map(|p| Json::obj(vec![("ref", p.refdes.as_str().into()), ("what", p.what.as_str().into()), ("from", at(p.from)), ("to", at(p.to))])).collect())),
            ("nets", Json::Arr(self.nets.iter().map(|n| Json::obj(vec![("name", n.name.as_str().into()), ("class", n.class.as_str().into()), ("before", copper(&n.before)), ("after", copper(&n.after)), ("kept", n.kept.into()), ("added", n.added.into()), ("removed", n.removed.into())])).collect())),
            ("notes", Json::Arr(self.notes.iter().map(|n| n.as_str().into()).collect())),
        ])
    }
}

/// The board as the last restore point holds it. None: no point holds it yet.
pub fn last_board(path: &Path) -> Option<Board> {
    let project = Project::of(path);
    let text = project.last_text(path)?;
    let (pro, dru) = (project.last_text(&path.with_extension("kicad_pro")), project.last_text(&path.with_extension("kicad_dru")));
    crate::kicad::from_texts(&text, pro.as_deref(), dru.as_deref()).ok().map(|(b, _)| b)
}

/// What was changed in the board file, or in the project beside it, since the last restore
/// point. None: the files are as the point has them, or no point has them yet.
pub fn since_last_point(path: &Path) -> Result<Option<Changes>, String> {
    // Outside the workspace nothing is recorded, so there is nothing to hold the board against.
    if !crate::workspace::holds(path) || !Project::of(path).changed_outside() {
        return Ok(None);
    }
    let Some(before) = last_board(path) else { return Ok(None) };
    let (after, _) = crate::kicad::load(path)?;
    Ok(Some(between(&before, &after)))
}

/// Whether KiCad has the board open now: its lock file lies beside the board.
pub fn open_in_kicad(path: &Path) -> bool {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_string()) else { return false };
    path.with_file_name(format!("~{name}.lck")).exists()
}

/// Refuse to write a board KiCad has open: one of the two would write over the other's work.
pub fn not_open(path: &Path) -> Result<(), String> {
    if !open_in_kicad(path) {
        return Ok(());
    }
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    Err(format!(
        "KiCad has {name} open: close it there first, so that the two do not write over each other \
         (when KiCad is not running, the lock file ~{name}.lck beside it was left by a crash: delete it)"
    ))
}

/// Take the board as the person left it: it becomes a restore point. With `lock`, the parts
/// they moved are locked first, so that placing again leaves them where they were put.
pub fn take(path: &Path, changes: &Changes, lock: bool, note: &str) -> Result<crate::project::Point, String> {
    let (mut board, mut doc) = crate::kicad::load(path)?;
    let mut write = false;
    if lock {
        let moved = changes.moved();
        for p in board.parts.iter_mut().filter(|p| moved.contains(&p.refdes.as_str()) && !p.locked) {
            p.locked = true;
            write = true;
        }
    }
    // A released board that was changed is a trial of the next revision from now on.
    if !changes.is_empty() {
        if let Some((b, d, _)) = crate::release::moved_on(&board, &doc, path)? {
            (board, doc, write) = (b, d, true);
        }
    }
    if write {
        crate::kicad::save(&board, &doc, path, &crate::kicad::SaveOptions::default())?;
        board = crate::kicad::load(path)?.0;
    }
    let rep = crate::drc::check(&board);
    let note = if note.is_empty() { format!("edited by hand: {}", changes.headline()) } else { note.to_string() };
    Project::of(path).save_point("kicad", &note, Json::Null, crate::project::characterize(&board, &rep))
}

/// Put the board back as the last restore point has it. What the person made is kept as a
/// restore point first, so it can be brought back.
pub fn put_back(path: &Path, changes: &Changes) -> Result<crate::project::Point, String> {
    let project = Project::of(path);
    let files: Vec<(std::path::PathBuf, Option<String>)> = [path.to_path_buf(), path.with_extension("kicad_pro"), path.with_extension("kicad_dru")].into_iter().map(|f| (f.clone(), project.last_text(&f))).collect();
    if files[0].1.is_none() {
        return Err("no restore point holds the board as it was".into());
    }
    let aside = take(path, changes, false, &format!("edited by hand and set aside: {}", changes.headline()))?;
    for (f, text) in &files {
        if let Some(t) = text {
            std::fs::write(f, t).map_err(|e| format!("{}: {e}", f.display()))?;
        }
    }
    let (board, _) = crate::kicad::load(path)?;
    let rep = crate::drc::check(&board);
    project.save_point("restore", &format!("back to before the edit by hand, which is kept as #{}", aside.id), Json::Null, crate::project::characterize(&board, &rep))
}
