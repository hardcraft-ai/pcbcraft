// SPDX-License-Identifier: Apache-2.0
//! A board being worked on, for a page that draws it: the app's window, or an editor's tab through
//! `pcbcraft serve`. The page asks for work with commands and watches it happen through events;
//! every finished stage is kept as a restore point, and the KiCad board file is written when the
//! person saves. Boards are worked on in the workspace only: a project from elsewhere is taken in
//! as a copy before it is opened.

use crate::board::Board;
use crate::json::Json;
use crate::place::PlaceParams;
use crate::project::{self, Project};
use crate::route::{LayerRole, RouteParams, Router, RouterKind};
use crate::{changes, drc, habits, kicad, place, scene, workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Where the events of a session go: the page that shows it. An event has a name and its payload,
/// JSON as text.
#[derive(Clone)]
pub struct Events(Sink);

type Sink = Arc<dyn Fn(&str, String) + Send + Sync>;

impl Events {
    pub fn new(f: impl Fn(&str, String) + Send + Sync + 'static) -> Events {
        Events(Arc::new(f))
    }

    pub fn emit(&self, event: &str, payload: String) {
        (self.0)(event, payload);
    }
}

struct Session {
    path: PathBuf,
    board: Board,
    doc: kicad::Doc,
    /// Board outline chosen by the placer, not yet in the file.
    outline: Option<crate::outline::Outline>,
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
    hits: Vec<crate::alike::Found>,
    example: Vec<crate::alike::Spot>,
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
pub struct App {
    session: Arc<Mutex<Option<Session>>>,
    stop: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    /// The assistant is putting spots right in the board file: the copper is its until it is done.
    assisting: Arc<AtomicBool>,
    /// A placement on the GPU that the page drives (gplace_start, gplace_plan, gplace_apply).
    gplace: Arc<Mutex<Option<crate::gplace::job::Job>>>,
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
    let (mut board, doc) = kicad::parse(text)?;
    if let Some(j) = std::fs::read_to_string(path.with_extension("kicad_pro")).ok().and_then(|t| Json::parse(&t).ok()) {
        kicad::rules_from_project(&j, &mut board);
    }
    if let Ok(t) = std::fs::read_to_string(path.with_extension("kicad_dru")) {
        board.apart = crate::classes::read_aparts(&t);
        board.among = crate::classes::read_amongs(&t);
        board.part_apart = crate::classes::read_part_aparts(&t);
    }
    Ok(Session { path, board, doc, outline: None, router: None, dirty: true, history: History::default(), seen: None, streak: None })
}

/// Write the board in memory to its file. What the file held is kept as a restore point first.
fn write_file(s: &mut Session, stage: &str, note: &str) -> Result<(), String> {
    let project = Project::of(&s.path);
    project.keep_before_change()?;
    let opts = kicad::SaveOptions { outline: s.outline.take() };
    // A released board that is changed says from now on that it is a trial of the next revision.
    match crate::release::moved_on(&s.board, &s.doc, &s.path)? {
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
    let mut j = scene::view(&s.board, &s.path, s.dirty);
    // Copper poured round what has moved since is no longer true.
    let stale = if s.dirty { kicad::stale_fills(&s.board, &s.doc) } else { Vec::new() };
    if !stale.is_empty() {
        j.set("pours", scene::pours(&s.board, &stale));
    }
    j.set("can_optimize", s.router.is_some().into());
    // Routed in full: Optimise has copper to pull tight even without a routing of this session.
    j.set("can_tighten", (!s.board.tracks.is_empty() && j.get("metrics").and_then(|m| m.get("unconnected_links")).and_then(|v| v.as_f64()) == Some(0.0)).into());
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

/// The projects of the workspace, each with the branch it is on and its last result.
pub fn workspace_list() -> String {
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
pub fn workspace_place(path: String) -> Result<String, String> {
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
pub fn adopt_project(path: String) -> Result<String, String> {
    workspace::adopt(&PathBuf::from(path), &workspace::AdoptParams::default()).map(|r| r.to_json().write())
}

/// Start a branch from the board as it stands here. What is not saved to the file yet stays in
/// hand and belongs to the new branch from now on.
pub fn branch_new(name: String, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        Project::of(&s.path).branch_new(name.trim())?;
        Ok(view(s).write())
    })
}

/// Go over to another branch: its board comes into the session. Changes not yet in the file are
/// saved to the branch being left first when `save` says so; otherwise the switch is refused.
pub fn branch_switch(name: String, save: bool, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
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

pub fn branch_delete(name: String, state: &App) -> Result<String, String> {
    with(state, |s| {
        Project::of(&s.path).branch_delete(&name)?;
        Ok(view(s).write())
    })
}

pub fn open_board(path: String, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    let s = load(PathBuf::from(path))?;
    let j = view(&s);
    *state.session.lock().map_err(|e| e.to_string())? = Some(s);
    Ok(j.write())
}

/// Board file for a schematic: the one next to it, or a new one made from the schematic.
pub fn board_from_schematic(path: String, layers: usize, accept_erc: Option<bool>) -> Result<String, String> {
    let sch = PathBuf::from(&path);
    let out = sch.with_extension("kicad_pcb");
    if out.exists() {
        return Ok(Json::obj(vec![("board", out.to_string_lossy().to_string().into()), ("made", false.into())]).write());
    }
    // The schematic is checked first. With errors the board is made only when the person says so.
    if !accept_erc.unwrap_or(false) {
        if let Ok(erc) = crate::import::erc(&sch) {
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
    let rep = crate::import::import(&sch, &out, layers)?;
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
pub fn take_after(path: String, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        let old = PathBuf::from(&path);
        let txt = std::fs::read_to_string(&old).map_err(|e| format!("{path}: {e}"))?;
        let rep = crate::template::apply(&mut s.doc, &crate::sexpr::Sx::parse(&txt)?)?;
        crate::template::adopt_rules(&s.path.with_extension("kicad_pro"), &old.with_extension("kicad_pro"), s.board.nets.get(1..).unwrap_or(&[]))?;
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

/// The VRML text of a footprint's 3D model, read from the libraries installed with KiCad or from
/// the project. A VRML file of the same name is drawn as it is; a STEP file is turned into one by
/// KiCad the first time it is asked for, with every other STEP model of the board (`models`).
pub fn read_model(path: String, state: &App) -> Result<String, String> {
    use crate::models::{drawable, locate, prepare, Found};
    let project = with(state, |s| Ok(s.path.parent().map(|p| p.to_path_buf()).unwrap_or_default()))?;
    let file = match drawable(&path, &project) {
        Some(f) => f,
        None => match locate(&path, &project) {
            Found::Solid(s) => {
                let board = with(state, |st| Ok(st.board.clone()))?;
                prepare(&board, &project)?;
                drawable(&path, &project).ok_or(format!("{}: KiCad could not turn it into a drawable model", s.display()))?
            }
            Found::Missing(f) => return Err(format!("{}: no such model file", f.display())),
            Found::Unresolved => return Err(format!("{path}: a variable in the path is not set")),
            Found::Vrml(f) => f,
        },
    };
    std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))
}

/// Change the number of copper layers and write the fab's layer build-up into the board.
pub fn set_layers(layers: usize, stackup: Option<String>, thickness: Option<f64>, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        // Another number of layers: locked copper stays on the layers of the same name, the rest
        // is routed again. The same number and another build-up: the copper stays as it is.
        let same = layers == s.board.layers.len();
        if !same {
            crate::maker::keep_locked(&mut s.board, layers, false)?;
            crate::maker::set_copper_layers(&mut s.doc, layers)?;
        }
        let maker = crate::maker::Maker::load("jlcpcb")?;
        let st = match stackup.as_deref().filter(|n| !n.is_empty()) {
            Some(name) => maker.stackup_named(layers, name, thickness),
            None => maker.stackup(layers),
        };
        if let Some(st) = st {
            crate::maker::set_stackup(&mut s.doc, &st)?;
        }
        s.router = None;
        commit(s, "layers", &format!("{layers} layers"), Json::obj(vec![("layers", layers.into())]), Vec::new())?;
        Ok(view(s).write())
    })
}

/// Say whether the vias are covered by solder mask or open in it. The picture and the names on
/// the silkscreen go by it.
pub fn set_vias(covered: bool, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        s.doc.set_vias_covered(covered)?;
        commit(s, "vias", if covered { "vias covered by solder mask" } else { "vias open in the solder mask" }, Json::Null, Vec::new())?;
        Ok(view(s).write())
    })
}

/// Give inner layers over to planes: ground first, then the supplies by the number of pads on them.
pub fn set_planes(count: usize, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        let inner = s.board.layers.len().saturating_sub(2);
        if inner == 0 {
            return Err("a two layer board has no inner layer for a plane: give it four layers first".into());
        }
        let plan = crate::planes::plan(&s.board, count.min(inner), &[]);
        let rep = crate::planes::apply(&s.board, &mut s.doc, &plan)?;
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
pub fn place_silk(height: f64, min_height: f64, over_vias: bool, pad_gap: f64, leader: f64, matrix: bool, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        let min_height = min_height.max(0.3);
        let mut p = crate::silk::SilkParams { min_height, height: height.max(min_height), over_vias, pad_gap: pad_gap.max(0.0), leader: leader.max(0.0), matrix };
        habits::apply_silk(&mut p, &habits::options(&s.path, "silk"))?;
        let plan = crate::silk::plan(&s.board, &p);
        crate::silk::apply(&s.board, &mut s.doc, &plan)?;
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
pub fn strip_silk(state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        // Through the text, so that what was moved by hand and not saved yet goes along.
        let text = kicad::to_string(&s.board, &s.doc, &kicad::SaveOptions { outline: s.outline });
        let (_, mut doc) = kicad::parse(&text)?;
        let n = crate::silk::strip(&mut doc);
        let new = from_text(s.path.clone(), &doc.root.write())?;
        swap(s, new);
        commit(s, "silk", &format!("silkscreen off: {n} things"), Json::obj(vec![("off", true.into())]), Vec::new())?;
        let mut v = view(s);
        v.set("silk_stripped", n.into());
        Ok(v.write())
    })
}

/// Make the nets of every match as long as its longest, by folding straight runs into meanders.
/// The matches are the ones `pcbcraft classes --apply` wrote into the design rules file.
pub fn match_lengths(amplitude: f64, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        let rules = std::fs::read_to_string(s.path.with_extension("kicad_dru")).unwrap_or_default();
        let matches = crate::classes::read_matches(&rules);
        if matches.is_empty() {
            return Err("no lengths are asked to agree on this board: a net class says which (pcbcraft classes BOARD --apply FILE, see docs/netclasses.md)".into());
        }
        let layers = s.board.layers.len();
        let stack = crate::maker::stack_of(&s.doc).filter(|st| st.copper_layers() == layers).or_else(|| crate::maker::Maker::load("jlcpcb").ok().and_then(|m| m.stackup(layers)));
        let p = crate::tune::TuneParams { amplitude: amplitude.max(0.2), ..Default::default() };
        let mut trial = s.board.clone();
        let done = crate::tune::tune(&mut trial, &matches, stack.as_ref(), &p);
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
pub fn make_fab(state: &App) -> Result<String, String> {
    with(state, |s| {
        // The manufacturing files are made from the file: finishing the board saves it.
        if s.dirty {
            write_file(s, "saved", "saved for the manufacturing files")?;
        }
        let dir = workspace::fab_dir(&s.path);
        let (rev, released, rep, _) = crate::release::fab(&s.path, &dir)?;
        Ok(Json::obj(vec![
            ("dir", dir.to_string_lossy().to_string().into()),
            ("rev", rev.into()),
            ("released", released.into()),
            ("files", Json::Arr(rep.files.iter().map(|f| f.to_string_lossy().to_string().into()).collect())),
            ("bom_lines", rep.bom_lines.into()),
            ("placed", rep.placed.into()),
            ("no_part_number", Json::Arr(rep.no_part_number.iter().map(|r| r.as_str().into()).collect())),
            ("look_at", Json::Arr(rep.zeros.look.iter().map(|(r, w)| format!("{r}: {w}").as_str().into()).collect())),
            ("warnings", Json::Arr(rep.warnings.iter().map(|w| w.as_str().into()).collect())),
        ])
        .write())
    })
}

fn mark_report(rep: &crate::marks::MarkReport) -> Json {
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
pub fn mark_board(name: String, code: String, module: f64, label: String, side: String, again: bool, logo: String, logo_width: f64, state: &App) -> Result<String, String> {
    use crate::marks;
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        let name = if name.trim().is_empty() { marks::name_of(&s.board, &s.path) } else { name.trim().to_string() };
        let rev = if workspace::holds(&s.path) { Project::of(&s.path).working_rev(&s.board.rev) } else { crate::release::standing(&s.board, &s.path).0 };
        let mut p = marks::MarkParams { name: name.clone(), rev: rev.clone(), again, module: Some(module.clamp(0.2, 2.0)), ..Default::default() };
        match code.as_str() {
            "none" => p.no_code = true,
            k => p.code = crate::code2d::Kind::parse(k),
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
            f => p.logo = Some(crate::svgin::logo(std::path::Path::new(f), logo_width.max(1.0))?),
        }
        s.doc.set_identity(&name, &rev, &crate::release::today())?;
        let rep = marks::apply(&s.board, &mut s.doc, &p)?;
        commit(s, "mark", &rep.text, Json::Null, Vec::new())?;
        if rep.names_in_the_way {
            let plan = crate::silk::plan(&s.board, &crate::silk::SilkParams::default());
            crate::silk::apply(&s.board, &mut s.doc, &plan)?;
            commit(s, "silk", "names placed again around the marks", Json::Null, Vec::new())?;
        }
        let mut v = view(s);
        v.set("marked", mark_report(&rep));
        Ok(v.write())
    })
}

/// Release the board as the next revision: the revision is printed on it, the manufacturing
/// files are made from exactly that, and both are committed under a tag of that name.
pub fn release_board(note: String, accept: bool, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        // A release is made from the file: what is here is saved first.
        if s.dirty {
            write_file(s, "saved", "saved for the release")?;
        }
        let r = crate::release::release(&s.path, None, None, crate::release::usual(&s.board), note.trim(), accept, None)?;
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

/// The board as it is here on paper at its true size: a PDF in the fab folder (or in `dir`, for an
/// editor that keeps it out of the person's work), opened in the viewer of the system to be
/// printed from there.
pub fn make_proof(paper: String, dir: Option<String>, state: &App) -> Result<String, String> {
    with(state, |s| {
        let paper = crate::proof::Paper::parse(&paper).ok_or("paper: a4 or a3")?;
        let project = Project::of(&s.path);
        let (mut rev, _) = crate::release::standing(&s.board, &s.path);
        if s.dirty && project.has_rev(&s.board.rev) {
            rev = project.working_rev(&s.board.rev);
        }
        let name = crate::marks::name_of(&s.board, &s.path);
        let into = dir.as_ref().map(std::path::PathBuf::from).unwrap_or_else(|| workspace::fab_dir(&s.path));
        let (file, made) = crate::release::write_proof(&s.board, &name, &rev, paper, &into)?;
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

pub fn board_view(state: &App) -> Result<String, String> {
    with(state, |s| Ok(view(s).write()))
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
    if let Some(v) = num(j, "tie") {
        p.tie_weight = v;
    }
    if let Some(v) = j.get("rotate").and_then(|v| v.as_bool()) {
        p.rotate = v;
    }
    // A side left out or zero is chosen.
    let (w, h) = (num(j, "width").unwrap_or(0.0).max(0.0), num(j, "height").unwrap_or(0.0).max(0.0));
    if w > 0.0 || h > 0.0 {
        p.size = Some((w, h));
    }
    p.fit = j.get("fit").and_then(|v| v.as_bool()).unwrap_or(false);
    p.corner = num(j, "corner").filter(|r| *r >= 0.0);
    p.weak_nets = board.zone_nets();
    p
}

fn route_params(board: &Board, j: &Json) -> RouteParams {
    let mut p = RouteParams::default();
    // The page names the router it was set to; one that names none is an older page: the grid.
    if let Some(r) = j.get("router").and_then(|v| v.as_str()).and_then(RouterKind::parse) {
        p.router = r;
    }
    if let Some(v) = num(j, "grid") {
        p.grid = v.clamp(0.02, 1.0);
    }
    if let Some(v) = num(j, "max_iter") {
        p.max_iter = v as usize;
    }
    p.centre = j.get("centre").and_then(|v| v.as_bool()).unwrap_or(true);
    p.blind = j.get("blind").and_then(|v| v.as_bool()).unwrap_or(false);
    p.vias_spec = j.get("hdi").and_then(|v| v.as_str()).unwrap_or("").to_string();
    p.blind |= !p.vias_spec.is_empty();
    p.in_pad = j.get("in_pad").map(|v| v.as_arr().iter().filter_map(|x| x.as_str()).map(str::to_string).collect()).unwrap_or_default();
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
    if let Some(v) = num(j, "rescue_seconds") {
        p.rescue_seconds = v;
    }
    if let Some(v) = num(j, "max_minutes") {
        p.max_minutes = v;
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
    // The trials of the free router, as the page's fields name them (checked by `route_trials`).
    if p.router == RouterKind::Free {
        p.any_angle = j.get("any_angle").and_then(|v| v.as_bool()).unwrap_or(false);
        let text = |k: &str| j.get(k).and_then(|v| v.as_str()).map(str::trim).unwrap_or("").to_string();
        p.replace = text("replace");
        if !p.replace.is_empty() {
            (p.replace_charge, p.replace_angle) = (text("replace_charge"), text("replace_angle"));
        }
    }
    p
}

/// The trials a request to route names (`replace`, `replace_charge`, `replace_angle`) are texts
/// of numbers: one that is not is told before the run starts, not passed by in silence.
fn route_trials(j: &Json) -> Result<(), String> {
    use crate::gplace::job::trial;
    if let Some(v) = trial(j, "replace", 3, "stages[,candidates[,generations]]")? {
        if !v.split(',').next().is_some_and(|s| s.trim().parse::<usize>().is_ok_and(|n| (2..=64).contains(&n))) {
            return Err(format!("replace: '{v}' is not stages[,candidates[,generations]] with 2 to 64 stages"));
        }
    }
    trial(j, "replace_charge", 4, "strength[,power[,reach mm[,edge]]]")?;
    trial(j, "replace_angle", 2, "degrees per mm[,rounding mm]")?;
    Ok(())
}

/// Board size the placer would pick with these parameters: "the proposal".
pub fn propose_size(params: String, state: &App) -> Result<String, String> {
    let j = Json::parse(&params)?;
    with(state, |s| {
        let mut p = place_params(&s.board, &j);
        habits::apply_place(&mut p, &habits::options(&s.path, "place"))?;
        let (w, h) = place::propose_size(&s.board, &p);
        Ok(Json::obj(vec![("width", w.into()), ("height", h.into())]).write())
    })
}

/// Run a stage on its own thread. Progress and the end of the run reach the page as events.
fn spawn_run(app: Events, state: &App, work: impl FnOnce(&Events, &Arc<Mutex<Option<Session>>>, &AtomicBool) -> Result<(), String> + Send + 'static) -> Result<(), String> {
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
        app.emit("done", payload);
    });
    Ok(())
}

pub fn run_place(params: String, app: Events, state: &App) -> Result<(), String> {
    let j = Json::parse(&params)?;
    spawn_run(app, state, move |app, session, stop| {
        if j.get("sides").and_then(|v| v.as_str()) == Some("front") {
            // KiCad turns the unlocked parts on the back to the front, in the board file itself;
            // the placement that follows is saved as the restore point.
            let mut g = session.lock().map_err(|e| e.to_string())?;
            let s = g.as_mut().ok_or("open a board first")?;
            // KiCad turns the parts in a copy; the copy is read into the session and removed.
            let from = s.path.with_extension("turn-in.kicad_pcb");
            let tmp = s.path.with_extension("turn-out.kicad_pcb");
            kicad::save(&s.board, &s.doc, &from, &kicad::SaveOptions { outline: s.outline })?;
            let turned = crate::fab::parts_to_front(&from, &tmp);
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
        board.drop_copper();
        let rep = place::place(&mut board, &p, &mut |b, st| {
            if st.step % 2 == 0 || st.step == st.steps {
                app.emit("progress", scene::place_event(b, st).write());
            }
            !stop.load(Ordering::SeqCst)
        });
        let mut g = session.lock().map_err(|e| e.to_string())?;
        let s = g.as_mut().ok_or("open a board first")?;
        s.board = board;
        s.router = None;
        s.outline = rep.outline;
        commit(s, "place", j.get("note").and_then(|n| n.as_str()).unwrap_or(""), j.clone(), vec![("seconds", (rep.ms as f64 / 1000.0).into())])
    })
}

// ---- Placing on the GPU -------------------------------------------------------------------------
//
// Two ways: the page drives the GPU itself (WebGPU, in VS Code's tab or a browser) and asks the
// session for the board's tables, each generation's plan and at the end to take the winner; or
// the app drives it natively (wgpu) through `run_gplace`, the driver handed in by the app so that
// the engine needs no GPU library, and the page watches the candidates through events.

/// The board for the GPU: its tables, the run's parameters and starts, what the page draws.
pub fn gplace_start(params: String, state: &App) -> Result<String, String> {
    let j = Json::parse(&params)?;
    let board = with(state, |s| Ok(s.board.clone()))?;
    let (job, ans) = crate::gplace::job::Job::start(&board, &j)?;
    *state.gplace.lock().map_err(|e| e.to_string())? = Some(job);
    Ok(ans.write())
}

/// The next generation from the candidates' figures ({"score": [...]}).
pub fn gplace_plan(params: String, state: &App) -> Result<String, String> {
    let j = Json::parse(&params)?;
    let mut g = state.gplace.lock().map_err(|e| e.to_string())?;
    g.as_mut().ok_or("no placement on the GPU: gplace_start first")?.plan(&j).map(|a| a.write())
}

/// The outline a run drew, with the corner radius the page asked for when it did.
fn cornered(board: &mut Board, outline: Option<crate::outline::Outline>, j: &Json) -> Option<crate::outline::Outline> {
    let want = num(j, "corner").filter(|r| *r >= 0.0);
    outline.map(|o| if want.is_some() { crate::outline::draw(board, o.bb, want, None) } else { o })
}

/// The winner on the board ({"pos", "turn", "fit", "run", "note", "seconds"}), kept as a restore
/// point of the stage place; answers the board's view.
pub fn gplace_apply(params: String, state: &App) -> Result<String, String> {
    let j = Json::parse(&params)?;
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    let g = state.gplace.lock().map_err(|e| e.to_string())?;
    let job = g.as_ref().ok_or("no placement on the GPU: gplace_start first")?;
    with(state, |s| {
        let mut board = s.board.clone();
        board.drop_copper();
        let (legal, outline) = job.apply(&mut board, &j)?;
        let outline = cornered(&mut board, outline, &j);
        s.board = board;
        s.router = None;
        s.outline = outline;
        let mut run = j.get("run").cloned().unwrap_or(Json::obj(vec![]));
        run.set("legalizer", legal.words(&job.pr).into());
        let seconds = j.get("seconds").and_then(|v| v.as_f64()).unwrap_or(0.0);
        commit(s, "place", j.get("note").and_then(|n| n.as_str()).unwrap_or(""), run, vec![("seconds", seconds.into()), ("placer", "gpu".into())])?;
        Ok(view(s).write())
    })
}

/// What `run_gplace` is given to do the GPU's work: the board's tables, the run, the starts, and a
/// look to call now and then with what the page is to draw (false from it stops); it gives the
/// winner's middles and turns.
pub type GpuDriver = Box<dyn FnOnce(&crate::gplace::Problem, &crate::gplace::Run, &[[f32; 2]], &[u32], &mut dyn FnMut(Json) -> bool) -> Result<(Vec<[f32; 2]>, Vec<u32>), String> + Send>;

/// Placing on the GPU natively: event "gplace_start" with what the page draws, "gplace_look"
/// while it runs, and "done" with the board as every run ends.
pub fn run_gplace(params: String, app: Events, state: &App, driver: GpuDriver) -> Result<(), String> {
    let j = Json::parse(&params)?;
    spawn_run(app, state, move |app, session, stop| {
        let board = session.lock().map_err(|e| e.to_string())?.as_ref().ok_or("open a board first")?.board.clone();
        let t0 = Instant::now();
        let (job, mut start) = crate::gplace::job::Job::start(&board, &j)?;
        // The page draws from these; the tables and starts stay here.
        if let Json::Obj(kv) = &mut start {
            kv.retain(|(k, _)| !matches!(k.as_str(), "shader" | "S" | "params" | "pos0" | "turn0"));
        }
        app.emit("gplace_start", start.write());
        let (mut pos, turn) = driver(&job.pr, &job.run, &job.pos0, &job.turn0, &mut |look| {
            app.emit("gplace_look", look.write());
            !stop.load(Ordering::SeqCst)
        })?;
        let mut board = board;
        board.drop_copper();
        let fit = j.get("fit").and_then(|v| v.as_bool()).unwrap_or(true);
        let (legal, outline) = job.apply_candidate(&mut board, &mut pos, &turn, fit)?;
        let outline = cornered(&mut board, outline, &j);
        let mut g = session.lock().map_err(|e| e.to_string())?;
        let s = g.as_mut().ok_or("open a board first")?;
        s.board = board;
        s.router = None;
        s.outline = outline;
        let mut run = Json::obj(vec![("cands", job.run.cands.into()), ("gens", job.run.gens.into()), ("seed", j.get("seed").cloned().unwrap_or(Json::Num(1.0))), ("legalizer", legal.words(&job.pr).into())]);
        // The trials the run was asked with stay in its record.
        for k in ["charge", "angle", "settle"] {
            if let Some(v) = j.get(k).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty()) {
                run.set(k, v.into());
            }
        }
        commit(s, "place", j.get("note").and_then(|n| n.as_str()).unwrap_or(""), run, vec![("seconds", t0.elapsed().as_secs_f64().into()), ("placer", "gpu".into())])
    })
}

/// Show the routing track by track: every net whose copper changes is sent to the page, in
/// batches a screen refresh apart so that the page keeps up at any speed. `flush` sends what is
/// waiting; call it before the whole board is sent, so that nothing old arrives after it.
type Flush = Box<dyn Fn() + Send>;
fn live_tap(app: &Events) -> (crate::route::Tap, Flush) {
    let waiting: Arc<Mutex<(Vec<Json>, Instant)>> = Arc::new(Mutex::new((Vec::new(), Instant::now())));
    let send = |app: &Events, w: &mut (Vec<Json>, Instant)| {
        if !w.0.is_empty() {
            app.emit("live", Json::Arr(std::mem::take(&mut w.0)).write());
        }
        w.1 = Instant::now();
    };
    let (a1, w1) = (app.clone(), waiting.clone());
    let tap: crate::route::Tap = Box::new(move |net, tracks, vias| {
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
pub fn run_route(params: String, app: Events, state: &App) -> Result<(), String> {
    let j = Json::parse(&params)?;
    route_trials(&j)?;
    spawn_run(app, state, move |app, session, stop| {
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
        }
        // The corridors kept with the board are laid first, as on the command line (PCB-434),
        // their copper held while the rest is routed; not for the rest, which keeps the board's
        // copper as it is.
        let kept = if rest || j.get("no_corridors").and_then(|v| v.as_bool()).unwrap_or(false) { Vec::new() } else { crate::corridor::saved(&path_of(session)?).unwrap_or_default() };
        let said = std::cell::RefCell::new(Vec::<String>::new());
        let held = crate::corridor::lay_kept_first(&mut board, &kept, &p, &crate::finish::matched_nets(&path_of(session)?), &|l| said.borrow_mut().push(l));
        if !kept.is_empty() {
            app.emit("said", Json::Arr(said.into_inner().into_iter().map(Json::from).collect()).write());
        }
        if !rest {
            crate::route::clear_for(&mut board, &mut p);
        }
        // What stays: the rest of the board, or the locked copper.
        let kept = (board.tracks.clone(), board.vias.clone());
        let shows_kept = !kept.0.is_empty() || !kept.1.is_empty();
        let t0 = Instant::now();
        let live = j.get("live").and_then(|v| v.as_bool()).unwrap_or(false);
        let (tap, flush) = live_tap(app);
        let mut cb = |r: &Router, st: &crate::route::IterStat| {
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
            app.emit("progress", ev.write());
            !stop.load(Ordering::SeqCst)
        };
        let free = p.router == RouterKind::Free;
        let r = if free {
            // The free router runs as a whole, through the same door as on the command line, and
            // lays its own copper. It has no grid to hold between the stages and tells of no
            // single nets, so there is no tap: the page hears of it through the callback, at
            // the least once, at its end.
            let r = crate::route::route(&mut board, &p, &mut cb);
            crate::link::lay_kept(&mut board, &r.in_pad_kept, &p);
            r
        } else {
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
            let kept = crate::route::lay(&mut board, &p, tracks, vias);
            r.centred = crate::route::centred(&mut board, &p, kept);
            r
        };
        board.release(&held);
        let rounds = r.stats.iter().filter(|s| s.stage == "negotiate").count();
        let escapes = r.fans_used;
        let warnings = Json::Arr(r.warnings.iter().map(|w| w.as_str().into()).collect());
        app.emit("warnings", warnings.write());
        let mut g = session.lock().map_err(|e| e.to_string())?;
        let s = g.as_mut().ok_or("open a board first")?;
        s.board = board;
        // Stage two carries on from a routing of the whole board only, and only from the grid
        // router's: what the free router hands back has no grid to carry on with. Optimise then
        // pulls the copper tight where it lies, as on a board routed elsewhere.
        s.router = if rest || free { None } else { Some(r) };
        commit(
            s,
            "route",
            j.get("note").and_then(|n| n.as_str()).unwrap_or(""),
            j.clone(),
            vec![("seconds", ((t0.elapsed().as_secs_f64() * 10.0).round() / 10.0).into()), ("rounds", rounds.into()), ("escapes", escapes.into())],
        )
    })
}

/// Stage two on its own, continuing from the routing held in memory, and then the copper pulled
/// tight where it lies: detours cut short, corners eased, entries laid along their pads. A board
/// routed in full that was not routed in this session has the second part only.
pub fn run_optimize(params: String, app: Events, state: &App) -> Result<(), String> {
    let j = Json::parse(&params)?;
    spawn_run(app, state, move |app, session, stop| {
        let (mut router, mut board) = {
            let mut g = session.lock().map_err(|e| e.to_string())?;
            let s = g.as_mut().ok_or("open a board first")?;
            (s.router.take(), s.board.clone())
        };
        let before = drc::check(&board);
        if router.is_none() && (before.missing_links() > 0 || board.tracks.is_empty()) {
            return Err("route the board first: optimising works on a board routed in full, or continues from a routing made in this session".into());
        }
        let mut p = route_params(&board, &j);
        habits::apply_route(&mut p, &mut board.clone(), &habits::options(&path_of(session)?, "route"))?;
        let t0 = Instant::now();
        if let Some(r) = router.as_mut() {
            r.set_optimize(p.optimize_passes.max(1), p.opt_dir_penalty, p.opt_via_cost);
            let (tap, flush) = live_tap(app);
            if j.get("live").and_then(|v| v.as_bool()).unwrap_or(false) {
                r.set_tap(Some(tap));
            }
            r.optimize(&mut |r, st| {
                flush();
                app.emit("progress", scene::route_event(r, st).write());
                !stop.load(Ordering::SeqCst)
            });
            r.set_tap(None);
            let (tracks, vias) = r.emit();
            // The routing held in memory started afresh: the locked copper stays beside it.
            board.drop_copper();
            let kept = board.tracks.len();
            board.tracks.extend(tracks);
            board.vias.extend(vias);
            r.centred = crate::route::centred(&mut board, &p, kept);
        }
        // Pulled tight, unless that would leave the board checking worse than it did.
        let mut note = String::new();
        let mut extra: Vec<(&str, Json)> = Vec::new();
        if j.get("tighten").and_then(|v| v.as_bool()).unwrap_or(true) && !stop.load(Ordering::SeqCst) {
            let was = drc::check(&board);
            let mut tight = board.clone();
            let rep = crate::tighten::tighten(&mut tight, &[]);
            let now = drc::check(&tight);
            let errs = |r: &drc::Report| r.faults();
            if rep.nets > 0 && errs(&now) <= errs(&was) && now.missing_links() <= was.missing_links() {
                board = tight;
                note = format!("pulled tight: {} detour(s) cut, {} corner(s) eased, {} entr(ies) laid along their pads, {} piece(s) taken away", rep.cuts, rep.corners, rep.entries, rep.doubles + rep.twins);
                extra.extend([("cuts", rep.cuts.into()), ("eased", rep.corners.into()), ("entries_laid", rep.entries.into()), ("taken_away", (rep.doubles + rep.twins).into())]);
            }
        }
        extra.push(("seconds", ((t0.elapsed().as_secs_f64() * 10.0).round() / 10.0).into()));
        let mut g = session.lock().map_err(|e| e.to_string())?;
        let s = g.as_mut().ok_or("open a board first")?;
        s.board = board;
        s.router = router;
        commit(s, "optimize", &note, j.clone(), extra)
    })
}

pub fn stop_run(state: &App) {
    state.stop.store(true, Ordering::SeqCst);
}

/// A part moved, turned or locked by hand. Kept in memory until `save_edits`.
pub fn edit_part(index: usize, x: f64, y: f64, rot: f64, locked: bool, state: &App) -> Result<(), String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        if let Some(net) = s.board.held().get(index).copied().flatten() {
            let part = &s.board.parts[index];
            if !locked || part.pos.x != x || part.pos.y != y || part.rot != rot {
                return Err(format!("{} is held by the locked copper of {}: unlock that first", part.refdes, s.board.net_name(net)));
            }
        }
        let part = s.board.parts.get_mut(index).ok_or("no such part")?;
        let moved = part.pos.x != x || part.pos.y != y || part.rot != rot;
        part.pos = crate::geom::Pt::new(x, y);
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
fn step(state: &App, back: bool) -> Result<String, String> {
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

pub fn undo(state: &App) -> Result<String, String> {
    step(state, true)
}

pub fn redo(state: &App) -> Result<String, String> {
    step(state, false)
}

/// A part moved by hand on a routed board: it takes its tracks along. The tracks that went to it
/// are taken up and its nets routed again around everything that stays. Refused, with the board
/// as it was, when the part would lie on something.
pub fn move_part(index: usize, x: f64, y: f64, rot: f64, params: String, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    let j = Json::parse(&params)?;
    with(state, |s| {
        let mut p = route_params(&s.board, &j);
        habits::apply_route(&mut p, &mut s.board.clone(), &habits::options(&s.path, "route"))?;
        let name = s.board.parts.get(index).map(|q| q.refdes.clone()).ok_or("no such part")?;
        s.router = None;
        let rep = crate::rework::move_part(&mut s.board, index, crate::geom::Pt::new(x, y), rot, &p, &mut |_, _| true)?;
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
pub fn rip_net(net: usize, x: f64, y: f64, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        let name = s.board.net_name(net).to_string();
        let (tracks, vias) = crate::rework::rip_at(&mut s.board, net, crate::geom::Pt::new(x, y));
        if tracks + vias == 0 {
            return Err(format!("{name} has no copper there"));
        }
        s.router = None;
        commit(s, "rip", &format!("{name} taken up"), Json::Null, Vec::new())?;
        let mut v = view(s);
        v.set("ripped", Json::obj(vec![("name", name.as_str().into()), ("tracks", tracks.into()), ("vias", vias.into())]));
        Ok(v.write())
    })
}

pub fn save_edits(note: String, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        write_file(s, "saved", &note)?;
        Ok(view(s).write())
    })
}

pub fn restore_point(id: usize, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        // Into the session, not onto the file: the person saves when it is the one they want.
        let text = Project::of(&s.path).point_text(id)?;
        let new = from_text(s.path.clone(), &text)?;
        swap(s, new);
        advance(s, &format!("restore point #{id}"));
        Ok(view(s).write())
    })
}

/// Back to the board as it was taken into the workspace, with no restore points. The file is
/// written and the board read again.
pub fn start_over(state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        Project::of(&s.path).start_over()?;
        let new = load(s.path.clone())?;
        *s = new;
        Ok(view(s).write())
    })
}

/// What a reset of the open board's branch would do (fetched now): as JSON, with a line to show.
pub fn reset_plan(state: &App) -> Result<String, String> {
    let g = state.session.lock().map_err(|e| e.to_string())?;
    let s = g.as_ref().ok_or("open a board first")?;
    let plan = Project::of(&s.path).reset_plan()?;
    let mut j = plan.to_json();
    j.set("line", plan.describe().into());
    Ok(j.write())
}

/// The open board's branch brought in line with its remote, the history kept in a bundle; the
/// board read again.
pub fn reset_project(state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
        Project::of(&s.path).reset()?;
        let new = load(s.path.clone())?;
        *s = new;
        Ok(view(s).write())
    })
}

/// Take the open board's project out of the workspace, into the waste basket.
pub fn remove_project(state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    let mut g = state.session.lock().map_err(|e| e.to_string())?;
    let s = g.as_ref().ok_or("open a board first")?;
    let dir = workspace::project_root(&s.path).ok_or("the board is in no project of the workspace")?;
    let to = workspace::remove_project(&dir)?;
    *g = None;
    Ok(to.to_string_lossy().to_string())
}

/// Open the board in KiCad for a closer look or hand work.
pub fn open_in_kicad(state: &App) -> Result<(), String> {
    with(state, |s| {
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
pub fn memory(state: &App) -> String {
    use crate::memory;
    let kept = state.session.try_lock().ok().and_then(|g| g.as_ref().and_then(|s| s.router.as_ref().map(|r| r.bytes() as f64)));
    let n = |v: Option<u64>| v.map(|v| Json::from(v as f64)).unwrap_or(Json::Null);
    Json::obj(vec![("now", n(memory::now())), ("peak", n(memory::peak())), ("installed", n(memory::installed())), ("kept", kept.map(Json::from).unwrap_or(Json::Null))]).write()
}

/// Whether the board file was written by somebody else since it was last read or written here,
/// and what they changed. While KiCad has the board open nothing is asked: it may write again.
pub fn outside_change(state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Ok("null".into());
    }
    with(state, |s| {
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
pub fn outside_answer(answer: String, lock: bool, name: String, scope: String, said: String, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| {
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

pub fn habit_switch(name: String, on: bool, state: &App) -> Result<String, String> {
    with(state, |s| {
        habits::switch(&s.path, &name, on)?;
        Ok(view(s).write())
    })
}

pub fn habit_drop(name: String, state: &App) -> Result<String, String> {
    with(state, |s| {
        habits::drop(&s.path, &name)?;
        Ok(view(s).write())
    })
}

/// Hand a habit to the person's assistant to be worked out. What the assistant says comes as
/// "assistant" events, and "assistant_done" when it is through, with the board's view or the
/// reason it failed.
pub fn habit_work(name: String, app: Events, state: &App) -> Result<(), String> {
    let path = path_of(&state.session)?;
    let session = state.session.clone();
    std::thread::spawn(move || {
        let r = habits::work(&path, &name, &mut |line| {
            app.emit("assistant", Json::obj(vec![("name", name.as_str().into()), ("line", line.into())]).write());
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
        app.emit("assistant_done", Json::obj(vec![("habit", done), ("view", j)]).write());
    });
    Ok(())
}

/// A finishing pass with a habit: the person's assistant puts right, one by one, the spots of the
/// board that look like the one the habit was learned from. It writes the board file, so a board
/// with changes not yet saved is not handed over.
pub fn habit_finish(name: String, app: Events, state: &App) -> Result<(), String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    with(state, |s| if s.dirty { Err("save the board first: the finishing pass works on the file".to_string()) } else { Ok(()) })?;
    if state.assisting.swap(true, Ordering::SeqCst) {
        return Err("the assistant is at work already".into());
    }
    let path = path_of(&state.session)?;
    let session = state.session.clone();
    let assisting = state.assisting.clone();
    std::thread::spawn(move || {
        let r = habits::finish(&path, &name, 20, &mut |line| {
            app.emit("assistant", Json::obj(vec![("name", name.as_str().into()), ("line", line.into())]).write());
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
        app.emit("assistant_done", Json::obj(vec![("habit", done), ("view", j)]).write());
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

/// A corridor as the page asks for it (PCB-435): `{"nets": ["D0", "U1.12", …] (as --link names
/// them), "path": [[x, y], …], "width": mm, "on": ["F.Cu", …], "change_at": [x, y], "track": mm,
/// "gap": mm, "name": "…"}`, all but the nets and the path optional. The linking asked, the
/// corridor, its name, and the words of the route command that lays it, kept with the name.
type CorridorAsk = (crate::link::Ask, crate::corridor::Spec, Option<String>, Vec<String>);

fn corridor_of(board: &Board, j: &Json) -> Result<CorridorAsk, String> {
    use crate::{corridor, link};
    let strs = |k: &str| -> Vec<String> { j.get(k).map(|v| v.as_arr()).unwrap_or(&[]).iter().filter_map(|x| x.as_str().map(|s| s.trim().to_string())).filter(|x| !x.is_empty()).collect() };
    let pt = |p: &Json| -> Option<crate::geom::Pt> { Some(crate::geom::Pt::new(p.as_arr().first()?.as_f64()?, p.as_arr().get(1)?.as_f64()?)) };
    let names = strs("nets");
    if names.is_empty() {
        return Err("the corridor names no nets".into());
    }
    let path: Vec<crate::geom::Pt> = j.get("path").map(|v| v.as_arr()).unwrap_or(&[]).iter().filter_map(pt).collect();
    if path.len() < 2 {
        return Err("a corridor is a path of two points or more".into());
    }
    let on_names = strs("on");
    let (width, track, gap) = (num(j, "width").filter(|w| *w > 0.0), num(j, "track").filter(|w| *w > 0.0), num(j, "gap").filter(|w| *w > 0.0));
    let change_at = j.get("change_at").and_then(pt);
    let on_text = on_names.join(",");
    let ask = link::Ask { nets: link::nets_named(board, &names)?, fence: link::fence(board, &[], (!on_text.is_empty()).then_some(on_text.as_str()))?, width: track, gap, ..Default::default() };
    let spec = corridor::Spec::from_parts(board, path.clone(), width, &on_names, change_at)?;
    let name = j.get("name").and_then(|v| v.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    // The words `route BOARD …` takes for it, as a corridor kept by name keeps them.
    let mm = |v: f64| format!("{}", (v * 1e4).round() / 1e4);
    let mut words = vec!["--link".to_string(), names.join(","), "--corridor".into(), path.iter().map(|p| format!("{},{}", mm(p.x), mm(p.y))).collect::<Vec<_>>().join(",")];
    for (k, v) in [("--corridor-width", width), ("--width", track), ("--gap", gap)] {
        if let Some(v) = v {
            words.extend([k.to_string(), mm(v)]);
        }
    }
    if !on_text.is_empty() {
        words.extend(["--on".to_string(), on_text]);
    }
    if let Some(c) = change_at {
        words.extend(["--change-at".to_string(), format!("{},{}", mm(c.x), mm(c.y))]);
    }
    Ok((ask, spec, name, words))
}

/// A corridor being drawn, seen before anything is routed (PCB-435): the lanes and vias the
/// bundle would be laid as, the corridor's width, and what the route command would say of it;
/// where it cannot be laid, why (`error`), with what was said up to then. The board is not
/// changed.
pub fn corridor_preview(params: String, state: &App) -> Result<String, String> {
    let j = Json::parse(&params).map_err(|e| format!("the corridor: {e}"))?;
    with(state, |s| {
        let (mut ask, spec, _, words) = corridor_of(&s.board, &j)?;
        let mut lines: Vec<Json> = Vec::new();
        let laid = crate::corridor::prepare(&s.board, &mut ask, &spec, &mut |l| lines.push(l.into()));
        let mut out = Json::obj(vec![("lines", Json::Arr(lines)), ("route", words.join(" ").into())]);
        match laid {
            Ok(p) => {
                let (t, v) = scene::copper(&ask.lanes, &ask.vias);
                out.set("lanes", t);
                out.set("vias", v);
                out.set("width", p.width.into());
            }
            Err(e) => out.set("error", e.into()),
        }
        Ok(out.write())
    })
}

/// A corridor drawn in the app, laid and routed (PCB-435): the bundle along it as
/// `route --link … --corridor …` lays it, its ends and the parts on the way joined by the router,
/// tidied up inside the corridor with the lanes held, and kept as a restore point; with a name
/// the corridor is kept with the project too, so that a whole routing lays it again first.
pub fn corridor_route(params: String, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    let j = Json::parse(&params).map_err(|e| format!("the corridor: {e}"))?;
    with(state, |s| {
        let (mut ask, spec, name, words) = corridor_of(&s.board, &j)?;
        let lines = std::cell::RefCell::new(Vec::<String>::new());
        let laid = crate::corridor::prepare(&s.board, &mut ask, &spec, &mut |l| lines.borrow_mut().push(l))?;
        let p = route_params(&s.board, &j);
        let start = s.board.clone();
        let mut b = s.board.clone();
        let done = crate::link::run(&mut b, &ask, &p, &|l| lines.borrow_mut().push(l));
        // As route --link: a bundle that joins nothing more is not kept, and what is kept is
        // tidied up the same way (crate::finish::finish_run).
        if let Some(why) = crate::link::not_worth_keeping(&start, &done, &ask) {
            return Err(why.trim_start_matches("link       ").to_string());
        }
        let before = crate::finish::without(&start, &done.taken_up);
        let f = crate::finish::Finish { own_size: ask.width.is_some() || ask.gap.is_some(), matched: crate::finish::matched_nets(&s.path), ..Default::default() };
        crate::finish::finish_run(&mut b, &before, &done, &ask, &laid.walls, &p, &f, &|l| lines.borrow_mut().push(l));
        if let Some(l) = crate::link::torn_line(&start, &b) {
            lines.borrow_mut().push(l);
        }
        let open: usize = drc::check(&b).unconnected.iter().filter(|u| ask.nets.contains(&u.0) && !ask.away.iter().any(|a| a.0 == u.0)).map(|u| u.1).sum();
        s.board = b;
        s.router = None;
        let names: Vec<&str> = ask.nets.iter().map(|&n| s.board.net_name(n)).collect();
        let note = format!("corridor{} {}", name.as_ref().map(|n| format!(" {n}")).unwrap_or_default(), names.join(" "));
        commit(s, "route", &note, Json::obj(vec![("corridor", words.join(" ").into())]), Vec::new())?;
        if let Some(n) = &name {
            crate::corridor::keep(&s.path, crate::corridor::Saved::new(n.clone(), words.clone()))?;
        }
        let mut v = view(s);
        v.set("said", Json::Arr(lines.into_inner().into_iter().map(Json::from).collect()));
        v.set("corridor_open", open.into());
        Ok(v.write())
    })
}

/// Copper drawn or taken up by hand: `edit` is `{"drop": ["t12", "v3"], "tracks": [[layer,
/// width, net, [[x, y], …]]], "vias": [[x, y, net]], "note": "…"}`. A change that brings a fault
/// is refused; taking copper up may leave links open, drawing may close them. Every change is a
/// step back and a restore point. When the copper is whole again (no more links open than when
/// the drawing began), the spots of the board that look like what was done are found.
pub fn copper_edit(edit: String, state: &App) -> Result<String, String> {
    use crate::copper::{self, Edit};
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    if state.assisting.load(Ordering::SeqCst) {
        return Err("the assistant is putting spots right: wait until it is done".into());
    }
    let j = Json::parse(&edit).map_err(|e| format!("the edit: {e}"))?;
    with(state, |s| {
        let mut e = Edit::default();
        for d in j.get("drop").map(|d| d.as_arr()).unwrap_or(&[]) {
            copper::parse_ids(&s.board, d.as_str().unwrap_or(""), &mut e)?;
        }
        let pt = |p: &Json| -> Option<crate::geom::Pt> { Some(crate::geom::Pt::new(p.as_arr().first()?.as_f64()?, p.as_arr().get(1)?.as_f64()?)) };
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
                let spots = crate::alike::spots_of(&k.base, &s.board);
                let ex = crate::alike::Example { before: k.base.clone(), after: s.board.clone(), points: (k.from, to), spots };
                let no = crate::alike::refused(&s.path, k.from, to);
                k.hits = crate::alike::find(&s.board, &ex, 0.6, 20).into_iter().filter(|f| !no.iter().any(|(n, p)| n == s.board.net_name(f.spot.net) && p.dist(f.spot.at) < 0.05)).collect();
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
pub fn hits_answer(answer: String, which: Vec<usize>, said: String, app: Events, state: &App) -> Result<String, String> {
    if state.busy.load(Ordering::SeqCst) {
        return Err("a run is in progress".into());
    }
    if state.assisting.load(Ordering::SeqCst) && answer == "yes" {
        return Err("the assistant is at work already".into());
    }
    let (path, ex, picked) = with(state, |s| {
        let k = s.streak.as_ref().ok_or("nothing was drawn by hand to compare with")?;
        let picked: Vec<crate::alike::Found> = which.iter().filter_map(|&i| k.hits.get(i).cloned()).collect();
        if picked.is_empty() {
            return Err("none of those spots is offered".into());
        }
        let ex = crate::alike::Example { before: k.base.clone(), after: s.board.clone(), points: (k.from, k.to), spots: k.example.clone() };
        Ok((s.path.clone(), ex, picked))
    })?;
    let yes = answer == "yes";
    for f in &picked {
        crate::alike::record(&path, &ex, f, yes, &said)?;
    }
    if !yes {
        return with(state, |s| {
            if let Some(k) = s.streak.as_mut() {
                k.hits.retain(|h| !picked.iter().any(|p| p.spot.net == h.spot.net && p.spot.at.dist(h.spot.at) < 0.05));
            }
            let mut v = view(s);
            v.set("alike", hits_json(s));
            Ok(v.write())
        });
    }
    // The assistant works on the file: it is written first, as the person would save it.
    with(state, |s| {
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
            app.emit("assistant", Json::obj(vec![("name", label.as_str().into()), ("line", line.into())]).write());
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
        app.emit("assistant_done", Json::obj(vec![("habit", done), ("view", j)]).write());
    });
    with(state, |s| Ok(view(s).write()))
}

/// Make a habit of the copper drawn by hand: a finishing pass whose example is the drawing.
pub fn hits_habit(name: String, scope: String, said: String, state: &App) -> Result<String, String> {
    with(state, |s| {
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

/// An argument of a command, by its name as written here or as the page writes it (minHeight for
/// min_height).
struct Args<'a>(&'a Json);

impl Args<'_> {
    fn get(&self, name: &str) -> Option<&Json> {
        let camel: String = name.split('_').enumerate().map(|(i, w)| if i == 0 { w.to_string() } else { w[..1].to_uppercase() + &w[1..] }).collect();
        self.0.get(name).or_else(|| self.0.get(&camel)).filter(|v| !matches!(v, Json::Null))
    }
    fn text(&self, name: &str) -> Result<String, String> {
        self.get(name).and_then(|v| v.as_str()).map(String::from).ok_or_else(|| format!("{name}: text wanted"))
    }
    fn num(&self, name: &str) -> Result<f64, String> {
        self.get(name).and_then(|v| v.as_f64()).ok_or_else(|| format!("{name}: a number wanted"))
    }
    fn count(&self, name: &str) -> Result<usize, String> {
        self.num(name).map(|v| v as usize)
    }
    fn yes(&self, name: &str) -> Result<bool, String> {
        self.get(name).and_then(|v| v.as_bool()).ok_or_else(|| format!("{name}: true or false wanted"))
    }
}

/// A command of the page by its name, with its arguments as the page sends them. The answer is
/// what the app's window would get: most often the board's view as JSON text.
pub fn call(state: &App, events: &Events, cmd: &str, args: &Json) -> Result<Json, String> {
    let a = Args(args);
    let text = |r: Result<String, String>| r.map(Json::from);
    let none = |r: Result<(), String>| r.map(|_| Json::Null);
    match cmd {
        "workspace_list" => Ok(workspace_list().into()),
        "workspace_place" => text(workspace_place(a.text("path")?)),
        "adopt_project" => text(adopt_project(a.text("path")?)),
        "branch_new" => text(branch_new(a.text("name")?, state)),
        "branch_switch" => text(branch_switch(a.text("name")?, a.yes("save")?, state)),
        "branch_delete" => text(branch_delete(a.text("name")?, state)),
        "open_board" => text(open_board(a.text("path")?, state)),
        "board_from_schematic" => text(board_from_schematic(a.text("path")?, a.count("layers")?, a.yes("accept_erc").ok())),
        "take_after" => text(take_after(a.text("path")?, state)),
        "read_model" => text(read_model(a.text("path")?, state)),
        "set_layers" => text(set_layers(a.count("layers")?, a.text("stackup").ok(), a.num("thickness").ok(), state)),
        "set_vias" => text(set_vias(a.yes("covered")?, state)),
        "set_planes" => text(set_planes(a.count("count")?, state)),
        "place_silk" => text(place_silk(a.num("height")?, a.num("min_height")?, a.yes("over_vias")?, a.num("pad_gap")?, a.num("leader")?, a.yes("matrix")?, state)),
        "strip_silk" => text(strip_silk(state)),
        "match_lengths" => text(match_lengths(a.num("amplitude")?, state)),
        "make_fab" => text(make_fab(state)),
        "mark_board" => text(mark_board(a.text("name")?, a.text("code")?, a.num("module")?, a.text("label")?, a.text("side")?, a.yes("again")?, a.text("logo")?, a.num("logo_width")?, state)),
        "release_board" => text(release_board(a.text("note")?, a.yes("accept")?, state)),
        "make_proof" => text(make_proof(a.text("paper")?, a.text("dir").ok(), state)),
        "board_view" => text(board_view(state)),
        "propose_size" => text(propose_size(a.text("params")?, state)),
        "run_place" => none(run_place(a.text("params")?, events.clone(), state)),
        "gplace_start" => text(gplace_start(a.text("params")?, state)),
        "gplace_plan" => text(gplace_plan(a.text("params")?, state)),
        "gplace_apply" => text(gplace_apply(a.text("params")?, state)),
        "run_route" => none(run_route(a.text("params")?, events.clone(), state)),
        "run_optimize" => none(run_optimize(a.text("params")?, events.clone(), state)),
        "stop_run" => {
            stop_run(state);
            Ok(Json::Null)
        }
        "edit_part" => none(edit_part(a.count("index")?, a.num("x")?, a.num("y")?, a.num("rot")?, a.yes("locked")?, state)),
        "undo" => text(undo(state)),
        "redo" => text(redo(state)),
        "move_part" => text(move_part(a.count("index")?, a.num("x")?, a.num("y")?, a.num("rot")?, a.text("params")?, state)),
        "rip_net" => text(rip_net(a.count("net")?, a.num("x")?, a.num("y")?, state)),
        "save_edits" => text(save_edits(a.text("note")?, state)),
        "restore_point" => text(restore_point(a.count("id")?, state)),
        "start_over" => text(start_over(state)),
        "reset_plan" => text(reset_plan(state)),
        "reset_project" => text(reset_project(state)),
        "remove_project" => text(remove_project(state)),
        "open_in_kicad" => none(open_in_kicad(state)),
        "memory" => Ok(memory(state).into()),
        "outside_change" => text(outside_change(state)),
        "outside_answer" => text(outside_answer(a.text("answer")?, a.yes("lock")?, a.text("name")?, a.text("scope")?, a.text("said")?, state)),
        "habit_switch" => text(habit_switch(a.text("name")?, a.yes("on")?, state)),
        "habit_drop" => text(habit_drop(a.text("name")?, state)),
        "habit_work" => none(habit_work(a.text("name")?, events.clone(), state)),
        "habit_finish" => none(habit_finish(a.text("name")?, events.clone(), state)),
        "copper_edit" => text(copper_edit(a.text("edit")?, state)),
        "hits_answer" => {
            let which = a.get("which").map(|w| w.as_arr().iter().filter_map(|v| v.as_f64()).map(|v| v as usize).collect()).unwrap_or_default();
            text(hits_answer(a.text("answer")?, which, a.text("said")?, events.clone(), state))
        }
        "hits_habit" => text(hits_habit(a.text("name")?, a.text("scope")?, a.text("said")?, state)),
        other => Err(format!("no such command: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The trials a request to route names (the app's fields) reach the free router's parameters
    /// and no other router's; a text that is no numbers, or fewer than two stages, is refused.
    #[test]
    fn trials_of_a_request_to_route() {
        let text = crate::synth::board(&crate::synth::SynthParams { parts: 6, seed: 1, ..Default::default() });
        let (board, _) = crate::kicad::parse(&text).unwrap();
        let ask = |t: &str| Json::parse(t).unwrap();
        let j = ask(r#"{"router":"fluva","any_angle":true,"replace":"3","replace_charge":"3,1,30","replace_angle":"5"}"#);
        assert!(route_trials(&j).is_ok());
        let p = route_params(&board, &j);
        assert!(p.any_angle && p.replace == "3" && p.replace_charge == "3,1,30" && p.replace_angle == "5");
        let p = route_params(&board, &ask(r#"{"router":"vinka","any_angle":true,"replace":"3"}"#));
        assert!(!p.any_angle && p.replace.is_empty());
        // How an asking places is said with the stages only.
        let p = route_params(&board, &ask(r#"{"router":"fluva","replace_charge":"3,1,30"}"#));
        assert!(p.replace.is_empty() && p.replace_charge.is_empty());
        for bad in [r#"{"replace":"1"}"#, r#"{"replace":"3,x"}"#, r#"{"replace":"3","replace_charge":"-1"}"#, r#"{"replace":"3","replace_angle":"5,1,2"}"#] {
            assert!(route_trials(&ask(bad)).is_err(), "{bad}");
        }
    }
}
