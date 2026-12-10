// SPDX-License-Identifier: Apache-2.0
//! A flagged board is made better in the cores nobody needs: what is counted and planned, the
//! work done here and now, and the work the service does and keeps until it is taken.

use pcbcraft::json::Json;
use pcbcraft::optimise::{self, Hours, Weights};
use pcbcraft::service::{self, Options};
use pcbcraft::{drc, kicad};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const EXE: &str = env!("CARGO_BIN_EXE_pcbcraft");

fn run(dir: &Path, words: &[&str]) -> (bool, String) {
    let o = std::process::Command::new(EXE).args(words).current_dir(dir).env(service::NO_DAEMON_ENV, "1").env("PCBCRAFT_NO_KICAD_CHECK", "1").output().unwrap();
    (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

/// A folder of the test's own with a made-up board in it, placed, and routed as `routed.kicad_pcb`.
fn boards(name: &str, parts: usize) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pcbcraft-optimise-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (ok, said) = run(&dir, &["synth", "-o", "placed.kicad_pcb", "--parts", &parts.to_string(), "--placed"]);
    assert!(ok, "{said}");
    let (_, said) = run(&dir, &["route", "placed.kicad_pcb", "-o", "routed.kicad_pcb", "--quiet"]);
    assert!(dir.join("routed.kicad_pcb").is_file(), "{said}");
    dir
}

fn cost_of(file: &Path) -> (optimise::Cost, drc::Report) {
    let (b, _) = kicad::load(file).unwrap();
    let rep = drc::check(&b);
    (optimise::cost(&b, &rep, &Weights::default()), rep)
}

/// The copper one board has for a net replaces what the other has for it, and nothing else.
#[test]
fn the_copper_of_one_net_is_taken_from_another_board() {
    let dir = boards("take", 30);
    let (mut into, _) = kicad::load(&dir.join("routed.kicad_pcb")).unwrap();
    let mut from = into.clone();
    let rep = drc::check(&into);
    let net = *optimise::relay_order(&into, &rep).first().expect("a net with copper");
    let name = into.net_name(net).to_string();
    let others = |b: &pcbcraft::board::Board| (b.tracks.iter().filter(|t| t.net != net).count(), b.vias.iter().filter(|v| v.net != net).count());
    let before = others(&into);
    // The other board has the net as one straight track.
    from.tracks.retain(|t| t.net != net);
    from.vias.retain(|v| v.net != net);
    let like = into.tracks.iter().find(|t| t.net == net).unwrap().clone();
    from.tracks.push(pcbcraft::board::Track { a: pcbcraft::geom::Pt::new(1.0, 1.0), b: pcbcraft::geom::Pt::new(2.0, 1.0), ..like });
    assert!(optimise::take_net(&mut into, &from, &name));
    assert_eq!(into.tracks.iter().filter(|t| t.net == net).count(), 1);
    assert_eq!(into.vias.iter().filter(|v| v.net == net).count(), 0);
    assert_eq!(others(&into), before, "the other nets keep their copper");
    assert!(!optimise::take_net(&mut into, &from, "no such net"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The pushes tried on a board with links open: the same for the same seed, parts near the open
/// ends, none that is locked.
#[test]
fn pushes_are_planned_near_the_open_links_and_leave_locked_parts() {
    let dir = boards("push", 30);
    let (mut b, _) = kicad::load(&dir.join("placed.kicad_pcb")).unwrap();
    let rep = drc::check(&b);
    assert!(rep.missing_links() > 0);
    let sets = optimise::nudges(&b, &rep, 7, 10);
    assert!(!sets.is_empty() && sets.len() <= 10);
    assert_eq!(sets, optimise::nudges(&b, &rep, 7, 10), "the same seed plans the same pushes");
    assert_ne!(sets, optimise::nudges(&b, &rep, 8, 10));
    for n in sets.iter().flatten() {
        assert!(b.parts.iter().any(|p| p.refdes == n.part));
        assert!(n.dx.abs().max(n.dy.abs()) >= 0.5 && n.dx.abs().max(n.dy.abs()) <= 2.0, "{n:?}");
    }
    for p in &mut b.parts {
        p.locked = true;
    }
    assert!(optimise::nudges(&b, &rep, 7, 10).is_empty(), "a locked part is not pushed");
    // Nothing open, nothing to push.
    let (full, _) = kicad::load(&dir.join("routed.kicad_pcb")).unwrap();
    let full_rep = drc::check(&full);
    if full_rep.missing_links() == 0 {
        assert!(optimise::nudges(&full, &full_rep, 7, 10).is_empty());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A push that cannot be made is not handed out as a trial: the set is made shorter until its
/// part fits, or left out, and what is left can be done as it stands.
#[test]
fn a_push_that_would_be_refused_is_not_handed_out() {
    use pcbcraft::geom::Pt;
    use pcbcraft::optimise::Nudge;
    let dir = boards("fit", 30);
    let (b, _) = kicad::load(&dir.join("placed.kicad_pcb")).unwrap();
    // A part that is free, and its nearest neighbour: pushed right onto it the part is refused.
    let (i, p) = b.parts.iter().enumerate().find(|(_, p)| !p.locked && !p.pads.is_empty()).unwrap();
    let q = b.parts.iter().enumerate().filter(|(k, q)| *k != i && !q.pads.is_empty()).min_by(|x, y| x.1.pos.dist(p.pos).total_cmp(&y.1.pos.dist(p.pos))).unwrap().1;
    let onto = Nudge { part: p.refdes.clone(), dx: q.pos.x - p.pos.x, dy: q.pos.y - p.pos.y };
    let mut tried = b.clone();
    assert!(pcbcraft::rework::move_part_unrouted(&mut tried, i, q.pos, p.rot).is_err(), "the made-up push is one that is refused");
    let nowhere = Nudge { part: "NO_SUCH_PART".into(), dx: 0.5, dy: 0.0 };
    let still = Nudge { part: p.refdes.clone(), dx: 0.0, dy: 0.0 };
    let rep = drc::check(&b);
    let planned = optimise::nudges(&b, &rep, 3, 30);
    let mut sets = vec![vec![onto.clone()], vec![nowhere], vec![still.clone()]];
    sets.extend(planned.iter().cloned());
    let fit = optimise::fitting(&b, sets, 12);
    assert!(!fit.is_empty() && fit.len() <= 12);
    assert!(!fit.contains(&vec![onto]), "the refused push is not among them as it was");
    assert!(fit.iter().flatten().all(|n| n.part != "NO_SUCH_PART"));
    // Every set that is left can be made on the board.
    for set in &fit {
        let mut t = b.clone();
        for n in set {
            let k = t.parts.iter().position(|x| x.refdes == n.part).unwrap();
            let (to, rot) = (t.parts[k].pos + Pt::new(n.dx, n.dy), t.parts[k].rot);
            pcbcraft::rework::move_part_unrouted(&mut t, k, to, rot).unwrap_or_else(|e| panic!("{set:?}: {e}"));
        }
    }
    assert_eq!(fit, optimise::fitting(&b, { let mut s = vec![vec![Nudge { part: p.refdes.clone(), dx: q.pos.x - p.pos.x, dy: q.pos.y - p.pos.y }], vec![Nudge { part: "NO_SUCH_PART".into(), dx: 0.5, dy: 0.0 }], vec![still]]; s.extend(planned); s }, 12), "the same sets give the same trials");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Done here and now on a board routed in full: the nets laid again one by one leave a board
/// that is better as the weights count it, with nothing open and no fault more, and the board
/// read is not touched.
#[test]
fn a_routed_board_comes_out_better_here_and_now() {
    let dir = boards("now", 40);
    let read = std::fs::read(dir.join("routed.kicad_pcb")).unwrap();
    let (before, rep0) = cost_of(&dir.join("routed.kicad_pcb"));
    assert_eq!(before.open, 0, "the made-up board routes in full");
    let (ok, said) = run(&dir, &["optimise", "routed.kicad_pcb", "--now", "--jobs", "2", "-o", "better.kicad_pcb"]);
    assert!(ok, "{said}");
    assert!(said.contains("optimised  ") && said.contains("round 1"), "{said}");
    assert_eq!(std::fs::read(dir.join("routed.kicad_pcb")).unwrap(), read, "the board read is left as it was");
    let (after, rep1) = cost_of(&dir.join("better.kicad_pcb"));
    assert!(after.better_than(&before), "{before:?} -> {after:?}\n{said}");
    assert_eq!((after.open, after.faults <= before.faults), (0, true), "{said}");
    assert!(rep1.acute_corners <= rep0.acute_corners, "{said}");
    // What was found once is not found again: a second pass has nothing to add.
    let (ok, said) = run(&dir, &["optimise", "better.kicad_pcb", "--now", "--jobs", "2", "-o", "again.kicad_pcb"]);
    assert!(ok && said.contains("nothing found that is better"), "{said}");
    assert!(!dir.join("again.kicad_pcb").exists(), "a board no better is not written");
    // Unknown weights are refused before any work.
    let (ok, said) = run(&dir, &["optimise", "routed.kicad_pcb", "--now", "--weights", "sharp=3", "-o", "x.kicad_pcb"]);
    assert!(!ok && said.contains("--weights"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A track narrower than its class asks counts for more than its length, as its resistance
/// does; the work on a board routed in full widens what lies narrow with room about it; and a
/// net is taken up but for the stubs at its pads, to be laid again wide from them.
#[test]
fn narrow_track_counts_for_more_and_is_widened() {
    let dir = boards("neck", 30);
    let (mut b, doc) = kicad::load(&dir.join("routed.kicad_pcb")).unwrap();
    let rep = drc::check(&b);
    assert!(optimise::narrow(&b).iter().sum::<f64>() < 1e-6, "the made-up board is routed at its classes' widths");
    let whole = optimise::cost(&b, &rep, &Weights::default());
    // The longest nets without a corner at half their width.
    let len = optimise::lengths(&b);
    let cornered: Vec<usize> = rep.corners.iter().map(|c| c.net).collect();
    let mut nets: Vec<usize> = (1..b.nets.len()).filter(|&n| len[n] > 0.0 && !cornered.contains(&n)).collect();
    nets.sort_by(|&x, &y| len[y].total_cmp(&len[x]));
    nets.truncate(4);
    let thinned: f64 = nets.iter().map(|&n| len[n]).sum();
    for t in b.tracks.iter_mut().filter(|t| nets.contains(&t.net)) {
        t.width /= 2.0;
    }
    assert!((optimise::narrow(&b).iter().sum::<f64>() - thinned).abs() < 1e-6);
    let rep = drc::check(&b);
    let thin = optimise::cost(&b, &rep, &Weights::default());
    assert!(thin.copper > whole.copper + 0.9 * thinned, "a millimetre at half the width counts as two: {whole:?} {thin:?}");
    let alike = optimise::cost(&b, &rep, &Weights { neck: 0.0, ..Weights::default() });
    assert!((alike.copper - whole.copper).abs() < 1e-6, "neck=0 counts every millimetre alike");
    // Among the nets without a corner to mend, those with narrow track are laid again first.
    let plain: Vec<usize> = optimise::relay_order(&b, &rep).into_iter().filter(|n| !cornered.contains(n)).collect();
    assert!(plain.iter().take(nets.len()).all(|n| nets.contains(n)), "{plain:?} {nets:?}");
    kicad::save(&b, &doc, &dir.join("thin.kicad_pcb"), &kicad::SaveOptions::default()).unwrap();
    // The work widens it where it lies.
    let (ok, said) = run(&dir, &["optimise", "thin.kicad_pcb", "--now", "--jobs", "2", "--rounds", "2", "-o", "wide.kicad_pcb"]);
    assert!(ok, "{said}");
    let (wide, _) = kicad::load(&dir.join("wide.kicad_pcb")).unwrap();
    let left = optimise::narrow(&wide).iter().sum::<f64>();
    assert!(left < 0.5 * thinned, "{thinned:.1} mm narrow, {left:.1} mm after\n{said}");
    assert!(said.contains("narrower than its class"), "{said}");
    let after = drc::check(&wide);
    assert_eq!((after.missing_links(), after.violations.len() <= rep.violations.len()), (0, true), "{said}");
    // A net down to the stubs at its pads: copper is left at pads only, and no other net is touched.
    let net = nets[0];
    let others = b.tracks.iter().filter(|t| t.net != net).count();
    let mut cut = b.clone();
    let stubs = optimise::to_stubs(&mut cut, net, 1.0);
    assert!(stubs >= 2, "a net leaves two pads at the least");
    assert_eq!(cut.tracks.iter().filter(|t| t.net != net).count(), others);
    assert!(optimise::lengths(&cut)[net] < len[net], "the middle of the net is taken up");
    let pads: Vec<_> = cut.abs_pads().into_iter().filter(|p| p.net == net).collect();
    let near = |p: pcbcraft::geom::Pt| pads.iter().any(|a| a.shape.sdf(p) <= 4.0);
    assert!(cut.tracks.iter().filter(|t| t.net == net).all(|t| near(t.a) && near(t.b)), "what is left is by the pads");
    assert!(drc::check(&cut).missing_links() > 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A board with links open: what is open is routed, with other parameters or a part pushed
/// aside, and the board with the fewest open links is the one kept.
#[test]
fn open_links_are_closed_here_and_now() {
    let dir = boards("open", 30);
    // The routed board with the copper of a few nets taken up again.
    let (mut b, doc) = kicad::load(&dir.join("routed.kicad_pcb")).unwrap();
    let rep = drc::check(&b);
    let gone: Vec<usize> = optimise::relay_order(&b, &rep).into_iter().take(3).collect();
    b.tracks.retain(|t| !gone.contains(&t.net));
    b.vias.retain(|v| !gone.contains(&v.net));
    kicad::save(&b, &doc, &dir.join("holes.kicad_pcb"), &kicad::SaveOptions::default()).unwrap();
    let (before, _) = cost_of(&dir.join("holes.kicad_pcb"));
    assert!(before.open > 0);
    let (_, said) = run(&dir, &["optimise", "holes.kicad_pcb", "--now", "--jobs", "2", "--rounds", "3", "-o", "closed.kicad_pcb"]);
    let (after, _) = cost_of(&dir.join("closed.kicad_pcb"));
    assert!(after.open < before.open, "{before:?} -> {after:?}\n{said}");
    assert!(said.contains("the best taken"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A daemon of the test's own, which takes the machine's load and the hour from the test.
struct Daemon {
    dir: PathBuf,
    thread: Option<std::thread::JoinHandle<Result<(), String>>>,
}

impl Daemon {
    fn start(dir: &Path, load: f64, hour: u32) -> Daemon {
        // The runs the daemon starts are the test's own, and do not ask KiCad either.
        std::env::set_var("PCBCRAFT_NO_KICAD_CHECK", "1");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let opts = Options { listen: String::new(), capacity: 2, store: dir.join("store"), exe: Some(PathBuf::from(EXE)), hours: Hours::default(), gauge: Some((Some(load), hour)), settle: Duration::ZERO, ..Options::new() };
        let thread = std::thread::spawn(move || service::run_on(listener, opts));
        let t0 = Instant::now();
        while service::client_at(&dir.join("store"), None).is_none_or(|c| c.health().is_err()) {
            assert!(t0.elapsed() < Duration::from_secs(10), "the daemon did not come up");
            std::thread::sleep(Duration::from_millis(20));
        }
        Daemon { dir: dir.to_path_buf(), thread: Some(thread) }
    }
    fn client(&self) -> service::Client {
        service::client_at(&self.dir.join("store"), None).unwrap()
    }
    /// The one flagged board, as the daemon tells it.
    fn flag(&self) -> Json {
        self.client().flags().unwrap().get("flags").and_then(|f| f.as_arr().first().cloned()).expect("a flagged board")
    }
    /// Wait until the flagged board has no run working on it, and a last one that is over.
    fn settled(&self, secs: u64) -> Json {
        let t0 = Instant::now();
        loop {
            let f = self.flag();
            if f.get("run").and_then(|v| v.as_f64()).is_none() && f.get("last").and_then(|v| v.as_f64()).is_some() {
                return f;
            }
            assert!(t0.elapsed() < Duration::from_secs(secs), "the flagged board is not settled after {secs} s: {}", f.pretty());
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.client().stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A flagged board is worked on by the service in the cores the hour gives: its file is never
/// written, the better board stays in the store, the trials are thrown away, and a board that
/// changes is worked on anew.
#[test]
fn a_flagged_board_is_worked_on_and_what_is_found_is_kept() {
    let dir = boards("flag", 40);
    let board = dir.join("routed.kicad_pcb");
    let read = std::fs::read(&board).unwrap();
    let (before, _) = cost_of(&board);
    // Night, and a machine with nothing else to do.
    let d = Daemon::start(&dir, 0.0, 23);
    // Named as the person standing by it names it: the daemon stands elsewhere.
    let o = std::process::Command::new(EXE).args(["optimise", "routed.kicad_pcb"]).current_dir(&dir).env(service::STORE_ENV, dir.join("store")).env("PCBCRAFT_NO_KICAD_CHECK", "1").output().unwrap();
    assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    let named = d.flag().get("board").and_then(|b| b.as_str()).unwrap_or_default().to_string();
    assert!(named.ends_with("routed.kicad_pcb"));
    let all = d.client().flags().unwrap();
    assert_eq!(all.get("night").and_then(|v| v.as_bool()), Some(true));
    let f = d.settled(120);
    assert_eq!(std::fs::read(&board).unwrap(), read, "the flagged board's file is not written");
    let job = f.get("job").expect("the run that worked on it");
    assert_eq!(job.get("state").and_then(|s| s.as_str()), Some("done"), "{}", job.pretty());
    assert_eq!(job.get("idle").and_then(|v| v.as_bool()), Some(true));
    let run = job.get("id").and_then(|v| v.as_f64()).unwrap() as u64;
    // The trials were done here, and the run says so.
    let made = job.get("shares").map(|s| s.as_arr().to_vec()).unwrap_or_default();
    assert_eq!(made.len(), 1, "{}", job.pretty());
    assert_eq!(made[0].get("machine").and_then(|v| v.as_str()), Some(service::host()));
    assert_eq!(made[0].get("trials").and_then(|v| v.as_f64()), d.client().flags().unwrap().get("done").and_then(|v| v.as_f64()));
    // The better board is the run's last output, with the figures of each round that gained.
    let out = job.path(&["record", "outputs"]).map(|o| o.as_arr().to_vec()).unwrap_or_default();
    let sha = out.last().and_then(|o| o.get("sha256")).and_then(|v| v.as_str()).expect("a better board kept").to_string();
    let kept = dir.join("kept.kicad_pcb");
    std::fs::write(&kept, std::fs::read(service::Store { dir: dir.join("store") }.blob_path(&sha)).unwrap()).unwrap();
    let (after, _) = cost_of(&kept);
    assert!(after.better_than(&before), "{before:?} -> {after:?}");
    let results = job.path(&["record", "results"]).map(|r| r.as_arr().to_vec()).unwrap_or_default();
    assert!(results.last().is_some_and(|r| r.get("stage").and_then(|s| s.as_str()) == Some("optimise")));
    // The trials are gone from the store: the run alone is left of it all.
    let left = d.client().jobs(1000).unwrap();
    assert_eq!(left.len(), 1, "{:?}", left.iter().map(|j| j.get("argv").map(|a| a.write())).collect::<Vec<_>>());
    // While the file is the one that was read, nothing more is started.
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(d.flag().get("last").and_then(|v| v.as_f64()), Some(run as f64));
    assert_eq!(d.client().jobs(1000).unwrap().len(), 1);
    // The board changes (what was found is taken): the work starts anew from it.
    std::fs::copy(&kept, &board).unwrap();
    let t0 = Instant::now();
    loop {
        let f = d.flag();
        let last = f.get("last").and_then(|v| v.as_f64()).unwrap_or(0.0) as u64;
        if f.get("run").and_then(|v| v.as_f64()).is_none() && last > run {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(120), "no second run: {}", f.pretty());
        std::thread::sleep(Duration::from_millis(100));
    }
    // The flag off: nothing is left to work on.
    assert!(d.client().unflag(&board).unwrap());
    assert!(d.client().flags().unwrap().get("flags").is_some_and(|f| f.as_arr().is_empty()));
    assert!(!d.client().unflag(&board).unwrap());
}

/// By day on a busy machine the flagged board gets no cores: its trials wait, a run a person
/// asks for does not wait for them, and taking the flag off ends the work.
#[test]
fn a_busy_machine_gives_no_cores_and_other_runs_do_not_wait() {
    let dir = boards("busy", 30);
    let board = dir.join("routed.kicad_pcb");
    let d = Daemon::start(&dir, 64.0, 12);
    d.client().flag(&board, &[]).unwrap();
    // The work starts and hands out its trials, which get no room.
    let t0 = Instant::now();
    let waiting = loop {
        let jobs = d.client().jobs(1000).unwrap();
        let trials: Vec<&Json> = jobs.iter().filter(|j| j.get("parent").and_then(|p| p.as_f64()).is_some()).collect();
        if !trials.is_empty() {
            assert!(trials.iter().all(|j| j.get("state").and_then(|s| s.as_str()) == Some("queued")), "a trial got a core on a busy machine");
            break trials.len();
        }
        assert!(t0.elapsed() < Duration::from_secs(30), "the work on the flagged board did not start");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(waiting > 0);
    assert_eq!(d.client().flags().unwrap().get("room").and_then(|v| v.as_f64()), Some(0.0));
    // A route a person asks for runs at once and ends, with the trials still waiting.
    let argv: Vec<String> = ["route", "placed.kicad_pcb", "-o", "mine.kicad_pcb", "--quiet"].iter().map(|s| s.to_string()).collect();
    let id = d.client().submit_as(&argv, &dir, Path::new(EXE), false).unwrap();
    let t0 = Instant::now();
    while d.client().job(id).unwrap().get("state").and_then(|s| s.as_str()) != Some("done") {
        assert!(t0.elapsed() < Duration::from_secs(60), "the route waited behind the flagged board: {}", d.client().job(id).unwrap().pretty());
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(d.client().job(id).unwrap().get("idle").and_then(|v| v.as_bool()), Some(false));
    // The flag off ends the work and what it had handed out.
    assert!(d.client().unflag(&board).unwrap());
    let t0 = Instant::now();
    while d.client().jobs(1000).unwrap().iter().any(|j| j.get("idle").and_then(|v| v.as_bool()) == Some(true) && matches!(j.get("state").and_then(|s| s.as_str()), Some("queued" | "running"))) {
        assert!(t0.elapsed() < Duration::from_secs(30), "the work went on after the flag was taken off");
        std::thread::sleep(Duration::from_millis(100));
    }
}
