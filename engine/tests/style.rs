// SPDX-License-Identifier: Apache-2.0
//! The style of a board's copper, scored against hand-routed boards: a run laid straight scores
//! better than the same link laid in a zigzag of right angles.

use pcbcraft::{kicad, style};

fn board(tracks: &str) -> String {
    format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (gr_rect (start 0 0) (end 30 20) (layer "Edge.Cuts") (width 0.1))
  (footprint "r" (layer "F.Cu") (at 5 10) (property "Reference" "R1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "r" (layer "F.Cu") (at 25 10) (property "Reference" "R2" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
{tracks})"#
    )
}

fn seg(a: (f64, f64), b: (f64, f64)) -> String {
    format!("  (segment (start {} {}) (end {} {}) (width 0.25) (layer \"F.Cu\") (net 1))\n", a.0, a.1, b.0, b.1)
}

#[test]
fn a_straight_run_scores_better_than_a_zigzag() {
    let (straight, _) = kicad::parse(&board(&seg((5.0, 10.0), (25.0, 10.0)))).unwrap();
    let mut zz = String::new();
    let pts = [(5.0, 10.0), (9.0, 10.0), (9.0, 14.0), (13.0, 14.0), (13.0, 6.0), (17.0, 6.0), (17.0, 14.0), (21.0, 14.0), (21.0, 10.0), (25.0, 10.0)];
    for w in pts.windows(2) {
        zz += &seg(w[0], w[1]);
    }
    let (zigzag, _) = kicad::parse(&board(&zz)).unwrap();
    let (s, z) = (style::measure(&straight), style::measure(&zigzag));
    assert_eq!(s.open, 0);
    assert_eq!(z.open, 0);
    assert!(s.score > z.score, "straight {} against zigzag {}", s.score, z.score);
    let fig = |st: &style::Style, k: &str| st.figures.iter().find(|f| f.key == k).map(|f| f.value).unwrap();
    assert!(fig(&z, "corners_per_100_links") > fig(&s, "corners_per_100_links"));
    assert!(fig(&z, "detour") > 2.0 && fig(&s, "detour") < 1.01);
    assert_eq!(style::bends(&zigzag, 30.0), 8);
}

#[test]
fn a_slanted_stub_bends_into_the_axes() {
    use pcbcraft::geom::Pt;
    use pcbcraft::route::octilinear_knee;
    let (a, b) = (Pt::new(47.55, 90.05), Pt::new(46.5, 90.6));
    let k = octilinear_knee(a, b).expect("a slant of 28 degrees bends");
    let deg = |p: Pt, q: Pt| (q.y - p.y).atan2(q.x - p.x).to_degrees().rem_euclid(45.0);
    for d in [deg(a, k), deg(k, b)] {
        assert!(!(1.0..44.0).contains(&d), "{d} degrees");
    }
    assert!(octilinear_knee(a, Pt::new(48.55, 91.05)).is_none(), "45 degrees is straight already");
    assert!(octilinear_knee(a, Pt::new(49.0, 90.05)).is_none(), "along an axis");
}
