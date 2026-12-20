// SPDX-License-Identifier: Apache-2.0
//! A ball field that lies off the routing grid, at a pitch drawn in inches: the grid is set on
//! its balls, so that the via of a dog-bone stands in the very middle of four balls, where it
//! keeps its distance to all of them.

use pcbcraft::geom::Pt;
use pcbcraft::route::{self, RouteParams};
use pcbcraft::{drc, kicad};

const PITCH: f64 = 0.8001; // 31.5 mil
const AT: (f64, f64) = (12.033, 15.047);

/// A two-layer card with a 6 x 6 ball part (no balls in two corners) and a test pad on the back
/// for every ball, in two rows above and below it.
fn board() -> pcbcraft::board::Board {
    let mut nets = Vec::new();
    let mut balls = String::new();
    let mut pads = String::new();
    for row in 0..6 {
        for col in 0..6 {
            if (row, col) == (0, 0) || (row, col) == (5, 5) {
                continue;
            }
            nets.push(format!("S{}", nets.len() + 1));
            let k = nets.len();
            let n = k - 1;
            let (x, y) = (2.0 + (n % 17) as f64 * 1.2, if n < 17 { 4.0 } else { 26.0 });
            pads.push_str(&format!(
                r#"(footprint "tp" (layer "B.Cu") (at {x} {y}) (property "Reference" "TP{k}" (at 0 -1) (layer "B.SilkS")) (pad "1" smd circle (at 0 0) (size 0.6 0.6) (layers "B.Cu" "B.Mask") (net {k} "S{k}")))"#
            ));
            let (x, y) = ((col as f64 - 2.5) * PITCH, (row as f64 - 2.5) * PITCH);
            balls.push_str(&format!(r#"(pad "{}{}" smd circle (at {x:.4} {y:.4}) (size 0.4 0.4) (layers "F.Cu" "F.Mask" "F.Paste") (net {k} "S{k}"))"#, (b'A' + row as u8) as char, col + 1));
        }
    }
    let netlist: String = nets.iter().enumerate().map(|(i, s)| format!(r#"(net {} "{s}")"#, i + 1)).collect();
    let edge = |a: (f64, f64), b: (f64, f64)| format!(r#"(gr_line (start {} {}) (end {} {}) (layer "Edge.Cuts") (stroke (width 0.1)))"#, a.0, a.1, b.0, b.1);
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") {netlist}
  (footprint "bga" (layer "F.Cu") (at {} {}) (property "Reference" "U1" (at 0 -3) (layer "F.SilkS")) {balls})
  {pads} {} {} {} {})"#,
        AT.0,
        AT.1,
        edge((0.0, 0.0), (24.0, 0.0)),
        edge((24.0, 0.0), (24.0, 30.0)),
        edge((24.0, 30.0), (0.0, 30.0)),
        edge((0.0, 30.0), (0.0, 0.0)),
    );
    let (mut b, _) = kicad::parse(&text).unwrap();
    b.rules.track_width = 0.1;
    b.rules.clearance = 0.1;
    // A via of 0.45 mm keeps 0.14 mm from the four balls round the middle; 0.05 mm off it, it
    // comes nearer to one of them than the 0.1 mm a covered via keeps from a pad.
    b.rules.via_dia = 0.45;
    b.rules.via_drill = 0.2;
    b.rules.hole_clearance = 0.1;
    b.rules.edge_clearance = 0.3;
    b
}

#[test]
fn a_ball_field_off_the_grid_gets_its_dog_bones_in_the_middle_of_four_balls() {
    let mut b = board();
    route::route(&mut b, &RouteParams::default(), &mut |_, _| true);
    let check = drc::check(&b);
    assert_eq!(check.count("clearance"), 0, "{:?}", check.violations.iter().find(|v| v.kind == "clearance"));
    assert_eq!(check.count("via_pad"), 0, "{:?}", check.violations.iter().find(|v| v.kind == "via_pad"));
    assert_eq!(check.missing_links(), 0, "open: {:?}", check.unconnected);
    // Every via with balls on all sides stands in the middle of four of them (an empty corner
    // of the field is room of another kind).
    let half = 2.0 * PITCH + 0.01;
    let among: Vec<Pt> = b.vias.iter().map(|v| v.pos).filter(|p| (p.x - AT.0).abs() < half && (p.y - AT.1).abs() < half).collect();
    assert!(!among.is_empty(), "no via among the balls");
    for p in &among {
        let (u, w) = ((p.x - AT.0) / PITCH, (p.y - AT.1) / PITCH);
        // The balls stand at half a pitch from the part's middle, the middles of four at whole ones.
        let off = (u - u.round()).abs().max((w - w.round()).abs()) * PITCH;
        assert!(off < 0.005, "via at ({:.3}, {:.3}) is {off:.3} mm off the middle of four balls", p.x, p.y);
    }
}
