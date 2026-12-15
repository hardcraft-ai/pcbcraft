// SPDX-License-Identifier: Apache-2.0
//! A quick look at a board before work is spent on it: how hard it is to route, how long a run
//! takes on this machine, and what different amounts of effort would look like.
//!
//! The look costs one round of routing. Nothing here decides anything: it gives the person, or
//! the assistant working for them, the figures to choose with.

use crate::board::{Board, PadKind, NO_NET};
use crate::json::Json;
use crate::route::{LayerRole, RouteParams, Router};

/// A full run takes about this many times the first round: the rounds get shorter as fewer nets
/// are still moving, and stage two adds its share. Measured on boards from 40 to 420 parts, where
/// it came out between 7 and 27.
const RUN_PER_ROUND: f64 = 20.0;
/// The rescue of the nets a run leaves open tries each of them about this many ways, each about
/// as long as one round here. How many nets stay open one round cannot tell: on a card of 55 nets
/// that left one open the rescue took a second, on one of 230 parts that left 150 links open it
/// took 300 to 360 s (GitHub #13). So the run is given as a span: the routing alone, and the
/// routing with the rescue of every net that might stay open, within the rescue's budget.
const RESCUE_TRIES: f64 = 4.0;
/// Branches side by side each run slower than one alone: the cores are not all alike and they
/// share the memory.
const SIDE_BY_SIDE: f64 = 1.5;

/// One amount of effort a person can order: what is run, and what it costs in time here.
pub struct Level {
    pub name: &'static str,
    pub what: &'static str,
    pub branches: usize,
    pub generations: usize,
    /// Assistants worth setting on the nets that stay open afterwards. A suggestion for whoever
    /// drives the tool; the tool itself starts none.
    pub agents: usize,
    /// How long, here: with every branch routing whole, and with each rescuing what it left open.
    pub seconds: f64,
    pub seconds_max: f64,
}

/// The levels of effort on a machine with `cores` cores to spare. With `hurry` everything that
/// can run at once does: all cores, and the assistants side by side instead of one at a time.
pub fn levels(run_s: f64, run_max_s: f64, cores: usize, hurry: bool) -> Vec<Level> {
    let c = cores.max(1);
    let wall = |run_s: f64, branches: usize, generations: usize| {
        let rounds = branches.div_ceil(c) as f64 * generations as f64;
        rounds * run_s * if branches > 1 { SIDE_BY_SIDE } else { 1.0 }
    };
    let mut v = vec![
        Level { name: "look", what: "one run with the parameters as they are", branches: 1, generations: 1, agents: 0, seconds: 0.0, seconds_max: 0.0 },
        Level { name: "normal", what: "one generation of branches, the best kept", branches: c, generations: 1, agents: 0, seconds: 0.0, seconds_max: 0.0 },
        Level { name: "thorough", what: "four generations, the best breeding the next", branches: c, generations: 4, agents: 1, seconds: 0.0, seconds_max: 0.0 },
        Level { name: "relentless", what: "eight generations of twice the branches", branches: 2 * c, generations: 8, agents: if hurry { 3 } else { 2 }, seconds: 0.0, seconds_max: 0.0 },
    ];
    for l in &mut v {
        l.seconds = wall(run_s, l.branches, l.generations);
        l.seconds_max = wall(run_max_s, l.branches, l.generations);
    }
    v
}

/// The branches and generations of a level by name.
pub fn level(name: &str, cores: usize) -> Option<(usize, usize)> {
    levels(0.0, 0.0, cores, false).into_iter().find(|l| l.name == name).map(|l| (l.branches, l.generations))
}

