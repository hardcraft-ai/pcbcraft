// SPDX-License-Identifier: Apache-2.0
//! Parts on both sides of a board: a body takes its own side, and of the other only what its
//! pins need there (PCB-500).

use pcbcraft::board::Board;
use pcbcraft::gplace::{legal::legalize, Problem};
use pcbcraft::place::{self, PlaceParams};
use pcbcraft::{drc, kicad};

/// A battery holder on the back, locked, with soldered tabs at its ends and two pegs through the
/// board, over most of a board of 40 x 30 mm.
const HOLDER: &str = r#"(footprint "HOLDER" (layer "B.Cu") (locked yes) (at 20 15) (property "Reference" "BT1" (at 0 0) (layer "B.SilkS"))
  (fp_rect (start -19 -12) (end 19 12) (layer "B.CrtYd") (stroke (width 0.05)))
  (pad "1" smd rect (at -17 0) (size 3 6) (layers "B.Cu" "B.Mask") (net 1 "N1"))
  (pad "2" smd rect (at 17 0) (size 3 6) (layers "B.Cu" "B.Mask") (net 2 "N2"))
  (pad "" np_thru_hole circle (at -10 0) (size 3 3) (drill 3) (layers "*.Cu" "*.Mask"))
  (pad "" np_thru_hole circle (at 10 0) (size 3 3) (drill 3) (layers "*.Cu" "*.Mask")))"#;

fn board(parts: &str) -> Board {
    board_of(parts, r#"(end 40 30) (layer "Edge.Cuts")"#)
}

fn board_of(parts: &str, end: &str) -> Board {
    let nets: String = (1..=12).map(|n| format!("(net {n} \"N{n}\") ")).collect();
    kicad::parse(&format!(
        r#"(kicad_pcb (version 20241229) (generator "test") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) (net 0 "") {nets} {parts}
  (gr_rect (start 0 0) {end} (stroke (width 0.1))))"#
    ))
    .unwrap()
    .0
}

/// A part of two pads on the front with a body of 6 x 4 mm; `hole` makes them pins, `more` adds pads.
fn part(refdes: &str, x: f64, y: f64, hole: bool, net: usize, more: &str) -> String {
    let pad = |n: usize, x: f64, net: usize| {
        let (kind, drill, layers) = if hole { ("thru_hole circle", "(drill 1)", "\"*.Cu\" \"*.Mask\"") } else { ("smd rect", "", "\"F.Cu\" \"F.Mask\"") };
        format!("(pad \"{n}\" {kind} (at {x} 0) (size 1.6 1.6) {drill} (layers {layers}) (net {net} \"N{net}\"))")
    };
    format!(
        r#"(footprint "P" (layer "F.Cu") (at {x} {y}) (property "Reference" "{refdes}" (at 0 0) (layer "F.SilkS"))
  (fp_rect (start -3 -2) (end 3 2) (layer "F.CrtYd") (stroke (width 0.05))) {} {} {more})"#,
        pad(1, -2.0, net),
        pad(2, 2.0, net + 1)
    )
}

#[test]
fn a_body_takes_its_own_side_and_its_pins_their_spots() {
    let courtyards = |parts: &str| {
        let rep = drc::check(&board(&format!("{HOLDER} {parts}")));
        rep.violations.iter().filter(|v| v.kind == "courtyard").map(|v| v.what.clone()).collect::<Vec<_>>()
    };
    let none: Vec<String> = Vec::new();
    // A chip in front of the holder, and a switch with a locating peg of its own.
    assert_eq!(courtyards(&part("U1", 20.0, 8.0, false, 3, "")), none);
    let peg = r#"(pad "" np_thru_hole circle (at 0 1.2) (size 0.9 0.9) (drill 0.9) (layers "*.Cu" "*.Mask"))"#;
    assert_eq!(courtyards(&part("SW1", 20.0, 8.0, false, 3, peg)), none);
    // Thermal vias in a pad are no pins either.
    let via = r#"(pad "1" thru_hole circle (at -2 0) (size 0.5 0.5) (drill 0.3) (layers "*.Cu") (net 3 "N3"))"#;
    assert_eq!(courtyards(&part("U2", 20.0, 8.0, false, 3, via)), none);
    // Pins would come through under the holder.
    assert_eq!(courtyards(&part("J1", 20.0, 8.0, true, 3, "")), ["BT1 – J1"]);
    // On one side the courtyards count as before.
    assert_eq!(courtyards(&format!("{} {}", part("U1", 20.0, 8.0, false, 3, ""), part("U2", 24.0, 8.0, false, 5, ""))), ["U1 – U2"]);
}

/// Eight parts that have room only in front of the holder, all of them on one another at first.
fn crowd() -> Board {
    let parts: String = (0..8).map(|i| part(&format!("U{}", i + 1), 20.0, 15.0, false, 1 + i, "")).collect();
    board(&format!("{HOLDER} {parts}"))
}

#[test]
fn parts_are_placed_in_front_of_a_holder_on_the_back() {
    let mut b = crowd();
    place::place(&mut b, &PlaceParams::default(), &mut |_, _| true);
    let rep = drc::check(&b);
    assert_eq!((rep.count("courtyard"), rep.count("clearance")), (0, 0), "{:?}", rep.violations.iter().map(|v| &v.what).collect::<Vec<_>>());
    // Clear of the holder's pegs, which come through to the front.
    let pegs = b.parts.iter().find(|p| p.refdes == "BT1").unwrap();
    for (hole, _) in pegs.holes().map(|h| (pegs.abs_box(h.0), h.1)) {
        assert!(b.parts.iter().filter(|p| !p.back).flat_map(|p| p.pads.iter().map(move |d| p.to_abs(d.pos))).all(|c| hole.grow(0.8).lo.x > c.x || hole.grow(0.8).hi.x < c.x || hole.grow(0.8).lo.y > c.y || hole.grow(0.8).hi.y < c.y));
    }
}

#[test]
fn the_placer_on_the_gpu_keeps_to_the_same_sides() {
    // A holder over most of the board is no obstacle as a whole, its pads and pegs are; over less
    // of it, it takes the back.
    for (w, h, side) in [(40.0, 30.0, 0), (70.0, 40.0, 2)] {
        let text = format!("(end {w} {h}) (layer \"Edge.Cuts\")");
        let parts: String = (0..8).map(|i| part(&format!("U{}", i + 1), 20.0, 15.0, false, 1 + i, "")).collect();
        let b = board_of(&format!("{HOLDER} {parts}"), &text);
        let pr = Problem::from_board(&b, 0.0);
        assert_eq!((pr.side[0], pr.side[1]), (side, 1));
        // The pegs are closed to the front.
        let front = |x: f32| pr.blocks.iter().any(|(r, s)| s & 1 == 1 && r[0] < x && x < r[2] && r[1] < 15.0 && 15.0 < r[3]);
        assert!(front(10.0) && front(30.0) && !front(20.0) && !front(3.0), "{:?}", pr.blocks);
        let mut pos = pr.start.clone();
        legalize(&pr, &mut pos, &vec![0; pr.np]);
        let on = |i: usize, j: usize| (pos[i][0] - pos[j][0]).abs() < 5.99 && (pos[i][1] - pos[j][1]).abs() < 3.99;
        assert!((1..pr.np).all(|i| (i + 1..pr.np).all(|j| !on(i, j))), "{w} x {h}: {pos:?}");
    }
}
