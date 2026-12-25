// SPDX-License-Identifier: Apache-2.0
//! The angle and the place JLCPCB's machines take a part at. A placement list says how far a part
//! is turned from its library's zero, and JLCPCB's library draws many parts another way up than
//! KiCad's: an SO-8 a quarter turn, a SOT-23 half a turn, a connector about another point. The
//! difference is told by laying the library's footprint over the board's, pad number on pad number.

use crate::board::{Board, Part};
use crate::geom::{Aabb, Pt};
use crate::json::Json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

/// Parts looked at in JLCPCB's own placement preview: [turn, x, y] by part number.
const SEEN: &str = include_str!("../data/jlcpcb-angles.json");
/// Pads of one number this close, mm, are the same pad.
const NEAR: f64 = 0.6;
/// A body whose middle is this far from its pads' middle, mm, stands to one side of them.
const ASIDE: f64 = 1.5;
/// A place that differs less than this, mm, is the two libraries' drawing, not another origin.
const MOVED: f64 = 0.3;
/// Between two questions to the library, s.
const INTERVAL: f64 = 1.5;

/// What to add to a part's angle (degrees counter-clockwise) and place (mm in the part's own
/// frame, y up) as KiCad has them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Zero {
    pub turn: f64,
    pub x: f64,
    pub y: f64,
}

/// A pad of a library's footprint: its number, its place (mm, y down), and what the symbol calls it.
#[derive(Clone, Debug)]
pub struct LibPad {
    pub number: String,
    pub x: f64,
    pub y: f64,
    pub name: String,
}

/// What came of asking for every part's zero.
#[derive(Clone, Debug, Default)]
pub struct Zeros {
    /// Parts whose angle or place is another in the library.
    pub fixed: Vec<(String, Zero)>,
    /// Parts to look at in JLCPCB's preview, and why.
    pub look: Vec<(String, String)>,
}

fn cache_dir() -> PathBuf {
    let home = std::env::var("HOME").or_else(|_| std::env::var("LOCALAPPDATA")).unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".cache").join("pcbcraft").join("lcsc")
}

/// An LCSC part number in the form the library knows: C and digits.
pub fn part_code(code: &str) -> Result<String, String> {
    let code = code.trim().to_uppercase();
    if code.starts_with('C') && code.len() > 1 && code[1..].chars().all(|c| c.is_ascii_digit()) {
        Ok(code)
    } else {
        Err(format!("{code}: not an LCSC part number (C and digits)"))
    }
}

/// What LCSC's library says of a part, if it was asked before.
fn kept(code: &str) -> Option<Json> {
    Json::parse(&std::fs::read_to_string(cache_dir().join(format!("{code}.json"))).ok()?).ok()
}

/// What LCSC's library says of a part: the answer kept from before, or asked now and kept.
pub fn component(code: &str) -> Result<Json, String> {
    let code = part_code(code)?;
    if let Some(j) = kept(&code) {
        return Ok(j);
    }
    if std::env::var_os("PCBCRAFT_OFFLINE").is_some() {
        return Err(format!("{code}: LCSC's library was not asked (PCBCRAFT_OFFLINE)"));
    }
    let agent = concat!("pcbcraft/", env!("CARGO_PKG_VERSION"), " (footprint of a part, one request a part)");
    let url = format!("https://easyeda.com/api/products/{code}/components?version=6.4.19.5");
    let r = Command::new("curl").args(["-s", "-f", "-L", "-m", "30", "-A", agent, &url]).output().map_err(|e| format!("curl: {e}"))?;
    if !r.status.success() {
        return Err(format!("{code}: LCSC's library did not answer (curl {})", r.status.code().unwrap_or(-1)));
    }
    let text = String::from_utf8_lossy(&r.stdout).to_string();
    let j = Json::parse(&text).map_err(|_| format!("{code}: LCSC's library did not answer as expected"))?;
    let dir = cache_dir();
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(dir.join(format!("{code}.json")), &text);
    }
    Ok(j)
}

