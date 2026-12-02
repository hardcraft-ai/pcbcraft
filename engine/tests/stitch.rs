// SPDX-License-Identifier: Apache-2.0
//! Ground beside a radio line: vias along both sides, a pour around it, its reference layer
//! whole under it.

use pcbcraft::board::NetClass;
use pcbcraft::classes::{self, ClassLimit};
use pcbcraft::stitch::{self, StitchParams};
use pcbcraft::{drc, geom::dist_pt_seg, kicad};

/// A locked line across a four-layer card, ground poured on In1, and a signal pad standing
/// close to the line where no via fits.
fn board() -> (pcbcraft::board::Board, kicad::Doc) {
    let pad = |r: &str, x: f64, y: f64, net: usize, name: &str| {
        format!(r#"(footprint "pad" (layer "F.Cu") (at {x} {y}) (property "Reference" "{r}" (at 0 -1.5) (layer "F.SilkS")) (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net {net} "{name}")))"#)
    };
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "RF_ANT") (net 2 "SIG") (net 3 "GND")
  {} {} {}
  (segment (start 5 10) (end 25 10) (width 0.4) (locked yes) (layer "F.Cu") (net 1))
  (zone (net 3) (net_name "GND") (layer "In1.Cu") (polygon (pts (xy 0 0) (xy 30 0) (xy 30 20) (xy 0 20))))
  (gr_rect (start 0 0) (end 30 20) (layer "Edge.Cuts") (stroke (width 0.1))))"#,
        pad("U1", 5.0, 10.0, 1, "RF_ANT"),
        pad("J1", 25.0, 10.0, 1, "RF_ANT"),
        pad("TP1", 15.0, 11.2, 2, "SIG"),
    );
    let (mut b, doc) = kicad::parse(&text).unwrap();
    b.rules.track_width = 0.15;
    b.rules.clearance = 0.2;
    b.rules.via_dia = 0.5;
    b.rules.via_drill = 0.25;
    b.rules.hole_to_hole = 0.25;
    b.classes.push(NetClass { name: "RF".into(), clearance: 0.2, track_width: 0.4, via_dia: 0.5, via_drill: 0.25 });
    b.net_class = vec![0, 1, 0, 0];
    b.limits = vec![ClassLimit { class: "RF".into(), z0: Some(50.0), layers: vec!["F.Cu".into()], vias: false, ground: Some(("In1.Cu".into(), 0.5)), ..Default::default() }];
    (b, doc)
}

#[test]
fn vias_stand_along_both_sides_and_keep_clear() {
    let (mut b, mut doc) = board();
    let p = StitchParams { pitch: 1.0, gap: 0.0, ground: 3, pour: 1.0, under: Some((1, 0.5)) };
    let rep = stitch::stitch(&mut b, &mut doc, &[1], &p).unwrap();
    // Twenty places a side along 20 mm. The first and last are too near the line's own pads,
    // and two below too near the signal's.
    assert_eq!((rep.vias, rep.left_out), (34, 6));
    let (above, below) = (b.vias.iter().filter(|v| v.pos.y < 10.0).count(), b.vias.iter().filter(|v| v.pos.y > 10.0).count());
    assert_eq!((above, below), (18, 16));
    // Each one the line's clearance from its edge, locked, of ground.
    for v in &b.vias {
        let d = dist_pt_seg(v.pos, pcbcraft::geom::Pt::new(5.0, 10.0), pcbcraft::geom::Pt::new(25.0, 10.0)) - 0.2 - v.dia / 2.0;
        assert!((d - 0.2).abs() < 1e-6 && v.locked && v.net == 3, "{v:?}");
    }
    assert_eq!(drc::check(&b).count("clearance"), 0, "{:?}", drc::check(&b).violations);
    // The pour on the front and the copper on In1, as zones KiCad fills.
    assert_eq!(rep.zones, 2);
    let text = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
    let back = kicad::parse(&text).unwrap().0;
    assert_eq!(back.zones.iter().filter(|z| z.net == 3).count(), 3);
    let mut back = back;
    back.limits = b.limits.clone();
    back.classes = b.classes.clone();
    back.net_class = b.net_class.clone();
    let l = &classes::lines(&back)[0];
    assert!(l.ok() && l.beside == rep.vias, "{}", l.describe(&back));
}

