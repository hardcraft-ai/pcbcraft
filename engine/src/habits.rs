// SPDX-License-Identifier: Apache-2.0
//! Habits: the way a person wants things done, learned from what they changed by hand.
//!
//! A habit has a name, says where it holds (this board, every board of the project, every
//! project of the workspace), and can be switched off and on again, so that a run with it and a
//! run without it can be compared. It keeps what the person did as it was shown (`changes`) and
//! what they said about it. What it makes PCBCraft do is options of the stages (`place`,
//! `route`, `silk`), the same ones the command line takes: with the habit on, the stage runs as
//! if they had been given.
//!
//! Getting from "this is what I changed" to "this is how such things are to be done" is a
//! judgement, made by a person or by their AI (`brief` is what that one is told). A habit that
//! nobody has worked out yet does nothing, and says so. One that no option can serve says what
//! the engine lacks (`needs`): that is a wish for development, kept where it will be seen.

use crate::board::Board;
use crate::json::Json;
use crate::place::PlaceParams;
use crate::project::Project;
use crate::route::{LayerRole, RouteParams};
use crate::silk::SilkParams;
use crate::workspace;
use std::path::{Path, PathBuf};

pub const FILE: &str = "habits.json";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scope {
    /// This board only.
    Board,
    /// Every board in the project's folder.
    Project,
    /// Every project of the workspace.
    All,
}

impl Scope {
    pub fn parse(s: &str) -> Option<Scope> {
        match s {
            "board" => Some(Scope::Board),
            "project" => Some(Scope::Project),
            "all" | "workspace" => Some(Scope::All),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Scope::Board => "board",
            Scope::Project => "project",
            Scope::All => "all",
        }
    }
    pub fn words(self) -> &'static str {
        match self {
            Scope::Board => "this board only",
            Scope::Project => "every board of this project",
            Scope::All => "every project of the workspace",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Habit {
    pub name: String,
    pub scope: Scope,
    pub on: bool,
    /// The board it was learned on: the file's name.
    pub board: String,
    pub made: String,
    /// What the person said they meant.
    pub said: String,
    /// What they changed, as `changes` saw it.
    pub changes: Json,
    /// Options per stage, as the command line takes them: ("route", ["--via-cost", "12"]).
    pub options: Vec<(String, Vec<String>)>,
    /// What it makes PCBCraft do, in a sentence, and why that follows from what was shown.
    pub does: String,
    pub why: String,
    /// What the engine cannot do yet that this habit would need.
    pub needs: String,
}

impl Habit {
    /// Nobody has said yet what it is to do.
    pub fn open(&self) -> bool {
        self.options.iter().all(|o| o.1.is_empty()) && self.does.is_empty() && self.needs.is_empty()
    }

    /// Its options on one line: "route --via-cost 12; silk --height 1.2".
    pub fn options_text(&self) -> String {
        self.options.iter().filter(|o| !o.1.is_empty()).map(|(s, o)| format!("{s} {}", o.join(" "))).collect::<Vec<_>>().join("; ")
    }

    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("name", self.name.as_str().into()),
            ("scope", self.scope.name().into()),
            ("on", self.on.into()),
            ("board", self.board.as_str().into()),
            ("made", self.made.as_str().into()),
            ("said", self.said.as_str().into()),
            ("options", Json::Obj(self.options.iter().map(|(s, o)| (s.clone(), Json::Arr(o.iter().map(|x| x.as_str().into()).collect()))).collect())),
            ("does", self.does.as_str().into()),
            ("why", self.why.as_str().into()),
            ("needs", self.needs.as_str().into()),
            ("changes", self.changes.clone()),
        ])
    }

    fn from_json(j: &Json) -> Option<Habit> {
        let text = |k: &str| j.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        Some(Habit {
            name: j.get("name")?.as_str()?.to_string(),
            scope: Scope::parse(j.get("scope")?.as_str()?)?,
            on: j.get("on").map(|v| v.as_bool() != Some(false)).unwrap_or(true),
            board: text("board"),
            made: text("made"),
            said: text("said"),
            changes: j.get("changes").cloned().unwrap_or(Json::Null),
            options: read_options(j.get("options")).ok()?,
            does: text("does"),
            why: text("why"),
            needs: text("needs"),
        })
    }
}

