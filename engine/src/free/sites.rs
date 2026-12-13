// SPDX-License-Identifier: Apache-2.0
//! Via sites: where a through via may stand (design.md S2, S3).
//!
//! Our boards are short of room for vias rather than for tracks, so where a via can go decides
//! completion. A site is only ever a point that `World::via_cast` let through and that lies inside
//! the board; this file finds candidates worth that test, in the order the reviews asked for:
//!
//! 1. `via_ray`: the ray from a node towards its target, cut by the *via hulls* of everything on
//!    the layers a via spans (each obstacle grown by what a via must keep from it, the copper and
//!    the hole apart); the ends of the free stretches next to the node and next to the first
//!    obstacle. The stretches are exact: a grown point is a disc, a grown segment a capsule, a
//!    grown rectangle the union of four discs and two boxes, and a line meets each in one interval.
//! 2. Push-out: the nearest point on the via hull of each thing in the way.
//! 3. Crossings of the via hulls of two things in the way: where a via fits between both.
//! 4. The corners of the via hull of the worst thing in the way.
//!
//! At most a given number of via casts per call (24). Sites found are kept in a pool for the pass
//! (0.25 mm buckets): a new one within 0.1 mm of a pooled one is that one, so the searches of
//! several connections meet at the same places instead of minting points of their own.

use super::geom::{pt_seg, snap_pt};
use super::hull::core_hull;
use super::world::{Core, Hits, Kind, World, HUG, NONE};
use crate::board::{PadKind, NO_NET};
use crate::geom::{point_in_poly, Pt};
use std::borrow::Cow;
use std::collections::HashMap;

/// A place a via's centre must keep out of: a core grown by `r`.
#[derive(Clone, Debug)]
pub struct Shape<'a> {
    pub core: Cow<'a, Core>,
    pub r: f64,
}

impl Shape<'_> {
    /// How far a point is from the shape's core (signed for areas).
    pub fn dist(&self, p: Pt) -> f64 {
        self.core.dist_pt(p)
    }

    /// Whether a via centre at `p` is in it (within the shape's radius, less the accept margin).
    pub fn holds(&self, p: Pt) -> bool {
        self.dist(p) < self.r - super::world::ACCEPT
    }
}

/// What a via of `dia` and `drill` for `net` must keep out of round item `id`: its copper grown by
/// the gap a via needs from it (with both rings, L4), and its hole grown by the hole-to-hole
/// distance. Exactly the terms of `World::via_cast`, as shapes.
pub fn via_shapes(w: &World, id: u32, net: usize, dia: f64, drill: f64) -> Vec<Shape<'_>> {
    let x = w.item(id);
    let rules = &w.rules;
    let mut v = Vec::new();
    match x.kind {
        Kind::Edge { sag } => v.push(Shape { core: Cow::Borrowed(&x.core), r: dia / 2.0 + rules.edge_clearance + sag }),
        Kind::Keepout { no_vias, .. } => {
            if no_vias {
                v.push(Shape { core: Cow::Borrowed(&x.core), r: dia / 2.0 });
            }
        }
        _ => {
            let own = x.net == net && net != NO_NET;
            if !own {
                v.push(Shape { core: Cow::Borrowed(&x.core), r: x.r + dia / 2.0 + w.via_need(net, (dia - drill) / 2.0, x) });
            } else if let Kind::Pad { kind: PadKind::Smd, via_gap, .. } = x.kind {
                // A pad named for a via in it lets one stand inside it, but asks the gap of one
                // beside it like any other: the shape holds both, on the safe side.
                v.push(Shape { core: Cow::Borrowed(&x.core), r: x.r + dia / 2.0 + via_gap });
            }
            if let Some(d) = x.drill() {
                v.push(Shape { core: Cow::Owned(Core::Pt(x.centre())), r: (drill + d) / 2.0 + rules.hole_to_hole });
            }
        }
    }
    v
}

