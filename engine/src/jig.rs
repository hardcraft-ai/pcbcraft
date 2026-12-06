// SPDX-License-Identifier: Apache-2.0
//! A bed-of-nails fixture laid out from a board's test points: a second board with a spring probe
//! under every point, a hole for a guide pin wherever the board has a hole for one, and pin
//! headers that bring every probed net out. The board lies on the fixture with its probed side
//! down, so the fixture is the board's mirror image.

use crate::board::*;
use crate::geom::*;
use crate::json::Json;
use crate::rng::Rng;
use crate::sexpr::Sx;

/// A size of spring probe. The sizes go by the pitch they are made for, in thousandths of an
/// inch. The drills are round numbers with room for the plating: measure the probes in hand
/// before ordering a fixture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Probe {
    pub name: &'static str,
    /// Smallest distance between two probes, centre to centre, mm.
    pub pitch: f64,
    /// Drill for a probe soldered straight into the fixture, mm.
    pub hole: f64,
    /// Drill for the socket a probe is pushed into, mm.
    pub socket_hole: f64,
}

pub const PROBES: [Probe; 3] = [
    Probe { name: "P50", pitch: 1.27, hole: 0.8, socket_hole: 0.95 },
    Probe { name: "P75", pitch: 1.91, hole: 1.15, socket_hole: 1.4 },
    Probe { name: "P100", pitch: 2.54, hole: 1.5, socket_hole: 1.75 },
];

pub fn probe_named(name: &str) -> Option<Probe> {
    PROBES.iter().find(|p| p.name.eq_ignore_ascii_case(name)).copied()
}

/// Copper around a probe's hole, mm on the diameter: enough to solder to.
const RING: f64 = 0.4;
/// Room a guide pin's nut takes around the pin's hole in the fixture, mm: a nut's corners stand
/// about that far out from its thread.
const NUT: f64 = 1.75;
/// Pin headers: pitch, pad and drill, and pins in the largest one.
const HEADER_PITCH: f64 = 2.54;
const HEADER_PAD: f64 = 1.7;
const HEADER_DRILL: f64 = 1.0;
const HEADER_PINS: usize = 40;
/// The fixture's own mounting holes: drill, and how far from the corner.
const MOUNT_DRILL: f64 = 3.2;
const MOUNT_INSET: f64 = 4.0;

/// A grid that fixtures take their size from, so that those of different boards stand side by
/// side on one shelf and one frame serves every fixture of a size.
#[derive(Clone, Debug)]
pub struct Modules {
    /// One step of the grid, mm.
    pub unit: f64,
    /// Sizes to choose from, in steps. A module may lie either way round.
    pub sizes: Vec<(usize, usize)>,
    /// The size to take when the person has chosen one; otherwise the smallest that holds the
    /// board.
    pub fixed: Option<(usize, usize)>,
    /// What a fixture is smaller than its module, mm, so that two side by side never touch.
    pub gap: f64,
    /// A strip left free along the upper edge, beyond the board's margin, for what the fixture
    /// carries besides probes, mm.
    pub room: f64,
}

impl Default for Modules {
    /// Twelve steps of 36 mm make 432 mm, which goes between the rails of a 19-inch rack
    /// (450 mm apart) with room for the sides of a shelf.
    fn default() -> Modules {
        Modules { unit: 36.0, sizes: vec![(2, 3), (2, 6), (3, 4), (4, 6), (6, 6), (6, 12)], fixed: None, gap: 1.0, room: 0.0 }
    }
}

impl Modules {
    /// The fixture of a module, mm: `wide` by `deep` steps, less the gap.
    pub fn size(&self, wide: usize, deep: usize) -> (f64, f64) {
        (wide as f64 * self.unit - self.gap, deep as f64 * self.unit - self.gap)
    }

    /// The smallest module whose fixture holds a box of `w` by `h` mm, as steps wide and deep.
    /// Of two as small, the one lying wide. A size the person chose is taken as they wrote it,
    /// wide by deep, and turned only when the box does not go in that way.
    pub fn choose(&self, w: f64, h: f64) -> Option<(usize, usize)> {
        if let Some((a, b)) = self.fixed {
            return [(a, b), (b, a)].into_iter().find(|&(wide, deep)| {
                let (mw, mh) = self.size(wide, deep);
                w <= mw + 1e-9 && h <= mh + 1e-9
            });
        }
        self.best_of(&self.sizes, w, h)
    }

    /// The smallest module of any number of steps, up to the largest of the list, that holds the
    /// box: when the list's choice leaves much more than asked, this is the size to name.
    pub fn tightest(&self, w: f64, h: f64) -> Option<(usize, usize)> {
        let most = self.sizes.iter().map(|s| s.0.max(s.1)).max().unwrap_or(12);
        let all: Vec<(usize, usize)> = (1..=most).flat_map(|a| (a..=most).map(move |b| (a, b))).collect();
        self.best_of(&all, w, h)
    }

    fn best_of(&self, sizes: &[(usize, usize)], w: f64, h: f64) -> Option<(usize, usize)> {
        let mut best: Option<(usize, usize)> = None;
        for &(a, b) in sizes {
            for (wide, deep) in [(a.max(b), a.min(b)), (a.min(b), a.max(b))] {
                let (mw, mh) = self.size(wide, deep);
                if w <= mw + 1e-9 && h <= mh + 1e-9 && best.is_none_or(|x| wide * deep < x.0 * x.1) {
                    best = Some((wide, deep));
                }
            }
        }
        best
    }
}

#[derive(Clone, Debug)]
pub struct JigParams {
    pub probe: Probe,
    /// Probes in sockets, to be changed without a soldering iron, and not soldered in.
    pub sockets: bool,
    /// Diameter of the guide pins that hold the board in place, mm.
    pub pin: f64,
    /// Hole in the fixture for the shank of a guide pin, mm.
    pub pin_mount: f64,
    /// Diameter of the collar between a guide pin and its shank, which the board rests on, mm.
    pub collar: f64,
    /// Room around the board on the fixture, mm.
    pub margin: f64,
    /// Pin headers that bring every probed net out.
    pub headers: bool,
    /// The fixture's size from a grid of modules, and not just what the board needs.
    pub modules: Option<Modules>,
    /// Nets of a panel's boards that the fixture joins as the product's cable does, each by a
    /// switch: "M-J5=T-J1" pin for pin between two connectors, or "M-/CAN_H=T-/CAN_H" two nets.
    pub bridges: Vec<String>,
    /// The holes that take guide pins, by name, when the board's own choice is not the one.
    pub guides: Vec<String>,
}

impl Default for JigParams {
    fn default() -> JigParams {
        JigParams { probe: PROBES[1], sockets: false, pin: 1.6, pin_mount: 3.7, collar: 5.5, margin: 10.0, headers: true, modules: None, bridges: Vec::new(), guides: Vec::new() }
    }
}

