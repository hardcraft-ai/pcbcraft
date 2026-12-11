// SPDX-License-Identifier: Apache-2.0
//! Design variants: one board, several ways of fitting it. A variant leaves parts unfitted or
//! fits them, keeps them out of the bill of materials or the placement file, or gives them another
//! value or field. The copper is the same for all.
//!
//! Kept as KiCad 10 keeps them, so that KiCad shows and changes them too: on the board a list of
//! the variants at the top, `(variants (variant (name "Lite")))`, and in each footprint what a
//! variant changes on it, `(variant (name "Lite") (dnp yes) (exclude_from_bom yes) (field (name
//! "Value") (value "0R")))`; in the schematic the same in each symbol's instance, beside its
//! reference, with `in_bom` and `in_pos_files` for the board's `exclude_from_…`. PCBCraft writes
//! both, so that updating the board from the schematic does not lose them.

use crate::board::{Board, PartVariant};
use crate::kicad::Doc;
use crate::sexpr::Sx;
use std::path::{Path, PathBuf};

fn yes(s: &Sx) -> Option<bool> {
    match s.text(1)? {
        "yes" | "true" => Some(true),
        "no" | "false" => Some(false),
        _ => None,
    }
}

fn name_of(v: &Sx) -> Option<&str> {
    v.child("name").and_then(|n| n.text(1))
}

/// What the variants change on a footprint or a symbol's instance.
pub fn of_node(node: &Sx) -> Vec<PartVariant> {
    node.children("variant")
        .filter_map(|v| {
            let name = name_of(v)?.to_string();
            let not = |b: Option<bool>| b.map(|b| !b);
            Some(PartVariant {
                name,
                dnp: v.child("dnp").and_then(yes),
                in_bom: v.child("in_bom").and_then(yes).or_else(|| not(v.child("exclude_from_bom").and_then(yes))),
                in_pos: v.child("in_pos_files").and_then(yes).or_else(|| not(v.child("exclude_from_pos_files").and_then(yes))),
                fields: v
                    .children("field")
                    .filter_map(|f| Some((f.child("name")?.text(1)?.to_string(), f.child("value").and_then(|x| x.text(1)).unwrap_or("").to_string())))
                    .collect(),
            })
        })
        .collect()
}

/// The board's variants by name, as its list at the top says.
pub fn names_of(root: &Sx) -> Vec<String> {
    root.child("variants").map(|vs| vs.children("variant").filter_map(name_of).map(String::from).collect()).unwrap_or_default()
}

/// Every variant the board knows: its list, and any a part names that the list lacks.
pub fn all(board: &Board) -> Vec<String> {
    let mut v = board.variants.clone();
    for p in &board.parts {
        for pv in &p.variants {
            if !v.iter().any(|n| n.eq_ignore_ascii_case(&pv.name)) {
                v.push(pv.name.clone());
            }
        }
    }
    v
}

/// The variant asked for by its name as the board writes it; the default one is "" (or "default").
pub fn find(board: &Board, name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.eq_ignore_ascii_case("default") {
        return Ok(String::new());
    }
    let known = all(board);
    known.iter().find(|n| n.eq_ignore_ascii_case(name)).cloned().ok_or_else(|| {
        if known.is_empty() {
            format!("the board has no variant {name}: it has none but the default (pcbcraft variant BOARD {name} --add)")
        } else {
            format!("the board has no variant {name}: it has {}", known.join(", "))
        }
    })
}

