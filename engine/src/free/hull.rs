// SPDX-License-Identifier: Apache-2.0
//! Hulls: where the search may turn round an obstacle (design.md §3, L7, S5).
//!
//! The search of the free router is a lazy visibility graph (Lozano-Pérez and Wesley, 1979): it
//! goes straight at its goal, and where something is in the way it turns at the corners of a
//! polygon drawn round that thing. The polygon is the obstacle grown by everything a track must
//! keep from it, `R = X.r + h + need + HUG`, and circumscribed: every edge is at least R from the
//! obstacle's core, so walking an edge is legal against the obstacle, and every corner stands a
//! little further off.
//!
//! - A point core (a via, a round pad) gets a regular 16-gon whose flats face the axes and the
//!   diagonals (L7: an octagon would ask 1.253 mm between two 0.7 mm vias for a 0.2 mm track where
//!   the line of their centres meets a corner; the 16-gon 1.203 mm, the exact figure 1.2).
//! - A segment or a rectangle gets a box in its own frame with its corners cut at 45°.
//! - A chain of pieces (a keep-out's outline, a polyline of kept or laid copper) gets one hull:
//!   the polyline offset by R, its convex joints chamfered in steps of at most 45° and its concave
//!   joints dropped. Hulls of the single pieces would put corners at the joints that are too near
//!   the next piece, and a search through them would need one more step per piece.
//! - A static cluster of fixed copper whose gaps are too narrow for a track (the side of a QFP)
//!   gets the outer corners of its members, so that it is gone round as one; the net's own items
//!   are left out of it.
//!
//! Every corner is put on the lattice outward, away from the core it was made for. The turning
//! points seen from a node are the two extreme corners in angle: no casts are spent on them. A node
//! inside a hull (legal, but in the ear the chamfer leaves) turns at the ends of the edge it lies
//! behind.

use super::geom::{pt_seg, sd_pt_rect, sd_seg_rect, seg_seg, snap, snap_pt, LATTICE};
use super::world::{Core, Kind, World, HUG, NONE};
use crate::board::NO_NET;
use crate::geom::{Aabb, Pt};
use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

/// tan 22.5°: where a 45° chamfer meets the sides of a box grown by R, as a share of R.
pub const K8: f64 = 0.414_213_562_373_095_03;

/// Sides of the hull of a point core.
pub const POINT_SIDES: usize = 16;

/// The lattice point nearest `p` that is not nearer to the core than `p` is: a corner put on the
/// lattice without stepping in towards what it goes round. One of the four lattice points round
/// a point always qualifies for a convex core; the plain rounding is the fallback.
pub fn snap_out(p: Pt, core: &Core) -> Pt {
    let d0 = core.dist_pt(p);
    let (fx, fy) = ((p.x / LATTICE).floor(), (p.y / LATTICE).floor());
    let mut best: Option<(f64, Pt)> = None;
    for (ix, iy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        let q = Pt::new(snap((fx + ix) * LATTICE), snap((fy + iy) * LATTICE));
        if core.dist_pt(q) >= d0 - 1e-12 {
            let m = q.dist(p);
            if best.is_none_or(|b| m < b.0) {
                best = Some((m, q));
            }
        }
    }
    best.map_or(snap_pt(p), |b| b.1)
}

/// The eight corners of a box of half sizes `ex`, `ey` grown by `r` with its corners cut at 45°,
/// in the box's own frame, counter-clockwise.
fn box_local(ex: f64, ey: f64, r: f64) -> [Pt; 8] {
    let (x, y, xk, yk) = (ex + r, ey + r, ex + r * K8, ey + r * K8);
    [Pt::new(x, -yk), Pt::new(x, yk), Pt::new(xk, y), Pt::new(-xk, y), Pt::new(-x, yk), Pt::new(-x, -yk), Pt::new(-xk, -y), Pt::new(xk, -y)]
}

