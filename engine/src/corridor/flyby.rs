// SPDX-License-Identifier: Apache-2.0

use super::*;

/// The parts a bundle passes on its way (fly-by, PCB-437): those with pads of the nets, other than
/// the parts at the two ends of the path (those of each net's pad nearest each end), and not only
/// with pads left away from the corridor (`away`, as REF.PAD).
pub fn taps(b: &Board, nets: &[usize], path: &[Pt], away: &[String]) -> Vec<usize> {
    if path.len() < 2 {
        return Vec::new();
    }
    let pads = b.abs_pads();
    let mut ends: Vec<usize> = Vec::new();
    for at in [path[0], path[path.len() - 1]] {
        ends.extend(nets.iter().filter_map(|&n| pad_near(&pads, n, at)).map(|ap| ap.part));
    }
    let mut out: Vec<usize> = Vec::new();
    for ap in pads.iter().filter(|ap| nets.contains(&ap.net) && ap.kind != PadKind::NpThru && !ends.contains(&ap.part)) {
        let name = format!("{}.{}", b.parts[ap.part].refdes, b.parts[ap.part].pads[ap.pad].name);
        if !away.contains(&name) && !out.contains(&ap.part) {
            out.push(ap.part);
        }
    }
    // In the order the bundle comes to them.
    let along = |q: usize| -> f64 {
        let c = b.parts[q].pos;
        let mut run = 0.0;
        let mut best = (f64::INFINITY, 0.0);
        for w in path.windows(2) {
            let len = w[0].dist(w[1]);
            let d = (w[1] - w[0]) * (1.0 / len.max(1e-12));
            let t = (c - w[0]).dot(d).clamp(0.0, len);
            let dist = (w[0] + d * t).dist(c);
            if dist < best.0 {
                best = (dist, run + t);
            }
            run += len;
        }
        best.1
    };
    out.sort_by(|&x, &y| along(x).total_cmp(&along(y)));
    out
}

/// What [`tap`] laid at a part the bundle passes.
#[derive(Clone, Debug, Default)]
pub struct Tapped {
    /// The stubs from the vias to the pads.
    pub stubs: Vec<Track>,
    pub vias: Vec<Via>,
    /// Pads of the part it laid no stub to, (part, pad): the router's to join.
    pub left: Vec<(usize, usize)>,
    /// The longest stub, mm.
    pub longest: f64,
    /// Whether the lanes were spread out under the part to make room for the vias.
    pub spread: bool,
}

