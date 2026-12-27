// SPDX-License-Identifier: Apache-2.0
//! Tracks pulled tight where they lie: detours cut short, corners eased, entries laid along
//! their pads, copper that lies along other copper of its net taken away.

use pcbcraft::board::Board;
use pcbcraft::geom::Pt;
use pcbcraft::{drc, entries, kicad, tighten};

/// A board 30 by 30 mm with the footprints and tracks given. Nets A, B and C.
fn board(rest: &str) -> Board {
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B") (net 3 "C")
  (gr_rect (start 0 0) (end 30 30) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
{rest})"#
    );
    let mut b = kicad::parse(&text).unwrap().0;
    b.rules.clearance = 0.2;
    b.rules.track_width = 0.2;
    b
}

/// A part of one pad.
fn pad(name: &str, x: f64, y: f64, w: f64, h: f64, net: usize) -> String {
    let nets = ["", "A", "B", "C"];
    format!(
        r#"  (footprint "p" (layer "F.Cu") (at {x} {y}) (property "Reference" "{name}" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size {w} {h}) (layers "F.Cu" "F.Mask") (net {net} "{}")))
"#,
        nets[net]
    )
}

/// Tracks of a net through the points, 0.2 mm wide.
fn run(net: usize, pts: &[(f64, f64)]) -> String {
    pts.windows(2).map(|w| format!("  (segment (start {} {}) (end {} {}) (width 0.2) (layer \"F.Cu\") (net {net}))\n", w[0].0, w[0].1, w[1].0, w[1].1)).collect()
}

fn length(b: &Board, net: usize) -> f64 {
    b.tracks.iter().filter(|t| t.net == net).map(|t| t.a.dist(t.b)).sum()
}

fn whole(b: &Board) -> drc::Report {
    let r = drc::check(b);
    assert!(r.violations.is_empty() && r.unconnected.is_empty(), "{:?} {:?}", r.violations, r.unconnected);
    r
}

/// A run that goes up and comes back down between two pads on one line is laid straight, and one
/// that has a pad of another net in its way goes round it by the shortest way that keeps clear.
#[test]
fn a_run_that_goes_out_of_its_way_is_cut_short() {
    let detour = [(5.0, 10.0), (8.0, 10.0), (10.0, 8.0), (10.0, 6.0), (10.2, 6.0), (14.2, 10.0), (15.0, 10.0)];
    let mut b = board(&(pad("P1", 5.0, 10.0, 1.0, 1.0, 1) + &pad("P2", 15.0, 10.0, 1.0, 1.0, 1) + &run(1, &detour)));
    whole(&b);
    let rep = tighten::tighten(&mut b, &[]);
    assert!(rep.cuts >= 1, "{rep:?}");
    assert!((length(&b, 1) - 10.0).abs() < 1e-3, "{:?}", b.tracks);
    assert_eq!(b.tracks.len(), 1, "{:?}", b.tracks);
    let r = whole(&b);
    assert_eq!((r.acute_corners, r.right_corners), (0, 0));
    // A second time there is nothing more to do.
    assert_eq!(tighten::tighten(&mut b, &[]).nets, 0);

    // The same with a pad of another net on the straight line.
    let mut b = board(&(pad("P1", 5.0, 10.0, 1.0, 1.0, 1) + &pad("P2", 15.0, 10.0, 1.0, 1.0, 1) + &pad("X", 10.0, 10.0, 1.0, 1.0, 2) + &run(1, &detour)));
    let was = length(&b, 1);
    whole(&b);
    tighten::tighten(&mut b, &[]);
    let r = whole(&b);
    assert!(length(&b, 1) < was - 3.0, "{} {:?}", length(&b, 1), b.tracks);
    assert!(length(&b, 1) > 10.2, "it cannot be straight: {:?}", b.tracks);
    assert_eq!((r.acute_corners, r.right_corners), (0, 0), "{:?}", b.tracks);
}

