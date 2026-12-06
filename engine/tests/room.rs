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

/// A chip, its bypass capacitor far from it, and a resistor on one of its signals.
const CHIP_AND_PARTS: &str = r#"(kicad_pcb (version 20240108) (generator test)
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

/// Room by a chip: its capacitor, far off, comes by the pin it serves; a resistor in the way of
/// nothing stays where it stood.
#[test]
fn make_room_brings_a_capacitor_to_its_pin() {
    let src = CHIP_AND_PARTS;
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
    // Two rows of vias of the default class fit between the pads' ends and the part: the pads are
    // closer than a via and its clearance, so every other via stands a row further out.
    assert!(0.5 < b.rules.via_dia + b.rules.clearance);
    let need = 22.4 + 2.0 * (b.rules.via_dia + b.rules.clearance) + 0.1;
    assert!(s.mid.x - 0.9 >= need - 1e-6 || (s.mid.y - 20.0).abs() > 1.25 + 0.45, "R1 at {:?} stands in the pads' way out (needs x ≥ {need})", s.mid);
    assert!(f.first_refusal.as_deref().is_some_and(|w| w.contains("the way out of pad U1.")), "{:?}", f.first_refusal);
    // A part that stands there already is named with the pads whose way it stands in, from any of
    // the pads beside them; out of the lanes it is not.
    let mut c = b.clone();
    c.parts[r1].pos = Pt::new(23.8, 20.25);
    let u1 = c.parts.iter().position(|q| q.refdes == "U1").unwrap();
    let way = room::in_the_way(&c, u1, 2);
    assert_eq!(way.len(), 1, "{way:?}");
    assert_eq!(way[0].0, "R1");
    assert!(way[0].1.contains(&"pad U1.4".to_string()) && !way[0].1.contains(&"pad U1.1".to_string()), "{way:?}");
    assert!(room::in_the_way(&b, u1, 2).is_empty());
}

