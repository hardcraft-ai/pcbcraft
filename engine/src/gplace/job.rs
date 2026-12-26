// SPDX-License-Identifier: Apache-2.0
//! A run on the GPU as a page drives it (the sandbox in a browser, the app's page in VS Code):
//! the engine gives the board as tables with the random starts, plans each generation from the
//! candidates' figures, and puts the winner on the board free of overlap. The GPU's work itself is
//! the page's (sandbox/web/gplace.js) or the native driver's (crate pcbcraft-gplace).
//!
//! Requests and answers are JSON, the same for every host:
//!   start  {"cands":512,"seed":1,"iters":1500,"gens":10,"max_binding":134217728,"max_workgroup":16384}
//!          (the last two what the GPU gives, bytes; WebGPU's least when not told)
//!          the trials, as the command line's options of the same names give them:
//!          "charge":"3,1,30", "angle":"5,1", "settle":"1,4"
//!   plan   {"score":[wire, overlap, overhang, total, ...]}
//!   apply  {"pos":[x, y, ...],"turn":[...],"fit":true}

use super::evo::Evo;
use super::legal::{legalize, Legal};
use super::{annealing_off, evo_words, m_words, most_cands, params_words, shader_for, starts, starts_warm, Limits, Problem, Run};
use crate::board::Board;
use crate::geom::{Aabb, Pt};
use crate::json::Json;
use crate::outline::Outline;

pub struct Job {
    pub pr: Problem,
    pub run: Run,
    pub evo: Evo,
    /// The random starts: per candidate the middles and turns of all parts.
    pub pos0: Vec<[f32; 2]>,
    pub turn0: Vec<u32>,
    /// What the person should know of the run: fewer candidates than asked, no annealing and why.
    pub notes: Vec<String>,
    /// A trial (PCB-395): the winner's parts then turned to any angle where they stand: the step
    /// in degrees, the rounds, the rounding of the corners in mm and the moves.
    pub settle: Option<(f64, usize, f64, usize)>,
}

