// SPDX-License-Identifier: Apache-2.0
//! The service every long run goes through: a daemon on this machine that queues the runs,
//! gives each its share of the cores, and keeps of every run what went in (the board, the
//! schematic, the project's rules), with what parameters, and what came out (the board, the log,
//! the figures).
//!
//! A run is the pcbcraft command itself, started by the daemon where the person stands, with the
//! same words: the command line behaves as before, and a fault of the engine ends the run, not
//! the daemon. The command, finding itself inside a run (`PCBCRAFT_JOB_DIR`), tells the store
//! what it read, what it wrote and how the result measures.
//!
//! The daemon listens on this machine only. Looking is free to whoever reaches it (a proxy in
//! front decides who that is); starting a run where the person's files are takes the token that
//! only this user's commands can read.
//!
//! The store, `PCBCRAFT_SERVICE` or the data folder of the user:
//!
//! ```text
//! daemon.json            where the daemon listens, its token
//! daemon.log             what a daemon started by a command says
//! blobs/ab/abcdef…       files by the SHA-256 of their content: a thousand runs of one
//!                        schematic keep it once
//! jobs/000123/job.json   the run: command, where, state, times
//! jobs/000123/record.json  what the command told: inputs, outputs, parameters, figures
//! jobs/000123/out.txt, err.txt
//! ```

use crate::json::Json;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Where a daemon listens unless told otherwise.
pub const DEFAULT_ADDR: &str = "127.0.0.1:7262";
/// Set for a command the daemon runs: the folder of its run.
pub const JOB_DIR_ENV: &str = "PCBCRAFT_JOB_DIR";
/// Set for a command the daemon runs: the cores that are its share.
pub const CORES_ENV: &str = "PCBCRAFT_CORES";
/// Set by a person or a test: commands run where they are called, not through the daemon.
pub const NO_DAEMON_ENV: &str = "PCBCRAFT_NO_DAEMON";
/// The folder of the store, when not the user's data folder.
pub const STORE_ENV: &str = "PCBCRAFT_SERVICE";
/// The file in the store that says how its daemon is set up (`Options::take_settings`).
pub const SETTINGS: &str = "settings.json";
/// The pcbcraft the daemon of the user's own store is started with, when not the one on the path.
pub const DAEMON_EXE_ENV: &str = "PCBCRAFT_DAEMON_EXE";
/// The address of the daemon, when not the one its store names.
pub const ADDR_ENV: &str = "PCBCRAFT_DAEMON";
/// Set for a run that is one of many tried and thrown away (what the work on a flagged board
/// tries): its boards are not kept in the store, only its figures while it is looked at.
pub const BRIEF_ENV: &str = "PCBCRAFT_JOB_BRIEF";
const TOKEN_HEADER: &str = "x-pcbcraft-token";
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A file named by its name alone: no folder, nothing hidden, nothing that reads as an option.
pub fn bare(name: &str) -> bool {
    !name.is_empty() && name.len() <= 200 && !name.starts_with(['.', '-']) && !name.chars().any(|c| c == '/' || c == '\\' || c.is_control())
}

/// This pcbcraft: its version, the commit it was built from when the build told it, and `-dirty`
/// when the source had changes beside that commit. A run keeps it, so that it can be made again
/// from the same source and compared with later builds.
pub fn build() -> String {
    let dirty = if option_env!("PCBCRAFT_DIRTY").is_some_and(|d| !d.is_empty()) { "-dirty" } else { "" };
    match option_env!("PCBCRAFT_COMMIT") {
        Some(c) if !c.is_empty() => format!("{VERSION}+{}{dirty}", &c[..c.len().min(7)]),
        _ => VERSION.to_string(),
    }
}

/// A copy of this program kept in the store under its build and the hash of its bytes, for runs
/// that start later than they are asked for: they run what was asked for, not what stands at the
/// program's path by then. The copy is made once and kept.
pub fn pinned_exe(exe: &Path) -> Result<PathBuf, String> {
    let bytes = std::fs::read(exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    let dir = store_dir().join("builds").join(format!("{}-{}", build(), &sha256(&bytes)[..12]));
    let name = exe.file_name().map(|n| n.to_os_string()).unwrap_or_else(|| "pcbcraft".into());
    let at = dir.join(name);
    if !at.is_file() {
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let tmp = dir.join(".new");
        std::fs::copy(exe, &tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &at).map_err(|e| format!("{}: {e}", at.display()))?;
    }
    Ok(at)
}

/// The commit this pcbcraft was built from, whole, when the build told it.
pub fn commit() -> Option<&'static str> {
    option_env!("PCBCRAFT_COMMIT").filter(|c| !c.is_empty())
}

/// The commands that go through the daemon: the long ones, whose parameters are worth keeping.
pub fn queued_command(argv: &[String]) -> bool {
    let long = |c: &str| matches!(c, "route" | "place" | "explore");
    match argv.first().map(String::as_str) {
        Some("try") => argv[1..].iter().find(|w| !w.starts_with('-')).is_some_and(|c| long(c)),
        // The work on a flagged board and each thing it tries, not the flagging itself.
        Some("optimise") => argv[1..].iter().any(|w| w == "--run" || w == "--trial"),
        Some(c) => long(c),
        None => false,
    }
}

// ---------------------------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------------------------

/// The folder of the store.
pub fn store_dir() -> PathBuf {
    if let Ok(d) = std::env::var(STORE_ENV) {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    let home: PathBuf = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| ".".into()).into();
    if cfg!(target_os = "macos") {
        return home.join("Library/Application Support/pcbcraft/service");
    }
    if cfg!(windows) {
        if let Ok(d) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(d).join("pcbcraft").join("service");
        }
    }
    match std::env::var("XDG_DATA_HOME") {
        Ok(d) if !d.is_empty() => PathBuf::from(d).join("pcbcraft/service"),
        _ => home.join(".local/share/pcbcraft/service"),
    }
}

#[derive(Clone)]
pub struct Store {
    pub dir: PathBuf,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Store, String> {
        for d in [dir.to_path_buf(), dir.join("blobs"), dir.join("jobs")] {
            std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        Ok(Store { dir: dir.to_path_buf() })
    }

    pub fn job_dir(&self, id: u64) -> PathBuf {
        self.dir.join("jobs").join(format!("{id:06}"))
    }

    pub fn blob_path(&self, sha: &str) -> PathBuf {
        self.dir.join("blobs").join(&sha[..2.min(sha.len())]).join(sha)
    }

    /// Keep these bytes; their name in the store.
    pub fn put(&self, bytes: &[u8]) -> Result<String, String> {
        let sha = sha256(bytes);
        let to = self.blob_path(&sha);
        if !to.exists() {
            let dir = to.parent().unwrap_or(&self.dir).to_path_buf();
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            let tmp = dir.join(format!("{sha}.{}.tmp", std::process::id()));
            std::fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
            std::fs::rename(&tmp, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        }
        Ok(sha)
    }

    /// The numbers of the runs kept, the newest first.
    pub fn ids(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = std::fs::read_dir(self.dir.join("jobs"))
            .map(|r| r.filter_map(|e| e.ok()).filter_map(|e| e.file_name().to_string_lossy().parse().ok()).collect())
            .unwrap_or_default();
        ids.sort_unstable_by(|a, b| b.cmp(a));
        ids
    }

    fn read_json(&self, path: &Path) -> Option<Json> {
        Json::parse(&std::fs::read_to_string(path).ok()?).ok()
    }

    fn job(&self, id: u64) -> Option<Job> {
        Job::from_json(&self.read_json(&self.job_dir(id).join("job.json"))?)
    }

    /// A run as it is kept: the job with what its command told under `record`.
    pub fn job_json(&self, id: u64) -> Option<Json> {
        let dir = self.job_dir(id);
        let mut j = self.read_json(&dir.join("job.json"))?;
        if let Some(r) = self.read_json(&dir.join("record.json")) {
            j.set("record", r);
        }
        Some(j)
    }
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// SHA-256 of the bytes, in hex (FIPS 180-4).
pub fn sha256(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let block = |h: &mut [u32; 8], b: &[u8; 64]| {
        let mut w = [0u32; 64];
        for (i, c) in b.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*c);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = *h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    };
    let (blocks, rest) = data.as_chunks::<64>();
    for b in blocks {
        block(&mut h, b);
    }
    let mut tail = rest.to_vec();
    tail.push(0x80);
    while tail.len() % 64 != 56 {
        tail.push(0);
    }
    tail.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for b in tail.as_chunks::<64>().0 {
        block(&mut h, b);
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

// ---------------------------------------------------------------------------------------------
// What a command inside a run tells the store
// ---------------------------------------------------------------------------------------------

static RECORD: Mutex<()> = Mutex::new(());

/// The folder of the run this command is, when the daemon started it.
pub fn job_dir() -> Option<PathBuf> {
    std::env::var_os(JOB_DIR_ENV).filter(|d| !d.is_empty()).map(PathBuf::from)
}

/// Change the record of this run. Nothing is done outside a run, and nothing here fails the
/// command: the record is beside the work, not part of it. The record is read anew each time:
/// a command that runs another (try) shares the run with it.
fn with_record(change: impl FnOnce(&Store, &mut Json)) {
    let Some(dir) = job_dir() else { return };
    let Some(store) = dir.parent().and_then(|p| p.parent()).map(|d| Store { dir: d.to_path_buf() }) else { return };
    let Ok(_one) = RECORD.lock() else { return };
    let file = dir.join("record.json");
    let mut j = store.read_json(&file).unwrap_or_else(|| Json::obj(vec![("inputs", Json::Arr(Vec::new())), ("outputs", Json::Arr(Vec::new())), ("results", Json::Arr(Vec::new()))]));
    change(&store, &mut j);
    let _ = write_atomic(&file, &j.pretty());
}

fn kept(store: &Store, role: &str, path: &Path) -> Option<Json> {
    let bytes = std::fs::read(path).ok()?;
    let sha = store.put(&bytes).ok()?;
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    Some(Json::obj(vec![("role", role.into()), ("path", abs.to_string_lossy().to_string().into()), ("sha256", sha.into()), ("bytes", bytes.len().into())]))
}

fn push(j: &mut Json, list: &str, item: Json) {
    if let Json::Obj(v) = j {
        if let Some((_, Json::Arr(a))) = v.iter_mut().find(|(k, _)| k == list) {
            // The same file told again (a board written twice) takes the place of the first.
            let path = item.get("path").and_then(|p| p.as_str()).map(str::to_string);
            if let Some(old) = a.iter_mut().find(|x| path.is_some() && x.get("path").and_then(|p| p.as_str()) == path.as_deref() && x.get("role") == item.get("role")) {
                *old = item;
            } else {
                a.push(item);
            }
        }
    }
}

fn brief() -> bool {
    std::env::var_os(BRIEF_ENV).is_some_and(|v| !v.is_empty())
}

/// The board a command works on: it is kept as it was read, with the project's rules, classes
/// and schematic sheets beside it. Told once a run.
pub fn note_input(board: &Path) {
    if brief() {
        return;
    }
    with_record(|store, j| {
        if !j.get("inputs").is_some_and(|i| i.as_arr().is_empty()) {
            return;
        }
        if let Some(k) = kept(store, "board", board) {
            push(j, "inputs", k);
        }
        for (role, ext) in [("project", "kicad_pro"), ("rules", "kicad_dru"), ("classes", "classes.json"), ("schematic", "kicad_sch")] {
            let f = board.with_extension(ext);
            if f.is_file() {
                if let Some(k) = kept(store, role, &f) {
                    push(j, "inputs", k);
                }
            }
        }
        // The other sheets of the schematic lie beside the first.
        let root = board.with_extension("kicad_sch");
        let dir = board.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let mut sheets: Vec<PathBuf> = std::fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "kicad_sch") && *p != root).collect()).unwrap_or_default();
        sheets.sort();
        for s in sheets.iter().take(200) {
            if let Some(k) = kept(store, "sheet", s) {
                push(j, "inputs", k);
            }
        }
    });
}

/// A board the command wrote.
pub fn note_output(board: &Path) {
    if brief() {
        return;
    }
    with_record(|store, j| {
        if let Some(k) = kept(store, "board", board) {
            push(j, "outputs", k);
        }
    });
}

/// How a stage ended: its parameters in full and the figures of the board it left.
pub fn note_result(stage: &str, params: &Json, metrics: &Json) {
    with_record(|_, j| {
        if let Json::Obj(v) = j {
            if let Some((_, Json::Arr(a))) = v.iter_mut().find(|(k, _)| k == "results") {
                a.push(Json::obj(vec![("stage", stage.into()), ("params", params.clone()), ("metrics", metrics.clone())]));
            }
        }
    });
}

/// The cores that are this run's share, when the daemon gave one.
pub fn cores() -> Option<usize> {
    std::env::var(CORES_ENV).ok()?.parse::<usize>().ok().filter(|n| *n > 0)
}

// ---------------------------------------------------------------------------------------------
// The database: the runs also in PostgreSQL, through pcbcraft-store
// ---------------------------------------------------------------------------------------------

/// The database the runs are kept in besides the files: a `postgresql://` address, or `files`.
pub const DB_ENV: &str = "PCBCRAFT_DB";
/// The pcbcraft-store program, when it is not beside this pcbcraft nor on the path.
pub const STORE_EXE_ENV: &str = "PCBCRAFT_STORE";

/// The database set for a store: `PCBCRAFT_DB`, else `db` in the store's settings.json.
pub fn db_address(store: &Path) -> Option<String> {
    match std::env::var(DB_ENV) {
        Ok(a) if a == "files" => None,
        Ok(a) if !a.is_empty() => Some(a),
        _ => Json::parse(&std::fs::read_to_string(store.join(SETTINGS)).ok()?).ok()?.get("db")?.as_str().filter(|a| !a.is_empty()).map(str::to_string),
    }
}

/// pcbcraft-store: named by `PCBCRAFT_STORE`, else beside this pcbcraft, else on the path. The
/// engine has no dependencies; speaking to PostgreSQL takes some, so that is a program of its own.
pub fn store_exe() -> Option<PathBuf> {
    program_beside("pcbcraft-store", STORE_EXE_ENV)
}

/// A program that comes with this one: named by the environment variable, else beside this
/// pcbcraft, else on the path.
pub fn program_beside(name: &str, env: &str) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(env).filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let me = std::env::current_exe().ok();
    let beside = |p: &Path| p.parent().map(|d| d.join(&name)).filter(|f| f.is_file());
    me.as_deref()
        .and_then(beside)
        .or_else(|| me.as_deref().and_then(|p| std::fs::canonicalize(p).ok()).as_deref().and_then(beside))
        .or_else(|| std::env::var_os("PATH").and_then(|path| std::env::split_paths(&path).map(|d| d.join(&name)).find(|f| f.is_file())))
}

/// The environment pcbcraft-store is run in: the store whose settings it reads, and the name of
/// this machine, which the runs are kept under.
pub fn store_env(c: &mut Command, store: &Path) {
    c.env(STORE_ENV, store).env("PCBCRAFT_HOST", host());
}

