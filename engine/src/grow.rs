// SPDX-License-Identifier: Apache-2.0
//! A larger board where the tracks find no way through. The board is cut along a straight line
//! from edge to edge and the two halves are moved apart: what stands on the far side of the cut
//! moves as one, and nothing on either side moves against its neighbours there. So a connector
//! stays at its edge, a screw in its corner, a notch keeps its shape and a rounded corner its
//! radius, and no two parts can come nearer each other. The strip of new board lies where the cut
//! went: beside the links that were left open.

use crate::board::Board;
use crate::geom::{Aabb, Pt};
use crate::kicad::Doc;
use crate::sexpr::Sx;

/// A cut across the board. `upright`: along x = `at`, and what is right of it moves right by `by`;
/// otherwise along y = `at`, and what is below it moves down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    pub upright: bool,
    pub at: f64,
    pub by: f64,
}

impl Cut {
    /// In words, for a person.
    pub fn words(&self) -> String {
        let (axis, side) = if self.upright { ("x", "right") } else { ("y", "below") };
        format!("cut along {axis} = {:.1} mm, what is {side} of it moved {:.1} mm", self.at, self.by)
    }

    fn on(&self, p: Pt) -> f64 {
        if self.upright { p.x } else { p.y }
    }
    fn across(&self, p: Pt) -> f64 {
        if self.upright { p.y } else { p.x }
    }
    fn far(&self, p: Pt) -> bool {
        self.on(p) > self.at
    }
    fn span(&self, b: &Aabb) -> (f64, f64) {
        (self.on(b.lo), self.on(b.hi))
    }
    fn splits(&self, b: &Aabb) -> bool {
        let (lo, hi) = self.span(b);
        lo < self.at && self.at < hi
    }
}

/// The sides grow by this share at a time. The first step told most: of 17 boards of people placed
/// anew that were left with such links, 7 had none after it (PCB-538).
const STEP: f64 = 0.05;
/// So many steps that gain nothing, and no more are made: a board that two did not help was not
/// helped by four.
pub const PATIENCE: usize = 2;

/// How near the edge a part stands that belongs to it, mm: its place answers to the outline
/// there, and the two are not moved apart.
const AT_EDGE: f64 = 1.0;
/// How far from an open link's box the board is still looked at for a place to cut, mm.
const NEAR: f64 = 3.0;

/// Why the board has no size to grow, if so: it has no outline, or one that is part of a footprint
/// (a shield, a card of a standard shape).
pub fn fixed(b: &Board, doc: &Doc) -> Option<String> {
    if b.edges.is_empty() {
        return Some("the board has no outline".into());
    }
    let bb = b.bbox();
    let covers = |n: &Sx| {
        let mut e = Aabb::empty();
        n.items().iter().filter(|c| c.child("layer").and_then(|l| l.text(1)) == Some("Edge.Cuts")).for_each(|c| points(c, &mut e));
        // Turned or not: by its longer and its shorter side. A module's own slot is no outline.
        !e.is_empty() && e.w().max(e.h()) > 0.5 * bb.w().max(bb.h()) && e.w().min(e.h()) > 0.5 * bb.w().min(bb.h())
    };
    (0..b.parts.len()).find(|&i| doc.part_node(i).is_some_and(covers)).map(|i| format!("its outline is drawn in the footprint of {}: the shape is given", b.parts[i].refdes))
}

