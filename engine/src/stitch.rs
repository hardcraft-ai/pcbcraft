// SPDX-License-Identifier: Apache-2.0
//! Ground beside a radio line: a row of vias to ground along each side of it, a ground pour
//! around it on its own layer, and its reference layer made whole copper under it. A routing
//! that starts afresh lays it anew, last, for every line whose class has an impedance or a
//! reference layer; `pcbcraft stitch` lays it for the lines named.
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

/// The lines that get their ground by themselves, each routing afresh: the nets of a class
/// with an impedance or a reference layer, grouped by what their ground is. None when there is
/// no ground net to stitch to.
pub fn plan(board: &Board) -> Vec<(Vec<usize>, StitchParams)> {
    let mut out: Vec<(Vec<usize>, StitchParams)> = Vec::new();
    for net in 1..board.nets.len() {
        let class = board.class_of(net).name;
        let Some(lim) = board.limits.iter().find(|l| l.class == class && (l.z0.is_some() || l.ground.is_some())) else { continue };
        if !board.tracks.iter().any(|t| t.net == net) {
            continue;
        }
        let under = lim.ground.as_ref().and_then(|(l, m)| board.layers.iter().position(|x| x == l).map(|i| (i, *m)));
        let ground = under
            .and_then(|(l, _)| board.zones.iter().find(|z| z.layers & (1 << l) != 0 && z.net != 0 && !z.name.starts_with(STITCH_NAME)).map(|z| z.net))
            .or_else(|| board.nets.iter().position(|x| x == "GND"));
        let Some(ground) = ground else { continue };
        let p = StitchParams { pitch: lim.pitch.unwrap_or(1.0), gap: lim.gap.unwrap_or(0.0), ground, pour: 1.0, under };
        match out.iter_mut().find(|(_, q)| q.ground == p.ground && q.under == p.under && q.pitch == p.pitch && q.gap == p.gap) {
            Some((nets, _)) => nets.push(net),
            None => out.push((vec![net], p)),
        }
    }
    out
}

/// Before a routing that starts afresh: the vias stitched beside the lines before are taken up,
/// so that they are in nobody's way.
pub fn take_up(board: &mut Board) {
    let dia = board.rules.via_dia;
    for (nets, p) in plan(board) {
        let near = |b: &Board, v: &Via| {
            v.net == p.ground && v.locked && b.tracks.iter().filter(|t| nets.contains(&t.net)).any(|t| dist_pt_seg(v.pos, t.a, t.b) < t.width / 2.0 + b.class_of(t.net).clearance.max(p.gap) + dia + 0.05)
        };
        let old: Vec<bool> = board.vias.iter().map(|v| near(board, v)).collect();
        let mut i = 0;
        board.vias.retain(|_| {
            i += 1;
            !old[i - 1]
        });
    }
}

/// After the routing: ground beside every line, where there is room. Last, so that it never
/// stands in the way of a connection; the lines went first, so they are where they should be.
/// Returns a note per group of lines.
pub fn renew(board: &mut Board) -> Vec<String> {
    take_up(board);
    let mut notes = Vec::new();
    for (nets, p) in plan(board) {
        let rep = vias(board, &nets, &p);
        let names: Vec<&str> = nets.iter().map(|&n| board.net_name(n)).collect();
        let few = if names.len() > 6 { format!("{} lines", names.len()) } else { names.join(" ") };
        notes.push(format!("ground beside {few}: {} vias to {} every {} mm{}", rep.vias, board.net_name(p.ground), p.pitch, if rep.left_out > 0 { format!(", {} places left out", rep.left_out) } else { String::new() }));
    }
    notes
}

