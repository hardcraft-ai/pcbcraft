// SPDX-License-Identifier: Apache-2.0
//! Plane geometry in millimetres. Y grows downwards, as in KiCad.

use std::ops::{Add, Mul, Sub};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Pt {
    pub x: f64,
    pub y: f64,
}

impl Pt {
    pub const fn new(x: f64, y: f64) -> Pt {
        Pt { x, y }
    }
    pub fn dot(self, o: Pt) -> f64 {
        self.x * o.x + self.y * o.y
    }
    pub fn cross(self, o: Pt) -> f64 {
        self.x * o.y - self.y * o.x
    }
    pub fn len(self) -> f64 {
        self.x.hypot(self.y)
    }
    pub fn dist(self, o: Pt) -> f64 {
        (self - o).len()
    }
    pub fn manhattan(self, o: Pt) -> f64 {
        (self.x - o.x).abs() + (self.y - o.y).abs()
    }
}

impl Add for Pt {
    type Output = Pt;
    fn add(self, o: Pt) -> Pt {
        Pt::new(self.x + o.x, self.y + o.y)
    }
}
impl Sub for Pt {
    type Output = Pt;
    fn sub(self, o: Pt) -> Pt {
        Pt::new(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f64> for Pt {
    type Output = Pt;
    fn mul(self, k: f64) -> Pt {
        Pt::new(self.x * k, self.y * k)
    }
}

/// Rotation the way KiCad stores it: a positive angle turns counter-clockwise on screen.
pub fn rot(p: Pt, deg: f64) -> Pt {
    let (s, c) = sin_cos(deg);
    Pt::new(p.x * c + p.y * s, -p.x * s + p.y * c)
}

/// Inverse of [`rot`].
pub fn unrot(p: Pt, deg: f64) -> Pt {
    let (s, c) = sin_cos(deg);
    Pt::new(p.x * c - p.y * s, p.x * s + p.y * c)
}

/// Exact values at the right angles, so that boxes stay axis aligned.
fn sin_cos(deg: f64) -> (f64, f64) {
    let d = deg.rem_euclid(360.0);
    if d == 0.0 {
        (0.0, 1.0)
    } else if d == 90.0 {
        (1.0, 0.0)
    } else if d == 180.0 {
        (0.0, -1.0)
    } else if d == 270.0 {
        (-1.0, 0.0)
    } else {
        d.to_radians().sin_cos()
    }
}

pub fn norm_angle(deg: f64) -> f64 {
    let d = deg.rem_euclid(360.0);
    if d > 180.0 {
        d - 360.0
    } else {
        d
    }
}

pub fn dist_pt_seg(p: Pt, a: Pt, b: Pt) -> f64 {
    let ab = b - a;
    let l2 = ab.dot(ab);
    if l2 < 1e-18 {
        return p.dist(a);
    }
    let t = ((p - a).dot(ab) / l2).clamp(0.0, 1.0);
    p.dist(a + ab * t)
}

pub fn dist_seg_seg(a: Pt, b: Pt, c: Pt, d: Pt) -> f64 {
    let o1 = (b - a).cross(c - a);
    let o2 = (b - a).cross(d - a);
    let o3 = (d - c).cross(a - c);
    let o4 = (d - c).cross(b - c);
    if o1 * o2 < 0.0 && o3 * o4 < 0.0 {
        return 0.0;
    }
    dist_pt_seg(a, c, d)
        .min(dist_pt_seg(b, c, d))
        .min(dist_pt_seg(c, a, b))
        .min(dist_pt_seg(d, a, b))
}

/// Is the point inside the polygon? Even-odd rule, so holes drawn as inner loops work too.
pub fn point_in_poly(p: Pt, poly: &[Pt]) -> bool {
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    inside
}

/// Distance from a point to a polygon's area: negative inside, distance to the edge outside.
pub fn poly_sdf(p: Pt, poly: &[Pt]) -> f64 {
    let n = poly.len();
    let d = (0..n).map(|i| dist_pt_seg(p, poly[i], poly[(i + 1) % n])).fold(f64::INFINITY, f64::min);
    if point_in_poly(p, poly) {
        -d
    } else {
        d
    }
}

/// Axis aligned box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub lo: Pt,
    pub hi: Pt,
}

impl Aabb {
    pub fn empty() -> Aabb {
        Aabb { lo: Pt::new(f64::INFINITY, f64::INFINITY), hi: Pt::new(f64::NEG_INFINITY, f64::NEG_INFINITY) }
    }
    pub fn is_empty(&self) -> bool {
        self.lo.x > self.hi.x || self.lo.y > self.hi.y
    }
    pub fn add(&mut self, p: Pt) {
        self.lo.x = self.lo.x.min(p.x);
        self.lo.y = self.lo.y.min(p.y);
        self.hi.x = self.hi.x.max(p.x);
        self.hi.y = self.hi.y.max(p.y);
    }
    pub fn grow(&self, d: f64) -> Aabb {
        Aabb { lo: Pt::new(self.lo.x - d, self.lo.y - d), hi: Pt::new(self.hi.x + d, self.hi.y + d) }
    }
    pub fn w(&self) -> f64 {
        self.hi.x - self.lo.x
    }
    pub fn h(&self) -> f64 {
        self.hi.y - self.lo.y
    }
    pub fn area(&self) -> f64 {
        self.w().max(0.0) * self.h().max(0.0)
    }
    pub fn center(&self) -> Pt {
        (self.lo + self.hi) * 0.5
    }
    /// Free distance to another box: 0 when they touch or overlap.
    pub fn gap(&self, o: &Aabb) -> f64 {
        let dx = (self.lo.x - o.hi.x).max(o.lo.x - self.hi.x).max(0.0);
        let dy = (self.lo.y - o.hi.y).max(o.lo.y - self.hi.y).max(0.0);
        dx.hypot(dy)
    }
    pub fn contains(&self, p: Pt) -> bool {
        p.x >= self.lo.x && p.x <= self.hi.x && p.y >= self.lo.y && p.y <= self.hi.y
    }

    pub fn overlap(&self, o: &Aabb) -> f64 {
        let w = self.hi.x.min(o.hi.x) - self.lo.x.max(o.lo.x);
        let h = self.hi.y.min(o.hi.y) - self.lo.y.max(o.lo.y);
        if w > 0.0 && h > 0.0 {
            w * h
        } else {
            0.0
        }
    }
}

/// Rounded box: covers rectangles, rounded rectangles, ovals and circles.
#[derive(Clone, Copy, Debug)]
pub struct RBox {
    pub c: Pt,
    pub hx: f64,
    pub hy: f64,
    /// Corner radius.
    pub r: f64,
    /// Rotation in degrees, KiCad convention.
    pub rot: f64,
}

impl RBox {
    pub fn circle(c: Pt, r: f64) -> RBox {
        RBox { c, hx: r, hy: r, r, rot: 0.0 }
    }

    /// Signed distance from the edge: negative inside.
    pub fn sdf(&self, p: Pt) -> f64 {
        let l = unrot(p - self.c, self.rot);
        let qx = l.x.abs() - (self.hx - self.r);
        let qy = l.y.abs() - (self.hy - self.r);
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - self.r
    }

    pub fn aabb(&self) -> Aabb {
        let mut b = Aabb::empty();
        for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
            b.add(self.c + rot(Pt::new(self.hx * sx, self.hy * sy), self.rot));
        }
        b
    }

    /// Smallest signed distance along the segment a–b. The distance to a convex shape is a convex
    /// function along a line, so a golden section search finds the minimum.
    pub fn dist_seg(&self, a: Pt, b: Pt) -> f64 {
        let f = |t: f64| self.sdf(a + (b - a) * t);
        const K: f64 = 0.618_033_988_749_895;
        let (mut lo, mut hi) = (0.0f64, 1.0f64);
        let mut x1 = hi - K * (hi - lo);
        let mut x2 = lo + K * (hi - lo);
        let (mut f1, mut f2) = (f(x1), f(x2));
        for _ in 0..40 {
            if f1 < f2 {
                hi = x2;
                x2 = x1;
                f2 = f1;
                x1 = hi - K * (hi - lo);
                f1 = f(x1);
            } else {
                lo = x1;
                x1 = x2;
                f1 = f2;
                x2 = lo + K * (hi - lo);
                f2 = f(x2);
            }
        }
        f1.min(f2).min(f(0.0)).min(f(1.0))
    }
}

/// Points of the arc through three points, ends included.
pub fn arc_points(start: Pt, mid: Pt, end: Pt) -> Vec<Pt> {
    let d = 2.0 * (start.x * (mid.y - end.y) + mid.x * (end.y - start.y) + end.x * (start.y - mid.y));
    if d.abs() < 1e-12 {
        return vec![start, end];
    }
    let s2 = start.dot(start);
    let m2 = mid.dot(mid);
    let e2 = end.dot(end);
    let c = Pt::new(
        (s2 * (mid.y - end.y) + m2 * (end.y - start.y) + e2 * (start.y - mid.y)) / d,
        (s2 * (end.x - mid.x) + m2 * (start.x - end.x) + e2 * (mid.x - start.x)) / d,
    );
    let r = c.dist(start);
    let ang = |p: Pt| (p.y - c.y).atan2(p.x - c.x);
    let a0 = ang(start);
    let tau = std::f64::consts::TAU;
    let mut am = (ang(mid) - a0).rem_euclid(tau);
    let mut ae = (ang(end) - a0).rem_euclid(tau);
    if am > ae {
        // The arc runs the other way round.
        am -= tau;
        ae -= tau;
    }
    let _ = am;
    let n = ((ae.abs() / (tau / 36.0)).ceil() as usize).max(2);
    (0..=n)
        .map(|i| {
            let a = a0 + ae * i as f64 / n as f64;
            Pt::new(c.x + r * a.cos(), c.y + r * a.sin())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kicad_rotation() {
        let p = rot(Pt::new(1.0, 0.0), 90.0);
        assert!((p.x - 0.0).abs() < 1e-12 && (p.y + 1.0).abs() < 1e-12);
        let q = unrot(p, 90.0);
        assert!((q.x - 1.0).abs() < 1e-12 && q.y.abs() < 1e-12);
    }

    #[test]
    fn rbox_distance() {
        let b = RBox { c: Pt::new(0.0, 0.0), hx: 1.0, hy: 0.5, r: 0.0, rot: 0.0 };
        assert!((b.sdf(Pt::new(2.0, 0.0)) - 1.0).abs() < 1e-12);
        assert!((b.sdf(Pt::new(0.0, 0.0)) + 0.5).abs() < 1e-12);
        let d = b.dist_seg(Pt::new(-3.0, 1.5), Pt::new(3.0, 1.5));
        assert!((d - 1.0).abs() < 1e-6);
        let c = RBox::circle(Pt::new(0.0, 0.0), 1.0);
        assert!((c.sdf(Pt::new(3.0, 4.0)) - 4.0).abs() < 1e-12);
    }

    #[test]
    fn segments() {
        let d = dist_seg_seg(Pt::new(0.0, 0.0), Pt::new(2.0, 0.0), Pt::new(1.0, 1.0), Pt::new(1.0, 3.0));
        assert!((d - 1.0).abs() < 1e-12);
        let x = dist_seg_seg(Pt::new(0.0, 0.0), Pt::new(2.0, 2.0), Pt::new(0.0, 2.0), Pt::new(2.0, 0.0));
        assert_eq!(x, 0.0);
    }
}