/// A drawing in the library's answer: an object, or the same as text.
pub fn drawing(j: &Json, path: &[&str]) -> Option<Json> {
    let d = j.path(path)?;
    match d.as_str() {
        Some(t) => Json::parse(t).ok(),
        None => Some(d.clone()),
    }
}

fn shapes(d: &Json) -> impl Iterator<Item = &str> {
    d.get("shape").map(|s| s.as_arr()).unwrap_or(&[]).iter().filter_map(|s| s.as_str())
}

/// The pads of the library's footprint about its origin. Empty when it has none.
pub fn library_pads(j: &Json) -> Vec<LibPad> {
    let Some(d) = drawing(j, &["result", "packageDetail", "dataStr"]) else { return Vec::new() };
    let num = |v: Option<&Json>| v.and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
    let (Some(x0), Some(y0)) = (num(d.path(&["head", "x"])), num(d.path(&["head", "y"]))) else { return Vec::new() };
    // The symbol's pins: number and name.
    let mut names: HashMap<String, String> = HashMap::new();
    if let Some(s) = drawing(j, &["result", "dataStr"]) {
        for p in shapes(&s).filter(|s| s.starts_with("P~")) {
            let q: Vec<&str> = p.split("^^").collect();
            let field = |i: usize, k: usize| q.get(i).and_then(|t| t.split('~').nth(k)).unwrap_or("").to_string();
            names.insert(field(0, 3), field(3, 4));
        }
    }
    shapes(&d)
        .filter(|s| s.starts_with("PAD~"))
        .filter_map(|s| {
            let q: Vec<&str> = s.split('~').collect();
            let (x, y): (f64, f64) = (q.get(2)?.parse().ok()?, q.get(3)?.parse().ok()?);
            let number = q.get(8)?.to_string();
            // The library's unit is ten mils.
            Some(LibPad { name: names.get(&number).cloned().unwrap_or_default(), number, x: (x - x0) * 0.254, y: (y - y0) * 0.254 })
        })
        .collect()
}

/// A footprint of the library: its pads and the box round the body it draws.
type Drawn = (Vec<LibPad>, Option<Aabb>);

/// The box round the body the library's footprint draws on the silkscreen, about its origin (mm, y
/// down). None when it draws none.
pub fn library_body(j: &Json) -> Option<Aabb> {
    let d = drawing(j, &["result", "packageDetail", "dataStr"])?;
    let num = |v: Option<&Json>| v.and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
    let (x0, y0) = (num(d.path(&["head", "x"]))?, num(d.path(&["head", "y"]))?);
    let mut bb = Aabb::empty();
    for s in shapes(&d).filter(|s| s.starts_with("TRACK~")) {
        let q: Vec<&str> = s.split('~').collect();
        // Layer 3 is the silkscreen of the front.
        if q.get(2) != Some(&"3") {
            continue;
        }
        let v: Vec<f64> = q.get(4).unwrap_or(&"").split([' ', ',']).filter_map(|t| t.parse().ok()).collect();
        v.as_chunks::<2>().0.iter().for_each(|p| bb.add(Pt::new((p[0] - x0) * 0.254, (p[1] - y0) * 0.254)));
    }
    (!bb.is_empty()).then_some(bb)
}

/// How far the middle of a body is from the middle of its pads, when it stands to one side of them.
fn aside(body: Aabb, pads: &[(String, f64, f64)]) -> Option<Pt> {
    let mut bb = Aabb::empty();
    pads.iter().for_each(|p| bb.add(Pt::new(p.1, p.2)));
    let d = body.center() - bb.center();
    (!body.is_empty() && !bb.is_empty() && d.x.hypot(d.y) >= ASIDE).then_some(d)
}

