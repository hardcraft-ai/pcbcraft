// SPDX-License-Identifier: Apache-2.0
//! A trial (PCB-389): the placement asked again of the GPU while the board is
//! being routed. The nets are routed in stages, those with the shortest link first; between the
//! stages the parts no copper has come to yet are placed again on the GPU, the others standing
//! where they are with their copper in the way (as locked parts and locked copper are), and the
//! nets the copper joins completely without their charge (`Problem::from_board`): as the wires
//! are laid there is less that pushes apart, and what is still free may come nearer.
//!
//! `PCBCRAFT_FREE_REPLACE=stages[,cands[,gens[,keep][,warm=MM]]]` (the option `--replace`).
//!
//! `stages` 2 or more (3: the placement is asked again after a third and after two thirds of the
//! nets), `cands` and `gens` of each asking (128 and 2). The last stage routes the whole board
//! anew on the placement that came of it, with every pass, the rescue and the polish; with `keep`
//! it builds on the copper of the stages instead, which then stands as kept copper does. With
//! `warm=MM` an asking starts from where the free parts stand, shaken by up to so many mm, and is
//! a short run that keeps near (a quick proposal of a change); without it they start anywhere.
//!
//! An asking places as the environment says a placement on the GPU does: with the charge of
//! `PCBCRAFT_GPLACE_CHARGE`, and each net's factor from the file `PCBCRAFT_GPLACE_NETQ` names
//! (`gplace::netq`, the option `--net-charge`).

use super::{route_with, FreeOpts};
use crate::board::Board;
use crate::geom::Pt;
use crate::route::{self, IterStat, RouteParams, Router};

/// How the routing is staged.
pub struct Staged {
    pub stages: usize,
    pub cands: usize,
    pub gens: usize,
    pub keep: bool,
    pub warm: f64,
    /// How an asking places, when the parameters say it themselves: the nets' charge and the
    /// parts' angle as a placement on the GPU takes them. Empty: as the environment says.
    pub charge: String,
    pub angle: String,
}

/// The staging the parameters ask for, or else the environment.
pub fn staging(params: &RouteParams) -> Option<Staged> {
    let mut st = if params.replace.trim().is_empty() { from_env() } else { of(&params.replace) }?;
    (st.charge, st.angle) = (params.replace_charge.trim().to_string(), params.replace_angle.trim().to_string());
    Some(st)
}

/// The staging the environment asks for.
pub fn from_env() -> Option<Staged> {
    of(&std::env::var("PCBCRAFT_FREE_REPLACE").ok()?)
}

/// The staging a text asks for: `stages[,cands[,gens[,keep][,warm=MM]]]`, two stages at the least.
pub fn of(v: &str) -> Option<Staged> {
    let mut f = v.split(',').map(str::trim);
    let stages = f.next()?.parse::<usize>().ok().filter(|s| *s >= 2)?;
    let cands = f.next().and_then(|c| c.parse().ok()).unwrap_or(128);
    let gens = f.next().and_then(|g| g.parse().ok()).unwrap_or(2);
    let words: Vec<&str> = f.collect();
    let warm = words.iter().find_map(|w| w.strip_prefix("warm=")).and_then(|w| w.parse::<f64>().ok()).filter(|w| *w > 0.0).unwrap_or(0.0);
    Some(Staged { stages: stages.min(64), cands, gens, keep: words.contains(&"keep"), warm, charge: String::new(), angle: String::new() })
}

/// The nets the stages take, by their shortest link between two pads of different parts as the
/// passes of the router take them. Those a plane carries are left to the last stage: their vias
/// stand at nearly every part, and a part with nothing but those is still free to move.
fn order(board: &Board, params: &RouteParams) -> Vec<usize> {
    let pads = board.abs_pads();
    let mut keyed: Vec<(bool, f64, usize)> = route::nets_to_route(board, params)
        .into_iter()
        .map(|(net, plane)| {
            let at: Vec<(usize, Pt)> = pads.iter().filter(|p| p.net == net).map(|p| (p.part, p.shape.c)).collect();
            let mut short = f64::INFINITY;
            for (i, a) in at.iter().enumerate() {
                for b in &at[i + 1..] {
                    if a.0 != b.0 {
                        short = short.min(a.1.dist(b.1));
                    }
                }
            }
            (plane, short, net)
        })
        .collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
    keyed.into_iter().filter(|k| !k.0).map(|k| k.2).collect()
}

