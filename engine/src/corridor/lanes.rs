// SPDX-License-Identifier: Apache-2.0

use super::*;

/// The lanes for `nets` along `path` on `layer`, `gap` mm between them (None: the largest
/// clearance of their classes), each as wide as its class's track (or `track`). The board is to
/// be without the nets' own copper. Refused, with the reason, where the path turns too sharply
/// for the bundle or something stands in its way.
pub(super) fn lay(b: &Board, nets: &[usize], path: &[Pt], layer: usize, track: Option<f64>, gap: Option<f64>, open: [bool; 2]) -> Result<Bundle, String> {
    lay_to(b, nets, path, layer, track, gap, false, [true, true], open)
}

/// [`lay`], and with `into` a lane whose end stands in line with its pad goes on straight into it.
/// An end that is `open` has no pads: the lanes stop there side by side, where the bundle goes
/// on on another layer ([`change`]), and their order is taken from the other end.
#[allow(clippy::too_many_arguments)]
pub(super) fn lay_to(b: &Board, nets: &[usize], path: &[Pt], layer: usize, track: Option<f64>, gap: Option<f64>, into: bool, fans: [bool; 2], open: [bool; 2]) -> Result<Bundle, String> {
    let fans = [fans[0] && !open[0], fans[1] && !open[1]];
    if nets.is_empty() || path.len() < 2 {
        return Err("--corridor: nets and a path of two points or more".into());
    }
    let pads = b.abs_pads();
    let gap = gap.unwrap_or_else(|| nets.iter().map(|&n| b.class_of(n).clearance).fold(b.rules.clearance, f64::max));
    let width_of = |n: usize| track.unwrap_or_else(|| b.class_of(n).track_width);
    let left = |d: Pt| Pt::new(-d.y, d.x);
    let unit = |d: Pt| d * (1.0 / d.len());
    let (d0, d1) = (unit(path[1] - path[0]), unit(path[path.len() - 1] - path[path.len() - 2]));
    let (start, end) = (path[0], path[path.len() - 1]);
    // As wide as the lanes with the gaps between them, whatever their order.
    let width = nets.iter().map(|&n| width_of(n)).sum::<f64>() + gap * (nets.len() - 1) as f64;
    // The gates: each end of the path drawn in until the lanes begin clear of the pads they are
    // for, with room to fan in from pads that stand wider than the bundle.
    let drawn = |from: Pt, d: Pt| -> (f64, f64) {
        let mine: Vec<Pt> = nets.iter().filter_map(|&n| pad_near(&pads, n, from)).map(|ap| ap.shape.c).collect();
        let reach = pads.iter().filter(|ap| nets.contains(&ap.net) && mine.iter().any(|c| c.dist(ap.shape.c) < 1e-9)).map(|ap| (ap.shape.c - from).dot(d) + ap.shape.hx.max(ap.shape.hy)).fold(f64::NEG_INFINITY, f64::max);
        let across: Vec<f64> = mine.iter().map(|c| (*c - from).dot(left(d))).collect();
        let spread = across.iter().copied().fold(f64::NEG_INFINITY, f64::max) - across.iter().copied().fold(f64::INFINITY, f64::min);
        let room = ((spread - 2.0 * width) / 2.0 + 0.5).max(1.0);
        ((reach + room).max(0.0), spread)
    };
    let ((in0, spread0), (in1, spread1)) = (if open[0] { (0.0, 0.0) } else { drawn(start, d0) }, if open[1] { (0.0, 0.0) } else { drawn(end, d1 * -1.0) });
    // The order: where each net comes to the gate by the shortest way from its pad that keeps
    // clear of every other pad and copper ([`escape`]), from left to right across the path.
    // Shortest ways to one line need not cross, so an order taken from them can be laid on one
    // layer: out of a ball field between the balls, from rows one behind the other in between
    // the pads of the row before. Where no such way is found, the pad's own place across the
    // path stands in. Of two that come to the same place, the angle from the gate tells which
    // goes round the other.
    // How far to the left a net comes to the gate, the angle its pad is seen at, and its way out.
    type Seat = (f64, f64, Option<Way>, Pt, bool);
    let mut seen: Vec<(usize, Seat, Seat)> = Vec::new();
    let (g0, g1) = (start + d0 * in0, end - d1 * in1);
    // How far to either side of its middle a gate takes the lanes in: the bundle, fanned out
    // where it is.
    let span = |spread: f64, fan: bool| {
        let half = width / 2.0;
        let f = if fan && half > 1e-9 { (spread / width).clamp(1.0, 2.0) } else { 1.0 };
        half * f + 0.05
    };
    let (s0, s1) = (span(spread0, fans[0]), span(spread1, fans[1]));
    let mut ends = Vec::new();
    for &n in nets {
        let (Some(a), Some(z)) = (pad_near(&pads, n, start), pad_near(&pads, n, end)) else { return Err(format!("--corridor: {} has no pad", b.net_name(n))) };
        ends.push((n, a, z));
    }
    let firsts: Vec<(usize, &crate::board::AbsPad)> = ends.iter().map(|&(n, a, _)| (n, a)).collect();
    let lasts: Vec<(usize, &crate::board::AbsPad)> = ends.iter().map(|&(n, _, z)| (n, z)).collect();
    let mut ways0 = if open[0] { vec![None; nets.len()] } else { escapes(b, &pads, &firsts, layer, &width_of, (g0, s0), d0) };
    let mut ways1 = if open[1] { vec![None; nets.len()] } else { escapes(b, &pads, &lasts, layer, &width_of, (g1, s1), d1 * -1.0) };
    for (k, &(n, a, z)) in ends.iter().enumerate() {
        let (ra, rz) = (a.shape.c - g0, z.shape.c - g1);
        let um = |v: f64| (v * 1e3).round() / 1e3;
        let wa = ways0[k].take();
        let wz = ways1[k].take();
        let la = wa.as_ref().map_or(ra.dot(left(d0)), |x| x.at);
        let lz = wz.as_ref().map_or(rz.dot(left(d1)), |x| -x.at);
        seen.push((n, (um(la), ra.dot(left(d0)).atan2(-ra.dot(d0)), wa, left(d0), false), (um(lz), rz.dot(left(d1)).atan2(rz.dot(d1)), wz, left(d1) * -1.0, true)));
    }
    // Ways out to the same place are told apart where they meet; the far end's measure runs the
    // other way across its gate, so what is left there comes out right of it here.
    let by = |x: &Seat, y: &Seat| {
        let ways = match (&x.2, &y.2) {
            (Some(a), Some(c)) => lefter(a, c, x.3),
            _ => None,
        };
        match ways {
            Some(o) if (x.0 - y.0).abs() <= 0.06 => {
                if x.4 {
                    o.reverse()
                } else {
                    o
                }
            }
            _ => x.0.total_cmp(&y.0).then(x.1.total_cmp(&y.1)),
        }
    };
    // Without pads at the start, the order is the far end's.
    seen.sort_by(|x, y| if open[0] { by(&x.2, &y.2) } else { by(&x.1, &y.1) }.then(x.0.cmp(&y.0)));
    let order: Vec<usize> = seen.iter().map(|x| x.0).collect();
    let crossed: Vec<usize> = if open[0] || open[1] { Vec::new() } else { seen.windows(2).filter(|w| by(&w[0].2, &w[1].2).is_gt()).flat_map(|w| [w[0].0, w[1].0]).collect() };
    // Where each lane runs: so far from the middle of the bundle, to the left.
    let mut at = vec![0.0; order.len()];
    for k in 1..order.len() {
        at[k] = at[k - 1] + width_of(order[k - 1]) / 2.0 + gap + width_of(order[k]) / 2.0;
    }
    let mid = at[order.len() - 1] / 2.0;
    // At each gate the lanes stand as far apart as the pads they are for, up to twice the
    // bundle's own pitch, and come together over a fan: a short piece straight in, then at 45
    // degrees to the lane. Pads at the bundle's pitch or closer are met without one.
    let stub = nets.iter().map(|&n| width_of(n)).fold(0.0, f64::max) + gap;
    let wider = |spread: f64| if mid > 1e-9 { (spread / (2.0 * mid)).clamp(1.0, 2.0) } else { 1.0 };
    // Without a fan at an end (`fans`), the lanes meet their pads at the bundle's own pitch: in a
    // ball field, between rows no wider than the bundle.
    let (f0, f1) = (if fans[0] { wider(spread0) } else { 1.0 }, if fans[1] { wider(spread1) } else { 1.0 });
    // Slanted pieces that begin in one line lie closer than the lanes they come from by the
    // square root of two: where the gate is not that much wider than the bundle, each begins
    // later the farther out its lane is, and they keep the lanes' own distance.
    let later = |f: f64| if f > 1.0 + 1e-9 { (1.4143 - f).max(0.0) } else { 0.0 };
    let (s0, s1) = (later(f0), later(f1));
    let (fan0, fan1) = (stub + (s0 + f0 - 1.0) * mid, stub + (s1 + f1 - 1.0) * mid);
    // The middle line: the path between the gates, every turn cut into two of half the angle.
    let mut line: Vec<Pt> = vec![start + d0 * in0];
    let n = path.len();
    for i in 1..n - 1 {
        let (a, c) = (unit(path[i] - path[i - 1]), unit(path[i + 1] - path[i]));
        if a.cross(c).abs() < 0.02 && a.dot(c) > 0.0 {
            continue;
        }
        if a.dot(c) < -0.5 {
            return Err(format!("--corridor: the path turns back on itself at ({:.2}, {:.2}): a bundle takes turns of up to 120 degrees, lead it round in two", path[i].x, path[i].y));
        }
        // Less than half of each leg, so that a piece of it is left between two turns.
        let room_in = (path[i].dist(path[i - 1]) - if i == 1 { in0 + fan0 } else { 0.0 }) * 0.45;
        let room_out = (path[i].dist(path[i + 1]) - if i == n - 2 { in1 + fan1 } else { 0.0 }) * 0.45;
        let cut = width.max(1.0).min(room_in).min(room_out);
        if cut < 0.05 {
            return Err(format!("--corridor: no room to turn at ({:.2}, {:.2}): the legs of the path there are too short", path[i].x, path[i].y));
        }
        line.push(path[i] - a * cut);
        line.push(path[i] + c * cut);
    }
    line.push(end - d1 * in1);
    let short = if line.len() == 2 { (line[1] - line[0]).dot(d0) < fan0 + fan1 + 0.05 } else { (line[1] - line[0]).dot(d0) < fan0 + 0.05 || (line[line.len() - 1] - line[line.len() - 2]).dot(d1) < fan1 + 0.05 };
    if short {
        return Err(format!(
            "--corridor: the first or the last leg of the path is too short for a bundle {width:.2} mm wide: {:.1} mm at the one end and {:.1} mm at the other go to coming clear of the pads and fanning in. Start it farther from the pads or make those legs longer",
            in0 + fan0,
            in1 + fan1
        ));
    }
    let dirs: Vec<Pt> = line.windows(2).map(|w| unit(w[1] - w[0])).collect();
    let gate = f0.max(f1) * at[order.len() - 1] + nets.iter().map(|&n| width_of(n)).fold(0.0, f64::max);
    let mut out = Bundle { order: order.clone(), width, gate, ends: [in0 + fan0, in1 + fan1], length: line.windows(2).map(|w| w[0].dist(w[1])).sum(), crossed, fans, tracks: Vec::new() };
    for (k, &net) in order.iter().enumerate() {
        let o = at[k] - mid;
        let pts: Vec<Pt> = (0..line.len())
            .map(|i| {
                if i == 0 {
                    line[0] + left(dirs[0]) * o
                } else if i == line.len() - 1 {
                    line[i] + left(dirs[i - 1]) * o
                } else {
                    // Where the two shifted legs meet.
                    let (na, nc) = (left(dirs[i - 1]), left(dirs[i]));
                    line[i] + (na + nc) * (o / (1.0 + na.dot(nc)))
                }
            })
            .collect();
        // The lane proper begins where its fan ends.
        let mut pts = pts;
        let last = pts.len() - 1;
        let (g0, g1) = (pts[0], pts[last]);
        let (stub0, stub1) = (stub + s0 * o.abs(), stub + s1 * o.abs());
        pts[0] = g0 + dirs[0] * (stub0 + (f0 - 1.0) * o.abs());
        pts[last] = g1 - dirs[last - 1] * (stub1 + (f1 - 1.0) * o.abs());
        for (i, w) in pts.windows(2).enumerate() {
            if (w[1] - w[0]).dot(dirs[i]) < 0.05 {
                return Err(format!("--corridor: the path turns too sharply near ({:.2}, {:.2}) for a bundle {width:.2} mm wide: longer legs there, or a gentler turn", line[i].x, line[i].y));
            }
        }
        // From the gate: straight in, then across to the lane; and the same out at the far end.
        let (out0, out1) = (g0 + left(dirs[0]) * ((f0 - 1.0) * o), g1 + left(dirs[last - 1]) * ((f1 - 1.0) * o));
        let mut whole = vec![out0, out0 + dirs[0] * stub0];
        whole.extend(pts);
        whole.extend([out1 - dirs[last - 1] * stub1, out1]);
        // A lane in line with its pad goes on into it: the router has nothing left to do there,
        // and a pad row off its grid is met without a jog.
        if into {
            let on = |at: Pt, ahead: Pt| pad_near(&pads, net, at).filter(|ap| ap.layers & (1 << layer) != 0).map(|ap| ap.shape.c).filter(|c| (*c - at).cross(ahead).abs() < 0.01 && (*c - at).dot(ahead) > 0.0);
            if let Some(c) = on(out0, dirs[0] * -1.0).filter(|_| !open[0]) {
                whole.insert(0, c);
            }
            if let Some(c) = on(out1, dirs[last - 1]).filter(|_| !open[1]) {
                whole.push(c);
            }
        }
        whole.dedup_by(|x, y| x.dist(*y) < 1e-6);
        for w in whole.windows(2) {
            out.tracks.push(Track { a: w[0], b: w[1], width: width_of(net), layer, net, locked: false });
        }
    }
    // Nothing may stand in the lanes' way.
    Ok(out)
}

