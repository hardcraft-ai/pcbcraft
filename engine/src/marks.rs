// SPDX-License-Identifier: Apache-2.0
//! What a board says about itself, in print: its name and revision in letters, the same as a
//! code a camera reads, a frame kept free for a sticker, and a logo.
//!
//! A board on a bench has lost its file name. Whoever picks it up, a person or a machine with
//! a camera, must be able to tell which board it is and of which revision, and that must hold
//! for every board made, so this is drawn on every board unless told otherwise.
//!
//! Each mark is a group of its own in the board file, named `pcbcraft mark …`. It can be moved
//! in KiCad like any group; drawing the marks again leaves each where it stands and changes
//! only what it says. A mark that is not there yet is given a clear spot: free of pads, parts
//! and other ink, near the edge of the board. When no such spot is left with the parts' names
//! where they are, the marks go first and the names are placed around them.
//!
//! Corner tags are for a camera too, the frame's corner codes without the frame: a small Data
//! Matrix saying F1 … F4 (B1 … B4 on the back, mirrored) in the clear spot nearest each corner of
//! the board, so that a camera or glasses find where the board lies, how it is turned and which
//! side is up. A corner without room is told, and the board goes without that tag. A tag says
//! its corner (1: top left as the front is seen, then round as a clock goes), so three of them, or
//! tags moved by hand, still tell a reader which corner it sees.
//!
//! Marks keep clear of pads and holes, open vias, the parts and their print, the outline with the
//! notches footprints cut into it, filled print such as a logo, and the bare ring round the
//! marks of the assembly machine (`fiducial`), which in turn keeps clear of these.

use crate::board::{Board, Mark, PadKind};
use crate::code2d::{self, Kind};
use crate::geom::{rot, Aabb, Pt, RBox};
use crate::kicad::Doc;
use crate::rng::Rng;
use crate::sexpr::Sx;
use crate::silk::{corners, grown, line_box, stroke, text_box, Field};

/// How the group of a mark is named in the board file: this, the kind, and what was asked for.
pub const GROUP: &str = "pcbcraft mark ";

/// Ink and stickers keep this far from pads and from each other, mm.
const GAP: f64 = 0.3;
/// And this far from the edge of the board.
const EDGE: f64 = 0.6;

/// A drawing to print on the board, in mm, its top left corner at 0,0.
#[derive(Clone, Debug, Default)]
pub struct Logo {
    pub w: f64,
    pub h: f64,
    /// Strokes: from, to, width.
    pub lines: Vec<(Pt, Pt, f64)>,
    /// Filled shapes.
    pub areas: Vec<Vec<Pt>>,
    /// What whoever asked for it should know: things left out, things changed.
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct MarkParams {
    pub name: String,
    pub rev: String,
    /// The kind of code. None: the kind the board has; a QR code on a board that has none.
    pub code: Option<Kind>,
    pub no_code: bool,
    /// Side of one square of the code, mm. None: as the board has it, else 0.5.
    pub module: Option<f64>,
    /// The ink is the dark colour (a white board printed in black). None: as the board has it,
    /// else the ink is the light colour and the squares of the code are gaps in it.
    pub dark_ink: Option<bool>,
    /// Size of the sticker a frame is kept free for, mm. None: as the board has it.
    pub label: Option<(f64, f64)>,
    pub no_label: bool,
    pub logo: Option<Logo>,
    pub no_logo: bool,
    /// Height of the letters of the name, mm. None: as the board has it, else 1.5.
    pub height: Option<f64>,
    /// Wished side for marks that are given a new spot: Some(true) the back. None: the front
    /// where there is room, else the back.
    pub back: Option<bool>,
    /// Give every mark a new spot, also those that have one.
    pub again: bool,
    /// Sides that get corner tags: front, back. None: both.
    pub tags: Option<[bool; 2]>,
    /// Side of one square of a corner tag, mm. None: as the board has it, else 0.3.
    pub tag_module: Option<f64>,
    /// The corners that get a tag: top left, then round the board as a clock goes. None: all.
    pub tag_corners: Option<[bool; 4]>,
}

/// The corners named in words: `tl,tr,br,bl` (or `1,2,3,4`, as the tags are numbered).
pub fn parse_corners(s: &str) -> Result<[bool; 4], String> {
    let mut on = [false; 4];
    for w in s.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        let k = match w.to_lowercase().as_str() {
            "tl" | "1" => 0,
            "tr" | "2" => 1,
            "br" | "3" => 2,
            "bl" | "4" => 3,
            _ => return Err(format!("--corners {w}: a corner is tl, tr, br or bl (top or bottom, left or right, as the front is seen)")),
        };
        on[k] = true;
    }
    if on.iter().all(|c| !c) {
        return Err("--corners: name the corners, as in tl,tr,bl (--tags none for no tags at all)".into());
    }
    Ok(on)
}

