// SPDX-License-Identifier: Apache-2.0
//! The distance still to go, round what is fixed (PCB-375, a trial): a raster of the board that
//! says which net's fixed copper each cell lies in the clearance of, and for one search a field of
//! the cost to the targets over that raster, layer by layer with a via's price between them. A
//! search reads it as its estimate of the distance still to go, so that it heads into the way that
//! leads round rows of pads, not into the dead ends a straight-line estimate draws it to.
//!
//! The raster keeps fixed things a little smaller than they are (by most of a cell), so that the
//! field never says a way is longer than it is by more than a cell or two: what it calls free
//! includes all that is.

use crate::geom::Pt;
use super::world::{Kind, World};
use crate::board::PadKind;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

/// A cell nothing fixed is near.
const FREE: u32 = u32::MAX;
/// A cell no net may use: the copper of two nets, a hole without copper, a keep-out, the edge,
/// outside the board.
const SHUT: u32 = u32::MAX - 1;

/// Which net's fixed copper each cell of each layer lies in reach of.
pub struct FixedMap {
    x0: f64,
    y0: f64,
    pub cell: f64,
    nx: usize,
    ny: usize,
    nl: usize,
    owner: Vec<u32>,
    /// The least a track's middle keeps from foreign copper, less nothing (the shrink is apart).
    reach: f64,
    /// Per cell (all layers at once): whose fixed copper a via's middle there would be too near.
    via_owner: Vec<u32>,
}

impl FixedMap {
    /// The raster of the world's fixed things at `cell` mm; `reach` is the least a track's middle
    /// keeps from foreign copper (the narrowest half width and the least clearance).
    pub fn new(w: &World, cell: f64, reach: f64, via_reach: f64) -> FixedMap {
        let bb = w.bounds();
        let (x0, y0) = (bb.lo.x - cell, bb.lo.y - cell);
        let nx = ((bb.hi.x - x0) / cell).ceil() as usize + 2;
        let ny = ((bb.hi.y - y0) / cell).ceil() as usize + 2;
        let nl = w.layers();
        let mut m = FixedMap { x0, y0, cell, nx, ny, nl, owner: vec![FREE; nx * ny * nl], reach, via_owner: Vec::new() };
        // Outside the board: shut on every layer.
        for j in 0..ny {
            for i in 0..nx {
                if !w.inside(m.centre(i, j)) {
                    for l in 0..nl {
                        let k = m.at(l, i, j);
                        m.owner[k] = SHUT;
                    }
                }
            }
        }
        // Where a via fits: the same raster at a via's reach, every layer at once.
        let mut vm = FixedMap { owner: vec![FREE; nx * ny * nl], via_owner: Vec::new(), ..m.shell() };
        vm.paint(w, via_reach);
        m.paint(w, reach);
        m.via_owner = (0..nx * ny).map(|c| {
            let mut o = FREE;
            for l in 0..nl {
                let v = vm.owner[l * nx * ny + c];
                o = if v == FREE { o } else if o == FREE || o == v { v } else { SHUT };
            }
            o
        }).collect();
        m
    }

    /// A raster of the same size with nothing on it.
    fn shell(&self) -> FixedMap {
        FixedMap { x0: self.x0, y0: self.y0, cell: self.cell, nx: self.nx, ny: self.ny, nl: self.nl, owner: Vec::new(), reach: self.reach, via_owner: Vec::new() }
    }

