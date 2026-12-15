// SPDX-License-Identifier: Apache-2.0
//! A drawing read from an SVG file, for printing on a board as a logo.
//!
//! The silkscreen has one colour, so the drawing is taken as one: every filled shape and every
//! stroke is ink. Paths, rectangles, circles, ellipses, lines and polygons are read, with the
//! transforms of the groups they are in. Letters set as text are not: a file's letters must be
//! turned into paths in the program that drew them.

use crate::geom::Pt;
use crate::marks::Logo;
use std::path::Path;

/// The narrowest stroke the print holds, mm.
const MIN_STROKE: f64 = 0.12;

#[derive(Clone, Copy)]
struct State {
    /// x' = m0 x + m2 y + m4, y' = m1 x + m3 y + m5
    m: [f64; 6],
    fill: bool,
    stroke: bool,
    width: f64,
    /// Inside something that is not drawn: definitions, masks.
    hidden: bool,
}

fn compose(p: &[f64; 6], c: &[f64; 6]) -> [f64; 6] {
    [p[0] * c[0] + p[2] * c[1], p[1] * c[0] + p[3] * c[1], p[0] * c[2] + p[2] * c[3], p[1] * c[2] + p[3] * c[3], p[0] * c[4] + p[2] * c[5] + p[4], p[1] * c[4] + p[3] * c[5] + p[5]]
}

fn numbers(s: &str) -> Vec<f64> {
    s.split(|c: char| c.is_whitespace() || c == ',').filter_map(|t| t.trim_end_matches("px").trim_end_matches("mm").parse().ok()).collect()
}

fn transform(s: &str) -> [f64; 6] {
    let mut m = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut rest = s;
    while let Some(open) = rest.find('(') {
        let name = rest[..open].trim().trim_start_matches(',').trim();
        let Some(close) = rest[open..].find(')') else { break };
        let v = numbers(&rest[open + 1..open + close]);
        let g = |i: usize, d: f64| v.get(i).copied().unwrap_or(d);
        let t = match name {
            "translate" => [1.0, 0.0, 0.0, 1.0, g(0, 0.0), g(1, 0.0)],
            "scale" => [g(0, 1.0), 0.0, 0.0, g(1, g(0, 1.0)), 0.0, 0.0],
            "rotate" => {
                let (s, c) = g(0, 0.0).to_radians().sin_cos();
                let (cx, cy) = (g(1, 0.0), g(2, 0.0));
                [c, s, -s, c, cx - c * cx + s * cy, cy - s * cx - c * cy]
            }
            "matrix" if v.len() == 6 => [v[0], v[1], v[2], v[3], v[4], v[5]],
            _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        };
        m = compose(&m, &t);
        rest = &rest[open + close + 1..];
    }
    m
}

/// The attributes of a tag: name and value, quotes taken off.
fn attributes(tag: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let b = tag.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let Some(eq) = tag[i..].find('=') else { break };
        let name = tag[i..i + eq].split_whitespace().last().unwrap_or("").to_string();
        let mut j = i + eq + 1;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= b.len() || (b[j] != b'"' && b[j] != b'\'') {
            break;
        }
        let Some(end) = tag[j + 1..].find(b[j] as char) else { break };
        out.push((name, tag[j + 1..j + 1 + end].to_string()));
        i = j + end + 2;
    }
    out
}

