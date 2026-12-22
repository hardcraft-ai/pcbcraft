// SPDX-License-Identifier: Apache-2.0
//! Is this place free: one check of a piece of new copper against what the board has. Tracks,
//! vias and pads of other nets at the clearance of the two nets, a drilled hole at the board's
//! hole clearance, the board's edge, and the keep-outs of the board, of its parts and of the run
//! (a fence). A quick check for choosing among candidates; `drc::check` stays the judge.

use crate::board::{AbsPad, Board, Keepout, PadKind};
use crate::geom::{dist_pt_seg, dist_seg_seg, point_in_poly, Pt};

/// A piece of new copper.
#[derive(Clone, Copy, Debug)]
pub enum Piece {
    /// A track from `a` to `b`.
    Seg { a: Pt, b: Pt, width: f64, layer: usize },
    /// A round piece of copper `r` in radius on `layers`: a point a track is to pass through, a
    /// track's end.
    Disc { at: Pt, r: f64, layers: u32 },
    /// A through via: its copper on every layer, and its hole.
    Via { at: Pt, dia: f64, drill: f64 },
}

/// A thing the new copper comes too near.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// Of the board's tracks, vias, and of [`Around::pads`].
    Track(usize),
    Via(usize),
    Pad(usize),
    Edge,
    Keepout,
}

/// What new copper keeps clear of, gathered once from a board. The pads and keep-outs are taken
/// when it is made; the tracks and vias are read from the board each check is given, so that one
/// `Around` serves while the run moves copper about.
pub struct Around {
    pads: Vec<AbsPad>,
    /// Keep-outs for tracks, and for vias: outline and layers.
    no_tracks: Vec<(Vec<Pt>, u32)>,
    no_vias: Vec<(Vec<Pt>, u32)>,
    lo: Pt,
    hi: Pt,
    /// Added to every clearance: a little more keeps off, a little less lets the file's rounding
    /// through.
    margin: f64,
    /// Nets whose copper is not in the way, besides the net of the new copper.
    ignored: Vec<usize>,
    /// Nets whose tracks and vias give way (routed again after), their pads not: a pad stays.
    yielding: Vec<usize>,
    /// The new copper's own net is in the way too: touching it would make a second way round.
    own_counts: bool,
}

impl Around {
    /// Everything on `board`, a micrometre's rounding let through.
    pub fn new(board: &Board) -> Around {
        let mut no_tracks: Vec<(Vec<Pt>, u32)> = board.keepouts.iter().filter(|k| k.no_tracks).map(|k| (k.poly.clone(), k.layers)).collect();
        let mut no_vias: Vec<(Vec<Pt>, u32)> = board.keepouts.iter().filter(|k| k.no_vias).map(|k| (k.poly.clone(), k.layers)).collect();
        for part in &board.parts {
            let abs = |k: &Keepout| (k.poly.iter().map(|&p| part.to_abs(p)).collect::<Vec<Pt>>(), k.layers);
            no_tracks.extend(part.keepouts.iter().filter(|k| k.no_tracks).map(abs));
            no_vias.extend(part.keepouts.iter().filter(|k| k.no_vias).map(abs));
        }
        let bb = board.bbox();
        Around { pads: board.abs_pads(), no_tracks, no_vias, lo: bb.lo, hi: bb.hi, margin: -1e-6, ignored: Vec::new(), yielding: Vec::new(), own_counts: false }
    }

    /// And the keep-outs of the run: an --avoid box, a strip held for a corridor.
    pub fn fence(mut self, fence: &[Keepout]) -> Around {
        self.no_tracks.extend(fence.iter().filter(|k| k.no_tracks).map(|k| (k.poly.clone(), k.layers)));
        self.no_vias.extend(fence.iter().filter(|k| k.no_vias).map(|k| (k.poly.clone(), k.layers)));
        self
    }

    pub fn margin(mut self, margin: f64) -> Around {
        self.margin = margin;
        self
    }

    /// The copper of these nets is not in the way either: the other line of a pair.
    pub fn ignoring(mut self, nets: &[usize]) -> Around {
        self.ignored.extend_from_slice(nets);
        self
    }

    /// The tracks and vias of these nets give way; their pads are still in the way.
    pub fn yielding(mut self, nets: &[usize]) -> Around {
        self.yielding.extend_from_slice(nets);
        self
    }

    /// The new copper's own net is in the way too.
    pub fn own_counts(mut self) -> Around {
        self.own_counts = true;
        self
    }

    /// The board's pads, as [`Hit::Pad`] counts them.
    pub fn pads(&self) -> &[AbsPad] {
        &self.pads
    }

    /// May `piece` of `net` stand there?
    pub fn free(&self, b: &Board, piece: Piece, net: usize) -> bool {
        !self.each(b, piece, net, None, &mut |_| true)
    }

