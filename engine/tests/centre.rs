// SPDX-License-Identifier: Apache-2.0
//! Tracks slid to the middle of the gaps they pass through.

use pcbcraft::centre::{self, CentreParams};
use pcbcraft::{drc, kicad};

/// Two pads of other nets, 2 mm of air between them, and a track of three pieces whose middle
/// piece passes through the gap: 0.4 mm from the upper pad as it comes.
fn board(lower_pad: bool) -> pcbcraft::board::Board {
    let pad = |name: &str, y: f64, net: usize| format!(r#"(footprint "p" (layer "F.Cu") (at 10 {y}) (property "Reference" "{name}" (at 0 -2) (layer "F.SilkS")) (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net {net} "N{net}")))"#);
    let seg = |a: (f64, f64), b: (f64, f64)| format!(r#"(segment (start {} {}) (end {} {}) (width 0.2) (layer "F.Cu") (net 1))"#, a.0, a.1, b.0, b.1);
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test") (layers (0 "F.Cu" signal) (2 "B.Cu" signal)) (net 0 "") (net 1 "N1") (net 2 "N2") (net 3 "N3") {} {} {} {} {})"#,
        pad("P1", 8.0, 2),
        if lower_pad { pad("P2", 11.0, 3) } else { String::new() },
        seg((2.0, 6.0), (5.0, 9.0)),
        seg((5.0, 9.0), (15.0, 9.0)),
        seg((15.0, 9.0), (18.0, 12.0)),
    );
    kicad::parse(&text).unwrap().0
}

#[test]
fn a_track_between_two_pads_goes_to_the_middle() {
    let mut b = board(true);
    assert_eq!(b.tracks.len(), 3);
    let rep = centre::centre(&mut b, &CentreParams::default());
    assert_eq!((rep.moved, rep.undone), (1, false));
    // The pads' edges are at 8.5 and 10.5: the middle is 9.5.
    let mid = &b.tracks[1];
    assert!((mid.a.y - 9.5).abs() < 0.03 && (mid.b.y - 9.5).abs() < 0.03, "the stretch is at {} and {}", mid.a.y, mid.b.y);
    assert!((rep.farthest - 0.5).abs() < 0.03);
    // Its neighbours still lead to it, in their old directions, from where they began.
    let (before, after) = (&b.tracks[0], &b.tracks[2]);
    assert!(before.b.dist(mid.a) < 1e-9 && after.a.dist(mid.b) < 1e-9);
    assert!(before.a.dist(pcbcraft::geom::Pt::new(2.0, 6.0)) < 1e-9 && after.b.dist(pcbcraft::geom::Pt::new(18.0, 12.0)) < 1e-9);
    assert!(((before.b.x - before.a.x) - (before.b.y - before.a.y)).abs() < 1e-9 && ((after.b.x - after.a.x) - (after.b.y - after.a.y)).abs() < 1e-9);
    let chk = drc::check(&b);
    assert_eq!((chk.count("clearance"), chk.missing_links()), (0, 0));
    // In the middle already: nothing more to do.
    assert_eq!(centre::centre(&mut b, &CentreParams::default()).moved, 0);
}

#[test]
fn a_track_with_room_on_one_side_stays() {
    let mut b = board(false);
    let was = b.tracks.clone();
    assert_eq!(centre::centre(&mut b, &CentreParams::default()).moved, 0);
    assert!(b.tracks.iter().zip(&was).all(|(t, w)| t.a.dist(w.a) < 1e-12 && t.b.dist(w.b) < 1e-12));
}

#[test]
fn tracks_that_were_there_before_stay() {
    let mut b = board(true);
    let was = b.tracks.clone();
    assert_eq!(centre::centre(&mut b, &CentreParams { first: 3, ..Default::default() }).moved, 0);
    assert_eq!(centre::centre(&mut b, &CentreParams { first: 1, ..Default::default() }).moved, 0, "a neighbour that may not change holds the stretch");
    assert!(b.tracks.iter().zip(&was).all(|(t, w)| t.a.dist(w.a) < 1e-12 && t.b.dist(w.b) < 1e-12));
}
