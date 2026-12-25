// SPDX-License-Identifier: Apache-2.0
//! The outline PCBCraft draws itself: a rectangle with rounded corners. A sharp corner of a
//! circuit board cuts fingers and bags and chips when dropped, and the mill makes a round one for
//! nothing, so the corners are round from the first outline on and not left for later.

use crate::board::Board;
use crate::geom::{dist_seg_seg, Aabb, Pt, RBox};

/// Corner radius when none is asked, mm: that of a cut round an M3 screw near the corner.
pub const CORNER: f64 = 3.0;
/// On a small board no more than this share of its shorter side.
const SHARE: f64 = 0.1;

/// A rectangle along the axes, its four corners rounded to `corner` mm (0 = sharp).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub bb: Aabb,
    pub corner: f64,
}

impl From<Aabb> for Outline {
    fn from(bb: Aabb) -> Outline {
        Outline { bb, corner: 0.0 }
    }
}

impl Outline {
    /// The straight sides, clockwise as the board is seen from the front, starting from the top.
    pub fn sides(&self) -> [(Pt, Pt); 4] {
        let (a, b, r) = (self.bb.lo, self.bb.hi, self.corner);
        [
            (Pt::new(a.x + r, a.y), Pt::new(b.x - r, a.y)),
            (Pt::new(b.x, a.y + r), Pt::new(b.x, b.y - r)),
            (Pt::new(b.x - r, b.y), Pt::new(a.x + r, b.y)),
            (Pt::new(a.x, b.y - r), Pt::new(a.x, a.y + r)),
        ]
    }

    /// The corners as arcs: start, middle and end, each from the end of the side of the same
    /// number to the start of the next. None when the corners are sharp.
    pub fn arcs(&self) -> Vec<(Pt, Pt, Pt)> {
        if self.corner <= 0.0 {
            return Vec::new();
        }
        let (a, b, r) = (self.bb.lo, self.bb.hi, self.corner);
        let k = r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let mids = [Pt::new(b.x - k, a.y + k), Pt::new(b.x - k, b.y - k), Pt::new(a.x + k, b.y - k), Pt::new(a.x + k, a.y + k)];
        let s = self.sides();
        (0..4).map(|i| (s[i].1, mids[i], s[(i + 1) % 4].0)).collect()
    }

    /// The middles of the corner arcs, in the order of [`Outline::arcs`].
    pub fn centres(&self) -> [Pt; 4] {
        let (a, b, r) = (self.bb.lo, self.bb.hi, self.corner);
        [Pt::new(b.x - r, a.y + r), Pt::new(b.x - r, b.y - r), Pt::new(a.x + r, b.y - r), Pt::new(a.x + r, a.y + r)]
    }

    /// The outline as the straight pieces a board holds, as they are read back from its file.
    pub fn edges(&self) -> Vec<(Pt, Pt)> {
        let (sides, arcs) = (self.sides(), self.arcs());
        let mut out = Vec::new();
        for i in 0..4 {
            if sides[i].0.dist(sides[i].1) > 1e-6 {
                out.push(sides[i]);
            }
            if let Some(&(s, m, e)) = arcs.get(i) {
                out.extend(crate::geom::arc_points(s, m, e).windows(2).map(|w| (w[0], w[1])));
            }
        }
        out
    }
}

/// The radius of the corners when the outline is one rounded rectangle; None for any other shape
/// and for sharp corners.
pub fn corner_of(edges: &[(Pt, Pt)]) -> Option<f64> {
    let (rings, loose) = crate::enclosure::loops(edges);
    let [ring] = &rings[..] else { return None };
    if loose > 0 {
        return None;
    }
    let mut bb = Aabb::empty();
    ring.iter().for_each(|p| bb.add(*p));
    let ring: Vec<Pt> = ring.iter().map(|p| *p - bb.lo).collect();
    crate::enclosure::rounded(&ring, bb.w(), bb.h()).filter(|r| *r > 0.0)
}

/// Draw the board's outline as the rectangle `bb`. The corners are rounded to `want` mm when
/// given (0 = sharp), otherwise as the outline had them (`was`, from [`corner_of`]), otherwise to
/// [`CORNER`] or a tenth of the shorter side. The radius gives way where pads, courtyards or
/// copper that stood clear of the sharp corner would be left outside or too near the round one.
pub fn draw(board: &mut Board, bb: Aabb, want: Option<f64>, was: Option<f64>) -> Outline {
    let short = bb.w().min(bb.h());
    let ask = want.or(was).unwrap_or((SHARE * short).min(CORNER)).clamp(0.0, short / 2.0);
    // To a tenth of a millimetre, downwards: a figure one can write in a drawing.
    let mut o = Outline { bb, corner: (ask * 10.0 + 1e-6).floor() / 10.0 };
    let things = near_corners(board, bb, o.corner);
    while o.corner > 0.0 && !things.iter().all(|t| t.clear(&o)) {
        o.corner = ((o.corner - 0.1) * 10.0).round() / 10.0;
        o.corner = o.corner.max(0.0);
    }
    board.edges = o.edges();
    o
}