/// Making room: the small parts by the chip and those that serve it are free, a locked one and one
/// on a net of a class without vias are held and told, and the locks come back as they were.
#[test]
fn making_room_frees_the_small_parts_by_the_chip_and_holds_the_rest() {
    use pcbcraft::room::{chips_named, free_parts, place_freed, MakeRoom};
    let told = || {
        let lines = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let sink = lines.clone();
        (lines, move |l: String| sink.borrow_mut().push(l))
    };
    // A track out of the resistor's pad, to nowhere.
    let src = CHIP_AND_PARTS.replace("(footprint \"Resistor_SMD", "(segment (start 9.5 10) (end 9.5 14) (width 0.2) (layer \"F.Cu\") (net 3))\n  (footprint \"Resistor_SMD");
    let (start, _) = kicad::parse(&src).unwrap();
    assert_eq!(start.tracks.len(), 1);
    let (c1, r1) = (start.parts.iter().position(|q| q.refdes == "C1").unwrap(), start.parts.iter().position(|q| q.refdes == "R1").unwrap());
    assert!(chips_named(&start, "U1,U9").unwrap_err().contains("U9: no such part"));
    let m = MakeRoom { chips: chips_named(&start, "U1").unwrap(), radius: 12.0, reach: 40.0, clear_copper: false, free_rf: false, from_here: false, area: None };

    // The capacitor serves the chip and is free wherever it stands; the resistor is within reach.
    let mut b = start.clone();
    let (lines, say) = told();
    let freed = free_parts(&mut b, &m, &say).unwrap();
    assert_eq!(freed.parts, vec![c1, r1], "{:?}", lines.borrow());
    assert!(b.tracks.is_empty(), "the copper at a freed part's pad is taken up");
    assert!(b.parts[0].locked, "every other part is held for the run");
    assert!(lines.borrow().last().unwrap().starts_with("make room  2 part(s) free within 12 mm of U1 or beside the board: C1 R1;"), "{:?}", lines.borrow());
    let (placed, missed) = place_freed(&mut b, &m, freed, &say);
    assert_eq!((placed, missed.len()), (2, 0), "{:?}", lines.borrow());
    assert!(b.parts.iter().all(|q| !q.locked), "the locks are as they were");
    assert!(lines.borrow().iter().any(|l| l.starts_with("  placed   C1 by U1.1")), "{:?}", lines.borrow());

    // Locked, the capacitor stays and is named.
    let mut b = start.clone();
    b.parts[c1].locked = true;
    let (lines, say) = told();
    let freed = free_parts(&mut b, &m, &say).unwrap();
    assert_eq!(freed.parts, vec![r1]);
    assert!(lines.borrow().iter().any(|l| l.starts_with("held       C1 locked")), "{:?}", lines.borrow());
    place_freed(&mut b, &m, freed, &say);
    assert!(b.parts[c1].locked && !b.parts[r1].locked && !b.parts[0].locked);
    assert!(b.parts[c1].pos.dist(start.parts[c1].pos) < 1e-9);

    // The resistor's signal in a class that takes no vias: the resistor stays with its copper.
    let mut b = start.clone();
    let n = b.net_id("A").unwrap();
    let base = b.class_of(n);
    b.classes.push(pcbcraft::board::NetClass { name: "RF".into(), ..base });
    if b.net_class.len() <= n {
        b.net_class.resize(n + 1, 0);
    }
    b.net_class[n] = b.classes.len();
    b.class_no_vias.push("RF".into());
    let ruled = b.clone();
    let (lines, say) = told();
    let freed = free_parts(&mut b, &m, &say).unwrap();
    assert_eq!(freed.parts, vec![c1]);
    assert_eq!(b.tracks.len(), 1);
    assert!(lines.borrow().iter().any(|l| l.starts_with("held       R1 on nets of a class")), "{:?}", lines.borrow());
    // Asked to, it is freed as well.
    let mut b = ruled.clone();
    let freed = free_parts(&mut b, &MakeRoom { free_rf: true, ..m.clone() }, &say).unwrap();
    assert_eq!(freed.parts, vec![c1, r1]);

    // Nothing to free is an error, and nothing is changed.
    let mut b = start.clone();
    b.parts[c1].locked = true;
    b.parts[r1].locked = true;
    let e = free_parts(&mut b, &m, &say).err().unwrap();
    assert!(e.contains("no small part within 12 mm of U1"), "{e}");
    assert_eq!(b.tracks.len(), 1);

    // With the copper cleared, what is in the area goes, every net's.
    let src = CHIP_AND_PARTS.replace("(footprint \"Resistor_SMD", "(segment (start 24 14) (end 24 26) (width 0.2) (layer \"F.Cu\") (net 4))\n  (footprint \"Resistor_SMD").replace("(net 3 \"A\")\n", "(net 3 \"A\") (net 4 \"X\")\n");
    let (mut b, _) = kicad::parse(&src).unwrap();
    let mut kept = b.clone();
    free_parts(&mut kept, &m, &say).unwrap();
    assert_eq!(kept.tracks.len(), 1, "a track of a net of no freed pad stays");
    free_parts(&mut b, &MakeRoom { clear_copper: true, ..m.clone() }, &say).unwrap();
    assert!(b.tracks.is_empty());

    // An area of the board (GitHub #13): only what stands in it is freed, whatever it serves,
    // and it goes back by the pin it serves.
    let at = start.parts[r1].pos;
    let area = pcbcraft::room::parse_area(&format!("{},{},{},{}", at.x + 0.5, at.y + 0.5, at.x - 0.5, at.y - 0.5)).unwrap();
    assert!(pcbcraft::room::parse_area("1,2,3").is_err() && pcbcraft::room::parse_area("1,2,1,5").is_err());
    let ma = MakeRoom { chips: pcbcraft::room::all_chips(&start), area: Some(area), ..m.clone() };
    let mut b = start.clone();
    let (lines, say) = told();
    let freed = free_parts(&mut b, &ma, &say).unwrap();
    assert_eq!(freed.parts, vec![r1], "{:?}", lines.borrow());
    assert!(lines.borrow().last().unwrap().contains("free in the area ("), "{:?}", lines.borrow());
    let (placed, missed) = place_freed(&mut b, &ma, freed, &say);
    assert_eq!((placed, missed.len()), (1, 0), "{:?}", lines.borrow());
    assert!(b.parts[c1].pos.dist(start.parts[c1].pos) < 1e-9, "the capacitor outside the area stays");
}

