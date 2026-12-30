// SPDX-License-Identifier: Apache-2.0
//! Lines that must keep an impedance: radio lines, USB and Ethernet pairs, fast single-ended
//! signals. Which net is such a line, and what it must be, is the designer's or the assistant's
//! to decide; here are the two mechanical parts.
//!
//! - `fence`: vias to ground in a row along each side of a line, each one checked against the
//!   copper around it and joined to a ground zone, the ones that do not fit left out and counted.
//! - `report`: what a line is: its widths and what they give on their layers, its layers and vias,
//!   whether the copper under it on its reference layer is whole, and how far it runs without a
//!   ground via beside it.

use crate::board::{Board, PadKind, Via, NO_NET};
use crate::calc;
use crate::maker::Stackup;
use crate::geom::{dist_pt_seg, point_in_poly, Pt};
use crate::json::Json;

#[derive(Clone, Debug)]
pub struct FenceParams {
    /// The ground net the vias belong to.
    pub ground: usize,
    /// From via to via along the line, mm.
    pub pitch: f64,
    /// From the line's edge to the via's copper, mm; 0: the larger of the two nets' clearances.
    pub gap: f64,
    /// Both sides (0), the left (-1) or the right (1) as the line runs.
    pub side: i32,
    pub dia: f64,
    pub drill: f64,
}

#[derive(Clone, Debug, Default)]
pub struct FenceReport {
    pub placed: usize,
    /// Places left out, by why: other copper too near, the edge, a keep-out, another hole, no
    /// ground zone there, a ground via there already.
    pub near_copper: usize,
    pub edge: usize,
    pub keepout: usize,
    pub hole: usize,
    pub no_ground: usize,
    pub had_one: usize,
    /// Beside a ground pad, where the pad's paste would run into the via.
    pub by_pad: usize,
    /// In front of a pad of another net not routed yet, where its track would go out.
    pub way_out: usize,
}