impl JigParams {
    pub fn drill(&self) -> f64 {
        if self.sockets { self.probe.socket_hole } else { self.probe.hole }
    }

    /// Pad of a probe on the fixture, mm.
    pub fn pad(&self) -> f64 {
        self.drill() + RING
    }

    /// Room around a guide hole that the pin's nut takes on the fixture, from the hole's
    /// middle, mm. Test points on the board keep out of it.
    pub fn guide_room(&self) -> f64 {
        (self.pin_mount / 2.0 + NUT).max(self.collar / 2.0 + 0.25)
    }

    /// How near two probes may stand: what the probes allow, and what their pads on the fixture
    /// need between them.
    pub fn reach(&self) -> f64 {
        self.probe.pitch.max(self.pad() + 0.2)
    }
}

#[derive(Clone, Debug)]
pub struct Point {
    pub refdes: String,
    /// Net on the board.
    pub net: usize,
    /// Where the point is on the board, and where its probe stands on the fixture.
    pub at: Pt,
    pub on: Pt,
    /// Header and pin the net comes out at, when the fixture has headers.
    pub out: Option<(String, usize)>,
    /// On a panel, the board the point is on (its nets' prefix, as T in T-/VDD).
    pub section: Option<String>,
}

/// One board of a panel: the prefix its nets carry and the box its copper takes.
#[derive(Clone, Debug)]
pub struct Section {
    pub prefix: String,
    pub area: Aabb,
}

/// Nets of two boards of a panel joined on the fixture by a switch, a position for each pair.
#[derive(Clone, Debug)]
pub struct Bridge {
    pub refdes: String,
    /// What was asked: two connectors or two nets.
    pub spec: String,
    pub pairs: Vec<(usize, usize)>,
    /// Grounds of the two boards: joined on the fixture outright, not through the switch.
    pub common: Vec<(usize, usize)>,
    /// Pin 1 of the switch on the fixture.
    pub at: Pt,
}

#[derive(Clone, Debug)]
pub struct Guide {
    pub refdes: String,
    pub at: Pt,
    pub on: Pt,
    /// The hole in the board, mm.
    pub drill: f64,
}

#[derive(Clone, Debug)]
pub struct Header {
    pub refdes: String,
    /// Pin 1 on the fixture; the pins go on in pairs along x.
    pub at: Pt,
    /// Net of the board at every pin, in pin order.
    pub nets: Vec<usize>,
}

/// A shunt of the board: for each end its net and the point that measures it (the nearest one on
/// that net, when it is at the shunt).
#[derive(Clone, Debug)]
pub struct Shunt {
    pub refdes: String,
    pub value: String,
    pub ends: [(usize, Option<String>); 2],
}

#[derive(Clone, Debug)]
pub struct Plan {
    /// The probed side of the board is its back.
    pub back: bool,
    pub points: Vec<Point>,
    pub guides: Vec<Guide>,
    pub headers: Vec<Header>,
    /// Test points on the other side of the board, which this fixture does not reach.
    pub other_side: Vec<String>,
    /// Points nearer to each other than the probes can stand: the two names and the distance.
    pub tight: Vec<(String, String, f64)>,
    /// What the person should know before the fixture is ordered.
    pub notes: Vec<String>,
    /// The board's box and the fixture's, in the same coordinates.
    pub board: Aabb,
    pub outline: Aabb,
    /// Shunts of the board whose ends are probed.
    pub shunts: Vec<Shunt>,
    /// The module the fixture's size was taken from, in steps wide and deep.
    pub module: Option<(usize, usize)>,
    /// The strip of the fixture above the board's margin, free of probes.
    pub room: Option<Aabb>,
    /// A module of any steps smaller than the list's choice that holds the board and the strip
    /// asked: steps wide and deep, and the mm it leaves free above the board.
    pub tighter: Option<(usize, usize, f64)>,
    /// The boards of a panel, when the board is one.
    pub sections: Vec<Section>,
    pub bridges: Vec<Bridge>,
}

/// A net's prefix on a panel: one to three letters or digits before a dash (KiKit's T-/VDD).
fn prefix_of(net: &str) -> Option<&str> {
    let (p, rest) = net.split_once('-')?;
    (!rest.is_empty() && (1..=3).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric())).then_some(p)
}

/// A net's own name on its board: the panel's prefix and the sheet path taken off.
fn own_name(net: &str) -> &str {
    let n = prefix_of(net).map_or(net, |p| &net[p.len() + 1..]);
    n.rsplit('/').next().unwrap_or(n)
}

/// A ground of a board of the panel.
fn is_ground(net: &str) -> bool {
    crate::names::ground(own_name(net))
}

/// A net that feeds a board: its name says a supply (+5V, V_CAN_5V, VDD, …) or a regulator's
/// output (FET8/VOUT).
fn carries_supply(net: &str) -> bool {
    let n = own_name(net).to_uppercase();
    let volts = n.as_bytes().windows(2).any(|w| w[0].is_ascii_digit() && w[1] == b'V');
    crate::names::supply(&n) || volts || n == "VOUT" || n.ends_with("_VOUT")
}

/// Current a DIP switch's position takes, mA: what keeps a supply off it.
pub const DIP_MA: u32 = 100;

/// The boards of a panel: two prefixes or more, carried by most of the nets with pads.
pub fn sections(board: &Board) -> Vec<Section> {
    let mut boxes: Vec<(String, Aabb)> = Vec::new();
    let (mut named, mut prefixed) = (0, 0);
    let mut seen = vec![false; board.nets.len()];
    for q in &board.parts {
        for d in &q.pads {
            if d.net == NO_NET || board.nets[d.net].is_empty() {
                continue;
            }
            let first = !seen[d.net];
            seen[d.net] = true;
            if first {
                named += 1;
            }
            let Some(pre) = prefix_of(&board.nets[d.net]) else { continue };
            if first {
                prefixed += 1;
            }
            let at = q.to_abs(d.pos);
            match boxes.iter_mut().find(|b| b.0 == pre) {
                Some(b) => {
                    b.1.lo = Pt::new(b.1.lo.x.min(at.x), b.1.lo.y.min(at.y));
                    b.1.hi = Pt::new(b.1.hi.x.max(at.x), b.1.hi.y.max(at.y));
                }
                None => boxes.push((pre.to_string(), Aabb { lo: at, hi: at })),
            }
        }
    }
    if boxes.len() < 2 || (prefixed as f64) < 0.8 * named as f64 {
        return Vec::new();
    }
    boxes.into_iter().map(|(prefix, area)| Section { prefix, area }).collect()
}

