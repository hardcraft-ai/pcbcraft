// SPDX-License-Identifier: Apache-2.0
//! Net classes: the nets of a board sorted by what they carry, each kind with the track it needs.
//!
//! What a net is (one half of a pair, a radio line, a supply for so many amperes, a plain
//! signal) is a judgement, made by a person or by their AI from the schematic. This module does
//! the clerical work around the judgement. It lists the nets with what can be seen of them
//! (`digest`), and it writes a decision down where KiCad and the router both read it: classes
//! and their members in the project file (`write_project`), lengths that must agree as design
//! rules beside it (`rules`), so that KiCad's own check holds the board to the same figures.
//!
//! Parts are sorted the same way, into component classes (`PartSpec`): radio, analog, fast
//! digital, and the parts that stand with a foot in two of them. A class of parts may wish to
//! stand apart from another, and the placer keeps that where there is room.

use crate::board::{Board, PadKind};
use crate::geom::Pt;
use std::collections::HashMap;
use crate::json::Json;
use crate::kicad::glob;

/// Nets whose routed lengths must agree: a pair, or a bundle clocked together.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub nets: Vec<String>,
    /// The longest and the shortest may differ by this much, mm.
    pub within: f64,
}

/// Nets held to a length against a clock's (PCB-425): each between the clock's length plus
/// `from` and plus `to`, the clock's length that of the shortest of its nets. DDR3 address and
/// control: `"against": [{"nets": ["/DDR_A*"], "clock": ["/DDR_CK_P", "/DDR_CK_N"], "from": -5,
/// "to": 0}]`, Clock(min) − 5 mm … Clock(min).
#[derive(Clone, Debug, PartialEq)]
pub struct Against {
    pub nets: Vec<String>,
    pub clock: Vec<String>,
    pub from: f64,
    pub to: f64,
}

/// One class as it is asked for. What is left open is taken from the Default class.
#[derive(Clone, Debug, Default)]
pub struct ClassSpec {
    pub name: String,
    pub track_width: Option<f64>,
    pub clearance: Option<f64>,
    /// The clearance among the class's own nets, where that is to be less than its clearance
    /// to everything else.
    pub among: Option<f64>,
    pub via_diameter: Option<f64>,
    pub via_drill: Option<f64>,
    pub diff_pair_width: Option<f64>,
    pub diff_pair_gap: Option<f64>,
    /// Net names; `*` and `?` stand for any run of characters and any one.
    pub nets: Vec<String>,
    pub matches: Vec<Match>,
    /// Lengths held against a clock's.
    pub against: Vec<Against>,
    /// Classes this one should keep away from where there is room, and by how much, mm.
    pub apart: Vec<(String, f64)>,
    /// The copper layers its tracks are kept to; empty: any.
    pub layers: Vec<String>,
    /// No vias on its nets: `"vias": 0`.
    pub no_vias: bool,
    /// The impedance of one track the class is held to, ohm: its width follows from the build-up.
    pub z0: Option<f64>,
    /// The differential impedance of a pair, ohm, at the class's pair gap (0.2 mm when none).
    pub zdiff: Option<f64>,
    /// With `z0`: ground poured beside the track on its own layer, this far from it, mm.
    pub coplanar: Option<f64>,
    /// The reasoning, kept with the class for whoever reviews it.
    pub why: String,
}

/// The pair gap taken when a class asks for a differential impedance and names no gap, mm.
pub const PAIR_GAP: f64 = 0.2;

impl ClassSpec {
    /// The class is held to an impedance: its widths are worked out from the build-up.
    pub fn has_impedance(&self) -> bool {
        self.z0.is_some() || self.zdiff.is_some()
    }

    /// The copper layer its impedance is worked out for: the first it is kept to, else the
    /// first layer of the board that is not a plane.
    pub fn impedance_layer(&self, layers: &[String], planes: u32) -> Option<usize> {
        match self.layers.first() {
            Some(l) => layers.iter().position(|x| x == l),
            None => (0..layers.len()).find(|&i| planes & (1 << i) == 0),
        }
    }
}

/// Work out the widths of the classes held to an impedance, from the build-up the board will be
/// made with: the track width for `z0`, the pair's width (and the track width with it) for
/// `zdiff`. What it found, a line for each such class, for the user.
pub fn fit_impedance(specs: &mut [ClassSpec], stack: &crate::maker::Stackup, planes: u32, layers: &[String]) -> Vec<String> {
    use crate::calc::{self, Line};
    let mut said = Vec::new();
    for s in specs.iter_mut().filter(|s| s.has_impedance()) {
        let Some(l) = s.impedance_layer(layers, planes) else {
            said.push(format!("{}: kept to {}, which this board has not", s.name, s.layers.join(" ")));
            continue;
        };
        let Some(seat) = calc::seat(stack, l, planes) else {
            said.push(format!("{}: {} has no plane to be referred to, no width for an impedance", s.name, layers[l]));
            continue;
        };
        let refs: Vec<&str> = seat.refs.iter().map(|&r| layers[r].as_str()).collect();
        let over = match seat.line {
            Line::Microstrip { .. } => format!("over {}", refs[0]),
            Line::Stripline { .. } => format!("between {}", refs.join(" and ")),
        };
        let assumed = if seat.assumed { " (no plane in the board: the copper beside taken as one)" } else { "" };
        let round = |w: f64| (w * 1000.0).round() / 1000.0;
        if let Some(target) = s.zdiff {
            let gap = s.diff_pair_gap.unwrap_or(PAIR_GAP);
            match calc::width_for(|w| seat.zdiff(w, gap), target, 0.05, 5.0) {
                Some(w) => {
                    let w = round(w);
                    s.diff_pair_width = Some(w);
                    s.diff_pair_gap = Some(gap);
                    if s.z0.is_none() {
                        s.track_width = Some(w);
                    }
                    said.push(format!("{}: {target} ohm pair on {} {over}: {w:.3} mm at {gap} mm gap{assumed}", s.name, layers[l]));
                }
                None => said.push(format!("{}: no width between 0.05 and 5 mm gives a {target} ohm pair at {gap} mm gap on {}", s.name, layers[l])),
            }
        }
        if let Some(target) = s.z0 {
            let w = match s.coplanar {
                Some(g) => calc::width_for(|w| seat.z0_coplanar(w, g).unwrap_or(0.0), target, 0.05, 5.0),
                None => calc::width_for(|w| seat.z0(w), target, 0.05, 5.0),
            };
            let beside = s.coplanar.map(|g| format!(", ground {g} mm beside")).unwrap_or_default();
            match w {
                Some(w) => {
                    let w = round(w);
                    s.track_width = Some(w);
                    said.push(format!("{}: {target} ohm on {} {over}{beside}: {w:.3} mm{assumed}", s.name, layers[l]));
                }
                None => said.push(format!("{}: no width between 0.05 and 5 mm gives {target} ohm on {}{beside}", s.name, layers[l])),
            }
        }
    }
    said
}

const IMPEDANCE: &str = "pcbcraft impedance ";

/// The rule that keeps a class's impedance target in the design rules file, and gives KiCad the
/// width on its layer.
fn impedance_rule(c: &ClassSpec, layer: &str) -> String {
    let mut what = Vec::new();
    if let Some(z) = c.zdiff {
        what.push(format!("zdiff {z} gap {}", c.diff_pair_gap.unwrap_or(PAIR_GAP)));
    }
    if let Some(z) = c.z0 {
        what.push(format!("z0 {z}"));
        if let Some(g) = c.coplanar {
            what.push(format!("coplanar {g}"));
        }
    }
    let w = c.diff_pair_width.filter(|_| c.z0.is_none()).or(c.track_width).unwrap_or(0.2);
    format!(
        "(rule \"{IMPEDANCE}{} on {layer}: {}\"\n\t(layer \"{layer}\")\n\t(condition \"A.NetClass == '{}'\")\n\t(constraint track_width (opt {w:.4}mm)))\n",
        what.join(" "),
        c.name,
        c.name
    )
}

/// The impedance rules of the classes held to one, each on the layer its width is for.
pub fn impedance_rules(specs: &[ClassSpec], layers: &[String], planes: u32) -> String {
    specs.iter().filter(|c| c.has_impedance()).filter_map(|c| c.impedance_layer(layers, planes).map(|l| impedance_rule(c, &layers[l]))).collect()
}

/// The impedance targets a design rules file keeps, as classes with nothing else asked of them:
/// the name, the targets, the pair gap and the layer.
pub fn read_impedances(text: &str) -> Vec<ClassSpec> {
    rule_names(text)
        .into_iter()
        .filter_map(|n| {
            let (head, class) = n.strip_prefix(IMPEDANCE)?.rsplit_once(": ")?;
            let (what, layer) = head.rsplit_once(" on ")?;
            let words: Vec<&str> = what.split_whitespace().collect();
            let num = |k: &str| words.iter().position(|w| *w == k).and_then(|i| words.get(i + 1)).and_then(|v| v.parse::<f64>().ok());
            let c = ClassSpec { name: class.to_string(), zdiff: num("zdiff"), diff_pair_gap: num("gap"), z0: num("z0"), coplanar: num("coplanar"), layers: vec![layer.to_string()], ..Default::default() };
            c.has_impedance().then_some(c)
        })
        .collect()
}