/// The corner tags: kind of the mark, what it says, on the back, the corner (0: top left, then
/// round the board as a clock goes).
pub const TAGS: [(&str, &str, bool, usize); 8] = [
    ("tagF1", "F1", false, 0),
    ("tagF2", "F2", false, 1),
    ("tagF3", "F3", false, 2),
    ("tagF4", "F4", false, 3),
    ("tagB1", "B1", true, 0),
    ("tagB2", "B2", true, 1),
    ("tagB3", "B3", true, 2),
    ("tagB4", "B4", true, 3),
];

fn is_tag(kind: &str) -> bool {
    TAGS.iter().any(|t| t.0 == kind)
}

#[derive(Clone, Debug, Default)]
pub struct MarkReport {
    /// What is printed in letters, and what the code says.
    pub text: String,
    pub code_text: String,
    /// The marks drawn: kind, what it is in words, where its middle is, on the back, and
    /// whether it stayed where it was.
    pub drawn: Vec<(String, String, Pt, bool, bool)>,
    /// Marks that found no clear spot, in words.
    pub no_room: Vec<String>,
    /// The parts' names stood in the way and have to be placed again around the marks.
    pub names_in_the_way: bool,
    /// Corner tags that found no clear spot near their corner: the board goes without them.
    pub tags_short: Vec<String>,
}

/// What the code on a board says: name and revision in capitals with a slash between them,
/// which is the shortest thing a code can hold.
pub fn code_text(name: &str, rev: &str) -> String {
    format!("{name}/{rev}").to_uppercase().split_whitespace().collect::<Vec<_>>().join("-")
}

fn size_of(s: &str) -> Option<(f64, f64)> {
    let (w, h) = s.split_once(['x', 'X'])?;
    let (w, h): (f64, f64) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    (w > 0.0 && h > 0.0).then_some((w, h))
}

/// A sticker size as it is written: 37x8.5.
pub fn parse_size(s: &str) -> Result<(f64, f64), String> {
    size_of(s).ok_or_else(|| format!("'{s}' is not a size: write it as 37x8.5 (mm)"))
}

/// The marks of a board as they stand, for the check and for whoever asks.
#[derive(Clone, Debug, Default)]
pub struct Status {
    /// The name and revision printed in letters.
    pub printed: Option<String>,
    /// Kind of code and what it says.
    pub code: Option<(String, String)>,
    /// The sticker's size, and the parts that stand on its frame.
    pub label: Option<(String, Vec<String>)>,
    pub logo: bool,
    /// The corner tags the board has: F1 … B4.
    pub tags: Vec<String>,
}

pub fn status(board: &Board) -> Status {
    let find = |kind: &str| board.marks.iter().find(|m| m.kind == kind);
    let label = find("label").map(|m| {
        let frame = RBox { c: m.area.center(), hx: m.area.w() / 2.0, hy: m.area.h() / 2.0, r: 0.0, rot: 0.0 };
        let on: Vec<String> = board
            .parts
            .iter()
            .filter(|p| p.back == m.back && !p.pads.is_empty())
            .filter(|p| crate::silk::overlap(&frame, &RBox { c: p.to_abs(p.body.center()), hx: (p.body.w() / 2.0 - 0.2).max(0.05), hy: (p.body.h() / 2.0 - 0.2).max(0.05), r: 0.0, rot: p.rot }))
            .map(|p| p.refdes.clone())
            .collect();
        (m.spec.first().cloned().unwrap_or_default(), on)
    });
    Status {
        printed: find("name").and_then(|m| m.texts.first()).map(|t| t.text.clone()),
        code: find("code").map(|m| (m.spec.first().cloned().unwrap_or_default(), m.spec.get(2).cloned().unwrap_or_default())),
        label,
        logo: find("logo").is_some(),
        tags: TAGS.iter().filter(|t| find(t.0).is_some()).map(|t| t.1.to_string()).collect(),
    }
}

