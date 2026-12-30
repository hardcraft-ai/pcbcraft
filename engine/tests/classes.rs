// SPDX-License-Identifier: Apache-2.0
//! Net classes written where KiCad and the router read them, and lengths made to agree.

use pcbcraft::board::{Board, NetClass, Track};
use pcbcraft::classes::{self, Match};
use pcbcraft::geom::Pt;
use pcbcraft::json::Json;
use pcbcraft::place::{self, PlaceParams};
use pcbcraft::route::{self, RouteParams};
use pcbcraft::synth::{self, SynthParams};
use pcbcraft::tune::{self, TuneParams};
use pcbcraft::{drc, kicad};

/// Classes asked for in a file reach the board the way a KiCad project carries them.
#[test]
fn classes_reach_the_board() {
    let (mut board, _) = kicad::parse(&synth::board(&SynthParams { parts: 20, seed: 3, layers: 2, placed: true, ..Default::default() })).unwrap();
    let seen = classes::digest(&board);
    assert!(seen.iter().all(|i| i.pads >= 2 && i.class == "Default" && !i.pins.is_empty() && i.narrow > 0.0));
    let ground = seen.iter().find(|i| i.signs.iter().any(|s| s == "ground")).expect("a ground net");
    let other: Vec<&str> = seen.iter().filter(|i| i.net != ground.net).take(2).map(|i| i.name.as_str()).collect();

    let asked = format!(
        r#"{{"classes": [
            {{"name": "Supply", "track_width": 0.5, "via_diameter": 0.8, "via_drill": 0.4, "nets": ["{}"]}},
            {{"name": "Pair", "track_width": 0.25, "clearance": 0.25, "nets": ["{}", "{}"], "pairs": [["{}", "{}"]], "within": 0.3}},
            {{"name": "Nobody", "track_width": 0.05, "nets": ["/no/such/net"]}}
        ]}}"#,
        ground.name, other[0], other[1], other[0], other[1]
    );
    let specs = classes::parse_specs(&Json::parse(&asked).unwrap()).unwrap();
    let fab = pcbcraft::maker::Maker::load("jlcpcb").unwrap();
    let odd = classes::check(&board, &specs, Some(&fab));
    assert!(odd.iter().any(|w| w.contains("no net is named /no/such/net")), "{odd:?}");
    assert!(odd.iter().any(|w| w.contains("Nobody") && w.contains("below JLCPCB's standard")), "{odd:?}");

    let mut project = Json::obj(vec![]);
    classes::write_project(&mut project, &specs);
    // Through text, as the file goes.
    let project = Json::parse(&project.pretty()).unwrap();
    kicad::rules_from_project(&project, &mut board);
    let class = |name: &str| board.class_of(board.nets.iter().position(|n| n == name).unwrap());
    assert_eq!((class(&ground.name).name.as_str(), class(&ground.name).track_width, class(&ground.name).via_drill), ("Supply", 0.5, 0.4));
    assert_eq!((class(other[0]).name.as_str(), class(other[1]).clearance), ("Pair", 0.25));
    assert_eq!(seen.iter().filter(|i| board.class_of(i.net).name != "Default").count(), 3);

    let rules = classes::merge_rules("", &classes::rules(&specs));
    assert_eq!(classes::read_matches(&rules), vec![Match { nets: vec![other[0].to_string(), other[1].to_string()], within: 0.3 }]);
}

