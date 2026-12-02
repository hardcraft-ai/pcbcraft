// SPDX-License-Identifier: Apache-2.0
//! Tracks moved to the middle of the gaps they pass through.
//!
//! The router works on a grid and takes the first shortest way it finds: between two pads that
//! is as often right beside one of them as in the middle. Nothing is wrong with such a track by
//! the rules, but the room it leaves on one side is no use to anyone, and a board is made with
//! fewer faults when copper keeps as far from other copper as it can.
//!
//! So after the routing a stretch of track that has something on both sides is slid sideways
//! until it has the same room on either: its two ends move along the tracks that lead to it,
//! which grow or shrink, and every direction stays as it was. Only stretches between two
//! corners move; what ends on a pad or a via, or carries a branch, stays. A slide never
//! brings copper nearer than the rules allow, nor nearer than it was where it was too near
//! already, and the whole is undone should the board check worse after it than before.

use crate::board::{AbsPad, Board, Track};
use crate::drc;
use crate::geom::{dist_pt_seg, dist_seg_seg, Aabb, Pt, RBox};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct CentreParams {
    /// A stretch is between two things when it has copper or the board's edge within this much
    /// room on both sides, mm beyond the clearance. With more room than this on a side it is
    /// left where it is.
    pub reach: f64,
    /// How finely the middle is looked for, mm.
    pub step: f64,
    /// A stretch moves only to gain this much room on its tighter side, mm.
    pub gain: f64,
    /// Times the whole board is gone over: a stretch that moved makes room for its neighbour.
    pub passes: usize,
    /// Tracks before this one in the board's list stay as they are: copper that was there
    /// before the router ran.
    pub first: usize,
}

