// SPDX-License-Identifier: Apache-2.0

use super::*;

/// A corridor kept by name with its project (PCB-434): the words of the `route --link …
/// --corridor …` run that laid it, so that a whole routing of the board lays it again first, and
/// those words read ([`SavedRun`]); words that do not read give the reason.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub name: String,
    pub args: Vec<String>,
    pub run: Result<SavedRun, String>,
}

/// The words of a kept corridor's run, read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedRun {
    /// The nets named with `--link`, as written (a word may be a pattern).
    pub nets: Vec<String>,
    /// `--pair P,N`.
    pub pair: Option<String>,
    pub path: Vec<Pt>,
    /// `--corridor-width`, mm.
    pub width: Option<f64>,
    /// `--on`, the layers by name.
    pub on: Vec<String>,
    /// `--change-at X,Y`.
    pub change_at: Option<Pt>,
    /// `--width` of the lanes and `--gap` between them, mm.
    pub track: Option<f64>,
    pub gap: Option<f64>,
    /// `--via DIA/DRILL`.
    pub via: Option<(f64, f64)>,
    pub avoid: Vec<String>,
    pub anew: bool,
    pub no_tighten: bool,
    /// The run's own other words (`--grid 0.05`, `--router fluva`, …): a whole routing lays the
    /// corridor with its own settings in their place.
    pub other: Vec<String>,
}

/// The words of route that stand alone, without a value.
const ALONE: &[&str] = &["--no-planes", "--quiet", "--rest", "--no-centre", "--no-axial", "--no-habits", "--blind", "--anew", "--no-tighten", "--any-angle", "--no-corridors"];

impl Saved {
    /// A kept corridor from its words, read once.
    pub fn new(name: String, args: Vec<String>) -> Saved {
        let run = SavedRun::read(&args);
        Saved { name, args, run }
    }

    /// The nets its run named with `--link` or `--pair`.
    pub fn net_words(&self) -> Vec<String> {
        match &self.run {
            Ok(r) => r.nets.iter().map(|s| s.as_str()).chain(r.pair.iter().flat_map(|p| p.split(','))).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            Err(_) => link_words(&self.args),
        }
    }
}

impl SavedRun {
    /// The words of a run as `route` reads them.
    pub fn read(args: &[String]) -> Result<SavedRun, String> {
        let mut r = SavedRun::default();
        let num = |flag: &str, v: &str| v.trim().parse::<f64>().map_err(|_| format!("{flag} {v}: a number, mm"));
        let pt = |flag: &str, v: &str| -> Result<Pt, String> {
            let xy: Vec<f64> = v.split(',').map(|w| w.trim().parse::<f64>()).collect::<Result<_, _>>().map_err(|_| format!("{flag} {v}: a point X,Y, mm"))?;
            let [x, y] = xy[..] else { return Err(format!("{flag} {v}: a point X,Y, mm")) };
            Ok(Pt::new(x, y))
        };
        let mut i = 0;
        while i < args.len() {
            let w = args[i].as_str();
            if ALONE.contains(&w) {
                match w {
                    "--anew" => r.anew = true,
                    "--no-tighten" => r.no_tighten = true,
                    _ => r.other.push(w.to_string()),
                }
                i += 1;
                continue;
            }
            let Some(v) = args.get(i + 1).map(|v| v.as_str()) else {
                r.other.push(w.to_string());
                break;
            };
            match w {
                "--link" => r.nets.extend(v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty())),
                "--pair" => r.pair = Some(v.to_string()),
                "--corridor" => r.path = parse(v)?,
                "--corridor-width" => r.width = Some(num(w, v)?),
                "--on" => r.on = v.split(',').map(|s| s.trim().to_string()).collect(),
                "--change-at" => r.change_at = Some(pt(w, v)?),
                "--width" => r.track = Some(num(w, v)?),
                "--gap" => r.gap = Some(num(w, v)?),
                "--via" => {
                    let (d, h) = v.split_once('/').ok_or("--via wants DIA/DRILL, for example 0.6/0.3")?;
                    r.via = Some((num(w, d)?, num(w, h)?));
                }
                "--avoid" => r.avoid.push(v.to_string()),
                _ => r.other.extend([w.to_string(), v.to_string()]),
            }
            i += 2;
        }
        if r.path.len() < 2 {
            return Err("no --corridor path of two points or more".into());
        }
        Ok(r)
    }
}

/// Where a board's corridors are kept: beside it.
pub fn saved_file(board: &std::path::Path) -> std::path::PathBuf {
    board.with_extension("corridors.json")
}

