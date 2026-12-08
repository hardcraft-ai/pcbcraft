// SPDX-License-Identifier: Apache-2.0
//! A part with a rule area named for it (island-U1) is placed inside it, however its wiring pulls;
//! a part whose area has no room for it is told about.

use pcbcraft::kicad;
use pcbcraft::place::{self, PlaceParams};

fn board(area: (f64, f64, f64, f64)) -> pcbcraft::board::Board {
    let (x0, y0, x1, y1) = area;
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (footprint "pad" (layer "F.Cu") (locked yes) (at 55 35) (property "Reference" "J1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 -1) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at 0 1) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (footprint "sensor" (layer "F.Cu") (at 30 20) (property "Reference" "U1" (at 0 -2) (layer "F.SilkS"))
    (fp_rect (start -1.5 -1.5) (end 1.5 1.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -1 0) (size 0.6 1) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at 1 0) (size 0.6 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (zone (layers "F.Cu" "B.Cu") (name "island-U1") (hatch edge 0.5) (min_thickness 0.25)
    (keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour not_allowed) (footprints allowed))
    (polygon (pts (xy {x0} {y0}) (xy {x1} {y0}) (xy {x1} {y1}) (xy {x0} {y1}))))
  (gr_rect (start 0 0) (end 60 40) (layer "Edge.Cuts") (stroke (width 0.1))))"#
    );
    kicad::parse(&text).unwrap().0
}

#[test]
fn a_part_stays_in_the_area_named_for_it() {
    let mut b = board((2.0, 2.0, 12.0, 12.0));
    assert_eq!(place::home_of(&b, 1), Some(0));
    let rep = place::place(&mut b, &PlaceParams::default(), &mut |_, _| true);
    let u1 = b.parts.iter().find(|p| p.refdes == "U1").unwrap();
    assert!(u1.pos.x > 3.4 && u1.pos.x < 10.6 && u1.pos.y > 3.4 && u1.pos.y < 10.6, "U1 at {:?}, pulled out of its area", u1.pos);
    assert_eq!((rep.homed, rep.astray.len()), (1, 0));
}

#[test]
fn a_part_left_outside_its_area_is_told_about() {
    // An area far smaller than the part, at the corner of the board: the part's middle cannot
    // stand in it, and the report says so.
    let mut b = board((0.0, 0.0, 0.5, 0.5));
    let rep = place::place(&mut b, &PlaceParams::default(), &mut |_, _| true);
    assert_eq!(rep.homed, 1);
    assert_eq!(rep.astray, vec![("U1".to_string(), "island-U1".to_string())], "U1 at {:?}", b.parts[1].pos);
}