/// Fly-by at part `q` (PCB-437): where the bundle runs straight past the part on `layer`, its
/// lanes are spread out there far enough apart for a via on each between its neighbours, and each
/// pad of the nets on the part gets a via on its own lane right across from it and a straight
/// stub from there to the pad on a layer of the pad's. `board` is the board without the lanes;
/// `lanes` are changed where they are spread. A stub or via that would come too near anything is
/// not laid, and its pad is left to the router.
#[allow(clippy::too_many_arguments)]
pub fn tap(board: &Board, lanes: &mut Vec<Track>, nets: &[usize], q: usize, layer: usize, track: Option<f64>, gap: Option<f64>, via: Option<(f64, f64)>) -> Tapped {
    use crate::geom::dist_pt_seg;
    let pads = board.abs_pads();
    let mine: Vec<&crate::board::AbsPad> = pads.iter().filter(|ap| ap.part == q && nets.contains(&ap.net) && ap.kind != PadKind::NpThru).collect();
    let mut out = Tapped { left: mine.iter().map(|ap| (ap.part, ap.pad)).collect(), ..Default::default() };
    if mine.is_empty() {
        return out;
    }
    let gap = gap.unwrap_or_else(|| nets.iter().map(|&n| board.class_of(n).clearance).fold(board.rules.clearance, f64::max));
    let w_of = |n: usize| track.unwrap_or_else(|| board.class_of(n).track_width);
    let (dia, drill) = via.unwrap_or_else(|| nets.iter().map(|&n| (board.class_of(n).via_dia, board.class_of(n).via_drill)).fold((0.0, 0.0), |m, v| (m.0.max(v.0), m.1.max(v.1))));
    let wmax = nets.iter().map(|&n| w_of(n)).fold(0.0, f64::max);
    let pitch = wmax + gap;
    let r = dia / 2.0 + wmax / 2.0 + gap;
    let centre = mine.iter().fold(Pt::new(0.0, 0.0), |m, ap| m + ap.shape.c) * (1.0 / mine.len() as f64);
    // Each net's lane piece by the part: on the layer, the nearest to the middle of the part's pads.
    let piece = |n: usize| lanes.iter().enumerate().filter(|(_, t)| t.net == n && t.layer == layer && t.a.dist(t.b) > 1e-6).min_by(|x, y| dist_pt_seg(centre, x.1.a, x.1.b).total_cmp(&dist_pt_seg(centre, y.1.a, y.1.b))).map(|x| x.0);
    let Some(first) = mine.iter().find_map(|ap| piece(ap.net)) else { return out };
    let unit = |d: Pt| d * (1.0 / d.len().max(1e-12));
    let d = unit(lanes[first].b - lanes[first].a);
    let left = Pt::new(-d.y, d.x);
    let o = lanes[first].a;
    let at = |p: Pt| ((p - o).dot(d), (p - o).dot(left));
    // The lanes running along beside the part: every net's, so that the others are spread too.
    let mut beside: Vec<(usize, usize, f64)> = Vec::new();
    for &n in nets {
        if let Some(i) = piece(n) {
            let t = &lanes[i];
            if unit(t.b - t.a).cross(d).abs() < 1e-3 && (at(t.a).1 - at(t.b).1).abs() < 1e-6 {
                beside.push((n, i, at(t.a).1));
            }
        }
    }
    let us: Vec<f64> = mine.iter().map(|ap| at(ap.shape.c).0).collect();
    let (umin, umax) = (us.iter().copied().fold(f64::INFINITY, f64::min), us.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    beside.sort_by(|x, y| y.2.total_cmp(&x.2));
    let from: Vec<f64> = beside.iter().map(|x| x.2).collect();
    let m = from.len();
    let tight = from.windows(2).any(|w| w[0] - w[1] < r - 1e-6);
    let to: Vec<f64> = if tight {
        let mid = (from[0] + from[m - 1]) / 2.0;
        (0..m).map(|k| mid + ((m - 1) as f64 / 2.0 - k as f64) * r).collect()
    } else {
        from.clone()
    };
    let s = steps(&from, &to, pitch);
    let jog = (0..m).map(|k| s[k] + (to[k] - from[k]).abs()).fold(0.0, f64::max);
    let (ua, ub) = (umin - r - jog, umax + r + jog);
    let mut spread = lanes.clone();
    if tight {
        // Each lane piece must run past the whole stretch, the jogs at its ends included.
        let covers = beside.iter().all(|&(_, i, _)| {
            let (x, y) = (at(lanes[i].a).0, at(lanes[i].b).0);
            x.min(y) <= ua - 0.01 && x.max(y) >= ub + 0.01
        });
        if !covers {
            return out;
        }
        let world = |u: f64, v: f64| o + d * u + left * v;
        let mut gone: Vec<usize> = Vec::new();
        for (k, &(n, i, v)) in beside.iter().enumerate() {
            let t = &lanes[i];
            let (lo, hi) = if at(t.a).0 <= at(t.b).0 { (t.a, t.b) } else { (t.b, t.a) };
            let dv = (to[k] - v).abs();
            let pts = [lo, world(ua + s[k], v), world(ua + s[k] + dv, to[k]), world(ub - s[k] - dv, to[k]), world(ub - s[k], v), hi];
            for w in pts.windows(2).filter(|w| w[0].dist(w[1]) > 1e-6) {
                spread.push(Track { a: w[0], b: w[1], width: t.width, layer, net: n, locked: false });
            }
            gone.push(i);
        }
        let mut k = 0;
        spread.retain(|_| {
            k += 1;
            !gone.contains(&(k - 1))
        });
    }
    let mut test = board.clone();
    test.tracks.extend(lanes.iter().cloned());
    let was = crate::drc::faults(&test);
    let mut test = board.clone();
    test.tracks.extend(spread.iter().cloned());
    if !crate::drc::new_faults(crate::drc::faults(&test), nets, &[&was]).is_empty() {
        return out;
    }
    let mut now = was;
    // A via on each pad's lane across from it, a stub to the pad.
    for ap in &mine {
        let Some(k) = beside.iter().position(|x| x.0 == ap.net) else { continue };
        let Some(sl) = (0..board.layers.len()).find(|&l| l != layer && ap.layers & (1 << l) != 0) else { continue };
        let (u, _) = at(ap.shape.c);
        let pos = o + d * u + left * to[k];
        let stub = Track { a: pos, b: ap.shape.c, width: w_of(ap.net), layer: sl, net: ap.net, locked: false };
        let v = Via { pos, dia, drill, net: ap.net, span: None, locked: false };
        test.tracks.push(stub.clone());
        test.vias.push(v.clone());
        let f = crate::drc::faults(&test);
        if !crate::drc::new_faults(f.clone(), nets, &[&now]).is_empty() {
            test.tracks.pop();
            test.vias.pop();
            continue;
        }
        now = f;
        out.longest = out.longest.max(stub.a.dist(stub.b));
        out.stubs.push(stub);
        out.vias.push(v);
        out.left.retain(|&x| x != (ap.part, ap.pad));
    }
    if !out.stubs.is_empty() {
        out.spread = tight;
        *lanes = spread;
    }
    out
}
