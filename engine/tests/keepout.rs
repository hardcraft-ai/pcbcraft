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

/// A module's pad 0.6 mm across at the inner corner of a notch in an area that keeps tracks out
/// (an antenna's), its net's class asking for 0.8 mm tracks: the pad is left through a neck clear
/// of the area, not entered anywhere on its copper by the full width, which would reach in.
#[test]
fn a_pad_narrower_than_its_track_beside_a_keepout_is_left_clear_of_it() {
    let text = r#"(kicad_pcb (version 20240108) (generator test)
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND")
  (gr_rect (start 0 0) (end 40 30) (layer "Edge.Cuts") (stroke (width 0.05)))
  (zone (net 0) (net_name "") (layers "F.Cu" "B.Cu") (hatch edge 0.5)
    (keepout (tracks not_allowed) (vias not_allowed) (pads not_allowed) (copperpour not_allowed) (footprints allowed))
    (polygon (pts (xy 10 5) (xy 30 5) (xy 30 9.65) (xy 19.65 9.65) (xy 19.65 12) (xy 10 12))))
  (footprint "M" (layer "F.Cu") (at 20 10) (property "Reference" "U1") (property "Value" "x")
    (pad "1" smd rect (at 0 0) (size 0.6 0.6) (layers "F.Cu") (net 1 "GND")))
  (footprint "J" (layer "F.Cu") (at 14 16) (property "Reference" "J1") (property "Value" "x")
    (pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu") (net 1 "GND"))))"#;
    let (mut b, _) = kicad::parse(text).unwrap();
    (b.rules.track_width, b.rules.clearance) = (0.8, 0.15);
    assert_eq!(drc::check(&b).count("keepout"), 0, "the pad itself stands clear: {:?}", drc::check(&b).violations);
    let mut faults = Vec::new();
    for grid in [0.05, 0.1] {
        let mut b = b.clone();
        pcbcraft::route::route(&mut b, &pcbcraft::route::RouteParams { grid, ..Default::default() }, &mut |_, _| true);
        let r = drc::check(&b);
        assert!(r.unconnected.is_empty(), "{:?}", r.unconnected);
        faults.extend(r.violations.into_iter().filter(|v| v.kind == "keepout").map(|v| (grid, v.at)));
    }
    assert!(faults.is_empty(), "{faults:?}");
}
