// SPDX-License-Identifier: Apache-2.0
//! The ways into a made board for a probe: a logic header or test points, ground points near the
//! corners, loops in the colours of what they are on, headers and loops left unfitted.

use pcbcraft::access::{review, Settings};
use pcbcraft::json::Json;
use pcbcraft::kicad;

fn board(parts: &[String]) -> pcbcraft::board::Board {
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "+3V3") (net 2 "GND") (net 3 "SCL")
  {}
  (gr_rect (start 0 0) (end 60 40) (layer "Edge.Cuts") (stroke (width 0.1))))"#,
        parts.join("\n  ")
    );
    kicad::parse(&text).unwrap().0
}

/// A part with one plated pad on a net: a test point when its name is TPn.
fn one_pad(r: &str, footprint: &str, value: &str, x: f64, y: f64, net: (usize, &str), attrs: &str) -> String {
    format!(
        r#"(footprint "{footprint}" (layer "F.Cu") (at {x} {y}) (property "Reference" "{r}" (at 0 -2) (layer "F.SilkS")) (property "Value" "{value}" (at 0 2) (layer "F.Fab")) (attr {attrs})
      (fp_rect (start -1.5 -1.5) (end 1.5 1.5) (layer "F.CrtYd") (stroke (width 0.05)))
      (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask") (net {} "{}")))"#,
        net.0, net.1
    )
}

fn header(r: &str, x: f64, y: f64, attrs: &str) -> String {
    let pad = |n: usize, net: (usize, &str)| format!(r#"(pad "{n}" thru_hole circle (at {} {}) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask") (net {} "{}"))"#, ((n - 1) % 2) as f64 * 2.54, ((n - 1) / 2) as f64 * 2.54, net.0, net.1);
    format!(
        r#"(footprint "Logic_2x04" (layer "F.Cu") (at {x} {y}) (property "Reference" "{r}" (at 0 -2) (layer "F.SilkS")) (property "CH7" "0" (at 0 0) (layer "F.Fab") hide) (property "CH1" "3" (at 0 0) (layer "F.Fab") hide) (attr {attrs})
      (fp_rect (start -1.5 -1.5) (end 4 9) (layer "F.CrtYd") (stroke (width 0.05)))
      {} {} {} {})"#,
        pad(1, (3, "SCL")),
        pad(2, (2, "GND")),
        pad(7, (1, "+3V3")),
        pad(8, (2, "GND"))
    )
}

#[test]
fn a_board_without_a_way_in_is_told_so() {
    let b = board(&[]);
    let a = review(&b, &Settings::default());
    assert!(!a.way_in());
    assert!(a.summary().contains("no logic header and no test points"));
    assert_eq!(a.notes.iter().filter(|n| n.contains("corner")).count(), 4, "{:?}", a.notes);
}

#[test]
fn a_logic_header_is_a_way_in_and_is_left_unfitted() {
    let fitted = review(&board(&[header("J3", 5.0, 5.0, "through_hole")]), &Settings::default());
    assert!(fitted.way_in());
    assert_eq!(fitted.headers, ["J3"]);
    assert!(fitted.notes.iter().any(|n| n.starts_with("J3 (logic header) is fitted")), "{:?}", fitted.notes);
    // Its ground pins are ground points: the top left corner has one.
    assert!(!fitted.notes.iter().any(|n| n.contains("top left")), "{:?}", fitted.notes);
    let unfitted = review(&board(&[header("J3", 5.0, 5.0, "through_hole dnp")]), &Settings::default());
    assert!(!unfitted.notes.iter().any(|n| n.contains("is fitted")), "{:?}", unfitted.notes);
}

#[test]
fn loops_are_the_colour_of_what_they_are_on_and_soldered_by_hand() {
    let s = Settings::from_json(Json::parse(r#"{"colours":[{"colour":"black","nets":"ground","part":"Keystone 5001"},{"colour":"yellow","nets":"3V3","part":"Keystone 5004"},{"colour":"red","nets":"input","part":"Keystone 5000"}]}"#).ok().as_ref());
    let fp = "TestPoint:TestPoint_Keystone_5000-5004_Miniature";
    let b = board(&[
        one_pad("TP1", fp, "5001", 3.0, 3.0, (2, "GND"), "through_hole dnp"),
        one_pad("TP2", fp, "5001", 57.0, 3.0, (2, "GND"), "through_hole dnp"),
        one_pad("TP3", fp, "5000", 3.0, 37.0, (1, "+3V3"), "through_hole dnp"),
        one_pad("TP4", fp, "5004", 57.0, 37.0, (1, "+3V3"), "through_hole"),
        one_pad("TP5", "TestPoint:TestPoint_Pad_D1.0mm", "TP", 30.0, 20.0, (3, "SCL"), "smd"),
    ]);
    let a = review(&b, &s);
    assert!(a.way_in());
    assert_eq!(a.points, 5);
    assert!(a.notes.iter().any(|n| n.starts_with("TP3 on +3V3 is a red loop: yellow is for 3V3")), "{:?}", a.notes);
    assert!(a.notes.iter().any(|n| n.starts_with("TP4 is a loop fitted at assembly")), "{:?}", a.notes);
    assert!(!a.notes.iter().any(|n| n.starts_with("TP1") || n.starts_with("TP2") || n.starts_with("TP5")), "{:?}", a.notes);
    // Ground near the top corners only; no holes for a fixture's guide pins.
    assert!(a.notes.iter().any(|n| n.contains("bottom left")) && !a.notes.iter().any(|n| n.contains("top right")), "{:?}", a.notes);
    assert!(a.notes.iter().any(|n| n.contains("guide pins")), "{:?}", a.notes);
}

#[test]
fn rails_of_one_voltage_side_by_side_may_be_told_apart_by_colour() {
    let s = Settings::default();
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "+3V3") (net 2 "+3V3A") (net 3 "VIN_3V3") (net 4 "GND")
  PARTS
  (gr_rect (start 0 0) (end 20 20) (layer "Edge.Cuts") (stroke (width 0.1))))"#;
    let tp = |r: &str, v: &str, x: f64, net: (usize, &str)| {
        format!(
            r#"(footprint "TestPoint:TestPoint_Loop" (layer "F.Cu") (at {x} 5) (property "Reference" "{r}" (at 0 -2) (layer "F.SilkS")) (property "Value" "{v}" (at 0 2) (layer "F.Fab")) (attr through_hole dnp)
      (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask") (net {} "{}")))"#,
            net.0, net.1
        )
    };
    let parts = [tp("TP1", "orange", 3.0, (1, "+3V3")), tp("TP2", "yellow", 8.0, (2, "+3V3A")), tp("TP3", "red", 13.0, (3, "VIN_3V3")), tp("TP4", "black", 17.0, (4, "GND"))].join("\n");
    let b = kicad::parse(&text.replace("PARTS", &parts)).unwrap().0;
    let a = review(&b, &s);
    assert!(!a.notes.iter().any(|n| n.contains(" loop: ")), "{:?}", a.notes);
    // A red loop is for the input only.
    let wrong = kicad::parse(&text.replace("PARTS", &tp("TP1", "red", 3.0, (1, "+3V3")))).unwrap().0;
    assert!(review(&wrong, &s).notes.iter().any(|n| n.starts_with("TP1 on +3V3 is a red loop")), "{:?}", review(&wrong, &s).notes);
}

#[test]
fn a_corner_a_decision_note_lets_be_needs_no_ground() {
    let b = board(&[]);
    let a = pcbcraft::access::review_excusing(&b, &Settings::default(), &[[30.0, 20.0, 60.0, 40.0]]);
    let corners: Vec<&String> = a.notes.iter().filter(|n| n.contains("corner")).collect();
    assert_eq!(corners.len(), 3, "{corners:?}");
    assert!(!corners.iter().any(|n| n.contains("bottom right")));
}

#[test]
fn a_loop_wants_a_model_and_a_pad_does_not() {
    let b = board(&[
        one_pad("TP1", "TestPoint:TestPoint_Keystone_5000-5004_Miniature", "5001", 3.0, 3.0, (2, "GND"), "through_hole dnp"),
        one_pad("TP2", "TestPoint:TestPoint_Pad_D1.0mm", "TP", 30.0, 20.0, (3, "SCL"), "smd"),
    ]);
    let wants: Vec<bool> = b.parts.iter().map(pcbcraft::models::wanted).collect();
    assert_eq!(wants, [true, false]);
}