/// Room by a chip walled in: one pocket by its supply pin, room enough for one capacitor. The one
/// held nearest its pin (a bypass of 5 mm) gets the pocket before a bulk one of 10 mm, which is
/// bigger; the bulk one goes farther out, past its own limit (place_freed names it).
#[test]
fn make_room_gives_the_pocket_to_the_capacitor_held_nearest() {
    let wall = |r: &str, x0: f64, y0: f64, x1: f64, y1: f64| {
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let (hw, hh) = ((x1 - x0) / 2.0, (y1 - y0) / 2.0);
        format!(r#"  (footprint "Package_X:Wall" (layer "F.Cu") (at {cx} {cy}) (property "Reference" "{r}") (property "Value" "w") (sheetname "/")
    (fp_rect (start {} {}) (end {hw} {hh}) (layer "F.CrtYd") (stroke (width 0.05))))
"#, -hw, -hh)
    };
    let mut src = String::from(r#"(kicad_pcb (version 20240108) (generator test)
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "+3V3") (net 2 "GND")
  (gr_rect (start 0 0) (end 60 40) (layer "Edge.Cuts") (stroke (width 0.1)))
  (footprint "Package_SO:SOIC-8" (layer "F.Cu") (at 20 20) (property "Reference" "U1") (property "Value" "x") (sheetname "/")
    (fp_rect (start -2 -1) (end 2 1) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -1.5 0) (size 0.6 0.6) (layers "F.Cu") (net 1 "+3V3"))
    (pad "2" smd rect (at 1.5 0) (size 0.6 0.6) (layers "F.Cu") (net 2 "GND"))
    (pad "3" smd rect (at -0.5 -0.5) (size 0.3 0.3) (layers "F.Cu")) (pad "4" smd rect (at 0 -0.5) (size 0.3 0.3) (layers "F.Cu"))
    (pad "5" smd rect (at 0.5 -0.5) (size 0.3 0.3) (layers "F.Cu")) (pad "6" smd rect (at -0.5 0.5) (size 0.3 0.3) (layers "F.Cu"))
    (pad "7" smd rect (at 0 0.5) (size 0.3 0.3) (layers "F.Cu")) (pad "8" smd rect (at 0.5 0.5) (size 0.3 0.3) (layers "F.Cu")))
  (footprint "Capacitor_SMD:C_0402_1005Metric" (layer "F.Cu") (at 50 35) (property "Reference" "C1") (property "Value" "100n") (sheetname "/")
    (fp_rect (start -0.9 -0.5) (end 0.9 0.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 1 "+3V3"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 2 "GND")))
  (footprint "Capacitor_SMD:C_0805_2012Metric" (layer "F.Cu") (at 50 5) (property "Reference" "C2") (property "Value" "10u") (sheetname "/")
    (fp_rect (start -1.5 -0.8) (end 1.5 0.8) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -1 0) (size 0.9 1.2) (layers "F.Cu") (net 1 "+3V3"))
    (pad "2" smd rect (at 1 0) (size 0.9 1.2) (layers "F.Cu") (net 2 "GND")))
"#);
    // The pocket: x 14.9 to 18, y 18.8 to 21.2, room for one of the two; everything else within
    // 10 mm of the pin is wall.
    src += &wall("W1", 2.0, 8.0, 14.9, 32.0);
    src += &wall("W2", 14.9, 8.0, 32.0, 18.8);
    src += &wall("W3", 14.9, 21.2, 32.0, 32.0);
    src += &wall("W4", 22.0, 18.8, 32.0, 21.2);
    src += ")";
    let (mut b, _) = pcbcraft::kicad::parse(&src).unwrap();
    let at = |b: &pcbcraft::board::Board, r: &str| b.parts.iter().position(|q| q.refdes == r).unwrap();
    let (c1, c2) = (at(&b, "C1"), at(&b, "C2"));
    let got = pcbcraft::room::make_room(&mut b, &[0], &[c2, c1], 40.0);
    assert!(got.iter().all(|g| g.1.is_some()), "{got:?}");
    let pin = b.parts[0].to_abs(b.parts[0].pads[0].pos);
    let d = |i: usize| b.parts[i].to_abs(b.parts[i].pads[0].pos).dist(pin);
    assert!(d(c1) < 5.0, "C1 {:.1} mm from the pin, C2 {:.1}", d(c1), d(c2));
    assert!(d(c2) > 10.0, "C2 {:.1} mm", d(c2));
    assert_eq!(pcbcraft::drc::check(&b).count("courtyard"), 0);
}

