// SPDX-License-Identifier: Apache-2.0
//! From a placement with a little overlap to one with none, moving each part as little as it can:
//! the largest parts first, each to the nearest free spot round where the GPU left it. This is what
//! DREAMPlace and its kin do between the smooth placement and the detailed one; annealing is a poor
//! tool for it, since a strong weight on overlap makes it trade parts across the board.
//!
//! Where the board is too full for that, a part settles for less rather than be left lying on
//! another: first for a spot where its body fits without the room round it, then for one where the
//! bodies meet but no pad comes nearer another's than the clearance. Closed areas, locked copper and
//! the board's edge (`Problem::blocks`) hold for all three.

use super::homes::SIDES;
use super::problem::Problem;
use std::cell::Cell;

const STEP: f32 = 0.25;
const REACH: f32 = 25.0;
/// Past the reach the rings are this far apart, out to the whole board.
const FAR_STEP: f32 = 1.0;

/// What the legalizer did: how many parts it moved, how many of them all stand without the room
/// round them they should have, how many with their body on another's (pads clear), how many went
/// back to where the board had them for want of another, turned as
/// they were there, and the parts that found no spot at all and lie where the GPU left them.
#[derive(Clone, Debug, Default)]
pub struct Legal {
    pub moved: usize,
    pub tight: usize,
    pub close: usize,
    pub back: Vec<usize>,
    /// Parts turned another way round to reach both sides of an area no track may enter, and how.
    pub turned: Vec<(usize, u32)>,
    /// Parts put off the zone they belong on, or with pads no track reaches, for want of room.
    pub away: usize,
    pub stuck: Vec<usize>,
}

impl Legal {
    /// In words, for a person: "12 moved, 3 without their usual room, 1 found no free spot (R7)".
    pub fn words(&self, pr: &Problem) -> String {
        let mut v = vec![format!("{} moved to a free spot", self.moved)];
        if self.tight > 0 {
            v.push(format!("{} stand without their usual room", self.tight));
        }
        if self.close > 0 {
            v.push(format!("{} with their courtyard on another's, the pads clear", self.close));
        }
        if self.away > 0 {
            v.push(format!("{} off the zone of their ground or supply or where no track reaches their pads, there was no other room", self.away));
        }
        if !self.back.is_empty() {
            v.push(format!("{} back where they stood, there is no other room for them", self.back.len()));
        }
        if !self.stuck.is_empty() {
            let names: Vec<&str> = self.stuck.iter().take(12).map(|&i| pr.refdes[i].as_str()).collect();
            v.push(format!("{} found no free spot and lie on others ({}{})", self.stuck.len(), names.join(" "), if self.stuck.len() > 12 { " …" } else { "" }));
        }
        v.join(", ")
    }
}

fn boxes_meet(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[0] < b[2] - 1e-4 && b[0] < a[2] - 1e-4 && a[1] < b[3] - 1e-4 && b[1] < a[3] - 1e-4
}

fn at(b: &[f32; 4], p: [f32; 2]) -> [f32; 4] {
    [p[0] + b[0], p[1] + b[1], p[0] + b[2], p[1] + b[3]]
}

/// A part that stands: its box with the room round it, its body, the box round its pads.
struct Stands {
    i: usize,
    full: [f32; 4],
    body: [f32; 4],
    pads: [f32; 4],
}

/// How much a spot has to give.
#[derive(Clone, Copy, PartialEq)]
enum Need {
    Room,
    Body,
    Pads,
}

