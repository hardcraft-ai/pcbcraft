// SPDX-License-Identifier: Apache-2.0
//! A sheet taken in from elsewhere (`add_sheet`) brought up to what its original is now, in place:
//! the same file under the same box. A part the original still has keeps its reference and its
//! identity here, so a board laid out already keeps its footprint, its place and its tracks; the
//! box keeps its place, its pins and what is joined to them.
//!
//! What was changed in the copy since it was taken is told from what the original changed by the
//! original as it was then, found in the history of its repository by the hash on the box. Values,
//! footprints, fields and fitting changed here are kept; parts and joins changed here cannot be
//! merged, and the update stops there unless it is told to let them go.

use super::add_sheet::{git_in, port_on_net, ports_of, prefix_of, ref_of, used_once};
use super::*;
use crate::same;
use std::collections::BTreeMap;
use std::process::Command;

#[derive(Default)]
pub struct UpdateSheetOptions {
    /// The original as it is now; without, it is looked for by the box's Source.
    pub from: Option<PathBuf>,
    /// Pins put on nets of the sheet above: new ones, or ones that are open.
    pub nets: Vec<(String, String)>,
    /// Let parts and joins changed in the copy go.
    pub discard: bool,
    /// Work on a copy of the schematic and leave the files as they are.
    pub dry_run: bool,
}

/// Something set on a part (a field, or a flag as `dnp`) that is not the same all round.
#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    pub part: String,
    pub key: String,
    /// In the original as it was taken (kept ones), or here before (changed ones).
    pub was: String,
    pub is: String,
    /// What the original has now, when it changed what is kept here.
    pub theirs: Option<String>,
}

#[derive(Debug, Default)]
pub struct UpdateSheetDone {
    pub name: String,
    pub file: PathBuf,
    pub source_file: PathBuf,
    /// The copy is of the original as it is now: nothing was done.
    pub current: bool,
    pub source: String,
    pub sha256: String,
    pub was_version: Option<String>,
    pub version: Option<String>,
    pub parts: usize,
    /// Whether the original as it was taken was found, to tell what was changed here.
    pub base: bool,
    /// Parts new in the original: their reference there, and here.
    pub added: Vec<(String, String)>,
    /// Parts it has no more, by their reference here.
    pub removed: Vec<String>,
    /// The box's new pins: name, shape, and the net asked for.
    pub pins_new: Vec<(String, String, Option<String>)>,
    /// Pins the box has no more, with the net each was on.
    pub pins_gone: Vec<(String, String)>,
    /// What was set here and is kept.
    pub kept: Vec<Setting>,
    /// What the original has set otherwise since: values, footprints, fields, fitting.
    pub set: Vec<Setting>,
    /// What was changed here and is gone, a line each.
    pub lost: Vec<String>,
    /// The circuit before and after.
    pub diff: same::Diff,
    pub said: Vec<String>,
}

/// The present file of what a box's `Source` names: that path when it is one, else the sheet of the
/// module by the name of its folder, as ModuleCraft knows it.
fn present(source: &str) -> Option<PathBuf> {
    let text = source.strip_suffix(" (modified)").unwrap_or(source);
    let plain = Path::new(text);
    if plain.is_absolute() && plain.is_file() {
        return Some(plain.to_path_buf());
    }
    let (rest, commit) = text.rsplit_once('@')?;
    if !commit.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let (repo, rel) = rest.split_once(' ')?;
    // A repository without a remote is named by its folder.
    let here = Path::new(repo).join(rel);
    if here.is_absolute() && here.is_file() {
        return Some(here);
    }
    let rel = Path::new(rel);
    let (module, file) = (rel.parent()?.file_name()?.to_str()?, rel.file_name()?.to_str()?);
    if module.starts_with('-') {
        return None;
    }
    let out = Command::new(crate::outdated::command()).arg("show").arg(module).output().ok()?;
    let said = String::from_utf8_lossy(&out.stdout).to_string();
    said.lines().map(|l| PathBuf::from(l.trim())).find(|p| p.is_absolute() && p.file_name().and_then(|f| f.to_str()) == Some(file) && p.is_file())
}

/// The original's text when its bytes had the hash `sha`: from the history of its repository.
fn as_taken(src: &Path, sha: &str) -> Option<String> {
    let abs = std::fs::canonicalize(src).ok()?;
    let dir = abs.parent()?;
    let name = format!("./{}", abs.file_name()?.to_str()?);
    let commits = git_in(dir, &["log", "--all", "--format=%H", "--", &name])?;
    commits.lines().find_map(|c| {
        let o = Command::new("git").arg("-C").arg(dir).args(["show", &format!("{c}:{name}")]).env("GIT_OPTIONAL_LOCKS", "0").output().ok()?;
        (o.status.success() && crate::service::sha256(&o.stdout) == sha).then(|| String::from_utf8(o.stdout).ok()).flatten()
    })
}

