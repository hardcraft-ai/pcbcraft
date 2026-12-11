// SPDX-License-Identifier: Apache-2.0
//! A sheet put back on its grid. A part dragged by hand in KiCad may come to rest off the grid,
//! and what is drawn to it after that is off it too: wires that look joined and are a quarter of
//! a millimetre apart come of this. Every part is moved so that its pins stand on the grid, and
//! the ends and corners of wires, the junctions, the labels and the no-connect flags go to the
//! grid point nearest them, those at a pin with the pin. Each thing moves less than half a grid
//! step. The circuit is compared before and after: when it would not be the same (two points
//! less than a step apart that are not joined would come to stand on one), nothing is written.

use super::*;

/// One thing that stood off the grid.
pub struct Off {
    /// What it is: `part R13`, `wire end`, `label TDT_R_GO`, `junction`, `no-connect`, `sheet X`.
    pub what: String,
    pub from: P,
    pub to: P,
}

pub struct GridDone {
    pub grid: f64,
    /// What was off the grid, with where it goes.
    pub moved: Vec<Off>,
    /// What stays off it, and why.
    pub left: Vec<String>,
}

fn round4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

/// Moves the place (`at x y …`) of an item.
fn move_at(it: &mut Sx, to: &dyn Fn(P) -> P) {
    let Some(a) = it.child_mut("at") else { return };
    let q = to((num(a, 1), num(a, 2)));
    if let Some(v) = a.items_mut() {
        if v.len() >= 3 {
            v[1] = Sx::num(q.0);
            v[2] = Sx::num(q.1);
        }
    }
}

