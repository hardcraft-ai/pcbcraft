// SPDX-License-Identifier: Apache-2.0
//! Board manufacturers: what a maker can produce and how it builds a board of a given layer count.
//! A profile is data (`makers/NAME.json`), so adding a maker means adding a file.

use crate::board::Board;
use crate::json::Json;
use crate::kicad::Doc;
use crate::sexpr::Sx;

const PROFILES: [(&str, &str); 1] = [("jlcpcb", include_str!("../makers/jlcpcb.json"))];

pub fn names() -> Vec<&'static str> {
    PROFILES.iter().map(|p| p.0).collect()
}

/// The smallest features a maker produces without extra cost, for one layer count.
#[derive(Clone, Debug)]
pub struct Limits {
    pub track: f64,
    pub space: f64,
    pub via_drill: f64,
    pub via_dia: f64,
    pub edge: f64,
    pub hole_to_hole: f64,
}

#[derive(Clone, Debug)]
pub struct StackLayer {
    /// "copper", "core" or "prepreg".
    pub kind: String,
    pub thickness: f64,
    pub material: String,
    pub epsilon_r: f64,
}

#[derive(Clone, Debug)]
pub struct Stackup {
    pub name: String,
    pub layers: Vec<StackLayer>,
}

impl Stackup {
    pub fn copper_layers(&self) -> usize {
        self.layers.iter().filter(|l| l.kind == "copper").count()
    }

    pub fn thickness(&self) -> f64 {
        self.layers.iter().map(|l| l.thickness).sum()
    }
}

pub struct Maker {
    pub name: String,
    data: Json,
}

impl Maker {
    pub fn load(name: &str) -> Result<Maker, String> {
        let src = PROFILES.iter().find(|p| p.0.eq_ignore_ascii_case(name)).ok_or_else(|| format!("no maker '{name}': one of {}", names().join(", ")))?;
        let data = Json::parse(src.1)?;
        Ok(Maker { name: data.get("name").and_then(|n| n.as_str()).unwrap_or(name).to_string(), data })
    }

    /// Layer counts the profile has a stackup for.
    pub fn layer_counts(&self) -> Vec<usize> {
        match self.data.get("stackups") {
            Some(Json::Obj(v)) => v.iter().filter_map(|(k, _)| k.parse().ok()).collect(),
            _ => Vec::new(),
        }
    }

    pub fn limits(&self, layers: usize) -> Option<Limits> {
        let rules = self.data.get("limits")?;
        // The entry for this layer count, or the nearest one below it.
        let mut keys: Vec<usize> = match rules {
            Json::Obj(v) => v.iter().filter_map(|(k, _)| k.parse().ok()).collect(),
            _ => return None,
        };
        keys.sort();
        let key = keys.iter().rev().find(|&&k| k <= layers).or(keys.first())?;
        let r = rules.get(&key.to_string())?;
        let f = |k: &str| r.get(k).and_then(|v| v.as_f64());
        Some(Limits { track: f("track")?, space: f("space")?, via_drill: f("via_drill")?, via_dia: f("via_dia")?, edge: f("edge")?, hole_to_hole: f("hole_to_hole")? })
    }

    pub fn stackup(&self, layers: usize) -> Option<Stackup> {
        let s = self.data.get("stackups")?.get(&layers.to_string())?;
        Some(Stackup {
            name: s.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string(),
            layers: s
                .get("layers")?
                .as_arr()
                .iter()
                .filter_map(|l| {
                    Some(StackLayer {
                        kind: l.get("type")?.as_str()?.to_string(),
                        thickness: l.get("thickness")?.as_f64()?,
                        material: l.get("material").and_then(|m| m.as_str()).unwrap_or("").to_string(),
                        epsilon_r: l.get("epsilon_r").and_then(|m| m.as_f64()).unwrap_or(0.0),
                    })
                })
                .collect(),
        })
    }

    /// Where the board's design rules ask for more than the maker's standard service delivers.
    pub fn check(&self, board: &Board) -> Vec<String> {
        let Some(l) = self.limits(board.layers.len()) else { return Vec::new() };
        let mut out = Vec::new();
        let mut one = |what: &str, have: f64, min: f64| {
            if have < min - 1e-9 {
                out.push(format!("{what} {have} mm is below {}'s standard {min} mm for {} layers (extra cost, or not made)", self.name, board.layers.len()));
            }
        };
        let r = &board.rules;
        one("track width", r.track_width, l.track);
        one("clearance", r.clearance, l.space);
        one("via drill", r.via_drill, l.via_drill);
        one("via diameter", r.via_dia, l.via_dia);
        one("copper to edge clearance", r.edge_clearance, l.edge);
        for c in &board.classes {
            one(&format!("class {} track width", c.name), c.track_width, l.track);
            one(&format!("class {} clearance", c.name), c.clearance, l.space);
        }
        out
    }