/// A symbol of a sheet file, as far as matching goes.
struct Sym {
    uuid: String,
    reference: String,
    unit: u32,
    lib: String,
    value: String,
    footprint: String,
    place: (i64, i64),
}

fn syms(root: &Sx) -> Vec<Sym> {
    root.children("symbol")
        .map(|s| Sym {
            uuid: s.child("uuid").and_then(|u| u.text(1)).unwrap_or("").to_string(),
            reference: ref_of(s),
            unit: s.child("unit").and_then(|u| u.f64(1)).unwrap_or(1.0) as u32,
            lib: s.child("lib_id").and_then(|l| l.text(1)).unwrap_or("").to_string(),
            value: prop(s, "Value").unwrap_or("").to_string(),
            footprint: prop(s, "Footprint").unwrap_or("").to_string(),
            place: k(at3(s).0, at3(s).1),
        })
        .collect()
}

/// Which of `b` each of `a` is, both drawings of one sheet: the one with the same identity, else the
/// same symbol at the same place, else under the same reference with the same value, else the only
/// one alike, else the same symbol under the same reference. Each is taken once.
fn pair(a: &[Sym], b: &[Sym]) -> Vec<Option<usize>> {
    let mut of: Vec<Option<usize>> = vec![None; a.len()];
    let mut used = vec![false; b.len()];
    let mut pass = |f: &dyn Fn(&Sym, &Sym) -> bool| {
        for i in 0..a.len() {
            if of[i].is_some() {
                continue;
            }
            let mut hits = (0..b.len()).filter(|j| !used[*j] && f(&a[i], &b[*j]));
            // One that could be another as well says nothing.
            let (Some(j), None) = (hits.next(), hits.next()) else { continue };
            if (0..a.len()).filter(|k| of[*k].is_none() && f(&a[*k], &b[j])).count() == 1 {
                of[i] = Some(j);
                used[j] = true;
            }
        }
    };
    let same = |x: &Sym, y: &Sym| x.unit == y.unit && x.lib == y.lib;
    let alike = |x: &Sym, y: &Sym| same(x, y) && x.value == y.value && x.footprint == y.footprint;
    pass(&|x, y| !x.uuid.is_empty() && x.uuid == y.uuid);
    pass(&|x, y| same(x, y) && x.place == y.place);
    pass(&|x, y| alike(x, y) && x.reference == y.reference);
    pass(&alike);
    pass(&|x, y| same(x, y) && x.reference == y.reference);
    of
}

/// Which symbol of the copy each symbol of the new original is: by way of the original as it was
/// taken, where a part has one reference in both and the copy is a drawing of it; without that,
/// straight. `was` is which of the copy each symbol of that original is.
fn matched(now: &[Sym], copy: &[Sym], base: Option<(&[Sym], &[Option<usize>])>) -> Vec<Option<usize>> {
    let Some((base, was)) = base else { return pair(now, copy) };
    let mut used = HashSet::new();
    let mut of: Vec<Option<usize>> = now.iter().map(|n| copy.iter().position(|c| !n.uuid.is_empty() && n.uuid == c.uuid).filter(|j| used.insert(*j))).collect();
    let by_uuid: HashMap<&str, usize> = base.iter().enumerate().map(|(i, b)| (b.uuid.as_str(), i)).collect();
    let by_ref: HashMap<(&str, u32), usize> = base.iter().enumerate().map(|(i, b)| ((b.reference.as_str(), b.unit), i)).collect();
    for by in [&(|n: &Sym| by_uuid.get(n.uuid.as_str()).copied()) as &dyn Fn(&Sym) -> Option<usize>, &|n| by_ref.get(&(n.reference.as_str(), n.unit)).copied()] {
        for (i, n) in now.iter().enumerate().filter(|(i, _)| of[*i].is_none()).collect::<Vec<_>>() {
            of[i] = by(n).and_then(|b| was[b]).filter(|j| used.insert(*j));
        }
    }
    of
}

/// The circuit of one sheet file by itself, its parts under the references given.
fn circuit(root: &Sx, refs: &[String], dir: &Path) -> Result<same::Netlist, String> {
    let mut s = root.clone();
    if let Some(v) = s.items_mut() {
        v.retain(|it| !matches!(it.head(), "sheet_instances" | "symbol_instances"));
        for (y, r) in v.iter_mut().filter(|y| y.head() == "symbol").zip(refs) {
            used_once(y, "", "", r);
        }
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let f = dir.join("one.kicad_sch");
    std::fs::write(&f, s.write()).map_err(|e| format!("{}: {e}", f.display()))?;
    let out = schematic::load(&f, false).map(|x| same::of_schematic(&x));
    let _ = std::fs::remove_dir_all(dir);
    out
}

/// What is set on a symbol besides its reference: its fields, and whether it is fitted, ordered
/// and on the board.
fn set_on(s: &Sx) -> BTreeMap<String, String> {
    let mut m: BTreeMap<String, String> = s.children("property").filter_map(|p| Some((p.text(1)?.to_string(), p.text(2)?.to_string()))).filter(|(k, _)| k != "Reference").collect();
    for h in FLAGS {
        if let Some(v) = s.child(h).and_then(|c| c.text(1)) {
            m.insert(h.into(), v.into());
        }
    }
    m
}

const FLAGS: [&str; 4] = ["dnp", "in_bom", "on_board", "exclude_from_sim"];

/// What a flag is where a symbol does not say.
fn usual(flag: &str) -> &'static str {
    if matches!(flag, "in_bom" | "on_board") {
        "yes"
    } else {
        "no"
    }
}