/// The line as its class keeps it, with no lock: a routing that starts afresh leaves it, lays
/// its ground anew and routes the rest around.
#[test]
fn routing_anew_keeps_the_line_and_lays_its_ground() {
    let (mut b, mut doc) = board();
    for t in b.tracks.iter_mut() {
        t.locked = false;
    }
    // Ground beside it from an earlier routing, at another pitch: taken up and set anew.
    let p = StitchParams { pitch: 2.0, gap: 0.0, ground: 3, pour: 1.0, under: Some((1, 0.5)) };
    stitch::vias(&mut b, &[1], &p);
    assert_eq!(b.vias.len(), 20);
    let r = pcbcraft::route::route(&mut b, &pcbcraft::route::RouteParams::default(), &mut |_, _| true);
    let line: Vec<_> = b.tracks.iter().filter(|t| t.net == 1).map(|t| (t.a.x, t.a.y, t.b.x, t.b.y)).collect();
    assert_eq!(line, vec![(5.0, 10.0, 25.0, 10.0)]);
    assert_eq!(b.vias.iter().filter(|v| v.net == 3).count(), 34, "{:?}", r.warnings);
    assert!(r.warnings.iter().any(|w| w.starts_with("ground beside RF_ANT: 34 vias")), "{:?}", r.warnings);
    assert_eq!(drc::check(&b).missing_links(), 0);
    // The zones follow: the ones made before are replaced, not added to.
    assert_eq!(stitch::sync_zones(&mut b, &mut doc).unwrap(), 2);
    assert_eq!(stitch::sync_zones(&mut b, &mut doc).unwrap(), 2);
    let text = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
    assert_eq!(text.matches("\"stitch RF_ANT\"").count(), 2);
}

/// A part of the line moved: the line no longer joins its pads. The router routes it within its
/// class and says it is to be laid again.
#[test]
fn a_broken_line_is_routed_and_named() {
    let (mut b, _) = board();
    for t in b.tracks.iter_mut() {
        t.locked = false;
    }
    let j1 = b.parts.iter().position(|p| p.refdes == "J1").unwrap();
    b.parts[j1].pos = pcbcraft::geom::Pt::new(25.0, 14.0);
    let r = pcbcraft::route::route(&mut b, &pcbcraft::route::RouteParams::default(), &mut |_, _| true);
    assert!(r.warnings.iter().any(|w| w.contains("RF_ANT no longer joins its pads")), "{:?}", r.warnings);
    assert_eq!(drc::check(&b).missing_links(), 0);
    assert!(b.tracks.iter().filter(|t| t.net == 1).all(|t| t.layer == 0) && b.vias.iter().all(|v| v.net != 1));
}

/// The ground comes last: a signal that must pass beside the line gets through, and the vias
/// take what room is left, at the pitch the class asks for.
#[test]
fn the_ground_never_leaves_a_connection_open() {
    let (mut b, _) = board();
    for t in b.tracks.iter_mut() {
        t.locked = false;
    }
    b.limits[0].pitch = Some(2.0);
    let r = pcbcraft::route::route(&mut b, &pcbcraft::route::RouteParams::default(), &mut |_, _| true);
    assert_eq!(drc::check(&b).missing_links(), 0, "{:?}", r.warnings);
    assert_eq!(drc::check(&b).count("clearance"), 0);
    let note = r.warnings.iter().find(|w| w.starts_with("ground beside RF_ANT")).unwrap();
    assert!(note.contains("every 2 mm"), "{note}");
    assert!(b.vias.iter().filter(|v| v.net == 3).count() <= 20);
}
