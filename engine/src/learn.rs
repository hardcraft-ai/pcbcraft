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

use crate::board::{Board, PadKind, Track, Via};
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

/// One place to try: the via's middle and the layer of the track to it.
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub via: Pt,
    pub layer: usize,
}

/// The places round a surface pad: eight directions in the pad's own frame, each past the pad's
/// edge by the gap a via keeps from a pad and the via's half, then 0.15 and 0.3 mm farther.
pub fn spots(b: &Board, part: usize, pad: usize) -> Vec<Spot> {
    let ap = b.abs_pads().into_iter().find(|a| a.part == part && a.pad == pad);
    let Some(ap) = ap else { return Vec::new() };
    if ap.kind != PadKind::Smd || ap.layers == 0 {
        return Vec::new();
    }
    let layer = ap.layers.trailing_zeros() as usize;
    let c = b.class_of(ap.net);
    let gap = drc::via_pad_gap(b, ap.layers);
    let mut out = Vec::new();
    for k in 0..8 {
        let a = (k as f64) * std::f64::consts::FRAC_PI_4;
        let u = rot(Pt::new(a.cos(), a.sin()), ap.shape.rot);
        // Where the pad's edge is that way.
        let (mut lo, mut hi) = (0.0, ap.shape.hx.max(ap.shape.hy) * 2.0 + 1.0);
        for _ in 0..30 {
            let m = (lo + hi) / 2.0;
            if ap.shape.sdf(ap.shape.c + u * m) < 0.0 {
                lo = m;
            } else {
                hi = m;
            }
        }
        for extra in [0.0, 0.15, 0.3] {
            out.push(Spot { via: ap.shape.c + u * (hi + gap + c.via_dia / 2.0 + 0.01 + extra), layer });
        }
    }
    out
}

/// What became of one try.
pub struct Tried {
    pub board: Board,
    pub score: Score,
    /// Nets taken up for the new copper and routed again.
    pub moved: Vec<usize>,
    pub spot: Spot,
}

