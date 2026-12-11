// SPDX-License-Identifier: Apache-2.0
//! The texts of a small part put beside it: its reference, value and whatever else it shows, level
//! and one under the other on one side of the part, where they lie on nothing. A text has a box
//! as a footprint has a courtyard, and no box may reach into another, a part, a pin or a wire.
//!
//! A part with two or three pins has its texts placed so; a chip or a connector keeps them where
//! its library put them, and `tidy` moves one of those only as far as it must.

use super::*;

/// How high a line of text of the usual size is drawn, and how far its strokes begin from the
/// point it is set from.
pub(super) const LINE: f64 = 1.3;
const INSET: f64 = 0.4;
/// From one line to the next, and from the part to its texts.
const PITCH: f64 = 1.905;
const GAP: f64 = 0.635;
/// What two boxes keep between them.
pub(super) const ROOM: f64 = 0.3;

/// Where one text goes: the point it is set from, whether it stands upright, and the side it
/// runs to from its point (-1 on to the right or up, 1 back to the left or down, 0 about it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Spot {
    pub at: P,
    pub upright: bool,
    pub just: i8,
}

impl Spot {
    /// The box a text `w` long and `h` high takes when it is set so.
    pub(super) fn bbox(&self, w: f64, h: f64) -> [f64; 4] {
        let (from, to) = match self.just {
            -1 => (INSET, INSET + w),
            1 => (-INSET - w, -INSET),
            _ => (-w / 2.0, w / 2.0),
        };
        let (x, y) = self.at;
        if self.upright {
            [x - h / 2.0, y - to, x + h / 2.0, y - from]
        } else {
            [x + from, y - h / 2.0, x + to, y + h / 2.0]
        }
    }
}

/// A text a part shows: the field's name, how long and high it is drawn, and where it lies now.
#[derive(Clone, Debug)]
pub(super) struct Shown {
    pub name: String,
    pub w: f64,
    pub h: f64,
    pub bbox: [f64; 4],
    pub upright: bool,
}

/// How long a text is drawn, at the most: KiCad's widest letters take this much each.
pub(super) fn length(text: &str, size: f64) -> f64 {
    text.chars().count() as f64 * size * 0.92
}

fn turn_of(sym: &Sx) -> (i64, bool, bool) {
    let (_, _, rot) = at3(sym);
    let m = sym.child("mirror").and_then(|m| m.text(1)).unwrap_or("");
    ((rot.round() as i64).rem_euclid(360), m == "x", m == "y")
}

/// Whether KiCad draws a field of a part turned and mirrored so from the other end: a text set
/// from its left then ends at its point.
fn other_end(rot: i64, mirror_x: bool, mirror_y: bool, upright: bool) -> bool {
    let turned = rot % 180 == 90;
    if upright {
        (rot == if turned { 270 } else { 180 }) != mirror_x
    } else {
        (rot == if turned { 90 } else { 180 }) != mirror_y
    }
}

/// The sides of a part in the order its texts are tried on them: the sides no pin leaves from
/// first, right before left before above before below.
fn sides(body: &[f64; 4], pins: &[(P, P)]) -> Vec<usize> {
    let mut taken = [false; 4];
    for (out, _) in pins {
        let side = if out.0 > body[2] + 0.01 {
            0
        } else if out.0 < body[0] - 0.01 {
            1
        } else if out.1 < body[1] - 0.01 {
            2
        } else {
            3
        };
        taken[side] = true;
    }
    let mut v: Vec<usize> = (0..4).filter(|s| !taken[*s]).collect();
    v.extend((0..4).filter(|s| taken[*s]));
    v
}

