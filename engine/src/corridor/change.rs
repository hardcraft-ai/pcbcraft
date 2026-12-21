// SPDX-License-Identifier: Apache-2.0

use super::*;

/// What a bundle says of itself.
/// A bundle that goes on on another layer at one place of its path (PCB-436): along the path
/// on the first layer up to there, each lane through a via of its own, then on along the path on
/// the second.
#[derive(Clone, Debug, Default)]
pub struct Change {
    /// The bundle before the change of layer, on the first layer.
    pub before: Bundle,
    /// And after it, on the second.
    pub after: Bundle,
    /// The pieces that lead each lane to its via and on from it, on both layers.
    pub tracks: Vec<Track>,
    /// A via for each net.
    pub vias: Vec<Via>,
    /// Along the path, mm.
    pub length: f64,
    /// Whether the lanes come out of the change in another order than they went in: the vias
    /// stand along the bundle then, else in a row across it.
    pub crossing: bool,
    /// Where on the path it is.
    pub at: Pt,
}

/// A change of layer laid out where the path runs along the first axis and across the second
/// (to the left): for each net its pieces on the first layer and on the second, its via, and how
/// long it all is.
pub(super) struct Plan {
    first: Vec<Vec<(f64, f64)>>,
    second: Vec<Vec<(f64, f64)>>,
    vias: Vec<(f64, f64)>,
    length: f64,
}

/// Where along the way each lane of a bundle begins to step over at 45 degrees from `from` to `to`
/// across it, the lanes given from the left of the bundle to its right and kept in that order,
/// `pitch` mm from middle to middle at least: a lane begins later than the one before it on the
/// side it steps to by as much as keeps their slants apart. Where lanes step towards each other,
/// those stepping to the left go first and the others after them.
pub(super) fn steps(from: &[f64], to: &[f64], pitch: f64) -> Vec<f64> {
    const STILL: f64 = 1e-6;
    let n = from.len();
    let d: Vec<f64> = (0..n).map(|k| to[k] - from[k]).collect();
    let mut s = vec![0.0; n];
    let mut prev: Option<usize> = None;
    for k in 0..n {
        if d[k] > STILL {
            if let Some(j) = prev {
                s[k] = s[j] + (std::f64::consts::SQRT_2 * pitch - (from[j] - from[k])).max(0.0);
            }
            prev = Some(k);
        }
    }
    let movers: Vec<usize> = (0..n).filter(|&k| d[k].abs() > STILL).collect();
    let meet = movers.windows(2).any(|w| d[w[0]] < 0.0 && d[w[1]] > 0.0);
    let base = if meet { (0..n).filter(|&k| d[k] > STILL).map(|k| s[k] + d[k]).fold(0.0, f64::max) } else { 0.0 };
    let mut prev: Option<usize> = None;
    for k in (0..n).rev() {
        if d[k] < -STILL {
            s[k] = match prev {
                Some(j) => s[j] + (std::f64::consts::SQRT_2 * pitch - (from[k] - from[j])).max(0.0),
                None => base,
            };
            prev = Some(k);
        }
    }
    s
}

/// The order the vias go in along a bundle whose lanes cross over: `far[k]` is where across the
/// far side the lane `k`-th from the left on the near side comes out. Each via farther along
/// takes on the near side the next lane outward from the first (the lanes to it go over or
/// under the vias before it), and on the far side the next lane inward from either edge, so that
/// nothing crosses on either layer. The lanes in that order, each with whether it leaves its via
/// to the left on the far side; None where the far order cannot be reached so.
pub(super) fn peel(far: &[usize]) -> Option<Vec<(usize, bool)>> {
    let n = far.len();
    fn grow(lo: usize, hi: usize, left: usize, far: &[usize], seq: &mut Vec<(usize, bool)>, dead: &mut std::collections::HashSet<(usize, usize, usize)>) -> bool {
        let n = far.len();
        let size = hi - lo + 1;
        if size == n {
            return true;
        }
        let right = size - left;
        for next in [lo.checked_sub(1), (hi + 1 < n).then_some(hi + 1)].into_iter().flatten() {
            for to_left in [true, false] {
                if (to_left && far[next] != left) || (!to_left && far[next] != n - 1 - right) {
                    continue;
                }
                let key = (lo.min(next), hi.max(next), left + to_left as usize);
                if dead.contains(&key) {
                    continue;
                }
                seq.push((next, to_left));
                if grow(key.0, key.1, key.2, far, seq, dead) {
                    return true;
                }
                seq.pop();
                dead.insert(key);
            }
        }
        false
    }
    let mut first: Vec<usize> = (0..n).collect();
    first.sort_by_key(|&x| (2 * x).abs_diff(n - 1));
    let mut dead = std::collections::HashSet::new();
    for k in first {
        for to_left in [true, false] {
            if (to_left && far[k] != 0) || (!to_left && far[k] != n - 1) {
                continue;
            }
            let mut seq = vec![(k, to_left)];
            if grow(k, k, to_left as usize, far, &mut seq, &mut dead) {
                return Some(seq);
            }
        }
    }
    None
}

