// SPDX-License-Identifier: Apache-2.0
//! Tracks into pads from their middle and along their length.

use pcbcraft::{drc, entries, kicad};

/// A resistor turned along x, its pad 1 entered from the side (from above), pad 2 along its
/// length but off its middle line.
const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 20 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "R0603" (layer "F.Cu") (at 10 10) (property "Reference" "R1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at -0.8 0) (size 0.9 0.6) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at 0.8 0) (size 0.9 0.6) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (footprint "pad" (layer "F.Cu") (at 5 4) (property "Reference" "P1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 16 10.2) (property "Reference" "P2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (segment (start 5 4) (end 9.2 4) (width 0.2) (layer "F.Cu") (net 1) (uuid "a1"))
  (segment (start 9.2 4) (end 9.2 10) (width 0.2) (layer "F.Cu") (net 1) (uuid "a2"))
  (segment (start 10.8 10.2) (end 16 10.2) (width 0.2) (layer "F.Cu") (net 2) (uuid "b1"))
)"#;

#[test]
fn entries_from_the_side_and_off_the_middle_are_named_and_laid_again() {
    let (mut b, _) = kicad::parse(BOARD).unwrap();
    let kinds: Vec<entries::Kind> = entries::entries(&b).iter().map(|e| e.kind).collect();
    assert!(kinds.contains(&entries::Kind::Side) && kinds.contains(&entries::Kind::OffCentre), "{kinds:?}");
    let before = drc::check(&b);
    assert!(before.clean(), "{:?}", before.violations);
    let all: Vec<usize> = (1..b.nets.len()).collect();
    let (done, left) = entries::straighten(&mut b, &all);
    assert_eq!((done, left), (2, 0));
    assert!(entries::entries(&b).iter().all(|e| b.parts[e.part].refdes != "R1"), "{:?}", entries::entries(&b));
    let after = drc::check(&b);
    assert!(after.clean(), "{:?} {:?}", after.violations, after.unconnected);
}

/// A card edge's fingers with a keep-out over their tips: the straight piece out of a finger is
/// not laid into it (GitHub #15).
#[test]
fn no_stub_goes_into_a_keepout_that_forbids_tracks() {
    let src = r#"(kicad_pcb (version 20240108) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 40 30) (layer "Edge.Cuts") (stroke (width 0.05)))
  (footprint "Connector_Card:Edge" (layer "F.Cu") (at 20 25)
    (property "Reference" "J1" (at 0 -3) (layer "F.SilkS")) (property "Value" "EDGE" (at 0 3) (layer "F.SilkS"))
    (fp_rect (start -3 -4) (end 3 1.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -1 0) (size 0.6 2.5) (layers "F.Cu") (net 1 "A"))
    (pad "2" smd rect (at 1 0) (size 0.6 2.5) (layers "F.Cu") (net 2 "B"))
    (zone (net 0) (net_name "") (layers "F.Cu" "B.Cu") (hatch edge 0.5)
      (keepout (tracks not_allowed) (vias not_allowed) (pads allowed) (copperpour not_allowed) (footprints allowed))
      (polygon (pts (xy 17 25) (xy 23 25) (xy 23 27) (xy 17 27)))))
  (footprint "Resistor_SMD:R_0402_1005Metric" (layer "F.Cu") (at 20 10)
    (property "Reference" "R1" (at 0 -1) (layer "F.SilkS")) (property "Value" "1k" (at 0 1) (layer "F.SilkS"))
    (fp_rect (start -0.9 -0.5) (end 0.9 0.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 1 "A"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 2 "B"))))"#;
    let (mut b, _) = pcbcraft::kicad::parse(src).unwrap();
    let st = pcbcraft::entries::stubs(&b, &[], 0.3);
    let ko = b.abs_keepouts();
    for t in &st {
        let inside = |p: pcbcraft::geom::Pt| pcbcraft::geom::point_in_poly(p, &ko[0].poly);
        assert!(!inside(t.a) && !inside(t.b), "a stub into the keep-out: {t:?}");
    }
    b.tracks.extend(st);
    assert_eq!(pcbcraft::drc::check(&b).count("keepout"), 0);
}