/// May the board be cut there? The line crosses the outline's straight sides at right angles only,
/// parts no part from the edge it stands at, and meets no hole or curve of the outline, no locked copper that
/// runs askew, and no keep-out (an antenna's room is as large as it was drawn).
fn allowed(b: &Board, c: &Cut) -> bool {
    let bb = b.bbox();
    let (lo, hi) = c.span(&bb);
    if c.at <= lo + AT_EDGE || c.at >= hi - AT_EDGE {
        return false;
    }
    let straight = |p: Pt, q: Pt| (c.across(p) - c.across(q)).abs() < 1e-6;
    let crosses = |p: Pt, q: Pt| c.far(p) != c.far(q);
    // Two sides and no more: a third is that of a hole, a notch or a tongue, which would change.
    let sides: Vec<_> = b.edges.iter().filter(|e| crosses(e.0, e.1)).collect();
    if sides.len() != 2 || sides.iter().any(|e| !straight(e.0, e.1)) {
        return false;
    }
    if b.tracks.iter().any(|t| t.locked && crosses(t.a, t.b) && !straight(t.a, t.b)) {
        return false;
    }
    let boxed = |poly: &[Pt]| poly.iter().fold(Aabb::empty(), |mut a, p| {
        a.add(*p);
        a
    });
    if b.keepouts.iter().any(|k| c.splits(&boxed(&k.poly))) {
        return false;
    }
    // A part goes with the side its middle is on, and the edge it stands at has to go with it: a
    // side of the outline along the cut, or an end of one beside the part.
    !b.parts.iter().any(|p| {
        let a = p.abs_body();
        let (near, with) = (a.grow(AT_EDGE), c.far(a.center()));
        c.splits(&a)
            && b.edges.iter().filter(|e| a.gap(&boxed(&[e.0, e.1])) < AT_EDGE).any(|e| {
                let along = c.far(e.0) == c.far(e.1);
                (along && c.far(e.0) != with) || [e.0, e.1].iter().any(|q| near.contains(*q) && c.far(*q) != with)
            })
    })
}

/// How much wider and higher the next board is, its area no more than `most`; None when there is
/// nothing left to grow by.
pub fn step(bb: &Aabb, most: f64) -> Option<Pt> {
    let k = STEP.min((most / bb.area()).sqrt() - 1.0);
    (k > 0.2 * STEP).then(|| Pt::new(bb.w() * k, bb.h() * k))
}

/// Of the links that found no way through, those more board can help: the ones between two parts.
/// Between two pads of one part there is as much room on a larger board as before.
pub fn helped(b: &Board, links: &[(Pt, Pt)]) -> Vec<(Pt, Pt)> {
    let pads = b.abs_pads();
    let at = |p: Pt| pads.iter().filter(move |d| d.shape.sdf(p) <= 1e-6).map(|d| d.part);
    links.iter().filter(|(p, q)| !at(*p).any(|i| at(*q).any(|j| i == j))).copied().collect()
}

/// Where to cut, across the given way, for the links in `open` (their two ends each): between
/// parts beside the links, where most pads stand in the links' way. None where no cut is allowed.
pub fn place(b: &Board, open: &[(Pt, Pt)], upright: bool, by: f64) -> Option<Cut> {
    let cut = |at: f64| Cut { upright, at, by };
    let probe = cut(0.0);
    let mut mids: Vec<f64> = b.parts.iter().map(|p| probe.on(p.abs_body().center())).collect();
    mids.sort_by(f64::total_cmp);
    mids.dedup_by(|a, b| (*a - *b).abs() < 0.05);
    let pads: Vec<Pt> = b.abs_pads().iter().map(|p| p.shape.c).collect();
    let worth = |c: &Cut| -> f64 {
        open.iter()
            .map(|(p, q)| {
                let mut a = Aabb::empty();
                a.add(*p);
                a.add(*q);
                let a = a.grow(NEAR);
                let (lo, hi) = c.span(&a);
                if c.at < lo || c.at > hi {
                    return 0.0;
                }
                1.0 + pads.iter().filter(|d| a.contains(**d) && (c.on(**d) - c.at).abs() < NEAR).count() as f64
            })
            .sum()
    };
    let mut best: Option<(f64, Cut)> = None;
    for w in mids.windows(2) {
        let c = cut((w[0] + w[1]) / 2.0);
        let v = worth(&c);
        if best.as_ref().is_none_or(|x| v > x.0 + 1e-9) && allowed(b, &c) {
            best = Some((v, c));
        }
    }
    best.map(|x| x.1)
}

/// The cuts that make the board `by` wider and higher for the links in `open`: one each way, where
/// one is allowed. Both are found on the board as it stands and can be made one after the other.
pub fn cuts(b: &Board, open: &[(Pt, Pt)], by: Pt) -> Vec<Cut> {
    [(true, by.x), (false, by.y)].into_iter().filter(|w| w.1 > 0.0).filter_map(|(upright, mm)| place(b, open, upright, mm)).collect()
}

