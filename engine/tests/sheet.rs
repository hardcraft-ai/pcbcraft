// SPDX-License-Identifier: Apache-2.0
//! Parts moved into a sheet of their own: the circuit stays the same, a net that crosses the
//! sheet's edge keeps its name and gets a pin, a net wholly inside gets the sheet's path, an
//! unnamed net that crosses is named after a moved pin.

use pcbcraft::same::{compare, of_schematic};
use pcbcraft::schedit::{make_sheet, SheetOptions};
use pcbcraft::schematic::load;
use std::path::PathBuf;

const LIB: &str = r#"(lib_symbols (symbol "Device:R" (symbol "R_0_1" (rectangle (start -1 -2.5) (end 1 2.5)))
  (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
                  (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))"#;

/// A resistor standing upright at (x, y): pin 1 at y - 3.81, pin 2 at y + 3.81.
fn r(reference: &str, value: &str, x: f64, y: f64) -> String {
    format!(
        r#"(symbol (lib_id "Device:R") (at {x} {y} 0) (unit 1) (uuid "u-{reference}") (property "Reference" "{reference}" (at 0 0 0)) (property "Value" "{value}" (at 0 0 0))
  (instances (project "flat" (path "/top" (reference "{reference}") (unit 1)))))"#
    )
}

/// R1.2 – R2.1 by a wire (no name), R2.2 – R3.1 by two MID labels, R3.2 on the global OUT.
fn flat(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pcbcraft-sheet-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let text = format!(
        r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "top") (paper "A4") {LIB} {} {} {}
  (wire (pts (xy 50 53.81) (xy 50 60))) (wire (pts (xy 50 60) (xy 70 60))) (wire (pts (xy 70 60) (xy 70 66.19)))
  (label "MID" (at 70 73.81 0)) (label "MID" (at 90 46.19 0))
  (global_label "IN" (shape input) (at 50 46.19 0)) (global_label "OUT" (shape output) (at 90 53.81 0)))"#,
        r("R1", "10k", 50.0, 50.0),
        r("R2", "10k", 70.0, 70.0),
        r("R3", "1k", 90.0, 50.0)
    );
    let f = d.join("flat.kicad_sch");
    std::fs::write(&f, text).unwrap();
    f
}

fn net(file: &std::path::Path, part: &str, pin: &str) -> String {
    let s = load(file, false).unwrap();
    let y = s.sheets.iter().flat_map(|sh| &sh.symbols).find(|y| y.reference == part).unwrap();
    s.nets[y.pins.iter().find(|q| q.number == pin).unwrap().net].clone()
}

#[test]
fn a_part_on_a_named_net_goes_into_a_sheet_and_the_net_keeps_its_name() {
    let f = flat("named");
    let before = of_schematic(&load(&f, false).unwrap());
    let o = SheetOptions { name: "LOAD".into(), file: None, at: None };
    let done = make_sheet(&f, None, &["R3".to_string()], &o).unwrap();
    assert!(done.file.ends_with("LOAD.kicad_sch"));
    assert_eq!(done.pins.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), vec!["MID"]);
    let after = load(&f, false).unwrap();
    assert_eq!(after.sheets.len(), 2);
    assert_eq!(after.sheets[1].names, vec!["LOAD".to_string()]);
    assert!(compare(&before, &of_schematic(&after)).same(false));
    // MID crosses and keeps its name from above; OUT is global and needs no pin.
    assert_eq!(net(&f, "R3", "1"), net(&f, "R2", "2"));
    assert_eq!(net(&f, "R3", "2"), "OUT");
    let text = std::fs::read_to_string(&done.file).unwrap();
    assert!(text.contains("hierarchical_label \"MID\""), "{text}");
    assert!(text.contains("(path \"/top/"), "the symbol's use is under the new sheet: {text}");
}

