// SPDX-License-Identifier: Apache-2.0
//! Making a board better in the hours nobody needs the machine.
//!
//! A board is flagged (`pcbcraft optimise BOARD`), and from then on the service of the machine
//! works on it whenever it has cores to spare, without writing the board itself: what it finds
//! stays in the store until someone takes it.
//!
//! What is tried depends on how the board stands:
//!
//! - **Routed in full**: every net in turn is taken up and laid again with the rest of the board
//!   as it is (`route --link NET --anew`), all of them side by side. A net that came out better
//!   (fewer sharp corners, shorter, fewer vias; supply nets weigh more, and so does a track
//!   narrower than its class asks) is taken into the board, the best first, each widened where it
//!   then has room and checked on the board as it then is. Rounds follow until one gains nothing.
//! - **Links open**: the open ones are routed again with other parameters, and with a part or
//!   two near the trouble pushed a little aside first. The best board of a round is the start of
//!   the next.
//!
//! This file holds what is counted and planned; the runs themselves are commands of pcbcraft,
//! left with the service as branches or run here (`main.rs`).

use crate::board::Board;
use crate::geom::Pt;
use crate::drc::Report;
use crate::json::Json;
use crate::rng::Rng;

/// What a corner, a via and a millimetre of a supply net weigh, in millimetres of plain track.
#[derive(Clone, Debug)]
pub struct Weights {
    pub acute: f64,
    pub right: f64,
    pub via: f64,
    /// A millimetre of a net whose class asks for a wider track than the board's default.
    pub power: f64,
    /// How much a track narrower than its class asks counts for it: at 1 a millimetre counts as
    /// its resistance does (at half the width, as two), at 0 as any other.
    pub neck: f64,
    /// Whether the style a hand would rate the copper by (`pcbcraft style`) decides before the
    /// copper does: 1 it does, 0 only the copper counts.
    pub style: f64,
}

impl Default for Weights {
    fn default() -> Weights {
        Weights { acute: 10.0, right: 1.0, via: 3.0, power: 2.0, neck: 1.0, style: 1.0 }
    }
}

impl Weights {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![("acute", self.acute.into()), ("right", self.right.into()), ("via", self.via.into()), ("power", self.power.into()), ("neck", self.neck.into()), ("style", self.style.into())])
    }

    /// `acute=10,right=1,via=3,power=2,neck=1`, any of them.
    pub fn parse(text: &str) -> Result<Weights, String> {
        let mut w = Weights::default();
        for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (k, v) = part.split_once('=').ok_or_else(|| format!("--weights {part}: NAME=MM"))?;
            let v: f64 = v.trim().parse().ok().filter(|v: &f64| v.is_finite() && *v >= 0.0).ok_or_else(|| format!("--weights {part}: a number, zero or more"))?;
            match k.trim() {
                "acute" => w.acute = v,
                "right" => w.right = v,
                "via" => w.via = v,
                "power" => w.power = v,
                "neck" => w.neck = v,
                "style" => w.style = v,
                other => return Err(format!("--weights: acute, right, via, power, neck or style, not '{other}'")),
            }
        }
        Ok(w)
    }
}

/// How a board stands: open links first, then faults (fewer is better), then the style a hand
/// would rate it by (higher is better), then the copper as the weights count it (less is better).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cost {
    pub open: usize,
    pub faults: usize,
    /// `pcbcraft style`'s score, 0..100; 0 on every board when the style is not weighed.
    pub style: f64,
    pub copper: f64,
}

/// A gain smaller than this is no gain: the same route found again differs by rounding.
pub const EPS: f64 = 0.05;

/// Style points closer than this are alike, and the copper decides. One net laid again on a
/// board of a hundred moves the score by tenths.
pub const STYLE_EPS: f64 = 0.05;

impl Cost {
    pub fn better_than(&self, other: &Cost) -> bool {
        if (self.open, self.faults) != (other.open, other.faults) {
            return (self.open, self.faults) < (other.open, other.faults);
        }
        if (self.style - other.style).abs() >= STYLE_EPS {
            return self.style > other.style;
        }
        self.copper < other.copper - EPS
    }

