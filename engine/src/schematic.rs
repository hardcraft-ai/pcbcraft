// SPDX-License-Identifier: Apache-2.0
//! A KiCad schematic read for looking at, beside its board: every sheet of the hierarchy as it is
//! used (a sheet placed twice is two), the symbols on it with their pins where they lie on the
//! page, the wires, labels and sheet boxes, and which net each pin and wire is on, by the same
//! names the board has.
//!
//! The drawing itself is KiCad's (`kicad-cli sch export svg`, one picture a sheet in page mm); this
//! is what makes it something to point at: what is under the pointer, and where a part or a net is.
//!
//! A symbol's own drawing is in its library's frame, y up; on the page y runs down. The symbol is
//! turned (counter-clockwise on the page, in quarter turns) and then mirrored, as KiCad does.

use crate::json::Json;
use crate::sexpr::Sx;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Pin {
    pub x: f64,
    pub y: f64,
    pub number: String,
    pub name: String,
    pub hidden: bool,
    pub net: usize,
    /// Its electrical type: power_in, power_out, input, passive …
    pub kind: String,
}

#[derive(Clone, Debug)]
pub struct Symbol {
    pub reference: String,
    pub value: String,
    pub footprint: String,
    pub lib_id: String,
    pub unit: u32,
    pub power: bool,
    pub dnp: bool,
    /// Fields worth telling: part numbers, the datasheet, LCSC.
    pub fields: Vec<(String, String)>,
    pub bbox: [f64; 4],
    pub pins: Vec<Pin>,
}

#[derive(Clone, Debug)]
pub struct Wire {
    pub a: (f64, f64),
    pub b: (f64, f64),
    pub net: usize,
}

#[derive(Clone, Debug)]
pub struct Label {
    pub text: String,
    /// local, global, hierarchical
    pub kind: &'static str,
    pub x: f64,
    pub y: f64,
    pub net: usize,
}

#[derive(Clone, Debug)]
pub struct SheetBox {
    pub name: String,
    pub file: String,
    /// The instance path of the sheet it opens.
    pub path: String,
    pub at: [f64; 4],
    pub pins: Vec<(String, f64, f64, usize)>,
}

#[derive(Clone, Debug)]
pub struct Sheet {
    /// KiCad's instance path: `/root-uuid/sheet-uuid…`.
    pub path: String,
    /// Sheet names from the top: empty for the top sheet.
    pub names: Vec<String>,
    pub file: PathBuf,
    pub page: String,
    pub paper: [f64; 2],
    pub title: String,
    pub symbols: Vec<Symbol>,
    pub wires: Vec<Wire>,
    pub junctions: Vec<(f64, f64, usize)>,
    pub no_connects: Vec<(f64, f64)>,
    pub labels: Vec<Label>,
    pub boxes: Vec<SheetBox>,
}

#[derive(Clone, Debug)]
pub struct Schematic {
    pub root: PathBuf,
    pub sheets: Vec<Sheet>,
    /// Net names; 0 is no net.
    pub nets: Vec<String>,
    /// Whether the names are KiCad's own (from its netlist), not worked out here.
    pub kicad_names: bool,
}

/// The top sheet of the project a schematic file belongs to: the one named like the project
/// beside it, when there is one, else the file itself.
pub fn root_of(file: &Path) -> PathBuf {
    // A bare file name has an empty parent: that is the working directory.
    let dir = file.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "kicad_pro") {
                let sch = p.with_extension("kicad_sch");
                if sch.exists() {
                    return sch;
                }
            }
        }
    }
    file.to_path_buf()
}

pub(crate) fn num(s: &Sx, i: usize) -> f64 {
    s.f64(i).unwrap_or(0.0)
}

pub(crate) fn at3(s: &Sx) -> (f64, f64, f64) {
    s.child("at").map(|a| (num(a, 1), num(a, 2), num(a, 3))).unwrap_or((0.0, 0.0, 0.0))
}

pub(crate) fn prop<'a>(s: &'a Sx, name: &str) -> Option<&'a str> {
    s.children("property").find(|p| p.prop_name() == Some(name)).and_then(|p| p.prop_value())
}

pub(crate) fn hidden(s: &Sx) -> bool {
    s.flag("hide") || s.child("effects").is_some_and(|e| e.flag("hide"))
}

/// A symbol's place on the page: turned, mirrored, moved.
#[derive(Clone, Copy)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub rot: f64,
    pub mirror_x: bool,
    pub mirror_y: bool,
}

impl Place {
    /// A point of the library drawing (y up) on the page (y down).
    pub(crate) fn map(&self, lx: f64, ly: f64) -> (f64, f64) {
        let (x, y) = (lx, -ly);
        let a = self.rot.to_radians();
        let (c, s) = (a.cos().round(), a.sin().round());
        // Counter-clockwise on the page, where y runs down.
        let (mut x, mut y) = (x * c + y * s, -x * s + y * c);
        if self.mirror_x {
            y = -y;
        }
        if self.mirror_y {
            x = -x;
        }
        (self.x + x, self.y + y)
    }
}

