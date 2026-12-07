// SPDX-License-Identifier: Apache-2.0
//! A frame around a prototype board: a margin of a couple of centimetres on every side that
//! carries what helps to look at the board and measure on it, and costs nothing on a prototype.
//!
//! - Codes in its corners, on both sides (the back ones mirrored so that they read from below,
//!   with other names), for a camera or glasses to find the board's place and which side is up.
//! - Rulers in millimetres along two edges: a scale for a person, and for a camera.
//! - Holes for the guide pins of a test fixture (three, so it goes in one way only), off the
//!   board's own area.
//! - A legend: the board's name and what the frame holds.
//!
//! Everything drawn is one group, so a second run replaces the first; the group's name keeps the
//! width, so the board's own outline is known again. The work is done on the file alone: no
//! copper changes, and the zone fills stay true.

use crate::board::Board;
use crate::code2d;
use crate::geom::{Aabb, Pt};
use crate::kicad::Doc;
use crate::rng::Rng;
use crate::sexpr::Sx;

pub const GROUP: &str = "pcbcraft frame";

#[derive(Clone, Debug)]
pub struct FrameParams {
    /// Width of the frame on every side, mm.
    pub margin: f64,
    pub tags: bool,
    pub rulers: bool,
    /// Diameter of the guide pin holes, mm; None for none.
    pub pins: Option<f64>,
    pub legend: bool,
    /// The board's name, written in the codes and the legend.
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct FrameReport {
    /// The board's outline before and after.
    pub inner: Aabb,
    pub outer: Aabb,
    /// The codes and where their middles are: (text, middle, back).
    pub tags: Vec<(String, Pt, bool)>,
    pub ruler_mm: f64,
    pub holes: Vec<(String, Pt, f64)>,
}

/// Draw the frame into the board file and give the board its outer outline.
pub fn apply(board: &Board, doc: &mut Doc, p: &FrameParams) -> Result<FrameReport, String> {
    // A frame drawn before: the board's own outline lies its width inside the outline there is.
    let before: Option<f64> = doc.root.children("group").find_map(|g| g.text(1).and_then(|t| t.strip_prefix(GROUP)).and_then(|w| w.trim().parse().ok()));
    let inner = board.bbox().grow(-before.unwrap_or(0.0));
    if inner.w() <= 0.0 {
        return Err("the board has no outline to put a frame around".into());
    }
    let m = p.margin;
    if m < 8.0 {
        return Err(format!("a frame of {m} mm has no room for its codes and holes: at least 8"));
    }
    let outer = inner.grow(m);
    let mut rep = FrameReport { inner, outer, tags: Vec::new(), ruler_mm: 0.0, holes: Vec::new() };
    let fill = if doc.root.child("version").and_then(|v| v.f64(1)).unwrap_or(0.0) >= 20241000.0 { "yes" } else { "solid" };
    let root = doc.root.items_mut().ok_or("bad board file")?;

    // What an earlier frame drew goes first, and the outline there is.
    let mut old: Vec<String> = Vec::new();
    for g in root.iter().filter(|n| n.head() == "group" && n.text(1).is_some_and(|t| t.starts_with(GROUP))) {
        if let Some(members) = g.child("members") {
            old.extend((1..members.items().len()).filter_map(|i| members.text(i).map(String::from)));
        }
    }
    root.retain(|n| {
        let mine = n.head() == "group" && n.text(1).is_some_and(|t| t.starts_with(GROUP));
        let member = n.child("uuid").and_then(|u| u.text(1)).is_some_and(|u| old.iter().any(|o| o == u));
        let edge = n.head().starts_with("gr_") && n.child("layer").and_then(|l| l.text(1)) == Some("Edge.Cuts");
        !mine && !member && !edge
    });

    let mut rng = Rng::new(0x4652_414D ^ p.name.bytes().fold(0u64, |a, b| a.wrapping_mul(131).wrapping_add(b as u64)));
    let mut made: Vec<String> = Vec::new();
    let r4 = |v: f64| (v * 1e4).round() / 1e4;
    let xy = |name: &str, q: Pt| Sx::list(name, vec![Sx::num(r4(q.x)), Sx::num(r4(q.y))]);
    let layer = |back: bool| Sx::list("layer", vec![Sx::str(if back { "B.SilkS" } else { "F.SilkS" })]);
    let shape = |root: &mut Vec<Sx>, rng: &mut Rng, made: &mut Vec<String>, head: &str, mut body: Vec<Sx>, width: f64, filled: Option<bool>, back: bool| {
        let id = rng.uuid();
        body.push(Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(width)]), Sx::list("type", vec![Sx::atom("solid")])]));
        body.extend(filled.map(|f| Sx::list("fill", vec![Sx::atom(if f { fill } else { "no" })])));
        body.push(layer(back));
        body.push(Sx::list("uuid", vec![Sx::str(id.clone())]));
        root.push(Sx::list(head, body));
        made.push(id);
    };
    let text = |root: &mut Vec<Sx>, rng: &mut Rng, made: &mut Vec<String>, s: &str, at: Pt, h: f64, back: bool, left: bool| {
        let id = rng.uuid();
        let mut justify = vec![Sx::atom("justify")];
        if left {
            justify.push(Sx::atom("left"));
        }
        if back {
            justify.push(Sx::atom("mirror"));
        }
        let mut effects = vec![Sx::list("font", vec![Sx::list("size", vec![Sx::num(h), Sx::num(h)]), Sx::list("thickness", vec![Sx::num(r4(h * 0.15))])])];
        if justify.len() > 1 {
            effects.push(Sx::List(justify));
        }
        root.push(Sx::list("gr_text", vec![Sx::str(s), Sx::list("at", vec![Sx::num(r4(at.x)), Sx::num(r4(at.y))]), layer(back), Sx::list("uuid", vec![Sx::str(id.clone())]), Sx::list("effects", effects)]));
        made.push(id);
    };

    // Codes in the corners, the middle of each corner square of the frame.
    if p.tags {
        let module = (m * 0.6 / 16.0).clamp(0.4, 0.8);
        let corners = [(outer.lo.x + m / 2.0, outer.lo.y + m / 2.0), (outer.hi.x - m / 2.0, outer.lo.y + m / 2.0), (outer.hi.x - m / 2.0, outer.hi.y - m / 2.0), (outer.lo.x + m / 2.0, outer.hi.y - m / 2.0)];
        for back in [false, true] {
            for (k, &(cx, cy)) in corners.iter().enumerate() {
                let says = format!("{} {}{}", p.name, if back { 'B' } else { 'F' }, k + 1);
                let c = code2d::datamatrix(&says)?;
                let side = c.size + 2 * c.quiet;
                let flip = |x: f64| if back { -x } else { x };
                let corner = |x: usize, y: usize| Pt::new(cx + flip((x as f64 - side as f64 / 2.0) * module), cy + (y as f64 - side as f64 / 2.0) * module);
                // A patch of light ink with the dark squares left open, as `mark` draws it.
                for y in 0..side {
                    let mut x = 0;
                    while x < side {
                        let inked = |x: usize| {
                            let inside = x >= c.quiet && y >= c.quiet && x < c.quiet + c.size && y < c.quiet + c.size;
                            !(inside && c.at(x - c.quiet, y - c.quiet))
                        };
                        if inked(x) {
                            let x0 = x;
                            while x < side && inked(x) {
                                x += 1;
                            }
                            shape(root, &mut rng, &mut made, "gr_rect", vec![xy("start", corner(x0, y)), xy("end", corner(x, y + 1))], 0.0, Some(true), back);
                        } else {
                            x += 1;
                        }
                    }
                }
                rep.tags.push((says, Pt::new(cx, cy), back));
            }
        }
    }

    // Rulers: along the top inside the frame and down the left, from the board's corner, ticks
    // every millimetre, longer every 5 and 10, numbers every 10. On both sides.
    if p.rulers {
        let y0 = outer.lo.y + m * 0.72;
        let x0 = outer.lo.x + m * 0.72;
        for back in [false, true] {
            shape(root, &mut rng, &mut made, "gr_line", vec![xy("start", Pt::new(inner.lo.x, y0)), xy("end", Pt::new(inner.hi.x, y0))], 0.12, None, back);
            shape(root, &mut rng, &mut made, "gr_line", vec![xy("start", Pt::new(x0, inner.lo.y)), xy("end", Pt::new(x0, inner.hi.y))], 0.12, None, back);
            let tick = |k: usize| if k.is_multiple_of(10) { 1.6 } else if k.is_multiple_of(5) { 1.0 } else { 0.6 };
            let nx = inner.w().floor() as usize;
            for k in 0..=nx {
                let x = inner.lo.x + k as f64;
                shape(root, &mut rng, &mut made, "gr_line", vec![xy("start", Pt::new(x, y0)), xy("end", Pt::new(x, y0 - tick(k)))], 0.12, None, back);
                if k.is_multiple_of(10) && k > 0 {
                    text(root, &mut rng, &mut made, &k.to_string(), Pt::new(x, y0 - 2.6), 1.0, back, false);
                }
            }
            let ny = inner.h().floor() as usize;
            for k in 0..=ny {
                let y = inner.lo.y + k as f64;
                shape(root, &mut rng, &mut made, "gr_line", vec![xy("start", Pt::new(x0, y)), xy("end", Pt::new(x0 - tick(k), y))], 0.12, None, back);
                if k.is_multiple_of(10) && k > 0 {
                    text(root, &mut rng, &mut made, &k.to_string(), Pt::new(x0 - 3.0, y), 1.0, back, false);
                }
            }
        }
        rep.ruler_mm = inner.w().floor().max(inner.h().floor());
    }

    // Holes for a fixture's guide pins: the middle of the left and right strips and a third off the
    // middle of the top one, near its edge, so that the board goes in one way only (two holes
    // always take the pins turned half a turn too).
    if let Some(d) = p.pins {
        let places = [
            ("FH1", Pt::new(outer.lo.x + m / 2.0, inner.center().y)),
            ("FH2", Pt::new(outer.hi.x - m / 2.0, inner.center().y)),
            ("FH3", Pt::new(inner.lo.x + inner.w() * 0.3, outer.lo.y + m * 0.25)),
        ];
        for (name, at) in places {
            let id = rng.uuid();
            let fp = Sx::list(
                "footprint",
                vec![
                    Sx::str("PCBCraft:FrameHole"),
                    Sx::list("layer", vec![Sx::str("F.Cu")]),
                    Sx::list("uuid", vec![Sx::str(id.clone())]),
                    xy("at", at),
                    Sx::list("property", vec![Sx::str("Reference"), Sx::str(name), xy("at", Pt::new(0.0, -d)), Sx::list("layer", vec![Sx::str("F.SilkS")]), Sx::list("hide", vec![Sx::atom("yes")]), Sx::list("uuid", vec![Sx::str(rng.uuid())]), Sx::list("effects", vec![Sx::list("font", vec![Sx::list("size", vec![Sx::num(1.0), Sx::num(1.0)]), Sx::list("thickness", vec![Sx::num(0.15)])])])]),
                    Sx::list("property", vec![Sx::str("Value"), Sx::str("guide pin hole"), xy("at", Pt::new(0.0, d)), Sx::list("layer", vec![Sx::str("F.Fab")]), Sx::list("hide", vec![Sx::atom("yes")]), Sx::list("uuid", vec![Sx::str(rng.uuid())]), Sx::list("effects", vec![Sx::list("font", vec![Sx::list("size", vec![Sx::num(1.0), Sx::num(1.0)]), Sx::list("thickness", vec![Sx::num(0.15)])])])]),
                    Sx::list("attr", vec![Sx::atom("board_only"), Sx::atom("exclude_from_pos_files"), Sx::atom("exclude_from_bom")]),
                    Sx::list(
                        "fp_circle",
                        vec![xy("center", Pt::default()), xy("end", Pt::new(d / 2.0 + 0.5, 0.0)), Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(0.05)]), Sx::list("type", vec![Sx::atom("solid")])]), Sx::list("fill", vec![Sx::atom("no")]), Sx::list("layer", vec![Sx::str("F.CrtYd")]), Sx::list("uuid", vec![Sx::str(rng.uuid())])],
                    ),
                    Sx::list("pad", vec![Sx::str(""), Sx::atom("np_thru_hole"), Sx::atom("circle"), xy("at", Pt::default()), Sx::list("size", vec![Sx::num(d), Sx::num(d)]), Sx::list("drill", vec![Sx::num(d)]), Sx::list("layers", vec![Sx::str("*.Cu"), Sx::str("*.Mask")]), Sx::list("uuid", vec![Sx::str(rng.uuid())])]),
                ],
            );
            root.push(fp);
            made.push(id);
            rep.holes.push((name.to_string(), at, d));
        }
    }

    // The legend along the bottom strip, between the corner codes, as large as fits.
    if p.legend {
        let mut said = format!("{}  frame {} mm", p.name, m);
        if p.tags {
            said.push_str("  codes F1-F4 / B1-B4");
        }
        if p.rulers {
            said.push_str("  rulers mm");
        }
        if let Some(d) = p.pins {
            said.push_str(&format!("  pins FH1-FH3 {d} mm"));
        }
        let room = outer.w() - 2.0 * m - 2.0;
        // A letter of the stroke font is about 0.9 of its height wide with the gap after it.
        let h = (room / (said.chars().count() as f64 * 0.9)).min(1.5);
        if h >= 0.8 {
            let at = Pt::new(outer.lo.x + m + 1.0, outer.hi.y - m / 2.0);
            text(root, &mut rng, &mut made, &said, at, h, false, true);
        }
    }

    // The board's outline now goes round the frame.
    root.push(Sx::list(
        "gr_rect",
        vec![
            xy("start", outer.lo),
            xy("end", outer.hi),
            Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(0.05)]), Sx::list("type", vec![Sx::atom("solid")])]),
            Sx::list("fill", vec![Sx::atom("no")]),
            Sx::list("layer", vec![Sx::str("Edge.Cuts")]),
            Sx::list("uuid", vec![Sx::str(rng.uuid())]),
        ],
    ));
    let mut members = vec![Sx::atom("members")];
    members.extend(made.into_iter().map(Sx::str));
    root.push(Sx::List(vec![Sx::atom("group"), Sx::str(format!("{GROUP} {m}")), Sx::list("uuid", vec![Sx::str(rng.uuid())]), Sx::List(members)]));
    // Old lines went out of the top of the tree and new ones came in: the parts are found again.
    doc.reindex();
    Ok(rep)
}
