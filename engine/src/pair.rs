// SPDX-License-Identifier: Apache-2.0
//! A differential pair laid as a pair: the two tracks side by side at one gap all the way, on one
//! layer at a time, changing layer only together, through a pair of vias.
//!
//! The pair is routed as one track as wide as both with the gap between them, a net of its own
//! for the time of the routing. Its ends stand just outside the parts at the pair's two ends,
//! where the pads lead straight out of the pin rows. The two tracks are then that track's centre
//! line moved out to either side by half the pair's pitch, a via pair where it changes layer,
//! and at each end a piece to the point out of the pad and on into the pad. An end whose two pins
//! stand apart (a jack with them in two rows), or two balls of a ball field, is a fan-out: the pair ends at the part's front, and
//! each line is routed from there to its pin as any net is, at the pair's width and vias; out of a
//! ball field between the balls, the room for the other balls' vias kept. Everything else on the
//! board stays as it is.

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
    /// Of nets with more than two pads: the pads the pair runs between, and the other pads,
    /// joined to it afterwards by plain tracks (PCB-466).
    pub ends: Option<String>,
    pub joined: Vec<String>,
}

/// Lay `p` and `n` as a pair of tracks `w` wide, `gap` apart, with vias of `vd` and `drill`.
/// Their own copper, but for what is locked, must be taken up first. The new copper is added to
/// the board; nothing else changes.
pub fn route(board: &mut Board, p: usize, n: usize, size: (f64, f64, f64, f64), fence: &[Keepout], params: &RouteParams) -> PairReport {
    let pads = board.abs_pads();
    let (pp, np): (Vec<_>, Vec<_>) = (pads.iter().filter(|a| a.net == p).collect(), pads.iter().filter(|a| a.net == n).collect());
    if pp.len() <= 2 && np.len() <= 2 {
        return route_two(board, p, n, size, fence, params);
    }
    // More pads than two (PCB-466): a terminating resistor, a probe. The pair runs between the
    // two parts that have a pad of each and the most pins, the chips; the other pads are joined
    // to it afterwards by plain tracks, the pair held.
    let mut couples: Vec<(usize, usize, usize)> = Vec::new(); // (part, pad of p, pad of n)
    for a in &pp {
        if let Some(b) = np.iter().filter(|b| b.part == a.part).min_by(|x, y| x.shape.c.dist(a.shape.c).total_cmp(&y.shape.c.dist(a.shape.c))) {
            if !couples.iter().any(|c| c.0 == a.part) {
                couples.push((a.part, a.pad, b.pad));
            }
        }
    }
    couples.sort_by_key(|c| std::cmp::Reverse(board.parts[c.0].pads.len()));
    if couples.len() < 2 {
        return PairReport {
            why: Some(format!(
                "a pair runs from one end to the other: {} has {} pad(s) and {} {}, and no two parts have a pad of each to be its ends",
                board.net_name(p),
                pp.len(),
                board.net_name(n),
                np.len()
            )),
            ..Default::default()
        };
    }
    let ends = [couples[0], couples[1]];
    let is_end = |q: usize, d: usize| ends.iter().any(|e| e.0 == q && (e.1 == d || e.2 == d));
    // The other pads out of the two nets while the pair is laid: copper of no net to keep clear of.
    let others: Vec<(usize, usize, usize)> = pp.iter().chain(np.iter()).filter(|a| !is_end(a.part, a.pad)).map(|a| (a.part, a.pad, a.net)).collect();
    for &(q, d, _) in &others {
        board.parts[q].pads[d].net = 0;
    }
    let mut rep = route_two(board, p, n, size, fence, params);
    for &(q, d, net) in &others {
        board.parts[q].pads[d].net = net;
    }
    if !rep.ok {
        return rep;
    }
    let held: Vec<usize> = (0..board.tracks.len()).filter(|&i| (board.tracks[i].net == p || board.tracks[i].net == n) && !board.tracks[i].locked).collect();
    let held_v: Vec<usize> = (0..board.vias.len()).filter(|&i| (board.vias[i].net == p || board.vias[i].net == n) && !board.vias[i].locked).collect();
    held.iter().for_each(|&i| board.tracks[i].locked = true);
    held_v.iter().for_each(|&i| board.vias[i].locked = true);
    let (t0, v0) = (board.tracks.len(), board.vias.len());
    let _ = crate::rework::link(board, &[p, n], fence, params, &mut |_, _| true);
    held.iter().for_each(|&i| board.tracks[i].locked = false);
    held_v.iter().for_each(|&i| board.vias[i].locked = false);
    rep.tracks += board.tracks.len().saturating_sub(t0);
    rep.vias += board.vias.len().saturating_sub(v0);
    let name = |q: usize, d: usize| format!("{}.{}", board.parts[q].refdes, board.parts[q].pads[d].name);
    rep.ends = Some([name(ends[0].0, ends[0].1), name(ends[1].0, ends[1].1)].join(" … "));
    rep.joined = others.iter().map(|&(q, d, _)| name(q, d)).collect();
    rep
}