/// The drawing units of a library symbol that a placed one shows: those of its unit and those
/// common to all, in its body style.
pub(crate) fn units(lib: &Sx, unit: u32, style: u32) -> Vec<&Sx> {
    lib.children("symbol")
        .filter(|u| {
            let name = u.text(1).unwrap_or("");
            let mut it = name.rsplitn(3, '_');
            let s: u32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            let n: u32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            (n == 0 || n == unit) && (s == 0 || s == style)
        })
        .collect()
}

/// Points of a drawing item in the library's frame, enough to bound it.
pub(crate) fn item_points(it: &Sx) -> Vec<(f64, f64)> {
    let pt = |n: &str| it.child(n).map(|p| (num(p, 1), num(p, 2)));
    match it.head() {
        "rectangle" => [pt("start"), pt("end")].into_iter().flatten().collect(),
        "polyline" | "bezier" => it.child("pts").map(|p| p.children("xy").map(|xy| (num(xy, 1), num(xy, 2))).collect()).unwrap_or_default(),
        "circle" => match (pt("center"), it.child("radius").map(|r| num(r, 1))) {
            (Some((x, y)), Some(r)) => vec![(x - r, y - r), (x + r, y + r)],
            _ => vec![],
        },
        "arc" => [pt("start"), pt("mid"), pt("end")].into_iter().flatten().collect(),
        _ => vec![],
    }
}

struct Raw {
    path: String,
    names: Vec<String>,
    file: PathBuf,
    page: String,
    root: Sx,
}

/// Read the hierarchy from the top: each use of a sheet file, with its instance path.
/// A sheet file's text: that given in its place (a sheet being changed, not written yet), else
/// the file's.
fn text_of(file: &Path, over: Option<(&Path, &str)>) -> Result<String, String> {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    match over {
        Some((f, text)) if f == file || canon(f) == canon(file) => Ok(text.to_string()),
        _ => std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display())),
    }
}

fn walk(file: &Path, path: &str, names: Vec<String>, page: String, out: &mut Vec<Raw>, depth: usize, over: Option<(&Path, &str)>) -> Result<(), String> {
    if depth > 16 {
        return Err(format!("{}: sheets inside each other deeper than 16", file.display()));
    }
    let text = text_of(file, over)?;
    let root = Sx::parse(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let dir = file.parent().unwrap_or(Path::new("."));
    let mut children = Vec::new();
    for sh in root.children("sheet") {
        let uuid = sh.child("uuid").and_then(|u| u.text(1)).unwrap_or("");
        let sub = format!("{path}/{uuid}");
        let name = prop(sh, "Sheetname").or_else(|| prop(sh, "Sheet name")).unwrap_or("").to_string();
        let f = prop(sh, "Sheetfile").or_else(|| prop(sh, "Sheet file")).unwrap_or("").to_string();
        // Its page number, as the parent's instance numbers it.
        let pg = sh
            .child("instances")
            .into_iter()
            .flat_map(|i| i.children("project"))
            .flat_map(|p| p.children("path"))
            .find(|p| p.text(1) == Some(path))
            .and_then(|p| p.child("page"))
            .and_then(|p| p.text(1))
            .unwrap_or("")
            .to_string();
        let mut nm = names.clone();
        nm.push(name);
        children.push((dir.join(&f), sub, nm, pg));
    }
    out.push(Raw { path: path.to_string(), names, file: file.to_path_buf(), page, root });
    for (f, sub, nm, pg) in children {
        if f.exists() {
            walk(&f, &sub, nm, pg, out, depth + 1, over)?;
        }
    }
    Ok(())
}

/// Union-find over the points of every sheet.
struct Joins {
    up: Vec<usize>,
}

impl Joins {
    fn find(&mut self, mut a: usize) -> usize {
        while self.up[a] != a {
            self.up[a] = self.up[self.up[a]];
            a = self.up[a];
        }
        a
    }
    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.up[a] = b;
        }
    }
    fn add(&mut self) -> usize {
        self.up.push(self.up.len());
        self.up.len() - 1
    }
}

fn key(sheet: usize, x: f64, y: f64) -> (usize, i64, i64) {
    (sheet, (x * 1000.0).round() as i64, (y * 1000.0).round() as i64)
}

fn on_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    if len2 < 1e-12 {
        return false;
    }
    let cross = (p.0 - a.0) * dy - (p.1 - a.1) * dx;
    if cross.abs() > 1e-3 * len2.sqrt() {
        return false;
    }
    let t = ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2;
    t > 1e-6 && t < 1.0 - 1e-6
}

/// Read a schematic and its sheets, and work out its nets. With `kicad` the nets are named by
/// KiCad's netlist of it (the board's names); without, from the labels.
pub fn load(file: &Path, kicad: bool) -> Result<Schematic, String> {
    load_over(file, kicad, None)
}

