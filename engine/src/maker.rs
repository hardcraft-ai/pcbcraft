// SPDX-License-Identifier: Apache-2.0
//! Board manufacturers: what a maker can produce and how it builds a board of a given layer count.
//! A profile is data (`makers/NAME.json`), so adding a maker means adding a file.

use crate::board::Board;
use crate::json::Json;
use crate::kicad::Doc;
use crate::sexpr::Sx;

/// Per maker: its limits, and its catalogue of layer build-ups.
const PROFILES: [(&str, &str, &str); 1] = [("jlcpcb", include_str!("../makers/jlcpcb.json"), include_str!("../makers/jlcpcb-stackups.json"))];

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
    /// Finished board thickness the maker sells it as, mm.
    pub nominal: f64,
    pub outer_oz: f64,
    pub inner_oz: f64,
    /// The build-up made when none is asked for.
    pub default: bool,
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
    catalogue: Vec<Stackup>,
}

impl Maker {
    pub fn load(name: &str) -> Result<Maker, String> {
        let src = PROFILES.iter().find(|p| p.0.eq_ignore_ascii_case(name)).ok_or_else(|| format!("no maker '{name}': one of {}", names().join(", ")))?;
        let data = Json::parse(src.1)?;
        let catalogue = Json::parse(src.2)?
            .as_arr()
            .iter()
            .filter_map(|e| {
                let f = |k: &str| e.get(k).and_then(|v| v.as_f64());
                let layers: Vec<StackLayer> = e
                    .get("stack")?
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
                    .collect();
                let st = Stackup {
                    name: e.get("name")?.as_str()?.to_string(),
                    nominal: f("thickness").unwrap_or(1.6),
                    outer_oz: f("outer_oz").unwrap_or(1.0),
                    inner_oz: f("inner_oz").unwrap_or(0.5),
                    default: e.get("default").and_then(|d| d.as_bool()).unwrap_or(false),
                    layers,
                };
                // An entry whose copper count does not match its layer count is a data slip.
                (st.copper_layers() == f("layers")? as usize).then_some(st)
            })
            .collect();
        Ok(Maker { name: data.get("name").and_then(|n| n.as_str()).unwrap_or(name).to_string(), data, catalogue })
    }

    /// The profile as it is, for the parts of it other modules read (`hdi`).
    pub fn data(&self) -> &Json {
        &self.data
    }

    /// Every build-up in the catalogue.
    pub fn catalogue(&self) -> &[Stackup] {
        &self.catalogue
    }

    /// Layer counts the maker has a build-up for.
    pub fn layer_counts(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.catalogue.iter().map(|s| s.copper_layers()).collect();
        v.sort();
        v.dedup();
        v
    }

