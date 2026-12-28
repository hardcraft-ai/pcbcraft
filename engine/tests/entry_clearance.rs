// SPDX-License-Identifier: Apache-2.0
//! The way out of a fine pin whose straight piece is laid before routing: the pin's escape goes
//! on from the end of that piece (PCB-542).

use pcbcraft::board::NetClass;
use pcbcraft::route::{self, RouteParams, Router};
use pcbcraft::{drc, entries, kicad};

/// A chip with two rows of pins of 0.2 mm at 0.4 mm, each joined to a pad further out. The first
/// pin's net has a class of 0.35 mm, wider than its pin; the pin after it is left out, so that
/// there is room for the first one's via.
fn board() -> pcbcraft::board::Board {
    let mut nets = String::new();
    let (mut pins, mut far) = (String::new(), String::new());
    for i in (0..10).filter(|&i| i != 1) {
        let (side, row) = if i < 5 { (-1.0, i) } else { (1.0, i - 5) };
        let (x, y) = (side * 2.0, row as f64 * 0.4 - 0.8);
        let n = i + 1;
        nets += &format!("(net {n} \"N{n}\") ");
        pins += &format!(r#"(pad "{n}" smd rect (at {x} {y}) (size 0.8 0.2) (layers "F.Cu" "F.Mask") (net {n} "N{n}"))"#);
        far += &format!(
            r#"(footprint "t" (layer "F.Cu") (at {} {}) (property "Reference" "TP{n}" (at 0 -2) (layer "F.SilkS")) (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net {n} "N{n}")))"#,
            10.0 + side * 7.0,
            4.0 + row as f64 * 3.0
        );
    }
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) (net 0 "") {nets}
  (gr_rect (start 0 0) (end 20 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "chip" (layer "F.Cu") (at 10 10) (property "Reference" "U1" (at 0 -3) (layer "F.SilkS")) {pins}) {far})"#
    );
    let mut b = kicad::parse(&text).unwrap().0;
    b.rules.clearance = 0.2;
    b.rules.track_width = 0.2;
    let class = |name: &str, w: f64| NetClass { name: name.into(), clearance: 0.2, track_width: w, via_dia: 0.5, via_drill: 0.3 };
    b.classes = vec![class("Default", 0.2), class("Wide", 0.35)];
    b.net_class = (0..b.nets.len()).map(|n| usize::from(n == 1)).collect();
    b
}

#[test]
fn an_escape_goes_on_from_the_piece_laid_out_of_its_pin() {
    let mut b = board();
    let pieces = entries::stubs(&b, &[], 0.3);
    let neck = pieces.iter().find(|t| t.net == 1).expect("the wide net's pin has its piece").clone();
    assert!(neck.width < 0.35, "a neck: {}", neck.width);
    b.tracks = pieces.clone();
    let p = RouteParams { grid: 0.1, ..Default::default() };
    let escapes = Router::new(&b, &p).escapes();
    let mut looked_at = 0;
    for (tracks, via) in &escapes {
        let piece = pieces.iter().find(|t| t.net == via.net).expect("every pin has its piece");
        for t in tracks {
            looked_at += 1;
            assert!(t.a.dist(piece.a) > 0.3 && t.b.dist(piece.a) > 0.3, "net {}: {t:?} lies over the piece {piece:?}", via.net);
        }
    }
    assert!(looked_at > 0 && escapes.iter().any(|e| e.1.net == 1), "the wide net's pin has an escape");
    route::route(&mut b, &p, &mut |_, _| true);
    let c = drc::check(&b);
    assert_eq!(c.count("clearance"), 0, "{:?}", c.violations);
}
