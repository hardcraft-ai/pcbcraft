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

/// A track loose at one end that another track meets part-way is cut there, not taken up whole.
#[test]
fn a_loose_track_is_cut_where_another_meets_it() {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (footprint "tp" (layer "F.Cu") (at 0 0) (property "Reference" "TP1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd circle (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "tp" (layer "F.Cu") (at 10 5) (property "Reference" "TP2" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd circle (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (segment (start 0 0) (end 20 0) (width 0.25) (layer "F.Cu") (net 1) (uuid "s1"))
  (segment (start 10 0) (end 10 5) (width 0.25) (layer "F.Cu") (net 1) (uuid "s2")))"#;
    let mut b = kicad::parse(text).unwrap().0;
    assert_eq!(drc::dangling(&b).len(), 1);
    assert_eq!(drc::drop_dangling(&mut b, &[1]), 1);
    assert_eq!(b.tracks.len(), 2, "both kept");
    let t = &b.tracks[0];
    assert!((t.a.x.max(t.b.x) - 10.0).abs() < 1e-6, "cut at the join: {:?}", t);
    assert!(drc::dangling(&b).is_empty());
    assert!(drc::check(&b).unconnected.is_empty());
}