    /// Every build-up for a layer count, the usual one first: 1.6 mm before other thicknesses,
    /// standard copper before heavy, the maker's default before the named alternatives.
    pub fn stackups(&self, layers: usize) -> Vec<&Stackup> {
        let mut v: Vec<&Stackup> = self.catalogue.iter().filter(|s| s.copper_layers() == layers).collect();
        v.sort_by(|a, b| {
            let key = |s: &Stackup| ((s.nominal - 1.6).abs(), s.outer_oz, s.inner_oz, !s.default);
            key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal)
        });
        v
    }

    /// A build-up by name (and thickness, when the name is used for several).
    pub fn stackup_named(&self, layers: usize, name: &str, thickness: Option<f64>) -> Option<Stackup> {
        self.stackups(layers).into_iter().find(|s| s.name.eq_ignore_ascii_case(name) && thickness.is_none_or(|t| (s.nominal - t).abs() < 1e-6)).cloned()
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

    /// The build-up a board of this layer count gets when nothing else is asked for.
    pub fn stackup(&self, layers: usize) -> Option<Stackup> {
        self.stackups(layers).first().map(|s| (*s).clone())
    }

    /// Where the board's design rules ask for more than the maker's standard service delivers.
    pub fn check(&self, board: &Board) -> Vec<String> {
        self.check_with(board, None)
    }

    /// As `check`, with the board's build-up for its blind and buried vias.
    pub fn check_with(&self, board: &Board, stack: Option<&Stackup>) -> Vec<String> {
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
        let in_pads = crate::drc::vias_in_pads(board);
        if in_pads > 0 {
            out.push(format!("{in_pads} via(s) stand in a pad: order them filled and capped (via in pad) from {}", self.name));
        }
        // Blind and buried vias: as the maker makes them, when its profile says.
        if let Some(lim) = crate::hdi::Limits::of(self) {
            out.extend(crate::hdi::check(board, stack, &lim));
            return out;
        }
        // Else each pair of layers drilled is a pressing of its own.
        let nl = board.layers.len();
        let mut pairs: Vec<((usize, usize), usize)> = Vec::new();
        for v in board.vias.iter().filter(|v| !v.through(nl)) {
            let span = v.span.unwrap_or((0, nl - 1));
            match pairs.iter_mut().find(|(s, _)| *s == span) {
                Some((_, n)) => *n += 1,
                None => pairs.push((span, 1)),
            }
        }
        if !pairs.is_empty() {
            pairs.sort();
            let list: Vec<String> = pairs.iter().map(|&((a, b), n)| format!("{}-{} {n}", board.layers[a], board.layers[b])).collect();
            out.push(format!("blind or buried vias in {} drill pair(s) ({}): order the board as HDI from {}", pairs.len(), list.join(", "), self.name));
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
    if n < 2 || !n.is_multiple_of(2) || n > 16 {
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
    doc.reindex();
    Ok(())
}

/// The layer build-up a board file carries, if it carries one: copper and what lies between,
/// front to back.
pub fn stack_of(doc: &Doc) -> Option<Stackup> {
    let st = doc.root.child("setup")?.child("stackup")?;
    let mut layers: Vec<StackLayer> = Vec::new();
    for l in st.children("layer") {
        let kind = l.child("type").and_then(|t| t.text(1)).unwrap_or("");
        if kind == "copper" {
            layers.push(StackLayer { kind: "copper".into(), thickness: l.child("thickness").and_then(|t| t.f64(1)).unwrap_or(0.035), material: String::new(), epsilon_r: 0.0 });
        } else if kind == "core" || kind == "prepreg" {
            // One dielectric may be several plies: each `addsublayer` starts the next.
            let mut ply = StackLayer { kind: kind.into(), thickness: 0.0, material: String::new(), epsilon_r: 0.0 };
            for item in &l.items()[1..] {
                match item.head() {
                    "thickness" => ply.thickness = item.f64(1).unwrap_or(0.0),
                    "material" => ply.material = item.text(1).unwrap_or("").to_string(),
                    "epsilon_r" => ply.epsilon_r = item.f64(1).unwrap_or(0.0),
                    _ if matches!(item, Sx::Atom(a) if a == "addsublayer") => {
                        layers.push(std::mem::replace(&mut ply, StackLayer { kind: kind.into(), thickness: 0.0, material: String::new(), epsilon_r: 0.0 }));
                    }
                    _ => {}
                }
            }
            layers.push(ply);
        }
    }
    let coppers = layers.iter().filter(|l| l.kind == "copper").count();
    if coppers < 2 {
        return None;
    }
    let (outer, inner) = (layers.first()?.thickness, layers.iter().filter(|l| l.kind == "copper").nth(1).map(|l| l.thickness).unwrap_or(0.0));
    let nominal = layers.iter().map(|l| l.thickness).sum();
    Some(Stackup { name: "the board's own".into(), nominal, outer_oz: outer / 0.035, inner_oz: if coppers > 2 { inner / 0.035 } else { 0.0 }, default: false, layers })
}

/// Write the maker's layer build-up into the board file.
pub fn set_stackup(doc: &mut Doc, st: &Stackup) -> Result<(), String> {
    let plain = |name: &str, kind: &str| Sx::list("layer", vec![Sx::str(name), Sx::list("type", vec![Sx::str(kind)])]);
    let mask = |name: &str, kind: &str| Sx::list("layer", vec![Sx::str(name), Sx::list("type", vec![Sx::str(kind)]), Sx::list("thickness", vec![Sx::num(0.01)])]);
    let mut v = vec![plain("F.SilkS", "Top Silk Screen"), plain("F.Paste", "Top Solder Paste"), mask("F.Mask", "Top Solder Mask")];
    let coppers = st.copper_layers();
    let (mut cu, mut diel) = (0, 0);
    let mut k = 0;
    while k < st.layers.len() {
        let l = &st.layers[k];
        if l.kind == "copper" {
            let name = if cu == 0 { "F.Cu".to_string() } else if cu == coppers - 1 { "B.Cu".to_string() } else { format!("In{cu}.Cu") };
            cu += 1;
            v.push(Sx::list("layer", vec![Sx::str(name), Sx::list("type", vec![Sx::str("copper")]), Sx::list("thickness", vec![Sx::num(l.thickness)])]));
            k += 1;
            continue;
        }
        // Everything between two copper layers is one dielectric in KiCad; several plies are its
        // sublayers.
        let mut end = k;
        while end < st.layers.len() && st.layers[end].kind != "copper" {
            end += 1;
        }
        let plies = &st.layers[k..end];
        diel += 1;
        let kind = if plies.iter().any(|p| p.kind == "core") { "core" } else { "prepreg" };
        let mut items = vec![Sx::str(format!("dielectric {diel}")), Sx::list("type", vec![Sx::str(kind)])];
        for (n, ply) in plies.iter().enumerate() {
            if n > 0 {
                items.push(Sx::atom("addsublayer"));
            }
            items.push(Sx::list("thickness", vec![Sx::num(ply.thickness)]));
            if !ply.material.is_empty() {
                items.push(Sx::list("material", vec![Sx::str(ply.material.clone())]));
            }
            if ply.epsilon_r > 0.0 {
                items.push(Sx::list("epsilon_r", vec![Sx::num(ply.epsilon_r)]));
            }
        }
        v.push(Sx::list("layer", items));
        k = end;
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
