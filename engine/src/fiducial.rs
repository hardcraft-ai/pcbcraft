// SPDX-License-Identifier: Apache-2.0
//! Fiducials: the round copper marks an assembly machine's camera finds the board by. Three on
//! each side that has parts to place, in three corners of four, so that the board turned round or
//! over does not look the same to the camera. Each is a bare copper dot (1 mm) in a larger opening
//! of the solder mask (2 mm), with nothing else, copper, hole or print, near it (3 mm across).
//!
//! On a panel the marks go on its rails, the strips between the outline and the outermost V-cuts
//! that hold no board's copper: the machine places the whole panel at once and the boards in it
//! need none of their own.

use crate::board::*;
use crate::geom::*;
use crate::kicad::Doc;
use crate::rng::Rng;
use crate::sexpr::Sx;
use crate::silk::line_box;

/// How the footprint of a mark made here is named: this, then its sizes. With no library before
/// it, so that KiCad's check does not look for one.
pub const FOOTPRINT: &str = "Fiducial_";
/// How the keep-out around a mark made here is named: this, then its reference. A mark made here
/// is known by it.
pub const KEEPOUT: &str = "pcbcraft fiducial ";

#[derive(Clone, Debug)]
pub struct Params {
    /// Marks wanted on each side.
    pub count: usize,
    /// The sides to mark; None: those with parts to place.
    pub front: Option<bool>,
    pub back: Option<bool>,
    /// Copper dot, mask opening and the round area kept bare around it, diameters, mm.
    pub dia: f64,
    pub mask: f64,
    pub clear: f64,
    /// From the edge of the board and from a V-cut, mm: on a rail narrower than twice this, the
    /// middle of the rail.
    pub edge: f64,
    /// Places given by hand, used instead of looking for them.
    pub at: Vec<Pt>,
    /// Areas to put the marks in, given by hand: the rails of a panel. Empty: found by the V-cuts.
    pub rails: Vec<Aabb>,
}

impl Default for Params {
    fn default() -> Params {
        Params { count: 3, front: None, back: None, dia: 1.0, mask: 2.0, clear: 3.0, edge: 3.0, at: Vec::new(), rails: Vec::new() }
    }
}

/// A mark the board has.
#[derive(Clone, Debug)]
pub struct Fid {
    pub part: usize,
    pub refdes: String,
    pub at: Pt,
    pub back: bool,
    pub dia: f64,
    /// Opening of the solder mask, as far as the file says (the pad's or footprint's margin).
    pub mask: f64,
    /// Made by this command.
    pub ours: bool,
}

#[derive(Debug, Default)]
pub struct Report {
    /// (reference, place, on the back)
    pub added: Vec<(String, Pt, bool)>,
    /// Sides that got fewer than asked: side, how many short.
    pub short: Vec<(bool, usize)>,
    /// The marks went on the rails of a panel.
    pub on_rails: bool,
    /// Marks of each side there were already: front, back.
    pub had: [usize; 2],
    /// Nets whose zone fill reaches a new mark: fill again.
    pub refill: Vec<usize>,
}

/// What is wrong with the marks of one side, for the check.
#[derive(Debug, Default)]
pub struct Status {
    pub back: bool,
    /// Parts to place on this side: a side without any needs no marks.
    pub needed: bool,
    pub fids: Vec<Fid>,
    pub faults: Vec<String>,
}

pub fn side_name(back: bool) -> &'static str {
    if back { "back" } else { "front" }
}

/// Is the part a mark: one bare round copper pad, named so or by its footprint.
pub(crate) fn is_fid(q: &Part) -> bool {
    (q.refdes.starts_with("FID") || q.footprint.to_lowercase().contains("fiducial")) && q.pads.len() == 1 && q.pads[0].kind == PadKind::Smd && q.pads[0].net == NO_NET
}

/// Does the part go on the board by the machine: copper of a net on its side, not a mark, test
/// point or logo.
fn placed(q: &Part) -> bool {
    !is_fid(q) && !q.refdes.starts_with("TP") && !q.attrs.iter().any(|a| a == "board_only") && q.pads.iter().any(|d| d.net != NO_NET && d.kind == PadKind::Smd)
}

/// The references of the marks made here, by their keep-outs.
fn ours(doc: &Doc) -> Vec<String> {
    doc.root.children("zone").filter_map(|z| z.child("name")?.text(1)?.strip_prefix(KEEPOUT).map(String::from)).collect()
}

fn reference(fp: &Sx) -> Option<&str> {
    fp.children("property").find(|p| p.text(1) == Some("Reference")).and_then(|p| p.text(2))
}