/// Every way the texts may stand beside the part, the best first: level before upright, a side
/// without pins before one with, in the middle of the side before along it.
fn arrangements(body: &[f64; 4], pins: &[(P, P)], sizes: &[(f64, f64)]) -> Vec<Vec<Spot>> {
    let n = sizes.len();
    let (cx, cy) = ((body[0] + body[2]) / 2.0, (body[1] + body[3]) / 2.0);
    let r2 = |v: f64| (v * 100.0).round() / 100.0;
    let mut out: Vec<(f64, Vec<Spot>)> = Vec::new();
    for (rank, side) in sides(body, pins).into_iter().enumerate() {
        let along = if side < 2 { body[3] - body[1] } else { body[2] - body[0] };
        let steps = ((along / 2.0 + 3.81) / GAP).ceil() as i32;
        for step in -steps..=steps {
            let s = step as f64 * GAP;
            let cost = rank as f64 * 3.0 + s.abs();
            let level: Vec<Spot> = (0..n)
                .map(|i| {
                    let row = i as f64 - (n as f64 - 1.0) / 2.0;
                    let (at, just) = match side {
                        0 => ((body[2] + GAP, cy + s + row * PITCH), -1),
                        1 => ((body[0] - GAP, cy + s + row * PITCH), 1),
                        2 => ((cx + s, body[1] - GAP - LINE / 2.0 - (n - 1 - i) as f64 * PITCH), 0),
                        _ => ((cx + s, body[3] + GAP + LINE / 2.0 + i as f64 * PITCH), 0),
                    };
                    Spot { at: (r2(at.0), r2(at.1)), upright: false, just }
                })
                .collect();
            out.push((cost, level));
            if side < 2 {
                let upright: Vec<Spot> = (0..n)
                    .map(|i| {
                        let x = if side == 0 { body[2] + GAP + LINE / 2.0 + i as f64 * PITCH } else { body[0] - GAP - LINE / 2.0 - (n - 1 - i) as f64 * PITCH };
                        Spot { at: (r2(x), r2(cy + s)), upright: true, just: 0 }
                    })
                    .collect();
                out.push((cost + 50.0, upright));
            }
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|x| x.1).collect()
}

/// The best places for a part's texts where `hit` says every box is clear.
pub(super) fn settle(body: &[f64; 4], pins: &[(P, P)], sizes: &[(f64, f64)], hit: &dyn Fn(&[f64; 4]) -> bool) -> Option<Vec<Spot>> {
    arrangements(body, pins, sizes).into_iter().find(|a| a.iter().zip(sizes).all(|(s, (w, h))| !hit(&s.bbox(*w, *h))))
}

/// Whether the texts of one part stand apart: farther from each other than lines of one block.
pub(super) fn apart(boxes: &[[f64; 4]]) -> bool {
    let gap = |a: &[f64; 4], b: &[f64; 4]| (b[0] - a[2]).max(a[0] - b[2]).max(0.0).hypot((b[1] - a[3]).max(a[1] - b[3]).max(0.0));
    boxes.iter().enumerate().any(|(i, a)| boxes.len() > 1 && boxes.iter().enumerate().filter(|(j, _)| *j != i).all(|(_, b)| gap(a, b) > 2.0))
}

/// A part whose texts are placed as a block: two or three pins and a small body.
pub(super) fn small(d: &Drawing) -> bool {
    !d.pins.is_empty() && d.pins.len() <= 3 && d.body.is_none_or(|b| (b[2] - b[0]).max(b[3] - b[1]) <= 10.16)
}

/// The body the texts stand beside: the drawing, or the pins where nothing is drawn.
pub(super) fn body_of(d: &Drawing) -> [f64; 4] {
    d.body.unwrap_or_else(|| {
        let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for (_, a, c) in &d.pins {
            for p in [a, c] {
                b = [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)];
            }
        }
        b
    })
}

