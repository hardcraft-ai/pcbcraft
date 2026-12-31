// SPDX-License-Identifier: Apache-2.0
//! A sheet drawn elsewhere taken into a schematic as a hierarchical sheet: a copy of its file
//! beside the sheet it goes on, its symbols' uses rewritten for this project, references that are
//! taken already given the next free number, and a box on the sheet above with a pin for each of
//! its hierarchical labels. The box remembers where the copy came from (its place in a git
//! repository, or its path; the hash of its bytes; the version of a sheet.toml beside it), so a
//! later look can tell whether the original moved on. Pins can be put on nets of the sheet above
//! at once; the schematic is read back to see that each one is where it was asked to be, and on
//! any failure every file is put back.

use super::*;
use std::collections::BTreeMap;
use std::process::Command;

pub struct AddSheetOptions {
    /// The sheet's name, and its file's (NAME.kicad_sch); the source's file name without.
    pub name: Option<String>,
    /// Where the box goes; in free room without.
    pub at: Option<(f64, f64)>,
    /// Pins put on nets of the sheet above: the port (a hierarchical label of the source) and the net.
    pub nets: Vec<(String, String)>,
}

#[derive(Debug)]
pub struct AddSheetDone {
    pub name: String,
    pub file: PathBuf,
    pub source_file: PathBuf,
    /// Parts in the sheet, each counted once whatever its units.
    pub parts: usize,
    /// The box's pins: name, shape, and the net it was put on.
    pub pins: Vec<(String, String, Option<String>)>,
    /// References given anew: as they were in the source, as they are now.
    pub refs: Vec<(String, String)>,
    pub source: String,
    pub sha256: String,
    pub version: Option<String>,
    pub said: Vec<String>,
}

pub(super) fn git_in(dir: &Path, args: &[&str]) -> Option<String> {
    // Reading a repository must not write to it: no refreshing of its index on the way.
    let out = Command::new("git").arg("-C").arg(dir).args(args).env("GIT_OPTIONAL_LOCKS", "0").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Where a file comes from: `<remote> <path in the repository>@<last commit that changed it>`, with
/// ` (modified)` when it differs from that commit; its absolute path when git does not keep it.
pub fn source_of(file: &Path) -> String {
    let abs = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let plain = abs.display().to_string();
    let Some(dir) = abs.parent() else { return plain };
    let Some(top) = git_in(dir, &["rev-parse", "--show-toplevel"]) else { return plain };
    let top = std::fs::canonicalize(&top).unwrap_or_else(|_| PathBuf::from(&top));
    let Ok(rel) = abs.strip_prefix(&top) else { return plain };
    let rel = rel.to_string_lossy().replace('\\', "/");
    // A file the repository does not keep has no commit to name.
    if git_in(&top, &["ls-files", "--error-unmatch", "--", &rel]).is_none() {
        return plain;
    }
    let Some(commit) = git_in(&top, &["log", "-1", "--format=%h", "--", &rel]).filter(|c| !c.is_empty()) else { return plain };
    let remote = git_in(&top, &["remote"]).and_then(|r| {
        let first = if r.lines().any(|l| l == "origin") { "origin".to_string() } else { r.lines().next()?.to_string() };
        git_in(&top, &["remote", "get-url", &first])
    });
    let remote = remote.filter(|r| !r.is_empty()).unwrap_or_else(|| top.display().to_string());
    let modified = git_in(&top, &["status", "--porcelain", "--", &rel]).is_some_and(|s| !s.is_empty());
    format!("{remote} {rel}@{commit}{}", if modified { " (modified)" } else { "" })
}

/// The `version` of a sheet.toml beside the file, when there is one.
pub fn version_beside(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file.parent()?.join("sheet.toml")).ok()?;
    text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        if k.trim() != "version" {
            return None;
        }
        let v = v.split('#').next()?.trim().trim_matches('"').trim_matches('\'').to_string();
        (!v.is_empty()).then_some(v)
    })
}

