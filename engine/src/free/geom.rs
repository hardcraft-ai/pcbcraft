// SPDX-License-Identifier: Apache-2.0
//! Exact distances for the free router's model of copper: every obstacle is a *core* (a point, a
//! segment, a rotated rectangle or a polygon) grown by a radius. A track is its centre line grown
//! by half its width, a via or a round pad is its centre grown by its radius, a rounded pad is the
//! rectangle of the centres of its corner arcs grown by the corner radius (a plain rectangle has
//! radius 0, an oval a rectangle of zero width). Clearance between two such shapes is the distance
//! between their cores less both radii, so every legality question comes down to a distance
//! between two cores, and those have closed forms.
//!
//! Why closed forms: the checker (`drc`) finds the distance from a segment to a rounded box by a
//! golden-section search of 40 steps over the box's signed distance, with trigonometry in every
//! step unless the box stands at a right angle. That is accurate (it errs on the lenient side by a
//! few nanometres per millimetre of segment) but some 40 times dearer than needed, and the router
//! asks it hundreds of thousands of times. Here the rectangle's rotation is turned into a cosine and
//! a sine once, when the obstacle is made, and the distance comes from the classic fact that two
//! disjoint convex shapes are nearest at a vertex of one of them (the basis of the
//! Gilbert–Johnson–Keerthi family of distance algorithms): for a segment and a rectangle, that is
//! an end of the segment against the rectangle or a corner of the rectangle against the segment.
//! When they overlap, the signed distance inside the rectangle is piecewise linear along the
//! segment, so its minimum is at one of a handful of break points, each found by one division.
//!
//! The values agree with `RBox::sdf` to the last bit (the same operations in the same order) and
//! with `RBox::dist_seg` to its search tolerance, ours never the larger.

use crate::geom::{dist_pt_seg, point_in_poly, poly_sdf, unrot, Aabb, Pt, RBox};

/// The lattice every vertex the router makes is put on, mm. It is the key `drc::corners`,
/// `centre` and the writer's piece matching use for "the same point", so a vertex on it is the
/// same point everywhere, and the writer's rounding to 1e-6 does not move it.
pub const LATTICE: f64 = 1e-4;

/// A coordinate put on the lattice: the double nearest to the decimal number of tenths of a
/// micrometre, which is what the writer prints for it.
pub fn snap(v: f64) -> f64 {
    // As `drc::corners` keys a point: times 1e4, rounded.
    (v * 1e4).round() / 1e4
}

/// A point put on the lattice.
pub fn snap_pt(p: Pt) -> Pt {
    Pt::new(snap(p.x), snap(p.y))
}

/// A rotated rectangle: the core of a pad. Half sizes `ex`, `ey` in its own frame (the pad's half
/// sizes less its corner radius), with the rotation kept as a cosine and a sine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub c: Pt,
    pub ex: f64,
    pub ey: f64,
    pub cos: f64,
    pub sin: f64,
}

impl Rect {
    /// The core of a rounded box, and its radius. The cosine and sine come from `geom::unrot`
    /// itself, so a box at a right angle stays exactly aligned and a point is taken into the
    /// box's frame with the very same arithmetic as `RBox::sdf` uses.
    pub fn of(b: &RBox) -> (Rect, f64) {
        let cs = unrot(Pt::new(1.0, 0.0), b.rot);
        (Rect { c: b.c, ex: (b.hx - b.r).max(0.0), ey: (b.hy - b.r).max(0.0), cos: cs.x, sin: cs.y }, b.r)
    }

    /// A point in the rectangle's own frame.
    pub fn local(&self, p: Pt) -> Pt {
        let d = p - self.c;
        Pt::new(d.x * self.cos - d.y * self.sin, d.x * self.sin + d.y * self.cos)
    }

    /// A point of the rectangle's frame on the board.
    pub fn world(&self, l: Pt) -> Pt {
        Pt::new(self.c.x + l.x * self.cos + l.y * self.sin, self.c.y - l.x * self.sin + l.y * self.cos)
    }

    /// The four corners on the board.
    pub fn corners(&self) -> [Pt; 4] {
        [self.world(Pt::new(self.ex, self.ey)), self.world(Pt::new(-self.ex, self.ey)), self.world(Pt::new(-self.ex, -self.ey)), self.world(Pt::new(self.ex, -self.ey))]
    }

    /// The box round the core.
    pub fn aabb(&self) -> Aabb {
        let mut b = Aabb::empty();
        for c in self.corners() {
            b.add(c);
        }
        b
    }
}

