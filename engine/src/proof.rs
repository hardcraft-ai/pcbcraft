// SPDX-License-Identifier: Apache-2.0
//! Proofs on paper: the board at its true size, as a PDF for an office printer.
//!
//! One panel per thing to look at, laid out side by side like the flat view of the app: where
//! the parts stand, what is printed on each face, and every copper layer on its own. At 1:1,
//! so that real parts can be laid on the paper and the board held against its box. Every page
//! carries a ruler to measure after printing: a printer set to fit the page shrinks it.

use crate::board::{Board, PadKind, SilkArea, SilkLine, SilkText};
use crate::geom::{rot, Pt, RBox};

/// Points of a PDF in a millimetre.
const K: f64 = 72.0 / 25.4;
/// Free edge of the paper, room for the heading, room between panels, room for a panel's title.
const MARGIN: f64 = 10.0;
const HEAD: f64 = 17.0;
const GAP: f64 = 6.0;
const TITLE: f64 = 5.0;
/// Air around the board inside its panel.
const AIR: f64 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paper {
    A4,
    A3,
}

impl Paper {
    pub fn parse(s: &str) -> Option<Paper> {
        match s.to_ascii_lowercase().as_str() {
            "a4" => Some(Paper::A4),
            "a3" => Some(Paper::A3),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Paper::A4 => "a4",
            Paper::A3 => "a3",
        }
    }

    /// Width and height standing, mm.
    fn size(self) -> (f64, f64) {
        match self {
            Paper::A4 => (210.0, 297.0),
            Paper::A3 => (297.0, 420.0),
        }
    }
}

#[derive(Debug)]
pub struct Proof {
    pub pdf: Vec<u8>,
    pub pages: usize,
    /// The panels in the order they are laid out.
    pub panels: Vec<String>,
    pub landscape: bool,
}

pub(crate) type Rgb = (f64, f64, f64);
pub(crate) const BLACK: Rgb = (0.0, 0.0, 0.0);
const WHITE: Rgb = (1.0, 1.0, 1.0);
const PAD_GREY: Rgb = (0.62, 0.62, 0.62);
const BODY: Rgb = (0.92, 0.92, 0.90);
pub(crate) const DIM: Rgb = (0.45, 0.45, 0.45);
pub(crate) const RED: Rgb = (0.85, 0.1, 0.1);
/// Copper layers, front first and the back last, as in the app but dark enough for paper.
const COPPER: [Rgb; 6] = [(0.80, 0.45, 0.0), (0.45, 0.30, 0.80), (0.10, 0.55, 0.35), (0.80, 0.30, 0.50), (0.20, 0.40, 0.85), (0.0, 0.45, 0.60)];

fn copper_colour(layer: usize, layers: usize) -> Rgb {
    if layer + 1 == layers && layers > 1 {
        COPPER[5]
    } else {
        COPPER[layer.min(4)]
    }
}

fn tint(c: Rgb, t: f64) -> Rgb {
    (c.0 + (1.0 - c.0) * t, c.1 + (1.0 - c.1) * t, c.2 + (1.0 - c.2) * t)
}

/// One page being drawn, in millimetres from its top left corner.
#[derive(Default)]
pub(crate) struct Canvas {
    pub(crate) out: Vec<u8>,
}

impl Canvas {
    pub(crate) fn put(&mut self, s: String) {
        self.out.extend(s.into_bytes());
    }

    pub(crate) fn rgb(&mut self, c: Rgb) {
        self.put(format!("{:.3} {:.3} {:.3} RG {:.3} {:.3} {:.3} rg\n", c.0, c.1, c.2, c.0, c.1, c.2));
    }

    pub(crate) fn line(&mut self, a: Pt, b: Pt, w: f64) {
        self.put(format!("{w:.3} w {:.3} {:.3} m {:.3} {:.3} l S\n", a.x, a.y, b.x, b.y));
    }