/// Lay ground vias along each track of `nets`. Every via must keep its clearance to every other
/// net's copper and to the edge, keep out of areas without vias, keep the hole distance to other
/// holes, and stand in a ground zone on some layer, or it is left out.
pub fn fence(board: &mut Board, nets: &[usize], p: &FenceParams) -> FenceReport {
    let mut rep = FenceReport::default();
    let nl = board.layers.len();
    let pads = board.abs_pads();
    let keepouts = board.abs_keepouts();
    let rules = board.rules.clone();
    let line: Vec<_> = board.tracks.iter().filter(|t| nets.contains(&t.net)).cloned().collect();
    // Pads of other nets that no copper of theirs reaches yet: their way out is kept free.
    let unrouted: Vec<_> = pads
        .iter()
        .filter(|a| a.net != NO_NET && a.net != p.ground && a.kind != PadKind::NpThru && !nets.contains(&a.net))
        .filter(|a| !board.tracks.iter().any(|t| t.net == a.net && a.holds_end(t, t.width / 2.0 + 1e-6)))
        .filter(|a| !board.vias.iter().any(|v| v.net == a.net && a.shape.sdf(v.pos) <= v.dia / 2.0 + 1e-6))
        .filter(|a| !(0..nl).any(|l| a.layers & (1 << l) != 0 && board.zone_at(a.shape.c, l, &keepouts).is_some_and(|z| board.zones[z].net == a.net)))
        .cloned()
        .collect();
    let mut placed: Vec<Via> = Vec::new();
    for t in &line {
        let len = t.a.dist(t.b);
        if len < 1e-6 {
            continue;
        }
        let u = (t.b - t.a) * (1.0 / len);
        let n = Pt::new(-u.y, u.x);
        let gap = if p.gap > 0.0 { p.gap } else { board.pair_clearance(t.net, p.ground) };
        let off = t.width / 2.0 + gap + p.dia / 2.0;
        let steps = (len / p.pitch).floor() as usize;
        for k in 0..=steps {
            let along = t.a + u * ((k as f64 * p.pitch).min(len));
            for s in [-1.0, 1.0] {
                if p.side != 0 && (s as i32) != p.side {
                    continue;
                }
                let at = along + n * (off * s);
                let v = Via { pos: at, dia: p.dia, drill: p.drill, net: p.ground, span: None, locked: true };
                // Already one of the ground's, here or just placed.
                if board.vias.iter().chain(placed.iter()).any(|o| o.net == p.ground && o.pos.dist(at) < p.pitch * 0.6) {
                    rep.had_one += 1;
                    continue;
                }
                let r = p.dia / 2.0;
                // Its hole wants the board's hole clearance from other nets' copper too.
                let own = board.hole_room(&v);
                let near = pads.iter().any(|a| a.net != p.ground && a.shape.sdf(at) - r < board.pair_clearance(p.ground, a.net).max(own) - 1e-6)
                    || board.tracks.iter().any(|o| o.net != p.ground && dist_pt_seg(at, o.a, o.b) - o.width / 2.0 - r < board.pair_clearance(p.ground, o.net).max(own) - 1e-6)
                    || board.vias.iter().any(|o| o.net != p.ground && o.pos.dist(at) - o.dia / 2.0 - r < board.via_gap(p.ground, o).max(own) - 1e-6);
                if near {
                    rep.near_copper += 1;
                    continue;
                }
                // The same rule as the check's: a via outside a surface pad of its own net keeps
                // the gap that the pad's paste needs.
                if pads.iter().any(|a| a.net == p.ground && a.kind == PadKind::Smd && a.shape.sdf(at) > 0.0 && a.shape.sdf(at) - r < crate::drc::via_pad_gap(board, a.layers) - 1e-6) {
                    rep.by_pad += 1;
                    continue;
                }
                // A pad with nothing on it yet keeps a way out: the via may not close its last one.
                let close: Vec<(usize, usize, f64)> = unrouted
                    .iter()
                    .filter(|a| a.shape.sdf(at) - r < board.pair_clearance(p.ground, a.net) + 2.0 * board.class_of(a.net).track_width + board.class_of(a.net).clearance)
                    .map(|a| (a.part, a.pad, board.class_of(a.net).track_width))
                    .collect();
                if !close.is_empty() {
                    let n0 = board.vias.len();
                    board.vias.extend(placed.iter().cloned());
                    let open = |b: &Board, &(part, pad, w): &(usize, usize, f64)| crate::room::exits(b, part, pad, w, 0.5).iter().any(|e| e.blocked.is_none());
                    let before: Vec<bool> = close.iter().map(|c| open(board, c)).collect();
                    board.vias.push(v.clone());
                    let shut = close.iter().zip(&before).any(|(c, was)| *was && !open(board, c));
                    board.vias.truncate(n0);
                    if shut {
                        rep.way_out += 1;
                        continue;
                    }
                }
                let hole = board.vias.iter().chain(placed.iter()).any(|o| o.pos.dist(at) - (o.drill + p.drill) / 2.0 < rules.hole_to_hole - 1e-6)
                    || pads.iter().any(|a| a.drill > 0.0 && a.shape.c.dist(at) - (a.drill + p.drill) / 2.0 < rules.hole_to_hole - 1e-6);
                if hole {
                    rep.hole += 1;
                    continue;
                }
                if board.edges.iter().any(|e| dist_pt_seg(at, e.0, e.1) - r < rules.edge_clearance - 1e-6) {
                    rep.edge += 1;
                    continue;
                }
                if keepouts.iter().any(|k| k.no_vias && point_in_poly(at, &k.poly)) {
                    rep.keepout += 1;
                    continue;
                }
                let grounded = (0..nl).any(|l| board.zone_at(at, l, &keepouts).is_some_and(|z| board.zones[z].net == p.ground))
                    || pads.iter().any(|a| a.net == p.ground && a.kind == PadKind::Smd && a.shape.sdf(at) <= 0.0);
                if !grounded {
                    rep.no_ground += 1;
                    continue;
                }
                placed.push(v);
            }
        }
    }
    rep.placed = placed.len();
    board.vias.extend(placed);
    rep
}