pub struct Probe {
    pub parts: usize,
    pub pads: usize,
    pub nets: usize,
    pub links: usize,
    pub layers: usize,
    pub signal_layers: usize,
    pub board_mm2: f64,
    /// Shortest possible wiring, mm.
    pub wiring_mm: f64,
    /// Share of the routing area that the shortest possible wiring would cover at this board's
    /// track width and clearance.
    pub demand: f64,
    /// Smallest pad pitch on a part with eight pads or more, mm.
    pub finest_pitch: f64,
    pub fine_parts: usize,
    /// After one round: grid cells where nets overlap, per net.
    pub crowding: f64,
    /// Links that not even crossing other nets gets through: fixed copper is in the way.
    pub walled: usize,
    /// Balls of fine-pitch parts boxed in by their neighbours: reached only through a via in the pad.
    pub in_pad: usize,
    pub warnings: Vec<String>,
    /// One round here, and the estimate for a whole run, seconds: `run_s` the routing alone (a
    /// board that routes whole), `run_max_s` with the rescue of the nets it may leave open, at
    /// most `rescue_max_s` (the rescue's budget; infinite without one).
    pub round_s: f64,
    pub run_s: f64,
    pub run_max_s: f64,
    pub rescue_max_s: f64,
    /// 0 easy … 1 at the limit of what routes … above: expect open connections.
    pub difficulty: f64,
    pub reasons: Vec<String>,
}

pub fn probe(board: &Board, params: &RouteParams) -> Probe {
    let mut b = board.clone();
    b.tracks.clear();
    b.vias.clear();
    let net_pads = b.net_pads();
    let nets = net_pads.iter().filter(|p| p.len() >= 2).count();
    let links: usize = net_pads.iter().map(|p| p.len().saturating_sub(1)).sum();
    let pads: usize = b.parts.iter().map(|p| p.pads.len()).sum();
    let bb = b.bbox();
    let board_mm2 = bb.w() * bb.h();
    let wiring_mm = b.airwire_length();

    let mut finest_pitch = f64::INFINITY;
    let mut fine_parts = 0;
    for part in &b.parts {
        let smd: Vec<_> = part.pads.iter().filter(|p| p.kind == PadKind::Smd && p.net != NO_NET).collect();
        if smd.len() < 8 {
            continue;
        }
        let mut pitch = f64::INFINITY;
        for (i, a) in smd.iter().enumerate() {
            // Pads on different layers (an edge connector's on both faces), or one pad drawn in
            // two pieces at one place, have no pitch between them (GitHub #31).
            for c in smd[i + 1..].iter().filter(|c| a.layers & c.layers != 0 && a.pos.dist(c.pos) > 1e-3) {
                pitch = pitch.min(a.pos.dist(c.pos));
            }
        }
        finest_pitch = finest_pitch.min(pitch);
        fine_parts += (pitch <= 0.65) as usize;
    }

    // The look is a round of the grid router whichever router the run is to use: the free router
    // has no measure of its own yet, and whoever shows these figures for it says whose they are.
    let mut r = Router::new(&b, params);
    let signal_layers = r.roles.iter().filter(|x| **x != LayerRole::Plane).count();
    let st = r.sample();
    let round_s = st.ms as f64 / 1000.0;
    let pitch = b.rules.track_width + b.rules.clearance;
    let demand = wiring_mm * pitch / (board_mm2 * signal_layers.max(1) as f64).max(1.0);
    let crowding = st.conflict_cells as f64 / nets.max(1) as f64;

    // Each sign of trouble on its own scale, 1 = where boards stop routing completely.
    let mut reasons = Vec::new();
    let by_demand = demand / 0.10;
    let by_crowding = crowding / 60.0;
    let by_walls = if st.missing > 0 { 1.0 + st.missing as f64 / 10.0 } else { 0.0 };
    if by_demand > 0.6 {
        reasons.push(format!("the shortest possible wiring alone would cover {:.0} % of the routing area", demand * 100.0));
    }
    if by_crowding > 0.6 {
        reasons.push(format!("after one round the nets overlap in {:.0} grid cells per net", crowding));
    }
    if r.in_pad > 0 {
        reasons.push(format!("{} pad(s) can only be reached by a via in the pad: the fab fills and caps those vias", r.in_pad));
    }
    if st.missing > 0 {
        reasons.push(format!("{} link(s) have no way through the fixed copper, whatever the other nets do", st.missing));
    }
    // Fine pitch with rules as large as the grid: the ways out of such parts are few and exact.
    let by_pitch = if finest_pitch < 0.5 && pitch >= 2.0 * params.grid { 0.9 } else { 0.0 };
    if by_pitch > 0.0 {
        reasons.push(format!("pads at {:.2} mm pitch: little room between them for a {} mm track on a {} mm grid", finest_pitch, b.rules.track_width, params.grid));
    }
    // Two locked parts that overlap were put so (a shield frame and what is in it), as for `place`.
    let chk = crate::drc::check(&b);
    let overlaps = chk.count("courtyard") - chk.courtyard_fixed(&b);
    if overlaps * 4 > b.parts.len() {
        reasons.push(format!("{overlaps} courtyards overlap: the board is not placed yet, and these figures say little before it is"));
    }
    if signal_layers <= 2 && b.layers.len() > 2 {
        reasons.push(format!("only {} of {} layers carry signals, the rest are planes", signal_layers, b.layers.len()));
    }
    let difficulty = by_demand.max(by_crowding).max(by_walls).max(by_pitch);
    let route_s = round_s * RUN_PER_ROUND;
    let rescue_max_s = match params.rescue_seconds {
        x if x > 0.0 => x,
        x if x < 0.0 => f64::INFINITY,
        _ => route_s.max(600.0),
    };
    // Nets are left open from about difficulty 0.7 on; below, the rescue has little to do.
    let rescue_s = if difficulty >= 0.7 { (nets as f64 * RESCUE_TRIES * round_s).min(rescue_max_s) } else { 0.0 };

    Probe {
        parts: b.parts.len(),
        pads,
        nets,
        links,
        layers: b.layers.len(),
        signal_layers,
        board_mm2,
        wiring_mm,
        demand,
        finest_pitch,
        fine_parts,
        crowding,
        walled: st.missing,
        in_pad: r.in_pad,
        warnings: r.warnings.clone(),
        round_s,
        run_s: route_s,
        run_max_s: route_s + rescue_s,
        rescue_max_s,
        difficulty,
        reasons,
    }
}

