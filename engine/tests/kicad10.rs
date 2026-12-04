// SPDX-License-Identifier: Apache-2.0
//! Boards as KiCad 10 writes them: nets named where they are used, no table of nets, the covering
//! of vias said side by side.

use pcbcraft::kicad;

const BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (setup (tenting (front yes) (back yes)))
  (gr_rect (start 0 0) (end 20 10) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "pad" (layer "F.Cu") (at 3 5) (property "Reference" "P1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net "GND")))
  (footprint "pad" (layer "F.Cu") (at 17 5) (property "Reference" "P2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net "GND")))
  (segment (start 3 5) (end 10 5) (width 0.25) (layer "F.Cu") (net "GND") (uuid "a1"))
  (via (at 10 5) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "GND") (uuid "v1"))
)"#;

#[test]
fn named_nets_are_read_and_written_back_named() {
    let (b, doc) = kicad::parse(BOARD).unwrap();
    let gnd = b.net_id("GND").expect("the net is known by its name");
    assert!(b.tracks.iter().all(|t| t.net == gnd) && b.vias.iter().all(|v| v.net == gnd));
    assert!(b.parts.iter().all(|p| p.pads[0].net == gnd));
    assert_eq!(b.open_vias, [false, false], "the vias are covered on both sides");
    let text = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
    assert!(!text.contains("(net 1") && !text.contains("(net 0"), "no numbers: {text}");
    assert_eq!(text.matches("(net \"GND\")").count(), 4, "{text}");
    let (again, _) = kicad::parse(&text).unwrap();
    assert_eq!(again.nets, b.nets);
}

/// A board read again from its document after a change in place (a footprint exchanged, silk
/// taken off) is written back named as well: KiCad 10 refuses numbered nets.
#[test]
fn read_again_it_is_written_named_still() {
    let (_, doc) = kicad::parse(BOARD).unwrap();
    let (b, again) = kicad::reparse(&doc, std::path::Path::new("no/such/board.kicad_pcb")).unwrap();
    let text = kicad::to_string(&b, &again, &kicad::SaveOptions::default());
    assert!(!text.contains("(net 1") && !text.contains("(net 0"), "no numbers: {text}");
    assert_eq!(text.matches("(net \"GND\")").count(), 4, "{text}");
}
