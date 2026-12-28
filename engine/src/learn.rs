// SPDX-License-Identifier: Apache-2.0
//! A via of its own beside a walled pad: the last step of `route --learn` (GitHub #19), and of
//! every whole routing that leaves nets open (PCB-537).
//!
//! A pad that the routing left walled in (every way out of it ends within a short way) gets a
//! via set beside it, joined to its middle by a short track on its own layer. The places tried
//! are eight directions round the pad at three distances past the gap a via keeps from a pad,
//! on many cores side by side. What other nets have in the way of the new copper is taken up,
//! and those nets are routed again with the pad's own. A try is kept when the board then has
//! fewer open links (faults weighing fifty), or as many and fewer pads walled in: a net whose
//! ends must all get out before it can join gains nothing until the last one is out. The board
//! kept is the start for the next pad.

use crate::board::{AbsPad, Board, PadKind, Track, Via};
use crate::drc;
use crate::geom::{dist_pt_seg, rot, Pt};
use crate::link;
use crate::route::RouteParams;
use std::time::{Duration, Instant};

/// How a board stands: open links, faults, and pads walled in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Score {
    pub open: usize,
    pub faults: usize,
    pub walled: usize,
}

impl Score {
    /// Open links, a fault as fifty of them.
    pub fn value(&self) -> usize {
        self.open + 50 * self.faults
    }

    /// Better than `o`: less by value, or as much and fewer pads walled in.
    pub fn better(&self, o: &Score) -> bool {
        self.value() < o.value() || (self.value() == o.value() && self.walled < o.walled)
    }
}

fn faults(chk: &drc::Report) -> usize {
    chk.violations.iter().filter(|v| crate::drc::is_fault(v.kind)).count()
}

/// The pads walled in at the ends of the open links, as (part, pad).
pub fn walled(b: &Board, chk: &drc::Report) -> Vec<(usize, usize)> {
    let mut nets: Vec<usize> = chk.unconnected.iter().map(|u| u.0).collect();
    nets.sort_unstable();
    nets.dedup();
    let mut out = Vec::new();
    for n in nets {
        for w in link::walled_pads(b, chk, n) {
            if !out.contains(&w) {
                out.push(w);
            }
        }
    }
    out
}

pub fn score(b: &Board) -> Score {
    let chk = drc::check(b);
    Score { open: chk.airwires.len(), faults: faults(&chk), walled: walled(b, &chk).len() }
}

/// One way out to try: a track from a point in the pad to a point beside it, and a via there or,
/// for a pad that only wants a thin way past its neighbours, none.
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub from: Pt,
    pub to: Pt,
    pub width: f64,
    pub layer: usize,
    pub via: bool,
}

/// As many ways out of one pad are tried at the most.
const MOST: usize = 24;
/// With fewer places than this clear of the pads around, the ring of eight directions is not all
/// there is: more are looked for.
const FEW: usize = 6;

/// The least width a track may leave a pad of `net` at: the project's own, never under 0.1 mm;
/// where the project names none, 0.127 mm, or its class where that is thinner.
fn least_width(b: &Board, class: f64) -> f64 {
    let w = if b.rules.min_track > 0.0 { b.rules.min_track } else { 0.127 };
    w.max(0.1).min(class)
}

