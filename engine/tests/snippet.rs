//! `pcbcraft snippet`: a piece of a board with every name replaced, that still reads and behaves
//! as the board did.

use pcbcraft::snippet::{make, Window};

const BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0")
  (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (25 "Edge.Cuts" user) (31 "F.CrtYd" user))
  (setup (pad_to_mask_clearance 0) (aux_axis_origin 100 100))
  (title_block (title "ACME secret radio") (company "Acme Corp"))
  (gr_rect (start 0 0) (end 60 40) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (gr_text "ACME CONFIDENTIAL" (at 30 2) (layer "F.SilkS"))
  (footprint "AcmeLib:Secret_QFN-16" (layer "F.Cu") (at 20 20)
    (descr "Acme radio chip") (property "Reference" "U7" (at 0 -3) (layer "F.SilkS")) (property "Value" "ACME-RX9000" (at 0 3) (layer "F.SilkS"))
    (property "MPN" "ACME-RX9000-QFN")
    (path "/1234/5678") (sheetname "/RADIO/") (sheetfile "radio.kicad_sch")
    (fp_rect (start -2 -2) (end 2 2) (layer "F.CrtYd") (stroke (width 0.05)))
    (fp_line (start -2 -2.5) (end 2 -2.5) (layer "F.SilkS") (stroke (width 0.1)))
    (pad "1" smd rect (at -1.5 0) (size 0.6 0.3) (layers "F.Cu") (net "/RADIO/ACME_TX") (pinfunction "TX_SECRET") (pintype "output"))
    (pad "2" smd rect (at 1.5 0) (size 0.6 0.3) (layers "F.Cu") (net "GND")))
  (footprint "Jumper:SolderJumper-2_P1.3mm_Bridged2Bar_Pad1.0x1.5mm" (layer "F.Cu") (at 30 20)
    (property "Reference" "JP4" (at 0 -2) (layer "F.SilkS")) (property "Value" "Bridged" (at 0 2) (layer "F.SilkS"))
    (fp_rect (start -1.5 -1) (end 1.5 1) (layer "F.CrtYd") (stroke (width 0.05)))
    (fp_poly (pts (xy -0.3 -0.2) (xy 0.3 -0.2) (xy 0.3 0.2) (xy -0.3 0.2)) (layer "F.Cu") (fill yes))
    (pad "1" smd rect (at -0.65 0) (size 1 1.5) (layers "F.Cu") (net "/RADIO/ACME_TX"))
    (pad "2" smd rect (at 0.65 0) (size 1 1.5) (layers "F.Cu") (net "+3V3_ACME")))
  (footprint "Capacitor_SMD:C_0402_1005Metric" (layer "F.Cu") (at 55 35)
    (property "Reference" "C33" (at 0 -1) (layer "F.SilkS")) (property "Value" "100n" (at 0 1) (layer "F.SilkS"))
    (fp_rect (start -0.9 -0.5) (end 0.9 0.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu") (net "+3V3_ACME"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net "GND")))
  (segment (start 18.5 20) (end 29.35 20) (width 0.2) (layer "F.Cu") (net "/RADIO/ACME_TX"))
  (segment (start 50 30) (end 54.5 35) (width 0.2) (layer "F.Cu") (net "+3V3_ACME"))
  (via (at 21.5 22) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "GND"))
  (zone (net "GND") (net_name "GND") (layer "B.Cu") (name "Acme ground") (hatch edge 0.5)
    (fill yes) (polygon (pts (xy 0 0) (xy 60 0) (xy 60 40) (xy 0 40)))))"#;

#[test]
fn a_piece_round_a_part_keeps_its_copper_and_loses_every_name() {
    let (b, _) = pcbcraft::kicad::parse(BOARD).unwrap();
    let s = make(&b, BOARD, None, &Window::Parts(vec!["U7".into()], 11.0), false, &[]).unwrap();
    for secret in ["ACME", "Acme", "RADIO", "TX_SECRET", "U7", "JP4", "1234/5678", "radio.kicad_sch", "100,"] {
        assert!(!s.board.contains(secret), "{secret} is still in the piece:\n{}", s.board);
    }
    assert!(s.leaks.is_empty(), "{:?}", s.leaks);
    // U1 and the jumper are in the window, the capacitor far off is not, nor its track.
    assert_eq!((s.parts, s.tracks, s.vias, s.zones), (2, 1, 1, 1), "{}", s.board);
    // The jumper's copper strip stays (it joins its pads); the silk goes.
    assert!(s.board.contains("fp_poly") && !s.board.contains("F.SilkS\") (stroke"), "{}", s.board);
    // KiCad's own footprint name stays; one of a library of one's own gets a plain name that keeps its kind.
    assert!(s.board.contains("Jumper:SolderJumper-2_P1.3mm_Bridged2Bar_Pad1.0x1.5mm") && s.board.contains("Snippet:QFN_1"), "{}", s.board);
    // It reads back, with the nets as they were joined: the track, the chip's pad and the jumper's pad on one net.
    let (p, _) = pcbcraft::kicad::parse(&s.board).unwrap();
    assert_eq!(p.parts.len(), 2);
    let u = p.parts.iter().find(|q| q.refdes == "U1").unwrap();
    let jp = p.parts.iter().find(|q| q.refdes == "JP1").unwrap();
    assert_eq!(u.pads[0].net, jp.pads[0].net);
    assert_eq!(p.tracks[0].net, u.pads[0].net);
    assert_eq!(p.net_name(u.pads[1].net), "GND");
    assert_eq!(p.net_name(jp.pads[1].net), "VCC1");
    assert_eq!(pcbcraft::drc::check(&p).count("dangling"), 0);
    // The map tells the user which was which.
    assert!(s.map.contains(&("U1".to_string(), "U7".to_string())) && s.map.iter().any(|(n, o)| n == "N1" && o == "/RADIO/ACME_TX"));
}

#[test]
fn the_whole_board_keeps_its_outline_and_all_its_parts() {
    let (b, _) = pcbcraft::kicad::parse(BOARD).unwrap();
    let s = make(&b, BOARD, None, &Window::All, false, &[]).unwrap();
    assert_eq!((s.parts, s.tracks), (3, 2));
    assert!(s.board.contains("100n"), "a plain value stays");
    assert!(!s.board.contains("title_block") && !s.board.contains("CONFIDENTIAL"));
    let (p, _) = pcbcraft::kicad::parse(&s.board).unwrap();
    assert!(!p.edges.is_empty());
}

/// A file with a table of numbered nets (KiCad 9 and before): the pads, tracks and zones get the
/// numbers of the piece's own table, so that the piece reads as the board did (GitHub #15).
#[test]
fn numbered_nets_get_the_numbers_of_the_new_table() {
    let src = r#"(kicad_pcb (version 20240108) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "/SECRET/A") (net 2 "GND") (net 3 "+3V3_SECRET")
  (gr_rect (start 0 0) (end 30 20) (layer "Edge.Cuts") (stroke (width 0.05)))
  (footprint "Resistor_SMD:R_0402_1005Metric" (layer "F.Cu") (at 10 10)
    (property "Reference" "R9" (at 0 -1) (layer "F.SilkS")) (property "Value" "10k" (at 0 1) (layer "F.SilkS"))
    (fp_rect (start -0.9 -0.5) (end 0.9 0.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 1 "/SECRET/A"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 3 "+3V3_SECRET")))
  (footprint "Resistor_SMD:R_0402_1005Metric" (layer "F.Cu") (at 20 10)
    (property "Reference" "R10" (at 0 -1) (layer "F.SilkS")) (property "Value" "10k" (at 0 1) (layer "F.SilkS"))
    (fp_rect (start -0.9 -0.5) (end 0.9 0.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 1 "/SECRET/A"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 2 "GND")))
  (segment (start 10.5 10) (end 19.5 10) (width 0.2) (layer "F.Cu") (net 3))
  (zone (net 2) (net_name "GND") (layer "B.Cu") (hatch edge 0.5) (polygon (pts (xy 0 0) (xy 30 0) (xy 30 20) (xy 0 20)))))"#;
    let (b, _) = pcbcraft::kicad::parse(src).unwrap();
    let s = make(&b, src, None, &Window::All, false, &[]).unwrap();
    assert!(!s.board.contains("SECRET"), "{}", s.board);
    let (p, _) = pcbcraft::kicad::parse(&s.board).unwrap();
    let pad = |r: &str, k: usize| {
        let q = p.parts.iter().find(|q| q.refdes == r).unwrap();
        p.net_name(q.pads[k].net).to_string()
    };
    // As on the board: pad 1 of both on one net, a supply and a ground.
    assert_eq!((pad("R1", 0), pad("R2", 0)), ("N1".to_string(), "N1".to_string()), "{}", s.board);
    assert_eq!((pad("R1", 1), pad("R2", 1)), ("VCC1".to_string(), "GND".to_string()));
    assert_eq!(p.net_name(p.tracks[0].net), "VCC1");
    assert_eq!(p.net_name(p.zones[0].net), "GND");
    assert_eq!(p.nets.len(), 4, "{:?}", p.nets);
}

/// A footprint's keep-out is stored in board coordinates: it moves with the piece, as the part does.
#[test]
fn a_keepout_inside_a_footprint_moves_with_its_part() {
    let src = r#"(kicad_pcb (version 20240108) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 40 30) (layer "Edge.Cuts") (stroke (width 0.05)))
  (footprint "Connector_Card:Edge" (layer "F.Cu") (at 20 25)
    (property "Reference" "J1" (at 0 -3) (layer "F.SilkS")) (property "Value" "EDGE" (at 0 3) (layer "F.SilkS"))
    (fp_rect (start -3 -4) (end 3 1.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -1 0) (size 0.6 2.5) (layers "F.Cu") (net 1 "A"))
    (pad "2" smd rect (at 1 0) (size 0.6 2.5) (layers "F.Cu") (net 2 "B"))
    (zone (net 0) (net_name "") (layers "F.Cu" "B.Cu") (hatch edge 0.5)
      (keepout (tracks not_allowed) (vias not_allowed) (pads allowed) (copperpour not_allowed) (footprints allowed))
      (polygon (pts (xy 17 25) (xy 23 25) (xy 23 27) (xy 17 27))))))"#;
    let (b, _) = pcbcraft::kicad::parse(src).unwrap();
    let before = b.abs_keepouts()[0].poly.clone();
    let s = make(&b, src, None, &Window::Parts(vec!["J1".into()], 1.0), false, &[]).unwrap();
    let (p, _) = pcbcraft::kicad::parse(&s.board).unwrap();
    let d = p.parts[0].pos - b.parts[0].pos;
    let after = p.abs_keepouts()[0].poly.clone();
    for (x, y) in before.iter().zip(&after) {
        assert!((*x + d).dist(*y) < 1e-6, "{before:?} moved by {d:?} is not {after:?}");
    }
}

