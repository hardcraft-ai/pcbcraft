// SPDX-License-Identifier: Apache-2.0
//! A part moved on a routed board takes its tracks along, and the rest of the board stays.

use pcbcraft::geom::Pt;
use pcbcraft::route::{self, RouteParams};
use pcbcraft::synth::{self, SynthParams};
use pcbcraft::{drc, kicad, rework};

#[test]
fn a_moved_part_takes_its_tracks_along() {
    let src = synth::board(&SynthParams { parts: 40, seed: 6, layers: 2, placed: true, ..Default::default() });
    let (mut board, _) = kicad::parse(&src).unwrap();
    let params = RouteParams::default();
    route::route(&mut board, &params, &mut |_, _| true);
    assert_eq!(drc::check(&board).missing_links(), 0);

    // The first small part that has room to go half a millimetre one way or another.
    let mut done = None;
    'find: for index in 0..board.parts.len() {
        if board.parts[index].locked || board.parts[index].pads.len() != 2 {
            continue;
        }
        for step in [Pt::new(0.5, 0.0), Pt::new(-0.5, 0.0), Pt::new(0.0, 0.5), Pt::new(0.0, -0.5)] {
            let mut trial = board.clone();
            let (to, rot) = (trial.parts[index].pos + step, trial.parts[index].rot);
            if let Ok(rep) = rework::move_part(&mut trial, index, to, rot, &params, &mut |_, _| true) {
                done = Some((index, trial, rep));
                break 'find;
            }
        }
    }
    let (index, after, rep) = done.expect("some part has room to move");
    assert!(rep.open.is_empty(), "open after the move: {:?}", rep.open);
    assert!(!rep.nets.is_empty() && rep.tracks_added > 0);
    let check = drc::check(&after);
    assert_eq!(check.count("clearance"), 0, "{:?}", check.violations.first());
    assert_eq!(check.missing_links(), 0, "open: {:?}", check.unconnected);

    // Every track of a net the part is not on is where it was.
    let untouched = |b: &pcbcraft::board::Board| {
        let mut v: Vec<String> = b.tracks.iter().filter(|t| !rep.nets.contains(&t.net)).map(|t| format!("{:.4} {:.4} {:.4} {:.4} {} {}", t.a.x, t.a.y, t.b.x, t.b.y, t.layer, t.net)).collect();
        v.sort();
        v
    };
    assert_eq!(untouched(&board), untouched(&after));

    // A move onto another part is refused and leaves the board as it was.
    let other = (0..board.parts.len()).find(|&j| j != index && board.parts[j].back == board.parts[index].back).unwrap();
    let mut trial = after.clone();
    let onto = trial.parts[other].pos;
    let rot = trial.parts[index].rot;
    assert!(rework::move_part(&mut trial, index, onto, rot, &params, &mut |_, _| true).is_err());
    assert_eq!(trial.tracks.len(), after.tracks.len());
    assert_eq!(trial.parts[index].pos, after.parts[index].pos);
}

/// Two parts change places in one step: a move of either onto the other alone is refused, the
/// swap is not, and each keeps its own turn.
#[test]
fn two_parts_change_places() {
    let src = synth::board(&SynthParams { parts: 40, seed: 6, layers: 2, placed: true, ..Default::default() });
    let (mut board, _) = kicad::parse(&src).unwrap();
    let params = RouteParams::default();
    route::route(&mut board, &params, &mut |_, _| true);
    // Two parts of the same footprint and turn on the same side: where one fits, the other does.
    let alike = |a: &pcbcraft::board::Part, b: &pcbcraft::board::Part| a.footprint == b.footprint && a.back == b.back && (a.rot - b.rot).abs() < 1e-6 && !a.locked && !b.locked && a.pads.len() == 2;
    let (i, j) = (0..board.parts.len()).flat_map(|i| (i + 1..board.parts.len()).map(move |j| (i, j))).find(|&(i, j)| alike(&board.parts[i], &board.parts[j])).expect("two parts alike");
    let (pi, pj, ri, rj) = (board.parts[i].pos, board.parts[j].pos, board.parts[i].rot, board.parts[j].rot);

    let mut alone = board.clone();
    assert!(rework::move_part(&mut alone, i, pj, ri, &params, &mut |_, _| true).is_err(), "onto the other part");

    let mut after = board.clone();
    let rep = rework::swap_parts(&mut after, i, j, &params, &mut |_, _| true).unwrap();
    assert_eq!((after.parts[i].pos, after.parts[j].pos), (pj, pi));
    assert_eq!((after.parts[i].rot, after.parts[j].rot), (ri, rj));
    assert!(!rep.nets.is_empty());
    let (was, now) = (drc::check(&board), drc::check(&after));
    assert_eq!(now.count("courtyard"), was.count("courtyard"));
    assert_eq!(now.count("clearance"), 0, "{:?}", now.violations.first());
    assert_eq!(now.missing_links(), rep.open.iter().map(|o| o.1).sum::<usize>());

    // Without routing: the places change, the parts' nets are open.
    let mut bare = board.clone();
    let rep = rework::swap_parts_unrouted(&mut bare, i, j).unwrap();
    assert_eq!((bare.parts[i].pos, bare.parts[j].pos), (pj, pi));
    assert!(rep.tracks_added == 0 && rep.tracks_removed > 0);
    assert!(rework::swap_parts_unrouted(&mut bare, i, i).is_err());
}

/// A small move lays again only the run that leads to the part: of a net of three pads joined at
/// a T, the two runs to the other pads stay as they were.
#[test]
fn a_move_lays_again_only_the_run_to_the_part() {
    let src = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "pad" (layer "F.Cu") (at 3 5) (property "Reference" "P1") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 27 5) (property "Reference" "P2") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 15 15) (property "Reference" "P3") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "A")))
  (segment (start 3 5) (end 15 5) (width 0.25) (layer "F.Cu") (net 1) (uuid "t1"))
  (segment (start 15 5) (end 27 5) (width 0.25) (layer "F.Cu") (net 1) (uuid "t2"))
  (segment (start 15 5) (end 15 15) (width 0.25) (layer "F.Cu") (net 1) (uuid "t3"))
)"#;
    let (mut board, _) = kicad::parse(src).unwrap();
    let p1 = board.parts.iter().position(|q| q.refdes == "P1").unwrap();
    let (to, rot) = (board.parts[p1].pos + Pt::new(0.0, 2.0), board.parts[p1].rot);
    let params = RouteParams { grid: 0.25, ..RouteParams::default() };
    let rep = rework::move_part(&mut board, p1, to, rot, &params, &mut |_, _| true).unwrap();
    assert!(rep.open.is_empty(), "{:?}", rep.open);
    assert_eq!(rep.tracks_removed, 1, "only the run to P1");
    let stays = |a: Pt, b: Pt| board.tracks.iter().any(|t| t.a.dist(a) < 1e-6 && t.b.dist(b) < 1e-6);
    assert!(stays(Pt::new(15.0, 5.0), Pt::new(27.0, 5.0)) && stays(Pt::new(15.0, 5.0), Pt::new(15.0, 15.0)));
    assert_eq!(drc::check(&board).missing_links(), 0);
}