/// The database of this machine's service for a command (`pcbcraft release`, `pcbcraft db`):
/// None when none is set, an error when one is set and pcbcraft-store is not to be found.
pub fn db_for_command() -> Option<Result<Db, String>> {
    let store = store_dir();
    db_address(&store)?;
    Some(store_exe().map(|exe| Db::new(exe, &store)).ok_or_else(|| "a database is set, but pcbcraft-store is neither beside pcbcraft nor on the path (PCBCRAFT_STORE names it)".to_string()))
}

struct Pipe {
    child: Child,
    stdin: std::process::ChildStdin,
    lines: std::sync::mpsc::Receiver<String>,
}

/// pcbcraft-store kept running, asked one line of JSON at a time. A fault of it or of the
/// database fails the question, never the daemon: the files are the store still.
pub struct Db {
    exe: PathBuf,
    store: PathBuf,
    pipe: Option<Pipe>,
    /// After a fault it is not started again at once.
    rest_until: Option<Instant>,
}

impl Db {
    pub fn new(exe: PathBuf, store: &Path) -> Db {
        Db { exe, store: store.to_path_buf(), pipe: None, rest_until: None }
    }

    fn start(&mut self) -> Result<&mut Pipe, String> {
        if self.pipe.is_none() {
            if self.rest_until.is_some_and(|t| Instant::now() < t) {
                return Err("the database failed a moment ago".into());
            }
            let mut c = Command::new(&self.exe);
            c.arg("serve").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
            store_env(&mut c, &self.store);
            let mut child = c.spawn().map_err(|e| format!("{}: {e}", self.exe.display()))?;
            let stdin = child.stdin.take().ok_or("no pipe to pcbcraft-store")?;
            let out = child.stdout.take().ok_or("no pipe from pcbcraft-store")?;
            let (tx, lines) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                for l in BufReader::new(out).lines() {
                    let Ok(l) = l else { break };
                    if tx.send(l).is_err() {
                        break;
                    }
                }
            });
            self.pipe = Some(Pipe { child, stdin, lines });
        }
        Ok(self.pipe.as_mut().unwrap())
    }

    fn drop_pipe(&mut self) {
        if let Some(mut p) = self.pipe.take() {
            let _ = p.child.kill();
            let _ = p.child.wait();
        }
        self.rest_until = Some(Instant::now() + Duration::from_secs(30));
    }

    /// One question; the answer, or why there is none.
    pub fn ask(&mut self, req: &Json, wait: Duration) -> Result<Json, String> {
        let p = self.start()?;
        let sent = writeln!(p.stdin, "{}", req.write()).and_then(|_| p.stdin.flush());
        let got = match sent {
            Ok(()) => p.lines.recv_timeout(wait).map_err(|e| match e {
                std::sync::mpsc::RecvTimeoutError::Timeout => format!("no answer in {} s", wait.as_secs()),
                std::sync::mpsc::RecvTimeoutError::Disconnected => "pcbcraft-store ended".to_string(),
            }),
            Err(e) => Err(format!("pcbcraft-store: {e}")),
        };
        let line = match got {
            Ok(l) => l,
            Err(e) => {
                self.drop_pipe();
                return Err(e);
            }
        };
        let ans = Json::parse(&line).map_err(|e| format!("pcbcraft-store answered what is not JSON: {e}"))?;
        if ans.get("ok").and_then(|v| v.as_bool()) == Some(true) {
            Ok(ans)
        } else {
            Err(ans.get("error").and_then(|v| v.as_str()).unwrap_or("pcbcraft-store failed").to_string())
        }
    }
}

/// What the daemon tells the database, in order, by a thread of its own: a run is never kept
/// waiting for it. What does not get there is in the files, and `pcbcraft db import` (which the
/// daemon also does as it starts) takes it in later.
fn db_writer(mut db: Db, rx: std::sync::mpsc::Receiver<Json>, store: PathBuf) {
    let mut down = false;
    // Into the daemon's log, which a daemon started by a command also writes its errors to.
    let say = |m: &str| {
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(store.join("daemon.log")).and_then(|mut f| writeln!(f, "{} database: {m}", now()));
    };
    // What the files have and the database not: runs while the daemon was away, or the database.
    match db.ask(&Json::obj(vec![("op", "import".into())]), Duration::from_secs(300)) {
        Ok(a) => say(&format!("{} runs read from the files, {} written", a.get("runs").and_then(|v| v.as_f64()).unwrap_or(0.0), a.get("written").and_then(|v| v.as_f64()).unwrap_or(0.0))),
        Err(e) => {
            say(&format!("{e}; the runs are kept in the files, and taken in when the database answers again"));
            down = true;
        }
    }
    for req in rx {
        match db.ask(&req, Duration::from_secs(20)) {
            Ok(_) if down => {
                down = false;
                say("answers again; the runs it missed are taken in from the files");
                let _ = db.ask(&Json::obj(vec![("op", "import".into())]), Duration::from_secs(300));
            }
            Ok(_) => {}
            Err(e) if !down => {
                down = true;
                say(&format!("{e}; the runs are kept in the files, and taken in when the database answers again"));
            }
            Err(_) => {}
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The daemon
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
    /// The daemon went away while the run was on.
    Lost,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Queued => "queued",
            State::Running => "running",
            State::Done => "done",
            State::Failed => "failed",
            State::Cancelled => "cancelled",
            State::Lost => "lost",
        }
    }
    fn of(s: &str) -> State {
        match s {
            "queued" => State::Queued,
            "running" => State::Running,
            "done" => State::Done,
            "failed" => State::Failed,
            "cancelled" => State::Cancelled,
            _ => State::Lost,
        }
    }
    pub fn over(self) -> bool {
        !matches!(self, State::Queued | State::Running)
    }
}

#[derive(Clone, Debug)]
pub struct Job {
    pub id: u64,
    pub argv: Vec<String>,
    pub cwd: String,
    pub exe: String,
    pub who: String,
    /// The command that asked waits for it: when that one goes away, the run is ended.
    pub attached: bool,
    pub state: State,
    pub exit: Option<i32>,
    pub queued: String,
    pub started: Option<String>,
    pub ended: Option<String>,
    pub seconds: Option<f64>,
    /// How much of the daemon's room the run takes, and the cores that became its share.
    pub weight: usize,
    pub cores: usize,
    pub version: String,
    /// The run this one was made from on the daemon's page, with other parameters.
    pub from: Option<u64>,
    pub note: String,
    /// The runs queued together with `pcbcraft queue add` share the number of their first; the
    /// branches of an explore share the number of the explore.
    pub batch: Option<u64>,
    /// The run that made this one (a branch of an explore): when that run ends, so does this.
    pub parent: Option<u64>,
    /// A run on one core (a branch): two of them take the room of one other run.
    pub light: bool,
    /// Work on a flagged board (`pcbcraft optimise`): it has the cores nobody else needs, at
    /// the lowest priority, and no other run waits for it.
    pub idle: bool,
    /// A run left for the machine's spare time (`pcbcraft queue add --idle`): one core, the
    /// lowest priority, only while the hour's share of the cores is free, as the work on a
    /// flagged board; but kept, every one, as any other run is.
    pub background: bool,
    /// The files in its folder the run reads and the one it writes there, when the run that made
    /// it named them: such a run another machine may do (`pcbcraft lend`).
    pub needs: Vec<String>,
    pub gives: Option<String>,
    /// The machine that does it, when that is not this one.
    pub by: Option<String>,
    /// The machines that did the runs this one made (the trials of the work on a flagged
    /// board): how many each did and the seconds they took. The trials themselves are forgotten
    /// when their round is over; this stays.
    pub shares: Vec<(String, usize, f64)>,
}

impl Job {
    pub fn to_json(&self) -> Json {
        let opt = |s: &Option<String>| s.clone().map(Json::Str).unwrap_or(Json::Null);
        Json::obj(vec![
            ("id", (self.id as usize).into()),
            ("argv", Json::Arr(self.argv.iter().map(|s| s.as_str().into()).collect())),
            ("cwd", self.cwd.as_str().into()),
            ("exe", self.exe.as_str().into()),
            ("who", self.who.as_str().into()),
            ("attached", self.attached.into()),
            ("state", self.state.name().into()),
            ("exit", self.exit.map(|c| Json::Num(c as f64)).unwrap_or(Json::Null)),
            ("queued", self.queued.as_str().into()),
            ("started", opt(&self.started)),
            ("ended", opt(&self.ended)),
            ("seconds", self.seconds.map(Json::Num).unwrap_or(Json::Null)),
            ("weight", self.weight.into()),
            ("cores", self.cores.into()),
            ("version", self.version.as_str().into()),
            ("from", self.from.map(|n| Json::Num(n as f64)).unwrap_or(Json::Null)),
            ("note", self.note.as_str().into()),
            ("batch", self.batch.map(|n| Json::Num(n as f64)).unwrap_or(Json::Null)),
            ("parent", self.parent.map(|n| Json::Num(n as f64)).unwrap_or(Json::Null)),
            ("light", self.light.into()),
            ("idle", self.idle.into()),
            ("background", self.background.into()),
            ("needs", Json::Arr(self.needs.iter().map(|s| s.as_str().into()).collect())),
            ("gives", opt(&self.gives)),
            ("by", opt(&self.by)),
            (
                "shares",
                Json::Arr(self.shares.iter().map(|(m, n, s)| Json::obj(vec![("machine", m.as_str().into()), ("trials", (*n).into()), ("seconds", Json::Num((s * 10.0).round() / 10.0))])).collect()),
            ),
        ])
    }

    pub fn from_json(j: &Json) -> Option<Job> {
        let s = |k: &str| j.get(k).and_then(|v| v.as_str()).map(str::to_string);
        let n = |k: &str| j.get(k).and_then(|v| v.as_f64());
        Some(Job {
            id: n("id")? as u64,
            argv: j.get("argv")?.as_arr().iter().filter_map(|x| x.as_str()).map(str::to_string).collect(),
            cwd: s("cwd")?,
            exe: s("exe")?,
            who: s("who").unwrap_or_default(),
            attached: j.get("attached").and_then(|v| v.as_bool()).unwrap_or(false),
            state: State::of(&s("state")?),
            exit: n("exit").map(|c| c as i32),
            queued: s("queued").unwrap_or_default(),
            started: s("started"),
            ended: s("ended"),
            seconds: n("seconds"),
            weight: n("weight").unwrap_or(1.0) as usize,
            cores: n("cores").unwrap_or(1.0) as usize,
            version: s("version").unwrap_or_default(),
            from: n("from").map(|x| x as u64),
            note: s("note").unwrap_or_default(),
            batch: n("batch").map(|x| x as u64),
            parent: n("parent").map(|x| x as u64),
            light: j.get("light").and_then(|v| v.as_bool()).unwrap_or(false),
            idle: j.get("idle").and_then(|v| v.as_bool()).unwrap_or(false),
            background: j.get("background").and_then(|v| v.as_bool()).unwrap_or(false),
            needs: j.get("needs").map(|a| a.as_arr().iter().filter_map(|x| x.as_str()).map(str::to_string).collect()).unwrap_or_default(),
            gives: s("gives"),
            by: s("by"),
            shares: j
                .get("shares")
                .map(|a| a.as_arr().iter().filter_map(|x| Some((x.get("machine")?.as_str()?.to_string(), x.get("trials")?.as_f64()? as usize, x.get("seconds").and_then(|v| v.as_f64()).unwrap_or(0.0)))).collect())
                .unwrap_or_default(),
        })
    }
}

pub struct Options {
    pub listen: String,
    /// How many runs side by side: the room the weights of the running ones may fill.
    pub capacity: usize,
    /// Names the daemon answers to besides this machine's own, when a proxy stands in front.
    pub hosts: Vec<String>,
    pub store: PathBuf,
    /// The pcbcraft the daemon runs for its own needs (pictures, runs asked from the page):
    /// itself, unless a test says otherwise.
    pub exe: Option<PathBuf>,
    /// The commands a run may be made again with from the page, each with the options the page
    /// may set: none that names a file.
    pub again: Vec<(String, Vec<String>)>,
    /// The page shows, and starts nothing.
    pub view_only: bool,
    /// The header a proxy in front names the person with.
    pub user_header: Option<String>,
    /// When flagged boards get the spare cores, and what share of them.
    pub hours: crate::optimise::Hours,
    /// The load of the machine and the hour, when a test says them instead of the machine.
    pub gauge: Option<(Option<f64>, u32)>,
    /// How long a flagged board's file must have been left alone before work on it starts:
    /// someone changing it step by step is not followed step by step.
    pub settle: Duration,
    /// The key other machines show to take trials of the work on flagged boards from this
    /// daemon (`pcbcraft lend`). Without one nothing is handed out.
    pub helper_key: Option<String>,
    /// How long a machine that took a trial may stay silent before the trial is queued again.
    pub lease: Duration,
    /// How long a trial may be away at the least before it is taken back to be done here.
    pub patience: Duration,
}

impl Options {
    pub fn new() -> Options {
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        Options { listen: DEFAULT_ADDR.into(), capacity: cores.div_ceil(2).max(1), hosts: Vec::new(), store: store_dir(), exe: None, again: Vec::new(), view_only: false, user_header: None, hours: crate::optimise::Hours::default(), gauge: None, settle: Duration::from_secs(20), helper_key: None, lease: Duration::from_secs(30), patience: Duration::from_secs(15) }
    }

