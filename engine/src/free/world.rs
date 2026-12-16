// SPDX-License-Identifier: Apache-2.0
//! The free router's world: every obstacle of the board as a core grown by a radius (see
//! `free::geom`), the copper the router lays itself, a bucket index over both, and the two
//! questions the search asks of it: may a piece of track go from here to there, and may a via
//! stand here. Each answer is a list of what is in the way, hard (pads, copper that stays, the
//! board edge, keep-outs, a layer the net may not use) or soft (copper this run laid for another
//! connection, which a later stage may move out of the way at a price).
//!
//! Legal by construction rests on this file: the router lays copper only where these answers were
//! empty, so they must say no wherever the board's own check (`drc::check`) would find a fault,
//! and for hole-to-hole spacing, which that check does not look at, wherever KiCad's would. Every
//! need below is `drc::check`'s, term for term (clearance per pair of nets with `among`, a drilled
//! pad's and a via's ring against the hole clearance, a hole without copper at the hole clearance
//! alone, the board edge, keep-outs, the layers and vias a net class allows, a via beside a surface
//! pad of its own net), and the distances are exact (closed forms of `free::geom`) where the check
//! searches. A piece is accepted when every gap is at least the need less [`ACCEPT`]: 0.1 µm, ten
//! times inside the check's own 1 µm, and KiCad measured to pass at the exact limit and 0.1 µm
//! under it (design.md L1, step1-measurements.md).
//!
//! Two answers are stricter than the check on purpose: a via may not stand in a surface pad of its
//! own net unless the pad is named for a via in the pad (`RouteParams::in_pad`; the check lets any
//! via centred in a pad pass), and holes keep the board's hole-to-hole distance from every other
//! hole, of their own net too.
//!
//! The index is one uniform grid of 1 mm buckets per copper layer (I7). An item is listed in the
//! buckets its copper's box touches; a long segment is cut into pieces of a bucket's length first,
//! so a diagonal track does not fill the whole box round it. A query walks its own piece the same
//! way with the box grown by the largest need, and a stamp per item takes out the repeats. Taking
//! copper up only marks it dead; the buckets are swept when the dead outnumber a quarter of the
//! living. Nothing here hashes, so the order of every answer follows the order things were made.

use super::geom::{in_soup, pt_seg, sd_pt_poly, sd_pt_rect, sd_seg_rect, seg_poly, seg_seg, Rect};
use crate::board::{Board, PadKind, Track, Via, NO_NET};
use crate::drc::{self, Violation};
use crate::geom::{Aabb, Pt};
use crate::route::{self, LayerRole, RouteParams};
use std::collections::BTreeMap;

/// A piece or via is legal when every gap is at least its need less this, mm.
pub const ACCEPT: f64 = 1e-7;
/// A track and a keep-out are the one pair KiCad holds to the nanometre: it faults a track whose
/// copper reaches 10 nm into a keep-out for tracks, and passes it touching (measured 13.12.2026
/// with KiCad 10.0.8, step1-measurements.md M1). So a track keeps this much clear of a keep-out
/// instead of being let [`ACCEPT`] into it, mm.
pub const KEEPOUT_FIRM: f64 = 1e-5;
/// The largest bend between two pieces of a chain that is taken for an arc cut into chords, deg:
/// the reader cuts arcs into chords of at most 10° and circles into 48 (7.5°).
const ARC_CHORD_DEG: f64 = 10.5;
/// How far the router's own turning points stand off an obstacle beyond the need, mm: it goes into
/// the radius of the hulls the search walks round, never into the test of legality. With it the
/// router's corners stand a micrometre off, while an exact fit (a channel of w + 2 × need, copper
/// kept at exactly the clearance) stays passable.
pub const HUG: f64 = 0.001;
/// The side of a bucket of the index, mm.
pub const CELL: f64 = 1.0;
/// The owner of copper that is not the router's (`Item::conn`), and the item of a blocker that is
/// no item (a layer the net may not use).
pub const NONE: u32 = u32::MAX;

/// The middle of a piece of copper or of an obstacle; the copper is this grown by `Item::r`.
#[derive(Clone, Debug, PartialEq)]
pub enum Core {
    Pt(Pt),
    Seg(Pt, Pt),
    Rect(Rect),
    /// An area: a keep-out.
    Poly(Vec<Pt>),
}

impl Core {
    /// Distance from a point: signed for areas (negative inside a rectangle or polygon).
    pub fn dist_pt(&self, p: Pt) -> f64 {
        match self {
            Core::Pt(c) => p.dist(*c),
            Core::Seg(a, b) => pt_seg(p, *a, *b).0,
            Core::Rect(r) => sd_pt_rect(p, r),
            Core::Poly(poly) => sd_pt_poly(p, poly),
        }
    }

    /// Distance from segment a–b, with where along a→b it is least. Into a rectangle it is
    /// negative (the depth); into a polygon 0.
    pub fn dist_seg(&self, a: Pt, b: Pt) -> (f64, f64) {
        match self {
            Core::Pt(c) => pt_seg(*c, a, b),
            Core::Seg(c, d) => seg_seg(a, b, *c, *d),
            Core::Rect(r) => sd_seg_rect(a, b, r),
            Core::Poly(poly) => seg_poly(a, b, poly),
        }
    }

