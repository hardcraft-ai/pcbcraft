// SPDX-License-Identifier: Apache-2.0
//! Tracks pulled tight where they lie. A router leaves copper that is whole and legal and still
//! not as a hand would have laid it: a run that goes out of its way and comes back, a corner
//! sharper than a right angle, a track that comes into a pad at a slant or beside its middle,
//! a piece laid twice. Here the copper of a net is taken stretch by stretch, between the points
//! that hold it (a pad, a via, a branch), and made shorter and straighter as far as it keeps its
//! clearance. Nothing is routed: a stretch stays between the same two points, on its layer, at
//! its width, and passes nothing it did not pass.
//!
//! - a piece that lies on another of its net is taken away, and so is a stretch that runs along
//!   other copper of its net and joins nothing more, or leads out of a pad and back into it;
//! - a detour is cut short: from a corner of the stretch straight on, or 45 degrees aside, to
//!   where that line meets the stretch again;
//! - a corner of 90 degrees or sharper is eased into corners of 135;
//! - a track that leaves a pad longer than it is wide at a slant, from its side or beside its
//!   middle is laid again from the middle along the pad's length, out of the part. The two pads
//!   of a small part then have their copper the same way, which is what keeps the part from
//!   standing up on one end in the oven.
//!
//! A stretch that was widened (`widen`) and is laid again here is widened again where it then
//! lies, towards its class's width.

use crate::board::{AbsPad, Board, PadKind, Track};
use crate::entries;
use crate::geom::{dist_pt_seg, dist_seg_seg, Pt};
use std::collections::{HashMap, HashSet};

#[derive(Default, Debug, Clone, PartialEq)]
pub struct Report {
    /// Nets with copper that changed.
    pub nets: usize,
    /// Pieces that lay on another piece of their net or wholly on one of its pads, taken away.
    pub doubles: usize,
    /// Stretches that ran along other copper of their net and joined nothing more, taken away.
    pub twins: usize,
    /// Detours cut short.
    pub cuts: usize,
    /// Corners eased.
    pub corners: usize,
    /// Tracks laid again to leave their pad from its middle along its length.
    pub entries: usize,
    /// Pieces of the nets worked on that ended in nothing, taken up (a stub whose copy was what
    /// seemed to join it, say).
    pub dead: usize,
    /// Track length before and after, mm, of the nets asked.
    pub before_mm: f64,
    pub after_mm: f64,
}

/// A gain smaller than this is not worth a change, mm.
const GAIN: f64 = 0.05;
/// What an entry laid again may add to the stretch, mm.
const SLACK: f64 = 1.0;
/// How far past the end of its pad an entry stays straight at the least, mm.
const PAST: f64 = 0.2;

const OCT: [Pt; 8] = {
    const D: f64 = std::f64::consts::FRAC_1_SQRT_2;
    [Pt::new(1.0, 0.0), Pt::new(D, D), Pt::new(0.0, 1.0), Pt::new(-D, D), Pt::new(-1.0, 0.0), Pt::new(-D, -D), Pt::new(0.0, -1.0), Pt::new(D, -D)]
};

fn unit(d: Pt) -> Pt {
    d * (1.0 / d.len().max(1e-12))
}

fn snap(p: Pt) -> Pt {
    Pt::new((p.x * 1e4).round() / 1e4, (p.y * 1e4).round() / 1e4)
}

/// A point of a layer, to a tenth of a micrometre.
type Node = (i64, i64, usize);