/// Write a field's place into its symbol: the point, the turn and the side that make KiCad draw
/// it as the spot says, however the part is turned and mirrored.
pub(super) fn put(sym: &mut Sx, field: &str, spot: &Spot) {
    let (rot, mx, my) = turn_of(sym);
    let turned = rot % 180 == 90;
    let angle = if spot.upright != turned { 90.0 } else { 0.0 };
    let from_left = (spot.just == -1) != other_end(rot, mx, my, spot.upright);
    let Some(v) = sym.items_mut() else { return };
    // Placed on purpose now: KiCad is not to put the fields back where it would.
    v.retain(|x| x.head() != "fields_autoplaced");
    let Some(p) = v.iter_mut().find(|x| x.head() == "property" && x.text(1) == Some(field)) else { return };
    if let Some(a) = p.child_mut("at") {
        *a = at(spot.at.0, spot.at.1, angle);
    }
    if let Some(fx) = p.child_mut("effects").and_then(|f| f.items_mut()) {
        fx.retain(|x| x.head() != "justify");
        if spot.just != 0 {
            let after = fx.iter().position(|x| x.head() == "font").map_or(fx.len(), |i| i + 1);
            fx.insert(after, Sx::list("justify", vec![Sx::atom(if from_left { "left" } else { "right" })]));
        }
    }
}

/// Whether a part's value only repeats the name of its symbol (`SolderJumper_2_Bridged`,
/// `TestPoint`): it tells the reader nothing the reference does not. A resistor's, a
/// capacitor's or an inductor's value must be given, so theirs is never taken for one.
pub(super) fn names_itself(sym: &Sx, reference: &str) -> bool {
    let kind: String = reference.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if matches!(kind.as_str(), "R" | "C" | "L" | "FB" | "RN") {
        return false;
    }
    let name = sym.child("lib_id").and_then(|l| l.text(1)).map(|l| l.rsplit(':').next().unwrap_or(l)).unwrap_or("");
    let value = sym.children("property").find(|p| p.prop_name() == Some("Value")).and_then(|p| p.prop_value()).unwrap_or("");
    !name.is_empty() && value == name
}

/// Hide a field of a symbol: KiCad's own mark in its text effects.
pub(super) fn hide(sym: &mut Sx, field: &str) {
    let Some(v) = sym.items_mut() else { return };
    let Some(p) = v.iter_mut().find(|x| x.head() == "property" && x.text(1) == Some(field)) else { return };
    if let Some(fx) = p.child_mut("effects").and_then(|f| f.items_mut()) {
        if !fx.iter().any(|x| x.head() == "hide") {
            fx.push(Sx::list("hide", vec![Sx::atom("yes")]));
        }
    }
}

impl Doc {
    /// The texts a symbol shows and where each lies, by its length in letters: near enough to
    /// keep things off each other without asking KiCad to draw the sheet.
    pub(super) fn shown(&self, sym: &Sx) -> Vec<Shown> {
        let (rot, mx, my) = turn_of(sym);
        let turned = rot % 180 == 90;
        let (reference, _) = self.instance(sym);
        let mut v = Vec::new();
        for f in sym.children("property") {
            let name = f.prop_name().unwrap_or("").to_string();
            let text = if name == "Reference" { reference.clone() } else { f.prop_value().unwrap_or("").to_string() };
            if schematic::hidden(f) || f.child("hide").is_some_and(|h| h.text(1) != Some("no")) || text.is_empty() || text == "~" {
                continue;
            }
            let fx = f.child("effects");
            let size = fx.and_then(|e| e.child("font")).and_then(|t| t.child("size")).map(|z| num(z, 1)).filter(|z| *z > 0.0).unwrap_or(1.27);
            let (x, y, a) = at3(f);
            let upright = ((a.round() as i64).rem_euclid(180) == 90) != turned;
            let side = fx.and_then(|e| e.child("justify")).map(|j| if j.flag("left") { -1 } else if j.flag("right") { 1 } else { 0 }).unwrap_or(0);
            let just = if other_end(rot, mx, my, upright) { -side } else { side };
            let (w, h) = (length(&text, size), LINE * size / 1.27);
            v.push(Shown { name, w, h, bbox: Spot { at: (x, y), upright, just }.bbox(w, h), upright });
        }
        v
    }

