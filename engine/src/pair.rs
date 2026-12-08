// SPDX-License-Identifier: Apache-2.0
//! A differential pair laid as a pair: the two tracks side by side at one gap all the way, on one
//! layer at a time, changing layer only together, through a pair of vias.
//!
//! The pair is routed as one track as wide as both with the gap between them, a net of its own
//! for the time of the routing. Its ends stand just outside the parts at the pair's two ends,
//! where the pads lead straight out of the pin rows. The two tracks are then that track's centre
//! line moved out to either side by half the pair's pitch, a via pair where it changes layer,
//! and at each end a piece to the point out of the pad and on into the pad. Everything else on
//! the board stays as it is.

use crate::board::{Board, Keepout, NetClass, Track, Via};
use crate::geom::Pt;
use crate::route::RouteParams;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct PairReport {
    /// Laid: the two nets joined end to end, side by side.
    pub ok: bool,
    /// Why not, when it was not.
    pub why: Option<String>,
    pub tracks: usize,
    pub vias: usize,
    /// The router's notes for the pair's centre line, when it did not get through.
    pub failed: Vec<String>,
}

/// Lay `p` and `n` as a pair of tracks `w` wide, `gap` apart, with vias of `vd` and `drill`.
/// Their own copper, but for what is locked, must be taken up first. The new copper is added to
/// the board; nothing else changes.
pub fn route(board: &mut Board, p: usize, n: usize, (w, gap, vd, drill): (f64, f64, f64, f64), fence: &[Keepout], params: &RouteParams) -> PairReport {
    let mut rep = PairReport::default();
    let pads = board.abs_pads();
    let (pp, np): (Vec<_>, Vec<_>) = (pads.iter().filter(|a| a.net == p).collect(), pads.iter().filter(|a| a.net == n).collect());
    if pp.len() != 2 || np.len() != 2 {
        rep.why = Some(format!("a pair runs from one end to the other: {} has {} pad(s) and {} {}, two each are needed", board.net_name(p), pp.len(), board.net_name(n), np.len()));
        return rep;
    }
    // The ends: each pad of the one net with the nearer pad of the other.
    let other = |a: &crate::board::AbsPad| if a.shape.c.dist(np[0].shape.c) <= a.shape.c.dist(np[1].shape.c) { 0 } else { 1 };
    let (k0, k1) = (other(pp[0]), other(pp[1]));
    if k0 == k1 {
        rep.why = Some(format!("the pads of {} and {} do not stand two by two: no end of the pair can be told", board.net_name(p), board.net_name(n)));
        return rep;
    }
    let ends = [(pp[0], np[k0]), (pp[1], np[k1])];
    let class = board.class_of(p);
    // The vias of the pair stand as far apart as their copper and the clearance need, and no less
    // than the tracks.
    let pitch = w + gap;
    let via_pitch = pitch.max(vd + class.clearance);

    // The board for the routing: the pair in a net of its own.
    let mut t = board.clone();
    t.tracks.retain(|x| x.net != p && x.net != n);
    t.vias.retain(|x| x.net != p && x.net != n);
    let k = t.nets.len();
    t.nets.push("pcbcraft pair".into());
    t.classes.push(NetClass { name: format!("pair {}", class.name), clearance: class.clearance, track_width: pitch + w, via_dia: via_pitch + vd, via_drill: drill });
    t.net_class.resize(t.nets.len(), 0);
    t.net_class[k] = t.classes.len();
    // The class's rules of layers and vias hold for the centre line too.
    if let Some(l) = board.class_layers.iter().find(|(c, _)| *c == class.name).map(|x| x.1.clone()) {
        t.class_layers.push((format!("pair {}", class.name), l));
    }
    if board.no_vias(p) {
        t.class_no_vias.push(format!("pair {}", class.name));
    }
    // Each end starts outside its part: the pads lead straight out of the part, along their
    // length, to where the pair's centre line has room beside the part's other pins. There one
    // small pad of the pair net stands in for the two; the two real pads leave the routing board.
    let mut breakout: Vec<(Pt, Pt, Pt)> = Vec::new(); // the two points out of the pads, and the middle
    for (a, b) in &ends {
        let part = &board.parts[a.part];
        let body = part.abs_body();
        let along = |x: &crate::board::AbsPad| crate::geom::rot(if x.shape.hx >= x.shape.hy { Pt::new(1.0, 0.0) } else { Pt::new(0.0, 1.0) }, x.shape.rot);
        let mut out = along(a);
        let mid0 = (a.shape.c + b.shape.c) * 0.5;
        if (mid0 - body.center()).x * out.x + (mid0 - body.center()).y * out.y < 0.0 {
            out = out * -1.0;
        }
        let room = body.grow((pitch + w) / 2.0 + class.clearance);
        let mut d = 0.0;
        while d < 5.0 && room.contains(mid0 + out * d) {
            d += 0.05;
        }
        breakout.push((a.shape.c + out * d, b.shape.c + out * d, mid0 + out * d));
    }
    let local = |part: &crate::board::Part, q: Pt| crate::geom::rot(q - part.pos, -part.rot);
    for (e, (a, b)) in ends.iter().enumerate() {
        let part = &mut t.parts[a.part];
        let m = local(part, breakout[e].2);
        let pad = &mut part.pads[a.pad];
        pad.net = k;
        pad.pos = m;
        // As wide as the centre line: the router leads a track narrower than that out of the pad
        // through a neck, and the line is to start at the pad's middle. The breakout point has
        // room for it.
        pad.hx = (pitch + w) / 2.0;
        pad.hy = (pitch + w) / 2.0;
        pad.r = 0.0;
        // The other pad of the end leaves the board for the routing.
        let gone = &mut t.parts[b.part].pads[b.pad];
        gone.net = crate::board::NO_NET;
        gone.hx = 0.0005;
        gone.hy = 0.0005;
    }
    let (_, router) = crate::rework::link(&mut t, &[k], fence, params, &mut |_, _| true);
    if crate::drc::check(&t).unconnected.iter().any(|u| u.0 == k) {
        rep.why = Some("no room for the pair's centre line, as wide as both tracks and the gap".into());
        if let Some(r) = &router {
            rep.failed.extend(r.warnings.iter().cloned());
            for (_, links) in r.failed() {
                let walled = r.walled.iter().find(|x| x.0 == k).map_or(0, |x| x.1);
                rep.failed.push(if walled >= links { "fixed copper is in the way".into() } else { "other nets are in the way".into() });
            }
        }
        return rep;
    }

    // The centre line, end to end: the new tracks of the pair net.
    let key = |q: Pt| ((q.x * 1e4).round() as i64, (q.y * 1e4).round() as i64);
    let line: Vec<&Track> = t.tracks.iter().filter(|x| x.net == k).collect();
    let mut adj: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, x) in line.iter().enumerate() {
        adj.entry(key(x.a)).or_default().push(i);
        adj.entry(key(x.b)).or_default().push(i);
    }
    let via_at = |q: Pt| t.vias.iter().any(|v| v.net == k && key(v.pos) == key(q));
    // The ends of the line: points with one piece on them and no via there.
    let mut tips: Vec<Pt> = Vec::new();
    for x in &line {
        for q in [x.a, x.b] {
            let joined = adj[&key(q)].len();
            if joined == 1 && !tips.iter().any(|t| key(*t) == key(q)) {
                tips.push(q);
            }
        }
    }
    // A via with a track on one side only is an end too: the line went down to a pad there.
    if tips.len() != 2 {
        rep.why = Some(format!("the centre line came out with {} ends, not two: it branches; lay the pair by hand", tips.len()));
        return rep;
    }
    // Which tip is at which end.
    if tips[0].dist(breakout[0].2) > tips[1].dist(breakout[0].2) {
        tips.swap(0, 1);
    }
    // Walk the line from end 0: points, the layer of each piece, and where vias stand.
    let mut pts = vec![tips[0]];
    let mut layers: Vec<usize> = Vec::new();
    let mut used = vec![false; line.len()];
    let mut at = tips[0];
    while let Some(&i) = adj[&key(at)].iter().find(|&&i| !used[i]) {
        used[i] = true;
        let x = line[i];
        at = if key(x.a) == key(at) { x.b } else { x.a };
        pts.push(at);
        layers.push(x.layer);
        // Through a via: the line goes on from the same point on another layer.
        if key(at) == key(tips[1]) {
            break;
        }
    }
    if key(at) != key(tips[1]) || used.iter().any(|u| !u) {
        rep.why = Some("the centre line does not run as one line from end to end; lay the pair by hand".into());
        return rep;
    }
    // Pieces in line, one after the other, are one.
    let mut i = 1;
    while i + 1 < pts.len() {
        let (a, b, c) = (pts[i - 1], pts[i], pts[i + 1]);
        let cross = (b - a).x * (c - b).y - (b - a).y * (c - b).x;
        if layers[i - 1] == layers[i] && cross.abs() < 1e-9 && !via_at(b) {
            pts.remove(i);
            layers.remove(i);
        } else {
            i += 1;
        }
    }
    // A grid jog at either end, shorter than a twentieth of a millimetre, would turn the start
    // of the line around: the end point is joined to the point after it instead.
    while pts.len() > 2 && pts[0].dist(pts[1]) < 0.05 && layers[0] == layers[1] && !via_at(pts[1]) {
        pts.remove(1);
        layers.remove(0);
    }
    while pts.len() > 2 && pts[pts.len() - 1].dist(pts[pts.len() - 2]) < 0.05 && layers[layers.len() - 1] == layers[layers.len() - 2] && !via_at(pts[pts.len() - 2]) {
        pts.remove(pts.len() - 2);
        layers.pop();
    }
    let unit = |d: Pt| d * (1.0 / d.x.hypot(d.y).max(1e-12));
    let left = |d: Pt| Pt::new(-d.y, d.x);
    // Which side each net runs on: as its pad stands beside the start of the line. At the other
    // end it must stand on the same side, or the two would have to cross.
    let d0 = unit(pts[1] - pts[0]);
    let side_of = |q: Pt, o: Pt, d: Pt| (d.x * (q.y - o.y) - d.y * (q.x - o.x)).signum();
    let sp = side_of(breakout[0].0, pts[0], d0);
    let last = pts.len() - 1;
    let dl = unit(pts[last] - pts[last - 1]);
    if side_of(breakout[1].0, pts[last], dl) != sp {
        rep.why = Some(format!(
            "{} runs on the {} at one end and on the other side at the other: the pair would have to cross. Turn one end over (swap the pins in the schematic, or turn the part), or lay the crossing by hand",
            board.net_name(p),
            if sp > 0.0 { "left" } else { "right" }
        ));
        return rep;
    }
    // The offset of each corner: along the mean of the two normals, so that the tracks keep the
    // gap through the turn.
    let corner = |i: usize| -> (Pt, f64) {
        let before = if i > 0 { Some(left(unit(pts[i] - pts[i - 1]))) } else { None };
        let after = if i < last { Some(left(unit(pts[i + 1] - pts[i]))) } else { None };
        match (before, after) {
            (Some(a), Some(b)) => {
                let m = unit(a + b);
                (m, 1.0 / (m.x * a.x + m.y * a.y).max(0.3))
            }
            (Some(a), None) | (None, Some(a)) => (a, 1.0),
            (None, None) => (Pt::new(0.0, 1.0), 1.0),
        }
    };
    let s = pitch / 2.0;
    let nl = board.layers.len();
    let mut new_tracks: Vec<Track> = Vec::new();
    let mut new_vias: Vec<Via> = Vec::new();
    for (net, sign) in [(p, sp), (n, -sp)] {
        let off = |i: usize| {
            let (m, f) = corner(i);
            pts[i] + m * (sign * s * f)
        };
        for i in 0..last {
            new_tracks.push(Track { a: off(i), b: off(i + 1), width: w, layer: layers[i], net, locked: false });
            // A change of layer: a via for each net, side by side across the line.
            if i + 1 < last && layers[i + 1] != layers[i] {
                let (m, _) = corner(i + 1);
                let v = pts[i + 1] + m * (sign * via_pitch / 2.0);
                new_vias.push(Via { pos: v, dia: vd, drill, net, span: None, locked: false });
                if v.dist(off(i + 1)) > 1e-6 {
                    for l in [layers[i], layers[i + 1]] {
                        new_tracks.push(Track { a: off(i + 1), b: v, width: w, layer: l, net, locked: false });
                    }
                }
            }
        }
        // Into the pads at both ends, on the layer the line has there: to the point out of the
        // pad, and on into it.
        let pad_of = |e: usize| if net == p { (ends[e].0, breakout[e].0) } else { (ends[e].1, breakout[e].1) };
        for (e, i, l) in [(0, 0, layers[0]), (1, last, layers[last - 1])] {
            let (pad, out) = pad_of(e);
            let pl = if pad.layers & (1 << l) != 0 { l } else { (0..nl).find(|x| pad.layers & (1 << x) != 0).unwrap_or(l) };
            if pl != l {
                // The pad is on another layer: a via down to it at the end of the line.
                new_vias.push(Via { pos: off(i), dia: vd, drill, net, span: None, locked: false });
            }
            let narrow = w.min(2.0 * pad.shape.hx.min(pad.shape.hy));
            for (a, b, width) in [(off(i), out, w), (out, pad.shape.c, narrow)] {
                if a.dist(b) > 1e-6 {
                    new_tracks.push(Track { a, b, width, layer: pl, net, locked: false });
                }
            }
        }
    }
    rep.tracks = new_tracks.len();
    rep.vias = new_vias.len();
    board.tracks.extend(new_tracks);
    board.vias.extend(new_vias);
    rep.ok = true;
    rep
}