/// Set the via at `spot` beside the pad, take up what of other nets is in its way, route those
/// nets and the pad's own again, and score the board. None where the new copper would stand on a
/// pad of another net, on locked copper or too near the edge.
pub fn try_spot(b: &Board, part: usize, pad: usize, spot: Spot, p: &RouteParams) -> Option<Tried> {
    let ap = b.abs_pads().into_iter().find(|a| a.part == part && a.pad == pad)?;
    let n = ap.net;
    let c = b.class_of(n);
    let (w, vr) = (c.track_width, c.via_dia / 2.0);
    let nl = b.layers.len();
    let track = Track { a: ap.shape.c, b: spot.via, width: w, layer: spot.layer, net: n, locked: false };
    let via = Via { pos: spot.via, dia: c.via_dia, drill: c.via_drill, net: n, span: None, locked: false };
    // What the new via's hole asks of other nets' copper beyond the clearance.
    let own_hole = b.hole_room(&via);
    // The board's edge.
    if b.edges.iter().any(|(a, e)| dist_pt_seg(spot.via, *a, *e) < b.rules.edge_clearance + vr) {
        return None;
    }
    let pads = b.abs_pads();
    let clr = |m: usize| c.clearance.max(b.class_of(m).clearance);
    // Pads of other nets: in the way for good. Pads of the net keep the via's gap.
    for q in &pads {
        let d_via = q.shape.sdf(spot.via) - vr;
        if q.net != n {
            if d_via < clr(q.net).max(b.pad_gap(n, q)).max(own_hole) {
                return None;
            }
            if q.layers & (1 << spot.layer) != 0 {
                let steps = 12;
                for i in 0..=steps {
                    let t = track.a + (track.b - track.a) * (i as f64 / steps as f64);
                    if q.shape.sdf(t) - w / 2.0 < clr(q.net).max(b.pad_gap(n, q)) - 1e-6 {
                        return None;
                    }
                }
            }
        } else if !(q.part == part && q.pad == pad) && q.kind == PadKind::Smd && d_via < drc::via_pad_gap(b, q.layers) {
            return None;
        }
    }
    // Copper of other nets in the way: taken up, unless locked.
    let mut s = b.clone();
    let mut moved: Vec<usize> = Vec::new();
    let mut keep_t = vec![true; s.tracks.len()];
    for (i, t) in s.tracks.iter().enumerate().filter(|(_, t)| t.net != n) {
        let near_via = dist_pt_seg(spot.via, t.a, t.b) - t.width / 2.0 - vr < clr(t.net).max(own_hole);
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
        let near_via = v.pos.dist(spot.via) - v.dia / 2.0 - vr < clr(v.net).max(own_hole).max(b.hole_room(v)) || v.pos.dist(spot.via) - (v.drill + via.drill) / 2.0 < b.rules.hole_to_hole;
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
    s.vias.push(Via { locked: true, ..via });
    let mut nets = vec![n];
    nets.extend(moved.iter().copied());
    let ask = link::Ask { nets, ..Default::default() };
    link::run(&mut s, &ask, p, &|_| {});
    for t in s.tracks.iter_mut().filter(|t| t.net == n && t.a == track.a && t.b == track.b) {
        t.locked = false;
    }
    for v in s.vias.iter_mut().filter(|v| v.net == n && v.pos == spot.via) {
        v.locked = false;
    }
    // A via the routing did not go on from is no way out: it and its stub go, and what is left
    // is scored as the other nets were laid again. A pad is out of its wall only by a way that
    // goes on.
    if drc::dangling_vias(&s).iter().any(|&(i, _, _)| s.vias[i].net == n && s.vias[i].pos == spot.via) {
        s.vias.retain(|v| !(v.net == n && v.pos == spot.via));
        s.tracks.retain(|t| !(t.net == n && t.a == track.a && t.b == track.b));
        drc::drop_dangling(&mut s, &[n]);
    }
    let score = score(&s);
    Some(Tried { board: s, score, moved, spot })
}

/// The tries of every spot round a pad, `cores` at a time; the best that betters `now`. Past
/// `until` no more are begun.
pub fn best_for_pad(b: &Board, part: usize, pad: usize, now: &Score, p: &RouteParams, cores: usize, until: Option<Instant>) -> Option<Tried> {
    let all = spots(b, part, pad);
    let mut best: Option<Tried> = None;
    for chunk in all.chunks(cores.max(1)) {
        if until.is_some_and(|t| Instant::now() > t) {
            break;
        }
        let tries: Vec<Tried> = std::thread::scope(|s| {
            let hs: Vec<_> = chunk.iter().map(|&spot| s.spawn(move || try_spot(b, part, pad, spot, p))).collect();
            hs.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
        });
        for t in tries {
            let bar = best.as_ref().map(|x| x.score).unwrap_or(*now);
            if t.score.better(&bar) {
                best = Some(t);
            }
        }
    }
    best
}

/// A via beside each pad still walled in, one pad after the other, each on the board the one
/// before left, for `seconds` at the most. Returns how the board stood before and stands now, and
/// how many vias were kept; None where no pad is walled in. What it does is told to `say`.
pub fn beside_walled(b: &mut Board, p: &RouteParams, cores: usize, seconds: f64, say: &dyn Fn(String)) -> Option<(Score, Score, usize)> {
    let todo = walled(b, &drc::check(b));
    if todo.is_empty() {
        return None;
    }
    let until = Instant::now() + Duration::from_secs_f64(seconds.max(0.0));
    let first = score(b);
    let (mut now, mut gained) = (first, 0);
    say(format!("learn      {} pad(s) still walled in: a via beside each tried, {cores} place(s) side by side", todo.len()));
    for (i, &(q, d)) in todo.iter().enumerate() {
        if Instant::now() > until {
            say(format!("learn      time up after {i} of {} pad(s)", todo.len()));
            break;
        }
        if let Some(t) = best_for_pad(b, q, d, &now, p, cores, Some(until)) {
            say(line(b, q, d, &now, &t));
            now = t.score;
            *b = t.board;
            gained += 1;
        }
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
        t.spot.via.x,
        t.spot.via.y,
        before.open,
        t.score.open,
        before.walled,
        t.score.walled,
        if moved.is_empty() { String::new() } else { format!(", {} routed again", moved.join(" ")) }
    )
}