/// Is a point on the board? Counted against the outline, so that cut-outs are off it.
pub(crate) fn on_board(board: &Board, p: Pt) -> bool {
    let mut inside = false;
    for &(a, b) in &board.edges {
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    inside || board.edges.is_empty()
}

/// What a mark must keep clear of, front and back. `names`: the parts' names too.
fn ground(board: &Board, names: bool, staying: &[RBoxOn]) -> [Field; 2] {
    let n = board.layers.len();
    let bb = board.bbox();
    let mut fields = [Field::default(), Field::default()];
    for side in 0..2 {
        let back = side == 1;
        let layer = if back { n.saturating_sub(1) } else { 0 };
        for pad in board.abs_pads() {
            if pad.kind != PadKind::Smd || pad.layers & (1 << layer) != 0 {
                fields[side].add(grown(&pad.shape, GAP));
            }
        }
        if board.open_vias[side] {
            for v in &board.vias {
                fields[side].add(RBox::circle(v.pos, v.dia / 2.0 + GAP));
            }
        }
        for part in board.parts.iter().filter(|p| p.back == back) {
            let b = part.body;
            if b.area() <= 0.5 * bb.area() {
                fields[side].add(RBox { c: part.to_abs(b.center()), hx: b.w() / 2.0, hy: b.h() / 2.0, r: 0.0, rot: part.rot });
            }
        }
        for part in &board.parts {
            for l in part.silk.iter().filter(|l| l.back == back) {
                let (a, c) = (part.to_abs(l.a), part.to_abs(l.b));
                fields[side].add(if a.dist(c) < 1e-6 { RBox::circle(a, l.width / 2.0) } else { line_box(a, c, l.width) });
            }
            for t in part.texts.iter().filter(|t| t.back == back && !t.hidden && (names || !(t.reference && crate::silk::named(part)))) {
                fields[side].add(t.bounds(part.pos, part.rot));
            }
        }
        for l in board.silk.iter().filter(|l| l.back == back && (names || !l.placed) && l.a.dist(l.b) > 1e-6) {
            fields[side].add(line_box(l.a, l.b, l.width));
        }
        for t in board.texts.iter().filter(|t| t.back == back && !t.hidden && (names || !t.placed)) {
            fields[side].add(t.bounds(Pt::default(), 0.0));
        }
        // Filled shapes of ink: a logo drawn on the board.
        for a in board.ink.iter().filter(|a| a.back == back && !a.pts.is_empty()) {
            let mut bb = Aabb::empty();
            a.pts.iter().for_each(|p| bb.add(*p));
            fields[side].add(RBox { c: bb.center(), hx: bb.w() / 2.0, hy: bb.h() / 2.0, r: 0.0, rot: 0.0 });
        }
        // The marks of the assembly machine: its camera wants bare board round the copper, as
        // far out again as the mark is wide, or as far as the mark's own keep-out goes.
        let keepouts = board.abs_keepouts();
        for part in board.parts.iter().filter(|p| p.back == back && crate::fiducial::is_fid(p)) {
            let (at, dia) = (part.to_abs(part.pads[0].pos), 2.0 * part.pads[0].hx.min(part.pads[0].hy));
            let own = keepouts.iter().filter(|k| k.poly.len() > 2 && k.poly.iter().all(|q| q.dist(at) < 3.0 * dia + 0.1)).flat_map(|k| k.poly.iter().map(|q| q.dist(at))).fold(0.0, f64::max);
            fields[side].add(RBox::circle(at, dia.max(own) + GAP));
        }
        for s in staying.iter().filter(|s| s.back == back) {
            fields[side].add(grown(&s.b, GAP));
        }
    }
    fields
}

#[derive(Clone, Copy, Debug)]
struct RBoxOn {
    b: RBox,
    back: bool,
}

/// The best clear spot for a box of this half size on one side: `cost` says how good a spot is,
/// the smaller the better.
fn spot(board: &Board, field: &Field, hx: f64, hy: f64, turns: &[f64], cost: &dyn Fn(Pt, f64, f64, f64) -> f64) -> Option<(Pt, f64)> {
    let bb = board.bbox();
    let mut best: Option<(f64, Pt, f64)> = None;
    for &turn in turns {
        let (ex, ey) = if turn == 0.0 { (hx, hy) } else { (hy, hx) };
        let mut y = bb.lo.y + ey + EDGE;
        while y <= bb.hi.y - ey - EDGE + 1e-9 {
            let mut x = bb.lo.x + ex + EDGE;
            while x <= bb.hi.x - ex - EDGE + 1e-9 {
                let at = Pt::new(x, y);
                let c = cost(at, ex, ey, turn);
                if best.as_ref().is_none_or(|b| c < b.0 - 1e-9) {
                    let b = RBox { c: at, hx, hy, r: 0.0, rot: turn };
                    let whole = corners(&b).iter().chain([&at]).all(|p| on_board(board, *p)) && board.edges.iter().all(|e| b.dist_seg(e.0, e.1) > EDGE - 1e-9);
                    if whole && !field.hits(&grown(&b, GAP), &[]) {
                        best = Some((c, at, turn));
                    }
                }
                x += 0.5;
            }
            y += 0.5;
        }
    }
    best.map(|(_, at, turn)| (at, turn))
}

/// One mark to draw: what, how large, and where once that is known.
struct Want {
    kind: &'static str,
    what: String,
    hx: f64,
    hy: f64,
    turns: &'static [f64],
    /// The side it must go on, and the corner of the board it goes nearest (a corner tag).
    side: Option<bool>,
    corner: Option<Pt>,
    /// Where it stands already: middle, turn, on the back.
    stays: Option<(Pt, f64, bool)>,
    place: Option<(Pt, f64, bool)>,
}

/// Draw the marks into the board file. The board model is as it was read; load the file again
/// to see them in it.
pub fn apply(board: &Board, doc: &mut Doc, p: &MarkParams) -> Result<MarkReport, String> {
    if p.name.trim().is_empty() {
        return Err("the board has no name to print".into());
    }
    let old = |kind: &str| board.marks.iter().find(|m| m.kind == kind && !m.area.is_empty());
    let text = format!("{} {}", p.name.trim(), p.rev.trim()).trim().to_string();
    let says = code_text(p.name.trim(), p.rev.trim());
    let mut rep = MarkReport { text: text.clone(), code_text: says.clone(), ..Default::default() };

    // What is wanted, the largest first: it has the fewest spots to choose from.
    let kept = |m: &Mark, turn: f64| (!p.again && p.back.is_none_or(|b| b == m.back)).then(|| (m.area.center(), turn, m.back));
    let mut wants: Vec<Want> = Vec::new();
    let label = if p.no_label { None } else { p.label.or_else(|| old("label").and_then(|m| m.spec.first()).and_then(|s| size_of(s))) };
    let redraw_label = label.is_some() && (p.label.is_some() || p.again || old("label").is_none());
    if let (Some((w, h)), true) = (label, redraw_label) {
        let stays = old("label").and_then(|m| kept(m, if (m.area.w() < m.area.h()) != (w < h) { 90.0 } else { 0.0 }));
        wants.push(Want { kind: "label", what: format!("room for a sticker of {w} x {h} mm"), hx: w / 2.0 + 0.5, hy: h / 2.0 + 0.5, turns: &[0.0, 90.0], side: None, corner: None, stays, place: None });
    }
    let logo = if p.no_logo { None } else { p.logo.as_ref() };
    if let Some(l) = logo {
        wants.push(Want { kind: "logo", what: format!("logo of {:.1} x {:.1} mm", l.w, l.h), hx: l.w / 2.0, hy: l.h / 2.0, turns: &[0.0], side: None, corner: None, stays: old("logo").and_then(|m| kept(m, 0.0)), place: None });
    }
    let was = old("code");
    let kind = if p.no_code { None } else { Some(p.code.or_else(|| was.and_then(|m| m.spec.first()).and_then(|k| Kind::parse(k))).unwrap_or(Kind::Qr)) };
    let module = p.module.or_else(|| was.and_then(|m| m.spec.get(1)).and_then(|s| s.parse().ok())).unwrap_or(0.5);
    let dark_ink = p.dark_ink.unwrap_or_else(|| was.is_some_and(|m| m.spec.iter().any(|s| s == "dark")));
    let code = match kind {
        Some(k) => Some((k, code2d::encode(k, &says)?)),
        None => None,
    };
    if let Some((k, c)) = &code {
        let half = (c.size + 2 * c.quiet) as f64 * module / 2.0;
        let what = format!("{} of {} squares, {:.1} mm a side", if *k == Kind::Qr { "QR code" } else { "Data Matrix" }, c.size, half * 2.0);
        wants.push(Want { kind: "code", what, hx: half, hy: half, turns: &[0.0], side: None, corner: None, stays: was.and_then(|m| kept(m, 0.0)), place: None });
    }
    let was = old("name");
    let wished = p.height.or_else(|| was.and_then(|m| m.texts.first()).map(|t| t.height)).unwrap_or(1.5).max(0.8);
    let letters = text.chars().count();
    let name_box = |h: f64| text_box(letters, h, Pt::default(), 0.0);
    wants.push(Want {
        kind: "name",
        what: format!("'{text}'"),
        hx: name_box(wished).hx,
        hy: name_box(wished).hy,
        turns: &[0.0, 90.0],
        side: None,
        corner: None,
        stays: was.and_then(|m| kept(m, m.texts.first().map(|t| t.rot).unwrap_or(0.0))),
        place: None,
    });
    // The corner tags last: the name and the code matter more than a corner.
    let sides_tagged = p.tags.unwrap_or([true, true]);
    let tag_module = p.tag_module.or_else(|| board.marks.iter().find(|m| is_tag(&m.kind)).and_then(|m| m.spec.first()).and_then(|s| s.parse().ok())).unwrap_or(0.3);
    let mut tag_codes: Vec<(&'static str, code2d::Code)> = Vec::new();
    let bb = board.bbox();
    let corners_of = [bb.lo, Pt::new(bb.hi.x, bb.lo.y), bb.hi, Pt::new(bb.lo.x, bb.hi.y)];
    let corners_tagged = p.tag_corners.unwrap_or([true; 4]);
    for &(kind, says, back, k) in TAGS.iter().filter(|t| sides_tagged[t.2 as usize] && corners_tagged[t.3]) {
        let c = code2d::datamatrix(says)?;
        let half = (c.size + 2 * c.quiet) as f64 * tag_module / 2.0;
        // A tag stays where it stands only on its own side.
        let stays = old(kind).filter(|m| !p.again && m.back == back).map(|m| (m.area.center(), 0.0, back));
        wants.push(Want { kind, what: format!("corner tag {says}"), hx: half, hy: half, turns: &[0.0], side: Some(back), corner: Some(corners_of[k]), stays, place: None });
        tag_codes.push((kind, c));
    }

    // Marks that are not drawn again keep their room, and so do those drawn where they stand.
    let anew: Vec<&'static str> = wants.iter().map(|w| w.kind).collect();
    let drawn_anew = |kind: &str| anew.contains(&kind);
    let mut staying: Vec<RBoxOn> = board
        .marks
        .iter()
        .filter(|m| !m.area.is_empty() && !drawn_anew(&m.kind))
        .filter(|m| !(m.kind == "label" && p.no_label) && !(m.kind == "logo" && p.no_logo) && !(m.kind == "code" && p.no_code) && !is_tag(&m.kind))
        .map(|m| RBoxOn { b: RBox { c: m.area.center(), hx: m.area.w() / 2.0, hy: m.area.h() / 2.0, r: 0.0, rot: 0.0 }, back: m.back })
        .collect();
    for w in wants.iter_mut() {
        if let Some((at, turn, back)) = w.stays {
            w.place = Some((at, turn, back));
            staying.push(RBoxOn { b: RBox { c: at, hx: w.hx, hy: w.hy, r: 0.0, rot: turn }, back });
        }
    }

    // New spots: with the parts' names where they are, and if that leaves a mark without one,
    // as if the names were not there. The marks matter more than where a name stands.
    let sides: Vec<bool> = match p.back {
        Some(b) => vec![b],
        None => vec![false, true],
    };
    let search = |names: bool, height: &mut f64| -> Vec<Option<(Pt, f64, bool)>> {
        let mut fields = ground(board, names, &staying);
        let mut code_at: Option<(Pt, bool)> = wants.iter().find(|w| w.kind == "code").and_then(|w| w.stays).map(|(at, _, back)| (at, back));
        let mut found = Vec::new();
        for w in wants.iter() {
            if w.stays.is_some() {
                found.push(w.place);
                continue;
            }
            // Near the edge, and of such spots the one nearest the bottom left corner; lying
            // rather than standing. The name goes beside the code when there is one.
            let sizes: Vec<f64> = if w.kind == "name" { [wished, 1.2, 1.0].into_iter().filter(|h| *h <= wished + 1e-9).collect() } else { vec![0.0] };
            let mut got = None;
            'find: for h in sizes {
                let (hx, hy) = if w.kind == "name" { (name_box(h).hx, name_box(h).hy) } else { (w.hx, w.hy) };
                let own = w.side.map(|b| vec![b]);
                for &back in own.as_ref().unwrap_or(&sides) {
                    let near = code_at.filter(|c| w.kind == "name" && c.1 == back).map(|c| c.0);
                    let cost = |at: Pt, ex: f64, ey: f64, turn: f64| {
                        let edge = (at.x - ex - bb.lo.x).min(bb.hi.x - at.x - ex).min(at.y - ey - bb.lo.y).min(bb.hi.y - at.y - ey);
                        let corner = (at.x - bb.lo.x) + (bb.hi.y - at.y);
                        match (w.corner, near) {
                            (Some(k), _) => at.dist(k),
                            (None, Some(c)) => at.dist(c) + turn / 90.0,
                            (None, None) => edge + 0.02 * corner + turn / 90.0,
                        }
                    };
                    if let Some((at, turn)) = spot(board, &fields[back as usize], hx, hy, w.turns, &cost) {
                        fields[back as usize].add(grown(&RBox { c: at, hx, hy, r: 0.0, rot: turn }, GAP));
                        if w.kind == "code" {
                            code_at = Some((at, back));
                        }
                        if w.kind == "name" {
                            *height = h;
                        }
                        got = Some((at, turn, back));
                        break 'find;
                    }
                }
            }
            found.push(got);
        }
        found
    };
    let mut h1 = wished;
    let mut places = search(true, &mut h1);
    let mut height = h1;
    // The parts' names are moved for the marks that say what the board is, not for a corner tag.
    let main = |found: &[Option<(Pt, f64, bool)>]| found.iter().zip(&wants).filter(|(x, w)| x.is_some() && w.corner.is_none()).count();
    if places.iter().zip(&wants).any(|(x, w)| x.is_none() && w.corner.is_none()) {
        let mut h2 = wished;
        let bare = search(false, &mut h2);
        if main(&bare) > main(&places) {
            places = bare;
            height = h2;
            rep.names_in_the_way = true;
        }
    }
    for (w, place) in wants.iter_mut().zip(places) {
        w.place = place;
    }

    // The old drawing of every mark that is drawn anew or taken away goes.
    let gone = |kind: &str| drawn_anew(kind) || is_tag(kind) || kind == "name" || (kind == "code" && p.no_code) || (kind == "label" && p.no_label) || (kind == "logo" && p.no_logo);
    let mut ids: Vec<String> = Vec::new();
    for g in doc.root.children("group") {
        if g.text(1).and_then(|n| n.strip_prefix(GROUP)).and_then(|s| s.split_whitespace().next()).is_some_and(gone) {
            ids.extend(g.child("members").map(|m| (1..m.items().len()).filter_map(|i| m.text(i).map(String::from)).collect::<Vec<_>>()).unwrap_or_default());
        }
    }
    doc.retain(|c| {
        let group = c.head() == "group" && c.text(1).and_then(|n| n.strip_prefix(GROUP)).and_then(|s| s.split_whitespace().next()).is_some_and(gone);
        !group && !c.child("uuid").and_then(|u| u.text(1)).is_some_and(|u| ids.iter().any(|o| o == u))
    });

    // Newer files say `fill yes`, older ones `fill solid`.
    let fill = if doc.root.child("version").and_then(|v| v.f64(1)).unwrap_or(0.0) >= 20241000.0 { "yes" } else { "solid" };
    let root = doc.root.items_mut().ok_or("bad board file")?;
    let layer = |back: bool| Sx::list("layer", vec![Sx::str(if back { "B.SilkS" } else { "F.SilkS" })]);
    let xy = |name: &str, p: Pt| Sx::list(name, vec![Sx::num((p.x * 1e4).round() / 1e4), Sx::num((p.y * 1e4).round() / 1e4)]);
    for w in &wants {
        let Some((at, turn, back)) = w.place else {
            if w.corner.is_some() {
                rep.tags_short.push(w.what.clone());
            } else {
                rep.no_room.push(w.what.clone());
            }
            continue;
        };
        let mut rng = Rng::new(0x4D41_524B ^ w.kind.bytes().fold(0u64, |a, b| a * 131 + b as u64));
        let mut made: Vec<String> = Vec::new();
        let mut shape = |root: &mut Vec<Sx>, head: &str, mut body: Vec<Sx>, width: f64, filled: Option<bool>| {
            let id = rng.uuid();
            body.push(Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(width)]), Sx::list("type", vec![Sx::atom("solid")])]));
            body.extend(filled.map(|f| Sx::list("fill", vec![Sx::atom(if f { fill } else { "no" })])));
            body.push(layer(back));
            body.push(Sx::list("uuid", vec![Sx::str(id.clone())]));
            root.push(Sx::list(head, body));
            made.push(id);
        };
        // Seen from the back everything is mirrored, so that it reads right from there.
        let flip = |x: f64| if back { -x } else { x };
        let mut spec = String::new();
        match w.kind {
            "label" => {
                let (lw, lh) = label.unwrap();
                let d = rot(Pt::new(w.hx, w.hy), turn);
                let (a, c) = (Pt::new(at.x - d.x.abs(), at.y - d.y.abs()), Pt::new(at.x + d.x.abs(), at.y + d.y.abs()));
                shape(root, "gr_rect", vec![xy("start", a), xy("end", c)], 0.12, Some(false));
                spec = format!("{lw}x{lh}");
            }
            "code" | "tagF1" | "tagF2" | "tagF3" | "tagF4" | "tagB1" | "tagB2" | "tagB3" | "tagB4" => {
                let tag = tag_codes.iter().find(|t| t.0 == w.kind).map(|t| &t.1);
                let (c, module, dark_ink) = match tag {
                    Some(c) => (c, tag_module, false),
                    None => (&code.as_ref().unwrap().1, module, dark_ink),
                };
                let side = c.size + 2 * c.quiet;
                // The ink is the light colour: the code is a patch of ink with the dark squares
                // left open. With dark ink the dark squares are printed instead.
                let inked = |x: usize, y: usize| {
                    let inside = x >= c.quiet && y >= c.quiet && x < c.quiet + c.size && y < c.quiet + c.size;
                    let dark = inside && c.at(x - c.quiet, y - c.quiet);
                    dark == dark_ink
                };
                // Runs of ink along each row, joined downwards where the next row has the same.
                let mut open: Vec<(usize, usize, usize)> = Vec::new();
                let mut rects: Vec<(usize, usize, usize, usize)> = Vec::new();
                for y in 0..=side {
                    let mut runs: Vec<(usize, usize)> = Vec::new();
                    let mut x = 0;
                    while y < side && x < side {
                        if inked(x, y) {
                            let x0 = x;
                            while x < side && inked(x, y) {
                                x += 1;
                            }
                            runs.push((x0, x));
                        } else {
                            x += 1;
                        }
                    }
                    let mut next = Vec::new();
                    for &(x0, x1, y0) in &open {
                        if runs.contains(&(x0, x1)) {
                            next.push((x0, x1, y0));
                        } else {
                            rects.push((x0, y0, x1, y));
                        }
                    }
                    for &(x0, x1) in &runs {
                        if !open.iter().any(|o| o.0 == x0 && o.1 == x1) {
                            next.push((x0, x1, y));
                        }
                    }
                    open = next;
                }
                let corner = |x: usize, y: usize| Pt::new(at.x + flip((x as f64 - side as f64 / 2.0) * module), at.y + (y as f64 - side as f64 / 2.0) * module);
                for (x0, y0, x1, y1) in rects {
                    shape(root, "gr_rect", vec![xy("start", corner(x0, y0)), xy("end", corner(x1, y1))], 0.0, Some(true));
                }
                spec = match tag {
                    Some(_) => format!("{module}"),
                    None => format!("{} {module} {says}{}", code.as_ref().unwrap().0.name(), if dark_ink { " dark" } else { "" }),
                };
            }
            "logo" => {
                let l = logo.unwrap();
                let put = |q: Pt| Pt::new(at.x + flip(q.x - l.w / 2.0), at.y + q.y - l.h / 2.0);
                for (a, c, width) in &l.lines {
                    shape(root, "gr_line", vec![xy("start", put(*a)), xy("end", put(*c))], *width, None);
                }
                for area in &l.areas {
                    shape(root, "gr_poly", vec![Sx::list("pts", area.iter().map(|q| xy("xy", put(*q))).collect())], 0.0, Some(true));
                }
                spec = format!("{:.2}", l.w);
            }
            _ => {
                let id = rng.uuid();
                let mut effects = vec![Sx::list("font", vec![Sx::list("size", vec![Sx::num(height), Sx::num(height)]), Sx::list("thickness", vec![Sx::num((stroke(height) * 100.0).round() / 100.0)])])];
                if back {
                    effects.push(Sx::list("justify", vec![Sx::atom("mirror")]));
                }
                root.push(Sx::list("gr_text", vec![Sx::str(text.clone()), Sx::list("at", vec![Sx::num(at.x), Sx::num(at.y), Sx::num(turn)]), layer(back), Sx::list("uuid", vec![Sx::str(id.clone())]), Sx::list("effects", effects)]));
                made.push(id);
            }
        }
        let mut members = vec![Sx::atom("members")];
        members.extend(made.into_iter().map(Sx::str));
        let name = format!("{GROUP}{} {spec}", w.kind).trim().to_string();
        root.push(Sx::List(vec![Sx::atom("group"), Sx::str(name), Sx::list("uuid", vec![Sx::str(rng.uuid())]), Sx::List(members)]));
        rep.drawn.push((w.kind.to_string(), w.what.clone(), at, back, w.stays.is_some()));
    }
    Ok(rep)
}

