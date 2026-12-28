// SPDX-License-Identifier: Apache-2.0
//! Tracks widened where they lie. A net may lie narrower than its class asks (routed by an older
//! version, by hand, or at `--width`). Here each stretch of such a track grows towards its class's
//! width as far as it keeps its clearance: the run is wide, and only the piece by a small pad or
//! through a narrow pass stays narrow, a neck.
//!
//! - `widen`: the tracks of the nets named, cut into short pieces, each grown step by step with
//!   the others, so that two runs side by side share the room between them.
//! - `necks`: how much of the board's copper is narrower than its class's width, and in how
//!   many stretches.

use crate::board::{AbsPad, Board, PadKind, Track};
use crate::geom::{dist_pt_seg, dist_seg_seg, Pt};

pub struct Params {
    /// The longest piece a track is cut into, mm: a neck is no longer than this past what
    /// holds it narrow.
    pub piece: f64,
    /// The step a piece grows by in a round, mm.
    pub step: f64,
    /// The width to grow to, in place of each net's class width.
    pub to: Option<f64>,
}

impl Default for Params {
    fn default() -> Self {
        Params { piece: 1.0, step: 0.05, to: None }
    }
}

#[derive(Default, Debug, Clone, PartialEq)]
pub struct Report {
    /// Nets with a track that grew.
    pub nets: usize,
    /// Of the tracks asked of, mm now at the width asked, mm wider than they were but not that
    /// wide, and mm as they were.
    pub full_mm: f64,
    pub wider_mm: f64,
    pub kept_mm: f64,
}

struct Piece {
    a: Pt,
    b: Pt,
    w: f64,
    layer: usize,
    net: usize,
    /// The width it grows to; its own when it is not asked of.
    target: f64,
    /// The track it is a piece of.
    src: usize,
    done: bool,
    bb: (f64, f64, f64, f64),
}

fn bb_of(a: Pt, b: Pt) -> (f64, f64, f64, f64) {
    (a.x.min(b.x), a.x.max(b.x), a.y.min(b.y), a.y.max(b.y))
}

fn apart(p: &(f64, f64, f64, f64), q: &(f64, f64, f64, f64), by: f64) -> bool {
    p.0 - q.1 > by || q.0 - p.1 > by || p.2 - q.3 > by || q.2 - p.3 > by
}

/// The width of the net's class, or the one asked.
fn wanted(b: &Board, net: usize, p: &Params) -> f64 {
    p.to.unwrap_or_else(|| b.class_of(net).track_width)
}