fn key(p: Pt, layer: usize) -> Node {
    ((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64, layer)
}

/// A turn of 45 degrees at the most from `d` to `e`.
fn gentle(d: Pt, e: Pt) -> bool {
    unit(d).dot(unit(e)) >= std::f64::consts::FRAC_1_SQRT_2 - 2e-3
}

fn on_layer(a: &AbsPad, l: usize) -> bool {
    a.kind != PadKind::Smd || a.layers & (1 << l) != 0
}

/// A track from `a` to `c` keeps its distance to the copper of every other net on its layer, to
/// the board's edge and to the keep-outs. The distance is the clearance, and with `wish`, where
/// two classes wish to stand apart, that: a run moved keeps the wish, the way out of a pad that
/// stands among the pads of other classes cannot.
fn clear(b: &Board, pads: &[AbsPad], net: usize, layer: usize, a: Pt, c: Pt, w: f64, wish: bool) -> bool {
    let nl = b.layers.len();
    let reach = w / 2.0 + 3.0;
    let bx = (a.x.min(c.x) - reach, a.x.max(c.x) + reach, a.y.min(c.y) - reach, a.y.max(c.y) + reach);
    let near = |p: Pt| p.x >= bx.0 && p.x <= bx.1 && p.y >= bx.2 && p.y <= bx.3;
    let mut rooms: HashMap<usize, f64> = HashMap::new();
    let mut room = |o: usize| *rooms.entry(o).or_insert_with(|| b.pair_clearance(net, o).max(if wish { b.wish(net, o).unwrap_or(0.0) } else { 0.0 }));
    for p in pads.iter().filter(|p| p.net != net && on_layer(p, layer)) {
        let x = p.shape.aabb();
        if x.lo.x > bx.1 || x.hi.x < bx.0 || x.lo.y > bx.3 || x.hi.y < bx.2 {
            continue;
        }
        if p.shape.dist_seg(a, c) - w / 2.0 < room(p.net) - 1e-6 {
            return false;
        }
    }
    for t in b.tracks.iter().filter(|t| t.net != net && t.layer == layer) {
        if !(near(t.a) || near(t.b) || t.a.dist(t.b) > 2.0) {
            continue;
        }
        if dist_seg_seg(a, c, t.a, t.b) - (w + t.width) / 2.0 < room(t.net) - 1e-6 {
            return false;
        }
    }
    for v in b.vias.iter().filter(|v| v.net != net && near(v.pos) && v.layer_mask(nl) & (1 << layer) != 0) {
        if dist_pt_seg(v.pos, a, c) - (w + v.dia) / 2.0 < room(v.net).max(b.hole_room(v)) - 1e-6 {
            return false;
        }
    }
    b.edges.iter().all(|e| dist_seg_seg(a, c, e.0, e.1) - w / 2.0 >= b.rules.edge_clearance - 1e-6) && !entries::in_keepout(b, layer, (a, c), w)
}

/// What holds the end of a stretch.
#[derive(Clone, Debug, Default)]
struct Anchor {
    /// The pad of the net it ends in.
    pad: Option<usize>,
    via: bool,
    /// Where the other copper of the net leads from there.
    others: Vec<Pt>,
}

/// Copper of a net from one point that holds it to the next: pieces end to end.
struct Chain {
    tracks: Vec<usize>,
    pts: Vec<Pt>,
    /// The width of its narrowest piece, and whether others are wider (a run that was widened,
    /// with its necks).
    w: f64,
    uneven: bool,
    layer: usize,
    ends: [Anchor; 2],
}

/// The pieces of the net that lie on another piece of it, taken away. Returns how many.
fn doubles(b: &mut Board, net: usize) -> usize {
    let idx: Vec<usize> = (0..b.tracks.len()).filter(|&i| b.tracks[i].net == net).collect();
    let mut gone: Vec<usize> = Vec::new();
    for &i in &idx {
        let t = &b.tracks[i];
        if t.locked {
            continue;
        }
        let covered = idx.iter().any(|&j| {
            let o = &b.tracks[j];
            j != i
                && !gone.contains(&j)
                && o.layer == t.layer
                && o.width >= t.width - 1e-9
                && dist_pt_seg(t.a, o.a, o.b) < 1e-4
                && dist_pt_seg(t.b, o.a, o.b) < 1e-4
                // Of two that are the same the later one goes.
                && (j < i || o.a.dist(o.b) > t.a.dist(t.b) + 1e-4 || o.width > t.width + 1e-9)
        });
        if covered {
            gone.push(i);
        }
    }
    for &i in gone.iter().rev() {
        b.tracks.remove(i);
    }
    gone.len()
}

fn chains(b: &Board, pads: &[AbsPad], net: usize) -> Vec<Chain> {
    let nl = b.layers.len();
    let ts: Vec<usize> = (0..b.tracks.len()).filter(|&i| b.tracks[i].net == net && b.tracks[i].layer < nl).collect();
    if ts.len() < 2 {
        return Vec::new();
    }
    let own: Vec<usize> = (0..pads.len()).filter(|&i| pads[i].net == net).collect();
    let pad_at = |p: Pt, l: usize| own.iter().copied().find(|&i| on_layer(&pads[i], l) && pads[i].shape.sdf(p) <= 1e-6);
    let via_at = |p: Pt, l: usize| b.vias.iter().any(|v| v.net == net && v.layer_mask(nl) & (1 << l) != 0 && v.pos.dist(p) < 1e-3);
    // Something of the net touches the piece between its ends: it stays as it is.
    let touched = |i: usize| -> bool {
        let t = &b.tracks[i];
        let mid = |q: Pt| dist_pt_seg(q, t.a, t.b) < 0.02 && q.dist(t.a) > 1e-3 && q.dist(t.b) > 1e-3;
        ts.iter().any(|&j| j != i && b.tracks[j].layer == t.layer && (mid(b.tracks[j].a) || mid(b.tracks[j].b)))
            || b.vias.iter().any(|v| v.net == net && v.layer_mask(nl) & (1 << t.layer) != 0 && mid(v.pos))
            || own.iter().any(|&p| on_layer(&pads[p], t.layer) && pads[p].shape.sdf(t.a) > 1e-6 && pads[p].shape.sdf(t.b) > 1e-6 && pads[p].shape.dist_seg(t.a, t.b) <= 0.0)
    };
    let fixed: HashMap<usize, bool> = ts.iter().map(|&i| (i, b.tracks[i].locked || b.tracks[i].a.dist(b.tracks[i].b) < 1e-6 || touched(i))).collect();
    let mut ends: HashMap<Node, Vec<usize>> = HashMap::new();
    for &i in &ts {
        let t = &b.tracks[i];
        ends.entry(key(t.a, t.layer)).or_default().push(i);
        ends.entry(key(t.b, t.layer)).or_default().push(i);
    }
    // A point the stretch runs through: two pieces meet there and nothing else.
    let free = |p: Pt, l: usize| -> bool {
        let Some(v) = ends.get(&key(p, l)) else { return false };
        v.len() == 2 && v[0] != v[1] && !fixed[&v[0]] && !fixed[&v[1]] && !via_at(p, l) && pad_at(p, l).is_none()
    };
    let anchor = |p: Pt, l: usize, of: &[usize]| -> Anchor {
        let mut others: Vec<Pt> = Vec::new();
        for &j in ends.get(&key(p, l)).into_iter().flatten().filter(|j| !of.contains(j)) {
            let t = &b.tracks[j];
            others.push(if t.a.dist(p) < t.b.dist(p) { t.b - p } else { t.a - p });
        }
        for &j in ts.iter().filter(|j| !of.contains(j)) {
            let t = &b.tracks[j];
            if t.layer == l && dist_pt_seg(p, t.a, t.b) < 0.02 && p.dist(t.a) > 1e-3 && p.dist(t.b) > 1e-3 {
                others.push(t.a - p);
                others.push(t.b - p);
            }
        }
        Anchor { pad: pad_at(p, l), via: via_at(p, l), others }
    };
    let mut seen: HashSet<usize> = HashSet::new();
    let mut out = Vec::new();
    for &i in &ts {
        if fixed[&i] || seen.contains(&i) {
            continue;
        }
        let t = &b.tracks[i];
        let start = if !free(t.a, t.layer) {
            t.a
        } else if !free(t.b, t.layer) {
            t.b
        } else {
            continue;
        };
        let (mut tracks, mut pts) = (vec![i], vec![start]);
        let mut at = if start == t.a { t.b } else { t.a };
        seen.insert(i);
        loop {
            pts.push(at);
            if !free(at, t.layer) {
                break;
            }
            let last = *tracks.last().unwrap();
            let Some(&next) = ends[&key(at, t.layer)].iter().find(|&&j| j != last) else { break };
            if !seen.insert(next) {
                break;
            }
            tracks.push(next);
            let n = &b.tracks[next];
            at = if key(n.a, n.layer) == key(at, n.layer) { n.b } else { n.a };
        }
        let ends = [anchor(pts[0], t.layer, &tracks), anchor(*pts.last().unwrap(), t.layer, &tracks)];
        let w = tracks.iter().map(|&j| b.tracks[j].width).fold(f64::INFINITY, f64::min);
        let uneven = tracks.iter().any(|&j| b.tracks[j].width > w + 1e-6);
        out.push(Chain { tracks, pts, w, uneven, layer: t.layer, ends });
    }
    out
}

/// The stretch as it is worked on: its points, what holds its two ends, and how much of its
/// first and last piece stays as it is (an entry to a pad that is asked of: none of the first
/// piece is given up, and the last keeps its length to past the pad's end).
#[derive(Clone)]
struct Line {
    pts: Vec<Pt>,
    ends: [Anchor; 2],
    /// The end is an entry to a pad that is asked of.
    entry: [bool; 2],
    keep: [f64; 2],
}

impl Line {
    fn rev(&self) -> Line {
        Line { pts: self.pts.iter().rev().copied().collect(), ends: [self.ends[1].clone(), self.ends[0].clone()], entry: [self.entry[1], self.entry[0]], keep: [self.keep[1], self.keep[0]] }
    }

    fn len(&self) -> f64 {
        self.pts.windows(2).map(|w| w[0].dist(w[1])).sum()
    }

    /// Points that are one, and points on the straight line between their neighbours, taken out.
    fn tidy(&mut self) {
        let p = &mut self.pts;
        let mut i = 1;
        while i < p.len() {
            if p[i].dist(p[i - 1]) < 1e-6 && p.len() > 2 {
                p.remove(if i == p.len() - 1 { i - 1 } else { i });
                i = i.max(2) - 1;
                continue;
            }
            if i + 1 < p.len() && dist_pt_seg(p[i], p[i - 1], p[i + 1]).min(dist_pt_seg(p[i + 1], p[i - 1], p[i])).min(dist_pt_seg(p[i - 1], p[i], p[i + 1])) < 1e-5 {
                p.remove(i);
                i = i.max(2) - 1;
                continue;
            }
            i += 1;
        }
    }
}

/// How far a piece may be drawn out backwards to meet a line, mm.
const BACK: f64 = 3.0;

/// Where the ray from `o` along `d` meets the piece from `s` to `e`, or the piece drawn out
/// backwards past `s` by `BACK` at the most: how far along the ray, and how far along the piece
/// from 0 to 1 (less than 0 before `s`).
fn hit(o: Pt, d: Pt, s: Pt, e: Pt) -> Option<(f64, f64)> {
    let v = e - s;
    let den = d.cross(v);
    if den.abs() < 1e-9 {
        return None;
    }
    let t = (s - o).cross(v) / den;
    let f = (s - o).cross(d) / den;
    (t > 1e-6 && f >= -BACK / v.len().max(1e-9) && f <= 1.0 + 1e-9).then_some((t, if f.abs() < 1e-9 { 0.0 } else { f.min(1.0) }))
}

/// May a piece leave what holds the end along `d`? A pad or a via takes it from any side; where
/// other copper of the net leaves, the piece makes no sharp corner with it.
fn leaves(a: &Anchor, d: Pt) -> bool {
    a.pad.is_some() || a.via || a.others.iter().all(|o| unit(*o).dot(unit(d)) <= 0.01)
}

/// How the line from a corner `i` along `d` may join the stretch at piece `j`: the point, and the
/// points of the stretch after it. None when the corner there would be sharper than 135 degrees
/// or the end of the stretch would not take it.
fn join(l: &Line, d: Pt, j: usize, x: Pt, f: f64) -> Option<Vec<Pt>> {
    let p = &l.pts;
    let n = p.len() - 1;
    if f < 0.0 {
        // The piece drawn out backwards to the point: the line turns into it there.
        return gentle(d, p[j + 1] - p[j]).then(|| std::iter::once(x).chain(p[j..].iter().copied()).collect());
    }
    if f < 1.0 - 1e-6 {
        if !gentle(d, p[j + 1] - p[j]) {
            return None;
        }
        // The last piece of an entry keeps its length to past the pad.
        if j == n - 1 && x.dist(p[n]) < l.keep[1] {
            return None;
        }
        let mut rest = vec![x];
        rest.extend_from_slice(&p[j + 1..]);
        return Some(rest);
    }
    if j + 1 == n {
        return (!l.entry[1] && leaves(&l.ends[1], d * -1.0)).then(|| vec![p[n]]);
    }
    gentle(d, p[j + 2] - p[j + 1]).then(|| p[j + 1..].to_vec())
}

/// One detour cut short: the cut that saves the most and keeps clear. A cut is one straight
/// piece from a point of the stretch (a corner, or a point along a piece) to where its line meets
/// the stretch again further on, with a turn of 45 degrees at the most at both its ends. The
/// corner of 90 degrees between two pieces is cut so as well.
fn cut(l: &Line, ck: &dyn Fn(Pt, Pt) -> bool) -> Option<Vec<Pt>> {
    let p = &l.pts;
    let n = p.len() - 1;
    // What a cut saves, the stretch with it, where in it the cut starts and how many of its
    // pieces are new copper.
    let mut found: Vec<(f64, Vec<Pt>, usize, usize)> = Vec::new();
    let mut from = |head: &[Pt], q: Pt, d: Pt, first: usize, mut along: f64| {
        for j in first..n.min(first + 14) {
            if let Some((t, f)) = hit(q, d, p[j], p[j + 1]) {
                let x = snap(q + d * t);
                let gain = if f < 0.0 { along - p[j].dist(x) - t } else { along + p[j].dist(x) - t };
                if gain >= GAIN {
                    if let Some(rest) = join(l, d, j, x, f) {
                        let mut pts = head.to_vec();
                        pts.push(q);
                        pts.extend(rest);
                        found.push((gain, pts, head.len(), if f < 0.0 { 2 } else { 1 }));
                    }
                }
            }
            along += p[j].dist(p[j + 1]);
        }
    };
    // From the end that holds the stretch, where that is not an entry to a pad.
    if !l.entry[0] && n > 1 {
        for d in OCT.iter().copied().filter(|d| leaves(&l.ends[0], *d)) {
            from(&[], p[0], d, 1, p[0].dist(p[1]));
        }
    }
    for i in 0..n {
        let len = p[i].dist(p[i + 1]);
        let u = unit(p[i + 1] - p[i]);
        let lo = if i == 0 && l.entry[0] { l.keep[0] } else { 0.0 };
        if len < 1e-6 || lo > len {
            continue;
        }
        let mut dirs: Vec<Pt> = OCT.iter().copied().filter(|d| gentle(u, *d)).collect();
        if !OCT.iter().any(|d| d.dist(u) < 1e-3) {
            dirs.push(u);
        }
        for d in dirs {
            // Straight on: from the piece's end only. Aside: from points along it as well.
            let steps: Vec<f64> = if d.cross(u).abs() < 1e-6 { vec![len] } else { (1..=8).map(|k| lo + (len - lo) * k as f64 / 8.0).collect() };
            for s in steps {
                if s < 1e-6 {
                    continue;
                }
                from(&p[..=i], snap(p[i] + u * s), d, i + 1, len - s);
            }
        }
    }
    found.sort_by(|a, c| c.0.total_cmp(&a.0));
    found.into_iter().find(|(_, pts, k, fresh)| (0..*fresh).all(|m| ck(pts[*k + m], pts[*k + m + 1]))).map(|f| f.1)
}

/// One corner of 90 degrees or sharper eased, where the stretch runs through it.
fn ease(l: &Line, ck: &dyn Fn(Pt, Pt) -> bool) -> Option<Vec<Pt>> {
    let p = &l.pts;
    let n = p.len() - 1;
    for i in 1..n {
        let (u, v) = (unit(p[i - 1] - p[i]), unit(p[i + 1] - p[i]));
        let cs = u.dot(v);
        if cs < -0.01 {
            continue;
        }
        // How much of each leg may be given up: half of a leg between two corners, and of a leg
        // to the end of the stretch what an entry does not keep.
        let lim = |k: usize, len: f64| -> f64 {
            if k == 0 && l.entry[0] {
                (len - l.keep[0]).max(0.0)
            } else if k == n && l.entry[1] {
                (len - l.keep[1]).max(0.0)
            } else {
                len * 0.5
            }
        };
        let most = lim(i - 1, p[i].dist(p[i - 1])).min(lim(i + 1, p[i].dist(p[i + 1]))).min(2.0);
        for share in [1.0, 0.7, 0.5, 0.35, 0.25] {
            let d = most * share;
            if d < 0.1 {
                break;
            }
            let (q, r) = (snap(p[i] + u * d), snap(p[i] + v * d));
            let mut mid = vec![q];
            if (cs - std::f64::consts::FRAC_1_SQRT_2).abs() < 0.02 {
                // 45 degrees: round it in two pieces, each a turn of 45.
                let t1 = u * -1.0;
                let s = if t1.cross(v) >= 0.0 { 1.0 } else { -1.0 };
                let h = std::f64::consts::FRAC_1_SQRT_2;
                let m1 = Pt::new(h * (t1.x - s * t1.y), h * (s * t1.x + t1.y));
                let m2 = Pt::new(-s * t1.y, s * t1.x);
                let rhs = (v - u) * d;
                let den = m1.cross(m2);
                if den.abs() < 1e-9 {
                    continue;
                }
                let (a, c) = (rhs.cross(m2) / den, m1.cross(rhs) / den);
                if a < 0.03 || c < 0.03 {
                    continue;
                }
                mid.push(snap(q + m1 * a));
            }
            mid.push(r);
            if mid.windows(2).all(|w| ck(w[0], w[1])) {
                let mut pts = p[..i].to_vec();
                pts.extend(mid);
                pts.extend_from_slice(&p[i + 1..]);
                return Some(pts);
            }
        }
    }
    None
}

/// The first piece laid again from the middle of its pad along the pad's length, out of the part,
/// and joined to the stretch where a line from its end meets it. None when the pad is not asked
/// of, the entry is as it should be, or there is no room.
fn enter(b: &Board, pads: &[AbsPad], l: &Line, w: f64, layer: usize, net: usize, ck: &dyn Fn(Pt, Pt) -> bool) -> Option<Vec<Pt>> {
    let ap = &pads[l.ends[0].pad?];
    if !l.entry[0] {
        return None;
    }
    let p = &l.pts;
    let n = p.len() - 1;
    entries::kind_of(ap, &Track { a: p[0], b: p[1], width: w, layer, net, locked: false })?;
    let c = ap.shape.c;
    let ax = entries::axis(ap);
    let (long, short) = (ap.shape.hx.max(ap.shape.hy), ap.shape.hx.min(ap.shape.hy));
    let mut ways: Vec<(Pt, f64)> = vec![(ax, long), (ax * -1.0, long)];
    if entries::square(ap) {
        let v = Pt::new(-ax.y, ax.x);
        ways.extend([(v, short), (v * -1.0, short)]);
    }
    // Out of the part first, then towards where the track goes.
    let out = c - b.parts[ap.part].abs_body().center();
    let goes = p[n.min(2)] - c;
    ways.sort_by(|x, y| (out.dot(y.0) * 4.0 + unit(goes).dot(y.0)).total_cmp(&(out.dot(x.0) * 4.0 + unit(goes).dot(x.0))));
    let was = l.len();
    let mut best: Option<(f64, Vec<Pt>)> = None;
    for (rank, (dd, half)) in ways.into_iter().enumerate() {
        for stub in [0.4, 0.3, 0.5, 0.2] {
            let s = snap(c + dd * (half + stub));
            if !ck(c, s) {
                continue;
            }
            let h = std::f64::consts::FRAC_1_SQRT_2;
            for d in [dd, Pt::new(h * (dd.x - dd.y), h * (dd.x + dd.y)), Pt::new(h * (dd.x + dd.y), h * (dd.y - dd.x))] {
                for j in 0..n {
                    let Some((t, f)) = hit(s, d, p[j], p[j + 1]) else { continue };
                    let x = snap(s + d * t);
                    let Some(rest) = join(l, d, j, x, f) else { continue };
                    let mut pts = vec![c, s];
                    pts.extend(rest);
                    let cost = pts.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>() - was + rank as f64 * 0.5;
                    if cost <= SLACK && best.as_ref().is_none_or(|x| cost < x.0 - 1e-9) && ck(s, x) && (f >= 0.0 || ck(x, p[j])) {
                        best = Some((cost, pts));
                    }
                }
            }
        }
        // A way out of the part that works is taken before one into it is looked at.
        if best.is_some() {
            break;
        }
    }
    best.map(|x| x.1)
}

/// How far from `from` towards `to` the pad's copper reaches.
fn inside(ap: &AbsPad, from: Pt, to: Pt) -> f64 {
    let len = from.dist(to);
    let steps = (len / 0.02).ceil().max(1.0) as usize;
    (0..=steps).rev().map(|k| len * k as f64 / steps as f64).find(|&t| ap.shape.sdf(from + unit(to - from) * t) <= 0.0).unwrap_or(0.0)
}

struct Gain {
    pts: Vec<Pt>,
    cuts: usize,
    corners: usize,
    entries: usize,
    /// Pads whose entry was laid again: what else of the net lies wholly on them goes.
    pads: Vec<usize>,
}

fn improve(b: &Board, pads: &[AbsPad], net: usize, c: &Chain) -> Option<Gain> {
    let n = c.pts.len() - 1;
    let ck = |a: Pt, e: Pt| clear(b, pads, net, c.layer, a, e, c.w, true);
    // The way out of a pad keeps the wish as well, unless the way it had did not: among the pads
    // of other classes nothing can.
    let by_pad = |k: usize| {
        let near = if k == 0 { !ck(c.pts[0], c.pts[1]) } else { !ck(c.pts[n], c.pts[n - 1]) };
        move |a: Pt, e: Pt| clear(b, pads, net, c.layer, a, e, c.w, !near)
    };
    let asked = |k: usize| c.ends[k].pad.is_some_and(|i| entries::asked(b, &pads[i], c.w));
    let keep = |k: usize, from: Pt, to: Pt| if asked(k) { inside(&pads[c.ends[k].pad.unwrap()], from, to) + PAST } else { 0.0 };
    let mut l = Line { pts: c.pts.clone(), ends: c.ends.clone(), entry: [asked(0), asked(1)], keep: [keep(0, c.pts[0], c.pts[1]), keep(1, c.pts[n], c.pts[n - 1])] };
    let mut g = Gain { pts: Vec::new(), cuts: 0, corners: 0, entries: 0, pads: Vec::new() };
    let rekeep = |l: &mut Line| {
        let n = l.pts.len() - 1;
        for k in 0..2 {
            if l.entry[k] {
                let (from, to) = if k == 0 { (l.pts[0], l.pts[1]) } else { (l.pts[n], l.pts[n - 1]) };
                l.keep[k] = inside(&pads[l.ends[k].pad.unwrap()], from, to) + PAST;
            }
        }
    };
    for _ in 0..80 {
        if l.pts.len() < 2 {
            break;
        }
        // The entries first: what is cut after them leaves them as they are.
        if let Some(pts) = enter(b, pads, &l, c.w, c.layer, net, &by_pad(0)) {
            l.pts = pts;
            g.entries += 1;
            g.pads.push(l.ends[0].pad.unwrap());
        } else if let Some(pts) = enter(b, pads, &l.rev(), c.w, c.layer, net, &by_pad(1)) {
            l.pts = pts.into_iter().rev().collect();
            g.entries += 1;
            g.pads.push(l.ends[1].pad.unwrap());
        } else if l.pts.len() > 2 {
            if let Some(pts) = cut(&l, &ck) {
                l.pts = pts;
                g.cuts += 1;
            } else if let Some(pts) = cut(&l.rev(), &ck) {
                l.pts = pts.into_iter().rev().collect();
                g.cuts += 1;
            } else if let Some(pts) = ease(&l, &ck) {
                l.pts = pts;
                g.corners += 1;
            } else {
                break;
            }
        } else {
            break;
        }
        l.tidy();
        rekeep(&mut l);
    }
    l.tidy();
    // The same line as it was, whatever pieces it was in: nothing to lay again.
    let mut was = Line { pts: c.pts.clone(), ..l.clone() };
    was.tidy();
    let same = l.pts.len() == was.pts.len() && l.pts.iter().zip(&was.pts).all(|(a, e)| a.dist(*e) < 1e-6);
    (!same).then(|| {
        g.pts = l.pts;
        g
    })
}

/// A dead end cut back to where something of the net holds the track, or taken away when
/// nothing does. `was` are the dead ends the board had before: they stay.
fn trim(b: &mut Board, pads: &[AbsPad], net: usize, was: &HashSet<Node>) {
    let nl = b.layers.len();
    for _ in 0..8 {
        let Some((i, e)) = crate::drc::dangling(b).into_iter().find(|&(i, e)| b.tracks[i].net == net && !b.tracks[i].locked && !was.contains(&key(e, b.tracks[i].layer))) else { return };
        let t = b.tracks[i].clone();
        let o = if t.a.dist(e) < t.b.dist(e) { t.b } else { t.a };
        let len = o.dist(e);
        let along = |q: Pt| (q - o).dot(unit(e - o)).clamp(0.0, len);
        let on = |q: Pt| dist_pt_seg(q, o, e) < 0.02;
        let mut held: f64 = 0.0;
        for (j, x) in b.tracks.iter().enumerate() {
            if j != i && x.net == net && x.layer == t.layer {
                for q in [x.a, x.b] {
                    if on(q) && q.dist(e) > 1e-3 {
                        held = held.max(along(q));
                    }
                }
            }
        }
        for v in b.vias.iter().filter(|v| v.net == net && v.layer_mask(nl) & (1 << t.layer) != 0 && on(v.pos)) {
            held = held.max(along(v.pos));
        }
        for ap in pads.iter().filter(|ap| ap.net == net && on_layer(ap, t.layer) && ap.shape.dist_seg(o, e) <= 0.0) {
            held = held.max(along(ap.shape.c));
        }
        if held < 1e-3 {
            b.tracks.remove(i);
        } else {
            let end = snap(o + unit(e - o) * held);
            let x = &mut b.tracks[i];
            if x.a.dist(e) < x.b.dist(e) {
                x.a = end;
            } else {
                x.b = end;
            }
        }
    }
}

/// Pieces of the net that lie wholly on one of its pads: the pad's copper joins whatever they
/// join, so they are taken away (a jog from the pad's middle to where the track leaves it, two
/// pieces out of the middle of a pad a track passes through). Kept where the board's own check
/// says the net would come apart or an end would be left loose. Returns how many.
fn crumbs(b: &mut Board, pads: &[AbsPad], net: usize) -> usize {
    let on_pad = |t: &Track| pads.iter().any(|ap| ap.net == net && on_layer(ap, t.layer) && ap.shape.sdf(t.a) <= 1e-6 && ap.shape.sdf(t.b) <= 1e-6);
    let cands: Vec<usize> = b.tracks.iter().enumerate().filter(|(_, t)| t.net == net && !t.locked && on_pad(t)).map(|(i, _)| i).collect();
    if cands.is_empty() {
        return 0;
    }
    let r = crate::drc::check(b);
    let (open, dead): (usize, HashSet<Node>) = (r.missing_links(), crate::drc::dangling(b).into_iter().map(|(i, e)| key(e, b.tracks[i].layer)).collect());
    let ok = |nb: &Board| crate::drc::check(nb).missing_links() <= open && crate::drc::dangling(nb).iter().all(|&(i, e)| dead.contains(&key(e, nb.tracks[i].layer)));
    // All at once when that holds, else one at a time.
    let mut nb = b.clone();
    for &i in cands.iter().rev() {
        nb.tracks.remove(i);
    }
    if ok(&nb) {
        *b = nb;
        return cands.len();
    }
    let mut taken = 0;
    for &i in cands.iter().rev() {
        let mut nb = b.clone();
        nb.tracks.remove(i);
        if ok(&nb) {
            *b = nb;
            taken += 1;
        }
    }
    taken
}

/// Stretches of the net that run along other copper of it, on it for most of their length, and
/// join nothing that is not joined without them: taken away, the narrower first. The board's own
/// check says whether the net is still whole.
fn twins(b: &mut Board, pads: &[AbsPad], net: usize) -> usize {
    let mut taken = 0;
    let mut base: Option<(usize, HashSet<Node>)> = None;
    'again: loop {
        let mut cands: Vec<(f64, f64, Vec<usize>)> = Vec::new();
        for c in chains(b, pads, net) {
            let len: f64 = c.pts.windows(2).map(|w| w[0].dist(w[1])).sum();
            // Out of a pad and back into it: a loop that joins the pad to itself.
            if c.tracks.len() > 1 && c.ends[0].pad.is_some() && c.ends[0].pad == c.ends[1].pad {
                cands.push((0.0, -len, c.tracks.clone()));
                continue;
            }
            if len < 1.0 {
                continue;
            }
            // Its middle line inside the copper of another piece, away from its two ends.
            let (mut n, mut on, mut at) = (0, 0, 0.0);
            for w in c.pts.windows(2) {
                let l = w[0].dist(w[1]);
                let steps = (l / 0.1).ceil().max(1.0) as usize;
                for k in 0..steps {
                    let s = at + l * (k as f64 + 0.5) / steps as f64;
                    if s < 0.25 || s > len - 0.25 {
                        continue;
                    }
                    let q = w[0] + (w[1] - w[0]) * ((k as f64 + 0.5) / steps as f64);
                    n += 1;
                    on += b.tracks.iter().enumerate().any(|(j, o)| o.net == net && o.layer == c.layer && !c.tracks.contains(&j) && dist_pt_seg(q, o.a, o.b) < o.width / 2.0) as usize;
                }
                at += l;
            }
            if n > 0 && on * 10 >= n * 7 {
                cands.push((c.w, -len, c.tracks.clone()));
            }
        }
        if cands.is_empty() {
            return taken;
        }
        cands.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.total_cmp(&y.1)));
        let (open, dead) = base.get_or_insert_with(|| {
            let r = crate::drc::check(b);
            (r.missing_links(), crate::drc::dangling(b).into_iter().map(|(i, e)| key(e, b.tracks[i].layer)).collect())
        });
        for (_, _, tracks) in cands {
            let mut nb = b.clone();
            let mut gone = tracks.clone();
            gone.sort_unstable();
            for &i in gone.iter().rev() {
                nb.tracks.remove(i);
            }
            trim(&mut nb, pads, net, dead);
            if crate::drc::check(&nb).missing_links() <= *open && crate::drc::dangling(&nb).iter().all(|&(i, e)| dead.contains(&key(e, nb.tracks[i].layer))) {
                *b = nb;
                taken += 1;
                continue 'again;
            }
        }
        return taken;
    }
}