/// The corridors kept for a board, in the order they were named.
pub fn saved(board: &std::path::Path) -> Result<Vec<Saved>, String> {
    let f = saved_file(board);
    let Ok(text) = std::fs::read_to_string(&f) else { return Ok(Vec::new()) };
    let j = crate::json::Json::parse(&text).map_err(|e| format!("{}: {e}", f.display()))?;
    Ok(j.get("corridors")
        .map(|c| c.as_arr())
        .unwrap_or(&[])
        .iter()
        .filter_map(|c| Some(Saved::new(c.get("name")?.as_str()?.to_string(), c.get("args")?.as_arr().iter().filter_map(|w| w.as_str().map(String::from)).collect())))
        .collect())
}

/// Write the corridors kept for a board; none left: the file goes.
pub fn save(board: &std::path::Path, list: &[Saved]) -> Result<(), String> {
    use crate::json::Json;
    let f = saved_file(board);
    if list.is_empty() {
        let _ = std::fs::remove_file(&f);
        return Ok(());
    }
    let j = Json::obj(vec![("corridors", Json::Arr(list.iter().map(|c| Json::obj(vec![("name", c.name.as_str().into()), ("args", Json::Arr(c.args.iter().map(|w| w.as_str().into()).collect()))])).collect()))]);
    std::fs::write(&f, j.pretty() + "\n").map_err(|e| format!("{}: {e}", f.display()))
}

/// Keep a corridor by name, in place of one of that name.
pub fn keep(board: &std::path::Path, c: Saved) -> Result<bool, String> {
    let mut list = saved(board)?;
    let had = match list.iter_mut().find(|x| x.name == c.name) {
        Some(x) => {
            *x = c;
            true
        }
        None => {
            list.push(c);
            false
        }
    };
    save(board, &list)?;
    Ok(had)
}

/// The nets a kept corridor's run named with `--link`.
pub fn link_words(args: &[String]) -> Vec<String> {
    args.windows(2).filter(|w| w[0] == "--link" || w[0] == "--pair").flat_map(|w| w[1].split(',').map(|s| s.trim().to_string()).collect::<Vec<_>>()).filter(|s| !s.is_empty()).collect()
}

/// A kept corridor as it is drawn: its path and the width of its strip, mm (the width given, or
/// twice the bundle's as a routing takes it). None when its words no longer read.
pub fn drawn(b: &Board, c: &Saved) -> Option<(Vec<Pt>, f64)> {
    let r = c.run.as_ref().ok()?;
    let width = match r.width {
        Some(w) => w,
        None => {
            let nets = crate::link::nets_named(b, &c.net_words()).ok()?;
            walls(b, &nets, &r.path, None).ok()?.width
        }
    };
    Some((r.path.clone(), width))
}

/// The strips the corridors kept for a board hold for their bundles, as fences for a run of other
/// nets: tracks and vias of those nets stay out of each strip, a bundle wide along its path, on
/// the layers the corridor was given (PCB-477). A corridor that shares a net with `nets` holds
/// nothing for this run. One whose bundle runs between the two parts every net of `nets` joins
/// is told apart (PCB-485): those nets go the bundle's way, as a clock pair goes with the address
/// lines of a memory and one byte lane beside another, and may find no way round its strip.
/// Each with the corridor's name.
pub fn reserved(b: &Board, kept: &[Saved], nets: &[usize]) -> Reserved {
    let mut out = Reserved::default();
    let pads = b.abs_pads();
    for c in kept {
        let Ok(r) = &c.run else { continue };
        let Ok(own) = crate::link::nets_named(b, &c.net_words()) else { continue };
        if own.is_empty() || own.iter().any(|n| nets.contains(n)) {
            continue;
        }
        let mut along = None;
        if let Some((x, y)) = bundle_ends(&pads, &own) {
            let joins = |n: usize, part: usize| pads.iter().any(|q| q.net == n && q.part == part);
            if !nets.is_empty() && nets.iter().all(|&n| joins(n, x) && joins(n, y)) {
                along = Some([b.parts[x].refdes.clone(), b.parts[y].refdes.clone()]);
            }
        }
        let path = r.path.clone();
        let layers = if r.on.is_empty() {
            b.all_layers()
        } else {
            match crate::link::on_layers(b, &r.on.join(",")) {
                Ok(l) => l,
                Err(_) => continue,
            }
        };
        let h = bundle_width(b, &own) / 2.0;
        // In a ball field the lines go each its own way to its ball, not as a bundle: the strip is
        // held from the field's edge, as the corridor lays it.
        let (path, _, _) = out_of_fields(b, &path, 0.8, h);
        if path.len() < 2 {
            continue;
        }
        // The legs, and a round joint where two meet (the ends are left to the pads).
        let f = strip(&path, h, false).into_iter().map(|poly| crate::board::Keepout { poly, layers, no_tracks: true, no_vias: true, no_pour: false, no_parts: false }).collect();
        match along {
            Some(ends) => out.along.push((c.name.clone(), ends, f)),
            None => out.held.push((c.name.clone(), f)),
        }
    }
    out
}