/// The lanes of a bundle along `path` ([`lay`]), checked on the board: what they would run into
/// is named, and nothing is laid.
pub fn lanes(b: &Board, nets: &[usize], path: &[Pt], layer: usize, track: Option<f64>, gap: Option<f64>) -> Result<Bundle, String> {
    remembering(|| lanes_here(b, nets, path, layer, track, gap, [false, false]))
}

pub(super) fn lanes_here(b: &Board, nets: &[usize], path: &[Pt], layer: usize, track: Option<f64>, gap: Option<f64>, open: [bool; 2]) -> Result<Bundle, String> {
    let faults = |x: &Board| -> Vec<String> { crate::drc::check(x).violations.iter().filter(|v| crate::drc::is_fault(v.kind)).map(|v| format!("{} at ({:.2}, {:.2})", v.what, v.at.x, v.at.y)).collect() };
    let was = faults(b);
    // Into the pads where the lanes stand in line with them and that is clear; with a fan at each
    // end where there is room for it, else without (a gate inside a ball field).
    let free = |x: &Bundle| {
        let mut laid = b.clone();
        laid.tracks.extend(x.tracks.iter().cloned());
        faults(&laid).iter().all(|f| was.contains(f))
    };
    for fans in [[true, true], [false, true], [true, false], [false, false]] {
        for into in [true, false] {
            if (fans[0] && open[0]) || (fans[1] && open[1]) {
                continue;
            }
            let mut x = lay_to(b, nets, path, layer, track, gap, into, fans, open)?;
            if free(&x) {
                // Without a fan the lanes end inside a ball field: they are led on to their pads
                // here, where the order of all of them is known, and the router has none of
                // them to untangle.
                let pads = b.abs_pads();
                let lanes = x.clone();
                for (k, at) in [(0, path[0]), (1, path[path.len() - 1])] {
                    // And where the pads at the far end stand in another order than the lanes.
                    if open[k] || (fans[k] && !(k == 1 && !x.crossed.is_empty())) {
                        continue;
                    }
                    if let Some(more) = lead(b, &pads, &lanes, &x.tracks, layer, at, k == 1) {
                        let mut y = x.clone();
                        y.tracks.extend(more);
                        if free(&y) {
                            x = y;
                        }
                    }
                }
                return Ok(x);
            }
        }
    }
    let out = lay(b, nets, path, layer, track, gap, open)?;
    let mut laid = b.clone();
    laid.tracks.extend(out.tracks.iter().cloned());
    let new: Vec<String> = faults(&laid).into_iter().filter(|f| !was.contains(f)).collect();
    if !new.is_empty() {
        // What stands in the way, where it stands; the faults themselves where nothing of
        // another net is to be named (the edge, a class's layers).
        let things = in_the_way(b, &out.tracks);
        let new = if things.is_empty() { new } else { things };
        return Err(format!(
            "--corridor: the way is not free for a bundle {:.2} mm wide on {}: {}{}. Lead the path round what stands there, or move it",
            out.width,
            b.layers[layer],
            new.iter().take(4).cloned().collect::<Vec<_>>().join("; "),
            if new.len() > 4 { format!(" and {} more", new.len() - 4) } else { String::new() }
        ));
    }
    Ok(out)
}

