// SPDX-License-Identifier: Apache-2.0
//! A pad narrower than its net's class track is left through a neck as wide as the pad, in any
//! class: a class-width track does not end on it, and nothing comes too near the pad beside it.

use pcbcraft::board::Board;
use pcbcraft::drc;
use pcbcraft::kicad;
use pcbcraft::route::{self, RouteParams};

/// A part of eight pads 0.35 mm across at 0.5 mm pitch in two rows, each pad joined to a big
/// pad 8 mm away; the only class asks for 0.4 mm tracks with 0.15 mm clearance.
fn board() -> Board {
    let mut pads = String::new();
    let mut far = String::new();
    for i in 0..8 {
        let (x, y) = if i < 4 { (-0.75 + 0.5 * i as f64, 1.3) } else { (0.75 - 0.5 * (i - 4) as f64, -1.3) };
        let n = i + 1;
        pads += &format!(r#"(pad "{n}" smd rect (at {x} {y}) (size 0.35 1.25) (layers "F.Cu" "F.Mask") (net {n} "N{n}"))"#);
        let (fx, fy) = (6.0 + 3.0 * (i % 4) as f64, if i < 4 { 26.0 } else { 4.0 });
        far += &format!(
            r#"(footprint "P" (layer "F.Cu") (at {fx} {fy}) (property "Reference" "J{n}" (at 0 -2) (layer "F.SilkS"))
  (fp_rect (start -1 -1) (end 1 1) (layer "F.CrtYd") (stroke (width 0.05)))
  (pad "1" smd rect (at 0 0) (size 1.5 1.5) (layers "F.Cu" "F.Mask") (net {n} "N{n}")))
"#
        );
    }
    let nets: String = (1..=8).map(|n| format!(r#"(net {n} "N{n}") "#)).collect();
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") {nets}
  (footprint "VSSOP" (layer "F.Cu") (at 15 15) (property "Reference" "U1" (at 0 -3) (layer "F.SilkS"))
    (fp_rect (start -1.5 -2.2) (end 1.5 2.2) (layer "F.CrtYd") (stroke (width 0.05)))
    {pads})
  {far}
  (gr_rect (start 0 0) (end 30 30) (layer "Edge.Cuts") (stroke (width 0.1))))"#
    );
    let mut b = kicad::parse(&text).unwrap().0;
    (b.rules.track_width, b.rules.clearance) = (0.4, 0.15);
    b
}

#[test]
fn a_thin_pad_of_the_default_class_gets_a_neck_and_no_fault() {
    let mut b = board();
    route::route(&mut b, &RouteParams { max_iter: 20, ..RouteParams::default() }, &mut |_, _| true);
    let r = drc::check(&b);
    assert_eq!(r.count("clearance"), 0, "{:?}", r.violations.iter().filter(|v| v.kind == "clearance").collect::<Vec<_>>());
    assert!(r.unconnected.is_empty(), "{:?}", r.unconnected);
    // Every track ending on a U1 pad is no wider than the pad.
    let u1 = b.parts.iter().position(|p| p.refdes == "U1").unwrap();
    let pads: Vec<_> = b.abs_pads().into_iter().filter(|ap| ap.part == u1).collect();
    let mut ends = 0;
    for t in &b.tracks {
        for e in [t.a, t.b] {
            if pads.iter().any(|ap| ap.shape.sdf(e) <= 1e-6) {
                ends += 1;
                assert!(t.width <= 0.35 + 1e-6, "a {} mm track ends on a 0.35 mm pad", t.width);
            }
        }
    }
    assert!(ends >= 8, "every pad left by a track: {ends}");
}

