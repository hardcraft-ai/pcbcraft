// SPDX-License-Identifier: Apache-2.0
//! Sense lines (Kelvin connections): a track from one pad to another pad of the same net that
//! touches no other copper of the net on its way and enters the second pad from the side away
//! from where the net's own copper comes in. The voltage across a shunt is read this way: the
//! current of the net does not flow in the line that reads it.
//!
//! The line is laid on a copy of the board as a net of its own: the first pad goes to it, and a
//! small pad of that net is set just outside the second pad, on a free side, as far from the
//! net's own copper as there is room. The router joins the two like any net, the rest of the
//! net's copper being another net's to it, so the line keeps the clearance from it. On the
//! board the line is then the net's again, with a short stub from the small pad into the second
//! pad, and locked, so that later routing and tightening leave it as it is.

use crate::board::{AbsPad, Board, Keepout, Pad, PadKind, Track};
use crate::drc;
use crate::geom::{dist_pt_seg, dist_seg_seg as seg_seg, rot, Aabb, Pt};
use crate::link;
use crate::route::RouteParams;

/// One line as asked: from a pad to a pad, by their names (`J1.1`, `R1.1`).
#[derive(Clone, Debug)]
pub struct Ask {
    pub from: String,
    pub to: String,
}

/// What became of one line.
#[derive(Clone, Debug, Default)]
pub struct Laid {
    pub from: String,
    pub to: String,
    pub net: String,
    /// Laid: tracks and vias, the stub into the pad among the tracks.
    pub tracks: usize,
    pub vias: usize,
    pub length: f64,
    /// How near the line comes to the other copper of its net, outside the two pads.
    pub apart: f64,
    /// The side of the pad the line enters by, and the layer.
    pub side: String,
    pub layer: String,
    /// Pieces of the net taken up from the first pad: what joined it to the net elsewhere.
    pub taken: usize,
    /// Places tried at the second pad before one could be reached.
    pub tries: usize,
    pub why: Option<String>,
    /// A zone of the net on the line's layer: it pours up to the line when filled.
    pub zone: bool,
}

/// `J1.1:R1.1,J1.2:R1.2` and every `--sense` given.
pub fn parse(words: &[String]) -> Result<Vec<Ask>, String> {
    let mut v = Vec::new();
    for w in words.iter().flat_map(|w| w.split(',')).map(str::trim).filter(|w| !w.is_empty()) {
        let (a, b) = w.split_once(':').ok_or_else(|| format!("--sense {w}: FROM:TO, two pads, as J1.1:R1.1 (from the header pin to the shunt's pad)"))?;
        for x in [a, b] {
            if !x.contains('.') {
                return Err(format!("--sense {w}: {x} is not a pad; a pad is REF.PAD, as R1.1"));
            }
        }
        v.push(Ask { from: a.to_string(), to: b.to_string() });
    }
    Ok(v)
}

/// The pad named REF.PAD.
pub fn pad(b: &Board, name: &str) -> Result<AbsPad, String> {
    let (r, n) = name.rsplit_once('.').ok_or_else(|| format!("{name}: a pad is REF.PAD, as R1.1"))?;
    let part = b.parts.iter().position(|p| p.refdes == r).ok_or_else(|| format!("{name}: no part {r} on the board"))?;
    let pads = b.abs_pads();
    pads.into_iter().find(|ap| ap.part == part && b.parts[part].pads[ap.pad].name == n).ok_or_else(|| {
        let names: Vec<&str> = b.parts[part].pads.iter().map(|p| p.name.as_str()).collect();
        format!("{name}: {r} has no pad {n} (it has {})", names.join(", "))
    })
}

/// A place at the second pad to come in by: the small pad's middle outside the pad, the point
/// inside it where the stub ends, the layer, and the side's name.
struct Entry {
    outside: Pt,
    inside: Pt,
    layer: usize,
    side: &'static str,
    apart: f64,
    cost: f64,
}

