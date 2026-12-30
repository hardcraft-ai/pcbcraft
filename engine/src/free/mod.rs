// SPDX-License-Identifier: Apache-2.0
//! The free-geometry router: tracks laid by exact geometry, off any grid (PCB-62).
//!
//! `route::route` hands the board over when the parameters say `RouterKind::Free`; what was done
//! with it comes back as an [`Outcome`], which `Router::carrier` puts into the shape the rest of the
//! program reads a routing from.
//!
//! The parts: `world` (the obstacles and the two exact questions, may a piece go here, may a via
//! stand here), `hull` (where a search turns round what is in its way), `sites` (where a via may
//! stand), `search` (A* over a lazy visibility graph), and here the control (design.md §5).
//!
//! The control keeps the world and the paths laid in it; there is no fixed list of connections. A
//! pass takes the nets in turn (planes first, then those that failed the pass before, then by their
//! shortest open link) and joins each net's smallest piece to the rest, the pieces counted from the
//! copper every time. A search may cross copper laid in this run for other nets at a price (rip-up
//! with priced conflicts and the "least invalid routing" of Finch et al., DAC 1985): the crossing
//! is then a transaction. The paths crossed are taken up, with the paths of their nets that hang on
//! them, the new path is laid, the nets taken up are routed again at once (three levels of such
//! eviction deep at most, eight searches in all), and the whole is kept only if the links open on
//! the board, and after them the cost of its copper, fell; else every step is undone from the
//! journal and the link stays open, needing the room of the nets it would have moved. So the links
//! open never rise and the copper as it stands is always the best found. A path moved once in a
//! pass stands for the rest of it. Passes go on while they close links; where a search ran out of
//! casts it gets twice as many in the next pass. When no more close, a sweep takes each path up in
//! turn and searches again at the second stage's prices, keeping what is cheaper.
//!
//! What it promises (legal by construction, design.md §1): every piece and via goes in through the
//! world after its query said yes, is asked again as it is laid (a miss takes the whole path up, L3),
//! and the result is judged at the end by the board's own check, the hole-to-hole rule KiCad holds
//! and a keep-out test as strict as KiCad's: a path in any fault is taken back and said so. What is
//! left open is told net by net with the reason, counted from the copper itself, as the check counts.
//!
//! Costs (S8): the grid router's defaults of `via_cost` 2 and `dir_penalty` 1 make the free router
//! spend vias to avoid the diagonals that are its advantage, so it has its own, [`FREE_VIA_COST`] and
//! [`FREE_DIR_PENALTY`]. It reads `RouteParams::via_cost` and `dir_penalty` only where they differ from
//! the grid router's defaults, that is, where someone set them: [`FreeOpts::of`]. A value set to just
//! the grid default reads as not set; that is the one price of keeping `RouteParams` as it is.

pub mod field;
#[cfg(not(target_arch = "wasm32"))]
pub mod replace;
pub mod terrain;
pub mod geom;
pub mod hull;
pub mod search;
pub mod sites;
pub mod world;

use self::hull::Hulls;
use self::search::{Angles, Attach, Costs, Fail, Found, Search, Spent, Task};
use self::sites::SitePool;
use self::world::{Core, Hits, Kind, World, HUG};
use crate::board::{AbsPad, Board, Keepout, PadKind, Track, Via, NO_NET};
use crate::drc;
use self::geom::snap_pt;
use crate::geom::{dist_pt_seg, dist_seg_seg, point_in_poly, Aabb, Pt};
use crate::route::{self, IterStat, RouteParams, Router};
use std::collections::{BTreeMap, BTreeSet};
use crate::clock::Instant;

/// The free router's own price of a via, mm of track (S8). Measured in step 4 on the seven PGM2023
/// placements: 2.5 left 15 % fewer links open than 3.5 for 5 % more vias, still about two thirds
/// of the vias the grid router lays.
pub const FREE_VIA_COST: f64 = 2.5;
/// The free router's own price of running across a layer's direction (S8). In step 4's sweep
/// 0.1, 0.3 and 1 differed by less than one run differs from the next with another via price.
pub const FREE_DIR_PENALTY: f64 = 0.3;
/// Casts one search may spend (S6).
pub const CASTS: usize = 30_000;
/// Vias in one path at most (S3).
pub const MAX_VIAS: usize = 4;
/// The callback hears of the run at least this often, in searches.
pub const TICK: usize = 2000;
/// The most casts one search may be given, after doubling pass by pass (S6).
pub const CASTS_MAX: usize = 120_000;
/// Casts the passes may spend, every search and via test counted; then they stop.
pub const RUN_CASTS: usize = 15_000_000;
/// Casts the polish sweep may spend beyond the passes'.
pub const POLISH_CASTS: usize = 5_000_000;
/// Passes at most (and no more than `RouteParams::max_iter`).
pub const PASSES: usize = 8;
/// How deep one eviction may lead to the next within a transaction.
pub const CASCADE: usize = 3;
/// Searches one transaction may spend routing again what it took up.
pub const TX_SEARCHES: usize = 8;
/// Runs side by side unless `--jobs` says otherwise: a fixed number, so that the result is the same
/// on every machine (fewer cores take longer). Measured on the seven PGM2023 placements: one run
/// leaves 86 links open, three side by side 74, six 71, ten 65 (each about as long as one run on
/// a machine of ten cores).
pub const SIDE: usize = 10;
/// The variants there are ([`FreeOpts::variants`]).
pub const VARIANTS: usize = 10;
/// A link shorter than this is searched without a cost field (a trial, PCB-375), mm.
pub const FIELD_FROM: f64 = 3.0;
/// The rescue after the passes: searches a transaction may spend, how deep its evictions may
/// lead, rounds at most, and the casts it may spend in all.
pub const RESCUE_TX_SEARCHES: usize = 24;
pub const RESCUE_CASCADE: usize = 8;
pub const RESCUE_ROUNDS: usize = 4;
pub const RESCUE_CASTS: usize = 8_000_000;
/// The rescue's prices of moving copper, as a share of the passes', and the weight of the
/// distance still to go in its searches ([`HEURISTIC`] in the passes).
pub const RESCUE_PRICE: f64 = 1.0;
pub const RESCUE_WEIGHT: f64 = 1.2;
/// The weight of the distance still to go in a search (`Costs::weight`).
pub const HEURISTIC: f64 = 1.2;

/// The limits of the rescue after the passes.
#[derive(Clone, Copy, Debug)]
pub struct Rescue {
    /// Rounds at most; 0: no rescue.
    pub rounds: usize,
    /// Searches a transaction may spend.
    pub searches: usize,
    /// How deep its evictions may lead.
    pub depth: usize,
    /// Casts it may spend in all.
    pub casts: usize,
    /// Its prices of moving copper, as a share of the passes'.
    pub price: f64,
    /// The weight of the distance still to go in its searches.
    pub weight: f64,
}

impl Default for Rescue {
    fn default() -> Rescue {
        Rescue { rounds: RESCUE_ROUNDS, searches: RESCUE_TX_SEARCHES, depth: RESCUE_CASCADE, casts: RESCUE_CASTS, price: RESCUE_PRICE, weight: RESCUE_WEIGHT }
    }
}
/// The polish sweep's price of a via and of running across a layer's direction, where the
/// parameters keep the grid router's defaults.
pub const FREE_OPT_VIA_COST: f64 = 5.0;
pub const FREE_OPT_DIR_PENALTY: f64 = 0.1;
/// How far inside copper of its net a path must reach to be cut there, mm: an end this deep in a
/// track, via or pad is joined to it as KiCad joins them (an end point inside the other's copper).
const DEEP: f64 = 0.01;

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

/// What the router spent and met, over the run.
#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub searches: usize,
    pub found: usize,
    pub failed_budget: usize,
    pub failed_walled: usize,
    pub failed_nothing: usize,
    /// Paths a cast at laying refused (taken up whole, L3).
    pub lay_misses: usize,
    /// Paths taken back by the final check.
    pub taken_back: usize,
    pub casts: usize,
    pub via_casts: usize,
    pub expansions: usize,
    pub nodes: usize,
    /// Of the first things in the way the failed searches met: pads, kept copper, the edge,
    /// keep-outs, banned layers.
    pub walled_by: [usize; 5],
    /// Of the things met by failed searches: fixed, and copper laid for other connections.
    pub met_fixed: usize,
    pub met_laid: usize,
    pub sites_pooled: usize,
    pub search_ms: u128,
    pub acute_corners: usize,
    /// Tracks KiCad would call dangling on the board as FLUVA hands it back.
    pub kicad_dangling: usize,
    /// Passes run.
    pub passes: usize,
    /// Crossings of other nets' copper tried as transactions, and of those undone.
    pub transactions: usize,
    pub rollbacks: usize,
    /// Paths taken up for another net's path in transactions kept, with those hanging on them.
    pub evictions: usize,
    /// The deepest eviction led to in a transaction kept or not.
    pub max_cascade: usize,
    /// Paths the polish sweep searched again, and of those laid anew.
    pub polish_tried: usize,
    pub polish_kept: usize,
    /// Pieces out of pads (stubs) no path met, taken up.
    pub stubs_taken: usize,
    /// Paths cut short at their first touch of their net's copper.
    pub trimmed: usize,
    /// Runs side by side, and which of them was kept (0: the first).
    pub side: (usize, usize),
    /// Cost fields worked out, and the time they took.
    pub fields: usize,
    pub field_ms: u128,
    /// Escapes planned before the run, and of those kept.
    pub escapes: (usize, usize),
    /// Rounds of the rescue run, and the links it joined.
    pub rescue_rounds: usize,
    pub rescued: usize,
    /// In the rescue: searches, those that ran out of casts, transactions, those undone.
    pub rescue_spent: [usize; 4],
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
    pub profile: Profile,
    /// Tracks of the board as it was handed over (by index) that the router took up: pieces out
    /// of pads that no path met.
    pub taken_up: Vec<usize>,
    /// The vias in pads planned before routing that no path came to, as REF.PAD, all off the board:
    /// those whose net is open, with the via, for the command to lay again at its very end (the way
    /// into a walled ball for a later run; GitHub #28), and those whose net was joined without it.
    pub in_pad_kept: Vec<(String, Via)>,
    pub in_pad_joined: Vec<String>,
}

/// The free router's own settings, from the routing parameters.
#[derive(Clone, Debug)]
pub struct FreeOpts {
    pub angles: Angles,
    pub via_cost: f64,
    pub dir_penalty: f64,
    pub casts: usize,
    pub max_vias: usize,
    /// Passes at most.
    pub passes: usize,
    /// Whether copper laid for other nets may be crossed and moved (false: one pass, as laid).
    pub evict: bool,
    /// The polish sweep: whether it runs, and its prices.
    pub polish: bool,
    pub opt_via_cost: f64,
    pub opt_dir_penalty: f64,
    /// Tracks slid to the middle of their gaps after (`route::centred`, by `RouteParams::centre`).
    pub centre: bool,
    /// The rescue after the passes.
    pub rescue: Rescue,
    /// The escapes of dense parts and the vias in pads named (`--in-pad`, `--learn`), as the grid
    /// router plans them, laid before the run (`PCBCRAFT_FREE_ESCAPES=0` leaves them out, for trials).
    pub escapes: bool,
    /// The weight of the distance still to go in the searches ([`HEURISTIC`]).
    pub weight: f64,
    /// The cost round what is fixed as the searches' estimate: its raster's cell (None: none),
    /// and how much more than `weight` it weighs.
    pub field: Option<f64>,
    pub field_weight: f64,
    /// Runs side by side, each a variant of these settings ([`FreeOpts::variants`]); the best is
    /// kept. 1: this one alone.
    pub side: usize,
    /// Stirs the order of the nets in a pass (0: none): each net's shortest link is taken as up to
    /// a third longer or shorter, by a number made of the net and this.
    pub stir: u64,
    /// Layer balance (a trial, GitHub #34; `PCBCRAFT_FREE_BALANCE=beta`, the option `--balance`):
    /// before each net every layer for tracks costs its own cost times 1 + beta · (the copper
    /// area on it − that on the emptiest such layer) / the mean of them, so that the copper goes
    /// where there is least of it. 0: the layers cost what they cost, as before.
    pub balance: f64,
}

