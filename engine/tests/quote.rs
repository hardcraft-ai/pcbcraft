// SPDX-License-Identifier: Apache-2.0
//! quote: the figures a maker's price depends on, read from the board.

use pcbcraft::{kicad, quote};

fn smd(r: &str, x: f64, y: f64, back: bool, attr: &str) -> String {
    let (side, layer) = if back { ("B", "B.Cu") } else { ("F", "F.Cu") };
    format!(
        r#"(footprint "R0603" (layer "{layer}") (at {x} {y}) {attr} (property "Reference" "{r}" (at 0 -1.5) (layer "{side}.Fab")) (property "Value" "10k" (at 0 1.5) (layer "{side}.Fab"))
    (pad "1" smd rect (at -0.8 0) (size 0.9 0.6) (layers "{layer}" "{side}.Mask") (net 1 "A"))
    (pad "2" smd rect (at 0.8 0) (size 0.9 0.6) (layers "{layer}" "{side}.Mask") (net 2 "B")))"#
    )
}

/// A board 30 × 20 with `outline` as its edge, two resistors on the front and one on the back, one
/// more that is not fitted, a header of two leads through the board, a via and a mounting hole.
fn board(outline: &str) -> String {
    format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  {outline}
  {}
  {}
  {}
  {}
  (footprint "PinHeader_1x02" (layer "F.Cu") (at 24 10) (attr through_hole) (property "Reference" "J1" (at 0 -2) (layer "F.Fab")) (property "Value" "Conn" (at 0 2) (layer "F.Fab"))
    (pad "1" thru_hole circle (at 0 0) (size 1.7 1.7) (drill 1.0) (layers "*.Cu" "*.Mask") (net 1 "A"))
    (pad "2" thru_hole circle (at 0 2.54) (size 1.7 1.7) (drill 1.0) (layers "*.Cu" "*.Mask") (net 2 "B")))
  (footprint "MountingHole_3.2mm" (layer "F.Cu") (at 4 16) (attr exclude_from_pos_files exclude_from_bom) (property "Reference" "H1" (at 0 -3) (layer "F.Fab"))
    (pad "" np_thru_hole circle (at 0 0) (size 3.2 3.2) (drill 3.2) (layers "*.Cu" "*.Mask")))
  (segment (start 5 5) (end 12 5) (width 0.25) (layer "F.Cu") (net 1) (uuid "a1"))
  (segment (start 12 5) (end 20 5) (width 0.15) (layer "B.Cu") (net 1) (uuid "a2"))
  (via (at 12 5) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1) (uuid "v1"))
)"#,
        smd("R1", 6.0, 4.0, false, ""),
        smd("R2", 12.0, 12.0, false, ""),
        smd("R3", 18.0, 12.0, true, ""),
        smd("R4", 18.0, 16.0, false, "(attr smd dnp)")
    )
}

const BOX: &str = r#"(gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))"#;

#[test]
fn the_figures_of_a_plain_board() {
    let (b, _) = kicad::parse(&board(BOX)).unwrap();
    let f = quote::figures(&b, 1.6);
    assert!((f.width - 30.0).abs() < 1e-6 && (f.height - 20.0).abs() < 1e-6 && (f.area() - 6.0).abs() < 1e-6, "{f:?}");
    assert_eq!((f.layers, f.thickness), (2, 1.6));
    assert!(!f.shaped && f.cutouts == 0 && (f.milled - 100.0).abs() < 1e-6, "{f:?}");
    assert!((f.track - 0.15).abs() < 1e-9 && (f.hole - 0.3).abs() < 1e-9, "{f:?}");
    // The via, the two leads of the header and the mounting hole.
    assert_eq!((f.vias, f.blind, f.holes), (1, 0, 4));
    // The part that is not fitted and the mounting hole are nobody's work at assembly.
    assert_eq!((f.front, f.back, f.sides(), f.not_fitted), (3, 1, 2, 1));
    assert_eq!((f.smd_joints, f.hole_joints, f.hole_parts), (6, 2, 1));
    // The three resistors alike are one line of the bill of materials, the header another.
    assert_eq!(f.kinds, 2);
    let j = f.to_json();
    assert_eq!(j.get("area_cm2").and_then(|v| v.as_f64()), Some(6.0));
    assert_eq!(j.get("sides").and_then(|v| v.as_f64()), Some(2.0));
}

#[test]
fn a_cut_corner_and_a_slot_are_work_for_the_mill() {
    let line = |a: (f64, f64), b: (f64, f64)| format!(r#"(gr_line (start {} {}) (end {} {}) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts"))"#, a.0, a.1, b.0, b.1);
    // The top right corner cut off 10 mm each way, and a slot 6 × 2 inside.
    let ring = [(0.0, 0.0), (20.0, 0.0), (30.0, 10.0), (30.0, 20.0), (0.0, 20.0)];
    let mut outline: Vec<String> = (0..ring.len()).map(|i| line(ring[i], ring[(i + 1) % ring.len()])).collect();
    outline.push(r#"(gr_rect (start 8 15) (end 14 17) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))"#.to_string());
    let (b, _) = kicad::parse(&board(&outline.join("\n  "))).unwrap();
    let f = quote::figures(&b, 1.6);
    assert!((f.width - 30.0).abs() < 1e-6 && (f.height - 20.0).abs() < 1e-6, "{f:?}");
    assert!(f.shaped && f.cutouts == 1, "{f:?}");
    let around = 20.0 + 200f64.sqrt() + 10.0 + 30.0 + 20.0;
    assert!((f.milled - (around + 16.0)).abs() < 1e-6, "{f:?}");
}

#[test]
fn a_board_with_nothing_on_it_has_figures_too() {
    let text = format!(r#"(kicad_pcb (version 20241229) (generator "test") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) (net 0 "") {BOX})"#);
    let (b, _) = kicad::parse(&text).unwrap();
    let f = quote::figures(&b, 1.6);
    assert_eq!((f.track, f.hole, f.vias, f.front, f.back, f.sides(), f.kinds), (0.0, 0.0, 0, 0, 0, 0, 0));
    assert!((f.area() - 6.0).abs() < 1e-6);
}
