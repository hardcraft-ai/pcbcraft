// SPDX-License-Identifier: Apache-2.0
//! Notes kept with a project: what was decided about the board and why, what was measured, what is
//! still open, and what to watch out for, each tied to the parts, nets or places it is about.
//!
//! They live in `pcbcraft-notes.md` beside the board, in the project's repository, so they go
//! wherever the project goes and are read by a person, an assistant or git alike. One list item a
//! note, written as
//!
//! ```text
//! - **N3** `decision` `K1` `/MAINS` 2026-12-05 Ari: no tracks under the relay, 230 V
//!   a line more, indented
//! ```
//!
//! the first word in back-quotes being its kind and the others what it is about: a part (`U8`),
//! a net (`/GND`), a point (`12.5,30`) or a rectangle (`10,10,20,25`). The file may be edited by
//! hand; a line that is not a note is kept as it is.
//!
//! Two kinds are about the board as a whole and are what its report (`board_report`) opens and
//! closes with: `purpose`, why the board exists, and `plan`, what is done with it once it is made.

use crate::watch::About;
use std::path::{Path, PathBuf};

pub const FILE: &str = "pcbcraft-notes.md";

/// What a note is.
pub const KINDS: &[(&str, &str)] = &[
    ("purpose", "why the board exists: what it is for and for whom"),
    ("decision", "decided, and why: not to be undone without asking"),
    ("warn", "something to look out for when changing the board"),
    ("open", "a question or a thing still to do"),
    ("measure", "a figure measured or worked out, with where it came from"),
    ("plan", "what is done with the board once it is made: bring-up, tests, where it goes"),
    ("note", "anything else worth keeping"),
    ("done", "an open one that was settled"),
];

/// What a note is about.
#[derive(Clone, Debug, PartialEq)]
pub enum Anchor {
    Part(String),
    Net(String),
    Point(f64, f64),
    Area([f64; 4]),
}

impl Anchor {
    pub fn parse(s: &str) -> Anchor {
        let nums: Vec<f64> = s.split(',').filter_map(|v| v.trim().parse().ok()).collect();
        let parts = s.split(',').count();
        if nums.len() == 2 && parts == 2 {
            return Anchor::Point(nums[0], nums[1]);
        }
        if nums.len() == 4 && parts == 4 {
            return Anchor::Area([nums[0].min(nums[2]), nums[1].min(nums[3]), nums[0].max(nums[2]), nums[1].max(nums[3])]);
        }
        let letters = s.chars().take_while(|c| c.is_ascii_uppercase()).count();
        if letters > 0 && letters <= 4 && s.len() > letters && s[letters..].chars().all(|c| c.is_ascii_digit()) {
            return Anchor::Part(s.to_string());
        }
        Anchor::Net(s.to_string())
    }