/// As `load`, with one sheet file's text given in place of what is on the disk: the schematic as
/// it will be when that sheet is written.
pub fn load_over(file: &Path, kicad: bool, over: Option<(&Path, &str)>) -> Result<Schematic, String> {
    let root_file = root_of(file);
    let top = text_of(&root_file, over)?;
    let top_sx = Sx::parse(&top)?;
    let root_uuid = top_sx.child("uuid").and_then(|u| u.text(1)).unwrap_or("").to_string();
    let mut raws = Vec::new();
    walk(&root_file, &format!("/{root_uuid}"), vec![], "1".into(), &mut raws, 0, over)?;

    let mut joins = Joins { up: vec![] };
    let mut at: HashMap<(usize, i64, i64), usize> = HashMap::new();
    let mut point = |joins: &mut Joins, s: usize, x: f64, y: f64| *at.entry(key(s, x, y)).or_insert_with(|| joins.add());
    // Names that join points: label texts (local by sheet, global across), power nets.
    let mut named: HashMap<String, usize> = HashMap::new();
    let mut sheets = Vec::new();
    // Per sheet: the node of each pin, wire end, label, junction, sheet pin; filled in below.
    struct Nodes {
        pins: Vec<Vec<usize>>,
        wires: Vec<usize>,
        junctions: Vec<usize>,
        labels: Vec<usize>,
        box_pins: Vec<Vec<usize>>,
    }
    let mut nodes: Vec<Nodes> = Vec::new();
    let mut hier: Vec<(usize, String, usize)> = Vec::new(); // sheet, label, node: hierarchical labels
    let mut labels_for_names: Vec<(&str, usize, String, usize)> = Vec::new(); // kind, sheet, text, node
    let mut box_links: Vec<(String, String, usize)> = Vec::new(); // child path, pin name, node

    for (si, raw) in raws.iter().enumerate() {
        let r = &raw.root;
        let libs: HashMap<&str, &Sx> = r.child("lib_symbols").map(|l| l.children("symbol").filter_map(|s| Some((s.text(1)?, s))).collect()).unwrap_or_default();
        let paper = match r.child("paper").and_then(|p| p.text(1)) {
            Some("A4") | None => [297.0, 210.0],
            Some("A3") => [420.0, 297.0],
            Some("A2") => [594.0, 420.0],
            Some("A1") => [841.0, 594.0],
            Some("A0") => [1189.0, 841.0],
            Some("A5") => [210.0, 148.0],
            Some("A") | Some("USLetter") => [279.4, 215.9],
            Some("B") => [431.8, 279.4],
            Some("C") => [558.8, 431.8],
            Some("D") => [863.6, 558.8],
            Some("E") => [1117.6, 863.6],
            Some("USLegal") => [355.6, 215.9],
            Some("User") => {
                let p = r.child("paper").unwrap();
                [num(p, 2), num(p, 3)]
            }
            Some(_) => [297.0, 210.0],
        };
        let portrait = r.child("paper").is_some_and(|p| p.flag("portrait"));
        let paper = if portrait { [paper[1], paper[0]] } else { paper };
        let title = r.child("title_block").and_then(|t| t.child("title")).and_then(|t| t.text(1)).unwrap_or("").to_string();
        let mut sheet = Sheet { path: raw.path.clone(), names: raw.names.clone(), file: raw.file.clone(), page: raw.page.clone(), paper, title, symbols: vec![], wires: vec![], junctions: vec![], no_connects: vec![], labels: vec![], boxes: vec![] };
        let mut nd = Nodes { pins: vec![], wires: vec![], junctions: vec![], labels: vec![], box_pins: vec![] };

        for s in r.children("symbol") {
            let lib_id = s.child("lib_id").and_then(|l| l.text(1)).unwrap_or("").to_string();
            let lib_name = s.child("lib_name").and_then(|l| l.text(1)).unwrap_or(&lib_id).to_string();
            let Some(lib) = libs.get(lib_name.as_str()).or_else(|| libs.get(lib_id.as_str())) else { continue };
            // A symbol derived from another draws as that one.
            let body = lib.child("extends").and_then(|e| e.text(1)).and_then(|b| libs.get(b)).copied().unwrap_or(lib);
            let (x, y, rot) = at3(s);
            let mirror = s.child("mirror").and_then(|m| m.text(1)).unwrap_or("");
            let place = Place { x, y, rot, mirror_x: mirror == "x", mirror_y: mirror == "y" };
            // The reference of this use of the sheet.
            let inst = s.child("instances").into_iter().flat_map(|i| i.children("project")).flat_map(|p| p.children("path")).find(|p| p.text(1) == Some(raw.path.as_str()));
            let reference = inst.and_then(|p| p.child("reference")).and_then(|r| r.text(1)).or_else(|| prop(s, "Reference")).unwrap_or("?").to_string();
            let unit = inst.and_then(|p| p.child("unit")).and_then(|u| u.f64(1)).or_else(|| s.child("unit").and_then(|u| u.f64(1))).unwrap_or(1.0) as u32;
            let style = s.child("convert").or_else(|| s.child("body_style")).and_then(|c| c.f64(1)).unwrap_or(1.0) as u32;
            let power = lib.child("power").is_some() || body.child("power").is_some();
            let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
            let mut grow = |(px, py): (f64, f64)| {
                bb = [bb[0].min(px), bb[1].min(py), bb[2].max(px), bb[3].max(py)];
            };
            let mut pins = Vec::new();
            let mut pin_nodes = Vec::new();
            for u in units(body, unit, style) {
                for it in u.items().iter().skip(1) {
                    for p in item_points(it) {
                        grow(place.map(p.0, p.1));
                    }
                    if it.head() == "pin" {
                        let (px, py, pa) = at3(it);
                        let len = it.child("length").map(|l| num(l, 1)).unwrap_or(0.0);
                        let (ex, ey) = (px + len * pa.to_radians().cos(), py + len * pa.to_radians().sin());
                        let (qx, qy) = place.map(px, py);
                        grow((qx, qy));
                        grow(place.map(ex, ey));
                        let number = it.child("number").and_then(|n| n.text(1)).unwrap_or("").to_string();
                        let name = it.child("name").and_then(|n| n.text(1)).unwrap_or("").to_string();
                        let node = point(&mut joins, si, qx, qy);
                        // A power input pin names a net that is the same everywhere: a power
                        // symbol's by the symbol's value, a hidden one on a part by the pin's name.
                        // Other pins of power symbols (PWR_FLAG's output) join nothing by name.
                        if it.text(1) == Some("power_in") && (power || hidden(it)) {
                            let v = if power { prop(s, "Value").unwrap_or("").to_string() } else { name.clone() };
                            let n = *named.entry(format!("\u{1}{v}")).or_insert(node);
                            joins.join(node, n);
                        }
                        pins.push(Pin { x: qx, y: qy, number, name, hidden: hidden(it), net: 0, kind: it.text(1).unwrap_or("").to_string() });
                        pin_nodes.push(node);
                    }
                }
            }
            if !bb[0].is_finite() {
                bb = [x - 1.0, y - 1.0, x + 1.0, y + 1.0];
            }
            let fields: Vec<(String, String)> = s
                .children("property")
                .filter(|p| !p.is_private())
                .filter_map(|p| Some((p.prop_name()?.to_string(), p.prop_value()?.to_string())))
                .filter(|(k, v)| !v.is_empty() && !matches!(k.as_str(), "Reference" | "Value" | "Footprint" | "Description"))
                .collect();
            sheet.symbols.push(Symbol {
                reference,
                value: prop(s, "Value").unwrap_or("").to_string(),
                footprint: prop(s, "Footprint").unwrap_or("").to_string(),
                lib_id,
                unit,
                power,
                dnp: s.child("dnp").is_some_and(|d| d.text(1) == Some("yes")),
                fields,
                bbox: bb,
                pins,
            });
            nd.pins.push(pin_nodes);
        }

        for w in r.children("wire") {
            let pts: Vec<(f64, f64)> = w.child("pts").map(|p| p.children("xy").map(|xy| (num(xy, 1), num(xy, 2))).collect()).unwrap_or_default();
            if pts.len() < 2 {
                continue;
            }
            let (a, b) = (pts[0], pts[pts.len() - 1]);
            let na = point(&mut joins, si, a.0, a.1);
            let nb = point(&mut joins, si, b.0, b.1);
            joins.join(na, nb);
            sheet.wires.push(Wire { a, b, net: 0 });
            nd.wires.push(na);
        }
        for c in r.children("no_connect") {
            let (x, y, _) = at3(c);
            sheet.no_connects.push((x, y));
        }
        for j in r.children("junction") {
            let (x, y, _) = at3(j);
            nd.junctions.push(point(&mut joins, si, x, y));
            sheet.junctions.push((x, y, 0));
        }
        for (head, kind) in [("label", "local"), ("global_label", "global"), ("hierarchical_label", "hierarchical")] {
            for l in r.children(head) {
                let (x, y, _) = at3(l);
                let text = l.text(1).unwrap_or("").to_string();
                let node = point(&mut joins, si, x, y);
                // Local and hierarchical labels of the same text on one sheet are one net.
                let key = match kind {
                    "global" => format!("\u{1}{text}"),
                    _ => format!("{si}\u{2}{text}"),
                };
                let n = *named.entry(key).or_insert(node);
                joins.join(node, n);
                labels_for_names.push((kind, si, text.clone(), node));
                if kind == "hierarchical" {
                    hier.push((si, text.clone(), node));
                }
                nd.labels.push(node);
                sheet.labels.push(Label { text, kind, x, y, net: 0 });
            }
        }
        for sh in r.children("sheet") {
            let (x, y, _) = at3(sh);
            let size = sh.child("size").map(|s| (num(s, 1), num(s, 2))).unwrap_or((0.0, 0.0));
            let uuid = sh.child("uuid").and_then(|u| u.text(1)).unwrap_or("");
            let path = format!("{}/{uuid}", raw.path);
            let mut pins = Vec::new();
            let mut pn = Vec::new();
            for p in sh.children("pin") {
                let (px, py, _) = at3(p);
                let name = p.text(1).unwrap_or("").to_string();
                let node = point(&mut joins, si, px, py);
                box_links.push((path.clone(), name.clone(), node));
                pins.push((name, px, py, 0));
                pn.push(node);
            }
            sheet.boxes.push(SheetBox {
                name: prop(sh, "Sheetname").or_else(|| prop(sh, "Sheet name")).unwrap_or("").to_string(),
                file: prop(sh, "Sheetfile").or_else(|| prop(sh, "Sheet file")).unwrap_or("").to_string(),
                path,
                at: [x, y, x + size.0, y + size.1],
                pins,
            });
            nd.box_pins.push(pn);
        }

        // Anything that ends on a wire's middle is on that wire.
        let mut ends: Vec<((f64, f64), usize)> = Vec::new();
        for (s, pn) in sheet.symbols.iter().zip(&nd.pins) {
            for (p, n) in s.pins.iter().zip(pn) {
                ends.push(((p.x, p.y), *n));
            }
        }
        for (w, n) in sheet.wires.iter().zip(&nd.wires) {
            ends.push((w.a, *n));
            ends.push((w.b, *n));
        }
        for (l, n) in sheet.labels.iter().zip(&nd.labels) {
            ends.push(((l.x, l.y), *n));
        }
        for (j, n) in sheet.junctions.iter().zip(&nd.junctions) {
            ends.push(((j.0, j.1), *n));
        }
        for (b, pn) in sheet.boxes.iter().zip(&nd.box_pins) {
            for (p, n) in b.pins.iter().zip(pn) {
                ends.push(((p.1, p.2), *n));
            }
        }
        for (w, wn) in sheet.wires.iter().zip(&nd.wires) {
            for (p, n) in &ends {
                if on_segment(*p, w.a, w.b) {
                    joins.join(*n, *wn);
                }
            }
        }
        sheets.push(sheet);
        nodes.push(nd);
    }
    // A sheet box's pin and the hierarchical label of the same name inside the sheet it opens.
    let by_path: HashMap<&str, usize> = sheets.iter().enumerate().map(|(i, s)| (s.path.as_str(), i)).collect();
    for (path, name, node) in &box_links {
        if let Some(&si) = by_path.get(path.as_str()) {
            for (s, t, n) in &hier {
                if *s == si && t == name {
                    joins.join(*node, *n);
                }
            }
        }
    }

    // Names: KiCad's, by a pin on the net; else from a label or power symbol on it.
    let mut by_pin: HashMap<(String, String), String> = HashMap::new();
    let mut kicad_names = false;
    if kicad {
        if let Ok(net) = crate::import::netlist(&root_file) {
            kicad_names = true;
            for n in net.child("nets").into_iter().flat_map(|n| n.children("net")) {
                let name = n.child("name").and_then(|v| v.text(1)).unwrap_or("").to_string();
                for node in n.children("node") {
                    if let (Some(r), Some(p)) = (node.child("ref").and_then(|v| v.text(1)), node.child("pin").and_then(|v| v.text(1))) {
                        by_pin.insert((r.to_string(), p.to_string()), name.clone());
                    }
                }
            }
        }
    }
    let mut group_name: HashMap<usize, String> = HashMap::new();
    for (sheet, nd) in sheets.iter().zip(&nodes) {
        for (s, pn) in sheet.symbols.iter().zip(&nd.pins) {
            for (p, n) in s.pins.iter().zip(pn) {
                if let Some(name) = by_pin.get(&(s.reference.clone(), p.number.clone())) {
                    let g = joins.find(*n);
                    group_name.entry(g).or_insert_with(|| name.clone());
                }
            }
        }
    }
    // Without KiCad's names, as KiCad picks among the names on a net: power and global labels by
    // their text, then local labels before hierarchical ones, the sheet nearest the top first,
    // by the sheet's path and the text; the rest after a pin on them.
    let mut best: HashMap<usize, ((u8, usize, String), String)> = HashMap::new();
    let mut offer = |g: usize, rank: (u8, usize, String), name: String| {
        if best.get(&g).is_none_or(|(r, _)| rank < *r) {
            best.insert(g, (rank, name));
        }
    };
    for (key, node) in &named {
        if let Some(t) = key.strip_prefix('\u{1}') {
            offer(joins.find(*node), (0, 0, t.to_string()), t.to_string());
        }
    }
    for (kind, si, text, node) in &labels_for_names {
        if *kind == "global" {
            continue;
        }
        let p: String = sheets[*si].names.iter().map(|n| format!("/{n}")).collect();
        let name = format!("{p}/{text}");
        let rank = if *kind == "local" { 1 } else { 2 };
        offer(joins.find(*node), (rank, sheets[*si].names.len(), name.clone()), name);
    }
    for (g, (_, name)) in best {
        group_name.entry(g).or_insert(name);
    }
    for (sheet, nd) in sheets.iter().zip(&nodes) {
        for (s, pn) in sheet.symbols.iter().zip(&nd.pins) {
            if s.power {
                continue;
            }
            for (p, n) in s.pins.iter().zip(pn) {
                let g = joins.find(*n);
                group_name.entry(g).or_insert_with(|| format!("Net-({}-Pad{})", s.reference, p.number));
            }
        }
    }
    let mut nets = vec![String::new()];
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut net_of = |joins: &mut Joins, node: usize| -> usize {
        let g = joins.find(node);
        match group_name.get(&g) {
            Some(name) => *index.entry(name.clone()).or_insert_with(|| {
                nets.push(name.clone());
                nets.len() - 1
            }),
            None => 0,
        }
    };
    for (sheet, nd) in sheets.iter_mut().zip(&nodes) {
        for (s, pn) in sheet.symbols.iter_mut().zip(&nd.pins) {
            for (p, n) in s.pins.iter_mut().zip(pn) {
                p.net = net_of(&mut joins, *n);
            }
        }
        for (w, n) in sheet.wires.iter_mut().zip(&nd.wires) {
            w.net = net_of(&mut joins, *n);
        }
        for (j, n) in sheet.junctions.iter_mut().zip(&nd.junctions) {
            j.2 = net_of(&mut joins, *n);
        }
        for (l, n) in sheet.labels.iter_mut().zip(&nd.labels) {
            l.net = net_of(&mut joins, *n);
        }
        for (b, pn) in sheet.boxes.iter_mut().zip(&nd.box_pins) {
            for (p, n) in b.pins.iter_mut().zip(pn) {
                p.3 = net_of(&mut joins, *n);
            }
        }
    }
    Ok(Schematic { root: root_file, sheets, nets, kicad_names })
}