    /// The order to try boards in, the best first; ties of style within its steps go by copper.
    pub fn order(&self, other: &Cost) -> std::cmp::Ordering {
        let step = |s: f64| -(s / STYLE_EPS).round() as i64;
        (self.open, self.faults, step(self.style)).cmp(&(other.open, other.faults, step(other.style))).then(self.copper.total_cmp(&other.copper))
    }
}

/// A net whose class asks for more than the board's default track: it carries current.
pub fn is_power(board: &Board, net: usize) -> bool {
    board.class_of(net).track_width > board.rules.track_width + 1e-6
}

/// Track length per net, mm.
pub fn lengths(board: &Board) -> Vec<f64> {
    let mut len = vec![0.0; board.nets.len().max(1)];
    for t in &board.tracks {
        if let Some(l) = len.get_mut(t.net) {
            *l += t.a.dist(t.b);
        }
    }
    len
}

/// How many times narrower than its net's class asks a track is: 1 at that width or wider.
fn thin(board: &Board, t: &crate::board::Track) -> f64 {
    let want = board.class_of(t.net).track_width;
    if t.width > 1e-6 && t.width < want - 1e-6 {
        want / t.width
    } else {
        1.0
    }
}

/// Track narrower than its net's class asks, per net, mm.
pub fn narrow(board: &Board) -> Vec<f64> {
    let mut len = vec![0.0; board.nets.len().max(1)];
    for t in board.tracks.iter().filter(|t| thin(board, t) > 1.0) {
        if let Some(l) = len.get_mut(t.net) {
            *l += t.a.dist(t.b);
        }
    }
    len
}

/// Widen what the board has for the net towards its class's width, where it lies and has room.
/// The net's tracks narrower than the class before, mm: nothing was asked of a net with none.
pub fn widen_net(board: &mut Board, net: usize) -> f64 {
    let was = narrow(board).get(net).copied().unwrap_or(0.0);
    if was > 1e-6 {
        crate::widen::widen(board, &[net], &crate::widen::Params::default());
    }
    was
}

/// How far past a pad's edge the copper that leaves it is kept when its net is laid again wide,
/// mm: each is tried. A short stub leaves more of the net to be laid wide; a long one keeps
/// more of a way out that the router may not find again.
pub const STUBS: [f64; 2] = [3.0, 6.0];

