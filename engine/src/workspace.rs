// SPDX-License-Identifier: Apache-2.0
//! The workspace: one folder of the person's own that holds every project PCBCraft works on, each
//! a git repository of its own, with the person's settings beside them.
//!
//! PCBCraft changes files inside the workspace and nowhere else. A KiCad project from anywhere
//! else is taken in first: its files are copied, sorted into `kicad/`, `doc/` and `fab-old/`, and
//! committed as the first commit of a new repository, together with a record of where every file
//! came from and when. The folder it was taken from is read and never written to. A board drawn in
//! Eagle is taken in the same way, its files under `eagle/`, and converted to KiCad by KiCad as a
//! second commit.

use crate::json::Json;
use crate::project;
use crate::sexpr::Sx;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// The record of a take-in, at the top of the project it made.
pub const ORIGIN_FILE: &str = "pcbcraft-origin.json";
/// The person's settings, at the top of the workspace.
pub const SETTINGS_FILE: &str = "settings.json";
/// What a new project repository does not keep.
pub const IGNORE: &str = "*-backups/\n*.kicad_prl\nfp-info-cache\n*.lck\n~*\n_autosave-*\n/fab/\n.DS_Store\n";

fn home() -> PathBuf {
    std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| ".".into()).into()
}

/// Where the workspace is: `PCBCRAFT_HOME` when set, else `PCBCraft` in the home folder.
pub fn root() -> PathBuf {
    match std::env::var("PCBCRAFT_HOME") {
        Ok(d) if !d.is_empty() => PathBuf::from(d),
        _ => home().join("PCBCraft"),
    }
}

/// A path made absolute with its links resolved, also when its last parts do not exist yet.
fn real(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(path) };
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut at = abs.as_path();
    loop {
        if let Ok(c) = std::fs::canonicalize(at) {
            return rest.iter().rev().fold(c, |p, part| p.join(part));
        }
        match (at.parent(), at.file_name()) {
            (Some(p), Some(n)) => {
                rest.push(n.to_os_string());
                at = p;
            }
            _ => return abs,
        }
    }
}

/// Is the path inside the workspace?
pub fn holds(path: &Path) -> bool {
    let root = real(&root());
    let p = real(path);
    p != root && p.starts_with(&root)
}

/// Folders outside the workspace where this run may work all the same: the board an editor has
/// open in place (`pcbcraft serve --here`).
static HERE: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Let this run work on the board in its own folder, outside the workspace.
pub fn work_here(board: &Path) {
    if let (Some(dir), Ok(mut here)) = (real(board).parent().map(|d| d.to_path_buf()), HERE.lock()) {
        here.push(dir);
    }
}

/// Is the path in a folder this run works on in place?
pub fn in_place(path: &Path) -> bool {
    let p = real(path);
    HERE.lock().is_ok_and(|here| here.iter().any(|d| p.starts_with(d)))
}

/// Refuse to change anything outside the workspace, but for a board worked on in place.
pub fn guard(path: &Path) -> Result<(), String> {
    if holds(path) || in_place(path) {
        return Ok(());
    }
    Err(format!(
        "{} is outside the workspace ({}), and PCBCraft changes nothing there. Take the project in first (pcbcraft adopt FOLDER), or name the file to write with -o",
        path.display(),
        root().display()
    ))
}

/// A folder that a file service copies back and forth is no place for git repositories.
pub fn synced(root: &Path) -> Option<&'static str> {
    let p = real(root).to_string_lossy().to_lowercase();
    [("mobile documents", "iCloud"), ("icloud", "iCloud"), ("dropbox", "Dropbox"), ("onedrive", "OneDrive"), ("google drive", "Google Drive"), ("googledrive", "Google Drive")]
        .into_iter()
        .find(|(mark, _)| p.contains(mark))
        .map(|(_, name)| name)
}

#[derive(Default, Clone, Debug)]
pub struct Settings {
    /// Where the repository of a new project is to be pushed, with `{name}` for the project:
    /// `git@host:someone/{name}.git`. None: projects stay on this machine.
    pub remote: Option<String>,
    /// The size of the sticker a frame is kept free for on every board, as 37x8.5 (mm). None:
    /// no frame unless one is asked for.
    pub label: Option<String>,
    /// The command of the person's own AI assistant, which takes its task as its last argument
    /// and may run pcbcraft. None: habits are worked out by whoever is asked to, elsewhere.
    pub assistant: Option<String>,
}

impl Settings {
    pub fn load() -> Settings {
        let j = std::fs::read_to_string(root().join(SETTINGS_FILE)).ok().and_then(|t| Json::parse(&t).ok());
        let text = |k: &str| j.as_ref().and_then(|j| j.get(k)).and_then(|r| r.as_str()).filter(|r| !r.is_empty()).map(|r| r.to_string());
        Settings { remote: text("remote"), label: text("label"), assistant: text("assistant") }
    }

    pub fn save(&self) -> Result<(), String> {
        let root = root();
        std::fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
        let f = root.join(SETTINGS_FILE);
        let mut j = std::fs::read_to_string(&f).ok().and_then(|t| Json::parse(&t).ok()).filter(|j| matches!(j, Json::Obj(_))).unwrap_or_else(|| Json::obj(vec![]));
        j.set("remote", self.remote.as_deref().map(Json::from).unwrap_or(Json::Null));
        j.set("label", self.label.as_deref().map(Json::from).unwrap_or(Json::Null));
        j.set("assistant", self.assistant.as_deref().map(Json::from).unwrap_or(Json::Null));
        std::fs::write(&f, j.pretty() + "\n").map_err(|e| format!("{}: {e}", f.display()))
    }
}

/// One project of the workspace.
#[derive(Clone, Debug)]
pub struct ProjectInfo {
    pub name: String,
    pub dir: PathBuf,
    pub board: Option<PathBuf>,
    pub schematic: Option<PathBuf>,
    /// Where it was taken from and when; empty for a project that began in the workspace.
    pub from: String,
    pub taken: String,
}