/// A viewer is told the class of every net and of every part, and what the classes wish.
#[test]
fn the_scene_names_the_classes() {
    let (mut board, _) = kicad::parse(&synth::board(&SynthParams { parts: 20, seed: 3, layers: 2, placed: true, ..Default::default() })).unwrap();
    let plain = pcbcraft::scene::scene(&board);
    assert!(plain.get("net_class").unwrap().as_arr().iter().all(|k| k.as_f64() == Some(0.0)));
    assert_eq!(plain.get("net_class").unwrap().as_arr().len(), board.nets.len());

    let net = board.nets.iter().position(|n| !n.is_empty()).unwrap();
    board.classes.push(NetClass { name: "Analog".into(), clearance: 0.3, track_width: 0.3, via_dia: 0.8, via_drill: 0.4 });
    board.net_class = vec![0; board.nets.len()];
    board.net_class[net] = 1;
    board.apart.push(("Analog".into(), "Fast".into(), 1.5));
    board.part_apart.push(("Analog".into(), "Fast".into(), 5.0));
    board.parts[2].classes = vec!["Analog".into(), "Fast".into()];
    let seen = Json::parse(&pcbcraft::scene::scene(&board).write()).unwrap();
    let of = |i: usize| seen.get("net_class").unwrap().as_arr()[i].as_f64();
    assert_eq!((of(net), of(net + 1)), (Some(1.0), Some(0.0)));
    assert_eq!(seen.get("classes").unwrap().as_arr()[0].get("name").and_then(|n| n.as_str()), Some("Analog"));
    let kinds = |i: usize| -> Vec<String> { seen.get("parts").unwrap().as_arr()[i].get("classes").unwrap().as_arr().iter().filter_map(|c| c.as_str().map(String::from)).collect() };
    assert_eq!((kinds(2), kinds(3)), (vec!["Analog".to_string(), "Fast".to_string()], vec![]));
    // A link still to be made says which net it is of.
    let open = pcbcraft::scene::lines(&[(Pt::new(1.0, 2.0), Pt::new(3.0, 4.0), net)]);
    assert_eq!(open.as_arr()[0].as_arr().iter().filter_map(|v| v.as_f64()).collect::<Vec<_>>(), vec![1.0, 2.0, 3.0, 4.0, net as f64]);
    let wish = |key: &str| seen.get(key).unwrap().as_arr()[0].as_arr().iter().map(|v| v.write()).collect::<Vec<_>>().join(" ");
    assert_eq!((wish("apart"), wish("part_apart")), (r#""Analog" "Fast" 1.5"#.to_string(), r#""Analog" "Fast" 5"#.to_string()));
}

/// Two straight tracks in the open, one 6 mm shorter: it is folded until they agree, in one
/// connected line without a sharp corner.
#[test]
fn a_short_track_is_folded() {
    let mut b = Board { layers: vec!["F.Cu".into(), "B.Cu".into()], nets: vec!["".into(), "/A".into(), "/B".into()], net_class: vec![0; 3], ..Board::default() };
    let corners = [Pt::new(0.0, 0.0), Pt::new(40.0, 0.0), Pt::new(40.0, 30.0), Pt::new(0.0, 30.0)];
    b.edges = (0..4).map(|i| (corners[i], corners[(i + 1) % 4])).collect();
    let track = |a: Pt, c: Pt, net: usize| Track { a, b: c, width: 0.2, layer: 0, net, locked: false };
    b.tracks = vec![track(Pt::new(5.0, 10.0), Pt::new(31.0, 10.0), 1), track(Pt::new(5.0, 20.0), Pt::new(25.0, 20.0), 2)];
    let m = [Match { nets: vec!["/A".into(), "/B".into()], within: 0.1 }];
    let done = tune::tune(&mut b, &m, None, &TuneParams::default());
    assert!(done[0].ok(), "{:?}", done[0]);
    assert_eq!(done[0].before, vec![26.0, 20.0]);
    assert!((done[0].after[1] - 26.0).abs() < 1e-6, "{}", done[0].after[1]);
    assert!(done[0].bumps >= 4, "a bump adds a millimetre and a half at most: {}", done[0].bumps);
    // One line from end to end: every piece starts where another ends.
    let mine: Vec<&Track> = b.tracks.iter().filter(|t| t.net == 2).collect();
    let ends = |p: Pt| mine.iter().filter(|t| t.a.dist(p) < 1e-6 || t.b.dist(p) < 1e-6).count();
    assert_eq!(mine.iter().flat_map(|t| [t.a, t.b]).filter(|&p| ends(p) == 1).count(), 2, "two loose ends: the two ends of the track");
    assert!(mine.iter().flat_map(|t| [t.a, t.b]).all(|p| ends(p) <= 2));
    // It stays near its line, and off the other track.
    assert!(mine.iter().flat_map(|t| [t.a, t.b]).all(|p| (p.y - 20.0).abs() <= 1.0 + 1e-6 && p.x >= 5.0 - 1e-6 && p.x <= 25.0 + 1e-6));
    // The tracks join no pads here: their four ends lead nowhere, and that is all.
    let rep = drc::check(&b);
    assert_eq!((rep.violations.len() - rep.count("dangling"), rep.count("dangling"), rep.acute_corners, rep.right_corners), (0, 4, 0, 0));
    // Asked again, nothing moves.
    let count = b.tracks.len();
    assert_eq!(tune::tune(&mut b, &m, None, &TuneParams::default())[0].bumps, 0);
    assert_eq!(b.tracks.len(), count);

    // A wall of other copper close on both sides: no bump fits, and the match says so.
    let mut tight = Board { tracks: vec![track(Pt::new(5.0, 10.0), Pt::new(31.0, 10.0), 1), track(Pt::new(5.0, 20.0), Pt::new(25.0, 20.0), 2)], ..b.clone() };
    tight.nets.push("/C".into());
    tight.net_class.push(0);
    tight.tracks.extend([track(Pt::new(4.0, 19.5), Pt::new(26.0, 19.5), 3), track(Pt::new(4.0, 20.5), Pt::new(26.0, 20.5), 3)]);
    let done = tune::tune(&mut tight, &m, None, &TuneParams::default());
    assert!(!done[0].ok() && done[0].bumps == 0, "{:?}", done[0]);
    assert_eq!(tight.tracks.len(), 4);
}

/// Two tracks already within their match's tolerance: no bump is laid, though they differ
/// (PCB-505).
#[test]
fn tracks_within_their_tolerance_are_left_as_they_are() {
    let mut b = Board { layers: vec!["F.Cu".into(), "B.Cu".into()], nets: vec!["".into(), "/A".into(), "/B".into()], net_class: vec![0; 3], ..Board::default() };
    let corners = [Pt::new(0.0, 0.0), Pt::new(40.0, 0.0), Pt::new(40.0, 30.0), Pt::new(0.0, 30.0)];
    b.edges = (0..4).map(|i| (corners[i], corners[(i + 1) % 4])).collect();
    let track = |a: Pt, c: Pt, net: usize| Track { a, b: c, width: 0.2, layer: 0, net, locked: false };
    b.tracks = vec![track(Pt::new(5.0, 10.0), Pt::new(31.0, 10.0), 1), track(Pt::new(5.0, 20.0), Pt::new(30.79, 20.0), 2)];
    let m = [Match { nets: vec!["/A".into(), "/B".into()], within: 0.5 }];
    let done = tune::tune(&mut b, &m, None, &TuneParams::default());
    assert!(done[0].ok() && done[0].bumps == 0, "{:?}", done[0]);
    assert_eq!(b.tracks.len(), 2);
}

/// A pair inside a larger match (a strobe in its byte): the larger match lengthens the pair's two
/// together, and where one of them has no room the pair stays as it was, matched, rather than
/// coming apart.
#[test]
fn a_pair_inside_a_larger_match_stays_together() {
    let mut b = Board { layers: vec!["F.Cu".into(), "B.Cu".into()], nets: vec!["".into(), "/A".into(), "/P".into(), "/N".into(), "/W".into()], net_class: vec![0; 5], ..Board::default() };
    let corners = [Pt::new(0.0, 0.0), Pt::new(40.0, 0.0), Pt::new(40.0, 40.0), Pt::new(0.0, 40.0)];
    b.edges = (0..4).map(|i| (corners[i], corners[(i + 1) % 4])).collect();
    let track = |a: Pt, c: Pt, net: usize| Track { a, b: c, width: 0.2, layer: 0, net, locked: false };
    b.tracks = vec![track(Pt::new(5.0, 5.0), Pt::new(35.0, 5.0), 1), track(Pt::new(5.0, 15.0), Pt::new(25.0, 15.0), 2), track(Pt::new(5.0, 30.0), Pt::new(25.0, 30.0), 3)];
    // N walled in on both sides: no bump fits it.
    b.tracks.extend([track(Pt::new(4.0, 29.5), Pt::new(26.0, 29.5), 4), track(Pt::new(4.0, 30.5), Pt::new(26.0, 30.5), 4)]);
    let m = [Match { nets: vec!["/P".into(), "/N".into()], within: 0.2 }, Match { nets: vec!["/A".into(), "/P".into(), "/N".into()], within: 0.5 }];
    let done = tune::tune(&mut b, &m, None, &TuneParams::default());
    assert!(done[0].ok(), "{:?}", done[0]);
    assert!((done[1].after[1] - done[1].after[2]).abs() <= 0.2 + 1e-6, "the pair came apart: {:?}", done[1]);
    assert!(!done[1].ok(), "{:?}", done[1]);
}

/// Only the group asked for is lengthened (tune --match), the pair's own match left out of the
/// run and listed after it: the pair still goes as one, and nothing else is touched.
#[test]
fn a_group_tuned_alone_keeps_its_pair_together() {
    let mut b = Board { layers: vec!["F.Cu".into(), "B.Cu".into()], nets: vec!["".into(), "/A".into(), "/P".into(), "/N".into(), "/X".into(), "/Y".into()], net_class: vec![0; 6], ..Board::default() };
    let corners = [Pt::new(0.0, 0.0), Pt::new(60.0, 0.0), Pt::new(60.0, 60.0), Pt::new(0.0, 60.0)];
    b.edges = (0..4).map(|i| (corners[i], corners[(i + 1) % 4])).collect();
    let track = |a: Pt, c: Pt, net: usize| Track { a, b: c, width: 0.2, layer: 0, net, locked: false };
    b.tracks = vec![track(Pt::new(5.0, 5.0), Pt::new(35.0, 5.0), 1), track(Pt::new(5.0, 15.0), Pt::new(25.0, 15.0), 2), track(Pt::new(5.0, 25.0), Pt::new(25.0, 25.0), 3), track(Pt::new(5.0, 40.0), Pt::new(45.0, 40.0), 4), track(Pt::new(5.0, 50.0), Pt::new(25.0, 50.0), 5)];
    // N walled in on both sides: no bump fits it, so lengthening P alone would split the pair.
    b.tracks.extend([track(Pt::new(4.0, 24.5), Pt::new(26.0, 24.5), 5), track(Pt::new(4.0, 25.5), Pt::new(26.0, 25.5), 5)]);
    let m = [
        Match { nets: vec!["/A".into(), "/P".into(), "/N".into()], within: 0.5 },
        Match { nets: vec!["/X".into(), "/Y".into()], within: 0.5 },
        Match { nets: vec!["/P".into(), "/N".into()], within: 0.2 },
    ];
    let y = tune::length(&b, 5, None);
    let done = tune::tune(&mut b, &m, None, &TuneParams { only: vec![0], ..Default::default() });
    assert_eq!(done.len(), 1, "only the match asked for: {done:?}");
    assert!((done[0].after[1] - done[0].after[2]).abs() <= 0.2 + 1e-6, "the pair came apart: {:?}", done[0]);
    assert!((tune::length(&b, 5, None) - y).abs() < 1e-9, "the match not asked for is left alone");
}

/// Meanders keep from a via what the check asks: its clearance, and past the via's ring what
/// is left of the board's hole clearance (0.25 mm to a hole of a 0.45/0.2 via is 0.125 mm to
/// its copper, more than the class's 0.1).
#[test]
fn meanders_keep_the_hole_clearance_of_a_via() {
    let mut b = Board { layers: vec!["F.Cu".into(), "B.Cu".into()], nets: vec!["".into(), "/A".into(), "/B".into(), "/V".into()], net_class: vec![0; 4], ..Board::default() };
    let corners = [Pt::new(0.0, 0.0), Pt::new(60.0, 0.0), Pt::new(60.0, 40.0), Pt::new(0.0, 40.0)];
    b.edges = (0..4).map(|i| (corners[i], corners[(i + 1) % 4])).collect();
    (b.rules.clearance, b.rules.hole_clearance) = (0.1, 0.25);
    let track = |a: Pt, c: Pt, net: usize| Track { a, b: c, width: 0.2, layer: 0, net, locked: false };
    b.tracks = vec![track(Pt::new(5.0, 10.0), Pt::new(55.0, 10.0), 1), track(Pt::new(5.0, 20.0), Pt::new(35.0, 20.0), 2)];
    // Below B's run, vias close enough that no bump goes that way; above, a row just where the
    // top of a bump as high as tune lays it (0.95 mm) would stand 0.112 mm from them: enough for the class, not
    // for the holes.
    for i in 0..70 {
        let x = 4.0 + i as f64 * 0.5;
        b.vias.push(pcbcraft::board::Via { pos: Pt::new(x, 19.4), dia: 0.45, drill: 0.2, net: 3, span: None, locked: false });
        b.vias.push(pcbcraft::board::Via { pos: Pt::new(x, 20.9486 + 0.1 + 0.225 + 0.112), dia: 0.45, drill: 0.2, net: 3, span: None, locked: false });
    }
    let before = drc::check(&b).count("clearance");
    let m = [Match { nets: vec!["/A".into(), "/B".into()], within: 0.5 }];
    let done = tune::tune(&mut b, &m, None, &TuneParams::default());
    assert!(done[0].bumps > 0, "bumps are laid: {:?}", done[0]);
    let r = drc::check(&b);
    let faults: Vec<_> = r.violations.iter().filter(|v| v.kind == "clearance" && (v.nets.0 == 2 || v.nets.1 == 2)).collect();
    assert!(faults.is_empty(), "{} before; {faults:?}", before);
}

/// The rules file names the class each match was written for: tune --match finds it by that.
#[test]
fn the_class_of_a_match_is_read_back() {
    let rules = "# pcbcraft: classes\n(rule \"pcbcraft match within 0.635 in DDR_B0: /D0 /D1\"\n\t(condition \"A.NetName == '/D0' || A.NetName == '/D1'\")\n\t(constraint skew (max 0.6350mm)))\n";
    let named = classes::read_matches_named(rules);
    assert_eq!(named.len(), 1, "{rules}");
    assert_eq!(named[0].0, "DDR_B0");
    assert_eq!(named[0].1.nets, vec!["/D0".to_string(), "/D1".to_string()]);
}

/// On a routed board: nets of like length are matched in pairs, and the board is as legal after
/// as before.
#[test]
fn matched_on_a_routed_board() {
    let (mut board, _) = kicad::parse(&synth::board(&SynthParams { parts: 30, seed: 4, layers: 2, placed: true, ..Default::default() })).unwrap();
    route::route(&mut board, &RouteParams::default(), &mut |_, _| true);
    let before = drc::check(&board);
    let mut by_length: Vec<(f64, usize)> = (1..board.nets.len()).map(|n| (tune::length(&board, n, None), n)).filter(|(l, _)| *l > 6.0).collect();
    by_length.sort_by(|a, b| a.0.total_cmp(&b.0));
    let matches: Vec<Match> = by_length.chunks_exact(2).take(6).map(|c| Match { nets: vec![board.nets[c[0].1].clone(), board.nets[c[1].1].clone()], within: 0.2 }).collect();
    assert!(matches.len() >= 3, "{} nets long enough", by_length.len());
    let done = tune::tune(&mut board, &matches, None, &TuneParams::default());
    let after = drc::check(&board);
    assert_eq!((after.violations.len(), after.missing_links()), (before.violations.len(), before.missing_links()));
    assert!(done.iter().filter(|t| t.ok()).count() * 2 >= done.len(), "{done:?}");
    for t in &done {
        assert!(t.before.iter().zip(&t.after).all(|(x, y)| y >= x), "nothing gets shorter: {t:?}");
        assert!(!t.ok() || t.spread() <= 0.2 + 1e-6);
    }
}

/// Two classes that wish to keep apart: with the wish counted, their tracks run side by side for
/// less, and no connection is given up for it.
#[test]
fn classes_keep_apart_where_they_can() {
    let (mut board, _) = kicad::parse(&synth::board(&SynthParams { parts: 30, seed: 4, layers: 2, placed: true, ..Default::default() })).unwrap();
    // Every third net is quiet, every third loud, the rest neither.
    let like_default = |name: &str| NetClass { name: name.into(), clearance: board.rules.clearance, track_width: board.rules.track_width, via_dia: board.rules.via_dia, via_drill: board.rules.via_drill };
    board.classes = vec![like_default("Quiet"), like_default("Loud")];
    board.net_class = (0..board.nets.len()).map(|n| if n == 0 { 0 } else { [1, 2, 0][n % 3] }).collect();
    board.apart = vec![("Quiet".into(), "Loud".into(), 0.8)];
    assert_eq!(board.wish(1, 3), Some(0.8), "a loud net and a quiet one");
    assert_eq!(board.wish(1, 2), None, "a loud net and a plain one");

    let run = |shy: f64| {
        let mut b = board.clone();
        route::route(&mut b, &RouteParams { shy, ..RouteParams::default() }, &mut |_, _| true);
        let near: f64 = classes::near(&b).iter().map(|n| n.length).sum();
        let rep = drc::check(&b);
        (near, rep.missing_links(), rep.violations.len())
    };
    let (plain, open0, errors0) = run(0.0);
    let (shy, open1, errors1) = run(1.0);
    assert!(plain > 5.0, "the two classes meet on this board: {plain:.1} mm");
    assert!(shy < 0.8 * plain, "{shy:.1} mm side by side with the wish, {plain:.1} mm without");
    assert!(open1 <= open0 && errors1 <= errors0, "{open1} open and {errors1} errors with the wish, {open0} and {errors0} without");
}

/// The wish holds against copper that stays, too: quiet nets laid again beside the loud ones that
/// are on the board already keep away from them as they do when all are laid together.
#[test]
fn a_net_laid_later_keeps_apart_from_the_copper_that_stays() {
    let (mut board, _) = kicad::parse(&synth::board(&SynthParams { parts: 30, seed: 4, layers: 2, placed: true, ..Default::default() })).unwrap();
    let like_default = |name: &str| NetClass { name: name.into(), clearance: board.rules.clearance, track_width: board.rules.track_width, via_dia: board.rules.via_dia, via_drill: board.rules.via_drill };
    board.classes = vec![like_default("Quiet"), like_default("Loud")];
    board.net_class = (0..board.nets.len()).map(|n| if n == 0 { 0 } else { [1, 2, 0][n % 3] }).collect();
    board.apart = vec![("Quiet".into(), "Loud".into(), 0.8)];
    // Laid without the wish, then the quiet nets taken up.
    route::route(&mut board, &RouteParams { shy: 0.0, ..RouteParams::default() }, &mut |_, _| true);
    let quiet: Vec<usize> = (1..board.nets.len()).filter(|&n| board.class_of(n).name == "Quiet").collect();
    board.tracks.retain(|t| !quiet.contains(&t.net));
    board.vias.retain(|v| !quiet.contains(&v.net));
    let run = |shy: f64| {
        let mut b = board.clone();
        pcbcraft::rework::link(&mut b, &quiet, &[], &RouteParams { shy, ..RouteParams::default() }, &mut |_, _| true);
        let near: f64 = classes::near(&b).iter().map(|n| n.length).sum();
        let rep = drc::check(&b);
        (near, rep.missing_links(), rep.violations.len())
    };
    let (plain, open0, errors0) = run(0.0);
    let (shy, open1, errors1) = run(1.0);
    assert!(plain > 5.0, "the two classes meet on this board: {plain:.1} mm");
    assert!(shy < 0.8 * plain, "{shy:.1} mm side by side with the wish, {plain:.1} mm without");
    assert!(open1 <= open0 && errors1 <= errors0, "{open1} open and {errors1} errors with the wish, {open0} and {errors0} without");
}

/// The wish holds against pads as against tracks: KiCad's rule is of all copper. A loud track
/// that would pass right by a quiet pad goes round it where the board is empty, and what is
/// near is seen whether it is a track, a via or a pad.
#[test]
fn a_track_keeps_apart_from_a_pad_of_the_other_class() {
    let src = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "Q")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "pad" (layer "F.Cu") (at 3 10) (property "Reference" "P1") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 27 10) (property "Reference" "P2") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 15 11.1) (property "Reference" "P3") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 2 "Q")))
)"#;
    let (mut board, _) = kicad::parse(src).unwrap();
    let like_default = |name: &str| NetClass { name: name.into(), clearance: board.rules.clearance, track_width: board.rules.track_width, via_dia: board.rules.via_dia, via_drill: board.rules.via_drill };
    board.classes = vec![like_default("Loud"), like_default("Quiet")];
    board.net_class = vec![0, 1, 2];
    board.apart = vec![("Quiet".into(), "Loud".into(), 1.0)];
    let run = |shy: f64| {
        let mut b = board.clone();
        route::route(&mut b, &RouteParams { shy, ..RouteParams::default() }, &mut |_, _| true);
        assert_eq!(drc::check(&b).missing_links(), 0);
        classes::near(&b).iter().map(|n| n.length).sum::<f64>()
    };
    let (plain, shy) = (run(0.0), run(1.0));
    // Straight past the pad, 0.5 mm from it: some 2 mm of the track is nearer than 1 mm.
    assert!(plain > 1.0, "{plain:.1} mm near the pad without the wish");
    assert!(shy < 0.3, "{shy:.1} mm near the pad with the wish, {plain:.1} mm without");
}

