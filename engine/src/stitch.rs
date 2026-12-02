// SPDX-License-Identifier: Apache-2.0
//! Ground beside a radio line: a row of vias to ground along each side of it, a ground pour
//! around it on its own layer, and its reference layer made whole copper under it.
//!
//! The judgement (which line, how close, how dense) is the designer's or the AI's; this is the
//! mechanical part: every via is checked against the copper around it, and one that does not
//! fit is left out and counted.

use crate::board::{Board, Via};
use crate::geom::{dist_pt_seg, point_in_poly, Pt};
use crate::kicad::Doc;
use crate::rng::Rng;
use crate::sexpr::Sx;

pub struct StitchParams {
    /// Along the line, from via to via, mm.
    pub pitch: f64,
    /// From the edge of the line to the edge of a via, mm; 0 for the line's clearance.
    pub gap: f64,
    /// The ground net.
    pub ground: usize,
    /// How far the pour reaches beyond the vias on the line's own layer, mm; 0 for no pour.
    pub pour: f64,
    /// The reference layer to be made whole under the line, and how far beyond its edges, mm.
    pub under: Option<(usize, f64)>,
}

#[derive(Default)]
pub struct StitchReport {
    pub vias: usize,
    /// Places along the line where a via did not fit.
    pub left_out: usize,
    pub zones: usize,
}

/// Name of the zones made here, followed by the line's net.
pub const STITCH_NAME: &str = "stitch ";

pub fn stitch(board: &mut Board, doc: &mut Doc, nets: &[usize], p: &StitchParams) -> Result<StitchReport, String> {
    let mut rep = StitchReport::default();
    let r = board.rules.clone();
    let (dia, drill) = (r.via_dia, r.via_drill);
    let pads = board.abs_pads();
    let keepouts = board.abs_keepouts();
    let nl = board.layers.len();
    let mut zones: Vec<(usize, usize, Vec<Pt>, i64)> = Vec::new(); // (net, layer, outline, priority)
    for &net in nets {
        let line: Vec<_> = board.tracks.iter().filter(|t| t.net == net).cloned().collect();
        if line.is_empty() {
            continue;
        }
        let clearance = board.class_of(net).clearance;
        let gap = if p.gap > 0.0 { p.gap } else { clearance };
        for t in &line {
            let len = t.a.dist(t.b);
            if len < 1e-6 {
                continue;
            }
            let u = (t.b - t.a) * (1.0 / len);
            let n = Pt::new(-u.y, u.x);
            let off = t.width / 2.0 + gap + dia / 2.0;
            // Vias at the middle of each pitch, so that a run of pieces keeps the spacing.
            let count = (len / p.pitch).floor().max(1.0) as usize;
            let step = len / count as f64;
            for i in 0..count {
                for side in [1.0, -1.0] {
                    let at = t.a + u * (step * (i as f64 + 0.5)) + n * (off * side);
                    if fits(board, &pads, &keepouts, &line, at, p.ground, gap, dia, drill, nl) {
                        board.vias.push(Via { pos: at, dia, drill, net: p.ground, span: None, locked: true });
                        rep.vias += 1;
                    } else {
                        rep.left_out += 1;
                    }
                }
            }
            let band = |half: f64| -> Vec<Pt> {
                let (a, b) = (t.a - u * half, t.b + u * half);
                vec![a + n * half, b + n * half, b - n * half, a - n * half]
            };
            if p.pour > 0.0 {
                zones.push((net, t.layer, band(off + dia / 2.0 + p.pour), 5));
            }
            if let Some((layer, margin)) = p.under.filter(|u| u.0 != t.layer) {
                zones.push((net, layer, band(t.width / 2.0 + margin), 10));
            }
        }
    }
    let root = doc.root.items_mut().ok_or("bad board file")?;
    let ground = board.net_name(p.ground).to_string();
    for (net, layer, poly, priority) in zones {
        let mut rng = Rng::new(0x5354_4954 ^ ((layer as u64) << 40) ^ ((net as u64) << 20) ^ rep.zones as u64);
        let xy = |q: &Pt| Sx::list("xy", vec![Sx::num((q.x * 1e4).round() / 1e4), Sx::num((q.y * 1e4).round() / 1e4)]);
        root.push(Sx::list(
            "zone",
            vec![
                Sx::list("net", vec![Sx::num(p.ground as f64)]),
                Sx::list("net_name", vec![Sx::str(ground.clone())]),
                Sx::list("layer", vec![Sx::str(board.layers[layer].clone())]),
                Sx::list("uuid", vec![Sx::str(rng.uuid())]),
                Sx::list("name", vec![Sx::str(format!("{STITCH_NAME}{}", board.net_name(net)))]),
                Sx::list("hatch", vec![Sx::atom("edge"), Sx::num(0.5)]),
                Sx::list("priority", vec![Sx::num(priority as f64)]),
                // Solid to the ground pads and vias: no thermal spokes on a radio ground.
                Sx::list("connect_pads", vec![Sx::atom("yes"), Sx::list("clearance", vec![Sx::num(r.clearance)])]),
                Sx::list("min_thickness", vec![Sx::num(r.track_width.max(0.1))]),
                Sx::list("filled_areas_thickness", vec![Sx::atom("no")]),
                Sx::list("fill", vec![Sx::atom("yes"), Sx::list("thermal_gap", vec![Sx::num(r.clearance.max(0.2))]), Sx::list("thermal_bridge_width", vec![Sx::num((2.0 * r.track_width).max(0.3))])]),
                Sx::list("polygon", vec![Sx::list("pts", poly.iter().map(xy).collect())]),
            ],
        ));
        rep.zones += 1;
    }
    Ok(rep)
}

/// Does a ground via fit here: clear of the line by the gap, of every other net's copper by the
/// clearance, of other holes, of the edge and of areas closed to vias?
#[allow(clippy::too_many_arguments)]
fn fits(board: &Board, pads: &[crate::board::AbsPad], keepouts: &[crate::board::Keepout], line: &[crate::board::Track], at: Pt, ground: usize, gap: f64, dia: f64, drill: f64, nl: usize) -> bool {
    let r = &board.rules;
    let half = dia / 2.0;
    let clear = |net: usize, cl: f64| net == ground || cl >= board.pair_clearance(ground, net) - 1e-9;
    line.iter().all(|t| dist_pt_seg(at, t.a, t.b) - t.width / 2.0 - half >= gap - 1e-9)
        && pads.iter().all(|pd| {
            let d = pd.shape.sdf(at) - half;
            // Not in a ground pad either: the via would take its solder.
            if pd.net == ground { d >= 0.0 } else { clear(pd.net, d) }
        })
        && board.tracks.iter().all(|t| clear(t.net, dist_pt_seg(at, t.a, t.b) - t.width / 2.0 - half))
        && board.vias.iter().all(|v| {
            let d = v.pos.dist(at);
            d - v.drill / 2.0 - drill / 2.0 >= r.hole_to_hole - 1e-9 && clear(v.net, d - v.dia / 2.0 - half)
        })
        && board.edges.iter().all(|&(a, b)| dist_pt_seg(at, a, b) - half >= r.edge_clearance - 1e-9)
        && (board.edges.is_empty() || {
            let bb = board.bbox();
            at.x > bb.lo.x && at.x < bb.hi.x && at.y > bb.lo.y && at.y < bb.hi.y
        })
        && keepouts.iter().filter(|k| k.no_vias && k.layers & ((1u32 << nl) - 1) != 0).all(|k| !point_in_poly(at, &k.poly))
}