/// The options a habit may set, per stage, with whether each takes a value and what it does.
/// An option: its name, whether it takes a value, and what it does.
pub type Opt = (&'static str, bool, &'static str);
/// Options as they are asked for: the name, and the value where there is one.
pub type Asked = Vec<(String, Option<String>)>;

pub const OPTIONS: &[(&str, &[Opt])] = &[
    (
        "place",
        &[
            ("spacing", true, "least distance between parts, mm (default 0.5)"),
            ("utilization", true, "how much of the board the parts may fill, 0–1, when the size is chosen (default 0.3)"),
            ("aspect", true, "width to height of a board whose size is chosen (default 1.4)"),
            ("group", true, "how strongly parts of one schematic sheet are kept together (default 0.5, 0 off)"),
            ("align", true, "how strongly parts are lined up with their neighbours (default 2.5, 0 off)"),
            ("shy", true, "how strongly component classes that wish apart are kept apart (default 1)"),
            ("effort", true, "how long the placer searches, 1 is usual, 3 three times that"),
            ("no-rotate", false, "parts keep the rotation they have"),
        ],
    ),
    (
        "route",
        &[
            ("width", true, "track width of the default class, mm, in place of the project's"),
            ("clearance", true, "clearance of the default class, mm, in place of the project's"),
            ("via", true, "via of the default class as DIA/DRILL, mm"),
            ("via-cost", true, "what a via costs in the first stage, in mm of track (default 2): higher gives fewer vias and longer tracks"),
            ("turn-cost", true, "what a corner costs, in mm of track (default 0.05): higher gives straighter tracks"),
            ("dir-penalty", true, "how much a track against its layer's direction costs (default 1): higher keeps layers tidier, lower gives shorter tracks"),
            ("layers", true, "the direction of every copper layer, comma separated: h, v, 45, 135, x, any, plane"),
            ("shy", true, "how strongly net classes that wish apart are kept apart (default 1)"),
            ("passes", true, "rounds of stage two, the tidying (default 3; 0 leaves the tracks as stage one laid them)"),
            ("no-centre", false, "tracks are not slid to the middle of the gaps they pass through"),
            ("fanout-pitch", true, "pins closer than this get a short escape track first, mm"),
            ("no-planes", false, "nets of planes and pours are routed as tracks like any other"),
            ("grid", true, "the routing grid, mm (default 0.1)"),
        ],
    ),
    (
        "silk",
        &[
            ("height", true, "height of the parts' names where there is room, mm (default 1.0)"),
            ("min-height", true, "no name is printed smaller than this, mm (default 0.8)"),
            ("pad-gap", true, "ink keeps this far from pads, mm (default 0.15)"),
            ("leader", true, "a name without room beside its part may stand this far off, joined by a line, mm (default 5; 0 none)"),
            ("no-vias", false, "no ink over vias, covered or not"),
            ("no-table", false, "no tables of names beside crowded spots"),
        ],
    ),
];

fn known(stage: &str) -> Option<&'static [Opt]> {
    OPTIONS.iter().find(|s| s.0 == stage).map(|s| s.1)
}

/// Options as pairs of name and value, checked against what the stage takes.
pub fn pairs(stage: &str, opts: &[String]) -> Result<Vec<(String, Option<String>)>, String> {
    let known = known(stage).ok_or_else(|| format!("a habit can set options of {}, not of '{stage}'", OPTIONS.iter().map(|s| s.0).collect::<Vec<_>>().join(", ")))?;
    let mut out = Vec::new();
    let mut i = 0;
    while i < opts.len() {
        let name = opts[i].strip_prefix("--").ok_or_else(|| format!("{stage}: '{}' is not an option (they begin with --)", opts[i]))?;
        let Some(k) = known.iter().find(|k| k.0 == name) else {
            return Err(format!("{stage}: no option --{name} for a habit; there are {}", known.iter().map(|k| format!("--{}", k.0)).collect::<Vec<_>>().join(" ")));
        };
        if k.1 {
            i += 1;
            let v = opts.get(i).ok_or_else(|| format!("{stage}: --{name} needs a value"))?;
            out.push((name.to_string(), Some(v.clone())));
        } else {
            out.push((name.to_string(), None));
        }
        i += 1;
    }
    Ok(out)
}