impl ProjectInfo {
    pub fn to_json(&self) -> Json {
        let path = |p: &Option<PathBuf>| p.as_ref().map(|p| Json::from(p.to_string_lossy().to_string())).unwrap_or(Json::Null);
        Json::obj(vec![
            ("name", self.name.as_str().into()),
            ("dir", self.dir.to_string_lossy().to_string().into()),
            ("board", path(&self.board)),
            ("schematic", path(&self.schematic)),
            ("from", self.from.as_str().into()),
            ("taken", self.taken.as_str().into()),
        ])
    }
}

/// The KiCad project files in a folder, nearest first, not looking into backups or git.
fn project_files(dir: &Path, depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut level = vec![dir.to_path_buf()];
    for _ in 0..=depth {
        let mut next = Vec::new();
        for d in &level {
            let mut entries: Vec<PathBuf> = std::fs::read_dir(d).map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).collect()).unwrap_or_default();
            // The file the folder is named after first: another board beside it is not the project's.
            let own = |p: &PathBuf| p.file_stem() == dir.file_name() && p.extension().is_some_and(|x| x == "kicad_pro");
            entries.sort_by_key(|p| (!own(p), p.clone()));
            for p in entries {
                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if p.is_dir() {
                    if skipped_dir(&name).is_none() && !p.is_symlink() {
                        next.push(p);
                    }
                } else if name.ends_with(".kicad_pro") {
                    out.push(p);
                }
            }
        }
        level = next;
    }
    out
}

fn info_of(dir: &Path) -> Option<ProjectInfo> {
    let name = dir.file_name()?.to_string_lossy().to_string();
    let origin = std::fs::read_to_string(dir.join(ORIGIN_FILE)).ok().and_then(|t| Json::parse(&t).ok());
    let text = |k: &str| origin.as_ref().and_then(|o| o.get(k)).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let named = |k: &str| Some(dir.join(text(k))).filter(|p| !text(k).is_empty() && p.is_file());
    let (mut board, mut schematic) = (named("board"), named("schematic"));
    if board.is_none() || schematic.is_none() {
        let pro = project_files(dir, 2).into_iter().next();
        if origin.is_none() && pro.is_none() {
            return None;
        }
        if let Some(pro) = pro {
            board = board.or_else(|| Some(pro.with_extension("kicad_pcb")).filter(|p| p.is_file()));
            schematic = schematic.or_else(|| Some(pro.with_extension("kicad_sch")).filter(|p| p.is_file()));
        }
    }
    Some(ProjectInfo { name, dir: dir.to_path_buf(), board, schematic, from: text("from"), taken: text("taken") })
}

/// Every project of the workspace, by name.
pub fn projects() -> Vec<ProjectInfo> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root()).map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
    dirs.sort();
    dirs.iter().filter_map(|d| info_of(d)).collect()
}

pub fn find(name: &str) -> Option<ProjectInfo> {
    if name.is_empty() || name.contains(['/', '\\']) || name.starts_with('.') {
        return None;
    }
    info_of(&root().join(name))
}

/// The boards a project's name could mean, when nothing says which: several in one folder, none
/// of them named after the project, and no note of where it came from. Empty when it is clear.
pub fn undecided(name: &str) -> Vec<PathBuf> {
    let Some(info) = find(name) else { return Vec::new() };
    let Some(board) = info.board else { return Vec::new() };
    let origin = std::fs::read_to_string(info.dir.join(ORIGIN_FILE)).ok().and_then(|t| Json::parse(&t).ok());
    let noted = origin.as_ref().and_then(|o| o.get("board")).and_then(|v| v.as_str()).is_some_and(|b| !b.is_empty() && info.dir.join(b).is_file());
    if noted || board.file_stem().is_some_and(|s| s == name) {
        return Vec::new();
    }
    let beside: Vec<PathBuf> =
        project_files(&info.dir, 2).into_iter().filter(|p| p.parent() == board.parent()).map(|p| p.with_extension("kicad_pcb")).filter(|p| p.is_file()).collect();
    if beside.len() > 1 { beside } else { Vec::new() }
}

/// The project folder a path of the workspace belongs to.
pub fn project_root(path: &Path) -> Option<PathBuf> {
    let root = real(&root());
    let p = real(path);
    let first = p.strip_prefix(&root).ok()?.components().next()?;
    Some(root.join(first))
}

/// Take a project out of the workspace: its folder goes to the waste basket, from where it can
/// still be taken back. Returns where it went.
pub fn remove_project(dir: &Path) -> Result<PathBuf, String> {
    let root = real(&root());
    let dir = real(dir);
    if dir.parent() != Some(root.as_path()) {
        return Err(format!("{} is not a project of the workspace", dir.display()));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).ok_or("no home folder")?;
    let bin = if home.join(".Trash").is_dir() { home.join(".Trash") } else { home.join(".local/share/Trash/files") };
    std::fs::create_dir_all(&bin).map_err(|e| format!("{}: {e}", bin.display()))?;
    let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut to = bin.join(&name);
    let mut k = 2;
    while to.exists() {
        to = bin.join(format!("{name} {k}"));
        k += 1;
    }
    std::fs::rename(&dir, &to).map_err(|e| format!("{} → {}: {e}", dir.display(), to.display()))?;
    Ok(to)
}

/// Where the manufacturing files of a board go: `fab` at the top of its project, or next to a
/// board that is in no project.
pub fn fab_dir(board: &Path) -> PathBuf {
    project_root(board).filter(|r| r.is_dir() && *r != real(board)).unwrap_or_else(|| board.parent().unwrap_or(Path::new(".")).to_path_buf()).join("fab")
}

// ---------------------------------------------------------------------------------------------
// Taking a project in

