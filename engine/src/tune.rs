// SPDX-License-Identifier: Apache-2.0
//! Lengths that must agree: the two tracks of a pair, the nets of a bundle clocked together.
//!
//! After routing, the shorter nets of a match are made as long as the longest by folding part
//! of a straight run into a meander: bumps to one side with cut corners, their legs evenly
//! apart. A bump is laid only where all of it keeps the clearance to everything else, so the
//! board is as legal after as before. Where there is no room the net stays short, and says so.

use crate::board::{Board, Track};
use crate::classes::Match;
use crate::geom::{dist_pt_seg, dist_seg_seg, Pt};
use crate::maker::Stackup;

#[derive(Clone, Debug)]
pub struct TuneParams {
    /// How far a bump may stand out from the track, mm.
    pub amplitude: f64,
    /// Distance between the legs of the meander, centre to centre, in track widths.
    pub spacing: f64,
    /// The matches to lengthen, by their place in the list; empty: all. The others still hold
    /// their nets together where a match lengthened here holds them too.
    pub only: Vec<usize>,
}

impl Default for TuneParams {
    fn default() -> TuneParams {
        TuneParams { amplitude: 1.0, spacing: 3.0, only: Vec::new() }
    }
}

/// What became of one match.
#[derive(Clone, Debug)]
pub struct Tuned {
    pub nets: Vec<String>,
    pub within: f64,
    /// Length of each net before and after, mm.
    pub before: Vec<f64>,
    pub after: Vec<f64>,
    /// Bumps laid.
    pub bumps: usize,
    /// A net named in the match that the board does not have, or that has no track.
    pub missing: Vec<String>,
}

impl Tuned {
    pub fn spread(&self) -> f64 {
        self.after.iter().cloned().fold(0.0, f64::max) - self.after.iter().cloned().fold(f64::INFINITY, f64::min)
    }

    pub fn ok(&self) -> bool {
        self.missing.is_empty() && self.spread() <= self.within + 1e-6
    }
}

/// Routed length of a net: its tracks, and through every via the height between the layers its
/// tracks meet there. Without a build-up the vias count as nothing. A stub to pads of parts not
/// fitted is left out ([`to_unfitted`]).
pub fn length(board: &Board, net: usize, stack: Option<&Stackup>) -> f64 {
    let dead = to_unfitted(board, net);
    let whole = |i: usize| dead.iter().any(|&(j, l)| j == i && l >= board.tracks[i].a.dist(board.tracks[i].b) - 1e-6);
    let tracks: Vec<&Track> = board.tracks.iter().enumerate().filter(|&(i, t)| t.net == net && !whole(i)).map(|(_, t)| t).collect();
    let mut sum: f64 = tracks.iter().map(|t| t.a.dist(t.b)).sum::<f64>() - dead.iter().filter(|&&(i, _)| !whole(i)).map(|&(_, l)| l).sum::<f64>();
    let Some(st) = stack else { return sum };
    let copper: Vec<usize> = (0..st.layers.len()).filter(|&i| st.layers[i].kind == "copper").collect();
    if copper.len() != board.layers.len() {
        return sum;
    }
    for v in board.vias.iter().filter(|v| v.net == net) {
        let on: Vec<usize> = tracks.iter().filter(|t| t.a.dist(v.pos) < v.dia / 2.0 || t.b.dist(v.pos) < v.dia / 2.0).map(|t| t.layer).collect();
        if let (Some(&lo), Some(&hi)) = (on.iter().min(), on.iter().max()) {
            if hi > lo {
                // From the middle of one copper layer to the middle of the other.
                let between: f64 = st.layers[copper[lo] + 1..copper[hi]].iter().map(|l| l.thickness).sum();
                sum += between + (st.layers[copper[lo]].thickness + st.layers[copper[hi]].thickness) / 2.0;
            }
        }
    }
    sum
}

