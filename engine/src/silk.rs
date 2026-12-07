// SPDX-License-Identifier: Apache-2.0
//! The silkscreen: what is printed on the board for people to read.
//!
//! Two things. A look at the silkscreen as it stands (`report`): every reference text, where it
//! lands, and whether it can be read there. A text is no use under a pad's solder, on top of
//! another text, off the board or too small for the print.
//!
//! And a placer of names (`plan`, `apply`). Every part's name goes beside the part where there is
//! room. Where there is none a neighbour's name is moved over, the name stands a little way off
//! with a line to its part, or a crowd of parts is named in a table beside it, the names laid out
//! as the parts stand. What still finds no room gets no name: a name that cannot be read is worse
//! than none.

use crate::board::{Board, PadKind, Part};
use crate::geom::{dist_seg_seg, Aabb, Pt, RBox};
use crate::kicad::Doc;
use crate::rng::Rng;
use crate::sexpr::Sx;
use std::collections::HashMap;

/// Smallest text the maker prints legibly, by default: height of a capital, mm.
pub const MIN_HEIGHT: f64 = 0.8;

#[derive(Debug, Default)]
pub struct Report {
    /// Reference texts on the silkscreen, shown and hidden.
    pub shown: usize,
    pub hidden: usize,
    /// Parts that have no reference text on the silkscreen at all.
    pub none: usize,
    /// Of the shown ones: (part, why), one line per trouble.
    pub too_small: Vec<String>,
    pub on_pads: Vec<String>,
    pub on_text: Vec<(String, String)>,
    pub off_board: Vec<String>,
    /// Shown texts with nothing wrong.
    pub clean: usize,
    /// Strokes of footprint drawings, for the size of the picture.
    pub strokes: usize,
}

pub fn corners(b: &RBox) -> [Pt; 4] {
    [Pt::new(-b.hx, -b.hy), Pt::new(b.hx, -b.hy), Pt::new(b.hx, b.hy), Pt::new(-b.hx, b.hy)].map(|p| b.c + crate::geom::rot(p, b.rot))
}

/// Do two boxes overlap? Turned any way.
pub fn overlap(a: &RBox, b: &RBox) -> bool {
    if a.c.dist(b.c) > a.hx.hypot(a.hy) + b.hx.hypot(b.hy) {
        return false;
    }
    let (ca, cb) = (corners(a), corners(b));
    if ca.iter().any(|p| b.sdf(*p) < 0.0) || cb.iter().any(|p| a.sdf(*p) < 0.0) {
        return true;
    }
    (0..4).any(|i| (0..4).any(|j| dist_seg_seg(ca[i], ca[(i + 1) % 4], cb[j], cb[(j + 1) % 4]) < 1e-9))
}

/// Judge the reference texts as they stand.
pub fn report(board: &Board, min_height: f64) -> Report {
    let mut rep = Report::default();
    let pads = board.abs_pads();
    let bb = board.bbox();
    // Every shown reference with its box and side.
    let mut boxes: Vec<(String, RBox, bool)> = Vec::new();
    for part in &board.parts {
        rep.strokes += part.silk.len();
        let refs: Vec<_> = part.texts.iter().filter(|t| t.reference).collect();
        if refs.is_empty() {
            rep.none += 1;
        }
        for t in refs {
            if t.hidden {
                rep.hidden += 1;
                continue;
            }
            rep.shown += 1;
            boxes.push((part.refdes.clone(), t.bounds(part.pos, part.rot), t.back));
            if t.height < min_height - 1e-9 {
                rep.too_small.push(format!("{} ({} mm)", part.refdes, t.height));
            }
        }
    }
    rep.strokes += board.silk.len();
    let n = board.layers.len();
    let mut bad = vec![false; boxes.len()];
    for (i, (name, b, back)) in boxes.iter().enumerate() {
        let layer = if *back { n.saturating_sub(1) } else { 0 };
        // Solder: pads on that side, and through holes on either.
        if pads.iter().any(|p| (p.kind != PadKind::Smd || p.layers & (1 << layer) != 0) && overlap(b, &p.shape)) {
            rep.on_pads.push(name.clone());
            bad[i] = true;
        }
        if corners(b).iter().any(|p| p.x < bb.lo.x || p.x > bb.hi.x || p.y < bb.lo.y || p.y > bb.hi.y) {
            rep.off_board.push(name.clone());
            bad[i] = true;
        }
        for (j, (other, c, back2)) in boxes.iter().enumerate().skip(i + 1) {
            if back == back2 && overlap(b, c) {
                rep.on_text.push((name.clone(), other.clone()));
                bad[i] = true;
                bad[j] = true;
            }
        }
    }
    for (i, (_, _, _)) in boxes.iter().enumerate() {
        let small = board.parts.iter().any(|p| p.refdes == boxes[i].0 && p.texts.iter().any(|t| t.reference && !t.hidden && t.height < min_height - 1e-9));
        if !bad[i] && !small {
            rep.clean += 1;
        }
    }
    rep
}

