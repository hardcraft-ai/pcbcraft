// SPDX-License-Identifier: Apache-2.0
//! The top sheet's boxes laid out round the one most joined: the same size, the neighbours at
//! its sides, the pins that join them facing each other on one line, the circuit the same, and
//! a second lay-out leaving the boxes where the first put them.

use pcbcraft::same::{compare, of_schematic};
use pcbcraft::schedit::{lay_out_boxes, make_sheet, BoxesOptions, SheetOptions};
use pcbcraft::schematic::{load, SheetBox};
use std::path::{Path, PathBuf};

const LIB: &str = r#"(lib_symbols (symbol "Device:R" (symbol "R_0_1" (rectangle (start -1 -2.5) (end 1 2.5)))
  (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
                  (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))"#;

/// A resistor standing upright at (x, y): pin 1 at y - 3.81, pin 2 at y + 3.81, each named.
fn r(reference: &str, x: f64, y: f64, one: &str, two: &str) -> String {
    format!(
        r#"(symbol (lib_id "Device:R") (at {x} {y} 0) (unit 1) (uuid "u-{reference}") (property "Reference" "{reference}" (at 0 0 0)) (property "Value" "10k" (at 0 0 0))
  (instances (project "flat" (path "/top" (reference "{reference}") (unit 1)))))
  (label "{one}" (at {x} {} 0)) (label "{two}" (at {x} {} 0))"#,
        y - 3.81,
        y + 3.81
    )
}

/// HUB holds R2 and R5: R1 (LEFT) joins it on A and B, R3 (RIGHT) on C, R4 (OTHER) on D;
/// RIGHT and OTHER share E. `sheets` of those four are made.
fn flat(name: &str, sheets: usize) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pcbcraft-boxes-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let text = format!(
        r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "top") (paper "A4") {LIB} {} {} {} {} {})"#,
        r("R1", 30.0, 50.0, "A", "B"),
        r("R2", 70.0, 50.0, "A", "B"),
        r("R5", 90.0, 50.0, "C", "D"),
        r("R3", 130.0, 50.0, "C", "E"),
        r("R4", 170.0, 50.0, "D", "E")
    );
    let f = d.join("flat.kicad_sch");
    std::fs::write(&f, text).unwrap();
    let all: [(&[&str], &str); 4] = [(&["R2", "R5"], "HUB"), (&["R1"], "LEFT"), (&["R3"], "RIGHT"), (&["R4"], "OTHER")];
    for (parts, sheet) in all.into_iter().take(sheets) {
        let o = SheetOptions { name: sheet.into(), file: None, at: None };
        let parts: Vec<String> = parts.iter().map(|p| p.to_string()).collect();
        make_sheet(&f, None, &parts, &o).unwrap();
    }
    f
}

fn boxes(f: &Path) -> Vec<SheetBox> {
    load(f, false).unwrap().sheets[0].boxes.clone()
}

fn options(write: bool) -> BoxesOptions {
    BoxesOptions { hub: None, size: None, colours: true, rename: false, write }
}

#[test]
fn the_boxes_stand_round_the_most_joined_with_their_pins_facing() {
    let f = flat("facing", 4);
    let before = of_schematic(&load(&f, false).unwrap());
    let done = lay_out_boxes(&f, None, &options(true)).unwrap();
    assert_eq!(done.hub, "HUB");
    assert!(done.places.iter().any(|p| p.0 == "LEFT" && p.1 != "middle"), "{:?}", done.places);
    let after = load(&f, false).unwrap();
    assert!(compare(&before, &of_schematic(&after)).same(false), "{:?}", done.said);
    let b = boxes(&f);
    assert_eq!(b.len(), 4);
    for x in &b {
        let size = |b: &SheetBox| (((b.at[2] - b.at[0]) * 100.0).round(), ((b.at[3] - b.at[1]) * 100.0).round());
        assert_eq!(size(x), size(&b[0]), "one size for all: {}", x.name);
    }
    // The hub's pins and a neighbour's on the same net stand on one line, across or upright.
    let hub = b.iter().find(|x| x.name == "HUB").unwrap();
    let mut facing = 0;
    for other in b.iter().filter(|x| x.name != "HUB") {
        for p in hub.pins.iter().filter(|p| p.3 != 0) {
            for q in other.pins.iter().filter(|q| q.3 == p.3) {
                let on_line = (p.2 - q.2).abs() < 0.01 || (p.1 - q.1).abs() < 0.01;
                assert!(on_line, "{} {} at ({}, {}), {} at ({}, {})", other.name, p.0, p.1, p.2, q.0, q.1, q.2);
                facing += 1;
            }
        }
    }
    assert_eq!(facing, 4, "A, B, C and D");
    for (i, x) in b.iter().enumerate() {
        for y in &b[i + 1..] {
            let apart = x.at[2] <= y.at[0] || y.at[2] <= x.at[0] || x.at[3] <= y.at[1] || y.at[3] <= x.at[1];
            assert!(apart, "{} and {} overlap", x.name, y.name);
        }
    }
}

#[test]
fn laid_out_again_the_boxes_stay() {
    let f = flat("again", 4);
    lay_out_boxes(&f, None, &options(true)).unwrap();
    let first: Vec<(String, [f64; 4])> = boxes(&f).into_iter().map(|b| (b.name, b.at)).collect();
    let done = lay_out_boxes(&f, None, &options(true)).unwrap();
    let second: Vec<(String, [f64; 4])> = boxes(&f).into_iter().map(|b| (b.name, b.at)).collect();
    assert_eq!(first, second, "{:?}", done.said);
}

#[test]
fn a_dry_run_writes_nothing_and_one_box_is_not_enough() {
    let f = flat("dry", 4);
    let text = std::fs::read_to_string(&f).unwrap();
    let o = BoxesOptions { hub: Some("RIGHT".into()), ..options(false) };
    let done = lay_out_boxes(&f, None, &o).unwrap();
    assert_eq!(done.hub, "RIGHT");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), text);
    let one = flat("one", 1);
    assert!(lay_out_boxes(&one, None, &options(true)).is_err());
}

#[test]
fn a_heading_named_as_a_box_goes_onto_its_sheet_and_a_lone_text_is_told_of() {
    let f = flat("headings", 4);
    let text = std::fs::read_to_string(&f).unwrap();
    let text = text.trim_end().strip_suffix(')').unwrap().to_string()
        + r#" (text "Right" (at 20 150 0) (effects (font (size 2.54 2.54))) (uuid "t1")) (text "Old notes" (at 20 170 0) (effects (font (size 1.27 1.27))) (uuid "t2")))"#;
    std::fs::write(&f, text).unwrap();
    let done = lay_out_boxes(&f, None, &options(true)).unwrap();
    assert!(done.said.iter().any(|l| l.contains("\"Right\" moved onto its sheet RIGHT")), "{:?}", done.said);
    assert!(done.said.iter().any(|l| l.contains("\"Old notes\" stands by no part here")), "{:?}", done.said);
    let top = std::fs::read_to_string(&f).unwrap();
    assert!(!top.contains("(text \"Right\"") && top.contains("(text \"Old notes\""));
    let right = std::fs::read_to_string(f.with_file_name("RIGHT.kicad_sch")).unwrap();
    assert!(right.contains("(text \"Right\""), "{right}");
}
