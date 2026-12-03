// SPDX-License-Identifier: Apache-2.0
//! PCBCraft app: the engine behind a window. The page asks for work with commands and watches it
//! happen through events; every finished stage is kept as a restore point, and the KiCad board
//! file is written when the person saves. Boards are worked on in the workspace only: a project
//! from elsewhere is taken in as a copy before it is opened.

use pcbcraft::board::Board;
use pcbcraft::json::Json;
use pcbcraft::place::PlaceParams;
use pcbcraft::project::{self, Project};
use pcbcraft::route::{LayerRole, RouteParams, Router};
use pcbcraft::{changes, drc, habits, kicad, place, scene, workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::{AppHandle, Emitter, Manager, State};

struct Session {
    path: PathBuf,
    board: Board,
    doc: kicad::Doc,
    /// Board outline chosen by the placer, not yet in the file.
    outline: Option<pcbcraft::geom::Aabb>,
    /// Router kept after stage one, so that stage two can carry on from it.
    router: Option<Router>,
    /// The board in memory is not what the file holds: stages have run or parts were moved by
    /// hand since the last save. The file is written only when the person saves, or when the
    /// manufacturing files are made.
    dirty: bool,
    /// The way back: the board as it was before each of the last changes.
    history: History,
    /// A move worked out while the part was still in hand: where to, and the board it gave.
    /// The board file as it was when it was last read or written here: when it was changed, and
    /// its length. Another one on disk means somebody else wrote it.
    seen: Option<(std::time::SystemTime, u64)>,
    /// Copper drawn by hand one change after another, and what looks like it.
    streak: Option<Streak>,
}

/// Copper changed by hand in the app, change after change: the restore point it started from,
/// the board then, and the spots of the board that look like what was done.
struct Streak {
    from: usize,
    base: Board,
    to: usize,
    hits: Vec<pcbcraft::alike::Found>,
    example: Vec<pcbcraft::alike::Spot>,
}

fn stamp(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// One state of the board on the way back or forth: the board as text, and what made it.
#[derive(Clone, Default)]
struct Step {
    label: String,
    text: String,
}

/// Undo and redo. `now` is the board as it stands; every change pushes the state before it.
#[derive(Default)]
struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    now: Step,
    at: Option<Instant>,
}

/// How many steps back are kept.
const UNDO_STEPS: usize = 40;

/// Note that the board has changed: what it was becomes a step to go back to. Hand edits that
/// follow each other within a moment (several parts dragged together) are one step.
fn advance(s: &mut Session, label: &str) {
    let text = kicad::to_string(&s.board, &s.doc, &kicad::SaveOptions { outline: s.outline });
    if text == s.history.now.text {
        return;
    }
    let h = &mut s.history;
    let same_move = label == "edit" && h.now.label == "edit" && h.at.is_some_and(|t| t.elapsed().as_millis() < 600);
    h.at = Some(Instant::now());
    if same_move {
        h.now.text = text;
        return;
    }
    let before = std::mem::replace(&mut h.now, Step { label: label.to_string(), text });
    h.undo.push(before);
    if h.undo.len() > UNDO_STEPS {
        h.undo.remove(0);
    }
    h.redo.clear();
}

/// Put another board into the session, keeping the way back.
fn swap(s: &mut Session, mut new: Session) {
    new.history = std::mem::take(&mut s.history);
    if new.path == s.path {
        new.streak = s.streak.take();
    }
    // A board that did not come from the file says nothing about what the file was last seen as.
    if new.seen.is_none() {
        new.seen = s.seen;
    }
    *s = new;
}

#[derive(Default)]
struct App {
    session: Arc<Mutex<Option<Session>>>,
    stop: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    /// The assistant is putting spots right in the board file: the copper is its until it is done.
    assisting: Arc<AtomicBool>,
}

fn load(path: PathBuf) -> Result<Session, String> {
    let (board, doc) = kicad::load(&path)?;
    let now = Step { label: "opened".into(), text: kicad::to_string(&board, &doc, &kicad::SaveOptions::default()) };
    // A file that somebody changed since its last restore point has not been seen yet: what is
    // to become of the change is asked first.
    let pending = changes::since_last_point(&path).ok().flatten().is_some_and(|c| !c.is_empty());
    let seen = if pending { None } else { stamp(&path) };
    Ok(Session { path, board, doc, outline: None, router: None, dirty: false, history: History { now, ..History::default() }, seen, streak: None })
}

/// A session from a board given as text: the file at `path` is not read, only the project
/// settings next to it.
fn from_text(path: PathBuf, text: &str) -> Result<Session, String> {
    let read = |ext: &str| std::fs::read_to_string(path.with_extension(ext)).ok();
    let (board, doc) = kicad::from_texts(text, read("kicad_pro").as_deref(), read("kicad_dru").as_deref())?;
    Ok(Session { path, board, doc, outline: None, router: None, dirty: true, history: History::default(), seen: None, streak: None })
}

/// Write the board in memory to its file. What the file held is kept as a restore point first.
fn write_file(s: &mut Session, stage: &str, note: &str) -> Result<(), String> {
    let project = Project::of(&s.path);
    project.keep_before_change()?;
    let opts = kicad::SaveOptions { outline: s.outline.take() };
    // A released board that is changed says from now on that it is a trial of the next revision.
    match pcbcraft::release::moved_on(&s.board, &s.doc, &s.path)? {
        Some((b, d, _)) => kicad::save(&b, &d, &s.path, &opts)?,
        None => kicad::save(&s.board, &s.doc, &s.path, &opts)?,
    }
    let router = s.router.take();
    let new = load(s.path.clone())?;
    swap(s, new);
    s.router = router;
    let rep = drc::check(&s.board);
    project.save_point(stage, note, Json::Null, project::characterize(&s.board, &rep))?;
    Ok(())
}

/// Everything the page needs to draw the board and judge it.
fn view(s: &Session) -> Json {
    let rep = drc::check(&s.board);
    let mut j = scene::scene(&s.board);
    j.set("file", s.path.to_string_lossy().to_string().into());
    j.set("metrics", project::characterize(&s.board, &rep));
    j.set("airwires", scene::lines(&rep.airwires));
    let project = Project::of(&s.path);
    j.set("points", Json::Arr(project.points().iter().map(|p| p.to_json()).collect()));
    // The project the board belongs to and its branches: other takes on the same board.
    if let Some(root) = workspace::project_root(&s.path) {
        j.set("project", root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into());
        j.set("branches", Json::Arr(project.branches().unwrap_or_default().iter().map(|b| b.to_json()).collect()));
    }
    j.set("roles", Json::Arr(pcbcraft::route::default_roles(&s.board).iter().map(|r| r.name().into()).collect()));
    j.set("can_optimize", s.router.is_some().into());
    if let Ok(m) = pcbcraft::maker::Maker::load("jlcpcb") {
        j.set("maker", m.name.as_str().into());
        j.set("maker_layers", Json::Arr(m.layer_counts().into_iter().map(|n| n.into()).collect()));
        j.set(
            "maker_stackups",
            Json::Arr(
                m.layer_counts()
                    .into_iter()
                    .flat_map(|n| m.stackups(n).into_iter().map(move |st| (n, st)))
                    .map(|(n, st)| {
                        Json::obj(vec![
                            ("layers", n.into()),
                            ("name", st.name.as_str().into()),
                            ("thickness", st.nominal.into()),
                            ("outer_oz", st.outer_oz.into()),
                            ("inner_oz", st.inner_oz.into()),
                            ("default", st.default.into()),
                        ])
                    })
                    .collect(),
            ),
        );
        j.set("maker_notes", Json::Arr(m.check(&s.board).into_iter().map(|w| w.into()).collect()));
    }
    j.set("vias_open", Json::Arr(s.board.open_vias.iter().map(|&o| o.into()).collect()));
    // What the board is called, and whether that is final.
    let (mut rev, released) = pcbcraft::release::standing(&s.board, &s.path);
    if s.dirty && project.has_rev(&s.board.rev) {
        // Changed here since it was released, though the file does not know yet.
        rev = project.working_rev(&s.board.rev);
    }
    j.set("name", pcbcraft::marks::name_of(&s.board, &s.path).into());
    j.set(
        "standing",
        Json::obj(vec![
            ("rev", rev.into()),
            ("released", (released && !s.dirty).into()),
            ("last", project.revs().last().map(|n| Json::from(format!("r{n}"))).unwrap_or(Json::Null)),
            ("next", project.next_rev().into()),
            ("label", workspace::Settings::load().label.map(Json::from).unwrap_or(Json::Null)),
        ]),
    );
    j.set("dirty", s.dirty.into());
    // The habits that hold here, without what was changed to learn them: that is long.
    let lesson = |h: &habits::Habit| {
        let mut j = h.to_json();
        j.set("changes", h.changes.get("lines").cloned().unwrap_or(Json::Arr(Vec::new())));
        j.set("open", h.open().into());
        j
    };
    j.set("habits", Json::Arr(habits::for_board(&s.path).iter().map(lesson).collect()));
    j.set("assistant", workspace::Settings::load().assistant.is_some().into());
    j.set("undo", s.history.undo.len().into());
    j.set("redo", s.history.redo.len().into());
    j
}

/// The file of the board in the session.
fn path_of(session: &Arc<Mutex<Option<Session>>>) -> Result<PathBuf, String> {
    Ok(session.lock().map_err(|e| e.to_string())?.as_ref().ok_or("open a board first")?.path.clone())
}

fn with<T>(state: &App, f: impl FnOnce(&mut Session) -> Result<T, String>) -> Result<T, String> {
    let mut g = state.session.lock().map_err(|e| e.to_string())?;
    f(g.as_mut().ok_or("open a board first")?)
}

/// Take the result of a stage into the session and keep it as a restore point. The board file
/// is not written: that happens when the person saves.
fn commit(s: &mut Session, stage: &str, note: &str, params: Json, extra: Vec<(&str, Json)>) -> Result<(), String> {
    let text = kicad::to_string(&s.board, &s.doc, &kicad::SaveOptions { outline: s.outline.take() });
    let router = s.router.take();
    // Through the text, as a file would go: model and document agree again.
    let new = from_text(s.path.clone(), &text)?;
    swap(s, new);
    s.router = router;
    advance(s, stage);
    // Anything but copper by hand ends the streak: what looked like it may not any more.
    if stage != "copper" {
        s.streak = None;
    }
    let rep = drc::check(&s.board);
    let mut m = project::characterize(&s.board, &rep);
    for (k, v) in extra {
        m.set(k, v);
    }
    Project::of(&s.path).save_draft(stage, note, params, m, &text)?;
    Ok(())
}

#[tauri::command]
fn startup_path() -> Option<String> {
    std::env::args().skip(1).find(|a| a.ends_with(".kicad_pcb") || a.ends_with(".kicad_sch") || a.ends_with(".kicad_pro") || a.ends_with(".brd"))
}

/// Unattended run from the command line:
/// `PCBCraft BOARD.kicad_pcb --auto place,route,optimize --snapshot OUT.png --view layers --quit`
/// runs the stages with their default parameters, saves pictures of the 3D view and closes.
/// `--branch NAME` goes over to that branch of the project first, starting it when it is new.
#[tauri::command]
fn startup_script() -> String {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let val = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    Json::obj(vec![
        ("auto", Json::Arr(val("--auto").unwrap_or_default().split(',').filter(|s| !s.is_empty()).map(|s| s.into()).collect())),
        ("snapshot", val("--snapshot").unwrap_or_default().into()),
        ("view", val("--view").unwrap_or_default().into()),
        ("move", val("--move").unwrap_or_default().into()),
        ("drag", val("--drag").unwrap_or_default().into()),
        ("hide", val("--hide").unwrap_or_default().into()),
        ("pick", val("--pick").unwrap_or_default().into()),
        ("rip", args.iter().any(|a| a == "--rip").into()),
        ("rest", args.iter().any(|a| a == "--rest").into()),
        ("undo", val("--undo").unwrap_or_default().into()),
        ("branch", val("--branch").unwrap_or_default().into()),
        ("outside", val("--outside").unwrap_or_default().into()),
        ("quit", args.iter().any(|a| a == "--quit").into()),
        ("build", env!("PCBCRAFT_BUILD").into()),
    ])
    .write()
}

fn base64(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' => continue,
            _ => return Err("bad base64".into()),
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

/// Save a picture the page made of its 3D view (a PNG data URL).
#[tauri::command]
fn save_png(path: String, data: String) -> Result<(), String> {
    let b64 = data.split_once(',').map(|x| x.1).unwrap_or(&data);
    std::fs::write(&path, base64(b64)?).map_err(|e| format!("{path}: {e}"))
}

#[tauri::command]
fn quit(app: AppHandle) {
    app.exit(0);
}

/// The projects of the workspace, each with the branch it is on and its last result.
#[tauri::command]
fn workspace_list() -> String {
    let projects = workspace::projects()
        .iter()
        .map(|p| {
            let mut j = p.to_json();
            if let Some(f) = p.board.as_ref().or(p.schematic.as_ref()) {
                let project = Project::of(f);
                j.set("branch", project.branch().unwrap_or_default().into());
                j.set("last", project.points().last().map(|pt| pt.to_json()).unwrap_or(Json::Null));
            }
            j
        })
        .collect();
    let root = workspace::root();
    Json::obj(vec![
        ("root", root.to_string_lossy().to_string().into()),
        ("synced", workspace::synced(&root).map(Json::from).unwrap_or(Json::Null)),
        ("projects", Json::Arr(projects)),
    ])
    .write()
}

/// The file to open for one of the files of a project: its board, or its schematic when it has
/// no board yet.
fn file_of(path: &std::path::Path) -> String {
    let board = path.with_extension("kicad_pcb");
    if board.is_file() { board } else { path.with_extension("kicad_sch") }.to_string_lossy().to_string()
}

/// Where a file the person picked is to be worked on. In the workspace: the file itself. Outside
/// it: the project it was taken in as earlier, or what taking it in now would do.
#[tauri::command]
fn workspace_place(path: String) -> Result<String, String> {
    let p = PathBuf::from(&path);
    if workspace::holds(&p) {
        // Any file of a project stands for the project: its board, or its schematic when it has no board.
        let path = if path.ends_with(".kicad_pcb") || path.ends_with(".kicad_sch") {
            path
        } else if path.ends_with(".kicad_pro") {
            file_of(&p)
        } else {
            let name = workspace::project_root(&p).and_then(|r| r.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_default();
            let found = workspace::find(&name).and_then(|i| i.board.or(i.schematic)).ok_or_else(|| format!("{path} is not a board, and its project has none"))?;
            found.to_string_lossy().to_string()
        };
        return Ok(Json::obj(vec![("inside", true.into()), ("path", path.into())]).write());
    }
    if let Some(known) = workspace::taken_from(&p) {
        return Ok(Json::obj(vec![("inside", false.into()), ("known", known.to_json())]).write());
    }
    let would = workspace::adopt(&p, &workspace::AdoptParams { dry: true, ..Default::default() })?;
    Ok(Json::obj(vec![("inside", false.into()), ("would", would.to_json())]).write())
}

/// Take a project into the workspace: a copy, as a repository of its own. The folder it is in
/// is not changed.
#[tauri::command]
fn adopt_project(path: String) -> Result<String, String> {
    workspace::adopt(&PathBuf::from(path), &workspace::AdoptParams::default()).map(|r| r.to_json().write())
}

/// Start a branch from the board as it stands here. What is not saved to the file yet stays in
/// hand and belongs to the new branch from now on.
#[tauri::command]
fn branch_new(name: String, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        Project::of(&s.path).branch_new(name.trim())?;
        Ok(view(s).write())
    })
}

/// Go over to another branch: its board comes into the session. Changes not yet in the file are
/// saved to the branch being left first when `save` says so; otherwise the switch is refused.
#[tauri::command]
fn branch_switch(name: String, save: bool, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        let project = Project::of(&s.path);
        let was = project.branch()?;
        if s.dirty {
            if !save {
                return Err("the board has changes that are not in its file yet".into());
            }
            write_file(s, "saved", &format!("saved before going over to {name}"))?;
        }
        project.branch_switch(&name)?;
        match load(s.path.clone()) {
            Ok(new) => *s = new,
            Err(e) => {
                // A branch from before the board was made has nothing to show: back to where we were.
                project.branch_switch(&was)?;
                return Err(format!("the branch {name} has no board to open: {e}"));
            }
        }
        Ok(view(s).write())
    })
}

