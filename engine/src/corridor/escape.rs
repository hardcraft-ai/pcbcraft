// SPDX-License-Identifier: Apache-2.0

use super::*;

/// The nets, the gate, its width and way out, and the layer of a set of [`escapes`].
pub(super) type EscapeKey = (Vec<usize>, i64, i64, i64, i64, usize);

/// Ways out already found while one bundle is fitted: (net, gate, way out, layer) to where across
/// the gate the net came, so that a path tried many times over is not searched again. Made by the
/// call that fits a bundle and handed down to every try.
#[derive(Default)]
pub(super) struct Escapes(std::cell::RefCell<std::collections::HashMap<EscapeKey, Vec<Option<Way>>>>);

/// A way out of a pad to a gate: where across the gate it comes (to the left of the way out),
/// and the points it goes by, from the pad to the gate.
#[derive(Clone)]
pub(super) struct Way {
    pub(super) at: f64,
    pub(super) points: Vec<Pt>,
}

/// Of two ways out to one gate (`left`: to the left across it), whether `a` comes farther to
/// the left than `b`. Where they come to the same place they ran together the last part of the
/// way: the one that came into the other from its left stays to the left.
pub(super) fn lefter(a: &Way, b: &Way, left: Pt) -> Option<std::cmp::Ordering> {
    if (a.at - b.at).abs() > 0.06 {
        return Some(a.at.total_cmp(&b.at));
    }
    let near = |p: Pt, w: &[Pt]| w.iter().any(|q| q.dist(p) < 0.15);
    let off = |x: &[Pt], y: &[Pt]| x.iter().rposition(|p| !near(*p, y));
    let (Some(i), Some(j)) = (off(&a.points, &b.points), off(&b.points, &a.points)) else { return None };
    // Where they meet, and the way on from there.
    let m = a.points[(i + 1).min(a.points.len() - 1)];
    let ahead = a.points[a.points.len() - 1] - m;
    let side = if ahead.len() > 1e-9 { Pt::new(-ahead.y, ahead.x) * (1.0 / ahead.len()) } else { left };
    let (sa, sb) = ((a.points[i] - m).dot(side), (b.points[j] - m).dot(side));
    if (sa - sb).abs() < 1e-9 {
        return None;
    }
    // `side` turns with the way; across the gate, left is `left`.
    let same = side.dot(left) >= 0.0;
    Some(if same { sa.total_cmp(&sb) } else { sb.total_cmp(&sa) })
}

/// Where across the gate a track of `net`, `w` mm wide, comes by the shortest way from its pad
/// `from` on `layer`, past every other pad and other nets' copper at their clearances: the
/// distance to the left of the middle of the gate, a line `span` mm to either side of `gate`
/// across the way `out` (left as one looks along `out`). A search on a fine raster round the pad and the gate. None when there is no way.
#[allow(clippy::too_many_arguments)]
pub(super) fn escapes(memo: &Escapes, b: &Board, pads: &[crate::board::AbsPad], ends: &[(usize, &crate::board::AbsPad)], layer: usize, width_of: &dyn Fn(usize) -> f64, (gate, span): (Pt, f64), out: Pt) -> Vec<Option<Way>> {
    let nets: Vec<usize> = ends.iter().map(|e| e.0).collect();
    let key = (nets, (gate.x * 4.0).round() as i64, (gate.y * 4.0).round() as i64, (out.x * 100.0).round() as i64 * 1000 + (span * 10.0).round() as i64, (out.y * 100.0).round() as i64, layer);
    if let Some(known) = memo.0.borrow().get(&key).cloned() {
        return known;
    }
    // The pads nearest the gate find their way first; each way after them keeps clear of those
    // found before it. Ways laid so cannot cross, and where they come to the gate is the order.
    // The gate is taken wider than the bundle, so that every way finds room on it.
    let mut by_near: Vec<usize> = (0..ends.len()).collect();
    let near = |k: usize| -(ends[k].1.shape.c - gate).dot(out);
    by_near.sort_by(|&x, &y| near(x).total_cmp(&near(y)).then(x.cmp(&y)));
    let mut found: Vec<Option<Way>> = vec![None; ends.len()];
    let mut taken: Vec<(usize, f64, Vec<Pt>)> = Vec::new();
    for k in by_near {
        let (net, from) = ends[k];
        let w = width_of(net);
        found[k] = escape(b, pads, net, from, layer, w, (gate, span * 1.5 + 0.5), out, &taken);
        if let Some(way) = &found[k] {
            taken.push((net, w, way.points.clone()));
        }
    }
    memo.0.borrow_mut().insert(key, found.clone());
    found
}

