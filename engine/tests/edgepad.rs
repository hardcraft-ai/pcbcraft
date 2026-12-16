// SPDX-License-Identifier: Apache-2.0
//! A pad that lies partly too near the board's edge for a track is entered where a track's end
//! is clear of the edge, when it has such a place (GitHub #31).

use pcbcraft::drc;
use pcbcraft::kicad;
use pcbcraft::route::{self, RouteParams};

/// A long pad along a slanted edge: its left end has room for a track's end, its right end,
/// the nearer one to the other pad of the net, lies within the edge clearance.
const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (gr_poly (pts (xy 0 0) (xy 30 3) (xy 30 20) (xy 0 20)) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "long" (layer "F.Cu") (at 10 1.1) (property "Reference" "P1" (at 0 3) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 10 1.2) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 20 6) (property "Reference" "P2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
)"#;

#[test]
fn a_pad_partly_at_the_edge_is_entered_clear_of_the_edge() {
    let (mut b, _) = kicad::parse(BOARD).unwrap();
    route::route(&mut b, &RouteParams { max_iter: 20, ..RouteParams::default() }, &mut |_, _| true);
    let r = drc::check(&b);
    assert!(r.unconnected.is_empty(), "{:?}", r.unconnected);
    assert_eq!(r.count("edge"), 0, "{:?} {:?}", r.violations.iter().filter(|v| v.kind == "edge").collect::<Vec<_>>(), b.tracks.iter().map(|t| (t.a, t.b)).collect::<Vec<_>>());
}
