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
        Daemon::start_as(name, capacity, |_| {})
    }
    fn start_as(name: &str, capacity: usize, set: impl FnOnce(&mut Options)) -> Daemon {
        let dir = std::env::temp_dir().join(format!("pcbcraft-service-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut opts = Options { listen: String::new(), capacity, hosts: Vec::new(), store: dir.join("store"), exe: Some(PathBuf::from(EXE)), again: vec![("route".to_string(), vec!["via-cost".to_string(), "no-axial".to_string()])], view_only: false, user_header: None, ..Options::new() };
        set(&mut opts);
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
    // The address it listens on is a name of its own.
    let addr = d.client().addr.clone();
    let mut s = std::net::TcpStream::connect(&addr).unwrap();
    write!(s, "GET /api/health HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").unwrap();
    let mut answer = String::new();
    s.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    // A second daemon for the same store is not started, whatever address it would listen on.
    let mut o = Options::new();
    o.store = d.dir.join("store");
    o.listen = "127.0.0.1:0".into();
    let e = service::run(o).unwrap_err();
    assert!(e.contains("already"), "{e}");
}

/// The store's settings file sets a daemon up the same whoever starts it; a line it does not
/// have leaves what was there.
#[test]
fn the_stores_settings_set_its_daemon_up() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-service-settings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut o = Options::new();
    o.store = dir.clone();
    let was = o.capacity;
    o.take_settings().unwrap();
    assert_eq!((o.listen.as_str(), o.hosts.len(), o.view_only), (service::DEFAULT_ADDR, 0, false));
    std::fs::write(dir.join(service::SETTINGS), r#"{"listen":"192.0.2.9:7262","hosts":["routes.example"],"view_only":true,"user_header":"X-User"}"#).unwrap();
    o.take_settings().unwrap();
    assert_eq!((o.listen.as_str(), o.hosts.clone(), o.view_only, o.user_header.as_deref(), o.capacity), ("192.0.2.9:7262", vec!["routes.example".to_string()], true, Some("X-User"), was));
    std::fs::write(dir.join(service::SETTINGS), "{ not json").unwrap();
    assert!(o.take_settings().is_err());
    let _ = std::fs::remove_dir_all(&dir);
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

/// From the daemon's page a run is made again with other parameters: on the files the first
/// run read, in the store alone. Options that name a file are not taken, nor a request that
/// comes from a page elsewhere; and the board the run wrote can be had as a picture.
#[test]
fn a_run_is_made_again_from_the_page() {
    let d = Daemon::start("again", 2);
    let board = d.board("b.kicad_pcb", 40);
    let first = d.route(&board, "r.kicad_pcb", &[], false);
    assert_eq!(d.client().follow(first, &mut std::io::sink(), &mut std::io::sink(), &mut |_| {}).unwrap(), 0);
    let post = |body: &str, origin: &str| -> (u16, Json) {
        let addr = d.client().addr;
        let mut s = std::net::TcpStream::connect(&addr).unwrap();
        write!(s, "POST /api/jobs/{first}/again HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n{origin}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        let code = answer.split_whitespace().nth(1).unwrap().parse().unwrap();
        (code, Json::parse(answer.split_once("\r\n\r\n").unwrap().1).unwrap())
    };
    // An option that would write a file somewhere, and a request from another site.
    let (code, j) = post(r#"{"options":[["svg","/tmp/x.svg"]]}"#, "");
    assert!(code == 400 && text(&j, &["error"]).contains("--svg"), "{code} {j:?}");
    assert_eq!(post(r#"{"options":[]}"#, "Origin: http://elsewhere.example\r\n").0, 403);
    // The same board with dearer vias.
    let (code, j) = post(r#"{"options":[["via-cost","6"],["no-axial",null]],"note":"dearer vias"}"#, &format!("Origin: http://{}\r\n", d.client().addr));
    assert_eq!(code, 200, "{j:?}");
    let again = j.get("id").and_then(|v| v.as_f64()).unwrap() as u64;
    assert_eq!(d.client().follow(again, &mut std::io::sink(), &mut std::io::sink(), &mut |_| {}).unwrap(), 0);
    let j = d.client().job(again).unwrap();
    assert_eq!(j.get("from").and_then(|v| v.as_f64()), Some(first as f64));
    assert_eq!(text(&j, &["note"]), "dearer vias");
    let result = &j.path(&["record", "results"]).unwrap().as_arr()[0];
    assert_eq!(result.path(&["params", "via_cost"]).and_then(|v| v.as_f64()), Some(6.0));
    assert_eq!(result.path(&["params", "axial"]).and_then(|v| v.as_bool()), Some(false));
    // It read the same board as the first, and wrote inside the store.
    let read = |j: &Json| text(&j.path(&["record", "inputs"]).unwrap().as_arr()[0], &["sha256"]);
    assert_eq!(read(&j), read(&d.client().job(first).unwrap()));
    let wrote = text(&j.path(&["record", "outputs"]).unwrap().as_arr()[0], &["path"]);
    let store = std::fs::canonicalize(d.dir.join("store")).unwrap();
    assert!(Path::new(&wrote).starts_with(&store), "{wrote}");
    assert_eq!(std::fs::read(&board).unwrap().len(), std::fs::metadata(&board).unwrap().len() as usize);
    // The picture of what it wrote.
    let mut s = std::net::TcpStream::connect(&d.client().addr).unwrap();
    write!(s, "GET /api/jobs/{again}/out.svg HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
    let mut answer = Vec::new();
    s.read_to_end(&mut answer).unwrap();
    let answer = String::from_utf8_lossy(&answer);
    assert!(answer.starts_with("HTTP/1.1 200") && answer.contains("image/svg+xml") && answer.contains("<svg"), "{}", &answer[..answer.len().min(300)]);
}

/// One request to the daemon as a page would make it: the status and the body.
fn ask(d: &Daemon, method: &str, path: &str, headers: &str, body: &str) -> (u16, Json) {
    let addr = d.client().addr;
    let mut s = std::net::TcpStream::connect(&addr).unwrap();
    write!(s, "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    let mut answer = String::new();
    s.read_to_string(&mut answer).unwrap();
    let code = answer.split_whitespace().nth(1).unwrap().parse().unwrap();
    (code, Json::parse(answer.split_once("\r\n\r\n").unwrap().1).unwrap_or(Json::Null))
}

/// Behind a proxy the daemon takes the person's name from the header it was told of, and a
/// daemon set to show only makes no run from its page.
#[test]
fn behind_a_proxy_a_run_has_a_name_and_a_show_only_daemon_makes_none() {
    let d = Daemon::start_as("proxy", 2, |o| o.user_header = Some("X-Remote-User".into()));
    let board = d.board("b.kicad_pcb", 30);
    let first = d.route(&board, "r.kicad_pcb", &[], false);
    assert_eq!(d.client().follow(first, &mut std::io::sink(), &mut std::io::sink(), &mut |_| {}).unwrap(), 0);
    let (code, j) = ask(&d, "GET", "/api/options", "", "");
    assert!(code == 200 && j.get("view_only").and_then(|v| v.as_bool()) == Some(false), "{j:?}");
    assert!(j.path(&["again", "route"]).is_some_and(|o| o.as_arr().iter().any(|x| x.as_str() == Some("via-cost"))), "{j:?}");
    let (code, j) = ask(&d, "POST", &format!("/api/jobs/{first}/again"), "X-Remote-User: ada\r\n", r#"{"options":[["via-cost","5"]]}"#);
    assert_eq!(code, 200, "{j:?}");
    let again = j.get("id").and_then(|v| v.as_f64()).unwrap() as u64;
    assert_eq!(text(&d.client().job(again).unwrap(), &["who"]), "ada");
    assert_eq!(d.client().follow(again, &mut std::io::sink(), &mut std::io::sink(), &mut |_| {}).unwrap(), 0);

    let v = Daemon::start_as("showonly", 2, |o| o.view_only = true);
    let board = v.board("b.kicad_pcb", 30);
    let first = v.route(&board, "r.kicad_pcb", &[], false);
    assert_eq!(v.client().follow(first, &mut std::io::sink(), &mut std::io::sink(), &mut |_| {}).unwrap(), 0);
    let (_, j) = ask(&v, "GET", "/api/options", "", "");
    assert_eq!(j.get("view_only").and_then(|v| v.as_bool()), Some(true));
    let (code, j) = ask(&v, "POST", &format!("/api/jobs/{first}/again"), "", r#"{"options":[]}"#);
    assert!(code >= 400 && text(&j, &["error"]).contains("only shows"), "{code} {j:?}");
    assert_eq!(v.client().jobs(100).unwrap().len(), 1);
}

/// Several placements of one design tried side by side: `queue add` leaves one run for every
/// board with the daemon as a batch, the boards they write stay in the store, and `queue take`
/// brings the one picked out of it.
#[test]
fn boards_queued_together_are_a_batch_and_one_is_taken() {
    let d = Daemon::start("batch", 2);
    std::fs::create_dir_all(d.dir.join("variants")).unwrap();
    let boards = [d.board("variants/v1.kicad_pcb", 30), d.board("variants/v2.kicad_pcb", 40)];
    let before: Vec<Vec<u8>> = boards.iter().map(|b| std::fs::read(b).unwrap()).collect();
    let run = |args: &[&str]| {
        let o = std::process::Command::new(EXE).args(args).current_dir(&d.dir).env(service::STORE_ENV, d.dir.join("store")).output().unwrap();
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
    };
    // What cannot be: a file to write to, an option the command does not have, no command.
    assert!(run(&["queue", "add", "variants", "--", "route", "-o", "x.kicad_pcb"]).1.contains("stay with the service"));
    assert!(run(&["queue", "add", "variants", "--", "route", "--via-cots", "3"]).1.contains("did you mean --via-cost"));
    assert!(!run(&["queue", "add", "variants"]).0);
    assert!(d.client().jobs(100).unwrap().is_empty());

    let (ok, said) = run(&["queue", "add", "variants", "--note", "two placements", "--", "route", "--quiet"]);
    assert!(ok && said.contains("2 run(s), #1 to #2, as batch 1"), "{said}");
    let (ok, said) = run(&["queue", "wait", "--batch", "1"]);
    assert!(ok, "{said}");
    let store = std::fs::canonicalize(d.dir.join("store")).unwrap();
    for id in [1, 2] {
        let j = d.client().job(id).unwrap();
        assert_eq!(text(&j, &["state"]), "done");
        assert_eq!(j.get("batch").and_then(|v| v.as_f64()), Some(1.0));
        assert_eq!(text(&j, &["note"]), "two placements");
        let wrote = text(&j.path(&["record", "outputs"]).unwrap().as_arr()[0], &["path"]);
        assert!(Path::new(&wrote).starts_with(&store) && wrote.ends_with(&format!("v{id}.kicad_pcb")), "{wrote}");
    }
    // The boards that were queued are as they were.
    for (b, was) in boards.iter().zip(&before) {
        assert_eq!(&std::fs::read(b).unwrap(), was);
    }
    let (ok, said) = run(&["queue", "--rank", "--batch", "1", "--json"]);
    assert!(ok && Json::parse(&said).unwrap().as_arr().len() == 2, "{said}");
    // A batch or a board is looked for in the whole store, not among the newest runs only: the
    // daemon picks them out before it counts (#23).
    let older = d.client().jobs_of(1, None, Some("v1")).unwrap();
    assert_eq!(older.len(), 1);
    assert_eq!(older[0].get("id").and_then(|v| v.as_f64()), Some(1.0), "the run of v1, though #2 is newer");
    assert_eq!(d.client().jobs_of(1, None, Some("v2.kicad_pcb")).unwrap()[0].get("id").and_then(|v| v.as_f64()), Some(2.0));
    let (ok, said) = run(&["queue", "--rank", "--board", "v1", "--json"]);
    assert!(ok && Json::parse(&said).unwrap().as_arr().len() == 1, "{said}");
    let (ok, said) = run(&["queue", "--rank", "--batch", "7"]);
    assert!(ok && said.contains("no run of batch 7"), "{said}");
    // One of them out of the store.
    let taken = d.dir.join("taken.kicad_pcb");
    let (ok, said) = run(&["queue", "take", "2", "-o", &taken.to_string_lossy()]);
    assert!(ok && std::fs::read_to_string(&taken).unwrap().contains("(segment"), "{said}");
    assert!(!run(&["queue", "take", "2"]).0);
}

/// An explore that is a run of the service leaves its branches in the same queue: each is a
/// run of its own with its board in the store, in the batch of the explore, and the explore
/// reads its results from them. Branches still on when the explore ends are ended with it.
#[test]
fn the_branches_of_an_explore_are_runs_of_their_own() {
    let d = Daemon::start("branches", 2);
    let board = d.board("b.kicad_pcb", 30);
    let explore = |out: &str, branches: &str| {
        let argv: Vec<String> = ["explore", &board.to_string_lossy(), "--branches", branches, "--keep", "2", "-o", &d.dir.join(out).to_string_lossy()].iter().map(|s| s.to_string()).collect();
        d.client().submit_as(&argv, &d.dir, Path::new(EXE), false).unwrap()
    };
    let first = explore("out", "4");
    assert_eq!(d.client().follow(first, &mut std::io::sink(), &mut std::io::sink(), &mut |_| {}).unwrap(), 0);
    // The explore took no room of its own, its four branches one core each.
    let j = d.client().job(first).unwrap();
    assert_eq!(j.get("weight").and_then(|v| v.as_f64()), Some(0.0), "{j:?}");
    let branches = d.client().batch(first).unwrap();
    assert_eq!(branches.len(), 4);
    let store = std::fs::canonicalize(d.dir.join("store")).unwrap();
    for b in &branches {
        assert_eq!(text(b, &["state"]), "done");
        assert_eq!(b.get("parent").and_then(|v| v.as_f64()), Some(first as f64));
        assert_eq!(b.get("light").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(b.get("cores").and_then(|v| v.as_f64()), Some(1.0));
        let wrote = text(&b.path(&["record", "outputs"]).unwrap().as_arr()[0], &["path"]);
        assert!(Path::new(&wrote).starts_with(&store), "{wrote}");
        assert!(b.path(&["record", "results"]).unwrap().as_arr()[0].path(&["params", "route", "via_cost"]).is_some());
    }
    // What the explore kept is what two of its branches wrote.
    let said = d.client().text(first, "out").unwrap();
    assert!(said.contains("the branches are runs of the service, batch") && said.contains("4 of 4 branches finished"), "{said}");
    let kept: Vec<Vec<u8>> = std::fs::read_dir(d.dir.join("out")).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "kicad_pcb")).map(|p| std::fs::read(p).unwrap()).collect();
    assert_eq!(kept.len(), 2);
    let made: Vec<Vec<u8>> = branches.iter().map(|b| std::fs::read(text(&b.path(&["record", "outputs"]).unwrap().as_arr()[0], &["path"])).unwrap()).collect();
    assert!(kept.iter().all(|k| made.contains(k)));

    // An explore ended while its branches are on or waiting takes them with it.
    let big = d.board("big.kicad_pcb", 150);
    let argv: Vec<String> = ["explore", &big.to_string_lossy(), "--place", "--branches", "12", "-o", &d.dir.join("out2").to_string_lossy()].iter().map(|s| s.to_string()).collect();
    let second = d.client().submit_as(&argv, &d.dir, Path::new(EXE), false).unwrap();
    let t0 = Instant::now();
    while d.client().batch(second).unwrap().len() < 12 {
        assert!(t0.elapsed() < Duration::from_secs(20), "the explore left no branches");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(d.client().cancel(second).unwrap());
    d.wait_for(second, "cancelled", 10);
    let t0 = Instant::now();
    while d.client().batch(second).unwrap().iter().any(|b| matches!(text(b, &["state"]).as_str(), "queued" | "running")) {
        assert!(t0.elapsed() < Duration::from_secs(10), "branches went on after their explore was ended");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(d.client().batch(second).unwrap().iter().any(|b| text(b, &["state"]) == "cancelled"));
}

/// The page reads the list of runs a page at a time: the newest, then those below the oldest
/// run it has, and the page itself says it is loading before anything has come.
#[test]
fn the_list_of_runs_is_read_a_page_at_a_time() {
    let d = Daemon::start("pages", 2);
    let b = d.board("b.kicad_pcb", 20);
    let ids: Vec<u64> = (0..5).map(|i| d.route(&b, &format!("r{i}.kicad_pcb"), &[], false)).collect();
    for i in &ids {
        d.wait_for(*i, "done", 60);
    }
    let page = |q: &str| -> Vec<u64> { ask(&d, "GET", &format!("/api/jobs?{q}"), "", "").1.get("jobs").map(|j| j.as_arr().iter().filter_map(|x| x.get("id").and_then(|v| v.as_f64())).map(|v| v as u64).collect()).unwrap_or_default() };
    assert_eq!(page("limit=2&trials=0"), vec![ids[4], ids[3]]);
    assert_eq!(page(&format!("limit=2&trials=0&below={}", ids[3])), vec![ids[2], ids[1]]);
    assert_eq!(page(&format!("limit=2&trials=0&below={}", ids[1])), vec![ids[0]]);
    assert_eq!(page(&format!("limit=2&below={}&board=b", ids[1])), vec![ids[0]]);

    // Read from the files, as a command does when the daemon is slow: the same runs in the same order.
    let filed = service::kept_jobs(&d.dir.join("store"), 3, &|_| true);
    let filed: Vec<u64> = filed.iter().filter_map(|j| j.get("id").and_then(|v| v.as_f64())).map(|v| v as u64).collect();
    assert_eq!(filed, page("limit=3"));

    let addr = d.client().addr;
    let mut s = std::net::TcpStream::connect(&addr).unwrap();
    write!(s, "GET / HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").unwrap();
    let mut html = String::new();
    s.read_to_string(&mut html).unwrap();
    assert!(html.contains("Loading the runs"), "the page says it is loading before the runs have come");
    assert!(html.contains("&below="), "the page asks for older runs below the oldest it has");
}
