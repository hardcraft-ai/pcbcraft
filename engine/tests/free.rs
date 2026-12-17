// SPDX-License-Identifier: Apache-2.0
//! The choice of router (`--router vinka|fluva`, VINKA on the grid and FLUVA off it) and its way
//! through the program: the parameters, a job, a habit, the command line, the app; FLUVA's world,
//! hulls, via sites, search and control (PCB-62, steps 1 to 4), and what it lays on small boards
//! and made-up ones.

use pcbcraft::board::Track;
use pcbcraft::explore::{self, Job};
use pcbcraft::free::{NetOut, Outcome};
use pcbcraft::geom::Pt;
use pcbcraft::json::Json;
use pcbcraft::place::{self, PlaceParams};
use pcbcraft::route::{self, RouteParams, Router, RouterKind};
use pcbcraft::session::{self, App, Events};
use pcbcraft::synth::{self, SynthParams};
use pcbcraft::{drc, habits, kicad};
use std::sync::mpsc;
use std::time::Duration;

/// A small made-up board, placed and without copper.
fn placed() -> pcbcraft::board::Board {
    let src = synth::board(&SynthParams { parts: 24, seed: 3, layers: 2, placed: false, ..Default::default() });
    let (mut board, _) = kicad::parse(&src).expect("made-up board parses");
    let rep = place::place(&mut board, &PlaceParams { seed: 3, ..PlaceParams::default() }, &mut |_, _| true);
    assert!(rep.overlap < 1e-6);
    board
}

/// The links open on a board, per net, as the check counts them.
fn open_links(board: &pcbcraft::board::Board) -> Vec<(usize, usize)> {
    let mut open = drc::check(board).unconnected;
    open.sort_unstable();
    open
}

#[test]
fn the_default_router_is_vinka_the_grid_router() {
    assert_eq!(RouteParams::default().router, RouterKind::Grid);
    assert_eq!((RouterKind::Grid.name(), RouterKind::Free.name()), ("vinka", "fluva"));
    assert_eq!(RouterKind::parse("vinka"), Some(RouterKind::Grid));
    assert_eq!(RouterKind::parse("fluva"), Some(RouterKind::Free));
    // The names before the routers had names of their own still read.
    assert_eq!(RouterKind::parse("grid"), Some(RouterKind::Grid));
    assert_eq!(RouterKind::parse("free"), Some(RouterKind::Free));
    assert_eq!(RouterKind::parse("Fluva"), None);
    for kind in [RouterKind::Grid, RouterKind::Free] {
        assert_eq!(RouterKind::parse(kind.name()), Some(kind));
    }
}

#[test]
fn the_choice_of_router_survives_the_trip_through_a_job() {
    for kind in [RouterKind::Grid, RouterKind::Free] {
        let p = RouteParams { router: kind, ..RouteParams::default() };
        let text = explore::route_to_json(&p).write();
        let back = explore::route_from_json(&Json::parse(&text).unwrap()).unwrap();
        assert_eq!(back.router, kind, "{text}");
        assert_eq!(explore::route_to_json(&back).write(), text);
        // The same inside a branch's job, which is what goes to the queue and to other machines.
        let job = Job { n: 0, board: 0, label: "as given".into(), place: None, route: p };
        let back = Job::from_json(&Json::parse(&job.to_json().write()).unwrap()).unwrap();
        assert_eq!(back.route.router, kind);
    }
    // The branches of an explore keep the router they were started with.
    let free = RouteParams { router: RouterKind::Free, ..RouteParams::default() };
    assert!(explore::variants(5, &free, None, 1, 2).iter().all(|j| j.route.router == RouterKind::Free));
}

#[test]
fn a_job_that_names_no_router_is_vinkas() {
    // As every job, restore point and record written before there were two routers.
    let written = explore::route_to_json(&RouteParams { router: RouterKind::Free, ..RouteParams::default() });
    let old = Json::Obj(written.entries().filter(|(k, _)| *k != "router").map(|(k, v)| (k.to_string(), v.clone())).collect());
    assert!(old.get("router").is_none() && old.get("grid").is_some());
    assert_eq!(explore::route_from_json(&old).unwrap().router, RouterKind::Grid);
    // One written with the old names reads as the router they named.
    for (name, kind) in [("grid", RouterKind::Grid), ("free", RouterKind::Free)] {
        let mut was = written.clone();
        was.set("router", name.into());
        assert_eq!(explore::route_from_json(&was).unwrap().router, kind);
    }
    assert_eq!(written.get("router").and_then(|v| v.as_str()), Some("fluva"));
    // A router this pcbcraft does not have is refused, not routed with another.
    let mut odd = written.clone();
    odd.set("router", "maze".into());
    assert!(explore::route_from_json(&odd).unwrap_err().contains("router"));
}

#[test]
fn a_habit_may_set_the_router() {
    let mut board = placed();
    let asked = habits::pairs("route", &["--router".to_string(), "fluva".to_string()]).unwrap();
    let mut p = RouteParams::default();
    habits::apply_route(&mut p, &mut board, &asked).unwrap();
    assert_eq!(p.router, RouterKind::Free);
    let odd = habits::pairs("route", &["--router".to_string(), "maze".to_string()]).unwrap();
    let said = habits::apply_route(&mut p, &mut board, &odd).unwrap_err();
    assert!(said.contains("vinka") && said.contains("fluva"), "{said}");
}

#[test]
fn fluva_runs_to_its_end_and_tells_what_is_open() {
    let mut board = placed();
    let before = open_links(&board);
    assert!(!before.is_empty());
    let params = RouteParams { router: RouterKind::Free, ..RouteParams::default() };
    let mut steps = Vec::new();
    let router = route::route(&mut board, &params, &mut |r, st| {
        // What a viewer is shown each round must hold on a carrier too.
        let ev = pcbcraft::scene::route_event(r, st);
        assert_eq!(ev.get("open").and_then(|v| v.as_f64()), Some(st.missing as f64));
        steps.push(st.stage);
        true
    });
    assert_eq!(router.kind(), RouterKind::Free);
    // The passes, the polish sweep (on by default), and last the copper as written, as the sweep.
    assert_eq!(steps.last(), Some(&"optimize"), "the callback hears of the run, last at its end: {steps:?}");
    assert!(steps.contains(&"negotiate"));
    assert_eq!(router.stats.len(), steps.len());
    // No grid behind it.
    assert_eq!(router.grid_size(), (0, 0, board.layers.len()));
    assert_eq!(router.bytes(), 0);
    assert!(router.conflict_points().is_empty() && router.in_pad_unused().is_empty());
    assert_eq!((router.fans, router.fans_used, router.in_pad, router.entries), (0, 0, 0, 0));
    // What it says is open is what is open on the board.
    let mut failed = router.failed();
    failed.sort_unstable();
    assert_eq!(failed, open_links(&board));
    assert_eq!(router.net_count(), route::nets_to_route(&board, &params).len());
    // The lines a command prints of it: every open net with a reason.
    let lines = pcbcraft::link::failed_lines(&board, &router);
    assert_eq!(lines.iter().filter(|l| l.starts_with("  failed ")).count(), failed.len());
    assert!(pcbcraft::link::escape_lines(&params, &router).is_empty());

    // Copper is laid, what it carries is what is on the board, fewer links are open than before,
    // and every net left open says why in the router's own words.
    assert!(!board.tracks.is_empty());
    let (tracks, vias) = router.emit();
    assert_eq!((tracks.len(), vias.len()), (board.tracks.len(), board.vias.len()));
    let sum = |v: &[(usize, usize)]| v.iter().map(|x| x.1).sum::<usize>();
    assert!(sum(&open_links(&board)) < sum(&before) / 2, "{:?} against {:?}", open_links(&board), before);
    assert!(failed.iter().all(|&(n, _)| router.why_open(n).is_some_and(|w| !w.is_empty())));
    assert!(!router.warnings.iter().any(|w| w.contains("not written yet")), "{:?}", router.warnings);
}

/// Routing what is open around copper that stays goes through the same door: FLUVA is given
/// only the nets named, and the copper of the others is not touched.
#[test]
fn fluva_leaves_kept_copper_alone() {
    let mut board = placed();
    route::route(&mut board, &RouteParams::default(), &mut |_, _| true);
    assert_eq!(drc::check(&board).missing_links(), 0);
    let net = board.tracks[0].net;
    board.tracks.retain(|t| t.net != net);
    board.vias.retain(|v| v.net != net);
    let kept = (board.tracks.len(), board.vias.len());
    let others = |b: &pcbcraft::board::Board| (b.tracks.iter().filter(|t| t.net != net).map(|t| (t.a, t.b, t.layer, t.net)).collect::<Vec<_>>(), b.vias.iter().filter(|v| v.net != net).count());
    let before = others(&board);
    let params = RouteParams { router: RouterKind::Free, ..RouteParams::default() };
    let (nets, router) = pcbcraft::rework::complete(&mut board, &params, &mut |_, _| true);
    assert_eq!(nets, vec![net]);
    let router = router.expect("something was open");
    assert_eq!(router.net_count(), 1);
    assert_eq!(others(&board), before, "the other nets keep their copper");
    assert!(board.tracks.len() > kept.0, "the net got copper again");
    // The net is joined, and `failed` is empty.
    assert_eq!(router.failed(), vec![]);
    assert_eq!(drc::check(&board).unconnected.iter().filter(|u| u.0 == net).count(), 0);
}

/// What FLUVA hands back is what the carrier tells, to the letter: this is all the rest of the
/// program ever sees of a routing of FLUVA's.
#[test]
fn a_carrier_tells_what_fluva_handed_it() {
    let board = placed();
    let params = RouteParams { router: RouterKind::Free, in_pad: vec!["U1.1".into()], ..RouteParams::default() };
    let track = Track { a: Pt::new(1.0, 1.0), b: Pt::new(4.0, 5.0), width: 0.2, layer: 0, net: 3, locked: false };
    let out = Outcome {
        nets: vec![
            NetOut { net: 1, plane: true, missing: 0, why: String::new() },
            NetOut { net: 3, plane: false, missing: 0, why: String::new() },
            NetOut { net: 4, plane: false, missing: 2, why: "no way past J1".into() },
            NetOut { net: 5, plane: false, missing: 1, why: String::new() },
        ],
        tracks: vec![track],
        warnings: vec!["a word of warning".into()],
        walled: vec![(5, 1)],
        ..Outcome::default()
    };
    let mut r = Router::carrier(&board, &params, out);
    assert_eq!(r.kind(), RouterKind::Free);
    assert_eq!(r.net_count(), 4);
    assert_eq!(r.plane_nets(), vec![1]);
    assert_eq!(r.failed(), vec![(4, 2), (5, 1)]);
    assert_eq!(r.why_open(4), Some("no way past J1"));
    assert_eq!(r.why_open(5), None, "no word of its own: told from what walls it in");
    assert_eq!(r.why_open(3), None);
    assert_eq!(r.walled, vec![(5, 1)]);
    assert_eq!(r.warnings, vec!["a word of warning".to_string()]);
    assert_eq!(r.roles.len(), board.layers.len());
    let lines = pcbcraft::link::failed_lines(&board, &r);
    assert!(lines.iter().any(|l| l.contains("(2 link(s)): no way past J1")), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("(1 link(s)): fixed copper is in the way")), "{lines:?}");
    // The copper it laid is what a viewer is shown as the router's.
    let (tracks, vias) = r.emit();
    assert_eq!((tracks.len(), vias.len()), (1, 0));
    assert!((tracks[0].a.dist(tracks[0].b) - 5.0).abs() < 1e-9 && tracks[0].net == 3);
    // A pad named for a via in the pad is told as not given one: those are VINKA's.
    assert_eq!(r.in_pad_missed.len(), 1);
    assert!(pcbcraft::link::escape_lines(&params, &r).iter().any(|l| l.contains("0 of 1 pad(s) named")));
    // VINKA's stages do nothing on it, and nothing of what it carries is lost in them.
    r.negotiate(&mut |_, _| true);
    r.optimize(&mut |_, _| true);
    let st = r.sample();
    assert_eq!((st.missing, st.vias), (3, 0));
    assert!((st.length - 5.0).abs() < 1e-9);
    assert_eq!(r.failed(), vec![(4, 2), (5, 1)]);
    assert_eq!(r.emit().0.len(), 1);
    // After the board was changed past the routing, what is open follows the board.
    r.settle_open(&std::collections::HashMap::from([(4, 1)]));
    assert_eq!(r.failed(), vec![(4, 1)]);
}