/// The ways out of a surface pad that keep clear of what stays whatever is laid again: pads of
/// other nets and the board's edge. Vias in eight directions in the pad's own frame, each past
/// the pad's edge by the gap a via keeps from a pad and the via's half, then 0.15 and 0.3 mm
/// farther. Where few of those are clear, also from the ends of a long pad, in 24 directions,
/// farther out and through a neck. Then necks alone, without a via, for a pad the class's track
/// does not leave.
pub fn spots(b: &Board, part: usize, pad: usize) -> Vec<Spot> {
    let pads = b.abs_pads();
    let Some(ap) = pads.iter().find(|a| a.part == part && a.pad == pad) else { return Vec::new() };
    if ap.kind != PadKind::Smd || ap.layers == 0 {
        return Vec::new();
    }
    let layer = ap.layers.trailing_zeros() as usize;
    let c = b.class_of(ap.net);
    let sh = ap.shape;
    let past = drc::via_pad_gap(b, ap.layers) + c.via_dia / 2.0 + 0.01;
    // How far the pad's edge is from a point in it, that way.
    let edge = |from: Pt, u: Pt| {
        let (mut lo, mut hi) = (0.0, 2.0 * sh.hx.hypot(sh.hy) + 1.0);
        for _ in 0..30 {
            let m = (lo + hi) / 2.0;
            if sh.sdf(from + u * m) < 0.0 {
                lo = m;
            } else {
                hi = m;
            }
        }
        hi
    };
    let way = |k: usize, of: usize| {
        let a = k as f64 * std::f64::consts::TAU / of as f64;
        rot(Pt::new(a.cos(), a.sin()), sh.rot)
    };
    let mut out: Vec<Spot> = Vec::new();
    for k in 0..8 {
        let u = way(k, 8);
        for extra in [0.0, 0.15, 0.3] {
            out.push(Spot { from: sh.c, to: sh.c + u * (edge(sh.c, u) + past + extra), width: c.track_width, layer, via: true });
        }
    }
    out.retain(|s| clear_of_fixed(b, &pads, ap, s));
    if out.len() >= FEW {
        return out;
    }
    // The pad's middle, and for a long pad the middles of its round ends.
    let (l, u) = if sh.hx >= sh.hy { (sh.hx - sh.hy, Pt::new(1.0, 0.0)) } else { (sh.hy - sh.hx, Pt::new(0.0, 1.0)) };
    let mut from = vec![sh.c];
    if l > 0.05 {
        let u = rot(u, sh.rot);
        from.extend([sh.c + u * l, sh.c - u * l]);
    }
    // Widest first: a neck only where the class's track does not go.
    let least = least_width(b, c.track_width);
    let mut widths = vec![c.track_width, c.track_width.min((2.0 * sh.hx.min(sh.hy)).max(least)), least];
    widths.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let mut more: Vec<(f64, Spot)> = Vec::new();
    for &f in &from {
        for k in 0..24 {
            let u = way(k, 24);
            let e = edge(f, u);
            for i in 0..12 {
                let far = past + 0.1 * i as f64;
                let to = f + u * (e + far);
                if let Some(s) = widths.iter().map(|&width| Spot { from: f, to, width, layer, via: true }).find(|s| clear_of_fixed(b, &pads, ap, s)) {
                    more.push((far, s));
                    break;
                }
            }
        }
    }
    more.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Places next to each other are the same way out: one of them will do.
    for (_, s) in more {
        if out.len() < MOST * 2 / 3 && out.iter().all(|o| o.to.dist(s.to) > 0.25) {
            out.push(s);
        }
    }
    // A neck alone, as far as a track of the class may go on from its end.
    for &f in &from {
        for k in 0..16 {
            let u = way(k, 16);
            let e = edge(f, u);
            for &width in &widths[1..] {
                let long = [0.5, 1.0, 1.5].into_iter().map(|d| Spot { from: f, to: f + u * (e + d), width, layer, via: false }).take_while(|s| clear_of_fixed(b, &pads, ap, s)).last();
                if let Some(s) = long {
                    if out.len() < MOST && out.iter().filter(|o| !o.via).all(|o| o.to.dist(s.to) > 0.25) {
                        out.push(s);
                    }
                    break;
                }
            }
        }
    }
    out
}

/// Whether a way out keeps its clearance from pads of other nets and from the board's edge, and
/// its via the gap a via keeps from the pads of its own net.
fn clear_of_fixed(b: &Board, pads: &[AbsPad], ap: &AbsPad, s: &Spot) -> bool {
    let n = ap.net;
    let c = b.class_of(n);
    let vr = c.via_dia / 2.0;
    let clr = |m: usize| c.clearance.max(b.class_of(m).clearance);
    let own_hole = b.hole_room(&Via { pos: s.to, dia: c.via_dia, drill: c.via_drill, net: n, span: None, locked: false });
    let out = if s.via { vr } else { s.width / 2.0 };
    if !b.holds(s.to) || b.edges.iter().any(|(a, e)| dist_pt_seg(s.to, *a, *e) < b.rules.edge_clearance + out) {
        return false;
    }
    pads.iter().all(|q| {
        let d_via = q.shape.sdf(s.to) - vr;
        if q.net != n {
            let need = clr(q.net).max(b.pad_gap(n, q));
            (!s.via || d_via >= need.max(own_hole)) && (q.layers & (1 << s.layer) == 0 || q.shape.dist_seg(s.from, s.to) - s.width / 2.0 >= need - 1e-6)
        } else {
            !s.via || (q.part == ap.part && q.pad == ap.pad) || q.kind != PadKind::Smd || d_via >= drc::via_pad_gap(b, q.layers)
        }
    })
}

