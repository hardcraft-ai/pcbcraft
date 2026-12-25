// SPDX-License-Identifier: Apache-2.0
//! A fixture from a board's test points: the mirror image of the board, with a probe under every
//! point, a hole under every guide hole, and every net brought out.

use pcbcraft::board::{Board, PadKind};
use pcbcraft::geom::Pt;
use pcbcraft::jig::{self, JigParams, Modules};
use pcbcraft::route::{self, RouteParams};
use pcbcraft::synth::{self, SynthParams};
use pcbcraft::testpoints::{self, TestPointParams};
use pcbcraft::{drc, kicad};

/// A made-up board with guide holes and test points on its back.
fn board(guides: usize, pitch: f64) -> Board {
    let (b, mut doc) = kicad::parse(&synth::board(&SynthParams { parts: 30, seed: 3, layers: 2, placed: true, ..Default::default() })).unwrap();
    let holes = testpoints::add_guides(&b, &mut doc, guides, 1.6, 5.5);
    assert_eq!(holes.len(), guides);
    let p = TestPointParams { pitch, keep_clear: holes.iter().map(|h| (h.1, h.2.max(JigParams::default().guide_room()))).collect(), ..TestPointParams::default() };
    let rep = testpoints::add(&b, &mut doc, &p);
    assert!(rep.added.len() > 10, "{} points", rep.added.len());
    let (b, _) = kicad::parse(&kicad::to_string(&b, &doc, &kicad::SaveOptions::default())).unwrap();
    // A hole keeps the points off it, nothing stands on anything else, and around every hole
    // the board is bare.
    assert_eq!(drc::check(&b).count("courtyard"), 0);
    assert_eq!(b.keepouts.len(), guides);
    b
}

#[test]
fn a_probe_stands_under_every_point() {
    let b = board(3, 0.0);
    let p = JigParams::default();
    let plan = jig::plan(&b, &p).unwrap();
    let points = b.parts.iter().filter(|q| q.refdes.starts_with("TP")).count();
    assert_eq!(plan.points.len(), points);
    assert!(plan.back && plan.other_side.is_empty() && plan.tight.is_empty(), "{:?}", plan.tight);
    assert_eq!(plan.guides.len(), 3);
    // Three corners hold the board one way only, and no point is under a pin's nut.
    assert!(!plan.notes.iter().any(|n| n.contains("guide")), "{:?}", plan.notes);

    let (f, _) = kicad::parse(&jig::board_text(&b, &plan, &p, "made-up")).expect("the fixture parses");
    let bb = b.bbox();
    for q in b.parts.iter().filter(|q| q.refdes.starts_with("TP")) {
        let probe = f.parts.iter().find(|x| x.refdes == q.refdes).expect("a probe of the same name");
        let at = q.to_abs(q.pads[0].pos);
        // Seen through the fixture the board is mirrored left to right.
        assert!(probe.pos.dist(Pt::new(bb.lo.x + bb.hi.x - at.x, at.y)) < 1e-6, "{} at {:?}", q.refdes, probe.pos);
        assert_eq!(probe.pads[0].kind, PadKind::Thru);
        assert_eq!(f.nets[probe.pads[0].net], b.nets[q.pads[0].net]);
        assert!(probe.locked);
    }
    let holes: Vec<_> = f.parts.iter().filter(|x| x.refdes.starts_with("LOC")).collect();
    assert_eq!(holes.len(), 3);
    assert!(holes.iter().all(|h| h.pads[0].kind == PadKind::NpThru && h.pads[0].drill == p.pin_mount));
    // Every probed net comes out at one header pin, and the fixture holds all of it.
    for net in 1..f.nets.len() {
        let pins = f.parts.iter().filter(|x| x.refdes.starts_with('J')).flat_map(|x| x.pads.iter()).filter(|d| d.net == net).count();
        assert_eq!(pins, 1, "{}", f.nets[net]);
    }
    let check = drc::check(&f);
    assert_eq!((check.count("courtyard"), check.count("edge")), (0, 0), "{:?}", check.violations.first());

    let map = jig::pin_map(&b, &plan, &p, "made-up");
    assert_eq!(map.get("points").unwrap().as_arr().len(), points);
    assert!(map.get("points").unwrap().as_arr().iter().all(|t| t.get("header").is_some() && t.get("pin").is_some()));
    assert_eq!(map.get("guides").unwrap().as_arr().len(), 3);
}