/// The reference of a symbol in a sheet file: its first use's, else its field.
pub(super) fn ref_of(s: &Sx) -> String {
    s.child("instances")
        .into_iter()
        .flat_map(|i| i.children("project"))
        .flat_map(|p| p.children("path"))
        .find_map(|p| p.child("reference").and_then(|r| r.text(1)).map(String::from))
        .or_else(|| prop(s, "Reference").map(String::from))
        .unwrap_or_else(|| "?".into())
}

/// A reference's letters: R of R12, #PWR of #PWR07, U of U?.
pub(super) fn prefix_of(r: &str) -> &str {
    r.trim_end_matches('?').trim_end_matches(|c: char| c.is_ascii_digit())
}

const SHAPES: [&str; 5] = ["input", "output", "bidirectional", "tri_state", "passive"];

/// The sheet's ports: each hierarchical label's text once, with the shape of its first.
pub(super) fn ports_of(sheet: &Sx) -> Vec<(String, String)> {
    let mut ports: Vec<(String, String)> = Vec::new();
    for l in sheet.children("hierarchical_label") {
        let text = l.text(1).unwrap_or("").to_string();
        if text.is_empty() || ports.iter().any(|p| p.0 == text) {
            continue;
        }
        let shape = l.child("shape").and_then(|s| s.text(1)).filter(|s| SHAPES.contains(s)).unwrap_or("passive");
        ports.push((text, shape.to_string()));
    }
    ports
}

/// The symbol used once, by `project` on the sheet `path`, as the reference `r`.
pub(super) fn used_once(s: &mut Sx, project: &str, path: &str, r: &str) {
    let unit = s.child("unit").and_then(|u| u.f64(1)).unwrap_or(1.0) as u32;
    let inst = Sx::list("instances", vec![Sx::list("project", vec![Sx::str(project), Sx::list("path", vec![Sx::str(path), Sx::list("reference", vec![Sx::str(r)]), Sx::list("unit", vec![Sx::num(unit as f64)])])])]);
    let Some(items) = s.items_mut() else { return };
    match items.iter().position(|c| c.head() == "instances") {
        Some(i) => items[i] = inst,
        None => items.push(inst),
    }
    for p in items.iter_mut().filter(|p| p.head() == "property" && p.text(1) == Some("Reference")) {
        if let Some(pv) = p.items_mut() {
            if pv.len() > 2 {
                pv[2] = Sx::str(r);
            }
        }
    }
}

/// A pin of the box `name` put on a net of its sheet: a stub `out` of the box with the net at its
/// end, a supply by its symbol. Says the net's name.
pub(super) fn port_on_net(doc: &mut Doc, name: &str, bbox: [f64; 4], port: &str, p: P, out: (f64, f64), net: &str) -> Result<String, String> {
    let q = PinAt { number: port.into(), name: port.into(), kind: "passive".into(), x: p.0, y: p.1, out };
    let place = Place { x: bbox[0], y: bbox[1], rot: 0.0, mirror_x: false, mirror_y: false };
    let holder = Placed { item: usize::MAX, reference: name.into(), value: String::new(), lib_id: String::new(), unit: 1, units: 1, power: false, place, bbox, pins: vec![] };
    let n = doc.net_for(net)?;
    if doc.is_power(&n) && !doc.label_here(&n) && doc.has_power_symbol(&n) && doc.style.power == "symbols" {
        doc.power_at(&holder, &q, &n)?;
    } else {
        doc.label_at_stub(&holder, &q, &n)?;
    }
    doc.settle()?;
    Ok(n)
}

