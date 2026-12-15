// SPDX-License-Identifier: Apache-2.0
//! The whole chain on made-up boards: place, route, check, write, read back.

use pcbcraft::place::{self, PlaceParams};
use pcbcraft::route::{self, RouteParams};
use pcbcraft::synth::{self, SynthParams};
use pcbcraft::geom::Pt;
use pcbcraft::{drc, kicad};

fn run(parts: usize, seed: u64, layers: usize) -> String {
    run_with(parts, seed, layers, &RouteParams::default()).0
}

/// The written board, and how many pads got an escape via.
fn run_with(parts: usize, seed: u64, layers: usize, params: &RouteParams) -> (String, usize) {
    let src = synth::board(&SynthParams { parts, seed, layers, placed: false, ..Default::default() });
    let (mut board, doc) = kicad::parse(&src).expect("made-up board parses");
    assert_eq!(board.layers.len(), layers);
    let rep = place::place(&mut board, &PlaceParams { seed, ..PlaceParams::default() }, &mut |_, _| true);
    assert!(rep.overlap < 1e-6, "placement leaves {} mm2 of overlap", rep.overlap);
    assert!(rep.wire_after < rep.wire_before, "placement did not shorten the wiring");
    assert_eq!(drc::check(&board).count("courtyard"), 0);

    let router = route::route(&mut board, params, &mut |_, _| true);
    let check = drc::check(&board);
    assert_eq!(check.count("clearance"), 0, "{:?}", check.violations.first());
    assert_eq!(check.count("edge"), 0, "{:?}", check.violations.first());
    assert_eq!(check.count("via_pad"), 0, "{:?}", check.violations.iter().find(|v| v.kind == "via_pad"));
    assert_eq!(check.missing_links(), 0, "open: {:?}", check.unconnected);
    assert_eq!(check.acute_corners, 0);

    // What is written must read back as the same copper.
    let out = kicad::to_string(&board, &doc, &kicad::SaveOptions::default());
    let (back, _) = kicad::parse(&out).expect("written board parses");
    assert_eq!(back.tracks.len(), board.tracks.len());
    assert_eq!(back.vias.len(), board.vias.len());
    assert!(drc::check(&back).clean());
    (out, router.fans)
}

#[test]
fn two_layers() {
    run(40, 1, 2);
}

#[test]
fn four_layers() {
    run(60, 2, 4);
}

/// With the pitch limit above the pitch of the made-up chips, their pins get escape vias, and
/// the board still comes out whole and clean.
#[test]
fn escapes_for_dense_parts() {
    for layers in [2, 4] {
        let (_, fans) = run_with(40, 5, layers, &RouteParams { fanout_pitch: 1.3, ..RouteParams::default() });
        assert!(fans > 0, "no escapes on {layers} layers");
    }
}

/// A chip turned into a package of eight small balls, two columns at 0.4 mm pitch and a little
/// off the grid: the grid point nearest to a ball is too close to the ball above it, by the
/// margin alone. Such a ball is entered through a stub from its middle to a grid point beside it,
/// and the board still comes out whole and clean.
#[test]
fn small_pads_get_an_entry() {
    for layers in [2, 4] {
        let src = synth::board(&SynthParams { parts: 30, seed: 7, layers, placed: true, ..Default::default() });
        let (mut board, _) = kicad::parse(&src).expect("made-up board parses");
        board.rules.clearance = 0.15;
        let part = board.parts.iter_mut().find(|p| p.pads.len() >= 8).expect("a chip");
        part.pos = Pt::new((part.pos.x * 10.0).round() / 10.0 + 0.023, (part.pos.y * 10.0).round() / 10.0 + 0.028);
        part.pads.truncate(8);
        for (i, pad) in part.pads.iter_mut().enumerate() {
            pad.pos = Pt::new(if i < 4 { -0.2 } else { 0.2 }, (i % 4) as f64 * 0.4);
            (pad.hx, pad.hy, pad.r) = (0.115, 0.115, 0.115);
        }
        let router = route::route(&mut board, &RouteParams::default(), &mut |_, _| true);
        assert!(router.entries >= 4, "{} entries on {layers} layers", router.entries);
        assert!(router.warnings.is_empty(), "{:?}", router.warnings);
        let check = drc::check(&board);
        assert_eq!(check.count("clearance"), 0, "{:?}", check.violations.first());
        assert_eq!(check.missing_links(), 0, "open: {:?}", check.unconnected);
        assert_eq!(check.acute_corners, 0);
    }
}

#[test]
fn same_seed_same_board() {
    assert_eq!(run(30, 7, 2), run(30, 7, 2));
}

#[test]
fn locked_parts_stay() {
    let src = synth::board(&SynthParams { parts: 30, seed: 3, layers: 2, placed: false, ..Default::default() });
    let (mut board, _) = kicad::parse(&src).unwrap();
    let before: Vec<_> = board.parts.iter().filter(|p| p.locked).map(|p| (p.pos, p.rot)).collect();
    assert!(!before.is_empty());
    place::place(&mut board, &PlaceParams::default(), &mut |_, _| true);
    let after: Vec<_> = board.parts.iter().filter(|p| p.locked).map(|p| (p.pos, p.rot)).collect();
    assert_eq!(before, after);
}