/// The things of other nets the lanes come too near, each named once where it itself stands: a
/// via or a pad by its middle, a track by its ends (PCB-473). Not where the lanes touch them.
pub(super) fn in_the_way(b: &Board, lanes: &[Track]) -> Vec<String> {
    use crate::geom::{dist_pt_seg, dist_seg_seg};
    let pads = b.abs_pads();
    let mut out: Vec<String> = Vec::new();
    let mut add = |s: String| {
        if !out.contains(&s) {
            out.push(s);
        }
    };
    for t in lanes {
        let half = t.width / 2.0;
        for o in b.tracks.iter().filter(|o| o.net != t.net && o.layer == t.layer) {
            if dist_seg_seg(t.a, t.b, o.a, o.b) < half + o.width / 2.0 + b.pair_clearance(t.net, o.net) - 1e-6 {
                add(format!("track {} from ({:.2}, {:.2}) to ({:.2}, {:.2})", b.net_name(o.net), o.a.x, o.a.y, o.b.x, o.b.y));
            }
        }
        for v in b.vias.iter().filter(|v| v.net != t.net && v.layer_mask(b.layers.len()) & (1 << t.layer) != 0) {
            if dist_pt_seg(v.pos, t.a, t.b) < half + v.dia / 2.0 + b.via_gap(t.net, v) - 1e-6 {
                add(format!("via {} at ({:.2}, {:.2})", b.net_name(v.net), v.pos.x, v.pos.y));
            }
        }
        for ap in pads.iter().filter(|ap| ap.net != t.net && ap.layers & (1 << t.layer) != 0) {
            if ap.shape.dist_seg(t.a, t.b) < half + b.pair_clearance(t.net, ap.net) - 1e-6 {
                add(format!("pad {}.{} at ({:.2}, {:.2})", b.parts[ap.part].refdes, b.parts[ap.part].pads[ap.pad].name, ap.shape.c.x, ap.shape.c.y));
            }
        }
    }
    out
}

