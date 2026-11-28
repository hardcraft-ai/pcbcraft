// SPDX-License-Identifier: Apache-2.0
//! The whole chain on made-up boards: place, route, check, write, read back.

use pcbcraft::place::{self, PlaceParams};
use pcbcraft::route::{self, RouteParams};
use pcbcraft::synth::{self, SynthParams};
use pcbcraft::{drc, kicad};

fn run(parts: usize, seed: u64, layers: usize) -> String {
    let src = synth::board(&SynthParams { parts, seed, layers, placed: false });
    let (mut board, doc) = kicad::parse(&src).expect("made-up board parses");
    assert_eq!(board.layers.len(), layers);
    let rep = place::place(&mut board, &PlaceParams { seed, ..PlaceParams::default() }, &mut |_, _| true);
    assert!(rep.overlap < 1e-6, "placement leaves {} mm2 of overlap", rep.overlap);
    assert!(rep.wire_after < rep.wire_before, "placement did not shorten the wiring");
    assert_eq!(drc::check(&board).count("courtyard"), 0);

    route::route(&mut board, &RouteParams::default(), &mut |_, _| true);
    let check = drc::check(&board);
    assert_eq!(check.count("clearance"), 0, "{:?}", check.violations.first());
    assert_eq!(check.count("edge"), 0, "{:?}", check.violations.first());
    assert_eq!(check.missing_links(), 0, "open: {:?}", check.unconnected);
    assert_eq!(check.acute_corners, 0);

    // What is written must read back as the same copper.
    let out = kicad::to_string(&board, &doc, &kicad::SaveOptions::default());
    let (back, _) = kicad::parse(&out).expect("written board parses");
    assert_eq!(back.tracks.len(), board.tracks.len());
    assert_eq!(back.vias.len(), board.vias.len());
    assert!(drc::check(&back).clean());
    out
}

#[test]
fn two_layers() {
    run(40, 1, 2);
}

#[test]
fn four_layers() {
    run(60, 2, 4);
}

#[test]
fn same_seed_same_board() {
    assert_eq!(run(30, 7, 2), run(30, 7, 2));
}

#[test]
fn locked_parts_stay() {
    let src = synth::board(&SynthParams { parts: 30, seed: 3, layers: 2, placed: false });
    let (mut board, _) = kicad::parse(&src).unwrap();
    let before: Vec<_> = board.parts.iter().filter(|p| p.locked).map(|p| (p.pos, p.rot)).collect();
    assert!(!before.is_empty());
    place::place(&mut board, &PlaceParams::default(), &mut |_, _| true);
    let after: Vec<_> = board.parts.iter().filter(|p| p.locked).map(|p| (p.pos, p.rot)).collect();
    assert_eq!(before, after);
}