/// The hull of a core grown by `r` (the whole radius R): corners on the lattice, outward.
pub fn core_hull(core: &Core, r: f64) -> Vec<Pt> {
    match core {
        Core::Pt(c) => point_hull(*c, r),
        Core::Seg(a, b) => {
            let l = a.dist(*b);
            if l < 1e-9 {
                return point_hull(*a, r);
            }
            let u = (*b - *a) * (1.0 / l);
            let n = Pt::new(-u.y, u.x);
            let m = (*a + *b) * 0.5;
            box_local(l / 2.0, 0.0, r).iter().map(|q| snap_out(m + u * q.x + n * q.y, core)).collect()
        }
        Core::Rect(rect) => box_local(rect.ex, rect.ey, r).iter().map(|q| snap_out(rect.world(*q), core)).collect(),
        Core::Poly(poly) => chain_hull(poly, true, r),
    }
}

/// The 16-gon round a point, flats facing the axes and the diagonals.
fn point_hull(c: Pt, r: f64) -> Vec<Pt> {
    let n = POINT_SIDES as f64;
    let rr = r / (PI / n).cos();
    let core = Core::Pt(c);
    (0..POINT_SIDES)
        .map(|j| {
            let a = (2 * j + 1) as f64 * PI / n;
            snap_out(c + Pt::new(a.cos(), a.sin()) * rr, &core)
        })
        .collect()
}

/// An angle put into (−π, π].
fn wrap(a: f64) -> f64 {
    let mut a = a % (2.0 * PI);
    if a > PI {
        a -= 2.0 * PI;
    } else if a <= -PI {
        a += 2.0 * PI;
    }
    a
}

/// The corners of the arc round `j` of radius `r` along which the outward direction turns from
/// angle `a0` by `delta` (> 0), circumscribed in steps of at most 45°.
fn fan(out: &mut Vec<Pt>, j: Pt, a0: f64, delta: f64, r: f64) {
    if delta <= 1e-9 {
        return;
    }
    let m = ((delta / FRAC_PI_4) - 1e-9).ceil().max(1.0) as usize;
    let al = delta / m as f64;
    let rr = r / (al / 2.0).cos();
    let core = Core::Pt(j);
    for k in 0..m {
        let a = a0 + (k as f64 + 0.5) * al;
        out.push(snap_out(j + Pt::new(a.cos(), a.sin()) * rr, &core));
    }
}

/// The hull of a chain of pieces: the polyline `pts` (closed: a loop, as a keep-out's outline;
/// open: a run of track) grown by `r`, its convex joints chamfered in steps of at most 45° and its
/// concave ones dropped. For a loop it is the outer side alone. Only the corners are kept, as the
/// turning points are the extremes among them.
pub fn chain_hull(pts: &[Pt], closed: bool, r: f64) -> Vec<Pt> {
    // Repeated points out.
    let mut p: Vec<Pt> = Vec::with_capacity(pts.len());
    for &q in pts {
        if p.last().is_none_or(|l: &Pt| l.dist(q) > 1e-9) {
            p.push(q);
        }
    }
    if closed && p.len() > 1 && p[0].dist(*p.last().unwrap()) <= 1e-9 {
        p.pop();
    }
    if p.len() < 2 {
        return p.first().map(|c| point_hull(*c, r)).unwrap_or_default();
    }
    let ang = |a: Pt, b: Pt| (b.y - a.y).atan2(b.x - a.x);
    let mut out = Vec::new();
    if closed {
        if p.len() < 3 {
            return chain_hull(&p, false, r);
        }
        // Counter-clockwise (positive area), so that the outside is on the right of the way round.
        let area: f64 = (0..p.len()).map(|i| p[i].cross(p[(i + 1) % p.len()])).sum();
        if area < 0.0 {
            p.reverse();
        }
        let n = p.len();
        for i in 0..n {
            let (a, b, c) = (p[i], p[(i + 1) % n], p[(i + 2) % n]);
            let (d0, d1) = (ang(a, b), ang(b, c));
            fan(&mut out, b, d0 - FRAC_PI_2, wrap(d1 - d0), r);
        }
        return out;
    }
    let n = p.len();
    let d: Vec<f64> = (0..n - 1).map(|i| ang(p[i], p[i + 1])).collect();
    // The right side forward, the end cap, the left side back, the start cap: the way round with
    // the chain on the left; a joint where the way turns left is convex.
    for i in 0..n - 2 {
        fan(&mut out, p[i + 1], d[i] - FRAC_PI_2, wrap(d[i + 1] - d[i]), r);
    }
    fan(&mut out, p[n - 1], d[n - 2] - FRAC_PI_2, PI, r);
    for i in (0..n - 2).rev() {
        fan(&mut out, p[i + 1], d[i + 1] + FRAC_PI_2, wrap(d[i] - d[i + 1]), r);
    }
    fan(&mut out, p[0], d[0] + FRAC_PI_2, PI, r);
    out
}