#[test]
fn an_unnamed_net_that_crosses_is_named_after_a_moved_pin() {
    let f = flat("unnamed");
    let before = of_schematic(&load(&f, false).unwrap());
    let o = SheetOptions { name: "MIDDLE".into(), file: None, at: Some((150.0, 100.0)) };
    let done = make_sheet(&f, None, &["R2".to_string()], &o).unwrap();
    let mut pins: Vec<&str> = done.pins.iter().map(|p| p.0.as_str()).collect();
    pins.sort();
    assert_eq!(pins, vec!["MID", "R2_1"]);
    let after = load(&f, false).unwrap();
    assert!(compare(&before, &of_schematic(&after)).same(false));
    assert_eq!(net(&f, "R1", "2"), net(&f, "R2", "1"));
    assert!(net(&f, "R1", "2").ends_with("R2_1"));
}

#[test]
fn a_part_not_there_is_refused_and_nothing_is_written() {
    let f = flat("refused");
    let was = std::fs::read_to_string(&f).unwrap();
    let o = SheetOptions { name: "X".into(), file: None, at: None };
    assert!(make_sheet(&f, None, &["R9".to_string()], &o).is_err());
    assert!(make_sheet(&f, None, &["R1".to_string()], &SheetOptions { name: "A/B".into(), file: None, at: None }).is_err());
    assert_eq!(std::fs::read_to_string(&f).unwrap(), was);
    assert!(!f.with_file_name("X.kicad_sch").exists());
}

#[test]
fn a_free_text_is_taken_away_by_its_words() {
    let f = flat("text");
    let mut d = pcbcraft::schedit::open(&f, None).unwrap();
    d.text("Power", 20.0, 20.0, 2.0);
    d.text("Power", 100.0, 20.0, 2.0);
    d.save().unwrap();
    let mut d = pcbcraft::schedit::open(&f, None).unwrap();
    assert!(d.remove_text("Nothing", None).is_err());
    assert_eq!(d.remove_text("Power", Some((99.0, 21.0))).unwrap(), 1);
    d.save().unwrap();
    let text = std::fs::read_to_string(&f).unwrap();
    assert_eq!(text.matches("\"Power\"").count(), 1);
    assert!(text.contains("(at 20.32 20.32"), "the far one went, the near one to (20, 20) stays: {text}");
}

/// A text of two lines is found by its words typed with `\n`, as it was put there (PCB-432).
#[test]
fn a_text_of_two_lines_is_taken_away_by_its_words_with_a_new_line_typed() {
    let f = flat("text2");
    let mut d = pcbcraft::schedit::open(&f, None).unwrap();
    d.text("Power\\nin", 20.0, 20.0, 2.0);
    d.save().unwrap();
    let mut d = pcbcraft::schedit::open(&f, None).unwrap();
    let none = d.remove_text("Power", None).unwrap_err();
    assert!(none.contains("\"Power\\nin\""), "the texts named as they are typed: {none}");
    assert_eq!(d.remove_text("Power\\nin", None).unwrap(), 1);
    d.save().unwrap();
    assert!(!std::fs::read_to_string(&f).unwrap().contains("Power"));
}

