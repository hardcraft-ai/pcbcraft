// SPDX-License-Identifier: Apache-2.0
//! Test points: a bare pad on every net worth probing, put on a free spot next to the net.
//! With a point on each interesting net the board can be probed by hand, and a bed-of-nails
//! fixture can be laid out from the same coordinates (`jig`). Holes for the fixture's guide pins
//! are made here too: they are part of the board, not of the fixture.

use crate::board::*;
use crate::geom::*;
use crate::kicad::Doc;
use crate::rng::Rng;
use crate::sexpr::Sx;

#[derive(Clone, Debug)]
pub struct TestPointParams {
    /// Pad diameter, mm.
    pub size: f64,
    /// Pads on the back of the board (the usual side for a fixture) or on the front.
    pub back: bool,
    /// Also nets that only have a generated name such as "Net-(R1-Pad2)".
    pub all: bool,
    /// Only these nets, when not empty.
    pub nets: Vec<usize>,
    /// Free space around a point, mm.
    pub spacing: f64,
    /// Smallest distance between two points, centre to centre, mm: the pitch of the probes that
    /// are to touch them. 0: only `spacing` keeps them apart.
    pub pitch: f64,
    /// Places to stay clear of, each with its radius, mm: holes made in the same run, which the
    /// board model does not hold yet.
    pub keep_clear: Vec<(Pt, f64)>,
}

impl Default for TestPointParams {
    fn default() -> TestPointParams {
        TestPointParams { size: 1.0, back: true, all: false, nets: Vec::new(), spacing: 0.4, pitch: 0.0, keep_clear: Vec::new() }
    }
}

#[derive(Debug, Default)]
pub struct TestPointReport {
    /// (reference, net, position)
    pub added: Vec<(String, usize, Pt)>,
    /// Nets that got no point because no free spot was found near them.
    pub no_room: Vec<usize>,
    /// Points for a shunt's end that found room only further from its pad than measures at the
    /// shunt: the point, the shunt, the net, the distance in mm.
    pub far: Vec<(String, String, usize, f64)>,
}

/// The component class that marks a part as a shunt: a resistor in the supply line of one part
/// of the board, across which a fixture measures that part's current.
pub const SHUNT_CLASS: &str = "Shunt";
/// How near to a shunt's pad a test point must be to measure at the shunt itself, mm.
pub const KELVIN: f64 = 3.0;

/// A shunt: of the class, with two pads on two nets.
/// Whether a square of half-side `half` round `q` reaches into a keep-out that `forbids` it.
fn kept_out(keepouts: &[crate::board::Keepout], q: Pt, half: f64, forbids: impl Fn(&crate::board::Keepout) -> bool) -> bool {
    keepouts.iter().filter(|k| forbids(k) && k.poly.len() > 2).any(|k| {
        crate::geom::point_in_poly(q, &k.poly) || (0..k.poly.len()).any(|i| dist_pt_seg(q, k.poly[i], k.poly[(i + 1) % k.poly.len()]) < half * std::f64::consts::SQRT_2)
    })
}

pub fn is_shunt(q: &Part) -> bool {
    q.classes.iter().any(|c| c == SHUNT_CLASS) && q.pads.len() == 2 && q.pads[0].net != NO_NET && q.pads[1].net != NO_NET && q.pads[0].net != q.pads[1].net
}

/// Is the net worth a test point? Named signals and supplies are; nets KiCad named by itself
/// and pins left unconnected are not.
pub fn interesting(name: &str) -> bool {
    !name.is_empty() && !name.starts_with("unconnected-") && !name.starts_with("Net-(")
}

