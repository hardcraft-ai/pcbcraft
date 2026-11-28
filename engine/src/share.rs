// SPDX-License-Identifier: Apache-2.0
//! Branches shared between machines. The queue is a git repository: whoever may push to it may
//! lend processor time, and nothing else has to be installed, opened or trusted.
//!
//! Everything lives under `refs/pcbcraft/` of the remote, outside its branches and tags:
//!
//! - `jobs/RUN`: a commit holding the board, its project settings and the list of jobs.
//! - `claims/RUN/N`: a worker has taken job N. Only one push of a new ref can win, so two workers
//!   never take the same job. A claim that has grown old without a result may be taken over.
//! - `results/RUN/N`: the finished board and its figures.
//!
//! A worker never runs anything it receives. A job is a board file and numbers, read by the same
//! parser and engine as a board opened by hand.

use crate::explore::{self, Job, Outcome};
use crate::json::Json;
use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ENGINE: &str = env!("CARGO_PKG_VERSION");
/// Runs older than this are left alone: their owner is no longer waiting.
const RUN_MAX_AGE: u64 = 24 * 3600;

pub struct Queue {
    dir: PathBuf,
    remote: String,
    /// Name of this worker in claims and results.
    pub id: String,
    /// Jobs this process has taken, so that it does not take one twice.
    mine: HashSet<String>,
}

/// A job a worker has claimed.
pub struct Task {
    pub run: String,
    pub job: Job,
    commit: String,
}

pub struct Run {
    pub name: String,
    commit: String,
    pub jobs: Vec<Job>,
}

pub struct Done {
    pub metrics: Json,
    commit: String,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn fnv(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn host() -> String {
    let name = Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let name: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '.').collect();
    if name.is_empty() {
        "worker".into()
    } else {
        name
    }
}

impl Queue {
    /// The queue at a git remote (a URL or a path). Work is done in a bare repository of our own
    /// under the cache directory; no working copy of anyone is touched.
    pub fn open(remote: &str) -> Result<Queue, String> {
        let home = std::env::var("HOME").or_else(|_| std::env::var("LOCALAPPDATA")).unwrap_or_else(|_| ".".into());
        let dir = PathBuf::from(home).join(".cache").join("pcbcraft").join("queue").join(fnv(remote));
        let q = Queue { dir, remote: remote.to_string(), id: format!("{}-{}", host(), std::process::id()), mine: HashSet::new() };
        if !q.dir.join("HEAD").exists() {
            std::fs::create_dir_all(&q.dir).map_err(|e| format!("{}: {e}", q.dir.display()))?;
            q.git(&["init", "-q", "--bare"], None)?;
        }
        Ok(q)
    }