/// A trial's text in a request (`charge`, `angle`, `settle`): numbers with commas between them,
/// none below nothing, no more of them than the trial takes. None when the request has none.
pub(crate) fn trial<'a>(r: &'a Json, k: &str, most: usize, form: &str) -> Result<Option<&'a str>, String> {
    let Some(v) = r.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty()) else { return Ok(None) };
    let f: Vec<&str> = v.split(',').collect();
    if f.len() > most || !f.iter().all(|x| x.trim().parse::<f64>().is_ok_and(|n| n >= 0.0 && n.is_finite())) {
        return Err(format!("{k}: '{v}' is not {form}"));
    }
    Ok(Some(v))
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
        run.charge_from_env();
        run.angle_from_env();
        // The trials a request names itself (the app's fields) come before the environment's.
        if let Ok(Some(v)) = trial(r, "charge", 4, "") {
            run.charge_from(v);
        }
        if let Ok(Some(v)) = trial(r, "angle", 3, "") {
            run.angle_from(v);
        }
        // A warm start: a short run that keeps near where the parts stand.
        if let Some(w) = num(r, "warm").filter(|w| *w > 0.0) {
            run.warm = w as f32;
            if num(r, "iters").is_none() {
                run.iters = 200;
            }
            (run.gamma0, run.lam0, run.lr0) = (1.0, 10.0, 0.2);
            (run.asteps, run.t0, run.r0) = (100, 0.3, run.warm.max(run.r1));
            (run.gt0, run.gr0) = (0.3, run.warm.max(run.gr1));
        }
        (run, num(r, "seed").unwrap_or(1.0).max(0.0) as u64)
    }

    /// The run of a board's tables with a request: no more candidates than the GPU's buffers hold,
    /// the annealing where its memory is enough, the random starts (`held`: where the parts stand).
    pub fn of(mut pr: Problem, held: &[[f32; 2]], r: &Json) -> Result<Job, String> {
        trial(r, "charge", 4, "strength[,power[,reach mm[,edge]]]")?;
        let angle = trial(r, "angle", 3, "degrees per mm[,rounding mm[,least turn in degrees]]")?;
        if let Some(a) = angle.and_then(super::problem::around_of) {
            pr.around = a;
        }
        if let Some(a) = angle.and_then(super::problem::least_of) {
            pr.aleast = a;
        }
        let settle = match trial(r, "settle", 4, "step in degrees[,rounds[,rounding mm[,moves]]]")? {
            Some(v) => Some(super::anyturn::of(v).ok_or_else(|| format!("settle: '{v}' has no step between 0 and 180 degrees"))?),
            None => super::anyturn::from_env(),
        };
        let (mut run, seed) = Job::run_of(r);
        let lim = Limits::default();
        let lim = Limits { binding: num(r, "max_binding").map_or(lim.binding, |v| v as u64), workgroup: num(r, "max_workgroup").map_or(lim.workgroup, |v| v as u64) };
        let mut notes = Vec::new();
        // No more candidates than the GPU's buffers hold (GitHub #31).
        let most = most_cands(&pr, &lim);
        if most < 8 {
            return Err(format!("this board is too large for the GPU: its buffers take {} MB, a candidate of {} parts and {} nets too much of it", lim.binding >> 20, pr.np, pr.nn()));
        }
        if run.cands > most {
            notes.push(format!("{most} candidates in place of {}: the GPU takes buffers of {} MB at the most", run.cands, lim.binding >> 20));
            run.cands = most;
        }
        if pr.ease < 1.0 {
            notes.push(format!("a full board: the parts have {:.0} % of the usual room round them", 100.0 * pr.ease));
        }
        if run.charge > 0.0 {
            notes.push(format!("charge {} with power {} out to {} mm, the edge as {} charge(s): pins of different nets push each other apart (a trial)", run.charge, run.cpow, run.creach, run.cedge));
            if pr.n_quiet > 0 {
                notes.push(format!("{} net(s) carry no charge: a plane carries them, or locked copper joins them already", pr.n_quiet));
            }
            // The nets whose charge has a factor of its own (GitHub #34).
            let own: Vec<f32> = pr.net_q.iter().take(pr.n_real).copied().filter(|q| *q != 1.0).collect();
            if !own.is_empty() {
                let (least, most) = (own.iter().copied().fold(f32::INFINITY, f32::min), own.iter().copied().fold(0.0, f32::max));
                let range = if least == most { format!("of {most}") } else { format!("from {least} to {most}") };
                notes.push(format!("{} net(s) with a charge factor of their own, {range}: their pins push that many times as hard (a trial)", own.len()));
            }
        }
        if run.aturn > 0.0 {
            notes.push(format!(
                "parts at any angle: {:.1} degrees a mm, courtyards' corners rounded by {} mm{} (a trial)",
                run.aturn.to_degrees(),
                pr.around,
                if pr.aleast > 0.0 { format!(", a part turned by less than {} degrees left at its quarter turn", pr.aleast) } else { String::new() }
            ));
        }
        if let Some((step, rounds, ..)) = settle {
            notes.push(format!("the parts then turned where they stand, in steps of {step} degrees, {rounds} round(s) (a trial)"));
        }
        if let Some(why) = annealing_off(&pr, &lim) {
            run.asteps = 0;
            run.gens = 0;
            notes.push(why);
        }
        let (pos0, turn0) = if run.warm > 0.0 { starts_warm(&pr, held, run.cands, seed, run.warm) } else { starts(&pr, held, run.cands, seed) };
        let mut evo = Evo::new(run.gens, run.grounds, run.elite, [run.gt0, run.gt1, run.gr0, run.gr1], run.cands as u64 ^ seed);
        evo.cap = run.cap;
        Ok(Job { pr, run, evo, pos0, turn0, notes, settle })
    }

    /// The board for the GPU, and the answer to send the page: the shader, the board as tables,
    /// the run's parameters and starts, and what it needs to draw the candidates (each part's box
    /// in four turns with its halo, its pins).
    pub fn start(board: &Board, r: &Json) -> Result<(Job, Json), String> {
        let mut b = board.clone();
        b.drop_copper();
        let rows = super::rows::hold(&mut b);
        // The nets' charge factors, when the environment names their file (a trial, GitHub #34).
        let net_q = super::netq::from_env()?.map(|t| super::netq::of_board(&b, &t));
        let pr = Problem::from_board_charged(&b, 1.0, &Default::default(), net_q.as_deref());
        if pr.n_movable() == 0 {
            return Err(super::rows::none_moves(rows));
        }
        let (held, _) = pr.read(&b);
        let mut job = Job::of(pr, &held, r)?;
        job.notes.extend(super::rows::note(rows));
        job.notes.extend(super::homes::homes(&b, &|i| job.pr.movable[i]).note(&b));
        let (pr, run, anneal) = (&job.pr, &job.run, job.run.asteps > 0);
        let flat: Vec<f32> = job.pos0.iter().flatten().copied().collect::<Vec<f32>>();
        let ext: Vec<f32> = pr.ext.iter().flatten().copied().collect();
        let pinoff: Vec<f32> = pr.pin_off.iter().flatten().copied().collect();
        let j = Json::obj(vec![
            ("shader", shader_for(pr, run, anneal).into()),
            ("S", nums(&pr.pack())),
            ("params", nums(&params_words(pr, run))),
            ("pos0", nums(&flat)),
            ("turn0", nums(&job.turn0)),
            ("c", run.cands.into()),
            ("m", m_words(run, pr.np).into()),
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
            ("notes", Json::Arr(job.notes.iter().map(|s| s.as_str().into()).collect())),
            ("inner", nums(&pr.inner)),
            ("ext", nums(&ext)),
            ("halo", nums(&pr.halo)),
            ("movable", Json::Arr(pr.movable.iter().map(|m| (*m).into()).collect())),
            ("side", nums(&pr.side)),
            ("refdes", Json::Arr(pr.refdes.iter().map(|s| s.as_str().into()).collect())),
            ("pin_part", nums(&pr.pin_part)),
            ("pin_off", nums(&pinoff)),
        ]);
        Ok((job, j))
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

    /// The winner on the board: made free of overlap, the parts put where it has them. Gives what
    /// the legalizer did, and with "fit" (the default) the outline drawn round them.
    pub fn apply(&self, board: &mut Board, r: &Json) -> Result<(Legal, Option<Outline>), String> {
        let mut pos: Vec<[f32; 2]> = f32s(r, "pos").as_chunks::<2>().0.to_vec();
        let turn: Vec<u32> = f32s(r, "turn").iter().map(|t| *t as u32 & 0xFFF).collect();
        self.apply_candidate(board, &mut pos, &turn, r.get("fit").and_then(|v| v.as_bool()).unwrap_or(true))
    }

    pub fn apply_candidate(&self, board: &mut Board, pos: &mut [[f32; 2]], turn: &[u32], fit: bool) -> Result<(Legal, Option<Outline>), String> {
        apply_settled(&self.pr, board, pos, turn, fit, self.settle)
    }
}

