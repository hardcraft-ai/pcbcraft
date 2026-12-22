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

use crate::around::{Around, Piece};
use crate::board::{AbsPad, Board, Keepout, NetClass, Track, Via};
use crate::geom::Pt;
use crate::route::RouteParams;
use std::collections::{HashMap, HashSet};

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
    let is_end = |q: usize, d: usize| ends.iter().any(|e| e.0 == q && (same_pin(board, q, d, e.1) || same_pin(board, q, d, e.2)));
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
    // rework::link holds the pair's own copper while it joins the rest.
    let (t0, v0) = (board.tracks.len(), board.vias.len());
    let _ = crate::rework::link(board, &[p, n], fence, params, &mut |_, _| true);
    rep.tracks += board.tracks.len().saturating_sub(t0);
    rep.vias += board.vias.len().saturating_sub(v0);
    let name = |q: usize, d: usize| format!("{}.{}", board.parts[q].refdes, board.parts[q].pads[d].name);
    rep.ends = Some([name(ends[0].0, ends[0].1), name(ends[1].0, ends[1].1)].join(" … "));
    rep.joined = others.iter().map(|&(q, d, _)| name(q, d)).collect();
    rep
}

/// Lay `pairs` as pairs and the other `nets` as any net, routed together (PCB-486): each pair
/// as one track as wide as both its lines and the gap, the router giving way between it and the
/// rest as between any nets, and then the two lines out of its centre line. A pair that is not
/// laid so is routed after as two nets of their own, and the report says why. The copper of the
/// pairs is taken up first, but for what is locked. The router's report, of the other nets and
/// of the pairs' centre lines, comes with the pairs'.
pub fn route_among(board: &mut Board, pairs: &[(usize, usize, (f64, f64, f64, f64))], nets: &[usize], fence: &[Keepout], params: &RouteParams) -> (Vec<PairReport>, Option<crate::route::Router>) {
    // Two ways of planning (PCB-486): the pairs start at their parts' fronts and their
    // fan-outs take their turn among the other nets; or, on a dense board, the pairs start
    // in an empty stretch of a ball field where there is one and the fan-outs go first. The
    // second is tried only when the first leaves something open, and the better kept: fewer
    // nets open, then more pairs laid as pairs.
    let forced = std::env::var("PCBCRAFT_PAIRS_PLAN").ok();
    if let Some(f) = &forced {
        return route_among_with(board, pairs, nets, fence, params, f == "dense");
    }
    let start = board.clone();
    let (reps, router) = route_among_with(board, pairs, nets, fence, params, false);
    let score = |b: &Board, reps: &[PairReport]| {
        let open = crate::drc::check(b).unconnected.iter().filter(|u| u.1 > 0 && nets.contains(&u.0)).count();
        (open, pairs.len() - reps.iter().filter(|r| r.why.is_none()).count())
    };
    let first = score(board, &reps);
    // Only a pair without room for its centre line or its fan-out is helped by the second.
    let crowded = reps.iter().filter_map(|r| r.why.as_deref()).any(|w| w.starts_with("no room for the pair's centre line") || w.contains("found no way from there to its pin"));
    if !crowded {
        return (reps, router);
    }
    let mut other = start;
    let (reps2, router2) = route_among_with(&mut other, pairs, nets, fence, params, true);
    let second = score(&other, &reps2);
    if std::env::var_os("PCBCRAFT_PAIRS_DEBUG").is_some() {
        eprintln!("pairs plan: open/not paired {first:?} at the fronts, {second:?} dense");
    }
    if second < first {
        *board = other;
        return (reps2, router2);
    }
    (reps, router)
}

/// Whether pad `d` of part `q` is pad `e` or more copper of the same pin: a footprint that draws
/// a ball's dogbone and its via has pads of the same name, or nameless ones of the same net beside
/// it. That copper is the pin's own, no end of the pair beyond it.
fn same_pin(board: &Board, q: usize, d: usize, e: usize) -> bool {
    let (x, y) = (&board.parts[q].pads[d], &board.parts[q].pads[e]);
    d == e || x.net == y.net && (!x.name.is_empty() && x.name == y.name || x.name.is_empty() && x.pos.dist(y.pos) < 1.0)
}