/// A ball 0.36 mm across among eight others at 0.8 mm pitch, its net joined to a pad far off with
/// 0.8 mm tracks; vias of another net that stay (a run that keeps the board) stand in the gaps
/// round it but one. The neck goes out through that gap as the straight stub it was checked as:
/// no bend off the pad brings it nearer a via than the clearance.
fn ball_board(open: usize) -> Board {
    let mut balls = String::new();
    for r in -1..=1i32 {
        for c in -1..=1i32 {
            let (net, name) = if (r, c) == (0, 0) { (1, "A") } else { (3, "G") };
            balls += &format!(r#"(pad "{}{}" smd circle (at {} {}) (size 0.36 0.36) (layers "F.Cu" "F.Mask") (net {net} "{name}"))"#, (b'B' + r as u8) as char, c + 2, c as f64 * 0.8, r as f64 * 0.8);
        }
    }
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B") (net 3 "G")
  (footprint "BGA" (layer "F.Cu") (at 15 15) (property "Reference" "U1" (at 0 -3) (layer "F.SilkS")) {balls})
  (footprint "P" (layer "F.Cu") (at 15 27) (property "Reference" "J1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1.5 1.5) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (gr_rect (start 0 0) (end 30 30) (layer "Edge.Cuts") (stroke (width 0.1))))"#
    );
    let mut b = kicad::parse(&text).unwrap().0;
    (b.rules.track_width, b.rules.clearance) = (0.8, 0.1);
    // Vias of net B in the gaps between the balls round the middle one, all but `open`.
    let gaps = [(0.4, 0.4), (-0.4, 0.4), (0.4, -0.4), (-0.4, -0.4), (0.0, 0.8 + 0.4), (0.8 + 0.4, 0.0), (-0.8 - 0.4, 0.0), (0.0, -0.8 - 0.4)];
    for (i, &(x, y)) in gaps.iter().enumerate() {
        if i != open {
            b.vias.push(pcbcraft::board::Via { pos: pcbcraft::geom::Pt::new(15.0 + x, 15.0 + y), dia: 0.3, drill: 0.15, net: 2, span: None, locked: true });
        }
    }
    b
}

#[test]
fn a_neck_out_of_a_ball_keeps_its_clearance_to_the_vias_round_it() {
    for open in 0..8 {
        let mut b = ball_board(open);
        route::route(&mut b, &RouteParams { max_iter: 20, ..RouteParams::default() }, &mut |_, _| true);
        let r = drc::check(&b);
        let faults: Vec<_> = r.violations.iter().filter(|v| v.kind == "clearance" && (v.nets.0 == 1 || v.nets.1 == 1)).collect();
        assert!(faults.is_empty(), "gap {open} open: {faults:?}");
    }
}

/// A field of `n` × `n` balls 0.36 mm across at 0.8 mm pitch, two supplies in a chequer, each
/// joined to a big pad at one side with 0.8 mm tracks and 0.1 mm clearance, on `layers` layers:
/// every ball is left through a neck, and the wide tracks go on from the necks' ends.
fn supply_field(n: usize, layers: usize, shift: f64) -> Board {
    let mut balls = String::new();
    for i in 0..n {
        for j in 0..n {
            let net = 1 + (i + j) % 2;
            let (x, y) = ((i as f64 - (n - 1) as f64 / 2.0) * 0.8, (j as f64 - (n - 1) as f64 / 2.0) * 0.8);
            balls += &format!(r#"(pad "{}{}" smd circle (at {x:.3} {y:.3}) (size 0.36 0.36) (layers "F.Cu" "F.Mask") (net {net} "S{net}"))"#, (b'A' + i as u8) as char, j + 1);
        }
    }
    let inner: String = (1..layers - 1).map(|l| format!(r#"({l} "In{l}.Cu" signal) "#)).collect();
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) {inner}(31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "S1") (net 2 "S2")
  (footprint "BGA" (layer "F.Cu") (at {cx} 15) (property "Reference" "U1" (at 0 -4) (layer "F.SilkS"))
    (fp_rect (start -2.2 -2.2) (end 2.2 2.2) (layer "F.CrtYd") (stroke (width 0.05)))
    {balls})
  (footprint "P" (layer "F.Cu") (at 4 15) (property "Reference" "J1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu" "F.Mask") (net 1 "S1")))
  (footprint "P" (layer "F.Cu") (at 26 15) (property "Reference" "J2" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu" "F.Mask") (net 2 "S2")))
  (gr_rect (start 0 0) (end 30 30) (layer "Edge.Cuts") (stroke (width 0.1))))"#,
        cx = 15.0 + shift
    );
    let mut b = kicad::parse(&text).unwrap().0;
    (b.rules.track_width, b.rules.clearance) = (0.8, 0.1);
    b
}

/// PCB-462: another net's wide track passed 0.894 mm from a neck's end, where the supply's 0.8 mm
/// track then started (0.9 wanted).
#[test]
fn wide_supply_tracks_from_necks_keep_their_clearance() {
    let mut seen = Vec::new();
    for (n, layers, shift) in [(3, 2, 0.0), (4, 2, 0.0), (4, 2, 0.05), (4, 4, 0.0), (5, 2, 0.03), (5, 4, 0.07)] {
        let mut b = supply_field(n, layers, shift);
        route::route(&mut b, &RouteParams { max_iter: 20, ..RouteParams::default() }, &mut |_, _| true);
        let r = drc::check(&b);
        seen.push((n, layers, shift, r.count("clearance"), r.missing_links()));
    }
    // Before the necks' ends held room for the wide track: a clearance fault in three of them.
    assert!(seen.iter().all(|s| s.3 == 0), "(balls a side, layers, shift, clearance faults, open): {seen:?}");
}
