// SPDX-License-Identifier: Apache-2.0
//! Parts turned to any angle (a trial, PCB-395): after the GPU's placement, with its quarter
//! turns, is on the board, each part that may turn is tried at every `step` degrees round its
//! middle and takes the angle at which its pins are nearest those they are joined to (and, where
//! charges are on, lowest among the others' charges), as long as its body, turned, stays clear of
//! the bodies it was clear of, inside the room and out of what is closed. A few rounds, part by
//! part in the board's order: the same board and step give the same result.
//!
//! A body's corners are rounded (the sharp corners of a courtyard may be rounded
//! without worry): a body is its box drawn in by the radius and grown round again, so that parts
//! turned against one another stand as near as their rounded corners let them.
//!
//! With `moves` the parts may shift as well: that many sweeps in which each part is offered a small
//! step and turn at once (from 2 mm and 30 degrees down to 0.1 mm and a degree), taken when its
//! pins come nearer and its body stays clear. The offers come from a fixed sequence of numbers.
//!
//! `PCBCRAFT_GPLACE_ANYTURN=step[,rounds[,radius mm[,moves]]]` turns it on. A step of 90 is the control:
//! the same step after the placement, with quarter turns only. The radius is 1 mm unless said, and
//! never more than half the body's shorter side; 0 keeps the corners sharp.

use super::{Problem, Run, CHARGE_R0};
use crate::board::{Board, NO_NET};
use crate::geom::{norm_angle, rot, Pt};

/// What the step did.
#[derive(Clone, Debug, Default)]
pub struct Turned {
    pub step: f64,
    /// Parts that stand at another angle than before, and of them those off the quarter turns.
    pub parts: usize,
    pub askew: usize,
    /// The sum of the pins' distances to the nearest pin of their net on another part, before and after, mm.
    pub before: f64,
    pub after: f64,
}

/// The step and rounds the environment asks for, if any.
pub fn from_env() -> Option<(f64, usize, f64, usize)> {
    of(&std::env::var("PCBCRAFT_GPLACE_ANYTURN").ok()?)
}

/// The step, rounds, rounding and moves a text says (the environment's, or a request's "settle"):
/// step[,rounds[,rounding mm[,moves]]].
pub fn of(v: &str) -> Option<(f64, usize, f64, usize)> {
    let n: Vec<f64> = v.split(',').map(|s| s.trim().parse().unwrap_or(0.0)).collect();
    let step = n.first().copied().unwrap_or(0.0);
    if step <= 0.0 || step > 180.0 {
        return None;
    }
    Some((step, n.get(1).copied().filter(|&r| r >= 1.0).map_or(4, |r| r as usize), n.get(2).copied().filter(|&r| r >= 0.0).unwrap_or(1.0), n.get(3).copied().filter(|&r| r >= 1.0).map_or(0, |r| r as usize)))
}

#[derive(Clone, Copy)]
struct Pin {
    p: Pt,
    net: usize,
}

/// A body on the board: its middle, half sizes, angle and the radius of its corners.
#[derive(Clone, Copy)]
struct Obb {
    c: Pt,
    hx: f64,
    hy: f64,
    a: f64,
    r: f64,
}

/// The distance from point p to segment a–b.
fn pt_seg(p: Pt, a: Pt, b: Pt) -> f64 {
    let v = b - a;
    let t = ((p - a).dot(v) / v.dot(v).max(1e-18)).clamp(0.0, 1.0);
    p.dist(a + v * t)
}

impl Obb {
    fn axes(&self) -> [Pt; 2] {
        [rot(Pt::new(1.0, 0.0), self.a), rot(Pt::new(0.0, 1.0), self.a)]
    }

    /// The corners of the box inside the rounding, in order round it.
    fn corners(&self) -> [Pt; 4] {
        let [u, v] = self.axes();
        let (hx, hy) = (self.hx - self.r, self.hy - self.r);
        [self.c + u * hx + v * hy, self.c + u * hx - v * hy, self.c - u * hx - v * hy, self.c - u * hx + v * hy]
    }

