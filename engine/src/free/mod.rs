// SPDX-License-Identifier: Apache-2.0
//! The free-geometry router: tracks laid by exact geometry, off any grid (PCB-62).
//!
//! `route::route` hands the board over when the parameters say `RouterKind::Free`; what was done
//! with it comes back as an [`Outcome`], which `Router::carrier` puts into the shape the rest of the
//! program reads a routing from.
//!
//! The parts: `world` (the obstacles and the two exact questions, may a piece go here, may a via
//! stand here), `hull` (where a search turns round what is in its way), `sites` (where a via may
//! stand), `search` (A* over a lazy visibility graph), and here the control: one pass over the nets,
//! no eviction yet (design.md §5 is step 4 of the work). Copper laid for one connection is as hard to
//! the next as the board's own.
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
use crate::geom::{dist_pt_seg, dist_seg_seg, point_in_poly, Aabb, Pt};
use crate::route::{self, IterStat, RouteParams, Router};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

/// The free router's own price of a via, mm of track (S8, to be settled by measurement 5).
pub const FREE_VIA_COST: f64 = 3.5;
/// The free router's own price of running across a layer's direction (S8).
pub const FREE_DIR_PENALTY: f64 = 0.3;
/// Casts one search may spend (S6).
pub const CASTS: usize = 30_000;
/// Vias in one path at most (S3).
pub const MAX_VIAS: usize = 4;
/// The callback hears of the run at least this often, in searches.
pub const TICK: usize = 2000;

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
}

/// The free router's own settings, from the routing parameters.
#[derive(Clone, Debug)]
pub struct FreeOpts {
    pub angles: Angles,
    pub via_cost: f64,
    pub dir_penalty: f64,
    pub casts: usize,
    pub max_vias: usize,
}

impl FreeOpts {
    /// The settings for a run with these parameters: the free router's own prices unless the
    /// parameters carry others than the grid router's defaults.
    pub fn of(p: &RouteParams) -> FreeOpts {
        let grid = RouteParams::default();
        FreeOpts {
            angles: Angles::Oct45,
            via_cost: if p.via_cost != grid.via_cost { p.via_cost } else { FREE_VIA_COST },
            dir_penalty: if p.dir_penalty != grid.dir_penalty { p.dir_penalty } else { FREE_DIR_PENALTY },
            casts: CASTS,
            max_vias: MAX_VIAS,
        }
    }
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
    let t0 = Instant::now();
    let mut out = {
        let mut run = Run::new(board, params, opts);
        run.route_all(cb, t0);
        run.final_check();
        run.outcome(t0)
    };
    route::lay(board, params, out.tracks.clone(), out.vias.clone());
    let missing: usize = out.nets.iter().map(|n| n.missing).sum();
    let st = IterStat {
        stage: "negotiate",
        iter: 1,
        rerouted: out.profile.found,
        conflict_nets: 0,
        conflict_cells: 0,
        missing,
        length: out.tracks.iter().map(|t| t.a.dist(t.b)).sum(),
        vias: out.vias.len(),
        ms: t0.elapsed().as_millis(),
    };
    out.stats.push(st.clone());
    if std::env::var_os("PCBCRAFT_FREE_PROFILE").is_some() {
        for l in profile_lines(&out) {
            eprintln!("{l}");
        }
    }
    let r = Router::carrier(board, params, out);
    cb(&r, &st);
    r
}

/// The profile of a run as lines of text (`PCBCRAFT_FREE_PROFILE=1` prints them).
pub fn profile_lines(out: &Outcome) -> Vec<String> {
    let p = &out.profile;
    let per = |x: usize| if p.searches > 0 { x as f64 / p.searches as f64 } else { 0.0 };
    let open: usize = out.nets.iter().map(|n| n.missing).sum();
    vec![
        format!(
            "free: {} searches ({} found, {} budget, {} walled, {} nothing), {} lay misses, {} taken back; open {open}, {} vias, {:.1} mm",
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
            "free: per search {:.0} casts, {:.0} via casts, {:.0} expansions, {:.0} nodes; {} ms searching; {} sites pooled; acute corners {}",
            per(p.casts),
            per(p.via_casts),
            per(p.expansions),
            per(p.nodes),
            p.search_ms,
            p.sites_pooled,
            p.acute_corners
        ),
        format!(
            "free: failed searches met first: pads {}, kept copper {}, edge {}, keep-outs {}, banned layers {}; fixed {} / laid {}",
            p.walled_by[0], p.walled_by[1], p.walled_by[2], p.walled_by[3], p.walled_by[4], p.met_fixed, p.met_laid
        ),
    ]
}