/// Tracks that lead the lanes of `x` on from where they stop at one end of the path (`last`:
/// the end, else the start) to their pads near `at`, clear of the copper `laid` already: one
/// lane after another, each clear of those before it, so that none crosses another. Tried from
/// either side of the bundle and from the nearest and the farthest pad; a lane that finds no way
/// goes first in the next try. The shortest set that leads them all, or None.
#[allow(clippy::too_many_arguments)]
pub(super) fn lead(b: &Board, pads: &[crate::board::AbsPad], x: &Bundle, laid: &[Track], layer: usize, at: Pt, last: bool) -> Option<Vec<Track>> {
    let lanes: Vec<(usize, f64, Vec<Pt>)> = laid.iter().map(|t| (t.net, t.width, vec![t.a, t.b])).collect();
    let mut best: Option<(f64, Vec<Track>)> = None;
    let far = |n: usize| {
        let mine: Vec<&Track> = x.tracks.iter().filter(|t| t.net == n).collect();
        let from = if last { mine.last().map(|t| t.b) } else { mine.first().map(|t| t.a) };
        match (from, pad_near(pads, n, at)) {
            (Some(f), Some(p)) => f.dist(p.shape.c),
            _ => 0.0,
        }
    };
    let mut nearest = x.order.clone();
    nearest.sort_by(|&p, &q| far(p).total_cmp(&far(q)));
    let mut farthest = nearest.clone();
    farthest.reverse();
    let mut backward = x.order.clone();
    backward.reverse();
    // A lane that finds no way goes first in the next try, up to once for each lane.
    for first in [x.order.clone(), backward, nearest, farthest] {
        let mut seq = first;
        for _ in 0..=seq.len() {
            match lead_in(b, pads, x, layer, at, last, &seq, &lanes) {
                Ok((length, laid)) => {
                    if best.as_ref().is_none_or(|(l, _)| length < *l) {
                        best = Some((length, laid));
                    }
                    break;
                }
                Err(n) => {
                    seq.retain(|&m| m != n);
                    seq.insert(0, n);
                }
            }
        }
    }
    best.map(|(_, t)| t)
}

/// [`lead`] where not every lane finds a way: as many lanes as can be led one after another in
/// one of its orders, the others left to the router; the set that leads the most, the shortest
/// of those. None when it leads none.
#[allow(clippy::too_many_arguments)]
pub(super) fn lead_some(b: &Board, pads: &[crate::board::AbsPad], x: &Bundle, laid: &[Track], layer: usize, at: Pt, last: bool) -> Option<Vec<Track>> {
    let lanes: Vec<(usize, f64, Vec<Pt>)> = laid.iter().map(|t| (t.net, t.width, vec![t.a, t.b])).collect();
    let mut best: Option<(usize, f64, Vec<Track>)> = None;
    let mut backward = x.order.clone();
    backward.reverse();
    for seq in [x.order.clone(), backward] {
        let mut taken = lanes.clone();
        let (mut out, mut length, mut led) = (Vec::new(), 0.0, 0);
        for &n in &seq {
            if let Ok((l, t)) = lead_in(b, pads, x, layer, at, last, &[n], &taken) {
                if t.is_empty() {
                    continue;
                }
                led += 1;
                length += l;
                taken.extend(t.iter().map(|t| (t.net, t.width, vec![t.a, t.b])));
                out.extend(t);
            }
        }
        if led > 0 && best.as_ref().is_none_or(|(k, l, _)| led > *k || (led == *k && length < *l)) {
            best = Some((led, length, out));
        }
    }
    best.map(|(_, _, t)| t)
}

