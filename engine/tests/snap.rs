// SPDX-License-Identifier: Apache-2.0
//! Parts snapped to the routing grid: a part whose pads stand off the grid moves by less than
//! half a step so that their middles stand on its points; a locked part, a part that would come
//! onto another and a part with locked copper on its pads stay.

use pcbcraft::kicad;
use pcbcraft::place::snap_to_grid;

/// Three parts of 0.5 mm pitch with pads 0.25 mm across: U1 a little off the 0.1 mm grid, U2 the
/// same but locked, U3 off the grid with its courtyard touching U4's on the side it would move to.
fn board() -> pcbcraft::board::Board {
    let part = |r: &str, x: f64, y: f64, locked: bool| {
        let pins: String = (0..6).map(|i| format!(r#"(pad "{}" smd rect (at {} 0) (size 0.25 0.8) (layers "F.Cu" "F.Mask") (net 1 "A"))"#, i + 1, -1.25 + 0.5 * i as f64)).collect::<Vec<_>>().join("\n");
        format!(
            r#"(footprint "IC" (layer "F.Cu") {} (at {x} {y}) (property "Reference" "{r}" (at 0 -2) (layer "F.SilkS"))
  (fp_rect (start -1.6 -0.6) (end 1.6 0.6) (layer "F.CrtYd") (stroke (width 0.05)))
  {pins})"#,
            if locked { "(locked yes)" } else { "" }
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  {}
  {}
  {}
  (footprint "BLOCK" (layer "F.Cu") (at 30.0 20.0) (property "Reference" "U4" (at 0 -2) (layer "F.SilkS"))
    (fp_rect (start -1.6 -0.6) (end 1.6 0.6) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at 0 0) (size 1.5 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (gr_rect (start 0 0) (end 40 30) (layer "Edge.Cuts") (stroke (width 0.1))))"#,
        part("U1", 10.03, 10.02, false),
        part("U2", 10.03, 15.02, true),
        part("U3", 20.05, 20.0, false),
    );
    kicad::parse(&text).unwrap().0
}

fn on_grid(b: &pcbcraft::board::Board, r: &str, g: f64) -> usize {
    let i = b.parts.iter().position(|q| q.refdes == r).unwrap();
    let on = |v: f64| ((v / g).round() * g - v).abs() < 1e-4;
    b.abs_pads().iter().filter(|ap| ap.part == i && on(ap.shape.c.x) && on(ap.shape.c.y)).count()
}

#[test]
fn small_pads_come_onto_the_routing_grid_and_locked_parts_stay() {
    let mut b = board();
    let u2_before = b.parts[1].pos;
    assert_eq!(on_grid(&b, "U1", 0.1), 0);
    let s = snap_to_grid(&mut b, 0.1, None);
    assert_eq!(on_grid(&b, "U1", 0.1), 6, "every pad of U1 on the grid: {s:?}");
    let u1 = b.parts.iter().find(|q| q.refdes == "U1").unwrap();
    assert!((u1.pos.x - 10.0).abs() < 0.051 && (u1.pos.y - 10.0).abs() < 0.051, "moved by less than half a step: {:?}", u1.pos);
    assert_eq!(b.parts[1].pos, u2_before, "the locked part stays");
    assert_eq!(on_grid(&b, "U2", 0.1), 0);
    // U3's pads stand at x = 18.8 + 0.5 k: on the grid already, and it stays.
    assert_eq!(on_grid(&b, "U3", 0.1), 6);
    assert!(s.on_after > s.on_before && s.moved >= 1, "{s:?}");
}

#[test]
fn a_part_that_would_come_onto_another_stays() {
    let mut b = board();
    // U3 off the grid by +0.03 with U4's courtyard touching its right side: snapping moves it
    // by -0.03, away from U4, so it may.
    let i = b.parts.iter().position(|q| q.refdes == "U3").unwrap();
    let j = b.parts.iter().position(|q| q.refdes == "U4").unwrap();
    b.parts[i].pos.x = 20.08;
    b.parts[j].pos.x = 20.08 + 3.2;
    snap_to_grid(&mut b, 0.1, None);
    assert!((b.parts[i].pos.x - 20.05).abs() < 1e-9, "{:?}", b.parts[i].pos);
    // Off by -0.03 with U4 touching on the right: snapping would move it by +0.03 onto U4.
    b.parts[i].pos.x = 20.02;
    b.parts[j].pos.x = 20.02 + 3.2;
    snap_to_grid(&mut b, 0.1, None);
    assert!((b.parts[i].pos.x - 20.02).abs() < 1e-9, "U3 stays where moving would bring it onto U4: {:?}", b.parts[i].pos);
}

/// A part with large pads only is snapped too (GitHub #25): a track meets a pad that stands off
/// the grid through a short piece at a slant. Only the parts named move when some are named, and
/// a part with locked copper on a pad stays.
#[test]
fn large_pads_are_snapped_too_and_locked_copper_holds_its_part() {
    let mut b = board();
    let j = b.parts.iter().position(|q| q.refdes == "U4").unwrap();
    b.parts[j].pos = pcbcraft::geom::Pt::new(30.03, 24.96);
    let only = [j];
    let s = snap_to_grid(&mut b, 0.1, Some(&only));
    assert_eq!((s.moved, s.pads, s.on_after), (1, 1, 1), "{s:?}");
    assert!((b.parts[j].pos.x - 30.0).abs() < 1e-9 && (b.parts[j].pos.y - 25.0).abs() < 1e-9, "{:?}", b.parts[j].pos);
    assert_eq!(on_grid(&b, "U1", 0.1), 0, "U1 was not named and stays");
    // Locked copper that ends on the pad holds the part.
    b.parts[j].pos = pcbcraft::geom::Pt::new(30.03, 24.96);
    b.tracks.push(pcbcraft::board::Track { a: pcbcraft::geom::Pt::new(30.03, 24.96), b: pcbcraft::geom::Pt::new(33.0, 24.96), width: 0.2, layer: 0, net: 1, locked: true });
    let s = snap_to_grid(&mut b, 0.1, Some(&only));
    assert_eq!((s.moved, s.held), (0, 1), "{s:?}");
    // Copper that is not locked stays where it lay, and the part moves: told.
    b.tracks[0].locked = false;
    let s = snap_to_grid(&mut b, 0.1, Some(&only));
    assert_eq!((s.moved, s.with_copper), (1, 1), "{s:?}");
    assert!(pcbcraft::place::snap_lines(&s, 0.1).iter().any(|l| l.contains("copper")), "{:?}", pcbcraft::place::snap_lines(&s, 0.1));
}