fn route_among_with(board: &mut Board, pairs: &[(usize, usize, (f64, f64, f64, f64))], nets: &[usize], fence: &[Keepout], params: &RouteParams, dense: bool) -> (Vec<PairReport>, Option<crate::route::Router>) {
    let mine: Vec<usize> = pairs.iter().flat_map(|x| [x.0, x.1]).collect();
    board.tracks.retain(|t| t.locked || !mine.contains(&t.net));
    board.vias.retain(|v| v.locked || !mine.contains(&v.net));
    let mut reps: Vec<PairReport> = vec![PairReport::default(); pairs.len()];
    // The pads of a pair's nets beyond its two ends (a terminating resistor) are out of its nets
    // while it is laid, as in [`route`]: joined to it after by plain tracks.
    let mut beyond: Vec<Vec<(usize, usize, usize)>> = vec![Vec::new(); pairs.len()];
    let all = board.abs_pads();
    for (i, &(p, n, _)) in pairs.iter().enumerate() {
        let (pp, np): (Vec<_>, Vec<_>) = (all.iter().filter(|a| a.net == p).collect(), all.iter().filter(|a| a.net == n).collect());
        if pp.len() <= 2 && np.len() <= 2 {
            continue;
        }
        let mut couples: Vec<(usize, usize, usize)> = Vec::new();
        for a in &pp {
            if let Some(b) = np.iter().filter(|b| b.part == a.part).min_by(|x, y| x.shape.c.dist(a.shape.c).total_cmp(&y.shape.c.dist(a.shape.c))) {
                if !couples.iter().any(|c| c.0 == a.part) {
                    couples.push((a.part, a.pad, b.pad));
                }
            }
        }
        couples.sort_by_key(|c| std::cmp::Reverse(board.parts[c.0].pads.len()));
        if couples.len() < 2 {
            continue;
        }
        let ends = [couples[0], couples[1]];
        let is_end = |q: usize, d: usize| ends.iter().any(|e| e.0 == q && (same_pin(board, q, d, e.1) || same_pin(board, q, d, e.2)));
        beyond[i] = pp.iter().chain(np.iter()).filter(|a| !is_end(a.part, a.pad)).map(|a| (a.part, a.pad, a.net)).collect();
    }
    for &(q, d, _) in beyond.iter().flatten() {
        board.parts[q].pads[d].net = 0;
    }
    let pads = board.abs_pads();
    let mut ready: Vec<(usize, Pair, [End; 2])> = Vec::new();
    for (i, &(p, n, size)) in pairs.iter().enumerate() {
        // Each starts out of a ball field clear of where the pairs before it start.
        let taken: Vec<(Pt, f64)> = ready.iter().flat_map(|(_, q, ends)| ends.iter().map(move |e| (e.breakout.2, (q.pitch + q.w) / 2.0 + q.class.clearance))).collect();
        match begin(board, &pads, p, n, size, fence, params, taken, dense) {
            Ok((pair, ends)) => {
                if std::env::var_os("PCBCRAFT_PAIRS_DEBUG").is_some() {
                    for (e, end) in ends.iter().enumerate() {
                        let m = end.breakout.2;
                        eprintln!("pair {}: end {e} at {} starts at {:.2},{:.2} out {:.0},{:.0} split {}", board.net_name(p), board.parts[end.pads.0.part].refdes, m.x, m.y, end.out.x, end.out.y, end.split);
                    }
                }
                ready.push((i, pair, ends))
            }
            Err(why) => reps[i].why = Some(why),
        }
    }
    // Out of a ball field each pair's two lines take a way laid as a pair (PCB-490), clear of
    // the ways the pairs before it took.
    if std::env::var_os("PCBCRAFT_PAIRS_NO_ESCAPE").is_none() {
        let mut taken_ways = board.clone();
        for (_, pair, ends) in ready.iter_mut() {
            for end in ends.iter_mut().filter(|end| end.split) {
                let balls = (end.pads.0.shape.c + end.pads.1.shape.c) * 0.5;
                if let Some(esc) = escape(&taken_ways, pair, end, fence, params).filter(|esc| ((esc.end[0] + esc.end[1]) * 0.5).dist(balls) < end.breakout.2.dist(balls).max(end.front)) {
                    let mid = (esc.end[0] + esc.end[1]) * 0.5;
                    if std::env::var_os("PCBCRAFT_PAIRS_DEBUG").is_some() {
                        eprintln!("pair {}: out of the ball field at {:.2},{:.2} on layer {} as a pair, {:.2} mm from the balls", board.net_name(pair.p), mid.x, mid.y, esc.layer, mid.dist((esc.ball[0] + esc.ball[1]) * 0.5));
                    }
                    for j in 0..2 {
                        let net = [pair.p, pair.n][j];
                        taken_ways.tracks.push(Track { a: esc.ball[j], b: esc.via[j], width: pair.w, layer: esc.ball_layer, net, locked: false });
                        taken_ways.vias.push(Via { pos: esc.via[j], dia: pair.vd, drill: pair.drill, net, span: None, locked: false });
                        if esc.end[j].dist(esc.via[j]) > 1e-6 {
                            taken_ways.tracks.push(Track { a: esc.via[j], b: esc.end[j], width: pair.w, layer: esc.layer, net, locked: false });
                        }
                    }
                    // The pair starts where the way ends, square to the channel.
                    end.breakout = (esc.end[0], esc.end[1], mid);
                    end.out = esc.out;
                    end.escape = Some(esc);
                }
            }
        }
    }
    // One routing of everything: the pairs each a net of its own.
    let mut t = board.clone();
    // The pairs' own pads stay where they are for the other nets, copper to keep clear of: the
    // stand-ins take their places only for the pairs' centre lines.
    // Where an end fans out, each line's way from its pin to the pair is a net of its own in
    // the same routing (PCB-486): from a copy of the pin to a speck behind the pair's start.
    // fans[r][e] = the two nets and the two specks, of p and of n.
    // A via of the centre line keeps room for the pair's two vias side by side across a turn
    // of 45 degrees, a quarter farther apart than on a straight.
    let via_room: f64 = std::env::var("PCBCRAFT_PAIRS_VIA_ROOM").ok().and_then(|x| x.parse().ok()).unwrap_or(1.25);
    let mut fans: Vec<[Option<([usize; 2], [Pt; 2])>; 2]> = Vec::new();
    let mut fan_nets: Vec<usize> = Vec::new();
    for (_, pair, ends) in &ready {
        let mut mine = [None, None];
        for (e, end) in ends.iter().enumerate() {
            let split = end.split && std::env::var_os("PCBCRAFT_PAIRS_NO_FANS").is_none();
            let mut nets2 = [crate::board::NO_NET; 2];
            let mut specks = [Pt::new(0.0, 0.0); 2];
            for (j, (x, at)) in [(end.pads.0, end.breakout.0), (end.pads.1, end.breakout.1)].into_iter().enumerate() {
                let mut pad = board.parts[x.part].pads[x.pad].clone();
                if split {
                    let k = t.nets.len();
                    t.nets.push(format!("pcbcraft fan {}", board.net_name(x.net)));
                    t.add_run_class(NetClass { name: format!("pair {}", pair.class.name), clearance: pair.class.clearance, track_width: pair.w, via_dia: pair.vd, via_drill: pair.drill }, &pair.class.name, &[k], false);
                    pad.net = k;
                    // Where the line of the pair starts: the stand-in's square pad stands
                    // farther out (see `plan_ends`).
                    let speck_at = at;
                    let part = &t.parts[x.part];
                    let local = crate::geom::rot(speck_at - part.pos, -part.rot);
                    let mut speck = pad.clone();
                    (speck.pos, speck.hx, speck.hy, speck.r, speck.kind) = (local, pair.w / 4.0, pair.w / 4.0, 0.0, crate::board::PadKind::Smd);
                    speck.name = format!("{}~fan", speck.name);
                    if let Some(esc) = &end.escape {
                        // The way out laid as a pair: copper of the plan, not routed.
                        speck.layers = 1 << esc.layer;
                        t.tracks.push(Track { a: esc.ball[j], b: esc.via[j], width: pair.w, layer: esc.ball_layer, net: k, locked: false });
                        t.vias.push(Via { pos: esc.via[j], dia: pair.vd, drill: pair.drill, net: k, span: None, locked: false });
                        if esc.end[j].dist(esc.via[j]) > 1e-6 {
                            t.tracks.push(Track { a: esc.via[j], b: esc.end[j], width: pair.w, layer: esc.layer, net: k, locked: false });
                        }
                    } else {
                        fan_nets.push(k);
                    }
                    t.parts[x.part].pads.push(speck);
                    nets2[j] = k;
                    specks[j] = speck_at;
                }
                t.parts[x.part].pads.push(pad);
                // A footprint with more pads of the same pin (a dogbone and its via drawn in
                // it): copper of the line's own net in the plan too, there on every layer for
                // the others to go round, and a way out for the line from any of them.
                if split {
                    for d in 0..board.parts[x.part].pads.len() {
                        if d != x.pad && same_pin(board, x.part, d, x.pad) {
                            t.parts[x.part].pads[d].net = nets2[j];
                        }
                    }
                }
            }
            if split {
                mine[e] = Some((nets2, specks));
            }
        }
        fans.push(mine);
    }
    let stand: Vec<usize> = ready.iter().zip(&fans).map(|((_, pair, ends), f)| stand_in(&mut t, pair, &plan_ends(pair, ends, f), via_room)).collect();
    let laid_loose: Vec<usize> = pairs.iter().enumerate().filter(|(i, _)| !ready.iter().any(|r| r.0 == *i)).flat_map(|(_, x)| [x.0, x.1]).collect();
    let mut asked: Vec<usize> = nets.iter().copied().filter(|n| !mine.contains(n) || laid_loose.contains(n)).collect();
    asked.extend(&stand);
    // The fan-outs go first, alone: short ways from the balls to the pairs' starts that the
    // others would wall in (PCB-486). What joined stays as fixed copper for the plan.
    if !fan_nets.is_empty() && dense {
        let _ = crate::rework::link(&mut t, &fan_nets, fence, params, &mut |_, _| true);
        let open_of = |t: &Board| -> Vec<usize> { crate::drc::check(t).unconnected.iter().filter(|u| u.1 > 0).map(|u| u.0).filter(|x| fan_nets.contains(x)).collect() };
        let mut open_fans = open_of(&t);
        // An end whose two lines did not both get through tries them the other way round:
        // one line's way to its start may run where the other's must come.
        for f in fans.iter_mut().flat_map(|f| f.iter_mut()) {
            let Some((ks, specks)) = *f else { continue };
            if !ks.iter().any(|x| open_fans.contains(x)) || !ks.iter().all(|x| fan_nets.contains(x)) {
                continue;
            }
            let mut u = t.clone();
            for part in u.parts.iter_mut() {
                let at: Vec<usize> = (0..part.pads.len()).filter(|&d| ks.contains(&part.pads[d].net) && part.pads[d].name.ends_with("~fan")).collect();
                if at.len() == 2 {
                    let (a, b) = (part.pads[at[0]].pos, part.pads[at[1]].pos);
                    part.pads[at[0]].pos = b;
                    part.pads[at[1]].pos = a;
                }
            }
            u.tracks.retain(|x| !ks.contains(&x.net));
            u.vias.retain(|x| !ks.contains(&x.net));
            let _ = crate::rework::link(&mut u, &ks, fence, params, &mut |_, _| true);
            let now = open_of(&u);
            if ks.iter().filter(|x| now.contains(x)).count() < ks.iter().filter(|x| open_fans.contains(x)).count() {
                t = u;
                open_fans = now;
                *f = Some((ks, [specks[1], specks[0]]));
            }
        }
        if std::env::var_os("PCBCRAFT_PAIRS_DEBUG").is_some() {
            eprintln!("pairs fans first: {} of {} joined", fan_nets.len() - open_fans.len(), fan_nets.len());
        }
        asked.extend(&open_fans);
    } else {
        asked.extend(&fan_nets);
    }
    // The routing of them all is the plan: where each pair goes, beside where the others go.
    let (_, plan_router) = crate::rework::link(&mut t, &asked, fence, params, &mut |_, _| true);
    let open: Vec<usize> = crate::drc::check(&t).unconnected.iter().filter(|u| u.1 > 0).map(|u| u.0).collect();
    if std::env::var_os("PCBCRAFT_PAIRS_DEBUG").is_some() {
        if let Some(r) = &plan_router {
            let lines = crate::link::failed_lines(&t, r);
            let mut on = false;
            for l in lines {
                if l.starts_with("  failed") {
                    on = l.contains("pcbcraft pair") || l.contains("pcbcraft fan");
                }
                if on {
                    eprintln!("pairs plan:{l}");
                }
            }
        }
    }
    if let Some(dir) = std::env::var_os("PCBCRAFT_PAIRS_DUMP") {
        let mut out = String::new();
        for x in &t.tracks {
            out += &format!("T {} {} {:.4} {:.4} {:.4} {:.4} {:.4}\n", t.net_name(x.net).replace(' ', "_"), x.layer, x.a.x, x.a.y, x.b.x, x.b.y, x.width);
        }
        for v in &t.vias {
            out += &format!("V {} {:.4} {:.4} {:.4}\n", t.net_name(v.net).replace(' ', "_"), v.pos.x, v.pos.y, v.dia);
        }
        for a in t.abs_pads() {
            let name = t.net_name(a.net);
            if name.starts_with("pcbcraft") || a.net == crate::board::NO_NET {
                out += &format!("P {} {} {:.4} {:.4} {:.4} {:.4}\n", name.replace(' ', "_"), t.parts[a.part].pads[a.pad].name, a.shape.c.x, a.shape.c.y, t.parts[a.part].pads[a.pad].hx, t.parts[a.part].pads[a.pad].hy);
            }
        }
        let _ = std::fs::write(std::path::Path::new(&dir).join("plan.txt"), out);
    }
    if std::env::var_os("PCBCRAFT_PAIRS_DEBUG").is_some() {
        eprintln!("pairs plan: {} open: {}", open.len(), open.iter().map(|&x| t.net_name(x).to_string()).collect::<Vec<_>>().join(", "));
    }
    // The other nets start from the plan: their copper there was routed round the pairs'
    // centre lines and fan-outs. What of it comes too near a pair as laid yields to the pair, and
    // the router joins what is left open after.
    let others: Vec<usize> = nets.iter().copied().filter(|n| !mine.contains(n)).collect();
    let fresh = std::env::var_os("PCBCRAFT_PAIRS_FRESH").is_some();
    let faults_before = crate::drc::faults(board);
    if !fresh {
        board.tracks.extend(t.tracks.iter().filter(|x| others.contains(&x.net) && !x.locked).cloned());
        board.vias.extend(t.vias.iter().filter(|x| others.contains(&x.net) && !x.locked).cloned());
    }
    let yielding: &[usize] = if fresh { &[] } else { &others };
    // The pairs are laid along their planned centre lines: the two lines, their vias and
    // fan-outs come out as a pair laid alone does.
    for (r, ((i, pair, ends), &k)) in ready.iter().zip(&stand).enumerate() {
        let rep = &mut reps[*i];
        if open.contains(&k) {
            rep.why = Some("no room for the pair's centre line, as wide as both tracks and the gap".into());
            continue;
        }
        let line = match walk(&t, k, ends) {
            Ok(line) => line,
            Err(why) => {
                rep.why = Some(why);
                continue;
            }
        };
        for attempt in 0..3 {
            // The fan-outs as planned, when every line of them found its way.
            let open_now: Vec<usize> = if attempt == 0 { open.clone() } else { crate::drc::check(&t).unconnected.iter().map(|u| u.0).collect() };
            let planned = (attempt < 2 && fans[r].iter().flatten().all(|(ks, _)| ks.iter().all(|x| !open_now.contains(x))) && fans[r].iter().any(|f| f.is_some())).then(|| {
                let net_of = |x: usize| fans[r].iter().flatten().find_map(|(ks, _)| ks.iter().position(|&y| y == x)).map(|j| [pair.p, pair.n][j]);
                let tracks: Vec<Track> = t.tracks.iter().filter_map(|x| net_of(x.net).map(|net| Track { net, ..x.clone() })).collect();
                let vias: Vec<Via> = t.vias.iter().filter_map(|x| net_of(x.net).map(|net| Via { net, ..x.clone() })).collect();
                let specks: [Option<[Pt; 2]>; 2] = std::array::from_fn(|e| fans[r][e].map(|f| f.1));
                Planned { tracks, vias, specks }
            });
            let Some(e) = lay(board, pair, ends, &line, planned.as_ref(), yielding, rep) else { break };
            // The lines start the other way round at end e: its fan-out is planned again with
            // the two specks swapped, round everything else of the plan.
            let Some((ks, specks)) = fans[r][e] else { break };
            for part in t.parts.iter_mut() {
                let at: Vec<usize> = (0..part.pads.len()).filter(|&d| ks.contains(&part.pads[d].net) && part.pads[d].name.ends_with("~fan")).collect();
                if at.len() == 2 {
                    let (a, b) = (part.pads[at[0]].pos, part.pads[at[1]].pos);
                    part.pads[at[0]].pos = b;
                    part.pads[at[1]].pos = a;
                }
            }
            t.tracks.retain(|x| !ks.contains(&x.net));
            t.vias.retain(|x| !ks.contains(&x.net));
            let _ = crate::rework::link(&mut t, &ks, fence, params, &mut |_, _| true);
            fans[r][e] = Some((ks, [specks[1], specks[0]]));
            if std::env::var_os("PCBCRAFT_PAIRS_DEBUG").is_some() {
                eprintln!("pair {}: fan-out at end {e} planned again the other way round", board.net_name(pair.p));
            }
        }
    }
    drop(ready);
    if let Some(dir) = std::env::var_os("PCBCRAFT_PAIRS_DUMP") {
        let mut out = String::new();
        for x in &board.tracks {
            out += &format!("T {} {} {:.4} {:.4} {:.4} {:.4} {:.4}\n", board.net_name(x.net).replace(' ', "_"), x.layer, x.a.x, x.a.y, x.b.x, x.b.y, x.width);
        }
        for v in &board.vias {
            out += &format!("V {} {:.4} {:.4} {:.4}\n", board.net_name(v.net).replace(' ', "_"), v.pos.x, v.pos.y, v.dia);
        }
        let _ = std::fs::write(std::path::Path::new(&dir).join("laid.txt"), out);
    }
    for &(q, d, net) in beyond.iter().flatten() {
        board.parts[q].pads[d].net = net;
    }
    // The pads beyond the ends: joined to the pairs by plain tracks.
    for (i, &(p, n, _)) in pairs.iter().enumerate() {
        if reps[i].ok && !beyond[i].is_empty() {
            let (t0, v0) = (board.tracks.len(), board.vias.len());
            let _ = crate::rework::link(board, &[p, n], fence, params, &mut |_, _| true);
            if reps[i].ok {
                reps[i].tracks += board.tracks.len().saturating_sub(t0);
                reps[i].vias += board.vias.len().saturating_sub(v0);
                let name = |q: usize, d: usize| format!("{}.{}", board.parts[q].refdes, board.parts[q].pads[d].name);
                reps[i].joined = beyond[i].iter().map(|&(q, d, _)| name(q, d)).collect();
            }
        }
    }
    // Then the other nets round them, and what was not laid as a pair as two nets of their own.
    let mut rest: Vec<usize> = nets.iter().copied().filter(|n| !mine.contains(n)).collect();
    for (i, &(p, n, _)) in pairs.iter().enumerate() {
        if !reps[i].ok {
            rest.extend([p, n]);
        }
    }
    // They start from the plan: their copper there was routed round the pairs' centre lines.
    // What of it comes too near a pair as laid goes, and the router joins what is left open.
    let laid_pairs: Vec<usize> = pairs.iter().enumerate().filter(|(i, _)| reps[*i].ok).flat_map(|(_, x)| [x.0, x.1]).collect();
    if !fresh {
        let before = faults_before;
        for _ in 0..4 {
            let near: Vec<(usize, Pt)> = crate::drc::new_faults(crate::drc::faults(board), &laid_pairs, &[&before])
                .into_iter()
                .filter_map(|v| [v.nets.0, v.nets.1].into_iter().find(|x| others.contains(x)).map(|x| (x, v.at)))
                .collect();
            if std::env::var_os("PCBCRAFT_PAIRS_DEBUG").is_some() {
                eprintln!("pairs plan: {} fault(s) of others with the laid pairs: {}", near.len(), near.iter().take(8).map(|&(x, at)| format!("{} ({:.2},{:.2})", board.net_name(x), at.x, at.y)).collect::<Vec<_>>().join(", "));
            }
            if near.is_empty() {
                break;
            }
            // The pieces of the other nets the pairs' copper comes too near: a fault's point
            // may lie farther from them than their own width (a via's edge to a track's side).
            let around = Around::new(board);
            let (mut gone_t, mut gone_v) = (HashSet::new(), HashSet::new());
            let pieces: Vec<(Piece, usize)> = board
                .tracks
                .iter()
                .filter(|x| laid_pairs.contains(&x.net))
                .map(|x| (Piece::Seg { a: x.a, b: x.b, width: x.width, layer: x.layer }, x.net))
                .chain(board.vias.iter().filter(|x| laid_pairs.contains(&x.net)).map(|x| (Piece::Via { at: x.pos, dia: x.dia, drill: x.drill }, x.net)))
                .collect();
            for (piece, net) in pieces {
                for h in around.hits(board, piece, net) {
                    match h {
                        crate::around::Hit::Track(i) if others.contains(&board.tracks[i].net) && !board.tracks[i].locked => {
                            gone_t.insert(i);
                        }
                        crate::around::Hit::Via(i) if others.contains(&board.vias[i].net) && !board.vias[i].locked => {
                            gone_v.insert(i);
                        }
                        _ => {}
                    }
                }
            }
            // And what lies near the faults' points, as before.
            let r = 0.5;
            let mut i = 0;
            board.tracks.retain(|x| {
                i += 1;
                x.locked || !(gone_t.contains(&(i - 1)) || near.iter().any(|&(net, at)| x.net == net && crate::geom::dist_pt_seg(at, x.a, x.b) < r))
            });
            let mut i = 0;
            board.vias.retain(|x| {
                i += 1;
                x.locked || !(gone_v.contains(&(i - 1)) || near.iter().any(|&(net, at)| x.net == net && x.pos.dist(at) < r + x.dia / 2.0))
            });
        }
    }
    let (_, router) = crate::rework::link(board, &rest, fence, params, &mut |_, _| true);
    (reps, router)
}