/// A PWR_FLAG left on a sheet where no part of its rail is left any more is told of (PCB-430).
#[test]
fn a_pwr_flag_left_without_its_rail_is_told_of() {
    use pcbcraft::schedit::{self, AddOptions};
    if schedit::search(std::path::Path::new("."), &["power".into(), "PWR_FLAG".into()], 1).is_empty() {
        eprintln!("no KiCad symbol libraries here: skipped");
        return;
    }
    let d = std::env::temp_dir().join(format!("pcbcraft-sheet-flag-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let f = d.join("top.kicad_sch");
    schedit::create(&f, "test", "A4").unwrap();
    let mut d1 = schedit::open(&f, None).unwrap();
    let r1 = d1.add("Device:R", &AddOptions { at: Some((100.0, 60.0)), ..Default::default() }).unwrap();
    let r2 = d1.add("Device:R", &AddOptions { at: Some((140.0, 60.0)), ..Default::default() }).unwrap();
    let v1 = d1.add("power:+5V", &AddOptions { at: Some((100.0, 40.0)), ..Default::default() }).unwrap();
    let v2 = d1.add("power:+5V", &AddOptions { at: Some((140.0, 40.0)), ..Default::default() }).unwrap();
    let v3 = d1.add("power:+5V", &AddOptions { at: Some((180.0, 40.0)), ..Default::default() }).unwrap();
    let flag = d1.add("power:PWR_FLAG", &AddOptions { at: Some((180.0, 60.0)), ..Default::default() }).unwrap();
    let g1 = d1.add("power:GND", &AddOptions { at: Some((100.0, 80.0)), ..Default::default() }).unwrap();
    let g2 = d1.add("power:GND", &AddOptions { at: Some((140.0, 80.0)), ..Default::default() }).unwrap();
    d1.save().unwrap();
    let wire = |a: String, b: String| {
        let mut d = schedit::open(&f, None).unwrap();
        d.connect(&[a, b], None, Some("wires"), &[]).unwrap();
        d.save().unwrap();
    };
    wire(format!("{r1}.1"), format!("{v1}.1"));
    wire(format!("{r2}.1"), format!("{v2}.1"));
    wire(format!("{flag}.1"), format!("{v3}.1"));
    wire(format!("{r1}.2"), format!("{g1}.1"));
    wire(format!("{r2}.2"), format!("{g2}.1"));
    let o = |n: &str| SheetOptions { name: n.into(), file: None, at: None };
    let first = make_sheet(&f, None, &[r1.clone()], &o("A")).unwrap();
    assert!(!first.said.iter().any(|l| l.contains("PWR_FLAG")), "R2 is still on the sheet: {:?}", first.said);
    let second = make_sheet(&f, None, &[r2.clone()], &o("B")).unwrap();
    assert!(second.said.iter().any(|l| l.starts_with("warning") && l.contains(&format!("{flag} (PWR_FLAG on +5V)"))), "{:?}", second.said);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_net_that_crosses_to_many_moved_pins_gets_one_port_inside() {
    // R1, R2 and R3 hang on VREF by their pin 1, wired to R4, which stays.
    let d = std::env::temp_dir().join(format!("pcbcraft-sheet-port-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let text = format!(
        r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "top") (paper "A4") {LIB} {} {} {} {}
  (wire (pts (xy 50 46.19) (xy 50 40))) (wire (pts (xy 70 46.19) (xy 70 40))) (wire (pts (xy 90 46.19) (xy 90 40))) (wire (pts (xy 110 46.19) (xy 110 40)))
  (wire (pts (xy 50 40) (xy 70 40))) (wire (pts (xy 70 40) (xy 90 40))) (wire (pts (xy 90 40) (xy 110 40)))
  (junction (at 70 40)) (junction (at 90 40))
  (label "VREF" (at 110 40 0))
  (global_label "GND" (shape passive) (at 50 53.81 0)) (global_label "GND" (shape passive) (at 70 53.81 0)) (global_label "GND" (shape passive) (at 90 53.81 0)) (global_label "GND" (shape passive) (at 110 53.81 0)))"#,
        r("R1", "100n", 50.0, 50.0),
        r("R2", "100n", 70.0, 50.0),
        r("R3", "100n", 90.0, 50.0),
        r("R4", "1k", 110.0, 50.0)
    );
    let f = d.join("flat.kicad_sch");
    std::fs::write(&f, text).unwrap();
    let before = of_schematic(&load(&f, false).unwrap());
    let o = SheetOptions { name: "DECOUPLING".into(), file: None, at: Some((150.0, 100.0)) };
    let done = make_sheet(&f, None, &["R1".to_string(), "R2".to_string(), "R3".to_string()], &o).unwrap();
    assert_eq!(done.pins.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), vec!["VREF"]);
    let after = load(&f, false).unwrap();
    assert!(compare(&before, &of_schematic(&after)).same(false));
    assert_eq!(net(&f, "R1", "1"), net(&f, "R4", "1"));
    assert_eq!(net(&f, "R3", "1"), net(&f, "R4", "1"));
    assert_eq!(net(&f, "R4", "1"), "/VREF", "the net keeps the name it has above");
    let inner = std::fs::read_to_string(&done.file).unwrap();
    assert_eq!(inner.matches("(hierarchical_label \"VREF\"").count(), 1, "{inner}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_box_goes_where_it_is_free_when_the_parts_place_is_taken() {
    // R1 goes into the sheet; R2 stands right beside it, where the box would reach.
    let d = std::env::temp_dir().join(format!("pcbcraft-sheet-free-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let text = format!(
        r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "top") (paper "A4") {LIB} {} {}
  (wire (pts (xy 50 53.81) (xy 50 60))) (wire (pts (xy 50 60) (xy 60 60))) (wire (pts (xy 60 60) (xy 60 53.81)))
  (global_label "IN" (shape input) (at 50 46.19 0)) (global_label "OUT" (shape output) (at 60 46.19 0)))"#,
        r("R1", "10k", 50.0, 50.0),
        r("R2", "10k", 60.0, 50.0)
    );
    let f = d.join("flat.kicad_sch");
    std::fs::write(&f, text).unwrap();
    let before = of_schematic(&load(&f, false).unwrap());
    let o = SheetOptions { name: "LEFT".into(), file: None, at: None };
    let done = make_sheet(&f, None, &["R1".to_string()], &o).unwrap();
    assert_eq!(done.pins.len(), 1);
    let after = load(&f, false).unwrap();
    assert!(compare(&before, &of_schematic(&after)).same(false));
    let b = &after.sheets[0].boxes[0];
    let r2 = after.sheets[0].symbols.iter().find(|y| y.reference == "R2").unwrap();
    let [x0, y0, x1, y1] = b.at;
    let clear = r2.pins.iter().all(|q| q.x < x0 - 1.0 || q.x > x1 + 6.0 || q.y < y0 - 1.0 || q.y > y1 + 1.0);
    assert!(clear, "the box at {x0},{y0}–{x1},{y1} reaches R2");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_heading_by_the_parts_goes_with_them_and_a_text_moves_to_another_sheet() {
    let f = flat("heading");
    let text = std::fs::read_to_string(&f).unwrap();
    let text = text.trim_end().strip_suffix(')').unwrap().to_string()
        + r#" (text "Load" (at 88 40 0) (effects (font (size 1.27 1.27))) (uuid "t1")) (text "Input" (at 48 40 0) (effects (font (size 1.27 1.27))) (uuid "t2")))"#;
    std::fs::write(&f, text).unwrap();
    let o = SheetOptions { name: "LOAD".into(), file: None, at: Some((150.0, 100.0)) };
    let done = make_sheet(&f, None, &["R3".to_string()], &o).unwrap();
    assert!(done.said.iter().any(|l| l.contains("\"Load\" goes with its parts")), "{:?}", done.said);
    let inner = std::fs::read_to_string(&done.file).unwrap();
    let top = std::fs::read_to_string(&f).unwrap();
    assert!(inner.contains("(text \"Load\"") && !top.contains("(text \"Load\""));
    assert!(top.contains("(text \"Input\"") && !inner.contains("(text \"Input\""));
    // And by hand, from the top onto the new sheet.
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_pcbcraft")).args(["schematic", "text", f.to_str().unwrap(), "Input", "--to", "LOAD"]).env("PCBCRAFT_NO_DAEMON", "1").output().unwrap();
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("\"Input\" moved to LOAD"));
    assert!(std::fs::read_to_string(&done.file).unwrap().contains("(text \"Input\""));
    assert!(!std::fs::read_to_string(&f).unwrap().contains("(text \"Input\""));
}
