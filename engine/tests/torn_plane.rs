// SPDX-License-Identifier: Apache-2.0
//! A plane that vias of other nets have cut in two joins only what stands in one piece of it,
//! once it is poured.

use pcbcraft::{drc, kicad};

fn board(fills: &[&str]) -> String {
    let pad = |r: &str, x: i32| {
        format!(
            r#"(footprint "tp" (layer "F.Cu") (at {x} 10) (property "Reference" "{r}" (at 0 -2) (layer "F.SilkS"))
    (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask") (net 1 "VCC")))"#
        )
    };
    let fills: String = fills.iter().map(|p| format!(r#"(filled_polygon (layer "In1.Cu") (pts {p}))"#)).collect();
    format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" power) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "VCC")
  {} {}
  (gr_rect (start 0 0) (end 40 20) (layer "Edge.Cuts") (stroke (width 0.1)))
  (zone (net 1) (net_name "VCC") (layer "In1.Cu") (uuid "00000000-0000-0000-0000-00000000f574") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes)
    (polygon (pts (xy 1 1) (xy 39 1) (xy 39 19) (xy 1 19))) {fills}))"#,
        pad("TP1", 10),
        pad("TP2", 30)
    )
}

const LEFT: &str = "(xy 1 1) (xy 19.5 1) (xy 19.5 19) (xy 1 19)";
const RIGHT: &str = "(xy 20.5 1) (xy 39 1) (xy 39 19) (xy 20.5 19)";
const WHOLE: &str = "(xy 1 1) (xy 39 1) (xy 39 19) (xy 1 19)";

#[test]
fn a_plane_poured_in_two_pieces_leaves_its_net_open() {
    let (b, _) = kicad::parse(&board(&[LEFT, RIGHT])).unwrap();
    assert_eq!(drc::check_poured(&b).missing_links(), 1);
    // While a board is routed its outline is what counts: the pour is of the copper before.
    assert_eq!(drc::check(&b).missing_links(), 0);
}

#[test]
fn a_plane_in_one_piece_or_not_poured_yet_joins_its_net() {
    for fills in [&[WHOLE][..], &[][..]] {
        let (b, _) = kicad::parse(&board(fills)).unwrap();
        assert_eq!(drc::check_poured(&b).missing_links(), 0, "{} piece(s)", fills.len());
    }
}

/// Two zones of the net, each poured up to the other: one conductor. With a gap between, two.
#[test]
fn pours_of_two_zones_that_meet_are_one() {
    let two = |right: &str| {
        let text = board(&[LEFT_HALF]);
        let zone = format!(
            r#"(zone (net 1) (net_name "VCC") (layer "In1.Cu") (uuid "00000000-0000-0000-0000-00000000f575") (hatch edge 0.5) (priority 1) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes)
    (polygon (pts (xy 20 1) (xy 39 1) (xy 39 19) (xy 20 19))) (filled_polygon (layer "In1.Cu") (pts {right}))))"#
        );
        let (b, _) = kicad::parse(&format!("{} {zone}", text.trim_end().strip_suffix(')').unwrap())).unwrap();
        drc::check_poured(&b).missing_links()
    };
    assert_eq!(two("(xy 20 3) (xy 39 3) (xy 39 17) (xy 20 17)"), 0);
    assert_eq!(two("(xy 20.3 3) (xy 39 3) (xy 39 17) (xy 20.3 17)"), 1);
}

const LEFT_HALF: &str = "(xy 1 1) (xy 20 1) (xy 20 19) (xy 1 19)";
