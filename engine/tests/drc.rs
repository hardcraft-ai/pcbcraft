// SPDX-License-Identifier: Apache-2.0
//! The check of copper against copper.

use pcbcraft::{drc, kicad};

/// Two parts on the back, a pad of each closer to the other than the clearance, and a part of
/// its own whose pads stand as close: that spacing is the footprint's.
fn board(gap: f64) -> pcbcraft::board::Board {
    let x2 = 10.0 + 1.0 + gap;
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B") (net 3 "C")
  (footprint "edge" (layer "B.Cu") (at 10 10) (property "Reference" "J1" (at 0 -2) (layer "B.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 2) (layers "B.Cu" "B.Mask") (net 1 "A"))
    (pad "2" smd rect (at -1.05 0) (size 1 2) (layers "B.Cu" "B.Mask") (net 3 "C")))
  (footprint "tp" (layer "B.Cu") (at {x2} 10) (property "Reference" "TP1" (at 0 -2) (layer "B.SilkS"))
    (pad "1" smd circle (at 0 0) (size 1 1) (layers "B.Cu" "B.Mask") (net 2 "B"))))"#
    );
    let mut b = kicad::parse(&text).unwrap().0;
    b.rules.clearance = 0.15;
    b
}

#[test]
fn pads_of_two_parts_keep_the_clearance() {
    let near = drc::check(&board(0.06));
    assert_eq!(near.count("clearance"), 1, "{:?}", near.violations);
    assert!(near.violations[0].what.contains("TP1"), "{}", near.violations[0].what);
    assert_eq!(drc::check(&board(0.2)).count("clearance"), 0);
}

