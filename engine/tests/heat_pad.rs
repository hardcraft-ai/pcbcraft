// SPDX-License-Identifier: Apache-2.0
//! The heat pad of a chip, shut in by the chip's own pins, is joined through a via in it (PCB-136).

use pcbcraft::geom::Pt;
use pcbcraft::route::{self, RouteParams, RouterKind};
use pcbcraft::{drc, kicad};

/// A QFN of 16 pins at 0.5 mm round a pad of `side` mm on ground, every pin a net of its own that
/// goes nowhere, and a ground pad beside it.
fn board(side: f64) -> pcbcraft::board::Board {
    board_with(side, "")
}

/// The same with more pads in the chip's footprint.
fn board_with(side: f64, more: &str) -> pcbcraft::board::Board {
    let mut pins = String::new();
    let mut nets = String::from(r#"(net 0 "") (net 1 "GND")"#);
    for i in 0..16 {
        let along = (i % 4) as f64 * 0.5 - 0.75;
        let (x, y, w, h) = match i / 4 {
            0 => (-1.95, along, 0.8, 0.25),
            1 => (along, 1.95, 0.25, 0.8),
            2 => (1.95, along, 0.8, 0.25),
            _ => (along, -1.95, 0.25, 0.8),
        };
        nets += &format!(r#" (net {} "N{i}")"#, i + 2);
        pins += &format!(r#"(pad "{}" smd rect (at {x} {y}) (size {w} {h}) (layers "F.Cu" "F.Mask" "F.Paste") (net {} "N{i}"))"#, i + 1, i + 2);
    }
    // The corners between the rows are closed by the footprint's own pads on no net.
    for (k, (x, y)) in [(-1.6, -1.6), (1.6, -1.6), (-1.6, 1.6), (1.6, 1.6)].into_iter().enumerate() {
        pins += &format!(r#"(pad "C{k}" smd rect (at {x} {y}) (size 0.6 0.6) (layers "F.Cu" "F.Mask"))"#);
    }
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) {nets}
  (gr_rect (start 0 0) (end 20 14) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "qfn" (layer "F.Cu") (at 7 7) (property "Reference" "U1" (at 0 -3) (layer "F.SilkS")) {pins}
    (pad "17" smd rect (at 0 0) (size {side} {side}) (layers "F.Cu" "F.Mask" "F.Paste") (net 1 "GND")){more})
  (footprint "tp" (layer "F.Cu") (at 16 7) (property "Reference" "TP1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "GND"))))"#
    );
    kicad::parse(&text).unwrap().0
}

fn pad(b: &pcbcraft::board::Board, part: &str, name: &str) -> (usize, usize) {
    let q = b.parts.iter().position(|p| p.refdes == part).unwrap();
    (q, b.parts[q].pads.iter().position(|d| d.name == name).unwrap())
}

#[test]
fn a_heat_pad_is_told_from_the_pins_round_it() {
    let b = board(2.1);
    for (part, name, is) in [("U1", "17", true), ("U1", "1", false), ("U1", "6", false), ("TP1", "1", false)] {
        let (q, d) = pad(&b, part, name);
        assert_eq!(b.heat_pad(q, d), is, "{part}.{name}");
    }
    // As small as a ball: no via stands in it.
    let small = board(0.5);
    let (q, d) = pad(&small, "U1", "17");
    assert!(!small.heat_pad(q, d));
}

#[test]
fn a_header_with_pins_drawn_in_two_pieces_has_no_heat_pad() {
    let mut pins = String::new();
    let mut nets = String::from(r#"(net 0 "")"#);
    for i in 0..12 {
        let (x, y) = ((i / 2) as f64 * 2.54, if i % 2 == 0 { -2.35 } else { 2.35 });
        nets += &format!(r#" (net {} "N{i}")"#, i + 1);
        for _ in 0..2 {
            pins += &format!(r#"(pad "{}" smd rect (at {x} {y}) (size 1 3.3) (layers "F.Cu" "F.Mask") (net {} "N{i}"))"#, i + 1, i + 1);
        }
    }
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) {nets}
  (footprint "header" (layer "F.Cu") (at 7 7) (property "Reference" "J1" (at 0 -5) (layer "F.SilkS")) {pins}))"#
    );
    let b = kicad::parse(&text).unwrap().0;
    assert!((0..b.parts[0].pads.len()).all(|d| !b.heat_pad(0, d)));
}

#[test]
fn a_shut_in_heat_pad_is_joined_through_a_via_in_it() {
    for router in [RouterKind::Grid, RouterKind::Free] {
        let mut b = board(2.1);
        let before = drc::check(&b);
        assert_eq!(before.missing_links(), 1);
        let (q, d) = pad(&b, "U1", "17");
        assert!(!pcbcraft::link::walled_pads(&b, &before, 1).contains(&(q, d)), "it can be left");
        route::route(&mut b, &RouteParams { router, ..Default::default() }, &mut |_, _| true);
        let after = drc::check(&b);
        assert_eq!((after.missing_links(), after.faults()), (0, 0), "{router:?}: {after:?}");
        let heat = b.abs_pads().into_iter().find(|p| (p.part, p.pad) == (q, d)).unwrap();
        let v: Vec<_> = b.vias.iter().filter(|v| heat.shape.sdf(v.pos) <= 0.0).collect();
        assert_eq!(v.len(), 1, "{router:?}: {:?}", b.vias);
        assert!(heat.shape.sdf(v[0].pos) <= -v[0].dia / 2.0 + 1e-6, "wholly inside it");
        assert_eq!(drc::vias_in_pads(&b), 0, "no filled and capped via is asked for");
    }
}

#[test]
fn a_via_keeps_its_distance_from_the_holes_the_footprint_has_in_its_heat_pad() {
    let holes: String = [(-0.7, -0.7), (0.7, -0.7), (-0.7, 0.7), (0.7, 0.7), (0.0, 0.0)].iter().map(|(x, y)| format!(r#"(pad "17" thru_hole circle (at {x} {y}) (size 0.5 0.5) (drill 0.3) (layers "*.Cu") (net 1 "GND"))"#)).collect();
    for router in [RouterKind::Grid, RouterKind::Free] {
        let mut b = board_with(2.1, &holes);
        route::route(&mut b, &RouteParams { router, ..Default::default() }, &mut |_, _| true);
        let after = drc::check(&b);
        assert_eq!((after.missing_links(), after.faults(), after.count("hole_to_hole")), (0, 0, 0), "{router:?}: {after:?}");
    }
}

#[test]
fn a_heat_pad_gets_vias_down_to_the_pour_of_its_net_where_they_clear() {
    let mut b = board(2.4);
    assert!(pcbcraft::heat::lay(&mut b, &RouteParams::default()).is_empty(), "no copper of its net waits below");
    b.zones.push(pcbcraft::board::Zone { net: 1, layers: 2, area: 280.0, polys: vec![[(0.0, 0.0), (20.0, 0.0), (20.0, 14.0), (0.0, 14.0)].map(|(x, y)| Pt::new(x, y)).to_vec()], priority: 0, fills: Vec::new(), gap: 0.0, min_width: 0.25 });
    // A track of another net under one corner of the pad.
    b.tracks.push(pcbcraft::board::Track { a: Pt::new(6.5, 2.0), b: Pt::new(6.5, 6.0), width: 0.2, layer: 1, net: 2, locked: true });
    let faults = drc::check(&b).faults();
    let laid = pcbcraft::heat::lay(&mut b, &RouteParams::default());
    assert_eq!(laid, [("U1.17".to_string(), 3)], "two by two less the one over the track");
    assert_eq!(drc::check(&b).faults(), faults);
    assert!(pcbcraft::heat::lay(&mut b, &RouteParams::default()).is_empty(), "once is enough");
}
