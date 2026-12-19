// SPDX-License-Identifier: Apache-2.0
//! A changed schematic against a routed board: what differs, in the board's terms.

use pcbcraft::kicad;
use pcbcraft::sexpr::Sx;
use pcbcraft::update::{plan, take_up, Change, Plan};

const BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (gr_rect (start 0 0) (end 40 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "R_0603" (layer "F.Cu") (at 10 10) (property "Reference" "R1" (at 0 -1.5) (layer "F.SilkS")) (property "Value" "10k" (at 0 1.5) (layer "F.Fab"))
    (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net "A"))
    (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net "Net-(R1-Pad2)")))
  (footprint "R_0603" (layer "F.Cu") (at 20 10) (property "Reference" "R2" (at 0 -1.5) (layer "F.SilkS")) (property "Value" "1k" (at 0 1.5) (layer "F.Fab"))
    (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net "Net-(R1-Pad2)"))
    (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net "B")))
  (footprint "R_0603" (layer "F.Cu") (at 30 10) (property "Reference" "R3" (at 0 -1.5) (layer "F.SilkS")) (property "Value" "1k" (at 0 1.5) (layer "F.Fab"))
    (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net "B"))
    (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net "A")))
  (segment (start 10.8 10) (end 19.2 10) (width 0.25) (layer "F.Cu") (net "Net-(R1-Pad2)") (uuid "s1"))
  (segment (start 20.8 10) (end 29.2 10) (width 0.25) (layer "F.Cu") (net "B") (uuid "s2"))
)"#;

/// R1 gets another value, the net between R1 and R2 a name, R2's second pad goes from B to A, R3
/// is gone and R4 is new.
const NETLIST: &str = r#"(export (version "E")
  (components
    (comp (ref "R1") (value "22k") (footprint "R_0603"))
    (comp (ref "R2") (value "1k") (footprint "R_0603"))
    (comp (ref "R4") (value "100") (footprint "R_0603")))
  (nets
    (net (code "1") (name "A") (node (ref "R1") (pin "1")) (node (ref "R2") (pin "2")) (node (ref "R4") (pin "1")))
    (net (code "2") (name "/MID") (node (ref "R1") (pin "2")) (node (ref "R2") (pin "1")))))"#;

#[test]
fn the_differences_in_the_boards_terms() {
    let (b, _) = kicad::parse(BOARD).unwrap();
    let net = Sx::parse(NETLIST).unwrap();
    let p = plan(&b, &net);
    let has = |c: Change| assert!(p.changes.contains(&c), "{c:?} not in {:#?}", p.changes);
    has(Change::Value { part: "R1".into(), from: "10k".into(), to: "22k".into() });
    has(Change::Rename { from: "Net-(R1-Pad2)".into(), to: "/MID".into() });
    has(Change::PadNet { part: "R2".into(), pad: "2".into(), from: "B".into(), to: "A".into() });
    has(Change::Removed { part: "R3".into() });
    has(Change::Added { part: "R4".into(), footprint: "R_0603".into() });
    assert_eq!(p.changes.len(), 5, "{:#?}", p.changes);

    // The copper that ended in R2's changed pad goes, and so does R3's; the renamed net's stays.
    let mut now = b.clone();
    now.parts.retain(|q| q.refdes != "R3");
    let only_pad = Plan { changes: p.changes.iter().filter(|c| matches!(c, Change::PadNet { .. } | Change::Removed { .. })).cloned().collect(), notes: vec![], skipped: vec![] };
    let done = take_up(&b, &mut now, &only_pad);
    assert_eq!(done.tracks, 1, "the track from R2.2 to R3.1");
    assert_eq!(now.tracks.len(), 1);
    assert_eq!(now.net_name(now.tracks[0].net), "Net-(R1-Pad2)");
}

