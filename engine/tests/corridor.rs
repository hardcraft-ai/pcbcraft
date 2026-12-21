// SPDX-License-Identifier: Apache-2.0
//! A corridor: a bundle of nets led along a path somebody gave, by either router.

use pcbcraft::board::Board;
use pcbcraft::geom::Pt;
use pcbcraft::route::{RouteParams, RouterKind};
use pcbcraft::{corridor, drc, kicad, link};

const NETS: usize = 6;

/// A board 40 by 30 mm: six pads in a column at the left, the same six nets in a column at the
/// right, straight across from them, and a pad of the first net far off at the bottom.
fn board() -> Board {
    let mut b = kicad::parse(&board_text()).unwrap().0;
    b.rules.clearance = 0.2;
    b.rules.track_width = 0.2;
    b
}

/// The board of [`board`] as a file says it.
fn board_text() -> String {
    let mut text = String::from(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "")
"#,
    );
    for n in 1..=NETS {
        text.push_str(&format!("  (net {n} \"D{n}\")\n"));
    }
    text.push_str("  (gr_rect (start 0 0) (end 40 30) (stroke (width 0.05) (type solid)) (fill no) (layer \"Edge.Cuts\"))\n");
    for (name, x) in [("J1", 5.0), ("J2", 35.0)] {
        text.push_str(&format!("  (footprint \"row\" (layer \"F.Cu\") (at {x} 6) (property \"Reference\" \"{name}\" (at 0 -2) (layer \"F.SilkS\"))\n"));
        for n in 1..=NETS {
            text.push_str(&format!("    (pad \"{n}\" smd rect (at 0 {}) (size 0.6 0.6) (layers \"F.Cu\" \"F.Mask\") (net {n} \"D{n}\"))\n", n as f64 - 1.0));
        }
        text.push_str("  )\n");
    }
    text.push_str("  (footprint \"pad\" (layer \"F.Cu\") (at 20 3) (property \"Reference\" \"TP1\" (at 0 -2) (layer \"F.SilkS\"))\n    (pad \"1\" smd rect (at 0 0) (size 0.6 0.6) (layers \"F.Cu\" \"F.Mask\") (net 1 \"D1\")))\n)");
    text
}

/// The way round: down from the left column, along the bottom, up to the right column.
fn path() -> Vec<Pt> {
    corridor::parse("5,8.5,12,8.5,12,24,28,24,28,8.5,35,8.5").unwrap()
}