/// The board as fitted in a variant: each part's own attributes and fields with what the variant
/// changes. The default variant is the board as it is.
pub fn apply(board: &Board, name: &str) -> Result<Board, String> {
    let name = find(board, name)?;
    let mut b = board.clone();
    if name.is_empty() {
        return Ok(b);
    }
    let set = |attrs: &mut Vec<String>, attr: &str, on: bool| {
        attrs.retain(|a| a != attr);
        if on {
            attrs.push(attr.to_string());
        }
    };
    for p in &mut b.parts {
        let Some(v) = p.variants.iter().find(|v| v.name.eq_ignore_ascii_case(&name)).cloned() else { continue };
        if let Some(d) = v.dnp {
            set(&mut p.attrs, "dnp", d);
        }
        if let Some(i) = v.in_bom {
            set(&mut p.attrs, "exclude_from_bom", !i);
        }
        if let Some(i) = v.in_pos {
            set(&mut p.attrs, "exclude_from_pos_files", !i);
        }
        for (k, val) in v.fields {
            if k.eq_ignore_ascii_case("Value") {
                p.value = val;
            } else if let Some(f) = p.fields.iter_mut().find(|f| f.0.eq_ignore_ascii_case(&k)) {
                f.1 = val;
            } else {
                p.fields.push((k, val));
            }
        }
    }
    Ok(b)
}

/// What a variant does differently from the default, part by part, in words: "J5 not fitted",
/// "R12 value 0R".
pub fn differences(board: &Board, name: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for p in &board.parts {
        let Some(v) = p.variants.iter().find(|v| v.name.eq_ignore_ascii_case(name)) else { continue };
        let mut said = Vec::new();
        if let Some(d) = v.dnp {
            if d != p.has_attr("dnp") {
                said.push(if d { "not fitted".to_string() } else { "fitted".to_string() });
            }
        }
        if let Some(i) = v.in_bom {
            if i == p.has_attr("exclude_from_bom") {
                said.push(if i { "in the BOM".into() } else { "out of the BOM".into() });
            }
        }
        if let Some(i) = v.in_pos {
            if i == p.has_attr("exclude_from_pos_files") {
                said.push(if i { "in the placement file".into() } else { "out of the placement file".into() });
            }
        }
        for (k, val) in &v.fields {
            let own = if k.eq_ignore_ascii_case("Value") { Some(p.value.as_str()) } else { p.field(k) };
            if own != Some(val.as_str()) {
                said.push(format!("{} {val}", k.to_lowercase()));
            }
        }
        if !said.is_empty() {
            out.push((p.refdes.clone(), said.join(", ")));
        }
    }
    out.sort_by_key(|x| crate::fab::ref_key(&x.0));
    out
}

/// A change asked of the parts in a variant; None leaves that as it is.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub dnp: Option<bool>,
    pub in_bom: Option<bool>,
    pub in_pos: Option<bool>,
    pub fields: Vec<(String, String)>,
}

impl Change {
    fn onto(&self, v: &mut PartVariant) {
        v.dnp = self.dnp.or(v.dnp);
        v.in_bom = self.in_bom.or(v.in_bom);
        v.in_pos = self.in_pos.or(v.in_pos);
        for (k, val) in &self.fields {
            match v.fields.iter_mut().find(|f| f.0.eq_ignore_ascii_case(k)) {
                Some(f) => f.1 = val.clone(),
                None => v.fields.push((k.clone(), val.clone())),
            }
        }
    }
}

fn yn(b: bool) -> Sx {
    Sx::atom(if b { "yes" } else { "no" })
}

/// A part's variant as the board writes it, or as the schematic does (`sch`).
fn node(v: &PartVariant, sch: bool) -> Sx {
    let mut items = vec![Sx::list("name", vec![Sx::str(v.name.clone())])];
    if let Some(d) = v.dnp {
        items.push(Sx::list("dnp", vec![yn(d)]));
    }
    if sch {
        if let Some(i) = v.in_bom {
            items.push(Sx::list("in_bom", vec![yn(i)]));
        }
        if let Some(i) = v.in_pos {
            items.push(Sx::list("in_pos_files", vec![yn(i)]));
        }
    } else {
        if let Some(i) = v.in_bom {
            items.push(Sx::list("exclude_from_bom", vec![yn(!i)]));
        }
        if let Some(i) = v.in_pos {
            items.push(Sx::list("exclude_from_pos_files", vec![yn(!i)]));
        }
    }
    for (k, val) in &v.fields {
        items.push(Sx::list("field", vec![Sx::list("name", vec![Sx::str(k.clone())]), Sx::list("value", vec![Sx::str(val.clone())])]));
    }
    Sx::list("variant", items)
}

