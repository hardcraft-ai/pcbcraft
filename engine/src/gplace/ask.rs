// SPDX-License-Identifier: Apache-2.0
//! Placing on the GPU from the command: the work is done by pcbcraft-gpu (crate `gplace`), a program
//! of its own beside pcbcraft, for the engine has no dependencies and a GPU library is a large one.
//! It is asked one line of JSON (`job::ask`) and answers in lines: {"gpu"}, {"note"}, {"stage",
//! "done", "wire"} while it works, and at the end {"pos", "turn", "score", "cands", "gens", "ms"}
//! or {"error"}.

use super::job::{apply_candidate, ask};
use super::legal::Legal;
use super::Problem;
use crate::board::Board;
use crate::json::Json;
use crate::outline::Outline;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

/// The pcbcraft-gpu program, when it is not beside this pcbcraft nor on the path.
pub const GPU_EXE_ENV: &str = "PCBCRAFT_GPU";

/// `PCBCRAFT_GPLACE_PICK=wire`: the candidate with the shortest wires, as before PCB-511, for a
/// comparison.
pub const PICK_ENV: &str = "PCBCRAFT_GPLACE_PICK";
/// The candidates besides the best that the GPU is asked for.
const OTHERS: usize = 31;

/// How a placement on the GPU went.
pub struct Placed {
    pub gpu: String,
    pub cands: usize,
    pub gens: usize,
    /// The winner's figures on the GPU: wire, overlap, overhang, total.
    pub score: Vec<f64>,
    /// How many candidates were made free of overlap and measured, the least crowded taken.
    pub looked: usize,
    pub seconds: f64,
    pub legal: Legal,
    pub words: String,
    pub moved_parts: usize,
    /// The outline drawn round the parts, with `fit`.
    pub outline: Option<Outline>,
}

/// Place the unlocked parts of the board with `cands` candidates and `gens` generations; `say` is
/// given the lines a person reads on the way.
pub fn place(board: &mut Board, cands: usize, gens: usize, seed: u64, fit: bool, say: &mut dyn FnMut(String)) -> Result<Placed, String> {
    place_from(board, cands, gens, seed, fit, 0.0, say)
}

/// [`place`], and with `warm` above nothing from where the parts stand: every candidate starts
/// there, shaken by up to so many mm, and the run is a short one that keeps near (a trial, PCB-389).
pub fn place_from(board: &mut Board, cands: usize, gens: usize, seed: u64, fit: bool, warm: f64, say: &mut dyn FnMut(String)) -> Result<Placed, String> {
    place_how(board, cands, gens, seed, fit, &How { warm, ..Default::default() }, say)
}

/// What a placement is asked besides its size: the warm start of [`place_from`], and the trials
/// when the asker names them itself (the nets' charge, the parts at any angle: the texts a request
/// to place on the GPU carries, `job::Job::of`). Empty texts leave them to the environment.
#[derive(Default)]
pub struct How<'a> {
    pub warm: f64,
    pub charge: &'a str,
    pub angle: &'a str,
}

/// A candidate made legal: its rank (parts badly placed, then the crowding), the board, what was done to
/// make it legal, and the outline drawn for it.
type Candidate = ((usize, f64), Board, Legal, Option<Outline>);

/// Who answers a question in this process: given the question and a taker of the answer's lines.
pub type Driver = Box<dyn Fn(Json, &mut dyn FnMut(Json)) -> Result<(), String> + Send + Sync>;
static DRIVER: std::sync::OnceLock<Driver> = std::sync::OnceLock::new();

/// A program that carries the GPU's driver itself (the app) answers the questions in its own
/// process: it needs no pcbcraft-gpu beside it. Set once, at its start.
pub fn set_driver(d: Driver) {
    let _ = DRIVER.set(d);
}

/// The pins of different nets pushing each other apart, when nobody says how hard: on 32 boards of
/// people the routing left 229 nets open with it and the crowding's choice, 248 without it and 285
/// before both (PCB-511). Harder (10 or 30, or out to 60 mm) did no better.
const CHARGE: &str = "3,1,30";
/// It weighs every pin against every pin near it and was measured up to so many parts.
const CHARGE_PARTS: usize = 170;