    /// A closed shape: `how` is f to fill it, S to draw its edge, B for both.
    pub(crate) fn poly(&mut self, pts: &[Pt], w: f64, how: &str) {
        if pts.len() < 2 {
            return;
        }
        let mut s = format!("{w:.3} w ");
        for (i, p) in pts.iter().enumerate() {
            s.push_str(&format!("{:.3} {:.3} {} ", p.x, p.y, if i == 0 { "m" } else { "l" }));
        }
        s.push_str(&format!("h {how}\n"));
        self.put(s);
    }

    pub(crate) fn circle(&mut self, c: Pt, r: f64, w: f64, how: &str) {
        let k = 0.5523 * r;
        self.put(format!(
            "{w:.3} w {:.3} {:.3} m {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c h {how}\n",
            c.x + r, c.y,
            c.x + r, c.y + k, c.x + k, c.y + r, c.x, c.y + r,
            c.x - k, c.y + r, c.x - r, c.y + k, c.x - r, c.y,
            c.x - r, c.y - k, c.x - k, c.y - r, c.x, c.y - r,
            c.x + k, c.y - r, c.x + r, c.y - k, c.x + r, c.y,
        ));
    }

    /// Keep what is drawn from here to `unclip` inside a rectangle.
    pub(crate) fn clip(&mut self, lo: Pt, hi: Pt) {
        self.put(format!("q {:.3} {:.3} {:.3} {:.3} re W n\n", lo.x, lo.y, hi.x - lo.x, hi.y - lo.y));
    }

    pub(crate) fn unclip(&mut self) {
        self.put("Q\n".into());
    }

    pub(crate) fn dash(&mut self, on: bool) {
        self.put(if on { "[0.8 0.8] 0 d\n".into() } else { "[] 0 d\n".into() });
    }

    /// A line of text in a typewriter face, every letter as wide as the next. `cap` is the
    /// height of a capital in mm, `wide` the width of a letter's cell in mm, `deg` the angle
    /// counter-clockwise. Centred on `at`, or starting there on its baseline.
    pub(crate) fn text(&mut self, s: &str, at: Pt, cap: f64, wide: f64, deg: f64, bold: bool, centred: bool) {
        let size = cap / 0.562;
        let squeeze = wide / (0.6 * size);
        let (sin, cos) = deg.to_radians().sin_cos();
        let (along, up) = (Pt::new(cos, -sin), Pt::new(-sin, -cos));
        let n = s.chars().count() as f64;
        let start = if centred { at - along * (n * wide / 2.0) - up * (cap / 2.0) } else { at };
        self.put(format!("BT /F{} {size:.3} Tf {:.1} Tz {:.4} {:.4} {:.4} {:.4} {:.3} {:.3} Tm (", if bold { 2 } else { 1 }, squeeze * 100.0, along.x, along.y, up.x, up.y, start.x, start.y));
        for c in s.chars() {
            match c {
                '(' | ')' | '\\' => self.out.extend([b'\\', c as u8]),
                ' '..='~' => self.out.push(c as u8),
                '\u{a0}'..='\u{ff}' => self.out.push(c as u32 as u8),
                _ => self.out.push(win_ansi(c).unwrap_or(b'?')),
            }
        }
        self.put(") Tj ET\n".into());
    }
}

/// The letters outside Latin-1 that the typewriter face has, by their place in its encoding.
pub(crate) fn win_ansi(c: char) -> Option<u8> {
    const HIGH: &[(char, u8)] = &[
        ('\u{20ac}', 0x80),
        ('\u{201a}', 0x82),
        ('\u{201e}', 0x84),
        ('\u{2026}', 0x85),
        ('\u{2030}', 0x89),
        ('\u{160}', 0x8a),
        ('\u{152}', 0x8c),
        ('\u{17d}', 0x8e),
        ('\u{2018}', 0x91),
        ('\u{2019}', 0x92),
        ('\u{201c}', 0x93),
        ('\u{201d}', 0x94),
        ('\u{2022}', 0x95),
        ('\u{2013}', 0x96),
        ('\u{2014}', 0x97),
        ('\u{2122}', 0x99),
        ('\u{161}', 0x9a),
        ('\u{153}', 0x9c),
        ('\u{17e}', 0x9e),
        ('\u{178}', 0x9f),
    ];
    HIGH.iter().find(|h| h.0 == c).map(|h| h.1)
}