#[test]
fn the_fixture_routes() {
    let b = board(3, 0.0);
    let p = JigParams::default();
    let plan = jig::plan(&b, &p).unwrap();
    let (mut f, _) = kicad::parse(&jig::board_text(&b, &plan, &p, "made-up")).unwrap();
    route::route(&mut f, &RouteParams::default(), &mut |_, _| true);
    let check = drc::check(&f);
    assert_eq!(check.count("clearance"), 0, "{:?}", check.violations.first());
    assert_eq!(check.missing_links(), 0, "open: {:?}", check.unconnected);
    // No track runs under the nut of a guide pin or the head of a mounting screw.
    assert_eq!(f.keepouts.len(), 3 + 4);
    assert_eq!(check.count("keepout"), 0, "{:?}", check.violations.first());
    for h in f.parts.iter().filter(|x| x.refdes.starts_with("LOC")) {
        assert!(f.tracks.iter().all(|t| pcbcraft::geom::dist_pt_seg(h.pos, t.a, t.b) >= p.guide_room() - 0.01), "{}", h.refdes);
    }
}

#[test]
fn points_too_near_for_the_probes_are_named() {
    // Points made without a pitch stand 2 mm apart at the nearest: too near for the 2.54 mm
    // probes, far enough for the next size down.
    let b = board(2, 0.0);
    let wide = JigParams { probe: jig::probe_named("p100").unwrap(), ..JigParams::default() };
    let plan = jig::plan(&b, &wide).unwrap();
    assert!(!plan.tight.is_empty());
    assert!(plan.tight.iter().all(|t| t.2 < wide.reach()));
    assert!(jig::plan(&b, &JigParams::default()).unwrap().tight.is_empty());
    // Two holes hold the board, but not one way only.
    assert!(plan.notes.iter().any(|n| n.contains("turned half a turn")), "{:?}", plan.notes);

    // Points made for the probes fit them.
    let b = board(2, 2.54);
    assert!(jig::plan(&b, &wide).unwrap().tight.is_empty());
}

#[test]
fn a_board_without_points_gets_no_fixture() {
    let (b, _) = kicad::parse(&synth::board(&SynthParams { parts: 12, seed: 1, layers: 2, placed: true, ..Default::default() })).unwrap();
    assert!(jig::plan(&b, &JigParams::default()).is_err());
}

