// SPDX-License-Identifier: Apache-2.0
//! route --link: what joins up a net is added to its own copper, and nothing else is touched.

use pcbcraft::route::RouteParams;
use pcbcraft::{changes, drc, kicad, rework};

const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "pad" (layer "F.Cu") (at 3 5) (property "Reference" "P1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 27 5) (property "Reference" "P2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 3 15) (property "Reference" "P3" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (footprint "pad" (layer "F.Cu") (at 27 15) (property "Reference" "P4" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "B")))
  (segment (start 3 5) (end 15 5) (width 0.25) (layer "F.Cu") (net 1) (uuid "a1"))
  (segment (start 3 15) (end 27 15) (width 0.25) (layer "F.Cu") (net 2) (uuid "b1"))
)"#;

#[test]
fn a_half_laid_net_is_finished_on_its_own_copper() {
    let (before, _) = kicad::parse(BOARD).unwrap();
    let mut b = before.clone();
    let a = b.net_id("A").unwrap();
    let p = RouteParams { grid: 0.25, ..RouteParams::default() };
    let (rep, _) = rework::link(&mut b, &[a], &[], &p, &mut |_, _| true);
    assert_eq!(rep.nets[0].1, 1, "one link open before");
    assert_eq!(rep.nets[0].2, 0, "joined: {rep:?}");
    assert!(drc::check(&b).clean(), "{:?}", drc::check(&b).violations);
    let c = changes::between(&before, &b);
    assert_eq!(c.nets.len(), 1, "only A changed: {:?}", c.lines());
    let n = &c.nets[0];
    assert_eq!((n.name.as_str(), n.kept, n.removed), ("A", 1, 0), "its own track stays");
    // Built on, not laid a second time: about the 12 mm still missing, not the whole 24.
    let added: f64 = n.after.length - n.before.length;
    assert!(added < 16.0, "added {added:.1} mm");
}

#[test]
fn a_whole_net_is_left_as_it_is() {
    let (before, _) = kicad::parse(BOARD).unwrap();
    let mut b = before.clone();
    let nb = b.net_id("B").unwrap();
    let (rep, router) = rework::link(&mut b, &[nb], &[], &RouteParams::default(), &mut |_, _| true);
    assert!(router.is_none());
    assert_eq!(rep.nets[0].1, 0);
    assert!(changes::between(&before, &b).is_empty());
}

fn told() -> (std::rc::Rc<std::cell::RefCell<Vec<String>>>, impl Fn(String)) {
    let lines = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = lines.clone();
    (lines, move |l: String| sink.borrow_mut().push(l))
}

#[test]
fn nets_are_named_by_name_by_pad_or_as_open() {
    use pcbcraft::link;
    let (b, _) = kicad::parse(BOARD).unwrap();
    let (a, nb) = (b.net_id("A").unwrap(), b.net_id("B").unwrap());
    let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    assert_eq!(link::nets_named(&b, &words(&["B,A"])).unwrap(), vec![nb, a]);
    assert_eq!(link::nets_named(&b, &words(&["P3.1", "B"])).unwrap(), vec![nb], "a net is named once");
    assert_eq!(link::nets_named(&b, &words(&["open"])).unwrap(), vec![a], "only A is open");
    assert!(link::nets_named(&b, &words(&["P9.1"])).unwrap_err().contains("no part P9"));
    assert!(link::nets_named(&b, &words(&["C"])).unwrap_err().contains("no net, pad"));
    assert_eq!(link::pair_named(&b, "A, B").unwrap(), (a, nb));
    assert!(link::pair_named(&b, "A").is_err());
    // --on one layer: the others closed to tracks, and no vias anywhere.
    let f = link::fence(&b, &words(&["10,2,12,8"]), Some("F")).unwrap();
    assert_eq!(f.len(), 3);
    assert!(f[0].no_tracks && f[0].no_vias && f[2].no_vias && !f[2].no_tracks);
    assert_eq!(f[1].layers, 0b10, "B.Cu is closed");
    assert!(link::fence(&b, &[], Some("In1.Cu")).unwrap_err().contains("copper layers are"));
}