/// The change laid out: `near[n]` and `far[n]` are where across the bundle net `n`'s lane comes
/// in at the start (along 0) and goes out at the end; `width[n]` its track.
pub(super) fn plan(near: &[f64], far: &[f64], width: &[f64], gap: f64, via: f64) -> Result<Plan, String> {
    let n = near.len();
    let sqrt2 = std::f64::consts::SQRT_2;
    let wmax = width.iter().copied().fold(0.0, f64::max);
    let pitch = wmax + gap;
    // From the middle of a via to the middle of a lane of another net that passes it.
    let r = via / 2.0 + wmax / 2.0 + gap;
    let mut a: Vec<usize> = (0..n).collect();
    a.sort_by(|&x, &y| near[y].total_cmp(&near[x]));
    let mut z: Vec<usize> = (0..n).collect();
    z.sort_by(|&x, &y| far[y].total_cmp(&far[x]));
    let from_a: Vec<f64> = a.iter().map(|&k| near[k]).collect();
    let from_z: Vec<f64> = z.iter().map(|&k| far[k]).collect();
    let mut out = Plan { first: vec![Vec::new(); n], second: vec![Vec::new(); n], vias: vec![(0.0, 0.0); n], length: 0.0 };
    if a == z {
        // In the same order on both sides: a row of vias across the bundle, the lanes spread to
        // let a lane pass between two vias, every other via a step farther on where two side by
        // side would stand too near.
        let spread = r.max(pitch);
        let step = if spread >= via + gap { 0.0 } else { ((via + gap).powi(2) - spread * spread).sqrt() };
        let mid = (from_a[0] + from_a[n - 1]) / 2.0;
        let y: Vec<f64> = (0..n).map(|k| mid + ((n - 1) as f64 / 2.0 - k as f64) * spread).collect();
        let (sa, sz) = (steps(&from_a, &y, pitch), steps(&from_z, &y, pitch));
        let row = (0..n).map(|k| sa[k] + (y[k] - from_a[k]).abs()).fold(0.0, f64::max) + r;
        let length = row + step + r + (0..n).map(|k| sz[k] + (y[k] - from_z[k]).abs()).fold(0.0, f64::max);
        for k in 0..n {
            let net = a[k];
            let at = row + (k % 2) as f64 * step;
            out.first[net] = vec![(0.0, from_a[k]), (sa[k], from_a[k]), (sa[k] + (y[k] - from_a[k]).abs(), y[k]), (at, y[k])];
            out.second[net] = vec![(at, y[k]), (length - sz[k] - (y[k] - from_z[k]).abs(), y[k]), (length - sz[k], from_z[k]), (length, from_z[k])];
            out.vias[net] = (at, y[k]);
        }
        out.length = length;
        return Ok(out);
    }
    // Crossing over: the vias along the bundle on one line, each lane led over or under the
    // vias before its own on the first layer and over or under those after it on the second.
    let far_of: Vec<usize> = a.iter().map(|&k| z.iter().position(|&m| m == k).unwrap_or(0)).collect();
    let Some(seq) = peel(&far_of) else {
        return Err("the pads at the far end stand in an order the lanes cannot be brought into with one change of layer: change layer twice (two corridors), or let the router join the far end (--change-at left out)".into());
    };
    let along = (via + gap).max(sqrt2 * r).max(sqrt2 * pitch);
    let first = seq[0].0;
    // The line the vias stand on: between the first lane to its via and the one right of it.
    let line = if first + 1 < n { (from_a[first] + from_a[first + 1]) / 2.0 } else { from_a[first] - pitch / 2.0 };
    // On the first layer the lanes left of the line are moved over to clear the vias, those
    // right of it under; on the second those that leave their via to the left and the others.
    let ha: Vec<f64> = (0..n).map(|k| if k <= first { from_a[k] + (line + r - from_a[first]) } else { from_a[k] + (line - r - from_a[first + 1]) }).collect();
    let lefts = seq.iter().filter(|x| x.1).count();
    let hz: Vec<f64> = (0..n).map(|k| if k < lefts { from_z[k] + (line + r - from_z[lefts - 1]) } else { from_z[k] + (line - r - from_z[lefts]) }).collect();
    let (sa, sz) = (steps(&from_a, &ha, pitch), steps(&from_z, &hz, pitch));
    let ends: Vec<f64> = (0..n).map(|k| sa[k] + (ha[k] - from_a[k]).abs()).collect();
    let nth: Vec<usize> = (0..n).map(|k| seq.iter().position(|x| x.0 == k).unwrap_or(0)).collect();
    let start = (0..n).map(|k| ends[k] + (ha[k] - line).abs() - nth[k] as f64 * along).fold(0.0, f64::max).max(ends.iter().copied().fold(0.0, f64::max) + r);
    let at = |k: usize| start + nth[k] as f64 * along;
    let last = start + (n - 1) as f64 * along;
    let z_of = |net: usize| z.iter().position(|&m| m == net).unwrap_or(0);
    let length = (0..n)
        .map(|k| {
            let j = z_of(a[k]);
            (at(k) + (hz[j] - line).abs()).max(last + sqrt2 * r) + sz[j] + (hz[j] - from_z[j]).abs()
        })
        .fold(0.0, f64::max)
        + pitch;
    for k in 0..n {
        let (net, j, u) = (a[k], z_of(a[k]), at(k));
        out.first[net] = vec![(0.0, from_a[k]), (sa[k], from_a[k]), (ends[k], ha[k]), (u - (ha[k] - line).abs(), ha[k]), (u, line)];
        out.second[net] = vec![(u, line), (u + (hz[j] - line).abs(), hz[j]), (length - sz[j] - (hz[j] - from_z[j]).abs(), hz[j]), (length - sz[j], from_z[j]), (length, from_z[j])];
        out.vias[net] = (u, line);
    }
    out.length = length;
    Ok(out)
}

