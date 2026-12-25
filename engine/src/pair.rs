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
    /// Of [`Self::joined`], those more than [`TERMINATOR`] from both ends: they hang off the
    /// pair on branches.
    pub branches: Vec<String>,
    /// Refused because the two would have to cross: no other way of laying it is tried.
    pub cross: bool,
    /// How it was laid, when not side by side all the way (a pair too short for its centre line).
    pub note: Option<String>,
}

/// Lay `p` and `n` as a pair of tracks `w` wide, `gap` apart, with vias of `vd` and `drill`.
/// Their own copper, but for what is locked, must be taken up first. The new copper is added to
/// the board; nothing else changes.
pub fn route(board: &mut Board, p: usize, n: usize, size: (f64, f64, f64, f64), fence: &[Keepout], params: &RouteParams) -> PairReport {
    let pads = board.abs_pads();
    let (pp, np): (Vec<_>, Vec<_>) = (pads.iter().filter(|a| a.net == p).collect(), pads.iter().filter(|a| a.net == n).collect());
    if pp.len() <= 2 && np.len() <= 2 {
        return route_two(board, p, n, size, fence, params, &[], &[]);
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
    // A terminating resistor across the pair just in front of one chip's two pins: the pair
    // leaves the chip's pins the other way, in under the chip between its rows, as one would
    // lay it by hand, and the resistor is joined to the pins after, straight out of them
    // (PCB-505). Come into the resistor from beyond, the pair would have turned round and
    // its two lines would stand the wrong way at the far end.
    let mut away: Vec<(usize, Pt)> = Vec::new();
    let at = |q: usize, d: usize| pads.iter().find(|a| a.part == q && a.pad == d).map(|a| a.shape.c).unwrap_or_default();
    for e in 0..2 {
        let chip = ends[e];
        let (cp, cn) = (at(chip.0, chip.1), at(chip.0, chip.2));
        let near = |c: &&(usize, usize, usize)| at(c.0, c.1).dist(cp) <= TERMINATOR && at(c.0, c.2).dist(cn) <= TERMINATOR && board.parts[c.0].pads.len() == 2;
        if let Some(t) = couples[2..].iter().filter(near).min_by(|x, y| (at(x.0, x.1).dist(cp) + at(x.0, x.2).dist(cn)).total_cmp(&(at(y.0, y.1).dist(cp) + at(y.0, y.2).dist(cn)))) {
            away.push((chip.0, (at(t.0, t.1) + at(t.0, t.2)) * 0.5));
        }
    }
    let is_end = |q: usize, d: usize| ends.iter().any(|e| e.0 == q && (e.1 == d || e.2 == d));
    // The other pads out of the two nets while the pair is laid: copper of no net to keep clear of.
    let others: Vec<(usize, usize, usize)> = pp.iter().chain(np.iter()).filter(|a| !is_end(a.part, a.pad)).map(|a| (a.part, a.pad, a.net)).collect();
    // A pad away from both ends (an ESD array on the way, a probe across the board) hangs off
    // the pair on a branch: named, for a fast pair is to run through it in turn (PCB-505).
    let end_pads: Vec<Pt> = ends.iter().flat_map(|e| [at(e.0, e.1), at(e.0, e.2)]).collect();
    let branches: Vec<String> = others.iter().filter(|&&(q, d, _)| end_pads.iter().all(|c| c.dist(at(q, d)) > TERMINATOR)).map(|&(q, d, _)| format!("{}.{}", board.parts[q].refdes, board.parts[q].pads[d].name)).collect();
    let mut rep = route_two(board, p, n, size, fence, params, &others, &away);
    if !rep.ok {
        return rep;
    }
    let (t0, v0) = (board.tracks.len(), board.vias.len());
    // A pad of the two nets near a pin the pair ends at, on a layer of both (a terminating
    // resistor in front of the pins), is joined to it straight where the way is clear: the
    // router's grid would go round to come into the pin (PCB-505).
    let now = board.abs_pads();
    let class = board.class_of(p);
    for &(q, d, net) in &others {
        let Some(o) = now.iter().find(|x| x.part == q && x.pad == d) else { continue };
        let Some(pin) = now.iter().filter(|x| x.net == net && is_end(x.part, x.pad) && x.layers & o.layers != 0).min_by(|x, y| x.shape.c.dist(o.shape.c).total_cmp(&y.shape.c.dist(o.shape.c))) else { continue };
        if pin.shape.c.dist(o.shape.c) > TERMINATOR {
            continue;
        }
        let layer = (0..board.layers.len()).find(|l| pin.layers & o.layers & (1 << l) != 0).unwrap_or(0);
        let width = class.track_width.min(2.0 * pin.shape.hx.min(pin.shape.hy)).min(2.0 * o.shape.hx.min(o.shape.hy));
        let around = Around::new(board).fence(fence);
        if around.free(board, Piece::Seg { a: o.shape.c, b: pin.shape.c, width, layer }, net) {
            board.tracks.push(Track { a: o.shape.c, b: pin.shape.c, width, layer, net, locked: false });
        }
    }
    // rework::link holds the pair's own copper while it joins the rest.
    let _ = crate::rework::link(board, &[p, n], fence, params, &mut |_, _| true);
    rep.tracks += board.tracks.len().saturating_sub(t0);
    rep.vias += board.vias.len().saturating_sub(v0);
    let name = |q: usize, d: usize| format!("{}.{}", board.parts[q].refdes, board.parts[q].pads[d].name);
    rep.ends = Some([name(ends[0].0, ends[0].1), name(ends[1].0, ends[1].1)].join(" … "));
    rep.joined = others.iter().map(|&(q, d, _)| name(q, d)).collect();
    rep.branches = branches;
    rep
}

/// The pair being laid, and what the steps of laying it share.
struct Pair<'a> {
    /// The board's pads, as they stood when the pair was begun.
    pads: &'a [AbsPad],
    fence: &'a [Keepout],
    params: &'a RouteParams,
    /// Chips with a terminating resistor in front of the pair's pins: the part, and the middle
    /// of the resistor's pads, which the pair leaves the pins away from.
    away: &'a [(usize, Pt)],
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
}

