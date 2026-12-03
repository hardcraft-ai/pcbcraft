// SPDX-License-Identifier: Apache-2.0
//! Impedance lines: ground vias along a line where they fit, and what a line is.

use pcbcraft::{kicad, lines};

/// A line on the front over a ground zone on the layer below that covers only its left half.
const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "RF") (net 2 "GND") (net 3 "X")
  (gr_rect (start 0 0) (end 40 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "pad" (layer "F.Cu") (at 5 10) (property "Reference" "P1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "RF")))
  (footprint "pad" (layer "F.Cu") (at 35 10) (property "Reference" "P2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "RF")))
  (segment (start 5 10) (end 35 10) (width 0.4) (layer "F.Cu") (net 1) (uuid "r1"))
  (segment (start 25 2) (end 25 18) (width 0.2) (layer "F.Cu") (net 3) (uuid "x1"))
  (zone (net 2) (net_name "GND") (layers "In1.Cu") (name "gnd") (hatch edge 0.5)
    (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5))
    (polygon (pts (xy 1 1) (xy 20 1) (xy 20 19) (xy 1 19))))
)"#;

#[test]
fn ground_vias_go_where_they_fit_and_stand_in_ground() {
    let (mut b, _) = kicad::parse(BOARD).unwrap();
    let (rf, gnd) = (b.net_id("RF").unwrap(), b.net_id("GND").unwrap());
    let before = pcbcraft::drc::check(&b).count("clearance");
    let p = lines::FenceParams { ground: gnd, pitch: 2.0, gap: 0.3, side: 0, dia: 0.6, drill: 0.3 };
    let r = lines::fence(&mut b, &[rf], &p);
    assert!(r.placed > 10, "{r:?}");
    // Right of x = 20 there is no ground zone; the track of X at x = 25 is in the way.
    assert!(r.no_ground > 0, "{r:?}");
    for v in b.vias.iter().filter(|v| v.net == gnd) {
        assert!(v.pos.x < 20.0, "a via outside the ground zone at {:?}", v.pos);
        assert!((v.pos.y - 10.0).abs() > 0.2 + 0.3 + 0.3 - 1e-6, "too near the line: {:?}", v.pos);
    }
    // The track of X crosses the line (the board's own fault); the vias add none.
    assert_eq!(pcbcraft::drc::check(&b).count("clearance"), before);
}

#[test]
fn the_report_finds_where_the_ground_under_the_line_ends() {
    let (b, _) = kicad::parse(BOARD).unwrap();
    let (rf, gnd) = (b.net_id("RF").unwrap(), b.net_id("GND").unwrap());
    let r = lines::report(&b, rf, gnd, None, 1.0);
    assert!((r.length - 30.0).abs() < 1e-6);
    assert_eq!(r.runs.len(), 1);
    assert!((r.runs[0].1 - 0.4).abs() < 1e-9);
    // From x = 20 to 35 the line has no ground under it: about 15 mm.
    assert!(r.broken > 14.0 && r.broken < 16.0, "{r:?}");
    assert!(r.breaks[0].1.contains("no ground on In1.Cu"), "{:?}", r.breaks);
    assert_eq!(r.ground_vias, 0);
    assert!((r.longest_bare - 30.0).abs() < 0.5);
}
