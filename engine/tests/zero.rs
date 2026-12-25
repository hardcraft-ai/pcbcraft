// SPDX-License-Identifier: Apache-2.0
//! The angle and place of a part in JLCPCB's library against KiCad's (PCB-320).

use pcbcraft::board::Board;
use pcbcraft::json::Json;
use pcbcraft::zero::{lay, library_body, library_pads, zeros, Zero};
use pcbcraft::{fab, kicad};

fn board(parts: &str) -> Board {
    kicad::parse(&format!("(kicad_pcb (version 20260206) (generator \"pcbnew\")\n (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n {parts})")).unwrap().0
}

/// A footprint with its pads at (number, x, y, pin name).
fn part(refdes: &str, at: &str, fields: &str, pads: &[(&str, f64, f64, &str)]) -> String {
    let pads: String = pads.iter().map(|p| format!("(pad \"{}\" smd rect (at {} {}) (size 0.6 0.6) (layers \"F.Cu\" \"F.Mask\") (pinfunction \"{}\"))\n", p.0, p.1, p.2, p.3)).collect();
    format!("(footprint \"Lib:X\" (layer \"F.Cu\") (at {at}) (property \"Reference\" \"{refdes}\" (at 0 0) (layer \"F.SilkS\")) {fields}\n{pads})\n")
}

/// The library's answer for a part with these pads (number, x, y in mm, pin name).
fn library(pads: &[(&str, f64, f64, &str)]) -> Json {
    let pad: Vec<String> = pads.iter().map(|p| format!("\"PAD~RECT~{}~{}~2~2~1~~{}~0\"", 4000.0 + p.1 / 0.254, 3000.0 + p.2 / 0.254, p.0)).collect();
    let pin: Vec<String> = pads.iter().map(|p| format!("\"P~show~0~{}~0~0~0~id~0^^0~0^^M0~#000^^1~0~0~0~{}~start^^1~0~0~0~{}~end\"", p.0, p.3, p.0)).collect();
    Json::parse(&format!(
        "{{\"result\":{{\"dataStr\":{{\"shape\":[{}]}},\"packageDetail\":{{\"dataStr\":{{\"head\":{{\"x\":\"4000\",\"y\":\"3000\"}},\"shape\":[{}]}}}}}}}}",
        pin.join(","),
        pad.join(",")
    ))
    .unwrap()
}

/// An SO-8 as KiCad draws it: pin 1 at the top left, four down each side.
fn so8() -> Vec<(&'static str, f64, f64, &'static str)> {
    vec![("1", -2.5, -1.9, ""), ("2", -2.5, -0.6, ""), ("3", -2.5, 0.6, ""), ("4", -2.5, 1.9, ""), ("5", 2.5, 1.9, ""), ("6", 2.5, 0.6, ""), ("7", 2.5, -0.6, ""), ("8", 2.5, -1.9, "")]
}

#[test]
fn a_part_drawn_another_way_up_is_turned() {
    let b = board(&part("U1", "10 10", "", &so8()));
    // The library has pin 1 at the bottom left, and the pads a little further out.
    let lib: Vec<_> = so8().iter().map(|p| (p.0, p.2, -p.1 * 1.05, "")).collect();
    let (z, doubt) = lay(&b.parts[0], &library_pads(&library(&lib)), None).unwrap();
    assert_eq!((z, doubt), (Zero { turn: 270.0, x: 0.0, y: 0.0 }, None));
    // As KiCad draws it: nothing to do.
    assert_eq!(lay(&b.parts[0], &library_pads(&library(&so8())), None).unwrap().0, Zero::default());
    // Another part altogether is not made to fit.
    let other = [("1", 0.0, 0.0, ""), ("2", 9.0, 0.0, ""), ("3", 0.0, 9.0, ""), ("4", 9.0, 14.0, "")];
    assert!(lay(&b.parts[0], &library_pads(&library(&other)), None).is_err());
}

#[test]
fn a_diode_lies_by_its_cathode_not_by_its_numbers() {
    let b = board(&part("D1", "10 10", "", &[("1", -1.0, 0.0, "K"), ("2", 1.0, 0.0, "A")]));
    let by = |pads: &[(&str, f64, f64, &str)]| lay(&b.parts[0], &library_pads(&library(pads)), None).unwrap();
    // Numbered from the anode, the cathode still on the left.
    assert_eq!(by(&[("1", 1.0, 0.0, "A"), ("2", -1.0, 0.0, "K")]), (Zero::default(), None));
    // The cathode on the right: half a turn, whatever the numbers say.
    assert_eq!(by(&[("1", -1.0, 0.0, "+"), ("2", 1.0, 0.0, "-")]).0.turn, 180.0);
    // No names: by the numbers, and said to be so.
    let (z, doubt) = by(&[("1", -1.0, 0.0, "1"), ("2", 1.0, 0.0, "2")]);
    assert!(z == Zero::default() && doubt.is_some_and(|d| d.contains("cathode")));
}

