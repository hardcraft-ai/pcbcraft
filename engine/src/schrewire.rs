// SPDX-License-Identifier: Apache-2.0
//! Labels of one sheet drawn again as wires: where two local labels of a net on the same sheet
//! can be joined by a wire that runs clear of parts, other wires and labels, and is not too
//! long, the wire is drawn and the label it stands for goes. One label of each net stays, so that
//! the net keeps its name, unless the sheet has a hierarchical label of that name: then the wires
//! run to it and every local label may go. Hierarchical and global labels stay, they join sheets.
//! The circuit is compared before and after, names too.

use super::*;
use std::collections::BTreeMap;

pub struct RewireDone {
    /// Net, the wires drawn and the labels taken away.
    pub nets: Vec<(String, usize, usize)>,
    /// Nets whose labels stay, and why.
    pub left: Vec<String>,
}

/// The box a label's text takes on the page, roughly: what a wire should not cross.
pub(super) fn label_box(it: &Sx) -> [f64; 4] {
    let (x, y, a) = at3(it);
    let w = label_len(it.text(1).unwrap_or("")) + if it.head() == "label" { 0.0 } else { 2.5 };
    match a as i64 {
        0 => [x + 0.3, y - 1.5, x + w, y + 0.6],
        180 => [x - w, y - 1.5, x - 0.3, y + 0.6],
        90 => [x - 1.5, y - w, x + 0.6, y - 0.3],
        _ => [x - 0.6, y + 0.3, x + 1.5, y + w],
    }
}

fn manhattan(a: P, b: P) -> f64 {
    (a.0 - b.0).abs() + (a.1 - b.1).abs()
}

impl Doc {
    /// What a new wire must keep off: parts (a little inside their boxes, so pins can be reached),
    /// sheet boxes, and the labels not standing at one of `free`.
    pub(super) fn wire_obstacles(&self, free: &[P]) -> Vec<[f64; 4]> {
        let mut v: Vec<[f64; 4]> = self.placed().iter().map(|x| [x.bbox[0] + 0.3, x.bbox[1] + 0.3, x.bbox[2] - 0.3, x.bbox[3] - 0.3]).collect();
        for it in self.items() {
            match it.head() {
                "sheet" => {
                    let (x, y, _) = at3(it);
                    let s = it.child("size").map(|s| (num(s, 1), num(s, 2))).unwrap_or((0.0, 0.0));
                    v.push([x + 0.3, y + 0.3, x + s.0 - 0.3, y + s.1 - 0.3]);
                }
                "label" | "global_label" | "hierarchical_label" => {
                    let (x, y, _) = at3(it);
                    if !free.iter().any(|t| k(x, y) == k(t.0, t.1)) {
                        v.push(label_box(it));
                    }
                }
                _ => {}
            }
        }
        v
    }

    pub(super) fn wire_segs(&self) -> Vec<Seg> {
        self.items()
            .iter()
            .filter(|it| it.head() == "wire")
            .filter_map(|it| {
                let p = wire_pts(it);
                (p.len() == 2).then(|| (p[0], p[1]))
            })
            .collect()
    }

    /// A dot where three wires meet or a wire ends on another's middle, unless there is one.
    fn dot_if_needed(&mut self, p: P) {
        let here = self.points();
        let ends_here = here.get(&k(p.0, p.1)).map(|v| v.iter().filter(|s| *s == "wire").count()).unwrap_or(0);
        let on_middle = self.wire_segs().iter().any(|(a, b)| on_segment(p, *a, *b) && k(a.0, a.1) != k(p.0, p.1) && k(b.0, b.1) != k(p.0, p.1));
        let dot = here.get(&k(p.0, p.1)).is_some_and(|v| v.iter().any(|s| s == "junction"));
        if (ends_here >= 3 || on_middle) && !dot {
            let u = self.uuid();
            self.push(Sx::list("junction", vec![Sx::list("at", vec![Sx::num(p.0), Sx::num(p.1)]), Sx::list("diameter", vec![Sx::num(0.0)]), Sx::list("color", vec![Sx::num(0.0), Sx::num(0.0), Sx::num(0.0), Sx::num(0.0)]), u]));
        }
    }