/// The pages as one PDF file.
pub(crate) fn pdf(pages: Vec<Vec<u8>>, w: f64, h: f64, title: &str) -> Vec<u8> {
    let mut objs: Vec<Vec<u8>> = Vec::new();
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", 6 + 2 * i)).collect();
    objs.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objs.push(format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()).into_bytes());
    objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>".to_vec());
    objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier-Bold /Encoding /WinAnsiEncoding >>".to_vec());
    let plain: String = title.chars().map(|c| if c.is_ascii_alphanumeric() || " -_.".contains(c) { c } else { '-' }).collect();
    objs.push(format!("<< /Title ({plain}) /Producer (PCBCraft) >>").into_bytes());
    for (i, page) in pages.into_iter().enumerate() {
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.3} {:.3}] /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {} 0 R >>", w * K, h * K, 7 + 2 * i).into_bytes());
        // Millimetres from the top left corner, round ends and corners on every stroke.
        let mut body = format!("{K:.6} 0 0 {:.6} 0 {:.3} cm 1 J 1 j\n", -K, h * K).into_bytes();
        body.extend(page);
        let mut o = format!("<< /Length {} >>\nstream\n", body.len()).into_bytes();
        o.extend(body);
        o.extend(b"\nendstream");
        objs.push(o);
    }
    let mut out = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut at = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        at.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).into_bytes());
        out.extend(o);
        out.extend(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).into_bytes());
    for a in at {
        out.extend(format!("{a:010} 00000 n \n").into_bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R /Info 5 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).into_bytes());
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Where the parts stand on a face, by their names.
    Parts(bool),
    /// A face as it is made: pads, holes and the silkscreen.
    Print(bool),
    Copper(usize),
}

/// A text never stands on its head for whoever holds the paper the right way up.
fn readable(deg: f64) -> f64 {
    let t = deg.rem_euclid(360.0);
    if t > 90.0 && t <= 270.0 {
        t - 180.0
    } else {
        t
    }
}

fn pad(cv: &mut Canvas, shape: &RBox, map: &dyn Fn(Pt) -> Pt) {
    let (ix, iy) = ((shape.hx - shape.r).max(0.0), (shape.hy - shape.r).max(0.0));
    if ix < 1e-6 && iy < 1e-6 {
        cv.circle(map(shape.c), shape.r.max(shape.hx.min(shape.hy)), 0.0, "f");
        return;
    }
    // The square part filled, and its edge drawn as wide as the corners are round.
    let pts: Vec<Pt> = [(-ix, -iy), (ix, -iy), (ix, iy), (-ix, iy)].iter().map(|&(x, y)| map(shape.c + rot(Pt::new(x, y), shape.rot))).collect();
    cv.poly(&pts, 2.0 * shape.r, if shape.r > 1e-6 { "B" } else { "f" });
}

fn silk_text(cv: &mut Canvas, t: &SilkText, origin: Pt, turn: f64, map: &dyn Fn(Pt) -> Pt) {
    if t.hidden || t.text.trim().is_empty() {
        return;
    }
    let b = t.bounds(origin, turn);
    let deg = readable(b.rot);
    let lines: Vec<&str> = t.text.trim_end().lines().collect();
    // Lines of one text stand a line's pitch apart, around the text's place.
    let down = Pt::new(deg.to_radians().sin(), deg.to_radians().cos());
    for (i, line) in lines.iter().enumerate() {
        let off = (i as f64 - (lines.len() as f64 - 1.0) / 2.0) * t.height * 1.62;
        cv.text(line, map(b.c) + down * off, t.height, t.width * 0.86, deg, false, true);
    }
}