/// Which end of a two-ended part a pin is: '+' the anode or the plus, '-' the cathode.
fn end(name: &str) -> Option<char> {
    match name.trim().to_uppercase().as_str() {
        "A" | "+" | "ANODE" | "P" => Some('+'),
        "K" | "C" | "KA" | "-" | "CATHODE" | "N" => Some('-'),
        _ => None,
    }
}

/// A part of two pads: what each is, by number, when it matters which way round it is.
fn ends(part: &Part) -> Option<Vec<(String, Option<char>)>> {
    let mut v: Vec<(String, Option<char>)> = Vec::new();
    for d in part.pads.iter().filter(|d| !d.name.is_empty()) {
        if !v.iter().any(|x| x.0 == d.name) {
            // KiCad's polarised capacitors have the plus at pad 1 and no names on their pins.
            let cp = part.footprint.rsplit(':').next().unwrap_or("").starts_with("CP_");
            v.push((d.name.clone(), if cp { Some(if d.name == "1" { '+' } else { '-' }) } else { end(&d.func) }));
        }
    }
    (v.len() == 2).then_some(v)
}

/// Can the part be put down either way round, and is its library drawing sure to lie as KiCad's
/// does: a resistor, a capacitor, a coil, a bead, a fuse of two pads.
fn plain(part: &Part) -> bool {
    let kind: String = part.refdes.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    matches!(kind.as_str(), "R" | "C" | "L" | "FB" | "F") && ends(part).is_some_and(|e| e.iter().all(|x| x.1.is_none()))
}

/// The best the library's pads lie on the board's at a quarter turn: how many meet, how well (the
/// worst, mm), the turn, and the shift.
type Fit = (usize, f64, f64, f64, f64);

/// The library's footprint laid on the board's by the pads that are the `same`, at each quarter turn.
fn fits(mine: &[(String, f64, f64)], theirs: &[(String, f64, f64)], same: impl Fn(&str, &str) -> bool) -> Vec<Fit> {
    // For each quarter turn: the most pads that fall on a pad of their number, how well, and where.
    let mut best: Vec<Fit> = Vec::new();
    for turn in [0.0f64, 90.0, 180.0, 270.0] {
        let (s, c) = turn.to_radians().sin_cos();
        let turned: Vec<(&str, f64, f64)> = theirs.iter().map(|p| (p.0.as_str(), p.1 * c + p.2 * s, -p.1 * s + p.2 * c)).collect();
        let mut here: Option<Fit> = None;
        for t in &turned {
            for m in mine.iter().filter(|m| same(&m.0, t.0)) {
                let (dx, dy) = (m.1 - t.1, m.2 - t.2);
                // The span of the pads that meet, on both sides: their middles are the shift.
                let (mut n, mut worst) = (0, 0.0f64);
                let mut span = [f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY];
                for q in &turned {
                    let near = mine.iter().filter(|m| same(&m.0, q.0)).map(|m| ((m.1 - q.1 - dx).hypot(m.2 - q.2 - dy), m)).min_by(|a, b| a.0.total_cmp(&b.0));
                    if let Some((d, m)) = near.filter(|x| x.0 <= NEAR) {
                        n += 1;
                        worst = worst.max(d);
                        for (i, v) in [m.1, m.2, q.1, q.2].into_iter().enumerate() {
                            span[2 * i] = span[2 * i].min(v);
                            span[2 * i + 1] = span[2 * i + 1].max(v);
                        }
                    }
                }
                if here.is_none_or(|h| n > h.0 || n == h.0 && worst < h.1 - 1e-9) {
                    let mid = |i: usize| (span[2 * i] + span[2 * i + 1]) / 2.0;
                    here = Some((n, worst, turn, mid(0) - mid(2), mid(1) - mid(3)));
                }
            }
        }
        best.extend(here);
    }
    best
}