#[tauri::command]
fn branch_delete(name: String, state: State<App>) -> Result<String, String> {
    with(&state, |s| {
        Project::of(&s.path).branch_delete(&name)?;
        Ok(view(s).write())
    })
}

#[tauri::command]
fn open_board(path: String, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    let s = load(PathBuf::from(path))?;
    let j = view(&s);
    *state.session.lock().map_err(|e| e.to_string())? = Some(s);
    Ok(j.write())
}

/// Board file for a schematic: the one next to it, or a new one made from the schematic.
#[tauri::command]
fn board_from_schematic(path: String, layers: usize, accept_erc: Option<bool>) -> Result<String, String> {
    let sch = PathBuf::from(&path);
    let out = sch.with_extension("kicad_pcb");
    if out.exists() {
        return Ok(Json::obj(vec![("board", out.to_string_lossy().to_string().into()), ("made", false.into())]).write());
    }
    // The schematic is checked first. With errors the board is made only when the person says so.
    if !accept_erc.unwrap_or(false) {
        if let Ok(erc) = pcbcraft::import::erc(&sch) {
            if !erc.errors.is_empty() {
                return Ok(Json::obj(vec![
                    ("made", false.into()),
                    ("erc_errors", erc.errors.len().into()),
                    ("erc", Json::Arr(erc.errors.iter().take(12).map(|e| e.as_str().into()).collect())),
                ])
                .write());
            }
        }
    }
    workspace::guard(&out)?;
    let rep = pcbcraft::import::import(&sch, &out, layers)?;
    Ok(Json::obj(vec![
        ("board", out.to_string_lossy().to_string().into()),
        ("made", true.into()),
        ("parts", rep.parts.into()),
        ("nets", rep.nets.into()),
        ("missing", Json::Arr(rep.missing.iter().map(|(r, f)| format!("{r}: footprint {f} not found").into()).collect())),
        ("unassigned", Json::Arr(rep.unassigned.iter().map(|r| format!("{r}: no footprint in the schematic").into()).collect())),
    ])
    .write())
}

/// Take the size, layers, build-up, rules, fixed parts and zones from an earlier board.
#[tauri::command]
fn take_after(path: String, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        let old = PathBuf::from(&path);
        let txt = std::fs::read_to_string(&old).map_err(|e| format!("{path}: {e}"))?;
        let rep = pcbcraft::template::apply(&mut s.doc, &pcbcraft::sexpr::Sx::parse(&txt)?)?;
        pcbcraft::template::adopt_rules(&s.path.with_extension("kicad_pro"), &old.with_extension("kicad_pro"))?;
        s.board.drop_copper();
        s.router = None;
        let note = format!(
            "after {}: outline {} pieces, {} layers, {} fixed parts, {} zones",
            old.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            rep.outline,
            rep.copper_layers,
            rep.fixtures.len(),
            rep.zones.len()
        );
        commit(s, "like", &note, Json::Null, Vec::new())?;
        let mut j = view(s);
        j.set("note", note.into());
        Ok(j.write())
    })
}