/// What the kept corridors hold for a run ([`reserved`]).
#[derive(Default)]
pub struct Reserved {
    /// The corridors whose strips the run goes round, each with its fences.
    pub held: Vec<(String, Vec<crate::board::Keepout>)>,
    /// The corridors whose bundles run between the same two parts as every net of the run, each
    /// with those parts and its fences: the run goes round them while it can, and through them
    /// when it finds no way round.
    pub along: Vec<(String, [String; 2], Vec<crate::board::Keepout>)>,
}

/// The two parts a bundle runs between: the two with the most of its pads, each with two or
/// more of them; none when the bundle has no such two.
fn bundle_ends(pads: &[crate::board::AbsPad], own: &[usize]) -> Option<(usize, usize)> {
    let mut count: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
    for q in pads.iter().filter(|q| own.contains(&q.net)) {
        *count.entry(q.part).or_default() += 1;
    }
    let mut most: Vec<(usize, usize)> = count.into_iter().filter(|&(_, k)| k >= 2).collect();
    most.sort_by_key(|&(part, k)| (std::cmp::Reverse(k), part));
    match most[..] {
        [(x, _), (y, _), ..] => Some((x, y)),
        _ => None,
    }
}

/// The corridors kept for a board laid first, in memory, each as its run laid it when it was
/// named (`route --link … --corridor …`), with the settings `p` of the routing they come before
/// in place of the run's own (its `--grid`, `--router`; [`SavedRun::other`]). The copper of the
/// corridors laid is held (locked) while the rest is routed: the caller lets it go
/// (`Board::release`) after. A corridor that is not laid leaves the board as it was, and its nets
/// are routed with the rest. `matched`: the nets held to a length (`finish::matched_nets`).
pub fn lay_kept_first(b: &mut Board, kept: &[Saved], p: &crate::route::RouteParams, matched: &[String], say: &dyn Fn(String)) -> crate::board::Held {
    let mut names: Vec<String> = Vec::new();
    let mut laid = 0;
    for c in kept {
        say(format!("corridor   {}: pcbcraft route BOARD {}", c.name, c.args.join(" ")));
        match lay_one(b, c, p, matched, say) {
            Ok(true) => {
                laid += 1;
                names.extend(c.net_words());
            }
            Ok(false) => say(format!("corridor   {}: not laid; its nets are routed with the rest", c.name)),
            Err(e) => say(format!("corridor   {}: not laid ({e}); the rest is routed without it", c.name)),
        }
    }
    let nets: Vec<usize> = if names.is_empty() { Vec::new() } else { crate::link::nets_named(b, &names).unwrap_or_default() };
    let held = crate::board::Held::loose(b, |t| nets.contains(&t.net), |v| nets.contains(&v.net));
    b.hold(&held);
    if laid > 0 {
        say(format!("corridor   {laid} kept corridor(s) laid, their copper held while the rest is routed"));
    }
    held
}

/// One kept corridor laid on the board, as `route --link … --corridor …` lays it: whether it was.
fn lay_one(b: &mut Board, c: &Saved, p: &crate::route::RouteParams, matched: &[String], say: &dyn Fn(String)) -> Result<bool, String> {
    use crate::link;
    let r = c.run.as_ref().map_err(|e| e.clone())?;
    if !r.other.is_empty() {
        say(format!("  note       {} is the corridor's own run's: this routing's settings are used in its place", r.other.join(" ")));
    }
    let mut p = p.clone();
    if r.track.is_some() || r.gap.is_some() {
        p.knee = false;
    }
    let on = (!r.on.is_empty()).then(|| r.on.join(","));
    let mut ask = link::Ask { nets: link::nets_named(b, &r.nets)?, fence: link::fence(b, &r.avoid, on.as_deref())?, anew: r.anew, width: r.track, gap: r.gap, via: r.via, ..Default::default() };
    if let Some(v) = &r.pair {
        let (x, y) = link::pair_named(b, v)?;
        (ask.nets, ask.pair) = (vec![x, y], Some((x, y)));
    }
    let spec = Spec::from_parts(b, r.path.clone(), r.width, &r.on, r.change_at)?;
    let laid = prepare(b, &mut ask, &spec, &mut |l| say(l))?;
    if let Some(on) = &on {
        for line in link::on_beside_classes(b, &ask.nets, on)? {
            say(line);
        }
    }
    let start = b.clone();
    let done = link::run(b, &ask, &p, say);
    if let Some(why) = link::not_worth_keeping(&start, &done, &ask) {
        say(why);
        *b = start;
        return Ok(false);
    }
    let before = crate::finish::without(&start, &done.taken_up);
    let f = crate::finish::Finish { no_tighten: r.no_tighten, own_size: r.track.is_some() || r.gap.is_some(), pair: r.pair.is_some(), matched: matched.to_vec(), until: None };
    crate::finish::finish_run(b, &before, &done, &ask, &laid.walls, &p, &f, say);
    Ok(true)
}