/// The pair being laid, and what the steps of laying it share.
struct Pair<'a> {
    /// The board's pads, as they stood when the pair was begun.
    pads: &'a [AbsPad],
    fence: &'a [Keepout],
    params: &'a RouteParams,
    p: usize,
    n: usize,
    /// Each track's width, the gap between them, and the vias.
    w: f64,
    gap: f64,
    vd: f64,
    drill: f64,
    class: NetClass,
    /// From the middle of one track to the middle of the other.
    pitch: f64,
    /// The vias of the pair stand as far apart as their copper and the clearance need, and no
    /// less than the tracks.
    via_pitch: f64,
    /// Where other pairs laid in the same routing start out of a ball field: the middle of each
    /// and the half width of its centre line, kept clear like copper.
    taken: Vec<(Pt, f64)>,
    /// A ball field's empty stretch may be where the pair starts (PCB-486).
    inner: bool,
}

/// One end of the pair.
struct End<'a> {
    /// Its pad of `p`, and of `n`.
    pads: (&'a AbsPad, &'a AbsPad),
    /// A fan-out: the pair ends at the part's front, and each line goes on to its pin alone.
    split: bool,
    /// The way out of the pads.
    out: Pt,
    /// How far from the pads the part's front is, along the way out (PCB-486): a start
    /// inside the ball field is nearer.
    front: f64,
    /// The two points out of the pads, and the middle between them.
    breakout: (Pt, Pt, Pt),
    /// Out of a ball field, the two lines' way out laid as a pair before anything else
    /// (`escape`): then the breakout points are where it ends.
    escape: Option<Escape>,
}