/// Add test points to the board file. The board must be read again afterwards (the new parts are
/// in the file tree, not in the model), and routed again: the new pads take room.
pub fn add(board: &Board, doc: &mut Doc, p: &TestPointParams) -> TestPointReport {
    let mut rep = TestPointReport::default();
    let pads = board.net_pads();
    let region = board.bbox().grow(-(board.rules.edge_clearance + p.size / 2.0 + 0.3));
    let keepouts = board.abs_keepouts();
    let half = p.size / 2.0 + p.spacing;
    // Courtyards in the way on the chosen side, and the holes of the parts on the other.
    // A part the size of the board (an outline footprint) is in the way only where its pads are.
    let board_area = board.bbox().area();
    let mut taken: Vec<Aabb> = Vec::new();
    for q in &board.parts {
        // Of a part on the other side, its holes alone.
        if q.back != p.back {
            taken.extend(q.holes().map(|h| q.abs_box(h.0).grow(0.3)));
            continue;
        }
        let body = q.abs_body();
        if body.area() < 0.4 * board_area {
            taken.push(body);
            continue;
        }
        for d in &q.pads {
            let (c, e) = (q.to_abs(d.pos), d.hx.max(d.hy) + 0.3);
            taken.push(Aabb { lo: Pt::new(c.x - e, c.y - e), hi: Pt::new(c.x + e, c.y + e) });
        }
    }
    for (c, r) in &p.keep_clear {
        taken.push(Aabb { lo: Pt::new(c.x - r, c.y - r), hi: Pt::new(c.x + r, c.y + r) });
    }
    // Points the board has already on this side, and those made below: a probe needs its pitch
    // to every one of them.
    let mut points: Vec<Pt> = board.parts.iter().filter(|q| q.refdes.starts_with("TP") && (q.back == p.back || q.is_through())).map(|q| q.center()).collect();
    let has_tp: Vec<usize> = board.parts.iter().filter(|q| q.refdes.starts_with("TP")).flat_map(|q| q.pads.iter().map(|d| d.net)).collect();
    let mut number = board.parts.iter().filter_map(|q| q.refdes.strip_prefix("TP").and_then(|n| n.parse::<usize>().ok())).max().unwrap_or(0);
    let mut rng = Rng::new(0x5450 ^ board.parts.len() as u64);
    let layer = if p.back { board.layers.last().cloned().unwrap_or_else(|| "B.Cu".into()) } else { board.layers[0].clone() };
    let side = if p.back { "B" } else { "F" };

    // What gets a point, and where it should be near. First both ends of every shunt, each by its
    // own pad: the voltage across a shunt is measured at the shunt, not somewhere along its nets.
    // Then every wanted net that has no point yet, near the middle of the net.
    let mut jobs: Vec<(usize, Pt, Vec<Pt>, Option<&str>)> = Vec::new();
    for q in board.parts.iter().filter(|q| is_shunt(q)) {
        for d in &q.pads {
            let at = q.to_abs(d.pos);
            let has = board.parts.iter().any(|t| t.refdes.starts_with("TP") && t.pads.iter().any(|x| x.net == d.net) && t.center().dist(at) <= KELVIN);
            if !has {
                jobs.push((d.net, at, vec![at], Some(q.refdes.as_str())));
            }
        }
    }
    for net in 1..board.nets.len() {
        let wanted = if p.nets.is_empty() { p.all && !board.nets[net].starts_with("unconnected-") || interesting(&board.nets[net]) } else { p.nets.contains(&net) };
        if !wanted || pads[net].len() < 2 || has_tp.contains(&net) || jobs.iter().any(|j| j.0 == net) {
            continue;
        }
        let c = pads[net].iter().fold(Pt::default(), |a, b| a + *b) * (1.0 / pads[net].len() as f64);
        jobs.push((net, c, pads[net].clone(), None));
    }
    for (net, c, near, shunt) in jobs {
        // Nearest free spot to where the point should be, searched in growing rings.
        let home = Pt::new((c.x * 2.0).round() / 2.0, (c.y * 2.0).round() / 2.0);
        let free = |q: Pt| {
            let b = Aabb { lo: Pt::new(q.x - half, q.y - half), hi: Pt::new(q.x + half, q.y + half) };
            q.x >= region.lo.x && q.y >= region.lo.y && q.x <= region.hi.x && q.y <= region.hi.y
                && taken.iter().all(|t| t.overlap(&b) == 0.0)
                && points.iter().all(|t| t.dist(q) >= p.pitch)
                && board.edges.iter().all(|e| dist_pt_seg(q, e.0, e.1) >= board.rules.edge_clearance + half)
                && !kept_out(&keepouts, q, half, |k| k.no_parts || k.no_tracks)
        };
        let mut spot = if free(home) { Some(home) } else { None };
        let mut r = 1i64;
        while spot.is_none() && r <= 80 {
            let mut best: Option<(f64, Pt)> = None;
            for k in -r..=r {
                for (dx, dy) in [(k, -r), (k, r), (-r, k), (r, k)] {
                    let q = Pt::new(home.x + dx as f64 * 0.5, home.y + dy as f64 * 0.5);
                    if free(q) {
                        let d = near.iter().map(|a| a.dist(q)).fold(f64::INFINITY, f64::min);
                        if best.is_none_or(|b| d < b.0) {
                            best = Some((d, q));
                        }
                    }
                }
            }
            spot = best.map(|b| b.1);
            r += 1;
        }
        let Some(at) = spot else {
            rep.no_room.push(net);
            continue;
        };
        taken.push(Aabb { lo: Pt::new(at.x - half, at.y - half), hi: Pt::new(at.x + half, at.y + half) });
        points.push(at);
        number += 1;
        let refdes = format!("TP{number}");
        if let Some(sh) = shunt.filter(|_| at.dist(c) > KELVIN) {
            rep.far.push((refdes.clone(), sh.to_string(), net, at.dist(c)));
        }
        let text = |name: &str, value: &str, layer: &str, hide: bool| {
            let mut v = vec![
                Sx::str(name),
                Sx::str(value),
                Sx::list("at", vec![Sx::num(0.0), Sx::num(-(p.size / 2.0 + 0.9)), Sx::num(0.0)]),
                Sx::list("layer", vec![Sx::str(layer)]),
            ];
            if hide {
                v.push(Sx::list("hide", vec![Sx::atom("yes")]));
            }
            let mut fx = vec![Sx::list("font", vec![Sx::list("size", vec![Sx::num(0.8), Sx::num(0.8)]), Sx::list("thickness", vec![Sx::num(0.12)])])];
            if p.back {
                fx.push(Sx::list("justify", vec![Sx::atom("mirror")]));
            }
            v.push(Sx::list("effects", fx));
            Sx::list("property", v)
        };
        let node = Sx::list(
            "footprint",
            vec![
                Sx::str(format!("pcbcraft:TestPoint_D{}mm", p.size)),
                Sx::list("layer", vec![Sx::str(layer.clone())]),
                Sx::list("uuid", vec![Sx::str(rng.uuid())]),
                Sx::list("at", vec![Sx::num(at.x), Sx::num(at.y)]),
                text("Reference", &refdes, &format!("{side}.SilkS"), false),
                text("Value", &board.nets[net], &format!("{side}.Fab"), true),
                // Not in the schematic and nothing to buy or place.
                Sx::list("attr", vec![Sx::atom("exclude_from_pos_files"), Sx::atom("exclude_from_bom"), Sx::atom("board_only")]),
                Sx::list(
                    "fp_circle",
                    vec![
                        Sx::list("center", vec![Sx::num(0.0), Sx::num(0.0)]),
                        Sx::list("end", vec![Sx::num(p.size / 2.0 + 0.25), Sx::num(0.0)]),
                        Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(0.05)]), Sx::list("type", vec![Sx::atom("solid")])]),
                        Sx::list("fill", vec![Sx::atom("no")]),
                        Sx::list("layer", vec![Sx::str(format!("{side}.CrtYd"))]),
                    ],
                ),
                Sx::list(
                    "pad",
                    vec![
                        Sx::str("1"),
                        Sx::atom("smd"),
                        Sx::atom("circle"),
                        Sx::list("at", vec![Sx::num(0.0), Sx::num(0.0)]),
                        Sx::list("size", vec![Sx::num(p.size), Sx::num(p.size)]),
                        Sx::list("layers", vec![Sx::str(layer.clone()), Sx::str(format!("{side}.Mask"))]),
                        Sx::list("net", vec![Sx::num(net as f64), Sx::str(board.nets[net].clone())]),
                    ],
                ),
            ],
        );
        doc.root.items_mut().expect("board file is a list").push(node);
        rep.added.push((refdes, net, at));
    }
    rep
}