/// Where line o + t·d meets the disc of radius r round c: the interval of t.
fn circle_iv(o: Pt, d: Pt, c: Pt, r: f64) -> Option<(f64, f64)> {
    let oc = o - c;
    let a = d.dot(d);
    let b = d.dot(oc) / a;
    let disc = b * b - (oc.dot(oc) - r * r) / a;
    if disc <= 0.0 {
        return None;
    }
    let s = disc.sqrt();
    Some((-b - s, -b + s))
}

/// Where line o + t·d crosses the box [x0, x1] × [y0, y1] (Liang–Barsky).
fn box_iv(o: Pt, d: Pt, x0: f64, x1: f64, y0: f64, y1: f64) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
    for (p, q) in [(-d.x, o.x - x0), (d.x, x1 - o.x), (-d.y, o.y - y0), (d.y, y1 - o.y)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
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
    (t0 < t1).then_some((t0, t1))
}

/// The union of intervals of one convex shape's pieces: one interval.
fn hull_of(ivs: impl Iterator<Item = Option<(f64, f64)>>) -> Option<(f64, f64)> {
    ivs.flatten().fold(None, |m: Option<(f64, f64)>, (a, b)| Some(m.map_or((a, b), |(x, y)| (x.min(a), y.max(b)))))
}

/// The capsule round segment a–b of radius r met by line o + t·d.
fn capsule_iv(o: Pt, d: Pt, a: Pt, b: Pt, r: f64) -> Option<(f64, f64)> {
    let l = a.dist(b);
    if l < 1e-12 {
        return circle_iv(o, d, a, r);
    }
    let u = (b - a) * (1.0 / l);
    let n = Pt::new(-u.y, u.x);
    let lo = Pt::new((o - a).dot(u), (o - a).dot(n));
    let ld = Pt::new(d.dot(u), d.dot(n));
    hull_of([circle_iv(o, d, a, r), circle_iv(o, d, b, r), box_iv(lo, ld, 0.0, l, -r, r)].into_iter())
}

/// The intervals of t where a via centre on line o + t·d (d of unit length) is in a shape grown by
/// `extra` more.
pub fn shape_intervals(o: Pt, d: Pt, s: &Shape, extra: f64, out: &mut Vec<(f64, f64)>) {
    let r = s.r + extra;
    match s.core.as_ref() {
        Core::Pt(c) => out.extend(circle_iv(o, d, *c, r)),
        Core::Seg(a, b) => out.extend(capsule_iv(o, d, *a, *b, r)),
        Core::Rect(rect) => {
            let lo = rect.local(o);
            let ld = rect.local(o + d) - lo;
            let (ex, ey) = (rect.ex, rect.ey);
            let corners = [Pt::new(ex, ey), Pt::new(-ex, ey), Pt::new(-ex, -ey), Pt::new(ex, -ey)];
            let pieces = corners.iter().map(|c| circle_iv(lo, ld, *c, r)).chain([box_iv(lo, ld, -ex - r, ex + r, -ey, ey), box_iv(lo, ld, -ex, ex, -ey - r, ey + r)]);
            out.extend(hull_of(pieces));
        }
        Core::Poly(poly) => {
            let n = poly.len();
            let mut cross = Vec::new();
            for i in 0..n {
                let (a, b) = (poly[i], poly[(i + 1) % n]);
                out.extend(capsule_iv(o, d, a, b, r));
                // Where the line crosses this side.
                let e = b - a;
                let den = d.cross(e);
                if den.abs() > 1e-15 {
                    let t = (a - o).cross(e) / den;
                    let s = (a - o).cross(d) / den;
                    if (0.0..1.0).contains(&s) {
                        cross.push(t);
                    }
                }
            }
            cross.sort_by(f64::total_cmp);
            for pair in cross.chunks(2) {
                if pair.len() == 2 {
                    out.push((pair[0], pair[1]));
                }
            }
        }
    }
}

