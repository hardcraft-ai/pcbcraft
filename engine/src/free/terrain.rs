// SPDX-License-Identifier: Apache-2.0
//! The charges' terrain (a trial, PCB-387): every pad carries the charge of its net, a peak that
//! falls off with distance as a power of 1/r, on the layers the pad's copper is on. The charges of
//! all nets summed are a terrain of hills and valleys per layer; a track is dearer the higher it
//! runs, by the terrain less its own net's charges (a net's charge does not push its own track
//! away). The board's edge is a slope of the same shape. Tracks laid carry no charge: they stand
//! in the way as they always did, and the clearance stays the hard rule it is.
//!
//! A net all of whose pads are joined may let its charges go (`drop`): what is left of the terrain
//! is then lower round its pads, for the nets still to be laid. The control says which nets are
//! done, between passes.
//!
//! `PCBCRAFT_FREE_CHARGE=weight[,power[,reach mm[,edge[,drop]]]]` turns it on: a piece of track
//! costs its length × (1 + weight × the mean height along it).

use super::world::{Kind, World};
use crate::board::{PadKind, NO_NET};
use crate::geom::Pt;
use std::collections::BTreeSet;

/// The distance within which a charge is as good as at its peak, mm (the placer's, gplace).
pub const R0: f64 = 0.5;
/// The raster's cell at its finest, mm, and the most cells along a side.
const CELL: f64 = 0.25;
const CELLS: f64 = 800.0;

pub struct Terrain {
    x0: f64,
    y0: f64,
    cell: f64,
    nx: usize,
    ny: usize,
    nl: usize,
    /// The height at the raster's points, layer by layer: all nets' charges not let go, and the edge.
    u: Vec<f32>,
    /// Per net: its pads' middles with the layers their copper is on.
    pads: Vec<Vec<(Pt, u32)>>,
    /// Per net: its charges are let go.
    dropped: Vec<bool>,
    /// How much a height of 1 adds to the cost of a length.
    pub k: f64,
    pow: f64,
    reach: f64,
    cut: f64,
    pub edge: f64,
    pub drop: bool,
}

impl Terrain {
    /// The terrain the environment asks for, if any.
    pub fn from_env(w: &World, quiet: &dyn Fn(usize) -> bool) -> Option<Terrain> {
        let v = std::env::var("PCBCRAFT_FREE_CHARGE").ok()?;
        let n: Vec<f64> = v.split(',').map(|s| s.trim().parse().unwrap_or(0.0)).collect();
        let k = n.first().copied().unwrap_or(0.0);
        if k <= 0.0 {
            return None;
        }
        let pow = n.get(1).copied().filter(|&p| p > 0.0).unwrap_or(2.0);
        let reach = n.get(2).copied().filter(|&r| r > 0.0).unwrap_or(4.0);
        let edge = n.get(3).copied().unwrap_or(0.0).max(0.0);
        let drop = n.get(4).copied().unwrap_or(0.0) > 0.0;
        Some(Terrain::new(w, k, pow, reach, edge, drop, quiet))
    }

    /// `quiet`: the nets whose pads carry no charge, those a plane carries (PCB-384: they are
    /// joined by a via where they stand and take no room among the tracks).
    pub fn new(w: &World, k: f64, pow: f64, reach: f64, edge: f64, drop: bool, quiet: &dyn Fn(usize) -> bool) -> Terrain {
        let bb = w.bounds();
        let (bw, bh) = (bb.hi.x - bb.lo.x, bb.hi.y - bb.lo.y);
        let cell = CELL.max(bw.max(bh) / CELLS);
        let nx = (bw / cell).ceil() as usize + 2;
        let ny = (bh / cell).ceil() as usize + 2;
        let nl = w.layers();
        let mut nets = 0;
        let mut seen = BTreeSet::new();
        let mut list = Vec::new();
        for x in w.items().iter().filter(|x| x.fixed && x.alive && x.net != NO_NET && !quiet(x.net)) {
            if let Kind::Pad { kind, .. } = x.kind {
                if kind == PadKind::NpThru {
                    continue;
                }
                let c = x.centre();
                // A pad of several shapes is one charge.
                if seen.insert((x.net, (c.x * 1000.0).round() as i64, (c.y * 1000.0).round() as i64, x.layers)) {
                    nets = nets.max(x.net + 1);
                    list.push((x.net, c, x.layers));
                }
            }
        }
        let mut pads = vec![Vec::new(); nets];
        for (net, c, layers) in list {
            pads[net].push((c, layers));
        }
        let mut t = Terrain {
            x0: bb.lo.x,
            y0: bb.lo.y,
            cell,
            nx,
            ny,
            nl,
            u: vec![0.0; nx * ny * nl],
            dropped: vec![false; nets],
            pads,
            k,
            pow,
            reach,
            cut: (1.0 + reach / R0).powf(-pow),
            edge,
            drop,
        };
        for net in 0..nets {
            t.paint(net, 1.0);
        }
        if edge > 0.0 {
            t.paint_edge(w);
        }
        t
    }

    /// What a charge is worth at distance `r`.
    fn kernel(&self, r: f64) -> f64 {
        if r >= self.reach {
            return 0.0;
        }
        let b = 1.0 + r / R0;
        let v = if self.pow == 1.0 {
            1.0 / b
        } else if self.pow == 2.0 {
            1.0 / (b * b)
        } else if self.pow == 4.0 {
            let q = b * b;
            1.0 / (q * q)
        } else {
            b.powf(-self.pow)
        };
        v - self.cut
    }

    fn span(&self, lo: f64, hi: f64, o: f64, n: usize) -> (usize, usize) {
        let a = ((lo - o) / self.cell).floor().clamp(0.0, (n - 1) as f64) as usize;
        let b = ((hi - o) / self.cell).ceil().clamp(0.0, (n - 1) as f64) as usize;
        (a, b)
    }