    /// Take what the store's `settings.json` says of how its daemon is set up: `listen`
    /// (address:port), `hosts` (the names a proxy in front uses), `jobs` (runs side by side),
    /// `view_only`, `user_header`, `optimise` (the hours and shares for flagged boards: `night`
    /// as 22-7, `night_share`, `day_share`, and `away_min`: nothing of it while a key or the mouse
    /// was touched within so many minutes), `helpers` (`key`: what a machine that lends its
    /// cores shows). A daemon then is the same whoever starts it: the person, the
    /// machine at login, or a command that found none running. What the command line says is
    /// set after this and wins.
    pub fn take_settings(&mut self) -> Result<(), String> {
        let file = self.store.join(SETTINGS);
        let Ok(text) = std::fs::read_to_string(&file) else { return Ok(()) };
        let j = Json::parse(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        if let Some(l) = j.get("listen").and_then(|v| v.as_str()).filter(|l| !l.is_empty()) {
            self.listen = l.to_string();
        }
        if let Some(h) = j.get("hosts") {
            self.hosts = h.as_arr().iter().filter_map(|x| x.as_str().map(String::from)).collect();
        }
        if let Some(n) = j.get("jobs").and_then(|v| v.as_f64()) {
            self.capacity = (n as usize).max(1);
        }
        if let Some(v) = j.get("view_only").and_then(|v| v.as_bool()) {
            self.view_only = v;
        }
        if let Some(u) = j.get("user_header").and_then(|v| v.as_str()).filter(|u| !u.is_empty()) {
            self.user_header = Some(u.to_string());
        }
        if let Some(o) = j.get("optimise") {
            self.hours = crate::optimise::Hours::from_json(o).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        if let Some(k) = j.get("helpers").and_then(|h| h.get("key")).and_then(|v| v.as_str()).filter(|k| !k.is_empty()) {
            if k.len() < 16 {
                return Err(format!("{}: helpers.key is the only thing between this daemon and a stranger: 16 characters at the least", file.display()));
            }
            self.helper_key = Some(k.to_string());
        }
        Ok(())
    }
}

impl Default for Options {
    fn default() -> Options {
        Options::new()
    }
}

struct Live {
    child: Option<Child>,
    env: Vec<(String, String)>,
    /// Someone is, or was, following an attached run.
    followed: bool,
    since: Instant,
    cancel: bool,
}

/// A board flagged to be made better in the machine's spare time (`pcbcraft optimise BOARD`).
#[derive(Clone, Debug)]
pub struct Flag {
    pub board: String,
    pub cwd: String,
    pub who: String,
    pub since: String,
    /// The words the work is started with after the board (its weights), as they were given.
    pub words: Vec<String>,
    /// The run that works on it now.
    pub run: Option<u64>,
    /// The last run that ended, and the board (by its SHA-256) that run had read: while the
    /// file is still that one there is nothing more to try.
    pub last: Option<u64>,
    pub settled: Option<String>,
    /// The file as it was last looked at (size, time) and its SHA-256: not kept in the store.
    pub seen: Option<(u64, Option<std::time::SystemTime>, String)>,
}

impl Flag {
    /// The name of its file in the store: the board's own name and a little of its path's hash.
    pub fn key(board: &str) -> String {
        let stem: String = Path::new(board).file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(40).collect();
        format!("{stem}-{}", &sha256(board.as_bytes())[..10])
    }

    pub fn to_json(&self) -> Json {
        let num = |n: Option<u64>| n.map(|n| Json::Num(n as f64)).unwrap_or(Json::Null);
        Json::obj(vec![
            ("board", self.board.as_str().into()),
            ("cwd", self.cwd.as_str().into()),
            ("who", self.who.as_str().into()),
            ("since", self.since.as_str().into()),
            ("words", Json::Arr(self.words.iter().map(|w| w.as_str().into()).collect())),
            ("run", num(self.run)),
            ("last", num(self.last)),
            ("settled", self.settled.clone().map(Json::Str).unwrap_or(Json::Null)),
        ])
    }

    pub fn from_json(j: &Json) -> Option<Flag> {
        let s = |k: &str| j.get(k).and_then(|v| v.as_str()).map(str::to_string);
        let n = |k: &str| j.get(k).and_then(|v| v.as_f64()).map(|x| x as u64);
        Some(Flag {
            board: s("board")?,
            cwd: s("cwd").unwrap_or_default(),
            who: s("who").unwrap_or_default(),
            since: s("since").unwrap_or_default(),
            words: j.get("words").map(|a| a.as_arr().iter().filter_map(|x| x.as_str()).map(str::to_string).collect()).unwrap_or_default(),
            run: n("run"),
            last: n("last"),
            settled: s("settled"),
            seen: None,
        })
    }
}

/// A file's size, its time and the SHA-256 it had then.
type Stamped = (u64, Option<std::time::SystemTime>, String);

/// A machine that lends its spare cores (`pcbcraft lend`), as it last told of itself.
struct Helper {
    os: String,
    arch: String,
    build: String,
    cores: usize,
    seen: Instant,
    done: usize,
    failed: usize,
    /// Why the last trial it gave back undone was not done.
    said: String,
}

/// The name of the board file a run read: from its record, else the first word of its command
/// that is not an option.
pub fn board_of(j: &Json) -> String {
    let argv: Vec<&str> = j.get("argv").map(|a| a.as_arr().iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
    j.get("record")
        .and_then(|r| r.get("inputs"))
        .and_then(|i| i.as_arr().iter().find(|x| x.get("role").and_then(|r| r.as_str()) == Some("board")))
        .and_then(|b| b.get("path"))
        .and_then(|p| p.as_str())
        .or_else(|| argv.iter().skip(1).find(|w| !w.starts_with('-')).copied())
        .map(|p| Path::new(p).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string()))
        .unwrap_or_default()
}

/// A board's file as the daemon is to find it: the daemon does not stand where the command does.
fn here(board: &Path) -> String {
    let whole = if board.is_absolute() { board.to_path_buf() } else { std::env::current_dir().map(|d| d.join(board)).unwrap_or_else(|_| board.to_path_buf()) };
    whole.to_string_lossy().to_string()
}

/// What this machine is called, among the machines that lend to it.
pub fn host() -> &'static str {
    static HOST: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HOST.get_or_init(crate::lend::host)
}

struct Inner {
    jobs: BTreeMap<u64, Job>,
    live: HashMap<u64, Live>,
    next: u64,
    stop: bool,
    flags: BTreeMap<String, Flag>,
    /// The trials other machines have: since when, and when the machine was last heard of.
    lent: HashMap<u64, (Instant, Instant)>,
    helpers: BTreeMap<String, Helper>,
    /// The trials this machine did itself, since the daemon started.
    own: usize,
}

struct Shared {
    store: Store,
    opts: Options,
    addr: String,
    token: String,
    exe: Option<(PathBuf, u64, Option<std::time::SystemTime>)>,
    inner: Mutex<Inner>,
    /// One picture is drawn at a time.
    drawing: Mutex<()>,
    /// The load of the machine and the hour by its clock, asked every few seconds.
    gauge: Mutex<Option<(Instant, Option<f64>, u32)>>,
    /// The SHA-256 of the files trials read, by the file's size and time.
    shas: Mutex<HashMap<PathBuf, Stamped>>,
    /// The database, when one is set: what is told to it, and what the page asks of it.
    db_tell: Option<Mutex<std::sync::mpsc::Sender<Json>>>,
    db_ask: Option<Mutex<Db>>,
}

fn random_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    // Each RandomState is keyed from the system's randomness.
    (0..4)
        .map(|i| {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u64(i ^ std::process::id() as u64);
            format!("{:016x}", h.finish())
        })
        .collect()
}

fn exe_stamp() -> Option<(PathBuf, u64, Option<std::time::SystemTime>)> {
    let p = std::env::current_exe().ok()?;
    let m = std::fs::metadata(&p).ok()?;
    Some((p, m.len(), m.modified().ok()))
}

fn now() -> String {
    crate::project::now_iso()
}

impl Shared {
    fn save(&self, job: &Job) {
        let dir = self.store.job_dir(job.id);
        let _ = std::fs::create_dir_all(&dir);
        let j = job.to_json();
        let _ = write_atomic(&dir.join("job.json"), &j.pretty());
        // The trials of the work on a flagged board are many and soon forgotten: not kept there.
        if let (Some(tell), false) = (&self.db_tell, job.idle && job.light && !job.background) {
            let record = self.store.read_json(&dir.join("record.json")).unwrap_or(Json::Null);
            if let Ok(t) = tell.lock() {
                let _ = t.send(Json::obj(vec![("op", "put".into()), ("job", j), ("record", record)]));
            }
        }
    }

    /// The runs of this machine as the database has them, or None when there is none to ask or
    /// it does not answer (the files are asked then).
    fn db_jobs(&self, limit: usize, batch: Option<f64>, parent: Option<u64>, trials: bool, board: Option<&str>, below: Option<u64>) -> Option<Vec<Json>> {
        let mut db = self.db_ask.as_ref()?.lock().ok()?;
        let num = |n: Option<f64>| n.map(Json::Num).unwrap_or(Json::Null);
        let req = Json::obj(vec![
            ("op", "jobs".into()),
            ("limit", limit.into()),
            ("batch", num(batch)),
            ("parent", num(parent.map(|p| p as f64))),
            ("trials", trials.into()),
            ("board", board.map(Json::str).unwrap_or(Json::Null)),
            ("below", num(below.map(|b| b as f64))),
        ]);
        let ans = db.ask(&req, Duration::from_secs(5)).ok()?;
        Some(ans.get("jobs")?.as_arr().to_vec())
    }

    /// The daemon's own binary was replaced on disk since it started.
    fn stale(&self) -> bool {
        self.exe.as_ref().is_some_and(|(p, len, time)| std::fs::metadata(p).map(|m| m.len() != *len || m.modified().ok() != *time).unwrap_or(false))
    }

    fn job(&self, id: u64) -> Option<Job> {
        if let Some(j) = self.inner.lock().ok()?.jobs.get(&id) {
            return Some(j.clone());
        }
        self.store.job(id)
    }

    /// How many cores of the machine are busy and the hour by its clock, asked every few seconds.
    fn gauge(&self) -> (Option<f64>, u32) {
        if let Some(g) = self.opts.gauge {
            return g;
        }
        let mut g = self.gauge.lock().unwrap_or_else(|e| e.into_inner());
        match &*g {
            Some((at, load, hour)) if at.elapsed() < Duration::from_secs(5) => (*load, *hour),
            _ => {
                // What is busy, not what waits: a load average overstates a machine that has cores idle.
                let v = (crate::optimise::busy_cores().or_else(crate::share::load), crate::optimise::local_hour());
                *g = Some((Instant::now(), v.0, v.1));
                v
            }
        }
    }

    /// How many more runs on one core may work on flagged boards now: the share of the cores
    /// this hour gives, less the cores the other runs have and what else keeps the machine busy.
    fn idle_room(&self, g: &Inner, (load, hour): (Option<f64>, u32)) -> usize {
        // Someone works at the machine: the spare time waits for them to go.
        if self.opts.hours.someone_at() {
            return 0;
        }
        let all = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
        let service: usize = g.jobs.values().filter(|j| j.state == State::Running && !j.idle).map(|j| if j.light { 1 } else if j.weight == 0 { 0 } else { j.cores }).sum();
        let mine = g.jobs.values().filter(|j| j.state == State::Running && j.idle && j.light && j.by.is_none()).count();
        self.opts.hours.room(hour, all, service, load, service + mine).saturating_sub(mine)
    }

    /// Start what there is room for, the oldest first: a run waits for the ones before it. Work
    /// on flagged boards comes last and is waited for by nobody: it has the cores left over.
    fn schedule(self: &Arc<Self>) {
        loop {
            // The machine is asked how busy it is only when something waits for its spare cores.
            let wanted = self.inner.lock().map(|g| g.jobs.values().any(|j| j.state == State::Queued && j.idle && j.light)).unwrap_or(false);
            let gauge = if wanted { self.gauge() } else { (None, 0) };
            let Ok(mut g) = self.inner.lock() else { return };
            if g.stop {
                return;
            }
            // Room is counted in halves of a run: a run on one core (a branch of an explore) takes
            // one, any other run two for each of its weight, an explore that only hands out its
            // branches none.
            let load = |j: &Job| if j.light { 1 } else { 2 * j.weight.min(self.opts.capacity) };
            let busy: usize = g.jobs.values().filter(|j| j.state == State::Running && !j.idle).map(load).sum();
            let (id, mine) = match g.jobs.values().find(|j| j.state == State::Queued && !j.idle).map(|j| j.id) {
                Some(id) => {
                    let mine = load(&g.jobs[&id]);
                    if busy > 0 && busy + mine > 2 * self.opts.capacity {
                        return;
                    }
                    (id, mine)
                }
                None => {
                    // The run that hands the work on a flagged board out takes no room itself.
                    let room = if wanted { self.idle_room(&g, gauge) } else { 0 };
                    let Some(id) = g.jobs.values().find(|j| j.state == State::Queued && j.idle && (!j.light || room > 0)).map(|j| j.id) else { return };
                    (id, 1)
                }
            };
            let dir = self.store.job_dir(id);
            // The cores of the machine, shared by the runs on now by what they take of the room:
            // a run alone has them all, a branch has one.
            let all = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
            let share = if g.jobs[&id].light || g.jobs[&id].idle { 1 } else { (all * mine.max(1) / (busy + mine).max(1)).max(1) };
            let env = g.live.get(&id).map(|l| l.env.clone()).unwrap_or_default();
            let job = g.jobs.get_mut(&id).unwrap();
            job.cores = share;
            let spawned = (|| -> Result<Child, String> {
                let file = |n: &str| std::fs::File::create(dir.join(n)).map_err(|e| format!("{}: {e}", dir.join(n).display()));
                // Work on a flagged board gives way to everything else on the machine.
                let mut c = if job.idle && cfg!(unix) {
                    let mut c = Command::new("nice");
                    c.args(["-n", "19"]).arg(&job.exe);
                    c
                } else {
                    Command::new(&job.exe)
                };
                c.args(&job.argv).current_dir(&job.cwd).stdin(Stdio::null()).stdout(file("out.txt")?).stderr(file("err.txt")?);
                if !env.is_empty() {
                    c.env_clear().envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
                }
                // The run finds this daemon, not another, when it has runs of its own to leave.
                c.env(JOB_DIR_ENV, &dir).env(CORES_ENV, share.to_string()).env(STORE_ENV, &self.store.dir).env(ADDR_ENV, &self.addr).env_remove(NO_DAEMON_ENV);
                // What the work on a flagged board tries is looked at once and thrown away.
                if job.idle && job.light && !job.background {
                    c.env(BRIEF_ENV, "1");
                } else {
                    c.env_remove(BRIEF_ENV);
                }
                c.spawn().map_err(|e| format!("{}: {e}", job.exe))
            })();
            match spawned {
                Ok(child) => {
                    job.state = State::Running;
                    job.started = Some(now());
                    let job = job.clone();
                    let live = g.live.entry(id).or_insert_with(|| Live { child: None, env: Vec::new(), followed: false, since: Instant::now(), cancel: false });
                    live.child = Some(child);
                    live.since = Instant::now();
                    drop(g);
                    self.save(&job);
                    let me = self.clone();
                    std::thread::spawn(move || me.wait(id));
                }
                Err(e) => {
                    job.state = State::Failed;
                    job.ended = Some(now());
                    let job = job.clone();
                    g.live.remove(&id);
                    drop(g);
                    let _ = std::fs::write(dir.join("err.txt"), format!("pcbcraft: the run could not be started: {e}\n"));
                    self.save(&job);
                }
            }
        }
    }

