// SPDX-License-Identifier: Apache-2.0
//! A net tie's copper belongs to both its nets: each reaches its own pad, in whatever order the
//! file lists the pads, and a third net does not pass between them.

use pcbcraft::{drc, kicad};

/// A tie between nets A (pad 1, at x 20 - `half`) and B (pad 2, at 20 + `half`), with a track to
/// each, and `more` on the board.
fn board(half: f64, turned: bool, shape: &str, more: &str) -> String {
    let one = format!(r#"(pad "1" smd rect (at {} 0) (size 0.5 0.5) (layers "F.Cu") (net 1 "A"))"#, -half);
    let two = format!(r#"(pad "2" smd rect (at {half} 0) (size 0.5 0.5) (layers "F.Cu") (net 2 "B"))"#);
    let pads = if turned { format!("{two}\n{one}") } else { format!("{one}\n{two}") };
    format!(
        r#"(kicad_pcb (version 20240108) (generator "test")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B") (net 3 "C")
  (footprint "NetTie" (layer "F.Cu") (at 20 20) (property "Reference" "NT1" (at 0 -3) (layer "F.Fab"))
    {shape}
    {pads})
  (segment (start 10 20) (end {} 20) (width 0.25) (layer "F.Cu") (net 1))
  (segment (start 30 20) (end {} 20) (width 0.25) (layer "F.Cu") (net 2))
  {more}
  (gr_rect (start 0 0) (end 40 40) (layer "Edge.Cuts") (stroke (width 0.1))))"#,
        20.0 - half,
        20.0 + half
    )
}

fn bar(half: f64) -> String {
    format!(r#"(fp_line (start {} 0) (end {half} 0) (layer "F.Cu") (stroke (width 0.3) (type solid)))"#, -half)
}

fn faults(text: &str) -> usize {
    let (b, _) = kicad::from_texts(text, None, None).unwrap();
    drc::check(&b).violations.iter().filter(|v| v.kind == "clearance").count()
}

#[test]
fn each_net_reaches_its_pad_in_either_order() {
    for half in [0.35, 0.5, 2.0] {
        for turned in [false, true] {
            assert_eq!(faults(&board(half, turned, &bar(half), "")), 0, "half {half}, turned {turned}");
        }
    }
}

#[test]
fn a_third_net_does_not_cross_the_tie() {
    let across = r#"(segment (start 20 15) (end 20 25) (width 0.2) (layer "F.Cu") (net 3))"#;
    for half in [0.35, 0.5, 2.0] {
        assert!(faults(&board(half, false, &bar(half), across)) > 0, "half {half}");
    }
    // Without the tie's copper there is room between pads 4 mm apart.
    assert_eq!(faults(&board(2.0, false, "", across)), 0);
}

#[test]
fn copper_that_reaches_past_its_pads_stays_whole() {
    let loop_ = r#"(fp_poly (pts (xy -2 -0.2) (xy 2 -0.2) (xy 2 6) (xy -2 6)) (layer "F.Cu") (stroke (width 0) (type solid)) (fill yes))"#;
    let (b, _) = kicad::from_texts(&board(2.0, false, loop_, ""), None, None).unwrap();
    let drawn: Vec<_> = b.parts[0].pads.iter().filter(|p| p.name.is_empty()).collect();
    assert_eq!(drawn.len(), 1);
    assert!((drawn[0].hy - 3.1).abs() < 1e-6, "{}", drawn[0].hy);
}
