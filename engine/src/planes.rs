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

/// The last part of a net name, without sheet path and in capitals: `/Power/+3V3` is `+3V3`.
fn short(name: &str) -> String {
    name.rsplit('/').next().unwrap_or(name).to_uppercase()
}

fn is_ground(name: &str) -> bool {
    let s = short(name);
    // GND1 and GND_ISO are grounds; GNDDET is a signal that happens to begin the same way.
    let numbered = s.strip_prefix("GND").is_some_and(|rest| rest.starts_with('_') || rest.chars().all(|c| c.is_ascii_digit()));
    matches!(s.as_str(), "GNDD" | "GNDA" | "AGND" | "DGND" | "PGND" | "VSS" | "VSSA" | "GROUND" | "0V" | "EARTH") || numbered
}

/// A supply by its name, for boards whose symbols do not say which pins are supply pins.
fn named_supply(name: &str) -> bool {
    let s = short(name);
    let rail = (s.starts_with('+') || s.starts_with('-')) && s.chars().nth(1).is_some_and(|c| c.is_ascii_digit());
    rail || ["VCC", "VDD", "VBAT", "VBUS", "VIN", "VSYS", "3V3", "1V8", "5V0", "12V"].iter().any(|k| s.contains(k)) || matches!(s.as_str(), "5V" | "3V" | "12V" | "24V")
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
        .map(|n| Candidate { net: n, name: board.nets[n].clone(), pads: count[n].0, power_pins: count[n].1, ground: is_ground(&board.nets[n]) })
        .filter(|c| c.pads >= 3 && (c.ground || c.power_pins > 0 || named_supply(&c.name)))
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
    let r = &board.rules;
    let root = doc.root.items_mut().ok_or("bad board file")?;
    for p in planes {
        let layer = board.layers.get(p.layer).ok_or("no such layer")?.clone();
        if board.zones.iter().any(|z| z.layers & (1 << p.layer) != 0) {
            rep.skipped.push(layer);
            continue;
        }
        let name = board.net_name(p.net).to_string();
        let mut rng = Rng::new(0x504C_414E ^ ((p.layer as u64) << 32) ^ p.net as u64);
        let xy = |x: f64, y: f64| Sx::list("xy", vec![Sx::num(x), Sx::num(y)]);
        root.push(Sx::list(
            "zone",
            vec![
                Sx::list("net", vec![Sx::num(p.net as f64)]),
                Sx::list("net_name", vec![Sx::str(name.clone())]),
                Sx::list("layer", vec![Sx::str(layer.clone())]),
                Sx::list("uuid", vec![Sx::str(rng.uuid())]),
                Sx::list("name", vec![Sx::str(format!("{PLANE_NAME}{name}"))]),
                Sx::list("hatch", vec![Sx::atom("edge"), Sx::num(0.5)]),
                Sx::list("connect_pads", vec![Sx::list("clearance", vec![Sx::num(r.clearance)])]),
                Sx::list("min_thickness", vec![Sx::num(r.track_width.max(0.1))]),
                Sx::list("filled_areas_thickness", vec![Sx::atom("no")]),
                Sx::list(
                    "fill",
                    vec![Sx::atom("yes"), Sx::list("thermal_gap", vec![Sx::num(r.clearance.max(0.2))]), Sx::list("thermal_bridge_width", vec![Sx::num((2.0 * r.track_width).max(0.3))])],
                ),
                Sx::list("polygon", vec![Sx::list("pts", vec![xy(bb.lo.x, bb.lo.y), xy(bb.hi.x, bb.lo.y), xy(bb.hi.x, bb.hi.y), xy(bb.lo.x, bb.hi.y)])]),
            ],
        ));
        let pads = board.parts.iter().flat_map(|q| &q.pads).filter(|d| d.net == p.net).count();
        rep.made.push((layer, name, pads));
    }
    Ok(rep)
}