/// Where the line may come into `to`: every side, at its middle and towards its ends, on every
/// layer the pad has, kept only where the small pad and the stub are clear of other copper; the
/// places farthest from the net's own copper first, then the nearest to `from`.
fn entries(b: &Board, from: &AbsPad, to: &AbsPad, w: f64, clr: f64, grid: f64) -> Vec<Entry> {
    let s = &to.shape;
    let nl = b.layers.len();
    let pads = b.abs_pads();
    let own = to.net;
    let mut out = Vec::new();
    let sides: [(&str, Pt, f64, f64); 4] = [("+x", Pt::new(1.0, 0.0), s.hx, s.hy), ("-x", Pt::new(-1.0, 0.0), s.hx, s.hy), ("+y", Pt::new(0.0, 1.0), s.hy, s.hx), ("-y", Pt::new(0.0, -1.0), s.hy, s.hx)];
    for layer in (0..nl).filter(|l| to.layers & (1 << l) != 0) {
        for (name, n, half, along) in sides {
            let t = Pt::new(-n.y, n.x);
            let reach = (along - w / 2.0).max(0.0);
            for f in [0.0, -0.6, 0.6] {
                // In the pad's own frame: just inside its edge, and out past the clearance.
                let inset = (half * 0.5).min(w / 2.0);
                // Along the side onto the routing grid, where the pad leaves room: the line then
                // runs straight into the stub, without a jog.
                let mut along_at = f * reach;
                if grid > 0.0 {
                    let ta = rot(t, s.rot);
                    let at = s.c + rot(n * half + t * along_at, s.rot);
                    let on = Pt::new((at.x / grid).round() * grid, (at.y / grid).round() * grid);
                    let shift = (on.x - at.x) * ta.x + (on.y - at.y) * ta.y;
                    if (along_at + shift).abs() <= reach + 1e-9 {
                        along_at += shift;
                    }
                }
                let local_in = n * (half - inset) + t * along_at;
                // Out past the clearance, and on outward to the next line of the grid.
                let mut out_at = half + clr + w / 2.0 + 0.02;
                if grid > 0.0 {
                    let na = rot(n, s.rot);
                    let at = s.c + rot(n * out_at + t * along_at, s.rot);
                    let step = |v: f64, d: f64| if d > 0.0 { (v / grid).ceil() * grid - v } else if d < 0.0 { v - (v / grid).floor() * grid } else { 0.0 };
                    let more = if na.x.abs() > 0.99 { step(at.x, na.x) } else if na.y.abs() > 0.99 { step(at.y, na.y) } else { 0.0 };
                    out_at += more;
                }
                let local_out = n * out_at + t * along_at;
                let inside = s.c + rot(local_in, s.rot);
                let outside = s.c + rot(local_out, s.rot);
                let room = clr + w / 2.0;
                // Clear of every other net's copper on the layer, and of the board's edge.
                let tracks_clear = b.tracks.iter().filter(|x| x.layer == layer && x.net != own).all(|x| seg_seg(outside, inside, x.a, x.b) - x.width / 2.0 >= room - 1e-6);
                let vias_clear = b.vias.iter().filter(|v| v.net != own && v.layer_mask(nl) & (1 << layer) != 0).all(|v| dist_pt_seg(v.pos, outside, inside) - v.dia / 2.0 >= room.max(b.hole_room(v) + w / 2.0) - 1e-6);
                let pads_clear = pads.iter().filter(|p| p.net != own && p.layers & (1 << layer) != 0).all(|p| p.shape.sdf(outside) >= room - 1e-6);
                let edge_clear = b.edges.iter().all(|(a, e)| dist_pt_seg(outside, *a, *e) >= b.rules.edge_clearance + w / 2.0);
                if !(tracks_clear && vias_clear && pads_clear && edge_clear) {
                    continue;
                }
                // How far the small pad and the stub stand from the net's own copper (the two
                // pads left out): it must be as far as another net's would, and the farther the
                // better.
                let mut apart = f64::INFINITY;
                // Measured from the stub's piece outside the pad; copper that comes into the pad
                // (a track ending in it, a via in it) from the small pad alone, as its end may
                // fill the pad to the far edge.
                let edge = s.c + rot(n * half + t * along_at, s.rot);
                for x in b.tracks.iter().filter(|x| x.layer == layer && x.net == own) {
                    let d = if to.holds_end(x, x.width / 2.0) { seg_seg(outside, outside, x.a, x.b) } else { seg_seg(outside, edge, x.a, x.b) };
                    apart = apart.min(d - x.width / 2.0 - w / 2.0);
                }
                for v in b.vias.iter().filter(|v| v.net == own && v.layer_mask(nl) & (1 << layer) != 0) {
                    let d = if s.sdf(v.pos) <= 0.0 { v.pos.dist(outside) } else { dist_pt_seg(v.pos, outside, edge) };
                    apart = apart.min(d - v.dia / 2.0 - w / 2.0);
                }
                for p in pads.iter().filter(|p| p.net == own && p.layers & (1 << layer) != 0 && !(p.part == to.part && p.pad == to.pad) && !(p.part == from.part && p.pad == from.pad)) {
                    apart = apart.min(p.shape.sdf(outside) - w / 2.0);
                }
                if apart < clr - 1e-6 {
                    continue;
                }
                let cost = outside.dist(from.shape.c) - 4.0 * apart.min(1.0);
                out.push(Entry { outside, inside, layer, side: name, apart, cost });
            }
        }
    }
    out.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    out
}