/// A path's `d` as runs of points: each run with whether it is closed.
fn path(d: &str) -> Vec<(Vec<Pt>, bool)> {
    let b = d.as_bytes();
    let mut i = 0;
    // One number; in an arc the two flags are single digits that may stand without a gap.
    let num = |i: &mut usize, flag: bool| -> Option<f64> {
        while *i < b.len() && (b[*i].is_ascii_whitespace() || b[*i] == b',') {
            *i += 1;
        }
        let start = *i;
        if flag {
            if *i < b.len() && (b[*i] == b'0' || b[*i] == b'1') {
                *i += 1;
                return Some((b[start] - b'0') as f64);
            }
            return None;
        }
        if *i < b.len() && (b[*i] == b'-' || b[*i] == b'+') {
            *i += 1;
        }
        let mut dot = false;
        while *i < b.len() {
            match b[*i] {
                b'0'..=b'9' => *i += 1,
                b'.' if !dot => {
                    dot = true;
                    *i += 1;
                }
                b'e' | b'E' if *i + 1 < b.len() && (b[*i + 1].is_ascii_digit() || b[*i + 1] == b'-' || b[*i + 1] == b'+') => *i += 2,
                _ => break,
            }
        }
        d[start..*i].parse().ok()
    };
    let mut runs: Vec<(Vec<Pt>, bool)> = Vec::new();
    let (mut at, mut start, mut ctrl) = (Pt::default(), Pt::default(), None::<Pt>);
    let mut cmd = b' ';
    loop {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b',') {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        if b[i].is_ascii_alphabetic() {
            cmd = b[i];
            i += 1;
            if cmd == b'Z' || cmd == b'z' {
                if let Some(r) = runs.last_mut() {
                    r.1 = true;
                }
                at = start;
                ctrl = None;
                continue;
            }
        }
        let rel = cmd.is_ascii_lowercase();
        let base = if rel { at } else { Pt::default() };
        let pt = |i: &mut usize| -> Option<Pt> { Some(Pt::new(base.x + num(i, false)?, base.y + num(i, false)?)) };
        let before = i;
        let curve = |runs: &mut Vec<(Vec<Pt>, bool)>, p0: Pt, c1: Pt, c2: Pt, p1: Pt| {
            for k in 1..=16 {
                let t = k as f64 / 16.0;
                let u = 1.0 - t;
                let q = p0 * (u * u * u) + c1 * (3.0 * u * u * t) + c2 * (3.0 * u * t * t) + p1 * (t * t * t);
                if let Some(r) = runs.last_mut() {
                    r.0.push(q);
                }
            }
        };
        match cmd.to_ascii_uppercase() {
            b'M' => {
                let Some(p) = pt(&mut i) else { break };
                runs.push((vec![p], false));
                (at, start, ctrl) = (p, p, None);
                // Further pairs after a move are lines.
                cmd = if rel { b'l' } else { b'L' };
            }
            b'L' => {
                let Some(p) = pt(&mut i) else { break };
                if let Some(r) = runs.last_mut() {
                    r.0.push(p);
                }
                (at, ctrl) = (p, None);
            }
            b'H' | b'V' => {
                let Some(v) = num(&mut i, false) else { break };
                let p = if cmd.eq_ignore_ascii_case(&b'H') { Pt::new(if rel { at.x + v } else { v }, at.y) } else { Pt::new(at.x, if rel { at.y + v } else { v }) };
                if let Some(r) = runs.last_mut() {
                    r.0.push(p);
                }
                (at, ctrl) = (p, None);
            }
            b'C' | b'S' => {
                let c1 = if cmd.eq_ignore_ascii_case(&b'C') {
                    let Some(c) = pt(&mut i) else { break };
                    c
                } else {
                    ctrl.map(|c| at * 2.0 - c).unwrap_or(at)
                };
                let (Some(c2), Some(p)) = (pt(&mut i), pt(&mut i)) else { break };
                curve(&mut runs, at, c1, c2, p);
                (at, ctrl) = (p, Some(c2));
            }
            b'Q' | b'T' => {
                let c = if cmd.eq_ignore_ascii_case(&b'Q') {
                    let Some(c) = pt(&mut i) else { break };
                    c
                } else {
                    ctrl.map(|c| at * 2.0 - c).unwrap_or(at)
                };
                let Some(p) = pt(&mut i) else { break };
                curve(&mut runs, at, at + (c - at) * (2.0 / 3.0), p + (c - p) * (2.0 / 3.0), p);
                (at, ctrl) = (p, Some(c));
            }
            b'A' => {
                let (Some(rx), Some(ry), Some(turn), Some(large), Some(sweep)) = (num(&mut i, false), num(&mut i, false), num(&mut i, false), num(&mut i, true), num(&mut i, true)) else { break };
                let Some(p) = pt(&mut i) else { break };
                for q in arc(at, p, rx.abs(), ry.abs(), turn, large != 0.0, sweep != 0.0) {
                    if let Some(r) = runs.last_mut() {
                        r.0.push(q);
                    }
                }
                (at, ctrl) = (p, None);
            }
            _ => break,
        }
        if i == before {
            break;
        }
    }
    runs
}

