// SPDX-License-Identifier: Apache-2.0
//! How tracks come into pads. A track should leave a surface pad from its middle and along its
//! length, run straight a little way, and only then turn: a small part then takes solder and
//! heat the same on both ends and stands up less, a radio line goes on without a step, and a
//! pin in a fine row keeps the most room from the pins beside it.
//!
//! - `entries`: the pads a track comes into from the side, at a slant, or off their middle.
//! - `straighten`: where it can, such an entry is laid again as a straight piece out of the
//!   pad's middle along its length, and a turn of 45 degrees onto the track it came by. Every
//!   piece keeps its clearance, or the entry stays as it was.
//!
//! Not asked of: round pads (the middle is enough), pads as narrow as the track or narrower than
//! it (a supply track or a pour comes in at the pad's width), pads with a via in them.

use crate::board::{AbsPad, Board, PadKind, Track, Via};
use crate::geom::{dist_pt_seg, dist_seg_seg, rot, Pt};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Across the pad's length, into its long side.
    Side,
    /// At a slant.
    Corner,
    /// Along its length, but not on its middle line.
    OffCentre,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Side => "from the side",
            Kind::Corner => "at a slant",
            Kind::OffCentre => "off its middle",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub part: usize,
    pub pad: usize,
    pub kind: Kind,
    /// Index of the track that comes in.
    pub track: usize,
}

/// The pad's long axis on the board, as a unit vector; for a square pad either axis.
pub(crate) fn axis(a: &AbsPad) -> Pt {
    rot(if a.shape.hx >= a.shape.hy { Pt::new(1.0, 0.0) } else { Pt::new(0.0, 1.0) }, a.shape.rot)
}

/// A square pad, or one nearly so (the pad of a small chip part, a little wider than it is long):
/// it may be left along either of its axes.
pub(crate) fn square(a: &AbsPad) -> bool {
    a.shape.hx.min(a.shape.hy) >= a.shape.hx.max(a.shape.hy) * 0.8
}

fn unit(d: Pt) -> Pt {
    d * (1.0 / d.x.hypot(d.y).max(1e-12))
}

/// Whether the pad is asked of at all.
pub(crate) fn asked(b: &Board, a: &AbsPad, width: f64) -> bool {
    let round = (a.shape.hx - a.shape.hy).abs() < 1e-3 && a.shape.r >= a.shape.hx * 0.9;
    let narrow = 2.0 * a.shape.hx.min(a.shape.hy);
    a.kind == PadKind::Smd && a.net != crate::board::NO_NET && !round && width <= narrow + 1e-6 && !b.vias.iter().any(|v| v.net == a.net && a.shape.sdf(v.pos) <= 0.0)
}

/// How the track `t` comes into the pad, if it ends in it.
pub(crate) fn kind_of(a: &AbsPad, t: &Track) -> Option<Kind> {
    let (e, o) = match (a.shape.sdf(t.a) <= 1e-6, a.shape.sdf(t.b) <= 1e-6) {
        (true, false) => (t.a, t.b),
        (false, true) => (t.b, t.a),
        _ => return None,
    };
    let d = unit(o - e);
    let u = axis(a);
    let along = (d.x * u.x + d.y * u.y).abs();
    let across = (d.x * u.y - d.y * u.x).abs();
    // A square pad may be left along either of its axes.
    let along = if square(a) { along.max(across) } else { along };
    let cos10 = 10f64.to_radians().cos();
    if along < 10f64.to_radians().sin() {
        return Some(Kind::Side);
    }
    if along < cos10 {
        return Some(Kind::Corner);
    }
    // Along its length: the track's line should pass through the middle.
    let off = dist_line(a.shape.c, e, o);
    (off > 0.03).then_some(Kind::OffCentre)
}

/// Distance of `p` from the line through `a` and `b`.
fn dist_line(p: Pt, a: Pt, b: Pt) -> f64 {
    let d = unit(b - a);
    ((p - a).x * d.y - (p - a).y * d.x).abs()
}

/// The entries that are not as they should be, pad by pad.
pub fn entries(b: &Board) -> Vec<Entry> {
    let pads = b.abs_pads();
    let mut of_net: std::collections::HashMap<usize, Vec<&AbsPad>> = std::collections::HashMap::new();
    for a in &pads {
        of_net.entry(a.net).or_default().push(a);
    }
    let mut out = Vec::new();
    for (i, t) in b.tracks.iter().enumerate() {
        // Which pads the track ends in is asked first: few, and `asked` looks at every via.
        for a in of_net.get(&t.net).into_iter().flatten().filter(|a| a.layers & (1 << t.layer) != 0) {
            if let Some(kind) = kind_of(a, t).filter(|_| asked(b, a, t.width)) {
                out.push(Entry { part: a.part, pad: a.pad, kind, track: i });
            }
        }
    }
    out
}