/// How many things of other nets the lanes come too near: tracks, vias and pads on their layer,
/// and the board's edge. A quick count for trying many paths; [`lanes`] is the judge.
pub(super) fn blocked(b: &Board, pads: &[crate::board::AbsPad], lanes: &[Track]) -> usize {
    use crate::geom::{dist_pt_seg, dist_seg_seg};
    let mut n = 0;
    for t in lanes {
        let half = t.width / 2.0;
        let mut bb = Aabb::empty();
        bb.add(t.a);
        bb.add(t.b);
        let bb = bb.grow(half + 1.5);
        let near = |p: Pt| p.x >= bb.lo.x && p.x <= bb.hi.x && p.y >= bb.lo.y && p.y <= bb.hi.y;
        n += b.tracks.iter().filter(|o| o.net != t.net && o.layer == t.layer && (near(o.a) || near(o.b) || o.a.dist(o.b) > 1.0)).filter(|o| dist_seg_seg(t.a, t.b, o.a, o.b) < half + o.width / 2.0 + b.pair_clearance(t.net, o.net) - 1e-6).count();
        n += b.vias.iter().filter(|v| v.net != t.net && near(v.pos) && v.layer_mask(b.layers.len()) & (1 << t.layer) != 0).filter(|v| dist_pt_seg(v.pos, t.a, t.b) < half + v.dia / 2.0 + b.via_gap(t.net, v) - 1e-6).count();
        n += pads.iter().filter(|ap| ap.net != t.net && ap.layers & (1 << t.layer) != 0 && near(ap.shape.c)).filter(|ap| ap.shape.dist_seg(t.a, t.b) < half + b.pair_clearance(t.net, ap.net) - 1e-6).count();
        n += b.edges.iter().filter(|&&(m, e)| dist_seg_seg(t.a, t.b, m, e) < half + b.rules.edge_clearance - 1e-6).count();
    }
    n
}