/// A round area on both outer layers where no track, via or pour may go: under a nut, a screw
/// head or the collar of a guide pin, where metal rests on the board.
pub(crate) fn bare_ring(rng: &mut Rng, name: &str, at: Pt, r: f64) -> Sx {
    bare_ring_on(rng, name, at, r, &["F.Cu", "B.Cu"])
}

/// The same on the copper layers named.
pub(crate) fn bare_ring_on(rng: &mut Rng, name: &str, at: Pt, r: f64, layers: &[&str]) -> Sx {
    let pts = (0..16).map(|i| {
        let a = (i as f64 + 0.5) / 16.0 * std::f64::consts::TAU;
        // The corners of the polygon stand outside the circle, so its sides touch it.
        let c = r / (std::f64::consts::PI / 16.0).cos();
        Sx::list("xy", vec![Sx::num(((at.x + c * a.cos()) * 1000.0).round() / 1000.0), Sx::num(((at.y + c * a.sin()) * 1000.0).round() / 1000.0)])
    });
    let rule = |what: &str, allowed: bool| Sx::list(what, vec![Sx::atom(if allowed { "allowed" } else { "not_allowed" })]);
    Sx::list(
        "zone",
        vec![
            Sx::list("net", vec![Sx::num(0.0)]),
            Sx::list("net_name", vec![Sx::str("")]),
            Sx::list(if layers.len() == 1 { "layer" } else { "layers" }, layers.iter().map(|l| Sx::str(*l)).collect()),
            Sx::list("uuid", vec![Sx::str(rng.uuid())]),
            Sx::list("name", vec![Sx::str(name)]),
            Sx::list("hatch", vec![Sx::atom("edge"), Sx::num(0.5)]),
            Sx::list("connect_pads", vec![Sx::list("clearance", vec![Sx::num(0.0)])]),
            Sx::list("min_thickness", vec![Sx::num(0.25)]),
            Sx::list("keepout", vec![rule("tracks", false), rule("vias", false), rule("pads", true), rule("copperpour", false), rule("footprints", true)]),
            Sx::list("fill", vec![Sx::list("thermal_gap", vec![Sx::num(0.5)]), Sx::list("thermal_bridge_width", vec![Sx::num(0.5)])]),
            Sx::list("polygon", vec![Sx::list("pts", pts.collect())]),
        ],
    )
}