/// Options as they are written in a file: `{"route": "--via-cost 12"}` or with a list in place
/// of the text.
fn read_options(j: Option<&Json>) -> Result<Vec<(String, Vec<String>)>, String> {
    let mut out = Vec::new();
    if let Some(Json::Obj(stages)) = j {
        for (stage, v) in stages {
            let opts: Vec<String> = match v {
                Json::Str(s) => s.split_whitespace().map(String::from).collect(),
                other => other.as_arr().iter().filter_map(|x| x.as_str().map(String::from)).collect(),
            };
            pairs(stage, &opts)?;
            out.push((stage.clone(), opts));
        }
    }
    Ok(out)
}

fn number(name: &str, v: &Option<String>) -> Result<f64, String> {
    let v = v.as_deref().unwrap_or("");
    v.parse().map_err(|_| format!("--{name}: '{v}' is not a number"))
}

/// Make a placement run as a habit's options say.
pub fn apply_place(p: &mut PlaceParams, opts: &[(String, Option<String>)]) -> Result<(), String> {
    for (name, v) in opts {
        match name.as_str() {
            "spacing" => p.spacing = number(name, v)?,
            "utilization" => p.utilization = number(name, v)?,
            "aspect" => p.aspect = number(name, v)?,
            "group" => p.group_weight = number(name, v)?,
            "align" => p.align_weight = number(name, v)?,
            "shy" => p.shy = number(name, v)?,
            "effort" => p.effort = number(name, v)?,
            "no-rotate" => p.rotate = false,
            _ => return Err(format!("place: no option --{name}")),
        }
    }
    Ok(())
}

/// Make a routing run as a habit's options say. The rules of the default class are the board's.
pub fn apply_route(p: &mut RouteParams, board: &mut Board, opts: &[(String, Option<String>)]) -> Result<(), String> {
    for (name, v) in opts {
        match name.as_str() {
            "width" => board.rules.track_width = number(name, v)?,
            "clearance" => board.rules.clearance = number(name, v)?,
            "via" => {
                let t = v.as_deref().unwrap_or("");
                let (d, h) = t.split_once('/').ok_or("--via wants DIA/DRILL, for example 0.6/0.3")?;
                board.rules.via_dia = d.parse().map_err(|_| "--via: bad diameter")?;
                board.rules.via_drill = h.parse().map_err(|_| "--via: bad drill")?;
            }
            "via-cost" => p.via_cost = number(name, v)?,
            "turn-cost" => p.turn_cost = number(name, v)?,
            "dir-penalty" => p.dir_penalty = number(name, v)?,
            "layers" => {
                let roles: Vec<LayerRole> = v.as_deref().unwrap_or("").split(',').map(|s| LayerRole::parse(s).ok_or_else(|| format!("--layers: unknown role '{s}'"))).collect::<Result<_, _>>()?;
                // A habit made on a board of four layers says nothing to one of two.
                if roles.len() == board.layers.len() {
                    p.roles = roles;
                }
            }
            "shy" => p.shy = number(name, v)?.max(0.0),
            "passes" => p.optimize_passes = number(name, v)? as usize,
            "no-centre" => p.centre = false,
            "fanout-pitch" => p.fanout_pitch = number(name, v)?,
            "no-planes" => p.auto_planes = false,
            "grid" => p.grid = number(name, v)?,
            _ => return Err(format!("route: no option --{name}")),
        }
    }
    Ok(())
}

/// Make the placing of names run as a habit's options say.
pub fn apply_silk(p: &mut SilkParams, opts: &[(String, Option<String>)]) -> Result<(), String> {
    for (name, v) in opts {
        match name.as_str() {
            "height" => p.height = number(name, v)?,
            "min-height" => p.min_height = number(name, v)?,
            "pad-gap" => p.pad_gap = number(name, v)?,
            "leader" => p.leader = number(name, v)?,
            "no-vias" => p.over_vias = false,
            "no-table" => p.matrix = false,
            _ => return Err(format!("silk: no option --{name}")),
        }
    }
    p.height = p.height.max(p.min_height);
    Ok(())
}

