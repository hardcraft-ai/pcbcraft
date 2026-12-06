//! `pcbcraft snippet`: a piece of a board that can be shown to others. A window round some parts
//! or a point (or the whole board) is cut out, every name is replaced (nets, references, values
//! of parts that are not plain passives, footprint names from libraries of one's own, text,
//! schematic links, 3D models, the title block), the coordinates are moved, and what was left out
//! is told. The copper, the pads, the courtyards, the layers and the rules stay as they are, so
//! that a fault that depends on them happens on the piece as it did on the board.

use crate::board::Board;
use crate::geom::{Aabb, Pt};
use crate::json::Json;
use crate::sexpr::Sx;
use std::collections::{BTreeMap, HashMap};

/// Where the piece is cut.
#[derive(Clone, Debug)]
pub enum Window {
    /// The whole board.
    All,
    /// Round these parts, grown by the margin.
    Parts(Vec<String>, f64),
    /// A square round a point, the margin from the point to each side.
    Point(Pt, f64),
}

#[derive(Default, Debug)]
pub struct Snippet {
    /// The board file of the piece.
    pub board: String,
    /// Its project file: the design rules and the net classes, with the new net names.
    pub project: Option<String>,
    pub parts: usize,
    pub tracks: usize,
    pub vias: usize,
    pub zones: usize,
    pub nets: usize,
    /// Kinds of things left out, with how many.
    pub dropped: BTreeMap<String, usize>,
    /// Class names kept (they may say something: `hide_classes` renames them).
    pub classes: Vec<String>,
    /// New name → old, for the user's own use; never to be sent with the piece.
    pub map: Vec<(String, String)>,
    /// Old names still found in the piece's text (should be none).
    pub leaks: Vec<String>,
    /// The piece's outline, in its own coordinates.
    pub outline: Option<Aabb>,
}

/// The libraries that come with KiCad: their footprint names say nothing of the board's owner.
const KICAD_LIBS: &[&str] = &[
    "Package_", "Capacitor_", "Resistor_", "Inductor_", "Diode_", "LED_", "Crystal", "Oscillator", "Connector", "TestPoint", "MountingHole",
    "Fiducial", "Fuse", "Button_Switch", "Jumper", "NetTie", "Transformer", "Varistor", "Symbol", "Relay", "RF_", "Sensor", "Battery", "Buzzer_Beeper",
    "Ferrite", "Filter", "Converter_", "Module", "Potentiometer", "Display", "Mounting_Wuerth", "Audio_Module", "Socket",
];

fn kicad_lib(id: &str) -> bool {
    id.split_once(':').is_some_and(|(lib, _)| KICAD_LIBS.iter().any(|k| lib.starts_with(k)))
}

/// A footprint name for the piece: KiCad's own stay; another gets a plain one that keeps the
/// chip size and the kind (the tool reads both from the name).
fn footprint_name(id: &str, n: usize) -> String {
    if kicad_lib(id) {
        return id.to_string();
    }
    let size = crate::parts::chip_size(id);
    let low = id.to_lowercase();
    let kind = [("crystal", "Crystal"), ("xtal", "Crystal"), ("bga", "BGA"), ("csp", "CSP"), ("qfn", "QFN"), ("dfn", "DFN"), ("qfp", "QFP"), ("sot", "SOT"), ("testpoint", "TestPoint"), ("test_point", "TestPoint")]
        .iter()
        .find(|(k, _)| low.contains(k))
        .map(|(_, v)| *v);
    match (kind, size) {
        (_, Some(s)) => format!("Snippet:{}_{s}_{n}", kind.unwrap_or("Part")),
        (Some(k), None) => format!("Snippet:{k}_{n}"),
        (None, None) => format!("Snippet:Part_{n}"),
    }
}