    /// Mark the fixed things of `w` on it, each grown by `reach` (less most of a cell).
    fn paint(&mut self, w: &World, reach: f64) {
        let (cell, nl) = (self.cell, self.nl);
        let m = self;
        let shrink = cell * 0.75;
        for x in w.items().iter().filter(|x| x.fixed && x.alive) {
            let (reach_of, shut) = match x.kind {
                Kind::Edge { sag } => (w.rules.edge_clearance + sag, true),
                Kind::Keepout { no_tracks, .. } => {
                    if !no_tracks {
                        continue;
                    }
                    (0.0, true)
                }
                Kind::Pad { kind: PadKind::NpThru, .. } => (w.rules.hole_clearance, true),
                _ => (reach, false),
            };
            let grow = x.r + reach_of - shrink;
            let (i0, j0) = m.cell_of(Pt::new(x.bb.lo.x - reach_of, x.bb.lo.y - reach_of));
            let (i1, j1) = m.cell_of(Pt::new(x.bb.hi.x + reach_of, x.bb.hi.y + reach_of));
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let c = m.centre(i, j);
                    if x.core.dist_pt(c) > grow {
                        continue;
                    }
                    for l in (0..nl).filter(|l| x.layers & (1 << l) != 0) {
                        let k = m.at(l, i, j);
                        let o = m.owner[k];
                        m.owner[k] = if shut || o == SHUT {
                            SHUT
                        } else if o == FREE || o == x.net as u32 {
                            x.net as u32
                        } else {
                            SHUT
                        };
                    }
                }
            }
        }
    }

    fn at(&self, l: usize, i: usize, j: usize) -> usize {
        (l * self.ny + j) * self.nx + i
    }

    fn centre(&self, i: usize, j: usize) -> Pt {
        Pt::new(self.x0 + (i as f64 + 0.5) * self.cell, self.y0 + (j as f64 + 0.5) * self.cell)
    }

    fn cell_of(&self, p: Pt) -> (usize, usize) {
        let i = ((p.x - self.x0) / self.cell).floor().clamp(0.0, (self.nx - 1) as f64) as usize;
        let j = ((p.y - self.y0) / self.cell).floor().clamp(0.0, (self.ny - 1) as f64) as usize;
        (i, j)
    }

    fn open(&self, k: usize, net: usize) -> bool {
        let o = self.owner[k];
        o == FREE || o == net as u32
    }

    /// The field of the cost to the `seeds` (points or segments, with the layers they are reached
    /// on) for `net` on the layers of `mask`, vias at `via` where both layers are open (none
    /// unless `vias_ok`). It is worked out from the seeds until every cell of `sources` is settled
    /// and as far again beyond, so that what a search reaches round them has a value.
    ///
    /// Copper laid in the run for other nets is in it too (`w`'s items not fixed): a cell in its
    /// reach costs the price of moving it (`prices`, by connection) on the way in, once for each
    /// connection, and is shut where it may not be moved.
    #[allow(clippy::too_many_arguments)]
    pub fn field(&self, w: &World, prices: Option<&[f64]>, net: usize, mask: u32, vias_ok: bool, via: f64, seeds: &[(Pt, Option<Pt>, u32)], sources: &[Pt]) -> Field {
        let n = self.nx * self.ny;
        // The laid copper of other nets: per cell its connection and the price of moving it.
        let mut soft: Vec<(u32, f32)> = vec![(u32::MAX, 0.0); n * self.nl];
        let shrink = self.cell * 0.75;
        for x in w.items().iter().filter(|x| !x.fixed && x.alive && x.net != net) {
            let price = prices.and_then(|p| p.get(x.conn as usize).copied()).unwrap_or(f64::INFINITY) as f32;
            let reach = self.reach;
            let grow = x.r + reach - shrink;
            let (i0, j0) = self.cell_of(Pt::new(x.bb.lo.x - reach, x.bb.lo.y - reach));
            let (i1, j1) = self.cell_of(Pt::new(x.bb.hi.x + reach, x.bb.hi.y + reach));
            for j in j0..=j1 {
                for i in i0..=i1 {
                    if x.core.dist_pt(self.centre(i, j)) > grow {
                        continue;
                    }
                    for l in (0..self.nl).filter(|l| x.layers & (1 << l) != 0) {
                        let k = self.at(l, i, j);
                        if soft[k].0 == u32::MAX || price > soft[k].1 {
                            soft[k] = (x.conn, price);
                        }
                    }
                }
            }
        }
        let mut d = vec![f32::INFINITY; n * self.nl];
        let mut heap: BinaryHeap<Q> = BinaryHeap::new();
        for &(p, seg, layers) in seeds {
            let pts: Vec<Pt> = match seg {
                None => vec![p],
                Some(b) => {
                    let steps = (p.dist(b) / (self.cell * 0.5)).ceil().max(1.0) as usize;
                    (0..=steps).map(|s| p + (b - p) * (s as f64 / steps as f64)).collect()
                }
            };
            for q in pts {
                let (i, j) = self.cell_of(q);
                for l in (0..self.nl).filter(|l| layers & mask & (1 << l) != 0) {
                    let k = self.at(l, i, j);
                    if d[k] > 0.0 {
                        d[k] = 0.0;
                        heap.push(Q(0.0, k as u32));
                    }
                }
            }
        }
        let src: Vec<usize> = sources.iter().map(|&p| self.cell_of(p)).map(|(i, j)| j * self.nx + i).collect();
        let c = self.cell as f32;
        let diag = c * std::f32::consts::SQRT_2;
        let mut stop = f32::INFINITY;
        while let Some(Q(g, k)) = heap.pop() {
            let k = k as usize;
            if g > d[k] || g > stop {
                if g > stop {
                    break;
                }
                continue;
            }
            if stop.is_infinite() && src.iter().all(|&s| (0..self.nl).any(|l| mask & (1 << l) != 0 && d[l * n + s].is_finite())) {
                // Every source cell has a value on some layer: as far again, and no further.
                stop = g * 1.5 + 5.0;
            }
            let (l, rest) = (k / n, k % n);
            let (i, j) = (rest % self.nx, rest / self.nx);
            for (di, dj, step) in [(1i64, 0i64, c), (-1, 0, c), (0, 1, c), (0, -1, c), (1, 1, diag), (1, -1, diag), (-1, 1, diag), (-1, -1, diag)] {
                let (a, b) = (i as i64 + di, j as i64 + dj);
                if a < 0 || b < 0 || a >= self.nx as i64 || b >= self.ny as i64 {
                    continue;
                }
                let k2 = self.at(l, a as usize, b as usize);
                if !self.open(k2, net) {
                    continue;
                }
                let (c2, p2) = soft[k2];
                let toll = if c2 != u32::MAX && c2 != soft[k].0 { p2 } else { 0.0 };
                if !toll.is_finite() {
                    continue;
                }
                let g2 = g + step + toll;
                if g2 < d[k2] {
                    d[k2] = g2;
                    heap.push(Q(g2, k2 as u32));
                }
            }
            if vias_ok {
                // A via where every layer it would pass is open (a through via: all of them).
                let vo = self.via_owner[rest];
                let through = (vo == FREE || vo == net as u32) && (0..self.nl).all(|m| soft[m * n + rest].1.is_finite());
                if through {
                    for m in (0..self.nl).filter(|&m| m != l && mask & (1 << m) != 0) {
                        let k2 = m * n + rest;
                        let g2 = g + via as f32;
                        if g2 < d[k2] {
                            d[k2] = g2;
                            heap.push(Q(g2, k2 as u32));
                        }
                    }
                }
            }
        }
        Field { d, x0: self.x0, y0: self.y0, cell: self.cell, nx: self.nx, ny: self.ny }
    }
}