/// A track loose at one end that another track meets part-way is cut there, not taken up whole.
#[test]
fn a_loose_track_is_cut_where_another_meets_it() {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (footprint "tp" (layer "F.Cu") (at 0 0) (property "Reference" "TP1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd circle (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "tp" (layer "F.Cu") (at 10 5) (property "Reference" "TP2" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd circle (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (segment (start 0 0) (end 20 0) (width 0.25) (layer "F.Cu") (net 1) (uuid "s1"))
  (segment (start 10 0) (end 10 5) (width 0.25) (layer "F.Cu") (net 1) (uuid "s2")))"#;
    let mut b = kicad::parse(text).unwrap().0;
    assert_eq!(drc::dangling(&b).len(), 1);
    assert_eq!(drc::drop_dangling(&mut b, &[1]), 1);
    assert_eq!(b.tracks.len(), 2, "both kept");
    let t = &b.tracks[0];
    assert!((t.a.x.max(t.b.x) - 10.0).abs() < 1e-6, "cut at the join: {:?}", t);
    assert!(drc::dangling(&b).is_empty());
    assert!(drc::check(&b).unconnected.is_empty());
}

/// A part put on a routed board: the copper of other nets too near its pads goes, what is far
/// enough or locked stays; and the tidy takes up what then leads nowhere.
#[test]
fn copper_too_near_a_new_pad_is_taken_up() {
    let src = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "TestPoint:TP" (layer "F.Cu") (at 15 10) (property "Reference" "TP1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd circle (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (segment (start 5 10.6) (end 25 10.6) (width 0.2) (layer "F.Cu") (net 2) (uuid "near"))
  (segment (start 5 12) (end 25 12) (width 0.2) (layer "F.Cu") (net 2) (uuid "far"))
  (segment (start 5 9.4) (end 25 9.4) (width 0.2) (layer "F.Cu") (net 2) (locked yes) (uuid "held"))
  (segment (start 5 10.6) (end 25 10.6) (width 0.2) (layer "B.Cu") (net 2) (uuid "under"))
  (segment (start 15 10) (end 15 5) (width 0.2) (layer "F.Cu") (net 1) (uuid "own"))
)"#;
    let (mut b, _) = kicad::parse(src).unwrap();
    assert_eq!(b.tracks.len(), 5);
    let nb = b.net_id("B").unwrap();
    let (t, v, nets) = drc::take_up_near(&mut b, &[0]);
    assert_eq!((t, v, nets), (1, 0, vec![nb]));
    // The near one on the pad's layer is gone; the far one, the locked one, the one on the other
    // layer and the pad's own stay.
    assert_eq!(b.tracks.len(), 4);
    assert!(!b.tracks.iter().any(|x| x.layer == 0 && (x.a.y - 10.6).abs() < 1e-9));
    assert!(b.tracks.iter().any(|x| x.locked));
    // Nothing near any more: a second pass takes nothing.
    assert_eq!(drc::take_up_near(&mut b, &[0]).0, 0);
    // The tidy: the tracks of B all lead nowhere here (no pad of B), and go; the locked one stays.
    let (t, v) = drc::tidy(&mut b, &[nb], 1);
    assert_eq!((t, v), (2, 0));
    assert_eq!(b.tracks.iter().filter(|x| x.net == nb).count(), 1);
}

/// The corners of a net are counted and their places told, the acute ones first.
#[test]
fn the_places_of_the_corners_are_told() {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (segment (start 0 0) (end 10 0) (width 0.25) (layer "F.Cu") (net 1) (uuid "s1"))
  (segment (start 10 0) (end 10 5) (width 0.25) (layer "F.Cu") (net 1) (uuid "s2"))
  (segment (start 10 5) (end 14 1) (width 0.25) (layer "F.Cu") (net 1) (uuid "s3"))
  (segment (start 14 1) (end 20 1) (width 0.25) (layer "F.Cu") (net 1) (uuid "s4")))"#;
    let b = kicad::parse(text).unwrap().0;
    let r = drc::check(&b);
    assert_eq!((r.acute_corners, r.right_corners), (1, 1));
    let at: Vec<(bool, f64, f64)> = r.corners.iter().map(|c| (c.acute, c.at.x, c.at.y)).collect();
    assert_eq!(at, vec![(true, 10.0, 5.0), (false, 10.0, 0.0)]);
    let json = r.to_json(&b).write();
    assert!(json.contains(r#""kind":"acute""#) && json.contains(r#""layer":"F.Cu""#), "{json}");
}

/// A via at the end of a track that leads nowhere else, and a via that joins nothing at all, are
/// told by the check, and the tidy takes them up with the track.
#[test]
fn a_via_that_joins_nothing_is_told_and_taken_up() {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (footprint "tp" (layer "F.Cu") (at 0 0) (property "Reference" "TP1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd circle (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "tp" (layer "F.Cu") (at 10 0) (property "Reference" "TP2" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd circle (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (segment (start 0 0) (end 10 0) (width 0.25) (layer "F.Cu") (net 1) (uuid "s1"))
  (segment (start 5 0) (end 5 4) (width 0.25) (layer "F.Cu") (net 1) (uuid "s2"))
  (via (at 5 4) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1) (uuid "v1"))
  (via (at 2 6) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1) (uuid "v2")))"#;
    let mut b = kicad::parse(text).unwrap().0;
    let r = drc::check(&b);
    assert_eq!(r.count("dangling"), 2, "{:?}", r.violations);
    drc::drop_dangling(&mut b, &[1]);
    assert!(b.vias.is_empty(), "{:?}", b.vias);
    assert_eq!(b.tracks.len(), 1, "the stub to the via goes, the run between the pads stays");
    assert_eq!(drc::check(&b).count("dangling"), 0);
}

/// Two vias of one net in one place are a hole drilled twice, and a via in a pad that what meets it
/// all meets on the pad's layer carries nothing: both as KiCad tells them (holes_co_located,
/// via_dangling), the one a fault, the other a warning.
#[test]
fn a_via_on_a_via_and_a_via_joined_on_one_layer_are_told() {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (footprint "tp" (layer "F.Cu") (at 0 0) (property "Reference" "TP1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd circle (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "tp" (layer "F.Cu") (at 10 0) (property "Reference" "TP2" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd circle (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (segment (start 0 0) (end 10 0) (width 0.25) (layer "F.Cu") (net 1) (uuid "s1"))
  (via (at 0 0) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1) (uuid "v1")))"#;
    let b = kicad::parse(text).unwrap().0;
    let r = drc::check(&b);
    assert_eq!((r.count("hole_to_hole"), r.count("dangling")), (0, 1), "{:?}", r.violations);
    assert!(r.violations.iter().any(|v| v.kind == "dangling" && v.what.contains("one layer only")), "{:?}", r.violations);
    // The same via twice over: a fault.
    let twice = text.replace(r#"(uuid "v1")))"#, r#"(uuid "v1"))
  (via (at 0 0) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1) (uuid "v2")))"#);
    let r = drc::check(&kicad::parse(&twice).unwrap().0);
    assert_eq!(r.count("hole_to_hole"), 1, "{:?}", r.violations);
    assert!(r.violations.iter().any(|v| v.what.contains("one hole on the other")) && r.faults() == 1, "{:?}", r.violations);
}