/// One end of the pair.
struct End<'a> {
    /// Its pad of `p`, and of `n`.
    pads: (&'a AbsPad, &'a AbsPad),
    /// A fan-out: the pair ends at the part's front, and each line goes on to its pin alone.
    split: bool,
    /// The way out of the pads.
    out: Pt,
    /// The two points out of the pads, and the middle between them.
    breakout: (Pt, Pt, Pt),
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

/// Take the pads `others` out of their nets on `board` (`out`), or give them back.
fn set_others(board: &mut Board, others: &[(usize, usize, usize)], out: bool) {
    for &(q, d, net) in others {
        board.parts[q].pads[d].net = if out { 0 } else { net };
    }
}

/// [`route`] for two nets of two pads each, the pads `others` of the two nets left out while the
/// pair's line is found. An end led into side by side that has no room for it (a pin between its
/// two, a part standing just in front) is tried again as a fan-out from the front of its part;
/// a pair too short for a centre line is laid as two tracks at the pair's width (PCB-505).
#[allow(clippy::too_many_arguments)]
fn route_two(board: &mut Board, p: usize, n: usize, size: (f64, f64, f64, f64), fence: &[Keepout], params: &RouteParams, others: &[(usize, usize, usize)], away: &[(usize, Pt)]) -> PairReport {
    let (first, split) = lay(board, p, n, size, fence, params, others, away, [false, false]);
    if first.ok || first.cross {
        return first;
    }
    for force in [[true, false], [false, true], [true, true]] {
        if (0..2).any(|e| force[e] && split[e]) || (0..2).all(|e| force[e] == split[e]) {
            continue;
        }
        let (rep, _) = lay(board, p, n, size, fence, params, others, away, [force[0] || split[0], force[1] || split[1]]);
        if rep.ok {
            return rep;
        }
    }
    if let Some(rep) = short(board, p, n, size, fence, params) {
        return rep;
    }
    first
}