    fn aabb(&self) -> Aabb {
        let mut b = Aabb::empty();
        match self {
            Core::Pt(c) => b.add(*c),
            Core::Seg(p, q) => {
                b.add(*p);
                b.add(*q);
            }
            Core::Rect(r) => b = r.aabb(),
            Core::Poly(poly) => poly.iter().for_each(|p| b.add(*p)),
        }
        b
    }
}

/// What an item is, with what its needs are told from.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// A pad: `pad` is its index in `Board::abs_pads`. `ring` and `drill` as `AbsPad`'s;
    /// `via_gap` is what a via of its own net keeps from it when it is a surface pad
    /// (`drc::via_pad_gap`); `in_pad`: named for a via in the pad.
    Pad { pad: usize, part: usize, kind: PadKind, ring: f64, drill: f64, via_gap: f64, in_pad: bool },
    /// A piece of track. `sag`: how far the arc it is a chord of bulges past it (0 for a
    /// straight track), which is in `Item::r` too.
    Track { sag: f64 },
    Via { dia: f64, drill: f64 },
    /// A segment of the board's outline, on every layer; `sag` as for a track, added to its need.
    Edge { sag: f64 },
    Keepout { no_tracks: bool, no_vias: bool },
}

/// One thing in the world.
#[derive(Clone, Debug)]
pub struct Item {
    pub core: Core,
    /// The copper round the core: half a track's width (and the bulge of the arc it is a chord
    /// of), a via's radius, a pad's corner radius.
    pub r: f64,
    pub layers: u32,
    pub net: usize,
    pub kind: Kind,
    /// Stays where it is: the board's pads, outline and keep-outs, and the copper the board
    /// came with.
    pub fixed: bool,
    /// The connection the router laid it for; [`NONE`] for what is fixed.
    pub conn: u32,
    pub alive: bool,
    /// The box round its copper (or its hole, if that is larger).
    pub bb: Aabb,
}

impl Item {
    /// The area of its copper, mm²: a track, a via or a pad with copper, by its own shape (a
    /// rounded box as the box round it). Nothing else has any.
    pub fn copper_area(&self) -> f64 {
        if !matches!(self.kind, Kind::Track { .. } | Kind::Via { .. } | Kind::Pad { .. }) || matches!(self.kind, Kind::Pad { kind: PadKind::NpThru, .. }) {
            return 0.0;
        }
        let r = self.r;
        match &self.core {
            Core::Pt(_) => std::f64::consts::PI * r * r,
            Core::Seg(a, b) => a.dist(*b) * 2.0 * r + std::f64::consts::PI * r * r,
            Core::Rect(q) => (2.0 * q.ex + 2.0 * r) * (2.0 * q.ey + 2.0 * r),
            Core::Poly(_) => 0.0,
        }
    }

    /// The hole's size, when it has one.
    pub fn drill(&self) -> Option<f64> {
        match self.kind {
            Kind::Via { drill, .. } => Some(drill),
            Kind::Pad { kind: PadKind::Thru | PadKind::NpThru, drill, .. } if drill > 0.0 => Some(drill),
            _ => None,
        }
    }

    /// Where the hole is: the middle of the core.
    pub fn centre(&self) -> Pt {
        match &self.core {
            Core::Pt(c) => *c,
            Core::Rect(r) => r.c,
            Core::Seg(a, b) => (*a + *b) * 0.5,
            Core::Poly(p) => p.first().copied().unwrap_or_default(),
        }
    }
}

/// Why something is in the way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// Too near copper of another net (or a hole without copper).
    Clearance,
    /// A hole too near another hole.
    HoleToHole,
    Edge,
    Keepout,
    /// The net's class keeps it off this layer.
    Layer,
    /// The layer is a plane: no tracks on it.
    Role,
    /// The net's class takes no vias.
    NoVias,
    /// A via too near a surface pad of its own net, or in one not named for it.
    ViaPad,
}

/// One thing in the way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// Where along the piece it is first met, 0 to 1 (0 for a via).
    pub t: f64,
    pub item: u32,
    /// Its owner, for soft copper; [`NONE`] for hard.
    pub conn: u32,
    /// The gap there is and the gap needed, mm.
    pub gap: f64,
    pub need: f64,
    pub why: Why,
}

/// The answer to a query, and the query's scratch: kept by the caller and reused.
#[derive(Clone, Debug, Default)]
pub struct Hits {
    /// Fixed things in the way, by where they are first met (for a via: the worst first).
    pub hard: Vec<Hit>,
    /// Copper this run laid for other connections, the same way.
    pub soft: Vec<Hit>,
    mark: Vec<u32>,
    epoch: u32,
    cells: Vec<usize>,
    cand: Vec<u32>,
}

impl Hits {
    pub fn new() -> Hits {
        Hits::default()
    }

    /// Nothing in the way.
    pub fn free(&self) -> bool {
        self.hard.is_empty() && self.soft.is_empty()
    }

    fn start(&mut self, n: usize) {
        self.hard.clear();
        self.soft.clear();
        self.cand.clear();
        if self.mark.len() < n {
            self.mark.resize(n, 0);
        }
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.mark.iter_mut().for_each(|m| *m = 0);
            self.epoch = 1;
        }
    }
}