/// Put the widths worked out anew into the impedance rules of a design rules file; every other
/// line stays as it is.
pub fn refit_rules(text: &str, specs: &[ClassSpec]) -> String {
    let mut out = String::new();
    let mut at: Option<&ClassSpec> = None;
    for line in text.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix(&format!("(rule \"{IMPEDANCE}")) {
            let class = rest.split('"').next().and_then(|r| r.rsplit_once(": ")).map(|(_, c)| c);
            at = specs.iter().find(|s| Some(s.name.as_str()) == class);
        }
        match (at, l.starts_with("(constraint track_width")) {
            (Some(c), true) => {
                let w = c.diff_pair_width.filter(|_| c.z0.is_none()).or(c.track_width).unwrap_or(0.2);
                out.push_str(&format!("\t(constraint track_width (opt {w:.4}mm)))\n"));
                at = None;
            }
            _ => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out
}

/// Read the classes asked for:
/// `{"classes": [{"name": "USB", "track_width": 0.2, "nets": ["/USB_P", "/USB_N"],
///   "pairs": [["/USB_P", "/USB_N"]], "within": 0.5, "why": "..."}]}`.
/// `pairs` with `within` is short for `"match": [{"nets": [...], "within": 0.5}]`, which also
/// takes bundles of more than two nets. `"apart": {"from": ["Fast"], "by": 1.0}` asks for the
/// class's tracks to keep that far from another class's where there is room. `"among": 1.25`
/// beside `"clearance": 5` makes the class keep 5 mm to everything else and 1.25 mm among its
/// own nets.
pub fn parse_specs(j: &Json) -> Result<Vec<ClassSpec>, String> {
    let list = j.get("classes").map(|c| c.as_arr()).filter(|c| !c.is_empty()).ok_or("no \"classes\" list in the file")?;
    let mut out = Vec::new();
    for c in list {
        let name = c.get("name").and_then(|n| n.as_str()).ok_or("a class without a name")?.to_string();
        let num = |k: &str| -> Result<Option<f64>, String> {
            match c.get(k) {
                None | Some(Json::Null) => Ok(None),
                Some(v) => v.as_f64().filter(|v| *v > 0.0).map(Some).ok_or_else(|| format!("class {name}: {k} must be a number of millimetres above 0")),
            }
        };
        let names = |v: &Json| -> Vec<String> { v.as_arr().iter().filter_map(|n| n.as_str().map(String::from)).collect() };
        let mut matches = Vec::new();
        for m in c.get("match").map(|m| m.as_arr()).unwrap_or(&[]) {
            let within = m.get("within").and_then(|w| w.as_f64()).filter(|w| *w > 0.0).ok_or_else(|| format!("class {name}: a match needs \"within\", the millimetres its nets may differ by"))?;
            matches.push(Match { nets: m.get("nets").map(names).unwrap_or_default(), within });
        }
        let mut against = Vec::new();
        for m in c.get("against").map(|m| m.as_arr()).unwrap_or(&[]) {
            let bad = |what: &str| format!("class {name}: \"against\" {what}: {{\"nets\": [...], \"clock\": [...], \"from\": -5, \"to\": 0}}, the lengths in mm beside the clock's");
            let nets = m.get("nets").map(names).filter(|v| !v.is_empty()).ok_or_else(|| bad("needs its nets"))?;
            let clock = m.get("clock").map(names).filter(|v| !v.is_empty()).ok_or_else(|| bad("needs the clock's nets"))?;
            let from = m.get("from").and_then(|v| v.as_f64()).ok_or_else(|| bad("needs from"))?;
            let to = m.get("to").and_then(|v| v.as_f64()).ok_or_else(|| bad("needs to"))?;
            if to <= from {
                return Err(bad("needs from below to"));
            }
            against.push(Against { nets, clock, from, to });
        }
        if let Some(pairs) = c.get("pairs") {
            let within = c.get("within").and_then(|w| w.as_f64()).filter(|w| *w > 0.0).ok_or_else(|| format!("class {name}: pairs need \"within\", the millimetres the two tracks may differ by"))?;
            for p in pairs.as_arr() {
                matches.push(Match { nets: names(p), within });
            }
        }
        let mut apart = Vec::new();
        if let Some(a) = c.get("apart") {
            let by = a.get("by").and_then(|w| w.as_f64()).filter(|w| *w > 0.0).ok_or_else(|| format!("class {name}: apart needs \"by\", the millimetres to keep"))?;
            let from = a.get("from").map(names).filter(|f| !f.is_empty()).ok_or_else(|| format!("class {name}: apart needs \"from\", the classes to keep away from"))?;
            apart.extend(from.into_iter().map(|f| (f, by)));
        }
        let no_vias = match c.get("vias") {
            None | Some(Json::Null) => false,
            Some(v) if v.as_f64() == Some(0.0) => true,
            Some(_) => return Err(format!("class {name}: \"vias\" can only be 0, for a class without vias")),
        };
        if let Some(m) = matches.iter().find(|m| m.nets.len() < 2) {
            return Err(format!("class {name}: a match needs two nets or more, got {:?}", m.nets));
        }
        let ohm = |k: &str| -> Result<Option<f64>, String> {
            match c.get(k) {
                None | Some(Json::Null) => Ok(None),
                Some(v) => v.as_f64().filter(|v| *v > 0.0).map(Some).ok_or_else(|| format!("class {name}: {k} must be a number of ohms above 0")),
            }
        };
        let (z0, zdiff) = (ohm("z0")?, ohm("zdiff")?);
        if c.get("coplanar").is_some() && z0.is_none() {
            return Err(format!("class {name}: coplanar is the gap to ground beside a track held to z0; give z0 too"));
        }
        out.push(ClassSpec {
            track_width: num("track_width")?,
            clearance: num("clearance")?,
            among: num("among")?,
            via_diameter: num("via_diameter")?,
            via_drill: num("via_drill")?,
            diff_pair_width: num("diff_pair_width")?,
            diff_pair_gap: num("diff_pair_gap")?,
            nets: c.get("nets").map(names).unwrap_or_default(),
            matches,
            against,
            apart,
            layers: c.get("layers").map(names).unwrap_or_default(),
            no_vias,
            z0,
            zdiff,
            coplanar: num("coplanar")?,
            why: c.get("why").and_then(|w| w.as_str()).unwrap_or("").to_string(),
            name,
        });
    }
    Ok(out)
}

/// A component class as it is asked for: the parts of one kind.
#[derive(Clone, Debug, Default)]
pub struct PartSpec {
    pub name: String,
    /// References; `*` and `?` stand for any run of characters and any one.
    pub parts: Vec<String>,
    /// Classes whose parts this one should stand away from where there is room, and by how
    /// much, mm.
    pub apart: Vec<(String, f64)>,
    /// The edge of the board these parts wish to stand at: top, bottom, left or right.
    pub edge: Option<String>,
    /// Named areas of the board (rule areas) these parts keep out of.
    pub out_of: Vec<String>,
    pub why: String,
}

/// The edges a class may wish for, as the board is seen from its front.
pub const EDGES: [&str; 4] = ["top", "bottom", "left", "right"];

/// A symbol field that puts parts together for placement: the parts with the same name are placed
/// as one group, round their anchor (the part bound to an edge if there is one, else a connector,
/// else the one of most pins). `none` keeps a part out of every group a placer would make on its own.
pub const GROUP_FIELD: &str = "PCBCraft Group";
/// A symbol field that binds a part to an edge of the board: one of `EDGES`.
pub const EDGE_FIELD: &str = "PCBCraft Edge";

/// The edge a part's own field binds it to, as an index into `EDGES`.
pub fn field_edge(part: &crate::board::Part) -> Option<u8> {
    let e = part.field(EDGE_FIELD)?.trim().to_ascii_lowercase();
    EDGES.iter().position(|x| *x == e).map(|k| k as u8)
}

/// The groups the parts' fields make, each with its anchor first. A group of one is none.
pub fn field_groups(board: &Board) -> Vec<(String, Vec<usize>)> {
    let mut g: std::collections::BTreeMap<String, Vec<usize>> = Default::default();
    for (i, p) in board.parts.iter().enumerate() {
        if let Some(n) = p.field(GROUP_FIELD).map(str::trim).filter(|n| !n.eq_ignore_ascii_case("none")) {
            g.entry(n.to_string()).or_default().push(i);
        }
    }
    g.into_iter()
        .filter(|(_, m)| m.len() >= 2)
        .map(|(n, mut m)| {
            m.sort_by_key(|&i| {
                let p = &board.parts[i];
                (field_edge(p).is_none(), !crate::groups::fixed_kind(&p.refdes), std::cmp::Reverse(p.pads.len()), p.refdes.clone())
            });
            (n, m)
        })
        .collect()
}

/// Read the component classes asked for:
/// `{"component_classes": [{"name": "Analog", "parts": ["U3", "R2?"],
///   "apart": {"from": ["Fast"], "by": 5.0}, "why": "..."}]}`. None is no mistake.
pub fn parse_part_specs(j: &Json) -> Result<Vec<PartSpec>, String> {
    let mut out = Vec::new();
    for c in j.get("component_classes").map(|c| c.as_arr()).unwrap_or(&[]) {
        let name = c.get("name").and_then(|n| n.as_str()).ok_or("a component class without a name")?.to_string();
        if name.contains('\'') || name.contains('"') {
            return Err(format!("component class {name}: a name without quotation marks, please"));
        }
        let names = |v: &Json| -> Vec<String> { v.as_arr().iter().filter_map(|n| n.as_str().map(String::from)).collect() };
        let mut apart = Vec::new();
        if let Some(a) = c.get("apart") {
            let by = a.get("by").and_then(|w| w.as_f64()).filter(|w| *w > 0.0).ok_or_else(|| format!("component class {name}: apart needs \"by\", the millimetres to keep"))?;
            let from = a.get("from").map(names).filter(|f| !f.is_empty()).ok_or_else(|| format!("component class {name}: apart needs \"from\", the classes to stand away from"))?;
            apart.extend(from.into_iter().map(|f| (f, by)));
        }
        let edge = c.get("edge").and_then(|e| e.as_str()).map(String::from);
        if let Some(e) = edge.as_deref().filter(|e| !EDGES.contains(e)) {
            return Err(format!("component class {name}: edge is one of {}, not {e}", EDGES.join(", ")));
        }
        let out_of = c.get("out_of").map(names).unwrap_or_default();
        if let Some(a) = out_of.iter().find(|a| a.contains('\'') || a.contains('"') || a.contains('/')) {
            return Err(format!("component class {name}: the area {a} has a quotation mark or a slash in its name"));
        }
        out.push(PartSpec { parts: c.get("parts").map(names).unwrap_or_default(), apart, edge, out_of, why: c.get("why").and_then(|w| w.as_str()).unwrap_or("").to_string(), name });
    }
    Ok(out)
}

/// Give the parts their component classes: a class asked for with parts is taken off every part
/// that had it and put on those named. Classes not asked for stay on the parts as they are.
/// Returns the parts changed and what is odd about the asking.
pub fn apply_parts(board: &mut Board, specs: &[PartSpec]) -> (Vec<usize>, Vec<String>) {
    let mut odd = Vec::new();
    let before: Vec<Vec<String>> = board.parts.iter().map(|p| p.classes.clone()).collect();
    for s in specs.iter().filter(|s| !s.parts.is_empty()) {
        for pattern in &s.parts {
            if !board.parts.iter().any(|p| takes(pattern, &p.refdes)) {
                odd.push(format!("component class {}: no part is called {pattern}", s.name));
            }
        }
        for part in board.parts.iter_mut() {
            part.classes.retain(|c| c != &s.name);
            if s.parts.iter().any(|p| takes(p, &part.refdes)) {
                part.classes.push(s.name.clone());
            }
        }
    }
    for s in specs {
        for (other, _) in &s.apart {
            if !specs.iter().any(|x| &x.name == other) && !board.parts.iter().any(|p| p.classes.contains(other)) {
                odd.push(format!("component class {}: asked to stand apart from {other}, and no part is of that class", s.name));
            }
            // A part cannot stand apart from itself.
            let both: Vec<&str> = board.parts.iter().filter(|p| p.classes.contains(&s.name) && p.classes.contains(other)).map(|p| p.refdes.as_str()).collect();
            if !both.is_empty() {
                odd.push(format!("component classes {} and {other} wish to stand apart, and {} {} in both", s.name, both.join(", "), if both.len() == 1 { "is" } else { "are" }));
            }
        }
    }
    let changed = (0..board.parts.len()).filter(|&i| board.parts[i].classes != before[i]).collect();
    (changed, odd)
}

/// The wishes of component classes as KiCad design rules: a warning where the courtyards of two
/// parts come nearer than wished.
pub fn part_rules(specs: &[PartSpec]) -> String {
    let mut s = String::new();
    for c in specs {
        for (other, by) in &c.apart {
            s.push_str(&format!(
                "(rule \"pcbcraft parts apart {by}: {} / {other}\"\n\t(severity warning)\n\t(condition \"A.hasComponentClass('{}') && B.hasComponentClass('{other}')\")\n\t(constraint courtyard_clearance (min {by}mm)))\n",
                c.name, c.name
            ));
        }
        // An area closed to a class is a rule KiCad knows too. A wished edge is not: it is
        // written as a remark, which KiCad passes over and the placer reads.
        for area in &c.out_of {
            s.push_str(&format!(
                "(rule \"pcbcraft parts out of: {} / {area}\"\n\t(severity warning)\n\t(condition \"A.hasComponentClass('{}') && A.intersectsArea('{area}')\")\n\t(constraint disallow footprint))\n",
                c.name, c.name
            ));
        }
        if let Some(e) = &c.edge {
            s.push_str(&format!("# pcbcraft parts edge {e}: {}\n", c.name));
        }
    }
    s
}

/// The areas closed to component classes that a design rules file carries: class and area.
pub fn read_part_out_ofs(text: &str) -> Vec<(String, String)> {
    text.lines().filter_map(|l| l.trim().strip_prefix("(rule \"pcbcraft parts out of: ")).filter_map(|r| r.strip_suffix('"')).filter_map(|r| r.split_once(" / ")).map(|(c, a)| (c.to_string(), a.to_string())).collect()
}

/// The edges wished by component classes that a design rules file carries: class and edge.
pub fn read_part_edges(text: &str) -> Vec<(String, String)> {
    text.lines().filter_map(|l| l.trim().strip_prefix("# pcbcraft parts edge ")).filter_map(|r| r.split_once(": ")).filter(|(e, _)| EDGES.contains(e)).map(|(e, c)| (c.to_string(), e.to_string())).collect()
}

/// The wishes for component classes to stand apart that a design rules file carries, as
/// `part_rules` wrote them.
pub fn read_part_aparts(text: &str) -> Vec<(String, String, f64)> {
    read_wishes(text, "(rule \"pcbcraft parts apart ")
}

/// Does a name as a class is asked for take this net? With `*` or `?` a wildcard, otherwise the
/// name itself.
/// The names of a match as the board's nets: a name with `*` or `?` stands for every net it
/// matches, in the board's order, as it does in a class's `nets`. A pattern that matches nothing
/// is kept, for `check` to name.
pub fn expand_matches(specs: &mut [ClassSpec], nets: &[String]) {
    let expand = |list: &[String]| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for asked in list {
            let hit: Vec<&String> = if asked.contains('*') || asked.contains('?') { nets.iter().skip(1).filter(|n| glob(asked, n)).collect() } else { Vec::new() };
            if hit.is_empty() && !out.contains(asked) {
                out.push(asked.clone());
            }
            for n in hit {
                if !out.contains(n) {
                    out.push(n.clone());
                }
            }
        }
        out
    };
    for s in specs.iter_mut() {
        for m in s.matches.iter_mut() {
            m.nets = expand(&m.nets);
        }
        for g in s.against.iter_mut() {
            g.clock = expand(&g.clock);
            let clock = g.clock.clone();
            g.nets = expand(&g.nets).into_iter().filter(|n| !clock.contains(n)).collect();
        }
    }
}