/// Put a part's variant into a footprint or an instance in place of the one of that name; an empty
/// one is taken out.
fn put(owner: &mut Sx, v: &PartVariant, sch: bool) {
    let Some(items) = owner.items_mut() else { return };
    let empty = v.dnp.is_none() && v.in_bom.is_none() && v.in_pos.is_none() && v.fields.is_empty();
    let at = items.iter().position(|c| c.head() == "variant" && name_of(c).is_some_and(|n| n.eq_ignore_ascii_case(&v.name)));
    match (at, empty) {
        (Some(i), true) => {
            items.remove(i);
        }
        (Some(i), false) => items[i] = node(v, sch),
        (None, false) => items.push(node(v, sch)),
        (None, true) => {}
    }
}

fn drop_named(owner: &mut Sx, name: &str) -> bool {
    let Some(items) = owner.items_mut() else { return false };
    let n = items.len();
    items.retain(|c| !(c.head() == "variant" && name_of(c).is_some_and(|x| x.eq_ignore_ascii_case(name))));
    items.len() != n
}

fn rename_named(owner: &mut Sx, old: &str, new: &str) {
    if let Some(items) = owner.items_mut() {
        for c in items.iter_mut().filter(|c| c.head() == "variant" && name_of(c).is_some_and(|x| x.eq_ignore_ascii_case(old))) {
            if let Some(n) = c.child_mut("name") {
                *n = Sx::list("name", vec![Sx::str(new.to_string())]);
            }
        }
    }
}

/// A variant's name: what KiCad takes (not empty, not the default's, no quotes or slashes).
pub fn check_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() || n.eq_ignore_ascii_case("default") || n.contains(['"', '/', '\\']) || n.chars().any(char::is_control) {
        return Err(format!("'{name}' is no name for a variant: a word or a few, not \"default\""));
    }
    Ok(n.to_string())
}

// ---------------------------------------------------------------------------------------------
// The board

/// Add a variant to the board's list; with `from`, every part changes in it as in that one.
pub fn add(board: &mut Board, doc: &mut Doc, name: &str, from: Option<&str>) -> Result<String, String> {
    let name = check_name(name)?;
    if all(board).iter().any(|n| n.eq_ignore_ascii_case(&name)) {
        return Err(format!("the board has a variant {name} already"));
    }
    let from = match from {
        Some(f) => Some(find(board, f)?).filter(|f| !f.is_empty()),
        None => None,
    };
    let items = doc.root.items_mut().ok_or("bad board file")?;
    let entry = Sx::list("variant", vec![Sx::list("name", vec![Sx::str(name.clone())])]);
    match items.iter_mut().find(|c| c.head() == "variants") {
        Some(vs) => vs.items_mut().ok_or("bad board file")?.push(entry),
        None => {
            // Where KiCad puts it: after the nets, before the footprints.
            let at = items.iter().position(|c| matches!(c.head(), "footprint" | "module")).unwrap_or(items.len());
            items.insert(at, Sx::list("variants", vec![entry]));
            // The footprints moved one place on in the tree.
            doc.reindex();
        }
    }
    board.variants.push(name.clone());
    if let Some(f) = from {
        for i in 0..board.parts.len() {
            if let Some(v) = board.parts[i].variants.iter().find(|v| v.name.eq_ignore_ascii_case(&f)).cloned() {
                let v = PartVariant { name: name.clone(), ..v };
                if let Some(fp) = doc.part_node_mut(i) {
                    put(fp, &v, false);
                }
                board.parts[i].variants.push(v);
            }
        }
    }
    Ok(name)
}