/// Widen the tracks of `nets` towards their class's width where they keep clear of the copper of
/// other nets, the board's edge and the keep-outs. Locked tracks stay as they are. A piece that
/// lies on a pad of its own net narrower than the width grows to the pad's width only.
pub fn widen(b: &mut Board, nets: &[usize], p: &Params) -> Report {
    let nl = b.layers.len();
    let pads = b.abs_pads();
    let pad_bb: Vec<(f64, f64, f64, f64)> = pads.iter().map(|a| { let x = a.shape.aabb(); (x.lo.x, x.hi.x, x.lo.y, x.hi.y) }).collect();
    let on_layer = |a: &AbsPad, l: usize| a.kind != PadKind::Smd || a.layers & (1 << l) != 0;
    let mut pieces: Vec<Piece> = Vec::new();
    for (i, t) in b.tracks.iter().enumerate() {
        let len = t.a.dist(t.b);
        let want = wanted(b, t.net, p);
        let asked = nets.contains(&t.net) && !t.locked && t.layer < nl && len > 1e-6 && want > t.width + 1e-6;
        let n = if asked { (len / p.piece.max(0.1)).ceil().max(1.0) as usize } else { 1 };
        for k in 0..n {
            let (a, c) = (t.a + (t.b - t.a) * (k as f64 / n as f64), t.a + (t.b - t.a) * ((k + 1) as f64 / n as f64));
            let mut target = if asked { want } else { t.width };
            if asked {
                // On a pad of its own narrower than the width: as wide as the pad, no wider.
                for (ap, bx) in pads.iter().zip(&pad_bb) {
                    if ap.net == t.net && on_layer(ap, t.layer) && !apart(&bb_of(a, c), bx, 0.0) && ap.shape.dist_seg(a, c) <= 1e-6 {
                        target = target.min((2.0 * ap.shape.hx.min(ap.shape.hy)).max(t.width));
                    }
                }
            }
            pieces.push(Piece { a, b: c, w: t.width, layer: t.layer, net: t.net, target, src: i, done: !asked || target <= t.width + 1e-6, bb: bb_of(a, c) });
        }
    }
    let keepouts: Vec<crate::board::Keepout> = b.abs_keepouts().into_iter().filter(|k| k.no_tracks && k.poly.len() > 2).collect();
    // The room kept to another net's copper: the clearance, and where two classes wish to stand
    // apart, that distance. A track already nearer than the wish stays as narrow as it is.
    let mut rooms: std::collections::HashMap<(usize, usize), f64> = std::collections::HashMap::new();
    let nets_seen: Vec<usize> = {
        let mut v: Vec<usize> = pieces.iter().map(|q| q.net).chain(pads.iter().map(|a| a.net)).chain(b.vias.iter().map(|v| v.net)).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let asked_nets: Vec<usize> = nets_seen.iter().cloned().filter(|n| pieces.iter().any(|q| q.net == *n && !q.done)).collect();
    for &x in &asked_nets {
        for &y in &nets_seen {
            rooms.insert((x, y), b.pair_clearance(x, y).max(b.wish(x, y).unwrap_or(0.0)));
        }
    }
    let room = |x: usize, y: usize| rooms.get(&(x, y)).copied().unwrap_or_else(|| b.pair_clearance(x, y));
    let clear = |pieces: &[Piece], i: usize, w: f64| -> bool {
        let x = &pieces[i];
        let reach = w / 2.0 + 3.0;
        pieces.iter().enumerate().all(|(j, q)| j == i || q.net == x.net || q.layer != x.layer || apart(&x.bb, &q.bb, reach) || dist_seg_seg(x.a, x.b, q.a, q.b) - (w + q.w) / 2.0 >= room(x.net, q.net) - 1e-6)
            && pads.iter().zip(&pad_bb).all(|(ap, bx)| ap.net == x.net || !on_layer(ap, x.layer) || apart(&x.bb, bx, reach) || ap.shape.dist_seg(x.a, x.b) - w / 2.0 >= room(x.net, ap.net).max(b.pad_gap(x.net, ap)) - 1e-6)
            && b.vias.iter().all(|v| v.net == x.net || v.layer_mask(nl) & (1 << x.layer) == 0 || dist_pt_seg(v.pos, x.a, x.b) - (w + v.dia) / 2.0 >= room(x.net, v.net).max(b.hole_room(v)) - 1e-6)
            && b.edges.iter().all(|e| dist_seg_seg(x.a, x.b, e.0, e.1) - w / 2.0 >= b.rules.edge_clearance - 1e-6)
            && !keepouts.iter().filter(|k| k.layers & (1 << x.layer) != 0).any(|k| {
                crate::geom::point_in_poly(x.a, &k.poly) || crate::geom::point_in_poly(x.b, &k.poly) || (0..k.poly.len()).any(|n| dist_seg_seg(x.a, x.b, k.poly[n], k.poly[(n + 1) % k.poly.len()]) < w / 2.0 - 1e-9)
            })
    };
    // Round by round, every piece a step: two runs side by side grow together and share the room.
    loop {
        let mut grew = false;
        for i in 0..pieces.len() {
            if pieces[i].done {
                continue;
            }
            let w = (pieces[i].w + p.step.max(0.01)).min(pieces[i].target);
            if clear(&pieces, i, w) {
                pieces[i].w = w;
                grew = true;
            } else {
                pieces[i].done = true;
            }
            if pieces[i].w >= pieces[i].target - 1e-9 {
                pieces[i].done = true;
            }
        }
        if !grew {
            break;
        }
    }
    // The tracks again: the pieces of each that came to one width are one track.
    let mut rep = Report::default();
    let mut grown: Vec<usize> = Vec::new();
    let mut out: Vec<Track> = Vec::with_capacity(b.tracks.len());
    let mut i = 0;
    while i < pieces.len() {
        let src = pieces[i].src;
        let t = b.tracks[src].clone();
        let mut j = i;
        while j < pieces.len() && pieces[j].src == src {
            let mut k = j;
            while k + 1 < pieces.len() && pieces[k + 1].src == src && (pieces[k + 1].w - pieces[j].w).abs() < 1e-9 {
                k += 1;
            }
            let (a, c, w) = (pieces[j].a, pieces[k].b, pieces[j].w);
            if nets.contains(&t.net) && !t.locked && wanted(b, t.net, p) > t.width + 1e-6 {
                let len = a.dist(c);
                if w >= wanted(b, t.net, p) - 1e-9 {
                    rep.full_mm += len;
                } else if w > t.width + 1e-9 {
                    rep.wider_mm += len;
                } else {
                    rep.kept_mm += len;
                }
                if w > t.width + 1e-9 && !grown.contains(&t.net) {
                    grown.push(t.net);
                }
            }
            out.push(Track { a, b: c, width: w, ..t.clone() });
            j = k + 1;
        }
        i = j;
    }
    rep.nets = grown.len();
    b.tracks = out;
    rep
}

/// How much of the copper is narrower than its net's class asks.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Necks {
    /// Stretches of track narrower than the class's width: pieces joined end to end count once.
    pub stretches: usize,
    pub nets: usize,
    pub narrow_mm: f64,
    /// The length of all the tracks of the nets that have a narrow stretch.
    pub of_mm: f64,
    /// By net class, those with a narrow stretch: its name, mm narrower than its width, mm of all
    /// its tracks.
    pub by_class: Vec<(String, f64, f64)>,
}

