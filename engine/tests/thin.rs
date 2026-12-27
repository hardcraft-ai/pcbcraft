// SPDX-License-Identifier: Apache-2.0
//! A board routed with its default class thin, and widened after (PCB-219).

use pcbcraft::{drc, kicad, thin};

/// Two rows of `n` pins at 0.4 mm that face each other, each pin joined to the one across, and a
/// USB pair beside them. The class is 0.2/0.2.
fn board() -> pcbcraft::board::Board {
    let names = ["A", "B", "C", "USB_DP", "USB_DM"];
    let nets: String = names.iter().enumerate().map(|(i, n)| format!(r#"(net {} "{n}") "#, i + 1)).collect();
    let row = |r: &str, x: f64| {
        let pins: String = names.iter().enumerate().map(|(i, n)| format!(r#"(pad "{}" smd rect (at 0 {}) (size 0.8 0.2) (layers "F.Cu" "F.Mask") (net {} "{n}"))"#, i + 1, i as f64 * 0.4 - 0.8, i + 1)).collect();
        format!(r#"(footprint "row" (layer "F.Cu") (at {x} 5) (property "Reference" "{r}" (at 0 -3) (layer "F.SilkS")) {pins})"#)
    };
    let tracks: String = (0..names.len()).map(|i| { let y = 5.0 + i as f64 * 0.4 - 0.8; format!(r#"(segment (start 5 {y}) (end 15 {y}) (width 0.1) (layer "F.Cu") (net {}))"#, i + 1) }).collect();
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) (net 0 "") {nets}
  (gr_rect (start 0 0) (end 20 10) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts")) {} {} {tracks})"#,
        row("J1", 5.0),
        row("J2", 15.0)
    );
    kicad::parse(&text).unwrap().0
}

#[test]
fn the_width_is_the_projects_least_or_the_fabs_and_never_under_a_tenth() {
    let mut b = board();
    assert_eq!(thin::width(&b, None), Some(0.127));
    assert_eq!(thin::width(&b, Some(0.09)), Some(0.1));
    b.rules.min_track = 0.15;
    assert_eq!(thin::width(&b, Some(0.09)), Some(0.15), "the project's own word goes before the fab's");
    b.rules.min_track = 0.2;
    assert_eq!(thin::width(&b, Some(0.09)), None, "a project that allows nothing thinner is left alone");
}

#[test]
fn pairs_and_matched_nets_keep_their_width_and_the_classes_come_back() {
    let mut b = board();
    let of = |b: &pcbcraft::board::Board, n: &str| b.class_of((0..b.nets.len()).find(|&i| b.net_name(i) == n).unwrap());
    let was = thin::thin(&mut b, 0.1, &["C".into()]);
    for (net, w) in [("A", 0.1), ("B", 0.1), ("C", 0.2), ("USB_DP", 0.2), ("USB_DM", 0.2)] {
        assert_eq!(of(&b, net).track_width, w, "{net}");
        assert_eq!(of(&b, net).clearance, 0.2, "{net}: the clearance is not touched");
    }
    thin::grow_back(&mut b, was);
    for net in ["A", "C", "USB_DP"] {
        assert_eq!((of(&b, net).name.as_str(), of(&b, net).track_width), ("Default", 0.2), "{net}");
    }
    assert!(b.classes.is_empty());
}

#[test]
fn thin_tracks_grow_back_to_their_class_and_keep_clear() {
    let mut b = board();
    let was = thin::thin(&mut b, 0.1, &[]);
    let before = drc::check(&b).faults();
    let r = thin::grow_back(&mut b, was);
    assert!(r.full_mm > 40.0, "{r:?}");
    let c = drc::check(&b);
    assert!(c.faults() <= before, "{:?}", c.violations);
    assert!(pcbcraft::widen::necks(&b).by_class.iter().all(|(_, narrow, _)| *narrow < 10.0));
}

/// A straight piece out of a pin is not laid across a large pad whose edge is near and whose
/// middle is far.
#[test]
fn a_piece_out_of_a_pin_keeps_clear_of_a_large_pad() {
    let text = r#"(kicad_pcb (version 20241229) (generator "test") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "j" (layer "F.Cu") (at 10 10) (property "Reference" "J1" (at 0 -3) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 0.5) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at -4 0) (size 1 0.5) (layers "F.Cu" "F.Mask") (net 2 "B"))
    (pad "" smd rect (at 5.7 0) (size 10 3) (layers "F.Cu" "F.Mask")))
  (footprint "t" (layer "F.Cu") (at 25 4) (property "Reference" "TP1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "B"))))"#;
    let mut b = kicad::parse(text).unwrap().0;
    b.tracks = pcbcraft::entries::stubs(&b, &[], 0.3);
    let c = drc::check(&b);
    assert_eq!(c.count("clearance"), 0, "{:?}", c.violations);
    assert!(b.tracks.iter().any(|t| t.net == 2), "the pin with room has its piece");
}