/// A test point is a part named TP with a number, with one pad that has a net. On a panel the
/// board's prefix comes first (T-TP3).
pub fn is_point(q: &Part) -> bool {
    let name = q.refdes.rsplit_once('-').map(|(_, n)| n).unwrap_or(&q.refdes);
    name.strip_prefix("TP").is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit())) && q.pads.len() == 1 && q.pads[0].net != NO_NET && q.pads[0].kind != PadKind::NpThru
}

fn natural(refdes: &str) -> (String, usize) {
    let digits = refdes.len() - refdes.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    (refdes[..refdes.len() - digits].to_string(), refdes[refdes.len() - digits..].parse().unwrap_or(0))
}

/// Do the guide holes take the pins in a wrong position too? Returns what that position is.
fn wrong_ways(holes: &[Pt]) -> Vec<&'static str> {
    if holes.len() < 2 {
        return Vec::new();
    }
    let c = holes.iter().fold(Pt::default(), |a, b| a + *b) * (1.0 / holes.len() as f64);
    let fits = |f: &dyn Fn(Pt) -> Pt| holes.iter().all(|h| holes.iter().any(|g| g.dist(f(*h)) < 0.3));
    let mut v = Vec::new();
    if fits(&|p| c * 2.0 - p) {
        v.push("turned half a turn");
    }
    // Two holes are always alike from both sides; with more the board must be turned over
    // about an axis along x or y, which is how holes near the corners of a board lie.
    if holes.len() == 2 || fits(&|p| Pt::new(2.0 * c.x - p.x, p.y)) || fits(&|p| Pt::new(p.x, 2.0 * c.y - p.y)) {
        v.push("turned over");
    }
    v
}

/// Distance between the two rows of a DIP switch's pins, mm.
const DIP_ROW: f64 = 7.62;

/// A part of a panel by its board's prefix and its name: M-J5 is the J5 whose nets are M's.
fn part_on<'a>(board: &'a Board, spec: &str) -> Option<&'a Part> {
    let (pre, name) = spec.split_once('-')?;
    let ours = |q: &&Part| q.pads.iter().any(|d| d.net != NO_NET && prefix_of(&board.nets[d.net]) == Some(pre));
    board.parts.iter().filter(|q| q.refdes == name).find(ours).or_else(|| board.parts.iter().find(|q| q.refdes == spec))
}

/// The nets a bridge joins: pin for pin of two connectors, or two nets by name.
pub fn bridge_pairs(board: &Board, spec: &str) -> Result<Vec<(usize, usize)>, String> {
    let (l, r) = spec.split_once('=').ok_or_else(|| format!("--bridge {spec}: say what joins what, as M-J5=T-J1 or M-/CAN_H=T-/CAN_H"))?;
    let net = |n: &str| board.nets.iter().position(|x| x == n);
    if let (Some(a), Some(b)) = (net(l), net(r)) {
        return Ok(vec![(a, b)]);
    }
    match (part_on(board, l), part_on(board, r)) {
        (Some(a), Some(b)) => {
            let mut v = Vec::new();
            let mut alone = Vec::new();
            for d in a.pads.iter().filter(|d| d.net != NO_NET) {
                match b.pads.iter().find(|e| e.name == d.name).filter(|e| e.net != NO_NET) {
                    Some(e) if e.net != d.net => {
                        if !v.contains(&(d.net, e.net)) {
                            v.push((d.net, e.net));
                        }
                    }
                    Some(_) => {}
                    None => alone.push(d.name.clone()),
                }
            }
            if !alone.is_empty() {
                return Err(format!("--bridge {spec}: {r} has no pin {} that {l} has: a cable pin for pin needs the same pins on both", alone.join(", ")));
            }
            Ok(v)
        }
        _ => {
            let missing: Vec<&str> = [l, r].into_iter().filter(|x| net(x).is_none() && part_on(board, x).is_none()).collect();
            Err(format!("--bridge {spec}: {} is neither a net nor a part of the panel (a part as M-J5, a net by its whole name)", missing.join(" and ")))
        }
    }
}