pub fn necks(b: &Board) -> Necks {
    let narrow: Vec<usize> = (0..b.tracks.len()).filter(|&i| b.tracks[i].width < b.class_of(b.tracks[i].net).track_width - 1e-6).collect();
    let mut n = Necks::default();
    if narrow.is_empty() {
        return n;
    }
    // Narrow pieces of a net that share an end on a layer are one stretch.
    let key = |p: Pt, t: &Track| ((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64, t.layer, t.net);
    let mut at: std::collections::HashMap<(i64, i64, usize, usize), usize> = std::collections::HashMap::new();
    let mut uf: Vec<usize> = (0..narrow.len()).collect();
    fn root(uf: &mut [usize], mut i: usize) -> usize {
        while uf[i] != i {
            uf[i] = uf[uf[i]];
            i = uf[i];
        }
        i
    }
    for (k, &i) in narrow.iter().enumerate() {
        let t = &b.tracks[i];
        n.narrow_mm += t.a.dist(t.b);
        for e in [t.a, t.b] {
            match at.get(&key(e, t)) {
                Some(&o) => {
                    let (x, y) = (root(&mut uf, k), root(&mut uf, o));
                    uf[x] = y;
                }
                None => {
                    at.insert(key(e, t), k);
                }
            }
        }
    }
    n.stretches = (0..narrow.len()).filter(|&k| root(&mut uf, k) == k).count();
    let mut nets: Vec<usize> = narrow.iter().map(|&i| b.tracks[i].net).collect();
    nets.sort_unstable();
    nets.dedup();
    n.nets = nets.len();
    let mut of: std::collections::BTreeMap<String, (f64, f64)> = std::collections::BTreeMap::new();
    for t in &b.tracks {
        let c = b.class_of(t.net);
        let e = of.entry(c.name).or_default();
        let len = t.a.dist(t.b);
        e.1 += len;
        if t.width < c.track_width - 1e-6 {
            e.0 += len;
        }
    }
    n.by_class = of.into_iter().filter(|(_, v)| v.0 > 0.0).map(|(k, v)| (k, v.0, v.1)).collect();
    n.of_mm = b.tracks.iter().filter(|t| nets.contains(&t.net)).map(|t| t.a.dist(t.b)).sum();
    n
}