#[test]
fn the_path_is_read_and_a_bad_one_refused() {
    assert_eq!(path().len(), 6);
    assert_eq!(corridor::parse("1,2;3,4").unwrap().len(), 2);
    for bad in ["", "1,2", "1,2,3", "1,2,x,4", "1,2,1,2"] {
        assert!(corridor::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_corridor_given_by_parts_is_read_as_the_command_line_reads_it() {
    let b = board();
    // The app gives the path as points: one that repeats the one before is taken out, as
    // `parse` takes it out of the words.
    let mut p = path();
    p.insert(2, p[1]);
    let on = vec!["B".to_string(), "F.Cu".to_string()];
    let s = corridor::Spec::from_parts(&b, p, Some(2.0), &on, None).unwrap();
    assert_eq!(s.path, path());
    let at = |n: &str| b.layers.iter().position(|l| l == n).unwrap();
    assert_eq!(s.on, vec![at("B.Cu"), at("F.Cu")], "the layers in the order named");
    let e = corridor::Spec::from_parts(&b, path(), None, &["In7.Cu".to_string()], None).unwrap_err();
    assert!(e.contains("--on In7.Cu") && e.contains("copper layers are"), "{e}");
    assert!(corridor::Spec::from_parts(&b, vec![Pt::new(1.0, 1.0), Pt::new(1.0, 1.0)], None, &[], None).is_err());
}

#[test]
fn a_pad_away_from_the_corridor_is_told_as_left_not_as_failed() {
    let mut b = board();
    let nets: Vec<usize> = (1..=NETS).collect();
    let mut ask = link::Ask { nets, ..Default::default() };
    let spec = corridor::Spec::from_parts(&b, path(), Some(6.0), &[], None).unwrap();
    corridor::prepare(&b, &mut ask, &spec, &mut |_| {}).unwrap();
    assert_eq!(ask.away.len(), 1, "{:?}", ask.away);
    let said = std::cell::RefCell::new(Vec::<String>::new());
    link::run(&mut b, &ask, &RouteParams::default(), &|l| said.borrow_mut().push(l));
    let said = said.into_inner();
    let tp = b.net_name(ask.away[0].0).to_string();
    assert!(said.iter().any(|l| l.starts_with("  left ") && l.contains("TP1.1")), "{said:#?}");
    assert!(!said.iter().any(|l| l.starts_with("  failed ") && l.contains(&tp)), "{said:#?}");
}

#[test]
fn the_walls_close_round_the_strip_and_the_pads() {
    let b = board();
    let nets: Vec<usize> = (1..=NETS).collect();
    assert!((corridor::bundle_width(&b, &nets) - 2.6).abs() < 1e-9);
    let w = corridor::walls(&b, &nets, &path(), Some(4.0)).unwrap();
    assert_eq!(w.fits, 9, "{w:?}");
    assert!((w.length - 61.0).abs() < 1e-9);
    assert_eq!(w.ends, vec![("J1".to_string(), NETS), ("J2".to_string(), NETS)]);
    assert_eq!(w.away, vec!["TP1.1".to_string()], "the pad far off is told of");
    // No wall inside the corridor: along the middle of the path and round the pads nothing is near.
    let near = |p: Pt| w.fence.iter().any(|k| pcbcraft::geom::poly_sdf(p, &k.poly) < 0.5);
    for leg in path().windows(2) {
        for k in 0..=20 {
            let p = leg[0] + (leg[1] - leg[0]) * (k as f64 / 20.0);
            assert!(!near(p), "a wall at {p:?}");
        }
    }
    // And closed: a straight line from the left column to the right one, outside the strip, meets a wall.
    let crossed = (0..=600).filter(|k| near(Pt::new(5.0 + 30.0 * *k as f64 / 600.0, 4.0))).count();
    assert!(crossed > 0, "the straight way across is not walled");
    // The default width has room for the bundle twice over.
    assert!((corridor::walls(&b, &nets, &path(), None).unwrap().width - 5.2).abs() < 1e-9);
    // A path that comes near none of the pads is refused.
    assert!(corridor::walls(&b, &nets, &corridor::parse("15,20,25,20").unwrap(), Some(2.0)).is_err());
    let lines = corridor::lines(&w, NETS, Some(1));
    assert!(lines[0].starts_with("corridor   4.00 mm wide, 61.0 mm long: 9 of these nets' tracks fit side by side on a layer; their pads at J1 (6), J2 (6)"), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("TP1.1")), "{lines:?}");
}

/// The lanes: one for each net, side by side, in the order of the pads, round every turn of the
/// path with no sharp corner, and clear of everything.
#[test]
fn the_lanes_lie_side_by_side_in_the_order_of_the_pads() {
    let b = board();
    let nets: Vec<usize> = (1..=NETS).rev().collect();
    let w = corridor::lanes(&b, &nets, &path(), 0, None, None).unwrap();
    assert_eq!(w.order, (1..=NETS).collect::<Vec<_>>(), "from the left of the path, whatever order they were named in");
    assert!(w.crossed.is_empty());
    assert!((w.width - 2.2).abs() < 1e-9, "six tracks of 0.2 and five gaps of 0.2: {}", w.width);
    // Gate, two points at each of the four turns, gate: nine pieces a lane, and two more at
    // each end for its fan.
    assert_eq!(w.tracks.len(), NETS * 13);
    let mut laid = b.clone();
    laid.tracks.extend(w.tracks.iter().cloned());
    let chk = drc::check(&laid);
    assert_eq!(chk.count("clearance") + chk.count("edge"), 0, "{:?}", chk.violations);
    assert_eq!((chk.acute_corners, chk.right_corners), (0, 0), "every turn of 90 degrees is taken in two of 45");
    // Side by side all the way: 0.4 mm from middle to middle on the long leg at the bottom.
    let mut ys: Vec<f64> = w.tracks.iter().filter(|t| (t.a.y - t.b.y).abs() < 1e-9 && t.a.y > 20.0).map(|t| t.a.y).collect();
    ys.sort_by(f64::total_cmp);
    assert_eq!(ys.len(), NETS);
    assert!(ys.windows(2).all(|p| (p[1] - p[0] - 0.4).abs() < 1e-9), "{ys:?}");
    // At the gates the lanes stand twice as far apart, 0.8 mm, and all begin in one line.
    let mut gate: Vec<(f64, f64)> = w.order.iter().map(|&n| w.tracks.iter().filter(|t| t.net == n).map(|t| if t.a.x < t.b.x { (t.a.x, t.a.y) } else { (t.b.x, t.b.y) }).fold((f64::INFINITY, 0.0), |m, p| if p.0 < m.0 { p } else { m })).collect();
    assert!(gate.iter().all(|g| (g.0 - 6.3).abs() < 1e-9), "{gate:?}");
    gate.sort_by(|x, y| x.1.total_cmp(&y.1));
    assert!(gate.windows(2).all(|p| (p[1].1 - p[0].1 - 0.8).abs() < 1e-9), "{gate:?}");
    assert!((w.gate - 4.2).abs() < 1e-9);
    // The lanes begin clear of the pads, with room to fan in.
    assert!(w.tracks.iter().all(|t| t.a.x.min(t.b.x) > 6.29 && t.a.x.max(t.b.x) < 33.71));
    // Something in the way is told, and nothing is laid.
    let mut blocked = b.clone();
    blocked.tracks.push(pcbcraft::board::Track { a: Pt::new(18.0, 20.0), b: Pt::new(18.0, 28.0), width: 0.2, layer: 0, net: 1, locked: true });
    let e = corridor::lanes(&blocked, &(2..=NETS).collect::<Vec<_>>(), &path(), 0, None, None).unwrap_err();
    assert!(matches!(e, corridor::Refused::Blocked { .. }), "{e}");
    let e = e.to_string();
    assert!(e.contains("the way is not free"), "{e}");
    // A turn too sharp for the bundle is refused.
    let e = corridor::lanes(&b, &nets, &corridor::parse("5,8.5,12,8.5,12,10,5,10.5").unwrap(), 0, None, None).unwrap_err();
    assert!(matches!(e, corridor::Refused::Shape(_)), "{e}");
    let e = e.to_string();
    assert!(e.contains("--corridor"), "{e}");
}

/// The bundle is laid along the path and both routers join its ends to the pads inside the
/// corridor: nothing is left open but the pad that stands away from it.
#[test]
fn a_bundle_goes_the_way_it_is_led() {
    for kind in [RouterKind::Grid, RouterKind::Free] {
        let mut b = board();
        let nets: Vec<usize> = (1..=NETS).collect();
        let w = corridor::walls(&b, &nets, &path(), Some(5.0)).unwrap();
        let bundle = corridor::lanes(&b, &nets, &path(), 0, None, None).unwrap();
        let mut fence = link::fence(&b, &[], Some("F.Cu")).unwrap();
        fence.extend(w.fence.clone());
        let ask = link::Ask { nets: nets.clone(), fence, anew: true, lanes: bundle.tracks.clone(), ..Default::default() };
        let p = RouteParams { router: kind, grid: 0.1, ..RouteParams::default() };
        let said = std::cell::RefCell::new(Vec::new());
        link::run(&mut b, &ask, &p, &|l| said.borrow_mut().push(l));
        let chk = drc::check(&b);
        let open: usize = chk.unconnected.iter().map(|u| u.1).sum();
        assert_eq!(open, 1, "{}: only TP1 stays unjoined: {:?}\n{}", kind.name(), chk.unconnected, said.borrow().join("\n"));
        assert_eq!(chk.count("clearance") + chk.count("edge") + chk.count("keepout"), 0, "{}: {:?}", kind.name(), chk.violations);
        assert!(b.vias.is_empty(), "{}", kind.name());
        for t in &b.tracks {
            for k in 0..=4 {
                let q = t.a + (t.b - t.a) * (k as f64 / 4.0);
                assert!(corridor::holds(&b, &nets, &path(), 5.0, q), "{}: {} leaves the corridor at {q:?}", kind.name(), b.net_name(t.net));
            }
        }
        // The lanes are there as they were laid.
        let kept = bundle.tracks.iter().filter(|l| b.tracks.iter().any(|t| t.net == l.net && t.a == l.a && t.b == l.b)).count();
        assert!(kept >= bundle.tracks.len() - 2 * NETS, "{}: {kept} of {} lane pieces left", kind.name(), bundle.tracks.len());
    }
}

/// A connector with its pads in two rows, one behind the other and half a step aside: the lanes
/// come in the order of the pads across the path, not in that of their angles from the gate, and
/// where the pads stand barely wider than the bundle the fan keeps the lanes' own distance.
#[test]
fn rows_one_behind_the_other_come_out_interleaved() {
    let mut text = String::from("(kicad_pcb (version 20241229) (generator \"test\")\n  (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n  (net 0 \"\")\n");
    for n in 1..=8 {
        text.push_str(&format!("  (net {n} \"D{n}\")\n"));
    }
    text.push_str("  (gr_rect (start 0 0) (end 40 30) (stroke (width 0.05) (type solid)) (fill no) (layer \"Edge.Cuts\"))\n");
    text.push_str("  (footprint \"two rows\" (layer \"F.Cu\") (at 5 6) (property \"Reference\" \"J1\" (at 0 -2) (layer \"F.SilkS\"))\n");
    for n in 1..=8 {
        text.push_str(&format!("    (pad \"{n}\" smd rect (at {} {}) (size 0.8 0.3) (layers \"F.Cu\" \"F.Mask\") (net {n} \"D{n}\"))\n", ((n - 1) % 2) as f64 * 1.2, (n - 1) as f64 * 0.5));
    }
    text.push_str("  )\n  (footprint \"side\" (layer \"F.Cu\") (at 35 14) (property \"Reference\" \"U2\" (at 0 -2) (layer \"F.SilkS\"))\n");
    for n in 1..=8 {
        text.push_str(&format!("    (pad \"{n}\" smd rect (at 0 {}) (size 1.0 0.35) (layers \"F.Cu\" \"F.Mask\") (net {n} \"D{n}\"))\n", (n - 1) as f64 * 0.65));
    }
    text.push_str("  )\n)");
    let mut b = kicad::parse(&text).unwrap().0;
    b.rules.clearance = 0.2;
    b.rules.track_width = 0.2;
    let nets: Vec<usize> = (1..=8).collect();
    let way = corridor::parse("7,7.75,15,7.75,15,24,27,24,27,16.275,34,16.275").unwrap();
    let bundle = corridor::lanes(&b, &nets, &way, 0, None, None).unwrap();
    assert_eq!(bundle.order, nets);
    assert!(bundle.crossed.is_empty());
    // Pads 0.5 and 0.65 mm apart, lanes 0.4 mm: the gates are wider than the bundle, and less
    // than twice as wide.
    assert!(bundle.gate > bundle.width + 0.5 && bundle.gate < 2.0 * bundle.width - 0.5, "{}", bundle.gate);
    for kind in [RouterKind::Grid, RouterKind::Free] {
        let mut b = b.clone();
        let w = corridor::walls(&b, &nets, &way, None).unwrap();
        let mut fence = link::fence(&b, &[], Some("F.Cu")).unwrap();
        fence.extend(w.fence.clone());
        let ask = link::Ask { nets: nets.clone(), fence, anew: true, lanes: bundle.tracks.clone(), ..Default::default() };
        let p = RouteParams { router: kind, grid: 0.1, ..RouteParams::default() };
        let said = std::cell::RefCell::new(Vec::new());
        let done = link::run(&mut b, &ask, &p, &|l| said.borrow_mut().push(l));
        assert!(done.good(), "{}:\n{}", kind.name(), said.borrow().join("\n"));
        // The pads the lanes stood on for the routing are gone with it.
        assert_eq!(b.parts.len(), 2, "{}", kind.name());
        assert!(drc::check(&b).unconnected.is_empty(), "{}", kind.name());
    }
}

/// Other copper in a lane of the path as given: the bundle is refused there, and fitted beside
/// it where the corridor is wide enough to go round.
#[test]
fn a_leg_is_moved_aside_where_the_path_is_not_free() {
    let mut b = board();
    // A short piece of the first net across the middle of the bottom leg.
    b.tracks.push(pcbcraft::board::Track { a: Pt::new(20.0, 23.9), b: Pt::new(20.0, 24.1), width: 0.2, layer: 0, net: 1, locked: true });
    let nets: Vec<usize> = (2..=NETS).collect();
    let e = corridor::lanes(&b, &nets, &path(), 0, None, None).unwrap_err();
    assert!(matches!(e, corridor::Refused::Blocked { .. }), "{e}");
    let e = e.to_string();
    assert!(e.contains("the way is not free"), "{e}");
    // In a corridor no wider than the bundle there is nowhere to go.
    let narrow = corridor::fit(&b, &nets, &path(), 0, None, None, 2.0).unwrap_err();
    assert!(matches!(narrow, corridor::Refused::BlockedAside { .. }), "{narrow}");
    let narrow = narrow.to_string();
    assert!(narrow.contains("the way is not free"), "{narrow}");
    let (bundle, way, aside) = corridor::fit(&b, &nets, &path(), 0, None, None, 5.0).unwrap();
    assert!(aside > 1.0 && aside < 1.61, "{aside}");
    assert_eq!(way.len(), path().len());
    // The ends meet the middle of the five nets' pads, half a millimetre below the path given.
    assert!((way[0].y - 9.0).abs() < 1e-9 && (way[5].y - 9.0).abs() < 1e-9 && way[0].x == 5.0 && way[5].x == 35.0, "{way:?}");
    assert!((way[2].y - way[3].y).abs() < 1e-9 && (way[2].y - 24.0).abs() > 1.0, "{way:?}");
    let mut laid = b.clone();
    laid.tracks.extend(bundle.tracks.iter().cloned());
    let chk = drc::check(&laid);
    assert_eq!(chk.count("clearance") + chk.count("edge"), 0, "{:?}", chk.violations);
    // A free path that meets its pads in their middle comes back as it was given.
    let all: Vec<usize> = (1..=NETS).collect();
    let (_, same, none) = corridor::fit(&board(), &all, &path(), 0, None, None, 5.0).unwrap();
    assert!(none == 0.0 && same == path());
    // One that ends beside the middle of its pads is moved over to it.
    let beside = corridor::parse("5,8.0,12,8.0,12,24,28,24,28,8.5,35,8.5").unwrap();
    // (as far as the corridor has room for the fan: 6 mm here, for a fan 4.2 mm wide).
    let (_, met, by) = corridor::fit(&board(), &all, &beside, 0, None, None, 6.0).unwrap();
    assert!((by - 0.5).abs() < 1e-9 && (met[0].y - 8.5).abs() < 1e-9 && (met[1].y - 8.5).abs() < 1e-9, "{by} {met:?}");
}

/// A ball field at one end with an empty row through it, as a processor has: four nets on the
/// balls either side of that channel near its far end, every other ball ground. The path starts in
/// the channel, where there is no room for a fan: the lanes end there and are led on to their
/// balls between the others, and both routers join every net on the one layer, with no via and
/// no fault.
#[test]
fn a_bundle_comes_out_of_a_ball_field() {
    const N: usize = 4;
    let mut text = String::from("(kicad_pcb (version 20241229) (generator \"test\")\n  (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n  (net 0 \"\")\n");
    for n in 1..=N {
        text.push_str(&format!("  (net {n} \"D{n}\")\n"));
    }
    text.push_str("  (net 5 \"GND\")\n");
    text.push_str("  (gr_rect (start 0 0) (end 40 30) (stroke (width 0.05) (type solid)) (fill no) (layer \"Edge.Cuts\"))\n");
    // Columns 0..7 at x = 5 + 0.8 c, rows 0..6 at y = 12.6 + 0.8 r, row 3 (y 15) empty. The nets
    // on columns 2 and 3, rows 2 and 4: D1 above and D2 below at column 2, D3 and D4 at 3.
    text.push_str("  (footprint \"bga\" (layer \"F.Cu\") (at 5 12.6) (property \"Reference\" \"U1\" (at 0 -2) (layer \"F.SilkS\"))\n");
    for c in 0..8 {
        for r in 0..7 {
            if r == 3 {
                continue;
            }
            let net = match (c, r) {
                (2, 2) => 1,
                (2, 4) => 2,
                (3, 2) => 3,
                (3, 4) => 4,
                _ => 5,
            };
            let name = if net == 5 { "GND".to_string() } else { format!("D{net}") };
            text.push_str(&format!("    (pad \"{}{}\" smd circle (at {:.1} {:.1}) (size 0.4 0.4) (layers \"F.Cu\" \"F.Mask\") (net {net} \"{name}\"))\n", (b'A' + r as u8) as char, c + 1, 0.8 * c as f64, 0.8 * r as f64));
        }
    }
    text.push_str("  )\n  (footprint \"row\" (layer \"F.Cu\") (at 35 14.25) (property \"Reference\" \"J2\" (at 0 -2) (layer \"F.SilkS\"))\n");
    for n in 1..=N {
        text.push_str(&format!("    (pad \"{n}\" smd rect (at 0 {:.2}) (size 0.8 0.3) (layers \"F.Cu\" \"F.Mask\") (net {n} \"D{n}\"))\n", (n - 1) as f64 * 0.5));
    }
    text.push_str("  )\n)");
    let mut b = kicad::parse(&text).unwrap().0;
    b.rules.clearance = 0.1;
    b.rules.track_width = 0.1;
    let nets: Vec<usize> = (1..=N).collect();
    let way = corridor::parse("6.2,15,34,15").unwrap();
    let bundle = corridor::lanes(&b, &nets, &way, 0, None, None).unwrap();
    assert_ne!(bundle.kinds[0], corridor::End::Fan, "no room for a fan in the channel");
    for kind in [RouterKind::Grid, RouterKind::Free] {
        let mut b = b.clone();
        let w = corridor::walls(&b, &nets, &way, None).unwrap();
        let mut fence = link::fence(&b, &[], Some("F.Cu")).unwrap();
        fence.extend(w.fence.clone());
        let ask = link::Ask { nets: nets.clone(), fence, anew: true, lanes: bundle.tracks.clone(), ..Default::default() };
        let p = RouteParams { router: kind, grid: 0.05, ..RouteParams::default() };
        let said = std::cell::RefCell::new(Vec::new());
        link::run(&mut b, &ask, &p, &|l| said.borrow_mut().push(l));
        let chk = drc::check(&b);
        let open: Vec<&str> = chk.unconnected.iter().filter(|u| nets.contains(&u.0)).map(|u| b.net_name(u.0)).collect();
        assert!(open.is_empty(), "{}: open {open:?}\n{}", kind.name(), said.borrow().join("\n"));
        assert_eq!(chk.faults(), 0, "{}: {:?}", kind.name(), chk.violations);
        assert!(b.vias.is_empty(), "{}", kind.name());
    }
}

/// A corridor named is kept with the board, and a whole routing lays it first and the rest round
/// it; --no-corridors leaves it out (PCB-434).
#[test]
fn a_corridor_kept_by_name_is_laid_by_a_whole_routing() {
    let exe = env!("CARGO_BIN_EXE_pcbcraft");
    let dir = std::env::temp_dir().join(format!("pcbcraft-corridor-kept-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("bus.kicad_pcb");
    std::fs::write(&f, board_text()).unwrap();
    let run = |words: &[&str]| {
        let o = std::process::Command::new(exe).args(words).current_dir(&dir).env("PCBCRAFT_NO_DAEMON", "1").env("PCBCRAFT_NO_KICAD_CHECK", "1").env("PCBCRAFT_HOME", dir.join("home")).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
    };
    let laid = dir.join("laid.kicad_pcb");
    let said = run(&["route", f.to_str().unwrap(), "--link", "D1,D2,D3,D4,D5,D6", "--corridor", "5,8.5,12,8.5,12,24,28,24,28,8.5,35,8.5", "--corridor-width", "5", "--on", "F.Cu", "--name", "BUS", "-o", laid.to_str().unwrap()]);
    let (f, fs) = (laid.clone(), laid.to_str().unwrap());
    assert!(said.contains("corridor   BUS kept"), "{said}");
    assert!(run(&["corridors", fs]).contains("corridor   BUS: pcbcraft route BOARD --link D1,D2,D3,D4,D5,D6 --corridor"));
    // Drawn over the board in a picture and in the app's view (PCB-435).
    let svg = dir.join("bus.svg");
    assert!(run(&["render", fs, "-o", svg.to_str().unwrap()]).contains("with the corridor(s) BUS"));
    let pic = std::fs::read_to_string(&svg).unwrap();
    assert!(pic.contains("#ffb000") && pic.contains(">BUS</text>") && pic.contains("stroke-width=\"5.000\""), "{pic}");
    let view = run(&["scene", fs, "--view"]);
    assert!(view.contains("\"corridors\":[{\"name\":\"BUS\",\"width\":5"), "{}", &view[..view.len().min(400)]);
    let low = |file: &std::path::Path| {
        let b = kicad::load(file).unwrap().0;
        let d3 = b.net_id("D3").unwrap();
        (b.tracks.iter().any(|t| t.net == d3 && t.a.y > 20.0), b.tracks.iter().any(|t| t.locked) || b.vias.iter().any(|v| v.locked))
    };
    let whole = dir.join("whole.kicad_pcb");
    let said = run(&["route", fs, "-o", whole.to_str().unwrap()]);
    assert!(said.contains("corridor   BUS:"), "{said}");
    assert_eq!(low(&whole), (true, false), "the bundle goes round by the corridor, held only while routing: {said}");
    let plain = dir.join("plain.kicad_pcb");
    let said = run(&["route", fs, "--no-corridors", "-o", plain.to_str().unwrap()]);
    assert!(!said.contains("corridor   BUS:"), "{said}");
    assert!(!low(&plain).0, "without it the nets go straight across: {said}");
    assert!(run(&["corridors", fs, "--remove", "BUS"]).contains("let go"));
    assert!(!pcbcraft::corridor::saved_file(&f).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// More nets than fit side by side in the corridor on one layer go to the next layer of --on,
/// cut across where they stand, each part laid on its layer (PCB-436).
#[test]
fn a_bundle_too_wide_for_one_layer_is_cut_across_onto_two() {
    let exe = env!("CARGO_BIN_EXE_pcbcraft");
    let dir = std::env::temp_dir().join(format!("pcbcraft-corridor-layers-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("bus.kicad_pcb");
    std::fs::write(&f, board_text()).unwrap();
    let out = dir.join("laid.kicad_pcb");
    let o = std::process::Command::new(exe)
        .args(["route", f.to_str().unwrap(), "--link", "D1,D2,D3,D4,D5,D6", "--corridor", "5,8.5,12,8.5,12,24,28,24,28,8.5,35,8.5", "--corridor-width", "2.2", "--on", "F.Cu,B.Cu", "-o", out.to_str().unwrap()])
        .current_dir(&dir)
        .env("PCBCRAFT_NO_DAEMON", "1")
        .env("PCBCRAFT_NO_KICAD_CHECK", "1")
        .env("PCBCRAFT_HOME", dir.join("home"))
        .output()
        .unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(said.contains("layers     6 nets and room for 5 side by side on a layer: the bundle is cut in 2 across the path, 3 on F.Cu, 3 on B.Cu"), "{said}");
    assert!(said.contains("clearance 0,") && said.contains("1 missing links in 1 nets"), "only the pad left out on purpose stays open: {said}");
    let b = kicad::load(&out).unwrap().0;
    // Along the bottom of the path each net keeps to the one layer of its part of the bundle.
    let mut on = [0, 0];
    for n in 1..=NETS {
        let net = b.net_id(&format!("D{n}")).unwrap();
        let low: Vec<usize> = b.tracks.iter().filter(|t| t.net == net && t.a.y > 20.0 && t.b.y > 20.0).map(|t| t.layer).collect();
        assert!(!low.is_empty() && low.iter().all(|&l| l == low[0]), "D{n}: {low:?}");
        on[low[0].min(1)] += 1;
    }
    assert_eq!(on, [3, 3]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The board of [`board_text`] with the right column on the back, its pads in the same order or
/// the other way up.
fn board_back(reversed: bool) -> String {
    let text = board_text();
    let (head, rest) = text.split_once("  (footprint \"row\" (layer \"F.Cu\") (at 35 6)").unwrap();
    let (_, tail) = rest.split_once("  (footprint \"pad\"").unwrap();
    let mut right = String::from("  (footprint \"row\" (layer \"B.Cu\") (at 35 6) (property \"Reference\" \"J2\" (at 0 -2) (layer \"B.SilkS\"))\n");
    for n in 1..=NETS {
        let y = if reversed { NETS - n } else { n - 1 } as f64;
        right.push_str(&format!("    (pad \"{n}\" smd rect (at 0 {y}) (size 0.6 0.6) (layers \"B.Cu\" \"B.Mask\") (net {n} \"D{n}\"))\n"));
    }
    right.push_str("  )\n");
    format!("{head}{right}  (footprint \"pad\"{tail}")
}

#[test]
fn a_bundle_changes_layer_once_through_a_row_of_vias_or_crossing_over() {
    let exe = env!("CARGO_BIN_EXE_pcbcraft");
    for (reversed, how) in [(false, "in a row across the bundle"), (true, "along the bundle, where the lanes cross over")] {
        let dir = std::env::temp_dir().join(format!("pcbcraft-corridor-change-{}-{reversed}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("bus.kicad_pcb");
        std::fs::write(&f, board_back(reversed)).unwrap();
        let out = dir.join("laid.kicad_pcb");
        let o = std::process::Command::new(exe)
            .args(["route", f.to_str().unwrap(), "--link", "D1,D2,D3,D4,D5,D6", "--corridor", "5,8.5,12,8.5,12,24,28,24,28,8.5,35,8.5", "--on", "F.Cu,B.Cu", "--change-at", "20,24", "-o", out.to_str().unwrap()])
            .current_dir(&dir)
            .env("PCBCRAFT_NO_DAEMON", "1")
            .env("PCBCRAFT_NO_KICAD_CHECK", "1")
            .env("PCBCRAFT_HOME", dir.join("home"))
            .output()
            .unwrap();
        let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(said.contains("change     at (20.00, 24.00) from F.Cu to B.Cu") && said.contains(how), "{said}");
        // TP1 is left out of the corridor on purpose.
        assert!(said.contains("clearance 0,") && said.contains("1 missing links in 1 nets"), "{said}");
        let b = kicad::load(&out).unwrap().0;
        assert_eq!(b.vias.len(), NETS, "a via for each lane: {said}");
        for n in 1..=NETS {
            let net = b.net_id(&format!("D{n}")).unwrap();
            let via = b.vias.iter().find(|v| v.net == net).unwrap_or_else(|| panic!("D{n} has no via"));
            assert!((via.pos.y - 24.0).abs() < 3.0 && (via.pos.x - 20.0).abs() < 5.0, "D{n}: via at {:?}", via.pos);
            // Along the bottom of the path the lane is on the front before its via and on the
            // back after it.
            let low: Vec<_> = b.tracks.iter().filter(|t| t.net == net && t.a.y > 20.0 && t.b.y > 20.0).collect();
            assert!(low.iter().filter(|t| t.a.x.max(t.b.x) < via.pos.x - 0.01).all(|t| b.layers[t.layer] == "F.Cu"), "D{n}");
            assert!(low.iter().filter(|t| t.a.x.min(t.b.x) > via.pos.x + 0.01).all(|t| b.layers[t.layer] == "B.Cu"), "D{n}");
            assert!(low.iter().any(|t| t.a.x.min(t.b.x) < 14.0) && low.iter().any(|t| t.a.x.max(t.b.x) > 26.0), "D{n} runs along the bottom");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A board 50 by 30 mm for fly-by: six nets from a column of pads at the left (U1) past two
/// parts with a row of pads each (M1, M2, above the way) to a column at the right (RN1).
fn board_fly_by() -> String {
    let mut text = String::from(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "")
"#,
    );
    for n in 1..=NETS {
        text.push_str(&format!("  (net {n} \"A{n}\")\n"));
    }
    text.push_str("  (gr_rect (start 0 0) (end 50 30) (stroke (width 0.05) (type solid)) (fill no) (layer \"Edge.Cuts\"))\n");
    for (name, x, y, row) in [("U1", 5.0, 12.0, false), ("M1", 18.0, 10.0, true), ("M2", 30.0, 10.0, true), ("RN1", 44.0, 12.0, false)] {
        text.push_str(&format!("  (footprint \"x\" (layer \"F.Cu\") (at {x} {y}) (property \"Reference\" \"{name}\" (at 0 -3) (layer \"F.SilkS\"))\n"));
        for n in 1..=NETS {
            let (px, py) = if row { (n as f64 - 3.5, 0.0) } else { (0.0, n as f64 - 1.0) };
            text.push_str(&format!("    (pad \"{n}\" smd rect (at {px} {py}) (size 0.6 0.6) (layers \"F.Cu\" \"F.Mask\") (net {n} \"A{n}\"))\n"));
        }
        text.push_str("  )\n");
    }
    text.push(')');
    text
}

#[test]
fn a_bundle_passing_parts_on_its_way_gives_each_pad_a_stub_from_its_lane() {
    let exe = env!("CARGO_BIN_EXE_pcbcraft");
    let dir = std::env::temp_dir().join(format!("pcbcraft-corridor-fly-by-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("bus.kicad_pcb");
    std::fs::write(&f, board_fly_by()).unwrap();
    let out = dir.join("laid.kicad_pcb");
    let o = std::process::Command::new(exe)
        .args(["route", f.to_str().unwrap(), "--link", "A1,A2,A3,A4,A5,A6", "--corridor", "5,14.5,44,14.5", "--corridor-width", "14", "--on", "B.Cu,F.Cu", "-o", out.to_str().unwrap()])
        .current_dir(&dir)
        .env("PCBCRAFT_NO_DAEMON", "1")
        .env("PCBCRAFT_NO_KICAD_CHECK", "1")
        .env("PCBCRAFT_HOME", dir.join("home"))
        .output()
        .unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    for m in ["M1", "M2"] {
        assert!(said.contains(&format!("fly-by     {m} on the way: 6 of its 6 pad(s) a via on the lane across and a stub")), "{said}");
    }
    assert!(said.contains("clearance 0,") && said.contains("0 missing links in 0 nets"), "{said}");
    let b = kicad::load(&out).unwrap().0;
    let back = b.layers.iter().position(|l| l == "B.Cu").unwrap();
    for (m, x0) in [("M1", 18.0), ("M2", 30.0)] {
        for n in 1..=NETS {
            let net = b.net_id(&format!("A{n}")).unwrap();
            let x = x0 + n as f64 - 3.5;
            // Straight below the pad, a via of its net on a lane of its net that runs on past it.
            let via = b.vias.iter().find(|v| v.net == net && (v.pos.x - x).abs() < 0.01 && v.pos.y > 12.0).unwrap_or_else(|| panic!("{m}.{n}: no via below the pad: {said}"));
            let on = b.tracks.iter().filter(|t| t.net == net && t.layer == back && pcbcraft::geom::dist_pt_seg(via.pos, t.a, t.b) < 1e-3).count();
            assert!(on >= 1, "{m}.{n}: the via is on no lane");
            assert!(b.tracks.iter().any(|t| t.net == net && t.layer != back && (t.a.x - x).abs() < 0.01 && (t.b.x - x).abs() < 0.01), "{m}.{n}: no straight stub");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The app's tests set PCBCRAFT_HOME for the whole process: one at a time.
static HOME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A corridor drawn in the app: seen first as lanes with the board unchanged, then laid and
/// routed as one step that can be undone, and kept by name with the project (PCB-435).
#[test]
fn a_corridor_drawn_in_the_app_is_seen_then_routed_and_kept() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    use pcbcraft::json::Json;
    use pcbcraft::session;
    let dir = std::env::temp_dir().join(format!("pcbcraft-corridor-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bus")).unwrap();
    // The board stands in the workspace, where the app changes it.
    let dir = dir.canonicalize().unwrap();
    std::env::set_var("PCBCRAFT_HOME", &dir);
    let f = dir.join("bus").join("bus.kicad_pcb");
    std::fs::write(&f, board_text()).unwrap();
    let app = session::App::default();
    session::open_board(f.to_str().unwrap().into(), &app).unwrap();
    let ask = r#"{"nets":["D1","D2","D3","D4","D5","D6"],"path":[[5,8.5],[12,8.5],[12,24],[28,24],[28,8.5],[35,8.5]],"width":5,"on":["F.Cu"],"name":"BUS"}"#;
    let seen = Json::parse(&session::corridor_preview(ask.into(), &app).unwrap()).unwrap();
    assert!(seen.get("error").is_none(), "{}", seen.write());
    assert!(seen.get("lanes").map(|l| l.as_arr().len()).unwrap_or(0) >= NETS, "{}", seen.write());
    assert!(seen.get("route").and_then(|r| r.as_str()).unwrap().starts_with("--link D1,D2,D3,D4,D5,D6 --corridor 5,8.5,12,8.5"));
    let bad = Json::parse(&session::corridor_preview(r#"{"nets":["D1"],"path":[[15,20],[25,20]],"width":0.1}"#.into(), &app).unwrap()).unwrap();
    assert!(bad.get("error").is_some(), "{}", bad.write());
    let done = Json::parse(&session::corridor_route(ask.into(), &app).unwrap()).unwrap();
    assert_eq!(done.get("corridor_open").and_then(|v| v.as_f64()), Some(0.0), "{}", done.write());
    assert!(pcbcraft::corridor::saved_file(&f).exists());
    // The lanes went round by the bottom, as the corridor leads them, into the board file once saved.
    session::save_edits("corridor".into(), &app).unwrap();
    let b = kicad::load(&f).unwrap().0;
    let d3 = b.net_id("D3").unwrap();
    assert!(b.tracks.iter().any(|t| t.net == d3 && t.a.y > 20.0) && !b.tracks.iter().any(|t| t.locked));
    let said = std::process::Command::new(env!("CARGO_BIN_EXE_pcbcraft")).args(["corridors", f.to_str().unwrap()]).env("PCBCRAFT_NO_DAEMON", "1").env("PCBCRAFT_HOME", &dir).output().unwrap();
    assert!(String::from_utf8_lossy(&said.stdout).contains("corridor   BUS:"));
    // The command line lays the same corridor as the same copper: the app takes the same way.
    let cli_in = dir.join("cli.kicad_pcb");
    let cli_out = dir.join("cli-out.kicad_pcb");
    std::fs::write(&cli_in, board_text()).unwrap();
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_pcbcraft"))
        .args(["route", cli_in.to_str().unwrap(), "-o", cli_out.to_str().unwrap(), "--link", "D1,D2,D3,D4,D5,D6", "--corridor", "5,8.5,12,8.5,12,24,28,24,28,8.5,35,8.5", "--corridor-width", "5", "--on", "F.Cu"])
        .env("PCBCRAFT_NO_DAEMON", "1")
        .env("PCBCRAFT_NO_KICAD_CHECK", "1")
        .env("PCBCRAFT_HOME", &dir)
        .output()
        .unwrap();
    // TP1.1 is left open as told, so the run does not end whole: what matters is that it wrote.
    assert!(String::from_utf8_lossy(&run.stdout).contains("wrote "), "{}", String::from_utf8_lossy(&run.stdout));
    let cli = kicad::load(&cli_out).unwrap().0;
    let copper = |b: &Board| {
        let mut v: Vec<String> = b.tracks.iter().map(|t| format!("{} {} {:.3},{:.3} {:.3},{:.3}", b.net_name(t.net), t.layer, t.a.x, t.a.y, t.b.x, t.b.y)).collect();
        v.sort();
        v
    };
    assert_eq!(copper(&b), copper(&cli), "the app and the command line lay the corridor alike");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A routing of the whole board in the app lays the corridors kept with it first, as the command
/// line does, in memory: the bundle goes round by the bottom as the corridor leads it, the rest
/// is routed round it, and the board ends whole with nothing left locked (PCB-480 step 11).
#[test]
fn the_app_lays_a_kept_corridor_first_when_it_routes_the_whole_board() {
    let _home = HOME.lock().unwrap_or_else(|e| e.into_inner());
    use pcbcraft::json::Json;
    use pcbcraft::session;
    use std::sync::mpsc;
    use std::time::Duration;
    let dir = std::env::temp_dir().join(format!("pcbcraft-corridor-app-kept-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bus")).unwrap();
    let dir = dir.canonicalize().unwrap();
    std::env::set_var("PCBCRAFT_HOME", &dir);
    let f = dir.join("bus").join("bus.kicad_pcb");
    std::fs::write(&f, board_text()).unwrap();
    let words = ["--link", "D1,D2,D3,D4,D5,D6", "--corridor", "5,8.5,12,8.5,12,24,28,24,28,8.5,35,8.5", "--corridor-width", "5", "--on", "F.Cu"];
    corridor::keep(&f, corridor::Saved::new("BUS".into(), words.iter().map(|w| w.to_string()).collect())).unwrap();
    let app = session::App::default();
    session::open_board(f.to_str().unwrap().into(), &app).unwrap();
    let (tx, rx) = mpsc::channel();
    let events = session::Events::new(move |name, payload| {
        if name == "done" || name == "said" {
            let _ = tx.send((name.to_string(), payload));
        }
    });
    session::call(&app, &events, "run_route", &Json::obj(vec![("params", "{}".into())])).unwrap();
    let mut said = String::new();
    let done = loop {
        let (name, payload) = rx.recv_timeout(Duration::from_secs(120)).expect("the run ends");
        if name == "done" {
            break Json::parse(&payload).unwrap();
        }
        said.push_str(&payload);
    };
    assert!(done.get("error").is_none(), "{}", done.write());
    assert!(said.contains("1 kept corridor(s) laid"), "{said}");
    session::save_edits("route".into(), &app).unwrap();
    let b = kicad::load(&f).unwrap().0;
    let d3 = b.net_id("D3").unwrap();
    assert!(b.tracks.iter().any(|t| t.net == d3 && t.a.y > 20.0), "the bundle goes round by the bottom");
    assert!(!b.tracks.iter().any(|t| t.locked) && !b.vias.iter().any(|v| v.locked), "the corridor's copper is let go");
    assert_eq!(drc::check(&b).missing_links(), 0, "TP1.1 too is joined by the routing of the rest");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A path that starts inside a ball field: the bundle cannot be led over the other balls to its
/// own, so it ends at the field's edge and the routing takes each line to its ball (PCB-468).
#[test]
fn a_path_from_inside_a_ball_field_ends_the_bundle_at_its_edge() {
    const N: usize = 4;
    let mut text = String::from("(kicad_pcb (version 20241229) (generator \"test\")\n  (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n  (net 0 \"\")\n");
    for n in 1..=N {
        text.push_str(&format!("  (net {n} \"D{n}\")\n"));
    }
    text.push_str("  (net 5 \"GND\")\n  (gr_rect (start 0 0) (end 40 30) (stroke (width 0.05) (type solid)) (fill no) (layer \"Edge.Cuts\"))\n");
    // Six by six balls at 0.8 mm from (5, 12); the nets on the fourth column, rows 1 to 4, two
    // columns of ground balls between them and the field's right-hand edge.
    text.push_str("  (footprint \"bga\" (layer \"F.Cu\") (at 5 12) (property \"Reference\" \"U1\" (at 0 -2) (layer \"F.SilkS\"))\n");
    for c in 0..6 {
        for r in 0..6 {
            let net = if c == 3 && (1..=4).contains(&r) { r } else { 5 };
            let name = if net == 5 { "GND".to_string() } else { format!("D{net}") };
            text.push_str(&format!("    (pad \"{}{}\" smd circle (at {:.1} {:.1}) (size 0.4 0.4) (layers \"F.Cu\" \"F.Mask\") (net {net} \"{name}\"))\n", (b'A' + r as u8) as char, c + 1, 0.8 * c as f64, 0.8 * r as f64));
        }
    }
    text.push_str("  )\n  (footprint \"row\" (layer \"F.Cu\") (at 35 13.6) (property \"Reference\" \"J2\" (at 0 -2) (layer \"F.SilkS\"))\n");
    for n in 1..=N {
        text.push_str(&format!("    (pad \"{n}\" smd rect (at 0 {:.2}) (size 0.8 0.3) (layers \"F.Cu\" \"F.Mask\") (net {n} \"D{n}\"))\n", (n - 1) as f64 * 0.5));
    }
    text.push_str("  )\n)");
    let mut b = kicad::parse(&text).unwrap().0;
    b.rules.clearance = 0.1;
    b.rules.track_width = 0.1;
    let nets: Vec<usize> = (1..=N).collect();
    // From the middle of the field out to the right and along to the row.
    let spec = corridor::Spec { path: corridor::parse("7,14,34,14.35").unwrap(), width: Some(3.0), on: vec![0], change_at: None };
    let mut ask = link::Ask { nets: nets.clone(), ..Default::default() };
    let mut said = Vec::new();
    let laid = corridor::prepare(&b, &mut ask, &spec, &mut |l| said.push(l)).unwrap_or_else(|e| panic!("{e}\n{}", said.join("\n")));
    assert!(said.iter().any(|l| l.contains("ends in U1's ball field")), "{}", said.join("\n"));
    // No lane runs over the field.
    assert!(ask.lanes.iter().all(|t| t.a.x > 9.4 && t.b.x > 9.4), "{:?}", ask.lanes);
    ask.fence.extend(laid.walls.iter().cloned());
    let p = RouteParams { grid: 0.05, ..RouteParams::default() };
    let said = std::cell::RefCell::new(said);
    link::run(&mut b, &ask, &p, &|l| said.borrow_mut().push(l));
    let chk = drc::check(&b);
    let open: Vec<&str> = chk.unconnected.iter().filter(|u| nets.contains(&u.0)).map(|u| b.net_name(u.0)).collect();
    assert!(open.is_empty(), "open {open:?}\n{}", said.borrow().join("\n"));
    assert_eq!(chk.faults(), 0, "{:?}", chk.violations);
}

/// A via of another net on the path: the refusal names the via where it stands, not where a lane
/// touches it (PCB-473).
#[test]
fn a_way_not_free_names_what_stands_in_it_where_it_stands() {
    let mut b = board();
    let gnd = b.nets.len();
    b.nets.push("GND".into());
    b.net_class.resize(b.nets.len(), 0);
    b.vias.push(pcbcraft::board::Via { pos: Pt::new(20.0, 24.0), dia: 0.6, drill: 0.3, net: gnd, span: None, locked: true });
    let nets: Vec<usize> = (1..=NETS).collect();
    let e = corridor::lanes(&b, &nets, &path(), 0, None, None).unwrap_err();
    assert!(matches!(&e, corridor::Refused::Blocked { things, .. } if things.iter().any(|t| t.contains("via GND"))), "{e}");
    let e = e.to_string();
    assert!(e.contains("via GND at (20.00, 24.00)"), "{e}");
}

/// A bundle laid along a corridor that the routing joins to nothing is not written: the board
/// stays as it was (PCB-472).
#[test]
fn a_bundle_joined_to_nothing_is_not_written() {
    let exe = env!("CARGO_BIN_EXE_pcbcraft");
    let dir = std::env::temp_dir().join(format!("pcbcraft-corridor-nothing-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // The right-hand column walled in on the front by a ring of keep-out: the lanes reach it,
    // nothing gets in.
    let text = board_text().replacen(
        "  (gr_rect",
        "  (zone (net 0) (net_name \"\") (layer \"F.Cu\") (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25)\n    (keepout (tracks not_allowed) (vias not_allowed) (pads allowed) (copperpour allowed) (footprints allowed))\n    (fill (thermal_gap 0.5) (thermal_bridge_width 0.5))\n    (polygon (pts (xy 33.5 3) (xy 36.5 3) (xy 36.5 13) (xy 33.5 13))))\n  (gr_rect",
        1,
    );
    let f = dir.join("bus.kicad_pcb");
    std::fs::write(&f, text).unwrap();
    let out = dir.join("out.kicad_pcb");
    let o = std::process::Command::new(exe)
        .args(["route", f.to_str().unwrap(), "--link", "D1,D2,D3,D4,D5,D6", "--corridor", "5,8.5,12,8.5,12,24,28,24,28,8.5,32,8.5", "--corridor-width", "5", "--on", "F.Cu", "-o", out.to_str().unwrap()])
        .env("PCBCRAFT_NO_DAEMON", "1")
        .env("PCBCRAFT_NO_KICAD_CHECK", "1")
        .env("PCBCRAFT_HOME", dir.join("home"))
        .output()
        .unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(said.contains("not laid") && said.contains("left as it was") && !out.exists(), "{said}");
    // Named, it is not kept either: it would hold its strip and be tried by every whole routing.
    let run = |words: &[&str]| {
        let o = std::process::Command::new(exe).args(words).current_dir(&dir).env("PCBCRAFT_NO_DAEMON", "1").env("PCBCRAFT_NO_KICAD_CHECK", "1").env("PCBCRAFT_HOME", dir.join("home")).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
    };
    let words = ["--link", "D1,D2,D3,D4,D5,D6", "--corridor", "5,8.5,12,8.5,12,24,28,24,28,8.5,32,8.5", "--corridor-width", "5", "--on", "F.Cu"];
    let mut named = vec!["route", f.to_str().unwrap()];
    named.extend(words);
    named.extend(["--name", "BUS", "-o", out.to_str().unwrap()]);
    let said = run(&named);
    assert!(said.contains("corridor   BUS not kept: it was not laid"), "{said}");
    assert!(!out.exists() && !corridor::saved_file(&out).exists() && !corridor::saved_file(&f).exists(), "{said}");
    // One kept all the same (by an older build, by hand) does not stop a whole routing: the
    // rest is routed from the board as it is, and nothing is said to be laid or held.
    corridor::keep(&f, corridor::Saved::new("BUS".into(), words.iter().map(|w| w.to_string()).collect())).unwrap();
    let whole = dir.join("whole.kicad_pcb");
    let said = run(&["route", f.to_str().unwrap(), "-o", whole.to_str().unwrap()]);
    assert!(said.contains("corridor   BUS: not laid; its nets are routed with the rest"), "{said}");
    assert!(!said.contains("kept corridor(s) laid"), "{said}");
    assert!(whole.exists(), "the whole routing is written: {said}");
    let b = kicad::load(&whole).unwrap().0;
    assert!(!b.tracks.is_empty() && b.tracks.iter().all(|t| !t.locked), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A corridor kept by name holds its strip against a run of other nets before it is laid: they
/// go round where its bundle will go, and through it with --no-corridors (PCB-477).
#[test]
fn a_kept_corridor_holds_its_strip_before_it_is_laid() {
    let exe = env!("CARGO_BIN_EXE_pcbcraft");
    let dir = std::env::temp_dir().join(format!("pcbcraft-corridor-held-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("bus.kicad_pcb");
    std::fs::write(&f, board_text()).unwrap();
    let words: Vec<String> = ["--link", "D1,D2,D3", "--corridor", "5,7,12,7,12,24,28,24,28,7,35,7", "--on", "F.Cu"].iter().map(|s| s.to_string()).collect();
    corridor::keep(&f, corridor::Saved::new("BUS".into(), words)).unwrap();
    let run = |words: &[&str]| {
        let o = std::process::Command::new(exe).args(words).current_dir(&dir).env("PCBCRAFT_NO_DAEMON", "1").env("PCBCRAFT_NO_KICAD_CHECK", "1").env("PCBCRAFT_HOME", dir.join("home")).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
    };
    // Does D6 cross a leg of the strip, at x 12 or 28 between y 8 and 23?
    let through = |file: &std::path::Path| {
        let b = kicad::load(file).unwrap().0;
        let d6 = b.net_id("D6").unwrap();
        let mine: Vec<_> = b.tracks.iter().filter(|t| t.net == d6).collect();
        assert!(!mine.is_empty(), "D6 laid");
        mine.iter().any(|t| {
            [12.0, 28.0].iter().any(|&x| {
                let (lo, hi) = (t.a.x.min(t.b.x), t.a.x.max(t.b.x));
                if !(lo <= x && x <= hi) || (hi - lo) < 1e-9 {
                    return false;
                }
                let y = t.a.y + (t.b.y - t.a.y) * (x - t.a.x) / (t.b.x - t.a.x);
                (8.0..23.0).contains(&y)
            })
        })
    };
    let held = dir.join("held.kicad_pcb");
    let said = run(&["route", f.to_str().unwrap(), "--link", "D6", "--on", "F.Cu", "-o", held.to_str().unwrap()]);
    assert!(said.contains("corridor   BUS is kept: its strip is held"), "{said}");
    assert!(!through(&held), "D6 goes round the strip: {said}");
    let free = dir.join("free.kicad_pcb");
    let said = run(&["route", f.to_str().unwrap(), "--link", "D6", "--on", "F.Cu", "--no-corridors", "-o", free.to_str().unwrap()]);
    assert!(!said.contains("is kept: its strip"), "{said}");
    assert!(through(&free), "without it D6 goes straight across: {said}");
    // The corridor's own nets are not kept out of it.
    let own = dir.join("own.kicad_pcb");
    let said = run(&["route", f.to_str().unwrap(), "--link", "D2", "--on", "F.Cu", "-o", own.to_str().unwrap()]);
    assert!(!said.contains("is kept: its strip"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A net that joins the same two parts as a kept corridor's bundle goes round its strip while it
/// can, and through it when there is no way round, as a clock pair goes with the address lines
/// of a memory (PCB-485).
#[test]
fn a_net_of_the_same_two_parts_goes_through_a_kept_strip_with_no_way_round() {
    let exe = env!("CARGO_BIN_EXE_pcbcraft");
    let dir = std::env::temp_dir().join(format!("pcbcraft-corridor-along-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("bus.kicad_pcb");
    std::fs::write(&f, board_text()).unwrap();
    // A strip across the whole board on F.Cu, from edge to edge.
    let words: Vec<String> = ["--link", "D1,D2,D3", "--corridor", "20,-2,20,32", "--on", "F.Cu"].iter().map(|s| s.to_string()).collect();
    corridor::keep(&f, corridor::Saved::new("BUS".into(), words)).unwrap();
    let run = |words: &[&str]| {
        let o = std::process::Command::new(exe).args(words).current_dir(&dir).env("PCBCRAFT_NO_DAEMON", "1").env("PCBCRAFT_NO_KICAD_CHECK", "1").env("PCBCRAFT_HOME", dir.join("home")).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
    };
    let out = dir.join("through.kicad_pcb");
    let said = run(&["route", f.to_str().unwrap(), "--link", "D6", "--on", "F.Cu", "-o", out.to_str().unwrap()]);
    assert!(said.contains("these nets join J1 and J2 as it does") || said.contains("these nets join J2 and J1 as it does"), "{said}");
    assert!(said.contains("corridor   no way round BUS: these nets are laid again, through their strips"), "{said}");
    let b = kicad::load(&out).unwrap().0;
    let d6 = b.net_id("D6").unwrap();
    assert!(drc::check(&b).unconnected.iter().all(|u| u.0 != d6 || u.1 == 0), "D6 joined: {said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Lanes on the layer the parts on the way stand on get no via across: their pads are left out
/// of the nets while the bundle is laid end to end, and the router joins each to its lane after
/// (PCB-437).
#[test]
fn pads_passed_on_the_lanes_own_layer_are_joined_by_the_router_after_the_bundle() {
    let exe = env!("CARGO_BIN_EXE_pcbcraft");
    let dir = std::env::temp_dir().join(format!("pcbcraft-corridor-taps-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("bus.kicad_pcb");
    std::fs::write(&f, board_fly_by()).unwrap();
    let out = dir.join("laid.kicad_pcb");
    let o = std::process::Command::new(exe)
        .args(["route", f.to_str().unwrap(), "--link", "A1,A2,A3,A4,A5,A6", "--corridor", "5,14.5,44,14.5", "--corridor-width", "14", "--on", "F.Cu,B.Cu", "-o", out.to_str().unwrap()])
        .current_dir(&dir)
        .env("PCBCRAFT_NO_DAEMON", "1")
        .env("PCBCRAFT_NO_KICAD_CHECK", "1")
        .env("PCBCRAFT_HOME", dir.join("home"))
        .output()
        .unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    for m in ["M1", "M2"] {
        assert!(said.contains(&format!("fly-by     {m} on the way: 0 of its 6 pad(s)")) && said.contains("6 left to the router after the bundle"), "{said}");
    }
    assert!(said.contains("taps       12 pad(s) of the parts the bundle passes, joined to their lanes by the router") && said.contains("  stubs      longest the router laid"), "{said}");
    let b = kicad::load(&out).unwrap().0;
    let chk = drc::check(&b);
    assert!(chk.unconnected.is_empty() && chk.faults() == 0, "{:?} {:?}\n{said}", chk.unconnected, chk.violations);
    // Every pad of the parts passed is its net's again.
    assert!(b.abs_pads().iter().filter(|ap| ["M1", "M2"].contains(&b.parts[ap.part].refdes.as_str())).all(|ap| ap.net != pcbcraft::board::NO_NET));
    let _ = std::fs::remove_dir_all(&dir);
}