    pub fn text(&self) -> String {
        let n = crate::sexpr::fmt_num;
        match self {
            Anchor::Part(r) | Anchor::Net(r) => r.clone(),
            Anchor::Point(x, y) => format!("{},{}", n(*x), n(*y)),
            Anchor::Area(a) => format!("{},{},{},{}", n(a[0]), n(a[1]), n(a[2]), n(a[3])),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Note {
    pub id: u32,
    pub kind: String,
    pub about: Vec<Anchor>,
    pub date: String,
    pub by: String,
    pub text: String,
    /// The lines of the file it takes.
    lines: (usize, usize),
}

impl Note {
    fn write(&self) -> String {
        let mut s = format!("- **N{}** `{}`", self.id, self.kind);
        for a in &self.about {
            s.push_str(&format!(" `{}`", a.text()));
        }
        s.push_str(&format!(" {} {}: ", self.date, self.by));
        let mut lines = self.text.lines();
        s.push_str(lines.next().unwrap_or(""));
        for l in lines {
            s.push_str("\n  ");
            s.push_str(l);
        }
        s
    }

    /// Whether the note is about something a command line names.
    pub fn concerns(&self, ab: &About) -> bool {
        let net = |n: &str| n.trim_start_matches('/').to_lowercase();
        let near = |x: f64, y: f64, px: f64, py: f64, r: f64| (x - px).hypot(y - py) <= r + 2.0;
        let inside = |b: &[f64; 4], x: f64, y: f64| x >= b[0] && x <= b[2] && y >= b[1] && y <= b[3];
        self.about.iter().any(|a| match a {
            Anchor::Part(r) => ab.refs.iter().any(|q| q == r),
            Anchor::Net(n) => ab.nets.iter().any(|q| net(q) == net(n)),
            Anchor::Point(x, y) => ab.at.iter().any(|&(px, py, r)| near(*x, *y, px, py, r)) || ab.boxes.iter().any(|b| inside(b, *x, *y)),
            Anchor::Area(b) => ab.at.iter().any(|&(px, py, _)| inside(b, px, py)) || ab.boxes.iter().any(|c| c[0] <= b[2] && c[2] >= b[0] && c[1] <= b[3] && c[3] >= b[1]),
        })
    }
}

/// The notes of a project: the file's lines and the notes found in them.
pub struct Notes {
    pub file: PathBuf,
    lines: Vec<String>,
    pub notes: Vec<Note>,
}

/// The notes file of the project a board belongs to.
pub fn file_of(board: &Path) -> PathBuf {
    board.parent().map(|p| if p.as_os_str().is_empty() { Path::new(".") } else { p }).unwrap_or(Path::new(".")).join(FILE)
}

fn parse_line(l: &str) -> Option<(u32, String, Vec<Anchor>, String, String, String)> {
    let rest = l.strip_prefix("- **N")?;
    let (id, mut rest) = rest.split_once("**")?;
    let id: u32 = id.parse().ok()?;
    let mut words = Vec::new();
    loop {
        rest = rest.trim_start();
        let Some(r) = rest.strip_prefix('`') else { break };
        let (w, after) = r.split_once('`')?;
        words.push(w.to_string());
        rest = after;
    }
    let kind = if words.is_empty() { "note".to_string() } else { words.remove(0) };
    let (head, text) = rest.split_once(": ").unwrap_or((rest, ""));
    let head = head.trim();
    let (date, by) = match head.split_once(' ') {
        Some((d, b)) if d.len() == 10 && d.as_bytes()[4] == b'-' => (d.to_string(), b.trim().to_string()),
        _ if head.len() == 10 && head.as_bytes().get(4) == Some(&b'-') => (head.to_string(), String::new()),
        _ => (String::new(), head.to_string()),
    };
    Some((id, kind, words.iter().map(|w| Anchor::parse(w)).collect(), date, by, text.to_string()))
}

impl Notes {
    pub fn read(board: &Path) -> Result<Notes, String> {
        let file = file_of(board);
        let text = match std::fs::read_to_string(&file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        let lines: Vec<String> = text.lines().map(String::from).collect();
        let mut notes = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            if let Some((id, kind, about, date, by, mut text)) = parse_line(&lines[i]) {
                let start = i;
                // Lines indented under the item belong to it.
                while i + 1 < lines.len() && lines[i + 1].starts_with("  ") && !lines[i + 1].trim().is_empty() {
                    i += 1;
                    text.push('\n');
                    text.push_str(lines[i].trim());
                }
                notes.push(Note { id, kind, about, date, by, text, lines: (start, i + 1) });
            }
            i += 1;
        }
        Ok(Notes { file, lines, notes })
    }

    /// Add a note; returns its number.
    pub fn add(&mut self, kind: &str, about: Vec<Anchor>, by: &str, text: &str, board: &Path) -> u32 {
        let id = self.notes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        if self.lines.is_empty() {
            let name = board.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            self.lines.push(format!("# Notes on {name}"));
            self.lines.push(String::new());
            self.lines.push("Decisions, measurements, open questions and warnings about this board, each tied to the parts, nets or".into());
            self.lines.push("places it is about. Kept with `pcbcraft notes`; edit by hand too, one list item a note.".into());
            self.lines.push(String::new());
        }
        let note = Note { id, kind: kind.to_string(), about, date: crate::release::today(), by: by.to_string(), text: text.trim().to_string(), lines: (0, 0) };
        // After the last note, or at the end.
        let at = self.notes.last().map(|n| n.lines.1).unwrap_or(self.lines.len());
        let new: Vec<String> = note.write().lines().map(String::from).collect();
        let n = new.len();
        self.lines.splice(at..at, new);
        for m in self.notes.iter_mut().filter(|m| m.lines.0 >= at) {
            m.lines = (m.lines.0 + n, m.lines.1 + n);
        }
        self.notes.push(Note { lines: (at, at + n), ..note });
        id
    }

    /// Settle an open note, saying how.
    pub fn settle(&mut self, id: u32, how: Option<&str>) -> Result<(), String> {
        let k = self.notes.iter().position(|n| n.id == id).ok_or(format!("no note N{id}"))?;
        let mut note = self.notes[k].clone();
        note.kind = "done".into();
        if let Some(h) = how.filter(|h| !h.trim().is_empty()) {
            note.text = format!("{}\n{} done: {}", note.text, crate::release::today(), h.trim());
        }
        let (a, b) = note.lines;
        let new: Vec<String> = note.write().lines().map(String::from).collect();
        let grow = new.len() as isize - (b - a) as isize;
        self.lines.splice(a..b, new);
        note.lines = (a, (b as isize + grow) as usize);
        for m in self.notes.iter_mut().filter(|m| m.lines.0 > a) {
            m.lines = ((m.lines.0 as isize + grow) as usize, (m.lines.1 as isize + grow) as usize);
        }
        self.notes[k] = note;
        Ok(())
    }

    pub fn save(&self) -> Result<(), String> {
        let mut text = self.lines.join("\n");
        text.push('\n');
        std::fs::write(&self.file, text).map_err(|e| format!("{}: {e}", self.file.display()))
    }
}

/// Who writes a note when nobody says: `PCBCRAFT_BY`, else git's user name for the folder.
pub fn default_by(board: &Path) -> String {
    if let Ok(v) = std::env::var("PCBCRAFT_BY") {
        if !v.trim().is_empty() {
            return v.trim().to_string();
        }
    }
    let dir = board.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::process::Command::new("git")
        .args(["config", "user.name"])
        .current_dir(dir)
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unsigned".into())
}

/// Commands that change the board: a warning that names nothing in particular is told to them.
const CHANGERS: &[&str] = &["place", "route", "move", "parts", "update", "layers", "planes", "copper", "silk", "tune", "entries", "tighten", "widen", "classes", "fence", "line", "fanout", "teardrops", "fill", "outline", "marks", "testpoints", "jig"];

/// The notes a command ought to hear before it runs: decisions, warnings and open questions about
/// what it names; to a command that changes the board, warnings about nothing in particular too.
pub fn remind(argv: &[String]) -> Vec<String> {
    let Some(cmd) = argv.first() else { return vec![] };
    if matches!(cmd.as_str(), "notes" | "help" | "version" | "serve" | "scene" | "session" | "worker") {
        return vec![];
    }
    let Some(board) = argv[1..].iter().find(|a| a.ends_with(".kicad_pcb") && Path::new(a).is_file()) else { return vec![] };
    let Ok(n) = Notes::read(Path::new(board)) else { return vec![] };
    if n.notes.is_empty() {
        return vec![];
    }
    let ab = crate::watch::about(argv);
    let changes = CHANGERS.contains(&cmd.as_str());
    n.notes
        .iter()
        .filter(|m| matches!(m.kind.as_str(), "decision" | "warn" | "open"))
        .filter(|m| m.concerns(&ab) || changes && m.kind == "warn" && m.about.is_empty())
        .map(|m| {
            let about: Vec<String> = m.about.iter().map(|a| a.text()).collect();
            let about = if about.is_empty() { String::new() } else { format!(" {}", about.join(" ")) };
            format!("note       N{} {}{about}: {}", m.id, m.kind, m.text.lines().next().unwrap_or(""))
        })
        .collect()
}