/// The two turning points among `pts` seen from `u`: the extremes in angle, left and right. None
/// when they are all round `u` (half a turn or more), or there are none.
pub fn tangents(u: Pt, pts: &[Pt]) -> Option<(Pt, Pt)> {
    let far: Vec<Pt> = pts.iter().copied().filter(|p| p.dist(u) > 1e-6).collect();
    if far.is_empty() {
        return None;
    }
    let mean = far.iter().fold(Pt::default(), |s, p| s + *p) * (1.0 / far.len() as f64);
    let r = mean - u;
    if r.len() < 1e-9 {
        return None;
    }
    let (mut lo, mut hi) = ((f64::INFINITY, far[0]), (f64::NEG_INFINITY, far[0]));
    for &p in &far {
        let v = p - u;
        let a = r.cross(v).atan2(r.dot(v));
        if a < lo.0 {
            lo = (a, p);
        }
        if a > hi.0 {
            hi = (a, p);
        }
    }
    (hi.0 - lo.0 < PI - 1e-9).then_some((lo.1, hi.1))
}

/// The ends of the edge of a closed hull nearest `u`: where a node that stands inside the hull
/// (in the ear a chamfer leaves) turns.
pub fn ear_edge(u: Pt, pts: &[Pt]) -> Option<(Pt, Pt)> {
    let n = pts.len();
    (0..n).map(|i| (pt_seg(u, pts[i], pts[(i + 1) % n]).0, pts[i], pts[(i + 1) % n])).min_by(|a, b| a.0.total_cmp(&b.0)).map(|x| (x.1, x.2))
}

/// The turning points round a convex hull seen from `u`: its tangents, or, from inside it, the
/// ends of the edge nearest.
pub fn turning_points(u: Pt, hull: &[Pt]) -> Option<(Pt, Pt)> {
    tangents(u, hull).or_else(|| ear_edge(u, hull))
}

/// Distance between two cores (0 or below where they overlap). Areas are not measured.
pub fn core_gap(a: &Core, b: &Core) -> f64 {
    match (a, b) {
        (Core::Pt(p), Core::Pt(q)) => p.dist(*q),
        (Core::Pt(p), other) | (other, Core::Pt(p)) => other.dist_pt(*p),
        (Core::Seg(p, q), Core::Seg(r, s)) => seg_seg(*p, *q, *r, *s).0,
        (Core::Seg(p, q), Core::Rect(r)) | (Core::Rect(r), Core::Seg(p, q)) => sd_seg_rect(*p, *q, r).0,
        (Core::Rect(r), Core::Rect(s)) => {
            let edges = |x: &super::geom::Rect| {
                let c = x.corners();
                [(c[0], c[1]), (c[1], c[2]), (c[2], c[3]), (c[3], c[0])]
            };
            let ab = edges(r).iter().map(|e| sd_seg_rect(e.0, e.1, s).0).fold(f64::INFINITY, f64::min);
            let ba = edges(s).iter().map(|e| sd_seg_rect(e.0, e.1, r).0).fold(f64::INFINITY, f64::min);
            if sd_pt_rect(r.c, s) <= 0.0 || sd_pt_rect(s.c, r) <= 0.0 {
                return 0.0f64.min(ab).min(ba);
            }
            ab.min(ba)
        }
        _ => f64::INFINITY,
    }
}