/// The marks the board has, with their mask openings as the file gives them.
pub fn fids(b: &Board, doc: &Doc) -> Vec<Fid> {
    let made = ours(doc);
    // Mask margins by reference, from the file: the model does not keep them.
    let margin_of = |refdes: &str| -> f64 {
        for fp in doc.root.children("footprint") {
            if reference(fp) != Some(refdes) {
                continue;
            }
            let pad = fp.child("pad");
            let m = pad.and_then(|p| p.child("solder_mask_margin")).and_then(|m| m.f64(1)).or_else(|| fp.child("solder_mask_margin").and_then(|m| m.f64(1)));
            return m.unwrap_or(0.0);
        }
        0.0
    };
    let board_margin = doc.root.child("setup").and_then(|s| s.child("pad_to_mask_clearance")).and_then(|m| m.f64(1)).unwrap_or(0.0);
    b.parts
        .iter()
        .enumerate()
        .filter(|(_, q)| is_fid(q))
        .map(|(i, q)| {
            let d = &q.pads[0];
            let dia = 2.0 * d.hx.min(d.hy);
            let m = margin_of(&q.refdes);
            Fid { part: i, refdes: q.refdes.clone(), at: q.to_abs(d.pos), back: q.back, dia, mask: dia + 2.0 * if m != 0.0 { m } else { board_margin }, ours: made.contains(&q.refdes) }
        })
        .collect()
}

/// The areas marks may go in, each with how far from its edges a mark must stand: the rails of a
/// panel when it has any, else the whole board. True when they are rails.
pub fn areas(b: &Board, p: &Params) -> (Vec<(Aabb, f64)>, bool) {
    let margin = |a: &Aabb| p.edge.min(a.w().min(a.h()) / 2.0);
    if !p.rails.is_empty() {
        return (p.rails.iter().map(|a| (*a, margin(a))).collect(), true);
    }
    let bb = b.bbox();
    let pads = b.abs_pads();
    // Strips between the V-cuts, along and across; a strip without a pad of a net is a rail.
    let mut rails = Vec::new();
    for across in [false, true] {
        let mut cuts: Vec<f64> = b
            .vcuts
            .iter()
            .filter(|(a, c)| if across { (a.x - c.x).abs() < 1e-6 } else { (a.y - c.y).abs() < 1e-6 })
            .map(|(a, _)| if across { a.x } else { a.y })
            .collect();
        if cuts.is_empty() {
            continue;
        }
        let (lo, hi) = if across { (bb.lo.x, bb.hi.x) } else { (bb.lo.y, bb.hi.y) };
        cuts.push(lo);
        cuts.push(hi);
        cuts.sort_by(|a, c| a.total_cmp(c));
        cuts.dedup_by(|a, c| (*a - *c).abs() < 1e-6);
        for w in cuts.windows(2) {
            let strip = if across { Aabb { lo: Pt::new(w[0], bb.lo.y), hi: Pt::new(w[1], bb.hi.y) } } else { Aabb { lo: Pt::new(bb.lo.x, w[0]), hi: Pt::new(bb.hi.x, w[1]) } };
            if w[1] - w[0] > 1e-3 && !pads.iter().any(|d| d.net != NO_NET && strip.contains(d.shape.c)) {
                rails.push(strip);
            }
        }
    }
    if rails.is_empty() {
        (vec![(bb, margin(&bb))], false)
    } else {
        (rails.iter().map(|a| (*a, margin(a))).collect(), true)
    }
}

