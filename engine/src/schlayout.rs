// SPDX-License-Identifier: Apache-2.0
//! A sheet's page put in order, the mechanical part of laying it out: the hierarchical labels
//! moved out to the left and right edges of the drawing with a wire from where they stood, the
//! smallest paper the drawing fits, and the drawing moved to the middle of it. Where the parts
//! stand is not changed: that is the designer's judgement.

use super::*;

pub struct LayoutDone {
    /// The paper before and after.
    pub paper: (String, String),
    /// How far the drawing moved, mm.
    pub moved: (f64, f64),
    /// Hierarchical labels moved to an edge, and those that stayed (no clear wire).
    pub ports: Vec<String>,
    pub stayed: Vec<String>,
    /// Parts and symbols standing far from all the others: they keep the paper big.
    pub apart: Vec<String>,
}

/// Landscape papers, smallest first: name, width, height (mm).
const PAPERS: [(&str, f64, f64); 5] = [("A4", 297.0, 210.0), ("A3", 420.0, 297.0), ("A2", 594.0, 420.0), ("A1", 841.0, 594.0), ("A0", 1189.0, 841.0)];
/// From the paper's edge to the drawing, and the strip at the bottom the title block takes.
const MARGIN: f64 = 15.0;
const TITLE: f64 = 35.0;
/// To the nearest of every second line of the style's grid (2.54 mm on the usual one): where
/// ports stand and how far the drawing moves.
fn grid(v: f64, step: f64) -> f64 {
    (v / step).round() * step
}

fn grow(b: &mut [f64; 4], r: [f64; 4]) {
    b[0] = b[0].min(r[0]);
    b[1] = b[1].min(r[1]);
    b[2] = b[2].max(r[2]);
    b[3] = b[3].max(r[3]);
}

/// Everything top-level that is not drawn on the page.
pub(super) const NOT_DRAWN: [&str; 11] = ["version", "generator", "generator_version", "uuid", "paper", "title_block", "lib_symbols", "sheet_instances", "symbol_instances", "embedded_fonts", "bus_alias"];

/// Which paper a drawing of this size fits, as an index into the papers from A4 up.
pub(super) fn paper_for(size: (f64, f64)) -> usize {
    PAPERS.iter().position(|x| size.0 <= x.1 - 2.0 * MARGIN && size.1 <= x.2 - 2.0 * MARGIN - TITLE).unwrap_or(PAPERS.len())
}

pub(super) fn shift(it: &mut Sx, dx: f64, dy: f64) {
    let head = it.head().to_string();
    let xy = (it.f64(1), it.f64(2));
    let Some(v) = it.items_mut() else { return };
    if matches!(head.as_str(), "at" | "xy" | "start" | "end" | "center" | "mid") {
        if let (Some(x), Some(y)) = xy {
            v[1] = Sx::num(x + dx);
            v[2] = Sx::num(y + dy);
        }
        return;
    }
    for c in v.iter_mut().skip(1) {
        shift(c, dx, dy);
    }
}

impl Doc {
    /// The box the drawing takes, roughly: parts with their fields, wires, labels with their
    /// text, sheet boxes, texts and lines. Hierarchical labels are left out with `ports`.
    fn extent(&self, ports: bool, wires: bool) -> Option<[f64; 4]> {
        let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for p in self.placed() {
            grow(&mut b, p.bbox);
        }
        for it in self.items() {
            match it.head() {
                "symbol" => {
                    for f in it.children("property") {
                        let hidden = f.child("hide").is_some_and(|h| h.text(1) != Some("no")) || f.child("effects").is_some_and(|e| e.flag("hide") || e.child("hide").is_some_and(|h| h.text(1) != Some("no")));
                        let text = f.text(2).unwrap_or("");
                        if hidden || text.is_empty() {
                            continue;
                        }
                        let (x, y, _) = at3(f);
                        let w = label_len(text) / 2.0;
                        grow(&mut b, [x - w, y - 1.0, x + w, y + 1.0]);
                    }
                }
                "wire" | "bus" | "junction" if !wires => {}
                "wire" | "bus" | "polyline" => {
                    for (x, y) in wire_pts(it) {
                        grow(&mut b, [x, y, x, y]);
                    }
                }
                "label" | "global_label" => grow(&mut b, rewire::label_box(it)),
                "hierarchical_label" if ports => grow(&mut b, rewire::label_box(it)),
                "junction" | "no_connect" => {
                    let (x, y, _) = at3(it);
                    grow(&mut b, [x, y, x, y]);
                }
                "text" => {
                    let (x, y, _) = at3(it);
                    grow(&mut b, [x, y - 1.0, x + label_len(it.text(1).unwrap_or("")), y + 1.0]);
                }
                "sheet" | "text_box" => {
                    let (x, y, _) = at3(it);
                    let s = it.child("size").map(|s| (num(s, 1), num(s, 2))).unwrap_or((0.0, 0.0));
                    grow(&mut b, [x, y - 2.0, x + s.0, y + s.1 + 2.0]);
                }
                "rectangle" => {
                    for c in ["start", "end"] {
                        if let Some(p) = it.child(c) {
                            let (x, y) = (num(p, 1), num(p, 2));
                            grow(&mut b, [x, y, x, y]);
                        }
                    }
                }
                _ => {}
            }
        }
        b[0].is_finite().then_some(b)
    }