/// A value that is only a quantity (100n, 4.7k, 10uF/16V) says nothing of the owner.
fn plain_value(v: &str) -> bool {
    let v = v.trim();
    v.chars().next().is_some_and(|c| c.is_ascii_digit()) && v.len() <= 16 && v.chars().all(|c| c.is_ascii_alphanumeric() || "./%_ µΩ-".contains(c))
}

fn union(a: &Aabb, b: &Aabb) -> Aabb {
    let mut u = *a;
    if !b.is_empty() {
        u.add(b.lo);
        u.add(b.hi);
    }
    u
}

fn point(n: &Sx) -> Option<Pt> {
    Some(Pt::new(n.f64(1)?, n.f64(2)?))
}

fn shift_xy(n: &mut Sx, d: Pt) {
    if let Some(v) = n.items_mut() {
        if let (Some(x), Some(y)) = (v.get(1).and_then(|s| text_of(s)).and_then(|t| t.parse::<f64>().ok()), v.get(2).and_then(|s| text_of(s)).and_then(|t| t.parse::<f64>().ok())) {
            v[1] = Sx::num(x + d.x);
            v[2] = Sx::num(y + d.y);
        }
    }
}

fn text_of(s: &Sx) -> Option<&str> {
    match s {
        Sx::Atom(a) | Sx::Str(a) => Some(a),
        _ => None,
    }
}

/// Every point of a top-level copper or zone node.
fn points_of(n: &Sx) -> Vec<Pt> {
    match n.head() {
        "segment" | "arc" => ["start", "mid", "end"].iter().filter_map(|k| n.child(k).and_then(point)).collect(),
        "via" => n.child("at").and_then(point).into_iter().collect(),
        "zone" => n.children("polygon").flat_map(|p| p.child("pts").map(|pts| pts.children("xy").filter_map(point).collect::<Vec<_>>()).unwrap_or_default()).collect(),
        _ => Vec::new(),
    }
}

/// One side of the box: which points are inside it, and where a line crosses it.
type Side<'a> = (Box<dyn Fn(Pt) -> bool + 'a>, Box<dyn Fn(Pt, Pt) -> Pt + 'a>);

/// A polygon clipped to a box (Sutherland–Hodgman).
fn clip(poly: &[Pt], b: &Aabb) -> Vec<Pt> {
    let mut out = poly.to_vec();
    let edges: [Side; 4] = [
        (Box::new(|p: Pt| p.x >= b.lo.x), Box::new(|a: Pt, c: Pt| Pt::new(b.lo.x, a.y + (c.y - a.y) * (b.lo.x - a.x) / (c.x - a.x)))),
        (Box::new(|p: Pt| p.x <= b.hi.x), Box::new(|a: Pt, c: Pt| Pt::new(b.hi.x, a.y + (c.y - a.y) * (b.hi.x - a.x) / (c.x - a.x)))),
        (Box::new(|p: Pt| p.y >= b.lo.y), Box::new(|a: Pt, c: Pt| Pt::new(a.x + (c.x - a.x) * (b.lo.y - a.y) / (c.y - a.y), b.lo.y))),
        (Box::new(|p: Pt| p.y <= b.hi.y), Box::new(|a: Pt, c: Pt| Pt::new(a.x + (c.x - a.x) * (b.hi.y - a.y) / (c.y - a.y), b.hi.y))),
    ];
    for (inside, cut) in &edges {
        let input = std::mem::take(&mut out);
        for (i, &c) in input.iter().enumerate() {
            let a = input[(i + input.len() - 1) % input.len()];
            match (inside(a), inside(c)) {
                (true, true) => out.push(c),
                (true, false) => out.push(cut(a, c)),
                (false, true) => {
                    out.push(cut(a, c));
                    out.push(c);
                }
                (false, false) => {}
            }
        }
        if out.is_empty() {
            break;
        }
    }
    out
}

/// The board's nets as the file names them: the net table's numbers to names (an empty table
/// when the file names its nets where they are used).
fn net_table(root: &Sx) -> HashMap<String, String> {
    root.children("net").filter_map(|n| Some((n.text(1)?.to_string(), n.text(2).unwrap_or("").to_string()))).collect()
}

