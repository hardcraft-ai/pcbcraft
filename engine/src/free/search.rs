// SPDX-License-Identifier: Apache-2.0
//! The search of the free router (design.md §4 as overridden by S1–S8): A* (Hart, Nilsson and
//! Raphael, 1968) over a lazy visibility graph (Lozano-Pérez and Wesley, 1979).
//!
//! A state is a point, a layer and the direction the path arrived in (S1 says the octant; the
//! degree is used, see [`heading`]): the bend rule (no bend of more than 88°, I6) depends on where a
//! path came from, so one point may be reached both ways and both kept. Arrival is forgotten at vias
//! and pad centres, where `drc::corners` counts no corner. Where a path meets an end of its net's
//! tracks already there, away from a pad or via, the two must meet at more than 90.6° too, or the
//! check counts a corner there ([`Search::joints_ok`]).
//!
//! Nodes are made only when an edge to them is legal (`World::cast` free, piece by piece), so every
//! path the search returns is legal as it stands, against the world as it was asked. Expansion is
//! partial (S6): first the straight casts at the nearest goals and the turning points round the first
//! thing in the way (tier 0); only when the node comes up again, dearer by a via, the via sites and
//! the waypoints beside targets on other layers (tier 1). The budget is counted in casts (one cast
//! is about half a microsecond), never in time (I4), so the same board gives the same result.
//!
//! Costs (S8): a piece costs its length times the layer's factor, `layer_cost` (held ≥ 1) × (1 +
//! dir_penalty × sin² of its angle to the layer's direction); a bend `turn` per 45°; a via
//! `via_cost`. The estimate is the straight (or, in 45 mode, the octilinear) distance to the nearest
//! target, and a via more when no target is on the node's layer; weighted 1.2 (f = g + 1.2 h).
//!
//! In 45 mode an edge is a straight piece when it is octilinear, else one of its two knees; when both
//! fail, it is split at its middle (twice), and last a straight piece of at most 1.5 mm is let be.
//!
//! Copper laid in this run for other nets (soft) may be crossed where the task gives a price for
//! its connection (`Task::prices`): the edge is then relaxed dearer by that price, once per
//! connection along a path, and the way round what is in the way is tried as well. The path found
//! carries the connections it crosses; the control takes them up before it lays the path.

use super::geom::{snap_pt, LATTICE};
use super::hull::Hulls;
use super::sites::{sites_near, via_ray, SitePool};
use super::world::{Hit, Hits, World, ACCEPT, NONE};
use crate::geom::{Aabb, Pt};
use crate::route::LayerRole;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

/// The most a path may bend at a joint, as the cosine of the deflection: 88° (I6).
pub const COS_BEND: f64 = 0.034_899_496_702_500_97;
/// A straight piece off the 45° directions that 45 mode lets be when nothing else fits, mm.
pub const STRAIGHT_LEFT: f64 = 1.5;

/// Which directions tracks take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Angles {
    /// Along the axes and the diagonals, with a short straight piece where nothing else fits.
    Oct45,
    /// Any direction.
    Any,
}

/// What things cost, and the limits of one search.
#[derive(Clone, Debug)]
pub struct Costs {
    pub angles: Angles,
    pub via: f64,
    pub dir_penalty: f64,
    pub turn: f64,
    /// Per layer, held at 1 or more.
    pub layer: Vec<f64>,
    pub roles: Vec<LayerRole>,
    /// Casts (of tracks and vias) one search may spend.
    pub casts: usize,
    pub max_vias: usize,
    /// How deep the turning round what is in the way of a turning point goes.
    pub depth: usize,
    /// Goals cast at per expansion.
    pub goals: usize,
    /// How much the distance still to go weighs against the cost so far: above 1 the search
    /// heads for its goal sooner and gives up some length for it.
    pub weight: f64,
}

/// A place a path may start or end.
#[derive(Clone, Debug)]
pub struct Attach {
    pub p: Pt,
    /// The layers it may be reached on.
    pub layers: u32,
    /// The direction out of copper ending here (a stub's or track's free end): a path leaving
    /// from here keeps within 88° of it, a path arriving keeps within 88° of its reverse. Zero:
    /// free (a pad's or via's middle).
    pub dir: Pt,
    /// A pad's long axis (unit), for waypoints beside it; zero for none.
    pub axis: Pt,
    /// A track of the net to end anywhere along (targets only): its ends. `p` is then unused.
    pub seg: Option<(Pt, Pt)>,
    /// The component of the net it belongs to.
    pub comp: usize,
}

impl Attach {
    /// Where a path from `u` would end on it.
    pub fn point_of(&self, u: Pt) -> Pt {
        self.point(u)
    }

    fn point(&self, u: Pt) -> Pt {
        match self.seg {
            None => self.p,
            Some((a, b)) => {
                let l = a.dist(b);
                // Not at an end: a third end there would be counted as a corner.
                let keep = 0.01;
                if l < 3.0 * keep {
                    return a;
                }
                let t = ((u - a).dot(b - a) / (l * l)).clamp(keep / l, 1.0 - keep / l);
                snap_pt(a + (b - a) * t)
            }
        }
    }

    /// How far `u` is from it.
    fn dist(&self, u: Pt) -> f64 {
        match self.seg {
            None => u.dist(self.p),
            Some(_) => u.dist(self.point(u)),
        }
    }
}

