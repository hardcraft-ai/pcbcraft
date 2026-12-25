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
/// and at the end {"pos", "turn", "score", "cands", "gens", "ms"}, with "others" in the question
/// so many more candidates unlike the best and each other as [{"pos", "turn"}]; it stops the run by answering
/// false. What pcbcraft-gpu does for `pcbcraft place --gpu`, and the app in its own process.
pub fn answer(q: Json, out: &mut dyn FnMut(Json) -> bool) -> Result<(), String> {
    let g = Gpu::new()?;
    let more = q.get("others").and_then(|v| v.as_f64()).unwrap_or(0.0).clamp(0.0, 64.0) as usize;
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
    let num = |v: f32| Json::Num(v as f64);
    let pos = |c: usize| ("pos", Json::Arr(res.pos[c * np..(c + 1) * np].iter().flatten().map(|v| num(*v)).collect()));
    let turn = |c: usize| ("turn", Json::Arr(res.turn[c * np..(c + 1) * np].iter().map(|t| Json::Num(*t as f64)).collect()));
    let picked = unlike(&job.pr, &res, more + 1);
    let b = picked[0];
    out(Json::obj(vec![
        pos(b),
        turn(b),
        ("score", Json::Arr(res.score[b].iter().map(|v| num(*v)).collect())),
        ("others", Json::Arr(picked[1..].iter().map(|&c| Json::obj(vec![pos(c), turn(c)])).collect())),
        ("cands", job.run.cands.into()),
        ("gens", job.run.gens.into()),
        ("ms", res.ms.into()),
    ]));
    Ok(())
}

/// Parts stand elsewhere when they are on average further apart than this (mm).
const UNLIKE: f32 = 1.5;

/// The best candidate and after it, best first, up to `n` in all of which none is nearly another
/// of them: the evolution leaves many copies of few placements.
fn unlike(pr: &Problem, res: &Out, n: usize) -> Vec<usize> {
    let np = pr.np;
    let mut order: Vec<usize> = (0..res.score.len()).collect();
    order.sort_by(|&a, &b| res.score[a][3].total_cmp(&res.score[b][3]).then(a.cmp(&b)));
    let mut out = vec![res.best()];
    let moving = pr.n_movable().max(1) as f32;
    for c in order {
        if out.len() >= n {
            break;
        }
        let far = |o: usize| (0..np).filter(|&i| pr.movable[i]).map(|i| (res.pos[c * np + i][0] - res.pos[o * np + i][0]).hypot(res.pos[c * np + i][1] - res.pos[o * np + i][1])).sum::<f32>() / moving;
        if out.iter().all(|&o| far(o) > UNLIKE) {
            out.push(c);
        }
    }
    out
}