/// Where KiCad keeps the 3D models of its libraries.
fn model_dir() -> Option<PathBuf> {
    let mut tries: Vec<PathBuf> = Vec::new();
    for v in ["KICAD10_3DMODEL_DIR", "KICAD9_3DMODEL_DIR", "KICAD8_3DMODEL_DIR", "KISYS3DMOD"] {
        if let Ok(d) = std::env::var(v) {
            tries.push(d.into());
        }
    }
    tries.push("/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels".into());
    tries.push("/usr/share/kicad/3dmodels".into());
    for v in ["9.0", "10.0", "8.0"] {
        tries.push(format!("C:\\Program Files\\KiCad\\{v}\\share\\kicad\\3dmodels").into());
    }
    tries.into_iter().find(|d| d.is_dir())
}

/// The VRML text of a footprint's 3D model, read from the libraries installed with KiCad or from
/// the project. Footprints usually name the STEP file; the VRML file of the same name is drawn.
#[tauri::command]
fn read_model(path: String, state: State<App>) -> Result<String, String> {
    let project = with(&state, |s| Ok(s.path.parent().map(|p| p.to_path_buf()).unwrap_or_default()))?;
    let mut resolved = String::new();
    let mut rest = path.as_str();
    while let Some(i) = rest.find("${") {
        resolved.push_str(&rest[..i]);
        let Some(j) = rest[i..].find('}') else { break };
        let var = &rest[i + 2..i + j];
        let val = if var == "KIPRJMOD" {
            project.to_string_lossy().to_string()
        } else if var.ends_with("3DMODEL_DIR") || var == "KISYS3DMOD" {
            model_dir().map(|d| d.to_string_lossy().to_string()).ok_or("KiCad's 3D model libraries are not installed")?
        } else {
            std::env::var(var).unwrap_or_default()
        };
        resolved.push_str(&val);
        rest = &rest[i + j + 1..];
    }
    resolved.push_str(rest);
    let mut file = PathBuf::from(resolved);
    if !file.is_absolute() {
        file = project.join(file);
    }
    // Only model files are handed to the page, whatever a board file asks for.
    let file = file.with_extension("wrl");
    std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))
}

/// Change the number of copper layers and write the maker's layer build-up into the board.
#[tauri::command]
fn set_layers(layers: usize, stackup: Option<String>, thickness: Option<f64>, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        pcbcraft::maker::set_copper_layers(&mut s.doc, layers)?;
        let maker = pcbcraft::maker::Maker::load("jlcpcb")?;
        let st = match stackup.as_deref().filter(|n| !n.is_empty()) {
            Some(name) => maker.stackup_named(layers, name, thickness),
            None => maker.stackup(layers),
        };
        if let Some(st) = st {
            pcbcraft::maker::set_stackup(&mut s.doc, &st)?;
        }
        s.board.tracks.clear();
        s.board.vias.clear();
        s.router = None;
        commit(s, "layers", &format!("{layers} layers"), Json::obj(vec![("layers", layers.into())]), Vec::new())?;
        Ok(view(s).write())
    })
}

/// Say whether the vias are covered by solder mask or open in it. The picture and the names on
/// the silkscreen go by it.
#[tauri::command]
fn set_vias(covered: bool, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        s.doc.set_vias_covered(covered)?;
        commit(s, "vias", if covered { "vias covered by solder mask" } else { "vias open in the solder mask" }, Json::Null, Vec::new())?;
        Ok(view(s).write())
    })
}

/// Give inner layers over to planes: ground first, then the supplies by the number of pads on them.
#[tauri::command]
fn set_planes(count: usize, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        let inner = s.board.layers.len().saturating_sub(2);
        if inner == 0 {
            return Err("a two layer board has no inner layer for a plane: give it four layers first".into());
        }
        let plan = pcbcraft::planes::plan(&s.board, count.min(inner), &[]);
        let rep = pcbcraft::planes::apply(&s.board, &mut s.doc, &plan)?;
        let made: Vec<String> = rep.made.iter().map(|(layer, net, pads)| format!("{layer}: {net} ({pads} pads)")).collect();
        if !rep.made.is_empty() {
            s.board.drop_copper();
            s.router = None;
            commit(s, "planes", &made.join(", "), Json::obj(vec![("count", count.into())]), Vec::new())?;
        }
        let mut v = view(s);
        v.set("planes_made", Json::Arr(made.iter().map(|m| m.as_str().into()).collect()));
        v.set("planes_kept", Json::Arr(rep.skipped.iter().map(|m| m.as_str().into()).collect()));
        Ok(v.write())
    })
}

/// Set every part's name on the silkscreen: beside the part where there is room, further off
/// with a line to it, or in a table beside a crowded spot.
#[tauri::command]
fn place_silk(height: f64, min_height: f64, over_vias: bool, pad_gap: f64, leader: f64, matrix: bool, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        let min_height = min_height.max(0.3);
        let mut p = pcbcraft::silk::SilkParams { min_height, height: height.max(min_height), over_vias, pad_gap: pad_gap.max(0.0), leader: leader.max(0.0), matrix };
        habits::apply_silk(&mut p, &habits::options(&s.path, "silk"))?;
        let plan = pcbcraft::silk::plan(&s.board, &p);
        pcbcraft::silk::apply(&s.board, &mut s.doc, &plan)?;
        let omitted: Vec<Json> = plan.omitted.iter().map(|&i| s.board.parts[i].refdes.as_str().into()).collect();
        let note = format!("{} beside the part, {} with a line, {} in {} tables, {} without a name", plan.beside, plan.led, plan.tabled, plan.tables.len(), plan.omitted.len());
        let placed = Json::obj(vec![
            ("beside", plan.beside.into()),
            ("led", plan.led.into()),
            ("tabled", plan.tabled.into()),
            ("tables", plan.tables.len().into()),
            ("omitted", Json::Arr(omitted)),
            // Asked to print over the vias, but on this board they are open in the mask.
            ("vias_open", (over_vias && s.board.open_vias.iter().any(|&o| o) && !s.board.vias.is_empty()).into()),
            ("project_min", s.board.rules.text_height.into()),
        ]);
        let params = Json::obj(vec![
            ("height", p.height.into()),
            ("min_height", p.min_height.into()),
            ("over_vias", p.over_vias.into()),
            ("pad_gap", p.pad_gap.into()),
            ("leader", p.leader.into()),
            ("matrix", p.matrix.into()),
        ]);
        commit(s, "silk", &note, params, Vec::new())?;
        let mut v = view(s);
        v.set("silk_placed", placed);
        Ok(v.write())
    })
}

/// Take everything off the silkscreen: the parts' drawings and texts, and the board's. Names stay
/// in the footprints, hidden.
#[tauri::command]
fn strip_silk(state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        // Through the text, so that what was moved by hand and not saved yet goes along.
        let text = kicad::to_string(&s.board, &s.doc, &kicad::SaveOptions { outline: s.outline });
        let (_, mut doc) = kicad::parse(&text)?;
        let n = pcbcraft::silk::strip(&mut doc);
        let new = from_text(s.path.clone(), &doc.root.write())?;
        swap(s, new);
        commit(s, "silk", &format!("silkscreen off: {n} things"), Json::obj(vec![("off", true.into())]), Vec::new())?;
        let mut v = view(s);
        v.set("silk_stripped", n.into());
        Ok(v.write())
    })
}

/// The nets a line button works on: every net of a class with limits (a radio line's class)
/// that has tracks, and the net picked when it is not one of them.
fn line_nets(b: &pcbcraft::board::Board, picked: Option<usize>) -> Vec<usize> {
    let mut nets: Vec<usize> = (1..b.nets.len()).filter(|&n| b.limits.iter().any(|l| l.class == b.class_of(n).name) && b.tracks.iter().any(|t| t.net == n)).collect();
    if let Some(n) = picked.filter(|n| *n > 0 && *n < b.nets.len() && !nets.contains(n)) {
        nets.push(n);
    }
    nets
}

/// Lock or free the copper of radio lines: routing, placing and the rest leave locked copper
/// alone, and the parts it ends on stay locked.
#[tauri::command]
fn lock_lines(net: Option<usize>, lock: bool, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        let nets = line_nets(&s.board, net);
        if nets.is_empty() {
            return Err("no radio line to lock: pick a net (click one of its tracks), or give its class limits (z0, layers, vias, ground; see docs/netclasses.md)".into());
        }
        let mut pieces = 0;
        for t in s.board.tracks.iter_mut().filter(|t| nets.contains(&t.net) && t.locked != lock) {
            t.locked = lock;
            pieces += 1;
        }
        for v in s.board.vias.iter_mut().filter(|v| nets.contains(&v.net) && v.locked != lock) {
            v.locked = lock;
            pieces += 1;
        }
        let held = if lock { s.board.hold_parts() } else { 0 };
        let names: Vec<String> = nets.iter().map(|&n| s.board.net_name(n).to_string()).collect();
        s.dirty = true;
        commit(s, if lock { "lock" } else { "unlock" }, &format!("copper of {}", names.join(" ")), Json::Null, Vec::new())?;
        let mut v = view(s);
        v.set("lines", Json::obj(vec![("nets", Json::Arr(names.iter().map(|n| n.as_str().into()).collect())), ("pieces", pieces.into()), ("held", held.into()), ("lock", lock.into())]));
        Ok(v.write())
    })
}

