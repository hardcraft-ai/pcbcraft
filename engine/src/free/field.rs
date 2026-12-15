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
        let soft = self.soft_of(w, prices, net);
        let mut d = vec![f32::INFINITY; n * self.nl];
        let mut heap: BinaryHeap<Q> = BinaryHeap::new();
        self.seed_cells(seeds, mask, |k| {
            if d[k] > 0.0 {
                d[k] = 0.0;
                heap.push(Q(0.0, k as u32));
            }
        });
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

    /// The cells of the seeds of a field (points, or segments stepped along) on the layers of
    /// `mask`, each handed to `f`.
    fn seed_cells(&self, seeds: &[(Pt, Option<Pt>, u32)], mask: u32, mut f: impl FnMut(usize)) {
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
                    f(self.at(l, i, j));
                }
            }
        }
    }

    /// The laid copper of other nets than `net`: per cell its connection and the price of moving
    /// it (`prices`, by connection; without a price it may not be moved: infinite).
    fn soft_of(&self, w: &World, prices: Option<&[f64]>, net: usize) -> Vec<(u32, f32)> {
        let n = self.nx * self.ny;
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
        soft
    }

    /// The same estimate with a harmonic part in it (a trial, PCB-384): the board as a sheet that
    /// conducts on each layer of `mask`, the layers joined where a via fits; the sources held at
    /// potential 1, the targets at 0, the fixed copper of other nets an insulator, their laid
    /// copper a poor conductor. The potential is least where the ways on to the targets are many
    /// and wide, so a search that weighs it keeps to the roomy side of two ways of one length and
    /// leaves the narrow one to the nets that have no other.
    ///
    /// `base` is the cost field of the same search ([`FixedMap::field`]); what comes back is
    /// `(1 - share) × base + share × D × potential`, D the cost at the sources, in the window
    /// round the link, and `base` as it is elsewhere. None where there is nothing to work out.
    #[allow(clippy::too_many_arguments)]
    pub fn harmonic(&self, w: &World, prices: Option<&[f64]>, net: usize, mask: u32, vias_ok: bool, via: f64, seeds: &[(Pt, Option<Pt>, u32)], sources: &[(Pt, u32)], base: &Field, h: &Harmonic) -> Option<(Field, usize)> {
        let n = self.nx * self.ny;
        let ls: Vec<usize> = (0..self.nl).filter(|l| mask & (1 << l) != 0).collect();
        if ls.is_empty() || sources.is_empty() || seeds.is_empty() {
            return None;
        }
        // The window: the link's cells and half its span again round them, 5 mm at the least.
        let (mut lo, mut hi) = ((usize::MAX, usize::MAX), (0usize, 0usize));
        let ends = seeds.iter().flat_map(|&(p, seg, _)| std::iter::once(p).chain(seg)).chain(sources.iter().map(|s| s.0));
        for p in ends {
            let (i, j) = self.cell_of(p);
            lo = (lo.0.min(i), lo.1.min(j));
            hi = (hi.0.max(i), hi.1.max(j));
        }
        let pad = ((hi.0 - lo.0).max(hi.1 - lo.1) / 2).max((5.0 / self.cell).ceil() as usize);
        let (i0, j0) = (lo.0.saturating_sub(pad), lo.1.saturating_sub(pad));
        let (i1, j1) = ((hi.0 + pad).min(self.nx - 1), (hi.1 + pad).min(self.ny - 1));
        let (wx, wy, wl) = (i1 - i0 + 1, j1 - j0 + 1, ls.len());
        let wn = wx * wy;
        let soft = self.soft_of(w, prices, net);
        // What each cell conducts: 1 free, `soft` under laid copper that may be moved, 0 shut.
        let mut g = vec![0f64; wn * wl];
        for (a, &l) in ls.iter().enumerate() {
            let (mut open, mut taken) = (0usize, 0usize);
            for j in 0..wy {
                for i in 0..wx {
                    let k = self.at(l, i0 + i, j0 + j);
                    if !self.open(k, net) {
                        continue;
                    }
                    open += 1;
                    let (c, p) = soft[k];
                    g[a * wn + j * wx + i] = if c == u32::MAX {
                        1.0
                    } else {
                        taken += 1;
                        if p.is_finite() { h.soft } else { 0.0 }
                    };
                }
            }
            // Layer balance: a layer with copper laid on it conducts worse as a whole.
            if h.balance > 0.0 && open > 0 {
                let f = 1.0 / (1.0 + h.balance * taken as f64 / open as f64);
                g[a * wn..(a + 1) * wn].iter_mut().for_each(|v| *v *= f);
            }
        }
        // The edge as a mountain: within `edge` of anything shut the sheet conducts less.
        if h.edge > 0.0 {
            let far = (h.edge / self.cell).max(1.0);
            for a in 0..wl {
                let gl = &mut g[a * wn..(a + 1) * wn];
                let mut dist: Vec<f64> = gl.iter().map(|&v| if v > 0.0 { f64::INFINITY } else { 0.0 }).collect();
                let step = |dist: &mut [f64], k: usize, k2: usize, c: f64| {
                    if dist[k2] + c < dist[k] {
                        dist[k] = dist[k2] + c;
                    }
                };
                for j in 0..wy {
                    for i in 0..wx {
                        let k = j * wx + i;
                        if i > 0 { step(&mut dist, k, k - 1, 1.0); }
                        if j > 0 { step(&mut dist, k, k - wx, 1.0); }
                        if i > 0 && j > 0 { step(&mut dist, k, k - wx - 1, std::f64::consts::SQRT_2); }
                        if i + 1 < wx && j > 0 { step(&mut dist, k, k - wx + 1, std::f64::consts::SQRT_2); }
                    }
                }
                for j in (0..wy).rev() {
                    for i in (0..wx).rev() {
                        let k = j * wx + i;
                        if i + 1 < wx { step(&mut dist, k, k + 1, 1.0); }
                        if j + 1 < wy { step(&mut dist, k, k + wx, 1.0); }
                        if i + 1 < wx && j + 1 < wy { step(&mut dist, k, k + wx + 1, std::f64::consts::SQRT_2); }
                        if i > 0 && j + 1 < wy { step(&mut dist, k, k + wx - 1, std::f64::consts::SQRT_2); }
                    }
                }
                for (v, d) in gl.iter_mut().zip(&dist) {
                    *v *= (d / far).clamp(0.0, 1.0);
                }
            }
        }
        // The cells held at a potential: the targets at 0, the sources at 1 (a target wins).
        let mut held = vec![false; wn * wl];
        let mut x = vec![0f64; wn * wl];
        let local = |k: usize| -> Option<usize> {
            let (l, rest) = (k / n, k % n);
            let (i, j) = (rest % self.nx, rest / self.nx);
            let a = ls.iter().position(|&m| m == l)?;
            (i >= i0 && i <= i1 && j >= j0 && j <= j1).then(|| a * wn + (j - j0) * wx + (i - i0))
        };
        let mut src_cells: Vec<usize> = Vec::new();
        for &(p, layers) in sources {
            let (i, j) = self.cell_of(p);
            let on = if layers & mask != 0 { layers & mask } else { mask };
            for l in (0..self.nl).filter(|l| on & (1 << l) != 0) {
                if let Some(q) = local(self.at(l, i, j)) {
                    held[q] = true;
                    x[q] = 1.0;
                    src_cells.push(self.at(l, i, j));
                }
            }
        }
        let mut sinks = 0usize;
        self.seed_cells(seeds, mask, |k| {
            if let Some(q) = local(k) {
                held[q] = true;
                x[q] = 0.0;
                sinks += 1;
            }
        });
        if sinks == 0 || !x.iter().any(|&v| v > 0.0) {
            return None;
        }
        for q in 0..wn * wl {
            if held[q] && g[q] <= 0.0 {
                g[q] = 1.0;
            }
        }
        // Between layers: where a through via fits, as much as a track of the via's cost in length.
        let gv1 = self.cell / via.max(self.cell);
        let gv: Vec<f64> = (0..wn).map(|c| {
            if !vias_ok || wl < 2 {
                return 0.0;
            }
            let rest = (j0 + c / wx) * self.nx + i0 + c % wx;
            let vo = self.via_owner[rest];
            if (vo == FREE || vo == net as u32) && (0..self.nl).all(|m| soft[m * n + rest].1.is_finite()) { gv1 } else { 0.0 }
        }).collect();
        // The cost at the sources, as `base` has it: the potential is scaled to it.
        let at_src: Vec<f32> = src_cells.iter().map(|&k| base.d[k]).filter(|v| v.is_finite()).collect();
        if at_src.is_empty() {
            return None;
        }
        let scale = at_src.iter().sum::<f32>() as f64 / at_src.len() as f64;
        let mut sheet = Sheet { wx, wy, wl, g, gv, held, x };
        let iters = sheet.solve(h.iters);
        let (held, x) = (sheet.held, sheet.x);
        let live = sheet.g;
        let mut d = base.d.clone();
        for (a, &l) in ls.iter().enumerate() {
            for j in 0..wy {
                for i in 0..wx {
                    let q = a * wn + j * wx + i;
                    let k = self.at(l, i0 + i, j0 + j);
                    if d[k].is_finite() && (held[q] || live[q] > 0.0) {
                        d[k] = ((1.0 - h.share) * d[k] as f64 + h.share * scale * x[q].clamp(0.0, 1.0)) as f32;
                    }
                }
            }
        }
        Some((Field { d, x0: self.x0, y0: self.y0, cell: self.cell, nx: self.nx, ny: self.ny }, iters))
    }
}