/// The zones of the lines' ground, as the lines now lie: those made before are taken out of
/// the file and the board, and made anew. Returns how many there are.
pub fn sync_zones(board: &mut Board, doc: &mut Doc) -> Result<usize, String> {
    let root = doc.root.items_mut().ok_or("bad board file")?;
    root.retain(|n| !(n.head() == "zone" && n.child("name").and_then(|x| x.text(1)).is_some_and(|x| x.starts_with(STITCH_NAME))));
    board.zones.retain(|z| !z.name.starts_with(STITCH_NAME));
    let mut n = 0;
    for (nets, p) in plan(board) {
        n += zones(board, doc, &nets, &p)?;
    }
    Ok(n)
}

/// Vias, pour and reference copper at once, for `pcbcraft stitch`.
pub fn stitch(board: &mut Board, doc: &mut Doc, nets: &[usize], p: &StitchParams) -> Result<StitchReport, String> {
    let mut rep = vias(board, nets, p);
    rep.zones = zones(board, doc, nets, p)?;
    Ok(rep)
}

/// The vias along both sides of the lines.
pub fn vias(board: &mut Board, nets: &[usize], p: &StitchParams) -> StitchReport {
    let mut rep = StitchReport::default();
    let (dia, drill) = (board.rules.via_dia, board.rules.via_drill);
    let pads = board.abs_pads();
    let keepouts = board.abs_keepouts();
    let nl = board.layers.len();
    for &net in nets {
        let line: Vec<_> = board.tracks.iter().filter(|t| t.net == net).cloned().collect();
        let gap = if p.gap > 0.0 { p.gap } else { board.class_of(net).clearance };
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
        }
    }
    rep
}

/// The pour around the lines on their layer and the whole copper under them on the reference
/// layer, as zones in the file and on the board. Returns how many.
pub fn zones(board: &mut Board, doc: &mut Doc, nets: &[usize], p: &StitchParams) -> Result<usize, String> {
    let r = board.rules.clone();
    let dia = r.via_dia;
    let mut zones: Vec<(usize, usize, Vec<Pt>, i64)> = Vec::new(); // (net, layer, outline, priority)
    for &net in nets {
        let gap = if p.gap > 0.0 { p.gap } else { board.class_of(net).clearance };
        for t in board.tracks.iter().filter(|t| t.net == net) {
            let len = t.a.dist(t.b);
            if len < 1e-6 {
                continue;
            }
            let u = (t.b - t.a) * (1.0 / len);
            let n = Pt::new(-u.y, u.x);
            let off = t.width / 2.0 + gap + dia / 2.0;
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
    let count = zones.len();
    for (k, (net, layer, poly, priority)) in zones.into_iter().enumerate() {
        let mut rng = Rng::new(0x5354_4954 ^ ((layer as u64) << 40) ^ ((net as u64) << 20) ^ k as u64);
        let xy = |q: &Pt| Sx::list("xy", vec![Sx::num((q.x * 1e4).round() / 1e4), Sx::num((q.y * 1e4).round() / 1e4)]);
        let name = format!("{STITCH_NAME}{}", board.net_name(net));
        root.push(Sx::list(
            "zone",
            vec![
                Sx::list("net", vec![Sx::num(p.ground as f64)]),
                Sx::list("net_name", vec![Sx::str(ground.clone())]),
                Sx::list("layer", vec![Sx::str(board.layers[layer].clone())]),
                Sx::list("uuid", vec![Sx::str(rng.uuid())]),
                Sx::list("name", vec![Sx::str(name.clone())]),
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
        let area = (0..poly.len()).map(|i| poly[i].cross(poly[(i + 1) % poly.len()])).sum::<f64>().abs() / 2.0;
        board.zones.push(crate::board::Zone { net: p.ground, layers: 1 << layer, area, polys: vec![poly], priority, fills: Vec::new(), name });
    }
    Ok(count)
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
            // Not in or close beside a ground pad either: the via would take its paste.
            if pd.net == ground {
                d >= if pd.kind == crate::board::PadKind::Smd { crate::drc::via_pad_gap(board, pd.layers) - 1e-9 } else { 0.0 }
            } else {
                clear(pd.net, d)
            }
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
