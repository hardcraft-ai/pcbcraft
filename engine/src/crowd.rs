// SPDX-License-Identifier: Apache-2.0
//! How crowded a placement will be to route, before any track is there. The length of the airwires
//! alone does not tell: on 165 boards placed twice, by a person and on the GPU, the shorter one
//! routed better only as often as chance would have it (47 %). What told best (74 %) was how many
//! wires want through where the pins stand thick (PCB-511).

use crate::board::{Board, NO_NET};
use crate::geom::Pt;

/// The squares the board is counted in (mm), and how many of them each way are taken together.
const SQUARE: f64 = 1.0;
const TOGETHER: usize = 5;
/// The room one track takes across (mm): a track and the space beside it.
const LANE: f64 = 0.4;

/// The figure: over every spot of the board, the share of the signal layers the wires will want
/// there times the pins per mm² there, summed. Each airwire spreads its length evenly over the box
/// round its ends; nets a plane or a zone carries want no way. Less is better, and only figures of
/// one and the same board can be compared.
pub fn crowd(board: &Board) -> f64 {
    let bb = if board.edges.is_empty() {
        board.parts.iter().fold(crate::geom::Aabb::empty(), |mut b, p| {
            let a = p.abs_body();
            b.add(a.lo);
            b.add(a.hi);
            b
        })
    } else {
        board.bbox()
    };
    if bb.is_empty() || bb.w() <= 0.0 || bb.h() <= 0.0 {
        return 0.0;
    }
    let sq = (bb.w().max(bb.h()) / 300.0).max(SQUARE);
    let (nx, ny) = ((bb.w() / sq).ceil().max(1.0) as usize, (bb.h() / sq).ceil().max(1.0) as usize);
    let mut carried = board.zone_nets();
    carried.extend((0..board.nets.len()).filter(|&n| board.plane_layers(n) != 0));
    let mut pins = vec![0.0f64; nx * ny];
    let mut of: Vec<Vec<Pt>> = vec![Vec::new(); board.nets.len()];
    for p in &board.parts {
        for d in &p.pads {
            let q = p.to_abs(d.pos);
            let (ix, iy) = (((q.x - bb.lo.x) / sq).floor(), ((q.y - bb.lo.y) / sq).floor());
            if ix >= 0.0 && iy >= 0.0 && (ix as usize) < nx && (iy as usize) < ny {
                pins[iy as usize * nx + ix as usize] += 1.0 / (sq * sq);
            }
            if d.net != NO_NET && !carried.contains(&d.net) {
                of[d.net].push(q);
            }
        }
    }
    let planes = (0..board.layers.len()).filter(|l| (0..board.nets.len()).any(|n| board.plane_layers(n) >> l & 1 == 1)).count();
    let lanes = (board.layers.len() - planes.min(board.layers.len())).max(1) as f64;
    let mut want = vec![0.0f64; nx * ny];
    let mut lay = |a: Pt, b: Pt| {
        let len = (a.x - b.x).abs() + (a.y - b.y).abs();
        let cell = |v: f64, o: f64, n: usize| (((v - o) / sq).floor().max(0.0) as usize).min(n - 1);
        let (x0, x1) = (cell(a.x.min(b.x), bb.lo.x, nx), cell(a.x.max(b.x), bb.lo.x, nx));
        let (y0, y1) = (cell(a.y.min(b.y), bb.lo.y, ny), cell(a.y.max(b.y), bb.lo.y, ny));
        let each = len * LANE / (((x1 - x0 + 1) * (y1 - y0 + 1)) as f64 * sq * sq * lanes);
        for y in y0..=y1 {
            for w in &mut want[y * nx + x0..=y * nx + x1] {
                *w += each;
            }
        }
    };
    for net in of.iter().filter(|n| n.len() > 1) {
        // The net's shortest tree, from its first pin outward.
        let far = |a: Pt, b: Pt| (a.x - b.x).abs() + (a.y - b.y).abs();
        let mut d: Vec<(f64, usize)> = net.iter().map(|q| (far(*q, net[0]), 0)).collect();
        let mut out: Vec<usize> = (1..net.len()).collect();
        while let Some(k) = (0..out.len()).min_by(|a, b| d[out[*a]].0.total_cmp(&d[out[*b]].0)) {
            let i = out.swap_remove(k);
            lay(net[i], net[d[i].1]);
            for &j in &out {
                let e = far(net[i], net[j]);
                if e < d[j].0 {
                    d[j] = (e, i);
                }
            }
        }
    }
    let (want, pins) = (smooth(&want, nx, ny), smooth(&pins, nx, ny));
    want.iter().zip(&pins).map(|(w, p)| w * p).sum::<f64>() * sq * sq
}

