// SPDX-License-Identifier: Apache-2.0
//! A ground or a supply whose copper covers only a part of the board: a galvanically separate
//! side, an analog corner, a high-voltage end. A zone joins its net's pads by a via where they
//! stand, so the placement's wires do not pull at it; but outside the zone there is nothing to
//! join, and a part put there costs a long track or stays open (PCB-516). So a part with pins on
//! such a net stands where that net has its copper: the rest of the board is closed to it, by a
//! bit of its own among the sides of [`super::Problem::blocks`].

use crate::board::{Board, NO_NET};
use crate::geom::{point_in_poly, Aabb, Pt};
use crate::place::Mask;

/// The environment's word for `--loose-zones`: `PCBCRAFT_GPLACE_ZONES=loose` lets the parts leave.
pub const ENV: &str = "PCBCRAFT_GPLACE_ZONES";

/// The first bit of the homes among the sides; the sides themselves are below it.
const FIRST: u32 = 8;
/// The bits that say a side: two parts share the board only where these meet.
pub const SIDES: u32 = 7;
/// So many homes at the most, those with the most pins first.
const MOST: usize = 16;
/// The first of the bits after the homes' own: areas no track may enter and the islands they leave
/// (`trackless`).
pub(super) const DRY: u32 = FIRST + MOST as u32;
/// A zone with fewer pins is a pour round a single part, drawn after it was placed.
const PINS: usize = 6;
/// Copper over less of the board than this is such a pour too; over more, it is everywhere.
const COVERS: std::ops::Range<f64> = 0.02..0.9;
/// How far past the copper a body may reach, mm: its pads are inside its courtyard.
const PAST: f64 = 1.0;
/// Parts that fill more of a home than this do not fit there, and are left free.
const FULL: f64 = 0.7;

#[derive(Default)]
pub struct Homes {
    /// Per part of the board, the bits of the homes it stands in.
    pub of: Vec<u32>,
    /// What is closed to the parts of a home, with its bit.
    pub walls: Vec<(Aabb, u32)>,
    /// The nets of the homes, with the parts that move of each.
    pub nets: Vec<(usize, usize)>,
}

impl Homes {
    /// What a person is told.
    pub fn note(&self, board: &Board) -> Option<String> {
        let v: Vec<String> = self.nets.iter().filter(|n| n.1 > 0).map(|&(n, k)| format!("{} ({k})", board.net_name(n))).collect();
        (!v.is_empty()).then(|| format!("zones of these nets cover a part of the board only, and the parts with pins on them stand there: {} (--loose-zones lets them leave)", v.join(", ")))
    }
}

/// A grid over the board, cell by cell.
#[derive(Clone, Debug)]
pub(super) struct Cells {
    lo: Pt,
    step: f64,
    nx: usize,
    ny: usize,
}

impl Cells {
    pub(super) fn over(bb: Aabb, step: f64) -> Cells {
        Cells { lo: bb.lo, step, nx: (bb.w() / step).ceil().max(1.0) as usize, ny: (bb.h() / step).ceil().max(1.0) as usize }
    }

    pub(super) fn len(&self) -> usize {
        self.nx * self.ny
    }

    /// The cell a point lies in, if any.
    pub(super) fn cell(&self, p: Pt) -> Option<usize> {
        let (x, y) = ((p.x - self.lo.x) / self.step, (p.y - self.lo.y) / self.step);
        (x >= 0.0 && y >= 0.0 && (x as usize) < self.nx && (y as usize) < self.ny).then(|| y as usize * self.nx + x as usize)
    }

    /// The cells a box touches; none where it reaches past the board.
    pub(super) fn under(&self, b: &Aabb) -> Option<impl Iterator<Item = usize> + '_> {
        let (a, z) = (self.cell(b.lo)?, self.cell(b.hi)?);
        Some((a / self.nx..=z / self.nx).flat_map(move |y| (a % self.nx..=z % self.nx).map(move |x| y * self.nx + x)))
    }

    /// The cells side by side with one.
    pub(super) fn beside(&self, c: usize) -> [Option<usize>; 4] {
        let (x, y) = (c % self.nx, c / self.nx);
        [(x > 0).then(|| c - 1), (x + 1 < self.nx).then(|| c + 1), (y > 0).then(|| c - self.nx), (y + 1 < self.ny).then(|| c + self.nx)]
    }

    pub(super) fn at(&self, c: usize) -> Pt {
        Pt::new(self.lo.x + ((c % self.nx) as f64 + 0.5) * self.step, self.lo.y + ((c / self.nx) as f64 + 0.5) * self.step)
    }

    pub(super) fn area(&self, on: &[bool]) -> f64 {
        on.iter().filter(|x| **x).count() as f64 * self.step * self.step
    }

    /// The cells with one of `on` within `r` mm of them.
    fn grown(&self, on: &[bool], r: f64) -> Vec<bool> {
        let k = (r / self.step).round() as i64;
        let mut out = on.to_vec();
        for along in [1i64, self.nx as i64] {
            let from = out.clone();
            for (c, x) in out.iter_mut().enumerate().filter(|x| !*x.1) {
                let row = |a: i64| if along == 1 { a / self.nx as i64 == (c / self.nx) as i64 } else { true };
                *x = (-k..=k).map(|d| c as i64 + d * along).any(|a| a >= 0 && (a as usize) < from.len() && row(a) && from[a as usize]);
            }
        }
        out
    }

    /// The cells that are not `on`, as boxes: runs along x, joined downwards.
    pub(super) fn boxes_off(&self, on: &[bool]) -> Vec<Aabb> {
        let mut done = Vec::new();
        let mut open: Vec<(usize, usize, usize)> = Vec::new();
        for y in 0..=self.ny {
            let mut runs: Vec<(usize, usize)> = Vec::new();
            for x in (0..self.nx).filter(|x| y < self.ny && !on[y * self.nx + x]) {
                match runs.last_mut() {
                    Some(r) if r.1 == x => r.1 = x + 1,
                    _ => runs.push((x, x + 1)),
                }
            }
            open.retain(|&(a, b, y0)| {
                let on = runs.contains(&(a, b));
                if !on {
                    let p = |x: usize, y: usize| Pt::new(self.lo.x + x as f64 * self.step, self.lo.y + y as f64 * self.step);
                    done.push(Aabb { lo: p(a, y0), hi: p(b, y) });
                }
                on
            });
            for (a, b) in runs {
                if !open.iter().any(|o| (o.0, o.1) == (a, b)) {
                    open.push((a, b, y));
                }
            }
        }
        done
    }
}

