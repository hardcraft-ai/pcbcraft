// SPDX-License-Identifier: Apache-2.0
//! A machine lends its spare cores to the daemon of another (`pcbcraft lend ADDR`).
//!
//! It asks that daemon for trials of the work on flagged boards (`pcbcraft optimise`), does as
//! many at a time as its own hour, its own load and its free memory leave room for, at the lowest
//! priority, and gives the boards back. A laptop that is taken away, or a machine that turns out
//! slow, costs nothing: the daemon queues again what stays silent and takes back what is late.
//!
//! What comes in is a board, the files of its rules, and a command of a kind known here with
//! names and numbers: one net laid again, what is open routed, parts pushed. Every word of it is
//! checked before anything runs, the files have the names the command names and no others, and
//! the command runs in a folder of its own. The daemon measures every board it gets back itself:
//! what a lending machine says of a board is never taken for the board.

use crate::json::Json;
use crate::optimise::Hours;
use crate::service::{self, bare, http_bytes};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub struct Options {
    /// The daemon the cores are lent to, as HOST:PORT, and the key its settings name.
    pub to: String,
    pub key: String,
    /// What this machine is called there.
    pub name: String,
    /// The hours and shares of this machine's own cores.
    pub hours: Hours,
    /// Never more trials at once than this.
    pub jobs: Option<usize>,
    /// The megabytes of memory that must be free for each trial started.
    pub min_free: u64,
    /// Take the pcbcraft the daemon holds for machines like this one when it is another build.
    pub follow: bool,
    /// Where the files of the trials are laid.
    pub dir: PathBuf,
    /// The pcbcraft that does the trials: this one, unless a test says otherwise.
    pub exe: Option<PathBuf>,
    /// The load of the machine and the hour, when a test says them instead of the machine.
    pub gauge: Option<(Option<f64>, u32)>,
    pub poll: Duration,
}

/// The name of this machine, as far as it can be told.
pub fn host() -> String {
    let said = Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let name: String = said.split('.').next().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(40).collect();
    if name.is_empty() {
        "machine".into()
    } else {
        name
    }
}

impl Options {
    pub fn new() -> Options {
        Options { to: String::new(), key: String::new(), name: host(), hours: Hours::default(), jobs: None, min_free: 500, follow: false, dir: service::store_dir().join("lend"), exe: None, gauge: None, poll: Duration::from_secs(3) }
    }

