// SPDX-License-Identifier: Apache-2.0
//! How full a board is: the parts' courtyards against the room inside the outline.

use pcbcraft::board::Board;
use pcbcraft::geom::Pt;
use pcbcraft::place::{fill, FILL_EASY, FILL_FULL, FILL_TIGHT};
use pcbcraft::{kicad, synth};

fn board() -> Board {
    let text = synth::board(&synth::SynthParams { parts: 30, seed: 2, ..Default::default() });
    let mut b = kicad::parse(&text).unwrap().0;
    // Beside the board, not placed yet: every courtyard counts in whole.
    for p in b.parts.iter_mut() {
        p.pos = Pt::new(-500.0, -500.0);
    }
    b
}

/// What hangs over the edge takes no room, and a part with pins through the board takes only
/// those pins' room on the other side.
#[test]
fn over_the_edge_and_through_the_board() {
    let mut b = board();
    rect(&mut b, 100.0, 80.0);
    let whole = fill(&b).unwrap();
    // One part half over the left edge: half its courtyard less.
    let i = (0..b.parts.len()).find(|&i| !b.parts[i].back && !b.parts[i].is_through()).unwrap();
    let c = b.parts[i].center();
    b.parts[i].pos = b.parts[i].pos + (Pt::new(0.0, 40.0) - c);
    let f = fill(&b).unwrap();
    let a = b.parts[i].body.area();
    assert!((whole.front - f.front - a / 2.0).abs() < 1e-6 * a.max(1.0), "{} {} {a}", whole.front, f.front);
    // Through the board: on the other side its pins' room, less than its courtyard.
    let through: f64 = b.parts.iter().filter(|p| p.is_through() && !p.back).map(|p| p.body.area()).sum();
    let others: f64 = b.parts.iter().filter(|p| p.back).map(|p| p.body.area()).sum();
    if through > 0.0 {
        assert!(f.back < others + through, "parts through the board are not whole on the other side");
        assert!(f.back > others, "their pins are");
    }
}

fn rect(b: &mut Board, w: f64, h: f64) {
    let c = [Pt::new(0.0, 0.0), Pt::new(w, 0.0), Pt::new(w, h), Pt::new(0.0, h)];
    b.edges = (0..4).map(|i| (c[i], c[(i + 1) % 4])).collect();
}

#[test]
fn the_fill_is_the_courtyards_share_of_the_room() {
    let mut b = board();
    let parts: f64 = b.parts.iter().map(|p| p.body.area()).sum();
    assert!(parts > 0.0);
    // A board ten times the parts' area: a tenth taken, nothing to say but the figures.
    let side = (10.0 * parts).sqrt();
    rect(&mut b, side, side);
    let f = fill(&b).unwrap();
    assert!((f.room - 10.0 * parts).abs() < 1e-6 * parts);
    assert!(f.front.max(f.back) <= parts + 1e-9 && f.front + f.back >= parts - 1e-9, "{f:?}");
    assert!(f.share() <= 0.1 + 1e-9 && f.level() == 0);
    assert_eq!(f.lines().len(), 1);
    assert!(f.lines()[0].starts_with("fill "));
}

#[test]
fn a_tight_board_is_told_with_what_can_be_done() {
    let mut b = board();
    for p in b.parts.iter_mut() {
        p.back = false;
    }
    let parts: f64 = b.parts.iter().map(|p| p.body.area()).sum();
    // Tight: between the two bounds.
    let share = (FILL_TIGHT + FILL_FULL) / 2.0;
    let side = (parts / share).sqrt();
    rect(&mut b, side, side);
    let f = fill(&b).unwrap();
    assert_eq!(f.level(), 1, "{:?}", f.share());
    let l = f.lines();
    assert!(l.len() == 2 && l[1].contains("tight") && l[1].contains("smaller packages") && l[1].contains("emptier side"), "{l:?}");
    // The board proposed leaves the parts room.
    let (w, h) = f.size_for(FILL_EASY);
    assert!(parts / (w * h) <= FILL_EASY + 1e-9 && w > side && h > side);
    assert_eq!(f.largest.len(), 3);
    assert!(f.largest[0].2 >= f.largest[1].2 && f.largest[1].2 >= f.largest[2].2);
    // Full: a tenth free or less.
    let side = (parts / 0.95).sqrt();
    rect(&mut b, side, side);
    let f = fill(&b).unwrap();
    assert_eq!(f.level(), 2);
    assert!(f.lines()[1].contains("FULL"));
    assert_eq!(f.to_json().get("level").and_then(|v| v.as_str()), Some("full"));
}

#[test]
fn a_cut_out_is_no_room_and_no_outline_no_fill() {
    let mut b = board();
    rect(&mut b, 100.0, 80.0);
    let whole = fill(&b).unwrap().room;
    assert!((whole - 8000.0).abs() < 1e-6);
    // A hole of 20 x 10 mm in the middle.
    let c = [Pt::new(40.0, 30.0), Pt::new(60.0, 30.0), Pt::new(60.0, 40.0), Pt::new(40.0, 40.0)];
    b.edges.extend((0..4).map(|i| (c[i], c[(i + 1) % 4])));
    assert!((fill(&b).unwrap().room - 7800.0).abs() < 1e-6);
    b.edges.clear();
    assert!(fill(&b).is_none());
}