    /// Parts and symbols (supplies and flags too) more than `far` mm from every other one, by
    /// their boxes, with where they stand; positions as they will be after the move.
    fn apart(&self, far: f64) -> Vec<String> {
        let placed = self.placed();
        let gap = |a: &[f64; 4], b: &[f64; 4]| (b[0] - a[2]).max(a[0] - b[2]).max(0.0) + (b[1] - a[3]).max(a[1] - b[3]).max(0.0);
        placed
            .iter()
            .filter(|p| placed.len() > 2 && placed.iter().filter(|o| o.item != p.item).all(|o| gap(&p.bbox, &o.bbox) > far))
            .map(|p| format!("{} ({}) stands apart at ({}, {}): move it to its net's other parts (set {} --by DX,DY) and the paper may get smaller", p.reference, p.value, fmt((p.bbox[0] + p.bbox[2]) / 2.0), fmt((p.bbox[1] + p.bbox[3]) / 2.0), p.reference))
            .collect()
    }

    fn paper_name(&self) -> String {
        self.items().iter().find(|x| x.head() == "paper").and_then(|p| p.text(1)).unwrap_or("A4").to_string()
    }

    /// Each hierarchical label not at an edge goes to the nearer one, at its own height when a
    /// wire fits straight, else a step or a few up or down; it stays where it was when no wire
    /// of `max` or less reaches.
    fn ports_to_edges(&mut self, max: f64) -> (Vec<String>, Vec<String>) {
        let (mut moved, mut stayed) = (Vec::new(), Vec::new());
        let step = 2.0 * self.style.grid;
        let Some(b) = self.extent(false, true) else { return (moved, stayed) };
        let Some(parts) = self.extent(false, false) else { return (moved, stayed) };
        let cx = (b[0] + b[2]) / 2.0;
        // A port is at an edge when it stands out of the parts and texts (wires reach it); new
        // ports join the column of those there, or go three steps out of everything.
        let all: Vec<P> = self.items().iter().filter(|it| it.head() == "hierarchical_label").map(|it| (at3(it).0, at3(it).1)).collect();
        let xl = all.iter().map(|p| p.0).filter(|x| *x < parts[0] - 1.0).fold(f64::INFINITY, f64::min);
        let xl = if xl.is_finite() { xl } else { grid(b[0] - 3.0 * step, step) };
        let xr = all.iter().map(|p| p.0).filter(|x| *x > parts[2] + 1.0).fold(f64::NEG_INFINITY, f64::max);
        let xr = if xr.is_finite() { xr } else { grid(b[2] + 3.0 * step, step) };
        let ports: Vec<(usize, String, P)> = self
            .items()
            .iter()
            .enumerate()
            .filter(|(_, it)| it.head() == "hierarchical_label")
            .map(|(i, it)| {
                let (x, y, _) = at3(it);
                (i, it.text(1).unwrap_or("").to_string(), (x, y))
            })
            .collect();
        let mut taken: Vec<P> = Vec::new();
        // The edge port each name has got: a second label of the name joins it by a wire and goes.
        let mut port_of: HashMap<String, P> = HashMap::new();
        let mut drop: Vec<usize> = Vec::new();
        for (_, name, p) in ports {
            if p.0 <= xl + 0.01 || p.0 >= xr - 0.01 {
                taken.push(p);
                port_of.entry(name).or_insert(p);
            }
        }
        let ports: Vec<(usize, String, P)> = self
            .items()
            .iter()
            .enumerate()
            .filter(|(_, it)| it.head() == "hierarchical_label")
            .map(|(i, it)| {
                let (x, y, _) = at3(it);
                (i, it.text(1).unwrap_or("").to_string(), (x, y))
            })
            .filter(|(_, _, p)| p.0 > xl + 0.01 && p.0 < xr - 0.01)
            .collect();
        for (i, name, p) in ports {
            if let Some(&e) = port_of.get(&name) {
                // Out of the way while the wire looks for its way, so that its text is no obstacle.
                let old = self.items()[i].clone();
                self.root.items_mut().unwrap()[i] = Sx::list("hierarchical_label_moving", vec![]);
                let (_, joined, _) = self.join_points(&[e], vec![p], max);
                if joined.is_empty() {
                    self.root.items_mut().unwrap()[i] = old;
                    stayed.push(format!("{name}: no clear wire to its port at the edge, stays by its pin"));
                } else {
                    drop.push(i);
                    moved.push(format!("{name} joined to its port at the edge"));
                }
                continue;
            }
            // The side the label faces first (its text runs that way from the pin), then the other.
            let left = (xl, (-1.0, 0.0));
            let right = (xr, (1.0, 0.0));
            let angle = at3(&self.items()[i]).2.round() as i64;
            let sides = match angle {
                180 => [left, right],
                0 => [right, left],
                _ if p.0 < cx => [left, right],
                _ => [right, left],
            };
            let old = self.items()[i].clone();
            let shape = old.child("shape").and_then(|s| s.text(1)).unwrap_or("passive").to_string();
            let uuid = old.child("uuid").cloned().unwrap_or_else(|| self.uuid());
            let mut done = false;
            'sides: for (ex, d) in sides {
                for n in [0.0, 1.0, -1.0, 2.0, -2.0, 3.0, -3.0, 4.0, -4.0] {
                    let e = (ex, p.1 + n * step);
                    // Not near another port, not on anything, not on a wire's middle.
                    if taken.iter().any(|t| (t.0 - e.0).abs() < 0.01 && (t.1 - e.1).abs() < 2.0 * step - 0.01)
                        || self.points().contains_key(&k(e.0, e.1))
                        || self.wire_segs().iter().any(|(a, b)| on_segment(e, *a, *b))
                    {
                        continue;
                    }
                    self.root.items_mut().unwrap()[i] = sheet::hier_label(&name, &shape, e, d, uuid.clone());
                    let (_, joined, _) = self.join_points(&[e], vec![p], max);
                    if !joined.is_empty() {
                        taken.push(e);
                        port_of.insert(name.clone(), e);
                        moved.push(format!("{name} to the {} edge", if d.0 < 0.0 { "left" } else { "right" }));
                        done = true;
                        break 'sides;
                    }
                    self.root.items_mut().unwrap()[i] = old.clone();
                }
            }
            if !done {
                stayed.push(format!("{name}: no clear wire to an edge, stays by its pin"));
            }
        }
        drop.sort();
        let v = self.root.items_mut().unwrap();
        for i in drop.into_iter().rev() {
            v.remove(i);
        }
        (moved, stayed)
    }
}

