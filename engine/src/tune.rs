// SPDX-License-Identifier: Apache-2.0
//! Lengths that must agree: the two tracks of a pair, the nets of a bundle clocked together.
//!
//! After routing, the shorter nets of a match are made as long as the longest by folding part
//! of a straight run into a meander: bumps to one side with cut corners, their legs evenly
//! apart. A bump is laid only where all of it keeps the clearance to everything else, so the
//! board is as legal after as before. Where there is no room the net stays short, and says so.

use crate::board::{Board, PadKind, Track};
use crate::classes::Match;
use crate::geom::{dist_pt_seg, dist_seg_seg, point_in_poly, Pt};
use crate::maker::Stackup;

#[derive(Clone, Debug)]
pub struct TuneParams {
    /// How far a bump may stand out from the track, mm.
    pub amplitude: f64,
    /// Distance between the legs of the meander, centre to centre, in track widths.
    pub spacing: f64,
}

impl Default for TuneParams {
    fn default() -> TuneParams {
        TuneParams { amplitude: 1.0, spacing: 3.0 }
    }
}

/// What became of one match.
#[derive(Clone, Debug)]
pub struct Tuned {
    pub nets: Vec<String>,
    pub within: f64,
    /// Length of each net before and after, mm.
    pub before: Vec<f64>,
    pub after: Vec<f64>,
    /// Bumps laid.
    pub bumps: usize,
    /// A net named in the match that the board does not have, or that has no track.
    pub missing: Vec<String>,
}

impl Tuned {
    pub fn spread(&self) -> f64 {
        self.after.iter().cloned().fold(0.0, f64::max) - self.after.iter().cloned().fold(f64::INFINITY, f64::min)
    }

    pub fn ok(&self) -> bool {
        self.missing.is_empty() && self.spread() <= self.within + 1e-6
    }
}

/// Routed length of a net: its tracks, and through every via the height between the layers its
/// tracks meet there. Without a build-up the vias count as nothing.
pub fn length(board: &Board, net: usize, stack: Option<&Stackup>) -> f64 {
    let tracks: Vec<&Track> = board.tracks.iter().filter(|t| t.net == net).collect();
    let mut sum: f64 = tracks.iter().map(|t| t.a.dist(t.b)).sum();
    let Some(st) = stack else { return sum };
    let copper: Vec<usize> = (0..st.layers.len()).filter(|&i| st.layers[i].kind == "copper").collect();
    if copper.len() != board.layers.len() {
        return sum;
    }
    for v in board.vias.iter().filter(|v| v.net == net) {
        let on: Vec<usize> = tracks.iter().filter(|t| t.a.dist(v.pos) < v.dia / 2.0 || t.b.dist(v.pos) < v.dia / 2.0).map(|t| t.layer).collect();
        if let (Some(&lo), Some(&hi)) = (on.iter().min(), on.iter().max()) {
            if hi > lo {
                // From the middle of one copper layer to the middle of the other.
                let between: f64 = st.layers[copper[lo] + 1..copper[hi]].iter().map(|l| l.thickness).sum();
                sum += between + (st.layers[copper[lo]].thickness + st.layers[copper[hi]].thickness) / 2.0;
            }
        }
    }
    sum
}

/// One bump on a track: the points of its outline, from the track and back to it.
/// `along` and `out` are unit vectors, `w` the distance between its legs, `c` the cut of its
/// corners, `a` how far it stands out.
fn bump(from: Pt, along: Pt, out: Pt, w: f64, c: f64, a: f64) -> [Pt; 8] {
    let at = |x: f64, y: f64| from + along * x + out * y;
    [at(0.0, 0.0), at(c, c), at(c, a - c), at(2.0 * c, a), at(w, a), at(w + c, a - c), at(w + c, c), at(w + 2.0 * c, 0.0)]
}

/// What a bump adds to the length of the track it is on.
fn added(a: f64, c: f64) -> f64 {
    2.0 * a - c * (8.0 - 4.0 * std::f64::consts::SQRT_2)
}

/// Everything a new piece of track must keep clear of.
struct Around<'a> {
    board: &'a Board,
    pads: Vec<crate::board::AbsPad>,
    /// Keep-out outlines for tracks, on the board, with their layers.
    keepouts: Vec<(Vec<Pt>, u32)>,
    lo: Pt,
    hi: Pt,
}

