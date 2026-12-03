// SPDX-License-Identifier: Apache-2.0
//! Room for a part: the places near a point where it fits by the board's rules, nearest first.
//!
//! A question, not a change: nothing on the board moves. A place fits when the part's courtyard
//! stays clear of the other courtyards on its side and inside the outline, its pads keep their
//! clearance to every other net's copper and to the edge, and no keep-out forbids parts there.
//! The same measures as `check` are used, so a place that fits passes it.

use crate::board::{Board, Part, PadKind, NO_NET};
use crate::geom::{Aabb, Pt, RBox};
use crate::json::Json;

#[derive(Clone, Debug)]
pub struct Params {
    pub near: Pt,
    /// How many places to find.
    pub count: usize,
    /// How far from `near` to look, mm.
    pub within: f64,
    /// Step of the search, mm.
    pub step: f64,
    /// Turns to try, degrees; the first is preferred at equal distance.
    pub rots: Vec<f64>,
    /// Two places count as one when they are closer than this, mm.
    pub apart: f64,
}

#[derive(Clone, Debug)]
pub struct Spot {
    /// Where the footprint's origin goes (what `move --to` takes) and where its middle stands.
    pub pos: Pt,
    pub mid: Pt,
    pub rot: f64,
    pub dist: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Found {
    pub spots: Vec<Spot>,
    /// Places tried, and why the others did not fit.
    pub tried: usize,
    pub courtyard: usize,
    pub copper: usize,
    pub edge: usize,
    pub keepout: usize,
    /// Why the nearest place tried did not fit, when it did not.
    pub first_refusal: Option<String>,
    /// The courtyard size of the part, mm.
    pub size: (f64, f64),
}

/// Inside the outline: a ray to the right crosses its edges an odd number of times.
fn inside(p: Pt, edges: &[(Pt, Pt)]) -> bool {
    let mut n = 0;
    for &(a, b) in edges {
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
            n += 1;
        }
    }
    n % 2 == 1
}