/// Lay one sense line on `b`. The board changes only when the line was laid; the copper that
/// joined the first pad to the net elsewhere goes with it.
pub fn lay(b: &mut Board, ask: &Ask, fence: &[Keepout], width: Option<f64>, p: &RouteParams) -> Laid {
    let mut out = Laid { from: ask.from.clone(), to: ask.to.clone(), ..Default::default() };
    let (from, to) = match (pad(b, &ask.from), pad(b, &ask.to)) {
        (Ok(f), Ok(t)) => (f, t),
        (Err(e), _) | (_, Err(e)) => {
            out.why = Some(e);
            return out;
        }
    };
    let n = to.net;
    out.net = b.net_name(n).to_string();
    if from.net != n {
        out.why = Some(format!("{} is on {} and {} on {}: a sense line joins two pads of one net", ask.from, b.net_name(from.net), ask.to, b.net_name(n)));
        return out;
    }
    if n == 0 {
        out.why = Some(format!("{} is on no net", ask.to));
        return out;
    }
    // A line laid before is locked: it stays, and a second is not laid beside it.
    if b.tracks.iter().any(|t| t.net == n && t.locked && from.holds_end(t, t.width / 2.0)) {
        out.why = Some(format!("{} has locked copper of {} already (a sense line laid before?): left as it was; take it up first (copper --drop) to lay it again", ask.from, out.net));
        return out;
    }
    let class = b.class_of(n);
    let w = width.unwrap_or(class.track_width);
    let clr = class.clearance;
    // What joins the first pad to the net now is not the line: it goes, and the tidy takes up
    // what of it then leads nowhere.
    let mut work = b.clone();
    let (t0, v0) = (work.tracks.len(), work.vias.len());
    drc::take_up_runs(&mut work, &drc::TakeUp { pads: std::slice::from_ref(&from), nets: &[n], ..Default::default() });
    drc::drop_dangling(&mut work, &[n]);
    out.taken = (t0 - work.tracks.len()) + (v0 - work.vias.len());
    // The places are put on the routing grid, so that the line runs into them without a jog; the
    // free router has no grid, and takes them where they fall.
    let grid = if p.router == crate::route::RouterKind::Free { 0.0 } else { p.grid };
    let places = entries(&work, &from, &to, w, clr, grid);
    if places.is_empty() {
        out.why = Some(format!("{} has no side free for a line {w} mm wide to come in by, {clr} mm from other copper and from its own net's", ask.to));
        return out;
    }
    let faults = |x: &Board| drc::check(x).violations.into_iter().filter(|v| matches!(v.kind, "clearance" | "edge" | "keepout" | "via_pad")).count();
    let faults_before = faults(&work);
    for (i, e) in places.iter().take(6).enumerate() {
        out.tries = i + 1;
        let mut s = work.clone();
        let k = s.nets.len();
        s.nets.push(format!("{}~sense", ask.from));
        if s.net_class.len() < k + 1 {
            s.net_class.resize(k + 1, 0);
        }
        s.net_class[k] = b.net_class.get(n).copied().unwrap_or(0);
        s.parts[from.part].pads[from.pad].net = k;
        let mut t = s.parts[to.part].clone();
        t.refdes = format!("{}~sense", ask.to);
        t.pos = e.outside;
        t.rot = 0.0;
        t.back = e.layer + 1 == s.layers.len() && s.layers.len() > 1;
        t.keepouts.clear();
        t.zone_polys.clear();
        t.silk.clear();
        t.texts.clear();
        t.model = None;
        t.locked = true;
        t.body = Aabb { lo: Pt::new(-w / 2.0, -w / 2.0), hi: Pt::new(w / 2.0, w / 2.0) };
        t.pads = vec![Pad { name: "1".into(), net: k, pos: Pt::new(0.0, 0.0), rot: 0.0, hx: w / 2.0, hy: w / 2.0, r: w / 2.0, kind: PadKind::Smd, layers: 1 << e.layer, drill: 0.0, ring: 0.0, power: false, func: String::new(), pin_type: String::new() }];
        s.parts.push(t);
        let ask = link::Ask { nets: vec![k], fence: fence.to_vec(), width, ..Default::default() };
        let done = link::run(&mut s, &ask, p, &|_| {});
        let open = done.check.unconnected.iter().any(|u| u.0 == k);
        if open || done.backed.contains(&k) {
            continue;
        }
        let mut with = work.clone();
        let mut laid: Vec<Track> = s.tracks.iter().filter(|x| x.net == k).cloned().collect();
        // A piece wholly in the first pad that leads on to nothing (the router's way out of
        // the pad's middle, left beside the line that came in at its edge) goes.
        loop {
            let ends = |i: usize, q: Pt| laid.iter().enumerate().any(|(j, y)| j != i && y.layer == laid[i].layer && (dist_pt_seg(q, y.a, y.b) <= (y.width + laid[i].width) / 4.0));
            let gone = (0..laid.len()).find(|&i| {
                let x = &laid[i];
                from.shape.sdf(x.a) <= 0.0 && from.shape.sdf(x.b) <= 0.0 && !(ends(i, x.a) && ends(i, x.b)) && (ends(i, x.a) || ends(i, x.b) || laid.len() > 1)
            });
            match gone {
                Some(i) if !s.vias.iter().any(|v| v.net == k && (v.pos.dist(laid[i].a) < 1e-3 || v.pos.dist(laid[i].b) < 1e-3)) => {
                    laid.remove(i);
                }
                _ => break,
            }
        }
        laid.push(Track { a: e.outside, b: e.inside, width: w, layer: e.layer, net: k, locked: true });
        let vias: Vec<_> = s.vias.iter().filter(|v| v.net == k).cloned().collect();
        out.tracks = laid.len();
        out.vias = vias.len();
        out.length = laid.iter().map(|x| x.a.dist(x.b)).sum();
        for mut x in laid {
            x.net = n;
            x.locked = true;
            with.tracks.push(x);
        }
        for mut v in vias {
            v.net = n;
            v.locked = true;
            with.vias.push(v);
        }
        if faults(&with) > faults_before {
            continue;
        }
        out.apart = e.apart;
        out.side = e.side.to_string();
        out.layer = b.layers[e.layer].clone();
        out.zone = b.zones.iter().any(|z| z.net == n && z.layers & (1 << e.layer) != 0);
        out.why = None;
        *b = with;
        return out;
    }
    out.why = Some(format!("tried {} place(s) at {}: none could be reached without coming nearer than {clr} mm to other copper", out.tries, ask.to));
    out
}

/// The lines of what was done, one per sense line.
pub fn lines(l: &Laid) -> Vec<String> {
    let name = format!("{}→{}", l.from, l.to);
    let mut v = Vec::new();
    match &l.why {
        Some(why) => v.push(format!("  failed     {name}: {why}")),
        None => {
            v.push(format!(
                "  sense      {name} ({}): {} track(s), {} via(s), {:.2} mm, into {} from its {} side on {}, {:.2} mm from the net's other copper; locked",
                l.net, l.tracks, l.vias, l.length, l.to, l.side, l.layer, l.apart
            ));
            if l.taken > 0 {
                v.push(format!("    taken up   {} piece(s) that joined {} to {} elsewhere", l.taken, l.from, l.net));
            }
            if l.tries > 1 {
                v.push(format!("    tries      {} places at {} before one was reached", l.tries, l.to));
            }
            if l.zone {
                v.push(format!("    zone       {} has a zone on {}: filled, it pours up to the line; keep the zone off the line (a keep-out) for it to stay Kelvin", l.net, l.layer));
            }
        }
    }
    v
}