/// The rules of the board, per net, read once.
#[derive(Clone, Debug)]
pub struct NetRules {
    /// Per net, its class's slot.
    slot: Vec<usize>,
    slots: usize,
    /// Clearance per pair of slots (`Board::pair_clearance`, `among` included).
    pair: Vec<f64>,
    layers: Vec<u32>,
    no_vias: Vec<bool>,
    width: Vec<f64>,
    via: Vec<(f64, f64)>,
    pub edge_clearance: f64,
    pub hole_clearance: f64,
    pub hole_to_hole: f64,
}

impl NetRules {
    pub fn of(board: &Board) -> NetRules {
        let slot_of = |net: usize| match board.net_class.get(net) {
            Some(&k) if k > 0 && k <= board.classes.len() => k,
            _ => 0,
        };
        let slots = board.classes.len() + 1;
        let slot: Vec<usize> = (0..board.nets.len().max(1)).map(slot_of).collect();
        // A net of each class stands for it: what the board answers for that net is the class's.
        let mut rep: Vec<Option<usize>> = vec![None; slots];
        for (net, &s) in slot.iter().enumerate() {
            rep[s].get_or_insert(net);
        }
        let mut pair = vec![board.rules.clearance; slots * slots];
        for i in 0..slots {
            for j in 0..slots {
                if let (Some(a), Some(b)) = (rep[i], rep[j]) {
                    pair[i * slots + j] = board.pair_clearance(a, b);
                }
            }
        }
        let per = |f: &dyn Fn(usize) -> u32| (0..slots).map(|s| rep[s].map_or(board.all_layers(), f)).collect::<Vec<u32>>();
        let layers = per(&|n| board.layers_of(n));
        let no_vias = (0..slots).map(|s| rep[s].is_some_and(|n| board.no_vias(n))).collect();
        let class = |s: usize| rep[s].map(|n| board.class_of(n));
        let width = (0..slots).map(|s| class(s).map_or(board.rules.track_width, |c| c.track_width)).collect();
        let via = (0..slots).map(|s| class(s).map_or((board.rules.via_dia, board.rules.via_drill), |c| (c.via_dia, c.via_drill))).collect();
        NetRules {
            slot,
            slots,
            pair,
            layers,
            no_vias,
            width,
            via,
            edge_clearance: board.rules.edge_clearance,
            hole_clearance: board.rules.hole_clearance,
            hole_to_hole: board.rules.hole_to_hole,
        }
    }

    fn slot(&self, net: usize) -> usize {
        self.slot.get(net).copied().unwrap_or(0)
    }

    /// Clearance between copper of two nets.
    pub fn pair(&self, a: usize, b: usize) -> f64 {
        self.pair[self.slot(a) * self.slots + self.slot(b)]
    }

    /// The layers the net's class lets its tracks use.
    pub fn layers_of(&self, net: usize) -> u32 {
        self.layers[self.slot(net)]
    }

    /// Whether the net's class takes no vias (NO_NET is never held to it, as in the check).
    pub fn no_vias(&self, net: usize) -> bool {
        net != NO_NET && self.no_vias[self.slot(net)]
    }

    /// The net's track width.
    pub fn width(&self, net: usize) -> f64 {
        self.width[self.slot(net)]
    }

    /// The net's via: diameter and drill.
    pub fn via(&self, net: usize) -> (f64, f64) {
        self.via[self.slot(net)]
    }

    /// The largest clearance between any two nets.
    fn largest(&self) -> f64 {
        self.pair.iter().copied().fold(0.0, f64::max)
    }
}

/// Copper of one net, as the check counts it: NO_NET is no net, and two pieces of it are apart.
fn same_net(a: usize, b: usize) -> bool {
    a == b && a != NO_NET
}

/// The bucket index: per copper layer a grid of item lists.
#[derive(Clone, Debug)]
struct Grid {
    lo: Pt,
    nx: usize,
    ny: usize,
    cells: Vec<Vec<u32>>,
}

impl Grid {
    fn new(bounds: Aabb, nl: usize) -> Grid {
        let lo = Pt::new(bounds.lo.x - CELL, bounds.lo.y - CELL);
        let nx = (((bounds.hi.x - lo.x) / CELL).ceil() as usize + 2).clamp(1, 4096);
        let ny = (((bounds.hi.y - lo.y) / CELL).ceil() as usize + 2).clamp(1, 4096);
        Grid { lo, nx, ny, cells: vec![Vec::new(); nx * ny * nl] }
    }

    /// The bucket column and row of a coordinate, held to the grid: what lies beyond it is listed
    /// in the buckets of its border, and is found there by any query that reaches out as far.
    fn cx(&self, x: f64) -> usize {
        (((x - self.lo.x) / CELL).floor().max(0.0) as usize).min(self.nx - 1)
    }
    fn cy(&self, y: f64) -> usize {
        (((y - self.lo.y) / CELL).floor().max(0.0) as usize).min(self.ny - 1)
    }

    /// The buckets (as offsets within one layer) a box touches.
    fn boxed(&self, b: &Aabb, out: &mut Vec<usize>) {
        for y in self.cy(b.lo.y)..=self.cy(b.hi.y) {
            for x in self.cx(b.lo.x)..=self.cx(b.hi.x) {
                out.push(y * self.nx + x);
            }
        }
    }