/// A ray cut by the via hulls of what is on it: the free stretches, by rising t (mm from `o`).
#[derive(Clone, Debug)]
pub struct Ray {
    pub o: Pt,
    pub d: Pt,
    pub len: f64,
    pub free: Vec<(f64, f64)>,
}

impl Ray {
    pub fn at(&self, t: f64) -> Pt {
        self.o + self.d * t
    }

    /// The candidates of the ray: the node itself where a via fits there, the end of the free
    /// stretch next to the node or next to the first thing in the way, and the start of the
    /// stretch beyond it. On the lattice; not yet cast.
    pub fn sites(&self) -> Vec<Pt> {
        let mut v = Vec::new();
        let mut push = |t: f64| {
            let p = snap_pt(self.at(t));
            if !v.iter().any(|q: &Pt| q.dist(p) < 1e-4) {
                v.push(p);
            }
        };
        let Some(&(a0, b0)) = self.free.first() else { return v };
        push(a0);
        if b0 < self.len - 1e-9 {
            push(b0);
        }
        if let Some(&(a1, _)) = self.free.get(1) {
            push(a1);
        }
        v
    }
}

/// The ray from `o` towards `toward`, `len` mm long at most, cut by the via hulls (grown by
/// [`HUG`]) of everything a via of `net` would meet on its layers, the stretches outside the board
/// dropped. A via anywhere on a free stretch would pass `via_cast` but for the lattice.
pub fn via_ray(w: &World, o: Pt, toward: Pt, len: f64, net: usize, near: &mut Vec<u32>) -> Ray {
    let v = toward - o;
    let l = v.len();
    let d = if l < 1e-12 { Pt::new(1.0, 0.0) } else { v * (1.0 / l) };
    let len = len.max(0.0);
    let (dia, drill) = w.rules.via(net);
    let end = o + d * len;
    w.near_items(o, end, w.via_grow(dia, drill), (1u32 << w.layers()) - 1, near);
    let mut blocked = Vec::new();
    for &id in near.iter() {
        for s in via_shapes(w, id, net, dia, drill) {
            shape_intervals(o, d, &s, HUG, &mut blocked);
        }
    }
    blocked.retain(|iv| iv.1 > 0.0 && iv.0 < len);
    blocked.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut free = Vec::new();
    let mut at = 0.0f64;
    for (a, b) in blocked {
        if a > at {
            free.push((at, a));
        }
        at = at.max(b);
    }
    if at < len {
        free.push((at, len));
    }
    free.retain(|&(a, b)| w.inside(o + d * ((a + b) / 2.0)));
    Ray { o, d, len, free }
}