fn takes(asked: &str, net: &str) -> bool {
    if asked.contains('*') || asked.contains('?') {
        glob(asked, net)
    } else {
        asked == net
    }
}

/// A net name as a pattern that matches that name and no other. KiCad reads a pattern both as a
/// wildcard and as a regular expression, and `/D+` as an expression would also match `/DD`.
pub fn exact(name: &str) -> String {
    let mut s = String::new();
    for c in name.chars() {
        if "\\.+*?()[]{}|^$".contains(c) {
            s.push('\\');
        }
        s.push(c);
    }
    s
}

/// Write the classes into a KiCad project: each class with the figures given (a class of that
/// name already there keeps what is not given), and its nets as the class's patterns, in place
/// of the patterns it had. A class given without nets keeps its patterns; other classes and
/// their patterns are left alone.
pub fn write_project(project: &mut Json, specs: &[ClassSpec]) {
    let mut settings = project.get("net_settings").cloned().filter(|s| matches!(s, Json::Obj(_))).unwrap_or_else(|| Json::obj(vec![("meta", Json::obj(vec![("version", 4.0.into())]))]));
    let mut classes: Vec<Json> = settings.get("classes").map(|c| c.as_arr().to_vec()).unwrap_or_default();
    if classes.is_empty() {
        classes.push(Json::obj(vec![("name", "Default".into())]));
    }
    for s in specs {
        let at = classes.iter().position(|c| c.get("name").and_then(|n| n.as_str()) == Some(s.name.as_str())).unwrap_or_else(|| {
            let colour = "rgba(0, 0, 0, 0.000)";
            classes.push(Json::obj(vec![("name", s.name.as_str().into()), ("pcb_color", colour.into()), ("priority", (classes.len() - 1).into()), ("schematic_color", colour.into())]));
            classes.len() - 1
        });
        let fields = [
            ("track_width", s.track_width),
            ("clearance", s.clearance),
            ("via_diameter", s.via_diameter),
            ("via_drill", s.via_drill),
            ("diff_pair_width", s.diff_pair_width),
            ("diff_pair_gap", s.diff_pair_gap),
        ];
        for (k, v) in fields {
            if let Some(v) = v {
                classes[at].set(k, v.into());
            }
        }
    }
    // What KiCad gives every class and reads as zero when it is missing: a class with no wire
    // width draws its schematic wires with no line at all (KiCad 10).
    for c in classes.iter_mut() {
        for (k, v) in [("wire_width", 6.0), ("bus_width", 12.0), ("line_style", 0.0)] {
            if c.get(k).is_none() {
                c.set(k, v.into());
            }
        }
    }
    let mut patterns: Vec<Json> = settings.get("netclass_patterns").map(|p| p.as_arr().to_vec()).unwrap_or_default();
    // A class asked for with nets gets those in place of the ones it had. Without, it keeps them.
    patterns.retain(|p| !specs.iter().any(|s| s.name != "Default" && !s.nets.is_empty() && p.get("netclass").and_then(|n| n.as_str()) == Some(s.name.as_str())));
    // A net named outright for a class leaves the class that named it before: KiCad would
    // otherwise count it in both, and take its figures from the older one.
    let named: Vec<String> = specs.iter().filter(|s| s.name != "Default").flat_map(|s| s.nets.iter()).filter(|n| !n.contains('*') && !n.contains('?')).flat_map(|n| [n.clone(), exact(n)]).collect();
    patterns.retain(|p| !p.get("pattern").and_then(|x| x.as_str()).is_some_and(|x| named.iter().any(|n| n == x)));
    for s in specs.iter().filter(|s| s.name != "Default") {
        for n in &s.nets {
            let pattern = if n.contains('*') || n.contains('?') { n.clone() } else { exact(n) };
            patterns.push(Json::obj(vec![("netclass", s.name.as_str().into()), ("pattern", pattern.into())]));
        }
    }
    settings.set("classes", Json::Arr(classes));
    settings.set("netclass_patterns", Json::Arr(patterns));
    project.set("net_settings", settings);
}

const RULES_BEGIN: &str = "# pcbcraft: begin. What follows is written by pcbcraft classes, and written anew by it.";
const RULES_END: &str = "# pcbcraft: end";

/// The line that opens the part of a rules file written here.
fn begins(line: &str) -> bool {
    line.starts_with("# pcbcraft:") && line != RULES_END
}

/// The matches as KiCad design rules. KiCad's `skew` holds every net of a rule to the longest
/// of them.
pub fn rules(specs: &[ClassSpec]) -> String {
    let mut s = String::new();
    for (c, m) in specs.iter().flat_map(|c| c.matches.iter().map(move |m| (c, m))) {
        let cond: Vec<String> = m.nets.iter().map(|net| format!("A.NetName == '{net}'")).collect();
        s.push_str(&format!(
            "(rule \"pcbcraft match within {} in {}: {}\"\n\t(condition \"{}\")\n\t(constraint skew (max {:.4}mm)))\n",
            m.within,
            c.name,
            m.nets.join(" "),
            cond.join(" || "),
            m.within
        ));
    }
    // Against a clock: KiCad holds the nets to one another by the width of the window; the
    // window itself, beside the clock's length, pcbcraft's check and tune keep.
    for (c, g) in specs.iter().flat_map(|c| c.against.iter().map(move |g| (c, g))) {
        let cond: Vec<String> = g.nets.iter().map(|net| format!("A.NetName == '{net}'")).collect();
        s.push_str(&format!(
            "(rule \"pcbcraft against {} to {} of {} in {}\"\n\t(condition \"{}\")\n\t(constraint skew (max {:.4}mm)))\n",
            g.from,
            g.to,
            g.clock.join(" "),
            c.name,
            cond.join(" || "),
            g.to - g.from
        ));
        // And the clock with them (PCB-470): a whole group shorter than the clock than the
        // window allows, or the clock longer, is a skew from the longest that KiCad sees too.
        // Within the window both ways it holds no more than that; check and tune keep the rest.
        if !g.clock.is_empty() {
            let cond: Vec<String> = g.nets.iter().chain(g.clock.iter()).map(|net| format!("A.NetName == '{net}'")).collect();
            s.push_str(&format!(
                "(rule \"pcbcraft beside the clock {} in {}: {} to {}\"\n\t(condition \"{}\")\n\t(constraint skew (max {:.4}mm)))\n",
                g.clock.join(" "),
                c.name,
                g.from,
                g.to,
                cond.join(" || "),
                g.from.abs().max(g.to.abs())
            ));
        }
    }
    // Layers and vias, as rules KiCad's own check keeps too.
    for c in specs {
        if !c.layers.is_empty() {
            let cond: Vec<String> = c.layers.iter().map(|l| format!("A.Layer != '{l}'")).collect();
            s.push_str(&format!("(rule \"pcbcraft layers {}: {}\"\n\t(condition \"A.NetClass == '{}' && {}\")\n\t(constraint disallow track))\n", c.layers.join(" "), c.name, c.name, cond.join(" && ")));
        }
        if c.no_vias {
            s.push_str(&format!("(rule \"pcbcraft no vias: {}\"\n\t(condition \"A.NetClass == '{}'\")\n\t(constraint disallow via))\n", c.name, c.name));
        }
    }
    // The clearance among a class's own nets: a rule for KiCad that takes the class's larger
    // clearance back between two nets that are both in it.
    for c in specs {
        if let Some(own) = c.among {
            s.push_str(&format!("(rule \"pcbcraft among {own}: {}\"\n\t(condition \"A.NetClass == '{}' && B.NetClass == '{}'\")\n\t(constraint clearance (min {own}mm)))\n", c.name, c.name, c.name));
        }
    }
    // A wish, not a rule: KiCad shows a warning where the two classes come nearer, and the
    // clearance of the classes stays what it is.
    for c in specs {
        for (other, by) in &c.apart {
            // Every net is in Default too for KiCad, whatever other class it has: only a net
            // with no other class is meant, not the class's own nets.
            let of = if other == "Default" { "B.hasExactNetclass('Default')".to_string() } else { format!("B.NetClass == '{other}'") };
            s.push_str(&format!(
                "(rule \"pcbcraft apart {by}: {} / {other}\"\n\t(severity warning)\n\t(condition \"A.NetClass == '{}' && {of}\")\n\t(constraint physical_clearance (min {by}mm)))\n",
                c.name, c.name
            ));
        }
    }
    s
}