/// A path laid: its connection id, net and the world's items.
#[derive(Clone, Debug)]
struct PathRec {
    conn: u32,
    net: usize,
    items: Vec<u32>,
    alive: bool,
}

/// A piece of the net's copper, joined by touch.
#[derive(Clone, Debug)]
struct Comp {
    items: Vec<u32>,
    pads: usize,
    landed: bool,
}

struct Run<'b> {
    board: &'b Board,
    params: &'b RouteParams,
    pads: Vec<AbsPad>,
    keepouts: Vec<Keepout>,
    w: World,
    hulls: Hulls,
    pool: SitePool,
    costs: Costs,
    /// World items per net: pads, tracks, vias.
    net_items: Vec<Vec<u32>>,
    /// Pad item → the stub that leaves it (kept copper from the pad's middle to a free end).
    stub_of_pad: BTreeMap<u32, u32>,
    /// Stub track item → (its end on the pad, its free end).
    stubs: BTreeMap<u32, (Pt, Pt)>,
    paths: Vec<PathRec>,
    next_conn: u32,
    /// Layers both the roles and the board take for planes.
    agreed: u32,
    /// The board's plane layers, as the check reads them.
    bpm: u32,
    /// Zone index → its piece (zones of one net overlapping on a plane layer are one).
    zone_piece: Vec<usize>,
    nets: Vec<(usize, bool)>,
    why: BTreeMap<usize, String>,
    /// Per net: a failed search of it met copper laid for other connections.
    met_laid: BTreeSet<usize>,
    missing: BTreeMap<usize, usize>,
    prof: Profile,
    warnings: Vec<String>,
    base: (usize, usize),
    stopped: bool,
    ticks: Vec<IterStat>,
}