/// Move the points of a drawing that lie beyond the cut, each for itself: what crosses it grows.
fn stretch(n: &mut Sx, c: &Cut) {
    if matches!(n.head(), "start" | "end" | "mid" | "center" | "xy" | "at") {
        push(n, c, |p| c.far(p));
    } else if let Some(v) = n.items_mut() {
        v.iter_mut().for_each(|k| stretch(k, c));
    }
}

/// Move a drawing whole.
fn carry(n: &mut Sx, c: &Cut) {
    if matches!(n.head(), "start" | "end" | "mid" | "center" | "xy" | "at" | "aux_axis_origin" | "grid_origin") {
        push(n, c, |_| true);
    } else if let Some(v) = n.items_mut() {
        v.iter_mut().for_each(|k| carry(k, c));
    }
}

fn push(n: &mut Sx, c: &Cut, moves: impl Fn(Pt) -> bool) {
    let (Some(x), Some(y)) = (n.f64(1), n.f64(2)) else { return };
    if moves(Pt::new(x, y)) {
        let (k, v) = if c.upright { (1, x) } else { (2, y) };
        n.items_mut().unwrap()[k] = Sx::num(v + c.by);
    }
}

/// The box of the points a drawing names.
fn points(n: &Sx, b: &mut Aabb) {
    if matches!(n.head(), "start" | "end" | "mid" | "center" | "xy" | "at") {
        if let (Some(x), Some(y)) = (n.f64(1), n.f64(2)) {
            b.add(Pt::new(x, y));
        }
    } else {
        n.items().iter().for_each(|k| points(k, b));
    }
}

/// Is the outline as whole as it was? A side of it that a footprint draws does not grow with the
/// board: cut there, it would leave a gap.
pub fn whole(was: &Board, now: &Board) -> bool {
    crate::enclosure::loops(&now.edges).1 <= crate::enclosure::loops(&was.edges).1
}

