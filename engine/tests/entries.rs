// SPDX-License-Identifier: Apache-2.0
//! Tracks into pads from their middle and along their length.

use pcbcraft::{drc, entries, kicad};

/// A resistor turned along x, its pad 1 entered from the side (from above), pad 2 along its
/// length but off its middle line.
const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 20 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "R0603" (layer "F.Cu") (at 10 10) (property "Reference" "R1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at -0.8 0) (size 0.9 0.6) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at 0.8 0) (size 0.9 0.6) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (footprint "pad" (layer "F.Cu") (at 5 4) (property "Reference" "P1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 16 10.2) (property "Reference" "P2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (segment (start 5 4) (end 9.2 4) (width 0.2) (layer "F.Cu") (net 1) (uuid "a1"))
  (segment (start 9.2 4) (end 9.2 10) (width 0.2) (layer "F.Cu") (net 1) (uuid "a2"))
  (segment (start 10.8 10.2) (end 16 10.2) (width 0.2) (layer "F.Cu") (net 2) (uuid "b1"))
)"#;

#[test]
fn entries_from_the_side_and_off_the_middle_are_named_and_laid_again() {
    let (mut b, _) = kicad::parse(BOARD).unwrap();
    let kinds: Vec<entries::Kind> = entries::entries(&b).iter().map(|e| e.kind).collect();
    assert!(kinds.contains(&entries::Kind::Side) && kinds.contains(&entries::Kind::OffCentre), "{kinds:?}");
    let before = drc::check(&b);
    assert!(before.clean(), "{:?}", before.violations);
    let all: Vec<usize> = (1..b.nets.len()).collect();
    let (done, left) = entries::straighten(&mut b, &all);
    assert_eq!((done, left), (2, 0));
    assert!(entries::entries(&b).iter().all(|e| b.parts[e.part].refdes != "R1"), "{:?}", entries::entries(&b));
    let after = drc::check(&b);
    assert!(after.clean(), "{:?} {:?}", after.violations, after.unconnected);
}