fn draw(cv: &mut Canvas, board: &Board, kind: Kind, airwires: &[(Pt, Pt, usize)], map: &dyn Fn(Pt) -> Pt) {
    let n = board.layers.len();
    let pads = board.abs_pads();
    let outline = |cv: &mut Canvas| {
        cv.rgb(BLACK);
        for &(a, b) in &board.edges {
            cv.line(map(a), map(b), 0.15);
        }
    };
    let holes = |cv: &mut Canvas| {
        for p in pads.iter().filter(|p| p.drill > 0.0) {
            cv.rgb(WHITE);
            cv.circle(map(p.shape.c), p.drill / 2.0, 0.0, "f");
            cv.rgb(BLACK);
            cv.circle(map(p.shape.c), p.drill / 2.0, 0.06, "S");
        }
    };
    match kind {
        Kind::Parts(back) => {
            let layer = if back { n.saturating_sub(1) } else { 0 };
            cv.rgb(tint(PAD_GREY, 0.45));
            for p in pads.iter().filter(|p| p.kind != PadKind::Smd || p.layers & (1 << layer) != 0) {
                pad(cv, &p.shape, map);
            }
            holes(cv);
            for part in board.parts.iter().filter(|p| p.back == back && !p.pads.is_empty()) {
                let (b, c) = (part.body, part.to_abs(part.body.center()));
                let (hx, hy) = (b.w() / 2.0, b.h() / 2.0);
                if b.area() > 0.5 * board.bbox().area() || hx < 0.05 || hy < 0.05 {
                    continue;
                }
                let frame: Vec<Pt> = [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)].iter().map(|&(x, y)| map(c + rot(Pt::new(x, y), part.rot))).collect();
                cv.rgb(BODY);
                cv.poly(&frame, 0.0, "f");
                cv.rgb(DIM);
                cv.poly(&frame, 0.1, "S");
                // The name along the longer side, as large as the part lets it be.
                let letters = part.refdes.chars().count().max(1) as f64;
                let (long, short) = (hx.max(hy) * 2.0, hx.min(hy) * 2.0);
                let cap = (short * 0.55).min(long * 0.85 / (letters * 0.95)).clamp(0.5, 2.6);
                let deg = part.rot + if hy > hx { 90.0 } else { 0.0 };
                // On the back the picture is mirrored, and with it the way a part is turned.
                let deg = readable(if back { -deg } else { deg });
                cv.rgb(BLACK);
                cv.text(&part.refdes, map(c), cap, cap * 0.95, deg, true, true);
            }
            if !back {
                cv.rgb(RED);
                for &(a, b, _) in airwires {
                    cv.line(map(a), map(b), 0.1);
                }
            }
            outline(cv);
        }
        Kind::Print(back) => {
            let layer = if back { n.saturating_sub(1) } else { 0 };
            cv.rgb(PAD_GREY);
            for p in pads.iter().filter(|p| p.kind != PadKind::Smd || p.layers & (1 << layer) != 0) {
                pad(cv, &p.shape, map);
            }
            if board.open_vias[back as usize] {
                for v in &board.vias {
                    cv.circle(map(v.pos), v.dia / 2.0, 0.0, "f");
                }
            }
            holes(cv);
            for v in &board.vias {
                cv.rgb(if board.open_vias[back as usize] { WHITE } else { tint(PAD_GREY, 0.5) });
                cv.circle(map(v.pos), v.drill / 2.0, 0.0, "f");
            }
            cv.rgb(BLACK);
            let stroke = |cv: &mut Canvas, l: &SilkLine, a: Pt, b: Pt| cv.line(map(a), map(b), l.width.max(0.1));
            let fill = |cv: &mut Canvas, a: &SilkArea| cv.poly(&a.pts.iter().map(|p| map(*p)).collect::<Vec<_>>(), 0.0, "f");
            for part in &board.parts {
                for l in part.silk.iter().filter(|l| l.back == back) {
                    stroke(cv, l, part.to_abs(l.a), part.to_abs(l.b));
                }
                for t in part.texts.iter().filter(|t| t.back == back) {
                    silk_text(cv, t, part.pos, part.rot, map);
                }
            }
            for l in board.silk.iter().chain(board.marks.iter().flat_map(|m| &m.lines)).filter(|l| l.back == back) {
                stroke(cv, l, l.a, l.b);
            }
            for a in board.ink.iter().chain(board.marks.iter().flat_map(|m| &m.ink)).filter(|a| a.back == back) {
                fill(cv, a);
            }
            for t in board.texts.iter().chain(board.marks.iter().flat_map(|m| &m.texts)).filter(|t| t.back == back) {
                silk_text(cv, t, Pt::default(), 0.0, map);
            }
            outline(cv);
        }
        Kind::Copper(layer) => {
            let colour = copper_colour(layer, n);
            // What is poured, pale; a zone not poured yet, by its outline.
            for z in board.zones.iter().filter(|z| z.layers & (1 << layer) != 0) {
                let poured: Vec<&Vec<Pt>> = z.fills.iter().filter(|f| f.0 == layer).map(|f| &f.1).collect();
                if poured.is_empty() {
                    cv.rgb(tint(colour, 0.3));
                    cv.dash(true);
                    for poly in &z.polys {
                        cv.poly(&poly.iter().map(|p| map(*p)).collect::<Vec<_>>(), 0.12, "S");
                    }
                    cv.dash(false);
                } else {
                    cv.rgb(tint(colour, 0.72));
                    for poly in poured {
                        cv.poly(&poly.iter().map(|p| map(*p)).collect::<Vec<_>>(), 0.0, "f");
                    }
                }
            }
            cv.rgb(colour);
            for t in board.tracks.iter().filter(|t| t.layer == layer) {
                cv.line(map(t.a), map(t.b), t.width);
            }
            for v in &board.vias {
                cv.circle(map(v.pos), v.dia / 2.0, 0.0, "f");
            }
            cv.rgb((0.2, 0.2, 0.2));
            for p in pads.iter().filter(|p| p.layers & (1 << layer) != 0) {
                pad(cv, &p.shape, map);
            }
            holes(cv);
            cv.rgb(WHITE);
            for v in &board.vias {
                cv.circle(map(v.pos), v.drill / 2.0, 0.0, "f");
            }
            outline(cv);
        }
    }
}