/// The sheet of one harmonic solve: `wl` layers of `wx` × `wy` cells, what each conducts (`g`), what
/// joins the layers at each column (`gv`), the cells held at a potential and the potentials (`x`).
struct Sheet {
    wx: usize,
    wy: usize,
    wl: usize,
    g: Vec<f64>,
    gv: Vec<f64>,
    held: Vec<bool>,
    x: Vec<f64>,
}

impl Sheet {
    /// The potentials worked out, `iters` iterations at most on each level: first on a sheet of
    /// half the cells each way, whose answer is where this one starts (and so on down), then
    /// here. The coarse levels settle what is far apart, which a plain iteration is slow at.
    /// Returns the iterations spent, each counted by the share of this level's cells it touched.
    fn solve(&mut self, iters: usize) -> usize {
        let mut spent = 0;
        if self.wx.min(self.wy) >= 12 {
            let mut c = self.coarse();
            spent += c.solve(iters).div_ceil(4);
            let (cwx, cn) = (c.wx, c.wx * c.wy);
            let wn = self.wx * self.wy;
            for a in 0..self.wl {
                for j in 0..self.wy {
                    for i in 0..self.wx {
                        let q = a * wn + j * self.wx + i;
                        if !self.held[q] {
                            self.x[q] = c.x[a * cn + (j / 2) * cwx + i / 2];
                        }
                    }
                }
            }
        }
        spent + self.cg(iters)
    }