/// What one line is.
#[derive(Clone, Debug, Default)]
pub struct LineReport {
    pub net: String,
    /// The pads on it: where it starts and ends, and what hangs on it.
    pub pads: Vec<String>,
    pub length: f64,
    /// Of that, through its vias: the height between the layers its tracks meet at each, by the
    /// board's build-up. The same length `tune` matches and `check` holds to the matches.
    pub via_length: f64,
    /// Copper of the net that is no part of `length`: stubs to pads of parts not fitted.
    pub stubs: f64,
    /// Length at each width on each layer, with the impedance that width gives there.
    pub runs: Vec<(String, f64, f64, Option<f64>)>,
    pub vias: usize,
    /// Length of line over its reference layer where that layer has no ground under it, or other
    /// copper cuts it, and where that is.
    pub broken: f64,
    pub breaks: Vec<(Pt, String)>,
    /// The longest stretch of line with no ground via within `reach` of it, mm.
    pub longest_bare: f64,
    pub ground_vias: usize,
}

/// The line of `net`. `ground` is the ground net; `reach` how near a ground via must be to count
/// as beside the line, mm.
pub fn report(board: &Board, net: usize, ground: usize, stack: Option<&Stackup>, reach: f64) -> LineReport {
    let nl = board.layers.len();
    let keepouts = board.abs_keepouts();
    let pads = board.abs_pads();
    let planes = board.plane_layer_mask();
    let mut r = LineReport { net: board.net_name(net).to_string(), ..Default::default() };
    let tracks: Vec<_> = board.tracks.iter().filter(|t| t.net == net).collect();
    let along: f64 = tracks.iter().map(|t| t.a.dist(t.b)).sum();
    r.length = crate::tune::length(board, net, stack);
    r.stubs = crate::tune::to_unfitted(board, net).iter().map(|d| d.1).sum();
    r.via_length = r.length - (along - r.stubs);
    r.pads = pads.iter().filter(|a| a.net == net).map(|a| format!("{}.{}", board.parts[a.part].refdes, board.parts[a.part].pads[a.pad].name)).collect();
    r.vias = board.vias.iter().filter(|v| v.net == net).count();
    // Widths per layer.
    let mut runs: Vec<(usize, i64, f64)> = Vec::new();
    for t in &tracks {
        let w = (t.width * 1e4).round() as i64;
        match runs.iter_mut().find(|x| x.0 == t.layer && x.1 == w) {
            Some(x) => x.2 += t.a.dist(t.b),
            None => runs.push((t.layer, w, t.a.dist(t.b))),
        }
    }
    runs.sort_by_key(|x| (x.0, x.1));
    r.runs = runs
        .iter()
        .map(|&(l, w, len)| {
            let w = w as f64 / 1e4;
            let z = stack.and_then(|st| calc::seat(st, l, planes)).map(|s| s.z0(w));
            (board.layers[l].clone(), w, len, z)
        })
        .collect();
    // The reference layer: the next copper layer towards the inside (the front's is the one below
    // it, the back's the one above, an inner layer's both).
    let refs_of = |l: usize| -> Vec<usize> {
        let mut v = Vec::new();
        if l > 0 {
            v.push(l - 1);
        }
        if l + 1 < nl {
            v.push(l + 1);
        }
        v
    };
    let ground_at = |p: Pt, l: usize| board.zone_at(p, l, &keepouts).is_some_and(|z| board.zones[z].net == ground);
    let cut_at = |p: Pt, l: usize, half: f64| -> Option<String> {
        if let Some(t) = board.tracks.iter().find(|t| t.layer == l && t.net != ground && t.net != NO_NET && dist_pt_seg(p, t.a, t.b) < half + t.width / 2.0) {
            return Some(format!("track {} on {}", board.net_name(t.net), board.layers[l]));
        }
        if let Some(v) = board.vias.iter().find(|v| v.net != ground && v.net != net && v.layer_mask(nl) & (1 << l) != 0 && v.pos.dist(p) < half + v.dia / 2.0) {
            return Some(format!("via {} through {}", board.net_name(v.net), board.layers[l]));
        }
        pads.iter().find(|a| a.net != ground && a.net != net && a.layers & (1 << l) != 0 && a.shape.sdf(p) < half).map(|a| {
            let part = &board.parts[a.part];
            format!("pad {}.{} on {}", part.refdes, part.pads[a.pad].name, board.layers[l])
        })
    };
    const STEP: f64 = 0.2;
    let gvias: Vec<&Via> = board.vias.iter().filter(|v| v.net == ground).collect();
    let mut bare = 0.0f64;
    let mut near_ids = std::collections::HashSet::new();
    for t in &tracks {
        let len = t.a.dist(t.b);
        let n = (len / STEP).ceil().max(1.0) as usize;
        // The reference: of the layers next to it, the one with ground under the track's middle.
        let mid = t.a + (t.b - t.a) * 0.5;
        let refl = refs_of(t.layer).into_iter().find(|&l| ground_at(mid, l)).or_else(|| refs_of(t.layer).into_iter().next());
        for k in 0..n {
            let p = t.a + (t.b - t.a) * ((k as f64 + 0.5) / n as f64);
            let piece = len / n as f64;
            if let Some(l) = refl {
                let why = if !ground_at(p, l) { Some(format!("no ground on {}", board.layers[l])) } else { cut_at(p, l, t.width / 2.0) };
                if let Some(w) = why {
                    r.broken += piece;
                    if r.breaks.last().is_none_or(|(q, ww)| q.dist(p) > 1.0 || *ww != w) {
                        r.breaks.push((p, w));
                    }
                }
            }
            let near: Vec<usize> = gvias.iter().enumerate().filter(|(_, v)| v.pos.dist(p) <= t.width / 2.0 + reach).map(|(i, _)| i).collect();
            if near.is_empty() {
                bare += piece;
                r.longest_bare = r.longest_bare.max(bare);
            } else {
                bare = 0.0;
                near_ids.extend(near);
            }
        }
    }
    r.ground_vias = near_ids.len();
    r
}

