// SPDX-License-Identifier: Apache-2.0
//! Sheets of a board that came from ModuleCraft and have moved on there since. A sheet taken in with
//! `schematic sheet --add` is a copy, and its box remembers the hash of what it was copied from
//! (`Source_sha256`). ModuleCraft's own command knows its registries and holds each box against
//! them; here it is asked, when it is installed and a sheet of the board has such a box.

use crate::json::Json;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// A sheet whose original is another one now.
#[derive(Clone, Debug, PartialEq)]
pub struct Moved {
    pub module: String,
    /// The sheet's name in the schematic, and its file.
    pub sheet: String,
    pub file: String,
    /// The version it was taken at, and the one there is now; empty when not known.
    pub taken: String,
    pub now: String,
    /// What changed, the newest first: commit, date and title.
    pub log: Vec<String>,
}

impl Moved {
    pub fn say(&self) -> String {
        let was = if self.taken.is_empty() { self.module.clone() } else { format!("{} {}", self.module, self.taken) };
        let now = if self.now.is_empty() || self.now == self.taken { "drawn again since under the same version".to_string() } else { format!("{} now", self.now) };
        // Of a line of the log its title says what it is; the commit and the date are in the full answer.
        let last = self.log.first().and_then(|l| l.splitn(3, ' ').nth(2)).map(|t| format!(" (last: {t})")).unwrap_or_default();
        format!("sheet {} ({}) was taken from {was}, {now}{last}", self.sheet, self.file)
    }

    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("module", self.module.as_str().into()),
            ("sheet", self.sheet.as_str().into()),
            ("file", self.file.as_str().into()),
            ("taken", self.taken.as_str().into()),
            ("now", self.now.as_str().into()),
            ("log", Json::Arr(self.log.iter().map(|l| l.as_str().into()).collect())),
        ])
    }
}

/// Does a sheet in the board's folder remember where it was copied from?
fn remembers(sch: &Path) -> bool {
    let Some(dir) = sch.parent().map(|d| if d.as_os_str().is_empty() { Path::new(".") } else { d }) else { return false };
    let Ok(list) = std::fs::read_dir(dir) else { return false };
    list.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "kicad_sch")).any(|p| std::fs::read_to_string(p).is_ok_and(|t| t.contains("(property \"Source_sha256\"")))
}

/// ModuleCraft's command: beside this program, where a desktop app finds it too, else on the path.
pub(crate) fn command() -> PathBuf {
    let beside = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("modulecraft"))).filter(|p| p.is_file());
    beside.unwrap_or_else(|| "modulecraft".into())
}

/// The sheets of the schematic `sch` that have moved on, or none when ModuleCraft is not here to
/// ask. It must answer in a few seconds: a check does not wait for it.
pub fn moved_on(sch: &Path) -> Vec<Moved> {
    if !sch.is_file() || !remembers(sch) {
        return Vec::new();
    }
    ask(&command(), sch, Duration::from_secs(8)).map(|t| read(&t)).unwrap_or_default()
}

fn ask(command: &Path, sch: &Path, wait: Duration) -> Option<String> {
    let mut child = Command::new(command).arg("outdated").arg(sch).arg("--json").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut out, &mut text);
        let _ = tx.send(text);
    });
    let text = rx.recv_timeout(wait).ok();
    if text.is_none() {
        let _ = child.kill();
    }
    let _ = child.wait();
    text
}

/// ModuleCraft's answer: one entry a sheet, of which those that moved on are wanted.
fn read(text: &str) -> Vec<Moved> {
    let Ok(j) = Json::parse(text) else { return Vec::new() };
    j.as_arr()
        .iter()
        .filter(|r| r.get("state").and_then(|s| s.as_str()) == Some("moved on"))
        .map(|r| {
            let t = |k: &str| r.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
            Moved { module: t("module"), sheet: t("sheet"), file: t("file"), taken: t("taken"), now: t("now"), log: r.get("log").map(|l| l.as_arr().iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default() }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = r#"[
      {"module": "can-node", "sheet": "node", "in": "top.kicad_sch", "file": "node.kicad_sch", "taken": "0.6.0", "now": "0.6.1", "state": "moved on",
       "log": ["7a98c16 2026-12-31 The guard diode is always fitted", "8cb0abe 2026-12-31 Silkscreen"]},
      {"module": "rf-pa", "sheet": "rf", "file": "rf.kicad_sch", "taken": "0.1.0", "now": "0.1.0", "state": "same", "log": ["ef20705 2026-12-25 Notes"]},
      {"module": "own", "sheet": "own", "file": "own.kicad_sch", "taken": "", "now": null, "state": "unknown", "log": []},
      {"module": "port", "sheet": "can", "file": "can.kicad_sch", "taken": "0.2.0", "now": "0.2.0", "state": "moved on", "log": []}]"#;

    #[test]
    fn only_what_moved_on_is_told() {
        let m = read(ANSWER);
        assert_eq!(m.iter().map(|m| m.module.as_str()).collect::<Vec<_>>(), ["can-node", "port"]);
        assert_eq!(m[0].say(), "sheet node (node.kicad_sch) was taken from can-node 0.6.0, 0.6.1 now (last: The guard diode is always fitted)");
        assert_eq!(m[1].say(), "sheet can (can.kicad_sch) was taken from port 0.2.0, drawn again since under the same version");
        assert!(read("no JSON").is_empty() && read("[]").is_empty());
    }

    #[test]
    fn a_board_without_such_a_sheet_asks_nobody() {
        let d = std::env::temp_dir().join(format!("pcbcraft-outdated-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let sch = d.join("top.kicad_sch");
        assert!(moved_on(&sch).is_empty(), "no schematic");
        std::fs::write(&sch, "(kicad_sch)").unwrap();
        assert!(!remembers(&sch));
        std::fs::write(d.join("in.kicad_sch"), "(kicad_sch (sheet (property \"Source_sha256\" \"ab\")))").unwrap();
        assert!(remembers(&sch), "a sheet's own sheets count");
        assert!(ask(&d.join("no-such-command"), &sch, Duration::from_secs(1)).is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let make = |name: &str, body: &str| {
                let f = d.join(name);
                std::fs::write(&f, format!("#!/bin/sh\n{body}\n")).unwrap();
                std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
                f
            };
            // It says with its exit code too that something moved on: the answer is read all the same.
            let says = make("says", &format!("cat <<'X'\n{ANSWER}\nX\nexit 1"));
            assert_eq!(read(&ask(&says, &sch, Duration::from_secs(20)).unwrap()).len(), 2);
            let hangs = make("hangs", "exec sleep 30");
            let t = std::time::Instant::now();
            assert!(ask(&hangs, &sch, Duration::from_millis(300)).is_none());
            assert!(t.elapsed() < Duration::from_secs(10), "it is not waited for");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
}
