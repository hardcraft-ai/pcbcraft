// SPDX-License-Identifier: Apache-2.0
//! Grid router with negotiated congestion.
//!
//! Stage one routes every net along its cheapest path and lets nets overlap. Overlaps get more
//! expensive round by round, both for the moment (present cost) and for good (history cost), until
//! the nets have negotiated who goes where. Each layer has a preferred direction, which keeps the
//! first result orderly. Stage two takes the legal result and re-routes net after net with the
//! direction rule relaxed, keeping a new path only when it is shorter or needs fewer vias.
//!
//! Spacing is exact at the grid points: a cell is closed to a net when a track centred there would
//! come too close to foreign copper. Distances carry a small margin for what can happen between
//! two grid points, so the finished tracks pass an exact design rule check. A pad too small or
//! too hemmed in for a grid point of its own is entered through a short stub from its middle to a
//! grid point beside it; the stub is checked against the exact shapes, without the margin.
//!
//! This router is VINKA; a second one, FLUVA, off any grid, has its place in `free`. Which of the two lays the tracks is a
//! parameter ([`RouterKind`]): [`route`] hands the board to the one asked for, and what the free
//! router did comes back in the shape of this module's [`Router`] ([`Router::carrier`]), which is
//! what the rest of the program reads a routing from.

use crate::board::*;
use crate::geom::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use crate::clock::Instant;

const FREE: u16 = 0;
const ALL: u16 = u16::MAX;
const SRC: u8 = 255;
/// The most a wish to keep apart weighs on one cell: two nets right beside it.
const WISH_MOST: u16 = 4;
const MOVES: [(i32, i32); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LayerRole {
    Horizontal,
    Vertical,
    /// Rising diagonal: up to the right.
    Diag45,
    /// Falling diagonal: down to the right.
    Diag135,
    /// Both diagonals.
    Diagonal,
    Any,
    /// Plane layer: no tracks, vias pass through.
    Plane,
}

impl LayerRole {
    pub fn parse(s: &str) -> Option<LayerRole> {
        Some(match s {
            "h" | "horizontal" => LayerRole::Horizontal,
            "v" | "vertical" => LayerRole::Vertical,
            "45" => LayerRole::Diag45,
            "135" => LayerRole::Diag135,
            "x" | "d" | "diagonal" => LayerRole::Diagonal,
            "any" | "a" => LayerRole::Any,
            "plane" | "p" => LayerRole::Plane,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            LayerRole::Horizontal => "h",
            LayerRole::Vertical => "v",
            LayerRole::Diag45 => "45",
            LayerRole::Diag135 => "135",
            LayerRole::Diagonal => "x",
            LayerRole::Any => "any",
            LayerRole::Plane => "plane",
        }
    }
}

/// Which router lays the tracks. Each goes by a name beside the others (as AI models have names):
/// every run keeps the name of the one that laid its copper, with the build, so that its results
/// can be told from another router's and compared version by version.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RouterKind {
    /// VINKA, the router of this module: a search on a fine grid, the nets negotiating for its
    /// points. The default.
    #[default]
    Grid,
    /// FLUVA, the router of `free`: tracks laid by exact geometry, off any grid.
    Free,
}

impl RouterKind {
    /// The router by its name; "grid" and "free", the names before the routers had names of
    /// their own, still read (jobs, habits and restore points written with them).
    pub fn parse(s: &str) -> Option<RouterKind> {
        Some(match s {
            "vinka" | "grid" => RouterKind::Grid,
            "fluva" | "free" => RouterKind::Free,
            _ => return None,
        })
    }

    /// The name a run keeps and the command line takes.
    pub const fn name(self) -> &'static str {
        match self {
            RouterKind::Grid => "vinka",
            RouterKind::Free => "fluva",
        }
    }

    /// The router named with `--router`, or the complaint that names the choices: one wording
    /// for the command line and for a habit.
    pub fn named(s: &str) -> Result<RouterKind, String> {
        RouterKind::parse(s).ok_or_else(|| format!("--router: vinka or fluva (grid and free are their old names), not '{s}'"))
    }
}

/// Directions the inner signal layers take in turn; after the last the list starts again.
pub const INNER_PALETTE: [LayerRole; 5] = [LayerRole::Diag45, LayerRole::Diag135, LayerRole::Any, LayerRole::Horizontal, LayerRole::Vertical];

/// Front horizontal, back vertical. The inner signal layers take their directions from
/// [`INNER_PALETTE`] in order: 45 degrees, 135 degrees, free, horizontal, vertical, and round
/// again. Inner layers whose zones cover the board are planes.
pub fn default_roles(board: &Board) -> Vec<LayerRole> {
    let n = board.layers.len();
    let planes = board.plane_layer_mask();
    let mut inner = 0;
    (0..n)
        .map(|l| {
            if l == 0 {
                LayerRole::Horizontal
            } else if l == n - 1 {
                LayerRole::Vertical
            } else if planes & (1 << l) != 0 {
                LayerRole::Plane
            } else {
                inner += 1;
                INNER_PALETTE[(inner - 1) % INNER_PALETTE.len()]
            }
        })
        .collect()
}

/// Directions given for fewer layers than the `n` a board has now: the layers added are free in
/// direction, which left fewer links open than 45 and 135 degrees and took less time, and come before the last inner layer where that is a plane, which moves in with the board's back
/// (`maker::set_copper_layers`).
pub fn widened_roles(roles: &[LayerRole], n: usize) -> Vec<LayerRole> {
    let mut out = roles.to_vec();
    let back = if out.len() > 2 && out[out.len() - 2] == LayerRole::Plane { 2 } else { 1 };
    let at = out.len().saturating_sub(back);
    for _ in out.len()..n {
        out.insert(at, LayerRole::Any);
    }
    out
}

#[derive(Clone, Debug)]
pub struct RouteParams {
    /// Which router lays the tracks: the grid router of this module, or the one in `free`. What
    /// holds for any routing (the nets left alone, the planes, the copper that is kept) the two
    /// read alike; the figures of the grid search below are the grid router's own.
    pub router: RouterKind,
    /// Grid pitch in mm.
    pub grid: f64,
    /// Negotiation rounds at most.
    pub max_iter: usize,
    /// What a via costs, as mm of track.
    pub via_cost: f64,
    /// What a 45 degree bend costs, as mm of track.
    pub turn_cost: f64,
    /// Extra cost of running against a layer's direction: 1.0 doubles the cost of a cross move.
    pub dir_penalty: f64,
    pub pres_start: f64,
    pub pres_mul: f64,
    pub hist_inc: f64,
    /// Rounds without progress before the remaining overlaps are settled by force.
    pub patience: usize,
    /// Role per copper layer; empty picks [`default_roles`].
    pub roles: Vec<LayerRole>,
    /// Nets carried by a plane: their surface pads only get a via.
    pub plane_nets: Vec<usize>,
    /// Also treat every net with a zone on a plane layer as a plane net.
    pub auto_planes: bool,
    /// Nets of planes that came loose in pieces: joined by tracks like any other net, the copper
    /// there is counted as one where the pour of it, reckoned (`torn::Pour`), joins it.
    pub in_pieces: Vec<usize>,
    /// Nets left alone.
    pub skip_nets: Vec<usize>,
    /// Keep the tracks and vias the board has: they stay where they are, as fixed copper, and only
    /// the nets in `only_nets` are routed. For a plane net among them, a pad that still has copper
    /// of its net on it is taken as connected. This is how a moved part gets its tracks back
    /// without the rest of the board being touched.
    pub keep: bool,
    pub only_nets: Vec<usize>,
    /// Parts whose pads lie closer together than this (mm, centre to centre) get an escape via
    /// for every pin before routing. 0 turns it off.
    pub fanout_pitch: f64,
    /// How much dearer a step is inside the distance two classes wish to keep, per net of the
    /// other class near by: 1.0 doubles it. 0 ignores the wishes. It counts in stage two only:
    /// first every net gets through, then those that can move apart.
    pub shy: f64,
    /// How much dearer a step is across the pour of another net on a signal layer: 1.0 doubles
    /// it, 0 leaves pours out of account. A track there cuts the pour, which has no plane to
    /// join its halves.
    pub cut_pour: f64,
    /// Stage two: passes, and the costs it uses.
    pub optimize_passes: usize,
    pub opt_dir_penalty: f64,
    pub opt_via_cost: f64,
    /// After stage two: slide every stretch of track that has something on both sides to the
    /// middle between them.
    pub centre: bool,
    /// After routing: tracks come into surface pads from their middle along their length, where
    /// there is room (see `entries`).
    pub axial: bool,
    /// A track from a pad's middle to its first grid point at a slant is bent once inside the
    /// pad into pieces along the axes and at 45 degrees. Off for lines laid at a width of their
    /// own (radio lines, pairs), which keep the run they were given.
    pub knee: bool,
    /// What a step on each copper layer costs against one on a layer at 1 (a missing entry is 1):
    /// 2 on the front lays the copper on the back where it can.
    pub layer_cost: Vec<f64>,
    /// Vias may be blind or buried: a via joins only the layers between the two it connects, and
    /// the escape of a ball goes only as deep as it must. The fab builds such a board in
    /// several pressings, at a price.
    pub blind: bool,
    /// Which blind and buried holes the fab makes (`hdi`): the router uses those alone or
    /// stacked. None with `blind`: the fab's 1+N+1 on its build-up for the layer count.
    pub vias: Option<crate::hdi::Structure>,
    /// The structure asked for by name (`1+N+1`, `2+N+2 cores` …), when `vias` is not given: made
    /// on the fab's build-up for the layer count. Empty: `1+N+1`.
    pub vias_spec: String,
    /// Pads (`REF.PAD`) of fine-pitch parts that get a via in the pad, filled and capped, as the
    /// balls boxed in by their neighbours do: those that `route --learn` found walled in.
    pub in_pad: Vec<String>,
    /// How long the rescue of the nets left open may take, seconds; 0: as long as the routing
    /// before it took, ten minutes at the least; below 0: no limit.
    pub rescue_seconds: f64,
    /// How long the grid router's stages may take together, minutes; 0: two hours, below 0: no
    /// limit. Each stage then ends early, and what is laid is free of overlap all the same.
    pub max_minutes: f64,
    /// Threads the rescue tries nets in, side by side; 0: the cores and memory decide, 1: one
    /// after another (what each branch of an explore does, the branches being side by side).
    pub rescue_jobs: usize,
    /// The free ends of the straight pieces `route` laid out of the pads before routing, by their
    /// place to 1e-4 mm and net: the free router takes up those that no path meets (the grid
    /// router leaves that to the command). Not kept in a job or restore point.
    pub stub_ends: Vec<(i64, i64, usize)>,
    /// A trial, the free router's: tracks run at any angle, not in 45 degree steps (the
    /// environment's PCBCRAFT_FREE_ANGLES=any says the same).
    pub any_angle: bool,
    /// A trial, the free router's: the placement asked again of the GPU while the board is routed,
    /// `stages[,cands[,gens]]` as PCBCRAFT_FREE_REPLACE has it (`free::replace`). Empty: what the
    /// environment says.
    pub replace: String,
    /// How such an asking places: the nets' charge and the parts' angle as a placement on the GPU
    /// takes them (`strength[,power[,reach mm[,edge]]]`, `degrees per mm[,rounding mm]`). Empty:
    /// what the environment says.
    pub replace_charge: String,
    pub replace_angle: String,
}

impl Default for RouteParams {
    fn default() -> RouteParams {
        RouteParams {
            router: RouterKind::Grid,
            grid: 0.1,
            max_iter: 120,
            via_cost: 2.0,
            turn_cost: 0.05,
            dir_penalty: 1.0,
            pres_start: 0.5,
            pres_mul: 1.3,
            hist_inc: 0.4,
            patience: 15,
            roles: Vec::new(),
            plane_nets: Vec::new(),
            auto_planes: true,
            in_pieces: Vec::new(),
            skip_nets: Vec::new(),
            keep: false,
            only_nets: Vec::new(),
            fanout_pitch: 0.8,
            shy: 1.0,
            cut_pour: 1.0,
            optimize_passes: 3,
            opt_dir_penalty: 0.1,
            opt_via_cost: 6.0,
            centre: true,
            axial: true,
            knee: true,
            layer_cost: Vec::new(),
            blind: false,
            vias: None,
            vias_spec: String::new(),
            in_pad: Vec::new(),
            rescue_seconds: 0.0,
            max_minutes: 0.0,
            rescue_jobs: 0,
            stub_ends: Vec::new(),
            any_angle: false,
            replace: String::new(),
            replace_charge: String::new(),
            replace_angle: String::new(),
        }
    }
}

/// How the warning of a run cut short begins.
const LATE: &str = "the routing's time";

/// What is left of `max_minutes` for a second run after one that took `seconds`: at least a
/// twentieth of the whole, so that it does something. As `RouteParams::max_minutes` has it.
pub fn minutes_left(max_minutes: f64, seconds: f64) -> f64 {
    let limit = time_limit(max_minutes);
    if limit.is_infinite() {
        return -1.0;
    }
    (limit - seconds).max(0.05 * limit) / 60.0
}

/// Whether a run of `max_minutes`, `seconds` into it, has no time for one more routing that takes
/// `next` seconds.
pub fn no_time_for(max_minutes: f64, seconds: f64, next: f64) -> bool {
    seconds + next > time_limit(max_minutes)
}

/// `max_minutes` in seconds.
fn time_limit(minutes: f64) -> f64 {
    match minutes {
        m if m > 0.0 => m * 60.0,
        m if m < 0.0 => f64::INFINITY,
        _ => 7200.0,
    }
}

#[derive(Clone, Debug)]
pub struct IterStat {
    pub stage: &'static str,
    pub iter: usize,
    pub rerouted: usize,
    pub conflict_nets: usize,
    pub conflict_cells: usize,
    pub missing: usize,
    pub length: f64,
    pub vias: usize,
    pub ms: u128,
}

#[derive(Clone)]
struct Term {
    center: Pt,
    /// Where a track of the net may start or end: first the cells on the pad itself (for a small
    /// pad the grid ends of its entry stubs), then those of the pad's escape (its stub and via),
    /// when it has one.
    cells: Vec<u32>,
    pad_cells: usize,
    /// Index of the pad among the board's pads.
    pad: usize,
    fan: Option<Fan>,
    /// The pad is too small for a grid point of its own: its cells lie next to it, and the stub
    /// from the pad's middle to each of them is fixed copper.
    entry: bool,
    /// The width of the entry stubs when it is narrower than the net's track: a pad too small for
    /// a stub at the class's width is left through a neck as wide as the pad.
    neck: Option<f64>,
    /// Where a neck bends on its way to a cell: it leaves the pad straight along its length and
    /// turns to the cell past the pad's end.
    elbows: HashMap<u32, Pt>,
    /// A pad of a plane net that needs nothing more: a through-hole pad standing in its plane, or
    /// a pad that kept its copper from an earlier routing.
    on_plane: bool,
    /// For a terminal made of several pads and the copper that joins them: where a track that
    /// ends on each of its cells is led (the middle of that cell's pad, or the nearest point on
    /// the copper). None: to `center`.
    anchors: Option<HashMap<u32, Pt>>,
    /// The pad's copper: a track from its middle to a cell bends inside it.
    shape: RBox,
    /// Copper of the net that stays (locked, or kept) and touches none of its pads: the net is
    /// joined to it as to a pad. `pad` is then a pad of the net, for its name only.
    island: bool,
}

/// The escape of a pad on a dense part: a short stub straight out of the pad and a via, set
/// before routing so that every pin gets its way to the other layers and none blocks its
/// neighbours' way out.
#[derive(Clone)]
struct Fan {
    /// Cells of the stub on the pad's layer, from the pad to the via.
    stub: Vec<u32>,
    layer: usize,
    /// Ends of the stub: on the pad, and the via.
    a: Pt,
    v: Pt,
    /// The layers the via joins, first and last.
    span: (usize, usize),
}

impl Term {
    /// Where the pad's escape starts. A pad with copper of its own already (the straight piece
    /// laid before routing) is left from where that copper is met, not from its middle: a second
    /// track over a neck, at the class's width, would lie too near the pad beside.
    fn fan_from(&self, fan: &Fan) -> Pt {
        self.anchors.as_ref().and_then(|m| m.get(&fan.stub[0])).copied().unwrap_or(self.center)
    }
}

#[derive(Clone, PartialEq)]
struct Path {
    nodes: Vec<u32>,
    from: Option<usize>,
    to: Option<usize>,
}

#[derive(Clone)]
struct NetState {
    net: usize,
    /// Routing class: index into the router's list of distinct track and via sizes.
    k: usize,
    plane: bool,
    terms: Vec<Term>,
    paths: Vec<Path>,
    /// Occupancy entries per routing class.
    claims_t: Vec<Vec<u32>>,
    claims_v: Vec<Vec<u32>>,
    /// The same for the wish maps.
    claims_w: Vec<Vec<u32>>,
    missing: usize,
    len_est: f64,
}

/// Track and via size of a routing class.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Size {
    w: f64,
    cl: f64,
    vd: f64,
    drill: f64,
    /// The via as other nets' copper must keep from it: as wide as it is, or wider where its
    /// hole wants more room than its ring and the clearance give (the board's hole clearance,
    /// KiCad's `hole_clearance`, from any copper of another net to the hole's edge).
    vk: f64,
    /// The board's hole clearance.
    hc: f64,
    /// The net class, for classes that wish to keep apart from others: 1 + its number. 0 for
    /// every class that has no such wish, so that they share their maps as before.
    grp: usize,
    /// A class that keeps a clearance of its own among its nets: 1 + its number, and that
    /// clearance. 0 and the class's clearance for every other class.
    fam: usize,
    own: f64,
    /// The layers its tracks may use, and whether it may take vias, by its class's rules.
    layers: u32,
    no_via: bool,
}

/// How wide a via of `dia` with a hole of `drill` is to the copper of other nets kept `cl` from
/// it, when the hole wants `hc` to any copper of another net.
/// Where the routing grid is set off from the board's origin, (x, y) each in [0, g): so that
/// the balls of the largest ball field on the board (eight pads or more, no farther apart than
/// `fanout_pitch`, the part square to the board) are grid points. (0, 0) when there is none.
fn ball_grid(b: &Board, pads: &[AbsPad], g: f64, fanout_pitch: f64) -> (f64, f64) {
    let mut best: Option<(usize, Pt)> = None;
    for (pi, part) in b.parts.iter().enumerate() {
        let turn = part.rot.rem_euclid(90.0);
        if turn > 1e-6 && turn < 90.0 - 1e-6 {
            continue;
        }
        let mine: Vec<&AbsPad> = pads.iter().filter(|p| p.part == pi && p.kind == PadKind::Smd && p.net != NO_NET).collect();
        if mine.len() < 8 || best.is_some_and(|(n, _)| n >= mine.len()) {
            continue;
        }
        let mut pitch = f64::INFINITY;
        for (a, p) in mine.iter().enumerate() {
            for q in &mine[a + 1..] {
                pitch = pitch.min(p.shape.c.dist(q.shape.c));
            }
        }
        // Balls: round or square pads smaller than the pitch, in rows and columns.
        let ball = |p: &AbsPad| 2.0 * p.shape.hx.max(p.shape.hy) < pitch && (p.shape.hx - p.shape.hy).abs() < 1e-6;
        if !crate::link::fans_out(pitch, fanout_pitch) || mine.iter().filter(|p| ball(p)).count() < 8 {
            continue;
        }
        let first = mine.iter().find(|p| ball(p)).unwrap().shape.c;
        best = Some((mine.len(), first));
    }
    match best {
        Some((_, c)) => (c.x - (c.x / g).floor() * g, c.y - (c.y / g).floor() * g),
        None => (0.0, 0.0),
    }
}

fn via_keep(dia: f64, drill: f64, hc: f64, cl: f64) -> f64 {
    dia.max(drill + 2.0 * (hc - cl).max(0.0))
}

impl Size {
    /// The room the copper of two classes keeps: the larger of their clearances, or, between
    /// two nets of one class that sets a clearance among its own, that.
    fn gap(&self, o: &Size) -> f64 {
        if self.fam != 0 && self.fam == o.fam {
            self.own
        } else {
            self.cl.max(o.cl)
        }
    }
}

