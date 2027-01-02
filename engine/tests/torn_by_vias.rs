// SPDX-License-Identifier: Apache-2.0
//! The vias of a run do not cut a plane of another net apart, where there is another way.

use pcbcraft::board::{Board, Via};
use pcbcraft::geom::Pt;
use pcbcraft::{drc, kicad, link, route::RouteParams, torn};

/// A plane of VCC with a neck in its middle, two pins of it on either side, and SIG with pads on
/// both faces beside the neck.
fn board() -> Board {
    let pin = |r: &str, x: f64, y: f64, net: &str| {
        format!(
            r#"(footprint "tp" (layer "F.Cu") (at {x} {y}) (property "Reference" "{r}" (at 0 -2) (layer "F.SilkS"))
    (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask") (net {net})))"#
        )
    };
    let smd = |r: &str, x: f64, y: f64, l: &str| {
        format!(
            r#"(footprint "pad" (layer "{l}.Cu") (at {x} {y}) (property "Reference" "{r}" (at 0 -2) (layer "{l}.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.6 0.6) (layers "{l}.Cu" "{l}.Mask") (net 2 "SIG")))"#
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" power) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "VCC") (net 2 "SIG")
  {} {} {} {}
  (gr_rect (start 0 0) (end 40 20) (layer "Edge.Cuts") (stroke (width 0.1)))
  (zone (net 1) (net_name "VCC") (layer "In1.Cu") (uuid "00000000-0000-0000-0000-00000000f580") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes)
    (polygon (pts (xy 1 1) (xy 19 1) (xy 19 9.5) (xy 21 9.5) (xy 21 1) (xy 39 1) (xy 39 19) (xy 21 19) (xy 21 10.5) (xy 19 10.5) (xy 19 19) (xy 1 19)))))"#,
        pin("TP1", 10.0, 10.0, r#"1 "VCC""#),
        pin("TP2", 30.0, 10.0, r#"1 "VCC""#),
        smd("A1", 18.5, 10.0, "F"),
        smd("A2", 21.5, 10.0, "B"),
    );
    kicad::parse(&text).unwrap().0
}

fn via(x: f64, y: f64) -> Via {
    let b = board();
    let c = b.class_of(2);
    Via { pos: Pt::new(x, y), net: 2, dia: c.via_dia, drill: c.via_drill, span: None, locked: false }
}

#[test]
fn a_via_in_the_neck_of_a_plane_tears_it_and_one_beside_it_does_not() {
    let b = board();
    let with = |v: Via| {
        let mut w = b.clone();
        w.vias.push(v);
        torn::tears(&b, &w)
    };
    let t = with(via(20.0, 10.0));
    assert_eq!(t.len(), 1, "{t:?}");
    assert_eq!((t[0].net, t[0].layer, t[0].by.len()), (1, 1, 1));
    assert!(with(via(15.0, 10.0)).is_empty());
    assert!(with(via(20.0, 5.0)).is_empty(), "beside the plane");
}

#[test]
fn the_net_is_laid_again_round_the_neck() {
    let start = board();
    let p = RouteParams::default();
    let ask = link::Ask { nets: vec![2], ..Default::default() };
    let mut b = start.clone();
    let mut done = link::run(&mut b, &ask, &p, &|_| {});
    // As if the router had gone down in the neck.
    b.vias.retain(|v| v.net != 2);
    b.tracks.retain(|t| t.net != 2);
    b.vias.push(via(20.0, 10.0));
    let c = b.class_of(2).track_width;
    for (a, z, layer) in [((18.5, 10.0), (20.0, 10.0), 0), ((20.0, 10.0), (21.5, 10.0), 3)] {
        b.tracks.push(pcbcraft::board::Track { a: Pt::new(a.0, a.1), b: Pt::new(z.0, z.1), width: c, layer, net: 2, locked: false });
    }
    done.check = drc::check(&b);
    assert_eq!(done.check.missing_links(), 0);
    assert!(link::torn_line(&start, &b).is_some());
    let said = std::cell::RefCell::new(Vec::new());
    link::mend(&mut b, &start, &mut done, &ask, &p, 60.0, &|l| said.borrow_mut().push(l));
    assert!(link::torn_line(&start, &b).is_none(), "{:?}", said.borrow());
    assert_eq!((drc::check(&b).missing_links(), drc::check(&b).faults()), (0, 0));
    assert!(said.borrow()[0].contains("VCC on In1.Cu would be cut by the SIG via at (20.00, 10.00)"), "{:?}", said.borrow());
}

/// A strip of GND poured over the plane of VCC from edge to edge leaves it in two: the router,
/// which takes the outline for whole, lays nothing, and the two are joined by a track after.
#[test]
fn pieces_of_a_plane_that_do_not_meet_are_joined_by_a_track() {
    let mut start = board();
    start.nets.push("GND".into());
    let over = |x0: f64, x1: f64| vec![[(x0, 1.0), (x1, 1.0), (x1, 19.0), (x0, 19.0)].map(|(x, y)| Pt::new(x, y)).to_vec()];
    start.zones[0].polys = over(1.0, 39.0);
    start.zones[0].area = 684.0;
    let strip = pcbcraft::board::Zone { net: 3, area: 36.0, polys: over(19.0, 21.0), priority: 1, ..start.zones[0].clone() };
    start.zones.push(strip);
    assert_eq!(drc::check(&start).unconnected.iter().filter(|u| u.0 == 1).count(), 0);
    assert_eq!(torn::loose(&start).get(&1), Some(&1));
    let mut b = start.clone();
    // Nothing of it was asked and no via of a run is to blame: it is left as it came.
    assert!(link::bridge(&mut b, &start, &link::Ask::default(), &RouteParams::default(), 60.0).is_empty());
    let said = link::bridge(&mut b, &start, &link::Ask { nets: vec![1], ..Default::default() }, &RouteParams::default(), 60.0);
    assert!(said.len() == 1 && said[0].contains("joined with"), "{said:?}");
    assert!(torn::loose(&b).is_empty());
    assert!(b.tracks.iter().all(|t| t.net == 1 && !t.locked) && !b.tracks.is_empty());
    assert_eq!(drc::check(&b).faults(), 0);
}

/// A pad that no copper of its net comes to is named, so that another pour is not advised for it.
#[test]
fn a_pad_nothing_comes_to_is_bare() {
    let mut b = board();
    let names = |b: &Board| -> Vec<String> { drc::bare_pads(b, 2).iter().map(|&(q, _)| b.parts[q].refdes.clone()).collect() };
    assert_eq!(names(&b), ["A1", "A2"]);
    b.vias.push(via(21.5, 10.0));
    assert_eq!(names(&b), ["A1"]);
    let track = |x: f64, layer: usize| pcbcraft::board::Track { a: Pt::new(x, 8.0), b: Pt::new(x, 12.0), width: 0.2, layer, net: 2, locked: false };
    b.tracks.push(track(18.5, 3));
    assert_eq!(names(&b), ["A1"], "a track on another layer does not come to it");
    b.tracks.push(track(18.5, 0));
    assert!(names(&b).is_empty(), "one that passes over it does");
}
