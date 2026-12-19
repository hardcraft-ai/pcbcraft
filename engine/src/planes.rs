// SPDX-License-Identifier: Apache-2.0
//! Planes: which nets get the inner layers that are given over to solid copper.
//!
//! Ground comes first, then the supplies in the order of how much of the board hangs on them:
//! the net with the most pads gets the next plane. A plane is a zone over the whole board on one
//! inner layer; KiCad fills it, and the router then gives the pads of its net a via each.

use crate::board::{Board, NO_NET};
use crate::kicad::Doc;
use crate::rng::Rng;
use crate::sexpr::Sx;

#[derive(Clone, Debug)]
pub struct Candidate {
    pub net: usize,
    pub name: String,
    /// Pads on the net: how common it is on this board.
    pub pads: usize,
    /// Of them, supply pins of their parts.
    pub power_pins: usize,
    pub ground: bool,
}

/// How the zones made here are named in the board file. A zone with this name is drawn over the
/// whole board and follows the outline when the board gets a new one.
pub const PLANE_NAME: &str = "plane ";

/// One plane: a layer and the net it carries.
#[derive(Clone, Debug)]
pub struct Plane {
    pub layer: usize,
    pub net: usize,
}

#[derive(Debug, Default)]
pub struct Report {
    pub made: Vec<(String, String, usize)>,
    /// Layers left alone because they carry zones already.
    pub skipped: Vec<String>,
}

/// The nets a plane could carry, the one that gets the first plane first: ground, then supplies
/// by the number of pads on them. A net with two pads is a wire, not a supply.
pub fn rank(board: &Board) -> Vec<Candidate> {
    let mut count = vec![(0usize, 0usize); board.nets.len()];
    for pad in board.parts.iter().flat_map(|p| &p.pads) {
        if pad.net != NO_NET && pad.net < count.len() {
            count[pad.net].0 += 1;
            count[pad.net].1 += pad.power as usize;
        }
    }
    let mut v: Vec<Candidate> = (1..board.nets.len())
        .map(|n| Candidate { net: n, name: board.nets[n].clone(), pads: count[n].0, power_pins: count[n].1, ground: crate::names::ground(&board.nets[n]) })
        .filter(|c| c.pads >= 3 && (c.ground || c.power_pins > 0 || crate::names::supply(&c.name)))
        .collect();
    v.sort_by(|a, b| b.pads.cmp(&a.pads).then(a.net.cmp(&b.net)));
    // The ground with the most pads goes to the front; other grounds stay where their size puts them.
    if let Some(i) = v.iter().position(|c| c.ground) {
        let g = v.remove(i);
        v.insert(0, g);
    }
    v
}

/// The inner layers that become planes when `count` of them do, the first plane first: next to
/// the front, next to the back, then inwards in turn. Every signal layer so gets a plane beside it
/// for as long as there are planes to give.
pub fn plane_layers(board: &Board, count: usize) -> Vec<usize> {
    let n = board.layers.len();
    let (mut lo, mut hi) = (1, n.saturating_sub(2));
    let mut v = Vec::new();
    while v.len() < count && lo <= hi && n > 2 {
        v.push(lo);
        if v.len() < count && hi > lo {
            v.push(hi);
        }
        lo += 1;
        hi = hi.saturating_sub(1);
    }
    v.truncate(count);
    v
}

/// Which net goes on which plane layer: the ranking down the layers; with more planes than
/// supplies the rest are ground again. `nets` names the nets by hand, in order, instead.
pub fn plan(board: &Board, count: usize, nets: &[usize]) -> Vec<Plane> {
    let ranked: Vec<usize> = if nets.is_empty() { rank(board).iter().map(|c| c.net).collect() } else { nets.to_vec() };
    let Some(&first) = ranked.first() else { return Vec::new() };
    plane_layers(board, count).into_iter().enumerate().map(|(i, layer)| Plane { layer, net: *ranked.get(i).unwrap_or(&first) }).collect()
}