/// A corner of 90 degrees is cut by a piece at 45, and a corner of 45 degrees is taken out of
/// the run, each leaving corners of 135 only.
#[test]
fn right_and_sharp_corners_are_eased() {
    let mut b = board(&(pad("P1", 5.0, 10.0, 1.0, 1.0, 1) + &pad("P2", 12.0, 17.0, 1.0, 1.0, 1) + &run(1, &[(5.0, 10.0), (12.0, 10.0), (12.0, 17.0)])));
    assert_eq!(whole(&b).right_corners, 1);
    tighten::tighten(&mut b, &[]);
    let r = whole(&b);
    assert_eq!((r.acute_corners, r.right_corners), (0, 0), "{:?}", b.tracks);
    assert!(length(&b, 1) < 14.0 - 1.0);

    let mut b = board(&(pad("P1", 5.0, 10.0, 1.0, 1.0, 1) + &pad("P2", 7.0, 17.0, 1.0, 1.0, 1) + &run(1, &[(5.0, 10.0), (10.0, 10.0), (7.0, 13.0), (7.0, 17.0)])));
    assert_eq!(whole(&b).acute_corners, 1);
    tighten::tighten(&mut b, &[]);
    let r = whole(&b);
    assert_eq!((r.acute_corners, r.right_corners), (0, 0), "{:?}", b.tracks);
}

/// A track that leaves a long pad at a slant from beside its middle is laid again from the middle
/// along the pad's length, and what led from the old way out to the middle goes.
#[test]
fn an_entry_is_laid_from_the_middle_along_the_pad() {
    let rest = pad("P1", 5.0, 10.0, 2.0, 0.5, 1) + &pad("P2", 15.0, 14.0, 1.0, 1.0, 1) + &run(1, &[(5.0, 10.0), (5.3, 10.1), (9.2, 14.0), (15.0, 14.0)]);
    let mut b = board(&rest);
    whole(&b);
    assert!(entries::entries(&b).iter().any(|e| b.parts[e.part].refdes == "P1"), "{:?}", entries::entries(&b));
    let rep = tighten::tighten(&mut b, &[]);
    assert!(rep.entries >= 1, "{rep:?}");
    whole(&b);
    assert!(entries::entries(&b).is_empty(), "{:?} {:?}", entries::entries(&b), b.tracks);
    // One piece from the middle, along the pad, to past its end.
    let from: Vec<_> = b.tracks.iter().filter(|t| t.a.dist(Pt::new(5.0, 10.0)) < 1e-6 || t.b.dist(Pt::new(5.0, 10.0)) < 1e-6).collect();
    assert_eq!(from.len(), 1, "{:?}", b.tracks);
    assert!((from[0].a.y - from[0].b.y).abs() < 1e-6 && (from[0].a.x - from[0].b.x).abs() > 1.0 + 0.19, "{:?}", from[0]);
}

/// A track that lies along a wider one of its net between the same two pads goes, and so does a
/// loop that leaves a pad and comes back into it. A piece laid twice is laid once.
#[test]
fn copper_that_joins_nothing_more_is_taken_away() {
    let rest = pad("P1", 5.0, 10.0, 2.0, 2.0, 1)
        + &pad("P2", 15.0, 10.0, 2.0, 2.0, 1)
        + &pad("P3", 5.0, 20.0, 2.0, 1.0, 2)
        + "  (segment (start 5 10) (end 15 10) (width 0.4) (layer \"F.Cu\") (net 1))\n"
        + &run(1, &[(5.5, 10.1), (14.5, 10.1)])
        + &run(1, &[(5.0, 10.0), (15.0, 10.0)])
        + &run(2, &[(5.0, 20.0), (7.0, 20.0), (7.0, 20.3), (5.5, 20.3)]);
    let mut b = board(&rest);
    whole(&b);
    let rep = tighten::tighten(&mut b, &[]);
    assert_eq!(rep.doubles, 1, "{rep:?}");
    assert_eq!(rep.twins, 2, "{rep:?}");
    whole(&b);
    assert_eq!(b.tracks.len(), 1, "{:?}", b.tracks);
    assert!((b.tracks[0].width - 0.4).abs() < 1e-9);
}