enum Goal<'a> {
    Cells(&'a [u32]),
    /// Any place where the net may drop a via, or one of these cells.
    Via(&'a [u32]),
}

#[derive(Clone)]
pub struct Router {
    knee: bool,
    /// The board's edge and the distance copper keeps from it.
    edge: (Vec<(Pt, Pt)>, f64),
    pub nx: usize,
    pub ny: usize,
    pub nl: usize,
    plane: usize,
    x0: f64,
    y0: f64,
    g: f64,
    p: RouteParams,
    pub roles: Vec<LayerRole>,
    sizes: Vec<Size>,
    /// Per routing class: where a track centre line (t) or a via centre (v) may not go.
    hard_t: Vec<Vec<u16>>,
    hard_v: Vec<Vec<u16>>,
    /// How many via maps a class has: one per layer where vias may be blind or buried, else one.
    vl: usize,
    /// For each pair of layers (a × nl + b): the layers a via joining them takes up.
    cov: Vec<(usize, usize)>,
    /// The holes the fab makes, when vias may be blind.
    hdi: Option<crate::hdi::Structure>,
    /// For each pair of layers: the holes of the via joining them, first and last layer, and
    /// whether it is a laser hole. Empty when every via goes through.
    cov_holes: Vec<Vec<(usize, usize, bool)>>,
    /// Per routing class and layer: where a laser hole's centre may not go. The obstacles of
    /// `hard_v` less the difference in size: a laser hole is much smaller than a drilled one.
    /// Empty when there are no laser holes.
    hard_lv: Vec<Vec<u16>>,
    /// The laser hole's pad, and the band of closed cells round the grid.
    laser_dia: f64,
    band: usize,
    /// Cells too near the board edge for a laser hole, by the fab's rule.
    laser_edge: Vec<bool>,
    /// Per routing class: how many nets' copper is too close for a centre line or via there.
    occ_t: Vec<Vec<u16>>,
    occ_v: Vec<Vec<u16>>,
    /// Per routing class: how many nets it wishes to keep apart from have copper within the
    /// distance wished, a net within half of it counted twice: the nearer, the dearer. Empty for
    /// a class without wishes.
    wish_t: Vec<Vec<u16>>,
    /// Whose pour covers each cell on a signal layer, FREE where none does that a track would
    /// harm. Empty where the board has no such pour.
    poured: Vec<u16>,
    /// What a wish weighs in the search just now: nothing while the nets still fight for room.
    shy_now: f32,
    hist_t: Vec<f32>,
    hist_v: Vec<f32>,
    mark_t: Vec<u32>,
    mark_v: Vec<u32>,
    mark_gen: u32,
    gcost: Vec<f32>,
    seen: Vec<u32>,
    closed: Vec<u32>,
    goal: Vec<u32>,
    parent: Vec<u8>,
    sgen: u32,
    intree: Vec<u32>,
    tgen: u32,
    /// Directions in which the net's tree leaves each of its cells, one bit per direction.
    tdir: Vec<u8>,
    /// On the stub of an escape: 1 + the direction back towards the pad. A track that joins or
    /// leaves the stub pays for its turn as if it came along the stub from the pad.
    fdir: Vec<u8>,
    /// At the grid end of an entry stub: the directions, one bit each, in which a track would
    /// make an acute corner with the stub.
    sharp: HashMap<u32, u8>,
    vblock: Vec<u32>,
    vgen: u32,
    /// Keep-out discs `[from class][against class]`: track or via of one class against the
    /// centre line (t) or via centre (v) of another.
    disc_tt: Vec<Vec<Vec<i64>>>,
    disc_tv: Vec<Vec<Vec<i64>>>,
    disc_vt: Vec<Vec<Vec<i64>>>,
    disc_vv: Vec<Vec<Vec<i64>>>,
    disc_own: Vec<Vec<i64>>,
    /// The same for wishes: `[from class][against class]`, empty where there is none. Out to
    /// the distance wished, and (`_near`) out to half of it.
    disc_wt: Vec<Vec<Vec<i64>>>,
    disc_wv: Vec<Vec<Vec<i64>>>,
    disc_wt_near: Vec<Vec<Vec<i64>>>,
    disc_wv_near: Vec<Vec<Vec<i64>>>,
    off: [i64; 8],
    mcost: Vec<[f32; 8]>,
    turn: [f32; 5],
    via_cells: f32,
    pres: f32,
    hist_w: f32,
    heap: BinaryHeap<Reverse<(u32, u32)>>,
    nets: Vec<NetState>,
    pub stats: Vec<IterStat>,
    pub warnings: Vec<String>,
    /// Pads of dense parts that got an escape via before routing.
    pub fans: usize,
    /// When the router was made, for the rescue's budget.
    /// The time the stages may take together (s), what the stages before took, and since when
    /// the one at work runs (`Router::late`).
    limit: f64,
    /// The share of `limit` after which no further link of a net is looked for.
    stop: f64,
    spent: f64,
    since: Instant,
    born: Instant,
    rescue_seconds: f64,
    rescue_jobs: usize,
    /// The rescue on many cores: threads, nets that gained nothing on the side, nets tried.
    pub rescue_side: (usize, usize, usize),
    /// How many links the net being routed may leave open before the rest of it is not worth
    /// searching for: the rescue puts nets back, and an exchange already lost stays lost.
    may_miss: usize,
    /// Room for the flood round a goal (`shut_in`).
    pocket: Vec<u32>,
    /// How many of them a track came to use; the others gave their room back.
    pub fans_used: usize,
    /// Of the escapes, vias set in the pad of a ball boxed in by its neighbours.
    pub in_pad: usize,
    /// Pads named for a via in the pad (`--in-pad`, `--learn`) that got none: "REF.PAD: why".
    pub in_pad_missed: Vec<String>,
    /// Pads named for a via in the pad that were given one before routing: net, pad of the net,
    /// "REF.PAD".
    in_pad_named: Vec<(usize, usize, String)>,
    /// FLUVA's vias in pads that no path came to, as REF.PAD: those whose net is open, to lay again
    /// at the very end (`link::lay_kept`), and those whose net was joined without them.
    pub in_pad_kept: Vec<(String, Via)>,
    pub in_pad_joined: Vec<String>,
    /// What the centring after stage two did.
    pub centred: crate::centre::CentreReport,
    /// Nets held up by fixed copper: (net, links) that stay open even when every other net is
    /// allowed to yield.
    pub walled: Vec<(usize, usize)>,
    /// Small pads that are entered through a stub from their middle to a grid point next to them.
    pub entries: usize,
    tap: TapSlot,
    /// Per plane layer: the net whose zone has the copper at each grid point (FREE: nobody's).
    plane_owner: Vec<Vec<u16>>,
    /// The copper layer of each of those.
    plane_layer: Vec<usize>,
    /// Plane nets without a zone, named by hand: their plane is taken to be everywhere.
    plane_anywhere: Vec<u16>,
    /// The net of each piece of plane copper, and the pieces a search is not to land on.
    piece_net: Vec<u16>,
    plane_skip: Vec<bool>,
    /// The hard maps as they were before the escapes, for taking unused escapes away.
    base: Option<HardMaps>,
    hole_to_hole: f64,
    /// Set on a carrier ([`Router::carrier`]) and only there: what the free router laid and
    /// said. Such a router has no grid and no maps; the few methods that would read them ask
    /// here first.
    carried: Option<Carried>,
}

/// What a carrier holds in place of a grid.
#[derive(Clone)]
struct Carried {
    /// The copper the free router laid, as it was put on the board.
    tracks: Vec<Track>,
    vias: Vec<Via>,
    /// Net, and why it stayed open: for the nets the free router gave a reason of its own.
    why: Vec<(usize, String)>,
}

/// A listener for the copper of single nets: the net, its tracks and its vias.
/// How many open nets the rescue takes at a time when it tries them side by side.
const RESCUE_BATCH: usize = 8;
/// How many cells of the pocket round a goal are looked at before it is taken for open.
const POCKET: usize = 4000;

pub type Tap = Box<dyn FnMut(usize, Vec<Track>, Vec<Via>) + Send>;

/// Where the tap sits. A copy of the router (a try on the side, in another thread) hears
/// nothing; and the tap is reached only through `&mut Router`, so sharing `&Router` among
/// threads never touches it.
struct TapSlot(Option<Tap>);

impl Clone for TapSlot {
    fn clone(&self) -> Self {
        TapSlot(None)
    }
}

// SAFETY: the tap is used only by `Router::tell` and `set_tap`, both through `&mut self`; a
// shared `&Router` gives no way to reach it.
unsafe impl Sync for TapSlot {}

/// Copper of a net that hangs together, and where its vias land on plane copper: the grid point
/// and the layers the via joins.
type Lump = (Vec<u32>, Vec<(usize, (usize, usize))>);

/// Hard maps of every routing class: track centre lines, via centres.
type HardMaps = (Vec<Vec<u16>>, Vec<Vec<u16>>);

/// Make a straight piece of track fixed copper of its net in the maps of every routing class.
/// The narrowest neck the router lays out of a pad smaller than its net's track, mm.
const MIN_NECK: f64 = 0.1;

/// `w`: the track's width; the class `k` gives its clearances (a neck is narrower than its class).
fn stamp_track(grid: &Grid, hard_t: &mut [Vec<u16>], hard_v: &mut [Vec<u16>], sizes: &[Size], plane: usize, (k, owner, layer, w): (usize, u16, usize, f64), (a, e): (Pt, Pt)) {
    let g = grid.g;
    let m = |d: f64| (d * d + g * g / 2.0).sqrt();
    let sz = sizes[k];
    let mut bb = Aabb::empty();
    bb.add(a);
    bb.add(e);
    for (k2, s2) in sizes.iter().enumerate() {
        let c2 = sz.gap(s2);
        grid.stamp(&mut hard_t[k2][layer * plane..(layer + 1) * plane], bb, m(w / 2.0 + s2.w / 2.0 + c2), owner, |p| dist_pt_seg(p, a, e));
        let vi = via_map(&hard_v[k2], plane, layer);
        grid.stamp(&mut hard_v[k2][vi], bb, m(w / 2.0 + s2.vk / 2.0 + c2), owner, |p| dist_pt_seg(p, a, e));
    }
}

/// Copper kept from an earlier routing: a track of its own width, fixed in the maps of every class.
/// The terminals of a net with copper that stays: pads joined by that copper become one
/// terminal, together with the grid points on the copper itself.
#[allow(clippy::type_complexity)]
#[allow(clippy::too_many_arguments)]
fn join_kept(terms: Vec<Term>, b: &Board, net: usize, keep: bool, pour: Option<&crate::torn::Pour>, pads: &[AbsPad], free: impl Fn(u32) -> bool, (x0, y0, g, nx, ny, nl, plane): (f64, f64, f64, usize, usize, usize, usize)) -> Vec<Term> {
    let tracks: Vec<&Track> = b.tracks.iter().filter(|t| t.net == net && (keep || t.locked) && t.layer < nl).collect();
    let vias: Vec<&Via> = b.vias.iter().filter(|v| v.net == net && (keep || v.locked)).collect();
    // Items: the terminals, then the tracks, then the vias.
    let (nt, ntr) = (terms.len(), tracks.len());
    let n = nt + ntr + vias.len();
    let mut uf: Vec<usize> = (0..n).collect();
    fn root(uf: &mut [usize], mut i: usize) -> usize {
        while uf[i] != i {
            uf[i] = uf[uf[i]];
            i = uf[i];
        }
        i
    }
    let join = |uf: &mut Vec<usize>, a: usize, c: usize| {
        let (ra, rc) = (root(uf, a), root(uf, c));
        uf[ra] = rc;
    };
    let pad_layers = |ti: usize| pads[terms[ti].pad].layers;
    for (ti, t) in terms.iter().enumerate() {
        let sh = pads[t.pad].shape;
        for (j, tr) in tracks.iter().enumerate() {
            if pad_layers(ti) & (1 << tr.layer) != 0 && sh.dist_seg(tr.a, tr.b) <= tr.width / 2.0 + 1e-6 {
                join(&mut uf, ti, nt + j);
            }
        }
        for (j, v) in vias.iter().enumerate() {
            if pad_layers(ti) & v.layer_mask(nl) != 0 && sh.sdf(v.pos) <= v.dia / 2.0 + 1e-6 {
                join(&mut uf, ti, nt + ntr + j);
            }
        }
    }
    for i in 0..ntr {
        for j in i + 1..ntr {
            let (p, q) = (tracks[i], tracks[j]);
            if p.layer == q.layer && dist_seg_seg(p.a, p.b, q.a, q.b) <= (p.width + q.width) / 2.0 * 0.5 + 1e-6 {
                join(&mut uf, nt + i, nt + j);
            }
        }
        for (j, v) in vias.iter().enumerate() {
            let tr = tracks[i];
            if v.layer_mask(nl) & (1 << tr.layer) != 0 && dist_pt_seg(v.pos, tr.a, tr.b) <= (tr.width + v.dia) / 2.0 * 0.5 + 1e-6 {
                join(&mut uf, nt + i, nt + ntr + j);
            }
        }
    }
    // What a pour the file holds joins already needs no track (PCB-545), as the check counts it.
    for z in b.zones.iter().filter(|z| keep && z.net == net) {
        for (l, poly) in z.fills.iter().filter(|f| f.1.len() > 2) {
            let bb = poly.iter().fold(Aabb::empty(), |mut a, p| {
                a.add(*p);
                a
            });
            let on = |layers: u32, shape: &RBox| layers & (1 << l) != 0 && crate::drc::pour_joins(poly, (bb.lo, bb.hi), shape);
            let in_it = |p: Pt| p.x >= bb.lo.x && p.x <= bb.hi.x && p.y >= bb.lo.y && p.y <= bb.hi.y && point_in_poly(p, poly);
            let stands = (0..nt)
                .filter(|&ti| on(pad_layers(ti) | if pads[terms[ti].pad].kind == PadKind::Thru { 1 << l } else { 0 }, &pads[terms[ti].pad].shape))
                .chain((0..ntr).filter(|&j| tracks[j].layer == *l && (in_it(tracks[j].a) || in_it(tracks[j].b))).map(|j| nt + j))
                .chain((0..vias.len()).filter(|&j| on(vias[j].layer_mask(nl), &RBox::circle(vias[j].pos, vias[j].dia / 2.0))).map(|j| nt + ntr + j));
            let stands: Vec<usize> = stands.collect();
            for w in stands.windows(2) {
                join(&mut uf, w[0], w[1]);
            }
        }
    }
    // The pieces of its planes, as a pour round the copper there is would leave them.
    if let Some(pour) = pour {
        let mut first: HashMap<(usize, u32), usize> = HashMap::new();
        let pads_on = (0..nt).map(|ti| (ti, pads[terms[ti].pad].shape, if pads[terms[ti].pad].kind == PadKind::Thru { u32::MAX } else { pad_layers(ti) }));
        let ends = (0..ntr).flat_map(|j| [tracks[j].a, tracks[j].b].map(|e| (nt + j, RBox::circle(e, tracks[j].width / 2.0), 1 << tracks[j].layer)));
        let down = (0..vias.len()).map(|j| (nt + ntr + j, RBox::circle(vias[j].pos, vias[j].dia / 2.0), vias[j].layer_mask(nl)));
        for (i, shape, layers) in pads_on.chain(ends).chain(down) {
            for l in (0..nl).filter(|l| layers & (1 << l) != 0) {
                for part in pour.parts(l, net, &shape) {
                    let at = *first.entry((l, part)).or_insert(i);
                    join(&mut uf, i, at);
                }
            }
        }
    }
    // The grid points on a piece of copper, on its layers, each with the point it leads to.
    let on_copper = |bb: Aabb, layers: u32, inside: &dyn Fn(Pt) -> Option<Pt>, out: &mut Vec<(u32, Pt)>| {
        let ix0 = ((bb.lo.x - x0) / g).floor().max(0.0) as usize;
        let ix1 = (((bb.hi.x - x0) / g).ceil().max(0.0) as usize).min(nx - 1);
        let iy0 = ((bb.lo.y - y0) / g).floor().max(0.0) as usize;
        let iy1 = (((bb.hi.y - y0) / g).ceil().max(0.0) as usize).min(ny - 1);
        for l in (0..nl).filter(|l| layers & (1 << l) != 0) {
            for iy in iy0..=iy1 {
                for ix in ix0..=ix1 {
                    let c = (l * plane + iy * nx + ix) as u32;
                    if let Some(to) = inside(Pt::new(x0 + ix as f64 * g, y0 + iy as f64 * g)).filter(|_| free(c)) {
                        out.push((c, to));
                    }
                }
            }
        }
    };
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for ti in 0..nt {
        groups.entry(root(&mut uf, ti)).or_default().push(ti);
    }
    let mut extra: HashMap<usize, Vec<(u32, Pt)>> = HashMap::new();
    // Where the way from a grid point to the free end of a stub bends: (cell, bend, the end).
    let mut bends: HashMap<usize, Vec<(u32, Pt, Pt)>> = HashMap::new();
    let cell_at = |c: u32| {
        let r = c as usize % plane;
        Pt::new(x0 + (r % nx) as f64 * g, y0 + (r / nx) as f64 * g)
    };
    let mut stubbed: std::collections::HashSet<usize> = std::collections::HashSet::new();
    let nearest = |p: Pt, a: Pt, e: Pt| {
        let d = e - a;
        let l2 = d.x * d.x + d.y * d.y;
        if l2 < 1e-18 {
            return a;
        }
        let t = (((p.x - a.x) * d.x + (p.y - a.y) * d.y) / l2).clamp(0.0, 1.0);
        a + d * t
    };
    // Is a piece of copper the grid knows nothing of, from p to q on a layer, `half` its width
    // over two, clear of the pads, the copper of other nets and the board edge? `far`: how far
    // past the piece to look.
    let clear_piece = |p: Pt, q: Pt, layer: usize, half: f64, far: f64| {
        let near = |o: Pt, r: f64| dist_pt_seg(o, p, q) < r + far + 1.0;
        pads.iter().filter(|d| d.net != net && d.layers & (1 << layer) != 0 && near(d.shape.c, d.shape.hx.max(d.shape.hy))).all(|d| {
            let need = b.pad_gap(net, d) + half;
            (0..=4).all(|i| d.shape.sdf(p + (q - p) * (i as f64 / 4.0)) >= need - 1e-6)
        }) && b.tracks.iter().filter(|o| o.net != net && o.layer == layer && (near(o.a, 0.0) || near(o.b, 0.0) || o.a.dist(o.b) > 1.0)).all(|o| dist_seg_seg(p, q, o.a, o.b) >= b.pair_clearance(net, o.net) + half + o.width / 2.0 - 1e-6)
            && b.vias.iter().filter(|v| v.net != net && near(v.pos, v.dia)).all(|v| dist_pt_seg(v.pos, p, q) >= b.via_gap(net, v) + half + v.dia / 2.0 - 1e-6)
            && b.edges.iter().all(|&(m, n)| dist_seg_seg(p, q, m, n) >= b.rules.edge_clearance + half - 1e-6)
    };
    for (j, tr) in tracks.iter().enumerate() {
        let r = root(&mut uf, nt + j);
        if groups.contains_key(&r) {
            let mut bb = Aabb::empty();
            bb.add(tr.a);
            bb.add(tr.b);
            let reach = (tr.width / 2.0).max(g * 0.75);
            // A stub out of a pad (a neck) is met at its free end, not along it: a line joined to
            // its middle leaves a jog and a stub, and comes near the pads beside.
            let in_pad = |p: Pt| terms.iter().any(|t| pads[t.pad].layers & (1 << tr.layer) != 0 && pads[t.pad].shape.sdf(p) <= 1e-6);
            let joined_at = |p: Pt| tracks.iter().enumerate().any(|(k, o)| k != j && o.layer == tr.layer && (o.a.dist(p) < 1e-4 || o.b.dist(p) < 1e-4)) || vias.iter().any(|v| v.pos.dist(p) < 1e-4);
            let free_end = match (in_pad(tr.a), in_pad(tr.b)) {
                (true, false) if !joined_at(tr.b) => Some(tr.b),
                (false, true) if !joined_at(tr.a) => Some(tr.a),
                _ => None,
            };
            if free_end.is_some() {
                // The pad this stub leaves from is met only at the stub's end.
                for (ti, t) in terms.iter().enumerate() {
                    if pads[t.pad].layers & (1 << tr.layer) != 0 && (pads[t.pad].shape.sdf(tr.a) <= 1e-6 || pads[t.pad].shape.sdf(tr.b) <= 1e-6) {
                        stubbed.insert(ti);
                    }
                }
            }
            match free_end {
                Some(e) => {
                    // The grid points ahead of the end, within 45 degrees of the way the stub
                    // leads, are where it is met: the stub goes straight on and then aside at 45
                    // degrees onto the grid, as a hand would lay it. A grid point beside the end or
                    // behind it would be joined by a short piece at any angle, with a sharp corner
                    // at the end of the stub; those only where none ahead is free.
                    let u = {
                        let o = if e.dist(tr.b) < 1e-9 { tr.a } else { tr.b };
                        let d = e - o;
                        d * (1.0 / d.len().max(1e-12))
                    };
                    let far = reach.max(g * 1.5);
                    let mut near: Vec<(u32, Pt)> = Vec::new();
                    on_copper(bb.grow(far), 1 << tr.layer, &|p| (p.dist(e) <= far + 1e-9).then_some(e), &mut near);
                    let lead = |c: u32| {
                        let d = cell_at(c) - e;
                        (d.dot(u), d.cross(u))
                    };
                    let ahead: Vec<(u32, Pt)> = near.iter().copied().filter(|&(c, _)| { let (a, s) = lead(c); a >= s.abs() - 1e-9 }).collect();
                    if ahead.is_empty() {
                        extra.entry(r).or_default().extend(near.into_iter().filter(|&(c, _)| cell_at(c).dist(e) <= reach + 1e-9));
                    } else {
                        // The bend is copper the grid knows nothing of: it is laid only where it
                        // keeps its distance from the pads and the kept copper of other nets and
                        // from the board edge. Elsewhere the grid point is met straight from the end.
                        let clear = |p: Pt, q: Pt| clear_piece(p, q, tr.layer, tr.width / 2.0, far);
                        for &(c, _) in &ahead {
                            let (a, s) = lead(c);
                            if s.abs() > 1e-6 && a - s.abs() > 1e-6 {
                                let k = e + u * (a - s.abs());
                                if clear(e, k) && clear(k, cell_at(c)) {
                                    bends.entry(r).or_default().push((c, k, e));
                                }
                            }
                        }
                        extra.entry(r).or_default().extend(ahead);
                    }
                }
                None => on_copper(bb.grow(reach), 1 << tr.layer, &|p| (dist_pt_seg(p, tr.a, tr.b) <= reach + 1e-9).then(|| nearest(p, tr.a, tr.b)), extra.entry(r).or_default()),
            }
        }
    }
    for (j, v) in vias.iter().enumerate() {
        let r = root(&mut uf, nt + ntr + j);
        if groups.contains_key(&r) {
            let mut bb = Aabb::empty();
            bb.add(v.pos);
            let reach = (v.dia / 2.0).max(g * 0.75);
            on_copper(bb.grow(reach), v.layer_mask(nl), &|p| (p.dist(v.pos) <= reach + 1e-9).then_some(v.pos), extra.entry(r).or_default());
        }
    }
    // Copper that touches none of the net's pads (a locked piece in the middle of a route, its
    // pads' ends ripped): the net must reach it too, or it is left as an end that leads nowhere.
    let mut islands: Vec<(usize, Vec<(u32, Pt)>, Pt)> = Vec::new();
    if let Some(any_pad) = terms.first().map(|t| t.pad) {
        let mut seen: HashMap<usize, usize> = HashMap::new();
        for (j, tr) in tracks.iter().enumerate() {
            let r = root(&mut uf, nt + j);
            if groups.contains_key(&r) {
                continue;
            }
            let at = *seen.entry(r).or_insert_with(|| {
                islands.push((any_pad, Vec::new(), tr.a));
                islands.len() - 1
            });
            // It is met at its free ends, where the copper ripped from it went on: met in the
            // middle, both ends would be left leading nowhere.
            let joined_at = |p: Pt| tracks.iter().enumerate().any(|(k, o)| k != j && o.layer == tr.layer && (o.a.dist(p) < 1e-4 || o.b.dist(p) < 1e-4)) || vias.iter().any(|v| v.pos.dist(p) < 1e-4);
            let reach = (tr.width / 2.0).max(g * 0.75);
            for e in [tr.a, tr.b].into_iter().filter(|&e| !joined_at(e)) {
                let mut bb = Aabb::empty();
                bb.add(e);
                let mut found = Vec::new();
                on_copper(bb.grow(reach), 1 << tr.layer, &|p| (p.dist(e) <= reach + 1e-9).then_some(e), &mut found);
                let half = tr.width.max(b.class_of(net).track_width) / 2.0;
                islands[at].1.extend(found.into_iter().filter(|&(c, _)| clear_piece(cell_at(c), e, tr.layer, half, reach)));
            }
        }
        for (j, v) in vias.iter().enumerate() {
            let r = root(&mut uf, nt + ntr + j);
            if groups.contains_key(&r) {
                continue;
            }
            let at = *seen.entry(r).or_insert_with(|| {
                islands.push((any_pad, Vec::new(), v.pos));
                islands.len() - 1
            });
            let mut bb = Aabb::empty();
            bb.add(v.pos);
            let reach = (v.dia / 2.0).max(g * 0.75);
            on_copper(bb.grow(reach), v.layer_mask(nl), &|p| (p.dist(v.pos) <= reach + 1e-9).then_some(v.pos), &mut islands[at].1);
        }
    }
    let mut slots: Vec<Option<Term>> = terms.into_iter().map(Some).collect();
    let mut keys: Vec<usize> = groups.keys().cloned().collect();
    keys.sort_by_key(|r| groups[r][0]);
    let mut out = Vec::new();
    for r in keys {
        let members = &groups[&r];
        let mut first = slots[members[0]].take().unwrap();
        if members.len() == 1 && !extra.contains_key(&r) {
            out.push(first);
            continue;
        }
        // Each cell leads to its own pad's middle, or onto the copper it lies on; a pad's own
        // cells come first.
        let mut anchors: HashMap<u32, Pt> = HashMap::new();
        if stubbed.contains(&members[0]) {
            first.cells.clear();
        }
        for &c in &first.cells {
            anchors.entry(c).or_insert(first.center);
        }
        for &m in &members[1..] {
            let mut t = slots[m].take().unwrap();
            if stubbed.contains(&m) {
                t.cells.clear();
            }
            for &c in &t.cells {
                anchors.entry(c).or_insert(t.center);
            }
            first.cells.extend(t.cells);
        }
        // The piece from a cell onto the copper is laid at the net's width, which may be more than
        // the copper's own: a cell it would take too near another net is not used.
        let half = b.class_of(net).track_width / 2.0;
        for (c, to) in extra.remove(&r).unwrap_or_default() {
            if cell_at(c).dist(to) > 1e-6 && !clear_piece(cell_at(c), to, c as usize / plane, half, g) {
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(e) = anchors.entry(c) {
                e.insert(to);
                first.cells.push(c);
            }
        }
        for (c, k, end) in bends.remove(&r).unwrap_or_default() {
            if anchors.get(&c).is_some_and(|to| to.dist(end) < 1e-9) {
                first.elbows.insert(c, k);
            }
        }
        first.cells.sort_unstable();
        first.cells.dedup();
        first.anchors = Some(anchors);
        first.pad_cells = first.cells.len();
        first.fan = None;
        out.push(first);
    }
    for (pad, found, at) in islands {
        let mut anchors: HashMap<u32, Pt> = HashMap::new();
        for (c, to) in found {
            anchors.entry(c).or_insert(to);
        }
        if anchors.is_empty() {
            continue;
        }
        let mut cells: Vec<u32> = anchors.keys().copied().collect();
        cells.sort_unstable();
        let shape = RBox { c: at, hx: 0.0, hy: 0.0, r: 0.0, rot: 0.0 };
        out.push(Term { center: at, pad_cells: cells.len(), cells, pad, fan: None, entry: false, neck: None, elbows: HashMap::new(), on_plane: false, anchors: Some(anchors), shape, island: true });
    }
    out
}

fn stamp_kept_track(grid: &Grid, hard_t: &mut [Vec<u16>], hard_v: &mut [Vec<u16>], sizes: &[Size], plane: usize, (owner, of, w, layer): (u16, Size, f64, usize), (a, e): (Pt, Pt)) {
    let g = grid.g;
    let m = |d: f64| (d * d + g * g / 2.0).sqrt();
    let mut bb = Aabb::empty();
    bb.add(a);
    bb.add(e);
    for (k2, s2) in sizes.iter().enumerate() {
        let c2 = of.gap(s2);
        grid.stamp(&mut hard_t[k2][layer * plane..(layer + 1) * plane], bb, m(w / 2.0 + s2.w / 2.0 + c2), owner, |p| dist_pt_seg(p, a, e));
        let vi = via_map(&hard_v[k2], plane, layer);
        grid.stamp(&mut hard_v[k2][vi], bb, m(w / 2.0 + s2.vk / 2.0 + c2), owner, |p| dist_pt_seg(p, a, e));
    }
}

/// The same for a kept via: copper on the layers it joins, and a hole to keep other holes away
/// from.
fn stamp_kept_via(grid: &Grid, hard_t: &mut [Vec<u16>], hard_v: &mut [Vec<u16>], sizes: &[Size], plane: usize, (owner, of, dia, drill): (u16, Size, f64, f64), at: Pt, (lo, hi): (usize, usize), hole_to_hole: f64) {
    let g = grid.g;
    let m = |d: f64| (d * d + g * g / 2.0).sqrt();
    let mut vb = Aabb::empty();
    vb.add(at);
    for (k2, s2) in sizes.iter().enumerate() {
        let c2 = of.gap(s2);
        let dk = via_keep(dia, drill, of.hc, c2);
        for l in lo..=hi {
            grid.stamp(&mut hard_t[k2][l * plane..(l + 1) * plane], vb, m(dk / 2.0 + s2.w / 2.0 + c2), owner, |p| p.dist(at));
        }
        let apart = (dk / 2.0 + s2.vk / 2.0 + c2).max(drill / 2.0 + s2.drill / 2.0 + hole_to_hole);
        // A hole next to this one is too near whatever its net.
        for vi in hole_maps(&hard_v[k2], plane, (lo, hi)) {
            grid.stamp(&mut hard_v[k2][vi], vb, m(drill / 2.0 + s2.drill / 2.0 + hole_to_hole), ALL, |p| p.dist(at));
        }
        for vi in via_maps(&hard_v[k2], plane, (lo, hi)) {
            grid.stamp(&mut hard_v[k2][vi], vb, m(apart), owner, |p| p.dist(at));
        }
    }
}

/// Make the escape of a pad fixed copper of its net in the maps of every routing class: the stub
/// on the pad's layer and a via joining the layers `lo..=hi`.
fn stamp_fan(grid: &Grid, hard_t: &mut [Vec<u16>], hard_v: &mut [Vec<u16>], sizes: &[Size], plane: usize, (k, owner, layer): (usize, u16, usize), (a, v): (Pt, Pt), (lo, hi): (usize, usize), hole_to_hole: f64) {
    let g = grid.g;
    let m = |d: f64| (d * d + g * g / 2.0).sqrt();
    let sz = sizes[k];
    stamp_track(grid, hard_t, hard_v, sizes, plane, (k, owner, layer, sizes[k].w), (a, v));
    let mut vb = Aabb::empty();
    vb.add(v);
    for (k2, s2) in sizes.iter().enumerate() {
        let c2 = sz.gap(s2);
        for l in lo..=hi {
            grid.stamp(&mut hard_t[k2][l * plane..(l + 1) * plane], vb, m(sz.vk / 2.0 + s2.w / 2.0 + c2), owner, |p| p.dist(v));
        }
        let apart = (sz.vk / 2.0 + s2.vk / 2.0 + c2).max(sz.drill / 2.0 + s2.drill / 2.0 + hole_to_hole);
        for vi in via_maps(&hard_v[k2], plane, (lo, hi)) {
            grid.stamp(&mut hard_v[k2][vi], vb, m(apart), owner, |p| p.dist(v));
        }
    }
    // No second via of the same net on top of this one.
    for vi in hole_maps(&hard_v[k], plane, (lo, hi)) {
        grid.stamp(&mut hard_v[k][vi], vb, m(sz.drill + hole_to_hole), ALL, |p| p.dist(v));
    }
}

/// The way straight out of a fine pad, kept for its net in the maps of every routing class: a
/// cell is taken only where it is free, so that the copper near it (a capacitor's pad right at
/// the pin) keeps what it holds.
/// A via's layers in words: "through" or "layers 1 to 2".
fn span_name(span: (usize, usize), nl: usize) -> String {
    if span == (0, nl - 1) { "through".into() } else { format!("layers {} to {}", span.0 + 1, span.1 + 1) }
}

fn stamp_lane(grid: &Grid, hard_t: &mut [Vec<u16>], hard_v: &mut [Vec<u16>], sizes: &[Size], plane: usize, (owner, layer): (u16, usize), (a, e): (Pt, Pt)) {
    // Only the cells on the lane's centre line: a track of another net cannot cross without
    // stepping on one, and the room between two pins (where a small pad's entry lies) stays free.
    let g = grid.g;
    let radius = 0.75 * g;
    let mut bb = Aabb::empty();
    bb.add(a);
    bb.add(e);
    let b2 = bb.grow(radius);
    let cl = |v: f64, n: usize| (v.max(0.0) as usize).min(n - 1);
    let mut cells = Vec::new();
    for iy in cl(((b2.lo.y - grid.y0) / g).floor(), grid.ny)..=cl(((b2.hi.y - grid.y0) / g).ceil(), grid.ny) {
        for ix in cl(((b2.lo.x - grid.x0) / g).floor(), grid.nx)..=cl(((b2.hi.x - grid.x0) / g).ceil(), grid.nx) {
            let p = Pt::new(grid.x0 + ix as f64 * g, grid.y0 + iy as f64 * g);
            if dist_pt_seg(p, a, e) < radius {
                cells.push(iy * grid.nx + ix);
            }
        }
    }
    for k2 in 0..sizes.len() {
        let vi = via_map(&hard_v[k2], plane, layer);
        for &c in &cells {
            for map in [&mut hard_t[k2][layer * plane + c], &mut hard_v[k2][vi.start + c]] {
                if *map == FREE {
                    *map = owner;
                }
            }
        }
    }
}

/// [`Router::span`] for borrowed maps.
fn joined(cov: &[(usize, usize)], nl: usize, a: usize, b: usize) -> (usize, usize) {
    cov[a * nl + b]
}

/// The cover table: for each pair of layers, the layers a via joining them takes up. Through the
/// board unless vias may be blind; then as the fab's holes allow, alone or stacked.
/// The holes of each pair's via, as in [`Router::cov_holes`].
fn cover_holes(nl: usize, cov: &[(usize, usize)], hdi: Option<&crate::hdi::Structure>) -> Vec<Vec<(usize, usize, bool)>> {
    let Some(h) = hdi.filter(|h| !h.free) else { return Vec::new() };
    cov.iter()
        .map(|&(lo, hi)| match h.decompose(lo, hi) {
            Some(c) => c.into_iter().map(|i| (h.drills[i].span.0, h.drills[i].span.1, h.drills[i].kind == crate::hdi::Kind::Laser)).collect(),
            None => vec![(lo, hi, false)],
        })
        .take(nl * nl)
        .collect()
}

/// The via maps for laser holes: a cell stays closed only when every cell within the
/// difference of the radii is closed too, so the obstacles stand off by the laser hole's size.
fn erode_laser(hard_v: &[Vec<u16>], sizes: &[Size], lvd: f64, (nx, ny, g, bw): (usize, usize, f64, usize)) -> Vec<Vec<u16>> {
    let plane = nx * ny;
    hard_v
        .iter()
        .zip(sizes)
        .map(|(hv, sz)| {
            let offs = disc(((sz.vd - lvd) / 2.0).max(0.0), g, nx);
            let mut lv = hv.clone();
            if offs.len() <= 1 {
                return lv;
            }
            for vi in 0..hv.len() / plane {
                for iy in bw..ny.saturating_sub(bw) {
                    for ix in bw..nx.saturating_sub(bw) {
                        let q = vi * plane + iy * nx + ix;
                        if hv[q] != FREE && offs.iter().any(|&o| hv[(q as i64 + o) as usize] == FREE) {
                            lv[q] = FREE;
                        }
                    }
                }
            }
            lv
        })
        .collect()
}

fn cover_table(nl: usize, hdi: Option<&crate::hdi::Structure>) -> Vec<(usize, usize)> {
    (0..nl * nl)
        .map(|i| {
            let (a, b) = (i / nl, i % nl);
            match hdi {
                Some(h) => h.cover(a, b).unwrap_or((0, nl - 1)),
                None => (0, nl - 1),
            }
        })
        .collect()
}

/// [`Router::via_range`] likewise.
fn maps_of(vl: usize, (lo, hi): (usize, usize)) -> std::ops::RangeInclusive<usize> {
    if vl > 1 {
        lo..=hi
    } else {
        0..=0
    }
}

// The via maps of a routing class: one for every layer where vias may be blind or buried, so
// that a via takes room only on the layers it joins; otherwise one, every via going through.

/// The via map of a layer, as a range of the class's maps.
/// Where a run from `a` to `b` at a slant bends to go along an axis and then at 45 degrees:
/// first along the axis, then at 45. None when it is straight already, or too short to bend.
pub fn octilinear_knee(a: Pt, b: Pt) -> Option<Pt> {
    let d = b - a;
    let (ax, ay) = (d.x.abs(), d.y.abs());
    let deg = d.y.atan2(d.x).to_degrees().rem_euclid(45.0);
    if !(1.0..44.0).contains(&deg) || ax.max(ay) - ax.min(ay) < 0.02 || ax.min(ay) < 0.02 {
        return None;
    }
    let k = if ax > ay { Pt::new(a.x + d.x.signum() * (ax - ay), a.y) } else { Pt::new(a.x, a.y + d.y.signum() * (ay - ax)) };
    Some(k)
}

fn via_map(maps: &[u16], plane: usize, l: usize) -> std::ops::Range<usize> {
    let vi = if maps.len() > plane { l } else { 0 };
    vi * plane..(vi + 1) * plane
}

/// The via maps of the layers `lo..=hi`.
fn via_maps(maps: &[u16], plane: usize, (lo, hi): (usize, usize)) -> impl Iterator<Item = std::ops::Range<usize>> {
    let (a, b) = if maps.len() > plane { (lo, hi) } else { (0, 0) };
    (a..=b).map(move |vi| vi * plane..(vi + 1) * plane)
}

/// The maps where a via's hole keeps every other hole away. A blind or buried via shares its end
/// layers with the vias stacked on it, so only its inner layers count; through vias have one map.
fn hole_maps(maps: &[u16], plane: usize, (lo, hi): (usize, usize)) -> impl Iterator<Item = std::ops::Range<usize>> {
    let (a, b) = if maps.len() > plane { (lo + 1, hi) } else { (0, 1) };
    (a..b).map(move |vi| vi * plane..(vi + 1) * plane)
}

/// The keep-out between two things that both sit on grid points and move in grid steps: the
/// offsets at which one may not be from the other. An offset is closed when it is nearer than
/// `r`, or when a single step from it to another open offset would pass nearer than `r` on the
/// way. Nothing else is: at exactly `r` two tracks run side by side. (The blanket margin used
/// against pads, whose edges lie anywhere, would close one more cell all round, and cost a board
/// whose track pitch is a whole number of cells a third of its room.)
fn disc_exact(r: f64, g: f64, nx: usize) -> Vec<i64> {
    let rc = r / g - 1e-7;
    let n = rc.ceil() as i64 + 1;
    let norm = |x: f64, y: f64| (x * x + y * y).sqrt();
    let mut v = Vec::new();
    for dy in -n..=n {
        for dx in -n..=n {
            let (fx, fy) = (dx as f64, dy as f64);
            let mut closed = norm(fx, fy) < rc;
            for (mx, my) in MOVES {
                if closed {
                    break;
                }
                let (ux, uy) = (mx as f64, my as f64);
                if norm(fx + ux, fy + uy) < rc {
                    continue; // a step into the keep-out is not taken
                }
                let t = (-(fx * ux + fy * uy) / (ux * ux + uy * uy)).clamp(0.0, 1.0);
                closed = norm(fx + t * ux, fy + t * uy) < rc;
            }
            if closed {
                v.push(dy * nx as i64 + dx);
            }
        }
    }
    v
}

/// The grid directions, one bit each, that make an acute corner with a track leaving the same
/// point towards `along`.
/// The bend of a neck from a long pad's middle to the grid point `e` past one of its ends: the
/// point on the pad's long axis level with `e`. None when `e` is not past an end of a long pad, or
/// lies on its axis already.
fn elbow_of(sh: &RBox, e: Pt) -> Option<Pt> {
    let l = unrot(e - sh.c, sh.rot);
    let k = if sh.hy > sh.hx && l.y.abs() > sh.hy {
        Pt::new(0.0, l.y)
    } else if sh.hx > sh.hy && l.x.abs() > sh.hx {
        Pt::new(l.x, 0.0)
    } else {
        return None;
    };
    (k.dist(l) > 1e-6).then(|| sh.c + rot(k, sh.rot))
}

fn acute_dirs(along: Pt) -> u8 {
    let mut bits = 0;
    for (d, mv) in MOVES.iter().enumerate() {
        let step = Pt::new(mv.0 as f64, mv.1 as f64);
        if along.len() > 1e-6 && step.dot(along) > 0.01 * step.len() * along.len() {
            bits |= 1 << d;
        }
    }
    bits
}

fn disc(r: f64, g: f64, nx: usize) -> Vec<i64> {
    let rc = r / g;
    let n = rc.ceil() as i64;
    let mut v = Vec::new();
    for dy in -n..=n {
        for dx in -n..=n {
            if ((dx * dx + dy * dy) as f64) < rc * rc {
                v.push(dy * nx as i64 + dx);
            }
        }
    }
    v
}

/// The cell of the raster the router off the grid reads pours from, mm.
const POUR_CELL: f64 = 0.1;

struct Grid {
    nx: usize,
    ny: usize,
    x0: f64,
    y0: f64,
    g: f64,
}

impl Grid {
    /// Mark the cells inside a polygon.
    fn fill(&self, map: &mut [u16], poly: &[Pt], value: u16) {
        let n = poly.len();
        if n < 3 {
            return;
        }
        let mut xs: Vec<f64> = Vec::new();
        for iy in 0..self.ny {
            let y = self.y0 + iy as f64 * self.g;
            xs.clear();
            for i in 0..n {
                let (a, b) = (poly[i], poly[(i + 1) % n]);
                if (a.y <= y) != (b.y <= y) {
                    xs.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
                }
            }
            xs.sort_by(f64::total_cmp);
            for pair in 0..xs.len() / 2 {
                let (from, to) = (xs[2 * pair], xs[2 * pair + 1]);
                let i0 = (((from - self.x0) / self.g).ceil().max(0.0) as usize).min(self.nx);
                let i1 = ((to - self.x0) / self.g).floor();
                if i1 < 0.0 {
                    continue;
                }
                for ix in i0..=(i1 as usize).min(self.nx - 1) {
                    map[iy * self.nx + ix] = value;
                }
            }
        }
    }

    /// Mark the cells closer than `radius` to a shape. A cell reached by two different owners is
    /// closed to everyone.
    fn stamp<F: Fn(Pt) -> f64>(&self, map: &mut [u16], bb: Aabb, radius: f64, owner: u16, f: F) {
        let bb = bb.grow(radius);
        let cl = |v: f64, n: usize| (v.max(0.0) as usize).min(n - 1);
        let ix0 = cl(((bb.lo.x - self.x0) / self.g).floor(), self.nx);
        let ix1 = cl(((bb.hi.x - self.x0) / self.g).ceil(), self.nx);
        let iy0 = cl(((bb.lo.y - self.y0) / self.g).floor(), self.ny);
        let iy1 = cl(((bb.hi.y - self.y0) / self.g).ceil(), self.ny);
        for iy in iy0..=iy1 {
            for ix in ix0..=ix1 {
                let p = Pt::new(self.x0 + ix as f64 * self.g, self.y0 + iy as f64 * self.g);
                if f(p) < radius {
                    let c = &mut map[iy * self.nx + ix];
                    *c = if *c == FREE || *c == owner { owner } else { ALL };
                }
            }
        }
    }
}

impl Router {
    pub fn new(b: &Board, params: &RouteParams) -> Router {
        let rules = b.rules.clone();
        let g = params.grid;
        // Margin for the dip a distance can take between two grid points one diagonal step apart.
        let m = |d: f64| (d * d + g * g / 2.0).sqrt();
        // Classes named in a wish to keep apart route on maps of their own.
        let wishing = |name: &str| params.shy > 0.0 && b.apart.iter().any(|w| w.0 == name || w.1 == name);
        let group_names: Vec<String> = std::iter::once("Default".to_string()).chain(b.classes.iter().map(|c| c.name.clone())).collect();
        let size_of = |net: usize| {
            let c = b.class_of(net);
            let grp = if wishing(&c.name) { 1 + group_names.iter().position(|n| *n == c.name).unwrap_or(0) } else { 0 };
            let (fam, own) = match b.among_of(&c.name) {
                Some(own) => (1 + group_names.iter().position(|n| *n == c.name).unwrap_or(0), own),
                None => (0, c.clearance),
            };
            let hc = b.rules.hole_clearance;
            Size { w: c.track_width, cl: c.clearance, vd: c.via_dia, drill: c.via_drill, vk: via_keep(c.via_dia, c.via_drill, hc, c.clearance), hc, grp, fam, own, layers: b.layers_of(net), no_via: b.no_vias(net) }
        };
        let wish = |a: &Size, c: &Size| -> f64 {
            if a.grp == 0 || c.grp == 0 || a.grp == c.grp {
                return 0.0;
            }
            let (x, y) = (&group_names[a.grp - 1], &group_names[c.grp - 1]);
            b.apart.iter().filter(|w| (&w.0 == x && &w.1 == y) || (&w.0 == y && &w.1 == x)).map(|w| w.2).fold(0.0, f64::max)
        };
        // Routing classes: the distinct sizes in use, the default first.
        let mut sizes = vec![size_of(NO_NET)];
        let mut net_k = vec![0usize; b.nets.len()];
        for net in 1..b.nets.len() {
            let sz = size_of(net);
            net_k[net] = sizes.iter().position(|s| *s == sz).unwrap_or_else(|| {
                sizes.push(sz);
                sizes.len() - 1
            });
        }
        // A class with a wide track gets a narrow twin: the default track and via with the class's
        // own clearance. A pad too small for the wide track is left through a neck, which keeps
        // the spacing its class asks for through the twin.
        let mut narrow_of = vec![0usize; sizes.len()];
        for k in 1..narrow_of.len() {
            let twin = Size { cl: sizes[k].cl, vk: via_keep(sizes[0].vd, sizes[0].drill, sizes[0].hc, sizes[k].cl), grp: sizes[k].grp, fam: sizes[k].fam, own: sizes[k].own, layers: sizes[k].layers, no_via: sizes[k].no_via, ..sizes[0] };
            narrow_of[k] = if sizes[k].w <= sizes[0].w {
                k
            } else {
                sizes.iter().position(|s| *s == twin).unwrap_or_else(|| {
                    sizes.push(twin);
                    sizes.len() - 1
                })
            };
        }
        let nk = sizes.len();
        let pair = |a: &Size, c: &Size| a.gap(c);
        let mut rmax: f64 = 0.0;
        for a in &sizes {
            for c in &sizes {
                rmax = rmax.max(m(a.vk / 2.0 + c.vk / 2.0 + pair(a, c))).max(m(a.w / 2.0 + c.w / 2.0 + pair(a, c)));
            }
            rmax = rmax.max(m(a.drill + rules.hole_to_hole));
        }
        for a in &sizes {
            for c in &sizes {
                if wish(a, c) > 0.0 {
                    rmax = rmax.max(a.vk.max(a.w) / 2.0 + c.w / 2.0 + wish(a, c));
                }
            }
        }
        let bw = (rmax / g).ceil() as usize + 2;
        let bb = b.bbox();
        let pads = b.abs_pads();
        // The grid stands on the balls of the board's largest ball field: then the middle of
        // four balls, where a hand sets the via of a dog-bone, is a grid point too (at a pitch
        // of an even number of grid steps), wherever the part lies on the board.
        let (ox, oy) = ball_grid(b, &pads, g, params.fanout_pitch);
        let x0 = ((bb.lo.x - ox) / g).floor() * g + ox - bw as f64 * g;
        let y0 = ((bb.lo.y - oy) / g).floor() * g + oy - bw as f64 * g;
        let nx = ((bb.hi.x - x0) / g).ceil() as usize + 1 + bw;
        let ny = ((bb.hi.y - y0) / g).ceil() as usize + 1 + bw;
        let nl = b.layers.len();
        let plane = nx * ny;
        let grid = Grid { nx, ny, x0, y0, g };
        let mut warnings = Vec::new();

        let roles = roles_for(b, params);

        let mut inpad = vec![FREE; plane * nl];
        for ap in &pads {
            if ap.net != NO_NET && ap.kind != PadKind::NpThru {
                let sh = ap.shape;
                for l in 0..nl {
                    if ap.layers & (1 << l) != 0 {
                        grid.stamp(&mut inpad[l * plane..(l + 1) * plane], sh.aabb(), 1e-9, 1, |p| sh.sdf(p));
                    }
                }
            }
        }

        // Outside of the board, found by flooding from a corner up to the outline.
        let mut outside = vec![false; plane];
        if !b.edges.is_empty() {
            let mut wall = vec![FREE; plane];
            for &(a, c) in &b.edges {
                let mut ebb = Aabb::empty();
                ebb.add(a);
                ebb.add(c);
                grid.stamp(&mut wall, ebb, g * 1.5, ALL, |p| dist_pt_seg(p, a, c));
            }
            let mut stack = vec![0usize];
            outside[0] = true;
            while let Some(c) = stack.pop() {
                let (ix, iy) = (c % nx, c / nx);
                let mut go = |n: usize| {
                    if !outside[n] && wall[n] == FREE {
                        outside[n] = true;
                        stack.push(n);
                    }
                };
                if ix > 0 {
                    go(c - 1);
                }
                if ix + 1 < nx {
                    go(c + 1);
                }
                if iy > 0 {
                    go(c - nx);
                }
                if iy + 1 < ny {
                    go(c + nx);
                }
            }
            let cell_of = |p: Pt| {
                let ix = (((p.x - x0) / g).round().max(0.0) as usize).min(nx - 1);
                let iy = (((p.y - y0) / g).round().max(0.0) as usize).min(ny - 1);
                iy * nx + ix
            };
            // Parts that wait beside the board are outside it, and say nothing of the outline.
            let waiting = b.waiting();
            let net_pads = pads.iter().filter(|p| p.net != NO_NET && !waiting[p.part]).count();
            let out_pads = pads.iter().filter(|p| p.net != NO_NET && !waiting[p.part] && outside[cell_of(p.shape.c)]).count();
            if out_pads * 2 > net_pads {
                warnings.push("board outline is not closed: routing without an outline".into());
                outside.iter_mut().for_each(|o| *o = false);
            }
        }

        // Via maps per class: per layer where vias may be blind or buried, else one for all.
        let vl = if params.blind { nl } else { 1 };
        // The holes the fab makes: as asked, else its 1+N+1 on its build-up for the layer count.
        let hdi: Option<crate::hdi::Structure> = if !params.blind {
            None
        } else if let Some(h) = params.vias.clone().filter(|h| h.nl == nl) {
            Some(h)
        } else {
            // The fab's usual build-up if it takes laser holes, else the first that does.
            let made = crate::maker::Maker::load("jlcpcb").ok().and_then(|m| {
                let lim = crate::hdi::Limits::of(&m)?;
                let spec = params.vias_spec.as_str();
                let usual = crate::hdi::Structure::parse(spec, nl, m.stackup(nl).as_ref(), &lim);
                Some(usual.or_else(|e| crate::hdi::stackups_for(&m, nl, spec).into_iter().next().map(|(_, s)| s).ok_or(e)))
            });
            match made {
                Some(Ok(h)) => Some(h),
                Some(Err(e)) => {
                    warnings.push(format!("blind vias: {e}; any hole between any two layers is used, which no fab builds as it is"));
                    Some(crate::hdi::Structure::free(nl))
                }
                None => Some(crate::hdi::Structure::free(nl)),
            }
        };
        let cov = cover_table(nl, hdi.as_ref());
        let cov_holes = cover_holes(nl, &cov, hdi.as_ref());
        let laser_edge_cells: Vec<bool> = match hdi.as_ref().filter(|h| h.laser_edge > 0.0 && !cov_holes.is_empty()) {
            Some(h) => {
                let mg = |d: f64| (d * d + g * g / 2.0).sqrt();
                let mut m = vec![FREE; plane];
                let lvd = h.drills.iter().filter(|d| d.kind == crate::hdi::Kind::Laser).map(|d| d.dia).fold(0.0, f64::max);
                for &(a, c) in &b.edges {
                    let mut ebb = Aabb::empty();
                    ebb.add(a);
                    ebb.add(c);
                    grid.stamp(&mut m, ebb, mg(h.laser_edge + lvd / 2.0), ALL, |p| dist_pt_seg(p, a, c));
                }
                m.into_iter().map(|v| v != FREE).collect()
            }
            None => Vec::new(),
        };
        let laser_dia = hdi.as_ref().map(|h| h.drills.iter().filter(|d| d.kind == crate::hdi::Kind::Laser).map(|d| d.dia).fold(0.0, f64::max)).unwrap_or(0.0);
        // A laser hole larger than the board's via (a deep prepreg wants a wide hole, GitHub #16):
        // every via is planned at the laser hole's size, so that the room kept round one is the
        // room the largest hole that may stand there needs. A smaller one gets its own map below.
        if laser_dia > 0.0 && !cov_holes.is_empty() {
            for sz in sizes.iter_mut() {
                sz.vd = sz.vd.max(laser_dia);
                sz.vk = sz.vk.max(sz.vd);
            }
        }
        let keepouts = b.abs_keepouts();
        let mut hard_t: Vec<Vec<u16>> = Vec::new();
        let mut hard_v: Vec<Vec<u16>> = Vec::new();
        // The heat pads of chips: a via that stands wholly in one is open to its net.
        let heat: Vec<&AbsPad> = pads.iter().filter(|p| b.heat_pad(p.part, p.pad)).collect();
        for sz in &sizes {
            let (w, vd, vk) = (sz.w, sz.vd, sz.vk);
            let mut ht = vec![FREE; plane * nl];
            let mut hv = vec![FREE; plane * vl];
            for ap in &pads {
                let hole = ap.kind == PadKind::NpThru;
                let owner = if ap.net == NO_NET || hole || ap.net >= ALL as usize { ALL } else { ap.net as u16 };
                let cl = ap.keep(rules.hole_clearance, sz.gap(&size_of(ap.net)));
                let sh = ap.shape;
                let bbx = sh.aabb();
                for l in 0..nl {
                    if ap.layers & (1 << l) != 0 {
                        grid.stamp(&mut ht[l * plane..(l + 1) * plane], bbx, m(cl + w / 2.0), owner, |p| sh.sdf(p));
                    }
                }
                // No via on top of a pad, the net's own pads included, nor close beside a surface
                // pad, where the pad's paste would run into it. A buried via passes under it. A
                // chip's heat pad takes vias of its net, wholly inside it, clear of the holes it may have.
                let hot: Vec<RBox> = heat.iter().filter(|h| ap.kind == PadKind::Smd && h.part == ap.part && h.net == ap.net && h.layers & ap.layers != 0).map(|h| h.shape).collect();
                let near = if ap.kind == PadKind::Smd { crate::drc::via_pad_gap(b, ap.layers) } else { 0.0 };
                for vi in (0..vl).filter(|&vi| vl == 1 || ap.kind != PadKind::Smd || ap.layers & (1 << vi) != 0) {
                    let map = &mut hv[vi * plane..(vi + 1) * plane];
                    grid.stamp(map, bbx, m(cl + vk / 2.0), owner, |p| sh.sdf(p));
                    grid.stamp(map, bbx, m(vd / 2.0 + near), ALL, |p| if hot.iter().any(|h| h.sdf(p) <= -vd / 2.0) { f64::INFINITY } else { sh.sdf(p) });
                    // Hole to hole, the net's own drilled pads included.
                    if ap.kind != PadKind::Smd && ap.drill > 0.0 {
                        let mut at = Aabb::empty();
                        at.add(sh.c);
                        grid.stamp(map, at, m(ap.drill / 2.0 + sz.drill / 2.0 + rules.hole_to_hole), ALL, |p| p.dist(sh.c));
                    }
                }
            }
            let mut edge_t = vec![FREE; plane];
            let mut edge_v = vec![FREE; plane];
            for &(a, c) in &b.edges {
                let mut ebb = Aabb::empty();
                ebb.add(a);
                ebb.add(c);
                grid.stamp(&mut edge_t, ebb, m(rules.edge_clearance + w / 2.0), ALL, |p| dist_pt_seg(p, a, c));
                grid.stamp(&mut edge_v, ebb, m(rules.edge_clearance + vd / 2.0), ALL, |p| dist_pt_seg(p, a, c));
            }
            // Keep-out areas: no track centre line where the track would reach in, no via likewise.
            let mut keep_t = vec![FREE; plane * nl];
            for k in &keepouts {
                let mut kbb = Aabb::empty();
                for p in &k.poly {
                    kbb.add(*p);
                }
                if k.no_tracks {
                    for l in 0..nl {
                        if k.layers & (1 << l) != 0 {
                            grid.stamp(&mut keep_t[l * plane..(l + 1) * plane], kbb, m(w / 2.0), ALL, |p| poly_sdf(p, &k.poly));
                        }
                    }
                }
                if k.no_vias {
                    grid.stamp(&mut edge_v, kbb, m(vd / 2.0), ALL, |p| poly_sdf(p, &k.poly));
                }
            }
            // A pad at the board edge, or in an area that keeps tracks out, stays reachable inside
            // its own copper when it has no place where a track's end is clear of them. One that
            // has such a place is entered there (GitHub #31).
            let mut at_edge = vec![false; plane * nl];
            for ap in pads.iter().filter(|ap| ap.net != NO_NET && ap.kind != PadKind::NpThru) {
                let sh = ap.shape;
                let bbx = sh.aabb();
                let ix0 = ((bbx.lo.x - x0) / g).floor().max(0.0) as usize;
                let ix1 = (((bbx.hi.x - x0) / g).ceil() as usize).min(nx - 1);
                let iy0 = ((bbx.lo.y - y0) / g).floor().max(0.0) as usize;
                let iy1 = (((bbx.hi.y - y0) / g).ceil() as usize).min(ny - 1);
                for l in (0..nl).filter(|l| ap.layers & (1 << l) != 0) {
                    let closed = |c: usize| edge_t[c] != FREE || outside[c] || keep_t[l * plane + c] != FREE;
                    let cells = || (iy0..=iy1).flat_map(|iy| (ix0..=ix1).map(move |ix| (iy * nx + ix, Pt::new(x0 + ix as f64 * g, y0 + iy as f64 * g))));
                    // A pad narrower than the track is left through a neck as wide as the pad:
                    // that is the end that must find room, not the class's track.
                    let end_w = w.min(2.0 * sh.hx.min(sh.hy));
                    let clear = cells().any(|(c, p)| !closed(c) && sh.sdf(p) <= -end_w / 2.0 + 1e-9);
                    if !clear {
                        for (c, p) in cells() {
                            if sh.sdf(p) <= 1e-9 {
                                at_edge[l * plane + c] = true;
                            }
                        }
                    }
                }
            }
            for iy in 0..ny {
                for ix in 0..nx {
                    let c = iy * nx + ix;
                    // A closed band around the grid, so that searches and stamps need no bounds checks.
                    let band = ix < bw || iy < bw || ix >= nx - bw || iy >= ny - bw;
                    if band || edge_v[c] != FREE || outside[c] || sz.no_via {
                        for vi in 0..vl {
                            hv[vi * plane + c] = ALL;
                        }
                    }
                    for l in 0..nl {
                        let n = l * plane + c;
                        // A layer the class keeps its tracks off is closed, its own pads there too.
                        if band || roles[l] == LayerRole::Plane || sz.layers & (1 << l) == 0 || ((edge_t[c] != FREE || outside[c] || keep_t[n] != FREE) && !at_edge[n]) {
                            ht[n] = ALL;
                        }
                    }
                }
            }
            hard_t.push(ht);
            hard_v.push(hv);
        }

        // Copper that stays from an earlier routing or is locked, and where it ends: a pad of a
        // plane net with such an end on it has its connection already.
        let mut kept_ends: HashMap<usize, Vec<(Pt, u32)>> = HashMap::new();
        for t in b.tracks.iter().filter(|t| (params.keep || t.locked) && t.layer < nl && t.net < ALL as usize && t.net != NO_NET) {
            stamp_kept_track(&grid, &mut hard_t, &mut hard_v, &sizes, plane, (t.net as u16, size_of(t.net), t.width, t.layer), (t.a, t.b));
            // A neck (narrower than its class) is taken on at the class's width from its end off
            // the pad: that end holds room for the wider track, so that no other net comes as close
            // as the neck alone would let it.
            let cw = size_of(t.net).w;
            if t.width < cw - 1e-6 {
                for p in [t.a, t.b] {
                    if !pads.iter().any(|ap| ap.net == t.net && ap.layers & (1 << t.layer) != 0 && ap.shape.sdf(p) <= 1e-6) {
                        stamp_kept_track(&grid, &mut hard_t, &mut hard_v, &sizes, plane, (t.net as u16, size_of(t.net), cw, t.layer), (p, p));
                    }
                }
            }
            kept_ends.entry(t.net).or_default().extend([(t.a, 1u32 << t.layer), (t.b, 1u32 << t.layer)]);
        }
        for v in b.vias.iter().filter(|v| (params.keep || v.locked) && v.net < ALL as usize && v.net != NO_NET) {
            stamp_kept_via(&grid, &mut hard_t, &mut hard_v, &sizes, plane, (v.net as u16, size_of(v.net), v.dia, v.drill), v.pos, v.span.unwrap_or((0, nl - 1)), rules.hole_to_hole);
            kept_ends.entry(v.net).or_default().push((v.pos, v.layer_mask(nl)));
        }

        // Nets and the cells where a track may end on each pad.
        let allowed = |h: u16, net: usize| h == FREE || h as usize == net;
        let mut by_net = pads_by_net(b, &pads);
        // A net numbered past what a grid point can name as its owner is not routed.
        by_net.iter_mut().skip(ALL as usize).for_each(Vec::clear);
        let plane_mask = plane_mask_of(&roles);
        // Whose copper each plane layer has at each grid point: the zones as drawn, the higher
        // priority on top, nothing where pouring is forbidden. A via of a net meets its plane
        // only where the plane is; a little inside the outline, so that the whole via lands on it.
        // Zones of one net that overlap on a plane layer are one piece of copper; the maps hold
        // the piece (its number plus one), since two pieces of a net are not connected by being
        // of the same net.
        let nz = b.zones.len().min(ALL as usize - 1);
        let mut piece: Vec<usize> = (0..nz).collect();
        for a in 0..nz {
            for c in a + 1..nz {
                let (za, zc) = (&b.zones[a], &b.zones[c]);
                let inside = |x: &Zone, y: &Zone| x.polys.iter().flatten().any(|p| y.polys.iter().any(|poly| point_in_poly(*p, poly)));
                if za.net == zc.net && za.layers & zc.layers & plane_mask != 0 && (inside(za, zc) || inside(zc, za)) {
                    let (mut ra, mut rc) = (a, c);
                    while piece[ra] != ra {
                        ra = piece[ra];
                    }
                    while piece[rc] != rc {
                        rc = piece[rc];
                    }
                    piece[ra.max(rc)] = ra.min(rc);
                }
            }
        }
        for z in 0..nz {
            let mut r = z;
            while piece[r] != r {
                r = piece[r];
            }
            piece[z] = r;
        }
        let piece_net: Vec<u16> = (0..nz).map(|z| b.zones[z].net.min(ALL as usize) as u16).collect();
        let mut plane_owner: Vec<Vec<u16>> = Vec::new();
        for l in (0..nl).filter(|l| plane_mask & (1 << l) != 0) {
            let mut own = vec![FREE; plane];
            let mut order: Vec<usize> = (0..nz).filter(|&z| b.zones[z].layers & (1 << l) != 0 && b.zones[z].net < ALL as usize).collect();
            order.sort_by(|&a, &c| b.zones[a].priority.cmp(&b.zones[c].priority).then(b.zones[c].area.total_cmp(&b.zones[a].area)));
            for z in order {
                for poly in &b.zones[z].polys {
                    grid.fill(&mut own, poly, piece[z] as u16 + 1);
                }
            }
            for ko in keepouts.iter().filter(|k| k.no_pour && k.layers & (1 << l) != 0) {
                grid.fill(&mut own, &ko.poly, FREE);
            }
            let inset = ((sizes[0].vd / 2.0 + rules.clearance) / g).ceil() as usize;
            let mut safe = vec![FREE; plane];
            for iy in inset..ny.saturating_sub(inset) {
                for ix in inset..nx.saturating_sub(inset) {
                    let c = iy * nx + ix;
                    let o = own[c];
                    if o != FREE && own[c - inset] == o && own[c + inset] == o && own[c - inset * nx] == o && own[c + inset * nx] == o {
                        safe[c] = o;
                    }
                }
            }
            plane_owner.push(safe);
        }
        // A net named a plane net by hand, without a zone, is taken at its word everywhere.
        let plane_anywhere: Vec<u16> = params.plane_nets.iter().filter(|&&n| b.plane_layers(n) & plane_mask == 0).map(|&n| n as u16).collect();
        let on_plane = |net: usize, p: Pt| -> bool {
            if plane_anywhere.contains(&(net as u16)) {
                return true;
            }
            let (ix, iy) = (((p.x - x0) / g).round(), ((p.y - y0) / g).round());
            if ix < 0.0 || iy < 0.0 || ix as usize >= nx || iy as usize >= ny {
                return false;
            }
            plane_owner.iter().any(|own| {
                let o = own[iy as usize * nx + ix as usize];
                o != FREE && piece_net[o as usize - 1] == net as u16
            })
        };
        let no_point = |pi: usize, net: usize| {
            let part = &b.parts[pads[pi].part];
            format!("pad {}.{} ({}) has no free grid point: use a finer grid or a narrower track", part.refdes, part.pads[pads[pi].pad].name, b.net_name(net))
        };
        let pour = (!params.in_pieces.is_empty()).then(|| crate::torn::Pour::of(b, b.plane_layer_mask()));
        let mut nets: Vec<NetState> = Vec::new();
        let mut no_cell: Vec<(usize, usize)> = Vec::new(); // (net state, term)
        for (net, list) in by_net.iter().enumerate() {
            if left_alone(params, net) {
                continue;
            }
            let is_plane = carried_by_plane(b, params, plane_mask, net);
            let term_cells = |k: usize| -> Vec<(usize, Vec<u32>)> {
                let w = sizes[k].w;
                let mut out = Vec::new();
                for &pi in list {
                    let ap = &pads[pi];
                    let sh = ap.shape;
                    let bbx = sh.aabb();
                    let mut cells = Vec::new();
                    let ix0 = ((bbx.lo.x - x0) / g).floor().max(0.0) as usize;
                    let ix1 = (((bbx.hi.x - x0) / g).ceil() as usize).min(nx - 1);
                    let iy0 = ((bbx.lo.y - y0) / g).floor().max(0.0) as usize;
                    let iy1 = (((bbx.hi.y - y0) / g).ceil() as usize).min(ny - 1);
                    for l in 0..nl {
                        if ap.layers & (1 << l) == 0 {
                            continue;
                        }
                        for iy in iy0..=iy1 {
                            for ix in ix0..=ix1 {
                                let p = Pt::new(x0 + ix as f64 * g, y0 + iy as f64 * g);
                                let n = l * plane + iy * nx + ix;
                                // Inside the pad by half a track: the track end stays within the pad copper.
                                if sh.sdf(p) <= -w / 2.0 + 1e-9 && allowed(hard_t[k][n], net) {
                                    cells.push(n as u32);
                                }
                            }
                        }
                    }
                    if cells.is_empty() && 2.0 * sh.hx.min(sh.hy) + 1e-6 >= w {
                        // A pad as wide as the track but between grid lines: the nearest grid point.
                        // A pad narrower than the track gets none here: a track wider than the pad
                        // would end on it. It is left through a neck below.
                        let ix = (((sh.c.x - x0) / g).round().max(0.0) as usize).min(nx - 1);
                        let iy = (((sh.c.y - y0) / g).round().max(0.0) as usize).min(ny - 1);
                        for l in 0..nl {
                            let n = l * plane + iy * nx + ix;
                            if ap.layers & (1 << l) != 0 && allowed(hard_t[k][n], net) {
                                cells.push(n as u32);
                            }
                        }
                    }
                    out.push((pi, cells));
                }
                out
            };
            // A wide class keeps its width even where a pad is too small for it: such a pad is
            // entered below through a neck as wide as the pad, and only there is the net narrow.
            let k = net_k[net];
            let tc = term_cells(k);
            let mut terms: Vec<Term> = Vec::new();
            for (pi, cells) in tc {
                // The plane reaches a through-hole pad that stands in it: it needs no via.
                let ap = &pads[pi];
                let kept = is_plane && kept_ends.get(&net).is_some_and(|ends| ends.iter().any(|&(p, layers)| layers & ap.layers != 0 && ap.shape.sdf(p) <= 1e-6));
                let stands = kept || (is_plane && (ap.kind == PadKind::Thru || ap.layers & plane_mask != 0) && on_plane(net, ap.shape.c));
                terms.push(Term { center: ap.shape.c, pad_cells: cells.len(), cells, pad: pi, fan: None, entry: false, neck: None, elbows: HashMap::new(), on_plane: stands, anchors: None, shape: ap.shape, island: false });
            }
            // Copper of the net that stays joins the pads it touches into one terminal, and is part
            // of it: a track may start anywhere on it. Only the islands are then joined, and the
            // copper there is is built on, not laid a second time.
            let pour = pour.as_ref().filter(|_| params.in_pieces.contains(&net));
            if !is_plane && (kept_ends.contains_key(&net) || pour.is_some() || (params.keep && b.zones.iter().any(|z| z.net == net && !z.fills.is_empty()))) {
                terms = join_kept(terms, b, net, params.keep, pour, &pads, |n| allowed(hard_t[k][n as usize], net), (x0, y0, g, nx, ny, nl, plane));
                if terms.len() < 2 {
                    continue;
                }
            }
            // Pads without a grid point. In a net that is routed they get one more chance below.
            let bare = (0..terms.len()).filter(|&ti| terms[ti].cells.is_empty() && !terms[ti].on_plane);
            if (is_plane && terms.is_empty()) || (!is_plane && terms.len() < 2) {
                warnings.extend(bare.map(|ti| no_point(terms[ti].pad, net)));
                continue;
            }
            no_cell.extend(bare.map(|ti| (nets.len(), ti)));
            let centers: Vec<Pt> = terms.iter().map(|t| t.center).collect();
            nets.push(NetState {
                net,
                k,
                plane: is_plane,
                len_est: if is_plane { 0.0 } else { mst_length(&centers, false) },
                terms,
                paths: Vec::new(),
                claims_t: vec![Vec::new(); nk],
                claims_v: vec![Vec::new(); nk],
                claims_w: vec![Vec::new(); nk],
                missing: 0,
            });
        }

        // Ways into small pads. A pad without a grid point of its own (narrower than the track
        // needs, or its nearest point too close to a neighbour by the margin alone) is entered
        // through a short stub from its middle to a grid point next to it. That point obeys the
        // usual rule, so a track goes on from it as from any other. The stub runs between grid
        // points, where the margin is of no use, and is checked against the exact shapes instead:
        // other nets' pads, keep-outs, the board edge and the stubs made before it. From here on
        // it is fixed copper of its net, like the pad. Of grid points next to each other only the
        // nearest gets a stub, since the others are a step away from it. Points apart from each
        // other are different ways out: each gets its stub, and the search takes its pick.
        let reach = 1.5 * g;
        let cell_pos = |c: usize| Pt::new(x0 + (c % nx) as f64 * g, y0 + (c / nx) as f64 * g);
        let mut stubs: Vec<(usize, usize, usize, Pt, Pt, f64)> = Vec::new(); // (net, class, layer, pad end, grid end, width)
        let mut sharp: HashMap<u32, u8> = HashMap::new();
        let mut entered: Vec<(usize, usize)> = Vec::new();
        let waiting: Vec<(usize, Pt)> = no_cell.iter().map(|&(ni, ti)| (nets[ni].net, pads[nets[ni].terms[ti].pad].shape.c)).collect();
        for (wi, &(ni, ti)) in no_cell.iter().enumerate() {
            let (net, k) = (nets[ni].net, nets[ni].k);
            // Of two ways out as short as each other, the one further from the pads of other nets
            // still to get theirs: a neck that turns aside past the end of its pad turns away from
            // the neighbour that has yet to leave its own.
            let crowd = |e: Pt| waiting[wi + 1..].iter().filter(|w| w.0 != net).map(|w| w.1.dist(e)).fold(f64::INFINITY, f64::min);
            let ap = &pads[nets[ni].terms[ti].pad];
            let (sh, a) = (ap.shape, ap.shape.c);
            let mut found: Vec<u32> = Vec::new();
            let mut elbows: HashMap<u32, Pt> = HashMap::new();
            // First a stub at the class's width. A wide class whose stub finds no room leaves the
            // pad through a neck instead: a stub as wide as the pad's narrow side (never narrower
            // than the default track), long enough that a track at the class's width may start at
            // its far end. Only the neck is narrow; it keeps the class's clearances (its twin's).
            // A pad narrower than the class's track goes straight to the neck, whatever the class:
            // the default class too, which has no narrower twin (its neck keeps its own clearances).
            let twin = narrow_of[k];
            let pad_w = 2.0 * sh.hx.min(sh.hy);
            let thin = pad_w < sizes[k].w - 1e-6;
            // Where a stub at the pad's width finds no room either (a fine pitch: a pad of 0.22 mm
            // at 0.4 mm under a track of 0.2 and a clearance of 0.2 leaves 0.19 to the next pad),
            // narrower necks, down to MIN_NECK: as a hand thins the track at the pin.
            let mut neck = None;
            let first = if twin != k { pad_w.clamp(sizes[twin].w, sizes[k].w) } else { pad_w.min(sizes[k].w).max(MIN_NECK) };
            let mut tries: Vec<(usize, usize, f64, f64)> = Vec::new(); // (0: the class's width, 1: a neck; class, reach, width)
            if !thin {
                tries.push((0, k, reach, sizes[k].w));
            }
            for f in [1.0, 0.8, 0.6, 0.5] {
                let sw = (first * f).max(MIN_NECK);
                let narrower = sw < sizes[k].w - 1e-6 || (thin && f == 1.0);
                if narrower && !tries.iter().any(|t| (t.3 - sw).abs() < 1e-6) {
                    tries.push((1, if twin != k { twin } else { k }, reach + 2.0 * sizes[k].w, sw));
                }
            }
            for (i, sk, reach, sw) in tries {
                if !found.is_empty() {
                    continue;
                }
                if i == 1 {
                    neck = Some(sw);
                }
                let sz = sizes[sk];
                let half = sw / 2.0;
                let bbx = sh.aabb().grow(reach);
                let ix0 = ((bbx.lo.x - x0) / g).floor().max(0.0) as usize;
                let ix1 = (((bbx.hi.x - x0) / g).ceil() as usize).min(nx - 1);
                let iy0 = ((bbx.lo.y - y0) / g).floor().max(0.0) as usize;
                let iy1 = (((bbx.hi.y - y0) / g).ceil() as usize).min(ny - 1);
                for l in (0..nl).filter(|l| ap.layers & (1 << l) != 0) {
                    let mut cand: Vec<(f64, usize)> = Vec::new(); // (length of the stub, grid point)
                    for iy in iy0..=iy1 {
                        for ix in ix0..=ix1 {
                            let c = iy * nx + ix;
                            // A neck of a pad narrower than the track ends off the pad: the track
                            // that goes on from it is not to lie on the pad.
                            let d = sh.sdf(cell_pos(c));
                            if d <= reach && (i == 0 || !thin || d > 1e-6) && allowed(hard_t[k][l * plane + c], net) {
                                cand.push((cell_pos(c).dist(a), c));
                            }
                        }
                    }
                    let key = |&(len, c): &(f64, usize)| ((len * 1e6).round() as i64, -(crowd(cell_pos(c)) * 1e6).round() as i64, c);
                    cand.sort_by_key(key);
                    let mut served: Vec<usize> = Vec::new();
                    for &(_, c) in &cand {
                        if served.contains(&c) {
                            continue;
                        }
                        let e = cell_pos(c);
                        // A neck leaves a long pad along its length: straight out past its end, and
                        // only there aside to the grid point, so that it never runs slanting past the
                        // pad next to it.
                        let elbow = if i == 1 { elbow_of(&sh, e) } else { None };
                        let segs: Vec<(Pt, Pt)> = match elbow {
                            Some(k) => vec![(a, k), (k, e)],
                            None => vec![(a, e)],
                        };
                        let clear = |p: Pt, q: Pt| -> bool {
                            let len = p.dist(q);
                            // A shape far from one end of the stub is far from all of it.
                            let clear_of_pads = pads.iter().filter(|o| o.net != net && o.layers & (1 << l) != 0).all(|o| {
                                let cl = o.keep(rules.hole_clearance, sz.gap(&size_of(o.net)));
                                o.shape.sdf(p) > len + half + cl || o.shape.dist_seg(p, q) - half >= cl - 1e-9
                            });
                            let clear_of_keepouts = keepouts.iter().filter(|ko| ko.no_tracks && ko.layers & (1 << l) != 0).all(|ko| {
                                let n = ko.poly.len();
                                !point_in_poly(p, &ko.poly) && !point_in_poly(q, &ko.poly) && (0..n).all(|i| dist_seg_seg(p, q, ko.poly[i], ko.poly[(i + 1) % n]) >= half)
                            });
                            let clear_of_edge = b.edges.iter().all(|&(e0, e1)| dist_seg_seg(p, q, e0, e1) - half >= rules.edge_clearance - 1e-9);
                            // Copper that stays (locked or kept from before) is in the maps only at its
                            // grid points; the stub between them is checked against its exact shape.
                            let clear_of_kept = b.tracks.iter().filter(|t| (params.keep || t.locked) && t.net != net && t.layer == l && t.net != NO_NET).all(|t| dist_seg_seg(p, q, t.a, t.b) - half - t.width / 2.0 >= sz.gap(&size_of(t.net)) - 1e-9)
                                && b.vias.iter().filter(|v| (params.keep || v.locked) && v.net != net && v.net != NO_NET && v.layer_mask(nl) & (1 << l) != 0).all(|v| dist_pt_seg(v.pos, p, q) - half - v.dia / 2.0 >= sz.gap(&size_of(v.net)) - 1e-9);
                            let clear_of_stubs = stubs.iter().all(|&(n2, k2, l2, s0, s1, w2)| n2 == net || l2 != l || dist_seg_seg(p, q, s0, s1) >= half + w2 / 2.0 + pair(&sz, &sizes[k2]) - 1e-9);
                            // The stub may not close a grid point where a track of another net ends on
                            // its pad: such a point is a place to start from whatever the maps say.
                            let spares_ends = nets.iter().filter(|o| o.net != net).all(|o| {
                                let r = m(half + sizes[o.k].w / 2.0 + pair(&sz, &sizes[o.k]));
                                o.terms.iter().all(|t| {
                                    pads[t.pad].shape.sdf(p) > len + r + reach + g || t.cells.iter().all(|&n| n as usize / plane != l || dist_pt_seg(cell_pos(n as usize % plane), p, q) >= r)
                                })
                            });
                            clear_of_pads && clear_of_keepouts && clear_of_edge && clear_of_stubs && clear_of_kept && spares_ends
                        };
                        if !segs.iter().all(|&(p, q)| clear(p, q)) {
                            continue;
                        }
                        // Everything that hangs together with this point is served by its stub.
                        let mut stack = vec![c];
                        served.push(c);
                        while let Some(s) = stack.pop() {
                            for &(_, q) in &cand {
                                let next = (q % nx).abs_diff(s % nx) <= 1 && (q / nx).abs_diff(s / nx) <= 1;
                                if next && !served.contains(&q) {
                                    served.push(q);
                                    stack.push(q);
                                }
                            }
                        }
                        for &(p, q) in &segs {
                            stamp_track(&grid, &mut hard_t, &mut hard_v, &sizes, plane, (sk, net as u16, l, sw), (p, q));
                            stubs.push((net, sk, l, p, q, sw));
                        }
                        // A neck's far end is where a track at the class's width starts: it holds
                        // room for that track, so that no other net comes as close as the neck
                        // alone would let it (PCB-462).
                        if i == 1 && sw < sizes[k].w - 1e-6 {
                            stamp_track(&grid, &mut hard_t, &mut hard_v, &sizes, plane, (k, net as u16, l, sizes[k].w), (e, e));
                            stubs.push((net, k, l, e, e, sizes[k].w));
                        }
                        found.push((l * plane + c) as u32);
                        if let Some(k) = elbow {
                            elbows.insert((l * plane + c) as u32, k);
                        }
                        // A track that leaves the point back towards the pad would meet the stub at
                        // an acute angle, and here no pad copper covers the corner.
                        sharp.insert((l * plane + c) as u32, acute_dirs(segs[segs.len() - 1].0 - e));
                    }
                }
            }
            if found.is_empty() {
                warnings.push(no_point(nets[ni].terms[ti].pad, net));
                continue;
            }
            let term = &mut nets[ni].terms[ti];
            term.pad_cells = found.len();
            term.cells = found;
            term.entry = true;
            term.neck = neck;
            term.elbows = elbows;
            entered.push((ni, ti));
        }

        // Escapes for dense parts. Each pin goes straight out (or in, under the part) to a via;
        // neighbours take turns between a near and a far row, so that no via sits in the way of
        // the pin next to it. An escape is fixed copper from here on, like a pad.
        let mut fans = 0;
        let mut in_pad = 0;
        let mut placed_in_pad: Vec<(Pt, f64, f64, usize, u32)> = Vec::new();
        // Why a pad named for a via in the pad got none; a name not in here at the end was never
        // looked at (its part is not fanned out).
        let mut named_fate: HashMap<String, Option<String>> = HashMap::new();
        let mut in_pad_named: Vec<(usize, usize, String)> = Vec::new();
        let mut fdir = vec![0u8; plane * nl];
        let base = (hard_t.clone(), hard_v.clone());
        let plane_layer: Vec<usize> = (0..nl).filter(|l| plane_mask & (1 << l) != 0).collect();
        // How deep the escape via of a pad on `layer` goes, at grid point `c`: through the board,
        // unless vias may be blind. Then a plane net's via goes down to the nearest layer where
        // its plane is, and a signal's to the `depth`-th signal layer below the pad, so that the
        // vias of the next ring in stand clear of the layers this one escapes on.
        let plane_net_set: std::collections::HashSet<usize> = nets.iter().filter(|n| n.plane).map(|n| n.net).collect();
        let is_plane_net = |n: usize| plane_net_set.contains(&n);
        let fan_span = |layer: usize, net: usize, depth: usize, c: usize| -> (usize, usize) {
            if !params.blind {
                return (0, nl - 1);
            }
            let order: Vec<usize> = if layer + 1 < nl { (layer + 1..nl).collect() } else { (0..layer).rev().collect() };
            let mut seen = 0;
            let end = order
                .iter()
                .copied()
                .find(|&l| {
                    if let Some(pi) = plane_layer.iter().position(|&p| p == l) {
                        let o = plane_owner[pi][c];
                        is_plane_net(net) && (plane_anywhere.contains(&(net as u16)) || (o != FREE && piece_net[o as usize - 1] == net as u16))
                    } else if is_plane_net(net) {
                        false
                    } else {
                        seen += 1;
                        seen >= depth
                    }
                })
                .unwrap_or(*order.last().unwrap_or(&layer));
            cov[layer * nl + end]
        };
        if params.fanout_pitch > 0.0 && roles.iter().filter(|r| **r != LayerRole::Plane).count() > 1 {
            let mut term_of: HashMap<usize, (usize, usize)> = HashMap::new();
            for (ni, ns) in nets.iter().enumerate() {
                for (ti, t) in ns.terms.iter().enumerate().filter(|(_, t)| !t.island) {
                    term_of.insert(t.pad, (ni, ti));
                }
            }
            let allowed = |h: u16, net: usize| h == FREE || h as usize == net;
            for (part_i, part) in b.parts.iter().enumerate() {
                let mine: Vec<usize> = (0..pads.len()).filter(|&i| pads[i].part == part_i && pads[i].kind == PadKind::Smd && pads[i].net != NO_NET).collect();
                if mine.len() < 8 {
                    continue;
                }
                let mut pitch = f64::INFINITY;
                for (a, &i) in mine.iter().enumerate() {
                    for &j in &mine[a + 1..] {
                        pitch = pitch.min(pads[i].shape.c.dist(pads[j].shape.c));
                    }
                }
                if !crate::link::fans_out(pitch, params.fanout_pitch) {
                    continue;
                }
                let pad_name = |i: usize| format!("{}.{}", part.refdes, part.pads[pads[i].pad].name);
                // Which side of the part each pad is on, in the part's own frame.
                let mut ext = Aabb::empty();
                for &i in &mine {
                    ext.add(part.pads[pads[i].pad].pos);
                }
                let (mid, hw, hh) = (ext.center(), (ext.w() / 2.0).max(1e-6), (ext.h() / 2.0).max(1e-6));
                // Balls so close that neither a track passes between two of them nor a via stands
                // between four: the ones inside the outer ring are reached only through a via in
                // the pad, which the fab fills and caps.
                // A pad as large as the pitch, such as a thermal pad in the middle, is no ball.
                let ball = |i: usize| 2.0 * pads[i].shape.hx.max(pads[i].shape.hy) < pitch;
                let inner = |i: usize| {
                    let l = part.pads[pads[i].pad].pos - mid;
                    ball(i) && l.x.abs() < hw - pitch / 4.0 && l.y.abs() < hh - pitch / 4.0
                };
                let boxed = mine.iter().any(|&i| inner(i)) && {
                    let pr = mine.iter().filter(|&&i| ball(i)).map(|&i| pads[i].shape.hx.max(pads[i].shape.hy)).fold(0.0, f64::max);
                    let sz = mine.iter().filter_map(|i| term_of.get(i)).map(|&(ni, _)| sizes[nets[ni].k]).fold(sizes[0], |a, c| if c.w + 2.0 * c.cl < a.w + 2.0 * a.cl { c } else { a });
                    pitch - 2.0 * pr < sz.w + 2.0 * sz.cl && pitch * std::f64::consts::FRAC_1_SQRT_2 < pr + sz.cl + sz.vd / 2.0
                };
                // Pads asked for by name (route --learn, --in-pad) get the via in the pad too.
                let wished = |i: usize| !params.in_pad.is_empty() && params.in_pad.iter().any(|w| w.split_once('.').is_some_and(|(r, n)| r == part.refdes && n == part.pads[pads[i].pad].name));
                // A pad in a row of a leadless part: narrower than the pitch across, longer along.
                // Named, it gets its via in the pad towards one end, neighbours by turns towards the
                // one and the other, so that two vias stand apart by more than the pitch.
                let edge = |i: usize| !ball(i) && 2.0 * pads[i].shape.hx.min(pads[i].shape.hy) < pitch;
                let vip = |i: usize| (boxed && inner(i)) || ((ball(i) || edge(i)) && wished(i));
                if boxed || mine.iter().any(|&i| wished(i)) {
                    let sz_vd = |k: usize| sizes[k].vd;
                    // As wide as other nets' copper keeps from it (its hole's clearance).
                    let sz_vk = |k: usize| sizes[k].vk;
                    let sz_cl = |k: usize| sizes[k].cl;
                    let sz_gap = |k: usize, net: usize| sizes[k].gap(&size_of(net));
                    for &i in mine.iter().filter(|&&i| wished(i) && !ball(i) && !edge(i)) {
                        named_fate.insert(pad_name(i), Some(format!("as large as the pitch ({pitch:.2} mm): no ball, it escapes as a pad")));
                    }
                    // The named ones first, then the boxed-in ones.
                    let mut order: Vec<usize> = mine.iter().copied().filter(|&i| vip(i)).collect();
                    order.sort_by_key(|&i| !wished(i));
                    for i in order {
                        let named = wished(i);
                        let mut why = |w: String| {
                            if named {
                                named_fate.insert(pad_name(i), Some(w));
                            }
                        };
                        let Some(&(ni, ti)) = term_of.get(&i) else {
                            // A run that keeps the board (--rest, --link) lays copper only for
                            // the nets it routes: a ball of another net is left as it is.
                            if params.keep && pads[i].net != NO_NET && !params.only_nets.contains(&pads[i].net) {
                                why(format!("its net {} is not routed in this run (it is whole, or not among the nets named): the via is given by the run that routes it", b.net_name(pads[i].net)));
                            } else {
                                why("its net has no other pad to join".into());
                            }
                            continue;
                        };
                        if nets[ni].terms[ti].on_plane {
                            why("it stands on its plane already".into());
                            continue;
                        }
                        if nets[ni].terms[ti].fan.is_some() {
                            continue;
                        }
                        let (net, k) = (nets[ni].net, nets[ni].k);
                        let ap = &pads[i];
                        let layer = (0..nl).find(|l| ap.layers & (1 << l) != 0).unwrap_or(0);
                        // Where in the pad: its middle for a ball; for a pad in a row, towards the
                        // one end or the other by its place in the row.
                        let target = if edge(i) {
                            let s = &ap.shape;
                            let (long, half, short) = if s.hx >= s.hy { (crate::geom::rot(Pt::new(1.0, 0.0), s.rot), s.hx, s.hy) } else { (crate::geom::rot(Pt::new(0.0, 1.0), s.rot), s.hy, s.hx) };
                            let across = Pt::new(-long.y, long.x);
                            let place = ((s.c.x * across.x + s.c.y * across.y) / pitch).round() as i64;
                            let sign = if place.rem_euclid(2) == 0 { 1.0 } else { -1.0 };
                            s.c + long * (sign * (half - short).max(0.0) * 0.75)
                        } else {
                            ap.shape.c
                        };
                        // A via needs no room for a track end: where the class's track is wider
                        // than the ball (a supply), the pad's cells are those of its neck, off the
                        // pad, or none; the grid point nearest the middle inside the pad serves
                        // then (its room is checked below).
                        let in_pad_cell = || -> Option<u32> {
                            let (ix, iy) = (((target.x - x0) / g).round(), ((target.y - y0) / g).round());
                            let mut best: Option<(f64, u32)> = None;
                            for dy in -2..=2i64 {
                                for dx in -2..=2i64 {
                                    let (jx, jy) = (ix as i64 + dx, iy as i64 + dy);
                                    if jx < 0 || jy < 0 || jx as usize >= nx || jy as usize >= ny {
                                        continue;
                                    }
                                    let p = Pt::new(x0 + jx as f64 * g, y0 + jy as f64 * g);
                                    let d = p.dist(target);
                                    if ap.shape.sdf(p) <= 0.0 && best.is_none_or(|(e, _)| d < e) {
                                        best = Some((d, (layer * plane + jy as usize * nx + jx as usize) as u32));
                                    }
                                }
                            }
                            best.map(|b| b.1)
                        };
                        let Some(start) = nets[ni].terms[ti].cells.iter().filter(|&&c| c as usize / plane == layer && ap.shape.sdf(cell_pos(c as usize % plane)) <= 0.0).min_by(|a, c| cell_pos(**a as usize % plane).dist(target).total_cmp(&cell_pos(**c as usize % plane).dist(target))).copied().or_else(in_pad_cell) else {
                            why("no grid point in the pad: a finer --grid gives it one".into());
                            continue;
                        };
                        let v = start as usize % plane;
                        // Rings counted from the outside: the outer one is 0.
                        let lp = part.pads[ap.pad].pos - mid;
                        let ring = ((hw - lp.x.abs()).min(hh - lp.y.abs()) / pitch).round().max(1.0) as usize;
                        let span = fan_span(layer, net, ring, v);
                        let mask = (span.0..=span.1).fold(0u32, |m, l| m | (1 << l));
                        // The map of vias is closed over every pad; this one is placed by hand, kept
                        // clear of the other balls and of the vias already standing. FLUVA lays it
                        // off the grid, in the very middle of a ball: at 0.4 mm with JLCPCB's hole
                        // clearance a via of 0.25/0.15 fits there with 0.01 mm to spare, which the
                        // grid point nearest the middle may lose (GitHub #28).
                        let at = if params.router == RouterKind::Free && !edge(i) { target } else { cell_pos(v) };
                        // A via of the net in the pad already (an earlier run's) is the pad's way
                        // down: another on it would be a hole drilled twice.
                        if b.vias.iter().any(|w| w.net == ap.net && ap.shape.sdf(w.pos) <= 0.0) {
                            if named {
                                named_fate.insert(pad_name(i), None);
                            }
                            continue;
                        }
                        // The via is filled and capped: a pad of its own net beside it has no paste
                        // to lose into it, so only pads of other nets keep their clearance.
                        let pad_short = |j: usize, q: &AbsPad| -> Option<(f64, f64)> {
                            if j == i || q.net == ap.net || q.shape.c.dist(at) > 3.0 || q.layers & mask == 0 {
                                return None;
                            }
                            let need = sz_vk(k) / 2.0 + if q.net == NO_NET { sz_cl(k) } else { sz_gap(k, q.net) };
                            let has = q.shape.sdf(at);
                            (has < need - 1e-6).then_some((has - sz_vk(k) / 2.0, need - sz_vk(k) / 2.0))
                        };
                        let pads_clear = pads.iter().enumerate().all(|(j, q)| pad_short(j, q).is_none());
                        let vias_clear = b.vias.iter().map(|w| (w.pos, w.dia, w.drill, w.net, w.layer_mask(nl))).chain(placed_in_pad.iter().copied()).all(|(p, dia, drill, n2, m2)| {
                            m2 & mask == 0 || n2 == ap.net && p.dist(at) < 1e-6 || p.dist(at) >= (sz_vk(k) / 2.0 + dia / 2.0 + sz_cl(k)).max(sizes[k].drill / 2.0 + drill / 2.0 + rules.hole_to_hole) - 1e-6
                        });
                        // Fixed copper of other nets (locked tracks kept through the routing).
                        let tracks_clear = b.tracks.iter().all(|t| {
                            t.net == ap.net || mask & (1 << t.layer) == 0 || crate::geom::dist_seg_seg(t.a, t.b, at, at) >= sz_vk(k) / 2.0 + t.width / 2.0 + sz_gap(k, t.net) - 1e-6
                        });
                        // A layer closed to this class's tracks (ALL: its layers, --on) is no
                        // wall to a via going through it; other nets' copper there is. The via
                        // must come out on a layer open to the net, else it leads nowhere and only
                        // takes room (route --on F.Cu: no vias at all).
                        let open = |l: usize| l != layer && roles[l] != LayerRole::Plane && hard_t[k][l * plane + v] != ALL;
                        let closed = |l: usize| l != layer && roles[l] != LayerRole::Plane && hard_t[k][l * plane + v] == ALL;
                        let leads = !(span.0..=span.1).any(closed) || (span.0..=span.1).any(open);
                        let room_clear = leads && (span.0..=span.1).all(|l| roles[l] == LayerRole::Plane || l == layer || hard_t[k][l * plane + v] == ALL || allowed(hard_t[k][l * plane + v], net));
                        if !pads_clear || !vias_clear || !tracks_clear || !room_clear {
                            if named {
                                let what = if !pads_clear {
                                    let (name, has, need) = pads
                                        .iter()
                                        .enumerate()
                                        .find_map(|(j, q)| pad_short(j, q).map(|(h, n)| (format!("{}.{}", b.parts[q.part].refdes, b.parts[q.part].pads[pads[j].pad].name), h, n)))
                                        .unwrap_or_default();
                                    format!("a via of {:.3} mm ({}) stands {has:.3} mm from the pad {name} of another net, needs {need:.3}{}", sz_vd(k), span_name(span, nl), if sz_vk(k) > sz_vd(k) + 1e-9 { format!(" (its hole wants the board's hole clearance, {:.2} mm, to other copper; a fine-pitch board sets it lower in the project's rules)", sizes[k].hc) } else { String::new() })
                                } else if !vias_clear {
                                    // The nearest via in the way, by how far it is short.
                                    let short = b.vias.iter().map(|w| (w.pos, w.dia, w.drill, w.net, w.layer_mask(nl))).chain(placed_in_pad.iter().copied()).filter(|&(p, _, _, n2, m2)| m2 & mask != 0 && !(n2 == ap.net && p.dist(at) < 1e-6)).map(|(p, dia, drill, n2, _)| {
                                        let need = (sz_vk(k) / 2.0 + dia / 2.0 + sz_cl(k)).max(sizes[k].drill / 2.0 + drill / 2.0 + rules.hole_to_hole);
                                        (p, n2, p.dist(at), need)
                                    }).filter(|w| w.2 < w.3 - 1e-6).min_by(|a, c| (a.2 - a.3).total_cmp(&(c.2 - c.3)));
                                    match short {
                                        Some((p, n2, has, need)) => format!("a via of {:.3} mm ({}) stands {has:.3} mm from the middle of a via of {} at ({:.2}, {:.2}), needs {need:.3}", sz_vd(k), span_name(span, nl), b.net_name(n2), p.x, p.y),
                                        None => format!("a via of {:.3} mm ({}) stands too near a via already there", sz_vd(k), span_name(span, nl)),
                                    }
                                } else if !tracks_clear {
                                    // The nearest track in the way, by how far it is short, and the
                                    // largest via that would stand clear of it.
                                    let short = b.tracks.iter().filter(|t| t.net != ap.net && mask & (1 << t.layer) != 0).map(|t| {
                                        let has = crate::geom::dist_seg_seg(t.a, t.b, at, at) - t.width / 2.0 - sz_vk(k) / 2.0;
                                        (t, has, sz_gap(k, t.net))
                                    }).filter(|s| s.1 < s.2 - 1e-6).min_by(|a, c| (a.1 - a.2).total_cmp(&(c.1 - c.2)));
                                    match short {
                                        Some((t, has, need)) => {
                                            // The room free round the middle, and the via that keeps
                                            // to it: its copper, and its hole with the hole
                                            // clearance beyond the clearance (as `via_keep`).
                                            let free = has + sz_vk(k) / 2.0 - need;
                                            let (dia, drill) = (2.0 * free, 2.0 * (free - (sizes[k].hc - sizes[k].cl).max(0.0)));
                                            let hint = if drill >= 0.1 && dia >= 0.2 { format!(": a via of {dia:.2} mm or less, its hole {:.2} mm or less, fits there (--via DIA/DRILL, or a smaller via in the net's class)", drill.min(dia - 0.1).min(sizes[k].drill)) } else { ": no via fits there".to_string() };
                                            format!("a via of {:.3} mm ({}) stands {has:.3} mm from a track of {} on {} that stays (locked, or kept by this run), needs {need:.3}{hint}", sz_vd(k), span_name(span, nl), b.net_name(t.net), b.layers[t.layer])
                                        }
                                        None => "a track of another net that stays (locked, or kept by this run) passes too near".to_string(),
                                    }
                                } else if !leads {
                                    format!("no layer it goes through ({}) is open to the net beside the pad's own: the via would lead nowhere (the layers of --on, or of the net's class)", span_name(span, nl))
                                } else {
                                    format!("the escape of another pad holds the room on the layers it goes through ({})", span_name(span, nl))
                                };
                                why(what);
                            }
                            continue;
                        }
                        if named {
                            named_fate.insert(pad_name(i), None);
                            in_pad_named.push((ni, ti, pad_name(i)));
                        }
                        placed_in_pad.push((at, sizes[k].vd, sizes[k].drill, ap.net, mask));
                        stamp_fan(&grid, &mut hard_t, &mut hard_v, &sizes, plane, (k, net as u16, layer), (at, at), span, rules.hole_to_hole);
                        let term = &mut nets[ni].terms[ti];
                        for l in span.0..=span.1 {
                            if l != layer && roles[l] != LayerRole::Plane {
                                term.cells.push((l * plane + v) as u32);
                            }
                        }
                        term.fan = Some(Fan { stub: vec![(layer * plane + v) as u32], layer, a: at, v: at, span });
                        fans += 1;
                        in_pad += 1;
                    }
                }
                let mut sides: Vec<(i32, i32, f64, usize)> = Vec::new(); // (side x, side y, place along the side, pad)
                for &i in &mine {
                    if vip(i) {
                        continue; // reached through its pad, or not at all
                    }
                    let l = part.pads[pads[i].pad].pos - mid;
                    let (fx, fy) = (l.x / hw, l.y / hh);
                    if fx.abs().max(fy.abs()) < 0.55 {
                        continue; // a pad in the middle, such as a thermal pad
                    }
                    if fx.abs() >= fy.abs() {
                        sides.push((fx.signum() as i32, 0, l.y, i));
                    } else {
                        sides.push((0, fy.signum() as i32, l.x, i));
                    }
                }
                sides.sort_by(|a, c| (a.0, a.1).cmp(&(c.0, c.1)).then(a.2.total_cmp(&c.2)));
                // The way out of each pad on its own layer: a straight lane from the pad outwards.
                // No other pin's via may stand in it.
                let lanes: Vec<(Pt, Pt, usize, usize)> = sides
                    .iter()
                    .map(|&(sx, sy, _, i)| {
                        let ap = &pads[i];
                        let u = rot(Pt::new(sx as f64, sy as f64), part.rot);
                        let sz = sizes[term_of.get(&i).map_or(0, |&(ni, _)| nets[ni].k)];
                        let reach = ap.shape.hx.max(ap.shape.hy) + 2.0 * (sz.vd + sz.cl) + sz.vd;
                        (ap.shape.c, ap.shape.c + u * reach, ap.net, term_of.get(&i).map_or(0, |&(ni, _)| nets[ni].k))
                    })
                    .collect();
                let mut rank = 0;
                for n in 0..sides.len() {
                    rank = if n > 0 && (sides[n].0, sides[n].1) == (sides[n - 1].0, sides[n - 1].1) { rank + 1 } else { 0 };
                    let (sx, sy, _, i) = sides[n];
                    let Some(&(ni, ti)) = term_of.get(&i) else { continue };
                    if nets[ni].terms[ti].on_plane {
                        continue; // connected already: it needs no way out
                    }
                    let ap = &pads[i];
                    let net = nets[ni].net;
                    let k = nets[ni].k;
                    let sz = sizes[k];
                    // Outward direction on the board, as a grid step.
                    let u = rot(Pt::new(sx as f64, sy as f64), part.rot);
                    let layer = (0..nl).find(|l| ap.layers & (1 << l) != 0).unwrap_or(0);
                    // The way straight out of a fine pad, one track and its clearance beyond the
                    // pad, is kept for the pad's own net: a neighbour's track may not turn across
                    // in front of it and wall it in. What other copper holds stays as it is.
                    let ex = rot(Pt::new(1.0, 0.0), ap.shape.rot);
                    let along = (u.x * ex.x + u.y * ex.y).abs();
                    let reach = along * ap.shape.hx + (1.0 - along * along).max(0.0).sqrt() * ap.shape.hy;
                    let lane_end = ap.shape.c + u * (reach + sz.w + sz.cl + g);
                    stamp_lane(&grid, &mut hard_t, &mut hard_v, &sizes, plane, (net as u16, layer), (ap.shape.c, lane_end));
                    if nets[ni].terms[ti].entry {
                        // Where pads are small and close enough to need an entry stub, a via in
                        // front of one closes the way out of the next: the search finds the way.
                        continue;
                    }
                    let (dx, dy) = ((u.x * 1.4).round().clamp(-1.0, 1.0) as i64, (u.y * 1.4).round().clamp(-1.0, 1.0) as i64);
                    let step = Pt::new(dx as f64, dy as f64);
                    if (dx, dy) == (0, 0) || (u.x * step.x + u.y * step.y) / step.len() < 0.996 {
                        continue; // the part lies at an odd angle
                    }
                    let on_pad: Vec<u32> = nets[ni].terms[ti].cells.iter().cloned().filter(|&c| c as usize / plane == layer).collect();
                    let Some(&start) = on_pad.iter().min_by(|a, c| cell_pos(**a as usize % plane).dist(ap.shape.c).total_cmp(&cell_pos(**c as usize % plane).dist(ap.shape.c))) else { continue };
                    let near = reach + sz.cl + sz.vd / 2.0 + 0.05;
                    let far = near + sz.vd + sz.cl + 0.05;
                    let tries: [(i64, f64); 4] = if rank % 2 == 0 { [(1, near), (-1, near), (1, far), (-1, far)] } else { [(1, far), (-1, far), (1, near), (-1, near)] };
                    let s0 = start as usize % plane;
                    let mut found: Option<(Vec<usize>, (usize, usize))> = None;
                    for (sign, dist) in tries {
                        let steps = (dist / (g * step.len())).ceil() as i64;
                        let mut cells = vec![s0];
                        let mut ok = true;
                        for q in 1..=steps {
                            let c = s0 as i64 + q * sign * (dy * nx as i64 + dx);
                            if c < 0 || c as usize >= plane || !allowed(hard_t[k][layer * plane + c as usize], net) {
                                ok = false;
                                break;
                            }
                            cells.push(c as usize);
                        }
                        let v = *cells.last().unwrap();
                        let vp = cell_pos(v);
                        let clear = lanes.iter().all(|&(a, e, n2, k2)| n2 == net || dist_pt_seg(vp, a, e) >= m(sz.vk / 2.0 + sizes[k2].w / 2.0 + pair(&sz, &sizes[k2])));
                        let span = fan_span(layer, net, 1, v);
                        if ok && clear && via_maps(&hard_v[k], plane, span).all(|r| allowed(hard_v[k][r.start + v], net)) && (span.0..=span.1).all(|l| roles[l] == LayerRole::Plane || allowed(hard_t[k][l * plane + v], net)) {
                            found = Some((cells, span));
                            break;
                        }
                    }
                    let Some((cells, span)) = found else { continue };
                    if cells.len() > 1 {
                        let back = cells[0] as i64 - cells[1] as i64;
                        let off: [i64; 8] = std::array::from_fn(|d| MOVES[d].1 as i64 * nx as i64 + MOVES[d].0 as i64);
                        if let Some(d) = off.iter().position(|&o| o == back) {
                            for &c in &cells[1..] {
                                fdir[layer * plane + c] = 1 + d as u8;
                            }
                        }
                    }
                    let (a, v) = (cell_pos(cells[0]), cell_pos(*cells.last().unwrap()));
                    stamp_fan(&grid, &mut hard_t, &mut hard_v, &sizes, plane, (k, net as u16, layer), (a, v), span, rules.hole_to_hole);
                    let term = &mut nets[ni].terms[ti];
                    let vc = *cells.last().unwrap();
                    for &c in &cells[1..] {
                        term.cells.push((layer * plane + c) as u32);
                    }
                    for l in span.0..=span.1 {
                        if l != layer && roles[l] != LayerRole::Plane {
                            term.cells.push((l * plane + vc) as u32);
                        }
                    }
                    term.fan = Some(Fan { stub: cells.iter().map(|&c| (layer * plane + c) as u32).collect(), layer, a, v, span });
                    fans += 1;
                }
            }
        }
        // An escape set next to the grid point of an entry can leave it too little room for a
        // track to go on from there in every direction. Such a point is given up.
        for &(ni, ti) in &entered {
            let (net, k) = (nets[ni].net, nets[ni].k);
            let term = &mut nets[ni].terms[ti];
            term.cells.retain(|&c| allowed(hard_t[k][c as usize], net));
            term.pad_cells = term.cells.len();
            if term.cells.is_empty() {
                warnings.push(no_point(term.pad, net));
            }
        }

        let discs = |f: &dyn Fn(&Size, &Size) -> f64| -> Vec<Vec<Vec<i64>>> {
            sizes.iter().map(|a| sizes.iter().map(|c| disc_exact(f(a, c), g, nx)).collect()).collect()
        };
        let disc_tt = discs(&|a, c| a.w / 2.0 + c.w / 2.0 + pair(a, c));
        let disc_tv = discs(&|a, c| a.w / 2.0 + c.vk / 2.0 + pair(a, c));
        let disc_vt = discs(&|a, c| a.vk / 2.0 + c.w / 2.0 + pair(a, c));
        let disc_vv = discs(&|a, c| (a.vk / 2.0 + c.vk / 2.0 + pair(a, c)).max(a.drill / 2.0 + c.drill / 2.0 + rules.hole_to_hole));
        let disc_own: Vec<Vec<i64>> = sizes.iter().map(|a| disc(m(a.drill + rules.hole_to_hole), g, nx)).collect();
        let wishes = |half: &dyn Fn(&Size) -> f64, share: f64| -> Vec<Vec<Vec<i64>>> {
            sizes.iter().map(|a| sizes.iter().map(|c| if wish(a, c) > 0.0 { disc(half(a) + c.w / 2.0 + share * wish(a, c), g, nx) } else { Vec::new() }).collect()).collect()
        };
        let (disc_wt, disc_wv) = (wishes(&|a| a.w / 2.0, 1.0), wishes(&|a| a.vd / 2.0, 1.0));
        let (disc_wt_near, disc_wv_near) = (wishes(&|a| a.w / 2.0, 0.5), wishes(&|a| a.vd / 2.0, 0.5));
        let mut wish_t: Vec<Vec<u16>> = (0..sizes.len()).map(|kb| if disc_wt.iter().any(|from| !from[kb].is_empty()) { vec![0; plane * nl] } else { Vec::new() }).collect();
        // Copper that stays counts in the wishes as the router's own does: a net laid beside it
        // (route --rest, --link, a move) keeps as far from it as from one laid in the same run.
        // So do the pads, which stay in every run. A net counts once at a cell, and once more
        // within half the distance, as there.
        if wish_t.iter().any(|w| !w.is_empty()) {
            let stays_t = |t: &&Track| (params.keep || t.locked) && t.layer < nl && t.net < ALL as usize && t.net != NO_NET;
            let stays_v = |v: &&Via| (params.keep || v.locked) && v.net < ALL as usize && v.net != NO_NET;
            let mut seen = vec![0u32; plane * nl];
            let mut gen = 0u32;
            for net in (1..b.nets.len().min(ALL as usize)).filter(|&n| sizes[net_k[n]].grp != 0) {
                let a = sizes[net_k[net]];
                for kb in 0..sizes.len() {
                    let d = wish(&a, &sizes[kb]);
                    if d <= 0.0 || wish_t[kb].is_empty() {
                        continue;
                    }
                    for share in [1.0, 0.5] {
                        gen += 1;
                        let reach = sizes[kb].w / 2.0 + share * d;
                        // Every cell no further than `reach` from a piece of copper: its box, and
                        // how far a point is from its edge.
                        let mut mark = |bx: Aabb, dist: &dyn Fn(Pt) -> f64, layers: u32| {
                            let cell = |v: f64, o: f64, n: usize| (((v - o) / g).floor().max(0.0) as usize).min(n - 1);
                            let (ix0, ix1) = (cell(bx.lo.x - reach, x0, nx), cell(bx.hi.x + reach + g, x0, nx));
                            let (iy0, iy1) = (cell(bx.lo.y - reach, y0, ny), cell(bx.hi.y + reach + g, y0, ny));
                            for iy in iy0..=iy1 {
                                for ix in ix0..=ix1 {
                                    if dist(Pt::new(x0 + ix as f64 * g, y0 + iy as f64 * g)) > reach {
                                        continue;
                                    }
                                    for l in (0..nl).filter(|l| layers & (1 << l) != 0) {
                                        let c = l * plane + iy * nx + ix;
                                        if seen[c] != gen {
                                            seen[c] = gen;
                                            wish_t[kb][c] = wish_t[kb][c].saturating_add(1);
                                        }
                                    }
                                }
                            }
                        };
                        for t in b.tracks.iter().filter(stays_t).filter(|t| t.net == net) {
                            let bx = t.bbox();
                            mark(bx, &|p| dist_pt_seg(p, t.a, t.b) - t.width / 2.0, 1 << t.layer);
                        }
                        for v in b.vias.iter().filter(stays_v).filter(|v| v.net == net) {
                            mark(Aabb { lo: v.pos, hi: v.pos }, &|p| p.dist(v.pos) - v.dia / 2.0, v.layer_mask(nl));
                        }
                        for ap in pads.iter().filter(|ap| ap.net == net) {
                            mark(ap.shape.aabb(), &|p| ap.shape.sdf(p), ap.layers);
                        }
                    }
                }
            }
        }

        let mut off = [0i64; 8];
        for d in 0..8 {
            off[d] = MOVES[d].1 as i64 * nx as i64 + MOVES[d].0 as i64;
        }
        let signal_layers = roles.iter().filter(|r| **r != LayerRole::Plane).count();
        let in_pad_missed: Vec<String> = params
            .in_pad
            .iter()
            .filter_map(|w| match named_fate.get(w) {
                Some(None) => None,
                Some(Some(why)) => Some(format!("{w}: {why}")),
                None if params.fanout_pitch <= 0.0 || signal_layers < 2 => Some(format!("{w}: no escapes are made on this board (one signal layer, or --fanout-pitch 0)")),
                None => Some(format!("{w}: its part is not one the router fans out (8 or more surface pads with nets at a pitch of --fanout-pitch {} mm or less)", params.fanout_pitch)),
            })
            .collect();
        let mut r = Router {
            knee: params.knee,
            edge: (b.edges.clone(), rules.edge_clearance),
            nx,
            ny,
            nl,
            plane,
            x0,
            y0,
            g,
            p: params.clone(),
            roles,
            sizes,
            hard_t,
            hard_v,
            occ_t: vec![vec![0; plane * nl]; nk],
            vl,
            cov,
            hdi,
            cov_holes,
            hard_lv: Vec::new(),
            laser_dia,
            band: bw,
            laser_edge: laser_edge_cells,
            occ_v: vec![vec![0; plane * vl]; nk],
            wish_t,
            poured: poured_over(b, &grid, &keepouts, plane_mask, nl, plane, params.cut_pour),
            shy_now: 0.0,
            hist_t: vec![0.0; plane * nl],
            hist_v: vec![0.0; plane],
            mark_t: vec![0; plane * nl],
            mark_v: vec![0; plane * vl],
            mark_gen: 0,
            gcost: vec![0.0; plane * nl],
            seen: vec![0; plane * nl],
            closed: vec![0; plane * nl],
            goal: vec![0; plane * nl],
            parent: vec![SRC; plane * nl],
            sgen: 0,
            intree: vec![0; plane * nl],
            tgen: 0,
            tdir: vec![0; plane * nl],
            fdir,
            sharp,
            tap: TapSlot(None),
            plane_owner,
            plane_layer,
            plane_anywhere,
            plane_skip: vec![false; piece_net.len()],
            piece_net,
            vblock: vec![0; plane],
            vgen: 0,
            disc_tt,
            disc_tv,
            disc_vt,
            disc_vv,
            disc_own,
            disc_wt,
            disc_wv,
            disc_wt_near,
            disc_wv_near,
            off,
            mcost: Vec::new(),
            turn: [0.0; 5],
            via_cells: 0.0,
            pres: 0.0,
            hist_w: 1.0,
            heap: BinaryHeap::new(),
            nets,
            stats: Vec::new(),
            warnings,
            fans,
            limit: time_limit(params.max_minutes),
            stop: f64::INFINITY,
            spent: 0.0,
            since: Instant::now(),
            born: Instant::now(),
            rescue_seconds: params.rescue_seconds,
            rescue_jobs: params.rescue_jobs,
            rescue_side: (0, 0, 0),
            may_miss: usize::MAX,
            pocket: Vec::new(),
            fans_used: fans,
            in_pad,
            in_pad_missed,
            in_pad_named,
            in_pad_kept: Vec::new(),
            in_pad_joined: Vec::new(),
            centred: Default::default(),
            walled: Vec::new(),
            entries: entered.len(),
            base: if fans > 0 { Some(base) } else { None },
            hole_to_hole: rules.hole_to_hole,
            carried: None,
        };
        r.laser_maps();
        r.set_costs(params.dir_penalty, params.via_cost);
        r
    }

    fn set_costs(&mut self, dir_pen: f64, via_mm: f64) {
        let layer_cost = self.p.layer_cost.clone();
        self.mcost = self
            .roles
            .iter()
            .enumerate()
            .map(|(l, role)| {
                let f = layer_cost.get(l).copied().unwrap_or(1.0);
                let mut c = [0f32; 8];
                for (d, cost) in c.iter_mut().enumerate() {
                    let diag = d % 2 == 1;
                    let horizontal = d == 0 || d == 4;
                    // How far the move is from the layer's direction: 0, 0.5 (45 degrees) or 1 (across).
                    let cross = match role {
                        LayerRole::Horizontal => if horizontal { 0.0 } else if diag { 0.5 } else { 1.0 },
                        LayerRole::Vertical => if horizontal { 1.0 } else if diag { 0.5 } else { 0.0 },
                        // The grid's y axis points down: moves 3 and 7 rise to the right, 1 and 5 fall.
                        LayerRole::Diag45 => if d == 3 || d == 7 { 0.0 } else if diag { 1.0 } else { 0.5 },
                        LayerRole::Diag135 => if d == 1 || d == 5 { 0.0 } else if diag { 1.0 } else { 0.5 },
                        LayerRole::Diagonal => if diag { 0.0 } else { 0.5 },
                        _ => 0.0,
                    };
                    let len = if diag { std::f64::consts::SQRT_2 } else { 1.0 };
                    *cost = (f * len * (1.0 + dir_pen * cross)) as f32;
                }
                c
            })
            .collect();
        let t = (self.p.turn_cost / self.g) as f32;
        // By bend angle: 0, 45, 90, 135 and 180 degrees. Sharp corners are priced out.
        let sharp = (4.0 / self.g) as f32;
        self.turn = [0.0, t, 3.0 * t, sharp, sharp];
        self.via_cells = (via_mm / self.g) as f32;
    }

    fn window(&self, pts: &[Pt], margin_mm: f64) -> [i32; 4] {
        let mut bb = Aabb::empty();
        for p in pts {
            bb.add(*p);
        }
        let bb = bb.grow(margin_mm);
        [
            (((bb.lo.x - self.x0) / self.g).floor() as i32).max(0),
            (((bb.lo.y - self.y0) / self.g).floor() as i32).max(0),
            (((bb.hi.x - self.x0) / self.g).ceil() as i32).min(self.nx as i32 - 1),
            (((bb.hi.y - self.y0) / self.g).ceil() as i32).min(self.ny as i32 - 1),
        ]
    }

    fn backtrack(&self, mut n: usize) -> Vec<u32> {
        let mut v = vec![n as u32];
        loop {
            let pd = self.parent[n];
            if pd == SRC {
                break;
            }
            n = if pd < 8 { (n as i64 - self.off[pd as usize]) as usize } else { (pd as usize - 8) * self.plane + n % self.plane };
            v.push(n as u32);
        }
        v.reverse();
        v
    }

    /// Whether the goal is shut in: a flood back from its cells comes to an end before it meets a
    /// source, with no track allowed over another net's copper. A search for a goal like that goes
    /// over the whole board to find nothing; the pocket round the goal is small. What the flood
    /// may step on is never less than what the search may, so a goal called shut in is one the
    /// search would not reach. False also where the pocket is larger than is worth a look.
    fn shut_in(&mut self, net: u16, k: usize, sources: &[u32], cells: &[u32]) -> bool {
        self.sgen += 1;
        let sg = self.sgen;
        for &s in sources {
            self.seen[s as usize] = sg;
        }
        let plane = self.plane;
        let enter = |r: &Router, n: usize| {
            let hd = r.hard_t[k][n];
            (hd == FREE || hd == net) && r.occ_t[k][n] == 0
        };
        let mut todo = std::mem::take(&mut self.pocket);
        todo.clear();
        let mut met = false;
        for &c in cells {
            let n = c as usize;
            met |= self.seen[n] == sg;
            if self.closed[n] != sg && enter(self, n) {
                self.closed[n] = sg;
                todo.push(c);
            }
        }
        let mut i = 0;
        while !met && i < todo.len() {
            if todo.len() > POCKET {
                met = true;
                break;
            }
            let n = todo[i] as usize;
            i += 1;
            for d in 0..8 {
                let nn = (n as i64 + self.off[d]) as usize;
                if self.seen[nn] == sg {
                    met = true;
                    break;
                }
                if self.closed[nn] != sg && enter(self, nn) {
                    self.closed[nn] = sg;
                    todo.push(nn as u32);
                }
            }
            let (l, c) = (n / plane, n % plane);
            if self.vblock[c] == self.vgen {
                continue;
            }
            for l2 in (0..self.nl).filter(|&l2| l2 != l) {
                let nn = l2 * plane + c;
                let source = self.seen[nn] == sg;
                // No track runs on a plane, and a via that ends on one leads nowhere from there.
                if self.closed[nn] == sg || !(source || (self.roles[l2] != LayerRole::Plane && enter(self, nn))) || self.via_range(self.span(l, l2)).any(|vi| {
                    let hv = self.hard_v[k][vi * plane + c];
                    self.occ_v[k][vi * plane + c] > 0 || (self.cov_holes.is_empty() && hv != FREE && hv != net)
                }) {
                    continue;
                }
                if source {
                    met = true;
                    break;
                }
                self.closed[nn] = sg;
                todo.push(nn as u32);
            }
        }
        self.pocket = todo;
        !met
    }

    /// Cheapest path from any source to the goal. `Err` carries the number of cells searched.
    fn search(&mut self, net: u16, k: usize, sources: &[u32], goal: Goal, target: Pt, hard: bool, win: [i32; 4]) -> Result<Vec<u32>, usize> {
        self.sgen += 1;
        let sg = self.sgen;
        let via_goal = matches!(goal, Goal::Via(_));
        let (Goal::Cells(cells) | Goal::Via(cells)) = goal;
        // Goals off the pads, where the angle of arrival shows: the grid end of an entry stub,
        // or the net's own track.
        let mut exposed = via_goal && !cells.is_empty();
        for &c in cells {
            self.goal[c as usize] = sg;
            exposed |= !self.sharp.is_empty() && self.sharp.contains_key(&c);
        }
        let tx = ((target.x - self.x0) / self.g) as f32;
        let ty = ((target.y - self.y0) / self.g) as f32;
        let h = |ix: i32, iy: i32| -> f32 {
            if via_goal {
                return 0.0;
            }
            let dx = (ix as f32 - tx).abs();
            let dy = (iy as f32 - ty).abs();
            dx.max(dy) + 0.414_213_57 * dx.min(dy)
        };
        let (nx, plane) = (self.nx, self.plane);
        self.heap.clear();
        for &s in sources {
            let n = s as usize;
            // Where nothing may overlap, a track may not begin beside another net's copper either:
            // the grid end of a piece out of a pad lies off the pad, and a via may stand near it.
            if hard && self.occ_t[k][n] > 0 {
                continue;
            }
            self.seen[n] = sg;
            self.gcost[n] = 0.0;
            self.parent[n] = SRC;
            let c = n % plane;
            self.heap.push(Reverse((h((c % nx) as i32, (c / nx) as i32).to_bits(), s)));
        }
        // Nets this one should keep apart from make the cells near them dearer.
        let (shy, wished) = (self.shy_now, self.shy_now > 0.0 && !self.wish_t[k].is_empty());
        let across = !self.poured.is_empty();
        let mut expanded = 0usize;
        while let Some(Reverse((_, n32))) = self.heap.pop() {
            let n = n32 as usize;
            if self.closed[n] == sg {
                continue;
            }
            self.closed[n] = sg;
            let pd = self.parent[n];
            let done = self.goal[n] == sg || (via_goal && pd >= 8 && pd != SRC && self.via_on_plane(net, self.span(pd as usize - 8, n / plane), n % plane));
            if done {
                return Ok(self.backtrack(n));
            }
            expanded += 1;
            let l = n / plane;
            let c = n % plane;
            let (ix, iy) = ((c % nx) as i32, (c / nx) as i32);
            let gn = self.gcost[n];
            let mc = self.mcost[l];
            // Leaving the grid end of an entry stub: not back along the stub.
            let ban = if pd == SRC && !self.sharp.is_empty() { self.sharp.get(&n32).copied().unwrap_or(0) } else { 0 };
            for d in 0..8usize {
                let nn = (n as i64 + self.off[d]) as usize;
                let hd = self.hard_t[k][nn];
                if (hd != FREE && hd != net) || self.closed[nn] == sg {
                    continue;
                }
                let (jx, jy) = (ix + MOVES[d].0, iy + MOVES[d].1);
                if jx < win[0] || jy < win[1] || jx > win[2] || jy > win[3] {
                    continue;
                }
                let occ = self.occ_t[k][nn];
                if hard && occ > 0 {
                    continue;
                }
                let mut cost = mc[d] * (1.0 + self.hist_w * self.hist_t[nn]) * (1.0 + self.pres * occ as f32);
                if across && self.poured[nn] != FREE && self.poured[nn] != net {
                    cost *= 1.0 + self.p.cut_pour as f32;
                }
                if wished {
                    cost *= 1.0 + shy * self.wish_t[k][nn].min(WISH_MOST) as f32;
                }
                if pd < 8 {
                    let diff = (d as i32 - pd as i32).rem_euclid(8);
                    cost += self.turn[diff.min(8 - diff) as usize];
                } else if pd == SRC && self.intree[n] == self.tgen {
                    // A branch must not leave the net's own track at a sharp angle either.
                    let sharp = (1u8 << ((d + 1) % 8)) | (1u8 << ((d + 7) % 8));
                    if self.tdir[n] & sharp != 0 {
                        cost += self.turn[3];
                    }
                    if self.fdir[n] != 0 {
                        let diff = (d as i32 - (self.fdir[n] as i32 + 3)).rem_euclid(8);
                        cost += self.turn[diff.min(8 - diff) as usize];
                    }
                }
                if self.fdir[nn] != 0 && self.goal[nn] == sg {
                    let diff = (d as i32 - (self.fdir[nn] as i32 - 1)).rem_euclid(8);
                    cost += self.turn[diff.min(8 - diff) as usize];
                }
                if ban & (1 << d) != 0 {
                    cost += self.turn[3];
                }
                if exposed && self.goal[nn] == sg {
                    // The new track leaves the goal the way it came.
                    let back = (d + 4) % 8;
                    let fork = (1u8 << ((back + 1) % 8)) | (1u8 << ((back + 7) % 8));
                    if self.sharp.get(&(nn as u32)).is_some_and(|bits| bits & (1 << back) != 0) || (self.intree[nn] == self.tgen && self.tdir[nn] & fork != 0) {
                        cost += self.turn[3];
                    }
                }
                let ng = gn + cost;
                if self.seen[nn] != sg || ng < self.gcost[nn] {
                    self.seen[nn] = sg;
                    self.gcost[nn] = ng;
                    self.parent[nn] = d as u8;
                    self.heap.push(Reverse(((ng + h(jx, jy)).to_bits(), nn as u32)));
                }
            }
            if self.vblock[c] == self.vgen {
                continue;
            }
            for l2 in 0..self.nl {
                if l2 == l {
                    continue;
                }
                let nn = l2 * plane + c;
                if self.closed[nn] == sg {
                    continue;
                }
                // The via takes room on the layers it joins.
                let span = self.span(l, l2);
                let mut ov = 0;
                let mut free = true;
                for vi in self.via_range(span) {
                    ov += self.occ_v[k][vi * plane + c];
                }
                if self.cov_holes.is_empty() {
                    free = self.via_range(span).all(|vi| {
                        let hv = self.hard_v[k][vi * plane + c];
                        hv == FREE || hv == net
                    });
                } else {
                    // Hole by hole: a laser hole on its own, smaller map.
                    for &(lo, hi, laser) in &self.cov_holes[l * self.nl + l2] {
                        let map = if laser && !self.hard_lv.is_empty() { &self.hard_lv[k] } else { &self.hard_v[k] };
                        if !(lo..=hi).all(|vi| {
                            let hv = map[vi * plane + c];
                            hv == FREE || hv == net
                        }) {
                            free = false;
                            break;
                        }
                    }
                }
                if !free || (hard && ov > 0) {
                    continue;
                }
                let o2 = if self.roles[l2] == LayerRole::Plane {
                    // A blind via may go down to the net's plane and end there.
                    if !(via_goal && self.vl > 1 && self.via_on_plane(net, (l2, l2), c)) {
                        continue;
                    }
                    0
                } else {
                    let hd = self.hard_t[k][nn];
                    if hd != FREE && hd != net {
                        continue;
                    }
                    let o2 = self.occ_t[k][nn];
                    if hard && o2 > 0 {
                        continue;
                    }
                    o2
                };
                let ng = gn + self.via_cells * (1.0 + self.hist_w * self.hist_v[c]) * (1.0 + self.pres * (ov + o2) as f32);
                if self.seen[nn] != sg || ng < self.gcost[nn] {
                    self.seen[nn] = sg;
                    self.gcost[nn] = ng;
                    self.parent[nn] = 8 + l as u8;
                    self.heap.push(Reverse(((ng + h(ix, iy)).to_bits(), nn as u32)));
                }
            }
        }
        Err(expanded)
    }

    fn add_term(&mut self, term: &Term, t: usize, tree: &mut Vec<u32>, pad_of: &mut HashMap<u32, usize>) {
        for &c in &term.cells {
            if self.intree[c as usize] != self.tgen {
                self.intree[c as usize] = self.tgen;
                self.tdir[c as usize] = 0;
                tree.push(c);
            }
            pad_of.entry(c).or_insert(t);
        }
    }

    /// Take a path into the net's tree, with the directions in which it leaves each of its cells.
    /// The layers a via from layer `a` to layer `b` joins: those between them where vias may be
    /// blind or buried, all of them where every via goes through.
    fn span(&self, a: usize, b: usize) -> (usize, usize) {
        joined(&self.cov, self.nl, a, b)
    }

    /// The widest via the router keeps room for, of any class, mm: at least the widest hole it
    /// lays, laser holes included.
    pub fn via_room(&self) -> f64 {
        self.sizes.iter().map(|s| s.vd).fold(0.0, f64::max)
    }

    /// The maps for laser holes, from the via maps as they stand.
    fn laser_maps(&mut self) {
        if self.laser_dia > 0.0 && !self.cov_holes.is_empty() {
            self.hard_lv = erode_laser(&self.hard_v, &self.sizes, self.laser_dia, (self.nx, self.ny, self.g, self.band));
            let plane = self.plane;
            for lv in &mut self.hard_lv {
                for vi in 0..lv.len() / plane {
                    for (c, &near) in self.laser_edge.iter().enumerate() {
                        if near {
                            lv[vi * plane + c] = ALL;
                        }
                    }
                }
            }
        }
    }

    /// The via maps of a via joining these layers.
    fn via_range(&self, span: (usize, usize)) -> std::ops::RangeInclusive<usize> {
        maps_of(self.vl, span)
    }

    /// A via's layers as the board keeps them: none for one that goes through.
    fn via_span(&self, (lo, hi): (usize, usize)) -> Option<(usize, usize)> {
        (lo > 0 || hi + 1 < self.nl).then_some((lo, hi))
    }

    /// Does a via of the net at this grid point, joining these layers, land on the net's plane?
    fn via_on_plane(&self, net: u16, span: (usize, usize), c: usize) -> bool {
        self.plane_anywhere.contains(&net) || self.pieces_at(net, span, c).any(|p| !self.plane_skip[p])
    }

    /// The pieces of the net's plane copper that a via at this grid point, joining these layers,
    /// lands on.
    fn pieces_at(&self, net: u16, (lo, hi): (usize, usize), c: usize) -> impl Iterator<Item = usize> + '_ {
        self.plane_owner
            .iter()
            .zip(&self.plane_layer)
            .filter(move |&(_, &l)| lo <= l && l <= hi)
            .map(move |(own, _)| own[c])
            .filter(move |&o| o != FREE && self.piece_net[o as usize - 1] == net)
            .map(|o| o as usize - 1)
    }

    /// The escape via of a pad stands on its net's plane: the pad needs nothing more.
    fn fan_on_plane(&self, net: u16, fan: &Fan) -> bool {
        self.via_on_plane(net, fan.span, *fan.stub.last().unwrap() as usize % self.plane)
    }

    /// Enter a path into a lump of its net's copper, with the grid points where its vias land on
    /// plane copper.
    fn add_to_lump(&self, net: u16, nodes: &[u32], lump: usize, lumps: &mut [Lump], lump_of: &mut HashMap<u32, usize>) {
        for w in nodes.windows(2) {
            let c = w[1] as usize % self.plane;
            let span = self.span(w[0] as usize / self.plane, w[1] as usize / self.plane);
            if w[0] as usize % self.plane == c && self.pieces_at(net, span, c).next().is_some() {
                lumps[lump].1.push((c, span));
            }
        }
        for &n in nodes {
            lump_of.entry(n).or_insert(lump);
        }
        lumps[lump].0.extend(nodes);
    }

    fn grow_tree(&mut self, nodes: &[u32], tree: &mut Vec<u32>) {
        for &n in nodes {
            if self.intree[n as usize] != self.tgen {
                self.intree[n as usize] = self.tgen;
                self.tdir[n as usize] = 0;
                tree.push(n);
            }
        }
        for w in nodes.windows(2) {
            let step = w[1] as i64 - w[0] as i64;
            if let Some(d) = self.off.iter().position(|&o| o == step) {
                self.tdir[w[0] as usize] |= 1 << d;
                self.tdir[w[1] as usize] |= 1 << ((d + 4) % 8);
            }
        }
    }

    /// Keep later vias of the same net a hole spacing away from the vias on this path.
    fn block_own_vias(&mut self, k: usize, nodes: &[u32]) {
        for w in nodes.windows(2) {
            let (a, b) = (w[0] as usize % self.plane, w[1] as usize % self.plane);
            if a == b {
                for &o in &self.disc_own[k] {
                    self.vblock[(a as i64 + o) as usize] = self.vgen;
                }
            }
        }
    }

    /// Route one net from scratch. The net must hold no claims. With `hard` set, cells used by
    /// other nets are closed; otherwise they only cost more.
    fn route_net(&mut self, ni: usize, hard: bool) {
        let mut terms = std::mem::take(&mut self.nets[ni].terms);
        let net = self.nets[ni].net as u16;
        let k = self.nets[ni].k;
        let is_plane = self.nets[ni].plane;
        let full = [0, 0, self.nx as i32 - 1, self.ny as i32 - 1];
        let mut paths: Vec<Path>;
        let mut bridges_open = 0;
        let mut missed = 0;
        'restart: loop {
            paths = Vec::new();
            self.vgen += 1;
            self.tgen += 1;
            if is_plane {
                // A pad of a plane net needs a via that lands on the plane, which is only where
                // the net's zone is; a pad outside it runs a track there first. Or it joins copper
                // of the net that has such a via already: the escapes that stand on the plane and
                // the tracks laid so far. That is how an inner ball of a small package goes out
                // through its neighbour, and how pads far from their plane share one way to it.
                //
                // The copper of the net is kept in lumps: what hangs together, and where it lands
                // on the plane. Plane copper may come in pieces (zones of one net that do not
                // touch); lumps that land on different pieces are not connected by that.
                let (x0, y0, g, nx) = (self.x0, self.y0, self.g, self.nx);
                let cell_at = |p: Pt| ((p.y - y0) / g).round().max(0.0) as usize * nx + ((p.x - x0) / g).round().max(0.0) as usize;
                let mut joined: Vec<u32> = Vec::new();
                let mut lump_of: HashMap<u32, usize> = HashMap::new();
                let mut lumps: Vec<Lump> = Vec::new();
                bridges_open = 0;
                for t in &terms {
                    let (cells, landing) = match &t.fan {
                        _ if t.on_plane => (t.cells.clone(), (cell_at(t.center), (0, self.nl - 1))),
                        Some(fan) if self.fan_on_plane(net, fan) => (fan.stub.clone(), (*fan.stub.last().unwrap() as usize % self.plane, fan.span)),
                        _ => continue,
                    };
                    for &c in &cells {
                        lump_of.insert(c, lumps.len());
                    }
                    joined.extend(&cells);
                    lumps.push((cells, vec![landing]));
                }
                for t in 0..terms.len() {
                    // One net may have thousands of links: the time is looked at between them
                    // too, and what is left of the net stays open.
                    if self.late(self.stop) {
                        break;
                    }
                    if terms[t].cells.is_empty() || terms[t].on_plane || terms[t].fan.as_ref().is_some_and(|f| self.fan_on_plane(net, f)) {
                        continue; // unreachable, or it stands on the plane or has its via to it already
                    }
                    let c = terms[t].center;
                    let win = self.window(&[c], 5.0);
                    // Straight to the plane whenever there is a place for the via nearby: that is
                    // what the plane is for. Only a pad that finds none goes to copper of its net.
                    let mut r = self.search(net, k, &terms[t].cells, Goal::Via(&[]), c, hard, win);
                    if r.is_err() {
                        r = self.search(net, k, &terms[t].cells, Goal::Via(&joined), c, hard, win);
                    }
                    if r.is_err() && win != full {
                        r = self.search(net, k, &terms[t].cells, Goal::Via(&joined), c, hard, full);
                    }
                    match r {
                        Ok(nodes) => {
                            self.block_own_vias(k, &nodes);
                            self.grow_tree(&nodes, &mut joined);
                            let lump = *lump_of.get(nodes.last().unwrap()).unwrap_or(&lumps.len());
                            if lump == lumps.len() {
                                lumps.push((Vec::new(), Vec::new()));
                            }
                            self.add_to_lump(net, &nodes, lump, &mut lumps, &mut lump_of);
                            paths.push(Path { nodes, from: Some(t), to: None });
                        }
                        Err(_) if !hard => terms[t].cells.clear(),
                        Err(_) => {
                            missed += 1;
                            if missed > self.may_miss {
                                break 'restart;
                            }
                        }
                    }
                }
                // Pieces of plane copper that only this net's lumps can join: a track from what
                // lands on one piece to a via on another.
                let np = self.piece_net.len();
                let mut group: Vec<usize> = (0..np).collect();
                let root = |group: &[usize], mut p: usize| {
                    while group[p] != p {
                        p = group[p];
                    }
                    p
                };
                let landed = |r: &Router, lump: &Lump| -> Vec<usize> { lump.1.iter().flat_map(|&(c, span)| r.pieces_at(net, span, c)).collect() };
                for lump in &lumps {
                    let ps = landed(self, lump);
                    for w in ps.windows(2) {
                        let (a, c) = (root(&group, w[0]), root(&group, w[1]));
                        group[a.max(c)] = a.min(c);
                    }
                }
                loop {
                    let mut roots: Vec<usize> = lumps.iter().flat_map(|l| landed(self, l)).map(|p| root(&group, p)).collect();
                    roots.sort();
                    roots.dedup();
                    if roots.len() < 2 {
                        break;
                    }
                    let home = roots[0];
                    let mut sources: Vec<u32> = Vec::new();
                    let mut home_lump = 0;
                    for (li, lump) in lumps.iter().enumerate().rev() {
                        if landed(self, lump).iter().any(|&p| root(&group, p) == home) {
                            sources.extend(&lump.0);
                            home_lump = li;
                        }
                    }
                    for p in 0..np {
                        self.plane_skip[p] = root(&group, p) == home;
                    }
                    let r = if sources.is_empty() || self.late(self.stop) { Err(0) } else { self.search(net, k, &sources, Goal::Via(&[]), terms[0].center, hard, full) };
                    self.plane_skip.iter_mut().for_each(|s| *s = false);
                    let Ok(nodes) = r else {
                        bridges_open = roots.len() - 1;
                        break;
                    };
                    self.block_own_vias(k, &nodes);
                    self.grow_tree(&nodes, &mut joined);
                    self.add_to_lump(net, &nodes, home_lump, &mut lumps, &mut lump_of);
                    for p in landed(self, &lumps[home_lump]) {
                        let (a, c) = (root(&group, p), root(&group, home));
                        group[a.max(c)] = a.min(c);
                    }
                    paths.push(Path { nodes, from: None, to: None });
                }
                break;
            }
            let order = prim_order(&terms);
            if order.len() < 2 {
                break;
            }
            let centers: Vec<Pt> = order.iter().map(|&t| terms[t].center).collect();
            let win = self.window(&centers, 8.0);
            let mut tree: Vec<u32> = Vec::new();
            let mut pad_of: HashMap<u32, usize> = HashMap::new();
            self.add_term(&terms[order[0]], order[0], &mut tree, &mut pad_of);
            for &t in &order[1..] {
                if self.late(self.stop) {
                    break;
                }
                let c = terms[t].center;
                let shut = hard && self.shut_in(net, k, &tree, &terms[t].cells);
                let mut r = if shut { Err(0) } else { self.search(net, k, &tree, Goal::Cells(&terms[t].cells), c, hard, win) };
                if r.is_err() && !shut && win != full {
                    r = self.search(net, k, &tree, Goal::Cells(&terms[t].cells), c, hard, full);
                }
                match r {
                    Ok(nodes) => {
                        let from = pad_of.get(&nodes[0]).copied();
                        self.grow_tree(&nodes, &mut tree);
                        self.block_own_vias(k, &nodes);
                        self.add_term(&terms[t], t, &mut tree, &mut pad_of);
                        paths.push(Path { nodes, from, to: Some(t) });
                    }
                    Err(expanded) if !hard => {
                        // Fixed copper walls a pad in for good. A small search means it was the
                        // starting pad: start again without it.
                        if paths.is_empty() && expanded < 4000 {
                            terms[order[0]].cells.clear();
                            continue 'restart;
                        }
                        terms[t].cells.clear();
                    }
                    Err(_) => {
                        missed += 1;
                        if missed > self.may_miss {
                            break 'restart;
                        }
                    }
                }
            }
            break;
        }
        let settled = terms.iter().filter(|t| is_plane && (t.on_plane || t.fan.as_ref().is_some_and(|f| self.fan_on_plane(net, f)))).count();
        let reached = paths.iter().filter(|p| p.from.is_some()).count();
        let ns = &mut self.nets[ni];
        ns.missing = if is_plane { terms.len() - settled - reached + bridges_open } else { terms.len().saturating_sub(1 + paths.len()) };
        ns.terms = terms;
        ns.paths = paths;
    }

    /// Enter the net's copper into the occupancy maps of every routing class.
    fn stamp(&mut self, ni: usize) {
        let plane = self.plane;
        let ka = self.nets[ni].k;
        let paths = std::mem::take(&mut self.nets[ni].paths);
        for kb in 0..self.sizes.len() {
            self.mark_gen += 1;
            let gen = self.mark_gen;
            let mut ct = std::mem::take(&mut self.nets[ni].claims_t[kb]);
            let mut cv = std::mem::take(&mut self.nets[ni].claims_v[kb]);
            let (occ_t, occ_v) = (&mut self.occ_t[kb], &mut self.occ_v[kb]);
            for path in &paths {
                for (i, &n) in path.nodes.iter().enumerate() {
                    let n = n as usize;
                    let (l, c) = (n / plane, n % plane);
                    for &o in &self.disc_tt[ka][kb] {
                        let q = l * plane + (c as i64 + o) as usize;
                        if self.mark_t[q] != gen {
                            self.mark_t[q] = gen;
                            occ_t[q] += 1;
                            ct.push(q as u32);
                        }
                    }
                    let vi = if self.vl > 1 { l } else { 0 };
                    for &o in &self.disc_tv[ka][kb] {
                        let q = vi * plane + (c as i64 + o) as usize;
                        if self.mark_v[q] != gen {
                            self.mark_v[q] = gen;
                            occ_v[q] += 1;
                            cv.push(q as u32);
                        }
                    }
                    if i > 0 && path.nodes[i - 1] as usize % plane == c {
                        // Via: copper on the layers it joins.
                        let span = joined(&self.cov, self.nl, path.nodes[i - 1] as usize / plane, l);
                        for l2 in span.0..=span.1 {
                            for &o in &self.disc_vt[ka][kb] {
                                let q = l2 * plane + (c as i64 + o) as usize;
                                if self.mark_t[q] != gen {
                                    self.mark_t[q] = gen;
                                    occ_t[q] += 1;
                                    ct.push(q as u32);
                                }
                            }
                        }
                        for vi in maps_of(self.vl, span) {
                            for &o in &self.disc_vv[ka][kb] {
                                let q = vi * plane + (c as i64 + o) as usize;
                                if self.mark_v[q] != gen {
                                    self.mark_v[q] = gen;
                                    occ_v[q] += 1;
                                    cv.push(q as u32);
                                }
                            }
                        }
                    }
                }
            }
            self.nets[ni].claims_t[kb] = ct;
            self.nets[ni].claims_v[kb] = cv;
        }
        // Around the copper, out to the distance wished, for the classes that wish it.
        for kb in 0..self.sizes.len() {
            if self.disc_wt[ka][kb].is_empty() {
                continue;
            }
            let mut cw = std::mem::take(&mut self.nets[ni].claims_w[kb]);
            let map = &mut self.wish_t[kb];
            // Once out to the distance wished, once more out to half of it.
            for (wt, wv) in [(&self.disc_wt, &self.disc_wv), (&self.disc_wt_near, &self.disc_wv_near)] {
                self.mark_gen += 1;
                let gen = self.mark_gen;
                for path in &paths {
                    for (i, &n) in path.nodes.iter().enumerate() {
                        let n = n as usize;
                        let (l, c) = (n / plane, n % plane);
                        let via = i > 0 && path.nodes[i - 1] as usize % plane == c;
                        let (discs, layers) = if via {
                            let span = joined(&self.cov, self.nl, path.nodes[i - 1] as usize / plane, l);
                            (&wv[ka][kb], span.0..span.1 + 1)
                        } else {
                            (&wt[ka][kb], l..l + 1)
                        };
                        for l2 in layers {
                            for &o in discs {
                                let q = l2 * plane + (c as i64 + o) as usize;
                                if self.mark_t[q] != gen {
                                    self.mark_t[q] = gen;
                                    map[q] += 1;
                                    cw.push(q as u32);
                                }
                            }
                        }
                    }
                }
            }
            self.nets[ni].claims_w[kb] = cw;
        }
        self.nets[ni].paths = paths;
        self.tell(ni);
    }

    /// The cells of each pad of a net, to be put back when a try is undone.
    fn term_cells(&self, ni: usize) -> Vec<Vec<u32>> {
        self.nets[ni].terms.iter().map(|t| t.cells.clone()).collect()
    }

    fn put_term_cells(&mut self, ni: usize, cells: Vec<Vec<u32>>) {
        for (t, c) in self.nets[ni].terms.iter_mut().zip(cells) {
            t.cells = c;
        }
    }

    fn ripup(&mut self, ni: usize) {
        for kb in 0..self.sizes.len() {
            let ct = std::mem::take(&mut self.nets[ni].claims_t[kb]);
            let cv = std::mem::take(&mut self.nets[ni].claims_v[kb]);
            for q in ct {
                self.occ_t[kb][q as usize] -= 1;
            }
            for q in cv {
                self.occ_v[kb][q as usize] -= 1;
            }
            for q in std::mem::take(&mut self.nets[ni].claims_w[kb]) {
                self.wish_t[kb][q as usize] -= 1;
            }
        }
        self.nets[ni].paths.clear();
        self.tell(ni);
    }

    /// Give a net taken out those of its paths back that run into no other net now.
    fn keep_clear(&mut self, ni: usize, paths: &[Path], missing: usize) {
        let mut kept = Vec::new();
        for path in paths {
            self.nets[ni].paths = vec![path.clone()];
            self.stamp(ni);
            if self.conflicts(ni, false) == 0 {
                kept.push(path.clone());
            }
            self.ripup(ni);
        }
        let most = self.nets[ni].terms.len().saturating_sub(1).max(1);
        self.nets[ni].missing = (missing + paths.len() - kept.len()).min(most);
        self.nets[ni].paths = kept;
        self.stamp(ni);
    }

    /// Cells where the net runs into another net. With `learn` set they also gain history cost.
    fn conflicts(&mut self, ni: usize, learn: bool) -> usize {
        let plane = self.plane;
        let inc = self.p.hist_inc as f32;
        let k = self.nets[ni].k;
        let mut n = 0;
        for path in &self.nets[ni].paths {
            for (i, &node) in path.nodes.iter().enumerate() {
                let node = node as usize;
                if self.occ_t[k][node] >= 2 {
                    n += 1;
                    if learn {
                        self.hist_t[node] += inc;
                    }
                }
                let c = node % plane;
                let via = i > 0 && path.nodes[i - 1] as usize % plane == c;
                if via && self.via_range(self.span(path.nodes[i - 1] as usize / plane, node / plane)).any(|vi| self.occ_v[k][vi * plane + c] >= 2) {
                    n += 1;
                    if learn {
                        self.hist_v[c] += inc;
                    }
                }
            }
        }
        n
    }

    fn stat(&self, stage: &'static str, iter: usize, rerouted: usize, conflict_nets: usize, conflict_cells: usize, t0: Instant) -> IterStat {
        let (length, vias) = self.length_vias();
        IterStat {
            stage,
            iter,
            rerouted,
            conflict_nets,
            conflict_cells,
            missing: self.nets.iter().map(|n| n.missing).sum(),
            length,
            vias,
            ms: t0.elapsed().as_millis(),
        }
    }

    fn length_vias(&self) -> (f64, usize) {
        // A carrier's copper is what the free router laid, not paths on a grid.
        if let Some(c) = &self.carried {
            return (c.tracks.iter().map(|t| t.a.dist(t.b)).sum(), c.vias.len());
        }
        let mut len = 0.0;
        let mut vias = 0;
        for ns in &self.nets {
            let (l, v) = self.path_metric(&ns.paths);
            len += l;
            vias += v;
        }
        (len * self.g, vias)
    }

    /// Track length in cells and number of vias.
    fn path_metric(&self, paths: &[Path]) -> (f64, usize) {
        let mut len = 0.0;
        let mut vias = 0;
        for p in paths {
            for w in p.nodes.windows(2) {
                let d = (w[1] as i64 - w[0] as i64).abs();
                if d == 1 || d == self.nx as i64 {
                    len += 1.0;
                } else if d < self.plane as i64 {
                    len += std::f64::consts::SQRT_2;
                } else {
                    vias += 1;
                }
            }
        }
        (len, vias)
    }

    /// One round only: every net takes its cheapest path, overlapping the others where it wants
    /// to. What it leaves tells how hard the board is before any real work is spent on it: the
    /// overlaps are the crowding, and a link missing here is missing for good, because not even
    /// crossing other nets gets it through.
    pub fn sample(&mut self) -> IterStat {
        let t0 = Instant::now();
        // A carrier has no grid to try its nets on: they stand as the free router left them.
        if self.carried.is_some() {
            return self.stat("sample", 1, 0, 0, 0, t0);
        }
        self.set_costs(self.p.dir_penalty, self.p.via_cost);
        self.hist_w = 1.0;
        self.pres = self.p.pres_start as f32;
        let mut order: Vec<usize> = (0..self.nets.len()).collect();
        order.sort_by(|&a, &b| self.nets[a].len_est.total_cmp(&self.nets[b].len_est).then(a.cmp(&b)));
        for &ni in &order {
            self.route_net(ni, false);
            self.stamp(ni);
        }
        let (mut cells, mut nets) = (0, 0);
        for ni in 0..self.nets.len() {
            let c = self.conflicts(ni, false);
            cells += c;
            nets += (c > 0) as usize;
        }
        self.stat("sample", 1, order.len(), nets, cells, t0)
    }

    /// Whether that share of the time the stages may take is over.
    fn late(&self, share: f64) -> bool {
        self.spent + self.since.elapsed().as_secs_f64() > share * self.limit
    }

    /// Say that the time was over, once.
    fn tell_late(&mut self, what: &str) {
        if !self.warnings.iter().any(|w| w.starts_with(LATE)) {
            self.warnings.push(format!("{LATE} of {:.0} min was over {what}: the stages after it were cut short, and nets may be open for want of time alone; --max-minutes M gives more (none = no limit), route --rest goes on from here", self.limit / 60.0));
        }
    }

    /// Stage one: negotiate until no two nets overlap, then settle what is left by force.
    /// The callback sees every round and may stop the run by returning false.
    pub fn negotiate(&mut self, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) {
        // Nothing to negotiate on a carrier: without a grid every net would come out as joined.
        if self.carried.is_some() {
            return;
        }
        self.since = Instant::now();
        self.set_costs(self.p.dir_penalty, self.p.via_cost);
        self.hist_w = 1.0;
        let mut order: Vec<usize> = (0..self.nets.len()).collect();
        order.sort_by(|&a, &b| self.nets[a].len_est.total_cmp(&self.nets[b].len_est).then(a.cmp(&b)));
        let mut conf = vec![usize::MAX; self.nets.len()];
        let mut best = (usize::MAX, 0);
        for iter in 0..self.p.max_iter {
            let t0 = Instant::now();
            self.pres = (self.p.pres_start * self.p.pres_mul.powi(iter as i32)).min(1e4) as f32;
            // The first round lays every net as if it were alone but for those before it. From
            // then on a net in trouble comes out alone and goes back at once, seeing the copper
            // of all the others: taken out together, the first ones back saw free ground that was
            // not free, and the same overlaps came back round after round. The order turns round
            // by round: who yields is not always the same net.
            let mut todo: Vec<usize> = order.iter().cloned().filter(|&ni| conf[ni] > 0).collect();
            if iter > 0 && !todo.is_empty() {
                let k = iter % todo.len();
                todo.rotate_left(k);
            }
            self.stop = 0.7;
            for &ni in &todo {
                self.ripup(ni);
                self.route_net(ni, false);
                self.stamp(ni);
            }
            self.stop = f64::INFINITY;
            let (mut cells, mut nets) = (0, 0);
            for ni in 0..self.nets.len() {
                conf[ni] = self.conflicts(ni, true);
                cells += conf[ni];
                nets += (conf[ni] > 0) as usize;
            }
            let st = self.stat("negotiate", iter + 1, todo.len(), nets, cells, t0);
            self.stats.push(st.clone());
            if cells < best.0 {
                best = (cells, iter);
            }
            // No progress for a while: the rest is settled by force.
            if !cb(self, &st) || cells == 0 || iter - best.1 >= self.p.patience {
                break;
            }
            // Another round like this one must leave half the time to the stages after.
            if self.late(0.5 - t0.elapsed().as_secs_f64() / self.limit) {
                self.tell_late(&format!("while the nets were negotiated, after round {}", iter + 1));
                break;
            }
        }
        self.legalize(cb);
        self.release_fans(cb);
        self.rescue(cb);
        self.spent += self.since.elapsed().as_secs_f64();
        self.since = Instant::now();
    }

    /// How many threads the rescue may try nets in: the cores less one, as many copies of the
    /// router as the memory holds, a batch at the most.
    fn rescue_threads(&self) -> usize {
        if self.rescue_jobs > 0 {
            return self.rescue_jobs.min(RESCUE_BATCH);
        }
        // Inside a run of the service: the cores that are this run's share.
        let cores = crate::service::cores().unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).saturating_sub(1).max(1));
        // Copies of the router in 60 % of the memory, less what the process holds already.
        let one = self.bytes().max(1);
        let copies = crate::memory::installed().map(|m| ((m as usize * 6 / 10).saturating_sub(crate::memory::peak().unwrap_or(0) as usize)) / one).unwrap_or(1).max(1);
        cores.min(copies).min(RESCUE_BATCH)
    }

    /// Try each net of a batch on a copy of the router as it stands, side by side: for each,
    /// whether it gained and how many of its links fixed copper holds up; None for a net the
    /// time did not reach.
    fn rescue_side_by_side(&self, batch: &[usize], threads: usize, t0: &Instant, budget: f64) -> Vec<Option<(bool, usize)>> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        // A web page has one thread: there the nets are tried one after another.
        if cfg!(target_arch = "wasm32") {
            let mut out = vec![None; batch.len()];
            for (j, &ni) in batch.iter().enumerate() {
                if t0.elapsed().as_secs_f64() > budget {
                    break;
                }
                out[j] = Some(self.clone().rescue_net(ni, t0, budget));
            }
            return out;
        }
        let next = AtomicUsize::new(0);
        let out = std::sync::Mutex::new(vec![None; batch.len()]);
        std::thread::scope(|s| {
            for _ in 0..threads.min(batch.len()) {
                s.spawn(|| loop {
                    let j = next.fetch_add(1, Ordering::Relaxed);
                    if j >= batch.len() || t0.elapsed().as_secs_f64() > budget {
                        break;
                    }
                    let mut copy = self.clone();
                    let got = copy.rescue_net(batch[j], t0, budget);
                    drop(copy);
                    if let Ok(mut o) = out.lock() {
                        o[j] = Some(got);
                    }
                });
            }
        });
        out.into_inner().unwrap_or_default()
    }

    /// Remember how many links of a net fixed copper holds up.
    fn note_walled(&mut self, ni: usize, walled: usize) {
        let name = self.nets[ni].net;
        self.walled.retain(|w| w.0 != name);
        if walled > 0 {
            self.walled.push((name, walled));
        }
    }

    /// One open net routed again with the other nets yielding, asked four ways; kept when fewer
    /// links are open after, else everything put back. Whether it gained, and how many of its
    /// links stayed open with every other net yielding (held up by fixed copper).
    fn rescue_net(&mut self, ni: usize, t0: &Instant, budget: f64) -> (bool, usize) {
        let mut walled = 0;
        let mut asked: Vec<(Vec<Path>, Vec<usize>)> = Vec::new();
        // A few ways of asking: how dear crossing another net is decides which nets are
        // crossed, and the order in which they come back decides who gets the room.
        for (attempt, &(cross, long_first)) in [(3.0f32, false), (0.7, false), (12.0, true), (3.0, true)].iter().enumerate() {
            if attempt > 0 && t0.elapsed().as_secs_f64() > budget {
                break;
            }
            // The pads too: a try may give up a pad the old paths reach (#14).
            let mine = (self.nets[ni].paths.clone(), self.nets[ni].missing, self.term_cells(ni));
            self.ripup(ni);
            self.pres = cross;
            self.route_net(ni, false);
            self.stamp(ni);
            if attempt == 0 {
                walled = self.nets[ni].missing;
                self.note_walled(ni, walled);
            }
            let blockers: Vec<usize> = (0..self.nets.len()).filter(|&nj| nj != ni && self.conflicts(nj, false) > 0).collect();
            let theirs: Vec<(Vec<Path>, usize, Vec<Vec<u32>>)> = blockers.iter().map(|&nj| (self.nets[nj].paths.clone(), self.nets[nj].missing, self.term_cells(nj))).collect();
            let before = mine.1 + theirs.iter().map(|t| t.1).sum::<usize>();
            let mut after = self.nets[ni].missing;
            let through = after < mine.1;
            let mut order = blockers.clone();
            order.sort_by(|&a, &b| self.nets[a].len_est.total_cmp(&self.nets[b].len_est).then(a.cmp(&b)));
            if long_first {
                order.reverse();
            }
            // Another price may give the same way through and the same nets to put back in the
            // same order: that has been answered.
            if through && asked.iter().any(|(ways, nets)| *nets == order && *ways == self.nets[ni].paths) {
                after = before;
            } else if through {
                asked.push((self.nets[ni].paths.clone(), order.clone()));
                for &nj in &blockers {
                    self.ripup(nj);
                }
                for &nj in &order {
                    // As many open as before is no gain, and putting back the rest opens no fewer:
                    // the searches that fail are the long ones, each over the whole board.
                    if after >= before {
                        break;
                    }
                    self.may_miss = before - after - 1;
                    self.route_net(nj, true);
                    self.stamp(nj);
                    after += self.nets[nj].missing;
                }
                self.may_miss = usize::MAX;
            }
            // Only a net that got through and whose blockers all came back counts. (One
            // that did not get through still lies across the others: it must go back.)
            if through && after < before {
                return (true, walled);
            }
            // No gain: everything back as it was.
            self.ripup(ni);
            self.nets[ni].paths = mine.0;
            self.nets[ni].missing = mine.1;
            self.put_term_cells(ni, mine.2);
            self.stamp(ni);
            for (&nj, (paths, missing, cells)) in blockers.iter().zip(theirs) {
                self.ripup(nj);
                self.nets[nj].paths = paths;
                self.nets[nj].missing = missing;
                self.put_term_cells(nj, cells);
                self.stamp(nj);
            }
            if !through {
                break; // fixed copper: asking differently changes nothing
            }
        }
        (false, walled)
    }

    /// Make room for the nets that are still open. An open net is routed once more with the
    /// other nets merely in its way, not blocking it; the nets it then crosses are taken out and
    /// put back around it. The exchange is kept when fewer connections are open after it than
    /// before, and undone otherwise. A net that stays open even with every other net allowed to
    /// yield is held up by fixed copper, and is reported as such.
    fn rescue(&mut self, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) {
        let t0 = Instant::now();
        let (pres, hist_w) = (self.pres, self.hist_w);
        self.hist_w = 0.0;
        let mut won = 0;
        let mut tried = 0;
        // A budget: on a large board one net of many links, tried four ways with the nets in its
        // way, takes minutes; the nets are tried cheapest first, and what the time leaves is told.
        // 0: as long as the routing before it, ten minutes at the least; below 0: no limit.
        let budget = match self.rescue_seconds {
            s if s > 0.0 => s,
            s if s < 0.0 => f64::INFINITY,
            _ => self.born.elapsed().as_secs_f64().max(600.0),
        };
        // Never past the time of all the stages.
        let budget = budget.min((self.limit - self.spent - self.since.elapsed().as_secs_f64()).max(0.0));
        // Nor does a net of thousands of links go on past it.
        self.stop = 1.0;
        let mut told = Instant::now();
        let mut left_out = 0;
        let over = |t0: &Instant| t0.elapsed().as_secs_f64() > budget;
        // On many cores the nets of a batch are first tried side by side, each on a copy of the
        // router as the batch found it; only those that gained there are tried here for good.
        // The batch is the same on every machine, so the result does not hang on the cores.
        let threads = self.rescue_threads();
        let mut side = 0;
        // What a try finds hangs on the copper alone: a net tried in vain is not tried again
        // before another gains. `state` counts the gains, `vain` has the count each was tried at.
        let mut state = 0usize;
        let mut vain = vec![usize::MAX; self.nets.len()];
        'rounds: for round in 0..3 {
            let mut open: Vec<usize> = (0..self.nets.len()).filter(|&ni| self.nets[ni].missing > 0).collect();
            open.sort_by(|&a, &b| self.nets[a].len_est.total_cmp(&self.nets[b].len_est).then(a.cmp(&b)));
            let mut progress = false;
            let mut i = 0;
            while i < open.len() {
                if over(&t0) {
                    left_out = open.len() - i;
                    break 'rounds;
                }
                // A line now and then, so that a long rescue is seen to work.
                if told.elapsed().as_secs() >= 30 {
                    told = Instant::now();
                    let st = self.stat("rescuing", round + 1, won, i, open.len(), t0);
                    if !cb(self, &st) {
                        break 'rounds;
                    }
                }
                let batch = &open[i..(i + RESCUE_BATCH).min(open.len())];
                let fresh: Vec<usize> = batch.iter().copied().filter(|&ni| vain[ni] != state).collect();
                let beside = threads > 1 && batch.len() > 1;
                let seen = if beside { self.rescue_side_by_side(&fresh, threads, &t0, budget) } else { vec![None; fresh.len()] };
                let found = state;
                for (j, &ni) in batch.iter().enumerate() {
                    let asked = fresh.iter().position(|&nj| nj == ni);
                    // Side by side a batch is judged by the copper it found; one after another
                    // each net by the copper as it stands.
                    let answered = if beside { asked.is_none() } else { vain[ni] == state };
                    if answered {
                        continue;
                    }
                    if let Some((false, walled)) = asked.and_then(|f| seen[f]) {
                        vain[ni] = found;
                        // Tried on the side and nothing gained: what it said of fixed copper stands.
                        tried += 1;
                        side += 1;
                        self.note_walled(ni, walled);
                        continue;
                    }
                    if j > 0 && over(&t0) {
                        left_out = open.len() - i - j;
                        break 'rounds;
                    }
                    tried += 1;
                    if self.rescue_net(ni, &t0, budget).0 {
                        won += 1;
                        progress = true;
                        state += 1;
                    } else {
                        vain[ni] = state;
                    }
                }
                i += batch.len();
            }
            if !progress {
                break;
            }
        }
        if threads > 1 && tried > 0 {
            self.rescue_side = (threads, side, tried);
        }
        self.pres = pres;
        self.hist_w = hist_w;
        if left_out > 0 {
            self.warnings.push(format!("rescue stopped after {:.0} s, its budget: {left_out} net(s) with links open not tried again; route --rest goes on from here, --rescue-seconds S gives it more time (none = no limit)", t0.elapsed().as_secs_f64()));
        }
        self.stop = f64::INFINITY;
        // Whatever happened above, nothing leaves here lying across another net.
        self.legalize(cb);
        if tried > 0 {
            let st = self.stat("rescue", 1, won, 0, 0, t0);
            self.stats.push(st.clone());
            cb(self, &st);
        }
    }

    /// Pads named for a via in the pad whose via was given before routing and is not in the
    /// board: no track came to it. With each, whether its net stayed open (true), or was joined
    /// without the via.
    pub fn in_pad_unused(&self) -> Vec<(String, bool)> {
        // FLUVA's: those that went, their nets joined without them.
        if self.carried.is_some() {
            return self.in_pad_joined.iter().map(|w| (w.clone(), false)).collect();
        }
        let mut out = Vec::new();
        for (ni, ti, name) in &self.in_pad_named {
            let ns = &self.nets[*ni];
            let used = match &ns.terms[*ti].fan {
                None => false,
                Some(fan) => {
                    let cells: std::collections::HashSet<u32> = ns.paths.iter().flat_map(|p| p.nodes.iter().cloned()).collect();
                    let (via, upto) = self.fan_use(ns, fan, &cells);
                    via || upto > 0
                }
            };
            if !used {
                out.push((name.clone(), ns.missing > 0));
            }
        }
        out
    }

    /// How far the escape of a pad is in use: the via, and the stub up to this cell.
    fn fan_use(&self, ns: &NetState, fan: &Fan, used: &std::collections::HashSet<u32>) -> (bool, usize) {
        let via_cell = *fan.stub.last().unwrap() as usize % self.plane;
        let via = (ns.plane && self.fan_on_plane(ns.net as u16, fan)) || (fan.span.0..=fan.span.1).any(|l| l != fan.layer && used.contains(&((l * self.plane + via_cell) as u32)));
        let upto = if via { fan.stub.len() - 1 } else { (0..fan.stub.len()).rev().find(|&i| used.contains(&fan.stub[i])).unwrap_or(0) };
        (via, upto)
    }

    /// Escapes that no track came to use give their room back, and the nets that did not get
    /// through try once more on the freed ground.
    fn release_fans(&mut self, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) {
        let Some((base_t, base_v)) = &self.base else { return };
        let t0 = Instant::now();
        let mut keep: Vec<(usize, u16, Fan)> = Vec::new();
        let mut drop: Vec<(usize, usize)> = Vec::new();
        for (ni, ns) in self.nets.iter().enumerate() {
            let used: std::collections::HashSet<u32> = ns.paths.iter().flat_map(|p| p.nodes.iter().cloned()).collect();
            for (ti, term) in ns.terms.iter().enumerate() {
                let Some(fan) = &term.fan else { continue };
                let (via, upto) = self.fan_use(ns, fan, &used);
                // A net that is still open keeps its escapes: its pads need them most.
                if via || upto > 0 || ns.missing > 0 {
                    keep.push((ns.k, ns.net as u16, fan.clone()));
                } else {
                    drop.push((ni, ti));
                }
            }
        }
        self.fans_used = keep.len();
        if drop.is_empty() {
            return;
        }
        self.hard_t = base_t.clone();
        self.hard_v = base_v.clone();
        let grid = Grid { nx: self.nx, ny: self.ny, x0: self.x0, y0: self.y0, g: self.g };
        for (k, owner, fan) in &keep {
            stamp_fan(&grid, &mut self.hard_t, &mut self.hard_v, &self.sizes, self.plane, (*k, *owner, fan.layer), (fan.a, fan.v), fan.span, self.hole_to_hole);
        }
        self.laser_maps();
        for &(ni, ti) in &drop {
            let term = &mut self.nets[ni].terms[ti];
            if let Some(fan) = term.fan.take() {
                for &c in &fan.stub {
                    self.fdir[c as usize] = 0;
                }
            }
            term.cells.truncate(term.pad_cells);
        }
        let failed: Vec<usize> = (0..self.nets.len()).filter(|&ni| self.nets[ni].missing > 0).collect();
        if failed.is_empty() {
            return;
        }
        self.hist_w = 0.0;
        self.stop = 0.9;
        let mut won = 0;
        for &ni in &failed {
            if self.late(0.85) {
                self.tell_late("while the open nets were tried on the room of unused escapes");
                break;
            }
            let old_paths = self.nets[ni].paths.clone();
            let old_missing = self.nets[ni].missing;
            self.ripup(ni);
            self.route_net(ni, true);
            if self.nets[ni].missing < old_missing {
                won += 1;
            } else {
                self.nets[ni].paths = old_paths;
                self.nets[ni].missing = old_missing;
            }
            self.stamp(ni);
        }
        self.stop = f64::INFINITY;
        self.hist_w = 1.0;
        let st = self.stat("release", 1, won, 0, 0, t0);
        self.stats.push(st.clone());
        cb(self, &st);
    }

    /// Take out nets until nothing overlaps, then put them back around what stayed.
    fn legalize(&mut self, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) {
        let t0 = Instant::now();
        let (mut ripped, mut had) = (Vec::new(), Vec::new());
        loop {
            let mut worst = (0usize, usize::MAX);
            for ni in 0..self.nets.len() {
                let c = self.conflicts(ni, false);
                if c > worst.0 {
                    worst = (c, ni);
                }
            }
            if worst.0 == 0 {
                break;
            }
            had.push((worst.1, self.nets[worst.1].paths.clone(), self.nets[worst.1].missing));
            self.ripup(worst.1);
            ripped.push(worst.1);
        }
        if ripped.is_empty() {
            return;
        }
        ripped.sort_by(|&a, &b| self.nets[a].len_est.total_cmp(&self.nets[b].len_est).then(a.cmp(&b)));
        self.hist_w = 0.0;
        self.stop = 0.8;
        for (done, &ni) in ripped.iter().enumerate() {
            if self.late(0.75) {
                // Without a try: each keeps those of its paths that run into nobody.
                for &left in &ripped[done..] {
                    if let Some((_, paths, missing)) = had.iter().find(|h| h.0 == left) {
                        self.keep_clear(left, paths, *missing);
                    }
                }
                self.tell_late(&format!("while the nets taken out were put back, {} of them not tried", ripped.len() - done));
                break;
            }
            self.route_net(ni, true);
            self.stamp(ni);
        }
        self.stop = f64::INFINITY;
        self.hist_w = 1.0;
        let st = self.stat("legalize", 1, ripped.len(), 0, 0, t0);
        self.stats.push(st.clone());
        cb(self, &st);
    }

    /// Stage two: re-route net after net around the others with the direction rule relaxed and
    /// vias dearer. A new route is kept when it connects at least as much and costs less.
    pub fn optimize(&mut self, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) {
        // Stage two re-routes on the grid: a carrier has none, and its copper stays as it is.
        if self.carried.is_some() {
            return;
        }
        self.since = Instant::now();
        self.set_costs(self.p.opt_dir_penalty, self.p.opt_via_cost);
        self.hist_w = 0.0;
        self.shy_now = self.p.shy as f32;
        let via_w = self.via_cells as f64;
        let mut order: Vec<usize> = (0..self.nets.len()).collect();
        order.sort_by(|&a, &b| self.nets[b].len_est.total_cmp(&self.nets[a].len_est).then(a.cmp(&b)));
        for pass in 0..self.p.optimize_passes {
            let t0 = Instant::now();
            let mut improved = 0;
            for &ni in &order {
                if self.late(0.95) {
                    self.tell_late(&format!("in pass {} of tidying the tracks", pass + 1));
                    break;
                }
                let old_paths = self.nets[ni].paths.clone();
                let old_missing = self.nets[ni].missing;
                let (ol, ov) = self.path_metric(&old_paths);
                self.ripup(ni);
                // With the net's own copper out of the maps: what its old way cost in wishes.
                let ow = self.wish_metric(ni, &old_paths) + self.pour_metric(ni, &old_paths);
                self.route_net(ni, true);
                let (nl, nv) = self.path_metric(&self.nets[ni].paths);
                let nw = self.wish_metric(ni, &self.nets[ni].paths) + self.pour_metric(ni, &self.nets[ni].paths);
                let new_missing = self.nets[ni].missing;
                let better = new_missing < old_missing || (new_missing == old_missing && nl + nv as f64 * via_w + nw < ol + ov as f64 * via_w + ow - 1e-6);
                if better {
                    improved += 1;
                } else {
                    self.nets[ni].paths = old_paths;
                    self.nets[ni].missing = old_missing;
                }
                self.stamp(ni);
            }
            let st = self.stat("optimize", pass + 1, improved, 0, 0, t0);
            self.stats.push(st.clone());
            if !cb(self, &st) || improved == 0 || self.late(0.95) {
                break;
            }
        }
        self.shy_now = 0.0;
        self.rescue(cb);
        self.spent += self.since.elapsed().as_secs_f64();
    }

    /// What a net's way costs in wishes not kept: for every cell of it, the nets near by that
    /// its class would keep apart from, weighed as the search weighs them.
    fn wish_metric(&self, ni: usize, paths: &[Path]) -> f64 {
        let map = &self.wish_t[self.nets[ni].k];
        if map.is_empty() || self.shy_now <= 0.0 {
            return 0.0;
        }
        paths.iter().flat_map(|p| &p.nodes).map(|&n| map[n as usize].min(WISH_MOST) as f64).sum::<f64>() * self.shy_now as f64
    }

    /// What a net's way costs in other nets' pours crossed, as the search counts it.
    fn pour_metric(&self, ni: usize, paths: &[Path]) -> f64 {
        if self.poured.is_empty() {
            return 0.0;
        }
        let net = self.nets[ni].net as u16;
        paths.iter().flat_map(|p| &p.nodes).filter(|&&n| self.poured[n as usize] != FREE && self.poured[n as usize] != net).count() as f64 * self.p.cut_pour
    }

    fn pos(&self, node: u32) -> (usize, Pt) {
        let n = node as usize;
        let c = n % self.plane;
        (n / self.plane, Pt::new(self.x0 + (c % self.nx) as f64 * self.g, self.y0 + (c / self.nx) as f64 * self.g))
    }

    /// The routing as tracks and vias.
    /// The grid it works on: cells across, cells down, layers.
    pub fn grid_size(&self) -> (usize, usize, usize) {
        (self.nx, self.ny, self.nl)
    }

    /// Bytes its maps take: everything it holds per cell of the grid, and the rest roughly.
    pub fn bytes(&self) -> usize {
        fn v<T>(x: &[T]) -> usize {
            std::mem::size_of_val(x)
        }
        let vv = |x: &[Vec<u16>]| x.iter().map(|y| v(y)).sum::<usize>();
        let base = self.base.as_ref().map(|(t, w)| vv(t) + vv(w)).unwrap_or(0);
        vv(&self.hard_t)
            + vv(&self.hard_v)
            + vv(&self.occ_t)
            + vv(&self.occ_v)
            + vv(&self.wish_t)
            + v(&self.poured)
            + vv(&self.plane_owner)
            + base
            + v(&self.hist_t)
            + v(&self.hist_v)
            + v(&self.mark_t)
            + v(&self.mark_v)
            + v(&self.gcost)
            + v(&self.seen)
            + v(&self.closed)
            + v(&self.goal)
            + v(&self.parent)
            + v(&self.intree)
            + v(&self.tdir)
            + v(&self.fdir)
            + v(&self.vblock)
            + self.sharp.len() * 16
            + self.heap.capacity() * 8
    }

    /// The escapes this router planned before routing, whole, as copper: per pad, the stub from
    /// its middle out to the via (none for a via in the pad) and the via. The free router lays
    /// them before it routes and takes up those nothing came to; the grid router lays them as
    /// far as its paths used them (`emit`).
    pub fn escapes(&self) -> Vec<(Vec<Track>, Via)> {
        let mut out = Vec::new();
        for ns in &self.nets {
            let Size { w, vd, drill, .. } = self.sizes[ns.k];
            for term in &ns.terms {
                let Some(fan) = &term.fan else { continue };
                // The stub's ends as planned: grid points, but for a via FLUVA has in the middle
                // of a ball.
                let (l, first, last) = (fan.layer, fan.a, fan.v);
                let mut tracks = Vec::new();
                let from = term.fan_from(fan);
                if first.dist(from) > 1e-6 {
                    tracks.push(Track { a: from, b: first, width: w, layer: l, net: ns.net, locked: false });
                }
                if last.dist(first) > 1e-6 {
                    tracks.push(Track { a: first, b: last, width: w, layer: l, net: ns.net, locked: false });
                }
                out.push((tracks, Via { pos: last, dia: vd, drill, net: ns.net, span: self.via_span(fan.span), locked: false }));
            }
        }
        out
    }

    /// How many of the escapes were vias in pads, and why each pad named with `--in-pad` got
    /// none (`in_pad`, `in_pad_missed`): for a carrier, from the router that planned them.
    pub fn in_pad_of(&mut self, planner: &Router) {
        self.in_pad = planner.in_pad;
        self.in_pad_missed = planner.in_pad_missed.clone();
    }

    pub fn emit(&self) -> (Vec<Track>, Vec<Via>) {
        // A carrier has no paths to make copper of: it gives what the free router laid.
        if let Some(c) = &self.carried {
            return (c.tracks.clone(), c.vias.clone());
        }
        let mut tracks = Vec::new();
        let mut vias = Vec::new();
        let mut bends = Vec::new();
        for ns in &self.nets {
            self.emit_net(ns, &mut tracks, &mut vias, &mut bends);
        }
        self.unbend(&mut tracks, &vias, &bends);
        (tracks, vias)
    }

    /// A bend between the end of a kept stub and the grid is copper the grid does not count: one
    /// that comes too near the copper of another net is taken out again, and the grid point is
    /// met straight from the end of the stub, which the grid's own distances allow for.
    /// `bends`: the first of the two pieces of each bend in `tracks`; the second follows it.
    fn unbend(&self, tracks: &mut Vec<Track>, vias: &[Via], bends: &[usize]) {
        if bends.is_empty() {
            return;
        }
        let size: HashMap<usize, Size> = self.nets.iter().map(|ns| (ns.net, self.sizes[ns.k])).collect();
        let cl = |a: usize, b: usize| match (size.get(&a), size.get(&b)) {
            (Some(x), Some(y)) => x.gap(y),
            (x, y) => x.or(y).map_or(0.0, |s| s.cl),
        };
        // How far from a bend anything can matter, and the bends by where they lie.
        let far = self.sizes.iter().map(|s| s.cl + s.w.max(s.vk)).fold(0.0, f64::max) + 4.0 * self.g;
        let side = (4.0 * far).max(1.0);
        let key = |p: Pt| ((p.x / side).floor() as i64, (p.y / side).floor() as i64);
        let mut by_place: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        for (n, &i) in bends.iter().enumerate() {
            let k = tracks[i].b;
            let mut keys = [key(k + Pt::new(-far, -far)), key(k + Pt::new(far, -far)), key(k + Pt::new(-far, far)), key(k + Pt::new(far, far))].to_vec();
            keys.sort_unstable();
            keys.dedup();
            for q in keys {
                by_place.entry(q).or_default().push(n);
            }
        }
        let mut bad = vec![false; bends.len()];
        let legs = |tracks: &[Track], n: usize| (tracks[bends[n]].a, tracks[bends[n]].b, tracks[bends[n] + 1].b);
        for (ti, t) in tracks.iter().enumerate() {
            // The buckets the track passes through, a sample every half a bucket.
            let steps = (t.a.dist(t.b) / (side / 2.0)).ceil().max(1.0) as usize;
            let mut last = None;
            for s in 0..=steps {
                let q = key(t.a + (t.b - t.a) * (s as f64 / steps as f64));
                if last == Some(q) {
                    continue;
                }
                last = Some(q);
                for &n in by_place.get(&q).map(|v| v.as_slice()).unwrap_or(&[]) {
                    let i = bends[n];
                    if bad[n] || ti == i || ti == i + 1 || tracks[i].net == t.net || tracks[i].layer != t.layer {
                        continue;
                    }
                    let (a, k, c) = legs(tracks, n);
                    let need = cl(tracks[i].net, t.net) + (tracks[i].width + t.width) / 2.0 - 1e-6;
                    if dist_seg_seg(a, k, t.a, t.b) < need || dist_seg_seg(k, c, t.a, t.b) < need {
                        bad[n] = true;
                    }
                }
            }
        }
        for v in vias {
            for &n in by_place.get(&key(v.pos)).map(|v| v.as_slice()).unwrap_or(&[]) {
                let i = bends[n];
                let on = v.span.is_none_or(|(lo, hi)| (lo..=hi).contains(&tracks[i].layer));
                if bad[n] || tracks[i].net == v.net || !on {
                    continue;
                }
                let (a, k, c) = legs(tracks, n);
                let keep = size.get(&v.net).map_or(v.dia, |s| s.vk.max(v.dia));
                let need = cl(tracks[i].net, v.net) + (tracks[i].width + keep) / 2.0 - 1e-6;
                if dist_pt_seg(v.pos, a, k) < need || dist_pt_seg(v.pos, k, c) < need {
                    bad[n] = true;
                }
            }
        }
        let mut gone: Vec<usize> = Vec::new();
        for (_, &i) in bends.iter().enumerate().filter(|(n, _)| bad[*n]) {
            tracks[i].b = tracks[i + 1].b;
            gone.push(i + 1);
        }
        gone.sort_unstable();
        for i in gone.into_iter().rev() {
            tracks.remove(i);
        }
    }

    /// The copper of one net as it stands.
    fn emit_net(&self, ns: &NetState, tracks: &mut Vec<Track>, vias: &mut Vec<Via>, bends: &mut Vec<usize>) {
        let first_via = vias.len();
        self.emit_copper(ns, tracks, vias, bends);
        // A blind via that another of the net's vias goes on from, at the same point (a path
        // leaving the escape of a ball deeper down), is one via joining the layers of both.
        let mut i = first_via;
        while i < vias.len() {
            let found = (first_via..vias.len()).find(|&j| {
                j != i && vias[j].pos.dist(vias[i].pos) < 1e-6 && {
                    let ((a, b), (c, d)) = (vias[i].span.unwrap_or((0, self.nl - 1)), vias[j].span.unwrap_or((0, self.nl - 1)));
                    a <= d && c <= b
                }
            });
            match found {
                Some(j) => {
                    let ((a, b), (c, d)) = (vias[i].span.unwrap_or((0, self.nl - 1)), vias[j].span.unwrap_or((0, self.nl - 1)));
                    vias[i].span = self.via_span(self.span(a.min(c), b.max(d)));
                    vias.remove(j);
                    if j < i {
                        i -= 1;
                    }
                }
                None => i += 1,
            }
        }
        // Each via as the holes the fab makes it of: a laser hole of its own size, stacked on
        // a buried one, say.
        if let Some(h) = self.hdi.as_ref().filter(|h| !h.free) {
            let mine: Vec<Via> = vias.drain(first_via..).collect();
            for v in mine {
                let Some(span) = v.span else {
                    vias.push(v);
                    continue;
                };
                for (sp, dia, drill, _) in h.holes(span, (v.dia, v.drill)) {
                    vias.push(Via { span: self.via_span(sp), dia, drill, ..v.clone() });
                }
            }
        }
    }

    fn emit_copper(&self, ns: &NetState, tracks: &mut Vec<Track>, vias: &mut Vec<Via>, bends: &mut Vec<usize>) {
        {
            let Size { w, vd, drill, .. } = self.sizes[ns.k];
            // Escapes: the stub as far as it is used, the via when a track leaves from it on
            // another layer (always for a plane net, whose via is the connection).
            let used: std::collections::HashSet<u32> = ns.paths.iter().flat_map(|p| p.nodes.iter().cloned()).collect();
            // Entry stubs drawn so far. Off the pad a stub drawn twice would show: no pad copper
            // covers it.
            let mut drawn: std::collections::HashSet<(usize, u32)> = std::collections::HashSet::new();
            for term in &ns.terms {
                let Some(fan) = &term.fan else { continue };
                let (via_used, upto) = self.fan_use(ns, fan, &used);
                if !via_used && upto == 0 {
                    continue;
                }
                let (l, first) = self.pos(fan.stub[0]);
                // A pad smaller than its class's track is left through a neck: its escape among
                // the neighbouring pads is laid at the neck's width too, as a hand lays a dog-bone.
                let sw = term.neck.unwrap_or(w);
                let from = term.fan_from(fan);
                if first.dist(from) > 1e-6 {
                    tracks.push(Track { a: from, b: first, width: sw, layer: l, net: ns.net, locked: false });
                }
                if upto > 0 {
                    tracks.push(Track { a: first, b: self.pos(fan.stub[upto]).1, width: sw, layer: l, net: ns.net, locked: false });
                }
                if via_used {
                    vias.push(Via { pos: self.pos(fan.stub[upto]).1, dia: vd, drill, net: ns.net, span: self.via_span(fan.span), locked: false });
                }
            }
            for path in &ns.paths {
                let nodes = &path.nodes;
                let mut stub = |node: u32, term: Option<usize>| {
                    if let Some(t) = term {
                        // A track that ends on the pad itself is led to the pad's middle; one that
                        // ends on the pad's escape is connected already.
                        let term = &ns.terms[t];
                        if !term.cells.get(..term.pad_cells).is_some_and(|c| c.contains(&node)) || (term.entry && !drawn.insert((t, node))) {
                            return;
                        }
                        let (l, p) = self.pos(node);
                        let c = match &term.anchors {
                            Some(m) => *m.get(&node).unwrap_or(&p),
                            None => term.center,
                        };
                        let nw = term.neck.unwrap_or(w);
                        // A pad whose middle is too near the board's edge: the track ends where
                        // it came onto the pad's copper, clear of the edge (GitHub #31).
                        let at_edge = |a: Pt, e: Pt| self.edge.0.iter().any(|&(m, n)| dist_seg_seg(a, e, m, n) - nw / 2.0 < self.edge.1 - 1e-9);
                        if term.shape.sdf(p) <= -nw / 2.0 + 1e-6 && at_edge(c, p) && !at_edge(p, p) {
                            return;
                        }
                        if let Some(&k) = term.elbows.get(&node) {
                            bends.push(tracks.len());
                            tracks.push(Track { a: c, b: k, width: nw, layer: l, net: ns.net, locked: false });
                            tracks.push(Track { a: k, b: p, width: nw, layer: l, net: ns.net, locked: false });
                        } else if p.dist(c) > 1e-6 {
                            // From the middle to a cell at a slant: bent once inside the pad, so that
                            // both pieces go along the axes or at 45 degrees as a hand lays them.
                            // A neck was checked for room as the straight stub it is: a knee
                            // off the pad would lay copper nobody looked at.
                            match octilinear_knee(c, p).filter(|&k| self.knee && term.anchors.is_none() && term.shape.sdf(k) <= term.shape.sdf(p) + 1e-6 && (term.neck.is_none() || term.shape.sdf(k) <= 1e-6)) {
                                Some(k) => {
                                    tracks.push(Track { a: c, b: k, width: nw, layer: l, net: ns.net, locked: false });
                                    tracks.push(Track { a: k, b: p, width: nw, layer: l, net: ns.net, locked: false });
                                }
                                None => tracks.push(Track { a: c, b: p, width: nw, layer: l, net: ns.net, locked: false }),
                            }
                        }
                    }
                };
                stub(nodes[0], path.from);
                stub(nodes[nodes.len() - 1], path.to);
                let mut i = 0;
                while i + 1 < nodes.len() {
                    let d = nodes[i + 1] as i64 - nodes[i] as i64;
                    if d.unsigned_abs() as usize >= self.plane {
                        // Vias stacked at one grid point are one via, joining all their layers.
                        let c = nodes[i] as usize % self.plane;
                        let mut j = i + 1;
                        while j + 1 < nodes.len() && nodes[j + 1] as usize % self.plane == c {
                            j += 1;
                        }
                        let layers = nodes[i..=j].iter().map(|&n| n as usize / self.plane);
                        let (lo, hi) = layers.fold((self.nl, 0), |(lo, hi), l| (lo.min(l), hi.max(l)));
                        vias.push(Via { pos: self.pos(nodes[i]).1, dia: vd, drill, net: ns.net, span: self.via_span(self.span(lo, hi)), locked: false });
                        i = j;
                        continue;
                    }
                    let mut j = i + 1;
                    while j + 1 < nodes.len() && nodes[j + 1] as i64 - nodes[j] as i64 == d {
                        j += 1;
                    }
                    let (l, a) = self.pos(nodes[i]);
                    tracks.push(Track { a, b: self.pos(nodes[j]).1, width: w, layer: l, net: ns.net, locked: false });
                    i = j;
                }
            }
        }
    }

    /// Hear of every net as its copper changes: laid, laid anew or taken up (then with nothing).
    /// For showing the routing as it happens, track by track.
    pub fn set_tap(&mut self, tap: Option<Tap>) {
        self.tap = TapSlot(tap);
    }

    fn tell(&mut self, ni: usize) {
        let Some(mut tap) = self.tap.0.take() else { return };
        let (mut tracks, mut vias) = (Vec::new(), Vec::new());
        self.emit_net(&self.nets[ni], &mut tracks, &mut vias, &mut Vec::new());
        tap(self.nets[ni].net, tracks, vias);
        self.tap.0 = Some(tap);
    }

    /// Cells where two nets currently overlap, as board positions with their layer.
    pub fn conflict_points(&self) -> Vec<(usize, Pt)> {
        let mut v = Vec::new();
        for ns in &self.nets {
            for path in &ns.paths {
                for &n in &path.nodes {
                    if self.occ_t[ns.k][n as usize] >= 2 {
                        v.push(self.pos(n));
                    }
                }
            }
        }
        v
    }

    /// Change what stage two works with before calling [`Router::optimize`] again.
    pub fn set_optimize(&mut self, passes: usize, dir_penalty: f64, via_cost: f64) {
        self.p.optimize_passes = passes;
        self.p.opt_dir_penalty = dir_penalty;
        self.p.opt_via_cost = via_cost;
    }

    /// Nets that were handed to a plane.
    pub fn plane_nets(&self) -> Vec<usize> {
        self.nets.iter().filter(|n| n.plane).map(|n| n.net).collect()
    }

    /// Nets with connections that could not be made: (net, missing links).
    /// The links open now, after the board was changed past the routing (`--learn`'s vias beside
    /// walled pads): what `failed` says follows the board.
    pub fn settle_open(&mut self, open: &std::collections::HashMap<usize, usize>) {
        for n in &mut self.nets {
            n.missing = open.get(&n.net).copied().unwrap_or(0);
        }
    }

    pub fn failed(&self) -> Vec<(usize, usize)> {
        self.nets.iter().filter(|n| n.missing > 0).map(|n| (n.net, n.missing)).collect()
    }

    pub fn net_count(&self) -> usize {
        self.nets.len()
    }

    /// Which router this is the result of: the grid router's own, or a carrier of the free one's.
    pub fn kind(&self) -> RouterKind {
        if self.carried.is_some() {
            RouterKind::Free
        } else {
            RouterKind::Grid
        }
    }

    /// Why a net stayed open, in the free router's own words, where it gave any. None for the
    /// nets of the grid router and for those the free router gave no reason for: of them
    /// `walled` tells whether other nets or fixed copper were in the way.
    pub fn why_open(&self, net: usize) -> Option<&str> {
        self.carried.as_ref()?.why.iter().find(|w| w.0 == net).map(|w| w.1.as_str())
    }

    /// What the free router did, in the shape of a `Router`: a carrier. Everything that reads a
    /// routing's result (the lines a command prints, the picture of a round, the figures of a
    /// restore point) reads it off this type, so the free router's is put into it: its nets with
    /// their open links, its warnings, its steps, and the copper it laid, which `emit` gives
    /// back. There is no grid behind it (`grid_size` is 0 by 0, `bytes` 0), and `sample`,
    /// `negotiate` and `optimize` do nothing on it.
    ///
    /// The escapes and vias in pads are the grid router's: a carrier reports none, and every
    /// pad named with `--in-pad` as not given one.
    pub fn carrier(b: &Board, params: &RouteParams, out: crate::free::Outcome) -> Router {
        let nets: Vec<NetState> = out
            .nets
            .iter()
            .map(|n| NetState { net: n.net, k: 0, plane: n.plane, terms: Vec::new(), paths: Vec::new(), claims_t: Vec::new(), claims_v: Vec::new(), claims_w: Vec::new(), missing: n.missing, len_est: 0.0 })
            .collect();
        let why = out.nets.iter().filter(|n| n.missing > 0 && !n.why.is_empty()).map(|n| (n.net, n.why.clone())).collect();
        Router {
            knee: params.knee,
            edge: (Vec::new(), 0.0),
            nx: 0,
            ny: 0,
            nl: b.layers.len(),
            plane: 0,
            x0: 0.0,
            y0: 0.0,
            g: params.grid,
            p: params.clone(),
            roles: roles_for(b, params),
            sizes: Vec::new(),
            hard_t: Vec::new(),
            hard_v: Vec::new(),
            vl: 1,
            cov: Vec::new(),
            hdi: None,
            cov_holes: Vec::new(),
            hard_lv: Vec::new(),
            laser_dia: 0.0,
            band: 0,
            laser_edge: Vec::new(),
            occ_t: Vec::new(),
            occ_v: Vec::new(),
            wish_t: Vec::new(),
            poured: Vec::new(),
            shy_now: 0.0,
            hist_t: Vec::new(),
            hist_v: Vec::new(),
            mark_t: Vec::new(),
            mark_v: Vec::new(),
            mark_gen: 0,
            gcost: Vec::new(),
            seen: Vec::new(),
            closed: Vec::new(),
            goal: Vec::new(),
            parent: Vec::new(),
            sgen: 0,
            intree: Vec::new(),
            tgen: 0,
            tdir: Vec::new(),
            fdir: Vec::new(),
            sharp: HashMap::new(),
            vblock: Vec::new(),
            vgen: 0,
            disc_tt: Vec::new(),
            disc_tv: Vec::new(),
            disc_vt: Vec::new(),
            disc_vv: Vec::new(),
            disc_own: Vec::new(),
            disc_wt: Vec::new(),
            disc_wv: Vec::new(),
            disc_wt_near: Vec::new(),
            disc_wv_near: Vec::new(),
            off: [0; 8],
            mcost: Vec::new(),
            turn: [0.0; 5],
            via_cells: 0.0,
            pres: 0.0,
            hist_w: 1.0,
            heap: BinaryHeap::new(),
            nets,
            stats: out.stats,
            warnings: out.warnings,
            fans: 0,
            limit: time_limit(params.max_minutes),
            stop: f64::INFINITY,
            spent: 0.0,
            since: Instant::now(),
            born: Instant::now(),
            rescue_seconds: params.rescue_seconds,
            rescue_jobs: params.rescue_jobs,
            rescue_side: (0, 0, 0),
            may_miss: usize::MAX,
            pocket: Vec::new(),
            fans_used: 0,
            in_pad: 0,
            in_pad_missed: params.in_pad.iter().map(|w| format!("{w}: FLUVA sets no vias in pads")).collect(),
            in_pad_named: Vec::new(),
            in_pad_kept: Vec::new(),
            in_pad_joined: Vec::new(),
            centred: Default::default(),
            walled: out.walled,
            entries: 0,
            tap: TapSlot(None),
            plane_owner: Vec::new(),
            plane_layer: Vec::new(),
            plane_anywhere: Vec::new(),
            piece_net: Vec::new(),
            plane_skip: Vec::new(),
            base: None,
            hole_to_hole: b.rules.hole_to_hole,
            carried: Some(Carried { tracks: out.tracks, vias: out.vias, why }),
        }
    }
}

