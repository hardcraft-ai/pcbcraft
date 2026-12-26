// SPDX-License-Identifier: Apache-2.0
//! A placement on the GPU that is more crowded than the board as it stood is not taken (PCB-527).

use pcbcraft::crowd::{better_before, crowd};
use pcbcraft::kicad;

/// 60 x 40 mm, twelve two-pad parts in a ring of nets, at the given places.
fn board(at: impl Fn(usize) -> (f64, f64)) -> pcbcraft::board::Board {
    let mut s = String::from("(kicad_pcb (version 20240108) (generator \"t\") (general (thickness 1.6)) (paper \"A4\") (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal) (44 \"Edge.Cuts\" user)) (setup) (net 0 \"\")\n");
    for n in 1..=12 {
        s += &format!(" (net {n} \"N{n}\")\n");
    }
    s += " (gr_rect (start 0 0) (end 60 40) (layer \"Edge.Cuts\") (stroke (width 0.1)))\n";
    for k in 0..12 {
        let (x, y) = at(k);
        let (a, b) = (k + 1, (k + 1) % 12 + 1);
        s += &format!(
            " (footprint \"R\" (layer \"F.Cu\") (at {x} {y}) (property \"Reference\" \"R{k}\" (at 0 0) (layer \"F.SilkS\"))\n  (pad \"1\" smd rect (at -0.8 0) (size 0.8 0.9) (layers \"F.Cu\") (net {a} \"N{a}\")) (pad \"2\" smd rect (at 0.8 0) (size 0.8 0.9) (layers \"F.Cu\") (net {b} \"N{b}\")))\n"
        );
    }
    kicad::parse(&(s + ")\n")).unwrap().0
}

/// In a row round the board, each beside the next: short wires.
fn tidy(k: usize) -> (f64, f64) {
    if k < 6 { (8.0 + 8.0 * k as f64, 10.0) } else { (8.0 + 8.0 * (11 - k) as f64, 30.0) }
}

#[test]
fn a_more_crowded_placement_does_not_take_the_place_of_the_old_one() {
    let old = board(tidy);
    // The same places dealt out so that every wire crosses the board.
    let new = board(|k| tidy(k * 5 % 12));
    assert!(crowd(&new) > crowd(&old), "{} {}", crowd(&new), crowd(&old));
    assert!(better_before(&old, &new).is_some_and(|w| w.contains("more crowded")));
    assert!(better_before(&new, &old).is_none(), "a less crowded one is taken");
    assert!(better_before(&old, &old).is_none(), "as good is not better");
}

#[test]
fn parts_not_placed_yet_are_no_placement_to_keep() {
    let new = board(|k| tidy(k * 5 % 12));
    // Beside the board, and in one heap on it: no wires where the pins are, or next to none.
    let beside = board(|k| (70.0 + 4.0 * k as f64, 60.0));
    let heap = board(|k| (30.0 + 0.01 * k as f64, 20.0));
    assert!(better_before(&beside, &new).is_none());
    assert!(better_before(&heap, &new).is_none());
}

#[test]
fn a_placement_with_pads_too_near_each_other_is_not_taken_however_little_crowded() {
    let old = board(|k| tidy(k * 5 % 12));
    let near = board(|k| if k == 1 { (tidy(0).0, tidy(0).1 + 0.95) } else { tidy(k) });
    assert!(crowd(&near) < crowd(&old));
    assert!(better_before(&old, &near).is_some_and(|w| w.contains("fault")));
}