/// Signed distance of a point in a rectangle's frame to the rectangle (negative inside).
fn sd_local(l: Pt, ex: f64, ey: f64) -> f64 {
    let qx = l.x.abs() - ex;
    let qy = l.y.abs() - ey;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0)
}

/// Signed distance from a point to a rectangle core: negative inside. Less the pad's corner
/// radius, this is `RBox::sdf`, bit for bit.
pub fn sd_pt_rect(p: Pt, r: &Rect) -> f64 {
    sd_local(r.local(p), r.ex, r.ey)
}

/// Distance from a point to a segment, with where along a→b the nearest point is (0 at a).
pub fn pt_seg(p: Pt, a: Pt, b: Pt) -> (f64, f64) {
    let ab = b - a;
    let l2 = ab.dot(ab);
    let t = if l2 < 1e-18 { 0.0 } else { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) };
    (dist_pt_seg(p, a, b), t)
}

/// Distance between segments a–b and c–d, with where along a→b it is least. The value is
/// `geom::dist_seg_seg`'s (0 on a crossing, else the least of the four end-to-segment distances).
pub fn seg_seg(a: Pt, b: Pt, c: Pt, d: Pt) -> (f64, f64) {
    let o1 = (b - a).cross(c - a);
    let o2 = (b - a).cross(d - a);
    let o3 = (d - c).cross(a - c);
    let o4 = (d - c).cross(b - c);
    if o1 * o2 < 0.0 && o3 * o4 < 0.0 {
        return (0.0, o3 / (o3 - o4));
    }
    let mut best = (dist_pt_seg(a, c, d), 0.0);
    let db = dist_pt_seg(b, c, d);
    if db < best.0 {
        best = (db, 1.0);
    }
    for p in [c, d] {
        let (dp, t) = pt_seg(p, a, b);
        if dp < best.0 {
            best = (dp, t);
        }
    }
    best
}

/// Signed distance from segment a–b to a rectangle core (negative when the segment runs into it,
/// the depth of its deepest point), with where along a→b that is. Less the corner radius, this is
/// `RBox::dist_seg` without its search: exact where that one is within its tolerance.
pub fn sd_seg_rect(a: Pt, b: Pt, r: &Rect) -> (f64, f64) {
    let (la, lb) = (r.local(a), r.local(b));
    let (ex, ey) = (r.ex, r.ey);
    let d = lb - la;
    // The part of the segment inside the rectangle (Liang–Barsky clipping).
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    let mut meets = true;
    for (p, q) in [(-d.x, la.x + ex), (d.x, ex - la.x), (-d.y, la.y + ey), (d.y, ey - la.y)] {
        if p == 0.0 {
            if q < 0.0 {
                meets = false;
                break;
            }
        } else {
            let s = q / p;
            if p < 0.0 {
                t0 = t0.max(s);
            } else {
                t1 = t1.min(s);
            }
        }
    }
    if meets && t0 <= t1 {
        // Inside, the signed distance max(|x| − ex, |y| − ey) is linear between the lines x = 0,
        // y = 0 and |x| − |y| = ex − ey; its least value over [t0, t1] is at one of them or at an end.
        let at = |t: f64| sd_local(la + d * t, ex, ey);
        let mut ts = [t0, t1, -la.x / d.x, -la.y / d.y, f64::NAN, f64::NAN, f64::NAN, f64::NAN];
        for (k, (sx, sy)) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)].into_iter().enumerate() {
            // sx·x(t) − sy·y(t) = ex − ey
            ts[4 + k] = (ex - ey - (sx * la.x - sy * la.y)) / (sx * d.x - sy * d.y);
        }
        let mut best = (at(t0), t0);
        for t in ts {
            // A division by zero gives no break point (inf or NaN), and is passed over.
            if t.is_finite() && t >= t0 && t <= t1 {
                let v = at(t);
                if v < best.0 {
                    best = (v, t);
                }
            }
        }
        return best;
    }
    // Apart: nearest at an end of the segment, or at a corner of the rectangle.
    let mut best = (sd_local(la, ex, ey), 0.0);
    let vb = sd_local(lb, ex, ey);
    if vb < best.0 {
        best = (vb, 1.0);
    }
    for c in [Pt::new(ex, ey), Pt::new(-ex, ey), Pt::new(-ex, -ey), Pt::new(ex, -ey)] {
        let (dc, t) = pt_seg(c, la, lb);
        if dc < best.0 {
            best = (dc, t);
        }
    }
    best
}