/// Ground beside radio lines: vias along both sides, a pour, the reference layer whole under them.
#[tauri::command]
fn stitch_lines(net: Option<usize>, pitch: f64, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        let nets = line_nets(&s.board, net);
        if nets.is_empty() {
            return Err("no radio line to stitch: lay it first, then pick it or give its class limits".into());
        }
        let b = &s.board;
        let limit = nets.iter().find_map(|&n| b.limits.iter().find(|l| l.class == b.class_of(n).name).and_then(|l| l.ground.clone()));
        let under = limit.as_ref().and_then(|(l, m)| b.layers.iter().position(|x| x == l).map(|i| (i, *m)));
        let ground = under
            .and_then(|(l, _)| b.zones.iter().find(|z| z.layers & (1 << l) != 0).map(|z| z.net))
            .filter(|&n| n != 0)
            .or_else(|| b.nets.iter().position(|x| x == "GND"))
            .ok_or("no ground net: no zone on the reference layer and no net named GND")?;
        let p = pcbcraft::stitch::StitchParams { pitch: if pitch > 0.0 { pitch } else { 1.0 }, gap: 0.0, ground, pour: 1.0, under };
        // Through the text, so that what was moved by hand and not saved yet goes along.
        let text = kicad::to_string(&s.board, &s.doc, &kicad::SaveOptions { outline: s.outline });
        let Session { board: mut nb, mut doc, .. } = from_text(s.path.clone(), &text)?;
        let rep = pcbcraft::stitch::stitch(&mut nb, &mut doc, &nets, &p)?;
        let new = from_text(s.path.clone(), &kicad::to_string(&nb, &doc, &kicad::SaveOptions { outline: s.outline }))?;
        swap(s, new);
        let names: Vec<String> = nets.iter().map(|&n| s.board.net_name(n).to_string()).collect();
        commit(s, "stitch", &names.join(" "), Json::obj(vec![("pitch", p.pitch.into())]), Vec::new())?;
        let mut v = view(s);
        v.set("stitched", Json::obj(vec![("nets", Json::Arr(names.iter().map(|n| n.as_str().into()).collect())), ("vias", rep.vias.into()), ("left_out", rep.left_out.into()), ("zones", rep.zones.into())]));
        Ok(v.write())
    })
}

/// Make the nets of every match as long as its longest, by folding straight runs into meanders.
/// The matches are the ones `pcbcraft classes --apply` wrote into the design rules file.
#[tauri::command]
fn match_lengths(amplitude: f64, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        let rules = std::fs::read_to_string(s.path.with_extension("kicad_dru")).unwrap_or_default();
        let matches = pcbcraft::classes::read_matches(&rules);
        if matches.is_empty() {
            return Err("no lengths are asked to agree on this board: a net class says which (pcbcraft classes BOARD --apply FILE, see docs/netclasses.md)".into());
        }
        let layers = s.board.layers.len();
        let stack = pcbcraft::maker::stack_of(&s.doc).filter(|st| st.copper_layers() == layers).or_else(|| pcbcraft::maker::Maker::load("jlcpcb").ok().and_then(|m| m.stackup(layers)));
        let p = pcbcraft::tune::TuneParams { amplitude: amplitude.max(0.2), ..Default::default() };
        let mut trial = s.board.clone();
        let done = pcbcraft::tune::tune(&mut trial, &matches, stack.as_ref(), &p);
        let errors = |b: &Board| {
            let r = drc::check(b);
            r.violations.len() + r.missing_links()
        };
        if errors(&trial) > errors(&s.board) {
            return Err("the meanders would break rules: nothing changed".into());
        }
        let list: Vec<Json> = done
            .iter()
            .map(|t| {
                Json::obj(vec![
                    ("nets", Json::Arr(t.nets.iter().map(|n| n.as_str().into()).collect())),
                    ("within", t.within.into()),
                    ("spread", t.spread().into()),
                    ("bumps", t.bumps.into()),
                    ("ok", t.ok().into()),
                    ("missing", Json::Arr(t.missing.iter().map(|n| n.as_str().into()).collect())),
                ])
            })
            .collect();
        let bumps: usize = done.iter().map(|t| t.bumps).sum();
        if bumps > 0 {
            s.board = trial;
            // The router's own picture of the board no longer holds.
            s.router = None;
            let note = format!("{} of {} matches agree, {bumps} bumps", done.iter().filter(|t| t.ok()).count(), done.len());
            commit(s, "tune", &note, Json::obj(vec![("amplitude", p.amplitude.into())]), Vec::new())?;
        }
        let mut v = view(s);
        v.set("tuned", Json::Arr(list));
        Ok(v.write())
    })
}

/// Manufacturing files into the `fab` folder of the project.
#[tauri::command]
fn make_fab(state: State<App>) -> Result<String, String> {
    with(&state, |s| {
        // The manufacturing files are made from the file: finishing the board saves it.
        if s.dirty {
            write_file(s, "saved", "saved for the manufacturing files")?;
        }
        let dir = workspace::fab_dir(&s.path);
        let (rev, released, rep, _) = pcbcraft::release::fab(&s.path, &dir)?;
        Ok(Json::obj(vec![
            ("dir", dir.to_string_lossy().to_string().into()),
            ("rev", rev.into()),
            ("released", released.into()),
            ("files", Json::Arr(rep.files.iter().map(|f| f.to_string_lossy().to_string().into()).collect())),
            ("bom_lines", rep.bom_lines.into()),
            ("placed", rep.placed.into()),
            ("no_part_number", Json::Arr(rep.no_part_number.iter().map(|r| r.as_str().into()).collect())),
            ("warnings", Json::Arr(rep.warnings.iter().map(|w| w.as_str().into()).collect())),
        ])
        .write())
    })
}

fn mark_report(rep: &pcbcraft::marks::MarkReport) -> Json {
    Json::obj(vec![
        ("text", rep.text.as_str().into()),
        ("code_text", rep.code_text.as_str().into()),
        ("drawn", Json::Arr(rep.drawn.iter().map(|(kind, what, _, back, stayed)| Json::obj(vec![("kind", kind.as_str().into()), ("what", what.as_str().into()), ("back", (*back).into()), ("stayed", (*stayed).into())])).collect())),
        ("no_room", Json::Arr(rep.no_room.iter().map(|w| w.as_str().into()).collect())),
        ("names", rep.names_in_the_way.into()),
    ])
}

/// Print on the board what it is: name and revision in letters and as a code, room for a
/// sticker, a logo. Marks that are there stay where they stand unless `again` asks for new spots.
#[tauri::command]
fn mark_board(name: String, code: String, module: f64, label: String, side: String, again: bool, logo: String, logo_width: f64, state: State<App>) -> Result<String, String> {
    use pcbcraft::marks;
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        let name = if name.trim().is_empty() { marks::name_of(&s.board, &s.path) } else { name.trim().to_string() };
        let rev = if workspace::holds(&s.path) { Project::of(&s.path).working_rev(&s.board.rev) } else { pcbcraft::release::standing(&s.board, &s.path).0 };
        let mut p = marks::MarkParams { name: name.clone(), rev: rev.clone(), again, module: Some(module.clamp(0.2, 2.0)), ..Default::default() };
        match code.as_str() {
            "none" => p.no_code = true,
            k => p.code = pcbcraft::code2d::Kind::parse(k),
        }
        match label.trim() {
            "" | "none" => p.no_label = true,
            l => p.label = Some(marks::parse_size(l)?),
        }
        // The frame stays where it is when the sticker is the one it was drawn for.
        if !again && s.board.marks.iter().any(|m| m.kind == "label" && m.spec.first().map(|x| x.as_str()) == Some(label.trim())) {
            p.label = None;
        }
        p.back = match side.as_str() {
            "front" => Some(false),
            "back" => Some(true),
            _ => None,
        };
        match logo.as_str() {
            "" => {}
            "none" => p.no_logo = true,
            f => p.logo = Some(pcbcraft::svgin::logo(std::path::Path::new(f), logo_width.max(1.0))?),
        }
        s.doc.set_identity(&name, &rev, &pcbcraft::release::today())?;
        let rep = marks::apply(&s.board, &mut s.doc, &p)?;
        commit(s, "mark", &rep.text, Json::Null, Vec::new())?;
        if rep.names_in_the_way {
            let plan = pcbcraft::silk::plan(&s.board, &pcbcraft::silk::SilkParams::default());
            pcbcraft::silk::apply(&s.board, &mut s.doc, &plan)?;
            commit(s, "silk", "names placed again around the marks", Json::Null, Vec::new())?;
        }
        let mut v = view(s);
        v.set("marked", mark_report(&rep));
        Ok(v.write())
    })
}

/// Release the board as the next revision: the revision is printed on it, the manufacturing
/// files are made from exactly that, and both are committed under a tag of that name.
#[tauri::command]
fn release_board(note: String, accept: bool, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        // A release is made from the file: what is here is saved first.
        if s.dirty {
            write_file(s, "saved", "saved for the release")?;
        }
        let r = pcbcraft::release::release(&s.path, None, None, pcbcraft::release::usual(&s.board), note.trim(), accept)?;
        let new = load(s.path.clone())?;
        swap(s, new);
        s.dirty = false;
        let mut v = view(s);
        v.set(
            "released",
            Json::obj(vec![
                ("name", r.name.as_str().into()),
                ("rev", r.rev.as_str().into()),
                ("dir", r.dir.to_string_lossy().to_string().into()),
                ("marks", mark_report(&r.marks)),
                ("warnings", Json::Arr(r.fab.warnings.iter().map(|w| w.as_str().into()).collect())),
            ]),
        );
        Ok(v.write())
    })
}