    /// Wait for a run to end, then let the next ones in.
    fn wait(self: &Arc<Self>, id: u64) {
        let t0 = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(40));
            let Ok(mut g) = self.inner.lock() else { return };
            let Some(live) = g.live.get_mut(&id) else { return };
            let cancel = live.cancel;
            let Some(child) = live.child.as_mut() else { return };
            if cancel {
                let _ = child.kill();
            }
            let status = match child.try_wait() {
                Ok(Some(s)) => Some(s.code()),
                Ok(None) => None,
                Err(_) => Some(None),
            };
            if let Some(code) = status {
                // A daemon that goes away leaves the work on a flagged board as it stands: the
                // next daemon queues it again and it goes on from where it was.
                if g.stop && g.jobs.get(&id).is_some_and(|j| j.idle && j.parent.is_none()) {
                    return;
                }
                g.live.remove(&id);
                let job = g.jobs.get_mut(&id).unwrap();
                job.exit = code;
                job.state = if cancel { State::Cancelled } else if code == Some(0) || code == Some(1) { State::Done } else { State::Failed };
                job.ended = Some(now());
                job.seconds = Some((t0.elapsed().as_secs_f64() * 10.0).round() / 10.0);
                let job = job.clone();
                let credited = Self::credit(&mut g, &job, host());
                // The runs it made go with it: branches nobody will read are not worth the cores.
                let made: Vec<u64> = g.jobs.values().filter(|j| j.parent == Some(id) && !j.state.over()).map(|j| j.id).collect();
                drop(g);
                self.save(&job);
                if let Some(c) = credited {
                    self.save(&c);
                }
                for m in made {
                    self.cancel(m);
                }
                break;
            }
        }
        self.schedule();
    }

    fn cancel(self: &Arc<Self>, id: u64) -> bool {
        let Ok(mut g) = self.inner.lock() else { return false };
        let Some(job) = g.jobs.get(&id).cloned() else { return false };
        match job.state {
            // Another machine has it: that one is told to drop it when it next asks.
            State::Running if job.by.is_some() => {
                let j = g.jobs.get_mut(&id).unwrap();
                j.state = State::Cancelled;
                j.ended = Some(now());
                let j = j.clone();
                g.lent.remove(&id);
                g.live.remove(&id);
                drop(g);
                self.save(&j);
                true
            }
            State::Running => {
                if let Some(l) = g.live.get_mut(&id) {
                    l.cancel = true;
                }
                true
            }
            State::Queued => {
                let j = g.jobs.get_mut(&id).unwrap();
                j.state = State::Cancelled;
                j.ended = Some(now());
                let j = j.clone();
                g.live.remove(&id);
                drop(g);
                self.save(&j);
                true
            }
            _ => false,
        }
    }

    fn submit(self: &Arc<Self>, body: &Json) -> Result<u64, String> {
        let s = |k: &str| body.get(k).and_then(|v| v.as_str()).map(str::to_string);
        let argv: Vec<String> = body.get("argv").map(|a| a.as_arr().iter().filter_map(|x| x.as_str()).map(str::to_string).collect()).unwrap_or_default();
        if !queued_command(&argv) {
            return Err("the daemon runs route, place and explore".into());
        }
        let cwd = s("cwd").ok_or("cwd missing")?;
        if !Path::new(&cwd).is_dir() {
            return Err(format!("{cwd}: no such folder"));
        }
        let exe = s("exe").or_else(|| self.exe.as_ref().map(|e| e.0.to_string_lossy().to_string())).ok_or("exe missing")?;
        let env: Vec<(String, String)> = body.get("env").map(|e| e.entries().filter_map(|(k, v)| Some((k.to_string(), v.as_str()?.to_string()))).collect()).unwrap_or_default();
        let explore = argv.iter().any(|w| w == "explore");
        // The work on a flagged board: it hands out what it tries as an explore does its branches.
        let optimise = argv.first().is_some_and(|w| w == "optimise") && argv.iter().any(|w| w == "--run");
        // A branch of an explore, left here by the explore itself: one core, and over with it.
        let parent = body.get("parent").and_then(|v| v.as_f64()).map(|n| n as u64);
        // An explore hands its branches to this queue and takes no room itself, unless it
        // shares them with other machines and works on them in its own process.
        // A run for the machine's spare time: a route or a place alone, not an explore.
        let background = body.get("idle").and_then(|v| v.as_bool()).unwrap_or(false);
        if background && (explore || optimise || parent.is_some()) {
            return Err("a run for spare time (--idle) is a route or a place".into());
        }
        let weight = match (explore, parent) {
            (true, None) if argv.iter().any(|w| w == "--share") => self.opts.capacity,
            (true, None) => 0,
            _ if optimise && parent.is_none() => 0,
            _ => 1,
        };
        // `pcbcraft queue add`: the board the run writes stays in the store, in the run's own
        // folder, under the name of the board it read. Nothing of the caller's is written over.
        // A trial that named what it reads and writes in its folder: one another machine may do.
        let needs: Vec<String> = body.get("needs").map(|a| a.as_arr().iter().filter_map(|x| x.as_str()).map(str::to_string).collect()).unwrap_or_default();
        let gives = s("gives").filter(|_| parent.is_some());
        if needs.iter().chain(gives.iter()).any(|n| !bare(n)) {
            return Err("a trial names its files by their names alone".into());
        }
        let keep = body.get("keep").and_then(|v| v.as_bool()).unwrap_or(false);
        if keep && (explore || argv.iter().any(|w| w == "-o" || w == "--o")) {
            return Err("a run whose board stays in the store is a route or a place without -o".into());
        }
        let mut argv = argv;
        let mut g = self.inner.lock().map_err(|_| "the daemon is broken")?;
        let id = g.next;
        g.next += 1;
        let _ = std::fs::write(self.store.dir.join("next"), g.next.to_string());
        let idle = optimise || background || parent.and_then(|p| g.jobs.get(&p)).is_some_and(|j| j.idle);
        if keep {
            let work = self.store.job_dir(id).join("work");
            std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
            let stem: String = argv.get(1).and_then(|b| Path::new(b).file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default().chars().map(|c| if c.is_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
            let name = if stem.ends_with(".kicad_pcb") { stem } else { format!("{}.kicad_pcb", if stem.is_empty() { "board" } else { &stem }) };
            argv.push("-o".into());
            argv.push(work.join(name).to_string_lossy().to_string());
        }
        // The first run of a batch asks for 0 and gives the batch its own number.
        let batch = body.get("batch").and_then(|v| v.as_f64()).map(|b| if b < 1.0 { id } else { b as u64 }).or(parent);
        let job = Job {
            id,
            argv,
            cwd,
            exe,
            who: s("who").unwrap_or_default(),
            attached: body.get("attached").and_then(|v| v.as_bool()).unwrap_or(false),
            state: State::Queued,
            exit: None,
            queued: now(),
            started: None,
            ended: None,
            seconds: None,
            weight,
            cores: 1,
            version: s("version").unwrap_or_default(),
            from: None,
            note: s("note").unwrap_or_default().chars().filter(|c| !c.is_control()).take(200).collect(),
            batch,
            parent,
            light: parent.is_some() || background,
            idle,
            background,
            needs,
            gives,
            by: None,
            shares: Vec::new(),
        };
        g.live.insert(id, Live { child: None, env, followed: false, since: Instant::now(), cancel: false });
        g.jobs.insert(id, job.clone());
        drop(g);
        self.save(&job);
        self.schedule();
        Ok(id)
    }

    /// The pcbcraft the daemon runs for itself.
    fn own_exe(&self) -> Option<PathBuf> {
        self.opts.exe.clone().or_else(|| self.exe.as_ref().map(|e| e.0.clone()))
    }

    /// A run made again from the page with other parameters: the files that went into run `id`
    /// are laid out in the new run's own folder, and the command is run there on them. Nothing
    /// outside the store is read or written, and only options that name no file are taken.
    fn again(self: &Arc<Self>, id: u64, body: &Json, who: String) -> Result<u64, String> {
        if self.opts.view_only {
            return Err("this daemon only shows its runs".into());
        }
        let src = self.job(id).ok_or("no such run")?;
        let cmd = match src.argv.first().map(String::as_str) {
            Some("try") => src.argv[1..].iter().find(|w| !w.starts_with('-')).cloned().unwrap_or_default(),
            Some(c) => c.to_string(),
            None => String::new(),
        };
        let allowed = self.opts.again.iter().find(|(c, _)| *c == cmd).map(|(_, o)| o).ok_or_else(|| format!("a run of {cmd} cannot be made again from here"))?;
        let record = self.store.read_json(&self.store.job_dir(id).join("record.json")).ok_or("that run kept no record of what it read")?;
        let inputs = record.get("inputs").map(|i| i.as_arr().to_vec()).unwrap_or_default();
        let mut words: Vec<String> = Vec::new();
        for o in body.get("options").map(|o| o.as_arr()).unwrap_or_default() {
            let name = o.as_arr().first().and_then(|n| n.as_str()).unwrap_or("").trim_start_matches('-').to_string();
            if !allowed.contains(&name) {
                return Err(format!("--{name} is not an option of {cmd} that can be set here"));
            }
            words.push(format!("--{name}"));
            if let Some(v) = o.as_arr().get(1).and_then(|v| v.as_str()).filter(|v| !v.is_empty()) {
                if v.len() > 400 || v.starts_with("--") || v.chars().any(|c| c.is_control()) {
                    return Err(format!("--{name}: that value cannot be taken"));
                }
                words.push(v.to_string());
            }
        }
        let exe = self.own_exe().ok_or("the daemon does not know its own pcbcraft")?;
        let mut g = self.inner.lock().map_err(|_| "the daemon is broken")?;
        let new = g.next;
        g.next += 1;
        let _ = std::fs::write(self.store.dir.join("next"), g.next.to_string());
        drop(g);
        let work = self.store.job_dir(new).join("work");
        std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
        let mut board = None;
        for f in &inputs {
            let t = |k: &str| f.get(k).and_then(|v| v.as_str()).unwrap_or("");
            let Some(name) = Path::new(t("path")).file_name().map(|n| n.to_string_lossy().to_string()) else { continue };
            let bytes = std::fs::read(self.store.blob_path(t("sha256"))).map_err(|_| format!("{name}: the store no longer holds it"))?;
            std::fs::write(work.join(&name), bytes).map_err(|e| format!("{name}: {e}"))?;
            if t("role") == "board" && board.is_none() {
                board = Some(work.join(&name));
            }
        }
        let board = board.ok_or("that run kept no board")?;
        let mut argv = vec![cmd, board.to_string_lossy().to_string(), "-o".to_string(), work.join("result.kicad_pcb").to_string_lossy().to_string()];
        argv.extend(words);
        let job = Job {
            id: new,
            argv,
            cwd: work.to_string_lossy().to_string(),
            exe: exe.to_string_lossy().to_string(),
            who,
            attached: false,
            state: State::Queued,
            exit: None,
            queued: now(),
            started: None,
            ended: None,
            seconds: None,
            weight: 1,
            cores: 1,
            // The build of the program that runs it, as the one that asked for the run says.
            version: body.get("version").and_then(|v| v.as_str()).filter(|v| !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_alphanumeric() || ".+-_".contains(c))).map(String::from).unwrap_or_else(build),
            from: Some(id),
            note: body.get("note").and_then(|n| n.as_str()).unwrap_or("").chars().filter(|c| !c.is_control()).take(200).collect(),
            batch: None,
            parent: None,
            light: false,
            idle: false,
            background: false,
            needs: Vec::new(),
            gives: None,
            by: None,
            shares: Vec::new(),
        };
        let mut g = self.inner.lock().map_err(|_| "the daemon is broken")?;
        g.live.insert(new, Live { child: None, env: Vec::new(), followed: false, since: Instant::now(), cancel: false });
        g.jobs.insert(new, job.clone());
        drop(g);
        self.save(&job);
        self.schedule();
        Ok(new)
    }

    /// A picture of a board the run read (`out` false) or wrote, drawn once and kept.
    fn picture(&self, id: u64, out: bool) -> Result<Vec<u8>, String> {
        let record = self.store.read_json(&self.store.job_dir(id).join("record.json")).ok_or("no record")?;
        let list = record.get(if out { "outputs" } else { "inputs" }).map(|l| l.as_arr().to_vec()).unwrap_or_default();
        let boards: Vec<&Json> = list.iter().filter(|f| f.get("role").and_then(|r| r.as_str()) == Some("board")).collect();
        // Of the boards written, the last: explore tells its best last.
        let sha = (if out { boards.last() } else { boards.first() }).and_then(|b| b.get("sha256")).and_then(|v| v.as_str()).ok_or("no board")?.to_string();
        if sha.len() != 64 || !sha.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("no board".into());
        }
        let dir = self.store.dir.join("pictures");
        let svg = dir.join(format!("{sha}.svg"));
        if let Ok(b) = std::fs::read(&svg) {
            return Ok(b);
        }
        let _one = self.drawing.lock().map_err(|_| "the daemon is broken")?;
        if let Ok(b) = std::fs::read(&svg) {
            return Ok(b);
        }
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let (board, tmp) = (dir.join(format!("{sha}.kicad_pcb")), dir.join(format!("{sha}.tmp.svg")));
        std::fs::copy(self.store.blob_path(&sha), &board).map_err(|e| e.to_string())?;
        // Drawn by a pcbcraft of its own: a board that upsets the drawing does not upset the daemon.
        let exe = self.own_exe().ok_or("no pcbcraft")?;
        let done = Command::new(exe).arg("render").arg(&board).arg("-o").arg(&tmp).env_remove(JOB_DIR_ENV).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        let _ = std::fs::remove_file(&board);
        if !done.is_ok_and(|s| s.success()) || !tmp.exists() {
            let _ = std::fs::remove_file(&tmp);
            return Err("the board could not be drawn".into());
        }
        std::fs::rename(&tmp, &svg).map_err(|e| e.to_string())?;
        std::fs::read(&svg).map_err(|e| e.to_string())
    }

    /// How many runs wait before this one.
    fn ahead(&self, id: u64) -> usize {
        self.inner.lock().map(|g| g.jobs.values().filter(|j| j.id < id && !j.state.over() && !j.idle).count()).unwrap_or(0)
    }

    /// The runs on and the runs waiting, the work on flagged boards left out.
    fn counts(&self) -> (usize, usize) {
        self.inner.lock().map(|g| (g.jobs.values().filter(|j| j.state == State::Running && !j.idle).count(), g.jobs.values().filter(|j| j.state == State::Queued && !j.idle).count())).unwrap_or((0, 0))
    }

    /// Forget runs that were tried and thrown away: the trials of the work on a flagged board
    /// that are over. Nothing else is forgotten here. How many went.
    fn forget(&self, ids: &[u64]) -> usize {
        let Ok(mut g) = self.inner.lock() else { return 0 };
        let gone: Vec<u64> = ids.iter().copied().filter(|id| g.jobs.get(id).is_some_and(|j| j.idle && j.light && !j.background && j.state.over())).collect();
        for id in &gone {
            g.jobs.remove(id);
            g.live.remove(id);
        }
        drop(g);
        for id in &gone {
            let _ = std::fs::remove_dir_all(self.store.job_dir(*id));
        }
        gone.len()
    }

    fn save_flag(&self, f: &Flag) {
        let dir = self.store.dir.join("optimise");
        let _ = std::fs::create_dir_all(&dir);
        let _ = write_atomic(&dir.join(format!("{}.json", Flag::key(&f.board))), &f.to_json().pretty());
    }

    /// Flag a board: from now on the spare cores work on it. Flagged again, it starts anew.
    fn flag(self: &Arc<Self>, body: &Json) -> Result<Flag, String> {
        let s = |k: &str| body.get(k).and_then(|v| v.as_str()).map(str::to_string);
        let board = s("board").ok_or("board missing")?;
        let path = std::fs::canonicalize(&board).map_err(|e| format!("{board}: {e}"))?;
        if !path.is_file() {
            return Err(format!("{board}: not a file"));
        }
        let board = path.to_string_lossy().to_string();
        let words: Vec<String> = body.get("words").map(|a| a.as_arr().iter().filter_map(|x| x.as_str()).map(str::to_string).collect()).unwrap_or_default();
        if words.iter().any(|w| w.len() > 200 || w.chars().any(|c| c.is_control())) {
            return Err("those words cannot be taken".into());
        }
        let cwd = path.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
        let mut g = self.inner.lock().map_err(|_| "the daemon is broken")?;
        let key = Flag::key(&board);
        let old = g.flags.get(&key).cloned();
        let f = Flag { board, cwd, who: s("who").unwrap_or_default(), since: now(), words, run: None, last: old.as_ref().and_then(|o| o.last), settled: None, seen: None };
        g.flags.insert(key, f.clone());
        drop(g);
        // What worked on it with the words it had before is ended.
        if let Some(run) = old.and_then(|o| o.run) {
            self.cancel(run);
        }
        self.save_flag(&f);
        Ok(f)
    }

    /// Take the flag off a board; the run working on it is ended. What was found stays kept.
    fn unflag(self: &Arc<Self>, board: &str) -> bool {
        let board = std::fs::canonicalize(board).map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| board.to_string());
        let key = Flag::key(&board);
        let Some(f) = self.inner.lock().ok().and_then(|mut g| g.flags.remove(&key)) else { return false };
        let _ = std::fs::remove_file(self.store.dir.join("optimise").join(format!("{key}.json")));
        if let Some(run) = f.run {
            self.cancel(run);
        }
        true
    }

    /// The clock's look at the flagged boards: a board whose run has ended is settled as that
    /// run read it, and a board that is not the one settled (flagged just now, or changed since)
    /// gets a run.
    fn tend(self: &Arc<Self>) {
        let flags: Vec<Flag> = match self.inner.lock() {
            Ok(g) if !g.stop => g.flags.values().cloned().collect(),
            _ => return,
        };
        for mut f in flags {
            let key = Flag::key(&f.board);
            let mut changed = false;
            if let Some(run) = f.run {
                if self.job(run).is_some_and(|j| !j.state.over()) {
                    continue;
                }
                // What the run read is what is settled: a board changed while it ran starts another.
                let read = self
                    .store
                    .read_json(&self.store.job_dir(run).join("record.json"))
                    .and_then(|r| r.get("inputs").and_then(|i| i.as_arr().iter().find(|x| x.get("role").and_then(|r| r.as_str()) == Some("board")).and_then(|b| b.get("sha256")).and_then(|v| v.as_str()).map(str::to_string)));
                f.settled = read.or_else(|| std::fs::read(&f.board).ok().map(|b| sha256(&b)));
                f.last = Some(run);
                f.run = None;
                changed = true;
            }
            // The file is read again only when its size or time changed.
            let stamp = std::fs::metadata(&f.board).ok().map(|m| (m.len(), m.modified().ok()));
            let sha = match (&stamp, &f.seen) {
                (None, _) => None,
                (Some((len, time)), Some((l, t, sha))) if len == l && time == t => Some(sha.clone()),
                (Some((len, time)), _) => std::fs::read(&f.board).ok().map(|b| sha256(&b)).inspect(|sha| {
                    f.seen = Some((*len, *time, sha.clone()));
                    changed = true;
                }),
            };
            let at_rest = stamp.as_ref().and_then(|(_, t)| t.as_ref()).and_then(|t| t.elapsed().ok()).is_none_or(|age| age >= self.opts.settle);
            // A daemon about to make way for a newer pcbcraft starts nothing new.
            if sha.is_some() && sha != f.settled && at_rest && !self.stale() {
                let mut argv = vec!["optimise".to_string(), "--run".to_string(), f.board.clone()];
                argv.extend(f.words.iter().cloned());
                let mut body = Json::obj(vec![("argv", Json::Arr(argv.iter().map(|w| w.as_str().into()).collect())), ("cwd", f.cwd.as_str().into()), ("who", f.who.as_str().into()), ("version", build().into()), ("note", "flagged board".into())]);
                // The daemon's own pcbcraft does the work: the newest there is.
                if let Some(exe) = self.own_exe() {
                    body.set("exe", exe.to_string_lossy().to_string().into());
                }
                if let Ok(id) = self.submit(&body) {
                    f.run = Some(id);
                    changed = true;
                }
            }
            if changed {
                let still = self.inner.lock().ok().is_some_and(|mut g| match g.flags.get_mut(&key) {
                    Some(slot) if slot.since == f.since => {
                        *slot = f.clone();
                        true
                    }
                    _ => false,
                });
                if still {
                    self.save_flag(&f);
                } else if let Some(run) = f.run {
                    // Unflagged, or flagged anew, while this looked: the run just started is not its.
                    self.cancel(run);
                }
            }
        }
    }

    /// The flagged boards, each with the run that works on it or the last that did.
    fn flags_json(self: &Arc<Self>) -> Json {
        let gauge = self.gauge();
        let (flags, room, working, lent, helpers, own) = match self.inner.lock() {
            Ok(g) => {
                let helpers: Vec<Json> = g
                    .helpers
                    .iter()
                    .map(|(name, h)| {
                        Json::obj(vec![
                            ("name", name.as_str().into()),
                            ("os", h.os.as_str().into()),
                            ("arch", h.arch.as_str().into()),
                            ("build", h.build.as_str().into()),
                            ("cores", h.cores.into()),
                            ("working", g.jobs.values().filter(|j| j.state == State::Running && j.by.as_deref() == Some(name.as_str())).count().into()),
                            ("done", h.done.into()),
                            ("failed", h.failed.into()),
                            ("said", h.said.as_str().into()),
                            ("silent", Json::Num(h.seen.elapsed().as_secs() as f64)),
                        ])
                    })
                    .collect();
                (g.flags.values().cloned().collect::<Vec<_>>(), self.idle_room(&g, gauge), g.jobs.values().filter(|j| j.state == State::Running && j.idle && j.light && j.by.is_none()).count(), g.lent.len(), helpers, g.own)
            }
            Err(_) => (Vec::new(), 0, 0, 0, Vec::new(), 0),
        };
        let list = flags
            .iter()
            .map(|f| {
                let mut j = f.to_json();
                if let Some(run) = f.run.or(f.last).and_then(|r| job_json(self, r)) {
                    j.set("job", run);
                }
                j
            })
            .collect();
        Json::obj(vec![
            ("flags", Json::Arr(list)),
            ("hours", self.opts.hours.to_json()),
            ("hour", (gauge.1 as usize).into()),
            ("night", self.opts.hours.is_night(gauge.1).into()),
            ("someone_at", self.opts.hours.someone_at().into()),
            ("share", self.opts.hours.share(gauge.1).into()),
            ("load", gauge.0.map(Json::Num).unwrap_or(Json::Null)),
            ("room", room.into()),
            ("working", working.into()),
            ("host", host().into()),
            ("cores", std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).into()),
            ("done", own.into()),
            ("lent", lent.into()),
            ("helpers", Json::Arr(helpers)),
            ("lending", self.opts.helper_key.is_some().into()),
        ])
    }

    /// The SHA-256 of a file trials read, read again only when the file changed: the trials of
    /// a round all read the same board.
    fn file_sha(&self, path: &Path) -> Option<String> {
        let m = std::fs::metadata(path).ok()?;
        let stamp = (m.len(), m.modified().ok());
        let mut c = self.shas.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((l, t, sha)) = c.get(path) {
            if (*l, *t) == stamp {
                return Some(sha.clone());
            }
        }
        let sha = sha256(&std::fs::read(path).ok()?);
        if c.len() > 400 {
            c.clear();
        }
        c.insert(path.to_path_buf(), (stamp.0, stamp.1, sha.clone()));
        Some(sha)
    }

    /// A trial another machine had is queued again.
    /// A trial is over: the run that made it keeps who did it. That run, to be saved.
    fn credit(g: &mut Inner, trial: &Job, machine: &str) -> Option<Job> {
        if !trial.idle || trial.state == State::Cancelled {
            return None;
        }
        let parent = trial.parent?;
        if trial.by.is_none() {
            g.own += 1;
        }
        let made = g.jobs.get_mut(&parent)?;
        let seconds = trial.seconds.unwrap_or(0.0);
        match made.shares.iter_mut().find(|(m, _, _)| m == machine) {
            Some(s) => (s.1, s.2) = (s.1 + 1, s.2 + seconds),
            None => made.shares.push((machine.to_string(), 1, seconds)),
        }
        Some(made.clone())
    }

    fn back(g: &mut Inner, id: u64) -> Option<Job> {
        g.lent.remove(&id);
        let j = g.jobs.get_mut(&id)?;
        j.state = State::Queued;
        j.by = None;
        j.started = None;
        Some(j.clone())
    }

    /// The pcbcraft this daemon holds for machines of one kind (`builds/OS-ARCH/pcbcraft` in
    /// the store, with the build it is in `builds/OS-ARCH/build`): the build and its SHA-256.
    fn held_build(&self, target: &str) -> Option<(String, String)> {
        if target.is_empty() || !target.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return None;
        }
        let dir = self.store.dir.join("builds").join(target);
        let build = std::fs::read_to_string(dir.join("build")).ok()?.trim().to_string();
        Some((build, self.file_sha(&dir.join("pcbcraft"))?))
    }

    /// A machine that lends its cores asks for work: `room` trials at the most, and it names
    /// those it still has. What it was given and no longer names is queued again; what it names
    /// and is not its any more (ended, taken back) is left out of `held`, for it to drop.
    fn work_take(self: &Arc<Self>, body: &Json) -> Result<Json, String> {
        let s = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+')).take(60).collect::<String>();
        let name = s("helper");
        if name.is_empty() {
            return Err("helper missing".into());
        }
        let room = body.get("room").and_then(|v| v.as_f64()).unwrap_or(0.0).clamp(0.0, 256.0) as usize;
        let holding: Vec<u64> = body.get("holding").map(|a| a.as_arr().iter().filter_map(|x| x.as_f64()).map(|x| x as u64).collect()).unwrap_or_default();
        let stale = self.stale();
        let mut saved: Vec<Job> = Vec::new();
        let mut g = self.inner.lock().map_err(|_| "the daemon is broken")?;
        let at = Instant::now();
        let mut held = Vec::new();
        for id in &holding {
            if g.jobs.get(id).is_some_and(|j| j.state == State::Running && j.by.as_deref() == Some(name.as_str())) {
                if let Some(l) = g.lent.get_mut(id) {
                    l.1 = at;
                }
                held.push(*id);
            }
        }
        let lost: Vec<u64> = g.jobs.values().filter(|j| j.state == State::Running && j.by.as_deref() == Some(name.as_str()) && !held.contains(&j.id)).map(|j| j.id).collect();
        let requeued = !lost.is_empty();
        for id in lost {
            saved.extend(Self::back(&mut g, id));
        }
        let mut work = Vec::new();
        // A daemon about to make way for a newer pcbcraft hands nothing out. The newest in the
        // queue goes out: the oldest are the ones this machine starts next itself.
        if !g.stop && !stale && room > 0 {
            let ids: Vec<u64> = g.jobs.values().rev().filter(|j| j.state == State::Queued && j.idle && j.light && j.gives.is_some()).take(room).map(|j| j.id).collect();
            for id in ids {
                let job = &g.jobs[&id];
                let files: Option<Vec<Json>> = job.needs.iter().map(|n| self.file_sha(&Path::new(&job.cwd).join(n)).map(|sha| Json::obj(vec![("name", n.as_str().into()), ("sha256", sha.into())]))).collect();
                let Some(files) = files else { continue };
                let job = g.jobs.get_mut(&id).unwrap();
                job.state = State::Running;
                job.started = Some(now());
                job.by = Some(name.clone());
                job.cores = 1;
                work.push(Json::obj(vec![
                    ("id", (id as usize).into()),
                    ("argv", Json::Arr(job.argv.iter().map(|w| w.as_str().into()).collect())),
                    ("files", Json::Arr(files)),
                    ("gives", job.gives.clone().unwrap_or_default().into()),
                ]));
                saved.push(job.clone());
                g.lent.insert(id, (at, at));
            }
        }
        let h = g.helpers.entry(name.clone()).or_insert_with(|| Helper { os: String::new(), arch: String::new(), build: String::new(), cores: 0, seen: at, done: 0, failed: 0, said: String::new() });
        (h.os, h.arch, h.build) = (s("os"), s("arch"), s("build"));
        h.cores = body.get("cores").and_then(|v| v.as_f64()).unwrap_or(0.0) as usize;
        h.seen = at;
        let (target, theirs) = (format!("{}-{}", h.os, h.arch), h.build.clone());
        // What is left for a machine with room: one that has none need not look for any yet.
        let waiting = if g.stop || stale { 0 } else { g.jobs.values().filter(|j| j.state == State::Queued && j.idle && j.light && j.gives.is_some()).count() };
        drop(g);
        for j in &saved {
            self.save(j);
        }
        if requeued {
            self.schedule();
        }
        let mut out = Json::obj(vec![("ok", true.into()), ("build", build().into()), ("held", Json::Arr(held.iter().map(|i| Json::Num(*i as f64)).collect())), ("work", Json::Arr(work)), ("waiting", waiting.into())]);
        // The pcbcraft held here for machines like that one, when it is not the one it runs.
        if let Some((b, sha)) = self.held_build(&target).filter(|(b, _)| *b != theirs) {
            out.set("newer", Json::obj(vec![("build", b.into()), ("sha256", sha.into()), ("target", target.into())]));
        }
        Ok(out)
    }

    /// One of the files a trial reads, by its place in the trial's list.
    fn work_file(&self, id: u64, k: usize) -> Result<Vec<u8>, String> {
        let job = self.job(id).filter(|j| j.idle && j.light).ok_or("no such trial")?;
        let name = job.needs.get(k).ok_or("no such file")?;
        std::fs::read(Path::new(&job.cwd).join(name)).map_err(|_| "no such file".to_string())
    }

    /// The board a trial made on another machine: laid where the trial would have written it.
    fn work_done(self: &Arc<Self>, id: u64, helper: &str, board: &[u8], seconds: f64) -> Result<(), String> {
        let mut g = self.inner.lock().map_err(|_| "the daemon is broken")?;
        let Some(job) = g.jobs.get_mut(&id).filter(|j| j.state == State::Running && j.by.as_deref() == Some(helper)) else {
            return Err("that trial is not with this machine any more".into());
        };
        let out = Path::new(&job.cwd).join(job.gives.clone().unwrap_or_default());
        let tmp = out.with_extension("part");
        let laid = std::fs::write(&tmp, board).and_then(|_| std::fs::rename(&tmp, &out));
        job.state = if laid.is_ok() { State::Done } else { State::Failed };
        job.exit = laid.is_ok().then_some(0);
        job.ended = Some(now());
        job.seconds = Some((seconds.clamp(0.0, 1e6) * 10.0).round() / 10.0);
        let job = job.clone();
        g.lent.remove(&id);
        g.live.remove(&id);
        if let Some(h) = g.helpers.get_mut(helper) {
            h.done += 1;
            h.seen = Instant::now();
        }
        let credited = Self::credit(&mut g, &job, helper);
        drop(g);
        self.save(&job);
        if let Some(c) = credited {
            self.save(&c);
        }
        laid.map_err(|e| format!("{}: {e}", out.display()))
    }

    /// A trial another machine could not do: it is done here instead, and not lent again. A
    /// trial that fails here too has failed.
    fn work_fail(self: &Arc<Self>, id: u64, helper: &str, why: &str) -> Result<(), String> {
        let mut g = self.inner.lock().map_err(|_| "the daemon is broken")?;
        if !g.jobs.get(&id).is_some_and(|j| j.state == State::Running && j.by.as_deref() == Some(helper)) {
            return Err("that trial is not with this machine any more".into());
        }
        let job = Self::back(&mut g, id).map(|_| {
            let j = g.jobs.get_mut(&id).unwrap();
            j.gives = None;
            j.clone()
        });
        if let Some(h) = g.helpers.get_mut(helper) {
            h.failed += 1;
            h.said = why.chars().filter(|c| !c.is_control()).take(200).collect();
            h.seen = Instant::now();
        }
        drop(g);
        if let Some(j) = job {
            self.save(&j);
        }
        self.schedule();
        Ok(())
    }

    /// The clock's look at the trials other machines have. One whose machine has gone silent is
    /// queued again. One that has been away far longer than the trials of its round take is
    /// taken back when there is a core for it here: a slow machine does not hold up a round.
    fn leases(self: &Arc<Self>) {
        let (any, queued) = match self.inner.lock() {
            Ok(g) => (!g.lent.is_empty(), g.jobs.values().any(|j| j.state == State::Queued && j.idle && j.light)),
            Err(_) => return,
        };
        if !any {
            return;
        }
        let gauge = (!queued).then(|| self.gauge());
        let mut back = Vec::new();
        if let Ok(mut g) = self.inner.lock() {
            let silent: Vec<u64> = g.lent.iter().filter(|(_, (_, seen))| seen.elapsed() > self.opts.lease).map(|(id, _)| *id).collect();
            for id in silent {
                back.extend(Self::back(&mut g, id));
            }
            if let Some(gauge) = gauge {
                let mut room = self.idle_room(&g, gauge);
                let mut away: Vec<(u64, Duration)> = g.lent.iter().map(|(id, (since, _))| (*id, since.elapsed())).collect();
                away.sort_by_key(|a| std::cmp::Reverse(a.1));
                for (id, time) in away {
                    if room == 0 {
                        break;
                    }
                    let parent = g.jobs.get(&id).and_then(|j| j.parent);
                    let usual = g.jobs.values().filter(|j| j.parent == parent && j.state == State::Done).filter_map(|j| j.seconds).fold(0.0, f64::max);
                    if time.as_secs_f64() > (3.0 * usual).max(self.opts.patience.as_secs_f64()) {
                        if let Some(j) = Self::back(&mut g, id) {
                            // Done here now, whatever the other machine still makes of it.
                            g.jobs.get_mut(&id).unwrap().gives = None;
                            back.push(Job { gives: None, ..j });
                            room -= 1;
                        }
                    }
                }
            }
        }
        for j in &back {
            self.save(j);
        }
    }

    fn stop(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.stop = true;
            for l in g.live.values_mut() {
                if let Some(c) = l.child.as_mut() {
                    let _ = c.kill();
                }
            }
        }
        // The listener wakes to see it.
        let _ = TcpStream::connect(&self.addr);
    }
}