/// Order in which a net's pads join the tree: each next pad is the one nearest to those already in.
fn prim_order(terms: &[Term]) -> Vec<usize> {
    let live: Vec<usize> = (0..terms.len()).filter(|&t| !terms[t].cells.is_empty()).collect();
    if live.is_empty() {
        return live;
    }
    let mut order = vec![live[0]];
    let mut rest: Vec<usize> = live[1..].to_vec();
    let mut best: Vec<f64> = rest.iter().map(|&t| terms[t].center.dist(terms[live[0]].center)).collect();
    while !rest.is_empty() {
        let mut k = 0;
        for i in 1..rest.len() {
            if best[i] < best[k] {
                k = i;
            }
        }
        let t = rest.swap_remove(k);
        best.swap_remove(k);
        for (i, &u) in rest.iter().enumerate() {
            best[i] = best[i].min(terms[u].center.dist(terms[t].center));
        }
        order.push(t);
    }
    order
}

/// Route the board with the router the parameters ask for and put the result on it: the grid
/// router in both its stages, or the free router.
pub fn route(board: &mut Board, params: &RouteParams, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) -> Router {
    route_told(board, params, None, cb)
}

/// [`route`], telling `tap` of every net as its copper changes. The free router tells of no
/// single nets: with it the tap hears nothing, and the callback has the copper as it stands.
pub fn route_told(board: &mut Board, params: &RouteParams, tap: Option<Tap>, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) -> Router {
    let mut params = params.clone();
    clear_for(board, &mut params);
    let params = &params;
    // The free router takes the board from here, as the grid router would meet it, lays its own
    // copper and hands back a carrier.
    if params.router == RouterKind::Free {
        // A trial (PCB-389): the placement asked again of the GPU between stages of the routing.
        #[cfg(not(target_arch = "wasm32"))]
        if let (Some(st), false) = (crate::free::replace::staging(params), params.keep) {
            return crate::free::replace::route(board, params, &st, cb);
        }
        return crate::free::route(board, params, cb);
    }
    let mut r = Router::new(board, params);
    r.set_tap(tap);
    r.negotiate(cb);
    if params.optimize_passes > 0 {
        r.optimize(cb);
    }
    r.set_tap(None);
    let (tracks, vias) = r.emit();
    let kept = lay(board, params, tracks, vias);
    r.centred = centred(board, params, kept);
    r
}

