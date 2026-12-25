// SPDX-License-Identifier: Apache-2.0
//! Parts laid out in regular rows and grids: the keys of a keyboard, the lamps of a display, each
//! with its diode beside it. On a board that is laid out already such an order is somebody's
//! decision, often one a housing depends on, and no wiring length knows of it: placing on the GPU
//! leaves these parts where they stand.

use crate::board::Board;
use crate::geom::Pt;
use std::collections::BTreeMap;

/// The fewest parts that make an order: fewer in a row are as likely chance.
const LEAST: usize = 6;
/// Neighbours further apart than this (mm) are no row.
const REACH: f64 = 45.0;
/// Two steps of a row are the same within this (mm).
const SAME: f64 = 0.05;

/// The environment's word for `--loose-rows`: `PCBCRAFT_GPLACE_ROWS=loose` moves these parts too.
pub const ENV: &str = "PCBCRAFT_GPLACE_ROWS";

/// Locks the parts of [`regular`] that move, on a copy of the board the placer is given, unless
/// the rows are to move with the rest. How many.
pub fn hold(board: &mut Board) -> usize {
    if std::env::var(ENV).is_ok_and(|v| v == "loose") {
        return 0;
    }
    let of: Vec<usize> = regular(board).into_iter().filter(|&i| !board.parts[i].locked).collect();
    for &i in &of {
        board.parts[i].locked = true;
    }
    of.len()
}

/// What a person is told of so many held parts.
pub fn note(held: usize) -> Option<String> {
    (held > 0).then(|| format!("{held} part(s) stand in regular rows already and stay there (--loose-rows moves them too)"))
}

pub fn none_moves(held: usize) -> String {
    match held {
        0 => "nothing on the board moves".into(),
        n => format!("nothing on the board moves: {n} part(s) stand in regular rows and are left there (--loose-rows moves them too), the rest are locked"),
    }
}

/// The parts, by number, that stand in such an order: at least [`LEAST`] of one footprint, on one
/// side and at one angle, in rows of three and more with one and the same step from each to the
/// next.
/// Parts beside the outline, not placed yet, and boards without an outline have none.
pub fn regular(board: &Board) -> Vec<usize> {
    if board.edges.is_empty() {
        return Vec::new();
    }
    let room = board.bbox();
    let mut kinds: BTreeMap<(&str, bool, i64), Vec<usize>> = BTreeMap::new();
    for (i, p) in board.parts.iter().enumerate() {
        let c = p.center();
        if p.has_nets() && c.x > room.lo.x && c.x < room.hi.x && c.y > room.lo.y && c.y < room.hi.y {
            kinds.entry((&p.footprint, p.back, (p.rot.rem_euclid(360.0) * 10.0).round() as i64 % 3600)).or_default().push(i);
        }
    }
    let mut out = Vec::new();
    for of in kinds.values().filter(|v| v.len() >= LEAST) {
        let at: Vec<Pt> = of.iter().map(|&i| board.parts[i].pos).collect();
        // The step from each part to its nearest few, one way of the two.
        let mut steps: Vec<(Pt, usize, usize)> = Vec::new();
        for a in 0..at.len() {
            let mut near: Vec<(f64, usize)> = (0..at.len()).filter(|&b| b != a).map(|b| (at[a].dist(at[b]), b)).filter(|n| n.0 <= REACH && n.0 > SAME).collect();
            near.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
            for &(_, b) in near.iter().take(8) {
                let v = at[b] - at[a];
                let on = v.x > SAME || (v.x.abs() <= SAME && v.y > 0.0);
                let (v, a, b) = if on { (v, a, b) } else { (Pt::new(-v.x, -v.y), b, a) };
                if !steps.iter().any(|s| (s.1, s.2) == (a, b)) {
                    steps.push((v, a, b));
                }
            }
        }
        // A step that comes again joins its parts into rows; the rows of three and more that it
        // makes are an order when they hold enough parts together.
        let mut held = vec![false; at.len()];
        fn top(root: &mut [usize], mut i: usize) -> usize {
            while root[i] != i {
                root[i] = root[root[i]];
                i = root[i];
            }
            i
        }
        for s in &steps {
            let like: Vec<&(Pt, usize, usize)> = steps.iter().filter(|o| o.0.dist(s.0) <= SAME).collect();
            if like.len() + 2 < LEAST || held[s.1] && held[s.2] {
                continue;
            }
            let mut root: Vec<usize> = (0..at.len()).collect();
            for o in like {
                let (a, b) = (top(&mut root, o.1), top(&mut root, o.2));
                root[a] = b;
            }
            let mut size = vec![0usize; at.len()];
            for i in 0..at.len() {
                size[top(&mut root, i)] += 1;
            }
            let row: Vec<usize> = (0..at.len()).filter(|&i| size[top(&mut root, i)] >= 3).collect();
            if row.len() >= LEAST {
                row.into_iter().for_each(|i| held[i] = true);
            }
        }
        out.extend((0..at.len()).filter(|&i| held[i]).map(|i| of[i]));
    }
    out.sort_unstable();
    out
}
