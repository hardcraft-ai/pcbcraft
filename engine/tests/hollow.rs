// SPDX-License-Identifier: Apache-2.0
//! Frames: a part that other parts may stand inside (the walls of a shield). A footprint with no
//! courtyard whose pads, all of one net, ring an empty middle, or a courtyard drawn as a ring
//! (GitHub #25).

use pcbcraft::geom::Pt;
use pcbcraft::{drc, kicad, room};

const SMALL: &str = r#"(footprint "R" (layer "F.Cu") (at {X} {Y}) (property "Reference" "{R}" (at 0 -2) (layer "F.SilkS"))
    (fp_rect (start -1.5 -0.75) (end 1.5 0.75) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -0.8 0) (size 0.9 0.95) (layers "F.Cu" "F.Mask") (net 2 "A"))
    (pad "2" smd rect (at 0.8 0) (size 0.9 0.95) (layers "F.Cu" "F.Mask") (net 3 "B")))"#;

fn small(r: &str, x: f64, y: f64) -> String {
    SMALL.replace("{R}", r).replace("{X}", &x.to_string()).replace("{Y}", &y.to_string())
}

/// The walls of a shield, 30 by 30 mm and 2 mm wide: with no courtyard, or with one drawn as
/// `courtyard` says.
fn frame(courtyard: &str, nets: [usize; 4]) -> String {
    let name = ["", "GND", "A", "B"];
    format!(
        r#"(footprint "FRAME" (locked yes) (layer "F.Cu") (at 20 20) (property "Reference" "FRAME1" (at 0 -16) (layer "F.Fab"))
    (fp_rect (start -15 -15) (end 15 15) (stroke (width 0.1)) (layer "F.Fab"))
    {courtyard}
    (pad "1" smd rect (at -14 0) (size 2 30) (layers "F.Cu" "F.Mask") (net {} "{}"))
    (pad "1" smd rect (at 14 0) (size 2 30) (layers "F.Cu" "F.Mask") (net {} "{}"))
    (pad "1" smd rect (at 0 -14) (size 30 2) (layers "F.Cu" "F.Mask") (net {} "{}"))
    (pad "1" smd rect (at 0 14) (size 30 2) (layers "F.Cu" "F.Mask") (net {} "{}")))"#,
        nets[0], name[nets[0]], nets[1], name[nets[1]], nets[2], name[nets[2]], nets[3], name[nets[3]]
    )
}

fn board(parts: &[String]) -> pcbcraft::board::Board {
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND") (net 2 "A") (net 3 "B")
  {}
  (gr_rect (start 0 0) (end 40 40) (layer "Edge.Cuts") (stroke (width 0.1))))"#,
        parts.join("\n  ")
    );
    kicad::parse(&text).unwrap().0
}

fn courtyards(b: &pcbcraft::board::Board) -> usize {
    drc::check(b).count("courtyard")
}

#[test]
fn a_part_stands_inside_a_frame_with_no_courtyard() {
    let b = board(&[frame("", [1, 1, 1, 1]), small("R1", 20.0, 20.0), small("R2", 6.5, 20.0)]);
    let f = b.parts.iter().find(|q| q.refdes == "FRAME1").unwrap();
    let h = f.abs_hollow().expect("pads of one net round an empty middle make a frame");
    assert!((h.w() - 25.5).abs() < 1e-6 && (h.h() - 25.5).abs() < 1e-6, "{h:?}");
    // R1 in the middle is inside; R2 on the left wall is on the frame.
    let v = drc::check(&b);
    let on: Vec<&str> = v.violations.iter().filter(|x| x.kind == "courtyard").map(|x| x.what.as_str()).collect();
    assert_eq!(on.len(), 1, "{on:?}");
    assert!(on[0].contains("R2") && on[0].contains("FRAME1"), "{on:?}");
    assert!(room::standing_in_the_way(&b).iter().all(|&i| b.parts[i].refdes != "R1"), "what stands inside a frame is not in its way");
    // room finds places inside the frame.
    let i = b.parts.iter().position(|q| q.refdes == "R2").unwrap();
    let found = room::find(&b, &b.parts[i], Some(i), &room::Params { near: Pt::new(20.0, 26.0), count: 3, within: 3.0, step: 0.25, rots: vec![0.0, 90.0], apart: 0.5, pad: None, clear: Vec::new() });
    assert!(!found.spots.is_empty(), "refused: courtyard {}, copper {}", found.courtyard, found.copper);
}

#[test]
fn pads_of_several_nets_or_a_whole_courtyard_make_no_frame() {
    // A chip with no courtyard has pads of several nets round its body: parts do not go under it.
    let b = board(&[frame("", [1, 2, 3, 1]), small("R1", 20.0, 20.0)]);
    assert!(b.parts[0].hollow.is_none());
    assert_eq!(courtyards(&b), 1);
    // A courtyard drawn whole is taken at its word, as KiCad's own check takes it.
    let b = board(&[frame(r#"(fp_rect (start -15.25 -15.25) (end 15.25 15.25) (layer "F.CrtYd") (stroke (width 0.05)))"#, [1, 1, 1, 1]), small("R1", 20.0, 20.0)]);
    assert!(b.parts[0].hollow.is_none());
    assert_eq!(courtyards(&b), 1);
}

#[test]
fn a_courtyard_drawn_as_a_ring_is_a_frame() {
    let ring = r#"(fp_rect (start -15.25 -15.25) (end 15.25 15.25) (layer "F.CrtYd") (stroke (width 0.05)))
    (fp_line (start -12.5 -12.5) (end 12.5 -12.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (fp_line (start 12.5 -12.5) (end 12.5 12.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (fp_line (start 12.5 12.5) (end -12.5 12.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (fp_line (start -12.5 12.5) (end -12.5 -12.5) (layer "F.CrtYd") (stroke (width 0.05)))"#;
    let mut b = board(&[frame(ring, [1, 2, 3, 1]), small("R1", 20.0, 20.0)]);
    let h = b.parts[0].abs_hollow().expect("the inner rectangle of the ring");
    assert!((h.w() - 25.0).abs() < 1e-6, "{h:?}");
    assert_eq!(courtyards(&b), 0);
    // Half on the ring: on the frame.
    b.parts[1].pos = Pt::new(8.0, 20.0);
    assert_eq!(courtyards(&b), 1);
}