/// Draw the planes into the board file: a zone over the whole board on each layer. A layer that
/// has zones already is left as it is.
pub fn apply(board: &Board, doc: &mut Doc, planes: &[Plane]) -> Result<Report, String> {
    let mut rep = Report::default();
    let bb = board.bbox();
    if bb.is_empty() {
        return Err("the board has no size yet: place the parts or give it an outline first".into());
    }
    let root = doc.root.items_mut().ok_or("bad board file")?;
    for p in planes {
        let layer = board.layers.get(p.layer).ok_or("no such layer")?.clone();
        if board.zones.iter().any(|z| z.layers & (1 << p.layer) != 0) {
            rep.skipped.push(layer);
            continue;
        }
        let name = board.net_name(p.net).to_string();
        let mut rng = Rng::new(0x504C_414E ^ ((p.layer as u64) << 32) ^ p.net as u64);
        root.push(zone_sx(board, p.net, &layer, &format!("{PLANE_NAME}{name}"), None, [bb.lo.x, bb.lo.y, bb.hi.x, bb.hi.y], &mut rng));
        let pads = board.parts.iter().flat_map(|q| &q.pads).filter(|d| d.net == p.net).count();
        rep.made.push((layer, name, pads));
    }
    Ok(rep)
}

/// A zone of one net on one layer over a rectangle, filled by KiCad; `priority` above the zones
/// under it on the layer when it is an island in a plane.
fn zone_sx(board: &Board, net: usize, layer: &str, name: &str, priority: Option<i64>, [x0, y0, x1, y1]: [f64; 4], rng: &mut Rng) -> Sx {
    let r = &board.rules;
    let xy = |x: f64, y: f64| Sx::list("xy", vec![Sx::num(x), Sx::num(y)]);
    let mut v = vec![
        Sx::list("net", vec![Sx::num(net as f64)]),
        Sx::list("net_name", vec![Sx::str(board.net_name(net).to_string())]),
        Sx::list("layer", vec![Sx::str(layer.to_string())]),
        Sx::list("uuid", vec![Sx::str(rng.uuid())]),
        Sx::list("name", vec![Sx::str(name.to_string())]),
        Sx::list("hatch", vec![Sx::atom("edge"), Sx::num(0.5)]),
    ];
    if let Some(p) = priority {
        v.push(Sx::list("priority", vec![Sx::num(p as f64)]));
    }
    v.extend([
        Sx::list("connect_pads", vec![Sx::list("clearance", vec![Sx::num(r.clearance)])]),
        Sx::list("min_thickness", vec![Sx::num(r.track_width.max(0.1))]),
        Sx::list("filled_areas_thickness", vec![Sx::atom("no")]),
        Sx::list("fill", vec![Sx::atom("yes"), Sx::list("thermal_gap", vec![Sx::num(r.clearance.max(0.2))]), Sx::list("thermal_bridge_width", vec![Sx::num((2.0 * r.track_width).max(0.3))])]),
        Sx::list("polygon", vec![Sx::list("pts", vec![xy(x0, y0), xy(x1, y0), xy(x1, y1), xy(x0, y1)])]),
    ]);
    Sx::list("zone", v)
}

/// How zones made as islands are named in the board file: they keep their place when the board
/// gets a new outline.
pub const ISLAND_NAME: &str = "island ";

/// What an island of a supply on a plane layer came to.
#[derive(Debug)]
pub struct Island {
    pub layer: String,
    pub net: String,
    pub rect: [f64; 4],
    pub priority: i64,
    /// Pads of the net inside the island, and outside it (those reach it by tracks).
    pub pads_in: usize,
    pub pads_out: usize,
    /// The island's share of the board's area.
    pub share: f64,
    /// Vias of the layer's other planes inside the island: there they reach copper no more.
    pub cut_off: Vec<(String, usize)>,
}