/// What became of one try.
pub struct Tried {
    pub board: Board,
    pub score: Score,
    /// Nets taken up for the new copper and routed again.
    pub moved: Vec<usize>,
    pub spot: Spot,
}

/// Lay the way out `spot`, take up what of other nets is in its way, route those nets and the
/// pad's own again, and score the board. None where the new copper would stand on locked copper;
/// clear of the pads and the edge it is already ([`spots`]).
pub fn try_spot(b: &Board, part: usize, pad: usize, spot: Spot, p: &RouteParams) -> Option<Tried> {
    let n = b.parts[part].pads[pad].net;
    let c = b.class_of(n);
    let (w, vr) = (spot.width, c.via_dia / 2.0);
    let nl = b.layers.len();
    let track = Track { a: spot.from, b: spot.to, width: w, layer: spot.layer, net: n, locked: false };
    let via = Via { pos: spot.to, dia: c.via_dia, drill: c.via_drill, net: n, span: None, locked: false };
    // What the new via's hole asks of other nets' copper beyond the clearance.
    let own_hole = b.hole_room(&via);
    let clr = |m: usize| c.clearance.max(b.class_of(m).clearance);
    // Copper of other nets in the way: taken up, unless locked.
    let mut s = b.clone();
    let mut moved: Vec<usize> = Vec::new();
    let mut keep_t = vec![true; s.tracks.len()];
    for (i, t) in s.tracks.iter().enumerate().filter(|(_, t)| t.net != n) {
        let near_via = spot.via && dist_pt_seg(spot.to, t.a, t.b) - t.width / 2.0 - vr < clr(t.net).max(own_hole);
        let near_track = t.layer == spot.layer && crate::geom::dist_seg_seg(track.a, track.b, t.a, t.b) - (t.width + w) / 2.0 < clr(t.net);
        if near_via || near_track {
            if t.locked {
                return None;
            }
            keep_t[i] = false;
            moved.push(t.net);
        }
    }
    let mut keep_v = vec![true; s.vias.len()];
    for (i, v) in s.vias.iter().enumerate().filter(|(_, v)| v.net != n) {
        let near_via = spot.via && (v.pos.dist(spot.to) - v.dia / 2.0 - vr < clr(v.net).max(own_hole).max(b.hole_room(v)) || v.pos.dist(spot.to) - (v.drill + via.drill) / 2.0 < b.rules.hole_to_hole);
        let near_track = v.layer_mask(nl) & (1 << spot.layer) != 0 && dist_pt_seg(v.pos, track.a, track.b) - v.dia / 2.0 - w / 2.0 < clr(v.net).max(b.hole_room(v));
        if near_via || near_track {
            if v.locked {
                return None;
            }
            keep_v[i] = false;
            moved.push(v.net);
        }
    }
    let mut k = keep_t.iter();
    s.tracks.retain(|_| *k.next().unwrap());
    let mut k = keep_v.iter();
    s.vias.retain(|_| *k.next().unwrap());
    moved.sort_unstable();
    moved.dedup();
    drc::drop_dangling(&mut s, &moved);
    // The new copper is held while the nets are routed again, so that the routing builds on it.
    s.tracks.push(Track { locked: true, ..track });
    if spot.via {
        s.vias.push(Via { locked: true, ..via });
    }
    let mut nets = vec![n];
    nets.extend(moved.iter().copied());
    let ask = link::Ask { nets, ..Default::default() };
    link::run(&mut s, &ask, p, &|_| {});
    for t in s.tracks.iter_mut().filter(|t| t.net == n && t.a == track.a && t.b == track.b) {
        t.locked = false;
    }
    for v in s.vias.iter_mut().filter(|v| v.net == n && v.pos == spot.to) {
        v.locked = false;
    }
    // A way out the routing did not go on from is none: it goes, and what is left is scored as
    // the other nets were laid again. A pad is out of its wall only by a way that goes on.
    let is_stub = |t: &Track| t.net == n && t.a == track.a && t.b == track.b;
    let ends_there = if spot.via {
        drc::dangling_vias(&s).iter().any(|&(i, _, _)| s.vias[i].net == n && s.vias[i].pos == spot.to)
    } else {
        !s.tracks.iter().any(|t| t.net == n && t.layer == spot.layer && !is_stub(t) && dist_pt_seg(spot.to, t.a, t.b) <= t.width / 2.0) && !s.vias.iter().any(|v| v.net == n && v.pos.dist(spot.to) <= v.dia / 2.0)
    };
    if ends_there {
        s.vias.retain(|v| !(spot.via && v.net == n && v.pos == spot.to));
        s.tracks.retain(|t| !is_stub(t));
        drc::drop_dangling(&mut s, &[n]);
    }
    let score = score(&s);
    Some(Tried { board: s, score, moved, spot })
}