/// The role of every copper layer in a routing with these parameters: the roles given, when there
/// is one for each layer, else [`default_roles`]. A board of nothing but planes has no layer
/// left for tracks: its layers are then all free.
pub fn roles_for(board: &Board, params: &RouteParams) -> Vec<LayerRole> {
    let nl = board.layers.len();
    let mut roles = if params.roles.len() == nl { params.roles.clone() } else { default_roles(board) };
    if roles.iter().all(|r| *r == LayerRole::Plane) {
        roles = vec![LayerRole::Any; nl];
    }
    roles
}

/// The plane layers among `roles`, one bit per copper layer.
pub fn plane_mask_of(roles: &[LayerRole]) -> u32 {
    (0..roles.len()).filter(|&l| roles[l] == LayerRole::Plane).fold(0u32, |m, l| m | (1 << l))
}

/// Whose pour covers each cell of the signal layers, for the pours a track would harm: a supply
/// area with no plane of its net to join what the track cuts apart. A pour over most of the board
/// (ground on a two-layer board) is crossed everywhere anyway and is left out, as are the pours of
/// nets a plane layer carries. Empty when there is none.
fn poured_over(b: &Board, grid: &Grid, keepouts: &[crate::board::Keepout], plane_mask: u32, nl: usize, plane: usize, weight: f64) -> Vec<u16> {
    let whole = b.bbox().area();
    let mut zones: Vec<&Zone> = b.zones.iter().filter(|z| z.net != 0 && z.net < ALL as usize && z.layers & !plane_mask != 0 && b.zone_layers(z.net) & plane_mask == 0 && z.area < 0.5 * whole).collect();
    if weight <= 0.0 || zones.is_empty() {
        return Vec::new();
    }
    zones.sort_by(|a, c| a.priority.cmp(&c.priority).then(c.area.total_cmp(&a.area)));
    let mut out = vec![FREE; plane * nl];
    for l in (0..nl).filter(|l| plane_mask & (1 << l) == 0) {
        let own = &mut out[l * plane..(l + 1) * plane];
        for z in zones.iter().filter(|z| z.layers & (1 << l) != 0) {
            for poly in &z.polys {
                grid.fill(own, poly, z.net as u16);
            }
        }
        for ko in keepouts.iter().filter(|k| k.no_pour && k.layers & (1 << l) != 0) {
            grid.fill(own, &ko.poly, FREE);
        }
    }
    out
}

