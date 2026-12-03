// SPDX-License-Identifier: Apache-2.0
//! Two states of a board compared piece by piece: what stayed, what came, what went.

use pcbcraft::changes;
use pcbcraft::kicad;

fn board(tracks: &str) -> pcbcraft::board::Board {
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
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
  {tracks}
)"#
    );
    kicad::from_texts(&text, None, None).unwrap().0
}

const A: &str = r#"(segment (start 2 2) (end 12 2) (width 0.2) (layer "F.Cu") (net 1))"#;
const B: &str = r#"(segment (start 2 8) (end 7 8) (width 0.2) (layer "F.Cu") (net 2)) (segment (start 7 8) (end 12 8) (width 0.2) (layer "F.Cu") (net 2))"#;
const B2: &str = r#"(segment (start 2 8) (end 7 8) (width 0.2) (layer "F.Cu") (net 2)) (segment (start 7 8) (end 12 8) (width 0.3) (layer "F.Cu") (net 2))"#;

#[test]
fn the_same_board_has_no_changes() {
    let b = board(&format!("{A} {B}"));
    assert!(changes::between(&b, &b).is_empty());
    let p = changes::pieces(&b, &b);
    assert!(p.added_tracks.is_empty() && p.removed_tracks.is_empty());
}

#[test]
fn one_piece_of_one_net_changed_and_the_other_net_kept() {
    let (before, after) = (board(&format!("{A} {B}")), board(&format!("{A} {B2}")));
    let c = changes::between(&before, &after);
    assert_eq!(c.nets.len(), 1, "only B differs: {:?}", c.lines());
    let n = &c.nets[0];
    assert_eq!((n.name.as_str(), n.kept, n.added, n.removed), ("B", 1, 1, 1));
    let p = changes::pieces(&before, &after);
    assert_eq!((p.added_tracks.len(), p.removed_tracks.len()), (1, 1));
    assert!((p.added_tracks[0].width - 0.3).abs() < 1e-9);
}

#[test]
fn copper_that_came_on_a_bare_net() {
    let (before, after) = (board(A), board(&format!("{A} {B}")));
    let c = changes::between(&before, &after);
    let n = c.nets.iter().find(|n| n.name == "B").expect("B is listed");
    assert_eq!((n.kept, n.added, n.removed), (0, 2, 0));
}