/// Locked copper stays as it is, and a branch stays on the run it leaves.
#[test]
fn locked_copper_and_a_branch_stay() {
    let detour = [(5.0, 10.0), (7.0, 10.0), (8.0, 9.0), (9.0, 9.0), (10.0, 10.0)];
    let locked: String = detour.windows(2).map(|w| format!("  (segment (start {} {}) (end {} {}) (width 0.2) (locked yes) (layer \"F.Cu\") (net 1))\n", w[0].0, w[0].1, w[1].0, w[1].1)).collect();
    let others = pad("P1", 5.0, 10.0, 1.0, 1.0, 1) + &pad("P2", 15.0, 10.0, 1.0, 1.0, 1) + &pad("P3", 10.0, 15.0, 1.0, 1.0, 1) + &run(1, &[(10.0, 10.0), (15.0, 10.0)]) + &run(1, &[(10.0, 10.0), (10.0, 15.0)]);
    let mut b = board(&(others.clone() + &locked));
    let was = b.tracks.clone();
    assert_eq!(tighten::tighten(&mut b, &[]).nets, 0);
    assert_eq!(b.tracks.len(), was.len());

    let mut b = board(&(others + &run(1, &detour)));
    whole(&b);
    let rep = tighten::tighten(&mut b, &[]);
    assert!(rep.cuts >= 1, "{rep:?}");
    whole(&b);
    // The branch still leaves the run at its place.
    let at = Pt::new(10.0, 10.0);
    assert_eq!(b.tracks.iter().filter(|t| t.a.dist(at) < 1e-6 || t.b.dist(at) < 1e-6).count(), 3, "{:?}", b.tracks);
    assert!((length(&b, 1) - 15.0).abs() < 1e-3, "{}", length(&b, 1));
}

#[test]
fn pieces_that_lie_wholly_on_a_pad_of_their_net_are_taken_away() {
    // A jog from the pad's middle to where the track leaves it, and a piece back in from there.
    let mut b = board(&format!("{}{}{}{}", pad("P1", 5.0, 10.0, 1.0, 0.6, 1), pad("P2", 20.0, 10.0, 1.0, 0.6, 1), run(1, &[(5.0, 10.0), (5.3, 10.1)]), run(1, &[(5.3, 10.1), (20.0, 10.1)])));
    let before = whole(&b).missing_links();
    let rep = tighten::tighten(&mut b, &[1]);
    assert!(rep.doubles >= 1, "{rep:?}");
    assert!(!b.tracks.iter().any(|t| t.a.dist(Pt::new(5.0, 10.0)) < 1e-6 || t.b.dist(Pt::new(5.0, 10.0)) < 1e-6), "{:?}", b.tracks);
    assert_eq!(whole(&b).missing_links(), before);
    assert!(drc::dangling(&b).is_empty());
}

/// A stub laid twice out of a pad, ending in nothing (GitHub #22): the check finds its loose end
/// though the copy touches it, and tighten takes the copy and the stub away and says so.
#[test]
fn a_stub_laid_twice_is_loose_and_goes() {
    // Pads 1 and 2 of net A joined; a stub out of pad 1 the other way, laid twice.
    let text = format!("{}{}{}{}{}", pad("P1", 10.0, 10.0, 1.6, 0.6, 1), pad("P2", 20.0, 10.0, 1.6, 0.6, 1), run(1, &[(10.0, 10.0), (20.0, 10.0)]), run(1, &[(10.0, 10.0), (8.5, 10.0)]), run(1, &[(8.5, 10.0), (10.0, 10.0)]));
    let mut b = board(&text);
    let loose = drc::dangling(&b);
    assert_eq!(loose.len(), 1, "one loose end, the copy is no join: {loose:?}");
    assert!(loose[0].1.dist(Pt::new(8.5, 10.0)) < 1e-6);
    let rep = tighten::tighten(&mut b, &[]);
    assert!(rep.dead >= 1 && rep.doubles + rep.twins + rep.dead >= 2, "{rep:?}");
    assert!(drc::dangling(&b).is_empty());
    assert_eq!(drc::check(&b).missing_links(), 0);
    assert!(b.tracks.iter().all(|t| t.a.x >= 10.0 - 1e-6 && t.b.x >= 10.0 - 1e-6), "the stub is gone");
}