#[test]
fn the_fixture_takes_its_size_from_the_grid() {
    let b = board(3, 0.0);
    let free = jig::plan(&b, &JigParams::default()).unwrap().outline;
    let m = Modules { room: 40.0, ..Modules::default() };
    let p = JigParams { modules: Some(m.clone()), ..JigParams::default() };
    let plan = jig::plan(&b, &p).unwrap();
    let (wide, deep) = plan.module.expect("a module");
    let (w, h) = m.size(wide, deep);
    assert!((plan.outline.w() - w).abs() < 1e-6 && (plan.outline.h() - h).abs() < 1e-6, "{:?}", plan.outline);
    // The board has not moved, all it needs is inside, and the strip asked for is above it.
    assert_eq!(plan.board, b.bbox());
    assert!(plan.outline.lo.x <= free.lo.x + 1e-6 && plan.outline.hi.x >= free.hi.x - 1e-6 && (plan.outline.hi.y - free.hi.y).abs() < 1e-6);
    let room = plan.room.expect("a strip");
    assert!(room.h() >= 40.0 - 1e-6 && (room.hi.y - free.lo.y).abs() < 1e-6, "{room:?}");
    assert!(plan.points.iter().all(|t| t.on.y > room.hi.y));
    // No smaller module of the grid would have done, either way round.
    for (a, c) in m.sizes.iter().filter(|s| s.0 * s.1 < wide * deep) {
        for (x, y) in [m.size(*a, *c), m.size(*c, *a)] {
            assert!(x < free.w() || y < free.h() + 40.0, "{a} x {c} holds it too");
        }
    }
    // The fixture is that board, and the map says what a frame needs.
    let (f, _) = kicad::parse(&jig::board_text(&b, &plan, &p, "made-up")).unwrap();
    assert!((f.bbox().w() - w).abs() < 0.2 && (f.bbox().h() - h).abs() < 0.2, "{:?}", f.bbox());
    let map = jig::pin_map(&b, &plan, &p, "made-up").pretty();
    assert!(map.contains("\"module\"") && map.contains("\"fixture_outline\"") && map.contains("\"room\""));

    // A size that is asked for and too small is refused, by its name.
    let small = JigParams { modules: Some(Modules { fixed: Some((1, 1)), ..Modules::default() }), ..JigParams::default() };
    assert!(jig::plan(&b, &small).unwrap_err().contains("1 x 1"));
    // And one that is asked for and large enough is taken, though a smaller would do.
    let large = JigParams { modules: Some(Modules { fixed: Some((12, 6)), ..Modules::default() }), ..JigParams::default() };
    assert_eq!(jig::plan(&b, &large).unwrap().module, Some((12, 6)));
}

#[test]
fn a_tester_is_seated_on_the_fixture() {
    let b = board(3, 0.0);
    let p = JigParams { headers: false, ..JigParams::default() };
    let plan = jig::plan(&b, &p).unwrap();
    // A tester's board as its schematic would give it: a part for every probe, all in one heap.
    let heap = |plan: &jig::Plan| {
        let (mut t, doc) = kicad::parse(&jig::board_text(&b, plan, &p, "made-up")).unwrap();
        for q in t.parts.iter_mut() {
            q.pos = Pt::new(0.0, 0.0);
            q.locked = false;
        }
        kicad::parse(&kicad::to_string(&t, &doc, &kicad::SaveOptions::default())).unwrap()
    };
    let (mut t, mut doc) = heap(&plan);
    assert_eq!(jig::seat(&mut t, &mut doc, &b, &plan, &p, "made-up").unwrap(), plan.points.len());
    let (seated, _) = kicad::parse(&kicad::to_string(&t, &doc, &kicad::SaveOptions { outline: Some(plan.outline.into()) })).unwrap();
    for point in &plan.points {
        let probe = seated.parts.iter().find(|q| q.refdes == point.refdes).unwrap();
        assert!(probe.pos.dist(point.on) < 1e-6 && probe.locked, "{} at {:?}", point.refdes, probe.pos);
    }
    assert!((seated.bbox().w() - plan.outline.w()).abs() < 0.2);

    // A tester that lacks a probe is refused, and the probe is named.
    let mut fewer = plan.clone();
    let gone = fewer.points.pop().unwrap();
    let (mut t, mut doc) = heap(&fewer);
    assert!(jig::seat(&mut t, &mut doc, &b, &plan, &p, "made-up").unwrap_err().contains(&gone.refdes));
}