    /// The buckets segment a–b grown by `grow` touches, cut into pieces of a bucket's length
    /// so a diagonal does not take its whole box. Sorted, each once.
    fn along(&self, a: Pt, b: Pt, grow: f64, out: &mut Vec<usize>) {
        out.clear();
        let n = ((a.dist(b) / CELL).ceil() as usize).max(1);
        let d = b - a;
        for i in 0..n {
            let mut bb = Aabb::empty();
            bb.add(a + d * (i as f64 / n as f64));
            bb.add(a + d * ((i + 1) as f64 / n as f64));
            self.boxed(&bb.grow(grow), out);
        }
        out.sort_unstable();
        out.dedup();
    }

    fn cell(&mut self, layer: usize, off: usize) -> &mut Vec<u32> {
        &mut self.cells[layer * self.nx * self.ny + off]
    }

    fn get(&self, layer: usize, off: usize) -> &[u32] {
        &self.cells[layer * self.nx * self.ny + off]
    }
}

/// The board as the free router sees it.
#[derive(Clone, Debug)]
pub struct World {
    items: Vec<Item>,
    nl: usize,
    /// Layers tracks may be laid on: not planes.
    routable: u32,
    pub rules: NetRules,
    grid: Grid,
    edges: Vec<(Pt, Pt)>,
    /// The box a board without an outline keeps to.
    bounds: Aabb,
    by_conn: BTreeMap<u32, Vec<u32>>,
    dead: usize,
    alive: usize,
    /// Per layer, the area of the copper that stands on it, mm² (`Item::copper_area`; pieces over
    /// one another each counted): what the layer balance weighs (a trial, GitHub #34).
    copper: Vec<f64>,
    /// The largest need of a track (clearance, hole clearance, edge) and of a via (and the gap
    /// to a surface pad of its own net), mm.
    reach_track: f64,
    reach_via: f64,
    /// The largest hole in the world, mm.
    max_drill: f64,
}

impl World {
    /// The world of a board as `route::route` hands it over: its pads, outline, keep-outs and the
    /// copper it carries, all fixed.
    pub fn new(board: &Board, params: &RouteParams) -> World {
        let nl = board.layers.len().max(1);
        let all = board.all_layers();
        let roles = route::roles_for(board, params);
        let routable = (0..nl).filter(|&l| roles.get(l) != Some(&LayerRole::Plane)).fold(0u32, |m, l| m | (1 << l));
        let rules = NetRules::of(board);
        let mut items: Vec<Item> = Vec::new();
        let push = |items: &mut Vec<Item>, core: Core, r: f64, layers: u32, net: usize, kind: Kind| {
            let bb = core.aabb().grow(r);
            let mut it = Item { core, r, layers, net, kind, fixed: true, conn: NONE, alive: true, bb };
            // A hole larger than its copper (a hole without copper drawn smaller) is found by
            // the box of its hole.
            if let Some(d) = it.drill() {
                let c = it.centre();
                it.bb.add(Pt::new(c.x - d / 2.0, c.y - d / 2.0));
                it.bb.add(Pt::new(c.x + d / 2.0, c.y + d / 2.0));
            }
            items.push(it);
        };
        for (i, ap) in board.abs_pads().iter().enumerate() {
            let (rect, r) = Rect::of(&ap.shape);
            let part = &board.parts[ap.part];
            let name = format!("{}.{}", part.refdes, part.pads[ap.pad].name);
            let in_pad = ap.kind == PadKind::Smd && params.in_pad.contains(&name);
            let kind = Kind::Pad { pad: i, part: ap.part, kind: ap.kind, ring: ap.ring, drill: ap.drill, via_gap: drc::via_pad_gap(board, ap.layers), in_pad };
            push(&mut items, Core::Rect(rect), r, ap.layers, ap.net, kind);
        }
        // Arcs come off the board as chains of chords, KiCad judges the arc itself (M1: a track
        // at the edge clearance from a round cut-out, measured from the arc, faults at −1 µm),
        // and a chord lies inside its arc by up to its sagitta: 2 µm per mm of radius for a
        // circle's chords, 3.8 for an arc's. Each chord is taken that much wider.
        let track_sag = chord_sags(&board.tracks.iter().map(|t| (t.a, t.b, (t.layer, t.net))).collect::<Vec<_>>());
        for (t, sag) in board.tracks.iter().zip(track_sag) {
            push(&mut items, Core::Seg(t.a, t.b), t.width / 2.0 + sag, 1 << t.layer, t.net, Kind::Track { sag });
        }
        for v in &board.vias {
            push(&mut items, Core::Pt(v.pos), v.dia / 2.0, v.layer_mask(nl), v.net, Kind::Via { dia: v.dia, drill: v.drill });
        }
        let edge_sag = chord_sags(&board.edges.iter().map(|e| (e.0, e.1, (0, 0))).collect::<Vec<_>>());
        let most_sag = edge_sag.iter().copied().fold(0.0, f64::max);
        for (&(a, b), sag) in board.edges.iter().zip(edge_sag) {
            push(&mut items, Core::Seg(a, b), 0.0, all, NO_NET, Kind::Edge { sag });
        }
        for k in board.abs_keepouts() {
            if (k.no_tracks || k.no_vias) && k.poly.len() >= 3 && k.layers != 0 {
                push(&mut items, Core::Poly(k.poly.clone()), 0.0, k.layers, NO_NET, Kind::Keepout { no_tracks: k.no_tracks, no_vias: k.no_vias });
            }
        }
        let bounds = board.bbox();
        let mut span = bounds;
        for it in &items {
            span.add(it.bb.lo);
            span.add(it.bb.hi);
        }
        // An edge's need carries the bulge of its arc; a kept track's is in its box already.
        let reach_track = rules.largest().max(rules.hole_clearance).max(rules.edge_clearance + most_sag);
        let reach_via = reach_track.max(drc::VIA_PAD_GAP_OPEN);
        let mut w = World {
            alive: 0,
            grid: Grid::new(span, nl),
            items: Vec::new(),
            nl,
            routable,
            rules,
            edges: board.edges.clone(),
            bounds,
            by_conn: BTreeMap::new(),
            dead: 0,
            copper: vec![0.0; nl],
            reach_track,
            reach_via,
            max_drill: 0.0,
        };
        for it in items {
            w.add(it);
        }
        w
    }

