// SPDX-License-Identifier: Apache-2.0
//! Many branches of one board at once: the same board placed with different seeds, or routed with
//! different parameters, each branch on its own processor core, and the results ranked.
//!
//! A branch is a job: the board, the project settings and the parameters go in, the finished board
//! and its figures come out. A job depends on nothing else, so it can as well run on another
//! machine (see `share`).

use crate::json::Json;
use crate::place::{self, PlaceParams};
use crate::rng::Rng;
use crate::route::{self, LayerRole, RouteParams, RouterKind};
use crate::{drc, kicad, project};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Instant;

/// Boards with more grid cells than this are not taken: a guard for machines that lend their time.
pub const MAX_CELLS: f64 = 150e6;

#[derive(Clone, Debug)]
pub struct Job {
    pub n: usize,
    /// Which of the run's boards the branch starts from.
    pub board: usize,
    /// What sets this branch apart, for people.
    pub label: String,
    /// Place first, with these parameters. Without it the placement on the board stays.
    pub place: Option<PlaceParams>,
    pub route: RouteParams,
}

pub struct Outcome {
    /// The finished board as a KiCad file.
    pub board: String,
    pub metrics: Json,
}

fn nums(v: &[usize]) -> Json {
    Json::Arr(v.iter().map(|&n| n.into()).collect())
}

pub fn route_to_json(p: &RouteParams) -> Json {
    Json::obj(vec![
        ("router", p.router.name().into()),
        ("grid", p.grid.into()),
        ("max_iter", p.max_iter.into()),
        ("via_cost", p.via_cost.into()),
        ("turn_cost", p.turn_cost.into()),
        ("dir_penalty", p.dir_penalty.into()),
        ("pres_start", p.pres_start.into()),
        ("pres_mul", p.pres_mul.into()),
        ("hist_inc", p.hist_inc.into()),
        ("patience", p.patience.into()),
        ("layers", Json::Arr(p.roles.iter().map(|r| r.name().into()).collect())),
        ("plane_nets", nums(&p.plane_nets)),
        ("auto_planes", p.auto_planes.into()),
        ("skip_nets", nums(&p.skip_nets)),
        ("passes", p.optimize_passes.into()),
        ("opt_dir_penalty", p.opt_dir_penalty.into()),
        ("opt_via_cost", p.opt_via_cost.into()),
        ("fanout_pitch", p.fanout_pitch.into()),
        ("shy", p.shy.into()),
        ("cut_pour", p.cut_pour.into()),
        ("blind", p.blind.into()),
        ("hdi", p.vias.as_ref().map(|h| h.name.clone()).unwrap_or_else(|| p.vias_spec.clone()).as_str().into()),
        ("rest", p.keep.into()),
        ("in_pad", Json::Arr(p.in_pad.iter().map(|s| s.as_str().into()).collect())),
        ("rescue_seconds", p.rescue_seconds.into()),
        ("max_minutes", p.max_minutes.into()),
        ("rescue_jobs", p.rescue_jobs.into()),
        ("centre", p.centre.into()),
        ("axial", p.axial.into()),
        ("knee", p.knee.into()),
        ("layer_cost", Json::Arr(p.layer_cost.iter().map(|&f| f.into()).collect())),
    ])
}

