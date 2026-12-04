// SPDX-License-Identifier: Apache-2.0
//! fiducial: marks for the assembly machine's camera, three a side in three corners, on the rails
//! of a panel when it has them.

use pcbcraft::geom::Pt;
use pcbcraft::{drc, fiducial, kicad};

fn part(r: &str, x: f64, y: f64, back: bool, n1: usize, n2: usize) -> String {
    let (side, layer) = if back { ("B", "B.Cu") } else { ("F", "F.Cu") };
    format!(
        r#"(footprint "R0603" (layer "{layer}") (at {x} {y}) (property "Reference" "{r}" (at 0 -1.5) (layer "{side}.Fab"))
    (fp_rect (start -1.5 -0.8) (end 1.5 0.8) (stroke (width 0.05) (type solid)) (fill no) (layer "{side}.CrtYd"))
    (pad "1" smd rect (at -0.8 0) (size 0.9 0.6) (layers "{layer}" "{side}.Mask") (net {n1} "A"))
    (pad "2" smd rect (at 0.8 0) (size 0.9 0.6) (layers "{layer}" "{side}.Mask") (net {n2} "B")))"#
    )
}

/// A board 30 × 20 with parts on both sides, one near the top left corner.
fn board() -> String {
    format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  {}
  {}
  {}
  (segment (start 10 10) (end 20 10) (width 0.2) (layer "F.Cu") (net 1) (uuid "a1"))
)"#,
        part("R1", 4.0, 3.5, false, 1, 2),
        part("R2", 15.0, 14.0, false, 1, 2),
        part("R3", 15.0, 6.0, true, 1, 2)
    )
}

fn add(text: &str, p: &fiducial::Params) -> (String, fiducial::Report) {
    let (b, mut doc) = kicad::parse(text).unwrap();
    let rep = fiducial::add(&b, &mut doc, p);
    (kicad::to_string(&b, &doc, &kicad::SaveOptions::default()), rep)
}

#[test]
fn three_marks_a_side_in_three_corners_kept_bare() {
    let (text, rep) = add(&board(), &fiducial::Params::default());
    assert_eq!(rep.added.len(), 6, "{:?}", rep.added);
    assert!(rep.short.is_empty() && !rep.on_rails);
    let (b, doc) = kicad::parse(&text).unwrap();
    for s in fiducial::status(&b, &doc, 3.0) {
        assert_eq!(s.fids.len(), 3);
        assert!(s.faults.is_empty(), "{:?}", s.faults);
        for f in &s.fids {
            assert!((f.dia - 1.0).abs() < 1e-9 && (f.mask - 2.0).abs() < 1e-9, "{f:?}");
            // At least the edge distance in, and off R1 by the top left corner.
            assert!(f.at.x >= 3.0 - 1e-9 && f.at.y >= 3.0 - 1e-9 && f.at.x <= 27.0 + 1e-9 && f.at.y <= 17.0 + 1e-9, "{f:?}");
        }
    }
    // Nothing for the BOM or the placement file, and copper kept off by the keep-outs.
    let fids: Vec<_> = b.parts.iter().filter(|q| q.refdes.starts_with("FID")).collect();
    assert!(fids.iter().all(|q| q.attrs.iter().any(|a| a == "exclude_from_bom") && q.attrs.iter().any(|a| a == "exclude_from_pos_files")));
    assert_eq!(b.keepouts.len(), 6);
    // The test board's one track joins no pads: its ends lead nowhere, and that is not the marks' doing.
    let chk = drc::check(&b);
    assert!(chk.violations.iter().all(|v| v.kind == "dangling"), "{:?}", chk.violations);
    // Once more: the board has its marks.
    let (_, again) = add(&text, &fiducial::Params::default());
    assert!(again.added.is_empty() && again.had == [3, 3]);
    // And away again, the file as it was.
    let (mut b, mut doc) = kicad::parse(&text).unwrap();
    assert_eq!(fiducial::remove(&mut b, &mut doc).len(), 6);
    let (b0, d0) = kicad::parse(&board()).unwrap();
    assert_eq!(kicad::to_string(&b, &doc, &kicad::SaveOptions::default()), kicad::to_string(&b0, &d0, &kicad::SaveOptions::default()));
}

#[test]
fn on_a_panel_the_marks_go_on_its_rails() {
    // Rails of 5 mm above and below a board, cut off by V-cuts as KiKit draws them.
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user) (41 "Cmts.User" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 40 30) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (gr_line (start -3 5) (end 43 5) (stroke (width 0.1) (type solid)) (layer "Cmts.User"))
  (gr_line (start -3 25) (end 43 25) (stroke (width 0.1) (type solid)) (layer "Cmts.User"))
  (gr_text "V-CUT" (at 46 5) (layer "Cmts.User") (effects (font (size 2 2))))
  (gr_text "V-CUT" (at 46 25) (layer "Cmts.User") (effects (font (size 2 2))))
  {}
)"#,
        part("R1", 20.0, 15.0, false, 1, 2)
    );
    let (out, rep) = add(&text, &fiducial::Params::default());
    assert!(rep.on_rails && rep.short.is_empty(), "{rep:?}");
    assert_eq!(rep.added.len(), 3, "the front only: {:?}", rep.added);
    for (_, at, _) in &rep.added {
        // The middle of a rail narrower than twice the edge distance.
        assert!((at.y - 2.5).abs() < 1e-9 || (at.y - 27.5).abs() < 1e-9, "{at:?}");
    }
    let (b, _) = kicad::parse(&out).unwrap();
    let pts: Vec<Pt> = rep.added.iter().map(|a| a.1).collect();
    assert!(!fiducial::symmetric(&pts, &b.bbox()));
}

#[test]
fn the_check_names_what_is_wrong() {
    let at = [Pt::new(5.0, 5.0), Pt::new(25.0, 5.0)];
    let (text, rep) = add(&board(), &fiducial::Params { at: at.to_vec(), front: Some(true), back: Some(false), ..Default::default() });
    assert_eq!(rep.added.len(), 2);
    let (b, doc) = kicad::parse(&text).unwrap();
    let [front, back] = fiducial::status(&b, &doc, 3.0);
    assert!(front.faults.iter().any(|f| f.contains("2 mark(s)")), "{:?}", front.faults);
    // The front's first mark stands on R1's pads.
    assert!(front.faults.iter().any(|f| f.contains("pad R1")), "{:?}", front.faults);
    assert!(back.needed && back.faults.iter().any(|f| f.contains("0 mark(s)")), "{:?}", back.faults);
    // Four marks at the corners of a rectangle lie alike turned round.
    let square = [Pt::new(3.0, 3.0), Pt::new(27.0, 3.0), Pt::new(3.0, 17.0), Pt::new(27.0, 17.0)];
    assert!(fiducial::symmetric(&square, &b.bbox()));
    assert!(!fiducial::symmetric(&square[..3], &b.bbox()));
}