/// The cost to the targets of one search, per layer and cell.
pub struct Field {
    d: Vec<f32>,
    x0: f64,
    y0: f64,
    cell: f64,
    nx: usize,
    ny: usize,
}

impl Field {
    /// The cost from `p` on `layer` to the targets, less what the raster may be out by: the least
    /// of its cell and the cells round it. None where none of them has a value.
    pub fn at(&self, p: Pt, layer: usize) -> Option<f64> {
        let i = ((p.x - self.x0) / self.cell).floor() as i64;
        let j = ((p.y - self.y0) / self.cell).floor() as i64;
        let mut best = f32::INFINITY;
        for dj in -1..=1 {
            for di in -1..=1 {
                let (a, b) = (i + di, j + dj);
                if a < 0 || b < 0 || a >= self.nx as i64 || b >= self.ny as i64 {
                    continue;
                }
                best = best.min(self.d[(layer * self.ny + b as usize) * self.nx + a as usize]);
            }
        }
        best.is_finite().then(|| (best as f64 - 1.5 * self.cell).max(0.0))
    }
}

#[derive(PartialEq)]
struct Q(f32, u32);
impl Eq for Q {}
impl PartialOrd for Q {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Q {
    fn cmp(&self, o: &Self) -> Ordering {
        o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
    }
}
