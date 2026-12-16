// SPDX-License-Identifier: Apache-2.0
//! pcbcraft's placement on the GPU, natively: the driver (wgpu: Metal on a Mac, Vulkan or DX12
//! elsewhere) of the shader in the engine's `gplace` module, kept out of the engine so that the
//! engine needs nothing but the standard library. Everything else of the way is the engine's,
//! here again under the same names.

pub use pcbcraft::gplace::*;

pub mod gpu;

use gpu::Gpu;
use pcbcraft::json::Json;

/// Answer a question to place (`job::ask`) on this machine's GPU: `out` is given the answer's
/// lines, {"gpu"}, {"note"}, {"stage", "done", "wire"} about once a second while the GPU works,
/// and at the end {"pos", "turn", "score", "cands", "gens", "ms"}; it stops the run by answering
/// false. What pcbcraft-gpu does for `pcbcraft place --gpu`, and the app in its own process.
pub fn answer(q: Json, out: &mut dyn FnMut(Json) -> bool) -> Result<(), String> {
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
        // Nobody reads any more: the asker was stopped.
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
