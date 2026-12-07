// SPDX-License-Identifier: Apache-2.0
//! Tracks widened where they lie, towards their class's width.

use pcbcraft::board::{Board, NetClass};
use pcbcraft::widen::{self, Params};
use pcbcraft::{drc, kicad};

/// A fine-pitch part's three pads in a row, 0.25 mm across at 0.5 mm, the middle one on net A
/// with a track at 0.2 mm to a large pad 12 mm away; its neighbours on B and C. `rest` is what
/// else is on the board. A is of a class 0.6 mm wide.
fn board(rest: &str) -> Board {
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B") (net 3 "C")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "qfn" (layer "F.Cu") (at 5 10) (property "Reference" "U1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 -0.5) (size 0.9 0.25) (layers "F.Cu" "F.Mask") (net 2 "B"))
    (pad "2" smd rect (at 0 0) (size 0.9 0.25) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "3" smd rect (at 0 0.5) (size 0.9 0.25) (layers "F.Cu" "F.Mask") (net 3 "C")))
  (footprint "pad" (layer "F.Cu") (at 17 10) (property "Reference" "P1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (segment (start 5 10) (end 17 10) (width 0.2) (layer "F.Cu") (net 1) (uuid "a1"))
{rest})"#
    );
    let mut b = kicad::parse(&text).unwrap().0;
    b.rules.clearance = 0.15;
    b.rules.track_width = 0.2;
    b.classes = vec![NetClass { name: "Supply".into(), clearance: 0.15, track_width: 0.6, via_dia: 0.5, via_drill: 0.3 }];
    b.net_class = vec![0; b.nets.len()];
    b.net_class[1] = 1;
    b
}

fn length(b: &Board) -> f64 {
    b.tracks.iter().map(|t| t.a.dist(t.b)).sum()
}

/// The run comes to the class's width, and only the piece by the small pad stays as wide as the
/// pad: one neck. Nothing is moved, and the board checks as it did.
#[test]
fn the_run_is_widened_and_the_piece_by_the_small_pad_is_a_neck() {
    let mut b = board("");
    assert_eq!(widen::necks(&b).stretches, 1);
    assert!((widen::necks(&b).narrow_mm - 12.0).abs() < 1e-6);
    let rep = widen::widen(&mut b, &[1], &Params::default());
    assert_eq!(rep.nets, 1);
    assert!((length(&b) - 12.0).abs() < 1e-6, "{}", length(&b));
    assert!((rep.full_mm + rep.wider_mm + rep.kept_mm - 12.0).abs() < 1e-6, "{rep:?}");
    assert!(rep.full_mm >= 10.0, "{rep:?}");
    // By the pad no wider than the pad, and that piece no longer than the piece asked.
    let at_pad = b.tracks.iter().find(|t| t.a.dist(pcbcraft::geom::Pt::new(5.0, 10.0)) < 1e-6).unwrap();
    assert!(at_pad.width <= 0.25 + 1e-9 && at_pad.a.dist(at_pad.b) <= 1.0 + 1e-6, "{at_pad:?}");
    assert!(b.tracks.iter().any(|t| (t.width - 0.6).abs() < 1e-9 && (t.b.x - 17.0).abs() < 1e-6));
    let n = widen::necks(&b);
    assert_eq!(n.stretches, 1, "{n:?}");
    assert!(n.narrow_mm < 2.1, "{n:?}");
    let r = drc::check(&b);
    assert!(r.clean(), "{:?} {:?}", r.violations, r.unconnected);
    // A second time there is nothing more to do.
    let again = widen::widen(&mut b, &[1], &Params::default());
    assert_eq!(again.nets, 0, "{again:?}");
}

/// Two runs side by side share the room between them, and a locked track stays as it is.
#[test]
fn runs_side_by_side_share_the_room_and_locked_copper_stays() {
    let rest = r#"  (footprint "dot" (layer "F.Cu") (at 8 13) (property "Reference" "P2" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.3 0.3) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (footprint "dot" (layer "F.Cu") (at 20 13) (property "Reference" "P3" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.3 0.3) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (footprint "dot" (layer "F.Cu") (at 8 13.5) (property "Reference" "P4" (at 0 2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.3 0.3) (layers "F.Cu" "F.Mask") (net 3 "C")))
  (footprint "dot" (layer "F.Cu") (at 20 13.5) (property "Reference" "P5" (at 0 2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.3 0.3) (layers "F.Cu" "F.Mask") (net 3 "C")))
  (segment (start 8 13) (end 20 13) (width 0.2) (layer "F.Cu") (net 2) (uuid "b1"))
  (segment (start 8 13.5) (end 20 13.5) (width 0.2) (layer "F.Cu") (net 3) (uuid "c1"))
  (segment (start 17 10) (end 17 4) (width 0.2) (layer "F.Cu") (net 1) (locked yes) (uuid "held"))"#;
    let mut b = board(rest);
    b.net_class[2] = 1;
    b.net_class[3] = 1;
    assert_eq!(drc::check(&b).count("clearance"), 0, "{:?}", drc::check(&b).violations);
    let all: Vec<usize> = (1..b.nets.len()).collect();
    widen::widen(&mut b, &all, &Params::default());
    let r = drc::check(&b);
    assert_eq!(r.count("clearance"), 0, "{:?}", r.violations);
    // In the middle of the two runs, 0.5 mm apart with 0.15 mm to keep: 0.35 mm each.
    let mid = |y: f64| b.tracks.iter().find(|t| (t.a.y - y).abs() < 1e-6 && (t.b.y - y).abs() < 1e-6 && t.a.x.min(t.b.x) <= 14.0 && t.a.x.max(t.b.x) >= 14.0).unwrap().width;
    assert!((mid(13.0) - 0.35).abs() < 1e-6 && (mid(13.5) - 0.35).abs() < 1e-6, "{} {}", mid(13.0), mid(13.5));
    assert!(b.tracks.iter().any(|t| t.locked && (t.width - 0.2).abs() < 1e-9));
}