/// Lay the fixture out. Fails when the board has no test points.
pub fn plan(board: &Board, p: &JigParams) -> Result<Plan, String> {
    let points: Vec<&Part> = board.parts.iter().filter(|q| is_point(q)).collect();
    if points.is_empty() {
        return Err("the board has no test points (parts named TP1, TP2 … with one pad): pcbcraft testpoints adds them".into());
    }
    // The side with more points is probed. A point with a hole can be reached from both.
    let smd = |q: &&&Part| q.pads[0].kind == PadKind::Smd;
    let on_back = points.iter().filter(smd).filter(|q| q.back).count();
    let on_front = points.iter().filter(smd).count() - on_back;
    let back = on_back >= on_front;
    let bb = board.bbox();
    let mirror = |a: Pt| Pt::new(bb.lo.x + bb.hi.x - a.x, a.y);

    let sections = sections(board);
    let section_of = |net: usize| prefix_of(&board.nets[net]).filter(|x| sections.iter().any(|s| s.prefix == *x)).map(|x| x.to_string());
    let mut plan = Plan { back, points: Vec::new(), guides: Vec::new(), headers: Vec::new(), other_side: Vec::new(), tight: Vec::new(), notes: Vec::new(), board: bb, outline: bb.grow(p.margin), shunts: Vec::new(), module: None, room: None, tighter: None, sections: sections.clone(), bridges: Vec::new() };
    for q in &points {
        if q.pads[0].kind == PadKind::Smd && q.back != back {
            plan.other_side.push(q.refdes.clone());
            continue;
        }
        let at = q.to_abs(q.pads[0].pos);
        plan.points.push(Point { refdes: q.refdes.clone(), net: q.pads[0].net, at, on: mirror(at), out: None, section: section_of(q.pads[0].net) });
        if q.pads[0].hx.min(q.pads[0].hy) < 0.4 {
            plan.notes.push(format!("{} is a pad of {:.1} mm: a probe may miss it", q.refdes, 2.0 * q.pads[0].hx.min(q.pads[0].hy)));
        }
    }
    // Boards of a panel may each have a TP1: those get their board's prefix (T-TP1).
    let names: Vec<String> = plan.points.iter().map(|t| t.refdes.clone()).collect();
    for t in plan.points.iter_mut() {
        if names.iter().filter(|n| **n == t.refdes).count() > 1 {
            if let Some(s) = &t.section {
                t.refdes = format!("{s}-{}", t.refdes);
            }
        }
    }
    plan.points.sort_by_key(|t| natural(&t.refdes));
    if !plan.other_side.is_empty() {
        plan.notes.push(format!("{} test points are on the {} of the board and get no probe", plan.other_side.len(), if back { "front" } else { "back" }));
    }
    // On a panel each board is told: one with all of its points on the other side is not
    // tested by this fixture at all.
    for sec in &sections {
        let ours = |q: &&&Part| section_of(q.pads[0].net).as_deref() == Some(sec.prefix.as_str());
        let away = points.iter().filter(ours).filter(|q| q.pads[0].kind == PadKind::Smd && q.back != back).count();
        let here = points.iter().filter(ours).count() - away;
        if away > 0 && here == 0 {
            plan.notes.push(format!("board {}: all of its {away} test points are on the {}: a fixture from that side tests it", sec.prefix, if back { "front" } else { "back" }));
        } else if away > 0 {
            plan.notes.push(format!("board {}: {away} of its test points are on the {} and get no probe", sec.prefix, if back { "front" } else { "back" }));
        }
    }
    for (i, a) in plan.points.iter().enumerate() {
        for b in &plan.points[i + 1..] {
            let d = a.at.dist(b.at);
            if d < p.reach() - 1e-6 {
                plan.tight.push((a.refdes.clone(), b.refdes.clone(), d));
            }
        }
    }

    // Shunts: each end is measured by the point nearest to its pad, when that point is at the shunt.
    for q in board.parts.iter().filter(|q| crate::testpoints::is_shunt(q)) {
        let end = |k: usize| {
            let at = q.to_abs(q.pads[k].pos);
            let near = plan.points.iter().filter(|t| t.net == q.pads[k].net).map(|t| (t.at.dist(at), t)).min_by(|a, b| a.0.total_cmp(&b.0));
            (q.pads[k].net, near)
        };
        let ends = [end(0), end(1)];
        for (net, near) in &ends {
            match near {
                None => plan.notes.push(format!("the shunt {} has no test point on {}: its current cannot be measured", q.refdes, board.nets[*net])),
                Some((d, t)) if *d > crate::testpoints::KELVIN => plan.notes.push(format!("the shunt {}: {} on {} is {d:.1} mm from it, and measures the track's drop with the shunt's (pcbcraft testpoints puts a point by each end)", q.refdes, t.refdes, board.nets[*net])),
                _ => {}
            }
        }
        let named = ends.map(|(net, near)| (net, near.filter(|n| n.0 <= crate::testpoints::KELVIN).map(|n| n.1.refdes.clone())));
        plan.shunts.push(Shunt { refdes: q.refdes.clone(), value: q.value.clone(), ends: named });
    }

    // Holes that fit the guide pins and belong to no net. On a panel only those of its rails,
    // beyond all of its boards: a board's own holes (for screws) sit loose around the copper.
    let boards = sections.iter().map(|s| s.area).reduce(|a, b| Aabb { lo: Pt::new(a.lo.x.min(b.lo.x), a.lo.y.min(b.lo.y)), hi: Pt::new(a.hi.x.max(b.hi.x), a.hi.y.max(b.hi.y)) });
    let on_a_board = |at: Pt| boards.is_some_and(|b| b.contains(at));
    let mut theirs: Vec<String> = Vec::new();
    let mut rail_holes: Vec<f64> = Vec::new();
    for q in &board.parts {
        if !sections.is_empty() {
            for d in q.pads.iter().filter(|d| d.kind != PadKind::Smd && d.net == NO_NET && d.drill >= 1.5) {
                if !on_a_board(q.to_abs(d.pos)) && !rail_holes.iter().any(|h| (h - d.drill).abs() < 1e-3) {
                    rail_holes.push(d.drill);
                }
            }
        }
        for (k, d) in q.pads.iter().enumerate().filter(|(_, d)| crate::testpoints::is_guide(d, p.pin)) {
            let at = q.to_abs(d.pos);
            if !p.guides.is_empty() {
                if !p.guides.contains(&q.refdes) {
                    continue;
                }
            } else if on_a_board(at) {
                theirs.push(q.refdes.clone());
                continue;
            }
            let refdes = if q.pads.len() == 1 { q.refdes.clone() } else { format!("{}.{}", q.refdes, k + 1) };
            plan.guides.push(Guide { refdes, at, on: mirror(at), drill: d.drill });
        }
    }
    for g in &p.guides {
        if !plan.guides.iter().any(|x| x.refdes == *g) {
            return Err(format!("--guides {g}: no hole of that name without a net that a guide pin of {} mm fits ({:.2} to {:.2} mm)", p.pin, p.pin + 0.05, p.pin + 0.3));
        }
    }
    if !theirs.is_empty() && !plan.guides.is_empty() {
        let mut taken: Vec<&str> = plan.guides.iter().map(|g| g.refdes.as_str()).collect();
        taken.sort_by_key(|r| natural(r));
        theirs.sort_by_key(|r| natural(r));
        plan.notes.push(format!("the panel's rails hold it by {}; the boards' own holes {} take no guide pin (--guides names the holes otherwise)", taken.join(", "), theirs.join(", ")));
    }
    let holes: Vec<Pt> = plan.guides.iter().map(|g| g.at).collect();
    if holes.is_empty() && !rail_holes.is_empty() {
        let sizes: Vec<String> = rail_holes.iter().map(|h| format!("{h} mm (--pin {:.1})", ((h - 0.1) * 10.0).round() / 10.0)).collect();
        plan.notes.push(format!("the panel's rails have holes of {}: guide pins of {} mm fit none", sizes.join(", "), p.pin));
    }
    match holes.len() {
        0 => plan.notes.push(format!("the board has no holes for guide pins of {} mm (holes without a net, {:.2} to {:.2} mm): nothing holds it in place over the probes. pcbcraft testpoints --guides makes the holes", p.pin, p.pin + 0.05, p.pin + 0.3)),
        1 => plan.notes.push("one guide hole lets the board turn about it: a second one is needed, and a third to keep the board from going on the wrong way".into()),
        _ => {
            let ways = wrong_ways(&holes);
            if !ways.is_empty() {
                plan.notes.push(format!("the guide holes also take the pins with the board {}: a hole more, out of line with the others, prevents that", ways.join(", or ")));
            }
        }
    }
    for g in &plan.guides {
        for t in plan.points.iter().filter(|t| t.at.dist(g.at) < p.guide_room() + p.pad() / 2.0) {
            plan.notes.push(format!("{} is {:.1} mm from the guide hole {}: the pin's nut on the fixture needs that room", t.refdes, t.at.dist(g.at), g.refdes));
        }
    }
    // What is on the probed side decides how high the board rests above the fixture.
    let facing = board.parts.iter().filter(|q| !is_point(q) && q.has_nets() && (q.back == back || q.is_through())).count();
    if facing > 0 {
        plan.notes.push(format!("{facing} parts stand on the probed side or have leads through to it: the tallest sets how far above the fixture the board rests"));
    }

    if p.headers {
        // One pin for a net, however many points it has.
        let mut nets: Vec<usize> = Vec::new();
        for t in &plan.points {
            if !nets.contains(&t.net) {
                nets.push(t.net);
            }
        }
        let rows: Vec<usize> = nets.chunks(HEADER_PINS).map(|c| c.len().div_ceil(2).max(2)).collect();
        let gap = 2.0 * HEADER_PITCH;
        let width: f64 = rows.iter().map(|r| (r - 1) as f64 * HEADER_PITCH).sum::<f64>() + gap * (rows.len() - 1) as f64;
        // A strip along the lower edge for the headers, clear of the board and of the
        // fixture's own mounting holes in the corners.
        plan.outline.hi.y += 9.0;
        let room = plan.outline.w() - 2.0 * (MOUNT_INSET + MOUNT_DRILL + 2.0);
        if width > room {
            plan.outline.lo.x -= (width - room) / 2.0;
            plan.outline.hi.x += (width - room) / 2.0;
        }
        let mut x = plan.outline.center().x - width / 2.0;
        let y = plan.outline.hi.y - 3.5 - HEADER_PITCH;
        for (k, chunk) in nets.chunks(HEADER_PINS).enumerate() {
            let refdes = format!("J{}", k + 1);
            for (i, net) in chunk.iter().enumerate() {
                for t in plan.points.iter_mut().filter(|t| t.net == *net) {
                    t.out = Some((refdes.clone(), i + 1));
                }
            }
            plan.headers.push(Header { refdes, at: Pt::new(x, y), nets: chunk.to_vec() });
            x += (rows[k] - 1) as f64 * HEADER_PITCH + gap;
        }
    }

    if !p.bridges.is_empty() {
        let probed: Vec<usize> = plan.points.iter().map(|t| t.net).collect();
        let mut x = plan.outline.lo.x + MOUNT_INSET + MOUNT_DRILL + 4.0;
        let strip = plan.outline.hi.y + 3.0;
        for spec in &p.bridges {
            let pairs = bridge_pairs(board, spec)?;
            let mut kept = Vec::new();
            let mut common = Vec::new();
            let mut lost: Vec<&str> = Vec::new();
            for (a, b) in pairs {
                // The boards' grounds are one on the fixture: no switch between them.
                if is_ground(&board.nets[a]) && is_ground(&board.nets[b]) {
                    common.push((a, b));
                    continue;
                }
                let bare: Vec<&str> = [a, b].into_iter().filter(|n| !probed.contains(n)).map(|n| board.nets[n].as_str()).collect();
                if bare.is_empty() {
                    kept.push((a, b));
                }
                for n in bare {
                    if !lost.contains(&n) {
                        lost.push(n);
                    }
                }
            }
            if !lost.is_empty() {
                plan.notes.push(format!("bridge {spec}: no probe on {}: the fixture joins a pair only where both nets have a test point on the probed side", lost.join(", ")));
            }
            // Only the grounds: joined, and no switch to put them on.
            if kept.is_empty() && !common.is_empty() {
                plan.bridges.push(Bridge { refdes: String::new(), spec: spec.clone(), pairs: Vec::new(), common, at: Pt::default() });
                continue;
            }
            if kept.is_empty() {
                plan.notes.push(format!("bridge {spec}: no pair of nets left to join"));
                continue;
            }
            let refdes = format!("SW{}", plan.bridges.iter().filter(|b| !b.refdes.is_empty()).count() + 1);
            for (k, (a, b)) in kept.iter().enumerate() {
                if carries_supply(&board.nets[*a]) || carries_supply(&board.nets[*b]) {
                    plan.notes.push(format!(
                        "{refdes} position {}: {} = {} feeds a board, and a DIP switch carries some {DIP_MA} mA at most: switch it by a relay, or feed the board from the tester's own supply",
                        k + 1,
                        board.nets[*a],
                        board.nets[*b]
                    ));
                }
            }
            let n = kept.len();
            plan.bridges.push(Bridge { refdes, spec: spec.clone(), pairs: kept, common, at: Pt::new(x, strip) });
            x += (n - 1) as f64 * HEADER_PITCH + 8.0;
        }
        if plan.bridges.iter().any(|b| !b.pairs.is_empty()) {
            // A strip below the headers for the switches, which stand a row apart.
            plan.outline.hi.y += 3.0 + DIP_ROW + 4.0;
            let need = x - 8.0 + MOUNT_INSET + MOUNT_DRILL + 4.0;
            if need > plan.outline.hi.x {
                plan.outline.hi.x = need;
            }
        }
    }

    if let Some(m) = &p.modules {
        // The board stays at the lower edge, in the middle from left to right: what the module
        // has more than the board needs is one strip above it, where a tester's parts can go.
        let need = plan.outline;
        let Some((wide, deep)) = m.choose(need.w(), need.h() + m.room) else {
            let largest = m.sizes.iter().map(|s| m.size(s.0.max(s.1), s.0.min(s.1))).fold((0.0, 0.0), |a: (f64, f64), b| if b.0 * b.1 > a.0 * a.1 { b } else { a });
            let asked = if m.room > 0.0 { format!(" and a strip of {} mm above it", m.room) } else { String::new() };
            return Err(match m.fixed {
                Some((a, b)) => format!("the board with {} mm around it{asked} takes {:.1} x {:.1} mm: a module of {a} x {b} steps of {} mm does not hold it", p.margin, need.w(), need.h() + m.room, m.unit),
                None => format!("the board with {} mm around it{asked} takes {:.1} x {:.1} mm: no module holds it (the largest is {:.1} x {:.1} mm)", p.margin, need.w(), need.h() + m.room, largest.0, largest.1),
            });
        };
        let (w, h) = m.size(wide, deep);
        let c = need.center().x;
        plan.outline = Aabb { lo: Pt::new(c - w / 2.0, need.hi.y - h), hi: Pt::new(c + w / 2.0, need.hi.y) };
        plan.module = Some((wide, deep));
        plan.room = Some(Aabb { lo: plan.outline.lo, hi: Pt::new(plan.outline.hi.x, need.lo.y) });
        if m.fixed.is_none() {
            if let Some((tw, td)) = m.tightest(need.w(), need.h() + m.room).filter(|t| t.0 * t.1 < wide * deep) {
                plan.tighter = Some((tw, td, m.size(tw, td).1 - need.h()));
            }
        }
    }
    Ok(plan)
}