/// The pours of [`poured_over`] for the router off the grid: how much of a piece of track runs
/// across another net's.
pub struct Pours {
    grid: Grid,
    map: Vec<u16>,
    /// Per layer: it has such a pour.
    on: Vec<bool>,
    weight: f64,
}

impl Pours {
    /// None where no pour counts, or the weight is 0.
    pub fn new(b: &Board, params: &RouteParams, roles: &[LayerRole]) -> Option<Pours> {
        let nl = b.layers.len();
        let bb = b.bbox();
        // Fine enough for the narrowest neck of a pour; coarser on a very large board.
        let g = POUR_CELL.max((bb.hi.x - bb.lo.x).max(bb.hi.y - bb.lo.y) / 4000.0);
        let side = |lo: f64, hi: f64| ((hi - lo) / g).ceil().max(0.0) as usize + 1;
        let grid = Grid { nx: side(bb.lo.x, bb.hi.x), ny: side(bb.lo.y, bb.hi.y), x0: bb.lo.x, y0: bb.lo.y, g };
        let plane = grid.nx * grid.ny;
        let map = poured_over(b, &grid, &b.abs_keepouts(), plane_mask_of(roles), nl, plane, params.cut_pour);
        if map.is_empty() {
            return None;
        }
        let on = map.chunks(plane).map(|l| l.iter().any(|&c| c != FREE)).collect();
        Some(Pours { grid, map, on, weight: params.cut_pour })
    }

