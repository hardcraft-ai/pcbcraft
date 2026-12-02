// SPDX-License-Identifier: Apache-2.0
//! A wide class to a narrow pad: the track keeps its width and narrows only into the pad.

use pcbcraft::board::NetClass;
use pcbcraft::route::{self, RouteParams};
use pcbcraft::{drc, kicad};

/// A chip with a row of 0.25 mm pads at 0.5 mm, the middle one RF, and an antenna pad 10 mm
/// away. The RF class asks for 0.4 mm.
fn board() -> pcbcraft::board::Board {
    let pins: String = (0..5)
        .map(|i| {
            let net = if i == 2 { 1 } else { 2 + i };
            format!(r#"(pad "{}" smd rect (at {} 0) (size 0.25 0.8) (layers "F.Cu" "F.Mask") (net {net} "N{net}"))"#, i + 1, -1.0 + 0.5 * i as f64)
        })
        .collect();
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "N1") (net 2 "N2") (net 3 "N3") (net 5 "N5") (net 6 "N6")
  (footprint "chip" (layer "F.Cu") (at 5 10) (property "Reference" "U1" (at 0 -2) (layer "F.SilkS")) {pins})
  (footprint "ant" (layer "F.Cu") (at 15 10) (property "Reference" "AE1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1.5 1.5) (layers "F.Cu" "F.Mask") (net 1 "N1")))
  (gr_rect (start 0 0) (end 20 20) (layer "Edge.Cuts") (stroke (width 0.1))))"#
    );
    let mut b = kicad::parse(&text).unwrap().0;
    b.rules.track_width = 0.1;
    b.rules.clearance = 0.1;
    b.classes.push(NetClass { name: "RF".into(), clearance: 0.1, track_width: 0.4, via_dia: 0.6, via_drill: 0.3 });
    b.net_class = vec![0; b.nets.len()];
    b.net_class[1] = 1;
    b
}

fn widths(b: &pcbcraft::board::Board) -> Vec<f64> {
    let mut w: Vec<f64> = b.tracks.iter().filter(|t| t.net == 1).map(|t| t.width).collect();
    w.sort_by(f64::total_cmp);
    w
}

#[test]
fn the_track_narrows_only_into_the_pad() {
    let mut b = board();
    let r = route::route(&mut b, &RouteParams::default(), &mut |_, _| true);
    let check = drc::check(&b);
    assert_eq!(check.missing_links(), 0, "open: {:?}", check.unconnected);
    assert_eq!(check.count("clearance"), 0, "{:?}", check.violations);
    let w = widths(&b);
    // One short stub as wide as the pad into U1.3, from its middle to just off its end;
    // everything else at the class width.
    assert_eq!(w.iter().filter(|&&x| x < 0.4).count(), 1, "{w:?}");
    let narrow = b.tracks.iter().find(|t| t.net == 1 && t.width < 0.4).unwrap();
    assert!(narrow.a.dist(narrow.b) < 0.6 && (narrow.width - 0.25).abs() < 1e-9, "{narrow:?}");
    let wide: f64 = b.tracks.iter().filter(|t| t.net == 1 && t.width >= 0.4).map(|t| t.a.dist(t.b)).sum();
    assert!(wide > 8.0, "{wide:.2} mm wide");
    assert!(r.warnings.iter().any(|m| m.contains("narrows") && m.contains("U1.3")), "{:?}", r.warnings);

    // Without the neck, as before: the wide track runs onto the narrow pad.
    let mut b = board();
    route::route(&mut b, &RouteParams { neck: false, ..RouteParams::default() }, &mut |_, _| true);
    assert!(widths(&b).iter().all(|&x| x >= 0.4), "{:?}", widths(&b));
}