/// The nearest point to `p` on the edge of a shape grown by [`HUG`]: where a via pushed out of it
/// stands.
pub fn push_out(p: Pt, s: &Shape) -> Pt {
    let r = s.r + HUG;
    let away = |from: Pt, fallback: Pt| {
        let v = p - from;
        if v.len() < 1e-12 {
            fallback
        } else {
            v * (1.0 / v.len())
        }
    };
    match s.core.as_ref() {
        Core::Pt(c) => *c + away(*c, Pt::new(1.0, 0.0)) * r,
        Core::Seg(a, b) => {
            let (_, t) = pt_seg(p, *a, *b);
            let q = *a + (*b - *a) * t;
            let e = *b - *a;
            let n = if e.len() < 1e-12 { Pt::new(1.0, 0.0) } else { Pt::new(-e.y, e.x) * (1.0 / e.len()) };
            q + away(q, n) * r
        }
        Core::Rect(rect) => {
            let l = rect.local(p);
            let sgn = |v: f64| if v < 0.0 { -1.0 } else { 1.0 };
            let inside = l.x.abs() <= rect.ex && l.y.abs() <= rect.ey;
            let target = if inside {
                if rect.ex - l.x.abs() < rect.ey - l.y.abs() {
                    Pt::new(sgn(l.x) * (rect.ex + r), l.y)
                } else {
                    Pt::new(l.x, sgn(l.y) * (rect.ey + r))
                }
            } else {
                let c = Pt::new(l.x.clamp(-rect.ex, rect.ex), l.y.clamp(-rect.ey, rect.ey));
                let v = l - c;
                c + v * (r / v.len())
            };
            rect.world(target)
        }
        Core::Poly(poly) => {
            let n = poly.len();
            let mut best = (f64::INFINITY, p, Pt::new(1.0, 0.0));
            for i in 0..n {
                let (a, b) = (poly[i], poly[(i + 1) % n]);
                let (dd, t) = pt_seg(p, a, b);
                if dd < best.0 {
                    let e = b - a;
                    let nn = if e.len() < 1e-12 { Pt::new(1.0, 0.0) } else { Pt::new(-e.y, e.x) * (1.0 / e.len()) };
                    best = (dd, a + e * t, nn);
                }
            }
            let q = best.1;
            let dir = if point_in_poly(p, poly) {
                let v = q - p;
                if v.len() < 1e-12 {
                    best.2
                } else {
                    v * (1.0 / v.len())
                }
            } else {
                away(q, best.2)
            };
            q + dir * r
        }
    }
}

/// Where the edges of two shapes grown by [`HUG`] cross, near `p`: exactly for two discs, else by
/// pushing out of one and the other in turn, starting with each. Up to two points.
pub fn crossings(p: Pt, a: &Shape, b: &Shape) -> Vec<Pt> {
    if let (Core::Pt(c1), Core::Pt(c2)) = (a.core.as_ref(), b.core.as_ref()) {
        let (r1, r2) = (a.r + HUG, b.r + HUG);
        let d = c1.dist(*c2);
        if d < 1e-12 || d > r1 + r2 || d < (r1 - r2).abs() {
            return Vec::new();
        }
        let x = (d * d + r1 * r1 - r2 * r2) / (2.0 * d);
        let h = (r1 * r1 - x * x).max(0.0).sqrt();
        let u = (*c2 - *c1) * (1.0 / d);
        let n = Pt::new(-u.y, u.x);
        let m = *c1 + u * x;
        return vec![m + n * h, m - n * h];
    }
    let mut out = Vec::new();
    for (first, second) in [(a, b), (b, a)] {
        let mut x = push_out(p, first);
        for _ in 0..6 {
            if second.holds(x) {
                x = push_out(x, second);
            } else if first.holds(x) {
                x = push_out(x, first);
            } else {
                break;
            }
        }
        if !first.holds(x) && !second.holds(x) {
            out.push(x);
        }
    }
    out
}

/// Legal via sites for `net` near `p`, nearest first: `p` itself, or the points pushed out of
/// what is in the way there, the crossings of two such, the corners of the worst one, and so on
/// once more from those. At most `cap` via casts (counted into `casts`), at most `want` sites.
/// Every site passed `via_cast` and lies inside the board.
pub fn sites_near(w: &World, p: Pt, net: usize, cap: usize, want: usize, hits: &mut Hits, casts: &mut usize) -> Vec<Pt> {
    let (dia, drill) = w.rules.via(net);
    let mut found = Vec::new();
    let mut queue: Vec<(Pt, u8)> = vec![(snap_pt(p), 0)];
    let mut seen: Vec<Pt> = Vec::new();
    let mut spent = 0;
    while spent < cap && found.len() < want {
        // The nearest candidate not yet tried.
        let Some(k) = (0..queue.len()).min_by(|&i, &j| queue[i].0.dist(p).total_cmp(&queue[j].0.dist(p)).then(i.cmp(&j))) else { break };
        let (c, depth) = queue.swap_remove(k);
        if seen.iter().any(|s| s.dist(c) < 1e-4) {
            continue;
        }
        seen.push(c);
        if !w.inside(c) {
            continue;
        }
        w.via_cast(c, net, hits);
        spent += 1;
        *casts += 1;
        if hits.free() {
            found.push(c);
            continue;
        }
        if depth >= 2 {
            continue;
        }
        let blockers: Vec<u32> = hits.hard.iter().chain(&hits.soft).map(|h| h.item).take(3).collect();
        if blockers.contains(&NONE) {
            break;
        }
        let mut held: Vec<Shape> = Vec::new();
        for &b in &blockers {
            for s in via_shapes(w, b, net, dia, drill) {
                if s.holds(c) {
                    queue.push((snap_pt(push_out(c, &s)), depth + 1));
                    held.push(s);
                }
            }
        }
        for i in 0..held.len().min(3) {
            for j in i + 1..held.len().min(3) {
                for x in crossings(c, &held[i], &held[j]) {
                    queue.push((snap_pt(x), depth + 1));
                }
            }
        }
        if depth == 0 {
            if let Some(s) = held.first() {
                for x in core_hull(&s.core, s.r + HUG) {
                    queue.push((x, depth + 1));
                }
            }
        }
    }
    found
}