/// A small via (0.2 mm on a 0.15 mm hole) keeps the clearance of 0.1 mm to a track of another
/// net, but its hole is then 0.125 mm from the track: under a hole clearance of 0.15 mm that is a
/// fault, as KiCad has it, and the router keeps the room.
#[test]
fn a_small_via_keeps_the_hole_clearance_from_other_copper() {
    let at = |gap: f64| {
        let y = 10.0 + 0.1 + 0.05 + gap;
        let text = format!(
            r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (segment (start 5 10) (end 15 10) (width 0.1) (layer "F.Cu") (net 1))
  (via (at 10 {y}) (size 0.2) (drill 0.15) (layers "F.Cu" "B.Cu") (net 2)))"#
        );
        let mut b = kicad::parse(&text).unwrap().0;
        b.rules.clearance = 0.1;
        b.rules.hole_clearance = 0.15;
        b
    };
    let near = drc::check(&at(0.1));
    assert_eq!(near.count("clearance"), 1, "{:?}", near.violations);
    assert!((near.violations[0].required - 0.125).abs() < 1e-6, "{:?}", near.violations[0]);
    assert_eq!(drc::check(&at(0.13)).count("clearance"), 0);
    let b = at(0.1);
    assert!((b.via_gap(1, &b.vias[0]) - 0.125).abs() < 1e-9);
}

/// A board routed with small vias under a hole clearance larger than their ring and the
/// clearance: none of its holes is nearer to other copper than that.
#[test]
fn the_router_keeps_the_hole_clearance_of_small_vias() {
    let text = pcbcraft::synth::board(&pcbcraft::synth::SynthParams { parts: 40, seed: 5, layers: 2, placed: true, ..Default::default() });
    let mut b = kicad::parse(&text).unwrap().0;
    b.rules.clearance = 0.1;
    b.rules.track_width = 0.1;
    b.rules.via_dia = 0.2;
    b.rules.via_drill = 0.15;
    b.rules.hole_clearance = 0.15;
    for c in b.classes.iter_mut() {
        (c.clearance, c.track_width, c.via_dia, c.via_drill) = (0.1, 0.1, 0.2, 0.15);
    }
    b.drop_copper();
    let p = pcbcraft::route::RouteParams::default();
    let _ = pcbcraft::route::route(&mut b, &p, &mut |_, _| true);
    assert!(!b.vias.is_empty(), "the board needs vias for the test to mean anything");
    let rep = drc::check(&b);
    assert_eq!(rep.count("clearance"), 0, "{:?}", rep.violations.iter().filter(|v| v.kind == "clearance").take(3).collect::<Vec<_>>());
}

