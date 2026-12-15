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
use crate::geom::Aabb;
use crate::json::Json;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

/// The pcbcraft-gpu program, when it is not beside this pcbcraft nor on the path.
pub const GPU_EXE_ENV: &str = "PCBCRAFT_GPU";

/// How a placement on the GPU went.
pub struct Placed {
    pub gpu: String,
    pub cands: usize,
    pub gens: usize,
    /// The winner's figures on the GPU: wire, overlap, overhang, total.
    pub score: Vec<f64>,
    pub seconds: f64,
    pub legal: Legal,
    pub words: String,
    pub moved_parts: usize,
    /// The outline drawn round the parts, with `fit`.
    pub outline: Option<Aabb>,
}

/// Place the unlocked parts of the board with `cands` candidates and `gens` generations; `say` is
/// given the lines a person reads on the way.
pub fn place(board: &mut Board, cands: usize, gens: usize, seed: u64, fit: bool, say: &mut dyn FnMut(String)) -> Result<Placed, String> {
    place_from(board, cands, gens, seed, fit, 0.0, say)
}

/// [`place`], and with `warm` above nothing from where the parts stand: every candidate starts
/// there, shaken by up to so many mm, and the run is a short one that keeps near (a trial, PCB-389).
pub fn place_from(board: &mut Board, cands: usize, gens: usize, seed: u64, fit: bool, warm: f64, say: &mut dyn FnMut(String)) -> Result<Placed, String> {
    let pr = Problem::from_board(board, 1.0);
    if pr.n_movable() == 0 {
        return Err("nothing on the board moves".into());
    }
    let exe = crate::service::program_beside("pcbcraft-gpu", GPU_EXE_ENV)
        .ok_or("pcbcraft-gpu, the program that places on the GPU, is neither beside pcbcraft nor on the path (PCBCRAFT_GPU names it); it comes with pcbcraft from 0.1.7 on. Without --gpu the processor places")?;
    let (held, _) = pr.read(board);
    let t0 = std::time::Instant::now();
    let mut child = Command::new(&exe).arg("place").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
    let mut line = ask(&pr, &held, cands, gens, seed, warm).write();
    line.push('\n');
    // Closed after the question. An error here is the program's own to tell, below.
    if let Some(mut i) = child.stdin.take() {
        let _ = i.write_all(line.as_bytes());
    }
    let mut gpu = String::new();
    let mut answer = None;
    let num = |j: &Json, k: &str| j.get(k).and_then(|v| v.as_f64());
    for l in BufReader::new(child.stdout.take().ok_or("pcbcraft-gpu has no output")?).lines() {
        let l = l.map_err(|e| format!("pcbcraft-gpu: {e}"))?;
        let Ok(j) = Json::parse(&l) else { continue };
        if let Some(e) = j.get("error").and_then(|v| v.as_str()) {
            let _ = child.wait();
            return Err(format!("pcbcraft-gpu: {e}"));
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
    }
    let status = child.wait().map_err(|e| format!("pcbcraft-gpu: {e}"))?;
    let j = answer.ok_or_else(|| format!("pcbcraft-gpu ended without an answer ({status})"))?;
    let nums = |k: &str| -> Vec<f64> { j.get(k).map(|a| a.as_arr().iter().filter_map(|x| x.as_f64()).collect()).unwrap_or_default() };
    let mut pos: Vec<[f32; 2]> = nums("pos").as_chunks::<2>().0.iter().map(|q| [q[0] as f32, q[1] as f32]).collect();
    let turn: Vec<u32> = nums("turn").iter().map(|t| *t as u32 & 0xFFF).collect();
    let (legal, outline) = apply_candidate(&pr, board, &mut pos, &turn, fit)?;
    Ok(Placed {
        gpu,
        cands: num(&j, "cands").unwrap_or(0.0) as usize,
        gens: num(&j, "gens").unwrap_or(0.0) as usize,
        score: nums("score"),
        seconds: t0.elapsed().as_secs_f64(),
        words: legal.words(&pr),
        legal,
        moved_parts: pr.n_movable(),
        outline,
    })
}
