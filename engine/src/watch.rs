// SPDX-License-Identifier: Apache-2.0
//! The places a command works on, told to an editor that shows the board: the person sees on
//! the board where the AI looks, measures and routes, as it does.
//!
//! An editor that shows a board in a git repository says so with `.git/pcbcraft/watch.on`. Then
//! each pcbcraft command on a board there writes a line to `.git/pcbcraft/watch.jsonl` when it
//! starts (what it is about: points, parts, nets, rectangles) and another when it ends. Without
//! an editor watching nothing is written. The places are read from the command line alone, the
//! board is not read for them: the editor has the board.

use crate::json::Json;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The trail is begun anew past this size.
const MOST: u64 = 1 << 20;

/// A command being watched: its end is told too.
pub struct Watch {
    file: PathBuf,
    id: u32,
}

/// Commands whose positional words are not about places of the board.
const QUIET: &[&str] = &["highlight", "serve", "scene", "version", "help", "diff", "session", "points", "home", "stackups", "code", "synth", "recipes", "worker", "calc", "parts", "fields", "erc"];

/// The board's `.git/pcbcraft`, where editors and commands meet. None: not in a repository.
pub fn meeting(board: &Path) -> Option<PathBuf> {
    let full = std::fs::canonicalize(board).ok()?;
    let git = full.ancestors().skip(1).map(|d| d.join(".git")).find(|g| g.is_dir())?;
    Some(git.join("pcbcraft"))
}

/// Whether an editor shows a board of this repository now.
pub fn watched(board: &Path) -> bool {
    meeting(board).is_some_and(|d| d.join("watch.on").exists())
}

fn trail_of(board: &Path) -> Option<PathBuf> {
    let dir = meeting(board)?;
    dir.join("watch.on").exists().then(|| dir.join("watch.jsonl"))
}

/// One place marked for the person to look at.
#[derive(Clone, Debug)]
pub struct Mark {
    pub x: f64,
    pub y: f64,
    pub r: f64,
    pub label: String,
}