    /// The same sheet with half the cells each way: a cell conducts the mean of its four, is
    /// held where any of them is (at the least of their potentials: a target wins), and its
    /// column joins the layers as much as its four together.
    fn coarse(&self) -> Sheet {
        let (cwx, cwy) = (self.wx.div_ceil(2), self.wy.div_ceil(2));
        let (wn, cn) = (self.wx * self.wy, cwx * cwy);
        let mut c = Sheet { wx: cwx, wy: cwy, wl: self.wl, g: vec![0.0; cn * self.wl], gv: vec![0.0; cn], held: vec![false; cn * self.wl], x: vec![0.0; cn * self.wl] };
        let mut count = vec![0u8; cn];
        for j in 0..self.wy {
            for i in 0..self.wx {
                let cq = (j / 2) * cwx + i / 2;
                count[cq] += 1;
                c.gv[cq] += self.gv[j * self.wx + i];
                for a in 0..self.wl {
                    let (q, k) = (a * wn + j * self.wx + i, a * cn + cq);
                    c.g[k] += self.g[q];
                    if self.held[q] {
                        c.x[k] = if c.held[k] { c.x[k].min(self.x[q]) } else { self.x[q] };
                        c.held[k] = true;
                    }
                }
            }
        }
        for a in 0..self.wl {
            for cq in 0..cn {
                c.g[a * cn + cq] /= count[cq].max(1) as f64;
            }
        }
        c
    }