#[derive(Clone, Debug)]
pub struct AdoptParams {
    /// Name of the project in the workspace; None: the name of the KiCad project.
    pub name: Option<String>,
    /// Files larger than this stay behind.
    pub max_bytes: u64,
    /// Only say what would be done.
    pub dry: bool,
    /// Take also what the repository the folder is in ignores.
    pub ignored: bool,
    /// After converting an Eagle board, place the parts' names anew so that they can be read.
    pub tidy: bool,
}

impl Default for AdoptParams {
    fn default() -> Self {
        AdoptParams { name: None, max_bytes: 50 * 1024 * 1024, dry: false, ignored: false, tidy: true }
    }
}

/// One file taken: where it was (under the folder taken from), where it is now (under the
/// project), and what it was.
#[derive(Clone, Debug)]
pub struct Taken {
    pub from: String,
    pub to: String,
    pub bytes: u64,
    pub modified: String,
}

#[derive(Clone, Debug, Default)]
pub struct AdoptReport {
    pub name: String,
    pub dir: PathBuf,
    /// The folder taken from, and the project file in it.
    pub from: PathBuf,
    pub project: String,
    pub board: Option<PathBuf>,
    pub schematic: Option<PathBuf>,
    pub files: Vec<Taken>,
    /// What stayed behind, and why.
    pub left: Vec<(String, String)>,
    /// What the project refers to outside its own folder.
    pub outside: Vec<String>,
    /// "same", "differs", or "not checked: why".
    pub netlist: String,
    pub remote: Option<String>,
    pub written: bool,
    /// The project was drawn in Eagle: its files are under `eagle/`, the board under `kicad/` is
    /// KiCad's conversion of it.
    pub eagle: bool,
    pub converted: Option<crate::eagle::Conversion>,
    /// Names placed anew after a conversion: (readable before, shown before, readable now, shown now).
    pub names: Option<(usize, usize, usize, usize)>,
    /// Why the names were left as the conversion gave them, when placing them anew failed.
    pub names_note: Option<String>,
}

impl AdoptReport {
    /// How many files went under each top folder.
    pub fn counts(&self) -> Vec<(String, usize)> {
        let mut out: Vec<(String, usize)> = Vec::new();
        for f in &self.files {
            let top = match f.to.split_once('/') {
                Some((t, _)) => format!("{t}/"),
                None => "the top".to_string(),
            };
            match out.iter_mut().find(|(t, _)| *t == top) {
                Some(e) => e.1 += 1,
                None => out.push((top, 1)),
            }
        }
        out
    }

    pub fn to_json(&self) -> Json {
        let path = |p: &Option<PathBuf>| p.as_ref().map(|p| Json::from(p.to_string_lossy().to_string())).unwrap_or(Json::Null);
        Json::obj(vec![
            ("name", self.name.as_str().into()),
            ("dir", self.dir.to_string_lossy().to_string().into()),
            ("from", self.from.to_string_lossy().to_string().into()),
            ("board", path(&self.board)),
            ("schematic", path(&self.schematic)),
            ("files", self.files.len().into()),
            ("counts", Json::Arr(self.counts().into_iter().map(|(t, n)| Json::obj(vec![("folder", t.into()), ("files", n.into())])).collect())),
            ("left", Json::Arr(self.left.iter().map(|(f, w)| Json::obj(vec![("from", f.as_str().into()), ("why", w.as_str().into())])).collect())),
            ("outside", Json::Arr(self.outside.iter().map(|o| o.as_str().into()).collect())),
            ("netlist", self.netlist.as_str().into()),
            ("remote", self.remote.as_deref().map(Json::from).unwrap_or(Json::Null)),
            ("written", self.written.into()),
            ("eagle", self.eagle.into()),
            ("names", self.names.map(|(a, b, c, d)| Json::Arr(vec![a.into(), b.into(), c.into(), d.into()])).unwrap_or(Json::Null)),
            (
                "converted",
                self.converted
                    .as_ref()
                    .map(|c| {
                        Json::obj(vec![
                            ("with", c.tool.as_str().into()),
                            ("parts", c.kicad.parts.into()),
                            ("nets", c.kicad.nets.into()),
                            ("eagle_parts", c.eagle.parts.into()),
                            ("eagle_nets", c.eagle.nets.into()),
                            ("tracks", c.tracks.into()),
                            ("zones", c.zones.into()),
                            ("stray", c.stray.into()),
                        ])
                    })
                    .unwrap_or(Json::Null),
            ),
        ])
    }
}

/// Folders that are never taken, with the reason.
fn skipped_dir(name: &str) -> Option<&'static str> {
    match name {
        ".git" => Some("git history: it stays with the original"),
        "node_modules" | "__pycache__" | ".history" | ".vscode" | ".idea" => Some("tool folder"),
        n if n.ends_with("-backups") => Some("KiCad's backups"),
        _ => None,
    }
}

/// Files that are never taken, with the reason.
fn skipped_file(name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    if name == ".DS_Store" || lower == "thumbs.db" || name == ".gitignore" || name == ".gitattributes" {
        return Some("belongs to the old folder");
    }
    if name == "fp-info-cache" || lower.ends_with(".kicad_prl") || lower.ends_with(".lck") || name.starts_with('~') {
        return Some("KiCad's own state of one machine");
    }
    if name == project::LOG_FILE {
        return Some("restore points of the old folder: their commits stay with it");
    }
    // Eagle keeps the last saves as name.b#1, name.s#1, name.l#1 and so on.
    if ext_of(name).split_once('#').is_some_and(|(kind, n)| matches!(kind, "b" | "s" | "l") && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
        return Some("backup copy");
    }
    if name.starts_with("_autosave-") || lower.ends_with(".bak") || lower.ends_with("-bak") || (name.starts_with('#') && name.ends_with('#')) {
        return Some("backup copy");
    }
    None
}