    /// What a part's texts keep off, but for the texts of the part itself (item `own`): parts,
    /// their pins, supply symbols, wires, sheets, names and the texts of the other parts.
    fn text_obstacles(&self, own: usize) -> Vec<[f64; 4]> {
        let line = |a: P, b: P| [a.0.min(b.0) - 0.075, a.1.min(b.1) - 0.075, a.0.max(b.0) + 0.075, a.1.max(b.1) + 0.075];
        let mut v: Vec<[f64; 4]> = Vec::new();
        for d in self.drawings() {
            v.extend(d.body);
            v.extend(d.pins.iter().map(|(_, a, b)| line(*a, *b)));
        }
        v.extend(self.placed().into_iter().filter(|p| p.power).map(|p| p.bbox));
        for (i, it) in self.items().iter().enumerate() {
            match it.head() {
                "wire" | "bus" => v.extend(wire_pts(it).windows(2).map(|s| line(s[0], s[1]))),
                "sheet" => {
                    let (x, y, _) = at3(it);
                    let s = it.child("size").map(|s| (num(s, 1), num(s, 2))).unwrap_or((0.0, 0.0));
                    v.push([x, y, x + s.0, y + s.1]);
                }
                "label" | "global_label" | "hierarchical_label" => v.push(label_box(it)),
                "text" => {
                    let (x, y, _) = at3(it);
                    let size = label_size(it);
                    v.push([x, y - size * 1.2, x + length(it.text(1).unwrap_or(""), size), y]);
                }
                "symbol" if i != own => v.extend(self.shown(it).into_iter().map(|s| s.bbox)),
                _ => {}
            }
        }
        v
    }

    /// The texts of the small parts among `items` put beside them: of every one when `always`,
    /// else of those whose texts lie on something, stand upright or stand apart. Says what moved.
    pub(super) fn settle_fields(&mut self, items: &[usize], always: bool) {
        let [pw, ph] = self.sch.sheets.iter().find(|s| s.path == self.paths[0]).map(|s| s.paper).unwrap_or([297.0, 210.0]);
        for d in self.drawings().into_iter().filter(|d| items.contains(&d.item) && small(d)) {
            let sym = &self.items()[d.item];
            if names_itself(sym, &d.reference) && self.shown(sym).iter().any(|f| f.name == "Value") {
                let value = sym.children("property").find(|p| p.prop_name() == Some("Value")).and_then(|p| p.prop_value()).unwrap_or("").to_string();
                hide(&mut self.root.items_mut().unwrap()[d.item], "Value");
                self.said.push(format!("texts      {}: value \"{value}\" is the symbol's own name, hidden (set {} --value gives one that tells something)", d.reference, d.reference));
            }
            let shown = self.shown(&self.items()[d.item]);
            if shown.is_empty() {
                continue;
            }
            let others = self.text_obstacles(d.item);
            let hits = |b: &[f64; 4]| others.iter().any(|o| b[0] < o[2] + ROOM && o[0] < b[2] + ROOM && b[1] < o[3] + ROOM && o[1] < b[3] + ROOM) || b[0] < 12.7 || b[1] < 12.7 || b[2] > pw - 12.7 || b[3] > ph - 12.7;
            let boxes: Vec<[f64; 4]> = shown.iter().map(|s| s.bbox).collect();
            let each_other = (0..boxes.len()).any(|i| (0..i).any(|j| overlaps(&boxes[i], &boxes[j])));
            if !always && !each_other && !shown.iter().any(|s| s.upright || hits(&s.bbox)) && !apart(&boxes) {
                continue;
            }
            let pins: Vec<(P, P)> = d.pins.iter().map(|(_, a, b)| (*a, *b)).collect();
            let sizes: Vec<(f64, f64)> = shown.iter().map(|s| (s.w, s.h)).collect();
            let Some(spots) = settle(&body_of(&d), &pins, &sizes, &hits) else { continue };
            if spots.iter().zip(&shown).all(|(s, f)| s.bbox(f.w, f.h).iter().zip(&f.bbox).all(|(a, b)| (a - b).abs() < 0.02)) {
                continue;
            }
            let sym = &mut self.root.items_mut().unwrap()[d.item];
            for (s, f) in spots.iter().zip(&shown) {
                put(sym, &f.name, s);
            }
            self.said.push(format!("texts      {}: {} beside it", d.reference, shown.iter().map(|f| f.name.to_lowercase()).collect::<Vec<_>>().join(" and ")));
        }
    }

