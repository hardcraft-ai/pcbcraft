//! A sheet in the form KiCad itself saves it in: the items in KiCad's order and each written as
//! KiCad writes it. A sheet saved so comes back unchanged when KiCad saves it again, and the
//! change the user made there is all that shows between the two.
//!
//! The form is that of KiCad 10. An older file is left as it is: its KiCad is not here to be
//! asked, and it reads what is written.

use crate::sexpr::Sx;

/// The last file version KiCad 9 wrote.
const KICAD_9: u64 = 20250114;

/// Where KiCad 10 puts each kind of item: by kind, and within a kind by uuid.
fn rank(x: &Sx) -> Option<u32> {
    Some(match x.head() {
        "bezier" | "arc" | "circle" | "rectangle" => 0,
        // A line of two points is a line as a wire is; more points make a shape.
        "polyline" => {
            if x.child("pts").map_or(0, |p| p.children("xy").count()) > 2 {
                0
            } else {
                6
            }
        }
        "text" => 1,
        "text_box" => 2,
        "junction" => 3,
        "no_connect" => 4,
        "bus_entry" => 5,
        "wire" | "bus" => 6,
        "image" => 7,
        "table" => 8,
        "label" => 9,
        "global_label" => 10,
        "hierarchical_label" => 11,
        "rule_area" => 12,
        "netclass_flag" => 13,
        "symbol" => 14,
        "sheet" => 15,
        _ => return None,
    })
}

fn uuid(x: &Sx) -> &str {
    x.child("uuid").and_then(|u| u.text(1)).unwrap_or("")
}

fn yes(name: &str, on: bool) -> Sx {
    Sx::list(name, vec![Sx::atom(if on { "yes" } else { "no" })])
}

/// A field: whether it is hidden stands with the field, not in its text effects, and the two
/// switches KiCad 10 added are said.
fn field(p: &mut Sx) {
    let mut hide = false;
    if let Some(e) = p.child_mut("effects").and_then(|e| e.items_mut()) {
        let before = e.len();
        e.retain(|x| !(x.head() == "hide" && x.text(1) != Some("no") || matches!(x, Sx::Atom(a) if a == "hide")));
        hide = e.len() < before;
    }
    let Some(v) = p.items_mut() else { return };
    let Some(mut at) = v.iter().position(|x| x.head() == "at") else { return };
    for (name, on) in [("hide", hide), ("show_name", false), ("do_not_autoplace", false)] {
        match v.iter().position(|x| x.head() == name) {
            Some(i) => at = at.max(i),
            None if name != "hide" || on => {
                at += 1;
                v.insert(at, yes(name, on));
            }
            None => {}
        }
    }
}

fn item(x: &mut Sx) {
    let head = x.head().to_string();
    let Some(v) = x.items_mut() else { return };
    match head.as_str() {
        "symbol" => {
            let has = |v: &[Sx], n: &str| v.iter().any(|x| x.head() == n);
            if !has(v, "body_style") && !has(v, "convert") {
                if let Some(i) = v.iter().position(|x| x.head() == "unit") {
                    v.insert(i + 1, Sx::list("body_style", vec![Sx::num(1.0)]));
                }
            }
            if !has(v, "in_pos_files") {
                if let Some(i) = v.iter().position(|x| x.head() == "on_board") {
                    v.insert(i + 1, yes("in_pos_files", true));
                }
            }
        }
        // A name with no fields has none placed for it.
        "label" | "hierarchical_label" if !v.iter().any(|x| x.head() == "property") => v.retain(|x| x.head() != "fields_autoplaced"),
        _ => {}
    }
    for p in v.iter_mut().filter(|p| p.head() == "property") {
        field(p);
    }
}

