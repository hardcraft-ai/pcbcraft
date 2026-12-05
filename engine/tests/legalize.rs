// SPDX-License-Identifier: Apache-2.0
//! A crowded board: placing leaves no part on another, also where a large part finds no free
//! place until smaller ones move aside. The annealing mostly sorts this small case out itself;
//! the test guards the end result, and loratemp_mcu (PCB-164) is where legalizing had to push.

use pcbcraft::place::{self, PlaceParams};
use pcbcraft::{drc, kicad};

/// A board of 40 x 30 mm whose upper part is taken by two locked blocks: what is left is a strip
/// 14 mm high, along which small capacitors stand 3 mm apart. A chip of 8 x 8 mm starts on the
/// block and has room only where some of the capacitors stand.
fn board() -> pcbcraft::board::Board {
    let cap = |i: usize, x: f64| {
        format!(
            r#"(footprint "C" (layer "F.Cu") (at {x} 7) (property "Reference" "C{i}" (at 0 -1) (layer "F.SilkS"))
  (fp_rect (start -1 -0.5) (end 1 0.5) (layer "F.CrtYd") (stroke (width 0.05)))
  (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu" "F.Mask") (net {} "N{}"))
  (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu" "F.Mask") (net 1 "GND")))"#,
            i + 1,
            i + 1
        )
    };
    let caps: String = (0..12).map(|i| cap(i + 1, 3.0 + 3.0 * i as f64)).collect::<Vec<_>>().join("\n");
    let nets: String = (0..12).map(|i| format!("(net {} \"N{}\")", i + 2, i + 2)).collect::<Vec<_>>().join(" ");
    let pins: String = (0..12).map(|i| format!(r#"(pad "{}" smd rect (at {} -3.5) (size 0.4 0.8) (layers "F.Cu" "F.Mask") (net {} "N{}"))"#, i + 1, -3.3 + 0.6 * i as f64, i + 2, i + 2)).collect::<Vec<_>>().join("\n");
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND") {nets}
  (footprint "BLOCK" (layer "F.Cu") (locked yes) (at 10 22) (property "Reference" "X1" (at 0 0) (layer "F.SilkS"))
    (fp_rect (start -10 -8) (end 10 8) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "GND")))
  (footprint "BLOCK" (layer "F.Cu") (locked yes) (at 30 22) (property "Reference" "X2" (at 0 0) (layer "F.SilkS"))
    (fp_rect (start -10 -8) (end 10 8) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "GND")))
  (footprint "QFN" (layer "F.Cu") (at 20 20) (property "Reference" "U1" (at 0 -5) (layer "F.SilkS"))
    (fp_rect (start -4 -4) (end 4 4) (layer "F.CrtYd") (stroke (width 0.05)))
    {pins}
    (pad "13" smd rect (at 0 0) (size 3 3) (layers "F.Cu" "F.Mask") (net 1 "GND")))
  {caps}
  (gr_rect (start 0 0) (end 40 30) (layer "Edge.Cuts") (stroke (width 0.1))))"#
    );
    kicad::parse(&text).unwrap().0
}

#[test]
fn a_large_part_pushes_small_ones_aside() {
    let mut b = board();
    place::place(&mut b, &PlaceParams::default(), &mut |_, _| true);
    let check = drc::check(&b);
    let u1 = b.parts.iter().find(|q| q.refdes == "U1").unwrap();
    let all: Vec<String> = b.parts.iter().map(|q| format!("{} {:.1},{:.1}", q.refdes, q.pos.x, q.pos.y)).collect();
    assert_eq!(check.count("courtyard"), 0, "U1 at {:?}; {all:?}", u1.pos);
}
