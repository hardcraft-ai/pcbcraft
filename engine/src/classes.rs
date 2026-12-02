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
use crate::json::Json;
use crate::kicad::glob;

/// Nets whose routed lengths must agree: a pair, or a bundle clocked together.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub nets: Vec<String>,
    /// The longest and the shortest may differ by this much, mm.
    pub within: f64,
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
    /// Classes this one should keep away from where there is room, and by how much, mm.
    pub apart: Vec<(String, f64)>,
    /// The reasoning, kept with the class for whoever reviews it.
    pub why: String,
    /// The line's impedance, ohm: the track width follows from the build-up when none is given.
    pub z0: Option<f64>,
    /// The only copper layers its tracks may run on; empty for any.
    pub layers: Vec<String>,
    /// Some(false): its nets take no vias.
    pub vias: Option<bool>,
    /// The reference layer kept whole under its tracks, and how far beyond each edge of a track
    /// nothing of another net may come on it, mm.
    pub ground: Option<(String, f64)>,
    /// The vias to ground beside its tracks: from via to via, and from the track's edge to the
    /// via's, mm. None for 1 mm and the class's clearance.
    pub pitch: Option<f64>,
    pub gap: Option<f64>,
}

/// What a class asks of the router beyond widths and clearances, as the design rules carry it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClassLimit {
    pub class: String,
    pub z0: Option<f64>,
    pub layers: Vec<String>,
    pub vias: bool,
    pub ground: Option<(String, f64)>,
    pub pitch: Option<f64>,
    pub gap: Option<f64>,
}

impl ClassSpec {
    /// The limits, when it has any.
    pub fn limit(&self) -> Option<ClassLimit> {
        let l = ClassLimit { class: self.name.clone(), z0: self.z0, layers: self.layers.clone(), vias: self.vias != Some(false), ground: self.ground.clone(), pitch: self.pitch, gap: self.gap };
        (l.z0.is_some() || !l.layers.is_empty() || !l.vias || l.ground.is_some()).then_some(l)
    }
}

