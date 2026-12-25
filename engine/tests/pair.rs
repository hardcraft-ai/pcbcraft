// SPDX-License-Identifier: Apache-2.0
//! route --pair: two nets laid side by side at one gap, changing layer together.

use pcbcraft::route::RouteParams;
use pcbcraft::{drc, kicad, link, pair, tune};

/// Two connectors facing each other, each with the pair's two pads at its rim. `swap` turns the
/// right one's pads over, so that the pair would have to cross; `wall` closes the front in the
/// middle, so that the pair must go round by the back.
fn board(swap: bool, wall: bool) -> String {
    let (rp, rn) = if swap { (10.4, 9.6) } else { (9.6, 10.4) };
    let fp = |r: &str, x: f64, court: (f64, f64), p: f64, n: f64| {
        format!(
            r#"(footprint "conn" (layer "F.Cu") (at {x} 0) (property "Reference" "{r}" (at 0 -1.5) (layer "F.SilkS"))
    (fp_rect (start {} 8) (end {} 12) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
    (pad "1" smd rect (at 0 {p}) (size 1.2 0.3) (layers "F.Cu" "F.Mask") (net 1 "DP"))
    (pad "2" smd rect (at 0 {n}) (size 1.2 0.3) (layers "F.Cu" "F.Mask") (net 2 "DN")))"#,
            court.0, court.1
        )
    };
    let wall = if wall {
        r#"(zone (net 0) (net_name "") (layer "F.Cu") (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25)
    (keepout (tracks not_allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints allowed))
    (fill (thermal_gap 0.5) (thermal_bridge_width 0.5))
    (polygon (pts (xy 14 0.5) (xy 16 0.5) (xy 16 19.5) (xy 14 19.5))))"#
    } else {
        ""
    };
    format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "DP") (net 2 "DN")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  {}
  {}
  {wall}
)"#,
        fp("J1", 3.0, (-2.5, 0.8), 9.6, 10.4),
        fp("J2", 27.0, (-0.8, 2.5), rp, rn)
    )
}

fn lay(text: &str) -> (pcbcraft::board::Board, pair::PairReport) {
    let (mut b, _) = kicad::parse(text).unwrap();
    let (p, n) = (b.net_id("DP").unwrap(), b.net_id("DN").unwrap());
    let params = RouteParams { grid: 0.1, ..RouteParams::default() };
    let r = pair::route(&mut b, p, n, (0.2, 0.2, 0.6, 0.3), &[], &params);
    (b, r)
}

#[test]
fn a_pair_is_laid_side_by_side_and_as_long() {
    let (b, r) = lay(&board(false, false));
    assert!(r.ok, "{:?} {:?}", r.why, r.failed);
    let chk = drc::check(&b);
    assert!(chk.clean(), "{:?} {:?}", chk.violations, chk.unconnected);
    let (p, n) = (b.net_id("DP").unwrap(), b.net_id("DN").unwrap());
    let (lp, ln) = (tune::length(&b, p, None), tune::length(&b, n, None));
    assert!((lp - ln).abs() < 0.3, "{lp:.2} and {ln:.2}");
    // Side by side: away from the pads, every piece of the one has a piece of the other at the
    // pair's pitch.
    let pitch = 0.4;
    for t in b.tracks.iter().filter(|t| t.net == p && t.a.dist(t.b) > 1.0) {
        let m = (t.a + t.b) * 0.5;
        if m.x < 6.0 || m.x > 24.0 {
            continue;
        }
        let d = b.tracks.iter().filter(|o| o.net == n).map(|o| pcbcraft::geom::dist_pt_seg(m, o.a, o.b)).fold(f64::INFINITY, f64::min);
        assert!((d - pitch).abs() < 0.05, "{:?}: the other track is {d:.3} mm away", (t.a, t.b));
    }
}