    /// Add the charges of a net's pads to the raster, `sign` times.
    fn paint(&mut self, net: usize, sign: f32) {
        let pads = std::mem::take(&mut self.pads[net]);
        for &(c, layers) in &pads {
            let (i0, i1) = self.span(c.x - self.reach, c.x + self.reach, self.x0, self.nx);
            let (j0, j1) = self.span(c.y - self.reach, c.y + self.reach, self.y0, self.ny);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let p = Pt::new(self.x0 + i as f64 * self.cell, self.y0 + j as f64 * self.cell);
                    let v = self.kernel(p.dist(c)) as f32;
                    if v <= 0.0 {
                        continue;
                    }
                    for l in (0..self.nl).filter(|l| layers & (1 << l) != 0) {
                        self.u[(l * self.ny + j) * self.nx + i] += sign * v;
                    }
                }
            }
        }
        self.pads[net] = pads;
    }

    /// The edge as a slope: `edge` charges' worth at the nearest point of the outline, on every layer.
    fn paint_edge(&mut self, w: &World) {
        let mut d = vec![f32::INFINITY; self.nx * self.ny];
        for &(a, b) in w.edges() {
            let (i0, i1) = self.span(a.x.min(b.x) - self.reach, a.x.max(b.x) + self.reach, self.x0, self.nx);
            let (j0, j1) = self.span(a.y.min(b.y) - self.reach, a.y.max(b.y) + self.reach, self.y0, self.ny);
            let v = b - a;
            let l2 = v.dot(v).max(1e-18);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let p = Pt::new(self.x0 + i as f64 * self.cell, self.y0 + j as f64 * self.cell);
                    let t = ((p - a).dot(v) / l2).clamp(0.0, 1.0);
                    let r = p.dist(a + v * t) as f32;
                    let k = j * self.nx + i;
                    if r < d[k] {
                        d[k] = r;
                    }
                }
            }
        }
        for (k, &r) in d.iter().enumerate() {
            if !r.is_finite() {
                continue;
            }
            let v = (self.edge * self.kernel(r as f64)) as f32;
            if v > 0.0 {
                for l in 0..self.nl {
                    self.u[l * self.nx * self.ny + k] += v;
                }
            }
        }
    }

    /// The height of all charges at a point of a layer.
    fn at(&self, p: Pt, layer: usize) -> f64 {
        let fx = ((p.x - self.x0) / self.cell).clamp(0.0, self.nx as f64 - 1.001);
        let fy = ((p.y - self.y0) / self.cell).clamp(0.0, self.ny as f64 - 1.001);
        let (i, j) = (fx.floor() as usize, fy.floor() as usize);
        let (a, b) = (fx - i as f64, fy - j as f64);
        let k = (layer.min(self.nl - 1) * self.ny + j) * self.nx + i;
        let u = &self.u;
        u[k] as f64 * (1.0 - a) * (1.0 - b) + u[k + 1] as f64 * a * (1.0 - b) + u[k + self.nx] as f64 * (1.0 - a) * b + u[k + self.nx + 1] as f64 * a * b
    }

    /// What a net's own charges are worth at a point of a layer (nothing once they are let go).
    fn own(&self, net: usize, p: Pt, layer: usize) -> f64 {
        if net >= self.pads.len() || self.dropped[net] {
            return 0.0;
        }
        let mut s = 0.0;
        for &(c, layers) in &self.pads[net] {
            if layers & (1 << layer) == 0 || (p.x - c.x).abs() >= self.reach || (p.y - c.y).abs() >= self.reach {
                continue;
            }
            s += self.kernel(p.dist(c));
        }
        s
    }

    /// The height a track of `net` meets at a point: the others' charges and the edge.
    pub fn height(&self, net: usize, p: Pt, layer: usize) -> f64 {
        (self.at(p, layer) - self.own(net, p, layer)).max(0.0)
    }

    /// The mean height along a piece of track.
    pub fn along(&self, net: usize, a: Pt, b: Pt, layer: usize) -> f64 {
        let n = ((a.dist(b) / (2.0 * self.cell)).ceil() as usize).clamp(1, 64);
        let mut s = 0.0;
        for i in 0..n {
            let t = (i as f64 + 0.5) / n as f64;
            s += self.height(net, a + (b - a) * t, layer);
        }
        s / n as f64
    }

    /// What the terrain adds to the cost of a piece of track of cost `base`.
    pub fn more(&self, net: usize, a: Pt, b: Pt, layer: usize, base: f64) -> f64 {
        base * self.k * self.along(net, a, b, layer)
    }

    /// Say whether a net is all joined; when charges are let go, its own go from (or come back to)
    /// the terrain. True when that changed the terrain.
    pub fn set_done(&mut self, net: usize, done: bool) -> bool {
        if !self.drop || net >= self.dropped.len() || self.dropped[net] == done {
            return false;
        }
        self.paint(net, if done { -1.0 } else { 1.0 });
        self.dropped[net] = done;
        true
    }

    /// Nets whose charges are let go now.
    pub fn let_go(&self) -> usize {
        self.dropped.iter().filter(|&&d| d).count()
    }

    /// What it is, for the log.
    pub fn says(&self) -> String {
        let pads: usize = self.pads.iter().map(|p| p.len()).sum();
        format!(
            "charges: weight {}, power {}, reach {} mm, edge {}, {}; {} pads on a raster of {} x {} x {} at {:.2} mm",
            self.k,
            self.pow,
            self.reach,
            self.edge,
            if self.drop { "let go when a net is joined" } else { "kept" },
            pads,
            self.nx,
            self.ny,
            self.nl,
            self.cell
        )
    }
}