fn ext_of(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

/// Files KiCad reads as part of a project.
fn kicad_kind(name: &str) -> bool {
    matches!(name, "fp-lib-table" | "sym-lib-table" | "design-block-lib-table")
        || matches!(
            ext_of(name).as_str(),
            "kicad_pro" | "kicad_sch" | "kicad_pcb" | "kicad_sym" | "kicad_mod" | "kicad_wks" | "kicad_dru" | "kicad_jobset" | "kicad_dbl" | "pro" | "sch" | "lib" | "dcm" | "net"
        )
}

/// Files Eagle reads as part of a design.
fn eagle_kind(name: &str) -> bool {
    matches!(ext_of(name).as_str(), "brd" | "sch" | "lbr" | "dru" | "cam" | "ulp" | "scr" | "epf")
}

/// Does a file carry the name of a board: `name.ext`, `name-top.pdf`, `name rev2.zip`?
fn named_after(file: &str, board: &str) -> bool {
    let (file, board) = (file.to_lowercase(), board.to_lowercase());
    file.strip_prefix(&board).is_some_and(|rest| rest.starts_with(['.', '-', '_', ' ', '(']))
}

fn document(name: &str) -> bool {
    matches!(
        ext_of(name).as_str(),
        "pdf" | "md" | "txt" | "rtf" | "doc" | "docx" | "odt" | "xls" | "xlsx" | "ods" | "numbers" | "pages" | "key" | "ppt" | "pptx" | "odp" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "bmp" | "tif" | "tiff" | "svg" | "csv"
    )
}

/// What an earlier round of manufacturing left: plots, drill files, placement lists, archives.
fn old_output(name: &str) -> bool {
    let e = ext_of(name);
    let lower = name.to_lowercase();
    let gerber = e.len() >= 2 && e.starts_with('g') && (matches!(e.as_str(), "gbr" | "gbl" | "gtl" | "gbs" | "gts" | "gbo" | "gto" | "gbp" | "gtp" | "gko" | "gml" | "gbrjob") || e[1..].chars().all(|c| c.is_ascii_digit()) || (e.starts_with("gm") && e[2..].chars().all(|c| c.is_ascii_digit())));
    gerber
        || matches!(e.as_str(), "drl" | "xln" | "pos" | "ipc" | "d356" | "zip" | "rar" | "7z" | "tar" | "gz" | "tgz")
        || (e == "csv" && ["pos", "bom", "cpl", "pick", "place"].iter().any(|k| lower.contains(k)))
}

/// Files that belong at the top of a repository whatever they are.
fn top_file(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_uppercase();
    matches!(stem.as_str(), "README" | "LICENSE" | "LICENCE" | "NOTICE" | "CHANGELOG" | "COPYING")
}

/// A relative path with forward slashes, whatever the machine writes.
fn slashed(p: &Path) -> String {
    p.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect::<Vec<_>>().join("/")
}

/// `.` and `..` worked out on paper, without asking the disk.
fn tidy(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    // Reading a repository must not write to it: no refreshing of its index on the way.
    let out = Command::new("git").arg("-C").arg(dir).args(args).env("GIT_OPTIONAL_LOCKS", "0").output().map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// A repository needs a name to commit under. On a machine where git has none set, the project
/// gets one of its own, so that restore points can be saved at all.
pub(crate) fn ensure_identity(dir: &Path) -> Result<(), String> {
    for (key, value) in [("user.name", "PCBCraft"), ("user.email", "pcbcraft@localhost")] {
        if git(dir, &["config", key]).map(|v| v.is_empty()).unwrap_or(true) {
            git(dir, &["config", key, value])?;
        }
    }
    Ok(())
}

fn machine() -> String {
    Command::new("hostname")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .unwrap_or_default()
}

struct Found {
    /// Under the folder taken from.
    rel: PathBuf,
    abs: PathBuf,
    bytes: u64,
    modified: SystemTime,
}

fn walk(dir: &Path, top: &Path, project_dir: &Path, only: Option<&str>, max: u64, files: &mut Vec<Found>, left: &mut Vec<(String, String)>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).collect()).unwrap_or_default();
    entries.sort();
    let mut others = 0;
    for p in entries {
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let rel = p.strip_prefix(top).unwrap_or(&p).to_path_buf();
        let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
        if only.is_some_and(|board| !named_after(&name, board)) {
            others += 1;
            continue;
        }
        if meta.file_type().is_symlink() {
            left.push((slashed(&rel), "a link: what it points to is not followed".into()));
        } else if meta.is_dir() {
            if let Some(why) = skipped_dir(&name) {
                left.push((slashed(&rel) + "/", why.into()));
            } else if p != project_dir && !project_dir.starts_with(&p) && !project_files(&p, 0).is_empty() {
                left.push((slashed(&rel) + "/", "another KiCad project: take it in on its own".into()));
            } else {
                walk(&p, top, project_dir, None, max, files, left);
            }
        } else if let Some(why) = skipped_file(&name) {
            left.push((slashed(&rel), why.into()));
        } else if meta.len() > max {
            left.push((slashed(&rel), format!("{:.0} MB: over the size taken", meta.len() as f64 / 1048576.0)));
        } else {
            files.push(Found { rel, abs: p, bytes: meta.len(), modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH) });
        }
    }
    if others > 0 {
        left.push((format!("{others} other files and folders"), "the folder holds several boards: only what is named after this one is taken".into()));
    }
}

