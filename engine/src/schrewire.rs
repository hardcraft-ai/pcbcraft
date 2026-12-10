// SPDX-License-Identifier: Apache-2.0
//! Labels of one sheet drawn again as wires: where two local labels of a net on the same sheet
//! can be joined by a wire that runs clear of parts, other wires and labels, and is not too
//! long, the wire is drawn and the label it stands for goes. One label of each net stays, so that
//! the net keeps its name; hierarchical and global labels stay, they join sheets. The circuit is
//! compared before and after, names too.

use super::*;
use std::collections::BTreeMap;

pub struct RewireDone {
    /// Net, the wires drawn and the labels taken away.
    pub nets: Vec<(String, usize, usize)>,
    /// Nets whose labels stay, and why.
    pub left: Vec<String>,
}

/// The box a label's text takes on the page, roughly: what a wire should not cross.
fn label_box(it: &Sx) -> [f64; 4] {
    let (x, y, a) = at3(it);
    let w = label_len(it.text(1).unwrap_or("")) + if it.head() == "label" { 0.0 } else { 2.5 };
    match a as i64 {
        0 => [x + 0.3, y - 1.5, x + w, y + 0.6],
        180 => [x - w, y - 1.5, x - 0.3, y + 0.6],
        90 => [x - 1.5, y - w, x + 0.6, y - 0.3],
        _ => [x - 0.6, y + 0.3, x + 1.5, y + w],
    }
}

