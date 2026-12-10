// SPDX-License-Identifier: Apache-2.0
//! Other machines lend their cores to the work on a flagged board: the trials go out and the
//! boards come back, a stranger gets nothing, and a machine that goes silent, fails or is slow
//! costs the work nothing.

use pcbcraft::json::Json;
use pcbcraft::optimise::{self, Weights};
use pcbcraft::service::{self, Options};
use pcbcraft::{drc, kicad, lend};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const EXE: &str = env!("CARGO_BIN_EXE_pcbcraft");
const KEY: &str = "a-key-for-the-test-0123456789";

fn run(dir: &Path, words: &[&str]) -> (bool, String) {
    let o = std::process::Command::new(EXE).args(words).current_dir(dir).env(service::NO_DAEMON_ENV, "1").env("PCBCRAFT_NO_KICAD_CHECK", "1").output().unwrap();
    (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

/// A folder of the test's own with a made-up board in it, placed, and routed as `routed.kicad_pcb`.
fn boards(name: &str, parts: usize) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pcbcraft-lend-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (ok, said) = run(&dir, &["synth", "-o", "placed.kicad_pcb", "--parts", &parts.to_string(), "--placed"]);
    assert!(ok, "{said}");
    let (_, said) = run(&dir, &["route", "placed.kicad_pcb", "-o", "routed.kicad_pcb", "--quiet"]);
    assert!(dir.join("routed.kicad_pcb").is_file(), "{said}");
    dir
}

fn cost_of(file: &Path) -> optimise::Cost {
    let (b, _) = kicad::load(file).unwrap();
    optimise::cost(&b, &drc::check(&b), &Weights::default())
}

struct Daemon {
    dir: PathBuf,
    thread: Option<std::thread::JoinHandle<Result<(), String>>>,
}

impl Daemon {
    /// A daemon that hands trials out to whoever shows the key; `load` and `hour` are what it
    /// takes its own machine's to be.
    fn start(dir: &Path, load: f64, hour: u32, set: impl FnOnce(&mut Options)) -> Daemon {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut opts = Options { listen: String::new(), capacity: 2, store: dir.join("store"), exe: Some(PathBuf::from(EXE)), gauge: Some((Some(load), hour)), settle: Duration::ZERO, helper_key: Some(KEY.into()), ..Options::new() };
        set(&mut opts);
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
    fn addr(&self) -> String {
        self.client().addr
    }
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
    /// The trials of the work on the flagged board, as the daemon tells them now.
    fn trials(&self) -> Vec<Json> {
        self.client().jobs(1000).unwrap().into_iter().filter(|j| j.get("parent").and_then(|p| p.as_f64()).is_some()).collect()
    }
    /// What a machine that lends would ask, by hand: the answer's code and body.
    fn ask(&self, key: &str, method: &str, path: &str, body: &[u8]) -> (u16, Json) {
        let (code, bytes) = service::http_bytes(&self.addr(), method, path, key, body, Duration::from_secs(20)).unwrap();
        (code, Json::parse(&String::from_utf8_lossy(&bytes)).unwrap_or(Json::Null))
    }
    fn take(&self, helper: &str, room: usize, holding: &[u64]) -> Json {
        let body = Json::obj(vec![("helper", helper.into()), ("os", "test".into()), ("arch", "none".into()), ("build", "0".into()), ("cores", 4usize.into()), ("room", room.into()), ("holding", Json::Arr(holding.iter().map(|i| Json::Num(*i as f64)).collect()))]);
        let (code, j) = self.ask(KEY, "POST", "/api/work/take", body.write().as_bytes());
        assert_eq!(code, 200, "{}", j.pretty());
        j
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

fn ids(j: &Json, list: &str) -> Vec<u64> {
    j.get(list).map(|w| w.as_arr().iter().filter_map(|x| x.get("id").or(Some(x)).and_then(|v| v.as_f64())).map(|n| n as u64).collect()).unwrap_or_default()
}

fn state_of(j: &Json) -> &str {
    j.get("state").and_then(|s| s.as_str()).unwrap_or("")
}

/// Wait for the work on the flagged board to hand out trials that get no core here, and for it to
/// have handed out all of them: on a slow machine they come one by one, so the count is taken only
/// once it has stood still for a while.
fn waiting_trials(d: &Daemon) -> usize {
    let t0 = Instant::now();
    let (mut last, mut since) = (0, Instant::now());
    loop {
        let n = d.trials().iter().filter(|j| state_of(j) == "queued").count();
        if n != last {
            (last, since) = (n, Instant::now());
        }
        if n >= 3 && since.elapsed() >= Duration::from_millis(1500) {
            return n;
        }
        assert!(t0.elapsed() < Duration::from_secs(60), "the work on the flagged board handed nothing out, or never stopped handing out: {n} queued");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The daemon's own machine is busy by day; another machine, idle at night, shows the key and
/// does the trials. The better board ends up in the daemon's store as if it had been made there.
#[test]
fn a_machine_that_lends_does_the_trials_of_a_busy_daemon() {
    let dir = boards("does", 40);
    let board = dir.join("routed.kicad_pcb");
    let read = std::fs::read(&board).unwrap();
    let before = cost_of(&board);
    let d = Daemon::start(&dir, 64.0, 12, |_| {});
    d.client().flag(&board, &[]).unwrap();
    assert_eq!(d.client().flags().unwrap().get("room").and_then(|v| v.as_f64()), Some(0.0), "the daemon's own machine has no cores to spare");
    let stop = Arc::new(AtomicBool::new(false));
    let o = lend::Options { to: d.addr(), key: KEY.into(), name: "lender".into(), jobs: Some(4), dir: dir.join("lend"), exe: Some(PathBuf::from(EXE)), gauge: Some((Some(0.0), 23)), poll: Duration::from_millis(200), ..lend::Options::new() };
    let lender = {
        let stop = stop.clone();
        std::thread::spawn(move || lend::run(&o, &stop, &|_| {}))
    };
    let f = d.settled(240);
    assert_eq!(std::fs::read(&board).unwrap(), read, "the flagged board's file is not written");
    let job = f.get("job").expect("the run that worked on it");
    assert_eq!(state_of(job), "done", "{}", job.pretty());
    let out = job.path(&["record", "outputs"]).map(|o| o.as_arr().to_vec()).unwrap_or_default();
    let sha = out.last().and_then(|o| o.get("sha256")).and_then(|v| v.as_str()).expect("a better board kept").to_string();
    let kept = dir.join("kept.kicad_pcb");
    std::fs::write(&kept, std::fs::read(service::Store { dir: dir.join("store") }.blob_path(&sha)).unwrap()).unwrap();
    assert!(cost_of(&kept).better_than(&before));
    // The daemon tells who lent, and how much of it came back.
    let all = d.client().flags().unwrap();
    let helpers = all.get("helpers").map(|h| h.as_arr().to_vec()).unwrap_or_default();
    assert_eq!(helpers.len(), 1, "{}", all.pretty());
    assert_eq!(helpers[0].get("name").and_then(|v| v.as_str()), Some("lender"));
    assert_eq!(helpers[0].get("os").and_then(|v| v.as_str()), Some(std::env::consts::OS));
    let done = helpers[0].get("done").and_then(|v| v.as_f64()).unwrap_or(0.0) as usize;
    assert!(done > 0, "{}", all.pretty());
    assert_eq!(helpers[0].get("failed").and_then(|v| v.as_f64()), Some(0.0), "{}", all.pretty());
    // The run keeps which machine did its trials, though the trials themselves are forgotten:
    // here the lender did them all. The list a page shows may leave the trials out.
    let made = job.get("shares").map(|s| s.as_arr().to_vec()).unwrap_or_default();
    assert_eq!(made.len(), 1, "{}", job.pretty());
    assert_eq!(made[0].get("machine").and_then(|v| v.as_str()), Some("lender"));
    assert_eq!(made[0].get("trials").and_then(|v| v.as_f64()), Some(done as f64));
    assert_eq!(all.get("done").and_then(|v| v.as_f64()), Some(0.0), "the daemon's own machine did none");
    assert!(all.get("host").and_then(|v| v.as_str()).is_some_and(|h| !h.is_empty()));
    let (code, top) = d.ask("", "GET", "/api/jobs?limit=100&trials=0", &[]);
    assert_eq!(code, 200);
    assert!(top.get("jobs").is_some_and(|j| !j.as_arr().is_empty() && j.as_arr().iter().all(|j| j.get("parent").and_then(|p| p.as_f64()).is_none())));
    let run = job.get("id").and_then(|v| v.as_f64()).unwrap();
    let (_, of) = d.ask("", "GET", &format!("/api/jobs?parent={run}"), &[]);
    assert!(of.get("jobs").is_some_and(|j| j.as_arr().is_empty()), "the trials of a round that is over are forgotten");
    stop.store(true, Ordering::SeqCst);
    let tally = lender.join().unwrap().unwrap();
    assert_eq!(tally.done, done);
    assert!(tally.followed.is_none());
    // Nothing of the trials is left where they were done.
    assert_eq!(std::fs::read_dir(dir.join("lend/work")).map(|d| d.count()).unwrap_or(0), 0);
}

/// Without the key nothing is handed out, and the key opens nothing but the work: a machine that
/// lends cannot start, end or forget runs.
#[test]
fn a_stranger_gets_no_work_and_the_key_opens_nothing_else() {
    let dir = boards("stranger", 30);
    let board = dir.join("routed.kicad_pcb");
    let d = Daemon::start(&dir, 64.0, 12, |_| {});
    d.client().flag(&board, &[]).unwrap();
    waiting_trials(&d);
    let body = Json::obj(vec![("helper", "stranger".into()), ("room", 4usize.into())]).write();
    for key in ["", "not-the-key-0123456789"] {
        assert_eq!(d.ask(key, "POST", "/api/work/take", body.as_bytes()).0, 403);
        assert_eq!(d.ask(key, "GET", "/api/work/1/file/0", &[]).0, 403);
        assert_eq!(d.ask(key, "POST", "/api/work/1/done?helper=stranger", b"(kicad_pcb)").0, 403);
    }
    assert!(d.trials().iter().all(|j| state_of(j) == "queued"));
    assert_eq!(d.ask(KEY, "POST", "/api/stop", &[]).0, 403);
    assert_eq!(d.ask(KEY, "POST", "/api/optimise/off", Json::obj(vec![("board", board.to_string_lossy().to_string().into())]).write().as_bytes()).0, 403);
    assert_eq!(d.ask(KEY, "POST", "/api/forget", b"{\"ids\":[1,2,3]}").0, 403);
    // A daemon whose settings name no key hands nothing out, whatever is shown.
    let other = boards("nokey", 30);
    let e = Daemon::start(&other, 64.0, 12, |o| o.helper_key = None);
    assert_eq!(e.ask(KEY, "POST", "/api/work/take", body.as_bytes()).0, 403);
    assert_eq!(e.ask("", "POST", "/api/work/take", body.as_bytes()).0, 403);
}

/// A machine takes trials and is not heard of again: they are queued again. One that gives a
/// trial back undone is not given that trial again, and what it says of a trial that is no longer
/// its own is refused.
#[test]
fn a_machine_that_goes_silent_or_fails_loses_its_trials() {
    let dir = boards("silent", 30);
    let board = dir.join("routed.kicad_pcb");
    // Long enough for a slow machine to say what it holds before the daemon takes it back.
    let d = Daemon::start(&dir, 64.0, 12, |o| o.lease = Duration::from_millis(2500));
    d.client().flag(&board, &[]).unwrap();
    let waiting = waiting_trials(&d);
    let got = d.take("ghost", 2, &[]);
    let mine = ids(&got, "work");
    assert_eq!(mine.len(), 2, "{}", got.pretty());
    // What a trial is: words with file names alone, the files by their SHA-256, the board it gives.
    let w = &got.get("work").unwrap().as_arr()[0];
    let argv: Vec<String> = w.get("argv").unwrap().as_arr().iter().map(|x| x.as_str().unwrap().to_string()).collect();
    let files: Vec<String> = w.get("files").unwrap().as_arr().iter().map(|f| f.get("name").unwrap().as_str().unwrap().to_string()).collect();
    let gives = w.get("gives").and_then(|g| g.as_str()).unwrap();
    assert!(lend::check(&argv, &files, gives).is_ok(), "{argv:?} {files:?} {gives}");
    let (code, _) = d.ask(KEY, "GET", &format!("/api/work/{}/file/0", mine[0]), &[]);
    assert_eq!(code, 200);
    let bytes = service::http_bytes(&d.addr(), "GET", &format!("/api/work/{}/file/0", mine[0]), KEY, &[], Duration::from_secs(20)).unwrap().1;
    assert_eq!(Some(service::sha256(&bytes).as_str()), w.get("files").unwrap().as_arr()[0].get("sha256").and_then(|s| s.as_str()));
    let lent = |d: &Daemon| d.trials().iter().filter(|j| state_of(j) == "running" && j.get("by").and_then(|b| b.as_str()) == Some("ghost")).count();
    assert_eq!(lent(&d), 2);
    assert_eq!(d.client().flags().unwrap().get("lent").and_then(|v| v.as_f64()), Some(2.0));
    // Silence: the daemon's clock queues them again.
    let t0 = Instant::now();
    while lent(&d) > 0 {
        assert!(t0.elapsed() < Duration::from_secs(20), "the trials of a silent machine stayed with it");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(d.trials().iter().filter(|j| state_of(j) == "queued").count(), waiting);
    assert_eq!(d.ask(KEY, "POST", &format!("/api/work/{}/done?helper=ghost&seconds=1", mine[0]), b"(kicad_pcb)").0, 404, "a board for a trial taken back is refused");
    // A machine that names what it has keeps it; what it leaves out is queued again at once.
    let got = d.take("keeper", 2, &[]);
    let kept = ids(&got, "work");
    assert_eq!(kept.len(), 2);
    std::thread::sleep(Duration::from_millis(400));
    let again = d.take("keeper", 0, &[kept[0]]);
    assert_eq!(ids(&again, "held"), vec![kept[0]]);
    assert_eq!(d.trials().iter().filter(|j| j.get("by").and_then(|b| b.as_str()) == Some("keeper")).count(), 1);
    // Given back undone: queued for the daemon's own machine, and not handed out again.
    let (code, _) = d.ask(KEY, "POST", &format!("/api/work/{}/fail?helper=keeper", kept[0]), b"no memory for it");
    assert_eq!(code, 200);
    let all = d.take("other", 200, &[]);
    assert!(!ids(&all, "work").contains(&kept[0]), "a trial given back undone was handed out again");
    assert!(ids(&all, "work").len() >= waiting - 1);
    let helpers = d.client().flags().unwrap().get("helpers").map(|h| h.as_arr().to_vec()).unwrap_or_default();
    let keeper = helpers.iter().find(|h| h.get("name").and_then(|n| n.as_str()) == Some("keeper")).expect("the machine is known");
    assert_eq!(keeper.get("failed").and_then(|v| v.as_f64()), Some(1.0));
    assert_eq!(keeper.get("said").and_then(|v| v.as_str()), Some("no memory for it"));
    // The flag off ends what is out as well.
    assert!(d.client().unflag(&board).unwrap());
    let t0 = Instant::now();
    while d.trials().iter().any(|j| matches!(state_of(j), "queued" | "running")) {
        assert!(t0.elapsed() < Duration::from_secs(30), "trials were left out after the flag was taken off");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(ids(&d.take("other", 0, &ids(&all, "work")), "held").is_empty(), "the machine is told to drop them");
}

/// A machine keeps trials and keeps saying so, and never gives a board back. The daemon, with
/// cores of its own to spare, takes them back and the work ends as if nothing had been lent.
#[test]
fn a_slow_machine_does_not_hold_up_the_work() {
    let dir = boards("slow", 40);
    let board = dir.join("routed.kicad_pcb");
    let before = cost_of(&board);
    let d = Daemon::start(&dir, 0.0, 23, |o| o.patience = Duration::from_millis(300));
    d.client().flag(&board, &[]).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let took = Arc::new(std::sync::Mutex::new(Vec::<u64>::new()));
    let slow = {
        let (stop, took, addr) = (stop.clone(), took.clone(), d.addr());
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let mut mine = took.lock().unwrap();
                let body = Json::obj(vec![("helper", "slow".into()), ("room", 3usize.into()), ("holding", Json::Arr(mine.iter().map(|i| Json::Num(*i as f64)).collect()))]);
                if let Ok((200, bytes)) = service::http_bytes(&addr, "POST", "/api/work/take", KEY, body.write().as_bytes(), Duration::from_secs(20)) {
                    let j = Json::parse(&String::from_utf8_lossy(&bytes)).unwrap_or(Json::Null);
                    mine.extend(ids(&j, "work"));
                }
                drop(mine);
                std::thread::sleep(Duration::from_millis(150));
            }
        })
    };
    let f = d.settled(240);
    stop.store(true, Ordering::SeqCst);
    slow.join().unwrap();
    assert!(!took.lock().unwrap().is_empty(), "the slow machine was given nothing: nothing was tried here");
    let job = f.get("job").expect("the run that worked on it");
    assert_eq!(state_of(job), "done", "{}", job.pretty());
    let out = job.path(&["record", "outputs"]).map(|o| o.as_arr().to_vec()).unwrap_or_default();
    let sha = out.last().and_then(|o| o.get("sha256")).and_then(|v| v.as_str()).expect("a better board kept").to_string();
    let kept = dir.join("kept.kicad_pcb");
    std::fs::write(&kept, std::fs::read(service::Store { dir: dir.join("store") }.blob_path(&sha)).unwrap()).unwrap();
    assert!(cost_of(&kept).better_than(&before));
    let helpers = d.client().flags().unwrap().get("helpers").map(|h| h.as_arr().to_vec()).unwrap_or_default();
    assert_eq!(helpers.first().and_then(|h| h.get("done")).and_then(|v| v.as_f64()), Some(0.0));
}

/// The daemon holds a pcbcraft of another build for machines of this kind. A machine that lends
/// and follows takes it in the place of its own between trials, checked by its SHA-256 and by
/// running it; one that does not follow keeps its own.
#[test]
fn a_machine_that_follows_takes_the_pcbcraft_the_daemon_holds() {
    let dir = boards("follow", 30);
    let d = Daemon::start(&dir, 64.0, 12, |_| {});
    let target = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let held = dir.join("store/builds").join(&target);
    std::fs::create_dir_all(&held).unwrap();
    // The same pcbcraft with something after it: another file, and one that still runs.
    let mut newer = std::fs::read(EXE).unwrap();
    newer.extend_from_slice(b"\n# another build\n");
    std::fs::write(held.join("pcbcraft"), &newer).unwrap();
    std::fs::write(held.join("build"), "9.9.9+test\n").unwrap();
    let own = dir.join("own");
    std::fs::create_dir_all(&own).unwrap();
    let lend = |name: &str, follow: bool| {
        let exe = own.join(name);
        std::fs::copy(EXE, &exe).unwrap();
        let o = lend::Options { to: d.addr(), key: KEY.into(), name: name.into(), follow, dir: dir.join(format!("lend-{name}")), exe: Some(exe.clone()), gauge: Some((Some(0.0), 23)), poll: Duration::from_millis(100), ..lend::Options::new() };
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = stop.clone();
            std::thread::spawn(move || lend::run(&o, &stop, &|_| {}))
        };
        (exe, stop, thread)
    };
    let (exe, _, thread) = lend("follows", true);
    let tally = thread.join().unwrap().unwrap();
    assert_eq!(tally.followed.as_deref(), Some("9.9.9+test"));
    assert_eq!(std::fs::read(&exe).unwrap(), newer, "the daemon's pcbcraft is in the place of the machine's own");
    // The command goes on as the pcbcraft it took: the same process, started again from the same
    // place. Where one process cannot become another (Windows) the command starts the new one and
    // ends, so there is no process here to watch: that way is not tried by this test.
    if cfg!(unix) {
        let cmd = own.join("command");
        std::fs::copy(EXE, &cmd).unwrap();
        let out = dir.join("command.log");
        // A file just written may still be open for writing in a process another test thread
        // forked meanwhile: Linux will not run it ("text file busy") until that one has gone.
        let mut tries = 0;
        let mut child = loop {
            let r = std::process::Command::new(&cmd)
                .args(["lend", &d.addr(), "--key", KEY, "--name", "command", "--follow", "--store"])
                .arg(dir.join("command-store"))
                .stdout(std::fs::File::create(&out).unwrap())
                .stderr(std::fs::File::create(dir.join("command.err")).unwrap())
                .spawn();
            match r {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 50 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(100));
                }
                r => break r.unwrap(),
            }
        };
        let started = |text: &str| text.lines().filter(|l| l.starts_with("lend       command:")).count();
        let until = std::time::Instant::now() + Duration::from_secs(30);
        while started(&std::fs::read_to_string(&out).unwrap_or_default()) < 2 && std::time::Instant::now() < until {
            assert!(child.try_wait().unwrap().is_none(), "the command ended: {}", std::fs::read_to_string(dir.join("command.err")).unwrap_or_default());
            std::thread::sleep(Duration::from_millis(100));
        }
        let said = std::fs::read_to_string(&out).unwrap_or_default();
        assert_eq!(started(&said), 2, "the command starts once more, as the pcbcraft it took: {said}");
        std::thread::sleep(Duration::from_millis(500));
        assert!(child.try_wait().unwrap().is_none(), "and stays at work, taking nothing a second time");
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(std::fs::read(&cmd).unwrap(), newer);
    }
    let (exe, stop, thread) = lend("stays", false);
    std::thread::sleep(Duration::from_millis(800));
    stop.store(true, Ordering::SeqCst);
    assert!(thread.join().unwrap().unwrap().followed.is_none());
    assert_eq!(std::fs::read(&exe).unwrap(), std::fs::read(EXE).unwrap());
    // A file that is not the one named is not taken.
    std::fs::write(held.join("build"), "9.9.10+test\n").unwrap();
    let (code, _) = d.ask("not-the-key-0123456789", "GET", &format!("/api/work/build/{target}"), &[]);
    assert_eq!(code, 403);
    assert_eq!(service::http_bytes(&d.addr(), "GET", &format!("/api/work/build/{target}"), KEY, &[], Duration::from_secs(20)).unwrap().1, newer);
    assert_eq!(d.ask(KEY, "GET", "/api/work/build/..", &[]).0, 404);
}
