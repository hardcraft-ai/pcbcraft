// SPDX-License-Identifier: Apache-2.0
//! Changes to a routed board that leave the rest of it alone.
//!
//! Moving a part by hand used to mean routing the board again. Here the part goes to its new
//! place, the tracks that went to it are taken up, and only its nets are routed again, around the
//! copper that stays.

use crate::board::{Board, NO_NET};
use crate::drc;
use crate::geom::Pt;
use crate::route::{self, IterStat, RouteParams, Router};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default)]
pub struct MoveReport {
    /// Nets that were routed again: the part's own, and those whose copper had to make room.
    pub nets: Vec<usize>,
    /// Of them, nets not on the part: copper in the part's new place, or around it.
    pub others: usize,
    /// How far around the part other nets were taken up to get everything through, mm
    /// (0: only what lay under it).
    pub widened: f64,
    pub tracks_removed: usize,
    pub vias_removed: usize,
    pub tracks_added: usize,
    pub vias_added: usize,
    /// Nets that did not get through, with the links missing.
    pub open: Vec<(usize, usize)>,
    pub ms: u128,
}

fn key(p: Pt) -> (i64, i64) {
    ((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64)
}

/// Move a part and give it its tracks back. Copper of other nets that lies where the part goes
/// is taken up and routed again with the part's own; and when something still does not get
/// through, the nets around the part are taken up too, a little further each time, and the
/// attempt that leaves the least open is kept. Refuses, leaving the board as it was, when the
/// part would lie on another part, on another part's pads, too near the edge or in a keep-out:
/// making room there is a decision for a person. `to` is the new position of the footprint's
/// origin, `rot` its new rotation.
pub fn move_part(board: &mut Board, index: usize, to: Pt, rot: f64, params: &RouteParams, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) -> Result<MoveReport, String> {
    let t0 = std::time::Instant::now();
    if index >= board.parts.len() {
        return Err("no such part".into());
    }
    let before = board.clone();
    let mut best: Option<(Board, MoveReport)> = None;
    for around in [0.0, 2.0, 6.0] {
        let mut trial = before.clone();
        let mut rep = attempt(&before, &mut trial, index, to, rot, around, Some((params, &mut *cb)))?;
        rep.ms = t0.elapsed().as_millis();
        let open: usize = rep.open.iter().map(|o| o.1).sum();
        let done = open == 0;
        if best.as_ref().is_none_or(|(_, b)| open < b.open.iter().map(|o| o.1).sum::<usize>()) {
            best = Some((trial, rep));
        }
        if done {
            break;
        }
    }
    let (result, rep) = best.expect("at least one attempt was made");
    *board = result;
    Ok(rep)
}

/// How a move routes the part's nets again: the parameters, and the listener of the rounds.
type Reroute<'a, 'b> = (&'a RouteParams, &'b mut dyn FnMut(&Router, &IterStat) -> bool);

/// Move a part and leave its nets open: the tracks that went to it are taken up, nothing is laid.
/// For a board that is to be routed later, or by other means. Refuses as [`move_part`] does.
pub fn move_part_unrouted(board: &mut Board, index: usize, to: Pt, rot: f64) -> Result<MoveReport, String> {
    let t0 = std::time::Instant::now();
    if index >= board.parts.len() {
        return Err("no such part".into());
    }
    let before = board.clone();
    let mut trial = before.clone();
    let mut rep = attempt(&before, &mut trial, index, to, rot, 0.0, None)?;
    rep.ms = t0.elapsed().as_millis();
    *board = trial;
    Ok(rep)
}

/// One attempt: `around` mm of other nets' copper about the part is taken up besides what lies
/// under it, and the nets are routed again when `route` gives the parameters for it.
fn attempt(before: &Board, board: &mut Board, index: usize, to: Pt, rot: f64, around: f64, route: Option<Reroute>) -> Result<MoveReport, String> {
    let name = board.parts[index].refdes.clone();
    let old_pads: Vec<(usize, crate::geom::RBox, u32)> = before.abs_pads().into_iter().filter(|p| p.part == index).map(|p| (p.net, p.shape, p.layers)).collect();
    let own: Vec<usize> = {
        let mut v: Vec<usize> = old_pads.iter().map(|p| p.0).filter(|&n| n != NO_NET).collect();
        v.sort();
        v.dedup();
        v
    };
    board.parts[index].pos = to;
    board.parts[index].rot = rot;
    let new_pads: Vec<(usize, crate::geom::RBox, u32)> = board.abs_pads().into_iter().filter(|p| p.part == index).map(|p| (p.net, p.shape, p.layers)).collect();
    let reach = board.parts[index].abs_body().grow(around);

    // Copper of other nets in the way: too near a pad of the part in its new place, or, when
    // the attempt is a wider one, anywhere within reach of the part.
    let near_pad = |p: Pt, q: Pt, half: f64, layers: u32, net: usize| {
        new_pads.iter().any(|(n, shape, pl)| *n != net && pl & layers != 0 && shape.dist_seg(p, q) - half < before.pair_clearance(*n, net) - 1e-9)
    };
    let within = |p: Pt| around > 0.0 && p.x >= reach.lo.x && p.x <= reach.hi.x && p.y >= reach.lo.y && p.y <= reach.hi.y;
    let mut hit_tracks: Vec<usize> = Vec::new();
    let mut hit_vias: Vec<usize> = Vec::new();
    for (i, t) in board.tracks.iter().enumerate() {
        if !own.contains(&t.net) && (near_pad(t.a, t.b, t.width / 2.0, 1 << t.layer, t.net) || within(t.a) || within(t.b)) {
            hit_tracks.push(i);
        }
    }
    for (i, v) in board.vias.iter().enumerate() {
        if !own.contains(&v.net) && (near_pad(v.pos, v.pos, v.dia / 2.0, u32::MAX, v.net) || within(v.pos)) {
            hit_vias.push(i);
        }
    }
    let mut nets = own.clone();
    nets.extend(hit_tracks.iter().map(|&i| board.tracks[i].net));
    nets.extend(hit_vias.iter().map(|&i| board.vias[i].net));
    nets.sort();
    nets.dedup();

    // Take up the copper. A net carried by tracks alone comes up whole. Of a plane net only the
    // lumps that hang on the part's pads or lie in the way: the rest of the net has its own vias
    // to the plane and stays.
    let mut gone_tracks: HashSet<usize> = HashSet::new();
    let mut gone_vias: HashSet<usize> = HashSet::new();
    for &net in &nets {
        let ts: Vec<usize> = (0..board.tracks.len()).filter(|&i| board.tracks[i].net == net).collect();
        let vs: Vec<usize> = (0..board.vias.len()).filter(|&i| board.vias[i].net == net).collect();
        if before.plane_layers(net) == 0 {
            gone_tracks.extend(ts);
            gone_vias.extend(vs);
            continue;
        }
        // Copper hangs together where track ends and vias meet at a point.
        let mut at: HashMap<(i64, i64), Vec<(bool, usize)>> = HashMap::new();
        for &i in &ts {
            at.entry(key(board.tracks[i].a)).or_default().push((true, i));
            at.entry(key(board.tracks[i].b)).or_default().push((true, i));
        }
        for &i in &vs {
            at.entry(key(board.vias[i].pos)).or_default().push((false, i));
        }
        let on_pad = |p: Pt, layers: u32| old_pads.iter().any(|(n, shape, pl)| *n == net && pl & layers != 0 && shape.sdf(p) <= 1e-6);
        let mut stack: Vec<Pt> = Vec::new();
        for &i in &ts {
            let t = &board.tracks[i];
            if on_pad(t.a, 1 << t.layer) || on_pad(t.b, 1 << t.layer) || hit_tracks.contains(&i) {
                stack.extend([t.a, t.b]);
                gone_tracks.insert(i);
            }
        }
        for &i in &vs {
            if on_pad(board.vias[i].pos, u32::MAX) || hit_vias.contains(&i) {
                stack.push(board.vias[i].pos);
                gone_vias.insert(i);
            }
        }
        while let Some(p) = stack.pop() {
            for &(is_track, i) in at.get(&key(p)).map(|v| v.as_slice()).unwrap_or(&[]) {
                if is_track {
                    if gone_tracks.insert(i) {
                        stack.extend([board.tracks[i].a, board.tracks[i].b]);
                    }
                } else {
                    gone_vias.insert(i);
                }
            }
        }
    }
    let (n_tracks, n_vias) = (board.tracks.len(), board.vias.len());
    let mut i = 0;
    board.tracks.retain(|t| {
        i += 1;
        t.locked || !gone_tracks.contains(&(i - 1))
    });
    let mut i = 0;
    board.vias.retain(|v| {
        i += 1;
        v.locked || !gone_vias.contains(&(i - 1))
    });

    // Does it fit? Against the board with the part where it was and the same copper taken up,
    // so that only what the move itself does is counted. Copper in the way is gone by now: what
    // is left to collide with is other parts and their pads.
    let mut was = before.clone();
    was.tracks = board.tracks.clone();
    was.vias = board.vias.clone();
    let (then, now) = (drc::check(&was), drc::check(board));
    let worse = |kind: &str| now.count(kind) > then.count(kind);
    let refusal = if worse("courtyard") {
        Some(format!("{name} would lie on another part there"))
    } else if worse("clearance") {
        Some(format!("{name} would lie too near the pads of another part there"))
    } else if worse("edge") {
        Some(format!("{name} would lie too near the board edge there"))
    } else if worse("keepout") {
        Some(format!("{name} would lie in a keep-out area there"))
    } else {
        None
    };
    if let Some(why) = refusal {
        return Err(why);
    }

    let (kept_tracks, kept_vias) = (board.tracks.len(), board.vias.len());
    let open = match route {
        Some((params, cb)) => {
            let mut p = params.clone();
            p.keep = true;
            p.only_nets = nets.clone();
            route::route(board, &p, cb).failed()
        }
        None => drc::check(board).unconnected.into_iter().filter(|u| nets.contains(&u.0)).collect(),
    };
    Ok(MoveReport {
        others: nets.iter().filter(|n| !own.contains(n)).count(),
        nets,
        widened: around,
        tracks_removed: n_tracks - kept_tracks,
        vias_removed: n_vias - kept_vias,
        tracks_added: board.tracks.len() - kept_tracks,
        vias_added: board.vias.len() - kept_vias,
        open,
        ms: 0,
    })
}

/// Take up a net by hand: all of it when it is carried by tracks alone; of a plane net only the
/// lump of copper that the point `at` (an end of a track, or a via) belongs to, since the rest of
/// the net has its own vias to the plane. Returns how many tracks and vias went.
pub fn rip_at(board: &mut Board, net: usize, at: Pt) -> (usize, usize) {
    let ts: Vec<usize> = (0..board.tracks.len()).filter(|&i| board.tracks[i].net == net).collect();
    let vs: Vec<usize> = (0..board.vias.len()).filter(|&i| board.vias[i].net == net).collect();
    let mut gone_tracks: HashSet<usize> = HashSet::new();
    let mut gone_vias: HashSet<usize> = HashSet::new();
    if board.plane_layers(net) == 0 {
        gone_tracks.extend(ts);
        gone_vias.extend(vs);
    } else {
        let mut ends: HashMap<(i64, i64), Vec<(bool, usize)>> = HashMap::new();
        for &i in &ts {
            ends.entry(key(board.tracks[i].a)).or_default().push((true, i));
            ends.entry(key(board.tracks[i].b)).or_default().push((true, i));
        }
        for &i in &vs {
            ends.entry(key(board.vias[i].pos)).or_default().push((false, i));
        }
        // The track nearest the point starts the lump.
        let start = ts.iter().map(|&i| (crate::geom::dist_pt_seg(at, board.tracks[i].a, board.tracks[i].b), i)).min_by(|a, b| a.0.total_cmp(&b.0));
        let mut stack: Vec<Pt> = Vec::new();
        if let Some((_, i)) = start {
            gone_tracks.insert(i);
            stack.extend([board.tracks[i].a, board.tracks[i].b]);
        }
        while let Some(p) = stack.pop() {
            for &(is_track, i) in ends.get(&key(p)).map(|v| v.as_slice()).unwrap_or(&[]) {
                if is_track {
                    if gone_tracks.insert(i) {
                        stack.extend([board.tracks[i].a, board.tracks[i].b]);
                    }
                } else {
                    gone_vias.insert(i);
                }
            }
        }
    }
    let mut i = 0;
    board.tracks.retain(|t| {
        i += 1;
        t.locked || !gone_tracks.contains(&(i - 1))
    });
    let mut i = 0;
    board.vias.retain(|v| {
        i += 1;
        v.locked || !gone_vias.contains(&(i - 1))
    });
    (gone_tracks.len(), gone_vias.len())
}

/// Route what is open and leave the rest: the nets with a connection missing are routed again
/// around the copper of all the others. For a net carried by tracks alone what is left of it is
/// taken up first; of a plane net the pads that still have their copper keep it. Returns the nets
/// that were routed, and the router for its report.
pub fn complete(board: &mut Board, params: &RouteParams, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) -> (Vec<usize>, Option<Router>) {
    let nets: Vec<usize> = drc::check(board).unconnected.iter().map(|u| u.0).collect();
    if nets.is_empty() {
        return (nets, None);
    }
    let whole: Vec<usize> = nets.iter().cloned().filter(|&n| board.plane_layers(n) == 0).collect();
    board.tracks.retain(|t| t.locked || !whole.contains(&t.net));
    board.vias.retain(|v| v.locked || !whole.contains(&v.net));
    let mut p = params.clone();
    p.keep = true;
    p.only_nets = nets.clone();
    let router = route::route(board, &p, cb);
    (nets, Some(router))
}

/// What `link` did to each net it was given.
#[derive(Debug, Default)]
pub struct LinkReport {
    /// Net, links open before, links open after, pieces of its copper kept, tracks and vias added.
    pub nets: Vec<(usize, usize, usize, usize, usize, usize)>,
    pub ms: u128,
}

/// Add to the copper of `nets` what joins it up, and touch nothing else: their own copper stays
/// as it is and becomes the start of the new, the copper of every other net stays where it is.
/// `fence` are areas the new copper keeps out of (for the time of this routing only). A net that is
/// already whole is left as it is.
pub fn link(board: &mut Board, nets: &[usize], fence: &[crate::board::Keepout], params: &RouteParams, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) -> (LinkReport, Option<Router>) {
    let t0 = std::time::Instant::now();
    let open_of = |b: &Board| -> HashMap<usize, usize> { drc::check(b).unconnected.iter().map(|u| (u.0, u.1)).collect() };
    let before = open_of(board);
    let todo: Vec<usize> = nets.iter().cloned().filter(|n| before.contains_key(n)).collect();
    let mut rep = LinkReport::default();
    let kept_of = |b: &Board, n: usize| b.tracks.iter().filter(|t| t.net == n).count() + b.vias.iter().filter(|v| v.net == n).count();
    let kept: HashMap<usize, usize> = nets.iter().map(|&n| (n, kept_of(board, n))).collect();
    let (t_before, v_before): (HashMap<usize, usize>, HashMap<usize, usize>) =
        (nets.iter().map(|&n| (n, board.tracks.iter().filter(|t| t.net == n).count())).collect(), nets.iter().map(|&n| (n, board.vias.iter().filter(|v| v.net == n).count())).collect());
    let mut router = None;
    if !todo.is_empty() {
        // Their own copper is held for the time of the routing: the router builds on it and
        // takes none of it up.
        let held: HashSet<(i64, i64, i64, i64, usize)> = board
            .tracks
            .iter()
            .filter(|t| !t.locked && todo.contains(&t.net))
            .map(|t| {
                let (a, b) = (key(t.a), key(t.b));
                (a.0, a.1, b.0, b.1, t.net)
            })
            .collect();
        let held_vias: HashSet<((i64, i64), usize)> = board.vias.iter().filter(|v| !v.locked && todo.contains(&v.net)).map(|v| (key(v.pos), v.net)).collect();
        for t in board.tracks.iter_mut().filter(|t| todo.contains(&t.net)) {
            t.locked = true;
        }
        for v in board.vias.iter_mut().filter(|v| todo.contains(&v.net)) {
            v.locked = true;
        }
        let fences = board.keepouts.len();
        board.keepouts.extend(fence.iter().cloned());
        let mut p = params.clone();
        p.keep = true;
        p.only_nets = todo.clone();
        router = Some(route::route(board, &p, cb));
        board.keepouts.truncate(fences);
        for t in board.tracks.iter_mut() {
            let (a, b) = (key(t.a), key(t.b));
            if t.locked && held.contains(&(a.0, a.1, b.0, b.1, t.net)) {
                t.locked = false;
            }
        }
        for v in board.vias.iter_mut() {
            if v.locked && held_vias.contains(&(key(v.pos), v.net)) {
                v.locked = false;
            }
        }
    }
    let after = open_of(board);
    for &n in nets {
        let tracks = board.tracks.iter().filter(|t| t.net == n).count();
        let vias = board.vias.iter().filter(|v| v.net == n).count();
        rep.nets.push((n, before.get(&n).copied().unwrap_or(0), after.get(&n).copied().unwrap_or(0), kept[&n], tracks.saturating_sub(t_before[&n]), vias.saturating_sub(v_before[&n])));
    }
    rep.ms = t0.elapsed().as_millis();
    (rep, router)
}