/// Pins with nothing at them: no wire, label, other pin or no-connect mark. A few are a fault of
/// the schematic; many tell that the symbols were not placed as KiCad places them. A pin whose
/// electrical type is no_connect is meant to be left so, as KiCad's check leaves it.
pub fn loose_pins(s: &Schematic) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for sh in &s.sheets {
        let mut spots: HashMap<(i64, i64), usize> = HashMap::new();
        let k = |x: f64, y: f64| ((x * 1000.0).round() as i64, (y * 1000.0).round() as i64);
        for y in &sh.symbols {
            for p in &y.pins {
                *spots.entry(k(p.x, p.y)).or_default() += 1;
            }
        }
        for w in &sh.wires {
            *spots.entry(k(w.a.0, w.a.1)).or_default() += 1;
            *spots.entry(k(w.b.0, w.b.1)).or_default() += 1;
        }
        for l in &sh.labels {
            *spots.entry(k(l.x, l.y)).or_default() += 1;
        }
        for c in &sh.no_connects {
            *spots.entry(k(c.0, c.1)).or_default() += 1;
        }
        for y in &sh.symbols {
            for p in y.pins.iter().filter(|p| !p.hidden && p.kind != "no_connect") {
                let alone = spots.get(&k(p.x, p.y)).copied().unwrap_or(0) <= 1 && !sh.wires.iter().any(|w| on_segment((p.x, p.y), w.a, w.b));
                if alone {
                    out.push((sh.names.join("/"), y.reference.clone(), p.number.clone()));
                }
            }
        }
    }
    out
}