/// [`place_from`] with the trials named.
pub fn place_how(board: &mut Board, cands: usize, gens: usize, seed: u64, fit: bool, how: &How, say: &mut dyn FnMut(String)) -> Result<Placed, String> {
    // The nets' charge factors, when the environment names their file (a trial, GitHub #34): they
    // go to pcbcraft-gpu with the problem.
    let net_q = super::netq::from_env()?.map(|t| super::netq::of_board(board, &t));
    let mut b = board.clone();
    let rows = super::rows::hold(&mut b);
    let mut pr = Problem::from_board_charged(&b, 1.0, &Default::default(), net_q.as_deref());
    if pr.n_movable() == 0 {
        return Err(super::rows::none_moves(rows));
    }
    if let Some(n) = super::rows::note(rows) {
        say(format!("  note     {n}"));
    }
    if let Some(n) = super::homes::homes(&b, &|i| pr.movable[i]).note(&b) {
        say(format!("  note     {n}"));
    }
    if let Some(n) = pr.trackless.note(&pr.refdes) {
        say(format!("  note     {n}"));
    }
    if let Some(a) = super::problem::around_of(how.angle) {
        pr.around = a;
    }
    if let Some(a) = super::problem::least_of(how.angle) {
        pr.aleast = a;
    }
    let (add, fill) = super::problem::halo_trial();
    if add != 0.0 || fill != super::problem::FILL {
        say(format!("  halo     a trial: {add:+.3} mm round every part, its room drawn in where the parts would take more than {:.0} % of the board", 100.0 * fill));
    }
    let (held, _) = pr.read(board);
    let t0 = std::time::Instant::now();
    let mut q = ask(&pr, &held, cands, gens, seed, how.warm);
    let own = how.warm == 0.0 && pr.np <= CHARGE_PARTS && std::env::var_os("PCBCRAFT_GPLACE_CHARGE").is_none();
    let charge = if how.charge.trim().is_empty() && own { CHARGE } else { how.charge };
    for (k, v) in [("charge", charge), ("angle", how.angle)] {
        if !v.trim().is_empty() {
            q.set(k, v.trim().into());
        }
    }
    let by_wire = std::env::var(PICK_ENV).is_ok_and(|v| v == "wire");
    if !by_wire {
        q.set("others", OTHERS.into());
    }
    let mut gpu = String::new();
    let mut answer = None;
    let mut failed = None;
    let num = |j: &Json, k: &str| j.get(k).and_then(|v| v.as_f64());
    let mut take = |j: Json| {
        if let Some(e) = j.get("error").and_then(|v| v.as_str()) {
            failed = Some(e.to_string());
        }
        if let Some(n) = j.get("gpu").and_then(|v| v.as_str()) {
            gpu = n.to_string();
        }
        if let Some(n) = j.get("note").and_then(|v| v.as_str()) {
            say(format!("  note     {n}"));
        }
        if let (Some(stage), Some(done)) = (j.get("stage").and_then(|v| v.as_str()), num(&j, "done")) {
            say(format!("  gpu      {:>3.0} %  {stage:<8} best wiring {:>8.1} mm, overlap {:>8.1} mm2", 100.0 * done, num(&j, "wire").unwrap_or(0.0), num(&j, "overlap").unwrap_or(0.0)));
        }
        if j.get("pos").is_some() {
            answer = Some(j);
        }
    };
    let ended = if let Some(driver) = DRIVER.get() {
        driver(q, &mut take).map_err(|e| format!("the GPU: {e}"))?;
        "in this process".to_string()
    } else {
        let exe = crate::service::program_beside("pcbcraft-gpu", GPU_EXE_ENV)
            .ok_or("pcbcraft-gpu, the program that places on the GPU, is neither beside pcbcraft nor on the path (PCBCRAFT_GPU names it); it comes with pcbcraft from 0.1.7 on. Without --gpu the processor places")?;
        let mut child = Command::new(&exe).arg("place").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
        let mut line = q.write();
        line.push('\n');
        // Closed after the question. An error here is the program's own to tell, below.
        if let Some(mut i) = child.stdin.take() {
            let _ = i.write_all(line.as_bytes());
        }
        for l in BufReader::new(child.stdout.take().ok_or("pcbcraft-gpu has no output")?).lines() {
            let l = l.map_err(|e| format!("pcbcraft-gpu: {e}"))?;
            if let Ok(j) = Json::parse(&l) {
                take(j);
            }
        }
        child.wait().map_err(|e| format!("pcbcraft-gpu: {e}"))?.to_string()
    };
    if let Some(e) = failed {
        return Err(format!("pcbcraft-gpu: {e}"));
    }
    let j = answer.ok_or_else(|| format!("pcbcraft-gpu ended without an answer ({ended})"))?;
    let nums = |j: &Json, k: &str| -> Vec<f64> { j.get(k).map(|a| a.as_arr().iter().filter_map(|x| x.as_f64()).collect()).unwrap_or_default() };
    // Every candidate made free of overlap and measured on the board: the one where the wires
    // want through the thick of the pins the least, of those with the fewest parts badly placed.
    // The GPU ranks by the wires' length alone, which does not tell what will route (PCB-511).
    let mut best: Option<Candidate> = None;
    let others: Vec<&Json> = j.get("others").map(|a| a.as_arr().iter().collect()).unwrap_or_default();
    let looked = 1 + others.len();
    for c in std::iter::once(&j).chain(others) {
        let mut pos: Vec<[f32; 2]> = nums(c, "pos").as_chunks::<2>().0.iter().map(|q| [q[0] as f32, q[1] as f32]).collect();
        let turn: Vec<u32> = nums(c, "turn").iter().map(|t| *t as u32 & 0xFFF).collect();
        let mut b = board.clone();
        let (legal, outline) = apply_candidate(&pr, &mut b, &mut pos, &turn, fit)?;
        let rank = (legal.stuck.len() + legal.close + legal.back.len() + legal.away, if looked > 1 { crate::crowd::crowd(&b) } else { 0.0 });
        if best.as_ref().is_none_or(|x| rank.0 < x.0.0 || rank.0 == x.0.0 && rank.1 < x.0.1) {
            best = Some((rank, b, legal, outline));
        }
    }
    let (_, placed, legal, outline) = best.ok_or("no candidate")?;
    *board = placed;
    Ok(Placed {
        gpu,
        cands: num(&j, "cands").unwrap_or(0.0) as usize,
        gens: num(&j, "gens").unwrap_or(0.0) as usize,
        score: nums(&j, "score"),
        looked,
        seconds: t0.elapsed().as_secs_f64(),
        words: legal.words(&pr),
        legal,
        moved_parts: pr.n_movable(),
        outline,
    })
}