fn xy(head: &str, p: Pt) -> Sx {
    Sx::list(head, vec![Sx::num(p.x), Sx::num(p.y)])
}

fn stroke(width: f64) -> Sx {
    Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(width)]), Sx::list("type", vec![Sx::atom("solid")])])
}

fn text(name: &str, value: &str, y: f64, layer: &str, hide: bool) -> Sx {
    let mut v = vec![Sx::str(name), Sx::str(value), Sx::list("at", vec![Sx::num(0.0), Sx::num(y), Sx::num(0.0)]), Sx::list("layer", vec![Sx::str(layer)])];
    if hide {
        v.push(Sx::list("hide", vec![Sx::atom("yes")]));
    }
    v.push(Sx::list("effects", vec![Sx::list("font", vec![Sx::list("size", vec![Sx::num(0.8), Sx::num(0.8)]), Sx::list("thickness", vec![Sx::num(0.12)])])]));
    Sx::list("property", v)
}

/// A part of the fixture: it stays where the board under it says, so it is locked.
fn part(rng: &mut Rng, name: &str, refdes: &str, value: &str, at: Pt, ref_layer: &str, half: Pt, attrs: &[&str], pads: Vec<Sx>) -> Sx {
    let mut v = vec![
        Sx::str(format!("pcbcraft:{name}")),
        Sx::list("locked", vec![Sx::atom("yes")]),
        Sx::list("layer", vec![Sx::str("F.Cu")]),
        Sx::list("uuid", vec![Sx::str(rng.uuid())]),
        xy("at", at),
        text("Reference", refdes, -(half.y + 0.9), ref_layer, false),
        text("Value", value, half.y + 0.9, "F.Fab", true),
        Sx::list("attr", attrs.iter().map(|a| Sx::atom(*a)).collect()),
        Sx::list("fp_rect", vec![xy("start", Pt::new(-half.x, -half.y)), xy("end", half), stroke(0.05), Sx::list("fill", vec![Sx::atom("no")]), Sx::list("layer", vec![Sx::str("F.CrtYd")])]),
    ];
    v.extend(pads);
    Sx::list("footprint", v)
}