#[test]
fn a_linking_as_asked_joins_tells_and_tidies() {
    use pcbcraft::link;
    // A stub of A that leads nowhere is on the board as it comes.
    let (mut b, _) = kicad::parse(&BOARD.replace("(segment (start 3 15)", "(segment (start 9 5) (end 9 9) (width 0.25) (layer \"F.Cu\") (net 1) (uuid \"a2\"))\n  (segment (start 3 15)")).unwrap();
    let a = b.net_id("A").unwrap();
    // Two ends lead nowhere: the stub's, and that of the half-laid track.
    assert_eq!(drc::check(&b).count("dangling"), 2);
    let p = RouteParams { grid: 0.25, ..RouteParams::default() };
    let (lines, say) = told();
    let done = link::run(&mut b, &link::Ask { nets: vec![a], ..Default::default() }, &p, &say);
    let lines = lines.borrow();
    assert!(done.good(), "{lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("link       1 net(s)")), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("1 link(s) open → joined")), "{lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("  tidy       1 track(s)")), "{lines:?}");
    assert_eq!(done.check.count("dangling"), 0);
    assert!(done.backed.is_empty() && done.reopened.is_empty());
}

#[test]
fn laid_anew_a_net_gives_up_the_copper_it_had() {
    use pcbcraft::link;
    // B is whole, by a detour: laid anew it goes straight.
    let (mut b, _) = kicad::parse(&BOARD.replace("(segment (start 3 15) (end 27 15)", "(segment (start 3 15) (end 3 18) (width 0.25) (layer \"F.Cu\") (net 2) (uuid \"b2\"))\n  (segment (start 3 18) (end 27 18) (width 0.25) (layer \"F.Cu\") (net 2) (uuid \"b3\"))\n  (segment (start 27 18) (end 27 15)")).unwrap();
    let nb = b.net_id("B").unwrap();
    let length = |b: &pcbcraft::board::Board| b.tracks.iter().filter(|t| t.net == nb).map(|t| t.a.dist(t.b)).sum::<f64>();
    assert!((length(&b) - 30.0).abs() < 1e-6);
    let p = RouteParams { grid: 0.25, ..RouteParams::default() };
    let (lines, say) = told();
    // As it is, whole already: nothing is done to it.
    let done = link::run(&mut b, &link::Ask { nets: vec![nb], ..Default::default() }, &p, &say);
    assert!(done.good() && (length(&b) - 30.0).abs() < 1e-6, "{:?}", lines.borrow());
    let done = link::run(&mut b, &link::Ask { nets: vec![nb], anew: true, ..Default::default() }, &p, &say);
    assert!(done.good(), "{:?}", lines.borrow());
    assert!(length(&b) < 26.0, "{} mm", length(&b));
}

#[test]
fn laid_anew_with_no_way_a_net_keeps_the_copper_it_came_with() {
    use pcbcraft::link;
    // B is whole; laid anew a millimetre wide in a lane its own 0.25 mm track keeps to, it finds
    // no way: its copper as it came is better to finish by hand than none (issue #28), so it
    // comes back and is not told as failed.
    let (b, _) = kicad::parse(BOARD).unwrap();
    let nb = b.net_id("B").unwrap();
    let words = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    let fence = link::fence(&b, &words(&["-5,-5,40,14.6", "-5,15.4,40,30"]), None).unwrap();
    let p = RouteParams { grid: 0.25, ..RouteParams::default() };
    for router in [pcbcraft::route::RouterKind::Grid, pcbcraft::route::RouterKind::Free] {
        let mut x = b.clone();
        let mut q = p.clone();
        q.router = router;
        let (lines, say) = told();
        let done = link::run(&mut x, &link::Ask { nets: vec![nb], anew: true, fence: fence.clone(), width: Some(1.0), ..Default::default() }, &q, &say);
        let lines = lines.borrow();
        assert!(done.backed.contains(&nb), "{router:?}: {lines:?}");
        assert!(drc::check(&x).unconnected.iter().all(|u| u.0 != nb), "{router:?}: B whole again: {lines:?}");
        assert!(lines.iter().any(|l| l.starts_with("  taken back B: laid again it had 1 link(s) open where it came with 0")), "{router:?}: {lines:?}");
        assert!(!lines.iter().any(|l| l.starts_with("  failed     B")), "{router:?}: {lines:?}");
    }
}