    /// Joins `points` to `starts` by wires, nearest first, each wire no longer than `max`: a point
    /// joined becomes a place later ones may join at, and so does the middle of a wire drawn here
    /// (a T with a dot). Gives the wires drawn, the points joined and the points that were not.
    pub(super) fn join_points(&mut self, starts: &[P], mut points: Vec<P>, max: f64) -> (usize, Vec<P>, Vec<P>) {
        let mut ends: Vec<P> = starts.to_vec();
        let (mut drawn, mut joined, mut missed) = (0, Vec::new(), Vec::new());
        let mut mine: Vec<Seg> = Vec::new();
        while !points.is_empty() {
            let d = |p: &P| ends.iter().map(|e| manhattan(*p, *e)).fold(f64::INFINITY, f64::min);
            let (pos, _) = points.iter().enumerate().min_by(|a, b| d(a.1).total_cmp(&d(b.1))).unwrap();
            let e = points.remove(pos);
            let mut targets = ends.clone();
            for (a, b) in &mine {
                let t = if (a.1 - b.1).abs() < 0.01 { (e.0, a.1) } else { (a.0, e.1) };
                if on_segment(t, *a, *b) && !targets.iter().any(|x| k(x.0, x.1) == k(t.0, t.1)) && k(t.0, t.1) != k(e.0, e.1) {
                    targets.push(t);
                }
            }
            let mut free = targets.clone();
            free.push(e);
            let obstacles = self.wire_obstacles(&free);
            let pts = self.points();
            let wires = self.wire_segs();
            let mut best: Option<(f64, Vec<P>, P)> = None;
            for t in &targets {
                for path in candidates(e, *t) {
                    let len: f64 = path.windows(2).map(|w| manhattan(w[0], w[1])).sum();
                    if len > max || !path_clear(&path, &obstacles, &pts, &wires, e, *t, &targets) {
                        continue;
                    }
                    let cost = len + path.len() as f64 * 2.0;
                    if best.as_ref().is_none_or(|b| cost < b.0) {
                        best = Some((cost, path, *t));
                    }
                }
            }
            if best.is_none() {
                if let Some((path, t)) = maze::maze(e, &targets, &obstacles, &pts, &wires, &targets, max) {
                    best = Some((0.0, path, t));
                }
            }
            let Some((_, path, t)) = best else {
                missed.push(e);
                continue;
            };
            for w in path.windows(2) {
                if w[0] != w[1] {
                    let s = self.wire(w[0], w[1]);
                    self.push(s);
                    mine.push((w[0], w[1]));
                    drawn += 1;
                }
            }
            self.dot_if_needed(e);
            self.dot_if_needed(t);
            joined.push(e);
            ends.push(e);
        }
        (drawn, joined, missed)
    }

    /// Takes away the local labels `name` standing at `at`.
    pub(super) fn drop_labels(&mut self, gone: &[(String, P)]) -> Result<(), String> {
        let v = self.root.items_mut().ok_or("the sheet is empty")?;
        v.retain(|it| {
            if it.head() != "label" {
                return true;
            }
            let (x, y, _) = at3(it);
            let t = it.text(1).unwrap_or("");
            !gone.iter().any(|(n, p)| n == t && k(p.0, p.1) == k(x, y))
        });
        Ok(())
    }

    /// Writes the sheet if its circuit is the same as `before`, names too; puts it back if not.
    pub(super) fn save_same(&mut self, before: &schematic::Schematic) -> Result<(), String> {
        let after = self.save_apart(before, &[])?;
        let diff = crate::same::compare(&crate::same::of_schematic(before), &crate::same::of_schematic(&after));
        if !diff.same(true) {
            self.root = Sx::parse(&self.base).map_err(|e| e.to_string())?;
            std::fs::write(&self.file, &self.base).map_err(|e| e.to_string())?;
            return Err(format!("the circuit would not be the same, so the sheet is as it was: {}", crate::same::lines(&diff, true).join("; ")));
        }
        Ok(())
    }
}

/// The labels of one sheet made wires where they fit: `only` names the nets to do (all without),
/// `max` the longest wire in mm. Written unless `write` is false.
pub fn rewire(file: &Path, sheet: Option<&str>, only: &[String], max: f64, write: bool) -> Result<RewireDone, String> {
    let mut doc = open(file, sheet)?;
    let before = doc.sch.clone();
    let mut done = RewireDone { nets: Vec::new(), left: Vec::new() };

    let mut local: BTreeMap<String, Vec<P>> = BTreeMap::new();
    let mut hier: BTreeMap<String, Vec<P>> = BTreeMap::new();
    for it in doc.items() {
        let to = match it.head() {
            "label" => &mut local,
            "hierarchical_label" => &mut hier,
            _ => continue,
        };
        let (x, y, _) = at3(it);
        to.entry(it.text(1).unwrap_or("").to_string()).or_default().push((x, y));
    }
    let mut gone: Vec<(String, P)> = Vec::new();
    for (name, mut at) in local {
        let starts = hier.get(&name).cloned().unwrap_or_default();
        if at.len() + starts.len() < 2 || (!only.is_empty() && !only.contains(&name)) {
            continue;
        }
        at.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        // With no hierarchical label of the name, the leftmost label keeps it.
        let starts = if starts.is_empty() { vec![at.remove(0)] } else { starts };
        let (drawn, joined, missed) = doc.join_points(&starts, at, max);
        if !joined.is_empty() {
            done.nets.push((name.clone(), drawn, joined.len()));
        }
        if !missed.is_empty() {
            done.left.push(format!("{name}: {} label(s) stay, no clear wire of {} mm or less", missed.len(), fmt(max)));
        }
        gone.extend(joined.into_iter().map(|p| (name.clone(), p)));
    }
    doc.drop_labels(&gone)?;
    if write && !done.nets.is_empty() {
        doc.save_same(&before)?;
    }
    Ok(done)
}