/// Take up the net's copper but for a stub out of each of its pads: the track that leaves a pad,
/// followed from the pad to `beyond` mm past its edge, round its corners, as far as a via, a
/// fork or its end. A track at the class's width has no place to stand on a pad smaller than
/// itself, and the router then lays the whole net at the default width; from a stub it lays the
/// net wide, and the way out from among the pads, the tightest of it, stays as it was laid.
/// Locked copper stays. How many stubs were left.
pub fn to_stubs(board: &mut Board, net: usize, beyond: f64) -> usize {
    use crate::board::{AbsPad, PadKind, Track};
    let pads: Vec<AbsPad> = board.abs_pads().into_iter().filter(|p| p.net == net).collect();
    let on = |p: &AbsPad, layer: usize| p.kind != PadKind::Smd || p.layers & (1 << layer) != 0;
    let own: Vec<Track> = board.tracks.iter().filter(|t| t.net == net && !t.locked).cloned().collect();
    let at_via = |p: Pt| board.vias.iter().any(|v| v.net == net && v.pos.dist(p) < 1e-4);
    // Of each track, how much is kept from its end a and from its end b, mm.
    let mut kept: Vec<(f64, f64)> = vec![(0.0, 0.0); own.len()];
    let mut stubs = 0;
    for (i, t) in own.iter().enumerate() {
        for from_a in [true, false] {
            let (inside, outside) = if from_a { (t.a, t.b) } else { (t.b, t.a) };
            let Some(pad) = pads.iter().find(|p| on(p, t.layer) && p.shape.sdf(inside) <= 1e-6) else { continue };
            let len = inside.dist(outside);
            if len < 1e-6 || pad.shape.sdf(outside) <= 1e-6 {
                continue;
            }
            // Where it leaves the pad, found by halving.
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..30 {
                let mid = (lo + hi) / 2.0;
                if pad.shape.sdf(inside + (outside - inside) * mid) <= 0.0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            stubs += 1;
            let (mut k, mut forward, mut left) = (i, from_a, hi * len + beyond);
            for _ in 0..own.len() {
                let l = own[k].a.dist(own[k].b);
                let part = if forward { &mut kept[k].0 } else { &mut kept[k].1 };
                *part = part.max(left.min(l));
                if left <= l {
                    break;
                }
                left -= l;
                // Round the corner, where the track goes on alone.
                let end = if forward { own[k].b } else { own[k].a };
                let next: Vec<(usize, bool)> = own.iter().enumerate().filter(|(j, o)| *j != k && o.layer == own[k].layer && (o.a.dist(end) < 1e-4 || o.b.dist(end) < 1e-4)).map(|(j, o)| (j, o.a.dist(end) < 1e-4)).collect();
                if next.len() != 1 || at_via(end) || pads.iter().any(|p| on(p, own[k].layer) && p.shape.sdf(end) <= 1e-6) {
                    break;
                }
                (k, forward) = next[0];
            }
        }
    }
    board.tracks.retain(|t| t.net != net || t.locked);
    for (t, (a, b)) in own.iter().zip(&kept) {
        let len = t.a.dist(t.b);
        if a + b >= len - 1e-6 && a + b > 0.0 {
            board.tracks.push(t.clone());
            continue;
        }
        if *a > 1e-6 {
            board.tracks.push(Track { b: t.a + (t.b - t.a) * (a / len), ..t.clone() });
        }
        if *b > 1e-6 {
            board.tracks.push(Track { a: t.b + (t.a - t.b) * (b / len), ..t.clone() });
        }
    }
    // A via stays where kept copper still ends in it.
    let ends: Vec<Pt> = board.tracks.iter().filter(|t| t.net == net).flat_map(|t| [t.a, t.b]).collect();
    board.vias.retain(|v| v.net != net || v.locked || ends.iter().any(|e| e.dist(v.pos) < 1e-4));
    stubs
}

pub fn cost(board: &Board, rep: &Report, w: &Weights) -> Cost {
    let copper: f64 = board.tracks.iter().map(|t| t.a.dist(t.b) * (1.0 + w.neck * (thin(board, t) - 1.0)) * if is_power(board, t.net) { w.power } else { 1.0 }).sum();
    let style = if w.style > 0.0 { crate::style::measure_with(board, rep).score } else { 0.0 };
    Cost { open: rep.missing_links(), faults: rep.violations.len(), style, copper: copper + w.acute * rep.acute_corners as f64 + w.right * rep.right_corners as f64 + w.via * rep.vias as f64 }
}

/// The nets worth laying again on a board routed in full, the most promising first: those with
/// sharp corners, then those with the most track narrower than their class asks, then the
/// supply nets, then the longest. A net without copper of its own that
/// may be taken up (none, or all of it locked) is left out.
pub fn relay_order(board: &Board, rep: &Report) -> Vec<usize> {
    let len = lengths(board);
    let mut free = vec![false; board.nets.len().max(1)];
    for t in board.tracks.iter().filter(|t| !t.locked) {
        if let Some(f) = free.get_mut(t.net) {
            *f = true;
        }
    }
    let mut sharp = vec![0usize; board.nets.len().max(1)];
    for c in &rep.corners {
        if let Some(s) = sharp.get_mut(c.net) {
            *s += if c.acute { 4 } else { 1 };
        }
    }
    let thin = narrow(board);
    let mut nets: Vec<usize> = (1..board.nets.len()).filter(|&n| free[n]).collect();
    nets.sort_by(|&a, &b| sharp[b].cmp(&sharp[a]).then(thin[b].total_cmp(&thin[a])).then(is_power(board, b).cmp(&is_power(board, a))).then(len[b].total_cmp(&len[a])).then(a.cmp(&b)));
    nets
}

/// Put the copper `from` has for the net named into `into`, in place of what `into` has for it.
/// Both are the same board but for their copper. False when one of them does not know the net.
pub fn take_net(into: &mut Board, from: &Board, name: &str) -> bool {
    let (Some(to_n), Some(from_n)) = (into.nets.iter().position(|n| n == name), from.nets.iter().position(|n| n == name)) else { return false };
    into.tracks.retain(|t| t.net != to_n);
    into.vias.retain(|v| v.net != to_n);
    into.tracks.extend(from.tracks.iter().filter(|t| t.net == from_n).map(|t| crate::board::Track { net: to_n, ..t.clone() }));
    into.vias.extend(from.vias.iter().filter(|v| v.net == from_n).map(|v| crate::board::Via { net: to_n, ..v.clone() }));
    true
}

/// A part pushed aside: by how much, mm.
#[derive(Clone, Debug, PartialEq)]
pub struct Nudge {
    pub part: String,
    pub dx: f64,
    pub dy: f64,
}

impl Nudge {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![("part", self.part.as_str().into()), ("dx", self.dx.into()), ("dy", self.dy.into())])
    }

    pub fn from_json(j: &Json) -> Option<Nudge> {
        Some(Nudge { part: j.get("part")?.as_str()?.to_string(), dx: j.get("dx")?.as_f64()?, dy: j.get("dy")?.as_f64()? })
    }

    pub fn label(list: &[Nudge]) -> String {
        list.iter().map(|n| format!("{} {:+.1},{:+.1}", n.part, n.dx, n.dy)).collect::<Vec<_>>().join(" ")
    }
}