/// Open a file with the program the system has for it.
fn open_file(path: &std::path::Path) -> Result<(), String> {
    let mut cmd = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(target_os = "windows") {
        let mut c = std::process::Command::new("cmd");
        c.arg("/C").arg("start").arg("");
        c
    } else {
        std::process::Command::new("xdg-open")
    };
    cmd.arg(path).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// The board as it is here on paper at its true size: a PDF in the fab folder, opened in the
/// viewer of the system to be printed from there.
#[tauri::command]
fn make_proof(paper: String, state: State<App>) -> Result<String, String> {
    with(&state, |s| {
        let paper = pcbcraft::proof::Paper::parse(&paper).ok_or("paper: a4 or a3")?;
        let project = Project::of(&s.path);
        let (mut rev, _) = pcbcraft::release::standing(&s.board, &s.path);
        if s.dirty && project.has_rev(&s.board.rev) {
            rev = project.working_rev(&s.board.rev);
        }
        let name = pcbcraft::marks::name_of(&s.board, &s.path);
        let (file, made) = pcbcraft::release::write_proof(&s.board, &name, &rev, paper, &workspace::fab_dir(&s.path))?;
        open_file(&file)?;
        Ok(Json::obj(vec![
            ("file", file.to_string_lossy().to_string().into()),
            ("pages", made.pages.into()),
            ("panels", made.panels.len().into()),
            ("paper", paper.name().to_uppercase().into()),
        ])
        .write())
    })
}

#[tauri::command]
fn board_view(state: State<App>) -> Result<String, String> {
    with(&state, |s| Ok(view(s).write()))
}

fn num(j: &Json, k: &str) -> Option<f64> {
    j.get(k).and_then(|v| v.as_f64())
}

fn place_params(board: &Board, j: &Json) -> PlaceParams {
    let mut p = j.get("style").and_then(|s| s.as_str()).and_then(PlaceParams::style).unwrap_or_default();
    if let Some(v) = num(j, "seed") {
        p.seed = v as u64;
    }
    if let Some(v) = num(j, "effort") {
        p.effort = v;
    }
    if let Some(v) = num(j, "spacing") {
        p.spacing = v;
    }
    if let Some(v) = num(j, "utilization") {
        p.utilization = v;
    }
    if let Some(v) = num(j, "aspect") {
        p.aspect = v;
    }
    if let Some(v) = num(j, "group") {
        p.group_weight = v;
    }
    if let Some(v) = j.get("rotate").and_then(|v| v.as_bool()) {
        p.rotate = v;
    }
    if let (Some(w), Some(h)) = (num(j, "width"), num(j, "height")) {
        if w > 0.0 && h > 0.0 {
            p.size = Some((w, h));
        }
    }
    p.fit = j.get("fit").and_then(|v| v.as_bool()).unwrap_or(false);
    p.weak_nets = board.zone_nets();
    p
}

fn route_params(board: &Board, j: &Json) -> RouteParams {
    let mut p = RouteParams::default();
    if let Some(v) = num(j, "grid") {
        p.grid = v.clamp(0.02, 1.0);
    }
    if let Some(v) = num(j, "max_iter") {
        p.max_iter = v as usize;
    }
    p.centre = j.get("centre").and_then(|v| v.as_bool()).unwrap_or(true);
    p.blind = j.get("blind").and_then(|v| v.as_bool()).unwrap_or(false);
    if let Some(v) = num(j, "via_cost") {
        p.via_cost = v;
    }
    if let Some(v) = num(j, "dir_penalty") {
        p.dir_penalty = v;
    }
    if let Some(v) = num(j, "turn_cost") {
        p.turn_cost = v;
    }
    if let Some(v) = num(j, "patience") {
        p.patience = v as usize;
    }
    if let Some(v) = num(j, "fanout_pitch") {
        p.fanout_pitch = v;
    }
    if let Some(v) = num(j, "passes") {
        p.optimize_passes = v as usize;
    }
    if let Some(v) = num(j, "opt_via_cost") {
        p.opt_via_cost = v;
    }
    if let Some(v) = num(j, "opt_dir_penalty") {
        p.opt_dir_penalty = v;
    }
    let roles: Vec<LayerRole> = j
        .get("layers")
        .map(|l| l.as_arr().iter().filter_map(|r| r.as_str().and_then(LayerRole::parse)).collect())
        .unwrap_or_default();
    if roles.len() == board.layers.len() {
        p.roles = roles;
    }
    p.auto_planes = j.get("planes").and_then(|v| v.as_bool()).unwrap_or(true);
    p
}

/// Board size the placer would pick with these parameters: "the proposal".
#[tauri::command]
fn propose_size(params: String, state: State<App>) -> Result<String, String> {
    let j = Json::parse(&params)?;
    with(&state, |s| {
        let mut p = place_params(&s.board, &j);
        habits::apply_place(&mut p, &habits::options(&s.path, "place"))?;
        let (w, h) = place::propose_size(&s.board, &p);
        Ok(Json::obj(vec![("width", w.into()), ("height", h.into())]).write())
    })
}

/// Run a stage on its own thread. Progress and the end of the run reach the page as events.
fn spawn_run(app: AppHandle, state: &App, work: impl FnOnce(&AppHandle, &Arc<Mutex<Option<Session>>>, &AtomicBool) -> Result<(), String> + Send + 'static) -> Result<(), String> {
    if state.busy.swap(true, Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    state.stop.store(false, Ordering::SeqCst);
    let (session, stop, busy) = (state.session.clone(), state.stop.clone(), state.busy.clone());
    std::thread::spawn(move || {
        let r = work(&app, &session, &stop);
        busy.store(false, Ordering::SeqCst);
        let payload = match (r, session.lock()) {
            (Ok(()), Ok(g)) => g.as_ref().map(|s| view(s).write()).unwrap_or_default(),
            (Err(e), _) => Json::obj(vec![("error", e.into())]).write(),
            (_, Err(e)) => Json::obj(vec![("error", e.to_string().into())]).write(),
        };
        let _ = app.emit("done", payload);
    });
    Ok(())
}

#[tauri::command]
fn run_place(params: String, app: AppHandle, state: State<App>) -> Result<(), String> {
    let j = Json::parse(&params)?;
    spawn_run(app, &state, move |app, session, stop| {
        if j.get("sides").and_then(|v| v.as_str()) == Some("front") {
            // KiCad turns the unlocked parts on the back to the front, in the board file itself;
            // the placement that follows is saved as the restore point.
            let mut g = session.lock().map_err(|e| e.to_string())?;
            let s = g.as_mut().ok_or("open a board first")?;
            // KiCad turns the parts in a copy; the copy is read into the session and removed.
            let from = s.path.with_extension("turn-in.kicad_pcb");
            let tmp = s.path.with_extension("turn-out.kicad_pcb");
            kicad::save(&s.board, &s.doc, &from, &kicad::SaveOptions { outline: s.outline })?;
            let turned = pcbcraft::fab::parts_to_front(&from, &tmp);
            let text = std::fs::read_to_string(&tmp);
            for f in [&from, &tmp] {
                let _ = std::fs::remove_file(f);
                let _ = std::fs::remove_file(f.with_extension("kicad_prl"));
            }
            if turned? > 0 {
                let new = from_text(s.path.clone(), &text.map_err(|e| e.to_string())?)?;
                swap(s, new);
            }
        }
        let mut board = session.lock().map_err(|e| e.to_string())?.as_ref().ok_or("open a board first")?.board.clone();
        let mut p = place_params(&board, &j);
        habits::apply_place(&mut p, &habits::options(&path_of(session)?, "place"))?;
        p.binds = pcbcraft::bind::for_file(&board, &path_of(session)?, &p.weak_nets);
        board.drop_copper();
        let had_outline = !board.edges.is_empty();
        let rep = place::place(&mut board, &p, &mut |b, st| {
            if st.step % 2 == 0 || st.step == st.steps {
                let _ = app.emit("progress", scene::place_event(b, st).write());
            }
            !stop.load(Ordering::SeqCst)
        });
        let mut g = session.lock().map_err(|e| e.to_string())?;
        let s = g.as_mut().ok_or("open a board first")?;
        s.board = board;
        s.router = None;
        s.outline = if p.fit || p.size.is_some() || !had_outline { Some(rep.region) } else { None };
        commit(s, "place", j.get("note").and_then(|n| n.as_str()).unwrap_or(""), j.clone(), vec![("seconds", (rep.ms as f64 / 1000.0).into())])
    })
}

/// Show the routing track by track: every net whose copper changes is sent to the page, in
/// batches a screen refresh apart so that the page keeps up at any speed. `flush` sends what is
/// waiting; call it before the whole board is sent, so that nothing old arrives after it.
type Flush = Box<dyn Fn() + Send>;
fn live_tap(app: &AppHandle) -> (pcbcraft::route::Tap, Flush) {
    let waiting: Arc<Mutex<(Vec<Json>, Instant)>> = Arc::new(Mutex::new((Vec::new(), Instant::now())));
    let send = |app: &AppHandle, w: &mut (Vec<Json>, Instant)| {
        if !w.0.is_empty() {
            let _ = app.emit("live", Json::Arr(std::mem::take(&mut w.0)).write());
        }
        w.1 = Instant::now();
    };
    let (a1, w1) = (app.clone(), waiting.clone());
    let tap: pcbcraft::route::Tap = Box::new(move |net, tracks, vias| {
        let (t, v) = scene::copper(&tracks, &vias);
        let Ok(mut w) = w1.lock() else { return };
        w.0.push(Json::Arr(vec![net.into(), t, v]));
        if w.1.elapsed().as_millis() >= 16 {
            send(&a1, &mut w);
        }
    });
    let (a2, w2) = (app.clone(), waiting);
    let flush: Flush = Box::new(move || {
        if let Ok(mut w) = w2.lock() {
            send(&a2, &mut w);
        }
    });
    (tap, flush)
}

/// Stage one (and, with passes above zero, stage two right after it).
#[tauri::command]
fn run_route(params: String, app: AppHandle, state: State<App>) -> Result<(), String> {
    let j = Json::parse(&params)?;
    spawn_run(app, &state, move |app, session, stop| {
        let mut board = {
            let mut g = session.lock().map_err(|e| e.to_string())?;
            let s = g.as_mut().ok_or("open a board first")?;
            // The routing kept from before is replaced by this one: let it go now, not at the end,
            // so that the two are never in memory at once. On a large board each is gigabytes.
            s.router = None;
            s.board.clone()
        };
        let mut p = route_params(&board, &j);
        habits::apply_route(&mut p, &mut board, &habits::options(&path_of(session)?, "route"))?;
        // The rest: only the nets with something open are routed, around everything that stays.
        let rest = j.get("rest").and_then(|v| v.as_bool()).unwrap_or(false) && !board.tracks.is_empty();
        if rest {
            let open: Vec<usize> = drc::check(&board).unconnected.iter().map(|u| u.0).collect();
            let whole: Vec<usize> = open.iter().cloned().filter(|&n| board.plane_layers(n) == 0).collect();
            board.tracks.retain(|t| t.locked || !whole.contains(&t.net));
            board.vias.retain(|v| v.locked || !whole.contains(&v.net));
            p.keep = true;
            p.only_nets = open;
        } else {
            pcbcraft::route::clear_for(&mut board, &mut p);
        }
        // What stays: the rest of the board, or the locked copper.
        let kept = (board.tracks.clone(), board.vias.clone());
        let shows_kept = !kept.0.is_empty() || !kept.1.is_empty();
        let t0 = Instant::now();
        let live = j.get("live").and_then(|v| v.as_bool()).unwrap_or(false);
        let (tap, flush) = live_tap(&app);
        let mut cb = |r: &Router, st: &pcbcraft::route::IterStat| {
            flush();
            let mut ev = scene::route_event(r, st);
            if shows_kept {
                // The picture of the whole board: what stays, and what the router has laid.
                let (mut t, mut v) = r.emit();
                t.extend(kept.0.iter().cloned());
                v.extend(kept.1.iter().cloned());
                let (tj, vj) = scene::copper(&t, &v);
                ev.set("tracks", tj);
                ev.set("vias", vj);
            }
            let _ = app.emit("progress", ev.write());
            !stop.load(Ordering::SeqCst)
        };
        let mut r = Router::new(&board, &p);
        if live {
            r.set_tap(Some(tap));
        }
        r.negotiate(&mut cb);
        if p.optimize_passes > 0 && !stop.load(Ordering::SeqCst) {
            r.optimize(&mut cb);
        }
        r.set_tap(None);
        let (tracks, vias) = r.emit();
        let kept = pcbcraft::route::lay(&mut board, &p, tracks, vias);
        r.centred = pcbcraft::route::centred(&mut board, &p, kept);
        let rounds = r.stats.iter().filter(|s| s.stage == "negotiate").count();
        let escapes = r.fans_used;
        let warnings = Json::Arr(r.warnings.iter().map(|w| w.as_str().into()).collect());
        let _ = app.emit("warnings", warnings.write());
        let mut g = session.lock().map_err(|e| e.to_string())?;
        let s = g.as_mut().ok_or("open a board first")?;
        s.board = board;
        // Stage two carries on from a routing of the whole board only.
        s.router = if rest { None } else { Some(r) };
        commit(
            s,
            "route",
            j.get("note").and_then(|n| n.as_str()).unwrap_or(""),
            j.clone(),
            vec![("seconds", ((t0.elapsed().as_secs_f64() * 10.0).round() / 10.0).into()), ("rounds", rounds.into()), ("escapes", escapes.into())],
        )
    })
}

/// Stage two on its own, continuing from the routing held in memory.
#[tauri::command]
fn run_optimize(params: String, app: AppHandle, state: State<App>) -> Result<(), String> {
    let j = Json::parse(&params)?;
    spawn_run(app, &state, move |app, session, stop| {
        let (mut r, mut board) = {
            let mut g = session.lock().map_err(|e| e.to_string())?;
            let s = g.as_mut().ok_or("open a board first")?;
            (s.router.take().ok_or("route the board first: optimising continues from a routing made in this session")?, s.board.clone())
        };
        let mut p = route_params(&board, &j);
        habits::apply_route(&mut p, &mut board.clone(), &habits::options(&path_of(session)?, "route"))?;
        r.set_optimize(p.optimize_passes.max(1), p.opt_dir_penalty, p.opt_via_cost);
        let t0 = Instant::now();
        let (tap, flush) = live_tap(&app);
        if j.get("live").and_then(|v| v.as_bool()).unwrap_or(false) {
            r.set_tap(Some(tap));
        }
        r.optimize(&mut |r, st| {
            flush();
            let _ = app.emit("progress", scene::route_event(r, st).write());
            !stop.load(Ordering::SeqCst)
        });
        r.set_tap(None);
        let (tracks, vias) = r.emit();
        // The routing held in memory started afresh: the locked copper stays beside it.
        board.drop_copper();
        let kept = board.tracks.len();
        board.tracks.extend(tracks);
        board.vias.extend(vias);
        r.centred = pcbcraft::route::centred(&mut board, &p, kept);
        let mut g = session.lock().map_err(|e| e.to_string())?;
        let s = g.as_mut().ok_or("open a board first")?;
        s.board = board;
        s.router = Some(r);
        commit(s, "optimize", "", j.clone(), vec![("seconds", ((t0.elapsed().as_secs_f64() * 10.0).round() / 10.0).into())])
    })
}

#[tauri::command]
fn stop_run(state: State<App>) {
    state.stop.store(true, Ordering::SeqCst);
}

/// A part moved, turned or locked by hand. Kept in memory until `save_edits`.
#[tauri::command]
fn edit_part(index: usize, x: f64, y: f64, rot: f64, locked: bool, state: State<App>) -> Result<(), String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        if let Some(net) = s.board.held().get(index).copied().flatten() {
            let part = &s.board.parts[index];
            if !locked || part.pos.x != x || part.pos.y != y || part.rot != rot {
                return Err(format!("{} is held by the locked copper of {}: unlock that first", part.refdes, s.board.net_name(net)));
            }
        }
        let part = s.board.parts.get_mut(index).ok_or("no such part")?;
        let moved = part.pos.x != x || part.pos.y != y || part.rot != rot;
        part.pos = pcbcraft::geom::Pt::new(x, y);
        part.rot = rot;
        part.locked = locked;
        if moved {
            // Tracks no longer meet the pads: the routing has to be made again.
            s.board.drop_copper();
            s.router = None;
        }
        s.dirty = true;
        advance(s, "edit");
        Ok(())
    })
}