/// Does a hole of this drill take a guide pin of this diameter? A little larger than the pin: a
/// tighter hole binds, a looser one lets the points wander off their probes.
pub fn guide_fits(drill: f64, pin: f64) -> bool {
    drill > pin + 0.02 && drill < pin + 0.35
}

/// A hole for a guide pin: one that fits the pin and belongs to no net, with copper or without.
pub fn is_guide(pad: &Pad, pin: f64) -> bool {
    pad.kind != PadKind::Smd && pad.net == NO_NET && guide_fits(pad.drill, pin)
}

/// Make holes for the guide pins of a fixture, until the board has `count` of them: holes without
/// copper near the corners, 0.1 mm larger than the pin, each in a ring kept bare of copper where
/// the pin's collar (of diameter `collar`) rests. Three corners of four are taken in turn,
/// so the board goes on the pins one way only. Returns the new holes: name, place and the room
/// each needs around it. Like the points, they are in the file tree and not in the model.
pub fn add_guides(board: &Board, doc: &mut Doc, count: usize, pin: f64, collar: f64) -> Vec<(String, Pt, f64)> {
    let drill = ((pin + 0.1) * 100.0).round() / 100.0;
    // The pin's collar rests against the board around the hole.
    let keep = (drill / 2.0 + 1.0).max(collar / 2.0 + 0.25);
    let keepouts = board.abs_keepouts();
    let bb = board.bbox();
    let inset = board.rules.edge_clearance + keep + 0.5;
    let region = bb.grow(-inset);
    let board_area = bb.area();
    // A hole goes through: parts on both sides are in the way.
    let mut taken: Vec<Aabb> = Vec::new();
    let mut have: Vec<Pt> = Vec::new();
    for q in &board.parts {
        have.extend(q.pads.iter().filter(|d| is_guide(d, pin)).map(|d| q.to_abs(d.pos)));
        let body = q.abs_body();
        if body.area() < 0.4 * board_area {
            taken.push(body);
            continue;
        }
        for d in &q.pads {
            let (c, e) = (q.to_abs(d.pos), d.hx.max(d.hy) + 0.3);
            taken.push(Aabb { lo: Pt::new(c.x - e, c.y - e), hi: Pt::new(c.x + e, c.y + e) });
        }
    }
    let mut number = board.parts.iter().filter_map(|q| q.refdes.strip_prefix("LOC").and_then(|n| n.parse::<usize>().ok())).max().unwrap_or(0);
    let mut rng = Rng::new(0x4C4F_4331 ^ board.parts.len() as u64);
    let mut made = Vec::new();
    for corner in [region.lo, region.hi, Pt::new(region.hi.x, region.lo.y), Pt::new(region.lo.x, region.hi.y)] {
        if have.len() >= count {
            break;
        }
        // A corner that has a hole already is done.
        if have.iter().any(|h| h.dist(corner) < 0.25 * bb.w().min(bb.h())) {
            continue;
        }
        let free = |q: Pt| {
            let b = Aabb { lo: Pt::new(q.x - keep, q.y - keep), hi: Pt::new(q.x + keep, q.y + keep) };
            q.x >= region.lo.x && q.y >= region.lo.y && q.x <= region.hi.x && q.y <= region.hi.y
                && taken.iter().all(|t| t.overlap(&b) == 0.0)
                && board.edges.iter().all(|e| dist_pt_seg(q, e.0, e.1) >= inset - 1e-9)
                && !kept_out(&keepouts, q, keep, |k| k.no_parts || k.no_vias)
        };
        // Nearest free spot to the corner, in growing rings of half a millimetre.
        let mut spot = if free(corner) { Some(corner) } else { None };
        let mut r = 1i64;
        while spot.is_none() && r <= 60 {
            let mut best: Option<(f64, Pt)> = None;
            for k in -r..=r {
                for (dx, dy) in [(k, -r), (k, r), (-r, k), (r, k)] {
                    let q = Pt::new(corner.x + dx as f64 * 0.5, corner.y + dy as f64 * 0.5);
                    if free(q) && best.is_none_or(|b| q.dist(corner) < b.0) {
                        best = Some((q.dist(corner), q));
                    }
                }
            }
            spot = best.map(|b| b.1);
            r += 1;
        }
        let Some(at) = spot else { continue };
        taken.push(Aabb { lo: Pt::new(at.x - keep, at.y - keep), hi: Pt::new(at.x + keep, at.y + keep) });
        have.push(at);
        number += 1;
        let refdes = format!("LOC{number}");
        let ring = |layer: &str| {
            Sx::list(
                "fp_circle",
                vec![
                    Sx::list("center", vec![Sx::num(0.0), Sx::num(0.0)]),
                    Sx::list("end", vec![Sx::num(keep), Sx::num(0.0)]),
                    Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(0.05)]), Sx::list("type", vec![Sx::atom("solid")])]),
                    Sx::list("fill", vec![Sx::atom("no")]),
                    Sx::list("layer", vec![Sx::str(layer)]),
                ],
            )
        };
        let text = |name: &str, value: &str| {
            Sx::list(
                "property",
                vec![
                    Sx::str(name),
                    Sx::str(value),
                    Sx::list("at", vec![Sx::num(0.0), Sx::num(-(keep + 0.9)), Sx::num(0.0)]),
                    Sx::list("layer", vec![Sx::str("F.Fab")]),
                    Sx::list("effects", vec![Sx::list("font", vec![Sx::list("size", vec![Sx::num(0.8), Sx::num(0.8)]), Sx::list("thickness", vec![Sx::num(0.12)])])]),
                ],
            )
        };
        let node = Sx::list(
            "footprint",
            vec![
                Sx::str(format!("pcbcraft:GuideHole_{drill}mm")),
                Sx::list("locked", vec![Sx::atom("yes")]),
                Sx::list("layer", vec![Sx::str("F.Cu")]),
                Sx::list("uuid", vec![Sx::str(rng.uuid())]),
                Sx::list("at", vec![Sx::num(at.x), Sx::num(at.y)]),
                text("Reference", &refdes),
                text("Value", &format!("guide pin {pin} mm")),
                Sx::list("attr", vec![Sx::atom("exclude_from_pos_files"), Sx::atom("exclude_from_bom"), Sx::atom("board_only")]),
                ring("F.CrtYd"),
                ring("B.CrtYd"),
                Sx::list(
                    "pad",
                    vec![
                        Sx::str(""),
                        Sx::atom("np_thru_hole"),
                        Sx::atom("circle"),
                        Sx::list("at", vec![Sx::num(0.0), Sx::num(0.0)]),
                        Sx::list("size", vec![Sx::num(drill), Sx::num(drill)]),
                        Sx::list("drill", vec![Sx::num(drill)]),
                        Sx::list("layers", vec![Sx::str("*.Cu"), Sx::str("*.Mask")]),
                    ],
                ),
            ],
        );
        let ring = bare_ring(&mut rng, &refdes, at, keep);
        let items = doc.root.items_mut().expect("board file is a list");
        items.push(node);
        items.push(ring);
        made.push((refdes, at, keep));
    }
    made
}