/// A panel's title set to fit over a panel `room` mm wide: (text, height of a capital, width of a
/// letter). As it is where it fits; smaller on a narrower board; on two lines, broken after its
/// first comma, where one line would come out too small to read.
pub fn title_lines(name: &str, room: f64) -> Vec<(String, f64, f64)> {
    const CAP: f64 = 2.2;
    const WIDE: f64 = 2.0;
    let fit = |s: &str, cap: f64, wide: f64| {
        let k = (room / (s.chars().count().max(1) as f64 * wide)).min(1.0);
        (s.to_string(), cap * k, wide * k)
    };
    let one = fit(name, CAP, WIDE);
    if one.1 >= 0.7 * CAP {
        return vec![one];
    }
    match name.split_once(", ") {
        Some((a, b)) => vec![fit(&format!("{a},"), 1.6, 1.45), fit(b, 1.6, 1.45)],
        None => vec![one],
    }
}

/// A small picture of where the parts stand on a face, fitted into `room` (width and height, mm)
/// with its top left corner at `at`, never larger than twice the true size. `turned` lays the
/// board on its side, its top to the left: for a board much taller than wide. Returns the scale
/// and the room it took; None for a board with no size.
pub(crate) fn picture(cv: &mut Canvas, board: &Board, back: bool, turned: bool, at: Pt, room: (f64, f64)) -> Option<(f64, f64, f64)> {
    let bb = board.bbox();
    if bb.is_empty() || bb.w() < 0.5 || bb.h() < 0.5 {
        return None;
    }
    let (w, h) = (bb.w() + 2.0 * AIR, bb.h() + 2.0 * AIR);
    let (across, down) = if turned { (h, w) } else { (w, h) };
    let s = (room.0 / across).min(room.1 / down).min(2.0);
    if turned {
        cv.put(format!("q 0 {:.5} {s:.5} 0 {:.3} {:.3} cm\n", -s, at.x, at.y + s * w));
    } else {
        cv.put(format!("q {s:.5} 0 0 {s:.5} {:.3} {:.3} cm\n", at.x, at.y));
    }
    let map = |p: Pt| Pt::new(AIR + if back { bb.hi.x - p.x } else { p.x - bb.lo.x }, AIR + p.y - bb.lo.y);
    cv.clip(Pt::new(0.0, 0.0), Pt::new(w, h));
    draw(cv, board, Kind::Parts(back), &[], &map);
    cv.unclip();
    cv.put("Q\n".into());
    Some((s, across * s, down * s))
}