pub fn route_from_json(j: &Json) -> Result<RouteParams, String> {
    let mut p = RouteParams::default();
    let num = |k: &str| j.get(k).and_then(|v| v.as_f64());
    let ids = |k: &str| j.get(k).map(|v| v.as_arr().iter().filter_map(|x| x.as_f64()).map(|x| x as usize).collect::<Vec<_>>());
    macro_rules! take {
        ($field:ident, $key:expr) => {
            if let Some(v) = num($key) {
                p.$field = v as _;
            }
        };
    }
    // A job written before there were two routers names none: the grid router made it. One that
    // names a router this pcbcraft does not have is not routed with another.
    if let Some(r) = j.get("router") {
        p.router = r.as_str().and_then(RouterKind::parse).ok_or_else(|| "job: unknown router".to_string())?;
    }
    take!(grid, "grid");
    take!(max_iter, "max_iter");
    take!(via_cost, "via_cost");
    take!(turn_cost, "turn_cost");
    take!(dir_penalty, "dir_penalty");
    take!(pres_start, "pres_start");
    take!(pres_mul, "pres_mul");
    take!(hist_inc, "hist_inc");
    take!(patience, "patience");
    take!(optimize_passes, "passes");
    take!(opt_dir_penalty, "opt_dir_penalty");
    take!(opt_via_cost, "opt_via_cost");
    take!(fanout_pitch, "fanout_pitch");
    take!(rescue_seconds, "rescue_seconds");
    take!(max_minutes, "max_minutes");
    take!(shy, "shy");
    take!(cut_pour, "cut_pour");
    let flag = |k: &str| j.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    p.blind = flag("blind");
    p.vias_spec = j.get("hdi").and_then(|v| v.as_str()).unwrap_or("").to_string();
    p.keep = flag("rest");
    // A job written before these were kept has neither: both are on unless said otherwise.
    p.centre = j.get("centre").and_then(|v| v.as_bool()).unwrap_or(true);
    p.axial = j.get("axial").and_then(|v| v.as_bool()).unwrap_or(true);
    p.knee = j.get("knee").and_then(|v| v.as_bool()).unwrap_or(true);
    p.layer_cost = j.get("layer_cost").map(|v| v.as_arr().iter().filter_map(|x| x.as_f64()).collect()).unwrap_or_default();
    p.in_pad = j.get("in_pad").map(|v| v.as_arr().iter().filter_map(|x| x.as_str()).map(str::to_string).collect()).unwrap_or_default();
    if let Some(l) = j.get("layers") {
        p.roles = l
            .as_arr()
            .iter()
            .map(|r| r.as_str().and_then(LayerRole::parse).ok_or_else(|| "job: unknown layer role".to_string()))
            .collect::<Result<_, _>>()?;
    }
    if let Some(v) = ids("plane_nets") {
        p.plane_nets = v;
    }
    if let Some(v) = ids("skip_nets") {
        p.skip_nets = v;
    }
    if let Some(v) = j.get("auto_planes").and_then(|v| v.as_bool()) {
        p.auto_planes = v;
    }
    if p.grid.is_nan() || p.grid < 0.01 {
        return Err("job: grid too fine".into());
    }
    Ok(p)
}

pub fn place_to_json(p: &PlaceParams) -> Json {
    Json::obj(vec![
        ("seed", (p.seed as usize).into()),
        ("effort", p.effort.into()),
        ("refine", p.refine.into()),
        ("spacing", p.spacing.into()),
        ("pin_space", p.pin_space.into()),
        ("grid", p.grid.into()),
        ("rotate", p.rotate.into()),
        ("fit", p.fit.into()),
        ("size", p.size.map_or(Json::Null, |(w, h)| Json::Arr(vec![w.into(), h.into()]))),
        ("corner", p.corner.map_or(Json::Null, |r| r.into())),
        ("utilization", p.utilization.into()),
        ("aspect", p.aspect.into()),
        ("edge_margin", p.edge_margin.into()),
        ("group", p.group_weight.into()),
        ("tie", p.tie_weight.into()),
        ("orient", p.orient_weight.into()),
        ("align", p.align_weight.into()),
        ("shy", p.shy.into()),
    ])
}

pub fn place_from_json(j: &Json) -> PlaceParams {
    let mut p = PlaceParams::default();
    let num = |k: &str| j.get(k).and_then(|v| v.as_f64());
    macro_rules! take {
        ($field:ident, $key:expr) => {
            if let Some(v) = num($key) {
                p.$field = v as _;
            }
        };
    }
    take!(seed, "seed");
    take!(effort, "effort");
    take!(refine, "refine");
    take!(spacing, "spacing");
    take!(pin_space, "pin_space");
    take!(grid, "grid");
    take!(utilization, "utilization");
    take!(aspect, "aspect");
    take!(edge_margin, "edge_margin");
    take!(group_weight, "group");
    take!(tie_weight, "tie");
    take!(orient_weight, "orient");
    take!(align_weight, "align");
    take!(shy, "shy");
    if let Some(v) = j.get("rotate").and_then(|v| v.as_bool()) {
        p.rotate = v;
    }
    if let Some(v) = j.get("fit").and_then(|v| v.as_bool()) {
        p.fit = v;
    }
    p.corner = j.get("corner").and_then(|v| v.as_f64()).filter(|r| *r >= 0.0).or(p.corner);
    if let Some([w, h]) = j.get("size").map(|s| s.as_arr()).and_then(|a| <&[Json; 2]>::try_from(a).ok()) {
        if let (Some(w), Some(h)) = (w.as_f64(), h.as_f64()) {
            p.size = Some((w, h));
        }
    }
    p
}