/// A run of pieces of one net on one layer, joined end to end with nothing else at the joints:
/// kept tracks, or a path the router laid.
#[derive(Clone, Debug)]
pub struct Chain {
    pub pts: Vec<Pt>,
    pub items: Vec<u32>,
    /// The widest piece's copper radius.
    pub r: f64,
    pub layer: usize,
    pub net: usize,
}

/// A group of fixed copper on one layer whose gaps are narrower than a track and its two
/// clearances.
#[derive(Clone, Debug)]
pub struct Cluster {
    pub items: Vec<u32>,
    pub layer: usize,
    /// The box round its copper.
    pub bb: Aabb,
}

/// The hulls of a world: its chains and clusters, and the hulls asked for so far.
#[derive(Clone, Debug, Default)]
pub struct Hulls {
    nl: usize,
    pub chains: Vec<Chain>,
    /// Per item, its chain or [`NONE`].
    chain_of: Vec<u32>,
    pub clusters: Vec<Cluster>,
    /// Per item and layer (item × layers + layer), its cluster or [`NONE`].
    cluster_of: Vec<u32>,
    /// How narrow a gap makes a cluster, mm.
    pub gap: f64,
    /// (what: 0 chain, 1 cluster; its index; net) → corners. Looked up, never walked.
    cache: HashMap<(u8, u32, usize), Vec<Pt>>,
}

impl Hulls {
    /// The chains of the copper a world was made with, and its clusters: fixed copper (pads,
    /// tracks, vias) closer together than `gap`.
    pub fn new(w: &World, gap: f64) -> Hulls {
        let mut h = Hulls { nl: w.layers(), gap, ..Default::default() };
        h.grow_to(w);
        // Chains of kept tracks: joined end to end, two ends at a joint and nothing else there.
        let fixed: Vec<u32> = (0..w.items().len() as u32).filter(|&i| w.item(i).alive && w.item(i).fixed && matches!(w.item(i).kind, Kind::Track { .. })).collect();
        h.chain_up(w, &fixed);
        h.cluster_up(w);
        h
    }

    fn grow_to(&mut self, w: &World) {
        let n = w.items().len();
        self.chain_of.resize(n, NONE);
        self.cluster_of.resize(n * self.nl, NONE);
    }

