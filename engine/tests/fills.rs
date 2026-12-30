// SPDX-License-Identifier: Apache-2.0
//! A pour that KiCad has filled joins what stands in it, and stays in the file for as long as the
//! copper around it is what it was poured around.

use pcbcraft::synth::{self, SynthParams};
use pcbcraft::{drc, kicad};

#[test]
fn a_filled_pour_joins_its_net() {
    let text = synth::board(&SynthParams { parts: 20, seed: 3, layers: 2, placed: true, ..Default::default() });
    let (bare, _) = kicad::parse(&text).unwrap();
    let gnd = bare.net_id("GND").expect("the made-up board has a ground net");
    let open_of = |b: &pcbcraft::board::Board| drc::check(b).unconnected.iter().filter(|(n, _)| *n == gnd).map(|(_, k)| *k).sum::<usize>();
    assert!(open_of(&bare) > 0, "ground starts out unrouted");

    // A ground zone on the front over the whole board: drawn only, then with the pour in it.
    let bb = bare.bbox();
    let ring = format!("(xy {} {}) (xy {} {}) (xy {} {}) (xy {} {})", bb.lo.x - 5.0, bb.lo.y - 5.0, bb.hi.x + 5.0, bb.lo.y - 5.0, bb.hi.x + 5.0, bb.hi.y + 5.0, bb.lo.x - 5.0, bb.hi.y + 5.0);
    let zone = |fill: &str| format!("  (zone (net {gnd}) (net_name \"GND\") (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-00000000f111\") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes) (polygon (pts {ring})){fill})\n)");
    let with = |fill: &str| {
        let body = text.trim_end().strip_suffix(')').unwrap();
        format!("{body}\n{}\n", zone(fill))
    };
    let (drawn, _) = kicad::parse(&with("")).unwrap();
    assert_eq!(open_of(&drawn), open_of(&bare), "a zone that is not poured joins nothing on an outer layer");

    let poured_text = with(&format!(" (filled_polygon (layer \"F.Cu\") (pts {ring}))"));
    let (mut poured, doc) = kicad::parse(&poured_text).unwrap();
    assert_eq!(poured.zones.iter().map(|z| z.fills.len()).sum::<usize>(), 1);
    // Parts on the back have no copper on the front for the pour to reach.
    let front_only = poured.parts.iter().all(|p| !p.back);
    if front_only {
        assert_eq!(open_of(&poured), 0, "everything of the net that stands in the pour is joined");
    } else {
        assert!(open_of(&poured) < open_of(&bare));
    }

    // Written back with the copper as it was, the pour stays; move a part and it goes.
    let same = kicad::to_string(&poured, &doc, &kicad::SaveOptions::default());
    assert!(same.contains("filled_polygon"));
    poured.parts[0].pos.x += 1.0;
    let moved = kicad::to_string(&poured, &doc, &kicad::SaveOptions::default());
    assert!(!moved.contains("filled_polygon"));
}

/// Two pads and a pour of their net: the pour ends on one pad (its corner inside the pad) and
/// covers the other. The two are joined; and a part moved far from the pour leaves it in the file.
#[test]
fn a_pour_that_ends_on_a_pad_joins_it_and_a_far_move_keeps_it() {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND") (net 2 "S")
  (footprint "tp" (layer "F.Cu") (at 0 0) (property "Reference" "TP1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu" "F.Mask") (net 1 "GND")))
  (footprint "tp" (layer "F.Cu") (at 10 0) (property "Reference" "TP2" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 2 2) (layers "F.Cu" "F.Mask") (net 1 "GND")))
  (footprint "tp" (layer "F.Cu") (at 40 30) (property "Reference" "TP3" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "S")))
  (footprint "tp" (layer "F.Cu") (at 45 30) (property "Reference" "TP4" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "S")))
  (zone (net 1) (net_name "GND") (layer "F.Cu") (uuid "00000000-0000-0000-0000-00000000f222") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes)
    (polygon (pts (xy 0.5 -3) (xy 13 -3) (xy 13 3) (xy 0.5 3)))
    (filled_polygon (layer "F.Cu") (pts (xy 0.5 -0.5) (xy 12 -3) (xy 12 3) (xy 0.5 0.5)))))"#;
    let (mut b, doc) = kicad::parse(text).unwrap();
    let gnd = b.net_id("GND").unwrap();
    let open = drc::check(&b).unconnected.iter().filter(|(n, _)| *n == gnd).map(|(_, k)| *k).sum::<usize>();
    assert_eq!(open, 0, "the pour's end lies in TP1's pad");
    let tp4 = b.parts.iter().position(|p| p.refdes == "TP4").unwrap();
    b.parts[tp4].pos.x += 2.0;
    let moved = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
    assert!(moved.contains("filled_polygon"), "a part moved far from the pour leaves its fill");
    let tp2 = b.parts.iter().position(|p| p.refdes == "TP2").unwrap();
    b.parts[tp2].pos.y += 1.0;
    let moved = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
    assert!(!moved.contains("filled_polygon"), "a part moved in the pour takes its fill away");
}

