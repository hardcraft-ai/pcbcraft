// SPDX-License-Identifier: Apache-2.0
//! Parts moved off a sheet into a sheet of their own, with their wires: the hierarchy made from a
//! flat drawing. What joins the parts moved to the rest goes through the new sheet's pins, named
//! as KiCad names them: a net that crosses the sheet's edge keeps the name it had above, a net
//! wholly inside gets the sheet's path in front. A supply (a power symbol, a global label) needs
//! no pin: the new sheet gets the same symbol. The circuit is compared before and after, and
//! when it is not the same the files are put back and nothing is kept.

use super::*;
use std::collections::BTreeMap;

pub struct SheetOptions {
    pub name: String,
    /// The new sheet's file, beside the sheet the parts come from; NAME.kicad_sch without.
    pub file: Option<String>,
    /// Where the sheet's box goes on the sheet the parts leave; where they stood without.
    pub at: Option<(f64, f64)>,
}

pub struct SheetDone {
    pub file: PathBuf,
    pub parts: Vec<String>,
    /// The new sheet's pins: name and the shape of its label.
    pub pins: Vec<(String, String)>,
    pub said: Vec<String>,
    /// Nets whose name changed: the name before and after (nets wholly inside get the sheet's path).
    pub renamed: Vec<(String, String)>,
}

/// One thing that joins at points: a pin of a part, a drawn item, a sheet box's pin.
#[derive(Clone, Copy, PartialEq)]
enum Node {
    /// A pin: which placed symbol, which of its pins.
    Pin(usize, usize),
    /// A drawn item by its index among the sheet's items (a power symbol is one).
    Item(usize),
    /// A pin of a sheet box on this sheet: it stays.
    BoxPin,
}

fn find(up: &mut [usize], mut i: usize) -> usize {
    while up[i] != i {
        up[i] = up[up[i]];
        i = up[i];
    }
    i
}

/// A drawn group: what is joined by wires and points alone, without names.
#[derive(Default)]
struct Island {
    picked: Vec<(usize, usize)>,
    /// Pins of parts that stay, hierarchical labels and sheet pins: what keeps the island here.
    stays: bool,
    items: Vec<usize>,
    points: Vec<(f64, f64)>,
}

/// The kind of label a sheet pin gets from the pins inside it.
fn shape_of(kinds: &[&str]) -> &'static str {
    if !kinds.is_empty() && kinds.iter().all(|k| *k == "input") {
        "input"
    } else if !kinds.is_empty() && kinds.iter().all(|k| *k == "output") {
        "output"
    } else if kinds.iter().any(|k| k.starts_with("power") || *k == "passive") {
        "passive"
    } else {
        "bidirectional"
    }
}

/// Paths of a symbol's uses rewritten: the sheet it was on to the sheet it is on now.
fn move_paths(sym: &mut Sx, from: &str, to: &str) {
    let Some(inst) = sym.child_mut("instances") else { return };
    for proj in inst.items_mut().into_iter().flatten().filter(|p| p.head() == "project") {
        for path in proj.items_mut().into_iter().flatten().filter(|p| p.head() == "path") {
            if path.text(1) == Some(from) {
                if let Some(v) = path.items_mut() {
                    v[1] = Sx::str(to);
                }
            }
        }
    }
}

pub(super) fn hier_label(name: &str, shape: &str, e: (f64, f64), d: (f64, f64), uuid: Sx) -> Sx {
    let (angle, just): (f64, &[&str]) = match way(d) {
        "right" => (0.0, &["left"]),
        "left" => (180.0, &["right"]),
        "up" => (90.0, &["left"]),
        _ => (270.0, &["right"]),
    };
    Sx::list("hierarchical_label", vec![Sx::str(name), Sx::list("shape", vec![Sx::atom(shape)]), at(e.0, e.1, angle), Sx::list("fields_autoplaced", vec![Sx::atom("yes")]), effects(just, false), uuid])
}