/// Run a daemon until it is told to stop, or until its own binary was replaced and nothing runs.
pub fn run(opts: Options) -> Result<(), String> {
    // One daemon to a store: another that answers keeps it, also when it listens elsewhere
    // (started before the store's settings named another address).
    if let Some((addr, _)) = daemon_info(&opts.store) {
        if let Some(h) = health_of(&addr) {
            return Err(format!("a pcbcraft daemon is running at {addr} already (version {})", h.get("version").and_then(|v| v.as_str()).unwrap_or("?")));
        }
    }
    let listener = match TcpListener::bind(&opts.listen) {
        Ok(l) => l,
        Err(e) => {
            return Err(match health_of(&opts.listen) {
                Some(h) => format!("a pcbcraft daemon is running at {} already (version {})", opts.listen, h.get("version").and_then(|v| v.as_str()).unwrap_or("?")),
                None => format!("{}: {e}", opts.listen),
            })
        }
    };
    run_on(listener, opts)
}

/// As `run`, on a listener already bound (a test binds port 0).
pub fn run_on(listener: TcpListener, mut opts: Options) -> Result<(), String> {
    // A trial of the service says the machine's load and hour itself: PCBCRAFT_GAUGE=LOAD,HOUR.
    if let Some((l, h)) = std::env::var("PCBCRAFT_GAUGE").ok().and_then(|g| g.split_once(',').map(|(l, h)| (l.to_string(), h.to_string()))) {
        if let (Ok(l), Ok(h)) = (l.trim().parse::<f64>(), h.trim().parse::<u32>()) {
            opts.gauge = Some((Some(l), h));
            opts.settle = Duration::ZERO;
        }
    }
    let store = Store::open(&opts.store)?;
    let addr = listener.local_addr().map(|a| a.to_string()).map_err(|e| e.to_string())?;
    let token = random_token();
    let info = Json::obj(vec![("addr", addr.as_str().into()), ("pid", (std::process::id() as usize).into()), ("token", token.as_str().into()), ("version", build().into()), ("started", now().into())]);
    let info_path = store.dir.join("daemon.json");
    // Only this user reads the token.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let _ = std::fs::remove_file(&info_path);
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&info_path).map_err(|e| format!("{}: {e}", info_path.display()))?;
        f.write_all(info.pretty().as_bytes()).map_err(|e| e.to_string())?;
    }
    #[cfg(not(unix))]
    write_atomic(&info_path, &info.pretty())?;

    // A number once given is not given again, also when the run it named was forgotten.
    let mark: u64 = std::fs::read_to_string(store.dir.join("next")).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(1);
    let mut inner = Inner { jobs: BTreeMap::new(), live: HashMap::new(), next: store.ids().first().map(|n| n + 1).unwrap_or(1).max(mark), stop: false, flags: BTreeMap::new(), own: 0, lent: HashMap::new(), helpers: BTreeMap::new() };
    // The boards flagged with a daemon before this one are flagged still.
    if let Ok(dir) = std::fs::read_dir(store.dir.join("optimise")) {
        for f in dir.filter_map(|e| e.ok()).filter_map(|e| store.read_json(&e.path())).filter_map(|j| Flag::from_json(&j)) {
            inner.flags.insert(Flag::key(&f.board), f);
        }
    }
    // Runs a daemon before this one left unfinished: those nobody waits for are queued again,
    // the others are lost with the command that asked.
    for id in store.ids().into_iter().take(500) {
        let Some(mut job) = store.read_json(&store.job_dir(id).join("job.json")).and_then(|j| Job::from_json(&j)) else { continue };
        // What the work on a flagged board was trying when the daemon went: thrown away, the
        // work tries it again. A run for spare time is kept and queued again.
        if job.idle && job.light && !job.background {
            let _ = std::fs::remove_dir_all(store.job_dir(id));
            continue;
        }
        if job.state.over() {
            continue;
        }
        // A branch whose explore is gone or starts anew is not worth running.
        // The same goes for what the work on a flagged board was trying: it tries again.
        if job.attached || job.parent.is_some() {
            job.state = State::Lost;
            job.ended = Some(now());
            let _ = write_atomic(&store.job_dir(id).join("job.json"), &job.to_json().pretty());
        } else {
            job.state = State::Queued;
            job.started = None;
            inner.live.insert(id, Live { child: None, env: Vec::new(), followed: false, since: Instant::now(), cancel: false });
            inner.jobs.insert(id, job);
        }
    }
    // The database, when one is set and pcbcraft-store is there to speak to it.
    let (db_tell, db_ask) = match (db_address(&store.dir), store_exe()) {
        (Some(_), Some(exe)) => {
            let (tx, rx) = std::sync::mpsc::channel();
            let (w, dir) = (Db::new(exe.clone(), &store.dir), store.dir.clone());
            std::thread::spawn(move || db_writer(w, rx, dir));
            (Some(Mutex::new(tx)), Some(Mutex::new(Db::new(exe, &store.dir))))
        }
        (Some(_), None) => {
            eprintln!("pcbcraft daemon: a database is set, but pcbcraft-store is neither beside pcbcraft nor on the path: the runs are kept in files only");
            (None, None)
        }
        _ => (None, None),
    };
    let sh = Arc::new(Shared { store, opts, addr, token, exe: exe_stamp(), inner: Mutex::new(inner), drawing: Mutex::new(()), gauge: Mutex::new(None), shas: Mutex::new(HashMap::new()), db_tell, db_ask });
    sh.schedule();
    // The clock of the daemon: attached runs nobody came to follow are ended, and a daemon whose
    // binary was replaced makes way for the new one when nothing runs.
    {
        let sh = sh.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(2));
            let orphans: Vec<u64> = match sh.inner.lock() {
                Ok(g) => {
                    if g.stop {
                        return;
                    }
                    g.jobs.values().filter(|j| j.attached && !j.state.over()).filter(|j| g.live.get(&j.id).is_some_and(|l| !l.followed && l.since.elapsed() > Duration::from_secs(20))).map(|j| j.id).collect()
                }
                Err(_) => return,
            };
            for id in orphans {
                sh.cancel(id);
            }
            // The flagged boards, and the cores the hour and the machine's load free for them.
            sh.tend();
            sh.leases();
            sh.schedule();
            if sh.counts() == (0, 0) && sh.stale() {
                sh.stop();
                return;
            }
        });
    }
    for stream in listener.incoming() {
        if sh.inner.lock().map(|g| g.stop).unwrap_or(true) {
            break;
        }
        let Ok(stream) = stream else { continue };
        let sh = sh.clone();
        std::thread::spawn(move || {
            let _ = handle(&sh, stream);
        });
    }
    let _ = std::fs::remove_file(sh.store.dir.join("daemon.json"));
    Ok(())
}

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_request(stream: &mut TcpStream) -> Result<Request, String> {
    stream.set_read_timeout(Some(Duration::from_secs(15))).ok();
    let mut r = BufReader::new(stream);
    let mut line = String::new();
    r.read_line(&mut line).map_err(|e| e.to_string())?;
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().ok_or("empty request")?.to_string(), parts.next().ok_or("no path")?.to_string());
    let mut headers = HashMap::new();
    let mut total = line.len();
    loop {
        let mut h = String::new();
        let n = r.read_line(&mut h).map_err(|e| e.to_string())?;
        total += n;
        if n == 0 || h.trim().is_empty() {
            break;
        }
        if total > 64 * 1024 {
            return Err("headers too long".into());
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if len > 16 * 1024 * 1024 {
        return Err("body too long".into());
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).map_err(|e| e.to_string())?;
    let (path, q) = target.split_once('?').unwrap_or((&target, ""));
    let query = q.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect();
    Ok(Request { method, path: path.to_string(), query, headers, body })
}

fn respond(stream: &mut TcpStream, code: u16, kind: &str, body: &[u8]) -> std::io::Result<()> {
    let what = match code {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Error",
    };
    write!(stream, "HTTP/1.1 {code} {what}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n", body.len())?;
    stream.write_all(body)?;
    stream.flush()
}

fn respond_json(stream: &mut TcpStream, code: u16, j: &Json) -> std::io::Result<()> {
    respond(stream, code, "application/json; charset=utf-8", j.write().as_bytes())
}

fn fail(stream: &mut TcpStream, code: u16, why: &str) -> std::io::Result<()> {
    respond_json(stream, code, &Json::obj(vec![("ok", false.into()), ("error", why.into())]))
}

fn handle(sh: &Arc<Shared>, mut stream: TcpStream) -> std::io::Result<()> {
    let req = match read_request(&mut stream) {
        Ok(r) => r,
        Err(_) => return Ok(()),
    };
    // A page elsewhere that names this machine by a name of its own is not let in: the daemon
    // answers to this machine's names, and to those it was told a proxy uses.
    let host = req.headers.get("host").map(|h| h.rsplit_once(':').filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit())).map(|(n, _)| n).unwrap_or(h.as_str()).trim_matches(['[', ']']).to_ascii_lowercase()).unwrap_or_default();
    // The address it listens on is its own too (a daemon set to listen on the machine's address in its network).
    let own = sh.addr.rsplit_once(':').map(|(a, _)| a.trim_matches(['[', ']']).to_ascii_lowercase()).is_some_and(|a| a == host);
    let ours = own || matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1") || sh.opts.hosts.iter().any(|h| h == "*" || h.eq_ignore_ascii_case(&host));
    if !ours {
        return fail(&mut stream, 403, "this daemon does not answer to that name: pcbcraft daemon --host NAME");
    }
    let trusted = req.headers.get(TOKEN_HEADER).is_some_and(|t| *t == sh.token);
    // A machine that lends its cores shows the key the settings name: it takes trials and gives
    // boards back, and may do nothing else here.
    let lender = trusted || sh.opts.helper_key.as_ref().is_some_and(|k| req.headers.get(TOKEN_HEADER) == Some(k));
    let seg: Vec<&str> = req.path.trim_matches('/').split('/').filter(|s| !s.is_empty()).collect();
    let id = |s: &str| s.parse::<u64>().ok();
    match (req.method.as_str(), seg.as_slice()) {
        ("GET", []) => respond(&mut stream, 200, "text/html; charset=utf-8\r\nContent-Security-Policy: default-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'", PAGE.as_bytes()),
        ("GET", ["api", "health"]) => {
            let (running, queued) = sh.counts();
            respond_json(
                &mut stream,
                200,
                &Json::obj(vec![
                    ("ok", true.into()),
                    ("version", build().into()),
                    ("host", self::host().into()),
                    ("pid", (std::process::id() as usize).into()),
                    ("running", running.into()),
                    ("queued", queued.into()),
                    ("capacity", sh.opts.capacity.into()),
                    ("stale", sh.stale().into()),
                    ("flagged", sh.inner.lock().map(|g| g.flags.len()).unwrap_or(0).into()),
                ]),
            )
        }
        ("GET", ["api", "jobs"]) => {
            let limit: usize = req.query.get("limit").and_then(|v| v.parse().ok()).unwrap_or(50).min(1000);
            let mut ids = sh.store.ids();
            // The runs on hand, looked at once: asked one by one, a long list waited for the lock
            // hundreds of times while the runs of the spare time were on (GitHub #28).
            let hand: BTreeMap<u64, Job> = sh.inner.lock().map(|g| g.jobs.iter().map(|(k, j)| (*k, j.clone())).collect()).unwrap_or_default();
            ids.extend(hand.keys().copied());
            ids.sort_unstable_by(|a, b| b.cmp(a));
            ids.dedup();
            let look = |i: u64| hand.get(&i).cloned().or_else(|| sh.store.job(i));
            let told = |i: u64| -> Option<Json> {
                let job = look(i)?;
                let mut j = job.to_json();
                if let Some(r) = sh.store.read_json(&sh.store.job_dir(i).join("record.json")) {
                    j.set("record", r);
                }
                if job.state == State::Queued {
                    j.set("ahead", hand.values().filter(|o| o.id < i && !o.state.over() && !o.idle).count().into());
                }
                Some(j)
            };
            // ?batch=N: the runs of one batch only. ?parent=N: the runs that one made. ?trials=0:
            // without the trials of the work on flagged boards, which are many and soon forgotten.
            let batch = req.query.get("batch").and_then(|v| v.parse::<f64>().ok());
            let parent = req.query.get("parent").and_then(|v| v.parse::<u64>().ok());
            let trials = req.query.get("trials").map(String::as_str) != Some("0");
            // ?below=N: the runs older than run N, for a list read a page at a time.
            let below = req.query.get("below").and_then(|v| v.parse::<u64>().ok());
            // A run is asked of its file only until the page is full: a store has thousands of
            // trials, and a run made by another is newer than its maker.
            let wanted = |i: &u64| below.is_none_or(|b| *i < b) && ((trials && parent.is_none()) || look(*i).is_some_and(|j| (trials || !(j.idle && j.parent.is_some())) && parent.is_none_or(|p| j.parent == Some(p))));
            // ?board=NAME: the runs of one board, by the name of its file (with or without .kicad_pcb).
            // Each is looked for in the whole store, not among the newest only.
            let board = req.query.get("board").filter(|b| !b.is_empty());
            let of_board = |j: &Json| board.is_none_or(|b| {
                let n = board_of(j);
                n == *b || n.strip_suffix(".kicad_pcb") == Some(b.as_str())
            });
            let fits = |j: &Json| batch.is_none_or(|b| j.get("batch").and_then(|v| v.as_f64()) == Some(b)) && of_board(j);
            // With a database the runs are asked of it: the whole history at once, not file by
            // file. The runs this daemon has on hand are taken as it has them, being newer.
            if let Some(found) = sh.db_jobs(limit, batch, parent, trials, board.map(String::as_str), below) {
                let mut all: BTreeMap<u64, Json> = found.into_iter().filter_map(|j| Some((j.get("id")?.as_f64()? as u64, j))).collect();
                for &id in hand.keys() {
                    if let Some(j) = Some(id).filter(wanted).and_then(told).filter(|j| fits(j)) {
                        all.insert(id, j);
                    }
                }
                let jobs: Vec<Json> = all.into_values().rev().take(limit).collect();
                return respond_json(&mut stream, 200, &Json::obj(vec![("jobs", Json::Arr(jobs)), ("from", "database".into())]));
            }
            let jobs: Vec<Json> = ids.into_iter().take_while(|i| parent.is_none_or(|p| *i > p)).filter(wanted).filter_map(told).filter(|j| fits(j)).take(limit).collect();
            respond_json(&mut stream, 200, &Json::obj(vec![("jobs", Json::Arr(jobs))]))
        }
        ("POST", ["api", "jobs"]) => {
            if !trusted {
                return fail(&mut stream, 403, "starting a run takes the token of this user's daemon");
            }
            let body = Json::parse(&String::from_utf8_lossy(&req.body)).unwrap_or(Json::Null);
            match sh.submit(&body) {
                Ok(id) => respond_json(&mut stream, 200, &Json::obj(vec![("ok", true.into()), ("id", (id as usize).into())])),
                Err(e) => fail(&mut stream, 400, &e),
            }
        }
        ("GET", ["api", "jobs", n]) => match id(n).and_then(|i| job_json(sh, i)) {
            Some(j) => respond_json(&mut stream, 200, &j),
            None => fail(&mut stream, 404, "no such run"),
        },
        ("GET", ["api", "jobs", n, which @ ("out" | "err")]) => match id(n) {
            // ?from=N: what was said after the first N bytes (a page that follows the run).
            Some(i) => {
                let all = std::fs::read(sh.store.job_dir(i).join(format!("{which}.txt"))).unwrap_or_default();
                let from = req.query.get("from").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0).min(all.len());
                respond(&mut stream, 200, "text/plain; charset=utf-8", &all[from..])
            }
            None => fail(&mut stream, 404, "no such run"),
        },
        ("GET", ["api", "jobs", n, which @ ("in.svg" | "out.svg")]) => match id(n).map(|i| sh.picture(i, *which == "out.svg")) {
            Some(Ok(svg)) => respond(&mut stream, 200, "image/svg+xml", &svg),
            Some(Err(e)) => fail(&mut stream, 404, &e),
            None => fail(&mut stream, 404, "no such run"),
        },
        ("GET", ["api", "options"]) => respond_json(
            &mut stream,
            200,
            &Json::obj(vec![
                ("view_only", sh.opts.view_only.into()),
                ("again", Json::Obj(sh.opts.again.iter().map(|(c, o)| (c.clone(), Json::Arr(o.iter().map(|x| x.as_str().into()).collect()))).collect())),
            ]),
        ),
        ("POST", ["api", "forget"]) => {
            if !trusted {
                return fail(&mut stream, 403, "forgetting runs takes the token of this user's daemon");
            }
            let body = Json::parse(&String::from_utf8_lossy(&req.body)).unwrap_or(Json::Null);
            let ids: Vec<u64> = body.get("ids").map(|a| a.as_arr().iter().filter_map(|x| x.as_f64()).map(|x| x as u64).collect()).unwrap_or_default();
            respond_json(&mut stream, 200, &Json::obj(vec![("ok", true.into()), ("forgotten", sh.forget(&ids).into())]))
        }
        ("POST", ["api", "jobs", n, "again"]) => {
            // Asked by the page, not by a page elsewhere: a request a foreign page cannot make
            // without asking first (JSON), and from where the daemon itself is.
            let json = req.headers.get("content-type").is_some_and(|t| t.starts_with("application/json"));
            let same = req.headers.get("origin").is_none_or(|o| o.split_once("://").map(|x| x.1) == req.headers.get("host").map(String::as_str));
            if !json || !same {
                return fail(&mut stream, 403, "asked from elsewhere");
            }
            let who = sh.opts.user_header.as_ref().and_then(|h| req.headers.get(&h.to_ascii_lowercase())).cloned().unwrap_or_else(|| "page".into());
            let body = Json::parse(&String::from_utf8_lossy(&req.body)).unwrap_or(Json::Null);
            match id(n).ok_or("no such run".to_string()).and_then(|i| sh.again(i, &body, who)) {
                Ok(new) => respond_json(&mut stream, 200, &Json::obj(vec![("ok", true.into()), ("id", (new as usize).into())])),
                Err(e) => fail(&mut stream, 400, &e),
            }
        }
        ("GET", ["api", "jobs", n, "follow"]) => match id(n).filter(|i| sh.job(*i).is_some()) {
            Some(i) => follow(sh, &mut stream, i),
            None => fail(&mut stream, 404, "no such run"),
        },
        ("POST", ["api", "jobs", n, "cancel"]) => {
            if !trusted {
                return fail(&mut stream, 403, "ending a run takes the token of this user's daemon");
            }
            let done = id(n).is_some_and(|i| sh.cancel(i));
            respond_json(&mut stream, 200, &Json::obj(vec![("ok", done.into())]))
        }
        ("GET", ["api", "optimise"]) => respond_json(&mut stream, 200, &sh.flags_json()),
        ("POST", ["api", "optimise"]) => {
            if !trusted {
                return fail(&mut stream, 403, "flagging a board takes the token of this user's daemon");
            }
            let body = Json::parse(&String::from_utf8_lossy(&req.body)).unwrap_or(Json::Null);
            match sh.flag(&body) {
                Ok(f) => {
                    sh.tend();
                    respond_json(&mut stream, 200, &Json::obj(vec![("ok", true.into()), ("board", f.board.as_str().into())]))
                }
                Err(e) => fail(&mut stream, 400, &e),
            }
        }
        ("POST", ["api", "optimise", "off"]) => {
            if !trusted {
                return fail(&mut stream, 403, "taking a flag off takes the token of this user's daemon");
            }
            let body = Json::parse(&String::from_utf8_lossy(&req.body)).unwrap_or(Json::Null);
            let done = body.get("board").and_then(|b| b.as_str()).is_some_and(|b| sh.unflag(b));
            respond_json(&mut stream, 200, &Json::obj(vec![("ok", done.into())]))
        }
        ("POST", ["api", "work", "take"]) => {
            if !lender {
                return fail(&mut stream, 403, "taking work from this daemon takes the key its settings name (helpers.key)");
            }
            let body = Json::parse(&String::from_utf8_lossy(&req.body)).unwrap_or(Json::Null);
            match sh.work_take(&body) {
                Ok(j) => respond_json(&mut stream, 200, &j),
                Err(e) => fail(&mut stream, 400, &e),
            }
        }
        ("GET", ["api", "work", "build", target]) => {
            if !lender {
                return fail(&mut stream, 403, "taking work from this daemon takes the key its settings name (helpers.key)");
            }
            match sh.held_build(target).and_then(|_| std::fs::read(sh.store.dir.join("builds").join(target).join("pcbcraft")).ok()) {
                Some(b) => respond(&mut stream, 200, "application/octet-stream", &b),
                None => fail(&mut stream, 404, "no pcbcraft is held here for that kind of machine"),
            }
        }
        ("GET", ["api", "work", n, "file", k]) => {
            if !lender {
                return fail(&mut stream, 403, "taking work from this daemon takes the key its settings name (helpers.key)");
            }
            match id(n).zip(k.parse::<usize>().ok()).ok_or("no such trial".to_string()).and_then(|(i, k)| sh.work_file(i, k)) {
                Ok(b) => respond(&mut stream, 200, "application/octet-stream", &b),
                Err(e) => fail(&mut stream, 404, &e),
            }
        }
        ("POST", ["api", "work", n, what @ ("done" | "fail")]) => {
            if !lender {
                return fail(&mut stream, 403, "taking work from this daemon takes the key its settings name (helpers.key)");
            }
            let helper = req.query.get("helper").cloned().unwrap_or_default();
            let done = match (id(n), *what) {
                (Some(i), "done") => sh.work_done(i, &helper, &req.body, req.query.get("seconds").and_then(|v| v.parse().ok()).unwrap_or(0.0)),
                (Some(i), _) => sh.work_fail(i, &helper, &String::from_utf8_lossy(&req.body)),
                (None, _) => Err("no such trial".into()),
            };
            match done {
                Ok(()) => respond_json(&mut stream, 200, &Json::obj(vec![("ok", true.into())])),
                Err(e) => fail(&mut stream, 404, &e),
            }
        }
        ("POST", ["api", "stop"]) => {
            if !trusted {
                return fail(&mut stream, 403, "stopping the daemon takes its token");
            }
            respond_json(&mut stream, 200, &Json::obj(vec![("ok", true.into())]))?;
            sh.stop();
            Ok(())
        }
        ("GET", ["api", "blobs", sha]) if sha.len() == 64 && sha.bytes().all(|c| c.is_ascii_hexdigit()) => match std::fs::read(sh.store.blob_path(&sha.to_ascii_lowercase())) {
            Ok(b) => {
                // ?name=FILE: the name the file is saved under.
                let name: String = req.query.get("name").map(|n| n.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')).take(120).collect()).unwrap_or_default();
                let kind = if name.is_empty() { "application/octet-stream".to_string() } else { format!("application/octet-stream\r\nContent-Disposition: attachment; filename=\"{name}\"") };
                respond(&mut stream, 200, &kind, &b)
            }
            Err(_) => fail(&mut stream, 404, "no such file"),
        },
        _ => fail(&mut stream, 404, "nothing here"),
    }
}

