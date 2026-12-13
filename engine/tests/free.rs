// SPDX-License-Identifier: Apache-2.0
//! The choice of router (`--router grid|free`) and its way through the program: the parameters,
//! a job, a habit, the command line, the app. The free router itself is not written yet: where a
//! test says what it leaves undone, a comment marks the lines the real router turns round.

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
    let src = synth::board(&SynthParams { parts: 24, seed: 3, layers: 2, placed: false });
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
fn the_default_router_is_the_grid_router() {
    assert_eq!(RouteParams::default().router, RouterKind::Grid);
    assert_eq!(RouterKind::parse("grid"), Some(RouterKind::Grid));
    assert_eq!(RouterKind::parse("free"), Some(RouterKind::Free));
    assert_eq!(RouterKind::parse("Free"), None);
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
fn a_job_that_names_no_router_is_the_grid_routers() {
    // As every job, restore point and record written before there were two routers.
    let written = explore::route_to_json(&RouteParams { router: RouterKind::Free, ..RouteParams::default() });
    let old = Json::Obj(written.entries().filter(|(k, _)| *k != "router").map(|(k, v)| (k.to_string(), v.clone())).collect());
    assert!(old.get("router").is_none() && old.get("grid").is_some());
    assert_eq!(explore::route_from_json(&old).unwrap().router, RouterKind::Grid);
    // A router this pcbcraft does not have is refused, not routed with another.
    let mut odd = written.clone();
    odd.set("router", "maze".into());
    assert!(explore::route_from_json(&odd).unwrap_err().contains("router"));
}

#[test]
fn a_habit_may_set_the_router() {
    let mut board = placed();
    let asked = habits::pairs("route", &["--router".to_string(), "free".to_string()]).unwrap();
    let mut p = RouteParams::default();
    habits::apply_route(&mut p, &mut board, &asked).unwrap();
    assert_eq!(p.router, RouterKind::Free);
    let odd = habits::pairs("route", &["--router".to_string(), "maze".to_string()]).unwrap();
    let said = habits::apply_route(&mut p, &mut board, &odd).unwrap_err();
    assert!(said.contains("grid") && said.contains("free"), "{said}");
}

#[test]
fn the_free_router_runs_to_its_end_and_tells_what_is_open() {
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
    assert_eq!(steps, vec!["free"], "the callback hears of the run");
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

    // THE REAL ROUTER TURNS THESE ROUND: for now no copper is laid, every net is as open as it
    // was, each for the reason that the router is not written, and a warning says so.
    assert!(board.tracks.is_empty() && board.vias.is_empty());
    let (tracks, vias) = router.emit();
    assert!(tracks.is_empty() && vias.is_empty());
    assert_eq!(open_links(&board), before);
    assert!(failed.iter().all(|&(n, _)| router.why_open(n).is_some_and(|w| w.contains("no tracks yet"))));
    assert!(router.warnings.iter().any(|w| w.contains("not written yet")), "{:?}", router.warnings);
}

/// Routing what is open around copper that stays goes through the same door: the free router
/// is given only the nets named, and the copper of the others is not touched.
#[test]
fn the_free_router_leaves_kept_copper_alone() {
    let mut board = placed();
    route::route(&mut board, &RouteParams::default(), &mut |_, _| true);
    assert_eq!(drc::check(&board).missing_links(), 0);
    let net = board.tracks[0].net;
    board.tracks.retain(|t| t.net != net);
    board.vias.retain(|v| v.net != net);
    let kept = (board.tracks.len(), board.vias.len());
    let params = RouteParams { router: RouterKind::Free, ..RouteParams::default() };
    let (nets, router) = pcbcraft::rework::complete(&mut board, &params, &mut |_, _| true);
    assert_eq!(nets, vec![net]);
    let router = router.expect("something was open");
    assert_eq!(router.net_count(), 1);
    assert_eq!((board.tracks.len(), board.vias.len()), kept, "the other nets keep their copper");
    // THE REAL ROUTER TURNS THIS ROUND: the net is joined, and `failed` is empty.
    assert_eq!(router.failed().iter().map(|f| f.0).collect::<Vec<_>>(), vec![net]);
}

/// What the free router hands back is what the carrier tells, to the letter: this is all the
/// rest of the program ever sees of a free routing.
#[test]
fn a_carrier_tells_what_the_free_router_handed_it() {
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
    // A pad named for a via in the pad is told as not given one: those are the grid router's.
    assert_eq!(r.in_pad_missed.len(), 1);
    assert!(pcbcraft::link::escape_lines(&params, &r).iter().any(|l| l.contains("0 of 1 pad(s) named")));
    // The grid router's stages do nothing on it, and nothing of what it carries is lost in them.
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
    assert!(said.contains("--router") && said.contains("grid") && said.contains("free") && said.contains("foo"), "{said}");
    assert!(!dir.join("x.kicad_pcb").exists());
    // The other commands that take the options of route know it too.
    for words in [&["probe", "p.kicad_pcb", "--router", "foo"][..], &["explore", "p.kicad_pcb", "--router", "foo", "-o", "branches"]] {
        let (code, said) = run(&dir, words);
        assert_eq!(code, Some(2), "{}: {said}", words[0]);
        assert!(said.contains("grid or free"), "{}: {said}", words[0]);
    }
    let (_, help) = run(&dir, &["route", "--help"]);
    assert!(help.contains("--router grid|free"), "{help}");

    // The grid router by its name is the run without the option.
    let (code, said) = run(&dir, &["route", "p.kicad_pcb", "--router", "grid", "--quiet", "-o", "g.kicad_pcb"]);
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains("route      grid 0.1 mm"), "{said}");
    run(&dir, &["route", "p.kicad_pcb", "--quiet", "-o", "d.kicad_pcb"]);
    assert_eq!(std::fs::read(dir.join("g.kicad_pcb")).unwrap(), std::fs::read(dir.join("d.kicad_pcb")).unwrap());

    // The free router from end to end: the board is written and checked, nothing of a grid is told.
    let (code, said) = run(&dir, &["route", "p.kicad_pcb", "--router", "free", "-o", "f.kicad_pcb"]);
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains("route      free router, no grid"), "{said}");
    assert!(!said.contains("route      grid") && !said.contains("the router's maps"), "{said}");
    assert!(said.contains("wrote f.kicad_pcb"), "{said}");
    let (routed, _) = kicad::load(&dir.join("f.kicad_pcb")).unwrap_or_else(|e| panic!("{e}\n{said}"));
    let (bare, _) = kicad::load(&dir.join("p.kicad_pcb")).unwrap();
    // THE REAL ROUTER TURNS THESE ROUND: for now the board comes out as bare as it went in, and
    // the run says that the router is not written.
    assert!(routed.tracks.is_empty() && routed.vias.is_empty());
    assert_eq!(drc::check(&routed).missing_links(), drc::check(&bare).missing_links());
    assert!(said.contains("not written yet") && said.contains("  failed     "), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The app's Route with the router set to free: the run ends, the page hears of it, and Optimise
/// has no routing of the session to carry on from.
#[test]
fn the_app_routes_with_the_free_router_and_keeps_no_grid_for_stage_two() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-free-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("two")).unwrap();
    // The folder is the workspace of this test: the app changes nothing outside one.
    std::env::set_var("PCBCRAFT_HOME", &dir);
    let path = dir.join("two").join("two.kicad_pcb");
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (gr_rect (start 0 0) (end 30 30) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "p" (layer "F.Cu") (at 5 10) (property "Reference" "P1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "p" (layer "F.Cu") (at 15 10) (property "Reference" "P2" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
)"#;
    std::fs::write(&path, text).unwrap();
    let app = App::default();
    session::open_board(path.to_string_lossy().to_string(), &app).unwrap();
    let (tx, rx) = mpsc::channel();
    let events = Events::new(move |name, payload| {
        if name == "done" || name == "progress" || name == "warnings" {
            let _ = tx.send((name.to_string(), payload));
        }
    });
    session::call(&app, &events, "run_route", &Json::obj(vec![("params", r#"{"router":"free","passes":3,"live":true}"#.into())])).unwrap();
    let mut heard = Vec::new();
    let done = loop {
        let (name, payload) = rx.recv_timeout(Duration::from_secs(60)).expect("the run ends");
        if name == "done" {
            break Json::parse(&payload).unwrap();
        }
        heard.push((name, Json::parse(&payload).unwrap()));
    };
    assert!(done.get("error").is_none(), "{}", done.write());
    let progress: Vec<&Json> = heard.iter().filter(|h| h.0 == "progress").map(|h| &h.1).collect();
    assert!(!progress.is_empty(), "the page hears of the run");
    assert_eq!(progress.last().unwrap().get("stage").and_then(|v| v.as_str()), Some("free"));
    assert!(heard.iter().any(|h| h.0 == "warnings"));
    assert_eq!(done.get("can_optimize").and_then(|v| v.as_bool()), Some(false), "no grid kept for stage two");
    // THE REAL ROUTER TURNS THESE ROUND: for now the link stays open and no copper is shown.
    assert_eq!(done.get("tracks").map(|v| v.as_arr().len()), Some(0));
    assert_eq!(done.path(&["metrics", "unconnected_links"]).and_then(|v| v.as_f64()), Some(1.0));
    let _ = std::fs::remove_dir_all(&dir);
}