fn pad(name: &str, shape: &str, at: Pt, size: f64, drill: f64, net: Option<(usize, &str)>) -> Sx {
    let mut v = vec![
        Sx::str(name),
        Sx::atom(if net.is_some() { "thru_hole" } else { "np_thru_hole" }),
        Sx::atom(shape),
        xy("at", at),
        Sx::list("size", vec![Sx::num(size), Sx::num(size)]),
        Sx::list("drill", vec![Sx::num(drill)]),
        Sx::list("layers", vec![Sx::str("*.Cu"), Sx::str("*.Mask")]),
    ];
    if let Some((n, name)) = net {
        v.push(Sx::list("net", vec![Sx::num(n as f64), Sx::str(name)]));
    }
    Sx::list("pad", v)
}

/// What stands on a fixture besides its probes: the holes for the guide pins, its own mounting
/// holes, and in print the outline of the board that goes on it and what it is.
fn furniture(board: &Board, plan: &Plan, p: &JigParams, name: &str, rng: &mut Rng) -> Vec<Sx> {
    let mut items: Vec<Sx> = Vec::new();
    for g in &plan.guides {
        let r = p.guide_room();
        let value = format!("guide pin {} mm", p.pin);
        items.push(part(rng, &format!("GuidePin_{}mm", p.pin), &g.refdes, &value, g.on, "F.SilkS", Pt::new(r, r), &["board_only", "exclude_from_pos_files"], vec![pad("", "circle", Pt::default(), p.pin_mount, p.pin_mount, None)]));
        // The pin's nuts clamp the fixture from both sides: no copper under them.
        items.push(crate::testpoints::bare_ring(rng, &g.refdes, g.on, r));
    }
    let o = plan.outline;
    for (i, c) in [o.lo, Pt::new(o.hi.x, o.lo.y), Pt::new(o.lo.x, o.hi.y), o.hi].into_iter().enumerate() {
        let inward = Pt::new(if c.x == o.lo.x { MOUNT_INSET } else { -MOUNT_INSET }, if c.y == o.lo.y { MOUNT_INSET } else { -MOUNT_INSET });
        let r = MOUNT_DRILL / 2.0 + 1.6;
        items.push(part(rng, "MountingHole_3.2mm", &format!("H{}", i + 1), "M3", c + inward, "F.Fab", Pt::new(r, r), &["board_only", "exclude_from_bom", "exclude_from_pos_files"], vec![pad("", "circle", Pt::default(), MOUNT_DRILL, MOUNT_DRILL, None)]));
        items.push(crate::testpoints::bare_ring(rng, &format!("H{}", i + 1), c + inward, r));
    }

    // Where the board goes: its outline as seen through the fixture, and what it is.
    let mirror = |a: Pt| Pt::new(plan.board.lo.x + plan.board.hi.x - a.x, a.y);
    for (a, b) in &board.edges {
        items.push(Sx::list("gr_line", vec![xy("start", mirror(*a)), xy("end", mirror(*b)), stroke(0.15), Sx::list("layer", vec![Sx::str("F.SilkS")]), Sx::list("uuid", vec![Sx::str(rng.uuid())])]));
    }
    let mut label = format!("{name}: {} side down, {}{}", if plan.back { "back" } else { "front" }, p.probe.name, if p.sockets { " in sockets" } else { "" });
    if let Some((wide, deep)) = plan.module {
        label += &format!(", module {wide} x {deep}");
    }
    items.push(Sx::list(
        "gr_text",
        vec![
            Sx::str(label),
            xy("at", Pt::new(o.center().x, o.lo.y + 2.5)),
            Sx::list("layer", vec![Sx::str("F.SilkS")]),
            Sx::list("uuid", vec![Sx::str(rng.uuid())]),
            Sx::list("effects", vec![Sx::list("font", vec![Sx::list("size", vec![Sx::num(1.5), Sx::num(1.5)]), Sx::list("thickness", vec![Sx::num(0.2)])])]),
        ],
    ));
    items
}

/// How far around the board's box the tester's parts keep away, mm: room for fingers and for the
/// frame's posts.
const CLEAR_OF_BOARD: f64 = 3.0;

/// The name of the rule area under the board on a fixture with a tester.
pub const UNDER_BOARD: &str = "board under test";

/// The area under the board as a rule area that forbids nothing by itself: a name for rules and
/// component classes to speak of.
fn area_under_board(rng: &mut Rng, b: Aabb) -> Sx {
    let rule = |what: &str| Sx::list(what, vec![Sx::atom("allowed")]);
    let pts = [b.lo, Pt::new(b.hi.x, b.lo.y), b.hi, Pt::new(b.lo.x, b.hi.y)].map(|c| xy("xy", c));
    Sx::list(
        "zone",
        vec![
            Sx::list("net", vec![Sx::num(0.0)]),
            Sx::list("net_name", vec![Sx::str("")]),
            Sx::list("layers", vec![Sx::str("F.Cu"), Sx::str("B.Cu")]),
            Sx::list("uuid", vec![Sx::str(rng.uuid())]),
            Sx::list("name", vec![Sx::str(UNDER_BOARD)]),
            Sx::list("hatch", vec![Sx::atom("edge"), Sx::num(0.5)]),
            Sx::list("connect_pads", vec![Sx::list("clearance", vec![Sx::num(0.0)])]),
            Sx::list("min_thickness", vec![Sx::num(0.25)]),
            Sx::list("keepout", vec![rule("tracks"), rule("vias"), rule("pads"), rule("copperpour"), rule("footprints")]),
            Sx::list("fill", vec![Sx::list("thermal_gap", vec![Sx::num(0.5)]), Sx::list("thermal_bridge_width", vec![Sx::num(0.5)])]),
            Sx::list("polygon", vec![Sx::list("pts", pts.to_vec())]),
        ],
    )
}

