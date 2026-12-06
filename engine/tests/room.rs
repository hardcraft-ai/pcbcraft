// SPDX-License-Identifier: Apache-2.0
//! Room for a part: the nearest places where it fits, and why the nearest that did not was refused.

use pcbcraft::geom::Pt;
use pcbcraft::{drc, kicad, room};

const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "test")
  (setup (pad_to_mask_clearance 0))
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 20 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "R" (layer "F.Cu") (at 5 5) (property "Reference" "R1" (at 0 -1.5) (layer "F.SilkS"))
    (fp_rect (start -1.5 -0.8) (end 1.5 0.8) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -0.8 0) (size 0.8 1) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at 0.8 0) (size 0.8 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (footprint "R" (layer "F.Cu") (at 15 15) (property "Reference" "R2" (at 0 -1.5) (layer "F.SilkS"))
    (fp_rect (start -1.5 -0.8) (end 1.5 0.8) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -0.8 0) (size 0.8 1) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at 0.8 0) (size 0.8 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (segment (start 0.5 10) (end 19.5 10) (width 0.3) (layer "F.Cu") (net 2) (uuid "s1"))
)"#;

fn params(near: Pt) -> room::Params {
    room::Params { near, count: 4, within: 6.0, step: 0.25, rots: vec![0.0, 90.0], apart: 0.8, pad: None, clear: Vec::new() }
}

#[test]
fn the_places_found_pass_the_check() {
    let (b, _) = kicad::parse(BOARD).unwrap();
    let i = b.parts.iter().position(|p| p.refdes == "R2").unwrap();
    let f = room::find(&b, &b.parts[i], Some(i), &params(Pt::new(10.0, 10.0)));
    assert_eq!(f.spots.len(), 4, "{f:?}");
    assert!(f.spots.windows(2).all(|w| w[0].dist <= w[1].dist), "nearest first");
    for s in &f.spots {
        let mut moved = b.clone();
        moved.parts[i].pos = s.pos;
        moved.parts[i].rot = s.rot;
        let rep = drc::check(&moved);
        let bad: Vec<_> = rep.violations.iter().filter(|v| matches!(v.kind, "clearance" | "courtyard" | "edge") && v.what.contains("R2")).map(|v| v.what.clone()).collect();
        assert!(bad.is_empty(), "spot {:?}: {bad:?}", s.mid);
    }
}

#[test]
fn the_nearest_refusal_names_what_is_in_the_way() {
    let (b, _) = kicad::parse(BOARD).unwrap();
    let i = b.parts.iter().position(|p| p.refdes == "R2").unwrap();
    // Pad 1 of R2 is on net A: on the track of B it does not fit.
    let f = room::find(&b, &b.parts[i], Some(i), &params(Pt::new(10.0, 10.0)));
    let why = f.first_refusal.expect("the point itself is on the track");
    assert!(why.contains("track B"), "{why}");
    // On R1 the courtyard is in the way.
    let f = room::find(&b, &b.parts[i], Some(i), &room::Params { within: 0.01, ..params(Pt::new(5.0, 5.0)) });
    assert!(f.spots.is_empty());
    assert!(f.first_refusal.unwrap().contains("courtyard of R1"));
}

/// A rule area where no part may stand: check reports a part in it, room keeps out of it.
#[test]
fn an_area_where_no_part_may_stand() {
    let area = r#"(zone (net 0) (net_name "") (layers "F.Cu") (name "no parts") (hatch edge 0.5)
      (keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints not_allowed))
      (polygon (pts (xy 12 12) (xy 18 12) (xy 18 18) (xy 12 18))))"#;
    let text = BOARD.replacen("(segment", &format!("{area}\n  (segment"), 1);
    let (b, _) = kicad::parse(&text).unwrap();
    let rep = drc::check(&b);
    let hits: Vec<_> = rep.violations.iter().filter(|v| v.kind == "keepout").map(|v| v.what.clone()).collect();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].contains("R2"));
    let i = b.parts.iter().position(|p| p.refdes == "R2").unwrap();
    let f = room::find(&b, &b.parts[i], Some(i), &params(Pt::new(15.0, 15.0)));
    assert!(!f.spots.is_empty());
    for s in &f.spots {
        let mut moved = b.clone();
        moved.parts[i].pos = s.pos;
        moved.parts[i].rot = s.rot;
        assert_eq!(drc::check(&moved).count("keepout"), 0, "spot {:?} is in the area", s.mid);
    }
    // Without the area R2 is where it may be.
    let (b, _) = kicad::parse(BOARD).unwrap();
    assert_eq!(drc::check(&b).count("keepout"), 0);
}

/// The ways out of a pad: a track 5 mm below stops the way down there, and names itself.
#[test]
fn the_ways_out_of_a_pad_name_what_ends_them() {
    let (b, _) = kicad::parse(BOARD).unwrap();
    let pi = b.parts.iter().position(|p| p.refdes == "R1").unwrap();
    let ex = room::exits(&b, pi, 0, 0.2, 0.5);
    assert_eq!(ex.len(), 8, "eight ways on its one layer");
    let down = ex.iter().find(|e| room::compass(e.dir) == "S").unwrap();
    assert!(down.blocked.is_none());
    assert!(down.stop.as_deref().is_some_and(|s| s.contains("track B")), "{down:?}");
    assert!(down.free > 3.5 && down.free < 4.8, "{down:?}");
    // To the right lies its own part's other pad, of another net, 0.8 mm off: the way ends there.
    let right = ex.iter().find(|e| room::compass(e.dir) == "E").unwrap();
    assert!(right.stop.as_deref().is_some_and(|w| w.contains("R1.2")), "{right:?}");
    assert!(right.free < 0.8, "{right:?}");
}