impl Default for CentreParams {
    fn default() -> CentreParams {
        CentreParams { reach: 1.5, step: 0.02, gain: 0.02, passes: 4, first: 0 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct CentreReport {
    /// Stretches of track that stand elsewhere than before.
    pub moved: usize,
    /// The farthest one of them went, mm.
    pub farthest: f64,
    /// The board checked worse afterwards, and everything was put back.
    pub undone: bool,
}

/// Something a track keeps clear of, with the clearance it is owed.
enum Thing {
    Shape(RBox, f64),
    /// A track or a piece of the board's edge: ends, half its width, clearance.
    Line(Pt, Pt, f64, f64),
}

fn span(a: Pt, b: Pt, grow: f64) -> Aabb {
    let mut bb = Aabb::empty();
    bb.add(a);
    bb.add(b);
    bb.grow(grow)
}

/// Room between a track and a thing beyond the clearance, and on which side of the track the
/// thing lies: positive to the left of a → b.
fn room(a: Pt, b: Pt, half: f64, normal: Pt, thing: &Thing) -> (f64, f64) {
    match thing {
        Thing::Shape(s, need) => (s.dist_seg(a, b) - half - need, normal.dot(s.c - a)),
        Thing::Line(c, d, h, need) => {
            let foot = |p: Pt| {
                let cd = *d - *c;
                let l2 = cd.dot(cd);
                if l2 < 1e-18 {
                    *c
                } else {
                    *c + cd * ((p - *c).dot(cd) / l2).clamp(0.0, 1.0)
                }
            };
            // The point of the line nearest the track says which side it is on.
            let near = [*c, *d, foot(a), foot(b)].into_iter().min_by(|p, q| dist_pt_seg(*p, a, b).total_cmp(&dist_pt_seg(*q, a, b))).unwrap();
            (dist_seg_seg(a, b, *c, *d) - half - h - need, normal.dot(near - a))
        }
    }
}

fn least(a: Pt, b: Pt, half: f64, things: &[Thing]) -> f64 {
    things.iter().map(|t| room(a, b, half, Pt::default(), t).0).fold(f64::INFINITY, f64::min)
}

/// One going-over of the board. Returns how many stretches moved.
fn pass(board: &Board, pads: &[AbsPad], p: &CentreParams, moved: &mut HashSet<usize>, farthest: &mut f64) -> (usize, Vec<Track>) {
    // The tracks as they were when this going-over began, and as they stand now.
    let tracks = board.tracks.clone();
    let mut current = board.tracks.clone();
    let key = |l: usize, q: Pt| (l, (q.x * 1e4).round() as i64, (q.y * 1e4).round() as i64);
    // Where tracks end: (track, at its b end).
    let mut ends: HashMap<(usize, i64, i64), Vec<(usize, bool)>> = HashMap::new();
    let mut of_net: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (i, t) in tracks.iter().enumerate().filter(|(_, t)| t.net != 0) {
        ends.entry(key(t.layer, t.a)).or_default().push((i, false));
        ends.entry(key(t.layer, t.b)).or_default().push((i, true));
        of_net.entry((t.net, t.layer)).or_default().push(i);
    }
    let mut net_pads: HashMap<usize, Vec<&AbsPad>> = HashMap::new();
    for pad in pads.iter().filter(|pad| pad.net != 0) {
        net_pads.entry(pad.net).or_default().push(pad);
    }
    // A track that another of its net ends on somewhere along it carries a branch.
    let mut branched = vec![false; tracks.len()];
    let mut list: Vec<&Vec<usize>> = of_net.values().collect();
    list.sort();
    for group in list {
        for &i in group {
            for &j in group {
                let (x, t) = (&tracks[i], &tracks[j]);
                if i != j && [t.a, t.b].iter().any(|q| q.dist(x.a) > 1e-4 && q.dist(x.b) > 1e-4 && dist_pt_seg(*q, x.a, x.b) < 1e-4) {
                    branched[i] = true;
                }
            }
        }
    }
    // The pads and vias of its own net a track lies on: (is a via, which one).
    let touches = |t: &Track, a: Pt, b: Pt| -> Vec<(bool, usize)> {
        let mut v: Vec<(bool, usize)> = net_pads.get(&t.net).map(|l| l.iter().filter(|pad| pad.layers & (1 << t.layer) != 0 && pad.shape.dist_seg(a, b) - t.width / 2.0 <= 1e-6).map(|pad| (false, pad.part * 10_000 + pad.pad)).collect()).unwrap_or_default();
        v.extend(board.vias.iter().enumerate().filter(|(_, via)| via.net == t.net && dist_pt_seg(via.pos, a, b) - t.width / 2.0 - via.dia / 2.0 <= 1e-6).map(|(k, _)| (true, k)));
        v
    };
    let keepouts = board.abs_keepouts();
    let edge = board.rules.edge_clearance;

    // The stretches that may slide: between two corners, each shared with one other track.
    struct Slide {
        s: usize,
        /// The track before, and whether it joins by its b end; the same for the one after.
        before: (usize, bool),
        after: (usize, bool),
        tight: f64,
    }
    let mut slides: Vec<Slide> = Vec::new();
    let things_for = |s: usize, around: Aabb, current: &[Track]| -> Vec<Thing> {
        let t = &tracks[s];
        let mut v: Vec<Thing> = Vec::new();
        for pad in pads.iter().filter(|pad| pad.net != t.net && pad.layers & (1 << t.layer) != 0 && around.gap(&pad.shape.aabb()) <= 0.0) {
            v.push(Thing::Shape(pad.shape, board.pair_clearance(t.net, pad.net)));
        }
        for via in board.vias.iter().filter(|via| via.net != t.net && around.gap(&span(via.pos, via.pos, via.dia / 2.0)) <= 0.0) {
            v.push(Thing::Shape(RBox::circle(via.pos, via.dia / 2.0), board.pair_clearance(t.net, via.net)));
        }
        for o in current.iter().filter(|o| o.net != t.net && o.layer == t.layer && around.gap(&span(o.a, o.b, o.width / 2.0)) <= 0.0) {
            v.push(Thing::Line(o.a, o.b, o.width / 2.0, board.pair_clearance(t.net, o.net)));
        }
        for &(a, b) in board.edges.iter().filter(|e| around.gap(&span(e.0, e.1, 0.0)) <= 0.0) {
            v.push(Thing::Line(a, b, 0.0, edge));
        }
        v
    };
    // Where the stretch and its neighbours stand when it is slid by `t` to its left; nothing
    // when a neighbour would vanish or turn round.
    let slid = |sl: &Slide, t: f64| -> Option<(Pt, Pt)> {
        let s = &tracks[sl.s];
        let d = (s.b - s.a) * (1.0 / s.a.dist(s.b));
        let on = s.a + Pt::new(d.y, -d.x) * t;
        let corner = |(i, at_b): (usize, bool), was: Pt| -> Option<Pt> {
            let far = if at_b { tracks[i].a } else { tracks[i].b };
            let along = was - far;
            let u = (on - far).cross(d) / along.cross(d);
            (u * along.len() >= 0.15).then(|| far + along * u)
        };
        let (a, b) = (corner(sl.before, s.a)?, corner(sl.after, s.b)?);
        ((b - a).dot(d) >= 0.15).then_some((a, b))
    };
    for (i, s) in tracks.iter().enumerate().skip(p.first) {
        if s.net == 0 || s.locked || s.a.dist(s.b) < 0.15 || branched[i] {
            continue;
        }
        let other = |q: Pt| -> Option<(usize, bool)> {
            let at = ends.get(&key(s.layer, q))?;
            let rest: Vec<&(usize, bool)> = at.iter().filter(|e| e.0 != i).collect();
            (at.len() == 2 && rest.len() == 1).then(|| *rest[0])
        };
        let (Some(before), Some(after)) = (other(s.a), other(s.b)) else { continue };
        let ok = |(j, _): (usize, bool)| {
            let o = &tracks[j];
            let (ds, d) = (s.b - s.a, o.b - o.a);
            j >= p.first && !branched[j] && o.net == s.net && (ds.cross(d) / (ds.len() * d.len()).max(1e-12)).abs() > 0.05
        };
        if before.0 == after.0 || !ok(before) || !ok(after) || !touches(s, s.a, s.b).is_empty() {
            continue;
        }
        slides.push(Slide { s: i, before, after, tight: 0.0 });
    }

    // What each stretch could gain: the tightest first.
    let far_end = |(i, at_b): (usize, bool)| if at_b { tracks[i].a } else { tracks[i].b };
    let sides = |a: Pt, b: Pt, half: f64, things: &[Thing]| -> (f64, f64) {
        let d = (b - a) * (1.0 / a.dist(b).max(1e-12));
        let normal = Pt::new(d.y, -d.x);
        let (mut left, mut right) = (f64::INFINITY, f64::INFINITY);
        for t in things {
            let (r, side) = room(a, b, half, normal, t);
            if side > 0.0 {
                left = left.min(r);
            } else {
                right = right.min(r);
            }
        }
        (left, right)
    };
    let around = |sl: &Slide| {
        let s = &tracks[sl.s];
        let mut bb = span(s.a, s.b, 0.0);
        bb.add(far_end(sl.before));
        bb.add(far_end(sl.after));
        bb.grow(2.0 * p.reach + 1.0)
    };
    for sl in slides.iter_mut() {
        let s = &tracks[sl.s];
        let things = things_for(sl.s, around(sl), &current);
        let (l, r) = sides(s.a, s.b, s.width / 2.0, &things);
        sl.tight = if l < p.reach && r < p.reach && (l - r).abs() >= 2.0 * p.gain { l.min(r) } else { f64::INFINITY };
    }
    slides.retain(|sl| sl.tight.is_finite());
    slides.sort_by(|x, y| x.tight.total_cmp(&y.tight).then(x.s.cmp(&y.s)));

    let mut touched = vec![false; tracks.len()];
    let mut count = 0;
    for sl in &slides {
        let (i, j, k) = (sl.s, sl.before.0, sl.after.0);
        if touched[i] || touched[j] || touched[k] {
            continue;
        }
        let (s, before, after) = (&tracks[i], &tracks[j], &tracks[k]);
        let bb = around(sl);
        // Not where tracks are kept out by an area: its edge is not followed here.
        if keepouts.iter().any(|ko| ko.no_tracks && ko.layers & (1 << s.layer) != 0 && ko.poly.iter().fold(Aabb::empty(), |mut a, q| { a.add(*q); a }).gap(&bb) <= 0.0) {
            continue;
        }
        let things = things_for(i, bb, &current);
        let (fb, fa) = (far_end(sl.before), far_end(sl.after));
        // No slide makes anything tighter than the rules allow, or than it was already.
        let floor = |now: f64| now.min(0.0) - 1e-6;
        let (floor_s, floor_b, floor_a) = (floor(least(s.a, s.b, s.width / 2.0, &things)), floor(least(fb, s.a, before.width / 2.0, &things)), floor(least(s.b, fa, after.width / 2.0, &things)));
        let (held_b, held_a) = (touches(before, fb, s.a), touches(after, s.b, fa));
        let (l0, r0) = sides(s.a, s.b, s.width / 2.0, &things);
        let most = ((l0 - r0).abs() / 2.0 + 0.2).min(p.reach);
        let mut best: Option<(f64, f64, Pt, Pt)> = None;
        let steps = (most / p.step).ceil() as i64;
        for n in -steps..=steps {
            let t = n as f64 * p.step;
            let Some((a, b)) = slid(sl, t) else { continue };
            let (l, r) = sides(a, b, s.width / 2.0, &things);
            let score = l.min(r);
            if best.as_ref().is_some_and(|x| score < x.0 + 1e-9 && !(score > x.0 - 1e-9 && t.abs() < x.1.abs())) {
                continue;
            }
            if score < floor_s || least(fb, a, before.width / 2.0, &things) < floor_b || least(b, fa, after.width / 2.0, &things) < floor_a {
                continue;
            }
            // The neighbours still lie on every pad and via they lay on.
            let still = |held: &[(bool, usize)], t: &Track, from: Pt, to: Pt| {
                let now = touches(t, from, to);
                held.iter().all(|h| now.contains(h))
            };
            if !still(&held_b, before, fb, a) || !still(&held_a, after, b, fa) || !touches(s, a, b).is_empty() {
                continue;
            }
            best = Some((score, t, a, b));
        }
        let Some((score, t, a, b)) = best else { continue };
        if score < l0.min(r0) + p.gain || t.abs() < 1e-9 {
            continue;
        }
        let mut set = |(x, at_b): (usize, bool), q: Pt| {
            if at_b {
                current[x].b = q;
            } else {
                current[x].a = q;
            }
        };
        set((i, false), a);
        set((i, true), b);
        set(sl.before, a);
        set(sl.after, b);
        touched[i] = true;
        touched[j] = true;
        touched[k] = true;
        moved.insert(i);
        *farthest = farthest.max(t.abs());
        count += 1;
    }
    (count, current)
}

/// Slide every stretch of track that has something on both sides to the middle between them.
pub fn centre(board: &mut Board, p: &CentreParams) -> CentreReport {
    if board.tracks.len() <= p.first {
        return CentreReport::default();
    }
    let before = drc::check(board);
    let original = board.tracks.clone();
    let pads = board.abs_pads();
    let mut moved = HashSet::new();
    let mut farthest = 0.0;
    for _ in 0..p.passes {
        let (count, tracks) = pass(board, &pads, p, &mut moved, &mut farthest);
        board.tracks = tracks;
        if count == 0 {
            break;
        }
    }
    if moved.is_empty() {
        return CentreReport::default();
    }
    let after = drc::check(board);
    if after.missing_links() > before.missing_links() || after.violations.len() > before.violations.len() {
        board.tracks = original;
        return CentreReport { undone: true, ..Default::default() };
    }
    CentreReport { moved: moved.len(), farthest, undone: false }
}