/// A plated slot (a USB socket's shell tab: pad 1.9 x 2.9 mm on a slot 1.3 x 2.3 mm, the part
/// turned) has a ring of 0.3 mm on every side. The hole clearance counts past that ring, not past
/// the slot's length: a track of another net at the clearance is no fault (#24).
#[test]
fn a_plated_slot_counts_its_ring_from_the_slot_s_width() {
    let at = |gap: f64, hole: f64| {
        let y = 10.0 + 0.95 + 0.15 + gap;
        let text = format!(
            r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND") (net 2 "A")
  (footprint "J" (layer "F.Cu") (at 15 10 90)
    (pad "1" thru_hole oval (at 0 0 270) (size 1.9 2.9) (drill oval 1.3 2.3) (layers "*.Cu" "*.Mask") (net 1 "GND")))
  (segment (start 10 {y}) (end 20 {y}) (width 0.3) (layer "In2.Cu") (net 2)))"#
        );
        let mut b = kicad::parse(&text).unwrap().0;
        b.rules.clearance = 0.15;
        b.rules.hole_clearance = hole;
        b
    };
    let rep = drc::check(&at(0.159, 0.15));
    assert_eq!(rep.count("clearance"), 0, "{:?}", rep.violations);
    // A hole clearance larger than the ring still asks for its rest: 0.5 - 0.3.
    let rep = drc::check(&at(0.159, 0.5));
    assert_eq!(rep.count("clearance"), 1, "{:?}", rep.violations);
    assert!((rep.violations[0].required - 0.2).abs() < 1e-6, "{:?}", rep.violations[0]);
}

/// Ends on a dense board that KiCad lets pass and that still end in nothing (GitHub #29): a pad's
/// straight piece beside which the path left the pad itself, a run that overlaps the track it goes
/// on in and ends beside it. The piece goes, the run is led on, no link opens, and what the board
/// had before stays.
#[test]
fn ends_left_beside_their_nets_copper_are_settled() {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B") (net 3 "C")
  (footprint "q" (layer "F.Cu") (at 10 10) (property "Reference" "U1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1.2 0.3) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at 0 3) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 2 "B"))
    (pad "3" smd rect (at 0 6) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 3 "C")))
  (footprint "r" (layer "F.Cu") (at 4 10) (property "Reference" "R1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0.2) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at 0 3) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 2 "B"))
    (pad "3" smd rect (at 0 6) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 3 "C"))))"#;
    let mut b = kicad::parse(text).unwrap().0;
    b.rules.clearance = 0.15;
    let tr = |net: usize, x0: f64, y0: f64, x1: f64, y1: f64, width: f64| pcbcraft::board::Track { a: pcbcraft::geom::Pt::new(x0, y0), b: pcbcraft::geom::Pt::new(x1, y1), width, layer: 0, net, locked: false };
    // C came with a loose end of its own.
    b.tracks = vec![tr(3, 10.0, 16.0, 4.0, 16.0, 0.2), tr(3, 7.0, 16.0, 7.0, 17.0, 0.2)];
    let before = b.clone();
    // A: the piece out of the pad goes nowhere, the path leaves the pad beside it.
    b.tracks.extend([tr(1, 10.0, 10.0, 8.9, 10.0, 0.15), tr(1, 10.0, 10.0, 8.775, 10.12, 0.15), tr(1, 8.775, 10.12, 4.0, 10.2, 0.15)]);
    // B: two runs overlap where neither ends on the other.
    b.tracks.extend([tr(2, 10.0, 13.0, 7.0, 13.0, 0.3), tr(2, 6.8, 13.2, 4.0, 13.0, 0.3)]);
    let was = drc::check(&b);
    assert_eq!(was.airwires.len(), 0, "{:?}", was.airwires);
    let ends = |b: &pcbcraft::board::Board, net: usize| drc::dangling(b).iter().filter(|x| b.tracks[x.0].net == net).count();
    assert!(ends(&b, 1) > 0 && ends(&b, 2) > 0, "{:?}", drc::dangling(&b));
    let n = drc::settle_ends(&mut b, &before);
    assert!(n >= 2, "{n}");
    assert_eq!((ends(&b, 1), ends(&b, 2), ends(&b, 3)), (0, 0, 1), "{:?}", drc::dangling(&b));
    assert!(drc::kicad_dangling(&b).iter().all(|x| b.tracks[x.0].net == 3));
    let now = drc::check(&b);
    assert_eq!(now.airwires.len(), 0);
    assert_eq!(now.count("clearance"), 0);
    assert!(!b.tracks.iter().any(|t| t.net == 1 && t.b.x == 8.9), "the piece that went nowhere is gone");
    assert!(b.tracks.iter().all(|t| !t.locked));
}