/// The homes of a board, and the parts of each; `moves` says which parts are placed.
pub fn homes(board: &Board, moves: &dyn Fn(usize) -> bool) -> Homes {
    let mut out = Homes { of: vec![0; board.parts.len()], ..Default::default() };
    if board.edges.is_empty() || std::env::var(ENV).is_ok_and(|v| v == "loose") {
        return out;
    }
    let bb = board.bbox();
    let step = (bb.w().max(bb.h()) / 200.0).max(0.5);
    let g = Cells::over(bb, step);
    let n = g.len();
    let mask = (board.edges.len() > 4).then(|| Mask::build(&board.edges, bb, 0.0));
    let inside: Vec<bool> = (0..n).map(|c| !mask.as_ref().is_some_and(|m| m.blocked(g.at(c)))).collect();
    let whole = g.area(&inside);
    let mut pins = vec![0usize; board.nets.len()];
    for d in board.parts.iter().flat_map(|p| &p.pads).filter(|d| d.net != NO_NET) {
        if let Some(k) = pins.get_mut(d.net) {
            *k += 1;
        }
    }
    // On each layer a cell is the copper of the zone that goes first there.
    let zones: Vec<(&crate::board::Zone, Vec<Aabb>)> = board
        .zones
        .iter()
        .filter(|z| z.net != NO_NET)
        .map(|z| {
            let boxes = z.polys.iter().map(|p| p.iter().fold(Aabb::empty(), |mut b, q| { b.add(*q); b })).collect();
            (z, boxes)
        })
        .collect();
    let mut on: std::collections::BTreeMap<usize, Vec<bool>> = Default::default();
    for c in (0..n).filter(|c| inside[*c]) {
        let p = g.at(c);
        let here: Vec<&crate::board::Zone> = zones
            .iter()
            .filter(|(z, bs)| z.polys.iter().zip(bs).any(|(q, b)| p.x >= b.lo.x && p.x <= b.hi.x && p.y >= b.lo.y && p.y <= b.hi.y && point_in_poly(p, q)))
            .map(|(z, _)| *z)
            .collect();
        for l in 0..board.layers.len() {
            if let Some(z) = here.iter().filter(|z| z.layers >> l & 1 != 0).max_by_key(|z| z.priority) {
                on.entry(z.net).or_insert_with(|| vec![false; n])[c] = true;
            }
        }
    }
    let mut found: Vec<(usize, Vec<bool>)> = on.into_iter().filter(|(net, cells)| pins[*net] >= PINS && COVERS.contains(&(g.area(cells) / whole.max(1e-9)))).collect();
    found.sort_by_key(|(net, _)| std::cmp::Reverse(pins[*net]));
    // The parts of a home must fit in it with room to spare, or it is no home.
    let on_net = |i: usize, net: usize| board.parts[i].pads.iter().any(|d| d.net == net);
    let movable: Vec<usize> = (0..board.parts.len()).filter(|&i| moves(i)).collect();
    found.retain(|(net, cells)| movable.iter().filter(|&&i| on_net(i, *net)).map(|&i| board.parts[i].body.area()).sum::<f64>() <= FULL * g.area(cells));
    found.truncate(MOST);
    let mut count = vec![0usize; found.len()];
    for &i in &movable {
        let mine: Vec<usize> = (0..found.len()).filter(|&h| on_net(i, found[h].0)).collect();
        // A part between two of them that share no ground (an isolator, a converter across the
        // gap) belongs to neither.
        let shared: Vec<bool> = (0..n).map(|c| mine.iter().all(|&h| found[h].1[c])).collect();
        if mine.is_empty() || g.area(&shared) < 2.0 * board.parts[i].body.area() {
            continue;
        }
        for h in mine {
            out.of[i] |= 1 << (FIRST + h as u32);
            count[h] += 1;
        }
    }
    for (h, (net, cells)) in found.iter().enumerate().filter(|(h, _)| count[*h] > 0) {
        out.nets.push((*net, count[h]));
        out.walls.extend(g.boxes_off(&g.grown(cells, PAST)).into_iter().map(|b| (b, 1 << (FIRST + h as u32))));
    }
    out
}