/// What the project names by path: its own libraries and 3D models. Returns the paths inside the
/// project folder, and what points outside it as it is written.
fn references(project_dir: &Path, files: &[Found]) -> (Vec<PathBuf>, Vec<String>) {
    let mut inside = Vec::new();
    let mut outside: Vec<String> = Vec::new();
    let mut note = |written: &str| {
        // Libraries and models that come with KiCad are named through its own variables.
        if written.is_empty() || (written.contains("${") && !written.contains("${KIPRJMOD}")) || written.contains("$(") {
            return;
        }
        let p = PathBuf::from(written.replace("${KIPRJMOD}", &project_dir.to_string_lossy()));
        let p = tidy(&if p.is_absolute() { p } else { project_dir.join(p) });
        if p.starts_with(project_dir) {
            inside.push(p);
        } else if !outside.iter().any(|o| o == written) {
            outside.push(written.to_string());
        }
    };
    for f in files.iter().filter(|f| f.abs.starts_with(project_dir)) {
        let name = f.abs.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if name == "fp-lib-table" || name == "sym-lib-table" || name == "design-block-lib-table" {
            let Ok(sx) = std::fs::read_to_string(&f.abs).map_err(|e| e.to_string()).and_then(|t| Sx::parse(&t)) else { continue };
            for lib in sx.children("lib") {
                note(lib.child("uri").and_then(|u| u.text(1)).unwrap_or(""));
            }
        } else if name.ends_with(".kicad_pcb") {
            let Ok(txt) = std::fs::read_to_string(&f.abs) else { continue };
            for part in txt.split("(model \"").skip(1) {
                note(part.split('"').next().unwrap_or(""));
            }
        }
    }
    (inside, outside)
}

/// Where a file goes in the project.
fn place_of(f: &Found, project_dir: &Path, referenced: &[PathBuf], at_top: bool, eagle: bool) -> Result<(&'static str, PathBuf), String> {
    let home = if eagle { "eagle" } else { "kicad" };
    let name = f.abs.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let in_project = f.abs.strip_prefix(project_dir).ok().map(|p| p.to_path_buf());
    if at_top && top_file(&name) {
        return Ok(("", PathBuf::from(&name)));
    }
    // Sorted files keep the folders they were in, counted from the project when they were in it.
    let rel = in_project.clone().unwrap_or_else(|| f.rel.clone());
    let Some(inside) = in_project else {
        return match () {
            _ if kicad_kind(&name) => Err("a KiCad file outside the project's folder".into()),
            _ if old_output(&name) => Ok(("fab-old", rel)),
            _ if document(&name) => Ok(("doc", rel)),
            _ => Ok(("other", rel)),
        };
    };
    // In the project's folder only what surely nothing reads by its place is moved: papers,
    // pictures and old output. Everything else keeps its place beside the project file.
    if kicad_kind(&name) || (eagle && eagle_kind(&name)) || referenced.iter().any(|r| f.abs.starts_with(r)) {
        Ok((home, inside))
    } else if old_output(&name) {
        Ok(("fab-old", rel))
    } else if document(&name) {
        Ok(("doc", rel))
    } else {
        Ok((home, inside))
    }
}

/// The path under a top folder, without a first folder that says the same again
/// (`doc/x.pdf` goes to `doc/x.pdf`, not `doc/doc/x.pdf`).
fn under(top: &str, rel: &Path, whole: bool) -> String {
    let again: &[&str] = match top {
        "doc" => &["doc", "docs"],
        "fab-old" => &["fab", "fab-old", "gerber", "gerbers"],
        _ => &[],
    };
    let mut parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
    if !whole && parts.len() > 1 && again.contains(&parts[0].to_lowercase().as_str()) {
        parts.remove(0);
    }
    if top.is_empty() {
        parts.join("/")
    } else {
        format!("{top}/{}", parts.join("/"))
    }
}

/// What is to be taken in.
struct Pick {
    /// The folder taken from.
    from: PathBuf,
    /// The project's own folder, in it or the same.
    project_dir: PathBuf,
    name: String,
    /// The file that stands for the project, under the folder taken from.
    project: String,
    /// An Eagle board instead of a KiCad project.
    eagle: bool,
    /// The folder holds other boards too: only the files named after this one belong to it.
    named_only: bool,
}

/// The Eagle boards lying directly in a folder.
fn eagle_boards(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| ext_of(&p.to_string_lossy()) == "brd" && p.is_file() && crate::eagle::is_eagle(p)).collect()).unwrap_or_default();
    out.sort();
    out
}

/// The project to take, from a folder or one of the project's files: a KiCad project, or a board
/// drawn in Eagle.
fn pick(source: &Path) -> Result<Pick, String> {
    let src = std::fs::canonicalize(source).map_err(|e| format!("{}: {e}", source.display()))?;
    let stem = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let kicad = |from: PathBuf, project_dir: PathBuf, name: String| {
        let project = slashed(project_dir.join(format!("{name}.kicad_pro")).strip_prefix(&from).unwrap_or(Path::new("")));
        Pick { from, project_dir, name, project, eagle: false, named_only: false }
    };
    let eagle = |board: &Path| {
        let dir = board.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf();
        let name = stem(board);
        Pick { from: dir.clone(), named_only: eagle_boards(&dir).len() > 1, project_dir: dir, project: format!("{name}.brd"), name, eagle: true }
    };
    if src.is_file() {
        let dir = src.parent().ok_or("no folder")?.to_path_buf();
        if matches!(ext_of(&src.to_string_lossy()).as_str(), "brd" | "sch") && crate::eagle::is_eagle(&src) {
            let board = src.with_extension("brd");
            if !board.is_file() || !crate::eagle::is_eagle(&board) {
                return Err(format!("{} is an Eagle schematic without its board. KiCad converts Eagle boards from the command line but not schematics alone: import it in KiCad (File, Import, Non-KiCad Project) and take the result in", source.display()));
            }
            return Ok(eagle(&board));
        }
        if crate::eagle::is_old_eagle(&src) {
            return Err(format!("{} is an Eagle file from before version 6, in a form KiCad does not read. Open it in Eagle 6 or later and save it, then take it in", source.display()));
        }
        // A .brd that is neither: an old KiCad board says so in its first line, anything else is
        // no board anyone here can read.
        if ext_of(&src.to_string_lossy()) == "brd" && !std::fs::read(&src).is_ok_and(|b| b.starts_with(b"PCBNEW")) {
            return Err(format!("{} is not a board that can be read: neither an Eagle board (version 6 or later) nor a KiCad one. The file may be empty or damaged", source.display()));
        }
        let here = project_files(&dir, 0);
        // A sheet of a larger schematic names its project by the project file beside it.
        let name = match here.iter().find(|p| stem(p) == stem(&src)) {
            Some(_) => stem(&src),
            None if here.len() == 1 => stem(&here[0]),
            None => stem(&src),
        };
        return Ok(kicad(dir.clone(), dir, name));
    }
    let found = project_files(&src, 4);
    match found.len() {
        1 => Ok(kicad(src, found[0].parent().unwrap_or(Path::new(".")).to_path_buf(), stem(&found[0]))),
        0 => {
            // An old project without a project file: one board or one schematic names it.
            let loose: Vec<PathBuf> = std::fs::read_dir(&src).map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| matches!(ext_of(&p.to_string_lossy()).as_str(), "kicad_pcb" | "kicad_sch")).collect()).unwrap_or_default();
            let mut names: Vec<String> = loose.iter().map(|p| stem(p)).collect();
            names.sort();
            names.dedup();
            let boards = eagle_boards(&src);
            match (names.len(), boards.len()) {
                (1, _) => Ok(kicad(src.clone(), src, names.remove(0))),
                (0, 1) => Ok(eagle(&boards[0])),
                (0, n) if n > 1 => Err(format!(
                    "{} holds several Eagle boards: name the one to take\n{}",
                    source.display(),
                    boards.iter().map(|p| format!("  {}", p.display())).collect::<Vec<_>>().join("\n")
                )),
                _ => Err(format!("no KiCad project and no Eagle board found in {}", source.display())),
            }
        }
        _ => Err(format!(
            "{} holds several KiCad projects: name the one to take\n{}",
            source.display(),
            found.iter().map(|p| format!("  {}", p.display())).collect::<Vec<_>>().join("\n")
        )),
    }
}