/// What stands in the round area of diameter `clear` around a place on one side, other than the
/// part `skip`: named, for the check and the report. None: the area is bare.
pub fn in_the_way(b: &Board, at: Pt, clear: f64, back: bool, skip: Option<usize>) -> Option<String> {
    let r = clear / 2.0;
    let circle = RBox::circle(at, r);
    let layer = if back { b.layers.len().saturating_sub(1) } else { 0 };
    let board_area = b.bbox().area();
    for (i, q) in b.parts.iter().enumerate() {
        if Some(i) == skip {
            continue;
        }
        for d in &q.pads {
            let shape = RBox { c: q.to_abs(d.pos), hx: d.hx, hy: d.hy, r: d.r, rot: q.rot + d.rot };
            let here = d.kind != PadKind::Smd || d.layers & (1 << layer) != 0;
            if here && shape.sdf(at) < r {
                return Some(format!("pad {}.{}", q.refdes, d.name));
            }
        }
        if q.back != back && !q.is_through() {
            continue;
        }
        let body = q.abs_body();
        if body.area() < 0.4 * board_area && body.overlap(&circle.aabb()) > 0.0 && !is_fid(q) {
            return Some(format!("part {}", q.refdes));
        }
        for s in q.silk.iter().filter(|s| s.back == back) {
            if line_box(q.to_abs(s.a), q.to_abs(s.b), s.width).sdf(at) < r {
                return Some(format!("print of {}", q.refdes));
            }
        }
        for t in q.texts.iter().filter(|t| t.back == back && !t.hidden) {
            if t.bounds(q.pos, q.rot).sdf(at) < r {
                return Some(format!("text of {}", q.refdes));
            }
        }
    }
    for t in b.tracks.iter().filter(|t| t.layer == layer) {
        if circle.dist_seg(t.a, t.b) < t.width / 2.0 {
            return Some(format!("track of {}", b.net_name(t.net)));
        }
    }
    for v in &b.vias {
        if v.pos.dist(at) < r + v.dia / 2.0 {
            return Some(format!("via of {}", b.net_name(v.net)));
        }
    }
    for s in b.silk.iter().filter(|s| s.back == back) {
        if line_box(s.a, s.b, s.width).sdf(at) < r {
            return Some("print on the board".into());
        }
    }
    for t in b.texts.iter().filter(|t| t.back == back && !t.hidden) {
        if t.bounds(Pt::default(), 0.0).sdf(at) < r {
            return Some(format!("text '{}'", t.text));
        }
    }
    let ca = circle.aabb();
    for a in b.ink.iter().filter(|a| a.back == back) {
        let mut bb = Aabb::empty();
        a.pts.iter().for_each(|p| bb.add(*p));
        if bb.overlap(&ca) > 0.0 {
            return Some("print on the board".into());
        }
    }
    for m in b.marks.iter().filter(|m| m.back == back) {
        if m.area.overlap(&ca) > 0.0 {
            return Some(format!("the board's {}", m.kind));
        }
    }
    // A mark is a footprint of copper: an area where no part may stand on its side, or no
    // copper is poured, is no place for it.
    // A mark's own keep-out, the ring of bare board round it, is not in the way of a mark.
    let marks: Vec<Pt> = b.parts.iter().filter(|q| is_fid(q)).map(|q| q.pos).collect();
    let own = |k: &crate::board::Keepout| marks.iter().any(|m| k.poly.iter().all(|p| p.dist(*m) < clear.max(r * 2.0) + 0.1));
    for k in b.abs_keepouts().iter().filter(|k| (k.no_parts || k.no_pour) && k.layers & (1 << layer) != 0 && k.poly.len() > 2 && !own(k)) {
        // The courtyard counts as its box, as the check sees it: the circle round that box.
        let reach = r * std::f64::consts::SQRT_2 + 0.05;
        if crate::geom::point_in_poly(at, &k.poly) || (0..k.poly.len()).any(|i| crate::geom::dist_pt_seg(at, k.poly[i], k.poly[(i + 1) % k.poly.len()]) < reach) {
            return Some("a keep-out area".into());
        }
    }
    None
}

/// The box round all the areas.
fn span(areas: &[(Aabb, f64)]) -> Aabb {
    let mut bb = Aabb::empty();
    for (a, _) in areas {
        bb.add(a.lo);
        bb.add(a.hi);
    }
    bb
}

/// Does the set of places look the same turned half round, or mirrored either way, about the
/// middle of `bb`? Then the camera cannot tell how the board lies.
pub fn symmetric(pts: &[Pt], bb: &Aabb) -> bool {
    let c = (bb.lo + bb.hi) * 0.5;
    let maps: [fn(Pt, Pt) -> Pt; 3] = [|p, c| Pt::new(2.0 * c.x - p.x, 2.0 * c.y - p.y), |p, c| Pt::new(2.0 * c.x - p.x, p.y), |p, c| Pt::new(p.x, 2.0 * c.y - p.y)];
    pts.len() >= 2 && maps.iter().any(|f| pts.iter().all(|p| pts.iter().any(|q| q.dist(f(*p, c)) < 1.0)))
}