/// The name a `(net …)` node stands for.
fn net_of(n: &Sx, table: &HashMap<String, String>) -> Option<String> {
    let first = n.text(1)?;
    if first.parse::<i64>().is_ok() && !matches!(n.items().get(1), Some(Sx::Str(_))) {
        return n.text(2).map(String::from).or_else(|| table.get(first).cloned());
    }
    Some(first.to_string())
}

struct Names {
    nets: HashMap<String, String>,
    ids: HashMap<String, usize>,
    numbered: bool,
}

impl Names {
    /// Rewrite every `(net …)` and `(net_name …)` below `n`.
    fn apply(&self, n: &mut Sx, table: &HashMap<String, String>) {
        match n.head() {
            "net" => {
                let Some(old) = net_of(n, table) else { return };
                let new = self.nets.get(&old).cloned().unwrap_or_default();
                let v = n.items_mut().unwrap();
                if self.numbered {
                    let id = self.ids.get(&new).copied().unwrap_or(0);
                    let had_name = v.len() > 2;
                    v.truncate(1);
                    v.push(Sx::num(id as f64));
                    if had_name {
                        v.push(Sx::str(new));
                    }
                } else {
                    v.truncate(1);
                    v.push(Sx::str(new));
                }
            }
            "net_name" => {
                let old = n.text(1).unwrap_or("").to_string();
                let new = self.nets.get(&old).cloned().unwrap_or_default();
                let v = n.items_mut().unwrap();
                v.truncate(1);
                v.push(Sx::str(new));
            }
            _ => {
                if let Some(v) = n.items_mut() {
                    for c in v.iter_mut().skip(1) {
                        self.apply(c, table);
                    }
                }
            }
        }
    }
}

/// What a footprint keeps: its place, its pads and courtyard, its keep-outs and its settings.
fn clean_footprint(fp: &mut Sx, name: &str, refdes: &str, value: &str, dropped: &mut BTreeMap<String, usize>) {
    let v = fp.items_mut().unwrap();
    if v.len() > 1 {
        v[1] = Sx::str(name);
    }
    let mut count = |k: &str| *dropped.entry(k.to_string()).or_default() += 1;
    v.retain(|c| match c {
        Sx::List(_) => match c.head() {
            "layer" | "uuid" | "at" | "attr" | "pad" | "zone" | "locked" | "placed" | "solder_mask_margin" | "solder_paste_margin" | "solder_paste_ratio" | "solder_paste_margin_ratio" | "clearance" | "zone_connect"
            | "thermal_width" | "thermal_gap" | "net_tie_pad_groups" | "duplicate_pad_numbers_are_jumpers" | "jumper_pad_groups" | "private_layers" | "tedit" | "tstamp" => true,
            "property" => {
                let n = c.prop_name().unwrap_or("");
                let keep = n == "Reference" || n == "Value";
                if !keep {
                    count("footprint fields");
                }
                keep
            }
            h if h.starts_with("fp_") => {
                // Copper (a bridged jumper's strip), mask, paste, the board edge and the courtyard
                // count for the tool; silk, fabrication and user drawings do not.
                let layer = c.child("layer").and_then(|l| l.text(1)).unwrap_or("");
                let counts = [".Cu", ".Mask", ".Paste", ".CrtYd", "Edge.Cuts"].iter().any(|k| layer.ends_with(k)) && h != "fp_text";
                if !counts {
                    count(if h == "fp_text" { "footprint texts" } else { "footprint drawings (silk, fab)" });
                }
                counts
            }
            "model" => {
                count("3D models");
                false
            }
            "path" | "sheetname" | "sheetfile" => {
                count("links to the schematic");
                false
            }
            _ => {
                count("other footprint items (description, tags …)");
                false
            }
        },
        _ => true,
    });
    for c in v.iter_mut() {
        match c.head() {
            "property" => {
                let n = c.prop_name().unwrap_or("").to_string();
                let at = if c.is_private() { 3 } else { 2 };
                if let Some(list) = c.items_mut() {
                    if list.len() > at {
                        list[at] = Sx::str(if n == "Reference" { refdes } else { value });
                    }
                }
            }
            "pad" => {
                if let Some(list) = c.items_mut() {
                    let before = list.len();
                    list.retain(|x| !matches!(x.head(), "pinfunction" | "pintype"));
                    if list.len() < before {
                        *dropped.entry("pin names".into()).or_default() += 1;
                    }
                }
            }
            _ => {}
        }
    }
}

