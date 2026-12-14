// SPDX-License-Identifier: Apache-2.0
//! A run on the GPU as a page drives it (the sandbox in a browser, the app's page in VS Code):
//! the engine gives the board as tables with the random starts, plans each generation from the
//! candidates' figures, and puts the winner on the board free of overlap. The GPU's work itself is
//! the page's (sandbox/web/gplace.js) or the native driver's (crate pcbcraft-gplace).
//!
//! Requests and answers are JSON, the same for every host:
//!   start  {"cands":512,"seed":1,"iters":1500,"gens":10}
//!   plan   {"score":[wire, overlap, overhang, total, ...]}
//!   apply  {"pos":[x, y, ...],"turn":[...],"fit":true}

use super::evo::Evo;
use super::{evo_words, fits_annealing, params_words, starts, Problem, Run, SHADER};
use crate::board::Board;
use crate::geom::{Aabb, Pt};
use crate::json::Json;

pub struct Job {
    pub pr: Problem,
    pub run: Run,
    pub evo: Evo,
    /// The random starts: per candidate the middles and turns of all parts.
    pub pos0: Vec<[f32; 2]>,
    pub turn0: Vec<u32>,
}

fn num(r: &Json, k: &str) -> Option<f64> {
    r.get(k).and_then(|v| v.as_f64()).filter(|v| v.is_finite())
}

fn nums<T: Copy + Into<f64>>(v: &[T]) -> Json {
    Json::Arr(v.iter().map(|x| Json::Num((*x).into())).collect())
}

fn f32s(r: &Json, k: &str) -> Vec<f32> {
    r.get(k).map(|a| a.as_arr().iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect()).unwrap_or_default()
}

impl Job {
    /// The run's parameters from a request: candidates, seed, smooth steps, generations.
    pub fn run_of(r: &Json) -> (Run, u64) {
        let mut run = Run { cands: num(r, "cands").map(|v| v as usize).unwrap_or(512).clamp(8, 4096), ..Default::default() };
        if let Some(v) = num(r, "iters") {
            run.iters = (v as usize).clamp(10, 10000);
        }
        if let Some(v) = num(r, "gens") {
            run.gens = (v as usize).min(200);
        }
        (run, num(r, "seed").unwrap_or(1.0).max(0.0) as u64)
    }

    /// The board for the GPU, and the answer to send the page: the shader, the board as tables,
    /// the run's parameters and starts, and what it needs to draw the candidates (each part's box
    /// in four turns with its halo, its pins).
    pub fn start(board: &Board, r: &Json) -> Result<(Job, Json), String> {
        let mut b = board.clone();
        b.drop_copper();
        let pr = Problem::from_board(&b, 1.0);
        if pr.n_movable() == 0 {
            return Err("nothing on the board moves".into());
        }
        let (mut run, seed) = Job::run_of(r);
        let anneal = fits_annealing(&pr);
        if !anneal {
            run.asteps = 0;
            run.gens = 0;
        }
        let (held, _) = pr.read(&b);
        let (pos0, turn0) = starts(&pr, &held, run.cands, seed);
        let mut evo = Evo::new(run.gens, run.grounds, run.elite, [run.gt0, run.gt1, run.gr0, run.gr1], run.cands as u64 ^ seed);
        evo.cap = run.cap;
        let flat: Vec<f32> = pos0.iter().flatten().copied().collect::<Vec<f32>>();
        let ext: Vec<f32> = pr.ext.iter().flatten().copied().collect();
        let pinoff: Vec<f32> = pr.pin_off.iter().flatten().copied().collect();
        let j = Json::obj(vec![
            ("shader", SHADER.into()),
            ("S", nums(&pr.pack())),
            ("params", nums(&params_words(&pr, &run))),
            ("pos0", nums(&flat)),
            ("turn0", nums(&turn0)),
            ("c", run.cands.into()),
            ("np", pr.np.into()),
            ("nn", pr.nn().into()),
            ("iters", run.iters.into()),
            ("asteps", run.asteps.into()),
            ("amoves", run.amoves.into()),
            ("rot_every", run.rot_every.into()),
            ("rot_until", (run.rot_until as f64).into()),
            ("gens", run.gens.into()),
            ("grounds", run.grounds.into()),
            ("anneal", anneal.into()),
            ("inner", nums(&pr.inner)),
            ("ext", nums(&ext)),
            ("halo", nums(&pr.halo)),
            ("movable", Json::Arr(pr.movable.iter().map(|m| (*m).into()).collect())),
            ("side", nums(&pr.side)),
            ("refdes", Json::Arr(pr.refdes.iter().map(|s| s.as_str().into()).collect())),
            ("pin_part", nums(&pr.pin_part)),
            ("pin_off", nums(&pinoff)),
        ]);
        Ok((Job { pr, run, evo, pos0, turn0 }, j))
    }

