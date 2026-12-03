// SPDX-License-Identifier: Apache-2.0
//! route --link: what joins up a net is added to its own copper, and nothing else is touched.

use pcbcraft::route::RouteParams;
use pcbcraft::{changes, drc, kicad, rework};

const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "pad" (layer "F.Cu") (at 3 5) (property "Reference" "P1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 27 5) (property "Reference" "P2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 3 15) (property "Reference" "P3" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (footprint "pad" (layer "F.Cu") (at 27 15) (property "Reference" "P4" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (segment (start 3 5) (end 15 5) (width 0.25) (layer "F.Cu") (net 1) (uuid "a1"))
  (segment (start 3 15) (end 27 15) (width 0.25) (layer "F.Cu") (net 2) (uuid "b1"))
)"#;

#[test]
fn a_half_laid_net_is_finished_on_its_own_copper() {
    let (before, _) = kicad::parse(BOARD).unwrap();
    let mut b = before.clone();
    let a = b.net_id("A").unwrap();
    let p = RouteParams { grid: 0.25, ..RouteParams::default() };
    let (rep, _) = rework::link(&mut b, &[a], &[], &p, &mut |_, _| true);
    assert_eq!(rep.nets[0].1, 1, "one link open before");
    assert_eq!(rep.nets[0].2, 0, "joined: {rep:?}");
    assert!(drc::check(&b).clean(), "{:?}", drc::check(&b).violations);
    let c = changes::between(&before, &b);
    assert_eq!(c.nets.len(), 1, "only A changed: {:?}", c.lines());
    let n = &c.nets[0];
    assert_eq!((n.name.as_str(), n.kept, n.removed), ("A", 1, 0), "its own track stays");
    // Built on, not laid a second time: about the 12 mm still missing, not the whole 24.
    let added: f64 = n.after.length - n.before.length;
    assert!(added < 16.0, "added {added:.1} mm");
}

#[test]
fn a_whole_net_is_left_as_it_is() {
    let (before, _) = kicad::parse(BOARD).unwrap();
    let mut b = before.clone();
    let nb = b.net_id("B").unwrap();
    let (rep, router) = rework::link(&mut b, &[nb], &[], &RouteParams::default(), &mut |_, _| true);
    assert!(router.is_none());
    assert_eq!(rep.nets[0].1, 0);
    assert!(changes::between(&before, &b).is_empty());
}