    /// Conjugate gradients on the cells not held, each row weighed by its diagonal, from the
    /// potentials as they stand. Returns the iterations run.
    fn cg(&mut self, iters: usize) -> usize {
        let (wx, wy, wl) = (self.wx, self.wy, self.wl);
        let wn = wx * wy;
        let (g, gv, held) = (&self.g, &self.gv, &self.held);
        // Between two cells side by side: the harmonic mean of what the two conduct.
        let hm = |a: f64, b: f64| if a > 0.0 && b > 0.0 { 2.0 * a * b / (a + b) } else { 0.0 };
        let mut cx = vec![0f64; wn * wl];
        let mut cy = vec![0f64; wn * wl];
        let mut diag = vec![0f64; wn * wl];
        for a in 0..wl {
            for j in 0..wy {
                for i in 0..wx {
                    let k = a * wn + j * wx + i;
                    if i + 1 < wx {
                        cx[k] = hm(g[k], g[k + 1]);
                        diag[k] += cx[k];
                        diag[k + 1] += cx[k];
                    }
                    if j + 1 < wy {
                        cy[k] = hm(g[k], g[k + wx]);
                        diag[k] += cy[k];
                        diag[k + wx] += cy[k];
                    }
                }
            }
        }
        // The layers a column joins: those that conduct there, two at the least.
        let joined: Vec<usize> = (0..wn).map(|c| if gv[c] > 0.0 { (0..wl).filter(|&a| g[a * wn + c] > 0.0).count() } else { 0 }).collect();
        for c in (0..wn).filter(|&c| joined[c] >= 2) {
            for a in (0..wl).filter(|&a| g[a * wn + c] > 0.0) {
                diag[a * wn + c] += gv[c] * (joined[c] - 1) as f64;
            }
        }
        // The sheet's equations, out = L v: per cell the currents to its neighbours.
        let lap = |v: &[f64], out: &mut [f64]| {
            out.iter_mut().for_each(|o| *o = 0.0);
            for k in 0..wn * wl {
                if cx[k] > 0.0 {
                    let d = cx[k] * (v[k] - v[k + 1]);
                    out[k] += d;
                    out[k + 1] -= d;
                }
                if cy[k] > 0.0 {
                    let d = cy[k] * (v[k] - v[k + wx]);
                    out[k] += d;
                    out[k + wx] -= d;
                }
            }
            for c in (0..wn).filter(|&c| joined[c] >= 2) {
                let s: f64 = (0..wl).filter(|&a| g[a * wn + c] > 0.0).map(|a| v[a * wn + c]).sum();
                for a in (0..wl).filter(|&a| g[a * wn + c] > 0.0) {
                    out[a * wn + c] += gv[c] * (joined[c] as f64 * v[a * wn + c] - s);
                }
            }
        };
        let free: Vec<bool> = (0..wn * wl).map(|q| !held[q] && diag[q] > 0.0).collect();
        let x = &mut self.x;
        let mut r = vec![0f64; wn * wl];
        let mut ap = vec![0f64; wn * wl];
        lap(x, &mut r);
        for q in 0..wn * wl {
            r[q] = if free[q] { -r[q] } else { 0.0 };
        }
        let mut z: Vec<f64> = (0..wn * wl).map(|q| if free[q] { r[q] / diag[q] } else { 0.0 }).collect();
        let mut p = z.clone();
        let mut rz: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
        // Against the first residual of a start from nothing but the held cells, so that a good
        // start is not asked for more than a poor one.
        let floor = {
            let x0: Vec<f64> = (0..wn * wl).map(|q| if held[q] { x[q] } else { 0.0 }).collect();
            lap(&x0, &mut ap);
            1e-7 * (0..wn * wl).filter(|&q| free[q]).map(|q| ap[q] * ap[q] / diag[q]).sum::<f64>()
        };
        let mut n = 0usize;
        while n < iters && rz > floor && rz > 0.0 {
            lap(&p, &mut ap);
            let mut pap = 0.0;
            for q in 0..wn * wl {
                if free[q] {
                    pap += p[q] * ap[q];
                } else {
                    ap[q] = 0.0;
                }
            }
            if pap <= 0.0 {
                break;
            }
            let alpha = rz / pap;
            let mut rz2 = 0.0;
            for q in 0..wn * wl {
                x[q] += alpha * p[q];
                r[q] -= alpha * ap[q];
                z[q] = if free[q] { r[q] / diag[q] } else { 0.0 };
                rz2 += r[q] * z[q];
            }
            let beta = rz2 / rz;
            for q in 0..wn * wl {
                p[q] = z[q] + beta * p[q];
            }
            rz = rz2;
            n += 1;
        }
        n
    }
}

/// The harmonic part of a search's estimate (a trial, PCB-384): how much of the estimate it makes
/// and what the sheet it is worked out on conducts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Harmonic {
    /// Its share of the estimate, 0..1 (the rest is the cost round what is fixed).
    pub share: f64,
    /// What laid copper of other nets that may be moved conducts, of free board.
    pub soft: f64,
    /// Within this of anything shut the board conducts less, down to nothing at it, mm (0: no such).
    pub edge: f64,
    /// How much a layer's laid copper lowers what the whole layer conducts (0: not at all).
    pub balance: f64,
    /// Iterations of a solve at most.
    pub iters: usize,
    /// The raster's cell, mm.
    pub cell: f64,
}

impl Harmonic {
    /// `PCBCRAFT_FREE_HARMONIC=share[,soft[,edge[,balance[,iters[,cell]]]]]`: the harmonic part on,
    /// for trials. Left out: soft 0.1, edge 0, balance 1, iters 60 (on each level of the solve), cell 0.3.
    pub fn of_env() -> Option<Harmonic> {
        let v = std::env::var("PCBCRAFT_FREE_HARMONIC").ok()?;
        let n: Vec<f64> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        let at = |i: usize, d: f64| n.get(i).copied().unwrap_or(d);
        let share = *n.first()?;
        (share > 0.0).then(|| Harmonic { share: share.min(1.0), soft: at(1, 0.1), edge: at(2, 0.0), balance: at(3, 1.0), iters: at(4, 60.0) as usize, cell: at(5, 0.3).max(0.05) })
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
