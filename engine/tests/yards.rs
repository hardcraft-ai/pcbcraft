// SPDX-License-Identifier: Apache-2.0
//! The rule of the courtyards (a trial): apart, as KiCad checks them, or shared, where courtyards
//! may lie over one another and no pad or body of a part may stand on the courtyard of another.

use pcbcraft::gplace::problem::Problem;
use pcbcraft::{drc, kicad};

/// Two chip parts side by side, `gap` mm between what stands there (pads and drawn bodies); the
/// first keeps 0.25 mm of room round it, the second `room`.
fn board(gap: f64, room: f64) -> String {
    let part = |name: &str, x: f64, m: f64| {
        format!(
            r#"(footprint "chip" (layer "F.Cu") (at {x} 10) (property "Reference" "{name}" (at 0 -2) (layer "F.SilkS"))
    (fp_rect (start {} {}) (end {} {}) (layer "F.CrtYd") (stroke (width 0.05)))
    (fp_rect (start -0.5 -0.25) (end 0.5 0.25) (layer "F.Fab") (stroke (width 0.1)))
    (pad "1" smd rect (at -0.45 0) (size 0.5 0.6) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at 0.45 0) (size 0.5 0.6) (layers "F.Cu" "F.Mask") (net 2 "B")))"#,
            -0.7 - m,
            -0.3 - m,
            0.7 + m,
            0.3 + m
        )
    };
    format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  {}
  {})"#,
        part("R1", 10.0, 0.25),
        part("R2", 10.0 + 1.4 + gap, room)
    )
}

const SHARED: &str = r#"{"board": {"design_settings": {"rule_severities": {"courtyards_overlap": "ignore"}, "rules": {}}}}"#;
const APART: &str = r#"{"board": {"design_settings": {"rule_severities": {"courtyards_overlap": "error"}, "rules": {}}}}"#;

fn overlaps(text: &str, project: &str) -> usize {
    let (b, _) = kicad::from_texts(text, Some(project), None).unwrap();
    drc::check(&b).count("courtyard")
}

#[test]
fn the_core_is_the_pads_and_the_drawn_body() {
    let (b, _) = kicad::parse(&board(1.0, 0.25)).unwrap();
    let p = &b.parts[0];
    assert!((p.body.w() - 1.9).abs() < 1e-9 && (p.body.h() - 1.1).abs() < 1e-9, "{:?}", p.body);
    assert!((p.core.w() - 1.4).abs() < 1e-9 && (p.core.h() - 0.6).abs() < 1e-9, "{:?}", p.core);
    assert!(!b.rules.shared_yards);
}

#[test]
fn shared_courtyards_ask_for_the_larger_room_and_not_the_sum() {
    // 0.3 mm apart: the courtyards overlap by 0.2, each part clear of the other's courtyard.
    assert_eq!((overlaps(&board(0.3, 0.25), APART), overlaps(&board(0.3, 0.25), SHARED)), (1, 0));
    // 0.2 mm apart: a pad on the other's courtyard, by either rule a fault.
    assert_eq!((overlaps(&board(0.2, 0.25), APART), overlaps(&board(0.2, 0.25), SHARED)), (1, 1));
    // The courtyards clear of each other: no fault by either.
    assert_eq!((overlaps(&board(0.55, 0.25), APART), overlaps(&board(0.55, 0.25), SHARED)), (0, 0));
    // A part with 0.5 mm of room round it keeps that from its neighbour: the larger of the two.
    assert_eq!((overlaps(&board(0.4, 0.5), SHARED), overlaps(&board(0.55, 0.5), SHARED)), (1, 0));
    assert_eq!(overlaps(&board(0.7, 0.5), APART), 1);
}

#[test]
fn the_rule_is_kept_in_the_project() {
    let shared = kicad::project_with_yards(APART, true).unwrap();
    assert_eq!(overlaps(&board(0.3, 0.25), &shared), 0);
    let apart = kicad::project_with_yards(&shared, false).unwrap();
    assert_eq!(overlaps(&board(0.3, 0.25), &apart), 1);
    // A project that says nothing of its severities gets them.
    assert!(kicad::project_with_yards("{}", true).is_some_and(|t| t.contains("courtyards_overlap")));
    assert!(kicad::project_with_yards("not a project", true).is_none());
}

#[test]
fn the_gpu_packs_the_box_half_way_to_the_core() {
    let text = board(1.0, 0.25);
    let (apart, _) = kicad::from_texts(&text, Some(APART), None).unwrap();
    let (shared, _) = kicad::from_texts(&text, Some(SHARED), None).unwrap();
    let (a, s) = (Problem::from_board(&apart, 1.0), Problem::from_board(&shared, 1.0));
    let width = |p: &Problem| {
        let b = p.body_at(0, [0.0, 0.0], 0);
        (b[2] - b[0]) as f64
    };
    assert!((width(&a) - 1.9).abs() < 1e-4 && (width(&s) - 1.65).abs() < 1e-4, "{} {}", width(&a), width(&s));
}

#[test]
fn the_legalizer_holds_the_rule_between_unequal_courtyards() {
    // The second part keeps 2 mm of room round it. At 1.8 mm the boxes the GPU packs, half way to
    // the cores, clear each other with their room, and the first part still stands on the
    // second's courtyard: the legalizer moves one of them off it.
    let (mut b, _) = kicad::from_texts(&board(1.8, 2.0), Some(SHARED), None).unwrap();
    assert_eq!(drc::check(&b).count("courtyard"), 1);
    let pr = Problem::from_board(&b, 0.0);
    let mut pos = pr.start.clone();
    let turn = vec![0u32; pr.np];
    let legal = pcbcraft::gplace::legal::legalize(&pr, &mut pos, &turn);
    pr.apply(&mut b, &pos, &turn);
    assert_eq!((legal.moved, drc::check(&b).count("courtyard")), (1, 0));
    // With courtyards apart the same two parts are moved until the courtyards clear each other.
    let (mut b, _) = kicad::from_texts(&board(1.8, 2.0), Some(APART), None).unwrap();
    let pr = Problem::from_board(&b, 0.0);
    assert!(pr.yards.is_empty());
    let mut pos = pr.start.clone();
    pcbcraft::gplace::legal::legalize(&pr, &mut pos, &turn);
    pr.apply(&mut b, &pos, &turn);
    assert_eq!(drc::check(&b).count("courtyard"), 0);
}