/// The rules written here earlier for classes other than those named: a class asked for again
/// gets its rules anew, the others keep theirs. Net classes and component classes are named
/// apart, as they may share a name.
pub fn kept_rules(old: &str, named: &[&str], named_parts: &[&str]) -> String {
    let mut out = String::new();
    let mut inside = false;
    let mut rule: Vec<&str> = Vec::new();
    for line in old.lines() {
        let l = line.trim();
        if l == RULES_END {
            inside = false;
        } else if begins(l) {
            inside = true;
        } else if inside {
            if l.starts_with("(rule ") {
                rule.clear();
            }
            rule.push(line);
            if l.starts_with("(constraint ") {
                // Whose it is: the class named in a match, the first class of a wish.
                let head = rule[0].trim();
                let owner = match head.strip_prefix("(rule \"pcbcraft match within ") {
                    Some(rest) => rest.split_once(" in ").and_then(|(_, r)| r.split_once(": ")).map(|(class, _)| class.to_string()),
                    None => rule.iter().find_map(|r| r.trim().strip_prefix("(condition \"")).and_then(|c| c.split('\'').nth(1)).map(String::from),
                };
                let asked = if head.starts_with("(rule \"pcbcraft parts ") { named_parts } else { named };
                if owner.is_some_and(|o| !asked.contains(&o.as_str())) {
                    for r in &rule {
                        out.push_str(r);
                        out.push('\n');
                    }
                }
                rule.clear();
            }
        }
    }
    out
}

/// The wishes for classes to keep apart that a design rules file carries, as `rules` wrote them.
pub fn read_aparts(text: &str) -> Vec<(String, String, f64)> {
    read_wishes(text, "(rule \"pcbcraft apart ")
}

/// The clearances classes keep among their own nets, as `rules` wrote them: class and mm.
pub fn read_amongs(text: &str) -> Vec<(String, f64)> {
    read_wishes(text, "(rule \"pcbcraft among ").into_iter().filter(|(a, b, _)| a == b).map(|(a, _, v)| (a, v)).collect()
}

/// The layers classes keep their tracks to, as `rules` wrote them: class and layer names.
pub fn read_class_layers(text: &str) -> Vec<(String, Vec<String>)> {
    rule_names(text)
        .into_iter()
        .filter_map(|n| n.strip_prefix("pcbcraft layers ").and_then(|r| r.rsplit_once(": ")).map(|(l, c)| (c.to_string(), l.split_whitespace().map(String::from).collect())))
        .collect()
}

/// The classes that take no vias, as `rules` wrote them.
pub fn read_no_vias(text: &str) -> Vec<String> {
    rule_names(text).into_iter().filter_map(|n| n.strip_prefix("pcbcraft no vias: ").map(String::from)).collect()
}

/// The names of the rules written here.
fn rule_names(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let l = line.trim();
        if l == RULES_END {
            inside = false;
        } else if begins(l) {
            inside = true;
        } else if let Some(rest) = l.strip_prefix("(rule \"").filter(|_| inside) {
            out.extend(rest.split('"').next().map(String::from));
        }
    }
    out
}

/// Wishes of one kind, by the way their rules begin.
fn read_wishes(text: &str, opening: &str) -> Vec<(String, String, f64)> {
    let mut out = Vec::new();
    let mut inside = false;
    let mut by: Option<f64> = None;
    for line in text.lines() {
        let l = line.trim();
        if l == RULES_END {
            inside = false;
        } else if begins(l) {
            inside = true;
        } else if inside {
            if l.starts_with("(rule ") {
                by = l.strip_prefix(opening).and_then(|rest| rest.split(':').next()).and_then(|v| v.trim().parse().ok());
            } else if let (Some(d), Some(cond)) = (by, l.strip_prefix("(condition \"")) {
                let names: Vec<&str> = cond.split('\'').skip(1).step_by(2).collect();
                if names.len() == 2 {
                    out.push((names[0].to_string(), names[1].to_string(), d));
                }
                by = None;
            }
        }
    }
    out
}

/// Put the rules into the text of a design rules file, in place of those written the last time.
/// Rules a person wrote stay as they are.
pub fn merge_rules(old: &str, block: &str) -> String {
    let mut kept = String::new();
    let mut inside = false;
    for line in old.lines() {
        if line.trim() == RULES_END {
            inside = false;
        } else if begins(line.trim()) {
            inside = true;
        } else if !inside {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    if !kept.lines().any(|l| l.trim_start().starts_with("(version")) {
        kept = format!("(version 1)\n{kept}");
    }
    let kept = kept.trim_end().to_string();
    if block.trim().is_empty() {
        return format!("{kept}\n");
    }
    format!("{kept}\n\n{RULES_BEGIN}\n{block}{RULES_END}\n")
}

/// The matches a design rules file carries, as `rules` wrote them.
pub fn read_matches(text: &str) -> Vec<Match> {
    read_matches_named(text).into_iter().map(|x| x.1).collect()
}

/// [`read_matches`], each with the name of the class it was written for.
pub fn read_matches_named(text: &str) -> Vec<(String, Match)> {
    let mut out = Vec::new();
    let mut inside = false;
    let mut within: Option<f64> = None;
    let mut class = String::new();
    for line in text.lines() {
        let l = line.trim();
        if l == RULES_END {
            inside = false;
        } else if begins(l) {
            inside = true;
        } else if inside {
            if let Some(rest) = l.strip_prefix("(rule \"pcbcraft match within ") {
                within = rest.split([' ', ':']).next().and_then(|v| v.parse().ok());
                // "0.635 in DDR_B0: …"
                class = rest.split_once(" in ").and_then(|(_, r)| r.split_once(':')).map(|(c, _)| c.trim().to_string()).unwrap_or_default();
            } else if let (Some(w), Some(cond)) = (within, l.strip_prefix("(condition \"")) {
                let nets: Vec<String> = cond.split('\'').skip(1).step_by(2).map(String::from).collect();
                if nets.len() >= 2 {
                    out.push((std::mem::take(&mut class), Match { nets, within: w }));
                }
                within = None;
            }
        }
    }
    out
}

/// The lengths held against a clock, as `rules` wrote them, with the class of each.
pub fn read_against(text: &str) -> Vec<(String, Against)> {
    let mut out = Vec::new();
    let mut inside = false;
    let mut head: Option<(f64, f64, Vec<String>, String)> = None;
    for line in text.lines() {
        let l = line.trim();
        if l == RULES_END {
            inside = false;
        } else if begins(l) {
            inside = true;
        } else if inside {
            if let Some(rest) = l.strip_prefix("(rule \"pcbcraft against ").and_then(|r| r.strip_suffix('"')) {
                // "-5 to 0 of /CK_P /CK_N in DDR"
                head = (|| {
                    let (from, rest) = rest.split_once(" to ")?;
                    let (to, rest) = rest.split_once(" of ")?;
                    let (clock, class) = rest.rsplit_once(" in ")?;
                    Some((from.parse().ok()?, to.parse().ok()?, clock.split(' ').map(String::from).collect(), class.to_string()))
                })();
            } else if let (Some((from, to, clock, class)), Some(cond)) = (head.take(), l.strip_prefix("(condition \"")) {
                let nets: Vec<String> = cond.split('\'').skip(1).step_by(2).map(String::from).collect();
                if !nets.is_empty() {
                    out.push((class, Against { nets, clock, from, to }));
                }
            }
        }
    }
    out
}

/// The other half of a pair, by the way pairs are named: `_P`/`_N`, `+`/`-`, `DP`/`DM`, the
/// two wires of a CAN bus. None when no such name is in the list.
pub fn partner<'a>(name: &str, names: &'a [String]) -> Option<&'a str> {
    // Names KiCad makes up from a pin end in a bracket: Net-(U26-CANH).
    let (stem, tail) = match name.strip_suffix(')') {
        Some(s) => (s, ")"),
        None => (name, ""),
    };
    const ENDS: [(&str, &str); 6] = [("_DP", "_DM"), ("_P", "_N"), ("DP", "DM"), ("+", "-"), ("P", "N"), ("H", "L")];
    let upper = stem.to_ascii_uppercase();
    for (a, b) in ENDS {
        for (mine, other) in [(a, b), (b, a)] {
            if !upper.ends_with(mine) || stem.len() <= mine.len() {
                continue;
            }
            let base = &stem[..stem.len() - mine.len()];
            // A bare letter is a weak sign: P and N only after a digit or a separator, H and
            // L only on a CAN bus.
            let last = base.chars().last().unwrap_or(' ');
            let sure = match mine {
                "P" | "N" => !last.is_ascii_alphabetic(),
                "H" | "L" => base.to_ascii_uppercase().ends_with("CAN") || base.ends_with('_'),
                _ => true,
            };
            if !sure {
                continue;
            }
            let want = format!("{base}{other}{tail}");
            if let Some(found) = names.iter().find(|n| n.eq_ignore_ascii_case(&want) && n.as_str() != name) {
                return Some(found);
            }
        }
    }
    None
}

/// What can be seen of a net without judging it.
#[derive(Clone, Debug)]
pub struct NetInfo {
    pub net: usize,
    pub name: String,
    pub pads: usize,
    pub class: String,
    /// The narrowest pad on the net, mm: a track wider than this cannot run into it.
    pub narrow: f64,
    /// Its pins: part, value, pad and what the schematic calls the pin.
    pub pins: Vec<String>,
    /// The other net of a pair, by the names of the nets or of the pins they end on.
    pub pair: Option<usize>,
    /// What it looks like from its pins and its name: "supply", "ground", "radio", "crystal",
    /// "switching", "analog", "clock", "fast" (a clock is fast too).
    pub signs: Vec<String>,
    /// The voltage its name speaks of (`+3V3`, `24V`), if it speaks of one.
    pub volts: Option<f64>,
    /// Routed length on the board as it stands, mm.
    pub length: f64,
}