/// Go a step back, or forth again. The board on the screen changes; the file does not.
fn step(state: &State<App>, back: bool) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        let h = &mut s.history;
        let Some(to) = (if back { h.undo.pop() } else { h.redo.pop() }) else {
            return Err(if back { "nothing to undo" } else { "nothing to redo" }.into());
        };
        // What is undone is the change that made the present state; what is redone, the one
        // that made the state we go to.
        let what = if back { h.now.label.clone() } else { to.label.clone() };
        let from = std::mem::replace(&mut h.now, to.clone());
        if back {
            h.redo.push(from);
        } else {
            h.undo.push(from);
        }
        let new = from_text(s.path.clone(), &to.text)?;
        swap(s, new);
        s.streak = None;
        let mut v = view(s);
        v.set("stepped", what.as_str().into());
        Ok(v.write())
    })
}

#[tauri::command]
fn undo(state: State<App>) -> Result<String, String> {
    step(&state, true)
}

#[tauri::command]
fn redo(state: State<App>) -> Result<String, String> {
    step(&state, false)
}

/// A part moved by hand on a routed board: it takes its tracks along. The tracks that went to it
/// are taken up and its nets routed again around everything that stays. Refused, with the board
/// as it was, when the part would lie on something.
#[tauri::command]
fn move_part(index: usize, x: f64, y: f64, rot: f64, params: String, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    let j = Json::parse(&params)?;
    with(&state, |s| {
        let mut p = route_params(&s.board, &j);
        habits::apply_route(&mut p, &mut s.board.clone(), &habits::options(&s.path, "route"))?;
        let name = s.board.parts.get(index).map(|q| q.refdes.clone()).ok_or("no such part")?;
        s.router = None;
        let rep = pcbcraft::rework::move_part(&mut s.board, index, pcbcraft::geom::Pt::new(x, y), rot, &p, &mut |_, _| true)?;
        let open: usize = rep.open.iter().map(|o| o.1).sum();
        commit(s, "move", &format!("{name} moved"), Json::Null, vec![("seconds", (rep.ms as f64 / 1000.0).into())])?;
        let mut v = view(s);
        v.set(
            "moved",
            Json::obj(vec![
                ("ref", name.as_str().into()),
                ("nets", rep.nets.len().into()),
                ("others", rep.others.into()),
                ("widened", rep.widened.into()),
                ("open", open.into()),
                ("seconds", (rep.ms as f64 / 1000.0).into()),
            ]),
        );
        Ok(v.write())
    })
}