/// The file that holds the habits of a scope, for a board.
pub fn file_of(scope: Scope, board: &Path) -> PathBuf {
    match scope {
        Scope::All => workspace::root().join(FILE),
        _ => Project::of(board).dir.join(FILE),
    }
}

fn board_name(board: &Path) -> String {
    board.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

fn read(file: &Path) -> Vec<Habit> {
    let j = std::fs::read_to_string(file).ok().and_then(|t| Json::parse(&t).ok());
    j.as_ref().and_then(|j| j.get("habits")).map(|h| h.as_arr().iter().filter_map(Habit::from_json).collect()).unwrap_or_default()
}

fn write(file: &Path, habits: &[Habit], why: &str) -> Result<(), String> {
    let j = Json::obj(vec![("habits", Json::Arr(habits.iter().map(|h| h.to_json()).collect()))]);
    std::fs::write(file, j.pretty() + "\n").map_err(|e| format!("{}: {e}", file.display()))?;
    // In a project the file is part of its history; the workspace's own is a plain file.
    if file.parent().is_some_and(|d| d != workspace::root()) {
        let project = Project { dir: file.parent().unwrap().to_path_buf(), board_file: file.to_path_buf() };
        if project.is_repo() {
            project.commit_file(file, &format!("pcbcraft habit: {why}"))?;
        }
    }
    Ok(())
}

/// Every habit that holds for a board, on or off: the workspace's first, then the project's,
/// then the board's own, so that the nearer one has the last word.
pub fn for_board(board: &Path) -> Vec<Habit> {
    let name = board_name(board);
    let mut out: Vec<Habit> = read(&file_of(Scope::All, board)).into_iter().filter(|h| h.scope == Scope::All).collect();
    let near = read(&file_of(Scope::Project, board));
    out.extend(near.iter().filter(|h| h.scope == Scope::Project).cloned());
    out.extend(near.into_iter().filter(|h| h.scope == Scope::Board && h.board == name));
    out
}

/// What the habits that are on ask of a stage: each one's name with its options.
pub fn asked(board: &Path, stage: &str) -> Vec<(String, Asked)> {
    for_board(board)
        .into_iter()
        .filter(|h| h.on)
        .filter_map(|h| {
            let opts = h.options.iter().find(|o| o.0 == stage).map(|o| o.1.clone()).unwrap_or_default();
            pairs(stage, &opts).ok().filter(|p| !p.is_empty()).map(|p| (h.name, p))
        })
        .collect()
}

/// The same as one list, a later habit's word after an earlier one's.
pub fn options(board: &Path, stage: &str) -> Vec<(String, Option<String>)> {
    asked(board, stage).into_iter().flat_map(|a| a.1).collect()
}

/// A new habit, learned on this board. It does nothing until it is worked out.
pub fn add(board: &Path, name: &str, scope: Scope, said: &str, changes: Json) -> Result<Habit, String> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('-') || name.contains('\n') {
        return Err("a habit needs a name: a few words that say what it is about".into());
    }
    if for_board(board).iter().any(|h| h.name.eq_ignore_ascii_case(name)) {
        return Err(format!("there is a habit called '{name}' already"));
    }
    if scope != Scope::All {
        workspace::guard(board)?;
    }
    let h = Habit {
        name: name.to_string(),
        scope,
        on: true,
        board: board_name(board),
        made: crate::release::today(),
        said: said.trim().to_string(),
        changes,
        options: Vec::new(),
        does: String::new(),
        why: String::new(),
        needs: String::new(),
    };
    let file = file_of(scope, board);
    let mut all = read(&file);
    all.push(h.clone());
    write(&file, &all, &format!("{name} (new, {})", scope.words()))?;
    Ok(h)
}

/// Change one habit of a board, found by its name, and write it back where it lives. `f`
/// returns false to have it dropped.
fn change(board: &Path, name: &str, why: &str, f: impl FnOnce(&mut Habit) -> Result<bool, String>) -> Result<Habit, String> {
    let found = for_board(board).into_iter().find(|h| h.name.eq_ignore_ascii_case(name)).ok_or_else(|| {
        let names: Vec<String> = for_board(board).iter().map(|h| format!("'{}'", h.name)).collect();
        format!("no habit called '{name}' here{}", if names.is_empty() { String::new() } else { format!(": there are {}", names.join(", ")) })
    })?;
    let file = file_of(found.scope, board);
    let mut all = read(&file);
    let i = all.iter().position(|h| h.name == found.name && h.scope == found.scope && h.board == found.board).ok_or("the habit is gone from its file")?;
    let keep = f(&mut all[i])?;
    let now = all[i].clone();
    if !keep {
        all.remove(i);
    }
    write(&file, &all, &format!("{} ({why})", now.name))?;
    Ok(now)
}