impl Probe {
    pub fn grade(&self) -> &'static str {
        match self.difficulty {
            d if d < 0.4 => "easy",
            d if d < 0.8 => "moderate",
            d if d < 1.2 => "hard",
            _ => "very hard",
        }
    }

    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("parts", self.parts.into()),
            ("pads", self.pads.into()),
            ("nets", self.nets.into()),
            ("links", self.links.into()),
            ("layers", self.layers.into()),
            ("signal_layers", self.signal_layers.into()),
            ("board_mm2", self.board_mm2.round().into()),
            ("wiring_mm", self.wiring_mm.round().into()),
            ("demand", ((self.demand * 1000.0).round() / 1000.0).into()),
            ("finest_pitch", if self.finest_pitch.is_finite() { ((self.finest_pitch * 100.0).round() / 100.0).into() } else { Json::Null }),
            ("fine_parts", self.fine_parts.into()),
            ("crowding", ((self.crowding * 10.0).round() / 10.0).into()),
            ("walled_links", self.walled.into()),
            ("vias_in_pads", self.in_pad.into()),
            ("round_s", ((self.round_s * 100.0).round() / 100.0).into()),
            ("run_s", self.run_s.round().into()),
            ("run_max_s", self.run_max_s.round().into()),
            ("rescue_max_s", if self.rescue_max_s.is_finite() { self.rescue_max_s.round().into() } else { Json::Null }),
            ("difficulty", ((self.difficulty * 100.0).round() / 100.0).into()),
            ("grade", self.grade().into()),
            ("reasons", Json::Arr(self.reasons.iter().map(|r| r.as_str().into()).collect())),
        ])
    }
}