    /// Chains among these track items (each on one layer).
    fn chain_up(&mut self, w: &World, ids: &[u32]) {
        let key = |p: Pt| ((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64);
        // Per (layer, net, point): the pieces ending there.
        let mut ends: std::collections::BTreeMap<(usize, usize, (i64, i64)), Vec<u32>> = std::collections::BTreeMap::new();
        let seg = |i: u32| match w.item(i).core {
            Core::Seg(a, b) => (a, b),
            _ => unreachable!(),
        };
        let layer = |i: u32| w.item(i).layers.trailing_zeros() as usize;
        for &i in ids {
            let (a, b) = seg(i);
            if a.dist(b) < 1e-9 {
                continue;
            }
            for p in [a, b] {
                ends.entry((layer(i), w.item(i).net, key(p))).or_default().push(i);
            }
        }
        let joint = |i: u32, p: Pt| -> Option<u32> {
            let list = &ends[&(layer(i), w.item(i).net, key(p))];
            (list.len() == 2).then(|| if list[0] == i { list[1] } else { list[0] })
        };
        let mut done: std::collections::BTreeSet<u32> = std::collections::BTreeSet::new();
        for &i in ids {
            if done.contains(&i) || seg(i).0.dist(seg(i).1) < 1e-9 {
                continue;
            }
            // Back to one end of the run (or round a loop), then forward along it.
            let (mut cur, mut at) = (i, seg(i).0);
            let mut steps = 0;
            while let Some(prev) = joint(cur, at) {
                let (a, b) = seg(prev);
                at = if key(a) == key(at) { b } else { a };
                cur = prev;
                steps += 1;
                if cur == i || steps > ids.len() {
                    break;
                }
            }
            let start = cur;
            let (a, b) = seg(start);
            let mut from = if key(a) == key(at) { a } else { b };
            let mut pts = vec![from];
            let mut items = Vec::new();
            let mut cur = start;
            loop {
                let (a, b) = seg(cur);
                let to = if key(a) == key(from) { b } else { a };
                pts.push(to);
                items.push(cur);
                done.insert(cur);
                match joint(cur, to) {
                    Some(next) if !done.contains(&next) => {
                        cur = next;
                        from = to;
                    }
                    _ => break,
                }
            }
            if items.len() < 2 {
                continue;
            }
            let id = self.chains.len() as u32;
            let r = items.iter().map(|&i| w.item(i).r).fold(0.0, f64::max);
            for &it in &items {
                self.chain_of[it as usize] = id;
            }
            self.chains.push(Chain { pts, items, r, layer: layer(start), net: w.item(start).net });
        }
    }

    /// The chains of copper laid for a connection since: its runs of pieces on each layer.
    pub fn add_laid(&mut self, w: &World, ids: &[u32]) {
        self.grow_to(w);
        let tracks: Vec<u32> = ids.iter().copied().filter(|&i| matches!(w.item(i).kind, Kind::Track { .. })).collect();
        self.chain_up(w, &tracks);
    }

    /// Clusters of the fixed copper: per layer, items whose copper is nearer than `gap`.
    fn cluster_up(&mut self, w: &World) {
        let n = w.items().len();
        let mut near = Vec::new();
        for l in 0..self.nl {
            let mut uf: Vec<u32> = (0..n as u32).collect();
            fn find(uf: &mut [u32], mut i: u32) -> u32 {
                while uf[i as usize] != i {
                    uf[i as usize] = uf[uf[i as usize] as usize];
                    i = uf[i as usize];
                }
                i
            }
            let member = |i: u32| {
                let it = w.item(i);
                it.alive && it.fixed && it.layers & (1 << l) != 0 && matches!(it.kind, Kind::Pad { .. } | Kind::Track { .. } | Kind::Via { .. })
            };
            let mut any = vec![false; n];
            for i in (0..n as u32).filter(|&i| member(i)) {
                let it = w.item(i);
                let bb = it.bb.grow(self.gap);
                let c = bb.center();
                w.near_items(c, c, bb.w().max(bb.h()) / 2.0, 1 << l, &mut near);
                for &j in near.iter().filter(|&&j| j > i && member(j)) {
                    let jt = w.item(j);
                    if it.bb.gap(&jt.bb) > self.gap {
                        continue;
                    }
                    if core_gap(&it.core, &jt.core) - it.r - jt.r < self.gap {
                        let (ri, rj) = (find(&mut uf, i), find(&mut uf, j));
                        if ri != rj {
                            uf[ri.max(rj) as usize] = ri.min(rj);
                        }
                        any[i as usize] = true;
                        any[j as usize] = true;
                    }
                }
            }
            let mut index: std::collections::BTreeMap<u32, u32> = std::collections::BTreeMap::new();
            for i in (0..n as u32).filter(|&i| any[i as usize]) {
                let root = find(&mut uf, i);
                let c = *index.entry(root).or_insert_with(|| {
                    self.clusters.push(Cluster { items: Vec::new(), layer: l, bb: Aabb::empty() });
                    self.clusters.len() as u32 - 1
                });
                let cl = &mut self.clusters[c as usize];
                cl.items.push(i);
                cl.bb.add(w.item(i).bb.lo);
                cl.bb.add(w.item(i).bb.hi);
                self.cluster_of[i as usize * self.nl + l] = c;
            }
        }
    }

    /// The chain an item is in, if any.
    pub fn chain_of(&self, item: u32) -> Option<u32> {
        self.chain_of.get(item as usize).copied().filter(|&c| c != NONE)
    }

    /// The cluster an item is in on a layer, if any.
    pub fn cluster_of(&self, item: u32, layer: usize) -> Option<u32> {
        self.cluster_of.get(item as usize * self.nl + layer).copied().filter(|&c| c != NONE)
    }

    /// The radius R of an item's hull for a track of `net` with half width `h`: None when the item
    /// is no obstacle to it.
    pub fn radius(w: &World, item: u32, net: usize, h: f64) -> Option<f64> {
        let x = w.item(item);
        let (need, _) = w.track_need(net, x)?;
        Some(x.r + h + need + HUG)
    }

    /// The corners of one item's hull for a track of `net`.
    pub fn item_hull(w: &World, item: u32, net: usize, h: f64) -> Option<Vec<Pt>> {
        Some(core_hull(&w.item(item).core, Hulls::radius(w, item, net, h)?))
    }

    /// The corners of a chain's hull for a track of `net`.
    pub fn chain_hull_for(&mut self, w: &World, chain: u32, net: usize, h: f64) -> Option<&[Pt]> {
        let key = (0u8, chain, net);
        if !self.cache.contains_key(&key) {
            let c = &self.chains[chain as usize];
            let r = c.r + h + w.track_need(net, w.item(c.items[0]))?.0 + HUG;
            let pts = chain_hull(&c.pts, false, r);
            self.cache.insert(key, pts);
        }
        self.cache.get(&key).map(|v| v.as_slice())
    }

    /// The corners of a cluster's hull for a track of `net`: the corners of its members' hulls
    /// that are legal against all of them, the net's own members left out.
    pub fn cluster_hull_for(&mut self, w: &World, cluster: u32, net: usize, h: f64) -> &[Pt] {
        let key = (1u8, cluster, net);
        if !self.cache.contains_key(&key) {
            let c = &self.clusters[cluster as usize];
            let members: Vec<(u32, f64)> = c.items.iter().filter(|&&i| !(w.item(i).net == net && net != NO_NET)).filter_map(|&i| Some((i, Hulls::radius(w, i, net, h)?))).collect();
            let mut pts = Vec::new();
            for &(i, r) in &members {
                for v in core_hull(&w.item(i).core, r) {
                    if members.iter().all(|&(j, rj)| j == i || w.item(j).core.dist_pt(v) >= rj - HUG) {
                        pts.push(v);
                    }
                }
            }
            self.cache.insert(key, pts);
        }
        &self.cache[&key]
    }

    /// Forget the hulls of laid copper (after copper was laid or taken up, chains change).
    pub fn forget_chains(&mut self) {
        self.cache.retain(|k, _| k.0 != 0);
    }

    /// Where a track of `net` (half width `h`, on `layer`) at `u` may turn round blocker `x` on
    /// its way to `goal`: up to two points. The blocker's cluster is gone round whole when neither
    /// end of the way is in it and it does not stand all round `u`; its chain likewise; else the
    /// item itself, or, from inside its hull, the ends of the edge `u` lies behind.
    #[allow(clippy::too_many_arguments)]
    pub fn turns(&mut self, w: &World, x: u32, layer: usize, net: usize, h: f64, u: Pt, goal: Pt) -> Vec<Pt> {
        if x == NONE {
            return Vec::new();
        }
        if let Some(c) = self.cluster_of(x, layer) {
            let bb = self.clusters[c as usize].bb.grow(self.gap);
            if !bb.contains(u) && !bb.contains(goal) {
                let pts = self.cluster_hull_for(w, c, net, h);
                if let Some((a, b)) = tangents(u, pts) {
                    return vec![a, b];
                }
            }
        }
        if let Some(c) = self.chain_of(x) {
            if let Some(pts) = self.chain_hull_for(w, c, net, h) {
                if let Some((a, b)) = tangents(u, pts) {
                    return vec![a, b];
                }
            }
        }
        match Hulls::item_hull(w, x, net, h) {
            Some(pts) => turning_points(u, &pts).map(|(a, b)| vec![a, b]).unwrap_or_default(),
            None => Vec::new(),
        }
    }
}
