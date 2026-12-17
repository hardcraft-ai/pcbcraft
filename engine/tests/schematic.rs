// SPDX-License-Identifier: Apache-2.0
//! Reading a schematic: symbols turned on the page, wires, global labels and a sheet inside
//! another joined through its sheet pin.

use pcbcraft::schematic::{load, loose_pins, Schematic};

const LIB: &str = r#"(lib_symbols (symbol "Device:R" (symbol "R_0_1" (rectangle (start -1 -2.5) (end 1 2.5)))
  (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
                  (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))"#;

fn r(reference: &str, x: f64, y: f64, rot: f64) -> String {
    format!(r#"(symbol (lib_id "Device:R") (at {x} {y} {rot}) (unit 1) (property "Reference" "{reference}" (at 0 0 0)) (property "Value" "10k" (at 0 0 0)))"#)
}

fn net_of(s: &Schematic, part: &str, pin: &str) -> String {
    let p = s.sheets.iter().flat_map(|sh| &sh.symbols).find(|y| y.reference == part).unwrap();
    s.nets[p.pins.iter().find(|q| q.number == pin).unwrap().net].clone()
}

#[test]
fn nets_run_through_wires_labels_and_sheets() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-sch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // R1 upright at (100, 50): pins at y 46.19 and 53.81. R2 turned a quarter: pins at x 116.19 and 123.81.
    let top = format!(
        r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "top") (paper "A4") {LIB} {} {}
  (wire (pts (xy 100 53.81) (xy 110 53.81))) (wire (pts (xy 110 53.81) (xy 110 50))) (wire (pts (xy 110 50) (xy 116.19 50)))
  (wire (pts (xy 123.81 50) (xy 150 50)))
  (global_label "OUT" (shape output) (at 100 46.19 90))
  (sheet (at 150 40) (size 20 20) (uuid "s1") (property "Sheetname" "sub" (at 0 0 0)) (property "Sheetfile" "sub.kicad_sch" (at 0 0 0))
    (pin "IN" input (at 150 50 180) (uuid "p1"))))"#,
        r("R1", 100.0, 50.0, 0.0),
        r("R2", 120.0, 50.0, 90.0)
    );
    let sub = format!(
        r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "sub") (paper "A4") {LIB} {}
  (hierarchical_label "IN" (shape input) (at 60 30 180))
  (global_label "OUT" (shape input) (at 60 37.62 270)))"#,
        r("R3", 60.0, 33.81, 0.0)
    );
    let file = dir.join("top.kicad_sch");
    std::fs::write(&file, top).unwrap();
    std::fs::write(dir.join("sub.kicad_sch"), sub).unwrap();

    let s = load(&file, false).unwrap();
    assert_eq!(s.sheets.len(), 2);
    assert_eq!(s.sheets[1].names, vec!["sub".to_string()]);
    assert_eq!(s.sheets[1].path, "/top/s1");
    // Through three wires to the turned resistor.
    assert_eq!(net_of(&s, "R1", "2"), net_of(&s, "R2", "1"));
    // Down into the sheet through its pin.
    assert_eq!(net_of(&s, "R2", "2"), net_of(&s, "R3", "1"));
    // Across by the global label, named by it.
    assert_eq!(net_of(&s, "R1", "1"), "OUT");
    assert_eq!(net_of(&s, "R3", "2"), "OUT");
    // Three nets, all different.
    let mut all = vec![net_of(&s, "R1", "2"), net_of(&s, "R2", "2"), net_of(&s, "R1", "1")];
    all.sort();
    all.dedup();
    assert_eq!(all.len(), 3, "{all:?}");
    assert!(loose_pins(&s).is_empty(), "{:?}", loose_pins(&s));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_pin_of_type_no_connect_is_not_loose() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-sch-nc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // A module with one pin meant to be left open (type no_connect) and one plain pin, both bare.
    let lib = r#"(lib_symbols (symbol "M:Mod" (symbol "Mod_1_1"
  (pin no_connect line (at -5.08 0 0) (length 2.54) (name "NC") (number "1"))
  (pin passive line (at 5.08 0 180) (length 2.54) (name "A") (number "2")))))"#;
    let top = format!(
        r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "top") (paper "A4") {lib}
  (symbol (lib_id "M:Mod") (at 100 50 0) (unit 1) (property "Reference" "U1" (at 0 0 0)) (property "Value" "Mod" (at 0 0 0))))"#
    );
    let file = dir.join("top.kicad_sch");
    std::fs::write(&file, top).unwrap();
    let s = load(&file, false).unwrap();
    let loose: Vec<String> = loose_pins(&s).into_iter().map(|(_, r, p)| format!("{r}.{p}")).collect();
    assert_eq!(loose, vec!["U1.2".to_string()]);
    std::fs::remove_dir_all(&dir).ok();
}
