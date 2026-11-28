// SPDX-License-Identifier: Apache-2.0
//! Test points: a bare pad on every net worth probing, put on a free spot next to the net.
//! With a point on each interesting net the board can be probed by hand, and a bed-of-nails
//! fixture can be laid out from the same coordinates.

use crate::board::*;
use crate::geom::*;
use crate::kicad::Doc;
use crate::rng::Rng;
use crate::sexpr::Sx;

#[derive(Clone, Debug)]
pub struct TestPointParams {
    /// Pad diameter, mm.
    pub size: f64,
    /// Pads on the back of the board (the usual side for a fixture) or on the front.
    pub back: bool,
    /// Also nets that only have a generated name such as "Net-(R1-Pad2)".
    pub all: bool,
    /// Only these nets, when not empty.
    pub nets: Vec<usize>,
    /// Free space around a point, mm.
    pub spacing: f64,
}

impl Default for TestPointParams {
    fn default() -> TestPointParams {
        TestPointParams { size: 1.0, back: true, all: false, nets: Vec::new(), spacing: 0.4 }
    }
}

#[derive(Debug, Default)]
pub struct TestPointReport {
    /// (reference, net, position)
    pub added: Vec<(String, usize, Pt)>,
    /// Nets that got no point because no free spot was found near them.
    pub no_room: Vec<usize>,
}

/// Is the net worth a test point? Named signals and supplies are; nets KiCad named by itself
/// and pins left unconnected are not.
pub fn interesting(name: &str) -> bool {
    !name.is_empty() && !name.starts_with("unconnected-") && !name.starts_with("Net-(")
}