impl FreeOpts {
    /// The settings for a run with these parameters: the free router's own prices unless the
    /// parameters carry others than the grid router's defaults.
    pub fn of(p: &RouteParams) -> FreeOpts {
        let grid = RouteParams::default();
        FreeOpts {
            // A trial (PCB-395): tracks in any direction, asked for by the parameters or by
            // PCBCRAFT_FREE_ANGLES=any.
            angles: if p.any_angle || std::env::var("PCBCRAFT_FREE_ANGLES").is_ok_and(|v| v == "any") { Angles::Any } else { Angles::Oct45 },
            via_cost: if p.via_cost != grid.via_cost { p.via_cost } else { FREE_VIA_COST },
            dir_penalty: if p.dir_penalty != grid.dir_penalty { p.dir_penalty } else { FREE_DIR_PENALTY },
            casts: casts_of_env().map_or(CASTS, |c| c.0),
            max_vias: MAX_VIAS,
            passes: PASSES.min(p.max_iter.max(1)),
            evict: true,
            polish: p.optimize_passes > 0,
            opt_via_cost: if p.opt_via_cost != grid.opt_via_cost { p.opt_via_cost } else { FREE_OPT_VIA_COST },
            opt_dir_penalty: if p.opt_dir_penalty != grid.opt_dir_penalty { p.opt_dir_penalty } else { FREE_OPT_DIR_PENALTY },
            centre: p.centre,
            rescue: rescue_of_env().unwrap_or_default(),
            escapes: std::env::var("PCBCRAFT_FREE_ESCAPES").map_or(true, |v| v != "0"),
            weight: env_f64("PCBCRAFT_FREE_WEIGHT").unwrap_or(HEURISTIC),
            field: env_f64("PCBCRAFT_FREE_FIELD").filter(|&c| c > 0.0),
            field_weight: env_f64("PCBCRAFT_FREE_FIELD_W").unwrap_or(1.0),
            side: env_f64("PCBCRAFT_FREE_SIDE").map_or(if p.rescue_jobs > 0 { p.rescue_jobs.min(VARIANTS) } else { SIDE }, |v| (v.max(1.0) as usize).min(VARIANTS)),
            stir: env_f64("PCBCRAFT_FREE_STIR").map_or(0, |v| v as u64),
            balance: env_f64("PCBCRAFT_FREE_BALANCE").filter(|b| *b > 0.0 && b.is_finite()).unwrap_or(0.0),
        }
    }
}

fn env_f64(name: &str) -> Option<f64> {
    std::env::var(name).ok().and_then(|v| v.parse().ok())
}

impl FreeOpts {
    /// The settings of `side` runs side by side: these first, then others that weigh the distance
    /// still to go differently, with and without the cost round what is fixed. On a dense board a
    /// small change moves which links stay open both ways; of several runs the best is kept.
    pub fn variants(&self) -> Vec<FreeOpts> {
        let mut out = vec![self.clone()];
        let others: [(f64, Option<f64>, f64, u64); 9] = [
            (HEURISTIC, Some(0.2), 1.4, 0),
            (HEURISTIC, Some(0.2), 1.0, 0),
            (HEURISTIC, None, 1.0, 1),
            (HEURISTIC, Some(0.2), 1.4, 2),
            (1.5, None, 1.0, 0),
            (HEURISTIC, None, 1.0, 3),
            (HEURISTIC, Some(0.2), 1.0, 4),
            (1.5, Some(0.2), 1.4, 5),
            (HEURISTIC, None, 1.0, 6),
        ];
        for (w, f, fw, stir) in others {
            if out.len() >= self.side {
                break;
            }
            let o = FreeOpts { weight: w, field: f, field_weight: fw, stir, side: 1, ..self.clone() };
            if !out.iter().any(|x| x.weight == o.weight && x.field == o.field && x.field_weight == o.field_weight && x.stir == o.stir) {
                out.push(o);
            }
        }
        out
    }
}

/// `PCBCRAFT_FREE_CASTS=first,most`: a search's casts in the first pass and at most, for trials.
fn casts_of_env() -> Option<(usize, usize)> {
    let v = std::env::var("PCBCRAFT_FREE_CASTS").ok()?;
    let n: Vec<usize> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    (n.len() == 2).then(|| (n[0], n[1]))
}

/// `PCBCRAFT_FREE_RESCUE=rounds,searches,depth,casts,price,weight`: the rescue's limits, for
/// trials (a developer's switch, like `PCBCRAFT_FREE_PROFILE`).
fn rescue_of_env() -> Option<Rescue> {
    let v = std::env::var("PCBCRAFT_FREE_RESCUE").ok()?;
    let n: Vec<f64> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    (n.len() == 6).then(|| Rescue { rounds: n[0] as usize, searches: n[1] as usize, depth: n[2] as usize, casts: n[3] as usize, price: n[4], weight: n[5] })
}

/// Route the board off the grid. `route::route` calls this after `route::clear_for`, so the
/// board is as the grid router would meet it: bare but for its locked copper, or, with
/// `params.keep`, with all its copper and only `params.only_nets` to lay. The callback hears of
/// the run with the result as it stands, and stops it by answering false.
pub fn route(board: &mut Board, params: &RouteParams, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) -> Router {
    route_with(board, params, &FreeOpts::of(params), cb)
}

/// [`route`] with the free router's settings given.
pub fn route_with(board: &mut Board, params: &RouteParams, opts: &FreeOpts, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) -> Router {
    route_profiled(board, params, opts, cb).0
}

/// [`route_with`], with what the run spent and met.
pub fn route_profiled(board: &mut Board, params: &RouteParams, opts: &FreeOpts, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) -> (Router, Profile) {
    let t0 = Instant::now();
    // The escapes of dense parts and the vias in pads named, planned by the grid router as it plans
    // its own (one code for both routers): copper of their nets from here, which the run builds on.
    // Balls of fine-pitch parts that have no way out on the bare board, walled by the part's own
    // balls: what `--learn` finds round by round, known before any routing. They are named for a
    // via in the pad as if given with --in-pad (issue #28).
    let walled = walled_balls(board, params);
    let named;
    let pp: &RouteParams = if walled.is_empty() {
        params
    } else {
        named = RouteParams { in_pad: params.in_pad.iter().cloned().chain(walled.iter().cloned()).collect(), ..params.clone() };
        &named
    };
    let planner = opts.escapes.then(|| Router::new(board, pp));
    let escapes = planner.as_ref().map(|g| g.escapes()).unwrap_or_default();
    let (nt, nv) = (board.tracks.len(), board.vias.len());
    for (tracks, via) in &escapes {
        board.tracks.extend(tracks.iter().cloned());
        board.vias.push(via.clone());
    }
    if opts.balance > 0.0 {
        eprintln!("fluva: layer balance {}: a layer for tracks costs more the more copper it holds (a trial)", opts.balance);
    }
    let mut variants = opts.variants();
    // A web page has one thread: the first variant alone there.
    if cfg!(target_arch = "wasm32") {
        variants.truncate(1);
    }
    let mut out = if variants.len() <= 1 {
        let mut run = Run::new(board, params, variants.first().unwrap_or(opts));
        run.route_all(cb, t0);
        run.final_check();
        run.outcome(t0)
    } else {
        // The first on this thread, telling the callback as it goes; the others beside it.
        let b: &Board = board;
        let (first, others) = std::thread::scope(|s| {
            let hands: Vec<_> = variants[1..]
                .iter()
                .map(|o| {
                    s.spawn(move || {
                        let mut run = Run::new(b, params, o);
                        run.route_all(&mut |_, _| true, t0);
                        run.final_check();
                        run.outcome(t0)
                    })
                })
                .collect();
            let mut run = Run::new(b, params, &variants[0]);
            run.route_all(cb, t0);
            run.final_check();
            let first = run.outcome(t0);
            (first, hands.into_iter().filter_map(|h| h.join().ok()).collect::<Vec<Outcome>>())
        });
        let score = |o: &Outcome| (o.nets.iter().map(|n| n.missing).sum::<usize>(), o.vias.len(), (o.tracks.iter().map(|t| t.a.dist(t.b)).sum::<f64>() * 1000.0) as i64);
        let mut best = first;
        let mut which = 0;
        for (i, o) in others.into_iter().enumerate() {
            if score(&o) < score(&best) {
                best = o;
                which = i + 1;
            }
        }
        best.profile.side = (variants.len(), which);
        best
    };
    // The escapes come off the board again; those a path came to go with the router's copper.
    board.tracks.truncate(nt);
    board.vias.truncate(nv);
    take_escapes(board, &escapes, &mut out);
    // Pieces out of pads that no path met go: they would end in nothing.
    let mut gone = out.taken_up.clone();
    gone.sort_unstable();
    for &i in gone.iter().rev() {
        if i < board.tracks.len() {
            board.tracks.remove(i);
        }
    }
    let kept = route::lay(board, params, out.tracks.clone(), out.vias.clone());
    // Tracks slid to the middle of the gaps they pass, as the grid router's are (it keeps their
    // directions and puts all back when the board checks worse). A net that so gets a track KiCad
    // calls dangling has its tracks back where they were laid.
    let laid = if opts.centre { Some(board.clone()) } else { None };
    let mut centred = if opts.centre { route::centred(board, params, kept) } else { Default::default() };
    if let (Some(laid), true) = (laid, centred.moved > 0) {
        if !give_back(board, &laid, false).is_empty() {
            let (now, was) = (faults(board), faults(&laid));
            if now.0 > was.0 || now.1 > was.1 {
                board.tracks = laid.tracks;
                centred = crate::centre::CentreReport { undone: true, ..Default::default() };
            }
        }
    }
    if centred.moved > 0 {
        out.tracks = board.tracks[kept..].to_vec();
    }
    let missing: usize = out.nets.iter().map(|n| n.missing).sum();
    // The last word, with the copper as it is written, in the name of the stage that ran last (the
    // polish sweep, or the last pass): it is not a round of its own.
    let (stage, iter) = out.stats.iter().rev().find(|s| s.stage != "fluva").map_or(("negotiate", out.profile.passes.max(1)), |s| (s.stage, s.iter));
    let st = IterStat {
        stage,
        iter,
        rerouted: out.profile.found,
        conflict_nets: 0,
        conflict_cells: 0,
        missing,
        length: out.tracks.iter().map(|t| t.a.dist(t.b)).sum(),
        vias: out.vias.len(),
        ms: t0.elapsed().as_millis(),
    };
    out.stats.push(st.clone());
    // Layer balance (a trial): how the board's tracks came to lie on the layers for tracks.
    if opts.balance > 0.0 {
        let roles = route::roles_for(board, params);
        let on = |l: usize| board.tracks.iter().filter(|t| t.layer == l).map(|t| t.a.dist(t.b)).sum::<f64>();
        let each: Vec<String> = (0..board.layers.len()).filter(|&l| roles.get(l) != Some(&route::LayerRole::Plane)).map(|l| format!("{} {:.0}", board.layers[l], on(l))).collect();
        eprintln!("fluva: layer balance: tracks on the board, mm: {}", each.join(", "));
    }
    if std::env::var_os("PCBCRAFT_FREE_PROFILE").is_some() {
        for l in profile_lines(&out) {
            eprintln!("{l}");
        }
    }
    let profile = out.profile.clone();
    let (kept_vias, joined) = (std::mem::take(&mut out.in_pad_kept), std::mem::take(&mut out.in_pad_joined));
    let mut r = Router::carrier(board, params, out);
    if let Some(g) = &planner {
        r.in_pad_of(g);
        (r.in_pad_kept, r.in_pad_joined) = (kept_vias, joined);
        // What was said of the balls named here is the router's own business: only those the
        // user named are told of.
        r.in_pad_missed.retain(|m| params.in_pad.iter().any(|w| m.starts_with(&format!("{w}:"))));
    }
    r.centred = centred;
    cb(&r, &st);
    (r, profile)
}

/// The balls of fine-pitch parts (`link::fine_ball`) that a track of their class cannot leave on
/// the board without its routed copper: every way out ends within 1.5 mm, at the part's other
/// balls or what else is fixed. As REF.PAD, those not named already.
fn walled_balls(board: &Board, params: &RouteParams) -> Vec<String> {
    if params.fanout_pitch <= 0.0 {
        return Vec::new();
    }
    let mut bare = board.clone();
    bare.tracks.retain(|t| t.locked);
    bare.vias.retain(|v| v.locked);
    let pads = bare.abs_pads();
    let mut count = vec![0usize; bare.nets.len()];
    for q in &pads {
        if q.net < count.len() {
            count[q.net] += 1;
        }
    }
    let mut out = Vec::new();
    for q in &pads {
        if q.net == crate::board::NO_NET || count[q.net] < 2 || bare.zone_layers(q.net) != 0 {
            continue;
        }
        if params.keep && !params.only_nets.contains(&q.net) {
            continue;
        }
        if !crate::link::fine_ball(&bare, q.part, q.pad, params.fanout_pitch) {
            continue;
        }
        let name = format!("{}.{}", bare.parts[q.part].refdes, bare.parts[q.part].pads[q.pad].name);
        if params.in_pad.contains(&name) {
            continue;
        }
        let width = bare.class_of(q.net).track_width.min((2.0 * q.shape.hx.min(q.shape.hy)).max(bare.rules.track_width));
        let ex = crate::room::exits(&bare, q.part, q.pad, width, 0.5);
        if ex.iter().all(|e| e.blocked.is_some() || e.free < 1.5) {
            out.push(name);
        }
    }
    out
}