    /// What the store's `settings.json` says: `lend` (`to`, `key`, `name`, `jobs`, `min_free`,
    /// `follow`) and `optimise` (the hours and shares, as for a daemon). The command line is set
    /// after this and wins.
    pub fn take_settings(&mut self, store: &Path) -> Result<(), String> {
        let file = store.join(service::SETTINGS);
        let Ok(text) = std::fs::read_to_string(&file) else { return Ok(()) };
        let j = Json::parse(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        if let Some(o) = j.get("optimise") {
            self.hours = Hours::from_json(o).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        let Some(l) = j.get("lend") else { return Ok(()) };
        let s = |k: &str| l.get(k).and_then(|v| v.as_str()).filter(|v| !v.is_empty()).map(str::to_string);
        if let Some(v) = s("to") {
            self.to = v;
        }
        if let Some(v) = s("key") {
            self.key = v;
        }
        if let Some(v) = s("name") {
            self.name = v;
        }
        if let Some(n) = l.get("jobs").and_then(|v| v.as_f64()) {
            self.jobs = Some(n as usize);
        }
        if let Some(n) = l.get("min_free").and_then(|v| v.as_f64()) {
            self.min_free = n.max(0.0) as u64;
        }
        if let Some(f) = l.get("follow").and_then(|v| v.as_bool()) {
            self.follow = f;
        }
        Ok(())
    }
}

impl Default for Options {
    fn default() -> Options {
        Options::new()
    }
}

/// What was done while lending.
#[derive(Default, Debug, Clone)]
pub struct Tally {
    pub done: usize,
    pub failed: usize,
    /// The build of the pcbcraft that was put in the place of this one (`follow`): the lending
    /// ended there, for whoever started it to go on as that one.
    pub followed: Option<String>,
}

/// Is this a trial of a kind known here, on the files it came with and no others? The words are
/// those `optimise` makes: `route BOARD --link NET --anew -o OUT`, `route BOARD --rest` with a
/// few numbers, `optimise --trial BOARD --push REF:DX,DY ... -o OUT`, `optimise --trial BOARD
/// --neck NET --stub MM -o OUT`.
pub fn check(argv: &[String], files: &[String], gives: &str) -> Result<(), String> {
    let word = |i: usize| argv.get(i).map(String::as_str);
    if !bare(gives) || !gives.ends_with(".kicad_pcb") || files.iter().any(|f| !bare(f)) || files.iter().any(|f| f == gives) {
        return Err("the files of the trial are not named by their names alone".into());
    }
    let (board, rest, known): (Option<&str>, usize, &[(&str, usize)]) = match (word(0), word(1)) {
        (Some("route"), _) => (word(1), 2, &[("--link", 1), ("--anew", 0), ("--rest", 0), ("--via-cost", 1), ("--dir-penalty", 1), ("--turn-cost", 1), ("--no-axial", 0), ("--fanout-pitch", 1), ("--layer-cost", 1), ("-o", 1)]),
        (Some("optimise"), Some("--trial")) => (word(2), 3, &[("--push", 1), ("--neck", 1), ("--stub", 1), ("-o", 1)]),
        _ => return Err("not a trial of a kind known to this pcbcraft".into()),
    };
    if !board.is_some_and(|b| b.ends_with(".kicad_pcb") && files.iter().any(|f| f == b)) {
        return Err("the trial names a board that did not come with it".into());
    }
    let number = |v: &str| v.parse::<f64>().is_ok_and(|x| x.is_finite());
    let mut i = rest;
    let mut out = false;
    while let Some(w) = word(i) {
        let Some((_, takes)) = known.iter().find(|(k, _)| *k == w) else { return Err(format!("{w}: not a word of a trial known to this pcbcraft")) };
        let value = if *takes == 1 { Some(word(i + 1).ok_or_else(|| format!("{w}: a value is missing"))?) } else { None };
        let fits = match (w, value) {
            ("-o", Some(v)) => {
                out = true;
                v == gives
            }
            // A net by its name: any text that is one line and not an option.
            ("--link" | "--neck", Some(v)) => !v.is_empty() && v.len() <= 300 && !v.starts_with("--") && !v.chars().any(|c| c.is_control()),
            ("--push", Some(v)) => v.split_once(':').is_some_and(|(part, by)| !part.is_empty() && part.len() <= 60 && !part.chars().any(|c| c.is_control() || c == '/') && by.split_once(',').is_some_and(|(x, y)| number(x) && number(y))),
            // A copper layer's name and a factor: F.Cu=2.
            ("--layer-cost", Some(v)) => v.len() <= 200 && v.split(',').all(|p| p.split_once('=').is_some_and(|(l, f)| !l.is_empty() && l.len() <= 40 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_') && number(f))),
            (_, Some(v)) => number(v),
            (_, None) => true,
        };
        if !fits {
            return Err(format!("{w}: not what a trial says there"));
        }
        i += 1 + takes;
    }
    if !out {
        return Err("the trial does not say where its board goes".into());
    }
    Ok(())
}

struct Held {
    id: u64,
    child: Child,
    dir: PathBuf,
    gives: String,
    since: Instant,
}

/// A trial that is over here and waits to be told to the daemon.
struct Ready {
    id: u64,
    what: Result<Vec<u8>, String>,
    seconds: f64,
    since: Instant,
}

/// HOST:PORT as the address the daemon is asked at; the port of a daemon when none is named.
fn resolve(to: &str) -> Result<String, String> {
    use std::net::ToSocketAddrs;
    let named = if to.rsplit_once(':').is_some_and(|(_, p)| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) { to.to_string() } else { format!("{to}:{}", service::DEFAULT_ADDR.rsplit_once(':').map(|x| x.1).unwrap_or("7262")) };
    let mut all: Vec<std::net::SocketAddr> = named.to_socket_addrs().map_err(|e| format!("{to}: {e}"))?.collect();
    // A daemon listens on one address: the plain one first.
    all.sort_by_key(|a| !a.is_ipv4());
    all.first().map(|a| a.to_string()).ok_or_else(|| format!("{to}: no such machine"))
}

fn end(h: &mut Held) {
    let _ = h.child.kill();
    let _ = h.child.wait();
    let _ = std::fs::remove_dir_all(&h.dir);
}

/// Lend until `stop` is set. `log` is told what a person watching would want to know.
pub fn run(o: &Options, stop: &AtomicBool, log: &(dyn Fn(String) + Sync)) -> Result<Tally, String> {
    if o.to.is_empty() {
        return Err("lend: which daemon are the cores lent to?".into());
    }
    if o.key.is_empty() {
        return Err("lend: the key the daemon's settings name is missing (--key, or lend.key in the settings of the store here)".into());
    }
    let exe = match &o.exe {
        Some(e) => e.clone(),
        None => std::env::current_exe().map_err(|e| e.to_string())?,
    };
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let (cache, work) = (o.dir.join("cache"), o.dir.join("work"));
    // What a lending before this one left behind is of no use.
    let _ = std::fs::remove_dir_all(&work);
    let _ = std::fs::remove_dir_all(&cache);
    for d in [&cache, &work] {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let target = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let mine = service::build();
    let mut held: Vec<Held> = Vec::new();
    let mut ready: Vec<Ready> = Vec::new();
    // The files in the cache by their SHA-256, and when each was last of use.
    let mut used: Vec<(String, Instant)> = Vec::new();
    let mut gauge: Option<(Instant, Option<f64>, u32)> = None;
    let mut tally = Tally::default();
    let mut heard: Option<Instant> = None;
    let mut up = false;
    let mut told = (0usize, 0usize);
    let mut refused = String::new();
    // Trials the daemon said it has for a machine with room, and whether this one runs on its
    // battery (asked now and then): the machine is not measured while there is nothing to do.
    let mut waiting = 1usize;
    let mut battery: Option<(Instant, bool)> = None;
    // How many times in a row the daemon did not answer: a machine carried elsewhere asks ever
    // more seldom.
    let mut away = 0u32;
    while !stop.load(Ordering::SeqCst) {
        // The trials that have ended.
        let mut i = 0;
        while i < held.len() {
            let over = match held[i].child.try_wait() {
                Ok(Some(_)) => true,
                Ok(None) if held[i].since.elapsed() > Duration::from_secs(1800) => {
                    let _ = held[i].child.kill();
                    let _ = held[i].child.wait();
                    true
                }
                Ok(None) => false,
                Err(_) => true,
            };
            if !over {
                i += 1;
                continue;
            }
            let h = held.swap_remove(i);
            let what = std::fs::read(h.dir.join(&h.gives)).map_err(|_| {
                let said = std::fs::read_to_string(h.dir.join("err.txt")).unwrap_or_default();
                said.lines().rev().find(|l| !l.trim().is_empty()).map(|l| l.trim_start_matches("pcbcraft: ").to_string()).unwrap_or_else(|| "it left no board".into())
            });
            let _ = std::fs::remove_dir_all(&h.dir);
            ready.push(Ready { id: h.id, what, seconds: h.since.elapsed().as_secs_f64(), since: Instant::now() });
        }
        // Told to the daemon: the board, or why there is none.
        let addr = match resolve(&o.to) {
            Ok(a) => a,
            Err(e) => {
                if up || heard.is_none() && refused != e {
                    log(format!("lend       {e}"));
                    refused = e;
                }
                up = false;
                String::new()
            }
        };
        if !addr.is_empty() {
            ready.retain(|r| {
                let (path, body): (String, &[u8]) = match &r.what {
                    Ok(board) => (format!("/api/work/{}/done?helper={}&seconds={:.1}", r.id, o.name, r.seconds), board),
                    Err(why) => (format!("/api/work/{}/fail?helper={}", r.id, o.name), why.as_bytes()),
                };
                match http_bytes(&addr, "POST", &path, &o.key, body, Duration::from_secs(30)) {
                    Ok((200, _)) => {
                        if r.what.is_ok() {
                            tally.done += 1;
                        } else {
                            tally.failed += 1;
                        }
                        false
                    }
                    // Not this machine's any more: taken back, or its round is over.
                    Ok(_) => false,
                    Err(_) => r.since.elapsed() < Duration::from_secs(120),
                }
            });
        }
        // The room here now: the share of the cores this hour gives, less what else keeps the
        // machine busy, and no more trials than there is memory free for.
        let mut room = 0;
        if waiting > 0 || !held.is_empty() {
            let (load, hour) = match (o.gauge, &gauge) {
                (Some(g), _) => g,
                (None, Some((at, load, hour))) if at.elapsed() < Duration::from_secs(5) => (*load, *hour),
                _ => {
                    let v = (crate::optimise::busy_cores().or_else(crate::share::load), crate::optimise::local_hour());
                    gauge = Some((Instant::now(), v.0, v.1));
                    v
                }
            };
            room = o.hours.room(hour, cores, 0, load, held.len()).saturating_sub(held.len());
            if room > 0 && o.gauge.is_none() {
                if let Some(fits) = crate::optimise::free_memory_mb().and_then(|free| free.checked_div(o.min_free)) {
                    room = room.min(fits as usize);
                }
                // A machine on its battery has nothing to spare.
                let unplugged = match battery {
                    Some((at, b)) if at.elapsed() < Duration::from_secs(30) => b,
                    _ => {
                        let b = crate::optimise::on_battery();
                        battery = Some((Instant::now(), b));
                        b
                    }
                };
                if unplugged {
                    room = 0;
                }
            }
        }
        if let Some(most) = o.jobs {
            room = room.min(most.saturating_sub(held.len()));
        }
        let holding: Vec<Json> = held.iter().map(|h| h.id).chain(ready.iter().map(|r| r.id)).map(|i| Json::Num(i as f64)).collect();
        let ask = Json::obj(vec![
            ("helper", o.name.as_str().into()),
            ("os", std::env::consts::OS.into()),
            ("arch", std::env::consts::ARCH.into()),
            ("build", mine.as_str().into()),
            ("cores", cores.into()),
            ("room", room.into()),
            ("holding", Json::Arr(holding)),
        ]);
        let answer = if addr.is_empty() {
            Err(String::new())
        } else {
            http_bytes(&addr, "POST", "/api/work/take", &o.key, ask.write().as_bytes(), Duration::from_secs(20)).and_then(|(code, body)| {
                let j = Json::parse(&String::from_utf8_lossy(&body)).map_err(|e| format!("the daemon answered what cannot be read: {e}"))?;
                if code == 200 {
                    Ok(j)
                } else {
                    Err(format!("the daemon at {addr} refuses: {}", j.get("error").and_then(|e| e.as_str()).unwrap_or("no reason given")))
                }
            })
        };
        let mut took = 0;
        match answer {
            Ok(j) => {
                if !up {
                    log(format!("lend       the daemon at {addr} (pcbcraft {}) answers", j.get("build").and_then(|b| b.as_str()).unwrap_or("?")));
                }
                up = true;
                away = 0;
                heard = Some(Instant::now());
                refused.clear();
                // A daemon that does not say takes it that there may be work.
                let was = waiting;
                waiting = j.get("waiting").and_then(|v| v.as_f64()).map(|n| n as usize).unwrap_or(1);
                if was == 0 && waiting > 0 {
                    // Work has come: asked again at once, now with the room there is.
                    continue;
                }
                // What the daemon no longer counts as this machine's is dropped.
                let theirs: Vec<u64> = j.get("held").map(|a| a.as_arr().iter().filter_map(|x| x.as_f64()).map(|x| x as u64).collect()).unwrap_or_default();
                let mut i = 0;
                while i < held.len() {
                    if theirs.contains(&held[i].id) {
                        i += 1;
                    } else {
                        end(&mut held.swap_remove(i));
                    }
                }
                ready.retain(|r| theirs.contains(&r.id));
                for w in j.get("work").map(|w| w.as_arr().to_vec()).unwrap_or_default() {
                    let Some(id) = w.get("id").and_then(|v| v.as_f64()).map(|n| n as u64) else { continue };
                    match start(o, &addr, &exe, &cache, &work, id, &w, &mut used) {
                        Ok(h) => {
                            held.push(h);
                            took += 1;
                        }
                        Err(why) => ready.push(Ready { id, what: Err(why), seconds: 0.0, since: Instant::now() }),
                    }
                }
                // A newer pcbcraft for this kind of machine, taken between trials.
                if o.follow && held.is_empty() && ready.is_empty() {
                    if let Some(n) = j.get("newer") {
                        let theirs = n.get("build").and_then(|b| b.as_str()).unwrap_or("").to_string();
                        if std::env::var("PCBCRAFT_LEND_FOLLOWED").ok().as_deref() != Some(theirs.as_str()) {
                            match follow(&addr, &o.key, &exe, &target, n.get("sha256").and_then(|s| s.as_str()).unwrap_or("")) {
                                Ok(()) => {
                                    log(format!("lend       pcbcraft {theirs} taken from the daemon in place of {mine}: going on as that one"));
                                    tally.followed = Some(theirs);
                                    return Ok(tally);
                                }
                                Err(e) => log(format!("lend       the daemon's pcbcraft {theirs} could not be taken: {e}")),
                            }
                            std::env::set_var("PCBCRAFT_LEND_FOLLOWED", &theirs);
                        }
                    }
                }
            }
            Err(e) => {
                if !e.is_empty() && (up || refused != e && heard.is_none()) {
                    log(format!("lend       {e}"));
                    refused = e;
                }
                up = false;
                away = away.saturating_add(1);
                // A daemon that stays away is not waiting for these any more.
                if heard.is_none_or(|h| h.elapsed() > Duration::from_secs(60)) {
                    for h in held.iter_mut() {
                        end(h);
                    }
                    held.clear();
                }
            }
        }
        // The files nothing here has read for a while go from the cache.
        used.retain(|(sha, at)| {
            let keep = at.elapsed() < Duration::from_secs(600);
            if !keep {
                let _ = std::fs::remove_file(cache.join(sha));
            }
            keep
        });
        if (tally.done, tally.failed) != told && held.is_empty() && ready.is_empty() {
            log(format!("lend       {} trial(s) done for the daemon so far, {} given back undone", tally.done, tally.failed));
            told = (tally.done, tally.failed);
        }
        // Asked again soon while there is work, at leisure when there is none.
        let nap = if !up {
            // Ten seconds at first, twice that each time, five minutes at the most.
            (Duration::from_secs(10) * 2u32.pow(away.saturating_sub(1).min(5))).min(Duration::from_secs(300)).max(o.poll)
        } else if took > 0 || !held.is_empty() || !ready.is_empty() {
            Duration::from_millis(500).min(o.poll)
        } else {
            o.poll
        };
        let t0 = Instant::now();
        while t0.elapsed() < nap && !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100).min(nap));
        }
    }
    for h in held.iter_mut() {
        end(h);
    }
    Ok(tally)
}

/// Lay out the files of one trial in a folder of its own and start it.
#[allow(clippy::too_many_arguments)]
fn start(o: &Options, addr: &str, exe: &Path, cache: &Path, work: &Path, id: u64, w: &Json, used: &mut Vec<(String, Instant)>) -> Result<Held, String> {
    let argv: Vec<String> = w.get("argv").map(|a| a.as_arr().iter().filter_map(|x| x.as_str()).map(str::to_string).collect()).unwrap_or_default();
    let gives = w.get("gives").and_then(|g| g.as_str()).unwrap_or("").to_string();
    let files: Vec<(String, String)> = w.get("files").map(|a| a.as_arr().iter().filter_map(|f| Some((f.get("name")?.as_str()?.to_string(), f.get("sha256")?.as_str()?.to_ascii_lowercase()))).collect()).unwrap_or_default();
    check(&argv, &files.iter().map(|f| f.0.clone()).collect::<Vec<_>>(), &gives)?;
    let dir = work.join(id.to_string());
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let laid = (|| -> Result<Child, String> {
        for (k, (name, sha)) in files.iter().enumerate() {
            if sha.len() != 64 || !sha.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err("a file of the trial has no SHA-256".into());
            }
            let kept = cache.join(sha);
            if !kept.is_file() {
                let (code, bytes) = http_bytes(addr, "GET", &format!("/api/work/{id}/file/{k}"), &o.key, &[], Duration::from_secs(60))?;
                if code != 200 || service::sha256(&bytes) != *sha {
                    return Err(format!("{name}: not the file the daemon named"));
                }
                let part = cache.join(format!("{sha}.part{id}"));
                std::fs::write(&part, &bytes).and_then(|_| std::fs::rename(&part, &kept)).map_err(|e| format!("{}: {e}", kept.display()))?;
            }
            match used.iter_mut().find(|(s, _)| s == sha) {
                Some(u) => u.1 = Instant::now(),
                None => used.push((sha.clone(), Instant::now())),
            }
            let to = dir.join(name);
            if std::fs::hard_link(&kept, &to).is_err() {
                std::fs::copy(&kept, &to).map_err(|e| format!("{}: {e}", to.display()))?;
            }
        }
        let said = std::fs::File::create(dir.join("err.txt")).map_err(|e| e.to_string())?;
        // What is lent gives way to everything else on the machine.
        let mut c = if cfg!(unix) {
            let mut c = Command::new("nice");
            c.args(["-n", "19"]).arg(exe);
            c
        } else {
            Command::new(exe)
        };
        c.args(&argv)
            .current_dir(&dir)
            .env(service::NO_DAEMON_ENV, "1")
            .env("PCBCRAFT_NO_KICAD_CHECK", "1")
            .env(service::CORES_ENV, "1")
            .env_remove(service::JOB_DIR_ENV)
            .env_remove(service::BRIEF_ENV)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(said);
        c.spawn().map_err(|e| format!("{}: {e}", exe.display()))
    })();
    match laid {
        Ok(child) => Ok(Held { id, child, dir, gives, since: Instant::now() }),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(e)
        }
    }
}