#[test]
fn a_shunt_gets_a_point_by_each_end() {
    use pcbcraft::testpoints::{is_shunt, KELVIN, SHUNT_CLASS};
    let (mut b, mut doc) = kicad::parse(&synth::board(&SynthParams { parts: 30, seed: 3, layers: 2, placed: true, ..Default::default() })).unwrap();
    // A two-pad part between two nets is made a shunt, as a class given to it would.
    let k = (0..b.parts.len()).find(|&i| b.parts[i].pads.len() == 2 && b.parts[i].pads[0].net != 0 && b.parts[i].pads[1].net != 0 && b.parts[i].pads[0].net != b.parts[i].pads[1].net).expect("a part between two nets");
    b.parts[k].classes = vec![SHUNT_CLASS.to_string()];
    let shunt = b.parts[k].clone();
    assert!(is_shunt(&shunt));
    testpoints::add(&b, &mut doc, &TestPointParams::default());
    let (mut b, _) = kicad::parse(&kicad::to_string(&b, &doc, &kicad::SaveOptions::default())).unwrap();
    b.parts.iter_mut().find(|q| q.refdes == shunt.refdes).unwrap().classes = vec![SHUNT_CLASS.to_string()];
    // Each end has a point of its own net within reach of its pad.
    for d in &shunt.pads {
        let at = shunt.to_abs(d.pos);
        assert!(b.parts.iter().any(|t| t.refdes.starts_with("TP") && t.pads[0].net == d.net && t.center().dist(at) <= KELVIN), "no point by {}", b.nets[d.net]);
    }
    let p = JigParams::default();
    let plan = jig::plan(&b, &p).unwrap();
    assert_eq!(plan.shunts.len(), 1);
    assert!(plan.shunts[0].ends.iter().all(|e| e.1.is_some()), "{:?}", plan.shunts);
    assert!(!plan.notes.iter().any(|n| n.contains("shunt")), "{:?}", plan.notes);
    assert!(jig::pin_map(&b, &plan, &p, "made-up").pretty().contains("\"shunts\""));
}