/// What one search is asked.
pub struct Task<'a> {
    pub net: usize,
    /// The copper's half width.
    pub h: f64,
    pub sources: Vec<Attach>,
    pub targets: Vec<Attach>,
    /// For a net carried by a plane: whether a via at a point lands on it. A legal via there ends
    /// the search.
    pub land: Option<&'a dyn Fn(Pt) -> bool>,
    /// Nodes stay inside; None: the board.
    pub window: Option<Aabb>,
    /// The layers the net may lay tracks on.
    pub layers: u32,
    pub vias_ok: bool,
    /// The price of taking up each connection's copper, by connection id: copper this run laid
    /// for another net that the search may cross at that price, the connection then to be taken
    /// up. Infinite, or beyond the list: hard. None: all of it hard.
    pub prices: Option<&'a [f64]>,
    /// Casts this search may spend; 0: the costs' own.
    pub casts: usize,
    /// The cost to the targets round what is fixed, where it was worked out (a trial, PCB-375).
    pub field: Option<&'a super::field::Field>,
    /// How much more than the search's own weight the field's estimate weighs (1: as much).
    pub field_weight: f64,
    /// The charges' terrain, where it is on (a trial, PCB-387): a piece is dearer the higher it runs.
    pub terrain: Option<&'a super::terrain::Terrain>,
    /// The pours a track of another net would cut (`RouteParams::cut_pour`).
    pub pours: Option<&'a crate::route::Pours>,
}

/// A path found: its points with their layers, in order from the source. Two points in a row on one
/// layer are a piece of track; the same point on two layers is a via.
#[derive(Clone, Debug)]
pub struct Found {
    pub pts: Vec<(Pt, usize)>,
    /// A via at the end that lands on the plane.
    pub land: Option<Pt>,
    /// The target reached (an index into the task's targets), if any.
    pub target: Option<usize>,
    pub cost: f64,
    /// Connections whose copper the path crosses (priced into `cost`).
    pub crossed: Vec<u32>,
}

/// Why a search found nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fail {
    /// The cast budget was spent.
    Budget,
    /// Every way was tried within the window and none got through.
    Walled,
    /// No source to start from, or no target to go to.
    Nothing,
}

/// What a search spent, and what stood in its way.
#[derive(Clone, Debug, Default)]
pub struct Spent {
    pub casts: usize,
    pub via_casts: usize,
    pub expansions: usize,
    pub nodes: usize,
    /// Of the first things in the way met at expansions: (fixed, laid for other connections).
    pub met_fixed: usize,
    pub met_laid: usize,
    /// Of those met, per kind: pads, kept tracks and vias, the edge, keep-outs, banned layers.
    pub kinds: [usize; 5],
}

#[derive(Clone, Debug)]
struct Node {
    p: Pt,
    layer: u8,
    g: f64,
    parent: u32,
    /// The points of the edge from the parent strictly between it and this node.
    pre: Vec<Pt>,
    /// Unit direction of arrival; zero where it is forgotten.
    dir: Pt,
    vias: u8,
    /// A via may be tried here.
    site: bool,
    /// A goal: the target reached, or [`LAND`].
    goal: u32,
    /// Whether the via of a site has been cast and found legal (0 not yet, 1 yes, 2 no).
    via: u8,
    /// Connections whose copper the path to here crosses.
    crossed: Vec<u32>,
    /// The connections a via here would cross (when `via` is 1).
    vcross: Vec<u32>,
}

const LAND: u32 = u32::MAX - 1;

#[derive(PartialEq)]
struct Entry {
    f: f64,
    g: f64,
    id: u32,
    tier: u8,
}