    /// The share of a piece of track of `net` that runs across the pours of other nets.
    pub fn share(&self, net: usize, a: Pt, b: Pt, layer: usize) -> f64 {
        if !self.on.get(layer).copied().unwrap_or(false) {
            return 0.0;
        }
        let gr = &self.grid;
        let n = (a.dist(b) / gr.g).ceil().max(1.0) as usize;
        let own = &self.map[layer * gr.nx * gr.ny..];
        let across = (0..n)
            .filter(|&i| {
                let p = a + (b - a) * ((i as f64 + 0.5) / n as f64);
                let (x, y) = (((p.x - gr.x0) / gr.g).round(), ((p.y - gr.y0) / gr.g).round());
                if x < 0.0 || y < 0.0 || x >= gr.nx as f64 || y >= gr.ny as f64 {
                    return false;
                }
                let o = own[y as usize * gr.nx + x as usize];
                o != FREE && o as usize != net
            })
            .count();
        across as f64 / n as f64
    }

    /// What the pours add to the cost of a piece of track of cost `base`.
    pub fn more(&self, net: usize, a: Pt, b: Pt, layer: usize, base: f64) -> f64 {
        base * self.weight * self.share(net, a, b, layer)
    }
}

/// Whether a routing with these parameters leaves the net as it is: a net named to be skipped,
/// or, where the copper is kept, any net not named to be routed.
pub fn left_alone(params: &RouteParams, net: usize) -> bool {
    params.skip_nets.contains(&net) || (params.keep && !params.only_nets.contains(&net))
}