#[test]
fn a_pair_changes_layer_through_a_pair_of_vias() {
    let (b, r) = lay(&board(false, true));
    assert!(r.ok, "{:?} {:?}", r.why, r.failed);
    let chk = drc::check(&b);
    assert!(chk.clean(), "{:?} {:?}", chk.violations, chk.unconnected);
    let (p, n) = (b.net_id("DP").unwrap(), b.net_id("DN").unwrap());
    let vias = |net: usize| b.vias.iter().filter(|v| v.net == net).count();
    assert!(vias(p) >= 2 && vias(p) == vias(n), "vias {} and {}", vias(p), vias(n));
    assert!(b.tracks.iter().any(|t| t.net == p && t.layer == 1) && b.tracks.iter().any(|t| t.net == n && t.layer == 1));
}

#[test]
fn a_pair_that_would_cross_is_refused() {
    let (b, r) = lay(&board(true, false));
    assert!(!r.ok);
    assert!(r.why.as_deref().unwrap_or("").contains("cross"), "{:?}", r.why);
    assert!(b.tracks.is_empty(), "nothing laid");
}

/// The pair of #24: two tall pads 0.5 mm apart joined 20 mm straight north to two small square
/// pads, nothing else on the board, the parts no more than their pads. Each track goes into its
/// own pad, on any grid and with the far pads off it.
#[test]
fn a_pair_goes_into_its_own_pads_on_any_grid() {
    for (sep, off) in [(0.94, -0.1), (0.5, 0.0), (0.5, 0.033), (1.0, 0.033)] {
        for grid in [0.05, 0.1, 0.127] {
            let (xp, xn) = (-sep / 2.0 + off, sep / 2.0 + off);
            let text = format!(
                r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "DP") (net 2 "DN")
  (gr_rect (start 0 0) (end 60 40) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "U" (layer "F.Cu") (at 30 30)
    (pad "1" smd rect (at -0.25 0) (size 0.25 0.88) (layers "F.Cu" "F.Mask") (net 1 "DP"))
    (pad "2" smd rect (at 0.25 0) (size 0.25 0.88) (layers "F.Cu" "F.Mask") (net 2 "DN")))
  (footprint "T" (layer "F.Cu") (at 30 10)
    (pad "1" smd rect (at {xp} 0.05) (size 0.24 0.24) (layers "F.Cu" "F.Mask") (net 1 "DP"))
    (pad "2" smd rect (at {xn} 0.05) (size 0.24 0.24) (layers "F.Cu" "F.Mask") (net 2 "DN")))
)"#
            );
            let (mut b, _) = kicad::parse(&text).unwrap();
            b.rules.clearance = 0.15;
            for c in b.classes.iter_mut() {
                c.clearance = 0.15;
            }
            let (p, n) = (b.net_id("DP").unwrap(), b.net_id("DN").unwrap());
            let params = RouteParams { grid, ..RouteParams::default() };
            let r = pair::route(&mut b, p, n, (0.24, 0.19, 0.6, 0.3), &[], &params);
            assert!(r.ok, "sep {sep} off {off} grid {grid}: {:?} {:?}", r.why, r.failed);
            let chk = drc::check(&b);
            assert!(chk.clean(), "sep {sep} off {off} grid {grid}: {:?} {:?}", chk.violations, chk.unconnected);
            // Never nearer to each other than the gap asked.
            for t in b.tracks.iter().filter(|t| t.net == p) {
                for u in b.tracks.iter().filter(|u| u.net == n && u.layer == t.layer) {
                    let g = pcbcraft::geom::dist_seg_seg(t.a, t.b, u.a, u.b) - (t.width + u.width) / 2.0;
                    assert!(g >= 0.19 - 1e-6, "sep {sep} off {off} grid {grid}: {g:.4} mm between {:?} and {:?}", (t.a, t.b), (u.a, u.b));
                }
            }
        }
    }
}

/// The jack of #24: the pair's two pins in different rows 3.8 mm apart, a pin of another net
/// between them. The pair comes side by side to the front of the jack, and each line goes its
/// own way to its pin from there; also with the chip's two pins the other way round, where the
/// lines of the fan-out cross each other on two layers instead of the pair (PCB-467).
#[test]
fn a_pair_fans_out_into_pins_in_two_rows() {
    for swap in [false, true] {
        fans_out_into_pins_in_two_rows(swap);
    }
}