/// Parts sorted into component classes carry them through the board file, and classes that wish
/// to stand apart are placed apart where the board has the room, at no cost in overlaps.
#[test]
fn parts_stand_apart_where_they_can() {
    let (mut board, mut doc) = kicad::parse(&synth::board(&SynthParams { parts: 40, seed: 5, layers: 2, placed: true, ..Default::default() })).unwrap();
    let kind = |k: usize| -> Vec<String> { board.parts.iter().enumerate().filter(|(i, p)| i % 5 == k && p.has_nets()).map(|(_, p)| format!("\"{}\"", p.refdes)).collect() };
    let refs = [kind(0), kind(1)];
    let refs = |k: usize| &refs[k];
    let asked = format!(
        r#"{{"component_classes": [
            {{"name": "Quiet", "parts": [{}], "apart": {{"from": ["Loud", "Nobody"], "by": 4}}}},
            {{"name": "Loud", "parts": [{}, "X99"]}}
        ]}}"#,
        refs(0).join(", "),
        refs(1).join(", ")
    );
    let specs = classes::parse_part_specs(&Json::parse(&asked).unwrap()).unwrap();
    let plain = board.clone();
    let (changed, odd) = classes::apply_parts(&mut board, &specs);
    assert_eq!(changed.len(), refs(0).len() + refs(1).len());
    assert!(odd.iter().any(|w| w.contains("no part is called X99")), "{odd:?}");
    assert!(odd.iter().any(|w| w.contains("Nobody")), "{odd:?}");

    // Through the file, as KiCad carries them, and the wish through the rules beside it.
    for &i in &changed {
        doc.set_classes(i, &board.parts[i].classes);
    }
    let text = kicad::to_string(&board, &doc, &kicad::SaveOptions::default());
    let (mut board, _) = kicad::parse(&text).unwrap();
    assert_eq!(board.parts.iter().filter(|p| p.classes == ["Quiet"]).count(), refs(0).len());
    assert_eq!(board.parts.iter().filter(|p| p.classes == ["Loud"]).count(), refs(1).len());
    board.part_apart = classes::read_part_aparts(&classes::merge_rules("", &classes::part_rules(&specs)));
    assert_eq!(board.part_apart[0], ("Quiet".to_string(), "Loud".to_string(), 4.0));

    let run = |b: &Board, shy: f64| {
        let mut b = b.clone();
        let rep = place::place(&mut b, &PlaceParams { shy, ..PlaceParams::default() }, &mut |_, _| true);
        let where_: Vec<(Pt, f64)> = b.parts.iter().map(|p| (p.pos, p.rot)).collect();
        (classes::close(&b).len(), rep, drc::check(&b).count("courtyard"), where_)
    };
    let (close0, rep0, over0, _) = run(&board, 0.0);
    let (close1, rep1, over1, _) = run(&board, 1.0);
    let (close3, rep3, over3, _) = run(&board, 3.0);
    assert!(rep1.wished > 0 && rep0.wished == 0);
    assert!(close0 >= 6, "the two kinds meet on this board when nothing is wished: {close0} pairs");
    // The kinds are dealt out blindly here, so parts that wish apart are wired to each other:
    // a mild wish gives way to the wiring, a strong one less so.
    assert!(close1 < close0 && close3 * 2 <= close0, "{close1} and {close3} pairs too near with the wish, {close0} without");
    assert_eq!((rep1.close, rep3.close), (close1, close3), "the placer and the report count alike");
    assert!(over1 <= over0 && over3 <= over0, "{over1} and {over3} overlaps with the wish, {over0} without");
    assert!(rep1.wire_after < 1.25 * rep0.wire_after, "wiring {:.0} mm with the wish, {:.0} mm without", rep1.wire_after, rep0.wire_after);

    // A board without classes is placed as it always was, whatever is asked of shyness.
    assert_eq!(run(&plain, 0.0).3, run(&plain, 3.0).3);
}