impl LineReport {
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        let runs: Vec<String> = self
            .runs
            .iter()
            .map(|(l, w, len, z)| format!("{} {:.1} mm at {w} mm{}", l.trim_end_matches(".Cu"), len, z.map(|z| format!(" ≈ {z:.0} Ω")).unwrap_or_default()))
            .collect();
        let through = if self.via_length > 0.005 { format!(" ({:.2} of it through the vias)", self.via_length) } else { String::new() };
        let through = if self.stubs > 0.005 { format!("{through} and {:.2} mm more in stubs to parts not fitted", self.stubs) } else { through };
        out.push(format!("{}: {:.2} mm{through}, {} via(s); {}", self.net, self.length, self.vias, if runs.is_empty() { "no copper yet".to_string() } else { runs.join(", ") }));
        out.push(format!("  pads {}", self.pads.join(" ")));
        if self.broken > 0.0 {
            let where_: Vec<String> = self.breaks.iter().take(6).map(|(p, w)| format!("{w} at ({:.2}, {:.2})", p.x, p.y)).collect();
            out.push(format!("  reference broken under {:.1} mm: {}", self.broken, where_.join("; ")));
        } else {
            out.push("  reference whole under all of it".into());
        }
        out.push(format!("  ground vias beside it {}, longest stretch without one {:.1} mm", self.ground_vias, self.longest_bare));
        out
    }

    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("net", self.net.as_str().into()),
            ("pads", Json::Arr(self.pads.iter().map(|p| p.as_str().into()).collect())),
            ("length", ((self.length * 100.0).round() / 100.0).into()),
            ("via_length", ((self.via_length * 100.0).round() / 100.0).into()),
            ("stubs", ((self.stubs * 100.0).round() / 100.0).into()),
            ("vias", self.vias.into()),
            (
                "runs",
                Json::Arr(
                    self.runs
                        .iter()
                        .map(|(l, w, len, z)| Json::obj(vec![("layer", l.as_str().into()), ("width", (*w).into()), ("mm", ((len * 100.0).round() / 100.0).into()), ("z0", z.map(|z| ((z * 10.0).round() / 10.0).into()).unwrap_or(Json::Null))]))
                        .collect(),
                ),
            ),
            ("broken_mm", ((self.broken * 100.0).round() / 100.0).into()),
            ("breaks", Json::Arr(self.breaks.iter().map(|(p, w)| Json::obj(vec![("at", Json::Arr(vec![p.x.into(), p.y.into()])), ("what", w.as_str().into())])).collect())),
            ("ground_vias", self.ground_vias.into()),
            ("longest_bare_mm", ((self.longest_bare * 100.0).round() / 100.0).into()),
        ])
    }
}