/// Take up a net picked by hand, to make room. Of a plane net only the copper at the spot.
#[tauri::command]
fn rip_net(net: usize, x: f64, y: f64, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        let name = s.board.net_name(net).to_string();
        let (tracks, vias) = pcbcraft::rework::rip_at(&mut s.board, net, pcbcraft::geom::Pt::new(x, y));
        if tracks + vias == 0 {
            if s.board.tracks.iter().any(|t| t.net == net && t.locked) {
                return Err(format!("{name} is locked: free its copper first (Unlock lines)"));
            }
            return Err(format!("{name} has no copper there"));
        }
        s.router = None;
        commit(s, "rip", &format!("{name} taken up"), Json::Null, Vec::new())?;
        let mut v = view(s);
        v.set("ripped", Json::obj(vec![("name", name.as_str().into()), ("tracks", tracks.into()), ("vias", vias.into())]));
        Ok(v.write())
    })
}

#[tauri::command]
fn save_edits(note: String, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        write_file(s, "saved", &note)?;
        Ok(view(s).write())
    })
}

#[tauri::command]
fn restore_point(id: usize, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        // Into the session, not onto the file: the person saves when it is the one they want.
        let text = Project::of(&s.path).point_text(id)?;
        let new = from_text(s.path.clone(), &text)?;
        swap(s, new);
        advance(s, &format!("restore point #{id}"));
        Ok(view(s).write())
    })
}

/// Open the board in KiCad for a closer look or hand work.
#[tauri::command]
fn open_in_kicad(state: State<App>) -> Result<(), String> {
    with(&state, |s| {
        if s.dirty {
            return Err("KiCad opens the file, and the board here has changes that are not in it yet: save first".into());
        }
        // The board editor itself, not the project window in front of it; where that is not
        // found, whatever the system opens a board file with.
        let mut tries: Vec<std::process::Command> = Vec::new();
        if cfg!(target_os = "macos") {
            for app in ["/Applications/KiCad/PCB Editor.app", "/Applications/PCB Editor.app"] {
                if std::path::Path::new(app).exists() {
                    let mut c = std::process::Command::new("open");
                    c.arg("-a").arg(app);
                    tries.push(c);
                }
            }
            let mut c = std::process::Command::new("open");
            c.arg("-a").arg("KiCad");
            tries.push(c);
        } else if cfg!(target_os = "windows") {
            for v in ["9.0", "10.0", "8.0"] {
                let exe = format!("C:\\Program Files\\KiCad\\{v}\\bin\\pcbnew.exe");
                if std::path::Path::new(&exe).exists() {
                    tries.push(std::process::Command::new(exe));
                }
            }
            let mut c = std::process::Command::new("cmd");
            c.arg("/C").arg("start").arg("");
            tries.push(c);
        } else {
            tries.push(std::process::Command::new("pcbnew"));
            tries.push(std::process::Command::new("xdg-open"));
        }
        let mut last = String::from("no program to open the board with");
        for mut cmd in tries {
            match cmd.arg(&s.path).spawn() {
                Ok(_) => return Ok(()),
                Err(e) => last = e.to_string(),
            }
        }
        Err(last)
    })
}

/// The memory the app holds: now, at the most so far, the machine's, and the routing kept in the
/// session for stage two. Bytes.
#[tauri::command]
fn memory(state: State<App>) -> String {
    use pcbcraft::memory;
    let kept = state.session.try_lock().ok().and_then(|g| g.as_ref().and_then(|s| s.router.as_ref().map(|r| r.bytes() as f64)));
    let n = |v: Option<u64>| v.map(|v| Json::from(v as f64)).unwrap_or(Json::Null);
    Json::obj(vec![("now", n(memory::now())), ("peak", n(memory::peak())), ("installed", n(memory::installed())), ("kept", kept.map(Json::from).unwrap_or(Json::Null))]).write()
}

/// Whether the board file was written by somebody else since it was last read or written here,
/// and what they changed. While KiCad has the board open nothing is asked: it may write again.
#[tauri::command]
fn outside_change(state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Ok("null".into());
    }
    with(&state, |s| {
        let now = stamp(&s.path);
        if now.is_none() || now == s.seen {
            return Ok("null".into());
        }
        // A board that came into the session without its file being read knows of no change.
        if s.seen.is_none() && s.dirty {
            s.seen = now;
            return Ok("null".into());
        }
        let kicad = changes::open_in_kicad(&s.path);
        let found = changes::since_last_point(&s.path)?.filter(|c| !c.is_empty());
        let Some(c) = found else {
            // Saved again with nothing different: nothing to ask. The board here stays.
            if !kicad {
                s.seen = now;
            }
            return Ok("null".into());
        };
        let mut j = c.to_json();
        j.set("kicad", kicad.into());
        j.set("dirty", s.dirty.into());
        j.set("moved", Json::Arr(c.moved().into_iter().map(Json::from).collect()));
        j.set("workspace", workspace::holds(&s.path).into());
        j.set("project", workspace::project_root(&s.path).and_then(|r| r.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_default().into());
        Ok(j.write())
    })
}

/// The board in the session read from its file again, after somebody else wrote it.
fn reread(s: &mut Session) -> Result<String, String> {
    let new = load(s.path.clone())?;
    swap(s, new);
    s.router = None;
    advance(s, "edited by hand");
    Ok(view(s).write())
}

/// What is done with a change by hand: "take" keeps it, "back" puts the board back, "habit"
/// keeps it and makes a habit of it, "later" leaves the question for another time.
#[tauri::command]
fn outside_answer(answer: String, lock: bool, name: String, scope: String, said: String, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| {
        if answer == "later" {
            s.seen = stamp(&s.path);
            return Ok(view(s).write());
        }
        if changes::open_in_kicad(&s.path) {
            return Err("KiCad has the board open: close it there first, so that the two do not write over each other".into());
        }
        let c = changes::since_last_point(&s.path)?.ok_or("the board is as its last restore point has it")?;
        match answer.as_str() {
            "back" => {
                changes::put_back(&s.path, &c)?;
            }
            "take" => {
                changes::take(&s.path, &c, lock, "")?;
            }
            "habit" => {
                let scope = habits::Scope::parse(&scope).ok_or("the habit holds for the board, the project or all projects")?;
                habits::add(&s.path, &name, scope, &said, c.to_json())?;
                let pt = changes::take(&s.path, &c, lock, "")?;
                habits::set_point(&s.path, &name, pt.id)?;
            }
            other => return Err(format!("no such answer: {other}")),
        }
        reread(s)
    })
}

#[tauri::command]
fn habit_switch(name: String, on: bool, state: State<App>) -> Result<String, String> {
    with(&state, |s| {
        habits::switch(&s.path, &name, on)?;
        Ok(view(s).write())
    })
}

#[tauri::command]
fn habit_drop(name: String, state: State<App>) -> Result<String, String> {
    with(&state, |s| {
        habits::drop(&s.path, &name)?;
        Ok(view(s).write())
    })
}

/// Hand a habit to the person's assistant to be worked out. What the assistant says comes as
/// "assistant" events, and "assistant_done" when it is through, with the board's view or the
/// reason it failed.
#[tauri::command]
fn habit_work(name: String, app: AppHandle, state: State<App>) -> Result<(), String> {
    let path = path_of(&state.session)?;
    let session = state.session.clone();
    std::thread::spawn(move || {
        let r = habits::work(&path, &name, &mut |line| {
            let _ = app.emit("assistant", Json::obj(vec![("name", name.as_str().into()), ("line", line.into())]).write());
        });
        let mut j = match session.lock() {
            Ok(g) => g.as_ref().map(view).unwrap_or(Json::Null),
            Err(_) => Json::Null,
        };
        let done = match r {
            Ok(h) => Json::obj(vec![("name", h.name.as_str().into()), ("does", h.does.as_str().into()), ("needs", h.needs.as_str().into()), ("options", h.options_text().into())]),
            Err(e) => Json::obj(vec![("name", name.as_str().into()), ("error", e.into())]),
        };
        if matches!(j, Json::Null) {
            j = Json::obj(vec![]);
        }
        let _ = app.emit("assistant_done", Json::obj(vec![("habit", done), ("view", j)]).write());
    });
    Ok(())
}

/// A finishing pass with a habit: the person's assistant puts right, one by one, the spots of the
/// board that look like the one the habit was learned from. It writes the board file, so a board
/// with changes not yet saved is not handed over.
#[tauri::command]
fn habit_finish(name: String, app: AppHandle, state: State<App>) -> Result<(), String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(&state, |s| if s.dirty { Err("save the board first: the finishing pass works on the file".to_string()) } else { Ok(()) })?;
    if state.assisting.swap(true, Ordering::SeqCst) {
        return Err("the assistant is at work already".into());
    }
    let path = path_of(&state.session)?;
    let session = state.session.clone();
    let assisting = state.assisting.clone();
    std::thread::spawn(move || {
        let r = habits::finish(&path, &name, 20, &mut |line| {
            let _ = app.emit("assistant", Json::obj(vec![("name", name.as_str().into()), ("line", line.into())]).write());
        });
        let j = match session.lock() {
            Ok(mut g) => g.as_mut().and_then(|s| reread(s).ok()).and_then(|t| Json::parse(&t).ok()).unwrap_or(Json::obj(vec![])),
            Err(_) => Json::obj(vec![]),
        };
        let done = match r {
            Ok(n) => Json::obj(vec![("name", name.as_str().into()), ("finished", n.into())]),
            Err(e) => Json::obj(vec![("name", name.as_str().into()), ("error", e.into())]),
        };
        assisting.store(false, Ordering::SeqCst);
        let _ = app.emit("assistant_done", Json::obj(vec![("habit", done), ("view", j)]).write());
    });
    Ok(())
}