/// A panel of two boards (KiKit names their nets A-… and B-…, and both have a TP1 and a J1): a
/// section for each board, guide pins in the rails' holes only, and a switch that joins the
/// boards' nets as their cable does.
#[test]
fn a_panel_gets_sections_rail_pins_and_bridges() {
    let tp = |r: &str, x: f64, y: f64, net: usize, name: &str| format!(r#"(footprint "t:TP" (layer "B.Cu") (at {x} {y}) (property "Reference" "{r}" (at 0 0 0) (layer "B.SilkS")) (pad "1" smd circle (at 0 0) (size 1.5 1.5) (layers "B.Cu" "B.Mask") (net {net} "{name}")))"#);
    let hole = |r: &str, x: f64, y: f64, d: f64| format!(r#"(footprint "t:H" (layer "F.Cu") (at {x} {y}) (property "Reference" "{r}" (at 0 0 0) (layer "F.SilkS")) (pad "" np_thru_hole circle (at 0 0) (size {d} {d}) (drill {d}) (layers "*.Cu" "*.Mask")))"#);
    let conn = |x: f64, y: f64, n1: usize, s1: &str, n2: usize, s2: &str| {
        format!(r#"(footprint "t:J" (layer "F.Cu") (at {x} {y}) (property "Reference" "J1" (at 0 0 0) (layer "F.SilkS")) (pad "1" thru_hole circle (at 0 0) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask") (net {n1} "{s1}")) (pad "2" thru_hole circle (at 2.54 0) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask") (net {n2} "{s2}")))"#)
    };
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test") (general (thickness 1.6)) (paper "A4")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A-V_CAN_5V") (net 2 "A-GND") (net 3 "B-V_CAN_5V") (net 4 "B-GND")
  {} {} {} {} {} {} {} {} {} {} {} {}
  (gr_rect (start 0 0) (end 100 80) (layers "Edge.Cuts") (stroke (width 0.1) (type solid))))"#,
        tp("TP1", 20.0, 20.0, 1, "A-V_CAN_5V"),
        tp("TP2", 30.0, 20.0, 2, "A-GND"),
        tp("TP1", 20.0, 60.0, 3, "B-V_CAN_5V"),
        tp("TP2", 30.0, 60.0, 4, "B-GND"),
        conn(60.0, 20.0, 1, "A-V_CAN_5V", 2, "A-GND"),
        conn(60.0, 60.0, 3, "B-V_CAN_5V", 4, "B-GND"),
        // The rails above and below the boards, and the boards' own screw holes.
        hole("PH1", 10.0, 4.0, 3.0),
        hole("PH2", 90.0, 4.0, 3.0),
        hole("PH3", 15.0, 76.0, 3.0),
        hole("H1", 15.0, 30.0, 3.0),
        hole("H2", 70.0, 50.0, 3.0),
        tp("TP9", 80.0, 22.0, 1, "A-V_CAN_5V"),
    );
    let (b, _) = kicad::parse(&text).unwrap();
    let p = JigParams { pin: 2.9, bridges: vec!["A-J1=B-J1".into()], ..JigParams::default() };
    let plan = jig::plan(&b, &p).unwrap();
    let prefixes: Vec<&str> = plan.sections.iter().map(|s| s.prefix.as_str()).collect();
    assert_eq!(prefixes, ["A", "B"]);
    // H1 lies beyond the boards' copper too: taken for a rail's hole until the holes are named.
    let mut guides: Vec<&str> = plan.guides.iter().map(|g| g.refdes.as_str()).collect();
    guides.sort();
    assert_eq!(guides, ["H1", "PH1", "PH2", "PH3"], "{:?}", plan.notes);
    let named = jig::plan(&b, &JigParams { guides: vec!["PH1".into(), "PH2".into(), "PH3".into()], ..p.clone() }).unwrap();
    let mut guides: Vec<&str> = named.guides.iter().map(|g| g.refdes.as_str()).collect();
    guides.sort();
    assert_eq!(guides, ["PH1", "PH2", "PH3"], "{:?}", named.notes);
    assert!(jig::plan(&b, &JigParams { guides: vec!["PH7".into()], ..p.clone() }).is_err());
    // The two TP1 are told apart by their board; TP9 is A's only.
    let mut refs: Vec<&str> = plan.points.iter().map(|t| t.refdes.as_str()).collect();
    refs.sort();
    assert_eq!(refs, ["A-TP1", "A-TP2", "B-TP1", "B-TP2", "TP9"]);
    // The supply goes by the switch, and is warned of; the grounds are joined outright.
    assert_eq!(plan.bridges.len(), 1);
    assert_eq!(plan.bridges[0].pairs.len(), 1);
    assert_eq!(plan.bridges[0].common.len(), 1);
    assert!(plan.notes.iter().any(|n| n.contains("SW1 position 1") && n.contains("relay")), "{:?}", plan.notes);
    let map = jig::pin_map(&b, &plan, &p, "panel").pretty();
    assert!(map.contains("\"sections\"") && map.contains("\"board_net\": \"V_CAN_5V\"") && map.contains("\"bridges\""), "{map}");
    // The switch is on the fixture: its one position joins pin 1 (A's supply) and pin 2 (B's);
    // both boards' ground probes are one net of the fixture.
    let (f, _) = kicad::parse(&jig::board_text(&b, &plan, &p, "panel")).unwrap();
    let sw = f.parts.iter().find(|q| q.refdes == "SW1").expect("a switch");
    let net_of = |pin: &str| f.nets[sw.pads.iter().find(|d| d.name == pin).unwrap().net].clone();
    assert_eq!((net_of("1"), net_of("2")), ("A-V_CAN_5V".to_string(), "B-V_CAN_5V".to_string()));
    let probe = |r: &str| f.parts.iter().find(|q| q.refdes == r).unwrap().pads[0].net;
    assert_eq!(probe("A-TP2"), probe("B-TP2"));
    assert_ne!(probe("A-TP1"), probe("B-TP1"));
    // A net no probe reaches cannot be joined.
    let p2 = JigParams { pin: 2.9, bridges: vec!["A-V_CAN_5V=B-NOPE".into()], ..JigParams::default() };
    assert!(jig::plan(&b, &p2).is_err());
}