/// The way of a pair's two lines out of a ball field, as a person lays it: from each ball a
/// short track to a via between it and the next balls, the same way for both, then on an inner
/// layer straight along the channel between two rows of balls to where the field has room for the
/// pair to start. The line of n is the line of p moved over by the step between their balls: the
/// two are as long and have as many vias, and run in neighbouring channels (PCB-490).
#[derive(Clone)]
struct Escape {
    /// The layer the pair starts on.
    layer: usize,
    /// Per line, of p and of n: the track out of the ball (on the ball's layer), the via, the
    /// end of the track along the channel (at the via when it has none).
    ball: [Pt; 2],
    via: [Pt; 2],
    end: [Pt; 2],
    ball_layer: usize,
    /// Along the channel, out of the field.
    out: Pt,
}

/// The way out of the ball field for end `end` laid as a pair ([`Escape`]), on `board` with the
/// ways of the pairs before it: the shortest that has room, the way towards the pair's other end
/// dearer the more it turns away; None when the two balls are no neighbours in a field or no way
/// has room.
fn escape(board: &Board, pair: &Pair, end: &End, fence: &[Keepout], params: &RouteParams) -> Option<Escape> {
    let (a, b) = end.pads;
    let (p, n, w, vd, clearance) = (pair.p, pair.n, pair.w, pair.vd, pair.class.clearance);
    if a.part != b.part {
        return None;
    }
    let step = b.shape.c - a.shape.c;
    let g = step.len();
    // Neighbours: no ball of the part between them.
    let part_pads: Vec<&AbsPad> = pair.pads.iter().filter(|x| x.part == a.part).collect();
    if g < 1e-6 || part_pads.iter().any(|x| x.shape.c.dist(a.shape.c + step * 0.5) < g * 0.3) {
        return None;
    }
    let ball_layer = a.layers.trailing_zeros() as usize;
    if a.layers != b.layers || a.layers.count_ones() != 1 {
        return None;
    }
    let roles = crate::route::roles_for(board, params);
    let planes = crate::route::plane_mask_of(&roles) | board.plane_layer_mask();
    let layers: Vec<usize> = (0..board.layers.len()).filter(|&l| l != ball_layer && planes & (1 << l) == 0).collect();
    let around = Around::new(board).fence(pair.fence).fence(fence).ignoring(&[p, n]);
    let free = |x: Piece| around.free(board, x, p);
    let across = unit(step);
    let to = pair_far(pair, end) - (a.shape.c + b.shape.c) * 0.5;
    // Where the field has room: no pad of the part within a pitch of either line.
    let open = |q: Pt| part_pads.iter().all(|x| x.shape.c.dist(q) >= g - 1e-6);
    let r_start = (pair.pitch + w) / 2.0 * std::f64::consts::SQRT_2;
    let back = (pair.pitch + w) / 2.0 + clearance + w / 2.0;
    let mut best: Option<(f64, Escape)> = None;
    let debug = std::env::var_os("PCBCRAFT_PAIRS_DEBUG").is_some();
    if debug {
        eprintln!("pair {}: way out of {} {}: pitch {g:.2}, layers {layers:?}", board.net_name(p), board.parts[a.part].refdes, board.parts[a.part].pads[a.pad].name);
    }
    for u in [left(across), left(across) * -1.0] {
        let turn = 1.0 - (u.x * to.x + u.y * to.y) / to.len().max(1e-9);
        for sigma in [0.5, -0.5] {
            let via0 = a.shape.c + u * (g / 2.0) + step * sigma;
            let via = [via0, via0 + step];
            let ball = [a.shape.c, b.shape.c];
            // Out of the ball to the via, on the ball's layer; the via.
            if !(0..2).all(|j| free(Piece::Seg { a: ball[j], b: via[j], width: w, layer: ball_layer }) && free(Piece::Via { at: via[j], dia: vd, drill: pair.drill })) {
                if debug {
                    let hits: Vec<String> = (0..2).flat_map(|j| around.hits(board, Piece::Seg { a: ball[j], b: via[j], width: w, layer: ball_layer }, p).into_iter().chain(around.hits(board, Piece::Via { at: via[j], dia: vd, drill: pair.drill }, p))).take(3).map(|h| match h {
                        crate::around::Hit::Track(i) => format!("{} L{} ({:.2},{:.2})-({:.2},{:.2})", board.net_name(board.tracks[i].net), board.tracks[i].layer, board.tracks[i].a.x, board.tracks[i].a.y, board.tracks[i].b.x, board.tracks[i].b.y),
                        crate::around::Hit::Via(i) => format!("via {}", board.net_name(board.vias[i].net)),
                        crate::around::Hit::Pad(i) => format!("pad {}", board.net_name(around.pads()[i].net)),
                        other => format!("{other:?}"),
                    }).collect();
                    eprintln!("  escape u {:.2},{:.2} sigma {sigma}: no room for the vias at {:.2},{:.2}: {}", u.x, u.y, via[0].x, via[0].y, hits.join(", "));
                }
                continue;
            }
            for &layer in &layers {
                let mut k = 0;
                let mut why = String::from("no room for the pair's start");
                let found = loop {
                    let e = [via[0] + u * (k as f64 * g), via[1] + u * (k as f64 * g)];
                    if k > 0 && !(0..2).all(|j| free(Piece::Seg { a: via[j], b: e[j], width: w, layer })) {
                        if debug {
                            let h: Vec<String> = (0..2).flat_map(|j| around.hits(board, Piece::Seg { a: via[j], b: e[j], width: w, layer }, p)).take(2).map(|h| match h {
                                crate::around::Hit::Track(i) => format!("{} L{}", board.net_name(board.tracks[i].net), board.tracks[i].layer),
                                crate::around::Hit::Via(i) => format!("via {} at {:.2},{:.2}", board.net_name(board.vias[i].net), board.vias[i].pos.x, board.vias[i].pos.y),
                                crate::around::Hit::Pad(i) => format!("pad {}", board.net_name(around.pads()[i].net)),
                                other => format!("{other:?}"),
                            }).collect();
                            why = format!("blocked {k} pitch(es) out by {}", h.join(", "));
                        }
                        break None;
                    }
                    if open(e[0]) && open(e[1]) {
                        // Room for the pair's start beyond it.
                        let start = (e[0] + e[1]) * 0.5 + u * back;
                        if free(Piece::Disc { at: start, r: r_start, layers: 1 << layer }) {
                            break Some(e);
                        }
                    }
                    k += 1;
                    if k > 12 {
                        break None;
                    }
                };
                let Some(e) = found else {
                    if debug {
                        eprintln!("  escape u {:.2},{:.2} sigma {sigma} layer {layer}: no way out: {why}", u.x, u.y);
                    }
                    continue;
                };
                let cost = via[0].dist(ball[0]) + e[0].dist(via[0]) + 3.0 * turn + 0.01 * layer as f64;
                if best.as_ref().is_none_or(|x| cost < x.0) {
                    best = Some((cost, Escape { layer, ball, via, end: e, ball_layer, out: u }));
                }
            }
        }
    }
    best.map(|x| x.1)
}

/// The middle of the pair's other end than `end`.
fn pair_far(pair: &Pair, end: &End) -> Pt {
    let (p, n) = (pair.p, pair.n);
    let others: Vec<Pt> = pair.pads.iter().filter(|x| (x.net == p || x.net == n) && !std::ptr::eq(*x, end.pads.0) && !std::ptr::eq(*x, end.pads.1)).map(|x| x.shape.c).collect();
    if others.is_empty() {
        return end.breakout.2;
    }
    others.iter().fold(Pt::new(0.0, 0.0), |s, &q| s + q) * (1.0 / others.len() as f64)
}

/// The pair's centre line, end to end: its points, the layer of each piece, and the points where
/// a via stands on it.
#[derive(Clone)]
struct Line {
    pts: Vec<Pt>,
    layers: Vec<usize>,
    vias: HashSet<(i64, i64)>,
}

fn key(q: Pt) -> (i64, i64) {
    ((q.x * 1e4).round() as i64, (q.y * 1e4).round() as i64)
}

fn unit(d: Pt) -> Pt {
    d * (1.0 / d.x.hypot(d.y).max(1e-12))
}

fn left(d: Pt) -> Pt {
    Pt::new(-d.y, d.x)
}

fn side_of(q: Pt, o: Pt, d: Pt) -> f64 {
    (d.x * (q.y - o.y) - d.y * (q.x - o.x)).signum()
}

impl Line {
    fn via_at(&self, q: Pt) -> bool {
        self.vias.contains(&key(q))
    }

    fn reverse(&mut self) {
        self.pts.reverse();
        self.layers.reverse();
    }
}

/// [`route`] for two nets of two pads each.
fn route_two(board: &mut Board, p: usize, n: usize, size: (f64, f64, f64, f64), fence: &[Keepout], params: &RouteParams) -> PairReport {
    let mut rep = PairReport::default();
    let pads = board.abs_pads();
    let (pair, ends) = match begin(board, &pads, p, n, size, fence, params, Vec::new(), false) {
        Ok(x) => x,
        Err(why) => {
            rep.why = Some(why);
            return rep;
        }
    };
    let line = match centre_line(board, &pair, &ends) {
        Ok(x) => x,
        Err((why, failed)) => {
            rep.why = Some(why);
            rep.failed = failed;
            return rep;
        }
    };
    let _ = lay(board, &pair, &ends, &line, None, &[], &mut rep);
    rep
}

