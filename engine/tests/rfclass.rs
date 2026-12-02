// SPDX-License-Identifier: Apache-2.0
//! A radio line's class: its impedance, its one layer, no vias, and a reference layer kept whole
//! under it.

use pcbcraft::board::NetClass;
use pcbcraft::classes::{self, ClassLimit};
use pcbcraft::json::Json;
use pcbcraft::route::{self, RouteParams};
use pcbcraft::{drc, kicad};

#[test]
fn the_limits_go_to_the_rules_and_come_back() {
    let asked = Json::parse(r#"{"classes": [{"name": "RF", "z0": 50, "layers": ["F.Cu"], "vias": 0, "ground": {"layer": "In1.Cu", "margin": 0.5, "pitch": 2, "gap": 0.25}, "nets": ["RF_*"]}]}"#).unwrap();
    let specs = classes::parse_specs(&asked).unwrap();
    let text = classes::merge_rules("", &classes::rules(&specs));
    assert!(text.contains("(constraint disallow via)") && text.contains("A.Layer != 'F.Cu'"), "{text}");
    let back = classes::read_limits(&text);
    assert_eq!(back, vec![ClassLimit { class: "RF".into(), z0: Some(50.0), layers: vec!["F.Cu".into()], vias: false, ground: Some(("In1.Cu".into(), 0.5)), pitch: Some(2.0), gap: Some(0.25) }]);
    // Asked again, the class gets its rules anew; another class's stay.
    assert!(classes::kept_rules(&text, &["RF"], &[]).is_empty());
    assert!(!classes::kept_rules(&text, &["USB"], &[]).is_empty());
}

/// Four signal layers. The RF line runs across the middle between two pads; a signal's pads
/// stand above and below it, so the signal has to cross the line on another layer.
fn board(locked: bool) -> pcbcraft::board::Board {
    let pad = |r: &str, x: f64, y: f64, net: usize, name: &str| {
        format!(r#"(footprint "pad" (layer "F.Cu") (at {x} {y}) (property "Reference" "{r}" (at 0 -1.5) (layer "F.SilkS")) (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net {net} "{name}")))"#)
    };
    let line = if locked { r#"(segment (start 5 10) (end 25 10) (width 0.4) (locked yes) (layer "F.Cu") (net 1))"# } else { "" };
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "RF_ANT") (net 2 "SIG")
  {} {} {} {} {line}
  (gr_rect (start 0 0) (end 30 20) (layer "Edge.Cuts") (stroke (width 0.1))))"#,
        pad("U1", 5.0, 10.0, 1, "RF_ANT"),
        pad("J1", 25.0, 10.0, 1, "RF_ANT"),
        pad("TP2", 15.0, 4.0, 2, "SIG"),
        pad("TP3", 15.0, 16.0, 2, "SIG"),
    );
    let mut b = kicad::parse(&text).unwrap().0;
    b.rules.track_width = 0.15;
    b.rules.clearance = 0.15;
    b.classes.push(NetClass { name: "RF".into(), clearance: 0.2, track_width: 0.4, via_dia: 0.6, via_drill: 0.3 });
    b.net_class = vec![0, 1, 0];
    b.limits = vec![ClassLimit { class: "RF".into(), z0: Some(50.0), layers: vec!["F.Cu".into()], vias: false, ground: Some(("In1.Cu".into(), 0.5)), ..Default::default() }];
    b
}

#[test]
fn the_line_keeps_to_its_layer_without_vias() {
    let mut b = board(false);
    route::route(&mut b, &RouteParams::default(), &mut |_, _| true);
    let check = drc::check(&b);
    assert_eq!(check.missing_links(), 0, "open: {:?}", check.unconnected);
    assert_eq!(check.count("clearance"), 0, "{:?}", check.violations);
    assert!(b.tracks.iter().filter(|t| t.net == 1).all(|t| t.layer == 0));
    assert_eq!(b.vias.iter().filter(|v| v.net == 1).count(), 0);
    let lines = classes::lines(&b);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].layers == ["F.Cu"] && lines[0].vias == 0 && !lines[0].vias_against && lines[0].off_layer == 0, "{lines:?}");
}