/// Put the pcbcraft the daemon holds for this kind of machine in the place of this one.
fn follow(addr: &str, key: &str, exe: &Path, target: &str, sha: &str) -> Result<(), String> {
    let (code, bytes) = http_bytes(addr, "GET", &format!("/api/work/build/{target}"), key, &[], Duration::from_secs(120))?;
    if code != 200 || bytes.is_empty() || service::sha256(&bytes) != sha.to_ascii_lowercase() {
        return Err("not the file the daemon named".into());
    }
    let part = exe.with_extension("new");
    std::fs::write(&part, &bytes).map_err(|e| format!("{}: {e}", part.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755)).map_err(|e| format!("{}: {e}", part.display()))?;
    }
    // It must be a pcbcraft that runs here before it takes this one's place.
    let runs = Command::new(&part).arg("version").stdin(Stdio::null()).stderr(Stdio::null()).output().is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).starts_with("pcbcraft "));
    if !runs {
        let _ = std::fs::remove_file(&part);
        return Err("it does not run on this machine".into());
    }
    // Windows does not let the file of a program that runs be written over, but lets it be
    // moved aside: the old one stays beside the new, and is cleared away the next time.
    #[cfg(windows)]
    {
        let old = exe.with_extension("old");
        let _ = std::fs::remove_file(&old);
        if exe.exists() {
            std::fs::rename(exe, &old).map_err(|e| format!("{}: {e}", exe.display()))?;
        }
        if let Err(e) = std::fs::rename(&part, exe) {
            let _ = std::fs::rename(&old, exe);
            return Err(format!("{}: {e}", exe.display()));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    std::fs::rename(&part, exe).map_err(|e| format!("{}: {e}", exe.display()))
}


#[cfg(test)]
mod tests {
    use super::*;

    fn words(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_trials_optimise_makes_are_known() {
        let files = words(&["b.kicad_pcb", "b.kicad_pro"]);
        assert!(check(&words(&["route", "b.kicad_pcb", "--link", "/SDA", "--anew", "-o", "t3.kicad_pcb"]), &files, "t3.kicad_pcb").is_ok());
        assert!(check(&words(&["route", "b.kicad_pcb", "--rest", "--via-cost", "3", "--no-axial", "-o", "t0.kicad_pcb"]), &files, "t0.kicad_pcb").is_ok());
        assert!(check(&words(&["optimise", "--trial", "b.kicad_pcb", "--push", "C3:1.5,-2", "--push", "R1:0,0.5", "-o", "t9.kicad_pcb"]), &files, "t9.kicad_pcb").is_ok());
        assert!(check(&words(&["optimise", "--trial", "b.kicad_pcb", "--neck", "/SDA", "--stub", "3", "-o", "t4.kicad_pcb"]), &files, "t4.kicad_pcb").is_ok());
        assert!(check(&words(&["optimise", "--trial", "b.kicad_pcb", "--neck", "/SDA", "--stub", "far", "-o", "t4.kicad_pcb"]), &files, "t4.kicad_pcb").is_err());
    }

    #[test]
    fn nothing_else_is_run() {
        let files = words(&["b.kicad_pcb"]);
        let no = |argv: &[&str], gives: &str| assert!(check(&words(argv), &files, gives).is_err(), "{argv:?}");
        // Another command, another board, another place for the result.
        no(&["fab", "b.kicad_pcb", "-o", "t.kicad_pcb"], "t.kicad_pcb");
        no(&["route", "/etc/passwd", "--rest", "-o", "t.kicad_pcb"], "t.kicad_pcb");
        no(&["route", "other.kicad_pcb", "--rest", "-o", "t.kicad_pcb"], "t.kicad_pcb");
        no(&["route", "b.kicad_pcb", "--rest", "-o", "../t.kicad_pcb"], "../t.kicad_pcb");
        no(&["route", "b.kicad_pcb", "--rest", "-o", "u.kicad_pcb"], "t.kicad_pcb");
        no(&["route", "b.kicad_pcb", "--rest", "-o", "b.kicad_pcb"], "b.kicad_pcb");
        no(&["route", "b.kicad_pcb", "--rest"], "t.kicad_pcb");
        // Words a trial does not have, and values that are not numbers.
        no(&["route", "b.kicad_pcb", "--rest", "--classes", "/tmp/x.json", "-o", "t.kicad_pcb"], "t.kicad_pcb");
        no(&["route", "b.kicad_pcb", "--rest", "--via-cost", "x", "-o", "t.kicad_pcb"], "t.kicad_pcb");
        no(&["route", "b.kicad_pcb", "--link", "--rest", "-o", "t.kicad_pcb"], "t.kicad_pcb");
        no(&["optimise", "--run", "b.kicad_pcb", "-o", "t.kicad_pcb"], "t.kicad_pcb");
        no(&["optimise", "--trial", "b.kicad_pcb", "--push", "C3:far", "-o", "t.kicad_pcb"], "t.kicad_pcb");
    }
}