/// The escapes a path of the run came to, put at the head of the router's copper; the others are
/// left out. One is used where a track or via the run laid for its net ends on its stub or its via,
/// or where it is a plane net's via down to its plane. Should the board so have more links open
/// than with every escape, every escape goes in.
/// A via in a pad nothing came to goes too, and is told with the outcome: where its net is left
/// open the command lays it again when all else is done (`link::lay_kept`). Left on the board
/// here it would stand in the way of the rounds after this one and of what they measure.
fn take_escapes(board: &Board, escapes: &[(Vec<Track>, Via)], out: &mut Outcome) {
    if escapes.is_empty() {
        return;
    }
    let nl = board.layers.len();
    let planes = board.plane_layer_mask();
    // A path that ends on the escape's own pad came to the pad, not to the escape.
    let pads = board.abs_pads();
    let start = |(tracks, via): &(Vec<Track>, Via)| tracks.first().map_or(via.pos, |t| t.a);
    let pad_of: Vec<Option<usize>> = escapes.iter().map(|e| pads.iter().position(|q| q.net == e.1.net && q.shape.sdf(start(e)) <= 1e-6)).collect();
    // The ends of the router's copper of a net, with the layers they are on.
    let ends: Vec<(usize, Pt, u32)> = out
        .tracks
        .iter()
        .flat_map(|t| [(t.net, t.a, 1u32 << t.layer), (t.net, t.b, 1u32 << t.layer)])
        .chain(out.vias.iter().map(|w| (w.net, w.pos, w.layer_mask(nl))))
        .collect();
    // Per escape, what of it is kept: its tracks as far as the router's copper came to them, and
    // its via where copper on another layer came to it (or it is a plane net's way down).
    let kept: Vec<(Vec<Track>, Option<Via>)> = escapes
        .iter()
        .zip(&pad_of)
        .map(|((tracks, via), &pad)| {
            let own = tracks.first().map_or_else(|| pad.map_or(0, |i| pads[i].layers), |t| 1u32 << t.layer);
            let on_pad = |p: Pt, m: u32| pad.is_some_and(|i| pads[i].layers & m != 0 && pads[i].shape.sdf(p) <= 1e-6);
            let at_via = |p: Pt, m: u32| via.layer_mask(nl) & m != 0 && p.dist(via.pos) <= via.dia / 2.0 + 1e-6;
            let down = via.layer_mask(nl) & planes & board.zone_layers(via.net) != 0;
            // Used: copper on another layer comes to it, or copper on its own layer ends on its ring
            // and not in its middle (the via joins it there; the tidying after leads it in).
            let via_used = down
                || ends.iter().any(|&(n, p, m)| n == via.net && ((m & !own != 0 && at_via(p, m & !own)) || (m & own != 0 && !on_pad(p, m) && at_via(p, m) && p.dist(via.pos) > 1e-6)));
            if via_used {
                return (tracks.clone(), Some(via.clone()));
            }
            // How far along the stub the router's copper came to it (on the stub's layer).
            let total: f64 = tracks.iter().map(|t| t.a.dist(t.b)).sum();
            let mut far = 0.0f64;
            for &(n, p, m) in &ends {
                if n != via.net || m & own == 0 || on_pad(p, m) {
                    continue;
                }
                if at_via(p, m) {
                    far = far.max(total);
                    continue;
                }
                let mut s0 = 0.0;
                for t in tracks {
                    let len = t.a.dist(t.b);
                    if dist_pt_seg(p, t.a, t.b) <= t.width / 2.0 + 1e-6 && len > 1e-9 {
                        let u = ((p - t.a).dot(t.b - t.a) / (len * len)).clamp(0.0, 1.0);
                        far = far.max(s0 + u * len);
                    }
                    s0 += len;
                }
            }
            let mut cut = Vec::new();
            let mut s0 = 0.0;
            for t in tracks {
                let len = t.a.dist(t.b);
                if far <= s0 + 1e-9 {
                    break;
                }
                if far >= s0 + len - 1e-9 {
                    cut.push(t.clone());
                } else {
                    let q = snap_pt(t.a + (t.b - t.a) * ((far - s0) / len));
                    cut.push(Track { b: q, ..t.clone() });
                }
                s0 += len;
            }
            (cut, None)
        })
        .collect();
    let with = |all: bool| -> (Vec<Track>, Vec<Via>) {
        let mut t: Vec<Track> = Vec::new();
        let mut v: Vec<Via> = Vec::new();
        for (e, k) in escapes.iter().zip(&kept) {
            if all {
                t.extend(e.0.iter().cloned());
                v.push(e.1.clone());
            } else {
                t.extend(k.0.iter().cloned());
                v.extend(k.1.iter().cloned());
            }
        }
        t.extend(out.tracks.iter().cloned());
        v.extend(out.vias.iter().cloned());
        (t, v)
    };
    let open_with = |t: &[Track], v: &[Via]| {
        let mut b = board.clone();
        b.tracks.extend(t.iter().cloned());
        b.vias.extend(v.iter().cloned());
        drc::check(&b).airwires.len()
    };
    let (mut t, mut v) = with(false);
    if kept.iter().zip(escapes).any(|(k, e)| k.1.is_none() || k.0.len() != e.0.len()) {
        let (ta, va) = with(true);
        if open_with(&t, &v) > open_with(&ta, &va) {
            (t, v) = (ta, va);
        }
    }
    // The vias in pads (no stub: the via is the pad's way down) that went, told by whether the net
    // is open with them gone.
    let gone: Vec<usize> = (0..escapes.len()).filter(|&i| escapes[i].0.is_empty() && pad_of[i].is_some() && !v.iter().any(|w| w.net == escapes[i].1.net && w.pos.dist(escapes[i].1.pos) < 1e-6)).collect();
    if !gone.is_empty() {
        let mut b = board.clone();
        b.tracks.extend(t.iter().cloned());
        b.vias.extend(v.iter().cloned());
        let open: std::collections::HashSet<usize> = drc::check(&b).airwires.iter().map(|w| w.2).collect();
        for i in gone {
            let q = &pads[pad_of[i].unwrap()];
            let name = format!("{}.{}", board.parts[q.part].refdes, board.parts[q.part].pads[q.pad].name);
            if open.contains(&escapes[i].1.net) {
                out.in_pad_kept.push((name, escapes[i].1.clone()));
            } else {
                out.in_pad_joined.push(name);
            }
        }
    }
    out.profile.escapes = (escapes.len(), v.len() - out.vias.len());
    out.tracks = t;
    out.vias = v;
}

/// The profile of a run as lines of text (`PCBCRAFT_FREE_PROFILE=1` prints them).
pub fn profile_lines(out: &Outcome) -> Vec<String> {
    let p = &out.profile;
    let per = |x: usize| if p.searches > 0 { x as f64 / p.searches as f64 } else { 0.0 };
    let open: usize = out.nets.iter().map(|n| n.missing).sum();
    vec![
        format!(
            "fluva: {} passes, {} searches ({} found, {} budget, {} walled, {} nothing), {} lay misses, {} taken back; open {open}, {} vias, {:.1} mm",
            p.passes,
            p.searches,
            p.found,
            p.failed_budget,
            p.failed_walled,
            p.failed_nothing,
            p.lay_misses,
            p.taken_back,
            out.vias.len(),
            out.tracks.iter().map(|t| t.a.dist(t.b)).sum::<f64>()
        ),
        format!(
            "fluva: side by side {} kept #{}; escapes {} kept of {}; {} transactions, {} rolled back, {} paths evicted, cascade depth {} at most; rescue {} round(s), {} link(s) joined ({} searches, {} out of casts, {} transactions, {} undone); polish {} of {} kept; {} stubs taken up, {} paths cut at their net's copper",
            p.side.0, p.side.1, p.escapes.1, p.escapes.0, p.transactions, p.rollbacks, p.evictions, p.max_cascade, p.rescue_rounds, p.rescued, p.rescue_spent[0], p.rescue_spent[1], p.rescue_spent[2], p.rescue_spent[3], p.polish_kept, p.polish_tried, p.stubs_taken, p.trimmed
        ),
        format!(
            "fluva: per search {:.0} casts, {:.0} via casts, {:.0} expansions, {:.0} nodes; {} ms searching, {} fields in {} ms; {} sites pooled; acute corners {}, dangling as KiCad sees it {}",
            per(p.casts),
            per(p.via_casts),
            per(p.expansions),
            per(p.nodes),
            p.search_ms,
            p.fields,
            p.field_ms,
            p.sites_pooled,
            p.acute_corners,
            p.kicad_dangling
        ),
        format!(
            "fluva: failed searches met first: pads {}, kept copper {}, edge {}, keep-outs {}, banned layers {}; fixed {} / laid {}",
            p.walled_by[0], p.walled_by[1], p.walled_by[2], p.walled_by[3], p.walled_by[4], p.met_fixed, p.met_laid
        ),
    ]
}

/// After a pass that moves FLUVA's copper once it is laid (tighten, centred): the nets that came
/// out of it with a track KiCad calls dangling that they did not have as routed, and with `corners`
/// those with an acute corner they did not have, get their copper as routed back, again until none
/// has. (A trunk pulled straight loses the end point that a short piece joining it from the side
/// was nearer; KiCad then gives the trunk to the piece's far end, [`drc::kicad_dangling`].) Where
/// the two boards have as many tracks (the pass only slid them), each track of such a net is put
/// back in its place; else the net's tracks and vias are taken out and the routed ones put in.
/// The nets given back.
pub fn give_back(after: &mut Board, routed: &Board, corners: bool) -> Vec<usize> {
    let acute = |x: &Board| -> BTreeSet<(usize, usize, (i64, i64))> {
        if !corners {
            return BTreeSet::new();
        }
        drc::check(x).corners.iter().filter(|c| c.acute).map(|c| (c.net, c.layer, key(c.at))).collect()
    };
    let dangling = |x: &Board| -> BTreeMap<usize, usize> {
        let mut m = BTreeMap::new();
        for (i, _) in drc::kicad_dangling(x) {
            *m.entry(x.tracks[i].net).or_insert(0) += 1;
        }
        m
    };
    let (was_acute, was_dangling) = (acute(routed), dangling(routed));
    let in_place = after.tracks.len() == routed.tracks.len();
    let mut back: Vec<usize> = Vec::new();
    for _ in 0..6 {
        let mut blame: BTreeSet<usize> = acute(after).difference(&was_acute).map(|c| c.0).collect();
        blame.extend(dangling(after).into_iter().filter(|(n, k)| *k > was_dangling.get(n).copied().unwrap_or(0)).map(|(n, _)| n));
        blame.retain(|n| !back.contains(n));
        if blame.is_empty() {
            break;
        }
        if in_place {
            for (t, r) in after.tracks.iter_mut().zip(&routed.tracks) {
                if blame.contains(&r.net) {
                    *t = r.clone();
                }
            }
        } else {
            after.tracks.retain(|t| !blame.contains(&t.net));
            after.vias.retain(|v| !blame.contains(&v.net));
            after.tracks.extend(routed.tracks.iter().filter(|t| blame.contains(&t.net)).cloned());
            after.vias.extend(routed.vias.iter().filter(|v| blame.contains(&v.net)).cloned());
        }
        back.extend(blame);
    }
    back
}

/// A path laid: the copper of one search, its connection id, net and the world's items, the
/// points it was laid along, and the paths of its net its ends stood on when it was laid.
#[derive(Clone, Debug)]
struct PathRec {
    conn: u32,
    net: usize,
    items: Vec<u32>,
    alive: bool,
    pts: Vec<(Pt, usize)>,
    land: Option<Pt>,
    hangs: Vec<u32>,
}

/// A piece of the net's copper, joined by touch.
#[derive(Clone, Debug)]
struct Comp {
    items: Vec<u32>,
    pads: usize,
    landed: bool,
}

/// A step of a transaction, to be undone.
#[derive(Clone, Copy, Debug)]
enum Op {
    Laid(usize),
    Ripped(usize),
}

/// A transaction: what it did, what the nets it touched had open before, what its copper cost
/// changed by, the searches it spent.
#[derive(Default, Debug)]
struct Tx {
    ops: Vec<Op>,
    before: BTreeMap<usize, usize>,
    cost: f64,
    searches: usize,
    /// Connections laid in it: hard to its own searches.
    laid: BTreeSet<u32>,
    /// Nets of the paths it took up.
    ripped: Vec<usize>,
    depth: usize,
}

/// How one attempt at a link of a net ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Link {
    /// Nothing left to join (or every piece tried).
    Nothing,
    Joined,
    Failed,
}