/// The new placement may be this many times as crowded and still be taken for its fewer overlaps.
const CROWDED_FOR_ROOM: f64 = 1.5;

/// Why the board as it stood is the better start for the routing than a new placement of it, if it
/// is: the new one has more parts badly placed, or as many and is more crowded. Parts fresh from a
/// schematic lie in a heap or beside the board: those are faults, and any placement beats them.
/// A placement a little more crowded that halves the courtyard overlaps, at least, is taken all the
/// same: parts on one another are work left for a person as open nets are.
///
/// On 173 boards of people placed anew on the GPU, 54 came out more crowded and a few with pads too
/// near each other; with those left as they stood the routing leaves about 390 nets open and not
/// 514 (PCB-527). Of 56 boards left so, 21 have half their overlaps or fewer when placed anew: with
/// those taken 175 nets are open and not 152, the faults are 743 and not 1020.
pub fn better_before(before: &Board, after: &Board) -> Option<String> {
    let ((was, lay), (now, lie)) = (misplaced(before), misplaced(after));
    match was.cmp(&now) {
        std::cmp::Ordering::Less => Some(format!("the best new placement has {now} fault(s) of place (pads or an edge too near, a part off the board or in a closed area, a pad where no track may go), they have {was}")),
        std::cmp::Ordering::Equal => {
            let (old, new) = (crowd(before), crowd(after));
            let roomier = lay > 0 && 2 * lie <= lay && new <= CROWDED_FOR_ROOM * old;
            (new > old && !roomier).then(|| "every new placement is more crowded, and the routing would likely leave more nets open".into())
        }
        std::cmp::Ordering::Greater => None,
    }
}

/// The faults of the parts' places alone, the copper left out: parts with their middle off the
/// board, pads too near each other or the edge or where no track may go, parts in areas closed to
/// them. Beside them the courtyard overlaps a placement can change.
fn misplaced(board: &Board) -> (usize, usize) {
    let mut b = board.clone();
    b.tracks.clear();
    b.vias.clear();
    let bb = b.bbox();
    let off = if b.edges.is_empty() { 0 } else { b.parts.iter().filter(|p| !p.pads.is_empty() && !bb.contains(p.abs_body().center())).count() };
    let chk = crate::drc::check(&b);
    let faults = off + crate::gplace::trackless::unreached(&b) + ["clearance", "edge", "keepout"].iter().map(|k| chk.count(k)).sum::<usize>();
    (faults, chk.count("courtyard").saturating_sub(chk.courtyard_fixed(&b)))
}

/// Each square the mean of the squares round it, those beyond the board nought.
fn smooth(v: &[f64], nx: usize, ny: usize) -> Vec<f64> {
    let half = TOGETHER / 2;
    let mut rows = vec![0.0; nx * ny];
    for y in 0..ny {
        for x in 0..nx {
            rows[y * nx + x] = (x.saturating_sub(half)..=(x + half).min(nx - 1)).map(|k| v[y * nx + k]).sum::<f64>() / TOGETHER as f64;
        }
    }
    let mut out = vec![0.0; nx * ny];
    for y in 0..ny {
        for x in 0..nx {
            out[y * nx + x] = (y.saturating_sub(half)..=(y + half).min(ny - 1)).map(|k| rows[k * nx + x]).sum::<f64>() / TOGETHER as f64;
        }
    }
    out
}
