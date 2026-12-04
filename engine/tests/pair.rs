// SPDX-License-Identifier: Apache-2.0
//! route --pair: two nets laid side by side at one gap, changing layer together.

use pcbcraft::route::RouteParams;
use pcbcraft::{drc, kicad, pair, tune};

/// Two connectors facing each other, each with the pair's two pads at its rim. `swap` turns the
/// right one's pads over, so that the pair would have to cross; `wall` closes the front in the
/// middle, so that the pair must go round by the back.
fn board(swap: bool, wall: bool) -> String {
    let (rp, rn) = if swap { (10.4, 9.6) } else { (9.6, 10.4) };
    let fp = |r: &str, x: f64, court: (f64, f64), p: f64, n: f64| {
        format!(
            r#"(footprint "conn" (layer "F.Cu") (at {x} 0) (property "Reference" "{r}" (at 0 -1.5) (layer "F.SilkS"))
    (fp_rect (start {} 8) (end {} 12) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
    (pad "1" smd rect (at 0 {p}) (size 1.2 0.3) (layers "F.Cu" "F.Mask") (net 1 "DP"))
    (pad "2" smd rect (at 0 {n}) (size 1.2 0.3) (layers "F.Cu" "F.Mask") (net 2 "DN")))"#,
            court.0, court.1
        )
    };
    let wall = if wall {
        r#"(zone (net 0) (net_name "") (layer "F.Cu") (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25)
    (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints allowed))
    (fill (thermal_gap 0.5) (thermal_bridge_width 0.5))
    (polygon (pts (xy 14 0.5) (xy 16 0.5) (xy 16 19.5) (xy 14 19.5))))"#
    } else {
        ""
    };
    format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "DP") (net 2 "DN")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  {}
  {}
  {wall}
)"#,
        fp("J1", 3.0, (-2.5, 0.8), 9.6, 10.4),
        fp("J2", 27.0, (-0.8, 2.5), rp, rn)
    )
}

fn lay(text: &str) -> (pcbcraft::board::Board, pair::PairReport) {
    let (mut b, _) = kicad::parse(text).unwrap();
    let (p, n) = (b.net_id("DP").unwrap(), b.net_id("DN").unwrap());
    let params = RouteParams { grid: 0.1, ..RouteParams::default() };
    let r = pair::route(&mut b, p, n, (0.2, 0.2, 0.6, 0.3), &[], &params);
    (b, r)
}

#[test]
fn a_pair_is_laid_side_by_side_and_as_long() {
    let (b, r) = lay(&board(false, false));
    assert!(r.ok, "{:?} {:?}", r.why, r.failed);
    let chk = drc::check(&b);
    assert!(chk.clean(), "{:?} {:?}", chk.violations, chk.unconnected);
    let (p, n) = (b.net_id("DP").unwrap(), b.net_id("DN").unwrap());
    let (lp, ln) = (tune::length(&b, p, None), tune::length(&b, n, None));
    assert!((lp - ln).abs() < 0.3, "{lp:.2} and {ln:.2}");
    // Side by side: away from the pads, every piece of the one has a piece of the other at the
    // pair's pitch.
    let pitch = 0.4;
    for t in b.tracks.iter().filter(|t| t.net == p && t.a.dist(t.b) > 1.0) {
        let m = (t.a + t.b) * 0.5;
        if m.x < 6.0 || m.x > 24.0 {
            continue;
        }
        let d = b.tracks.iter().filter(|o| o.net == n).map(|o| pcbcraft::geom::dist_pt_seg(m, o.a, o.b)).fold(f64::INFINITY, f64::min);
        assert!((d - pitch).abs() < 0.05, "{:?}: the other track is {d:.3} mm away", (t.a, t.b));
    }
}

#[test]
fn a_pair_changes_layer_through_a_pair_of_vias() {
    let (b, r) = lay(&board(false, true));
    assert!(r.ok, "{:?} {:?}", r.why, r.failed);
    let chk = drc::check(&b);
    assert!(chk.clean(), "{:?} {:?}", chk.violations, chk.unconnected);
    let (p, n) = (b.net_id("DP").unwrap(), b.net_id("DN").unwrap());
    let vias = |net: usize| b.vias.iter().filter(|v| v.net == net).count();
    assert!(vias(p) >= 2 && vias(p) == vias(n), "vias {} and {}", vias(p), vias(n));
    assert!(b.tracks.iter().any(|t| t.net == p && t.layer == 1) && b.tracks.iter().any(|t| t.net == n && t.layer == 1));
}

#[test]
fn a_pair_that_would_cross_is_refused() {
    let (b, r) = lay(&board(true, false));
    assert!(!r.ok);
    assert!(r.why.as_deref().unwrap_or("").contains("cross"), "{:?}", r.why);
    assert!(b.tracks.is_empty(), "nothing laid");
}