/// An arc of an ellipse from `a` to `b` as points, the end included and the start not.
fn arc(a: Pt, b: Pt, mut rx: f64, mut ry: f64, turn: f64, large: bool, sweep: bool) -> Vec<Pt> {
    if rx < 1e-12 || ry < 1e-12 || a.dist(b) < 1e-12 {
        return vec![b];
    }
    let (s, c) = turn.to_radians().sin_cos();
    let d = (a - b) * 0.5;
    let (x1, y1) = (c * d.x + s * d.y, -s * d.x + c * d.y);
    let l = x1 * x1 / (rx * rx) + y1 * y1 / (ry * ry);
    if l > 1.0 {
        rx *= l.sqrt();
        ry *= l.sqrt();
    }
    let num = (rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1).max(0.0);
    let k = (num / (rx * rx * y1 * y1 + ry * ry * x1 * x1)).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let (cx1, cy1) = (k * rx * y1 / ry, -k * ry * x1 / rx);
    let mid = (a + b) * 0.5;
    let centre = Pt::new(c * cx1 - s * cy1 + mid.x, s * cx1 + c * cy1 + mid.y);
    let angle = |x: f64, y: f64| y.atan2(x);
    let t0 = angle((x1 - cx1) / rx, (y1 - cy1) / ry);
    let mut dt = angle((-x1 - cx1) / rx, (-y1 - cy1) / ry) - t0;
    if sweep && dt < 0.0 {
        dt += std::f64::consts::TAU;
    }
    if !sweep && dt > 0.0 {
        dt -= std::f64::consts::TAU;
    }
    let n = (dt.abs() / (std::f64::consts::PI / 16.0)).ceil().max(1.0) as usize;
    (1..=n)
        .map(|i| {
            let t = t0 + dt * i as f64 / n as f64;
            let (ex, ey) = (rx * t.cos(), ry * t.sin());
            Pt::new(c * ex - s * ey + centre.x, s * ex + c * ey + centre.y)
        })
        .collect()
}

/// Shapes with holes as pieces without: the board file knows no polygon with a hole in it. The
/// runs are cut into flat bands at every corner's height, and in each band what lies between
/// the first and second edge, the third and fourth … is ink.
fn bands(runs: &[Vec<Pt>]) -> Vec<Vec<Pt>> {
    let mut ys: Vec<f64> = runs.iter().flatten().map(|p| p.y).collect();
    ys.sort_by(|a, b| a.total_cmp(b));
    ys.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let mut edges: Vec<(Pt, Pt)> = Vec::new();
    for r in runs {
        for i in 0..r.len() {
            let (a, b) = (r[i], r[(i + 1) % r.len()]);
            if (a.y - b.y).abs() > 1e-12 {
                edges.push(if a.y < b.y { (a, b) } else { (b, a) });
            }
        }
    }
    let mut out = Vec::new();
    for w in ys.windows(2) {
        let (y0, y1) = (w[0], w[1]);
        let x = |e: &(Pt, Pt), y: f64| e.0.x + (y - e.0.y) / (e.1.y - e.0.y) * (e.1.x - e.0.x);
        let mut cut: Vec<(f64, f64)> = edges.iter().filter(|e| e.0.y <= y0 + 1e-9 && e.1.y >= y1 - 1e-9).map(|e| (x(e, y0), x(e, y1))).collect();
        cut.sort_by(|a, b| (a.0 + a.1).total_cmp(&(b.0 + b.1)));
        for pair in cut.chunks(2) {
            if let [l, r] = pair {
                if (r.0 - l.0) + (r.1 - l.1) > 1e-9 {
                    out.push(vec![Pt::new(l.0, y0), Pt::new(r.0, y0), Pt::new(r.1, y1), Pt::new(l.1, y1)]);
                }
            }
        }
    }
    out
}

/// Read a drawing and make it `width` mm wide.
pub fn logo(file: &Path, width: f64) -> Result<Logo, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    logo_of(&text, &file.display().to_string(), width)
}