/// A chip capacitor's pads, a little wider than they are long, count as square: a track straight
/// out of the middle across the part is as it should be. The other pad's track starts at a grid
/// point beside the pad's middle and meets a branch a hair before its first corner: it is laid
/// again all the same, and the slanted bit from the middle to the grid point goes with it.
#[test]
fn a_nearly_square_pad_and_a_branch_at_the_end_of_the_first_piece() {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 20 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "C0603" (layer "F.Cu") (at 10 10) (property "Reference" "C1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at -0.775 0) (size 0.9 0.95) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at 0.775 0) (size 0.9 0.95) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (footprint "pad" (layer "F.Cu") (at 9.225 5) (property "Reference" "P1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 17 10.1) (property "Reference" "P2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (footprint "pad" (layer "F.Cu") (at 13.05 5) (property "Reference" "P3" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (segment (start 9.225 10) (end 9.225 5) (width 0.2) (layer "F.Cu") (net 1) (uuid "a1"))
  (segment (start 10.775 10) (end 11 10.1) (width 0.2) (layer "F.Cu") (net 2) (uuid "b0"))
  (segment (start 11 10.1) (end 13 10.1) (width 0.2) (layer "F.Cu") (net 2) (uuid "b1"))
  (segment (start 13 10.1) (end 17 10.1) (width 0.2) (layer "F.Cu") (net 2) (uuid "b2"))
  (segment (start 13.05 10.1) (end 13.05 5) (width 0.2) (layer "F.Cu") (net 2) (uuid "b3"))
)"#;
    let (mut b, _) = kicad::parse(text).unwrap();
    let named = |b: &pcbcraft::board::Board| entries::entries(b).iter().map(|e| format!("{}.{} {:?}", b.parts[e.part].refdes, b.parts[e.part].pads[e.pad].name, e.kind)).collect::<Vec<_>>();
    assert_eq!(named(&b), vec!["C1.2 OffCentre".to_string()]);
    assert!(drc::check(&b).clean());
    let all: Vec<usize> = (1..b.nets.len()).collect();
    assert_eq!(entries::straighten(&mut b, &all), (1, 0));
    assert!(named(&b).is_empty(), "{:?}", named(&b));
    let after = drc::check(&b);
    assert!(after.clean(), "{:?} {:?}", after.violations, after.unconnected);
    // The bit from the middle to the grid point is gone, and the branch still starts where it did.
    assert!(!b.tracks.iter().any(|t| (t.b.x - 11.0).abs() < 1e-6 && (t.b.y - 10.1).abs() < 1e-6 && t.a.dist(t.b) < 0.3), "{:?}", b.tracks);
    assert!(b.tracks.iter().any(|t| (t.a.x - 13.05).abs() < 1e-6 && (t.b.y - 5.0).abs() < 1e-6));
}

/// The bend by which the router meets the end of a stub off the grid is copper its grid does not
/// count: where it would come too near another net's track the grid point is met straight from
/// the end instead. The boards the recipes are tried on come out with no clearance fault.
#[test]
fn a_bend_at_the_end_of_a_stub_keeps_its_distance() {
    let exe = env!("CARGO_BIN_EXE_pcbcraft");
    let dir = std::env::temp_dir().join(format!("pcbcraft-entries-bend-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let run = |words: &[&str]| {
        let o = std::process::Command::new(exe).args(words).current_dir(&dir).env("PCBCRAFT_NO_DAEMON", "1").env("PCBCRAFT_NO_KICAD_CHECK", "1").env("PCBCRAFT_HOME", dir.join("home")).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
    };
    for (parts, seed, layers) in [("50", "5", "4"), ("40", "7", "2")] {
        let said = run(&["synth", "-o", "b.kicad_pcb", "--parts", parts, "--seed", seed, "--layers", layers]);
        assert!(dir.join("b.kicad_pcb").is_file(), "{said}");
        run(&["place", "b.kicad_pcb", "--quiet", "-o", "p.kicad_pcb"]);
        let said = run(&["route", "p.kicad_pcb", "--quiet", "-o", "r.kicad_pcb"]);
        let (b, _) = kicad::load(&dir.join("r.kicad_pcb")).unwrap_or_else(|e| panic!("{e}\n{said}"));
        let rep = drc::check(&b);
        assert_eq!(rep.count("clearance"), 0, "{parts} parts, seed {seed}, {layers} layers: {:?}", rep.violations.iter().find(|v| v.kind == "clearance"));
        assert_eq!(rep.missing_links(), 0, "{parts} parts, seed {seed}, {layers} layers");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