/// A part is of a component class by the block KiCad writes for it, and by its "Component Class"
/// field alike: a board brought up to its schematic by other means than KiCad has the field alone,
/// and its shunts are shunts all the same.
#[test]
fn a_part_is_of_the_class_its_field_names() {
    use pcbcraft::testpoints::is_shunt;
    let fp = |r: &str, extra: &str| {
        format!(
            r#"  (footprint "Resistor_SMD:R_0603_1608Metric" (layer "F.Cu") (at 10 10) (property "Reference" "{r}") (property "Value" "1R")
    {extra}
    (pad "1" smd rect (at -0.8 0) (size 0.8 0.95) (layers "F.Cu") (net 1 "A"))
    (pad "2" smd rect (at 0.8 0) (size 0.8 0.95) (layers "F.Cu") (net 2 "B")))
"#
        )
    };
    let src = format!(
        "(kicad_pcb (version 20241229) (generator \"test\")\n  (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n  (net 0 \"\") (net 1 \"A\") (net 2 \"B\")\n{}{}{}{})",
        fp("RS1", r#"(property "Component Class" "Shunt")"#),
        fp("RS2", r#"(component_classes (class "Shunt"))"#),
        fp("RS3", r#"(property "Component Class" "Analog, Shunt") (component_classes (class "Shunt"))"#),
        fp("R4", ""),
    );
    let (b, _) = kicad::parse(&src).unwrap();
    let part = |r: &str| b.parts.iter().find(|q| q.refdes == r).unwrap();
    assert!(is_shunt(part("RS1")) && is_shunt(part("RS2")) && is_shunt(part("RS3")) && !is_shunt(part("R4")));
    assert_eq!(part("RS1").classes, vec!["Shunt"]);
    assert_eq!(part("RS3").classes, vec!["Shunt", "Analog"]);
    assert!(part("R4").classes.is_empty());
}

/// A shunt hemmed in by a larger part: its ends get their points where there is room, and the
/// ones too far to measure at the shunt itself are told, with the distance.
#[test]
fn a_point_too_far_from_its_shunt_is_told() {
    let big = |layer: &str, r: &str| format!(
        "  (footprint \"big\" (layer \"{layer}\") (at 20 20) (property \"Reference\" \"{r}\") (property \"Value\" \"x\")\n    (fp_rect (start -5 -5) (end 5 5) (layer \"{}\") (stroke (width 0.05))))\n",
        if layer == "F.Cu" { "F.CrtYd" } else { "B.CrtYd" }
    );
    let src = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "VIN") (net 2 "VOUT")
  (gr_rect (start 0 0) (end 40 40) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "Resistor_SMD:R_0603_1608Metric" (layer "F.Cu") (at 20 20) (property "Reference" "RS1") (property "Value" "1R") (property "Component Class" "Shunt")
    (pad "1" smd rect (at -0.8 0) (size 0.8 0.95) (layers "F.Cu") (net 1 "VIN"))
    (pad "2" smd rect (at 0.8 0) (size 0.8 0.95) (layers "F.Cu") (net 2 "VOUT")))
{}{})"#,
        big("F.Cu", "U1"),
        big("B.Cu", "U2")
    );
    let (b, mut doc) = kicad::parse(&src).unwrap();
    let rep = testpoints::add(&b, &mut doc, &TestPointParams::default());
    assert_eq!(rep.added.len(), 2, "{:?}", rep.added);
    assert_eq!(rep.far.len(), 2, "{:?}", rep.far);
    assert!(rep.far.iter().all(|f| f.1 == "RS1" && f.3 > testpoints::KELVIN), "{:?}", rep.far);
}

#[test]
fn a_module_named_is_taken_wide_by_deep_and_a_tighter_one_is_told() {
    // A panel of 210 x 164 mm with its margin and a strip of 60: no standard size between 6 x 6
    // and 6 x 12 holds it, 6 x 7 would.
    let m = Modules { room: 60.0, ..Modules::default() };
    assert_eq!(m.choose(210.0, 164.0 + 60.0), Some((6, 12)));
    assert_eq!(m.tightest(210.0, 164.0 + 60.0), Some((6, 7)));
    // As written, wide by deep; turned only when it does not go in so.
    let fixed = |w, d| Modules { fixed: Some((w, d)), room: 60.0, ..Modules::default() };
    assert_eq!(fixed(6, 7).choose(210.0, 164.0 + 60.0), Some((6, 7)));
    assert_eq!(fixed(7, 6).choose(210.0, 164.0 + 60.0), Some((6, 7)), "7 wide leaves 215 deep, too little for 224");
    assert_eq!(fixed(7, 6).choose(240.0, 150.0), Some((7, 6)));
}
