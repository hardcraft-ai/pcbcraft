// SPDX-License-Identifier: Apache-2.0
//! Changes to a routed board that leave the rest of it alone.
//!
//! Moving a part by hand used to mean routing the board again. Here the part goes to its new
//! place, the tracks that went to it are taken up, and only its nets are routed again, around the
//! copper that stays.

use crate::board::{Board, NO_NET};
use crate::drc;
use crate::geom::Pt;
use crate::route::{self, IterStat, RouteParams, Router};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default)]
pub struct MoveReport {
    /// Nets of the part that were routed again.
    pub nets: Vec<usize>,
    pub tracks_removed: usize,
    pub vias_removed: usize,
    pub tracks_added: usize,
    pub vias_added: usize,
    /// Nets that did not get through, with the links missing.
    pub open: Vec<(usize, usize)>,
    pub ms: u128,
}

fn key(p: Pt) -> (i64, i64) {
    ((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64)
}

/// Move a part and give it its tracks back. Refuses, leaving the board as it was, when the part
/// would lie on another part or too near copper of another net: making room there is a decision
/// for a person. `to` is the new position of the footprint's origin, `rot` its new rotation.
pub fn move_part(board: &mut Board, index: usize, to: Pt, rot: f64, params: &RouteParams, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) -> Result<MoveReport, String> {
    let t0 = std::time::Instant::now();
    if index >= board.parts.len() {
        return Err("no such part".into());
    }
    let before = board.clone();
    let name = board.parts[index].refdes.clone();
    let old_pads: Vec<(usize, crate::geom::RBox, u32)> = before.abs_pads().into_iter().filter(|p| p.part == index).map(|p| (p.net, p.shape, p.layers)).collect();
    let nets: Vec<usize> = {
        let mut v: Vec<usize> = old_pads.iter().map(|p| p.0).filter(|&n| n != NO_NET).collect();
        v.sort();
        v.dedup();
        v
    };

    // Take up the copper that went to the part. A net carried by tracks alone comes up whole. Of
    // a plane net only the lumps that hang on the part's pads: the rest of the net has its own
    // vias to the plane and stays.
    let mut gone_tracks: HashSet<usize> = HashSet::new();
    let mut gone_vias: HashSet<usize> = HashSet::new();
    for &net in &nets {
        let ts: Vec<usize> = (0..board.tracks.len()).filter(|&i| board.tracks[i].net == net).collect();
        let vs: Vec<usize> = (0..board.vias.len()).filter(|&i| board.vias[i].net == net).collect();
        if before.plane_layers(net) == 0 {
            gone_tracks.extend(ts);
            gone_vias.extend(vs);
            continue;
        }
        // Copper hangs together where track ends and vias meet at a point.
        let mut at: HashMap<(i64, i64), Vec<(bool, usize)>> = HashMap::new();
        for &i in &ts {
            at.entry(key(board.tracks[i].a)).or_default().push((true, i));
            at.entry(key(board.tracks[i].b)).or_default().push((true, i));
        }
        for &i in &vs {
            at.entry(key(board.vias[i].pos)).or_default().push((false, i));
        }
        let on_pad = |p: Pt, layers: u32| old_pads.iter().any(|(n, shape, pl)| *n == net && pl & layers != 0 && shape.sdf(p) <= 1e-6);
        let mut stack: Vec<Pt> = Vec::new();
        for &i in &ts {
            let t = &board.tracks[i];
            if on_pad(t.a, 1 << t.layer) || on_pad(t.b, 1 << t.layer) {
                stack.extend([t.a, t.b]);
                gone_tracks.insert(i);
            }
        }
        for &i in &vs {
            if on_pad(board.vias[i].pos, u32::MAX) {
                stack.push(board.vias[i].pos);
                gone_vias.insert(i);
            }
        }
        while let Some(p) = stack.pop() {
            for &(is_track, i) in at.get(&key(p)).map(|v| v.as_slice()).unwrap_or(&[]) {
                if is_track {
                    if gone_tracks.insert(i) {
                        stack.extend([board.tracks[i].a, board.tracks[i].b]);
                    }
                } else {
                    gone_vias.insert(i);
                }
            }
        }
    }
    let (n_tracks, n_vias) = (board.tracks.len(), board.vias.len());
    let mut i = 0;
    board.tracks.retain(|_| {
        i += 1;
        !gone_tracks.contains(&(i - 1))
    });
    let mut i = 0;
    board.vias.retain(|_| {
        i += 1;
        !gone_vias.contains(&(i - 1))
    });

    board.parts[index].pos = to;
    board.parts[index].rot = rot;

    // Does it fit? Against the board with the part where it was and its copper taken up alike,
    // so that only what the move itself does is counted.
    let mut was = before.clone();
    was.tracks = board.tracks.clone();
    was.vias = board.vias.clone();
    let (then, now) = (drc::check(&was), drc::check(board));
    let worse = |kind: &str| now.count(kind) > then.count(kind);
    let refusal = if worse("courtyard") {
        Some(format!("{name} would lie on another part there"))
    } else if worse("clearance") {
        Some(format!("{name} would lie too near copper of another net there"))
    } else if worse("edge") {
        Some(format!("{name} would lie too near the board edge there"))
    } else if worse("keepout") {
        Some(format!("{name} would lie in a keep-out area there"))
    } else {
        None
    };
    if let Some(why) = refusal {
        *board = before;
        return Err(why);
    }

    let mut p = params.clone();
    p.keep = true;
    p.only_nets = nets.clone();
    let (kept_tracks, kept_vias) = (board.tracks.len(), board.vias.len());
    let router = route::route(board, &p, cb);
    Ok(MoveReport {
        nets,
        tracks_removed: n_tracks - kept_tracks,
        vias_removed: n_vias - kept_vias,
        tracks_added: board.tracks.len() - kept_tracks,
        vias_added: board.vias.len() - kept_vias,
        open: router.failed(),
        ms: t0.elapsed().as_millis(),
    })
}