/// A candidate put on the board: free of overlap first, then the parts where it has them, and with
/// `fit` the outline drawn round them.
pub fn apply_candidate(pr: &Problem, board: &mut Board, pos: &mut [[f32; 2]], turn: &[u32], fit: bool) -> Result<(Legal, Option<Outline>), String> {
    #[cfg(not(target_arch = "wasm32"))]
    let settle = super::anyturn::from_env();
    #[cfg(target_arch = "wasm32")]
    let settle = None;
    apply_settled(pr, board, pos, turn, fit, settle)
}

/// The same with the step that turns the parts where they stand named (`Job::settle`), or none.
pub fn apply_settled(pr: &Problem, board: &mut Board, pos: &mut [[f32; 2]], turn: &[u32], fit: bool, settle: Option<(f64, usize, f64, usize)>) -> Result<(Legal, Option<Outline>), String> {
    if pos.len() != pr.np || turn.len() != pr.np || board.parts.len() != pr.np {
        return Err(format!("a candidate of this board has {} parts", pr.np));
    }
    // A turn too small to count stays the quarter turn; the parts are made free of overlap as
    // they then stand.
    let turn: Vec<u32> = turn.iter().map(|t| if super::problem::turn_deg(*t).abs() < pr.aleast as f64 { t & 3 } else { *t }).collect();
    let legal = legalize(pr, pos, &turn);
    let mut turn = turn;
    for &i in &legal.back {
        turn[i] = 0;
    }
    for &(i, r) in &legal.turned {
        turn[i] = r;
    }
    let turn = &turn[..];
    pr.apply(board, pos, turn);
    // A trial (PCB-395): the parts then turned to any angle (PCBCRAFT_GPLACE_ANYTURN=step[,rounds],
    // or the request's "settle").
    #[cfg(target_arch = "wasm32")]
    let _ = settle;
    #[cfg(not(target_arch = "wasm32"))]
    if let Some((step, rounds, radius, moves)) = settle {
        let t = super::anyturn::settle(pr, board, step, rounds, radius, moves);
        eprintln!("gplace: any turn at {} degrees: {} part(s) turned, {} off the quarter turns; pins to their nearest {:.1} -> {:.1} mm", t.step, t.parts, t.askew, t.before, t.after);
    }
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
            let was = crate::outline::corner_of(&board.edges);
            outline = Some(crate::outline::draw(board, r, None, was));
        }
    }
    Ok((legal, outline))
}