/// Moves the movable parts of one candidate until no two boxes on one side meet, or as near to
/// that as the board has room for.
/// A part too large for any other spot goes back to where the board had it, if nothing took that.
pub fn legalize(pr: &Problem, pos: &mut [[f32; 2]], turn: &[u32]) -> Legal {
    let turn: Vec<Cell<u32>> = turn.iter().map(|t| Cell::new(*t)).collect();
    let round = |i: usize, p: [f32; 2]| {
        let mut b = [p[0], p[1], p[0], p[1]];
        for (q, _) in &pr.pads[i * 4 + (turn[i].get() & 3) as usize] {
            let q = at(q, p);
            b = [b[0].min(q[0]), b[1].min(q[1]), b[2].max(q[2]), b[3].max(q[3])];
        }
        b
    };
    let stands = |i: usize, p: [f32; 2]| Stands { i, full: at(&pr.ext_of(i, turn[i].get()), p), body: pr.body_at(i, p, turn[i].get()), pads: round(i, p) };
    // Where the middle may be so that the body stays inside the board.
    let range = |i: usize| {
        let e = pr.ext_of(i, turn[i].get());
        let h = pr.halo[i];
        let lo = [pr.inner[0] - (e[0] + h), pr.inner[1] - (e[1] + h)];
        let hi = [pr.inner[2] - (e[2] - h), pr.inner[3] - (e[3] - h)];
        (lo, hi)
    };
    // With shared courtyards (a trial, PCB-408) the rule itself: no core, a part's pads and body,
    // on the courtyard of another. The boxes the GPU packed stand for it only between two parts
    // whose courtyards are as wide.
    let shared = pr.yards.len() == 4 * pr.np;
    let clash = |i: usize, p: [f32; 2], j: usize, q: [f32; 2]| {
        let (a, b) = (&pr.yards[i * 4 + (turn[i].get() & 3) as usize], &pr.yards[j * 4 + (turn[j].get() & 3) as usize]);
        boxes_meet(&at(&a[1], p), &at(&b[0], q)) || boxes_meet(&at(&a[0], p), &at(&b[1], q))
    };
    // A part's pads and holes on the other side of the board, and whether they come on another part
    // there: on its body, or where the board has no room for that on its pads.
    let far = |i: usize| pr.far[i * 4 + (turn[i].get() & 3) as usize].as_slice();
    let pokes = |pads: &[([f32; 4], u32)], p: [f32; 2], o: &Stands, q: [f32; 2], need: Need| {
        pads.iter().any(|(a, sa)| {
            let a = at(a, p);
            need != Need::Pads && sa & pr.sides(o.i) != 0 && boxes_meet(&a, &o.body)
                || boxes_meet(&a, &o.pads) && pr.pads[o.i * 4 + (turn[o.i].get() & 3) as usize].iter().any(|(b, sb)| sa & sb != 0 && boxes_meet(&a, &at(b, q)))
        })
    };
    let mut placed: Vec<Stands> = (0..pr.np).filter(|i| !pr.movable[*i] && pr.side[*i] != 0).map(|i| stands(i, pos[i])).collect();
    let mut order: Vec<usize> = (0..pr.np).filter(|i| pr.movable[*i]).collect();
    let area = |i: usize| {
        let e = pr.ext[i * 4];
        (e[2] - e[0]) * (e[3] - e[1])
    };
    // A part across an area no track may enter has few spots: before the rest.
    order.sort_by(|a, b| pr.trackless.across(*b).cmp(&pr.trackless.across(*a)).then(area(*b).total_cmp(&area(*a))));
    let mut out = Legal::default();
    for i in order {
        let (lo, hi) = range(i);
        let sides = pr.sides(i);
        // Its homes hold while there is room in them.
        let home = Cell::new(true);
        let mut turned = false;
        let free = |p: [f32; 2], placed: &[Stands], need: Need| {
            // A part bound to an edge looks along it only.
            if pr.edge[i] != 0 && pr.hold(i, p, turn[i].get()) != p {
                return false;
            }
            // A spot counted out is inside, whichever way round.
            let (lo, hi) = if pr.spots[i].is_empty() { (lo, hi) } else { range(i) };
            if p[0] < lo[0] - 1e-4 || p[0] > hi[0] + 1e-4 || p[1] < lo[1] - 1e-4 || p[1] > hi[1] + 1e-4 {
                return false;
            }
            let me = stands(i, p);
            if pr.blocks.iter().any(|(b, s)| s & (if home.get() { sides } else { sides & SIDES }) != 0 && boxes_meet(&me.body, b)) {
                return false;
            }
            if home.get() && pr.trackless.meets(i, &pr.pads[i * 4 + (turn[i].get() & 3) as usize], p) {
                return false;
            }
            // What it has on the side it does not count on: clear of what is closed there too.
            let mine = far(i);
            if mine.iter().any(|(a, sa)| pr.blocks.iter().any(|(b, s)| s & sa != 0 && boxes_meet(&at(a, p), b))) {
                return false;
            }
            !placed.iter().any(|o| {
                let j = o.i;
                let theirs = far(j);
                if pokes(mine, p, o, pos[j], need) || pokes(theirs, pos[j], &me, p, need) {
                    return true;
                }
                if sides & pr.sides(j) & SIDES == 0 {
                    return false;
                }
                match need {
                    Need::Room => {
                        shared && clash(i, p, j, pos[j]) || boxes_meet(&me.full, &o.full) && (pr.sub_range[i][1] == 0 && pr.sub_range[j][1] == 0 || pr.pair_overlap(i, p, turn[i].get(), j, pos[j], turn[j].get()) > 0.0)
                    }
                    Need::Body if shared => clash(i, p, j, pos[j]),
                    Need::Body => boxes_meet(&me.body, &o.body),
                    Need::Pads => {
                        boxes_meet(&me.pads, &o.pads)
                            && pr.pads[i * 4 + (turn[i].get() & 3) as usize].iter().any(|(a, sa)| {
                                let a = at(a, p);
                                boxes_meet(&a, &o.pads) && pr.pads[j * 4 + (turn[j].get() & 3) as usize].iter().any(|(b, sb)| sa & sb != 0 && boxes_meet(&a, &at(b, pos[j])))
                            })
                    }
                }
            })
        };
        let from = pr.hold(i, [pos[i][0].clamp(lo[0], hi[0].max(lo[0])), pos[i][1].clamp(lo[1], hi[1].max(lo[1]))], turn[i].get());
        // Rings of growing radius on a grid; on each ring the nearest free spot wins.
        let look = |need: Need, step: f32, first: i32, reach: f32, placed: &[Stands]| {
            let mut ring = first;
            while ring as f32 * step <= reach {
                let mut cand: Option<(f32, [f32; 2])> = None;
                for dx in -ring..=ring {
                    let side = if dx.abs() == ring { 1 } else { 2 * ring };
                    for dy in (-ring..=ring).step_by(side.max(1) as usize) {
                        let p = [from[0] + dx as f32 * step, from[1] + dy as f32 * step];
                        let d = ((p[0] - pos[i][0]).powi(2) + (p[1] - pos[i][1]).powi(2)).sqrt();
                        if cand.is_none_or(|c| d < c.0) && free(p, placed, need) {
                            cand = Some((d, p));
                        }
                    }
                }
                if let Some(c) = cand {
                    return Some(c.1);
                }
                ring += 1;
            }
            None
        };
        // Near by with its room or without, then anywhere on the board, before its courtyard goes
        // on another's.
        let whole = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(0.0);
        let far = (REACH / FAR_STEP) as i32;
        let mut found = None;
        let steps = [(Need::Room, true), (Need::Body, true), (Need::Room, false), (Need::Body, false), (Need::Pads, true), (Need::Pads, false)];
        let at_home = sides & !SIDES != 0 || !pr.trackless.walls.is_empty();
        for (k, (need, near)) in steps[..if at_home { 4 } else { 0 }].iter().chain(&steps).copied().enumerate() {
            home.set(at_home && k < 4);
            // A part across an area no track may enter has its few spots counted out: the nearest
            // that is free, with the way round it asks.
            let spot = if k < 4 && !pr.spots[i].is_empty() {
                let was = turn[i].get();
                let away = |p: &[f32; 2]| (p[0] - pos[i][0]).hypot(p[1] - pos[i][1]);
                let mut best: Option<(u32, [f32; 2])> = None;
                for (r, p) in pr.spots[i].iter().filter(|_| !near) {
                    turn[i].set(*r);
                    if best.is_none_or(|b| away(p) < away(&b.1)) && free(*p, &placed, need) {
                        best = Some((*r, *p));
                    }
                }
                turned = best.is_some();
                turn[i].set(best.map_or(was, |b| b.0));
                best.map(|b| b.1)
            } else if near {
                look(need, STEP, 0, REACH, &placed)
            } else {
                look(need, FAR_STEP, far, whole, &placed)
            };
            if let Some(p) = spot {
                found = Some((p, need));
                break;
            }
        }
        // It stood on the board before, perhaps over its edge or where only it fits: back there,
        // before it lies on others.
        let s = pr.start[i];
        if !matches!(found, Some((_, Need::Room | Need::Body))) && s[0] > pr.inner[0] && s[0] < pr.inner[2] && s[1] > pr.inner[1] && s[1] < pr.inner[3] {
            let was = turn[i].replace(0);
            let me = stands(i, s);
            if !placed.iter().any(|o| sides & pr.sides(o.i) & SIDES != 0 && boxes_meet(&me.body, &o.body)) {
                out.back.push(i);
                pos[i] = s;
                placed.push(me);
                continue;
            }
            turn[i].set(was);
        }
        match found {
            Some((p, need)) => {
                out.away += (at_home && !home.get()) as usize;
                out.moved += ((p[0] - pos[i][0]).abs().max((p[1] - pos[i][1]).abs()) > 1e-3) as usize;
                out.tight += (need == Need::Body) as usize;
                out.close += (need == Need::Pads) as usize;
                if turned && home.get() {
                    out.turned.push((i, turn[i].get()));
                }
                pos[i] = p;
            }
            // Where it stood it lay on others too, but that was somebody's choice: this is not.
            None if s[0] > pr.inner[0] && s[0] < pr.inner[2] && s[1] > pr.inner[1] && s[1] < pr.inner[3] => {
                turn[i].set(0);
                out.back.push(i);
                pos[i] = s;
            }
            None => out.stuck.push(i),
        }
        placed.push(stands(i, pos[i]));
    }
    out
}