/// The marks of each side, front and back, and what is wrong with them.
pub fn status(b: &Board, doc: &Doc, clear: f64) -> [Status; 2] {
    let all = fids(b, doc);
    let (areas, _) = areas(b, &Params::default());
    let bb = span(&areas);
    [false, true].map(|back| {
        let fids: Vec<Fid> = all.iter().filter(|f| f.back == back).cloned().collect();
        let needed = b.parts.iter().any(|q| q.back == back && placed(q));
        let mut faults = Vec::new();
        if (needed || !fids.is_empty()) && fids.len() < 3 {
            faults.push(format!("{} mark(s), the machine wants 3", fids.len()));
        }
        let pts: Vec<Pt> = fids.iter().map(|f| f.at).collect();
        if fids.len() >= 3 && symmetric(&pts, &bb) {
            faults.push("they lie alike turned round or over: put one off its corner".into());
        }
        for f in &fids {
            if f.mask < 2.0 * f.dia - 0.01 {
                faults.push(format!("{}: mask open {:.2} mm round copper of {:.2}, twice the copper wanted", f.refdes, f.mask, f.dia));
            }
            if let Some(what) = in_the_way(b, f.at, clear, back, Some(f.part)) {
                faults.push(format!("{}: {what} within {:.1} mm across", f.refdes, clear));
            }
        }
        Status { back, needed, fids, faults }
    })
}

/// Take away the marks made here, with their keep-outs, from the board and its file. Returns
/// their references.
pub fn remove(b: &mut Board, doc: &mut Doc) -> Vec<String> {
    let made = ours(doc);
    let gone: Vec<usize> = b.parts.iter().enumerate().filter(|(_, q)| made.contains(&q.refdes)).map(|(i, _)| i).collect();
    let names = gone.iter().map(|&i| b.parts[i].refdes.clone()).collect();
    doc.remove_parts(b, &gone);
    doc.retain(|n| !(n.head() == "zone" && n.child("name").and_then(|x| x.text(1)).is_some_and(|f| f.starts_with(KEEPOUT))));
    names
}

/// Add marks to the board file until each side asked for has `count`. Like test points they are
/// in the file tree and not in the model: read the board again afterwards.
pub fn add(b: &Board, doc: &mut Doc, p: &Params) -> Report {
    let mut rep = Report::default();
    let have = fids(b, doc);
    let (areas, rails) = areas(b, p);
    rep.on_rails = rails;
    let bb = span(&areas);
    let mut number = b.parts.iter().filter_map(|q| q.refdes.strip_prefix("FID").and_then(|n| n.parse::<usize>().ok())).max().unwrap_or(0);
    let mut rng = Rng::new(0x4649_4431 ^ b.parts.len() as u64);
    // Three corners of four, so that no turn or mirror maps them onto themselves; a fourth mark
    // stands off the last corner for the same reason.
    let corners = [bb.lo, Pt::new(bb.hi.x, bb.lo.y), Pt::new(bb.lo.x, bb.hi.y), Pt::new(bb.hi.x - 0.2 * bb.w(), bb.hi.y)];
    // Places on a quarter millimetre in every area, kept off its edges and cuts.
    let step = 0.25;
    let mut spots: Vec<(Pt, f64)> = Vec::new();
    for (a, m) in &areas {
        if *m < p.clear / 2.0 - 1e-9 {
            continue;
        }
        let along = |lo: f64, hi: f64| -> Vec<f64> {
            if hi - lo < 2.0 * m + step {
                return vec![(lo + hi) / 2.0];
            }
            let n = ((hi - lo - 2.0 * m) / step).floor() as usize;
            (0..=n).map(|i| lo + m + i as f64 * step).collect()
        };
        for x in along(a.lo.x, a.hi.x) {
            for y in along(a.lo.y, a.hi.y) {
                spots.push((Pt::new(x, y), *m));
            }
        }
    }
    let away = |q: Pt, m: f64| crate::marks::on_board(b, q) && b.edges.iter().chain(b.vcuts.iter()).all(|e| dist_pt_seg(q, e.0, e.1) >= m - 1e-6);
    for back in [false, true] {
        let asked = if back { p.back } else { p.front };
        let wanted = asked.unwrap_or_else(|| b.parts.iter().any(|q| q.back == back && placed(q)));
        if !wanted {
            continue;
        }
        let mut here: Vec<Pt> = have.iter().filter(|f| f.back == back).map(|f| f.at).collect();
        rep.had[back as usize] = here.len();
        let mut made: Vec<Pt> = Vec::new();
        let free = |q: Pt, made: &[Pt], here: &[Pt]| here.iter().chain(made).all(|o| o.dist(q) >= p.clear) && in_the_way(b, q, p.clear, back, None).is_none();
        let mut places: Vec<Pt> = Vec::new();
        if !p.at.is_empty() {
            places = p.at.clone();
        } else {
            for corner in corners {
                if here.len() + places.len() >= p.count {
                    break;
                }
                // A corner with a mark near it is done.
                if here.iter().any(|h| h.dist(corner) < 0.25 * bb.w().min(bb.h())) {
                    continue;
                }
                let mut order: Vec<&(Pt, f64)> = spots.iter().collect();
                order.sort_by(|x, y| x.0.dist(corner).total_cmp(&y.0.dist(corner)));
                if let Some((q, _)) = order.into_iter().find(|(q, m)| away(*q, *m) && free(*q, &places, &here)) {
                    places.push(*q);
                }
            }
        }
        for at in places {
            number += 1;
            let refdes = format!("FID{number}");
            let items = doc.root.items_mut().expect("board file is a list");
            items.push(footprint(&mut rng, &refdes, at, back, p));
            let layer = if back { "B.Cu" } else { "F.Cu" };
            items.push(crate::testpoints::bare_ring_on(&mut rng, &format!("{KEEPOUT}{refdes}"), at, p.clear / 2.0, &[layer]));
            let l = if back { b.layers.len().saturating_sub(1) } else { 0 };
            for z in &b.zones {
                let near = |poly: &Vec<Pt>| point_in_poly(at, poly) || (0..poly.len()).any(|i| dist_pt_seg(at, poly[i], poly[(i + 1) % poly.len()]) < p.clear / 2.0);
                if z.fills.iter().any(|(fl, poly)| *fl == l && near(poly)) && !rep.refill.contains(&z.net) {
                    rep.refill.push(z.net);
                }
            }
            made.push(at);
            rep.added.push((refdes, at, back));
        }
        here.extend(made);
        if here.len() < p.count && p.at.is_empty() {
            rep.short.push((back, p.count - here.len()));
        }
    }
    rep
}

