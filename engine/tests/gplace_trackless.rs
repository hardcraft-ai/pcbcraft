// SPDX-License-Identifier: Apache-2.0
//! Pads keep out of areas no track may enter, and nets on their own side of them (PCB-518).

use pcbcraft::gplace::legal::legalize;
use pcbcraft::gplace::trackless::{boxes_of, unreached};
use pcbcraft::gplace::Problem;
use pcbcraft::geom::Pt;
use pcbcraft::kicad;

/// 60 x 30 mm, cut in two by a gap no track may enter at x 28..32, parts allowed. JL and JR stay,
/// one on each side; four small parts on each one's net; an isolator of 8 mm row to row.
fn board(at: impl Fn(&str, f64, f64) -> (f64, f64, f64)) -> pcbcraft::board::Board {
    let mut s = String::from("(kicad_pcb (version 20240108) (generator \"t\") (general (thickness 1.6)) (paper \"A4\") (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal) (44 \"Edge.Cuts\" user) (47 \"F.CrtYd\" user)) (setup) (net 0 \"\") (net 1 \"HV\") (net 2 \"LV\") (net 3 \"H2\") (net 4 \"L2\")\n (gr_rect (start 0 0) (end 60 30) (layer \"Edge.Cuts\") (stroke (width 0.1)))\n (zone (net 0) (net_name \"\") (layers \"F.Cu\" \"B.Cu\") (hatch edge 0.5) (keepout (tracks not_allowed) (vias not_allowed) (pads not_allowed) (copperpour not_allowed) (footprints allowed)) (polygon (pts (xy 28 -1) (xy 32 -1) (xy 32 31) (xy 28 31))))\n");
    let mut part = |r: &str, x: f64, y: f64, half: f64, a: (usize, &str), b: (usize, &str)| {
        let (x, y, rot) = at(r, x, y);
        s += &format!(
            " (footprint \"R\" (layer \"F.Cu\") {} (at {x} {y} {rot}) (property \"Reference\" \"{r}\" (at 0 0) (layer \"F.SilkS\")) (fp_rect (start {} -0.8) (end {} 0.8) (layer \"F.CrtYd\") (stroke (width 0.05)))\n  (pad \"1\" smd rect (at {} 0 {rot}) (size 0.8 0.9) (layers \"F.Cu\") (net {} \"{}\")) (pad \"2\" smd rect (at {half} 0 {rot}) (size 0.8 0.9) (layers \"F.Cu\") (net {} \"{}\")))\n",
            if r.starts_with('J') { "(locked yes)" } else { "" }, -half - 0.7, half + 0.7, -half, a.0, a.1, b.0, b.1
        );
    };
    part("JL", 5.0, 15.0, 0.8, (1, "HV"), (3, "H2"));
    part("JR", 55.0, 15.0, 0.8, (2, "LV"), (4, "L2"));
    for k in 0..4 {
        part(&format!("H{k}"), 10.0 + 3.5 * k as f64, 8.0, 0.8, (1, "HV"), (3, "H2"));
        part(&format!("L{k}"), 38.0 + 3.5 * k as f64, 8.0, 0.8, (2, "LV"), (4, "L2"));
    }
    part("U1", 30.0, 20.0, 4.0, (3, "H2"), (4, "L2"));
    s += ")\n";
    kicad::parse(&s).unwrap().0
}

fn legal(mut b: pcbcraft::board::Board) -> pcbcraft::board::Board {
    let pr = Problem::from_board(&b, 1.0);
    let mut pos = pr.start.clone();
    let mut turn = vec![0; pr.np];
    let done = legalize(&pr, &mut pos, &turn);
    assert!(done.stuck.is_empty() && done.away == 0, "{done:?}");
    for (i, r) in done.turned {
        turn[i] = r;
    }
    pr.apply(&mut b, &pos, &turn);
    b
}

#[test]
fn pads_no_track_reaches_are_counted() {
    assert_eq!(unreached(&board(|_, x, y| (x, y, 0.0))), 0);
    // One in the gap with both pads, one wholly on the wrong side: its two pads are cut off.
    assert_eq!(unreached(&board(|r, x, y| if r == "H0" { (30.0, 8.0, 0.0) } else { (x, y, 0.0) })), 2);
    assert_eq!(unreached(&board(|r, x, y| if r == "H0" { (52.0, 8.0, 0.0) } else { (x, y, 0.0) })), 2);
}

#[test]
fn parts_come_out_of_the_gap_and_over_to_their_side() {
    let b = legal(board(|r, x, y| match r {
        "H0" => (30.0, 8.0, 0.0),
        "H1" => (45.0, 22.0, 0.0),
        "L0" => (31.0, 12.0, 0.0),
        _ => (x, y, 0.0),
    }));
    assert_eq!(unreached(&b), 0);
}

#[test]
fn an_isolator_goes_across_the_gap_the_right_way_round() {
    // Wholly on one side, and turned with its sides changed over.
    for (x, rot) in [(45.0, 0.0), (30.0, 180.0), (12.0, 90.0)] {
        let b = legal(board(|r, a, y| if r == "U1" { (x, 20.0, rot) } else { (a, y, 0.0) }));
        assert_eq!(unreached(&b), 0, "from {x} at {rot}");
        let u = b.parts.iter().find(|p| p.refdes == "U1").unwrap();
        assert!((u.pos.x - 30.0).abs() < 2.1, "{:?}", u.pos);
    }
}

#[test]
fn a_slanting_area_closes_its_own_ground_only() {
    let slant = [Pt::new(0.0, 0.0), Pt::new(20.0, 20.0), Pt::new(18.0, 22.0), Pt::new(-2.0, 2.0)];
    let sum: f64 = boxes_of(&slant).iter().map(|b| b.area()).sum();
    assert!((60.0..110.0).contains(&sum), "{sum}: the area is 80 mm², the box round it 484");
    assert_eq!(boxes_of(&[Pt::new(0.0, 0.0), Pt::new(4.0, 0.0), Pt::new(4.0, 3.0), Pt::new(0.0, 3.0)]).len(), 1);
}