/// Pull the copper of `nets` tight (every net when none is named): doubles taken away, detours
/// cut short, corners eased, entries laid along their pads. Locked copper stays, and so does
/// every piece that something of its net touches between its ends. The copper of other nets is
/// not moved.
pub fn tighten(b: &mut Board, nets: &[usize]) -> Report {
    let mut rep = Report::default();
    let pads = b.abs_pads();
    let all: Vec<usize> = if nets.is_empty() { (1..b.nets.len()).collect() } else { nets.to_vec() };
    let length = |b: &Board| b.tracks.iter().filter(|t| all.contains(&t.net)).map(|t| t.a.dist(t.b)).sum::<f64>();
    rep.before_mm = length(b);
    for &net in &all {
        let mut changed = false;
        let mut narrowed = false;
        let d = doubles(b, net) + crumbs(b, &pads, net);
        rep.doubles += d;
        changed |= d > 0;
        for round in 0..5 {
            // What lies along other copper goes first: the entries are then laid on what is left.
            if round < 2 {
                let t = twins(b, &pads, net);
                rep.twins += t;
                changed |= t > 0;
            }
            let mut gone: Vec<usize> = Vec::new();
            let mut laid: Vec<Track> = Vec::new();
            let mut on_pads: Vec<(usize, usize)> = Vec::new();
            for c in chains(b, &pads, net) {
                // One piece between two points that hold it: only its entry to a pad can change.
                if c.tracks.len() < 2 && c.ends.iter().all(|e| e.pad.is_none()) {
                    continue;
                }
                let Some(g) = improve(b, &pads, net, &c) else { continue };
                rep.cuts += g.cuts;
                rep.corners += g.corners;
                rep.entries += g.entries;
                gone.extend(&c.tracks);
                narrowed |= c.uneven;
                laid.extend(g.pts.windows(2).filter(|w| w[0].dist(w[1]) > 1e-6).map(|w| Track { a: w[0], b: w[1], width: c.w, layer: c.layer, net, locked: false }));
                on_pads.extend(g.pads.iter().map(|&p| (p, c.layer)));
            }
            if gone.is_empty() {
                break;
            }
            // What else of the net lies wholly on a pad whose entry was laid again: the pieces
            // that led from the old entry to the pad's middle.
            for (i, t) in b.tracks.iter().enumerate() {
                if t.net == net && !t.locked && on_pads.iter().any(|&(p, l)| l == t.layer && pads[p].shape.sdf(t.a) <= 1e-6 && pads[p].shape.sdf(t.b) <= 1e-6) {
                    gone.push(i);
                }
            }
            gone.sort_unstable();
            gone.dedup();
            for &i in gone.iter().rev() {
                b.tracks.remove(i);
            }
            b.tracks.extend(laid);
            changed = true;
        }
        // A stretch that was widened is laid again at the width of its narrowest piece: widened
        // again where it now lies.
        if narrowed {
            crate::widen::widen(b, &[net], &crate::widen::Params::default());
        }
        rep.nets += changed as usize;
        // What ends in nothing now goes: a piece that was laid twice and lost its copy above
        // ends where it ended before, in nothing (GitHub #22).
        if changed {
            let dead = crate::drc::drop_dangling(b, &[net]);
            rep.dead += dead;
        }
    }
    rep.after_mm = length(b);
    rep
}