/// Add test points to the board file. The board must be read again afterwards (the new parts are
/// in the file tree, not in the model), and routed again: the new pads take room.
pub fn add(board: &Board, doc: &mut Doc, p: &TestPointParams) -> TestPointReport {
    let mut rep = TestPointReport::default();
    let pads = board.net_pads();
    let region = board.bbox().grow(-(board.rules.edge_clearance + p.size / 2.0 + 0.3));
    let half = p.size / 2.0 + p.spacing;
    // Courtyards in the way on the chosen side, through-hole parts on both.
    // A part the size of the board (an outline footprint) is in the way only where its pads are.
    let board_area = board.bbox().area();
    let mut taken: Vec<Aabb> = Vec::new();
    for q in board.parts.iter().filter(|q| q.back == p.back || q.is_through()) {
        let body = q.abs_body();
        if body.area() < 0.4 * board_area {
            taken.push(body);
            continue;
        }
        for d in &q.pads {
            let (c, e) = (q.to_abs(d.pos), d.hx.max(d.hy) + 0.3);
            taken.push(Aabb { lo: Pt::new(c.x - e, c.y - e), hi: Pt::new(c.x + e, c.y + e) });
        }
    }
    let has_tp: Vec<usize> = board.parts.iter().filter(|q| q.refdes.starts_with("TP")).flat_map(|q| q.pads.iter().map(|d| d.net)).collect();
    let mut number = board.parts.iter().filter_map(|q| q.refdes.strip_prefix("TP").and_then(|n| n.parse::<usize>().ok())).max().unwrap_or(0);
    let mut rng = Rng::new(0x5450 ^ board.parts.len() as u64);
    let layer = if p.back { board.layers.last().cloned().unwrap_or_else(|| "B.Cu".into()) } else { board.layers[0].clone() };
    let side = if p.back { "B" } else { "F" };

    for net in 1..board.nets.len() {
        let wanted = if p.nets.is_empty() { p.all && !board.nets[net].starts_with("unconnected-") || interesting(&board.nets[net]) } else { p.nets.contains(&net) };
        if !wanted || pads[net].len() < 2 || has_tp.contains(&net) {
            continue;
        }
        // Nearest free spot to the middle of the net, searched in growing rings.
        let c = pads[net].iter().fold(Pt::default(), |a, b| a + *b) * (1.0 / pads[net].len() as f64);
        let home = Pt::new((c.x * 2.0).round() / 2.0, (c.y * 2.0).round() / 2.0);
        let free = |q: Pt| {
            let b = Aabb { lo: Pt::new(q.x - half, q.y - half), hi: Pt::new(q.x + half, q.y + half) };
            q.x >= region.lo.x && q.y >= region.lo.y && q.x <= region.hi.x && q.y <= region.hi.y
                && taken.iter().all(|t| t.overlap(&b) == 0.0)
                && board.edges.iter().all(|e| dist_pt_seg(q, e.0, e.1) >= board.rules.edge_clearance + half)
        };
        let mut spot = if free(home) { Some(home) } else { None };
        let mut r = 1i64;
        while spot.is_none() && r <= 80 {
            let mut best: Option<(f64, Pt)> = None;
            for k in -r..=r {
                for (dx, dy) in [(k, -r), (k, r), (-r, k), (r, k)] {
                    let q = Pt::new(home.x + dx as f64 * 0.5, home.y + dy as f64 * 0.5);
                    if free(q) {
                        let d = pads[net].iter().map(|a| a.dist(q)).fold(f64::INFINITY, f64::min);
                        if best.map_or(true, |b| d < b.0) {
                            best = Some((d, q));
                        }
                    }
                }
            }
            spot = best.map(|b| b.1);
            r += 1;
        }
        let Some(at) = spot else {
            rep.no_room.push(net);
            continue;
        };
        taken.push(Aabb { lo: Pt::new(at.x - half, at.y - half), hi: Pt::new(at.x + half, at.y + half) });
        number += 1;
        let refdes = format!("TP{number}");
        let text = |name: &str, value: &str, layer: &str, hide: bool| {
            let mut v = vec![
                Sx::str(name),
                Sx::str(value),
                Sx::list("at", vec![Sx::num(0.0), Sx::num(-(p.size / 2.0 + 0.9)), Sx::num(0.0)]),
                Sx::list("layer", vec![Sx::str(layer)]),
            ];
            if hide {
                v.push(Sx::list("hide", vec![Sx::atom("yes")]));
            }
            let mut fx = vec![Sx::list("font", vec![Sx::list("size", vec![Sx::num(0.8), Sx::num(0.8)]), Sx::list("thickness", vec![Sx::num(0.12)])])];
            if p.back {
                fx.push(Sx::list("justify", vec![Sx::atom("mirror")]));
            }
            v.push(Sx::list("effects", fx));
            Sx::list("property", v)
        };
        let node = Sx::list(
            "footprint",
            vec![
                Sx::str(format!("pcbcraft:TestPoint_D{}mm", p.size)),
                Sx::list("layer", vec![Sx::str(layer.clone())]),
                Sx::list("uuid", vec![Sx::str(rng.uuid())]),
                Sx::list("at", vec![Sx::num(at.x), Sx::num(at.y)]),
                text("Reference", &refdes, &format!("{side}.SilkS"), false),
                text("Value", &board.nets[net], &format!("{side}.Fab"), true),
                // Not in the schematic and nothing to buy or place.
                Sx::list("attr", vec![Sx::atom("exclude_from_pos_files"), Sx::atom("exclude_from_bom"), Sx::atom("board_only")]),
                Sx::list(
                    "fp_circle",
                    vec![
                        Sx::list("center", vec![Sx::num(0.0), Sx::num(0.0)]),
                        Sx::list("end", vec![Sx::num(p.size / 2.0 + 0.25), Sx::num(0.0)]),
                        Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(0.05)]), Sx::list("type", vec![Sx::atom("solid")])]),
                        Sx::list("fill", vec![Sx::atom("no")]),
                        Sx::list("layer", vec![Sx::str(format!("{side}.CrtYd"))]),
                    ],
                ),
                Sx::list(
                    "pad",
                    vec![
                        Sx::str("1"),
                        Sx::atom("smd"),
                        Sx::atom("circle"),
                        Sx::list("at", vec![Sx::num(0.0), Sx::num(0.0)]),
                        Sx::list("size", vec![Sx::num(p.size), Sx::num(p.size)]),
                        Sx::list("layers", vec![Sx::str(layer.clone()), Sx::str(format!("{side}.Mask"))]),
                        Sx::list("net", vec![Sx::num(net as f64), Sx::str(board.nets[net].clone())]),
                    ],
                ),
            ],
        );
        doc.root.items_mut().expect("board file is a list").push(node);
        rep.added.push((refdes, net, at));
    }
    rep
}