#[test]
fn a_net_whose_new_copper_brings_a_fault_is_taken_back() {
    use pcbcraft::link;
    // A wall of B across the board, on both layers, with one gap, 0.55 mm between the copper: a 0.25 mm track of A
    // goes through 0.15 mm from each side, which a gap of 0.1 mm asked for this routing allows and
    // the project's 0.2 mm does not.
    let wall = "(segment (start 15 0.3) (end 15 4.6) (width 0.25) (layer \"F.Cu\") (net 2) (uuid \"w1\"))\n  (segment (start 15 5.4) (end 15 19.7) (width 0.25) (layer \"F.Cu\") (net 2) (uuid \"w2\"))\n  (segment (start 15 0.3) (end 15 4.6) (width 0.25) (layer \"B.Cu\") (net 2) (uuid \"w3\"))\n  (segment (start 15 5.4) (end 15 19.7) (width 0.25) (layer \"B.Cu\") (net 2) (uuid \"w4\"))\n  (segment (start 3 15)";
    let (mut b, _) = kicad::parse(&BOARD.replace("(segment (start 3 5) (end 15 5)", "(segment (start 3 5) (end 10 5)").replace("(segment (start 3 15)", wall)).unwrap();
    let a = b.net_id("A").unwrap();
    assert!((b.class_of(a).clearance - 0.2).abs() < 1e-9, "the test counts on 0.2 mm");
    let before = b.clone();
    let p = RouteParams { grid: 0.25, ..RouteParams::default() };
    let (lines, say) = told();
    // Both nets are asked, so the gap is that of both for the routing.
    let nb = b.net_id("B").unwrap();
    let done = link::run(&mut b, &link::Ask { nets: vec![a, nb], gap: Some(0.1), ..Default::default() }, &p, &say);
    let lines = lines.borrow();
    assert_eq!(done.backed, vec![a, nb], "{lines:?}");
    assert!(!done.good());
    assert!(lines.iter().any(|l| l.starts_with("  note       --gap 0.1 is less than")), "{lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("  taken back A: its new copper brought a fault, so it stays as it was")), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("taken back, 1 open now")), "{lines:?}");
    // As it was to the last track: A's own half-laid run is still there, though it leads nowhere.
    assert!(changes::between(&before, &b).is_empty(), "{:?}", changes::between(&before, &b).lines());
    assert!(!lines.iter().any(|l| l.starts_with("  tidy")), "{lines:?}");
    // The class made for this routing is gone again.
    assert_eq!(b.classes.len(), before.classes.len());
}

/// The board with P1 (net A, joined to nothing) and `more` beside it.
fn held(more: &str) -> pcbcraft::board::Board {
    let text = BOARD.replace("  (segment (start 3 5) (end 15 5) (width 0.25) (layer \"F.Cu\") (net 1) (uuid \"a1\"))\n", "").replace("(net 2 \"B\")", "(net 2 \"B\") (net 3 \"GND\")").replace("  (segment (start 3 15)", &format!("{more}\n  (segment (start 3 15)"));
    kicad::parse(&text).unwrap().0
}

/// A ring of four tracks of `net` round P1, 1.2 mm from its middle.
fn ring(net: usize, locked: bool) -> String {
    let c = [(1.8, 3.8), (4.2, 3.8), (4.2, 6.2), (1.8, 6.2)];
    let lock = if locked { " (locked yes)" } else { "" };
    (0..4).map(|i| format!("  (segment (start {} {}) (end {} {}) (width 0.25){lock} (layer \"F.Cu\") (net {net}) (uuid \"r{i}\"))", c[i].0, c[i].1, c[(i + 1) % 4].0, c[(i + 1) % 4].1)).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_pad_behind_vias_that_join_only_the_plane_is_told_to_drop_them() {
    use pcbcraft::link;
    // Eight vias of GND round the pad, none at a track or a pad of GND: what a pad leaves behind
    // when it moves off the plane's net.
    let at = [(4.2, 5.0), (4.0, 6.0), (3.0, 6.2), (2.0, 6.0), (1.8, 5.0), (2.0, 4.0), (3.0, 3.8), (4.0, 4.0)];
    let vias: String = at.iter().enumerate().map(|(i, p)| format!("  (via (at {} {}) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") (net 3) (uuid \"v{i}\"))\n", p.0, p.1)).collect();
    let b = held(&format!("{vias}  (zone (net 3) (net_name \"GND\") (layer \"B.Cu\") (polygon (pts (xy 1 1) (xy 29 1) (xy 29 19) (xy 1 19))))"));
    let gnd = b.net_id("GND").unwrap();
    assert!(b.zone_layers(gnd) != 0 && b.vias.len() == 8);
    let lines = link::walled_ends(&b, b.net_id("A").unwrap());
    assert!(lines.iter().any(|l| l.starts_with("    pad P1.1 ")), "{lines:?}");
    let drops: Vec<&String> = lines.iter().filter(|l| l.contains("joins nothing but its plane") && l.contains("pcbcraft copper BOARD --drop v.")).collect();
    assert!(!drops.is_empty(), "{lines:?}");
    assert!(lines.iter().any(|l| l == "    with that via gone the pad has a way out: pcbcraft route BOARD --link A"), "{lines:?}");
    // Nothing is to be laid anew, and the plane's own copper is not called a wall that stays.
    assert!(!lines.iter().any(|l| l.contains("--anew") || l.contains("a wall is of")), "{lines:?}");
    // The other end, out in the open, is not spoken of.
    assert!(!lines.iter().any(|l| l.contains("P2.1")), "{lines:?}");
}

#[test]
fn a_pad_behind_tracks_is_told_to_lay_them_again_with_it() {
    use pcbcraft::link;
    let b = held(&ring(2, false));
    let lines = link::walled_ends(&b, b.net_id("A").unwrap());
    assert!(lines.iter().any(|l| l.starts_with("    pad P1.1 ")), "{lines:?}");
    assert!(lines.iter().any(|l| l == "    to free it: pcbcraft route BOARD --link A --link B --anew (the walls laid again with it)"), "{lines:?}");
    assert!(!lines.iter().any(|l| l.contains("--drop") || l.contains("does not free it")), "{lines:?}");
}

#[test]
fn a_pad_behind_a_net_of_many_pads_is_told_to_take_its_pieces_up_not_lay_it_anew() {
    use pcbcraft::link;
    // The ring of GND, a net of 24 pads carried by tracks and no zone: laying all of GND again for
    // one pad would be most of a real board (issue #28). Its pieces round the pad are named instead.
    let pads: String = (0..24).map(|i| format!("  (footprint \"pad\" (layer \"F.Cu\") (at {} 10) (property \"Reference\" \"G{i}\" (at 0 -1.5) (layer \"F.SilkS\"))\n    (pad \"1\" smd rect (at 0 0) (size 0.4 0.4) (layers \"F.Cu\" \"F.Mask\") (net 3 \"GND\")))\n", 8.0 + 0.6 * i as f64)).collect();
    let b = held(&format!("{pads}{}", ring(3, false)));
    let lines = link::walled_ends(&b, b.net_id("A").unwrap());
    assert!(lines.iter().any(|l| l.starts_with("    pad P1.1 ")), "{lines:?}");
    let named: Vec<&String> = lines.iter().filter(|l| l.starts_with("    a wall is of GND, a net of many pads") && l.contains("pcbcraft copper BOARD --drop t.") && l.ends_with("then pcbcraft route BOARD --link open")).collect();
    assert_eq!(named.len(), 1, "{lines:?}");
    assert!(!lines.iter().any(|l| l.contains("--link GND")), "{lines:?}");
}

#[test]
fn a_pad_behind_copper_that_stays_is_not_told_to_route_again() {
    use pcbcraft::link;
    // The same ring, locked: laying B again leaves it where it is.
    let b = held(&ring(2, true));
    let lines = link::walled_ends(&b, b.net_id("A").unwrap());
    assert!(lines.iter().any(|l| l.starts_with("    laying the tracks beside it again does not free it; what holds it then: F.Cu: ") && l.contains("track B at (")), "{lines:?}");
    assert!(!lines.iter().any(|l| l.contains("--anew") || l.contains("--link")), "{lines:?}");
}

#[test]
fn a_pad_its_own_copper_already_leaves_is_not_called_held() {
    use pcbcraft::link;
    // The locked ring again, and a track of A that starts in the pad: the link goes on from that
    // track, so the pad is not what holds it.
    let b = held(&format!("{}\n  (segment (start 3 5) (end 3.4 5) (width 0.25) (layer \"F.Cu\") (net 1) (uuid \"o1\"))", ring(2, true)));
    let lines = link::walled_ends(&b, b.net_id("A").unwrap());
    assert!(!lines.iter().any(|l| l.contains("P1.1")), "{lines:?}");
    assert!(lines.is_empty(), "{lines:?}");
}

#[test]
fn a_part_in_the_way_out_of_a_fine_pitch_pin_is_named() {
    use pcbcraft::link;
    // Six pads 0.5 mm apart on the right edge of a chip, each on a net of its own with a pad far
    // off, and a resistor on none of those nets right outside the pads' ends.
    let mut pads = String::new();
    let mut far = String::new();
    let mut nets = String::new();
    for k in 0..6 {
        let y = -1.25 + 0.5 * k as f64;
        nets += &format!(" (net {} \"N{}\")", k + 1, k + 1);
        pads += &format!("(pad \"{}\" smd rect (at 2 {y}) (size 0.8 0.25) (layers \"F.Cu\") (net {} \"N{}\"))", k + 1, k + 1, k + 1);
        far += &format!("  (footprint \"pad\" (layer \"F.Cu\") (at 35 {}) (property \"Reference\" \"P{}\") (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (net {} \"N{}\")))\n", 5 + 5 * k, k + 1, k + 1, k + 1);
    }
    let src = format!(
        r#"(kicad_pcb (version 20240108) (generator test)
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 ""){nets} (net 7 "X")
  (gr_rect (start 0 0) (end 40 40) (layer "Edge.Cuts") (stroke (width 0.1)))
  (footprint "Package_DFN_QFN:QFN" (layer "F.Cu") (at 20 20) (property "Reference" "U1") (property "Value" "x")
    (fp_rect (start -2.5 -2.5) (end 2.5 2.5) (layer "F.CrtYd") (stroke (width 0.05)))
    {pads})
{far}  (footprint "Resistor_SMD:R_0402_1005Metric" (layer "F.Cu") (at 23.3 20.25) (property "Reference" "R1") (property "Value" "1k")
    (fp_rect (start -0.9 -0.45) (end 0.9 0.45) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 7 "X"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 7 "X")))
  (segment (start 21.3 18) (end 21.3 22.5) (width 0.2) (layer "F.Cu") (net 7) (uuid "w")))"#
    );
    let (b, _) = kicad::parse(&src).unwrap();
    // A track of X runs along the pads' inner ends, as a chip's middle pad would: no way out there.
    // Pad 4 (y 20.25) has R1's pad right before it; pad 1 is two pads and more from R1's courtyard.
    let lines = link::walled_ends(&b, b.net_id("N4").unwrap());
    assert!(lines.iter().any(|l| l.starts_with("    R1 stands in the way out of pad U1.") && l.contains("pad U1.4") && l.contains("pcbcraft room BOARD R1")), "{lines:?}");
    let lines = link::walled_ends(&b, b.net_id("N1").unwrap());
    assert!(!lines.iter().any(|l| l.contains("stands in the way")), "{lines:?}");
}

