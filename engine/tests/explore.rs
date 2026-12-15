// SPDX-License-Identifier: Apache-2.0
//! Branches side by side: on the cores of one machine, and through a queue in a git repository.

use pcbcraft::explore::{self, Job};
use pcbcraft::place::PlaceParams;
use pcbcraft::route::RouteParams;
use pcbcraft::synth::{self, SynthParams};
use std::sync::atomic::AtomicBool;

fn board() -> String {
    synth::board(&SynthParams { parts: 30, seed: 4, layers: 2, placed: true, ..Default::default() })
}

#[test]
fn jobs_survive_the_trip() {
    let jobs = explore::variants(6, &RouteParams::default(), None, 1, 4);
    assert_eq!(jobs.len(), 6);
    assert_eq!(jobs[0].label, "as given");
    for job in &jobs {
        let back = Job::from_json(&pcbcraft::json::Json::parse(&job.to_json().write()).unwrap()).unwrap();
        assert_eq!(back.to_json().write(), job.to_json().write());
    }
    let placed = explore::variants(3, &RouteParams::default(), Some(&PlaceParams::default()), 1, 4);
    let seeds: Vec<u64> = placed.iter().map(|j| j.place.as_ref().unwrap().seed).collect();
    assert_eq!(seeds, vec![1, 2, 3]);
    let back = Job::from_json(&pcbcraft::json::Json::parse(&placed[2].to_json().write()).unwrap()).unwrap();
    assert_eq!(back.place.unwrap().seed, 3);
}

/// The next generation: a placement shaken a little stays near its parent, and routing parameters
/// are never run twice.
#[test]
fn children_stay_near_their_parents() {
    use pcbcraft::{kicad, place};
    let (mut board, _) = kicad::parse(&board()).unwrap();
    let span = board.bbox().w().max(board.bbox().h());
    place::place(&mut board, &PlaceParams::default(), &mut |_, _| true);
    let parent: Vec<_> = board.parts.iter().map(|p| p.pos).collect();
    let shaken = PlaceParams { refine: 0.9, seed: 5, ..PlaceParams::default() };
    let rep = place::place(&mut board, &shaken, &mut |_, _| true);
    assert!(rep.overlap < 1e-6);
    let moved: Vec<f64> = board.parts.iter().zip(&parent).map(|(p, q)| p.pos.dist(*q)).collect();
    let mean = moved.iter().sum::<f64>() / moved.len() as f64;
    assert!(moved.iter().any(|d| *d > 1e-6), "nothing moved");
    assert!(mean < span * 0.15, "parts moved {mean:.1} mm on average on a {span:.0} mm board");

    let first = explore::variants(4, &RouteParams::default(), None, 1, 4);
    let mut tried: std::collections::HashSet<String> = first.iter().map(|j| explore::route_to_json(&j.route).write()).collect();
    let parents: Vec<(usize, &Job)> = first.iter().take(2).enumerate().collect();
    let next = explore::children(6, &parents, None, 2, 4, 1, &mut tried, 4);
    assert_eq!(next.len(), 6);
    assert_eq!(next[0].n, 4);
    assert_eq!(tried.len(), 10);
    let placed = explore::children(4, &parents, Some(&PlaceParams::default()), 2, 4, 1, &mut tried, 4);
    assert!(placed.iter().all(|j| j.place.as_ref().is_some_and(|p| p.refine > 0.0 && !p.fit)));
    assert_eq!(placed.iter().map(|j| j.board).collect::<Vec<_>>(), vec![0, 1, 0, 1]);
}

/// The quick look: figures, a grade, and levels of effort that grow.
#[test]
fn probe_and_levels() {
    use pcbcraft::{kicad, probe};
    let (b, _) = kicad::parse(&board()).unwrap();
    let pr = probe::probe(&b, &RouteParams::default());
    assert_eq!(pr.signal_layers, 2);
    assert!(pr.links > 0 && pr.wiring_mm > 0.0 && pr.run_s > 0.0);
    assert!(["easy", "moderate", "hard", "very hard"].contains(&pr.grade()));
    assert!(pr.run_max_s >= pr.run_s);
    let levels = probe::levels(10.0, 60.0, 8, false);
    assert_eq!(levels.iter().map(|l| l.name).collect::<Vec<_>>(), vec!["look", "normal", "thorough", "relentless"]);
    assert!(levels.windows(2).all(|w| w[0].seconds < w[1].seconds && w[0].agents <= w[1].agents));
    // With the rescue of what stays open, each level takes as many times longer as one run does.
    assert!(levels.iter().all(|l| (l.seconds_max - 6.0 * l.seconds).abs() < 1e-6));
    assert_eq!(probe::level("thorough", 8), Some((8, 4)));
    assert_eq!(probe::level("everything", 8), None);
}