/// The lanes of [`lead`] led on in the order `seq`: their length and tracks, or the first net
/// that finds no way.
#[allow(clippy::too_many_arguments)]
pub(super) fn lead_in(b: &Board, pads: &[crate::board::AbsPad], x: &Bundle, layer: usize, at: Pt, last: bool, seq: &[usize], lanes: &[(usize, f64, Vec<Pt>)]) -> Result<(f64, Vec<Track>), usize> {
    let mut taken = lanes.to_vec();
    let (mut laid, mut length) = (Vec::new(), 0.0);
    for &n in seq {
        let mine: Vec<&Track> = x.tracks.iter().filter(|t| t.net == n).collect();
        let (Some(first), Some(end)) = (mine.first(), mine.last()) else { return Err(n) };
        let from = if last { end.b } else { first.a };
        // A pad on another layer is the router's to reach, by a via.
        let Some(pad) = pad_near(pads, n, at).filter(|ap| ap.layers & (1 << layer) != 0) else { return Err(n) };
        if pad.shape.sdf(from) <= 0.0 {
            continue;
        }
        let w = end.width;
        let mut bb = Aabb::empty();
        bb.add(from);
        bb.add(pad.shape.c);
        let bb = bb.grow(1.5);
        let deep = -(pad.shape.hx.min(pad.shape.hy) * 0.5).min(w / 2.0);
        let Some(mut pts) = search(b, pads, n, layer, w, bb, Some(from), &taken, &|p| p.dist(from) < 1e-3, &|p| pad.shape.sdf(p) <= deep, true) else { return Err(n) };
        pts[0] = from;
        length += pts.windows(2).map(|s| s[0].dist(s[1])).sum::<f64>();
        for s in pts.windows(2) {
            laid.push(Track { a: s[0], b: s[1], width: w, layer, net: n, locked: false });
        }
        taken.push((n, w, pts));
    }
    Ok((length, laid))
}

/// One way of [`escapes`], clear of the ways `taken` before it.
#[allow(clippy::too_many_arguments)]
pub(super) fn escape(b: &Board, pads: &[crate::board::AbsPad], net: usize, from: &crate::board::AbsPad, layer: usize, w: f64, (gate, span): (Pt, f64), out: Pt, taken: &[(usize, f64, Vec<Pt>)]) -> Option<Way> {
    let left = Pt::new(-out.y, out.x);
    let mut bb = Aabb::empty();
    bb.add(from.shape.c);
    bb.add(gate + left * span);
    bb.add(gate - left * span);
    let bb = bb.grow(1.5 + from.shape.hx.max(from.shape.hy));
    let points = search(b, pads, net, layer, w, bb, None, taken, &|p| from.shape.sdf(p) <= 0.0, &|p| (p - gate).dot(out) >= 0.0 && (p - gate).dot(left).abs() <= span, false)?;
    let end = *points.last()?;
    Some(Way { at: (end - gate).dot(left), points })
}