/// Whether a plane carries the net: named so by hand, or (unless turned off) with a zone on one
/// of the plane layers `plane_mask`. The pads of such a net are joined to the plane, not by
/// tracks to each other.
pub fn carried_by_plane(board: &Board, params: &RouteParams, plane_mask: u32, net: usize) -> bool {
    !params.in_pieces.contains(&net) && (params.plane_nets.contains(&net) || params.auto_planes && board.zone_layers(net) & plane_mask != 0)
}

/// The pads each net is taken to: per net, indexes into `pads` (the board's `abs_pads`). Left
/// out are pads on no net, holes without copper, and copper a footprint draws onto a pad of its
/// own (the rounded halves of a solder jumper): that is the pad, and no end of its own to take
/// a track to.
pub fn pads_by_net(board: &Board, pads: &[AbsPad]) -> Vec<Vec<usize>> {
    let mut by_net: Vec<Vec<usize>> = vec![Vec::new(); board.nets.len()];
    let drawn_on_pad = |ap: &AbsPad| {
        board.parts[ap.part].pads[ap.pad].name.is_empty()
            && pads.iter().any(|q| {
                q.part == ap.part
                    && q.net == ap.net
                    && q.layers & ap.layers != 0
                    && !board.parts[q.part].pads[q.pad].name.is_empty()
                    && (crate::silk::corners(&q.shape).iter().any(|c| ap.shape.sdf(*c) <= 1e-6) || crate::silk::corners(&ap.shape).iter().any(|c| q.shape.sdf(*c) <= 1e-6) || ap.shape.sdf(q.shape.c) <= 1e-6)
            })
    };
    for (i, ap) in pads.iter().enumerate() {
        if ap.net != NO_NET && ap.net < by_net.len() && ap.kind != PadKind::NpThru && !drawn_on_pad(ap) {
            by_net[ap.net].push(i);
        }
    }
    by_net
}