    /// The next generation from the candidates' figures (4 per candidate): the breeds and the
    /// frozen as the shader's evolution buffer, with the parameters it changes.
    pub fn plan(&mut self, r: &Json) -> Result<Json, String> {
        let sc: Vec<[f32; 4]> = f32s(r, "score").as_chunks::<4>().0.to_vec();
        if sc.is_empty() {
            return Err("no figures".into());
        }
        let plan = self.evo.plan(&sc, self.pr.inner);
        Ok(Json::obj(vec![
            ("E", nums(&evo_words(&plan.breeds, &plan.frozen, sc.len()))),
            ("breeds", plan.breeds.len().into()),
            ("rounds", self.evo.rounds.into()),
            ("t", nums(&self.evo.t)),
            ("best", plan.order[0].into()),
            ("lines", self.evo.lines().into()),
        ]))
    }

    /// The winner on the board: made free of overlap, the parts put where it has them. Gives how
    /// many parts the legalizer moved, and with "fit" (the default) the outline drawn round them.
    pub fn apply(&self, board: &mut Board, r: &Json) -> Result<(usize, Option<Aabb>), String> {
        let mut pos: Vec<[f32; 2]> = f32s(r, "pos").as_chunks::<2>().0.to_vec();
        let turn: Vec<u32> = f32s(r, "turn").iter().map(|t| *t as u32 & 3).collect();
        self.apply_candidate(board, &mut pos, &turn, r.get("fit").and_then(|v| v.as_bool()).unwrap_or(true))
    }

    pub fn apply_candidate(&self, board: &mut Board, pos: &mut [[f32; 2]], turn: &[u32], fit: bool) -> Result<(usize, Option<Aabb>), String> {
        let pr = &self.pr;
        if pos.len() != pr.np || turn.len() != pr.np || board.parts.len() != pr.np {
            return Err(format!("a candidate of this board has {} parts", pr.np));
        }
        let moved = super::legal::legalize(pr, pos, turn);
        pr.apply(board, pos, turn);
        let mut outline = None;
        if fit {
            let mut bb = Aabb::empty();
            for part in &board.parts {
                let a = part.abs_body();
                bb.add(a.lo);
                bb.add(a.hi);
            }
            if !bb.is_empty() {
                let g = bb.grow(crate::place::PlaceParams::default().edge_margin);
                let (dn, up) = (|v: f64| (v * 2.0).floor() / 2.0, |v: f64| (v * 2.0).ceil() / 2.0);
                let r = Aabb { lo: Pt::new(dn(g.lo.x), dn(g.lo.y)), hi: Pt::new(up(g.hi.x), up(g.hi.y)) };
                board.edges = vec![(r.lo, Pt::new(r.hi.x, r.lo.y)), (Pt::new(r.hi.x, r.lo.y), r.hi), (r.hi, Pt::new(r.lo.x, r.hi.y)), (Pt::new(r.lo.x, r.hi.y), r.lo)];
                outline = Some(r);
            }
        }
        Ok((moved, outline))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The way a page drives it, without a GPU: tables and starts, a generation's plan from
    /// made-up figures, a start put on the board free of overlap with an outline round it.
    #[test]
    fn start_plan_apply() {
        let text = crate::synth::board(&crate::synth::SynthParams { parts: 24, seed: 3, ..Default::default() });
        let (board, _) = crate::kicad::parse(&text).unwrap();
        let (mut job, j) = Job::start(&board, &Json::parse(r#"{"cands":16,"seed":2,"gens":2}"#).unwrap()).unwrap();
        let np = job.pr.np;
        assert_eq!(j.get("pos0").unwrap().as_arr().len(), 16 * np * 2);
        assert_eq!(j.get("params").unwrap().as_arr().len(), 28);
        // The tables start where the header says, in order, and end in whole words of four.
        let s = job.pr.pack();
        assert_eq!(s.len() % 4, 0);
        assert!((0..9).all(|k| s[k] <= s[k + 1]) && s[0] == 10);
        assert_eq!((s[1] - s[0]) as usize, job.pr.gpu_boxes().len() * 4);
        let score: Vec<Json> = (0..16).flat_map(|c| [Json::Num(50.0 + c as f64), Json::Num(0.0), Json::Num(0.0), Json::Num(50.0 + c as f64)]).collect();
        let p = job.plan(&Json::obj(vec![("score", Json::Arr(score))])).unwrap();
        assert_eq!(p.get("E").unwrap().as_arr().len(), 9 * 16);
        let mut b = board.clone();
        let mut pos = job.pos0[..np].to_vec();
        let turn = job.turn0[..np].to_vec();
        let (_, outline) = job.apply_candidate(&mut b, &mut pos, &turn, true).unwrap();
        assert!(outline.is_some() && b.edges.len() == 4);
        // Free of overlap: no two bodies on one side meet.
        for i in 0..np {
            for k in i + 1..np {
                if job.pr.side[i] & job.pr.side[k] != 0 && (job.pr.movable[i] || job.pr.movable[k]) {
                    assert!(job.pr.pair_overlap(i, pos[i], turn[i], k, pos[k], turn[k]) < 1e-3, "{} and {} overlap", job.pr.refdes[i], job.pr.refdes[k]);
                }
            }
        }
    }
}