impl Job {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("n", self.n.into()),
            ("board", self.board.into()),
            ("label", self.label.clone().into()),
            ("place", self.place.as_ref().map_or(Json::Null, place_to_json)),
            ("route", route_to_json(&self.route)),
        ])
    }

    pub fn from_json(j: &Json) -> Result<Job, String> {
        Ok(Job {
            n: j.get("n").and_then(|v| v.as_f64()).ok_or("job: no number")? as usize,
            board: j.get("board").and_then(|v| v.as_f64()).unwrap_or(0.0) as usize,
            label: j.get("label").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            place: j.get("place").filter(|p| p.get("seed").is_some()).map(place_from_json),
            route: route_from_json(j.get("route").ok_or("job: no routing parameters")?)?,
        })
    }
}

fn short(v: f64) -> String {
    crate::sexpr::fmt_num((v * 1000.0).round() / 1000.0)
}

/// `n` branches from one starting point. With placement the branches differ by seed: every seed
/// gives another placement, and the routing parameters stay the same so that the placements can
/// be compared. Without it the placement stays and the routing parameters vary. The first branch
/// is always the starting point itself.
pub fn variants(n: usize, route: &RouteParams, place: Option<&PlaceParams>, seed: u64, copper: usize) -> Vec<Job> {
    let mut jobs = Vec::new();
    if let Some(pp) = place {
        for i in 0..n {
            let mut p = pp.clone();
            p.seed = pp.seed + i as u64;
            jobs.push(Job { n: i, board: 0, label: format!("seed {}", p.seed), place: Some(p), route: route.clone() });
        }
        return jobs;
    }
    jobs.push(Job { n: 0, board: 0, label: "as given".into(), place: None, route: route.clone() });
    let mut seen: HashSet<String> = HashSet::new();
    seen.insert(String::new());
    let mut rng = Rng::new(seed ^ 0x4252_414E_4348);
    let mut tries = 0;
    while jobs.len() < n && tries < n * 50 {
        tries += 1;
        let (r, label) = vary(route, &mut rng, 6, copper);
        if seen.insert(label.clone()) {
            jobs.push(Job { n: jobs.len(), board: 0, label, place: None, route: r });
        }
    }
    jobs
}

/// Routing parameters a few steps away: each of the first `count` knobs is drawn anew from its
/// choices, which include the value it has. The label says what changed. On a board of two
/// copper layers one side may cost more, so that the copper keeps to the other where it can: a
/// board of leaded parts is routed by hand on the side they are soldered on, and the style says
/// which comes out better.
fn vary(route: &RouteParams, rng: &mut Rng, count: usize, copper: usize) -> (RouteParams, String) {
    let other_fanout = if route.fanout_pitch > 0.0 { 0.0 } else { 0.8 };
    let mut r = route.clone();
    let mut what = Vec::new();
    let mut pick = |name: &str, base: f64, choices: &[f64], rng: &mut Rng| -> f64 {
        let v = choices[rng.below(choices.len())];
        if (v - base).abs() > 1e-9 {
            what.push(format!("{name} {}", short(v)));
        }
        v
    };
    let mut side_what = None;
    let all: Vec<usize> = (0..if copper == 2 { 6 } else { 5 }).collect();
    let mut knobs = all.clone();
    for i in (1..knobs.len()).rev() {
        knobs.swap(i, rng.below(i + 1));
    }
    if count >= knobs.len() {
        knobs = all; // all of them: in the order the labels read best
    }
    for &k in knobs.iter().take(count) {
        match k {
            0 => r.via_cost = pick("via", route.via_cost, &[route.via_cost, 1.0, 2.0, 3.0, 4.0], rng),
            1 => r.dir_penalty = pick("direction", route.dir_penalty, &[route.dir_penalty, 0.25, 0.5, 1.0, 1.5, 2.0], rng),
            2 => r.pres_mul = pick("pressure", route.pres_mul, &[route.pres_mul, 1.3, 1.5, 1.8], rng),
            3 => r.turn_cost = pick("turn", route.turn_cost, &[route.turn_cost, route.turn_cost * 0.5, route.turn_cost * 2.0], rng),
            4 => r.fanout_pitch = pick("escapes up to pitch", route.fanout_pitch, &[route.fanout_pitch, other_fanout], rng),
            _ => {
                let sides: [(&str, Vec<f64>); 4] = [("", route.layer_cost.clone()), ("front", vec![1.5, 1.0]), ("back", vec![1.0, 1.5]), ("front", vec![2.0, 1.0])];
                let (side, cost) = &sides[rng.below(sides.len())];
                if *cost != route.layer_cost {
                    r.layer_cost = cost.clone();
                    let f = cost.iter().cloned().fold(1.0, f64::max);
                    side_what = Some(if side.is_empty() { "both sides alike".to_string() } else { format!("{side} costs {}", short(f)) });
                }
            }
        }
    }
    what.extend(side_what);
    (r, what.join(", ").replace("escapes up to pitch 0", "no escapes"))
}