/// Draw the marks and hand back the board as it then is, read anew. When the parts' names
/// stood in the way of a mark they are placed again around the marks.
pub fn stamp(board: &Board, doc: &Doc, p: &MarkParams) -> Result<(Board, Doc, MarkReport), String> {
    let mut doc = doc.clone();
    let rep = apply(board, &mut doc, p)?;
    let (mut b, mut d) = crate::kicad::parse(&crate::kicad::to_string(board, &doc, &Default::default()))?;
    if rep.names_in_the_way {
        let plan = crate::silk::plan(&b, &crate::silk::SilkParams::default());
        crate::silk::apply(&b, &mut d, &plan)?;
        (b, d) = crate::kicad::parse(&crate::kicad::to_string(&b, &d, &Default::default()))?;
    }
    Ok((b, d, rep))
}

/// The name a board goes by: what its title block says, else the name of its project or file.
pub fn name_of(board: &Board, file: &std::path::Path) -> String {
    if !board.title.trim().is_empty() {
        return board.title.trim().to_string();
    }
    let project = crate::workspace::project_root(file).filter(|r| r.is_dir()).and_then(|r| r.file_name().map(|n| n.to_string_lossy().to_string()));
    project.unwrap_or_else(|| file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "board".into()))
}

/// Area of all the marks together, for a picture or a report.
pub fn extent(board: &Board) -> Aabb {
    let mut a = Aabb::empty();
    for m in &board.marks {
        if !m.area.is_empty() {
            a.add(m.area.lo);
            a.add(m.area.hi);
        }
    }
    a
}