#[test]
fn notes_point_at_the_place_on_the_drawing_layer_and_their_words_are_checked() {
    use pcbcraft::snippet::Note;
    let (b, _) = pcbcraft::kicad::parse(BOARD).unwrap();
    let win = Window::Parts(vec!["U7".into()], 11.0);
    let notes = [Note::parse("U7.1: the stub starts here").unwrap(), Note::parse("10,15,25,25: and runs into this").unwrap()];
    let s = make(&b, BOARD, None, &win, false, &notes).unwrap();
    assert_eq!(s.notes, 2);
    assert!(s.leaks.is_empty(), "{:?}", s.leaks);
    // The board had no drawing layer: the piece has one, and the notes are on it.
    assert!(s.board.contains("\"Dwgs.User\" user"), "{}", s.board);
    let (p, _) = pcbcraft::kicad::parse(&s.board).unwrap();
    let u = p.parts.iter().find(|q| q.refdes == "U1").unwrap();
    let pad = u.to_abs(u.pads[0].pos);
    // The ring sits on the pad, wherever the piece moved it.
    assert!(s.board.contains(&format!("(center {} {})", pcbcraft::sexpr::fmt_num(pad.x), pcbcraft::sexpr::fmt_num(pad.y))), "{}", s.board);
    // Nothing on the drawing layer is anything to the checks.
    let bare = make(&b, BOARD, None, &win, false, &[]).unwrap();
    let (q, _) = pcbcraft::kicad::parse(&bare.board).unwrap();
    assert_eq!(pcbcraft::drc::check(&p).violations.len(), pcbcraft::drc::check(&q).violations.len());
    assert_eq!((p.silk.len(), p.texts.len(), p.edges.len()), (q.silk.len(), q.texts.len(), q.edges.len()));
    // An old name in the words is caught, a place off the piece refused.
    let s = make(&b, BOARD, None, &win, false, &[Note::parse("U7: ACME-RX9000 runs hot").unwrap()]).unwrap();
    assert!(s.leaks.iter().any(|l| l == "ACME-RX9000"), "{:?}", s.leaks);
    assert!(make(&b, BOARD, None, &win, false, &[Note::parse("C33: far off").unwrap()]).is_err());
}