#[test]
fn layers_of_on_that_a_class_keeps_its_nets_off_are_told_before_the_run() {
    use pcbcraft::link;
    let (mut b, _) = kicad::parse(BOARD).unwrap();
    b.classes = vec![pcbcraft::board::NetClass { name: "Front".into(), clearance: 0.2, track_width: 0.25, via_dia: 0.6, via_drill: 0.3 }];
    let (na, nb) = (b.net_id("A").unwrap(), b.net_id("B").unwrap());
    b.net_class = vec![0; 3];
    b.net_class[na] = 1;
    b.class_layers = vec![("Front".into(), vec!["F.Cu".into()])];
    // On both layers: A is held to the front, B is free.
    let lines = link::on_beside_classes(&b, &[na, nb], "F.Cu,B.Cu").unwrap();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("class Front keeps A to F.Cu: routed only on F.Cu") && lines[0].contains("on B.Cu"), "{lines:?}");
    // On the back only: nothing of A can be laid.
    let lines = link::on_beside_classes(&b, &[na], "B.Cu").unwrap();
    assert!(lines[0].contains("none of them, so nothing is laid"), "{lines:?}");
    // Layers the class allows: nothing to tell.
    assert!(link::on_beside_classes(&b, &[na, nb], "F.Cu").unwrap().is_empty());
}