/// Wires of two nets that go across each other: the sheet, the place and the two nets. Wires
/// that cross are not joined, and are hard to read: a drawing is better without them.
pub fn crossings(s: &Schematic) -> Vec<(String, (f64, f64), String, String)> {
    let inside = |v: f64, a: f64, b: f64| v > a.min(b) + 0.01 && v < a.max(b) - 0.01;
    let mut out = Vec::new();
    for sh in &s.sheets {
        let level: Vec<&Wire> = sh.wires.iter().filter(|w| (w.a.1 - w.b.1).abs() < 0.01).collect();
        for u in sh.wires.iter().filter(|w| (w.a.0 - w.b.0).abs() < 0.01 && (w.a.1 - w.b.1).abs() >= 0.01) {
            for l in &level {
                if l.net != u.net && inside(u.a.0, l.a.0, l.b.0) && inside(l.a.1, u.a.1, u.b.1) {
                    let name = |n: usize| s.nets.get(n).map(|t| t.trim_start_matches('/').to_string()).unwrap_or_default();
                    out.push((sh.names.join("/"), (u.a.0, l.a.1), name(l.net), name(u.net)));
                }
            }
        }
    }
    out
}

/// Labels joined to nothing on their sheet: no pin, wire or other item at them nor a wire through
/// them (KiCad's dangling label). Left so when what they were on was taken away. Sheet path, text,
/// kind, place.
pub fn loose_labels(s: &Schematic) -> Vec<(String, String, &'static str, (f64, f64))> {
    let mut out = Vec::new();
    for sh in &s.sheets {
        let k = |x: f64, y: f64| ((x * 1000.0).round() as i64, (y * 1000.0).round() as i64);
        let mut spots: HashMap<(i64, i64), usize> = HashMap::new();
        for y in &sh.symbols {
            for p in &y.pins {
                *spots.entry(k(p.x, p.y)).or_default() += 1;
            }
        }
        for w in &sh.wires {
            *spots.entry(k(w.a.0, w.a.1)).or_default() += 1;
            *spots.entry(k(w.b.0, w.b.1)).or_default() += 1;
        }
        for b in &sh.boxes {
            for p in &b.pins {
                *spots.entry(k(p.1, p.2)).or_default() += 1;
            }
        }
        for l in &sh.labels {
            let here = spots.get(&k(l.x, l.y)).copied().unwrap_or(0);
            if here == 0 && !sh.wires.iter().any(|w| on_segment((l.x, l.y), w.a, w.b)) {
                out.push((sh.names.join("/"), l.text.clone(), l.kind, (l.x, l.y)));
            }
        }
    }
    out
}

