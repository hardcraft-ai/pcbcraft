// SPDX-License-Identifier: Apache-2.0
//! From a KiCad schematic to a board file with every footprint and net in place, without opening
//! the board editor: the netlist comes from kicad-cli, the footprints from the libraries installed
//! with KiCad and those named in the footprint library tables.

use crate::kicad;
use crate::rng::Rng;
use crate::sexpr::Sx;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
pub struct ImportReport {
    pub parts: usize,
    pub nets: usize,
    /// Parts whose footprint was not found: (reference, footprint).
    pub missing: Vec<(String, String)>,
    /// Parts without a footprint in the schematic.
    pub unassigned: Vec<String>,
}

fn home() -> PathBuf {
    std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default().into()
}

/// The footprint libraries that come with KiCad.
fn stock_dir() -> Option<PathBuf> {
    let mut tries: Vec<PathBuf> = Vec::new();
    for v in ["KICAD10_FOOTPRINT_DIR", "KICAD9_FOOTPRINT_DIR", "KICAD8_FOOTPRINT_DIR"] {
        if let Ok(d) = std::env::var(v) {
            tries.push(d.into());
        }
    }
    tries.push("/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints".into());
    tries.push("/usr/share/kicad/footprints".into());
    tries.push("/usr/local/share/kicad/footprints".into());
    for v in ["9.0", "10.0", "8.0"] {
        tries.push(format!("C:\\Program Files\\KiCad\\{v}\\share\\kicad\\footprints").into());
    }
    tries.into_iter().find(|d| d.is_dir())
}