/// The shortest way for a track of `net`, `w` mm wide, on `layer` inside `bb`, from the cells
/// `start` says to the first cell `goal` says, past every pad of another net, other nets'
/// copper, the board's edge and the ways `taken` at their clearances, searched on a fine raster.
/// The raster is laid through `anchor` where one is given, else on the same lines for every
/// search. `straight`: the way drawn in pieces at 0, 45 or 90 degrees, each as long as it can
/// be; else every cell of it.
#[allow(clippy::too_many_arguments)]
pub(super) fn search(b: &Board, pads: &[crate::board::AbsPad], net: usize, layer: usize, w: f64, mut bb: Aabb, anchor: Option<Pt>, taken: &[(usize, f64, Vec<Pt>)], start: &dyn Fn(Pt) -> bool, goal: &dyn Fn(Pt) -> bool, straight: bool) -> Option<Vec<Pt>> {
    use crate::geom::{dist_pt_seg, dist_seg_seg};
    let size = (bb.hi.x - bb.lo.x).max(bb.hi.y - bb.lo.y);
    let g = (size / 400.0).max(0.025);
    let o = anchor.unwrap_or(Pt::new(0.0, 0.0));
    bb.lo = Pt::new(o.x + ((bb.lo.x - o.x) / g).floor() * g, o.y + ((bb.lo.y - o.y) / g).floor() * g);
    let (nx, ny) = (((bb.hi.x - bb.lo.x) / g).ceil() as usize + 1, ((bb.hi.y - bb.lo.y) / g).ceil() as usize + 1);
    let at = |i: usize| Pt::new(bb.lo.x + (i % nx) as f64 * g, bb.lo.y + (i / nx) as f64 * g);
    let mut blocked = vec![false; nx * ny];
    let half = w / 2.0;
    let mut stamp = |lo: Pt, hi: Pt, hit: &dyn Fn(Pt) -> bool| {
        if lo.x > bb.hi.x || lo.y > bb.hi.y || hi.x < bb.lo.x || hi.y < bb.lo.y {
            return;
        }
        let (x0, x1) = (((lo.x - bb.lo.x) / g).floor().max(0.0) as usize, (((hi.x - bb.lo.x) / g).ceil().max(0.0) as usize).min(nx - 1));
        let (y0, y1) = (((lo.y - bb.lo.y) / g).floor().max(0.0) as usize, (((hi.y - bb.lo.y) / g).ceil().max(0.0) as usize).min(ny - 1));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let i = y * nx + x;
                if !blocked[i] && hit(at(i)) {
                    blocked[i] = true;
                }
            }
        }
    };
    // Every other pad is a wall, the bundle's own too, and so are the ways found before.
    for (other, ow, points) in taken.iter().filter(|t| t.0 != net) {
        let need = half + ow / 2.0 + b.pair_clearance(net, *other);
        for s in points.windows(2) {
            let (lo, hi) = (Pt::new(s[0].x.min(s[1].x) - need, s[0].y.min(s[1].y) - need), Pt::new(s[0].x.max(s[1].x) + need, s[0].y.max(s[1].y) + need));
            stamp(lo, hi, &|p| dist_pt_seg(p, s[0], s[1]) < need);
        }
    }
    for ap in pads.iter().filter(|ap| ap.layers & (1 << layer) != 0 && ap.net != net) {
        let need = half + b.pair_clearance(net, ap.net);
        let a = ap.shape.aabb().grow(need);
        stamp(a.lo, a.hi, &|p| ap.shape.sdf(p) < need);
    }
    for t in b.tracks.iter().filter(|t| t.layer == layer && t.net != net) {
        let need = half + t.width / 2.0 + b.pair_clearance(net, t.net);
        let (lo, hi) = (Pt::new(t.a.x.min(t.b.x) - need, t.a.y.min(t.b.y) - need), Pt::new(t.a.x.max(t.b.x) + need, t.a.y.max(t.b.y) + need));
        stamp(lo, hi, &|p| dist_pt_seg(p, t.a, t.b) < need);
    }
    for v in b.vias.iter().filter(|v| v.net != net && v.layer_mask(b.layers.len()) & (1 << layer) != 0) {
        let need = half + v.dia / 2.0 + b.via_gap(net, v);
        stamp(v.pos - Pt::new(need, need), v.pos + Pt::new(need, need), &|p| p.dist(v.pos) < need);
    }
    for &(m, e) in &b.edges {
        let need = half + b.rules.edge_clearance;
        let (lo, hi) = (Pt::new(m.x.min(e.x) - need, m.y.min(e.y) - need), Pt::new(m.x.max(e.x) + need, m.y.max(e.y) + need));
        stamp(lo, hi, &|p| dist_seg_seg(p, p, m, e) < need);
    }
    // A state is a cell and the way it was entered (8 for a start). With `straight` every turn
    // costs as much as a few cells, 90 degrees twice 45, so that of ways as short the one with
    // the fewest corners wins.
    const STEPS: [(i64, i64); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];
    let turn = if straight { 3.0 * g } else { 0.0 };
    let states = nx * ny * 9;
    let mut dist = vec![f64::INFINITY; states];
    let mut prev = vec![usize::MAX; states];
    let mut heap = std::collections::BinaryHeap::new();
    for i in 0..nx * ny {
        if start(at(i)) {
            dist[i * 9 + 8] = 0.0;
            blocked[i] = false;
            heap.push(std::cmp::Reverse((0u64, i * 9 + 8)));
        }
    }
    let mut cells = None;
    while let Some(std::cmp::Reverse((d, st))) = heap.pop() {
        let d = d as f64 / 1e6;
        if d > dist[st] + 1e-12 {
            continue;
        }
        let (i, came) = (st / 9, st % 9);
        if goal(at(i)) {
            let mut way = vec![i];
            let mut k = st;
            while prev[k] != usize::MAX {
                k = prev[k];
                if way.last() != Some(&(k / 9)) {
                    way.push(k / 9);
                }
            }
            way.reverse();
            cells = Some(way);
            break;
        }
        let (x, y) = ((i % nx) as i64, (i / nx) as i64);
        for (dir, &(dx, dy)) in STEPS.iter().enumerate() {
            let (x2, y2) = (x + dx, y + dy);
            if x2 < 0 || y2 < 0 || x2 >= nx as i64 || y2 >= ny as i64 {
                continue;
            }
            let j = y2 as usize * nx + x2 as usize;
            if blocked[j] {
                continue;
            }
            let bend = if came == 8 { 0 } else { (dir as i64 - came as i64).rem_euclid(8).min((came as i64 - dir as i64).rem_euclid(8)) };
            if bend > 2 {
                continue;
            }
            let nd = d + if dx != 0 && dy != 0 { g * std::f64::consts::SQRT_2 } else { g } + turn * bend as f64;
            let sj = j * 9 + dir;
            if nd < dist[sj] - 1e-12 {
                dist[sj] = nd;
                prev[sj] = st;
                heap.push(std::cmp::Reverse(((nd * 1e6) as u64, sj)));
            }
        }
    }
    let cells = cells?;
    if !straight {
        return Some(cells.into_iter().map(at).collect());
    }
    // From each corner on, the farthest cell of the way reached by a free straight piece at
    // 0, 45 or 90 degrees.
    let line_free = |a: usize, c: usize| {
        let (ax, ay, cx, cy) = ((a % nx) as i64, (a / nx) as i64, (c % nx) as i64, (c / nx) as i64);
        let (dx, dy) = (cx - ax, cy - ay);
        if !(dx == 0 || dy == 0 || dx.abs() == dy.abs()) {
            return false;
        }
        let n = dx.abs().max(dy.abs());
        (1..n).all(|s| !blocked[((ay + dy.signum() * s) as usize) * nx + (ax + dx.signum() * s) as usize])
    };
    let mut corners = vec![cells[0]];
    let mut i = 0;
    while i < cells.len() - 1 {
        let j = (i + 1..cells.len()).rev().find(|&j| line_free(cells[i], cells[j])).unwrap_or(i + 1);
        corners.push(cells[j]);
        i = j;
    }
    Some(corners.into_iter().map(at).collect())
}
