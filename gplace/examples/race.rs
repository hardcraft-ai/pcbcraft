// SPDX-License-Identifier: Apache-2.0
//! The GPU against the processor and against the engine's placer, on one board:
//!
//!     cargo run --release --example race -- BOARD.kicad_pcb [CANDS] [SEEDS]
//!
//! 1. The smooth stage of a few candidates on the GPU and on the processor (cpu.rs): the packed
//!    shader must give the same figures as the processor's sums.
//! 2. A whole run on the GPU, its best made free of overlap, measured with the engine's own wire.
//! 3. The engine's placer from scratch with SEEDS seeds, as the yardstick.

use pcbcraft::place::{place, PlaceParams};
use pcbcraft_gplace::{cpu, gpu, legal, starts, Problem, Run};
use std::time::Instant;

/// The engine's own wire of a placement: what its placer measures before it starts.
fn engine_wire(board: &pcbcraft::board::Board, weak: &[usize]) -> f64 {
    let mut b = board.clone();
    let p = PlaceParams { refine: 0.999, weak_nets: weak.to_vec(), effort: 0.01, ..Default::default() };
    place(&mut b, &p, &mut |_, _| false).wire_before
}

fn main() -> Result<(), String> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let path = a.first().ok_or("give a .kicad_pcb")?;
    let cands: usize = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(1024);
    let seeds: usize = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(4);
    let (mut board, _) = pcbcraft::kicad::load(std::path::Path::new(path))?;
    board.drop_copper();
    let weak = board.zone_nets();
    let pr = Problem::from_board(&board, 1.0);
    let g = gpu::Gpu::new()?;
    println!("{path}: {} parts ({} move), {} pins, {} nets; annealing {}", pr.np, pr.n_movable(), pr.npin(), pr.nn(), pcbcraft_gplace::annealing_off(&pr, &g.limits).unwrap_or("yes".into()));
    let (held, _) = pr.read(&board);
    println!("GPU {}", g.name);

    // 1. The shader against the processor.
    let n = 8;
    let (p0, t0) = starts(&pr, &held, n, 7);
    for iters in [1, 10, 100, 300] {
        let mut check = Run { cands: n, iters, asteps: 0, gens: 0, ..Default::default() };
        check.charge_from_env();
        check.angle_from_env();
        let co = cpu::run(&pr, &check, &p0, &t0, n);
        let go = g.run(&pr, &check, &p0, &t0, 0, &mut |_| true);
        let mut worst = 0.0f32;
        for c in 0..n {
            let (x, y) = (co.score[c][0], go.score[c][0]);
            worst = worst.max((x - y).abs() / x.abs().max(1.0));
        }
        println!("shader vs processor, wire after {iters} steps: largest difference {:.4} %", 100.0 * worst);
        if std::env::var("RACE_CHECK_ONLY").is_ok() && iters == 300 {
            return Ok(());
        }
    }

    // 2. A whole run.
    let run = Run { cands, ..Default::default() };
    let (p0, t0) = starts(&pr, &held, cands, 1);
    let _ = g.run(&pr, &Run { cands: 8, iters: 10, gens: 1, ..run.clone() }, &p0[..8 * pr.np], &t0[..8 * pr.np], 0, &mut |_| true);
    let mut looks = 0;
    let o = g.run(&pr, &run, &p0, &t0, 5, &mut |_| {
        looks += 1;
        true
    });
    let b = o.best();
    let np = pr.np;
    let mut pos = o.pos[b * np..(b + 1) * np].to_vec();
    let turn = o.turn[b * np..(b + 1) * np].to_vec();
    let moved = legal::legalize(&pr, &mut pos, &turn);
    let mut placed = board.clone();
    pr.apply(&mut placed, &pos, &turn);
    println!(
        "GPU {cands} candidates: {:.0} ms (smooth {:.0}, annealing {:.0}, generations {:.0}), {looks} looks; best: wire {:.1}, overlap {:.2}; legalizer: {}; engine's wire {:.1}",
        o.ms,
        o.ms_descent,
        o.ms_anneal,
        o.ms_evolve,
        o.score[b][0],
        o.score[b][1],
        moved.words(&pr),
        engine_wire(&placed, &weak)
    );

    // 3. The engine.
    let t = Instant::now();
    let mut best = f64::MAX;
    for s in 0..seeds {
        let mut e = board.clone();
        let p = PlaceParams { seed: 1 + s as u64, weak_nets: weak.clone(), align_weight: 0.0, shy: 0.0, ..Default::default() };
        best = best.min(place(&mut e, &p, &mut |_, _| true).wire_after);
    }
    println!("engine place x{seeds}: {:.0} ms, best wire {best:.1}", t.elapsed().as_secs_f64() * 1000.0);
    Ok(())
}
