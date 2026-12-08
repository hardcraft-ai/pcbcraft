// SPDX-License-Identifier: Apache-2.0
//! Sense lines: from a header pin to a shunt's pad, touching no other copper of the net.

use pcbcraft::geom::Pt;
use pcbcraft::route::RouteParams;
use pcbcraft::{drc, kicad, sense};

/// A shunt R1 between VIN (from J2) and VOUT (to J3), its supply tracks 1 mm wide coming into
/// its pads from `side`; a sense header J1 below, its pin 1 joined to VIN's track by a thin run.
fn board(side: &str) -> pcbcraft::board::Board {
    let (vin, vout) = match side {
        // From the outer ends, along the shunt.
        "ends" => ("(segment (start 5 12) (end 18.8 12) (width 1) (layer \"F.Cu\") (net 1))", "(segment (start 21.2 12) (end 35 12) (width 1) (layer \"F.Cu\") (net 2))"),
        // From below, the side the header is on.
        _ => (
            "(segment (start 5 12) (end 10 16) (width 1) (layer \"F.Cu\") (net 1)) (segment (start 10 16) (end 18.8 16) (width 1) (layer \"F.Cu\") (net 1)) (segment (start 18.8 16) (end 18.8 12) (width 1) (layer \"F.Cu\") (net 1))",
            "(segment (start 21.2 12) (end 21.2 16) (width 1) (layer \"F.Cu\") (net 2)) (segment (start 21.2 16) (end 35 16) (width 1) (layer \"F.Cu\") (net 2)) (segment (start 35 16) (end 35 12) (width 1) (layer \"F.Cu\") (net 2))",
        ),
    };
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "VIN") (net 2 "VOUT")
  (gr_rect (start 0 0) (end 40 30) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "R_2512" (layer "F.Cu") (at 20 12) (property "Reference" "R1" (at 0 -2.5 0) (layer "F.SilkS"))
    (pad "1" smd rect (at -1.2 0) (size 1.0 1.4) (layers "F.Cu" "F.Mask") (net 1 "VIN"))
    (pad "2" smd rect (at 1.2 0) (size 1.0 1.4) (layers "F.Cu" "F.Mask") (net 2 "VOUT")))
  (footprint "Conn" (layer "F.Cu") (at 5 12) (property "Reference" "J2" (at 0 -3 0) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu" "F.Mask") (net 1 "VIN")))
  (footprint "Load" (layer "F.Cu") (at 35 12) (property "Reference" "J3" (at 0 -3 0) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu" "F.Mask") (net 2 "VOUT")))
  (footprint "Header" (layer "F.Cu") (at 18.73 24) (property "Reference" "J1" (at 0 -2.5 0) (layer "F.SilkS"))
    (pad "1" thru_hole rect (at 0 0) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask") (net 1 "VIN"))
    (pad "2" thru_hole oval (at 2.54 0) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask") (net 2 "VOUT")))
  {vin} {vout}
  (segment (start 18.73 24) (end 3 24) (width 0.25) (layer "F.Cu") (net 1)) (segment (start 3 24) (end 3 12) (width 0.25) (layer "F.Cu") (net 1)))"#
    );
    kicad::parse(&text).unwrap().0
}

fn ask(from: &str, to: &str) -> sense::Ask {
    sense::Ask { from: from.into(), to: to.into() }
}

/// The line keeps the net's clearance from every other copper of its net, outside the two pads.
fn apart_from_own(b: &pcbcraft::board::Board, net: &str) -> f64 {
    let n = b.net_id(net).unwrap();
    let line: Vec<_> = b.tracks.iter().filter(|t| t.net == n && t.locked).collect();
    let rest: Vec<_> = b.tracks.iter().filter(|t| t.net == n && !t.locked).collect();
    let mut least = f64::INFINITY;
    for l in &line {
        for r in &rest {
            if l.layer != r.layer {
                continue;
            }
            let d = pcbcraft::geom::dist_seg_seg(l.a, l.b, r.a, r.b) - (l.width + r.width) / 2.0;
            // Inside the shunt's pad they meet, as they must.
            let pad = sense::pad(b, if net == "VIN" { "R1.1" } else { "R1.2" }).unwrap();
            if pad.shape.sdf(l.a) > 0.0 && pad.shape.sdf(l.b) > 0.0 {
                least = least.min(d);
            }
        }
    }
    least
}

#[test]
fn a_sense_line_comes_into_the_pad_away_from_the_current() {
    for side in ["ends", "below"] {
        let mut b = board(side);
        let p = RouteParams::default();
        for (f, t) in [("J1.1", "R1.1"), ("J1.2", "R1.2")] {
            let l = sense::lay(&mut b, &ask(f, t), &[], None, &p);
            assert!(l.why.is_none(), "{side} {f}: {:?}", l.why);
            if f == "J1.1" {
                assert_eq!(l.taken, 2, "{side}: the run from J1.1 to VIN's track goes");
            }
        }
        let rep = drc::check(&b);
        assert!(rep.unconnected.is_empty(), "{side}: {:?}", rep.unconnected);
        assert_eq!(rep.count("clearance"), 0, "{side}: {:?}", rep.violations);
        assert_eq!(rep.count("dangling"), 0, "{side}: {:?}", rep.violations);
        for net in ["VIN", "VOUT"] {
            let d = apart_from_own(&b, net);
            assert!(d >= b.class_of(b.net_id(net).unwrap()).clearance - 1e-6, "{side} {net}: the line comes {d:.3} mm near the net's own copper");
        }
        // The line ends in the pad's half away from where the supply comes in.
        let n = b.net_id("VIN").unwrap();
        let r11 = sense::pad(&b, "R1.1").unwrap();
        let end = b.tracks.iter().filter(|t| t.net == n && t.locked).flat_map(|t| [t.a, t.b]).find(|q| r11.shape.sdf(*q) < 0.0).expect("the line ends in R1.1");
        assert!(end.dist(Pt::new(18.8, 12.0)) > 0.2, "{side}: {end:?}");
        if side == "ends" {
            assert!(end.x > 18.8, "ends: the supply comes from the outer end, the line in at the inner half: {end:?}");
        }
    }
}

#[test]
fn a_line_is_laid_once_and_only_between_pads_of_one_net() {
    let mut b = board("ends");
    let p = RouteParams::default();
    let l = sense::lay(&mut b, &ask("J1.1", "R1.2"), &[], None, &p);
    assert!(l.why.as_deref().is_some_and(|w| w.contains("one net")), "{:?}", l.why);
    assert!(sense::lay(&mut b, &ask("J1.1", "R1.1"), &[], None, &p).why.is_none());
    let again = sense::lay(&mut b, &ask("J1.1", "R1.1"), &[], None, &p);
    assert!(again.why.as_deref().is_some_and(|w| w.contains("locked")), "{:?}", again.why);
    assert!(sense::parse(&["J1.1-R1.1".to_string()]).is_err());
    assert_eq!(sense::parse(&["J1.1:R1.1,J1.2:R1.2".to_string()]).unwrap().len(), 2);
}