struct Run<'b> {
    board: &'b Board,
    params: &'b RouteParams,
    opts: FreeOpts,
    pads: Vec<AbsPad>,
    keepouts: Vec<Keepout>,
    w: World,
    hulls: Hulls,
    pool: SitePool,
    costs: Costs,
    /// The polish sweep's costs.
    opt_costs: Costs,
    /// World items per net: pads, tracks, vias.
    net_items: Vec<Vec<u32>>,
    /// Pad item → the stub that leaves it (kept copper from the pad's middle to a free end).
    stub_of_pad: BTreeMap<u32, u32>,
    /// Stub track item → (its end on the pad, its free end).
    stubs: BTreeMap<u32, (Pt, Pt)>,
    /// Stubs the router may take up when nothing meets them (laid by `route_whole` for it).
    stub_ok: BTreeSet<u32>,
    /// The world item of the board's first track.
    track0: usize,
    taken_up: Vec<usize>,
    paths: Vec<PathRec>,
    /// Connection id → index into `paths`.
    path_of: BTreeMap<u32, usize>,
    next_conn: u32,
    /// Layers both the roles and the board take for planes.
    agreed: u32,
    /// The board's plane layers, as the check reads them.
    bpm: u32,
    /// Zone index → its piece (zones of one net overlapping on a plane layer are one).
    zone_piece: Vec<usize>,
    nets: Vec<(usize, bool)>,
    /// Per net: carried by a plane both masks agree on.
    plane: BTreeMap<usize, bool>,
    why: BTreeMap<usize, String>,
    /// Per net: a failed search of it met copper laid for other connections.
    met_laid: BTreeSet<usize>,
    /// Connections that stand for the rest of the pass (laid again after an eviction).
    frozen: BTreeSet<u32>,
    /// Per net: how often its copper was taken up for another's.
    evicted: BTreeMap<usize, usize>,
    /// Per net: the casts its searches may spend this pass.
    budget: BTreeMap<usize, usize>,
    /// Nets whose searches ran out of casts this pass.
    ran_out: BTreeSet<usize>,
    /// The most casts a search may be given ([`CASTS_MAX`]).
    casts_max: usize,
    prof: Profile,
    warnings: Vec<String>,
    base: (usize, usize),
    stopped: bool,
    ticks: Vec<IterStat>,
    last_tick: usize,
    /// The pass running (0 before the first).
    pass: usize,
    /// Searches a transaction may spend, and the depth its evictions may lead to: [`TX_SEARCHES`]
    /// and [`CASCADE`], more in the rescue.
    tx_searches: usize,
    cascade_depth: usize,
    /// The casts spent when the polish sweep began.
    polish_from: usize,
    /// The raster of fixed things the searches' cost fields are worked out on (a trial).
    fixed_map: Option<field::FixedMap>,
    /// The charges' terrain (a trial, PCB-387: PCBCRAFT_FREE_CHARGE).
    terrain: Option<terrain::Terrain>,
    /// The pours a track of another net would cut.
    pours: Option<route::Pours>,
    /// The rescue is on: getting through comes before going round pours.
    links_first: bool,
    /// The prices of moving copper, as a share of the passes' (less in the rescue).
    price_share: f64,
    /// The layers' costs as the parameters give them: what the layer balance starts from.
    layer_base: Vec<f64>,
}

/// Faults the router answers for on a board: clearance, edge, keep-out, via beside a pad (the
/// check's) and hole-to-hole (KiCad's).
fn faults(b: &Board) -> (usize, usize) {
    let r = drc::check(b);
    let holes = r.count("hole_to_hole");
    (r.faults() - holes, holes)
}

fn find(uf: &mut [usize], mut i: usize) -> usize {
    while uf[i] != i {
        uf[i] = uf[uf[i]];
        i = uf[i];
    }
    i
}

fn unite(uf: &mut [usize], a: usize, b: usize) {
    let (ra, rb) = (find(uf, a), find(uf, b));
    if ra != rb {
        uf[ra.max(rb)] = ra.min(rb);
    }
}

