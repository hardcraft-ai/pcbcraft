// SPDX-License-Identifier: Apache-2.0
//! pcbcraft-gpu: places a board's parts on the GPU for `pcbcraft place --gpu`. A program of its own
//! beside pcbcraft, as pcbcraft-store is, so that the engine needs no GPU library.
//!
//!   pcbcraft-gpu place    one line of JSON in (pcbcraft::gplace::job::ask), lines of JSON out
//!   pcbcraft-gpu info     the GPU it would use and what it gives

use pcbcraft::json::Json;
use pcbcraft_gplace::{gpu::Gpu, job};
use std::io::{BufRead, Write};

fn out(j: Json) -> bool {
    let mut o = std::io::stdout().lock();
    writeln!(o, "{}", j.write()).and_then(|_| o.flush()).is_ok()
}

fn place() -> Result<(), String> {
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).map_err(|e| e.to_string())?;
    let q = Json::parse(&line)?;
    let g = Gpu::new()?;
    out(Json::obj(vec![("gpu", g.name.as_str().into())]));
    let job = job::asked(q, &g.limits)?;
    for n in &job.notes {
        out(Json::obj(vec![("note", n.as_str().into())]));
    }
    let (np, mut last) = (job.pr.np, std::time::Instant::now());
    let res = g.run(&job.pr, &job.run, &job.pos0, &job.turn0, 1, &mut |s| {
        // A line a second: each look is a read back from the GPU.
        if last.elapsed().as_millis() < 1000 {
            return true;
        }
        last = std::time::Instant::now();
        let Some(b) = s.score.iter().min_by(|a, b| a[3].total_cmp(&b[3])) else { return true };
        // Nobody reads any more: pcbcraft was stopped.
        out(Json::obj(vec![("stage", s.stage.into()), ("done", (s.done as f64).into()), ("wire", (b[0] as f64).into()), ("overlap", (b[1] as f64).into())]))
    });
    let b = res.best();
    let num = |v: f32| Json::Num(v as f64);
    out(Json::obj(vec![
        ("pos", Json::Arr(res.pos[b * np..(b + 1) * np].iter().flatten().map(|v| num(*v)).collect())),
        ("turn", Json::Arr(res.turn[b * np..(b + 1) * np].iter().map(|t| Json::Num(*t as f64)).collect())),
        ("score", Json::Arr(res.score[b].iter().map(|v| num(*v)).collect())),
        ("cands", job.run.cands.into()),
        ("gens", job.run.gens.into()),
        ("ms", res.ms.into()),
    ]));
    Ok(())
}

fn main() {
    let r = match std::env::args().nth(1).as_deref() {
        Some("place") => place(),
        Some("info") => Gpu::new().map(|g| {
            println!("{}: buffers of {} MB, {} kB for a workgroup", g.name, g.limits.binding >> 20, g.limits.workgroup >> 10);
        }),
        _ => Err("pcbcraft-gpu place | info: run by pcbcraft place --gpu".into()),
    };
    if let Err(e) = r {
        out(Json::obj(vec![("error", e.as_str().into())]));
        std::process::exit(1);
    }
}