/// Room by a chip: its capacitor, far off, comes by the pin it serves; a resistor in the way of
/// nothing stays where it stood.
#[test]
fn make_room_brings_a_capacitor_to_its_pin() {
    let src = r#"(kicad_pcb (version 20240108) (generator test)
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "+3V3") (net 2 "GND") (net 3 "A")
  (gr_rect (start 0 0) (end 60 40) (layer "Edge.Cuts") (stroke (width 0.1)))
  (footprint "Package_SO:SOIC-8" (layer "F.Cu") (at 20 20) (property "Reference" "U1") (property "Value" "x") (sheetname "/")
    (fp_rect (start -2 -2) (end 2 2) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -1.5 0) (size 0.6 0.6) (layers "F.Cu") (net 1 "+3V3"))
    (pad "2" smd rect (at 1.5 0) (size 0.6 0.6) (layers "F.Cu") (net 2 "GND"))
    (pad "3" smd rect (at 0 1.5) (size 0.6 0.6) (layers "F.Cu") (net 3 "A")))
  (footprint "Capacitor_SMD:C_0402_1005Metric" (layer "F.Cu") (at 50 30) (property "Reference" "C1") (property "Value" "100n") (sheetname "/")
    (fp_rect (start -0.9 -0.5) (end 0.9 0.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 1 "+3V3"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 2 "GND")))
  (footprint "Resistor_SMD:R_0402_1005Metric" (layer "F.Cu") (at 10 10) (property "Reference" "R1") (property "Value" "1k") (sheetname "/")
    (fp_rect (start -0.9 -0.5) (end 0.9 0.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 3 "A"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 2 "GND"))))"#;
    let (mut b, _) = pcbcraft::kicad::parse(src).unwrap();
    let c1 = b.parts.iter().position(|q| q.refdes == "C1").unwrap();
    let r1 = b.parts.iter().position(|q| q.refdes == "R1").unwrap();
    let got = pcbcraft::room::make_room(&mut b, &[0], &[c1, r1], 40.0);
    assert!(got.iter().all(|g| g.1.is_some()), "{got:?}");
    let pin = b.parts[0].to_abs(b.parts[0].pads[0].pos);
    let cap = b.parts[c1].to_abs(b.parts[c1].pads[0].pos);
    assert!(cap.dist(pin) < 3.0, "C1 pad 1 at {cap:?}, U1 pin 1 at {pin:?}");
    assert!(b.parts[r1].pos.dist(pcbcraft::geom::Pt::new(10.0, 10.0)) < 0.01);
    assert_eq!(pcbcraft::drc::check(&b).count("courtyard"), 0);
}

/// A chip of fine pitch: the lane out of each of its edge pads is kept free of parts that are not
/// on that pad's net, so that the pad can still be reached; a part on the pad's net may stand there.
#[test]
fn the_way_out_of_a_fine_pitch_pad_is_kept_free() {
    let mut pads = String::new();
    for k in 0..6 {
        let y = -1.25 + 0.5 * k as f64;
        pads += &format!("(pad \"{}\" smd rect (at 2 {y}) (size 0.8 0.25) (layers \"F.Cu\") (net {} \"N{}\"))", k + 1, k + 1, k + 1);
    }
    let src = format!(
        r#"(kicad_pcb (version 20240108) (generator test)
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "N1") (net 2 "N2") (net 3 "N3") (net 4 "N4") (net 5 "N5") (net 6 "N6") (net 7 "X")
  (gr_rect (start 0 0) (end 40 40) (layer "Edge.Cuts") (stroke (width 0.1)))
  (footprint "Package_DFN_QFN:QFN" (layer "F.Cu") (at 20 20) (property "Reference" "U1") (property "Value" "x")
    (fp_rect (start -2.5 -2.5) (end 2.5 2.5) (layer "F.CrtYd") (stroke (width 0.05)))
    {pads})
  (footprint "Resistor_SMD:R_0402_1005Metric" (layer "F.Cu") (at 5 5) (property "Reference" "R1") (property "Value" "1k")
    (fp_rect (start -0.9 -0.45) (end 0.9 0.45) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 7 "X"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 7 "X"))))"#
    );
    let (b, _) = kicad::parse(&src).unwrap();
    let r1 = b.parts.iter().position(|q| q.refdes == "R1").unwrap();
    // Right outside the pads' ends (x 22.4): the courtyard edge is at 22.5.
    let f = room::find(&b, &b.parts[r1], Some(r1), &room::Params { near: Pt::new(23.4, 20.0), count: 1, within: 4.0, step: 0.1, rots: vec![0.0], apart: 0.5, pad: None, clear: Vec::new() });
    let s = &f.spots[0];
    // A via of the default class (its diameter and clearance) fits between the pads' ends and the part.
    let need = 22.4 + b.rules.via_dia + b.rules.clearance;
    assert!(s.mid.x - 0.9 >= need - 1e-6 || (s.mid.y - 20.0).abs() > 1.25 + 0.45, "R1 at {:?} stands in the pads' way out (needs x ≥ {need})", s.mid);
    assert!(f.first_refusal.as_deref().is_some_and(|w| w.contains("the way out of pad U1.")), "{:?}", f.first_refusal);
}