/// How near an open link's end a part must stand to be pushed, mm.
const REACH: f64 = 6.0;
/// A part with more pads than this takes too much of the board with it when it moves.
const SMALL: usize = 8;

/// Sets of small pushes to try on a board with links open: each set moves one or two parts that
/// are not locked and stand at an open link's end or near it, by half a millimetre to two, along
/// an axis or a diagonal. The same seed gives the same sets. Empty when no such part is free.
pub fn nudges(board: &Board, rep: &Report, seed: u64, count: usize) -> Vec<Vec<Nudge>> {
    let ends: Vec<Pt> = rep.airwires.iter().flat_map(|(a, b, _)| [*a, *b]).collect();
    if ends.is_empty() {
        return Vec::new();
    }
    let near = |limit: usize| -> Vec<usize> {
        let mut found: Vec<(usize, f64)> = board
            .parts
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.locked && p.pads.len() <= limit && !p.pads.is_empty())
            .filter_map(|(i, p)| {
                let c = p.center();
                let d = ends.iter().map(|e| e.dist(c)).fold(f64::INFINITY, f64::min);
                (d <= REACH).then_some((i, d))
            })
            .collect();
        found.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        found.into_iter().map(|(i, _)| i).take(24).collect()
    };
    let mut pool = near(SMALL);
    if pool.is_empty() {
        pool = near(usize::MAX);
    }
    if pool.is_empty() {
        return Vec::new();
    }
    let mut rng = Rng::new(seed ^ 0x6f70_7469_6d69_7365);
    let dirs: [(f64, f64); 8] = [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0), (1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)];
    let mut sets: Vec<Vec<Nudge>> = Vec::new();
    let mut tries = 0;
    while sets.len() < count && tries < count * 20 {
        tries += 1;
        let many = if pool.len() > 1 && rng.below(3) == 0 { 2 } else { 1 };
        let mut set: Vec<Nudge> = Vec::new();
        for _ in 0..many {
            let p = &board.parts[pool[rng.below(pool.len())]];
            if set.iter().any(|n| n.part == p.refdes) {
                continue;
            }
            let (ux, uy) = dirs[rng.below(dirs.len())];
            let step = 0.5 * (1 + rng.below(4)) as f64;
            set.push(Nudge { part: p.refdes.clone(), dx: ux * step, dy: uy * step });
        }
        if !set.is_empty() && !sets.contains(&set) {
            sets.push(set);
        }
    }
    sets
}

/// The first `count` of the sets that can be made on this board. A push that would put its part
/// on another, too near another's pads or the board edge, or into a keep-out area ends its trial
/// with no board: such a set is tried shorter, half a millimetre at a time, and left out when
/// no length of it fits. A trial that is handed out, here or to a machine that lends its cores,
/// is then one that can be done.
pub fn fitting(board: &Board, sets: Vec<Vec<Nudge>>, count: usize) -> Vec<Vec<Nudge>> {
    let fits = |set: &[Nudge]| {
        let mut b = board.clone();
        set.iter().all(|n| {
            b.parts.iter().position(|p| p.refdes == n.part).is_some_and(|i| {
                let (to, rot) = (b.parts[i].pos + Pt::new(n.dx, n.dy), b.parts[i].rot);
                crate::rework::move_part_unrouted(&mut b, i, to, rot).is_ok()
            })
        })
    };
    // Half a millimetre off every push of the set, along its own direction.
    let shorter = |set: &[Nudge]| -> Option<Vec<Nudge>> {
        let less = |v: f64| if v.abs() < 1e-9 { Some(0.0) } else { (v.abs() > 0.5 + 1e-9).then(|| v - 0.5 * v.signum()) };
        set.iter().map(|n| Some(Nudge { part: n.part.clone(), dx: less(n.dx)?, dy: less(n.dy)? })).collect()
    };
    let mut out: Vec<Vec<Nudge>> = Vec::new();
    for set in sets {
        if out.len() >= count {
            break;
        }
        let mut now = Some(set);
        while let Some(set) = now {
            if out.contains(&set) {
                break;
            }
            if fits(&set) {
                out.push(set);
                break;
            }
            now = shorter(&set);
        }
    }
    out
}