/// The name kicad-cli gives a sheet's picture: the top file's name, then the sheet names down to
/// it, joined by `-`.
pub fn svg_name(root: &Path, sheet: &Sheet) -> String {
    let stem = root.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let mut s = stem;
    for n in &sheet.names {
        s.push('-');
        s.push_str(n);
    }
    let clean: String = s.chars().map(|c| if c.is_alphanumeric() || "-_. ".contains(c) { c } else { '_' }).collect();
    format!("{clean}.svg")
}

/// Every sheet drawn by KiCad into `dir`, one SVG a sheet.
pub fn draw(root: &Path, dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for e in std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
        if e.path().extension().is_some_and(|x| x == "svg") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    crate::kicad::run_cli(&["sch", "export", "svg", "-o", &dir.to_string_lossy(), &root.to_string_lossy()])?;
    Ok(())
}

fn r3(v: f64) -> Json {
    ((v * 1000.0).round() / 1000.0).into()
}

impl Schematic {
    pub fn to_json(&self, svg_dir: Option<&Path>) -> Json {
        let sheets = self
            .sheets
            .iter()
            .map(|s| {
                let svg = svg_dir.map(|d| {
                    let want = svg_name(&self.root, s);
                    let p = d.join(&want);
                    if p.exists() {
                        want
                    } else {
                        // Spelled otherwise by KiCad: the file whose name, its odd letters aside, is the same.
                        let plain = |t: &str| t.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
                        std::fs::read_dir(d).ok().into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).find(|f| plain(f) == plain(&want)).unwrap_or(want)
                    }
                });
                Json::obj(vec![
                    ("path", s.path.as_str().into()),
                    ("names", Json::Arr(s.names.iter().map(|n| n.as_str().into()).collect())),
                    ("file", s.file.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default().into()),
                    ("page", s.page.as_str().into()),
                    ("paper", Json::Arr(vec![r3(s.paper[0]), r3(s.paper[1])])),
                    ("title", s.title.as_str().into()),
                    ("svg", svg.map(Json::from).unwrap_or(Json::Null)),
                    (
                        "symbols",
                        Json::Arr(
                            s.symbols
                                .iter()
                                .map(|y| {
                                    Json::obj(vec![
                                        ("ref", y.reference.as_str().into()),
                                        ("value", y.value.as_str().into()),
                                        ("footprint", y.footprint.as_str().into()),
                                        ("package", crate::package::json(&y.footprint)),
                                        ("lib", y.lib_id.as_str().into()),
                                        ("unit", (y.unit as usize).into()),
                                        ("power", y.power.into()),
                                        ("dnp", y.dnp.into()),
                                        ("fields", Json::Arr(y.fields.iter().map(|(k, v)| Json::Arr(vec![k.as_str().into(), v.as_str().into()])).collect())),
                                        ("bbox", Json::Arr(y.bbox.iter().map(|v| r3(*v)).collect())),
                                        // [x, y, number, name, net, hidden]
                                        ("pins", Json::Arr(y.pins.iter().map(|p| Json::Arr(vec![r3(p.x), r3(p.y), p.number.as_str().into(), p.name.as_str().into(), p.net.into(), p.hidden.into()])).collect())),
                                    ])
                                })
                                .collect(),
                        ),
                    ),
                    ("wires", Json::Arr(s.wires.iter().map(|w| Json::Arr(vec![r3(w.a.0), r3(w.a.1), r3(w.b.0), r3(w.b.1), w.net.into()])).collect())),
                    ("junctions", Json::Arr(s.junctions.iter().map(|j| Json::Arr(vec![r3(j.0), r3(j.1), j.2.into()])).collect())),
                    ("labels", Json::Arr(s.labels.iter().map(|l| Json::Arr(vec![l.text.as_str().into(), l.kind.into(), r3(l.x), r3(l.y), l.net.into()])).collect())),
                    (
                        "boxes",
                        Json::Arr(
                            s.boxes
                                .iter()
                                .map(|b| {
                                    Json::obj(vec![
                                        ("name", b.name.as_str().into()),
                                        ("file", b.file.as_str().into()),
                                        ("path", b.path.as_str().into()),
                                        ("at", Json::Arr(b.at.iter().map(|v| r3(*v)).collect())),
                                        ("pins", Json::Arr(b.pins.iter().map(|p| Json::Arr(vec![p.0.as_str().into(), r3(p.1), r3(p.2), p.3.into()])).collect())),
                                    ])
                                })
                                .collect(),
                        ),
                    ),
                ])
            })
            .collect();
        Json::obj(vec![
            ("root", self.root.to_string_lossy().to_string().into()),
            ("kicad_names", self.kicad_names.into()),
            ("nets", Json::Arr(self.nets.iter().map(|n| n.as_str().into()).collect())),
            ("sheets", Json::Arr(sheets)),
        ])
    }
}