/// What to know about the test points a board has, for its check: a point whose value names
/// another net than the one it is on, two points on one signal, points on both sides or on the side
/// the parts are on (a bed of nails touches one side, the one without parts).
pub fn review(board: &Board) -> Vec<String> {
    let points: Vec<&Part> = board.parts.iter().filter(|q| crate::jig::is_point(q)).collect();
    let mut out = Vec::new();
    if points.is_empty() {
        return out;
    }
    let norm = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_uppercase();
    // On a panel the board's prefix (T-, M-) comes before the net's own name.
    let net_of = |q: &Part| {
        let n = board.net_name(q.pads[0].net).to_string();
        let b = n.as_bytes();
        if b.len() > 2 && b[0].is_ascii_uppercase() && b[1] == b'-' { n[2..].to_string() } else { n }
    };
    let short = |n: &str| n.rsplit('/').next().unwrap_or(n).to_string();
    // A value that names a net: anything but the footprint's own words or the reference.
    // A role (connector:pin, SWD_DATA:SW_UART_RX) or a shunt's end (SHUNT_RS1+) names no net.
    let generic = |q: &Part| {
        let v = norm(&q.value);
        v.is_empty() || v.starts_with("TESTPOINT") || v == "TP" || v == norm(&q.refdes) || v == "PAD" || q.value.contains(':') || v.starts_with("SHUNT")
    };
    for q in &points {
        if generic(q) {
            continue;
        }
        let net = net_of(q);
        let (v, n) = (norm(&q.value), norm(&short(&net)));
        let volts_agree = crate::parts::net_volts(&q.value).is_some() && crate::parts::net_volts(&q.value) == crate::parts::net_volts(&net);
        if !(n.contains(&v) || v.contains(&n) || volts_agree) {
            out.push(format!("{} is named {} but is on {net}", q.refdes, q.value));
        }
    }
    // Several points on a supply or ground are wanted (current, and the return); on a signal one is enough.
    let mut by_net: std::collections::BTreeMap<String, Vec<&str>> = std::collections::BTreeMap::new();
    for q in &points {
        by_net.entry(net_of(q)).or_default().push(&q.refdes);
    }
    for (net, refs) in &by_net {
        let supply = crate::parts::net_volts(net).is_some() || norm(net).contains("GND") || norm(net).starts_with("V");
        if refs.len() > 1 && !supply {
            out.push(format!("{} are all on {net}: one point is enough for a signal", refs.join(", ")));
        }
    }
    let back = points.iter().filter(|q| q.back).count();
    let front = points.len() - back;
    if back > 0 && front > 0 {
        let (few, side) = if back < front { (points.iter().filter(|q| q.back).map(|q| q.refdes.as_str()).collect::<Vec<_>>(), "back") } else { (points.iter().filter(|q| !q.back).map(|q| q.refdes.as_str()).collect::<Vec<_>>(), "front") };
        out.push(format!("test points on both sides ({front} front, {back} back): a bed of nails touches one; {} on the {side} (pcbcraft testpoints BOARD --turn {})", few.join(", "), if side == "back" { "front" } else { "back" }));
    }
    let others: Vec<&Part> = board.parts.iter().filter(|q| !crate::jig::is_point(q) && !q.pads.is_empty()).collect();
    let parts_back = others.iter().filter(|q| q.back).count();
    let tp_back = back >= front;
    let parts_on_tp_side = if tp_back { parts_back } else { others.len() - parts_back };
    if !others.is_empty() && parts_on_tp_side * 2 > others.len() {
        out.push(format!("the test points are on the {} with most of the parts ({parts_on_tp_side} of {}): the probes would stand among them", if tp_back { "back" } else { "front" }, others.len()));
    }
    out.extend(wants(board, &points));
    out
}