/// Take a variant out of the board: its list and every part.
pub fn remove(board: &mut Board, doc: &mut Doc, name: &str) -> Result<String, String> {
    let name = find(board, name)?;
    if name.is_empty() {
        return Err("the default variant stays: it is the board as it is".into());
    }
    if let Some(items) = doc.root.items_mut() {
        if let Some(vs) = items.iter_mut().find(|c| c.head() == "variants") {
            drop_named(vs, &name);
        }
        // A list with none left goes too, as KiCad leaves none.
        let n = items.len();
        items.retain(|c| !(c.head() == "variants" && c.children("variant").next().is_none()));
        if items.len() != n {
            doc.reindex();
        }
    }
    board.variants.retain(|n| !n.eq_ignore_ascii_case(&name));
    for i in 0..board.parts.len() {
        if let Some(fp) = doc.part_node_mut(i) {
            drop_named(fp, &name);
        }
        board.parts[i].variants.retain(|v| !v.name.eq_ignore_ascii_case(&name));
    }
    Ok(name)
}

/// Rename a variant on the board.
pub fn rename(board: &mut Board, doc: &mut Doc, old: &str, new: &str) -> Result<(String, String), String> {
    let old = find(board, old)?;
    let new = check_name(new)?;
    if old.is_empty() {
        return Err("the default variant keeps its name".into());
    }
    if all(board).iter().any(|n| n.eq_ignore_ascii_case(&new) && !n.eq_ignore_ascii_case(&old)) {
        return Err(format!("the board has a variant {new} already"));
    }
    if let Some(vs) = doc.root.items_mut().and_then(|items| items.iter_mut().find(|c| c.head() == "variants")) {
        rename_named(vs, &old, &new);
    }
    for n in board.variants.iter_mut().filter(|n| n.eq_ignore_ascii_case(&old)) {
        *n = new.clone();
    }
    for i in 0..board.parts.len() {
        if let Some(fp) = doc.part_node_mut(i) {
            rename_named(fp, &old, &new);
        }
        for v in board.parts[i].variants.iter_mut().filter(|v| v.name.eq_ignore_ascii_case(&old)) {
            v.name = new.clone();
        }
    }
    Ok((old, new))
}

/// Fit or leave out parts in the default variant: the parts themselves (`dnp` on the footprint, and
/// on the symbol by `to_schematic` with them named in `own`).
pub fn set_default(board: &mut Board, doc: &mut Doc, refs: &[String], dnp: bool) -> Result<Vec<String>, String> {
    let mut done = Vec::new();
    for r in refs {
        let idx: Vec<usize> = board.parts.iter().enumerate().filter(|(_, p)| p.refdes == *r).map(|(i, _)| i).collect();
        if idx.is_empty() {
            return Err(format!("no part {r} on the board"));
        }
        for i in idx {
            let p = &mut board.parts[i];
            p.attrs.retain(|a| a != "dnp");
            if dnp {
                p.attrs.push("dnp".into());
            }
            let attrs = p.attrs.clone();
            if let Some(items) = doc.part_node_mut(i).and_then(|fp| fp.items_mut()) {
                let attr = Sx::list("attr", attrs.iter().map(|a| Sx::atom(a.clone())).collect());
                match items.iter().position(|c| c.head() == "attr") {
                    Some(k) if attrs.is_empty() => {
                        items.remove(k);
                    }
                    Some(k) => items[k] = attr,
                    None if !attrs.is_empty() => {
                        let at = items.iter().position(|c| matches!(c.head(), "fp_line" | "fp_rect" | "fp_circle" | "fp_arc" | "fp_poly" | "fp_text" | "pad")).unwrap_or(items.len());
                        items.insert(at, attr);
                    }
                    None => {}
                }
            }
        }
        done.push(r.clone());
    }
    Ok(done)
}

