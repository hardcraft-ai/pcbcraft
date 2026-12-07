// SPDX-License-Identifier: Apache-2.0
//! The service a long run goes through: a daemon queues the runs, and keeps of each what went
//! in, with what parameters, and what came out.

use pcbcraft::json::Json;
use pcbcraft::service::{self, Options};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const EXE: &str = env!("CARGO_BIN_EXE_pcbcraft");

#[test]
fn sha256_as_the_standard_gives_it() {
    assert_eq!(service::sha256(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(service::sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    // Two blocks, and a length that fills the first to its last byte but one.
    assert_eq!(service::sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
    assert_eq!(service::sha256(&[b'a'; 1_000_000]), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
}

/// A daemon of the test's own: its store in a folder of the test, any free port.
struct Daemon {
    dir: PathBuf,
    thread: Option<std::thread::JoinHandle<Result<(), String>>>,
}

impl Daemon {
    fn start(name: &str, capacity: usize) -> Daemon {
        let dir = std::env::temp_dir().join(format!("pcbcraft-service-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let opts = Options { listen: String::new(), capacity, hosts: Vec::new(), store: dir.join("store") };
        let thread = std::thread::spawn(move || service::run_on(listener, opts));
        let t0 = Instant::now();
        while service::client_at(&dir.join("store"), None).is_none_or(|c| c.health().is_err()) {
            assert!(t0.elapsed() < Duration::from_secs(10), "the daemon did not come up");
            std::thread::sleep(Duration::from_millis(20));
        }
        Daemon { dir, thread: Some(thread) }
    }
    fn client(&self) -> service::Client {
        service::client_at(&self.dir.join("store"), None).unwrap()
    }
    /// A made-up board in the test's folder.
    fn board(&self, name: &str, parts: usize) -> PathBuf {
        let p = self.dir.join(name);
        let made = std::process::Command::new(EXE).args(["synth", "-o"]).arg(&p).args(["--parts", &parts.to_string(), "--placed"]).env(service::NO_DAEMON_ENV, "1").output().unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        p
    }
    fn route(&self, board: &Path, out: &str, more: &[&str], attached: bool) -> u64 {
        let mut argv: Vec<String> = vec!["route".into(), board.to_string_lossy().to_string(), "-o".into(), self.dir.join(out).to_string_lossy().to_string(), "--quiet".into()];
        argv.extend(more.iter().map(|s| s.to_string()));
        self.client().submit_as(&argv, &self.dir, Path::new(EXE), attached).unwrap()
    }
    fn state(&self, id: u64) -> String {
        self.client().job(id).unwrap().get("state").and_then(|s| s.as_str()).unwrap_or("").to_string()
    }
    fn wait_for(&self, id: u64, state: &str, secs: u64) {
        let t0 = Instant::now();
        while self.state(id) != state {
            assert!(t0.elapsed() < Duration::from_secs(secs), "run {id} is {} and not {state} after {secs} s", self.state(id));
            std::thread::sleep(Duration::from_millis(50));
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

fn text(j: &Json, path: &[&str]) -> String {
    j.path(path).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

/// A route through the daemon: what it says comes back as it was said, and the run keeps the
/// board that went in, the parameters in full, the figures, and the board that came out, each
/// file by its content.
#[test]
fn a_run_keeps_what_went_in_and_what_came_out() {
    let d = Daemon::start("keeps", 2);
    let board = d.board("b.kicad_pcb", 40);
    // The project's rules beside the board are kept with it.
    std::fs::write(board.with_extension("kicad_dru"), "(version 1)\n").unwrap();
    // So is the schematic, with its other sheets.
    std::fs::write(board.with_extension("kicad_sch"), "(kicad_sch (version 20250114))\n").unwrap();
    std::fs::write(d.dir.join("supply.kicad_sch"), "(kicad_sch (version 20250114) (uuid \"1\"))\n").unwrap();
    let id = d.route(&board, "r.kicad_pcb", &["--via-cost", "3"], true);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = d.client().follow(id, &mut out, &mut err, &mut |_| {}).unwrap();
    let said = String::from_utf8_lossy(&out).to_string();
    assert_eq!(code, 0, "{said}\n{}", String::from_utf8_lossy(&err));
    assert!(said.contains("wrote ") && said.contains("check "), "{said}");

    let j = d.client().job(id).unwrap();
    assert_eq!(text(&j, &["state"]), "done");
    let inputs = j.path(&["record", "inputs"]).unwrap().as_arr();
    let role = |list: &[Json], r: &str| list.iter().find(|x| x.get("role").and_then(|v| v.as_str()) == Some(r)).cloned();
    let was = role(inputs, "board").expect("the board that went in");
    assert_eq!(text(&was, &["sha256"]), service::sha256(&std::fs::read(&board).unwrap()));
    assert!(role(inputs, "rules").is_some(), "the rules beside the board: {inputs:?}");
    assert!(role(inputs, "schematic").is_some() && role(inputs, "sheet").is_some(), "the schematic and its sheet: {inputs:?}");
    let made = role(j.path(&["record", "outputs"]).unwrap().as_arr(), "board").expect("the board that came out");
    let routed = std::fs::read(d.dir.join("r.kicad_pcb")).unwrap();
    assert_eq!(text(&made, &["sha256"]), service::sha256(&routed));
    // The store holds the file itself, under that name.
    let store = service::Store::open(&d.dir.join("store")).unwrap();
    assert_eq!(std::fs::read(store.blob_path(&text(&made, &["sha256"]))).unwrap(), routed);
    let result = &j.path(&["record", "results"]).unwrap().as_arr()[0];
    assert_eq!(text(result, &["stage"]), "route");
    assert_eq!(result.path(&["params", "via_cost"]).and_then(|v| v.as_f64()), Some(3.0), "the parameters in full");
    assert!(result.path(&["params", "grid"]).is_some() && result.path(&["metrics", "unconnected_links"]).is_some());
    // The list shows it, and the same board routed again keeps the input once.
    let again = d.route(&board, "r2.kicad_pcb", &[], false);
    assert_eq!(d.client().follow(again, &mut std::io::sink(), &mut std::io::sink(), &mut |_| {}).unwrap(), 0);
    assert_eq!(d.client().jobs(10).unwrap().len(), 2);
    let blobs = |dir: &Path| -> usize { std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| std::fs::read_dir(e.path()).map(|r| r.count()).unwrap_or(0)).sum() };
    assert_eq!(blobs(&d.dir.join("store").join("blobs")), 6, "board, rules, two sheets and two results");
}

/// Looking is free, but starting and ending runs takes the daemon's token, and a page that
/// reaches the daemon under a name of its own is turned away.
#[test]
fn a_stranger_may_look_but_not_start() {
    let d = Daemon::start("stranger", 1);
    let stranger = service::client_at(&d.dir.join("store"), Some("not the token")).unwrap();
    assert!(stranger.health().is_ok());
    let e = stranger.submit_as(&["route".to_string(), "x.kicad_pcb".to_string()], &d.dir, Path::new(EXE), false).unwrap_err();
    assert!(e.contains("token"), "{e}");
    assert!(stranger.stop().is_err());
    // Only the long commands are run at all.
    let e = d.client().submit_as(&["version".to_string()], &d.dir, Path::new(EXE), false).unwrap_err();
    assert!(e.contains("route, place and explore"), "{e}");
    let mut s = std::net::TcpStream::connect(&d.client().addr).unwrap();
    write!(s, "GET /api/health HTTP/1.1\r\nHost: elsewhere.example\r\nConnection: close\r\n\r\n").unwrap();
    let mut answer = String::new();
    s.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
}

/// With room for one, the second run waits for the first; a run that waits or runs can be ended;
/// and a run whose command went away is ended with it.
#[test]
fn runs_wait_their_turn_and_end_with_their_command() {
    let d = Daemon::start("turn", 1);
    let big = d.board("big.kicad_pcb", 900);
    let small = d.board("small.kicad_pcb", 30);
    // A long run nobody waits for, a short one behind it.
    let first = d.route(&big, "big-r.kicad_pcb", &[], false);
    let second = d.route(&small, "small-r.kicad_pcb", &[], false);
    d.wait_for(first, "running", 10);
    let j = d.client().job(second).unwrap();
    assert_eq!(text(&j, &["state"]), "queued");
    assert_eq!(j.get("ahead").and_then(|v| v.as_f64()), Some(1.0));
    // The first is ended: the second gets its turn and is done.
    assert!(d.client().cancel(first).unwrap());
    d.wait_for(first, "cancelled", 10);
    d.wait_for(second, "done", 60);
    assert!(!d.dir.join("big-r.kicad_pcb").exists(), "an ended run writes no board");

    // A run its command follows: the command goes away in the middle, and the run with it.
    let third = d.route(&big, "big-r3.kicad_pcb", &[], true);
    let mut s = std::net::TcpStream::connect(&d.client().addr).unwrap();
    write!(s, "GET /api/jobs/{third}/follow HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
    d.wait_for(third, "running", 10);
    let mut some = [0u8; 64];
    let _ = s.read(&mut some).unwrap();
    drop(s);
    d.wait_for(third, "cancelled", 15);
}