#[test]
fn a_part_with_its_origin_elsewhere_is_moved_with_its_turn() {
    // KiCad's origin at the body's middle, the library's in the row of pads.
    let pads = [("1", -2.5, -2.75, ""), ("2", 0.0, -2.75, ""), ("3", 2.5, -2.75, "")];
    let b = board(&part("SW1", "10 20 90", "", &pads));
    let lib = [("1", -2.5, 0.0, ""), ("2", 0.0, 0.0, ""), ("3", 2.5, 0.0, "")];
    let (z, doubt) = lay(&b.parts[0], &library_pads(&library(&lib)), None).unwrap();
    assert_eq!(z, Zero { turn: 0.0, x: 0.0, y: 2.75 });
    assert!(doubt.is_some());
    // Turned a quarter counter-clockwise, up in the part is left on the board.
    let (csv, n) = fab::placement(&b, &[("SW1".into(), z)]);
    assert!(n == 1 && csv.contains("SW1,,X,7.2500,-20.0000,90.00,Top"), "{csv}");
}

#[test]
fn the_list_is_turned_by_what_was_seen_and_what_the_part_says() {
    let sot = [("1", -0.9, -0.95, ""), ("2", -0.9, 0.95, ""), ("3", 0.9, 0.0, "")];
    let code = |c: &str| format!("(property \"LCSC\" \"{c}\" (at 0 0) (layer \"F.Fab\"))");
    let two = [("1", -0.5, 0.0, ""), ("2", 0.5, 0.0, "")];
    let b = board(&[
        part("Q1", "10 10 270", &code("C15127"), &sot),
        part("Q2", "20 10", "(property \"JLCPCB Rotation Offset\" \"-90\" (at 0 0) (layer \"F.Fab\")) (property \"JLCPCB Position Offset\" \"1, -0.5\" (at 0 0) (layer \"F.Fab\"))", &sot),
        part("Q3", "30 10", "", &sot),
        part("R1", "40 10", &code("C99999999999"), &two),
    ].concat());
    let z = zeros(&b.parts.iter().collect::<Vec<_>>());
    assert_eq!(z.fixed, vec![("Q1".to_string(), Zero { turn: 180.0, x: 0.0, y: 0.0 }), ("Q2".to_string(), Zero { turn: 270.0, x: 1.0, y: -0.5 })]);
    // A resistor lies as it does; a part without a number is named.
    assert_eq!(z.look.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["Q3"]);
    let (csv, _) = fab::placement(&b, &z.fixed);
    assert!(csv.contains("Q1,,X,10.0000,-10.0000,90.00,Top"), "{csv}");
}

/// The library's answer with a body drawn on the silkscreen, a box (x0, y0, x1, y1) in mm.
fn drawn(pads: &[(&str, f64, f64, &str)], b: [f64; 4]) -> Json {
    let at = |x: f64, y: f64| format!("{} {}", 4000.0 + x / 0.254, 3000.0 + y / 0.254);
    let line = format!("\"TRACK~1~3~~{} {}~id~0\",\"PAD~", at(b[0], b[1]), at(b[2], b[3]));
    Json::parse(&library(pads).write().replacen("\"PAD~", &line, 1)).unwrap()
}

#[test]
fn a_connector_on_its_side_lies_by_its_body_not_by_its_numbers() {
    // KiCad's right-angle header: the pins down from the first, the body to the right of them.
    let pins = [("1", 0.0, 0.0, ""), ("2", 0.0, 2.54, ""), ("3", 0.0, 5.08, ""), ("4", 0.0, 7.62, "")];
    let fab = "(fp_rect (start 1.5 -1.27) (end 10 8.89) (stroke (width 0.1) (type solid)) (fill no) (layer \"F.Fab\"))";
    let b = board(&part("J1", "10 10", fab, &pins));
    let laid = |j: Json| lay(&b.parts[0], &library_pads(&j), library_body(&j)).unwrap();
    let row = |n: [&'static str; 4]| [(n[0], -3.81, 0.0, ""), (n[1], -1.27, 0.0, ""), (n[2], 1.27, 0.0, ""), (n[3], 3.81, 0.0, "")];
    let below = [-5.0, 1.6, 5.0, 10.2];
    // The library's body is below its row, its first pin at the left: by the numbers the body would
    // lie to the left.
    let (z, doubt) = laid(drawn(&row(["1", "2", "3", "4"]), below));
    assert_eq!(z, Zero { turn: 90.0, x: 0.0, y: -3.81 });
    assert!(doubt.is_some_and(|d| d.contains("other end")));
    // Numbered as KiCad does: the same turn, and nothing said of the numbers.
    let (z, doubt) = laid(drawn(&row(["4", "3", "2", "1"]), below));
    assert_eq!(z, Zero { turn: 90.0, x: 0.0, y: -3.81 });
    assert!(doubt.is_some_and(|d| d.contains("origin")));
    // A body over its pins says nothing: by the numbers.
    assert_eq!(laid(drawn(&row(["1", "2", "3", "4"]), [-5.0, -1.2, 5.0, 1.2])).0.turn, 270.0);
    // Pins that do not lie so the other way round: by the numbers, and said.
    let odd = [("1", -3.81, 0.0, ""), ("2", -1.27, 0.0, ""), ("3", 1.27, 0.0, "")];
    let (z, doubt) = laid(drawn(&odd, below));
    assert!(z.turn == 270.0 && doubt.is_some_and(|d| d.contains("other side")));
}