/// What a pin's name says about its net.
fn sign_of(func: &str) -> Option<&'static str> {
    let f = func.to_ascii_uppercase();
    let tokens: Vec<&str> = f.split(|c: char| !c.is_ascii_alphanumeric()).filter(|t| !t.is_empty()).collect();
    let has = |t: &str| tokens.contains(&t);
    if has("EN") || tokens.iter().any(|t| ["CONTROL", "CTRL", "SEL", "VDD", "VCC"].iter().any(|p| t.starts_with(p))) {
        return None;
    }
    if has("ANT") || has("ANTENNA") || tokens.first().is_some_and(|t| t.starts_with("RF")) {
        return Some("radio");
    }
    if tokens.iter().any(|t| t.starts_with("OSC") || t.starts_with("XTAL") || *t == "XI" || *t == "XO") {
        return Some("crystal");
    }
    if f == "SW" || f == "LX" || has("SW") && tokens.len() == 1 {
        return Some("switching");
    }
    if has("SDA") || has("SCL") {
        return None; // a slow bus, whatever else the pin can be
    }
    if tokens.iter().any(|t| ["SCK", "CK", "TCK"].contains(t) || t.starts_with("CLK") || t.ends_with("CLK")) {
        return Some("clock");
    }
    // Data that moves with a fast clock, and edges made to be fast.
    let bus = ["SDIO", "SDMMC", "QSPI", "QUADSPI", "ULPI", "RGMII", "RMII", "DCMI", "LVDS", "HDMI", "TMDS", "MIPI", "PWM"];
    let numbered = |t: &str, stem: &str| t.strip_prefix(stem).is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()));
    let usb = ["D+", "D-", "DP", "DM"].contains(&f.as_str()) || has("USBDP") || has("USBDM") || has("USB") && tokens.last().is_some_and(|t| ["DP", "DM", "DN", "P", "N", "D"].contains(t));
    let card = has("SD") && tokens.iter().any(|t| *t == "CMD" || numbered(t, "DAT") || numbered(t, "D"));
    if usb
        || card
        || tokens.iter().any(|t| ["MOSI", "MISO", "SDI", "SDO", "COPI", "CIPO", "DIN", "DOUT", "DI", "DO", "SI", "SO"].contains(t) || numbered(t, "TXD") || numbered(t, "RXD") || bus.iter().any(|b| t.starts_with(b)))
    {
        return Some("fast");
    }
    // The inputs of an amplifier or a converter, a reference, a sense line. Not the digital
    // lines of the same converter.
    let digital = ["CS", "NCS", "SS", "NSS", "RST", "NRST", "RESET", "DRDY", "RDY", "INT", "IRQ", "PD", "PWDN", "START", "SYNC", "ALERT", "BUSY", "SDA", "SCL", "TX", "RX"];
    let analog = ["AIN", "ADC", "DAC", "VREF", "REFIN", "REFOUT", "AOUT", "SENSE"];
    if !tokens.iter().any(|t| digital.contains(t)) && tokens.iter().any(|t| analog.iter().any(|a| t.starts_with(a))) || ["+", "-", "IN+", "IN-", "VIN+", "VIN-", "INP", "INN"].contains(&f.as_str()) {
        return Some("analog");
    }
    None
}

/// What a net's own name says, where a person gave it one: only what a name says plainly.
fn sign_of_name(name: &str) -> Option<&'static str> {
    if name.starts_with("Net-(") || name.starts_with("unconnected-") {
        return None; // made up from a pin, which has had its say
    }
    sign_of(name.rsplit('/').next().unwrap_or(name)).filter(|s| ["clock", "fast", "analog"].contains(s))
}

/// The voltage a net's name speaks of: `+3V3`, `+3.3V`, `24V`, `VDD_1V8`. None for a name that
/// names none.
pub fn volts_of(name: &str) -> Option<f64> {
    let last = name.rsplit('/').next().unwrap_or(name).to_ascii_uppercase();
    let c: Vec<char> = last.chars().collect();
    let mut i = 0;
    while i < c.len() {
        if !c[i].is_ascii_digit() || (i > 0 && c[i - 1].is_ascii_alphabetic() && c[i - 1] != 'V') {
            i += 1;
            continue;
        }
        let start = i;
        while i < c.len() && (c[i].is_ascii_digit() || (c[i] == '.' && i + 1 < c.len() && c[i + 1].is_ascii_digit())) {
            i += 1;
        }
        let whole: String = c[start..i].iter().collect();
        if i < c.len() && c[i] == 'V' {
            // 3V3: the digits after the V are the decimals.
            let mut j = i + 1;
            while j < c.len() && c[j].is_ascii_digit() {
                j += 1;
            }
            let decimals: String = c[i + 1..j].iter().collect();
            let text = if decimals.is_empty() || whole.contains('.') { whole } else { format!("{whole}.{decimals}") };
            return text.parse().ok();
        }
    }
    None
}

/// Every net with two pads or more, and what its name and its pins show.
pub fn digest(board: &Board) -> Vec<NetInfo> {
    let n = board.nets.len();
    let mut info: Vec<NetInfo> = (0..n)
        .map(|net| NetInfo { net, name: board.nets[net].clone(), pads: 0, class: board.class_of(net).name, narrow: f64::INFINITY, pins: Vec::new(), pair: None, signs: Vec::new(), volts: volts_of(&board.nets[net]), length: 0.0 })
        .collect();
    let add = |i: &mut NetInfo, s: &str| {
        if !i.signs.iter().any(|x| x == s) {
            i.signs.push(s.to_string());
        }
    };
    for part in &board.parts {
        for pad in part.pads.iter().filter(|p| p.net != 0 && p.net < n && p.kind != PadKind::NpThru) {
            let i = &mut info[pad.net];
            i.pads += 1;
            i.narrow = i.narrow.min(2.0 * pad.hx.min(pad.hy));
            if pad.name.is_empty() {
                continue; // copper drawn into the footprint, not a pin
            }
            let value = if part.value.is_empty() || part.value == part.refdes { String::new() } else { format!("({})", part.value) };
            i.pins.push(format!("{}{}.{}{}", part.refdes, value, pad.name, if pad.func.is_empty() { String::new() } else { format!(" {}", pad.func) }));
            // The two poles of a buzzer or a battery are named like the inputs of an amplifier.
            let pole = (pad.func == "+" || pad.func == "-") && !part.pads.iter().any(|q| !["", "+", "-", "NC"].contains(&q.func.as_str()));
            if let Some(s) = sign_of(&pad.func).filter(|_| !pole) {
                add(i, s);
            }
        }
        // Two pins of one part named as a pair make their nets one.
        let funcs: Vec<String> = part.pads.iter().map(|p| p.func.clone()).collect();
        // Not the two inputs of an amplifier or of a current sense, which are named alike.
        let data = |f: &str| f.len() > 1 && !f.to_ascii_uppercase().starts_with('V') && !f.to_ascii_uppercase().starts_with("IN");
        for pad in part.pads.iter().filter(|p| p.net != 0 && p.net < n && data(&p.func)) {
            if let Some(other) = partner(&pad.func, &funcs).and_then(|f| part.pads.iter().find(|q| q.func == f && q.net != 0 && q.net != pad.net)) {
                info[pad.net].pair.get_or_insert(other.net);
            }
        }
    }
    for i in 1..n {
        if let Some(p) = partner(&board.nets[i], &board.nets).and_then(|p| board.nets.iter().position(|x| x == p)) {
            info[i].pair = Some(p);
        }
    }
    for i in info.iter_mut().skip(1) {
        if let Some(s) = sign_of_name(&i.name) {
            add(i, s);
        }
        if i.signs.iter().any(|s| s == "clock") {
            add(i, "fast");
        }
    }
    for c in crate::planes::rank(board) {
        // A pin strapped to a rail does not make the rail a signal.
        info[c.net].signs.retain(|s| s != "clock" && s != "fast");
        add(&mut info[c.net], if c.ground { "ground" } else { "supply" });
    }
    // A sense pair across a shunt is named like a pair, and is none in this sense.
    let supply: Vec<bool> = info.iter().map(|i| i.signs.iter().any(|s| s == "ground" || s == "supply")).collect();
    for i in 1..n {
        if info[i].pair.is_some_and(|p| supply[i] || supply[p]) {
            info[i].pair = None;
        }
    }
    for t in &board.tracks {
        if t.net < n {
            info[t.net].length += t.a.dist(t.b);
        }
    }
    info.retain(|i| i.net != 0 && i.pads >= 2);
    info
}

/// Ground in a class with a narrower track than a supply's: one line for the board, or none.
/// Ground carries the current of every supply back, and where it has a plane each of its pads
/// still reaches the plane by a track to a via, laid at the width of ground's class. Left out of
/// the supplies' class it comes out at the default width beside supply tracks several times as
/// wide, and nothing else shows it (issue #35).
pub fn thin_grounds(board: &Board) -> Option<String> {
    let ranked = crate::planes::rank(board);
    let wide = ranked.iter().filter(|c| !c.ground).map(|c| board.class_of(c.net)).max_by(|a, b| a.track_width.total_cmp(&b.track_width))?;
    let thin: Vec<(String, String)> = ranked
        .iter()
        .filter(|c| c.ground)
        .filter_map(|c| {
            let k = board.class_of(c.net);
            (k.track_width + 1e-9 < wide.track_width).then(|| (c.name.clone(), format!("{} ({} pads, class {}, track {} mm)", c.name, c.pads, k.name, k.track_width)))
        })
        .collect();
    if thin.is_empty() {
        return None;
    }
    let names: Vec<&str> = thin.iter().map(|t| t.0.as_str()).collect();
    Some(format!(
        "ground {} is in a class narrower than the supplies' ({}, track {} mm): its tracks from a pad to the via of its plane come out thinner than the supply tracks beside them. Name it in {} or a wider class (pcbcraft classes BOARD --apply FILE); pcbcraft widen BOARD {} widens what is laid already",
        thin.iter().map(|t| t.1.as_str()).collect::<Vec<_>>().join(", "),
        wide.name,
        wide.track_width,
        wide.name,
        names.join(" ")
    ))
}