/// Library nickname -> directory, from the project's and the user's footprint library tables.
/// A project's folder as `${KIPRJMOD}` must be: a board given by its bare file name has the
/// empty folder for parent, which would put the project's libraries at the root.
pub(crate) fn project_dir(project: &Path) -> PathBuf {
    let p = if project.as_os_str().is_empty() { Path::new(".") } else { project };
    // Absolute, not canonical: Windows gives a canonical path the \\?\ prefix, under which the
    // "/" of a library table's path is not a separator.
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

pub(crate) fn library_dirs(project: &Path) -> HashMap<String, PathBuf> {
    let project = &project_dir(project);
    let stock = stock_dir();
    let mut tables = vec![project.join("fp-lib-table")];
    for base in [home().join("Library/Preferences/kicad"), home().join(".config/kicad"), home().join("AppData/Roaming/kicad")] {
        let mut versions: Vec<PathBuf> = std::fs::read_dir(&base).map(|d| d.filter_map(|e| e.ok()).map(|e| e.path()).collect()).unwrap_or_default();
        versions.sort();
        if let Some(v) = versions.last() {
            tables.push(v.join("fp-lib-table"));
        }
    }
    let mut map = HashMap::new();
    for t in tables {
        let Ok(txt) = std::fs::read_to_string(&t) else { continue };
        let Ok(sx) = Sx::parse(&txt) else { continue };
        for lib in sx.children("lib") {
            let (Some(name), Some(uri)) = (lib.child("name").and_then(|n| n.text(1)), lib.child("uri").and_then(|n| n.text(1))) else { continue };
            // ${KIPRJMOD} is the project, ${KICADn_FOOTPRINT_DIR} the stock libraries, anything else the environment.
            let mut path = String::new();
            let mut rest = uri;
            while let Some(i) = rest.find("${") {
                path.push_str(&rest[..i]);
                let Some(j) = rest[i..].find('}') else { break };
                let var = &rest[i + 2..i + j];
                let val = if var == "KIPRJMOD" {
                    project.to_string_lossy().to_string()
                } else if var.starts_with("KICAD") && var.ends_with("_FOOTPRINT_DIR") {
                    stock.as_ref().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
                } else {
                    std::env::var(var).unwrap_or_default()
                };
                path.push_str(&val);
                rest = &rest[i + j + 1..];
            }
            path.push_str(rest);
            map.entry(name.to_string()).or_insert_with(|| PathBuf::from(path));
        }
    }
    map
}

/// A footprint from the libraries of the project at `project`, by its "Library:Name".
pub fn library_footprint(id: &str, project: &Path) -> Option<Sx> {
    find_footprint(id, &library_dirs(project))
}

pub(crate) fn find_footprint(id: &str, libs: &HashMap<String, PathBuf>) -> Option<Sx> {
    let (lib, name) = id.split_once(':')?;
    let mut tries = Vec::new();
    if let Some(d) = libs.get(lib) {
        tries.push(d.join(format!("{name}.kicad_mod")));
    }
    if let Some(s) = stock_dir() {
        tries.push(s.join(format!("{lib}.pretty")).join(format!("{name}.kicad_mod")));
    }
    tries.iter().find_map(|p| std::fs::read_to_string(p).ok()).and_then(|t| Sx::parse(&t).ok())
}

pub(crate) fn text_property(name: &str, value: &str) -> Sx {
    Sx::list(
        "property",
        vec![
            Sx::str(name),
            Sx::str(value),
            Sx::list("at", vec![Sx::num(0.0), Sx::num(0.0), Sx::num(0.0)]),
            Sx::list("layer", vec![Sx::str("F.Fab")]),
            Sx::list("hide", vec![Sx::atom("yes")]),
            Sx::list("effects", vec![Sx::list("font", vec![Sx::list("size", vec![Sx::num(1.0), Sx::num(1.0)]), Sx::list("thickness", vec![Sx::num(0.15)])])]),
        ],
    )
}

pub(crate) fn layer_table(copper: usize) -> Sx {
    let mut v = vec![Sx::List(vec![Sx::atom("0"), Sx::str("F.Cu"), Sx::atom("signal")])];
    for i in 1..copper.saturating_sub(1) {
        v.push(Sx::List(vec![Sx::atom((2 + 2 * i).to_string()), Sx::str(format!("In{i}.Cu")), Sx::atom("signal")]));
    }
    v.push(Sx::List(vec![Sx::atom("2"), Sx::str("B.Cu"), Sx::atom("signal")]));
    for (num, name) in [
        (9, "F.Adhes"), (11, "B.Adhes"), (13, "F.Paste"), (15, "B.Paste"), (5, "F.SilkS"), (7, "B.SilkS"), (1, "F.Mask"), (3, "B.Mask"),
        (17, "Dwgs.User"), (19, "Cmts.User"), (21, "Eco1.User"), (23, "Eco2.User"), (25, "Edge.Cuts"), (27, "Margin"), (31, "F.CrtYd"),
        (29, "B.CrtYd"), (35, "F.Fab"), (33, "B.Fab"),
    ] {
        v.push(Sx::List(vec![Sx::atom(num.to_string()), Sx::str(name), Sx::atom("user")]));
    }
    Sx::list("layers", v)
}

/// What KiCad's electrical rules check says about a schematic.
#[derive(Debug, Default)]
pub struct Erc {
    /// One line per error: what is wrong and with which items.
    pub errors: Vec<String>,
    /// Errors by kind, most frequent first.
    pub kinds: Vec<(String, usize)>,
    pub warnings: usize,
    /// One line per warning, as for the errors.
    pub warned: Vec<String>,
    /// Warnings by kind, most frequent first.
    pub warning_kinds: Vec<(String, usize)>,
}

/// Run KiCad's electrical rules check on a schematic. A board made from a schematic with errors
/// carries them along: an open pin or a net that nothing drives is not found again by placing and
/// routing, only paid for.
pub fn erc(schematic: &Path) -> Result<Erc, String> {
    let tmp = std::env::temp_dir().join(format!("pcbcraft-erc-{}.json", std::process::id()));
    kicad::run_cli(&["sch", "erc", "--format", "json", "--severity-error", "--severity-warning", "-o", &tmp.to_string_lossy(), &schematic.to_string_lossy()])?;
    let txt = std::fs::read_to_string(&tmp).map_err(|e| format!("erc report: {e}"))?;
    let _ = std::fs::remove_file(&tmp);
    let j = crate::json::Json::parse(&txt)?;
    let mut out = Erc::default();
    let mut kinds: HashMap<String, usize> = HashMap::new();
    let mut warning_kinds: HashMap<String, usize> = HashMap::new();
    for sheet in j.get("sheets").map(|s| s.as_arr()).unwrap_or(&[]) {
        let path = sheet.get("path").and_then(|p| p.as_str()).unwrap_or("/");
        for v in sheet.get("violations").map(|v| v.as_arr()).unwrap_or(&[]) {
            let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("");
            let list = v.get("items").map(|i| i.as_arr()).unwrap_or(&[]);
            let items: Vec<&str> = list.iter().filter_map(|i| i.get("description").and_then(|d| d.as_str())).collect();
            // Where on the sheet: the first item's place, in mm. KiCad before 10 wrote the place
            // a hundred times too small; nothing is drawn in the first 5 mm of a sheet's corner.
            let place = list.iter().find_map(|i| i.get("pos")).and_then(|p| Some((p.get("x")?.as_f64()?, p.get("y")?.as_f64()?))).map(|(x, y)| if x < 5.0 && y < 5.0 { (x * 100.0, y * 100.0) } else { (x, y) });
            let at = place.map(|(x, y)| format!(" at ({}, {})", crate::schedit::fmt(x), crate::schedit::fmt(y))).unwrap_or_default();
            let sheet_note = if path == "/" { String::new() } else { format!(" (sheet {path})") };
            let line = format!("{}: {}{at}{sheet_note}", text("description"), items.join("; "));
            if text("severity") != "error" {
                out.warnings += 1;
                out.warned.push(line);
                *warning_kinds.entry(text("type").to_string()).or_default() += 1;
                continue;
            }
            out.errors.push(line);
            *kinds.entry(text("type").to_string()).or_default() += 1;
        }
    }
    let by_count = |m: HashMap<String, usize>| {
        let mut v: Vec<(String, usize)> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        v
    };
    out.kinds = by_count(kinds);
    out.warning_kinds = by_count(warning_kinds);
    Ok(out)
}

/// Make a board file from a schematic. The parts land in a heap in the middle of the sheet:
/// placing them is the next step.
pub fn import(schematic: &Path, out: &Path, copper_layers: usize) -> Result<ImportReport, String> {
    let project = schematic.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf();
    let tmp = std::env::temp_dir().join(format!("pcbcraft-{}.net", std::process::id()));
    kicad::run_cli(&["sch", "export", "netlist", "--format", "kicadsexpr", "-o", &tmp.to_string_lossy(), &schematic.to_string_lossy()])?;
    let net_txt = std::fs::read_to_string(&tmp).map_err(|e| format!("netlist: {e}"))?;
    let _ = std::fs::remove_file(&tmp);
    let netlist = Sx::parse(&net_txt)?;

    // (reference, pad number) -> net.
    let mut names = vec![String::new()];
    let mut pin_net: HashMap<(String, String), usize> = HashMap::new();
    if let Some(nets) = netlist.child("nets") {
        for n in nets.children("net") {
            let name = n.child("name").and_then(|x| x.text(1)).unwrap_or("").to_string();
            let id = names.len();
            names.push(name);
            for node in n.children("node") {
                if let (Some(r), Some(p)) = (node.child("ref").and_then(|x| x.text(1)), node.child("pin").and_then(|x| x.text(1))) {
                    pin_net.insert((r.to_string(), p.to_string()), id);
                }
            }
        }
    }

    let libs = library_dirs(&project);
    let mut rng = Rng::new(0x494D_5052);
    let mut rep = ImportReport { nets: names.len() - 1, ..Default::default() };
    let mut items = vec![
        Sx::list("version", vec![Sx::atom("20241229")]),
        Sx::list("generator", vec![Sx::str("pcbcraft")]),
        Sx::list("generator_version", vec![Sx::str(env!("CARGO_PKG_VERSION"))]),
        Sx::list("general", vec![Sx::list("thickness", vec![Sx::num(1.6)])]),
        Sx::list("paper", vec![Sx::str("A4")]),
        layer_table(copper_layers.max(2)),
        Sx::list("setup", vec![Sx::list("pad_to_mask_clearance", vec![Sx::num(0.0)])]),
    ];
    for (i, n) in names.iter().enumerate() {
        items.push(Sx::list("net", vec![Sx::num(i as f64), Sx::str(n.clone())]));
    }

    let comps = netlist.child("components").map(|c| c.children("comp").collect::<Vec<_>>()).unwrap_or_default();
    for comp in comps {
        let refdes = comp.child("ref").and_then(|x| x.text(1)).unwrap_or("").to_string();
        let value = comp.child("value").and_then(|x| x.text(1)).unwrap_or("").to_string();
        let fp_id = comp.child("footprint").and_then(|x| x.text(1)).unwrap_or("").to_string();
        if fp_id.is_empty() {
            rep.unassigned.push(refdes);
            continue;
        }
        let Some(mut fp) = find_footprint(&fp_id, &libs) else {
            rep.missing.push((refdes, fp_id));
            continue;
        };
        zones_onto_board(&mut fp, 148.5, 105.0, 0.0);
        let v = fp.items_mut().ok_or("bad footprint file")?;
        if v.len() < 2 {
            return Err(format!("{fp_id}: bad footprint file"));
        }
        v[0] = Sx::atom("footprint");
        v[1] = Sx::str(fp_id.clone());
        v.retain(|c| !matches!(c.head(), "version" | "generator" | "generator_version" | "at" | "uuid" | "path" | "sheetname" | "sheetfile"));
        let after_layer = v.iter().position(|c| c.head() == "layer").map(|i| i + 1).unwrap_or(2);
        v.insert(after_layer, Sx::list("at", vec![Sx::num(148.5), Sx::num(105.0)]));
        v.insert(after_layer, Sx::list("uuid", vec![Sx::str(rng.uuid())]));

        let mut have: Vec<String> = Vec::new();
        for c in v.iter_mut() {
            match c.head() {
                "property" => {
                    let name = c.text(1).unwrap_or("").to_string();
                    let new = match name.as_str() {
                        "Reference" => Some(refdes.clone()),
                        "Value" => Some(value.clone()),
                        _ => None,
                    };
                    if let (Some(val), Some(list)) = (new, c.items_mut()) {
                        list[2] = Sx::str(val);
                    }
                    have.push(name);
                }
                "fp_text" => {
                    let new = match c.text(1) {
                        Some("reference") => Some(refdes.clone()),
                        Some("value") => Some(value.clone()),
                        _ => None,
                    };
                    if let (Some(val), Some(list)) = (new, c.items_mut()) {
                        list[2] = Sx::str(val);
                    }
                }
                "pad" => {
                    let pad = c.text(1).unwrap_or("").to_string();
                    if let Some(list) = c.items_mut() {
                        list.retain(|x| x.head() != "net");
                        if let Some(&net) = pin_net.get(&(refdes.clone(), pad)) {
                            list.push(Sx::list("net", vec![Sx::num(net as f64), Sx::str(names[net].clone())]));
                        }
                    }
                }
                _ => {}
            }
        }
        // Schematic fields travel with the part: supplier numbers, datasheets.
        if let Some(fields) = comp.child("fields") {
            for f in fields.children("field") {
                let name = f.child("name").and_then(|n| n.text(1)).unwrap_or("");
                let val = f.text(2).unwrap_or("");
                // Empty ones too: KiCad holds the footprint to every field of its symbol.
                if !name.is_empty() && !have.iter().any(|h| h == name) && name != "Footprint" {
                    v.push(text_property(name, val));
                }
            }
        }
        // The link back to the schematic symbol, so KiCad can keep board and schematic in step.
        let sheet = comp.child("sheetpath");
        let stamps = sheet.and_then(|s| s.child("tstamps")).and_then(|t| t.text(1)).unwrap_or("/");
        let stamp = comp.child("tstamps").and_then(|t| t.text(1)).unwrap_or("");
        v.push(Sx::list("path", vec![Sx::str(format!("{stamps}{stamp}"))]));
        v.push(Sx::list("sheetname", vec![Sx::str(sheet.and_then(|s| s.child("names")).and_then(|t| t.text(1)).unwrap_or("/"))]));
        // "Do not populate" and "exclude from bill of materials" follow the symbol, as KiCad's
        // update from the schematic carries them (the netlist gives them as bare properties).
        let flag = |n: &str| comp.children("property").any(|p| p.child("name").and_then(|x| x.text(1)) == Some(n));
        let wants: Vec<&str> = ["dnp", "exclude_from_bom"].into_iter().filter(|n| flag(n)).collect();
        if !wants.is_empty() {
            match v.iter_mut().find(|c| c.head() == "attr").and_then(|c| c.items_mut()) {
                Some(attr) => {
                    for w in wants {
                        if !attr.iter().any(|x| matches!(x, Sx::Atom(a) if a == w)) {
                            attr.push(Sx::atom(w));
                        }
                    }
                }
                None => v.push(Sx::list("attr", wants.into_iter().map(Sx::atom).collect())),
            }
        }
        let sheetfile = comp.children("property").find(|p| p.child("name").and_then(|n| n.text(1)) == Some("Sheetfile"));
        if let Some(f) = sheetfile.and_then(|p| p.child("value")).and_then(|x| x.text(1)) {
            v.push(Sx::list("sheetfile", vec![Sx::str(f)]));
        }
        items.push(fp);
        rep.parts += 1;
    }

    let root = Sx::list("kicad_pcb", items);
    std::fs::write(out, root.write()).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(rep)
}

/// The zones a library's footprint holds (a keepout under a part) are drawn in the footprint's
/// own frame; on a board a footprint's zones are written in the board's. Bring them there for a
/// footprint put at (`x`, `y`) and turned `rot` degrees. Fills are dropped: they are made anew.
pub(crate) fn zones_onto_board(fp: &mut Sx, x: f64, y: f64, rot: f64) {
    fn points(node: &mut Sx, x: f64, y: f64, rot: f64) {
        let Some(v) = node.items_mut() else { return };
        for c in v.iter_mut() {
            if matches!(c.head(), "xy" | "start" | "mid" | "end") {
                let p = crate::geom::Pt::new(x, y) + crate::geom::rot(crate::geom::Pt::new(c.f64(1).unwrap_or(0.0), c.f64(2).unwrap_or(0.0)), rot);
                let head = c.head().to_string();
                *c = Sx::list(&head, vec![Sx::num(p.x), Sx::num(p.y)]);
            } else {
                points(c, x, y, rot);
            }
        }
    }
    let Some(v) = fp.items_mut() else { return };
    for z in v.iter_mut().filter(|c| c.head() == "zone") {
        if let Some(list) = z.items_mut() {
            list.retain(|c| !matches!(c.head(), "filled_polygon" | "fill_segments"));
            for pg in list.iter_mut().filter(|c| c.head() == "polygon") {
                points(pg, x, y, rot);
            }
        }
    }
}

/// A part's footprint exchanged for `new`, a footprint of the library, named `id`: place, turn
/// (carried onto pads and texts, as the file holds them), reference, value, its own fields and
/// the link to the schematic come along from `old`, and each pad keeps the net of the old pad of
/// the same number.
pub fn exchange_footprint(old: &Sx, mut new: Sx, id: &str) -> Sx {
    let rot = old.child("at").and_then(|a| a.f64(3)).unwrap_or(0.0);
    // Its zones go where the part is, before anything else is touched.
    let place = |i: usize| old.child("at").and_then(|a| a.f64(i)).unwrap_or(0.0);
    zones_onto_board(&mut new, place(1), place(2), rot);
    let net_of = |pad: &str| old.children("pad").find(|p| p.text(1) == Some(pad)).and_then(|p| p.child("net")).cloned();
    let text_of = |name: &str| old.children("property").find(|p| p.text(1) == Some(name)).and_then(|p| p.text(2)).unwrap_or("").to_string();
    if let Some(v) = new.items_mut() {
        v[0] = Sx::atom("footprint");
        v[1] = Sx::str(id);
        v.retain(|c| !matches!(c.head(), "version" | "generator" | "generator_version" | "at" | "uuid"));
        let at = v.iter().position(|c| c.head() == "layer").map(|k| k + 1).unwrap_or(2);
        for keep in ["at", "uuid"] {
            if let Some(c) = old.child(keep) {
                v.insert(at, c.clone());
            }
        }
        for c in v.iter_mut() {
            let head = c.head().to_string();
            if head == "property" {
                let name = c.text(1).unwrap_or("").to_string();
                if matches!(name.as_str(), "Reference" | "Value") {
                    if let Some(list) = c.items_mut() {
                        list[2] = Sx::str(text_of(&name));
                    }
                }
            }
            if head == "pad" {
                let pad = c.text(1).unwrap_or("").to_string();
                if let (Some(net), Some(list)) = (net_of(&pad), c.items_mut()) {
                    list.push(net);
                }
            }
            // Pads and texts carry their rotation on the board.
            if matches!(head.as_str(), "pad" | "property" | "fp_text") && rot != 0.0 {
                if let Some(a) = c.child_mut("at") {
                    let (x, y, own) = (a.f64(1).unwrap_or(0.0), a.f64(2).unwrap_or(0.0), a.f64(3).unwrap_or(0.0));
                    *a = Sx::list("at", vec![Sx::num(x), Sx::num(y), Sx::num(crate::geom::norm_angle(own + rot))]);
                }
            }
        }
        // What ties the part to the schematic, and its own fields, come along.
        for c in old.items() {
            let extra = c.head() == "property" && !v.iter().any(|n| n.head() == "property" && n.text(1) == c.text(1));
            if matches!(c.head(), "path" | "sheetname" | "sheetfile") || extra {
                v.push(c.clone());
            }
        }
    }
    new
}

/// The schematic's netlist, as KiCad exports it (needs kicad-cli).
pub fn netlist(schematic: &Path) -> Result<Sx, String> {
    // One file per call: threads of one process (the tests, the daemon) may ask at once.
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = std::env::temp_dir().join(format!("pcbcraft-netlist-{}-{n}.net", std::process::id()));
    kicad::run_cli(&["sch", "export", "netlist", "--format", "kicadsexpr", "-o", &tmp.to_string_lossy(), &schematic.to_string_lossy()])?;
    let text = std::fs::read_to_string(&tmp).map_err(|e| format!("netlist: {e}"))?;
    let _ = std::fs::remove_file(&tmp);
    Sx::parse(&text)
}

/// What bringing the symbols' fields onto the footprints did.
#[derive(Clone, Debug, Default)]
pub struct FieldsReport {
    /// Fields added to footprints, by name, and how many.
    pub added: Vec<(String, usize)>,
    /// Fields whose value changed, by name, and how many.
    pub changed: Vec<(String, usize)>,
    /// Parts on the board that no symbol has, and symbols with no part on the board.
    pub no_symbol: Vec<String>,
    pub no_part: Vec<String>,
    /// Fields footprints have and their symbols do not, by name, and how many: put there on the
    /// board (a supplier's number chosen there), or left from a field the schematic no longer has.
    pub extra: Vec<(String, usize)>,
    /// Of those, the ones taken away because they were named, and how many.
    pub removed: Vec<(String, usize)>,
}

/// Bring every field of the schematic's symbols onto their footprints on the board, as KiCad's
/// update from the schematic does for fields: a missing field is added hidden, a field whose
/// value differs takes the symbol's. A field a footprint has and its symbol does not stays (it
/// may have been set on the board) and is counted, unless its name is in `remove`: then it is
/// taken away from every footprint whose symbol does not have it. Nothing else on the board changes.
pub fn sync_fields(root: &mut Sx, schematic: &Path, remove: &[String]) -> Result<FieldsReport, String> {
    let tmp = std::env::temp_dir().join(format!("pcbcraft-fields-{}.net", std::process::id()));
    kicad::run_cli(&["sch", "export", "netlist", "--format", "kicadsexpr", "-o", &tmp.to_string_lossy(), &schematic.to_string_lossy()])?;
    let net_txt = std::fs::read_to_string(&tmp).map_err(|e| format!("netlist: {e}"))?;
    let _ = std::fs::remove_file(&tmp);
    let netlist = Sx::parse(&net_txt)?;
    let mut fields: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for comp in netlist.child("components").map(|c| c.children("comp").collect::<Vec<_>>()).unwrap_or_default() {
        let r = comp.child("ref").and_then(|x| x.text(1)).unwrap_or("").to_string();
        let mut f: Vec<(String, String)> = vec![("Value".into(), comp.child("value").and_then(|x| x.text(1)).unwrap_or("").to_string())];
        if let Some(fs) = comp.child("fields") {
            for x in fs.children("field") {
                let name = x.child("name").and_then(|n| n.text(1)).unwrap_or("");
                if !name.is_empty() && name != "Footprint" {
                    f.push((name.to_string(), x.text(2).unwrap_or("").to_string()));
                }
            }
        }
        fields.insert(r, f);
    }
    let in_schematic: std::collections::HashSet<String> = fields.values().flatten().map(|(n, _)| n.to_lowercase()).collect();
    let mut rep = FieldsReport::default();
    let mut seen: Vec<String> = Vec::new();
    let count = |list: &mut Vec<(String, usize)>, name: &str| match list.iter_mut().find(|x| x.0 == name) {
        Some(x) => x.1 += 1,
        None => list.push((name.to_string(), 1)),
    };
    let items = root.items_mut().ok_or("bad board file")?;
    for fp in items.iter_mut().filter(|c| c.head() == "footprint") {
        let refdes = fp.children("property").find(|p| p.text(1) == Some("Reference")).and_then(|p| p.text(2)).unwrap_or("").to_string();
        if refdes.is_empty() {
            continue;
        }
        let Some(want) = fields.get(&refdes) else {
            // Parts drawn on the board only (holes, logos, frames) have no symbol.
            let board_only = fp.child("attr").is_some_and(|a| (1..a.items().len()).any(|i| a.text(i) == Some("board_only")));
            if !board_only {
                rep.no_symbol.push(refdes);
            }
            continue;
        };
        seen.push(refdes.clone());
        let list = fp.items_mut().ok_or("bad footprint")?;
        for (name, val) in want {
            match list.iter_mut().find(|c| c.head() == "property" && c.text(1) == Some(name.as_str())) {
                Some(p) => {
                    if p.text(2) != Some(val.as_str()) {
                        if let Some(v) = p.items_mut() {
                            v[2] = Sx::str(val.clone());
                        }
                        count(&mut rep.changed, name);
                    }
                }
                None => {
                    // After the last property, where KiCad keeps them.
                    let at = list.iter().rposition(|c| c.head() == "property").map(|i| i + 1).unwrap_or(list.len());
                    list.insert(at, text_property(name, val));
                    count(&mut rep.added, name);
                }
            }
        }
        // What the footprint has and the symbol does not. The fields every footprint has stay.
        let extra: Vec<String> = list
            .iter()
            .filter(|c| c.head() == "property")
            .filter_map(|c| c.text(1).map(String::from))
            .filter(|n| !matches!(n.as_str(), "Reference" | "Value" | "Footprint" | "Datasheet" | "Description") && !want.iter().any(|(w, _)| w == n))
            .collect();
        for name in extra {
            if remove.iter().any(|r| r.eq_ignore_ascii_case(&name)) {
                list.retain(|c| !(c.head() == "property" && c.text(1) == Some(name.as_str())));
                count(&mut rep.removed, &name);
            } else if in_schematic.contains(&name.to_lowercase()) || crate::parts::buying_field(&name) {
                // Worth saying: a field the schematic knows, or one a part is bought by. What a
                // footprint brought from its library is not.
                count(&mut rep.extra, &name);
            }
        }
    }
    rep.no_part = fields.keys().filter(|r| !seen.contains(r) && !r.starts_with('#')).cloned().collect();
    rep.no_part.sort();
    Ok(rep)
}

#[cfg(test)]
mod zone_tests {
    use super::*;

    /// A keepout drawn in a library footprint is written on the board where the part is, turned
    /// with it: KiCad keeps a footprint's zones in the board's coordinates.
    #[test]
    fn a_footprints_zone_goes_where_the_part_is() {
        let lib = r#"(footprint "KEEP" (layer "F.Cu") (pad "1" smd rect (at -1 0) (size 0.5 0.5) (layers "F.Cu"))
            (zone (net 0) (net_name "") (layers "F.Cu") (keepout (tracks not_allowed) (vias not_allowed) (pads allowed) (copperpour not_allowed) (footprints allowed))
              (polygon (pts (xy -0.5 -1) (xy 0.5 -1) (xy 0.5 1) (xy -0.5 1)))
              (filled_polygon (layer "F.Cu") (pts (xy 0 0) (xy 1 0) (xy 1 1)))))"#;
        let old = Sx::parse(r#"(footprint "OLD" (layer "F.Cu") (uuid "u") (at 30 20 90) (property "Reference" "U5" (at 0 0 90)) (pad "1" smd rect (at -1 0 90) (size 0.5 0.5) (layers "F.Cu") (net 3 "A")))"#).unwrap();
        let new = exchange_footprint(&old, Sx::parse(lib).unwrap(), "Lib:KEEP");
        let zone = new.child("zone").unwrap();
        assert!(zone.child("filled_polygon").is_none());
        let pts: Vec<(f64, f64)> = zone.child("polygon").unwrap().child("pts").unwrap().children("xy").map(|p| (p.f64(1).unwrap(), p.f64(2).unwrap())).collect();
        // As the board's own reading turns a part's points: the same frame the pads are in.
        let want: Vec<(f64, f64)> = [(-0.5, -1.0), (0.5, -1.0), (0.5, 1.0), (-0.5, 1.0)].iter().map(|&(x, y)| { let p = crate::geom::Pt::new(30.0, 20.0) + crate::geom::rot(crate::geom::Pt::new(x, y), 90.0); (p.x, p.y) }).collect();
        assert_eq!(pts, want);
        assert!(pts.iter().all(|p| (p.0 - 30.0).abs() <= 1.0 && (p.1 - 20.0).abs() <= 0.5), "{pts:?}");
    }
}