/// The key the check gives a point: its place to 1e-4 mm.
fn key(p: Pt) -> (i64, i64) {
    ((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64)
}

impl<'b> Run<'b> {
    fn new(board: &'b Board, params: &'b RouteParams, opts: &FreeOpts) -> Run<'b> {
        let w = World::new(board, params);
        let roles = route::roles_for(board, params);
        let nl = board.layers.len();
        let layer: Vec<f64> = (0..nl).map(|l| params.layer_cost.get(l).copied().unwrap_or(1.0).max(1.0)).collect();
        let layer_base = layer.clone();
        let costs = Costs { angles: opts.angles, via: opts.via_cost, dir_penalty: opts.dir_penalty, turn: params.turn_cost, layer, roles: roles.clone(), casts: opts.casts, max_vias: opts.max_vias, depth: 3, goals: 3, weight: opts.weight };
        let opt_costs = Costs { via: opts.opt_via_cost, dir_penalty: opts.opt_dir_penalty, ..costs.clone() };
        // Clusters: gaps a track of the board's own width and clearance does not pass.
        let gap = board.rules.track_width + 2.0 * board.rules.clearance + 2.0 * HUG;
        let hulls = Hulls::new(&w, gap);
        let mut net_items = vec![Vec::new(); board.nets.len().max(1)];
        for (i, it) in w.items().iter().enumerate() {
            if it.net != NO_NET && it.net < net_items.len() && matches!(it.kind, Kind::Pad { .. } | Kind::Track { .. } | Kind::Via { .. }) {
                if matches!(it.kind, Kind::Pad { kind: PadKind::NpThru, .. }) {
                    continue;
                }
                net_items[it.net].push(i as u32);
            }
        }
        let bpm = board.plane_layer_mask();
        let agreed = route::plane_mask_of(&roles) & bpm;
        // Zone pieces as the check joins them.
        let nz = board.zones.len();
        let mut zone_piece: Vec<usize> = (0..nz).collect();
        for a in 0..nz {
            for b in a + 1..nz {
                let (za, zb) = (&board.zones[a], &board.zones[b]);
                let inside = |x: &crate::board::Zone, y: &crate::board::Zone| x.polys.iter().flatten().any(|p| y.polys.iter().any(|poly| point_in_poly(*p, poly)));
                if za.net == zb.net && za.layers & zb.layers & bpm != 0 && (inside(za, zb) || inside(zb, za)) {
                    unite(&mut zone_piece, a, b);
                }
            }
        }
        let nets = route::nets_to_route(board, params);
        let plane = nets.iter().map(|&(n, p)| (n, p && agreed & board.zone_layers(n) != 0)).collect();
        let pads = board.abs_pads();
        let track0 = pads.len();
        let mut run = Run {
            board,
            params,
            opts: opts.clone(),
            pads,
            keepouts: board.abs_keepouts(),
            w,
            hulls,
            pool: SitePool::default(),
            costs,
            opt_costs,
            net_items,
            stub_of_pad: BTreeMap::new(),
            stubs: BTreeMap::new(),
            stub_ok: BTreeSet::new(),
            track0,
            taken_up: Vec::new(),
            paths: Vec::new(),
            path_of: BTreeMap::new(),
            next_conn: 1,
            agreed,
            bpm,
            zone_piece,
            nets,
            plane,
            why: BTreeMap::new(),
            met_laid: BTreeSet::new(),
            frozen: BTreeSet::new(),
            evicted: BTreeMap::new(),
            budget: BTreeMap::new(),
            ran_out: BTreeSet::new(),
            casts_max: casts_of_env().map_or(CASTS_MAX, |c| c.1),
            prof: Profile::default(),
            warnings: Vec::new(),
            base: faults(board),
            stopped: false,
            ticks: Vec::new(),
            last_tick: 0,
            pass: 0,
            tx_searches: TX_SEARCHES,
            cascade_depth: CASCADE,
            polish_from: 0,
            fixed_map: None,
            terrain: None,
            pours: route::Pours::new(board, params, &roles),
            links_first: false,
            price_share: 1.0,
            layer_base,
        };
        run.terrain = terrain::Terrain::from_env(&run.w, &|net| run.plane.get(&net).copied().unwrap_or(false));
        if let Some(t) = &run.terrain {
            eprintln!("fluva: {}", t.says());
        }
        if let Some(cell) = opts.field {
            let narrow = board.classes.iter().map(|c| c.track_width).fold(board.rules.track_width, f64::min);
            let close = board.classes.iter().map(|c| c.clearance).fold(board.rules.clearance, f64::min);
            let via = board.classes.iter().map(|c| c.via_dia).fold(board.rules.via_dia, f64::min);
            run.fixed_map = Some(field::FixedMap::new(&run.w, cell, narrow / 2.0 + close, via / 2.0 + close));
        }
        run.find_stubs();
        // The stubs `route_whole` laid for this run, by their free ends: those it may take up.
        if !params.keep && !params.stub_ends.is_empty() {
            for (&t, &(pe, fe)) in &run.stubs {
                let net = run.w.item(t).net;
                let named = |p: Pt| params.stub_ends.contains(&(key(p).0, key(p).1, net));
                let i = t as usize - run.track0;
                if i < board.tracks.len() && board.tracks[i].locked && (named(fe) || named(pe)) {
                    run.stub_ok.insert(t);
                }
            }
        }
        run
    }

    /// Kept tracks that leave a pad of their net from its middle and end free a little way out:
    /// the straight pieces `entries::stubs` lays before routing. Such a pad is met at the stub's
    /// free end only (§5, Terminals).
    fn find_stubs(&mut self) {
        for net in 0..self.net_items.len() {
            let items = self.net_items[net].clone();
            for &t in &items {
                let it = self.w.item(t);
                let (Core::Seg(a, b), Kind::Track { .. }) = (&it.core, &it.kind) else { continue };
                if !it.fixed || a.dist(*b) > 3.0 || a.dist(*b) < 1e-6 {
                    continue;
                }
                let lbit = it.layers;
                let pad_at = |p: Pt| items.iter().copied().find(|&q| matches!(self.w.item(q).kind, Kind::Pad { .. }) && self.w.item(q).layers & lbit != 0 && self.w.item(q).centre().dist(p) < 1e-6);
                for (pe, fe) in [(*a, *b), (*b, *a)] {
                    let Some(pad) = pad_at(pe) else { continue };
                    if self.free_end(net, t, fe, lbit) {
                        self.stub_of_pad.entry(pad).or_insert(t);
                        self.stubs.insert(t, (pe, fe));
                        break;
                    }
                }
            }
        }
    }

    /// Whether nothing of the net but track `t` is at point `e` on the layers `lbit`.
    fn free_end(&self, net: usize, t: u32, e: Pt, lbit: u32) -> bool {
        self.net_items[net].iter().all(|&q| {
            if q == t {
                return true;
            }
            let x = self.w.item(q);
            if !x.alive || x.layers & lbit == 0 {
                return true;
            }
            match (&x.core, &x.kind) {
                (Core::Seg(a, b), Kind::Track { .. }) => a.dist(e) > 1e-4 && b.dist(e) > 1e-4,
                (Core::Pt(p), Kind::Via { .. }) => p.dist(e) > 1e-4,
                (_, Kind::Pad { .. }) => self.pads[self.pad_index(q)].shape.sdf(e) > 0.0,
                _ => true,
            }
        })
    }

    fn pad_index(&self, item: u32) -> usize {
        match self.w.item(item).kind {
            Kind::Pad { pad, .. } => pad,
            _ => unreachable!(),
        }
    }

    /// The layers a net may lay tracks on.
    fn usable(&self, net: usize) -> u32 {
        self.w.routable() & self.w.rules.layers_of(net)
    }

    /// Copper to copper as the check measures it, for two items of one net.
    fn gap(&self, a: u32, b: u32) -> f64 {
        let (x, y) = (self.w.item(a), self.w.item(b));
        let rank = |k: &Kind| match k {
            Kind::Pad { .. } => 0,
            Kind::Track { .. } => 1,
            _ => 2,
        };
        let (x, y, a, b) = if (rank(&x.kind), a) <= (rank(&y.kind), b) { (x, y, a, b) } else { (y, x, b, a) };
        let width = |it: &world::Item| match it.kind {
            Kind::Track { sag } => 2.0 * (it.r - sag),
            _ => 2.0 * it.r,
        };
        match (&x.core, &y.core, &x.kind, &y.kind) {
            (_, _, Kind::Pad { .. }, Kind::Pad { .. }) => {
                let (p, q) = (&self.pads[self.pad_index(a)], &self.pads[self.pad_index(b)]);
                p.shape.sdf(q.shape.c) - q.shape.hx.min(q.shape.hy)
            }
            (_, Core::Seg(c, d), Kind::Pad { .. }, _) => self.pads[self.pad_index(a)].shape.dist_seg(*c, *d) - width(y) / 2.0,
            (_, Core::Pt(v), Kind::Pad { .. }, _) => self.pads[self.pad_index(a)].shape.sdf(*v) - y.r,
            (Core::Seg(p, q), Core::Seg(c, d), _, _) => dist_seg_seg(*p, *q, *c, *d) - (width(x) + width(y)) / 2.0,
            (Core::Seg(p, q), Core::Pt(v), _, _) => dist_pt_seg(*v, *p, *q) - width(x) / 2.0 - y.r,
            (Core::Pt(p), Core::Pt(v), _, _) => p.dist(*v) - x.r - y.r,
            _ => f64::INFINITY,
        }
    }

    /// The pieces of a net's copper, joined as the check joins them: by touch on a shared layer,
    /// through a zone on a plane layer, through a pour. Each with how many pads it holds and
    /// whether it lands on an agreed plane.
    fn components(&self, net: usize) -> Vec<Comp> {
        let items: Vec<u32> = self.net_items[net].iter().copied().filter(|&i| self.w.item(i).alive).collect();
        let n = items.len();
        let nz = self.board.zones.len();
        let fills: Vec<(usize, usize)> = (0..nz).filter(|&z| self.board.zones[z].net == net).flat_map(|z| (0..self.board.zones[z].fills.len()).map(move |f| (z, f))).collect();
        let mut uf: Vec<usize> = (0..n + nz + fills.len()).collect();
        for i in 0..n {
            let x = self.w.item(items[i]);
            for j in i + 1..n {
                let y = self.w.item(items[j]);
                if x.layers & y.layers == 0 || x.bb.gap(&y.bb) > 1e-6 {
                    continue;
                }
                if self.gap(items[i], items[j]) <= 1e-6 {
                    unite(&mut uf, i, j);
                }
            }
        }
        let mut landed = vec![false; n];
        let plane_layers = self.board.zone_layers(net) & self.bpm;
        for (i, &id) in items.iter().enumerate() {
            let x = self.w.item(id);
            let (at, layers) = match x.kind {
                Kind::Via { .. } => (x.centre(), x.layers),
                Kind::Pad { kind: PadKind::Thru, .. } => (x.centre(), self.bpm),
                Kind::Pad { .. } => (x.centre(), x.layers),
                _ => continue,
            };
            for l in (0..self.board.layers.len()).filter(|l| layers & plane_layers & (1 << l) != 0) {
                if let Some(z) = self.board.zone_at(at, l, &self.keepouts).filter(|&z| self.board.zones[z].net == net) {
                    let piece = self.zone_piece[z];
                    unite(&mut uf, i, n + piece);
                    if self.agreed & (1 << l) != 0 {
                        landed[i] = true;
                    }
                }
            }
            // Pours the file holds: what stands in one is joined through it.
            for (k, &(z, f)) in fills.iter().enumerate() {
                let (l, poly) = &self.board.zones[z].fills[f];
                let on = x.layers & (1 << l) != 0 || matches!(x.kind, Kind::Pad { kind: PadKind::Thru, .. });
                if on && point_in_poly(at, poly) {
                    unite(&mut uf, i, n + nz + k);
                }
            }
        }
        for (i, &id) in items.iter().enumerate() {
            if let (Core::Seg(a, b), Kind::Track { .. }) = (&self.w.item(id).core, &self.w.item(id).kind) {
                for (k, &(z, f)) in fills.iter().enumerate() {
                    let (l, poly) = &self.board.zones[z].fills[f];
                    if self.w.item(id).layers & (1 << l) != 0 && (point_in_poly(*a, poly) || point_in_poly(*b, poly)) {
                        unite(&mut uf, i, n + nz + k);
                    }
                }
            }
        }
        let mut by_root: BTreeMap<usize, Comp> = BTreeMap::new();
        for (i, &id) in items.iter().enumerate() {
            let r = find(&mut uf, i);
            let c = by_root.entry(r).or_insert(Comp { items: Vec::new(), pads: 0, landed: false });
            c.items.push(id);
            c.landed |= landed[i];
            if matches!(self.w.item(id).kind, Kind::Pad { .. }) {
                c.pads += 1;
            }
        }
        let mut comps: Vec<Comp> = by_root.into_values().collect();
        // Landed through the plane: every piece the plane joins stands on it.
        comps.sort_by_key(|c| c.items[0]);
        comps
    }

    /// Links open on a net, as the check counts them: its pieces with pads, less one.
    fn open(&self, net: usize) -> usize {
        let comps = self.components(net);
        let pads: usize = comps.iter().map(|c| c.pads).sum();
        if pads < 2 {
            return 0;
        }
        comps.iter().filter(|c| c.pads > 0).count().saturating_sub(1)
    }

    /// Where a path may start from (or, `target`, end on) a piece of the net.
    fn attaches(&self, net: usize, comp: &Comp, ci: usize, target: bool) -> Vec<Attach> {
        let usable = self.usable(net);
        let all = (1u32 << self.w.layers()) - 1;
        let mut out = Vec::new();
        let key = |p: Pt| ((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64);
        for &id in &comp.items {
            let x = self.w.item(id);
            match (&x.core, &x.kind) {
                (Core::Rect(r), Kind::Pad { kind, .. }) => {
                    if self.stub_of_pad.contains_key(&id) || *kind == PadKind::NpThru {
                        continue;
                    }
                    let layers = x.layers & usable;
                    if layers == 0 {
                        continue;
                    }
                    let shape = &self.pads[self.pad_index(id)].shape;
                    let axis = if (shape.hx - shape.hy).abs() < 1e-6 && shape.r >= shape.hx.min(shape.hy) - 1e-6 {
                        Pt::default()
                    } else if r.ex >= r.ey {
                        Pt::new(r.cos, -r.sin)
                    } else {
                        Pt::new(r.sin, r.cos)
                    };
                    out.push(Attach { p: r.c, layers, dir: Pt::default(), axis, seg: None, comp: ci });
                }
                (Core::Pt(p), Kind::Via { .. }) => out.push(Attach { p: *p, layers: all & usable, dir: Pt::default(), axis: Pt::default(), seg: None, comp: ci }),
                (Core::Seg(a, b), Kind::Track { .. }) => {
                    let layers = x.layers & usable;
                    if layers == 0 {
                        continue;
                    }
                    if let Some(&(pe, fe)) = self.stubs.get(&id) {
                        if self.free_end(net, id, fe, x.layers) {
                            out.push(Attach { p: fe, layers, dir: search::unit_of(fe - pe), axis: Pt::default(), seg: None, comp: ci });
                        }
                        continue;
                    }
                    for (e, o) in [(*a, *b), (*b, *a)] {
                        let on_pad_or_via = comp.items.iter().any(|&q| {
                            let y = self.w.item(q);
                            y.layers & x.layers != 0
                                && match y.kind {
                                    Kind::Pad { .. } => self.pads[self.pad_index(q)].shape.sdf(e) <= 0.0,
                                    Kind::Via { .. } => y.centre().dist(e) < 1e-4,
                                    _ => false,
                                }
                        });
                        let ends = comp
                            .items
                            .iter()
                            .filter(|&&q| {
                                let y = self.w.item(q);
                                y.layers == x.layers && matches!((&y.core, &y.kind), (Core::Seg(c, d), Kind::Track { .. }) if key(*c) == key(e) || key(*d) == key(e))
                            })
                            .count();
                        if on_pad_or_via {
                            if !self.stubs.values().any(|s| s.0.dist(e) < 1e-6) {
                                out.push(Attach { p: e, layers, dir: Pt::default(), axis: Pt::default(), seg: None, comp: ci });
                            }
                        } else if ends == 1 {
                            out.push(Attach { p: e, layers, dir: search::unit_of(e - o), axis: Pt::default(), seg: None, comp: ci });
                        }
                    }
                    if target {
                        out.push(Attach { p: *a, layers, dir: Pt::default(), axis: Pt::default(), seg: Some((*a, *b)), comp: ci });
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// One search, first in the window round the link, then, where that was walled, the board.
    #[allow(clippy::too_many_arguments)]
    fn search(&mut self, net: usize, sources: Vec<Attach>, targets: Vec<Attach>, land: Option<&dyn Fn(Pt) -> bool>, prices: Option<&[f64]>, casts: usize) -> Result<Found, Fail> {
        let t0 = Instant::now();
        let mut window = Aabb::empty();
        for s in &sources {
            window.add(s.p);
        }
        let mut d = 0.0;
        if let Some((dd, q)) = sources.iter().flat_map(|s| targets.iter().map(move |t| (s.p.dist(t.point_of(s.p)), t.point_of(s.p)))).min_by(|a, b| a.0.total_cmp(&b.0)) {
            window.add(q);
            d = dd;
        }
        let window = if window.is_empty() { None } else { Some(window.grow(5.0f64.max(d / 2.0))) };
        let mut task = Task {
            net,
            h: self.w.rules.width(net) / 2.0,
            sources,
            targets,
            land,
            window,
            layers: self.usable(net),
            vias_ok: !self.w.rules.no_vias(net),
            prices,
            casts,
            field: None,
            field_weight: self.opts.field_weight,
            terrain: self.terrain.as_ref(),
            // A net whose search ran out once is first of all to get through, as in the rescue;
            // the polish weighs the pours for every net again.
            pours: self.pours.as_ref().filter(|_| self.polish_from > 0 || !(self.links_first || self.budget.contains_key(&net))),
        };
        // The cost round what is fixed, for a link of some length (a trial: PCBCRAFT_FREE_FIELD).
        let field = match &self.fixed_map {
            Some(m) if task.land.is_none() && d > FIELD_FROM => {
                let tf = Instant::now();
                let seeds: Vec<(Pt, Option<Pt>, u32)> = task.targets.iter().map(|a| match a.seg {
                    None => (a.p, None, a.layers),
                    Some((p, q)) => (p, Some(q), a.layers),
                }).collect();
                let src: Vec<Pt> = task.sources.iter().map(|s| s.p).collect();
                let f = m.field(&self.w, task.prices, net, task.layers, task.vias_ok, self.costs.via, &seeds, &src);
                self.prof.fields += 1;
                self.prof.field_ms += tf.elapsed().as_millis();
                Some(f)
            }
            _ => None,
        };
        task.field = field.as_ref();
        let mut s = Search::new(&self.w, &mut self.hulls, &mut self.pool, &self.costs);
        let mut r = s.run(&task);
        if matches!(r, Err(Fail::Walled)) && task.window.is_some() {
            task.window = None;
            r = s.run(&task);
        }
        let sp: Spent = s.spent.clone();
        self.prof.searches += 1;
        self.prof.casts += sp.casts;
        self.prof.via_casts += sp.via_casts;
        self.prof.expansions += sp.expansions;
        self.prof.nodes += sp.nodes;
        self.prof.search_ms += t0.elapsed().as_millis();
        match &r {
            Ok(_) => self.prof.found += 1,
            Err(f) => {
                match f {
                    Fail::Budget => self.prof.failed_budget += 1,
                    Fail::Walled => self.prof.failed_walled += 1,
                    Fail::Nothing => self.prof.failed_nothing += 1,
                }
                for k in 0..5 {
                    self.prof.walled_by[k] += sp.kinds[k];
                }
                self.prof.met_fixed += sp.met_fixed;
                self.prof.met_laid += sp.met_laid;
                if sp.met_laid > 0 {
                    self.met_laid.insert(net);
                }
                let why = match f {
                    Fail::Budget => format!("the search spent its {} casts without getting through", casts),
                    Fail::Walled => {
                        let names = ["pads", "kept copper", "the board edge", "keep-outs", "layers the net may not use"];
                        let most = (0..5).max_by_key(|&k| (sp.kinds[k], 5 - k)).unwrap_or(0);
                        if sp.met_laid > 0 {
                            format!("walled in: no way past the copper of other nets and {}", names[most])
                        } else {
                            format!("walled in by {}: no way through", names[most])
                        }
                    }
                    Fail::Nothing => "no place to start from or to go to (its pads have no free end)".to_string(),
                };
                self.why.entry(net).or_insert(why);
            }
        }
        r
    }

    /// Whether point `e` on `layer` touches copper of the net other than `not` (as the check
    /// joins: within 1e-6 of it), or a pour of the net there.
    fn touches(&self, net: usize, e: Pt, layer: usize, not: &[u32]) -> bool {
        let bit = 1u32 << layer;
        let hit = self.net_items[net].iter().any(|&q| {
            let x = self.w.item(q);
            x.alive && x.layers & bit != 0 && !not.contains(&q) && x.core.dist_pt(e) - x.r <= 1e-6
        });
        hit || self.board.zones.iter().any(|z| z.net == net && z.fills.iter().any(|(l, poly)| *l == layer && point_in_poly(e, poly)))
    }

    /// The connections of laid paths of the net whose copper touches point `e` on `layer`.
    fn paths_at(&self, net: usize, e: Pt, layer: usize, not: &[u32]) -> Vec<u32> {
        let bit = 1u32 << layer;
        let mut out: Vec<u32> = self.net_items[net]
            .iter()
            .filter(|&&q| {
                let x = self.w.item(q);
                x.alive && !x.fixed && x.layers & bit != 0 && !not.contains(&q) && x.core.dist_pt(e) - x.r <= 1e-6
            })
            .map(|&q| self.w.item(q).conn)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Lay a path through the world, every piece and via asked again as it goes in; a miss takes
    /// the whole path up again (L3). The new path's index.
    fn lay(&mut self, net: usize, found: &Found) -> Option<usize> {
        let conn = self.next_conn;
        self.next_conn += 1;
        let width = self.w.rules.width(net);
        let (dia, drill) = self.w.rules.via(net);
        let mut hits = Hits::new();
        let mut ids = Vec::new();
        let mut ok = true;
        for p in found.pts.windows(2) {
            let ((a, la), (b, lb)) = (p[0], p[1]);
            if la == lb {
                if a.dist(b) < 1e-9 {
                    continue;
                }
                self.w.cast(a, b, width / 2.0, la, net, &mut hits);
                if !hits.free() {
                    ok = false;
                    break;
                }
                ids.push(self.w.lay_track(a, b, width, la, net, conn));
            } else {
                if a.dist(b) > 1e-9 {
                    ok = false;
                    break;
                }
                self.w.via_cast(b, net, &mut hits);
                if !hits.free() {
                    ok = false;
                    break;
                }
                ids.push(self.w.lay_via(b, dia, drill, net, conn));
            }
        }
        if ok {
            if let Some(p) = found.land {
                self.w.via_cast(p, net, &mut hits);
                if hits.free() {
                    ids.push(self.w.lay_via(p, dia, drill, net, conn));
                } else {
                    ok = false;
                }
            }
        }
        if !ok || ids.is_empty() {
            self.w.rip(conn);
            self.prof.lay_misses += 1;
            self.why.entry(net).or_insert_with(|| "a path found could not be laid as found".to_string());
            return None;
        }
        self.net_items[net].extend(&ids);
        self.hulls.add_laid(&self.w, &ids);
        let mut hangs = Vec::new();
        if let (Some(&(s, ls)), Some(&(e, le))) = (found.pts.first(), found.pts.last()) {
            hangs.extend(self.paths_at(net, s, ls, &ids));
            if found.land.is_none() {
                hangs.extend(self.paths_at(net, e, le, &ids));
            }
        }
        hangs.sort_unstable();
        hangs.dedup();
        let k = self.paths.len();
        self.paths.push(PathRec { conn, net, items: ids, alive: true, pts: found.pts.clone(), land: found.land, hangs });
        self.path_of.insert(conn, k);
        Some(k)
    }

    /// What path `k` costs at the costs in force.
    fn cost(&self, k: usize) -> f64 {
        let p = &self.paths[k];
        let ter = self.terrain.as_ref().map_or(0.0, |t| search::added_cost(&self.costs, &|a, b, l, base| t.more(p.net, a, b, l, base), &p.pts));
        let cut = self.pours.as_ref().map_or(0.0, |t| search::added_cost(&self.costs, &|a, b, l, base| t.more(p.net, a, b, l, base), &p.pts));
        search::path_cost(&self.costs, &p.pts) + ter + cut + if p.land.is_some() { self.costs.via } else { 0.0 }
    }

    /// Layer balance (a trial, GitHub #34): the cost of each layer for tracks from the copper that
    /// stands on it now, by area, tracks, vias and pads alike, so that an outer layer full of
    /// surface pads counts as full. Before each net, so that the layers fill evenly as the board
    /// does. The polish sweep keeps the costs the last net had.
    fn sync_balance(&mut self) {
        let beta = self.opts.balance;
        if beta <= 0.0 {
            return;
        }
        let area = self.w.copper();
        let signal: Vec<usize> = (0..self.layer_base.len().min(area.len())).filter(|&l| self.costs.roles.get(l) != Some(&route::LayerRole::Plane)).collect();
        if signal.len() < 2 {
            return;
        }
        let mean = signal.iter().map(|&l| area[l]).sum::<f64>() / signal.len() as f64;
        let least = signal.iter().map(|&l| area[l]).fold(f64::INFINITY, f64::min);
        if mean <= 1e-6 {
            return;
        }
        for l in signal {
            let cost = self.layer_base[l] * (1.0 + beta * (area[l] - least).max(0.0) / mean);
            self.costs.layer[l] = cost;
            self.opt_costs.layer[l] = cost;
        }
    }

    /// Tell the terrain which nets are all joined: where charges are let go, theirs go (and come
    /// back when a net is open again). Between passes, so that a pass sees one terrain.
    fn sync_terrain(&mut self) {
        if !self.terrain.as_ref().is_some_and(|t| t.drop) {
            return;
        }
        let done: Vec<(usize, bool)> = self.nets.iter().map(|&(n, _)| (n, self.open(n) == 0)).collect();
        if let Some(t) = self.terrain.as_mut() {
            for (n, d) in done {
                t.set_done(n, d);
            }
        }
    }

    /// The other nets' connections a found path crosses: None when something hard is in its way,
    /// or a connection that may not be moved.
    fn crossings(&self, net: usize, f: &Found, prices: Option<&[f64]>) -> Option<Vec<u32>> {
        let width = self.w.rules.width(net);
        let mut hits = Hits::new();
        let mut out = Vec::new();
        let mut take = |hits: &Hits| -> bool {
            if !hits.hard.is_empty() {
                return false;
            }
            for h in &hits.soft {
                let p = prices.and_then(|p| p.get(h.conn as usize).copied()).unwrap_or(f64::INFINITY);
                if !p.is_finite() {
                    return false;
                }
                out.push(h.conn);
            }
            true
        };
        for w in f.pts.windows(2) {
            let ((a, la), (b, lb)) = (w[0], w[1]);
            if la == lb {
                if a.dist(b) < 1e-9 {
                    continue;
                }
                self.w.cast(a, b, width / 2.0, la, net, &mut hits);
            } else {
                self.w.via_cast(b, net, &mut hits);
            }
            if !take(&hits) {
                return None;
            }
        }
        if let Some(p) = f.land {
            self.w.via_cast(p, net, &mut hits);
            if !take(&hits) {
                return None;
            }
        }
        out.sort_unstable();
        out.dedup();
        Some(out)
    }

    /// The price of moving each laid connection out of the way, by connection id; infinite for
    /// what stands (moved once this pass, laid in the transaction running): price(k) =
    /// (2 × via + 2 mm) × (1 + times k's net was moved) × (1 + paths hanging on k) + via × vias(k)
    /// (S8, review-control A4).
    fn prices(&self, tx: Option<&Tx>) -> Vec<f64> {
        let mut out = vec![f64::INFINITY; self.next_conn as usize + 1];
        let mut deps: BTreeMap<u32, usize> = BTreeMap::new();
        for p in self.paths.iter().filter(|p| p.alive) {
            for &c in &p.hangs {
                *deps.entry(c).or_default() += 1;
            }
        }
        let via = self.costs.via;
        for p in self.paths.iter().filter(|p| p.alive) {
            if self.frozen.contains(&p.conn) || tx.is_some_and(|t| t.laid.contains(&p.conn)) {
                continue;
            }
            let vias = p.items.iter().filter(|&&i| matches!(self.w.item(i).kind, Kind::Via { .. })).count();
            let moved = self.evicted.get(&p.net).copied().unwrap_or(0);
            let dep = deps.get(&p.conn).copied().unwrap_or(0);
            out[p.conn as usize] = self.price_share * ((2.0 * via + 2.0) * (1 + moved) as f64 * (1 + dep) as f64 + via * vias as f64);
        }
        out
    }

    /// The point at `t` along a→b, on the lattice, moved further along until it is `DEEP` inside
    /// `x` (forward when `fwd`); None when it never is.
    fn deep_point(x: &world::Item, a: Pt, b: Pt, t: f64, fwd: bool) -> Option<Pt> {
        let l = a.dist(b).max(1e-12);
        let step = 0.25 * DEEP / l;
        let mut t = t;
        for _ in 0..8 {
            let q = snap_pt(a + (b - a) * t.clamp(0.0, 1.0));
            if x.core.dist_pt(q) - x.r <= -0.5 * DEEP {
                return Some(q);
            }
            t += if fwd { step } else { -step };
        }
        None
    }

    /// A found path cut where it first reaches, `DEEP` inside, copper of the pieces it joins, and
    /// started where it last leaves the piece it starts from: no piece of it lies over copper of
    /// its net it does not need (§5, review: a path ends at its first touch of its net's copper).
    /// What it starts in and ends in at its two ends is not counted. Every changed piece is cast
    /// again; where it would meet more than it did, or end on another track's end, that side is
    /// left as found.
    fn trim(&self, net: usize, f: Found, src: &BTreeSet<u32>, tgt: &BTreeSet<u32>) -> Found {
        let n = f.pts.len();
        if n < 2 {
            return f;
        }
        let depth = |x: &world::Item, q: Pt| x.core.dist_pt(q) - x.r;
        let width = self.w.rules.width(net);
        let mut hits = Hits::new();
        // Whether piece a→b on `l` may stand in place of the piece it was cut from (orig): nothing
        // hard and no other soft copper.
        let mut fits = |a: Pt, b: Pt, l: usize, orig: (Pt, Pt)| -> bool {
            self.w.cast(orig.0, orig.1, width / 2.0, l, net, &mut hits);
            let was: Vec<u32> = hits.soft.iter().map(|h| h.conn).collect();
            self.w.cast(a, b, width / 2.0, l, net, &mut hits);
            hits.hard.is_empty() && hits.soft.iter().all(|h| was.contains(&h.conn))
        };
        // An end of a track of the net already there at this key: a joint the check would judge.
        let at_end = |q: Pt, l: usize| {
            self.net_items[net].iter().any(|&i| {
                let x = self.w.item(i);
                x.alive && x.layers == 1 << l && matches!((&x.core, &x.kind), (Core::Seg(a, b), Kind::Track { .. }) if key(*a) == key(q) || key(*b) == key(q))
            })
        };
        let mut pts = f.pts.clone();
        let mut land = f.land;
        let mut cut = false;
        // The end side: the first piece that reaches into a piece it is to join.
        let end = pts[n - 1].0;
        'end: for i in 0..n - 1 {
            let ((a, la), (b, lb)) = (pts[i], pts[i + 1]);
            if la != lb || a.dist(b) < 1e-9 {
                continue;
            }
            let last = i + 2 == n && land.is_none();
            let mut best: Option<(f64, u32)> = None;
            for &id in tgt {
                let x = self.w.item(id);
                if !x.alive || x.layers & (1 << la) == 0 || (last && depth(x, end) <= 1e-6) {
                    continue;
                }
                let (d, tc) = x.core.dist_seg(a, b);
                if d - x.r > -DEEP {
                    continue;
                }
                let t = if depth(x, a) <= -DEEP {
                    0.0
                } else {
                    let (mut lo, mut hi) = (0.0, tc);
                    for _ in 0..40 {
                        let m = (lo + hi) / 2.0;
                        if depth(x, a + (b - a) * m) <= -DEEP {
                            hi = m;
                        } else {
                            lo = m;
                        }
                    }
                    hi
                };
                if best.is_none_or(|bt| t < bt.0) {
                    best = Some((t, id));
                }
            }
            if let Some((t, id)) = best {
                if t <= 0.0 {
                    if i > 0 && !at_end(a, la) {
                        pts.truncate(i + 1);
                        land = None;
                        cut = true;
                    }
                    break 'end;
                }
                let Some(q) = Run::deep_point(self.w.item(id), a, b, t, true) else { break 'end };
                if q.dist(b) < 1e-9 || at_end(q, la) || !fits(a, q, la, (a, b)) {
                    break 'end;
                }
                pts.truncate(i + 1);
                pts.push((q, la));
                land = None;
                cut = true;
                break 'end;
            }
        }
        // The start side: the last piece that touches the piece it starts from.
        let n = pts.len();
        let start = pts[0].0;
        'start: for i in (0..n - 1).rev() {
            let ((a, la), (b, lb)) = (pts[i], pts[i + 1]);
            if la != lb || a.dist(b) < 1e-9 {
                continue;
            }
            let mut best: Option<(f64, u32)> = None;
            for &id in src {
                let x = self.w.item(id);
                if !x.alive || x.layers & (1 << la) == 0 || (i == 0 && depth(x, start) <= 1e-6) {
                    continue;
                }
                let (d, tc) = x.core.dist_seg(a, b);
                if d - x.r > -DEEP {
                    continue;
                }
                let t = if depth(x, b) <= -DEEP {
                    1.0
                } else {
                    let (mut lo, mut hi) = (tc, 1.0);
                    for _ in 0..40 {
                        let m = (lo + hi) / 2.0;
                        if depth(x, a + (b - a) * m) <= -DEEP {
                            lo = m;
                        } else {
                            hi = m;
                        }
                    }
                    lo
                };
                if best.is_none_or(|bt| t > bt.0) {
                    best = Some((t, id));
                }
            }
            if let Some((t, id)) = best {
                if t >= 1.0 {
                    if i + 2 < n && !at_end(b, la) {
                        pts.drain(..=i);
                        cut = true;
                    }
                    break 'start;
                }
                let Some(q) = Run::deep_point(self.w.item(id), a, b, t, false) else { break 'start };
                if q.dist(a) < 1e-9 || at_end(q, la) || !fits(q, b, la, (a, b)) {
                    break 'start;
                }
                pts.drain(..i);
                pts[0] = (q, la);
                cut = true;
                break 'start;
            }
        }
        if !cut || (pts.len() < 2 && land.is_none()) {
            return f;
        }
        Found { pts, land, ..f }
    }

    /// The paths of `nets` that stand with an end on nothing of their net (what they were laid to
    /// was taken up).
    fn loose(&self, nets: &[usize]) -> Vec<usize> {
        let mut out = Vec::new();
        for (k, p) in self.paths.iter().enumerate() {
            if !p.alive || !nets.contains(&p.net) {
                continue;
            }
            let (Some(&(s, ls)), Some(&(e, le))) = (p.pts.first(), p.pts.last()) else { continue };
            if !self.touches(p.net, s, ls, &p.items) || (p.land.is_none() && !self.touches(p.net, e, le, &p.items)) {
                out.push(k);
            }
        }
        out
    }

    /// Take a path up, noted in the transaction when there is one.
    fn rip(&mut self, k: usize, tx: Option<&mut Tx>) {
        if !self.paths[k].alive {
            return;
        }
        if let Some(t) = tx {
            t.cost -= self.cost(k);
            t.ops.push(Op::Ripped(k));
            t.ripped.push(self.paths[k].net);
        }
        self.paths[k].alive = false;
        self.w.rip(self.paths[k].conn);
    }

    /// Take up the paths of `nets` left hanging on nothing, and those hanging on them, until none.
    fn cascade(&mut self, nets: &[usize], mut tx: Option<&mut Tx>) {
        loop {
            let loose = self.loose(nets);
            if loose.is_empty() {
                break;
            }
            for k in loose {
                self.rip(k, tx.as_deref_mut());
            }
        }
    }

    /// The open links of a net, noted in the transaction before it first changes it.
    fn touch(&self, tx: &mut Tx, net: usize) {
        tx.before.entry(net).or_insert_with(|| self.open(net));
    }

    /// Take up the paths of these connections and what hangs on them; the nets they were of.
    fn evict(&mut self, tx: &mut Tx, conns: &[u32]) -> Vec<usize> {
        let mut nets = Vec::new();
        for &c in conns {
            let Some(&k) = self.path_of.get(&c) else { continue };
            if !self.paths[k].alive {
                continue;
            }
            let net = self.paths[k].net;
            self.touch(tx, net);
            self.rip(k, Some(tx));
            nets.push(net);
        }
        nets.sort_unstable();
        nets.dedup();
        self.cascade(&nets, Some(tx));
        nets
    }

    /// Lay a path inside a transaction.
    fn lay_in(&mut self, tx: &mut Tx, net: usize, f: &Found) -> Option<usize> {
        let k = self.lay(net, f)?;
        tx.ops.push(Op::Laid(k));
        tx.cost += self.cost(k);
        tx.laid.insert(self.paths[k].conn);
        Some(k)
    }

    /// Undo a transaction, last step first.
    fn undo(&mut self, tx: Tx) {
        for op in tx.ops.into_iter().rev() {
            match op {
                Op::Laid(k) => {
                    self.paths[k].alive = false;
                    self.w.rip(self.paths[k].conn);
                }
                Op::Ripped(k) => {
                    self.paths[k].alive = true;
                    let (conn, items) = (self.paths[k].conn, self.paths[k].items.clone());
                    self.w.revive(conn, &items);
                }
            }
        }
    }

    /// Whether a transaction left the board better: fewer links open on the nets it touched, or
    /// as many and less copper cost.
    fn better(&self, tx: &Tx) -> bool {
        let delta: isize = tx.before.iter().map(|(&n, &b)| self.open(n) as isize - b as isize).sum();
        delta < 0 || (delta == 0 && tx.cost < -1e-6)
    }

    /// The casts a search of the net may spend this pass.
    fn casts_of(&self, net: usize) -> usize {
        self.budget.get(&net).copied().unwrap_or(self.opts.casts)
    }

    /// One link of a net: its smallest piece not yet failed (for a plane net, a piece not on the
    /// plane) searched to the rest (or the plane) and laid, across other nets' copper where
    /// `soft`. Inside a transaction (`tx`) a crossing takes up what it crosses at once and routes
    /// those nets again `depth` + 1 deep; outside one it starts a transaction of its own.
    fn link(&mut self, net: usize, failed: &mut BTreeSet<u32>, soft: bool, mut tx: Option<&mut Tx>, depth: usize) -> Link {
        let plane = self.plane.get(&net).copied().unwrap_or(false);
        let comps = self.components(net);
        let (src, tgt): (Option<usize>, Vec<usize>) = if plane {
            let s = (0..comps.len()).find(|&c| comps[c].pads > 0 && !comps[c].landed && !failed.contains(&comps[c].items[0]));
            (s, (0..comps.len()).filter(|&c| Some(c) != s && comps[c].landed).collect())
        } else {
            let with: Vec<usize> = (0..comps.len()).filter(|&c| comps[c].pads > 0).collect();
            if with.len() <= 1 {
                return Link::Nothing;
            }
            let s = with.iter().copied().filter(|&c| !failed.contains(&comps[c].items[0])).min_by_key(|&c| (comps[c].items.len(), comps[c].items[0]));
            (s, with.into_iter().filter(|&c| Some(c) != s).collect())
        };
        let Some(src) = src else { return Link::Nothing };
        let key = comps[src].items[0];
        let sources = self.attaches(net, &comps[src], src, false);
        let targets: Vec<Attach> = tgt.iter().flat_map(|&c| self.attaches(net, &comps[c], c, true)).collect();
        let src_items: BTreeSet<u32> = comps[src].items.iter().copied().collect();
        let tgt_items: BTreeSet<u32> = tgt.iter().flat_map(|&c| comps[c].items.iter().copied()).collect();
        let prices = (soft && self.opts.evict).then(|| self.prices(tx.as_deref()));
        let board = self.board;
        let keepouts = self.keepouts.clone();
        let layers: Vec<usize> = (0..board.layers.len()).filter(|&l| self.agreed & board.zone_layers(net) & (1 << l) != 0).collect();
        let land_fn = move |p: Pt| layers.iter().any(|&l| board.zone_at(p, l, &keepouts).is_some_and(|z| board.zones[z].net == net));
        let land: Option<&dyn Fn(Pt) -> bool> = if plane { Some(&land_fn) } else { None };
        if let Some(t) = tx.as_deref_mut() {
            t.searches += 1;
        }
        let casts = self.casts_of(net);
        let f = match self.search(net, sources, targets, land, prices.as_deref(), casts) {
            Ok(f) => f,
            Err(e) => {
                if e == Fail::Budget {
                    self.ran_out.insert(net);
                }
                failed.insert(key);
                return Link::Failed;
            }
        };
        let trimmed = self.trim(net, f.clone(), &src_items, &tgt_items);
        let f = if trimmed.pts != f.pts || trimmed.land != f.land {
            self.prof.trimmed += 1;
            trimmed
        } else {
            f
        };
        let Some(crossed) = self.crossings(net, &f, prices.as_deref()) else {
            self.prof.lay_misses += 1;
            failed.insert(key);
            return Link::Failed;
        };
        let joined = if crossed.is_empty() {
            match tx {
                Some(t) => self.lay_in(t, net, &f).is_some(),
                None => self.lay(net, &f).is_some(),
            }
        } else if let Some(t) = tx {
            let nets = self.evict(t, &crossed);
            if self.lay_in(t, net, &f).is_none() {
                false
            } else {
                t.depth = t.depth.max(depth + 1);
                self.reroute(t, &nets, depth + 1);
                true
            }
        } else {
            self.transaction(net, &f, &crossed)
        };
        if joined {
            Link::Joined
        } else {
            failed.insert(key);
            Link::Failed
        }
    }

    /// Lay a path across other nets' copper: take up what it crosses (and what hangs on that),
    /// lay it, route the nets taken up again at once, and keep it all only if the board came out
    /// better (A1); else undo every step.
    fn transaction(&mut self, net: usize, f: &Found, crossed: &[u32]) -> bool {
        self.prof.transactions += 1;
        let mut tx = Tx::default();
        self.touch(&mut tx, net);
        let names: Vec<String> = {
            let mut v: Vec<usize> = crossed.iter().filter_map(|c| self.path_of.get(c)).map(|&k| self.paths[k].net).collect();
            v.sort_unstable();
            v.dedup();
            v.iter().map(|&n| self.board.net_name(n).to_string()).collect()
        };
        let nets = self.evict(&mut tx, crossed);
        let Some(k) = self.lay_in(&mut tx, net, f) else {
            self.undo(tx);
            self.prof.rollbacks += 1;
            return false;
        };
        let main = self.paths[k].conn;
        tx.depth = 1;
        self.reroute(&mut tx, &nets, 1);
        self.prof.max_cascade = self.prof.max_cascade.max(tx.depth);
        if self.better(&tx) {
            for &c in &tx.laid {
                if c != main {
                    self.frozen.insert(c);
                }
            }
            for &n in &tx.ripped {
                *self.evicted.entry(n).or_default() += 1;
            }
            self.prof.evictions += tx.ripped.len();
            true
        } else {
            self.undo(tx);
            self.prof.rollbacks += 1;
            self.why.insert(net, format!("needs the room of {}", names.join(", ")));
            false
        }
    }

    /// Route again, inside a transaction, the open links of nets it took up: crossing copper
    /// not laid in the transaction nor moved this pass while `depth` < `cascade_depth`, at most
    /// `tx_searches` searches in all.
    fn reroute(&mut self, tx: &mut Tx, nets: &[usize], depth: usize) {
        for &n in nets {
            let mut failed = BTreeSet::new();
            let cap = 2 * self.components(n).len() + 8;
            for _ in 0..cap {
                if tx.searches >= self.tx_searches {
                    return;
                }
                if self.link(n, &mut failed, depth < self.cascade_depth, Some(tx), depth) == Link::Nothing {
                    break;
                }
            }
        }
    }

    /// Links open on the board, over the nets routed.
    fn total_open(&self) -> usize {
        self.nets.iter().map(|&(n, _)| self.open(n)).sum()
    }

    /// The copper as it stands, as a routing to show.
    fn snapshot(&self) -> Outcome {
        let (tracks, vias) = self.w.laid();
        let nets: Vec<NetOut> = self.nets.iter().map(|&(net, plane)| NetOut { net, plane, missing: self.open(net), why: String::new() }).collect();
        Outcome { nets, tracks, vias, ..Default::default() }
    }

    /// Tell the callback how the run stands; false when it says stop.
    fn report(&mut self, cb: &mut dyn FnMut(&Router, &IterStat) -> bool, t0: Instant, stage: &'static str, iter: usize, rerouted: usize) {
        let out = self.snapshot();
        let st = IterStat {
            stage,
            iter,
            rerouted,
            conflict_nets: 0,
            conflict_cells: 0,
            missing: out.nets.iter().map(|n| n.missing).sum(),
            length: out.tracks.iter().map(|t| t.a.dist(t.b)).sum(),
            vias: out.vias.len(),
            ms: t0.elapsed().as_millis(),
        };
        let r = Router::carrier(self.board, self.params, out);
        self.ticks.push(st.clone());
        if !cb(&r, &st) {
            self.stopped = true;
        }
    }

    /// A tick every [`TICK`] searches, so that a stop does not wait for a whole pass.
    fn tick(&mut self, cb: &mut dyn FnMut(&Router, &IterStat) -> bool, t0: Instant) {
        if self.stopped || self.prof.searches < self.last_tick + TICK {
            return;
        }
        self.last_tick = self.prof.searches;
        let found = self.prof.found;
        // Within pass N (the polish sweep: after the last pass) the tick says N.
        self.report(cb, t0, "fluva", self.pass, found);
    }

    /// Whether the run's casts are spent: the passes' share, or with the polish sweep's.
    fn spent(&self) -> bool {
        self.prof.casts + self.prof.via_casts >= RUN_CASTS
    }

    /// Whether the polish sweep's casts are spent: [`POLISH_CASTS`] past the passes' share, or
    /// past where the rescue left off when it ran beyond that share.
    fn polish_spent(&self) -> bool {
        self.prof.casts + self.prof.via_casts >= RUN_CASTS.max(self.polish_from) + POLISH_CASTS
    }

    /// The net order of a pass: planes first, then those that failed the pass before, then by
    /// the shortest open link, short first.
    fn order(&self, failed_before: &BTreeSet<usize>) -> Vec<usize> {
        let mut keyed: Vec<(bool, bool, f64, usize)> = Vec::new();
        for &(net, _) in &self.nets {
            let plane = self.plane.get(&net).copied().unwrap_or(false);
            let comps = self.components(net);
            let mut short = f64::INFINITY;
            let pts: Vec<Vec<Pt>> = comps.iter().map(|c| c.items.iter().filter(|&&i| matches!(self.w.item(i).kind, Kind::Pad { .. })).map(|&i| self.w.item(i).centre()).collect()).collect();
            for i in 0..pts.len() {
                for j in i + 1..pts.len() {
                    for p in &pts[i] {
                        for q in &pts[j] {
                            short = short.min(p.dist(*q));
                        }
                    }
                }
            }
            if self.opts.stir != 0 && short.is_finite() {
                // A number of the net and the stir, 0 to 1, the same on every machine.
                let mut h = (net as u64 ^ self.opts.stir.wrapping_mul(0x9e37_79b9_7f4a_7c15)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                h ^= h >> 31;
                let u = (h % 10_000) as f64 / 10_000.0;
                short *= 1.0 + (u - 0.5) * 0.66;
            }
            keyed.push((!plane, !failed_before.contains(&net), short, net));
        }
        keyed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.total_cmp(&b.2)).then(a.3.cmp(&b.3)));
        keyed.into_iter().map(|k| k.3).collect()
    }

    /// Take up the stubs of these nets that nothing meets (only those `route_whole` laid for this
    /// run): their pads are then met anywhere. How many went.
    fn take_up_stubs(&mut self, nets: &[usize]) -> usize {
        let mut n = 0;
        for t in self.stub_ok.clone() {
            let x = self.w.item(t);
            if !x.alive || !nets.contains(&x.net) {
                continue;
            }
            let net = x.net;
            let Some(&(pe, _)) = self.stubs.get(&t) else { continue };
            // Nothing of the net but its pad touches it anywhere: a path may end on its middle.
            let alone = self.net_items[net].iter().all(|&q| {
                let y = self.w.item(q);
                q == t || !y.alive || y.layers & x.layers == 0 || self.gap(t, q) > 1e-6 || (matches!(y.kind, Kind::Pad { .. }) && self.pads[self.pad_index(q)].shape.sdf(pe) <= 0.0)
            });
            if !alone {
                continue;
            }
            self.w.set_alive(t, false);
            self.stubs.remove(&t);
            self.stub_of_pad.retain(|_, s| *s != t);
            self.taken_up.push(t as usize - self.track0);
            n += 1;
        }
        self.prof.stubs_taken += n;
        n
    }

    fn route_all(&mut self, cb: &mut dyn FnMut(&Router, &IterStat) -> bool, t0: Instant) {
        for &(net, plane) in &self.nets.clone() {
            if plane && !self.plane.get(&net).copied().unwrap_or(false) {
                self.warnings.push(format!("{}: carried by a plane on no layer that both the layer roles and the board take for a plane; routed with tracks", self.board.net_name(net)));
            }
        }
        // What FLUVA does not do yet is said, not done another way unasked (design.md §5).
        if self.params.blind || !self.params.vias_spec.is_empty() {
            self.warnings.push("blind and buried vias are VINKA's: FLUVA lays through vias only (route --router vinka --blind)".into());
        }
        let mut failed_before: BTreeSet<usize> = BTreeSet::new();
        let mut pass = 0;
        loop {
            pass += 1;
            self.pass = pass;
            self.sync_terrain();
            let open0 = self.total_open();
            let found0 = self.prof.found;
            self.frozen.clear();
            self.ran_out.clear();
            let mut failed_now = BTreeSet::new();
            for net in self.order(&failed_before) {
                if self.stopped || self.spent() {
                    break;
                }
                // What it says of itself this pass, if anything, is what counts.
                if self.open(net) > 0 || self.plane.get(&net).copied().unwrap_or(false) {
                    self.why.remove(&net);
                }
                let mut failed = BTreeSet::new();
                self.sync_balance();
                let cap = 2 * self.components(net).len() + 8;
                for _ in 0..cap {
                    if self.stopped || self.link(net, &mut failed, true, None, 0) == Link::Nothing {
                        break;
                    }
                    self.tick(cb, t0);
                }
                if !failed.is_empty() {
                    failed_now.insert(net);
                }
            }
            self.prof.passes = pass;
            let open1 = self.total_open();
            let found = self.prof.found - found0;
            self.report(cb, t0, "negotiate", pass, found);
            failed_before = failed_now;
            if open1 == 0 || self.stopped || self.spent() || pass >= self.opts.passes || !self.opts.evict {
                break;
            }
            // Searches that ran out get twice the casts; pieces out of pads nothing met in a
            // pass are taken up, so that their pads may be met from any side.
            let mut more = 0;
            for &n in &self.ran_out.clone() {
                let b = self.casts_of(n);
                if b < self.casts_max {
                    self.budget.insert(n, (2 * b).min(self.casts_max));
                    more += 1;
                }
            }
            let open_nets: Vec<usize> = self.nets.iter().map(|x| x.0).filter(|&n| self.open(n) > 0).collect();
            more += self.take_up_stubs(&open_nets);
            if open1 >= open0 && more == 0 {
                break;
            }
        }
        self.sync_terrain();
        self.rescue(cb, t0);
        self.sync_terrain();
        self.polish(cb, t0);
        // What no path met of the stubs goes, on every net.
        let all: Vec<usize> = self.nets.iter().map(|x| x.0).collect();
        self.take_up_stubs(&all);
    }

    /// The rescue, after the passes: the nets still open, shortest open link first, each tried
    /// again with every connection movable once more (nothing stands from the passes) and its
    /// transactions given more searches and deeper evictions, so that the nets in the way may be
    /// routed again around it, and those in theirs. A transaction is kept only when the nets it
    /// touched have fewer links open after it, as in the passes. Rounds until one gains nothing,
    /// or its casts are spent.
    fn rescue(&mut self, cb: &mut dyn FnMut(&Router, &IterStat) -> bool, t0: Instant) {
        let Rescue { rounds, searches, depth, casts, price, weight } = self.opts.rescue;
        if rounds == 0 || !self.opts.evict || self.stopped || self.total_open() == 0 {
            return;
        }
        let limits = (self.tx_searches, self.cascade_depth, self.price_share, self.costs.weight);
        (self.tx_searches, self.cascade_depth, self.price_share, self.costs.weight) = (searches, depth, price, weight);
        self.links_first = true;
        let spent0 = self.prof.casts + self.prof.via_casts;
        let over = |r: &Run| r.prof.casts + r.prof.via_casts >= spent0 + casts;
        let found0 = self.prof.found;
        let open0 = self.total_open();
        let was = [self.prof.searches, self.prof.failed_budget, self.prof.transactions, self.prof.rollbacks];
        for round in 1..=rounds {
            let before = self.total_open();
            self.frozen.clear();
            let open: Vec<usize> = self.order(&BTreeSet::new()).into_iter().filter(|&n| self.open(n) > 0).collect();
            for net in open {
                if self.stopped || over(self) {
                    break;
                }
                self.why.remove(&net);
                let mut failed = BTreeSet::new();
                self.sync_balance();
                let cap = 2 * self.components(net).len() + 8;
                for _ in 0..cap {
                    if self.stopped || over(self) || self.link(net, &mut failed, true, None, 0) == Link::Nothing {
                        break;
                    }
                    self.tick(cb, t0);
                }
            }
            self.prof.rescue_rounds = round;
            if self.total_open() >= before || self.stopped || over(self) {
                break;
            }
        }
        self.prof.rescued = open0.saturating_sub(self.total_open());
        let now = [self.prof.searches, self.prof.failed_budget, self.prof.transactions, self.prof.rollbacks];
        self.prof.rescue_spent = [now[0] - was[0], now[1] - was[1], now[2] - was[2], now[3] - was[3]];
        (self.tx_searches, self.cascade_depth, self.price_share, self.costs.weight) = limits;
        self.links_first = false;
        let found = self.prof.found - found0;
        self.report(cb, t0, "rescue", 1, found);
    }

    /// The polish sweep (review-control A5): each path, the longest detour first, taken up with
    /// what hangs on it and its net routed again at the second stage's prices with everything
    /// else standing; kept where the board comes out better, else put back.
    fn polish(&mut self, cb: &mut dyn FnMut(&Router, &IterStat) -> bool, t0: Instant) {
        if !self.opts.polish || self.stopped || self.paths.iter().all(|p| !p.alive) {
            return;
        }
        self.polish_from = self.prof.casts + self.prof.via_casts;
        std::mem::swap(&mut self.costs, &mut self.opt_costs);
        let mut order: Vec<(f64, usize)> = (0..self.paths.len())
            .filter(|&k| self.paths[k].alive)
            .map(|k| {
                let p = &self.paths[k];
                let (a, b) = (p.pts[0].0, p.pts[p.pts.len() - 1].0);
                (self.cost(k) - a.dist(b), k)
            })
            .collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let found0 = self.prof.found;
        for (_, k) in order {
            if self.stopped || self.polish_spent() {
                break;
            }
            if !self.paths[k].alive {
                continue;
            }
            self.prof.polish_tried += 1;
            let net = self.paths[k].net;
            let mut tx = Tx::default();
            self.touch(&mut tx, net);
            self.rip(k, Some(&mut tx));
            self.cascade(&[net], Some(&mut tx));
            self.reroute(&mut tx, &[net], self.cascade_depth);
            if self.better(&tx) {
                self.prof.polish_kept += 1;
            } else {
                self.undo(tx);
            }
            self.tick(cb, t0);
        }
        std::mem::swap(&mut self.costs, &mut self.opt_costs);
        let found = self.prof.found - found0;
        self.report(cb, t0, "optimize", 1, found);
    }

    /// Whether a laid path still passes the queries against a world made of the finished board.
    fn path_legal(&self, wall: &World, p: &PathRec) -> bool {
        let mut hits = Hits::new();
        for &id in &p.items {
            let x = self.w.item(id);
            match (&x.core, &x.kind) {
                (Core::Seg(a, b), Kind::Track { .. }) => {
                    wall.cast(*a, *b, x.r, x.layers.trailing_zeros() as usize, p.net, &mut hits);
                    if !hits.free() {
                        return false;
                    }
                }
                (Core::Pt(v), Kind::Via { dia, drill }) => {
                    wall.via_cast_sized(*v, *dia, *drill, p.net, &mut hits);
                    let itself = |h: &world::Hit| h.item != world::NONE && matches!(wall.item(h.item).kind, Kind::Via { .. }) && wall.item(h.item).centre().dist(*v) < 1e-9;
                    if hits.hard.iter().chain(&hits.soft).any(|h| !itself(h)) {
                        return false;
                    }
                }
                _ => {}
            }
        }
        true
    }

    /// Take a path back for a fault, and with it the paths of its net that hang on it.
    fn take_back(&mut self, k: usize, why: &str) {
        if !self.paths[k].alive {
            return;
        }
        let net = self.paths[k].net;
        let before: Vec<bool> = self.paths.iter().map(|p| p.alive).collect();
        self.rip(k, None);
        self.cascade(&[net], None);
        let gone = (0..self.paths.len()).filter(|&j| before[j] && !self.paths[j].alive).count();
        self.prof.taken_back += gone;
        self.warnings.push(format!("a path of {} was taken back: {why}", self.board.net_name(net)));
        self.why.entry(net).or_insert_with(|| format!("a path was taken back: {why}"));
    }

    /// The board as it would be written.
    fn finished(&self) -> Board {
        let mut b = self.board.clone();
        let mut gone = self.taken_up.clone();
        gone.sort_unstable();
        for &i in gone.iter().rev() {
            if i < b.tracks.len() {
                b.tracks.remove(i);
            }
        }
        let (t, v) = self.w.laid();
        route::lay(&mut b, self.params, t, v);
        b
    }

    /// The last word: the board's own check, KiCad's hole-to-hole rule and a keep-out test as
    /// strict as KiCad's on the finished copper. A path in a fault is taken back.
    fn final_check(&mut self) {
        for _ in 0..3 {
            let b = self.finished();
            let now = faults(&b);
            let firm = self.firm_keepout_faults();
            if now.0 <= self.base.0 && now.1 <= self.base.1 && firm.is_empty() {
                break;
            }
            for k in firm {
                self.take_back(k, "its copper reaches into a keep-out");
            }
            let wall = World::new(&b, self.params);
            let mut any = false;
            for k in 0..self.paths.len() {
                if self.paths[k].alive && !self.path_legal(&wall, &self.paths[k]) {
                    self.take_back(k, "the check found it too near something");
                    any = true;
                }
            }
            if !any {
                // A fault the queries do not see: take back what is near it.
                let rep = drc::check(&b);
                let at: Vec<(Pt, usize, usize)> = rep.violations.iter().filter(|v| drc::is_fault(v.kind)).map(|v| (v.at, v.nets.0, v.nets.1)).collect();
                for k in 0..self.paths.len() {
                    let p = &self.paths[k];
                    if !p.alive {
                        continue;
                    }
                    let near = at.iter().any(|&(q, n1, n2)| (p.net == n1 || p.net == n2) && p.items.iter().any(|&i| self.w.item(i).bb.grow(1.0).contains(q)));
                    if near {
                        self.take_back(k, "the check found a fault beside it");
                    }
                }
            }
        }
        self.hulls.forget_chains();
        let b = self.finished();
        self.prof.acute_corners = drc::check(&b).acute_corners;
        self.prof.kicad_dangling = drc::kicad_dangling(&b).len();
        self.prof.sites_pooled = self.pool.count;
    }

    /// Laid paths with a track into a keep-out for tracks, held to KiCad's 0 (M1).
    fn firm_keepout_faults(&self) -> Vec<usize> {
        let ks: Vec<&Keepout> = self.keepouts.iter().filter(|k| k.no_tracks && k.poly.len() >= 3).collect();
        let mut out = Vec::new();
        for (k, p) in self.paths.iter().enumerate() {
            if !p.alive {
                continue;
            }
            let bad = p.items.iter().any(|&id| {
                let x = self.w.item(id);
                let Core::Seg(a, b) = x.core else { return false };
                ks.iter().any(|ko| ko.layers & x.layers != 0 && geom::seg_poly(a, b, &ko.poly).0 - x.r < 0.0)
            });
            if bad {
                out.push(k);
            }
        }
        out
    }

    fn outcome(&mut self, _t0: Instant) -> Outcome {
        let (tracks, vias) = self.w.laid();
        let mut nets = Vec::new();
        let mut walled = Vec::new();
        for &(net, plane) in &self.nets {
            let missing = self.open(net);
            let why = if missing > 0 { self.why.get(&net).cloned().unwrap_or_else(|| "the search found no way".into()) } else { String::new() };
            if missing > 0 && !self.met_laid.contains(&net) {
                walled.push((net, missing));
            }
            nets.push(NetOut { net, plane, missing, why });
        }
        let mut taken_up = self.taken_up.clone();
        taken_up.sort_unstable();
        Outcome { nets, tracks, vias, warnings: std::mem::take(&mut self.warnings), walled, stats: std::mem::take(&mut self.ticks), profile: self.prof.clone(), taken_up, in_pad_kept: Vec::new(), in_pad_joined: Vec::new() }
    }
}