/// The path with each of its legs moved aside by so much, to the left of the way it goes: the
/// turns are where the moved legs meet.
pub(super) fn moved(path: &[Pt], by: &[f64]) -> Vec<Pt> {
    let left = |d: Pt| Pt::new(-d.y, d.x);
    let unit = |d: Pt| d * (1.0 / d.len().max(1e-12));
    let legs: Vec<(Pt, Pt)> = path.windows(2).zip(by).map(|(w, &o)| (w[0] + left(unit(w[1] - w[0])) * o, unit(w[1] - w[0]))).collect();
    let mut out = vec![legs[0].0];
    for k in 1..legs.len() {
        let ((p, d), (q, e)) = (legs[k - 1], legs[k]);
        let x = d.cross(e);
        // Legs in one line have no meeting point: the turn stays where the first leg ends.
        out.push(if x.abs() < 1e-6 { path[k] + left(d) * by[k - 1] } else { p + d * ((q - p).cross(e) / x) });
    }
    let last = legs.len() - 1;
    out.push(path[path.len() - 1] + left(legs[last].1) * by[last]);
    out
}

/// A bundle along the path, or along one near it, inside a corridor `width` mm wide. The ends are
/// first brought to the middle of the pads they are for (lanes that come in beside their pads
/// step over to them one by one): the end leg is moved aside whole, or where that is not free
/// its last few millimetres are slanted over. Where the lanes would then run into other nets'
/// copper, each leg is moved aside, the least that frees the way, a leg at a time. The path the
/// bundle took comes back with it, and how far it was moved at most (0 when the path was taken
/// as given).
pub fn fit(b: &Board, nets: &[usize], path: &[Pt], layer: usize, track: Option<f64>, gap: Option<f64>, width: f64) -> Result<(Bundle, Vec<Pt>, f64), String> {
    remembering(|| fit_here(b, nets, path, layer, track, gap, width, [false, false]))
}