/// What is odd about classes asked for on this board. `fab`: the fab whose narrowest track,
/// smallest gap and vias the classes are held to.
pub fn check(board: &Board, specs: &[ClassSpec], fab: Option<&crate::maker::Maker>) -> Vec<String> {
    let limits = fab.and_then(|m| m.limits(board.layers.len()));
    let mut out = Vec::new();
    let nets: Vec<&String> = board.nets.iter().skip(1).collect();
    let members = |s: &ClassSpec| -> Vec<usize> { (1..board.nets.len()).filter(|&i| s.nets.iter().any(|p| takes(p, &board.nets[i]))).collect() };
    let mut owner: Vec<Option<&str>> = vec![None; board.nets.len()];
    for s in specs {
        for p in &s.nets {
            if !nets.iter().any(|n| takes(p, n)) {
                out.push(format!("class {}: no net is named {p}", s.name));
            }
        }
        for i in members(s) {
            match owner[i] {
                Some(first) if first != s.name => out.push(format!("net {} is asked into both {first} and {}: it goes to {first}", board.nets[i], s.name)),
                _ => owner[i] = Some(&s.name),
            }
        }
        if let (Some(l), Some(m)) = (&limits, fab) {
            let low = |what: &str, v: Option<f64>, least: f64| v.filter(|v| *v < least - 1e-9).map(|v| format!("class {}: {what} {v} mm is below {}'s standard {least} mm (extra cost, or not made)", s.name, m.name));
            out.extend([low("track", s.track_width, l.track), low("pair track", s.diff_pair_width, l.track), low("clearance", s.clearance, l.space), low("pair gap", s.diff_pair_gap, l.space)].into_iter().flatten());
            // A via under the standard size may still cost nothing extra: the fab's own rule says.
            if s.via_diameter.is_some() || s.via_drill.is_some() {
                let (d, h) = (s.via_diameter.unwrap_or(board.rules.via_dia), s.via_drill.unwrap_or(board.rules.via_drill));
                out.extend(m.via_note(board.layers.len(), &format!("class {}: via", s.name), d, h));
            }
        }
        if let (Some(d), Some(h)) = (s.via_diameter, s.via_drill) {
            if d <= h {
                out.push(format!("class {}: a via of {d} mm cannot have a {h} mm hole", s.name));
            }
        }
        // A track wider than a pad cannot run into it: the router leaves such a pad through a
        // neck as wide as the pad, and lays the rest of the net at the class's width.
        if let Some(w) = s.track_width {
            let mut narrow: Vec<(String, f64)> = Vec::new();
            for i in members(s) {
                let least = board.parts.iter().flat_map(|q| &q.pads).filter(|p| p.net == i && p.kind != PadKind::NpThru).map(|p| 2.0 * p.hx.min(p.hy)).fold(f64::INFINITY, f64::min);
                if least + 1e-9 < w {
                    narrow.push((board.nets[i].clone(), least));
                }
            }
            if !narrow.is_empty() {
                let list: Vec<String> = narrow.iter().take(6).map(|(n, w)| format!("{n} ({w:.2} mm)")).collect();
                out.push(format!("class {}: {} of its nets end on pads narrower than the {w} mm track, and leave them through a neck as wide as the pad: {}{}", s.name, narrow.len(), list.join(", "), if narrow.len() > 6 { " …" } else { "" }));
            }
        }
        // A clearance larger than the gaps between the pads themselves cannot be kept.
        if let Some(c) = s.clearance.filter(|c| *c > board.rules.clearance + 1e-9) {
            let mine = members(s);
            let pads = board.abs_pads();
            let gap = |a: &crate::board::AbsPad, b: &crate::board::AbsPad| {
                let corners = |r: &crate::geom::RBox| [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)].map(|(x, y)| r.c + crate::geom::rot(crate::geom::Pt::new(r.hx * x, r.hy * y), r.rot));
                corners(&a.shape).iter().map(|&p| b.shape.sdf(p)).chain(corners(&b.shape).iter().map(|&p| a.shape.sdf(p))).fold(f64::INFINITY, f64::min)
            };
            let mut tight: Vec<(f64, String)> = Vec::new();
            for a in pads.iter().filter(|p| mine.contains(&p.net)) {
                for b in pads.iter().filter(|p| p.net != a.net && p.layers & a.layers != 0 && p.shape.c.dist(a.shape.c) < 20.0) {
                    let d = gap(a, b);
                    // Two pads of the class itself need only what the class keeps among its own.
                    let c = if mine.contains(&b.net) { s.among.unwrap_or(c) } else { c };
                    if d < c - 1e-9 {
                        let name = |p: &crate::board::AbsPad| format!("{}.{}", board.parts[p.part].refdes, board.parts[p.part].pads[p.pad].name);
                        tight.push((d, format!("{} and {} {:.2} mm", name(a), name(b), d.max(0.0))));
                    }
                }
            }
            if !tight.is_empty() {
                tight.sort_by(|x, y| x.0.total_cmp(&y.0));
                let list: Vec<&str> = tight.iter().take(4).map(|t| t.1.as_str()).collect();
                out.push(format!("class {}: its clearance of {c} mm is more than the pads themselves keep in {} places: {}{}", s.name, tight.len(), list.join(", "), if tight.len() > 4 { " …" } else { "" }));
            }
        }
        if let (Some(own), Some(c)) = (s.among, s.clearance) {
            if own > c + 1e-9 {
                out.push(format!("class {}: {own} mm among its own nets is more than the {c} mm it keeps to everything else, which makes no sense: the larger figure is the clearance, the smaller goes among", s.name));
            }
        }
        if s.among.is_some() && s.clearance.is_none() {
            out.push(format!("class {}: a clearance among its own nets is given without the clearance to everything else", s.name));
        }
        for l in s.layers.iter().filter(|l| !board.layers.contains(l)) {
            out.push(format!("class {}: no copper layer is called {l}; the board's are {}", s.name, board.layers.join(" ")));
        }
        for (other, _) in &s.apart {
            if other != "Default" && !specs.iter().any(|x| &x.name == other) && !board.classes.iter().any(|x| &x.name == other) {
                out.push(format!("class {}: asked to keep apart from {other}, and there is no such class", s.name));
            }
        }
        for m in &s.matches {
            for net in &m.nets {
                if !board.nets.iter().any(|n| takes(net, n)) {
                    out.push(format!("class {}: a match names {net}, and no net is called that", s.name));
                }
            }
        }
    }
    out
}

/// Where two nets that should keep apart do not: on which layer, for what length of track, and
/// how near they come at the nearest.
#[derive(Clone, Debug)]
pub struct Near {
    pub a: usize,
    pub b: usize,
    pub layer: usize,
    /// Wished distance, mm.
    pub by: f64,
    /// Length of track of the one net that has copper of the other nearer than wished, mm: of
    /// `a`'s or of `b`'s, whichever has more.
    pub length: f64,
    /// Copper to copper at the nearest point, mm.
    pub least: f64,
}

/// Every pair of nets whose classes wish to keep apart and where a track of one comes nearer
/// than that to copper of the other (a track, a via, a pad), the longest stretch first. The
/// length is that of the one net's track or of the other's, whichever has more of it near.
pub fn near(board: &Board) -> Vec<Near> {
    use crate::board::NO_NET;
    use crate::geom::{dist_pt_seg, Aabb};
    if board.apart.is_empty() {
        return Vec::new();
    }
    let nl = board.layers.len();
    let wishing: Vec<bool> = (0..board.nets.len())
        .map(|n| {
            let c = board.class_of(n).name;
            board.apart.iter().any(|w| w.0 == c || w.1 == c)
        })
        .collect();
    // The copper a track can be near: the net, its layers, a box round it, and how far a point
    // is from its edge.
    type Dist<'a> = Box<dyn Fn(Pt) -> f64 + 'a>;
    let mut items: Vec<(usize, u32, Aabb, Dist)> = Vec::new();
    for t in board.tracks.iter().filter(|t| t.net != NO_NET && wishing[t.net]) {
        let bx = t.bbox().grow(t.width / 2.0);
        items.push((t.net, 1 << t.layer, bx, Box::new(move |p| dist_pt_seg(p, t.a, t.b) - t.width / 2.0)));
    }
    for v in board.vias.iter().filter(|v| v.net != NO_NET && wishing[v.net]) {
        items.push((v.net, v.layer_mask(nl), Aabb { lo: v.pos, hi: v.pos }.grow(v.dia / 2.0), Box::new(move |p| p.dist(v.pos) - v.dia / 2.0)));
    }
    for ap in board.abs_pads().into_iter().filter(|ap| ap.net != NO_NET && wishing[ap.net]) {
        items.push((ap.net, ap.layers, ap.shape.aabb(), Box::new(move |p| ap.shape.sdf(p))));
    }
    let mut wishes: HashMap<(usize, usize), Option<f64>> = HashMap::new();
    // Per pair of nets and layer: the length of the lower net's track near the other's copper,
    // that of the higher net's, and the least distance.
    let mut found: HashMap<(usize, usize, usize), [f64; 4]> = HashMap::new();
    for t in board.tracks.iter().filter(|t| t.net != NO_NET && wishing[t.net]) {
        let mine = t.bbox().grow(t.width / 2.0);
        // What is within the distance wished of this track, by net.
        let mut by_net: Vec<(usize, f64, Vec<&Dist>)> = Vec::new();
        for (net, _, bx, d) in items.iter().filter(|x| x.0 != t.net && x.1 & (1 << t.layer) != 0) {
            let Some(by) = *wishes.entry((t.net, *net)).or_insert_with(|| board.wish(t.net, *net)) else { continue };
            if mine.gap(bx) >= by {
                continue;
            }
            match by_net.iter_mut().find(|x| x.0 == *net) {
                Some(x) => x.2.push(d),
                None => by_net.push((*net, by, vec![d])),
            }
        }
        if by_net.is_empty() {
            continue;
        }
        // Along the track in steps of a tenth of a millimetre.
        let run = t.a.dist(t.b);
        let steps = (run / 0.1).ceil().max(1.0) as usize;
        for (net, by, ds) in by_net {
            let (mut length, mut least) = (0.0, f64::INFINITY);
            for k in 0..=steps {
                let p = t.a + (t.b - t.a) * (k as f64 / steps as f64);
                let d = ds.iter().map(|d| d(p)).fold(f64::INFINITY, f64::min) - t.width / 2.0;
                if d < by {
                    length += run / (steps + 1) as f64;
                    least = least.min(d);
                }
            }
            if least.is_finite() {
                let e = found.entry((t.net.min(net), t.net.max(net), t.layer)).or_insert([0.0, 0.0, f64::INFINITY, by]);
                if t.net < net {
                    e[0] += length;
                } else {
                    e[1] += length;
                }
                e[2] = e[2].min(least);
            }
        }
    }
    let mut out: Vec<Near> = found.into_iter().map(|((a, b, layer), [la, lb, least, by])| Near { a, b, layer, by, length: la.max(lb), least }).filter(|n| n.length > 0.0).collect();
    out.sort_by(|x, y| y.length.total_cmp(&x.length).then(x.a.cmp(&y.a)).then(x.b.cmp(&y.b)).then(x.layer.cmp(&y.layer)));
    out
}

/// What can be seen of a part: the kinds of nets its pins stand on.
#[derive(Clone, Debug)]
pub struct PartInfo {
    pub part: usize,
    /// Pins on radio, analog, fast digital and switching nets. Supplies and ground count for
    /// nothing: they go everywhere.
    pub radio: usize,
    pub analog: usize,
    pub fast: usize,
    pub switching: usize,
    /// What that makes it: "radio", "analog", "fast", "switching", or "mixed" for a part with
    /// pins of more than one kind. None for a part that shows nothing.
    pub kind: Option<&'static str>,
}