/// Run the command in `dir`: how it ended, and what it said.
fn run(dir: &std::path::Path, words: &[&str]) -> (Option<i32>, String) {
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_pcbcraft"))
        .args(words)
        .current_dir(dir)
        .env("PCBCRAFT_NO_DAEMON", "1")
        .env("PCBCRAFT_NO_KICAD_CHECK", "1")
        .env("PCBCRAFT_HOME", dir.join("home"))
        .output()
        .unwrap();
    (o.status.code(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

#[test]
fn the_command_takes_the_router_by_name_and_names_the_choices() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-free-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (_, said) = run(&dir, &["synth", "-o", "b.kicad_pcb", "--parts", "24", "--seed", "3"]);
    assert!(dir.join("b.kicad_pcb").is_file(), "{said}");
    run(&dir, &["place", "b.kicad_pcb", "--quiet", "-o", "p.kicad_pcb"]);

    // A router there is not: refused before any work, with the ones there are.
    let (code, said) = run(&dir, &["route", "p.kicad_pcb", "--router", "foo", "-o", "x.kicad_pcb"]);
    assert_eq!(code, Some(2), "{said}");
    assert!(said.contains("--router") && said.contains("vinka") && said.contains("fluva") && said.contains("foo"), "{said}");
    assert!(!dir.join("x.kicad_pcb").exists());
    // The other commands that take the options of route know it too.
    for words in [&["probe", "p.kicad_pcb", "--router", "foo"][..], &["explore", "p.kicad_pcb", "--router", "foo", "-o", "branches"]] {
        let (code, said) = run(&dir, words);
        assert_eq!(code, Some(2), "{}: {said}", words[0]);
        assert!(said.contains("vinka or fluva"), "{}: {said}", words[0]);
    }
    let (_, help) = run(&dir, &["route", "--help"]);
    assert!(help.contains("--router vinka|fluva"), "{help}");

    // VINKA by its name is the run without the option, and by its old name too.
    let (code, said) = run(&dir, &["route", "p.kicad_pcb", "--router", "vinka", "--quiet", "-o", "g.kicad_pcb"]);
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains("route      grid 0.1 mm"), "{said}");
    run(&dir, &["route", "p.kicad_pcb", "--quiet", "-o", "d.kicad_pcb"]);
    assert_eq!(std::fs::read(dir.join("g.kicad_pcb")).unwrap(), std::fs::read(dir.join("d.kicad_pcb")).unwrap());
    run(&dir, &["route", "p.kicad_pcb", "--router", "grid", "--quiet", "-o", "o.kicad_pcb"]);
    assert_eq!(std::fs::read(dir.join("g.kicad_pcb")).unwrap(), std::fs::read(dir.join("o.kicad_pcb")).unwrap());

    // FLUVA from end to end: the board is written and checked, nothing of a grid is told.
    let (code, said) = run(&dir, &["route", "p.kicad_pcb", "--router", "fluva", "-o", "f.kicad_pcb"]);
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains("route      FLUVA, no grid"), "{said}");
    assert!(!said.contains("route      grid") && !said.contains("the router's maps"), "{said}");
    assert!(said.contains("wrote f.kicad_pcb"), "{said}");
    let (routed, _) = kicad::load(&dir.join("f.kicad_pcb")).unwrap_or_else(|e| panic!("{e}\n{said}"));
    let (bare, _) = kicad::load(&dir.join("p.kicad_pcb")).unwrap();
    // The board comes out routed, legal, and with fewer links open than it went in with.
    assert!(!routed.tracks.is_empty());
    let rep = drc::check(&routed);
    assert!(rep.missing_links() < drc::check(&bare).missing_links());
    assert_eq!(rep.count("clearance") + rep.count("edge") + rep.count("keepout") + rep.count("via_pad"), 0, "{said}");
    // Pieces out of the pads first, then FLUVA: no acute corner where they meet.
    assert_eq!(rep.acute_corners, 0, "{said}");
    assert!(!said.contains("not written yet"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The app's Route with the router set to Fluva, on a made-up board: the run ends through
/// `session::run_route`, the page hears of it stage by stage (its passes as `negotiate`, ticks within
/// a pass as `fluva`, the polish sweep as `optimize`, the last word the stage that ran last), and
/// Optimise has no routing of the session to carry on from.
#[test]
fn the_app_routes_with_fluva_and_keeps_no_grid_for_stage_two() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-free-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("made")).unwrap();
    // The folder is the workspace of this test: the app changes nothing outside one.
    std::env::set_var("PCBCRAFT_HOME", &dir);
    let path = dir.join("made").join("made.kicad_pcb");
    let src = synth::board(&SynthParams { parts: 24, seed: 3, layers: 2, placed: false, ..Default::default() });
    let (mut board, doc) = kicad::parse(&src).unwrap();
    place::place(&mut board, &PlaceParams { seed: 3, ..PlaceParams::default() }, &mut |_, _| true);
    kicad::save(&board, &doc, &path, &kicad::SaveOptions::default()).unwrap();
    let open_before = drc::check(&board).missing_links();
    assert!(open_before > 0);
    let app = App::default();
    session::open_board(path.to_string_lossy().to_string(), &app).unwrap();
    let (tx, rx) = mpsc::channel();
    let events = Events::new(move |name, payload| {
        if name == "done" || name == "progress" || name == "warnings" {
            let _ = tx.send((name.to_string(), payload));
        }
    });
    session::call(&app, &events, "run_route", &Json::obj(vec![("params", r#"{"router":"fluva","passes":3,"live":true}"#.into())])).unwrap();
    let mut heard = Vec::new();
    let done = loop {
        let (name, payload) = rx.recv_timeout(Duration::from_secs(120)).expect("the run ends");
        if name == "done" {
            break Json::parse(&payload).unwrap();
        }
        heard.push((name, Json::parse(&payload).unwrap()));
    };
    assert!(done.get("error").is_none(), "{}", done.write());
    let progress: Vec<&Json> = heard.iter().filter(|h| h.0 == "progress").map(|h| &h.1).collect();
    let stages: Vec<(String, f64)> = progress.iter().map(|p| (p.get("stage").and_then(|v| v.as_str()).unwrap_or("").to_string(), p.get("iter").and_then(|v| v.as_f64()).unwrap_or(-1.0))).collect();
    assert!(stages.iter().all(|s| ["fluva", "negotiate", "optimize"].contains(&s.0.as_str())), "{stages:?}");
    // The passes in order, one word each, then the polish sweep; the last word repeats its stage.
    let passes: Vec<f64> = stages.iter().filter(|s| s.0 == "negotiate").map(|s| s.1).collect();
    assert!(!passes.is_empty() && passes.windows(2).all(|w| w[1] == w[0] + 1.0) && passes[0] == 1.0, "{stages:?}");
    let first_polish = stages.iter().position(|s| s.0 == "optimize").expect("the polish sweep is told");
    assert!(stages[..first_polish].iter().any(|s| s.0 == "negotiate"), "{stages:?}");
    assert_eq!(stages.last().map(|s| s.0.as_str()), Some("optimize"), "{stages:?}");
    // Every word shows the copper as it stands and what is open on it.
    for p in &progress {
        assert!(p.get("open").and_then(|v| v.as_f64()).is_some_and(|o| o <= open_before as f64), "{}", p.write());
    }
    assert!(heard.iter().any(|h| h.0 == "warnings"));
    assert_eq!(done.get("can_optimize").and_then(|v| v.as_bool()), Some(false), "no grid kept for stage two");
    assert!(done.get("tracks").map_or(0, |v| v.as_arr().len()) > 0, "{}", done.write());
    // What the page is told is open at the end is what the restore point says.
    let last_open = progress.last().unwrap().get("open").and_then(|v| v.as_f64()).unwrap();
    assert_eq!(done.path(&["metrics", "unconnected_links"]).and_then(|v| v.as_f64()), Some(last_open));
    assert!(last_open < open_before as f64 / 2.0);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------------------------
// The world of FLUVA and its legality queries (step 1 of PCB-62). Legal by
// construction stands on one property: whatever `cast` and `via_cast` let through, the board's
// own check finds no fault in, and whatever they stop, the check (or, for holes, KiCad's
// hole-to-hole rule) would fault, but for a band of a couple of micrometres round equality.

use pcbcraft::board::{Board, NetClass, PadKind, Via};
use pcbcraft::free::geom::{sd_pt_rect, sd_seg_rect, snap_pt, Rect};
use pcbcraft::free::world::{hole_to_hole_faults, Hits, Kind, Why, World, ACCEPT, NONE};
use pcbcraft::geom::RBox;
use pcbcraft::rng::Rng;

/// Within this of equality the check and the queries may disagree, mm: the check's own tolerance
/// is 1 µm and the queries' 0.1 µm, and `RBox::dist_seg` stops its search some nanometres high.
const BAND: f64 = 2e-6;

/// A board made to be hard on the queries: pads turned by 30° and 45° (rounded and square),
/// through pads whose ring is narrower than the hole clearance, a hole without copper, keep-outs
/// for tracks and vias and for vias alone, a slanted board edge, copper that stays, a pad of no
/// net, a round cut-out and a kept arc (both read as chords), and net classes with a clearance
/// among their own (`among`), a narrower clearance, a class kept to one layer and one without vias.
fn torture() -> (Board, RouteParams) {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B") (net 3 "GND") (net 4 "HV1") (net 5 "HV2") (net 6 "C") (net 7 "D") (net 8 "E")
  (gr_line (start 0 0) (end 34 0) (layer "Edge.Cuts") (stroke (width 0.05) (type solid)))
  (gr_line (start 34 0) (end 40 3.464102) (layer "Edge.Cuts") (stroke (width 0.05) (type solid)))
  (gr_line (start 40 3.464102) (end 40 30) (layer "Edge.Cuts") (stroke (width 0.05) (type solid)))
  (gr_line (start 40 30) (end 0 30) (layer "Edge.Cuts") (stroke (width 0.05) (type solid)))
  (gr_line (start 0 30) (end 0 0) (layer "Edge.Cuts") (stroke (width 0.05) (type solid)))
  (gr_circle (center 36.5 26.5) (end 37.7 26.5) (layer "Edge.Cuts") (stroke (width 0.1) (type solid)) (fill no))
  (footprint "t:U30" (layer "F.Cu") (at 10 8 30) (property "Reference" "U1" (at 0 -3 30) (layer "F.Fab"))
    (pad "1" smd roundrect (at -2.7 -0.635 30) (size 1.55 0.6) (layers "F.Cu") (roundrect_rratio 0.25) (net 1 "A"))
    (pad "2" smd roundrect (at -2.7 0.635 30) (size 1.55 0.6) (layers "F.Cu") (roundrect_rratio 0.25) (net 2 "B"))
    (pad "3" smd roundrect (at 2.7 -0.635 30) (size 1.55 0.6) (layers "F.Cu") (roundrect_rratio 0.25) (net 3 "GND"))
    (pad "4" smd roundrect (at 2.7 0.635 30) (size 1.55 0.6) (layers "F.Cu") (roundrect_rratio 0.25) (net 4 "HV1")))
  (footprint "t:U45" (layer "F.Cu") (at 24 9 45) (property "Reference" "U2" (at 0 -3 45) (layer "F.Fab"))
    (pad "1" smd rect (at -2.7 -0.635 45) (size 1.55 0.6) (layers "F.Cu") (net 6 "C"))
    (pad "2" smd rect (at -2.7 0.635 45) (size 1.55 0.6) (layers "F.Cu") (net 7 "D"))
    (pad "3" smd rect (at 2.7 -0.635 135) (size 1.55 0.6) (layers "F.Cu") (net 5 "HV2"))
    (pad "4" smd rect (at 2.7 0.635 45) (size 1.55 0.6) (layers "F.Cu") (net 1 "A")))
  (footprint "t:J" (layer "F.Cu") (at 8 20 0) (property "Reference" "J1" (at 0 -3 0) (layer "F.Fab"))
    (pad "1" thru_hole circle (at 0 0) (size 1 1) (drill 0.9) (layers "*.Cu") (net 2 "B"))
    (pad "2" thru_hole circle (at 2.54 0) (size 1 1) (drill 0.9) (layers "*.Cu") (net 3 "GND"))
    (pad "3" thru_hole oval (at 5.08 0) (size 1.2 1.8) (drill 0.8) (layers "*.Cu") (net 6 "C")))
  (footprint "t:H" (layer "F.Cu") (at 30 22 0) (property "Reference" "H1" (at 0 -3 0) (layer "F.Fab"))
    (pad "" np_thru_hole circle (at 0 0) (size 2.2 2.2) (drill 2.2) (layers "*.Cu")))
  (footprint "t:R" (layer "F.Cu") (at 18 22 0) (property "Reference" "R1" (at 0 -3 0) (layer "F.Fab"))
    (pad "1" smd roundrect (at -0.825 0) (size 0.9 0.95) (layers "F.Cu") (roundrect_rratio 0.25) (net 4 "HV1"))
    (pad "2" smd roundrect (at 0.825 0) (size 0.9 0.95) (layers "F.Cu") (roundrect_rratio 0.25) (net 5 "HV2")))
  (footprint "t:R" (layer "B.Cu") (at 20 15 30) (property "Reference" "R2" (at 0 -3 30) (layer "F.Fab"))
    (pad "1" smd roundrect (at -0.825 0 30) (size 0.9 0.95) (layers "B.Cu") (roundrect_rratio 0.25))
    (pad "2" smd roundrect (at 0.825 0 30) (size 0.9 0.95) (layers "B.Cu") (roundrect_rratio 0.25) (net 8 "E")))
  (footprint "t:R" (layer "F.Cu") (at 33 9 0) (property "Reference" "R3" (at 0 -3 0) (layer "F.Fab"))
    (pad "1" smd roundrect (at -0.825 0) (size 0.9 0.95) (layers "F.Cu") (roundrect_rratio 0.25) (net 8 "E"))
    (pad "2" smd roundrect (at 0.825 0) (size 0.9 0.95) (layers "F.Cu") (roundrect_rratio 0.25) (net 7 "D")))
  (zone (net 0) (net_name "") (layers "F.Cu" "B.Cu") (hatch edge 0.5)
    (keepout (tracks not_allowed) (vias not_allowed) (pads allowed) (copperpour allowed) (footprints allowed))
    (polygon (pts (xy 13 12) (xy 17 12.5) (xy 16 16) (xy 13.5 15))))
  (zone (net 0) (net_name "") (layers "F.Cu" "B.Cu") (hatch edge 0.5)
    (keepout (tracks allowed) (vias not_allowed) (pads allowed) (copperpour allowed) (footprints allowed))
    (polygon (pts (xy 30 13) (xy 35 13) (xy 35 16) (xy 30 16))))
  (segment (start 3 3) (end 3 12) (width 0.2) (layer "F.Cu") (net 1) (locked yes))
  (segment (start 26 18) (end 34 26) (width 0.25) (layer "B.Cu") (net 7) (locked yes))
  (via (at 12 26) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 3) (locked yes))
  (arc (start 22 26) (mid 24 24) (end 26 26) (width 0.2) (layer "B.Cu") (net 2) (locked yes))
)"#;
    let (mut b, _) = kicad::parse(text).expect("the torture board parses");
    b.rules.clearance = 0.2;
    b.rules.track_width = 0.2;
    b.rules.edge_clearance = 0.3;
    b.rules.hole_clearance = 0.3;
    b.rules.hole_to_hole = 0.25;
    let class = |name: &str, clearance: f64, track_width: f64, via_dia: f64, via_drill: f64| NetClass { name: name.into(), clearance, track_width, via_dia, via_drill };
    b.classes = vec![class("HV", 0.4, 0.3, 0.8, 0.4), class("Fine", 0.12, 0.15, 0.45, 0.35), class("Back", 0.2, 0.2, 0.6, 0.3), class("Novia", 0.2, 0.25, 0.6, 0.3)];
    b.among = vec![("HV".into(), 0.25)];
    b.class_layers = vec![("Back".into(), vec!["B.Cu".into()])];
    b.class_no_vias = vec!["Novia".into()];
    // HV1, HV2: HV; C: Fine; E: Back; D: Novia.
    b.net_class = vec![0, 0, 0, 0, 1, 1, 2, 4, 3];
    assert!(b.parts.iter().any(|p| p.pads.iter().any(|q| q.kind == PadKind::NpThru)));
    // Rings so narrow that the hole clearance asks more than the clearance: 0.3 − 0.05 > 0.2.
    assert!(b.parts[2].pads[..2].iter().all(|q| b.rules.hole_clearance - q.ring > b.rules.clearance + 0.01), "rings narrower than the hole clearance");
    let params = RouteParams { router: RouterKind::Free, in_pad: vec!["U1.3".into()], ..RouteParams::default() };
    (b, params)
}

/// A made-up board in its tidy arrangement.
fn synth_board(layers: usize, seed: u64, parts: usize) -> (Board, RouteParams) {
    let src = synth::board(&SynthParams { parts, seed, layers, placed: true, ..Default::default() });
    let (b, _) = kicad::parse(&src).expect("made-up board parses");
    (b, RouteParams { router: RouterKind::Free, ..RouteParams::default() })
}

/// The faults the queries answer for: clearance, edge, keep-out (with class layers and vias)
/// and via beside pad from the check, and hole-to-hole by its own rule.
fn faults(b: &Board) -> (usize, usize) {
    let r = drc::check(b);
    let n = r.violations.iter().filter(|v| matches!(v.kind, "clearance" | "edge" | "keepout" | "via_pad")).count();
    (n, hole_to_hole_faults(b).len())
}

/// The nets copper may be laid for on a board: those with pads, and now and then no net.
fn nets_of(b: &Board) -> Vec<usize> {
    let mut nets: Vec<usize> = b.abs_pads().iter().map(|p| p.net).filter(|&n| n != 0).collect();
    nets.sort_unstable();
    nets.dedup();
    nets
}

#[derive(Default, Debug)]
struct Tally {
    tracks: usize,
    vias: usize,
    blocked: usize,
    /// Stopped by the queries within the band below equality: the check need not fault.
    band_blocked: usize,
    /// Let through, yet within the band above equality.
    band_free: usize,
    /// Vias stopped in a surface pad of their own net that the check lets pass (L2).
    stricter: usize,
}

/// Whether a via at `p` stands in any surface pad on its layers: then the check asks nothing of
/// it beside the pads of its net (`drc::via_in_a_pad`).
fn in_any_smd(b: &Board, p: Pt) -> bool {
    b.abs_pads().iter().any(|ap| ap.kind == PadKind::Smd && ap.shape.sdf(p) <= 1e-6)
}

/// How much of a blocker's shortfall is the bulge of an arc the check sees only as chords: the
/// queries hold to the arc, as KiCad does (M1), the check to its chords.
fn sag_of(w: &World, h: &pcbcraft::free::world::Hit) -> f64 {
    if h.item == NONE {
        return 0.0;
    }
    match w.item(h.item).kind {
        Kind::Edge { sag } | Kind::Track { sag } => sag,
        _ => 0.0,
    }
}

/// One piece of track tried both ways: the queries' answer against the check's.
#[allow(clippy::too_many_arguments)]
fn try_track(b: &mut Board, w: &World, base: (usize, usize), a: Pt, bb: Pt, layer: usize, net: usize, hits: &mut Hits, tally: &mut Tally) {
    let width = w.rules.width(net);
    w.cast(a, bb, width / 2.0, layer, net, hits);
    let free = hits.free();
    let deficit = hits.hard.iter().chain(&hits.soft).filter(|h| h.why != Why::Role).map(|h| h.need - h.gap - sag_of(w, h)).fold(f64::NEG_INFINITY, f64::max);
    for s in &hits.soft {
        assert!(s.conn != NONE && s.conn == w.item(s.item).conn && !w.item(s.item).fixed, "soft is the router's own copper: {s:?}");
    }
    for h in &hits.hard {
        assert!(h.item == NONE || w.item(h.item).fixed || w.item(h.item).net == net, "hard is fixed copper: {h:?}");
    }
    b.tracks.push(pcbcraft::board::Track { a, b: bb, width, layer, net, locked: false });
    let after = faults(b);
    b.tracks.pop();
    let added = after.0 > base.0;
    tally.tracks += 1;
    let what = || format!("track {a:?} → {bb:?} w {width} layer {layer} net {} : {:?} / {:?}", b.net_name(net), hits.hard, hits.soft);
    if free {
        assert!(!added, "let through, yet the check faults it: {}", what());
        let mut wider = Hits::new();
        w.cast(a, bb, width / 2.0 + BAND, layer, net, &mut wider);
        if !wider.free() {
            tally.band_free += 1;
        }
    } else {
        tally.blocked += 1;
        if deficit > BAND {
            assert!(added, "stopped by {deficit} mm, yet the check finds nothing: {}", what());
        } else {
            tally.band_blocked += 1;
        }
    }
}

/// One via tried both ways.
fn try_via(b: &mut Board, w: &World, base: (usize, usize), p: Pt, net: usize, hits: &mut Hits, tally: &mut Tally) {
    let (dia, drill) = w.rules.via(net);
    w.via_cast(p, net, hits);
    let free = hits.free();
    // A via in a surface pad of its net is refused here and let pass by the check (L2): such a
    // refusal is not the check's to confirm.
    let in_smd = in_any_smd(b, p);
    let seen = |h: &&pcbcraft::free::world::Hit| !(h.why == Why::ViaPad && (in_smd || w.item(h.item).core.dist_pt(p) - w.item(h.item).r <= 0.0));
    let deficit = hits.hard.iter().chain(&hits.soft).filter(seen).map(|h| h.need - h.gap - sag_of(w, h)).fold(f64::NEG_INFINITY, f64::max);
    b.vias.push(Via { pos: p, dia, drill, net, span: None, locked: false });
    let after = faults(b);
    b.vias.pop();
    let added = after.0 > base.0 || after.1 > base.1;
    tally.vias += 1;
    let what = || format!("via {p:?} {dia}/{drill} net {} : {:?} / {:?}", b.net_name(net), hits.hard, hits.soft);
    if free {
        assert!(!added, "let through, yet the check faults it: {} (faults {after:?} against {base:?})", what());
        let mut wider = Hits::new();
        w.via_cast_sized(p, dia + 2.0 * BAND, drill + 2.0 * BAND, net, &mut wider);
        if !wider.free() {
            tally.band_free += 1;
        }
    } else {
        tally.blocked += 1;
        if deficit > BAND {
            assert!(added, "stopped by {deficit} mm, yet the check finds nothing: {}", what());
        } else if deficit == f64::NEG_INFINITY {
            tally.stricter += 1;
        } else {
            tally.band_blocked += 1;
        }
    }
}

/// Copper laid through the world where it says yes, some of it taken up again: soft copper of
/// several connections for the queries to meet. The board gets the same copper.
fn lay_some(b: &mut Board, w: &mut World, rng: &mut Rng, tries: usize, conn0: u32) {
    let nets = nets_of(b);
    let bx = b.bbox();
    let mut hits = Hits::new();
    let kept = (b.tracks.len(), b.vias.len());
    for i in 0..tries {
        let net = nets[rng.below(nets.len())];
        let conn = conn0 + (i / 4) as u32;
        let a = snap_pt(Pt::new(rng.range(bx.lo.x, bx.hi.x), rng.range(bx.lo.y, bx.hi.y)));
        if i % 5 == 4 {
            w.via_cast(a, net, &mut hits);
            if hits.free() {
                let (dia, drill) = w.rules.via(net);
                w.lay_via(a, dia, drill, net, conn);
            }
            continue;
        }
        let ang = rng.range(0.0, std::f64::consts::TAU);
        let len = rng.range(0.3, 5.0);
        let c = snap_pt(a + Pt::new(ang.cos(), ang.sin()) * len);
        let layer = rng.below(b.layers.len());
        w.cast(a, c, w.rules.width(net) / 2.0, layer, net, &mut hits);
        if hits.free() {
            w.lay_track(a, c, w.rules.width(net), layer, net, conn);
        }
    }
    // Some connections taken up again: their copper must leave the answers.
    for k in 0..(tries / 4) as u32 {
        if k % 3 == 0 {
            w.rip(conn0 + k);
        }
    }
    let (t, v) = w.laid();
    b.tracks.truncate(kept.0);
    b.vias.truncate(kept.1);
    b.tracks.extend(t);
    b.vias.extend(v);
}

/// Where things are on a board: pads, vias, the middles and ends of tracks and edges, the corners
/// of keep-outs. Half the samples start near one of them, where the narrow terms of the needs
/// (a thin ring, a hole without copper, the corner of a turned pad) decide.
fn hot_spots(b: &Board) -> Vec<Pt> {
    let mut v: Vec<Pt> = b.abs_pads().iter().map(|p| p.shape.c).collect();
    v.extend(b.vias.iter().map(|x| x.pos));
    v.extend(b.tracks.iter().flat_map(|t| [t.a, t.b, (t.a + t.b) * 0.5]));
    v.extend(b.edges.iter().flat_map(|e| [e.0, (e.0 + e.1) * 0.5]));
    v.extend(b.abs_keepouts().iter().flat_map(|k| k.poly.clone()));
    v
}

/// A random piece near the board or near something on it: short mostly, now and then long; on the
/// lattice or not.
fn random_piece(rng: &mut Rng, bx: &pcbcraft::geom::Aabb, hot: &[Pt]) -> (Pt, Pt) {
    let a = if rng.f64() < 0.5 {
        let ang = rng.range(0.0, std::f64::consts::TAU);
        hot[rng.below(hot.len())] + Pt::new(ang.cos(), ang.sin()) * rng.range(0.0, 2.0)
    } else {
        Pt::new(rng.range(bx.lo.x - 1.0, bx.hi.x + 1.0), rng.range(bx.lo.y - 1.0, bx.hi.y + 1.0))
    };
    let ang = rng.range(0.0, std::f64::consts::TAU);
    let len = if rng.f64() < 0.1 { rng.range(4.0, 15.0) } else { rng.range(0.0, 4.0) };
    let b = a + Pt::new(ang.cos(), ang.sin()) * len;
    if rng.f64() < 0.3 {
        (snap_pt(a), snap_pt(b))
    } else {
        (a, b)
    }
}

/// The property on one board: random pieces and vias, then pieces and vias moved to where the
/// answer turns and tried a hair either side of it.
fn property(mut b: Board, params: &RouteParams, seed: u64, samples: usize) -> Tally {
    let mut rng = Rng::new(seed ^ 0x6672_6565);
    let mut w = World::new(&b, params);
    lay_some(&mut b, &mut w, &mut rng, samples / 2, 1);
    // What was laid becomes fixed in a new world, and more soft copper goes on top of it.
    let mut w = World::new(&b, params);
    lay_some(&mut b, &mut w, &mut rng, samples / 3, 10_000);
    let base = faults(&b);
    let nets = nets_of(&b);
    let bx = b.bbox();
    let hot = hot_spots(&b);
    let nl = b.layers.len();
    let mut hits = Hits::new();
    let mut tally = Tally::default();
    for _ in 0..samples {
        let net = if rng.f64() < 0.03 { 0 } else { nets[rng.below(nets.len())] };
        let (a, c) = random_piece(&mut rng, &bx, &hot);
        try_track(&mut b, &w, base, a, c, rng.below(nl), net, &mut hits, &mut tally);
        let net = nets[rng.below(nets.len())];
        try_via(&mut b, &w, base, a, net, &mut hits, &mut tally);
    }
    // At the limit: slide a piece (or a via) sideways from where it is stopped to where it is
    // free, halve the way to where the answer turns, and try either side of that by a few
    // hundredths of a micrometre to a few micrometres.
    let deltas = [-5e-6, -1.5e-6, -3e-7, -5e-8, 5e-8, 3e-7, 1.5e-6, 5e-6];
    let mut found = 0;
    for _ in 0..samples * 4 {
        if found >= samples / 4 {
            break;
        }
        let net = nets[rng.below(nets.len())];
        let (a, c) = random_piece(&mut rng, &bx, &hot);
        let ang = rng.range(0.0, std::f64::consts::TAU);
        let n = Pt::new(ang.cos(), ang.sin());
        let far = rng.range(0.2, 2.0);
        if rng.f64() < 0.6 {
            let layer = rng.below(nl);
            let h = w.rules.width(net) / 2.0;
            let mut ok = |s: f64| {
                w.cast(a + n * s, c + n * s, h, layer, net, &mut hits);
                hits.free()
            };
            let (f0, f1) = (ok(0.0), ok(far));
            if f0 == f1 {
                continue;
            }
            let (mut lo, mut hi) = (0.0, far);
            for _ in 0..60 {
                let mid = (lo + hi) / 2.0;
                if ok(mid) == f0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            found += 1;
            for d in deltas {
                let s = (lo + hi) / 2.0 + d;
                try_track(&mut b, &w, base, a + n * s, c + n * s, layer, net, &mut hits, &mut tally);
            }
        } else {
            let mut ok = |s: f64| {
                w.via_cast(a + n * s, net, &mut hits);
                hits.free()
            };
            let (f0, f1) = (ok(0.0), ok(far));
            if f0 == f1 {
                continue;
            }
            let (mut lo, mut hi) = (0.0, far);
            for _ in 0..60 {
                let mid = (lo + hi) / 2.0;
                if ok(mid) == f0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            found += 1;
            for d in deltas {
                try_via(&mut b, &w, base, a + n * ((lo + hi) / 2.0 + d), net, &mut hits, &mut tally);
            }
        }
    }
    tally
}

#[test]
fn what_the_queries_let_through_the_check_finds_no_fault_in_and_what_they_stop_it_would() {
    let mut all = Tally::default();
    let mut boards: Vec<(String, Board, RouteParams, u64)> = Vec::new();
    let (t, tp) = torture();
    for seed in [1, 2, 3] {
        boards.push((format!("torture seed {seed}"), t.clone(), tp.clone(), seed));
    }
    for (layers, seed) in [(2, 1), (2, 5), (4, 2), (4, 7)] {
        let (b, p) = synth_board(layers, seed, 32);
        boards.push((format!("synth {layers} layers seed {seed}"), b, p, seed));
    }
    for (name, b, p, seed) in boards {
        let n = if name.starts_with("torture") { 700 } else { 300 };
        let tl = property(b, &p, seed, n);
        println!("{name}: {tl:?}");
        assert!(tl.blocked > tl.tracks / 10 && tl.blocked < tl.tracks + tl.vias, "{name}: both answers are met: {tl:?}");
        all.tracks += tl.tracks;
        all.vias += tl.vias;
        all.blocked += tl.blocked;
        all.band_blocked += tl.band_blocked;
        all.band_free += tl.band_free;
        all.stricter += tl.stricter;
    }
    println!("all: {all:?}");
    assert!(all.band_blocked + all.band_free > 50, "the limit is probed: {all:?}");
}

/// The torture board's own facts the queries must know: a through pad with a ring under the hole
/// clearance wants the hole clearance less its ring, a hole without copper the hole clearance
/// alone, `among` clearance between two nets of one class, and the class rules on layers and vias.
#[test]
fn the_world_knows_the_rules_of_the_torture_board() {
    let (b, p) = torture();
    let w = World::new(&b, &p);
    let id = |net: &str| b.net_id(net).unwrap();
    assert!((w.rules.pair(id("HV1"), id("HV2")) - 0.25).abs() < 1e-12);
    assert!((w.rules.pair(id("HV1"), id("A")) - 0.4).abs() < 1e-12);
    assert!((w.rules.pair(id("C"), id("A")) - 0.2).abs() < 1e-12);
    assert_eq!(w.rules.layers_of(id("E")), 0b10);
    assert!(w.rules.no_vias(id("D")) && !w.rules.no_vias(0));
    let mut hits = Hits::new();
    // A track of A on the front, past J1 pin 1 (ring 0.05, net B): needs 0.3 − 0.05 = 0.25 … and
    // against the hole without copper H1, 0.3.
    let j1 = Pt::new(8.0, 20.0);
    let at = |gap: f64, c: Pt, r: f64| Pt::new(c.x - 3.0, c.y + r + 0.1 + gap);
    w.cast(at(0.25, j1, 0.5), at(0.25, j1, 0.5) + Pt::new(6.0, 0.0), 0.1, 0, id("A"), &mut hits);
    assert!(hits.free(), "{:?}", hits.hard);
    w.cast(at(0.249, j1, 0.5), at(0.249, j1, 0.5) + Pt::new(6.0, 0.0), 0.1, 0, id("A"), &mut hits);
    // Pins 1 and 2 both, each with the narrow ring's need.
    assert_eq!(hits.hard.len(), 2, "{:?}", hits.hard);
    assert!(hits.hard.iter().all(|h| (h.need - 0.25).abs() < 1e-12 && h.why == Why::Clearance));
    assert!(hits.hard[0].t < hits.hard[1].t);
    let h1 = Pt::new(30.0, 22.0);
    w.cast(at(0.3, h1, 1.1), at(0.3, h1, 1.1) + Pt::new(6.0, 0.0), 0.1, 0, id("A"), &mut hits);
    assert!(hits.free(), "{:?}", hits.hard);
    w.cast(at(0.29, h1, 1.1), at(0.29, h1, 1.1) + Pt::new(6.0, 0.0), 0.1, 0, id("A"), &mut hits);
    assert!(hits.hard.len() == 1 && (hits.hard[0].need - 0.3).abs() < 1e-12, "{:?}", hits.hard);
    // E keeps to the back.
    w.cast(Pt::new(2.0, 28.0), Pt::new(4.0, 28.0), 0.1, 0, id("E"), &mut hits);
    assert!(hits.hard.len() == 1 && hits.hard[0].why == Why::Layer && hits.hard[0].item == NONE);
    w.cast(Pt::new(2.0, 28.0), Pt::new(4.0, 28.0), 0.1, 1, id("E"), &mut hits);
    assert!(hits.free());
    // D takes no vias; A does, in the open.
    w.via_cast(Pt::new(5.0, 27.0), id("D"), &mut hits);
    assert!(hits.hard.len() == 1 && hits.hard[0].why == Why::NoVias);
    w.via_cast(Pt::new(5.0, 27.0), id("A"), &mut hits);
    assert!(hits.free(), "{:?}", hits.hard);
    // A via of B at J1 pin 1, its own net, is still too near its hole.
    w.via_cast(j1 + Pt::new(0.0, 0.8), id("B"), &mut hits);
    assert!(hits.hard.iter().any(|h| h.why == Why::HoleToHole), "{:?}", hits.hard);
    // A via in a surface pad of its net: refused (L2), unless the pad is named for one.
    let pads = b.abs_pads();
    let pad_of = |r: &str, n: &str| pads.iter().find(|ap| b.parts[ap.part].refdes == r && b.parts[ap.part].pads[ap.pad].name == n).unwrap().shape.c;
    w.via_cast(pad_of("U1", "1"), id("A"), &mut hits);
    assert!(hits.hard.iter().any(|h| h.why == Why::ViaPad), "{:?}", hits.hard);
    w.via_cast(pad_of("U1", "3"), id("GND"), &mut hits);
    assert!(!hits.hard.iter().any(|h| h.why == Why::ViaPad), "U1.3 is named for a via: {:?}", hits.hard);
    // Keep-outs: the one for tracks and vias stops both, the one for vias lets a track through.
    w.cast(Pt::new(12.0, 14.0), Pt::new(18.0, 14.0), 0.1, 1, id("A"), &mut hits);
    assert!(hits.hard.iter().any(|h| h.why == Why::Keepout));
    w.cast(Pt::new(29.0, 14.5), Pt::new(36.0, 14.5), 0.1, 1, id("A"), &mut hits);
    assert!(hits.free(), "{:?}", hits.hard);
    w.via_cast(Pt::new(32.5, 14.5), id("A"), &mut hits);
    assert!(hits.hard.iter().any(|h| h.why == Why::Keepout));
    // The slanted edge.
    w.via_cast(Pt::new(39.0, 3.0), id("A"), &mut hits);
    assert!(hits.hard.iter().any(|h| h.why == Why::Edge));
    // Inside and out.
    assert!(w.inside(Pt::new(20.0, 15.0)) && !w.inside(Pt::new(39.5, 0.5)) && !w.inside(Pt::new(-1.0, 5.0)));
}

/// Blockers come in the order a piece meets them, and soft ones carry their connection; taking a
/// connection up takes its copper out of every answer.
#[test]
fn blockers_come_in_the_order_they_are_met_and_rip_takes_copper_away() {
    let (b, p) = synth_board(2, 1, 8);
    let mut w = World::new(&b, &p);
    let net = nets_of(&b)[0];
    let other = nets_of(&b)[1];
    let y = b.bbox().lo.y + 1.5;
    let x0 = b.bbox().lo.x + 1.0;
    // Three short crossing pieces of another net, laid for two connections.
    for (k, x) in [(7u32, x0 + 3.0), (8, x0 + 1.0), (7, x0 + 2.0)] {
        w.lay_track(Pt::new(x, y - 0.5), Pt::new(x, y + 0.5), 0.2, 1, other, k);
    }
    let mut hits = Hits::new();
    w.cast(Pt::new(x0, y), Pt::new(x0 + 4.0, y), 0.1, 1, net, &mut hits);
    let xs: Vec<f64> = hits.soft.iter().map(|h| h.t).collect();
    assert_eq!(hits.soft.len(), 3, "{:?}", hits);
    assert!(xs.windows(2).all(|p| p[0] < p[1]), "{xs:?}");
    assert_eq!(hits.soft.iter().map(|h| h.conn).collect::<Vec<_>>(), vec![8, 7, 7]);
    // A piece met at 1 mm from a start 4 mm long: first met where its copper first comes within
    // clearance, 1 − 0.1 − 0.1 − 0.2 = 0.6 mm in.
    assert!((hits.soft[0].t * 4.0 - 0.6).abs() < 1e-6, "{}", hits.soft[0].t * 4.0);
    assert_eq!(w.rip(7), 2);
    w.cast(Pt::new(x0, y), Pt::new(x0 + 4.0, y), 0.1, 1, net, &mut hits);
    assert_eq!(hits.soft.len(), 1);
    assert_eq!(w.rip(8), 1);
    w.cast(Pt::new(x0, y), Pt::new(x0 + 4.0, y), 0.1, 1, net, &mut hits);
    assert!(hits.free());
    assert_eq!(w.laid().0.len(), 0);
    // Copper of its own net is no obstacle to a track.
    w.lay_track(Pt::new(x0 + 2.0, y - 0.5), Pt::new(x0 + 2.0, y + 0.5), 0.2, 1, net, 9);
    w.cast(Pt::new(x0, y), Pt::new(x0 + 4.0, y), 0.1, 1, net, &mut hits);
    assert!(hits.free());
}

/// The closed forms against the check's search: a point's distance to a pad is the check's to the
/// bit, and a segment's is never above the golden-section search's and below it by no more than
/// that search's tolerance.
#[test]
fn closed_form_distances_agree_with_the_checks_search() {
    let mut rng = Rng::new(42);
    let mut worst: f64 = 0.0;
    for i in 0..20_000 {
        let hx = rng.range(0.05, 1.5);
        let hy = rng.range(0.05, 1.5);
        let r = match i % 4 {
            0 => 0.0,
            1 => hx.min(hy),
            _ => rng.range(0.0, hx.min(hy)),
        };
        let rot = match i % 5 {
            0 => 0.0,
            1 => 90.0,
            2 => 30.0,
            3 => 45.0,
            _ => rng.range(-180.0, 180.0),
        };
        let shape = RBox { c: Pt::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)), hx, hy, r, rot };
        let (rect, rad) = Rect::of(&shape);
        let p = Pt::new(rng.range(-3.0, 3.0), rng.range(-3.0, 3.0));
        assert_eq!(sd_pt_rect(p, &rect) - rad, shape.sdf(p), "{shape:?} {p:?}");
        let ang = rng.range(0.0, std::f64::consts::TAU);
        let q = p + Pt::new(ang.cos(), ang.sin()) * rng.range(0.0, 5.0);
        let ours = sd_seg_rect(p, q, &rect).0 - rad;
        let search = shape.dist_seg(p, q);
        assert!(ours <= search + 1e-12, "the closed form above the search: {ours} > {search} for {shape:?} {p:?} {q:?}");
        let tol = 1e-9 + 1e-8 * p.dist(q);
        assert!(search - ours <= tol, "{ours} against {search} for {shape:?} {p:?} {q:?}");
        worst = worst.max(search - ours);
    }
    println!("closed form below the search by at most {worst:e} mm");
}

/// Hole-to-hole, which the check does not count: two vias at the limit and just inside it.
#[test]
fn hole_to_hole_faults_are_counted_as_kicad_counts_them() {
    let (mut b, _) = torture();
    let base = hole_to_hole_faults(&b).len();
    let at = Pt::new(20.0, 27.0);
    let need = b.rules.hole_to_hole + 0.3;
    b.vias.push(Via { pos: at, dia: 0.6, drill: 0.3, net: 1, span: None, locked: false });
    b.vias.push(Via { pos: at + Pt::new(need, 0.0), dia: 0.6, drill: 0.3, net: 1, span: None, locked: false });
    assert_eq!(hole_to_hole_faults(&b).len(), base, "at the limit");
    b.vias.last_mut().unwrap().pos = at + Pt::new(need - 2e-6, 0.0);
    let f = hole_to_hole_faults(&b);
    assert_eq!(f.len(), base + 1, "{f:?}");
    assert!(f.iter().any(|v| v.kind == "hole_to_hole" && v.nets == (1, 1)));
}

/// How fast the queries are on a board of a real one's density (printed, not held to a figure).
#[test]
fn the_queries_are_quick_enough_to_search_with() {
    let (mut b, p) = synth_board(4, 11, 80);
    let mut rng = Rng::new(9);
    let mut w = World::new(&b, &p);
    lay_some(&mut b, &mut w, &mut rng, 3000, 1);
    let nets = nets_of(&b);
    let bx = b.bbox();
    let pieces: Vec<(Pt, Pt, usize, usize)> = (0..200_000)
        .map(|_| {
            let a = Pt::new(rng.range(bx.lo.x, bx.hi.x), rng.range(bx.lo.y, bx.hi.y));
            let ang = rng.range(0.0, std::f64::consts::TAU);
            (a, a + Pt::new(ang.cos(), ang.sin()) * rng.range(0.2, 3.0), rng.below(4), nets[rng.below(nets.len())])
        })
        .collect();
    let mut hits = Hits::new();
    let t0 = std::time::Instant::now();
    let mut free = 0;
    for &(a, c, l, n) in &pieces {
        w.cast(a, c, 0.1, l, n, &mut hits);
        free += hits.free() as usize;
    }
    let casts = pieces.len() as f64 / t0.elapsed().as_secs_f64();
    let t0 = std::time::Instant::now();
    let mut vfree = 0;
    for &(a, _, _, n) in pieces.iter().take(50_000) {
        w.via_cast(a, n, &mut hits);
        vfree += hits.free() as usize;
    }
    let vcasts = 50_000.0 / t0.elapsed().as_secs_f64();
    let items = w.items().iter().filter(|i| i.alive).count();
    let kinds = w.items().iter().filter(|i| matches!(i.kind, Kind::Pad { .. })).count();
    println!("{items} items ({kinds} pads, {} laid tracks) on {:.0}×{:.0} mm, 4 layers: {casts:.0} casts/s ({free} free), {vcasts:.0} via casts/s ({vfree} free)", w.laid().0.len(), bx.w(), bx.h());
    assert!(free > 0 && vfree > 0 && ACCEPT < 1e-6);
}

/// A round cut-out reads as 48 chords, each up to 2.6 µm inside the circle of 1.2 mm; KiCad judges
/// the circle (M1). A via is let stand at the edge clearance from the circle, not from the chord.
#[test]
fn a_round_cut_out_is_kept_clear_of_as_kicad_measures_it() {
    let (b, p) = torture();
    let w = World::new(&b, &p);
    let (c, r) = (Pt::new(36.5, 26.5), 1.2);
    // The chord whose middle is furthest inside the circle, seen from outside.
    let (mid, sag) = b.edges.iter().map(|e| (e.0 + e.1) * 0.5).filter(|m| m.dist(c) < r).map(|m| (m, r - m.dist(c))).fold((c, 0.0), |x, y| if y.1 > x.1 { y } else { x });
    assert!(sag > 2.0e-3 * r && sag < 2.2e-3 * r, "{sag}");
    let u = (mid - c) * (1.0 / mid.dist(c));
    let a = b.net_id("A").unwrap();
    let (dia, _) = w.rules.via(a);
    let mut hits = Hits::new();
    let at = |d: f64| c + u * (r + b.rules.edge_clearance + dia / 2.0 + d);
    w.via_cast(at(1e-6), a, &mut hits);
    assert!(hits.free(), "{:?}", hits.hard);
    // Half a micrometre too near the circle: the chord alone would let it stand, KiCad would not.
    w.via_cast(at(-5e-7), a, &mut hits);
    assert!(hits.hard.len() == 1 && hits.hard[0].why == Why::Edge, "{:?}", hits.hard);
    assert!(c.dist(at(-5e-7)) - dia / 2.0 - r < b.rules.edge_clearance && mid.dist(at(-5e-7)) - dia / 2.0 > b.rules.edge_clearance);
}

/// A track keeps clear of a keep-out to the nanometre, as KiCad holds it (M1: it faults 10 nm in).
#[test]
fn a_track_may_touch_a_keep_out_but_not_reach_into_it() {
    let (b, p) = torture();
    let w = World::new(&b, &p);
    let a = b.net_id("A").unwrap();
    let mut hits = Hits::new();
    // The keep-out for vias only lets tracks through; the one for both has a side from (13, 12) to
    // (13.5, 15): a vertical track left of x = 13 with its copper at d from the line x = 13 at y 12.
    let h = 0.1;
    for (d, free) in [(2e-5, true), (5e-6, false), (-1e-8, false)] {
        let x = 13.0 - h - d;
        w.cast(Pt::new(x, 10.0), Pt::new(x, 12.0), h, 0, a, &mut hits);
        assert_eq!(hits.free(), free, "{d}: {:?}", hits.hard);
    }
}

// ---------------------------------------------------------------------------------------------
// Hulls and via sites (step 2 of PCB-62): every corner the search may turn at is legal against
// what it goes round, and every via site is legal and inside the board.

use pcbcraft::free::hull::{chain_hull, core_hull, Hulls};
use pcbcraft::free::sites::{sites_near, via_ray, SitePool};
use pcbcraft::free::world::Core;

/// Whether a cast left item `id` out of its answer.
fn clear_of(hits: &Hits, id: u32) -> bool {
    !hits.hard.iter().chain(&hits.soft).any(|h| h.item == id)
}

#[test]
fn hull_corners_are_legal_against_what_they_go_round() {
    let (b, p) = torture();
    let w = World::new(&b, &p);
    let mut hits = Hits::new();
    let mut tried = 0;
    for name in ["A", "HV1", "C", "E"] {
        let net = b.net_id(name).unwrap();
        let h = w.rules.width(net) / 2.0;
        let layers = w.routable() & w.rules.layers_of(net);
        for id in 0..w.items().len() as u32 {
            let x = w.item(id);
            let Some(pts) = Hulls::item_hull(&w, id, net, h) else { continue };
            let Some(layer) = (0..w.layers()).find(|l| x.layers & layers & (1 << l) != 0) else { continue };
            let n = pts.len();
            for i in 0..n {
                // A corner, and for a convex hull the edge to the next: legal against the item.
                w.cast(pts[i], pts[i], h, layer, net, &mut hits);
                assert!(clear_of(&hits, id), "{name}: corner {:?} of item {id} {:?}: {:?}", pts[i], x.kind, hits.hard);
                if !matches!(x.core, Core::Poly(_)) {
                    w.cast(pts[i], pts[(i + 1) % n], h, layer, net, &mut hits);
                    assert!(clear_of(&hits, id), "{name}: edge {:?}–{:?} of item {id} {:?}", pts[i], pts[(i + 1) % n], x.kind);
                }
                tried += 1;
            }
        }
    }
    assert!(tried > 1000, "{tried}");
    // Point cores get 16 sides, boxes 8, all on the lattice.
    let pts = core_hull(&Core::Pt(Pt::new(1.0, 1.0)), 0.5);
    assert_eq!(pts.len(), 16);
    assert!(pts.iter().all(|q| snap_pt(*q) == *q && q.dist(Pt::new(1.0, 1.0)) >= 0.5));
}

#[test]
fn a_chain_gets_one_hull_whose_corners_are_legal_against_all_its_pieces() {
    let (b, p) = torture();
    let mut w = World::new(&b, &p);
    let (net, other) = (b.net_id("A").unwrap(), b.net_id("B").unwrap());
    // A zigzag of B's copper, turning by 30° to 135° at its joints.
    let pts = [Pt::new(20.0, 26.0), Pt::new(23.0, 26.0), Pt::new(25.0, 27.2), Pt::new(26.0, 25.0), Pt::new(29.0, 25.5), Pt::new(29.0, 28.0)];
    let ids: Vec<u32> = pts.windows(2).map(|s| w.lay_track(s[0], s[1], 0.2, 0, other, 7)).collect();
    let mut hulls = Hulls::new(&w, 0.6);
    hulls.add_laid(&w, &ids);
    let c = hulls.chain_of(ids[0]).expect("the pieces are one chain");
    assert!(ids.iter().all(|&i| hulls.chain_of(i) == Some(c)));
    let h = w.rules.width(net) / 2.0;
    let corners = hulls.chain_hull_for(&w, c, net, h).unwrap().to_vec();
    assert!(corners.len() >= 8);
    let mut hits = Hits::new();
    for q in &corners {
        w.cast(*q, *q, h, 0, net, &mut hits);
        assert!(ids.iter().all(|&i| clear_of(&hits, i)), "corner {q:?}: {:?}", hits.soft);
    }
    // A keep-out's outline is one closed chain: concave corners dropped, convex ones chamfered.
    let sq = [Pt::new(0.0, 0.0), Pt::new(4.0, 0.0), Pt::new(4.0, 4.0), Pt::new(2.0, 2.0), Pt::new(0.0, 4.0)];
    let hull = chain_hull(&sq, true, 0.3);
    assert!(hull.iter().all(|q| pcbcraft::geom::poly_sdf(*q, &sq) >= 0.3), "{hull:?}");
    assert!(!hull.iter().any(|q| q.dist(Pt::new(2.0, 2.0)) < 1.0), "the concave corner has none");
}

/// A row of fine-pitch pads is gone round as one cluster, and its corners are legal against all.
#[test]
fn a_fine_pitch_row_is_one_cluster_with_legal_corners() {
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B") (net 3 "C") (net 4 "D") (net 5 "E") (net 6 "F")
  (gr_rect (start 0 0) (end 20 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "q" (layer "F.Cu") (at 10 10) (property "Reference" "U1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at -1.25 0) (size 0.25 1.2) (layers "F.Cu") (net 1 "A"))
    (pad "2" smd rect (at -0.75 0) (size 0.25 1.2) (layers "F.Cu") (net 2 "B"))
    (pad "3" smd rect (at -0.25 0) (size 0.25 1.2) (layers "F.Cu") (net 3 "C"))
    (pad "4" smd rect (at 0.25 0) (size 0.25 1.2) (layers "F.Cu") (net 4 "D"))
    (pad "5" smd rect (at 0.75 0) (size 0.25 1.2) (layers "F.Cu") (net 5 "E"))
    (pad "6" smd rect (at 1.25 0) (size 0.25 1.2) (layers "F.Cu") (net 6 "F")))
)"#;
    let (b, _) = kicad::parse(text).unwrap();
    let p = RouteParams { router: RouterKind::Free, ..RouteParams::default() };
    let w = World::new(&b, &p);
    let mut hulls = Hulls::new(&w, b.rules.track_width + 2.0 * b.rules.clearance);
    let c = hulls.cluster_of(0, 0).expect("the row is a cluster");
    assert!((0..6).all(|i| hulls.cluster_of(i, 0) == Some(c)));
    let net = b.net_id("C").unwrap();
    let h = w.rules.width(net) / 2.0;
    let corners = hulls.cluster_hull_for(&w, c, net, h).to_vec();
    let mut hits = Hits::new();
    for q in &corners {
        w.cast(*q, *q, h, 0, net, &mut hits);
        assert!(hits.free(), "corner {q:?}: {:?}", hits.hard);
    }
    // From below, the row is gone round at its ends, not between its pins.
    let turns = hulls.turns(&w, 3, 0, net, h, Pt::new(10.0, 14.0), Pt::new(10.0, 6.0));
    assert_eq!(turns.len(), 2);
    assert!(turns.iter().all(|t| (t.x - 10.0).abs() > 1.3), "{turns:?}");
}

#[test]
fn via_sites_are_legal_and_inside_the_board() {
    let mut boards = vec![torture()];
    boards.push(synth_board(4, 2, 40));
    boards.push(synth_board(2, 5, 40));
    let mut rng = Rng::new(77);
    let (mut found, mut on_rays) = (0, 0);
    for (b, p) in boards {
        let w = World::new(&b, &p);
        let nets: Vec<usize> = nets_of(&b).into_iter().filter(|&n| !w.rules.no_vias(n)).collect();
        let bx = b.bbox();
        let hot = hot_spots(&b);
        let mut hits = Hits::new();
        let mut near = Vec::new();
        for _ in 0..400 {
            let net = nets[rng.below(nets.len())];
            let (a, c) = random_piece(&mut rng, &bx, &hot);
            let mut casts = 0;
            for s in sites_near(&w, a, net, 24, 3, &mut hits, &mut casts) {
                w.via_cast(s, net, &mut hits);
                assert!(hits.free() && w.inside(s), "site {s:?} for {}: {:?}", b.net_name(net), hits.hard);
                assert_eq!(snap_pt(s), s);
                found += 1;
            }
            assert!(casts <= 24);
            // Anywhere on a free stretch of a ray a via passes, but for the lattice.
            let ray = via_ray(&w, a, c, a.dist(c).max(0.5), net, &mut near);
            for &(t0, t1) in &ray.free {
                for k in 1..4 {
                    let q = ray.at(t0 + (t1 - t0) * k as f64 / 4.0);
                    w.via_cast(q, net, &mut hits);
                    assert!(hits.free() && w.inside(q), "{q:?} on a free stretch {t0}..{t1} of {a:?}→{c:?} for {}: {:?}", b.net_name(net), hits.hard);
                    on_rays += 1;
                }
            }
        }
    }
    println!("{found} sites, {on_rays} points on free stretches");
    assert!(found > 300 && on_rays > 300);
    // The pool gives back a site within 0.1 mm, and those ahead of a node.
    let mut pool = SitePool::default();
    pool.add(Pt::new(1.0, 1.0));
    pool.add(Pt::new(1.05, 1.0));
    assert_eq!(pool.count, 1);
    assert_eq!(pool.find(Pt::new(1.06, 1.02)), Some(Pt::new(1.0, 1.0)));
    pool.add(Pt::new(3.0, 1.0));
    assert_eq!(pool.ahead(Pt::new(2.0, 1.0), Pt::new(9.0, 1.0), 3, 3.0), vec![Pt::new(3.0, 1.0)]);
}

// ---------------------------------------------------------------------------------------------
// The search and one pass (step 3 of PCB-62): small boards with one thing each to show, made-up
// boards as a whole.

/// A board of the given copper and footprints, 30 by 20 mm, two layers unless four are asked.
fn little(layers: usize, body: &str) -> Board {
    let ls = if layers == 4 { r#"(0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal)"# } else { r#"(0 "F.Cu" signal) (2 "B.Cu" signal)"# };
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers {ls} (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "B") (net 3 "GND")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
{body}
)"#
    );
    kicad::parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}")).0
}

/// A one-pad footprint.
fn pad(rf: &str, x: f64, y: f64, net: usize, name: &str, size: (f64, f64), layer: &str) -> String {
    format!(r#"  (footprint "p" (layer "{layer}") (at {x} {y}) (property "Reference" "{rf}" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size {} {}) (layers "{layer}") (net {net} "{name}")))
"#, size.0, size.1)
}

/// Route with FLUVA; the faults it answers for, which must be none.
fn free_route(b: &mut Board, p: &RouteParams) -> Router {
    let r = route::route(b, p, &mut |_, _| true);
    let (f, h2h) = faults(b);
    assert_eq!((f, h2h), (0, 0), "faults: {:?}", drc::check(b).violations);
    let rep = drc::check(b);
    let near: Vec<_> = rep.corners.iter().filter(|c| c.acute).flat_map(|c| b.tracks.iter().filter(move |t| t.net == c.net && t.layer == c.layer && (t.a.dist(c.at) < 1e-3 || t.b.dist(c.at) < 1e-3)).map(|t| (t.a, t.b))).collect();
    assert_eq!(rep.acute_corners, 0, "{:?}", near);
    r
}

fn free_params() -> RouteParams {
    RouteParams { router: RouterKind::Free, ..RouteParams::default() }
}

#[test]
fn a_straight_link_is_one_straight_piece() {
    let mut b = little(2, &(pad("P1", 5.0, 10.0, 1, "A", (1.0, 1.0), "F.Cu") + &pad("P2", 25.0, 10.0, 1, "A", (1.0, 1.0), "F.Cu")));
    let r = free_route(&mut b, &free_params());
    assert!(r.failed().is_empty());
    assert_eq!((b.tracks.len(), b.vias.len()), (1, 0), "{:?}", b.tracks);
    assert!((b.track_length() - 20.0).abs() < 1e-9);
}

/// Tracks of a class kept to the front go round a pad of another net in their way.
fn one_layer(b: &mut Board) {
    b.classes = vec![NetClass { name: "Front".into(), clearance: 0.2, track_width: 0.2, via_dia: 0.6, via_drill: 0.3 }];
    b.class_layers = vec![("Front".into(), vec!["F.Cu".into()])];
    b.net_class = vec![0, 1, 0, 0];
}

#[test]
fn a_link_goes_round_a_pad_in_its_way() {
    let body = pad("P1", 5.0, 10.0, 1, "A", (1.0, 1.0), "F.Cu") + &pad("P2", 25.0, 10.0, 1, "A", (1.0, 1.0), "F.Cu") + &pad("X1", 15.0, 10.0, 2, "B", (2.0, 6.0), "F.Cu");
    let mut b = little(2, &body);
    one_layer(&mut b);
    let r = free_route(&mut b, &free_params());
    assert!(r.failed().is_empty());
    assert!(b.vias.is_empty() && b.tracks.len() >= 3, "{:?}", b.tracks);
    assert!(b.track_length() > 20.5 && b.track_length() < 24.0, "{}", b.track_length());
}

/// A channel between two walls of another net's copper, as wide as asked: the way from the lower
/// left to the upper right must turn inside it, at corners of both walls' hulls.
fn channel(width: f64) -> (Board, Router) {
    let (top, bottom) = (10.0 + width / 2.0, 10.0 - width / 2.0);
    let wall = |rf: &str, y0: f64, y1: f64| format!(r#"  (footprint "w" (layer "F.Cu") (at 15 {}) (property "Reference" "{rf}" (at 0 0) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 14 {}) (layers "F.Cu")))
"#, (y0 + y1) / 2.0, y1 - y0);
    let body = pad("P1", 3.0, 4.0, 1, "A", (1.0, 1.0), "F.Cu") + &pad("P2", 27.0, 16.0, 1, "A", (1.0, 1.0), "F.Cu") + &wall("W1", -1.0, bottom) + &wall("W2", top, 21.0);
    let mut b = little(2, &body);
    one_layer(&mut b);
    let r = free_route(&mut b, &free_params());
    (b, r)
}

#[test]
fn a_channel_a_little_wider_than_track_and_clearances_passes_and_a_narrower_one_does_not() {
    use pcbcraft::free::world::HUG;
    let fit = 0.2 + 2.0 * 0.2;
    let (b, r) = channel(fit + 3.5 * HUG);
    assert!(r.failed().is_empty(), "{:?}", r.failed());
    // The way goes through the channel.
    assert!(b.tracks.iter().any(|t| t.a.y.max(t.b.y) < 10.5 && t.a.y.min(t.b.y) > 9.5 && t.a.dist(t.b) > 5.0), "{:?}", b.tracks);
    // 2.5 HUG narrower than the hulls' own limit (w + 2·need + HUG), and so narrower than the
    // track and its two clearances: open, with a reason.
    let (_, r) = channel(fit + HUG - 2.5 * HUG);
    assert_eq!(r.failed().len(), 1);
    let why = r.why_open(1).unwrap_or("");
    assert!(why.contains("walled") || why.contains("casts"), "{why}");
}

#[test]
fn a_crossing_takes_two_vias_on_two_layers() {
    // B's pads joined on the front by a locked track right across A's way.
    let body = pad("P1", 5.0, 10.0, 1, "A", (1.0, 1.0), "F.Cu")
        + &pad("P2", 25.0, 10.0, 1, "A", (1.0, 1.0), "F.Cu")
        + &pad("Q1", 15.0, 1.0, 2, "B", (1.0, 1.0), "F.Cu")
        + &pad("Q2", 15.0, 19.0, 2, "B", (1.0, 1.0), "F.Cu")
        + r#"  (segment (start 15 1) (end 15 19) (width 0.2) (layer "F.Cu") (net 2) (locked yes))
"#;
    let mut b = little(2, &body);
    let r = free_route(&mut b, &free_params());
    assert!(r.failed().is_empty(), "{:?}", r.failed());
    assert_eq!(b.vias.len(), 2, "{:?}", b.vias);
    assert!(b.tracks.iter().any(|t| t.layer == 1 && t.net == 1));
    assert!(drc::dangling(&b).is_empty() && drc::dangling_vias(&b).is_empty());
}

#[test]
fn a_third_pad_joins_its_nets_track_in_the_middle_without_splitting_it() {
    let body = pad("P1", 5.0, 10.0, 1, "A", (1.0, 1.0), "F.Cu")
        + &pad("P2", 25.0, 10.0, 1, "A", (1.0, 1.0), "F.Cu")
        + &pad("P3", 15.0, 16.0, 1, "A", (1.0, 1.0), "F.Cu")
        + r#"  (segment (start 5 10) (end 25 10) (width 0.2) (layer "F.Cu") (net 1) (locked yes))
"#;
    let mut b = little(2, &body);
    let r = free_route(&mut b, &free_params());
    assert!(r.failed().is_empty());
    assert!(b.tracks.iter().any(|t| t.a == Pt::new(5.0, 10.0) && t.b == Pt::new(25.0, 10.0)), "the trunk stays whole");
    assert!(b.vias.is_empty());
    assert!(b.track_length() < 20.0 + 6.5, "joined at the middle: {}", b.track_length());
    assert!(drc::dangling(&b).is_empty());
    assert_eq!(drc::check(&b).right_corners + drc::check(&b).acute_corners, 0);
}

#[test]
fn a_pad_of_a_plane_net_gets_its_via_to_the_plane() {
    let zone = r#"  (zone (net 3) (net_name "GND") (layer "In1.Cu") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
    (fill (thermal_gap 0.3) (thermal_bridge_width 0.3)) (polygon (pts (xy 0.5 0.5) (xy 29.5 0.5) (xy 29.5 19.5) (xy 0.5 19.5))))
"#;
    let body = pad("G1", 8.0, 10.0, 3, "GND", (1.0, 0.6), "F.Cu") + &pad("G2", 22.0, 10.0, 3, "GND", (1.0, 0.6), "F.Cu") + zone;
    let mut b = little(4, &body);
    let p = free_params();
    assert_eq!(route::nets_to_route(&b, &p), vec![(3, true)], "GND is carried by the plane");
    let r = free_route(&mut b, &p);
    assert!(r.failed().is_empty());
    assert_eq!(b.vias.len(), 2, "{:?}", b.vias);
    let keepouts = b.abs_keepouts();
    assert!(b.vias.iter().all(|v| b.zone_at(v.pos, 1, &keepouts).is_some()));
    assert_eq!(drc::check(&b).missing_links(), 0);
    assert!(drc::dangling(&b).is_empty() && drc::dangling_vias(&b).is_empty());
}

#[test]
fn the_same_board_and_parameters_give_the_same_board() {
    let (b0, p) = synth_board(2, 3, 40);
    let text = |b: &Board| {
        let (_, doc) = kicad::parse(&synth::board(&SynthParams { parts: 40, seed: 3, layers: 2, placed: true, ..Default::default() })).unwrap();
        kicad::to_string(b, &doc, &kicad::SaveOptions::default())
    };
    let mut b1 = b0.clone();
    route::route(&mut b1, &p, &mut |_, _| true);
    let mut b2 = b0.clone();
    route::route(&mut b2, &p, &mut |_, _| true);
    assert!(!b1.tracks.is_empty());
    assert_eq!(text(&b1), text(&b2));
}

#[test]
fn made_up_boards_route_without_a_fault_and_tell_what_is_open_as_the_check_counts_it() {
    for (layers, parts, seed) in [(2, 40, 1), (4, 40, 2), (2, 80, 3), (4, 80, 4)] {
        let src = synth::board(&SynthParams { parts, seed, layers, placed: true, ..Default::default() });
        let (mut b, doc) = kicad::parse(&src).unwrap();
        let before = drc::check(&b).missing_links();
        let p = free_params();
        let t0 = std::time::Instant::now();
        let r = free_route(&mut b, &p);
        let rep = drc::check(&b);
        println!("synth {parts} parts {layers} layers: open {} of {before}, {} tracks, {} vias, {:.1} mm, {:.2} s", rep.missing_links(), b.tracks.len(), b.vias.len(), b.track_length(), t0.elapsed().as_secs_f64());
        // What the router says is open is what the check says.
        let mut said = r.failed();
        said.sort_unstable();
        assert_eq!(said, open_links(&b));
        assert!(rep.missing_links() * 4 < before, "{parts}/{layers}: open {} of {before}", rep.missing_links());
        assert!(drc::dangling(&b).is_empty(), "{:?}", drc::dangling(&b));
        // Written and read back, the same.
        let text = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
        let (back, _) = kicad::parse(&text).unwrap();
        assert_eq!((back.tracks.len(), back.vias.len()), (b.tracks.len(), b.vias.len()));
        let rb = drc::check(&back);
        assert_eq!((rb.missing_links(), rb.count("clearance"), rb.acute_corners), (rep.missing_links(), 0, 0));
        assert_eq!(hole_to_hole_faults(&back).len(), 0);
    }
}

// ---------------------------------------------------------------------------------------------
// The control (step 4 of PCB-62): passes, eviction as transactions, the polish sweep.

/// A footprint of one pad of no net: a wall.
fn wall(rf: &str, x: f64, y: f64, w: f64, h: f64) -> String {
    format!(r#"  (footprint "w" (layer "F.Cu") (at {x} {y}) (property "Reference" "{rf}" (at 0 0) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size {w} {h}) (layers "F.Cu")))
"#)
}

/// Route with FLUVA as `route::route` would, with its profile.
fn free_profiled(b: &mut Board, p: &RouteParams) -> (Router, pcbcraft::free::Profile) {
    let (r, prof) = pcbcraft::free::route_profiled(b, p, &pcbcraft::free::FreeOpts::of(p), &mut |_, _| true);
    let (f, h2h) = faults(b);
    assert_eq!((f, h2h), (0, 0), "faults: {:?}", drc::check(b).violations);
    assert_eq!(drc::check(b).acute_corners, 0);
    (r, prof)
}

/// Nets kept to the front by a class.
fn front_only(b: &mut Board, nets: &[usize]) {
    b.classes = vec![NetClass { name: "Front".into(), clearance: 0.2, track_width: 0.2, via_dia: 0.6, via_drill: 0.3 }];
    b.class_layers = vec![("Front".into(), vec!["F.Cu".into()])];
    b.net_class = (0..b.nets.len()).map(|n| if nets.contains(&n) { 1 } else { 0 }).collect();
}

#[test]
fn three_nets_in_a_channel_for_two_end_with_one_open_and_a_reason() {
    // Walls of no net across the board, a channel between them as wide as two tracks and three
    // clearances; three nets kept to the front must all go through it.
    let fit = 2.0 * 0.2 + 3.0 * 0.2 + 0.02;
    let (lo, hi) = (10.0 - fit / 2.0, 10.0 + fit / 2.0);
    let body = pad("P1", 3.0, 6.0, 1, "A", (1.0, 1.0), "F.Cu")
        + &pad("P2", 27.0, 6.0, 1, "A", (1.0, 1.0), "F.Cu")
        + &pad("Q1", 3.0, 10.0, 2, "B", (1.0, 1.0), "F.Cu")
        + &pad("Q2", 27.0, 10.0, 2, "B", (1.0, 1.0), "F.Cu")
        + &pad("G1", 3.0, 14.0, 3, "GND", (1.0, 1.0), "F.Cu")
        + &pad("G2", 27.0, 14.0, 3, "GND", (1.0, 1.0), "F.Cu")
        + &wall("W1", 15.0, (lo - 1.0) / 2.0, 14.0, lo + 1.0)
        + &wall("W2", 15.0, (hi + 21.0) / 2.0, 14.0, 21.0 - hi);
    let mut b = little(2, &body);
    front_only(&mut b, &[1, 2, 3]);
    let (r, prof) = free_profiled(&mut b, &free_params());
    let failed = r.failed();
    assert_eq!(failed.iter().map(|f| f.1).sum::<usize>(), 1, "{failed:?}");
    let why = r.why_open(failed[0].0).unwrap_or("");
    assert!(!why.is_empty(), "the open link says why");
    assert_eq!(failed, open_links(&b));
    // It ends: a few passes, and what it tried to move it put back.
    assert!(prof.passes <= pcbcraft::free::PASSES, "{prof:?}");
    println!("{failed:?}: {why}; {prof:?}");
}

#[test]
fn a_net_in_the_way_gives_way_and_goes_round_another_way() {
    // A wall on the front with a gap for one track. A (both layers) and B (the front only) both
    // cross it there; A is the shorter and goes first. B can only go through the gap: A must go
    // round on the back.
    let body = pad("P1", 10.0, 7.0, 1, "A", (1.0, 1.0), "F.Cu")
        + &pad("P2", 20.0, 13.0, 1, "A", (1.0, 1.0), "F.Cu")
        + &pad("Q1", 5.0, 13.0, 2, "B", (1.0, 1.0), "F.Cu")
        + &pad("Q2", 25.0, 7.0, 2, "B", (1.0, 1.0), "F.Cu")
        + &wall("W1", 15.0, (9.69 - 1.0) / 2.0, 1.0, 9.69 + 1.0)
        + &wall("W2", 15.0, (10.31 + 21.0) / 2.0, 1.0, 21.0 - 10.31);
    let mut b = little(2, &body);
    front_only(&mut b, &[2]);
    let (r, prof) = free_profiled(&mut b, &free_params());
    assert!(r.failed().is_empty(), "{:?}: {:?}", r.failed(), r.why_open(2));
    assert!(b.tracks.iter().filter(|t| t.net == 2).all(|t| t.layer == 0));
    assert!(b.tracks.iter().any(|t| t.net == 2 && t.a.x.min(t.b.x) < 15.0 && t.a.x.max(t.b.x) > 15.0), "B goes through the gap");
    assert!(b.vias.iter().filter(|v| v.net == 1).count() >= 2, "A goes round on the back: {:?}", b.vias);
    assert!(prof.evictions >= 1 && prof.transactions >= 1, "{prof:?}");
    assert!(drc::dangling(&b).is_empty() && drc::dangling_vias(&b).is_empty());
}

#[test]
fn taking_up_a_trunk_takes_up_what_hangs_on_it_and_leaves_nothing_dangling() {
    // A: a trunk between two pads along y = 10, and a third pad that joins the trunk in its
    // middle (it is joined last, and the trunk is nearer than either pad). Walls of no net on the
    // front from the trunk's pads to the edges. B, kept to the front, must cross the trunk.
    let body = pad("P2", 11.0, 10.0, 1, "A", (1.0, 1.0), "F.Cu")
        + &pad("P5", 19.0, 10.0, 1, "A", (1.0, 1.0), "F.Cu")
        + &pad("P3", 15.0, 19.0, 1, "A", (1.0, 1.0), "F.Cu")
        + &pad("Q1", 13.0, 2.0, 2, "B", (1.0, 1.0), "F.Cu")
        + &pad("Q2", 13.0, 17.0, 2, "B", (1.0, 1.0), "F.Cu")
        + &wall("W1", 4.65, 10.0, 11.3, 1.0)
        + &wall("W2", 25.35, 10.0, 11.3, 1.0);
    let mut bare = little(2, &body);
    front_only(&mut bare, &[2]);
    // Without eviction: the trunk, the branch onto its middle, and B open.
    let mut first = bare.clone();
    let once = pcbcraft::free::FreeOpts { evict: false, polish: false, ..pcbcraft::free::FreeOpts::of(&free_params()) };
    let r = pcbcraft::free::route_with(&mut first, &free_params(), &once, &mut |_, _| true);
    assert_eq!(r.failed(), vec![(2, 1)], "{:?}", first.tracks);
    assert!(first.tracks.iter().any(|t| t.net == 1 && t.a.y.max(t.b.y) > 18.0 && (t.a.y - 10.0).abs().min((t.b.y - 10.0).abs()) < 0.2 && t.a.x.min(t.b.x) > 12.0), "the branch ends on the trunk: {:?}", first.tracks);
    let mut b = bare.clone();
    let (r, prof) = free_profiled(&mut b, &free_params());
    assert!(r.failed().is_empty(), "{:?}", r.failed());
    assert!(prof.evictions >= 2, "the trunk and what hangs on it: {prof:?}");
    assert!(drc::dangling(&b).is_empty(), "{:?}", drc::dangling(&b));
    assert!(drc::dangling_vias(&b).is_empty(), "{:?}", drc::dangling_vias(&b));
    assert_eq!(drc::check(&b).missing_links(), 0);
}

#[test]
fn what_the_router_says_is_open_is_what_the_check_counts_after_every_pass() {
    for (layers, parts, seed) in [(2, 40, 1), (4, 40, 2)] {
        let (bare, p) = synth_board(layers, seed, parts);
        let mut b = bare.clone();
        let mut heard = 0;
        route::route(&mut b, &p, &mut |r, st| {
            if st.stage == "negotiate" || st.stage == "optimize" {
                let (t, v) = r.emit();
                let mut c = bare.clone();
                route::lay(&mut c, &p, t, v);
                assert_eq!(drc::check(&c).missing_links(), st.missing, "{} {}", st.stage, st.iter);
                heard += 1;
            }
            true
        });
        assert!(heard >= 2);
    }
}

#[test]
fn routing_a_net_again_leaves_the_kept_copper_of_the_others_as_it_was_to_the_bit() {
    let (mut board, p) = synth_board(2, 6, 32);
    route::route(&mut board, &p, &mut |_, _| true);
    let net = board.tracks.iter().map(|t| t.net).max_by_key(|&n| board.tracks.iter().filter(|t| t.net == n).count()).unwrap();
    board.tracks.retain(|t| t.net != net);
    board.vias.retain(|v| v.net != net);
    let others = |b: &Board| (b.tracks.iter().filter(|t| t.net != net).map(|t| format!("{t:?}")).collect::<Vec<_>>(), b.vias.iter().filter(|v| v.net != net).map(|v| format!("{v:?}")).collect::<Vec<_>>());
    let before = others(&board);
    let (nets, _) = pcbcraft::rework::complete(&mut board, &p, &mut |_, _| true);
    assert!(nets.contains(&net));
    assert_eq!(others(&board), before);
}

/// Measurement 3 of PCB-62 (not run by default; `PCBCRAFT_M3_BOARD=<board.kicad_pcb>` with its
/// project beside it): on a board routed by other means, take the vias of one net away at a time
/// and ask the site generators, from where a search would ask them, for sites near each via that
/// was there. Recall: the share of those vias with a legal site offered within 0.3 mm.
#[test]
#[ignore]
fn measurement_3_site_recall_on_a_routed_board() {
    let Some(path) = std::env::var_os("PCBCRAFT_M3_BOARD") else { return };
    let (board, _) = kicad::load(std::path::Path::new(&path)).unwrap();
    let p = free_params();
    let mut nets: Vec<usize> = board.vias.iter().map(|v| v.net).collect();
    nets.sort_unstable();
    nets.dedup();
    let (mut total, mut legal_there, mut by_ray, mut by_near, mut by_any) = (0, 0, 0, 0, 0);
    // The same, of the vias that were legal where they stood.
    let (mut l_ray, mut l_near, mut l_any) = (0, 0, 0);
    let mut misses: Vec<String> = Vec::new();
    let mut why_not: std::collections::BTreeMap<String, (usize, f64)> = Default::default();
    for &net in &nets {
        let mut b = board.clone();
        let gone: Vec<Via> = b.vias.iter().filter(|v| v.net == net).cloned().collect();
        b.vias.retain(|v| v.net != net);
        let w = World::new(&b, &p);
        let mut hits = Hits::new();
        let mut near = Vec::new();
        for v in &gone {
            total += 1;
            w.via_cast(v.pos, net, &mut hits);
            let was_legal = hits.free();
            if was_legal {
                legal_there += 1;
            } else if let Some(h) = hits.hard.first().or(hits.soft.first()) {
                let what = if h.item == NONE {
                    "no item".to_string()
                } else {
                    let x = w.item(h.item);
                    let kind = match x.kind {
                        Kind::Pad { kind, .. } => format!("{kind:?} pad"),
                        Kind::Track { .. } => "track".into(),
                        Kind::Via { .. } => "via".into(),
                        Kind::Edge { .. } => "edge".into(),
                        Kind::Keepout { .. } => "keep-out".into(),
                    };
                    format!("{kind} of {} net, {:?}", if x.net == net { "its own" } else { "another" }, h.why)
                };
                let e = why_not.entry(what).or_insert((0usize, 0.0f64));
                e.0 += 1;
                e.1 = e.1.max(h.need - h.gap);
            }
            // Where a search stands when it wants this via: the far ends of the net's tracks that
            // end on it; for a via no track ends on (a stitch), points 1 mm round it.
            let mut from: Vec<Pt> = b.tracks.iter().filter(|t| t.net == net && (t.a.dist(v.pos) < 1e-3 || t.b.dist(v.pos) < 1e-3)).map(|t| if t.a.dist(v.pos) < 1e-3 { t.b } else { t.a }).filter(|o| o.dist(v.pos) > 1e-3).collect();
            if from.is_empty() {
                from = (0..8).map(|k| { let a = k as f64 * std::f64::consts::FRAC_PI_4; v.pos + Pt::new(a.cos(), a.sin()) }).collect();
            }
            let (mut ray_ok, mut near_ok) = (false, false);
            for &o in &from {
                let ray = via_ray(&w, o, v.pos, o.dist(v.pos) + 2.0, net, &mut near);
                for s in ray.sites() {
                    w.via_cast(s, net, &mut hits);
                    ray_ok |= s.dist(v.pos) <= 0.3 && hits.free() && w.inside(s);
                }
                let mut casts = 0;
                for s in sites_near(&w, o, net, 12, 3, &mut hits, &mut casts) {
                    near_ok |= s.dist(v.pos) <= 0.3;
                }
            }
            // And from the via's own place, as a node standing there would ask.
            let mut casts = 0;
            let own = sites_near(&w, v.pos, net, 12, 3, &mut hits, &mut casts).iter().any(|s| s.dist(v.pos) <= 0.3);
            by_ray += ray_ok as usize;
            by_near += near_ok as usize;
            by_any += (ray_ok || near_ok || own) as usize;
            if was_legal {
                l_ray += ray_ok as usize;
                l_near += near_ok as usize;
                l_any += (ray_ok || near_ok) as usize;
            }
            if !(ray_ok || near_ok || own) && misses.len() < 20 {
                misses.push(format!("{} at ({:.3}, {:.3})", board.net_name(net), v.pos.x, v.pos.y));
            }
        }
    }
    let pc = |x: usize| 100.0 * x as f64 / total.max(1) as f64;
    println!("M3: {total} vias on {} nets; legal where they stood {legal_there} ({:.1} %)", nets.len(), pc(legal_there));
    println!("M3: recall within 0.3 mm: by the ray from the track's far end {by_ray} ({:.1} %), by sites near that end {by_near} ({:.1} %), by any (incl. sites near the via's own place) {by_any} ({:.1} %)", pc(by_ray), pc(by_near), pc(by_any));
    let pl = |x: usize| 100.0 * x as f64 / legal_there.max(1) as f64;
    println!("M3: of the {legal_there} legal where they stood: by the ray {l_ray} ({:.1} %), by sites near the far end {l_near} ({:.1} %), by either {l_any} ({:.1} %)", pl(l_ray), pl(l_near), pl(l_any));
    for (what, (n, short)) in &why_not {
        println!("M3 not legal where it stood: {n} by {what}, short by up to {short:.4} mm");
    }
    for m in &misses {
        println!("M3 miss: {m}");
    }
}

// ---------------------------------------------------------------------------------------------
// Ends KiCad calls dangling (step 5 of PCB-62). KiCad gives a track that reaches both ends of a
// short piece to one end only, the one nearer the track's end points; pulled tight after FLUVA, a
// trunk lost the end point a piece joining it from the side was nearer, and KiCad then called the
// piece dangling although its end lay in the trunk's copper (ilman-s7, /VUSB).

/// A trunk along y = 10 from x = 5 to 25 (or in two pieces split at `split`), on pads at both
/// ends, and a short piece at 45° from inside it up to a track that ends on a pad: the piece's end
/// in the trunk at x = 15, its far end 0.197 mm further along x.
fn trunk_and_piece(split: Option<f64>) -> Board {
    let w = "(width 0.35) (layer \"F.Cu\") (net 1)";
    let mut body = pad("P1", 5.0, 10.0, 1, "A", (0.6, 0.6), "F.Cu") + &pad("P2", 25.0, 10.0, 1, "A", (0.6, 0.6), "F.Cu") + &pad("P3", 15.197, 6.7154, 1, "A", (0.6, 0.6), "F.Cu");
    match split {
        Some(x) => body += &format!("  (segment (start 5 10) (end {x} 10) {w})\n  (segment (start {x} 10) (end 25 10) {w})\n"),
        None => body += &format!("  (segment (start 5 10) (end 25 10) {w})\n"),
    }
    body += &format!("  (segment (start 15 9.9125) (end 15.197 9.7154) {w})\n  (segment (start 15.197 9.7154) (end 15.197 6.7154) {w})\n");
    little(2, &body)
}

#[test]
fn kicad_gives_a_trunk_to_the_end_of_a_short_piece_nearer_its_end_points() {
    // Both ends of the piece reach the trunk; the far end is the nearer the trunk's end points.
    let whole = trunk_and_piece(None);
    let d = drc::kicad_dangling(&whole);
    assert_eq!(d.len(), 1, "{d:?}");
    assert!(whole.tracks[d[0].0].a.dist(Pt::new(15.0, 9.9125)) < 1e-9);
    // Our own check sees the piece's copper in the trunk's and calls nothing dangling.
    assert!(drc::dangling(&whole).is_empty());
    // Split near the piece's end, the trunk has an end point nearer that end: nothing dangles.
    assert!(drc::kicad_dangling(&trunk_and_piece(Some(14.97))).is_empty());
    // A pad that both ends of a piece reach counts for both.
    let body = pad("P1", 5.0, 10.0, 1, "A", (1.7, 1.7), "F.Cu") + &pad("P2", 5.0, 5.0, 1, "A", (0.6, 0.6), "F.Cu") + "  (segment (start 5.3 10) (end 5.0 9.7) (width 0.35) (layer \"F.Cu\") (net 1))\n  (segment (start 5.0 9.7) (end 5.0 5.0) (width 0.35) (layer \"F.Cu\") (net 1))\n";
    assert!(drc::kicad_dangling(&little(2, &body)).is_empty());
}

/// Two ends as far off from a track's end points tie in KiCad's whole nanometres, and the track
/// goes to the far end; in the router's own millimetres the last digit told them apart, and the
/// sliver was not seen until the board was read back from its file (PCB-374; the copper of ryhmat-s10's SWDIO nets, which KiCad 10.0.8 calls dangling).
#[test]
fn a_tie_between_a_slivers_ends_goes_to_its_far_end_as_in_kicad() {
    let seg = |a: &str, b: &str| format!("  (segment (start {a}) (end {b}) (width 0.2) (layer \"F.Cu\") (net 1))\n");
    let tms = seg("122.08 88.28", "122.1 88.3") + &seg("122.1 88.3", "122.934315 88.3") + &seg("120.5 88.28", "122.1 88.28") + &seg("122.1 88.28", "122.32 88.5") + &seg("122.32 88.5", "124.4 88.5");
    let tck = seg("122.05 89.55", "122.1 89.5") + &seg("120.5 89.55", "122.1 89.55") + &seg("122.1 89.55", "122.1 89.5");
    for body in [tms, tck] {
        let mut b = little(2, &body);
        assert!(drc::kicad_dangling(&b).iter().any(|d| d.0 == 0), "{:?}", drc::kicad_dangling(&b));
        // As the router has it before the board is written: a hair off, which the file rounds away.
        b.tracks[0].a.x += 1e-11;
        assert!(drc::kicad_dangling(&b).iter().any(|d| d.0 == 0), "a hair off: {:?}", drc::kicad_dangling(&b));
    }
}

#[test]
fn a_net_pulled_tight_into_a_dangling_end_gets_its_copper_as_routed_back() {
    let routed = trunk_and_piece(Some(14.97));
    // Pulled tight, the two pieces of the trunk are one, and the piece dangles in KiCad's eyes.
    let mut tight = trunk_and_piece(None);
    assert_eq!(drc::kicad_dangling(&tight).len(), 1);
    let back = pcbcraft::free::give_back(&mut tight, &routed, true);
    assert_eq!(back, vec![1]);
    assert!(drc::kicad_dangling(&tight).is_empty(), "{:?}", tight.tracks);
    assert_eq!(tight.tracks.len(), routed.tracks.len());
    // Slid in place (as many tracks before and after): each track goes back where it was.
    let mut slid = trunk_and_piece(Some(14.97));
    slid.tracks[1].a = Pt::new(15.4, 10.0);
    slid.tracks[0].b = Pt::new(15.4, 10.0);
    assert_eq!(drc::kicad_dangling(&slid).len(), 1, "{:?}", slid.tracks);
    assert_eq!(pcbcraft::free::give_back(&mut slid, &routed, false), vec![1]);
    assert_eq!(slid.tracks.iter().map(|t| (t.a, t.b)).collect::<Vec<_>>(), routed.tracks.iter().map(|t| (t.a, t.b)).collect::<Vec<_>>());
}

/// The world keeps the area of the copper on each layer as copper comes and goes: a track on its
/// layer, a via on all of them; taken up it is gone from the sum, put back it is there again.
#[test]
fn the_world_knows_the_copper_on_each_layer() {
    let (b, p) = synth_board(4, 1, 8);
    let mut w = World::new(&b, &p);
    let net = nets_of(&b)[0];
    let had = w.copper().to_vec();
    assert_eq!(had.len(), 4);
    // The parts' pads are on the outer layers; the inner ones hold what goes through at the most.
    assert!(had[0] > had[1] && had[3] >= had[1] && had[1] == had[2], "{had:?}");
    let (x, y) = (b.bbox().lo.x + 1.0, b.bbox().lo.y + 1.0);
    let t = w.lay_track(Pt::new(x, y), Pt::new(x + 4.0, y), 0.2, 1, net, 7);
    let v = w.lay_via(Pt::new(x + 4.0, y), 0.6, 0.3, net, 7);
    let (track, via) = (4.0 * 0.2 + std::f64::consts::PI * 0.01, std::f64::consts::PI * 0.09);
    let now = w.copper().to_vec();
    for l in 0..4 {
        let more = via + if l == 1 { track } else { 0.0 };
        assert!((now[l] - had[l] - more).abs() < 1e-9, "layer {l}: {} more, not {more}", now[l] - had[l]);
    }
    assert_eq!(w.rip(7), 2);
    assert!(w.copper().iter().zip(&had).all(|(a, b)| (a - b).abs() < 1e-9), "{:?} after, {had:?} before", w.copper());
    w.revive(7, &[t, v]);
    assert!(w.copper().iter().zip(&now).all(|(a, b)| (a - b).abs() < 1e-9));
}

/// Layer balance (a trial): a layer costs more the more copper it holds. Two surface pads far
/// apart on the front, where every pad of the board is: plainly one straight piece on the front;
/// with the balance the long way is laid on the empty back, through two vias. Off unless asked.
#[test]
fn with_the_balance_copper_goes_to_the_emptier_layer() {
    let body = pad("P1", 5.0, 10.0, 1, "A", (1.0, 1.0), "F.Cu") + &pad("P2", 25.0, 10.0, 1, "A", (1.0, 1.0), "F.Cu") + &pad("X1", 15.0, 3.0, 2, "B", (6.0, 3.0), "F.Cu");
    let bare = little(2, &body);
    let p = free_params();
    let plain = pcbcraft::free::FreeOpts::of(&p);
    assert_eq!(plain.balance, 0.0);
    let mut b = bare.clone();
    assert!(pcbcraft::free::route_with(&mut b, &p, &plain, &mut |_, _| true).failed().is_empty());
    assert_eq!((b.tracks.len(), b.vias.len()), (1, 0), "{:?}", b.tracks);
    let mut b = bare.clone();
    let even = pcbcraft::free::FreeOpts { balance: 1.0, ..plain };
    assert!(pcbcraft::free::route_with(&mut b, &p, &even, &mut |_, _| true).failed().is_empty());
    assert_eq!(faults(&b), (0, 0), "{:?}", drc::check(&b).violations);
    let on = |l: usize| b.tracks.iter().filter(|t| t.layer == l).map(|t| t.a.dist(t.b)).sum::<f64>();
    assert!(b.vias.len() == 2 && on(1) > 15.0 && on(0) < 5.0, "{} mm on the front, {} mm on the back, {} via(s)", on(0), on(1), b.vias.len());
}