/// One of those set on the symbol `to` as it is on `from`.
fn carry(to: &mut Sx, from: &Sx, key: &str) {
    let (a, b) = (at3(to), at3(from));
    let flag = FLAGS.contains(&key);
    let Some(own) = from.items().iter().find(|c| if flag { c.head() == key } else { c.head() == "property" && c.text(1) == Some(key) }) else { return };
    let mut own = own.clone();
    let Some(items) = to.items_mut() else { return };
    let at_ = items.iter().position(|c| if flag { c.head() == key } else { c.head() == "property" && c.text(1) == Some(key) });
    match at_ {
        // The field stands where the original has it: only what it says is taken over.
        Some(i) if !flag => {
            if let (Some(v), Some(t)) = (items[i].items_mut(), own.text(2)) {
                if v.len() > 2 {
                    v[2] = Sx::str(t);
                }
            }
        }
        Some(i) => items[i] = own,
        None => {
            if let Some(v) = own.child_mut("at").and_then(|x| x.items_mut()) {
                if v.len() > 2 {
                    let (x, y) = (v[1].write().trim().parse::<f64>().unwrap_or(b.0), v[2].write().trim().parse::<f64>().unwrap_or(b.1));
                    v[1] = Sx::num(x + a.0 - b.0);
                    v[2] = Sx::num(y + a.1 - b.1);
                }
            }
            let i = items.iter().rposition(|c| c.head() == "property").map(|i| i + 1).unwrap_or(items.len());
            items.insert(i, own);
        }
    }
}

fn set_field(b: &mut Sx, key: &str, val: &str, x: f64, y: f64) {
    let Some(v) = b.items_mut() else { return };
    if let Some(p) = v.iter_mut().find(|p| p.head() == "property" && p.text(1) == Some(key)) {
        if let Some(pv) = p.items_mut().filter(|pv| pv.len() > 2) {
            pv[2] = Sx::str(val);
        }
        return;
    }
    let i = v.iter().rposition(|p| p.head() == "property").map(|i| i + 1).unwrap_or(v.len());
    v.insert(i, Sx::list("property", vec![Sx::str(key), Sx::str(val), at(x, y, 0.0), effects(&["left", "top"], true)]));
}

/// The schematic's files copied into a folder of their own, to try a change on.
fn apart(sch: &schematic::Schematic) -> Result<(PathBuf, PathBuf), String> {
    let home = sch.root.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let home = std::fs::canonicalize(home).map_err(|e| format!("{}: {e}", home.display()))?;
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!("pcbcraft-sheet-update-{}-{n}", std::process::id()));
    let copy = |rel: &Path| -> Result<(), String> {
        let to = tmp.join(rel);
        std::fs::create_dir_all(to.parent().unwrap_or(&tmp)).map_err(|e| format!("{}: {e}", to.display()))?;
        std::fs::copy(home.join(rel), &to).map(|_| ()).map_err(|e| format!("{}: {e}", to.display()))
    };
    let all = || -> Result<PathBuf, String> {
        for s in &sch.sheets {
            let f = std::fs::canonicalize(&s.file).map_err(|e| format!("{}: {e}", s.file.display()))?;
            let rel = f.strip_prefix(&home).map_err(|_| format!("{}: a sheet outside the project's folder; --dry-run works on a copy of that folder's sheets only", f.display()))?;
            copy(rel)?;
        }
        let name = PathBuf::from(sch.root.file_name().ok_or("which schematic?")?);
        for f in [name.with_extension("kicad_pro"), "sym-lib-table".into()] {
            if home.join(&f).is_file() {
                copy(&f)?;
            }
        }
        Ok(tmp.join(name))
    };
    match all() {
        Ok(top) => Ok((tmp, top)),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            Err(e)
        }
    }
}