/// Lays out one sheet's page: `paper` names the paper (the smallest that fits without),
/// `edges` moves the hierarchical labels to the edges first, by wires of `max` mm or less.
/// Written unless `write` is false.
pub fn layout(file: &Path, sheet: Option<&str>, paper: Option<&str>, edges: bool, max: f64, write: bool) -> Result<LayoutDone, String> {
    let mut doc = open(file, sheet)?;
    let before = doc.sch.clone();
    let was = doc.paper_name();
    let (ports, stayed) = if edges { doc.ports_to_edges(max) } else { (Vec::new(), Vec::new()) };
    let b = doc.extent(true, true).ok_or("the sheet is empty")?;
    let (w, h) = (b[2] - b[0], b[3] - b[1]);
    let fits = |pw: f64, ph: f64| w <= pw - 2.0 * MARGIN && h <= ph - 2.0 * MARGIN - TITLE;
    let (name, pw, ph) = match paper {
        Some(p) => *PAPERS.iter().find(|x| x.0 == p).ok_or_else(|| format!("{p}: paper is one of {}", PAPERS.map(|x| x.0).join(", ")))?,
        None => *PAPERS.iter().find(|x| fits(x.1, x.2)).unwrap_or(&PAPERS[4]),
    };
    if !fits(pw, ph) {
        return Err(format!("the drawing is {} × {} mm and does not fit {name}: a bigger paper, or the sheet split", fmt(w), fmt(h)));
    }
    let step = 2.0 * doc.style.grid;
    let dx = grid(MARGIN + (pw - 2.0 * MARGIN - w) / 2.0 - b[0], step);
    let dy = grid(MARGIN + (ph - 2.0 * MARGIN - TITLE - h) / 2.0 - b[1], step);
    {
        let v = doc.root.items_mut().ok_or("the sheet is empty")?;
        if dx != 0.0 || dy != 0.0 {
            for it in v.iter_mut().skip(1) {
                if !NOT_DRAWN.contains(&it.head()) {
                    shift(it, dx, dy);
                }
            }
        }
        let p = Sx::list("paper", vec![Sx::str(name)]);
        match v.iter_mut().find(|x| x.head() == "paper") {
            Some(x) => *x = p,
            None => v.insert(4.min(v.len()), p),
        }
    }
    let apart = doc.apart(38.1);
    let done = LayoutDone { paper: (was, name.to_string()), moved: (dx, dy), ports, stayed, apart };
    if write {
        doc.save_same(&before)?;
    }
    Ok(done)
}