/// The labels of one sheet made wires where they fit: `only` names the nets to do (all without),
/// `max` the longest wire in mm. Written unless `write` is false.
pub fn rewire(file: &Path, sheet: Option<&str>, only: &[String], max: f64, write: bool) -> Result<RewireDone, String> {
    let mut doc = open(file, sheet)?;
    let before = doc.sch.clone();
    let mut done = RewireDone { nets: Vec::new(), left: Vec::new() };

    // Local labels by their text, with their points.
    let mut by_name: BTreeMap<String, Vec<(f64, f64)>> = BTreeMap::new();
    for it in doc.items().iter().filter(|it| it.head() == "label") {
        let (x, y, _) = at3(it);
        by_name.entry(it.text(1).unwrap_or("").to_string()).or_default().push((x, y));
    }
    let mut gone: Vec<(String, (f64, f64))> = Vec::new();
    for (name, mut at) in by_name {
        if at.len() < 2 || (!only.is_empty() && !only.contains(&name)) {
            continue;
        }
        // From the label with the most around it: the one that keeps the name.
        at.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut ends = vec![at.remove(0)];
        let (mut drawn, mut taken) = (0, 0);
        let mut missed = 0;
        let mut mine: Vec<Seg> = Vec::new();
        while !at.is_empty() {
            let d = |p: &(f64, f64)| ends.iter().map(|e| (p.0 - e.0).abs() + (p.1 - e.1).abs()).fold(f64::INFINITY, f64::min);
            let (pos, _) = at.iter().enumerate().min_by(|a, b| d(a.1).total_cmp(&d(b.1))).unwrap();
            let e = at.remove(pos);
            let pts = doc.points();
            let mut obstacles: Vec<[f64; 4]> = doc.placed().iter().map(|x| [x.bbox[0] + 0.3, x.bbox[1] + 0.3, x.bbox[2] - 0.3, x.bbox[3] - 0.3]).collect();
            for it in doc.items() {
                match it.head() {
                    "sheet" => {
                        let (x, y, _) = at3(it);
                        let s = it.child("size").map(|s| (num(s, 1), num(s, 2))).unwrap_or((0.0, 0.0));
                        obstacles.push([x + 0.3, y + 0.3, x + s.0 - 0.3, y + s.1 - 0.3]);
                    }
                    "label" | "global_label" | "hierarchical_label" => {
                        let (x, y, _) = at3(it);
                        // The labels at the two ends are what is joined; others are in the way.
                        if !((k(x, y) == k(e.0, e.1)) || ends.iter().any(|t| k(x, y) == k(t.0, t.1))) {
                            obstacles.push(label_box(it));
                        }
                    }
                    _ => {}
                }
            }
            let wires: Vec<Seg> = doc.items().iter().filter(|it| it.head() == "wire").filter_map(|it| {
                let p = wire_pts(it);
                (p.len() == 2).then(|| (p[0], p[1]))
            }).collect();
            // Where it may end: a label of the net already joined, or straight across from it on
            // a wire drawn for the net (a T, with a dot).
            let mut targets = ends.clone();
            for (a, b) in &mine {
                let t = if (a.1 - b.1).abs() < 0.01 { (e.0, a.1) } else { (a.0, e.1) };
                if on_segment(t, *a, *b) && !targets.iter().any(|x| k(x.0, x.1) == k(t.0, t.1)) && k(t.0, t.1) != k(e.0, e.1) {
                    targets.push(t);
                }
            }
            let mut best: Option<(f64, Vec<P>, P)> = None;
            for t in &targets {
                for path in candidates(e, *t) {
                    let len: f64 = path.windows(2).map(|w| (w[0].0 - w[1].0).abs() + (w[0].1 - w[1].1).abs()).sum();
                    if len > max || !path_clear(&path, &obstacles, &pts, &wires, e, *t, &targets) {
                        continue;
                    }
                    let cost = len + path.len() as f64 * 2.0;
                    if best.as_ref().is_none_or(|b| cost < b.0) {
                        best = Some((cost, path, *t));
                    }
                }
            }
            let Some((_, path, t)) = best else {
                missed += 1;
                continue;
            };
            for w in path.windows(2) {
                if w[0] != w[1] {
                    let s = doc.wire(w[0], w[1]);
                    doc.push(s);
                    mine.push((w[0], w[1]));
                    drawn += 1;
                }
            }
            // Where three wires meet, or a wire ends on another's middle, a dot.
            for p in [e, t] {
                let here = doc.points();
                let ends_here = here.get(&k(p.0, p.1)).map(|v| v.iter().filter(|s| *s == "wire").count()).unwrap_or(0);
                let on_middle = doc.items().iter().filter(|it| it.head() == "wire").map(wire_pts).any(|w| w.len() == 2 && on_segment(p, w[0], w[1]) && k(w[0].0, w[0].1) != k(p.0, p.1) && k(w[1].0, w[1].1) != k(p.0, p.1));
                let dot = here.get(&k(p.0, p.1)).is_some_and(|v| v.iter().any(|s| s == "junction"));
                if (ends_here >= 3 || on_middle) && !dot {
                    let u = doc.uuid();
                    doc.push(Sx::list("junction", vec![Sx::list("at", vec![Sx::num(p.0), Sx::num(p.1)]), Sx::list("diameter", vec![Sx::num(0.0)]), Sx::list("color", vec![Sx::num(0.0), Sx::num(0.0), Sx::num(0.0), Sx::num(0.0)]), u]));
                }
            }
            gone.push((name.clone(), e));
            taken += 1;
            ends.push(e);
        }
        if taken > 0 {
            done.nets.push((name.clone(), drawn, taken));
        }
        if missed > 0 {
            done.left.push(format!("{name}: {missed} label(s) stay, no clear wire of {} mm or less", fmt(max)));
        }
    }
    // The labels the wires stand for now.
    let v = doc.root.items_mut().ok_or("the sheet is empty")?;
    v.retain(|it| {
        if it.head() != "label" {
            return true;
        }
        let (x, y, _) = at3(it);
        let t = it.text(1).unwrap_or("");
        !gone.iter().any(|(n, p)| n == t && k(p.0, p.1) == k(x, y))
    });
    if !write || done.nets.is_empty() {
        return Ok(done);
    }
    let after = doc.save_apart(&before, &[])?;
    let diff = crate::same::compare(&crate::same::of_schematic(&before), &crate::same::of_schematic(&after));
    if !diff.same(true) {
        doc.root = Sx::parse(&doc.base).map_err(|e| e.to_string())?;
        std::fs::write(&doc.file, &doc.base).map_err(|e| e.to_string())?;
        return Err(format!("the circuit would not be the same, so the sheet is as it was: {}", crate::same::lines(&diff, true).join("; ")));
    }
    Ok(done)
}