    /// Whether two bodies share any area: their inner boxes meet (separating axes), or are nearer
    /// one another than their radii together.
    fn meets(&self, o: &Obb) -> bool {
        let (ca, cb) = (self.corners(), o.corners());
        let mut apart = false;
        for ax in self.axes().into_iter().chain(o.axes()) {
            let span = |c: &[Pt; 4]| c.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, p| (m.0.min(p.dot(ax)), m.1.max(p.dot(ax))));
            let (a, b) = (span(&ca), span(&cb));
            if a.1 <= b.0 + 1e-9 || b.1 <= a.0 + 1e-9 {
                apart = true;
                break;
            }
        }
        if !apart {
            return true;
        }
        let reach = self.r + o.r;
        if reach <= 0.0 {
            return false;
        }
        // Apart, two boxes are nearest at a corner of one and a side of the other.
        let mut d = f64::INFINITY;
        for k in 0..4 {
            for m in 0..4 {
                d = d.min(pt_seg(ca[k], cb[m], cb[(m + 1) % 4])).min(pt_seg(cb[k], ca[m], ca[(m + 1) % 4]));
            }
        }
        d < reach - 1e-9
    }

    fn bbox(&self) -> [f64; 4] {
        let c = self.corners();
        let r = self.r;
        [c.iter().map(|p| p.x).fold(f64::INFINITY, f64::min) - r, c.iter().map(|p| p.y).fold(f64::INFINITY, f64::min) - r, c.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max) + r, c.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max) + r]
    }
}

/// The body of part i at angle `a` round its middle `c`, grown by `grow`, its corners rounded by
/// at most `radius`.
fn body(board: &Board, i: usize, c: Pt, a: f64, grow: f64, radius: f64) -> Obb {
    let p = &board.parts[i];
    let mid = p.center_local();
    let bc = p.body.center();
    let (hx, hy) = (((p.body.hi.x - p.body.lo.x) / 2.0 + grow).max(0.01), ((p.body.hi.y - p.body.lo.y) / 2.0 + grow).max(0.01));
    Obb { c: c + rot(bc - mid, a), hx, hy, a, r: radius.min(hx).min(hy) }
}

/// The pins of part i at angle `a` round its middle `c`.
fn pins_of(board: &Board, i: usize, c: Pt, a: f64) -> Vec<Pin> {
    let p = &board.parts[i];
    let mid = p.center_local();
    p.pads.iter().filter(|d| d.net != NO_NET).map(|d| Pin { p: c + rot(d.pos - mid, a), net: d.net }).collect()
}

