// SPDX-License-Identifier: Apache-2.0
//! Labels of a net on one sheet drawn again as wires: the wire goes in, one label keeps the name,
//! the circuit stays the same; labels too far apart, of other nets or joining sheets stay.

use pcbcraft::same::{compare, of_schematic};
use pcbcraft::schedit::rewire;
use pcbcraft::schematic::load;
use std::path::PathBuf;

const LIB: &str = r#"(lib_symbols (symbol "Device:R" (symbol "R_0_1" (rectangle (start -1 -2.5) (end 1 2.5)))
  (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
                  (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))"#;

/// A resistor standing upright at (x, y): pin 1 at y - 3.81, pin 2 at y + 3.81.
fn r(reference: &str, x: f64, y: f64) -> String {
    format!(
        r#"(symbol (lib_id "Device:R") (at {x} {y} 0) (unit 1) (uuid "u-{reference}") (property "Reference" "{reference}" (at 0 0 0)) (property "Value" "1k" (at 0 0 0))
  (instances (project "flat" (path "/top" (reference "{reference}") (unit 1)))))"#
    )
}

/// R1.2 and R2.2 on MID by labels 20 mm apart, R3.2 far off on MID too; R1.1 and R2.1 on the
/// global IN by two global labels.
fn flat(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pcbcraft-rewire-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let text = format!(
        r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "top") (paper "A4") {LIB} {} {} {}
  (label "MID" (at 50.8 54.61 0)) (label "MID" (at 71.12 54.61 0)) (label "MID" (at 203.2 135.89 0))
  (global_label "IN" (shape input) (at 50.8 46.99 0)) (global_label "IN" (shape input) (at 71.12 46.99 0)))"#,
        r("R1", 50.8, 50.8),
        r("R2", 71.12, 50.8),
        r("R3", 203.2, 132.08)
    );
    let f = d.join("flat.kicad_sch");
    std::fs::write(&f, text).unwrap();
    f
}

#[test]
fn near_labels_become_a_wire_and_the_far_one_stays() {
    let f = flat("near");
    let before = of_schematic(&load(&f, false).unwrap());
    let done = rewire(&f, None, &[], 50.8, true).unwrap();
    assert_eq!(done.nets.len(), 1, "{:?}", done.nets);
    assert_eq!(done.nets[0].0, "MID");
    assert_eq!(done.nets[0].2, 1, "one label taken");
    assert_eq!(done.left.len(), 1, "the far MID stays: {:?}", done.left);
    let after = load(&f, false).unwrap();
    assert!(compare(&before, &of_schematic(&after)).same(true));
    let text = std::fs::read_to_string(&f).unwrap();
    assert_eq!(text.matches("(label \"MID\"").count(), 2, "{text}");
    assert_eq!(text.matches("(global_label \"IN\"").count(), 2, "global labels stay");
    assert!(text.contains("(wire"), "{text}");
    // Once more: nothing left to do.
    assert!(rewire(&f, None, &[], 50.8, true).unwrap().nets.is_empty());
}

#[test]
fn a_dry_run_writes_nothing_and_other_nets_are_left_alone() {
    let f = flat("dry");
    let text = std::fs::read_to_string(&f).unwrap();
    let done = rewire(&f, None, &[], 50.8, false).unwrap();
    assert_eq!(done.nets.len(), 1);
    assert_eq!(std::fs::read_to_string(&f).unwrap(), text);
    let done = rewire(&f, None, &["OTHER".to_string()], 50.8, true).unwrap();
    assert!(done.nets.is_empty());
    assert_eq!(std::fs::read_to_string(&f).unwrap(), text);
}

#[test]
fn labels_further_apart_than_the_longest_wire_stay() {
    let f = flat("short");
    let done = rewire(&f, None, &[], 10.0, true).unwrap();
    assert!(done.nets.is_empty(), "{:?}", done.nets);
    assert_eq!(done.left.len(), 1);
}

#[test]
fn what_came_touching_what_stood_is_said_with_its_place() {
    use pcbcraft::schematic::touches;
    let d = std::env::temp_dir().join(format!("pcbcraft-touch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    // R1.2 on X by a stub and a label; R2.2 on a wire running left to 55.88. After: the label
    // stands on that wire's run.
    let sheet = |label_x: f64| {
        format!(
            r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "top") (paper "A4") {LIB} {} {}
  (wire (pts (xy 50.8 54.61) (xy 50.8 57.15))) (wire (pts (xy 50.8 57.15) ({label_x} 57.15))) (label "X" (at {label_x} 57.15 0))
  (wire (pts (xy 81.28 54.61) (xy 81.28 59.69))) (wire (pts (xy 81.28 59.69) (xy 55.88 59.69))))"#,
            r("R1", 50.8, 50.8),
            r("R2", 81.28, 50.8)
        )
        .replace("({label_x} 57.15)", &format!("(xy {label_x} 57.15)"))
    };
    let a = d.join("before.kicad_sch");
    let b = d.join("after.kicad_sch");
    std::fs::write(&a, sheet(53.34)).unwrap();
    // After: the stub runs down to the other wire and the label sits on it.
    std::fs::write(&b, sheet(53.34).replace("(wire (pts (xy 50.8 57.15) (xy 53.34 57.15)))", "(wire (pts (xy 50.8 57.15) (xy 50.8 59.69)))").replace("(label \"X\" (at 53.34 57.15 0))", "(label \"X\" (at 60.96 59.69 0))")).unwrap();
    let before = load(&a, false).unwrap();
    let after = load(&b, false).unwrap();
    let path = after.sheets[0].path.clone();
    let t = touches(&before, &after, &path, &[], 4);
    assert!(t.iter().any(|l| l.starts_with("at (60.96, 59.69): label X meets a wire")), "{t:?}");
}
