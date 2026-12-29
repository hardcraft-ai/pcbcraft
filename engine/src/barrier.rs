// SPDX-License-Identifier: Apache-2.0
//! The bare strip under a part that isolates two circuits from each other: a digital isolator, an
//! isolated CAN transceiver, an isolated supply. Its two rows of pads stand on two grounds, and
//! the maker asks for a board without copper between the rows, for a track there shortens the
//! creepage the part was bought for. KiCad knows nothing of it, so no check complains.
//!
//! The strip is taken as an area that keeps tracks and vias out, on every copper layer. Zones are
//! the designer's: they are left as drawn, and only told of. Copper that already runs there is no
//! fault either, but it is told ([`crossings`]).

use crate::board::{Board, Keepout, Part, NO_NET};
use crate::geom::{point_in_poly, Aabb, Pt};
use crate::names;

/// A symbol field that decides over what the nets show: `yes` for a part that isolates without a
/// ground on each side (an optocoupler, a relay, a transformer), `no` for one that is to be
/// routed under all the same.
pub const FIELD: &str = "PCBCraft Barrier";

/// The least bare width between the two sides that is worth keeping, mm. A narrow SO-8 has 3.
const LEAST: f64 = 2.5;

/// The widest strip between two groups of pads, in the part's own frame, with the pads of the
/// lower side. The strip is as long as the part.
fn strip(part: &Part) -> Option<(Aabb, Vec<bool>)> {
    let boxes: Vec<Aabb> = part
        .pads
        .iter()
        .map(|d| {
            let (s, c) = d.rot.to_radians().sin_cos();
            let r = Pt::new(d.hx * c.abs() + d.hy * s.abs(), d.hx * s.abs() + d.hy * c.abs());
            Aabb { lo: d.pos - r, hi: d.pos + r }
        })
        .collect();
    let mut whole = part.core;
    for b in &boxes {
        whole.add(b.lo);
        whole.add(b.hi);
    }
    let mut best: Option<(f64, Aabb, Vec<bool>)> = None;
    for upright in [true, false] {
        let span = |b: &Aabb| if upright { (b.lo.x, b.hi.x) } else { (b.lo.y, b.hi.y) };
        let mut order: Vec<(f64, f64)> = boxes.iter().map(span).collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut end = f64::INFINITY;
        for (lo, hi) in order {
            if lo - end >= LEAST && best.as_ref().is_none_or(|b| lo - end > b.0 + 1e-6) {
                let area = if upright { Aabb { lo: Pt::new(end, whole.lo.y), hi: Pt::new(lo, whole.hi.y) } } else { Aabb { lo: Pt::new(whole.lo.x, end), hi: Pt::new(whole.hi.x, lo) } };
                best = Some((lo - end, area, boxes.iter().map(|b| span(b).1 <= end + 1e-9).collect()));
            }
            end = if end.is_finite() { end.max(hi) } else { hi };
        }
    }
    best.map(|(_, area, low)| (area, low))
}

/// Whether two grounds are one circuit after all: a net tie, a link of no ohms, a coil or a
/// jumper joins them, or a chip stands on both with no strip between (an analog and a digital
/// ground). A capacitor or a high resistor across a barrier does not join them.
fn joined(board: &Board, a: usize, b: usize) -> bool {
    board.parts.iter().any(|p| {
        let on = |n: usize| p.pads.iter().any(|d| d.net == n);
        if !on(a) || !on(b) {
            return false;
        }
        let value: String = p.value.to_ascii_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
        let nothing = ["0", "0r", "0r0", "0.0", "0ohm", "0ohms", "0ω", "0Ω"].contains(&value.as_str());
        match names::prefix(&p.refdes).as_str() {
            "R" | "RN" => nothing,
            "L" | "FB" | "JP" | "SJ" | "NT" => p.pads.len() <= 3,
            // A switch in the ground lead: the one is the other, switched.
            "Q" | "T" | "M" if p.pads.len() <= 8 => true,
            _ if p.footprint.contains("NetTie") => true,
            _ => names::chip(p) && strip(p).is_none(),
        }
    })
}

/// Whether a net named as a ground is the ground of a circuit of its own: a zone is poured for it,
/// or three parts and more stand on it (`GND_EN` is a signal), and its name does not say that it
/// is the quiet, the digital or the power side of one ground, which meet somewhere.
fn own_ground(board: &Board, net: usize) -> bool {
    let name = names::short(board.net_name(net));
    if !names::ground(&name) || ["AGND", "GNDA", "VSSA", "DGND", "GNDD", "PGND"].contains(&name.as_str()) {
        return false;
    }
    board.zones.iter().any(|z| z.net == net) || board.parts.iter().filter(|p| p.pads.iter().any(|d| d.net == net)).count() >= 3
}