#[test]
fn a_pad_outside_the_layers_of_on_is_named_not_told_walled_in() {
    use pcbcraft::link;
    let (mut b, _) = kicad::parse(BOARD).unwrap();
    let a = b.net_id("A").unwrap();
    let p = RouteParams { grid: 0.25, ..RouteParams::default() };
    // P2 is on the front only; --on B.Cu keeps tracks off the front and, on one layer, takes no vias.
    let fence = link::fence(&b, &[], Some("B.Cu")).unwrap();
    let (lines, say) = told();
    let done = link::run(&mut b, &link::Ask { nets: vec![a], fence, ..Default::default() }, &p, &say);
    let lines = lines.borrow();
    assert!(!done.good(), "{lines:?}");
    let named: Vec<&String> = lines.iter().filter(|l| l.contains("pad P2.1 is on F.Cu only, which --on keeps tracks off")).collect();
    assert_eq!(named.len(), 1, "{lines:?}");
    assert!(named[0].contains("give --on with F.Cu"), "{lines:?}");
    // P1 is left by A's own track: not named.
    assert!(!lines.iter().any(|l| l.contains("pad P1.1 is on")), "{lines:?}");
}

/// Laid anew with --avoid over the copper it came with, a net that finds no way round is left
/// open: that copper was asked away, and does not come back (PCB-453).
#[test]
fn laid_anew_round_an_avoid_a_net_does_not_get_back_the_copper_in_it() {
    use pcbcraft::link;
    let (b, _) = kicad::parse(BOARD).unwrap();
    let nb = b.net_id("B").unwrap();
    let words = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    // Over B's track, and the board's whole height: no way round.
    let fence = link::fence(&b, &words(&["10,-5,20,30"]), None).unwrap();
    let p = RouteParams { grid: 0.25, ..RouteParams::default() };
    let mut x = b.clone();
    let (lines, say) = told();
    let done = link::run(&mut x, &link::Ask { nets: vec![nb], anew: true, fence, ..Default::default() }, &p, &say);
    let lines = lines.borrow();
    assert!(!done.backed.contains(&nb), "{lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("  open       B:") && l.contains("--avoid or --on keeps it out")), "{lines:?}");
    assert!(!x.tracks.iter().any(|t| t.net == nb && t.a.x.max(t.b.x) > 10.0 && t.a.x.min(t.b.x) < 20.0), "nothing of B in the avoided area");
}

/// A pair laid side by side runs no router: the pads named with --in-pad are told by the vias that
/// stand in them, not as "0 of N" (PCB-443).
#[test]
fn a_pair_tells_the_named_pads_by_the_vias_in_them() {
    use pcbcraft::link;
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "P") (net 2 "N") (net 3 "X")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "BGA" (layer "F.Cu") (at 8 10) (property "Reference" "U1" (at 0 -2) (layer "F.SilkS"))
    (pad "A1" smd circle (at 0 0) (size 0.4 0.4) (layers "F.Cu" "F.Mask") (net 1 "P"))
    (pad "A2" smd circle (at 0 0.8) (size 0.4 0.4) (layers "F.Cu" "F.Mask") (net 2 "N"))
    (pad "B1" smd circle (at -0.8 0) (size 0.4 0.4) (layers "F.Cu" "F.Mask") (net 3 "X")))
  (footprint "J" (layer "F.Cu") (at 22 10) (property "Reference" "J1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 1 "P"))
    (pad "2" smd rect (at 0 0.8) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 2 "N")))
  (via locked (at 8 10) (size 0.4) (drill 0.2) (layers "F.Cu" "B.Cu") (net 1) (uuid "v1"))
  (via locked (at 8 10.8) (size 0.4) (drill 0.2) (layers "F.Cu" "B.Cu") (net 2) (uuid "v2"))
)"#;
    let (mut b, _) = kicad::parse(text).unwrap();
    let (pn, nn) = (b.net_id("P").unwrap(), b.net_id("N").unwrap());
    let p = RouteParams { grid: 0.1, in_pad: vec!["U1.A1".into(), "U1.A2".into(), "U1.B1".into()], ..RouteParams::default() };
    let (lines, say) = told();
    link::run(&mut b, &link::Ask { nets: vec![pn, nn], pair: Some((pn, nn)), width: Some(0.15), gap: Some(0.25), ..Default::default() }, &p, &say);
    let lines = lines.borrow();
    assert!(lines.iter().any(|l| l.contains("named      2 of 3 pad(s) named with --in-pad have their via in the pad; none in U1.B1")), "{lines:?}");
}