/// Side by side gives what one after the other gives.
#[test]
fn local_branches() {
    let src = board();
    let jobs = explore::variants(4, &RouteParams::default(), None, 1, 4);
    let stop = AtomicBool::new(false);
    let mut heard = 0;
    let results = explore::run_local(&[src.clone()], None, &jobs, 4, &stop, &mut |_, _| heard += 1);
    assert_eq!(heard, 4);
    for (job, r) in jobs.iter().zip(&results) {
        let alone = explore::run(&src, None, job, &stop).unwrap();
        assert_eq!(r.as_ref().unwrap().board, alone.board, "branch {} differs", job.n);
    }
    let best = results.iter().map(|r| &r.as_ref().unwrap().metrics).min_by(|a, b| explore::better(a, b)).unwrap();
    assert_eq!(explore::score(best).0, 0.0);
}

/// Two workers on one queue: every job is done once, by either, and the queue is empty afterwards.
#[cfg(unix)]
#[test]
fn shared_queue() {
    use pcbcraft::share::{self, Queue, WorkOptions};
    use std::sync::Mutex;

    let dir = std::env::temp_dir().join(format!("pcbcraft-queue-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let remote = dir.join("queue.git");
    let made = std::process::Command::new("git").args(["init", "-q", "--bare"]).arg(&remote).status().unwrap();
    assert!(made.success());
    // A cache of its own, so that the test leaves the user's alone.
    std::env::set_var("HOME", &dir);
    let remote = remote.to_string_lossy().to_string();

    let src = board();
    let jobs = explore::variants(4, &RouteParams::default(), None, 1, 4);
    let owner = Queue::open(&remote).unwrap();
    owner.publish("test", &[src.clone()], None, &jobs).unwrap();

    let options = || WorkOptions { threads: 2, poll: 1, idle: None, only: None, once: true, help: false, stale: 900 };
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        for name in ["one", "two"] {
            let (remote, stop) = (&remote, &stop);
            s.spawn(move || {
                let mut q = Queue::open(remote).unwrap();
                q.id = name.to_string();
                share::work(&Mutex::new(q), &options(), stop, &|_| {});
            });
        }
    });

    owner.sync().unwrap();
    let results = owner.results("test");
    assert_eq!(results.len(), 4);
    for job in &jobs {
        let done = &results[&job.n];
        assert!(done.metrics.get("error").is_none(), "{:?}", done.metrics.write());
        let alone = explore::run(&src, None, job, &stop).unwrap();
        assert_eq!(owner.result_board(done).unwrap(), alone.board);
    }

    // A machine that claims and never delivers does not hold the run up: the owner helps.
    owner.publish("slow", &[src.clone()], None, &jobs[..2]).unwrap();
    let mut gone = Queue::open(&remote).unwrap();
    gone.id = "gone".to_string();
    gone.sync().unwrap();
    assert!(gone.take(Some("slow"), 900, false).is_some());
    assert!(gone.take(Some("slow"), 900, false).is_some());
    assert!(gone.take(Some("slow"), 900, false).is_none());
    let helper = Mutex::new(Queue::open(&remote).unwrap());
    let help = WorkOptions { threads: 2, poll: 1, idle: None, only: Some("slow".into()), once: true, help: true, stale: 900 };
    share::work(&helper, &help, &stop, &|_| {});
    owner.sync().unwrap();
    assert_eq!(owner.results("slow").len(), 2);
    assert!(owner.remove(Some("slow")).unwrap() >= 5);

    assert!(owner.remove(Some("test")).unwrap() >= 9);
    owner.sync().unwrap();
    assert!(owner.results("test").is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn on_two_layers_a_side_may_cost_more() {
    let jobs = explore::variants(16, &RouteParams::default(), None, 1, 2);
    let sided: Vec<&Job> = jobs.iter().filter(|j| !j.route.layer_cost.is_empty()).collect();
    assert!(!sided.is_empty(), "some branches keep the copper to one side");
    for j in &sided {
        assert!(j.label.contains("costs"), "{}", j.label);
        let back = Job::from_json(&pcbcraft::json::Json::parse(&j.to_json().write()).unwrap()).unwrap();
        assert_eq!(back.route.layer_cost, j.route.layer_cost);
    }
    assert!(explore::variants(16, &RouteParams::default(), None, 1, 4).iter().all(|j| j.route.layer_cost.is_empty()), "not on four layers");
}

/// A board that routes whole has nothing to rescue: its run is the routing alone (#13, item 11).
#[test]
fn an_easy_board_has_no_rescue_in_its_time() {
    use pcbcraft::{kicad, probe};
    let (b, _) = kicad::parse(&board()).unwrap();
    let pr = probe::probe(&b, &RouteParams::default());
    if pr.difficulty < 0.7 {
        assert_eq!(pr.run_max_s, pr.run_s);
    } else {
        assert!(pr.run_max_s > pr.run_s && pr.run_max_s - pr.run_s <= pr.rescue_max_s + 1e-9);
    }
}

/// An edge connector with its pads on both faces has the pitch between neighbours, not 0 between
/// the faces, and two locked parts that overlap do not make a board unplaced (GitHub #31).
#[test]
fn probe_of_pads_on_both_faces_and_locked_overlaps() {
    let (b, _) = pcbcraft::kicad::parse(r#"(kicad_pcb (version 20260206) (generator "pcbnew")
  (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user) (31 "F.CrtYd" user))
  (setup (pad_to_mask_clearance 0))
  (net 0 "")
  (net 1 "A")
  (net 2 "GND")
  (net 3 "B")
  (gr_rect (start 0 0) (end 40 30) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "EdgeSMA" (layer "F.Cu") (at 20 2)
    (property "Reference" "J1" (at 0 -3) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 1) (size 1.5 4) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at -2.54 1) (size 1.5 4) (layers "F.Cu" "F.Mask") (net 2 "GND"))
    (pad "2" smd rect (at -2.54 1) (size 1.5 4) (layers "B.Cu" "B.Mask") (net 2 "GND"))
    (pad "2" smd rect (at 2.54 1) (size 1.5 4) (layers "F.Cu" "F.Mask") (net 2 "GND"))
    (pad "2" smd rect (at 2.54 1) (size 1.5 4) (layers "B.Cu" "B.Mask") (net 2 "GND"))
    (pad "3" smd rect (at -4.00 -1) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "GND"))
    (pad "4" smd rect (at -2.00 -1) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "GND"))
    (pad "5" smd rect (at 0.00 -1) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "GND"))
    (pad "6" smd rect (at 2.00 -1) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "GND"))
    (fp_rect (start -5 -2) (end 5 3.5) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd")))
  (footprint "R0603" (layer "F.Cu") (at 10 15)
    (property "Reference" "R1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net 1 "A"))
    (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net 3 "B"))
    (fp_rect (start -1.5 -0.8) (end 1.5 0.8) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd")))
  (footprint "R0603" (layer "F.Cu") (at 30 15)
    (property "Reference" "R2" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net 3 "B"))
    (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net 2 "GND"))
    (fp_rect (start -1.5 -0.8) (end 1.5 0.8) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd")))
  (footprint "Frame" (locked yes) (layer "F.Cu") (at 20 24)
    (property "Reference" "X1" (at 0 -3) (layer "F.SilkS"))
    (pad "1" smd rect (at -4 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 2 "GND"))
    (fp_rect (start -5 -2) (end 5 2) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd")))
  (footprint "R0603" (locked yes) (layer "F.Cu") (at 20 24)
    (property "Reference" "R3" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net 3 "B"))
    (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net 2 "GND"))
    (fp_rect (start -1.5 -0.8) (end 1.5 0.8) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd")))
)"#).unwrap();
    let pr = pcbcraft::probe::probe(&b, &RouteParams::default());
    assert!((pr.finest_pitch - 2.0).abs() < 1e-6, "{}", pr.finest_pitch);
    assert_eq!(pr.fine_parts, 0);
    let chk = pcbcraft::drc::check(&b);
    assert_eq!((chk.count("courtyard"), chk.courtyard_fixed(&b)), (1, 1));
}
