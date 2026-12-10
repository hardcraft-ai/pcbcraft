// SPDX-License-Identifier: Apache-2.0
//! Two schematics compared as circuits: a net renamed is a name, a sheet that holds what the top
//! sheet held is the same circuit, a wire moved to another pin is not.

use pcbcraft::same::{compare, of_schematic};
use pcbcraft::schematic::load;
use std::path::{Path, PathBuf};

const LIB: &str = r#"(lib_symbols (symbol "Device:R" (symbol "R_0_1" (rectangle (start -1 -2.5) (end 1 2.5)))
  (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
                  (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))"#;

/// A resistor standing upright at (x, y): pin 1 at y - 3.81, pin 2 at y + 3.81.
fn r(reference: &str, value: &str, x: f64, y: f64) -> String {
    format!(r#"(symbol (lib_id "Device:R") (at {x} {y} 0) (unit 1) (property "Reference" "{reference}" (at 0 0 0)) (property "Value" "{value}" (at 0 0 0)))"#)
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pcbcraft-same-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn sch(body: &str) -> String {
    format!(r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "top") (paper "A4") {LIB} {body})"#)
}

/// Three resistors in a row: R1.2 – R2.1 by a wire, R2.2 – R3.1 by two labels of one name.
fn flat(label: &str, r3: &str) -> String {
    sch(&format!(
        r#"{} {} {}
  (wire (pts (xy 50 53.81) (xy 50 60))) (wire (pts (xy 50 60) (xy 70 60))) (wire (pts (xy 70 60) (xy 70 66.19)))
  (label "{label}" (at 70 73.81 0)) (label "{label}" (at 90 46.19 0))
  (global_label "IN" (shape input) (at 50 46.19 0)) (global_label "OUT" (shape output) (at 90 53.81 0))"#,
        r("R1", "10k", 50.0, 50.0),
        r("R2", "10k", 70.0, 70.0),
        r(r3, "1k", 90.0, 50.0)
    ))
}

fn write(d: &Path, name: &str, text: &str) -> PathBuf {
    let f = d.join(name);
    std::fs::write(&f, text).unwrap();
    f
}

#[test]
fn a_renamed_net_is_a_name_and_a_moved_wire_is_not() {
    let d = dir("names");
    let a = load(&write(&d, "a.kicad_sch", &flat("MID", "R3")), false).unwrap();
    let b = load(&write(&d, "b.kicad_sch", &flat("TAP", "R3")), false).unwrap();
    let diff = compare(&of_schematic(&a), &of_schematic(&b));
    assert!(diff.same(false), "{diff:?}");
    assert!(!diff.same(true));
    assert_eq!(diff.renamed, vec![("/MID".to_string(), "/TAP".to_string())]);

    // The second MID label moved from R3.1 to R3.2: MID now ends on the other pin of R3, with OUT.
    let moved = flat("MID", "R3").replace(r#"(label "MID" (at 90 46.19 0))"#, r#"(label "MID" (at 90 53.81 0))"#);
    let c = load(&write(&d, "c.kicad_sch", &moved), false).unwrap();
    let diff = compare(&of_schematic(&a), &of_schematic(&c));
    assert!(!diff.same(false));
    assert_eq!(diff.nets.len(), 1, "{diff:?}");
    let m = &diff.nets[0];
    let has = |side: &[(String, Vec<String>)], net: &str, pin: &str| side.iter().any(|(n, p)| n == net && p.contains(&pin.to_string()));
    assert!(has(&m.a, "/MID", "R3.1") && has(&m.a, "(loose)", "R3.2"), "{m:?}");
    assert!(has(&m.b, "OUT", "R3.2") && has(&m.b, "(loose)", "R3.1"), "{m:?}");
}

#[test]
fn values_and_parts_count() {
    let d = dir("parts");
    let a = load(&write(&d, "a.kicad_sch", &flat("MID", "R3")), false).unwrap();
    let b = load(&write(&d, "b.kicad_sch", &flat("MID", "R3").replace(r#""Value" "1k""#, r#""Value" "2k2""#)), false).unwrap();
    let diff = compare(&of_schematic(&a), &of_schematic(&b));
    assert_eq!(diff.values, vec![("R3".to_string(), "1k".to_string(), "2k2".to_string())]);
    assert!(!diff.same(false));
    let c = load(&write(&d, "c.kicad_sch", &flat("MID", "R4")), false).unwrap();
    let diff = compare(&of_schematic(&a), &of_schematic(&c));
    assert_eq!(diff.only_a, vec!["R3".to_string()]);
    assert_eq!(diff.only_b, vec!["R4".to_string()]);
}

#[test]
fn a_part_moved_into_a_sheet_of_its_own_is_the_same_circuit() {
    let d = dir("sheet");
    let a = load(&write(&d, "a.kicad_sch", &flat("MID", "R3")), false).unwrap();
    // R3 in a sheet: MID and OUT come to it through sheet pins and hierarchical labels.
    let top = sch(&format!(
        r#"{} {}
  (wire (pts (xy 50 53.81) (xy 50 60))) (wire (pts (xy 50 60) (xy 70 60))) (wire (pts (xy 70 60) (xy 70 66.19)))
  (label "MID" (at 70 73.81 0)) (global_label "IN" (shape input) (at 50 46.19 0))
  (wire (pts (xy 70 73.81) (xy 150 73.81)))
  (sheet (at 150 40) (size 20 40) (uuid "s1") (property "Sheetname" "load" (at 0 0 0)) (property "Sheetfile" "load.kicad_sch" (at 0 0 0))
    (pin "MID" bidirectional (at 150 73.81 180) (uuid "p1")))"#,
        r("R1", "10k", 50.0, 50.0),
        r("R2", "10k", 70.0, 70.0)
    ));
    let sub = format!(
        r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "sub") (paper "A4") {LIB} {}
  (hierarchical_label "MID" (shape bidirectional) (at 90 46.19 180)) (global_label "OUT" (shape output) (at 90 53.81 0)))"#,
        r("R3", "1k", 90.0, 50.0)
    );
    write(&d, "load.kicad_sch", &sub);
    let b = load(&write(&d, "b.kicad_sch", &top), false).unwrap();
    let diff = compare(&of_schematic(&a), &of_schematic(&b));
    assert!(diff.same(false), "{diff:?}");
}
