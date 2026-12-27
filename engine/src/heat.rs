// SPDX-License-Identifier: Apache-2.0
//! The vias that carry a chip's heat from the pad under it to the plane or pour of its net (PCB-136).

use crate::board::{Board, PadKind, Via};
use crate::free::world::{Hits, World};
use crate::geom::*;
use crate::route::RouteParams;

/// From via to via in a heat pad, mm.
const STEP: f64 = 1.0;
/// The most vias one pad is given along a side.
const MOST: usize = 5;

/// Vias in the heat pads of the board's chips, in rows [`STEP`] apart about the pad's middle, each
/// where copper of the net waits on another layer and where it clears everything there is. A pad
/// whose footprint has holes of its own in it is left as drawn. Per pad its name and how many.
pub fn lay(b: &mut Board, p: &RouteParams) -> Vec<(String, usize)> {
    let pads = b.abs_pads();
    let hot: Vec<_> = pads.iter().filter(|a| b.heat_pad(a.part, a.pad) && b.zone_layers(a.net) & !a.layers != 0 && !p.skip_nets.contains(&a.net)).collect();
    let mut out = Vec::new();
    if hot.is_empty() {
        return out;
    }
    let (nl, keepouts) = (b.layers.len(), b.abs_keepouts());
    let mut w = World::new(b, p);
    let mut hits = Hits::new();
    for a in hot {
        if pads.iter().any(|q| q.kind == PadKind::Thru && q.net == a.net && a.shape.sdf(q.shape.c) <= 0.0) {
            continue;
        }
        let (dia, drill) = w.rules.via(a.net);
        let count = |half: f64| ((((2.0 * half - dia) / STEP + 1e-6).floor().max(0.0) as usize) + 1).min(MOST);
        let (nx, ny) = (count(a.shape.hx), count(a.shape.hy));
        let mut n = 0;
        for k in 0..nx * ny {
            let at = Pt::new((k % nx) as f64 - (nx - 1) as f64 / 2.0, (k / nx) as f64 - (ny - 1) as f64 / 2.0);
            let pos = a.shape.c + rot(at * STEP, a.shape.rot);
            // Beside the via that joins the pad already there is no room for another in its row.
            if b.vias.iter().any(|v| v.net == a.net && v.pos.dist(pos) < STEP * 0.7) {
                continue;
            }
            let lands = (0..nl).any(|l| a.layers & (1 << l) == 0 && b.zone_at(pos, l, &keepouts).is_some_and(|z| b.zones[z].net == a.net));
            w.via_cast(pos, a.net, &mut hits);
            if !lands || !hits.free() || a.shape.sdf(pos) > -dia / 2.0 {
                continue;
            }
            w.lay_via(pos, dia, drill, a.net, 0);
            b.vias.push(Via { pos, dia, drill, net: a.net, span: None, locked: false });
            n += 1;
        }
        if n > 0 {
            out.push((format!("{}.{}", b.parts[a.part].refdes, b.parts[a.part].pads[a.pad].name), n));
        }
    }
    out
}