/// What pcbcraft-gpu is asked, one line of JSON: the tables of the board, where the parts stand,
/// and the run ("cands", "gens", "seed").
pub fn ask(pr: &Problem, held: &[[f32; 2]], cands: usize, gens: usize, seed: u64, warm: f64) -> Json {
    let mut q = vec![("problem", pr.to_json()), ("held", nums(&held.concat())), ("cands", cands.into()), ("gens", gens.into()), ("seed", (seed as f64).into())];
    if warm > 0.0 {
        q.push(("warm", warm.into()));
    }
    Json::obj(q)
}

/// The job in such a question, with the GPU's limits.
pub fn asked(mut r: Json, lim: &Limits) -> Result<Job, String> {
    let pr = Problem::from_json(r.get("problem").ok_or("no problem in the question")?)?;
    let held: Vec<[f32; 2]> = f32s(&r, "held").as_chunks::<2>().0.to_vec();
    if held.len() != pr.np {
        return Err("the question does not say where every part stands".into());
    }
    r.set("max_binding", (lim.binding as f64).into());
    r.set("max_workgroup", (lim.workgroup as f64).into());
    Job::of(pr, &held, &r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gplace::problem::TABLES;

    /// The trials a request names (the app's fields): the charge, the angle with its rounding and
    /// the step that turns the parts in place reach the run; a text that is no numbers is refused.
    #[test]
    fn trials_of_a_request() {
        let text = crate::synth::board(&crate::synth::SynthParams { parts: 12, seed: 3, ..Default::default() });
        let (board, _) = crate::kicad::parse(&text).unwrap();
        let ask = |more: &str| Job::start(&board, &Json::parse(&format!(r#"{{"cands":8,"seed":1,"gens":0{more}}}"#)).unwrap());
        let (job, j) = ask(r#","charge":"3,1,30","angle":"5,2","settle":"1.5,3""#).unwrap();
        assert_eq!((job.run.charge, job.run.cpow, job.run.creach), (3.0, 1.0, 30.0));
        assert!((job.run.aturn.to_degrees() - 5.0).abs() < 1e-4 && job.pr.around == 2.0 && job.pr.aleast == 2.0);
        // A part turned by less than the least turn is put at its quarter turn; one turned more keeps its angle.
        let mut b = board.clone();
        let (plain, _) = ask(r#","angle":"5,2""#).unwrap();
        let (mut pos, _) = plain.pr.read(&b);
        let free: Vec<usize> = (0..plain.pr.np).filter(|&i| plain.pr.movable[i]).take(2).collect();
        let mut turn = vec![0u32; plain.pr.np];
        (turn[free[0]], turn[free[1]]) = (10 << 2, 300 << 2);
        plain.apply_candidate(&mut b, &mut pos, &turn, false).unwrap();
        let off = |i: usize| (b.parts[i].rot / 90.0 - (b.parts[i].rot / 90.0).round()).abs() * 90.0;
        assert!(off(free[0]) < 1e-6 && (off(free[1]) - 30.0).abs() < 1e-6, "{} {}", b.parts[free[0]].rot, b.parts[free[1]].rot);
        assert_eq!(ask(r#","angle":"5,2,0""#).unwrap().0.pr.aleast, 0.0);
        assert_eq!(job.settle.map(|s| (s.0, s.1)), Some((1.5, 3)));
        assert!(j.get("shader").and_then(|s| s.as_str()).is_some_and(|s| s.contains("const ANGLES = true;")));
        // The page's driver is told how large M is: three words a part more with any angle.
        let m = |j: &Json| j.get("m").and_then(|v| v.as_f64()).unwrap() as usize;
        let (c, np) = (job.run.cands, job.pr.np);
        assert_eq!(m(&j), 4 + c + 2 * c * np + 4 * c + 3 * c * np);
        assert_eq!(m(&ask("").unwrap().1), 4 + c + 2 * c * np + 4 * c);
        assert_eq!(job.notes.iter().filter(|n| n.contains("a trial")).count(), 3);
        // Empty fields ask for nothing.
        let (job, _) = ask(r#","charge":"","angle":"  ""#).unwrap();
        assert!(job.run.charge == 0.0 && job.run.aturn == 0.0 && job.settle.is_none());
        for bad in [r#","charge":"3,x""#, r#","angle":"5,1,2,3""#, r#","settle":"0""#, r#","charge":"-1""#] {
            assert!(ask(bad).is_err(), "{bad}");
        }
    }

    /// The way a page drives it, without a GPU: tables and starts, a generation's plan from
    /// made-up figures, a start put on the board free of overlap with an outline round it.
    #[test]
    fn start_plan_apply() {
        let text = crate::synth::board(&crate::synth::SynthParams { parts: 24, seed: 3, ..Default::default() });
        let (board, _) = crate::kicad::parse(&text).unwrap();
        let (mut job, j) = Job::start(&board, &Json::parse(r#"{"cands":16,"seed":2,"gens":2}"#).unwrap()).unwrap();
        let np = job.pr.np;
        assert_eq!(j.get("pos0").unwrap().as_arr().len(), 16 * np * 2);
        assert_eq!(j.get("params").unwrap().as_arr().len(), 36);
        // The tables start where the header says, in order, and end in whole words of four.
        let s = job.pr.pack();
        assert_eq!(s.len() % 4, 0);
        assert!((0..TABLES - 1).all(|k| s[k] <= s[k + 1]) && s[0] as usize == TABLES);
        // The last of them the nets' charge factors, one a net: 1 when none were given.
        assert!(s[TABLES - 1] as usize + job.pr.nn() <= s.len() && job.pr.net_q == vec![1.0; job.pr.nn()]);
        assert!(s[s[TABLES - 1] as usize..][..job.pr.nn()].iter().all(|w| *w == 1f32.to_bits()));
        assert_eq!((s[1] - s[0]) as usize, job.pr.gpu_boxes().len() * 4);
        let score: Vec<Json> = (0..16).flat_map(|c| [Json::Num(50.0 + c as f64), Json::Num(0.0), Json::Num(0.0), Json::Num(50.0 + c as f64)]).collect();
        let p = job.plan(&Json::obj(vec![("score", Json::Arr(score))])).unwrap();
        assert_eq!(p.get("E").unwrap().as_arr().len(), 9 * 16);
        let mut b = board.clone();
        let mut pos = job.pos0[..np].to_vec();
        let turn = job.turn0[..np].to_vec();
        let (_, outline) = job.apply_candidate(&mut b, &mut pos, &turn, true).unwrap();
        assert!(outline.is_some_and(|o| o.corner > 0.0) && crate::outline::corner_of(&b.edges).is_some());
        // Free of overlap: no two bodies on one side meet.
        for i in 0..np {
            for k in i + 1..np {
                if job.pr.side[i] & job.pr.side[k] != 0 && (job.pr.movable[i] || job.pr.movable[k]) {
                    assert!(job.pr.pair_overlap(i, pos[i], turn[i], k, pos[k], turn[k]) < 1e-3, "{} and {} overlap", job.pr.refdes[i], job.pr.refdes[k]);
                }
            }
        }
    }

    /// A full board: 60 parts where the usual spacing has room for a few, a locked part among them,
    /// an area closed to parts and locked copper. No pad comes on another part's, nothing stands
    /// in the area or on the copper, and what the legalizer did is told (GitHub #30).
    #[test]
    fn a_full_board_is_made_free_of_pads_on_pads() {
        use crate::drc;
        let text = crate::synth::board(&crate::synth::SynthParams { parts: 60, seed: 4, ..Default::default() });
        let (mut board, _) = crate::kicad::parse(&text).unwrap();
        board.drop_copper();
        let body: f64 = board.parts.iter().map(|p| p.body.area()).sum();
        let side = (body / 0.62).sqrt();
        let (lo, hi) = (Pt::new(100.0, 100.0), Pt::new(100.0 + side, 100.0 + side));
        board.edges = vec![(lo, Pt::new(hi.x, lo.y)), (Pt::new(hi.x, lo.y), hi), (hi, Pt::new(lo.x, hi.y)), (Pt::new(lo.x, hi.y), lo)];
        for p in board.parts.iter_mut() {
            p.locked = false;
        }
        let first = board.parts.iter().position(|p| p.pads.len() == 2).unwrap();
        board.parts[first].locked = true;
        board.parts[first].pos = Pt::new(100.0 + side / 2.0, 100.0 + side / 2.0);
        let shut = [Pt::new(lo.x, lo.y), Pt::new(lo.x + 4.0, lo.y), Pt::new(lo.x + 4.0, lo.y + 4.0), Pt::new(lo.x, lo.y + 4.0)];
        board.keepouts.push(crate::board::Keepout { poly: shut.to_vec(), layers: 0, no_tracks: false, no_vias: false, no_pour: false, no_parts: true });
        board.tracks.push(crate::board::Track { a: Pt::new(hi.x - 5.0, hi.y - 5.0), b: Pt::new(hi.x - 2.0, hi.y - 5.0), width: 0.2, layer: 0, net: 1, locked: true });
        let (job, j) = Job::start(&board, &Json::parse(r#"{"cands":8,"seed":3}"#).unwrap()).unwrap();
        assert!(job.pr.ease < 1.0 && job.run.gens > 0, "{}", job.pr.ease);
        assert_eq!(j.get("notes").unwrap().as_arr().len(), 1);
        let np = job.pr.np;
        for c in 0..4 {
            let mut b = board.clone();
            let mut pos = job.pos0[c * np..(c + 1) * np].to_vec();
            let turn = job.turn0[c * np..(c + 1) * np].to_vec();
            let (legal, _) = job.apply_candidate(&mut b, &mut pos, &turn, false).unwrap();
            assert!(legal.stuck.is_empty(), "{}", legal.words(&job.pr));
            let rep = drc::check(&b);
            assert_eq!((rep.count("clearance"), rep.count("edge")), (0, 0), "{}", legal.words(&job.pr));
            for i in (0..np).filter(|&i| job.pr.movable[i]) {
                assert!(job.pr.block_overlap(i, pos[i], turn[i], job.pr.blocks.len()) < 1e-3, "{} in what is closed", job.pr.refdes[i]);
            }
        }
    }

    /// The annealing's tables take the board's own size, candidates are cut to what the buffers
    /// hold, and a board past the GPU's memory is told why it goes without (GitHub #30, #31).
    #[test]
    fn sizes_follow_the_board_and_the_gpu() {
        let text = crate::synth::board(&crate::synth::SynthParams { parts: 230, seed: 5, ..Default::default() });
        let (board, _) = crate::kicad::parse(&text).unwrap();
        let (job, j) = Job::start(&board, &Json::parse(r#"{"cands":64,"gens":3}"#).unwrap()).unwrap();
        assert!(job.run.gens == 3 && job.pr.np >= 230, "230 parts are annealed");
        assert!(j.get("shader").and_then(|s| s.as_str()).unwrap().contains(&format!("const MAX_NP = {}u;", job.pr.np)));
        let (job, j) = Job::start(&board, &Json::parse(r#"{"cands":4096,"gens":3,"max_binding":8388608,"max_workgroup":2048}"#).unwrap()).unwrap();
        let (np, nn) = (job.pr.np, job.pr.nn());
        assert!(job.run.cands < 4096 && job.run.cands * (np + 3 * nn) * 16 <= 8388608);
        assert_eq!((job.run.gens, job.run.asteps), (0, 0));
        assert_eq!(job.pos0.len(), job.run.cands * np);
        let notes = j.get("notes").unwrap().write();
        assert!(notes.contains("in place of 4096") && notes.contains("annealing off"), "{notes}");
    }

    /// The question to pcbcraft-gpu holds the whole problem: what comes out of it is the same.
    #[test]
    fn the_question_survives_the_trip() {
        let text = crate::synth::board(&crate::synth::SynthParams { parts: 40, seed: 6, ..Default::default() });
        let (board, _) = crate::kicad::parse(&text).unwrap();
        let pr = Problem::from_board(&board, 1.0);
        let (held, _) = pr.read(&board);
        let q = ask(&pr, &held, 64, 3, 9, 0.0).write();
        let job = asked(Json::parse(&q).unwrap(), &Limits::default()).unwrap();
        assert_eq!(job.pr.pack(), pr.pack());
        assert_eq!((job.pr.np, job.pr.inner, job.run.cands, job.run.gens), (pr.np, pr.inner, 64, 3));
        assert_eq!((job.pos0.clone(), job.turn0.clone()), starts(&pr, &held, 64, 9));
    }

    /// A net a plane carries has no charge (PCB-384): it comes after the nets that have, is
    /// counted, and the run says so.
    #[test]
    fn nets_a_plane_carries_have_no_charge() {
        let text = crate::synth::board(&crate::synth::SynthParams { parts: 40, seed: 6, layers: 4, placed: true, ..Default::default() });
        let (bare, mut doc) = crate::kicad::parse(&text).unwrap();
        crate::planes::apply(&bare, &mut doc, &crate::planes::plan(&bare, 2, &[])).unwrap();
        let (board, _) = crate::kicad::parse(&crate::kicad::to_string(&bare, &doc, &crate::kicad::SaveOptions::default())).unwrap();
        let planes = (0..board.nets.len()).filter(|&n| board.plane_layers(n) != 0).count();
        assert_eq!(planes, 2, "ground and a supply on the inner layers");
        assert_eq!(Problem::from_board(&bare, 1.0).n_quiet, 0);
        let pr = Problem::from_board(&board, 1.0);
        assert_eq!(pr.n_quiet, planes);
        // A net of the problem is its board net: found again by the pad its first pin is.
        let of_plane = |n: usize| {
            let k = pr.net_pins[pr.net_range[n][0] as usize] as usize;
            let part = &board.parts[pr.pin_part[k] as usize];
            let off = pr.pin_off[k * 4];
            let pad = part.pads.iter().find(|d| d.net != crate::board::NO_NET && {
                let o = crate::geom::rot(d.pos - part.center_local(), part.rot);
                (o.x as f32, o.y as f32) == (off[0], off[1])
            });
            board.plane_layers(pad.expect("a pin is a pad").net) != 0
        };
        assert!((0..pr.n_real).all(|n| !of_plane(n)) && (pr.n_real..pr.n_real + pr.n_quiet).all(of_plane));
        let (held, _) = pr.read(&board);
        let mut q = Json::parse(&ask(&pr, &held, 64, 3, 9, 0.0).write()).unwrap();
        q.set("charge", "3,1,30".into());
        let job = asked(q, &Limits::default()).unwrap();
        assert_eq!(job.pr.n_quiet, planes);
        assert_eq!(job.notes.iter().filter(|n| n.contains("carry no charge")).count(), 1, "{:?}", job.notes);
    }

    /// The nets' charge factors (GitHub #34) go with the problem: through the question to
    /// pcbcraft-gpu into the shader's table, each at its own net, and the run says so. Nets that
    /// hold parts together keep 1. A question of an engine that knew no factors has 1 for all.
    #[test]
    fn the_nets_charge_factors_survive_the_trip() {
        let text = crate::synth::board(&crate::synth::SynthParams { parts: 40, seed: 6, ..Default::default() });
        let (board, _) = crate::kicad::parse(&text).unwrap();
        let plain = Problem::from_board(&board, 1.0);
        // Every third net of the board gets a factor that tells which net it is.
        let q: Vec<f32> = (0..board.nets.len()).map(|n| if n % 3 == 0 { 1.0 + n as f32 / 8.0 } else { 1.0 }).collect();
        let pr = Problem::from_board_charged(&board, 1.0, &Default::default(), Some(&q));
        assert_eq!((pr.nn(), pr.n_real, pr.net_q.len()), (plain.nn(), plain.n_real, plain.nn()));
        assert!(plain.net_q.iter().all(|f| *f == 1.0) && pr.net_q[pr.n_real..].iter().all(|f| *f == 1.0));
        let own = pr.net_q.iter().filter(|f| **f != 1.0).count();
        assert!(own > 3, "{own} nets with a factor");
        // A net's factor is its board net's: found again by the pad its first pin is.
        for n in 0..pr.n_real {
            let k = pr.net_pins[pr.net_range[n][0] as usize] as usize;
            let part = &board.parts[pr.pin_part[k] as usize];
            let off = pr.pin_off[k * 4];
            let pad = part.pads.iter().find(|d| d.net != crate::board::NO_NET && {
                let o = crate::geom::rot(d.pos - part.center_local(), part.rot);
                (o.x as f32, o.y as f32) == (off[0], off[1])
            });
            assert_eq!(pad.map(|d| q[d.net]), Some(pr.net_q[n]), "net {n}");
        }
        // The tables but for the factors are the plain ones; the factors are the last table.
        let (s, s0) = (pr.pack(), plain.pack());
        let at = s[TABLES - 1] as usize;
        assert_eq!(s[..at], s0[..at]);
        assert_eq!(s[at..at + pr.nn()].iter().map(|w| f32::from_bits(*w)).collect::<Vec<f32>>(), pr.net_q);
        let (held, _) = pr.read(&board);
        let mut ask_json = Json::parse(&ask(&pr, &held, 64, 3, 9, 0.0).write()).unwrap();
        ask_json.set("charge", "3,1,30".into());
        let job = asked(ask_json.clone(), &Limits::default()).unwrap();
        assert_eq!(job.pr.net_q, pr.net_q);
        assert_eq!(job.pr.pack(), s);
        assert_eq!(job.notes.iter().filter(|n| n.contains("charge factor of their own")).count(), 1, "{:?}", job.notes);
        // The shader reads the factors when there are some, and not otherwise.
        assert!(shader_for(&job.pr, &job.run, true).contains("const NETQ = true;") && shader_for(&plain, &job.run, true).contains("const NETQ = false;"));
        // Without the charge the factors are not spoken of, and without factors neither.
        assert!(asked(Json::parse(&ask(&pr, &held, 64, 3, 9, 0.0).write()).unwrap(), &Limits::default()).unwrap().notes.iter().all(|n| !n.contains("factor")));
        let mut old = Json::parse(&ask(&plain, &held, 64, 3, 9, 0.0).write()).unwrap();
        old.set("charge", "3,1,30".into());
        assert!(asked(old.clone(), &Limits::default()).unwrap().notes.iter().all(|n| !n.contains("factor")));
        let mut pj = plain.to_json();
        if let Json::Obj(fields) = &mut pj {
            fields.retain(|(k, _)| k != "net_q");
        }
        old.set("problem", pj);
        assert_eq!(asked(old, &Limits::default()).unwrap().pr.net_q, vec![1.0; plain.nn()]);
        // Factors for another number of nets do not fit.
        let mut short = pr.to_json();
        short.set("net_q", Json::Arr(vec![Json::Num(1f32.to_bits() as f64)]));
        ask_json.set("problem", short);
        assert!(asked(ask_json, &Limits::default()).is_err());
    }
}