pub fn update_sheet(file: &Path, sheet: Option<&str>, name: &str, o: &UpdateSheetOptions) -> Result<UpdateSheetDone, String> {
    if !o.dry_run {
        return update(file, sheet, name, o);
    }
    let sch = schematic::load(file, false)?;
    let (tmp, top) = apart(&sch)?;
    let done = update(&top, sheet, name, o);
    let _ = std::fs::remove_dir_all(&tmp);
    let mut done = done?;
    if let Ok(rel) = done.file.strip_prefix(&tmp) {
        done.file = sch.root.parent().unwrap_or(Path::new("")).join(rel);
    }
    Ok(done)
}

fn update(file: &Path, sheet: Option<&str>, name: &str, o: &UpdateSheetOptions) -> Result<UpdateSheetDone, String> {
    let name = name.trim().trim_end_matches(".kicad_sch");
    // The box: by its name or its file, on the sheet named or wherever it is the only one.
    let all = schematic::load(file, false)?;
    let on = |s: &schematic::Sheet| if s.names.is_empty() { "(top)".to_string() } else { s.names.join("/") };
    let is = |b: &schematic::SheetBox| b.name == name || b.file.trim_end_matches(".kicad_sch") == name;
    let mut hits: Vec<String> = all.sheets.iter().filter(|s| s.boxes.iter().any(is)).map(on).collect();
    if let Some(s) = sheet {
        let want = open(file, Some(s))?.paths[0].clone();
        hits.retain(|h| all.sheets.iter().any(|x| x.path == want && on(x) == *h));
    }
    let parent = match hits.as_slice() {
        [one] => one.clone(),
        [] => return Err(format!("{name}: no sheet by that name; {}", all.sheets.iter().flat_map(|s| s.boxes.iter().map(|b| b.name.clone())).collect::<Vec<_>>().join(", "))),
        _ => return Err(format!("{name}: a sheet by that name is on {}; --sheet says which", hits.join(" and "))),
    };
    let mut doc = open(file, Some(&parent))?;
    if doc.paths.len() != 1 {
        return Err(format!("{} is used {} times: a sheet is brought up to date on a sheet used once", doc.file.display(), doc.paths.len()));
    }
    let here = doc.paths[0].clone();
    let bx = doc.sch.sheets.iter().find(|s| s.path == here).and_then(|s| s.boxes.iter().find(|b| is(b))).cloned().ok_or("the box is not on its sheet")?;
    let name = bx.name.as_str();
    let uuid = bx.path.rsplit('/').next().unwrap_or("").to_string();
    let is_box = |it: &Sx| it.head() == "sheet" && it.child("uuid").and_then(|u| u.text(1)) == Some(uuid.as_str());
    let boxed = doc.items().iter().find(|it| is_box(it)).cloned().ok_or("the box is not on its sheet")?;
    let child_file = doc.file.parent().unwrap_or(Path::new("")).join(&bx.file);
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if doc.sch.sheets.iter().filter(|s| canon(&s.file) == canon(&child_file)).count() != 1 {
        return Err(format!("{} is not used once in the schematic: only a sheet used once is brought up to date", bx.file));
    }

    // The original as it is now.
    let was_source = prop(&boxed, "Source").unwrap_or("").to_string();
    let was_sha = prop(&boxed, "Source_sha256").unwrap_or("").to_string();
    let was_version = prop(&boxed, "Source_version").map(String::from);
    let src = match &o.from {
        Some(f) => f.clone(),
        None if was_source.is_empty() => return Err(format!("{name}: its box does not say where it came from (Source); --from SHEET.kicad_sch says what it is a copy of")),
        None => present(&was_source).ok_or_else(|| format!("{name} came from {was_source}, which is not found here; --from SHEET.kicad_sch says where it is now"))?,
    };
    if canon(&src) == canon(&child_file) {
        return Err(format!("{}: that is the copy itself", src.display()));
    }
    let bytes = std::fs::read(&src).map_err(|e| format!("{}: {e}", src.display()))?;
    let sha = crate::service::sha256(&bytes);
    let mut done = UpdateSheetDone { name: name.to_string(), file: child_file.clone(), source_file: src.clone(), source: super::source_of(&src), sha256: sha.clone(), was_version, version: super::version_beside(&src), ..Default::default() };
    if sha == was_sha && !o.discard && o.nets.is_empty() {
        done.current = true;
        return Ok(done);
    }
    let src_text = String::from_utf8(bytes).map_err(|_| format!("{}: not a text file", src.display()))?;
    let mut new = Sx::parse(&src_text).map_err(|e| format!("{}: {e}", src.display()))?;
    if new.head() != "kicad_sch" {
        return Err(format!("{}: not a KiCad schematic", src.display()));
    }
    let child_text = std::fs::read_to_string(&child_file).map_err(|e| format!("{}: {e}", child_file.display()))?;
    let copy = Sx::parse(&child_text).map_err(|e| format!("{}: {e}", child_file.display()))?;
    for (f, s) in [(&src, &new), (&child_file, &copy)] {
        if s.children("sheet").next().is_some() {
            return Err(format!("{}: it has sheets of its own; a sheet with sheets inside is not brought up to date yet", f.display()));
        }
    }
    let base = if sha == was_sha { Some(new.clone()) } else { as_taken(&src, &was_sha).and_then(|t| Sx::parse(&t).ok()) };
    done.base = base.is_some();

    // Which part is which, and what each is called here.
    let (now_s, copy_s, base_s) = (syms(&new), syms(&copy), base.as_ref().map(syms));
    let was_of = base_s.as_ref().map(|b| pair(b, &copy_s));
    let of = matched(&now_s, &copy_s, base_s.as_deref().zip(was_of.as_deref()));
    let used = doc.used_refs();
    let mut avoid: HashSet<String> = used.iter().cloned().chain(now_s.iter().map(|s| s.reference.clone())).collect();
    let mut called: BTreeMap<String, String> = BTreeMap::new();
    let mut given: HashSet<String> = HashSet::new();
    for (s, j) in now_s.iter().zip(&of) {
        if let Some(j) = j {
            let r = &copy_s[*j].reference;
            if !called.contains_key(&s.reference) && given.insert(r.clone()) {
                called.insert(s.reference.clone(), r.clone());
            }
        }
    }
    for s in &now_s {
        if called.contains_key(&s.reference) {
            continue;
        }
        let r = if used.contains(&s.reference) || given.contains(&s.reference) || s.reference.ends_with('?') { doc.next_ref(prefix_of(&s.reference), &avoid) } else { s.reference.clone() };
        avoid.insert(r.clone());
        given.insert(r.clone());
        called.insert(s.reference.clone(), r.clone());
        if !s.reference.starts_with('#') {
            done.added.push((s.reference.clone(), r));
        }
    }
    let now_refs: Vec<String> = now_s.iter().map(|s| called[&s.reference].clone()).collect();
    done.parts = now_refs.iter().filter(|r| !r.starts_with('#')).collect::<HashSet<_>>().len();
    let stay: HashSet<&String> = now_refs.iter().collect();
    let mut gone: Vec<String> = copy_s.iter().map(|s| s.reference.clone()).filter(|r| !r.starts_with('#') && !stay.contains(r)).collect();
    gone.sort();
    gone.dedup();
    done.removed = gone;

    // What was changed here. Against the original as it was taken it is known; without it every
    // difference from the new one may be either's.
    let tmp = std::env::temp_dir().join(format!("pcbcraft-sheet-one-{}-{}", std::process::id(), &doc.rng.uuid()[..8]));
    let copy_refs: Vec<String> = copy_s.iter().map(|s| s.reference.clone()).collect();
    let mine = circuit(&copy, &copy_refs, &tmp)?;
    let changed = match (&base, &base_s, &was_of) {
        (Some(b), Some(bs), Some(was)) => {
            // Its parts by their references here; one that is not here any more by its own there.
            let mut names: HashMap<&str, String> = HashMap::new();
            for (s, j) in bs.iter().zip(was) {
                if let Some(j) = j {
                    names.entry(s.reference.as_str()).or_insert_with(|| copy_s[*j].reference.clone());
                }
            }
            let refs: Vec<String> = bs.iter().map(|s| names.get(s.reference.as_str()).cloned().unwrap_or_else(|| format!("the original's {}", s.reference))).collect();
            same::compare(&circuit(b, &refs, &tmp)?, &mine)
        }
        _ => same::compare(&mine, &circuit(&new, &now_refs, &tmp)?),
    };
    let mut lost = changes(&changed, done.base);
    if let (Some(b), Some(was_of)) = (&base, &was_of) {
        let there: HashMap<usize, &Sx> = was_of.iter().zip(b.children("symbol")).filter_map(|(j, s)| j.map(|j| (j, s))).collect();
        let copies: Vec<&Sx> = copy.children("symbol").collect();
        let to: HashMap<usize, usize> = of.iter().enumerate().filter_map(|(i, j)| j.map(|j| (j, i))).collect();
        let mut edits: Vec<(usize, usize, String)> = Vec::new();
        let news: Vec<Sx> = new.children("symbol").cloned().collect();
        for (j, c) in copies.iter().enumerate() {
            let Some(was) = there.get(&j).map(|s| set_on(s)) else { continue };
            for (k, v) in set_on(c) {
                let old = was.get(&k).map(String::as_str).unwrap_or("");
                if v == old || FLAGS.contains(&k.as_str()) && old.is_empty() && v == usual(&k) {
                    continue;
                }
                let r = &copy_s[j].reference;
                let Some(i) = to.get(&j) else {
                    if !r.starts_with('#') {
                        done.said.push(format!("note       {r}'s {k} was {v} here ({}); the part is gone", if old.is_empty() { "not in the original" } else { old }));
                    }
                    continue;
                };
                let theirs = set_on(&news[*i]).get(&k).cloned().unwrap_or_default();
                if theirs == v {
                    continue;
                }
                if copy_s[j].unit == 1 {
                    done.kept.push(Setting { part: r.clone(), key: k.clone(), was: old.to_string(), is: v.clone(), theirs: (theirs != old).then_some(theirs) });
                }
                edits.push((*i, j, k));
            }
        }
        if let Some(v) = new.items_mut() {
            let at_: Vec<usize> = v.iter().enumerate().filter(|(_, s)| s.head() == "symbol").map(|(i, _)| i).collect();
            for (i, j, k) in edits {
                carry(&mut v[at_[i]], copies[j], &k);
            }
        }
    } else if let Some(v) = new.items_mut() {
        // Fields the original does not have are this project's.
        let copies: Vec<&Sx> = copy.children("symbol").collect();
        for (i, s) in v.iter_mut().filter(|s| s.head() == "symbol").enumerate() {
            let Some(j) = of[i] else { continue };
            let have = set_on(s);
            for (k, t) in set_on(copies[j]) {
                if !have.contains_key(&k) && !t.is_empty() {
                    carry(s, copies[j], &k);
                    if copy_s[j].unit == 1 {
                        done.kept.push(Setting { part: copy_s[j].reference.clone(), key: k.clone(), was: String::new(), is: t.clone(), theirs: None });
                    }
                }
            }
        }
    }
    for (i, s) in new.children("symbol").enumerate() {
        let Some(j) = of[i].filter(|j| copy_s[*j].unit == 1 && !copy_s[*j].reference.starts_with('#')) else { continue };
        let (is, was) = (set_on(s), set_on(copy.children("symbol").nth(j).unwrap()));
        for key in is.keys().chain(was.keys().filter(|k| !is.contains_key(*k))) {
            let of = |m: &BTreeMap<String, String>| m.get(key).cloned().unwrap_or_else(|| if FLAGS.contains(&key.as_str()) { usual(key).into() } else { String::new() });
            let (is, was) = (of(&is), of(&was));
            if is != was {
                done.set.push(Setting { part: copy_s[j].reference.clone(), key: key.clone(), was, is, theirs: None });
            }
        }
    }
    let texts = |s: &Sx| -> HashSet<String> { s.items().iter().filter(|t| matches!(t.head(), "text" | "text_box")).filter_map(|t| t.text(1).map(String::from)).collect() };
    let written: HashSet<String> = texts(&new).into_iter().chain(base.as_ref().map(&texts).unwrap_or_default()).collect();
    for t in texts(&copy).difference(&written) {
        lost.push(format!("text       {t:?}"));
    }
    if !lost.is_empty() && !o.discard {
        let why = if done.base {
            "it was changed here since it was taken, and these changes cannot be merged with the original's"
        } else {
            "the original as it was taken is not found, so what was changed here cannot be told from what the original changed; it differs in"
        };
        return Err(format!("{name}: {why}:\n  {}\nNothing was written. --discard lets them go and takes the original as it is now", lost.join("\n  ")));
    }
    done.lost = lost;

    // The copy: the parts that stay under their own identity here.
    if let Some(v) = new.items_mut() {
        v.retain(|it| !matches!(it.head(), "sheet_instances" | "symbol_instances"));
        if let (Some(u), Some(i)) = (copy.child("uuid"), v.iter().position(|c| c.head() == "uuid")) {
            v[i] = u.clone();
        }
        for (i, s) in v.iter_mut().filter(|s| s.head() == "symbol").enumerate() {
            used_once(s, &doc.project, &bx.path, &now_refs[i]);
            if let Some(j) = of[i].filter(|j| !copy_s[*j].uuid.is_empty()) {
                if let Some(u) = s.child_mut("uuid") {
                    *u = Sx::list("uuid", vec![Sx::str(copy_s[j].uuid.as_str())]);
                }
            }
        }
    }
    let new_text = super::form::as_kicad(&new).write_like(&src_text);

    // The box: its fields, the pins that go and the ones that come.
    let ports = ports_of(&new);
    let before = schematic::load(&doc.sch.root, true)?;
    let net_of = |s: &schematic::Schematic, port: &str| s.sheets.iter().find(|x| x.path == here).and_then(|x| x.boxes.iter().find(|b| b.path == bx.path)).and_then(|b| b.pins.iter().find(|p| p.0 == port)).and_then(|p| s.nets.get(p.3).cloned()).unwrap_or_default();
    let (loose, names) = (doc.loose_ends(), doc.loose_names());
    let mut boxed = boxed;
    let have: Vec<(String, f64, f64, f64)> = boxed.children("pin").map(|p| (p.text(1).unwrap_or("").to_string(), at3(p))).map(|(n, a)| (n, a.0, a.1, a.2)).collect();
    let mut off: Vec<P> = Vec::new();
    for (n, x, y, _) in have.iter().filter(|h| !ports.iter().any(|p| p.0 == h.0)) {
        done.pins_gone.push((n.clone(), net_of(&before, n)));
        off.push((*x, *y));
    }
    let [x0, y0, x1, y1] = [bx.at[0], bx.at[1], bx.at[2], bx.at[3]];
    let (mut bottom, right) = (y1, x1);
    if let Some(v) = boxed.items_mut() {
        v.retain(|p| p.head() != "pin" || ports.iter().any(|q| p.text(1) == Some(q.0.as_str())));
        for p in v.iter_mut().filter(|p| p.head() == "pin") {
            let shape = ports.iter().find(|q| p.text(1) == Some(q.0.as_str())).map(|q| q.1.clone()).unwrap_or_default();
            if p.text(2) != Some(shape.as_str()) {
                done.said.push(format!("pin        {}: {} now, {} before", p.text(1).unwrap_or(""), shape, p.text(2).unwrap_or("")));
                if let Some(pv) = p.items_mut().filter(|pv| pv.len() > 2) {
                    pv[2] = Sx::atom(shape);
                }
            }
        }
    }
    let mut pin_at: BTreeMap<String, (P, f64)> = have.iter().filter(|h| ports.iter().any(|p| p.0 == h.0)).map(|h| (h.0.clone(), ((h.1, h.2), h.3))).collect();
    // A new pin goes on the right edge under the last one there, where nothing stands yet: a pin
    // set on a wire would be joined to it.
    let pts = doc.points();
    let runs: Vec<Seg> = doc.items().iter().filter(|it| it.head() == "wire").map(wire_pts).filter(|w| w.len() == 2).map(|w| (w[0], w[1])).collect();
    let clear = |p: P| !pts.contains_key(&k(p.0, p.1)) && !runs.iter().any(|(a, b)| on_segment(p, *a, *b) || on_segment((p.0 + 2.54, p.1), *a, *b));
    let pitch = 5.08;
    for (n, shape) in ports.iter().filter(|p| !have.iter().any(|h| h.0 == p.0)) {
        let last = pin_at.values().filter(|(p, _)| (p.0 - right).abs() < 0.01).map(|(p, _)| p.1).fold(f64::NEG_INFINITY, f64::max);
        let mut y = if last.is_finite() { last + pitch } else { y0 + pitch };
        while !clear((right, y)) {
            y += 2.54;
        }
        bottom = bottom.max(y + 2.54);
        let u = doc.uuid();
        let pin = Sx::list("pin", vec![Sx::str(n.as_str()), Sx::atom(shape.as_str()), at(right, y, 0.0), u, effects(&["right"], false)]);
        if let Some(v) = boxed.items_mut() {
            let i = v.iter().rposition(|p| p.head() == "pin").or_else(|| v.iter().rposition(|p| p.head() == "property")).map(|i| i + 1).unwrap_or(v.len());
            v.insert(i, pin);
        }
        pin_at.insert(n.clone(), ((right, y), 0.0));
        done.pins_new.push((n.clone(), shape.clone(), None));
    }
    let grown = bottom - y1;
    if grown > 0.01 {
        if !doc.spot_is_free([0.0, 0.1, x1 - x0, grown], (x0, y1 + doc.style.spacing), &[]) {
            done.said.push(format!("note       the box is {grown:.2} mm taller for its new pins and may stand on something below it: look at the sheet"));
        }
        if let Some(v) = boxed.items_mut() {
            for it in v.iter_mut() {
                match it.head() {
                    "size" => *it = Sx::list("size", vec![Sx::num(x1 - x0), Sx::num(bottom - y0)]),
                    // What is written under the box stays under it.
                    "property" if at3(it).1 > y1 - 0.01 => {
                        let (x, y, r) = at3(it);
                        if let Some(a) = it.child_mut("at") {
                            *a = at(x, y + grown, r);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    set_field(&mut boxed, "Source", &done.source, x0, bottom + 2.54);
    set_field(&mut boxed, "Source_sha256", &sha, x0, bottom + 3.81);
    match &done.version {
        Some(v) => set_field(&mut boxed, "Source_version", v, x0, bottom + 5.08),
        None => {
            if let Some(v) = boxed.items_mut() {
                v.retain(|p| !(p.head() == "property" && p.text(1) == Some("Source_version")));
            }
        }
    }
    let mut asked: BTreeMap<String, String> = BTreeMap::new();
    for (port, net) in &o.nets {
        if !ports.iter().any(|p| &p.0 == port) {
            return Err(format!("{port}: the sheet has no port by that name (it has {})", ports.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(", ")));
        }
        if net.trim().is_empty() {
            return Err(format!("{port}=: which net?"));
        }
        let p = pin_at[port].0;
        if have.iter().any(|h| &h.0 == port) && pts.get(&k(p.0, p.1)).is_some_and(|v| v.iter().any(|s| !s.starts_with("sheet pin "))) {
            return Err(format!("{port} is joined already (to {}): --nets puts new and open pins on nets", net_of(&before, port)));
        }
        if asked.insert(port.clone(), net.trim().to_string()).is_some() {
            return Err(format!("{port}: given twice in --nets"));
        }
    }

    // Written, and the sheet above with it; put back when anything is not as it should be.
    let doc_text = std::fs::read_to_string(&doc.file).map_err(|e| format!("{}: {e}", doc.file.display()))?;
    let doc_file = doc.file.clone();
    let put_back = |why: String| -> String {
        let _ = std::fs::write(&doc_file, &doc_text);
        let _ = std::fs::write(&child_file, &child_text);
        why
    };
    crate::changes::not_open(&doc.file)?;
    crate::changes::not_open(&child_file)?;
    std::fs::write(&child_file, &new_text).map_err(|e| put_back(format!("{}: {e}", child_file.display())))?;
    if let Some(v) = doc.root.items_mut() {
        if let Some(b) = v.iter_mut().find(|it| is_box(it)) {
            *b = boxed;
        }
        // A pin that goes takes its "not connected" flag along.
        v.retain(|it| it.head() != "no_connect" || !off.iter().any(|p| k(p.0, p.1) == k(at3(it).0, at3(it).1)));
    }
    let bbox = [x0, y0, x1, bottom];
    let above = (|| -> Result<(), String> {
        doc.settle()?;
        if !off.is_empty() {
            let n = doc.prune_loose(&loose);
            if n > 0 {
                doc.said.push(format!("cut        {n} wire(s) left leading to nothing"));
            }
            doc.prune_names(&names);
            doc.settle()?;
        }
        for (port, net) in &asked {
            let (p, a) = pin_at[port];
            let out = match a.rem_euclid(360.0).round() as i64 {
                90 => (0.0, -1.0),
                180 => (-1.0, 0.0),
                270 => (0.0, 1.0),
                _ => (1.0, 0.0),
            };
            let n = port_on_net(&mut doc, name, bbox, port, p, out, net).map_err(|e| format!("{port}: {e}"))?;
            match done.pins_new.iter_mut().find(|x| &x.0 == port) {
                Some(x) => x.2 = Some(n),
                None => done.said.push(format!("pin        {port} → {n}")),
            }
        }
        doc.save()
    })();
    above.map_err(&put_back)?;
    let mut said = std::mem::take(&mut doc.said);
    said.retain(|s| !(s.starts_with("power ") || s.starts_with("label ") || s.contains("is new on this sheet")));
    done.said.extend(said);

    // Read back: the parts under their references, the pins that stayed on the nets they were on,
    // the ones asked for where they were asked.
    let after = schematic::load(&doc.sch.root, true).map_err(|e| put_back(format!("the schematic could not be read after: {e}")))?;
    let read: HashSet<&str> = after.sheets.iter().filter(|s| s.path == bx.path).flat_map(|s| s.symbols.iter().map(|y| y.reference.as_str())).collect();
    let missing: Vec<&str> = now_refs.iter().map(String::as_str).filter(|r| !read.contains(r)).collect();
    if !missing.is_empty() {
        return Err(put_back(format!("{} not on the sheet when it is read back, so the files are as they were", missing.join(", "))));
    }
    let above_name: String = after.sheets.iter().find(|s| s.path == here).map(|s| s.names.iter().map(|n| format!("/{n}")).collect()).unwrap_or_default();
    for (port, net) in &asked {
        let got = net_of(&after, port);
        let want = done.pins_new.iter().find(|x| &x.0 == port).and_then(|x| x.2.clone()).unwrap_or_else(|| net.clone());
        if got != want && got != format!("{above_name}/{want}") {
            return Err(put_back(format!("{port} is on {} where {want} was asked, so the files are as they were", if got.is_empty() { "no net" } else { got.as_str() })));
        }
    }
    done.diff = same::compare(&same::of_schematic(&before), &same::of_schematic(&after));
    Ok(done)
}

/// The differences of circuit that cannot be carried over, a line each. With the original as it
/// was taken a value or a footprint changed here is kept, so it is not among them.
fn changes(d: &same::Diff, base: bool) -> Vec<String> {
    let mut d = d.clone();
    d.renamed.clear();
    if base {
        d.values.clear();
        d.footprints.clear();
    }
    let (a, b) = if base { ("the original as taken", "here") } else { ("here", "the original now") };
    same::lines(&d, false).into_iter().map(|l| l.replacen("only in A ", &format!("only in {a}:"), 1).replacen("only in B ", &format!("only in {b}:"), 1).replacen("pin only A", &format!("pin only in {a}:"), 1).replacen("pin only B", &format!("pin only in {b}:"), 1).replacen("nets       A ", &format!("nets       {a}: "), 1).replacen("≠ B ", &format!("≠ {b}: "), 1)).collect()
}