/// Seat a tester on the fixture. The tester's board comes from a schematic of its own (`pcbcraft
/// new`) and has a part named after every test point of the board under test: those go where the
/// plan puts the probes and are locked there, and the fixture's holes and print are added. The
/// rest of the tester's parts stay where they were, to be placed around the probes.
pub fn seat(tester: &mut Board, doc: &mut crate::kicad::Doc, board: &Board, plan: &Plan, p: &JigParams, name: &str) -> Result<usize, String> {
    let missing: Vec<&str> = plan.points.iter().filter(|t| !tester.parts.iter().any(|q| q.refdes == t.refdes)).map(|t| t.refdes.as_str()).collect();
    if !missing.is_empty() {
        let shown = missing.iter().take(8).copied().collect::<Vec<_>>().join(", ");
        return Err(format!("the tester's board has no part for {} of the test points ({shown}{}): its schematic must have one for every probe", missing.len(), if missing.len() > 8 { " …" } else { "" }));
    }
    for t in &plan.points {
        for q in tester.parts.iter_mut().filter(|q| q.refdes == t.refdes) {
            if q.pads.len() != 1 {
                return Err(format!("{} on the tester's board has {} pads: a probe has one", q.refdes, q.pads.len()));
            }
            if q.pads[0].net == NO_NET || tester.nets[q.pads[0].net].is_empty() {
                return Err(format!("{} on the tester's board is connected to nothing", q.refdes));
            }
            q.pos = t.on;
            q.rot = 0.0;
            q.locked = true;
        }
    }
    let mut rng = Rng::new(0x5345_4154 ^ plan.points.len() as u64);
    let mut more = furniture(board, plan, p, name, &mut rng);
    // The area under the board gets a name. Which of the tester's parts may stand there is for
    // its component classes to say (low parts may, connectors may not).
    more.push(area_under_board(&mut rng, plan.board.grow(CLEAR_OF_BOARD)));
    doc.root.items_mut().ok_or("the tester's board file is not a list")?.extend(more);
    Ok(plan.points.len())
}

/// The fixture as a KiCad board file: probes, guide pin holes, headers and mounting holes in
/// place, nothing routed. `name` is the board's name, printed on the fixture.
pub fn board_text(board: &Board, plan: &Plan, p: &JigParams, name: &str) -> String {
    // The fixture's own net numbers: the probed nets in the order of the points.
    // The boards' grounds joined by a bridge are one net of the fixture, under the first's name.
    let mut alias: Vec<usize> = (0..board.nets.len()).collect();
    for br in &plan.bridges {
        for (a, b) in &br.common {
            let (ra, rb) = (root(&alias, *a), root(&alias, *b));
            if ra != rb {
                alias[rb] = ra;
            }
        }
    }
    let one = |net: usize| root(&alias, net);
    let mut nets: Vec<usize> = Vec::new();
    for t in &plan.points {
        if !nets.contains(&one(t.net)) {
            nets.push(one(t.net));
        }
    }
    let number = |net: usize| nets.iter().position(|n| *n == one(net)).map_or(0, |i| i + 1);
    let net_name = |net: usize| board.nets[one(net)].as_str();
    let mut rng = Rng::new(0x4A49_4721 ^ plan.points.len() as u64);
    let mut items = vec![
        Sx::list("version", vec![Sx::atom("20241229")]),
        Sx::list("generator", vec![Sx::str("pcbcraft")]),
        Sx::list("generator_version", vec![Sx::str(env!("CARGO_PKG_VERSION"))]),
        Sx::list("general", vec![Sx::list("thickness", vec![Sx::num(1.6)])]),
        Sx::list("paper", vec![Sx::str("A4")]),
        crate::import::layer_table(2),
        Sx::list("setup", vec![Sx::list("pad_to_mask_clearance", vec![Sx::num(0.0)])]),
        Sx::list("net", vec![Sx::num(0.0), Sx::str("")]),
    ];
    for (i, n) in nets.iter().enumerate() {
        items.push(Sx::list("net", vec![Sx::num((i + 1) as f64), Sx::str(board.nets[*n].clone())]));
    }

    let (d, hole) = (p.pad(), p.drill());
    let probe = format!("Probe_{}{}", p.probe.name, if p.sockets { "_socket" } else { "" });
    for t in &plan.points {
        let half = Pt::new(d / 2.0 + 0.05, d / 2.0 + 0.05);
        // Probes are put in by hand and no schematic knows them: the assembly house hears
        // nothing of them, in the bill of materials or the placement list.
        items.push(part(&mut rng, &probe, &t.refdes, &board.nets[t.net], t.on, "F.Fab", half, &["through_hole", "board_only", "exclude_from_pos_files"], vec![pad("1", "circle", Pt::default(), d, hole, Some((number(t.net), net_name(t.net))))]));
    }
    for h in &plan.headers {
        let rows = h.nets.len().div_ceil(2).max(2);
        let span = (rows - 1) as f64 * HEADER_PITCH;
        // The footprint's origin is its middle, so that its box is the same on every side.
        let mid = Pt::new(span / 2.0, HEADER_PITCH / 2.0);
        let pads = (0..2 * rows)
            .map(|i| {
                let at = Pt::new((i / 2) as f64 * HEADER_PITCH, (i % 2) as f64 * HEADER_PITCH) - mid;
                let net = h.nets.get(i).map(|n| (number(*n), net_name(*n)));
                // A pin past the last net is still a soldered pin: it holds the header.
                pad(&(i + 1).to_string(), if i == 0 { "rect" } else { "circle" }, at, HEADER_PAD, HEADER_DRILL, Some(net.unwrap_or((0, ""))))
            })
            .collect();
        let half = mid + Pt::new(HEADER_PITCH / 2.0 + 0.25, HEADER_PITCH / 2.0 + 0.25);
        items.push(part(&mut rng, &format!("PinHeader_2x{rows:02}_P2.54mm"), &h.refdes, &format!("Conn_02x{rows:02}"), h.at + mid, "F.SilkS", half, &["through_hole", "board_only"], pads));
    }
    for br in plan.bridges.iter().filter(|b| !b.pairs.is_empty()) {
        // Position i joins pin i (one board) and pin 2n+1-i (the other), as on a DIP switch.
        let n = br.pairs.len();
        let span = (n - 1) as f64 * HEADER_PITCH;
        let mid = Pt::new(span / 2.0, DIP_ROW / 2.0);
        let mut pads = Vec::new();
        for (i, (a, b)) in br.pairs.iter().enumerate() {
            let x = i as f64 * HEADER_PITCH;
            pads.push(pad(&(i + 1).to_string(), if i == 0 { "rect" } else { "circle" }, Pt::new(x, 0.0) - mid, HEADER_PAD, HEADER_DRILL, Some((number(*a), net_name(*a)))));
            pads.push(pad(&(2 * n - i).to_string(), "circle", Pt::new(x, DIP_ROW) - mid, HEADER_PAD, HEADER_DRILL, Some((number(*b), net_name(*b)))));
        }
        let half = mid + Pt::new(HEADER_PITCH / 2.0 + 0.5, 1.5);
        items.push(part(&mut rng, &format!("SW_DIP_SPSTx{n:02}"), &br.refdes, &format!("DIP switch {n}: {}", br.spec), br.at + mid, "F.SilkS", half, &["through_hole", "board_only"], pads));
    }
    items.extend(furniture(board, plan, p, name, &mut rng));
    let o = plan.outline;
    items.push(Sx::list("gr_rect", vec![xy("start", o.lo), xy("end", o.hi), stroke(0.1), Sx::list("fill", vec![Sx::atom("no")]), Sx::list("layer", vec![Sx::str("Edge.Cuts")]), Sx::list("uuid", vec![Sx::str(rng.uuid())])]));
    Sx::list("kicad_pcb", items).write()
}

