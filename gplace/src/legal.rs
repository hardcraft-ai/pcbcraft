// SPDX-License-Identifier: Apache-2.0
//! From a placement with a little overlap to one with none, moving each part as little as it can:
//! the largest parts first, each to the nearest free spot round where the GPU left it. This is what
//! DREAMPlace and its kin do between the smooth placement and the detailed one; annealing is a poor
//! tool for it, since a strong weight on overlap makes it trade parts across the board.

use crate::problem::Problem;

const STEP: f32 = 0.25;
const REACH: f32 = 25.0;

fn boxes_meet(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// Moves the movable parts of one candidate until no two boxes on one side meet. Returns how many
/// parts found no free spot within reach (left where they were).
pub fn legalize(pr: &Problem, pos: &mut [[f32; 2]], turn: &[u32]) -> usize {
    let bx = |i: usize, p: [f32; 2]| {
        let e = pr.ext[i * 4 + turn[i] as usize];
        [p[0] + e[0], p[1] + e[1], p[0] + e[2], p[1] + e[3]]
    };
    // Where the middle may be so that the body stays inside the board.
    let range = |i: usize| {
        let e = pr.ext[i * 4 + turn[i] as usize];
        let h = pr.halo[i];
        let lo = [pr.inner[0] - (e[0] + h), pr.inner[1] - (e[1] + h)];
        let hi = [pr.inner[2] - (e[2] - h), pr.inner[3] - (e[3] - h)];
        (lo, hi)
    };
    let mut placed: Vec<(usize, [f32; 4])> = (0..pr.np).filter(|i| !pr.movable[*i] && pr.side[*i] != 0).map(|i| (i, bx(i, pos[i]))).collect();
    let mut order: Vec<usize> = (0..pr.np).filter(|i| pr.movable[*i]).collect();
    let area = |i: usize| {
        let e = pr.ext[i * 4];
        (e[2] - e[0]) * (e[3] - e[1])
    };
    order.sort_by(|a, b| area(*b).total_cmp(&area(*a)));
    let mut stuck = 0;
    for i in order {
        let (lo, hi) = range(i);
        let free = |p: [f32; 2], placed: &[(usize, [f32; 4])]| {
            // A part bound to an edge looks along it only.
            if pr.edge[i] != 0 && pr.hold(i, p, turn[i]) != p {
                return false;
            }
            let b = bx(i, p);
            p[0] >= lo[0] - 1e-4 && p[0] <= hi[0] + 1e-4 && p[1] >= lo[1] - 1e-4 && p[1] <= hi[1] + 1e-4 && !placed.iter().any(|(j, q)| pr.side[i] & pr.side[*j] != 0 && boxes_meet(&b, q) && (pr.sub_range[i][1] == 0 && pr.sub_range[*j][1] == 0 || pr.pair_overlap(i, p, turn[i], *j, pos[*j], turn[*j]) > 0.0))
        };
        let at = pr.hold(i, [pos[i][0].clamp(lo[0], hi[0].max(lo[0])), pos[i][1].clamp(lo[1], hi[1].max(lo[1]))], turn[i]);
        let mut best: Option<[f32; 2]> = free(at, &placed).then_some(at);
        // Rings of growing radius on a grid; on each ring the nearest free spot wins.
        let mut ring: i32 = 1;
        while best.is_none() && ring as f32 * STEP <= REACH {
            let mut cand: Option<(f32, [f32; 2])> = None;
            for dx in -ring..=ring {
                for dy in -ring..=ring {
                    if dx.abs() != ring && dy.abs() != ring {
                        continue;
                    }
                    let p = [at[0] + dx as f32 * STEP, at[1] + dy as f32 * STEP];
                    let d = ((p[0] - pos[i][0]).powi(2) + (p[1] - pos[i][1]).powi(2)).sqrt();
                    if cand.is_none_or(|c| d < c.0) && free(p, &placed) {
                        cand = Some((d, p));
                    }
                }
            }
            best = cand.map(|c| c.1);
            ring += 1;
        }
        match best {
            Some(p) => pos[i] = p,
            None => stuck += 1,
        }
        placed.push((i, bx(i, pos[i])));
    }
    stuck
}