/// Cut the piece. `src` is the board file's text, `project` the project file's.
pub fn make(board: &Board, src: &str, project: Option<&str>, window: &Window, hide_classes: bool) -> Result<Snippet, String> {
    let root = Sx::parse(src)?;
    if root.head() != "kicad_pcb" {
        return Err("not a KiCad board file".into());
    }
    let table = net_table(&root);
    let mut s = Snippet::default();

    // The window, and the parts in it.
    let win = match window {
        Window::All => board.bbox(),
        Window::Parts(refs, margin) => {
            let mut b = Aabb::empty();
            for r in refs {
                let p = board.parts.iter().find(|q| &q.refdes == r).ok_or_else(|| format!("no part {r} on the board"))?;
                b = union(&b, &p.abs_body());
            }
            b.grow(*margin)
        }
        Window::Point(p, m) => Aabb { lo: *p - Pt::new(*m, *m), hi: *p + Pt::new(*m, *m) },
    };
    if win.is_empty() {
        return Err("the board has nothing in it to cut".into());
    }
    let whole = matches!(window, Window::All);
    let kept: Vec<usize> = (0..board.parts.len()).filter(|&i| whole || board.parts[i].abs_body().overlap(&win) > 0.0 || win.contains(board.parts[i].pos)).collect();
    let mut outline = win;
    for &i in &kept {
        outline = union(&outline, &board.parts[i].abs_body());
    }
    if !whole {
        outline = outline.grow(0.5);
    }
    let inside = |p: Pt| p.x >= outline.lo.x - 1e-9 && p.x <= outline.hi.x + 1e-9 && p.y >= outline.lo.y - 1e-9 && p.y <= outline.hi.y + 1e-9;
    let d = Pt::new(10.0, 10.0) - outline.lo;

    // The top level: what stays, as nodes of the file.
    // The parts are read in the order of the file's footprints.
    let part_node: HashMap<usize, usize> = root.items().iter().enumerate().filter(|(_, n)| matches!(n.head(), "footprint" | "module")).map(|(k, _)| k).zip(0..board.parts.len()).collect();
    let mut nodes: Vec<Sx> = Vec::new();
    let mut part_of: Vec<Option<usize>> = Vec::new();
    let count = |s: &mut Snippet, k: &str| *s.dropped.entry(k.to_string()).or_default() += 1;
    for (k, n) in root.items().iter().enumerate().skip(1) {
        let keep = match n.head() {
            "version" | "generator" | "generator_version" | "general" | "paper" | "layers" | "setup" | "net" | "embedded_fonts" => true,
            "footprint" | "module" => match part_node.get(&k) {
                Some(i) if kept.contains(i) => {
                    part_of.push(Some(*i));
                    nodes.push(n.clone());
                    continue;
                }
                _ => false,
            },
            "segment" | "arc" | "via" => {
                let pts = points_of(n);
                let ok = !pts.is_empty() && pts.iter().all(|&p| inside(p));
                if !ok && !whole {
                    continue;
                }
                ok || whole
            }
            "zone" => {
                let pts = points_of(n);
                let mut bb = Aabb::empty();
                for p in &pts {
                    bb.add(*p);
                }
                if bb.is_empty() || bb.hi.x < outline.lo.x || bb.lo.x > outline.hi.x || bb.hi.y < outline.lo.y || bb.lo.y > outline.hi.y {
                    continue;
                }
                true
            }
            h if h.starts_with("gr_") => {
                let edge = n.child("layer").and_then(|l| l.text(1)) == Some("Edge.Cuts");
                if edge && whole {
                    true
                } else {
                    count(&mut s, if edge { "board outline (a rectangle instead)" } else { "drawings and texts on the board" });
                    false
                }
            }
            "title_block" => {
                count(&mut s, "title block");
                false
            }
            "property" => {
                count(&mut s, "board properties");
                false
            }
            "embedded_files" => {
                count(&mut s, "embedded files");
                false
            }
            other => {
                count(&mut s, &format!("{other} items"));
                false
            }
        };
        if keep {
            part_of.push(None);
            nodes.push(n.clone());
        }
    }

    // Net names: of what stays, grounds as GND, supplies as VCC, the rest N1, N2 … in the order met.
    let mut used: Vec<String> = Vec::new();
    fn collect(n: &Sx, table: &HashMap<String, String>, out: &mut Vec<String>) {
        match n.head() {
            "net" => {
                if let Some(x) = net_of(n, table) {
                    if !out.contains(&x) {
                        out.push(x);
                    }
                }
            }
            "net_name" => {
                if let Some(x) = n.text(1) {
                    if !out.contains(&x.to_string()) {
                        out.push(x.to_string());
                    }
                }
            }
            _ => n.items().iter().skip(1).for_each(|c| collect(c, table, out)),
        }
    }
    for n in nodes.iter().filter(|n| n.head() != "net") {
        collect(n, &table, &mut used);
    }
    let (mut g, mut p, mut o) = (0, 0, 0);
    let mut nets: HashMap<String, String> = HashMap::new();
    for old in &used {
        let new = if old.is_empty() {
            String::new()
        } else if crate::names::ground(old) {
            g += 1;
            if g == 1 { "GND".to_string() } else { format!("GND{g}") }
        } else if crate::names::supply(old) {
            p += 1;
            format!("VCC{p}")
        } else {
            o += 1;
            format!("N{o}")
        };
        if !new.is_empty() {
            s.map.push((new.clone(), old.clone()));
        }
        nets.insert(old.clone(), new);
    }
    let numbered = !table.is_empty();
    let mut ids: HashMap<String, usize> = HashMap::new();
    ids.insert(String::new(), 0);
    for (i, (new, _)) in s.map.iter().enumerate() {
        ids.insert(new.clone(), i + 1);
    }
    s.nets = s.map.len();
    let names = Names { nets, ids, numbered };

    // The pieces themselves.
    let mut refs_by_prefix: HashMap<String, usize> = HashMap::new();
    let mut fp_names: HashMap<String, String> = HashMap::new();
    let mut out: Vec<Sx> = vec![Sx::atom("kicad_pcb")];
    let mut table_done = false;
    for (n, part) in nodes.into_iter().zip(part_of) {
        let mut n = n;
        match n.head() {
            "net" => {
                if table_done {
                    continue;
                }
                table_done = true;
                out.push(Sx::list("net", vec![Sx::num(0.0), Sx::str("")]));
                for (i, (new, _)) in s.map.iter().enumerate() {
                    out.push(Sx::list("net", vec![Sx::num((i + 1) as f64), Sx::str(new.clone())]));
                }
                continue;
            }
            "setup" => {
                if let Some(v) = n.items_mut() {
                    v.retain(|c| !matches!(c.head(), "pcbplotparams" | "aux_axis_origin" | "grid_origin"));
                }
            }
            "footprint" | "module" => {
                let q = &board.parts[part.unwrap()];
                let pre = crate::names::prefix(&q.refdes);
                let pre = if pre.is_empty() { "X".to_string() } else { pre };
                let k = refs_by_prefix.entry(pre.clone()).or_insert(0);
                *k += 1;
                let refdes = format!("{pre}{k}");
                let value = if matches!(pre.as_str(), "R" | "C" | "L" | "FB") && plain_value(&q.value) { q.value.clone() } else { pre.clone() };
                let id = n.text(1).unwrap_or("").to_string();
                let next = fp_names.len() + 1;
                let fname = fp_names.entry(id.clone()).or_insert_with(|| footprint_name(&id, next)).clone();
                s.map.push((refdes.clone(), q.refdes.clone()));
                clean_footprint(&mut n, &fname, &refdes, &value, &mut s.dropped);
                if let Some(at) = n.child_mut("at") {
                    shift_xy(at, d);
                }
                // A footprint's own zones (keep-outs) are written in board coordinates: they move too.
                for z in n.items_mut().unwrap().iter_mut().filter(|c| c.head() == "zone") {
                    if let Some(v) = z.items_mut() {
                        v.retain(|c| !matches!(c.head(), "filled_polygon" | "fill_segments"));
                        for poly in v.iter_mut().filter(|c| c.head() == "polygon") {
                            if let Some(pts) = poly.child_mut("pts") {
                                for c in pts.items_mut().unwrap().iter_mut().filter(|c| c.head() == "xy") {
                                    shift_xy(c, d);
                                }
                            }
                        }
                    }
                }
                s.parts += 1;
            }
            "segment" | "arc" => {
                for k in ["start", "mid", "end"] {
                    if let Some(c) = n.child_mut(k) {
                        shift_xy(c, d);
                    }
                }
                s.tracks += 1;
            }
            "via" => {
                if let Some(c) = n.child_mut("at") {
                    shift_xy(c, d);
                }
                s.vias += 1;
            }
            "zone" => {
                let v = n.items_mut().unwrap();
                v.retain(|c| !matches!(c.head(), "filled_polygon" | "fill_segments" | "name"));
                for c in v.iter_mut().filter(|c| c.head() == "polygon") {
                    let pts: Vec<Pt> = c.child("pts").map(|p| p.children("xy").filter_map(point).collect()).unwrap_or_default();
                    let cut = if whole { pts } else { clip(&pts, &outline) };
                    *c = Sx::list("polygon", vec![Sx::list("pts", cut.iter().map(|p| Sx::list("xy", vec![Sx::num(p.x + d.x), Sx::num(p.y + d.y)])).collect())]);
                }
                v.retain(|c| c.head() != "polygon" || c.child("pts").is_some_and(|p| p.items().len() > 3));
                if !v.iter().any(|c| c.head() == "polygon") {
                    continue;
                }
                s.zones += 1;
            }
            h if h.starts_with("gr_") => {
                for k in ["start", "mid", "end", "center", "at"] {
                    if let Some(c) = n.child_mut(k) {
                        shift_xy(c, d);
                    }
                }
                if let Some(pts) = n.child_mut("pts") {
                    for c in pts.items_mut().unwrap().iter_mut().filter(|c| c.head() == "xy") {
                        shift_xy(c, d);
                    }
                }
            }
            _ => {}
        }
        names.apply(&mut n, &table);
        out.push(n);
    }
    if numbered && !table_done {
        // A file with numbered nets needs its table.
        let at = out.iter().position(|c| c.head() == "setup").map(|i| i + 1).unwrap_or(out.len());
        let mut t = vec![Sx::list("net", vec![Sx::num(0.0), Sx::str("")])];
        t.extend(s.map.iter().take(s.nets).enumerate().map(|(i, (new, _))| Sx::list("net", vec![Sx::num((i + 1) as f64), Sx::str(new.clone())])));
        out.splice(at..at, t);
    }
    let o2 = Aabb { lo: outline.lo + d, hi: outline.hi + d };
    if !whole {
        out.push(Sx::list(
            "gr_rect",
            vec![
                Sx::list("start", vec![Sx::num(o2.lo.x), Sx::num(o2.lo.y)]),
                Sx::list("end", vec![Sx::num(o2.hi.x), Sx::num(o2.hi.y)]),
                Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(0.05)]), Sx::list("type", vec![Sx::atom("solid")])]),
                Sx::list("fill", vec![Sx::atom("no")]),
                Sx::list("layer", vec![Sx::str("Edge.Cuts")]),
            ],
        ));
    }
    s.outline = Some(o2);
    s.board = Sx::List(out).write();

    // The project file: the rules and the classes, the classes bound to the new net names.
    if let Some(j) = project.and_then(|t| Json::parse(t).ok()) {
        let mut pro = Json::Obj(Vec::new());
        if let Some(ds) = j.path(&["board", "design_settings"]) {
            let mut ds = ds.clone();
            if let Json::Obj(v) = &mut ds {
                v.retain(|(k, _)| k != "drc_exclusions");
            }
            pro.set("board", Json::Obj(vec![("design_settings".into(), ds)]));
        }
        if let Some(classes) = j.path(&["net_settings", "classes"]) {
            let mut rename: HashMap<String, String> = HashMap::new();
            let mut cls: Vec<Json> = classes.as_arr().to_vec();
            for (i, c) in cls.iter_mut().enumerate() {
                let name = c.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
                let new = if hide_classes && name != "Default" { format!("Class{i}") } else { name.clone() };
                if new != name {
                    s.map.push((new.clone(), name.clone()));
                    c.set("name", new.as_str().into());
                }
                rename.insert(name, new);
            }
            let mut pats = Vec::new();
            for (new, old) in s.map.iter().take(s.nets) {
                let Some(net) = board.nets.iter().position(|x| x == old) else { continue };
                let c = board.class_of(net).name;
                if c != "Default" {
                    let to = rename.get(&c).cloned().unwrap_or(c);
                    pats.push(Json::Obj(vec![("netclass".into(), to.as_str().into()), ("pattern".into(), new.as_str().into())]));
                }
            }
            s.classes = cls.iter().filter_map(|c| c.get("name").and_then(|x| x.as_str()).map(String::from)).filter(|n| n != "Default").collect();
            pro.set("net_settings", Json::Obj(vec![("classes".into(), Json::Arr(cls)), ("netclass_patterns".into(), Json::Arr(pats))]));
        }
        s.project = Some(pro.pretty());
    }

    // Any old name still there? Net names, values and footprint names of one's own, and the
    // references that are not plain letters and a number.
    let text = format!("{}{}", s.board, s.project.as_deref().unwrap_or(""));
    let quoted: std::collections::HashSet<&str> = text.split('"').skip(1).step_by(2).collect();
    let mut olds: Vec<String> = Vec::new();
    for (new, old) in &s.map {
        if old != new && old.len() >= 3 {
            olds.push(old.clone());
        }
    }
    for &i in &kept {
        let q = &board.parts[i];
        if q.value.len() >= 3 && !plain_value(&q.value) {
            olds.push(q.value.clone());
        }
        if !kicad_lib(&q.footprint) && q.footprint.len() >= 3 {
            olds.push(q.footprint.clone());
        }
    }
    olds.sort();
    olds.dedup();
    // A name that is also one of the piece's own (GND, a class name kept) is no leak.
    olds.retain(|o| !s.map.iter().any(|(n, _)| n == o) && !s.classes.contains(o));
    // Nor is a pad's number that happens to read like a name (BAT, VCC): it comes with the footprint.
    let pad_numbers: std::collections::HashSet<&str> = s.board.split("(pad \"").skip(1).filter_map(|t| t.split('"').next()).collect();
    olds.retain(|o| !pad_numbers.contains(o.as_str()));
    // Nor the letters of a reference, which stand as the value of a part whose value was replaced.
    olds.retain(|o| !refs_by_prefix.contains_key(o));
    s.leaks = olds.into_iter().filter(|o| quoted.contains(o.as_str())).collect();
    Ok(s)
}