    fn git(&self, args: &[&str], stdin: Option<&[u8]>) -> Result<Vec<u8>, String> {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(&self.dir).args(args);
        // Commits in the queue carry the worker's name, not a person's.
        let mail = format!("{}@pcbcraft", self.id);
        for who in ["AUTHOR", "COMMITTER"] {
            cmd.env(format!("GIT_{who}_NAME"), "pcbcraft").env(format!("GIT_{who}_EMAIL"), &mail);
        }
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| format!("git: {e}"))?;
        if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
            let data = data.to_vec();
            // Written from a thread of its own: git may answer before it has read everything.
            std::thread::spawn(move || {
                let _ = pipe.write_all(&data);
            });
        }
        let out = child.wait_with_output().map_err(|e| format!("git: {e}"))?;
        if !out.status.success() {
            return Err(format!("git {}: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(out.stdout)
    }

    fn text(&self, args: &[&str], stdin: Option<&[u8]>) -> Result<String, String> {
        Ok(String::from_utf8_lossy(&self.git(args, stdin)?).trim().to_string())
    }

    /// Bring our copy of the queue up to date.
    pub fn sync(&self) -> Result<(), String> {
        self.git(&["fetch", "-q", "--prune", &self.remote, "+refs/pcbcraft/*:refs/pcbcraft/*"], None).map(|_| ())
    }

    fn refs(&self) -> BTreeMap<String, String> {
        let out = self.text(&["for-each-ref", "--format=%(refname) %(objectname)", "refs/pcbcraft/"], None).unwrap_or_default();
        out.lines().filter_map(|l| l.split_once(' ')).map(|(r, h)| (r.trim_start_matches("refs/pcbcraft/").to_string(), h.to_string())).collect()
    }

    fn commit(&self, files: &[(&str, &[u8])], parent: Option<&str>, message: &str) -> Result<String, String> {
        let mut tree = String::new();
        for (name, data) in files {
            let blob = self.text(&["hash-object", "-w", "--stdin"], Some(data))?;
            tree.push_str(&format!("100644 blob {blob}\t{name}\n"));
        }
        let tree = self.text(&["mktree"], Some(tree.as_bytes()))?;
        let mut args = vec!["commit-tree", tree.as_str(), "-m", message];
        if let Some(p) = parent {
            args.extend(["-p", p]);
        }
        self.text(&args, None)
    }

    /// Push a commit to a ref of the queue, on the condition that the ref is still what we
    /// expect (`""`: not there at all). False when somebody else got there first.
    fn push(&self, commit: &str, name: &str, expect: &str) -> bool {
        let lease = format!("--force-with-lease=refs/pcbcraft/{name}:{expect}");
        let spec = format!("{commit}:refs/pcbcraft/{name}");
        self.git(&["push", "-q", &lease, &self.remote, &spec], None).is_ok()
    }

    /// A file of a commit, byte for byte.
    fn read(&self, commit: &str, file: &str) -> Result<String, String> {
        let bytes = self.git(&["cat-file", "-p", &format!("{commit}:{file}")], None)?;
        String::from_utf8(bytes).map_err(|_| format!("{file}: not text"))
    }

    fn age(&self, commit: &str) -> u64 {
        let t = self.text(&["log", "-1", "--format=%ct", commit], None).ok().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        now().saturating_sub(t)
    }

    /// Put a run in the queue: the board, its project settings and the jobs.
    pub fn publish(&self, run: &str, boards: &[String], project: Option<&str>, jobs: &[Job]) -> Result<(), String> {
        let list = Json::obj(vec![("engine", ENGINE.into()), ("jobs", Json::Arr(jobs.iter().map(|j| j.to_json()).collect()))]).write();
        let names: Vec<String> = (0..boards.len()).map(|i| format!("board-{i}.kicad_pcb")).collect();
        let mut files: Vec<(&str, &[u8])> = vec![("jobs.json", list.as_bytes())];
        for (name, board) in names.iter().zip(boards) {
            files.push((name.as_str(), board.as_bytes()));
        }
        if let Some(p) = project {
            files.push(("board.kicad_pro", p.as_bytes()));
        }
        let commit = self.commit(&files, None, &format!("pcbcraft run {run}: {} jobs", jobs.len()))?;
        if !self.push(&commit, &format!("jobs/{run}"), "") {
            return Err(format!("could not push the jobs to {}: is it a git repository you may push to?", self.remote));
        }
        Ok(())
    }

    /// The runs in our copy of the queue that this engine can work on.
    pub fn runs(&self) -> Vec<Run> {
        let mut runs = Vec::new();
        for (name, commit) in self.refs() {
            let Some(run) = name.strip_prefix("jobs/") else { continue };
            if self.age(&commit) > RUN_MAX_AGE {
                continue;
            }
            let Ok(list) = self.read(&commit, "jobs.json").and_then(|t| Json::parse(&t)) else { continue };
            if list.get("engine").and_then(|e| e.as_str()) != Some(ENGINE) {
                continue; // made by another version: its results would not compare
            }
            let jobs: Vec<Job> = list.get("jobs").map(|j| j.as_arr()).unwrap_or(&[]).iter().filter_map(|j| Job::from_json(j).ok()).collect();
            runs.push(Run { name: run.to_string(), commit, jobs });
        }
        runs
    }

    /// Claim a job nobody has done or is doing. A claim older than `stale` seconds without a
    /// result counts as abandoned. With `help`, when nothing is free, a job that another machine
    /// is still working on is done here as well: whichever result comes first counts, so a slow
    /// machine never holds a run up.
    pub fn take(&mut self, only: Option<&str>, stale: u64, help: bool) -> Option<Task> {
        let refs = self.refs();
        let mut slow: Option<(u64, Task)> = None;
        for run in self.runs() {
            if only.is_some_and(|o| o != run.name) {
                continue;
            }
            for job in &run.jobs {
                let key = format!("{}/{}", run.name, job.n);
                if refs.contains_key(&format!("results/{key}")) || self.mine.contains(&key) {
                    continue;
                }
                let task = || Task { run: run.name.clone(), job: job.clone(), commit: run.commit.clone() };
                let expect = match refs.get(&format!("claims/{key}")) {
                    None => "",
                    Some(old) => {
                        let age = self.age(old);
                        if age <= stale {
                            if help && slow.as_ref().is_none_or(|(a, _)| age > *a) {
                                slow = Some((age, task()));
                            }
                            continue;
                        }
                        old.as_str()
                    }
                };
                let Ok(claim) = self.commit(&[], Some(&run.commit), &format!("claimed by {} at {}", self.id, now())) else { continue };
                if self.push(&claim, &format!("claims/{key}"), expect) {
                    self.mine.insert(key);
                    return Some(task());
                }
            }
        }
        let (_, task) = slow?;
        self.mine.insert(format!("{}/{}", task.run, task.job.n));
        Some(task)
    }

    /// The board and project settings of a task.
    pub fn input(&self, task: &Task) -> Result<(String, Option<String>), String> {
        Ok((self.read(&task.commit, &format!("board-{}.kicad_pcb", task.job.board))?, self.read(&task.commit, "board.kicad_pro").ok()))
    }

    /// Hand in a result. When another worker was faster, theirs stays.
    pub fn finish(&self, task: &Task, result: &Result<Outcome, String>) {
        let mut metrics = match result {
            Ok(o) => o.metrics.clone(),
            Err(e) => Json::obj(vec![("error", e.as_str().into())]),
        };
        metrics.set("worker", self.id.as_str().into());
        let metrics = metrics.write();
        let mut files: Vec<(&str, &[u8])> = vec![("metrics.json", metrics.as_bytes())];
        if let Ok(o) = result {
            files.push(("result.kicad_pcb", o.board.as_bytes()));
        }
        if let Ok(commit) = self.commit(&files, Some(&task.commit), &format!("result of job {} by {}", task.job.n, self.id)) {
            self.push(&commit, &format!("results/{}/{}", task.run, task.job.n), "");
        }
    }

    /// The results of a run that have arrived, by job number.
    pub fn results(&self, run: &str) -> BTreeMap<usize, Done> {
        let prefix = format!("results/{run}/");
        let mut out = BTreeMap::new();
        for (name, commit) in self.refs() {
            let Some(n) = name.strip_prefix(&prefix).and_then(|n| n.parse::<usize>().ok()) else { continue };
            if let Ok(metrics) = self.read(&commit, "metrics.json").and_then(|t| Json::parse(&t)) {
                out.insert(n, Done { metrics, commit });
            }
        }
        out
    }

    pub fn result_board(&self, done: &Done) -> Result<String, String> {
        self.read(&done.commit, "result.kicad_pcb")
    }

    /// Take a run out of the queue (`None`: everything there is), jobs, claims and results.
    pub fn remove(&self, run: Option<&str>) -> Result<usize, String> {
        self.sync()?;
        let gone: Vec<String> = self
            .refs()
            .into_keys()
            .filter(|name| match run {
                None => true,
                Some(r) => name == &format!("jobs/{r}") || name.starts_with(&format!("claims/{r}/")) || name.starts_with(&format!("results/{r}/")),
            })
            .map(|name| format!(":refs/pcbcraft/{name}"))
            .collect();
        if gone.is_empty() {
            return Ok(0);
        }
        let mut args = vec!["push", "-q", self.remote.as_str()];
        args.extend(gone.iter().map(|s| s.as_str()));
        self.git(&args, None)?;
        let _ = self.sync();
        Ok(gone.len())
    }
}

/// Load of the machine over the last minute, in busy cores. `None` where it cannot be asked.
pub fn load() -> Option<f64> {
    if let Ok(t) = std::fs::read_to_string("/proc/loadavg") {
        return t.split_whitespace().next()?.parse().ok();
    }
    let out = Command::new("sysctl").args(["-n", "vm.loadavg"]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).split_whitespace().find_map(|w| w.parse().ok())
}

pub struct WorkOptions {
    pub threads: usize,
    /// Seconds between looks at an empty queue.
    pub poll: u64,
    /// Work only while the load from everything else on the machine stays under this.
    pub idle: Option<f64>,
    /// Only this run (the one who started it helps along); otherwise any run.
    pub only: Option<String>,
    /// Stop when the queue has nothing to take, instead of waiting for more.
    pub once: bool,
    /// When nothing is free, also do jobs that other machines are still working on.
    pub help: bool,
    pub stale: u64,
}

fn nap(seconds: u64, stop: &AtomicBool) {
    for _ in 0..seconds * 5 {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Work on the queue until `stop`. Git is used by one thread at a time; the jobs themselves run
/// side by side. `log` hears what happens.
pub fn work(queue: &Mutex<Queue>, o: &WorkOptions, stop: &AtomicBool, log: &(dyn Fn(String) + Sync)) {
    let running = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..o.threads {
            s.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    if let (Some(limit), Some(l)) = (o.idle, load()) {
                        // Our own jobs are load too; what counts is what the others make.
                        if l - running.load(Ordering::SeqCst) as f64 > limit {
                            nap(o.poll, stop);
                            continue;
                        }
                    }
                    let taken = {
                        let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
                        match q.sync() {
                            Ok(()) => q.take(o.only.as_deref(), o.stale, o.help).and_then(|t| q.input(&t).ok().map(|i| (t, i))),
                            Err(e) => {
                                log(format!("queue not reached: {e}"));
                                None
                            }
                        }
                    };
                    let Some((task, (board, project))) = taken else {
                        if o.once {
                            break;
                        }
                        nap(if o.only.is_some() { 2 } else { o.poll }, stop);
                        continue;
                    };
                    running.fetch_add(1, Ordering::SeqCst);
                    log(format!("job {} of run {} taken ({})", task.job.n, task.run, task.job.label));
                    let result = explore::run_guarded(&board, project.as_deref(), &task.job, stop);
                    running.fetch_sub(1, Ordering::SeqCst);
                    if stop.load(Ordering::Relaxed) {
                        break; // cut short: not a result
                    }
                    match &result {
                        Ok(out) => {
                            let n = |k: &str| out.metrics.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
                            log(format!("job {} of run {} done: {} open, {:.0} mm, {} vias, {} s", task.job.n, task.run, n("unconnected_links"), n("track_mm"), n("vias"), n("seconds")));
                        }
                        Err(e) => log(format!("job {} of run {} failed: {e}", task.job.n, task.run)),
                    }
                    queue.lock().unwrap_or_else(|e| e.into_inner()).finish(&task, &result);
                }
            });
        }
    });
}
