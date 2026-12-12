// SPDX-License-Identifier: Apache-2.0
//! Stage 2, quick: how easy a placement is to route, from the engine's router cut short. The
//! router negotiates a few rounds (every net laid, overlaps allowed and made dearer round by
//! round); how much still overlaps after them, and in how many nets, says how hard the board is.
//! No copper is kept, nothing is written: a board in a few seconds, many side by side.

use pcbcraft::board::Board;
use pcbcraft::geom::Pt;
use pcbcraft::route::{self, IterStat, RouteParams, Router};
use std::time::Instant;

#[derive(Clone, Debug, Default)]
pub struct Quick {
    /// Cells still taken by more than one net after the last round, and the nets in them.
    pub overlaps: usize,
    pub nets: usize,
    /// Links the router found no way for at all (walled in pads: the same on every placement).
    pub open: usize,
    pub length: f64,
    pub vias: usize,
    /// Overlaps after the first round: how much the nets fight before any yields.
    pub first: usize,
    pub ms: f64,
    /// Of it, making the router (its maps of the board).
    pub ms_setup: f64,
    /// Cells still overlapping after the last round: layer and place on the board.
    pub points: Vec<(usize, Pt)>,
}

/// Negotiate `rounds` rounds on the board as it is placed (its copper taken up).
pub fn quick(board: &Board, rounds: usize) -> Quick {
    let t = Instant::now();
    let mut b = board.clone();
    let mut p = RouteParams { max_iter: rounds, optimize_passes: 0, rescue_seconds: 0.001, rescue_jobs: 1, centre: false, negotiate_only: true, ..Default::default() };
    route::clear_for(&mut b, &mut p);
    let mut r = Router::new(&b, &p);
    let mut q = Quick { ms_setup: t.elapsed().as_secs_f64() * 1000.0, ..Default::default() };
    let mut seen = false;
    r.negotiate(&mut |r: &Router, st: &IterStat| {
        if std::env::var("GP_QDBG").is_ok() {
            eprintln!("  {} {} {} ms (at {:.0} ms)", st.stage, st.iter, st.ms, t.elapsed().as_secs_f64() * 1000.0);
        }
        if st.stage != "negotiate" || seen {
            return true;
        }
        if st.iter == 1 {
            q.first = st.conflict_cells;
        }
        q.overlaps = st.conflict_cells;
        q.nets = st.conflict_nets;
        q.open = st.missing;
        q.length = st.length;
        q.vias = st.vias;
        if st.iter >= rounds {
            seen = true;
            q.points = r.conflict_points();
            if std::env::var("GP_QOPEN").is_ok() {
                let f: Vec<String> = r.failed().iter().map(|(n, m)| format!("{}×{}", b.net_name(*n), m)).collect();
                eprintln!("  open: {}", f.join(" "));
            }
        }
        true
    });
    q.ms = t.elapsed().as_secs_f64() * 1000.0;
    q
}

/// Many boards side by side on `threads` cores.
pub fn quick_many(boards: &[Board], rounds: usize, threads: usize) -> Vec<Quick> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = std::sync::Mutex::new(vec![Quick::default(); boards.len()]);
    std::thread::scope(|s| {
        for _ in 0..threads.min(boards.len()).max(1) {
            s.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if k >= boards.len() {
                    break;
                }
                let q = quick(&boards[k], rounds);
                out.lock().unwrap()[k] = q;
            });
        }
    });
    out.into_inner().unwrap()
}