/// Every part with what its pins show, from the nets as `digest` saw them.
pub fn part_digest(board: &Board, nets: &[NetInfo]) -> Vec<PartInfo> {
    let mut sign: Vec<&[String]> = vec![&[]; board.nets.len()];
    for i in nets {
        if !i.signs.iter().any(|s| s == "supply" || s == "ground") {
            sign[i.net] = &i.signs;
        }
    }
    board
        .parts
        .iter()
        .enumerate()
        .map(|(part, p)| {
            let count = |what: &[&str]| p.pads.iter().filter(|d| d.net < sign.len() && sign[d.net].iter().any(|s| what.contains(&s.as_str()))).count();
            // A crystal is a clock in the making.
            let (radio, analog, fast, switching) = (count(&["radio"]), count(&["analog"]), count(&["fast", "clock", "crystal"]), count(&["switching"]));
            let kinds: Vec<&'static str> = [("radio", radio), ("analog", analog), ("fast", fast), ("switching", switching)].iter().filter(|k| k.1 > 0).map(|k| k.0).collect();
            let kind = match kinds.len() {
                0 => None,
                1 => Some(kinds[0]),
                _ => Some("mixed"),
            };
            PartInfo { part, radio, analog, fast, switching, kind }
        })
        .collect()
}

/// Two parts that should stand apart and do not.
#[derive(Clone, Debug)]
pub struct Close {
    pub a: usize,
    pub b: usize,
    /// Wished distance, mm.
    pub by: f64,
    /// Courtyard to courtyard as the parts stand, mm.
    pub gap: f64,
}