/// Per part: has copper of one of its nets come to one of its pads?
fn touched(board: &Board) -> Vec<bool> {
    let mut t = vec![false; board.parts.len()];
    for p in board.abs_pads() {
        if t[p.part] {
            continue;
        }
        let track = board.tracks.iter().any(|k| k.net == p.net && p.holds_end(k, k.width / 2.0));
        let via = board.vias.iter().any(|v| v.net == p.net && p.shape.sdf(v.pos) <= v.dia / 2.0);
        t[p.part] = track || via;
    }
    t
}

/// What an asking between two stages came to.
struct Asked {
    free: usize,
    moved: usize,
    wire: (f64, f64),
    seconds: f64,
    said: Option<String>,
}

/// Place the parts no copper has come to again on the GPU, all else standing: the other parts and
/// the copper are locked for the asking and as they were after it. The placement stays as it was
/// when the GPU has no answer or the board checks worse with it.
fn ask_again(board: &mut Board, st: &Staged, seed: u64) -> Asked {
    let t0 = std::time::Instant::now();
    let hit = touched(board);
    let was: (Vec<bool>, Vec<bool>, Vec<bool>) = (board.parts.iter().map(|p| p.locked).collect(), board.tracks.iter().map(|t| t.locked).collect(), board.vias.iter().map(|v| v.locked).collect());
    let free = board.parts.iter().enumerate().filter(|(i, p)| !p.locked && !hit[*i] && p.has_nets()).count();
    let before: Vec<(Pt, f64)> = board.parts.iter().map(|p| (p.pos, p.rot)).collect();
    let wire0 = board.airwire_length();
    let mut out = Asked { free, moved: 0, wire: (wire0, wire0), seconds: 0.0, said: None };
    if free == 0 {
        out.said = Some("no part is free of copper".into());
        return out;
    }
    let faults0 = crate::drc::check(board).count("clearance");
    for (i, p) in board.parts.iter_mut().enumerate() {
        p.locked |= hit[i];
    }
    board.tracks.iter_mut().for_each(|t| t.locked = true);
    board.vias.iter_mut().for_each(|v| v.locked = true);
    let how = crate::gplace::ask::How { warm: st.warm, charge: &st.charge, angle: &st.angle };
    let done = crate::gplace::ask::place_how(board, st.cands, st.gens, seed, false, &how, &mut |_| {});
    for (p, l) in board.parts.iter_mut().zip(&was.0) {
        p.locked = *l;
    }
    for (t, l) in board.tracks.iter_mut().zip(&was.1) {
        t.locked = *l;
    }
    for (v, l) in board.vias.iter_mut().zip(&was.2) {
        v.locked = *l;
    }
    let back = |board: &mut Board| {
        for (p, (pos, rot)) in board.parts.iter_mut().zip(&before) {
            (p.pos, p.rot) = (*pos, *rot);
        }
    };
    match done {
        Err(e) => {
            back(board);
            out.said = Some(e);
        }
        Ok(_) => {
            let faults = crate::drc::check(board).count("clearance");
            if faults > faults0 {
                back(board);
                out.said = Some(format!("the board would check worse with it (clearance {faults0} -> {faults}): the parts stay"));
            } else {
                out.moved = board.parts.iter().zip(&before).filter(|(p, (pos, rot))| p.pos.dist(*pos) > 1e-6 || (p.rot - rot).abs() > 1e-6).count();
                out.wire.1 = board.airwire_length();
            }
        }
    }
    out.seconds = t0.elapsed().as_secs_f64();
    out
}