/// How the library's footprint has to be turned and moved to lie on the board's, and whether that
/// is sure. `body` is what the library draws of the part ([`library_body`]). Err says why it cannot
/// be told.
pub fn lay(part: &Part, lib: &[LibPad], body: Option<Aabb>) -> Result<(Zero, Option<String>), String> {
    let two = ends(part);
    // A diode's pads are numbered from the cathode in one library and from the anode in another:
    // the pins' names tell, when both have them.
    let polar = two.as_ref().is_some_and(|e| e.iter().all(|x| x.1.is_some()));
    let named = polar && lib.len() == 2 && lib.iter().all(|p| end(&p.name).is_some()) && end(&lib[0].name) != end(&lib[1].name);
    let either = two.as_ref().is_some_and(|e| e.iter().all(|x| x.1.is_none()));
    let mine: Vec<(String, f64, f64)> = part
        .pads
        .iter()
        .filter(|d| !d.name.is_empty())
        .map(|d| {
            let e = two.as_ref().filter(|_| named).and_then(|e| e.iter().find(|x| x.0 == d.name)).and_then(|x| x.1);
            (e.map(String::from).unwrap_or_else(|| d.name.clone()), d.pos.x, d.pos.y)
        })
        .collect();
    let theirs: Vec<(String, f64, f64)> = lib.iter().filter(|p| !p.number.is_empty()).map(|p| (if named { end(&p.name).map(String::from).unwrap_or_default() } else { p.number.clone() }, p.x, p.y)).collect();
    let same = |a: &str, b: &str| a == b || either;
    let common = theirs.iter().filter(|p| mine.iter().any(|m| same(&m.0, &p.0))).count();
    if common < 2 {
        return Err("its pads are numbered another way in JLCPCB's library".into());
    }
    let best = fits(&mine, &theirs, same);
    let most = best.iter().map(|b| b.0).max().unwrap_or(0);
    if most < 2 || 3 * most < 2 * common {
        return Err(format!("its pads do not lie as in JLCPCB's library ({most} of {common} meet)"));
    }
    // The least turn of those that fit as well: only a part that may go either way has two.
    let mut b = *best.iter().find(|b| b.0 == most).ok_or("no fit")?;
    // A connector on its side may be numbered from the other end in the library: laid by its numbers
    // the pins meet and the body lies inwards over the board. The holes and the side the body is on
    // say how it goes, the numbers are only names.
    let mut other_end = None;
    if let (Some(u), Some(v)) = (aside(part.core, &mine), body.and_then(|b| aside(b, &theirs))) {
        let along = |turn: f64| {
            let (s, c) = turn.to_radians().sin_cos();
            (u.x * (v.x * c + v.y * s) + u.y * (-v.x * s + v.y * c)) / (u.x.hypot(u.y) * v.x.hypot(v.y))
        };
        if along(b.2) < -0.7 {
            let all = mine.len().max(theirs.len());
            other_end = Some(match fits(&mine, &theirs, |_, _| true).into_iter().find(|f| f.0 == all && along(f.2) > 0.7) {
                Some(f) => {
                    b = f;
                    "JLCPCB's library numbers its pins from the other end: turned by the side its body is on"
                }
                None => "its body is on the other side of its pads in JLCPCB's library: turned by the pad numbers",
            });
        }
    }
    let r = |v: f64| if v.abs() < MOVED { 0.0 } else { (v * 100.0).round() / 100.0 };
    let zero = Zero { turn: b.2, x: r(b.3), y: r(-b.4) + 0.0 };
    let doubt = if let Some(why) = other_end {
        Some(why.to_string())
    } else if polar && !named {
        Some("JLCPCB's library does not say which end is the cathode: turned by the pad numbers".to_string())
    } else if zero.x != 0.0 || zero.y != 0.0 {
        Some(format!("moved {},{} mm: its origin is elsewhere in JLCPCB's library", crate::sexpr::fmt_num(zero.x), crate::sexpr::fmt_num(zero.y)))
    } else {
        None
    };
    Ok((zero, doubt))
}

