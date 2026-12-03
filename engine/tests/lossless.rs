// SPDX-License-Identifier: Apache-2.0
//! Writing a board leaves the copper the model did not change as it was read: an arc stays an
//! arc, every node keeps its uuid, and only what is new is written anew.

use pcbcraft::board::Track;
use pcbcraft::geom::Pt;
use pcbcraft::kicad;

const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (footprint "pad" (layer "F.Cu") (at 2 2) (property "Reference" "P1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 12 2) (property "Reference" "P2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 2 8) (property "Reference" "P3" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (footprint "pad" (layer "F.Cu") (at 12 8) (property "Reference" "P4" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (arc (start 2 2) (mid 7 0.5) (end 12 2) (width 0.25) (layer "F.Cu") (net 1) (uuid "aaaaaaaa-0000-0000-0000-000000000001"))
  (segment (start 2 8) (end 7 8) (width 0.2) (layer "F.Cu") (net 2) (uuid "bbbbbbbb-0000-0000-0000-000000000001"))
  (segment (start 7 8) (end 12 8) (width 0.2) (layer "F.Cu") (net 2) (uuid "bbbbbbbb-0000-0000-0000-000000000002"))
  (via (at 7 8) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 2) (uuid "cccccccc-0000-0000-0000-000000000001"))
)"#;

#[test]
fn a_board_written_unchanged_keeps_every_copper_node() {
    let (b, doc) = kicad::parse(BOARD).unwrap();
    assert!(b.tracks.len() > 3, "the arc is read as short pieces");
    let out = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
    assert_eq!(out.matches("(arc").count(), 1);
    for u in ["aaaaaaaa-0000-0000-0000-000000000001", "bbbbbbbb-0000-0000-0000-000000000001", "bbbbbbbb-0000-0000-0000-000000000002", "cccccccc-0000-0000-0000-000000000001"] {
        assert!(out.contains(u), "{u} kept");
    }
    assert_eq!(out.matches("(segment").count(), 2, "nothing new written");
}

#[test]
fn only_what_changed_is_written_anew() {
    let (mut b, doc) = kicad::parse(BOARD).unwrap();
    // The second piece of B goes and comes back wider; A is not touched.
    let i = b.tracks.iter().position(|t| t.net == 2 && (t.a.x - 7.0).abs() < 1e-9).unwrap();
    b.tracks.remove(i);
    b.tracks.push(Track { a: Pt::new(7.0, 8.0), b: Pt::new(12.0, 8.0), width: 0.4, layer: 0, net: 2, locked: false });
    let out = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
    assert_eq!(out.matches("(arc").count(), 1, "the arc of A stays an arc");
    assert!(out.contains("aaaaaaaa-0000-0000-0000-000000000001"));
    assert!(out.contains("bbbbbbbb-0000-0000-0000-000000000001"), "the piece of B that stayed keeps its node");
    assert!(!out.contains("bbbbbbbb-0000-0000-0000-000000000002"), "the piece that went is gone");
    assert!(out.contains("cccccccc-0000-0000-0000-000000000001"));
    assert!(out.contains("(width 0.4)"));
    let (again, _) = kicad::parse(&out).unwrap();
    assert_eq!(again.tracks.len(), b.tracks.len());
}