/// Change parts in a variant. Returns the references changed.
pub fn set(board: &mut Board, doc: &mut Doc, name: &str, refs: &[String], change: &Change) -> Result<Vec<String>, String> {
    let name = find(board, name)?;
    if name.is_empty() {
        return match (change.dnp, change.fields.is_empty() && change.in_bom.is_none() && change.in_pos.is_none()) {
            (Some(d), true) => set_default(board, doc, refs, d),
            _ => Err("in the default variant only fitted or not: a value of the part itself is changed with pcbcraft schematic set REF --value V".into()),
        };
    }
    let mut done = Vec::new();
    for r in refs {
        let idx: Vec<usize> = board.parts.iter().enumerate().filter(|(_, p)| p.refdes == *r).map(|(i, _)| i).collect();
        if idx.is_empty() {
            return Err(format!("no part {r} on the board"));
        }
        for i in idx {
            let mut v = board.parts[i].variants.iter().find(|v| v.name.eq_ignore_ascii_case(&name)).cloned().unwrap_or(PartVariant { name: name.clone(), ..Default::default() });
            change.onto(&mut v);
            if let Some(fp) = doc.part_node_mut(i) {
                put(fp, &v, false);
            }
            let p = &mut board.parts[i];
            p.variants.retain(|x| !x.name.eq_ignore_ascii_case(&name));
            p.variants.push(v);
        }
        done.push(r.clone());
    }
    Ok(done)
}

// ---------------------------------------------------------------------------------------------
// The schematic

/// The schematic's files, the root first.
fn sheet_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let s = crate::schematic::load(root, false)?;
    let mut files: Vec<PathBuf> = Vec::new();
    for sh in &s.sheets {
        if !files.contains(&sh.file) {
            files.push(sh.file.clone());
        }
    }
    Ok(files)
}

/// Bring the schematic beside the board in step with the board's variants: each symbol instance
/// gets the variants of the footprint with its reference, as the schematic writes them. Returns
/// the files written; none when the board has no schematic.
pub fn to_schematic(board: &Board, board_path: &Path, gone: &[String]) -> Result<Vec<PathBuf>, String> {
    to_schematic_with(board, board_path, gone, &[])
}

