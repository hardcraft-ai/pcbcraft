// SPDX-License-Identifier: Apache-2.0
//! The free-geometry router: tracks laid by exact geometry, off any grid.
//!
//! Not written yet. What is here is its way in and its way out, so that everything round a
//! router (the command line, the queue, restore points, the app) can ask for it already.
//! `route::route` hands the board over when the parameters say `RouterKind::Free`; what was done
//! with it comes back as an [`Outcome`], which `Router::carrier` puts into the shape the rest of
//! the program reads a routing from. Until the router is written, [`route`] lays no copper and
//! reports every net it was given as open as it found it.

pub mod geom;
pub mod hull;
pub mod sites;
pub mod world;

use crate::board::{Board, Track, Via};
use crate::route::{self, IterStat, RouteParams, Router};
use std::time::Instant;

/// Why a net is open while the router is not written.
const NOT_YET: &str = "the free router lays no tracks yet";

/// What the free router did with one net.
#[derive(Clone, Debug, Default)]
pub struct NetOut {
    pub net: usize,
    /// Carried by a plane: its pads are joined to the plane, not by tracks to each other.
    pub plane: bool,
    /// Links still open.
    pub missing: usize,
    /// Why they are open, where the router has a word of its own for it. Empty: the reason is
    /// told from [`Outcome::walled`], as the grid router's is (fixed copper in the way, or
    /// other nets).
    pub why: String,
}

/// A routing by the free router, as it hands it back.
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    /// Every net it took on, joined or not, by rising number.
    pub nets: Vec<NetOut>,
    /// The copper it laid, none of it locked: what `route::lay` puts on the board, and what the
    /// carrier shows a viewer as the router's own.
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
    pub warnings: Vec<String>,
    /// Nets held up by fixed copper: (net, links) that stay open even if every other net gave way.
    pub walled: Vec<(usize, usize)>,
    /// The steps of the run, as the callback heard them.
    pub stats: Vec<IterStat>,
}

/// Route the board off the grid. `route::route` calls this after `route::clear_for`, so the
/// board is as the grid router would meet it: bare but for its locked copper, or, with
/// `params.keep`, with all its copper and only `params.only_nets` to lay. The callback hears of
/// every step with the result as it stands, and stops the run by answering false.
///
/// For now nothing is laid: the nets a router would take on are listed, what is open of each
/// is counted on the board as it stands, and that is what is told. The router that comes here
/// takes the place of everything between that list and the carrier.
pub fn route(board: &mut Board, params: &RouteParams, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) -> Router {
    let t0 = Instant::now();
    // What is open of each net, as the check counts it: the links that copper which stays
    // (locked, or kept) does not make already.
    let mut open = vec![0usize; board.nets.len()];
    for &(net, links) in &crate::drc::check(board).unconnected {
        if let Some(o) = open.get_mut(net) {
            *o += links;
        }
    }
    let nets: Vec<NetOut> = route::nets_to_route(board, params)
        .into_iter()
        .map(|(net, plane)| NetOut { net, plane, missing: open[net], why: if open[net] > 0 { NOT_YET.into() } else { String::new() } })
        .collect();
    let missing = nets.iter().map(|n| n.missing).sum();
    let mut out = Outcome {
        nets,
        warnings: vec!["the free router is not written yet: no tracks were laid, and every net is as open as it was (--router grid, the default, routes)".into()],
        ..Default::default()
    };
    // No copper yet; `lay` runs all the same, as the one place where a routing's copper joins
    // what stayed on the board. It answers how many tracks stayed, which `route::centred` wants:
    // whether tracks laid off a grid are then slid to the middle of their gaps is for the
    // router to settle once it lays some.
    route::lay(board, params, out.tracks.clone(), out.vias.clone());
    let st = IterStat { stage: "free", iter: 1, rerouted: 0, conflict_nets: 0, conflict_cells: 0, missing, length: 0.0, vias: 0, ms: t0.elapsed().as_millis() };
    out.stats.push(st.clone());
    let r = Router::carrier(board, params, out);
    // The one step there is, told at its end; nothing is left to stop.
    cb(&r, &st);
    r
}
