// SPDX-License-Identifier: Apache-2.0
//! Room for a part: the places near a point where it fits by the board's rules, nearest first.
//!
//! A question, not a change: nothing on the board moves. A place fits when the part's courtyard
//! stays clear of the other courtyards on its side and inside the outline, its pads keep their
//! clearance to every other net's copper and to the edge, and no keep-out forbids parts there.
//! The same measures as `check` are used, so a place that fits passes it.

use crate::board::{Board, Part, PadKind, NO_NET};
use crate::drc::{via_pad_gap, COURTYARD_TOL};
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
    /// A pad of the part, by its number among the part's pads: the places are where that pad
    /// stands near `near`, ranked by its distance, not the part's middle.
    pub pad: Option<usize>,
    /// Parts to keep this far from, courtyard to courtyard, mm: by index on the board.
    pub clear: Vec<(usize, f64)>,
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
    let body_refs: Vec<&str> = others.iter().map(|q| q.refdes.as_str()).collect();
    let clear: Vec<(Aabb, &str, f64)> = p.clear.iter().map(|&(i, d)| (board.parts[i].abs_body(), board.parts[i].refdes.as_str(), d)).collect();
    let pads: Vec<_> = board.abs_pads().into_iter().filter(|a| Some(a.part) != skip && near(&a.shape.aabb())).collect();
    let tracks: Vec<_> = board.tracks.iter().filter(|t| near(&t.bbox().grow(t.width))).collect();
    let vias: Vec<_> = board.vias.iter().filter(|v| near(&Aabb { lo: v.pos, hi: v.pos }.grow(v.dia))).collect();
    let keepouts: Vec<_> = board.abs_keepouts().into_iter().filter(|k| k.no_parts).collect();
    let all = board.all_layers();
    // The ways out of chips' pads (a radio line's one way out; every edge pad of a fine-pitch
    // chip): the lane in front of each is kept free of parts that are not on that pad's net.
    let exits = rf_exits(board, skip, &area);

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
        if let Some(i) = others.iter().position(|q| cand.clashes(q, COURTYARD_TOL, board.rules.shared_yards) > 0.0) {
            return Some(("courtyard", format!("the courtyard of {}", body_refs[i])));
        }
        if let Some((_, net, what)) = exits.iter().find(|(lane, net, _)| body.overlap(lane) > 1e-6 && !cand.pads.iter().any(|d| d.net == *net)) {
            return Some(("courtyard", format!("the way out of {what} ({}), kept free for its line", names(*net))));
        }
        if let Some((_, r, d)) = clear.iter().find(|(b, _, d)| body.gap(b) < *d - 1e-6) {
            return Some(("courtyard", format!("within {d} mm of {r}, as --clear asks")));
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
            let need = |net: usize| crate::board::pad_keep(pad.kind, pad.drill, pad.ring, rules.hole_clearance, board.pair_clearance(pad.net, net));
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
                // A via of the pad's own net beside a surface pad: the paste would run into it,
                // as the check counts it.
                let paste = via_pad_gap(board, layers);
                if pad.kind == PadKind::Smd && v.layer_mask(board.layers.len()) & layers != 0 && !other(v.net) && shape.sdf(v.pos) > 0.0 && gap < paste - 1e-6 {
                    return Some(("copper", format!("{me} – via {} at ({:.2}, {:.2}): {:.3} mm, the pad's paste needs {paste}", names(v.net), v.pos.x, v.pos.y, gap.max(0.0))));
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
            // The part is placed so that its middle stands on the point, or the pad asked for.
            cand.rot = rot;
            cand.pos = Pt::default();
            let at = match p.pad {
                Some(k) => cand.to_abs(cand.pads[k].pos),
                None => cand.abs_body().center(),
            };
            cand.pos = q - at;
            let mid = cand.abs_body().center();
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
                    f.spots.push(Spot { pos: cand.pos, mid, rot, dist: d });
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

/// One way out of a pad: a direction on one layer, and what stands in it.
#[derive(Clone, Debug)]
pub struct Exit {
    pub layer: usize,
    /// Degrees, 0 to the right (+x), 90 down (+y), as on the board.
    pub dir: f64,
    /// What a track leaving this way runs into first, with how far apart they would be and how
    /// far apart they must be. None: the way is open.
    pub blocked: Option<(String, f64, f64)>,
    /// How far beyond the pad's edge a track gets this way (up to 5 mm), and what stops it there.
    pub free: f64,
    pub stop: Option<String>,
}

/// The ways out of a pad: for each of eight directions on each of the pad's copper layers,
/// whether a track of `width` leaving the pad that way gets `reach` mm clear of it while keeping
/// its clearance to every other net's copper, and if not, what is in the way.
pub fn exits(board: &Board, part: usize, pad: usize, width: f64, reach: f64) -> Vec<Exit> {
    let pads = board.abs_pads();
    let Some(me) = pads.iter().find(|a| a.part == part && a.pad == pad) else { return Vec::new() };
    let net = me.net;
    let nl = board.layers.len();
    let other = |n: usize| net == NO_NET || n == NO_NET || n != net;
    let names = |n: usize| if n == NO_NET { "no net".to_string() } else { board.net_name(n).to_string() };
    let mut out = Vec::new();
    // The farthest a way out is looked along, half its width included. What stands farther from
    // the pad's middle than that and the room it needs is in no way's way: left out before the
    // steps, which on a large board went through all its copper hundreds of times for one pad.
    let far = me.shape.hx.hypot(me.shape.hy) + 0.01 + reach.max(5.1) + width / 2.0;
    let c0 = me.shape.c;
    for l in (0..nl).filter(|l| me.layers & (1 << l) != 0) {
        let near_pads: Vec<(&crate::board::AbsPad, f64)> = pads
            .iter()
            .filter(|o| !(o.part == part && o.pad == pad) && o.layers & (1 << l) != 0 && other(o.net))
            .map(|o| (o, o.keep(board.rules.hole_clearance, board.pair_clearance(net, o.net))))
            .filter(|(o, need)| o.shape.c.dist(c0) <= far + need + o.shape.hx.hypot(o.shape.hy))
            .collect();
        let near_tracks: Vec<(&crate::board::Track, f64)> = board
            .tracks
            .iter()
            .filter(|t| t.layer == l && other(t.net))
            .map(|t| (t, board.pair_clearance(net, t.net)))
            .filter(|(t, need)| crate::geom::dist_pt_seg(c0, t.a, t.b) <= far + need + t.width / 2.0)
            .collect();
        let near_vias: Vec<(&crate::board::Via, f64)> = board
            .vias
            .iter()
            .filter(|v| v.layer_mask(nl) & (1 << l) != 0 && other(v.net))
            .map(|v| (v, board.pair_clearance(net, v.net)))
            .filter(|(v, need)| v.pos.dist(c0) <= far + need + v.dia / 2.0)
            .collect();
        for k in 0..8 {
            let dir = 45.0 * k as f64;
            let (s, c) = dir.to_radians().sin_cos();
            let d = Pt::new(c, s);
            // From the middle of the pad to `reach` beyond its edge in this direction.
            let mut edge = 0.0;
            while me.shape.sdf(me.shape.c + d * edge) < 0.0 && edge < 20.0 {
                edge += 0.01;
            }
            let first_block = |len: f64| -> Option<(String, f64, f64)> {
                let (a, e) = (me.shape.c, me.shape.c + d * (edge + len));
                let mut worst: Option<(String, f64, f64)> = None;
                let mut note = |what: &dyn Fn() -> String, gap: f64, need: f64| {
                    if gap < need - 1e-6 && worst.as_ref().is_none_or(|w| gap - need < w.1 - w.2) {
                        worst = Some((what(), gap.max(0.0), need));
                    }
                };
                for &(o, need) in &near_pads {
                    let gap = o.shape.dist_seg(a, e) - width / 2.0;
                    let p = &board.parts[o.part];
                    note(&|| format!("pad {}.{} ({})", p.refdes, p.pads[o.pad].name, names(o.net)), gap, need);
                }
                for &(t, need) in &near_tracks {
                    let gap = crate::geom::dist_seg_seg(a, e, t.a, t.b) - (width + t.width) / 2.0;
                    note(&|| format!("track {} at ({:.2}, {:.2})", names(t.net), t.a.x, t.a.y), gap, need);
                }
                for &(v, need) in &near_vias {
                    let gap = crate::geom::dist_pt_seg(v.pos, a, e) - (width + v.dia) / 2.0;
                    note(&|| format!("via {} at ({:.2}, {:.2})", names(v.net), v.pos.x, v.pos.y), gap, need);
                }
                if let Some(ed) = board.edges.iter().map(|ed| crate::geom::dist_seg_seg(a, e, ed.0, ed.1) - width / 2.0).reduce(f64::min) {
                    note(&|| "the board edge".into(), ed, board.rules.edge_clearance);
                }
                worst
            };
            let blocked = first_block(reach);
            // How far it goes: in steps of a tenth, to 5 mm.
            let (mut free, mut stop) = (0.0, None);
            let mut len = 0.1;
            while len <= 5.0 + 1e-9 {
                if let Some(w) = first_block(len) {
                    stop = Some(w.0);
                    break;
                }
                free = len;
                len += 0.1;
            }
            out.push(Exit { layer: l, dir, blocked, free, stop });
        }
    }
    out
}

/// The directions as a person names them.
pub fn compass(dir: f64) -> &'static str {
    ["E", "SE", "S", "SW", "W", "NW", "N", "NE"][((dir / 45.0).round() as usize) % 8]
}

/// The ways out in a line per layer: which are open, and for a pad with none, what walls it in.
pub fn exits_lines(board: &Board, ex: &[Exit]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut layers: Vec<usize> = ex.iter().map(|e| e.layer).collect();
    layers.dedup();
    for l in layers {
        let here: Vec<&Exit> = ex.iter().filter(|e| e.layer == l).collect();
        let open: Vec<String> = here
            .iter()
            .filter(|e| e.blocked.is_none())
            .map(|e| match &e.stop {
                Some(w) => format!("{} for {:.1} mm, then {w}", compass(e.dir), e.free),
                None => format!("{} 5 mm and more", compass(e.dir)),
            })
            .collect();
        if !open.is_empty() {
            lines.push(format!("{}: open {}", board.layers[l], open.join("; ")));
        } else {
            // Walled in: say what stands where, nearest first, each thing once.
            let mut seen: Vec<String> = Vec::new();
            let mut walls: Vec<(&Exit, &(String, f64, f64))> = here.iter().filter_map(|e| e.blocked.as_ref().map(|b| (*e, b))).collect();
            walls.sort_by(|a, b| a.1 .1.total_cmp(&b.1 .1));
            let mut parts = Vec::new();
            for (e, (what, gap, need)) in walls {
                if !seen.contains(what) {
                    seen.push(what.clone());
                    parts.push(format!("{} {what} {:.3}/{} mm", compass(e.dir), gap, need));
                }
            }
            lines.push(format!("{}: walled in by {}", board.layers[l], parts.join(", ")));
        }
    }
    lines
}

/// The lanes out of chips' pads, to be kept free of parts not on the pad's net:
/// - a pad on a net of a class kept to its layers or without vias (a radio line): 1 mm and the
///   class's clearance long, for the line's one way out;
/// - every netted pad round the edge of a chip of fine pitch (0.65 mm or less): room for a via of
///   its class right outside the pad, since between such pads nothing else gets out; for two rows
///   of vias where the pads are closer than a via and its clearance.
///
/// Each as wide as the class's track and its clearance each side, with the net and the pad's name.
fn rf_exits(board: &Board, skip: Option<usize>, area: &Aabb) -> Vec<(Aabb, usize, String)> {
    let restricted = |n: usize| {
        let c = board.class_of(n).name;
        board.class_layers.iter().any(|x| x.0 == c) || board.class_no_vias.contains(&c)
    };
    let mut out = Vec::new();
    for (i, q) in board.parts.iter().enumerate() {
        if Some(i) == skip || !crate::names::chip(q) || !area.grow(q.body.w().max(q.body.h())).contains(q.pos) {
            continue;
        }
        let smd: Vec<&crate::board::Pad> = q.pads.iter().filter(|d| d.kind == PadKind::Smd).collect();
        let pitch = smd.iter().enumerate().flat_map(|(a, x)| smd[a + 1..].iter().map(move |y| x.pos.dist(y.pos))).filter(|d| *d > 1e-6).fold(f64::INFINITY, f64::min);
        let fine = pitch <= 0.65 + 1e-6;
        let mid = q.abs_body().center();
        let (hw, hh) = (q.body.w() / 2.0, q.body.h() / 2.0);
        for d in q.pads.iter().filter(|d| d.net != NO_NET && d.kind == PadKind::Smd) {
            let rf = restricted(d.net);
            let at = q.to_abs(d.pos);
            let (dx, dy) = (at.x - mid.x, at.y - mid.y);
            // Round the edge: not the pad under the chip's middle, nor a ball inside a grid.
            let (bw, bh) = if (q.rot.rem_euclid(180.0) - 90.0).abs() < 1.0 { (hh, hw) } else { (hw, hh) };
            let edge = dx.abs() > 0.6 * bw || dy.abs() > 0.6 * bh;
            if !(rf || fine && edge) {
                continue;
            }
            let c = board.class_of(d.net);
            let shape = RBox { c: at, hx: d.hx, hy: d.hy, r: d.r, rot: q.rot + d.rot }.aabb();
            // Pins closer than a via and its clearance cannot have their vias side by side: every
            // other one stands a row further out, and the lane is kept free that far.
            let rows = if pitch + 1e-6 < c.via_dia + c.clearance { 2.0 } else { 1.0 };
            let len = if rf { 1.0 + c.clearance } else { rows * (c.via_dia + c.clearance) + if rows > 1.0 { 0.1 } else { 0.0 } };
            let half = c.track_width / 2.0 + c.clearance;
            // Out of the chip: across the edge the pad is nearest to.
            let lane = if bw - dx.abs() <= bh - dy.abs() {
                let (x0, x1) = if dx >= 0.0 { (shape.hi.x, shape.hi.x + len) } else { (shape.lo.x - len, shape.lo.x) };
                Aabb { lo: Pt::new(x0, at.y - half), hi: Pt::new(x1, at.y + half) }
            } else {
                let (y0, y1) = if dy >= 0.0 { (shape.hi.y, shape.hi.y + len) } else { (shape.lo.y - len, shape.lo.y) };
                Aabb { lo: Pt::new(at.x - half, y0), hi: Pt::new(at.x + half, y1) }
            };
            if lane.overlap(area) > 0.0 || area.contains(lane.center()) {
                out.push((lane, d.net, format!("pad {}.{}", q.refdes, d.name)));
            }
        }
    }
    out
}

/// The parts that stand in the way out of a chip's pad, or of the pads right beside it (0.65 mm
/// or nearer), without being on that pad's net: each with the pads whose way it stands in. Pads
/// this close get out only with every one's lane free.
pub fn in_the_way(board: &Board, part: usize, pad: usize) -> Vec<(String, Vec<String>)> {
    let q = &board.parts[part];
    let at = q.to_abs(q.pads[pad].pos);
    let beside: Vec<String> = q.pads.iter().filter(|d| q.to_abs(d.pos).dist(at) <= 0.65 + 1e-6).map(|d| format!("pad {}.{}", q.refdes, d.name)).collect();
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for (lane, net, what) in rf_exits(board, None, &Aabb { lo: at, hi: at }.grow(4.0)) {
        if !beside.contains(&what) {
            continue;
        }
        for o in board.parts.iter().enumerate().filter(|(i, o)| *i != part && o.back == q.back && !o.pads.iter().any(|d| d.net == net)).map(|x| x.1) {
            if o.abs_body().overlap(&lane) > 1e-6 {
                match out.iter_mut().find(|x| x.0 == o.refdes) {
                    Some(x) => x.1.push(what.clone()),
                    None => out.push((o.refdes.clone(), vec![what.clone()])),
                }
            }
        }
    }
    out
}

/// Room by some chips on a board placed already: the `free` parts are taken off, then put back
/// one at a time on the nearest place that fits, each that serves one of `chips` by the pin it serves (crystals first, then
/// the capacitors, the smallest limit first), the rest by where they stood. What fits nowhere
/// within reach goes back where it was, and is named. Returns per part: its index and whether it
/// found a place, with the distance from where it was aimed.
pub fn make_room(board: &mut Board, chips: &[usize], free: &[usize], reach: f64) -> Vec<(usize, Option<f64>)> {
    // Only what serves the chips named, or a crystal freed with them, is brought to its pin; a part
    // that serves a chip elsewhere is put back by where it stood.
    let all = crate::support::ties(board);
    let ties: Vec<crate::support::Tie> = all.iter().filter(|t| chips.contains(&t.to) || free.contains(&t.to) && all.iter().any(|u| u.part == t.to && chips.contains(&u.to))).cloned().collect();
    let was: Vec<(Pt, f64)> = free.iter().map(|&i| (board.parts[i].pos, board.parts[i].rot)).collect();
    let mids: Vec<Pt> = free.iter().map(|&i| board.parts[i].abs_body().center()).collect();
    let waiting = board.waiting();
    let kind = |i: usize| -> u8 {
        let q = &board.parts[i];
        let pre = crate::names::prefix(&q.refdes);
        match ties.iter().find(|t| t.part == i) {
            Some(_) if pre == "Y" || pre == "X" => 0,
            Some(_) => 1,
            None => 2,
        }
    };
    let kinds: Vec<u8> = free.iter().map(|&i| kind(i)).collect();
    // Off the board, out of one another's way, while the places are sought.
    let far = board.bbox().hi + Pt::new(1000.0, 1000.0);
    for (k, &i) in free.iter().enumerate() {
        board.parts[i].pos = far + Pt::new(20.0 * k as f64, 0.0);
    }
    // Crystals, then capacitors, then the rest; among the capacitors the one held nearest its pin
    // first (a radio bypass of 3 mm before a bulk one of 10), then the big ones, as they fit fewer places.
    let area = |k: usize| board.parts[free[k]].body.w() * board.parts[free[k]].body.h();
    let limit = |k: usize| ties.iter().find(|t| t.part == free[k]).map_or(f64::MAX, |t| t.limit);
    let mut order: Vec<usize> = (0..free.len()).collect();
    order.sort_by(|&a, &b| kinds[a].cmp(&kinds[b]).then(limit(a).total_cmp(&limit(b))).then(area(b).total_cmp(&area(a))));
    let mut placed: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for k in order {
        let i = free[k];
        // Aimed when its turn comes, so that a load capacitor goes by its crystal where the
        // crystal now stands: the pin it serves; else, for a part that stood beside the board,
        // the middle of the pads it joins on small nets; else where it stood.
        let tie = ties.iter().find(|t| t.part == i);
        let (aim, pad) = match tie {
            Some(t) => {
                let to = &board.parts[t.to];
                (to.to_abs(to.pads[t.to_pad].pos), Some(t.pad))
            }
            None if waiting[i] => {
                let nets: Vec<usize> = board.parts[i].pads.iter().map(|d| d.net).filter(|&n| n != NO_NET).collect();
                let mut pts = Vec::new();
                for &n in &nets {
                    let on: Vec<Pt> = board.parts.iter().enumerate().filter(|(j, _)| *j != i && (!free.contains(j) || placed.contains(j))).flat_map(|(_, q)| q.pads.iter().filter(move |d| d.net == n).map(move |d| q.to_abs(d.pos))).collect();
                    if !on.is_empty() && on.len() <= 6 {
                        pts.extend(on);
                    }
                }
                if pts.is_empty() {
                    (mids[k], None)
                } else {
                    let n = pts.len() as f64;
                    (Pt::new(pts.iter().map(|p| p.x).sum::<f64>() / n, pts.iter().map(|p| p.y).sum::<f64>() / n), None)
                }
            }
            None => (mids[k], None),
        };
        let rot0 = was[k].1;
        let mut rots = vec![rot0];
        for d in [90.0, 180.0, 270.0] {
            rots.push((rot0 + d) % 360.0);
        }
        // A part that serves a pin is sought first within the distance `check` asks of it, and
        // only then farther out (place_freed tells it).
        let part = board.parts[i].clone();
        let mut spot = None;
        let mut reaches = vec![reach];
        if let Some(t) = tie {
            if t.limit < reach {
                reaches.insert(0, t.limit);
            }
        }
        for within in reaches {
            let p = Params { near: aim, count: 1, within, step: 0.25, rots: rots.clone(), apart: 0.5, pad, clear: Vec::new() };
            if let Some(s) = find(board, &part, Some(i), &p).spots.into_iter().next() {
                spot = Some(s);
                break;
            }
        }
        match spot {
            Some(s) => {
                board.parts[i].pos = s.pos;
                board.parts[i].rot = s.rot;
                out.push((i, Some(s.dist)));
            }
            None => {
                board.parts[i].pos = was[k].0;
                board.parts[i].rot = was[k].1;
                out.push((i, None));
            }
        }
        placed.push(i);
    }
    out
}

/// What `place --make-room` is asked: room by these chips, on a board placed (and routed) already.
#[derive(Clone, Debug)]
pub struct MakeRoom {
    pub chips: Vec<usize>,
    /// Small parts this near the chips are free to move, mm.
    pub radius: f64,
    /// How far from where it is aimed a part may end, mm.
    pub reach: f64,
    /// The copper within the area goes too, every net's.
    pub clear_copper: bool,
    /// Parts on nets of a class kept to its layers or without vias are free as well.
    pub free_rf: bool,
    /// `--from-here`: no chips named; the room is made where parts stand in one another's way
    /// (courtyards, pads too near), and `chips` are all parts that are not small.
    pub from_here: bool,
    /// `--area X0,Y0,X1,Y1`: the small parts standing in this rectangle are freed (and those
    /// beside the board), whatever they serve; `chips` are all parts that are not small, so that
    /// each freed part goes back by the pin it serves.
    pub area: Option<Aabb>,
}

/// `--area X0,Y0,X1,Y1`: a rectangle of the board, corners in any order, mm.
pub fn parse_area(s: &str) -> Result<Aabb, String> {
    let v: Vec<f64> = s.split(',').map(|x| x.trim().parse::<f64>()).collect::<Result<_, _>>().map_err(|_| format!("--area {s}: four numbers, X0,Y0,X1,Y1"))?;
    if v.len() != 4 {
        return Err(format!("--area {s}: four numbers, X0,Y0,X1,Y1"));
    }
    let mut a = Aabb::empty();
    a.add(Pt::new(v[0], v[1]));
    a.add(Pt::new(v[2], v[3]));
    if a.w() < 1e-6 || a.h() < 1e-6 {
        return Err(format!("--area {s}: the rectangle has no width or no height"));
    }
    Ok(a)
}

/// The parts that stand in one another's way: courtyards that overlap on the same side (as the
/// check counts them) and parts with a pad too near another part's copper.
pub fn standing_in_the_way(b: &Board) -> Vec<usize> {
    let tol = crate::drc::COURTYARD_TOL;
    let mut out = Vec::new();
    for i in 0..b.parts.len() {
        for j in i + 1..b.parts.len() {
            let (p, q) = (&b.parts[i], &b.parts[j]);
            // Two locked parts stay as they are whatever is done here: not in each other's way.
            if p.locked && q.locked {
                continue;
            }
            if p.clashes(q, tol, b.rules.shared_yards) > 0.0 {
                out.extend([i, j]);
            }
        }
    }
    // Pads too near, and parts in an area where no part may stand.
    for v in crate::drc::check(b).violations.iter().filter(|v| v.kind == "clearance" || v.kind == "keepout" && v.what.starts_with("part ")) {
        out.extend((0..b.parts.len()).filter(|&i| b.parts[i].abs_body().grow(0.05).contains(v.at)));
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// `--from-here`: every part that is not small counts as a chip, so that what serves one is
/// brought to its pin.
pub fn all_chips(b: &Board) -> Vec<usize> {
    (0..b.parts.len()).filter(|&i| !crate::names::small(&b.parts[i])).collect()
}

/// The parts set free for one making of room, and the locks as they were before it.
pub struct Freed {
    pub parts: Vec<usize>,
    locks: Vec<bool>,
}

/// The chips of --make-room IC4,IC7.
pub fn chips_named(b: &Board, list: &str) -> Result<Vec<usize>, String> {
    let mut chips = Vec::new();
    for r in list.split(',').map(str::trim).filter(|r| !r.is_empty()) {
        chips.push(b.parts.iter().position(|q| q.refdes == r).ok_or_else(|| format!("--make-room {r}: no such part"))?);
    }
    Ok(chips)
}

/// Set free the small parts within the radius of the chips, those that serve the chips wherever
/// they stand, and those waiting beside the board; every other part is locked for the run. The
/// copper at the freed parts' pads is taken up, and with `clear_copper` all that is in the area.
/// A part on a net of a restricted class stays (unless `free_rf`), and so does a locked one: both
/// are told.
pub fn free_parts(b: &mut Board, m: &MakeRoom, say: &dyn Fn(String)) -> Result<Freed, String> {
    let (chips, radius) = (&m.chips, m.radius);
    let list = if let Some(a) = m.area {
        format!("the area ({:.1}, {:.1})-({:.1}, {:.1})", a.lo.x, a.lo.y, a.hi.x, a.hi.y)
    } else if m.from_here {
        "the parts in one another's way".to_string()
    } else { chips.iter().map(|&c| b.parts[c].refdes.as_str()).collect::<Vec<_>>().join(",") };
    let locks: Vec<bool> = b.parts.iter().map(|q| q.locked).collect();
    let waiting = b.waiting();
    // What serves those chips is freed wherever it stands, and what serves a freed crystal.
    let ties = crate::support::ties(b);
    let mut serving: Vec<usize> = if m.from_here || m.area.is_some() { Vec::new() } else { ties.iter().filter(|t| chips.contains(&t.to)).map(|t| t.part).collect() };
    serving.extend(ties.iter().filter(|t| serving.contains(&t.to)).map(|t| t.part).collect::<Vec<_>>());
    // Room by the chips named, or (--from-here) round the parts that stand in one another's way.
    let trouble = if m.from_here { standing_in_the_way(b) } else { Vec::new() };
    if m.from_here {
        let big: Vec<&str> = trouble.iter().filter(|&&i| !crate::names::small(&b.parts[i]) || b.parts[i].locked).map(|&i| b.parts[i].refdes.as_str()).collect();
        if trouble.is_empty() {
            return Err("--from-here: no part stands in another's way; nothing to do (pcbcraft snap BOARD puts the parts on the routing grid and does nothing else)".into());
        }
        if !big.is_empty() {
            say(format!("in the way {}: chips, connectors or locked parts; they stay, so move them first (pcbcraft move) if they overlap one another", big.join(" ")));
        }
    }
    let centres: &[usize] = if m.from_here { &trouble } else { chips };
    let boxes: Vec<Aabb> = match m.area {
        Some(a) => vec![a],
        None => centres.iter().map(|&c| b.parts[c].abs_body().grow(radius)).collect(),
    };
    let near = |b: &Board, i: usize| boxes.iter().any(|bx| bx.contains(b.parts[i].pos));
    // A part on a net whose class keeps it to its layers or without vias (a radio line and its
    // matching) stays, unless free_rf: its line has one way out, and the parts moved round it
    // would wall that in.
    let restricted_net: Vec<bool> = (0..b.nets.len())
        .map(|n| {
            let c = b.class_of(n).name;
            n != 0 && (b.class_layers.iter().any(|x| x.0 == c) || b.class_no_vias.contains(&c))
        })
        .collect();
    let restricted = |n: usize| restricted_net.get(n).copied().unwrap_or(false);
    let on_rf: Vec<bool> = b.parts.iter().map(|q| !m.free_rf && q.pads.iter().any(|d| restricted(d.net))).collect();
    let kept_rf: Vec<&str> = (0..b.parts.len()).filter(|&i| on_rf[i] && !chips.contains(&i) && crate::names::small(&b.parts[i]) && near(b, i)).map(|i| b.parts[i].refdes.as_str()).collect();
    if !kept_rf.is_empty() {
        say(format!("held       {} on nets of a class kept to its layers or without vias: they stay with their copper (--free-rf frees them)", kept_rf.join(" ")));
    }
    // A locked part stays where it is: it is named when it stands in the area.
    let locked_here: Vec<&str> = (0..b.parts.len()).filter(|&i| b.parts[i].locked && !chips.contains(&i) && crate::names::small(&b.parts[i]) && !on_rf[i] && (serving.contains(&i) || near(b, i))).map(|i| b.parts[i].refdes.as_str()).collect();
    if !locked_here.is_empty() {
        say(format!("held       {} locked: they stay (unlock them to let them move)", locked_here.join(" ")));
    }
    let free: Vec<usize> = (0..b.parts.len()).filter(|&i| !chips.contains(&i) && crate::names::small(&b.parts[i]) && !on_rf[i] && !b.parts[i].locked).filter(|&i| waiting[i] || serving.contains(&i) || near(b, i)).collect();
    if free.is_empty() {
        return Err(match m.area {
            Some(_) => format!("--area: no small part that is free to move stands in {list}"),
            None => format!("--make-room: no small part within {radius} mm of {list}"),
        });
    }
    for (i, q) in b.parts.iter_mut().enumerate() {
        q.locked = !free.contains(&i);
    }
    let (mut t, mut v) = crate::drc::take_up_at(b, &free);
    // The copper within the area goes too, every net's, so that the parts can come right up to
    // the chips; route --link open lays it again.
    if m.clear_copper {
        let inside = |p: Pt| boxes.iter().any(|bx| bx.contains(p));
        let keep_net: Vec<bool> = (0..b.nets.len()).map(|n| !m.free_rf && restricted(n)).collect();
        let mut nets: Vec<usize> = b.tracks.iter().filter(|x| !x.locked && !keep_net[x.net] && (inside(x.a) || inside(x.b))).map(|x| x.net).collect();
        nets.extend(b.vias.iter().filter(|x| !x.locked && !keep_net[x.net] && inside(x.pos)).map(|x| x.net));
        nets.sort_unstable();
        nets.dedup();
        let (t0, v0) = (b.tracks.len(), b.vias.len());
        b.tracks.retain(|x| x.locked || keep_net[x.net] || !(inside(x.a) || inside(x.b)));
        b.vias.retain(|x| x.locked || keep_net[x.net] || !inside(x.pos));
        crate::drc::tidy(b, &nets, 1);
        t += t0 - b.tracks.len();
        v += v0 - b.vias.len();
    }
    // Not every small part is a passive: a shield clip or a small connector that moves is told.
    let other: Vec<&str> = free.iter().map(|&i| b.parts[i].refdes.as_str()).filter(|r| !matches!(crate::names::prefix(r).as_str(), "R" | "C" | "L" | "FB" | "D" | "Y" | "X" | "TP")).collect();
    if !other.is_empty() {
        say(format!("freed too  {}: not resistors, capacitors or the like; lock them if they must stay (pcbcraft lock BOARD REF)", other.join(" ")));
    }
    let names: Vec<&str> = free.iter().map(|&i| b.parts[i].refdes.as_str()).collect();
    let within = if m.area.is_some() { format!("in {list}") } else { format!("within {radius} mm of {list}") };
    say(format!("make room  {} part(s) free {within} or beside the board: {}; every other part stays; {t} track(s) and {v} via(s) at their pads taken up", free.len(), names.join(" ")));
    Ok(Freed { parts: free, locks })
}

/// Place the freed parts, each by the pin it serves, tell where each went, and give the locks back
/// as they were. Returns how many were placed and the names of those that found no room.
pub fn place_freed(b: &mut Board, m: &MakeRoom, freed: Freed, say: &dyn Fn(String)) -> (usize, Vec<String>) {
    let (chips, free) = (&m.chips, &freed.parts);
    let got = make_room(b, chips, free, m.reach);
    let tied = crate::support::ties(b);
    let mut missed = Vec::new();
    let mut far: Vec<String> = Vec::new();
    for (i, d) in &got {
        let q = &b.parts[*i];
        match (d, tied.iter().find(|t| t.part == *i && (chips.contains(&t.to) || free.contains(&t.to)))) {
            (Some(d), Some(t)) if *d > t.limit + 0.05 => {
                far.push(format!("{} {:.1} mm from {}.{} (check wants {} mm)", q.refdes, d, b.parts[t.to].refdes, b.parts[t.to].pads[t.to_pad].name, t.limit));
                say(format!("  placed   {} by {}.{}: {:.1} mm from where it was aimed, beyond the {} mm it wants", q.refdes, b.parts[t.to].refdes, b.parts[t.to].pads[t.to_pad].name, d, t.limit))
            }
            (Some(d), Some(t)) => say(format!("  placed   {} by {}.{}: {:.1} mm from where it was aimed", q.refdes, b.parts[t.to].refdes, b.parts[t.to].pads[t.to_pad].name, d)),
            (Some(d), None) => say(format!("  placed   {} {:.1} mm from where it was aimed (by its nets, or where it stood)", q.refdes, d)),
            (None, _) => missed.push(q.refdes.clone()),
        }
    }
    if !missed.is_empty() {
        say(format!("  no room  {}: left where they stood; a larger --radius frees more around them", missed.join(" ")));
    }
    if !far.is_empty() {
        say(format!("  too far  {}: no room nearer; lock what must not take their place, or free less (a smaller --radius)", far.join("; ")));
    }
    for (q, was) in b.parts.iter_mut().zip(&freed.locks) {
        q.locked = *was;
    }
    (got.len() - missed.len(), missed)
}