/// A pair whose two ends stand nearer than [`SHORT`]: the two nets linked as plain tracks at the
/// pair's width, kept when both are whole and the board has no new fault. None when not short or
/// not laid that way, the board as it was.
fn short(board: &mut Board, p: usize, n: usize, (w, gap, vd, drill): (f64, f64, f64, f64), fence: &[Keepout], params: &RouteParams) -> Option<PairReport> {
    let pads = board.abs_pads();
    let (pp, np): (Vec<&AbsPad>, Vec<&AbsPad>) = (pads.iter().filter(|a| a.net == p).collect(), pads.iter().filter(|a| a.net == n).collect());
    let far = |v: &[&AbsPad]| v.iter().flat_map(|a| v.iter().map(move |b| a.shape.c.dist(b.shape.c))).fold(0.0, f64::max);
    if pp.len() != 2 || np.len() != 2 || far(&pp).max(far(&np)) > SHORT {
        return None;
    }
    let before = (board.tracks.clone(), board.vias.clone());
    let faults_before = crate::drc::faults(board);
    let class = board.class_of(p);
    let classes_before = board.keep_classes();
    board.add_run_class(NetClass { name: format!("pair {}", class.name), clearance: class.clearance.max(gap), track_width: w, via_dia: vd, via_drill: drill }, &class.name, &[p, n], false);
    let (t0, v0) = (board.tracks.len(), board.vias.len());
    let _ = crate::rework::link(board, &[p, n], fence, params, &mut |_, _| true);
    classes_before.restore(board);
    let open = crate::drc::check(board).unconnected.iter().any(|u| u.0 == p || u.0 == n);
    if open || !crate::drc::new_faults(crate::drc::faults(board), &[p, n], &[&faults_before]).is_empty() {
        (board.tracks, board.vias) = before;
        return None;
    }
    Some(PairReport {
        ok: true,
        note: Some(format!("too short for a pair's centre line (under {SHORT} mm): laid as two tracks {w} mm wide")),
        tracks: board.tracks.len() - t0,
        vias: board.vias.len() - v0,
        ..Default::default()
    })
}

/// How near (mm) a terminating resistor's pads stand to a chip's two pins to be the pair's end.
const TERMINATOR: f64 = 3.0;

/// Below this length (mm) a pair has no room for its centre line between the two ends'
/// breakouts.
const SHORT: f64 = 3.0;

/// One try of [`route_two`]: the ends in `force` fan out whatever their pins; and which ends did.
#[allow(clippy::too_many_arguments)]
fn lay(board: &mut Board, p: usize, n: usize, (w, gap, vd, drill): (f64, f64, f64, f64), fence: &[Keepout], params: &RouteParams, others: &[(usize, usize, usize)], away: &[(usize, Pt)], force: [bool; 2]) -> (PairReport, [bool; 2]) {
    set_others(board, others, true);
    let (rep, split) = lay_within(board, p, n, (w, gap, vd, drill), fence, params, away, force);
    set_others(board, others, false);
    (rep, split)
}