/// Lay the board out on paper at its true size. `title` goes at the top of every page: the
/// board's name and revision. `airwires` are the links still missing, drawn where the parts are.
pub fn proof(board: &Board, paper: Paper, title: &str, date: &str, airwires: &[(Pt, Pt, usize)]) -> Result<Proof, String> {
    let bb = board.bbox();
    if bb.is_empty() || bb.w() < 0.5 || bb.h() < 0.5 {
        return Err("the board has no size to print".into());
    }
    let n = board.layers.len();
    let on_back = |b: bool| if b { "back, seen from the back" } else { "front" };
    let mut panels: Vec<(String, Kind)> = vec![("Parts, front".into(), Kind::Parts(false))];
    if board.parts.iter().any(|p| p.back && !p.pads.is_empty()) {
        panels.push((format!("Parts, {}", on_back(true)), Kind::Parts(true)));
    }
    panels.push(("Print, front".into(), Kind::Print(false)));
    let ink_behind = board.silk.iter().any(|l| l.back) || board.texts.iter().any(|t| t.back) || board.ink.iter().any(|a| a.back) || board.marks.iter().any(|m| m.back) || board.parts.iter().any(|p| p.back);
    if ink_behind {
        panels.push((format!("Print, {}", on_back(true)), Kind::Print(true)));
    }
    for (l, name) in board.layers.iter().enumerate() {
        panels.push((format!("{name}{}", if l > 0 { ", seen from the front" } else { "" }), Kind::Copper(l)));
    }

    // Standing or lying, whichever holds more panels on a page.
    let (pw, ph) = (bb.w() + 2.0 * AIR, bb.h() + 2.0 * AIR + TITLE);
    let (sw, sh) = paper.size();
    let fit = |w: f64, h: f64| {
        let cols = ((w - 2.0 * MARGIN + GAP) / (pw + GAP)).floor().max(0.0) as usize;
        let rows = ((h - 2.0 * MARGIN - HEAD + GAP) / (ph + GAP)).floor().max(0.0) as usize;
        (cols, rows)
    };
    let (stand, lie) = (fit(sw, sh), fit(sh, sw));
    let landscape = lie.0 * lie.1 > stand.0 * stand.1;
    let ((cols, rows), (w, h)) = if landscape { (lie, (sh, sw)) } else { (stand, (sw, sh)) };
    if cols * rows == 0 {
        return Err(format!("the board is {:.0} x {:.0} mm and does not fit on {} at its true size{}", bb.w(), bb.h(), paper.name().to_uppercase(), if paper == Paper::A4 { ": print it on A3" } else { "" }));
    }
    let per = cols * rows;
    let count = panels.len().div_ceil(per);
    let mut pages = Vec::new();
    for (pi, chunk) in panels.chunks(per).enumerate() {
        let mut cv = Canvas::default();
        // The heading: what this is, and a ruler to hold a real one against.
        cv.rgb(BLACK);
        cv.text(title, Pt::new(MARGIN, MARGIN + 4.0), 3.2, 3.0, 0.0, true, false);
        let facts = format!("1:1   {:.1} x {:.1} mm, {} copper layers   {date}   page {} of {count}", bb.w(), bb.h(), n, pi + 1);
        cv.text(&facts, Pt::new(w - MARGIN - facts.chars().count() as f64 * 1.6, MARGIN + 4.0), 1.8, 1.6, 0.0, false, false);
        let (rx, ry) = (MARGIN, MARGIN + 10.5);
        cv.line(Pt::new(rx, ry), Pt::new(rx + 100.0, ry), 0.1);
        for mm in 0..=100 {
            let tick = if mm % 10 == 0 { 2.2 } else if mm % 5 == 0 { 1.5 } else { 0.9 };
            cv.line(Pt::new(rx + mm as f64, ry), Pt::new(rx + mm as f64, ry - tick), 0.1);
        }
        for cm in (0..=100).step_by(50) {
            cv.text(&cm.to_string(), Pt::new(rx + cm as f64 + 0.6, ry + 2.6), 1.6, 1.4, 0.0, false, false);
        }
        cv.text("Print at 100 %, then measure: this is 100 mm", Pt::new(rx + 106.0, ry), 1.8, 1.6, 0.0, false, false);
        // And one upright, since a printer may stretch one way only.
        let (vx, vy) = (w - 7.5, MARGIN + HEAD);
        if h - 2.0 * MARGIN - HEAD >= 50.0 {
            cv.line(Pt::new(vx, vy), Pt::new(vx, vy + 50.0), 0.1);
            for mm in 0..=50 {
                let tick = if mm % 10 == 0 { 2.2 } else if mm % 5 == 0 { 1.5 } else { 0.9 };
                cv.line(Pt::new(vx, vy + mm as f64), Pt::new(vx - tick, vy + mm as f64), 0.1);
            }
            cv.text("50 mm", Pt::new(vx + 2.0, vy + 50.0), 1.6, 1.4, 90.0, false, false);
        }
        for (i, (name, kind)) in chunk.iter().enumerate() {
            let (col, row) = (i % cols, i / cols);
            let (ox, oy) = (MARGIN + col as f64 * (pw + GAP), MARGIN + HEAD + row as f64 * (ph + GAP));
            cv.rgb(BLACK);
            let lines = title_lines(name, pw);
            for (k, (line, cap, wide)) in lines.iter().enumerate() {
                let base = if lines.len() == 1 { 3.4 } else { 1.9 + 2.3 * k as f64 };
                cv.text(line, Pt::new(ox, oy + base), *cap, *wide, 0.0, true, false);
            }
            let mirrored = matches!(kind, Kind::Parts(true) | Kind::Print(true));
            let map = |p: Pt| Pt::new(ox + AIR + if mirrored { bb.hi.x - p.x } else { p.x - bb.lo.x }, oy + TITLE + AIR + p.y - bb.lo.y);
            // A mirrored text would read backwards: texts are set upright at their mirrored
            // place, shapes go through the mirror point by point. What reaches beyond the
            // board (a zone drawn larger, a part hanging over the edge) ends at the panel's.
            cv.clip(Pt::new(ox, oy + TITLE), Pt::new(ox + pw, oy + ph));
            draw(&mut cv, board, *kind, airwires, &map);
            cv.unclip();
        }
        pages.push(cv.out);
    }
    Ok(Proof { pdf: pdf(pages, w, h, title), pages: count, panels: panels.into_iter().map(|p| p.0).collect(), landscape })
}
