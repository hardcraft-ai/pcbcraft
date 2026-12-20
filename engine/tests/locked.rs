// SPDX-License-Identifier: Apache-2.0
//! Copper laid by hand and locked: an RF line that routing and placing never touch.

use pcbcraft::place::{self, PlaceParams};
use pcbcraft::route::{self, RouteParams};
use pcbcraft::{drc, kicad, rework};

/// A line on the front between two pads, locked, and a signal whose pads stand on both sides of
/// it: the signal must go round or under the line, never through it. A loose capacitor waits in
/// a corner.
fn board() -> (pcbcraft::board::Board, kicad::Doc) {
    let pad = |r: &str, x: f64, y: f64, net: usize, name: &str, locked: bool| {
        format!(
            r#"(footprint "pad" (layer "F.Cu") {}(at {x} {y}) (property "Reference" "{r}" (at 0 -1.5) (layer "F.SilkS"))
              (fp_rect (start -0.8 -0.8) (end 0.8 0.8) (layer "F.CrtYd") (stroke (width 0.05)))
              (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net {net} "{name}")))"#,
            if locked { "(locked yes) " } else { "" }
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "RF_ANT") (net 2 "SIG") (net 3 "GND")
  {} {} {} {}
  (footprint "C_0402" (layer "F.Cu") (at 3 3) (property "Reference" "C1" (at 0 -1) (layer "F.SilkS"))
    (fp_rect (start -0.9 -0.45) (end 0.9 0.45) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu" "F.Mask") (net 2 "SIG"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu" "F.Mask") (net 3 "GND")))
  (footprint "pad" (layer "F.Cu") (locked yes) (at 27 17) (property "Reference" "TP1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 3 "GND")))
  (segment (start 5 10) (end 25 10) (width 0.4) (locked yes) (layer "F.Cu") (net 1))
  (gr_rect (start 0 0) (end 30 20) (layer "Edge.Cuts") (stroke (width 0.1))))"#,
        pad("U1", 5.0, 10.0, 1, "RF_ANT", false),
        pad("J1", 25.0, 10.0, 1, "RF_ANT", true),
        pad("TP2", 15.0, 4.0, 2, "SIG", true),
        pad("TP3", 15.0, 16.0, 2, "SIG", true),
    );
    kicad::parse(&text).unwrap()
}

fn line(b: &pcbcraft::board::Board) -> Vec<(f64, f64, f64, f64, usize, bool)> {
    b.tracks.iter().filter(|t| t.net == 1).map(|t| (t.a.x, t.a.y, t.b.x, t.b.y, t.layer, t.locked)).collect()
}

#[test]
fn locked_copper_is_read_and_written() {
    let (b, doc) = board();
    assert_eq!(line(&b), vec![(5.0, 10.0, 25.0, 10.0, 0, true)]);
    let text = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
    let back = kicad::parse(&text).unwrap().0;
    assert_eq!(line(&back), line(&b));
}

#[test]
fn routing_goes_round_the_locked_line() {
    let (mut b, _) = board();
    let before = line(&b);
    route::route(&mut b, &RouteParams::default(), &mut |_, _| true);
    assert_eq!(line(&b), before, "the line is as it was");
    assert_eq!(b.vias.iter().filter(|v| v.net == 1).count(), 0);
    let check = drc::check(&b);
    assert_eq!(check.missing_links(), 0, "open: {:?}", check.unconnected);
    assert_eq!(check.count("clearance"), 0, "{:?}", check.violations);

    // Routing again, and routing only what is open, leave it too.
    let again = b.clone();
    route::route(&mut b, &RouteParams::default(), &mut |_, _| true);
    assert_eq!(line(&b), before);
    b.tracks.retain(|t| t.net != 2 || t.locked);
    b.vias.retain(|v| v.net != 2);
    rework::complete(&mut b, &RouteParams::default(), &mut |_, _| true);
    assert_eq!(line(&b), before);
    assert_eq!(drc::check(&b).missing_links(), 0);
    assert!(again.tracks.iter().filter(|t| t.locked).count() == 1);
}