/// Nets that an edit joined: pins that were on different nets before (or on none) and are on one
/// now, and pins in `moved` (REF.PIN on the sheet named) that ended on a net with pins that were
/// not moved. Each as a line naming the nets and a pin of each.
pub fn joined(before: &Schematic, after: &Schematic, sheet: &str, moved: &[String]) -> Vec<String> {
    use std::collections::HashMap;
    let key = |sh: &Sheet, y: &Symbol, q: &Pin| (sh.names.join("/"), format!("{}.{}", y.reference, q.number));
    let mut was: HashMap<(String, String), String> = HashMap::new();
    for sh in &before.sheets {
        for y in sh.symbols.iter().filter(|y| !y.power) {
            for q in &y.pins {
                let k = key(sh, y, q);
                let name = if q.net == 0 { format!("(nothing at {})", k.1) } else { before.nets[q.net].clone() };
                was.insert(k, name);
            }
        }
    }
    let mut groups: HashMap<usize, Vec<(String, String)>> = HashMap::new();
    for sh in &after.sheets {
        for y in sh.symbols.iter().filter(|y| !y.power) {
            for q in y.pins.iter().filter(|q| q.net != 0) {
                groups.entry(q.net).or_default().push(key(sh, y, q));
            }
        }
    }
    let mut out = Vec::new();
    let mut ids: Vec<&usize> = groups.keys().collect();
    ids.sort();
    for id in ids {
        let pins = &groups[id];
        let is_moved = |k: &(String, String)| k.0 == sheet && moved.contains(&k.1);
        // Untouched pins that were here before, by the net they were on.
        let mut from: Vec<(&String, &String)> = pins.iter().filter(|k| !is_moved(k)).filter_map(|k| was.get(k).map(|n| (n, &k.1))).collect();
        from.sort();
        from.dedup_by(|a, b| a.0 == b.0);
        let name = &after.nets[*id];
        if from.len() > 1 {
            out.push(format!("{name} now joins {}", from.iter().map(|(n, p)| format!("{n} ({p})")).collect::<Vec<_>>().join(" and ")));
        }
        let mv: Vec<&String> = pins.iter().filter(|k| is_moved(k)).map(|k| &k.1).collect();
        if !mv.is_empty() && !from.is_empty() {
            out.push(format!("{} ended on {} with {}", mv.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(","), from[0].0, from[0].1));
        }
    }
    out
}