    /// The same for parts by their references.
    pub(super) fn settle_fields_of(&mut self, refs: &[String], always: bool) {
        let items: Vec<usize> = self.placed().into_iter().filter(|p| !p.power && refs.contains(&p.reference)).map(|p| p.item).collect();
        self.settle_fields(&items, always);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An upright resistor has its texts level at its right, one under the other; with a wire
    /// there, at its left; and a level one has them above it.
    #[test]
    fn texts_stand_level_beside_the_part() {
        let body = [99.0, 96.0, 101.0, 104.0];
        let pins = [((100.0, 92.0), (100.0, 96.0)), ((100.0, 108.0), (100.0, 104.0))];
        let sizes = [(3.0, LINE), (4.0, LINE)];
        let free = settle(&body, &pins, &sizes, &|_| false).unwrap();
        assert!(free.iter().all(|s| !s.upright && s.just == -1 && s.at.0 > 101.0), "{free:?}");
        assert!(free[0].at.1 < 100.0 && free[1].at.1 > 100.0 && (free[1].at.1 - free[0].at.1 - PITCH).abs() < 0.01, "{free:?}");
        let wire = [103.0, 90.0, 103.2, 110.0];
        let left = settle(&body, &pins, &sizes, &|b| overlaps(b, &wire)).unwrap();
        assert!(left.iter().all(|s| !s.upright && s.just == 1 && s.at.0 < 99.0), "{left:?}");
        let level = [((92.0, 100.0), (96.0, 100.0)), ((108.0, 100.0), (104.0, 100.0))];
        let above = settle(&[96.0, 99.0, 104.0, 101.0], &level, &sizes, &|_| false).unwrap();
        assert!(above.iter().all(|s| !s.upright && s.just == 0 && s.at.1 < 99.0) && above[0].at.1 < above[1].at.1, "{above:?}");
    }

    /// KiCad draws a field from its other end when the part is turned half round or mirrored:
    /// the side written is the one that makes the text run the way wanted.
    #[test]
    fn a_text_runs_the_way_said_however_the_part_is_turned() {
        for (rot, mirror, angle, side) in [(0, "", "0", "left"), (180, "", "0", "right"), (0, "y", "0", "right"), (90, "", "90", "right"), (270, "", "90", "left"), (90, "y", "90", "left")] {
            let m = if mirror.is_empty() { String::new() } else { format!("(mirror {mirror})") };
            let mut sym = Sx::parse(&format!("(symbol (lib_id \"Device:R\") (at 10 10 {rot}) {m} (fields_autoplaced yes) (property \"Value\" \"1k\" (at 0 0 0) (effects (font (size 1.27 1.27)) (justify right))))")).unwrap();
            put(&mut sym, "Value", &Spot { at: (12.0, 10.0), upright: false, just: -1 });
            let p = sym.child("property").unwrap();
            assert_eq!(p.child("at").unwrap().text(3), Some(angle), "rot {rot} {mirror}");
            assert!(p.child("effects").unwrap().child("justify").unwrap().flag(side), "rot {rot} {mirror}: {}", p.write());
            assert!(sym.child("fields_autoplaced").is_none());
        }
    }
}