/// When the machine gives its spare cores to flagged boards, and how many of them: a share of
/// the cores in the night hours and another by day. What else runs on the machine comes off it.
#[derive(Clone, Debug, PartialEq)]
pub struct Hours {
    /// The night, from this hour to that one, by the clock of the machine (22 to 7 goes over
    /// midnight).
    pub night: (u32, u32),
    pub night_share: f64,
    pub day_share: f64,
    /// Nothing of the spare time is used while someone works at the machine: a key or the mouse
    /// touched within these minutes. None: the machine's own input is not looked at.
    pub away_min: Option<f64>,
}

impl Default for Hours {
    fn default() -> Hours {
        Hours { night: (22, 7), night_share: 0.8, day_share: 0.25, away_min: None }
    }
}

impl Hours {
    /// From the `optimise` object of the store's settings: `{"night": "22-7", "night_share": 0.8,
    /// "day_share": 0.25, "away_min": 10}`.
    pub fn from_json(j: &Json) -> Result<Hours, String> {
        let mut h = Hours::default();
        if let Some(n) = j.get("night").and_then(|v| v.as_str()) {
            let (a, b) = n.split_once('-').ok_or("optimise.night: FROM-TO in hours, as 22-7")?;
            let hour = |t: &str| t.trim().parse::<u32>().ok().filter(|h| *h < 24).ok_or("optimise.night: hours from 0 to 23");
            h.night = (hour(a)?, hour(b)?);
        }
        let share = |k: &str, was: f64| -> Result<f64, String> {
            match j.get(k).and_then(|v| v.as_f64()) {
                Some(v) if (0.0..=1.0).contains(&v) => Ok(v),
                Some(_) => Err(format!("optimise.{k}: a share of the cores, from 0 to 1")),
                None => Ok(was),
            }
        };
        h.night_share = share("night_share", h.night_share)?;
        h.day_share = share("day_share", h.day_share)?;
        h.away_min = match j.get("away_min") {
            None | Some(Json::Null) => None,
            Some(v) => Some(v.as_f64().filter(|m| *m >= 0.0).ok_or("optimise.away_min: minutes without a key or the mouse touched, 0 or more")?),
        };
        Ok(h)
    }

    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("night", format!("{}-{}", self.night.0, self.night.1).into()),
            ("night_share", self.night_share.into()),
            ("day_share", self.day_share.into()),
            ("away_min", self.away_min.map(Json::Num).unwrap_or(Json::Null)),
        ])
    }

    /// Someone works at the machine now: a key or the mouse touched within `away_min`. False when
    /// that is not asked or cannot be told.
    pub fn someone_at(&self) -> bool {
        match (self.away_min, input_idle()) {
            (Some(m), Some(idle)) => idle < m * 60.0,
            _ => false,
        }
    }

    pub fn is_night(&self, hour: u32) -> bool {
        let (a, b) = self.night;
        if a <= b {
            (a..b).contains(&hour)
        } else {
            hour >= a || hour < b
        }
    }

    pub fn share(&self, hour: u32) -> f64 {
        if self.is_night(hour) {
            self.night_share
        } else {
            self.day_share
        }
    }

    /// How many runs on one core each may work on flagged boards now: the share of the cores for
    /// this hour, less the cores the other runs of the service have, less what everything else on
    /// the machine keeps busy (`load` is the machine's load in busy cores, `ours` the cores our
    /// own runs of both kinds account for in it).
    pub fn room(&self, hour: u32, cores: usize, service_cores: usize, load: Option<f64>, ours: usize) -> usize {
        let target = (self.share(hour) * cores as f64).floor();
        let others = load.map(|l| (l - ours as f64).max(0.0).round()).unwrap_or(0.0);
        (target - service_cores as f64 - others).max(0.0) as usize
    }
}

