// SPDX-License-Identifier: Apache-2.0
//! Pads of custom shape: the copper drawn onto the pad is the pad's.

use pcbcraft::route::{self, RouteParams};
use pcbcraft::{drc, kicad};

/// A solder jumper at (15, 10) turned by `rot`: two pads whose anchor is a low bar and whose
/// copper is drawn onto it, a rounded half 1.0 wide and 1.5 high. `rest` is what else is on
/// the board.
fn board(rot: f64, rest: &str) -> pcbcraft::board::Board {
    let half = |x: f64, n: usize, net: &str| {
        format!(
            r#"(pad "{n}" smd custom (at {x} 0 {rot}) (size 1 0.5) (layers "F.Cu" "F.Mask") (net {n} "{net}")
      (options (clearance outline) (anchor rect))
      (primitives
        (gr_circle (center 0 0.25) (end 0.5 0.25) (width 0) (fill yes))
        (gr_circle (center 0 -0.25) (end 0.5 -0.25) (width 0) (fill yes))
        (gr_poly (pts (xy -0.5 0.25) (xy 0.5 0.25) (xy 0.5 -0.25) (xy -0.5 -0.25)) (width 0) (fill yes))))"#
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B") (net 3 "C")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "jumper" (layer "F.Cu") (at 15 10 {rot}) (property "Reference" "JP1" (at 0 -2) (layer "F.SilkS"))
    {}
    {})
{rest})"#,
        half(-0.65, 1, "A"),
        half(0.65, 2, "B")
    );
    let mut b = kicad::parse(&text).unwrap().0;
    b.rules.clearance = 0.15;
    b
}

/// The drawn copper is read: the pad is as large as what is drawn, whichever way the part is
/// turned, and it asks for no link of its own.
#[test]
fn the_drawn_copper_of_a_custom_pad_is_read() {
    for (rot, w, h) in [(0.0, 2.3, 1.5), (90.0, 1.5, 2.3), (180.0, 2.3, 1.5)] {
        let b = board(rot, "");
        let mut bx = pcbcraft::geom::Aabb::empty();
        for p in b.abs_pads() {
            for q in pcbcraft::silk::corners(&p.shape) {
                bx.add(q);
            }
        }
        assert!((bx.w() - w).abs() < 0.02 && (bx.h() - h).abs() < 0.02, "at {rot}: {} x {}", bx.w(), bx.h());
        assert!((bx.center().x - 15.0).abs() < 0.02 && (bx.center().y - 10.0).abs() < 0.02, "at {rot}: {:?}", bx.center());
        let r = drc::check(&b);
        assert!(r.unconnected.is_empty(), "at {rot}: {:?}", r.unconnected);
        assert_eq!(r.count("clearance"), 0, "at {rot}: {:?}", r.violations);
    }
}

/// A track of another net over the rounded end, clear of the anchor, is an error of clearance.
#[test]
fn a_track_over_the_drawn_copper_is_a_clearance_error() {
    for rot in [0.0, 180.0] {
        let over = r#"  (segment (start 5 10.6) (end 25 10.6) (width 0.2) (layer "F.Cu") (net 3) (uuid "over"))"#;
        let r = drc::check(&board(rot, over));
        assert!(r.count("clearance") >= 1, "at {rot}: {:?}", r.violations);
        assert!(r.violations.iter().any(|v| v.what.contains("JP1")), "at {rot}: {:?}", r.violations);
        let clear = r#"  (segment (start 5 11.2) (end 25 11.2) (width 0.2) (layer "F.Cu") (net 3) (uuid "clear"))"#;
        assert_eq!(drc::check(&board(rot, clear)).count("clearance"), 0, "at {rot}");
    }
}

/// The router takes a net past the jumper, not across its rounded ends: the straight way from
/// one point to the other is clear of the anchors but not of what is drawn onto them.
#[test]
fn routing_goes_round_the_drawn_copper() {
    let ends = r#"  (footprint "tp" (layer "F.Cu") (at 12 10.55) (property "Reference" "TP1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd circle (at 0 0) (size 0.4 0.4) (layers "F.Cu" "F.Mask") (net 3 "C")))
  (footprint "tp" (layer "F.Cu") (at 18 10.55) (property "Reference" "TP2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd circle (at 0 0) (size 0.4 0.4) (layers "F.Cu" "F.Mask") (net 3 "C")))"#;
    let mut b = board(0.0, ends);
    route::route(&mut b, &RouteParams::default(), &mut |_, _| true);
    let r = drc::check(&b);
    assert!(r.unconnected.is_empty(), "{:?}", r.unconnected);
    assert_eq!(r.count("clearance"), 0, "{:?}", r.violations);
    assert!(!b.tracks.is_empty());
    // The drawn copper is the pad: no track is laid from the one to the other.
    assert!(b.tracks.iter().all(|t| t.net == 3), "{:?}", b.tracks.iter().map(|t| (t.net, t.a, t.b)).collect::<Vec<_>>());
    // No track on the front passes over the jumper's box, 2.3 wide and 1.5 high.
    for t in b.tracks.iter().filter(|t| t.layer == 0) {
        for k in 0..=20 {
            let f = k as f64 / 20.0;
            let (x, y) = (t.a.x + (t.b.x - t.a.x) * f, t.a.y + (t.b.y - t.a.y) * f);
            assert!((x - 15.0).abs() > 1.15 || (y - 10.0).abs() > 0.75, "a track over the jumper at {x:.2} {y:.2}");
        }
    }
}