/// Faults the router answers for on a board: clearance, edge, keep-out, via beside a pad (the
/// check's) and hole-to-hole (KiCad's).
fn faults(b: &Board) -> (usize, usize) {
    let r = drc::check(b);
    (r.violations.iter().filter(|v| matches!(v.kind, "clearance" | "edge" | "keepout" | "via_pad")).count(), world::hole_to_hole_faults(b).len())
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

impl<'b> Run<'b> {
    fn new(board: &'b Board, params: &'b RouteParams, opts: &FreeOpts) -> Run<'b> {
        let w = World::new(board, params);
        let roles = route::roles_for(board, params);
        let nl = board.layers.len();
        let layer = (0..nl).map(|l| params.layer_cost.get(l).copied().unwrap_or(1.0).max(1.0)).collect();
        let costs = Costs { angles: opts.angles, via: opts.via_cost, dir_penalty: opts.dir_penalty, turn: params.turn_cost, layer, roles: roles.clone(), casts: opts.casts, max_vias: opts.max_vias, depth: 3, goals: 3 };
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
        let mut run = Run {
            board,
            params,
            pads: board.abs_pads(),
            keepouts: board.abs_keepouts(),
            w,
            hulls,
            pool: SitePool::default(),
            costs,
            net_items,
            stub_of_pad: BTreeMap::new(),
            stubs: BTreeMap::new(),
            paths: Vec::new(),
            next_conn: 1,
            agreed,
            bpm,
            zone_piece,
            nets: route::nets_to_route(board, params),
            why: BTreeMap::new(),
            met_laid: BTreeSet::new(),
            missing: BTreeMap::new(),
            prof: Profile::default(),
            warnings: Vec::new(),
            base: faults(board),
            stopped: false,
            ticks: Vec::new(),
        };
        run.find_stubs();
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
    fn search(&mut self, net: usize, sources: Vec<Attach>, targets: Vec<Attach>, land: Option<&dyn Fn(Pt) -> bool>) -> Result<Found, Fail> {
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
        };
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
                    Fail::Budget => format!("the search spent its {} casts without getting through", self.costs.casts),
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

    /// Lay a path through the world, every piece and via asked again as it goes in; a miss takes
    /// the whole path up again (L3).
    fn lay(&mut self, net: usize, found: &Found) -> bool {
        let conn = self.next_conn;
        self.next_conn += 1;
        let width = self.w.rules.width(net);
        let (dia, drill) = self.w.rules.via(net);
        let mut hits = Hits::new();
        let mut ids = Vec::new();
        let mut ok = true;
        let mut vias: Vec<Pt> = found.pts.windows(2).filter(|p| p[0].1 != p[1].1).map(|p| p[1].0).collect();
        vias.extend(found.land);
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
        let _ = vias;
        if !ok {
            self.w.rip(conn);
            self.prof.lay_misses += 1;
            self.why.entry(net).or_insert_with(|| "a path found could not be laid as found".to_string());
            return false;
        }
        self.net_items[net].extend(&ids);
        self.hulls.add_laid(&self.w, &ids);
        self.paths.push(PathRec { conn, net, items: ids, alive: true });
        true
    }

    /// Tell the callback how the run stands, every so many searches; false when it says stop.
    fn tick(&mut self, cb: &mut dyn FnMut(&Router, &IterStat) -> bool, t0: Instant, force: bool) {
        if self.stopped || (!force && !self.prof.searches.is_multiple_of(TICK)) || self.prof.searches == 0 {
            return;
        }
        let (tracks, vias) = self.w.laid();
        let nets: Vec<NetOut> = self.nets.iter().map(|&(net, plane)| NetOut { net, plane, missing: self.missing.get(&net).copied().unwrap_or(0), why: String::new() }).collect();
        let missing = nets.iter().map(|n| n.missing).sum();
        let st = IterStat {
            stage: "free",
            iter: self.prof.searches / TICK,
            rerouted: self.prof.found,
            conflict_nets: 0,
            conflict_cells: 0,
            missing,
            length: tracks.iter().map(|t| t.a.dist(t.b)).sum(),
            vias: vias.len(),
            ms: t0.elapsed().as_millis(),
        };
        let out = Outcome { nets, tracks, vias, ..Default::default() };
        let r = Router::carrier(self.board, self.params, out);
        self.ticks.push(st.clone());
        if !cb(&r, &st) {
            self.stopped = true;
        }
    }

    /// The net order: planes first, then by the shortest open link, short first.
    fn order(&mut self) -> Vec<(usize, bool)> {
        let mut keyed: Vec<(bool, f64, usize, bool)> = Vec::new();
        for &(net, plane) in &self.nets.clone() {
            let plane = plane && self.agreed & self.board.zone_layers(net) != 0;
            let comps = self.components(net);
            self.missing.insert(net, self.open(net));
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
            keyed.push((!plane, short, net, plane));
        }
        keyed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
        keyed.into_iter().map(|k| (k.2, k.3)).collect()
    }

    fn route_all(&mut self, cb: &mut dyn FnMut(&Router, &IterStat) -> bool, t0: Instant) {
        for &(net, plane) in &self.nets.clone() {
            if plane && self.agreed & self.board.zone_layers(net) == 0 {
                self.warnings.push(format!("{}: carried by a plane on no layer that both the layer roles and the board take for a plane; routed with tracks", self.board.net_name(net)));
            }
        }
        for (net, plane) in self.order() {
            if self.stopped {
                break;
            }
            if plane {
                self.route_plane(net, cb, t0);
            } else {
                self.route_signal(net, cb, t0);
            }
            self.missing.insert(net, self.open(net));
        }
    }

    /// A net joined by tracks: its smallest piece to the rest, again and again (S7).
    fn route_signal(&mut self, net: usize, cb: &mut dyn FnMut(&Router, &IterStat) -> bool, t0: Instant) {
        let mut failed: BTreeSet<u32> = BTreeSet::new();
        let mut rounds = 0;
        // Every round joins two pieces or marks one failed: twice the pieces at the start is room
        // enough, and a stop should a join ever not take.
        let cap = 2 * self.components(net).len() + 8;
        loop {
            let comps: Vec<Comp> = self.components(net).into_iter().filter(|c| c.pads > 0).collect();
            if comps.len() <= 1 || self.stopped {
                break;
            }
            rounds += 1;
            if rounds > cap {
                break;
            }
            let Some(src) = (0..comps.len()).filter(|&c| !failed.contains(&comps[c].items[0])).min_by_key(|&c| (comps[c].items.len(), comps[c].items[0])) else { break };
            let sources = self.attaches(net, &comps[src], src, false);
            let targets: Vec<Attach> = (0..comps.len()).filter(|&c| c != src).flat_map(|c| self.attaches(net, &comps[c], c, true)).collect();
            let r = self.search(net, sources, targets, None);
            let laid = match r {
                Ok(f) => self.lay(net, &f),
                Err(_) => false,
            };
            if !laid {
                failed.insert(comps[src].items[0]);
            }
            self.tick(cb, t0, false);
        }
    }

    /// A net carried by a plane: every piece of it not standing on the plane gets there, by a via
    /// inside the zone or by joining a piece that stands on it.
    fn route_plane(&mut self, net: usize, cb: &mut dyn FnMut(&Router, &IterStat) -> bool, t0: Instant) {
        let board = self.board;
        let keepouts = self.keepouts.clone();
        let layers: Vec<usize> = (0..board.layers.len()).filter(|&l| self.agreed & board.zone_layers(net) & (1 << l) != 0).collect();
        let land = move |p: Pt| layers.iter().any(|&l| board.zone_at(p, l, &keepouts).is_some_and(|z| board.zones[z].net == net));
        let mut tried: BTreeSet<u32> = BTreeSet::new();
        loop {
            if self.stopped {
                break;
            }
            let comps = self.components(net);
            let Some(src) = (0..comps.len()).find(|&c| comps[c].pads > 0 && !comps[c].landed && !tried.contains(&comps[c].items[0])) else { break };
            tried.insert(comps[src].items[0]);
            let sources = self.attaches(net, &comps[src], src, false);
            let targets: Vec<Attach> = (0..comps.len()).filter(|&c| c != src && comps[c].landed).flat_map(|c| self.attaches(net, &comps[c], c, true)).collect();
            let r = self.search(net, sources, targets, Some(&land));
            if let Ok(f) = r {
                self.lay(net, &f);
            }
            self.tick(cb, t0, false);
        }
        let unlanded = self.components(net).iter().filter(|c| c.pads > 0 && !c.landed).count();
        if unlanded > 0 {
            self.why.entry(net).or_insert_with(|| "no via to the plane fits".to_string());
            self.warnings.push(format!("{}: {unlanded} piece(s) got no via to the plane", board.net_name(net)));
        }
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

    fn take_back(&mut self, k: usize, why: &str) {
        let p = &mut self.paths[k];
        if !p.alive {
            return;
        }
        p.alive = false;
        let (conn, net) = (p.conn, p.net);
        self.w.rip(conn);
        self.prof.taken_back += 1;
        self.warnings.push(format!("a path of {} was taken back: {why}", self.board.net_name(net)));
        self.why.entry(net).or_insert_with(|| format!("a path was taken back: {why}"));
    }

    /// The board as it would be written.
    fn finished(&self) -> Board {
        let mut b = self.board.clone();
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
                let mut at: Vec<(Pt, usize, usize)> = rep.violations.iter().filter(|v| matches!(v.kind, "clearance" | "edge" | "keepout" | "via_pad")).map(|v| (v.at, v.nets.0, v.nets.1)).collect();
                at.extend(world::hole_to_hole_faults(&b).iter().map(|v| (v.at, v.nets.0, v.nets.1)));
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
        Outcome { nets, tracks, vias, warnings: std::mem::take(&mut self.warnings), walled, stats: std::mem::take(&mut self.ticks), profile: self.prof.clone() }
    }
}