/// The pair and its two ends, found on the board: where each end's pads lead out, and whether
/// it is a fan-out.
fn begin<'a>(board: &Board, pads: &'a [AbsPad], p: usize, n: usize, (w, gap, vd, drill): (f64, f64, f64, f64), fence: &'a [Keepout], params: &'a RouteParams, taken: Vec<(Pt, f64)>, inner: bool) -> Result<(Pair<'a>, [End<'a>; 2]), String> {
    let class = board.class_of(p);
    let pitch = w + gap;
    let pair = Pair { pads, fence, params, p, n, w, gap, vd, drill, via_pitch: pitch.max(vd + class.clearance), class, pitch, taken, inner };
    let couples = pair_ends(board, &pair)?;
    let split = couples.map(|(a, b)| fans_out(board, &pair, a, b));
    let ends: [End; 2] = std::array::from_fn(|e| {
        let (out, breakout, front) = breakout(board, &pair, &couples, split[e], e);
        End { pads: couples[e], split: split[e], out, front, breakout, escape: None }
    });
    Ok((pair, ends))
}

/// The two lines laid on the board out of the pair's centre line, and the fan-out at an end
/// that has one: `rep.ok` when they are, with what was added; else `rep.why`, and the board as
/// it was.
/// The ends of a pair for the routing of everything: where an end's fan-out is planned, the
/// centre line starts farther out, clear of the specks the lines of the fan-out go to.
fn plan_ends<'a>(pair: &Pair, ends: &[End<'a>; 2], fans: &[Option<([usize; 2], [Pt; 2])>; 2]) -> [End<'a>; 2] {
    std::array::from_fn(|e| {
        let end = &ends[e];
        let back = if fans[e].is_some() { (pair.pitch + pair.w) / 2.0 + pair.class.clearance + pair.w / 2.0 } else { 0.0 };
        let (b0, b1, b2) = end.breakout;
        End { pads: end.pads, split: end.split, out: end.out, front: end.front, breakout: (b0 + end.out * back, b1 + end.out * back, b2 + end.out * back), escape: end.escape.clone() }
    })
}

/// The fan-outs of a pair as the routing of everything planned them: their copper, of the
/// pair's nets, and at each end that fans out the specks where the lines of p and n end
/// behind the pair's start.
struct Planned {
    tracks: Vec<Track>,
    vias: Vec<Via>,
    specks: [Option<[Pt; 2]>; 2],
}

/// The planned fan-outs joined to the pair laid from `t0` on: a track from each speck to the
/// nearer end of its line. None when a line has no copper at that end.
fn join_planned(board: &mut Board, pair: &Pair, ends: &[End; 2], t0: usize, planned: &Planned) -> Result<(), Option<usize>> {
    let laid: Vec<Track> = board.tracks[t0..].to_vec();
    let tip_of = |net: usize, e: usize| laid.iter().filter(|t| t.net == net).flat_map(|t| [(t.a, t.layer), (t.b, t.layer)]).min_by(|u, v| u.0.dist(ends[e].breakout.2).total_cmp(&v.0.dist(ends[e].breakout.2)));
    // The lines start on the sides the pair's other end gave them: where the specks stand the
    // other way round, the fan-outs would cross. That end's are to be planned again.
    for e in 0..2 {
        let Some(specks) = planned.specks[e] else { continue };
        let (Some((tp, _)), Some((tn, _))) = (tip_of(pair.p, e), tip_of(pair.n, e)) else { return Err(None) };
        if tp.dist(specks[0]) + tn.dist(specks[1]) > tp.dist(specks[1]) + tn.dist(specks[0]) + 1e-6 {
            return Err(Some(e));
        }
    }
    board.tracks.extend(planned.tracks.iter().cloned());
    board.vias.extend(planned.vias.iter().cloned());
    for e in 0..2 {
        let Some(specks) = planned.specks[e] else { continue };
        for (net, speck) in [(pair.p, specks[0]), (pair.n, specks[1])] {
            let (tip, layer) = tip_of(net, e).ok_or(None)?;
            let at_speck = planned.tracks.iter().filter(|t| t.net == net && (t.a.dist(speck) < 1e-3 || t.b.dist(speck) < 1e-3)).map(|t| t.layer).next().unwrap_or(layer);
            if at_speck != layer {
                board.vias.push(Via { pos: speck, dia: pair.vd, drill: pair.drill, net, span: None, locked: false });
            }
            if tip.dist(speck) > 1e-6 {
                board.tracks.push(Track { a: speck, b: tip, width: pair.w, layer, net, locked: false });
            }
        }
    }
    Ok(())
}

/// `yielding`: nets whose copper gives way to the pair: a fault with one of them is not the
/// pair's, the caller takes that copper up.
fn lay(board: &mut Board, pair: &Pair, ends: &[End; 2], line: &Line, planned: Option<&Planned>, yielding: &[usize], rep: &mut PairReport) -> Option<usize> {
    let own = |v: &crate::drc::Violation| !(yielding.contains(&v.nets.0) || yielding.contains(&v.nets.1));
    let (p, n) = (pair.p, pair.n);
    let (new_tracks, new_vias) = match best_offset(board, pair, ends, line, yielding) {
        Ok(x) => x,
        Err(why) => {
            rep.why = Some(why);
            return None;
        }
    };
    rep.tracks = new_tracks.len();
    rep.vias = new_vias.len();
    let before = (board.tracks.clone(), board.vias.clone());
    let faults_before = crate::drc::faults(board);
    let (t0, v0) = (board.tracks.len(), board.vias.len());
    board.tracks.extend(new_tracks);
    board.vias.extend(new_vias);
    // The fan-outs as planned, when they come out without a fault of their own; else found
    // here.
    let mut joined = false;
    if let Some(planned) = planned {
        let laid = (board.tracks.clone(), board.vias.clone());
        let joined_ok = match join_planned(board, pair, ends, t0, planned) {
            Err(Some(e)) => {
                (board.tracks, board.vias) = before;
                return Some(e);
            }
            x => x.is_ok(),
        };
        // Joined straight, the two may come too near each other: then the router joins the
        // planned fan-outs to the pair's start instead.
        let mut joined_ok = joined_ok;
        if joined_ok && crate::drc::new_faults(crate::drc::faults(board), &[p, n], &[&faults_before]).iter().any(|v| own(v)) {
            (board.tracks, board.vias) = laid.clone();
            board.tracks.extend(planned.tracks.iter().cloned());
            board.vias.extend(planned.vias.iter().cloned());
            let classes_before = board.keep_classes();
            board.add_run_class(NetClass { name: format!("pair {}", pair.class.name), clearance: pair.class.clearance, track_width: pair.w, via_dia: pair.vd, via_drill: pair.drill }, &pair.class.name, &[p, n], false);
            let _ = crate::rework::link(board, &[p, n], pair.fence, pair.params, &mut |_, _| true);
            classes_before.restore(board);
            crate::drc::drop_dangling(board, &[p, n]);
            joined_ok = true;
        }
        if joined_ok && crate::drc::new_faults(crate::drc::faults(board), &[p, n], &[&faults_before]).iter().all(|v| !own(v)) && !crate::drc::check(board).unconnected.iter().any(|u| u.0 == p || u.0 == n) {
            joined = true;
            rep.tracks = board.tracks.len() - t0;
            rep.vias = board.vias.len() - v0;
        } else {
            if std::env::var_os("PCBCRAFT_PAIRS_DEBUG").is_some() {
                let f: Vec<String> = crate::drc::new_faults(crate::drc::faults(board), &[p, n], &[&faults_before]).into_iter().filter(|v| own(v)).take(4).map(|v| format!("{} at ({:.2},{:.2})", v.what, v.at.x, v.at.y)).collect();
                eprintln!("pair {}: planned fan-out not used: {}", board.net_name(p), f.join("; "));
            }
            (board.tracks, board.vias) = laid;
        }
    }
    if !joined && ends.iter().any(|e| e.split) {
        if let Err(why) = fan_out(board, pair, ends, t0) {
            (board.tracks, board.vias) = before;
            rep.why = Some(why);
            return None;
        }
        rep.tracks = board.tracks.len() - t0;
        rep.vias = board.vias.len() - v0;
    }
    // Laid with a fault of its own (a lead into a pad over the other line's, a via of one too
    // near the other) it is not laid: the board keeps what it had.
    let new: Vec<String> = crate::drc::new_faults(crate::drc::faults(board), &[p, n], &[&faults_before]).into_iter().filter(|v| own(v)).map(|v| v.what).collect();
    if !new.is_empty() {
        (board.tracks, board.vias) = before;
        rep.why = Some(format!("the pair came out with a fault of its own: {}; lay it by hand there", new.iter().take(3).cloned().collect::<Vec<_>>().join("; ")));
        return None;
    }
    rep.ok = true;
    None
}

