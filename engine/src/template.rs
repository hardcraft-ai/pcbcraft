// SPDX-License-Identifier: Apache-2.0
//! An earlier board as the pattern for a new one: its size and shape, layers and build-up, design
//! rules and net classes, mounting holes and zones. What a product family shares is taken over
//! instead of being set up again.

use crate::json::Json;
use crate::kicad::Doc;
use crate::sexpr::Sx;
use std::path::Path;

#[derive(Debug, Default)]
pub struct TemplateReport {
    pub outline: usize,
    pub copper_layers: usize,
    pub stackup: bool,
    /// Parts without nets brought over and locked: mounting holes, fiducials, logos.
    pub fixtures: Vec<String>,
    /// Zones brought over, by net name.
    pub zones: Vec<String>,
    /// Zones left behind because the new design has no net of that name.
    pub zones_skipped: Vec<String>,
    pub rules: bool,
    pub notes: Vec<String>,
}

fn on_edge(n: &Sx) -> bool {
    n.head().starts_with("gr_") && n.child("layer").and_then(|l| l.text(1)) == Some("Edge.Cuts")
}

fn reference(fp: &Sx) -> String {
    fp.children("property").find(|p| p.text(1) == Some("Reference")).and_then(|p| p.text(2)).unwrap_or("").to_string()
}

/// Take what can be shared from `old` into the board in `doc`. Tracks must be routed again
/// afterwards: the layers may have changed.
pub fn apply(doc: &mut Doc, old: &Sx) -> Result<TemplateReport, String> {
    if old.head() != "kicad_pcb" {
        return Err("the pattern is not a KiCad board file".into());
    }
    let mut rep = TemplateReport::default();
    let root = doc.root.items_mut().ok_or("bad board file")?;

    // Layers, build-up and plot settings travel together.
    for name in ["layers", "setup", "general"] {
        if let Some(src) = old.child(name) {
            match root.iter_mut().find(|c| c.head() == name) {
                Some(dst) => *dst = src.clone(),
                None => root.insert(1.min(root.len()), src.clone()),
            }
        }
    }
    rep.copper_layers = old.child("layers").map(|l| l.items().iter().filter(|x| x.text(1).map(|n| n.ends_with(".Cu")).unwrap_or(false)).count()).unwrap_or(0);
    rep.stackup = old.child("setup").and_then(|s| s.child("stackup")).is_some();

    // Outline.
    let edges: Vec<Sx> = old.items().iter().filter(|n| on_edge(n)).cloned().collect();
    if edges.is_empty() {
        rep.notes.push("the pattern has no outline of its own (it may be drawn inside a footprint): the outline was left as it is".into());
    } else {
        root.retain(|n| !on_edge(n));
        rep.outline = edges.len();
        root.extend(edges);
    }

    // Net numbers differ between designs: names are what match.
    let net_id = |root: &[Sx], name: &str| root.iter().find(|n| n.head() == "net" && n.text(2) == Some(name)).and_then(|n| n.f64(1));

    // Parts that belong to the board rather than the circuit.
    let have: Vec<String> = root.iter().filter(|n| n.head() == "footprint").map(reference).collect();
    for fp in old.children("footprint") {
        let wired = fp.children("pad").any(|p| p.child("net").and_then(|n| n.f64(1)).unwrap_or(0.0) != 0.0);
        let r = reference(fp);
        if wired || have.contains(&r) {
            continue;
        }
        let mut copy = fp.clone();
        if let Some(v) = copy.items_mut() {
            v.retain(|c| !(c.head() == "locked" || matches!(c, Sx::Atom(a) if a == "locked") || c.head() == "path" || c.head() == "sheetname" || c.head() == "sheetfile"));
            v.insert(2.min(v.len()), Sx::list("locked", vec![Sx::atom("yes")]));
        }
        root.push(copy);
        rep.fixtures.push(r);
    }

    // Zones, unfilled, for the nets the new design also has.
    for z in old.children("zone") {
        let name = z.child("net_name").and_then(|n| n.text(1)).unwrap_or("").to_string();
        let Some(id) = net_id(root, &name).filter(|_| !name.is_empty()) else {
            rep.zones_skipped.push(name);
            continue;
        };
        let mut copy = z.clone();
        if let Some(v) = copy.items_mut() {
            v.retain(|c| !matches!(c.head(), "filled_polygon" | "fill_segments"));
            for c in v.iter_mut() {
                if c.head() == "net" {
                    *c = Sx::list("net", vec![Sx::num(id)]);
                }
            }
        }
        root.retain(|n| !(n.head() == "zone" && n.child("net_name").and_then(|x| x.text(1)) == Some(name.as_str()) && n.child("layer") == z.child("layer") && n.child("layers") == z.child("layers")));
        root.push(copy);
        rep.zones.push(name);
    }
    root.retain(|n| !matches!(n.head(), "segment" | "via" | "arc"));
    Ok(rep)
}

/// Bring the pattern project's design rules and net classes into the new project file.
/// Net class patterns come along only when the new project has none of its own.
pub fn adopt_rules(new_pro: &Path, old_pro: &Path) -> Result<bool, String> {
    let Ok(old_txt) = std::fs::read_to_string(old_pro) else { return Ok(false) };
    let old = Json::parse(&old_txt)?;
    let mut new = match std::fs::read_to_string(new_pro) {
        Ok(t) => Json::parse(&t)?,
        Err(_) => Json::Obj(Vec::new()),
    };
    let mut changed = false;
    if let Some(ds) = old.path(&["board", "design_settings"]) {
        let mut board = new.get("board").cloned().unwrap_or(Json::Obj(Vec::new()));
        board.set("design_settings", ds.clone());
        new.set("board", board);
        changed = true;
    }
    if let Some(classes) = old.path(&["net_settings", "classes"]) {
        let mut ns = new.get("net_settings").cloned().unwrap_or(Json::Obj(Vec::new()));
        ns.set("classes", classes.clone());
        let none = ns.get("netclass_patterns").map(|p| p.as_arr().is_empty()).unwrap_or(true);
        if let (true, Some(p)) = (none, old.path(&["net_settings", "netclass_patterns"])) {
            ns.set("netclass_patterns", p.clone());
        }
        new.set("net_settings", ns);
        changed = true;
    }
    if changed {
        std::fs::write(new_pro, new.pretty()).map_err(|e| format!("{}: {e}", new_pro.display()))?;
    }
    Ok(changed)
}
