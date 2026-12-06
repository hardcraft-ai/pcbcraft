//! Keep-out areas against the commands that add copper or parts: none of them puts anything where
//! the area forbids it.

use pcbcraft::geom::Pt;
use pcbcraft::{drc, kicad, room};

/// A board with a chip and its capacitor, and a keep-out where no part may stand (nor tracks,
/// vias or pours) over the left half; R1 stands in it.
fn board() -> String {
    r#"(kicad_pcb (version 20240108) (generator test)
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "+3V3") (net 2 "GND")
  (gr_rect (start 0 0) (end 40 30) (layer "Edge.Cuts") (stroke (width 0.05)))
  (zone (net 0) (net_name "") (layers "F.Cu" "B.Cu") (hatch edge 0.5)
    (keepout (tracks not_allowed) (vias not_allowed) (pads allowed) (copperpour not_allowed) (footprints not_allowed))
    (polygon (pts (xy 0 0) (xy 18 0) (xy 18 30) (xy 0 30))))
  (footprint "Package_SO:SOIC-8" (layer "F.Cu") (at 25 15) (property "Reference" "U1") (property "Value" "x")
    (fp_rect (start -2 -2) (end 2 2) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -1.5 -1) (size 0.6 0.4) (layers "F.Cu") (net 1 "+3V3")) (pad "2" smd rect (at -1.5 0) (size 0.6 0.4) (layers "F.Cu"))
    (pad "3" smd rect (at -1.5 1) (size 0.6 0.4) (layers "F.Cu")) (pad "4" smd rect (at 1.5 1) (size 0.6 0.4) (layers "F.Cu") (net 2 "GND")))
  (footprint "Resistor_SMD:R_0402_1005Metric" (layer "F.Cu") (at 17 15) (property "Reference" "R1") (property "Value" "1k")
    (fp_rect (start -0.9 -0.5) (end 0.9 0.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 1 "+3V3"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 2 "GND"))))"#
        .to_string()
}

/// `place --from-here` counts a part in an area where no part may stand as one in the way, and
/// puts it back outside the area.
#[test]
fn from_here_takes_a_part_out_of_a_keepout() {
    let (mut b, _) = kicad::parse(&board()).unwrap();
    assert_eq!(drc::check(&b).count("keepout"), 1);
    let r1 = b.parts.iter().position(|q| q.refdes == "R1").unwrap();
    assert!(room::standing_in_the_way(&b).contains(&r1));
    let m = room::MakeRoom { chips: room::all_chips(&b), radius: 2.0, reach: 15.0, clear_copper: false, free_rf: false, from_here: true, area: None };
    let freed = room::free_parts(&mut b, &m, &|_| {}).unwrap();
    let (placed, missed) = room::place_freed(&mut b, &m, freed, &|_| {});
    assert_eq!((placed, missed.len()), (1, 0));
    assert_eq!(drc::check(&b).count("keepout"), 0);
}

/// A fiducial is not set in an area where no part may stand, nor with its courtyard over its edge.
#[test]
fn no_fiducial_in_a_keepout() {
    let (b, _) = kicad::parse(&board()).unwrap();
    assert!(pcbcraft::fiducial::in_the_way(&b, Pt::new(5.0, 5.0), 3.0, false, None).is_some_and(|w| w.contains("keep-out")));
    assert!(pcbcraft::fiducial::in_the_way(&b, Pt::new(19.0, 5.0), 3.0, false, None).is_some_and(|w| w.contains("keep-out")), "the courtyard reaches over the edge");
    assert!(pcbcraft::fiducial::in_the_way(&b, Pt::new(35.0, 5.0), 3.0, false, None).is_none());
}