/// The copper [`clear`] is asked about: the whole board's, or what stands round one entry.
struct Copper<'a> {
    pads: std::borrow::Cow<'a, [AbsPad]>,
    tracks: std::borrow::Cow<'a, [Track]>,
    vias: std::borrow::Cow<'a, [Via]>,
}

impl<'a> Copper<'a> {
    fn all(b: &'a Board, pads: &'a [AbsPad]) -> Self {
        Copper { pads: pads.into(), tracks: b.tracks.as_slice().into(), vias: b.vias.as_slice().into() }
    }

    /// Whatever can matter to a track of width `w` laid anywhere within the box round `pts`:
    /// asked of it, [`clear`] answers as of the whole board.
    fn round(b: &Board, pads: &[AbsPad], pts: &[Pt], w: f64) -> Copper<'static> {
        let ends = pts.iter().fold((f64::MAX, f64::MIN, f64::MAX, f64::MIN), |m, p| (m.0.min(p.x), m.1.max(p.x), m.2.min(p.y), m.3.max(p.y)));
        let gap = b.classes.iter().map(|c| c.clearance).chain(b.among.iter().map(|a| a.1)).fold(b.rules.clearance, f64::max);
        // As `clear` looks: 2 mm beyond the track's edge, and any long track that comes near.
        let r = w / 2.0 + 2.0 + 1e-6;
        let near = |p: Pt| p.x >= ends.0 - r && p.x <= ends.1 + r && p.y >= ends.2 - r && p.y <= ends.3 + r;
        let meets = |t: &Track| {
            let r = r.max((w + t.width) / 2.0 + gap + 1e-6);
            t.a.x.max(t.b.x) >= ends.0 - r && t.a.x.min(t.b.x) <= ends.1 + r && t.a.y.max(t.b.y) >= ends.2 - r && t.a.y.min(t.b.y) <= ends.3 + r
        };
        Copper {
            // By its outline, not its middle: the edge of a large pad is near where its middle is far.
            pads: pads.iter().filter(|p| { let x = p.shape.aabb(); x.hi.x >= ends.0 - r && x.lo.x <= ends.1 + r && x.hi.y >= ends.2 - r && x.lo.y <= ends.3 + r }).cloned().collect(),
            tracks: b.tracks.iter().filter(|t| meets(t)).cloned().collect(),
            vias: b.vias.iter().filter(|v| near(v.pos)).cloned().collect(),
        }
    }
}

/// A track from `a` to `c` keeps its clearance to the copper of every other net on its layer.
fn clear(b: &Board, copper: &Copper, net: usize, layer: usize, (a, c): (Pt, Pt), w: f64) -> bool {
    let nl = b.layers.len();
    let reach = w / 2.0 + 2.0;
    let bx = (a.x.min(c.x) - reach, a.x.max(c.x) + reach, a.y.min(c.y) - reach, a.y.max(c.y) + reach);
    let near = |p: Pt| p.x >= bx.0 && p.x <= bx.1 && p.y >= bx.2 && p.y <= bx.3;
    let pad_near = |p: &&AbsPad| { let x = p.shape.aabb(); x.hi.x >= bx.0 && x.lo.x <= bx.1 && x.hi.y >= bx.2 && x.lo.y <= bx.3 };
    copper.pads.iter().filter(pad_near).all(|p| p.net == net || p.layers & (1 << layer) == 0 || p.shape.dist_seg(a, c) - w / 2.0 >= b.pad_gap(net, p) - 1e-6)
        && copper.tracks.iter().filter(|t| near(t.a) || near(t.b) || t.a.dist(t.b) > 2.0).all(|t| t.net == net || t.layer != layer || dist_seg_seg(a, c, t.a, t.b) - (w + t.width) / 2.0 >= b.pair_clearance(net, t.net) - 1e-6)
        && copper.vias.iter().filter(|v| near(v.pos)).all(|v| v.net == net || v.layer_mask(nl) & (1 << layer) == 0 || dist_pt_seg(v.pos, a, c) - (w + v.dia) / 2.0 >= b.via_gap(net, v) - 1e-6)
        && b.edges.iter().all(|e| dist_seg_seg(a, c, e.0, e.1) - w / 2.0 >= b.rules.edge_clearance - 1e-6)
        && !in_keepout(b, layer, (a, c), w)
}