impl Around<'_> {
    fn new(board: &Board) -> Around<'_> {
        let mut keepouts: Vec<(Vec<Pt>, u32)> = board.keepouts.iter().filter(|k| k.no_tracks).map(|k| (k.poly.clone(), k.layers)).collect();
        for part in &board.parts {
            keepouts.extend(part.keepouts.iter().filter(|k| k.no_tracks).map(|k| (k.poly.iter().map(|&p| part.to_abs(p)).collect(), k.layers)));
        }
        let bb = board.bbox();
        Around { board, pads: board.abs_pads(), keepouts, lo: bb.lo, hi: bb.hi }
    }

    /// May a piece of track of this net lie from `a` to `b`? `host` is the track it is cut
    /// from, `laid` what the same run has laid already.
    fn clear(&self, a: Pt, b: Pt, width: f64, layer: usize, net: usize, host: usize, tracks: &[Track], laid: &[(Pt, Pt)]) -> bool {
        let b0 = self.board;
        let cl = |other: usize| b0.class_of(net).clearance.max(b0.class_of(other).clearance) + 1e-4;
        let edge = b0.rules.edge_clearance.max(0.0);
        for p in [a, b] {
            if p.x < self.lo.x + edge || p.x > self.hi.x - edge || p.y < self.lo.y + edge || p.y > self.hi.y - edge {
                return false;
            }
        }
        if b0.edges.iter().any(|e| dist_seg_seg(a, b, e.0, e.1) < width / 2.0 + edge) {
            return false;
        }
        for (i, t) in tracks.iter().enumerate() {
            if i == host || t.layer != layer {
                continue;
            }
            // Its own net's other tracks too: touching one would be a second way round.
            if dist_seg_seg(a, b, t.a, t.b) < width / 2.0 + t.width / 2.0 + cl(t.net) {
                return false;
            }
        }
        // Bumps laid before this one, further along the same net.
        if laid.iter().any(|&(p, q)| dist_seg_seg(a, b, p, q) < 2.0 * width) {
            return false;
        }
        if b0.vias.iter().any(|v| dist_pt_seg(v.pos, a, b) < width / 2.0 + v.dia / 2.0 + cl(v.net)) {
            return false;
        }
        for pad in &self.pads {
            let hole = pad.kind != PadKind::Smd;
            if !hole && pad.layers & (1 << layer) == 0 {
                continue;
            }
            let keep = if pad.kind == PadKind::NpThru { cl(pad.net).max(b0.rules.hole_clearance) } else { cl(pad.net) };
            if pad.shape.dist_seg(a, b) < width / 2.0 + keep {
                return false;
            }
        }
        for (poly, layers) in &self.keepouts {
            if layers & (1 << layer) != 0 && poly.len() >= 3 {
                let cuts = (0..poly.len()).any(|i| dist_seg_seg(a, b, poly[i], poly[(i + 1) % poly.len()]) < width / 2.0);
                if cuts || point_in_poly(a, poly) || point_in_poly(b, poly) {
                    return false;
                }
            }
        }
        true
    }
}