fn job_json(sh: &Arc<Shared>, id: u64) -> Option<Json> {
    let mut j = sh.job(id)?.to_json();
    if let Some(r) = sh.store.read_json(&sh.store.job_dir(id).join("record.json")) {
        j.set("record", r);
    }
    if sh.job(id).is_some_and(|x| x.state == State::Queued) {
        j.set("ahead", sh.ahead(id).into());
    }
    Some(j)
}

/// What a run says, as it says it: frames `o N` and `e N` (N bytes of its output and of its
/// errors follow), `q N` (it waits behind N runs), `h` (still here) and at the end `x CODE`.
/// When the one following an attached run goes away, the run is ended.
fn follow(sh: &Arc<Shared>, stream: &mut TcpStream, id: u64) -> std::io::Result<()> {
    if let Ok(mut g) = sh.inner.lock() {
        if let Some(l) = g.live.get_mut(&id) {
            l.followed = true;
        }
    }
    let dir = sh.store.job_dir(id);
    let r = (|| -> std::io::Result<()> {
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/x-pcbcraft-follow\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")?;
        let (mut at_out, mut at_err) = (0u64, 0u64);
        let mut ahead = usize::MAX;
        let mut beat = Instant::now();
        loop {
            let job = sh.job(id);
            let over = job.as_ref().is_none_or(|j| j.state.over());
            if let Some(j) = &job {
                if j.state == State::Queued {
                    let n = sh.ahead(id);
                    if n != ahead {
                        ahead = n;
                        writeln!(stream, "q {n}")?;
                    }
                }
            }
            let mut sent = false;
            for (tag, name, at) in [('o', "out.txt", &mut at_out), ('e', "err.txt", &mut at_err)] {
                let Ok(mut f) = std::fs::File::open(dir.join(name)) else { continue };
                use std::io::Seek;
                if f.seek(std::io::SeekFrom::Start(*at)).is_err() {
                    continue;
                }
                let mut buf = Vec::new();
                f.read_to_end(&mut buf)?;
                if !buf.is_empty() {
                    writeln!(stream, "{tag} {}", buf.len())?;
                    stream.write_all(&buf)?;
                    *at += buf.len() as u64;
                    sent = true;
                }
            }
            if over && !sent {
                let code = job.map(|j| match j.state {
                    State::Cancelled => 130,
                    State::Lost => 1,
                    _ => j.exit.unwrap_or(1),
                });
                writeln!(stream, "x {}", code.unwrap_or(1))?;
                return stream.flush();
            }
            if sent || beat.elapsed() > Duration::from_millis(500) {
                if !sent {
                    writeln!(stream, "h")?;
                }
                stream.flush()?;
                beat = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(if sent { 20 } else { 80 }));
        }
    })();
    if r.is_err() && sh.job(id).is_some_and(|j| j.attached && !j.state.over()) {
        sh.cancel(id);
    }
    r
}