/// Something that must stay on the board, and how far from its edge.
struct Thing {
    shape: Shape,
    away: f64,
}

enum Shape {
    Box(RBox),
    Track(Pt, Pt, f64),
}

impl Thing {
    fn clear(&self, o: &Outline) -> bool {
        let edges = o.edges();
        let on = |p: Pt| {
            let (r, h) = (o.corner, o.bb);
            let q = Pt::new((h.lo.x + r - p.x).max(p.x - h.hi.x + r).max(0.0), (h.lo.y + r - p.y).max(p.y - h.hi.y + r).max(0.0));
            q.x.hypot(q.y) <= r + 1e-9
        };
        match &self.shape {
            Shape::Box(b) => on(b.c) && edges.iter().all(|e| b.dist_seg(e.0, e.1) >= self.away - 1e-6),
            Shape::Track(a, z, half) => on(*a) && on(*z) && edges.iter().all(|e| dist_seg_seg(*a, *z, e.0, e.1) - half >= self.away - 1e-6),
        }
    }
}

/// What reaches into the squares the corner arcs are drawn in and is clear of the sharp corner.
fn near_corners(board: &Board, bb: Aabb, r: f64) -> Vec<Thing> {
    let edge = board.rules.edge_clearance;
    let reach = r + edge;
    let near = |b: &Aabb| (b.lo.x < bb.lo.x + reach || b.hi.x > bb.hi.x - reach) && (b.lo.y < bb.lo.y + reach || b.hi.y > bb.hi.y - reach);
    let mut v: Vec<Thing> = board.abs_pads().iter().map(|p| Thing { shape: Shape::Box(p.shape), away: edge }).collect();
    // The courtyard of a part of one pad (a mounting hole, a fiducial) is mostly a circle, and its
    // box would say too much: the pad speaks for it.
    v.extend(board.parts.iter().filter(|p| p.pads.len() > 1).map(|p| {
        let b = p.abs_body();
        Thing { shape: Shape::Box(RBox { c: b.center(), hx: b.w() / 2.0, hy: b.h() / 2.0, r: 0.0, rot: 0.0 }), away: 0.0 }
    }));
    v.extend(board.vias.iter().map(|x| Thing { shape: Shape::Box(RBox::circle(x.pos, x.dia / 2.0)), away: edge }));
    v.extend(board.tracks.iter().map(|t| Thing { shape: Shape::Track(t.a, t.b, t.width / 2.0), away: edge }));
    let sharp = Outline::from(bb);
    v.retain(|t| {
        let b = match &t.shape {
            Shape::Box(b) => b.aabb(),
            Shape::Track(a, z, h) => {
                let mut b = Aabb::empty();
                b.add(*a);
                b.add(*z);
                b.grow(*h)
            }
        };
        near(&b) && t.clear(&sharp)
    });
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bb(w: f64, h: f64) -> Aabb {
        Aabb { lo: Pt::new(10.0, 20.0), hi: Pt::new(10.0 + w, 20.0 + h) }
    }

    #[test]
    fn rounds_by_itself_and_as_asked() {
        let mut b = Board::default();
        assert_eq!(draw(&mut b, bb(80.0, 50.0), None, None).corner, 3.0);
        assert_eq!(corner_of(&b.edges), Some(3.0));
        // A small board: a tenth of its shorter side.
        assert_eq!(draw(&mut b, bb(30.0, 18.0), None, None).corner, 1.8);
        // As it had them, unless told otherwise.
        assert_eq!(draw(&mut b, bb(80.0, 50.0), None, Some(5.0)).corner, 5.0);
        assert_eq!(draw(&mut b, bb(80.0, 50.0), Some(1.0), Some(5.0)).corner, 1.0);
        assert_eq!(draw(&mut b, bb(80.0, 50.0), Some(0.0), Some(5.0)).corner, 0.0);
        assert_eq!((b.edges.len(), corner_of(&b.edges)), (4, None));
        // Never more than half a side: a round end.
        assert_eq!(draw(&mut b, bb(40.0, 10.0), Some(20.0), None).corner, 5.0);
        assert_eq!(corner_of(&b.edges), Some(5.0));
    }

    #[test]
    fn gives_way_to_a_pad_in_the_corner() {
        let src = crate::synth::board(&crate::synth::SynthParams { parts: 4, placed: true, ..Default::default() });
        let (mut b, _) = crate::kicad::parse(&src).unwrap();
        b.drop_copper();
        // The box drawn at the edge clearance round the copper of the parts: pads in its corners.
        let mut a = Aabb::empty();
        b.parts.truncate(1);
        for p in b.abs_pads() {
            let s = p.shape.aabb();
            a.add(s.lo);
            a.add(s.hi);
        }
        let a = a.grow(b.rules.edge_clearance);
        let o = draw(&mut b, a, Some(a.w().min(a.h()) / 2.0), None);
        assert!(o.corner < a.w().min(a.h()) / 2.0 - 0.05, "{o:?}");
        for p in b.abs_pads() {
            assert!(b.edges.iter().all(|e| p.shape.dist_seg(e.0, e.1) >= b.rules.edge_clearance - 1e-6));
        }
    }
}