/// What a processor needs from the tester, by the pin's name or the net's: its debug port, reset,
/// boot pin and console.
fn role(chip: &Part, q: &Pad, net: &str) -> Option<&'static str> {
    let f = q.func.to_uppercase();
    let n = net.rsplit('/').next().unwrap_or(net).to_uppercase();
    let has = |k: &str| f.contains(k) || n.contains(k);
    // An STM32's debug port sits on PA13 and PA14 whatever the symbol calls them.
    let stm = chip.value.to_uppercase().starts_with("STM32");
    if has("SWDIO") || stm && f == "PA13" {
        Some("SWDIO")
    } else if has("SWCLK") || has("SWCK") || stm && f == "PA14" {
        Some("SWCLK")
    } else if f.contains("NRST") || f == "RESET" || f == "RST" {
        Some("reset")
    } else if has("BOOT0") {
        Some("BOOT0")
    } else if (has("UART") || has("USART")) && (n.ends_with("TX") || n.ends_with("RX") || f.ends_with("TX") || f.ends_with("RX")) {
        Some("UART")
    } else {
        None
    }
}

/// Nets a bed of nails wants a point on and has none: each processor's debug port, reset, boot
/// pin and console; every supply rail; ground twice or more, for the fixture's reference.
/// Told only on a board that has test points: one without is not meant for a fixture.
fn wants(board: &Board, points: &[&Part]) -> Vec<String> {
    let mut out = Vec::new();
    let covered: std::collections::HashSet<usize> = points.iter().map(|q| q.pads[0].net).collect();
    let name = |n: usize| board.net_name(n).to_string();
    let open = |n: usize| n == 0 || name(n).starts_with("unconnected-");
    let chip = crate::names::chip;
    // Processors: chips with a debug port.
    for p in board.parts.iter().filter(|p| chip(p)) {
        let roles: Vec<(&str, usize, &Pad)> = p.pads.iter().filter(|q| !open(q.net)).filter_map(|q| role(p, q, &name(q.net)).map(|r| (r, q.net, q))).collect();
        if !roles.iter().any(|r| r.0 == "SWDIO" || r.0 == "SWCLK") {
            continue;
        }
        let mut told = std::collections::HashSet::new();
        // A console is one TX/RX pair: wanted only when no UART has a point.
        let uart_done = roles.iter().any(|r| r.0 == "UART" && covered.contains(&r.1));
        let mut uarts = Vec::new();
        for (r, n, q) in roles {
            if covered.contains(&n) || !told.insert(n) {
                continue;
            }
            if r == "UART" {
                if !uart_done {
                    uarts.push(name(n).rsplit('/').next().unwrap_or("").trim().to_string());
                }
                continue;
            }
            out.push(format!("no test point on {} ({} pin {} {}, {r})", name(n), p.refdes, q.name, q.func));
        }
        if !uarts.is_empty() {
            out.push(format!("no test point on any UART of {} ({}): a console wants one TX/RX pair", p.refdes, uarts.join(", ")));
        }
    }
    // Supply rails and ground.
    let mut rails: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    let mut grounds = 0;
    for n in 1..board.nets.len() {
        let nm = name(n);
        if crate::names::ground(&nm) {
            grounds += points.iter().filter(|q| q.pads[0].net == n).count();
        } else if !open(n) && !nm.starts_with("Net-(") && !nm.to_uppercase().replace('_', "").contains("VCAP") && {
            // Driven by a supply output, or named a supply and feeding a supply input or a
            // capacitor to ground (a signal with a voltage in its name, SDA_5V, does neither).
            let pin = |t: &str| board.parts.iter().any(|p| chip(p) && p.pads.iter().any(|q| q.net == n && q.pin_type == t));
            let cap = board.parts.iter().any(|p| crate::names::prefix(&p.refdes) == "C" && p.pads.len() == 2 && p.pads.iter().any(|q| q.net == n) && p.pads.iter().any(|q| crate::names::ground(&name(q.net))));
            let named = crate::names::supply(&nm) || crate::parts::net_volts(&nm).is_some();
            pin("power_out") || named && (pin("power_in") || cap)
        } {
            rails.insert(n);
        }
    }
    for n in rails {
        if !covered.contains(&n) {
            out.push(format!("no test point on {} (a supply rail)", name(n)));
        }
    }
    if grounds < 2 {
        out.push(format!("{grounds} test point(s) on ground: two or three keep the fixture's reference and return sure"));
    }
    out
}


