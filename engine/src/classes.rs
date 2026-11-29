// SPDX-License-Identifier: Apache-2.0
//! Net classes: the nets of a board sorted by what they carry, each kind with the track it needs.
//!
//! What a net is (one half of a pair, a radio line, a supply for so many amperes, a plain
//! signal) is a judgement, made by a person or by their AI from the schematic. This module does
//! the clerical work around the judgement. It lists the nets with what can be seen of them
//! (`digest`), and it writes a decision down where KiCad and the router both read it: classes
//! and their members in the project file (`write_project`), lengths that must agree as design
//! rules beside it (`rules`), so that KiCad's own check holds the board to the same figures.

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
    pub via_diameter: Option<f64>,
    pub via_drill: Option<f64>,
    pub diff_pair_width: Option<f64>,
    pub diff_pair_gap: Option<f64>,
    /// Net names; `*` and `?` stand for any run of characters and any one.
    pub nets: Vec<String>,
    pub matches: Vec<Match>,
    /// The reasoning, kept with the class for whoever reviews it.
    pub why: String,
}

/// Read the classes asked for:
/// `{"classes": [{"name": "USB", "track_width": 0.2, "nets": ["/USB_P", "/USB_N"],
///   "pairs": [["/USB_P", "/USB_N"]], "within": 0.5, "why": "..."}]}`.
/// `pairs` with `within` is short for `"match": [{"nets": [...], "within": 0.5}]`, which also
/// takes bundles of more than two nets.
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
        if let Some(m) = matches.iter().find(|m| m.nets.len() < 2) {
            return Err(format!("class {name}: a match needs two nets or more, got {:?}", m.nets));
        }
        out.push(ClassSpec {
            track_width: num("track_width")?,
            clearance: num("clearance")?,
            via_diameter: num("via_diameter")?,
            via_drill: num("via_drill")?,
            diff_pair_width: num("diff_pair_width")?,
            diff_pair_gap: num("diff_pair_gap")?,
            nets: c.get("nets").map(names).unwrap_or_default(),
            matches,
            why: c.get("why").and_then(|w| w.as_str()).unwrap_or("").to_string(),
            name,
        });
    }
    Ok(out)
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

const RULES_BEGIN: &str = "# pcbcraft: lengths that must agree. Written by pcbcraft classes, and written anew by it.";
const RULES_END: &str = "# pcbcraft: end";

/// The matches as KiCad design rules. KiCad's `skew` holds every net of a rule to the longest
/// of them.
pub fn rules(specs: &[ClassSpec]) -> String {
    let mut s = String::new();
    for m in specs.iter().flat_map(|c| &c.matches) {
        let cond: Vec<String> = m.nets.iter().map(|net| format!("A.NetName == '{net}'")).collect();
        s.push_str(&format!(
            "(rule \"pcbcraft match within {}: {}\"\n\t(condition \"{}\")\n\t(constraint skew (max {:.4}mm)))\n",
            m.within,
            m.nets.join(" "),
            cond.join(" || "),
            m.within
        ));
    }
    s
}

/// Put the rules into the text of a design rules file, in place of those written the last time.
/// Rules a person wrote stay as they are.
pub fn merge_rules(old: &str, block: &str) -> String {
    let mut kept = String::new();
    let mut inside = false;
    for line in old.lines() {
        if line.trim() == RULES_BEGIN {
            inside = true;
        } else if line.trim() == RULES_END {
            inside = false;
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
        if l == RULES_BEGIN {
            inside = true;
        } else if l == RULES_END {
            inside = false;
        } else if inside {
            if let Some(rest) = l.strip_prefix("(rule \"pcbcraft match within ") {
                within = rest.split(':').next().and_then(|v| v.trim().parse().ok());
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
    /// What it looks like from its pins: "supply", "ground", "radio", "crystal", "switching".
    pub signs: Vec<String>,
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
    None
}

/// Every net with two pads or more, and what its name and its pins show.
pub fn digest(board: &Board) -> Vec<NetInfo> {
    let n = board.nets.len();
    let mut info: Vec<NetInfo> = (0..n)
        .map(|net| NetInfo { net, name: board.nets[net].clone(), pads: 0, class: board.class_of(net).name, narrow: f64::INFINITY, pins: Vec::new(), pair: None, signs: Vec::new(), length: 0.0 })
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
            if let Some(s) = sign_of(&pad.func) {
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
    for c in crate::planes::rank(board) {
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
    }
}