/// [`route`] for two nets of two pads each.
fn route_two(board: &mut Board, p: usize, n: usize, (w, gap, vd, drill): (f64, f64, f64, f64), fence: &[Keepout], params: &RouteParams) -> PairReport {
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
    let mut outs: Vec<Pt> = Vec::new(); // the way out of the pads at each end
    let mids = [(ends[0].0.shape.c + ends[0].1.shape.c) * 0.5, (ends[1].0.shape.c + ends[1].1.shape.c) * 0.5];
    // An end whose two pads stand far apart (a jack with its pins in two rows, another pin between
    // them) is not led into side by side: the pair comes to the front of the part, and from there
    // each line goes its own way to its pin (a fan-out), routed as any net is.
    // Two balls of a ball field are a fan-out too, side by side or not: led straight out they
    // would run along the rows, through the balls on their layer and under them on the others
    // (PCB-443).
    let ball = |x: &crate::board::AbsPad| crate::link::fine_ball(board, x.part, x.pad, params.fanout_pitch);
    let split: Vec<bool> = ends.iter().map(|(a, b)| a.shape.c.dist(b.shape.c) > 3.0 * pitch || (ball(a) && ball(b))).collect();
    for (e, (a, b)) in ends.iter().enumerate() {
        let part = &board.parts[a.part];
        let body = part.abs_body();
        let mid0 = mids[e];
        let out = if split[e] {
            // Out of the part on the side the pair comes from, square to the board's axes.
            let to = mids[1 - e] - mid0;
            if to.x.abs() >= to.y.abs() { Pt::new(to.x.signum(), 0.0) } else { Pt::new(0.0, to.y.signum()) }
        } else {
            // Out of the two pads square to the line between them, so that the two leads cannot
            // cross (a square pad has no length to go by). Away from the part's body; where the
            // pads stand at its middle, towards the pair's other end.
            let across = b.shape.c - a.shape.c;
            let mut out = Pt::new(-across.y, across.x) * (1.0 / across.x.hypot(across.y).max(1e-12));
            let from_body = (mid0 - body.center()).x * out.x + (mid0 - body.center()).y * out.y;
            let to_far = (mids[1 - e] - mid0).x * out.x + (mids[1 - e] - mid0).y * out.y;
            if if from_body.abs() > 0.05 { from_body < 0.0 } else { to_far < 0.0 } {
                out = out * -1.0;
            }
            out
        };
        let room = body.grow((pitch + w) / 2.0 + class.clearance);
        let clear_of = |dir: Pt| {
            let mut d = 0.0;
            while d < 20.0 && room.contains(mid0 + dir * d) {
                d += 0.05;
            }
            d
        };
        let mut d = clear_of(out);
        let mut at = mid0 + out * d;
        let mut out = out;
        // Out of a ball field the pair starts where the board has room for its centre line: the
        // point straight out may be taken by another pair that left the part before it (PCB-474).
        // Then farther out, or aside along the part's side, or out of another side.
        if split[e] {
            let r = (pitch + w) / 2.0 + class.clearance;
            let on = a.layers;
            let free = |q: Pt| {
                board.tracks.iter().all(|x| x.net == p || x.net == n || on & (1 << x.layer) == 0 || crate::geom::dist_pt_seg(q, x.a, x.b) >= r + x.width / 2.0)
                    && board.vias.iter().all(|v| v.net == p || v.net == n || q.dist(v.pos) >= r + v.dia / 2.0)
                    && pads.iter().all(|x| x.net == p || x.net == n || x.layers & on == 0 || x.shape.sdf(q) >= r)
                    // Nor in a fence of the run: an --avoid box, a strip held for a corridor.
                    && fence.iter().filter(|k| k.no_tracks && k.layers & on != 0).all(|k| {
                        let m = k.poly.len();
                        !crate::geom::point_in_poly(q, &k.poly) && (0..m).all(|i| crate::geom::dist_pt_seg(q, k.poly[i], k.poly[(i + 1) % m]) >= r)
                    })
            };
            if !free(at) {
                let to = mids[1 - e] - mid0;
                let mut dirs = vec![out, Pt::new(-out.y, out.x), Pt::new(out.y, -out.x), out * -1.0];
                dirs.sort_by(|x, y| (y.x * to.x + y.y * to.y).total_cmp(&(x.x * to.x + x.y * to.y)));
                let mut best: Option<(f64, Pt, Pt, f64)> = None;
                for dir in dirs {
                    let d0 = clear_of(dir);
                    let side = Pt::new(-dir.y, dir.x);
                    // The farther round, the dearer: a side away from the other end costs more.
                    let turn = 1.0 - (dir.x * to.x + dir.y * to.y) / to.len().max(1e-9);
                    for i in 0..30 {
                        let ahead = i as f64 * 0.1;
                        for j in 0..21 {
                            let aside = (j as f64 / 2.0).ceil() * 0.2 * if j % 2 == 0 { 1.0 } else { -1.0 };
                            let q = mid0 + dir * (d0 + ahead) + side * aside;
                            // Aside away from the other end costs twice: the pair would have to come back.
                            let away = if (side.x * to.x + side.y * to.y) * aside < 0.0 { aside.abs() } else { 0.0 };
                            let cost = ahead + aside.abs() + away + 3.0 * turn;
                            if best.as_ref().is_some_and(|b| b.0 <= cost) {
                                continue;
                            }
                            if !room.contains(q) && free(q) {
                                best = Some((cost, q, dir, d0 + ahead));
                            }
                        }
                    }
                }
                if let Some((_, q, dir, dd)) = best {
                    (at, out, d) = (q, dir, dd);
                }
            }
        }
        if split[e] {
            // Where the two lines part: each on the side its pin is.
            let side = Pt::new(-out.y, out.x);
            let sp = if (a.shape.c - at).x * side.x + (a.shape.c - at).y * side.y >= 0.0 { 1.0 } else { -1.0 };
            breakout.push((at + side * (sp * pitch / 2.0), at - side * (sp * pitch / 2.0), at));
        } else {
            breakout.push((a.shape.c + out * d, b.shape.c + out * d, at));
        }
        outs.push(out);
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
    let side_of = |q: Pt, o: Pt, d: Pt| (d.x * (q.y - o.y) - d.y * (q.x - o.x)).signum();
    // A micrometre more than the gap: the corners and the file's rounding must not bring the two
    // tracks nearer than the gap that was asked (0.189 where 0.19 is checked).
    let s = pitch / 2.0 + 0.0005;
    let nl = board.layers.len();
    // The two tracks along a centre line, with the vias and the leads into the pads; or why not.
    let lay = |pts: &[Pt], layers: &[usize]| -> Result<(Vec<Track>, Vec<Via>), String> {
        // Which side each net runs on: as its pad stands beside the start of the line. At the
        // other end it must stand on the same side, or the two would have to cross.
        // An end that fans out (its pins far apart, a ball field) takes the two lines to their
        // pins on their own, through vias, so they may cross there: the side is the other end's,
        // and two such ends need none (PCB-467).
        let last = pts.len() - 1;
        let sp = if split[0] && !split[1] { side_of(breakout[1].0, pts[last], unit(pts[last] - pts[last - 1])) } else { side_of(breakout[0].0, pts[0], unit(pts[1] - pts[0])) };
        if !split[0] && !split[1] && side_of(breakout[1].0, pts[last], unit(pts[last] - pts[last - 1])) != sp {
            return Err(format!(
                "{} runs on the {} at one end and on the other side at the other: the pair would have to cross. Turn one end over (swap the pins in the schematic, or turn the part), or lay the crossing by hand",
                board.net_name(p),
                if sp > 0.0 { "left" } else { "right" }
            ));
        }
        // The offset of each corner: along the mean of the two normals, so that the tracks keep
        // the gap through the turn.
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
        // Where the line changes layer at a turn, the two vias side by side along the turn's mean
        // normal may stand too near the other net's track leaving the turn (PCB-474): across the
        // leg before or after it, or a little farther apart, whichever first keeps the clearance
        // of both vias from the other line and its lead into its via.
        let lane = |sign: f64, j: usize| {
            let (m, f) = corner(j);
            pts[j] + m * (sign * s * f)
        };
        let reach = vd / 2.0 + w / 2.0 + class.clearance;
        // Nor too near the copper of other nets: a via goes through every layer.
        let clear_of_others = |v: Pt| {
            let r = vd / 2.0 + class.clearance;
            board.tracks.iter().all(|x| x.net == p || x.net == n || crate::geom::dist_pt_seg(v, x.a, x.b) >= r + x.width / 2.0 - 1e-6)
                && board.vias.iter().all(|x| x.net == p || x.net == n || v.dist(x.pos) >= r + x.dia / 2.0 - 1e-6)
                && pads.iter().all(|x| x.net == p || x.net == n || x.shape.sdf(v) >= r - 1e-6)
        };
        let mut vias_at: HashMap<usize, (Pt, f64)> = HashMap::new();
        for c in 1..last {
            if layers[c] == layers[c - 1] {
                continue;
            }
            let (m, _) = corner(c);
            let choices = [m, left(unit(pts[c] - pts[c - 1])), left(unit(pts[c + 1] - pts[c]))];
            let clear = |dir: Pt, half: f64| -> bool {
                [(sp, -sp), (-sp, sp)].iter().all(|&(mine, other)| {
                    let v = pts[c] + dir * (mine * half);
                    let ov = pts[c] + dir * (other * half);
                    let lead = (lane(other, c), ov);
                    (0..last).all(|j| crate::geom::dist_pt_seg(v, lane(other, j), lane(other, j + 1)) >= reach - 1e-6) && crate::geom::dist_pt_seg(v, lead.0, lead.1) >= reach - 1e-6 && clear_of_others(v)
                })
            };
            let pick = [1.0, 1.25, 1.5].iter().flat_map(|k| choices.iter().map(move |d| (*d, via_pitch / 2.0 * k))).find(|&(d, h)| clear(d, h));
            match pick {
                Some(x) => {
                    vias_at.insert(c, x);
                }
                None => return Err(format!("the vias where the pair changes layer at ({:.2}, {:.2}) come too near the other line or other nets' copper at that turn: lay it there by hand", pts[c].x, pts[c].y)),
            }
        }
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
                    let (m, half) = vias_at[&(i + 1)];
                    let v = pts[i + 1] + m * (sign * half);
                    new_vias.push(Via { pos: v, dia: vd, drill, net, span: None, locked: false });
                    if v.dist(off(i + 1)) > 1e-6 {
                        for l in [layers[i], layers[i + 1]] {
                            new_tracks.push(Track { a: off(i + 1), b: v, width: w, layer: l, net, locked: false });
                        }
                    }
                }
            }
            // Into the pads at both ends, on the layer the line has there: to the point out of
            // the pad, and on into it.
            let pad_of = |e: usize| if net == p { (ends[e].0, breakout[e].0) } else { (ends[e].1, breakout[e].1) };
            for (e, i, l) in [(0, 0, layers[0]), (1, last, layers[last - 1])] {
                if split[e] {
                    continue; // the fan-out is routed after
                }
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
        Ok((new_tracks, new_vias))
    };
    // Do the two keep the gap from each other and from the other's pads?
    let apart = |tracks: &[Track]| {
        let (tp, tn): (Vec<&Track>, Vec<&Track>) = tracks.iter().partition(|x| x.net == p);
        let tracks_ok = tp.iter().all(|a| tn.iter().all(|b| a.layer != b.layer || crate::geom::dist_seg_seg(a.a, a.b, b.a, b.b) - (a.width + b.width) / 2.0 >= gap - 1e-6));
        let pads_ok = ends.iter().all(|(pa, na)| {
            tp.iter().all(|x| na.layers & (1 << x.layer) == 0 || na.shape.dist_seg(x.a, x.b) - x.width / 2.0 >= class.clearance - 1e-6)
                && tn.iter().all(|x| pa.layers & (1 << x.layer) == 0 || pa.shape.dist_seg(x.a, x.b) - x.width / 2.0 >= class.clearance - 1e-6)
        });
        tracks_ok && pads_ok
    };
    // A jog of the grid at either end, shorter than half the pitch, turns into a zigzag of acute
    // corners when the line is moved out to the sides, and its direction can put a pad on the
    // wrong side of the line. The line is tried without it at both ends, at one, at none: the
    // first whose two tracks keep their gap is laid, the leads into the pads going from where it
    // then ends.
    let trim = |front: bool, back: bool| {
        let (mut q, mut l) = (pts.clone(), layers.clone());
        while front && q.len() > 2 && q[0].dist(q[1]) < pitch / 2.0 && l[0] == l[1] && !via_at(q[1]) {
            q.remove(0);
            l.remove(0);
        }
        while back && q.len() > 2 && q[q.len() - 1].dist(q[q.len() - 2]) < pitch / 2.0 && l[l.len() - 1] == l[l.len() - 2] && !via_at(q[q.len() - 2]) {
            q.pop();
            l.pop();
        }
        (q, l)
    };
    // The best end: the line comes straight out of the pads to the middle between them, then
    // over to where the router's line runs in a step of 45 degrees, wherever the grid put it.
    // Leading out of the pads square, the two tracks cannot come nearer than their pitch.
    let square = |q: &mut Vec<Pt>, l: &mut Vec<usize>, mid: Pt, out: Pt| -> bool {
        while q.len() > 2 && q[0].dist(q[1]) < pitch / 2.0 && l[0] == l[1] && !via_at(q[1]) {
            q.remove(0);
            l.remove(0);
        }
        let (a, b) = (q[0], q[1]);
        let d = unit(b - a);
        if d.x * out.x + d.y * out.y < 0.999 {
            return false;
        }
        let across = left(out);
        let shift = (mid - a).x * across.x + (mid - a).y * across.y;
        let tm = (mid - a).x * out.x + (mid - a).y * out.y;
        let (t2, t1) = (tm + pitch, tm + pitch + shift.abs());
        if t1 > a.dist(b) - 1e-6 {
            return false;
        }
        let (j1, j2) = (a + out * t1, a + out * t2 + across * shift);
        let mut head = vec![mid];
        if shift.abs() > 1e-6 {
            head.extend([j2, j1]);
        } else if tm.abs() > 1e-6 {
            head.push(a + out * t2);
        }
        let n = head.len();
        q.splice(0..1, head);
        l.splice(0..0, std::iter::repeat_n(l[0], n - 1));
        true
    };
    let squared = {
        let (mut q, mut l) = (pts.clone(), layers.clone());
        let front = square(&mut q, &mut l, breakout[0].2, outs[0]);
        q.reverse();
        l.reverse();
        let back = square(&mut q, &mut l, breakout[1].2, outs[1]);
        q.reverse();
        l.reverse();
        (front && back).then_some((q, l))
    };
    let mut laid = Err(String::new());
    if let Some((q, l)) = &squared {
        if let Ok(x) = lay(q, l) {
            if apart(&x.0) {
                laid = Ok(x);
            }
        }
    }
    if laid.is_err() {
        for (front, back) in [(true, true), (true, false), (false, true), (false, false)] {
            let (q, l) = trim(front, back);
            if (front || back) && q.len() == pts.len() {
                continue;
            }
            match lay(&q, &l) {
                Ok(x) if apart(&x.0) => {
                    laid = Ok(x);
                    break;
                }
                Ok(x) if !front && !back && laid.is_err() => laid = Ok(x),
                Err(why) if !front && !back && laid.is_err() => laid = Err(why),
                _ => {}
            }
        }
    }
    let (new_tracks, new_vias) = match laid {
        Ok(x) => x,
        Err(why) => {
            rep.why = Some(why);
            return rep;
        }
    };
    rep.tracks = new_tracks.len();
    rep.vias = new_vias.len();
    let before = (board.tracks.clone(), board.vias.clone());
    let faults_of = |b: &Board| -> Vec<String> { crate::drc::check(b).violations.iter().filter(|v| crate::drc::is_fault(v.kind) && [v.nets.0, v.nets.1].iter().any(|&x| x == p || x == n)).map(|v| v.what.clone()).collect() };
    let faults_before = faults_of(board);
    let (t0, v0) = (board.tracks.len(), board.vias.len());
    board.tracks.extend(new_tracks);
    board.vias.extend(new_vias);
    if split.iter().any(|x| *x) {
        // The fan-out: from where the pair ends, each line to its pin, the pair itself held.
        let held: Vec<usize> = (t0..board.tracks.len()).filter(|&i| !board.tracks[i].locked).collect();
        let held_v: Vec<usize> = (v0..board.vias.len()).filter(|&i| !board.vias[i].locked).collect();
        held.iter().for_each(|&i| board.tracks[i].locked = true);
        held_v.iter().for_each(|&i| board.vias[i].locked = true);
        // Out of a ball field the lines go between the balls, not under them: every other ball
        // there that has no way out yet keeps the room for a via in it on the layers below
        // (PCB-443). A line led straight under the rows would take that room from the
        // neighbours, and their nets would find themselves walled in.
        let mut fence = fence.to_vec();
        fence.extend(via_sites(board, &ends.iter().enumerate().filter(|(e, _)| split[*e]).flat_map(|(_, (a, b))| [a.part, b.part]).collect::<Vec<_>>(), &[p, n], vd, class.clearance, params.fanout_pitch));
        // The lines of the fan-out are the pair's: its width and its vias, not the class's.
        let classes_before = (board.classes.clone(), board.net_class.clone(), board.class_layers.clone(), board.class_no_vias.clone());
        board.classes.push(NetClass { name: format!("pair {}", class.name), clearance: class.clearance, track_width: w, via_dia: vd, via_drill: drill });
        let own = board.classes.len();
        if board.net_class.len() <= p.max(n) {
            board.net_class.resize(p.max(n) + 1, 0);
        }
        (board.net_class[p], board.net_class[n]) = (own, own);
        if let Some(l) = board.class_layers.iter().find(|(c, _)| *c == class.name).map(|x| x.1.clone()) {
            board.class_layers.push((format!("pair {}", class.name), l));
        }
        if board.no_vias(p) {
            board.class_no_vias.push(format!("pair {}", class.name));
        }
        // One end at a time, the pad of each line at the other end standing in meanwhile as a
        // speck at the pair's end on this side: each line goes from its pin to the pair, not past
        // it to the pin at the far end, which would leave the pair side by side leading nowhere.
        let laid: Vec<Track> = board.tracks[t0..].to_vec();
        for e in (0..2).filter(|&e| split[e]) {
            let far = [ends[1 - e].0, ends[1 - e].1];
            let was: Vec<crate::board::Pad> = far.iter().map(|x| board.parts[x.part].pads[x.pad].clone()).collect();
            for (x, net) in far.into_iter().zip([p, n]) {
                // The end of this line's copper nearest to where the pair ends on this side.
                let Some((tip, layer)) = laid.iter().filter(|t| t.net == net).flat_map(|t| [(t.a, t.layer), (t.b, t.layer)]).min_by(|u, v| u.0.dist(breakout[e].2).total_cmp(&v.0.dist(breakout[e].2))) else { continue };
                let part = &mut board.parts[x.part];
                let at = crate::geom::rot(tip - part.pos, -part.rot);
                let pad = &mut part.pads[x.pad];
                (pad.pos, pad.hx, pad.hy, pad.r, pad.kind, pad.layers) = (at, w / 4.0, w / 4.0, 0.0, crate::board::PadKind::Smd, 1 << layer);
            }
            let _ = crate::rework::link(board, &[p, n], &fence, params, &mut |_, _| true);
            for (x, pad) in far.into_iter().zip(was) {
                board.parts[x.part].pads[x.pad] = pad;
            }
        }
        (board.classes, board.net_class, board.class_layers, board.class_no_vias) = classes_before;
        held.iter().for_each(|&i| board.tracks[i].locked = false);
        held_v.iter().for_each(|&i| board.vias[i].locked = false);
        // Where a line of the fan-out met the pair's end part-way, the bit beyond leads nowhere.
        crate::drc::drop_dangling(board, &[p, n]);
        let open: Vec<String> = crate::drc::check(board).unconnected.iter().filter(|u| u.0 == p || u.0 == n).map(|u| board.net_name(u.0).to_string()).collect();
        if !open.is_empty() {
            (board.tracks, board.vias) = before;
            rep.why = Some(format!(
                "the pair came side by side to the front of the part whose pins stand apart, but {} found no way from there to its pin: lay the fan-out by hand, or make room between the pins",
                open.join(" and ")
            ));
            return rep;
        }
        rep.tracks = board.tracks.len() - t0;
        rep.vias = board.vias.len() - v0;
    }
    // Laid with a fault of its own (a lead into a pad over the other line's, a via of one too
    // near the other) it is not laid: the board keeps what it had.
    let new: Vec<String> = faults_of(board).into_iter().filter(|f| !faults_before.contains(f)).collect();
    if !new.is_empty() {
        (board.tracks, board.vias) = before;
        rep.why = Some(format!("the pair came out with a fault of its own: {}; lay it by hand there", new.iter().take(3).cloned().collect::<Vec<_>>().join("; ")));
        return rep;
    }
    rep.ok = true;
    rep
}