pub fn add_sheet(file: &Path, sheet: Option<&str>, src_file: &Path, o: &AddSheetOptions) -> Result<AddSheetDone, String> {
    // The source as it is read now: its hash is of these bytes.
    let bytes = std::fs::read(src_file).map_err(|e| format!("{}: {e}", src_file.display()))?;
    let src_text = String::from_utf8(bytes.clone()).map_err(|_| format!("{}: not a text file", src_file.display()))?;
    let mut copy = Sx::parse(&src_text).map_err(|e| format!("{}: {e}", src_file.display()))?;
    if copy.head() != "kicad_sch" {
        return Err(format!("{}: not a KiCad schematic", src_file.display()));
    }
    if copy.items().iter().any(|it| it.head() == "sheet") {
        return Err(format!("{}: it has sheets of its own; a sheet with sheets inside is not taken in yet", src_file.display()));
    }
    let name = o.name.clone().unwrap_or_else(|| src_file.file_stem().unwrap_or_default().to_string_lossy().to_string());
    let name = name.trim().trim_end_matches(".kicad_sch").to_string();
    if name.is_empty() || name.contains('/') || name.contains('\\') {
        return Err(format!("{name:?}: a sheet's name is one word without '/'"));
    }

    let mut doc = open(file, sheet)?;
    if doc.paths.len() != 1 {
        return Err(format!("{} is used {} times: a sheet is added onto a sheet used once", doc.file.display(), doc.paths.len()));
    }
    let here_path = doc.paths[0].clone();
    let root_file = doc.sch.root.clone();
    let this = doc.sch.sheets.iter().position(|s| s.path == here_path).ok_or("the sheet is not in the schematic")?;
    if doc.sch.sheets[this].boxes.iter().any(|b| b.name == name) {
        return Err(format!("{name}: this sheet has a sheet by that name already; --name gives another"));
    }
    let dir = doc.file.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf();
    let new_name = format!("{name}.kicad_sch");
    let new_file = dir.join(&new_name);
    if new_file.exists() {
        return Err(format!("{} exists already: a second use of one sheet is not made yet; --name gives the copy another name", new_file.display()));
    }

    let ports = ports_of(&copy);
    let mut asked: BTreeMap<String, String> = BTreeMap::new();
    for (port, net) in &o.nets {
        if !ports.iter().any(|p| &p.0 == port) {
            let have = ports.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(", ");
            return Err(format!("{port}: the sheet has no port by that name (it has {})", if have.is_empty() { "none" } else { have.as_str() }));
        }
        if net.trim().is_empty() {
            return Err(format!("{port}=: which net?"));
        }
        if asked.insert(port.clone(), net.trim().to_string()).is_some() {
            return Err(format!("{port}: given twice in --nets"));
        }
    }

    // References: one taken anywhere in the design gets the next free number of its letters,
    // clear of the source's own too. The units of one part keep one reference.
    let symbols: Vec<String> = copy.children("symbol").map(ref_of).collect();
    let mut taken = doc.used_refs();
    let own: HashSet<String> = symbols.iter().cloned().collect();
    let mut avoid: HashSet<String> = taken.union(&own).cloned().collect();
    let mut new_ref: BTreeMap<String, String> = BTreeMap::new();
    let mut renamed: Vec<(String, String)> = Vec::new();
    for r in &symbols {
        if new_ref.contains_key(r) {
            continue;
        }
        let to = if taken.contains(r) || r.ends_with('?') {
            let n = doc.next_ref(prefix_of(r), &avoid);
            renamed.push((r.clone(), n.clone()));
            n
        } else {
            r.clone()
        };
        avoid.insert(to.clone());
        taken.insert(to.clone());
        new_ref.insert(r.clone(), to);
    }
    let parts = new_ref.keys().filter(|r| !r.starts_with('#')).count();

    // The copy: each symbol used once, by this project, under the new box.
    let box_uuid = doc.rng.uuid();
    let new_path = format!("{here_path}/{box_uuid}");
    if let Some(v) = copy.items_mut() {
        v.retain(|it| !matches!(it.head(), "sheet_instances" | "symbol_instances"));
        for s in v.iter_mut().filter(|s| s.head() == "symbol") {
            let old = ref_of(s);
            let r = new_ref.get(&old).cloned().unwrap_or(old);
            used_once(s, &doc.project, &new_path, &r);
        }
    }
    let copy_text = super::form::as_kicad(&copy).write_like(&src_text);

    // Where it came from.
    let source = source_of(src_file);
    let sha = crate::service::sha256(&bytes);
    let version = version_beside(src_file);

    // The box, with a pin for each port on its right edge, two grid steps apart for the stubs.
    let pitch = 5.08;
    let longest = ports.iter().map(|p| p.0.len()).max().unwrap_or(0).max(name.len()) as f64;
    let bw = ((longest * 1.27 + 7.62) / 2.54).ceil() * 2.54;
    let bh = (((ports.len() + 1) as f64 * pitch).max(10.16) / 2.54).ceil() * 2.54;
    // Room to its right for the stubs and the names on them.
    let reach = 7.62 + asked.values().map(|n| label_len(n)).fold(0.0, f64::max) + 5.08;
    let (bx, by) = match o.at {
        Some(p) => (snap(p.0), snap(p.1)),
        None => doc.free_spot([0.0, -2.54, bw + reach, bh + 2.54], None).ok_or("no free room on the sheet for the box: --at X,Y says where")?,
    };
    let page = doc.sch.sheets.iter().filter_map(|s| s.page.parse::<u32>().ok()).max().unwrap_or(1) + 1;
    let hidden = |key: &str, val: &str, y: f64| Sx::list("property", vec![Sx::str(key), Sx::str(val), at(bx, y, 0.0), effects(&["left", "top"], true)]);
    let mut boxv = vec![
        Sx::atom("sheet"),
        Sx::list("at", vec![Sx::num(bx), Sx::num(by)]),
        Sx::list("size", vec![Sx::num(bw), Sx::num(bh)]),
        Sx::list("exclude_from_sim", vec![yes_no(false)]),
        Sx::list("in_bom", vec![yes_no(true)]),
        Sx::list("on_board", vec![yes_no(true)]),
        Sx::list("dnp", vec![yes_no(false)]),
        Sx::list("fields_autoplaced", vec![yes_no(true)]),
        Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(0.1524)]), Sx::list("type", vec![Sx::atom("solid")])]),
        Sx::list("fill", vec![Sx::list("color", vec![Sx::num(0.0), Sx::num(0.0), Sx::num(0.0), Sx::num(0.0)])]),
        Sx::list("uuid", vec![Sx::str(box_uuid.as_str())]),
        Sx::list("property", vec![Sx::str("Sheetname"), Sx::str(name.as_str()), at(bx, by - 0.7116, 0.0), effects(&["left", "bottom"], false)]),
        Sx::list("property", vec![Sx::str("Sheetfile"), Sx::str(new_name.as_str()), at(bx, by + bh + 0.5846, 0.0), effects(&["left", "top"], false)]),
        hidden("Source", &source, by + bh + 2.54),
        hidden("Source_sha256", &sha, by + bh + 3.81),
    ];
    if let Some(v) = &version {
        boxv.push(hidden("Source_version", v, by + bh + 5.08));
    }
    let mut pin_at: Vec<(String, P)> = Vec::new();
    for (n, (nm, shape)) in ports.iter().enumerate() {
        let p = (bx + bw, by + pitch * (n + 1) as f64);
        let u = doc.uuid();
        boxv.push(Sx::list("pin", vec![Sx::str(nm.as_str()), Sx::atom(shape.as_str()), at(p.0, p.1, 0.0), u, effects(&["right"], false)]));
        pin_at.push((nm.clone(), p));
    }
    boxv.push(Sx::list("instances", vec![Sx::list("project", vec![Sx::str(doc.project.as_str()), Sx::list("path", vec![Sx::str(here_path.as_str()), Sx::list("page", vec![Sx::str(page.to_string())])])])]));

    // The files as they are, to put back.
    let doc_text = std::fs::read_to_string(&doc.file).map_err(|e| format!("{}: {e}", doc.file.display()))?;
    let pro = root_file.with_extension("kicad_pro");
    let pro_text = std::fs::read_to_string(&pro).ok();
    let doc_file = doc.file.clone();
    let put_back = |why: String| -> String {
        let _ = std::fs::write(&doc_file, &doc_text);
        if let Some(t) = &pro_text {
            let _ = std::fs::write(&pro, t);
        }
        let _ = std::fs::remove_file(&new_file);
        why
    };
    crate::changes::not_open(&doc.file)?;
    std::fs::write(&new_file, &copy_text).map_err(|e| format!("{}: {e}", new_file.display()))?;
    doc.push(Sx::List(boxv));
    if let Err(e) = doc.settle() {
        return Err(put_back(format!("the sheet could not be read with the box on it: {e}")));
    }

    // Each pin asked for: a stub out of the box and the net at its end, a supply by its symbol.
    let bbox = [bx, by, bx + bw, by + bh];
    let mut pins_out: Vec<(String, String, Option<String>)> = ports.iter().map(|(n, s)| (n.clone(), s.clone(), None)).collect();
    for (port, net) in &asked {
        let p = pin_at.iter().find(|x| &x.0 == port).map(|x| x.1).unwrap();
        match port_on_net(&mut doc, &name, bbox, port, p, (1.0, 0.0), net) {
            Ok(n) => {
                if let Some(x) = pins_out.iter_mut().find(|x| &x.0 == port) {
                    x.2 = Some(n);
                }
            }
            Err(e) => return Err(put_back(format!("{port}: {e}"))),
        }
    }
    // The pins' lines say what went on each; what is left are notes worth passing on.
    let mut said = std::mem::take(&mut doc.said);
    said.retain(|s| !(s.starts_with("power ") || s.starts_with("label ") || s.contains("is new on this sheet")));
    if let Err(e) = doc.save() {
        return Err(put_back(e));
    }
    if let Some(t) = &pro_text {
        if let Ok(mut j) = crate::json::Json::parse(t) {
            let mut list: Vec<crate::json::Json> = j.get("sheets").map(|s| s.as_arr().to_vec()).unwrap_or_default();
            list.push(crate::json::Json::Arr(vec![box_uuid.as_str().into(), name.as_str().into()]));
            j.set("sheets", crate::json::Json::Arr(list));
            if let Err(e) = std::fs::write(&pro, j.pretty()) {
                return Err(put_back(format!("{}: {e}", pro.display())));
            }
        }
    }

    // Read back as the checks read it (KiCad's netlist where KiCad is): the sheet there with its
    // references, each pin asked for on its net.
    let after = match schematic::load(&root_file, true) {
        Ok(s) => s,
        Err(e) => return Err(put_back(format!("the schematic could not be read after: {e}"))),
    };
    let Some(inner) = after.sheets.iter().find(|s| s.path == new_path) else {
        return Err(put_back("the new sheet is not in the schematic when it is read back, so the files are as they were".into()));
    };
    let unnamed: Vec<&str> = inner.symbols.iter().map(|y| y.reference.as_str()).filter(|r| r.is_empty() || r.ends_with('?')).collect();
    if !unnamed.is_empty() {
        return Err(put_back(format!("parts without a reference when read back ({}), so the files are as they were", unnamed.join(", "))));
    }
    let Some(bx_read) = after.sheets.iter().find(|s| s.path == here_path).and_then(|s| s.boxes.iter().find(|b| b.path == new_path)) else {
        return Err(put_back("the box is not on the sheet when it is read back, so the files are as they were".into()));
    };
    let above: String = after.sheets.iter().find(|s| s.path == here_path).map(|s| s.names.iter().map(|n| format!("/{n}")).collect()).unwrap_or_default();
    let mut wrong = Vec::new();
    for (port, _, net) in pins_out.iter().filter(|x| x.2.is_some()) {
        let want = net.as_deref().unwrap();
        let got = bx_read.pins.iter().find(|p| &p.0 == port).map(|p| after.nets.get(p.3).cloned().unwrap_or_default()).unwrap_or_default();
        let local = format!("{above}/{want}");
        if got != want && got != local {
            wrong.push(format!("{port} is on {} where {want} was asked", if got.is_empty() { "no net".to_string() } else { got }));
        }
    }
    if !wrong.is_empty() {
        return Err(put_back(format!("{}, so the files are as they were", wrong.join("; "))));
    }
    Ok(AddSheetDone { name, file: new_file, source_file: src_file.to_path_buf(), parts, pins: pins_out, refs: renamed, source, sha256: sha, version, said })
}