/// The places for `part` near `p.near`. `skip` is the part's own index on the board, when it is
/// one of the board's: its own courtyard and pads are no obstacle.
pub fn find(board: &Board, part: &Part, skip: Option<usize>, p: &Params) -> Found {
    let mut f = Found { size: (part.body.w(), part.body.h()), ..Default::default() };
    let rules = &board.rules;
    let reach = part.body.w().hypot(part.body.h()) / 2.0 + rules.clearance.max(rules.edge_clearance) + 1.0;
    let area = Aabb { lo: p.near - Pt::new(p.within + reach, p.within + reach), hi: p.near + Pt::new(p.within + reach, p.within + reach) };
    let near = |b: &Aabb| b.hi.x >= area.lo.x && b.lo.x <= area.hi.x && b.hi.y >= area.lo.y && b.lo.y <= area.hi.y;

    // Only what stands near the search area is looked at.
    let others: Vec<&Part> = board.parts.iter().enumerate().filter(|(i, q)| Some(*i) != skip && near(&q.abs_body())).map(|(_, q)| q).collect();
    let bodies: Vec<(Aabb, bool, bool)> = others.iter().map(|q| (q.abs_body(), q.back, q.is_through())).collect();
    let body_refs: Vec<&str> = others.iter().map(|q| q.refdes.as_str()).collect();
    let pads: Vec<_> = board.abs_pads().into_iter().filter(|a| Some(a.part) != skip && near(&a.shape.aabb())).collect();
    let tracks: Vec<_> = board.tracks.iter().filter(|t| near(&Aabb { lo: Pt::new(t.a.x.min(t.b.x), t.a.y.min(t.b.y)), hi: Pt::new(t.a.x.max(t.b.x), t.a.y.max(t.b.y)) }.grow(t.width))).collect();
    let vias: Vec<_> = board.vias.iter().filter(|v| near(&Aabb { lo: v.pos, hi: v.pos }.grow(v.dia))).collect();
    let keepouts: Vec<_> = board.abs_keepouts().into_iter().filter(|k| k.no_parts).collect();
    let all = board.all_layers();

    // Every grid point within reach, nearest first.
    let n = (p.within / p.step).ceil() as i64;
    let mut grid: Vec<(f64, Pt)> = Vec::new();
    for iy in -n..=n {
        for ix in -n..=n {
            let q = Pt::new(p.near.x + ix as f64 * p.step, p.near.y + iy as f64 * p.step);
            let d = q.dist(p.near);
            if d <= p.within + 1e-9 {
                grid.push((d, q));
            }
        }
    }
    grid.sort_by(|a, b| a.0.total_cmp(&b.0));

    let names = |net: usize| if net == NO_NET { "no net".to_string() } else { board.net_name(net).to_string() };
    let pad_name = |i: usize| -> String {
        let o = &pads[i];
        format!("pad {}.{}", board.parts[o.part].refdes, board.parts[o.part].pads[o.pad].name)
    };
    // Why the part does not fit as `cand` stands: what kind, and what is in the way.
    let refuse = |cand: &Part| -> Option<(&'static str, String)> {
        let body = cand.abs_body();
        if let Some(i) = bodies.iter().position(|(b, back, thru)| (*back == cand.back || *thru || cand.is_through()) && body.grow(-0.005).overlap(&b.grow(-0.005)) > 0.0) {
            return Some(("courtyard", format!("the courtyard of {}", body_refs[i])));
        }
        let corners = [body.lo, body.hi, Pt::new(body.lo.x, body.hi.y), Pt::new(body.hi.x, body.lo.y)];
        let boxed = RBox { c: body.center(), hx: body.w() / 2.0, hy: body.h() / 2.0, r: 0.0, rot: 0.0 };
        if !board.edges.is_empty() && (!corners.iter().all(|c| inside(*c, &board.edges)) || board.edges.iter().any(|e| boxed.dist_seg(e.0, e.1) < 0.0)) {
            return Some(("edge", "the courtyard reaches over the board edge".into()));
        }
        if keepouts.iter().any(|k| corners.iter().any(|c| crate::geom::point_in_poly(*c, &k.poly)) || k.poly.iter().any(|v| boxed.sdf(*v) < 0.0)) {
            return Some(("keepout", "a keep-out area where no part may stand".into()));
        }
        for pad in &cand.pads {
            let shape = RBox { c: cand.to_abs(pad.pos), hx: pad.hx, hy: pad.hy, r: pad.r, rot: cand.rot + pad.rot };
            let layers = if pad.kind == PadKind::Smd { pad.layers } else { all };
            let other = |net: usize| pad.net == NO_NET || net == NO_NET || net != pad.net;
            let need = |net: usize| if pad.kind == PadKind::NpThru { rules.hole_clearance } else { board.pair_clearance(pad.net, net) };
            let me = format!("pad {} ({})", pad.name, names(pad.net));
            let edge = board.edges.iter().map(|e| shape.dist_seg(e.0, e.1)).fold(f64::INFINITY, f64::min);
            if edge < rules.edge_clearance - 1e-6 {
                return Some(("edge", format!("{me} {:.3} mm from the edge, needs {}", edge.max(0.0), rules.edge_clearance)));
            }
            for (i, o) in pads.iter().enumerate() {
                let gap = shape.sdf(o.shape.c) - o.shape.hx.min(o.shape.hy);
                if o.layers & layers != 0 && other(o.net) && gap < need(o.net) - 1e-6 {
                    return Some(("copper", format!("{me} – {} ({}): {:.3} mm, needs {}", pad_name(i), names(o.net), gap.max(0.0), need(o.net))));
                }
            }
            for t in &tracks {
                let gap = shape.dist_seg(t.a, t.b) - t.width / 2.0;
                if (1 << t.layer) & layers != 0 && other(t.net) && gap < need(t.net) - 1e-6 {
                    return Some(("copper", format!("{me} – track {} on {}: {:.3} mm, needs {}", names(t.net), board.layers[t.layer], gap.max(0.0), need(t.net))));
                }
            }
            for v in &vias {
                let gap = shape.sdf(v.pos) - v.dia / 2.0;
                if v.layer_mask(board.layers.len()) & layers != 0 && other(v.net) && gap < need(v.net) - 1e-6 {
                    return Some(("copper", format!("{me} – via {} at ({:.2}, {:.2}): {:.3} mm, needs {}", names(v.net), v.pos.x, v.pos.y, gap.max(0.0), need(v.net))));
                }
            }
        }
        None
    };

    let mut cand = part.clone();
    'spots: for (d, q) in grid {
        if f.spots.iter().any(|s| s.pos.dist(q) < p.apart) {
            continue;
        }
        for &rot in &p.rots {
            f.tried += 1;
            // The part is placed so that its middle stands on the point.
            cand.rot = rot;
            cand.pos = Pt::default();
            let mid = cand.abs_body().center();
            cand.pos = q - mid;
            match refuse(&cand) {
                Some((kind, why)) => {
                    match kind {
                        "courtyard" => f.courtyard += 1,
                        "edge" => f.edge += 1,
                        "keepout" => f.keepout += 1,
                        _ => f.copper += 1,
                    }
                    if f.first_refusal.is_none() {
                        f.first_refusal = Some(format!("at ({:.2}, {:.2}) turned {rot}: {why}", q.x, q.y));
                    }
                }
                None => {
                    f.spots.push(Spot { pos: cand.pos, mid: q, rot, dist: d });
                    if f.spots.len() >= p.count {
                        break 'spots;
                    }
                    continue 'spots;
                }
            }
        }
    }
    f
}

impl Found {
    pub fn to_json(&self, refdes: &str) -> Json {
        Json::obj(vec![
            ("part", refdes.into()),
            ("courtyard", Json::Arr(vec![self.size.0.into(), self.size.1.into()])),
            (
                "spots",
                Json::Arr(
                    self.spots
                        .iter()
                        .map(|s| {
                            let r = |v: f64| (v * 1e4).round() / 1e4;
                            Json::obj(vec![
                                ("at", Json::Arr(vec![r(s.pos.x).into(), r(s.pos.y).into()])),
                                ("middle", Json::Arr(vec![r(s.mid.x).into(), r(s.mid.y).into()])),
                                ("rot", s.rot.into()),
                                ("dist", ((s.dist * 1e3).round() / 1e3).into()),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("tried", self.tried.into()),
            ("nearest_refused", self.first_refusal.clone().map(Json::from).unwrap_or(Json::Null)),
            ("refused", Json::obj(vec![("courtyard", self.courtyard.into()), ("copper", self.copper.into()), ("edge", self.edge.into()), ("keepout", self.keepout.into())])),
        ])
    }
}