/// Cut the board of the document in two and move the halves apart. Zones, planes, straight tracks
/// and the outline's sides that cross the cut grow by as much; everything else keeps its shape and
/// goes with the side its middle is on. The fills no longer hold and are dropped. The board has to
/// be read again from the document afterwards ([`crate::kicad::reparse`]).
pub fn cut(b: &Board, doc: &mut Doc, c: &Cut) {
    for i in 0..b.parts.len() {
        if !c.far(b.parts[i].abs_body().center()) {
            continue;
        }
        let Some(v) = doc.part_node_mut(i).and_then(|n| n.items_mut()) else { continue };
        for k in v.iter_mut() {
            // The part's own place, and its zones, which are written where they lie on the board.
            match k.head() {
                "at" => push(k, c, |_| true),
                "zone" => carry(k, c),
                _ => {}
            }
        }
    }
    let Some(items) = doc.root.items_mut() else { return };
    for n in items.iter_mut() {
        match n.head() {
            "gr_line" | "gr_rect" | "segment" | "dimension" => stretch(n, c),
            "gr_poly" if n.child("layer").and_then(|l| l.text(1)) == Some("Edge.Cuts") => stretch(n, c),
            "zone" => {
                stretch(n, c);
                if let Some(v) = n.items_mut() {
                    v.retain(|k| !matches!(k.head(), "filled_polygon" | "fill_segments"));
                }
            }
            "setup" => {
                if let Some(v) = n.items_mut() {
                    for k in v.iter_mut().filter(|k| matches!(k.head(), "aux_axis_origin" | "grid_origin")) {
                        push(k, c, |p| c.far(p));
                    }
                }
            }
            h if h.starts_with("gr_") || matches!(h, "via" | "arc" | "target" | "image" | "table" | "barcode") => {
                let mut at = Aabb::empty();
                points(n, &mut at);
                if !at.is_empty() && c.far(at.center()) {
                    carry(n, c);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{drc, kicad};

    const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND") (net 2 "IN")
  (gr_line (start 0 0) (end 40 0) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts"))
  (gr_line (start 40 0) (end 40 30) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts"))
  (gr_line (start 40 30) (end 24 30) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts"))
  (gr_line (start 24 30) (end 24 27) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts"))
  (gr_line (start 24 27) (end 16 27) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts"))
  (gr_line (start 16 27) (end 16 30) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts"))
  (gr_line (start 16 30) (end 0 30) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts"))
  (gr_line (start 0 30) (end 0 0) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts"))
  (footprint "pad" (layer "F.Cu") (at 10 10) (property "Reference" "U1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "IN")))
  (footprint "pad" (layer "F.Cu") (at 13 12) (property "Reference" "U2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "IN")))
  (footprint "pad" (layer "F.Cu") (at 38 15) (property "Reference" "J1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "GND")))
  (zone (net 1) (net_name "GND") (layer "B.Cu") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
    (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.3))
    (polygon (pts (xy 1 1) (xy 39 1) (xy 39 29) (xy 1 29))))
)"#;

    /// A strip put in beside the open link: the part at the right edge keeps its distance to it,
    /// the notch its width, and the zone reaches the new edge.
    #[test]
    fn a_strip_goes_in_and_shapes_stay() {
        let (b, mut doc) = kicad::parse(BOARD).unwrap();
        let open: Vec<(Pt, Pt)> = drc::check(&b).airwires.iter().map(|w| (w.0, w.1)).collect();
        let c = place(&b, &open, true, 2.0).unwrap();
        assert!((c.at - 11.5).abs() < 1e-6, "{c:?}");
        cut(&b, &mut doc, &c);
        let (g, _) = kicad::parse(&doc.root.write()).unwrap();
        assert!((g.bbox().w() - 42.0).abs() < 1e-6 && (g.bbox().h() - 30.0).abs() < 1e-6);
        assert_eq!(g.parts.iter().map(|p| p.pos.x).collect::<Vec<_>>(), [10.0, 15.0, 40.0]);
        let notch: Vec<f64> = g.edges.iter().filter(|e| e.0.y == 27.0 && e.1.y == 27.0).map(|e| (e.0.x - e.1.x).abs()).collect();
        assert_eq!(notch, [8.0]);
        assert_eq!(g.zones[0].polys[0].iter().fold(0.0f64, |m, p| m.max(p.x)), 41.0);
    }

    /// More board helps between parts, not between two pads of one; and the last step is no larger
    /// than what is allowed.
    #[test]
    fn what_growing_is_for_and_how_far() {
        let (b, _) = kicad::parse(BOARD).unwrap();
        let (u1, u2) = (Pt::new(10.0, 10.0), Pt::new(13.0, 12.0));
        assert_eq!(helped(&b, &[(u1, u2), (u1, Pt::new(10.4, 10.0))]), [(u1, u2)]);
        let bb = b.bbox();
        let by = step(&bb, 1300.0).unwrap();
        assert!((by.x - 40.0 * ((1300.0f64 / 1200.0).sqrt() - 1.0)).abs() < 1e-9, "{by:?}");
        assert_eq!(step(&bb, 1500.0), Some(Pt::new(2.0, 1.5)));
        assert_eq!(step(&bb, 1201.0), None);
    }

    /// No cut through a part that stands at a notch, nor along the side of one.
    #[test]
    fn a_part_at_a_notch_is_not_cut_from_it() {
        let text = BOARD.replace("(at 38 15)", "(at 20 26.4)");
        let (b, _) = kicad::parse(&text).unwrap();
        assert!(!allowed(&b, &Cut { upright: false, at: 26.6, by: 1.0 }), "the notch would leave the part");
        assert!(allowed(&b, &Cut { upright: false, at: 26.2, by: 1.0 }), "the two go together");
        assert!(!allowed(&b, &Cut { upright: false, at: 28.0, by: 1.0 }), "the notch would grow deeper");
        assert!(allowed(&b, &Cut { upright: false, at: 20.0, by: 1.0 }));
    }
}