/// Whether a piece of track of width `w` on `layer` reaches into a keep-out that forbids tracks
/// there (of the board, or of a footprint: a card edge's fingers).
pub(crate) fn in_keepout(b: &Board, layer: usize, (a, c): (Pt, Pt), w: f64) -> bool {
    let drawn = if b.keepouts.is_empty() && b.parts.iter().all(|q| q.keepouts.is_empty()) { Vec::new() } else { b.drawn_keepouts() };
    let mut near = crate::geom::Aabb::empty();
    near.add(a);
    near.add(c);
    let strips = crate::barrier::strips_near(b, &near.grow(w / 2.0)).into_iter().map(|(_, k)| k);
    drawn.into_iter().chain(strips).filter(|k| k.no_tracks && k.layers & (1 << layer) != 0 && k.poly.len() > 2).any(|k| {
        crate::geom::point_in_poly(a, &k.poly)
            || crate::geom::point_in_poly(c, &k.poly)
            || (0..k.poly.len()).any(|i| dist_seg_seg(a, c, k.poly[i], k.poly[(i + 1) % k.poly.len()]) < w / 2.0 - 1e-9)
    })
}

/// Lay the entries of `nets` again from the pads' middles along their length, where there is
/// room; the copper that is locked stays. Returns how many were laid again and how many stay.
pub fn straighten(b: &mut Board, nets: &[usize]) -> (usize, usize) {
    let near = |p: Pt, q: Pt| p.dist(q) < 1e-4;
    let (mut done, mut left) = (0, 0);
    let todo: Vec<Entry> = entries(b).into_iter().filter(|e| nets.contains(&b.tracks[e.track].net) && !b.tracks[e.track].locked).collect();
    // The pads stay where they are, whatever is laid.
    let pads = b.abs_pads();
    for en in todo {
        let Some(a) = pads.iter().find(|p| p.part == en.part && p.pad == en.pad).cloned() else { continue };
        // The track may have been laid again with another entry: find it anew.
        let Some(j) = b.tracks.iter().position(|t| t.net == a.net && !t.locked && a.layers & (1 << t.layer) != 0 && kind_of(&a, t).is_some()) else { continue };
        let t = b.tracks[j].clone();
        let (e, o) = if a.shape.sdf(t.a) <= 1e-6 { (t.a, t.b) } else { (t.b, t.a) };
        // The ways out: along the length; a square pad along the axis the track mostly follows,
        // and then along its other one.
        let mut axes = vec![axis(&a)];
        if square(&a) {
            let v = Pt::new(-axes[0].y, axes[0].x);
            if ((o - e).x * v.x + (o - e).y * v.y).abs() > ((o - e).x * axes[0].x + (o - e).y * axes[0].y).abs() {
                axes.insert(0, v);
            } else {
                axes.push(v);
            }
        }
        // Out of the part, away from its middle: the two pads of a small part then both lead
        // outwards, the same way round. A part of one pad leads towards where the track goes.
        let out = a.shape.c - b.parts[a.part].abs_body().center();
        let ways: Vec<(Pt, f64)> = axes
            .into_iter()
            .map(|mut u| {
                let lean = out.x * u.x + out.y * u.y;
                let towards = (o - a.shape.c).x * u.x + (o - a.shape.c).y * u.y;
                if (lean.abs() > 1e-3 && lean < 0.0) || (lean.abs() <= 1e-3 && towards < 0.0) {
                    u = u * -1.0;
                }
                let half = if (axis(&a).x * u.x + axis(&a).y * u.y).abs() > 0.5 { a.shape.hx.max(a.shape.hy) } else { a.shape.hx.min(a.shape.hy) };
                (u, half)
            })
            .collect();
        // The chain the track belongs to, out from the pad: its points, as far as it runs on this
        // layer without a branch or a via.
        let mut chain = vec![e, o];
        let mut pieces = vec![j];
        while chain.len() < 6 {
            let last = *chain.last().unwrap();
            // A via or another pad of the net ends the chain there.
            if b.vias.iter().any(|v| v.net == t.net && near(v.pos, last)) || pads.iter().any(|p| p.net == t.net && !(p.part == a.part && p.pad == a.pad) && p.shape.sdf(last) <= 1e-6) {
                break;
            }
            let next: Vec<usize> = b.tracks.iter().enumerate().filter(|(k, x)| x.net == t.net && x.layer == t.layer && !pieces.contains(k) && (near(x.a, last) || near(x.b, last))).map(|(k, _)| k).collect();
            // Where the track changes its width (a neck ends) the chain ends too: what is laid
            // again is laid at one width.
            if next.len() != 1 || b.tracks[next[0]].locked || (b.tracks[next[0]].width - t.width).abs() > 1e-6 {
                break;
            }
            let x = &b.tracks[next[0]];
            chain.push(if near(x.a, last) { x.b } else { x.a });
            pieces.push(next[0]);
        }
        // A piece that something else of the net joins along its length (a branch ending on it,
        // a via on it) holds that joint: the chain is not laid again past it.
        // What joins a piece within the reach of its far end's round cap still meets the piece
        // laid in its place, which ends at the same point: that is a joint at the end, and the
        // chain stops there.
        let joints = |q: usize, ends: (Pt, Pt)| -> (bool, bool) {
            let x = &b.tracks[q];
            let (mut along, mut at_end) = (false, false);
            let mut say = |p: Pt, reach: f64| {
                if near(p, ends.0) || near(p, ends.1) || dist_pt_seg(p, x.a, x.b) > reach {
                    return;
                }
                if p.dist(ends.1) <= reach {
                    at_end = true;
                } else {
                    along = true;
                }
            };
            for (i, o) in b.tracks.iter().enumerate() {
                if i != q && !pieces.contains(&i) && o.net == x.net && o.layer == x.layer {
                    say(o.a, (x.width + o.width) / 2.0 * 0.5);
                    say(o.b, (x.width + o.width) / 2.0 * 0.5);
                }
            }
            for v in b.vias.iter().filter(|v| v.net == x.net) {
                say(v.pos, (x.width + v.dia) / 2.0 * 0.5);
            }
            along |= pads.iter().any(|p| p.net == x.net && !(p.part == a.part && p.pad == a.pad) && p.layers & (1 << x.layer) != 0 && p.shape.dist_seg(x.a, x.b) <= x.width / 2.0 && p.shape.sdf(ends.0) > 1e-6 && p.shape.sdf(ends.1) > 1e-6);
            (along, at_end)
        };
        let mut free_upto = 0;
        for i in 0..pieces.len() {
            let (along, at_end) = joints(pieces[i], (chain[i], chain[i + 1]));
            if along {
                break;
            }
            free_upto = i + 1;
            if at_end {
                break;
            }
        }
        chain.truncate(free_upto + 1);
        // Every piece tried below lies in the box round the chain, the pad's middle and the ends
        // of the straight pieces out of it.
        let mut within = chain.clone();
        within.push(a.shape.c);
        within.extend(ways.iter().map(|&(u, half)| a.shape.c + u * (half + 0.5)));
        let copper = Copper::round(b, &pads, &within, t.width);
        let mut laid = false;
        for (u, stub) in ways.iter().flat_map(|&(u, half)| [half + 0.4, half + 0.3, half + 0.5, half + 0.15].map(|st| (u, st))) {
            let s = a.shape.c + u * stub;
            // Join the straight piece to a point further along the chain, by a 45 degree turn and
            // a straight run, whichever way round keeps clear.
            for k in 1..chain.len() {
                let to = chain[k];
                let d = to - s;
                if d.x * u.x + d.y * u.y < -1e-6 {
                    continue; // behind the end of the straight piece: it would turn back
                }
                let m = d.x.abs().min(d.y.abs());
                let diag = Pt::new(m * d.x.signum(), m * d.y.signum());
                let options = [vec![a.shape.c, s, s + diag, to], vec![a.shape.c, s, s + (d - diag), to]];
                for pts in options {
                    let pts: Vec<Pt> = pts.into_iter().fold(Vec::new(), |mut v, p| {
                        if v.last().is_none_or(|q: &Pt| q.dist(p) > 1e-6) {
                            v.push(p);
                        }
                        v
                    });
                    // No turn sharper than a right angle.
                    let sharp = pts.windows(3).any(|w| {
                        let (p, q) = (w[1] - w[0], w[2] - w[1]);
                        p.x * q.x + p.y * q.y < -1e-9
                    });
                    if sharp {
                        continue;
                    }
                    // Only the other nets' copper counts, so the pieces this replaces need not
                    // be taken out first.
                    if pts.windows(2).all(|w| clear(b, &copper, t.net, t.layer, (w[0], w[1]), t.width)) {
                        let gone: Vec<usize> = pieces[..k].to_vec();
                        let mut idx = 0;
                        b.tracks.retain(|_| {
                            let keep = !gone.contains(&idx);
                            idx += 1;
                            keep
                        });
                        // What led from the pad's middle to where the old entry began, wholly on
                        // the pad, leads nowhere now.
                        if !b.tracks.iter().any(|x| x.net == t.net && x.layer == t.layer && (near(x.a, e) || near(x.b, e)) && (a.shape.sdf(x.a) > 1e-6 || a.shape.sdf(x.b) > 1e-6)) {
                            b.tracks.retain(|x| !(x.net == t.net && x.layer == t.layer && !x.locked && (near(x.a, e) || near(x.b, e)) && a.shape.sdf(x.a) <= 1e-6 && a.shape.sdf(x.b) <= 1e-6));
                        }
                        for w in pts.windows(2) {
                            b.tracks.push(Track { a: w[0], b: w[1], width: t.width, layer: t.layer, net: t.net, locked: false });
                        }
                        laid = true;
                        break;
                    }
                }
                if laid {
                    break;
                }
            }
            if laid {
                break;
            }
        }
        if laid {
            done += 1;
        } else {
            left += 1;
        }
    }
    (done, left)
}