/// The two ends of the pair: each pad of the one net with the nearer pad of the other.
fn pair_ends<'a>(board: &Board, pair: &Pair<'a>) -> Result<[(&'a AbsPad, &'a AbsPad); 2], String> {
    let (p, n) = (pair.p, pair.n);
    // One pad a pin: a dogbone and its via drawn in the footprint are more copper of the ball's.
    let pins = |net: usize| -> Vec<&'a AbsPad> {
        let mut v: Vec<&'a AbsPad> = Vec::new();
        for a in pair.pads.iter().filter(|a| a.net == net) {
            if !v.iter().any(|b| b.part == a.part && same_pin(board, a.part, a.pad, b.pad)) {
                v.push(a);
            }
        }
        v
    };
    let (pp, np) = (pins(p), pins(n));
    if pp.len() != 2 || np.len() != 2 {
        return Err(format!("a pair runs from one end to the other: {} has {} pad(s) and {} {}, two each are needed", board.net_name(p), pp.len(), board.net_name(n), np.len()));
    }
    let other = |a: &AbsPad| if a.shape.c.dist(np[0].shape.c) <= a.shape.c.dist(np[1].shape.c) { 0 } else { 1 };
    let (k0, k1) = (other(pp[0]), other(pp[1]));
    if k0 == k1 {
        return Err(format!("the pads of {} and {} do not stand two by two: no end of the pair can be told", board.net_name(p), board.net_name(n)));
    }
    Ok([(pp[0], np[k0]), (pp[1], np[k1])])
}

/// Whether the end at pads `a` and `b` fans out. An end whose two pads stand far apart (a jack
/// with its pins in two rows, another pin between them) is not led into side by side: the pair
/// comes to the front of the part, and from there each line goes its own way to its pin (a
/// fan-out), routed as any net is. Two balls of a ball field are a fan-out too, side by side or
/// not: led straight out they would run along the rows, through the balls on their layer and
/// under them on the others (PCB-443).
fn fans_out(board: &Board, pair: &Pair, a: &AbsPad, b: &AbsPad) -> bool {
    let ball = |x: &AbsPad| crate::link::fine_ball(board, x.part, x.pad, pair.params.fanout_pitch);
    a.shape.c.dist(b.shape.c) > 3.0 * pair.pitch || (ball(a) && ball(b))
}