/// The next generation: `count` branches bred from the survivors in turn. `parents` gives, for
/// each survivor, its place among the run's boards and the job that made it. With placement a
/// child is its parent's placement shaken a little and routed again; without it, its parent's
/// routing parameters with a knob or two turned. `first` is the number of the first child. `tried`
/// remembers every set of routing parameters used so far, so that none is run twice.
pub fn children(
    count: usize,
    parents: &[(usize, &Job)],
    placing: Option<&PlaceParams>,
    generation: usize,
    first: usize,
    seed: u64,
    tried: &mut HashSet<String>,
    copper: usize,
) -> Vec<Job> {
    let mut rng = Rng::new(seed ^ 0x4556_4F4C ^ ((generation as u64) << 32));
    let mut jobs = Vec::new();
    let mut tries = 0;
    while jobs.len() < count && !parents.is_empty() && tries < count * 50 {
        tries += 1;
        let (board, parent) = parents[jobs.len() % parents.len()];
        let n = first + jobs.len();
        match placing {
            Some(base) => {
                let mut p = parent.place.clone().unwrap_or_else(|| base.clone());
                // The parent's board has its outline; the child only moves parts within it.
                p.fit = false;
                p.size = None;
                p.refine = [0.6, 0.7, 0.8, 0.9][rng.below(4)];
                p.seed = rng.next_u64() >> 40;
                let label = format!("from {}: shaken from {} %, seed {}", parent.n, (p.refine * 100.0).round(), p.seed);
                jobs.push(Job { n, board, label, place: Some(p), route: parent.route.clone() });
            }
            None => {
                let (r, what) = vary(&parent.route, &mut rng, 2, copper);
                if !tried.insert(route_to_json(&r).write()) {
                    continue;
                }
                jobs.push(Job { n, board: 0, label: format!("from {}: {what}", parent.n), place: None, route: r });
            }
        }
    }
    jobs
}

/// Run one branch. `stop` ends it early; what it has by then is still returned.
pub fn run(board_src: &str, project_src: Option<&str>, job: &Job, stop: &AtomicBool) -> Result<Outcome, String> {
    let t0 = Instant::now();
    let rules = project_src.and_then(|t| Json::parse(t).ok());
    let load = |src: &str| -> Result<_, String> {
        let (mut board, doc) = kicad::parse(src)?;
        if let Some(j) = &rules {
            kicad::rules_from_project(j, &mut board);
        }
        Ok((board, doc))
    };
    let (mut board, mut doc) = load(board_src)?;
    // Routing only what is open keeps the copper there is; otherwise the branch starts bare.
    let rest = job.route.keep && job.place.is_none();
    if !rest {
        board.drop_copper();
    }
    if let Some(pp) = &job.place {
        let mut pp = pp.clone();
        pp.weak_nets = board.zone_nets();
        let rep = place::place(&mut board, &pp, &mut |_, _| !stop.load(Ordering::Relaxed));
        let opts = kicad::SaveOptions { outline: rep.outline };
        // Through the file, as the separate commands do: the outline may have changed.
        let placed = kicad::to_string(&board, &doc, &opts);
        (board, doc) = load(&placed)?;
    }
    // The guard is against the grid router's maps; the free router has no grid to count.
    if job.route.router == RouterKind::Grid {
        let bb = board.bbox();
        let g = job.route.grid;
        let cells = (bb.w() / g) * (bb.h() / g) * board.layers.len() as f64;
        if cells > MAX_CELLS {
            return Err(format!("the board is too large for this grid ({:.0} million cells)", cells / 1e6));
        }
    }
    if job.route.roles.len() != board.layers.len() && !job.route.roles.is_empty() {
        return Err("job: layer roles do not match the board".into());
    }
    let go = &mut |_: &route::Router, _: &route::IterStat| !stop.load(Ordering::Relaxed);
    // The branches run side by side already: each rescues on one core.
    let rp = RouteParams { rescue_jobs: 1, ..job.route.clone() };
    let router = if rest { crate::rework::complete(&mut board, &rp, go).1 } else { Some(route::route(&mut board, &rp, go)) };
    if let Some(r) = &router {
        crate::link::lay_kept(&mut board, &r.in_pad_kept, &rp);
    }
    let mut m = figures(&board);
    m.set("seconds", ((t0.elapsed().as_secs_f64() * 10.0).round() / 10.0).into());
    m.set("escapes", router.map_or(0, |r| r.fans_used).into());
    Ok(Outcome { board: kicad::to_string(&board, &doc, &kicad::SaveOptions::default()), metrics: m })
}