pub fn switch(board: &Path, name: &str, on: bool) -> Result<Habit, String> {
    change(board, name, if on { "on" } else { "off" }, |h| {
        h.on = on;
        Ok(true)
    })
}

pub fn drop(board: &Path, name: &str) -> Result<Habit, String> {
    change(board, name, "dropped", |_| Ok(false))
}

/// Say what a habit does: its options, and in words what follows from them and why; or what
/// the engine lacks. `j` is `{"options": {"route": "--via-cost 12"}, "does": "…", "why": "…",
/// "needs": "…"}`; what is left out stays as it was.
pub fn set(board: &Path, name: &str, j: &Json) -> Result<Habit, String> {
    let options = match j.get("options") {
        Some(o) => Some(read_options(Some(o))?),
        None => None,
    };
    let text = |k: &str| j.get(k).and_then(|v| v.as_str()).map(|s| s.trim().to_string());
    change(board, name, "worked out", |h| {
        if let Some(o) = options {
            h.options = o;
        }
        for (k, field) in [("does", &mut h.does), ("why", &mut h.why), ("needs", &mut h.needs)] {
            if let Some(t) = text(k) {
                *field = t;
            }
        }
        if h.open() {
            return Err("nothing was said: give options, or under \"needs\" what the engine lacks".into());
        }
        Ok(true)
    })
}

/// What whoever works a habit out is told: what the person did and said, what a habit can make
/// PCBCraft do, and how to write the answer down.
pub fn brief(board: &Path, name: &str) -> Result<String, String> {
    let h = for_board(board).into_iter().find(|h| h.name.eq_ignore_ascii_case(name)).ok_or_else(|| format!("no habit called '{name}' here"))?;
    let b = board.display();
    let mut s = String::new();
    s.push_str(&format!("habit      '{}', for {}, {}, learned on {} on {}\n", h.name, h.scope.words(), if h.on { "on" } else { "off" }, h.board, h.made));
    if !h.said.is_empty() {
        s.push_str(&format!("said       {}\n", h.said));
    }
    if !h.open() {
        s.push_str(&format!("does       {}\n", if h.does.is_empty() { "-" } else { &h.does }));
        if !h.options_text().is_empty() {
            s.push_str(&format!("options    {}\n", h.options_text()));
        }
        if !h.why.is_empty() {
            s.push_str(&format!("why        {}\n", h.why));
        }
        if !h.needs.is_empty() {
            s.push_str(&format!("needs      {}\n", h.needs));
        }
    }
    s.push_str("\nWhat the person changed by hand after PCBCraft had made the board:\n");
    for l in h.changes.get("lines").map(|l| l.as_arr()).unwrap_or(&[]) {
        s.push_str(&format!("  {}\n", l.as_str().unwrap_or("")));
    }
    s.push_str(&format!(
        "\nTO WORK THIS HABIT OUT\n\
A person corrected the board by hand and asked for it to become a habit: not this one spot\n\
put right, which is done, but the way such spots are to be made from now on. Find what they\n\
meant. Look at the board before and after where it helps (pcbcraft points {b}, pcbcraft scene\n\
{b}, pcbcraft classes {b}, pcbcraft check {b}).\n\
\n\
A habit makes a stage run as if options had been given to it. These are the options it may set:\n"
    ));
    for (stage, opts) in OPTIONS {
        s.push_str(&format!("  {stage}\n"));
        for (name, value, what) in *opts {
            s.push_str(&format!("    --{name}{}  {what}\n", if *value { " V" } else { "" }));
        }
    }
    s.push_str(&format!(
        "\nWrite the answer as JSON and hand it in, as the last argument or as a file that holds it:\n\
  pcbcraft habits {b} --set '{}' '{{\"options\": {{\"route\": \"--via-cost 4\"}}, \"does\": \"…\", \"why\": \"…\", \"needs\": \"\"}}'\n\
  options  per stage, as on the command line; leave a stage out to ask nothing of it\n\
  does     one sentence: what PCBCraft does differently with this habit on\n\
  why      one or two sentences: how that follows from what the person changed\n\
  needs    what the engine lacks, when no option serves; empty otherwise\n\
\n\
Rules for the answer:\n\
- Change as little as serves: one or two options, by a moderate step. The person can switch the\n\
  habit off and on and compare runs; a later lesson can carry it further.\n\
- If no option makes PCBCraft do what the person showed (a part that belongs next to a certain\n\
  pin, a net that must keep the copper drawn by hand, a rule for one kind of part), set no\n\
  options and say under \"needs\" exactly what the engine would have to be able to do. That is\n\
  the honest answer and a useful one: it is read by the people who develop the engine.\n\
- What belongs to net classes (a width, a clearance, nets kept apart) is not a habit: say so\n\
  under \"needs\" and name the class and figures, for pcbcraft classes --apply.\n\
- Do not change the board, the project or any other file, and run no stage: the person does\n\
  that, with the habit on and off.\n",
        h.name
    ));
    Ok(s)
}