/// The copper of a net that leads only to pads of parts not fitted (`dnp`), a header for a probe
/// or a part left off: a stub, no part of the way a signal goes, so no part of its length to match
/// nor a place for a meander (PCB-469). Per track of it, by index into `board.tracks`, how much of
/// it is stub: a track the way goes into halfway, a T, is stub only beyond the T. A pad is copper
/// all the same, part or no part: a way that comes in at one side of it and goes on at another, or
/// through its plated hole to another layer, goes through it (PCB-551).
pub fn to_unfitted(board: &Board, net: usize) -> Vec<(usize, f64)> {
    if !board.parts.iter().any(|q| q.has_attr("dnp") && q.pads.iter().any(|d| d.net == net)) {
        return Vec::new();
    }
    let pads: Vec<(crate::board::AbsPad, bool)> = board.abs_pads().into_iter().filter(|p| p.net == net).map(|p| { let off = board.parts[p.part].has_attr("dnp"); (p, off) }).collect();
    let mine: Vec<usize> = (0..board.tracks.len()).filter(|&i| board.tracks[i].net == net).collect();
    // The tracks cut where another ends on them, so that each piece runs from joint to joint.
    let mut pieces: Vec<(usize, Track)> = Vec::new();
    for &i in &mine {
        let t = &board.tracks[i];
        let len = t.a.dist(t.b);
        let mut at: Vec<f64> = vec![0.0, len];
        for &j in &mine {
            let o = &board.tracks[j];
            if j == i || o.layer != t.layer || len <= 0.0 {
                continue;
            }
            for e in [o.a, o.b] {
                let s = (e - t.a).dot(t.b - t.a) / len;
                if s > o.width.max(t.width) && s < len - o.width.max(t.width) && dist_pt_seg(e, t.a, t.b) <= o.width.max(t.width) / 2.0 + 1e-6 {
                    at.push(s);
                }
            }
        }
        at.sort_by(f64::total_cmp);
        at.dedup_by(|x, y| (*x - *y).abs() < 1e-6);
        let point = |s: f64| if len > 0.0 { t.a + (t.b - t.a) * (s / len) } else { t.a };
        for w in at.windows(2) {
            pieces.push((i, Track { a: point(w[0]), b: point(w[1]), ..t.clone() }));
        }
    }
    // The pieces left hanging when pads of the kind given hold nothing: ends that reach no other
    // copper and no pad that counts are taken off, again and again.
    // A piece wholly inside a pad of a part not fitted is that pad: it holds nothing by itself, and
    // lives as long as a piece that goes out of the pad does.
    let within = |p: &crate::board::AbsPad, o: &Track| p.layers & (1 << o.layer) != 0 && p.shape.sdf(o.a) <= o.width / 2.0 && p.shape.sdf(o.b) <= o.width / 2.0;
    let inside: Vec<Option<usize>> = pieces.iter().map(|(_, o)| pads.iter().position(|(p, off)| *off && within(p, o))).collect();
    let leaves = |i: usize, j: usize| inside[j].is_none() && pads[i].0.holds_end(&pieces[j].1, pieces[j].1.width / 2.0);
    let hanging = |count_unfitted: bool| -> Vec<bool> {
        let counts = |off: bool| count_unfitted || !off;
        let mut alive: Vec<bool> = vec![true; pieces.len()];
        loop {
            let mut changed = false;
            for k in 0..pieces.len() {
                if !alive[k] || inside[k].is_some() {
                    continue;
                }
                let t = &pieces[k].1;
                let held = |e: Pt| -> bool {
                    if pads.iter().any(|(p, off)| counts(*off) && p.holds_end(&Track { a: e, b: e, ..t.clone() }, t.width / 2.0)) {
                        return true;
                    }
                    // A piece no longer than the joint itself, both its ends at e, joins nothing
                    // on unless it goes into a pad: it would hold the stub's last pieces to each
                    // other.
                    let other = (0..pieces.len()).any(|j| {
                        let o = &pieces[j].1;
                        let tol = o.width.max(t.width) / 2.0 + 1e-6;
                        let near = |q: Pt| q.dist(e) <= tol;
                        let in_pad = || pads.iter().any(|(p, off)| counts(*off) && p.holds_end(o, o.width / 2.0));
                        j != k && alive[j] && inside[j].is_none() && o.layer == t.layer && dist_pt_seg(e, o.a, o.b) <= tol && (!(near(o.a) && near(o.b)) || in_pad())
                    });
                    if other {
                        return true;
                    }
                    // Through a pad of a part not fitted to other copper that leaves it.
                    if pads.iter().enumerate().any(|(i, (p, off))| *off && p.holds_end(&Track { a: e, b: e, ..t.clone() }, t.width / 2.0) && (0..pieces.len()).any(|j| j != k && alive[j] && leaves(i, j))) {
                        return true;
                    }
                    // Through a via to copper on another layer, or to a pad under it.
                    board.vias.iter().filter(|v| v.net == net && v.pos.dist(e) <= v.dia / 2.0 + 1e-6).any(|v| {
                        (0..pieces.len()).any(|j| j != k && alive[j] && { let o = &pieces[j].1; o.layer != t.layer && (o.a.dist(v.pos) <= v.dia / 2.0 + 1e-6 || o.b.dist(v.pos) <= v.dia / 2.0 + 1e-6) })
                            || pads.iter().any(|(p, off)| counts(*off) && p.shape.sdf(v.pos) <= 0.0)
                    })
                };
                if !held(t.a) || !held(t.b) {
                    alive[k] = false;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        for k in 0..pieces.len() {
            if let Some(i) = inside[k] {
                alive[k] = (0..pieces.len()).any(|j| alive[j] && leaves(i, j));
            }
        }
        alive
    };
    // Only what hangs because the unfitted pads do not count: a stub that hangs anyway is not
    // this one's to leave out.
    let (with, without) = (hanging(true), hanging(false));
    let mut out: Vec<(usize, f64)> = Vec::new();
    for (k, (i, t)) in pieces.iter().enumerate() {
        if with[k] && !without[k] {
            match out.last_mut() {
                Some((j, l)) if j == i => *l += t.a.dist(t.b),
                _ => out.push((*i, t.a.dist(t.b))),
            }
        }
    }
    out
}

/// One bump on a track: the points of its outline, from the track and back to it.
/// `along` and `out` are unit vectors, `w` the distance between its legs, `c` the cut of its
/// corners, `a` how far it stands out.
fn bump(from: Pt, along: Pt, out: Pt, w: f64, c: f64, a: f64) -> [Pt; 8] {
    let at = |x: f64, y: f64| from + along * x + out * y;
    [at(0.0, 0.0), at(c, c), at(c, a - c), at(2.0 * c, a), at(w, a), at(w + c, a - c), at(w + c, c), at(w + 2.0 * c, 0.0)]
}

/// What a bump adds to the length of the track it is on.
fn added(a: f64, c: f64) -> f64 {
    2.0 * a - c * (8.0 - 4.0 * std::f64::consts::SQRT_2)
}

/// Clear of the bumps laid before this one, further along the same net.
fn clear_of_laid(a: Pt, b: Pt, width: f64, laid: &[(Pt, Pt)]) -> bool {
    !laid.iter().any(|&(p, q)| dist_seg_seg(a, b, p, q) < 2.0 * width)
}

/// Make `net` longer by `want` mm with bumps on its straight runs. Returns what was added and
/// the number of bumps. `both`: a run that one side cannot fold enough may be folded to both.
fn lengthen(board: &mut Board, net: usize, want: f64, p: &TuneParams, both: bool) -> (f64, usize) {
    let mut gained = 0.0;
    let mut bumps = 0;
    // Longest runs first: a meander wants room, and one long one looks better than many short.
    let dead = to_unfitted(board, net);
    let mut order: Vec<usize> = (0..board.tracks.len()).filter(|&i| board.tracks[i].net == net && !board.tracks[i].locked && !dead.iter().any(|&(j, _)| j == i)).collect();
    order.sort_by(|&x, &y| {
        let len = |i: usize| board.tracks[i].a.dist(board.tracks[i].b);
        len(y).total_cmp(&len(x)).then(x.cmp(&y))
    });
    let mut cut: Vec<(usize, Vec<Pt>)> = Vec::new(); // (track, the points it now runs through)
    let mut laid: Vec<(Pt, Pt)> = Vec::new();
    // Its own net's other tracks are in the way too: touching one would be a second way round.
    let around = crate::around::Around::new(board).margin(1e-4).own_counts();
    for &ti in &order {
        let left = want - gained;
        if left < 0.05 {
            break;
        }
        let t = board.tracks[ti].clone();
        let w = (p.spacing * t.width).max(t.width + board.class_of(net).clearance);
        let (c, period) = (w / 3.0, 2.0 * w);
        let run = t.a.dist(t.b);
        let margin = c.max(t.width);
        if run < w + 2.0 * c + 2.0 * margin {
            continue;
        }
        let cut_k = 8.0 - 4.0 * std::f64::consts::SQRT_2;
        // The plan: bumps of one height, as few as the height allowed gives, each as high as
        // it takes to add up.
        let room = ((run - 2.0 * margin - (w + 2.0 * c)) / period).floor() as usize + 1;
        let most = added(p.amplitude.max(2.0 * c + 0.05), c);
        let even = (left / ((left / most).ceil().clamp(1.0, room as f64))).min(most);
        let along = (t.b - t.a) * (1.0 / run);
        let normal = Pt::new(-along.y, along.x);
        // Three ways to fold the run: all bumps to one side, to the other, or to whichever side
        // has room, turn and turn about. One side looks tidier and is taken when it gives as
        // much.
        let fold = |sides: &[f64]| -> (f64, usize, Vec<Pt>) {
            let mut pts = vec![t.a];
            let (mut s, mut placed, mut got) = (margin, 0, 0.0);
            let mut behind = false;
            // Where the last bump on each side began, and the side of the last one laid.
            let mut began = [f64::NEG_INFINITY; 2];
            let mut last = usize::MAX;
            while left - got > 0.05 && s + w + 2.0 * c + margin <= run + 1e-9 {
                // What this bump should add: its even share, or after a bump that had to
                // stay low as much as is allowed.
                let aim = (left - got).min(if behind { most } else { even });
                // Heights to try, the wanted one first. A small remainder gets a low bump
                // with its corners cut to a point.
                let mut tries: Vec<(f64, f64)> = Vec::new(); // (height, cut)
                let a = (aim + c * cut_k) / 2.0;
                if a >= 2.0 * c {
                    tries.extend([1.0, 0.8, 0.6, 0.45].iter().map(|f| (a * f, c)).filter(|(a, c)| *a >= 2.0 * c + 0.02));
                } else {
                    let small = aim / (4.0 * std::f64::consts::SQRT_2 - 4.0);
                    if small >= 0.03 {
                        tries.push((2.0 * small, small));
                    }
                }
                // The other side than the last bump first: its legs do not stand beside that
                // one's, so it may begin where that one ended.
                let mut order: Vec<usize> = (0..sides.len()).filter(|&k| s + 1e-9 >= began[k] + period).collect();
                if order.is_empty() {
                    // Too near the last bump on the same side: on to where the next may begin.
                    s = (0..sides.len()).map(|k| began[k] + period).fold(f64::INFINITY, f64::min);
                    continue;
                }
                order.sort_by_key(|&k| k == last);
                let mut fits = None;
                'sides: for k in order {
                    for &(a, c) in &tries {
                        let b = bump(t.a + along * s, along, normal * sides[k], w, c, a);
                        if b.windows(2).all(|q| clear_of_laid(q[0], q[1], t.width, &laid) && around.free_beside(board, crate::around::Piece::Seg { a: q[0], b: q[1], width: t.width, layer: t.layer }, net, ti)) {
                            fits = Some((k, a, c, b));
                            break 'sides;
                        }
                    }
                }
                match fits {
                    Some((k, a, c, b)) => {
                        pts.extend(b);
                        got += added(a, c);
                        behind |= added(a, c) < aim - 1e-6;
                        placed += 1;
                        began[k] = s;
                        last = k;
                        s += w + 2.0 * c;
                    }
                    None => {
                        behind = true;
                        s += w / 2.0;
                    }
                }
            }
            pts.push(t.b);
            (got, placed, pts)
        };
        let mut best = fold(&[1.0]);
        for sides in [&[-1.0][..], &[1.0, -1.0][..]] {
            if best.0 >= left - 0.05 || (sides.len() == 2 && !both) {
                break;
            }
            let other = fold(sides);
            if other.0 > best.0 + 1e-9 {
                best = other;
            }
        }
        if best.1 > 0 {
            gained += best.0;
            bumps += best.1;
            laid.extend(best.2.windows(2).map(|q| (q[0], q[1])));
            cut.push((ti, best.2));
        }
    }
    drop(around);
    // The cut tracks are replaced by their pieces.
    for (ti, pts) in cut {
        let t = board.tracks[ti].clone();
        let mut pieces = pts.windows(2).filter(|q| q[0].dist(q[1]) > 1e-6).map(|q| Track { a: q[0], b: q[1], ..t.clone() });
        if let Some(first) = pieces.next() {
            board.tracks[ti] = first;
        }
        board.tracks.extend(pieces);
    }
    (gained, bumps)
}

/// Nets held against a clock's length, as tuned.
#[derive(Debug)]
pub struct TunedAgainst {
    pub nets: Vec<String>,
    /// The clock's length: its shortest net's, mm.
    pub clock: f64,
    pub from: f64,
    pub to: f64,
    pub before: Vec<f64>,
    pub after: Vec<f64>,
    pub bumps: usize,
    /// Nets (of the clock too) the board does not have, or that have no track.
    pub missing: Vec<String>,
}

impl TunedAgainst {
    /// The nets outside the window after tuning: too short (no room for more) or too long.
    pub fn outside(&self) -> Vec<(String, f64)> {
        let (lo, hi) = (self.clock + self.from, self.clock + self.to);
        self.nets.iter().zip(&self.after).filter(|(_, l)| **l < lo - 1e-6 || **l > hi + 1e-6).map(|(n, l)| (n.clone(), *l)).collect()
    }

    pub fn ok(&self) -> bool {
        self.missing.is_empty() && self.outside().is_empty()
    }
}

/// Lengthen each net shorter than the clock's window into it, towards its top (PCB-425). A net
/// longer than the window is left as it is: tune does not shorten.
pub fn tune_against(board: &mut Board, g: &crate::classes::Against, stack: Option<&Stackup>, p: &TuneParams) -> TunedAgainst {
    let id = |b: &Board, n: &str| b.nets.iter().position(|x| x == n).filter(|&i| b.tracks.iter().any(|t| t.net == i));
    let mut missing: Vec<String> = g.clock.iter().chain(&g.nets).filter(|n| id(board, n).is_none()).cloned().collect();
    missing.dedup();
    let clock = g.clock.iter().filter_map(|n| id(board, n)).map(|i| length(board, i, stack)).fold(f64::INFINITY, f64::min);
    let ids: Vec<Option<usize>> = g.nets.iter().map(|n| id(board, n)).collect();
    let before: Vec<f64> = ids.iter().map(|i| i.map(|i| length(board, i, stack)).unwrap_or(0.0)).collect();
    let mut bumps = 0;
    if clock.is_finite() {
        let (lo, hi) = (clock + g.from, clock + g.to);
        // A little below the top: the file rounds every corner, and a net tuned to the very top
        // reads as past it from there.
        let aim = hi - (0.05 * (g.to - g.from)).clamp(0.0, 0.02);
        for (k, i) in ids.iter().enumerate() {
            let Some(i) = *i else { continue };
            if before[k] < lo - 1e-6 {
                let (n, b) = fit(board, i, aim, g.to - g.from, stack, p);
                if length(&b, i, stack) <= hi + 1e-6 {
                    bumps += n;
                    *board = b;
                }
            }
        }
    }
    let after: Vec<f64> = ids.iter().map(|i| i.map(|i| length(board, i, stack)).unwrap_or(0.0)).collect();
    TunedAgainst { nets: g.nets.clone(), clock: if clock.is_finite() { clock } else { 0.0 }, from: g.from, to: g.to, before, after, bumps, missing }
}

/// A clock made longer because nets held against it are longer than its window allows.
#[derive(Clone, Debug)]
pub struct Raised {
    pub clock: Vec<String>,
    pub before: Vec<f64>,
    pub after: Vec<f64>,
    pub bumps: usize,
    /// Nets outside their windows with the clock as it was, and with it longer, everything
    /// tuned as far as there is room both times.
    pub outside: (usize, usize),
}

/// The most lengths tried for one clock.
const CLOCK_TRIES: usize = 8;

/// Tune every group held against a clock (PCB-562). Tune does not shorten, so where nets are
/// longer than their clock allows, the clock may be what is short: its nets are tried at the
/// lengths that would take in one after another of the long ones, all the groups that hang on it
/// tuned again each time, and the longer clock is kept only where fewer nets are left outside. The
/// matches that hold the clock's nets (a pair's two tracks) hold after as before. A clock with a net
/// in `keep` is left as it is: one not joined yet, or one that holds nets not tuned here.
pub fn tune_all_against(board: &mut Board, groups: &[crate::classes::Against], matches: &[Match], keep: &[String], stack: Option<&Stackup>, p: &TuneParams) -> (Vec<TunedAgainst>, Vec<Raised>) {
    let mut raised = Vec::new();
    let mut seen: Vec<Vec<String>> = Vec::new();
    for g in groups.iter().filter(|g| !g.clock.iter().any(|n| keep.contains(n))) {
        let mut clock = g.clock.clone();
        clock.sort();
        clock.dedup();
        if !seen.contains(&clock) {
            seen.push(clock.clone());
            raised.extend(raise_clock(board, &clock, groups, matches, stack, p));
        }
    }
    (groups.iter().map(|g| tune_against(board, g, stack, p)).collect(), raised)
}

/// The clock's nets made longer where that leaves fewer nets outside their windows.
fn raise_clock(board: &mut Board, clock: &[String], groups: &[crate::classes::Against], matches: &[Match], stack: Option<&Stackup>, p: &TuneParams) -> Option<Raised> {
    let id = |n: &str| board.nets.iter().position(|x| x == n).filter(|&i| board.tracks.iter().any(|t| t.net == i));
    let ids: Vec<usize> = clock.iter().filter_map(|n| id(n)).collect();
    if ids.is_empty() || ids.len() < clock.len() {
        return None;
    }
    let before: Vec<f64> = ids.iter().map(|&i| length(board, i, stack)).collect();
    let now = before.iter().cloned().fold(f64::INFINITY, f64::min);
    // Every group a longer clock changes something for: held against one of its nets, or holding
    // one of them against another clock. Each once, however many times it is asked for.
    let mut on: Vec<&crate::classes::Against> = Vec::new();
    for g in groups {
        if g.clock.iter().chain(&g.nets).any(|n| clock.contains(n)) && !on.contains(&g) {
            on.push(g);
        }
    }
    // The clock's length each net that is too long would need.
    let mut wants: Vec<f64> = Vec::new();
    for g in on.iter().filter(|g| g.clock.iter().any(|n| clock.contains(n))) {
        wants.extend(g.nets.iter().filter_map(|n| id(n)).map(|i| length(board, i, stack) - g.to).filter(|&w| w > now + 1e-6));
    }
    wants.sort_by(f64::total_cmp);
    wants.dedup_by(|a, b| (*a - *b).abs() < 0.1);
    if wants.is_empty() {
        return None;
    }
    // Spread over the whole range where there are more than are tried, the longest among them.
    let n = wants.len();
    if n > CLOCK_TRIES {
        wants = (1..=CLOCK_TRIES).map(|k| wants[k * n / CLOCK_TRIES - 1]).collect();
    }
    let outside = |b: &Board| {
        let mut b = b.clone();
        on.iter().map(|g| tune_against(&mut b, g, stack, p).outside().len()).sum::<usize>()
    };
    // How far apart a match's nets are, None where one of them has no track.
    let spread = |b: &Board, m: &Match| {
        let lens: Option<Vec<f64>> = m.nets.iter().map(|n| id(n).map(|i| length(b, i, stack))).collect();
        lens.map(|l| l.iter().cloned().fold(f64::MIN, f64::max) - l.iter().cloned().fold(f64::MAX, f64::min))
    };
    let was = outside(board);
    let mut best: Option<(usize, usize, Board)> = None;
    for want in wants {
        let mut trial = board.clone();
        let mut bumps = 0;
        for &i in &ids {
            // A little over: fit stops within 0.05 mm of what it is asked for.
            let (n, b) = fit(&trial, i, want + 0.06, 0.2, stack, p);
            bumps += n;
            trial = b;
        }
        let holds = ids.iter().all(|&i| length(&trial, i, stack) >= want - 1e-6)
            && matches.iter().filter(|m| m.nets.iter().any(|n| clock.contains(n))).all(|m| match (spread(board, m), spread(&trial, m)) {
                (Some(x), Some(y)) => y <= m.within.max(x) + 1e-6,
                _ => true,
            });
        if !holds {
            continue;
        }
        let left = outside(&trial);
        if left < best.as_ref().map_or(was, |b| b.0) {
            best = Some((left, bumps, trial));
        }
    }
    let (left, bumps, trial) = best?;
    let after = ids.iter().map(|&i| length(&trial, i, stack)).collect();
    *board = trial;
    Some(Raised { clock: clock.to_vec(), before, after, bumps, outside: (was, left) })
}

/// Bring the nets of every match to the length of its longest. A net that another, tighter
/// match holds (a pair inside the byte it belongs to) is lengthened with the others of that match
/// together, and left as it is where they would come apart by more than that match allows.
pub fn tune(board: &mut Board, matches: &[Match], stack: Option<&Stackup>, p: &TuneParams) -> Vec<Tuned> {
    let mut out = Vec::new();
    let id = |b: &Board, n: &str| b.nets.iter().position(|x| x == n).filter(|&i| b.tracks.iter().any(|t| t.net == i));
    for (k, m) in matches.iter().enumerate() {
        if !p.only.is_empty() && !p.only.contains(&k) {
            continue;
        }
        let ids: Vec<Option<usize>> = m.nets.iter().map(|n| id(board, n)).collect();
        let missing: Vec<String> = m.nets.iter().zip(&ids).filter(|(_, i)| i.is_none()).map(|(n, _)| n.clone()).collect();
        let nets: Vec<usize> = ids.into_iter().flatten().collect();
        let before: Vec<f64> = nets.iter().map(|&i| length(board, i, stack)).collect();
        let mut bumps = 0;
        // A match already within its tolerance is left as it is: a bump there only lengthens
        // (PCB-505).
        let spread = before.iter().cloned().fold(f64::MIN, f64::max) - before.iter().cloned().fold(f64::MAX, f64::min);
        if missing.is_empty() && spread > m.within + 1e-6 {
            let longest = before.iter().cloned().fold(0.0, f64::max);
            // The nets in units: those a tighter match of nets all in this one holds go
            // together, with that match's tolerance; the rest one by one.
            let mut units: Vec<(Vec<usize>, Option<f64>)> = Vec::new();
            for &i in &nets {
                if units.iter().any(|u| u.0.contains(&i)) {
                    continue;
                }
                let held = matches.iter().enumerate().filter(|&(j, e)| j != k && e.nets.len() >= 2 && e.within < m.within && e.nets.iter().all(|n| m.nets.contains(n))).map(|(_, e)| e).find_map(|e| {
                    let own: Vec<usize> = e.nets.iter().filter_map(|n| id(board, n)).collect();
                    (own.len() == e.nets.len() && own.contains(&i)).then_some((own, e.within))
                });
                units.push(match held {
                    Some((own, within)) => (own, Some(within)),
                    None => (vec![i], None),
                });
            }
            for (unit, held) in units {
                let mut trial = board.clone();
                let mut laid = 0;
                for &i in &unit {
                    let (n, b) = fit(&trial, i, longest, m.within, stack, p);
                    laid += n;
                    trial = b;
                }
                // A unit held together keeps within its own match, or stays as it was.
                if let Some(within) = held {
                    let lens: Vec<f64> = unit.iter().map(|&i| length(&trial, i, stack)).collect();
                    let spread = lens.iter().cloned().fold(f64::MIN, f64::max) - lens.iter().cloned().fold(f64::MAX, f64::min);
                    if spread > within + 1e-6 {
                        continue;
                    }
                }
                bumps += laid;
                *board = trial;
            }
        }
        let after: Vec<f64> = nets.iter().map(|&i| length(board, i, stack)).collect();
        out.push(Tuned { nets: m.nets.clone(), within: m.within, before, after, bumps, missing });
    }
    out
}

/// One net brought towards `longest`: the bumps laid and the board with them. Two ways, and the
/// one that comes nearer is kept: bumps to one side of each run only, which looks tidier, or to
/// both where one side has too little room.
fn fit(board: &Board, i: usize, longest: f64, within: f64, stack: Option<&Stackup>, p: &TuneParams) -> (usize, Board) {
    if longest - length(board, i, stack) <= 1e-9 {
        return (0, board.clone());
    }
    let mut tried: Vec<(f64, usize, Board)> = Vec::new();
    for both in [false, true] {
        let mut trial = board.clone();
        let mut laid = 0;
        // More than once: what one pass could not place whole, the next adds on other runs.
        for _ in 0..6 {
            let short = longest - length(&trial, i, stack);
            if short <= (within / 4.0).max(0.05) {
                break;
            }
            let (gained, n) = lengthen(&mut trial, i, short, p, both);
            laid += n;
            if gained <= 0.0 {
                break;
            }
        }
        let short = (longest - length(&trial, i, stack)).max(0.0);
        let done = short <= (within / 4.0).max(0.05);
        tried.push((short, laid, trial));
        if done {
            break;
        }
    }
    tried.sort_by(|x, y| x.0.total_cmp(&y.0));
    let (_, laid, best) = tried.swap_remove(0);
    (laid, best)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A board of three pads of one net, U1, U2 and J1 below the middle, and the tracks given.
    fn board(attr: &str, segs: &[((f64, f64), (f64, f64))]) -> Board {
        let fp = |r: &str, x: f64, y: f64, attr: &str| format!("  (footprint \"pad\" (layer \"F.Cu\") (at {x} {y}) (property \"Reference\" \"{r}\" (at 0 -2) (layer \"F.SilkS\")) {attr}\n    (pad \"1\" smd rect (at 0 0) (size 0.6 0.6) (layers \"F.Cu\" \"F.Mask\") (net 1 \"D\")))\n");
        let segs: String = segs.iter().map(|(a, b)| format!("  (segment (start {} {}) (end {} {}) (width 0.2) (layer \"F.Cu\") (net 1))\n", a.0, a.1, b.0, b.1)).collect();
        let text = format!(
            "(kicad_pcb (version 20241229) (generator \"test\")\n  (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n  (net 0 \"\") (net 1 \"D\")\n{}{}{}{segs})",
            fp("U1", 5.0, 5.0, ""),
            fp("U2", 25.0, 5.0, ""),
            fp("J1", 15.0, 15.0, attr),
        );
        crate::kicad::parse(&text).unwrap().0
    }

    /// A line from U1 to U2 with a stub off its middle to J1: counted while J1 is fitted, left
    /// out of the length and given no meander when it is not (PCB-469).
    #[test]
    fn a_stub_to_a_part_not_fitted_is_no_part_of_the_length() {
        let segs = [((5.0, 5.0), (15.0, 5.0)), ((15.0, 5.0), (25.0, 5.0)), ((15.0, 5.0), (15.0, 15.0))];
        let fitted = board("(attr smd)", &segs);
        assert!((length(&fitted, 1, None) - 30.0).abs() < 1e-6);
        assert!(to_unfitted(&fitted, 1).is_empty());
        let off = board("(attr smd dnp)", &segs);
        assert_eq!(to_unfitted(&off, 1), vec![(2, 10.0)]);
        assert!((length(&off, 1, None) - 20.0).abs() < 1e-6, "{}", length(&off, 1, None));
        // One track from J1 up past the line and on to U2's height: the line goes into it at a T,
        // and only the part down to J1 is stub.
        let tee = board("(attr smd dnp)", &[((5.0, 5.0), (15.0, 5.0)), ((15.0, 15.0), (15.0, 2.0)), ((15.0, 2.0), (25.0, 2.0)), ((25.0, 2.0), (25.0, 5.0))]);
        let dead = to_unfitted(&tee, 1);
        assert_eq!(dead.len(), 1);
        assert!(dead[0].0 == 1 && (dead[0].1 - 10.0).abs() < 1e-6, "{dead:?}");
        assert!((length(&tee, 1, None) - 26.0).abs() < 1e-6, "{}", length(&tee, 1, None));
        // `line` tells the two apart: the way, and the copper beside it.
        let told = crate::lines::report(&off, 1, 0, None, 1.0);
        assert!((told.length - 20.0).abs() < 1e-6 && (told.stubs - 10.0).abs() < 1e-6 && told.via_length.abs() < 1e-6, "{told:?}");
    }

    /// The line goes from U1 to J1's plated hole on the front, on from there to U2 on the back or
    /// on the front: J1 is not fitted, but its pad is the way (PCB-551). A stub that ends in the pad
    /// with a last piece wholly inside it is a stub still.
    #[test]
    fn a_way_through_the_pad_of_a_part_not_fitted_counts() {
        let make = |segs: &[((f64, f64), (f64, f64), &str)]| {
            let fp = |r: &str, x: f64, y: f64, attr: &str, pad: &str| format!("  (footprint \"pad\" (layer \"F.Cu\") (at {x} {y}) (property \"Reference\" \"{r}\" (at 0 -2) (layer \"F.SilkS\")) {attr}\n    (pad \"1\" {pad} (net 1 \"D\")))\n");
            let smd = "smd rect (at 0 0) (size 0.6 0.6) (layers \"F.Cu\" \"B.Cu\")";
            let segs: String = segs.iter().map(|(a, b, l)| format!("  (segment (start {} {}) (end {} {}) (width 0.2) (layer \"{l}\") (net 1))\n", a.0, a.1, b.0, b.1)).collect();
            let text = format!(
                "(kicad_pcb (version 20241229) (generator \"test\")\n  (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n  (net 0 \"\") (net 1 \"D\")\n{}{}{}{segs})",
                fp("U1", 5.0, 5.0, "", smd),
                fp("U2", 25.0, 5.0, "", smd),
                fp("J1", 15.0, 5.0, "(attr through_hole dnp)", "thru_hole circle (at 0 0) (size 1.7 1.7) (drill 1) (layers \"*.Cu\")"),
            );
            crate::kicad::parse(&text).unwrap().0
        };
        for on in ["B.Cu", "F.Cu"] {
            let b = make(&[((5.0, 5.0), (14.5, 5.0), "F.Cu"), ((15.5, 5.0), (25.0, 5.0), on)]);
            assert!(to_unfitted(&b, 1).is_empty(), "{on}");
            assert!((length(&b, 1, None) - 19.0).abs() < 1e-6, "{on}");
        }
        let b = make(&[((5.0, 5.0), (5.0, 8.0), "F.Cu"), ((5.0, 8.0), (25.0, 8.0), "F.Cu"), ((25.0, 8.0), (25.0, 5.0), "F.Cu"), ((15.0, 8.0), (15.0, 5.3), "F.Cu"), ((15.0, 5.3), (15.0, 5.0), "F.Cu")]);
        assert!((length(&b, 1, None) - 26.0).abs() < 1e-6, "{:?}", to_unfitted(&b, 1));
    }
}