// ---------------------------------------------------------------------------------------------
// Placing the reference texts
// ---------------------------------------------------------------------------------------------


/// How the reference texts are placed.
#[derive(Clone, Debug)]
pub struct SilkParams {
    /// No text is made smaller than this: height of a capital, mm.
    pub min_height: f64,
    /// The height used where there is room.
    pub height: f64,
    /// Vias are covered by solder mask, so ink may go over them.
    pub over_vias: bool,
    /// Ink keeps this far from pads, mm.
    pub pad_gap: f64,
    /// A text that finds no room beside its part may stand up to this far away, joined to the
    /// part by a line. 0: no such texts.
    pub leader: f64,
    /// Parts in a crowd that get no text of their own are named in a table beside the crowd,
    /// laid out as the parts are.
    pub matrix: bool,
}

impl Default for SilkParams {
    fn default() -> SilkParams {
        SilkParams { min_height: MIN_HEIGHT, height: 1.0, over_vias: true, pad_gap: 0.15, leader: 5.0, matrix: true }
    }
}

/// Where a reference text goes: its middle on the board, its angle there, its height.
#[derive(Clone, Debug)]
pub struct Decal {
    pub at: Pt,
    pub rot: f64,
    pub height: f64,
}

/// A table of names beside a crowd of parts.
#[derive(Clone, Debug)]
pub struct Table {
    pub back: bool,
    /// The frame, as two corners.
    pub lo: Pt,
    pub hi: Pt,
    /// Name, middle and height of each entry.
    pub cells: Vec<(String, Pt, f64)>,
    /// A line from the table to the crowd, when there is a clear way for one.
    pub tie: Option<(Pt, Pt)>,
    pub parts: Vec<usize>,
}

#[derive(Debug, Default)]
pub struct Plan {
    /// Per part: the text beside it or at the end of a line; None hides the part's own text.
    pub decals: Vec<Option<Decal>>,
    /// Lines from a text standing apart to its part: (part, from, to, back).
    pub leaders: Vec<(usize, Pt, Pt, bool)>,
    pub tables: Vec<Table>,
    /// Counts, for the report.
    pub beside: usize,
    pub led: usize,
    pub tabled: usize,
    /// Parts left without a name anywhere.
    pub omitted: Vec<usize>,
    /// Parts that are not named at all: holes, marks, parts without a reference.
    pub skipped: usize,
}

/// Width of a stroke of text of this height.
pub(crate) fn stroke(height: f64) -> f64 {
    (0.15 * height).max(0.12)
}

/// The box a text of `n` letters and this height takes, standing at `at`, turned by `rot`.
pub(crate) fn text_box(n: usize, height: f64, at: Pt, rot: f64) -> RBox {
    RBox { c: at, hx: n.max(1) as f64 * height * 0.43 + stroke(height) / 2.0, hy: height / 2.0 + stroke(height) / 2.0, r: 0.0, rot }
}

pub(crate) fn grown(b: &RBox, d: f64) -> RBox {
    RBox { hx: b.hx + d, hy: b.hy + d, ..*b }
}

pub(crate) fn line_box(a: Pt, b: Pt, width: f64) -> RBox {
    let d = b - a;
    RBox { c: Pt::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0), hx: d.len() / 2.0, hy: width / 2.0, r: 0.0, rot: -d.y.atan2(d.x).to_degrees() }
}

/// Boxes to keep clear of, found fast by where they are.
#[derive(Default)]
pub(crate) struct Field {
    boxes: Vec<RBox>,
    /// A box taken away again stays in the list, switched off.
    off: Vec<bool>,
    cells: HashMap<(i32, i32), Vec<usize>>,
}

impl Field {
    const CELL: f64 = 3.0;

    fn span(b: &RBox) -> (i32, i32, i32, i32) {
        let a = b.aabb();
        ((a.lo.x / Self::CELL).floor() as i32, (a.lo.y / Self::CELL).floor() as i32, (a.hi.x / Self::CELL).floor() as i32, (a.hi.y / Self::CELL).floor() as i32)
    }

    pub(crate) fn add(&mut self, b: RBox) -> usize {
        let (x0, y0, x1, y1) = Self::span(&b);
        for x in x0..=x1 {
            for y in y0..=y1 {
                self.cells.entry((x, y)).or_default().push(self.boxes.len());
            }
        }
        self.boxes.push(b);
        self.off.push(false);
        self.boxes.len() - 1
    }