/// Hand a habit to the assistant named in the workspace's settings, to be worked out. Every
/// line the assistant says goes to `say`. Returns the habit as it is afterwards.
pub fn work(board: &Path, name: &str, say: &mut dyn FnMut(&str)) -> Result<Habit, String> {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    let cmd = workspace::Settings::load().assistant.ok_or("no assistant is set: pcbcraft home --assistant 'COMMAND', a command that takes its task as its last argument (or where it says {task}) and may run pcbcraft")?;
    let board = std::fs::canonicalize(board).unwrap_or_else(|_| board.to_path_buf());
    brief(&board, name)?;
    let task = format!(
        "A person changed a circuit board by hand and asked PCBCraft to make a habit of it. Run this command, read what it prints, and do what it says under TO WORK THIS HABIT OUT:\n\npcbcraft habits '{}' --show '{}'\n\nUse only pcbcraft commands. When you have handed the answer in with --set, say in two sentences what the habit now does.",
        board.display(),
        name
    );
    let mut c = if cfg!(windows) {
        let mut c = Command::new("cmd");
        let quoted = format!("\"{}\"", task.replace('"', "'").replace('\n', " "));
        c.arg("/C").arg(if cmd.contains("{task}") { cmd.replace("{task}", &quoted) } else { format!("{cmd} {quoted}") });
        c
    } else {
        // Through the person's own shell, as a terminal starts it, so that the assistant is
        // found the way it is there (a program started from the desktop has a bare PATH).
        let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "sh".into());
        let mut c = Command::new(shell);
        c.arg("-l").arg("-i").arg("-c").arg(if cmd.contains("{task}") { cmd.replace("{task}", "\"$1\"") } else { format!("{cmd} \"$1\"") }).arg("pcbcraft-assistant").arg(&task);
        c
    };
    // The same engine as this one, whatever the shell would find, and the same workspace.
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
        let path = std::env::var("PATH").unwrap_or_default();
        c.env("PCBCRAFT_ENGINE_DIR", &dir).env("PATH", format!("{}{}{path}", dir.display(), if cfg!(windows) { ";" } else { ":" }));
    }
    c.current_dir(Project::of(&board).dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("the assistant did not start ({cmd}): {e}"))?;
    let err = child.stderr.take();
    let errs = std::thread::spawn(move || err.map(|e| BufReader::new(e).lines().map_while(Result::ok).collect::<Vec<_>>().join("\n")).unwrap_or_default());
    if let Some(out) = child.stdout.take() {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            say(&line);
        }
    }
    let status = child.wait().map_err(|e| format!("the assistant: {e}"))?;
    let errs = errs.join().unwrap_or_default();
    let h = for_board(&board).into_iter().find(|h| h.name.eq_ignore_ascii_case(name)).ok_or("the habit is gone")?;
    if h.open() {
        let last = errs.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
        return Err(format!("the assistant {} without working the habit out{}", if status.success() { "finished" } else { "failed" }, if last.is_empty() { String::new() } else { format!(": {last}") }));
    }
    Ok(h)
}
