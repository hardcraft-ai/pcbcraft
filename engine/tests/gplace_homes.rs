// SPDX-License-Identifier: Apache-2.0
//! Parts stand on the zone of their ground where it covers a part of the board only (PCB-516).

use pcbcraft::gplace::homes::{homes, SIDES};
use pcbcraft::gplace::legal::legalize;
use pcbcraft::gplace::Problem;
use pcbcraft::kicad;

/// 60 x 30 mm: GND's copper on the left, HV's on the right, ten parts on each net and one across.
fn board(split: f64, full: bool) -> pcbcraft::board::Board {
    let mut s = String::from("(kicad_pcb (version 20240108) (generator \"t\") (general (thickness 1.6)) (paper \"A4\") (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal) (44 \"Edge.Cuts\" user) (47 \"F.CrtYd\" user)) (setup) (net 0 \"\") (net 1 \"GND\") (net 2 \"HV\") (net 3 \"A\")\n (gr_rect (start 0 0) (end 60 30) (layer \"Edge.Cuts\") (stroke (width 0.1)))\n");
    let mut part = |r: String, x: f64, y: f64, a: (usize, &str), b: (usize, &str)| {
        s += &format!(
            " (footprint \"R\" (layer \"F.Cu\") (at {x} {y}) (property \"Reference\" \"{r}\" (at 0 0) (layer \"F.SilkS\")) (fp_rect (start -1.5 -0.8) (end 1.5 0.8) (layer \"F.CrtYd\") (stroke (width 0.05)))\n  (pad \"1\" smd rect (at -0.8 0) (size 0.8 0.9) (layers \"F.Cu\") (net {} \"{}\")) (pad \"2\" smd rect (at 0.8 0) (size 0.8 0.9) (layers \"F.Cu\") (net {} \"{}\")))\n",
            a.0, a.1, b.0, b.1
        );
    };
    for k in 0..10 {
        // Every part stands on the wrong side to begin with.
        part(format!("L{k}"), 35.0 + 2.0 * k as f64, 6.0, (1, "GND"), (3, "A"));
        part(format!("H{k}"), 5.0 + 2.0 * k as f64, 24.0, (2, "HV"), (3, "A"));
    }
    part("X1".into(), 30.0, 15.0, (1, "GND"), (2, "HV"));
    for (net, name, x0, x1) in [(1, "GND", 0.0, if full { 60.0 } else { split }), (2, "HV", if full { 0.0 } else { split }, 60.0)] {
        s += &format!(" (zone (net {net}) (net_name \"{name}\") (layer \"{}\") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes) (polygon (pts (xy {x0} 0) (xy {x1} 0) (xy {x1} 30) (xy {x0} 30))))\n", if net == 1 { "F.Cu" } else { "B.Cu" });
    }
    s += ")\n";
    kicad::parse(&s).unwrap().0
}

#[test]
fn parts_stand_on_the_copper_of_their_ground() {
    let b = board(30.0, false);
    let pr = Problem::from_board(&b, 1.0);
    let h = homes(&b, &|_| true);
    assert_eq!(h.nets, vec![(1, 10), (2, 10)], "{:?}", h.nets);
    // The one with a pin on each belongs to neither.
    let x = b.parts.iter().position(|p| p.refdes == "X1").unwrap();
    assert_eq!(h.of[x], 0);
    // Two parts of different homes on one side still keep apart.
    assert_ne!(pr.sides(0) & pr.sides(1) & SIDES, 0);
    let mut pos: Vec<[f32; 2]> = b.parts.iter().map(|p| { let c = p.center(); [c.x as f32, c.y as f32] }).collect();
    let legal = legalize(&pr, &mut pos, &vec![0; pr.np]);
    assert_eq!((legal.away, legal.stuck.len()), (0, 0), "{legal:?}");
    for (i, p) in b.parts.iter().enumerate().filter(|(i, _)| *i != x) {
        let left = p.refdes.starts_with('L');
        assert!(if left { pos[i][0] < 30.0 } else { pos[i][0] > 30.0 }, "{} at {:?}", p.refdes, pos[i]);
    }
}

#[test]
fn copper_everywhere_and_copper_too_small_hold_nobody() {
    let all = homes(&board(30.0, true), &|_| true);
    assert!(all.nets.is_empty() && all.walls.is_empty());
    // GND's ten parts do not fit in 2.5 mm of the board.
    let tight = homes(&board(2.5, false), &|_| true);
    assert!(tight.nets.iter().all(|n| n.0 == 2), "{:?}", tight.nets);
}
