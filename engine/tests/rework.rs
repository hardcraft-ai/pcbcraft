// SPDX-License-Identifier: Apache-2.0
//! A part moved on a routed board takes its tracks along, and the rest of the board stays.

use pcbcraft::geom::Pt;
use pcbcraft::route::{self, RouteParams};
use pcbcraft::synth::{self, SynthParams};
use pcbcraft::{drc, kicad, rework};

#[test]
fn a_moved_part_takes_its_tracks_along() {
    let src = synth::board(&SynthParams { parts: 40, seed: 6, layers: 2, placed: true });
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