/// Seconds since a key or the mouse was last touched on this machine, as macOS counts them
/// (HIDIdleTime); what runs on it touches neither. Asked at most every 30 seconds. None where it
/// cannot be told.
pub fn input_idle() -> Option<f64> {
    use std::time::{Duration, Instant};
    static LAST: std::sync::Mutex<Option<(Instant, Option<f64>)>> = std::sync::Mutex::new(None);
    let mut g = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, v)) = *g {
        if at.elapsed() < Duration::from_secs(30) {
            return v.map(|s| s + at.elapsed().as_secs_f64());
        }
    }
    let v = if cfg!(target_os = "macos") {
        std::process::Command::new("ioreg")
            .args(["-c", "IOHIDSystem", "-d", "4"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|t| t.split("\"HIDIdleTime\" = ").nth(1).and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next()).and_then(|n| n.parse::<f64>().ok()))
            .map(|ns| ns / 1e9)
    } else {
        None
    };
    *g = Some((Instant::now(), v));
    v
}

/// How many cores of the machine are busy now, with everything that runs on it. A load average
/// will not do: it counts what waits as well as what runs, and on a Mac it stands at six or seven
/// with half the cores idle. Linux tells the time its processors spent busy, of which two
/// readings a few seconds apart give the share; elsewhere on Unix the processes are asked what
/// they use. `None` where it cannot be told, and on the first reading on Linux.
pub fn busy_cores() -> Option<f64> {
    static LAST: std::sync::Mutex<Option<(u64, u64)>> = std::sync::Mutex::new(None);
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
    if let Ok(stat) = std::fs::read_to_string("/proc/stat") {
        // cpu  user nice system idle iowait irq softirq steal ...
        let v: Vec<u64> = stat.lines().next()?.split_whitespace().skip(1).filter_map(|w| w.parse().ok()).collect();
        if v.len() < 5 {
            return None;
        }
        let total: u64 = v.iter().take(8).sum();
        let busy = total - v[3] - v[4];
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let was = last.replace((busy, total));
        let (b0, t0) = was?;
        return (total > t0).then(|| (busy.saturating_sub(b0)) as f64 / (total - t0) as f64 * cores);
    }
    if cfg!(unix) {
        let out = std::process::Command::new("ps").args(["-A", "-o", "%cpu="]).output().ok()?;
        let sum: f64 = String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.trim().replace(',', ".").parse::<f64>().ok()).sum();
        return Some((sum / 100.0).min(cores));
    }
    None
}

/// The memory of the machine that something new could have, in megabytes, where it can be told:
/// what is free and what the system gives up at once when asked.
pub fn free_memory_mb() -> Option<u64> {
    if let Ok(t) = std::fs::read_to_string("/proc/meminfo") {
        return t.lines().find_map(|l| l.strip_prefix("MemAvailable:")).and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok()).map(|kb| kb / 1024);
    }
    if cfg!(target_os = "macos") {
        let out = std::process::Command::new("vm_stat").output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let page: u64 = text.lines().next()?.split("page size of ").nth(1)?.split_whitespace().next()?.parse().ok()?;
        let pages = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).and_then(|v| v.trim().trim_end_matches('.').parse::<u64>().ok()).unwrap_or(0);
        return Some((pages("Pages free:") + pages("Pages inactive:") + pages("Pages speculative:") + pages("Pages purgeable:")) * page / (1024 * 1024));
    }
    None
}

/// Does the machine run on its battery now? A machine with none, or one that cannot tell, does not.
pub fn on_battery() -> bool {
    if cfg!(target_os = "macos") {
        return std::process::Command::new("pmset").args(["-g", "batt"]).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).lines().next().is_some_and(|l| l.contains("Battery Power")));
    }
    // Linux: a battery that is discharging.
    let Ok(dir) = std::fs::read_dir("/sys/class/power_supply") else { return false };
    dir.filter_map(|e| e.ok()).any(|e| {
        let read = |n: &str| std::fs::read_to_string(e.path().join(n)).unwrap_or_default().trim().to_string();
        read("type") == "Battery" && read("status") == "Discharging"
    })
}