/// The nets a routing with these parameters takes on, by rising number, each with whether a
/// plane carries it: every net not left alone that has two pads to join, or, carried by a
/// plane, one. The grid router tells its nets by the same tests; it then drops those whose
/// pads the kept copper joins already, which a router sees only once it has read that copper.
pub fn nets_to_route(board: &Board, params: &RouteParams) -> Vec<(usize, bool)> {
    let plane_mask = plane_mask_of(&roles_for(board, params));
    let by_net = pads_by_net(board, &board.abs_pads());
    let mut out = Vec::new();
    for (net, pads) in by_net.iter().enumerate() {
        if left_alone(params, net) {
            continue;
        }
        let plane = carried_by_plane(board, params, plane_mask, net);
        if pads.len() >= if plane { 1 } else { 2 } {
            out.push((net, plane));
        }
    }
    out
}

/// Before routing: a routing that starts afresh takes up all copper but the locked, which stands
/// as copper of its net, and leaves out the nets their locked copper joins completely. Routing
/// only what is open (`keep`) takes up nothing here.
pub fn clear_for(board: &mut Board, params: &mut RouteParams) {
    if params.keep {
        return;
    }
    if board.tracks.iter().any(|t| t.locked) || board.vias.iter().any(|v| v.locked) {
        params.skip_nets.extend(board.locked_nets());
    }
    board.drop_copper();
}

/// After routing: the router's copper joins what stayed, which comes first. Returns how many
/// tracks stayed, for `centred`.
pub fn lay(board: &mut Board, params: &RouteParams, tracks: Vec<Track>, vias: Vec<Via>) -> usize {
    if !params.keep {
        board.drop_copper();
    }
    let kept = board.tracks.len();
    board.tracks.extend(tracks);
    board.vias.extend(vias);
    kept
}

/// The last step of stage two, on the board the router's copper has been put on: tracks to the
/// middle of the gaps they pass through. `kept` tracks at the head of the list are not the
/// router's and stay.
pub fn centred(board: &mut Board, params: &RouteParams, kept: usize) -> crate::centre::CentreReport {
    if !params.centre || params.optimize_passes == 0 {
        return Default::default();
    }
    crate::centre::centre(board, &crate::centre::CentreParams { first: kept, ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where nothing may overlap, a track does not begin at a grid point another net's copper
    /// has taken, though the point is its own terminal's (PCB-543).
    #[test]
    fn a_search_that_may_not_overlap_does_not_start_beside_other_copper() {
        let text = r#"(kicad_pcb (version 20241229) (generator "test") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) (net 0 "") (net 1 "A")
  (gr_rect (start 0 0) (end 20 10) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "t" (layer "F.Cu") (at 5 5) (property "Reference" "J1" (at 0 -2) (layer "F.SilkS")) (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "t" (layer "F.Cu") (at 15 5) (property "Reference" "J2" (at 0 -2) (layer "F.SilkS")) (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A"))))"#;
        let b = crate::kicad::parse(text).unwrap().0;
        let mut r = Router::new(&b, &RouteParams::default());
        let (net, k) = (r.nets[0].net as u16, r.nets[0].k);
        let (from, to) = (r.nets[0].terms[0].cells.clone(), r.nets[0].terms[1].cells.clone());
        let (taken, open) = (from[0], *from.last().unwrap());
        let full = [0, 0, r.nx as i32 - 1, r.ny as i32 - 1];
        r.occ_t[k][taken as usize] = 1;
        let mut go = |sources: &[u32], hard: bool| r.search(net, k, sources, Goal::Cells(&to), Pt::new(15.0, 5.0), hard, full);
        assert!(go(&[taken], false).is_ok(), "while nets negotiate it may");
        assert!(go(&[taken], true).is_err(), "in the end it may not");
        let path = go(&[taken, open], true).expect("the terminal's other points still serve");
        assert!(!path.contains(&taken));
    }

    /// A goal called shut in is one the search does not reach, whatever lies between, and one the
    /// search does not reach out of a small pocket is called so (PCB-584).
    #[test]
    fn a_goal_is_called_shut_in_only_where_the_search_fails() {
        let text = r#"(kicad_pcb (version 20241229) (generator "test") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) (net 0 "") (net 1 "A")
  (gr_rect (start 0 0) (end 12 6) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "t" (layer "F.Cu") (at 3 3) (property "Reference" "J1" (at 0 -2) (layer "F.SilkS")) (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "t" (layer "F.Cu") (at 9 3) (property "Reference" "J2" (at 0 -2) (layer "F.SilkS")) (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A"))))"#;
        let b = crate::kicad::parse(text).unwrap().0;
        let mut r = Router::new(&b, &RouteParams::default());
        let (net, k) = (r.nets[0].net as u16, r.nets[0].k);
        let (from, to) = (r.nets[0].terms[0].cells.clone(), r.nets[0].terms[1].cells.clone());
        let full = [0, 0, r.nx as i32 - 1, r.ny as i32 - 1];
        let mut dice = 7u64;
        let mut roll = move || {
            dice = dice.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (dice >> 33) % 100
        };
        let (mut shut, mut reached, mut missed) = (0, 0, 0);
        for round in 0..300 {
            // Other nets' copper strewn about, thinner and thicker.
            let share = 35 + round % 40;
            r.occ_t[k].iter_mut().for_each(|o| *o = (roll() < share) as _);
            r.occ_v[k].iter_mut().for_each(|o| *o = (roll() < 90) as _);
            r.vgen += 1;
            let called = r.shut_in(net, k, &from, &to);
            let found = r.search(net, k, &from, Goal::Cells(&to), Pt::new(9.0, 3.0), true, full).is_ok();
            assert!(!(called && found), "round {round}: called shut in, and the search got there");
            shut += called as usize;
            reached += found as usize;
            missed += (!called && !found) as usize;
        }
        assert!(shut > 50 && reached > 50, "both are met: {shut} shut in, {reached} reached, {missed} not told");
    }
}
