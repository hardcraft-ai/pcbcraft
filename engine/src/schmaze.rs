// SPDX-License-Identifier: Apache-2.0
//! A wire's way round what stands between two points, when no square-cornered path of one or two
//! corners is clear: the cheapest path on the 1.27 mm grid that keeps off parts and texts, meets
//! no pin, label or wire end on the way, never runs along another wire, crosses one only
//! straight across (crossing wires do not join), and pays for each corner and crossing; or
//! crosses none at all, when asked so.

use super::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

const G: f64 = 1.27;
/// The cost of a corner and of crossing a wire, in grid steps.
const CORNER: u32 = 4;
pub(super) const CROSS: u32 = 3;
/// How far round the two ends the way may go, mm.
const ROOM: f64 = 40.0;

/// The way from `from` to the nearest of `targets` as its corner points (from first), and the
/// target reached; None when there is none within `max` mm. `free` are points the way may end
/// at or pass (the net's own). `cross`: what crossing a wire costs, in grid steps; None when no
/// wire may be crossed.
#[allow(clippy::too_many_arguments)]
pub(super) fn maze(from: P, targets: &[P], obstacles: &[[f64; 4]], pts: &HashMap<(i64, i64), Vec<String>>, wires: &[Seg], free: &[P], max: f64, cross: Option<u32>) -> Option<(Vec<P>, P)> {
    let mut lo = from;
    let mut hi = from;
    for t in targets {
        lo = (lo.0.min(t.0), lo.1.min(t.1));
        hi = (hi.0.max(t.0), hi.1.max(t.1));
    }
    let x0 = ((lo.0 - ROOM).max(0.0) / G).floor() * G;
    let y0 = ((lo.1 - ROOM).max(0.0) / G).floor() * G;
    let nx = ((hi.0 + ROOM - x0) / G).ceil() as i64 + 1;
    let ny = ((hi.1 + ROOM - y0) / G).ceil() as i64 + 1;
    let cell = |p: P| -> Option<(i64, i64)> {
        let i = ((p.0 - x0) / G).round() as i64;
        let j = ((p.1 - y0) / G).round() as i64;
        let on = (x0 + i as f64 * G - p.0).abs() < 0.02 && (y0 + j as f64 * G - p.1).abs() < 0.02;
        (on && i >= 0 && j >= 0 && i < nx && j < ny).then_some((i, j))
    };
    let at = |c: (i64, i64)| -> P { (x0 + c.0 as f64 * G, y0 + c.1 as f64 * G) };
    let idx = |c: (i64, i64)| (c.1 * nx + c.0) as usize;
    let n = (nx * ny) as usize;
    let start = cell(from)?;
    let goal: HashSet<(i64, i64)> = targets.iter().filter_map(|t| cell(*t)).collect();
    if goal.is_empty() {
        return None;
    }
    let open: HashSet<(i64, i64)> = free.iter().filter_map(|t| cell(*t)).chain(goal.iter().copied()).chain([start]).collect();

    // What a cell holds: inside something, a point of something, on a wire's run.
    let mut blocked = vec![false; n];
    for r in obstacles {
        let i0 = (((r[0] - x0) / G).floor() as i64).max(0);
        let i1 = (((r[2] - x0) / G).ceil() as i64).min(nx - 1);
        let j0 = (((r[1] - y0) / G).floor() as i64).max(0);
        let j1 = (((r[3] - y0) / G).ceil() as i64).min(ny - 1);
        for j in j0..=j1 {
            for i in i0..=i1 {
                let p = at((i, j));
                if p.0 > r[0] && p.0 < r[2] && p.1 > r[1] && p.1 < r[3] {
                    blocked[idx((i, j))] = true;
                }
            }
        }
    }
    for (key, what) in pts {
        if what.is_empty() {
            continue;
        }
        if let Some(c) = cell((key.0 as f64 / 100.0, key.1 as f64 / 100.0)) {
            blocked[idx(c)] = true;
        }
    }
    let mut on_wire = vec![false; n];
    // Steps along a wire, by the lower cell and the way (0 across, 1 down).
    let mut along: HashSet<((i64, i64), u8)> = HashSet::new();
    // A wire that runs on beyond the room looked at is in the way as far as the room goes.
    let step = |v: f64, o: f64| ((v - o) / G).round() as i64;
    let on_line = |v: f64, o: f64| (o + step(v, o) as f64 * G - v).abs() < 0.02;
    for (a, b) in wires {
        if (a.1 - b.1).abs() < 0.01 {
            let j = step(a.1, y0);
            if !on_line(a.1, y0) || j < 0 || j >= ny {
                continue;
            }
            let (s, e) = (step(a.0.min(b.0), x0), step(a.0.max(b.0), x0));
            for i in s.max(0)..=e.min(nx - 1) {
                if i > s && i < e {
                    on_wire[idx((i, j))] = true;
                }
                if i < e {
                    along.insert(((i, j), 0));
                }
            }
        } else if (a.0 - b.0).abs() < 0.01 {
            let i = step(a.0, x0);
            if !on_line(a.0, x0) || i < 0 || i >= nx {
                continue;
            }
            let (s, e) = (step(a.1.min(b.1), y0), step(a.1.max(b.1), y0));
            for j in s.max(0)..=e.min(ny - 1) {
                if j > s && j < e {
                    on_wire[idx((i, j))] = true;
                }
                if j < e {
                    along.insert(((i, j), 1));
                }
            }
        }
    }

    const DIRS: [(i64, i64); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    let limit = (max / G).ceil() as u32;
    // State: cell and the way it was entered (4: the start).
    let state = |c: (i64, i64), d: usize| idx(c) * 5 + d;
    let mut best = vec![u32::MAX; n * 5];
    let mut steps = vec![0u32; n * 5];
    let mut came: Vec<usize> = vec![usize::MAX; n * 5];
    let mut heap = BinaryHeap::new();
    best[state(start, 4)] = 0;
    heap.push(Reverse((0u32, start.0, start.1, 4usize)));
    let mut reached: Option<((i64, i64), usize)> = None;
    while let Some(Reverse((cost, i, j, d))) = heap.pop() {
        let c = (i, j);
        if cost > best[state(c, d)] {
            continue;
        }
        if c != start && goal.contains(&c) {
            reached = Some((c, d));
            break;
        }
        for (nd, (dx, dy)) in DIRS.iter().enumerate() {
            // Straight on across a wire: no corner where one runs.
            if d != 4 && nd != d && (on_wire[idx(c)] && c != start) {
                continue;
            }
            // Not straight back.
            if d != 4 && DIRS[d].0 == -dx && DIRS[d].1 == -dy {
                continue;
            }
            let nc = (i + dx, j + dy);
            if nc.0 < 0 || nc.1 < 0 || nc.0 >= nx || nc.1 >= ny {
                continue;
            }
            if blocked[idx(nc)] && !open.contains(&nc) {
                continue;
            }
            let key = if *dy == 0 { ((i.min(nc.0), j), 0) } else { ((i, j.min(nc.1)), 1) };
            if along.contains(&key) {
                continue;
            }
            let s = steps[state(c, d)] + 1;
            if s > limit {
                continue;
            }
            let mut add = 1;
            if d != 4 && nd != d {
                add += CORNER;
            }
            if on_wire[idx(nc)] && !goal.contains(&nc) {
                match cross {
                    Some(c) => add += c,
                    None => continue,
                }
            }
            let ns = state(nc, nd);
            if cost + add < best[ns] {
                best[ns] = cost + add;
                steps[ns] = s;
                came[ns] = state(c, d);
                heap.push(Reverse((cost + add, nc.0, nc.1, nd)));
            }
        }
    }
    let (end, d) = reached?;
    // Back to the start, keeping the corners.
    let mut cells = vec![end];
    let mut s = state(end, d);
    while came[s] != usize::MAX {
        s = came[s];
        let ci = (s / 5) as i64;
        cells.push((ci % nx, ci / nx));
    }
    cells.reverse();
    let mut path: Vec<P> = vec![at(cells[0])];
    for w in cells.windows(3) {
        let a = (w[1].0 - w[0].0, w[1].1 - w[0].1);
        let b = (w[2].0 - w[1].0, w[2].1 - w[1].1);
        if a != b {
            path.push(at(w[1]));
        }
    }
    path.push(at(end));
    // The exact points asked, not their grid twins.
    path[0] = from;
    let t = *targets.iter().find(|t| cell(**t) == Some(end))?;
    let last = path.len() - 1;
    path[last] = t;
    Some((path, t))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(path: &[P], r: &[f64; 4]) -> bool {
        path.windows(2).any(|w| {
            let (a, b) = (w[0], w[1]);
            let n = 40;
            (0..=n).any(|i| {
                let t = i as f64 / n as f64;
                let p = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                p.0 > r[0] && p.0 < r[2] && p.1 > r[1] && p.1 < r[3]
            })
        })
    }

    #[test]
    fn the_way_goes_round_a_part_between_the_ends() {
        let wall = [55.0, 30.0, 65.0, 70.0];
        let (path, t) = maze((50.8, 50.8), &[(71.12, 50.8)], &[wall], &HashMap::new(), &[], &[], 500.0, Some(CROSS)).unwrap();
        assert_eq!(t, (71.12, 50.8));
        assert_eq!(path[0], (50.8, 50.8));
        assert!(!hits(&path, &wall), "{path:?}");
        assert!(path.len() >= 4, "round, with corners: {path:?}");
    }

    #[test]
    fn it_crosses_a_wire_straight_and_never_runs_along_one() {
        // A wire across the way, top to bottom.
        let wire = ((60.96, 30.48), (60.96, 71.12));
        let mut pts = HashMap::new();
        pts.insert(k(60.96, 30.48), vec!["wire".to_string()]);
        pts.insert(k(60.96, 71.12), vec!["wire".to_string()]);
        let (path, _) = maze((50.8, 50.8), &[(71.12, 50.8)], &[], &pts, &[wire], &[], 500.0, Some(CROSS)).unwrap();
        assert_eq!(path, vec![(50.8, 50.8), (71.12, 50.8)], "straight across");
        // No crossing allowed: round the wire's end, however far.
        let (round, _) = maze((50.8, 50.8), &[(71.12, 50.8)], &[], &pts, &[wire], &[], 500.0, None).unwrap();
        assert!(round.len() >= 4 && round.iter().any(|p| p.1 < 30.48 || p.1 > 71.12), "{round:?}");
        // A wire along the way: the path must not share its run.
        let along = ((50.8, 50.8), (71.12, 50.8));
        let r = maze((50.8, 50.8), &[(71.12, 50.8)], &[], &HashMap::new(), &[along], &[], 500.0, Some(CROSS));
        if let Some((p, _)) = r {
            assert!(p.len() > 2, "{p:?}");
        }
    }

    #[test]
    fn nothing_beyond_the_longest_wire() {
        let wall = [55.0, 0.0, 65.0, 200.0];
        assert!(maze((50.8, 50.8), &[(71.12, 50.8)], &[wall], &HashMap::new(), &[], &[], 30.0, Some(CROSS)).is_none());
    }
}