/// The hour by the clock of the machine, where it can be asked; otherwise the hour in UTC.
pub fn local_hour() -> u32 {
    let asked = if cfg!(windows) { std::process::Command::new("cmd").args(["/C", "echo %TIME%"]).output() } else { std::process::Command::new("date").arg("+%H").output() };
    let said = asked.ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let digits: String = said.chars().take_while(|c| c.is_ascii_digit()).collect();
    match digits.parse::<u32>() {
        Ok(h) if h < 24 => h,
        _ => {
            let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            (secs % 86400 / 3600) as u32
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn night_goes_over_midnight() {
        let h = Hours::default();
        assert!(h.is_night(22) && h.is_night(23) && h.is_night(0) && h.is_night(6));
        assert!(!h.is_night(7) && !h.is_night(12) && !h.is_night(21));
        let day = Hours { night: (1, 5), ..Hours::default() };
        assert!(day.is_night(1) && day.is_night(4) && !day.is_night(5) && !day.is_night(0));
    }

    #[test]
    fn room_is_the_share_less_what_is_busy() {
        let h = Hours::default();
        // Ten cores at night: eight for flagged boards when nothing else runs.
        assert_eq!(h.room(23, 10, 0, Some(0.2), 0), 8);
        // Our own eight make the load: still eight in all.
        assert_eq!(h.room(23, 10, 0, Some(8.1), 8), 8);
        // A run of the service on five cores, and a build on three more.
        assert_eq!(h.room(23, 10, 5, Some(8.0), 5), 0);
        assert_eq!(h.room(23, 10, 2, Some(4.0), 2), 4);
        // By day a quarter.
        assert_eq!(h.room(12, 10, 0, None, 0), 2);
        // A machine that is busy without us gives nothing.
        assert_eq!(h.room(23, 10, 0, Some(12.0), 0), 0);
    }

    #[test]
    fn settings_are_read_and_refused() {
        let j = Json::parse(r#"{"night": "23-6", "night_share": 0.5, "day_share": 0}"#).unwrap();
        let h = Hours::from_json(&j).unwrap();
        assert_eq!(h, Hours { night: (23, 6), night_share: 0.5, day_share: 0.0, away_min: None });
        let away = Hours::from_json(&Json::parse(r#"{"night": "3-9", "away_min": 10}"#).unwrap()).unwrap();
        assert_eq!((away.night, away.away_min), ((3, 9), Some(10.0)));
        assert!(away.is_night(3) && away.is_night(8) && !away.is_night(9) && !away.is_night(2));
        assert!(Hours::from_json(&Json::parse(r#"{"away_min": -1}"#).unwrap()).is_err());
        assert!(!Hours::default().someone_at());
        assert!(Hours::from_json(&Json::parse(r#"{"night_share": 1.5}"#).unwrap()).is_err());
        assert!(Hours::from_json(&Json::parse(r#"{"night": "25-3"}"#).unwrap()).is_err());
    }

    #[test]
    fn weights_by_name() {
        let w = Weights::parse("acute=20, power=3").unwrap();
        assert_eq!((w.acute, w.right, w.via, w.power), (20.0, 1.0, 3.0, 3.0));
        assert!(Weights::parse("sharp=1").is_err());
        assert!(Weights::parse("via=-1").is_err());
    }

    #[test]
    fn open_links_come_before_copper() {
        let a = Cost { open: 0, faults: 0, style: 70.0, copper: 500.0 };
        let b = Cost { open: 1, faults: 0, style: 90.0, copper: 100.0 };
        assert!(a.better_than(&b) && !b.better_than(&a));
        let c = Cost { open: 0, faults: 0, style: 70.01, copper: 499.99 };
        assert!(!c.better_than(&a), "a gain within rounding is none");
    }

    #[test]
    fn style_comes_before_copper() {
        let a = Cost { open: 0, faults: 0, style: 80.0, copper: 500.0 };
        let b = Cost { open: 0, faults: 0, style: 81.0, copper: 520.0 };
        assert!(b.better_than(&a) && !a.better_than(&b));
        assert_eq!(b.order(&a), std::cmp::Ordering::Less);
        let c = Cost { open: 0, faults: 0, style: 80.01, copper: 490.0 };
        assert!(c.better_than(&a), "style alike: the copper decides");
    }
}