    /// [`Around::free`], the board's track `host` not counted: the one the piece is cut from.
    pub fn free_beside(&self, b: &Board, piece: Piece, net: usize, host: usize) -> bool {
        !self.each(b, piece, net, Some(host), &mut |_| true)
    }

    /// Everything `piece` comes too near, in the order tracks, vias, pads, then the edge and the
    /// keep-outs.
    pub fn hits(&self, b: &Board, piece: Piece, net: usize) -> Vec<Hit> {
        let mut out = Vec::new();
        self.each(b, piece, net, None, &mut |h| {
            out.push(h);
            false
        });
        out
    }

    /// Calls `f` with each thing `piece` comes too near, until `f` says enough; whether it did.
    fn each(&self, b: &Board, piece: Piece, net: usize, host: Option<usize>, f: &mut dyn FnMut(Hit) -> bool) -> bool {
        let nl = b.layers.len();
        let (a, z, half, layers, own_ring, keepouts) = match piece {
            Piece::Seg { a, b: z, width, layer } => (a, z, width / 2.0, 1u32 << layer, None, &self.no_tracks),
            Piece::Disc { at, r, layers } => (at, at, r, layers, None, &self.no_tracks),
            Piece::Via { at, dia, drill } => (at, at, dia / 2.0, b.all_layers(), Some((dia - drill) / 2.0), &self.no_vias),
        };
        let m = self.margin;
        let counts = |other: usize| if other == net { self.own_counts } else { !self.ignored.contains(&other) };
        let laid_counts = |other: usize| counts(other) && !self.yielding.contains(&other);
        let cl = |other: usize| b.pair_clearance(net, other) + m;
        // A drilled hole wants the board's hole clearance to its edge, as the check counts it:
        // past the ring round it, what is left of that.
        let by_hole = |ring: f64| (b.rules.hole_clearance - ring).max(0.0) + m;
        let own_hole = own_ring.map_or(f64::NEG_INFINITY, by_hole);
        let (lo, hi) = (Pt::new(a.x.min(z.x), a.y.min(z.y)), Pt::new(a.x.max(z.x), a.y.max(z.y)));
        // Wholly farther than `r` from the piece's box along either axis.
        let far = |p: Pt, q: Pt, r: f64| p.x.max(q.x) < lo.x - r || p.x.min(q.x) > hi.x + r || p.y.max(q.y) < lo.y - r || p.y.min(q.y) > hi.y + r;
        for (i, t) in b.tracks.iter().enumerate() {
            if host == Some(i) || layers & (1 << t.layer) == 0 || !laid_counts(t.net) {
                continue;
            }
            let reach = half + t.width / 2.0 + cl(t.net).max(own_hole);
            if !far(t.a, t.b, reach) && dist_seg_seg(a, z, t.a, t.b) < reach && f(Hit::Track(i)) {
                return true;
            }
        }
        for (i, v) in b.vias.iter().enumerate() {
            if v.layer_mask(nl) & layers == 0 || !laid_counts(v.net) {
                continue;
            }
            let reach = half + v.dia / 2.0 + cl(v.net).max(by_hole((v.dia - v.drill) / 2.0)).max(own_hole);
            if !far(v.pos, v.pos, reach) && dist_pt_seg(v.pos, a, z) < reach && f(Hit::Via(i)) {
                return true;
            }
        }
        for (i, pad) in self.pads.iter().enumerate() {
            let hole = pad.kind != PadKind::Smd;
            if (!hole && pad.layers & layers == 0) || !counts(pad.net) {
                continue;
            }
            let keep = match pad.kind {
                PadKind::NpThru => cl(pad.net).max(b.rules.hole_clearance),
                PadKind::Thru if pad.drill > 0.0 => cl(pad.net).max(by_hole(pad.ring)),
                _ => cl(pad.net),
            }
            .max(own_hole);
            let reach = half + keep;
            if !far(pad.shape.c, pad.shape.c, reach + pad.shape.hx.hypot(pad.shape.hy)) && pad.shape.dist_seg(a, z) < reach && f(Hit::Pad(i)) {
                return true;
            }
        }
        let edge = b.rules.edge_clearance.max(0.0);
        let outside = [a, z].iter().any(|p| p.x < self.lo.x + edge || p.x > self.hi.x - edge || p.y < self.lo.y + edge || p.y > self.hi.y - edge);
        if (outside || b.edges.iter().any(|e| dist_seg_seg(a, z, e.0, e.1) < half + edge)) && f(Hit::Edge) {
            return true;
        }
        for (poly, on) in keepouts {
            if on & layers != 0 && poly.len() >= 3 {
                let cuts = (0..poly.len()).any(|i| dist_seg_seg(a, z, poly[i], poly[(i + 1) % poly.len()]) < half);
                if (cuts || point_in_poly(a, poly) || point_in_poly(z, poly)) && f(Hit::Keepout) {
                    return true;
                }
            }
        }
        false
    }
}
