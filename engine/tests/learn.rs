// SPDX-License-Identifier: Apache-2.0
//! `route --learn`'s via beside a walled pad (GitHub #19): where it is tried, what it takes up,
//! and when a try is kept.

use pcbcraft::learn::{self, Score};
use pcbcraft::route::RouteParams;
use pcbcraft::{drc, kicad};

/// R1 and R2 on net A, side by side on the front; a track of net B runs between them on the
/// front, from TP1 to TP2, and a part of net C stands just above R1.
fn board() -> pcbcraft::board::Board {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B") (net 3 "C")
  (gr_rect (start 0 0) (end 30 30) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "R" (layer "F.Cu") (at 10 15) (property "Reference" "R1" (at 0 -2 0) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "R" (layer "F.Cu") (at 20 15) (property "Reference" "R2" (at 0 -2 0) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "TP" (layer "F.Cu") (at 15 3) (property "Reference" "TP1" (at 0 -2 0) (layer "F.SilkS"))
    (pad "1" smd circle (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (footprint "TP" (layer "F.Cu") (at 15 27) (property "Reference" "TP2" (at 0 -2 0) (layer "F.SilkS"))
    (pad "1" smd circle (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (footprint "TP" (layer "F.Cu") (at 10 13.6) (property "Reference" "TP3" (at 0 -2 0) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1.2 0.6) (layers "F.Cu" "F.Mask") (net 3 "C")))
  (segment (start 15 3) (end 15 27) (width 0.25) (layer "F.Cu") (net 2))
  (segment (start 11.3 5) (end 11.3 25) (width 0.25) (layer "F.Cu") (net 2)))"#;
    kicad::parse(text).unwrap().0
}

#[test]
fn spots_lie_round_a_surface_pad_past_the_via_gap() {
    let b = board();
    let r1 = b.parts.iter().position(|p| p.refdes == "R1").unwrap();
    let s = learn::spots(&b, r1, 0);
    assert_eq!(s.len(), 24, "eight ways, three distances");
    let pad = b.abs_pads().into_iter().find(|a| a.part == r1).unwrap();
    let via_r = b.class_of(1).via_dia / 2.0;
    for x in &s {
        assert!(pad.shape.sdf(x.via) - via_r >= drc::via_pad_gap(&b, pad.layers) - 1e-6, "{x:?}");
        assert_eq!(x.layer, 0);
    }
}

#[test]
fn a_try_takes_up_what_is_in_its_way_and_lays_it_again() {
    let b = board();
    let r1 = b.parts.iter().position(|p| p.refdes == "R1").unwrap();
    let p = RouteParams::default();
    let s = learn::spots(&b, r1, 0);
    // Upwards: onto TP3, a pad of another net: never.
    let up = s.iter().filter(|x| x.via.y < 14.0 && (x.via.x - 10.0).abs() < 0.01).copied().collect::<Vec<_>>();
    assert!(!up.is_empty());
    for x in up {
        assert!(learn::try_spot(&b, r1, 0, x, &p).is_none(), "{x:?} is on TP3");
    }
    // To the right: the B track at x 11.3 is in the way, taken up and laid again.
    let right = s.iter().find(|x| x.via.x > 11.0 && (x.via.y - 15.0).abs() < 0.01).copied().unwrap();
    let t = learn::try_spot(&b, r1, 0, right, &p).expect("a track of another net is no wall");
    assert!(t.moved.contains(&b.net_id("B").unwrap()), "{:?}", t.moved);
    let chk = drc::check(&t.board);
    assert!(!chk.unconnected.iter().any(|u| t.board.net_name(u.0) == "B"), "B is whole again: {:?}", chk.unconnected);
    assert_eq!(t.score.faults, 0, "{:?}", chk.violations);
}

#[test]
fn a_try_is_kept_when_it_lowers_the_open_links_or_frees_a_pad() {
    let now = Score { open: 10, faults: 0, walled: 5 };
    assert!(Score { open: 9, faults: 0, walled: 6 }.better(&now));
    assert!(Score { open: 10, faults: 0, walled: 4 }.better(&now));
    assert!(!Score { open: 10, faults: 0, walled: 5 }.better(&now));
    assert!(!Score { open: 5, faults: 1, walled: 0 }.better(&now), "a fault weighs fifty links");
}

/// The step a whole routing ends with (PCB-537): each walled pad in turn, on the board the one
/// before left, and nothing at all where no pad is walled in or no time is left.
#[test]
fn a_via_beside_each_walled_pad_joins_what_was_left_open() {
    // B1 on net A stands in a ring of net B's copper on the front; the way out is the back.
    let ring = [(8.6, 13.6), (11.4, 13.6), (11.4, 16.4), (8.6, 16.4), (8.6, 13.6)];
    let segs: String = ring.windows(2).map(|w| format!("  (segment (start {} {}) (end {} {}) (width 0.25) (layer \"F.Cu\") (net 2))\n", w[0].0, w[0].1, w[1].0, w[1].1)).collect();
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 30 30) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "R" (layer "F.Cu") (at 10 15) (property "Reference" "B1" (at 0 -2 0) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.4 0.4) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "R" (layer "F.Cu") (at 20 15) (property "Reference" "B2" (at 0 -2 0) (layer "F.SilkS"))
    (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask") (net 1 "A")))
{segs})"#
    );
    let start = kicad::parse(&text).unwrap().0;
    assert_eq!(drc::check(&start).unconnected.len(), 1);
    let p = RouteParams::default();
    let said = std::cell::RefCell::new(Vec::new());
    let mut b = start.clone();
    let (first, now, kept) = learn::beside_walled(&mut b, &p, 2, 60.0, &|l| said.borrow_mut().push(l)).expect("B1 is walled in");
    assert_eq!((first.open, now.open, now.faults, kept), (1, 0, 0, 1), "{:?}", said.borrow());
    let chk = drc::check(&b);
    assert!(chk.unconnected.is_empty() && chk.violations.is_empty(), "{:?}", chk.violations);
    let pad = b.abs_pads().into_iter().find(|a| b.parts[a.part].refdes == "B1").unwrap();
    assert!(b.vias.iter().all(|v| pad.shape.sdf(v.pos) > 0.0), "beside the pad, not in it");
    assert!(learn::beside_walled(&mut b, &p, 2, 60.0, &|_| {}).is_none(), "nothing is walled in now");
    // Out of time: the board is as it was.
    let mut c = start.clone();
    let (_, late, kept) = learn::beside_walled(&mut c, &p, 2, 0.0, &|_| {}).unwrap();
    assert_eq!((late.open, kept, c.vias.len()), (1, 0, 0));
}