fn fans_out_into_pins_in_two_rows(swap: bool) {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "DP") (net 2 "DN") (net 3 "X") (net 4 "Y")
  (gr_rect (start 0 0) (end 60 40) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "U" (layer "F.Cu") (at 30 30)
    (pad "1" smd rect (at -0.25 0) (size 0.25 0.88) (layers "F.Cu" "F.Mask") (net 1 "DP"))
    (pad "2" smd rect (at 0.25 0) (size 0.25 0.88) (layers "F.Cu" "F.Mask") (net 2 "DN")))
  (footprint "J" (layer "F.Cu") (at 30 11)
    (pad "3" thru_hole circle (at 2.46 -1) (size 1.5 1.5) (drill 0.9) (layers "*.Cu" "*.Mask") (net 2 "DN"))
    (pad "2" thru_hole circle (at 3.74 1.54) (size 1.5 1.5) (drill 0.9) (layers "*.Cu" "*.Mask") (net 4 "Y"))
    (pad "4" thru_hole circle (at 1.2 1.54) (size 1.5 1.5) (drill 0.9) (layers "*.Cu" "*.Mask") (net 3 "X"))
    (pad "6" thru_hole circle (at -1.34 1.54) (size 1.5 1.5) (drill 0.9) (layers "*.Cu" "*.Mask") (net 1 "DP")))
)"#;
    let text = if swap { text.replace("(at -0.25 0) (size 0.25 0.88)", "(at X 0) (size 0.25 0.88)").replace("(at 0.25 0) (size 0.25 0.88)", "(at -0.25 0) (size 0.25 0.88)").replace("(at X 0)", "(at 0.25 0)") } else { text.to_string() };
    let (mut b, _) = kicad::parse(&text).unwrap();
    b.rules.clearance = 0.15;
    b.rules.hole_clearance = 0.15;
    for c in b.classes.iter_mut() {
        c.clearance = 0.15;
    }
    let (p, n) = (b.net_id("DP").unwrap(), b.net_id("DN").unwrap());
    let r = pair::route(&mut b, p, n, (0.24, 0.19, 0.6, 0.3), &[], &RouteParams { grid: 0.1, ..RouteParams::default() });
    assert!(r.ok, "swapped {swap}: {:?} {:?}", r.why, r.failed);
    let chk = drc::check(&b);
    assert!(chk.clean(), "swapped {swap}: {:?} {:?}", chk.violations, chk.unconnected);
    // Side by side most of the way: a piece of each, longer than 10 mm, at the pair's pitch.
    let long = |net: usize| b.tracks.iter().filter(|t| t.net == net && t.a.dist(t.b) > 10.0).count();
    assert!(long(p) >= 1 && long(n) >= 1, "{:?}", b.tracks);
}

