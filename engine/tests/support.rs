// SPDX-License-Identifier: Apache-2.0
//! What serves a chip is placed at the chip: a bypass capacitor by the supply pin it serves, even
//! when the supply net also runs to a connector across the board.

use pcbcraft::kicad;
use pcbcraft::place::{self, PlaceParams};

fn board() -> pcbcraft::board::Board {
    let part = |r: &str, x: f64, y: f64, locked: bool, pads: &str| {
        format!(
            r#"(footprint "p" (layer "F.Cu") {}(at {x} {y}) (property "Reference" "{r}" (at 0 -1.5) (layer "F.SilkS"))
              (fp_rect (start -1.5 -1.5) (end 1.5 1.5) (layer "F.CrtYd") (stroke (width 0.05))) {pads})"#,
            if locked { "(locked yes) " } else { "" }
        )
    };
    let pad = |n: &str, x: f64, net: usize, name: &str| format!(r#"(pad "{n}" smd rect (at {x} 0) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net {net} "{name}"))"#);
    let cap = |r: &str, x: f64, y: f64| {
        format!(
            r#"(footprint "Capacitor_SMD:C_0402_1005Metric" (layer "F.Cu") (at {x} {y}) (property "Reference" "{r}" (at 0 -1) (layer "F.SilkS")) (property "Value" "100n" (at 0 1) (layer "F.Fab"))
              (fp_rect (start -0.9 -0.45) (end 0.9 0.45) (layer "F.CrtYd") (stroke (width 0.05)))
              {} {})"#,
            pad("1", -0.5, 1, "+3V3"),
            pad("2", 0.5, 2, "GND")
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "+3V3") (net 2 "GND") (net 3 "SIG")
  {} {} {} {}
  (gr_rect (start 0 0) (end 60 40) (layer "Edge.Cuts") (stroke (width 0.1))))"#,
        part("U1", 15.0, 20.0, true, &(pad("1", -1.0, 1, "+3V3") + &pad("2", 0.0, 2, "GND") + &pad("3", 1.0, 3, "SIG"))),
        part("J1", 55.0, 20.0, true, &(pad("1", -1.0, 1, "+3V3") + &pad("2", 0.0, 2, "GND") + &pad("3", 1.0, 3, "SIG"))),
        cap("C1", 50.0, 35.0),
        cap("C2", 45.0, 5.0),
    );
    kicad::parse(&text).unwrap().0
}

fn gap(b: &pcbcraft::board::Board, r: &str) -> f64 {
    let u = b.parts.iter().find(|p| p.refdes == "U1").unwrap();
    let c = b.parts.iter().find(|p| p.refdes == r).unwrap();
    c.to_abs(c.pads[0].pos).dist(u.to_abs(u.pads[0].pos))
}

#[test]
fn bypass_capacitors_end_up_at_the_pin_they_serve() {
    let mut b = board();
    let ties = pcbcraft::support::ties(&b);
    assert_eq!(ties.len(), 2, "{ties:?}");
    place::place(&mut b, &PlaceParams::default(), &mut |_, _| true);
    for r in ["C1", "C2"] {
        assert!(gap(&b, r) <= pcbcraft::support::BYPASS, "{r} is {:.1} mm from U1.1", gap(&b, r));
    }
    assert!(pcbcraft::support::review(&b).is_empty(), "{:?}", pcbcraft::support::review(&b));
}