/// Straight pieces out of the surface pads, laid before routing: from each pad's middle along its
/// length, away from its part's middle, to a little beyond its end, where that keeps clear of the
/// other nets' pads and of the pieces laid for them. The router then meets each such pad at the
/// end of its piece only. Pads of nets with one pad, of one-pad parts, of nets poured as a
/// plane (`skip`) and those not asked of are left as they are.
pub fn stubs(b: &Board, skip: &[usize], beyond: f64) -> Vec<Track> {
    let pads = b.abs_pads();
    let copper = Copper::all(b, &pads);
    let mut count: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for a in &pads {
        *count.entry(a.net).or_default() += 1;
    }
    let mut out: Vec<Track> = Vec::new();
    for a in &pads {
        if count.get(&a.net).copied().unwrap_or(0) < 2 || skip.contains(&a.net) || b.parts[a.part].pads.len() < 2 {
            continue;
        }
        let class = b.class_of(a.net);
        let w = class.track_width.min(2.0 * a.shape.hx.min(a.shape.hy));
        if !asked(b, a, w) {
            continue;
        }
        let mut u = axis(a);
        let out_dir = a.shape.c - b.parts[a.part].abs_body().center();
        let lean = out_dir.x * u.x + out_dir.y * u.y;
        if lean.abs() < 1e-3 {
            continue; // the pad stands in the part's middle along its length: no way out is its own
        }
        if lean < 0.0 {
            u = u * -1.0;
        }
        let half = a.shape.hx.max(a.shape.hy);
        let layer = (0..b.layers.len()).find(|l| a.layers & (1 << l) != 0).unwrap_or(0);
        // As far beyond the pad as asked, or half that where the full length does not fit. A neck
        // (a stub narrower than its class, on a pad too small for the class's track) goes on until
        // the class's track fits at its end, where the router takes the net on at that width; where
        // it never does, no stub is laid and the router leaves the pad through a neck of its own.
        // The router's grid point lies up to half a diagonal step from the end: room for that too.
        let neck = w < class.track_width - 1e-6;
        let cw = class.track_width + 0.15;
        let reaches: Vec<f64> = if neck { vec![beyond, beyond + 0.2, beyond + 0.5, beyond + 0.8, beyond + 1.1] } else { vec![beyond, beyond / 2.0] };
        // The width a stub's end must have room for: its class's track.
        let end_w = |t: &Track| if t.width < b.class_of(t.net).track_width - 1e-6 { b.class_of(t.net).track_width + 0.15 } else { t.width };
        for reach in reaches {
            let (s, e) = (a.shape.c, a.shape.c + u * (half + reach));
            let near_stub = out.iter().any(|t| {
                let cl = b.pair_clearance(a.net, t.net) - 1e-6;
                t.net != a.net
                    && t.layer == layer
                    && (dist_seg_seg(s, e, t.a, t.b) - (w + t.width) / 2.0 < cl
                        || dist_pt_seg(t.b, s, e) - (end_w(t) + w) / 2.0 < cl
                        || (neck && dist_pt_seg(e, t.a, t.b) - (cw + t.width) / 2.0 < cl)
                        || (neck && e.dist(t.b) - (cw + end_w(t)) / 2.0 < cl))
            });
            if clear(b, &copper, a.net, layer, (s, e), w) && (!neck || clear(b, &copper, a.net, layer, (e, e), cw)) && !near_stub {
                out.push(Track { a: s, b: e, width: w, layer, net: a.net, locked: true });
                break;
            }
        }
    }
    out
}

/// What `straighten` did, as a line to tell; nothing when there was nothing to do.
pub fn axial_line((done, left): (usize, usize)) -> Option<String> {
    (done + left > 0).then(|| format!("  axial      {done} track(s) laid again to leave their pad from its middle along its length; {left} could not be, for want of room (pcbcraft entries BOARD names them all)"))
}
