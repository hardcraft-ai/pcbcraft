// SPDX-License-Identifier: Apache-2.0
//! Board fabs: what a fab can produce and how it builds a board of a given layer count.
//! A profile is data, kept in SourceCraft with the fab's whole catalogue of build-ups (its `fabs/` folder,
//! read here through `sourcecraft::fabs`): the fab a board is checked against and the fab a product's
//! runs are kept by are one. Adding a fab means adding its files there.

use crate::board::Board;
use crate::json::Json;
use crate::kicad::Doc;
use crate::sexpr::Sx;

pub fn names() -> Vec<&'static str> {
    sourcecraft::fabs::names()
}

/// The smallest features a fab produces without extra cost, for one layer count.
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
    /// Finished board thickness the fab sells it as, mm.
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

/// A via's size at a fab (`Maker::via_cost`).
#[derive(Clone, Debug, PartialEq)]
pub enum ViaCost {
    /// Made without extra cost.
    Standard,
    /// Made at extra cost.
    Extra,
    /// Smaller than the fab makes: its smallest via, pad and hole.
    NotMade { dia: f64, drill: f64 },
    /// Under the standard size, and the profile does not say whether it costs extra or is not made.
    Below,
}

pub struct Maker {
    pub name: String,
    data: Json,
    catalogue: Vec<Stackup>,
}