/// A footprint from the project's own library by `${KIPRJMOD}`, the board named by its
/// bare file name in its folder; and one in no library, kept with its copper.
#[test]
fn the_project_library_by_a_bare_name_and_a_change_not_made() {
    use pcbcraft::update::write;
    let dir = std::env::temp_dir().join(format!("pcbcraft-update-lib-{}", std::process::id()));
    let lib = dir.join("lib/mylib.pretty");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::write(dir.join("fp-lib-table"), "(fp_lib_table (version 7)\n  (lib (name \"mylib\") (type \"KiCad\") (uri \"${KIPRJMOD}/lib/mylib.pretty\") (options \"\") (descr \"\")))\n").unwrap();
    std::fs::write(
        lib.join("R_0805.kicad_mod"),
        "(footprint \"R_0805\" (layer \"F.Cu\")\n  (pad \"1\" smd rect (at -1 0) (size 1 1.2) (layers \"F.Cu\" \"F.Mask\"))\n  (pad \"2\" smd rect (at 1 0) (size 1 1.2) (layers \"F.Cu\" \"F.Mask\")))\n",
    )
    .unwrap();
    std::env::set_current_dir(&dir).unwrap();
    let (b, mut doc) = kicad::parse(BOARD).unwrap();
    let net = Sx::parse(
        r#"(export (version "E") (components (comp (ref "R1") (value "10k") (footprint "mylib:R_0805")) (comp (ref "R2") (value "1k") (footprint "nolib:R_0805")) (comp (ref "R3") (value "1k") (footprint "R_0603")))
  (nets (net (code "1") (name "A") (node (ref "R1") (pin "1")) (node (ref "R3") (pin "2"))) (net (code "2") (name "Net-(R1-Pad2)") (node (ref "R1") (pin "2")) (node (ref "R2") (pin "1"))) (net (code "3") (name "B") (node (ref "R2") (pin "2")) (node (ref "R3") (pin "1")))))"#,
    )
    .unwrap();
    let mut p = plan(&b, &net);
    assert_eq!(p.changes.len(), 2, "{:#?}", p.changes);
    write(&mut doc, &b, &mut p, &net, std::path::Path::new("board.kicad_pcb")).unwrap();
    assert_eq!(p.changes, vec![Change::Footprint { part: "R1".into(), from: "R_0603".into(), to: "mylib:R_0805".into() }], "{:?}", p.notes);
    assert_eq!(p.skipped.len(), 1, "R2's footprint is in no library");
    let (mut now, _) = kicad::reparse(&doc, std::path::Path::new("board.kicad_pcb")).unwrap();
    let r1 = now.parts.iter().find(|q| q.refdes == "R1").unwrap();
    assert_eq!(r1.footprint, "mylib:R_0805");
    // R1's copper goes; R2 was kept, and so is the track between R2 and R3.
    let done = take_up(&b, &mut now, &p);
    assert_eq!(done.tracks, 1, "{done:?}");
    assert_eq!(now.net_name(now.tracks[0].net), "B");
    // The nets of R1's pads are open, B (R2 kept) is not.
    assert_eq!(done.open, vec!["A".to_string(), "Net-(R1-Pad2)".to_string()]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pad leaves a net of two pads: the one pad left joins nothing, so the whole run of the net goes,
/// its vias included, not only the piece from the changed pad to the first via.
#[test]
fn a_net_left_with_one_pad_loses_its_whole_run() {
    let board = BOARD.replace(
        r#"  (segment (start 10.8 10) (end 19.2 10) (width 0.25) (layer "F.Cu") (net "Net-(R1-Pad2)") (uuid "s1"))"#,
        r#"  (segment (start 10.8 10) (end 13 10) (width 0.25) (layer "F.Cu") (net "Net-(R1-Pad2)") (uuid "s1"))
  (via (at 13 10) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "Net-(R1-Pad2)") (uuid "v1"))
  (segment (start 13 10) (end 17 10) (width 0.25) (layer "B.Cu") (net "Net-(R1-Pad2)") (uuid "s3"))
  (via (at 17 10) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "Net-(R1-Pad2)") (uuid "v2"))
  (segment (start 17 10) (end 19.2 10) (width 0.25) (layer "F.Cu") (net "Net-(R1-Pad2)") (uuid "s4"))"#,
    );
    let (b, _) = kicad::parse(&board).unwrap();
    let p = Plan { changes: vec![Change::PadNet { part: "R1".into(), pad: "2".into(), from: "Net-(R1-Pad2)".into(), to: "A".into() }], ..Default::default() };
    let mut now = b.clone();
    let done = take_up(&b, &mut now, &p);
    assert_eq!((done.tracks, done.vias), (3, 2), "the whole run, both vias with it");
    assert_eq!(now.tracks.iter().filter(|t| now.net_name(t.net) == "Net-(R1-Pad2)").count(), 0);
    assert_eq!(now.vias.iter().filter(|v| now.net_name(v.net) == "Net-(R1-Pad2)").count(), 0);
}