/// The sheet as KiCad would save it.
pub fn as_kicad(root: &Sx) -> Sx {
    let mut root = root.clone();
    let version = root.child("version").and_then(|v| v.text(1)).and_then(|t| t.parse::<u64>().ok()).unwrap_or(0);
    if version <= KICAD_9 {
        return root;
    }
    let Some(v) = root.items_mut() else { return root };
    // Said only when there are fonts in the file.
    v.retain(|x| !(x.head() == "embedded_fonts" && x.text(1) == Some("no")));
    // The library symbols by their names.
    if let Some(l) = v.iter_mut().find(|x| x.head() == "lib_symbols").and_then(|l| l.items_mut()) {
        l[1..].sort_by(|a, b| a.text(1).unwrap_or("").cmp(b.text(1).unwrap_or("")));
    }
    let Some(first) = v.iter().position(|x| rank(x).is_some()) else { return root };
    let mut drawn: Vec<Sx> = Vec::new();
    let mut rest: Vec<Sx> = Vec::new();
    let mut at = first;
    for (i, x) in std::mem::take(v).into_iter().enumerate() {
        if rank(&x).is_some() {
            drawn.push(x);
        } else {
            if i < first {
                at = rest.len() + 1;
            }
            rest.push(x);
        }
    }
    drawn.iter_mut().for_each(item);
    // Stable: two items KiCad cannot tell apart stay as they were.
    drawn.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| uuid(a).cmp(uuid(b))));
    let tail = rest.split_off(at.min(rest.len()));
    *v = rest;
    v.extend(drawn);
    v.extend(tail);
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHEET: &str = r#"(kicad_sch (version 20260306) (generator "eeschema") (uuid "r") (lib_symbols (symbol "power:GND") (symbol "Device:R"))
        (symbol (lib_id "Device:R") (at 1 2 0) (unit 1) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (uuid "b")
            (property "Footprint" "" (at 1 2 0) (effects (font (size 1.27 1.27)) (hide yes))))
        (wire (pts (xy 0 0) (xy 1 0)) (uuid "d"))
        (label "A" (at 0 0 0) (fields_autoplaced yes) (effects (font (size 1.27 1.27))) (uuid "a"))
        (wire (pts (xy 1 0) (xy 2 0)) (uuid "c"))
        (junction (at 1 0) (uuid "e"))
        (text "note" (at 5 5 0) (uuid "f"))
        (sheet_instances (path "/" (page "1")))
        (embedded_fonts no))"#;

    #[test]
    fn a_sheet_is_written_as_kicad_10_writes_it() {
        let root = as_kicad(&Sx::parse(SHEET).unwrap());
        let ids: Vec<&str> = root.items().iter().filter(|x| rank(x).is_some()).map(uuid).collect();
        assert_eq!(ids, ["f", "e", "c", "d", "a", "b"], "text, dots, wires by uuid, names, parts");
        assert_eq!(root.items().last().map(|x| x.head()), Some("sheet_instances"));
        let libs: Vec<&str> = root.child("lib_symbols").unwrap().items()[1..].iter().filter_map(|l| l.text(1)).collect();
        assert_eq!(libs, ["Device:R", "power:GND"]);
        let part = root.children("symbol").next().unwrap();
        let heads: Vec<&str> = part.items().iter().skip(1).map(|x| x.head()).collect();
        assert_eq!(heads, ["lib_id", "at", "unit", "body_style", "exclude_from_sim", "in_bom", "on_board", "in_pos_files", "dnp", "uuid", "property"]);
        let field: Vec<&str> = part.child("property").unwrap().items().iter().map(|x| x.head()).filter(|h| !h.is_empty()).collect();
        assert_eq!(field, ["at", "hide", "show_name", "do_not_autoplace", "effects"]);
        assert!(part.child("property").unwrap().child("effects").unwrap().child("hide").is_none());
        assert!(root.child("label").unwrap().child("fields_autoplaced").is_none());
        // Done twice it is the same, and an older file is not touched.
        assert_eq!(as_kicad(&root), root);
        let old = Sx::parse(&SHEET.replace("20260306", "20250114")).unwrap();
        assert_eq!(as_kicad(&old), old);
    }
}
