// SPDX-License-Identifier: Apache-2.0
//! Doorways of fine-pitch pads (PCB-375, a trial): the strip of board just outside each long pad
//! of a part with pads close together, the way its track has to leave by. A track of another net
//! that runs across such a strip pays for each millimetre in it, so that a search goes round the
//! front of a row of pads rather than along it, where it would shut every pad it passes in.
//!
//! A raster per layer says whose doorway each cell is; the search adds the toll to the cost of
//! each piece of track it lays through one not its own.

use crate::board::{Board, NO_NET};
use crate::geom::{rot, Pt};

/// No doorway here.
const NONE: u32 = u32::MAX;

pub struct Doors {
    x0: f64,
    y0: f64,
    cell: f64,
    nx: usize,
    ny: usize,
    owner: Vec<u32>,
    /// Price per millimetre of track in another net's doorway.
    pub price: f64,
}

impl Doors {
    /// The doorways of the board's pads that sit closer than `pitch` mm to another of their part
    /// and are at least half as long again as they are wide: `len` mm deep beyond the pad's outer
    /// end, as wide as the pad. None when no pad has one.
    pub fn new(board: &Board, pitch: f64, len: f64, price: f64) -> Option<Doors> {
        let pads = board.abs_pads();
        let nl = board.layers.len();
        let mut count = vec![0usize; board.nets.len()];
        for p in &pads {
            if p.net != NO_NET && p.net < count.len() {
                count[p.net] += 1;
            }
        }
        // (layers, net, outer end, outward unit, half width)
        let mut rects: Vec<(u32, usize, Pt, Pt, f64)> = Vec::new();
        for (i, p) in pads.iter().enumerate() {
            if p.net == NO_NET || count.get(p.net).copied().unwrap_or(0) < 2 {
                continue;
            }
            let (long, short) = if p.shape.hx >= p.shape.hy { (p.shape.hx, p.shape.hy) } else { (p.shape.hy, p.shape.hx) };
            if long < 1.5 * short {
                continue;
            }
            let close = pads.iter().enumerate().any(|(j, q)| j != i && q.part == p.part && q.shape.c.dist(p.shape.c) < pitch);
            if !close {
                continue;
            }
            let axis = if p.shape.hx >= p.shape.hy { rot(Pt::new(1.0, 0.0), p.shape.rot) } else { rot(Pt::new(0.0, 1.0), p.shape.rot) };
            let centre = board.parts[p.part].pos;
            let d = p.shape.c - centre;
            let out = if d.x * axis.x + d.y * axis.y >= 0.0 { axis } else { axis * -1.0 };
            rects.push((p.layers & ((1u32 << nl) - 1), p.net, p.shape.c + out * long, out, short));
        }
        if rects.is_empty() {
            return None;
        }
        let cell = 0.05;
        let (mut lo, mut hi) = (Pt::new(f64::MAX, f64::MAX), Pt::new(f64::MIN, f64::MIN));
        for &(_, _, e, out, _) in &rects {
            for q in [e, e + out * len] {
                lo = Pt::new(lo.x.min(q.x), lo.y.min(q.y));
                hi = Pt::new(hi.x.max(q.x), hi.y.max(q.y));
            }
        }
        let m = 1.0;
        let (x0, y0) = (lo.x - m, lo.y - m);
        let nx = ((hi.x + m - x0) / cell).ceil() as usize + 1;
        let ny = ((hi.y + m - y0) / cell).ceil() as usize + 1;
        let mut d = Doors { x0, y0, cell, nx, ny, owner: vec![NONE; nx * ny * nl], price };
        for &(layers, net, e, out, half) in &rects {
            let side = Pt::new(-out.y, out.x);
            let corners = [e + side * half, e - side * half, e + out * len + side * half, e + out * len - side * half];
            let (cx0, cx1) = corners.iter().fold((f64::MAX, f64::MIN), |a, c| (a.0.min(c.x), a.1.max(c.x)));
            let (cy0, cy1) = corners.iter().fold((f64::MAX, f64::MIN), |a, c| (a.0.min(c.y), a.1.max(c.y)));
            let (i0, j0) = d.cell_of(Pt::new(cx0, cy0));
            let (i1, j1) = d.cell_of(Pt::new(cx1, cy1));
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let c = Pt::new(d.x0 + (i as f64 + 0.5) * cell, d.y0 + (j as f64 + 0.5) * cell);
                    let v = c - e;
                    let along = v.x * out.x + v.y * out.y;
                    let across = (v.x * side.x + v.y * side.y).abs();
                    if along < 0.0 || along > len || across > half {
                        continue;
                    }
                    for l in (0..nl).filter(|l| layers & (1 << l) != 0) {
                        let k = (l * ny + j) * nx + i;
                        d.owner[k] = net as u32;
                    }
                }
            }
        }
        Some(d)
    }

    fn cell_of(&self, p: Pt) -> (usize, usize) {
        let i = ((p.x - self.x0) / self.cell).floor().clamp(0.0, (self.nx - 1) as f64) as usize;
        let j = ((p.y - self.y0) / self.cell).floor().clamp(0.0, (self.ny - 1) as f64) as usize;
        (i, j)
    }

    fn owner_at(&self, p: Pt, layer: usize) -> u32 {
        let (fx, fy) = ((p.x - self.x0) / self.cell, (p.y - self.y0) / self.cell);
        if fx < 0.0 || fy < 0.0 || fx >= self.nx as f64 || fy >= self.ny as f64 {
            return NONE;
        }
        self.owner.get((layer * self.ny + fy as usize) * self.nx + fx as usize).copied().unwrap_or(NONE)
    }

    /// The toll of a run of track of `net` on a layer: the length of it in other nets' doorways
    /// times the price.
    pub fn toll(&self, run: &[Pt], layer: usize, net: usize) -> f64 {
        let step = self.cell / 2.0;
        let mut inside = 0usize;
        for w in run.windows(2) {
            let (a, b) = (w[0], w[1]);
            let n = (a.dist(b) / step).ceil() as usize;
            for s in 0..n {
                let p = a + (b - a) * ((s as f64 + 0.5) / n.max(1) as f64);
                let o = self.owner_at(p, layer);
                if o != NONE && o != net as u32 {
                    inside += 1;
                }
            }
        }
        inside as f64 * step * self.price
    }
}
