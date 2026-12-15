// SPDX-License-Identifier: Apache-2.0
//! Place a board on the GPU and write it, for routing it afterwards (a trial against other
//! placements; the outline stays as it was):
//!
//!     cargo run --release --example place -- BOARD.kicad_pcb -o OUT.kicad_pcb [CANDS] [GENS] [SEED]

use pcbcraft::json::Json;
use pcbcraft_gplace::gpu;
use pcbcraft_gplace::job::Job;
use std::path::Path;
use std::time::Instant;

fn main() -> Result<(), String> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let o = a.iter().position(|s| s == "-o").ok_or("give -o OUT")?;
    let out = a.get(o + 1).ok_or("give -o OUT")?.clone();
    let rest: Vec<&String> = a.iter().enumerate().filter(|(i, _)| *i != o && *i != o + 1).map(|(_, s)| s).collect();
    let path = rest.first().ok_or("give a .kicad_pcb")?;
    let n = |i: usize, d: f64| rest.get(i).and_then(|s| s.parse::<f64>().ok()).unwrap_or(d);
    let mut r = Json::obj(vec![("cands", n(1, 512.0).into()), ("gens", n(2, 8.0).into()), ("seed", n(3, 1.0).into())]);
    let g = gpu::Gpu::new()?;
    r.set("max_binding", (g.limits.binding as f64).into());
    r.set("max_workgroup", (g.limits.workgroup as f64).into());
    let (board, doc) = pcbcraft::kicad::load(Path::new(path))?;
    let t0 = Instant::now();
    let (job, _) = Job::start(&board, &r)?;
    for n in &job.notes {
        println!("note: {n}");
    }
    let res = g.run(&job.pr, &job.run, &job.pos0, &job.turn0, 0, &mut |_| true);
    let (b, np) = (res.best(), job.pr.np);
    let mut pos = res.pos[b * np..(b + 1) * np].to_vec();
    let turn = res.turn[b * np..(b + 1) * np].to_vec();
    let mut placed = board.clone();
    placed.drop_copper();
    let (legal, _) = job.apply_candidate(&mut placed, &mut pos, &turn, false)?;
    pcbcraft::kicad::save(&placed, &doc, Path::new(&out), &pcbcraft::kicad::SaveOptions::default())?;
    println!(
        "{path}: {} parts, {} candidates, {} generations on {}: best {:.0}, {:.1} s; {}",
        np,
        job.run.cands,
        job.run.gens,
        g.name,
        res.score[b][3],
        t0.elapsed().as_secs_f64(),
        legal.words(&job.pr)
    );
    Ok(())
}