    fn add(&mut self, it: Item) -> u32 {
        let id = self.items.len() as u32;
        let mut offs = Vec::new();
        match &it.core {
            Core::Seg(a, b) => self.grid.along(*a, *b, it.r, &mut offs),
            _ => self.grid.boxed(&it.bb, &mut offs),
        }
        for l in (0..self.nl).filter(|l| it.layers & (1 << l) != 0) {
            for &o in &offs {
                self.grid.cell(l, o).push(id);
            }
        }
        if let Some(d) = it.drill() {
            self.max_drill = self.max_drill.max(d);
        }
        if it.conn != NONE {
            self.by_conn.entry(it.conn).or_default().push(id);
        }
        self.items.push(it);
        self.alive += 1;
        self.count_copper(id, 1.0);
        id
    }

    /// An item's copper comes onto its layers (`sign` 1) or goes from them (-1).
    fn count_copper(&mut self, id: u32, sign: f64) {
        let it = &self.items[id as usize];
        let (area, layers) = (sign * it.copper_area(), it.layers);
        if area != 0.0 {
            for (l, c) in self.copper.iter_mut().enumerate() {
                if layers & (1 << l) != 0 {
                    *c += area;
                }
            }
        }
    }

    /// Per layer, the area of the copper that stands on it now, mm².
    pub fn copper(&self) -> &[f64] {
        &self.copper
    }