fn clean(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || "_+-".contains(c) { c } else { '_' }).collect::<String>().trim_matches('_').to_string()
}

/// What the new sheet gets at a pin: a hierarchical label, or the supply's own symbol or label.
enum Mark {
    Hier(String, &'static str),
    Supply(String, String),
}

impl Doc {
    /// A hierarchical label at a pin: on its wire when it has one, else at the end of a stub.
    /// A net that has its hierarchical label already gets a plain label: one port a net.
    fn hier_at(&mut self, q: &PinAt, name: &str, shape: &str, port: bool) -> Result<(), String> {
        let pts = self.points();
        let here = self.at_pin(q, &pts);
        let e = if here.iter().any(|s| s == "wire") {
            (q.x, q.y)
        } else {
            let e = self.stub_end(q, &pts)?;
            let w = self.wire((q.x, q.y), e);
            self.push(w);
            e
        };
        if port {
            let u = self.uuid();
            self.push(hier_label(name, shape, e, q.out, u));
        } else {
            let u = self.uuid();
            let mut l = hier_label(name, shape, e, q.out, u);
            if let Sx::List(v) = &mut l {
                v[0] = Sx::atom("label");
                v.retain(|x| x.head() != "shape");
            }
            self.push(l);
        }
        Ok(())
    }
}

pub fn make_sheet(file: &Path, sheet: Option<&str>, refs: &[String], o: &SheetOptions) -> Result<SheetDone, String> {
    let name = o.name.trim();
    if name.is_empty() || name.contains('/') {
        return Err(format!("{name:?}: a sheet's name is one word without '/'"));
    }
    let mut src = open(file, sheet)?;
    if src.paths.len() != 1 {
        return Err(format!("{} is used {} times: parts are moved out of a sheet used once", src.file.display(), src.paths.len()));
    }
    let here_path = src.paths[0].clone();
    let root_file = src.sch.root.clone();
    let before = crate::same::of_schematic(&src.sch);
    let this = src.sch.sheets.iter().position(|s| s.path == here_path).ok_or("the sheet is not in the schematic")?;
    if src.sch.sheets[this].boxes.iter().any(|b| b.name == name) {
        return Err(format!("{name}: this sheet has a sheet by that name already"));
    }
    let dir = src.file.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf();
    let new_name = o.file.clone().unwrap_or_else(|| format!("{name}.kicad_sch"));
    let new_name = if new_name.ends_with(".kicad_sch") { new_name } else { format!("{new_name}.kicad_sch") };
    let new_file = dir.join(&new_name);
    if new_file.exists() {
        return Err(format!("{} exists already: --file names another", new_file.display()));
    }

    // The parts asked for, every unit of each, all on this sheet.
    let placed = src.placed();
    let mut want: Vec<String> = Vec::new();
    for r in refs {
        let r = src.first_ref(r);
        if !placed.iter().any(|p| p.reference == r && !p.power) {
            return Err(src.missing(&r));
        }
        if !want.contains(&r) {
            want.push(r);
        }
    }
    for (i, sh) in src.sch.sheets.iter().enumerate() {
        if i != this {
            if let Some(y) = sh.symbols.iter().find(|y| want.contains(&y.reference)) {
                return Err(format!("{}: a unit of it is on {} too; move its units onto one sheet first", y.reference, sh.names.join("/")));
            }
        }
    }
    let picked = |p: &Placed| !p.power && want.contains(&p.reference);

    // Everything that joins at points, joined where it meets: wire ends, labels, pins, and what
    // ends on a wire's middle, as the schematic is read.
    let items = src.root.items().to_vec();
    let mut nodes: Vec<(Node, Vec<(f64, f64)>)> = Vec::new();
    for (i, p) in placed.iter().enumerate() {
        if p.power {
            nodes.push((Node::Item(p.item), p.pins.iter().map(|q| (q.x, q.y)).collect()));
        } else {
            for (j, q) in p.pins.iter().enumerate() {
                nodes.push((Node::Pin(i, j), vec![(q.x, q.y)]));
            }
        }
    }
    let mut wires: Vec<(usize, Vec<(f64, f64)>)> = Vec::new();
    for (i, it) in items.iter().enumerate() {
        match it.head() {
            "wire" => {
                wires.push((nodes.len(), wire_pts(it)));
                nodes.push((Node::Item(i), wire_pts(it)));
            }
            "junction" | "label" | "global_label" | "hierarchical_label" | "no_connect" => {
                let (x, y, _) = at3(it);
                nodes.push((Node::Item(i), vec![(x, y)]));
            }
            "sheet" => {
                for p in it.children("pin") {
                    let (x, y, _) = at3(p);
                    nodes.push((Node::BoxPin, vec![(x, y)]));
                }
            }
            _ => {}
        }
    }
    let mut up: Vec<usize> = (0..nodes.len()).collect();
    let mut at_point: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (n, (_, pts)) in nodes.iter().enumerate() {
        for p in pts {
            at_point.entry(k(p.0, p.1)).or_default().push(n);
        }
    }
    for ns in at_point.values() {
        for w in ns.windows(2) {
            let (a, b) = (find(&mut up, w[0]), find(&mut up, w[1]));
            up[a] = b;
        }
    }
    for (wn, pts) in &wires {
        for seg in pts.windows(2) {
            for (key, ns) in &at_point {
                let p = (key.0 as f64 / 100.0, key.1 as f64 / 100.0);
                if on_segment(p, seg[0], seg[1]) {
                    for n in ns {
                        let (a, b) = (find(&mut up, *n), find(&mut up, *wn));
                        up[a] = b;
                    }
                }
            }
        }
    }
    let mut islands: BTreeMap<usize, Island> = BTreeMap::new();
    for (n, (node, _)) in nodes.iter().enumerate() {
        let g = find(&mut up, n);
        let isl = islands.entry(g).or_default();
        isl.points.extend(nodes[n].1.iter().copied());
        match *node {
            Node::Pin(i, j) => {
                if picked(&placed[i]) {
                    isl.picked.push((i, j));
                } else {
                    isl.stays = true;
                }
            }
            Node::Item(i) => {
                if items[i].head() == "hierarchical_label" {
                    isl.stays = true;
                }
                isl.items.push(i);
            }
            Node::BoxPin => isl.stays = true,
        }
    }

    // The nets of the parts moved, as the schematic has them, and which of them cross the edge:
    // a pin anywhere that is not moved, a hierarchical label or a sheet pin on this sheet.
    let sch_now = src.sch.clone();
    let sch = &sch_now;
    let here = &sch.sheets[this];
    let mut net_of: HashMap<(String, String), usize> = HashMap::new();
    for y in here.symbols.iter().filter(|y| !y.power) {
        for q in &y.pins {
            net_of.insert((y.reference.clone(), q.number.clone()), q.net);
        }
    }
    let mut outside: HashSet<usize> = HashSet::new();
    let mut supply: HashMap<usize, (String, String)> = HashMap::new();
    for (i, sh) in sch.sheets.iter().enumerate() {
        for y in &sh.symbols {
            for q in y.pins.iter().filter(|q| q.net != 0) {
                // A power symbol names a net everywhere (a PWR_FLAG only says it is fed).
                if y.power && q.kind == "power_in" {
                    supply.entry(q.net).or_insert_with(|| (y.lib_id.clone(), y.value.clone()));
                } else if y.power {
                } else if !(i == this && want.contains(&y.reference)) {
                    outside.insert(q.net);
                }
            }
        }
        for l in sh.labels.iter().filter(|l| l.net != 0) {
            if l.kind == "global" {
                supply.entry(l.net).or_insert_with(|| (String::new(), l.text.clone()));
            }
            if i == this && l.kind == "hierarchical" {
                outside.insert(l.net);
            }
        }
        if i == this {
            for b in &sh.boxes {
                for p in b.pins.iter().filter(|p| p.3 != 0) {
                    outside.insert(p.3);
                }
            }
        }
    }
    let pin_net = |i: usize, j: usize| net_of.get(&(placed[i].reference.clone(), placed[i].pins[j].number.clone())).copied().unwrap_or(0);
    // The name of a crossing net that is not a supply: a label of it on this sheet, else one made
    // from a moved pin.
    let mut names: HashMap<usize, String> = HashMap::new();
    let mut taken_names: HashSet<String> = sch.nets.iter().map(|n| n.trim_start_matches('/').to_string()).collect();
    for l in here.labels.iter().filter(|l| l.net != 0 && l.kind != "global") {
        names.entry(l.net).or_insert_with(|| l.text.clone());
    }
    let mut kinds: HashMap<usize, Vec<&str>> = HashMap::new();
    for isl in islands.values() {
        for &(i, j) in &isl.picked {
            let n = pin_net(i, j);
            if n == 0 || !outside.contains(&n) || supply.contains_key(&n) {
                continue;
            }
            kinds.entry(n).or_default().push(placed[i].pins[j].kind.as_str());
            if let std::collections::hash_map::Entry::Vacant(e) = names.entry(n) {
                let q = &placed[i].pins[j];
                let pin = if q.name.is_empty() || q.name == "~" { q.number.clone() } else { q.name.clone() };
                let base = clean(&format!("{}_{}", placed[i].reference, pin));
                let mut nm = base.clone();
                let mut c = 2;
                while taken_names.contains(&nm) {
                    nm = format!("{base}_{c}");
                    c += 1;
                }
                taken_names.insert(nm.clone());
                e.insert(nm);
            }
        }
    }

    // What goes, what is added on either side.
    let mut moving: Vec<usize> = placed.iter().filter(|p| picked(p)).map(|p| p.item).collect();
    let mut to_hier: HashSet<usize> = HashSet::new();
    let mut marks: Vec<(String, String, Mark)> = Vec::new();
    let mut root_labels: Vec<(String, P, P)> = Vec::new();
    let mut crossing: BTreeMap<String, &'static str> = BTreeMap::new();
    let mark_for = |n: usize, names: &HashMap<usize, String>, kinds: &HashMap<usize, Vec<&str>>| -> Mark {
        match supply.get(&n) {
            Some((lib, value)) => Mark::Supply(lib.clone(), value.clone()),
            None => Mark::Hier(names[&n].clone(), shape_of(kinds.get(&n).map(|v| v.as_slice()).unwrap_or(&[]))),
        }
    };
    // The net at a point of this sheet, for drawings with no pin of a part on them.
    let mut net_at: HashMap<(i64, i64), usize> = HashMap::new();
    for w in here.wires.iter().filter(|w| w.net != 0) {
        net_at.insert(k(w.a.0, w.a.1), w.net);
        net_at.insert(k(w.b.0, w.b.1), w.net);
    }
    for l in here.labels.iter().filter(|l| l.net != 0) {
        net_at.insert(k(l.x, l.y), l.net);
    }
    for y in &here.symbols {
        for q in y.pins.iter().filter(|q| q.net != 0) {
            net_at.insert(k(q.x, q.y), q.net);
        }
    }
    let moved_nets: HashSet<usize> = islands.values().flat_map(|isl| isl.picked.iter().map(|&(i, j)| pin_net(i, j))).filter(|n| *n != 0 && !outside.contains(n)).collect();
    for isl in islands.values() {
        if isl.picked.is_empty() {
            // A flag or a label left on a net that goes wholly into the new sheet goes with it.
            let net = isl.points.iter().find_map(|p| net_at.get(&k(p.0, p.1)).copied());
            if !isl.stays && net.is_some_and(|n| moved_nets.contains(&n)) {
                moving.extend(isl.items.iter().copied());
            }
            continue;
        }
        let nets: HashSet<usize> = isl.picked.iter().map(|&(i, j)| pin_net(i, j)).filter(|n| *n != 0).collect();
        let cross: Vec<usize> = nets.iter().copied().filter(|n| outside.contains(n)).collect();
        if !isl.stays {
            moving.extend(isl.items.iter().copied());
            for &n in &cross {
                if supply.contains_key(&n) {
                    let has = isl.items.iter().any(|&i| items[i].head() == "global_label" || placed.iter().any(|p| p.power && p.item == i && p.pins.iter().any(|q| q.kind == "power_in")));
                    if !has {
                        let (i, j) = isl.picked[0];
                        marks.push((placed[i].reference.clone(), placed[i].pins[j].number.clone(), mark_for(n, &names, &kinds)));
                    }
                } else {
                    let nm = names[&n].clone();
                    let labelled: Vec<usize> = isl.items.iter().copied().filter(|&i| items[i].head() == "label" && items[i].text(1) == Some(nm.as_str())).collect();
                    if labelled.is_empty() {
                        let (i, j) = isl.picked[0];
                        marks.push((placed[i].reference.clone(), placed[i].pins[j].number.clone(), mark_for(n, &names, &kinds)));
                    }
                    to_hier.extend(labelled);
                    crossing.insert(nm, shape_of(kinds.get(&n).map(|v| v.as_slice()).unwrap_or(&[])));
                }
            }
        } else {
            // Wires stay with the parts that stay; each moved pin gets its net's mark inside.
            for &(i, j) in &isl.picked {
                let n = pin_net(i, j);
                if n == 0 {
                    continue;
                }
                marks.push((placed[i].reference.clone(), placed[i].pins[j].number.clone(), mark_for(n, &names, &kinds)));
                if !supply.contains_key(&n) {
                    let nm = names[&n].clone();
                    crossing.insert(nm.clone(), shape_of(kinds.get(&n).map(|v| v.as_slice()).unwrap_or(&[])));
                    let has = isl.items.iter().any(|&t| matches!(items[t].head(), "label" | "hierarchical_label") && items[t].text(1) == Some(nm.as_str()));
                    if !has && !root_labels.iter().any(|(m, _, _)| *m == nm) {
                        let q = &placed[i].pins[j];
                        root_labels.push((nm, (q.x, q.y), (-q.out.0, -q.out.1)));
                    }
                }
            }
        }
    }
    // A free text (a heading, a note) by the parts that go, nearer to them than to any part
    // that stays, goes with them.
    let gone: Vec<[f64; 4]> = placed.iter().filter(|p| picked(p)).map(|p| p.bbox).collect();
    let kept: Vec<[f64; 4]> = placed.iter().filter(|p| !p.power && !picked(p)).map(|p| p.bbox).collect();
    let off = |r: &[f64; 4], (x, y): (f64, f64)| ((r[0] - x).max(x - r[2]).max(0.0)).hypot((r[1] - y).max(y - r[3]).max(0.0));
    let mut headings: Vec<String> = Vec::new();
    for (i, it) in items.iter().enumerate().filter(|(_, it)| it.head() == "text") {
        let (x, y, _) = at3(it);
        let to_gone = gone.iter().map(|r| off(r, (x, y))).fold(f64::INFINITY, f64::min);
        let to_kept = kept.iter().map(|r| off(r, (x, y))).fold(f64::INFINITY, f64::min);
        if to_gone <= 10.16 && to_gone < to_kept {
            moving.push(i);
            headings.push(it.text(1).unwrap_or("").replace('\n', "\\n"));
        }
    }
    moving.sort();
    moving.dedup();

    // The files as they are, to put back.
    let src_text = std::fs::read_to_string(&src.file).map_err(|e| e.to_string())?;
    let pro = root_file.with_extension("kicad_pro");
    let pro_text = std::fs::read_to_string(&pro).ok();

    // The items that go, out of this sheet.
    let box_uuid = src.rng.uuid();
    let new_path = format!("{here_path}/{box_uuid}");
    let mut moved: Vec<Sx> = Vec::new();
    // The names given their hierarchical label inside; a net gets one, its other labels stay plain.
    let mut ported: HashSet<String> = HashSet::new();
    {
        let v = src.root.items_mut().ok_or("the sheet is empty")?;
        for &i in moving.iter().rev() {
            let mut it = v.remove(i);
            if it.head() == "symbol" {
                move_paths(&mut it, &here_path, &new_path);
            }
            if to_hier.contains(&i) && ported.insert(it.text(1).unwrap_or("").to_string()) {
                let (x, y, a) = at3(&it);
                let d = match a as i64 {
                    0 => (1.0, 0.0),
                    180 => (-1.0, 0.0),
                    90 => (0.0, -1.0),
                    _ => (0.0, 1.0),
                };
                let nm = it.text(1).unwrap_or("").to_string();
                let shape = crossing.get(&nm).copied().unwrap_or("bidirectional");
                it = hier_label(&nm, shape, (x, y), d, it.child("uuid").cloned().unwrap_or(Sx::list("uuid", vec![Sx::str("")])));
            }
            moved.push(it);
        }
        moved.reverse();
    }
    // The library symbols the moved symbols use.
    let mut lib_ids: Vec<String> = Vec::new();
    for it in moved.iter().filter(|it| it.head() == "symbol") {
        let id = it.child("lib_name").or_else(|| it.child("lib_id")).and_then(|l| l.text(1)).unwrap_or("").to_string();
        if !lib_ids.contains(&id) {
            lib_ids.push(id);
        }
    }
    let libs: Vec<Sx> = src.root.child("lib_symbols").map(|l| l.children("symbol").filter(|s| s.text(1).is_some_and(|t| lib_ids.iter().any(|i| i == t))).cloned().collect()).unwrap_or_default();

    // The box, where the parts stood, with a pin for each net that crosses and a label on it.
    let pboxes: Vec<[f64; 4]> = placed.iter().filter(|p| picked(p)).map(|p| p.bbox).collect();
    let x0 = pboxes.iter().map(|b| b[0]).fold(f64::INFINITY, f64::min);
    let y0 = pboxes.iter().map(|b| b[1]).fold(f64::INFINITY, f64::min);
    let longest = crossing.keys().map(|n| n.len()).max().unwrap_or(0).max(name.len()) as f64;
    let bw = ((longest * 1.27 + 7.62) / 2.54).ceil() * 2.54;
    let bh = (((crossing.len() + 1) as f64 * 2.54).max(10.16) / 2.54).ceil() * 2.54;
    // Where the parts stood, when that is clear of what stays (the box with its names, the
    // wires and labels out of its pins); else the free place nearest to it.
    let outs = crossing.keys().map(|n| super::label_len(n)).fold(0.0, f64::max);
    let rel = [0.0, -2.54, bw + 5.08 + outs, bh + 2.54];
    let mine: Vec<[f64; 4]> = root_labels.iter().map(|(nm, p, _)| [p.0 - 1.5, p.1 - 1.5, p.0 + 1.5 + super::label_len(nm), p.1 + 1.5]).collect();
    let there = ((x0 / 2.54).floor() * 2.54, (y0 / 2.54).floor() * 2.54);
    let (bx, by) = match o.at {
        Some(a) => a,
        None if src.spot_is_free(rel, there, &mine) => there,
        None => src.free_spot_beside(rel, Some((there, None)), &mine).unwrap_or(there),
    };
    let page = sch.sheets.iter().filter_map(|s| s.page.parse::<u32>().ok()).max().unwrap_or(1) + 1;
    let mut boxv = vec![
        Sx::atom("sheet"),
        Sx::list("at", vec![Sx::num(bx), Sx::num(by)]),
        Sx::list("size", vec![Sx::num(bw), Sx::num(bh)]),
        Sx::list("exclude_from_sim", vec![yes_no(false)]),
        Sx::list("in_bom", vec![yes_no(true)]),
        Sx::list("on_board", vec![yes_no(true)]),
        Sx::list("dnp", vec![yes_no(false)]),
        Sx::list("fields_autoplaced", vec![yes_no(true)]),
        Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(0.1524)]), Sx::list("type", vec![Sx::atom("solid")])]),
        Sx::list("fill", vec![Sx::list("color", vec![Sx::num(0.0), Sx::num(0.0), Sx::num(0.0), Sx::num(0.0)])]),
        Sx::list("uuid", vec![Sx::str(box_uuid.as_str())]),
        Sx::list("property", vec![Sx::str("Sheetname"), Sx::str(name), at(bx, by - 0.7116, 0.0), effects(&["left", "bottom"], false)]),
        Sx::list("property", vec![Sx::str("Sheetfile"), Sx::str(new_name.as_str()), at(bx, by + bh + 0.5846, 0.0), effects(&["left", "top"], false)]),
    ];
    let mut pins_out = Vec::new();
    let mut root_adds: Vec<Sx> = Vec::new();
    for (n, (nm, shape)) in crossing.iter().enumerate() {
        let py = by + 2.54 * (n + 1) as f64;
        let px = bx + bw;
        let u = src.uuid();
        boxv.push(Sx::list("pin", vec![Sx::str(nm.as_str()), Sx::atom(*shape), at(px, py, 0.0), u, effects(&["right"], false)]));
        let e = (px + 5.08, py);
        root_adds.push(src.wire((px, py), e));
        root_adds.push(src.label(nm, e, (1.0, 0.0), false));
        pins_out.push((nm.clone(), shape.to_string()));
    }
    boxv.push(Sx::list("instances", vec![Sx::list("project", vec![Sx::str(src.project.as_str()), Sx::list("path", vec![Sx::str(here_path.as_str()), Sx::list("page", vec![Sx::str(page.to_string())])])])]));
    root_adds.push(Sx::List(boxv));
    for (nm, p, d) in &root_labels {
        root_adds.push(src.label(nm, *p, *d, false));
    }
    for it in root_adds {
        src.push(it);
    }

    // The new sheet's file: the moved items, their library symbols.
    let version = src.root.child("version").cloned().unwrap_or(Sx::list("version", vec![Sx::atom("20250114")]));
    let paper = src.root.child("paper").cloned().unwrap_or(Sx::list("paper", vec![Sx::str("A4")]));
    let file_uuid = src.rng.uuid();
    let mut nv = vec![
        Sx::atom("kicad_sch"),
        version,
        Sx::list("generator", vec![Sx::str("eeschema")]),
        src.root.child("generator_version").cloned().unwrap_or(Sx::list("generator_version", vec![Sx::str("9.0")])),
        Sx::list("uuid", vec![Sx::str(file_uuid.as_str())]),
        paper,
        Sx::list("title_block", vec![Sx::list("title", vec![Sx::str(name)])]),
        Sx::list("lib_symbols", libs),
    ];
    nv.extend(moved);
    nv.push(Sx::list("embedded_fonts", vec![yes_no(false)]));
    let new_text = super::form::as_kicad(&Sx::List(nv)).write();

    let put_back = |why: String| -> String {
        let _ = std::fs::write(&src.file, &src_text);
        if let Some(t) = &pro_text {
            let _ = std::fs::write(&pro, t);
        }
        let _ = std::fs::remove_file(&new_file);
        why
    };
    crate::changes::not_open(&src.file)?;
    std::fs::write(&new_file, &new_text).map_err(|e| format!("{}: {e}", new_file.display()))?;
    if let Err(e) = src.save() {
        return Err(put_back(e));
    }
    if let Some(t) = &pro_text {
        if let Ok(mut j) = crate::json::Json::parse(t) {
            let mut list: Vec<crate::json::Json> = j.get("sheets").map(|s| s.as_arr().to_vec()).unwrap_or_default();
            list.push(crate::json::Json::Arr(vec![box_uuid.as_str().into(), name.into()]));
            j.set("sheets", crate::json::Json::Arr(list));
            let _ = std::fs::write(&pro, j.pretty());
        }
    }

    // Inside: each moved pin whose net crosses gets its mark.
    let full: Vec<String> = sch.sheets[this].names.iter().cloned().chain(std::iter::once(name.to_string())).collect();
    let mut said: Vec<String> = headings.iter().map(|t| format!("text       \"{t}\" goes with its parts")).collect();
    let mut inner = match open(&root_file, Some(&full.join("/"))) {
        Ok(d) => d,
        Err(e) => return Err(put_back(format!("the new sheet could not be read: {e}"))),
    };
    for (r, num_, mark) in &marks {
        let Some((_, q)) = inner.placed().into_iter().filter(|p| &p.reference == r).find_map(|p| p.pins.iter().find(|q| &q.number == num_).cloned().map(|q| (p, q))) else { continue };
        let res = match mark {
            Mark::Hier(nm, shape) => {
                let port = ported.insert(nm.clone());
                inner.hier_at(&q, nm, shape, port)
            }
            Mark::Supply(lib, value) => {
                let p = inner.placed().into_iter().find(|p| &p.reference == r && p.pins.iter().any(|x| x.number == q.number)).unwrap();
                if lib.is_empty() {
                    inner.label_at_stub(&p, &q, value)
                } else {
                    inner.power_id_at(&p, &q, lib, value)
                }
            }
        };
        if let Err(e) = res.and_then(|_| inner.settle()) {
            return Err(put_back(format!("{r}.{num_}: {e}")));
        }
    }
    said.append(&mut inner.said);
    if let Err(e) = inner.save() {
        return Err(put_back(e));
    }

    // The same circuit, or nothing.
    let after = match schematic::load(&root_file, false) {
        Ok(s) => s,
        Err(e) => return Err(put_back(format!("the schematic could not be read after: {e}"))),
    };
    let diff = crate::same::compare(&before, &crate::same::of_schematic(&after));
    if !diff.same(false) {
        let lines = crate::same::lines(&diff, false).into_iter().filter(|l| !l.starts_with("name")).collect::<Vec<_>>().join("; ");
        return Err(put_back(format!("the circuit would not be the same, so the files are as they were: {lines}")));
    }
    // A PWR_FLAG left on this sheet with no part of its net here any more: KiCad's check reads it
    // as joined to nothing. It belongs where the rail is made (PCB-430).
    if let Some(here) = after.sheets.iter().find(|s| s.path == here_path) {
        for f in here.symbols.iter().filter(|y| y.lib_id == "power:PWR_FLAG") {
            let Some(n) = f.pins.first().map(|q| q.net) else { continue };
            let parts_here = n != 0 && here.symbols.iter().any(|y| !y.power && y.pins.iter().any(|q| q.net == n));
            if !parts_here {
                let net = after.nets.get(n).filter(|_| n != 0).cloned().unwrap_or_else(|| "nothing".into());
                said.push(format!(
                    "warning    {} (PWR_FLAG on {net}) stays on this sheet, where no part of {net} is left: KiCad's check may call it not connected. Put it on the sheet where the rail is made (pcbcraft schematic remove here, then add power:PWR_FLAG there)",
                    f.reference
                ));
            }
        }
    }
    Ok(SheetDone { file: new_file, parts: want, pins: pins_out, said, renamed: diff.renamed })
}