impl Maker {
    pub fn load(name: &str) -> Result<Maker, String> {
        let (profile, stackups) = sourcecraft::fabs::sources(name).map_err(|_| format!("no fab '{name}': one of {}", names().join(", ")))?;
        let data = Json::parse(profile)?;
        let catalogue = Json::parse(stackups)?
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

    /// Layer counts the fab has a build-up for.
    pub fn layer_counts(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.catalogue.iter().map(|s| s.copper_layers()).collect();
        v.sort();
        v.dedup();
        v
    }

    /// Every build-up for a layer count, the usual one first: 1.6 mm before other thicknesses,
    /// standard copper before heavy, the fab's default before the named alternatives.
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

    /// The fab's smallest features as KiCad's board minimums (`board.design_settings.rules` of
    /// the project file), for a board of this many layers: what it makes at all, the smallest
    /// via as well (at extra cost, which the fab check tells), so that KiCad's own check holds
    /// the board to the fab and not to KiCad's defaults.
    pub fn minimums(&self, layers: usize) -> Vec<(&'static str, f64)> {
        let Some(l) = self.limits(layers) else { return Vec::new() };
        let rules = self.data.get("limits").and_then(|r| {
            let mut keys: Vec<usize> = match r {
                Json::Obj(v) => v.iter().filter_map(|(k, _)| k.parse().ok()).collect(),
                _ => Vec::new(),
            };
            keys.sort();
            let key = keys.iter().rev().find(|&&k| k <= layers).or(keys.first())?;
            r.get(&key.to_string()).cloned()
        });
        let f = |k: &str| rules.as_ref().and_then(|r| r.get(k)).and_then(|v| v.as_f64());
        let smallest = |k: &str| self.data.get("via").and_then(|v| v.get("smallest")).and_then(|v| v.get(k)).and_then(|v| v.as_f64());
        let mut out = vec![("min_clearance", l.space), ("min_track_width", l.track), ("min_copper_edge_clearance", l.edge), ("min_hole_to_hole", l.hole_to_hole)];
        out.extend(f("hole_to_track").map(|v| ("min_hole_clearance", v)));
        out.push(("min_via_diameter", smallest("dia").unwrap_or(l.via_dia)));
        out.push(("min_through_hole_diameter", smallest("drill").unwrap_or(l.via_drill)));
        out.extend(f("via_dia_over_drill").map(|v| ("min_via_annular_width", v / 2.0)));
        out
    }

    /// What a via of this pad and hole is at the fab on a board of this many layers: of its
    /// standard size, made at extra cost, or smaller than it makes. A via under the standard size
    /// is not always extra: JLCPCB's surcharge is for a hole of 0.15 mm or less, or of 0.25 mm or
    /// less in a pad under 0.45 mm, as its profile's `via` says.
    pub fn via_cost(&self, layers: usize, dia: f64, drill: f64) -> ViaCost {
        let e = 1e-9;
        if let Some(l) = self.limits(layers) {
            if drill >= l.via_drill - e && dia >= l.via_dia - e {
                return ViaCost::Standard;
            }
        }
        let Some(v) = self.data.get("via") else { return ViaCost::Below };
        let f = |j: &Json, k: &str| j.get(k).and_then(|x| x.as_f64());
        if let Some(sm) = v.get("smallest") {
            let (sd, sh) = (f(sm, "dia").unwrap_or(0.0), f(sm, "drill").unwrap_or(0.0));
            if drill < sh - e || dia < sd - e {
                return ViaCost::NotMade { dia: sd, drill: sh };
            }
        }
        let Some(rules) = v.get("extra_cost") else { return ViaCost::Below };
        let extra = rules.as_arr().iter().any(|r| f(r, "drill_at_most").is_none_or(|m| drill <= m + e) && f(r, "dia_under").is_none_or(|m| dia < m - e));
        if extra {
            ViaCost::Extra
        } else {
            ViaCost::Standard
        }
    }

    /// What is wrong with a via of this pad and hole at the fab, if anything; `what` names it.
    pub fn via_note(&self, layers: usize, what: &str, dia: f64, drill: f64) -> Option<String> {
        let std = self.limits(layers).map(|l| format!("{}/{}", l.via_drill, l.via_dia)).unwrap_or_default();
        match self.via_cost(layers, dia, drill) {
            ViaCost::Standard => None,
            ViaCost::Extra => Some(format!("{what} {drill}/{dia} mm (hole/pad) costs extra at {} (standard from {std} mm)", self.name)),
            ViaCost::NotMade { dia: d, drill: h } => Some(format!("{what} {drill}/{dia} mm (hole/pad) is smaller than {} makes (smallest {h}/{d} mm)", self.name)),
            ViaCost::Below => Some(format!("{what} {drill}/{dia} mm (hole/pad) is below {}'s standard {std} mm (extra cost, or not made)", self.name)),
        }
    }

    /// The build-up a board of this layer count gets when nothing else is asked for.
    pub fn stackup(&self, layers: usize) -> Option<Stackup> {
        self.stackups(layers).first().map(|s| (*s).clone())
    }

    /// Where the board's design rules ask for more than the fab's standard service delivers.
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
        one("copper to edge clearance", r.edge_clearance, l.edge);
        for c in &board.classes {
            one(&format!("class {} track width", c.name), c.track_width, l.track);
            one(&format!("class {} clearance", c.name), c.clearance, l.space);
        }
        let n = board.layers.len();
        out.extend(self.via_note(n, "via", r.via_dia, r.via_drill));
        for c in &board.classes {
            out.extend(self.via_note(n, &format!("class {} via", c.name), c.via_dia, c.via_drill));
        }
        let in_pads = crate::drc::vias_in_pads(board);
        if in_pads > 0 {
            out.push(format!("{in_pads} via(s) stand in a pad: order them filled and capped (via in pad) from {}", self.name));
        }
        // Blind and buried vias: as the fab makes them, when its profile says.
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

    /// Raise the board's rules to what the fab can produce.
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

/// What giving a board another number of copper layers did to its zones (`set_copper_layers`).
#[derive(Default, Debug)]
pub struct LayerChange {
    /// Planes moved with the last inner layer: the net (or the zone's name), from, to.
    pub moved: Vec<(String, String, String)>,
    /// Keep-outs that covered every copper layer and cover the new set.
    pub widened: usize,
    /// Zones that went with their layer: the net (or name) and the layer.
    pub dropped: Vec<(String, String)>,
}

impl LayerChange {
    /// The lines a person reads of it.
    pub fn lines(&self) -> Vec<String> {
        let mut l = Vec::new();
        for (net, from, to) in &self.moved {
            l.push(format!("plane {net} moved from {from} to {to}, the inner layer next to the back as before (fill it again)"));
        }
        if self.widened > 0 {
            l.push(format!("{} keep-out(s) that covered every copper layer cover the new set of layers", self.widened));
        }
        for (net, layer) in &self.dropped {
            l.push(format!("zone {net} went with its layer {layer}"));
        }
        l
    }
}

/// Give the board file `n` copper layers. A plane on the last inner layer stays next to the back:
/// its zone moves to the new last inner layer (going from 6 to 8, from In4.Cu to In6.Cu), unless
/// another net's zone is there already. A keep-out that covered every copper layer covers the new
/// ones. Other zones on inner layers that go, go with them. What becomes of the copper is the
/// caller's (`keep_locked`).
pub fn set_copper_layers(doc: &mut Doc, n: usize) -> Result<LayerChange, String> {
    if n < 2 || !n.is_multiple_of(2) || n > 16 {
        return Err("copper layers: an even number from 2 to 16".into());
    }
    let inner = |name: &str| name.starts_with("In") && name.ends_with(".Cu");
    let keep: Vec<String> = (1..n - 1).map(|i| format!("In{i}.Cu")).collect();
    let root = doc.root.items_mut().ok_or("bad board file")?;
    let layers = root.iter_mut().find(|c| c.head() == "layers").and_then(|l| l.items_mut()).ok_or("board file without a layer table")?;
    let old: Vec<String> = layers.iter().filter_map(|l| l.text(1)).filter(|l| l.ends_with(".Cu")).map(String::from).collect();
    layers.retain(|l| !l.text(1).map(inner).unwrap_or(false));
    let at = layers.iter().position(|l| l.text(1) == Some("F.Cu")).map(|i| i + 1).unwrap_or(1);
    for (i, name) in keep.iter().enumerate() {
        layers.insert(at + i, Sx::List(vec![Sx::atom((4 + 2 * i).to_string()), Sx::str(name.clone()), Sx::atom("signal")]));
    }
    let mut change = LayerChange::default();
    let all_new: Vec<String> = std::iter::once("F.Cu".to_string()).chain(keep.iter().cloned()).chain(std::iter::once("B.Cu".to_string())).collect();
    // The layers a zone names, the short forms spelled out.
    let named = |c: &Sx| -> Vec<String> {
        let mut l: Vec<String> = c.child("layer").and_then(|l| l.text(1)).map(|l| vec![l.to_string()]).unwrap_or_default();
        if let Some(ls) = c.child("layers") {
            l.extend((1..ls.items().len()).filter_map(|k| ls.text(k)).map(String::from));
        }
        l.into_iter()
            .flat_map(|x| match x.as_str() {
                "*.Cu" => old.clone(),
                "F&B.Cu" => vec!["F.Cu".to_string(), "B.Cu".to_string()],
                _ => vec![x],
            })
            .collect()
    };
    let label = |c: &Sx| {
        let of = |k: &str| c.child(k).and_then(|x| x.text(1)).filter(|x| !x.is_empty()).map(String::from);
        of("net_name").or_else(|| of("name")).unwrap_or_else(|| "without a net".into())
    };
    let netted = |c: &Sx| c.child("keepout").is_none() && c.child("net").and_then(|x| x.f64(1)).is_some_and(|x| x > 0.0);
    let (last_old, last_new) = (old.iter().rev().nth(1).filter(|l| inner(l)).cloned(), keep.last().cloned());
    // Inner layers that stay and carry a net's zone already: no plane moves onto those.
    let taken: Vec<String> = root.iter().filter(|c| c.head() == "zone" && netted(c)).flat_map(named).collect();
    let on = |name: &str| !inner(name) || keep.iter().any(|k| k == name);
    let mut gone: Vec<usize> = Vec::new();
    for (i, c) in root.iter_mut().enumerate() {
        if c.head() != "zone" {
            continue;
        }
        let ls = named(c);
        // A keep-out over every copper layer: over every one of the new set.
        if c.child("keepout").is_some() && old.len() != n && old.iter().all(|o| ls.contains(o)) {
            let wild = c.child("layers").is_some_and(|l| (1..l.items().len()).any(|k| l.text(k) == Some("*.Cu")));
            if !wild {
                if let Some(list) = c.items_mut() {
                    list.retain(|x| !matches!(x.head(), "layer" | "layers"));
                    let at = list.iter().position(|x| x.head() == "net_name").map(|k| k + 1).unwrap_or(1.min(list.len()));
                    list.insert(at, Sx::list("layers", all_new.iter().map(|l| Sx::str(l.clone())).collect()));
                }
            }
            change.widened += 1;
            continue;
        }
        // A plane on the last inner layer: on the new last inner layer, when that one is free.
        if let (true, Some(from), Some(to)) = (netted(c) && ls.len() == 1, last_old.as_ref().filter(|l| ls.first() == Some(*l)), last_new.as_ref()) {
            if from != to && !taken.contains(to) {
                change.moved.push((label(c), from.clone(), to.clone()));
                if let Some(list) = c.items_mut() {
                    // The fill was poured round the copper of the old layer.
                    list.retain(|x| x.head() != "filled_polygon");
                    for x in list.iter_mut().filter(|x| x.head() == "layer") {
                        *x = Sx::list("layer", vec![Sx::str(to.clone())]);
                    }
                }
                continue;
            }
        }
        if !ls.iter().all(|l| on(l)) {
            change.dropped.push((label(c), ls.iter().filter(|l| !on(l)).cloned().collect::<Vec<_>>().join(", ")));
            gone.push(i);
        }
    }
    let mut i = 0;
    root.retain(|_| {
        i += 1;
        !gone.contains(&(i - 1))
    });
    doc.reindex();
    Ok(change)
}

/// The copper of a board that goes from its copper layers to `n`: what is locked stays, on the
/// layers of the same name (F.Cu, B.Cu, In1.Cu …), and the rest is taken up, as the board is to be
/// routed again. Locked copper on an inner layer the new board has not is refused with its nets
/// named, or taken up with `drop`. The numbers of locked pieces kept and taken up.
pub fn keep_locked(board: &mut crate::board::Board, n: usize, drop: bool) -> Result<(usize, usize), String> {
    let m = board.layers.len();
    // An inner layer keeps its name while it is no deeper than the new board's last inner one.
    let goes = |l: usize| l > 0 && l + 1 < m && l + 2 > n;
    let via_goes = |v: &crate::board::Via| v.span.is_some_and(|(a, b)| !v.through(m) && (goes(a) || goes(b)));
    let mut nets: Vec<usize> = board.tracks.iter().filter(|t| t.locked && goes(t.layer)).map(|t| t.net).chain(board.vias.iter().filter(|v| v.locked && via_goes(v)).map(|v| v.net)).collect();
    let lost = nets.len();
    if lost > 0 && !drop {
        nets.sort();
        nets.dedup();
        let names: Vec<&str> = nets.iter().take(8).map(|n| board.nets.get(*n).map(String::as_str).unwrap_or("?")).collect();
        let layers: Vec<&str> = (0..m).filter(|l| goes(*l)).map(|l| board.layers[l].as_str()).collect();
        return Err(format!(
            "{lost} locked piece(s) of copper of {}{} lie on {}, which a board of {n} layers has not: unlock them first (pcbcraft unlock BOARD --net NAME), or say that they may be taken up (--drop-locked)",
            names.join(", "),
            if nets.len() > names.len() { format!(" and {} more net(s)", nets.len() - names.len()) } else { String::new() },
            layers.join(", ")
        ));
    }
    board.tracks.retain(|t| t.locked && !goes(t.layer));
    let kept_vias: Vec<bool> = board.vias.iter().map(|v| v.locked && !via_goes(v)).collect();
    let mut k = kept_vias.iter();
    board.vias.retain(|_| *k.next().unwrap());
    for z in board.zones.iter_mut() {
        z.fills.clear();
    }
    Ok((board.tracks.len() + board.vias.len(), lost))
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

/// Write the fab's layer build-up into the board file.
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

#[cfg(test)]
mod layer_change_tests {
    use super::*;

    fn board(layers: usize) -> (crate::board::Board, Doc) {
        let text = crate::synth::board(&crate::synth::SynthParams { parts: 8, seed: 2, layers, ..Default::default() });
        crate::kicad::parse(&text).unwrap()
    }

    /// Going to more layers, locked copper stays where it is and the rest goes; a plane on the
    /// last inner layer moves to the new one, and a keep-out over every layer covers the new set.
    #[test]
    fn more_layers_keep_locked_copper_and_the_planes_place() {
        let (mut b, mut doc) = board(4);
        let net = b.nets.len() - 1;
        let at = |x: f64| crate::geom::Pt::new(x, 1.0);
        for (layer, locked) in [(0, true), (2, true), (3, true), (1, false)] {
            b.tracks.push(crate::board::Track { a: at(1.0), b: at(2.0 + layer as f64), width: 0.2, layer, net, locked });
        }
        b.vias.push(crate::board::Via { pos: at(1.0), dia: 0.6, drill: 0.3, net, span: None, locked: true });
        b.vias.push(crate::board::Via { pos: at(2.0), dia: 0.6, drill: 0.3, net, span: None, locked: false });
        // A plane on In2.Cu and a keep-out over the four layers, as KiCad writes them.
        let zones = Sx::parse(
            r#"(x (zone (net 1) (net_name "GND") (layer "In2.Cu") (uuid "a") (polygon (pts (xy 0 0) (xy 9 0) (xy 9 9))) (filled_polygon (layer "In2.Cu") (pts (xy 0 0) (xy 9 0) (xy 9 9))))
                 (zone (net 0) (net_name "") (layers "F.Cu" "In1.Cu" "In2.Cu" "B.Cu") (uuid "b") (keepout (tracks not_allowed) (vias not_allowed) (pads allowed) (copperpour allowed) (footprints allowed)) (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1)))))"#,
        )
        .unwrap();
        doc.root.items_mut().unwrap().extend(zones.items()[1..].iter().cloned());
        assert_eq!(keep_locked(&mut b, 6, false).unwrap(), (4, 0));
        assert!(b.tracks.iter().all(|t| t.locked) && b.vias.len() == 1);
        let change = set_copper_layers(&mut doc, 6).unwrap();
        assert_eq!(change.moved, vec![("GND".to_string(), "In2.Cu".to_string(), "In4.Cu".to_string())]);
        assert_eq!((change.widened, change.dropped.len()), (1, 0));
        let text = doc.root.write();
        assert!(text.contains(r#"(layer "In4.Cu")"#) && !text.contains("filled_polygon"));
        assert!(text.contains(r#"(layers "F.Cu" "In1.Cu" "In2.Cu" "In3.Cu" "In4.Cu" "B.Cu")"#));
    }

    /// Going to fewer layers, locked copper on a layer that goes is refused with its net named,
    /// or taken up when that is asked; the plane of the last inner layer stays the last inner one.
    #[test]
    fn fewer_layers_refuse_locked_copper_on_a_layer_that_goes() {
        let (mut b, mut doc) = board(4);
        let net = b.nets.len() - 1;
        let at = |x: f64| crate::geom::Pt::new(x, 1.0);
        for layer in [0, 2, 3] {
            b.tracks.push(crate::board::Track { a: at(1.0), b: at(2.0 + layer as f64), width: 0.2, layer, net, locked: true });
        }
        let said = keep_locked(&mut b.clone(), 2, false).unwrap_err();
        assert!(said.contains("In2.Cu") && said.contains(&b.nets[net]) && said.contains("--drop-locked"), "{said}");
        assert_eq!(keep_locked(&mut b, 2, true).unwrap(), (2, 1));
        assert!(b.tracks.iter().all(|t| t.layer != 2));
        // Six layers with planes on In1 and In4 and a zone on In3, down to four.
        set_copper_layers(&mut doc, 6).unwrap();
        let zones = Sx::parse(r#"(x (zone (net 1) (net_name "+5V") (layer "In4.Cu") (uuid "a") (polygon (pts (xy 0 0) (xy 9 0) (xy 9 9)))) (zone (net 2) (net_name "SIG") (layer "In3.Cu") (uuid "c") (polygon (pts (xy 0 0) (xy 9 0) (xy 9 9)))))"#).unwrap();
        doc.root.items_mut().unwrap().extend(zones.items()[1..].iter().cloned());
        let change = set_copper_layers(&mut doc, 4).unwrap();
        assert_eq!(change.moved, vec![("+5V".to_string(), "In4.Cu".to_string(), "In2.Cu".to_string())]);
        assert_eq!(change.dropped, vec![("SIG".to_string(), "In3.Cu".to_string())]);
    }

    #[test]
    fn a_board_can_be_checked_against_another_fab() {
        let m = Maker::load("pcbway").unwrap();
        assert_eq!((m.name.as_str(), m.stackup(4).map(|s| (s.nominal, s.inner_oz, s.default))), ("PCBWay", Some((1.6, 1.0, true))));
        assert!(m.layer_counts().contains(&18));
        assert_eq!(m.via_cost(2, 0.5, 0.2), ViaCost::Standard);
        assert_eq!(m.via_cost(2, 0.45, 0.15), ViaCost::Extra);
        assert_eq!(m.via_cost(2, 0.3, 0.1), ViaCost::NotMade { dia: 0.35, drill: 0.15 });
        assert!(m.minimums(6).contains(&("min_track_width", 0.1)));
    }

    #[test]
    fn a_via_under_the_standard_size_costs_extra_only_by_the_fab_s_rule() {
        let m = Maker::load("jlcpcb").unwrap();
        assert_eq!(m.via_cost(6, 0.45, 0.3), ViaCost::Standard);
        // 0.2 mm hole in a 0.45 mm pad: under the standard hole, and still without surcharge.
        assert_eq!(m.via_cost(6, 0.45, 0.2), ViaCost::Standard);
        assert_eq!(m.via_cost(6, 0.4, 0.2), ViaCost::Extra);
        assert_eq!(m.via_cost(6, 0.45, 0.15), ViaCost::Extra);
        assert!(matches!(m.via_cost(6, 0.2, 0.1), ViaCost::NotMade { .. }));
        assert_eq!(m.via_note(6, "via", 0.45, 0.2), None);
        assert!(m.via_note(6, "via", 0.4, 0.2).unwrap().contains("costs extra"));
    }
}