/// The page of a daemon: its runs, each run with what it read and wrote, runs side by side, and
/// a run made again with other parameters.
const PAGE: &str = include_str!("service.html");

// ---------------------------------------------------------------------------------------------
// The command's side
// ---------------------------------------------------------------------------------------------

/// How the error of a request starts that the daemon did not answer in time.
const SLOW: &str = "the pcbcraft daemon gave no answer";

pub struct Client {
    pub addr: String,
    token: String,
}

fn http(addr: &str, method: &str, path: &str, token: &str, body: Option<&str>, wait: Duration) -> Result<(u16, Vec<u8>), String> {
    http_bytes(addr, method, path, token, body.unwrap_or("").as_bytes(), wait)
}

/// One request to a daemon at `addr` (address:port), the body as it is: the answer's code and body.
pub fn http_bytes(addr: &str, method: &str, path: &str, token: &str, body: &[u8], wait: Duration) -> Result<(u16, Vec<u8>), String> {
    let sock = addr.parse::<std::net::SocketAddr>().map_err(|e| format!("{addr}: {e}"))?;
    let mut s = TcpStream::connect_timeout(&sock, Duration::from_millis(800)).map_err(|e| format!("{addr}: {e}"))?;
    s.set_read_timeout(Some(wait)).ok();
    s.set_write_timeout(Some(wait)).ok();
    write!(s, "{method} {path} HTTP/1.1\r\nHost: {addr}\r\n{TOKEN_HEADER}: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).map_err(|e| e.to_string())?;
    s.write_all(body).map_err(|e| e.to_string())?;
    let mut all = Vec::new();
    s.read_to_end(&mut all).map_err(|e| match e.kind() {
        // What the system says of a wait that ran out ("Resource temporarily unavailable") tells nobody what it was.
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => format!("{SLOW} in {} s", wait.as_secs()),
        _ => e.to_string(),
    })?;
    let cut = all.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no answer")?;
    let head = String::from_utf8_lossy(&all[..cut]).to_string();
    let code = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or("no answer")?;
    Ok((code, all[cut + 4..].to_vec()))
}

/// The runs as the files of a store have them, the newest first, for when its daemon is slow.
pub fn kept_jobs(store: &Path, limit: usize, fits: &dyn Fn(&Json) -> bool) -> Vec<Json> {
    let store = Store { dir: store.to_path_buf() };
    store.ids().into_iter().filter_map(|i| store.job_json(i)).filter(|j| fits(j)).take(limit).collect()
}

fn health_of(addr: &str) -> Option<Json> {
    let (code, body) = http(addr, "GET", "/api/health", "", None, Duration::from_secs(2)).ok()?;
    let j = Json::parse(&String::from_utf8_lossy(&body)).ok()?;
    (code == 200 && j.get("ok").and_then(|v| v.as_bool()) == Some(true)).then_some(j)
}

fn daemon_info(store: &Path) -> Option<(String, String)> {
    let j = Json::parse(&std::fs::read_to_string(store.join("daemon.json")).ok()?).ok()?;
    Some((j.get("addr")?.as_str()?.to_string(), j.get("token")?.as_str()?.to_string()))
}

impl Client {
    /// The daemon of this user. With `start`, one is started when none answers.
    pub fn connect(start: bool) -> Result<Client, String> {
        let store = store_dir();
        let find = || -> Option<Client> {
            let (addr, token) = daemon_info(&store)?;
            let addr = std::env::var(ADDR_ENV).ok().filter(|a| !a.is_empty()).unwrap_or(addr);
            health_of(&addr).map(|_| Client { addr, token })
        };
        if let Some(c) = find() {
            return Ok(c);
        }
        if !start {
            return Err("no pcbcraft daemon is running here".into());
        }
        Store::open(&store)?;
        let exe = daemon_exe()?;
        let log = std::fs::OpenOptions::new().create(true).append(true).open(store.join("daemon.log")).map_err(|e| format!("{}: {e}", store.join("daemon.log").display()))?;
        let mut c = Command::new(exe);
        c.arg("daemon").stdin(Stdio::null()).stdout(log.try_clone().map_err(|e| e.to_string())?).stderr(log);
        if let Ok(a) = std::env::var(ADDR_ENV) {
            if !a.is_empty() {
                c.args(["--listen", &a]);
            }
        }
        // Its own group: what ends the command (Ctrl-C) does not end the daemon.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            c.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0000_0008 | 0x0000_0200); // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        }
        c.spawn().map_err(|e| format!("the daemon could not be started: {e}"))?;
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(60));
            if let Some(c) = find() {
                return Ok(c);
            }
        }
        Err(format!("the daemon did not come up: see {}", store.join("daemon.log").display()))
    }

    fn call(&self, method: &str, path: &str, body: Option<&Json>) -> Result<Json, String> {
        let (code, bytes) = http(&self.addr, method, path, &self.token, body.map(|b| b.write()).as_deref(), Duration::from_secs(20))?;
        let j = Json::parse(&String::from_utf8_lossy(&bytes)).map_err(|e| format!("the daemon answered what cannot be read: {e}"))?;
        if code != 200 {
            return Err(j.get("error").and_then(|e| e.as_str()).unwrap_or("the daemon refused").to_string());
        }
        Ok(j)
    }

    pub fn health(&self) -> Result<Json, String> {
        self.call("GET", "/api/health", None)
    }

    /// Ask for a run of this command line, from the folder and with the environment the
    /// command was called in. The number of the run.
    pub fn submit(&self, argv: &[String], attached: bool) -> Result<u64, String> {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        self.submit_as(argv, &cwd, &exe, attached)
    }

    /// As `submit`, for a run of another pcbcraft binary from another folder.
    pub fn submit_as(&self, argv: &[String], cwd: &Path, exe: &Path, attached: bool) -> Result<u64, String> {
        self.post(argv, cwd, exe, attached, Vec::new())
    }

    /// A run left with the daemon whose board stays in the store (`pcbcraft queue add`), one of
    /// a batch: `batch` 0 starts one, the number of its first run joins it.
    pub fn submit_kept(&self, argv: &[String], batch: u64, note: &str, idle: bool) -> Result<u64, String> {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        // A run for spare time may start hours from now, when the program at this path may be
        // another build: it runs a copy of this one, which its record names.
        let exe = if idle { pinned_exe(&exe)? } else { exe };
        self.post(argv, &cwd, &exe, false, vec![("keep", true.into()), ("batch", Json::Num(batch as f64)), ("note", note.into()), ("idle", idle.into())])
    }

    /// A branch of the explore that is run `parent`, left with the daemon by that explore.
    pub fn submit_branch(&self, argv: &[String], cwd: &Path, parent: u64, note: &str) -> Result<u64, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        self.post(argv, cwd, &exe, false, vec![("parent", Json::Num(parent as f64)), ("note", note.into())])
    }

    /// As `submit_branch`, for a trial that reads only `needs` in its folder and writes `gives`
    /// there, all named in its words by their names alone: one another machine may do.
    pub fn submit_trial(&self, argv: &[String], cwd: &Path, parent: u64, note: &str, needs: &[String], gives: &str) -> Result<u64, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        self.post(argv, cwd, &exe, false, vec![("parent", Json::Num(parent as f64)), ("note", note.into()), ("needs", Json::Arr(needs.iter().map(|n| n.as_str().into()).collect())), ("gives", gives.into())])
    }

    /// The runs of a batch, the newest first.
    pub fn batch(&self, batch: u64) -> Result<Vec<Json>, String> {
        Ok(self.call("GET", &format!("/api/jobs?limit=1000&batch={batch}"), None)?.get("jobs").map(|j| j.as_arr().to_vec()).unwrap_or_default())
    }

    fn post(&self, argv: &[String], cwd: &Path, exe: &Path, attached: bool, more: Vec<(&str, Json)>) -> Result<u64, String> {
        let env: Vec<(String, Json)> = std::env::vars().map(|(k, v)| (k, Json::Str(v))).collect();
        let who = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
        let mut fields = vec![
            ("argv", Json::Arr(argv.iter().map(|s| s.as_str().into()).collect())),
            ("cwd", cwd.to_string_lossy().to_string().into()),
            ("exe", exe.to_string_lossy().to_string().into()),
            ("env", Json::Obj(env)),
            ("who", who.into()),
            ("attached", attached.into()),
            ("version", build().into()),
        ];
        fields.extend(more);
        let body = Json::obj(fields);
        let j = self.call("POST", "/api/jobs", Some(&body))?;
        j.get("id").and_then(|v| v.as_f64()).map(|n| n as u64).ok_or_else(|| "the daemon gave no number".to_string())
    }

    /// Follow a run to its end: what it says goes to `out` and `err` as it comes, `waiting` is
    /// told how many runs are before it while it waits. The exit code of the run.
    pub fn follow(&self, id: u64, out: &mut dyn Write, err: &mut dyn Write, waiting: &mut dyn FnMut(usize)) -> Result<i32, String> {
        let sock = self.addr.parse::<std::net::SocketAddr>().map_err(|e| e.to_string())?;
        let mut s = TcpStream::connect_timeout(&sock, Duration::from_secs(2)).map_err(|e| format!("{}: {e}", self.addr))?;
        s.set_read_timeout(Some(Duration::from_secs(30))).ok();
        write!(s, "GET /api/jobs/{id}/follow HTTP/1.1\r\nHost: {}\r\n{TOKEN_HEADER}: {}\r\nConnection: close\r\n\r\n", self.addr, self.token).map_err(|e| e.to_string())?;
        let mut r = BufReader::new(s);
        let gone = || "the daemon went away while the run was on".to_string();
        let mut line = String::new();
        r.read_line(&mut line).map_err(|_| gone())?;
        if line.split_whitespace().nth(1) != Some("200") {
            return Err(format!("run {id}: the daemon does not know it"));
        }
        loop {
            line.clear();
            if r.read_line(&mut line).map_err(|_| gone())? == 0 {
                return Err(gone());
            }
            if line.trim().is_empty() {
                break;
            }
        }
        loop {
            line.clear();
            if r.read_line(&mut line).map_err(|_| gone())? == 0 {
                return Err(gone());
            }
            let (tag, n) = line.trim_end().split_once(' ').unwrap_or((line.trim_end(), ""));
            match tag {
                "o" | "e" => {
                    let mut buf = vec![0u8; n.parse().map_err(|_| gone())?];
                    r.read_exact(&mut buf).map_err(|_| gone())?;
                    let to: &mut dyn Write = if tag == "o" { &mut *out } else { &mut *err };
                    // A reader that has seen enough (| head) ends the following, and with it the run.
                    if to.write_all(&buf).and_then(|_| to.flush()).is_err() {
                        return Ok(141);
                    }
                }
                "q" => waiting(n.parse().unwrap_or(0)),
                "x" => return Ok(n.parse().unwrap_or(1)),
                _ => {}
            }
        }
    }

    /// The newest runs of a batch or of a board, looked for in the whole store.
    pub fn jobs_of(&self, limit: usize, batch: Option<u64>, board: Option<&str>) -> Result<Vec<Json>, String> {
        let mut q = format!("/api/jobs?limit={limit}");
        if let Some(b) = batch {
            q.push_str(&format!("&batch={b}"));
        }
        if let Some(b) = board {
            q.push_str(&format!("&board={}", b.bytes().map(|c| if c.is_ascii_alphanumeric() || b"-._~".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") }).collect::<String>()));
        }
        self.listed(&q, || {
            let fits = |j: &Json| batch.is_none_or(|b| j.get("batch").and_then(|v| v.as_f64()) == Some(b as f64)) && board.is_none_or(|b| { let n = board_of(j); n == b || n.strip_suffix(".kicad_pcb") == Some(b) });
            kept_jobs(&store_dir(), limit, &fits)
        })
    }

    pub fn jobs(&self, limit: usize) -> Result<Vec<Json>, String> {
        self.listed(&format!("/api/jobs?limit={limit}"), || kept_jobs(&store_dir(), limit, &|_| true))
    }

    /// The runs the daemon lists, or as their files have them where it gives no answer in time.
    fn listed(&self, q: &str, files: impl Fn() -> Vec<Json>) -> Result<Vec<Json>, String> {
        match self.call("GET", q, None) {
            Ok(j) => Ok(j.get("jobs").map(|j| j.as_arr().to_vec()).unwrap_or_default()),
            // Only a daemon of this machine: another's files are not here.
            Err(e) if e.starts_with(SLOW) && self.addr.starts_with("127.") => {
                eprintln!("note       {e}: the runs are listed from their files");
                Ok(files())
            }
            Err(e) => Err(e),
        }
    }

    pub fn job(&self, id: u64) -> Result<Json, String> {
        self.call("GET", &format!("/api/jobs/{id}"), None)
    }

    pub fn text(&self, id: u64, which: &str) -> Result<String, String> {
        let (code, bytes) = http(&self.addr, "GET", &format!("/api/jobs/{id}/{which}"), &self.token, None, Duration::from_secs(20))?;
        if code != 200 {
            return Err(format!("run {id}: the daemon does not know it"));
        }
        Ok(String::from_utf8_lossy(&bytes).to_string())
    }

    pub fn cancel(&self, id: u64) -> Result<bool, String> {
        Ok(self.call("POST", &format!("/api/jobs/{id}/cancel"), None)?.get("ok").and_then(|v| v.as_bool()).unwrap_or(false))
    }

    pub fn stop(&self) -> Result<(), String> {
        self.call("POST", "/api/stop", None).map(|_| ())
    }

    /// Have the daemon forget trials that are over and were looked at (the work on a flagged
    /// board tries hundreds a round).
    pub fn forget(&self, ids: &[u64]) -> Result<(), String> {
        let body = Json::obj(vec![("ids", Json::Arr(ids.iter().map(|i| Json::Num(*i as f64)).collect()))]);
        self.call("POST", "/api/forget", Some(&body)).map(|_| ())
    }

    /// Flag a board for the machine's spare time; `words` are what the work is started with.
    /// The board as the daemon names it.
    pub fn flag(&self, board: &Path, words: &[String]) -> Result<String, String> {
        let who = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
        let body = Json::obj(vec![("board", here(board).into()), ("who", who.into()), ("words", Json::Arr(words.iter().map(|w| w.as_str().into()).collect()))]);
        let j = self.call("POST", "/api/optimise", Some(&body))?;
        Ok(j.get("board").and_then(|b| b.as_str()).unwrap_or_default().to_string())
    }

    pub fn unflag(&self, board: &Path) -> Result<bool, String> {
        let body = Json::obj(vec![("board", here(board).into())]);
        Ok(self.call("POST", "/api/optimise/off", Some(&body))?.get("ok").and_then(|v| v.as_bool()).unwrap_or(false))
    }

    /// The flagged boards and how much of the machine they have now.
    pub fn flags(&self) -> Result<Json, String> {
        self.call("GET", "/api/optimise", None)
    }
}

/// The pcbcraft a daemon is started with. For the user's own store it is the one installed (on
/// the path, or `PCBCRAFT_DAEMON_EXE`), whichever pcbcraft asks: the daemon of the machine
/// serves everyone, and a build tried in a working copy would otherwise become it as soon as the
/// daemon makes way (it does whenever its own file changes), with a signature the machine has
/// not seen and the half-done work of that copy. The runs that build asks for still run with
/// it: a run keeps the program that asked for it. A store of its own (`PCBCRAFT_SERVICE`, as
/// tests have) has a daemon of the pcbcraft that asks.
pub fn daemon_exe() -> Result<PathBuf, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    if std::env::var(STORE_ENV).is_ok_and(|d| !d.is_empty()) {
        return Ok(me);
    }
    let named = std::env::var_os(DAEMON_EXE_ENV).filter(|v| !v.is_empty()).map(PathBuf::from);
    let installed = named.or_else(|| {
        let name = if cfg!(windows) { "pcbcraft.exe" } else { "pcbcraft" };
        std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
    });
    Ok(installed.and_then(|p| p.canonicalize().ok()).unwrap_or(me))
}

/// The daemon whose store this is, as its `daemon.json` names it; `token` in place of its own
/// (a test of what a stranger may do).
pub fn client_at(store: &Path, token: Option<&str>) -> Option<Client> {
    let (addr, own) = daemon_info(store)?;
    Some(Client { addr, token: token.map(str::to_string).unwrap_or(own) })
}
