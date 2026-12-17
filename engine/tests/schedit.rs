// SPDX-License-Identifier: Apache-2.0
//! Changing a schematic by commands: parts from KiCad's libraries put on a sheet, pins joined the
//! way the style says, a part moved with what hangs off it, taken away without taking more.
//! Needs KiCad's symbol libraries; without them there is nothing to test against.

use pcbcraft::schedit::{self, AddOptions, SetOptions};
use pcbcraft::schematic;
use std::path::Path;

fn net(file: &Path, part: &str, pin: &str) -> String {
    let s = schematic::load(file, false).unwrap();
    let y = s.sheets.iter().flat_map(|sh| &sh.symbols).find(|y| y.reference == part).unwrap();
    let q = y.pins.iter().find(|q| q.number == pin).unwrap();
    s.nets[q.net].trim_start_matches('/').to_string()
}

fn edit(file: &Path, f: impl FnOnce(&mut schedit::Doc) -> Result<(), String>) -> Result<(), String> {
    let mut d = schedit::open(file, None)?;
    f(&mut d)?;
    d.save()
}

#[test]
fn parts_are_put_on_joined_moved_and_taken_away() {
    if schedit::search(Path::new("."), &["Device".into(), "R".into()], 1).is_empty() {
        eprintln!("no KiCad symbol libraries here: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pcbcraft-schedit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::remove_file(&file).ok();
    schedit::create(&file, "test", "A4").unwrap();

    edit(&file, |d| {
        d.add("Device:R", &AddOptions { value: Some("1k".into()), at: Some((100.0, 80.0)), rot: 90.0, ..Default::default() })?;
        d.add("Device:LED", &AddOptions { at: Some((100.0, 100.0)), ..Default::default() }).map(|_| ())
    })
    .unwrap();
    // Labels: both ends of the name on one net, the supply by its symbol.
    edit(&file, |d| d.connect(&["R1.2".into(), "D1.2".into()], Some("LED_A"), Some("labels"), &[])).unwrap();
    edit(&file, |d| d.connect(&["D1.1".into()], Some("GND"), None, &[])).unwrap();
    assert_eq!(net(&file, "R1", "2"), "LED_A");
    assert_eq!(net(&file, "D1", "2"), "LED_A");
    assert_eq!(net(&file, "D1", "1"), "GND");
    assert_ne!(net(&file, "R1", "1"), "LED_A");

    // Joining a pin of one net to another is refused.
    assert!(edit(&file, |d| d.connect(&["R1.2".into()], Some("OTHER"), None, &[])).is_err());

    // Moved, its label goes with it and stays on its net.
    edit(&file, |d| d.set("R1", &SetOptions { by: Some((-25.4, 0.0)), ..Default::default() })).unwrap();
    assert_eq!(net(&file, "R1", "2"), "LED_A");
    assert_ne!(net(&file, "R1", "1"), "LED_A");

    // Wires asked where no straight wire gets through: the wire finds its way round.
    edit(&file, |d| d.connect(&["R1.1".into(), "D1.1".into()], None, Some("wires"), &[])).unwrap();
    assert_eq!(net(&file, "R1", "1"), "GND");

    // Taking the LED away leaves the resistor's label.
    edit(&file, |d| d.remove(&["D1".into()])).unwrap();
    assert_eq!(net(&file, "R1", "2"), "LED_A");

    // Renamed and moved in one call, it is found by its new name and keeps its net.
    edit(&file, |d| d.set("R1", &SetOptions { reference: Some("R9".into()), by: Some((0.0, 12.7)), rot: Some(90.0), ..Default::default() })).unwrap();
    assert_eq!(net(&file, "R9", "2"), "LED_A");

    // A test point is no part to buy.
    edit(&file, |d| d.add("Connector:TestPoint", &AddOptions { at: Some((150.0, 80.0)), ..Default::default() }).map(|_| ())).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    let tp = &text[text.find("lib_id \"Connector:TestPoint\"").unwrap()..];
    assert!(tp[..tp.find("(on_board").unwrap()].contains("(in_bom no)"), "{}", &tp[..200]);
    std::fs::remove_dir_all(&dir).ok();
}

/// A global label's frame is as high as the pitch of a connector's pins, and a plain label's text
/// lies above its wire: on pins side by side the frame of one ran into the name of the next. The
/// global one steps out past the name, whichever of the two is put on first. Pins drawn on one
/// spot get one label, not one on top of another.
#[test]
fn a_global_label_steps_clear_of_the_name_on_the_pin_beside_it() {
    if schedit::search(Path::new("."), &["Connector".into(), "Conn_01x04_Pin".into()], 1).is_empty() {
        eprintln!("no KiCad symbol libraries here: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pcbcraft-schedit-labels-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::remove_file(&file).ok();
    schedit::create(&file, "test", "A4").unwrap();
    std::fs::write(dir.join("schematic-style.json"), r#"{"style": "labels", "power": "labels"}"#).unwrap();
    edit(&file, |d| {
        d.add("Connector:Conn_01x04_Pin", &AddOptions { at: Some((70.0, 90.0)), ..Default::default() })?;
        d.add("Connector:Conn_01x04_Pin", &AddOptions { at: Some((200.0, 90.0)), mirror: Some('y'), ..Default::default() }).map(|_| ())
    })
    .unwrap();
    // The supply first and the name after it; on the other connector the other way round, and
    // the labels reading towards the left.
    for (pin, name) in [("J1.1", "SENSOR_PWR"), ("J1.2", "GND"), ("J1.3", "SENSOR_SCL"), ("J1.4", "VSYS"), ("J2.3", "A_LONGER_NAME"), ("J2.2", "GND"), ("J2.1", "3V3"), ("J2.4", "GND")] {
        edit(&file, |d| d.connect(&[pin.into()], Some(name), Some("labels"), &[])).unwrap();
    }
    let d = schedit::open(&file, None).unwrap();
    assert!(d.labels_on_each_other().is_empty(), "{:?}", d.labels_on_each_other());
    for (pin, name) in [("1", "SENSOR_PWR"), ("2", "GND"), ("3", "SENSOR_SCL"), ("4", "VSYS")] {
        assert_eq!(net(&file, "J1", pin), name);
    }
    for (pin, name) in [("1", "3V3"), ("2", "GND"), ("3", "A_LONGER_NAME"), ("4", "GND")] {
        assert_eq!(net(&file, "J2", pin), name);
    }
    // A supply named by its voltage or as VSYS is a supply: a global label, as GND is.
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("(global_label \"VSYS\"") && text.contains("(global_label \"3V3\""), "{text}");
    // The names stay where the stub ends; the supply beside a name stands further out.
    let at = |head: &str, name: &str| -> Vec<f64> {
        let key = format!("({head} \"{name}\"");
        text.match_indices(&key).map(|(i, _)| text[i..].split("(at ").nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap()).collect()
    };
    let scl = at("label", "SENSOR_SCL")[0];
    let gnd = at("global_label", "GND");
    assert!(gnd[0] > scl + 10.0, "GND at {gnd:?}, SENSOR_SCL at {scl}");
    assert!(gnd[1] < at("label", "A_LONGER_NAME")[0] - 13.0, "GND at {gnd:?}");

    // Joined a second time, a pin gets no second label.
    edit(&file, |d| d.connect(&["J1.2".into()], Some("GND"), Some("labels"), &[])).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap().matches("(global_label \"GND\"").count(), 3);
    std::fs::remove_dir_all(&dir).ok();
}

/// A part dragged off the grid by hand, with what was drawn to it after: all of it goes back on
/// the grid and the circuit stays what it was. Two pins less than a step apart that are not
/// joined would come to stand on one point: then nothing is written, and the place is said.
#[test]
fn a_sheet_off_its_grid_is_put_back_on_it() {
    let r = |r: &str, x: f64, y: f64| {
        format!(
            r#"(symbol (lib_id "Device:R") (at {x} {y} 0) (unit 1) (property "Reference" "{r}" (at {x} {y} 0)) (property "Value" "1k" (at {x} {y} 0)) (instances (project "t" (path "/root" (reference "{r}") (unit 1)))))"#
        )
    };
    let sheet = |more: &str| {
        format!(
            r#"(kicad_sch (version 20231120) (generator "test") (uuid "root") (paper "A4")
  (lib_symbols
    (symbol "Device:R" (symbol "R_1_1"
      (pin passive line (at -3.81 0 0) (length 0) (name "~") (number "1"))
      (pin passive line (at 3.81 0 180) (length 0) (name "~") (number "2")))))
  {} {} {more}
  (label "A" (at 96.774 99.568 0))
  (label "MID" (at 107.188 99.568 0))
  (wire (pts (xy 104.394 99.568) (xy 109.474 99.568)))
  (wire (pts (xy 109.474 99.568) (xy 109.474 99.06)))
  (wire (pts (xy 109.474 99.06) (xy 115.57 99.06))))"#,
            r("R1", 100.584, 99.568),
            r("R2", 119.38, 99.06)
        )
    };
    let dir = std::env::temp_dir().join(format!("pcbcraft-schgrid-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::write(&file, sheet("")).unwrap();
    assert_eq!(net(&file, "R1", "2"), "MID");
    assert_eq!(net(&file, "R2", "1"), "MID");

    // Looked at only: told, nothing written.
    let seen = schedit::to_grid(&file, None, None, false).unwrap();
    assert!(seen.moved.iter().any(|o| o.what == "part R1" && o.to == (100.33, 99.06)), "{:?}", seen.moved.iter().map(|o| (&o.what, o.to)).collect::<Vec<_>>());
    assert!(seen.moved.iter().any(|o| o.what == "label MID" && o.to == (106.68, 99.06)));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), sheet(""));

    let done = schedit::to_grid(&file, None, None, true).unwrap();
    assert!(done.left.is_empty(), "{:?}", done.left);
    assert_eq!(net(&file, "R1", "1"), "A");
    assert_eq!(net(&file, "R1", "2"), "MID");
    assert_eq!(net(&file, "R2", "1"), "MID");
    let d = schedit::open(&file, None).unwrap();
    let on = |v: f64| ((v / 1.27).round() * 1.27 - v).abs() < 0.001;
    assert!(d.placed().iter().all(|p| p.pins.iter().all(|q| on(q.x) && on(q.y))));
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("99.568") && !text.contains("109.474") && !text.contains("107.188"), "{text}");

    // Asked of the top sheet, every sheet below it is gone through as well.
    let top = dir.join("top.kicad_sch");
    std::fs::write(
        &top,
        r#"(kicad_sch (version 20231120) (generator "test") (uuid "root") (paper "A4")
  (sheet (at 50.8 50.8) (size 25.4 12.7) (uuid "s1")
    (property "Sheetname" "Sub" (at 50.8 50 0)) (property "Sheetfile" "sub.kicad_sch" (at 50.8 64 0))
    (instances (project "t" (path "/root" (page "2"))))))"#,
    )
    .unwrap();
    std::fs::write(dir.join("sub.kicad_sch"), sheet("")).unwrap();
    let files = schedit::sheet_files(&top).unwrap();
    assert_eq!(files.iter().map(|(n, f)| (n.as_str(), f.file_name().unwrap().to_str().unwrap())).collect::<Vec<_>>(), [("", "top.kicad_sch"), ("Sub", "sub.kicad_sch")]);
    let off: usize = files.iter().map(|(_, f)| schedit::to_grid(f, None, None, false).unwrap().moved.len()).sum();
    assert_eq!(off, seen.moved.len());
    // The wire of half a millimetre between the two heights is a point now, and gone.
    assert_eq!(text.matches("(wire").count(), 2, "{text}");
    // A second time there is nothing to move.
    assert!(schedit::to_grid(&file, None, None, true).unwrap().moved.is_empty());

    // R4's pin 0.3 mm from R3's, not joined: on the grid they would be one point.
    let near = format!("{} {}", r("R3", 160.02, 120.65), r("R4", 167.94, 120.65));
    std::fs::write(&file, sheet(&near)).unwrap();
    let e = schedit::to_grid(&file, None, None, true).err().expect("refused");
    assert!(e.contains("would stand on one point") && e.contains("(163.83, 120.65) and (164.13, 120.65)"), "{e}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), sheet(&near));
    std::fs::remove_dir_all(&dir).ok();
}

/// A wire goes round another net's wire where there is a way round, however far; the style may
/// let wires cross. Where there is no way round, a wire asked for by name crosses and says so,
/// and one that was the style's own choice gives way to a label. Wires that cross are counted.
#[test]
fn a_wire_goes_round_another_rather_than_across_it() {
    let r = |r: &str, x: f64| {
        format!(
            r#"(symbol (lib_id "Device:R") (at {x} 99.06 0) (unit 1) (property "Reference" "{r}" (at {x} 104.14 0)) (property "Value" "1k" (at {x} 106.68 0)) (instances (project "t" (path "/root" (reference "{r}") (unit 1)))))"#
        )
    };
    // A wire of another net stands across the straight way from R1 to R2, from y0 down to y1.
    let sheet = |y0: f64, y1: f64| {
        format!(
            r#"(kicad_sch (version 20231120) (generator "test") (uuid "root") (paper "A4")
  (lib_symbols
    (symbol "Device:R" (symbol "R_1_1"
      (pin passive line (at -3.81 0 0) (length 0) (name "~") (number "1"))
      (pin passive line (at 3.81 0 180) (length 0) (name "~") (number "2")))))
  {} {}
  (label "WALL" (at 125.73 {y0} 0))
  (wire (pts (xy 125.73 {y0}) (xy 125.73 {y1}))))"#,
            r("R1", 100.33),
            r("R2", 149.86)
        )
    };
    let dir = std::env::temp_dir().join(format!("pcbcraft-schcross-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    let style = dir.join("schematic-style.json");
    let across = |file: &Path| schematic::crossings(&schematic::load(file, false).unwrap()).len();
    let joined = |file: &Path| net(file, "R1", "2") == net(file, "R2", "1") && net(file, "R1", "2") != "WALL";

    // Round the end of the wire in the way.
    std::fs::write(&file, sheet(80.01, 118.11)).unwrap();
    edit(&file, |d| d.connect(&["R1.2".into(), "R2.1".into()], None, Some("wires"), &[])).unwrap();
    assert!(joined(&file));
    assert_eq!(across(&file), 0, "{}", std::fs::read_to_string(&file).unwrap());

    // The style lets wires cross: straight across.
    std::fs::write(&file, sheet(80.01, 118.11)).unwrap();
    std::fs::write(&style, r#"{"style": "labels", "crossings": "free"}"#).unwrap();
    edit(&file, |d| d.connect(&["R1.2".into(), "R2.1".into()], None, Some("wires"), &[])).unwrap();
    assert!(joined(&file));
    assert_eq!(across(&file), 1);

    // No way round, the wire in the way runs off the page both ways: wires asked for cross it,
    // and that is said.
    std::fs::write(&file, sheet(10.16, 200.66)).unwrap();
    std::fs::write(&style, r#"{"style": "labels", "wire_max": 100}"#).unwrap();
    let mut said = Vec::new();
    edit(&file, |d| {
        d.connect(&["R1.2".into(), "R2.1".into()], None, Some("wires"), &[])?;
        said = d.said.clone();
        Ok(())
    })
    .unwrap();
    assert!(joined(&file));
    assert_eq!(across(&file), 1);
    assert!(said.iter().any(|s| s.contains("crosses 1 other")), "{said:?}");

    // Left to the style (mixed), the pins get a label instead.
    std::fs::write(&file, sheet(10.16, 200.66)).unwrap();
    edit(&file, |d| d.connect(&["R1.2".into(), "R2.1".into()], Some("SIG"), Some("mixed"), &[])).unwrap();
    assert_eq!(net(&file, "R1", "2"), "SIG");
    assert_eq!(net(&file, "R2", "1"), "SIG");
    assert_eq!(across(&file), 0);
    std::fs::remove_dir_all(&dir).ok();
}

/// Nets as KiCad reads them, without KiCad: a PWR_FLAG on two nets does not join them (its pin
/// is no power input), and a local and a hierarchical label of one text on a sheet are one net.
#[test]
fn power_flags_stay_apart_and_labels_of_one_sheet_join() {
    let r = |r: &str, x: f64| {
        format!(
            r#"(symbol (lib_id "Device:R") (at {x} 100 0) (unit 1) (property "Reference" "{r}" (at 0 0 0)) (property "Value" "1k" (at 0 0 0)) (instances (project "t" (path "/root" (reference "{r}") (unit 1)))))"#
        )
    };
    let flag = |r: &str, x: f64| {
        format!(
            r#"(symbol (lib_id "power:PWR_FLAG") (at {x} 100 0) (unit 1) (property "Reference" "{r}" (at 0 0 0)) (property "Value" "PWR_FLAG" (at 0 0 0)) (instances (project "t" (path "/root" (reference "{r}") (unit 1)))))"#
        )
    };
    let text = format!(
        r#"(kicad_sch (version 20231120) (generator "test") (uuid "root") (paper "A4")
  (lib_symbols
    (symbol "Device:R" (symbol "R_1_1"
      (pin passive line (at -3.81 0 0) (length 0) (name "~") (number "1"))
      (pin passive line (at 3.81 0 180) (length 0) (name "~") (number "2"))))
    (symbol "power:PWR_FLAG" (power) (symbol "PWR_FLAG_0_1"
      (pin power_out line (at 0 0 90) (length 0) hide (name "pwr") (number "1")))))
  {} {} {} {}
  (label "A" (at 103.81 100 0))
  (hierarchical_label "A" (shape input) (at 153.81 100 0)))"#,
        r("R1", 100.0),
        r("R2", 150.0),
        flag("#FLG01", 96.19),
        flag("#FLG02", 146.19)
    );
    let dir = std::env::temp_dir().join(format!("pcbcraft-schnets-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::write(&file, text).unwrap();
    assert_ne!(net(&file, "R1", "1"), net(&file, "R2", "1"));
    assert_eq!(net(&file, "R1", "2"), "A");
    assert_eq!(net(&file, "R2", "2"), "A");
    std::fs::remove_dir_all(&dir).ok();
}

/// A label with nothing at it is told; one on a wire's middle is joined.
#[test]
fn a_label_joined_to_nothing_is_told() {
    let text = r#"(kicad_sch (version 20231120) (generator "test") (uuid "root") (paper "A4")
  (lib_symbols)
  (wire (pts (xy 10 10) (xy 30 10)) (uuid "w"))
  (label "ON_WIRE" (at 20 10 0))
  (hierarchical_label "RESET" (shape input) (at 50 50 0)))"#;
    let dir = std::env::temp_dir().join(format!("pcbcraft-loose-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::write(&file, text).unwrap();
    let s = schematic::load(&file, false).unwrap();
    let loose: Vec<String> = schematic::loose_labels(&s).into_iter().map(|l| l.1).collect();
    assert_eq!(loose, vec!["RESET".to_string()]);
    std::fs::remove_dir_all(&dir).ok();
}

/// Pins taken off one after another: each cut stops where the wires branched before any was cut,
/// so the part that stays keeps its wire.
#[test]
fn cuts_stop_where_the_wires_branched() {
    let r = |r: &str, x: f64, y: f64| {
        format!(
            r#"(symbol (lib_id "Device:R") (at {x} {y} 0) (unit 1) (property "Reference" "{r}" (at 0 0 0)) (property "Value" "1k" (at 0 0 0)) (instances (project "t" (path "/root" (reference "{r}") (unit 1)))))"#
        )
    };
    let text = format!(
        r#"(kicad_sch (version 20231120) (generator "test") (uuid "root") (paper "A4")
  (lib_symbols
    (symbol "Device:R" (symbol "R_1_1"
      (pin passive line (at -3.81 0 0) (length 0) (name "~") (number "1"))
      (pin passive line (at 3.81 0 180) (length 0) (name "~") (number "2")))))
  {} {} {} {}
  (wire (pts (xy 103.81 100) (xy 110 100)) (uuid "w1"))
  (wire (pts (xy 110 100) (xy 120 100)) (uuid "w2"))
  (wire (pts (xy 110 100) (xy 110 120)) (uuid "w3"))
  (wire (pts (xy 110 100) (xy 110 80)) (uuid "w4"))
  (junction (at 110 100) (diameter 0) (color 0 0 0 0) (uuid "j1")))"#,
        r("R1", 100.0, 100.0),
        r("R2", 123.81, 100.0),
        r("R3", 113.81, 120.0),
        r("R4", 113.81, 80.0)
    );
    let dir = std::env::temp_dir().join(format!("pcbcraft-cuts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::write(&file, &text).unwrap();
    assert_eq!(net(&file, "R1", "2"), net(&file, "R3", "1"));
    edit(&file, |d| d.disconnect(&["R2.1".into(), "R3.1".into()])).unwrap();
    let s = schematic::load(&file, false).unwrap();
    let loose: Vec<String> = schematic::loose_pins(&s).into_iter().map(|(_, r, p)| format!("{r}.{p}")).collect();
    assert!(!loose.contains(&"R1.2".to_string()), "R1 lost its wire: {loose:?}");
    assert!(loose.contains(&"R2.1".to_string()) && loose.contains(&"R3.1".to_string()), "{loose:?}");
    assert_eq!(net(&file, "R1", "2"), net(&file, "R4", "1"));
    // All but R1 cut at once: each cut stops at the branch, and the wire left from R1 to it
    // leads to nothing, so it goes too.
    std::fs::write(&file, &text).unwrap();
    let mut said = Vec::new();
    edit(&file, |d| {
        d.disconnect(&["R2.1".into(), "R3.1".into(), "R4.1".into()])?;
        said = d.said.clone();
        Ok(())
    })
    .unwrap();
    let left = std::fs::read_to_string(&file).unwrap();
    assert!(said.iter().any(|s| s.contains("leading to nothing")), "{said:?}");
    assert!(!left.contains("(wire") && !left.contains("(junction"), "{left}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A wire that runs past a pin, a stub's length out: a label put on the pin must not end on it,
/// for KiCad joins a wire's end to another wire anywhere along it.
#[test]
fn a_stub_does_not_end_on_a_wire_running_past() {
    let text = r#"(kicad_sch (version 20231120) (generator "test") (uuid "root") (paper "A4")
  (lib_symbols
    (symbol "Device:R" (symbol "R_1_1"
      (pin passive line (at -3.81 0 0) (length 0) (name "~") (number "1"))
      (pin passive line (at 3.81 0 180) (length 0) (name "~") (number "2")))))
  (symbol (lib_id "Device:R") (at 100.33 100.33 0) (unit 1) (property "Reference" "R1" (at 0 0 0)) (property "Value" "1k" (at 0 0 0)) (instances (project "t" (path "/root" (reference "R1") (unit 1)))))
  (symbol (lib_id "Device:R") (at 120.65 100.33 0) (unit 1) (property "Reference" "R2" (at 0 0 0)) (property "Value" "1k" (at 0 0 0)) (instances (project "t" (path "/root" (reference "R2") (unit 1)))))
  (wire (pts (xy 106.68 90.17) (xy 106.68 110.49)) (uuid "w1"))
  (label "GND" (at 106.68 90.17 0) (effects (font (size 1.27 1.27))) (uuid "l1"))
  (label "GND" (at 116.84 100.33 0) (effects (font (size 1.27 1.27))) (uuid "l2")))"#;
    let dir = std::env::temp_dir().join(format!("pcbcraft-past-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::write(&file, text).unwrap();
    edit(&file, |d| d.connect(&["R1.2".into()], Some("NEW"), Some("labels"), &[])).unwrap();
    assert_eq!(net(&file, "R1", "2"), "NEW");
    assert_eq!(net(&file, "R2", "1"), "GND");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A name the sheet has as a hierarchical label is joined by one more of its kind, not a local
/// label (KiCad would name the whole net after that); a name new to the sheet is said to be.
#[test]
fn a_hierarchical_name_stays_hierarchical() {
    let text = r#"(kicad_sch (version 20231120) (generator "test") (uuid "root") (paper "A4")
  (lib_symbols
    (symbol "Device:R" (symbol "R_1_1"
      (pin passive line (at -3.81 0 0) (length 0) (name "~") (number "1"))
      (pin passive line (at 3.81 0 180) (length 0) (name "~") (number "2")))))
  (symbol (lib_id "Device:R") (at 100.33 100.33 0) (unit 1) (property "Reference" "R1" (at 0 0 0)) (property "Value" "1k" (at 0 0 0)) (instances (project "t" (path "/root" (reference "R1") (unit 1)))))
  (hierarchical_label "BME_V18" (shape input) (at 80.01 80.01 0) (effects (font (size 1.27 1.27))) (uuid "h1")))"#;
    let dir = std::env::temp_dir().join(format!("pcbcraft-hier-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::write(&file, text).unwrap();
    edit(&file, |d| d.connect(&["R1.2".into()], Some("BME_V18"), Some("labels"), &[])).unwrap();
    let out = std::fs::read_to_string(&file).unwrap();
    assert_eq!(out.matches("(hierarchical_label \"BME_V18\"").count(), 2, "{out}");
    assert!(!out.contains("(label \"BME_V18\""));
    let mut said = Vec::new();
    edit(&file, |d| {
        d.connect(&["R1.1".into()], Some("V18"), Some("labels"), &[])?;
        said = d.said.clone();
        Ok(())
    })
    .unwrap();
    assert!(said.iter().any(|s| s.contains("V18 is new on this sheet") && s.contains("BME_V18 (hierarchical)")), "{said:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Several changes in memory, each seeing the nets the one before left, written once; a change
/// that fails leaves the sheet as it was before it, and one that joined two nets is not written.
#[test]
fn changes_are_made_in_memory_and_written_once() {
    if schedit::search(Path::new("."), &["Device".into(), "R".into()], 1).is_empty() {
        eprintln!("no KiCad symbol libraries here: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pcbcraft-schedit-mem-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::remove_file(&file).ok();
    schedit::create(&file, "test", "A4").unwrap();
    edit(&file, |d| {
        d.add("Device:R", &AddOptions { at: Some((100.0, 80.0)), ..Default::default() })?;
        d.add("Device:R", &AddOptions { at: Some((140.0, 80.0)), ..Default::default() }).map(|_| ())
    })
    .unwrap();
    let on_disk = std::fs::read_to_string(&file).unwrap();
    let said = std::cell::RefCell::new(Vec::new());
    let say = |l: String| said.borrow_mut().push(l);

    let mut d = schedit::open(&file, None).unwrap();
    let before = d.sch.clone();
    d.step(&say, &mut |d| d.connect(&["R1.1".into()], Some("SIG_A"), Some("labels"), &[])).unwrap();
    d.step(&say, &mut |d| d.connect(&["R2.1".into()], Some("SIG_B"), Some("labels"), &[])).unwrap();
    // The second change saw the first: the editor knows the net by its name now.
    assert_eq!(d.net_name_of("R1", "1").as_deref(), Some("SIG_A"));
    assert_eq!(said.borrow().len(), 2 + said.borrow().iter().filter(|l| l.starts_with("note")).count(), "{:?}", said.borrow());
    // A change that fails: the pin is on a net already. The sheet is as it was before it.
    let text = d.written();
    assert!(d.step(&say, &mut |d| d.connect(&["R1.1".into()], Some("OTHER"), None, &[])).is_err());
    assert_eq!(d.written(), text);
    // Nothing is on the disk yet.
    assert_eq!(std::fs::read_to_string(&file).unwrap(), on_disk);
    let now = d.now().unwrap();
    assert!(now.nets.iter().any(|n| n.ends_with("SIG_A")) && !before.nets.iter().any(|n| n.ends_with("SIG_A")));
    d.save_apart(&before, &[]).unwrap();
    assert_eq!(net(&file, "R1", "1"), "SIG_A");
    assert_eq!(net(&file, "R2", "1"), "SIG_B");

    // Two nets run together behind the editor's back (a label given the other's name): refused,
    // and the file stays as it is.
    let on_disk = std::fs::read_to_string(&file).unwrap();
    let mut d = schedit::open(&file, None).unwrap();
    let before = d.sch.clone();
    d.root = pcbcraft::sexpr::Sx::parse(&on_disk.replace("\"SIG_B\"", "\"SIG_A\"")).unwrap();
    let e = d.save_apart(&before, &[]).err().unwrap();
    assert!(e.contains("nothing was written") && e.contains("SIG_A") && e.contains("SIG_B"), "{e}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), on_disk);
}

/// KiCad 10 marks a library's own notes `(property private "NAME" "VALUE")`. Such a symbol goes on
/// the sheet without them, and every field it has is written with its name, not the word private:
/// KiCad does not open a sheet that has `(property "private" …)`.
#[test]
fn a_private_property_of_the_library_stays_there() {
    if schedit::search(Path::new("."), &["Amplifier_Operational".into(), "ADL5303ACP".into()], 1).is_empty() {
        eprintln!("no KiCad symbol libraries here: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pcbcraft-private-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::remove_file(&file).ok();
    schedit::create(&file, "test", "A4").unwrap();
    edit(&file, |d| d.add("Amplifier_Operational:ADL5303ACP", &AddOptions { at: Some((100.0, 80.0)), ..Default::default() }).map(|_| ())).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    // The library copy in the sheet keeps the note as KiCad wrote it; the placed part has none.
    assert!(!text.contains("(property \"private\""), "a field named private");
    let s = schematic::load(&file, false).unwrap();
    let y = s.sheets.iter().flat_map(|sh| &sh.symbols).find(|y| y.reference.starts_with('U')).unwrap();
    assert!(!y.fields.iter().any(|f| f.0 == "private" || f.0.starts_with("KLC_")), "{:?}", y.fields);
}

/// Two supply symbols on one wire, both named to be taken away: the second goes with the first
/// one's wire, and that is said, not refused. A name that was never on the sheet is refused
/// before anything is taken.
#[test]
fn a_part_that_went_with_another_is_not_missed() {
    if schedit::search(Path::new("."), &["power".into(), "GND".into()], 1).is_empty() {
        eprintln!("no KiCad symbol libraries here: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pcbcraft-schedit-two-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::remove_file(&file).ok();
    schedit::create(&file, "test", "A4").unwrap();
    let mut names = Vec::new();
    edit(&file, |d| {
        d.add("Device:R", &AddOptions { at: Some((100.0, 60.0)), ..Default::default() })?;
        names.push(d.add("power:GND", &AddOptions { at: Some((100.0, 80.0)), ..Default::default() })?);
        names.push(d.add("power:GND", &AddOptions { at: Some((120.0, 80.0)), ..Default::default() })?);
        Ok(())
    })
    .unwrap();
    edit(&file, |d| d.connect(&[format!("{}.1", names[0]), format!("{}.1", names[1])], None, Some("wires"), &[])).unwrap();
    let has = |r: &str| schematic::load(&file, false).unwrap().sheets.iter().flat_map(|sh| &sh.symbols).any(|y| y.reference == r);
    assert!(has(&names[0]) && has(&names[1]), "{names:?}");

    // One name is wrong: nothing is taken.
    let before = std::fs::read_to_string(&file).unwrap();
    assert!(edit(&file, |d| d.remove(&[names[0].clone(), "#PWR99".into()])).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);

    let mut said = Vec::new();
    edit(&file, |d| {
        d.remove(&names)?;
        said = d.said.clone();
        Ok(())
    })
    .unwrap();
    assert!(!has(&names[0]) && !has(&names[1]) && has("R1"), "{said:?}");
    assert_eq!(said.iter().filter(|l| l.starts_with("removed")).count(), 2, "{said:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A sheet used twice: its one resistor is R3 in the first use and R4 in the second. `set` finds
/// it by either name, on the sheet or from the top with --sheet, and what it sets holds for both.
#[test]
fn a_part_of_a_sheet_used_twice_is_found_by_either_name() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-twice-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let lib = r#"(lib_symbols (symbol "Device:R" (property "Reference" "R" (at 0 0 0)) (symbol "R_0_1" (rectangle (start -1 -2.5) (end 1 2.5)))
  (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
                  (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))"#;
    let sheet = |uuid: &str, x: f64, name: &str| format!(r#"  (sheet (at {x} 40) (size 20 20) (uuid "{uuid}") (property "Sheetname" "{name}" (at 0 0 0)) (property "Sheetfile" "slot.kicad_sch" (at 0 0 0)))"#);
    let top = format!(
        "(kicad_sch (version 20250114) (generator \"eeschema\") (uuid \"top\") (paper \"A4\") {lib}\n{}\n{}\n  (sheet_instances (path \"/\" (page \"1\"))))",
        sheet("s1", 50.0, "a"),
        sheet("s2", 100.0, "b")
    );
    let slot = format!(
        r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "slot") (paper "A4") {lib}
  (symbol (lib_id "Device:R") (at 60 50 0) (unit 1) (uuid "r") (property "Reference" "R3" (at 0 0 0)) (property "Value" "10k" (at 0 0 0)) (property "Footprint" "" (at 0 0 0))
    (instances (project "top" (path "/top/s1" (reference "R3") (unit 1)) (path "/top/s2" (reference "R4") (unit 1))))))"#
    );
    let file = dir.join("top.kicad_sch");
    std::fs::write(&file, top).unwrap();
    std::fs::write(dir.join("slot.kicad_sch"), slot).unwrap();
    std::fs::write(dir.join("top.kicad_pro"), "{}").unwrap();

    let set = |sheet: Option<&str>, r: &str, value: &str| -> Result<(), String> {
        let mut d = schedit::open(&if sheet.is_some() { file.clone() } else { dir.join("slot.kicad_sch") }, sheet)?;
        d.set(r, &SetOptions { value: Some(value.into()), ..Default::default() })?;
        d.save()
    };
    set(None, "R4", "22k").unwrap();
    let s = schematic::load(&file, false).unwrap();
    let values: Vec<&str> = s.sheets.iter().flat_map(|sh| &sh.symbols).map(|y| y.value.as_str()).collect();
    assert_eq!(values, vec!["22k", "22k"], "both uses share the symbol");
    set(Some("b"), "R4", "33k").unwrap();
    set(Some("a"), "R3", "47k").unwrap();
    let s = schematic::load(&file, false).unwrap();
    assert!(s.sheets.iter().flat_map(|sh| &sh.symbols).all(|y| y.value == "47k"));
    // From the top without --sheet, the error says where the part is.
    let e = schedit::open(&file, None).unwrap().set("R4", &SetOptions { value: Some("1k".into()), ..Default::default() }).unwrap_err();
    assert!(e.contains("--sheet"), "{e}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A pin named by its name joins a net that has other pins on it: it is the pin that was asked
/// to move, not a net joined to another by mistake (GitHub #25).
#[test]
fn a_pin_named_by_its_name_joins_a_net_that_is_there() {
    if schedit::search(Path::new("."), &["Device".into(), "R".into()], 1).is_empty() {
        eprintln!("no KiCad symbol libraries here: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pcbcraft-schedit-named-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::remove_file(&file).ok();
    schedit::create(&file, "test", "A4").unwrap();
    edit(&file, |d| {
        d.add("Device:R", &AddOptions { at: Some((100.0, 80.0)), ..Default::default() })?;
        d.add("Device:R", &AddOptions { at: Some((120.0, 80.0)), ..Default::default() })?;
        d.add("Device:LED", &AddOptions { at: Some((100.0, 110.0)), ..Default::default() }).map(|_| ())
    })
    .unwrap();
    edit(&file, |d| d.connect(&["R1.2".into(), "R2.1".into()], Some("SIG"), Some("labels"), &[])).unwrap();
    // The LED's anode is pin 2, named A.
    let mut d = schedit::open(&file, None).unwrap();
    let before = d.sch.clone();
    let pins = ["D1.A".to_string()];
    let named = d.pin_numbers(&pins);
    assert!(named.contains(&"D1.2".to_string()), "{named:?}");
    d.connect(&pins, Some("SIG"), Some("labels"), &[]).unwrap();
    d.save_apart(&before, &named).unwrap();
    assert_eq!(net(&file, "D1", "2"), "SIG");
    // Asked by the words alone, as it was: the pin's own net counted as one joined to another.
    let mut d = schedit::open(&file, None).unwrap();
    let before = d.sch.clone();
    d.connect(&["D1.K".to_string()], Some("SIG"), Some("labels"), &[]).unwrap();
    assert!(d.save_apart(&before, &["D1.K".to_string()]).is_err());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_wire_through_a_part_or_over_a_label_is_found_with_its_place() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-schcheck-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::write(
        &file,
        r#"(kicad_sch (version 20231120) (generator "test") (uuid "root") (paper "A4")
  (lib_symbols
    (symbol "Device:R"
      (symbol "R_0_1" (rectangle (start -2.54 -1.016) (end 2.54 1.016)))
      (symbol "R_1_1"
        (pin passive line (at -3.81 0 0) (length 1.27) (name "~") (number "1"))
        (pin passive line (at 3.81 0 180) (length 1.27) (name "~") (number "2")))))
  (symbol (lib_id "Device:R") (at 100.33 99.06 0) (unit 1) (property "Reference" "R1" (at 100.33 96.52 0)) (property "Value" "1k" (at 100.33 101.6 0)) (instances (project "t" (path "/root" (reference "R1") (unit 1)))))
  (wire (pts (xy 90.17 99.06) (xy 96.52 99.06)))
  (wire (pts (xy 100.33 90.17) (xy 100.33 110.49)))
  (label "SIG" (at 110.49 105.41 0))
  (wire (pts (xy 105.41 105.41) (xy 115.57 105.41)))
  (wire (pts (xy 111.76 100.33) (xy 111.76 104.14))))"#,
    )
    .unwrap();
    let d = schedit::open(&file, None).unwrap();
    // A part's body is what is drawn of it without the pins: a text beside the body, between
    // two pins, is not on the part.
    let drawn = d.drawings();
    let near = |a: f64, b: f64| (a - b).abs() < 0.001;
    let b = drawn[0].body.unwrap();
    assert!(drawn[0].reference == "R1" && near(b[0], 97.79) && near(b[2], 102.87) && near(b[1], 98.044) && near(b[3], 100.076), "{b:?}");
    assert!(drawn[0].pins.iter().any(|(n, a, e)| n == "1" && near(a.0, 96.52) && near(e.0, 97.79) && near(a.1, 99.06)), "{:?}", drawn[0].pins);
    let seen = d.wires_through();
    let said: Vec<(&str, (f64, f64))> = seen.iter().map(|x| (x.what.as_str(), ((x.at.0 * 100.0).round() / 100.0, (x.at.1 * 100.0).round() / 100.0))).collect();
    // The wire to the pin and the label's own wire are as they should be.
    assert_eq!(said.len(), 2, "{said:?}");
    assert_eq!(said[0], ("a wire goes through R1", (100.33, 99.06)), "{said:?}");
    assert_eq!(said[1].0, "a wire goes over the label SIG", "{said:?}");
    assert!((said[1].1 .0 - 111.76).abs() < 0.01 && said[1].1 .1 > 103.4 && said[1].1 .1 < 104.2, "{said:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A sheet drawn anew: parts moved as one change or not at all, a port going with its part,
/// a wire run by the points said, and a port given its place at the end of a wire.
#[test]
fn parts_move_together_and_wires_run_by_the_points_said() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-redraw-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    let part = |r: &str, x: f64, y: f64| format!(r#"(symbol (lib_id "Device:R") (at {x} {y} 0) (unit 1) (uuid "u-{r}") (property "Reference" "{r}" (at {x} {} 0)) (property "Value" "1k" (at {x} {} 0)) (instances (project "t" (path "/root" (reference "{r}") (unit 1)))))"#, y - 2.54, y + 2.54);
    std::fs::write(
        &file,
        format!(
            r#"(kicad_sch (version 20231120) (generator "test") (uuid "root") (paper "A4")
  (lib_symbols
    (symbol "Device:R"
      (symbol "R_0_1" (rectangle (start -2.54 -1.016) (end 2.54 1.016)))
      (symbol "R_1_1"
        (pin passive line (at -3.81 0 0) (length 1.27) (name "~") (number "1"))
        (pin passive line (at 3.81 0 180) (length 1.27) (name "~") (number "2")))))
  {} {} {}
  (wire (pts (xy 64.77 81.28) (xy 67.31 81.28)) (uuid "w1"))
  (hierarchical_label "PORT_A" (shape input) (at 67.31 81.28 0) (effects (font (size 1.27 1.27)) (justify left)) (uuid "h1")))"#,
            part("R1", 60.96, 81.28),
            part("R2", 91.44, 81.28),
            part("R3", 91.44, 101.6)
        ),
    )
    .unwrap();
    let at = |d: &schedit::Doc, r: &str| d.placed().iter().find(|p| p.reference == r).map(|p| (p.place.x, p.place.y)).unwrap();

    // One of two moves cannot be: neither is made.
    edit(&file, |d| {
        let e = d.move_many(&["R1+0,5.08".into(), "R3@91.44,81.28".into()]).unwrap_err();
        assert!(e.contains("R3 would lie on R2") && e.contains("nothing changed"), "{e}");
        assert_eq!(at(d, "R1"), (60.96, 81.28));
        assert_eq!(at(d, "R3"), (91.44, 101.6));
        Ok(())
    })
    .unwrap();

    // The port goes with its part, and keeps its shape.
    edit(&file, |d| d.move_many(&["R1+0,5.08".into()])).unwrap();
    let out = std::fs::read_to_string(&file).unwrap();
    assert_eq!(out.matches("(hierarchical_label \"PORT_A\"").count(), 1, "{out}");
    assert!(out.contains("(at 67.31 86.36 0)") && out.contains("(shape input)"), "{out}");
    assert_eq!(net(&file, "R1", "2"), "PORT_A");

    // A wire joins the pin's stub though a port stands at its end.
    edit(&file, |d| d.connect(&["R1.2".into(), "R2.1".into()], None, Some("wires"), &[])).unwrap();
    assert_eq!(net(&file, "R2", "1"), "PORT_A");

    // The port is given a place of its own at the end of a wire: the one on the same wire goes.
    let mut said = Vec::new();
    edit(&file, |d| {
        d.connect(&["R2.1".into()], Some("PORT_A"), None, &[(80.01, 71.12)])?;
        said = d.said.clone();
        Ok(())
    })
    .unwrap();
    let out = std::fs::read_to_string(&file).unwrap();
    assert_eq!(out.matches("(hierarchical_label \"PORT_A\"").count(), 1, "{said:?}\n{out}");
    assert!(out.contains("(at 80.01 71.12 "), "{out}");
    assert!(said.iter().any(|s| s.contains("one is enough")), "{said:?}");
    assert_eq!(net(&file, "R1", "2"), "PORT_A");
    assert_eq!(net(&file, "R2", "1"), "PORT_A");

    // A wire by a point said: it turns there.
    edit(&file, |d| d.connect(&["R1.1".into(), "R3.1".into()], None, None, &[(50.8, 101.6)])).unwrap();
    let out = std::fs::read_to_string(&file).unwrap();
    assert!(out.contains("(xy 50.8 101.6)"), "{out}");
    assert_eq!(net(&file, "R1", "1"), net(&file, "R3", "1"));
    assert_ne!(net(&file, "R1", "1"), "PORT_A");
    // A point on a wire that is there is not clear paper.
    let e = edit(&file, |d| d.connect(&["R2.2".into(), "R3.2".into()], None, None, &[(50.8, 96.52)])).unwrap_err();
    assert!(e.contains("on a wire"), "{e}");

    // Every wire square, none across another, nothing loose, no part on another.
    let s = schematic::load(&file, false).unwrap();
    assert!(s.sheets[0].wires.iter().all(|w| (w.a.0 - w.b.0).abs() < 0.001 || (w.a.1 - w.b.1).abs() < 0.001));
    assert_eq!(schematic::crossings(&s).len(), 0);
    let d = schedit::open(&file, None).unwrap();
    assert!(d.parts_on_each_other().is_empty());
    assert!(d.wires_through().is_empty(), "{:?}", d.wires_through());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A port is given a place of its own in a move, stands there joined to nothing, and a pin is
/// wired to it; a point on the pin's own wire is where a new wire leaves it.
#[test]
fn a_port_gets_its_place_and_a_wire_to_it() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-ports-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    let part = |r: &str, x: f64, y: f64| format!(r#"(symbol (lib_id "Device:R") (at {x} {y} 0) (unit 1) (uuid "u-{r}") (property "Reference" "{r}" (at {x} {} 0)) (property "Value" "1k" (at {x} {} 0)) (instances (project "t" (path "/root" (reference "{r}") (unit 1)))))"#, y - 2.54, y + 2.54);
    std::fs::write(
        &file,
        format!(
            r#"(kicad_sch (version 20231120) (generator "test") (uuid "root") (paper "A4")
  (lib_symbols
    (symbol "Device:R"
      (symbol "R_0_1" (rectangle (start -2.54 -1.016) (end 2.54 1.016)))
      (symbol "R_1_1"
        (pin passive line (at -3.81 0 0) (length 1.27) (name "~") (number "1"))
        (pin passive line (at 3.81 0 180) (length 1.27) (name "~") (number "2")))))
  {} {} {}
  (wire (pts (xy 64.77 81.28) (xy 67.31 81.28)) (uuid "w1"))
  (hierarchical_label "PORT_A" (shape input) (at 67.31 81.28 0) (effects (font (size 1.27 1.27)) (justify left)) (uuid "h1")))"#,
            part("R1", 60.96, 81.28),
            part("R2", 91.44, 81.28),
            part("R3", 91.44, 101.6)
        ),
    )
    .unwrap();

    // Joined by name to a pin whose wire reaches the port already: that pin gets no second one.
    let mut said = Vec::new();
    edit(&file, |d| {
        d.connect(&["R1.2".into(), "R3.2".into()], None, Some("labels"), &[])?;
        said = d.said.clone();
        Ok(())
    })
    .unwrap();
    let out = std::fs::read_to_string(&file).unwrap();
    assert!(said.iter().any(|s| s.contains("R1.2 is on PORT_A already")), "{said:?}");
    assert!(out.contains("(at 67.31 81.28 0)"), "{out}");
    assert_eq!(net(&file, "R3", "2"), "PORT_A");
    edit(&file, |d| d.disconnect(&["R3.2".into()])).unwrap();

    // Not onto a pin's end: it would be joined there.
    let e = edit(&file, |d| d.move_many(&["PORT_A@87.63,81.28".into()])).unwrap_err();
    assert!(e.contains("joined there already"), "{e}");

    // Off its pin to clear paper: the pin is told to be off the net, and its stub goes.
    let mut said = Vec::new();
    edit(&file, |d| {
        d.move_many(&["PORT_A@121.92,71.12".into()])?;
        said = d.said.clone();
        Ok(())
    })
    .unwrap();
    assert!(said.iter().any(|s| s.contains("R1.2 is off PORT_A")), "{said:?}");
    let out = std::fs::read_to_string(&file).unwrap();
    assert_eq!(out.matches("(hierarchical_label \"PORT_A\"").count(), 1, "{out}");
    assert!(out.contains("(at 121.92 71.12 0)") && out.contains("(shape input)"), "{out}");
    assert!(!out.contains("(xy 67.31 81.28)"), "{out}");

    // Two pins in one line are joined by one straight wire, no step at a stub's end.
    edit(&file, |d| d.connect(&["R1.2".into(), "R2.1".into()], None, Some("wires"), &[])).unwrap();
    let s = schematic::load(&file, false).unwrap();
    assert!(s.sheets[0].wires.iter().all(|w| (w.a.1 - 81.28).abs() < 0.001 && (w.b.1 - 81.28).abs() < 0.001), "{:?}", s.sheets[0].wires.iter().map(|w| (w.a, w.b)).collect::<Vec<_>>());
    assert_eq!(net(&file, "R1", "2"), net(&file, "R2", "1"));

    // Named for the port, the pin's wires are led to it, and it reads on as it stood.
    edit(&file, |d| d.connect(&["R2.1".into()], Some("PORT_A"), None, &[])).unwrap();
    let out = std::fs::read_to_string(&file).unwrap();
    assert_eq!(out.matches("(hierarchical_label \"PORT_A\"").count(), 1, "{out}");
    assert!(out.contains("(at 121.92 71.12 0)"), "{out}");
    assert_eq!(net(&file, "R1", "2"), "PORT_A");
    assert_eq!(net(&file, "R2", "1"), "PORT_A");

    // A point on the first pin's own wire: the new wire leaves the net there.
    edit(&file, |d| d.connect(&["R2.1".into(), "R3.1".into()], None, None, &[(76.2, 81.28)])).unwrap();
    assert_eq!(net(&file, "R3", "1"), "PORT_A");
    let s = schematic::load(&file, false).unwrap();
    assert!(s.sheets[0].wires.iter().all(|w| (w.a.0 - w.b.0).abs() < 0.001 || (w.a.1 - w.b.1).abs() < 0.001));
    assert!(s.sheets[0].wires.iter().any(|w| (w.a.0 - 76.2).abs() < 0.001 && (w.a.1 - 81.28).abs() < 0.001 || (w.b.0 - 76.2).abs() < 0.001 && (w.b.1 - 81.28).abs() < 0.001));
    assert_eq!(schematic::crossings(&s).len(), 0);
    let d = schedit::open(&file, None).unwrap();
    assert!(d.wires_through().is_empty(), "{:?}", d.wires_through());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A test point standing on a line is met at its tip from the side: the line runs straight under
/// it. A wire with a step in it is told by `bends`, one with a corner or none is not.
#[test]
fn a_line_runs_straight_under_a_test_point() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-tip-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    let part = |r: &str, x: f64, y: f64| format!(r#"(symbol (lib_id "Device:R") (at {x} {y} 0) (unit 1) (uuid "u-{r}") (property "Reference" "{r}" (at {x} {} 0)) (property "Value" "1k" (at {x} {} 0)) (instances (project "t" (path "/root" (reference "{r}") (unit 1)))))"#, y - 2.54, y + 2.54);
    std::fs::write(
        &file,
        format!(
            r#"(kicad_sch (version 20231120) (generator "test") (uuid "root") (paper "A4")
  (lib_symbols
    (symbol "Device:R"
      (symbol "R_0_1" (rectangle (start -2.54 -1.016) (end 2.54 1.016)))
      (symbol "R_1_1"
        (pin passive line (at -3.81 0 0) (length 1.27) (name "~") (number "1"))
        (pin passive line (at 3.81 0 180) (length 1.27) (name "~") (number "2"))))
    (symbol "Connector:TestPoint"
      (symbol "TestPoint_0_1" (circle (center 0 3.302) (radius 0.762)))
      (symbol "TestPoint_1_1"
        (pin passive line (at 0 0 90) (length 2.54) (name "1") (number "1")))))
  {} {} {} {}
  (symbol (lib_id "Connector:TestPoint") (at 76.2 81.28 0) (unit 1) (uuid "u-TP1") (property "Reference" "TP1" (at 78.74 76.2 0)) (property "Value" "TP" (at 78.74 78.74 0)) (instances (project "t" (path "/root" (reference "TP1") (unit 1))))))"#,
            part("R1", 60.96, 81.28),
            part("R2", 91.44, 81.28),
            part("R3", 60.96, 101.6),
            part("R4", 91.44, 104.14)
        ),
    )
    .unwrap();

    edit(&file, |d| d.connect(&["R1.2".into(), "TP1.1".into(), "R2.1".into()], None, Some("wires"), &[])).unwrap();
    let s = schematic::load(&file, false).unwrap();
    let w: Vec<_> = s.sheets[0].wires.iter().map(|w| (w.a, w.b)).collect();
    assert!(w.iter().all(|(a, b)| (a.1 - 81.28).abs() < 0.001 && (b.1 - 81.28).abs() < 0.001), "{w:?}");
    assert_eq!(net(&file, "R1", "2"), net(&file, "TP1", "1"));
    assert_eq!(net(&file, "R2", "1"), net(&file, "TP1", "1"));
    let d = schedit::open(&file, None).unwrap();
    assert!(d.bends().is_empty(), "{:?}", d.bends().iter().map(|b| &b.what).collect::<Vec<_>>());

    // Two pins a grid step out of line: the wire between them steps aside, and is told so.
    edit(&file, |d| d.connect(&["R3.2".into(), "R4.1".into()], None, Some("wires"), &[])).unwrap();
    let d = schedit::open(&file, None).unwrap();
    let b = d.bends();
    assert_eq!(b.len(), 1, "{:?}", b.iter().map(|b| &b.what).collect::<Vec<_>>());
    assert!(b[0].what.contains("R3.2") && b[0].what.contains("R4.1") && b[0].what.contains("steps aside by 2.54 mm"), "{}", b[0].what);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A wire that runs on past a port's own point lies under its frame, and is told; a pin moved off
/// the end of its wire is told with the wire's end.
#[test]
fn a_wire_under_its_own_port_and_a_pin_moved_off_are_told() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-under-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    let part = |r: &str, x: f64, y: f64| format!(r#"(symbol (lib_id "Device:R") (at {x} {y} 0) (unit 1) (uuid "u-{r}") (property "Reference" "{r}" (at {x} {} 0)) (property "Value" "1k" (at {x} {} 0)) (instances (project "t" (path "/root" (reference "{r}") (unit 1)))))"#, y - 2.54, y + 2.54);
    std::fs::write(
        &file,
        format!(
            r#"(kicad_sch (version 20231120) (generator "test") (uuid "root") (paper "A4")
  (lib_symbols
    (symbol "Device:R"
      (symbol "R_0_1" (rectangle (start -2.54 -1.016) (end 2.54 1.016)))
      (symbol "R_1_1"
        (pin passive line (at -3.81 0 0) (length 1.27) (name "~") (number "1"))
        (pin passive line (at 3.81 0 180) (length 1.27) (name "~") (number "2")))))
  {} {}
  (wire (pts (xy 64.77 81.28) (xy 80.01 81.28)) (uuid "w1"))
  (hierarchical_label "PORT_A" (shape input) (at 67.31 81.28 0) (effects (font (size 1.27 1.27)) (justify left)) (uuid "h1"))
  (wire (pts (xy 64.77 101.6) (xy 76.2 101.6)) (uuid "w2")))"#,
            part("R1", 60.96, 81.28),
            part("R2", 60.96, 101.6)
        ),
    )
    .unwrap();
    let d = schedit::open(&file, None).unwrap();
    let t = d.wires_through();
    assert!(t.iter().any(|x| x.what.contains("over the label PORT_A")), "{:?}", t.iter().map(|x| &x.what).collect::<Vec<_>>());
    let off = d.pins_off_wires();
    assert_eq!(off.len(), 0, "{:?}", off.iter().map(|x| &x.what).collect::<Vec<_>>());
    // R2 moved off the wire at its pin 2 by a grid step and a half.
    let s = std::fs::read_to_string(&file).unwrap().replace("(at 60.96 101.6 0)", "(at 57.15 101.6 0)");
    std::fs::write(&file, s).unwrap();
    let d = schedit::open(&file, None).unwrap();
    let off = d.pins_off_wires();
    assert_eq!(off.len(), 1, "{:?}", off.iter().map(|x| &x.what).collect::<Vec<_>>());
    assert!(off[0].what.starts_with("R2.2 stands 3.81 mm from the free end of a wire at (64.77, 101.6)"), "{}", off[0].what);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part whose pin sits on a line where it branches is told; moved off the line, the line stays
/// whole and a short wire leads from a dot on it to the pin.
#[test]
fn a_part_moved_off_a_line_leaves_the_line_and_a_dot() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-tee-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    let part = |r: &str, x: f64, y: f64, a: f64| format!(r#"(symbol (lib_id "Device:R") (at {x} {y} {a}) (unit 1) (uuid "u-{r}") (property "Reference" "{r}" (at {} {y} 0)) (property "Value" "1k" (at {} {} 0)) (instances (project "t" (path "/root" (reference "{r}") (unit 1)))))"#, x + 2.54, x + 2.54, y + 2.54);
    std::fs::write(
        &file,
        format!(
            r#"(kicad_sch (version 20231120) (generator "test") (uuid "root") (paper "A4")
  (lib_symbols
    (symbol "Device:R"
      (symbol "R_0_1" (rectangle (start -2.54 -1.016) (end 2.54 1.016)))
      (symbol "R_1_1"
        (pin passive line (at -3.81 0 0) (length 1.27) (name "~") (number "1"))
        (pin passive line (at 3.81 0 180) (length 1.27) (name "~") (number "2")))))
  {} {} {}
  (wire (pts (xy 64.77 81.28) (xy 76.2 81.28)) (uuid "w1"))
  (wire (pts (xy 76.2 81.28) (xy 87.63 81.28)) (uuid "w2")))"#,
            part("R1", 60.96, 81.28, 0.0),
            part("R3", 91.44, 81.28, 0.0),
            part("R2", 76.2, 77.47, 90.0)
        ),
    )
    .unwrap();
    let d = schedit::open(&file, None).unwrap();
    assert_eq!(d.pins_on_lines().len(), 1, "{:?}", d.pins_on_lines().iter().map(|x| &x.what).collect::<Vec<_>>());
    assert_eq!(d.dots_missing(), vec![(76.2, 81.28)]);
    let r2 = d.placed().into_iter().find(|p| p.reference == "R2").unwrap();
    let q = r2.pins.iter().find(|q| (q.y - 81.28).abs() < 0.01).unwrap().clone();
    let by = format!("R2+{},{}", -q.out.0 * 2.54 + 0.0, -q.out.1 * 2.54 + 0.0);
    let before = net(&file, "R1", "2");
    edit(&file, |d| d.move_many(&[by.clone()])).unwrap();
    let out = std::fs::read_to_string(&file).unwrap();
    assert!(out.contains("(junction") && out.contains("(at 76.2 81.28)"), "{out}");
    let s = schematic::load(&file, false).unwrap();
    let w: Vec<_> = s.sheets[0].wires.iter().map(|w| (w.a, w.b)).collect();
    let on_line: f64 = w.iter().filter(|(a, b)| (a.1 - 81.28).abs() < 0.01 && (b.1 - 81.28).abs() < 0.01).map(|(a, b)| (a.0 - b.0).abs()).sum();
    assert!((on_line - 22.86).abs() < 0.01, "{w:?}");
    assert!(w.iter().any(|(a, b)| (a.0 - 76.2).abs() < 0.01 && (b.0 - 76.2).abs() < 0.01 && ((a.1 - b.1).abs() - 2.54).abs() < 0.01), "{w:?}");
    assert_eq!(net(&file, "R2", &q.number), before);
    assert_eq!(net(&file, "R3", "1"), before);
    let d = schedit::open(&file, None).unwrap();
    assert!(d.pins_on_lines().is_empty() && d.dots_missing().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A sheet pcbcraft saves is the sheet KiCad saves: KiCad's own save of it changes no byte, so
/// what the user changes there is all that shows in the file. Needs KiCad 10's command.
#[test]
fn kicad_saves_the_sheet_as_it_was_written() {
    if schedit::search(Path::new("."), &["Amplifier_Operational".into(), "LM358".into()], 1).is_empty() {
        eprintln!("no KiCad symbol libraries here: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pcbcraft-schform-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::remove_file(&file).ok();
    schedit::create(&file, "test", "A4").unwrap();
    let kicad_save = |f: &Path| pcbcraft::kicad::run_cli(&["sch", "upgrade", "--force", &f.to_string_lossy()]).is_ok();
    let newer = |f: &Path| std::fs::read_to_string(f).unwrap().lines().nth(1).is_some_and(|l| l.trim() > "(version 20250114)");
    if !kicad_save(&file) || !newer(&file) {
        eprintln!("no KiCad 10 here to save the sheet: skipped");
        std::fs::remove_dir_all(&dir).ok();
        return;
    }
    edit(&file, |d| {
        d.add("Device:R", &AddOptions { value: Some("1k".into()), at: Some((100.33, 80.01)), rot: 90.0, ..Default::default() })?;
        d.add("Device:LED", &AddOptions { at: Some((100.33, 100.33)), ..Default::default() })?;
        d.add("Transistor_FET:2N7002", &AddOptions { at: Some((130.81, 100.33)), ..Default::default() })?;
        d.add("Amplifier_Operational:LM358", &AddOptions { at: Some((160.02, 60.96)), ..Default::default() }).map(|_| ())
    })
    .unwrap();
    edit(&file, |d| d.connect(&["R1.2".into(), "D1.2".into()], None, Some("wires"), &[])).unwrap();
    edit(&file, |d| d.connect(&["D1.1".into(), "Q1.3".into()], None, Some("wires"), &[])).unwrap();
    edit(&file, |d| d.connect(&["Q1.1".into()], Some("DRIVE"), Some("labels"), &[])).unwrap();
    edit(&file, |d| d.connect(&["Q1.2".into()], Some("GND"), None, &[])).unwrap();
    edit(&file, |d| d.connect(&["R1.1".into()], Some("+3V3"), None, &[])).unwrap();
    edit(&file, |d| {
        d.text("A note", 50.8, 50.8, 2.0);
        Ok(())
    })
    .unwrap();
    let ours = std::fs::read_to_string(&file).unwrap();
    assert!(kicad_save(&file));
    let theirs = std::fs::read_to_string(&file).unwrap();
    let differ: Vec<(&str, &str)> = ours.lines().zip(theirs.lines()).filter(|(a, b)| a != b).take(6).collect();
    assert!(ours == theirs, "KiCad wrote it otherwise, {} lines to {}: {differ:#?}", ours.lines().count(), theirs.lines().count());
    std::fs::remove_dir_all(&dir).ok();
}

/// The name of a wired net stands on the wire: pins taken off it take the wire and the name, and
/// joined again there is one name, not a second one beside the first.
#[test]
fn a_name_goes_with_the_wire_it_stood_on() {
    if schedit::search(Path::new("."), &["Device".into(), "C".into()], 1).is_empty() {
        eprintln!("no KiCad symbol libraries here: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pcbcraft-names-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    schedit::create(&file, "test", "A4").unwrap();
    for i in 0..4 {
        edit(&file, |d| d.add("Device:C", &AddOptions { value: Some("1u".into()), at: Some((101.6 + 12.7 * i as f64, 101.6)), ..Default::default() }).map(|_| ())).unwrap();
    }
    let pins: Vec<String> = (1..=4).map(|n| format!("C{n}.1")).collect();
    let names = |file: &Path| schematic::load(file, false).unwrap().sheets[0].labels.iter().filter(|l| l.text == "VDD_SOC_IN").count();
    edit(&file, |d| d.connect(&pins, Some("VDD_SOC_IN"), Some("wires"), &[])).unwrap();
    assert_eq!(names(&file), 1);
    // One pin off, whichever: the others keep the net and its name, wherever it stood.
    let whole = std::fs::read_to_string(&file).unwrap();
    for off in [0, 3] {
        std::fs::write(&file, &whole).unwrap();
        edit(&file, |d| d.disconnect(&pins[off..off + 1])).unwrap();
        for c in (0..4).filter(|c| *c != off) {
            assert_eq!(net(&file, &format!("C{}", c + 1), "1"), "VDD_SOC_IN", "C{} with C{} off", c + 1, off + 1);
        }
        assert_eq!(names(&file), 1);
    }
    // So too when the part itself goes.
    std::fs::write(&file, &whole).unwrap();
    edit(&file, |d| d.remove(&["C1".into()])).unwrap();
    assert_eq!(net(&file, "C3", "1"), "VDD_SOC_IN");
    std::fs::write(&file, &whole).unwrap();
    edit(&file, |d| d.disconnect(&pins)).unwrap();
    assert_eq!(names(&file), 0);
    edit(&file, |d| d.connect(&pins, Some("VDD_SOC_IN"), Some("wires"), &[])).unwrap();
    assert_eq!(names(&file), 1);
    assert!(schematic::loose_labels(&schematic::load(&file, false).unwrap()).is_empty());

    // A label left by something else before: an edit elsewhere leaves it, asked it goes. A port
    // stays, it is the sheet's.
    let t = std::fs::read_to_string(&file).unwrap();
    let end = t.trim_end().strip_suffix(')').unwrap();
    std::fs::write(&file, format!("{end}\n(label \"OLD\" (at 50.8 50.8 0) (uuid \"a1\"))\n(hierarchical_label \"PORT\" (shape input) (at 50.8 63.5 0) (uuid \"a2\"))\n)\n")).unwrap();
    let loose = |file: &Path| schematic::loose_labels(&schematic::load(file, false).unwrap()).into_iter().map(|l| l.1).collect::<Vec<_>>();
    edit(&file, |d| d.disconnect(&["C4.1".into()])).unwrap();
    assert_eq!(loose(&file).len(), 2);
    edit(&file, |d| {
        d.remove_loose_labels();
        Ok(())
    })
    .unwrap();
    assert_eq!(loose(&file), vec!["PORT".to_string()]);
    assert_eq!(net(&file, "C1", "1"), "VDD_SOC_IN");
    std::fs::remove_dir_all(&dir).ok();
}

/// A ground under one part and a supply over the next, close: their names lie on each other,
/// which is told, and tidy moves one clear.
#[test]
fn names_of_two_supplies_on_each_other_are_told_and_moved() {
    if schedit::search(Path::new("."), &["Device".into(), "C".into()], 1).is_empty() {
        eprintln!("no KiCad symbol libraries here: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pcbcraft-supplies-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    schedit::create(&file, "test", "A4").unwrap();
    edit(&file, |d| {
        d.add("Device:C", &AddOptions { value: Some("1u".into()), at: Some((101.6, 101.6)), ..Default::default() })?;
        d.add("Device:R", &AddOptions { value: Some("1k".into()), at: Some((101.6, 121.92)), ..Default::default() }).map(|_| ())
    })
    .unwrap();
    edit(&file, |d| d.connect(&["C1.2".into()], Some("GND"), None, &[])).unwrap();
    assert!(schedit::open(&file, None).unwrap().supply_names_on_each_other().is_empty());
    edit(&file, |d| d.connect(&["R1.1".into()], Some("+3V3"), None, &[])).unwrap();
    assert_eq!(schedit::open(&file, None).unwrap().supply_names_on_each_other().len(), 1);
    let Ok(done) = schedit::tidy(&file, None, true) else {
        eprintln!("no kicad-cli here: the drawing is not made");
        return;
    };
    assert!(done.found.iter().any(|(w, _)| w.contains("lies over the supply name")), "{:?}", done.found);
    assert!(schedit::open(&file, None).unwrap().supply_names_on_each_other().is_empty(), "{:?} {:?}", done.moved, done.left);
    assert!(schedit::tidy(&file, None, false).unwrap().found.is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

/// Texts with room only upright beside their part are put there once; run again, nothing moves.
/// Names side by side with a gap between them are not told as lying on each other.
#[test]
fn texts_put_upright_stay_and_names_side_by_side_are_clear() {
    let text = r#"(kicad_sch (version 20250114) (generator "test") (uuid "root") (paper "A4")
  (lib_symbols (symbol "Device:R" (symbol "R_0_1" (rectangle (start -1 -2.5) (end 1 2.5) (stroke (width 0.254) (type default)) (fill (type none))))
    (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
                    (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))
  (symbol (lib_id "Device:R") (at 101.6 101.6 0) (unit 1) (uuid "u1")
    (property "Reference" "FB1" (at 101.6 101.6 0) (effects (font (size 1.27 1.27))))
    (property "Value" "600R@100MHz" (at 101.6 101.6 0) (effects (font (size 1.27 1.27))))
    (instances (project "t" (path "/root" (reference "FB1") (unit 1)))))
  (wire (pts (xy 95.25 76.2) (xy 95.25 127)) (uuid "w1"))
  (wire (pts (xy 109.22 76.2) (xy 109.22 127)) (uuid "w2"))
  (label "ENET1_TX_CLK_SOC" (at 127 50.8 0) (effects (font (size 1.27 1.27)) (justify left bottom)) (uuid "l1"))
  (label "WL_D2" (at 146.05 50.8 0) (effects (font (size 1.27 1.27)) (justify left bottom)) (uuid "l2")))"#;
    let dir = std::env::temp_dir().join(format!("pcbcraft-upright-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::write(&file, text).unwrap();
    let on_top = schedit::open(&file, None).unwrap().labels_on_each_other();
    assert!(on_top.is_empty(), "{on_top:?}");
    std::fs::write(&file, text.replace("146.05 50.8", "139.7 50.8")).unwrap();
    assert_eq!(schedit::open(&file, None).unwrap().labels_on_each_other().len(), 1);
    std::fs::write(&file, text).unwrap();
    let Ok(done) = schedit::tidy(&file, None, true) else {
        eprintln!("no kicad-cli here: the drawing is not made");
        return;
    };
    assert!(done.moved.iter().any(|m| m.contains("upright beside it")), "{:?} {:?}", done.moved, done.left);
    let once = std::fs::read_to_string(&file).unwrap();
    let again = schedit::tidy(&file, None, true).unwrap();
    assert!(again.moved.is_empty(), "{:?}", again.moved);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), once);
    std::fs::remove_dir_all(&dir).ok();
}