#[test]
fn nothing_else_goes_under_a_locked_line_on_its_reference_layer() {
    // The signal may run only on the front and In1: In1 under the line is its only way across.
    let only = |b: &mut pcbcraft::board::Board| {
        b.classes.push(NetClass { name: "Slow".into(), clearance: 0.15, track_width: 0.15, via_dia: 0.6, via_drill: 0.3 });
        b.net_class[2] = 2;
        b.limits.push(ClassLimit { class: "Slow".into(), layers: vec!["F.Cu".into(), "In1.Cu".into()], vias: true, ..Default::default() });
    };
    let mut free = board(true);
    free.limits[0].ground = None;
    only(&mut free);
    route::route(&mut free, &RouteParams::default(), &mut |_, _| true);
    assert!(free.tracks.iter().any(|t| t.net == 2 && t.layer == 1), "without the reference layer kept, the signal crosses on In1");

    let mut b = board(true);
    only(&mut b);
    route::route(&mut b, &RouteParams::default(), &mut |_, _| true);
    let l = &classes::lines(&b)[0];
    let (layer, under, _) = l.ground.clone().unwrap();
    assert_eq!((layer.as_str(), under), ("In1.Cu", 0), "{}", l.describe(&b));
    // It goes round the end of the line instead.
    assert_eq!(drc::check(&b).missing_links(), 0);
    // No zone is drawn under it: the check says how much of it has none.
    assert!(!l.ok() && l.describe(&b).contains("no zone under it"), "{}", l.describe(&b));
}

/// Radio lines go first and straight; the signal that crosses goes round or under them.
#[test]
fn the_line_goes_first_and_straight() {
    let mut b = board(false);
    route::route(&mut b, &RouteParams::default(), &mut |_, _| true);
    assert_eq!(drc::check(&b).missing_links(), 0);
    let l = &classes::lines(&b)[0];
    assert!(l.bends == 0 && l.extra < 1e-6 && l.fault().is_none(), "{}", l.describe(&b));
}

/// A line kept from before that wanders is laid again, straight; one laid well stays.
#[test]
fn a_wandering_line_is_laid_again() {
    let mut b = board(false);
    let pt = pcbcraft::geom::Pt::new;
    for (a, c) in [(pt(5.0, 10.0), pt(10.0, 15.0)), (pt(10.0, 15.0), pt(20.0, 15.0)), (pt(20.0, 15.0), pt(25.0, 10.0))] {
        b.tracks.push(pcbcraft::board::Track { a, b: c, width: 0.4, layer: 0, net: 1, locked: false });
    }
    let l = &classes::lines(&b)[0];
    assert!(l.fault().is_some_and(|f| f.contains("longer than straight")), "{}", l.describe(&b));
    let r = route::route(&mut b, &RouteParams::default(), &mut |_, _| true);
    assert!(r.warnings.iter().any(|w| w.contains("RF_ANT is") && w.ends_with("laid again")), "{:?}", r.warnings);
    let l = &classes::lines(&b)[0];
    assert!(l.bends == 0 && l.fault().is_none(), "{}", l.describe(&b));
    // Laid well, it stays as it is the next time.
    let before: Vec<_> = b.tracks.iter().filter(|t| t.net == 1).map(|t| (t.a.x, t.a.y, t.b.x, t.b.y)).collect();
    let r = route::route(&mut b, &RouteParams::default(), &mut |_, _| true);
    assert!(!r.warnings.iter().any(|w| w.contains("laid again")), "{:?}", r.warnings);
    let after: Vec<_> = b.tracks.iter().filter(|t| t.net == 1).map(|t| (t.a.x, t.a.y, t.b.x, t.b.y)).collect();
    assert_eq!(before, after);
}