/// Where on one sheet a change made something touch what was there before: a pin, wire or
/// label that is new or moved, at a point of, or on the run of, one that stayed. Each as
/// "at (x, y): what came meets what stood (its net before)"; `only` keeps those whose standing
/// side was on one of the nets named (empty: all), at most `most` of them.
pub fn touches(before: &Schematic, after: &Schematic, path: &str, only: &[String], most: usize) -> Vec<String> {
    let (Some(b), Some(a)) = (before.sheets.iter().find(|s| s.path == path), after.sheets.iter().find(|s| s.path == path)) else {
        return Vec::new();
    };
    let k = |p: (f64, f64)| ((p.0 * 100.0).round() as i64, (p.1 * 100.0).round() as i64);
    let on_run = |p: (f64, f64), w: &Wire| {
        let e = 0.01;
        let (x0, x1) = (w.a.0.min(w.b.0), w.a.0.max(w.b.0));
        let (y0, y1) = (w.a.1.min(w.b.1), w.a.1.max(w.b.1));
        let inside = p.0 >= x0 - e && p.0 <= x1 + e && p.1 >= y0 - e && p.1 <= y1 + e;
        let straight = (w.a.0 - w.b.0).abs() < e && (p.0 - w.a.0).abs() < e || (w.a.1 - w.b.1).abs() < e && (p.1 - w.a.1).abs() < e;
        inside && straight && k(p) != k(w.a) && k(p) != k(w.b)
    };
    // What a sheet holds, as (what, points, wire if one, net).
    type Thing = (String, Vec<(f64, f64)>, Option<Wire>, usize);
    let things = |s: &Sheet| -> Vec<Thing> {
        let mut v: Vec<Thing> = Vec::new();
        for y in s.symbols.iter().filter(|y| !y.power) {
            for q in &y.pins {
                v.push((format!("pin {}.{}", y.reference, q.number), vec![(q.x, q.y)], None, q.net));
            }
        }
        for w in &s.wires {
            v.push(("a wire".to_string(), vec![w.a, w.b], Some(w.clone()), w.net));
        }
        for l in &s.labels {
            v.push((format!("label {}", l.text), vec![(l.x, l.y)], None, l.net));
        }
        v
    };
    let same = |x: &Thing, y: &Thing| x.0 == y.0 && x.1.len() == y.1.len() && (x.1.iter().zip(&y.1).all(|(p, q)| k(*p) == k(*q)) || x.1.iter().rev().zip(&y.1).all(|(p, q)| k(*p) == k(*q)));
    let old = things(b);
    let new = things(a);
    let stayed: Vec<&Thing> = old.iter().filter(|o| new.iter().any(|n| same(o, n))).collect();
    let came: Vec<&Thing> = new.iter().filter(|n| !old.iter().any(|o| same(o, n))).collect();
    let net_of = |t: &Thing| before.nets.get(t.3).cloned().unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    for c in &came {
        for s in &stayed {
            let mut at: Option<(f64, f64)> = None;
            for p in &c.1 {
                if s.1.iter().any(|q| k(*q) == k(*p)) || s.2.as_ref().is_some_and(|w| on_run(*p, w)) {
                    at = Some(*p);
                }
            }
            if at.is_none() {
                if let Some(w) = &c.2 {
                    at = s.1.iter().find(|q| on_run(**q, w)).copied();
                }
            }
            let Some(p) = at else { continue };
            let n = net_of(s);
            if !only.is_empty() && !only.contains(&n) {
                continue;
            }
            let line = format!("at ({}, {}): {} meets {} of {}", crate::sexpr::fmt_num(p.0), crate::sexpr::fmt_num(p.1), c.0, s.0, if n.is_empty() { "no net".to_string() } else { n });
            if !out.contains(&line) {
                out.push(line);
            }
            if out.len() >= most {
                return out;
            }
        }
    }
    out
}
