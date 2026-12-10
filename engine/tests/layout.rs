// SPDX-License-Identifier: Apache-2.0
//! A sheet's page put in order: the hierarchical labels out at an edge with a wire, the smallest
//! paper, the drawing in its middle; the circuit the same, and a second run changes nothing.

use pcbcraft::same::{compare, of_schematic};
use pcbcraft::schedit::layout;
use pcbcraft::schematic::load;
use std::path::PathBuf;

const LIB: &str = r#"(lib_symbols (symbol "Device:R" (symbol "R_0_1" (rectangle (start -1 -2.5) (end 1 2.5)))
  (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
                  (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))"#;

/// A resistor standing upright at (x, y): pin 1 at y - 3.81, pin 2 at y + 3.81.
fn r(reference: &str, x: f64, y: f64) -> String {
    format!(
        r#"(symbol (lib_id "Device:R") (at {x} {y} 0) (unit 1) (uuid "u-{reference}") (property "Reference" "{reference}" (at {} {y} 0)) (property "Value" "1k" (at {} {} 0))
  (instances (project "flat" (path "/top" (reference "{reference}") (unit 1)))))"#,
        x + 2.54,
        x + 2.54,
        y + 2.54
    )
}

/// R1 and R2 in a row on A3, far from its middle, R1.2 joined to R2.1 by a wire between them; a hierarchical label at
/// R1.1 facing left and one at R2.2 facing right, beside the parts.
fn sheet(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pcbcraft-layout-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let text = format!(
        r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "top") (paper "A3") {LIB} {} {}
  (wire (pts (xy 50.8 54.61) (xy 60.96 54.61))) (wire (pts (xy 60.96 54.61) (xy 60.96 46.99))) (wire (pts (xy 60.96 46.99) (xy 71.12 46.99)))
  (hierarchical_label "IN" (shape input) (at 50.8 46.99 180) (effects (font (size 1.27 1.27)) (justify right)) (uuid "h-in"))
  (hierarchical_label "OUT" (shape output) (at 71.12 54.61 0) (effects (font (size 1.27 1.27)) (justify left)) (uuid "h-out")))"#,
        r("R1", 50.8, 50.8),
        r("R2", 71.12, 50.8)
    );
    let f = d.join("sheet.kicad_sch");
    std::fs::write(&f, text).unwrap();
    f
}

fn at_of(text: &str, label: &str) -> (f64, f64) {
    let i = text.find(&format!("(hierarchical_label \"{label}\"")).unwrap();
    let a = text[i..].find("(at ").unwrap() + i + 4;
    let v: Vec<f64> = text[a..].split_whitespace().take(2).map(|s| s.trim_end_matches(')').parse().unwrap()).collect();
    (v[0], v[1])
}

#[test]
fn ports_go_to_the_edges_and_the_drawing_to_the_middle_of_a_smaller_paper() {
    let f = sheet("edges");
    let before = of_schematic(&load(&f, false).unwrap());
    let done = layout(&f, None, None, true, 127.0, true).unwrap();
    assert_eq!(done.paper, ("A3".to_string(), "A4".to_string()));
    assert_eq!(done.ports.len(), 2, "{:?} {:?}", done.ports, done.stayed);
    assert!(done.moved.0 > 50.0, "to the middle of the page: {:?}", done.moved);
    let after = load(&f, false).unwrap();
    assert!(compare(&before, &of_schematic(&after)).same(true));
    let text = std::fs::read_to_string(&f).unwrap();
    assert!(text.contains("(paper \"A4\")"), "{text}");
    // IN left of both parts, OUT right of them.
    let r1 = 50.8 + done.moved.0;
    let r2 = 71.12 + done.moved.0;
    assert!(at_of(&text, "IN").0 < r1 - 2.0, "{text}");
    assert!(at_of(&text, "OUT").0 > r2 + 2.0, "{text}");
    // A second run finds the page in order.
    let again = layout(&f, None, None, true, 127.0, true).unwrap();
    assert!(again.ports.is_empty(), "{:?}", again.ports);
    assert_eq!(again.moved, (0.0, 0.0));
    assert_eq!(std::fs::read_to_string(&f).unwrap().matches("(wire").count(), text.matches("(wire").count());
}

#[test]
fn without_edges_only_the_paper_and_the_place_change() {
    let f = sheet("noedges");
    let text = std::fs::read_to_string(&f).unwrap();
    let done = layout(&f, None, Some("A4"), false, 127.0, false).unwrap();
    assert!(done.ports.is_empty());
    assert_eq!(done.paper.1, "A4");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), text, "--dry-run writes nothing");
    layout(&f, None, Some("A4"), false, 127.0, true).unwrap();
    let after = std::fs::read_to_string(&f).unwrap();
    assert_eq!(after.matches("(wire").count(), text.matches("(wire").count());
    let (x, _) = at_of(&after, "IN");
    assert!((x - (50.8 + done.moved.0)).abs() < 0.01, "the label moved with the drawing");
}

#[test]
fn a_paper_too_small_is_said() {
    let f = sheet("small");
    // Something far off makes the drawing wider than A4.
    let mut text = std::fs::read_to_string(&f).unwrap();
    text = text.trim_end().strip_suffix(')').unwrap().to_string() + r#" (text "far" (at 380 50 0)))"#;
    std::fs::write(&f, &text).unwrap();
    let e = layout(&f, None, Some("A4"), false, 127.0, true).err().unwrap();
    assert!(e.contains("does not fit A4"), "{e}");
}