/// Every pair of parts whose component classes wish to stand apart and that stand nearer than
/// that, the nearest first.
pub fn close(board: &Board) -> Vec<Close> {
    let mut out = Vec::new();
    if board.part_apart.is_empty() {
        return out;
    }
    let bodies: Vec<crate::geom::Aabb> = board.parts.iter().map(|p| p.abs_body()).collect();
    for a in 0..board.parts.len() {
        for b in a + 1..board.parts.len() {
            let Some(by) = board.part_wish(a, b) else { continue };
            let gap = bodies[a].gap(&bodies[b]);
            if gap < by - 1e-9 {
                out.push(Close { a, b, by, gap });
            }
        }
    }
    out.sort_by(|x, y| (x.gap - x.by).total_cmp(&(y.gap - y.by)).then(x.a.cmp(&y.a)).then(x.b.cmp(&y.b)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kicad::class_match;

    #[test]
    fn groups_and_edges_from_fields() {
        let fp = |r: &str, extra: &str, pads: usize| {
            let p: String = (1..=pads).map(|k| format!(r#"(pad "{k}" smd rect (at {k} 0) (size 0.5 0.5) (layers "F.Cu") (net 1 "A"))"#)).collect();
            format!(r#"(footprint "x" (layer "F.Cu") (at 10 10) (property "Reference" "{r}") {extra} {p})"#)
        };
        let text = format!(
            r#"(kicad_pcb (version 20240108) (net 0 "") (net 1 "A") {} {} {} {} {})"#,
            fp("U5", r#"(property "PCBCraft Group" "lvl")"#, 20),
            fp("J1", r#"(property "PCBCraft Group" "lvl") (property "PCBCraft Edge" "Right")"#, 10),
            fp("C1", r#"(property "PCBCraft Group" "lvl")"#, 2),
            fp("U2", r#"(property "PCBCraft Group" "none")"#, 20),
            fp("R1", r#"(property "PCBCraft Group" "alone") (property "PCBCraft Edge" "up")"#, 2),
        );
        let (b, _) = crate::kicad::from_texts(&text, None, None).unwrap();
        let name = |i: usize| b.parts[i].refdes.as_str();
        let g = field_groups(&b);
        // One group (a group of one is none, `none` is no group), its edge part the anchor.
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].1.iter().map(|&i| name(i)).collect::<Vec<_>>(), ["J1", "U5", "C1"]);
        let edge = |r: &str| field_edge(b.parts.iter().find(|p| p.refdes == r).unwrap());
        assert_eq!(edge("J1"), Some(3));
        assert_eq!(edge("R1"), None);
        assert_eq!(edge("U5"), None);
    }

    #[test]
    fn pairs_by_name() {
        let names: Vec<String> = ["/USB_P", "/USB_N", "/MOBILE/DP", "/MOBILE/DM", "/D+", "/D-", "/DD+", "/DD-", "Net-(U26-CANH)", "Net-(U26-CANL)", "/RPI/TRD0_P", "/RPI/TRD0_N", "/SCAN", "/SCAP", "/EN", "/CLK0P", "/CLK0N", "/XH", "/XL"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let p = |n: &str| partner(n, &names);
        assert_eq!(p("/USB_P"), Some("/USB_N"));
        assert_eq!(p("/USB_N"), Some("/USB_P"));
        assert_eq!(p("/MOBILE/DM"), Some("/MOBILE/DP"));
        assert_eq!(p("/D+"), Some("/D-"));
        assert_eq!(p("/DD-"), Some("/DD+"));
        assert_eq!(p("Net-(U26-CANL)"), Some("Net-(U26-CANH)"));
        assert_eq!(p("/RPI/TRD0_N"), Some("/RPI/TRD0_P"));
        assert_eq!(p("/CLK0P"), Some("/CLK0N"));
        // Not every P is half of a pair.
        assert_eq!(p("/SCAP"), None);
        assert_eq!(p("/EN"), None);
        assert_eq!(p("/XH"), None);
        // Pin names pair the same way.
        let pins: Vec<String> = ["USB_DP", "USB_DM", "D+", "D-", "VBUS"].iter().map(|s| s.to_string()).collect();
        assert_eq!(partner("USB_DM", &pins), Some("USB_DP"));
        assert_eq!(partner("VBUS", &pins), None);
    }

    #[test]
    fn pins_tell() {
        assert_eq!(sign_of("RF_ANT"), Some("radio"));
        assert_eq!(sign_of("ANT"), Some("radio"));
        assert_eq!(sign_of("RFC"), Some("radio"));
        assert_eq!(sign_of("GNSS_ANT"), Some("radio"));
        assert_eq!(sign_of("ANT_CONTROL1"), None);
        assert_eq!(sign_of("VDDRF"), None);
        assert_eq!(sign_of("PH0-OSC_IN"), Some("crystal"));
        assert_eq!(sign_of("XTAL1/CLK48"), Some("crystal"));
        assert_eq!(sign_of("SW"), Some("switching"));
        assert_eq!(sign_of("JTMS/SWDIO"), None);
        assert_eq!(sign_of("GPIO5"), None);
        assert_eq!(sign_of("AIN3"), Some("analog"));
        assert_eq!(sign_of("VREF+"), Some("analog"));
        assert_eq!(sign_of("REFIN"), Some("analog"));
        assert_eq!(sign_of("IN+"), Some("analog"));
        assert_eq!(sign_of("SCLK"), Some("clock"));
        assert_eq!(sign_of("JCLK/SWCLK"), Some("clock"));
        assert_eq!(sign_of("PA5"), None);
        assert_eq!(sign_of("REF_CLK"), Some("clock"));
        assert_eq!(sign_of("CLKOUT"), Some("clock"));
        assert_eq!(sign_of("SPI1_MOSI"), Some("fast"));
        assert_eq!(sign_of("DO(IO1)"), Some("fast"));
        assert_eq!(sign_of("USB_DP"), Some("fast"));
        assert_eq!(sign_of("D-"), Some("fast"));
        assert_eq!(sign_of("USB_ID"), None);
        assert_eq!(sign_of("SD_DAT2"), Some("fast"));
        assert_eq!(sign_of("TXD1"), Some("fast"));
        assert_eq!(sign_of("TXD"), None);
        assert_eq!(sign_of("PWM3"), Some("fast"));
        assert_eq!(sign_of("SDA"), None);
        assert_eq!(sign_of("SDI/SDA"), None);
        assert_eq!(sign_of("ADC_CS"), None);
        assert_eq!(sign_of("ADC_SCK"), Some("clock"));
        assert_eq!(sign_of("ADC1_IN3"), Some("analog"));
        // A net's own name speaks only of what it says plainly.
        assert_eq!(sign_of_name("/SENSOR/AIN2"), Some("analog"));
        assert_eq!(sign_of_name("/SPI_MISO"), Some("fast"));
        assert_eq!(sign_of_name("/ANT"), None);
        assert_eq!(sign_of_name("Net-(U3-SCK)"), None);
    }

    #[test]
    fn project_and_rules() {
        let spec = Json::parse(
            r#"{"classes": [
                {"name": "USB", "track_width": 0.3, "clearance": 0.2, "diff_pair_width": 0.3, "diff_pair_gap": 0.2,
                 "nets": ["/D+", "/D-"], "pairs": [["/D+", "/D-"]], "within": 0.5, "why": "USB to the connector"},
                {"name": "Power", "track_width": 0.6, "via_diameter": 0.8, "via_drill": 0.4, "nets": ["+*"],
                 "match": [{"nets": ["/A", "/B", "/C"], "within": 0.9}]}
            ]}"#,
        )
        .unwrap();
        let specs = parse_specs(&spec).unwrap();
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].matches, vec![Match { nets: vec!["/D+".into(), "/D-".into()], within: 0.5 }]);

        // A project that has a Power class with a clearance, and patterns of its own.
        let mut pro = Json::parse(
            r#"{"board": {}, "net_settings": {"classes": [{"name": "Default", "track_width": 0.2},
                {"name": "Power", "clearance": 0.25, "track_width": 0.4}, {"name": "Other", "track_width": 0.5}],
                "netclass_patterns": [{"netclass": "Power", "pattern": "VBAT"}, {"netclass": "Other", "pattern": "/X"}]}}"#,
        )
        .unwrap();
        write_project(&mut pro, &specs);
        let classes = pro.path(&["net_settings", "classes"]).unwrap().as_arr();
        let class = |n: &str| classes.iter().find(|c| c.get("name").and_then(|x| x.as_str()) == Some(n)).unwrap();
        assert_eq!(classes.len(), 4);
        assert_eq!(class("Power").get("track_width").and_then(|v| v.as_f64()), Some(0.6));
        assert_eq!(class("Power").get("clearance").and_then(|v| v.as_f64()), Some(0.25), "what was not given stays");
        assert_eq!(class("USB").get("diff_pair_gap").and_then(|v| v.as_f64()), Some(0.2));
        assert_eq!(class("Other").get("track_width").and_then(|v| v.as_f64()), Some(0.5));
        let patterns: Vec<(String, String)> = pro
            .path(&["net_settings", "netclass_patterns"])
            .unwrap()
            .as_arr()
            .iter()
            .map(|p| (p.get("netclass").unwrap().as_str().unwrap().to_string(), p.get("pattern").unwrap().as_str().unwrap().to_string()))
            .collect();
        let want = [("Other", "/X"), ("USB", "/D\\+"), ("USB", "/D-"), ("Power", "+*")];
        // A class asked for again without nets keeps the ones it has.
        let again = parse_specs(&Json::parse(r#"{"classes": [{"name": "USB", "track_width": 0.25}]}"#).unwrap()).unwrap();
        let mut second = pro.clone();
        write_project(&mut second, &again);
        assert_eq!(second.path(&["net_settings", "netclass_patterns"]), pro.path(&["net_settings", "netclass_patterns"]));
        assert_eq!(second.path(&["net_settings", "classes"]).unwrap().as_arr().iter().find(|c| c.get("name").and_then(|x| x.as_str()) == Some("USB")).and_then(|c| c.get("track_width")).and_then(|v| v.as_f64()), Some(0.25));
        // Every class can be drawn in the schematic: a wire width, as KiCad writes it.
        for c in second.path(&["net_settings", "classes"]).unwrap().as_arr() {
            assert_eq!(c.get("wire_width").and_then(|v| v.as_f64()), Some(6.0), "{c:?}");
            assert_eq!(c.get("bus_width").and_then(|v| v.as_f64()), Some(12.0));
        }
        assert_eq!(patterns, want.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>());
        // The pattern written for a name matches that name and no other.
        assert!(class_match("/D\\+", "/D+") && !class_match("/D\\+", "/DD") && !class_match("/D\\+", "/D"));
        assert!(class_match("+*", "+3V3") && !class_match("+*", "GND"));

        // Rules: written, read back, and written again in place of themselves.
        let block = rules(&specs);
        assert!(block.contains("(constraint skew (max 0.5000mm))") && block.contains("(constraint skew (max 0.9000mm))"), "{block}");
        let mine = "(version 1)\n(rule \"mine\"\n\t(constraint clearance (min 0.3mm)))\n";
        let text = merge_rules(mine, &block);
        assert!(text.starts_with(mine));
        assert_eq!(read_matches(&text), specs.iter().flat_map(|s| s.matches.clone()).collect::<Vec<_>>());
        assert_eq!(merge_rules(&text, &block), text);
        assert_eq!(merge_rules(&text, ""), mine);
        assert!(merge_rules("", &block).starts_with("(version 1)\n"));

        // A wish to keep apart is a rule too, and a class asked for again later leaves the
        // rules of the others alone.
        let more = parse_specs(&Json::parse(r#"{"classes": [{"name": "Analog", "nets": ["/A"], "apart": {"from": ["USB", "Power"], "by": 1.0}}]}"#).unwrap()).unwrap();
        assert_eq!(more[0].apart, vec![("USB".to_string(), 1.0), ("Power".to_string(), 1.0)]);
        let second = merge_rules(&text, &format!("{}{}", kept_rules(&text, &["Analog"], &[]), rules(&more)));
        assert!(second.contains("(severity warning)") && second.contains("(constraint physical_clearance (min 1mm))"), "{second}");
        assert_eq!(read_matches(&second).len(), 2, "the matches of USB and Power stay");
        assert_eq!(read_aparts(&second), vec![("Analog".to_string(), "USB".to_string(), 1.0), ("Analog".to_string(), "Power".to_string(), 1.0)]);
        // Default is every net's class too in KiCad's eyes: only nets with no other are meant.
        let far = parse_specs(&Json::parse(r#"{"classes": [{"name": "Chain", "nets": ["/A"], "apart": {"from": ["Default", "USB"], "by": 8.5}}]}"#).unwrap()).unwrap();
        let far = merge_rules("", &rules(&far));
        assert!(far.contains("A.NetClass == 'Chain' && B.hasExactNetclass('Default')") && far.contains("B.NetClass == 'USB'") && !far.contains("B.NetClass == 'Default'"), "{far}");
        assert_eq!(read_aparts(&far), vec![("Chain".to_string(), "Default".to_string(), 8.5), ("Chain".to_string(), "USB".to_string(), 8.5)]);
        // USB asked for again without its pairs: its match goes, the rest stays.
        let third = merge_rules(&second, &kept_rules(&second, &["USB"], &[]));
        assert_eq!(read_matches(&third), vec![Match { nets: vec!["/A".into(), "/B".into(), "/C".into()], within: 0.9 }]);
        assert_eq!(read_aparts(&third).len(), 2);
        assert!(third.starts_with(mine));

        // Wishes of component classes live in the same file, and are told from those of net
        // classes of the same name.
        let parts = parse_part_specs(&Json::parse(r#"{"component_classes": [{"name": "Analog", "parts": ["U3", "R2?"], "apart": {"from": ["Fast"], "by": 5}}, {"name": "Fast", "parts": ["U1"]}]}"#).unwrap()).unwrap();
        assert_eq!(parts[0].apart, vec![("Fast".to_string(), 5.0)]);
        let fourth = merge_rules(&third, &format!("{}{}", kept_rules(&third, &[], &["Analog", "Fast"]), part_rules(&parts)));
        assert!(fourth.contains("(constraint courtyard_clearance (min 5mm))") && fourth.contains("A.hasComponentClass('Analog') && B.hasComponentClass('Fast')"), "{fourth}");
        assert_eq!(read_part_aparts(&fourth), vec![("Analog".to_string(), "Fast".to_string(), 5.0)]);
        assert_eq!(read_aparts(&fourth).len(), 2, "the wishes of the net classes stay");
        // The net class Analog asked for again: the parts' wish stays, and the other way round.
        let fifth = merge_rules(&fourth, &kept_rules(&fourth, &["Analog"], &[]));
        assert_eq!((read_aparts(&fifth).len(), read_part_aparts(&fifth).len()), (0, 1));
        let sixth = merge_rules(&fourth, &kept_rules(&fourth, &[], &["Analog"]));
        assert_eq!((read_aparts(&sixth).len(), read_part_aparts(&sixth).len()), (2, 0));

        assert_eq!(volts_of("+3V3"), Some(3.3));
        assert_eq!(volts_of("+3.3V"), Some(3.3));
        assert_eq!(volts_of("/BOT-MCU/VDD_1V8"), Some(1.8));
        assert_eq!(volts_of("+24V"), Some(24.0));
        assert_eq!(volts_of("/VBUS_5V"), Some(5.0));
        assert_eq!(volts_of("RF_3.3V"), Some(3.3));
        assert_eq!(volts_of("230VAC"), Some(230.0));
        assert_eq!(volts_of("/USB1_POWER"), None);
        assert_eq!(volts_of("/D2"), None);
        assert_eq!(volts_of("V_BAT"), None);
    }

    /// A build-up of four copper layers: 0.2 mm prepreg under the outer ones, a core between.
    fn four() -> crate::maker::Stackup {
        use crate::maker::{StackLayer, Stackup};
        let l = |kind: &str, t: f64| StackLayer { kind: kind.into(), thickness: t, material: String::new(), epsilon_r: if kind == "copper" { 0.0 } else { 4.3 } };
        Stackup {
            name: "test".into(),
            nominal: 1.6,
            outer_oz: 1.0,
            inner_oz: 0.5,
            default: true,
            layers: vec![l("copper", 0.035), l("prepreg", 0.2), l("copper", 0.0175), l("core", 1.065), l("copper", 0.0175), l("prepreg", 0.2), l("copper", 0.035)],
        }
    }

    #[test]
    fn impedance_kept_and_fitted_again() {
        let spec = Json::parse(r#"{"classes": [{"name": "USB", "zdiff": 90, "nets": ["/D+", "/D-"], "layers": ["F.Cu"]},
            {"name": "RF", "z0": 50, "coplanar": 0.2, "nets": ["/ANT"]}, {"name": "Power", "track_width": 0.5}]}"#).unwrap();
        let mut specs = parse_specs(&spec).unwrap();
        assert_eq!(specs[0].zdiff, Some(90.0));
        assert_eq!(specs[1].coplanar, Some(0.2));
        assert!(!specs[2].has_impedance());
        assert!(parse_specs(&Json::parse(r#"{"classes": [{"name": "X", "coplanar": 0.2}]}"#).unwrap()).is_err());
        assert!(parse_specs(&Json::parse(r#"{"classes": [{"name": "X", "zdiff": -1}]}"#).unwrap()).is_err());

        let layers: Vec<String> = ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"].iter().map(|s| s.to_string()).collect();
        let planes = 0b0110;
        let said = fit_impedance(&mut specs, &four(), planes, &layers);
        assert_eq!(said.len(), 2, "{said:?}");
        let w = specs[0].diff_pair_width.unwrap();
        assert!(w > 0.15 && w < 0.5, "{w}");
        assert_eq!(specs[0].track_width, Some(w));
        assert_eq!(specs[0].diff_pair_gap, Some(PAIR_GAP));
        let seat = crate::calc::seat(&four(), 0, planes).unwrap();
        assert!((seat.zdiff(w, PAIR_GAP) - 90.0).abs() < 0.5);
        assert!(specs[1].track_width.is_some());

        // Written down, read back, the targets are the same; the width goes into KiCad's rule.
        let text = merge_rules("", &format!("{}{}", rules(&specs), impedance_rules(&specs, &layers, planes)));
        assert!(text.contains(&format!("(opt {w:.4}mm)")));
        let held = read_impedances(&text);
        assert_eq!(held.len(), 2);
        assert_eq!((held[0].name.as_str(), held[0].zdiff, held[0].diff_pair_gap, held[0].layers.clone()), ("USB", Some(90.0), Some(PAIR_GAP), vec!["F.Cu".to_string()]));
        assert_eq!((held[1].name.as_str(), held[1].z0, held[1].coplanar, held[1].layers.clone()), ("RF", Some(50.0), Some(0.2), vec!["F.Cu".to_string()]));

        // Another build-up: thinner prepreg, a narrower pair for the same 90 ohm.
        let mut thin = four();
        thin.layers[1].thickness = 0.1;
        let mut again = held.clone();
        fit_impedance(&mut again, &thin, planes, &layers);
        let w2 = again[0].diff_pair_width.unwrap();
        assert!(w2 < w - 0.02, "{w2} vs {w}");
        let refit = refit_rules(&text, &again);
        assert!(refit.contains(&format!("(opt {w2:.4}mm)")) && !refit.contains(&format!("(opt {w:.4}mm)")));
        assert_eq!(read_impedances(&refit).len(), 2);
        // Asked again for one class, the other's target stays.
        assert!(kept_rules(&refit, &["USB"], &[]).contains("impedance z0 50 coplanar 0.2 on F.Cu: RF"));
        assert!(!kept_rules(&refit, &["USB"], &[]).contains(": USB\""));
    }

    #[test]
    fn a_pattern_in_a_match_stands_for_the_nets_it_matches() {
        let spec = Json::parse(r#"{"classes": [{"name": "DDR", "nets": ["/DDR_*"], "match": [{"nets": ["/DDR_A?", "/DDR_CK", "/NONE*"], "within": 1.0}]}]}"#).unwrap();
        let mut specs = parse_specs(&spec).unwrap();
        let nets: Vec<String> = ["", "/DDR_A0", "/DDR_CK", "/DDR_A1", "/DDR_A10", "/GND"].iter().map(|n| n.to_string()).collect();
        expand_matches(&mut specs, &nets);
        assert_eq!(specs[0].matches[0].nets, vec!["/DDR_A0", "/DDR_A1", "/DDR_CK", "/NONE*"]);
    }
}