/// Make `net` longer by `want` mm with bumps on its straight runs. Returns what was added and
/// the number of bumps.
fn lengthen(board: &mut Board, net: usize, want: f64, p: &TuneParams) -> (f64, usize) {
    let mut gained = 0.0;
    let mut bumps = 0;
    // Longest runs first: a meander wants room, and one long one looks better than many short.
    let mut order: Vec<usize> = (0..board.tracks.len()).filter(|&i| board.tracks[i].net == net).collect();
    order.sort_by(|&x, &y| {
        let len = |i: usize| board.tracks[i].a.dist(board.tracks[i].b);
        len(y).total_cmp(&len(x)).then(x.cmp(&y))
    });
    let mut cut: Vec<(usize, Vec<Pt>)> = Vec::new(); // (track, the points it now runs through)
    let mut laid: Vec<(Pt, Pt)> = Vec::new();
    let around = Around::new(board);
    for &ti in &order {
        let left = want - gained;
        if left < 0.05 {
            break;
        }
        let t = board.tracks[ti].clone();
        let w = (p.spacing * t.width).max(t.width + board.class_of(net).clearance);
        let (c, period) = (w / 3.0, 2.0 * w);
        let run = t.a.dist(t.b);
        let margin = c.max(t.width);
        if run < w + 2.0 * c + 2.0 * margin {
            continue;
        }
        let cut_k = 8.0 - 4.0 * std::f64::consts::SQRT_2;
        // The plan: bumps of one height, as few as the height allowed gives, each as high as
        // it takes to add up.
        let room = ((run - 2.0 * margin - (w + 2.0 * c)) / period).floor() as usize + 1;
        let most = added(p.amplitude.max(2.0 * c + 0.05), c);
        let even = (left / ((left / most).ceil().clamp(1.0, room as f64))).min(most);
        let along = (t.b - t.a) * (1.0 / run);
        let mut best: (f64, usize, Vec<Pt>) = (0.0, 0, Vec::new());
        for side in [1.0, -1.0] {
            let out = Pt::new(-along.y, along.x) * side;
            let mut pts = vec![t.a];
            let (mut s, mut placed, mut got) = (margin, 0, 0.0);
            let mut behind = false;
            while left - got > 0.05 && s + w + 2.0 * c + margin <= run + 1e-9 {
                // What this bump should add: its even share, or after a bump that had to
                // stay low as much as is allowed.
                let aim = (left - got).min(if behind { most } else { even });
                // Heights to try, the wanted one first. A small remainder gets a low bump
                // with its corners cut to a point.
                let mut tries: Vec<(f64, f64)> = Vec::new(); // (height, cut)
                let a = (aim + c * cut_k) / 2.0;
                if a >= 2.0 * c {
                    tries.extend([1.0, 0.8, 0.6, 0.45].iter().map(|f| (a * f, c)).filter(|(a, c)| *a >= 2.0 * c + 0.02));
                } else {
                    let small = aim / (4.0 * std::f64::consts::SQRT_2 - 4.0);
                    if small >= 0.03 {
                        tries.push((2.0 * small, small));
                    }
                }
                let fits = tries.iter().find(|(a, c)| bump(t.a + along * s, along, out, w, *c, *a).windows(2).all(|q| around.clear(q[0], q[1], t.width, t.layer, net, ti, &board.tracks, &laid)));
                match fits {
                    Some(&(a, c)) => {
                        pts.extend(bump(t.a + along * s, along, out, w, c, a));
                        got += added(a, c);
                        behind |= added(a, c) < aim - 1e-6;
                        placed += 1;
                        s += period;
                    }
                    None => {
                        behind = true;
                        s += w / 2.0;
                    }
                }
            }
            pts.push(t.b);
            if got > best.0 {
                best = (got, placed, pts);
            }
        }
        if best.1 > 0 {
            gained += best.0;
            bumps += best.1;
            laid.extend(best.2.windows(2).map(|q| (q[0], q[1])));
            cut.push((ti, best.2));
        }
    }
    drop(around);
    // The cut tracks are replaced by their pieces.
    for (ti, pts) in cut {
        let t = board.tracks[ti].clone();
        let mut pieces = pts.windows(2).filter(|q| q[0].dist(q[1]) > 1e-6).map(|q| Track { a: q[0], b: q[1], ..t.clone() });
        if let Some(first) = pieces.next() {
            board.tracks[ti] = first;
        }
        board.tracks.extend(pieces);
    }
    (gained, bumps)
}

/// Bring the nets of every match to the length of its longest.
pub fn tune(board: &mut Board, matches: &[Match], stack: Option<&Stackup>, p: &TuneParams) -> Vec<Tuned> {
    let mut out = Vec::new();
    for m in matches {
        let ids: Vec<Option<usize>> = m.nets.iter().map(|n| board.nets.iter().position(|x| x == n).filter(|&i| board.tracks.iter().any(|t| t.net == i))).collect();
        let missing: Vec<String> = m.nets.iter().zip(&ids).filter(|(_, i)| i.is_none()).map(|(n, _)| n.clone()).collect();
        let nets: Vec<usize> = ids.into_iter().flatten().collect();
        let before: Vec<f64> = nets.iter().map(|&i| length(board, i, stack)).collect();
        let mut bumps = 0;
        if missing.is_empty() {
            let longest = before.iter().cloned().fold(0.0, f64::max);
            for (&i, &len) in nets.iter().zip(&before) {
                if longest - len <= 1e-9 {
                    continue;
                }
                // More than once: what one pass could not place whole, the next adds on other
                // runs, or on the pieces between the bumps.
                for _ in 0..3 {
                    let short = longest - length(board, i, stack);
                    if short <= (m.within / 4.0).max(0.05) {
                        break;
                    }
                    let (gained, n) = lengthen(board, i, short, p);
                    bumps += n;
                    if gained <= 0.0 {
                        break;
                    }
                }
            }
        }
        let after: Vec<f64> = nets.iter().map(|&i| length(board, i, stack)).collect();
        out.push(Tuned { nets: m.nets.clone(), within: m.within, before, after, bumps, missing });
    }
    out
}
