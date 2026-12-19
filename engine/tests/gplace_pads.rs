// SPDX-License-Identifier: Apache-2.0
//! The pads of a fixed part as large as the board hold for the GPU placer's legalizer: a part
//! standing on that copper is moved off it (PCB-433).

use pcbcraft::gplace::problem::Problem;
use pcbcraft::kicad;

/// A 30 x 20 mm board, a locked touch pad drawn as custom copper over most of it, and a resistor
/// standing on that copper.
const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "PAD") (net 2 "A")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "touch" (locked yes) (layer "F.Cu") (at 15 10) (property "Reference" "J1" (at 0 -9) (layer "F.SilkS"))
    (fp_rect (start -14 -9) (end 14 9) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
    (pad "1" smd custom (at 0 0) (size 0.5 0.5) (layers "F.Cu" "F.Mask") (net 1 "PAD")
      (options (clearance outline) (anchor rect))
      (primitives (gr_poly (pts (xy -8 -5) (xy 8 -5) (xy 8 5) (xy -8 5)) (width 0) (fill yes)))))
  (footprint "R_0402" (layer "F.Cu") (at 15 10) (property "Reference" "R1" (at 0 -1) (layer "F.SilkS"))
    (fp_rect (start -0.9 -0.45) (end 0.9 0.45) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu" "F.Mask") (net 2 "A"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu" "F.Mask") (net 1 "PAD")))
)"#;

fn moved_off(case: &str, text: &str) {
    let (mut b, _) = kicad::parse(text).unwrap();
    let pr = Problem::from_board(&b, 0.0);
    let r1 = b.parts.iter().position(|q| q.refdes == "R1").unwrap();
    assert!(pr.movable[r1] && !pr.movable[0], "R1 moves, J1 is locked");
    let mut pos = pr.start.clone();
    let turn = vec![0u32; pr.np];
    let legal = pcbcraft::gplace::legal::legalize(&pr, &mut pos, &turn);
    pr.apply(&mut b, &pos, &turn);
    let c = b.parts[r1].center();
    // R1 stands clear of the copper drawn.
    let body = b.parts[r1].abs_body();
    let off = b.abs_pads().iter().filter(|ap| ap.part != r1).all(|ap| ap.shape.aabb().overlap(&body) <= 0.0);
    assert!(legal.moved == 1 && off, "{case}: R1 at ({:.2}, {:.2}), moved {}", c.x, c.y, legal.moved);
}

#[test]
fn a_part_on_the_copper_of_a_board_sized_fixed_part_is_moved_off_it() {
    moved_off("courtyard", BOARD);
    // Without a courtyard: its body is its pads.
    moved_off("no courtyard", &BOARD.replace("(fp_rect (start -14 -9) (end 14 9) (stroke (width 0.05) (type solid)) (fill no) (layer \"F.CrtYd\"))", ""));
    // Copper over 40 % of the board (the left 18 mm), without a courtyard.
    moved_off("no courtyard, large", &BOARD.replace("(fp_rect (start -14 -9) (end 14 9) (stroke (width 0.05) (type solid)) (fill no) (layer \"F.CrtYd\"))", "").replace("(xy -8 -5) (xy 8 -5) (xy 8 5) (xy -8 5)", "(xy -8 -5) (xy 8 -5) (xy 8 5) (xy -8 5) (xy -8 -5)").replace("-8 -5) (xy 8 -5) (xy 8 5) (xy -8 5) (xy -8 -5)", "-13 -8) (xy 5 -8) (xy 5 8) (xy -13 8)"));
}