/// Turn the parts of a placed board that may turn, each to the best of every `step` degrees.
pub fn settle(pr: &Problem, board: &mut Board, step: f64, rounds: usize, radius: f64, moves: usize) -> Turned {
    let np = board.parts.len();
    let mut run = Run::default();
    run.charge_from_env();
    let cut = run.charge_cut() as f64;
    let (q, pow, reach) = (run.charge as f64, run.cpow as f64, run.creach as f64);
    let kern = |r: f64| if r >= reach { 0.0 } else { (1.0 + r / CHARGE_R0 as f64).powf(-pow) - cut };
    let grow = crate::place::PlaceParams::default().spacing / 2.0 * pr.ease;
    let sides: Vec<u32> = (0..np).map(|i| super::problem::sides_of(board, i)).collect();
    let mut mid: Vec<Pt> = board.parts.iter().map(|p| p.center()).collect();
    let mut ang: Vec<f64> = board.parts.iter().map(|p| p.rot).collect();
    let mut bodies: Vec<Obb> = (0..np).map(|i| body(board, i, mid[i], ang[i], grow, radius)).collect();
    let mut pins: Vec<Vec<Pin>> = (0..np).map(|i| pins_of(board, i, mid[i], ang[i])).collect();
    // Pins by net, as (part, index in the part's pins).
    let nets = board.parts.iter().flat_map(|p| p.pads.iter().map(|d| d.net)).filter(|&n| n != NO_NET).max().map_or(0, |n| n + 1);
    let mut by_net: Vec<Vec<(usize, usize)>> = vec![Vec::new(); nets];
    for (i, ps) in pins.iter().enumerate() {
        for (k, pin) in ps.iter().enumerate() {
            by_net[pin.net].push((i, k));
        }
    }
    // What a set of pins of part i costs against the others as they stand.
    let cost = |i: usize, mine: &[Pin], pins: &[Vec<Pin>]| -> (f64, f64) {
        let (mut wire, mut ch) = (0.0, 0.0);
        for pin in mine {
            let mut near = f64::INFINITY;
            for &(j, k) in &by_net[pin.net] {
                if j != i {
                    near = near.min(pin.p.dist(pins[j][k].p));
                }
            }
            if near.is_finite() {
                wire += near;
            }
        }
        if q > 0.0 {
            for (j, ps) in pins.iter().enumerate() {
                if j == i || sides[i] & sides[j] == 0 {
                    continue;
                }
                for o in ps {
                    for pin in mine {
                        if o.net != pin.net && (o.p.x - pin.p.x).abs() < reach && (o.p.y - pin.p.y).abs() < reach {
                            ch += q * kern(o.p.dist(pin.p));
                        }
                    }
                }
            }
        }
        (wire, ch)
    };
    let total = |pins: &[Vec<Pin>]| (0..np).map(|i| cost(i, &pins[i], pins).0).sum::<f64>();
    let inner = pr.inner.map(|v| v as f64);
    let within = |b: &Obb| {
        let bb = b.bbox();
        bb[0] >= inner[0] - 1e-6 && bb[1] >= inner[1] - 1e-6 && bb[2] <= inner[2] + 1e-6 && bb[3] <= inner[3] + 1e-6
    };
    let closed = |b: &Obb, side: u32| {
        let bb = b.bbox();
        pr.blocks.iter().any(|(k, s)| s & side != 0 && bb[0] < k[2] as f64 - 1e-6 && bb[2] > k[0] as f64 + 1e-6 && bb[1] < k[3] as f64 - 1e-6 && bb[3] > k[1] as f64 + 1e-6)
    };
    let mut out = Turned { step, before: total(&pins), ..Default::default() };
    let may: Vec<bool> = (0..np)
        .map(|i| pr.movable[i] && pr.fix_turn[i] < 0 && pr.edge[i] == 0 && pr.sub_range[i][1] == 0 && !board.parts[i].locked && !pins[i].is_empty())
        .collect();
    let n = (360.0 / step).round().max(1.0) as usize;
    for _ in 0..rounds {
        let mut moved = 0;
        for i in 0..np {
            if !may[i] {
                continue;
            }
            // What it meets as it stands it may go on meeting (a part inside a frame).
            let met: Vec<bool> = (0..np).map(|j| j != i && sides[i] & sides[j] != 0 && bodies[i].meets(&bodies[j])).collect();
            let (in0, shut0) = (within(&bodies[i]), closed(&bodies[i], sides[i] | pr.homes.get(i).copied().unwrap_or(0)));
            let now = cost(i, &pins[i], &pins);
            let mut best = (now.0 + now.1, ang[i], None::<(Obb, Vec<Pin>)>);
            for k in 1..n {
                let a = norm_angle(ang[i] + k as f64 * step);
                let b = body(board, i, mid[i], a, grow, radius);
                if (in0 && !within(&b)) || (!shut0 && closed(&b, sides[i] | pr.homes.get(i).copied().unwrap_or(0))) {
                    continue;
                }
                if (0..np).any(|j| j != i && sides[i] & sides[j] != 0 && !met[j] && b.meets(&bodies[j])) {
                    continue;
                }
                let ps = pins_of(board, i, mid[i], a);
                let c = cost(i, &ps, &pins);
                // A turn has to be worth something: a hundredth of what the part costs, and 0.05 mm.
                if c.0 <= now.0 && c.0 + c.1 < best.0 - (0.01 * (now.0 + now.1)).max(0.05) {
                    best = (c.0 + c.1, a, Some((b, ps)));
                }
            }
            if let Some((b, ps)) = best.2 {
                ang[i] = best.1;
                bodies[i] = b;
                pins[i] = ps;
                moved += 1;
            }
        }
        if moved == 0 {
            break;
        }
    }
    // Shifts and turns at once, smaller sweep by sweep.
    let mut shifted = vec![false; np];
    if step < 90.0 && moves > 0 {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        };
        for sweep in 0..moves {
            let t = 1.0 - sweep as f64 / moves as f64;
            let (dmax, amax) = (0.1 + 1.9 * t, 1.0 + 29.0 * t);
            for i in 0..np {
                let (dx, dy, da) = (rnd() * dmax, rnd() * dmax, rnd() * amax);
                if !may[i] {
                    continue;
                }
                let c = Pt::new(((mid[i].x + dx) * 100.0).round() / 100.0, ((mid[i].y + dy) * 100.0).round() / 100.0);
                let a = norm_angle(((ang[i] + da) * 10.0).round() / 10.0);
                let b = body(board, i, c, a, grow, radius);
                let (in0, shut0) = (within(&bodies[i]), closed(&bodies[i], sides[i] | pr.homes.get(i).copied().unwrap_or(0)));
                if (in0 && !within(&b)) || (!shut0 && closed(&b, sides[i] | pr.homes.get(i).copied().unwrap_or(0))) {
                    continue;
                }
                if (0..np).any(|j| j != i && sides[i] & sides[j] != 0 && b.meets(&bodies[j]) && !bodies[i].meets(&bodies[j])) {
                    continue;
                }
                let now = cost(i, &pins[i], &pins);
                let ps = pins_of(board, i, c, a);
                let new = cost(i, &ps, &pins);
                // The charges may not buy a longer way: the pins come no further from theirs.
                if new.0 <= now.0 && new.0 + new.1 < now.0 + now.1 - 0.01 {
                    mid[i] = c;
                    ang[i] = a;
                    bodies[i] = b;
                    pins[i] = ps;
                    shifted[i] = true;
                }
            }
        }
    }
    // Off the quarter turns the angle is free: from the best of the steps each part is turned on
    // by half the step, a quarter and so on down to a tenth of a degree (what a placing machine
    // sets a part to), as long as that brings its pins nearer.
    if step < 90.0 {
        let mut d = step / 2.0;
        while d >= 0.1 - 1e-9 {
            for i in 0..np {
                if !may[i] {
                    continue;
                }
                let met: Vec<bool> = (0..np).map(|j| j != i && sides[i] & sides[j] != 0 && bodies[i].meets(&bodies[j])).collect();
                let (in0, shut0) = (within(&bodies[i]), closed(&bodies[i], sides[i] | pr.homes.get(i).copied().unwrap_or(0)));
                let now = cost(i, &pins[i], &pins);
                let mut best = (now.0 + now.1 - 0.01, ang[i], None::<(Obb, Vec<Pin>)>);
                for sgn in [-1.0, 1.0] {
                    let a = norm_angle(ang[i] + sgn * d);
                    let b = body(board, i, mid[i], a, grow, radius);
                    if (in0 && !within(&b)) || (!shut0 && closed(&b, sides[i] | pr.homes.get(i).copied().unwrap_or(0))) || (0..np).any(|j| j != i && sides[i] & sides[j] != 0 && !met[j] && b.meets(&bodies[j])) {
                        continue;
                    }
                    let ps = pins_of(board, i, mid[i], a);
                    let c = cost(i, &ps, &pins);
                    if c.0 <= now.0 && c.0 + c.1 < best.0 {
                        best = (c.0 + c.1, a, Some((b, ps)));
                    }
                }
                if let Some((b, ps)) = best.2 {
                    ang[i] = (best.1 * 10.0).round() / 10.0;
                    bodies[i] = b;
                    pins[i] = ps;
                }
            }
            d /= 2.0;
        }
    }
    for i in 0..np {
        let part = &mut board.parts[i];
        if (norm_angle(ang[i] - part.rot)).abs() < 1e-9 && !shifted[i] {
            continue;
        }
        out.parts += 1;
        let d = (ang[i] - pr.base_rot[i]) / 90.0;
        if (d - d.round()).abs() > 1e-6 {
            out.askew += 1;
        }
        let m = part.center_local();
        part.rot = ang[i];
        part.pos = mid[i] - rot(m, ang[i]);
        mid[i] = part.center();
    }
    out.after = total(&pins);
    out
}