/// Branches of more than one piece, pieces laid beside one another out of one pad and joints whose
/// copper only overlaps, at random on one net (GitHub #29): each end is followed back for itself,
/// so an end that has to stay does not hold the others. No link opens by it.
#[test]
fn branches_that_go_nowhere_are_followed_back() {
    use pcbcraft::{board::Track, geom::Pt};
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (footprint "q" (layer "F.Cu") (at 82 66) (property "Reference" "U1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1.5 0.3) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "r" (layer "F.Cu") (at 70 66) (property "Reference" "R1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 1 "A"))))"#;
    let before = kicad::parse(text).unwrap().0;
    let (mut had, mut left) = (0, 0);
    for seed in 1..400u64 {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut r = |a: f64, b: f64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            a + (x >> 11) as f64 / (1u64 << 53) as f64 * (b - a)
        };
        let w = if r(0.0, 1.0) < 0.5 { 0.15 } else { 0.3 };
        let tr = |a: Pt, b: Pt| Track { a, b, width: w, layer: 0, net: 1, locked: false };
        let mut b = before.clone();
        let n = r(3.0, 7.0) as usize;
        let mut p = Pt::new(82.0, 66.0);
        for k in 1..=n {
            let q = if k == n { Pt::new(70.0, 66.0) } else { Pt::new(82.0 - 12.0 * k as f64 / n as f64, 66.0 + r(-1.5, 1.5)) };
            b.tracks.push(tr(p, q));
            // The next one starts beside this one's end now and then, their copper overlapping only.
            let (a, d) = (r(0.0, 6.28), r(0.5, 0.98) * w);
            p = if k < n && r(0.0, 1.0) < 0.3 { Pt::new(q.x + d * a.cos(), q.y + d * a.sin()) } else { q };
        }
        for _ in 0..r(1.0, 4.0) as usize {
            let on = b.tracks[r(0.0, b.tracks.len() as f64) as usize].clone();
            let mut p = if r(0.0, 1.0) < 0.4 { Pt::new(82.0, 66.0) } else { on.a + (on.b - on.a) * r(0.0, 1.0) };
            for _ in 0..r(1.0, 3.0) as usize {
                let q = Pt::new(p.x - r(0.05, 1.5), p.y + if r(0.0, 1.0) < 0.5 { 0.0 } else { r(-0.8, 0.8) });
                b.tracks.push(tr(p, q));
                p = q;
            }
        }
        if !drc::check(&b).airwires.is_empty() || drc::dangling(&b).is_empty() {
            continue;
        }
        had += 1;
        let kicad = drc::kicad_dangling(&b).len();
        drc::settle_ends(&mut b, &before);
        assert!(drc::check(&b).airwires.is_empty(), "a link opened, seed {seed}");
        assert!(drc::kicad_dangling(&b).len() <= kicad, "seed {seed}");
        assert_eq!(drc::ends_left(&b, &before).iter().filter(|l| !l.kicad_only).count(), drc::dangling(&b).len());
        left += !drc::dangling(&b).is_empty() as usize;
    }
    assert!(had > 300, "{had}");
    // Before: more than one net in five.
    assert!(left * 50 <= had, "{left} of {had} nets keep an end");
}