/// A bundle along `path` that goes from the first of `layers` to the second at the point of the
/// path nearest `at` (PCB-436), inside a corridor `width` mm wide: each half fitted as [`fit`]
/// fits a bundle, the lanes of the first ending side by side where the change begins and those
/// of the second beginning where it ends, and between them each lane led to a via of its own and
/// on. Where the pads at the two ends stand in one order the vias stand in a row across the
/// bundle; where the far order is another, along it, and the lanes cross over to it there.
#[allow(clippy::too_many_arguments)]
pub fn change(b: &Board, nets: &[usize], path: &[Pt], at: Pt, layers: (usize, usize), track: Option<f64>, gap: Option<f64>, via: Option<(f64, f64)>, width: f64) -> Result<Change, String> {
    change_here(&Escapes::default(), b, nets, path, at, layers, track, gap, via, width)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn change_here(memo: &Escapes, b: &Board, nets: &[usize], path: &[Pt], at: Pt, layers: (usize, usize), track: Option<f64>, gap: Option<f64>, via: Option<(f64, f64)>, width: f64) -> Result<Change, String> {
    if layers.0 == layers.1 {
        return Err("--change-at: the bundle changes from the first layer of --on to the second, and they are one".into());
    }
    if nets.is_empty() || path.len() < 2 {
        return Err("--corridor: nets and a path of two points or more".into());
    }
    let unit = |d: Pt| d * (1.0 / d.len().max(1e-12));
    let (mut near, mut leg, mut c) = (f64::INFINITY, 0, path[0]);
    for (k, w) in path.windows(2).enumerate() {
        let d = unit(w[1] - w[0]);
        let t = (at - w[0]).dot(d).clamp(0.0, w[0].dist(w[1]));
        let q = w[0] + d * t;
        if q.dist(at) < near {
            (near, leg, c) = (q.dist(at), k, q);
        }
    }
    if near > width / 2.0 + 1e-9 {
        return Err(format!("--change-at {:.2},{:.2} is {near:.2} mm from the path, outside the corridor: a point on the path, where the bundle is to go on on the other layer", at.x, at.y));
    }
    let d = unit(path[leg + 1] - path[leg]);
    let left = Pt::new(-d.y, d.x);
    let gap_v = gap.unwrap_or_else(|| nets.iter().map(|&n| b.class_of(n).clearance).fold(b.rules.clearance, f64::max));
    let w_of = |n: usize| track.unwrap_or_else(|| b.class_of(n).track_width);
    let (dia, drill) = via.unwrap_or_else(|| nets.iter().map(|&n| (b.class_of(n).via_dia, b.class_of(n).via_drill)).fold((0.0, 0.0), |m, v| (m.0.max(v.0), m.1.max(v.1))));
    let widths: Vec<f64> = nets.iter().map(|&n| w_of(n)).collect();
    // Where a lane ends: the end of its pieces nearest the change.
    let end_of = |x: &Bundle, n: usize, from: Pt| x.tracks.iter().filter(|t| t.net == n).flat_map(|t| [t.a, t.b]).min_by(|p, q| p.dist(from).total_cmp(&q.dist(from)));
    let mut long = 2.0;
    for _ in 0..4 {
        let (c0, c1) = (c - d * (long / 2.0), c + d * (long / 2.0));
        if (c0 - path[leg]).dot(d) < 0.5 || (path[leg + 1] - c1).dot(d) < 0.5 {
            return Err(format!("--change-at: the change of layer takes {long:.1} mm of the path, and the leg it is on is {:.1} mm long: put it on a longer leg, with room for it and half a millimetre either side", path[leg].dist(path[leg + 1])));
        }
        let mut p1 = path[..=leg].to_vec();
        p1.push(c0);
        let mut p2 = vec![c1];
        p2.extend_from_slice(&path[leg + 1..]);
        let (before, _, _) = fit_here(memo, b, nets, &p1, layers.0, track, gap, width, [End::Fan, End::Open]).map_err(|e| format!("{e} (before the change of layer)"))?;
        let (after, _, _) = fit_here(memo, b, nets, &p2, layers.1, track, gap, width, [End::Open, End::Fan]).map_err(|e| format!("{e} (after the change of layer)"))?;
        let mut va = Vec::new();
        let mut vb = Vec::new();
        for &n in nets {
            let (Some(x), Some(y)) = (end_of(&before, n, c0), end_of(&after, n, c1)) else { return Err(format!("--change-at: {} has no lane", b.net_name(n))) };
            va.push((x - c0).dot(left));
            vb.push((y - c1).dot(left));
        }
        let p = plan(&va, &vb, &widths, gap_v, dia).map_err(|e| format!("--change-at: {e}"))?;
        if p.length > long + 1e-6 {
            long = p.length + 0.1;
            continue;
        }
        let across = p.first.iter().chain(&p.second).flatten().map(|q| q.1.abs()).fold(0.0, f64::max) + widths.iter().copied().fold(0.0, f64::max) / 2.0;
        if across > width / 2.0 + 1e-6 {
            return Err(format!("--corridor-width {width:.2}: where the bundle changes layer it spreads out to make room for the vias, to {:.2} mm across with the path in the middle: a corridor at least that wide", 2.0 * across));
        }
        let world = |q: (f64, f64)| c0 + d * q.0 + left * q.1;
        let mut out = Change { before, after, length: long, crossing: false, at: c, ..Default::default() };
        let mut ranks: Vec<usize> = (0..nets.len()).collect();
        ranks.sort_by(|&x, &y| va[y].total_cmp(&va[x]));
        let mut ranks_b = ranks.clone();
        ranks_b.sort_by(|&x, &y| vb[y].total_cmp(&vb[x]));
        out.crossing = ranks != ranks_b;
        for (k, &n) in nets.iter().enumerate() {
            let mut second = p.second[k].clone();
            second.push((long, vb[k]));
            for (pts, layer) in [(&p.first[k], layers.0), (&second, layers.1)] {
                let mut pts: Vec<Pt> = pts.iter().map(|&q| world(q)).collect();
                pts.dedup_by(|x, y| x.dist(*y) < 1e-6);
                for w in pts.windows(2) {
                    out.tracks.push(Track { a: w[0], b: w[1], width: widths[k], layer, net: n, locked: false });
                }
            }
            out.vias.push(Via { pos: world(p.vias[k]), dia, drill, net: n, span: None, locked: false });
        }
        return Ok(out);
    }
    Err("--change-at: the change of layer did not settle on a length: try the point on a straighter, longer leg".into())
}

/// What a change of layer is, in the words of the route's report.
pub fn change_lines(b: &Board, c: &Change, layers: (usize, usize)) -> Vec<String> {
    let mut out = bundle_lines(b, &c.before, layers.0);
    out.push(format!(
        "  change     at ({:.2}, {:.2}) from {} to {}, over {:.1} mm: {} via(s) {}",
        c.at.x,
        c.at.y,
        b.layers[layers.0],
        b.layers[layers.1],
        c.length,
        c.vias.len(),
        if c.crossing { "along the bundle, where the lanes cross over to the order of the pads at the far end" } else { "in a row across the bundle" }
    ));
    out.extend(bundle_lines(b, &c.after, layers.1));
    out
}

#[cfg(test)]
mod tests {
    use super::peel;

    #[test]
    fn lanes_cross_over_to_an_order_that_one_change_of_layer_reaches() {
        assert!(peel(&[0, 1, 2, 3]).is_some());
        assert!(peel(&[3, 2, 1, 0]).is_some());
        assert!(peel(&[1, 3, 0, 2]).is_some());
        // The middle two swapped and the outer two kept: each lane would have to pass a via on
        // one layer or the other.
        assert!(peel(&[0, 2, 1, 3]).is_none());
        // What comes back holds every lane once.
        let seq = peel(&[2, 0, 3, 1, 4]).map(|s| s.iter().map(|x| x.0).collect::<Vec<_>>());
        if let Some(mut s) = seq {
            s.sort();
            assert_eq!(s, vec![0, 1, 2, 3, 4]);
        }
    }
}