#[cfg(test)]
mod review_tests {
    use super::*;

    #[test]
    fn a_point_named_for_another_net_and_two_points_on_a_signal_are_told() {
        let pts = [("TP1", "LORA_CS", "/LORA_CS"), ("TP2", "RTC_TS", "/LORA_CS"), ("TP3", "SWD:SW_RESET", "/RESET"), ("TP4", "GND", "GND"), ("TP5", "GND", "GND")];
        let nets = ["/LORA_CS", "/RESET", "GND"];
        let mut src = String::from("(kicad_pcb (version 20240108) (generator test) (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal) (44 \"Edge.Cuts\" user)) (net 0 \"\")");
        for (i, n) in nets.iter().enumerate() {
            src += &format!(" (net {} \"{n}\")", i + 1);
        }
        src += " (gr_rect (start 0 0) (end 40 20) (layer \"Edge.Cuts\") (stroke (width 0.1)))";
        for (i, (r, v, n)) in pts.iter().enumerate() {
            let k = nets.iter().position(|x| x == n).unwrap() + 1;
            src += &format!(" (footprint \"TestPoint\" (layer \"B.Cu\") (at {} 10) (property \"Reference\" \"{r}\") (property \"Value\" \"{v}\") (pad \"1\" smd circle (at 0 0) (size 1 1) (layers \"B.Cu\" \"B.Mask\") (net {k} \"{n}\")))", 5 + 6 * i);
        }
        src += ")";
        let (b, _) = crate::kicad::parse(&src).unwrap();
        let said = review(&b).join("\n");
        assert!(said.contains("TP2 is named RTC_TS but is on /LORA_CS"), "{said}");
        assert!(!said.contains("TP1 is named"), "{said}");
        assert!(!said.contains("TP3 is named"), "a role names no net: {said}");
        assert!(said.contains("TP1, TP2 are all on /LORA_CS"), "{said}");
        assert!(!said.contains("TP4, TP5"), "ground wants several: {said}");
    }