/// What the tidying asks of one net (its ends, its vias, its open links) is what the whole board's
/// check says of it, with every net's copper beside it and pieces of it taken out at random.
#[test]
fn one_net_asked_alone_answers_as_on_the_whole_board() {
    use pcbcraft::synth::{self, SynthParams};
    let (mut b, _) = kicad::parse(&synth::board(&SynthParams { parts: 24, seed: 5, layers: 2, placed: true, ..Default::default() })).unwrap();
    let p = pcbcraft::route::RouteParams { rescue_jobs: 1, ..Default::default() };
    pcbcraft::route::route(&mut b, &p, &mut |_, _| true);
    let mut x = 7u64;
    let mut keep = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x % 6 != 0
    };
    b.tracks.retain(|_| keep());
    b.vias.retain(|_| keep());
    let (ends, vias, chk) = (drc::dangling(&b), drc::dangling_vias(&b), drc::check(&b));
    assert!(ends.len() > 5 && chk.missing_links() > 5, "{} {}", ends.len(), chk.missing_links());
    for n in 1..b.nets.len() {
        let of = |v: Vec<(usize, pcbcraft::geom::Pt)>| v.into_iter().map(|(i, e)| (i, e.x.to_bits(), e.y.to_bits())).collect::<Vec<_>>();
        assert_eq!(of(drc::dangling_of(&b, Some(&[n]))), of(ends.iter().copied().filter(|e| b.tracks[e.0].net == n).collect()));
        assert_eq!(drc::dangling_vias_of(&b, Some(&[n])), vias.iter().copied().filter(|v| b.vias[v.0].net == n).collect::<Vec<_>>());
        assert_eq!(drc::links_open(&b, n), chk.unconnected.iter().filter(|u| u.0 == n).map(|u| u.1).sum::<usize>());
    }
}

/// A via the run made that joins no two layers goes where nothing opens or hangs by it (GitHub
/// #34): the path went on from it in its own layer. One that copper on another layer comes to
/// stays, and so does one the board came with.
#[test]
fn a_via_that_joins_no_two_layers_is_taken_up() {
    use pcbcraft::{board::{Track, Via}, geom::Pt};
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (footprint "q" (layer "F.Cu") (at 10 10) (property "Reference" "U1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at 0 4) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (footprint "r" (layer "F.Cu") (at 20 10) (property "Reference" "R1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at 0 4) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 2 "B"))))"#;
    let mut b = kicad::parse(text).unwrap().0;
    let tr = |net: usize, layer: usize, x0: f64, y0: f64, x1: f64, y1: f64| Track { a: Pt::new(x0, y0), b: Pt::new(x1, y1), width: 0.2, layer, net, locked: false };
    let via = |net: usize, x: f64, y: f64| Via { pos: Pt::new(x, y), dia: 0.6, drill: 0.3, net, span: None, locked: false };
    // The board came with a via of B that nothing but one layer's tracks meet: not this run's.
    b.tracks = vec![tr(2, 0, 10.0, 14.0, 15.0, 14.0), tr(2, 0, 15.0, 14.0, 20.0, 14.0)];
    b.vias = vec![via(2, 15.0, 14.0)];
    let before = b.clone();
    // A: out of the pad to an escape via, and on from it in the same layer; further on down to
    // the back and up again, which those two vias carry; and a via in the far pad, where the
    // track ends in the pad's own layer.
    b.tracks.extend([tr(1, 0, 10.0, 10.0, 12.0, 10.0), tr(1, 0, 12.0, 10.0, 14.0, 10.0), tr(1, 1, 14.0, 10.0, 17.0, 10.0), tr(1, 0, 17.0, 10.0, 20.0, 10.0)]);
    b.vias.extend([via(1, 12.0, 10.0), via(1, 14.0, 10.0), via(1, 17.0, 10.0), via(1, 20.0, 10.0)]);
    assert_eq!(drc::check(&b).airwires.len(), 0);
    assert_eq!(drc::drop_idle_vias(&mut b, &before, None), 2);
    let at: Vec<f64> = b.vias.iter().filter(|v| v.net == 1).map(|v| v.pos.x).collect();
    assert_eq!(at, vec![14.0, 17.0]);
    assert_eq!(b.vias.iter().filter(|v| v.net == 2).count(), 1);
    assert_eq!((drc::check(&b).airwires.len(), drc::dangling(&b).len()), (0, 0));
    // Links alone, counted without the rest of the check: the same number, whole and cut in two.
    assert_eq!(drc::open_links(&b), 0);
    b.tracks.retain(|t| t.net != 1 || t.layer != 1);
    let chk = drc::check(&b);
    assert_eq!((drc::open_links(&b), chk.airwires.len(), chk.missing_links()), (1, 1, 1));
}