/// Read the classes asked for:
/// `{"classes": [{"name": "USB", "track_width": 0.2, "nets": ["/USB_P", "/USB_N"],
///   "pairs": [["/USB_P", "/USB_N"]], "within": 0.5, "why": "..."}]}`.
/// `pairs` with `within` is short for `"match": [{"nets": [...], "within": 0.5}]`, which also
/// takes bundles of more than two nets. `"apart": {"from": ["Fast"], "by": 1.0}` asks for the
/// class's tracks to keep that far from another class's where there is room. `"among": 1.25`
/// beside `"clearance": 5` makes the class keep 5 mm to everything else and 1.25 mm among its
/// own nets. A radio line: `"z0": 50` (the width from the build-up), `"layers": ["F.Cu"]`,
/// `"vias": 0`, `"ground": {"layer": "In1.Cu", "margin": 0.5, "pitch": 2, "gap": 0.25}` (that layer
/// kept whole under the line and that far beyond its edges; the vias to ground beside it that far
/// apart and from its edge).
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
        if let Some(m) = matches.iter().find(|m| m.nets.len() < 2) {
            return Err(format!("class {name}: a match needs two nets or more, got {:?}", m.nets));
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
            apart,
            why: c.get("why").and_then(|w| w.as_str()).unwrap_or("").to_string(),
            z0: num("z0")?,
            layers: c.get("layers").map(names).unwrap_or_default(),
            vias: match c.get("vias") {
                None | Some(Json::Null) => None,
                Some(Json::Bool(b)) => Some(*b),
                Some(v) => Some(v.as_f64().ok_or_else(|| format!("class {name}: vias is 0 (none) or true"))? != 0.0),
            },
            ground: match c.get("ground") {
                None | Some(Json::Null) => None,
                Some(g) => Some((
                    g.get("layer").and_then(|l| l.as_str()).ok_or_else(|| format!("class {name}: ground needs \"layer\", the reference layer"))?.to_string(),
                    g.get("margin").and_then(|m| m.as_f64()).filter(|m| *m >= 0.0).unwrap_or(0.0),
                )),
            },
            pitch: match c.get("ground").and_then(|g| g.get("pitch")) {
                None | Some(Json::Null) => None,
                Some(v) => Some(v.as_f64().filter(|v| *v > 0.0).ok_or_else(|| format!("class {name}: ground pitch must be millimetres above 0"))?),
            },
            gap: match c.get("ground").and_then(|g| g.get("gap")) {
                None | Some(Json::Null) => None,
                Some(v) => Some(v.as_f64().filter(|v| *v > 0.0).ok_or_else(|| format!("class {name}: ground gap must be millimetres above 0"))?),
            },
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
fn takes(asked: &str, net: &str) -> bool {
    if asked.contains('*') || asked.contains('?') {
        glob(asked, net)
    } else {
        asked == net
    }
}

/// A net name as a pattern that matches that name and no other. KiCad reads a pattern both as a
/// wildcard and as a regular expression, and `/D+` as an expression would also match `/DD`.
fn exact(name: &str) -> String {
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
    // The clearance among a class's own nets: a rule for KiCad that takes the class's larger
    // clearance back between two nets that are both in it.
    for c in specs {
        if let Some(own) = c.among {
            s.push_str(&format!("(rule \"pcbcraft among {own}: {}\"\n\t(condition \"A.NetClass == '{}' && B.NetClass == '{}'\")\n\t(constraint clearance (min {own}mm)))\n", c.name, c.name, c.name));
        }
    }
    // A radio line's limits. Layers and vias are KiCad's own disallow rules; the impedance and
    // the reference layer KiCad cannot check: rules it reads and ignores, for the router.
    for c in specs {
        let class = &c.name;
        if !c.layers.is_empty() {
            let off: Vec<String> = c.layers.iter().map(|l| format!("A.Layer != '{l}'")).collect();
            s.push_str(&format!(
                "(rule \"pcbcraft layers {}: {class}\"\n\t(condition \"A.NetClass == '{class}' && {}\")\n\t(constraint disallow track))\n",
                c.layers.join(" "),
                off.join(" && ")
            ));
        }
        if c.vias == Some(false) {
            s.push_str(&format!("(rule \"pcbcraft no vias: {class}\"\n\t(condition \"A.NetClass == '{class}'\")\n\t(constraint disallow via))\n"));
        }
        if let Some(z) = c.z0 {
            s.push_str(&format!("(rule \"pcbcraft z0 {z}: {class}\"\n\t(severity ignore)\n\t(condition \"A.NetClass == '{class}'\")\n\t(constraint clearance (min 0mm)))\n"));
        }
        if let Some((layer, margin)) = &c.ground {
            let mut more = String::new();
            if let Some(p) = c.pitch {
                more += &format!(" pitch {p}");
            }
            if let Some(g) = c.gap {
                more += &format!(" gap {g}");
            }
            s.push_str(&format!("(rule \"pcbcraft ground {layer} {margin}{more}: {class}\"\n\t(severity ignore)\n\t(condition \"A.NetClass == '{class}'\")\n\t(constraint clearance (min 0mm)))\n"));
        }
    }
    // A wish, not a rule: KiCad shows a warning where the two classes come nearer, and the
    // clearance of the classes stays what it is.
    for c in specs {
        for (other, by) in &c.apart {
            s.push_str(&format!(
                "(rule \"pcbcraft apart {by}: {} / {other}\"\n\t(severity warning)\n\t(condition \"A.NetClass == '{}' && B.NetClass == '{other}'\")\n\t(constraint physical_clearance (min {by}mm)))\n",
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

/// A radio line longer than the way through its pads by more than this share goes round
/// something it need not.
pub const DETOUR: f64 = 0.10;
/// ... and by more than this, mm: a short line may wander a little.
pub const DETOUR_MM: f64 = 0.5;
/// A corner of this many degrees or more on a radio line is a fault.
pub const SHARP: f64 = 89.9;

/// A line of a class with limits, as it lies on the board.
#[derive(Clone, Debug)]
pub struct LineReport {
    pub net: usize,
    pub class: String,
    pub z0: Option<f64>,
    /// The class's width, and the narrowest and widest track of the net (a neck into a pad
    /// shows as the narrowest).
    pub width: f64,
    pub narrowest: f64,
    pub widest: f64,
    pub layers: Vec<String>,
    /// Tracks on layers the class does not allow.
    pub off_layer: usize,
    pub vias: usize,
    /// Vias where the class allows none.
    pub vias_against: bool,
    pub length: f64,
    /// Vias of other nets standing beside it, within a few via widths: its stitching.
    pub beside: usize,
    /// Corners away from its pads, and the sharpest turn among them, degrees.
    pub bends: usize,
    pub sharpest: f64,
    /// How much longer it is than the shortest way through its pads, as a share (0.1: ten per
    /// cent longer), and in mm.
    pub detour: f64,
    pub extra: f64,
    /// The reference layer: copper of other nets under the line there, and line length with no
    /// zone under it on that layer, mm.
    pub ground: Option<(String, usize, f64)>,
}

/// Every net of a class with limits: how its line keeps them.
pub fn lines(b: &Board) -> Vec<LineReport> {
    use crate::geom::{dist_pt_seg, dist_seg_seg, point_in_poly};
    let mut out = Vec::new();
    let nl = b.layers.len();
    for net in 1..b.nets.len() {
        let class = b.class_of(net);
        let Some(lim) = b.limits.iter().find(|l| l.class == class.name) else { continue };
        let ts: Vec<_> = b.tracks.iter().filter(|t| t.net == net).collect();
        if ts.is_empty() && b.net_pads().get(net).is_none_or(|p| p.len() < 2) {
            continue;
        }
        let mut layers: Vec<String> = ts.iter().map(|t| b.layers[t.layer].clone()).collect();
        layers.sort();
        layers.dedup();
        let vias = b.vias.iter().filter(|v| v.net == net).count();
        let ground = lim.ground.as_ref().and_then(|(name, margin)| {
            let gl = b.layers.iter().position(|l| l == name)?;
            // The ground itself: the nets of the zones on that layer.
            let own: Vec<usize> = b.zones.iter().filter(|z| z.layers & (1 << gl) != 0).map(|z| z.net).collect();
            let other = |n: usize| n != net && !own.contains(&n);
            let under = b.tracks.iter().filter(|o| other(o.net) && o.layer == gl).filter(|o| ts.iter().any(|t| dist_seg_seg(t.a, t.b, o.a, o.b) < t.width / 2.0 + margin + o.width / 2.0)).count()
                + b.vias.iter().filter(|v| other(v.net) && v.layer_mask(nl) & (1 << gl) != 0).filter(|v| ts.iter().any(|t| dist_pt_seg(v.pos, t.a, t.b) < t.width / 2.0 + margin + v.dia / 2.0)).count();
            // Length with no zone under it, in steps of a tenth of a millimetre.
            let covered = |p| b.zones.iter().any(|z| z.layers & (1 << gl) != 0 && z.polys.iter().any(|poly| point_in_poly(p, poly)));
            let bare: f64 = ts
                .iter()
                .map(|t| {
                    let n = (t.a.dist(t.b) / 0.1).ceil().max(1.0) as usize;
                    (0..n).filter(|&i| !covered(t.a + (t.b - t.a) * ((i as f64 + 0.5) / n as f64))).count() as f64 * t.a.dist(t.b) / n as f64
                })
                .sum();
            Some((name.clone(), under, bare))
        });
        // Corners: where two of its tracks meet off its pads; the turn there.
        let pads: Vec<crate::board::AbsPad> = b.abs_pads().into_iter().filter(|p| p.net == net).collect();
        let key = |p: crate::geom::Pt, l: usize| ((p.x * 1e3).round() as i64, (p.y * 1e3).round() as i64, l);
        let mut ends: std::collections::HashMap<(i64, i64, usize), Vec<crate::geom::Pt>> = std::collections::HashMap::new();
        for t in ts.iter().filter(|t| t.a.dist(t.b) > 1e-6) {
            ends.entry(key(t.a, t.layer)).or_default().push(t.b - t.a);
            ends.entry(key(t.b, t.layer)).or_default().push(t.a - t.b);
        }
        let mut bends = 0;
        let mut sharpest: f64 = 0.0;
        for ((x, y, l), dirs) in &ends {
            let at = crate::geom::Pt::new(*x as f64 / 1e3, *y as f64 / 1e3);
            if dirs.len() != 2 || pads.iter().any(|p| p.layers & (1 << l) != 0 && p.shape.sdf(at) <= 1e-6) {
                continue;
            }
            let (u, v) = (dirs[0], dirs[1]);
            let cos = (u.x * v.x + u.y * v.y) / (u.len() * v.len());
            let turn = 180.0 - cos.clamp(-1.0, 1.0).acos().to_degrees();
            if turn > 1.0 {
                bends += 1;
                sharpest = sharpest.max(turn);
            }
        }
        // The shortest way through the pads: a spanning tree of their middles.
        let centres: Vec<crate::geom::Pt> = pads.iter().map(|p| p.shape.c).collect();
        let mut tree = 0.0;
        if centres.len() >= 2 {
            let mut inside = vec![false; centres.len()];
            let mut best = vec![f64::INFINITY; centres.len()];
            best[0] = 0.0;
            for _ in 0..centres.len() {
                let Some(i) = (0..centres.len()).filter(|&i| !inside[i]).min_by(|&a, &c| best[a].total_cmp(&best[c])) else { break };
                inside[i] = true;
                tree += best[i];
                for j in 0..centres.len() {
                    if !inside[j] {
                        best[j] = best[j].min(centres[i].dist(centres[j]));
                    }
                }
            }
        }
        let length: f64 = ts.iter().map(|t| t.a.dist(t.b)).sum();
        out.push(LineReport {
            bends,
            sharpest,
            detour: if tree > 0.0 { (length / tree - 1.0).max(0.0) } else { 0.0 },
            extra: if tree > 0.0 { (length - tree).max(0.0) } else { 0.0 },
            net,
            class: class.name.clone(),
            z0: lim.z0,
            width: class.track_width,
            narrowest: ts.iter().map(|t| t.width).fold(f64::INFINITY, f64::min),
            widest: ts.iter().map(|t| t.width).fold(0.0, f64::max),
            off_layer: ts.iter().filter(|t| !lim.layers.is_empty() && !lim.layers.contains(&b.layers[t.layer])).count(),
            layers,
            vias,
            vias_against: !lim.vias && vias > 0,
            length,
            beside: b.vias.iter().filter(|v| v.net != net && b.zones.iter().any(|z| z.net == v.net) && ts.iter().any(|t| dist_pt_seg(v.pos, t.a, t.b) < t.width / 2.0 + class.clearance + 2.0 * v.dia)).count(),
            ground,
        });
    }
    out
}

impl LineReport {
    /// One line of text for the check.
    pub fn describe(&self, b: &Board) -> String {
        let mut s = format!("{} ({}{})", b.net_name(self.net), self.class, self.z0.map_or(String::new(), |z| format!(", {z} Ω")));
        if self.length == 0.0 {
            return s + ": not laid yet";
        }
        let mm = |v: f64| (v * 1000.0).round() / 1000.0;
        s += &format!(": {} mm", mm(self.width));
        if self.narrowest < self.width - 1e-6 {
            s += &format!(" (down to {} at a pad)", mm(self.narrowest));
        }
        s += &format!(" on {}, {:.1} mm, {} via{}", self.layers.join(" "), self.length, self.vias, if self.vias == 1 { "" } else { "s" });
        if self.bends > 0 {
            s += &format!(", {} bend{} (sharpest {:.0}°)", self.bends, if self.bends == 1 { "" } else { "s" }, self.sharpest);
        }
        if self.wanders() {
            s += &format!(", {:.1} mm ({:.0} %) longer than straight", self.extra, self.detour * 100.0);
        }
        if self.beside > 0 {
            s += &format!(", {} ground vias beside it", self.beside);
        }
        if self.off_layer > 0 {
            s += &format!("; {} tracks off its layers", self.off_layer);
        }
        if self.vias_against {
            s += "; vias where the class allows none";
        }
        if let Some((layer, under, bare)) = &self.ground {
            s += &match (under, *bare > 0.05) {
                (0, false) => format!("; {layer} whole under it"),
                (n, bare_part) => format!("; {layer}: {n} of other nets under it{}", if bare_part { format!(", {bare:.1} mm with no zone under it") } else { String::new() }),
            };
        }
        s
    }

    /// What is wrong with the way it is laid, if anything: what a routing afresh lays again.
    /// Not what lies under it, which is the rest of the board's doing.
    pub fn fault(&self) -> Option<String> {
        if self.off_layer > 0 {
            Some(format!("has {} tracks off its layers", self.off_layer))
        } else if self.vias_against {
            Some(format!("takes {} vias", self.vias))
        } else if self.z0.is_some() && self.sharpest >= SHARP {
            Some(format!("turns {:.0}°", self.sharpest))
        } else if self.wanders() {
            Some(format!("is {:.1} mm longer than straight", self.extra))
        } else {
            None
        }
    }

    /// A radio line that goes round something it need not.
    pub fn wanders(&self) -> bool {
        self.z0.is_some() && self.detour > DETOUR && self.extra > DETOUR_MM
    }

    /// Does it keep its limits? A line with an impedance also goes straight: no corner of a
    /// right angle or more, and no more than a tenth longer than the way through its pads.
    pub fn ok(&self) -> bool {
        let straight = self.z0.is_none() || (self.sharpest < SHARP && !self.wanders());
        straight && self.off_layer == 0 && !self.vias_against && self.ground.as_ref().is_none_or(|g| g.1 == 0 && g.2 <= 0.05)
    }
}

/// The limits of radio lines a design rules file carries, as `rules` wrote them.
pub fn read_limits(text: &str) -> Vec<ClassLimit> {
    let mut out: Vec<ClassLimit> = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let l = line.trim();
        if l == RULES_END {
            inside = false;
        } else if begins(l) {
            inside = true;
        } else if let (true, Some(rest)) = (inside, l.strip_prefix("(rule \"pcbcraft ")) {
            let Some((what, class)) = rest.trim_end_matches('"').split_once(": ") else { continue };
            let words: Vec<&str> = what.split_whitespace().collect();
            let known = matches!(words.as_slice(), ["layers", ..] | ["no", "vias"] | ["z0", _] | ["ground", _, _, ..]);
            if !known {
                continue;
            }
            let i = out.iter().position(|c| c.class == class).unwrap_or_else(|| {
                out.push(ClassLimit { class: class.to_string(), vias: true, ..Default::default() });
                out.len() - 1
            });
            match words.as_slice() {
                ["layers", ls @ ..] => out[i].layers = ls.iter().map(|s| s.to_string()).collect(),
                ["no", "vias"] => out[i].vias = false,
                ["z0", z] => out[i].z0 = z.parse().ok(),
                ["ground", layer, margin, more @ ..] => {
                    out[i].ground = Some((layer.to_string(), margin.parse().unwrap_or(0.0)));
                    for kv in more.chunks(2) {
                        match kv {
                            ["pitch", v] => out[i].pitch = v.parse().ok(),
                            ["gap", v] => out[i].gap = v.parse().ok(),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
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
    let mut out = Vec::new();
    let mut inside = false;
    let mut within: Option<f64> = None;
    for line in text.lines() {
        let l = line.trim();
        if l == RULES_END {
            inside = false;
        } else if begins(l) {
            inside = true;
        } else if inside {
            if let Some(rest) = l.strip_prefix("(rule \"pcbcraft match within ") {
                within = rest.split([' ', ':']).next().and_then(|v| v.parse().ok());
            } else if let (Some(w), Some(cond)) = (within, l.strip_prefix("(condition \"")) {
                let nets: Vec<String> = cond.split('\'').skip(1).step_by(2).map(String::from).collect();
                if nets.len() >= 2 {
                    out.push(Match { nets, within: w });
                }
                within = None;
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

/// What is odd about classes asked for on this board. `limits`: the narrowest track, the
/// smallest gap and the smallest via (pad and drill) the maker makes.
pub fn check(board: &Board, specs: &[ClassSpec], limits: Option<(f64, f64, f64, f64)>) -> Vec<String> {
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
        if let Some((track, space, via, drill)) = limits {
            let low = |what: &str, v: Option<f64>, least: f64| v.filter(|v| *v < least - 1e-9).map(|v| format!("class {}: {what} {v} mm is below what the maker makes ({least} mm)", s.name));
            out.extend([low("track", s.track_width, track), low("pair track", s.diff_pair_width, track), low("clearance", s.clearance, space), low("pair gap", s.diff_pair_gap, space), low("via", s.via_diameter, via), low("via drill", s.via_drill, drill)].into_iter().flatten());
        }
        if let (Some(d), Some(h)) = (s.via_diameter, s.via_drill) {
            if d <= h {
                out.push(format!("class {}: a via of {d} mm cannot have a {h} mm hole", s.name));
            }
        }
        // A track wider than a pad cannot run into it: the router then lays the whole net at
        // the default width.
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
                out.push(format!("class {}: {} of its nets end on pads narrower than the {w} mm track, and may be routed at the default width instead: {}{}", s.name, narrow.len(), list.join(", "), if narrow.len() > 6 { " …" } else { "" }));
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
        for (other, _) in &s.apart {
            if other != "Default" && !specs.iter().any(|x| &x.name == other) && !board.classes.iter().any(|x| &x.name == other) {
                out.push(format!("class {}: asked to keep apart from {other}, and there is no such class", s.name));
            }
        }
        for m in &s.matches {
            for net in &m.nets {
                if !board.nets.iter().any(|n| n == net) {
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
    /// Length of `a`'s track that has `b`'s nearer than wished, mm.
    pub length: f64,
    /// Copper to copper at the nearest point, mm.
    pub least: f64,
}

/// Every pair of nets whose classes wish to keep apart and whose tracks come nearer than that,
/// the longest stretch first.
pub fn near(board: &Board) -> Vec<Near> {
    let mut out: Vec<Near> = Vec::new();
    if board.apart.is_empty() {
        return out;
    }
    for (i, t) in board.tracks.iter().enumerate() {
        for u in board.tracks.iter().skip(i + 1).filter(|u| u.layer == t.layer && u.net != t.net) {
            let Some(by) = board.wish(t.net, u.net) else { continue };
            let copper = (t.width + u.width) / 2.0;
            if crate::geom::dist_seg_seg(t.a, t.b, u.a, u.b) >= by + copper {
                continue;
            }
            // Along the first track in steps of a tenth of a millimetre.
            let run = t.a.dist(t.b);
            let steps = (run / 0.1).ceil().max(1.0) as usize;
            let (mut length, mut least) = (0.0, f64::INFINITY);
            for k in 0..=steps {
                let p = t.a + (t.b - t.a) * (k as f64 / steps as f64);
                let d = crate::geom::dist_pt_seg(p, u.a, u.b) - copper;
                if d < by {
                    length += run / (steps + 1) as f64;
                    least = least.min(d);
                }
            }
            let (a, b) = (t.net.min(u.net), t.net.max(u.net));
            match out.iter_mut().find(|n| n.a == a && n.b == b && n.layer == t.layer) {
                Some(n) => {
                    n.length += length;
                    n.least = n.least.min(least);
                }
                None => out.push(Near { a, b, layer: t.layer, by, length, least }),
            }
        }
    }
    out.retain(|n| n.length > 0.0);
    out.sort_by(|x, y| y.length.total_cmp(&x.length).then(x.a.cmp(&y.a)).then(x.b.cmp(&y.b)));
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
}