/// The strip under `part` that is to stay bare, in the part's own frame.
fn under(board: &Board, part: &Part) -> Option<Aabb> {
    let said = part.field(FIELD).map(|v| v.trim().to_ascii_lowercase());
    match said.as_deref() {
        Some("no" | "none" | "0" | "false") => return None,
        Some("yes" | "1" | "true") => return strip(part).map(|s| s.0),
        _ => {}
    }
    if !names::chip(part) {
        return None;
    }
    // The cheap question first: this is asked for every piece of track the tidying steps try.
    let mut two: Vec<usize> = part.pads.iter().map(|d| d.net).filter(|&n| n != NO_NET).collect();
    two.sort_unstable();
    two.dedup();
    if two.iter().filter(|&&n| names::ground(board.net_name(n))).count() < 2 {
        return None;
    }
    let nets = |low: &[bool], side: bool| -> Vec<usize> {
        let mut v: Vec<usize> = part.pads.iter().zip(low).filter(|(d, l)| **l == side && d.net != NO_NET).map(|(d, _)| d.net).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let (area, low) = strip(part)?;
    let (a, b) = (nets(&low, true), nets(&low, false));
    // A net on both sides crosses the strip: the part isolates nothing.
    if a.iter().any(|n| b.contains(n)) {
        return None;
    }
    let grounds = |v: &[usize]| -> Vec<usize> { v.iter().copied().filter(|&n| own_ground(board, n)).collect() };
    let (ga, gb) = (grounds(&a), grounds(&b));
    if ga.is_empty() || gb.is_empty() || ga.iter().any(|&x| gb.iter().any(|&y| joined(board, x, y))) {
        return None;
    }
    Some(area)
}

/// The strips to keep bare on the board, each with its part, in board coordinates.
pub fn strips(board: &Board) -> Vec<(usize, Keepout)> {
    strips_of(board, |_| true)
}

/// Those that may reach into a box.
pub fn strips_near(board: &Board, near: &Aabb) -> Vec<(usize, Keepout)> {
    strips_of(board, |p| p.abs_box(p.core).grow(p.pads.iter().map(|d| d.hx.max(d.hy)).fold(0.0, f64::max)).gap(near) <= 0.0 || p.abs_body().gap(near) <= 0.0)
}

fn strips_of(board: &Board, ask: impl Fn(&Part) -> bool) -> Vec<(usize, Keepout)> {
    let mut out = Vec::new();
    for (i, part) in board.parts.iter().enumerate().filter(|(_, p)| ask(p)) {
        if let Some(s) = under(board, part) {
            let poly = [s.lo, Pt::new(s.hi.x, s.lo.y), s.hi, Pt::new(s.lo.x, s.hi.y)].iter().map(|p| part.to_abs(*p)).collect();
            out.push((i, Keepout { poly, layers: board.all_layers(), no_tracks: true, no_vias: true, no_pour: false, no_parts: false }));
        }
    }
    out
}

/// Copper that runs in a strip: the part, the net, a place in the strip, and the kind.
pub struct Crossing {
    pub part: usize,
    pub net: usize,
    pub at: Pt,
    pub what: &'static str,
}

/// The tracks and vias that reach into a strip, one per part, net and kind.
pub fn crossings(board: &Board) -> Vec<Crossing> {
    let mut out: Vec<Crossing> = Vec::new();
    for (part, k) in strips(board) {
        let n = k.poly.len();
        // What is told must be more than a track's round end out of a pad's inner edge.
        let into = |a: Pt, c: Pt, half: f64| {
            let len = a.dist(c);
            let steps = (len / 0.05).ceil().max(1.0) as usize;
            (0..=steps).map(|i| a + (c - a) * (i as f64 / steps as f64)).find(|p| {
                let off = (0..n).map(|e| crate::geom::dist_pt_seg(*p, k.poly[e], k.poly[(e + 1) % n])).fold(f64::INFINITY, f64::min);
                if point_in_poly(*p, &k.poly) { off > 1e-3 } else { off < half - 1e-3 }
            })
        };
        let mut tell = |net: usize, at: Option<Pt>, what: &'static str| {
            if let Some(at) = at {
                if !out.iter().any(|c| c.part == part && c.net == net && c.what == what) {
                    out.push(Crossing { part, net, at, what });
                }
            }
        };
        for t in &board.tracks {
            tell(t.net, into(t.a, t.b, t.width / 2.0), "track");
        }
        for v in &board.vias {
            tell(v.net, into(v.pos, v.pos, v.dia / 2.0), "via");
        }
    }
    out
}

/// The same in words, for the check.
pub fn review(board: &Board) -> Vec<String> {
    crossings(board)
        .iter()
        .map(|c| format!("{} of {} at {:.2}, {:.2} runs under {}, between its isolated sides: the strip there is to stay bare", c.what, board.net_name(c.net), c.at.x, c.at.y, board.parts[c.part].refdes))
        .collect()
}
