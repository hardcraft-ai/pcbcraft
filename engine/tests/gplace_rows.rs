// SPDX-License-Identifier: Apache-2.0
//! Placing on the GPU on a board that is laid out already (PCB-511): what stands in regular rows
//! stays, an outline of old arcs or curves is read whole, a cut-out is no room for parts, and a
//! part too large for any other spot goes back to where it stood.

use pcbcraft::gplace::{legal::legalize, rows, Problem};
use pcbcraft::{crowd, kicad};

fn part(r: &str, lib: &str, x: f64, y: f64, half: f64, nets: (usize, usize)) -> String {
    let d = half * 0.6;
    format!(
        r#"(footprint "{lib}" (layer "F.Cu") (at {x} {y}) (property "Reference" "{r}" (at 0 0) (layer "F.SilkS"))
  (fp_rect (start -{half} -{half}) (end {half} {half}) (layer "F.CrtYd") (stroke (width 0.05)))
  (pad "1" smd rect (at -{d} 0) (size 0.5 0.5) (layers "F.Cu") (net {} "N{}"))
  (pad "2" smd rect (at {d} 0) (size 0.5 0.5) (layers "F.Cu") (net {} "N{}")))"#,
        nets.0, nets.0, nets.1, nets.1
    )
}

fn board(parts: &str, outline: &str) -> pcbcraft::board::Board {
    let nets: String = (1..40).map(|i| format!("(net {i} \"N{i}\")")).collect();
    kicad::parse(&format!(r#"(kicad_pcb (version 20171130) (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user)) (net 0 "") {nets} {parts} {outline})"#)).unwrap().0
}

const RECT: &str = r#"(gr_rect (start 0 0) (end 100 60) (layer "Edge.Cuts") (width 0.1))"#;

#[test]
fn rows_stay_and_chance_does_not_make_one() {
    let mut p = String::new();
    // A keyboard's keys in staggered columns, each with its diode; five resistors in a line.
    for c in 0..4 {
        for r in 0..2 {
            let (x, y) = (10.0 + 19.05 * c as f64, 12.0 + 19.05 * r as f64 + 2.3 * c as f64);
            p += &part(&format!("SW{c}{r}"), "KEY", x, y, 7.0, (1 + c, 10 + 2 * c + r));
            p += &part(&format!("D{c}{r}"), "DIODE", x + 8.5, y, 0.8, (10 + 2 * c + r, 20 + r));
        }
    }
    for i in 0..5 {
        p += &part(&format!("R{i}"), "R", 85.0, 10.0 + 3.0 * i as f64, 0.7, (1, 2));
    }
    let mut b = board(&p, RECT);
    let names: Vec<&str> = rows::regular(&b).into_iter().map(|i| b.parts[i].refdes.as_str()).collect();
    assert_eq!(names.len(), 16, "{names:?}");
    assert!(names.iter().all(|n| n.starts_with("SW") || n.starts_with('D')));
    // The same parts beside the board, as a schematic's update leaves them, are no order to keep.
    for q in b.parts.iter_mut() {
        q.pos.x += 200.0;
    }
    assert!(rows::regular(&b).is_empty());
}

/// Corners rounded with KiCad 5's arcs (middle, start, angle) or with curves close the outline:
/// the middle of the board is open to parts, the cut-out in it and the corner are not.
#[test]
fn old_arcs_and_curves_close_the_outline() {
    let lines = r#"(gr_line (start 5 0) (end 95 0) (layer Edge.Cuts)) (gr_line (start 100 5) (end 100 55) (layer Edge.Cuts))
        (gr_line (start 95 60) (end 5 60) (layer Edge.Cuts)) (gr_line (start 0 55) (end 0 5) (layer Edge.Cuts))
        (gr_circle (center 30 30) (end 42 30) (layer Edge.Cuts))"#;
    let arcs = "(gr_arc (start 95 5) (end 95 0) (angle 90) (layer Edge.Cuts)) (gr_arc (start 95 55) (end 100 55) (angle 90) (layer Edge.Cuts))
        (gr_arc (start 5 55) (end 5 60) (angle 90) (layer Edge.Cuts)) (gr_arc (start 5 5) (end 5 0) (angle -90) (layer Edge.Cuts))";
    let curves = "(gr_curve (pts (xy 95 0) (xy 98 0) (xy 100 2) (xy 100 5)) (layer Edge.Cuts)) (gr_curve (pts (xy 100 55) (xy 100 58) (xy 98 60) (xy 95 60)) (layer Edge.Cuts))
        (gr_curve (pts (xy 5 60) (xy 2 60) (xy 0 58) (xy 0 55)) (layer Edge.Cuts)) (gr_curve (pts (xy 0 5) (xy 0 2) (xy 2 0) (xy 5 0)) (layer Edge.Cuts))";
    // With a gap in it nothing is inside: the lines alone are kept clear of.
    for (corners, closed) in [(arcs, true), (curves, true), ("", false)] {
        let b = board(&part("U1", "U", 70.0, 30.0, 2.0, (1, 2)), &format!("{lines} {corners}"));
        let bb = b.bbox();
        assert!((bb.w() - 100.0).abs() < 0.01 && (bb.h() - 60.0).abs() < 0.01, "{bb:?}");
        let pr = Problem::from_board(&b, 1.0);
        let over = |x: f32, y: f32| pr.block_overlap(0, [x, y], 0, pr.blocks.len()) > 0.0;
        assert!(!over(70.0, 30.0), "the middle, closed {closed}");
        if closed {
            assert!(over(30.0, 30.0), "the cut-out");
            assert!(over(3.6, 3.6), "the corner");
        }
    }
}

#[test]
fn a_part_with_no_other_room_goes_back() {
    let b = board(&(part("U1", "BIG", 50.0, 30.0, 31.0, (1, 2)) + &part("R1", "R", 5.0, 5.0, 1.0, (1, 2))), RECT);
    let pr = Problem::from_board(&b, 1.0);
    let (mut pos, _) = pr.read(&b);
    pos[0] = [40.0, 30.0];
    let legal = legalize(&pr, &mut pos, &[1, 0]);
    assert_eq!(legal.back, vec![0], "{}", legal.words(&pr));
    assert!(legal.stuck.is_empty());
    assert_eq!(pos[0], pr.start[0]);
}

/// Wires that want through where the pins are cost more than the same wires over open board.
#[test]
fn crowded_where_pins_and_wires_meet() {
    let ends = part("J1", "J", 10.0, 30.0, 1.0, (1, 2)) + &part("J2", "J", 90.0, 30.0, 1.0, (1, 2));
    let mids = |y: f64| (0..8).map(|i| part(&format!("C{i}"), "C", 40.0 + 2.5 * i as f64, y, 1.0, (10 + i, 10 + i))).collect::<String>();
    let (through, beside) = (crowd::crowd(&board(&(ends.clone() + &mids(30.0)), RECT)), crowd::crowd(&board(&(ends + &mids(50.0)), RECT)));
    assert!(through > 1.5 * beside && beside > 0.0, "{through} {beside}");
}