/// [`lay`] with `others` out of their nets.
#[allow(clippy::too_many_arguments)]
fn lay_within(board: &mut Board, p: usize, n: usize, (w, gap, vd, drill): (f64, f64, f64, f64), fence: &[Keepout], params: &RouteParams, away: &[(usize, Pt)], force: [bool; 2]) -> (PairReport, [bool; 2]) {
    let mut rep = PairReport::default();
    let pads = board.abs_pads();
    let class = board.class_of(p);
    let pitch = w + gap;
    let pair = Pair { pads: &pads, fence, params, away, p, n, w, gap, vd, drill, via_pitch: pitch.max(vd + class.clearance), class, pitch };
    let couples = match pair_ends(board, &pair) {
        Ok(x) => x,
        Err(why) => {
            rep.why = Some(why);
            return (rep, [false; 2]);
        }
    };
    let natural = couples.map(|(a, b)| fans_out(board, &pair, a, b));
    let split = [natural[0] || force[0], natural[1] || force[1]];
    let ends: [End; 2] = std::array::from_fn(|e| {
        let (out, breakout) = breakout(board, &pair, &couples, split[e], !natural[e], e);
        End { pads: couples[e], split: split[e], out, breakout }
    });
    let line = match centre_line(board, &pair, &ends) {
        Ok(x) => x,
        Err((why, failed)) => {
            rep.why = Some(why);
            rep.failed = failed;
            return (rep, split);
        }
    };
    let (new_tracks, new_vias) = match best_offset(board, &pair, &ends, &line) {
        Ok(x) => x,
        Err(why) => {
            rep.cross = why.contains("would have to cross");
            rep.why = Some(why);
            return (rep, split);
        }
    };
    rep.tracks = new_tracks.len();
    rep.vias = new_vias.len();
    let before = (board.tracks.clone(), board.vias.clone());
    let faults_before = crate::drc::faults(board);
    let (t0, v0) = (board.tracks.len(), board.vias.len());
    board.tracks.extend(new_tracks);
    board.vias.extend(new_vias);
    if split.iter().any(|x| *x) {
        if let Err(why) = fan_out(board, &pair, &ends, t0) {
            (board.tracks, board.vias) = before;
            rep.why = Some(why);
            return (rep, split);
        }
        rep.tracks = board.tracks.len() - t0;
        rep.vias = board.vias.len() - v0;
    }
    // Laid with a fault of its own (a lead into a pad over the other line's, a via of one too
    // near the other) it is not laid: the board keeps what it had.
    let new: Vec<String> = crate::drc::new_faults(crate::drc::faults(board), &[p, n], &[&faults_before]).into_iter().map(|v| v.what).collect();
    if !new.is_empty() {
        (board.tracks, board.vias) = before;
        rep.why = Some(format!("the pair came out with a fault of its own: {}; lay it by hand there", new.iter().take(3).cloned().collect::<Vec<_>>().join("; ")));
        return (rep, split);
    }
    rep.ok = true;
    (rep, split)
}

