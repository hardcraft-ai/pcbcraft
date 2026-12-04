// SPDX-License-Identifier: Apache-2.0
//! diff: what changed on a board, gathered into places to show before and after.

use pcbcraft::{diff, kicad};

fn board(r2: (f64, f64), track: bool) -> String {
    let part = |r: &str, x: f64, y: f64| {
        format!(
            r#"(footprint "R0603" (layer "F.Cu") (at {x} {y}) (property "Reference" "{r}" (at 0 -1.5) (layer "F.Fab"))
    (fp_rect (start -1.5 -0.8) (end 1.5 0.8) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
    (pad "1" smd rect (at -0.8 0) (size 0.9 0.6) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at 0.8 0) (size 0.9 0.6) (layers "F.Cu" "F.Mask") (net 2 "B")))"#
        )
    };
    format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 60 40) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  {}
  {}
  {}
)"#,
        part("R1", 5.0, 5.0),
        part("R2", r2.0, r2.1),
        if track { r#"(segment (start 40 30) (end 45 30) (width 0.2) (layer "F.Cu") (net 1) (uuid "t1"))"# } else { "" }
    )
}

#[test]
fn each_change_is_a_place_and_a_far_move_two() {
    let (before, _) = kicad::parse(&board((10.0, 5.0), false)).unwrap();
    let (after, _) = kicad::parse(&board((30.0, 20.0), true)).unwrap();
    let d = diff::compare(&before, &after);
    // R2 left from one place and came to another; the new track is a third.
    assert_eq!(d.spots.len(), 3, "{:?}", d.spots);
    let all: Vec<String> = d.spots.iter().flat_map(|s| s.lines.clone()).collect();
    assert!(all.iter().any(|l| l.starts_with("R2 moved") && l.ends_with("(left from here)")), "{all:?}");
    assert!(all.iter().any(|l| l.starts_with("R2 moved") && l.ends_with("(came here)")), "{all:?}");
    assert!(all.iter().any(|l| l == "A: copper 1 new"), "{all:?}");
    // Every place is shown with room around it, and at least so big.
    for s in &d.spots {
        assert!(s.view.w() >= 6.0 - 1e-9 && s.view.h() >= 6.0 - 1e-9);
        assert!(s.view.lo.x <= s.area.lo.x && s.view.hi.y >= s.area.hi.y);
    }
    let page = diff::html(&d, &before, &after, "HEAD", "work");
    assert_eq!(page.matches(r#"class="spot" id="#).count(), 3);
    assert!(page.contains(r##"<use href="#was"/>"##) && page.contains(r##"<use href="#now"/>"##));
    // The same board twice: nothing.
    assert!(diff::compare(&before, &before).spots.is_empty());
}