/// The via sites of a pass: buckets of 0.25 mm for finding one already pooled within 0.1 mm, and
/// of 2 mm for the nearest ahead of a node. The buckets are looked up, never walked, and each
/// keeps its sites in the order they came.
#[derive(Clone, Debug, Default)]
pub struct SitePool {
    fine: HashMap<(i64, i64), Vec<Pt>>,
    coarse: HashMap<(i64, i64), Vec<Pt>>,
    pub count: usize,
}

const FINE: f64 = 0.25;
const COARSE: f64 = 2.0;
/// A new site this near a pooled one is the pooled one, mm.
pub const REUSE: f64 = 0.1;

impl SitePool {
    fn key(p: Pt, cell: f64) -> (i64, i64) {
        ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64)
    }

    /// A pooled site within `REUSE` of `p`, the nearest.
    pub fn find(&self, p: Pt) -> Option<Pt> {
        let (kx, ky) = SitePool::key(p, FINE);
        let mut best: Option<(f64, Pt)> = None;
        for y in ky - 1..=ky + 1 {
            for x in kx - 1..=kx + 1 {
                for &s in self.fine.get(&(x, y)).into_iter().flatten() {
                    let d = s.dist(p);
                    if d <= REUSE && best.is_none_or(|b| d < b.0) {
                        best = Some((d, s));
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Pool a site, unless one is pooled within `REUSE` already.
    pub fn add(&mut self, p: Pt) {
        if self.find(p).is_some() {
            return;
        }
        self.fine.entry(SitePool::key(p, FINE)).or_default().push(p);
        self.coarse.entry(SitePool::key(p, COARSE)).or_default().push(p);
        self.count += 1;
    }

    /// The `k` pooled sites nearest `u` within `radius` that lie ahead of it, towards `toward`.
    pub fn ahead(&self, u: Pt, toward: Pt, k: usize, radius: f64) -> Vec<Pt> {
        let dir = toward - u;
        let (lo, hi) = (SitePool::key(Pt::new(u.x - radius, u.y - radius), COARSE), SitePool::key(Pt::new(u.x + radius, u.y + radius), COARSE));
        let mut v: Vec<(f64, Pt)> = Vec::new();
        for y in lo.1..=hi.1 {
            for x in lo.0..=hi.0 {
                for &s in self.coarse.get(&(x, y)).into_iter().flatten() {
                    let d = s.dist(u);
                    if d > 1e-4 && d <= radius && (s - u).dot(dir) > 0.0 {
                        v.push((d, s));
                    }
                }
            }
        }
        v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.x.total_cmp(&b.1.x)).then(a.1.y.total_cmp(&b.1.y)));
        v.into_iter().take(k).map(|x| x.1).collect()
    }
}