/// A routing that only has to tell whether a way out is worth it: a few rounds, no tidying and
/// no time for the net that does not go.
fn quick(p: &RouteParams) -> RouteParams {
    RouteParams { max_iter: p.max_iter.min(8), optimize_passes: 0, centre: false, rescue_seconds: 0.05, ..p.clone() }
}

/// The tries of every spot round a pad, `cores` at a time, each routed quickly; the best that
/// betters `now` is then laid again with the whole of `p`, and the better of the two is it. Past
/// `until` no more are begun.
pub fn best_for_pad(b: &Board, part: usize, pad: usize, now: &Score, p: &RouteParams, cores: usize, until: Option<Instant>) -> Option<Tried> {
    let all = spots(b, part, pad);
    let q = quick(p);
    let mut best: Option<Tried> = None;
    for chunk in all.chunks(cores.max(1)) {
        if until.is_some_and(|t| Instant::now() > t) {
            break;
        }
        let tries: Vec<Tried> = std::thread::scope(|s| {
            let hs: Vec<_> = chunk.iter().map(|&spot| s.spawn({ let q = &q; move || try_spot(b, part, pad, spot, q) })).collect();
            hs.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
        });
        for t in tries {
            let bar = best.as_ref().map(|x| x.score).unwrap_or(*now);
            if t.score.better(&bar) {
                best = Some(t);
            }
        }
    }
    let first = best?;
    match try_spot(b, part, pad, first.spot, p) {
        Some(t) if !first.score.better(&t.score) => Some(t),
        _ => Some(first),
    }
}

/// A via beside each pad still walled in, one pad after the other, each on the board the one
/// before left, for `seconds` at the most. Returns how the board stood before and stands now, and
/// how many vias were kept; None where no pad is walled in. What it does is told to `say`.
pub fn beside_walled(b: &mut Board, p: &RouteParams, cores: usize, seconds: f64, say: &dyn Fn(String)) -> Option<(Score, Score, usize)> {
    let mut todo = walled(b, &drc::check(b));
    if todo.is_empty() {
        return None;
    }
    let until = Instant::now() + Duration::from_secs_f64(seconds.max(0.0));
    let first = score(b);
    let (mut now, mut gained) = (first, 0);
    say(format!("learn      {} pad(s) still walled in: a via beside each tried, {cores} place(s) side by side", todo.len()));
    // Once more round what is left as long as a round gains: a pad freed moves copper that may
    // have walled in another.
    'rounds: loop {
        let before = gained;
        for (i, &(q, d)) in todo.iter().enumerate() {
            if Instant::now() > until {
                say(format!("learn      time up after {i} of {} pad(s)", todo.len()));
                break 'rounds;
            }
            if let Some(t) = best_for_pad(b, q, d, &now, p, cores, Some(until)) {
                say(line(b, q, d, &now, &t));
                now = t.score;
                *b = t.board;
                gained += 1;
            }
        }
        if gained == before {
            break;
        }
        todo = walled(b, &drc::check(b));
    }
    say(format!("learn      vias beside walled pads: {gained} kept; open {} → {}, walled pads {} → {}", first.open, now.open, first.walled, now.walled));
    Some((first, now, gained))
}

/// One line of what a pad gained.
pub fn line(b: &Board, part: usize, pad: usize, before: &Score, t: &Tried) -> String {
    let moved: Vec<&str> = t.moved.iter().map(|&n| b.net_name(n)).collect();
    format!(
        "learn      via beside {}.{} at ({:.2}, {:.2}): open {} → {}, walled pads {} → {}{}",
        b.parts[part].refdes,
        b.parts[part].pads[pad].name,
        t.spot.to.x,
        t.spot.to.y,
        before.open,
        t.score.open,
        before.walled,
        t.score.walled,
        if moved.is_empty() { String::new() } else { format!(", {} routed again", moved.join(" ")) }
    )
}
