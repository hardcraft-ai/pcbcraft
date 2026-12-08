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

/// A text of a footprint may name what KiCad puts in when it draws it: the reference, a field, the
/// net of a pad. The board is read with those put in, as the text is drawn and measured so; what is
/// not known stays as written, and the file keeps the names.
#[test]
fn a_text_of_a_footprint_is_read_as_kicad_shows_it() {
    let src = r#"(kicad_pcb (version 20260206) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user) (5 "F.SilkS" user))
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "own:Header_2x02" (layer "F.Cu") (at 15 10)
    (property "Reference" "J3" (at 0 -3) (layer "F.SilkS"))
    (property "Value" "Logic A" (at 0 6) (layer "F.Fab"))
    (property "CH1" "3" (at 0 0) (layer "F.Fab") (hide yes))
    (property "PORT" "D0-D3" (at 0 0) (layer "F.Fab") (hide yes))
    (fp_text user "${SHORT_NET_NAME(1)} D${CH1}" (at -2 0) (layer "F.SilkS") (effects (font (size 0.8 0.8) (thickness 0.12)) (justify right)))
    (fp_text user "${NET_NAME(1)}|${PIN_NAME(1)}|${NET_NAME(2)}|${NET_NAME(9)}" (at 0 8) (layer "F.SilkS"))
    (fp_text user "${PORT} ${REFERENCE} ${VALUE} ${FOOTPRINT_NAME} ${NOT_KNOWN} ${" (at 0 -5) (layer "F.SilkS"))
    (pad "1" thru_hole rect (at 0 0) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask") (net "/host/PWR_EN") (pinfunction "Pin_1"))
    (pad "2" thru_hole circle (at 2.54 0) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask") (net "GND")))
)"#;
    let (b, doc) = kicad::parse(src).unwrap();
    let texts: Vec<&str> = b.parts[0].texts.iter().map(|t| t.text.as_str()).collect();
    assert!(texts.contains(&"PWR_EN D3"), "{texts:?}");
    assert!(texts.contains(&"/host/PWR_EN|Pin_1|GND|${NET_NAME(9)}"), "{texts:?}");
    assert!(texts.contains(&"D0-D3 J3 Logic A Header_2x02 ${NOT_KNOWN} ${"), "{texts:?}");
    // Hung by its right end, the text is as long as what is shown, not as what is written (its
    // place is told from the part's own).
    let t = b.parts[0].texts.iter().find(|t| t.text == "PWR_EN D3").unwrap();
    assert!((t.pos.x - (-2.0 - 9.0 * 0.8 * 0.43)).abs() < 0.01, "{}", t.pos.x);
    let text = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
    assert!(text.contains("${SHORT_NET_NAME(1)} D${CH1}"), "the file keeps what was written: {text}");
}