/// A pair laid again that would leave more of itself open than it came with is not written: the
/// board keeps its old copper, as it was (PCB-465).
#[test]
fn a_pair_that_cannot_be_laid_again_leaves_the_board_as_it_was() {
    let exe = env!("CARGO_BIN_EXE_pcbcraft");
    let dir = std::env::temp_dir().join(format!("pcbcraft-pair-again-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let run = |words: &[&str]| {
        let o = std::process::Command::new(exe).args(words).current_dir(&dir).env("PCBCRAFT_NO_DAEMON", "1").env("PCBCRAFT_NO_KICAD_CHECK", "1").env("PCBCRAFT_HOME", dir.join("home")).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
    };
    let f = dir.join("pair.kicad_pcb");
    std::fs::write(&f, board(false, true)).unwrap();
    let g = dir.join("laid.kicad_pcb");
    let (fs, gs, hs) = (f.to_str().unwrap(), g.to_str().unwrap(), dir.join("again.kicad_pcb"));
    let said = run(&["route", fs, "--pair", "DP,DN", "-o", gs]);
    let laid = std::fs::read_to_string(&g).unwrap();
    assert!(drc::check(&kicad::parse(&laid).unwrap().0).unconnected.is_empty(), "{said}");
    // Behind the wall on the front alone there is no way: the old pair stays.
    let said = run(&["route", gs, "--pair", "DP,DN", "--on", "F.Cu", "-o", hs.to_str().unwrap()]);
    assert!(said.contains("not laid") && said.contains("left as it was"), "{said}");
    assert!(!hs.exists(), "{said}");
    // The library itself leaves the board as it came, whoever calls it: the pair's old copper
    // is taken up for the new and comes back when none is laid.
    let (mut b, _) = kicad::parse(&laid).unwrap();
    let copper = |b: &pcbcraft::board::Board| {
        let mut c: Vec<String> = b.tracks.iter().map(|t| format!("t {} {} {:.4} {:.4} {:.4} {:.4}", t.net, t.layer, t.a.x, t.a.y, t.b.x, t.b.y)).chain(b.vias.iter().map(|v| format!("v {} {:.4} {:.4}", v.net, v.pos.x, v.pos.y))).collect();
        c.sort();
        c
    };
    let came = copper(&b);
    assert!(!came.is_empty());
    let (dp, dn) = (b.net_id("DP").unwrap(), b.net_id("DN").unwrap());
    let ask = link::Ask { nets: vec![dp, dn], pair: Some((dp, dn)), fence: link::fence(&b, &[], Some("F.Cu")).unwrap(), ..Default::default() };
    let done = link::run(&mut b, &ask, &RouteParams::default(), &|_| {});
    assert!(done.unlaid, "the pair finds no way on the front alone");
    assert_eq!(copper(&b), came, "the board's copper is as it came");
    assert!(done.taken_up.0.is_empty() && done.taken_up.1.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pair whose nets have more than two pads, a terminating resistor across the two near one end
/// and a probe resistor on one: the pair runs between the connectors, the parts with the most
/// pins, and the resistors are joined to it by plain tracks (PCB-466).
#[test]
fn a_pair_with_a_terminator_and_a_probe_runs_between_the_chips() {
    let fp = |r: &str, x: f64, y: f64, pads: &[(&str, f64, f64, usize)]| {
        let mut s = format!("  (footprint \"p\" (layer \"F.Cu\") (at {x} {y}) (property \"Reference\" \"{r}\" (at 0 -1.5) (layer \"F.SilkS\"))\n");
        for (name, px, py, net) in pads {
            let net = match net { 1 => "(net 1 \"DP\")", 2 => "(net 2 \"DN\")", _ => "" };
            s.push_str(&format!("    (pad \"{name}\" smd rect (at {px} {py}) (size 0.6 0.3) (layers \"F.Cu\" \"F.Mask\") {net})\n"));
        }
        s + "  )\n"
    };
    let text = format!(
        "(kicad_pcb (version 20241229) (generator \"test\")\n  (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n  (net 0 \"\") (net 1 \"DP\") (net 2 \"DN\")\n  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer \"Edge.Cuts\"))\n{}{}{}{})",
        fp("J1", 3.0, 0.0, &[("1", 0.0, 9.6, 1), ("2", 0.0, 10.4, 2), ("3", 0.0, 11.6, 0)]),
        fp("J2", 27.0, 0.0, &[("1", 0.0, 9.6, 1), ("2", 0.0, 10.4, 2), ("3", 0.0, 11.6, 0)]),
        fp("R1", 22.0, 15.0, &[("1", -0.5, 0.0, 1), ("2", 0.5, 0.0, 2)]),
        fp("R2", 15.0, 4.0, &[("1", -0.5, 0.0, 1), ("2", 0.5, 0.0, 0)]),
    );
    let (mut b, _) = kicad::parse(&text).unwrap();
    let (p, n) = (b.net_id("DP").unwrap(), b.net_id("DN").unwrap());
    let params = RouteParams { grid: 0.1, ..RouteParams::default() };
    let r = pair::route(&mut b, p, n, (0.2, 0.2, 0.6, 0.3), &[], &params);
    assert!(r.ok, "{:?} {:?}", r.why, r.failed);
    assert_eq!(r.ends.as_deref(), Some("J1.1 … J2.1"), "{r:?}");
    let mut joined = r.joined.clone();
    joined.sort();
    assert_eq!(joined, ["R1.1", "R1.2", "R2.1"]);
    let chk = drc::check(&b);
    assert!(chk.unconnected.is_empty() && chk.violations.is_empty(), "{:?} {:?}", chk.unconnected, chk.violations);
}

/// A chip whose pair stands on pins 2 and 4 of a row at 0.5 mm, an unconnected pin between,
/// and a terminating resistor just in front of them: the pair leaves the pins inwards, under the
/// chip, and the resistor is joined straight to them (PCB-505).
#[test]
fn a_pair_by_a_terminator_leaves_the_chip_inwards() {
    let fp = |r: &str, x: f64, y: f64, pads: &[(&str, f64, f64, f64, f64, usize)]| {
        let mut s = format!("  (footprint \"p\" (layer \"F.Cu\") (at {x} {y}) (property \"Reference\" \"{r}\" (at 0 -1.5) (layer \"F.SilkS\"))\n");
        for (name, px, py, sx, sy, net) in pads {
            let net = match net { 1 => "(net 1 \"DP\")", 2 => "(net 2 \"DN\")", _ => "" };
            s.push_str(&format!("    (pad \"{name}\" smd rect (at {px} {py}) (size {sx} {sy}) (layers \"F.Cu\" \"F.Mask\") {net})\n"));
        }
        s + "  )\n"
    };
    let pcb = |parts: String| format!("(kicad_pcb (version 20241229) (generator \"test\")\n  (layers (0 \"F.Cu\") (2 \"B.Cu\") (25 \"Edge.Cuts\" user))\n  (net 0 \"\") (net 1 \"DP\") (net 2 \"DN\")\n  (gr_rect (start 0 0) (end 40 24) (stroke (width 0.05) (type solid)) (fill no) (layer \"Edge.Cuts\"))\n{parts})");
    // U1: two rows of five pins, 6 mm apart; the pair on the left row's pins 2 and 4.
    let mut rows: Vec<(String, f64, f64, f64, f64, usize)> = Vec::new();
    for i in 0..5 {
        let y = -1.0 + 0.5 * i as f64;
        rows.push(((i + 1).to_string(), 0.0, y, 1.4, 0.3, [0, 1, 0, 2, 0][i]));
        rows.push(((i + 6).to_string(), 6.0, y, 1.4, 0.3, 0));
    }
    let rows: Vec<(&str, f64, f64, f64, f64, usize)> = rows.iter().map(|r| (r.0.as_str(), r.1, r.2, r.3, r.4, r.5)).collect();
    let text = pcb(fp("U1", 10.0, 12.0, &rows) + &fp("R1", 7.8, 12.0, &[("1", 0.0, -0.5, 0.5, 0.6, 1), ("2", 0.0, 0.5, 0.5, 0.6, 2)]) + &fp("J1", 34.0, 12.0, &[("1", 0.0, -0.4, 1.2, 0.4, 1), ("2", 0.0, 0.4, 1.2, 0.4, 2), ("3", 0.0, 1.6, 1.2, 0.4, 0)]));
    let (mut b, _) = kicad::parse(&text).unwrap();
    let (p, n) = (b.net_id("DP").unwrap(), b.net_id("DN").unwrap());
    let params = RouteParams { grid: 0.1, ..RouteParams::default() };
    let r = pair::route(&mut b, p, n, (0.2, 0.2, 0.6, 0.3), &[], &params);
    assert!(r.ok, "{:?} {:?}", r.why, r.failed);
    assert_eq!(r.ends.as_deref(), Some("U1.2 … J1.1"), "{r:?}");
    assert!(r.branches.is_empty(), "{:?}", r.branches);
    let chk = drc::check(&b);
    assert!(chk.unconnected.is_empty() && chk.violations.is_empty(), "{:?} {:?}", chk.unconnected, chk.violations);
    // Nothing of the pair goes out to the left of the resistor: it left the pins inwards.
    assert!(b.tracks.iter().all(|t| t.a.x >= 7.8 - 1e-6 && t.b.x >= 7.8 - 1e-6), "{:?}", b.tracks);
}

/// A pair between two parts 1.5 mm apart has no room for its centre line between the two ends:
/// it is laid as two tracks at the pair's width, and says so (PCB-505).
#[test]
fn a_very_short_pair_is_laid_as_two_tracks() {
    let fp = |r: &str, x: f64, y: f64, pads: &[(&str, f64, f64, f64, f64, usize)]| {
        let mut s = format!("  (footprint \"p\" (layer \"F.Cu\") (at {x} {y}) (property \"Reference\" \"{r}\" (at 0 -1.5) (layer \"F.SilkS\"))\n");
        for (name, px, py, sx, sy, net) in pads {
            let net = match net { 1 => "(net 1 \"DP\")", 2 => "(net 2 \"DN\")", _ => "" };
            s.push_str(&format!("    (pad \"{name}\" smd rect (at {px} {py}) (size {sx} {sy}) (layers \"F.Cu\" \"F.Mask\") {net})\n"));
        }
        s + "  )\n"
    };
    let pcb = |parts: String| format!("(kicad_pcb (version 20241229) (generator \"test\")\n  (layers (0 \"F.Cu\") (2 \"B.Cu\") (25 \"Edge.Cuts\" user))\n  (net 0 \"\") (net 1 \"DP\") (net 2 \"DN\")\n  (gr_rect (start 0 0) (end 40 24) (stroke (width 0.05) (type solid)) (fill no) (layer \"Edge.Cuts\"))\n{parts})");
    let text = pcb(fp("U1", 10.0, 12.0, &[("1", 0.0, -0.25, 0.8, 0.25, 1), ("2", 0.0, 0.25, 0.8, 0.25, 2), ("3", 0.0, 0.75, 0.8, 0.25, 0)]) + &fp("U2", 11.5, 12.0, &[("1", 0.0, -0.9, 0.35, 1.0, 1), ("2", 0.0, 0.9, 0.35, 1.0, 2), ("3", 1.0, 0.0, 0.35, 1.0, 0)]));
    let (mut b, _) = kicad::parse(&text).unwrap();
    let (p, n) = (b.net_id("DP").unwrap(), b.net_id("DN").unwrap());
    let params = RouteParams { grid: 0.1, ..RouteParams::default() };
    let r = pair::route(&mut b, p, n, (0.2, 0.2, 0.6, 0.3), &[], &params);
    assert!(r.ok, "{:?} {:?}", r.why, r.failed);
    let chk = drc::check(&b);
    assert!(chk.unconnected.is_empty() && chk.violations.is_empty(), "{:?} {:?}", chk.unconnected, chk.violations);
}

/// Two pairs out of one ball field, their balls on the same rows: the point straight out of the
/// field where the second would start is on the first's copper, and the second starts where the
/// board has room for it (PCB-474).
#[test]
fn a_second_pair_out_of_a_ball_field_starts_beside_the_first() {
    let text = two_pairs_board();
    let (mut b, _) = kicad::parse(&text).unwrap();
    b.rules.clearance = 0.1;
    for c in b.classes.iter_mut() {
        c.clearance = 0.1;
    }
    let params = RouteParams { grid: 0.05, in_pad: vec!["U1.C6".into(), "U1.D6".into(), "U1.C4".into(), "U1.D4".into()], ..RouteParams::default() };
    let size = (0.12, 0.2, 0.45, 0.2);
    let (ap, an, bp, bn) = (b.net_id("AP").unwrap(), b.net_id("AN").unwrap(), b.net_id("BP").unwrap(), b.net_id("BN").unwrap());
    let r = pair::route(&mut b, ap, an, size, &[], &params);
    assert!(r.ok, "first: {:?} {:?}", r.why, r.failed);
    let r = pair::route(&mut b, bp, bn, size, &[], &params);
    assert!(r.ok, "second: {:?} {:?}", r.why, r.failed);
    let chk = drc::check(&b);
    let open: Vec<_> = chk.unconnected.iter().filter(|u| [ap, an, bp, bn].contains(&u.0)).collect();
    assert!(open.is_empty() && chk.faults() == 0, "{open:?} {:?}", chk.violations);
}

/// A ball field of GND with two pairs in it, AP/AN at its right side and BP/BN two columns in,
/// and a connector for each at the right.
fn two_pairs_board() -> String {
    let mut text = String::from("(kicad_pcb (version 20241229) (generator \"test\")\n  (layers (0 \"F.Cu\" signal) (4 \"In1.Cu\" signal) (6 \"In2.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n  (net 0 \"\") (net 1 \"AP\") (net 2 \"AN\") (net 3 \"BP\") (net 4 \"BN\") (net 5 \"GND\")\n  (gr_rect (start 0 0) (end 40 30) (stroke (width 0.05) (type solid)) (fill no) (layer \"Edge.Cuts\"))\n");
    text.push_str("  (footprint \"bga\" (layer \"F.Cu\") (at 8 12) (property \"Reference\" \"U1\" (at 0 -2) (layer \"F.SilkS\"))\n");
    for c in 0..6 {
        for r in 0..6 {
            let (net, name) = match (c, r) {
                (5, 2) => (1, "AP"),
                (5, 3) => (2, "AN"),
                (3, 2) => (3, "BP"),
                (3, 3) => (4, "BN"),
                _ => (5, "GND"),
            };
            text.push_str(&format!("    (pad \"{}{}\" smd circle (at {:.1} {:.1}) (size 0.4 0.4) (layers \"F.Cu\" \"F.Mask\") (net {net} \"{name}\"))\n", (b'A' + r as u8) as char, c + 1, 0.8 * c as f64, 0.8 * r as f64));
        }
    }
    text.push_str("  )\n");
    for (r, y, p, n) in [("J1", 12.0, (1, "AP"), (2, "AN")), ("J2", 18.0, (3, "BP"), (4, "BN"))] {
        text.push_str(&format!("  (footprint \"conn\" (layer \"F.Cu\") (at 34 {y}) (property \"Reference\" \"{r}\" (at 0 -1.5) (layer \"F.SilkS\"))\n"));
        text.push_str(&format!("    (pad \"1\" smd rect (at 0 1.6) (size 1.2 0.3) (layers \"F.Cu\" \"F.Mask\") (net {} \"{}\"))\n", p.0, p.1));
        text.push_str(&format!("    (pad \"2\" smd rect (at 0 2.4) (size 1.2 0.3) (layers \"F.Cu\" \"F.Mask\") (net {} \"{}\")))\n", n.0, n.1));
    }
    text.push(')');
    text
}

/// A pair out of a ball field does not start in a box --avoid keeps copper out of: straight out
/// of the field is fenced, and the pair starts beside it (PCB-477).
#[test]
fn a_pair_out_of_a_ball_field_starts_out_of_a_fence() {
    let (mut b, _) = kicad::parse(&two_pairs_board()).unwrap();
    b.rules.clearance = 0.1;
    for c in b.classes.iter_mut() {
        c.clearance = 0.1;
    }
    let params = RouteParams { grid: 0.05, in_pad: vec!["U1.C6".into(), "U1.D6".into()], ..RouteParams::default() };
    let (ap, an) = (b.net_id("AP").unwrap(), b.net_id("AN").unwrap());
    let fence = link::fence(&b, &["12.2,13.5,13.5,14.5".into()], None).unwrap();
    let r = pair::route(&mut b, ap, an, (0.12, 0.2, 0.45, 0.2), &fence, &params);
    assert!(r.ok, "{:?} {:?}", r.why, r.failed);
    let chk = drc::check(&b);
    assert!(chk.unconnected.iter().all(|u| u.0 != ap && u.0 != an) && chk.faults() == 0, "{:?}", chk.violations);
    let inside = |q: pcbcraft::geom::Pt| (12.2..13.5).contains(&q.x) && (13.5..14.5).contains(&q.y);
    assert!(b.tracks.iter().filter(|t| t.net == ap || t.net == an).all(|t| !inside(t.a) && !inside(t.b)), "no track of the pair ends in the box");
}