/// A pad leaves a plane net: its stub to the plane and the via at its end go, so that the way out
/// of the pad is free for its new net; a via that only stitches the plane stays.
#[test]
fn the_via_to_the_plane_goes_with_the_pad_that_left_it() {
    let board = BOARD.replace(
        r#"  (segment (start 10.8 10) (end 19.2 10) (width 0.25) (layer "F.Cu") (net "Net-(R1-Pad2)") (uuid "s1"))"#,
        r#"  (segment (start 10.8 10) (end 13 10) (width 0.25) (layer "F.Cu") (net "Net-(R1-Pad2)") (uuid "s1"))
  (via (at 13 10) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "Net-(R1-Pad2)") (uuid "v1"))
  (via (at 16 14) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "Net-(R1-Pad2)") (uuid "v2"))
  (zone (net "Net-(R1-Pad2)") (net_name "Net-(R1-Pad2)") (layer "B.Cu") (polygon (pts (xy 1 1) (xy 29 1) (xy 29 19) (xy 1 19))))"#,
    );
    let (b, _) = kicad::parse(&board).unwrap();
    let n = b.net_id("Net-(R1-Pad2)").unwrap();
    assert!(b.zone_layers(n) != 0, "the net has a zone");
    assert_eq!(b.vias.len(), 2);
    let p = Plan { changes: vec![Change::PadNet { part: "R1".into(), pad: "2".into(), from: "Net-(R1-Pad2)".into(), to: "A".into() }], ..Default::default() };
    let mut now = b.clone();
    let done = take_up(&b, &mut now, &p);
    assert_eq!((done.tracks, done.vias), (1, 1), "the stub and the via at its end");
    assert_eq!(now.vias.len(), 1);
    assert!((now.vias[0].pos.x - 16.0).abs() < 1e-9, "the stitching via stays");
}

/// R1's symbol says "do not populate" and R2's "exclude from bill of materials"; R3 is not fitted
/// on the board and its symbol no longer says so.
#[test]
fn what_the_symbol_says_of_fitting_comes_to_the_board() {
    let board = BOARD.replacen(r#"(at 30 10) (property"#, r#"(at 30 10) (attr smd dnp) (property"#, 1);
    let netlist = r#"(export (version "E")
  (components
    (comp (ref "R1") (value "10k") (footprint "R_0603") (property (name "dnp")))
    (comp (ref "R2") (value "1k") (footprint "R_0603") (property (name "exclude_from_bom")))
    (comp (ref "R3") (value "1k") (footprint "R_0603")))
  (nets
    (net (code "1") (name "A") (node (ref "R1") (pin "1")) (node (ref "R3") (pin "2")))
    (net (code "2") (name "Net-(R1-Pad2)") (node (ref "R1") (pin "2")) (node (ref "R2") (pin "1")))
    (net (code "3") (name "B") (node (ref "R2") (pin "2")) (node (ref "R3") (pin "1")))))"#;
    let (b, mut doc) = kicad::parse(&board).unwrap();
    assert!(b.parts.iter().find(|p| p.refdes == "R3").unwrap().has_attr("dnp"));
    let net = Sx::parse(netlist).unwrap();
    let mut p = plan(&b, &net);
    assert_eq!(
        p.changes,
        vec![
            Change::Attr { part: "R1".into(), attr: "dnp", on: true },
            Change::Attr { part: "R2".into(), attr: "exclude_from_bom", on: true },
            Change::Attr { part: "R3".into(), attr: "dnp", on: false },
        ]
    );
    assert!(p.changes[0].line().starts_with("not fitted R1"), "{}", p.changes[0].line());
    pcbcraft::update::write(&mut doc, &b, &mut p, &net, std::path::Path::new("board.kicad_pcb")).unwrap();
    let (now, ndoc) = kicad::reparse(&doc, std::path::Path::new("board.kicad_pcb")).unwrap();
    let part = |r: &str| now.parts.iter().find(|q| q.refdes == r).unwrap();
    assert!(part("R1").has_attr("dnp") && part("R2").has_attr("exclude_from_bom") && !part("R3").has_attr("dnp"));
    // R3 keeps what else it was, and nothing more is left to do.
    assert!(part("R3").has_attr("smd"));
    assert!(plan(&now, &net).changes.is_empty());
    // The bill of materials follows: only R3 is bought.
    let (lines, _) = pcbcraft::fab::bom_lines(&now);
    assert_eq!(lines.iter().flat_map(|l| l.refs.iter().cloned()).collect::<Vec<_>>(), vec!["R3".to_string()]);
    let _ = ndoc;
}