/// The spots like what was drawn by hand, for the page: each with its number in the list.
fn hits_json(s: &Session) -> Json {
    match &s.streak {
        Some(k) => Json::obj(vec![
            ("hits", Json::Arr(k.hits.iter().map(|f| f.to_json(&s.board)).collect())),
            ("example", Json::Arr(k.example.iter().map(|e| e.to_json(&k.base)).collect())),
        ]),
        None => Json::obj(vec![("hits", Json::Arr(Vec::new())), ("example", Json::Arr(Vec::new()))]),
    }
}

/// Copper drawn or taken up by hand: `edit` is `{"drop": ["t12", "v3"], "tracks": [[layer,
/// width, net, [[x, y], …]]], "vias": [[x, y, net]], "note": "…"}`. A change that brings a fault
/// is refused; taking copper up may leave links open, drawing may close them. Every change is a
/// step back and a restore point. When the copper is whole again (no more links open than when
/// the drawing began), the spots of the board that look like what was done are found.
#[tauri::command]
fn copper_edit(edit: String, state: State<App>) -> Result<String, String> {
    use pcbcraft::copper::{self, Edit};
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    if state.assisting.load(Ordering::SeqCst) {
        return Err("the assistant is putting spots right: wait until it is done".into());
    }
    let j = Json::parse(&edit).map_err(|e| format!("the edit: {e}"))?;
    with(&state, |s| {
        let mut e = Edit::default();
        for d in j.get("drop").map(|d| d.as_arr()).unwrap_or(&[]) {
            copper::parse_ids(d.as_str().unwrap_or(""), &mut e)?;
        }
        let pt = |p: &Json| -> Option<pcbcraft::geom::Pt> { Some(pcbcraft::geom::Pt::new(p.as_arr().first()?.as_f64()?, p.as_arr().get(1)?.as_f64()?)) };
        for t in j.get("tracks").map(|t| t.as_arr()).unwrap_or(&[]) {
            let a = t.as_arr();
            let (layer, width, net) = (a.first().and_then(|v| v.as_f64()).ok_or("a track without a layer")? as usize, a.get(1).and_then(|v| v.as_f64()).ok_or("a track without a width")?, a.get(2).and_then(|v| v.as_f64()).ok_or("a track without a net")? as usize);
            let pts: Vec<_> = a.get(3).map(|p| p.as_arr()).unwrap_or(&[]).iter().filter_map(pt).collect();
            if pts.len() >= 2 {
                e.tracks.push((layer, width, net, pts));
            }
        }
        for v in j.get("vias").map(|v| v.as_arr()).unwrap_or(&[]) {
            let a = v.as_arr();
            let p = pt(v).ok_or("a via without a place")?;
            let net = a.get(2).and_then(|n| n.as_f64()).ok_or("a via without a net")? as usize;
            let (dia, drill) = { let c = s.board.class_of(net); (c.via_dia, c.via_drill) };
            e.vias.push((p, net, dia, drill));
        }
        if e.is_empty() {
            return Err("nothing to change".into());
        }
        let drawn = !e.tracks.is_empty() || !e.vias.is_empty();
        let after = e.apply(&s.board)?;
        let said = copper::judge_with(&s.board, &after, true)?;
        let project = Project::of(&s.path);
        if s.streak.is_none() {
            let from = project.points().last().map(|p| p.id).unwrap_or(0);
            s.streak = Some(Streak { from, base: s.board.clone(), to: from, hits: Vec::new(), example: Vec::new() });
        }
        s.board = after;
        s.router = None;
        let note = j.get("note").and_then(|n| n.as_str()).unwrap_or(if drawn { "copper drawn by hand" } else { "copper taken up by hand" }).to_string();
        commit(s, "copper", &note, Json::Null, Vec::new())?;
        let to = project.points().last().map(|p| p.id).unwrap_or(0);
        let whole = copper::open_links(&s.board) <= s.streak.as_ref().map(|k| copper::open_links(&k.base)).unwrap_or(0);
        if let Some(k) = s.streak.as_mut() {
            k.to = to;
            k.hits.clear();
            k.example.clear();
            if whole {
                let spots = pcbcraft::alike::spots_of(&k.base, &s.board);
                let ex = pcbcraft::alike::Example { before: k.base.clone(), after: s.board.clone(), points: (k.from, to), spots };
                let no = pcbcraft::alike::refused(&s.path, k.from, to);
                k.hits = pcbcraft::alike::find(&s.board, &ex, 0.6, 20).into_iter().filter(|f| !no.iter().any(|(n, p)| n == s.board.net_name(f.spot.net) && p.dist(f.spot.at) < 0.05)).collect();
                k.example = ex.spots;
            }
        }
        let mut v = view(s);
        v.set("copper", said.as_str().into());
        v.set("alike", hits_json(s));
        Ok(v.write())
    })
}

/// The person's word on spots offered as like what they drew: "no" leaves them and says so in
/// the board's lessons; "yes" saves the board and hands them to the assistant to be put right
/// like the example, in the background (events `assistant` and `assistant_done`).
#[tauri::command]
fn hits_answer(answer: String, which: Vec<usize>, said: String, app: AppHandle, state: State<App>) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    if state.assisting.load(Ordering::SeqCst) && answer == "yes" {
        return Err("the assistant is at work already".into());
    }
    let (path, ex, picked) = with(&state, |s| {
        let k = s.streak.as_ref().ok_or("nothing was drawn by hand to compare with")?;
        let picked: Vec<pcbcraft::alike::Found> = which.iter().filter_map(|&i| k.hits.get(i).cloned()).collect();
        if picked.is_empty() {
            return Err("none of those spots is offered".into());
        }
        let ex = pcbcraft::alike::Example { before: k.base.clone(), after: s.board.clone(), points: (k.from, k.to), spots: k.example.clone() };
        Ok((s.path.clone(), ex, picked))
    })?;
    let yes = answer == "yes";
    for f in &picked {
        pcbcraft::alike::record(&path, &ex, f, yes, &said)?;
    }
    if !yes {
        return with(&state, |s| {
            if let Some(k) = s.streak.as_mut() {
                k.hits.retain(|h| !picked.iter().any(|p| p.spot.net == h.spot.net && p.spot.at.dist(h.spot.at) < 0.05));
            }
            let mut v = view(s);
            v.set("alike", hits_json(s));
            Ok(v.write())
        });
    }
    // The assistant works on the file: it is written first, as the person would save it.
    with(&state, |s| {
        if s.dirty {
            write_file(s, "saved", "saved for the assistant to put spots right like the copper drawn by hand")?;
        }
        Ok(())
    })?;
    let session = state.session.clone();
    let assisting = state.assisting.clone();
    assisting.store(true, Ordering::SeqCst);
    std::thread::spawn(move || {
        let label = format!("{} spot(s) like the copper drawn by hand", picked.len());
        let r = habits::finish_spots(&path, &ex, &picked, &said, &mut |line| {
            let _ = app.emit("assistant", Json::obj(vec![("name", label.as_str().into()), ("line", line.into())]).write());
        });
        let j = match session.lock() {
            Ok(mut g) => g
                .as_mut()
                .and_then(|s| {
                    s.streak = None;
                    reread(s).ok()
                })
                .and_then(|t| Json::parse(&t).ok())
                .unwrap_or(Json::obj(vec![])),
            Err(_) => Json::obj(vec![]),
        };
        let done = match r {
            Ok(n) => Json::obj(vec![("name", label.as_str().into()), ("finished", n.into())]),
            Err(e) => Json::obj(vec![("name", label.as_str().into()), ("error", e.into())]),
        };
        assisting.store(false, Ordering::SeqCst);
        let _ = app.emit("assistant_done", Json::obj(vec![("habit", done), ("view", j)]).write());
    });
    with(&state, |s| Ok(view(s).write()))
}

/// Make a habit of the copper drawn by hand: a finishing pass whose example is the drawing.
#[tauri::command]
fn hits_habit(name: String, scope: String, said: String, state: State<App>) -> Result<String, String> {
    with(&state, |s| {
        let k = s.streak.as_ref().ok_or("nothing was drawn by hand to make a habit of")?;
        let scope = habits::Scope::parse(&scope).ok_or("the habit holds for the board, the project or all projects")?;
        let (from, to) = (k.from, k.to);
        let c = changes::between(&k.base, &s.board);
        habits::add(&s.path, &name, scope, &said, c.to_json())?;
        habits::set_example(&s.path, &name, from, to, Some(true))?;
        let mut v = view(s);
        v.set("alike", hits_json(s));
        Ok(v.write())
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(App::default())
        .invoke_handler(tauri::generate_handler![
            startup_path,
            startup_script,
            outside_change,
            outside_answer,
            memory,
            habit_switch,
            habit_drop,
            habit_work,
            habit_finish,
            copper_edit,
            hits_answer,
            hits_habit,
            save_png,
            quit,
            workspace_list,
            workspace_place,
            adopt_project,
            branch_new,
            branch_switch,
            branch_delete,
            open_board,
            board_from_schematic,
            make_fab,
            make_proof,
            mark_board,
            release_board,
            set_layers,
            set_vias,
            set_planes,
            place_silk,
            strip_silk,
            lock_lines,
            stitch_lines,
            match_lengths,
            take_after,
            read_model,
            board_view,
            propose_size,
            run_place,
            run_route,
            run_optimize,
            stop_run,
            edit_part,
            undo,
            redo,
            move_part,
            rip_net,
            save_edits,
            restore_point,
            open_in_kicad
        ])
        .setup(|app| {
            let _ = app.get_webview_window("main");
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("PCBCraft could not start");
}
