// SPDX-License-Identifier: Apache-2.0
//! The check of copper against copper.

use pcbcraft::{drc, kicad};

/// Two parts on the back, a pad of each closer to the other than the clearance, and a part of
/// its own whose pads stand as close: that spacing is the footprint's.
fn board(gap: f64) -> pcbcraft::board::Board {
    let x2 = 10.0 + 1.0 + gap;
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B") (net 3 "C")
  (footprint "edge" (layer "B.Cu") (at 10 10) (property "Reference" "J1" (at 0 -2) (layer "B.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 2) (layers "B.Cu" "B.Mask") (net 1 "A"))
    (pad "2" smd rect (at -1.05 0) (size 1 2) (layers "B.Cu" "B.Mask") (net 3 "C")))
  (footprint "tp" (layer "B.Cu") (at {x2} 10) (property "Reference" "TP1" (at 0 -2) (layer "B.SilkS"))
    (pad "1" smd circle (at 0 0) (size 1 1) (layers "B.Cu" "B.Mask") (net 2 "B"))))"#
    );
    let mut b = kicad::parse(&text).unwrap().0;
    b.rules.clearance = 0.15;
    b
}

#[test]
fn pads_of_two_parts_keep_the_clearance() {
    let near = drc::check(&board(0.06));
    assert_eq!(near.count("clearance"), 1, "{:?}", near.violations);
    assert!(near.violations[0].what.contains("TP1"), "{}", near.violations[0].what);
    assert_eq!(drc::check(&board(0.2)).count("clearance"), 0);
}