    /// Raise the board's rules to what the maker can produce.
    pub fn apply(&self, board: &mut Board) {
        let Some(l) = self.limits(board.layers.len()) else { return };
        let r = &mut board.rules;
        r.track_width = r.track_width.max(l.track);
        r.clearance = r.clearance.max(l.space);
        r.via_drill = r.via_drill.max(l.via_drill);
        r.via_dia = r.via_dia.max(l.via_dia);
        r.edge_clearance = r.edge_clearance.max(l.edge);
        r.hole_to_hole = r.hole_to_hole.max(l.hole_to_hole);
        for c in board.classes.iter_mut() {
            c.track_width = c.track_width.max(l.track);
            c.clearance = c.clearance.max(l.space);
            c.via_drill = c.via_drill.max(l.via_drill);
            c.via_dia = c.via_dia.max(l.via_dia);
        }
    }
}

/// Give the board file `n` copper layers. Inner layers that go take their zones with them;
/// tracks have to be routed again by the caller.
pub fn set_copper_layers(doc: &mut Doc, n: usize) -> Result<(), String> {
    if n < 2 || n % 2 != 0 || n > 16 {
        return Err("copper layers: an even number from 2 to 16".into());
    }
    let inner = |name: &str| name.starts_with("In") && name.ends_with(".Cu");
    let keep: Vec<String> = (1..n - 1).map(|i| format!("In{i}.Cu")).collect();
    let root = doc.root.items_mut().ok_or("bad board file")?;
    let layers = root.iter_mut().find(|c| c.head() == "layers").and_then(|l| l.items_mut()).ok_or("board file without a layer table")?;
    layers.retain(|l| !l.text(1).map(inner).unwrap_or(false));
    let at = layers.iter().position(|l| l.text(1) == Some("F.Cu")).map(|i| i + 1).unwrap_or(1);
    for (i, name) in keep.iter().enumerate() {
        layers.insert(at + i, Sx::List(vec![Sx::atom((4 + 2 * i).to_string()), Sx::str(name.clone()), Sx::atom("signal")]));
    }
    root.retain(|c| {
        if c.head() != "zone" {
            return true;
        }
        let on = |name: &str| !inner(name) || keep.iter().any(|k| k == name);
        let single = c.child("layer").and_then(|l| l.text(1)).map(on).unwrap_or(true);
        let multi = c.child("layers").map(|l| (1..l.items().len()).filter_map(|i| l.text(i)).all(on)).unwrap_or(true);
        single && multi
    });
    Ok(())
}

/// Write the maker's layer build-up into the board file.
pub fn set_stackup(doc: &mut Doc, st: &Stackup) -> Result<(), String> {
    let plain = |name: &str, kind: &str| Sx::list("layer", vec![Sx::str(name), Sx::list("type", vec![Sx::str(kind)])]);
    let mask = |name: &str, kind: &str| Sx::list("layer", vec![Sx::str(name), Sx::list("type", vec![Sx::str(kind)]), Sx::list("thickness", vec![Sx::num(0.01)])]);
    let mut v = vec![plain("F.SilkS", "Top Silk Screen"), plain("F.Paste", "Top Solder Paste"), mask("F.Mask", "Top Solder Mask")];
    let coppers = st.copper_layers();
    let (mut cu, mut diel) = (0, 0);
    for l in &st.layers {
        if l.kind == "copper" {
            let name = if cu == 0 { "F.Cu".to_string() } else if cu == coppers - 1 { "B.Cu".to_string() } else { format!("In{cu}.Cu") };
            cu += 1;
            v.push(Sx::list("layer", vec![Sx::str(name), Sx::list("type", vec![Sx::str("copper")]), Sx::list("thickness", vec![Sx::num(l.thickness)])]));
        } else {
            diel += 1;
            let mut items = vec![Sx::str(format!("dielectric {diel}")), Sx::list("type", vec![Sx::str(l.kind.clone())]), Sx::list("thickness", vec![Sx::num(l.thickness)])];
            if !l.material.is_empty() {
                items.push(Sx::list("material", vec![Sx::str(l.material.clone())]));
            }
            if l.epsilon_r > 0.0 {
                items.push(Sx::list("epsilon_r", vec![Sx::num(l.epsilon_r)]));
            }
            v.push(Sx::list("layer", items));
        }
    }
    v.extend([mask("B.Mask", "Bottom Solder Mask"), plain("B.Paste", "Bottom Solder Paste"), plain("B.SilkS", "Bottom Silk Screen")]);
    v.push(Sx::list("copper_finish", vec![Sx::str("None")]));
    v.push(Sx::list("dielectric_constraints", vec![Sx::atom("no")]));
    let stackup = Sx::list("stackup", v);

    let root = doc.root.items_mut().ok_or("bad board file")?;
    let thickness = st.thickness() + 0.02;
    if let Some(g) = root.iter_mut().find(|c| c.head() == "general").and_then(|g| g.items_mut()) {
        g.retain(|c| c.head() != "thickness");
        g.insert(1, Sx::list("thickness", vec![Sx::num((thickness * 1000.0).round() / 1000.0)]));
    }
    match root.iter_mut().find(|c| c.head() == "setup").and_then(|s| s.items_mut()) {
        Some(setup) => {
            setup.retain(|c| c.head() != "stackup");
            setup.insert(1, stackup);
        }
        None => {
            let at = root.iter().position(|c| c.head() == "layers").map(|i| i + 1).unwrap_or(1);
            root.insert(at, Sx::list("setup", vec![stackup]));
        }
    }
    Ok(())
}