/// The same from the text of a drawing; `file` is what it is called when something is wrong.
pub fn logo_of(text: &str, file: &str, width: f64) -> Result<Logo, String> {
    if !text.contains("<svg") {
        return Err(format!("{file} is not an SVG drawing"));
    }
    let mut lines: Vec<(Pt, Pt, f64)> = Vec::new();
    let mut areas: Vec<Vec<Pt>> = Vec::new();
    let mut letters = 0;
    let mut stack = vec![State { m: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], fill: true, stroke: false, width: 1.0, hidden: false }];
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        if let Some(r) = rest.strip_prefix("!--") {
            rest = r.find("-->").map(|e| &r[e + 3..]).unwrap_or("");
            continue;
        }
        let Some(close) = rest.find('>') else { break };
        let tag = &rest[..close];
        rest = &rest[close + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if tag.starts_with('/') {
            if stack.len() > 1 {
                stack.pop();
            }
            continue;
        }
        let single = tag.ends_with('/');
        let tag = tag.trim_end_matches('/');
        let name = tag.split_whitespace().next().unwrap_or("").rsplit(':').next().unwrap_or("");
        let attrs = attributes(tag);
        let mut st = *stack.last().unwrap();
        let mut look = |k: &str, v: &str| match k {
            "fill" => st.fill = v.trim() != "none",
            "stroke" => st.stroke = v.trim() != "none",
            "stroke-width" => st.width = numbers(v).first().copied().unwrap_or(st.width),
            "transform" => st.m = compose(&st.m, &transform(v)),
            "display" if v.trim() == "none" => st.hidden = true,
            _ => {}
        };
        for (k, v) in &attrs {
            if k == "style" {
                for item in v.split(';') {
                    if let Some((k, v)) = item.split_once(':') {
                        look(k.trim(), v);
                    }
                }
            } else {
                look(k, v);
            }
        }
        if matches!(name, "defs" | "clipPath" | "mask" | "pattern" | "symbol" | "metadata") {
            st.hidden = true;
        }
        let get = |k: &str| attrs.iter().find(|a| a.0 == k).map(|a| a.1.as_str());
        let val = |k: &str| get(k).and_then(|v| numbers(v).first().copied()).unwrap_or(0.0);
        let runs: Vec<(Vec<Pt>, bool)> = match name {
            _ if st.hidden => Vec::new(),
            "path" => path(get("d").unwrap_or("")),
            "rect" => {
                let (x, y, w, h) = (val("x"), val("y"), val("width"), val("height"));
                vec![(vec![Pt::new(x, y), Pt::new(x + w, y), Pt::new(x + w, y + h), Pt::new(x, y + h)], true)]
            }
            "circle" | "ellipse" => {
                let (rx, ry) = if name == "circle" { (val("r"), val("r")) } else { (val("rx"), val("ry")) };
                vec![((0..48).map(|i| i as f64 / 48.0 * std::f64::consts::TAU).map(|a| Pt::new(val("cx") + rx * a.cos(), val("cy") + ry * a.sin())).collect(), true)]
            }
            "line" => vec![(vec![Pt::new(val("x1"), val("y1")), Pt::new(val("x2"), val("y2"))], false)],
            "polyline" | "polygon" => {
                let v = numbers(get("points").unwrap_or(""));
                vec![(v.chunks(2).filter(|c| c.len() == 2).map(|c| Pt::new(c[0], c[1])).collect(), name == "polygon")]
            }
            "text" | "tspan" => {
                letters += 1;
                Vec::new()
            }
            _ => Vec::new(),
        };
        let m = st.m;
        let put = |p: Pt| Pt::new(m[0] * p.x + m[2] * p.y + m[4], m[1] * p.x + m[3] * p.y + m[5]);
        let runs: Vec<(Vec<Pt>, bool)> = runs.into_iter().map(|(r, closed)| (r.into_iter().map(put).collect(), closed)).collect();
        if st.fill && name != "line" {
            let solid: Vec<Vec<Pt>> = runs.iter().map(|r| r.0.clone()).filter(|r| r.len() >= 3).collect();
            match solid.len() {
                0 => {}
                1 => areas.extend(solid),
                _ => areas.extend(bands(&solid)),
            }
        }
        if st.stroke {
            let w = st.width * (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
            for (r, closed) in &runs {
                for i in 0..r.len().saturating_sub(1) {
                    lines.push((r[i], r[i + 1], w));
                }
                if *closed && r.len() > 2 {
                    lines.push((r[r.len() - 1], r[0], w));
                }
            }
        }
        if !single {
            stack.push(st);
        }
    }
    if lines.is_empty() && areas.is_empty() {
        return Err(format!(
            "{file}: nothing in it to print{}. A logo is shapes: paths, rectangles, circles, lines",
            if letters > 0 { " but letters set as text, which have to be turned into paths where the file was drawn" } else { "" }
        ));
    }
    // To the size asked for, the top left corner of all the ink at 0,0.
    let (mut lo, mut hi) = (Pt::new(f64::INFINITY, f64::INFINITY), Pt::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
    let mut grow = |p: Pt, r: f64| {
        lo = Pt::new(lo.x.min(p.x - r), lo.y.min(p.y - r));
        hi = Pt::new(hi.x.max(p.x + r), hi.y.max(p.y + r));
    };
    for (a, b, w) in &lines {
        grow(*a, w / 2.0);
        grow(*b, w / 2.0);
    }
    for p in areas.iter().flatten() {
        grow(*p, 0.0);
    }
    if hi.x - lo.x < 1e-9 || width <= 0.0 {
        return Err(format!("{file}: the drawing has no width"));
    }
    let k = width / (hi.x - lo.x);
    let put = |p: Pt| (p - lo) * k;
    let mut notes = Vec::new();
    if letters > 0 {
        notes.push("letters set as text are left out: turn them into paths where the file was drawn".to_string());
    }
    if lines.iter().any(|l| l.2 * k < MIN_STROKE - 1e-9) {
        notes.push(format!("strokes thinner than the print holds were made {MIN_STROKE} mm wide"));
    }
    Ok(Logo { w: width, h: (hi.y - lo.y) * k, lines: lines.iter().map(|(a, b, w)| (put(*a), put(*b), (w * k).max(MIN_STROKE))).collect(), areas: areas.iter().map(|a| a.iter().map(|p| put(*p)).collect()).collect(), notes })
}