    /// Every item, dead ones included; an item's id is its index.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn item(&self, id: u32) -> &Item {
        &self.items[id as usize]
    }

    pub fn layers(&self) -> usize {
        self.nl
    }

    /// The layers tracks may be laid on.
    pub fn routable(&self) -> u32 {
        self.routable
    }

    /// Lay a piece of track for connection `conn` (not [`NONE`]); its id. Only after `cast` said
    /// the way is free (I3): this does not ask again.
    pub fn lay_track(&mut self, a: Pt, b: Pt, width: f64, layer: usize, net: usize, conn: u32) -> u32 {
        debug_assert!(conn != NONE && layer < self.nl);
        let core = Core::Seg(a, b);
        let bb = core.aabb().grow(width / 2.0);
        self.add(Item { core, r: width / 2.0, layers: 1 << layer, net, kind: Kind::Track { sag: 0.0 }, fixed: false, conn, alive: true, bb })
    }

    /// Lay a through via for connection `conn`; its id. As `lay_track`, after `via_cast`.
    pub fn lay_via(&mut self, p: Pt, dia: f64, drill: f64, net: usize, conn: u32) -> u32 {
        debug_assert!(conn != NONE);
        let core = Core::Pt(p);
        let bb = core.aabb().grow(dia.max(drill) / 2.0);
        self.add(Item { core, r: dia / 2.0, layers: (1u32 << self.nl) - 1, net, kind: Kind::Via { dia, drill }, fixed: false, conn, alive: true, bb })
    }

    /// Take up everything laid for a connection; how many items went.
    pub fn rip(&mut self, conn: u32) -> usize {
        let Some(ids) = self.by_conn.remove(&conn) else { return 0 };
        let mut n = 0;
        for id in ids {
            let it = &mut self.items[id as usize];
            if it.alive {
                it.alive = false;
                n += 1;
                self.count_copper(id, -1.0);
            }
        }
        self.alive -= n;
        self.dead += n;
        if self.dead > 256 && self.dead * 4 > self.alive {
            for c in self.grid.cells.iter_mut() {
                c.retain(|&id| self.items[id as usize].alive);
            }
            self.dead = 0;
        }
        n
    }

    /// Put back what `rip` took up for a connection: the items `ids`, as they were (a rip undone).
    pub fn revive(&mut self, conn: u32, ids: &[u32]) {
        debug_assert!(conn != NONE);
        for &id in ids {
            self.set_alive(id, true);
        }
        self.by_conn.insert(conn, ids.to_vec());
    }

    /// Take a fixed item away (a piece the router may take up), or put it back.
    pub fn set_alive(&mut self, id: u32, alive: bool) {
        let it = &self.items[id as usize];
        if it.alive == alive {
            return;
        }
        if alive {
            // Its buckets may have been swept since it went: list it again where it is missing.
            let mut offs = Vec::new();
            match &it.core {
                Core::Seg(a, b) => self.grid.along(*a, *b, it.r, &mut offs),
                _ => self.grid.boxed(&it.bb, &mut offs),
            }
            let layers = it.layers;
            for l in (0..self.nl).filter(|l| layers & (1 << l) != 0) {
                for &o in &offs {
                    let cell = self.grid.cell(l, o);
                    if !cell.contains(&id) {
                        cell.push(id);
                    }
                }
            }
            self.items[id as usize].alive = true;
            self.alive += 1;
            self.dead = self.dead.saturating_sub(1);
            self.count_copper(id, 1.0);
        } else {
            self.count_copper(id, -1.0);
            self.items[id as usize].alive = false;
            self.alive -= 1;
            self.dead += 1;
        }
    }

    /// The copper laid by the router and still there, in the order it was laid.
    pub fn laid(&self) -> (Vec<Track>, Vec<Via>) {
        let (mut tracks, mut vias) = (Vec::new(), Vec::new());
        for it in self.items.iter().filter(|i| i.alive && !i.fixed) {
            match (&it.core, &it.kind) {
                (Core::Seg(a, b), Kind::Track { .. }) => {
                    tracks.push(Track { a: *a, b: *b, width: 2.0 * it.r, layer: it.layers.trailing_zeros() as usize, net: it.net, locked: false })
                }
                (Core::Pt(p), Kind::Via { dia, drill }) => vias.push(Via { pos: *p, dia: *dia, drill: *drill, net: it.net, span: None, locked: false }),
                _ => {}
            }
        }
        (tracks, vias)
    }

    /// The board's outline, as the soup of segments it was read as.
    pub fn edges(&self) -> &[(Pt, Pt)] {
        &self.edges
    }

    /// The box round the board: its outline's, or the parts' when it has none.
    pub fn bounds(&self) -> Aabb {
        self.bounds
    }

    /// How far from a track's copper anything can ask a gap of it, mm: the largest need.
    pub fn track_reach(&self) -> f64 {
        self.reach_track
    }

    /// How far from a via's centre anything can be in its way, mm, for a via of `dia` and `drill`.
    pub fn via_grow(&self, dia: f64, drill: f64) -> f64 {
        (dia / 2.0 + self.reach_via).max(drill / 2.0 + self.rules.hole_to_hole + self.max_drill / 2.0) + 1e-6
    }

    /// The living items listed near segment a–b grown by `grow` on any of the layers `mask`, each
    /// once, by rising id.
    pub fn near_items(&self, a: Pt, b: Pt, grow: f64, mask: u32, out: &mut Vec<u32>) {
        out.clear();
        let mut cells = Vec::new();
        self.grid.along(a, b, grow, &mut cells);
        for l in (0..self.nl).filter(|l| mask & (1 << l) != 0) {
            for &o in &cells {
                out.extend(self.grid.get(l, o).iter().copied().filter(|&id| self.items[id as usize].alive));
            }
        }
        out.sort_unstable();
        out.dedup();
    }

    /// Inside the board (L5): inside its outline by the even-odd rule over the edges, or, on a
    /// board without one, inside the box round its parts.
    pub fn inside(&self, p: Pt) -> bool {
        if self.edges.is_empty() {
            self.bounds.contains(p)
        } else {
            in_soup(p, &self.edges)
        }
    }

    /// What a track needs from an item for a net: the gap and why, or None when the item is no
    /// obstacle to it (copper of its own net, a keep-out for vias only).
    pub fn track_need(&self, net: usize, x: &Item) -> Option<(f64, Why)> {
        let r = &self.rules;
        match x.kind {
            Kind::Edge { sag } => Some((r.edge_clearance + sag, Why::Edge)),
            Kind::Keepout { no_tracks, .. } => no_tracks.then_some((0.0, Why::Keepout)),
            _ if same_net(net, x.net) => None,
            Kind::Pad { kind: PadKind::NpThru, .. } => Some((r.hole_clearance, Why::Clearance)),
            Kind::Pad { kind: PadKind::Thru, drill, ring, .. } if drill > 0.0 => Some((r.pair(net, x.net).max(r.hole_clearance - ring), Why::Clearance)),
            Kind::Pad { .. } | Kind::Track { .. } => Some((r.pair(net, x.net), Why::Clearance)),
            Kind::Via { dia, drill } => Some((r.pair(net, x.net).max(r.hole_clearance - (dia - drill) / 2.0), Why::Clearance)),
        }
    }

    /// What a via with copper ring `ring` needs from foreign copper `x`: `drc::check`'s terms,
    /// with both rings (L4); a hole without copper wants the hole clearance alone.
    pub fn via_need(&self, net: usize, ring: f64, x: &Item) -> f64 {
        let r = &self.rules;
        let own = r.hole_clearance - ring;
        match x.kind {
            Kind::Pad { kind: PadKind::NpThru, .. } => r.hole_clearance,
            Kind::Pad { kind: PadKind::Thru, drill, ring: xr, .. } if drill > 0.0 => r.pair(net, x.net).max(r.hole_clearance - xr).max(own),
            Kind::Via { dia, drill } => r.pair(net, x.net).max(r.hole_clearance - (dia - drill) / 2.0).max(own),
            _ => r.pair(net, x.net).max(own),
        }
    }

    /// The candidates near segment a–b grown by `grow` on one layer, each once, alive.
    fn near_seg(&self, a: Pt, b: Pt, grow: f64, layer: usize, out: &mut Hits) {
        let mut cells = std::mem::take(&mut out.cells);
        self.grid.along(a, b, grow, &mut cells);
        for &o in &cells {
            for &id in self.grid.get(layer, o) {
                let m = &mut out.mark[id as usize];
                if *m != out.epoch {
                    *m = out.epoch;
                    if self.items[id as usize].alive {
                        out.cand.push(id);
                    }
                }
            }
        }
        out.cells = cells;
    }

    /// Everything a piece of track a→b of half width `h` on `layer` for `net` would be too close
    /// to, into `out`: hard and soft, each by where along a→b it is first met. Free when both
    /// are empty. A layer the net may not use (its class's, or a plane) is one hard blocker,
    /// item [`NONE`], at t = 0, and nothing else is looked at.
    pub fn cast(&self, a: Pt, b: Pt, h: f64, layer: usize, net: usize, out: &mut Hits) {
        out.start(self.items.len());
        let bit = 1u32 << layer;
        let banned = if layer >= self.nl || self.routable & bit == 0 {
            Some(Why::Role)
        } else if net != NO_NET && self.rules.layers_of(net) & bit == 0 {
            Some(Why::Layer)
        } else {
            None
        };
        if let Some(why) = banned {
            out.hard.push(Hit { t: 0.0, item: NONE, conn: NONE, gap: f64::NEG_INFINITY, need: 0.0, why });
            return;
        }
        self.near_seg(a, b, h + self.reach_track + 1e-6, layer, out);
        let cand = std::mem::take(&mut out.cand);
        for &id in &cand {
            let x = &self.items[id as usize];
            let Some((need, why)) = self.track_need(net, x) else { continue };
            let (d, tc) = x.core.dist_seg(a, b);
            let gap = d - x.r - h;
            let tol = if why == Why::Keepout { -KEEPOUT_FIRM } else { ACCEPT };
            if gap < need - tol {
                let t = entry(&x.core, a, b, need + x.r + h - tol, tc);
                let hit = Hit { t, item: id, conn: x.conn, gap, need, why };
                if x.fixed || same_net(net, x.net) {
                    out.hard.push(Hit { conn: NONE, ..hit });
                } else {
                    out.soft.push(hit);
                }
            }
        }
        out.cand = cand;
        let order = |p: &Hit, q: &Hit| p.t.total_cmp(&q.t).then(p.item.cmp(&q.item));
        out.hard.sort_by(order);
        out.soft.sort_by(order);
    }

    /// Everything a through via of the net's class at `p` would be too close to: `via_cast_sized`
    /// with the class's via.
    pub fn via_cast(&self, p: Pt, net: usize, out: &mut Hits) {
        let (dia, drill) = self.rules.via(net);
        self.via_cast_sized(p, dia, drill, net, out);
    }

    /// Everything a through via of `dia` and `drill` for `net` at `p` would be too close to, the
    /// worst first: copper of other nets on every layer (L4), every hole at the board's
    /// hole-to-hole distance, the own net's included, surface pads of its own net at
    /// `drc::via_pad_gap` unless the via stands in one named for it (L2), keep-outs without vias,
    /// the edge. A class without vias is one hard blocker, item [`NONE`].
    pub fn via_cast_sized(&self, p: Pt, dia: f64, drill: f64, net: usize, out: &mut Hits) {
        out.start(self.items.len());
        if self.rules.no_vias(net) {
            out.hard.push(Hit { t: 0.0, item: NONE, conn: NONE, gap: f64::NEG_INFINITY, need: 0.0, why: Why::NoVias });
            return;
        }
        let ring = (dia - drill) / 2.0;
        let h2h = self.rules.hole_to_hole;
        let grow = (dia / 2.0 + self.reach_via).max(drill / 2.0 + h2h + self.max_drill / 2.0) + 1e-6;
        for l in 0..self.nl {
            self.near_seg(p, p, grow, l, out);
        }
        let cand = std::mem::take(&mut out.cand);
        // A via standing in a surface pad of its net that is named for one: then, as in the
        // check, no surface pad of its net asks a gap of it.
        let in_named = cand.iter().any(|&id| {
            let x = &self.items[id as usize];
            matches!(x.kind, Kind::Pad { in_pad: true, .. }) && same_net(net, x.net) && x.core.dist_pt(p) - x.r <= 1e-6
        });
        for &id in &cand {
            let x = &self.items[id as usize];
            let mut hit = |gap: f64, need: f64, why: Why| {
                if gap < need - ACCEPT {
                    let soft = !x.fixed && !same_net(net, x.net);
                    let h = Hit { t: 0.0, item: id, conn: if soft { x.conn } else { NONE }, gap, need, why };
                    if soft {
                        out.soft.push(h)
                    } else {
                        out.hard.push(h)
                    }
                }
            };
            match x.kind {
                Kind::Edge { sag } => hit(x.core.dist_pt(p) - dia / 2.0, self.rules.edge_clearance + sag, Why::Edge),
                Kind::Keepout { no_vias, .. } => {
                    if no_vias {
                        hit(x.core.dist_pt(p) - dia / 2.0, 0.0, Why::Keepout)
                    }
                }
                _ => {
                    let gap = x.core.dist_pt(p) - x.r - dia / 2.0;
                    if !same_net(net, x.net) {
                        hit(gap, self.via_need(net, ring, x), Why::Clearance);
                    } else if let Kind::Pad { kind: PadKind::Smd, via_gap, .. } = x.kind {
                        if !in_named {
                            hit(gap, via_gap, Why::ViaPad);
                        }
                    }
                    if let Some(d) = x.drill() {
                        hit(p.dist(x.centre()) - (drill + d) / 2.0, h2h, Why::HoleToHole);
                    }
                }
            }
        }
        out.cand = cand;
        let order = |p: &Hit, q: &Hit| (q.need - q.gap).total_cmp(&(p.need - p.gap)).then(p.item.cmp(&q.item)).then(p.why.cmp(&q.why));
        out.hard.sort_by(order);
        out.soft.sort_by(order);
    }
}