/// The same, and the parts named in `own` get their own fitting (the symbol's `dnp`) from the board.
pub fn to_schematic_with(board: &Board, board_path: &Path, gone: &[String], own: &[String]) -> Result<Vec<PathBuf>, String> {
    let root = board_path.with_extension("kicad_sch");
    if !root.is_file() {
        return Ok(Vec::new());
    }
    let names = all(board);
    let mut written = Vec::new();
    for file in sheet_files(&root)? {
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let mut tree = Sx::parse(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        let mut changed = false;
        for sym in tree.items_mut().into_iter().flatten().filter(|c| c.head() == "symbol") {
            let named: Vec<String> = sym.children("instances").flat_map(|i| i.children("project")).flat_map(|p| p.children("path")).filter_map(|p| p.child("reference").and_then(|r| r.text(1)).map(String::from)).collect();
            if let Some(r) = named.iter().find(|r| own.contains(r)) {
                if let Some(p) = board.parts.iter().find(|p| &p.refdes == r) {
                    let want = Sx::list("dnp", vec![yn(p.has_attr("dnp"))]);
                    if let Some(items) = sym.items_mut() {
                        match items.iter().position(|c| c.head() == "dnp") {
                            Some(k) if items[k] != want => {
                                items[k] = want;
                                changed = true;
                            }
                            Some(_) => {}
                            None => {
                                let at = items.iter().position(|c| matches!(c.head(), "uuid" | "property")).unwrap_or(items.len());
                                items.insert(at, want);
                                changed = true;
                            }
                        }
                    }
                }
            }
            for proj in sym.items_mut().into_iter().flatten().filter(|c| c.head() == "instances").flat_map(|c| c.items_mut().into_iter().flatten()).filter(|c| c.head() == "project") {
                for path in proj.items_mut().into_iter().flatten().filter(|c| c.head() == "path") {
                    let Some(r) = path.child("reference").and_then(|r| r.text(1)).map(String::from) else { continue };
                    for g in gone {
                        changed |= drop_named(path, g);
                    }
                    let Some(p) = board.parts.iter().find(|p| p.refdes == r) else { continue };
                    let before = of_node(path);
                    for n in &names {
                        let want = p.variants.iter().find(|v| v.name.eq_ignore_ascii_case(n)).cloned().unwrap_or(PartVariant { name: n.clone(), ..Default::default() });
                        let had = before.iter().find(|v| v.name.eq_ignore_ascii_case(n));
                        if had != Some(&want) && !(had.is_none() && want == PartVariant { name: n.clone(), ..Default::default() }) {
                            put(path, &want, true);
                            changed = true;
                        }
                    }
                }
            }
        }
        if changed {
            crate::changes::not_open(&file)?;
            std::fs::write(&file, crate::schedit::kicad_text(&tree, &text)).map_err(|e| format!("{}: {e}", file.display()))?;
            written.push(file);
        }
    }
    Ok(written)
}

/// The variants the schematic gives its symbols, by reference: what an update of the board from
/// the schematic carries over.
pub fn of_schematic(root: &Path) -> Result<std::collections::HashMap<String, Vec<PartVariant>>, String> {
    let mut out = std::collections::HashMap::new();
    for file in sheet_files(root)? {
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let tree = Sx::parse(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        for sym in tree.children("symbol") {
            for path in sym.children("instances").flat_map(|i| i.children("project")).flat_map(|p| p.children("path")) {
                if let Some(r) = path.child("reference").and_then(|r| r.text(1)) {
                    let vs = of_node(path);
                    if !vs.is_empty() {
                        out.insert(r.to_string(), vs);
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Write a variant's fitting into the board file's tree: each part's attributes, value and fields
/// as `apply` gave them. A copy of the board written so is the variant, for whatever reads the
/// file (KiCad's exports, PCBCraft's own).
pub fn into_doc(fitted: &Board, doc: &mut Doc, name: &str) {
    for (i, p) in fitted.parts.iter().enumerate() {
        let Some(v) = p.variants.iter().find(|v| v.name.eq_ignore_ascii_case(name)) else { continue };
        if let Some(fp) = doc.part_node_mut(i) {
            if let Some(items) = fp.items_mut() {
                let attr = Sx::list("attr", p.attrs.iter().map(|a| Sx::atom(a.clone())).collect());
                match items.iter().position(|c| c.head() == "attr") {
                    Some(k) if p.attrs.is_empty() => {
                        items.remove(k);
                    }
                    Some(k) => items[k] = attr,
                    None if !p.attrs.is_empty() => {
                        let at = items.iter().position(|c| matches!(c.head(), "fp_line" | "fp_rect" | "fp_circle" | "fp_arc" | "fp_poly" | "fp_text" | "pad")).unwrap_or(items.len());
                        items.insert(at, attr);
                    }
                    None => {}
                }
            }
        }
        doc.set_field(i, "Value", &p.value);
        for (k, _) in &v.fields {
            if !k.eq_ignore_ascii_case("Value") {
                if let Some(val) = p.field(k) {
                    doc.set_field(i, k, val);
                }
            }
        }
    }
}

/// Is the file written by KiCad 9 or older? Its design variants are KiCad 10's: once they are in,
/// only KiCad 10 opens it.
pub fn before_kicad10(file: &Path) -> bool {
    let head: String = std::fs::read_to_string(file).unwrap_or_default().chars().take(200).collect();
    head.split("(version").nth(1).and_then(|r| r.trim_start().split(|c: char| !c.is_ascii_digit()).next()).and_then(|n| n.parse::<u64>().ok()).is_some_and(|v| v < 20250200)
}

/// Carry the schematic's variants over to the board's tree, as KiCad's update of the board from its
/// schematic does: each footprint gets those of the symbol with its reference, and the board's list
/// every name. Nothing is touched when the schematic has no variants at all.
pub fn from_schematic(root: &mut Sx, schematic: &Path) -> Result<usize, String> {
    let of = of_schematic(schematic)?;
    if of.is_empty() {
        return Ok(0);
    }
    let mut names: Vec<String> = Vec::new();
    for vs in of.values() {
        for v in vs {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(&v.name)) {
                names.push(v.name.clone());
            }
        }
    }
    let mut changed = 0;
    let items = root.items_mut().ok_or("bad board file")?;
    for fp in items.iter_mut().filter(|c| matches!(c.head(), "footprint" | "module")) {
        let r = fp.children("property").find(|p| p.prop_name() == Some("Reference")).and_then(|p| p.prop_value()).unwrap_or("").to_string();
        let want = of.get(&r).cloned().unwrap_or_default();
        if of_node(fp) == want {
            continue;
        }
        if let Some(fi) = fp.items_mut() {
            fi.retain(|c| c.head() != "variant");
            fi.extend(want.iter().map(|v| node(v, false)));
        }
        changed += 1;
    }
    let have = names_of(root);
    let items = root.items_mut().ok_or("bad board file")?;
    for n in names.iter().filter(|n| !have.iter().any(|h| h.eq_ignore_ascii_case(n))) {
        let entry = Sx::list("variant", vec![Sx::list("name", vec![Sx::str(n.clone())])]);
        match items.iter_mut().find(|c| c.head() == "variants").and_then(|v| v.items_mut()) {
            Some(vs) => vs.push(entry),
            None => {
                let at = items.iter().position(|c| matches!(c.head(), "footprint" | "module")).unwrap_or(items.len());
                items.insert(at, Sx::list("variants", vec![entry]));
            }
        }
        changed += 1;
    }
    Ok(changed)
}

/// A link a variant cuts: a part left out in it (a 0 Ω bridge, a series resistor, a jumper) that was
/// the only way from a net to the rest of the board, so that the net reaches no more than one part.
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    /// The variant; "" is the default.
    pub variant: String,
    pub part: String,
    pub net: String,
    /// The one part the net still reaches, if any.
    pub left: Option<String>,
}

impl Cut {
    pub fn say(&self) -> String {
        let v = if self.variant.is_empty() { "the default".to_string() } else { self.variant.clone() };
        match &self.left {
            Some(l) => format!("{} left out in {v}: the net {} reaches only {l} then", self.part, self.net),
            None => format!("{} left out in {v}: the net {} reaches no part then", self.part, self.net),
        }
    }
}

/// The links each variant (and the default) cuts. A part of two pads on two nets that is not
/// fitted cuts a net when the net reached two parts or more with every part fitted, and reaches one
/// or none in the variant.
pub fn cuts(board: &Board) -> Vec<Cut> {
    use crate::board::NO_NET;
    let mut out = Vec::new();
    for v in std::iter::once(String::new()).chain(all(board)) {
        let Ok(fitted) = apply(board, &v) else { continue };
        for (i, p) in fitted.parts.iter().enumerate() {
            if crate::fab::fitted(p) || p.has_attr("board_only") {
                continue;
            }
            let mut nets: Vec<usize> = p.pads.iter().map(|d| d.net).filter(|&n| n != NO_NET).collect();
            nets.sort();
            nets.dedup();
            if p.pads.len() != 2 || nets.len() != 2 {
                continue;
            }
            for &n in &nets {
                let on = |q: &crate::board::Part| q.pads.iter().any(|d| d.net == n);
                let with_all = board.parts.iter().enumerate().filter(|(k, q)| *k != i && on(q) && !q.has_attr("board_only")).count();
                let still: Vec<&str> = fitted.parts.iter().filter(|q| on(q) && crate::fab::fitted(q)).map(|q| q.refdes.as_str()).collect();
                if with_all >= 1 && still.len() <= 1 {
                    let net = fitted.nets.get(n).cloned().unwrap_or_default();
                    out.push(Cut { variant: v.clone(), part: p.refdes.clone(), net, left: still.first().map(|s| s.to_string()) });
                }
            }
        }
    }
    out
}