/// Keep-outs for tracks and vias where the balls of `parts` that have no copper of their own yet
/// would take a via `vd` wide: a disc at each ball's middle, the via with its clearance, on the
/// layers the ball is not on. Balls of `skip`'s nets, and balls of parts that are no ball field,
/// keep none.
fn via_sites(b: &Board, parts: &[usize], skip: &[usize], vd: f64, clearance: f64, fanout_pitch: f64) -> Vec<Keepout> {
    let mut out = Vec::new();
    let all = b.all_layers();
    let r = vd / 2.0 + clearance;
    for ap in b.abs_pads() {
        if !parts.contains(&ap.part) || skip.contains(&ap.net) || ap.net == crate::board::NO_NET || !crate::link::fine_ball(b, ap.part, ap.pad, fanout_pitch) {
            continue;
        }
        let c = ap.shape.c;
        let touched = b.tracks.iter().any(|t| t.net == ap.net && (ap.shape.sdf(t.a) <= 0.0 || ap.shape.sdf(t.b) <= 0.0)) || b.vias.iter().any(|v| v.net == ap.net && ap.shape.sdf(v.pos) <= 0.0);
        if touched {
            continue;
        }
        let poly: Vec<Pt> = (0..8).map(|k| {
            let a = std::f64::consts::PI * (2.0 * k as f64 + 1.0) / 8.0;
            // The octagon round the disc, so that the whole disc is kept.
            c + Pt::new(a.cos(), a.sin()) * (r / (std::f64::consts::PI / 8.0).cos())
        }).collect();
        out.push(Keepout { poly, layers: all & !ap.layers, no_tracks: true, no_vias: true, no_pour: false, no_parts: false });
    }
    out
}