/// An island of a net on a layer: a zone over `rect`, or over the net's pads with a margin when
/// none is given, kept inside the board, its priority above every zone under it on the layer, so
/// that KiCad pours it there and the rest of the layer keeps the plane it has.
/// `after` islands already made on the layer in this run: each gets a priority of its own.
pub fn island(board: &Board, doc: &mut Doc, layer: usize, net: usize, rect: Option<[f64; 4]>, after: i64) -> Result<Island, String> {
    let bb = board.bbox();
    if bb.is_empty() {
        return Err("the board has no size yet: place the parts or give it an outline first".into());
    }
    let lname = board.layers.get(layer).ok_or("no such layer")?.clone();
    if layer == 0 || layer + 1 >= board.layers.len() {
        return Err(format!("{lname} is an outer layer: an island goes on an inner layer"));
    }
    let name = board.net_name(net).to_string();
    let pads: Vec<crate::geom::Aabb> = board.abs_pads().iter().filter(|d| d.net == net).map(|d| d.shape.aabb()).collect();
    let rect = match rect {
        Some(r) => [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])],
        None => {
            if pads.is_empty() {
                return Err(format!("{name} has no pads: give the island's rectangle (LAYER:NET:X0,Y0,X1,Y1)"));
            }
            let m = 1.0;
            let lo = pads.iter().fold((f64::INFINITY, f64::INFINITY), |a, p| (a.0.min(p.lo.x), a.1.min(p.lo.y)));
            let hi = pads.iter().fold((f64::NEG_INFINITY, f64::NEG_INFINITY), |a, p| (a.0.max(p.hi.x), a.1.max(p.hi.y)));
            [lo.0 - m, lo.1 - m, hi.0 + m, hi.1 + m]
        }
    };
    let rect = [rect[0].max(bb.lo.x), rect[1].max(bb.lo.y), rect[2].min(bb.hi.x), rect[3].min(bb.hi.y)];
    if rect[2] <= rect[0] || rect[3] <= rect[1] {
        return Err(format!("the island of {name} lies outside the board"));
    }
    let priority = board.zones.iter().filter(|z| z.layers & (1 << layer) != 0).map(|z| z.priority + 1).max().unwrap_or(0).max(1) + after;
    let inside = |p: &crate::geom::Aabb| {
        let c = ((p.lo.x + p.hi.x) / 2.0, (p.lo.y + p.hi.y) / 2.0);
        c.0 >= rect[0] && c.0 <= rect[2] && c.1 >= rect[1] && c.1 <= rect[3]
    };
    let pads_in = pads.iter().filter(|p| inside(p)).count();
    let mut rng = Rng::new(0x4953_4C41 ^ ((layer as u64) << 32) ^ net as u64);
    let root = doc.root.items_mut().ok_or("bad board file")?;
    root.push(zone_sx(board, net, &lname, &format!("{ISLAND_NAME}{name}"), Some(priority), rect, &mut rng));
    let share = (rect[2] - rect[0]) * (rect[3] - rect[1]) / bb.area().max(1e-9);
    let under: Vec<usize> = board.zones.iter().filter(|z| z.layers & (1 << layer) != 0 && z.net != net && z.net != NO_NET).map(|z| z.net).collect();
    let mut cut_off: Vec<(String, usize)> = Vec::new();
    for v in board.vias.iter().filter(|v| under.contains(&v.net) && v.span.is_none_or(|(a, b)| a.min(b) <= layer && layer <= a.max(b))) {
        if v.pos.x >= rect[0] && v.pos.x <= rect[2] && v.pos.y >= rect[1] && v.pos.y <= rect[3] {
            let n = board.net_name(v.net).to_string();
            match cut_off.iter_mut().find(|c| c.0 == n) {
                Some(c) => c.1 += 1,
                None => cut_off.push((n, 1)),
            }
        }
    }
    Ok(Island { layer: lname, net: name, rect, priority, pads_in, pads_out: pads.len() - pads_in, share, cut_off })
}