/// A part looked at in the preview before.
fn seen(code: &str) -> Option<Zero> {
    let j = Json::parse(SEEN).ok()?;
    let v = j.get(code)?.as_arr();
    let n = |i: usize| v.get(i).and_then(|x| x.as_f64()).unwrap_or(0.0);
    Some(Zero { turn: n(0), x: n(1), y: n(2) })
}

/// What the part's own fields say, as other KiCad tools for JLCPCB read them: `JLCPCB Rotation
/// Offset` in degrees and `JLCPCB Position Offset` as x,y in mm.
fn told(part: &Part) -> Option<Zero> {
    let turn = part.field("JLCPCB Rotation Offset").and_then(|v| v.trim().parse::<f64>().ok());
    let at = part.field("JLCPCB Position Offset").and_then(|v| v.split_once(',').and_then(|(x, y)| Some((x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?))));
    (turn.is_some() || at.is_some()).then(|| Zero { turn: turn.unwrap_or(0.0).rem_euclid(360.0), x: at.map_or(0.0, |a| a.0), y: at.map_or(0.0, |a| a.1) })
}

/// The zero of every part the placement list holds. The library is asked once for each part
/// number it was never asked for, slowly, and not again in this run once it does not answer.
pub fn zeros(parts: &[&Part]) -> Zeros {
    let mut out = Zeros::default();
    let mut by_code: HashMap<String, Result<Drawn, String>> = HashMap::new();
    let mut silent: Option<String> = None;
    let mut asked = false;
    for p in parts {
        let mut give = |z: Zero, doubt: Option<String>| {
            if z != Zero::default() {
                out.fixed.push((p.refdes.clone(), z));
            }
            if let Some(d) = doubt {
                out.look.push((p.refdes.clone(), d));
            }
        };
        if let Some(z) = told(p) {
            give(z, None);
            continue;
        }
        if plain(p) {
            continue;
        }
        let Some(code) = crate::fab::part_number(p).and_then(|c| part_code(c).ok()) else {
            give(Zero::default(), Some("no LCSC number to tell its angle by".into()));
            continue;
        };
        if p.back {
            give(Zero::default(), Some("on the back: left at KiCad's angle".into()));
            continue;
        }
        if let Some(z) = seen(&code) {
            let other = kept(&code).and_then(|j| lay(p, &library_pads(&j), library_body(&j)).ok()).filter(|l| (l.0.x - z.x).hypot(l.0.y - z.y) > MOVED);
            give(z, other.map(|l| format!("JLCPCB's library has its origin {},{} mm off, though it looked right in the preview", crate::sexpr::fmt_num(l.0.x), crate::sexpr::fmt_num(l.0.y))));
            continue;
        }
        let pads = by_code.entry(code.clone()).or_insert_with(|| {
            if kept(&code).is_none() {
                if let Some(e) = &silent {
                    return Err(e.clone());
                }
                if asked {
                    std::thread::sleep(Duration::from_secs_f64(INTERVAL));
                }
                asked = true;
            }
            match component(&code) {
                Ok(j) => Ok((library_pads(&j), library_body(&j))),
                Err(_) => {
                    let e = "LCSC's library did not answer: make the files again later".to_string();
                    silent = Some(e.clone());
                    Err(e)
                }
            }
        });
        match pads {
            Ok((v, _)) if v.is_empty() => give(Zero::default(), Some("JLCPCB's library shows no footprint for it".into())),
            Ok((v, body)) => match lay(p, v, *body) {
                Ok((z, doubt)) => give(z, doubt),
                Err(e) => give(Zero::default(), Some(e)),
            },
            Err(e) => give(Zero::default(), Some(e.clone())),
        }
    }
    out.fixed.sort_by_key(|x| crate::fab::ref_key(&x.0));
    out.look.sort_by_key(|x| crate::fab::ref_key(&x.0));
    out
}

/// The parts of a board that go on JLCPCB's placement list and their zeros there.
pub fn of_board(board: &Board) -> Zeros {
    zeros(&crate::fab::placed(board).collect::<Vec<_>>())
}