/// --from-here: two capacitors on top of each other by their chip are put apart, by the pin they
/// serve; a resistor that stands in nobody's way stays where it is.
#[test]
fn from_here_moves_only_what_stands_in_the_way() {
    let src = r#"(kicad_pcb (version 20240108) (generator test)
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "+3V3") (net 2 "GND") (net 3 "A")
  (gr_rect (start 0 0) (end 60 40) (layer "Edge.Cuts") (stroke (width 0.1)))
  (footprint "Package_SO:SOIC-8" (layer "F.Cu") (at 20 20) (property "Reference" "U1") (property "Value" "x") (sheetname "/")
    (fp_rect (start -2 -1) (end 2 1) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -1.5 0) (size 0.6 0.6) (layers "F.Cu") (net 1 "+3V3"))
    (pad "2" smd rect (at 1.5 0) (size 0.6 0.6) (layers "F.Cu") (net 2 "GND"))
    (pad "3" smd rect (at -0.5 -0.5) (size 0.3 0.3) (layers "F.Cu") (net 3 "A")) (pad "4" smd rect (at 0 -0.5) (size 0.3 0.3) (layers "F.Cu"))
    (pad "5" smd rect (at 0.5 -0.5) (size 0.3 0.3) (layers "F.Cu")) (pad "6" smd rect (at -0.5 0.5) (size 0.3 0.3) (layers "F.Cu"))
    (pad "7" smd rect (at 0 0.5) (size 0.3 0.3) (layers "F.Cu")) (pad "8" smd rect (at 0.5 0.5) (size 0.3 0.3) (layers "F.Cu")))
  (footprint "Capacitor_SMD:C_0402_1005Metric" (layer "F.Cu") (at 16 20) (property "Reference" "C1") (property "Value" "100n") (sheetname "/")
    (fp_rect (start -0.9 -0.5) (end 0.9 0.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 1 "+3V3"))
    (pad "2" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 2 "GND")))
  (footprint "Capacitor_SMD:C_0402_1005Metric" (layer "F.Cu") (at 16.3 20.2) (property "Reference" "C2") (property "Value" "1u") (sheetname "/")
    (fp_rect (start -0.9 -0.5) (end 0.9 0.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 1 "+3V3"))
    (pad "2" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 2 "GND")))
  (footprint "Resistor_SMD:R_0402_1005Metric" (layer "F.Cu") (at 40 30) (property "Reference" "R1") (property "Value" "1k") (sheetname "/")
    (fp_rect (start -0.9 -0.5) (end 0.9 0.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 3 "A"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 2 "GND"))))"#;
    let (mut b, _) = kicad::parse(src).unwrap();
    let at = |b: &pcbcraft::board::Board, r: &str| b.parts.iter().position(|q| q.refdes == r).unwrap();
    let (c1, c2, r1) = (at(&b, "C1"), at(&b, "C2"), at(&b, "R1"));
    assert!(drc::check(&b).count("courtyard") > 0);
    let m = room::MakeRoom { chips: room::all_chips(&b), radius: 2.0, reach: 15.0, clear_copper: false, free_rf: false, from_here: true, area: None };
    let said = std::cell::RefCell::new(Vec::new());
    let say = |l: String| said.borrow_mut().push(l);
    let freed = room::free_parts(&mut b, &m, &say).unwrap();
    assert!(freed.parts.contains(&c1) && freed.parts.contains(&c2) && !freed.parts.contains(&r1), "{:?}", said.borrow());
    let (placed, missed) = room::place_freed(&mut b, &m, freed, &say);
    assert_eq!((placed, missed.len()), (2, 0), "{:?}", said.borrow());
    assert_eq!(drc::check(&b).count("courtyard"), 0);
    assert!(b.parts[r1].pos.dist(Pt::new(40.0, 30.0)) < 1e-9);
    let pin = b.parts[0].to_abs(b.parts[0].pads[0].pos);
    for c in [c1, c2] {
        let d = b.parts[c].to_abs(b.parts[c].pads[0].pos).dist(pin);
        assert!(d < 5.0, "{} {d:.1} mm from its pin", b.parts[c].refdes);
    }
}

/// A chip named Q… (an old house style) is told by its pads: it is a chip, not a small part to
/// move out of the way; a transistor Q2 with three pads stays small (GitHub #13, item 12).
#[test]
fn a_chip_named_q_is_a_chip_by_its_pads() {
    let mut balls = String::new();
    for k in 0..9 {
        balls += &format!("(pad \"{}\" smd circle (at {} {}) (size 0.25 0.25) (layers \"F.Cu\"))", k + 1, 0.4 * (k % 3) as f64, 0.4 * (k / 3) as f64);
    }
    let src = format!(
        r#"(kicad_pcb (version 20240108) (generator test)
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "")
  (gr_rect (start 0 0) (end 20 20) (layer "Edge.Cuts") (stroke (width 0.1)))
  (footprint "Package_CSP:WLCSP-9" (layer "F.Cu") (at 5 5) (property "Reference" "Q1") (property "Value" "x")
    (fp_rect (start -0.5 -0.5) (end 1.3 1.3) (layer "F.CrtYd") (stroke (width 0.05))) {balls})
  (footprint "Package_TO_SOT_SMD:SOT-23" (layer "F.Cu") (at 15 15) (property "Reference" "Q2") (property "Value" "x")
    (fp_rect (start -1.5 -1.5) (end 1.5 1.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -1 1) (size 0.6 0.6) (layers "F.Cu")) (pad "2" smd rect (at 1 1) (size 0.6 0.6) (layers "F.Cu")) (pad "3" smd rect (at 0 -1) (size 0.6 0.6) (layers "F.Cu"))))"#
    );
    let (b, _) = kicad::parse(&src).unwrap();
    assert!(pcbcraft::names::chip(&b.parts[0]) && !pcbcraft::names::small(&b.parts[0]));
    assert!(!pcbcraft::names::chip(&b.parts[1]) && pcbcraft::names::small(&b.parts[1]));
    assert_eq!(room::all_chips(&b), vec![0]);
}