/// The project that was made from this folder and project earlier, if any.
pub fn taken_from(source: &Path) -> Option<ProjectInfo> {
    let pick = pick(source).ok()?;
    projects().into_iter().find(|p| {
        let o = std::fs::read_to_string(p.dir.join(ORIGIN_FILE)).ok().and_then(|t| Json::parse(&t).ok());
        let text = |k: &str| o.as_ref().and_then(|o| o.get(k)).and_then(|v| v.as_str()).unwrap_or("").to_string();
        Path::new(&text("from")) == pick.from && text("project") == pick.project
    })
}

/// The parts and nets of a schematic as KiCad sees them.
fn netlist(schematic: &Path, tag: &str) -> Result<String, String> {
    let tmp = std::env::temp_dir().join(format!("pcbcraft-adopt-{}-{tag}.net", std::process::id()));
    let run = crate::kicad::run_cli(&["sch", "export", "netlist", "--format", "kicadsexpr", "-o", &tmp.to_string_lossy(), &schematic.to_string_lossy()]);
    let txt = std::fs::read_to_string(&tmp);
    let _ = std::fs::remove_file(&tmp);
    run?;
    let sx = Sx::parse(&txt.map_err(|e| format!("netlist: {e}"))?)?;
    // Parts and nets only: the head of the file carries dates and the path it was read from.
    Ok(format!("{}\n{}", sx.child("components").map(|c| c.write()).unwrap_or_default(), sx.child("nets").map(|n| n.write()).unwrap_or_default()))
}

fn copy_kept(from: &Path, to: &Path, modified: SystemTime) -> Result<(), String> {
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    std::fs::copy(from, to).map_err(|e| format!("{} -> {}: {e}", from.display(), to.display()))?;
    // The copy keeps the day the original was last changed: an archive is read by its dates.
    if let Ok(f) = std::fs::File::options().write(true).open(to) {
        let _ = f.set_modified(modified);
    }
    Ok(())
}