fn root(alias: &[usize], mut n: usize) -> usize {
    while alias[n] != n {
        n = alias[n];
    }
    n
}

fn pt(p: Pt) -> Json {
    // Hundredths of a millimetre: finer than any hole is drilled.
    Json::Arr(vec![((p.x * 100.0).round() / 100.0).into(), ((p.y * 100.0).round() / 100.0).into()])
}

/// The pin map: which probe touches which net, and where each net comes out. It is what the
/// tester's program and a later fixture for a changed board are made from.
pub fn pin_map(board: &Board, plan: &Plan, p: &JigParams, name: &str) -> Json {
    let points = plan
        .points
        .iter()
        .map(|t| {
            let mut v = vec![("ref", Json::str(t.refdes.clone())), ("net", Json::str(board.nets[t.net].clone())), ("board", pt(t.at)), ("fixture", pt(t.on))];
            if let Some(s) = &t.section {
                v.push(("section", Json::str(s.clone())));
                v.push(("board_net", Json::str(board.nets[t.net][s.len() + 1..].to_string())));
            }
            if let Some((header, pin)) = &t.out {
                v.push(("header", Json::str(header.clone())));
                v.push(("pin", (*pin).into()));
            }
            Json::obj(v)
        })
        .collect();
    let guides = plan.guides.iter().map(|g| Json::obj(vec![("ref", Json::str(g.refdes.clone())), ("board", pt(g.at)), ("fixture", pt(g.on)), ("hole", g.drill.into())])).collect();
    let mut v = vec![
        ("board", Json::str(name)),
        ("side", Json::str(if plan.back { "back" } else { "front" })),
        ("probe", Json::str(p.probe.name)),
        ("sockets", p.sockets.into()),
        ("probe_drill", p.drill().into()),
        ("guide_pin", p.pin.into()),
        ("guide_collar", p.collar.into()),
        ("guide_mount", p.pin_mount.into()),
        ("outline", Json::Arr(vec![pt(plan.board.lo), pt(plan.board.hi)])),
        ("points", Json::Arr(points)),
        ("guides", Json::Arr(guides)),
    ];
    if !plan.sections.is_empty() {
        let secs = plan
            .sections
            .iter()
            .map(|s| {
                let refs: Vec<Json> = plan.points.iter().filter(|t| t.section.as_deref() == Some(&s.prefix)).map(|t| Json::str(t.refdes.clone())).collect();
                Json::obj(vec![("prefix", Json::str(s.prefix.clone())), ("area", Json::Arr(vec![pt(s.area.lo), pt(s.area.hi)])), ("points", Json::Arr(refs))])
            })
            .collect();
        v.push(("sections", Json::Arr(secs)));
    }
    if !plan.bridges.is_empty() {
        let brs = plan
            .bridges
            .iter()
            .map(|b| {
                let n = b.pairs.len();
                let pos = b
                    .pairs
                    .iter()
                    .enumerate()
                    .map(|(i, (x, y))| {
                        let supply = carries_supply(&board.nets[*x]) || carries_supply(&board.nets[*y]);
                        Json::obj(vec![("position", (i + 1).into()), ("pins", Json::Arr(vec![(i + 1).into(), (2 * n - i).into()])), ("nets", Json::Arr(vec![Json::str(board.nets[*x].clone()), Json::str(board.nets[*y].clone())])), ("supply", supply.into())])
                    })
                    .collect();
                let common = b.common.iter().map(|(x, y)| Json::Arr(vec![Json::str(board.nets[*x].clone()), Json::str(board.nets[*y].clone())])).collect();
                let r = if b.refdes.is_empty() { Json::Null } else { Json::str(b.refdes.clone()) };
                Json::obj(vec![("ref", r), ("spec", Json::str(b.spec.clone())), ("positions", Json::Arr(pos)), ("common", Json::Arr(common))])
            })
            .collect();
        v.push(("bridges", Json::Arr(brs)));
    }
    if !plan.shunts.is_empty() {
        let shunts = plan
            .shunts
            .iter()
            .map(|s| {
                let end = |e: &(usize, Option<String>)| Json::obj(vec![("net", Json::str(board.nets[e.0].clone())), ("point", e.1.clone().map_or(Json::Null, Json::str))]);
                Json::obj(vec![("ref", Json::str(s.refdes.clone())), ("value", Json::str(s.value.clone())), ("ends", Json::Arr(vec![end(&s.ends[0]), end(&s.ends[1])]))])
            })
            .collect();
        v.push(("shunts", Json::Arr(shunts)));
    }
    // What a frame is made from: the fixture's own box, its module, and the strip left free.
    v.push(("fixture_outline", Json::Arr(vec![pt(plan.outline.lo), pt(plan.outline.hi)])));
    if let (Some((wide, deep)), Some(m)) = (plan.module, &p.modules) {
        v.push(("module", Json::obj(vec![("unit", m.unit.into()), ("wide", wide.into()), ("deep", deep.into())])));
    }
    if let Some(r) = plan.room {
        v.push(("room", Json::Arr(vec![pt(r.lo), pt(r.hi)])));
    }
    Json::obj(v)
}