/// Route the board in stages, the placement of the parts still free asked again between them.
pub fn route(board: &mut Board, params: &RouteParams, st: &Staged, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) -> Router {
    let all = order(board, params);
    // The copper stands in the way of the parts in pieces of a mm: the GPU weighs more blocks than for a bare board.
    if std::env::var_os("PCBCRAFT_GPLACE_BLOCKS").is_none() {
        std::env::set_var("PCBCRAFT_GPLACE_BLOCKS", "4000");
    }
    eprintln!("fluva: placement asked again while routing (a trial): {} stages, {} nets, {} candidates and {} generation(s) an asking{}", st.stages, all.len(), st.cands, st.gens, if st.keep { ", the last stage builds on the copper of the others" } else { "" });
    if st.warm > 0.0 {
        eprintln!("fluva: an asking starts from where the parts stand, shaken by up to {} mm", st.warm);
    }
    if let Some(f) = std::env::var_os(crate::gplace::netq::ENV).filter(|f| !f.is_empty()) {
        eprintln!("fluva: an asking gives each net's charge its factor from {} (a trial)", f.to_string_lossy());
    }
    // Whoever listens hears of the stages too, as round `s` of the stage "staged", and may stop
    // the run there: what is still open is then laid in one pass on the copper that stands.
    let mut stopped = false;
    for s in 1..st.stages {
        let upto = all.len() * s / st.stages;
        let mut p = params.clone();
        p.keep = true;
        p.only_nets = all[..upto].to_vec();
        let mut o = FreeOpts::of(&p);
        (o.passes, o.polish, o.centre, o.side) = (1, false, false, 1);
        o.rescue.rounds = 0;
        let mut open = 0;
        route_with(board, &p, &o, &mut |r, st| {
            open = st.missing;
            stopped |= !cb(r, &IterStat { stage: "staged", iter: s, ..st.clone() });
            !stopped
        });
        if stopped {
            eprintln!("fluva: stopped in stage {s} of {}", st.stages);
            break;
        }
        let a = ask_again(board, st, s as u64);
        eprintln!(
            "fluva: stage {s} of {}: {upto} nets tried, {open} link(s) of them open, {} tracks; {} part(s) free of copper, {} moved, airwires {:.1} -> {:.1} mm, {:.1} s{}",
            st.stages,
            board.tracks.len(),
            a.free,
            a.moved,
            a.wire.0,
            a.wire.1,
            a.seconds,
            a.said.map_or(String::new(), |w| format!(" ({w})"))
        );
    }
    if stopped {
        let mut p = params.clone();
        p.keep = true;
        p.only_nets = route::nets_to_route(board, params).into_iter().map(|n| n.0).collect();
        let mut o = FreeOpts::of(&p);
        (o.passes, o.polish) = (1, false);
        o.rescue.rounds = 0;
        return route_with(board, &p, &o, cb);
    }
    eprintln!("fluva: stage {} of {}: the whole board routed{}", st.stages, st.stages, if st.keep { ", on the copper of the stages before" } else { " anew on the placement that came of it" });
    if st.keep {
        let mut p = params.clone();
        p.keep = true;
        p.only_nets = route::nets_to_route(board, params).into_iter().map(|n| n.0).collect();
        super::route(board, &p, cb)
    } else {
        board.drop_copper();
        super::route(board, params, cb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The staging the parameters name (the app's fields), with how an asking places; a text
    /// with fewer than two stages asks for none.
    #[test]
    fn staging_of_the_parameters() {
        assert!(of("1").is_none() && of("x").is_none());
        let mut p = RouteParams { replace: "3".into(), replace_charge: " 3,1,30 ".into(), ..Default::default() };
        let st = staging(&p).unwrap();
        assert_eq!((st.stages, st.cands, st.gens, st.charge.as_str(), st.angle.as_str()), (3, 128, 2, "3,1,30", ""));
        (p.replace, p.replace_angle) = ("4,64,1".into(), "5".into());
        let st = staging(&p).unwrap();
        assert_eq!((st.stages, st.cands, st.gens, st.angle.as_str()), (4, 64, 1, "5"));
    }
}