/// A new part whose symbol says it is not fitted comes to the board not fitted, at once: the
/// bill of materials made right after the update does not count it, and a second update finds
/// nothing left to say.
#[test]
fn a_new_part_not_fitted_comes_not_fitted() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-update-dnp-{}", std::process::id()));
    let lib = dir.join("lib/mylib.pretty");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::write(dir.join("fp-lib-table"), "(fp_lib_table (version 7)\n  (lib (name \"mylib\") (type \"KiCad\") (uri \"${KIPRJMOD}/lib/mylib.pretty\") (options \"\") (descr \"\")))\n").unwrap();
    std::fs::write(
        lib.join("R_0805.kicad_mod"),
        "(footprint \"R_0805\" (layer \"F.Cu\")\n  (property \"Reference\" \"REF**\" (at 0 -1.5) (layer \"F.SilkS\"))\n  (property \"Value\" \"R_0805\" (at 0 1.5) (layer \"F.Fab\"))\n  (attr smd)\n  (pad \"1\" smd rect (at -1 0) (size 1 1.2) (layers \"F.Cu\" \"F.Mask\"))\n  (pad \"2\" smd rect (at 1 0) (size 1 1.2) (layers \"F.Cu\" \"F.Mask\")))\n",
    )
    .unwrap();
    let file = dir.join("board.kicad_pcb");
    let netlist = r#"(export (version "E")
  (components
    (comp (ref "R1") (value "10k") (footprint "R_0603"))
    (comp (ref "R2") (value "1k") (footprint "R_0603"))
    (comp (ref "R3") (value "1k") (footprint "R_0603"))
    (comp (ref "R27") (value "0R") (footprint "mylib:R_0805") (property (name "dnp")))
    (comp (ref "R28") (value "0R") (footprint "nolib:R_0805") (property (name "dnp"))))
  (nets
    (net (code "1") (name "A") (node (ref "R1") (pin "1")) (node (ref "R3") (pin "2")) (node (ref "R27") (pin "1")))
    (net (code "2") (name "Net-(R1-Pad2)") (node (ref "R1") (pin "2")) (node (ref "R2") (pin "1")))
    (net (code "3") (name "B") (node (ref "R2") (pin "2")) (node (ref "R3") (pin "1")) (node (ref "R27") (pin "2")))))"#;
    let (b, mut doc) = kicad::parse(BOARD).unwrap();
    let net = Sx::parse(netlist).unwrap();
    let mut p = plan(&b, &net);
    let lines: Vec<String> = p.changes.iter().map(|c| c.line()).collect();
    assert!(lines.iter().any(|l| l.starts_with("new part   R27")) && lines.iter().any(|l| l.starts_with("not fitted R27")), "{lines:?}");
    pcbcraft::update::write(&mut doc, &b, &mut p, &net, &file).unwrap();
    // R28's footprint is in no library: neither the part nor what its symbol says was written.
    assert_eq!(p.skipped.len(), 2, "{:?}", p.skipped);
    assert!(p.changes.iter().all(|c| !c.line().contains("R28")), "{:?}", p.changes);
    let (now, _) = kicad::reparse(&doc, &file).unwrap();
    let r27 = now.parts.iter().find(|q| q.refdes == "R27").expect("R27 is on the board");
    assert!(r27.has_attr("dnp") && r27.has_attr("smd"));
    let (bom, _) = pcbcraft::fab::bom_lines(&now);
    assert!(!bom.iter().any(|l| l.refs.iter().any(|r| r == "R27")), "R27 is not bought");
    // Nothing is left to say of R27.
    assert!(plan(&now, &net).changes.iter().all(|c| !c.line().contains("R27")), "{:?}", plan(&now, &net).changes);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn renamed_nets_take_their_classes_and_names_in_the_project_files_along() {
    let d = std::env::temp_dir().join(format!("pcbcraft-carry-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let board = d.join("b.kicad_pcb");
    std::fs::write(
        d.join("b.kicad_pro"),
        r#"{"net_settings": {"classes": [{"name": "Default"}], "netclass_patterns": [{"netclass": "Supply", "pattern": "/\\+3V3T"}, {"netclass": "Analog", "pattern": "/EC_*"}]}}"#,
    )
    .unwrap();
    std::fs::write(d.join("points.json"), r#"{"nets": ["/+3V3T", "/EC_FORCE", "/OTHER"]}"#).unwrap();
    let renames = vec![("/+3V3T".to_string(), "/TDT/+3V3T".to_string()), ("/EC_FORCE".to_string(), "/EC/EC_FORCE".to_string()), ("/EC_EL".to_string(), "/EC/EC_EL".to_string())];
    // Said first, written only when asked.
    let said = pcbcraft::update::carry_names(&board, &renames, false).unwrap();
    assert!(said.iter().any(|l| l.contains("Supply: /+3V3T → /TDT/+3V3T")), "{said:?}");
    assert!(std::fs::read_to_string(d.join("points.json")).unwrap().contains("\"/+3V3T\""));
    pcbcraft::update::carry_names(&board, &renames, true).unwrap();
    let pro = std::fs::read_to_string(d.join("b.kicad_pro")).unwrap();
    assert!(pro.contains(r#"/TDT/\\+3V3T"#), "{pro}");
    // The wide pattern stays, and once more under the sheet for both nets that went there.
    assert!(pro.contains(r#""/EC_*""#) && pro.matches(r#""/EC/EC_*""#).count() == 1, "{pro}");
    let pts = std::fs::read_to_string(d.join("points.json")).unwrap();
    assert_eq!(pts, r#"{"nets": ["/TDT/+3V3T", "/EC/EC_FORCE", "/OTHER"]}"#);
}

/// A pattern in classes.json that took nets now under a sheet gets the same pattern under that
/// sheet beside it, once; the file stays as it was written (PCB-431).
#[test]
fn a_pattern_in_classes_json_follows_the_nets_into_their_sheet() {
    let d = std::env::temp_dir().join(format!("pcbcraft-carry-pat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let board = d.join("b.kicad_pcb");
    let text = r#"{"classes": [{"name": "Switch", "track_width": 0.5, "nets": ["/SW_*", "/OTHER"]}], "pattern": "/SW_*"}"#;
    std::fs::write(d.join("classes.json"), text.replace(r#", "pattern": "/SW_*""#, "")).unwrap();
    let renames = vec![("/SW_1".to_string(), "/power/SW_1".to_string()), ("/SW_2".to_string(), "/power/SW_2".to_string())];
    let said = pcbcraft::update::carry_names(&board, &renames, true).unwrap();
    assert!(said.iter().any(|l| l.contains("/power/SW_* added beside /SW_*")), "{said:?}");
    let now = std::fs::read_to_string(d.join("classes.json")).unwrap();
    assert_eq!(now, r#"{"classes": [{"name": "Switch", "track_width": 0.5, "nets": ["/SW_*", "/power/SW_*", "/OTHER"]}]}"#);
    // Again: nothing more.
    assert!(pcbcraft::update::carry_names(&board, &renames, true).unwrap().iter().all(|l| !l.contains("added beside")));
    // Written outside a list too, the pattern is left as it is, and so is the file.
    std::fs::write(d.join("classes.json"), text).unwrap();
    pcbcraft::update::carry_names(&board, &renames, true).unwrap();
    assert_eq!(std::fs::read_to_string(d.join("classes.json")).unwrap(), text);
    let _ = std::fs::remove_dir_all(&d);
}
