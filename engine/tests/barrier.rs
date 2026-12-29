//! The strip under an isolating part stays bare: tracks and vias go round it, the check tells of
//! copper that is there already, and a chip on one circuit is routed under as before.

use pcbcraft::board::{Board, Track};
use pcbcraft::geom::Pt;
use pcbcraft::{barrier, drc, kicad, route};

/// A wide eight-pin transceiver between two grounds. `TX` leaves pad 2 for a resistor on the
/// far side of the strip's end, the short way under the body.
fn board(extra: &str, field: &str, gnd2: &str) -> Board {
    // The same name is the same net.
    let (n2, spare) = if gnd2 == "GND" { (1, "SPARE") } else { (2, gnd2) };
    let text = format!(
        r#"(kicad_pcb (version 20240108) (generator test)
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND") (net 2 "{spare}") (net 3 "TX") (net 4 "CANH")
  (gr_rect (start 0 0) (end 40 30) (layer "Edge.Cuts") (stroke (width 0.05)))
  (footprint "SO" (layer "F.Cu") (at 20 15) (property "Reference" "U1") (property "Value" "ISO1042") {field}
    (fp_rect (start -6.5 -3.2) (end 6.5 3.2) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -5.4 -1.9) (size 1.8 0.6) (layers "F.Cu")) (pad "2" smd rect (at -5.4 -0.6) (size 1.8 0.6) (layers "F.Cu") (net 3 "TX"))
    (pad "3" smd rect (at -5.4 0.6) (size 1.8 0.6) (layers "F.Cu")) (pad "4" smd rect (at -5.4 1.9) (size 1.8 0.6) (layers "F.Cu") (net 1 "GND"))
    (pad "5" smd rect (at 5.4 1.9) (size 1.8 0.6) (layers "F.Cu") (net {n2} "{gnd2}")) (pad "6" smd rect (at 5.4 0.6) (size 1.8 0.6) (layers "F.Cu"))
    (pad "7" smd rect (at 5.4 -0.6) (size 1.8 0.6) (layers "F.Cu") (net 4 "CANH")) (pad "8" smd rect (at 5.4 -1.9) (size 1.8 0.6) (layers "F.Cu")))
  (footprint "R" (layer "F.Cu") (at 19 21) (property "Reference" "R1") (property "Value" "10k")
    (pad "1" smd rect (at 0 0) (size 0.8 0.8) (layers "F.Cu") (net 3 "TX")))
  (zone (net 1) (net_name "GND") (layer "F.Cu") (polygon (pts (xy 1 1) (xy 3 1) (xy 3 3))))
  (zone (net {n2}) (net_name "{gnd2}") (layer "F.Cu") (polygon (pts (xy 37 1) (xy 39 1) (xy 39 3))))
  {extra})"#
    );
    kicad::parse(&text).unwrap().0
}

fn part(refdes: &str, value: &str, a: &str, b: &str) -> String {
    format!(
        r#"(footprint "X" (layer "F.Cu") (at 5 25) (property "Reference" "{refdes}") (property "Value" "{value}")
    (pad "1" smd rect (at -0.8 0) (size 0.8 0.8) (layers "F.Cu") {a}) (pad "2" smd rect (at 0.8 0) (size 0.8 0.8) (layers "F.Cu") {b}))"#
    )
}

const G1: &str = r#"(net 1 "GND")"#;
const G2: &str = r#"(net 2 "GND_CAN")"#;

#[test]
fn two_grounds_make_a_strip_and_one_circuit_none() {
    let s = barrier::strips(&board("", "", "GND_CAN"));
    assert_eq!(s.len(), 1);
    let (lo, hi) = s[0].1.poly.iter().fold((f64::MAX, f64::MIN), |m, p| (m.0.min(p.x), m.1.max(p.x)));
    assert!((lo - 15.5).abs() < 1e-6 && (hi - 24.5).abs() < 1e-6, "from pad to pad: {lo} {hi}");
    // One ground on both sides, or no ground on one: no isolator.
    assert!(barrier::strips(&board("", "", "GND")).is_empty());
    assert!(barrier::strips(&board("", "", "OUT")).is_empty());
    // The analog side of the same ground.
    assert!(barrier::strips(&board("", "", "GNDA")).is_empty());
    // A ground by its name alone, which no zone and no other part knows, is a signal.
    let mut b = board("", "", "GND_EN");
    b.zones.clear();
    assert!(barrier::strips(&b).is_empty());
    // Two grounds that meet are one circuit; a capacitor or a bleeder across does not join them.
    assert!(barrier::strips(&board(&part("R9", "0R", G1, G2), "", "GND_CAN")).is_empty());
    assert!(barrier::strips(&board(&part("FB1", "600R", G1, G2), "", "GND_CAN")).is_empty());
    assert_eq!(barrier::strips(&board(&part("R9", "1M", G1, G2), "", "GND_CAN")).len(), 1);
    assert_eq!(barrier::strips(&board(&part("C9", "1n", G1, G2), "", "GND_CAN")).len(), 1);
}

#[test]
fn the_field_decides() {
    assert!(barrier::strips(&board("", r#"(property "PCBCraft Barrier" "no")"#, "GND_CAN")).is_empty());
    assert_eq!(barrier::strips(&board("", r#"(property "PCBCraft Barrier" "yes")"#, "OUT")).len(), 1);
}

#[test]
fn the_routers_go_round_the_strip() {
    let mut open = board("", r#"(property "PCBCraft Barrier" "no")"#, "GND_CAN");
    route::route(&mut open, &route::RouteParams::default(), &mut |_, _| true);
    open.parts[0].fields.clear();
    assert!(!barrier::crossings(&open).is_empty(), "the short way is under the body, or this shows nothing");

    let mut b = board("", "", "GND_CAN");
    route::route(&mut b, &route::RouteParams::default(), &mut |_, _| true);
    let r = drc::check(&b);
    assert!(r.unconnected.is_empty() && r.faults() == 0, "{:?} {:?}", r.unconnected, r.violations);
    assert!(barrier::crossings(&b).is_empty(), "{:?}", barrier::review(&b));
}

#[test]
fn copper_already_there_is_told_and_no_fault() {
    let mut b = board("", "", "GND_CAN");
    b.tracks.push(Track { a: Pt::new(20.0, 5.0), b: Pt::new(20.0, 25.0), width: 0.2, layer: 1, net: 3, locked: false });
    assert_eq!(drc::check(&b).count("keepout"), 0);
    let told = barrier::review(&b);
    assert!(told.len() == 1 && told[0].contains("TX") && told[0].contains("U1"), "{told:?}");
}