/// A plane poured round copper of the board as it was: a via of another net stood where the pour
/// has its clearance hole. The copper is taken up and routed anew, and the plane's own via comes
/// where that hole was. The old fill must not make the new via look as if it stood outside its
/// plane: it is the pad's only way to it, and the tidy after routing would take it away.
#[test]
fn copper_taken_up_takes_the_old_fill_with_it() {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND") (net 2 "S")
  (footprint "tp" (layer "F.Cu") (at 5 -2) (property "Reference" "TP1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "GND")))
  (footprint "tp" (layer "F.Cu") (at 15 -2) (property "Reference" "TP2" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "GND")))
  (via (at 5 0) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 2) (uuid "00000000-0000-0000-0000-0000000000a1"))
  (zone (net 1) (net_name "GND") (layer "B.Cu") (uuid "00000000-0000-0000-0000-00000000f333") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes)
    (polygon (pts (xy 0 -5) (xy 20 -5) (xy 20 5) (xy 0 5)))
    (filled_polygon (layer "B.Cu") (pts (xy 6 -5) (xy 20 -5) (xy 20 5) (xy 6 5)))))"#;
    let (mut b, _) = kicad::parse(text).unwrap();
    let gnd = b.net_id("GND").unwrap();
    b.drop_copper();
    assert!(b.zones.iter().all(|z| z.fills.is_empty()), "the fill was poured round copper that is gone");
    // The router's way down to the plane: a piece out of TP1 and a via where the old one stood.
    use pcbcraft::board::{Track, Via};
    use pcbcraft::geom::Pt;
    b.vias.push(Via { pos: Pt::new(5.0, 0.0), dia: 0.6, drill: 0.3, net: gnd, span: None, locked: false });
    b.tracks.push(Track { a: Pt::new(5.0, -2.0), b: Pt::new(5.0, 0.0), width: 0.25, layer: 0, net: gnd, locked: false });
    let taken = drc::drop_dangling(&mut b, &[gnd]);
    assert_eq!(taken, 0, "the via joins the pad to its plane");
    assert_eq!(b.vias.len(), 1);
}

/// Two pads of a net joined by a pour on the back through their vias, and a third pad beside one
/// of them: `route --link` lays the one track that is missing, and none along the pour (PCB-545).
#[test]
fn a_link_lays_no_track_where_a_pour_joins_already() {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "P")
  (gr_rect (start -5 -5) (end 45 15) (layer "Edge.Cuts") (stroke (width 0.05)))
  (footprint "tp" (layer "F.Cu") (at 0 0) (property "Reference" "TP1") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "P")))
  (footprint "tp" (layer "F.Cu") (at 40 0) (property "Reference" "TP2") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "P")))
  (footprint "tp" (layer "F.Cu") (at 0 5) (property "Reference" "TP3") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "P")))
  (segment (start 0 0) (end 2 0) (width 0.25) (layer "F.Cu") (net 1)) (segment (start 40 0) (end 38 0) (width 0.25) (layer "F.Cu") (net 1))
  (via (at 2 0) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1)) (via (at 38 0) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1))
  (zone (net 1) (net_name "P") (layer "B.Cu") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes)
    (polygon (pts (xy 1 -1) (xy 39 -1) (xy 39 1) (xy 1 1))) (filled_polygon (layer "B.Cu") (pts (xy 1 -1) (xy 39 -1) (xy 39 1) (xy 1 1)))))"#;
    let (mut b, _) = kicad::parse(text).unwrap();
    assert_eq!(drc::check(&b).unconnected, vec![(1, 1)]);
    let before = b.track_length();
    let p = pcbcraft::route::RouteParams { keep: true, only_nets: vec![1], ..Default::default() };
    pcbcraft::route::route(&mut b, &p, &mut |_, _| true);
    assert!(drc::check(&b).unconnected.is_empty());
    assert!(b.track_length() - before < 8.0, "{} mm added", b.track_length() - before);
}