/// The two ends of the pair: each pad of the one net with the nearer pad of the other.
fn pair_ends<'a>(board: &Board, pair: &Pair<'a>) -> Result<[(&'a AbsPad, &'a AbsPad); 2], String> {
    let (p, n) = (pair.p, pair.n);
    let (pp, np): (Vec<&AbsPad>, Vec<&AbsPad>) = (pair.pads.iter().filter(|a| a.net == p).collect(), pair.pads.iter().filter(|a| a.net == n).collect());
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
/// `row`: an end that fans out though its pins stand in a row (a try after side by side found no
/// room) leaves its part the way its pads point, as an end led into side by side does.
fn breakout(board: &Board, pair: &Pair, ends: &[(&AbsPad, &AbsPad); 2], split: bool, row: bool, e: usize) -> (Pt, (Pt, Pt, Pt)) {
    let (p, n, pitch, w, clearance) = (pair.p, pair.n, pair.pitch, pair.w, pair.class.clearance);
    let mids = [(ends[0].0.shape.c + ends[0].1.shape.c) * 0.5, (ends[1].0.shape.c + ends[1].1.shape.c) * 0.5];
    let (a, b) = ends[e];
    let part = &board.parts[a.part];
    let body = part.abs_body();
    let mid0 = mids[e];
    let out = if split && !row {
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
        let from_chip = pair.away.iter().find(|x| x.0 == a.part).map(|x| (mid0 - x.1).x * out.x + (mid0 - x.1).y * out.y);
        if match from_chip {
            Some(f) => f < 0.0,
            None if from_body.abs() > 0.05 => from_body < 0.0,
            None => to_far < 0.0,
        } {
            out = out * -1.0;
        }
        out
    };
    let room = body.grow((pitch + w) / 2.0 + clearance);
    // In under the chip: to where the centre line clears the inner ends of its pads.
    let inward = !split && pair.away.iter().any(|x| x.0 == a.part);
    let own: Vec<&AbsPad> = pair.pads.iter().filter(|x| x.part == a.part).collect();
    let clear_inside = |dir: Pt| {
        let r = (pitch + w) / 2.0 + clearance;
        let mut d = 0.0;
        while d < 20.0 && own.iter().any(|x| x.shape.sdf(mid0 + dir * d) < r) {
            d += 0.05;
        }
        d
    };
    let clear_of = |dir: Pt| {
        let mut d = 0.0;
        while d < 20.0 && room.contains(mid0 + dir * d) {
            d += 0.05;
        }
        d
    };
    let mut d = if inward { clear_inside(out) } else { clear_of(out) };
    let mut at = mid0 + out * d;
    let mut out = out;
    // Out of a ball field the pair starts where the board has room for its centre line: the
    // point straight out may be taken by another pair that left the part before it (PCB-474).
    // Then farther out, or aside along the part's side, or out of another side.
    if split {
        // Clear of other nets' copper and holes, the board's edge and keep-outs, and the run's
        // fence.
        let around = Around::new(board).fence(pair.fence).ignoring(&[p, n]);
        let free = |q: Pt| around.free(board, Piece::Disc { at: q, r: (pitch + w) / 2.0, layers: a.layers }, p);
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
    let points = if split {
        // Where the two lines part: each on the side its pin is.
        let side = Pt::new(-out.y, out.x);
        let sp = if (a.shape.c - at).x * side.x + (a.shape.c - at).y * side.y >= 0.0 { 1.0 } else { -1.0 };
        (at + side * (sp * pitch / 2.0), at - side * (sp * pitch / 2.0), at)
    } else {
        (a.shape.c + out * d, b.shape.c + out * d, at)
    };
    (out, points)
}

/// The pair's centre line, routed on a copy of the board as one track as wide as both with the
/// gap between them, in a net of its own; or why not, with the router's notes.
fn centre_line(board: &Board, pair: &Pair, ends: &[End; 2]) -> Result<Line, (String, Vec<String>)> {
    let (p, n, pitch, w) = (pair.p, pair.n, pair.pitch, pair.w);
    // The board for the routing: the pair in a net of its own.
    let mut t = board.clone();
    t.tracks.retain(|x| x.net != p && x.net != n);
    t.vias.retain(|x| x.net != p && x.net != n);
    let k = t.nets.len();
    t.nets.push("pcbcraft pair".into());
    // The class's rules of layers and vias hold for the centre line too.
    // A hundredth of a millimetre over the clearance: the grid lets the line pass a pad at the
    // clearance less a few micrometres, and the tracks moved out from it would keep less (PCB-505).
    t.add_run_class(NetClass { name: format!("pair {}", pair.class.name), clearance: pair.class.clearance + 0.01, track_width: pitch + w, via_dia: pair.via_pitch + pair.vd, via_drill: pair.drill }, &pair.class.name, &[k], false);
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
        // The other pad of the end leaves the board for the routing.
        let gone = &mut t.parts[b.part].pads[b.pad];
        gone.net = crate::board::NO_NET;
        gone.hx = 0.0005;
        gone.hy = 0.0005;
    }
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
/// tracks keep their gap; or the line as it came, or why not. When none keeps it, the same again
/// on the line with its pieces shorter than the pitch between two turns taken out (PCB-505).
fn best_offset(board: &Board, pair: &Pair, ends: &[End; 2], line: &Line) -> Result<(Vec<Track>, Vec<Via>), String> {
    let around = Around::new(board).fence(pair.fence).ignoring(&[pair.p, pair.n]);
    let (kept, laid) = offsets(board, &around, pair, ends, line);
    if let Some(x) = kept {
        return Ok(x);
    }
    if let Some(u) = unjog(line, pair.pitch) {
        if let (Some(x), _) = offsets(board, &around, pair, ends, &u) {
            return Ok(x);
        }
    }
    laid
}

/// Two tracks and their vias as laid along a line.
type Laying = (Vec<Track>, Vec<Via>);
/// The same, or why not.
type Laid = Result<Laying, String>;

/// [`best_offset`] on one line: the tracks that keep their gap, if any way of ending it gives
/// them, and the line as it came (or why not).
fn offsets(board: &Board, around: &Around, pair: &Pair, ends: &[End; 2], line: &Line) -> (Option<Laying>, Laid) {
    if let Some(squared) = squared(line, ends, pair.pitch) {
        if let Ok(x) = offset(board, around, pair, ends, &squared) {
            if apart(pair, ends, &x.0) {
                return (Some(x.clone()), Ok(x));
            }
        }
    }
    let mut laid = Err(String::new());
    for (front, back) in [(true, true), (true, false), (false, true), (false, false)] {
        let q = trim(line, front, back, pair.pitch);
        if (front || back) && q.pts.len() == line.pts.len() {
            continue;
        }
        match offset(board, around, pair, ends, &q) {
            Ok(x) if apart(pair, ends, &x.0) => return (Some(x.clone()), Ok(x)),
            Ok(x) if !front && !back && laid.is_err() => laid = Ok(x),
            Err(why) if !front && !back && laid.is_err() => laid = Err(why),
            _ => {}
        }
    }
    (None, laid)
}

/// The line with each piece between two turns that is shorter than `pitch` taken out, the
/// pieces either side of it carried on to where they meet: moved out to the sides by half the
/// pitch, such a piece turns back on itself on the inside of the turns. Only where the piece
/// lies on the layer of one of its neighbours (no via more nor less) and the meeting point is
/// near. None when there is none.
fn unjog(line: &Line, pitch: f64) -> Option<Line> {
    let mut q = line.clone();
    let mut changed = false;
    let mut i = 1;
    while i + 2 < q.pts.len() {
        let (a, b, c, d) = (q.pts[i - 1], q.pts[i], q.pts[i + 1], q.pts[i + 2]);
        let (u, v) = (b - a, d - c);
        let cross = u.x * v.y - u.y * v.x;
        let same = q.layers[i] == q.layers[i - 1] || q.layers[i] == q.layers[i + 1];
        if b.dist(c) >= pitch || !same || cross.abs() < 1e-9 {
            i += 1;
            continue;
        }
        // Where the line through a, b meets the line through c, d.
        let t = ((c - a).x * v.y - (c - a).y * v.x) / cross;
        let x = a + u * t;
        if x.dist(b) > pitch || x.dist(c) > pitch || t <= 0.0 {
            i += 1;
            continue;
        }
        let changes = q.layers[i - 1] != q.layers[i + 1];
        q.vias.remove(&key(b));
        q.vias.remove(&key(c));
        if changes {
            q.vias.insert(key(x));
        }
        q.pts.splice(i..i + 2, [x]);
        q.layers.remove(i);
        changed = true;
    }
    changed.then_some(q)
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
    // Whether they would cross is told by the way the pair leaves the one end and comes into the
    // other, not by the first and last pieces of the router's line, which may be a jog of the
    // grid at right angles to them (PCB-505).
    let last = pts.len() - 1;
    let side_at = |e: usize| side_of(ends[e].breakout.0, ends[e].breakout.2, if e == 0 { ends[0].out } else { ends[1].out * -1.0 });
    let sp = if ends[0].split && !ends[1].split { side_at(1) } else { side_at(0) };
    if !ends[0].split && !ends[1].split && side_at(0) != side_at(1) {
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
        let pick = [1.0, 1.25, 1.5].iter().flat_map(|k| choices.iter().map(move |d| (*d, pair.via_pitch / 2.0 * k))).find(|&(d, h)| clear(d, h));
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