/// Signed distance from a point to a polygon's area: negative inside (`geom::poly_sdf`).
pub fn sd_pt_poly(p: Pt, poly: &[Pt]) -> f64 {
    poly_sdf(p, poly)
}

/// Distance from segment a–b to a polygon's area, with where along a→b it is least: 0 when an end
/// is inside or the segment crosses its outline. This is the test `drc` makes of a track against
/// a keep-out (an end inside, or the outline nearer than half the width).
pub fn seg_poly(a: Pt, b: Pt, poly: &[Pt]) -> (f64, f64) {
    if point_in_poly(a, poly) {
        return (0.0, 0.0);
    }
    if point_in_poly(b, poly) {
        // Crosses the outline somewhere: the crossing is the nearest point.
        let n = poly.len();
        let t = (0..n).map(|i| seg_seg(a, b, poly[i], poly[(i + 1) % n])).filter(|x| x.0 == 0.0).map(|x| x.1).fold(1.0, f64::min);
        return (0.0, t);
    }
    let n = poly.len();
    let mut best = (f64::INFINITY, 0.0);
    for i in 0..n {
        let x = seg_seg(a, b, poly[i], poly[(i + 1) % n]);
        if x.0 < best.0 {
            best = x;
        }
    }
    best
}

/// Is the point inside the polygon? Even-odd (`geom::point_in_poly`).
pub fn in_poly(p: Pt, poly: &[Pt]) -> bool {
    point_in_poly(p, poly)
}

/// Is the point inside an outline given as a soup of segments, in no order and of any number of
/// loops (the board's `edges`: outline, cut-outs, slots of footprints)? Even-odd rule over a ray
/// to the right: a cut-out inside the outline counts as outside, as it should. The half-open
/// test on y counts a ray through a vertex once.
pub fn in_soup(p: Pt, edges: &[(Pt, Pt)]) -> bool {
    let mut inside = false;
    for &(a, b) in edges {
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rectangle_at_a_right_angle_takes_points_into_its_frame_exactly() {
        let (r, rad) = Rect::of(&RBox { c: Pt::new(1.0, 2.0), hx: 0.775, hy: 0.3, r: 0.15, rot: 90.0 });
        assert_eq!((r.cos, r.sin), (0.0, 1.0));
        assert_eq!(rad, 0.15);
        let l = r.local(Pt::new(1.5, 2.0));
        assert_eq!(r.world(l), Pt::new(1.5, 2.0));
    }

    #[test]
    fn segment_and_rectangle_crossing_give_the_depth_of_the_deepest_point() {
        let (r, _) = Rect::of(&RBox { c: Pt::new(0.0, 0.0), hx: 1.0, hy: 0.5, r: 0.0, rot: 0.0 });
        let (d, t) = sd_seg_rect(Pt::new(-3.0, 0.0), Pt::new(3.0, 0.0), &r);
        assert!((d + 0.5).abs() < 1e-12 && (0.25..=0.75).contains(&t), "{d} {t}");
        let (d, t) = sd_seg_rect(Pt::new(-3.0, 1.5), Pt::new(3.0, 1.5), &r);
        assert!((d - 1.0).abs() < 1e-12 && (t - 0.5).abs() < 0.2, "{d} {t}");
        // Past a corner: the corner is nearest.
        let (d, _) = sd_seg_rect(Pt::new(2.0, 0.0), Pt::new(0.0, 2.0), &r);
        assert!((d - (2.0 - 1.5) / 2f64.sqrt()).abs() < 1e-12, "{d}");
    }

    #[test]
    fn a_soup_of_edges_has_an_inside_and_a_cut_out() {
        let sq = |x0: f64, y0: f64, s: f64| {
            let p = [Pt::new(x0, y0), Pt::new(x0 + s, y0), Pt::new(x0 + s, y0 + s), Pt::new(x0, y0 + s)];
            (0..4).map(|i| (p[i], p[(i + 1) % 4])).collect::<Vec<_>>()
        };
        let mut e = sq(0.0, 0.0, 10.0);
        e.extend(sq(4.0, 4.0, 2.0));
        assert!(in_soup(Pt::new(1.0, 1.0), &e));
        assert!(!in_soup(Pt::new(5.0, 5.0), &e));
        assert!(!in_soup(Pt::new(11.0, 5.0), &e));
    }

    #[test]
    fn snapping_puts_points_on_the_lattice() {
        assert_eq!(snap_pt(Pt::new(1.23456, -0.00004)), Pt::new(1.2346, -0.0));
    }
}