fn footprint(rng: &mut Rng, refdes: &str, at: Pt, back: bool, p: &Params) -> Sx {
    let side = if back { "B" } else { "F" };
    let text = |name: &str, value: &str, y: f64| {
        let mut fx = vec![Sx::list("font", vec![Sx::list("size", vec![Sx::num(0.8), Sx::num(0.8)]), Sx::list("thickness", vec![Sx::num(0.12)])])];
        if back {
            fx.push(Sx::list("justify", vec![Sx::atom("mirror")]));
        }
        Sx::list(
            "property",
            vec![Sx::str(name), Sx::str(value), Sx::list("at", vec![Sx::num(0.0), Sx::num(y), Sx::num(0.0)]), Sx::list("layer", vec![Sx::str(format!("{side}.Fab"))]), Sx::list("effects", fx)],
        )
    };
    let circle = |r: f64, layer: String| {
        Sx::list(
            "fp_circle",
            vec![
                Sx::list("center", vec![Sx::num(0.0), Sx::num(0.0)]),
                Sx::list("end", vec![Sx::num(r), Sx::num(0.0)]),
                Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(0.05)]), Sx::list("type", vec![Sx::atom("solid")])]),
                Sx::list("fill", vec![Sx::atom("no")]),
                Sx::list("layer", vec![Sx::str(layer)]),
            ],
        )
    };
    let r = p.clear / 2.0;
    Sx::list(
        "footprint",
        vec![
            Sx::str(format!("{FOOTPRINT}{}mm_Mask{}mm", p.dia, p.mask)),
            Sx::list("locked", vec![Sx::atom("yes")]),
            Sx::list("layer", vec![Sx::str(format!("{side}.Cu"))]),
            Sx::list("uuid", vec![Sx::str(rng.uuid())]),
            Sx::list("at", vec![Sx::num(at.x), Sx::num(at.y)]),
            text("Reference", refdes, -(r + 0.6)),
            text("Value", "Fiducial", r + 0.6),
            // Not in the schematic, nothing to buy and nothing to place.
            Sx::list("attr", vec![Sx::atom("smd"), Sx::atom("board_only"), Sx::atom("exclude_from_pos_files"), Sx::atom("exclude_from_bom")]),
            // The courtyard is the bare area: no part may stand in it.
            circle(r, format!("{side}.CrtYd")),
            circle(p.dia / 2.0, format!("{side}.Fab")),
            Sx::list(
                "pad",
                vec![
                    Sx::str(""),
                    Sx::atom("smd"),
                    Sx::atom("circle"),
                    Sx::list("at", vec![Sx::num(0.0), Sx::num(0.0)]),
                    Sx::list("size", vec![Sx::num(p.dia), Sx::num(p.dia)]),
                    Sx::list("layers", vec![Sx::str(format!("{side}.Cu")), Sx::str(format!("{side}.Mask"))]),
                    Sx::list("solder_mask_margin", vec![Sx::num((p.mask - p.dia) / 2.0)]),
                    // Copper of any net keeps out of the bare area, a pour too.
                    Sx::list("clearance", vec![Sx::num(r - p.dia / 2.0)]),
                ],
            ),
        ],
    )
}