#[test]
fn placing_keeps_parts_off_the_locked_line() {
    let (mut b, _) = board();
    b.drop_copper();
    place::place(&mut b, &PlaceParams::default(), &mut |_, _| true);
    assert_eq!(line(&b), vec![(5.0, 10.0, 25.0, 10.0, 0, true)]);
    let c1 = b.parts.iter().find(|p| p.refdes == "C1").unwrap();
    let mut bb = pcbcraft::geom::Aabb::empty();
    for p in &c1.pads {
        bb.add(c1.to_abs(p.pos));
    }
    let gap = (bb.lo.y - 10.0).max(10.0 - bb.hi.y);
    assert!(gap > 0.45, "C1 at {:?} on the line", c1.pos);
}

#[test]
fn the_line_holds_its_parts() {
    // U1 is not locked in the file, but the locked line ends on its pad.
    let (b, _) = board();
    let i = b.parts.iter().position(|p| p.refdes == "U1").unwrap();
    assert!(b.parts[i].locked);
    assert_eq!(b.held()[i], Some(1));
    let c1 = b.parts.iter().position(|p| p.refdes == "C1").unwrap();
    assert_eq!(b.held()[c1], None);
}

/// A locked line on an inner layer, and a test loop with a pin through the board whose net pulls
/// it onto the line: the loop stands off it, though the line is on neither side.
#[test]
fn a_part_through_the_board_keeps_off_a_locked_inner_line() {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (1 "In1.Cu" signal) (2 "In2.Cu" signal) (31 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "LINE") (net 2 "SIG")
  (footprint "pad" (layer "F.Cu") (locked yes) (at 5 10) (property "Reference" "J1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask") (net 1 "LINE")))
  (footprint "pad" (layer "F.Cu") (locked yes) (at 25 10) (property "Reference" "J2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask") (net 1 "LINE")))
  (footprint "pad" (layer "F.Cu") (locked yes) (at 15 9) (property "Reference" "TP1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 2 "SIG")))
  (footprint "pad" (layer "F.Cu") (locked yes) (at 15 11) (property "Reference" "TP2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 2 "SIG")))
  (footprint "loop" (layer "F.Cu") (at 3 3) (property "Reference" "TP3" (at 0 -2) (layer "F.SilkS"))
    (fp_circle (center 0 0) (end 1.2 0) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask") (net 2 "SIG")))
  (segment (start 5 10) (end 25 10) (width 0.4) (locked yes) (layer "In1.Cu") (net 1))
  (gr_rect (start 0 0) (end 30 20) (layer "Edge.Cuts") (stroke (width 0.1))))"#;
    let (mut b, _) = kicad::parse(text).unwrap();
    place::place(&mut b, &PlaceParams::default(), &mut |_, _| true);
    let chk = drc::check(&b);
    assert_eq!(chk.count("clearance"), 0, "{:?}", chk.violations);
    let tp3 = b.parts.iter().find(|p| p.refdes == "TP3").unwrap();
    assert!((tp3.pos.y - 10.0).abs() > 1.0 + 0.2 + 0.15 - 1e-6, "TP3 at {:?} on the inner line", tp3.pos);
}

#[test]
fn copper_held_for_a_while_is_let_go_and_copper_locked_by_hand_stays() {
    use pcbcraft::board::{Board, Held, Track, Via};
    use pcbcraft::geom::Pt;
    let t = |x: f64, locked: bool| Track { a: Pt::new(x, 0.0), b: Pt::new(x, 5.0), width: 0.2, layer: 0, net: 1, locked };
    let mut b = Board::default();
    b.tracks = vec![t(0.0, false), t(1.0, true), t(2.0, false)];
    b.vias = vec![Via { pos: Pt::new(3.0, 3.0), dia: 0.6, drill: 0.3, net: 1, span: None, locked: false }];
    // Known again on a copy whose tracks lie in another order.
    let mut c = b.clone();
    c.tracks.reverse();
    let held = c.hold(&Held::loose(&b, |t| t.a.x < 1.5, |_| true));
    assert_eq!(c.tracks.iter().filter(|t| t.locked).count(), 2);
    assert!(c.vias[0].locked);
    assert_eq!((held.tracks.len(), held.vias.len()), (1, 1), "only what was loose is held");
    c.release(&held);
    assert_eq!(c.tracks.iter().map(|t| t.locked).collect::<Vec<_>>(), vec![false, true, false], "the one locked by hand stays");
    assert!(!c.vias[0].locked);
}