    /// An STM32 with its debug port on PA13 and PA14 and one point, on PA13: PA14 and ground
    /// are wanted.
    #[test]
    fn a_processor_wants_its_debug_port_and_ground_probed() {
        let nets = ["/SWDIO", "/PA14", "GND"];
        let mut src = String::from("(kicad_pcb (version 20240108) (generator test) (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal) (44 \"Edge.Cuts\" user)) (net 0 \"\")");
        for (i, n) in nets.iter().enumerate() {
            src += &format!(" (net {} \"{n}\")", i + 1);
        }
        src += " (gr_rect (start 0 0) (end 40 20) (layer \"Edge.Cuts\") (stroke (width 0.1)))";
        src += " (footprint \"LQFP\" (layer \"F.Cu\") (at 10 10) (property \"Reference\" \"U1\") (property \"Value\" \"STM32F072CBT6\") (pad \"34\" smd rect (at 0 0) (size 0.3 1) (layers \"F.Cu\") (net 1 \"/SWDIO\") (pinfunction \"PA13\")) (pad \"37\" smd rect (at 1 0) (size 0.3 1) (layers \"F.Cu\") (net 2 \"/PA14\") (pinfunction \"PA14\")) (pad \"8\" smd rect (at 2 0) (size 0.3 1) (layers \"F.Cu\") (net 3 \"GND\")))";
        src += " (footprint \"TestPoint\" (layer \"B.Cu\") (at 30 10) (property \"Reference\" \"TP1\") (property \"Value\" \"SWDIO\") (pad \"1\" smd circle (at 0 0) (size 1 1) (layers \"B.Cu\" \"B.Mask\") (net 1 \"/SWDIO\")))";
        src += ")";
        let (b, _) = crate::kicad::parse(&src).unwrap();
        let said = review(&b).join("\n");
        assert!(said.contains("no test point on /PA14 (U1 pin 37 PA14, SWCLK)"), "{said}");
        assert!(!said.contains("on /SWDIO"), "{said}");
        assert!(said.contains("0 test point(s) on ground"), "{said}");
    }

}