/// The figures of a finished board, counted here. A result that came from another machine is
/// measured again before it is kept: the board is the evidence, not the figures sent with it.
pub fn measure(board_src: &str, project_src: Option<&str>) -> Result<Json, String> {
    let (mut board, _) = kicad::parse(board_src)?;
    if let Some(j) = project_src.and_then(|t| Json::parse(t).ok()) {
        kicad::rules_from_project(&j, &mut board);
    }
    Ok(figures(&board))
}

/// The figures of a board, with the names of the nets that stayed open: across many branches they
/// tell a net that is hard here from a net that was unlucky once.
fn figures(board: &crate::board::Board) -> Json {
    let rep = drc::check(board);
    let mut m = project::characterize(board, &rep);
    m.set("open_nets", Json::Arr(rep.unconnected.iter().map(|(n, _)| board.net_name(*n).into()).collect()));
    // Courtyards of two locked parts that overlap were put so by the designer: no branch can
    // change them, and they are not held against any.
    m.set("courtyard_fixed", rep.courtyard_fixed(board).into());
    m
}

/// The same, with a failure inside the engine turned into an error: one bad board must not take a
/// worker down.
pub fn run_guarded(board_src: &str, project_src: Option<&str>, job: &Job, stop: &AtomicBool) -> Result<Outcome, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(board_src, project_src, job, stop)))
        .unwrap_or_else(|_| Err("the engine failed on this branch".into()))
}

/// What a result is ranked by, smaller first: rule errors in the copper, then what is left for a
/// person to settle (open connections and overlapping courtyards), then copper (a via counted as
/// 2 mm of track). Between those, `better` puts the style first: results that pass alike are
/// set in order by how near a hand's their copper is (PCB-273).
pub fn score(m: &Json) -> (f64, f64, f64) {
    let n = |k: &str| m.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
    if m.get("error").is_some() {
        return (f64::INFINITY, f64::INFINITY, f64::INFINITY);
    }
    (n("clearance") + n("edge") + n("keepout"), n("unconnected_links") + n("courtyard") - n("courtyard_fixed"), n("track_mm") + 2.0 * n("vias"))
}

pub fn better(a: &Json, b: &Json) -> std::cmp::Ordering {
    let (x, y) = (score(a), score(b));
    // Whole points of style: a tenth more is no reason to take longer copper.
    let style = |m: &Json| m.get("style").and_then(|v| v.as_f64()).map(|s| s.round());
    let by_style = match (style(a), style(b)) {
        (Some(p), Some(q)) => q.total_cmp(&p),
        _ => std::cmp::Ordering::Equal,
    };
    x.0.total_cmp(&y.0).then(x.1.total_cmp(&y.1)).then(by_style).then(x.2.total_cmp(&y.2))
}

/// Run the jobs on `threads` cores of this machine. `done` hears of every branch as it finishes.
pub fn run_local(
    boards: &[String],
    project_src: Option<&str>,
    jobs: &[Job],
    threads: usize,
    stop: &AtomicBool,
    done: &mut dyn FnMut(&Job, &Result<Outcome, String>),
) -> Vec<Result<Outcome, String>> {
    let next = AtomicUsize::new(0);
    let mut results: Vec<Option<Result<Outcome, String>>> = jobs.iter().map(|_| None).collect();
    std::thread::scope(|s| {
        let (tx, rx) = mpsc::channel();
        for _ in 0..threads.clamp(1, jobs.len().max(1)) {
            let tx = tx.clone();
            let next = &next;
            s.spawn(move || loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= jobs.len() || stop.load(Ordering::Relaxed) {
                    break;
                }
                let r = match boards.get(jobs[i].board) {
                    Some(board) => run_guarded(board, project_src, &jobs[i], stop),
                    None => Err("job: no such board".into()),
                };
                if tx.send((i, r)).is_err() {
                    break;
                }
            });
        }
        drop(tx);
        for (i, r) in rx {
            done(&jobs[i], &r);
            results[i] = Some(r);
        }
    });
    results.into_iter().map(|r| r.unwrap_or_else(|| Err("stopped".into()))).collect()
}

/// Cores to use when nobody said: all but two, so the machine stays usable.
pub fn default_threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).saturating_sub(2).max(1)
}