impl Eq for Entry {}
impl PartialOrd for Entry {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Entry {
    // The heap is a max-heap: the least f comes out first, ties by the older node.
    fn cmp(&self, o: &Self) -> Ordering {
        o.f.total_cmp(&self.f).then(o.id.cmp(&self.id)).then(o.tier.cmp(&self.tier))
    }
}

/// An edge realised: its points (both ends included), its cost and the direction it ends in, and
/// the connections it crosses with what they cost (not in `cost`).
struct Edge {
    pts: Vec<Pt>,
    cost: f64,
    last: Pt,
    crossed: Vec<u32>,
    price: f64,
}

/// What casting a run of pieces found: whether it may be laid, what of other connections it
/// crosses, at what price, and the first thing in its way.
struct RunCast {
    ok: bool,
    crossed: Vec<u32>,
    price: f64,
    first: Option<Hit>,
}

/// The price of connection `c` in a task: infinite when hard.
fn price_of(t: &Task, c: u32) -> f64 {
    match t.prices {
        Some(p) => p.get(c as usize).copied().unwrap_or(f64::INFINITY),
        None => f64::INFINITY,
    }
}

/// A vector of length 1 along `v`; zero for a zero vector.
pub fn unit_of(v: Pt) -> Pt {
    unit(v)
}

fn unit(v: Pt) -> Pt {
    let l = v.len();
    if l < 1e-12 {
        Pt::default()
    } else {
        v * (1.0 / l)
    }
}

/// Whether a path going `prev` may go on `next` (unit vectors; a zero either way is no constraint).
fn bend_ok(prev: Pt, next: Pt) -> bool {
    prev.len() < 0.5 || next.len() < 0.5 || prev.dot(next) >= COS_BEND
}

/// The direction a path arrived in, to the degree (360: none). Finer than the octant S1 names: a
/// node bettered later keeps the children it already has, whose bends were judged against the old
/// arrival, so the two must not differ by more than the bend rule's margin (88° against the 90.6°
/// the check calls a right angle).
fn heading(d: Pt) -> u16 {
    if d.len() < 0.5 {
        return 360;
    }
    let a = d.y.atan2(d.x).to_degrees();
    (a.round() as i64).rem_euclid(360) as u16
}

/// The key the check gives a track end: its place to 1e-4 mm.
fn end_key(p: Pt, layer: usize) -> (i64, i64, u8) {
    ((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64, layer as u8)
}

/// Whether a→b runs along an axis or a diagonal.
fn octilinear(a: Pt, b: Pt) -> bool {
    let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
    dx < 1e-7 || dy < 1e-7 || (dx - dy).abs() < 1e-7
}

/// The two knees of a→b: along the axis first, then the diagonal, and the other way round.
fn knees(a: Pt, b: Pt) -> [Pt; 2] {
    let d = b - a;
    let (ax, ay) = (d.x.abs(), d.y.abs());
    let (sx, sy) = (d.x.signum(), d.y.signum());
    let axis_first = if ax > ay { Pt::new(a.x + sx * (ax - ay), a.y) } else { Pt::new(a.x, a.y + sy * (ay - ax)) };
    let m = ax.min(ay);
    let diag_first = Pt::new(a.x + sx * m, a.y + sy * m);
    [snap_pt(axis_first), snap_pt(diag_first)]
}

/// The octilinear distance.
fn octile(a: Pt, b: Pt) -> f64 {
    let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
    dx.max(dy) + (std::f64::consts::SQRT_2 - 1.0) * dx.min(dy)
}

/// The cost factor of a piece in direction `d` (unit) on `layer`: the layer's cost (held ≥ 1)
/// × (1 + dir_penalty × sin² of the angle to the layer's direction).
fn factor_of(c: &Costs, layer: usize, d: Pt) -> f64 {
    let lc = c.layer.get(layer).copied().unwrap_or(1.0).max(1.0);
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let off = |ax: Pt| {
        let k = d.dot(ax);
        1.0 - k * k
    };
    let share = match c.roles.get(layer) {
        Some(LayerRole::Horizontal) => off(Pt::new(1.0, 0.0)),
        Some(LayerRole::Vertical) => off(Pt::new(0.0, 1.0)),
        Some(LayerRole::Diag45) => off(Pt::new(s, -s)),
        Some(LayerRole::Diag135) => off(Pt::new(s, s)),
        Some(LayerRole::Diagonal) => off(Pt::new(s, -s)).min(off(Pt::new(s, s))),
        _ => 0.0,
    };
    lc * (1.0 + c.dir_penalty * share)
}

/// What a path costs as the search prices it, without any price of crossing: its pieces by
/// length and layer, its bends, its vias.
pub fn path_cost(c: &Costs, pts: &[(Pt, usize)]) -> f64 {
    let mut cost = 0.0;
    let mut prev = Pt::default();
    for w in pts.windows(2) {
        let ((a, la), (b, lb)) = (w[0], w[1]);
        if la != lb {
            cost += c.via;
            prev = Pt::default();
            continue;
        }
        let v = b - a;
        let l = v.len();
        if l < 1e-12 {
            continue;
        }
        let d = v * (1.0 / l);
        cost += l * factor_of(c, la, d);
        if prev.len() > 0.5 {
            cost += c.turn * prev.dot(d).clamp(-1.0, 1.0).acos().to_degrees() / 45.0;
        }
        prev = d;
    }
    cost
}

/// What `more` (the charges' terrain, the pours) adds to a path's cost, as the search prices it.
pub fn added_cost(c: &Costs, more: &dyn Fn(Pt, Pt, usize, f64) -> f64, pts: &[(Pt, usize)]) -> f64 {
    let mut cost = 0.0;
    for w in pts.windows(2) {
        let ((a, la), (b, lb)) = (w[0], w[1]);
        let l = a.dist(b);
        if la != lb || l < 1e-12 {
            continue;
        }
        cost += more(a, b, la, l * factor_of(c, la, (b - a) * (1.0 / l)));
    }
    cost
}

/// One search: the world as it stands, its hulls and the pass's via sites.
pub struct Search<'w, 'h> {
    pub w: &'w World,
    pub hulls: &'h mut Hulls,
    pub pool: &'h mut SitePool,
    pub costs: &'h Costs,
    pub spent: Spent,
    hits: Hits,
    near: Vec<u32>,
    nodes: Vec<Node>,
    index: HashMap<(i64, i64, u8, u16), u32>,
    goal_of: HashMap<u32, u32>,
    heap: BinaryHeap<Entry>,
    /// Waypoints beside targets on other layers, found at first use.
    waypoints: HashMap<usize, Vec<Pt>>,
    /// The ends of the net's tracks already there, by the check's key, with the direction each
    /// track leaves in; ends on a pad or via of the net are left out (the check counts no corner
    /// there).
    ends: HashMap<(i64, i64, u8), Vec<Pt>>,
    /// The points of the path to the node being expanded, by the check's key: a path does not
    /// come through a point of its own twice (its ends there would meet at a corner).
    chain: Vec<(i64, i64, u8)>,
    budget: usize,
}

impl<'w, 'h> Search<'w, 'h> {
    pub fn new(w: &'w World, hulls: &'h mut Hulls, pool: &'h mut SitePool, costs: &'h Costs) -> Search<'w, 'h> {
        Search {
            w,
            hulls,
            pool,
            costs,
            spent: Spent::default(),
            hits: Hits::new(),
            near: Vec::new(),
            nodes: Vec::new(),
            index: HashMap::new(),
            goal_of: HashMap::new(),
            heap: BinaryHeap::new(),
            waypoints: HashMap::new(),
            ends: HashMap::new(),
            chain: Vec::new(),
            budget: costs.casts,
        }
    }

    /// A track piece cast: free or not, the hits left in `self.hits`.
    fn cast(&mut self, a: Pt, b: Pt, layer: usize, t: &Task) -> bool {
        self.spent.casts += 1;
        self.w.cast(a, b, t.h, layer, t.net, &mut self.hits);
        self.hits.free()
    }

    fn via_cast(&mut self, p: Pt, net: usize) -> bool {
        self.spent.via_casts += 1;
        self.w.via_cast(p, net, &mut self.hits);
        self.hits.free()
    }

    /// The first thing in the way of the last cast: the earliest met, hard or soft.
    fn first_hit(&self) -> Option<Hit> {
        match (self.hits.hard.first(), self.hits.soft.first()) {
            (Some(a), Some(b)) => Some(if b.t < a.t { *b } else { *a }),
            (a, b) => a.or(b).copied(),
        }
    }

    fn total_casts(&self) -> usize {
        self.spent.casts + self.spent.via_casts
    }

    /// The cost factor of a piece in direction `d` (unit) on `layer`.
    fn factor(&self, layer: usize, d: Pt) -> f64 {
        factor_of(self.costs, layer, d)
    }

    /// The cost of a run of points on a layer arriving at its first point going `d_in`.
    fn run_cost(&self, pts: &[Pt], layer: usize, d_in: Pt, t: &Task) -> f64 {
        let mut cost = 0.0;
        let mut prev = d_in;
        for w in pts.windows(2) {
            let v = w[1] - w[0];
            let l = v.len();
            if l < 1e-12 {
                continue;
            }
            let d = v * (1.0 / l);
            let base = l * self.factor(layer, d);
            cost += base;
            if let Some(ter) = t.terrain {
                cost += ter.more(t.net, w[0], w[1], layer, base);
            }
            if let Some(pours) = t.pours {
                cost += pours.more(t.net, w[0], w[1], layer, base);
            }
            if prev.len() > 0.5 {
                cost += self.costs.turn * prev.dot(d).clamp(-1.0, 1.0).acos().to_degrees() / 45.0;
            }
            prev = d;
        }
        cost
    }

    /// Whether a run of points keeps the bend rule, arriving going `d_in` and, at its end, going on
    /// into `d_end` (zero: free).
    fn bends_ok(pts: &[Pt], d_in: Pt, d_end: Pt) -> bool {
        let mut prev = d_in;
        for w in pts.windows(2) {
            let d = unit(w[1] - w[0]);
            if d.len() < 0.5 {
                continue;
            }
            if !bend_ok(prev, d) {
                return false;
            }
            prev = d;
        }
        bend_ok(prev, d_end)
    }

    /// Whether a run of points meets the net's track ends already there at an angle the check
    /// takes for no corner (more than 90.6° between every two ends at one point). `own_in`: the
    /// direction the path itself arrived at the first point in, zero when it starts there.
    fn joints_ok(&self, pts: &[Pt], layer: usize, own_in: Pt) -> bool {
        for i in 0..pts.len() {
            let k = end_key(pts[i], layer);
            if i > 0 && self.chain.contains(&k) {
                return false;
            }
            let Some(old) = self.ends.get(&k) else { continue };
            let back = if i > 0 { unit(pts[i - 1] - pts[i]) } else { own_in * -1.0 };
            let on = if i + 1 < pts.len() { unit(pts[i + 1] - pts[i]) } else { Pt::default() };
            for n in [back, on] {
                if n.len() > 0.5 && old.iter().any(|e| e.dot(n) > -0.01) {
                    return false;
                }
            }
        }
        true
    }

    /// Cast every piece of a run; false at the first blocked (its hits in `self.hits`).
    fn run_free(&mut self, pts: &[Pt], layer: usize, t: &Task) -> bool {
        for w in pts.windows(2) {
            if w[0].dist(w[1]) < 1e-12 {
                continue;
            }
            if !self.cast(w[0], w[1], layer, t) {
                return false;
            }
        }
        true
    }

    /// The soft hits of the last cast, priced: false when one is hard (or any hard hit), else
    /// the connections not yet in `have` or `into` added to `into` and their price to `price`.
    fn price_hits(&self, t: &Task, have: &[u32], into: &mut Vec<u32>, price: &mut f64) -> bool {
        if !self.hits.hard.is_empty() || t.prices.is_none() {
            return false;
        }
        for h in &self.hits.soft {
            let p = price_of(t, h.conn);
            if !p.is_finite() {
                return false;
            }
            if !have.contains(&h.conn) && !into.contains(&h.conn) {
                into.push(h.conn);
                *price += p;
            }
        }
        true
    }

    /// Cast every piece of a run, crossing soft copper at its price where the task allows it.
    fn run_cast(&mut self, pts: &[Pt], layer: usize, t: &Task, have: &[u32]) -> RunCast {
        let mut r = RunCast { ok: true, crossed: Vec::new(), price: 0.0, first: None };
        for w in pts.windows(2) {
            if w[0].dist(w[1]) < 1e-12 {
                continue;
            }
            if self.cast(w[0], w[1], layer, t) {
                continue;
            }
            if r.first.is_none() {
                r.first = self.first_hit();
            }
            let (mut into, mut price) = (std::mem::take(&mut r.crossed), r.price);
            let ok = self.price_hits(t, have, &mut into, &mut price);
            r.crossed = into;
            r.price = price;
            if !ok {
                r.ok = false;
                return r;
            }
        }
        r
    }

    /// The ways a→b may be laid as one or two pieces: straight, or the two knees in 45 mode.
    fn options(&self, a: Pt, b: Pt) -> Vec<Vec<Pt>> {
        if self.costs.angles == Angles::Any || octilinear(a, b) {
            return vec![vec![a, b]];
        }
        knees(a, b).iter().map(|k| vec![a, *k, b]).collect()
    }

    /// The first legal option for each stretch between the points of `via`, one after another.
    fn greedy(&mut self, via: &[Pt], layer: usize, d_in: Pt, own_in: Pt, d_end: Pt, t: &Task) -> Option<Vec<Pt>> {
        let mut out = vec![via[0]];
        let mut prev = d_in;
        let mut own = own_in;
        for (i, w) in via.windows(2).enumerate() {
            let last = i + 2 == via.len();
            let end = if last { d_end } else { Pt::default() };
            let mut ok = None;
            for opt in self.options(w[0], w[1]) {
                if Search::bends_ok(&opt, prev, end) && self.joints_ok(&opt, layer, own) && self.run_free(&opt, layer, t) {
                    ok = Some(opt);
                    break;
                }
            }
            let opt = ok?;
            for &p in &opt[1..] {
                if out.last().is_none_or(|q: &Pt| q.dist(p) > 1e-12) {
                    out.push(p);
                }
            }
            prev = unit(opt[opt.len() - 1] - opt[opt.len() - 2]);
            own = prev;
        }
        Some(out)
    }

    /// Realise the edge a→b on a layer, arriving at a going `d_in` (`own_in` when the path's own
    /// track arrives there, zero at its start) and going on at b into `d_end`: its points and
    /// cost, clean where any option is, else across soft copper at its price where the task
    /// allows; and, when no option was clean, the first thing in the way.
    #[allow(clippy::too_many_arguments)]
    fn edge(&mut self, a: Pt, b: Pt, layer: usize, d_in: Pt, own_in: Pt, d_end: Pt, have: &[u32], t: &Task) -> (Option<Edge>, Option<Hit>) {
        let mut blocker: Option<Hit> = None;
        let mut soft: Option<Edge> = None;
        let mut opts = self.options(a, b);
        if opts.len() > 1 {
            // The cheaper knee first.
            let c0 = self.run_cost(&opts[0], layer, d_in, t);
            let c1 = self.run_cost(&opts[1], layer, d_in, t);
            if c1 < c0 {
                opts.swap(0, 1);
            }
        }
        for opt in &opts {
            if !Search::bends_ok(opt, d_in, d_end) || !self.joints_ok(opt, layer, own_in) {
                continue;
            }
            let r = self.run_cast(opt, layer, t, have);
            if r.ok && r.crossed.is_empty() && r.first.is_none() {
                let cost = self.run_cost(opt, layer, d_in, t);
                let last = unit(opt[opt.len() - 1] - opt[opt.len() - 2]);
                return (Some(Edge { pts: opt.clone(), cost, last, crossed: Vec::new(), price: 0.0 }), None);
            }
            if blocker.is_none() {
                blocker = r.first;
            }
            if r.ok && soft.as_ref().is_none_or(|e| r.price < e.price) {
                let cost = self.run_cost(opt, layer, d_in, t);
                let last = unit(opt[opt.len() - 1] - opt[opt.len() - 2]);
                soft = Some(Edge { pts: opt.clone(), cost, last, crossed: r.crossed, price: r.price });
            }
        }
        if opts.len() == 1 || soft.is_some() {
            return (soft, blocker);
        }
        // Both knees failed. Where the line itself is blocked, what blocks it is what to go round;
        // where it is free, the knees bulged into something beside it: split at the middle, then
        // at the quarters, and last let a short straight piece be.
        if !self.cast(a, b, layer, t) {
            return (None, self.first_hit().or(blocker));
        }
        for parts in [2usize, 4] {
            let pts: Vec<Pt> = (0..=parts).map(|i| if i == 0 { a } else if i == parts { b } else { snap_pt(a + (b - a) * (i as f64 / parts as f64)) }).collect();
            if let Some(run) = self.greedy(&pts, layer, d_in, own_in, d_end, t) {
                let cost = self.run_cost(&run, layer, d_in, t);
                let last = unit(run[run.len() - 1] - run[run.len() - 2]);
                return (Some(Edge { pts: run, cost, last, crossed: Vec::new(), price: 0.0 }), None);
            }
        }
        if a.dist(b) <= STRAIGHT_LEFT {
            let opt = vec![a, b];
            // Cast free above.
            if Search::bends_ok(&opt, d_in, d_end) && self.joints_ok(&opt, layer, own_in) {
                let cost = self.run_cost(&opt, layer, d_in, t);
                return (Some(Edge { pts: opt, cost, last: unit(b - a), crossed: Vec::new(), price: 0.0 }), None);
            }
        }
        (None, blocker)
    }

    /// The estimate from a point on a layer.
    fn h(&self, p: Pt, layer: usize, t: &Task) -> f64 {
        let mut best = f64::INFINITY;
        let mut on_layer = false;
        for a in &t.targets {
            let q = a.point(p);
            let d = if self.costs.angles == Angles::Oct45 { octile(p, q) } else { p.dist(q) };
            if a.layers & (1 << layer) != 0 {
                on_layer = true;
            }
            best = best.min(d);
        }
        if !best.is_finite() {
            // Only a landing on the plane is sought: one via away.
            return self.costs.via;
        }
        if !on_layer {
            best += self.costs.via;
        }
        if t.land.is_some() {
            // The plane is a via away from anywhere it lies under.
            best = best.min(self.costs.via);
        }
        if let Some(v) = t.field.and_then(|f| f.at(p, layer)) {
            best = best.max(v * t.field_weight);
        }
        best
    }

    fn push(&mut self, id: u32, tier: u8, t: &Task) {
        let n = &self.nodes[id as usize];
        let f = if n.goal != NONE { n.g } else { n.g + self.costs.weight * self.h(n.p, n.layer as usize, t) + if tier > 0 { self.costs.via } else { 0.0 } };
        self.heap.push(Entry { f, g: n.g, id, tier });
    }

    /// A node reached from `parent` by `edge`: made, or bettered, and queued.
    #[allow(clippy::too_many_arguments)]
    fn relax(&mut self, parent: u32, p: Pt, layer: usize, g: f64, pre: Vec<Pt>, dir: Pt, vias: u8, site: bool, crossed: Vec<u32>, t: &Task) {
        let key = ((p.x / LATTICE).round() as i64, (p.y / LATTICE).round() as i64, layer as u8, heading(dir));
        if let Some(&id) = self.index.get(&key) {
            let n = &mut self.nodes[id as usize];
            if n.g <= g + 1e-12 {
                if site && !n.site {
                    n.site = true;
                    self.push(id, 1, t);
                }
                return;
            }
            n.g = g;
            n.parent = parent;
            n.pre = pre;
            n.dir = dir;
            n.vias = vias;
            n.site |= site;
            n.crossed = crossed;
            self.push(id, 0, t);
            return;
        }
        let id = self.nodes.len() as u32;
        self.nodes.push(Node { p, layer: layer as u8, g, parent, pre, dir, vias, site, goal: NONE, via: 0, crossed, vcross: Vec::new() });
        self.index.insert(key, id);
        self.spent.nodes += 1;
        self.push(id, 0, t);
    }

    #[allow(clippy::too_many_arguments)]
    fn reach_goal(&mut self, parent: u32, p: Pt, layer: usize, g: f64, pre: Vec<Pt>, goal: u32, crossed: Vec<u32>) {
        if let Some(&id) = self.goal_of.get(&goal) {
            if self.nodes[id as usize].g <= g {
                return;
            }
            let n = &mut self.nodes[id as usize];
            n.g = g;
            n.parent = parent;
            n.pre = pre;
            n.p = p;
            n.layer = layer as u8;
            n.crossed = crossed;
            self.heap.push(Entry { f: g, g, id, tier: 0 });
            return;
        }
        let id = self.nodes.len() as u32;
        self.nodes.push(Node { p, layer: layer as u8, g, parent, pre, dir: Pt::default(), vias: 0, site: false, goal, via: 0, crossed, vcross: Vec::new() });
        self.goal_of.insert(goal, id);
        self.heap.push(Entry { f: g, g, id, tier: 0 });
    }

    fn inside(&self, p: Pt, t: &Task) -> bool {
        t.window.is_none_or(|w| w.contains(p)) && self.w.inside(p)
    }

    /// Note the points of the path to node `u` (for [`Search::joints_ok`]).
    fn walk_chain(&mut self, u: u32) {
        self.chain.clear();
        let mut k = u;
        while k != NONE {
            let m = &self.nodes[k as usize];
            let l = m.layer as usize;
            self.chain.push(end_key(m.p, l));
            for &q in &m.pre {
                self.chain.push(end_key(q, l));
            }
            k = m.parent;
        }
    }

    /// Try the edge from node `u` to point `v` on its layer; on success a node at `v`. Where it is
    /// blocked, or crosses soft copper, turn round what is in the way, `depth` levels deep, each
    /// thing once.
    fn try_edge(&mut self, u: u32, v: Pt, site: bool, depth: usize, used: &mut Vec<u32>, t: &Task) {
        let n = &self.nodes[u as usize];
        let (p, layer, dir, g, vias) = (n.p, n.layer as usize, n.dir, n.g, n.vias);
        let own_in = if n.parent == NONE { Pt::default() } else { dir };
        if v.dist(p) < 1e-9 || !self.inside(v, t) || self.total_casts() >= self.budget {
            return;
        }
        let have = std::mem::take(&mut self.nodes[u as usize].crossed);
        let (e, blocker) = self.edge(p, v, layer, dir, own_in, Pt::default(), &have, t);
        if let Some(e) = e {
            let pre = e.pts[1..e.pts.len() - 1].to_vec();
            let mut crossed = have.clone();
            crossed.extend(&e.crossed);
            self.relax(u, v, layer, g + e.cost + e.price, pre, e.last, vias, site, crossed, t);
        }
        self.nodes[u as usize].crossed = have;
        if let Some(hit) = blocker {
            if depth < self.costs.depth && !used.contains(&hit.item) {
                used.push(hit.item);
                self.note(hit);
                for w in self.hulls.turns(self.w, hit.item, layer, t.net, t.h, p, v) {
                    self.try_edge(u, w, false, depth + 1, used, t);
                }
            }
        }
    }

    fn note(&mut self, hit: Hit) {
        if hit.item == NONE {
            self.spent.kinds[4] += 1;
            self.spent.met_fixed += 1;
            return;
        }
        let x = self.w.item(hit.item);
        if x.fixed {
            self.spent.met_fixed += 1;
        } else {
            self.spent.met_laid += 1;
        }
        use super::world::Kind;
        let k = match x.kind {
            Kind::Pad { .. } => 0,
            Kind::Track { .. } | Kind::Via { .. } => 1,
            Kind::Edge { .. } => 2,
            Kind::Keepout { .. } => 3,
        };
        if x.fixed {
            self.spent.kinds[k] += 1;
        }
    }

    /// Tier 0: the goals, and the way round the first thing in the way of the nearest.
    fn expand_goals(&mut self, u: u32, t: &Task) {
        let n = &self.nodes[u as usize];
        let (p, layer, dir, g) = (n.p, n.layer as usize, n.dir, n.g);
        let own_in = if n.parent == NONE { Pt::default() } else { dir };
        let bit = 1u32 << layer;
        let mut order: Vec<(f64, usize)> = t.targets.iter().enumerate().filter(|(_, a)| a.layers & bit != 0).map(|(i, a)| (a.dist(p), i)).collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut blocker: Option<(Hit, Pt)> = None;
        for &(_, i) in order.iter().take(self.costs.goals) {
            let a = &t.targets[i];
            let q = a.point(p);
            let d_end = a.dir * -1.0;
            let have = self.nodes[u as usize].crossed.clone();
            if q.dist(p) < 1e-9 {
                self.reach_goal(u, q, layer, g, Vec::new(), i as u32, have);
                continue;
            }
            let (e, hit) = self.edge(p, q, layer, dir, own_in, d_end, &have, t);
            if let Some(e) = e {
                let pre = e.pts[1..e.pts.len() - 1].to_vec();
                let mut crossed = have;
                crossed.extend(&e.crossed);
                self.reach_goal(u, q, layer, g + e.cost + e.price, pre, i as u32, crossed);
            }
            if let Some(hit) = hit {
                if blocker.is_none() {
                    blocker = Some((hit, q));
                }
            }
        }
        if order.is_empty() {
            // No target on this layer: towards the nearest anywhere, round what is in the way.
            if let Some(q) = t.targets.iter().map(|a| a.point(p)).min_by(|a, b| a.dist(p).total_cmp(&b.dist(p))) {
                if q.dist(p) > 1e-9 && !self.cast(p, q, layer, t) {
                    blocker = self.first_hit().map(|h| (h, q));
                }
            }
        }
        if let Some((hit, q)) = blocker {
            self.note(hit);
            let mut used = vec![hit.item];
            for w in self.hulls.turns(self.w, hit.item, layer, t.net, t.h, p, q) {
                self.try_edge(u, w, false, 1, &mut used, t);
            }
        }
    }

    /// Whether a via may stand at node `u`: legal in the world, inside the board, clear of the
    /// path's own earlier holes, and not one too many.
    fn via_ok(&mut self, u: u32, t: &Task) -> bool {
        let n = &self.nodes[u as usize];
        if n.via != 0 {
            return n.via == 1;
        }
        let p = n.p;
        let mut ok = t.vias_ok && (n.vias as usize) < self.costs.max_vias && self.w.inside(p);
        let mut vcross = Vec::new();
        if ok && !self.via_cast(p, t.net) {
            let mut price = 0.0;
            ok = self.price_hits(t, &[], &mut vcross, &mut price);
        }
        if ok {
            let (_, drill) = self.w.rules.via(t.net);
            let need = drill + self.w.rules.hole_to_hole - ACCEPT;
            let mut k = u;
            while k != NONE {
                let m = &self.nodes[k as usize];
                if m.parent != NONE && self.nodes[m.parent as usize].layer != m.layer && m.p.dist(p) < need {
                    ok = false;
                    break;
                }
                k = m.parent;
            }
        }
        self.nodes[u as usize].via = if ok { 1 } else { 2 };
        self.nodes[u as usize].vcross = vcross;
        ok
    }

    /// What a via at node `u` (found legal) adds of other connections' copper to its path, and
    /// at what price.
    fn via_cross(&self, u: u32, t: &Task) -> (Vec<u32>, f64) {
        let n = &self.nodes[u as usize];
        let mut crossed = n.crossed.clone();
        let mut price = 0.0;
        for &c in &n.vcross {
            if !crossed.contains(&c) {
                crossed.push(c);
                price += price_of(t, c);
            }
        }
        (crossed, price)
    }

    /// Waypoints beside target `i` for a node at `p`: via sites from which the target is a short
    /// piece away on its own layer (S4).
    fn waypoints(&mut self, i: usize, p: Pt, t: &Task) -> Vec<Pt> {
        let a = &t.targets[i];
        if let Some((_, _)) = a.seg {
            // A track of the net on another layer: a via on it, at the foot.
            let q = a.point(p);
            return if self.via_cast(q, t.net) && self.w.inside(q) { vec![q] } else { Vec::new() };
        }
        if let Some(v) = self.waypoints.get(&i) {
            return v.clone();
        }
        let mut dirs: Vec<Pt> = Vec::new();
        if a.dir.len() > 0.5 {
            dirs.push(a.dir);
        }
        if a.axis.len() > 0.5 {
            dirs.extend([a.axis, a.axis * -1.0, Pt::new(-a.axis.y, a.axis.x), Pt::new(a.axis.y, -a.axis.x)]);
        } else if a.dir.len() < 0.5 {
            dirs.extend([Pt::new(1.0, 0.0), Pt::new(-1.0, 0.0), Pt::new(0.0, 1.0), Pt::new(0.0, -1.0)]);
        }
        let mut out = Vec::new();
        // A chip's heat pad is met by a via in it.
        if self.w.in_heat_pad(a.p, t.net) && self.via_cast(a.p, t.net) {
            out.push(a.p);
        }
        for d in dirs {
            let ray = via_ray(self.w, a.p, a.p + d, 2.5, t.net, &mut self.near);
            for s in ray.sites() {
                if s.dist(a.p) > 1e-6 && self.via_cast(s, t.net) {
                    out.push(s);
                    self.pool.add(s);
                    break;
                }
            }
        }
        self.waypoints.insert(i, out.clone());
        out
    }

    /// Tier 1: a via here when this is a site; the via sites ahead and the waypoints of targets on
    /// other layers.
    fn expand_sites(&mut self, u: u32, t: &Task) {
        let n = &self.nodes[u as usize];
        let (p, layer, g, vias, site, is_source) = (n.p, n.layer as usize, n.g, n.vias, n.site, n.parent == NONE);
        if site && self.via_ok(u, t) {
            let (crossed, price) = self.via_cross(u, t);
            if let Some(land) = t.land {
                if land(p) {
                    let id = self.nodes.len() as u32;
                    let g2 = g + self.costs.via + price;
                    self.nodes.push(Node { p, layer: layer as u8, g: g2, parent: u, pre: Vec::new(), dir: Pt::default(), vias: vias + 1, site: false, goal: LAND, via: 0, crossed, vcross: Vec::new() });
                    self.heap.push(Entry { f: g2, g: g2, id, tier: 0 });
                    return;
                }
            }
            for l in 0..self.w.layers() {
                if l != layer && t.layers & (1 << l) != 0 {
                    self.relax(u, p, l, g + self.costs.via + price, Vec::new(), Pt::default(), vias + 1, false, crossed.clone(), t);
                }
            }
        }
        if !t.vias_ok || vias as usize >= self.costs.max_vias {
            return;
        }
        let mut cands: Vec<Pt> = Vec::new();
        if is_source && self.w.in_heat_pad(p, t.net) {
            cands.push(p);
        }
        let toward = t.targets.iter().map(|a| a.point(p)).min_by(|a, b| a.dist(p).total_cmp(&b.dist(p)).then(a.x.total_cmp(&b.x)).then(a.y.total_cmp(&b.y)));
        let mut rays: Vec<Pt> = Vec::new();
        if let Some(q) = toward {
            if q.dist(p) > 1e-6 {
                rays.push(q);
            }
        }
        if is_source || (t.land.is_some() && toward.is_none()) {
            let d = self.nodes[u as usize].dir;
            if d.len() > 0.5 {
                rays.push(p + d);
            }
            for k in 0..8 {
                let a = k as f64 * std::f64::consts::FRAC_PI_4;
                rays.push(p + Pt::new(a.cos(), a.sin()));
            }
        }
        for q in rays {
            let len = q.dist(p).clamp(2.0, 8.0);
            let ray = via_ray(self.w, p, q, len, t.net, &mut self.near);
            for s in ray.sites() {
                if s.dist(p) < 1e-6 && site {
                    continue;
                }
                cands.push(s);
            }
        }
        if let Some(q) = toward {
            cands.extend(self.pool.ahead(p, q, 3, 3.0));
        }
        if cands.is_empty() || t.land.is_some() {
            let mut casts = 0;
            let found = sites_near(self.w, p, t.net, 12, 3, &mut self.hits, &mut casts);
            self.spent.via_casts += casts;
            cands.extend(found);
        }
        // Waypoints of the nearest targets on other layers.
        let bit = 1u32 << layer;
        let mut others: Vec<(f64, usize)> = t.targets.iter().enumerate().filter(|(_, a)| a.layers & bit == 0).map(|(i, a)| (a.dist(p), i)).collect();
        others.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for &(_, i) in others.iter().take(3) {
            cands.extend(self.waypoints(i, p, t));
        }
        let mut seen: Vec<Pt> = Vec::new();
        for s in cands {
            if seen.iter().any(|q| q.dist(s) < 1e-4) {
                continue;
            }
            seen.push(s);
            let s = match self.pool.find(s) {
                Some(q) if q.dist(s) > 0.0 => q,
                _ => s,
            };
            self.pool.add(s);
            if s.dist(p) < 1e-9 {
                if !site {
                    self.nodes[u as usize].site = true;
                    self.push(u, 1, t);
                }
                continue;
            }
            let mut used = Vec::new();
            self.try_edge(u, s, true, self.costs.depth, &mut used, t);
        }
    }

    /// The net's track ends as they stand (for [`Search::joints_ok`]).
    fn gather_ends(&mut self, net: usize) {
        use super::world::{Core, Kind};
        let items = self.w.items();
        let covers: Vec<&super::world::Item> = items.iter().filter(|x| x.alive && x.net == net && matches!(x.kind, Kind::Pad { .. } | Kind::Via { .. })).collect();
        for x in items.iter().filter(|x| x.alive && x.net == net) {
            let (Core::Seg(a, b), Kind::Track { .. }) = (&x.core, &x.kind) else { continue };
            if a.dist(*b) < 1e-6 {
                continue;
            }
            let layer = x.layers.trailing_zeros() as usize;
            for (e, o) in [(*a, *b), (*b, *a)] {
                let covered = covers.iter().any(|c| {
                    c.layers & x.layers != 0
                        && match c.kind {
                            Kind::Via { .. } => c.centre().dist(e) < 1e-4,
                            _ => c.core.dist_pt(e) - c.r <= 0.0,
                        }
                });
                if !covered {
                    self.ends.entry(end_key(e, layer)).or_default().push(unit(o - e));
                }
            }
        }
    }

    /// Run the search: the cheapest path from a source to a target (or onto the plane), or why not.
    pub fn run(&mut self, t: &Task) -> Result<Found, Fail> {
        self.nodes.clear();
        self.index.clear();
        self.goal_of.clear();
        self.heap.clear();
        self.waypoints.clear();
        self.ends.clear();
        self.gather_ends(t.net);
        self.budget = self.total_casts() + if t.casts > 0 { t.casts } else { self.costs.casts };
        if t.sources.is_empty() || (t.targets.is_empty() && t.land.is_none()) {
            return Err(Fail::Nothing);
        }
        for s in &t.sources {
            for l in (0..self.w.layers()).filter(|l| s.layers & t.layers & (1 << l) != 0) {
                self.relax(NONE, s.p, l, 0.0, Vec::new(), s.dir, 0, false, Vec::new(), t);
            }
        }
        while let Some(e) = self.heap.pop() {
            if self.total_casts() >= self.budget {
                return Err(Fail::Budget);
            }
            let n = &self.nodes[e.id as usize];
            if e.g > n.g + 1e-12 {
                continue;
            }
            if n.goal != NONE {
                return Ok(self.path(e.id, t));
            }
            self.spent.expansions += 1;
            self.walk_chain(e.id);
            if e.tier == 0 {
                self.expand_goals(e.id, t);
                self.push(e.id, 1, t);
            } else {
                self.expand_sites(e.id, t);
            }
        }
        Err(Fail::Walled)
    }

    /// The path that ends at goal node `g`.
    fn path(&self, g: u32, t: &Task) -> Found {
        let goal = &self.nodes[g as usize];
        let mut chain = Vec::new();
        let mut k = g;
        while k != NONE {
            chain.push(k);
            k = self.nodes[k as usize].parent;
        }
        chain.reverse();
        let mut pts: Vec<(Pt, usize)> = Vec::new();
        let mut land = None;
        for &k in &chain {
            let n = &self.nodes[k as usize];
            let l = n.layer as usize;
            if n.goal == LAND {
                land = Some(n.p);
                continue;
            }
            for &q in &n.pre {
                pts.push((q, l));
            }
            if pts.last().is_none_or(|x| x.0.dist(n.p) > 1e-12 || x.1 != l) {
                pts.push((n.p, l));
            }
        }
        let _ = t;
        Found { pts, land, target: (goal.goal != LAND).then_some(goal.goal as usize), cost: goal.g, crossed: goal.crossed.clone() }
    }
}