/// Per segment of a chain, the sagitta of the arc it is a chord of: where it meets another segment
/// of its kind (`key`: layer and net for tracks) end to end at a bend of at most
/// [`ARC_CHORD_DEG`], it is taken for a chord of an arc turning by that bend per chord, whose
/// sagitta is L/2 · tan(bend/4). 0 where nothing meets it so. A slight kink in a straight run is
/// taken the same way, at a cost of micrometres.
fn chord_sags<K: Ord + Copy>(segs: &[(Pt, Pt, K)]) -> Vec<f64> {
    let key = |p: Pt| ((p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64);
    let mut ends: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    for (i, s) in segs.iter().enumerate() {
        if s.0.dist(s.1) > 1e-9 {
            ends.entry(key(s.0)).or_default().push(i);
            ends.entry(key(s.1)).or_default().push(i);
        }
    }
    let most = ARC_CHORD_DEG.to_radians();
    let mut sag = vec![0.0f64; segs.len()];
    for (&p, list) in &ends {
        for (k, &i) in list.iter().enumerate() {
            for &j in &list[k + 1..] {
                let (s, t) = (&segs[i], &segs[j]);
                if s.2 != t.2 {
                    continue;
                }
                // Both directions leaving the joint: a straight run leaves it at 180° apart.
                let at = |x: &(Pt, Pt, K), p: (i64, i64)| if key(x.0) == p { x.1 - x.0 } else { x.0 - x.1 };
                let (u, v) = (at(s, p), at(t, p));
                let bend = std::f64::consts::PI - (u.dot(v) / (u.len() * v.len())).clamp(-1.0, 1.0).acos();
                if bend > 1e-6 && bend <= most {
                    for x in [i, j] {
                        let l = segs[x].0.dist(segs[x].1);
                        sag[x] = sag[x].max(l / 2.0 * (bend / 4.0).tan());
                    }
                }
            }
        }
    }
    sag
}

/// Where along a→b a core is first nearer than `reach` to the centre line: the distance to a
/// convex core is convex along the line, so it falls all the way from a to the nearest point `tc`,
/// and halving that stretch finds the entry. (Into a keep-out of concave outline it finds an entry,
/// not always the first; its only use is the order of blockers.)
fn entry(core: &Core, a: Pt, b: Pt, reach: f64, tc: f64) -> f64 {
    let at = |t: f64| core.dist_pt(a + (b - a) * t);
    if at(0.0) < reach {
        return 0.0;
    }
    let (mut lo, mut hi) = (0.0, tc);
    for _ in 0..32 {
        let mid = (lo + hi) / 2.0;
        if at(mid) < reach {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// Holes nearer each other than the board's hole-to-hole distance, as KiCad counts them and
/// `drc::check` does not: every via and drilled pad against every other, of any nets, with the
/// check's tolerance of 1 µm. Pads of one part are left out (their spacing is the footprint's).
/// Kind "hole_to_hole"; `actual` and `required` are edge-to-edge gaps.
pub fn hole_to_hole_faults(board: &Board) -> Vec<Violation> {
    let need = board.rules.hole_to_hole;
    // (centre, drill, net, part, what)
    let mut holes: Vec<(Pt, f64, usize, Option<usize>, String)> = Vec::new();
    for ap in board.abs_pads() {
        if ap.kind != PadKind::Smd && ap.drill > 0.0 {
            let part = &board.parts[ap.part];
            holes.push((ap.shape.c, ap.drill, ap.net, Some(ap.part), format!("hole of pad {}.{}", part.refdes, part.pads[ap.pad].name)));
        }
    }
    for v in &board.vias {
        holes.push((v.pos, v.drill, v.net, None, format!("via {}", board.net_name(v.net))));
    }
    // Swept along x: a pair further apart in x than the largest reach cannot fault.
    holes.sort_by(|p, q| p.0.x.total_cmp(&q.0.x).then(p.0.y.total_cmp(&q.0.y)));
    let big = holes.iter().map(|h| h.1).fold(0.0, f64::max);
    let mut out = Vec::new();
    for i in 0..holes.len() {
        for j in i + 1..holes.len() {
            let (a, b) = (&holes[i], &holes[j]);
            if b.0.x - a.0.x > big + need + 1e-6 {
                break;
            }
            if a.3.is_some() && a.3 == b.3 {
                continue;
            }
            let gap = a.0.dist(b.0) - (a.1 + b.1) / 2.0;
            if gap < need - 1e-6 {
                out.push(Violation { kind: "hole_to_hole", nets: (a.2, b.2), at: (a.0 + b.0) * 0.5, actual: gap, required: need, what: format!("{} – {}", a.4, b.4) });
            }
        }
    }
    out
}