/// Mark places and parts on the board for the person (`pcbcraft highlight`): they stay on the
/// board in the editor until marked anew or cleared, kept in `.git/pcbcraft/highlight.json` for a
/// tab opened later. Returns that file.
pub fn highlight(board: &Path, marks: &[Mark], refs: &[String], nets: &[String], title: &str) -> Result<PathBuf, String> {
    let dir = meeting(board).ok_or("the board is in no git repository: the marks are kept in its .git folder")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let real = std::fs::canonicalize(board).map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    let j = Json::obj(vec![
        ("t", (now_ms() as f64).into()),
        ("board", real.as_str().into()),
        ("highlight", true.into()),
        ("title", title.into()),
        ("marks", Json::Arr(marks.iter().map(|m| Json::obj(vec![("x", m.x.into()), ("y", m.y.into()), ("r", m.r.into()), ("label", m.label.as_str().into())])).collect())),
        ("refs", Json::Arr(refs.iter().map(|r| r.as_str().into()).collect())),
        ("nets", Json::Arr(nets.iter().map(|r| r.as_str().into()).collect())),
    ]);
    let file = dir.join("highlight.json");
    std::fs::write(&file, j.write() + "\n").map_err(|e| format!("{}: {e}", file.display()))?;
    if let Some(trail) = trail_of(board) {
        let w = Watch { file: trail, id: std::process::id() };
        w.write(&j);
    }
    Ok(file)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// A reference of a part (R12, U3) or of a pad on one (U3.12), as a person writes it.
fn part_of(w: &str) -> Option<String> {
    let r = w.split('.').next()?;
    let letters = r.chars().take_while(|c| c.is_ascii_uppercase()).count();
    let digits = r[letters..].chars().all(|c| c.is_ascii_digit()) && r.len() > letters;
    (letters > 0 && letters <= 4 && digits).then(|| r.to_string())
}

fn point(v: &str) -> Option<(f64, f64)> {
    let (x, y) = v.split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// What a command line is about: points (x, y, radius), rectangles, parts and nets.
#[derive(Clone, Debug, Default)]
pub struct About {
    pub at: Vec<(f64, f64, f64)>,
    pub boxes: Vec<[f64; 4]>,
    pub refs: Vec<String>,
    pub nets: Vec<String>,
}

/// Read the places a command line names, from the words alone.
pub fn about(argv: &[String]) -> About {
    let mut ab = About::default();
    let radius = argv.iter().position(|a| a == "--radius").and_then(|i| argv.get(i + 1)).and_then(|v| v.parse::<f64>().ok());
    let mut i = 1;
    while i < argv.len() {
        let a = argv[i].as_str();
        let val = argv.get(i + 1).map(|s| s.as_str()).unwrap_or("");
        match a {
            "--at" | "--from" | "--to" => {
                if let Some((x, y)) = point(val) {
                    ab.at.push((x, y, radius.unwrap_or(1.5)));
                }
                i += 1;
            }
            "--avoid" | "--within" | "--area" => {
                let v: Vec<f64> = val.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                if v.len() == 4 {
                    ab.boxes.push([v[0], v[1], v[2], v[3]]);
                }
                i += 1;
            }
            "--link" | "--net" | "--ground" => {
                match part_of(val) {
                    Some(r) if val.contains('.') => ab.refs.push(r),
                    _ if val != "open" && !val.is_empty() => ab.nets.push(val.to_string()),
                    _ => {}
                }
                i += 1;
            }
            _ if a.starts_with('-') => {
                // An option with a value: its value is not a place.
                if !val.starts_with('-') && !matches!(a, "--json" | "--anew" | "--rest" | "--fix" | "--place" | "--all" | "--rip" | "--kicad" | "--blind" | "--no-axial") {
                    i += 1;
                }
            }
            _ if a.ends_with(".kicad_pcb") || a.contains('/') && !a.starts_with('/') => {}
            _ => match part_of(a) {
                Some(r) => ab.refs.push(r),
                // fence, line and such name nets as words of their own.
                None if a.starts_with('/') || a.contains('_') || a.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || "+-".contains(c)) => ab.nets.push(a.to_string()),
                None => {}
            },
        }
        i += 1;
    }
    ab
}

/// Tell the start of a command on a board an editor watches. None: no one watches.
pub fn begin(argv: &[String]) -> Option<Watch> {
    let cmd = argv.first()?.as_str();
    if QUIET.contains(&cmd) {
        return None;
    }
    let board = argv[1..].iter().find(|a| a.ends_with(".kicad_pcb") && Path::new(a).is_file())?;
    let file = trail_of(Path::new(board))?;
    let ab = about(argv);
    let at: Vec<Json> = ab.at.iter().map(|&(x, y, r)| Json::Arr(vec![x.into(), y.into(), r.into()])).collect();
    let boxes: Vec<Json> = ab.boxes.iter().map(|b| Json::Arr(b.iter().map(|&v| Json::from(v)).collect())).collect();
    let refs: Vec<Json> = ab.refs.iter().map(|r| Json::from(r.as_str())).collect();
    let nets: Vec<Json> = ab.nets.iter().map(|n| Json::from(n.as_str())).collect();
    let text: Vec<&str> = argv.iter().map(|s| s.as_str()).filter(|s| !s.ends_with(".kicad_pcb") && !s.starts_with("/private/") && !s.starts_with("/tmp/")).collect();
    let id = std::process::id();
    let line = Json::obj(vec![
        ("t", (now_ms() as f64).into()),
        ("id", (id as f64).into()),
        ("board", std::fs::canonicalize(board).map(|p| p.to_string_lossy().to_string()).unwrap_or_default().into()),
        ("cmd", cmd.into()),
        ("text", text.join(" ").chars().take(160).collect::<String>().into()),
        ("at", Json::Arr(at)),
        ("boxes", Json::Arr(boxes)),
        ("refs", Json::Arr(refs)),
        ("nets", Json::Arr(nets)),
    ]);
    let w = Watch { file, id };
    w.write(&line);
    Some(w)
}

impl Watch {
    fn write(&self, line: &Json) {
        if std::fs::metadata(&self.file).map(|m| m.len() > MOST).unwrap_or(false) {
            let _ = std::fs::remove_file(&self.file);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.file) {
            let _ = writeln!(f, "{}", line.write());
        }
    }

    /// Tell that the command is done, and whether it went well.
    pub fn end(&self, ok: bool) {
        self.write(&Json::obj(vec![("t", (now_ms() as f64).into()), ("id", (self.id as f64).into()), ("done", true.into()), ("ok", ok.into())]));
    }
}