/// Is the netlist of the copy the netlist of the original? The original is never opened by
/// KiCad where it lies: a copy of it as it was laid out goes to a scratch folder for that.
fn compare_netlists(files: &[(usize, String)], found: &[Found], project_dir: &Path, name: &str, new_schematic: &Path) -> String {
    let scratch = std::env::temp_dir().join(format!("pcbcraft-adopt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    let verdict = (|| -> Result<bool, String> {
        for (i, _) in files {
            let f = &found[*i];
            if let Ok(rel) = f.abs.strip_prefix(project_dir) {
                copy_kept(&f.abs, &scratch.join(rel), f.modified)?;
            }
        }
        let a = netlist(&scratch.join(format!("{name}.kicad_sch")), "a")?;
        let b = netlist(new_schematic, "b")?;
        Ok(a == b)
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    match verdict {
        Ok(true) => "same".into(),
        Ok(false) => "differs".into(),
        Err(e) => format!("not checked: {e}"),
    }
}

/// Give every part of a board its name on the silkscreen where it can be read, and keep the
/// result as a restore point. Returns how many names stood clear before and after, of how many.
fn place_names(board_file: &Path) -> Result<(usize, usize, usize, usize), String> {
    use crate::{drc, kicad, silk};
    let (b, mut doc) = kicad::load(board_file)?;
    let before = silk::report(&b, silk::MIN_HEIGHT);
    let plan = silk::plan(&b, &silk::SilkParams::default());
    silk::apply(&b, &mut doc, &plan)?;
    kicad::save(&b, &doc, board_file, &kicad::SaveOptions::default())?;
    let (b, _) = kicad::load(board_file)?;
    let after = silk::report(&b, silk::MIN_HEIGHT);
    project::Project::of(board_file).save_point("silk", "names placed anew after the conversion from Eagle", Json::Null, project::characterize(&b, &drc::check(&b)))?;
    Ok((before.clean, before.shown, after.clean, after.shown))
}

/// Take a KiCad project into the workspace: a copy of its files, sorted, as the first commit of a
/// repository of its own. Nothing is written to the folder it is taken from.
pub fn adopt(source: &Path, p: &AdoptParams) -> Result<AdoptReport, String> {
    let Pick { from, project_dir, name: project_name, project: project_rel, eagle, named_only } = pick(source)?;
    if holds(&from) {
        return Err(format!("{} is in the workspace already", source.display()));
    }
    let name: String = p.name.clone().unwrap_or_else(|| project_name.clone()).chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '-' }).collect();
    if name.is_empty() || name.starts_with('.') {
        return Err(format!("'{name}' is no name for a project"));
    }
    let root = root();
    let dir = root.join(&name);
    if dir.exists() {
        let known = info_of(&dir).filter(|i| !i.from.is_empty()).map(|i| format!(" (taken from {} on {})", i.from, i.taken)).unwrap_or_default();
        return Err(format!("{} is there already{known}: work on that one, or take this one in under another name with --name", dir.display()));
    }

    let mut found = Vec::new();
    let mut left = Vec::new();
    walk(&from, &from, &project_dir, named_only.then_some(project_name.as_str()), p.max_bytes, &mut found, &mut left);
    // What the repository the folder is in was told to ignore (build output and the like) is not
    // worth more here than it was there.
    if let Some(list) = git(&from, &["ls-files", "-co", "--exclude-standard", "-z", "--", "."]).ok().filter(|_| !p.ignored) {
        let listed: HashSet<PathBuf> = list.split('\0').filter(|l| !l.is_empty()).map(|l| PathBuf::from(l.trim_end_matches('/'))).collect();
        // A folder listed as one thing (a repository inside the repository) stands for its files.
        let known = |rel: &Path| rel.ancestors().any(|a| listed.contains(a));
        let (keep, ignored): (Vec<Found>, Vec<Found>) = found.into_iter().partition(|f| known(&f.rel));
        left.extend(ignored.iter().map(|f| (slashed(&f.rel), "ignored by the repository it was in".to_string())));
        found = keep;
    }
    let (referenced, outside) = references(&project_dir, &found);

    // Where every file goes; two files that would land on one name both keep their folders.
    let mut used: HashSet<String> = [ORIGIN_FILE.to_lowercase(), ".gitignore".to_string()].into();
    let mut moves: Vec<(usize, String)> = Vec::new();
    for (i, f) in found.iter().enumerate() {
        let at_top = f.rel.components().count() == 1;
        match place_of(f, &project_dir, &referenced, at_top, eagle) {
            Err(why) => left.push((slashed(&f.rel), why)),
            Ok((top, rel)) => {
                let mut to = under(top, &rel, false);
                if used.contains(&to.to_lowercase()) {
                    to = under(top, &f.rel, true);
                }
                let mut n = 2;
                while used.contains(&to.to_lowercase()) {
                    let base = under(top, &f.rel, true);
                    to = match base.rsplit_once('.') {
                        Some((stem, ext)) if !stem.ends_with('/') => format!("{stem}-{n}.{ext}"),
                        _ => format!("{base}-{n}"),
                    };
                    n += 1;
                }
                used.insert(to.to_lowercase());
                moves.push((i, to));
            }
        }
    }
    left.sort();

    let to_of = |orig: PathBuf| moves.iter().find(|(i, _)| found[*i].abs == orig).map(|(_, to)| to.clone());
    let board_to = to_of(project_dir.join(format!("{project_name}.kicad_pcb"))).or_else(|| {
        // A board under another name counts when it is the only one beside the project.
        let boards: Vec<&(usize, String)> = moves.iter().filter(|(i, _)| found[*i].abs.parent() == Some(project_dir.as_path()) && found[*i].abs.to_string_lossy().ends_with(".kicad_pcb")).collect();
        (boards.len() == 1).then(|| boards[0].1.clone())
    });
    let schematic_to = to_of(project_dir.join(format!("{project_name}.kicad_sch")));
    // The board of an Eagle project is the one KiCad makes of it.
    let eagle_board = to_of(project_dir.join(format!("{project_name}.brd"))).filter(|_| eagle);
    let (board_to, schematic_to) = if eagle { (Some(format!("kicad/{project_name}.kicad_pcb")), None) } else { (board_to, schematic_to) };
    if board_to.is_none() && schematic_to.is_none() {
        return Err(format!("{} has neither a board nor a schematic named {project_name}", project_dir.display()));
    }

    let settings = Settings::load();
    let remote = settings.remote.as_ref().map(|r| r.replace("{name}", &name));
    let taken = project::now_iso();
    let files: Vec<Taken> = moves.iter().map(|(i, to)| Taken { from: slashed(&found[*i].rel), to: to.clone(), bytes: found[*i].bytes, modified: project::iso(found[*i].modified) }).collect();
    let mut rep = AdoptReport {
        name: name.clone(),
        dir: dir.clone(),
        from: from.clone(),
        project: project_rel,
        board: board_to.as_ref().map(|b| dir.join(b)),
        schematic: schematic_to.as_ref().map(|s| dir.join(s)),
        files,
        left,
        outside,
        netlist: "not checked: nothing was written".into(),
        remote,
        written: false,
        eagle,
        converted: None,
        names: None,
        names_note: None,
    };
    if p.dry {
        return Ok(rep);
    }

    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let made = (|| -> Result<(), String> {
        for (i, to) in &moves {
            copy_kept(&found[*i].abs, &dir.join(to), found[*i].modified)?;
        }
        rep.netlist = match &rep.schematic {
            _ if eagle => "not checked: an Eagle project has no KiCad schematic".into(),
            Some(s) => compare_netlists(&moves, &found, &project_dir, &project_name, s),
            None => "not checked: the project has no schematic".into(),
        };

        // The repository the files came from, when they were in one: which commit, and whether
        // the files were as that commit has them.
        let source_git = git(&from, &["rev-parse", "--show-toplevel"]).ok().map(|top| {
            let text = |args: &[&str]| git(&from, args).unwrap_or_default();
            Json::obj(vec![
                ("top", top.as_str().into()),
                ("remote", text(&["config", "--get", "remote.origin.url"]).into()),
                ("branch", text(&["rev-parse", "--abbrev-ref", "HEAD"]).into()),
                ("commit", text(&["rev-parse", "HEAD"]).into()),
                ("clean", text(&["status", "--porcelain", "--", "."]).is_empty().into()),
            ])
        });
        let rel = |p: &Option<PathBuf>| p.as_ref().and_then(|p| p.strip_prefix(&dir).ok()).map(|p| Json::from(slashed(p))).unwrap_or(Json::Null);
        let mut origin = Json::obj(vec![
            ("taken", taken.as_str().into()),
            ("from", from.to_string_lossy().to_string().into()),
            ("project", rep.project.as_str().into()),
            ("machine", machine().into()),
            ("source_git", source_git.clone().unwrap_or(Json::Null)),
            ("board", rel(&rep.board)),
            ("schematic", rel(&rep.schematic)),
            ("netlist", rep.netlist.as_str().into()),
            ("outside", Json::Arr(rep.outside.iter().map(|o| o.as_str().into()).collect())),
            (
                "files",
                Json::Arr(rep.files.iter().map(|f| Json::obj(vec![("from", f.from.as_str().into()), ("to", f.to.as_str().into()), ("bytes", (f.bytes as usize).into()), ("modified", f.modified.as_str().into())])).collect()),
            ),
            ("left", Json::Arr(rep.left.iter().map(|(f, w)| Json::obj(vec![("from", f.as_str().into()), ("why", w.as_str().into())])).collect())),
        ]);
        std::fs::write(dir.join(ORIGIN_FILE), origin.pretty() + "\n").map_err(|e| format!("{ORIGIN_FILE}: {e}"))?;
        std::fs::write(dir.join(".gitignore"), IGNORE).map_err(|e| format!(".gitignore: {e}"))?;

        git(&dir, &["init", "-q", "-b", "main"])?;
        ensure_identity(&dir)?;
        git(&dir, &["add", "-A"])?;
        let counts = rep.counts().iter().map(|(t, n)| format!("{n} in {t}")).collect::<Vec<_>>().join(", ");
        let source = match &source_git {
            Some(g) => {
                let t = |k: &str| g.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
                format!(
                    "Source repository: {} at {}{}\n",
                    if t("remote").is_empty() { t("top") } else { t("remote") },
                    t("commit"),
                    if g.get("clean").and_then(|c| c.as_bool()).unwrap_or(true) { "" } else { ", with changes not committed there" }
                )
            }
            None => String::new(),
        };
        let body = format!(
            "Taken {taken} on {}. The folder was read, nothing in it was changed.\n{source}{} files: {counts}; {} left behind.\nNetlist of the copy against the original: {}.\nWhere every file came from is in {ORIGIN_FILE}.",
            machine(),
            rep.files.len(),
            rep.left.len(),
            rep.netlist
        );
        git(&dir, &["commit", "-q", "-m", &format!("Take in {project_name} from {}", from.display()), "-m", &body])?;

        // An Eagle board becomes a KiCad board by KiCad's own hand, as a commit of its own: the
        // first commit stays what the old folder held, byte for byte.
        if let (Some(from_board), Some(to_board)) = (&eagle_board, &rep.board) {
            // The message names the file the person knows, not the copy that is about to go.
            let copy = dir.join(from_board);
            let c = crate::eagle::convert(&copy, to_board).map_err(|e| e.replace(&*copy.to_string_lossy(), &project_dir.join(format!("{project_name}.brd")).to_string_lossy()))?;
            origin.set(
                "converted",
                Json::obj(vec![
                    ("from", from_board.as_str().into()),
                    ("with", c.tool.as_str().into()),
                    ("parts", c.kicad.parts.into()),
                    ("nets", c.kicad.nets.into()),
                    ("eagle_parts", c.eagle.parts.into()),
                    ("eagle_nets", c.eagle.nets.into()),
                    ("tracks", c.tracks.into()),
                    ("zones", c.zones.into()),
                    ("stray", c.stray.into()),
                ]),
            );
            std::fs::write(dir.join(ORIGIN_FILE), origin.pretty() + "\n").map_err(|e| format!("{ORIGIN_FILE}: {e}"))?;
            git(&dir, &["add", "-A"])?;
            let body = format!(
                "{} read {from_board} and wrote the board and its project file under kicad/.\n{} parts (the Eagle board has {} elements and holes), {} nets (Eagle: {} signals), {} track pieces, {} zones.\n{}The Eagle files stay under eagle/ as they were. The schematic is not converted.",
                c.tool,
                c.kicad.parts,
                c.eagle.parts,
                c.kicad.nets,
                c.eagle.nets,
                c.tracks,
                c.zones,
                if c.stray > 0 { format!("{} drawings on Eagle layers that KiCad has no counterpart for are on Eco2.User.\n", c.stray) } else { String::new() }
            );
            git(&dir, &["commit", "-q", "-m", &format!("Convert {project_name} from Eagle to KiCad"), "-m", &body])?;
            rep.converted = Some(c);

            // Eagle boards carry their names where the libraries put them, small and across each
            // other. They are placed anew as a restore point of its own: the board as KiCad
            // converted it is the commit before, one step back.
            if p.tidy {
                // A converted board may hold shapes nobody drew for this program: whatever goes
                // wrong here costs the names only, never the take-in.
                let placed = std::panic::catch_unwind(|| place_names(to_board)).unwrap_or_else(|_| Err("the board holds something the name placer cannot handle".into()));
                match placed {
                    Ok(n) => rep.names = Some(n),
                    Err(e) => {
                        let _ = git(&dir, &["checkout", "-q", "--", "."]);
                        rep.names_note = Some(e);
                    }
                }
            }
        }
        if let Some(url) = &rep.remote {
            git(&dir, &["remote", "add", "origin", url])?;
        }
        Ok(())
    })();
    if let Err(e) = made {
        // Half a project helps nobody; the original is whole, so the take-in can be run again.
        let _ = std::fs::remove_dir_all(&dir);
        return Err(e);
    }
    rep.written = true;
    Ok(rep)
}
