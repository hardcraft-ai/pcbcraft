// SPDX-License-Identifier: Apache-2.0
//! A part with holes or pads on the other side of the board, and no pins through it, keeps them off
//! what stands there: a key switch over its hot-swap socket.

use pcbcraft::gplace::legal::legalize;
use pcbcraft::gplace::Problem;
use pcbcraft::kicad;

/// A switch on the front at (x, y): a hole in its middle, its two pads on the back. On the back a
/// chip that stays at (20, 15), a small part at (at, 15), and a locked track along y = 25.
fn left(x: f64, y: f64, at: f64) -> (usize, Vec<String>) {
    let s = format!(
        "(kicad_pcb (version 20240108) (generator \"t\") (general (thickness 1.6)) (paper \"A4\") (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal) (44 \"Edge.Cuts\" user) (46 \"B.CrtYd\" user) (47 \"F.CrtYd\" user)) (setup) (net 0 \"\") (net 1 \"A\") (net 2 \"B\") (net 3 \"C\")
 (gr_rect (start 0 0) (end 60 30) (layer \"Edge.Cuts\") (stroke (width 0.1)))
 (segment (start 2 25) (end 58 25) (width 0.2) (layer \"B.Cu\") (net 3) (locked yes))
 (footprint \"SW\" (layer \"F.Cu\") (at {x} {y}) (property \"Reference\" \"SW1\" (at 0 0) (layer \"F.SilkS\")) (fp_rect (start -5 -4) (end 5 4) (layer \"F.CrtYd\") (stroke (width 0.05)))
  (pad \"\" np_thru_hole circle (at 0 0) (size 3 3) (drill 3) (layers \"*.Cu\" \"*.Mask\")) (pad \"1\" smd rect (at -4 2) (size 1.5 1.5) (layers \"B.Cu\") (net 1 \"A\")) (pad \"2\" smd rect (at 4 2) (size 1.5 1.5) (layers \"B.Cu\") (net 2 \"B\")))
 (footprint \"U\" (layer \"B.Cu\") (locked yes) (at 20 15) (property \"Reference\" \"U1\" (at 0 0) (layer \"B.SilkS\")) (fp_rect (start -3 -3) (end 3 3) (layer \"B.CrtYd\") (stroke (width 0.05)))
  (pad \"1\" smd rect (at -2 0) (size 1 4) (layers \"B.Cu\") (net 1 \"A\")) (pad \"2\" smd rect (at 2 0) (size 1 4) (layers \"B.Cu\") (net 3 \"C\")))
 (footprint \"D\" (layer \"B.Cu\") (at {at} 15) (property \"Reference\" \"D1\" (at 0 0) (layer \"B.SilkS\")) (fp_rect (start -1.5 -0.7) (end 1.5 0.7) (layer \"B.CrtYd\") (stroke (width 0.05)))
  (pad \"1\" smd rect (at -0.8 0) (size 0.8 0.9) (layers \"B.Cu\") (net 2 \"B\")) (pad \"2\" smd rect (at 0.8 0) (size 0.8 0.9) (layers \"B.Cu\") (net 3 \"C\"))))\n"
    );
    let mut b = kicad::parse(&s).unwrap().0;
    let pr = Problem::from_board(&b, 1.0);
    let mut pos = pr.start.clone();
    let turn = vec![0; pr.np];
    let done = legalize(&pr, &mut pos, &turn);
    assert!(done.stuck.is_empty() && done.back.is_empty() && done.close == 0, "{done:?}");
    pr.apply(&mut b, &pos, &turn);
    let faults = pcbcraft::drc::check(&b).violations.iter().filter(|v| v.kind == "clearance").map(|v| v.what.clone()).collect();
    (done.moved, faults)
}

#[test]
fn holes_and_pads_come_off_what_stands_on_the_other_side() {
    // Over the chip, over the small part, over the locked track.
    for (x, y, at) in [(20.0, 15.0, 40.0), (40.0, 15.0, 40.0), (44.0, 13.0, 40.0), (40.0, 23.0, 10.0)] {
        assert_eq!(left(x, y, at).1, Vec::<String>::new(), "a switch at {x}, {y}");
    }
}

#[test]
fn a_small_part_stays_under_a_switch_between_its_pads() {
    // Clear of the hole and the pads: the body of the switch is on the other side.
    let (moved, faults) = left(40.0, 11.5, 40.0);
    assert!(moved == 0 && faults.is_empty(), "{moved} {faults:?}");
}