/// A pair whose two balls stand rows apart in a ball field comes out between the balls: the lines
/// leave every other ball the room for a via in it, so that the nets after the pair are not
/// walled in under the field (PCB-443).
#[test]
fn a_pair_out_of_a_ball_field_leaves_the_neighbours_room_for_their_vias() {
    // Three rows apart, and side by side as a strobe's two balls are, at the width and gap of a
    // 100 ohm pair (as one end it would be led straight out along the rows).
    pair_out_of_a_ball_field((5, 3), (0.1, 0.125));
    pair_out_of_a_ball_field((3, 3), (0.119, 0.2));
}

fn pair_out_of_a_ball_field(n_at: (usize, usize), (width, gap): (f64, f64)) {
    use pcbcraft::link;
    let mut text = String::from(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "P") (net 2 "N")
"#,
    );
    // An 8 by 8 field at 0.8 mm, a net for each ball; P and N three rows apart in the fourth column.
    let mut k = 3;
    let mut balls = String::new();
    for r in 0..8 {
        for c in 0..8 {
            let (x, y) = (c as f64 * 0.8 - 2.8, r as f64 * 0.8 - 2.8);
            let net = match (r, c) {
                (2, 3) => (1, "P".to_string()),
                rc if rc == n_at => (2, "N".to_string()),
                _ => {
                    text.push_str(&format!("  (net {k} \"B{r}{c}\")\n"));
                    k += 1;
                    (k - 1, format!("B{r}{c}"))
                }
            };
            balls.push_str(&format!("    (pad \"{r}{c}\" smd circle (at {x:.2} {y:.2}) (size 0.5 0.5) (layers \"F.Cu\" \"F.Mask\") (net {} \"{}\"))\n", net.0, net.1));
        }
    }
    text.push_str("  (gr_rect (start 0 0) (end 40 24) (stroke (width 0.05) (type solid)) (fill no) (layer \"Edge.Cuts\"))\n");
    text.push_str(&format!("  (footprint \"BGA\" (layer \"F.Cu\") (at 10 12) (property \"Reference\" \"U1\" (at 0 -5) (layer \"F.SilkS\"))\n    (fp_rect (start -3.5 -3.5) (end 3.5 3.5) (stroke (width 0.05) (type solid)) (fill no) (layer \"F.CrtYd\"))\n{balls}  )\n"));
    text.push_str("  (footprint \"J\" (layer \"F.Cu\") (at 32 12) (property \"Reference\" \"J1\" (at 0 -2) (layer \"F.SilkS\"))\n    (pad \"1\" smd rect (at 0 0) (size 0.6 0.6) (layers \"F.Cu\" \"F.Mask\") (net 1 \"P\"))\n    (pad \"2\" smd rect (at 0 0.8) (size 0.6 0.6) (layers \"F.Cu\" \"F.Mask\") (net 2 \"N\")))\n)");
    let (mut b, _) = kicad::parse(&text).unwrap();
    // Too close for a track between two balls on the top: out of the field only down through a via.
    b.rules.clearance = 0.125;
    b.rules.track_width = 0.1;
    let (pn, nn) = (b.net_id("P").unwrap(), b.net_id("N").unwrap());
    let p = RouteParams { grid: 0.05, in_pad: vec!["U1.23".into(), format!("U1.{}{}", n_at.0, n_at.1)], ..RouteParams::default() };
    let (lines, say) = told();
    link::run(&mut b, &link::Ask { nets: vec![pn, nn], pair: Some((pn, nn)), width: Some(width), gap: Some(gap), via: Some((0.35, 0.2)), ..Default::default() }, &p, &say);
    let lines = lines.borrow();
    let open = drc::check(&b).unconnected.iter().filter(|u| u.0 == pn || u.0 == nn).count();
    // Each other ball keeps a disc for its own via: the via (0.35 mm) with the clearance.
    let pads = b.abs_pads();
    let mut taken = Vec::new();
    for t in b.tracks.iter().filter(|t| (t.net == pn || t.net == nn) && t.layer != 0) {
        for ap in pads.iter().filter(|ap| ap.net != pn && ap.net != nn && ap.part == 0) {
            if pcbcraft::geom::dist_pt_seg(ap.shape.c, t.a, t.b) < 0.175 + 0.125 + t.width / 2.0 - 1e-6 {
                taken.push(b.net_name(ap.net).to_string());
            }
        }
    }
    taken.dedup();
    assert_eq!(open, 0, "N at {n_at:?}: {lines:?}");
    let down = |net: usize| b.vias.iter().any(|v| v.net == net && pads.iter().any(|ap| ap.net == net && ap.part == 0 && ap.shape.sdf(v.pos) <= 0.0));
    assert!(down(pn) && down(nn), "N at {n_at:?}: both go down through a via in their ball: {lines:?}");
    assert!(taken.is_empty(), "N at {n_at:?}: the lines take the room of the vias of {taken:?}");
    // And they are a pair still: side by side at the pair's pitch somewhere between the parts.
    let side_by_side = b.tracks.iter().filter(|t| t.net == pn && t.a.dist(t.b) >= 2.0).any(|t| {
        b.tracks.iter().filter(|u| u.net == nn && u.layer == t.layer).any(|u| {
            let (d, e) = (t.b - t.a, u.b - u.a);
            (d.x * e.y - d.y * e.x).abs() < 1e-6 * d.len() * e.len() && (pcbcraft::geom::dist_pt_seg(u.a, t.a, t.b) - (width + gap)).abs() < 0.02 && u.a.dist(u.b) >= 2.0
        })
    });
    assert!(side_by_side, "N at {n_at:?}: the two run apart, not as a pair");
}