/// [`fit`] with ends that meet no pads (`open`): the bundle stops there and the routing goes on.
#[allow(clippy::too_many_arguments)]
pub fn fit_open(b: &Board, nets: &[usize], path: &[Pt], layer: usize, track: Option<f64>, gap: Option<f64>, width: f64, open: [bool; 2]) -> Result<(Bundle, Vec<Pt>, f64), String> {
    remembering(|| fit_here(b, nets, path, layer, track, gap, width, open))
}

/// A path whose end lies in a ball field (PCB-468): the lanes cannot be led over the other balls
/// to theirs, so the bundle ends at the field's edge, where the path comes out of it, and the
/// routing takes each line from there to its ball. The path cut there, which ends were cut, and
/// for each the part and the point. `half`: half the bundle's width.
pub fn out_of_fields(b: &Board, path: &[Pt], fanout_pitch: f64, half: f64) -> (Vec<Pt>, [bool; 2], Vec<(String, Pt)>) {
    let pads = b.abs_pads();
    // The ball fields: per part with fine balls, the box of its balls out to half a pitch.
    let mut fields: Vec<(usize, crate::geom::Pt, crate::geom::Pt)> = Vec::new();
    for (q, part) in b.parts.iter().enumerate() {
        if !(0..part.pads.len()).any(|d| crate::link::fine_ball(b, q, d, fanout_pitch)) {
            continue;
        }
        let mine: Vec<Pt> = pads.iter().filter(|ap| ap.part == q).map(|ap| ap.shape.c).collect();
        let (mut lo, mut hi) = (Pt::new(f64::INFINITY, f64::INFINITY), Pt::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
        for c in &mine {
            (lo.x, lo.y, hi.x, hi.y) = (lo.x.min(c.x), lo.y.min(c.y), hi.x.max(c.x), hi.y.max(c.y));
        }
        let m = fanout_pitch / 2.0;
        fields.push((q, Pt::new(lo.x - m, lo.y - m), Pt::new(hi.x + m, hi.y + m)));
    }
    let inside = |p: Pt, lo: Pt, hi: Pt| p.x > lo.x && p.x < hi.x && p.y > lo.y && p.y < hi.y;
    let mut way = path.to_vec();
    let mut open = [false, false];
    let mut said = Vec::new();
    for end in 0..2 {
        if end == 1 {
            way.reverse();
        }
        if let Some(&(q, lo, hi)) = fields.iter().find(|f| inside(way[0], f.1, f.2)) {
            // Along the path from this end to where it leaves the box, and on until the bundle,
            // `half` to each side of the path, is clear of it.
            let mut cut = None;
            for i in 0..way.len() - 1 {
                if inside(way[i + 1], lo, hi) {
                    continue;
                }
                let (a, d) = (way[i], way[i + 1] - way[i]);
                let len = d.len();
                let mut t = 0.0;
                while t < len && inside(a + d * (t / len), lo, hi) {
                    t += 0.01;
                }
                let t = (t + half * 1.5 + fanout_pitch / 2.0).min(len);
                cut = Some((i, a + d * (t / len)));
                break;
            }
            if let Some((i, at)) = cut {
                // A leg left shorter than the bundle is wide gives it no room to turn at the
                // next corner: the bundle starts there.
                let turns = i + 2 < way.len();
                if at.dist(way[i + 1]) > if turns { 2.0 * half + fanout_pitch } else { 0.05 } {
                    way.splice(0..=i, [at]);
                } else {
                    way.drain(0..=i);
                }
                if way.len() >= 2 {
                    open[end] = true;
                    said.push((b.parts[q].refdes.clone(), way[0]));
                }
            }
        }
        if end == 1 {
            way.reverse();
        }
    }
    if way.len() < 2 {
        return (path.to_vec(), [false, false], Vec::new());
    }
    (way, open, said)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn fit_here(b: &Board, nets: &[usize], path: &[Pt], layer: usize, track: Option<f64>, gap: Option<f64>, width: f64, open: [bool; 2]) -> Result<(Bundle, Vec<Pt>, f64), String> {
    // The room a leg has to either side: the corridor less the bundle, which at the two ends is
    // as wide as its fan.
    let as_given = lay(b, nets, path, layer, track, gap, open)?;
    let room = |leg: usize, legs: usize| ((width - if leg == 0 || leg + 1 == legs { as_given.gate } else { as_given.width }) / 2.0 - 0.01).max(0.0);
    let pads = b.abs_pads();
    let left = |d: Pt| Pt::new(-d.y, d.x);
    let unit = |d: Pt| d * (1.0 / d.len().max(1e-12));
    let legs = path.len() - 1;
    let (d0, d1) = (unit(path[1] - path[0]), unit(path[legs] - path[legs - 1]));
    // How far to the left of the path's end the middle of its pads stands, as far as the corridor
    // has room for the fan there.
    let off = |at: Pt, d: Pt| -> f64 {
        let lat: Vec<f64> = nets.iter().filter_map(|&n| pad_near(&pads, n, at)).map(|ap| (ap.shape.c - at).dot(left(d))).collect();
        if lat.is_empty() {
            return 0.0;
        }
        let mid = (lat.iter().copied().fold(f64::INFINITY, f64::min) + lat.iter().copied().fold(f64::NEG_INFINITY, f64::max)) / 2.0;
        mid.clamp(-room(0, legs), room(0, legs))
    };
    // An open end has no pads to meet: it stays on the path.
    let (o0, o1) = (if open[0] { 0.0 } else { off(path[0], d0) }, if open[1] { 0.0 } else { off(path[legs], d1) });
    let most = |by: &[f64]| by.iter().fold(0.0, |m: f64, o| m.max(o.abs()));
    // The ways to begin from: the end legs moved over whole, the ends slanted over, the path as
    // it was given.
    let mut starts: Vec<(Vec<Pt>, Vec<f64>, f64)> = Vec::new();
    if o0.abs().max(o1.abs()) > 0.02 {
        let mut met = vec![0.0; legs];
        if legs == 1 {
            met[0] = (o0 + o1) / 2.0;
        } else {
            (met[0], met[legs - 1]) = (o0, o1);
        }
        starts.push((path.to_vec(), met.clone(), most(&met)));
        // The slant: over two or three times what it steps aside and no shorter than the bundle
        // is wide, before the bundle comes clear of the pads and fans in, so that it reaches its
        // pads straight; after the fan a straight piece for the turn, of a millimetre or as long
        // as the bundle is wide. The slant nearest the pads first.
        for (slope, extra) in [(3.0, 1.0), (2.0, 1.0), (3.0, as_given.width.max(1.0)), (2.0, as_given.width.max(1.0))] {
            let straight = |end: f64| end + extra;
            let over = |o: f64, end: f64| (slope * o.abs()).max(as_given.width.min(2.0 * slope * o.abs())).max(1.0) + straight(end);
            let mut bent = path.to_vec();
            if o1.abs() > 0.02 && path[legs].dist(path[legs - 1]) > over(o1, as_given.ends[1]) + 0.5 {
                bent[legs] = path[legs] + left(d1) * o1;
                bent.insert(legs, path[legs] - d1 * over(o1, as_given.ends[1]));
                bent.insert(legs + 1, bent[legs + 1] - d1 * straight(as_given.ends[1]));
            }
            if o0.abs() > 0.02 && path[0].dist(path[1]) > over(o0, as_given.ends[0]) + 0.5 && (legs > 1 || bent.len() == path.len()) {
                bent[0] = path[0] + left(d0) * o0;
                bent.insert(1, path[0] + d0 * over(o0, as_given.ends[0]));
                bent.insert(1, bent[0] + d0 * straight(as_given.ends[0]));
            }
            if bent.len() > path.len() {
                let n = bent.len() - 1;
                starts.push((bent, vec![0.0; n], o0.abs().max(o1.abs())));
            }
        }
    }
    starts.push((path.to_vec(), vec![0.0; legs], 0.0));
    let cost = |way: &[Pt], by: &[f64]| lay(b, nets, &moved(way, by), layer, track, gap, open).map_or(usize::MAX, |bundle| blocked(b, &pads, &bundle.tracks));
    let mut first = String::new();
    for (way, by, aside) in &starts {
        let taken = moved(way, by);
        match lanes_here(b, nets, &taken, layer, track, gap, open) {
            Ok(bundle) => return Ok((bundle, taken, *aside)),
            // What is told is what stands in the way of the path as it was given.
            Err(e) => first = e,
        }
    }
    let Some((way, base, aside)) = starts.iter().min_by_key(|(way, by, _)| cost(way, by)).cloned() else { return Err(first) };
    let legs = way.len() - 1;
    if !first.contains("the way is not free") || (0..legs).map(|l| room(l, legs)).fold(0.0, f64::max) < 0.05 {
        return Err(first);
    }
    let mut by = base.clone();
    let mut now = cost(&way, &by);
    for _round in 0..4 {
        if now == 0 {
            break;
        }
        let before = now;
        for leg in 0..legs {
            let mut best = (now, by[leg]);
            let steps = (room(leg, legs) / 0.05).floor() as i64;
            for k in -steps..=steps {
                let o = k as f64 * 0.05;
                let mut tried = by.clone();
                tried[leg] = o;
                let c = cost(&way, &tried);
                if c < best.0 || (c == best.0 && (o - base[leg]).abs() < (best.1 - base[leg]).abs() - 1e-9) {
                    best = (c, o);
                }
            }
            (now, by[leg]) = best;
        }
        if now >= before {
            break;
        }
    }
    let taken = moved(&way, &by);
    match lanes_here(b, nets, &taken, layer, track, gap, open) {
        Ok(bundle) => Ok((bundle, taken, most(&by).max(aside))),
        Err(_) => Err(format!("{}. Moving its legs aside inside the corridor, {width:.2} mm wide, frees none of it: a wider corridor (--corridor-width) gives more room to look in", first.trim_end_matches(". Lead the path round what stands there, or move it"))),
    }
}

pub fn bundle_lines(b: &Board, w: &Bundle, layer: usize) -> Vec<String> {
    let names: Vec<&str> = w.order.iter().map(|&n| b.net_name(n)).collect();
    let mut out = vec![format!("  bundle     {} lane(s) side by side on {}, {:.2} mm across and {:.1} mm long between the fans at its ends, from the left of the path: {}", w.order.len(), b.layers[layer], w.width, w.length, names.join(" "))];
    if !w.crossed.is_empty() {
        let mut c: Vec<&str> = w.crossed.iter().map(|&n| b.net_name(n)).collect();
        c.dedup();
        out.push(format!("  note       at the far end the pads stand in another order than the lanes arrive in ({}): they are joined as the router finds a way, across each other where there is another layer", c.join(" ")));
    }
    out
}
