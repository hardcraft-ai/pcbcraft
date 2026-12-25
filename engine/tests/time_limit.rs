// SPDX-License-Identifier: Apache-2.0
//! The time limit over the router's stages (PCB-512): a board far too crowded went on for eleven
//! hours. Cut short at any point, what is laid is free of overlap, and it is told.

use pcbcraft::place::{self, PlaceParams};
use pcbcraft::route::{self, RouteParams};
use pcbcraft::{drc, kicad, synth};

fn run(max_minutes: f64) -> (usize, usize, Vec<String>) {
    let text = synth::board(&synth::SynthParams { parts: 24, seed: 5, ..Default::default() });
    let (mut b, _) = kicad::parse(&text).unwrap();
    place::place(&mut b, &PlaceParams::default(), &mut |_, _| true);
    let p = RouteParams { max_minutes, ..Default::default() };
    let before = drc::check(&b).count("clearance");
    let r = route::route(&mut b, &p, &mut |_, _| true);
    let chk = drc::check(&b);
    (chk.count("clearance").saturating_sub(before), b.tracks.len(), r.warnings.iter().filter(|w| w.contains("--max-minutes")).cloned().collect())
}

#[test]
fn cut_short_it_is_legal_and_told() {
    let (faults, tracks, told) = run(-1.0);
    assert_eq!((faults, told.len()), (0, 0), "{told:?}");
    assert!(tracks > 0);
    // No time at all: one round, and nothing taken out for its overlaps comes back.
    let (faults, few, told) = run(1e-9);
    assert_eq!((faults, told.len()), (0, 1), "{told:?}");
    assert!(few < tracks, "{few} {tracks}");
}