/// The router lays no piece twice and leaves no stub that ends in nothing (GitHub #22): on this
/// made-up board straightening an entry laid a copy of the piece out of a pad.
#[test]
fn a_routed_board_has_no_piece_twice_and_no_loose_stub() {
    let exe = env!("CARGO_BIN_EXE_pcbcraft");
    let dir = std::env::temp_dir().join(format!("pcbcraft-twins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let run = |words: &[&str]| {
        let o = std::process::Command::new(exe).args(words).current_dir(&dir).env("PCBCRAFT_NO_DAEMON", "1").env("PCBCRAFT_NO_KICAD_CHECK", "1").output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
    };
    run(&["synth", "-o", "demo.kicad_pcb", "--parts", "60", "--seed", "2", "--layers", "4", "--placed"]);
    let said = run(&["route", "demo.kicad_pcb", "-o", "routed.kicad_pcb", "--jobs", "2"]);
    let (b, _) = kicad::load(&dir.join("routed.kicad_pcb")).unwrap_or_else(|e| panic!("{e}\n{said}"));
    let key = |t: &pcbcraft::board::Track| {
        let r = |p: Pt| ((p.x * 1e3).round() as i64, (p.y * 1e3).round() as i64);
        let (x, y) = (r(t.a).min(r(t.b)), r(t.a).max(r(t.b)));
        (t.net, t.layer, x, y)
    };
    let mut seen = std::collections::HashSet::new();
    assert!(b.tracks.iter().all(|t| seen.insert(key(t))), "a piece laid twice\n{said}");
    let chk = drc::check(&b);
    assert_eq!((chk.missing_links(), chk.count("dangling")), (0, 0), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The straight piece out of a pad that stands off the routing grid, met by the router from the
/// grid point beside its end: the short piece at a slant goes, and no sharp corner is left where
/// it was (GitHub #25).
#[test]
fn the_joint_at_the_end_of_a_stub_off_the_grid_goes() {
    // The pad's middle line at y = 10.005; the track from the grid point behind the stub's end.
    let pts = [(5.0, 10.005), (6.075, 10.005), (6.0, 10.1), (6.0, 12.0), (5.0, 13.0)];
    let mut b = board(&(pad("P1", 5.0, 10.005, 1.55, 0.6, 1) + &pad("P2", 5.0, 13.0, 1.0, 1.0, 1) + &run(1, &pts)));
    let before = whole(&b);
    assert_eq!(before.acute_corners, 1, "{:?}", before.corners);
    let rep = tighten::tighten(&mut b, &[]);
    let after = whole(&b);
    assert_eq!(after.acute_corners, 0, "{rep:?} {:?}", b.tracks);
    assert!(entries::entries(&b).is_empty(), "the entry still leaves the pad from its middle along its length");
}

/// A track that leaves its pad by the straight piece, turns round and comes back over the pad:
/// the loop goes, and the track starts on the pad (GitHub #25).
#[test]
fn a_track_that_comes_back_over_its_pad_loses_the_loop() {
    let pts = [(10.0, 10.005), (8.925, 10.005), (8.9, 10.0), (13.0, 10.0), (15.0, 12.0)];
    let mut b = board(&(pad("P1", 10.0, 10.005, 1.55, 0.6, 1) + &pad("P2", 15.0, 12.0, 1.0, 1.0, 1) + &run(1, &pts)));
    let before = whole(&b);
    assert_eq!(before.acute_corners, 1, "{:?}", before.corners);
    let rep = tighten::tighten(&mut b, &[]);
    let after = whole(&b);
    assert_eq!(after.acute_corners, 0, "{rep:?} {:?}", b.tracks);
    assert!(b.tracks.iter().all(|t| t.a.x.min(t.b.x) > 9.9), "nothing left of the piece out of the pad's far end: {:?}", b.tracks);
}

/// Pulled tight with its faults given back: a board that checks no worse keeps everything, and
/// names no net.
#[test]
fn what_holds_is_kept_and_no_net_is_given_back() {
    let detour = [(5.0, 10.0), (8.0, 10.0), (10.0, 8.0), (10.0, 6.0), (10.2, 6.0), (14.2, 10.0), (15.0, 10.0)];
    let mut b = board(&(pad("P1", 5.0, 10.0, 1.0, 1.0, 1) + &pad("P2", 15.0, 10.0, 1.0, 1.0, 1) + &run(1, &detour)));
    let (rep, kept, chk) = tighten::tighten_kept(&mut b, &[], &["clearance", "edge", "keepout", "via_pad"], None);
    assert!(rep.nets == 1 && kept.back.is_empty() && !kept.all, "{rep:?} {kept:?}");
    assert_eq!(chk.missing_links(), 0);
    assert!((rep.after_mm - 10.0).abs() < 1e-3, "{rep:?}");
}

/// Past its time the tightening leaves the copper as routed, and says how many nets it did not
/// come to.
#[test]
fn past_its_time_the_copper_stays_as_routed() {
    let detour = [(5.0, 10.0), (8.0, 10.0), (10.0, 8.0), (10.0, 6.0), (10.2, 6.0), (14.2, 10.0), (15.0, 10.0)];
    let mut b = board(&(pad("P1", 5.0, 10.0, 1.0, 1.0, 1) + &pad("P2", 15.0, 10.0, 1.0, 1.0, 1) + &run(1, &detour)));
    let was: Vec<_> = b.tracks.iter().map(|t| t.key()).collect();
    let (rep, kept, _) = tighten::tighten_kept(&mut b, &[1], &["clearance"], Some(std::time::Instant::now()));
    assert!(rep.nets == 0 && rep.late == 1 && kept.back.is_empty(), "{rep:?} {kept:?}");
    assert_eq!(b.tracks.iter().map(|t| t.key()).collect::<Vec<_>>(), was);
}

/// A board that was routed comes with that routing in it, and routing it again takes all of it
/// up (but what is locked). A piece laid again just where one lay then is the new run's own: the
/// board comes out as it did the first time, tidied up alike. Taken for copper the board came
/// with, such a piece was held while the rest was pulled tight, and an end of it in nothing was
/// neither settled nor named (issue #29).
#[test]
fn a_routed_board_routed_again_comes_out_the_same() {
    let exe = env!("CARGO_BIN_EXE_pcbcraft");
    let dir = std::env::temp_dir().join(format!("pcbcraft-routed-again-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let run = |words: &[&str]| {
        let o = std::process::Command::new(exe).args(words).current_dir(&dir).env("PCBCRAFT_NO_DAEMON", "1").env("PCBCRAFT_NO_KICAD_CHECK", "1").env("PCBCRAFT_HOME", dir.join("home")).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
    };
    run(&["synth", "-o", "b.kicad_pcb", "--parts", "50", "--seed", "5", "--layers", "4"]);
    run(&["place", "b.kicad_pcb", "--quiet", "-o", "p.kicad_pcb"]);
    for router in ["vinka", "fluva"] {
        let (first, again) = (format!("{router}-1.kicad_pcb"), format!("{router}-2.kicad_pcb"));
        let said = run(&["route", "p.kicad_pcb", "--router", router, "--quiet", "-o", &first]);
        let said_again = run(&["route", &first, "--router", router, "--quiet", "-o", &again]);
        let copper = |f: &str| {
            let (b, _) = pcbcraft::kicad::load(&dir.join(f)).unwrap_or_else(|e| panic!("{e}\n{said}\n{said_again}"));
            let mut v: Vec<String> = b.tracks.iter().map(|t| format!("{:.4} {:.4} {:.4} {:.4} {} {} {:.3}", t.a.x, t.a.y, t.b.x, t.b.y, t.layer, t.net, t.width)).collect();
            v.extend(b.vias.iter().map(|v| format!("via {:.4} {:.4} {}", v.pos.x, v.pos.y, v.net)));
            v.sort();
            v
        };
        let (c1, c2) = (copper(&first), copper(&again));
        assert!(!c1.is_empty(), "{said}");
        assert!(c1 == c2, "{router}: {} pieces the first time, {} again; of the first {} are not in the second\n{said_again}", c1.len(), c2.len(), c1.iter().filter(|x| !c2.contains(x)).count());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Nets laid anew on a routed board, and laid anew again, come out the same: what --anew takes up
/// is the board's no more, so a piece laid again just where one lay is the run's own, pulled
/// tight alike. Taken for the board's own it was held, and the second run left two pieces more
/// (issue #29 for --link, PCB-427).
#[test]
fn nets_laid_anew_again_come_out_the_same() {
    let exe = env!("CARGO_BIN_EXE_pcbcraft");
    let dir = std::env::temp_dir().join(format!("pcbcraft-anew-again-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let run = |words: &[&str]| {
        let o = std::process::Command::new(exe).args(words).current_dir(&dir).env("PCBCRAFT_NO_DAEMON", "1").env("PCBCRAFT_NO_KICAD_CHECK", "1").env("PCBCRAFT_HOME", dir.join("home")).output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
    };
    run(&["synth", "-o", "b.kicad_pcb", "--parts", "40", "--seed", "3", "--layers", "4"]);
    run(&["place", "b.kicad_pcb", "--quiet", "-o", "p.kicad_pcb"]);
    run(&["route", "p.kicad_pcb", "--router", "fluva", "--quiet", "-o", "r.kicad_pcb"]);
    let (b, _) = pcbcraft::kicad::load(&dir.join("r.kicad_pcb")).unwrap();
    let nets: Vec<String> = (2..8).map(|n| b.net_name(n).to_string()).collect();
    let anew = |from: &str, to: &str| {
        let mut words = vec!["route", from, "--router", "fluva", "--anew", "--quiet", "-o", to];
        for n in &nets {
            words.extend(["--link", n.as_str()]);
        }
        run(&words)
    };
    let said = anew("r.kicad_pcb", "l1.kicad_pcb");
    let said_again = anew("l1.kicad_pcb", "l2.kicad_pcb");
    let copper = |f: &str| {
        let (b, _) = pcbcraft::kicad::load(&dir.join(f)).unwrap_or_else(|e| panic!("{e}\n{said}\n{said_again}"));
        let mut v: Vec<String> = b.tracks.iter().map(|t| format!("{:.4} {:.4} {:.4} {:.4} {} {} {:.3}", t.a.x, t.a.y, t.b.x, t.b.y, t.layer, t.net, t.width)).collect();
        v.extend(b.vias.iter().map(|v| format!("via {:.4} {:.4} {}", v.pos.x, v.pos.y, v.net)));
        v.sort();
        v
    };
    let (c1, c2) = (copper("l1.kicad_pcb"), copper("l2.kicad_pcb"));
    assert!(!c1.is_empty(), "{said}");
    assert_eq!(c1, c2, "{said}\n---\n{said_again}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A hole without copper keeps the board's hole clearance, more than the class's: a run is pulled
/// no nearer to it than that, and a stub out of a pad is not laid nearer (PCB-535).
#[test]
fn a_run_pulled_tight_keeps_the_hole_clearance_of_a_bare_hole() {
    let hole = r#"  (footprint "h" (layer "F.Cu") (at 10 11.7) (property "Reference" "H1" (at 0 -2) (layer "F.SilkS"))
    (pad "" np_thru_hole circle (at 0 0) (size 3 3) (drill 3) (layers "*.Cu" "*.Mask")))
"#;
    let detour = [(5.0, 10.0), (6.0, 9.0), (7.0, 8.0), (8.0, 7.0), (12.0, 7.0), (13.0, 8.0), (14.0, 9.0), (15.0, 10.0)];
    let mut b = board(&(pad("P1", 5.0, 10.0, 1.0, 1.0, 1) + &pad("P2", 15.0, 10.0, 1.0, 1.0, 1) + hole + &run(1, &detour)));
    b.rules.hole_clearance = 0.5;
    whole(&b);
    let was = length(&b, 1);
    tighten::tighten(&mut b, &[]);
    assert!(length(&b, 1) < was - 0.1, "pulled nearer: {:?}", b.tracks);
    whole(&b);
    let near = b.tracks.iter().map(|t| pcbcraft::geom::dist_pt_seg(Pt::new(10.0, 11.7), t.a, t.b) - 1.6).fold(f64::INFINITY, f64::min);
    assert!((0.5 - 1e-6..0.75).contains(&near), "{near}");
}