    /// Does the box touch anything, other than the boxes numbered in `but`?
    pub(crate) fn hits(&self, b: &RBox, but: &[usize]) -> bool {
        let (x0, y0, x1, y1) = Self::span(b);
        for x in x0..=x1 {
            for y in y0..=y1 {
                for &i in self.cells.get(&(x, y)).map(|v| v.as_slice()).unwrap_or(&[]) {
                    if !self.off[i] && !but.contains(&i) && overlap(b, &self.boxes[i]) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// A part gets a name when it has a reference to print and is something a person looks for.
pub(crate) fn named(part: &Part) -> bool {
    let r = &part.refdes;
    !r.is_empty() && !r.starts_with('#') && !r.contains('*') && !part.pads.is_empty() && !["H", "MH", "FID", "LOGO", "G", "REF"].iter().any(|p| r.trim_end_matches(|c: char| c.is_ascii_digit()) == *p)
}

/// Decide where every reference text goes. Nothing is changed: `apply` writes the plan.
pub fn plan(board: &Board, p: &SilkParams) -> Plan {
    let n = board.layers.len();
    let bb = board.bbox();
    let pads = board.abs_pads();
    let mut out = Plan { decals: vec![None; board.parts.len()], ..Plan::default() };

    // What ink must keep clear of, per side: pads (and holes, on both), part bodies, and vias
    // when they are not covered. Texts and lines are added as they are placed.
    let mut fields = [Field::default(), Field::default()];
    // Per part: its own body and drawing among the boxes, and the box that holds all of it.
    let mut own: Vec<Vec<usize>> = vec![Vec::new(); board.parts.len()];
    let mut extent: Vec<Aabb> = board.parts.iter().map(|q| RBox { c: q.to_abs(q.body.center()), hx: q.body.w() / 2.0, hy: q.body.h() / 2.0, r: 0.0, rot: q.rot }.aabb()).collect();
    for side in 0..2 {
        let layer = if side == 1 { n.saturating_sub(1) } else { 0 };
        for pad in &pads {
            if pad.kind != PadKind::Smd || pad.layers & (1 << layer) != 0 {
                let b = grown(&pad.shape, p.pad_gap);
                if board.parts[pad.part].back == (side == 1) {
                    for c in corners(&b) {
                        extent[pad.part].add(c);
                    }
                }
                fields[side].add(b);
            }
        }
        if !p.over_vias || board.open_vias[side] {
            for v in &board.vias {
                fields[side].add(RBox { c: v.pos, hx: v.dia / 2.0 + p.pad_gap, hy: v.dia / 2.0 + p.pad_gap, r: v.dia / 2.0, rot: 0.0 });
            }
        }
        for t in board.texts.iter().filter(|t| t.back == (side == 1) && !t.hidden && !t.placed) {
            fields[side].add(t.bounds(Pt::default(), 0.0));
        }
        // What the board says about itself keeps its room.
        for m in board.marks.iter().filter(|m| m.back == (side == 1) && !m.area.is_empty()) {
            let c = m.area.center();
            fields[side].add(RBox { c, hx: m.area.w() / 2.0 + 0.2, hy: m.area.h() / 2.0 + 0.2, r: 0.0, rot: 0.0 });
        }
    }
    for (i, part) in board.parts.iter().enumerate() {
        // A text under a part cannot be read once the part is on. The courtyard has air in it:
        // a text may stand right at its edge.
        let b = part.body;
        let (hx, hy) = ((b.w() / 2.0 - 0.2).max(0.05), (b.h() / 2.0 - 0.2).max(0.05));
        let side = part.back as usize;
        if b.area() > 0.5 * bb.area() {
            continue; // a footprint as large as the board is the board
        }
        // A part that stands over others (a shield can, a socket, a module on pin rows) hides
        // them and their names alike: what is under it is read when it is off.
        let holds = |q: &Part| q.back == part.back && {
            let d = crate::geom::unrot(q.to_abs(q.body.center()) - part.to_abs(b.center()), part.rot);
            d.x.abs() < b.w() / 2.0 && d.y.abs() < b.h() / 2.0
        };
        if board.parts.iter().enumerate().any(|(j, q)| j != i && holds(q)) {
            continue;
        }
        own[i].push(fields[side].boxes.len());
        fields[side].add(RBox { c: part.to_abs(b.center()), hx, hy, r: 0.0, rot: part.rot });
    }
    // Ink on ink blurs both: the drawings and other texts of the footprints, and what is drawn
    // on the board.
    for (i, part) in board.parts.iter().enumerate() {
        for l in &part.silk {
            let (a, c) = (part.to_abs(l.a), part.to_abs(l.b));
            if l.back == part.back {
                own[i].push(fields[l.back as usize].boxes.len());
                extent[i].add(a);
                extent[i].add(c);
            }
            fields[l.back as usize].add(if a.dist(c) < 1e-6 { RBox { c: a, hx: l.width / 2.0, hy: l.width / 2.0, r: 0.0, rot: 0.0 } } else { line_box(a, c, l.width) });
        }
        for t in part.texts.iter().filter(|t| !t.hidden && !(t.reference && named(part))) {
            fields[t.back as usize].add(t.bounds(part.pos, part.rot));
        }
    }
    for l in board.silk.iter().filter(|l| !l.placed) {
        if l.a.dist(l.b) > 1e-6 {
            fields[l.back as usize].add(line_box(l.a, l.b, l.width));
        }
    }
    let inside = |b: &RBox| corners(b).iter().all(|c| c.x >= bb.lo.x + 0.3 && c.x <= bb.hi.x - 0.3 && c.y >= bb.lo.y + 0.3 && c.y <= bb.hi.y - 0.3) && board.edges.iter().all(|e| b.dist_seg(e.0, e.1) > 0.25);

    // The parts a person looks for by name choose first: chips and connectors, anything with
    // more than two pads. Then the crowded ones: where there is little room, the best spot must
    // not go to a neighbour who has others.
    let mid: Vec<Pt> = board.parts.iter().map(|q| q.to_abs(q.body.center())).collect();
    let mut order: Vec<usize> = (0..board.parts.len()).filter(|&i| named(&board.parts[i])).collect();
    out.skipped = board.parts.len() - order.len();
    let crowd = |i: usize| (0..board.parts.len()).filter(|&j| j != i && board.parts[j].back == board.parts[i].back && mid[i].dist(mid[j]) < 5.0).count();
    let crowds: Vec<usize> = (0..board.parts.len()).map(crowd).collect();
    let major = |i: usize| board.parts[i].pads.len() > 2;
    order.sort_by(|&a, &b| major(b).cmp(&major(a)).then(crowds[b].cmp(&crowds[a])).then(a.cmp(&b)));

    // Two sizes and no more: a board with a size for every text looks restless.
    let mut heights = vec![p.height.max(p.min_height)];
    if p.height > p.min_height {
        heights.push(p.min_height);
    }

    // The best place for a part's text right beside it: above and below first, then the sides,
    // then standing, then the same pushed to the part's corners.
    let beside = |i: usize, field: &Field| -> Option<Decal> {
        let (part, body) = (&board.parts[i], extent[i]);
        let letters = part.refdes.chars().count();
        let (cx, cy) = (mid[i].x, mid[i].y);
        for &h in &heights {
            let (w, g) = (letters as f64 * h * 0.86 + stroke(h), 0.15);
            let mut tries: Vec<(Pt, f64)> = vec![
                (Pt::new(cx, body.lo.y - g - h / 2.0), 0.0),
                (Pt::new(cx, body.hi.y + g + h / 2.0), 0.0),
                (Pt::new(body.hi.x + g + w / 2.0, cy), 0.0),
                (Pt::new(body.lo.x - g - w / 2.0, cy), 0.0),
                (Pt::new(body.lo.x - g - h / 2.0, cy), 90.0),
                (Pt::new(body.hi.x + g + h / 2.0, cy), 90.0),
            ];
            for x in [body.lo.x + w / 2.0, body.hi.x - w / 2.0] {
                tries.push((Pt::new(x, body.lo.y - g - h / 2.0), 0.0));
                tries.push((Pt::new(x, body.hi.y + g + h / 2.0), 0.0));
            }
            for y in [body.lo.y + h / 2.0, body.hi.y - h / 2.0] {
                tries.push((Pt::new(body.hi.x + g + w / 2.0, y), 0.0));
                tries.push((Pt::new(body.lo.x - g - w / 2.0, y), 0.0));
            }
            for (at, rot) in tries {
                let b = text_box(letters, h, at, rot);
                if inside(&b) && !field.hits(&grown(&b, 0.1), &[]) {
                    return Some(Decal { at, rot, height: h });
                }
            }
        }
        None
    };
    // No room beside it: a little further off, with a line to the part.
    let apart = |i: usize, field: &Field| -> Option<(Decal, Option<(Pt, Pt)>)> {
        let letters = board.parts[i].refdes.chars().count();
        let h = p.min_height;
        let w = letters as f64 * h * 0.86 + stroke(h);
        let (ext, c) = (extent[i], extent[i].center());
        let mut r = 0.4;
        while r <= p.leader {
            for k in 0..36 {
                let a = k as f64 * std::f64::consts::TAU / 36.0;
                let at = Pt::new(c.x + (ext.w() / 2.0 + r + w / 2.0) * a.cos(), c.y + (ext.h() / 2.0 + r + h / 2.0) * a.sin());
                let b = text_box(letters, h, at, 0.0);
                if !inside(&b) || field.hits(&grown(&b, 0.1), &[]) {
                    continue;
                }
                // The line: from the text's edge towards the part, ending just short of what
                // the part takes. It crosses nothing on its way.
                let dir = (c - at) * (1.0 / c.dist(at).max(1e-9));
                let edge = |hx: f64, hy: f64| (hx / dir.x.abs().max(1e-9)).min(hy / dir.y.abs().max(1e-9));
                let from = at + dir * (edge(b.hx, b.hy) + 0.2);
                let to = c - dir * (edge(ext.w() / 2.0, ext.h() / 2.0) + 0.15);
                if (to - from).dot(dir) < 0.4 {
                    return Some((Decal { at, rot: 0.0, height: h }, None)); // as good as beside
                }
                if !field.hits(&line_box(from, to, 0.12 + 2.0 * 0.1), &own[i]) {
                    return Some((Decal { at, rot: 0.0, height: h }, Some((from, to))));
                }
            }
            r += 0.3;
        }
        None
    };
    // Between two texts in a row there is room as between two words.
    fn put(field: &mut Field, ink: &mut Vec<usize>, letters: usize, d: &Decal, line: Option<(Pt, Pt)>) {
        let b = text_box(letters, d.height, d.at, d.rot);
        ink.clear();
        ink.push(field.add(RBox { hx: b.hx + 0.25, hy: b.hy + 0.05, ..b }));
        if let Some((a, c)) = line {
            ink.push(field.add(line_box(a, c, 0.12)));
        }
    }

    let letters = |i: usize| board.parts[i].refdes.chars().count();
    let mut ink: Vec<Vec<usize>> = vec![Vec::new(); board.parts.len()];
    let mut lines: Vec<Option<(Pt, Pt)>> = vec![None; board.parts.len()];
    let mut left: Vec<usize> = Vec::new();
    for &i in &order {
        let side = board.parts[i].back as usize;
        match beside(i, &fields[side]) {
            Some(d) => {
                put(&mut fields[side], &mut ink[i], letters(i), &d, None);
                out.decals[i] = Some(d);
            }
            None => left.push(i),
        }
    }
    let mut tight: Vec<usize> = Vec::new();
    for &i in &left {
        let side = board.parts[i].back as usize;
        match if p.leader > 0.0 { apart(i, &fields[side]) } else { None } {
            Some((d, line)) => {
                put(&mut fields[side], &mut ink[i], letters(i), &d, line);
                out.decals[i] = Some(d);
                lines[i] = line;
            }
            None => tight.push(i),
        }
    }
    // Still no room: a neighbour's text is lifted, this one set down, and the neighbour's found
    // a new place. Both must end up with one, or all stays as it was.
    let seat = |i: usize, field: &Field| beside(i, field).map(|d| (d, None)).or_else(|| if p.leader > 0.0 { apart(i, field) } else { None });
    let mut still: Vec<usize> = Vec::new();
    for &j in &tight {
        let side = board.parts[j].back as usize;
        let reach = extent[j].grow(p.leader.max(2.0));
        let mut near: Vec<usize> = (0..board.parts.len())
            .filter(|&k| k != j && board.parts[k].back == board.parts[j].back)
            .filter(|&k| out.decals[k].as_ref().is_some_and(|d| d.at.x > reach.lo.x && d.at.x < reach.hi.x && d.at.y > reach.lo.y && d.at.y < reach.hi.y))
            .collect();
        near.sort_by(|&a, &b| mid[j].dist(mid[a]).total_cmp(&mid[j].dist(mid[b])).then(a.cmp(&b)));
        let mut done = false;
        for &k in near.iter().take(8) {
            let lifted = ink[k].clone();
            for &b in &lifted {
                fields[side].off[b] = true;
            }
            if let Some((dj, lj)) = seat(j, &fields[side]) {
                put(&mut fields[side], &mut ink[j], letters(j), &dj, lj);
                if let Some((dk, lk)) = seat(k, &fields[side]) {
                    put(&mut fields[side], &mut ink[k], letters(k), &dk, lk);
                    (out.decals[j], lines[j]) = (Some(dj), lj);
                    (out.decals[k], lines[k]) = (Some(dk), lk);
                    done = true;
                    break;
                }
                for &b in &ink[j] {
                    fields[side].off[b] = true;
                }
                ink[j].clear();
            }
            for &b in &lifted {
                fields[side].off[b] = false;
            }
        }
        if !done {
            still.push(j);
        }
    }
    for i in 0..board.parts.len() {
        match (&out.decals[i], lines[i]) {
            (Some(_), Some((from, to))) => {
                out.leaders.push((i, from, to, board.parts[i].back));
                out.led += 1;
            }
            (Some(_), None) => out.beside += 1,
            _ => {}
        }
    }

    // What is left stands in crowds. A crowd is named in a table beside it, the names laid out
    // as the parts are.
    let mut group: Vec<usize> = (0..still.len()).collect();
    let root = |g: &[usize], mut x: usize| {
        while g[x] != x {
            x = g[x];
        }
        x
    };
    for a in 0..still.len() {
        for b in a + 1..still.len() {
            let (i, j) = (still[a], still[b]);
            if board.parts[i].back == board.parts[j].back && mid[i].dist(mid[j]) < 6.0 {
                let (ra, rb) = (root(&group, a), root(&group, b));
                group[ra.max(rb)] = ra.min(rb);
            }
        }
    }
    let mut crowds: HashMap<usize, Vec<usize>> = HashMap::new();
    for a in 0..still.len() {
        crowds.entry(root(&group, a)).or_default().push(still[a]);
    }
    let mut keys: Vec<usize> = crowds.keys().cloned().collect();
    keys.sort();
    // A crowd too large for any clear spot is halved across its longer side, and each half
    // tried again: several small tables near their parts read better than one far away.
    let mut todo: Vec<Vec<usize>> = keys.iter().map(|k| crowds[k].clone()).collect();
    while let Some(members) = todo.pop() {
        let table = if p.matrix && members.len() >= 2 { table_for(board, &members, &mid, &fields, &inside, p) } else { None };
        match table {
            Some(t) => {
                let side = t.back as usize;
                fields[side].add(grown(&RBox { c: Pt::new((t.lo.x + t.hi.x) / 2.0, (t.lo.y + t.hi.y) / 2.0), hx: (t.hi.x - t.lo.x) / 2.0, hy: (t.hi.y - t.lo.y) / 2.0, r: 0.0, rot: 0.0 }, 0.1));
                out.tabled += t.parts.len();
                out.tables.push(t);
            }
            None if p.matrix && members.len() >= 4 => {
                let (mut lo, mut hi) = (Pt::new(f64::INFINITY, f64::INFINITY), Pt::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
                for &i in &members {
                    lo = Pt::new(lo.x.min(mid[i].x), lo.y.min(mid[i].y));
                    hi = Pt::new(hi.x.max(mid[i].x), hi.y.max(mid[i].y));
                }
                let wide = hi.x - lo.x >= hi.y - lo.y;
                let mut sorted = members.clone();
                sorted.sort_by(|&a, &b| if wide { mid[a].x.total_cmp(&mid[b].x) } else { mid[a].y.total_cmp(&mid[b].y) }.then(a.cmp(&b)));
                let half = sorted.split_off(sorted.len() / 2);
                todo.push(half);
                todo.push(sorted);
            }
            None => out.omitted.extend(members),
        }
    }
    out.tables.sort_by(|a, b| a.lo.y.total_cmp(&b.lo.y).then(a.lo.x.total_cmp(&b.lo.x)));
    out.omitted.sort();
    out
}

/// A table for a crowd: columns and rows as the parts stand, set down in the nearest clear spot.
fn table_for(board: &Board, members: &[usize], mid: &[Pt], fields: &[Field; 2], inside: &dyn Fn(&RBox) -> bool, p: &SilkParams) -> Option<Table> {
    let back = board.parts[members[0]].back;
    let h = p.min_height;
    // Ranks: parts whose middles are within half a millimetre share a column, or a row.
    let rank = |get: &dyn Fn(Pt) -> f64| -> HashMap<usize, usize> {
        let mut v: Vec<(f64, usize)> = members.iter().map(|&i| (get(mid[i]), i)).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut ranks = HashMap::new();
        let (mut r, mut last) = (0, f64::NEG_INFINITY);
        for (x, i) in v {
            if last.is_finite() && x - last > 0.5 {
                r += 1;
            }
            last = x;
            ranks.insert(i, r);
        }
        ranks
    };
    let (cols, rows) = (rank(&|q| q.x), rank(&|q| q.y));
    // Two parts on one spot of the table: the later one moves along its row.
    let mut taken: HashMap<(usize, usize), usize> = HashMap::new();
    for &i in members {
        let (mut c, r) = (cols[&i], rows[&i]);
        while taken.contains_key(&(c, r)) {
            c += 1;
        }
        taken.insert((c, r), i);
    }
    let nc = taken.keys().map(|k| k.0).max()? + 1;
    let nr = taken.keys().map(|k| k.1).max()? + 1;
    let longest = members.iter().map(|&i| board.parts[i].refdes.chars().count()).max()?;
    let (cw, ch) = (longest as f64 * h * 0.86 + stroke(h) + 0.5, h + stroke(h) + 0.35);
    let (w, hh) = (nc as f64 * cw + 0.3, nr as f64 * ch + 0.3);
    let mut lo = Pt::new(f64::INFINITY, f64::INFINITY);
    let mut hi = Pt::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for &i in members {
        let b = RBox { c: mid[i], hx: board.parts[i].body.w() / 2.0, hy: board.parts[i].body.h() / 2.0, r: 0.0, rot: board.parts[i].rot }.aabb();
        lo = Pt::new(lo.x.min(b.lo.x), lo.y.min(b.lo.y));
        hi = Pt::new(hi.x.max(b.hi.x), hi.y.max(b.hi.y));
    }
    let c = Pt::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0);
    let field = &fields[back as usize];
    for d in [0.6, 1.5, 3.0, 5.0, 8.0, 12.0] {
        let spots = [
            Pt::new(hi.x + d + w / 2.0, c.y),
            Pt::new(lo.x - d - w / 2.0, c.y),
            Pt::new(c.x, lo.y - d - hh / 2.0),
            Pt::new(c.x, hi.y + d + hh / 2.0),
            Pt::new(hi.x + d + w / 2.0, lo.y - d - hh / 2.0),
            Pt::new(lo.x - d - w / 2.0, lo.y - d - hh / 2.0),
            Pt::new(hi.x + d + w / 2.0, hi.y + d + hh / 2.0),
            Pt::new(lo.x - d - w / 2.0, hi.y + d + hh / 2.0),
        ];
        for at in spots {
            let b = RBox { c: at, hx: w / 2.0, hy: hh / 2.0, r: 0.0, rot: 0.0 };
            if !inside(&b) || field.hits(&grown(&b, 0.2), &[]) {
                continue;
            }
            let (tlo, thi) = (Pt::new(at.x - w / 2.0, at.y - hh / 2.0), Pt::new(at.x + w / 2.0, at.y + hh / 2.0));
            let cells = taken.iter().map(|(&(col, row), &i)| (board.parts[i].refdes.clone(), Pt::new(tlo.x + 0.15 + (col as f64 + 0.5) * cw, tlo.y + 0.15 + (row as f64 + 0.5) * ch), h)).collect();
            // A line from the table to the crowd, if one goes through clear.
            let from = Pt::new(at.x.clamp(lo.x, hi.x), at.y.clamp(lo.y, hi.y));
            let to = Pt::new(from.x.clamp(tlo.x, thi.x), from.y.clamp(tlo.y, thi.y));
            let tie = (from.dist(to) > 0.3 && !field.hits(&line_box(from, to, 0.2), &[])).then_some((to, from));
            let mut parts = members.to_vec();
            parts.sort();
            let mut cells: Vec<(String, Pt, f64)> = cells;
            cells.sort_by(|a, b| a.1.y.total_cmp(&b.1.y).then(a.1.x.total_cmp(&b.1.x)));
            return Some(Table { back, lo: tlo, hi: thi, cells, tie, parts });
        }
    }
    None
}

/// Name of the group that holds what `apply` draws on the board, so that it can be taken away
/// and drawn anew.
pub const GROUP: &str = "pcbcraft silkscreen";

/// Write a plan into the board file: every reference text gets its place, size and whether it
/// shows; lines and tables are drawn on the board's silkscreen.
pub fn apply(board: &Board, doc: &mut Doc, plan: &Plan) -> Result<(), String> {
    for (i, part) in board.parts.iter().enumerate() {
        if !named(part) {
            continue;
        }
        let layer = if part.back { "B.SilkS" } else { "F.SilkS" };
        let Some(items) = doc.part_node_mut(i).and_then(|n| n.items_mut()) else { continue };
        let Some(prop) = items.iter_mut().find(|c| c.head() == "property" && c.text(1) == Some("Reference")).and_then(|c| c.items_mut()) else { continue };
        prop.retain(|c| c.head() != "hide" && !matches!(c, Sx::Atom(a) if a == "hide"));
        match &plan.decals[i] {
            None => prop.push(Sx::list("hide", vec![Sx::atom("yes")])),
            Some(d) => {
                // In the file a footprint's text stands in the footprint's own frame, with its
                // angle given on the board.
                let local = crate::geom::unrot(d.at - part.pos, part.rot);
                let at = Sx::list("at", vec![Sx::num(local.x), Sx::num(local.y), Sx::num(d.rot)]);
                let font = Sx::list("font", vec![Sx::list("size", vec![Sx::num(d.height), Sx::num(d.height)]), Sx::list("thickness", vec![Sx::num(stroke(d.height))])]);
                match prop.iter_mut().find(|c| c.head() == "at") {
                    Some(a) => *a = at,
                    None => prop.push(at),
                }
                match prop.iter_mut().find(|c| c.head() == "layer") {
                    Some(l) => *l = Sx::list("layer", vec![Sx::str(layer)]),
                    None => prop.push(Sx::list("layer", vec![Sx::str(layer)])),
                }
                // The place given is the text's middle; on the back the text reads mirrored.
                let mirror = part.back.then(|| Sx::list("justify", vec![Sx::atom("mirror")]));
                match prop.iter_mut().find(|c| c.head() == "effects").and_then(|e| e.items_mut()) {
                    Some(e) => {
                        e.retain(|c| c.head() != "justify");
                        match e.iter_mut().find(|c| c.head() == "font") {
                            Some(f) => *f = font,
                            None => e.push(font),
                        }
                        e.extend(mirror);
                    }
                    None => prop.push(Sx::list("effects", std::iter::once(font).chain(mirror).collect())),
                }
            }
        }
    }

    // What was drawn the last time goes; then the lines and tables of this plan.
    let old: Vec<String> = doc
        .root
        .items()
        .iter()
        .filter(|g| g.head() == "group" && g.text(1) == Some(GROUP))
        .flat_map(|g| g.child("members").map(|m| (1..m.items().len()).filter_map(|i| m.text(i).map(String::from)).collect::<Vec<_>>()).unwrap_or_default())
        .collect();
    // Through the document, which keeps the parts' places in the tree: a footprint that stands
    // after the old lines (a fiducial added since) moves up as they go.
    doc.retain(|c| !(c.head() == "group" && c.text(1) == Some(GROUP)) && !c.child("uuid").and_then(|u| u.text(1)).is_some_and(|u| old.iter().any(|o| o == u)));
    let root = doc.root.items_mut().ok_or("bad board file")?;
    let mut rng = Rng::new(0x5349_4C4B);
    let mut made: Vec<String> = Vec::new();
    let layer = |back: bool| Sx::list("layer", vec![Sx::str(if back { "B.SilkS" } else { "F.SilkS" })]);
    let line = |root: &mut Vec<Sx>, a: Pt, b: Pt, w: f64, back: bool, made: &mut Vec<String>, rng: &mut Rng| {
        let id = rng.uuid();
        root.push(Sx::list(
            "gr_line",
            vec![
                Sx::list("start", vec![Sx::num(a.x), Sx::num(a.y)]),
                Sx::list("end", vec![Sx::num(b.x), Sx::num(b.y)]),
                Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(w)]), Sx::list("type", vec![Sx::atom("solid")])]),
                layer(back),
                Sx::list("uuid", vec![Sx::str(id.clone())]),
            ],
        ));
        made.push(id);
    };
    for &(_, a, b, back) in &plan.leaders {
        line(root, a, b, 0.12, back, &mut made, &mut rng);
    }
    for t in &plan.tables {
        let (a, c) = (t.lo, t.hi);
        for (p, q) in [(a, Pt::new(c.x, a.y)), (Pt::new(c.x, a.y), c), (c, Pt::new(a.x, c.y)), (Pt::new(a.x, c.y), a)] {
            line(root, p, q, 0.12, t.back, &mut made, &mut rng);
        }
        if let Some((p, q)) = t.tie {
            line(root, p, q, 0.12, t.back, &mut made, &mut rng);
        }
        for (name, at, h) in &t.cells {
            let id = rng.uuid();
            let mut effects = vec![Sx::list("font", vec![Sx::list("size", vec![Sx::num(*h), Sx::num(*h)]), Sx::list("thickness", vec![Sx::num(stroke(*h))])])];
            if t.back {
                effects.push(Sx::list("justify", vec![Sx::atom("mirror")]));
            }
            root.push(Sx::list(
                "gr_text",
                vec![Sx::str(name.clone()), Sx::list("at", vec![Sx::num(at.x), Sx::num(at.y), Sx::num(0.0)]), layer(t.back), Sx::list("uuid", vec![Sx::str(id.clone())]), Sx::list("effects", effects)],
            ));
            made.push(id);
        }
    }
    if !made.is_empty() {
        let mut members = vec![Sx::atom("members")];
        members.extend(made.into_iter().map(Sx::str));
        root.push(Sx::List(vec![Sx::atom("group"), Sx::str(GROUP), Sx::list("uuid", vec![Sx::str(rng.uuid())]), Sx::List(members)]));
    }
    Ok(())
}

/// Take every drawing and text off the silkscreen, on the parts and on the board: lines, shapes
/// and texts go, a part's reference and other fields stay in the footprint but are hidden.
/// Returns how many things were taken off or hidden. The document is to be read again after.
pub fn strip(doc: &mut Doc) -> usize {
    const SILK: [&str; 4] = ["F.SilkS", "B.SilkS", "F.Silkscreen", "B.Silkscreen"];
    let on_silk = |n: &Sx| n.child("layer").and_then(|l| l.text(1)).is_some_and(|l| SILK.contains(&l));
    // Lines, shapes and texts of a footprint (fp_…) or of the board (gr_…).
    let drawing = |n: &Sx, prefix: &str| n.head().starts_with(prefix);
    let mut n = 0;
    let Some(root) = doc.root.items_mut() else { return 0 };
    for fp in root.iter_mut().filter(|c| c.head() == "footprint") {
        let Some(items) = fp.items_mut() else { continue };
        let before = items.len();
        items.retain(|c| !(drawing(c, "fp_") && on_silk(c)));
        n += before - items.len();
        for prop in items.iter_mut().filter(|c| c.head() == "property" && on_silk(c)) {
            if prop.flag("hide") {
                continue;
            }
            if let Some(v) = prop.items_mut() {
                v.retain(|c| c.head() != "hide");
                v.push(Sx::list("hide", vec![Sx::atom("yes")]));
                n += 1;
            }
        }
    }
    let before = root.len();
    root.retain(|c| !(drawing(c, "gr_") && on_silk(c)) && !(c.head() == "group" && c.text(1) == Some(GROUP)));
    let n = n + before - root.len();
    doc.reindex();
    n
}