/// Everything on a sheet that joins something, put on the grid (the style's, or `grid` mm).
/// Written unless `write` is false.
pub fn to_grid(file: &Path, sheet: Option<&str>, grid: Option<f64>, write: bool) -> Result<GridDone, String> {
    let mut doc = open(file, sheet)?;
    let before = doc.sch.clone();
    let g = grid.unwrap_or(doc.style.grid);
    if g.is_nan() || g <= 0.0 {
        return Err("--grid: a step in mm, more than 0".into());
    }
    let sn = |v: f64| round4((v / g).round() * g);
    let on = |p: P| (p.0 - sn(p.0)).abs() < 0.005 && (p.1 - sn(p.1)).abs() < 0.005;
    let mut done = GridDone { grid: g, moved: Vec::new(), left: Vec::new() };

    // Parts first: each by the one step that puts its pins on the grid. Where a point with a pin
    // at it goes is the pin's to say, so that what is drawn to the pin stays on it.
    let mut pins: HashMap<(i64, i64), P> = HashMap::new();
    let mut steps: Vec<(usize, P)> = Vec::new();
    for p in doc.placed() {
        let at = (p.place.x, p.place.y);
        let ends: Vec<P> = if p.pins.is_empty() { vec![at] } else { p.pins.iter().map(|q| (q.x, q.y)).collect() };
        // The step most of its pins ask for: all of them, unless the symbol's own pins are not a
        // grid apart.
        let mut asked: Vec<(P, usize)> = Vec::new();
        for e in &ends {
            let d = (sn(e.0) - e.0, sn(e.1) - e.1);
            match asked.iter_mut().find(|(a, _)| (a.0 - d.0).abs() < 0.005 && (a.1 - d.1).abs() < 0.005) {
                Some(a) => a.1 += 1,
                None => asked.push((d, 1)),
            }
        }
        asked.sort_by_key(|a| std::cmp::Reverse(a.1));
        let d = asked[0].0;
        let moves = d.0.abs() >= 0.005 || d.1.abs() >= 0.005;
        if asked.len() > 1 {
            let odd: Vec<&str> = p.pins.iter().filter(|q| !on((q.x + d.0, q.y + d.1))).map(|q| q.number.as_str()).collect();
            done.left.push(format!("{}: pin(s) {} cannot stand on the grid with its other pins: the symbol's pins are not a grid apart", p.reference, odd.join(", ")));
        }
        for e in &ends {
            pins.entry(k(e.0, e.1)).or_insert((round4(e.0 + d.0), round4(e.1 + d.1)));
        }
        if moves {
            let what = if p.power { format!("supply {} ({})", p.value, p.reference) } else { format!("part {}", p.reference) };
            done.moved.push(Off { what, from: at, to: (round4(at.0 + d.0), round4(at.1 + d.1)) });
            steps.push((p.item, d));
        }
    }
    // A sheet's box by its corner, its pins with it.
    let mut boxes: Vec<(usize, P)> = Vec::new();
    for (i, it) in doc.items().iter().enumerate().filter(|(_, it)| it.head() == "sheet") {
        let (x, y, _) = at3(it);
        let d = (sn(x) - x, sn(y) - y);
        for pin in it.children("pin") {
            let (px, py, _) = at3(pin);
            pins.entry(k(px, py)).or_insert((round4(px + d.0), round4(py + d.1)));
            if !on((px + d.0, py + d.1)) {
                done.left.push(format!("sheet pin {} at ({}, {}): off the grid on the edge of its box, move it in KiCad", pin.text(1).unwrap_or(""), fmt(px), fmt(py)));
            }
        }
        if d.0.abs() >= 0.005 || d.1.abs() >= 0.005 {
            let name = it.children("property").find(|p| matches!(p.prop_name(), Some("Sheetname" | "Sheet name"))).and_then(|p| p.prop_value()).unwrap_or("").to_string();
            done.moved.push(Off { what: format!("sheet {name}"), from: (x, y), to: (sn(x), sn(y)) });
            boxes.push((i, d));
        }
    }
    let to = |p: P| -> P { pins.get(&k(p.0, p.1)).copied().unwrap_or((sn(p.0), sn(p.1))) };

    // The rest, each point once: where wires end and turn, junctions, labels, flags.
    let mut told: HashSet<(i64, i64)> = pins.keys().copied().collect();
    for it in doc.items() {
        if !matches!(it.head(), "junction" | "no_connect" | "label" | "global_label" | "hierarchical_label") {
            continue;
        }
        let (x, y, _) = at3(it);
        if !on((x, y)) && (told.insert(k(x, y)) || it.head().ends_with("label")) {
            let what = match it.head() {
                "junction" => "junction".to_string(),
                "no_connect" => "no-connect".to_string(),
                _ => format!("label {}", it.text(1).unwrap_or("")),
            };
            done.moved.push(Off { what, from: (x, y), to: to((x, y)) });
        }
    }
    let mut crooked = 0;
    for it in doc.items().iter().filter(|it| matches!(it.head(), "wire" | "bus")) {
        let ends = wire_pts(it);
        for e in &ends {
            if !on(*e) && told.insert(k(e.0, e.1)) {
                done.moved.push(Off { what: format!("{} end", it.head()), from: *e, to: to(*e) });
            }
        }
        // A wire square to the page stays so; one that was not is said, not straightened.
        for s in ends.windows(2) {
            let (a, b) = (to(s[0]), to(s[1]));
            if (a.0 - b.0).abs() > 0.005 && (a.1 - b.1).abs() > 0.005 {
                crooked += 1;
                if crooked <= 8 {
                    done.left.push(format!("wire from ({}, {}) to ({}, {}): not square to the page", fmt(a.0), fmt(a.1), fmt(b.0), fmt(b.1)));
                }
            }
        }
    }
    if done.moved.is_empty() || !write {
        // On the grid already: the dots a join lacks are still put in.
        if write {
            let dots = doc.dots_missing();
            if !dots.is_empty() {
                doc.save()?;
                done.moved.extend(dots.into_iter().map(|p| Off { what: "dot at a join of three lines".into(), from: p, to: p }));
            }
        }
        return Ok(done);
    }

    // Two points that are not one, coming to stand on one: said if the circuit then differs.
    let mut lands: HashMap<(i64, i64), Vec<P>> = HashMap::new();
    for key in doc.points().keys() {
        let p = (key.0 as f64 / 100.0, key.1 as f64 / 100.0);
        let q = to(p);
        lands.entry(k(q.0, q.1)).or_default().push(p);
    }
    let mut meet: Vec<String> = Vec::new();
    for (at, from) in lands.iter_mut().filter(|(_, from)| from.len() > 1) {
        from.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        meet.push(format!("{} would stand on one point, ({}, {})", from.iter().map(|p| format!("({}, {})", fmt(p.0), fmt(p.1))).collect::<Vec<_>>().join(" and "), fmt(at.0 as f64 / 100.0), fmt(at.1 as f64 / 100.0)));
    }
    meet.sort();

    let v = doc.root.items_mut().unwrap();
    let mut gone: Vec<usize> = Vec::new();
    for (i, it) in v.iter_mut().enumerate() {
        match it.head() {
            "symbol" | "sheet" => {
                let Some(d) = steps.iter().chain(boxes.iter()).find(|(n, _)| *n == i).map(|(_, d)| *d) else { continue };
                let by = |p: P| (round4(p.0 + d.0), round4(p.1 + d.1));
                move_at(it, &by);
                // Its texts and, on a sheet, its pins go with it.
                if let Some(cs) = it.items_mut() {
                    for c in cs.iter_mut().filter(|c| matches!(c.head(), "property" | "pin")) {
                        move_at(c, &by);
                    }
                }
            }
            "wire" | "bus" => {
                if let Some(ends) = it.child_mut("pts").and_then(|c| c.items_mut()) {
                    for xy in ends.iter_mut().filter(|c| c.head() == "xy") {
                        let q = to((num(xy, 1), num(xy, 2)));
                        *xy = Sx::list("xy", vec![Sx::num(q.0), Sx::num(q.1)]);
                    }
                }
                // A wire shorter than half a step is a point now: it goes.
                let ends = wire_pts(it);
                if ends.len() == 2 && k(ends[0].0, ends[0].1) == k(ends[1].0, ends[1].1) {
                    gone.push(i);
                }
            }
            "junction" | "no_connect" => move_at(it, &to),
            "label" | "global_label" | "hierarchical_label" => {
                let (x, y, _) = at3(it);
                let q = to((x, y));
                let by = |p: P| (round4(p.0 + q.0 - x), round4(p.1 + q.1 - y));
                move_at(it, &by);
                if let Some(cs) = it.items_mut() {
                    for c in cs.iter_mut().filter(|c| c.head() == "property") {
                        move_at(c, &by);
                    }
                }
            }
            _ => {}
        }
    }
    for i in gone.into_iter().rev() {
        v.remove(i);
    }
    doc.save_same(&before).map_err(|e| if meet.is_empty() { e } else { format!("{e}. Points less than a grid step apart: {}", meet.join("; ")) })?;
    Ok(done)
}

/// The files `to_grid` is to go through when no sheet is named: the file itself and every
/// sheet below it, each file once however often it is used, with the sheet's name from the top.
pub fn sheet_files(file: &Path) -> Result<Vec<(String, std::path::PathBuf)>, String> {
    let s = crate::schematic::load(file, false)?;
    let mut files: Vec<(String, std::path::PathBuf)> = Vec::new();
    for sh in &s.sheets {
        if !files.iter().any(|(_, f)| *f == sh.file) {
            files.push((sh.names.join("/"), sh.file.clone()));
        }
    }
    if files.is_empty() {
        files.push((String::new(), file.to_path_buf()));
    }
    Ok(files)
}