/// A class that is insulated from the rest of the board keeps its large clearance to everything
/// else and a small one among its own nets, in the check, in the router and in KiCad's rules; and
/// a net given to a new class leaves the class that named it before.
#[test]
fn a_class_insulated_from_the_rest() {
    let (mut board, doc) = kicad::parse(&synth::board(&SynthParams { parts: 24, seed: 5, layers: 2, placed: true, ..Default::default() })).unwrap();
    let seen = classes::digest(&board);
    // Three nets that are neither supply nor ground: two for the insulated class, one outside it.
    let plain: Vec<&classes::NetInfo> = seen.iter().filter(|i| i.signs.is_empty() && i.pads <= 4).take(3).collect();
    assert_eq!(plain.len(), 3);
    let asked = format!(r#"{{"classes": [{{"name": "High", "clearance": 2.0, "among": 0.3, "nets": ["{}", "{}"]}}]}}"#, plain[0].name, plain[1].name);
    let specs = classes::parse_specs(&Json::parse(&asked).unwrap()).unwrap();
    assert_eq!(specs[0].among, Some(0.3));

    // An older class named one of the nets: it must not keep it.
    let mut project = Json::parse(&format!(r#"{{"net_settings": {{"classes": [{{"name": "Default"}}, {{"name": "Old", "clearance": 0.2}}], "netclass_patterns": [{{"netclass": "Old", "pattern": "{}"}}]}}}}"#, plain[0].name)).unwrap();
    classes::write_project(&mut project, &specs);
    let patterns = project.path(&["net_settings", "netclass_patterns"]).unwrap().as_arr().to_vec();
    assert!(patterns.iter().all(|p| p.get("netclass").and_then(|c| c.as_str()) != Some("Old")), "{patterns:?}");
    kicad::rules_from_project(&Json::parse(&project.pretty()).unwrap(), &mut board);

    // The rule for KiCad, and back from the rules file.
    let rules = classes::merge_rules("", &classes::rules(&specs));
    assert!(rules.contains("A.NetClass == 'High' && B.NetClass == 'High'") && rules.contains("(constraint clearance (min 0.3mm))"), "{rules}");
    board.among = classes::read_amongs(&rules);
    assert_eq!(board.among, vec![("High".to_string(), 0.3)]);

    let (a, b, c) = (plain[0].net, plain[1].net, plain[2].net);
    assert_eq!(board.pair_clearance(a, b), 0.3);
    assert_eq!(board.pair_clearance(a, c), 2.0);
    assert_eq!(board.pair_clearance(c, a), 2.0);

    // Routed with it, the board keeps both figures: the check, which knows them, finds nothing.
    route::route(&mut board, &RouteParams { grid: 0.2, ..RouteParams::default() }, &mut |_, _| true);
    let _ = doc;
    let rep = drc::check(&board);
    assert_eq!(rep.count("clearance"), 0, "{:?}", rep.violations.iter().filter(|v| v.kind == "clearance").map(|v| v.what.clone()).collect::<Vec<_>>());
    // And the large figure is really kept: no track of another net within 2 mm of a High track.
    let near = |x: &Track, y: &Track| x.layer == y.layer && pcbcraft::geom::dist_seg_seg(x.a, x.b, y.a, y.b) - x.width / 2.0 - y.width / 2.0 < 2.0 - 1e-6;
    let high = |n: usize| n == a || n == b;
    assert!(!board.tracks.iter().filter(|t| high(t.net)).any(|t| board.tracks.iter().filter(|u| !high(u.net)).any(|u| near(t, u))));
}

/// A class may wish for an edge of the board and keep out of a named area: the placer puts its
/// parts at that edge and outside the area, and the wishes travel in the design rules file.
#[test]
fn a_class_stands_at_its_edge_and_out_of_an_area() {
    use pcbcraft::classes::{parse_part_specs, part_rules, read_part_edges, read_part_out_ofs};
    use pcbcraft::json::Json;
    let specs = parse_part_specs(&Json::parse(r#"{"component_classes": [{"name": "Plugs", "parts": ["U1", "U2"], "edge": "top", "out_of": ["under"]}]}"#).unwrap()).unwrap();
    let rules = part_rules(&specs);
    assert_eq!(read_part_edges(&rules), vec![("Plugs".to_string(), "top".to_string())]);
    assert_eq!(read_part_out_ofs(&rules), vec![("Plugs".to_string(), "under".to_string())]);
    assert!(parse_part_specs(&Json::parse(r#"{"component_classes": [{"name": "X", "edge": "north"}]}"#).unwrap()).is_err());

    let (mut board, _) = kicad::parse(&synth::board(&SynthParams { parts: 30, seed: 4, layers: 2, placed: true, ..Default::default() })).unwrap();
    let bb = board.bbox();
    // The lower half of the board is the area; two parts are plugs.
    let mid = (bb.lo.y + bb.hi.y) / 2.0;
    board.areas.push(("under".to_string(), vec![pcbcraft::geom::Pt::new(bb.lo.x, mid), pcbcraft::geom::Pt::new(bb.hi.x, mid), bb.hi, pcbcraft::geom::Pt::new(bb.lo.x, bb.hi.y)]));
    let plugs: Vec<usize> = (0..board.parts.len()).filter(|&i| !board.parts[i].locked).take(2).collect();
    for &i in &plugs {
        board.parts[i].classes = vec!["Plugs".to_string()];
    }
    board.part_edge = read_part_edges(&rules);
    board.part_out_of = read_part_out_ofs(&rules);
    let rep = place::place(&mut board, &PlaceParams::default(), &mut |_, _| true);
    assert!(rep.overlap < 1e-6, "{}", rep.overlap);
    for &i in &plugs {
        let body = board.parts[i].abs_body();
        assert!(body.lo.y - bb.lo.y < 3.0, "{} stands {:.1} mm from the top edge", board.parts[i].refdes, body.lo.y - bb.lo.y);
        assert!(body.hi.y <= mid + 1e-6, "{} is in the area", board.parts[i].refdes);
    }
}

/// Ground left out of the class the supplies are in is told of (issue #35): it would be laid at
/// the default width beside supply tracks several times as wide. With ground in the class, or
/// with no supply wider than it, nothing is said.
#[test]
fn ground_narrower_than_the_supplies_is_told_of() {
    let (mut board, _) = kicad::parse(&synth::board(&SynthParams { parts: 30, seed: 1, layers: 4, placed: true, ..Default::default() })).unwrap();
    assert_eq!(classes::thin_grounds(&board), None, "nothing is sorted yet: every net has the same track");
    let seen = classes::digest(&board);
    let sign = |s: &str| seen.iter().find(|i| i.signs.iter().any(|x| x == s)).unwrap_or_else(|| panic!("no {s} net")).name.clone();
    let (ground, supply) = (sign("ground"), sign("supply"));
    let apply = |board: &mut Board, nets: &[&str]| {
        let asked = format!(r#"{{"classes": [{{"name": "Power", "track_width": 0.4, "nets": [{}]}}]}}"#, nets.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", "));
        let mut project = Json::obj(vec![]);
        classes::write_project(&mut project, &classes::parse_specs(&Json::parse(&asked).unwrap()).unwrap());
        board.classes.clear();
        board.net_class.iter_mut().for_each(|k| *k = 0);
        kicad::rules_from_project(&Json::parse(&project.pretty()).unwrap(), board);
    };
    apply(&mut board, &[&supply]);
    let said = classes::thin_grounds(&board).expect("ground is in Default, the supply in Power");
    assert!(said.contains(&format!("ground {ground} (")) && said.contains("class Default") && said.contains("(Power, track 0.4 mm)") && said.ends_with(&format!("pcbcraft widen BOARD {ground} widens what is laid already")), "{said}");
    assert_eq!(drc::check(&board).to_json(&board).get("thin_ground").and_then(|v| v.as_str()), Some(said.as_str()));
    apply(&mut board, &[&supply, &ground]);
    assert_eq!(classes::thin_grounds(&board), None);
    // Ground alone in the wide class is as it should be.
    apply(&mut board, &[&ground]);
    assert_eq!(classes::thin_grounds(&board), None);
}

/// A classes file is tried on a copy (issue #36): `try` says what it would change and leaves the
/// project as it was, --keep takes the board with its project file, and -o writes the board and
/// the project file elsewhere, also for a board outside the workspace.
#[test]
fn a_classes_file_is_tried_on_a_copy() {
    let exe = env!("CARGO_BIN_EXE_pcbcraft");
    let dir = std::env::temp_dir().join(format!("pcbcraft-classes-try-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("made")).unwrap();
    let run = |words: &[&str]| {
        let o = std::process::Command::new(exe).args(words).current_dir(&dir).env("PCBCRAFT_NO_DAEMON", "1").env("PCBCRAFT_NO_KICAD_CHECK", "1").env("PCBCRAFT_HOME", dir.join("home")).output().unwrap();
        (o.status.code(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };
    run(&["synth", "-o", "made/made.kicad_pcb", "--parts", "30", "--layers", "4", "--placed"]);
    let (code, said) = run(&["adopt", "made"]);
    assert_eq!(code, Some(0), "{said}");
    std::fs::write(dir.join("cls.json"), r#"{"classes": [{"name": "Power", "track_width": 0.4, "nets": ["VCC"]}]}"#).unwrap();
    let board = dir.join("home/made/kicad/made.kicad_pcb");
    let (pro, was) = (board.with_extension("kicad_pro"), std::fs::read(&board).unwrap());

    let (code, said) = run(&["try", "classes", "made", "--apply", "cls.json"]);
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains("a net class that was not there: Power") && said.contains("nets in another class: VCC (Default → Power)") && said.contains("kept       nothing"), "{said}");
    assert!(said.contains("warning    ground GND"), "{said}");
    assert!(!pro.exists() && std::fs::read(&board).unwrap() == was, "the project is as it was");

    // Outside the workspace: to another file with -o, never over the board itself.
    std::fs::create_dir_all(dir.join("copy")).unwrap();
    std::fs::copy(&board, dir.join("copy/b.kicad_pcb")).unwrap();
    let (code, said) = run(&["classes", "copy/b.kicad_pcb", "--apply", "cls.json", "-o", "copy/out.kicad_pcb"]);
    assert_eq!(code, Some(0), "{said}");
    assert!(dir.join("copy/out.kicad_pcb").is_file() && !dir.join("copy/b.kicad_pro").exists(), "{said}");
    assert!(std::fs::read_to_string(dir.join("copy/out.kicad_pro")).unwrap().contains("Power"));
    let (code, said) = run(&["classes", "copy/b.kicad_pcb", "--apply", "cls.json", "-o", "copy/b.kicad_pcb"]);
    assert_eq!(code, Some(2), "{said}");
    assert!(said.contains("does not write over a board there"), "{said}");

    let (code, said) = run(&["try", "classes", "made", "--apply", "cls.json", "--keep"]);
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains("kept       the result is the board now"), "{said}");
    let (b, _) = kicad::load(&board).unwrap();
    assert_eq!(b.class_of(b.nets.iter().position(|n| n == "VCC").unwrap()).name, "Power");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The fab's smallest features as KiCad's board minimums: the hole clearance and the rest are
/// the fab's then, not KiCad's defaults, when the board is read back (PCB-448).
#[test]
fn the_fabs_minimums_are_read_back_as_the_boards() {
    let fab = pcbcraft::maker::Maker::load("jlcpcb").unwrap();
    let mins = fab.minimums(4);
    let of = |k: &str| mins.iter().find(|m| m.0 == k).map(|m| m.1).unwrap();
    assert!(of("min_via_diameter") < 0.45 && of("min_through_hole_diameter") < 0.3, "the smallest via, not the standard: {mins:?}");
    let rules = Json::obj(mins.iter().map(|&(k, v)| (k, Json::from(v))).collect());
    let project = Json::obj(vec![("board", Json::obj(vec![("design_settings", Json::obj(vec![("rules", rules)]))]))]);
    let mut board = Board::default();
    let before = board.rules.clone();
    kicad::rules_from_project(&Json::parse(&project.pretty()).unwrap(), &mut board);
    assert_eq!((board.rules.hole_clearance, board.rules.hole_to_hole, board.rules.edge_clearance), (of("min_hole_clearance"), of("min_hole_to_hole"), of("min_copper_edge_clearance")));
    assert!(board.rules.hole_clearance < before.hole_clearance, "KiCad's default 0.25 is not the fab's");
}

/// Vias under the project's minimums are counted by size: KiCad's check calls each an error
/// (PCB-463).
#[test]
fn vias_under_the_projects_minimums_are_counted() {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (via (at 5 5) (size 0.3) (drill 0.15) (layers "F.Cu" "B.Cu") (net 1))
  (via (at 7 5) (size 0.3) (drill 0.15) (layers "F.Cu" "B.Cu") (net 1))
  (via (at 9 5) (size 0.45) (drill 0.2) (layers "F.Cu" "B.Cu") (net 1)))"#;
    let (mut b, _) = kicad::parse(text).unwrap();
    assert!(drc::vias_under_minimums(&b).is_empty(), "no minimums, none under");
    let project = Json::parse(r#"{"board": {"design_settings": {"rules": {"min_via_diameter": 0.45, "min_through_hole_diameter": 0.2, "min_via_annular_width": 0.1}}}}"#).unwrap();
    kicad::rules_from_project(&project, &mut b);
    assert_eq!(drc::vias_under_minimums(&b), vec![(0.3, 0.15, 2)]);
}

/// Lengths held against a clock's (PCB-425): parsed with patterns, written as KiCad's skew over
/// the window's width, read back, and tuned into the window on a routed board.
#[test]
fn lengths_held_against_a_clock_are_written_read_back_and_tuned_into_its_window() {
    // A board on which the three nets have room to grow: most seeds leave one of them none, and
    // which do changes with the routing.
    let (mut board, _) = kicad::parse(&synth::board(&SynthParams { parts: 30, seed: 2, layers: 2, placed: true, ..Default::default() })).unwrap();
    route::route(&mut board, &RouteParams::default(), &mut |_, _| true);
    let mut by_length: Vec<(f64, usize)> = (1..board.nets.len()).map(|n| (tune::length(&board, n, None), n)).filter(|(l, _)| *l > 6.0).collect();
    by_length.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Three nets of like length are to come within 5 mm below a clock 6 to 12 mm longer.
    let (clock_len, clock) = *by_length.iter().find(|x| x.0 > by_length[2].0 + 6.0 && x.0 < by_length[0].0 + 12.0).expect("a net to stand for the clock");
    let nets: Vec<String> = by_length.iter().take(3).map(|x| board.nets[x.1].clone()).collect();
    let spec = Json::parse(&format!(
        r#"{{"classes": [{{"name": "ADDR", "nets": [], "against": [{{"nets": ["{}", "{}", "{}"], "clock": ["{}"], "from": -5, "to": 0}}]}}]}}"#,
        nets[0], nets[1], nets[2], board.nets[clock]
    ))
    .unwrap();
    let mut specs = classes::parse_specs(&spec).unwrap();
    classes::expand_matches(&mut specs, &board.nets);
    let rules = format!("# pcbcraft: classes\n{}{}\n", classes::rules(&specs), "# pcbcraft: end");
    assert!(rules.contains("(constraint skew (max 5.0000mm))"), "{rules}");
    // The clock is in a rule with them too, so that KiCad sees the group fall short of it (PCB-470).
    let with_clock = rules.split("(rule ").find(|r| r.starts_with("\"pcbcraft beside the clock")).expect(&rules);
    assert!(with_clock.contains(&format!("A.NetName == '{}'", board.nets[clock])) && with_clock.contains(&format!("A.NetName == '{}'", nets[0])) && with_clock.contains("(max 5.0000mm)"), "{rules}");
    let read = classes::read_against(&rules);
    assert_eq!(read.len(), 1, "{rules}");
    assert_eq!(read[0].0, "ADDR");
    assert_eq!(read[0].1, specs[0].against[0]);
    let before = drc::check(&board);
    let t = tune::tune_against(&mut board, &read[0].1, None, &TuneParams::default());
    assert!(t.missing.is_empty() && (t.clock - clock_len).abs() < 1e-6, "{t:?}");
    assert!(t.bumps > 0, "{t:?}");
    for (x, y) in t.before.iter().zip(&t.after) {
        assert!(y >= x, "nothing gets shorter: {t:?}");
        assert!(*y <= clock_len + 1e-6, "nothing past the clock: {t:?}");
    }
    assert!(t.outside().is_empty(), "all came into the window: {t:?}");
    let after = drc::check(&board);
    assert_eq!((after.violations.len(), after.missing_links()), (before.violations.len(), before.missing_links()));
}

/// A clock shorter than the nets held against it is made longer, as tune shortens nothing (PCB-562):
/// only where that leaves fewer of them outside their window, its pair together, and never a clock
/// that is to be kept.
#[test]
fn a_clock_shorter_than_its_nets_is_made_longer_where_that_brings_them_in() {
    // Straight tracks 5 mm apart, one net each, between two pads; the last two locked or not.
    let lengths = [("CK_P", 20.0), ("CK_N", 20.1), ("D0", 26.0), ("D1", 19.5), ("D2", 19.6)];
    let make = |lock: bool| {
        let mut nets = String::from("  (net 0 \"\")\n");
        let mut body = String::new();
        for (k, (name, l)) in lengths.iter().enumerate() {
            let (n, y) = (k + 1, 5.0 + 5.0 * k as f64);
            nets += &format!("  (net {n} \"{name}\")\n");
            for (r, x) in [("A", 5.0), ("B", 5.0 + l)] {
                body += &format!("  (footprint \"pad\" (layer \"F.Cu\") (at {x} {y}) (property \"Reference\" \"{r}{n}\" (at 0 -2) (layer \"F.SilkS\"))\n    (pad \"1\" smd rect (at 0 0) (size 0.6 0.6) (layers \"F.Cu\" \"F.Mask\") (net {n} \"{name}\")))\n");
            }
            let locked = if lock && k > 2 { "(locked yes) " } else { "" };
            body += &format!("  (segment (start 5 {y}) (end {} {y}) (width 0.2) {locked}(layer \"F.Cu\") (net {n}))\n", 5.0 + l);
        }
        let text = format!("(kicad_pcb (version 20241229) (generator \"test\")\n  (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n{nets}  (gr_rect (start 0 0) (end 40 32) (layer \"Edge.Cuts\"))\n{body})");
        kicad::parse(&text).unwrap().0
    };
    let names = |l: &[&str]| l.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let group = classes::Against { nets: names(&["D0", "D1", "D2"]), clock: names(&["CK_P", "CK_N"]), from: -1.0, to: 0.5 };
    let pair = classes::Match { nets: names(&["CK_P", "CK_N"]), within: 0.2 };
    let run = |b: &mut Board, keep: &[String]| tune::tune_all_against(b, &[group.clone()], &[pair.clone()], keep, None, &TuneParams::default());

    let mut b = make(false);
    let before = drc::check(&b);
    let (t, raised) = run(&mut b, &[]);
    assert_eq!(raised.len(), 1, "{t:?}");
    assert_eq!(raised[0].outside, (1, 0), "{raised:?}");
    assert!((raised[0].after[0] - raised[0].after[1]).abs() <= 0.2 + 1e-6 && raised[0].after[0] < 25.7, "{raised:?}");
    assert!(t[0].ok(), "{t:?}");
    assert_eq!(drc::check(&b).violations.len(), before.violations.len());

    // The others cannot follow: one net outside is better than two.
    let mut b = make(true);
    let (t, raised) = run(&mut b, &[]);
    assert!(raised.is_empty() && t[0].outside().len() == 1 && (t[0].clock - 20.0).abs() < 1e-6, "{t:?} {raised:?}");

    let mut b = make(false);
    let (t, raised) = run(&mut b, &names(&["CK_N"]));
    assert!(raised.is_empty() && (t[0].clock - 20.0).abs() < 1e-6, "{t:?} {raised:?}");
}

#[test]
fn a_class_for_one_run_takes_the_rules_of_its_class_and_is_gone_after() {
    use pcbcraft::board::{Board, NetClass};
    let class = |name: &str| NetClass { name: name.into(), clearance: 0.2, track_width: 0.2, via_dia: 0.6, via_drill: 0.3 };
    let mut b = Board::default();
    b.nets = vec!["".into(), "D0".into(), "D1".into()];
    b.classes = vec![class("Default"), class("DDR")];
    b.net_class = vec![0, 2, 0];
    b.apart = vec![("DDR".into(), "Power".into(), 0.5)];
    b.class_layers = vec![("DDR".into(), vec!["F.Cu".into()])];
    b.class_no_vias = vec!["DDR".into()];
    let kept = b.keep_classes();
    let own = b.add_run_class(class("link D0"), "DDR", &[1], true);
    assert_eq!(b.class_of(1).name, "link D0");
    assert_eq!(b.net_class[1], own);
    assert!(b.apart.contains(&("link D0".into(), "Power".into(), 0.5)));
    assert!(b.class_layers.iter().any(|(c, l)| c == "link D0" && l == &vec!["F.Cu".to_string()]));
    assert!(b.no_vias(1));
    // Without its wishes to keep apart.
    b.add_run_class(class("pair DDR"), "DDR", &[2], false);
    assert_eq!(b.apart.len(), 2);
    kept.restore(&mut b);
    assert_eq!(b.class_of(1).name, "DDR");
    assert_eq!((b.classes.len(), b.apart.len(), b.class_layers.len(), b.class_no_vias.len()), (2, 1, 1, 1));
}