/// Where end `e` starts outside its part: the way out of the pads, and the two points out of
/// the pads with the middle between them. The pads lead straight out of the part, along their
/// length, to where the pair's centre line has room beside the part's other pins.
fn breakout(board: &Board, pair: &Pair, ends: &[(&AbsPad, &AbsPad); 2], split: bool, e: usize) -> (Pt, (Pt, Pt, Pt), f64) {
    let (p, n, pitch, w, clearance) = (pair.p, pair.n, pair.pitch, pair.w, pair.class.clearance);
    let mids = [(ends[0].0.shape.c + ends[0].1.shape.c) * 0.5, (ends[1].0.shape.c + ends[1].1.shape.c) * 0.5];
    let (a, b) = ends[e];
    let part = &board.parts[a.part];
    let body = part.abs_body();
    let mid0 = mids[e];
    let out = if split {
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
    let room = body.grow((pitch + w) / 2.0 + clearance);
    let clear_of = |dir: Pt| {
        let mut d = 0.0;
        while d < 20.0 && room.contains(mid0 + dir * d) {
            d += 0.05;
        }
        d
    };
    let mut d = clear_of(out);
    let front = d;
    let mut at = mid0 + out * d;
    let mut out = out;
    // Out of a ball field the pair starts where the board has room for its centre line: the
    // point straight out may be taken by another pair that left the part before it (PCB-474).
    // Then farther out, or aside along the part's side, or out of another side.
    if split {
        // Clear of other nets' copper and holes, the board's edge and keep-outs, and the run's
        // fence.
        let around = Around::new(board).fence(pair.fence).ignoring(&[p, n]);
        let free = |q: Pt| around.free(board, Piece::Disc { at: q, r: (pitch + w) / 2.0, layers: a.layers }, p) && pair.taken.iter().all(|&(c, r)| c.dist(q) >= r + (pitch + w) / 2.0);
        // An empty stretch of the ball field itself, as the channel down the middle of a
        // DDR3 chip's balls, is nearer than its edge (PCB-486): the pair starts there, at
        // least a ball's pitch from every other ball, never in the squares between four
        // balls where the other nets' dogbones stand.
        // The pins of other nets; a footprint may draw more pads for one pin (its dogbone).
        let others: Vec<Pt> = pair.pads.iter().filter(|x| x.part == a.part && x.net != p && x.net != n && x.net != crate::board::NO_NET).map(|x| x.shape.c).collect();
        let own: Vec<Pt> = pair.pads.iter().filter(|x| x.part == a.part && (x.net == p || x.net == n)).map(|x| x.shape.c).collect();
        let g = others.iter().map(|q| q.dist(a.shape.c)).fold(f64::INFINITY, f64::min);
        let to = mids[1 - e] - mid0;
        let mut inner: Option<(f64, Pt, Pt, f64)> = None;
        // A pitch from the pair's own copper too where the field has room for it (its own
        // dogbones and vias stand there, and the fans need the room), closer only where not.
        for own_room in [1.5, 1.0, 0.75] {
            if inner.is_some() || !pair.inner || !g.is_finite() {
                break;
            }
            for dir in [out, Pt::new(-out.y, out.x), Pt::new(out.y, -out.x), out * -1.0] {
                let turn = 1.0 - (dir.x * to.x + dir.y * to.y) / to.len().max(1e-9);
                let (mut dd, edge, side) = (0.3, clear_of(dir), Pt::new(-dir.y, dir.x));
                'ahead: while dd < edge {
                    for j in 0..9 {
                        let aside = (j as f64 / 2.0).ceil() * 0.2 * if j % 2 == 0 { 1.0 } else { -1.0 };
                        let q = mid0 + dir * dd + side * aside;
                        let cost = dd + aside.abs() + 3.0 * turn;
                        if inner.as_ref().is_some_and(|b| b.0 <= cost) {
                            continue;
                        }
                        if others.iter().all(|o| o.dist(q) >= g - 1e-6) && own.iter().all(|o| o.dist(q) >= own_room * g - 1e-6) && free(q) {
                            inner = Some((cost, q, dir, dd));
                            break 'ahead;
                        }
                    }
                    dd += 0.05;
                }
            }
        }
        // Straight out to the edge past other balls, the two lines would have to thread
        // between them: then the empty stretch inside is taken however far round it is.
        let past_balls = others.iter().any(|o| {
            let (v, u) = (*o - mid0, out);
            let along = v.x * u.x + v.y * u.y;
            along > 0.0 && along < d && (v.x * u.y - v.y * u.x).abs() < g * 0.75
        });
        if std::env::var_os("PCBCRAFT_PAIRS_DEBUG").is_some() {
            eprintln!("pair {}: end {e} pads {:.2},{:.2} {:.2},{:.2} g {g:.2} body {:.2},{:.2}-{:.2},{:.2} edge {:.2} out, inner {:?}, past balls {past_balls}, free {}", board.net_name(p), a.shape.c.x, a.shape.c.y, b.shape.c.x, b.shape.c.y, body.lo.x, body.lo.y, body.hi.x, body.hi.y, d, inner.map(|x| (x.1.x, x.1.y, x.0)), free(at));
        }
        if let Some((_, q, dir, dd)) = inner.filter(|x| x.0 < d || past_balls) {
            (at, out, d) = (q, dir, dd);
        } else if !free(at) {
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
    let points = if split {
        // Where the two lines part: each on the side its pin is.
        let side = Pt::new(-out.y, out.x);
        let sp = if (a.shape.c - at).x * side.x + (a.shape.c - at).y * side.y >= 0.0 { 1.0 } else { -1.0 };
        (at + side * (sp * pitch / 2.0), at - side * (sp * pitch / 2.0), at)
    } else {
        (a.shape.c + out * d, b.shape.c + out * d, at)
    };
    (out, points, front)
}

/// The pair's centre line, routed on a copy of the board as one track as wide as both with the
/// gap between them, in a net of its own; or why not, with the router's notes.
fn centre_line(board: &Board, pair: &Pair, ends: &[End; 2]) -> Result<Line, (String, Vec<String>)> {
    let (p, n) = (pair.p, pair.n);
    // The board for the routing: the pair in a net of its own.
    let mut t = board.clone();
    t.tracks.retain(|x| x.net != p && x.net != n);
    t.vias.retain(|x| x.net != p && x.net != n);
    let k = stand_in(&mut t, pair, ends, 1.0);
    let (_, router) = crate::rework::link(&mut t, &[k], pair.fence, pair.params, &mut |_, _| true);
    if crate::drc::check(&t).unconnected.iter().any(|u| u.0 == k) {
        let mut failed = Vec::new();
        if let Some(r) = &router {
            failed.extend(r.warnings.iter().cloned());
            for (_, links) in r.failed() {
                let walled = r.walled.iter().find(|x| x.0 == k).map_or(0, |x| x.1);
                failed.push(if walled >= links { "fixed copper is in the way".into() } else { "other nets are in the way".into() });
            }
        }
        return Err(("no room for the pair's centre line, as wide as both tracks and the gap".into(), failed));
    }
    walk(&t, k, ends).map_err(|why| (why, Vec::new()))
}

/// The pair as one net on `t`, a track as wide as both lines and the gap, from the breakout
/// point of one end to the other's: the net's number. The pair's own copper must be off `t`.
fn stand_in(t: &mut Board, pair: &Pair, ends: &[End; 2], via_room: f64) -> usize {
    let (pitch, w) = (pair.pitch, pair.w);
    let k = t.nets.len();
    t.nets.push("pcbcraft pair".into());
    // The class's rules of layers and vias hold for the centre line too.
    t.add_run_class(NetClass { name: format!("pair {}", pair.class.name), clearance: pair.class.clearance, track_width: pitch + w, via_dia: pair.via_pitch * via_room + pair.vd, via_drill: pair.drill }, &pair.class.name, &[k], false);
    // Each end starts outside its part, at its breakout point. There one small pad of the pair
    // net stands in for the two; the two real pads leave the routing board.
    let local = |part: &crate::board::Part, q: Pt| crate::geom::rot(q - part.pos, -part.rot);
    for end in ends {
        let (a, b) = end.pads;
        let part = &mut t.parts[a.part];
        let m = local(part, end.breakout.2);
        let pad = &mut part.pads[a.pad];
        pad.net = k;
        pad.pos = m;
        // As wide as the centre line: the router leads a track narrower than that out of the pad
        // through a neck, and the line is to start at the pad's middle. The breakout point has
        // room for it.
        pad.hx = (pitch + w) / 2.0;
        pad.hy = (pitch + w) / 2.0;
        pad.r = 0.0;
        // Out of a ball field the pair starts on the layer its way out ends on.
        if let Some(esc) = &end.escape {
            pad.layers = 1 << esc.layer;
            pad.kind = crate::board::PadKind::Smd;
            pad.drill = 0.0;
        }
        // The other pad of the end leaves the board for the routing.
        let gone = &mut t.parts[b.part].pads[b.pad];
        gone.net = crate::board::NO_NET;
        gone.hx = 0.0005;
        gone.hy = 0.0005;
    }
    k
}

/// The centre line out of the copper of net `k` on `t`, from end 0 to end 1, with its pieces in
/// line joined and the grid's tiny jogs at its ends taken out.
fn walk(t: &Board, k: usize, ends: &[End; 2]) -> Result<Line, String> {
    let line: Vec<&Track> = t.tracks.iter().filter(|x| x.net == k).collect();
    let mut adj: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, x) in line.iter().enumerate() {
        adj.entry(key(x.a)).or_default().push(i);
        adj.entry(key(x.b)).or_default().push(i);
    }
    let vias: HashSet<(i64, i64)> = t.vias.iter().filter(|v| v.net == k).map(|v| key(v.pos)).collect();
    let via_at = |q: Pt| vias.contains(&key(q));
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
        return Err(format!("the centre line came out with {} ends, not two: it branches; lay the pair by hand", tips.len()));
    }
    // Which tip is at which end.
    if tips[0].dist(ends[0].breakout.2) > tips[1].dist(ends[0].breakout.2) {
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
        return Err("the centre line does not run as one line from end to end; lay the pair by hand".into());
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
    Ok(Line { pts, layers, vias })
}

/// The two tracks along the centre line, the best of a few ways to end it: the first whose two
/// tracks keep their gap; or the line as it came, or why not.
fn best_offset(board: &Board, pair: &Pair, ends: &[End; 2], line: &Line, yielding: &[usize]) -> Result<(Vec<Track>, Vec<Via>), String> {
    // Other nets' tracks and vias give way, their pads do not.
    let around = Around::new(board).fence(pair.fence).ignoring(&[pair.p, pair.n]).yielding(yielding);
    let mut laid = Err(String::new());
    if let Some(squared) = squared(line, ends, pair.pitch) {
        if let Ok(x) = offset(board, &around, pair, ends, &squared) {
            if apart(pair, ends, &x.0) {
                laid = Ok(x);
            }
        }
    }
    if laid.is_err() {
        for (front, back) in [(true, true), (true, false), (false, true), (false, false)] {
            let q = trim(line, front, back, pair.pitch);
            if (front || back) && q.pts.len() == line.pts.len() {
                continue;
            }
            match offset(board, &around, pair, ends, &q) {
                Ok(x) if apart(pair, ends, &x.0) => {
                    laid = Ok(x);
                    break;
                }
                Ok(x) if !front && !back && laid.is_err() => laid = Ok(x),
                Err(why) if !front && !back && laid.is_err() => laid = Err(why),
                _ => {}
            }
        }
    }
    // Vias at a turn of the line stand too near the other line round the turn: moved onto the
    // straight leg before or after it, side by side across the leg, they keep their distance.
    if laid.as_ref().is_err_and(|why| why.starts_with("the vias where")) {
        // As near the turn as they keep their distance from the other line, and no farther:
        // the routing kept room for them there.
        let least = pair.via_pitch / 2.0 + pair.vd / 2.0 + pair.class.clearance;
        for (step, back_first) in (0..8).flat_map(|i| [(i, true), (i, false)]) {
            let t = least + 0.1 * step as f64;
            let q = vias_on_legs(line, t, back_first);
            if q.pts.len() == line.pts.len() && q.vias == line.vias {
                break;
            }
            if std::env::var_os("PCBCRAFT_PAIRS_DEBUG").is_some() && step == 0 {
                let show = |l: &Line| l.pts.iter().enumerate().map(|(i, p)| format!("({:.2},{:.2}){}{}", p.x, p.y, if l.via_at(*p) { "V" } else { "" }, l.layers.get(i).map_or(String::new(), |x| format!(" L{x}"))) ).collect::<Vec<_>>().join(" ");
                eprintln!("pair {}: vias at turns\n  line {}\n  moved {}", board.net_name(pair.p), show(line), show(&q));
            }
            if let Some(squared) = squared(&q, ends, pair.pitch) {
                if let Ok(x) = offset(board, &around, pair, ends, &squared) {
                    if apart(pair, ends, &x.0) {
                        return Ok(x);
                    }
                }
            }
            match offset(board, &around, pair, ends, &q) {
                Ok(x) => return Ok(x),
                Err(why) => laid = Err(why),
            }
        }
    }
    laid
}

/// The line with each change of layer at a turn moved `t` back along the leg before the turn,
/// or on along the leg after it, where that leg is long enough: the vias then stand on a
/// straight piece, and the turn is taken on one layer.
fn vias_on_legs(line: &Line, t: f64, back_first: bool) -> Line {
    let mut q = line.clone();
    let mut c = q.pts.len().saturating_sub(2);
    while c >= 1 {
        let turn = {
            let (a, b) = (unit(q.pts[c] - q.pts[c - 1]), unit(q.pts[c + 1] - q.pts[c]));
            a.x * b.x + a.y * b.y < 0.9999
        };
        if q.layers[c] != q.layers[c - 1] && q.via_at(q.pts[c]) && turn {
            // A jog of the grid just before the via is no leg: the leg before it is.
            while c >= 2 && q.pts[c - 1].dist(q.pts[c]) < 0.1 && !q.via_at(q.pts[c - 1]) && q.layers[c - 2] == q.layers[c - 1] {
                q.pts.remove(c - 1);
                q.layers.remove(c - 1);
                c -= 1;
            }
            let at = q.pts[c];
            // A leg that ends in another via keeps room for both pairs of vias.
            let room = |i: usize, j: usize| q.pts[i].dist(q.pts[j]) - if q.via_at(q.pts[i]) && i != c { 2.0 * t } else { t };
            let before = room(c - 1, c);
            let after = room(c + 1, c);
            if before > 1e-3 && (back_first || after <= 1e-3) {
                let v = at - unit(at - q.pts[c - 1]) * t;
                q.vias.remove(&key(at));
                q.vias.insert(key(v));
                q.pts.insert(c, v);
                let l = q.layers[c];
                q.layers.insert(c, l);
            } else if after > 1e-3 {
                let v = at + unit(q.pts[c + 1] - at) * t;
                q.vias.remove(&key(at));
                q.vias.insert(key(v));
                q.pts.insert(c + 1, v);
                let l = q.layers[c - 1];
                q.layers.insert(c, l);
            }
        }
        c -= 1;
    }
    q
}

/// The line without a jog of the grid at its front and its back, shorter than half the pitch:
/// moved out to the sides it turns into a zigzag of acute corners, and its direction can put a
/// pad on the wrong side of the line. The leads into the pads then go from where it ends.
fn trim(line: &Line, front: bool, back: bool, pitch: f64) -> Line {
    let mut q = line.clone();
    while front && q.pts.len() > 2 && q.pts[0].dist(q.pts[1]) < pitch / 2.0 && q.layers[0] == q.layers[1] && !q.via_at(q.pts[1]) {
        q.pts.remove(0);
        q.layers.remove(0);
    }
    while back && q.pts.len() > 2 && q.pts[q.pts.len() - 1].dist(q.pts[q.pts.len() - 2]) < pitch / 2.0 && q.layers[q.layers.len() - 1] == q.layers[q.layers.len() - 2] && !q.via_at(q.pts[q.pts.len() - 2]) {
        q.pts.pop();
        q.layers.pop();
    }
    q
}

/// The best ends: the line comes straight out of the pads to the middle between them, then over
/// to where the router's line runs in a step of 45 degrees, wherever the grid put it. Leading out
/// of the pads square, the two tracks cannot come nearer than their pitch. None when either end
/// will not take it.
fn squared(line: &Line, ends: &[End; 2], pitch: f64) -> Option<Line> {
    let mut q = line.clone();
    let front = square(&mut q, ends[0].breakout.2, ends[0].out, pitch);
    q.reverse();
    let back = square(&mut q, ends[1].breakout.2, ends[1].out, pitch);
    q.reverse();
    (front && back).then_some(q)
}

/// [`squared`] at the front of `q`, from `mid` the way `out`.
fn square(q: &mut Line, mid: Pt, out: Pt, pitch: f64) -> bool {
    while q.pts.len() > 2 && q.pts[0].dist(q.pts[1]) < pitch / 2.0 && q.layers[0] == q.layers[1] && !q.via_at(q.pts[1]) {
        q.pts.remove(0);
        q.layers.remove(0);
    }
    let (a, b) = (q.pts[0], q.pts[1]);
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
    q.pts.splice(0..1, head);
    let l0 = q.layers[0];
    q.layers.splice(0..0, std::iter::repeat_n(l0, n - 1));
    true
}

/// The two tracks along a centre line, with the vias and the leads into the pads; or why not.
fn offset(board: &Board, around: &Around, pair: &Pair, ends: &[End; 2], line: &Line) -> Result<(Vec<Track>, Vec<Via>), String> {
    let (p, n, w, vd, drill, clearance) = (pair.p, pair.n, pair.w, pair.vd, pair.drill, pair.class.clearance);
    let (pts, layers) = (&line.pts, &line.layers);
    // A micrometre more than the gap: the corners and the file's rounding must not bring the two
    // tracks nearer than the gap that was asked (0.189 where 0.19 is checked).
    let s = pair.pitch / 2.0 + 0.0005;
    let nl = board.layers.len();
    // Which side each net runs on: as its pad stands beside the start of the line. At the
    // other end it must stand on the same side, or the two would have to cross.
    // An end that fans out (its pins far apart, a ball field) takes the two lines to their
    // pins on their own, through vias, so they may cross there: the side is the other end's,
    // and two such ends need none (PCB-467).
    let last = pts.len() - 1;
    let sp = if ends[0].split && !ends[1].split { side_of(ends[1].breakout.0, pts[last], unit(pts[last] - pts[last - 1])) } else { side_of(ends[0].breakout.0, pts[0], unit(pts[1] - pts[0])) };
    if !ends[0].split && !ends[1].split && side_of(ends[1].breakout.0, pts[last], unit(pts[last] - pts[last - 1])) != sp {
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
    let reach = vd / 2.0 + w / 2.0 + clearance;
    // Nor too near the copper and holes of other nets, the edge or a keep-out: a via goes through
    // every layer.
    let clear_of_others = |v: Pt| around.free(board, Piece::Via { at: v, dia: vd, drill }, p);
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
        // Then any way across, in steps of 15 degrees: at a sharp turn neither normal leaves
        // room, but a slant between them may.
        let slants: Vec<Pt> = (0..12).map(|i| {
            let a = std::f64::consts::PI * i as f64 / 12.0;
            Pt::new(a.cos(), a.sin())
        }).collect();
        let pick = [1.0, 1.25, 1.5]
            .iter()
            .flat_map(|k| choices.iter().map(move |d| (*d, pair.via_pitch / 2.0 * k)))
            .chain([1.0, 1.25].iter().flat_map(|k| slants.iter().map(move |d| (*d, pair.via_pitch / 2.0 * k))))
            .find(|&(d, h)| clear(d, h));
        if pick.is_none() && std::env::var_os("PCBCRAFT_PAIRS_DEBUG").is_some() {
            // Why not: for the mean normal, what each via comes too near.
            for k in [1.0, 1.25] {
                let half = pair.via_pitch / 2.0 * k;
                for &(mine, other) in &[(sp, -sp), (-sp, sp)] {
                    let v = pts[c] + m * (mine * half);
                    let ov = pts[c] + m * (other * half);
                    let lanes = (0..last).map(|j| crate::geom::dist_pt_seg(v, lane(other, j), lane(other, j + 1))).fold(f64::MAX, f64::min);
                    let lead = crate::geom::dist_pt_seg(v, lane(other, c), ov);
                    eprintln!("  via at ({:.2},{:.2}) k {k}: other lane {:.3}, lead {:.3}, need {:.3}, others clear {}", v.x, v.y, lanes, lead, reach, clear_of_others(v));
                }
            }
        }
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
        let pad_of = |e: usize| if net == p { (ends[e].pads.0, ends[e].breakout.0) } else { (ends[e].pads.1, ends[e].breakout.1) };
        for (e, i, l) in [(0, 0, layers[0]), (1, last, layers[last - 1])] {
            if ends[e].split {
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
}

/// Do the two keep the gap from each other and from the other's pads?
fn apart(pair: &Pair, ends: &[End; 2], tracks: &[Track]) -> bool {
    let (tp, tn): (Vec<&Track>, Vec<&Track>) = tracks.iter().partition(|x| x.net == pair.p);
    let tracks_ok = tp.iter().all(|a| tn.iter().all(|b| a.layer != b.layer || crate::geom::dist_seg_seg(a.a, a.b, b.a, b.b) - (a.width + b.width) / 2.0 >= pair.gap - 1e-6));
    let clearance = pair.class.clearance;
    let pads_ok = ends.iter().all(|end| {
        let (pa, na) = end.pads;
        tp.iter().all(|x| na.layers & (1 << x.layer) == 0 || na.shape.dist_seg(x.a, x.b) - x.width / 2.0 >= clearance - 1e-6)
            && tn.iter().all(|x| pa.layers & (1 << x.layer) == 0 || pa.shape.dist_seg(x.a, x.b) - x.width / 2.0 >= clearance - 1e-6)
    });
    tracks_ok && pads_ok
}

/// The fan-out, the pair laid from `t0` on: from where the pair ends, each line to its pin, the
/// pair itself held (by rework::link, as the nets' own copper); or why not, the board's copper
/// then to be put back by the caller.
fn fan_out(board: &mut Board, pair: &Pair, ends: &[End; 2], t0: usize) -> Result<(), String> {
    let (p, n, vd) = (pair.p, pair.n, pair.vd);
    // Out of a ball field the lines go between the balls, not under them: every other ball
    // there that has no way out yet keeps the room for a via in it on the layers below
    // (PCB-443). A line led straight under the rows would take that room from the
    // neighbours, and their nets would find themselves walled in.
    let mut fence = pair.fence.to_vec();
    fence.extend(via_sites(board, &ends.iter().filter(|end| end.split).flat_map(|end| [end.pads.0.part, end.pads.1.part]).collect::<Vec<_>>(), &[p, n], vd, pair.class.clearance, pair.params.fanout_pitch));
    // When the lines find no way out with that room kept, they take it (PCB-485): a pair left
    // unlaid serves the neighbours no better.
    let before = board.clone();
    let first = fan_out_within(board, pair, ends, t0, &fence);
    if first.is_err() && fence.len() > pair.fence.len() {
        *board = before;
        return fan_out_within(board, pair, ends, t0, pair.fence);
    }
    first
}

/// The fan-out of [`fan_out`], its new copper kept out of `fence`.
fn fan_out_within(board: &mut Board, pair: &Pair, ends: &[End; 2], t0: usize, fence: &[Keepout]) -> Result<(), String> {
    let (p, n, w, vd) = (pair.p, pair.n, pair.w, pair.vd);
    // The lines of the fan-out are the pair's: its width and its vias, not the class's.
    let classes_before = board.keep_classes();
    board.add_run_class(NetClass { name: format!("pair {}", pair.class.name), clearance: pair.class.clearance, track_width: w, via_dia: vd, via_drill: pair.drill }, &pair.class.name, &[p, n], false);
    // One end at a time, the pad of each line at the other end standing in meanwhile as a
    // speck at the pair's end on this side: each line goes from its pin to the pair, not past
    // it to the pin at the far end, which would leave the pair side by side leading nowhere.
    let laid: Vec<Track> = board.tracks[t0..].to_vec();
    for e in (0..2).filter(|&e| ends[e].split) {
        let far = [ends[1 - e].pads.0, ends[1 - e].pads.1];
        let was: Vec<crate::board::Pad> = far.iter().map(|x| board.parts[x.part].pads[x.pad].clone()).collect();
        for (x, net) in far.into_iter().zip([p, n]) {
            // The end of this line's copper nearest to where the pair ends on this side.
            let Some((tip, layer)) = laid.iter().filter(|t| t.net == net).flat_map(|t| [(t.a, t.layer), (t.b, t.layer)]).min_by(|u, v| u.0.dist(ends[e].breakout.2).total_cmp(&v.0.dist(ends[e].breakout.2))) else { continue };
            let part = &mut board.parts[x.part];
            let at = crate::geom::rot(tip - part.pos, -part.rot);
            let pad = &mut part.pads[x.pad];
            (pad.pos, pad.hx, pad.hy, pad.r, pad.kind, pad.layers) = (at, w / 4.0, w / 4.0, 0.0, crate::board::PadKind::Smd, 1 << layer);
        }
        let _ = crate::rework::link(board, &[p, n], fence, pair.params, &mut |_, _| true);
        for (x, pad) in far.into_iter().zip(was) {
            board.parts[x.part].pads[x.pad] = pad;
        }
    }
    classes_before.restore(board);
    // Where a line of the fan-out met the pair's end part-way, the bit beyond leads nowhere.
    crate::drc::drop_dangling(board, &[p, n]);
    let open: Vec<String> = crate::drc::check(board).unconnected.iter().filter(|u| u.0 == p || u.0 == n).map(|u| board.net_name(u.0).to_string()).collect();
    if !open.is_empty() {
        return Err(format!(
            "the pair came side by side to the front of the part whose pins stand apart, but {} found no way from there to its pin: lay the fan-out by hand, or make room between the pins",
            open.join(" and ")
        ));
    }
    Ok(())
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
