// SPDX-License-Identifier: Apache-2.0
//! Changing a schematic from the command line, as a person or their AI asks: symbols found in
//! KiCad's libraries and put on a sheet, their pins joined the way the project's style says
//! (a stub and a net label, a drawn wire, a power symbol), values and fields set, parts moved,
//! turned and taken away. Not an editor to draw with: each change is one command, and the file
//! stays KiCad's own, opened there as ever.

use crate::json::Json;
use crate::rng::Rng;
use crate::schematic::{self, at3, item_points, num, prop, units, Place};
use crate::schstyle::{self, Style};
use crate::sexpr::Sx;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[path = "schsheet.rs"]
mod sheet;
pub use sheet::{make_sheet, SheetDone, SheetOptions};
#[path = "schadd.rs"]
mod add_sheet;
pub use add_sheet::{add_sheet, source_of, version_beside, AddSheetDone, AddSheetOptions};
#[path = "schupdate.rs"]
mod update_sheet;
pub use update_sheet::{update_sheet, Setting, UpdateSheetDone, UpdateSheetOptions};
#[path = "schtidy.rs"]
mod tidy;
pub use tidy::{tidy, TidyDone};
#[path = "schrewire.rs"]
mod rewire;
pub use rewire::{rewire, RewireDone};
#[path = "schmaze.rs"]
mod maze;
#[path = "schgrid.rs"]
mod grid;
pub use grid::{sheet_files, to_grid, GridDone, Off};
#[path = "schcheck.rs"]
mod check;
pub use check::Seen;
#[path = "schlayout.rs"]
mod layout;
#[path = "schform.rs"]
mod form;
#[path = "schfields.rs"]
mod fields;
pub use layout::{layout, LayoutDone};
#[path = "schboxes.rs"]
mod boxes;
pub use boxes::{lay_out_boxes, BoxesDone, BoxesOptions};

// ---------------------------------------------------------------- libraries

fn home() -> PathBuf {
    std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default().into()
}

/// The symbol libraries that come with KiCad.
fn stock_dir() -> Option<PathBuf> {
    let mut tries: Vec<PathBuf> = Vec::new();
    for v in ["KICAD10_SYMBOL_DIR", "KICAD9_SYMBOL_DIR", "KICAD8_SYMBOL_DIR"] {
        if let Ok(d) = std::env::var(v) {
            tries.push(d.into());
        }
    }
    tries.push("/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols".into());
    tries.push("/usr/share/kicad/symbols".into());
    tries.push("/usr/local/share/kicad/symbols".into());
    for v in ["10.0", "9.0", "8.0"] {
        tries.push(format!("C:\\Program Files\\KiCad\\{v}\\share\\kicad\\symbols").into());
    }
    tries.into_iter().find(|d| d.is_dir())
}

/// Library nickname → file (or folder of one file a symbol), from the project's and the user's
/// symbol library tables, and every library KiCad comes with by its file's name.
pub fn libraries(project: &Path) -> Vec<(String, PathBuf)> {
    let project = &crate::import::project_dir(project);
    let stock = stock_dir();
    let mut tables = vec![project.join("sym-lib-table")];
    for base in [home().join("Library/Preferences/kicad"), home().join(".config/kicad"), home().join("AppData/Roaming/kicad")] {
        let mut versions: Vec<PathBuf> = std::fs::read_dir(&base)
            .map(|d| d.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().chars().all(|c| c.is_ascii_digit() || c == '.'))).collect())
            .unwrap_or_default();
        versions.sort_by(|a, b| {
            let v = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().split('.').next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
            v(a).cmp(&v(b))
        });
        if let Some(v) = versions.last() {
            tables.push(v.join("sym-lib-table"));
        }
    }
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for t in tables {
        let Ok(txt) = std::fs::read_to_string(&t) else { continue };
        let Ok(sx) = Sx::parse(&txt) else { continue };
        for lib in sx.children("lib") {
            let (Some(name), Some(uri)) = (lib.child("name").and_then(|n| n.text(1)), lib.child("uri").and_then(|n| n.text(1))) else { continue };
            let mut path = String::new();
            let mut rest = uri;
            while let Some(i) = rest.find("${") {
                path.push_str(&rest[..i]);
                let Some(j) = rest[i..].find('}') else { break };
                let var = &rest[i + 2..i + j];
                let val = if var == "KIPRJMOD" {
                    project.to_string_lossy().to_string()
                } else if var.starts_with("KICAD") && var.ends_with("_SYMBOL_DIR") {
                    std::env::var(var).ok().or_else(|| stock.as_ref().map(|s| s.to_string_lossy().to_string())).unwrap_or_default()
                } else {
                    std::env::var(var).unwrap_or_default()
                };
                path.push_str(&val);
                rest = &rest[i + j + 1..];
            }
            path.push_str(rest);
            if seen.insert(name.to_string()) {
                out.push((name.to_string(), PathBuf::from(path)));
            }
        }
    }
    if let Some(s) = stock {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&s).map(|d| d.filter_map(|e| e.ok()).map(|e| e.path()).collect()).unwrap_or_default();
        files.sort();
        for f in files {
            let ext = f.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
            if ext == "kicad_sym" || ext == "kicad_symdir" {
                let name = f.file_stem().unwrap_or_default().to_string_lossy().to_string();
                if seen.insert(name.clone()) {
                    out.push((name, f));
                }
            }
        }
    }
    out
}

/// The top-level symbols of a library file's text: (name, start, end) by byte.
fn top_symbols(text: &str) -> Vec<(String, usize, usize)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut i = 0;
    let mut start = 0;
    let mut in_str = false;
    while i < b.len() {
        let c = b[i];
        if in_str {
            if c == b'\\' {
                i += 1;
            } else if c == b'"' {
                in_str = false;
            }
        } else if c == b'"' {
            in_str = true;
        } else if c == b'(' {
            depth += 1;
            if depth == 2 {
                start = i;
            }
        } else if c == b')' {
            if depth == 2 {
                let s = &text[start..=i];
                if let Some(rest) = s.strip_prefix("(symbol") {
                    let rest = rest.trim_start();
                    if let Some(r) = rest.strip_prefix('"') {
                        if let Some(e) = r.find('"') {
                            out.push((r[..e].to_string(), start, i + 1));
                        }
                    }
                }
            }
            depth -= 1;
        }
        i += 1;
    }
    out
}

/// A property's value in a symbol's text, without reading it all.
fn quick_prop(s: &str, name: &str) -> String {
    let key = format!("(property \"{name}\" \"");
    let Some(i) = s.find(&key) else { return String::new() };
    let r = &s[i + key.len()..];
    let mut out = String::new();
    let mut it = r.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => {
                if let Some(n) = it.next() {
                    out.push(n);
                }
            }
            '"' => break,
            c => out.push(c),
        }
    }
    out
}

/// One symbol of a library, as a search finds it.
#[derive(Clone, Debug)]
pub struct Found {
    pub id: String,
    pub description: String,
    pub keywords: String,
    pub footprint: String,
    pub filters: String,
    pub reference: String,
    pub pins: usize,
    pub power: bool,
}

fn library_texts(path: &Path) -> Vec<String> {
    if path.is_dir() {
        let mut files: Vec<PathBuf> = std::fs::read_dir(path).map(|d| d.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "kicad_sym")).collect()).unwrap_or_default();
        files.sort();
        files.iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect()
    } else {
        std::fs::read_to_string(path).map(|t| vec![t]).unwrap_or_default()
    }
}

/// Every symbol of a library, with what tells it apart.
fn index_library(nick: &str, path: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    for text in library_texts(path) {
        let tops = top_symbols(&text);
        let mut by_name: HashMap<&str, (usize, usize)> = HashMap::new();
        for (n, a, b) in &tops {
            by_name.insert(n.as_str(), (*a, *b));
        }
        for (name, a, b) in &tops {
            let s = &text[*a..*b];
            // A symbol made from another takes its drawing and pins from it.
            let mut body = s;
            let mut hops = 0;
            while let Some(i) = body.find("(extends \"") {
                let r = &body[i + 10..];
                let Some(e) = r.find('"') else { break };
                let Some((pa, pb)) = by_name.get(&r[..e]) else { break };
                body = &text[*pa..*pb];
                hops += 1;
                if hops > 4 {
                    break;
                }
            }
            let pick = |k: &str| {
                let v = quick_prop(s, k);
                if v.is_empty() {
                    quick_prop(body, k)
                } else {
                    v
                }
            };
            out.push(Found {
                id: format!("{nick}:{name}"),
                description: pick("Description"),
                keywords: pick("ki_keywords"),
                footprint: pick("Footprint"),
                filters: pick("ki_fp_filters"),
                reference: pick("Reference"),
                pins: body.matches("(pin ").count(),
                power: body.contains("(power"),
            });
        }
    }
    out
}

fn squash(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// Text with each word's punctuation taken out, the words kept apart: LQFP-64 is lqfp64, but
/// "dB @ 1.57" is not db157.
fn squash_words(s: &str) -> String {
    s.split_whitespace().map(squash).collect::<Vec<_>>().join(" ")
}

/// What else a word is called: a D-sub by its common name is in KiCad by its proper shell letter.
fn alternatives(w: &str) -> Vec<String> {
    let mut v = vec![w.to_string()];
    let sq = squash(w);
    if let Some(n) = sq.strip_prefix("db").and_then(|n| n.parse::<u32>().ok()) {
        let shell = match n {
            9 => "de",
            15 => "da",
            25 => "db",
            37 => "dc",
            50 => "dd",
            _ => "",
        };
        if !shell.is_empty() {
            v.push(format!("{shell}{n}"));
        }
        if n == 15 {
            v.push("de15".into());
        }
    }
    v
}

/// Symbols whose name, description, key words or footprint have every word asked, best first.
pub fn search(project: &Path, words: &[String], limit: usize) -> Vec<Found> {
    let words: Vec<Vec<String>> = words.iter().map(|w| w.to_lowercase()).filter(|w| !w.is_empty()).map(|w| alternatives(&w)).collect();
    if words.is_empty() {
        return vec![];
    }
    let has = |hay: &str, hay_sq: &str, w: &str| hay.contains(w) || {
        let q = squash(w);
        !q.is_empty() && hay_sq.contains(q.as_str())
    };
    let mut hits: Vec<(i64, Found)> = Vec::new();
    for (nick, path) in libraries(project) {
        // A library whose text lacks a word cannot have a symbol with it.
        let texts = library_texts(&path);
        let low: String = texts.iter().map(|t| t.to_lowercase()).collect::<Vec<_>>().join("\n");
        let flat = squash_words(&low);
        if !words.iter().all(|alts| alts.iter().any(|w| has(&low, &flat, w) || nick.to_lowercase().contains(w.as_str()))) {
            continue;
        }
        for f in index_library(&nick, &path) {
            let hay = format!("{} {} {} {} {}", f.id, f.description, f.keywords, f.footprint, f.filters).to_lowercase();
            let hay_sq = squash_words(&hay);
            let name = f.id.split_once(':').map(|x| x.1).unwrap_or(&f.id).to_lowercase();
            let name_sq = squash(&name);
            let mut score = 0i64;
            let mut all = true;
            for alts in &words {
                let mut best = 0;
                for w in alts {
                    let q = squash(w);
                    let s = if name == *w || name_sq == q {
                        100
                    } else if name.contains(w.as_str()) || !q.is_empty() && name_sq.contains(q.as_str()) {
                        30
                    } else if has(&hay, &hay_sq, w) {
                        5
                    } else {
                        0
                    };
                    best = best.max(s);
                }
                if best == 0 {
                    all = false;
                    break;
                }
                score += best;
            }
            if all {
                // Shorter names are the plainer part; a symbol with its footprint set is ready to use.
                score -= name.len() as i64 / 4;
                if !f.footprint.is_empty() {
                    score += 3;
                }
                hits.push((score, f));
            }
        }
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.id.cmp(&b.1.id)));
    hits.into_iter().take(limit).map(|(_, f)| f).collect()
}

/// A library symbol made whole for a schematic's own list: named "Lib:Name", with what it
/// takes from the symbol it extends put in.
pub fn library_symbol(project: &Path, id: &str) -> Result<Sx, String> {
    let (nick, name) = id.split_once(':').ok_or_else(|| format!("{id}: a symbol is named Library:Name, as pcbcraft schematic symbols shows"))?;
    let libs = libraries(project);
    let path = libs.iter().find(|(n, _)| n == nick).map(|(_, p)| p.clone()).ok_or_else(|| format!("{nick}: no symbol library by that name"))?;
    for text in library_texts(&path) {
        let tops = top_symbols(&text);
        let get = |n: &str| -> Option<Result<Sx, String>> { tops.iter().find(|t| t.0 == n).map(|(_, a, b)| Sx::parse(&text[*a..*b])) };
        let Some(own) = get(name) else { continue };
        let mut sym = own?;
        let mut hops = 0;
        while let Some(parent) = sym.child("extends").and_then(|e| e.text(1)).map(|s| s.to_string()) {
            let base = get(&parent).ok_or_else(|| format!("{id}: extends {parent}, which is not in {nick}"))??;
            sym = merge(&base, &sym, &parent, name);
            hops += 1;
            if hops > 4 {
                break;
            }
        }
        if let Some(v) = sym.items_mut() {
            v[1] = Sx::str(id);
        }
        return Ok(sym);
    }
    Err(format!("{id}: no such symbol in {nick}"))
}

/// The base symbol's drawing and pins under the derived one's name and properties.
fn merge(base: &Sx, derived: &Sx, base_name: &str, name: &str) -> Sx {
    let mut out: Vec<Sx> = vec![Sx::atom("symbol"), Sx::str(name)];
    let own: Vec<&Sx> = derived.children("property").collect();
    for it in base.items().iter().skip(2) {
        match it.head() {
            "property" => {
                let k = it.prop_name().unwrap_or("");
                match own.iter().find(|p| p.prop_name() == Some(k)) {
                    Some(p) => out.push((*p).clone()),
                    None => out.push(it.clone()),
                }
            }
            "symbol" => {
                let mut u = it.clone();
                if let (Some(v), Some(n)) = (u.items_mut(), it.text(1)) {
                    let suffix = n.strip_prefix(base_name).unwrap_or(n);
                    v[1] = Sx::str(format!("{name}{suffix}"));
                }
                out.push(u);
            }
            _ => out.push(it.clone()),
        }
    }
    // What only the derived one has follows the fields they share, as KiCad writes it.
    let mut at = out.iter().rposition(|x| x.head() == "property").map_or(out.len(), |i| i + 1);
    for p in own {
        let k = p.prop_name().unwrap_or("");
        if !base.children("property").any(|q| q.prop_name() == Some(k)) {
            out.insert(at, p.clone());
            at += 1;
        }
    }
    Sx::List(out)
}

// ---------------------------------------------------------------- a sheet open for changing

/// A pin as it stands on the page: where it is and which way is out of its symbol.
#[derive(Clone, Debug)]
pub struct PinAt {
    pub number: String,
    pub name: String,
    pub kind: String,
    pub x: f64,
    pub y: f64,
    /// Out of the symbol, a unit step along x or y.
    pub out: (f64, f64),
}

/// A name on a wire: its words, whether it is known on every sheet, the supply symbol it is (its
/// reference and library name) when it is one, and the pins it names there.
struct NameOn {
    name: String,
    global: bool,
    symbol: Option<(String, String)>,
    pins: Vec<(String, u32, String)>,
}

/// A symbol placed on the sheet.
#[derive(Clone, Debug)]
pub struct Placed {
    /// Its index among the sheet's items.
    pub item: usize,
    pub reference: String,
    pub value: String,
    pub lib_id: String,
    pub unit: u32,
    pub units: u32,
    pub power: bool,
    pub place: Place,
    pub bbox: [f64; 4],
    pub pins: Vec<PinAt>,
}

impl std::fmt::Debug for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "({}, {}, {}°)", self.x, self.y, self.rot)
    }
}

/// What hangs off a pin of a part that is being moved.
enum Hang {
    Label(String),
    /// A hierarchical label: its name and shape.
    Port(String, String),
    Power(String),
    Flag,
    /// A longer wire: its item and which end.
    Wire(usize, usize),
}

/// A part lifted off the sheet to be moved: what hung on each pin, and the longer wires that
/// follow (uuid, which end, pin number).
struct Lifted {
    name: String,
    hangs: Vec<(String, Vec<Hang>)>,
    long: Vec<(String, usize, String)>,
    /// Pins that sat on a line where it branches (two wire ends or more, or a wire running past):
    /// the line stays, and a short wire joins it to the pin where the pin goes.
    tees: Vec<(String, P)>,
}

/// What is drawn of a placed part: the box of its body without the pins, and each pin's line
/// from its end to the body, with its number.
#[derive(Clone, Debug)]
pub struct Drawing {
    /// Its index among the sheet's items.
    pub item: usize,
    pub reference: String,
    pub body: Option<[f64; 4]>,
    pub pins: Vec<(String, P, P)>,
}

pub struct Doc {
    /// The sheet's file, the one written.
    pub file: PathBuf,
    pub root: Sx,
    /// Its instance paths: one for each use of the sheet.
    pub paths: Vec<String>,
    pub project: String,
    pub project_dir: PathBuf,
    pub style: Style,
    pub sch: schematic::Schematic,
    /// The sheet's text as it was read, or as it stood when the changes were last taken in: what
    /// is written is laid out like it.
    base: String,
    rng: Rng,
    /// What changed, for the summary and for showing.
    pub said: Vec<String>,
    pub refs: Vec<String>,
    pub nets: Vec<String>,
}

const GRID: f64 = 1.27;

/// A point on the page, mm.
type P = (f64, f64);
/// A wire from one point to another.
type Seg = (P, P);
/// A point to place near, and the way out of the pin there.
type Near = (P, Option<P>);

fn snap(v: f64) -> f64 {
    (v / GRID).round() * GRID
}

fn k(x: f64, y: f64) -> (i64, i64) {
    ((x * 100.0).round() as i64, (y * 100.0).round() as i64)
}

fn at(x: f64, y: f64, a: f64) -> Sx {
    Sx::list("at", vec![Sx::num(x), Sx::num(y), Sx::num(a)])
}

fn effects(justify: &[&str], hide: bool) -> Sx {
    let mut v = vec![Sx::list("font", vec![Sx::list("size", vec![Sx::num(1.27), Sx::num(1.27)])])];
    if !justify.is_empty() {
        v.push(Sx::list("justify", justify.iter().map(|j| Sx::atom(*j)).collect()));
    }
    if hide {
        v.push(Sx::list("hide", vec![Sx::atom("yes")]));
    }
    Sx::list("effects", v)
}

fn yes_no(b: bool) -> Sx {
    Sx::atom(if b { "yes" } else { "no" })
}

/// A word for a direction on the page.
fn way(d: (f64, f64)) -> &'static str {
    if d.0 > 0.5 {
        "right"
    } else if d.0 < -0.5 {
        "left"
    } else if d.1 < -0.5 {
        "up"
    } else {
        "down"
    }
}

/// Open one sheet of the schematic `file` belongs to for changing: `sheet` names it by its
/// place in the hierarchy (Power, Power/Charger) or its file; without, `file` itself.
/// A schematic file's tree as KiCad writes it, keeping the layout of `base` where nothing changed.
pub fn kicad_text(root: &Sx, base: &str) -> String {
    form::as_kicad(root).write_like(base)
}

pub fn open(file: &Path, sheet: Option<&str>) -> Result<Doc, String> {
    let sch = schematic::load(file, false)?;
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let target = match sheet {
        Some(s) => {
            let hit = sch
                .sheets
                .iter()
                .find(|sh| sh.names.join("/") == s || sh.names.is_empty() && matches!(s, "/" | "(top)") || sh.names.last().is_some_and(|n| n == s) || sh.file.file_name().is_some_and(|f| f.to_string_lossy() == s))
                .ok_or_else(|| format!("{s}: no such sheet; {}", sch.sheets.iter().map(|sh| if sh.names.is_empty() { "(top)".to_string() } else { sh.names.join("/") }).collect::<Vec<_>>().join(", ")))?;
            hit.file.clone()
        }
        None => file.to_path_buf(),
    };
    let paths: Vec<String> = sch.sheets.iter().filter(|sh| canon(&sh.file) == canon(&target)).map(|sh| sh.path.clone()).collect();
    if paths.is_empty() {
        return Err(format!("{}: not a sheet of {}", target.display(), sch.root.display()));
    }
    let text = std::fs::read_to_string(&target).map_err(|e| format!("{}: {e}", target.display()))?;
    let root = Sx::parse(&text).map_err(|e| format!("{}: {e}", target.display()))?;
    let project = sch.root.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let project_dir = sch.root.parent().unwrap_or(Path::new(".")).to_path_buf();
    let style = schstyle::of(&sch.root)?;
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1) ^ (std::process::id() as u64) << 32;
    Ok(Doc { file: target, root, paths, project, project_dir, style, sch, base: text, rng: Rng::new(seed), said: vec![], refs: vec![], nets: vec![] })
}

impl Doc {
    pub fn save(&self) -> Result<(), String> {
        crate::changes::not_open(&self.file)?;
        std::fs::write(&self.file, self.written()).map_err(|e| format!("{}: {e}", self.file.display()))
    }

    /// The sheet's text as `save` writes it. What did not change keeps its layout, so that a small
    /// change makes a small diff.
    pub fn written(&self) -> String {
        let missing = self.dots_missing();
        if missing.is_empty() {
            return form::as_kicad(&self.root).write_like(&self.base);
        }
        // Every join of three or more lines gets its dot, whatever made it.
        let mut root = self.root.clone();
        if let Some(v) = root.items_mut() {
            let at = v.iter().position(|x| matches!(x.head(), "sheet_instances" | "symbol_instances" | "embedded_fonts")).unwrap_or(v.len());
            for (i, p) in missing.iter().enumerate() {
                v.insert(at + i, Sx::list("junction", vec![Sx::list("at", vec![Sx::num(p.0), Sx::num(p.1)]), Sx::list("diameter", vec![Sx::num(0.0)]), Sx::list("color", vec![Sx::num(0.0), Sx::num(0.0), Sx::num(0.0), Sx::num(0.0)]), Sx::list("uuid", vec![Sx::str(dot_uuid(&self.file, *p))])]));
            }
        }
        form::as_kicad(&root).write_like(&self.base)
    }

    /// The whole schematic as it will be when this sheet is written: its nets, and what is loose.
    pub fn now(&self) -> Result<schematic::Schematic, String> {
        schematic::load_over(&self.sch.root, false, Some((&self.file, &self.written())))
    }

    /// Write the sheet, unless the changes joined nets that were apart in `before` (a wire's end
    /// put on another wire runs them together, and KiCad's check does not say so): then nothing
    /// is written. `named` are the pins a connect was asked to move (REF.PIN), which go where
    /// they were told. Returns the schematic as it is now.
    pub fn save_apart(&self, before: &schematic::Schematic, named: &[String]) -> Result<schematic::Schematic, String> {
        let after = self.now()?;
        let sheet = before.sheets.iter().find(|s| s.path == self.paths[0]).map(|s| s.names.join("/")).unwrap_or_default();
        let faults: Vec<String> = schematic::joined(before, &after, &sheet, named).into_iter().filter(|f| !(!named.is_empty() && f.contains(" ended on "))).collect();
        if !faults.is_empty() {
            // Where it happens: what came touching what stood on one of the nets joined.
            let nets: Vec<String> = before.nets.iter().filter(|n| !n.is_empty() && faults.iter().any(|f| f.contains(n.as_str()))).cloned().collect();
            let at = schematic::touches(before, &after, &self.paths[0], &nets, 4);
            let at = if at.is_empty() { String::new() } else { format!(". Where: {}", at.join("; ")) };
            return Err(format!("this would join nets that were apart, so nothing was written: {}{at}", faults.join("; ")));
        }
        self.save()?;
        Ok(after)
    }

    /// Take the changes made so far in: the sheet is read again from its own text, as if it had
    /// been written and opened, so that the next change sees the nets as they are now. Nothing is
    /// written; `save` writes once at the end.
    pub fn settle(&mut self) -> Result<(), String> {
        let text = self.written();
        self.root = Sx::parse(&text).map_err(|e| format!("{}: {e}", self.file.display()))?;
        self.sch = schematic::load_over(&self.sch.root, false, Some((&self.file, &text)))?;
        self.base = text;
        Ok(())
    }

    /// One change of several: made, taken in, and what it did handed to `say`. A change that
    /// fails leaves the sheet as it was before it.
    pub fn step(&mut self, say: &dyn Fn(String), f: &mut dyn FnMut(&mut Doc) -> Result<(), String>) -> Result<(), String> {
        let before = self.root.clone();
        let told = self.said.len();
        if let Err(e) = f(self).and_then(|_| self.settle()) {
            self.root = before;
            self.said.truncate(told);
            return Err(e);
        }
        for s in self.said.drain(told..) {
            say(s);
        }
        Ok(())
    }

    fn uuid(&mut self) -> Sx {
        Sx::list("uuid", vec![Sx::str(self.rng.uuid())])
    }

    fn items(&self) -> &[Sx] {
        self.root.items()
    }

    /// An item as it is (a text from another sheet), put onto this sheet.
    pub fn push_item(&mut self, it: Sx) {
        self.push(it);
    }

    fn push(&mut self, it: Sx) {
        // Before the closing lists KiCad keeps at the end.
        let v = self.root.items_mut().unwrap();
        let at = v.iter().position(|x| matches!(x.head(), "sheet_instances" | "symbol_instances" | "embedded_fonts")).unwrap_or(v.len());
        v.insert(at, it);
    }

    fn lib(&self, name: &str) -> Option<&Sx> {
        self.root.child("lib_symbols")?.children("symbol").find(|s| s.text(1) == Some(name))
    }

    /// The reference and unit of a symbol on this sheet, for its first use.
    fn instance(&self, s: &Sx) -> (String, u32) {
        let inst = s.child("instances").into_iter().flat_map(|i| i.children("project")).flat_map(|p| p.children("path")).find(|p| p.text(1) == Some(self.paths[0].as_str()));
        let reference = inst.and_then(|p| p.child("reference")).and_then(|r| r.text(1)).or_else(|| prop(s, "Reference")).unwrap_or("?").to_string();
        let unit = s.child("unit").and_then(|u| u.f64(1)).unwrap_or(1.0) as u32;
        (reference, unit)
    }

    /// The reference a part goes by here (its first use's) for any reference it has: on a sheet
    /// used more than once each use names the same symbol differently (GitHub #21).
    pub fn first_ref(&self, spec: &str) -> String {
        for s in self.items().iter().filter(|s| s.head() == "symbol") {
            let named = s.child("instances").into_iter().flat_map(|i| i.children("project")).flat_map(|p| p.children("path")).filter(|p| p.text(1).is_some_and(|t| self.paths.iter().any(|q| q == t))).any(|p| p.child("reference").and_then(|r| r.text(1)) == Some(spec));
            if named {
                return self.instance(s).0;
            }
        }
        spec.to_string()
    }

    /// The word for a part not on this sheet: where it is, when it is on another.
    pub fn missing(&self, r: &str) -> String {
        let other = self.sch.sheets.iter().filter(|sh| !self.paths.contains(&sh.path)).find(|sh| sh.symbols.iter().any(|y| y.reference == r));
        match other {
            Some(sh) => format!("{r}: no such part on this sheet; it is on {} (--sheet {})", sh.file.file_name().unwrap_or_default().to_string_lossy(), sh.names.join("/")),
            None => format!("{r}: no such part on this sheet"),
        }
    }

    /// Every symbol on the sheet, with its pins on the page.
    pub fn placed(&self) -> Vec<Placed> {
        let mut out = Vec::new();
        for (i, s) in self.items().iter().enumerate() {
            if s.head() != "symbol" {
                continue;
            }
            let lib_id = s.child("lib_id").and_then(|l| l.text(1)).unwrap_or("").to_string();
            let lib_name = s.child("lib_name").and_then(|l| l.text(1)).unwrap_or(&lib_id).to_string();
            let Some(lib) = self.lib(&lib_name).or_else(|| self.lib(&lib_id)) else { continue };
            let (x, y, rot) = at3(s);
            let mirror = s.child("mirror").and_then(|m| m.text(1)).unwrap_or("");
            let place = Place { x, y, rot, mirror_x: mirror == "x", mirror_y: mirror == "y" };
            let (reference, unit) = self.instance(s);
            let style = s.child("convert").or_else(|| s.child("body_style")).and_then(|c| c.f64(1)).unwrap_or(1.0) as u32;
            let (bbox, pins) = shape(lib, unit, style, &place);
            out.push(Placed {
                item: i,
                reference,
                value: prop(s, "Value").unwrap_or("").to_string(),
                lib_id,
                unit,
                units: unit_count(lib),
                power: lib.child("power").is_some(),
                place,
                bbox,
                pins,
            });
        }
        out
    }

    /// What is drawn of each part that is not a supply symbol: its place among the items, its
    /// reference, the box of its body without the pins, and each pin's line with its number.
    pub fn drawings(&self) -> Vec<Drawing> {
        let mut out = Vec::new();
        for (i, s) in self.items().iter().enumerate() {
            if s.head() != "symbol" {
                continue;
            }
            let lib_id = s.child("lib_id").and_then(|l| l.text(1)).unwrap_or("").to_string();
            let lib_name = s.child("lib_name").and_then(|l| l.text(1)).unwrap_or(&lib_id).to_string();
            let Some(lib) = self.lib(&lib_name).or_else(|| self.lib(&lib_id)) else { continue };
            if lib.child("power").is_some() {
                continue;
            }
            let (x, y, rot) = at3(s);
            let mirror = s.child("mirror").and_then(|m| m.text(1)).unwrap_or("");
            let place = Place { x, y, rot, mirror_x: mirror == "x", mirror_y: mirror == "y" };
            let (reference, unit) = self.instance(s);
            let style = s.child("convert").or_else(|| s.child("body_style")).and_then(|c| c.f64(1)).unwrap_or(1.0) as u32;
            let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
            let mut pins = Vec::new();
            for u in units(lib, unit, style) {
                for it in u.items().iter().skip(1) {
                    if it.head() == "pin" {
                        let (px, py, pa) = at3(it);
                        let len = it.child("length").map(|l| num(l, 1)).unwrap_or(0.0);
                        let (c, sn) = (pa.to_radians().cos().round(), pa.to_radians().sin().round());
                        let number = it.child("number").and_then(|n| n.text(1)).unwrap_or("").to_string();
                        pins.push((number, place.map(px, py), place.map(px + len * c, py + len * sn)));
                    } else {
                        for p in item_points(it) {
                            let q = place.map(p.0, p.1);
                            bb = [bb[0].min(q.0), bb[1].min(q.1), bb[2].max(q.0), bb[3].max(q.1)];
                        }
                    }
                }
            }
            out.push(Drawing { item: i, reference, body: bb[0].is_finite().then_some(bb), pins });
        }
        out
    }

    /// References in use anywhere in the schematic.
    fn used_refs(&self) -> HashSet<String> {
        let mut used: HashSet<String> = self.sch.sheets.iter().flat_map(|sh| sh.symbols.iter().map(|y| y.reference.clone())).collect();
        used.extend(self.placed().into_iter().map(|p| p.reference));
        used
    }

    /// The next free reference with a prefix: R1, R2 … (#PWR01 for power symbols).
    fn next_ref(&self, prefix: &str, taken: &HashSet<String>) -> String {
        let prefix = prefix.trim_end_matches('?');
        let mut n = 1;
        loop {
            let r = if prefix.starts_with('#') { format!("{prefix}{n:02}") } else { format!("{prefix}{n}") };
            if !taken.contains(&r) {
                return r;
            }
            n += 1;
        }
    }

    // ------------------------------------------------------------ what is where

    /// Every point something connects at, with what: pins, wire ends, labels, flags, junctions.
    fn points(&self) -> HashMap<(i64, i64), Vec<String>> {
        let mut m: HashMap<(i64, i64), Vec<String>> = HashMap::new();
        for p in self.placed() {
            for q in &p.pins {
                m.entry(k(q.x, q.y)).or_default().push(format!("pin {}.{}", p.reference, q.number));
            }
        }
        for it in self.items() {
            match it.head() {
                "wire" | "bus" => {
                    for (x, y) in wire_pts(it) {
                        m.entry(k(x, y)).or_default().push("wire".into());
                    }
                }
                "label" | "global_label" | "hierarchical_label" => {
                    let (x, y, _) = at3(it);
                    m.entry(k(x, y)).or_default().push(format!("label {}", it.text(1).unwrap_or("")));
                }
                "no_connect" => {
                    let (x, y, _) = at3(it);
                    m.entry(k(x, y)).or_default().push("no-connect".into());
                }
                "junction" => {
                    let (x, y, _) = at3(it);
                    m.entry(k(x, y)).or_default().push("junction".into());
                }
                "sheet" => {
                    for p in it.children("pin") {
                        let (x, y, _) = at3(p);
                        m.entry(k(x, y)).or_default().push(format!("sheet pin {}", p.text(1).unwrap_or("")));
                    }
                }
                _ => {}
            }
        }
        m
    }

    /// The areas taken on the sheet: symbols with room for their labels, labels, sheets, text.
    fn taken(&self) -> Vec<[f64; 4]> {
        let mut v = Vec::new();
        for p in self.placed() {
            v.push(p.bbox);
        }
        for it in self.items() {
            match it.head() {
                "label" | "global_label" | "hierarchical_label" | "text" => {
                    let (x, y, a) = at3(it);
                    let w = label_len(it.text(1).unwrap_or(""));
                    let r = match a as i64 {
                        0 => [x, y - 1.5, x + w, y + 0.5],
                        180 => [x - w, y - 1.5, x, y + 0.5],
                        90 => [x - 1.5, y - w, x + 0.5, y],
                        _ => [x - 0.5, y, x + 1.5, y + w],
                    };
                    v.push(r);
                }
                "wire" => {
                    let p = wire_pts(it);
                    if p.len() == 2 {
                        v.push([p[0].0.min(p[1].0) - 0.5, p[0].1.min(p[1].1) - 0.5, p[0].0.max(p[1].0) + 0.5, p[0].1.max(p[1].1) + 0.5]);
                    }
                }
                "sheet" => {
                    let (x, y, _) = at3(it);
                    let s = it.child("size").map(|s| (num(s, 1), num(s, 2))).unwrap_or((0.0, 0.0));
                    v.push([x, y, x + s.0, y + s.1]);
                }
                _ => {}
            }
        }
        v
    }

    fn paper(&self) -> [f64; 2] {
        self.sch.sheets.iter().find(|s| s.path == self.paths[0]).map(|s| s.paper).unwrap_or([297.0, 210.0])
    }

    /// A free place for a shape (its box relative to where it stands), on the grid, inside the
    /// frame and clear of the title block: near a point when one is given, else the first free
    /// from the top left, along the way signals run.
    fn free_spot(&self, rel: [f64; 4], near: Option<Near>) -> Option<(f64, f64)> {
        self.free_spot_beside(rel, near, &[])
    }

    /// Whether a shape at (x, y) is clear of what the sheet has and of `more`, as free_spot
    /// would find it.
    pub(super) fn spot_is_free(&self, rel: [f64; 4], (x, y): (f64, f64), more: &[[f64; 4]]) -> bool {
        let room = self.style.spacing;
        let r = [x + rel[0], y + rel[1], x + rel[2], y + rel[3]];
        !self.taken().into_iter().chain(more.iter().copied()).any(|t| overlaps(&[t[0] - room, t[1] - room, t[2] + room, t[3] + room], &r))
    }

    /// free_spot, clear also of the boxes in `more`.
    pub(super) fn free_spot_beside(&self, rel: [f64; 4], near: Option<Near>, more: &[[f64; 4]]) -> Option<(f64, f64)> {
        let [w, h] = self.paper();
        let room = self.style.spacing;
        let taken: Vec<[f64; 4]> = self.taken().into_iter().chain(more.iter().copied()).map(|r| [r[0] - room, r[1] - room, r[2] + room, r[3] + room]).collect();
        let margin = 15.24;
        let title = [w - 12.7 - 115.0, h - 12.7 - 38.0, w, h];
        let step = 2.54;
        let mut best: Option<(f64, (f64, f64))> = None;
        let mut y = margin - rel[1];
        while y + rel[3] <= h - margin {
            let mut x = margin - rel[0];
            while x + rel[2] <= w - margin {
                let r = [x + rel[0], y + rel[1], x + rel[2], y + rel[3]];
                let clear = !taken.iter().any(|t| overlaps(t, &r)) && !overlaps(&title, &r);
                if clear {
                    let c = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
                    let score = match near {
                        Some(((nx, ny), dir)) => {
                            let d = ((c.0 - nx).powi(2) + (c.1 - ny).powi(2)).sqrt();
                            // Out from the pin is where its parts go.
                            let along = dir.map(|(dx, dy)| (c.0 - nx) * dx + (c.1 - ny) * dy).unwrap_or(0.0);
                            d - if along > 0.0 { 0.5 * along.min(d) } else { 0.0 }
                        }
                        None => {
                            if self.style.flow == "down" {
                                x * 1000.0 + y
                            } else {
                                // Rows a part's height apart, left to right in each.
                                (y / 25.4).floor() * 100000.0 + x
                            }
                        }
                    };
                    if best.is_none_or(|b| score < b.0) {
                        best = Some((score, (x, y)));
                    }
                }
                x += step;
            }
            y += step;
        }
        best.map(|(_, (x, y))| (snap(x), snap(y)))
    }

    // ------------------------------------------------------------ pins by name

    /// The pins named, as `save_apart` knows them: the part's reference here and the pin's
    /// number, whatever they were named by (U1.PA9 is U1.30), and the words as given.
    pub fn pin_numbers(&self, specs: &[String]) -> Vec<String> {
        let mut v: Vec<String> = specs.to_vec();
        v.extend(specs.iter().filter_map(|s| self.pins_of(s).ok()).flatten().map(|(p, q)| format!("{}.{}", p.reference, q.number)));
        // The pins wired to one of them on a net with no name of its own go where it goes: a
        // wire is that they are one net, whatever name it is given.
        if let Some(sh) = self.sch.sheets.iter().find(|s| s.path == self.paths[0]) {
            let net_of = |pin: &String| sh.symbols.iter().find_map(|y| y.pins.iter().find(|q| &format!("{}.{}", y.reference, q.number) == pin).map(|q| q.net)).filter(|n| *n != 0);
            let unnamed: Vec<usize> = v.iter().filter_map(net_of).filter(|n| self.sch.nets.get(*n).is_some_and(|name| name.starts_with("Net-("))).collect();
            v.extend(sh.symbols.iter().filter(|y| !y.power).flat_map(|y| y.pins.iter().filter(|q| unnamed.contains(&q.net)).map(|q| format!("{}.{}", y.reference, q.number)).collect::<Vec<_>>()));
        }
        v.sort();
        v.dedup();
        v
    }

    /// Pins named REF.PIN: by number, else by name (every pin of that name: U1.GND is all of them).
    pub fn pins_of(&self, spec: &str) -> Result<Vec<(Placed, PinAt)>, String> {
        let (r, p) = spec.split_once('.').ok_or_else(|| format!("{spec}: a pin is REF.PIN, as U1.12 or U1.PA9"))?;
        let r = &self.first_ref(r);
        let placed: Vec<Placed> = self.placed().into_iter().filter(|x| &x.reference == r).collect();
        if placed.is_empty() {
            return Err(format!("{r}: no such part on {}", self.file.file_name().unwrap_or_default().to_string_lossy()));
        }
        let mut hits: Vec<(Placed, PinAt)> = Vec::new();
        for x in &placed {
            for q in &x.pins {
                if q.number == p {
                    hits.push((x.clone(), q.clone()));
                }
            }
        }
        if hits.is_empty() {
            for x in &placed {
                for q in &x.pins {
                    if q.name.eq_ignore_ascii_case(p) || q.name.split('/').any(|n| n.eq_ignore_ascii_case(p)) {
                        hits.push((x.clone(), q.clone()));
                    }
                }
            }
        }
        if hits.is_empty() {
            let all: Vec<String> = placed.iter().flat_map(|x| x.pins.iter().map(|q| if q.name.is_empty() || q.name == "~" { q.number.clone() } else { format!("{} {}", q.number, q.name) })).collect();
            let units = placed[0].units;
            let more = if units as usize > placed.len() { format!(" (only {} of its {units} units are on the sheet: pcbcraft schematic add … --unit N)", placed.len()) } else { String::new() };
            return Err(format!("{spec}: no such pin{more}; {r} has {}", all.join(", ")));
        }
        // Pins drawn on one spot are one pin.
        let mut seen = HashSet::new();
        hits.retain(|(_, q)| seen.insert(k(q.x, q.y)));
        Ok(hits)
    }

    /// The net a pin is on now, by its label's name; None when it has none or is unnamed.
    /// The name a pin's net goes by on this sheet: a label of this sheet on it, else a global or
    /// supply name. A name from another sheet (its path in front) is no name to label by here: a
    /// label of it would be a new net on this sheet.
    /// A label left joined to nothing at (x, y) takes the place of another label of the same text
    /// that is joined (at `to`), which goes: one label where there were two, the left one's kind
    /// (a hierarchical label keeps the sheet's pin) with the joined one's place and turn.
    pub fn adopt_label(&mut self, text: &str, from: (f64, f64), to: (f64, f64)) -> bool {
        let heads = ["label", "global_label", "hierarchical_label"];
        let at_of = |x: &Sx| x.child("at").map(|a| (a.f64(1).unwrap_or(0.0), a.f64(2).unwrap_or(0.0), a.f64(3).unwrap_or(0.0)));
        let same = |a: (f64, f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01;
        let items = self.root.items();
        let Some(left) = items.iter().position(|x| heads.contains(&x.head()) && x.text(1) == Some(text) && at_of(x).is_some_and(|a| same(a, from))) else { return false };
        let Some(joined) = items.iter().position(|x| x.head() == "label" && x.text(1) == Some(text) && at_of(x).is_some_and(|a| same(a, to))) else { return false };
        let (x, y, a) = at_of(&items[joined]).unwrap();
        let v = self.root.items_mut().unwrap();
        if let Some(it) = v[left].items_mut() {
            for c in it.iter_mut() {
                if c.head() == "at" {
                    *c = at(x, y, a);
                }
            }
        }
        // A hierarchical label points the other way round from a plain one at the same stub.
        v.remove(joined);
        self.said.push(format!("label      {text}: the sheet's own label moved onto the new join"));
        true
    }

    /// The name a pin's net goes by on this sheet, as `connect` would label it.
    pub fn net_name_of(&self, reference: &str, number: &str) -> Option<String> {
        self.named_net(reference, number)
    }

    /// The name the project's board gives the pins' net, as the label on this sheet would read
    /// (`/TDT/TDT_MIX` is `TDT_MIX`): a net cut and joined again keeps the name it had, and the
    /// board's copper stays on it. None when the board has no name for it or the pins disagree.
    fn board_name(&self, pins: &[(Placed, PinAt)]) -> Option<String> {
        let path = self.project_dir.join(format!("{}.kicad_pcb", self.project));
        let (b, _) = crate::kicad::load(&path).ok()?;
        let mut found: Option<String> = None;
        for (p, q) in pins {
            let Some(part) = b.parts.iter().find(|x| x.refdes == p.reference) else { continue };
            let Some(pad) = part.pads.iter().find(|x| x.name == q.number && x.net > 0) else { continue };
            let n = b.nets.get(pad.net)?;
            if n.starts_with("Net-(") || n.starts_with("unconnected-") || n.is_empty() {
                return None;
            }
            let short = n.rsplit('/').next().unwrap_or(n).to_string();
            match &found {
                Some(f) if *f != short => return None,
                _ => found = Some(short),
            }
        }
        found
    }

    fn named_net(&self, reference: &str, number: &str) -> Option<String> {
        let sh = self.sch.sheets.iter().find(|s| s.path == self.paths[0])?;
        let y = sh.symbols.iter().find(|y| y.reference == reference && y.pins.iter().any(|q| q.number == number))?;
        let q = y.pins.iter().find(|q| q.number == number)?;
        if q.net == 0 {
            return None;
        }
        let mut here: Vec<&crate::schematic::Label> = sh.labels.iter().filter(|l| l.net == q.net).collect();
        here.sort_by_key(|l| (l.kind != "global", l.kind != "local", l.text.clone()));
        if let Some(l) = here.first() {
            return Some(l.text.clone());
        }
        let n = self.sch.nets.get(q.net)?;
        if n.starts_with("Net-(") || n.starts_with("unconnected-") || n.contains('/') {
            None
        } else {
            Some(n.clone())
        }
    }

    // ------------------------------------------------------------ adding

    /// Put a library symbol on the sheet. All its units unless one is asked for.
    pub fn add(&mut self, id: &str, o: &AddOptions) -> Result<String, String> {
        let lib = match self.lib(id) {
            Some(l) => l.clone(),
            None => {
                let l = library_symbol(&self.project_dir, id)?;
                let ls = self.root.child_mut("lib_symbols");
                match ls {
                    Some(ls) => ls.items_mut().unwrap().push(l.clone()),
                    None => {
                        let v = self.root.items_mut().unwrap();
                        let at = v.iter().position(|x| x.head() == "symbol" || x.head() == "wire").unwrap_or(v.len());
                        v.insert(at, Sx::list("lib_symbols", vec![l.clone()]));
                    }
                }
                l
            }
        };
        let power = lib.child("power").is_some();
        let lib_ref = prop(&lib, "Reference").unwrap_or("U").to_string();
        let taken = self.used_refs();
        let reference = match &o.reference {
            // TP70+: the first free number from 70 on, a series of its own (a panel's boards
            // each keep to theirs).
            Some(r) if r.ends_with('+') => {
                let r = &r[..r.len() - 1];
                let digits = r.len() - r.chars().rev().take_while(|c| c.is_ascii_digit()).count();
                let (prefix, from) = r.split_at(digits);
                let mut n: u64 = from.parse().map_err(|_| format!("--ref {r}+: a prefix and a number to count from, like TP70+"))?;
                loop {
                    let t = format!("{prefix}{n}");
                    if !taken.contains(&t) {
                        break t;
                    }
                    n += 1;
                }
            }
            Some(r) => {
                if taken.contains(r) {
                    return Err(format!("{r} is taken already"));
                }
                r.clone()
            }
            None => self.next_ref(if power { "#PWR" } else { &lib_ref }, &taken),
        };
        let all_units = unit_count(&lib);
        let units: Vec<u32> = match o.unit {
            Some(u) if u >= 1 && u <= all_units => vec![u],
            Some(u) => return Err(format!("{id} has units 1 to {all_units}, not {u}")),
            None => (1..=all_units).collect(),
        };
        let mut x_next: Option<(f64, f64)> = None;
        for (n, u) in units.iter().enumerate() {
            let place0 = Place { x: 0.0, y: 0.0, rot: o.rot, mirror_x: o.mirror == Some('x'), mirror_y: o.mirror == Some('y') };
            let (rel, pins) = shape(&lib, *u, 1, &place0);
            // Room for the stubs and labels its pins will take.
            let label_room = self.style.stub + 6.35;
            let mut room = rel;
            for q in &pins {
                match way(q.out) {
                    "left" => room[0] = room[0].min(q.x - label_room),
                    "right" => room[2] = room[2].max(q.x + label_room),
                    "up" => room[1] = room[1].min(q.y - label_room),
                    _ => room[3] = room[3].max(q.y + label_room),
                }
            }
            let (x, y) = match (o.at, n, x_next) {
                (Some(p), 0, _) => (snap(p.0), snap(p.1)),
                (Some(_), _, Some(p)) => p,
                _ => {
                    let near = match &o.near {
                        Some(spec) => Some(self.near_point(spec)?),
                        None => x_next.map(|p| (p, Some((1.0, 0.0)))),
                    };
                    self.free_spot(room, near).ok_or("no free room on the sheet for it: give --at X,Y, or a larger paper (pcbcraft schematic page FILE --paper A3)")?
                }
            };
            let place = Place { x, y, ..place0 };
            let item = self.symbol_item(&lib, id, &place, *u, &reference, o)?;
            self.push(item);
            x_next = Some((snap(x + room[2] - room[0] + self.style.spacing), y));
            let pins_here = shape(&lib, *u, 1, &place).1;
            let unit_word = if units.len() > 1 { format!(" unit {u}") } else { String::new() };
            self.said.push(format!("added      {reference}{unit_word} {id} at ({}, {}), {} pins", fmt(x), fmt(y), pins_here.len()));
        }
        // A small part's reference and value level beside it, clear of what is there.
        let said = self.said.len();
        self.settle_fields_of(std::slice::from_ref(&reference), true);
        self.said.truncate(said);
        self.refs.push(reference.clone());
        Ok(reference)
    }

    /// A point to place near: a pin (and its way out) or a part's middle.
    fn near_point(&self, spec: &str) -> Result<Near, String> {
        if spec.contains('.') {
            let p = self.pins_of(spec)?;
            let (_, q) = &p[0];
            return Ok(((q.x, q.y), Some(q.out)));
        }
        if let Some((x, y)) = spec.split_once(',').and_then(|(a, b)| Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?))) {
            return Ok(((x, y), None));
        }
        let spec = &self.first_ref(spec);
        let p = self.placed().into_iter().find(|p| &p.reference == spec).ok_or_else(|| format!("{spec}: no such part on this sheet"))?;
        Ok((((p.bbox[0] + p.bbox[2]) / 2.0, (p.bbox[1] + p.bbox[3]) / 2.0), None))
    }

    fn symbol_item(&mut self, lib: &Sx, id: &str, place: &Place, unit: u32, reference: &str, o: &AddOptions) -> Result<Sx, String> {
        let mut v = vec![Sx::atom("symbol"), Sx::list("lib_id", vec![Sx::str(id)]), at(place.x, place.y, place.rot)];
        if place.mirror_x {
            v.push(Sx::list("mirror", vec![Sx::atom("x")]));
        }
        if place.mirror_y {
            v.push(Sx::list("mirror", vec![Sx::atom("y")]));
        }
        let power = lib.child("power").is_some();
        v.push(Sx::list("unit", vec![Sx::num(unit as f64)]));
        v.push(Sx::list("exclude_from_sim", vec![yes_no(false)]));
        // As the library has it; a power symbol is neither.
        let lib_flag = |k: &str| lib.child(k).and_then(|f| f.text(1)).map(|t| t == "yes");
        // A test point is a pad of the board, nothing to buy, though KiCad's library lists it.
        let point = id.rsplit(':').next().is_some_and(|n| n.starts_with("TestPoint"));
        v.push(Sx::list("in_bom", vec![yes_no(lib_flag("in_bom").unwrap_or(!power) && !power && !point)]));
        v.push(Sx::list("on_board", vec![yes_no(lib_flag("on_board").unwrap_or(!power) && !power)]));
        v.push(Sx::list("dnp", vec![yes_no(o.dnp)]));
        v.push(self.uuid());
        let mut props: Vec<(String, String, (f64, f64), bool)> = Vec::new();
        // A private property is the library's own note: it stays there.
        for p in lib.children("property").filter(|p| !p.is_private()) {
            let name = p.prop_name().unwrap_or("").to_string();
            if name.starts_with("ki_") {
                continue;
            }
            let mut val = p.prop_value().unwrap_or("").to_string();
            match name.as_str() {
                "Reference" => val = reference.to_string(),
                "Value" => {
                    if let Some(x) = &o.value {
                        val = x.clone();
                    }
                }
                "Footprint" => {
                    if let Some(x) = &o.footprint {
                        val = x.clone();
                    }
                }
                _ => {}
            }
            let (lx, ly, _) = at3(p);
            let pos = place.map(lx, ly);
            let hide = schematic::hidden(p) || power && name == "Reference";
            props.push((name, val, pos, hide));
        }
        for (k2, val) in &o.fields {
            match props.iter_mut().find(|p| &p.0 == k2) {
                Some(p) => p.1 = val.clone(),
                None => props.push((k2.clone(), val.clone(), (place.x, place.y), true)),
            }
        }
        if let Some(f) = &o.footprint {
            if !props.iter().any(|p| p.0 == "Footprint") {
                props.push(("Footprint".into(), f.clone(), (place.x, place.y), true));
            }
        }
        for (name, val, pos, hide) in props {
            v.push(Sx::list("property", vec![Sx::str(name), Sx::str(val), at(snap_text(pos.0), snap_text(pos.1), 0.0), effects(&[], hide)]));
        }
        let mut numbers: Vec<String> = Vec::new();
        for u in units(lib, unit, 1) {
            for it in u.children("pin") {
                if let Some(n) = it.child("number").and_then(|n| n.text(1)) {
                    if !numbers.contains(&n.to_string()) {
                        numbers.push(n.to_string());
                    }
                }
            }
        }
        // KiCad lists with each unit the pins of the whole part: this unit's first, then the rest.
        for it in lib.children("symbol").flat_map(|u| u.children("pin")) {
            if let Some(n) = it.child("number").and_then(|n| n.text(1)) {
                if !numbers.contains(&n.to_string()) {
                    numbers.push(n.to_string());
                }
            }
        }
        for n in numbers {
            let u = self.uuid();
            v.push(Sx::list("pin", vec![Sx::str(n), u]));
        }
        let taken = self.used_refs();
        let mut paths = Vec::new();
        for (i, p) in self.paths.iter().enumerate() {
            // A sheet used twice: the second use numbered on from the first.
            let r = if i == 0 { reference.to_string() } else { self.next_ref(reference.trim_end_matches(|c: char| c.is_ascii_digit()), &taken) };
            paths.push(Sx::list("path", vec![Sx::str(p.as_str()), Sx::list("reference", vec![Sx::str(r)]), Sx::list("unit", vec![Sx::num(unit as f64)])]));
        }
        let mut proj = vec![Sx::atom("project"), Sx::str(self.project.as_str())];
        proj.extend(paths);
        v.push(Sx::list("instances", vec![Sx::List(proj)]));
        Ok(Sx::List(v))
    }

    // ------------------------------------------------------------ joining

    /// Join pins on one net, as the style says: labels, wires, or wires for the near ones.
    pub fn connect(&mut self, specs: &[String], net: Option<&str>, how: Option<&str>, via: &[P]) -> Result<(), String> {
        let id = |it: &Sx| it.child("uuid").and_then(|u| u.text(1)).unwrap_or("").to_string();
        let drawn = |it: &Sx| matches!(it.head(), "wire" | "label" | "global_label" | "hierarchical_label" | "junction");
        let before: HashSet<String> = self.items().iter().filter(|it| drawn(it)).map(id).collect();
        self.connect_inner(specs, net, how, via)?;
        // The texts of small parts that the new wires and names came to lie on move clear, and
        // so do those of the parts joined.
        let line = |a: P, b: P| [a.0.min(b.0) - 0.3, a.1.min(b.1) - 0.3, a.0.max(b.0) + 0.3, a.1.max(b.1) + 0.3];
        let mut new: Vec<[f64; 4]> = Vec::new();
        for it in self.items().iter().filter(|it| drawn(it) && !before.contains(&id(it))) {
            match it.head() {
                "wire" => new.extend(wire_pts(it).windows(2).map(|s| line(s[0], s[1]))),
                "junction" => {}
                _ => new.push(label_box(it)),
            }
        }
        let named: Vec<String> = specs.iter().map(|s| self.first_ref(s.split('.').next().unwrap_or(s))).collect();
        let mut items: Vec<usize> = Vec::new();
        for p in self.placed().into_iter().filter(|p| !p.power) {
            if named.contains(&p.reference) || self.shown(&self.items()[p.item]).iter().any(|f| new.iter().any(|n| overlaps(&f.bbox, n))) {
                items.push(p.item);
            }
        }
        self.settle_fields(&items, false);
        Ok(())
    }

    fn connect_inner(&mut self, specs: &[String], net: Option<&str>, how: Option<&str>, via: &[P]) -> Result<(), String> {
        let mut pins: Vec<(Placed, PinAt)> = Vec::new();
        for s in specs {
            pins.extend(self.pins_of(s)?);
        }
        if pins.is_empty() {
            return Err("which pins? pcbcraft schematic connect FILE U1.PA9 R5.1 --net LED_DRV".into());
        }
        // Points to run by: a wire, from the first pin to the second.
        if !via.is_empty() {
            if pins.len() > 2 {
                return Err(format!("--via takes two pins, and the wire runs from the first by the points to the second; or one pin and --net NAME, and the name stands at the last point: {} given", pins.len()));
            }
            if how.is_some_and(|h| h != "wires") {
                return Err("--via says where a wire runs: leave --as out, or --as wires".into());
            }
        }
        let how = if via.is_empty() { how } else { Some("wires") };
        // The name: the one asked, else the one a pin has already.
        let had: Vec<String> = pins.iter().filter_map(|(p, q)| self.named_net(&p.reference, &q.number)).collect();
        let resolved = match net {
            Some(n) => Some(self.net_for(n)?),
            None => None,
        };
        let net = resolved.as_deref();
        if let Some(n) = net {
            if let Some(o) = had.iter().find(|h| h.as_str() != n) {
                return Err(format!("a pin is on {o} already: joining it to {n} would make one net of two. pcbcraft schematic disconnect it first"));
            }
        }
        if net.is_none() {
            if let Some(o) = had.iter().find(|h| *h != &had[0]) {
                return Err(format!("the pins are on {} and {o} already: joining them would make one net of two. pcbcraft schematic disconnect one first", had[0]));
            }
        }
        // Pins with no name on the sheet (cut a moment ago) take the one the board has for them.
        let from_board = if net.is_none() && had.is_empty() { self.board_name(&pins) } else { None };
        if let Some(n) = &from_board {
            self.said.push(format!("note       the board has these pins on {n}: the net keeps that name"));
        }
        let name: Option<String> = net.map(|s| s.to_string()).or_else(|| had.first().cloned()).or(from_board);
        // One pin and points to run by: a wire out to the last point, and the name there.
        if !via.is_empty() && pins.len() == 1 {
            let n = name.ok_or("one pin with --via puts a name at the end of a wire: --net NAME says which")?;
            if self.is_power(&n) && !self.label_here(&n) && self.has_power_symbol(&n) && self.style.power == "symbols" {
                return Err(format!("{n} is a supply, drawn by its symbol at the pin: leave --via out"));
            }
            // A port of the name that stands joined to nothing is the one that moves there.
            let parked = self.loose_port(&n).map(|i| self.root.items_mut().unwrap().remove(i));
            let (e, d) = self.wire_via(&pins, via)?;
            let global = self.style.labels == "global" || self.on_other_sheets(&n) || self.style.power == "labels" && self.is_power(&n);
            let l = match parked {
                Some(mut port) => {
                    let angle = self.level_if_clear(&n, e, angle_of(d), label_size(&port));
                    turn_label(&mut port, e, angle);
                    port
                }
                None => self.label(&n, e, d, global),
            };
            self.push(l);
            self.said.push(format!("label      {n} at ({}, {}), at the end of the wire", fmt(e.0), fmt(e.1)));
            self.one_name(&pins[0].1, &n);
            self.nets.push(n);
            return Ok(());
        }
        let how_asked = how;
        let how = how.unwrap_or(&self.style.connect).to_string();
        // A supply by its symbol, unless the name is a label on this sheet: a symbol of it would
        // be a net apart from the one the label carries down the hierarchy.
        // Only a name KiCad has a power symbol for: a made-up supply (VDD_U3) is a label, local
        // or global as the style and the other sheets say.
        let power_name = name.as_deref().filter(|n| self.is_power(n) && !self.label_here(n) && self.has_power_symbol(n));
        if let Some(pn) = power_name {
            if self.style.power == "symbols" && how != "wires" {
                // Pins side by side on one edge share a rail and one symbol.
                for g in side_by_side(&pins) {
                    if g.len() == 1 || !self.power_rail(&g, pn)? {
                        for (p, q) in &g {
                            self.power_at(p, q, pn)?;
                        }
                    }
                }
                self.nets.push(pn.to_string());
                return Ok(());
            }
        }
        let wired = match how.as_str() {
            "labels" => false,
            "wires" => true,
            _ => {
                // Mixed: wires when every pin is near another, or when there is no name to label by.
                pins.len() >= 2 && name.is_none() || pins.len() >= 2 && pins.iter().all(|(_, a)| pins.iter().any(|(_, b)| !std::ptr::eq(a, b) && (a.x - b.x).abs() + (a.y - b.y).abs() <= self.style.wire_max))
            }
        };
        if wired && pins.len() >= 2 {
            // Wires asked for by name may cross when there is no way round; otherwise a pin no
            // clear wire reaches gets a label.
            // A port of the name that stands joined to nothing is where the net is led to: off
            // the sheet while the pins are wired, so that a wire may pass its place.
            let mut parked = name.as_ref().and_then(|n| self.loose_port(n)).map(|i| self.root.items_mut().unwrap().remove(i));
            let left = if via.is_empty() {
                self.wire_up(&pins, how_asked == Some("wires"))?
            } else {
                self.wire_via(&pins, via)?;
                Vec::new()
            };
            if left.is_empty() {
                if let Some(n) = &name {
                    if let Some(port) = parked.take() {
                        // Led to the port when the net was named; else the port waits.
                        self.wire_to_port(&pins[0], port, net.is_some())?;
                    } else if let Some(pn) = power_name.filter(|_| self.style.power == "symbols") {
                        // A supply is named by its symbol, not by a label beside one.
                        let (p, q) = &pins[0];
                        self.power_at(p, q, pn)?;
                    } else if (had.is_empty() || net.is_some() && !had.iter().any(|h| h == n)) && !self.label_on_wire(&pins, n) {
                        // A wire with a name keeps it: one label on it, where there is clear
                        // room on the wire, else at the first pin.
                        let (p, q) = &pins[0];
                        self.label_at_stub(p, q, n)?;
                        self.said.push(format!("note       {n}: no clear place for the name on its wire, it lies over something (pcbcraft schematic check tells what): parts further apart make room"));
                    }
                    self.one_name(&pins[0].1, n);
                    self.nets.push(n.clone());
                }
                return Ok(());
            }
            if let Some(port) = parked.take() {
                self.push(port);
            }
            // Wires asked for and no wire reaches: nothing is changed, so no label stands in
            // where a wire was asked.
            if how_asked == Some("wires") {
                let which: Vec<String> = left.iter().map(|(p, q)| format!("{}.{}", p.reference, q.number)).collect();
                return Err(format!(
                    "no wire reaches {} without crossing something: nothing changed. --as mixed joins those by a label, or move the parts nearer",
                    which.join(" ")
                ));
            }
            // Those no wire could reach get labels, all of them on one name; a made-up name is
            // one no net has yet.
            let n = match name.clone() {
                Some(n) => n,
                None => {
                    let base = format!("{}_{}", pins[0].0.reference, pins[0].1.name.replace(['/', '~', '{', '}'], ""));
                    let taken = |t: &str| self.sch.sheets.iter().any(|s| s.labels.iter().any(|l| l.text == t)) || self.sch.nets.iter().any(|n| n.rsplit('/').next() == Some(t));
                    let mut n = base.clone();
                    let mut i = 2;
                    while taken(&n) {
                        n = format!("{base}_{i}");
                        i += 1;
                    }
                    n
                }
            };
            self.said.push(format!("note       {} pin(s) could not be reached by a wire without crossing something: joined by the label {n}", left.len()));
            let (p0, q0) = &pins[0];
            self.label_at_stub(p0, q0, &n)?;
            for (p, q) in left {
                self.label_at_stub(&p, &q, &n)?;
            }
            self.nets.push(n);
            return Ok(());
        }
        let n = name.ok_or("labels need a name: --net NAME (one that says what the signal is)")?;
        // One pin, and the name's port stands joined to nothing: a wire to the port.
        if pins.len() == 1 && how_asked != Some("labels") {
            if let Some(i) = self.loose_port(&n) {
                let port = self.root.items_mut().unwrap().remove(i);
                self.wire_to_port(&pins[0], port, true)?;
                self.one_name(&pins[0].1, &n);
                self.nets.push(n);
                return Ok(());
            }
        }
        for (p, q) in &pins {
            // A pin whose wires reach the name already (a port given its place, a label on the
            // line) is on the net: a second one would only stand beside the first.
            if self.named_on_wires(q, &n) {
                self.said.push(format!("label      {}.{} is on {n} already by its wires", p.reference, pin_word(q)));
                continue;
            }
            self.label_at_stub(p, q, &n)?;
            self.one_name(q, &n);
        }
        self.nets.push(n);
        Ok(())
    }

    /// Whether the wires that lead from a pin reach a label or a port of `name`.
    fn named_on_wires(&self, q: &PinAt, name: &str) -> bool {
        let segs = self.wire_segs();
        let led = wired_from(&segs, &[(q.x, q.y)]);
        if !led.iter().any(|l| *l) {
            return false;
        }
        let on_led = |p: P| k(p.0, p.1) == k(q.x, q.y) || segs.iter().zip(&led).any(|((a, b), l)| *l && on_segment(p, *a, *b));
        self.items().iter().filter(|it| matches!(it.head(), "label" | "hierarchical_label" | "global_label") && it.text(1) == Some(name)).any(|it| {
            let (x, y, _) = at3(it);
            on_led((x, y))
        })
    }

    /// A port of `name` on this sheet with nothing at it: no pin, no wire, no other label.
    fn loose_port(&self, name: &str) -> Option<usize> {
        let pts = self.points();
        let segs = self.wire_segs();
        self.items().iter().position(|l| {
            let (x, y, _) = at3(l);
            l.head() == "hierarchical_label" && l.text(1) == Some(name) && pts.get(&k(x, y)).is_some_and(|v| v.len() == 1) && !segs.iter().any(|(a, b)| on_segment((x, y), *a, *b))
        })
    }

    /// A port taken off the sheet is put back where it stood, with a wire to it from the pin
    /// (or from the wires the pin has), and turned to read on from the wire. Standing on the
    /// pin's wires already, it is only put back; and so it is, with a word on how to lead the
    /// net to it, when no wire `must` be drawn.
    fn wire_to_port(&mut self, pin: &(Placed, PinAt), mut port: Sx, must: bool) -> Result<(), String> {
        let (x, y, a) = at3(&port);
        let name = port.text(1).unwrap_or("").to_string();
        let segs = self.wire_segs();
        let led = wired_from(&segs, &[(pin.1.x, pin.1.y)]);
        let on = segs.iter().zip(&led).any(|((a, b), l)| *l && on_segment((x, y), *a, *b));
        let angle = if on || k(x, y) == k(pin.1.x, pin.1.y) {
            // At the end of one wire it reads on from the wire; elsewhere as it was turned.
            let ends: Vec<P> = segs.iter().zip(&led).filter(|(_, l)| **l).filter_map(|((a, b), _)| if k(a.0, a.1) == k(x, y) { Some(*b) } else if k(b.0, b.1) == k(x, y) { Some(*a) } else { None }).collect();
            let middle = segs.iter().any(|(a, b)| on_segment((x, y), *a, *b) && k(a.0, a.1) != k(x, y) && k(b.0, b.1) != k(x, y));
            match ends.as_slice() {
                [far] if !middle => {
                    let len = ((x - far.0).abs() + (y - far.1).abs()).max(0.001);
                    angle_of(((x - far.0) / len, (y - far.1) / len))
                }
                _ => a,
            }
        } else if !must {
            self.push(port);
            self.said.push(format!("note       the port {name} stands at ({}, {}) with nothing at it yet: pcbcraft schematic connect FILE PIN --net {name} draws the wire to it from that pin's wires", fmt(x), fmt(y)));
            return Ok(());
        } else {
            // From behind it when there is a way, so that it reads on as it was turned; else
            // from wherever a wire reaches it, and it is turned to the wire.
            let reads = match a.round() as i64 {
                0 => (1.0, 0.0),
                180 => (-1.0, 0.0),
                90 => (0.0, -1.0),
                _ => (0.0, 1.0),
            };
            // A way round to come from behind is taken only when it is short: a port given a place
            // and no turn is turned to the wire rather than the wire led round it.
            let behind = (x - reads.0 * GRID, y - reads.1 * GRID);
            let (root, said) = (self.root.clone(), self.said.len());
            let drawn = |d: &Self| {
                let segs = d.wire_segs();
                segs.iter().map(|(a, b)| (a.0 - b.0).abs() + (a.1 - b.1).abs()).sum::<f64>() + segs.len() as f64 * GRID
            };
            let before = drawn(self);
            let round = match self.wire_via(std::slice::from_ref(pin), &[behind, (x, y)]) {
                Ok((_, d)) if (angle_of(d) - a).abs() < 1.0 => Some((self.root.clone(), self.said.clone(), drawn(self) - before)),
                _ => None,
            };
            self.root = root.clone();
            self.said.truncate(said);
            let straight = self.wire_via(std::slice::from_ref(pin), &[(x, y)]).map(|(_, d)| (d, drawn(self) - before));
            match (round, straight) {
                (Some((r, n, cost)), Ok((_, c))) if cost <= c + 2.0 * GRID => {
                    (self.root, self.said) = (r, n);
                    a
                }
                (_, Ok((d, _))) => angle_of(d),
                (Some((r, n, _)), Err(_)) => {
                    (self.root, self.said) = (r, n);
                    a
                }
                (None, Err(e)) => return Err(format!("the port {name} stands at ({}, {}), and {e}", fmt(x), fmt(y))),
            }
        };
        let angle = self.level_if_clear(&name, (x, y), angle, label_size(&port));
        turn_label(&mut port, (x, y), angle);
        self.push(port);
        self.said.push(format!("label      {}.{} → the port {name} at ({}, {})", pin.0.reference, pin_word(&pin.1), fmt(x), fmt(y)));
        Ok(())
    }

    /// A port's name reads level: one that would stand upright at the end of an upright wire is
    /// turned level, to the right or else to the left, where its frame lies on nothing there.
    fn level_if_clear(&self, name: &str, e: P, angle: f64, size: f64) -> f64 {
        self.level_if_clear_as(name, e, angle, size, true)
    }

    /// The same for a name drawn framed (a port, a global label) or plain.
    fn level_if_clear_as(&self, name: &str, e: P, angle: f64, size: f64, framed: bool) -> f64 {
        if (angle.round() as i64).rem_euclid(180) != 90 {
            return angle;
        }
        let mut taken: Vec<[f64; 4]> = self.label_rooms().into_iter().map(|x| x.1).collect();
        taken.extend(self.placed().iter().map(|x| x.bbox));
        taken.extend(self.field_boxes(&[]));
        let segs = self.wire_segs();
        for level in [0.0, 180.0] {
            let r = label_room(framed, name, e, level, size);
            let r = [r[0] + 0.3, r[1] + 0.15, r[2] - 0.3, r[3] - 0.15];
            if !taken.iter().any(|t| overlaps(&r, t)) && !segs.iter().any(|(a, b)| check::inside(*a, *b, &r).is_some()) {
                return level;
            }
        }
        angle
    }

    /// One name on one run of wire: ports as `one_port` has it, and of plain labels of `name`
    /// those that stand at the end of a stub of their own go when the wire carries the name
    /// elsewhere (the label a flag or a part brought with it, once it is wired in).
    fn one_name(&mut self, q: &PinAt, name: &str) {
        self.one_port(q, name);
        loop {
            let segs = self.wire_segs();
            let led = wired_from(&segs, &[(q.x, q.y)]);
            let pts = self.points();
            let on_led = |p: P| k(p.0, p.1) == k(q.x, q.y) || segs.iter().zip(&led).any(|((a, b), l)| *l && on_segment(p, *a, *b));
            let found: Vec<(usize, P)> = self.items().iter().enumerate().filter(|(_, it)| it.head() == "label" && it.text(1) == Some(name)).map(|(i, it)| (i, (at3(it).0, at3(it).1))).filter(|(_, p)| on_led(*p)).collect();
            if found.len() < 2 {
                return;
            }
            // At the end of a stub: one wire ends there, none passes, and nothing else is there.
            let stub_end = |p: &P| pts.get(&k(p.0, p.1)).is_some_and(|v| v.iter().filter(|x| *x == "wire").count() == 1 && v.len() == 2) && !segs.iter().any(|(a, b)| on_segment(*p, *a, *b) && k(a.0, a.1) != k(p.0, p.1) && k(b.0, b.1) != k(p.0, p.1));
            // One on the wire itself stays before one on a stub, and of those the newest.
            let on_wire: Vec<usize> = found.iter().filter(|(_, p)| !stub_end(p)).map(|f| f.0).collect();
            let keep = self.newest(&if on_wire.is_empty() { found.iter().map(|f| f.0).collect::<Vec<_>>() } else { on_wire });
            let Some((i, at)) = found.iter().rev().filter(|(i, _)| *i != keep).find(|(_, p)| stub_end(p)).copied() else { return };
            self.root.items_mut().unwrap().remove(i);
            self.cut_back(at);
            self.said.push(format!("note       the label {name} at ({}, {}) stood at the end of a stub of a wire that has the name elsewhere: it went", fmt(at.0), fmt(at.1)));
        }
    }

    /// Which of these items was put on last: the last of those made since the sheet was read,
    /// else the last of them. A sheet is saved in KiCad's order, not in the order things were
    /// drawn, so only what was made in this run is known to be new.
    fn newest(&self, items: &[usize]) -> usize {
        let new = |i: &&usize| self.items()[**i].child("uuid").and_then(|u| u.text(1)).is_some_and(|u| !self.base.contains(u));
        *items.iter().rev().find(new).or(items.last()).unwrap_or(&0)
    }

    /// One port of a name on one run of wire: where the wires that lead to a pin carry several
    /// hierarchical labels of `name`, the one put there last stays and the others go, each with
    /// the piece of wire that led only to it. Ports joined by the name alone all stay.
    fn one_port(&mut self, q: &PinAt, name: &str) {
        let segs = self.wire_segs();
        let led = wired_from(&segs, &[(q.x, q.y)]);
        let on_led = |p: P| k(p.0, p.1) == k(q.x, q.y) || segs.iter().zip(&led).any(|((a, b), l)| *l && on_segment(p, *a, *b));
        let found: Vec<usize> = self
            .items()
            .iter()
            .enumerate()
            .filter(|(_, it)| it.head() == "hierarchical_label" && it.text(1) == Some(name))
            .filter(|(_, it)| {
                let (x, y, _) = at3(it);
                on_led((x, y))
            })
            .map(|(i, _)| i)
            .collect();
        if found.is_empty() {
            return;
        }
        let keep = self.newest(&found);
        let go: Vec<usize> = found.iter().copied().filter(|i| *i != keep).collect();
        let (kx, ky, _) = at3(&self.items()[keep]);
        for i in go.iter().rev() {
            let (x, y, _) = at3(&self.items()[*i]);
            self.root.items_mut().unwrap().remove(*i);
            self.cut_back((x, y));
            self.said.push(format!("note       the port {name} at ({}, {}) was on the same wire as the one at ({}, {}): one is enough, that one went", fmt(x), fmt(y), fmt(kx), fmt(ky)));
        }
    }

    /// A wire's end left with nothing at it is cut back to where the wire next joins something;
    /// a wire that joined nothing else goes, and the next one's end is looked at the same way.
    fn cut_back(&mut self, mut l: P) {
        loop {
            let pts = self.points();
            let here: Vec<&String> = pts.get(&k(l.0, l.1)).map(|v| v.iter().filter(|x| *x != "junction").collect()).unwrap_or_default();
            if here.len() != 1 || here[0] != "wire" {
                return;
            }
            let segs = self.wire_segs();
            if segs.iter().any(|(c, d)| k(c.0, c.1) != k(l.0, l.1) && k(d.0, d.1) != k(l.0, l.1) && on_segment(l, *c, *d)) {
                return;
            }
            let Some(i) = self.items().iter().position(|w| w.head() == "wire" && wire_pts(w).iter().any(|p| k(p.0, p.1) == k(l.0, l.1))) else { return };
            let w = wire_pts(&self.items()[i]);
            if w.len() != 2 {
                return;
            }
            let far = if k(w[0].0, w[0].1) == k(l.0, l.1) { w[1] } else { w[0] };
            // Where other wires end along it, nearest the loose end first.
            let mut joins: Vec<P> = segs.iter().flat_map(|(c, d)| [*c, *d]).filter(|p| k(p.0, p.1) != k(l.0, l.1) && k(p.0, p.1) != k(far.0, far.1) && on_segment(*p, l, far)).collect();
            joins.sort_by(|a, b| ((a.0 - l.0).abs() + (a.1 - l.1).abs()).total_cmp(&((b.0 - l.0).abs() + (b.1 - l.1).abs())));
            let dot_at = |it: &Sx, p: P| {
                let (x, y, _) = at3(it);
                it.head() == "junction" && k(x, y) == k(p.0, p.1)
            };
            self.root.items_mut().unwrap().retain(|it| !dot_at(it, l));
            if let Some(j) = joins.first().copied() {
                let shorter = self.wire(j, far);
                self.root.items_mut().unwrap()[i] = shorter;
                // Two wire ends at a corner need no dot.
                let ends = self.points().get(&k(j.0, j.1)).map(|v| v.iter().filter(|x| *x != "junction").count()).unwrap_or(0);
                if ends <= 2 {
                    self.root.items_mut().unwrap().retain(|it| !dot_at(it, j));
                }
                return;
            }
            self.root.items_mut().unwrap().remove(i);
            l = far;
        }
    }

    fn is_power(&self, name: &str) -> bool {
        let n = name.to_uppercase();
        n.starts_with('+') || n.starts_with('-') && n.chars().nth(1).is_some_and(|c| c.is_ascii_digit()) || n.starts_with("GND") || n.starts_with("VCC") || n.starts_with("VDD") || n.starts_with("VSS") || n.starts_with("VEE") || n == "VBUS" || n == "VBAT" || n == "VSYS" || n == "VIN" || n.starts_with("PP") || is_voltage(&n)
    }

    /// Where a stub out of a pin ends: its length or more, clear of anything else there.
    fn stub_end(&self, q: &PinAt, pts: &HashMap<(i64, i64), Vec<String>>) -> Result<(f64, f64), String> {
        for m in 1..=4 {
            let len = self.style.stub * m as f64;
            let e = (snap(q.x + q.out.0 * len), snap(q.y + q.out.1 * len));
            // KiCad joins a wire's end to another wire anywhere along it: the stub's end (and the
            // label on it) must not touch a wire that runs past, or the pin is joined to its net.
            let on_a_wire = self.items().iter().filter(|w| w.head() == "wire" || w.head() == "bus").map(wire_pts).any(|w| w.windows(2).any(|s| on_segment(e, s[0], s[1])));
            let clear = !on_a_wire && !pts.contains_key(&k(e.0, e.1)) && pts.keys().all(|p| {
                let (px, py) = (p.0 as f64 / 100.0, p.1 as f64 / 100.0);
                (px - q.x).abs() < 0.01 && (py - q.y).abs() < 0.01 || !on_segment((px, py), (q.x, q.y), e)
            });
            if clear {
                return Ok(e);
            }
        }
        Err(format!("no room out of pin {}: something stands in front of it", q.number))
    }

    /// What is at a pin already: a wire, a label, a flag.
    fn at_pin(&self, q: &PinAt, pts: &HashMap<(i64, i64), Vec<String>>) -> Vec<String> {
        pts.get(&k(q.x, q.y)).map(|v| v.iter().filter(|s| !s.starts_with("pin ")).cloned().collect()).unwrap_or_default()
    }

    /// A stub out of a pin and a label at its end; on a pin that has a wire, the label right on it.
    fn label_at_stub(&mut self, p: &Placed, q: &PinAt, name: &str) -> Result<(), String> {
        let pts = self.points();
        let here = self.at_pin(q, &pts);
        if here.iter().any(|s| s == &format!("label {name}")) {
            return Ok(());
        }
        if here.iter().any(|s| s == "no-connect") {
            return Err(format!("{}.{} is flagged as not connected: pcbcraft schematic disconnect it first", p.reference, q.number));
        }
        let global = self.style.labels == "global" || self.on_other_sheets(name) || self.style.power == "labels" && self.is_power(name);
        let e0 = (snap(q.x + q.out.0 * self.style.stub), snap(q.y + q.out.1 * self.style.stub));
        if !here.iter().any(|s| s == "wire") && self.same_net_at(e0, name) {
            let w = self.wire((q.x, q.y), e0);
            self.push(w);
            self.said.push(format!("label      {}.{} → {name}", p.reference, pin_word(q)));
            return Ok(());
        }
        let (e, d) = if here.iter().any(|s| s == "wire") {
            // On the wire out of the pin, at its far end when nothing else is there.
            let far = self.items().iter().filter(|w| w.head() == "wire").map(wire_pts).filter(|w| w.len() == 2).find_map(|w| {
                if k(w[0].0, w[0].1) == k(q.x, q.y) {
                    Some(w[1])
                } else if k(w[1].0, w[1].1) == k(q.x, q.y) {
                    Some(w[0])
                } else {
                    None
                }
            });
            match far {
                // The wire out of the pin has the name at its far end already (pins drawn on one
                // spot, joined one after another): a second label on the pin's end would lie on
                // top of the first.
                Some(f) if pts.get(&k(f.0, f.1)).is_some_and(|v| v.iter().any(|x| x == &format!("label {name}"))) => return Ok(()),
                Some(f) if !pts.get(&k(f.0, f.1)).is_some_and(|v| v.iter().any(|x| x.starts_with("pin ") || x.starts_with("label "))) => {
                    let len = ((f.0 - q.x).abs() + (f.1 - q.y).abs()).max(0.001);
                    (f, ((f.0 - q.x) / len, (f.1 - q.y) / len))
                }
                _ => ((q.x, q.y), q.out),
            }
        } else {
            match self.stub_end(q, &pts) {
                Ok(e) => {
                    let framed = global || self.hier_here(name);
                    let e = self.clear_place(p, q, name, framed, e);
                    let w = self.wire((q.x, q.y), e);
                    self.push(w);
                    (e, q.out)
                }
                // No room for a stub: the label stands on the pin's end itself, which KiCad
                // joins just the same.
                Err(_) if here.is_empty() => {
                    self.said.push(format!("note       {}.{}: no room for a wire out of the pin, the label stands on its end", p.reference, q.number));
                    ((q.x, q.y), q.out)
                }
                Err(e) => return Err(e),
            }
        };
        let l = self.label(name, e, d, global);
        self.push(l);
        self.said.push(format!("label      {}.{} → {name}{}", p.reference, pin_word(q), if global { " (global)" } else { "" }));
        Ok(())
    }

    /// The room every label on the sheet takes, by its place among the items.
    fn label_rooms(&self) -> Vec<(usize, [f64; 4])> {
        self.items().iter().enumerate().filter(|(_, it)| matches!(it.head(), "label" | "global_label" | "hierarchical_label")).map(|(i, it)| (i, label_box(it))).collect()
    }

    /// Labels whose room on the page runs into another label's: the two texts, and where the
    /// second of them stands. By the room the names surely take as drawn, not the wider one a new
    /// label is given: names side by side with a gap between them are clear of each other.
    pub fn labels_on_each_other(&self) -> Vec<(String, String, (f64, f64))> {
        let rooms: Vec<(usize, [f64; 4])> = self.label_rooms().into_iter().map(|(i, _)| (i, check::drawn(&self.items()[i]))).collect();
        let text = |i: usize| self.items()[i].text(1).unwrap_or("").to_string();
        let mut out = Vec::new();
        for (n, (i, a)) in rooms.iter().enumerate() {
            // By a third of a millimetre or more: names set end to end by hand are not on each other.
            let inner = [a[0] + 0.3, a[1] + 0.3, a[2] - 0.3, a[3] - 0.3];
            for (j, b) in &rooms[n + 1..] {
                if overlaps(&inner, b) {
                    let (x, y, _) = at3(&self.items()[*j]);
                    out.push((text(*i), text(*j), (x, y)));
                }
            }
        }
        out
    }

    /// Where the label at the end of a pin's new stub is to stand: at the stub's end `e` when it
    /// is clear of the labels there are. A framed label (global, hierarchical) is as high as the
    /// pitch of a connector's pins, and a plain one's text lies above its wire: on pins side by
    /// side the frame of one runs into the name of the next. The framed one then steps out past
    /// the name, whichever of the two came first, so that the names stay in one column; when it
    /// cannot, the new label steps out instead.
    fn clear_place(&mut self, p: &Placed, q: &PinAt, name: &str, framed: bool, e: P) -> P {
        let room = label_room(framed, name, e, angle_of(q.out), 1.27);
        let hits = |d: &Doc| -> Vec<usize> { d.label_rooms().into_iter().filter(|(_, r)| overlaps(r, &tight(room))).map(|(i, _)| i).collect() };
        let in_the_way = hits(self);
        if in_the_way.is_empty() {
            return e;
        }
        if !framed {
            for i in in_the_way {
                self.step_label(i, &room);
            }
            if hits(self).is_empty() {
                return e;
            }
        }
        let from = (((e.0 - q.x).abs() + (e.1 - q.y).abs()) / self.style.stub).round() as usize + 1;
        match self.step_out((q.x, q.y), q.out, from, framed, name, 1.27, None, &[]) {
            Some(e) => e,
            None => {
                self.said.push(format!("note       {}.{}: the label {name} lies on another label, no room further out along the pin", p.reference, q.number));
                e
            }
        }
    }

    /// A framed label at the end of a plain stub out of a pin steps further out along it, clear
    /// of `room` and of everything else. False when it is no such label or there is no room.
    fn step_label(&mut self, i: usize, room: &[f64; 4]) -> bool {
        let it = &self.items()[i];
        if it.head() == "label" {
            return false;
        }
        let (x, y, a) = at3(it);
        let name = it.text(1).unwrap_or("").to_string();
        let size = label_size(it);
        let pts = self.points();
        // Its stub: one wire of two points from a pin to the label, and nothing else joined there.
        if pts.get(&k(x, y)).is_none_or(|v| v.len() != 2 || !v.iter().any(|s| s == "wire")) {
            return false;
        }
        let stub = self.items().iter().enumerate().filter(|(_, w)| w.head() == "wire").find_map(|(wi, w)| {
            let ends = wire_pts(w);
            if ends.len() != 2 {
                return None;
            }
            let other = if k(ends[0].0, ends[0].1) == k(x, y) {
                ends[1]
            } else if k(ends[1].0, ends[1].1) == k(x, y) {
                ends[0]
            } else {
                return None;
            };
            pts.get(&k(other.0, other.1)).is_some_and(|v| v.iter().any(|s| s.starts_with("pin "))).then_some((wi, other))
        });
        let Some((wi, pin)) = stub else { return false };
        let len = (x - pin.0).abs() + (y - pin.1).abs();
        if len < 0.01 || (x - pin.0).abs() > 0.01 && (y - pin.1).abs() > 0.01 {
            return false;
        }
        let d = ((x - pin.0) / len, (y - pin.1) / len);
        if (angle_of(d) - a).abs() > 0.5 {
            return false;
        }
        let from = (len / self.style.stub + 1e-6).floor() as usize + 1;
        let Some(e) = self.step_out(pin, d, from, true, &name, size, Some((i, (x, y))), &[*room]) else { return false };
        let v = self.root.items_mut().unwrap();
        if let Some(ends) = v[wi].child_mut("pts").and_then(|c| c.items_mut()) {
            for xy in ends.iter_mut().filter(|c| c.head() == "xy") {
                if k(num(xy, 1), num(xy, 2)) == k(x, y) {
                    *xy = Sx::list("xy", vec![Sx::num(e.0), Sx::num(e.1)]);
                }
            }
        }
        if let Some(cs) = v[i].items_mut() {
            for c in cs.iter_mut() {
                if c.head() == "at" {
                    *c = at(e.0, e.1, a);
                } else if c.head() == "property" {
                    // Its fields (the references to other sheets) go along with it.
                    if let Some(f) = c.items_mut() {
                        for fa in f.iter_mut().filter(|fa| fa.head() == "at") {
                            *fa = at(snap_text(num(fa, 1) + e.0 - x), snap_text(num(fa, 2) + e.1 - y), num(fa, 3));
                        }
                    }
                }
            }
        }
        self.said.push(format!("label      {name} (global) stepped out along its pin, clear of the name on the pin beside it"));
        true
    }

    /// The first place out along a pin's stub, from `from` stub lengths on, where a label of this
    /// kind and text stands clear: of the other labels, of the symbols and of `also`, the wire to
    /// it touching nothing on its way. `own`: the label that is being moved and the end of its
    /// stub as it is, neither of them in its own way.
    #[allow(clippy::too_many_arguments)]
    fn step_out(&self, pin: P, d: P, from: usize, framed: bool, name: &str, size: f64, own: Option<(usize, P)>, also: &[[f64; 4]]) -> Option<P> {
        let pts = self.points();
        let [pw, ph] = self.paper();
        let edge = 7.62;
        let same = |a: P, b: P| k(a.0, a.1) == k(b.0, b.1);
        let start = own.map_or(pin, |o| o.1);
        let rooms: Vec<[f64; 4]> = self.label_rooms().into_iter().filter(|(i, _)| own.map(|o| o.0) != Some(*i)).map(|(_, r)| r).chain(also.iter().copied()).collect();
        let bodies: Vec<[f64; 4]> = self.placed().iter().map(|x| [x.bbox[0] + 0.3, x.bbox[1] + 0.3, x.bbox[2] - 0.3, x.bbox[3] - 0.3]).collect();
        let wires: Vec<Seg> = self
            .items()
            .iter()
            .filter(|w| w.head() == "wire" || w.head() == "bus")
            .map(wire_pts)
            .flat_map(|w| w.windows(2).map(|s| (s[0], s[1])).collect::<Vec<_>>())
            .filter(|s| !(same(s.0, pin) && same(s.1, start) || same(s.1, pin) && same(s.0, start)))
            .collect();
        for m in from..=16 {
            let len = self.style.stub * m as f64;
            let e = (snap(pin.0 + d.0 * len), snap(pin.1 + d.1 * len));
            let room = label_room(framed, name, e, angle_of(d), size);
            if room[0] < edge || room[1] < edge || room[2] > pw - edge || room[3] > ph - edge {
                return None;
            }
            // Nothing joins at the new end or along the wire to it, and the wire touches no other.
            let free = !pts.contains_key(&k(e.0, e.1))
                && pts.keys().all(|c| {
                    let c = (c.0 as f64 / 100.0, c.1 as f64 / 100.0);
                    same(c, pin) || same(c, start) || !on_segment(c, pin, e)
                });
            if !free || wires.iter().any(|w| segs_touch(start, e, w.0, w.1)) {
                continue;
            }
            let wire = [start.0.min(e.0) - 0.1, start.1.min(e.1) - 0.1, start.0.max(e.0) + 0.1, start.1.max(e.1) + 0.1];
            if rooms.iter().any(|r| overlaps(r, &tight(room)) || overlaps(r, &wire)) || bodies.iter().any(|b| overlaps(b, &room) || overlaps(b, &wire)) {
                continue;
            }
            return Some(e);
        }
        None
    }

    /// Whether a label or power symbol of this name stands at a point.
    fn same_net_at(&self, e: (f64, f64), name: &str) -> bool {
        let label = self.items().iter().any(|it| matches!(it.head(), "label" | "global_label") && it.text(1) == Some(name) && {
            let (x, y, _) = at3(it);
            k(x, y) == k(e.0, e.1)
        });
        label || self.placed().iter().any(|p| p.power && p.value == name && p.pins.iter().any(|q| k(q.x, q.y) == k(e.0, e.1)))
    }

    /// Whether a name is used on another sheet: then its labels must be global.
    fn has_power_symbol(&self, name: &str) -> bool {
        let id = format!("power:{name}");
        self.lib(&id).is_some() || library_symbol(&self.project_dir, &id).is_ok()
    }

    fn hier_here(&self, name: &str) -> bool {
        self.sch.sheets.iter().filter(|s| self.paths.contains(&s.path)).any(|s| s.labels.iter().any(|l| l.text == name && l.kind == "hierarchical"))
    }

    /// The name to give pins for `--net NAME`. A name the sheet has (a label, a supply symbol) is
    /// itself; the board's name of a net (`/TOP-MCU/VDD_1V8`) is what that net is called on this
    /// sheet; a name new to the sheet makes a net of the pins alone, and the sheet's names that
    /// look like it are said, for it may be one of them that was meant.
    fn net_for(&mut self, n: &str) -> Result<String, String> {
        let here: Vec<&crate::schematic::Sheet> = self.sch.sheets.iter().filter(|s| self.paths.contains(&s.path)).collect();
        if here.iter().any(|s| s.labels.iter().any(|l| l.text == n) || s.symbols.iter().any(|y| y.power && y.value == n)) {
            return Ok(n.to_string());
        }
        if n.contains('/') {
            let full = if n.starts_with('/') { n.to_string() } else { format!("/{n}") };
            let Some(id) = self.sch.nets.iter().position(|x| *x == full || *x == n) else {
                return Err(format!("{n}: no net of that name in the schematic"));
            };
            let on_sheet = here.iter().flat_map(|s| s.labels.iter()).filter(|l| l.net == id).min_by_key(|l| (l.kind != "hierarchical", l.kind != "global", l.text.clone())).map(|l| l.text.clone()).or_else(|| {
                here.iter().flat_map(|s| s.symbols.iter()).find(|y| y.power && y.pins.iter().any(|q| q.net == id)).map(|y| y.value.clone())
            });
            return match on_sheet {
                Some(name) => {
                    self.said.push(format!("note       {n} goes by {name} on this sheet"));
                    Ok(name)
                }
                None => Err(format!("{n} does not come onto this sheet (no label or supply of it here): a hierarchical label and its sheet pin bring it")),
            };
        }
        if !(self.is_power(n) && self.has_power_symbol(n)) && !self.on_other_sheets(n) {
            let up = n.to_uppercase();
            let mut like: Vec<String> = here
                .iter()
                .flat_map(|s| s.labels.iter())
                .filter(|l| {
                    let t = l.text.to_uppercase();
                    t != up && (t.ends_with(&up) || up.ends_with(&t) || t.contains(&up))
                })
                .map(|l| format!("{} ({})", l.text, l.kind))
                .collect();
            like.sort();
            like.dedup();
            if !like.is_empty() {
                self.said.push(format!("note       {n} is new on this sheet: a net of these pins alone. The sheet has {}: give that name, or the board's (/SHEET/NAME)", like.join(", ")));
            } else {
                self.said.push(format!("note       {n} is new on this sheet: a net of these pins alone"));
            }
        }
        Ok(n.to_string())
    }

    fn label_here(&self, name: &str) -> bool {
        self.sch.sheets.iter().filter(|s| self.paths.contains(&s.path)).any(|s| s.labels.iter().any(|l| l.text == name && l.kind != "global"))
    }

    fn on_other_sheets(&self, name: &str) -> bool {
        // Only a global label or a supply symbol there joins a label here: a local label of the
        // same text on another sheet is another net.
        self.sch.sheets.iter().filter(|s| !self.paths.contains(&s.path)).any(|s| s.labels.iter().any(|l| l.text == name && l.kind == "global") || s.symbols.iter().any(|y| y.power && y.value == name))
    }

    fn wire(&mut self, a: (f64, f64), b: (f64, f64)) -> Sx {
        let u = self.uuid();
        Sx::list(
            "wire",
            vec![
                Sx::list("pts", vec![Sx::list("xy", vec![Sx::num(a.0), Sx::num(a.1)]), Sx::list("xy", vec![Sx::num(b.0), Sx::num(b.1)])]),
                Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(0.0)]), Sx::list("type", vec![Sx::atom("default")])]),
                u,
            ],
        )
    }

    fn label(&mut self, name: &str, e: (f64, f64), d: (f64, f64), global: bool) -> Sx {
        // A name at the end of an upright wire reads level where it has room.
        let framed = global || self.hier_here(name);
        let d = match self.level_if_clear_as(name, e, angle_of(d), 1.27, framed).round() as i64 {
            0 => (1.0, 0.0),
            180 => (-1.0, 0.0),
            _ => d,
        };
        // A name the sheet has as a hierarchical label is one too: a local label of it would
        // be joined just the same, but KiCad would name the whole net after the local one.
        if !global && self.hier_here(name) {
            let (angle, just): (f64, &[&str]) = match way(d) {
                "right" => (0.0, &["left"]),
                "left" => (180.0, &["right"]),
                "up" => (90.0, &["left"]),
                _ => (270.0, &["right"]),
            };
            let u = self.uuid();
            return Sx::list("hierarchical_label", vec![Sx::str(name), Sx::list("shape", vec![Sx::atom("passive")]), at(e.0, e.1, angle), Sx::list("fields_autoplaced", vec![Sx::atom("yes")]), effects(just, false), u]);
        }
        let (angle, just): (f64, &[&str]) = match way(d) {
            "right" => (0.0, &["left", "bottom"]),
            "left" => (180.0, &["right", "bottom"]),
            "up" => (90.0, &["left", "bottom"]),
            _ => (270.0, &["right", "bottom"]),
        };
        let u = self.uuid();
        if global {
            let just: &[&str] = if angle == 180.0 || angle == 270.0 { &["right"] } else { &["left"] };
            Sx::list(
                "global_label",
                vec![
                    Sx::str(name),
                    Sx::list("shape", vec![Sx::atom("bidirectional")]),
                    at(e.0, e.1, angle),
                    Sx::list("fields_autoplaced", vec![Sx::atom("yes")]),
                    effects(just, false),
                    u,
                    Sx::list("property", vec![Sx::str("Intersheetrefs"), Sx::str("${INTERSHEET_REFS}"), at(e.0, e.1, 0.0), effects(&[], true)]),
                ],
            )
        } else {
            Sx::list("label", vec![Sx::str(name), at(e.0, e.1, angle), Sx::list("fields_autoplaced", vec![Sx::atom("yes")]), effects(just, false), u])
        }
    }

    /// A power symbol at the end of a pin's stub, turned to point out of the pin.
    fn power_at(&mut self, p: &Placed, q: &PinAt, name: &str) -> Result<(), String> {
        self.power_id_at(p, q, &format!("power:{name}"), name)
    }

    /// The power symbol `id` with the value `name` (the net it stands for) at a pin.
    fn power_id_at(&mut self, p: &Placed, q: &PinAt, id: &str, name: &str) -> Result<(), String> {
        let pts = self.points();
        let here = self.at_pin(q, &pts);
        if here.iter().any(|s| s == &format!("label {name}")) {
            return Ok(());
        }
        let id = id.to_string();
        let lib = match self.lib(&id) {
            Some(l) => l.clone(),
            None => match library_symbol(&self.project_dir, &id) {
                Ok(l) => {
                    if let Some(ls) = self.root.child_mut("lib_symbols") {
                        ls.items_mut().unwrap().push(l.clone());
                    }
                    l
                }
                // No power symbol by that name: a global label does the same.
                Err(_) => {
                    let pts = self.points();
                    let e = self.stub_end(q, &pts)?;
                    let w = self.wire((q.x, q.y), e);
                    self.push(w);
                    let l = self.label(name, e, q.out, true);
                    self.push(l);
                    self.said.push(format!("label      {}.{} → {name} (global; KiCad has no power symbol by that name)", p.reference, pin_word(q)));
                    return Ok(());
                }
            },
        };
        // The same supply already at the stub's end: the stub reaches it, nothing more.
        let e0 = (snap(q.x + q.out.0 * self.style.stub), snap(q.y + q.out.1 * self.style.stub));
        if !here.iter().any(|s| s == "wire") && self.same_net_at(e0, name) {
            let w = self.wire((q.x, q.y), e0);
            self.push(w);
            self.said.push(format!("power      {}.{} → {name}", p.reference, pin_word(q)));
            return Ok(());
        }
        // On this supply already, by its symbol on the pin or on the pin's wires: nothing to add.
        let segs = self.wire_segs();
        let led = wired_from(&segs, &[(q.x, q.y)]);
        let on_led = |p: P| k(p.0, p.1) == k(q.x, q.y) || segs.iter().zip(&led).any(|((a, b), l)| *l && on_segment(p, *a, *b));
        if self.placed().iter().any(|s| s.power && s.value == name && s.pins.iter().any(|sp| on_led((sp.x, sp.y)))) {
            return Ok(());
        }
        // A pin with wires: the symbol stands on a wire where its drawing has clear room, upright
        // as it is drawn (a supply up, a ground down), as near the pin as there is such a place.
        if here.iter().any(|s| s == "wire") {
            let upright = Place { x: 0.0, y: 0.0, rot: 0.0, mirror_x: false, mirror_y: false };
            let (bb, _) = shape(&lib, 1, 1, &upright);
            // Its value is written beyond its drawing.
            let bb = if bb[1] + bb[3] < 0.0 { [bb[0].min(-3.0), bb[1] - 2.3, bb[2].max(3.0), bb[3]] } else { [bb[0].min(-3.0), bb[1], bb[2].max(3.0), bb[3] + 2.3] };
            let mut taken: Vec<[f64; 4]> = self.label_rooms().into_iter().map(|x| x.1).collect();
            taken.extend(self.placed().iter().map(|x| x.bbox));
            taken.extend(self.field_boxes(&[]));
            let mut spots: Vec<P> = Vec::new();
            for ((a, b), _) in segs.iter().zip(&led).filter(|(_, l)| **l) {
                let n = (((a.0 - b.0).abs() + (a.1 - b.1).abs()) / GRID).round().max(1.0) as usize;
                spots.extend((0..=n).map(|i| (snap(a.0 + (b.0 - a.0) * i as f64 / n as f64), snap(a.1 + (b.1 - a.1) * i as f64 / n as f64))));
            }
            spots.sort_by(|a, b| ((a.0 - q.x).abs() + (a.1 - q.y).abs()).total_cmp(&((b.0 - q.x).abs() + (b.1 - q.y).abs())));
            let spot = spots.into_iter().find(|c| {
                let r = [c.0 + bb[0] + 0.15, c.1 + bb[1] + 0.15, c.0 + bb[2] - 0.15, c.1 + bb[3] - 0.15];
                !pts.get(&k(c.0, c.1)).is_some_and(|h| h.iter().any(|x| x != "wire" && x != "junction")) && !taken.iter().any(|t| overlaps(&r, t)) && !segs.iter().any(|(a, b)| check::inside(*a, *b, &r).is_some())
            });
            if let Some(c) = spot {
                // A pin on the middle of a wire is joined where the wire ends: two wires of it.
                if let Some(i) = self.items().iter().position(|w| w.head() == "wire" && {
                    let p = wire_pts(w);
                    p.len() == 2 && on_segment(c, p[0], p[1]) && k(p[0].0, p[0].1) != k(c.0, c.1) && k(p[1].0, p[1].1) != k(c.0, c.1)
                }) {
                    let p = wire_pts(&self.items()[i]);
                    let (first, second) = (self.wire(p[0], c), self.wire(c, p[1]));
                    self.root.items_mut().unwrap()[i] = first;
                    self.push(second);
                }
                let place = Place { x: c.0, y: c.1, rot: 0.0, mirror_x: false, mirror_y: false };
                let taken = self.used_refs();
                let r = self.next_ref("#PWR", &taken);
                let o = AddOptions { value: Some(name.to_string()), ..Default::default() };
                let item = self.symbol_item(&lib, &id, &place, 1, &r, &o)?;
                self.push(item);
                self.said.push(format!("power      {}.{} → {name}, on its wire at ({}, {})", p.reference, pin_word(q), fmt(c.0), fmt(c.1)));
                return Ok(());
            }
        }
        let e = if here.iter().any(|s| s == "wire") { (q.x, q.y) } else { self.stub_end(q, &pts)? };
        // A pin that points sideways: the symbol still stands upright as it is drawn (a supply
        // up, a ground down), at the end of a short leg up or down from the stub's end, where
        // there is clear room for it.
        if q.out.1 == 0.0 && e != (q.x, q.y) {
            let upright = Place { x: 0.0, y: 0.0, rot: 0.0, mirror_x: false, mirror_y: false };
            let (bb, _) = shape(&lib, 1, 1, &upright);
            let down = bb[1] + bb[3] >= 0.0;
            let bb = if down { [bb[0].min(-3.0), bb[1], bb[2].max(3.0), bb[3] + 2.3] } else { [bb[0].min(-3.0), bb[1] - 2.3, bb[2].max(3.0), bb[3]] };
            let c = (e.0, snap(e.1 + if down { self.style.stub } else { -self.style.stub }));
            let r = [c.0 + bb[0] + 0.15, c.1 + bb[1] + 0.15, c.0 + bb[2] - 0.15, c.1 + bb[3] - 0.15];
            let mut taken: Vec<[f64; 4]> = self.label_rooms().into_iter().map(|x| x.1).collect();
            taken.extend(self.placed().iter().filter(|x| x.item != p.item).map(|x| x.bbox));
            taken.extend(self.field_boxes(&[]));
            let leg = [c.0 - 0.3, e.1.min(c.1), c.0 + 0.3, e.1.max(c.1)];
            let steps = (self.style.stub / GRID).round().max(1.0) as usize;
            let free = (0..=steps).all(|i| !pts.contains_key(&k(e.0, snap(e.1 + (c.1 - e.1) * i as f64 / steps as f64))));
            if free && !taken.iter().any(|t| overlaps(&r, t) || overlaps(&leg, t)) && !segs.iter().any(|(a, b)| check::inside(*a, *b, &r).is_some() || check::inside(*a, *b, &leg).is_some()) {
                for (a, b) in [((q.x, q.y), e), (e, c)] {
                    let w = self.wire(a, b);
                    self.push(w);
                }
                let place = Place { x: c.0, y: c.1, rot: 0.0, mirror_x: false, mirror_y: false };
                let taken = self.used_refs();
                let r = self.next_ref("#PWR", &taken);
                let o = AddOptions { value: Some(name.to_string()), ..Default::default() };
                let item = self.symbol_item(&lib, &id, &place, 1, &r, &o)?;
                self.push(item);
                self.said.push(format!("power      {}.{} → {name}", p.reference, pin_word(q)));
                return Ok(());
            }
        }
        // Its drawing lies to one side of its pin: turned so that side is out of ours.
        let mut best = (f64::NEG_INFINITY, 0.0);
        for rot in [0.0, 90.0, 180.0, 270.0] {
            let pl = Place { x: 0.0, y: 0.0, rot, mirror_x: false, mirror_y: false };
            let (bb, _) = shape(&lib, 1, 1, &pl);
            let c = ((bb[0] + bb[2]) / 2.0, (bb[1] + bb[3]) / 2.0);
            let dot = c.0 * q.out.0 + c.1 * q.out.1;
            if dot > best.0 {
                best = (dot, rot);
            }
        }
        if e != (q.x, q.y) {
            let w = self.wire((q.x, q.y), e);
            self.push(w);
        }
        let place = Place { x: e.0, y: e.1, rot: best.1, mirror_x: false, mirror_y: false };
        let taken = self.used_refs();
        let r = self.next_ref("#PWR", &taken);
        let o = AddOptions { value: Some(name.to_string()), ..Default::default() };
        let item = self.symbol_item(&lib, &id, &place, 1, &r, &o)?;
        self.push(item);
        self.said.push(format!("power      {}.{} → {name}", p.reference, pin_word(q)));
        Ok(())
    }

    /// Pins next to each other on one edge of a part: a stub out of each to a rail across their
    /// ends, and one power symbol at the rail's end. False when there is no clear room for it.
    fn power_rail(&mut self, g: &[(Placed, PinAt)], name: &str) -> Result<bool, String> {
        let pts = self.points();
        if g.iter().any(|(_, q)| !self.at_pin(q, &pts).is_empty()) {
            return Ok(false);
        }
        let ends: Vec<(f64, f64)> = g.iter().map(|(_, q)| (snap(q.x + q.out.0 * self.style.stub), snap(q.y + q.out.1 * self.style.stub))).collect();
        if ends.iter().any(|e| pts.contains_key(&k(e.0, e.1))) {
            return Ok(false);
        }
        for ((_, q), e) in g.iter().zip(&ends) {
            let w = self.wire((q.x, q.y), *e);
            self.push(w);
        }
        for w in ends.windows(2) {
            let s = self.wire(w[0], w[1]);
            self.push(s);
        }
        for e in &ends[1..ends.len() - 1] {
            let u = self.uuid();
            self.push(Sx::list("junction", vec![Sx::list("at", vec![Sx::num(e.0), Sx::num(e.1)]), Sx::list("diameter", vec![Sx::num(0.0)]), Sx::list("color", vec![Sx::num(0.0), Sx::num(0.0), Sx::num(0.0), Sx::num(0.0)]), u]));
        }
        // The symbol at the first end, on the pin of the rail's first stub.
        let (p0, q0) = &g[0];
        let first = PinAt { x: ends[0].0, y: ends[0].1, ..q0.clone() };
        let before = self.said.len();
        self.power_at(p0, &first, name)?;
        self.said.truncate(before);
        let list: Vec<String> = g.iter().map(|(p, q)| format!("{}.{}", p.reference, pin_word(q))).collect();
        self.said.push(format!("power      {} → {name} (one rail)", list.join(" ")));
        Ok(true)
    }

    /// Wires between pins: a stub out of each, then square-cornered wires from stub to stub,
    /// clear of parts and of anything that would join them. Returns the pins no wire reached.
    fn wire_up(&mut self, pins: &[(Placed, PinAt)], may_cross: bool) -> Result<Vec<(Placed, PinAt)>, String> {
        let mut ends: Vec<(f64, f64)> = Vec::new();
        let mut order: Vec<usize> = (0..pins.len()).collect();
        // From the first, the nearest next each time.
        let mut done: Vec<usize> = vec![order.remove(0)];
        let mut left = Vec::new();
        let mut first_stub: Option<P> = None;
        {
            let pts = self.points();
            let (_, q) = &pins[done[0]];
            // A pin with a wire or a label at it already is a place to join at: no stub.
            let e = if self.at_pin(q, &pts).iter().any(|s| s == "wire" || s.starts_with("label ")) { (q.x, q.y) } else { self.stub_end(q, &pts).unwrap_or((q.x, q.y)) };
            if e != (q.x, q.y) {
                let w = self.wire((q.x, q.y), e);
                self.push(w);
                first_stub = Some(e);
            }
            ends.push(e);
            // A new stub may be met half way out as well: a wire that comes level with that
            // point runs straight into the pin, and the rest of the stub is cut off after.
            ends.extend(self.half_stub(q, e, &pts));
            let (p, _) = &pins[done[0]];
            // And the pin's own end, where it is the one pin on its side: a line may run past
            // under it.
            if e != (q.x, q.y) && lone_pin(p, q) {
                ends.push((q.x, q.y));
            }
            // A pin that has wires already may be met anywhere they end or turn: a branch from
            // the net's node, not a second wire to the pin.
            for t in self.net_points(&p.reference, &q.number, &pts) {
                if !ends.iter().any(|x| k(x.0, x.1) == k(t.0, t.1)) {
                    ends.push(t);
                }
            }
        }
        while !order.is_empty() {
            let (pos, _) = order
                .iter()
                .enumerate()
                .min_by(|a, b| {
                    let d = |i: usize| ends.iter().map(|e| (pins[i].1.x - e.0).abs() + (pins[i].1.y - e.1).abs()).fold(f64::INFINITY, f64::min);
                    d(*a.1).total_cmp(&d(*b.1))
                })
                .unwrap();
            let i = order.remove(pos);
            let (p, q) = &pins[i];
            let pts = self.points();
            // No room for a stub: the wire leaves from the pin itself and finds its way round.
            let e = if self.at_pin(q, &pts).iter().any(|s| s == "wire" || s.starts_with("label ")) { (q.x, q.y) } else { self.stub_end(q, &pts).unwrap_or((q.x, q.y)) };
            let mut pts2 = pts.clone();
            // The stub about to be drawn is ours.
            pts2.remove(&k(q.x, q.y));
            let wires: Vec<((f64, f64), (f64, f64))> = self.items().iter().filter(|it| it.head() == "wire").filter_map(|it| {
                let p = wire_pts(it);
                (p.len() == 2).then(|| (p[0], p[1]))
            }).collect();
            // A pin that has wires already may leave from anywhere on them, as the first may be
            // met anywhere on its own: the places nearest to what is joined so far are tried.
            let mut from: Vec<P> = vec![e];
            // Out of a new stub, or from half way along it.
            from.extend(self.half_stub(q, e, &pts));
            if e != (q.x, q.y) && lone_pin(p, q) {
                from.push((q.x, q.y));
            }
            if e == (q.x, q.y) {
                let far = |p: &P| ends.iter().map(|t| (p.0 - t.0).abs() + (p.1 - t.1).abs()).fold(f64::INFINITY, f64::min);
                let mut more: Vec<P> = self.net_points(&p.reference, &q.number, &pts).into_iter().filter(|t| !ends.iter().any(|x| k(x.0, x.1) == k(t.0, t.1))).collect();
                more.sort_by(|a, b| far(a).total_cmp(&far(b)));
                from.extend(more.into_iter().take(12));
            }
            let mut best: Option<(Vec<P>, P, usize)> = None;
            let cost = |w: &(Vec<P>, P, usize)| (w.2, w.0.windows(2).map(|s| (s[0].0 - s[1].0).abs() + (s[0].1 - s[1].1).abs()).sum::<f64>() + w.0.len() as f64 * 2.0);
            for s in &from {
                let mut free = ends.clone();
                free.extend([*s, (q.x, q.y)]);
                let round = self.wire_obstacles(&free);
                if let Some(w) = self.way(*s, &ends, &round, &round, &pts2, &wires, &ends, f64::INFINITY, may_cross) {
                    let better = best.as_ref().is_none_or(|b| {
                        let (n, o) = (cost(&w), cost(b));
                        n.0 < o.0 || n.0 == o.0 && n.1 < o.1
                    });
                    if better {
                        best = Some(w);
                    }
                }
            }
            let Some((path, t, over)) = best else {
                left.push((p.clone(), q.clone()));
                continue;
            };
            if over > 0 {
                self.said.push(format!("note       {}.{}: the wire crosses {over} other(s), no way round them was found", p.reference, q.number));
            }
            if e != (q.x, q.y) {
                let w = self.wire((q.x, q.y), e);
                self.push(w);
            }
            for w in path.windows(2) {
                if w[0] != w[1] {
                    let s = self.wire(w[0], w[1]);
                    self.push(s);
                }
            }
            // The stub's far half, when the wire left it half way, leads nowhere: off.
            if e != (q.x, q.y) {
                self.cut_back(e);
            }
            // Three wire ends at one point, or a wire's end on the middle of another, take a dot.
            self.dot_if_needed(t);
            self.dot_if_needed(path[0]);
            if self.points().contains_key(&k(e.0, e.1)) {
                ends.push(e);
            }
            ends.extend(path.iter().copied());
            done.push(i);
            self.said.push(format!("wire       {}.{} joined", p.reference, pin_word(q)));
        }
        // Nothing joined to the first: its stub is a label's place. Else what of it no wire
        // came to is cut off.
        if done.len() > 1 {
            if let Some(e) = first_stub {
                self.cut_back(e);
            }
        }
        Ok(left)
    }

    /// The point half way along a pin's new stub (one grid step out of the pin, when the stub
    /// is longer): where a wire may meet the stub so as to run straight into the pin.
    fn half_stub(&self, q: &PinAt, e: P, pts: &HashMap<(i64, i64), Vec<String>>) -> Option<P> {
        let h = (snap(q.x + q.out.0 * GRID), snap(q.y + q.out.1 * GRID));
        let between = k(h.0, h.1) != k(e.0, e.1) && k(h.0, h.1) != k(q.x, q.y) && on_segment(h, (q.x, q.y), e);
        (between && !pts.contains_key(&k(h.0, h.1)) && !self.wire_segs().iter().any(|(a, b)| k(a.0, a.1) != k(q.x, q.y) && k(b.0, b.1) != k(q.x, q.y) && on_segment(h, *a, *b))).then_some(h)
    }

    /// A wire from the first pin by the points to the second, in that order: each leg finds its
    /// way as any wire does, so the caller says where the wire runs and not only what it joins.
    /// With one pin the wire ends at the last point. Gives where it ended, and the way it was
    /// going there.
    fn wire_via(&mut self, pins: &[(Placed, PinAt)], via: &[P]) -> Result<(P, P), String> {
        let g = self.style.grid;
        let via: Vec<P> = via.iter().map(|v| ((v.0 / g).round() * g, (v.1 / g).round() * g)).collect();
        let pts = self.points();
        let segs = self.wire_segs();
        let parts = self.placed();
        // A point on the wires a pin has already is where the new wire leaves them (the first
        // pin's) or meets them (the second's): what is asked before it, or after, is there.
        let led: Vec<Vec<bool>> = pins.iter().map(|(_, q)| wired_from(&segs, &[(q.x, q.y)])).collect();
        let on_own = |i: usize, v: &P| segs.iter().zip(&led[i]).any(|((a, b), l)| *l && on_segment(*v, *a, *b)) && !pts.get(&k(v.0, v.1)).is_some_and(|h| h.iter().any(|x| x != "wire" && x != "junction"));
        let (mut leave, mut meet): (Option<usize>, Option<usize>) = (None, None);
        for (i, v) in via.iter().enumerate() {
            if on_own(0, v) {
                leave = Some(i);
                continue;
            }
            if pins.len() == 2 && on_own(1, v) {
                meet = meet.or(Some(i));
                continue;
            }
            let what = if pts.get(&k(v.0, v.1)).is_some_and(|h| h.iter().any(|x| x != "wire")) {
                "on a pin's end, a label or a dot"
            } else if pts.contains_key(&k(v.0, v.1)) || segs.iter().any(|(a, b)| on_segment(*v, *a, *b)) {
                "on a wire that is there already"
            } else if parts.iter().any(|x| v.0 > x.bbox[0] - 0.9 && v.0 < x.bbox[2] + 0.9 && v.1 > x.bbox[1] - 0.9 && v.1 < x.bbox[3] + 0.9) {
                "in or right beside a part"
            } else {
                continue;
            };
            return Err(format!("the point ({}, {}) is {what}: a point to run by stands on clear paper", fmt(v.0), fmt(v.1)));
        }
        let mut chain: Vec<P> = Vec::new();
        // The new stubs: their ends, and the point half way along each.
        let mut stubs: Vec<(P, Option<P>)> = Vec::new();
        // The pin's own end, where a wire may meet it from the side.
        let mut tips: Vec<Option<P>> = Vec::new();
        for (p, q) in pins {
            // A pin with a wire or a label at it already is a place to join at: no stub.
            let e = if self.at_pin(q, &pts).iter().any(|s| s == "wire" || s.starts_with("label ")) { (q.x, q.y) } else { self.stub_end(q, &pts).unwrap_or((q.x, q.y)) };
            let half = if e != (q.x, q.y) { self.half_stub(q, e, &pts) } else { None };
            if e != (q.x, q.y) {
                let w = self.wire((q.x, q.y), e);
                self.push(w);
            }
            tips.push((e != (q.x, q.y) && lone_pin(p, q)).then_some((q.x, q.y)));
            stubs.push((e, half));
            chain.push(e);
        }
        let last = if pins.len() == 2 { chain.pop() } else { None };
        let (lo, hi) = (leave.unwrap_or(0), meet.map(|j| j + 1).unwrap_or(via.len()).max(leave.unwrap_or(0)));
        if leave.is_some() {
            chain.clear();
        }
        chain.extend(via[lo..hi].iter().copied());
        if meet.is_none() {
            chain.extend(last);
        }
        // A pin that has wires already may be left, and met, anywhere on them.
        let own: Vec<Vec<P>> = pins.iter().map(|(p, q)| self.net_points(&p.reference, &q.number, &pts)).collect();
        let (mut crossed, mut joints) = (0, Vec::new());
        let legs = chain.len() - 1;
        let mut going: P = (1.0, 0.0);
        for (n, leg) in chain.windows(2).enumerate() {
            let (s, t) = (leg[0], leg[1]);
            if k(s.0, s.1) == k(t.0, t.1) {
                continue;
            }
            let near = |from: &[P], to: P| {
                let mut v = from.to_vec();
                v.sort_by(|a, b| ((a.0 - to.0).abs() + (a.1 - to.1).abs()).total_cmp(&((b.0 - to.0).abs() + (b.1 - to.1).abs())));
                v.truncate(12);
                v
            };
            let mut starts = vec![s];
            if n == 0 && leave.is_none() {
                starts.extend(stubs[0].1);
                starts.extend(tips[0]);
                starts.extend(near(&own[0], t));
            }
            let mut targets = vec![t];
            if n + 1 == legs && pins.len() == 2 && meet.is_none() {
                targets.extend(stubs[1].1);
                targets.extend(tips[1]);
                targets.extend(near(&own[1], s));
            }
            let wires = self.wire_segs();
            let mut best: Option<(Vec<P>, P, usize)> = None;
            let cost = |w: &(Vec<P>, P, usize)| (w.2, w.0.windows(2).map(|s| (s[0].0 - s[1].0).abs() + (s[0].1 - s[1].1).abs()).sum::<f64>() + w.0.len() as f64 * 2.0);
            for s in &starts {
                let mut pts = self.points();
                pts.remove(&k(s.0, s.1));
                let mut free = targets.clone();
                free.push(*s);
                let mut round = self.wire_obstacles(&free);
                // Not over the points still to come: the wire is to pass each of them once.
                round.extend(chain[n + 2..].iter().map(|p| [p.0 - 0.4, p.1 - 0.4, p.0 + 0.4, p.1 + 0.4]));
                if let Some(w) = self.way(*s, &targets, &round, &round, &pts, &wires, &targets, f64::INFINITY, true) {
                    if best.as_ref().is_none_or(|b| {
                        let (n, o) = (cost(&w), cost(b));
                        n.0 < o.0 || n.0 == o.0 && n.1 < o.1
                    }) {
                        best = Some(w);
                    }
                }
            }
            let Some((path, _, over)) = best else {
                return Err(format!(
                    "no wire reaches ({}, {}) from ({}, {}): nothing changed. Choose points with a clear way from each to the next",
                    fmt(t.0),
                    fmt(t.1),
                    fmt(s.0),
                    fmt(s.1)
                ));
            };
            crossed += over;
            for w in path.windows(2) {
                if w[0] != w[1] {
                    let x = self.wire(w[0], w[1]);
                    self.push(x);
                }
            }
            joints.extend([path[0], *path.last().unwrap()]);
            if let Some(w) = path.windows(2).rev().find(|w| w[0] != w[1]) {
                let len = (w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs();
                going = ((w[1].0 - w[0].0) / len, (w[1].1 - w[0].1) / len);
            }
        }
        let end = *chain.last().unwrap();
        // What of a new stub no wire came to is cut off.
        if legs > 0 {
            for (i, (e, _)) in stubs.iter().enumerate() {
                if k(e.0, e.1) != k(pins[i].1.x, pins[i].1.y) && (pins.len() == 2 || k(e.0, e.1) != k(end.0, end.1)) {
                    self.cut_back(*e);
                }
            }
        }
        for j in joints {
            // The last point of a wire that ends there is a label's place, not a joint.
            if pins.len() == 2 || k(j.0, j.1) != k(end.0, end.1) {
                self.dot_if_needed(j);
            }
        }
        if pins.len() == 1 {
            let (p, q) = &pins[0];
            self.said.push(format!("wire       {}.{} out to ({}, {}) by {} point(s)", p.reference, pin_word(q), fmt(end.0), fmt(end.1), via.len()));
            return Ok((end, going));
        }
        let (a, b) = (&pins[0], &pins[1]);
        if crossed > 0 {
            self.said.push(format!("note       {}.{}: the wire crosses {crossed} other(s) on the way asked for", b.0.reference, b.1.number));
        }
        self.said.push(format!("wire       {}.{} joined to {}.{} by {} point(s)", b.0.reference, pin_word(&b.1), a.0.reference, pin_word(&a.1), via.len()));
        Ok((end, going))
    }

    /// The name of a wired net on a level stretch of its wire with clear paper above it: there
    /// it reads as the wire's name and lies on nothing. False when the name is to be a framed
    /// label (those stand at a wire's end) or no stretch has the room.
    fn label_on_wire(&mut self, pins: &[(Placed, PinAt)], name: &str) -> bool {
        let global = self.style.labels == "global" || self.on_other_sheets(name) || self.style.power == "labels" && self.is_power(name);
        if global || self.hier_here(name) {
            return false;
        }
        // The net's wires: those at the pins, and every wire that ends on one of them or has
        // one of them end on it.
        let segs = self.wire_segs();
        let on = wired_from(&segs, &pins.iter().map(|(_, q)| (q.x, q.y)).collect::<Vec<_>>());
        let pts = self.points();
        let mut taken: Vec<[f64; 4]> = self.label_rooms().into_iter().map(|x| x.1).collect();
        taken.extend(self.placed().iter().map(|x| x.bbox));
        taken.extend(self.field_boxes(&[]));
        for it in self.items().iter().filter(|it| it.head() == "sheet") {
            let (x, y, _) = at3(it);
            let s = it.child("size").map(|s| (num(s, 1), num(s, 2))).unwrap_or((0.0, 0.0));
            taken.push([x, y, x + s.0, y + s.1]);
        }
        let len = name.chars().count() as f64 * 1.27;
        // The net's wires as runs, pieces in one line taken together: level ones from the left,
        // upright ones from the top, the longest first.
        let runs = |level: bool| -> Vec<Seg> {
            let along = |p: &P| if level { p.0 } else { p.1 };
            let line = |p: &P| if level { p.1 } else { p.0 };
            let mut v: Vec<Seg> = segs.iter().zip(&on).filter(|(s, on)| **on && (line(&s.0) - line(&s.1)).abs() < 0.01 && (along(&s.0) - along(&s.1)).abs() > 0.01).map(|(s, _)| if along(&s.0) <= along(&s.1) { *s } else { (s.1, s.0) }).collect();
            v.sort_by(|a, b| line(&a.0).total_cmp(&line(&b.0)).then(along(&a.0).total_cmp(&along(&b.0))));
            let mut out: Vec<Seg> = Vec::new();
            for s in v {
                match out.last_mut() {
                    Some(l) if (line(&l.0) - line(&s.0)).abs() < 0.01 && along(&s.0) <= along(&l.1) + 0.01 => {
                        if along(&s.1) > along(&l.1) {
                            l.1 = s.1;
                        }
                    }
                    _ => out.push(s),
                }
            }
            out.sort_by(|a, b| (along(&b.1) - along(&b.0)).total_cmp(&(along(&a.1) - along(&a.0))));
            out
        };
        let (level, upright) = (runs(true), runs(false));
        let steps = |from: f64, to: f64| -> Vec<f64> {
            let mut v = Vec::new();
            let mut x = snap(from) + GRID;
            if x < from + 0.5 {
                x += GRID;
            }
            while x <= to - GRID + 0.01 && v.len() < 200 {
                v.push(x);
                x += GRID;
            }
            v
        };
        // Places to try, the best first: the point, the way the name reads from it, the run it
        // stands on, and whether it stands across the run.
        let mut tries: Vec<(P, P, Seg, bool)> = Vec::new();
        // Along a level run and inside it; then running past its end, either way.
        for (a, b) in &level {
            tries.extend(steps(a.0, b.0 + GRID).into_iter().filter(|x| x + len <= b.0 + 0.01).map(|x| ((x, a.1), (1.0, 0.0), (*a, *b), false)));
        }
        for (a, b) in &level {
            for x in steps(a.0, b.0) {
                tries.push(((x, a.1), (1.0, 0.0), (*a, *b), false));
                tries.push(((x, a.1), (-1.0, 0.0), (*a, *b), false));
            }
        }
        // Along an upright run, reading upward.
        for (a, b) in &upright {
            for y in steps(a.1, b.1).into_iter().rev() {
                tries.push(((a.0, y), (0.0, -1.0), (*a, *b), false));
            }
        }
        // Across the wire, as a flag on it: up or down from a level run, sideways from an upright.
        for (a, b) in &level {
            for x in steps(a.0, b.0) {
                tries.push(((x, a.1), (0.0, -1.0), (*a, *b), true));
                tries.push(((x, a.1), (0.0, 1.0), (*a, *b), true));
            }
        }
        for (a, b) in &upright {
            for y in steps(a.1, b.1) {
                tries.push(((a.0, y), (1.0, 0.0), (*a, *b), true));
                tries.push(((a.0, y), (-1.0, 0.0), (*a, *b), true));
            }
        }
        for (e, d, run, across) in tries {
            let room = label_room(false, name, e, angle_of(d), 1.27);
            // A little room round it, but not on the side its own wire lies along.
            let upward = d.1.abs() > 0.5;
            let wide = if upward { [room[0] - 0.3, room[1] - 0.3, room[2] + 0.1, room[3] + 0.3] } else { [room[0] - 0.3, room[1] - 0.3, room[2] + 0.3, room[3] + 0.1] };
            // A flag stands on its run, which is not in its way; every other wire is.
            let own = |p: &P, q: &P| across && on_segment(*p, run.0, run.1) && on_segment(*q, run.0, run.1);
            let clear = !pts.contains_key(&k(e.0, e.1)) && !taken.iter().any(|t| overlaps(&wide, t)) && !segs.iter().any(|(p, q)| !own(p, q) && check::inside(*p, *q, &wide).is_some());
            if clear {
                let l = self.label(name, e, d, false);
                self.push(l);
                self.said.push(format!("label      {name} on the wire at ({}, {})", fmt(e.0), fmt(e.1)));
                return true;
            }
        }
        false
    }

    /// Where the wires of a pin's net end and turn on this sheet, as it was read: places a new
    /// wire may join the net at. Not the ends of other pins, and only where a wire still ends.
    fn net_points(&self, reference: &str, number: &str, pts: &HashMap<(i64, i64), Vec<String>>) -> Vec<P> {
        let Some(sh) = self.sch.sheets.iter().find(|s| s.path == self.paths[0]) else { return Vec::new() };
        let Some(net) = sh.symbols.iter().filter(|y| y.reference == reference).find_map(|y| y.pins.iter().find(|q| q.number == number)).map(|q| q.net).filter(|n| *n != 0) else { return Vec::new() };
        let now: Vec<Seg> = self.items().iter().filter(|it| it.head() == "wire").map(wire_pts).filter(|w| w.len() == 2).map(|w| (w[0], w[1])).collect();
        // Only the wires that lead to this pin: pins joined by a name alone (a port at each)
        // have wires apart, and a wire between the two goes from the one's to the other's.
        let here: Vec<P> = self.placed().iter().filter(|p| p.reference == reference).flat_map(|p| p.pins.iter().filter(|q| q.number == number).map(|q| (q.x, q.y)).collect::<Vec<_>>()).collect();
        let led = wired_from(&now, &here);
        let name: Option<String> = self.sch.nets.get(net).map(|s| s.rsplit('/').next().unwrap_or(s).to_string());
        let mut v: Vec<P> = Vec::new();
        for w in sh.wires.iter().filter(|w| w.net == net) {
            // The wire as it was read must still be there.
            if !now.iter().zip(&led).any(|((a, b), led)| *led && (k(a.0, a.1) == k(w.a.0, w.a.1) && k(b.0, b.1) == k(w.b.0, w.b.1) || k(a.0, a.1) == k(w.b.0, w.b.1) && k(b.0, b.1) == k(w.a.0, w.a.1))) {
                continue;
            }
            // Its ends, and the grid points along it: a branch may leave it anywhere, with a dot.
            let len = (w.a.0 - w.b.0).abs() + (w.a.1 - w.b.1).abs();
            let square = (w.a.0 - w.b.0).abs() < 0.01 || (w.a.1 - w.b.1).abs() < 0.01;
            let steps = if square { (len / GRID).round() as usize } else { 1 };
            for i in 0..=steps.max(1) {
                let f = i as f64 / steps.max(1) as f64;
                let t = (snap_text(w.a.0 + (w.b.0 - w.a.0) * f), snap_text(w.a.1 + (w.b.1 - w.a.1) * f));
                let here = pts.get(&k(t.0, t.1));
                // Not at the end of a part's pin or a label; at a supply symbol's, as is usual,
                // and at the end of a wire where the net's own name stands (a port on a pin's
                // stub): the wire goes on from there.
                let own_name = |x: &str| (i == 0 || i == steps.max(1)) && x.strip_prefix("label ").is_some_and(|l| name.as_deref() == Some(l));
                let a_pin = here.is_some_and(|h| h.iter().any(|x| x.starts_with("pin ") && !x.starts_with("pin #") || x.starts_with("sheet pin ") || x.starts_with("label ") && !own_name(x)));
                if !a_pin && !v.iter().any(|x| k(x.0, x.1) == k(t.0, t.1)) {
                    v.push(t);
                }
            }
        }
        v
    }

    /// Where the references, values and other shown fields of the parts lie, roughly: what a new
    /// wire is not drawn through. Those lying over one of `free` (a pin the wire starts from) are
    /// left out: such a text is for `tidy` to move.
    pub(crate) fn field_boxes(&self, free: &[P]) -> Vec<[f64; 4]> {
        self.items().iter().filter(|it| it.head() == "symbol").flat_map(|it| shown_fields(it).into_iter().filter(|r| !free.iter().any(|p| p.0 > r[0] && p.0 < r[2] && p.1 > r[1] && p.1 < r[3]))).collect()
    }
}

/// Where a symbol's shown texts lie, by their length in letters.
pub(crate) fn shown_fields(it: &Sx) -> Vec<[f64; 4]> {
    let mut v = Vec::new();
    {
        {
            let (_, _, turn) = at3(it);
            let turned = (turn.round() as i64).rem_euclid(180) == 90;
            let flipped = it.child("mirror").and_then(|m| m.text(1)) == Some("y");
            for f in it.children("property") {
                let fx = f.child("effects");
                let hidden = f.child("hide").is_some_and(|h| h.text(1) != Some("no")) || fx.is_some_and(|e| e.flag("hide") || e.child("hide").is_some_and(|h| h.text(1) != Some("no")));
                let text = f.prop_value().unwrap_or("");
                if hidden || text.is_empty() || text == "~" {
                    continue;
                }
                let (x, y, a) = at3(f);
                let size = fx.and_then(|e| e.child("font")).and_then(|t| t.child("size")).map(|z| num(z, 1)).filter(|z| *z > 0.0).unwrap_or(1.27);
                let (len, half) = (text.chars().count() as f64 * size * 0.95, size * 0.6);
                let just = fx.and_then(|e| e.child("justify")).map(|j| if j.flag("left") { -1 } else if j.flag("right") { 1 } else { 0 }).unwrap_or(0) * if flipped { -1 } else { 1 };
                // From where along its line the text runs: from its point on, up to it, or about it.
                let (from, to) = match just {
                    -1 => (0.0, len),
                    1 => (-len, 0.0),
                    _ => (-len / 2.0, len / 2.0),
                };
                let upright = ((a.round() as i64).rem_euclid(180) == 90) != turned;
                let r = if upright { [x - half, y - to, x + half, y - from] } else { [x + from, y - half, x + to, y + half] };
                v.push(r);
            }
        }
    }
    v
}

impl Doc {
    /// The way for a new wire from `e` to one of `targets`: its corner points, the target met,
    /// and how many wires it crosses. A way of one or two corners that is clear, else the way
    /// round on the grid; `direct` is what the first keeps off, `round` what the second does.
    /// Where the style says so, a way that crosses no wire is taken wherever there is one,
    /// however far round it goes; one that crosses is taken only when `may_cross` and nothing
    /// else reaches. The texts of the parts are kept off either way.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn way(&self, e: P, targets: &[P], direct: &[[f64; 4]], round: &[[f64; 4]], pts: &HashMap<(i64, i64), Vec<String>>, wires: &[Seg], ours: &[P], max: f64, may_cross: bool) -> Option<(Vec<P>, P, usize)> {
        // Clear of the references and values where that costs little. A text can be moved off a
        // wire (tidy does), so a wire is not sent a long way round one, nor across another wire
        // to spare it.
        let clear = self.way_past(e, targets, direct, round, pts, wires, ours, max, may_cross, true);
        let over = self.way_past(e, targets, direct, round, pts, wires, ours, max, may_cross, false);
        let cost = |w: &(Vec<P>, P, usize)| w.0.windows(2).map(|s| (s[0].0 - s[1].0).abs() + (s[0].1 - s[1].1).abs()).sum::<f64>() + w.0.len() as f64 * 2.54;
        match (clear, over) {
            (Some(c), Some(o)) => Some(if o.2 < c.2 || o.2 == c.2 && cost(&o) + 5.08 < cost(&c) { o } else { c }),
            (c, o) => c.or(o),
        }
    }

    /// The way as `way` finds it, with the parts' references and values in the way or not.
    #[allow(clippy::too_many_arguments)]
    fn way_past(&self, e: P, targets: &[P], direct: &[[f64; 4]], round: &[[f64; 4]], pts: &HashMap<(i64, i64), Vec<String>>, wires: &[Seg], ours: &[P], max: f64, may_cross: bool, fields: bool) -> Option<(Vec<P>, P, usize)> {
        let mut free: Vec<P> = targets.to_vec();
        free.push(e);
        let mut texts = if fields { self.field_boxes(&free) } else { Vec::new() };
        // Nor across the front of a pin that has nothing at it yet: its own wire or stub is to
        // come out there.
        let mine = |q: &PinAt| free.iter().chain(ours).any(|t| k(t.0, t.1) == k(q.x, q.y));
        for p in self.placed().iter().filter(|x| !x.power) {
            for q in p.pins.iter().filter(|q| !mine(q) && pts.get(&k(q.x, q.y)).is_none_or(|v| v.iter().all(|x| x.starts_with("pin ")))) {
                let (a, b) = ((q.x + q.out.0 * 0.5, q.y + q.out.1 * 0.5), (q.x + q.out.0 * (self.style.stub + 0.3), q.y + q.out.1 * (self.style.stub + 0.3)));
                texts.push([a.0.min(b.0) - 0.3, a.1.min(b.1) - 0.3, a.0.max(b.0) + 0.3, a.1.max(b.1) + 0.3]);
            }
        }
        // Nor right along the side of a part: nearer than a grid step to its body only where a
        // pin is met straight on. A supply symbol is a wire's end, not a body.
        // The one pin on its side of a part, when it is the wire's own, may be met from the side
        // as well: a test point or a pull-up stands on its line so, with no step in the line.
        texts.extend(self.placed().iter().filter(|x| !x.power).map(|x| {
            let mut b = [x.bbox[0] - 0.9, x.bbox[1] - 0.9, x.bbox[2] + 0.9, x.bbox[3] + 0.9];
            for q in x.pins.iter().filter(|q| mine(q) && lone_pin(x, q)) {
                match way(q.out) {
                    "right" => b[2] = x.bbox[2] - 0.05,
                    "left" => b[0] = x.bbox[0] + 0.05,
                    "up" => b[1] = x.bbox[1] + 0.05,
                    _ => b[3] = x.bbox[3] - 0.05,
                }
            }
            b
        }));
        // Nor over a supply symbol or its name, nor touching them, but for one at the wire's
        // own ends.
        for p in self.placed().iter().filter(|x| x.power && !x.pins.iter().any(&mine)) {
            let grow = |r: [f64; 4]| [r[0] - 0.3, r[1] - 0.3, r[2] + 0.3, r[3] + 0.3];
            texts.push(grow(p.bbox));
            texts.extend(shown_fields(&self.items()[p.item]).into_iter().map(grow));
        }
        let direct: Vec<[f64; 4]> = direct.iter().chain(texts.iter()).copied().collect();
        let round: Vec<[f64; 4]> = round.iter().chain(texts.iter()).copied().collect();
        let avoid = self.style.crossings != "free";
        let straight = |clear_only: bool| -> Option<(Vec<P>, P, usize)> {
            let mut best: Option<(f64, Vec<P>, P, usize)> = None;
            for t in targets {
                for path in candidates(e, *t) {
                    let len: f64 = path.windows(2).map(|w| (w[0].0 - w[1].0).abs() + (w[0].1 - w[1].1).abs()).sum();
                    if len > max || !path_clear(&path, &direct, pts, wires, e, *t, ours) {
                        continue;
                    }
                    let over = crossed(&path, wires);
                    if clear_only && over > 0 {
                        continue;
                    }
                    let cost = len + path.len() as f64 * 2.0;
                    if best.as_ref().is_none_or(|b| cost < b.0) {
                        best = Some((cost, path, *t, over));
                    }
                }
            }
            best.map(|b| (b.1, b.2, b.3))
        };
        if let Some(b) = straight(avoid) {
            return Some(b);
        }
        if avoid {
            if let Some((path, t)) = maze::maze(e, targets, &round, pts, wires, ours, max, None) {
                return Some((path, t, 0));
            }
            if !may_cross {
                return None;
            }
            if let Some(b) = straight(false) {
                return Some(b);
            }
        }
        maze::maze(e, targets, &round, pts, wires, ours, max, Some(maze::CROSS)).map(|(path, t)| {
            let over = crossed(&path, wires);
            (path, t, over)
        })
    }

    /// Flag pins as not to be connected.
    pub fn noconnect(&mut self, specs: &[String]) -> Result<(), String> {
        for s in specs {
            for (p, q) in self.pins_of(s)? {
                let pts = self.points();
                let here = self.at_pin(&q, &pts);
                if here.iter().any(|x| x == "no-connect") {
                    continue;
                }
                if !here.is_empty() {
                    return Err(format!("{}.{} has {} at it: pcbcraft schematic disconnect it first", p.reference, q.number, here.join(", ")));
                }
                let u = self.uuid();
                self.push(Sx::list("no_connect", vec![Sx::list("at", vec![Sx::num(q.x), Sx::num(q.y)]), u]));
                self.said.push(format!("open       {}.{} flagged as not connected", p.reference, pin_word(&q)));
            }
        }
        Ok(())
    }

    /// Take away what joins a pin: its stub and the label or power symbol at the stub's end,
    /// wires out of it as far as the next branch, a flag on it.
    pub fn disconnect(&mut self, specs: &[String]) -> Result<(), String> {
        // Where wires branch in the drawing as it is: each cut stops there, also when an earlier
        // cut has left only two wires at a branch (it is still the others' join).
        let stops = self.branches();
        let loose_before = self.loose_ends();
        let names_before = self.loose_names();
        let mut cut: Vec<P> = Vec::new();
        for s in specs {
            cut.extend(self.pins_of(s)?.iter().map(|(_, q)| (q.x, q.y)));
        }
        let had = self.names_by(&cut);
        let mut unflagged: Vec<String> = Vec::new();
        for s in specs {
            for (p, q) in self.pins_of(s)? {
                if self.points().get(&k(q.x, q.y)).is_some_and(|v| v.iter().any(|x| x == "no-connect")) {
                    unflagged.push(format!("{}.{}", p.reference, q.number));
                }
                let was = self.named_net(&p.reference, &q.number);
                let n = self.cut_at_stopping(q.x, q.y, &p.reference, &stops);
                let back = was.map(|w| format!(" (it was on {w}: connect … --net {w} joins it back by that name)")).unwrap_or_default();
                self.said.push(format!("cut        {}.{}: {n} item(s) taken away{back}", p.reference, pin_word(&q)));
            }
        }
        // A cut that stopped at a branch can leave the branch's other wire leading to nothing:
        // it goes, back to where it joins something.
        let n = self.prune_loose(&loose_before);
        if n > 0 {
            self.said.push(format!("cut        {n} wire(s) left leading to nothing"));
        }
        self.prune_names(&names_before);
        self.names_back(had)?;
        // A pin flagged as not connected is open once the flag goes, and the electrical check
        // counts it: said, with the way to put the flags back once the pins stand where they go.
        if !unflagged.is_empty() {
            self.said.push(format!(
                "note       {} had the flag 'not connected', which went with the rest: the electrical check counts an open pin as an error. pcbcraft schematic noconnect FILE {} flags them again",
                unflagged.join(" "),
                unflagged.join(" ")
            ));
        }
        Ok(())
    }

    /// Wire ends that touch nothing: no other wire, pin, label, flag or sheet pin, and not on
    /// another wire's run.
    fn loose_ends(&self) -> HashSet<(i64, i64)> {
        let pts = self.points();
        let segs: Vec<(P, P)> = self.items().iter().filter(|it| it.head() == "wire").map(wire_pts).filter(|w| w.len() == 2).map(|w| (w[0], w[1])).collect();
        let mut out = HashSet::new();
        for (a, b) in &segs {
            for e in [*a, *b] {
                let here = pts.get(&k(e.0, e.1)).map(|v| v.iter().filter(|x| *x != "junction").count()).unwrap_or(0);
                let on_run = segs.iter().any(|(c, d)| k(c.0, c.1) != k(e.0, e.1) && k(d.0, d.1) != k(e.0, e.1) && on_segment(e, *c, *d));
                if here <= 1 && !on_run {
                    out.insert(k(e.0, e.1));
                }
            }
        }
        out
    }

    /// Local and global labels joined to nothing, by text and place: no pin, wire, flag or sheet
    /// pin at them nor a wire through them. A hierarchical label is the sheet's port, and one
    /// that stands alone is waited for (`connect` leads its net to it): it is not among these.
    fn loose_names(&self) -> HashSet<(String, (i64, i64))> {
        let pts = self.points();
        let runs: Vec<Vec<P>> = self.items().iter().filter(|it| matches!(it.head(), "wire" | "bus")).map(wire_pts).collect();
        let mut out = HashSet::new();
        for it in self.items().iter().filter(|it| matches!(it.head(), "label" | "global_label")) {
            let (x, y, _) = at3(it);
            let held = pts.get(&k(x, y)).is_some_and(|v| v.iter().any(|s| !s.starts_with("label ") && s != "junction"));
            if !held && !runs.iter().any(|r| r.windows(2).any(|s| on_segment((x, y), s[0], s[1]))) {
                out.insert((it.text(1).unwrap_or("").to_string(), k(x, y)));
            }
        }
        out
    }

    /// Take away the labels newly joined to nothing: the name of a wire that went, left standing
    /// where the wire ran.
    fn prune_names(&mut self, before: &HashSet<(String, (i64, i64))>) -> usize {
        let mut gone: Vec<(String, (i64, i64))> = self.loose_names().into_iter().filter(|n| !before.contains(n)).collect();
        if gone.is_empty() {
            return 0;
        }
        gone.sort();
        self.root.items_mut().unwrap().retain(|it| {
            !matches!(it.head(), "label" | "global_label") || {
                let (x, y, _) = at3(it);
                !gone.contains(&(it.text(1).unwrap_or("").to_string(), k(x, y)))
            }
        });
        let which: Vec<String> = gone.iter().map(|(t, p)| format!("{t} at ({}, {})", fmt(p.0 as f64 / 100.0), fmt(p.1 as f64 / 100.0))).collect();
        self.said.push(format!("cut        {} label(s) joined to nothing: {}", gone.len(), which.join(", ")));
        gone.len()
    }

    /// The labels and supply symbols on the wires at these points, each with the pins it names.
    fn names_by(&self, at: &[P]) -> Vec<NameOn> {
        let segs = self.wire_segs();
        let near = wired_from(&segs, at);
        let on = |p: P, led: &[bool]| segs.iter().zip(led).any(|((a, b), l)| *l && on_segment(p, *a, *b));
        let placed = self.placed();
        let mut names: Vec<(P, NameOn)> = Vec::new();
        for it in self.items().iter().filter(|it| matches!(it.head(), "label" | "global_label")) {
            let (x, y, _) = at3(it);
            names.push(((x, y), NameOn { name: it.text(1).unwrap_or("").to_string(), global: it.head() == "global_label", symbol: None, pins: Vec::new() }));
        }
        for p in placed.iter().filter(|p| p.power && p.lib_id != "power:PWR_FLAG") {
            names.extend(p.pins.iter().map(|q| ((q.x, q.y), NameOn { name: p.value.clone(), global: true, symbol: Some((p.reference.clone(), p.lib_id.clone())), pins: Vec::new() })));
        }
        names
            .into_iter()
            .filter(|n| on(n.0, &near))
            .map(|(p, n)| {
                let led = wired_from(&segs, &[p]);
                let pins = placed.iter().filter(|p| !p.power).flat_map(|p| p.pins.iter().filter(|q| on((q.x, q.y), &led)).map(|q| (p.reference.clone(), p.unit, q.number.clone())).collect::<Vec<_>>()).collect();
                NameOn { pins, ..n }
            })
            .collect()
    }

    /// Pins still wired whose net's name went with a cut elsewhere on the wire: the name is put
    /// on what is left of it, as it was: a label, a global one, a supply symbol.
    fn names_back(&mut self, had: Vec<NameOn>) -> Result<(), String> {
        for h in had {
            let mut left: Vec<(Placed, PinAt)> = self.placed().iter().flat_map(|p| p.pins.iter().filter(|q| h.pins.contains(&(p.reference.clone(), p.unit, q.number.clone()))).map(|q| (p.clone(), q.clone())).collect::<Vec<_>>()).collect();
            while let Some(first) = left.first() {
                let segs = self.wire_segs();
                let led = wired_from(&segs, &[(first.1.x, first.1.y)]);
                let on = |p: P| segs.iter().zip(&led).any(|((a, b), l)| *l && on_segment(p, *a, *b));
                let (here, rest): (Vec<_>, Vec<_>) = left.iter().enumerate().partition(|(i, (_, q))| *i == 0 || on((q.x, q.y)));
                let here: Vec<(Placed, PinAt)> = here.into_iter().map(|x| x.1.clone()).collect();
                let rest: Vec<(Placed, PinAt)> = rest.into_iter().map(|x| x.1.clone()).collect();
                let named = self.items().iter().filter(|it| matches!(it.head(), "label" | "global_label" | "hierarchical_label")).any(|it| {
                    let (x, y, _) = at3(it);
                    on((x, y))
                }) || self.placed().iter().any(|p| p.power && p.lib_id != "power:PWR_FLAG" && p.pins.iter().any(|q| on((q.x, q.y))));
                left = rest;
                if named || !led.iter().any(|l| *l) {
                    continue;
                }
                let (p, q) = here[0].clone();
                let whose = here.iter().take(6).map(|(p, q)| format!("{}.{}", p.reference, q.number)).collect::<Vec<_>>().join(" ");
                if let Some((_, id)) = &h.symbol {
                    self.power_id_at(&p, &q, id, &h.name)?;
                } else if h.global || !self.label_on_wire(&here, &h.name) {
                    let l = self.label(&h.name, (q.x, q.y), q.out, h.global);
                    self.push(l);
                }
                self.said.push(format!("name       {} put back for {whose}: it stood on the piece that was cut", h.name));
            }
        }
        Ok(())
    }

    /// Take away every local and global label of the sheet that is joined to nothing.
    pub fn remove_loose_labels(&mut self) {
        if self.prune_names(&HashSet::new()) == 0 {
            self.said.push("note       no local or global label on this sheet is joined to nothing".into());
        }
    }

    /// Supply symbols whose names are written over each other: both, and where.
    pub fn supply_names_on_each_other(&self) -> Vec<(String, String, (f64, f64))> {
        let names: Vec<(String, [f64; 4])> = self.placed().iter().filter(|p| p.power).flat_map(|p| self.shown(&self.items()[p.item]).into_iter().filter(|s| s.name == "Value").map(|s| (format!("{} ({})", p.value, p.reference), s.bbox)).collect::<Vec<_>>()).collect();
        let mut out = Vec::new();
        for (n, (an, a)) in names.iter().enumerate() {
            let inner = [a[0] + 0.3, a[1] + 0.3, a[2] - 0.3, a[3] - 0.3];
            for (bn, b) in &names[n + 1..] {
                if overlaps(&inner, b) {
                    out.push((an.clone(), bn.clone(), ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0)));
                }
            }
        }
        out
    }

    /// Take away wires with an end newly touching nothing, until none is left; a junction dot
    /// at such an end goes with them.
    fn prune_loose(&mut self, before: &HashSet<(i64, i64)>) -> usize {
        let mut n = 0;
        loop {
            let loose: HashSet<(i64, i64)> = self.loose_ends().into_iter().filter(|p| !before.contains(p)).collect();
            if loose.is_empty() {
                return n;
            }
            let v = self.root.items_mut().unwrap();
            let len = v.len();
            v.retain(|it| match it.head() {
                "wire" => !wire_pts(it).iter().any(|p| loose.contains(&k(p.0, p.1))),
                _ => true,
            });
            let removed = len - v.len();
            if removed == 0 {
                return n;
            }
            n += removed;
            v.retain(|it| it.head() != "junction" || {
                let (x, y, _) = at3(it);
                !loose.contains(&k(x, y))
            });
        }
    }

    /// Remove what hangs off a point: the wires out of it, on through bends, up to the first
    /// point where something else is (a pin, a label kept by others, a branch). What sits at a
    /// dead end (a label, a power symbol, a flag) goes too, as does a flag or label on the point.
    /// Points where three or more wire ends meet, or a junction dot stands.
    fn branches(&self) -> HashSet<(i64, i64)> {
        let mut ends: HashMap<(i64, i64), usize> = HashMap::new();
        for it in self.items().iter().filter(|it| it.head() == "wire") {
            let p = wire_pts(it);
            if p.len() == 2 {
                *ends.entry(k(p[0].0, p[0].1)).or_default() += 1;
                *ends.entry(k(p[1].0, p[1].1)).or_default() += 1;
            }
        }
        let mut out: HashSet<(i64, i64)> = ends.into_iter().filter(|(_, n)| *n >= 3).map(|(p, _)| p).collect();
        for it in self.items().iter().filter(|it| it.head() == "junction") {
            let (x, y, _) = at3(it);
            out.insert(k(x, y));
        }
        out
    }

    fn cut_at(&mut self, x: f64, y: f64, own: &str) -> usize {
        self.cut_at_stopping(x, y, own, &HashSet::new())
    }

    fn cut_at_stopping(&mut self, x: f64, y: f64, _own: &str, stops: &HashSet<(i64, i64)>) -> usize {
        let wires: Vec<(usize, P, P)> = self.items().iter().enumerate().filter(|(_, it)| it.head() == "wire").filter_map(|(i, it)| {
            let p = wire_pts(it);
            (p.len() == 2).then(|| (i, p[0], p[1]))
        }).collect();
        let mut ends: HashMap<(i64, i64), usize> = HashMap::new();
        for (_, a, b) in &wires {
            *ends.entry(k(a.0, a.1)).or_default() += 1;
            *ends.entry(k(b.0, b.1)).or_default() += 1;
        }
        let placed = self.placed();
        let pin_at: HashSet<(i64, i64)> = placed.iter().filter(|p| !p.power).flat_map(|p| p.pins.iter().map(|q| k(q.x, q.y)).collect::<Vec<_>>()).collect();
        let power_at: HashMap<(i64, i64), usize> = placed.iter().filter(|p| p.power).flat_map(|p| p.pins.iter().map(|q| (k(q.x, q.y), p.item)).collect::<Vec<_>>()).collect();
        let label_at: HashSet<(i64, i64)> = self.items().iter().filter(|it| matches!(it.head(), "label" | "global_label" | "hierarchical_label")).map(|it| {
            let (lx, ly, _) = at3(it);
            k(lx, ly)
        }).collect();
        let mut gone: Vec<usize> = Vec::new();
        let mut clear: Vec<(i64, i64)> = vec![k(x, y)]; // points whose labels and flags go
        let mut todo = vec![k(x, y)];
        let mut seen: HashSet<(i64, i64)> = HashSet::new();
        while let Some(pt) = todo.pop() {
            if !seen.insert(pt) {
                continue;
            }
            for (i, a, b) in &wires {
                if gone.contains(i) {
                    continue;
                }
                let o = if k(a.0, a.1) == pt {
                    k(b.0, b.1)
                } else if k(b.0, b.1) == pt {
                    k(a.0, a.1)
                } else {
                    continue;
                };
                gone.push(*i);
                let n = ends.get(&o).copied().unwrap_or(0);
                if pin_at.contains(&o) {
                    continue;
                }
                if n == 1 {
                    // A dead end: what is there was this wire's.
                    clear.push(o);
                    if let Some(item) = power_at.get(&o) {
                        gone.push(*item);
                    }
                } else if n == 2 && !label_at.contains(&o) && !power_at.contains_key(&o) && !stops.contains(&o) {
                    todo.push(o);
                }
            }
        }
        // A hierarchical label is the sheet's port: it goes only when another of its name stays.
        // When every one of a name is cut free, the first stays and the others go.
        let port_kept = |name: &str, here: usize| {
            self.items().iter().enumerate().any(|(j, o)| {
                let (ox, oy, _) = at3(o);
                o.head() == "hierarchical_label" && o.text(1) == Some(name) && j != here && (!clear.contains(&k(ox, oy)) || j < here)
            })
        };
        // The last port of a name, cut free at a stub's end, comes back to the pin: a port
        // joined to nothing would be an error, and the pin is where it belongs.
        let mut home: Vec<usize> = Vec::new();
        for (i, it) in self.items().iter().enumerate() {
            let port = it.head() == "hierarchical_label" && port_kept(it.text(1).unwrap_or(""), i);
            if matches!(it.head(), "label" | "global_label" | "no_connect") || port {
                let (lx, ly, _) = at3(it);
                if clear.contains(&k(lx, ly)) {
                    gone.push(i);
                }
            } else if it.head() == "hierarchical_label" {
                let (lx, ly, _) = at3(it);
                if clear.contains(&k(lx, ly)) && k(lx, ly) != k(x, y) {
                    home.push(i);
                }
            }
            if it.head() == "junction" {
                let (lx, ly, _) = at3(it);
                // A dot where fewer than three wires are left.
                let left = wires.iter().filter(|(j, a, b)| !gone.contains(j) && (k(a.0, a.1) == k(lx, ly) || k(b.0, b.1) == k(lx, ly))).count();
                if left < 3 && seen.contains(&k(lx, ly)) || left < 3 && wires.iter().any(|(j, a, b)| gone.contains(j) && (k(a.0, a.1) == k(lx, ly) || k(b.0, b.1) == k(lx, ly))) {
                    gone.push(i);
                }
            }
        }
        // A power symbol right on the point.
        if let Some(item) = power_at.get(&k(x, y)) {
            gone.push(*item);
        }
        gone.sort_unstable();
        gone.dedup();
        let n = gone.len();
        let v = self.root.items_mut().unwrap();
        for i in home {
            if let Some(Sx::List(parts)) = v.get_mut(i) {
                if let Some(at) = parts.iter_mut().find(|c| c.head() == "at") {
                    let a = at.f64(3).unwrap_or(0.0);
                    *at = Sx::list("at", vec![Sx::num(x), Sx::num(y), Sx::num(a)]);
                }
            }
        }
        for i in gone.into_iter().rev() {
            v.remove(i);
        }
        n
    }

    // ------------------------------------------------------------ changing and removing

    /// Change a part: its fields, reference, place or turn. Whatever was joined to its pins by
    /// stubs goes with it; wires drawn further are stretched to the pins' new places.
    pub fn set(&mut self, reference: &str, o: &SetOptions) -> Result<(), String> {
        let first = self.first_ref(reference);
        if first != reference && self.paths.len() > 1 {
            self.said.push(format!("shared     {reference} is {first} of this sheet, used {} times: what is set holds for every use", self.paths.len()));
        }
        let reference = first.as_str();
        let placed: Vec<Placed> = self.placed().into_iter().filter(|p| p.reference == reference).collect();
        if placed.is_empty() {
            return Err(self.missing(reference));
        }
        let moving = o.at.is_some() || o.by.is_some() || o.rot.is_some() || o.mirror.is_some();
        if moving && placed.len() > 1 && o.unit.is_none() {
            return Err(format!("{reference} is on the sheet as {} units: say which with --unit N", placed.len()));
        }
        if let Some(new) = &o.reference {
            if self.used_refs().contains(new) {
                return Err(format!("{new} is taken already"));
            }
        }
        let path0 = self.paths[0].clone();
        for p in &placed {
            let item = p.item;
            let s = &mut self.root.items_mut().unwrap()[item];
            let v = s.items_mut().unwrap();
            for (name, val) in o.value.iter().map(|x| ("Value", x)).chain(o.footprint.iter().map(|x| ("Footprint", x))) {
                set_prop(v, name, val, false);
            }
            for (k2, val) in &o.fields {
                if val.is_empty() {
                    v.retain(|x| !(x.head() == "property" && x.text(1) == Some(k2)));
                } else {
                    set_prop(v, k2, val, true);
                }
            }
            if let Some(d) = o.dnp {
                for x in v.iter_mut() {
                    if x.head() == "dnp" {
                        *x = Sx::list("dnp", vec![yes_no(d)]);
                    }
                }
            }
            if let Some(new) = &o.reference {
                set_prop(v, "Reference", new, false);
                for x in v.iter_mut() {
                    if x.head() == "instances" {
                        for pr in x.items_mut().unwrap().iter_mut() {
                            if pr.head() != "project" {
                                continue;
                            }
                            for pa in pr.items_mut().unwrap().iter_mut() {
                                if pa.head() == "path" && pa.text(1) == Some(path0.as_str()) {
                                    for r in pa.items_mut().unwrap().iter_mut() {
                                        if r.head() == "reference" {
                                            *r = Sx::list("reference", vec![Sx::str(new.as_str())]);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        // Files from KiCad 6 keep each part's reference, value and footprint once more in a table at
        // the end, and the netlist is made from that table: it must say the same.
        if o.value.is_some() || o.footprint.is_some() || o.reference.is_some() {
            for t in self.root.items_mut().unwrap().iter_mut().filter(|x| x.head() == "symbol_instances") {
                for pa in t.items_mut().unwrap().iter_mut().filter(|x| x.head() == "path") {
                    if pa.child("reference").and_then(|r| r.text(1)) != Some(reference) {
                        continue;
                    }
                    for x in pa.items_mut().unwrap().iter_mut() {
                        let new = match x.head() {
                            "value" => o.value.as_ref(),
                            "footprint" => o.footprint.as_ref(),
                            "reference" => o.reference.as_ref(),
                            _ => None,
                        };
                        if let Some(n) = new {
                            *x = Sx::list(x.head().to_string().as_str(), vec![Sx::str(n.as_str())]);
                        }
                    }
                }
            }
        }
        let name = o.reference.clone().unwrap_or(reference.to_string());
        let mut what = Vec::new();
        if let Some(v) = &o.value {
            what.push(format!("value {v}"));
        }
        if let Some(v) = &o.footprint {
            what.push(format!("footprint {v}"));
        }
        for (k2, v) in &o.fields {
            what.push(if v.is_empty() { format!("{k2} taken away") } else { format!("{k2} {v}") });
        }
        if let Some(d) = o.dnp {
            what.push(if d { "not fitted".into() } else { "fitted".into() });
        }
        if o.reference.is_some() {
            what.push(format!("now {name}"));
        }
        if moving {
            let p = placed.iter().find(|p| o.unit.is_none_or(|u| p.unit == u)).ok_or("no such unit of it on the sheet")?.clone();
            self.move_part(&p, o)?;
            // Found again by its name: its place among the items is another after the move.
            let at = self.placed().into_iter().find(|x| x.reference == name && x.unit == p.unit).map(|x| (x.place.x, x.place.y)).unwrap_or((p.place.x, p.place.y));
            what.push(format!("now at ({}, {}) turned {}°", fmt(at.0), fmt(at.1), o.rot.unwrap_or(p.place.rot)));
        }
        self.said.push(format!("changed    {reference}: {}", if what.is_empty() { "nothing asked".into() } else { what.join(", ") }));
        self.refs.push(name);
        Ok(())
    }

    fn move_part(&mut self, p: &Placed, o: &SetOptions) -> Result<(), String> {
        self.move_parts(&[(p.clone(), o.clone())])
    }

    /// Move parts, each to its new place, as one change: every part is lifted off with what
    /// hangs on its pins, all are put down, the wires that went further are drawn again to where
    /// the pins are now, and what hung is hung back. A part may so come to rest where another
    /// of them stood. When a pin would come to rest on something, or a wire cannot follow
    /// without crossing, nothing is changed.
    pub(crate) fn move_parts(&mut self, moves: &[(Placed, SetOptions)]) -> Result<(), String> {
        let before = self.root.clone();
        let told = self.said.len();
        let done = self.move_parts_inner(moves);
        if done.is_err() {
            self.root = before;
            self.said.truncate(told);
            return done;
        }
        // A part turned has its texts put beside it anew; one only moved, where they now lie
        // on something.
        for (p, o) in moves {
            let name = o.reference.clone().unwrap_or(p.reference.clone());
            self.settle_fields_of(&[name], o.rot.is_some_and(|r| r.rem_euclid(360.0) != p.place.rot.rem_euclid(360.0)) || o.mirror.is_some());
        }
        done
    }

    fn move_parts_inner(&mut self, moves: &[(Placed, SetOptions)]) -> Result<(), String> {
        // Off the sheet: what hangs on each pin by a stub goes, the longer wires stay.
        let lifted: Vec<Lifted> = moves.iter().map(|(p, _)| self.lift(p)).collect();
        // Down at the new places.
        let mut now: Vec<Placed> = Vec::new();
        for ((p, o), l) in moves.iter().zip(&lifted) {
            now.push(self.put_down(p, o, &l.name)?);
        }
        // Not on another part: two drawn on each other read as neither.
        {
            let bodies = self.bodies();
            for n in &now {
                let Some((_, name, a)) = bodies.iter().find(|b| b.0 == n.item) else { continue };
                let inner = [a[0] + 0.2, a[1] + 0.2, a[2] - 0.2, a[3] - 0.2];
                if inner[0] >= inner[2] || inner[1] >= inner[3] {
                    continue;
                }
                if let Some((_, other, r)) = bodies.iter().find(|b| b.0 != n.item && &b.1 != name && overlaps(&inner, &b.2)) {
                    return Err(format!(
                        "{name} would lie on {other} at ({}, {}): nothing changed. Choose another place, or move that one as well in the same command",
                        fmt((inner[0].max(r[0]) + inner[2].min(r[2])) / 2.0),
                        fmt((inner[1].max(r[1]) + inner[3].min(r[3])) / 2.0)
                    ));
                }
            }
        }
        // The longer wires' ends go with their pins.
        for (l, n) in lifted.iter().zip(&now) {
            for (uuid, end, number) in &l.long {
                let Some(q) = n.pins.iter().find(|q| &q.number == number) else { continue };
                if let Some(w) = self.root.items_mut().unwrap().iter_mut().find(|w| w.head() == "wire" && w.child("uuid").and_then(|u| u.text(1)) == Some(uuid.as_str())) {
                    if let Some(pts) = w.child_mut("pts").and_then(|p| p.items_mut()) {
                        let xy: Vec<usize> = pts.iter().enumerate().filter(|(_, x)| x.head() == "xy").map(|(i, _)| i).collect();
                        let idx = if *end == 0 { xy[0] } else { *xy.last().unwrap() };
                        pts[idx] = Sx::list("xy", vec![Sx::num(q.x), Sx::num(q.y)]);
                    }
                }
            }
        }
        // A pin must not come to rest on something else: that would join it there. On a wire,
        // a label or a pin of its own net it may: that is joined to it already.
        let sheet = self.sch.sheets.iter().find(|s| s.path == self.paths[0]);
        let net_of = |reference: &str, number: &str| sheet.and_then(|sh| sh.symbols.iter().filter(|y| y.reference == reference).find_map(|y| y.pins.iter().find(|q| q.number == number))).map(|q| q.net).filter(|n| *n > 0);
        let moved: HashSet<String> = lifted.iter().flat_map(|l| l.long.iter().map(|x| x.0.clone())).collect();
        for ((l, n), (was, _)) in lifted.iter().zip(&now).zip(moves) {
            let own: HashSet<&str> = l.long.iter().map(|x| x.0.as_str()).collect();
            let pts = self.points();
            for q in &n.pins {
                let net = net_of(&was.reference, &q.number);
                // A wire that stands where it stood is on the net it was on.
                let same_wire = |w: &Sx| {
                    let (uuid, pt) = (w.child("uuid").and_then(|u| u.text(1)).unwrap_or(""), wire_pts(w));
                    !moved.contains(uuid) && net.is_some() && sheet.is_some_and(|sh| sh.wires.iter().any(|x| x.net == net.unwrap() && (k(x.a.0, x.a.1) == k(pt[0].0, pt[0].1) && k(x.b.0, x.b.1) == k(pt[1].0, pt[1].1) || k(x.a.0, x.a.1) == k(pt[1].0, pt[1].1) && k(x.b.0, x.b.1) == k(pt[0].0, pt[0].1))))
                };
                let on_wire = self.items().iter().filter(|w| w.head() == "wire" && !own.contains(w.child("uuid").and_then(|u| u.text(1)).unwrap_or(""))).any(|w| {
                    let pt = wire_pts(w);
                    pt.len() == 2 && on_segment((q.x, q.y), pt[0], pt[1]) && !same_wire(w)
                });
                let name = net.and_then(|i| self.sch.nets.get(i)).map(|s| s.rsplit('/').next().unwrap_or(s).to_string());
                let same_thing = |x: &str| {
                    if let Some(l) = x.strip_prefix("label ") {
                        return name.as_deref() == Some(l);
                    }
                    if let Some((r, num)) = x.strip_prefix("pin ").and_then(|pq| pq.rsplit_once('.')) {
                        return net.is_some() && net_of(r, num) == net;
                    }
                    x == "junction"
                };
                let on_point = pts.get(&k(q.x, q.y)).is_some_and(|v| v.iter().any(|x| x != "wire" && x != &format!("pin {}.{}", n.reference, q.number) && !same_thing(x)));
                if on_wire || on_point {
                    return Err(format!("{}.{} would come to rest on {} at ({}, {}), joining it there: choose another place", n.reference, q.number, if on_wire { "a wire" } else { "something" }, fmt(q.x), fmt(q.y)));
                }
            }
        }
        // A wire that now runs askew is drawn again from the pin to where it went, square and
        // round what is in the way, crossing nothing where the style keeps wires from crossing.
        for (l, n) in lifted.iter().zip(&now) {
            for (uuid, end, number) in &l.long {
                let Some(i) = self.items().iter().position(|w| w.head() == "wire" && w.child("uuid").and_then(|u| u.text(1)) == Some(uuid.as_str())) else { continue };
                let w = wire_pts(&self.items()[i]);
                if w.len() != 2 || (w[0].0 - w[1].0).abs() < 0.01 || (w[0].1 - w[1].1).abs() < 0.01 {
                    continue;
                }
                let (a, b) = if *end == 0 { (w[0], w[1]) } else { (w[1], w[0]) };
                self.root.items_mut().unwrap().remove(i);
                let mut pts = self.points();
                pts.remove(&k(a.0, a.1));
                let wires = self.wire_segs();
                let round = self.wire_obstacles(&[a, b]);
                let Some((path, t, _)) = self.way(a, &[b], &round, &round, &pts, &wires, &[b], f64::INFINITY, false) else {
                    return Err(format!(
                        "the wire at {}.{number} cannot follow it to ({}, {}) without crossing or touching something: nothing changed. pcbcraft schematic disconnect FILE {}.{number} first, move the part, and connect the pin again",
                        n.reference,
                        fmt(a.0),
                        fmt(a.1),
                        n.reference
                    ));
                };
                for s in path.windows(2) {
                    if s[0] != s[1] {
                        let x = self.wire(s[0], s[1]);
                        self.push(x);
                    }
                }
                self.dot_if_needed(t);
            }
        }
        // A pin that sat on a line: the line stays, with a dot, and a short wire to the pin.
        for (l, n) in lifted.iter().zip(&now) {
            for (number, was) in &l.tees {
                let Some(q) = n.pins.iter().find(|q| &q.number == number) else { continue };
                if k(q.x, q.y) == k(was.0, was.1) {
                    continue;
                }
                let mut pts = self.points();
                pts.remove(&k(q.x, q.y));
                let wires = self.wire_segs();
                let round = self.wire_obstacles(&[*was, (q.x, q.y)]);
                let Some((path, _, _)) = self.way(*was, &[(q.x, q.y)], &round, &round, &pts, &wires, &[(q.x, q.y)], f64::INFINITY, false) else {
                    return Err(format!("{}.{number} sat on a line at ({}, {}), and no wire reaches it from there at its new place: nothing changed", n.reference, fmt(was.0), fmt(was.1)));
                };
                for s in path.windows(2) {
                    if s[0] != s[1] {
                        let x = self.wire(s[0], s[1]);
                        self.push(x);
                    }
                }
                self.said.push(format!("wire       {}.{number}: the line it sat on stays, a wire from ({}, {}) leads to it", n.reference, fmt(was.0), fmt(was.1)));
            }
        }
        // Put back what hung off each pin.
        for (l, n) in lifted.into_iter().zip(&now) {
            for (number, h) in l.hangs {
                let Some(q) = n.pins.iter().find(|q| q.number == number) else { continue };
                for x in h {
                    match x {
                        Hang::Label(name) => self.label_at_stub(n, q, &name)?,
                        Hang::Port(name, shape) => {
                            self.label_at_stub(n, q, &name)?;
                            // The port keeps the shape it had (input, output …).
                            if let Some(last) = self.root.items_mut().unwrap().last_mut().filter(|it| it.head() == "hierarchical_label" && it.text(1) == Some(name.as_str())) {
                                if let Some(sh) = last.child_mut("shape") {
                                    *sh = Sx::list("shape", vec![Sx::atom(shape.as_str())]);
                                }
                            }
                        }
                        Hang::Power(name) => self.power_at(n, q, &name)?,
                        Hang::Flag => {
                            let u = self.uuid();
                            self.push(Sx::list("no_connect", vec![Sx::list("at", vec![Sx::num(q.x), Sx::num(q.y)]), u]));
                        }
                        Hang::Wire(..) => {}
                    }
                }
            }
        }
        // The labels put back said so: not news.
        self.said.retain(|s| !s.starts_with("label ") && !s.starts_with("power "));
        Ok(())
    }

    /// A port (hierarchical label) to a place of its own, to stand there joined to nothing until
    /// a pin is wired to it. One that hangs at a pin's stub leaves the pin, which is then off
    /// the net; one on a longer wire of its net stays, for that would take the name off the wire.
    fn move_port(&mut self, name: &str, to: Option<P>, by: Option<P>, rot: Option<f64>) -> Result<(), String> {
        let found: Vec<usize> = self.items().iter().enumerate().filter(|(_, l)| l.head() == "hierarchical_label" && l.text(1) == Some(name)).map(|(i, _)| i).collect();
        if found.len() != 1 {
            return Err(format!("{} ports named {name} on this sheet: pcbcraft schematic connect FILE PIN --net {name} --via X,Y gives the one on that pin's wire its place", found.len()));
        }
        let i = found[0];
        let (x, y, a) = at3(&self.items()[i]);
        let g = self.style.grid;
        let grid = |v: f64| (v / g).round() * g;
        let e = match (to, by) {
            (Some(t), _) => (grid(t.0), grid(t.1)),
            (None, Some(d)) => (grid(x + d.0), grid(y + d.1)),
            _ => (x, y),
        };
        // At a new place it reads to the right until a wire comes to it, unless turned here.
        let angle = rot.map(|r| r.rem_euclid(360.0)).unwrap_or(if k(e.0, e.1) == k(x, y) { a } else { 0.0 });
        let mut port = self.root.items_mut().unwrap().remove(i);
        if k(e.0, e.1) != k(x, y) {
            // What it stood on: nothing, a pin's end, the stub of one pin, or more.
            let pts = self.points();
            let segs = self.wire_segs();
            let led = wired_from(&segs, &[(x, y)]);
            let wires = led.iter().filter(|l| **l).count();
            let pins: Vec<String> = pts
                .iter()
                .filter(|(p, _)| {
                    let pp = (p.0 as f64 / 100.0, p.1 as f64 / 100.0);
                    k(pp.0, pp.1) == k(x, y) || segs.iter().zip(&led).any(|((a, b), l)| *l && on_segment(pp, *a, *b))
                })
                .flat_map(|(_, v)| v.iter().filter_map(|w| w.strip_prefix("pin ").filter(|w| !w.starts_with('#')).map(String::from)).collect::<Vec<_>>())
                .collect();
            if wires > 1 || pins.len() > 1 {
                return Err(format!("{name} stands on a wire of its net: pcbcraft schematic connect FILE PIN --net {name} --via X,Y gives it another place and keeps the wire's name"));
            }
            self.cut_back((x, y));
            if let Some(pin) = pins.first() {
                self.said.push(format!("note       {pin} is off {name} until it is wired to the port again: pcbcraft schematic connect FILE {pin} --net {name}"));
            }
            // Where it comes to: clear paper, or it would be joined there.
            let pts = self.points();
            if pts.contains_key(&k(e.0, e.1)) || self.wire_segs().iter().any(|(a, b)| on_segment(e, *a, *b)) {
                return Err(format!("{name}@{},{}: something is joined there already: nothing changed. A port moved by itself stands on clear paper, and connect wires a pin to it", fmt(e.0), fmt(e.1)));
            }
            if let Some(part) = self.placed().iter().find(|p| !p.power && e.0 > p.bbox[0] - 0.9 && e.0 < p.bbox[2] + 0.9 && e.1 > p.bbox[1] - 0.9 && e.1 < p.bbox[3] + 0.9) {
                return Err(format!("{name}@{},{}: that is in or right beside {}: nothing changed", fmt(e.0), fmt(e.1), part.reference));
            }
        }
        turn_label(&mut port, e, angle);
        self.push(port);
        self.said.push(format!("moved      port {name}: now at ({}, {}) turned {angle}°", fmt(e.0), fmt(e.1)));
        Ok(())
    }

    /// Where a part's pins would be were it at `place`.
    fn pins_if(&self, p: &Placed, place: &Place) -> Vec<PinAt> {
        let s = &self.items()[p.item];
        let lib_id = s.child("lib_id").and_then(|l| l.text(1)).unwrap_or("").to_string();
        let lib_name = s.child("lib_name").and_then(|l| l.text(1)).unwrap_or(&lib_id).to_string();
        let Some(lib) = self.lib(&lib_name).or_else(|| self.lib(&lib_id)) else { return Vec::new() };
        let style = s.child("convert").or_else(|| s.child("body_style")).and_then(|c| c.f64(1)).unwrap_or(1.0) as u32;
        shape(lib, p.unit, style, place).1
    }

    /// Move several parts in one change: all of them, or none. Each is `REF@X,Y` (the part's
    /// own point there), `REF.PIN@X,Y` (that pin there), or `REF+DX,DY`, with `/ROT` after it to
    /// turn it as well; `REF/ROT` only turns.
    pub fn move_many(&mut self, items: &[String]) -> Result<(), String> {
        let (root, said) = (self.root.clone(), self.said.len());
        let done = self.move_many_inner(items);
        if done.is_err() {
            self.root = root;
            self.said.truncate(said);
        }
        done
    }

    fn move_many_inner(&mut self, items: &[String]) -> Result<(), String> {
        let mut moves: Vec<(Placed, SetOptions)> = Vec::new();
        // Ports named for a place of their own: the name, to, by, turned.
        let mut ports: Vec<PortMove> = Vec::new();
        let form = "REF@X,Y, REF.PIN@X,Y or REF+DX,DY, with /ROT after it to turn; a port by its name, PORT@X,Y";
        let pair = |v: &str, it: &str| -> Result<P, String> {
            let (a, b) = v.split_once(',').ok_or_else(|| format!("{it}: {form}"))?;
            Ok((a.trim().parse().map_err(|_| format!("{it}: {form}"))?, b.trim().parse().map_err(|_| format!("{it}: {form}"))?))
        };
        for it in items {
            let (body, rot) = match it.rsplit_once('/') {
                Some((b, r)) => (b, Some(r.trim().parse::<f64>().map_err(|_| format!("{it}: {form}"))?)),
                None => (it.as_str(), None),
            };
            let (what, to, by) = if let Some((w, v)) = body.split_once('@') {
                (w, Some(pair(v, it)?), None)
            } else if let Some((w, v)) = body.split_once('+') {
                (w, None, Some(pair(v, it)?))
            } else if rot.is_some() {
                (body, None, None)
            } else {
                return Err(format!("{it}: {form}"));
            };
            let (reference, pin) = match what.split_once('.') {
                Some((r, n)) => (self.first_ref(r), Some(n.to_string())),
                None => (self.first_ref(what), None),
            };
            let units: Vec<Placed> = self.placed().into_iter().filter(|p| p.reference == reference).collect();
            // Not a part: a port of the sheet by its name.
            if units.is_empty() && self.items().iter().any(|l| l.head() == "hierarchical_label" && l.text(1) == Some(what)) {
                if ports.iter().any(|x| x.0 == what) {
                    return Err(format!("{what} is named twice"));
                }
                ports.push((what.to_string(), to, by, rot));
                continue;
            }
            if units.is_empty() {
                return Err(self.missing(&reference));
            }
            let p = match &pin {
                Some(n) => units.iter().find(|p| p.pins.iter().any(|q| &q.number == n || &q.name == n)).ok_or_else(|| format!("{reference} has no pin {n}"))?.clone(),
                None if units.len() > 1 => return Err(format!("{reference} is on the sheet as {} units: name a pin of the one meant ({reference}.PIN@X,Y)", units.len())),
                None => units[0].clone(),
            };
            if moves.iter().any(|(m, _)| m.item == p.item) {
                return Err(format!("{reference} is named twice"));
            }
            let mut o = SetOptions { rot, by, ..Default::default() };
            match (&pin, to) {
                (Some(n), Some(t)) => {
                    // Turned first, then moved so that the pin comes to the point.
                    let mut pl = p.place;
                    if let Some(r) = rot {
                        pl.rot = r.rem_euclid(360.0);
                    }
                    let q = self.pins_if(&p, &pl).into_iter().find(|q| &q.number == n || &q.name == n).ok_or_else(|| format!("{reference} has no pin {n}"))?;
                    o.at = Some((pl.x + t.0 - q.x, pl.y + t.1 - q.y));
                }
                (None, Some(t)) => o.at = Some(t),
                (Some(_), None) if by.is_none() && rot.is_none() => return Err(format!("{it}: {form}")),
                _ => {}
            }
            moves.push((p, o));
        }
        if moves.is_empty() && ports.is_empty() {
            return Err(format!("which parts? {form}"));
        }
        if !moves.is_empty() {
            self.move_parts(&moves)?;
        }
        // The ports after the parts: one that hung at a moved pin leaves from where it came to.
        for (name, to, by, rot) in &ports {
            self.move_port(name, *to, *by, *rot)?;
        }
        for (p, o) in &moves {
            let at = self.placed().into_iter().find(|x| x.reference == p.reference && x.unit == p.unit).map(|x| (x.place.x, x.place.y)).unwrap_or((p.place.x, p.place.y));
            self.said.push(format!("moved      {}: now at ({}, {}) turned {}°", p.reference, fmt(at.0), fmt(at.1), o.rot.unwrap_or(p.place.rot)));
            self.refs.push(p.reference.clone());
        }
        Ok(())
    }

    /// Take off what hangs on a part's pins by stubs (labels, ports, supply symbols, flags),
    /// to be hung back where the pins come to; the wires that go further are named, to follow.
    fn lift(&mut self, p: &Placed) -> Lifted {
        let mut hangs: Vec<(String, Vec<Hang>)> = Vec::new();
        let mut tees: Vec<(String, P)> = Vec::new();
        let placed_all = self.placed();
        let is_label = |it: &Sx| matches!(it.head(), "label" | "global_label" | "hierarchical_label");
        let hang_of = |it: &Sx| {
            let name = it.text(1).unwrap_or("").to_string();
            if it.head() == "hierarchical_label" {
                Hang::Port(name, it.child("shape").and_then(|s| s.text(1)).unwrap_or("passive").to_string())
            } else {
                Hang::Label(name)
            }
        };
        for q in &p.pins {
            let mut h = Vec::new();
            for (i, it) in self.items().iter().enumerate() {
                match it.head() {
                    "no_connect" => {
                        let (x, y, _) = at3(it);
                        if k(x, y) == k(q.x, q.y) {
                            h.push(Hang::Flag);
                        }
                    }
                    "label" | "global_label" | "hierarchical_label" => {
                        let (x, y, _) = at3(it);
                        if k(x, y) == k(q.x, q.y) {
                            h.push(hang_of(it));
                        }
                    }
                    "wire" => {
                        let w = wire_pts(it);
                        if w.len() != 2 {
                            continue;
                        }
                        let (end, other) = if k(w[0].0, w[0].1) == k(q.x, q.y) {
                            (0, w[1])
                        } else if k(w[1].0, w[1].1) == k(q.x, q.y) {
                            (1, w[0])
                        } else {
                            continue;
                        };
                        // A stub: nothing at its far end but a label or a power symbol.
                        let label = self.items().iter().find(|l| is_label(l) && {
                            let (x, y, _) = at3(l);
                            k(x, y) == k(other.0, other.1)
                        });
                        let power = placed_all.iter().find(|x| x.power && x.pins.iter().any(|pp| k(pp.x, pp.y) == k(other.0, other.1)));
                        let wires_there = self.items().iter().filter(|w2| w2.head() == "wire" && wire_pts(w2).iter().any(|pt| k(pt.0, pt.1) == k(other.0, other.1))).count();
                        if wires_there == 1 && (label.is_some() || power.is_some()) {
                            if let Some(l) = label {
                                h.push(hang_of(l));
                            }
                            if let Some(pw) = power {
                                h.push(Hang::Power(pw.value.clone()));
                            }
                        } else {
                            h.push(Hang::Wire(i, end));
                        }
                    }
                    _ => {}
                }
            }
            // On a line: the line is not the part's to take along.
            let segs = self.wire_segs();
            let ends = segs.iter().filter(|(a, b)| k(a.0, a.1) == k(q.x, q.y) || k(b.0, b.1) == k(q.x, q.y)).count();
            let past = segs.iter().any(|(a, b)| on_segment((q.x, q.y), *a, *b) && k(a.0, a.1) != k(q.x, q.y) && k(b.0, b.1) != k(q.x, q.y));
            if ends >= 2 || past {
                tees.push((q.number.clone(), (q.x, q.y)));
                h.clear();
            }
            hangs.push((q.number.clone(), h));
        }
        // Long wires are kept and stretched: their items found again after the cut by their uuids.
        let long: Vec<(String, usize, String)> = hangs
            .iter()
            .flat_map(|(n, h)| h.iter().filter_map(|x| if let Hang::Wire(i, e) = x { Some((self.items()[*i].child("uuid").and_then(|u| u.text(1)).unwrap_or("").to_string(), *e, n.clone())) } else { None }).collect::<Vec<_>>())
            .collect();
        let keep: HashSet<String> = long.iter().map(|l| l.0.clone()).collect();
        // Cut the stubs (not the long wires, and nothing of a line the pin sat on).
        for q in p.pins.iter().filter(|q| !tees.iter().any(|t| t.0 == q.number)) {
            self.cut_stubs(q.x, q.y, &keep);
        }
        Lifted { name: p.reference.clone(), hangs, long, tees }
    }

    /// A lifted part at its new place and turn: where it and its pins are now.
    fn put_down(&mut self, p: &Placed, o: &SetOptions, name: &str) -> Result<Placed, String> {
        // Renamed in the same call, it goes by its new name now.
        let name = o.reference.as_deref().unwrap_or(name);
        let item = self.placed().into_iter().find(|x| x.reference == name && x.unit == p.unit).ok_or("lost the part")?.item;
        let mut pl = p.place;
        if let Some((x, y)) = o.at {
            pl.x = snap(x);
            pl.y = snap(y);
        }
        if let Some((dx, dy)) = o.by {
            pl.x = snap(pl.x + dx);
            pl.y = snap(pl.y + dy);
        }
        if let Some(r) = o.rot {
            pl.rot = r.rem_euclid(360.0);
        }
        if let Some(m) = o.mirror {
            pl.mirror_x = m == 'x';
            pl.mirror_y = m == 'y';
        }
        let (dx, dy) = (pl.x - p.place.x, pl.y - p.place.y);
        {
            let s = &mut self.root.items_mut().unwrap()[item];
            let v = s.items_mut().unwrap();
            v.retain(|x| x.head() != "mirror");
            for x in v.iter_mut() {
                if x.head() == "at" {
                    *x = at(pl.x, pl.y, pl.rot);
                }
                if x.head() == "property" {
                    if let Some(a) = x.items_mut().and_then(|pv| pv.iter_mut().find(|y| y.head() == "at")) {
                        let (ax, ay, aa) = (num(a, 1), num(a, 2), num(a, 3));
                        *a = at(ax + dx, ay + dy, aa);
                    }
                }
            }
            if pl.mirror_x || pl.mirror_y {
                let pos = v.iter().position(|x| x.head() == "at").unwrap_or(1) + 1;
                v.insert(pos, Sx::list("mirror", vec![Sx::atom(if pl.mirror_x { "x" } else { "y" })]));
            }
        }
        self.placed().into_iter().find(|x| x.item == item).ok_or_else(|| "lost the part".to_string())
    }

    /// Remove the stubs at a pin and what is at their ends, keeping the wires named.
    fn cut_stubs(&mut self, x: f64, y: f64, keep: &HashSet<String>) {
        let mut gone = Vec::new();
        let placed = self.placed();
        let mut ends = vec![(x, y)];
        for (i, it) in self.items().iter().enumerate() {
            if it.head() == "wire" && !keep.contains(it.child("uuid").and_then(|u| u.text(1)).unwrap_or("")) {
                let w = wire_pts(it);
                if w.len() == 2 && (k(w[0].0, w[0].1) == k(x, y) || k(w[1].0, w[1].1) == k(x, y)) {
                    gone.push(i);
                    ends.push(if k(w[0].0, w[0].1) == k(x, y) { w[1] } else { w[0] });
                }
            }
        }
        for (i, it) in self.items().iter().enumerate() {
            if matches!(it.head(), "label" | "global_label" | "hierarchical_label" | "no_connect") {
                let (lx, ly, _) = at3(it);
                if ends.iter().any(|e| k(e.0, e.1) == k(lx, ly)) {
                    gone.push(i);
                }
            }
        }
        for p in placed.iter().filter(|p| p.power) {
            if p.pins.iter().any(|q| ends[1..].iter().any(|e| k(e.0, e.1) == k(q.x, q.y))) {
                gone.push(p.item);
            }
        }
        gone.sort_unstable();
        gone.dedup();
        let v = self.root.items_mut().unwrap();
        for i in gone.into_iter().rev() {
            v.remove(i);
        }
    }

    /// Take parts away, with what hangs off their pins.
    pub fn remove(&mut self, refs: &[String]) -> Result<(), String> {
        // Every name is looked up before anything is taken: a supply symbol goes with the wire
        // of the part it hangs off, and is then not missed when its own turn comes.
        let refs: Vec<String> = refs.iter().map(|r| self.first_ref(r)).collect();
        let refs = &refs[..];
        let names_before = self.loose_names();
        let cut: Vec<P> = self.placed().iter().filter(|p| !p.power && refs.contains(&p.reference)).flat_map(|p| p.pins.iter().map(|q| (q.x, q.y)).collect::<Vec<_>>()).collect();
        let mut had = self.names_by(&cut);
        // A supply symbol named to go is not put back.
        had.retain(|h| h.symbol.as_ref().is_none_or(|(r, _)| !refs.contains(r)));
        let there: Vec<String> = self.placed().into_iter().map(|p| p.reference).collect();
        if let Some(r) = refs.iter().find(|r| !there.contains(r)) {
            return Err(self.missing(r));
        }
        for r in refs {
            let placed: Vec<Placed> = self.placed().into_iter().filter(|p| &p.reference == r).collect();
            if placed.is_empty() {
                self.said.push(format!("removed    {r}: it went with what was taken before it"));
                continue;
            }
            let mut n = 0;
            for p in &placed {
                for q in &p.pins {
                    n += self.cut_at(q.x, q.y, r);
                }
            }
            let items: Vec<usize> = self.placed().into_iter().filter(|p| &p.reference == r).map(|p| p.item).collect();
            let lib_id = placed[0].lib_id.clone();
            let v = self.root.items_mut().unwrap();
            for i in items.into_iter().rev() {
                v.remove(i);
            }
            // Its library symbol goes when nothing uses it.
            if !self.items().iter().any(|s| s.head() == "symbol" && s.child("lib_id").and_then(|l| l.text(1)) == Some(lib_id.as_str())) {
                if let Some(ls) = self.root.child_mut("lib_symbols").and_then(|l| l.items_mut()) {
                    ls.retain(|s| !(s.head() == "symbol" && s.text(1) == Some(lib_id.as_str())));
                }
            }
            self.said.push(format!("removed    {r}{}", if n > 0 { format!(", and {n} item(s) at its pins") } else { String::new() }));
        }
        self.prune_names(&names_before);
        self.names_back(had)
    }

    /// The paper, title and the rest of the title block.
    pub fn page(&mut self, paper: Option<&str>, portrait: bool, fields: &[(String, String)]) -> Result<(), String> {
        let v = self.root.items_mut().unwrap();
        if let Some(p) = paper {
            let ok = ["A5", "A4", "A3", "A2", "A1", "A0", "A", "B", "C", "D", "E", "USLetter", "USLegal"];
            if !ok.contains(&p) {
                return Err(format!("{p}: paper is one of {}", ok.join(", ")));
            }
            let mut it = vec![Sx::atom("paper"), Sx::str(p)];
            if portrait {
                it.push(Sx::atom("portrait"));
            }
            match v.iter_mut().find(|x| x.head() == "paper") {
                Some(x) => *x = Sx::List(it),
                None => v.insert(4.min(v.len()), Sx::List(it)),
            }
            self.said.push(format!("paper      {p}{}", if portrait { " portrait" } else { "" }));
        }
        if !fields.is_empty() {
            let at_tb = match v.iter().position(|x| x.head() == "title_block") {
                Some(i) => i,
                None => {
                    let i = v.iter().position(|x| x.head() == "paper").map(|i| i + 1).unwrap_or(v.len());
                    v.insert(i, Sx::list("title_block", vec![]));
                    i
                }
            };
            let tb = v[at_tb].items_mut().unwrap();
            for (k2, val) in fields {
                let item = match k2.as_str() {
                    "title" | "date" | "rev" | "company" => Sx::list(k2, vec![Sx::str(val.as_str())]),
                    c if c.starts_with("comment") => {
                        let n: u32 = c.trim_start_matches("comment").parse().unwrap_or(1);
                        Sx::list("comment", vec![Sx::num(n as f64), Sx::str(val.as_str())])
                    }
                    _ => return Err(format!("{k2}: title, date, rev, company or comment1…9")),
                };
                let same = |x: &Sx| x.head() == item.head() && (item.head() != "comment" || x.text(1) == item.text(1));
                match tb.iter_mut().find(|x| same(x)) {
                    Some(x) => *x = item,
                    None => tb.push(item),
                }
                self.said.push(format!("title      {k2}: {val}"));
            }
        }
        Ok(())
    }

    /// Text on the sheet: a heading for an area, a note.
    pub fn text(&mut self, words: &str, x: f64, y: f64, size: f64) {
        // `\n` typed in the words is a new line, as KiCad keeps it.
        let words = &words.replace("\\n", "\n");
        let u = self.uuid();
        let mut e = effects(&["left", "bottom"], false);
        if let Some(f) = e.items_mut().and_then(|v| v.iter_mut().find(|x| x.head() == "font")) {
            *f = Sx::list("font", vec![Sx::list("size", vec![Sx::num(size), Sx::num(size)])]);
        }
        self.push(Sx::list("text", vec![Sx::str(words), Sx::list("exclude_from_sim", vec![yes_no(false)]), at(snap(x), snap(y), 0.0), e, u]));
        self.said.push(format!("text       \"{words}\" at ({}, {})", fmt(x), fmt(y)));
    }
}

fn set_prop(v: &mut Vec<Sx>, name: &str, val: &str, hide_new: bool) {
    if let Some(p) = v.iter_mut().find(|x| x.head() == "property" && x.text(1) == Some(name)) {
        if let Some(pv) = p.items_mut() {
            pv[2] = Sx::str(val);
        }
        return;
    }
    let (x, y, _) = v.iter().find(|x| x.head() == "at").map(|a| (num(a, 1), num(a, 2), 0.0)).unwrap_or((0.0, 0.0, 0.0));
    let pos = v.iter().rposition(|x| x.head() == "property").map(|i| i + 1).unwrap_or(v.len());
    v.insert(pos, Sx::list("property", vec![Sx::str(name), Sx::str(val), at(x, y, 0.0), effects(&[], hide_new)]));
}

/// Pins in runs: on one symbol, out the same way, each a grid step from the next.
fn side_by_side(pins: &[(Placed, PinAt)]) -> Vec<Vec<(Placed, PinAt)>> {
    let mut groups: Vec<Vec<(Placed, PinAt)>> = Vec::new();
    let mut by: HashMap<(usize, i64, i64), Vec<(Placed, PinAt)>> = HashMap::new();
    let mut order = Vec::new();
    for (p, q) in pins {
        let key = (p.item, q.out.0 as i64, q.out.1 as i64);
        if !by.contains_key(&key) {
            order.push(key);
        }
        by.entry(key).or_default().push((p.clone(), q.clone()));
    }
    for key in order {
        let mut v = by.remove(&key).unwrap();
        // Along the edge: x for pins out up or down, y for those out sideways.
        let along = |q: &PinAt| if q.out.1.abs() > 0.5 { q.x } else { q.y };
        let across = |q: &PinAt| if q.out.1.abs() > 0.5 { q.y } else { q.x };
        v.sort_by(|a, b| along(&a.1).total_cmp(&along(&b.1)));
        let mut run: Vec<(Placed, PinAt)> = Vec::new();
        for x in v {
            let next = run.last().is_some_and(|l| (along(&x.1) - along(&l.1)).abs() <= 2.6 && (across(&x.1) - across(&l.1)).abs() < 0.01);
            if !next && !run.is_empty() {
                groups.push(std::mem::take(&mut run));
            }
            run.push(x);
        }
        if !run.is_empty() {
            groups.push(run);
        }
    }
    groups
}

fn pin_word(q: &PinAt) -> String {
    if q.name.is_empty() || q.name == "~" || q.name == q.number {
        q.number.clone()
    } else {
        format!("{} ({})", q.number, q.name)
    }
}

pub fn fmt(v: f64) -> String {
    crate::sexpr::fmt_num((v * 100.0).round() / 100.0)
}

fn snap_text(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// A supply named by its voltage alone: 3V3, 1V8, 5V, 12V.
fn is_voltage(n: &str) -> bool {
    let mut parts = n.splitn(2, 'V');
    let (a, b) = (parts.next().unwrap_or(""), parts.next());
    !a.is_empty() && a.chars().all(|c| c.is_ascii_digit()) && b.is_some_and(|b| b.chars().all(|c| c.is_ascii_digit()))
}

fn label_len(s: &str) -> f64 {
    s.chars().count() as f64 * 1.27 * 0.8 + 2.0
}

/// The room a label takes on the page as KiCad draws it. A plain label's text lies above its wire
/// (left of it when the label stands upright), a global or hierarchical label's frame on both
/// sides of the wire with a point at each end.
fn label_room(framed: bool, text: &str, e: P, angle: f64, size: f64) -> [f64; 4] {
    let n = text.chars().count() as f64;
    let (len, lo, hi) = if framed { ((n + 3.0) * size, -size, size) } else { (n * size, -1.5 * size, -0.25 * size) };
    match angle.round() as i64 {
        0 => [e.0, e.1 + lo, e.0 + len, e.1 + hi],
        180 => [e.0 - len, e.1 + lo, e.0, e.1 + hi],
        90 => [e.0 + lo, e.1 - len, e.0 + hi, e.1],
        _ => [e.0 + lo, e.1, e.0 + hi, e.1 + len],
    }
}

fn label_size(it: &Sx) -> f64 {
    it.child("effects").and_then(|e| e.child("font")).and_then(|f| f.child("size")).map(|s| num(s, 1)).filter(|s| *s > 0.0).unwrap_or(1.27)
}

fn label_box(it: &Sx) -> [f64; 4] {
    let (x, y, a) = at3(it);
    label_room(it.head() != "label", it.text(1).unwrap_or(""), (x, y), a, label_size(it))
}

/// A dot's uuid from its sheet and place: the same dot written twice is the same item.
fn dot_uuid(file: &Path, p: P) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    file.file_name().hash(&mut h);
    k(p.0, p.1).hash(&mut h);
    let a = h.finish();
    a.hash(&mut h);
    let b = h.finish();
    let x = format!("{a:016x}{b:016x}");
    format!("{}-{}-4{}-a{}-{}", &x[0..8], &x[8..12], &x[13..16], &x[17..20], &x[20..32])
}

/// Whether a pin is the only one on its side of its part: no other pin of it points the same way.
fn lone_pin(p: &Placed, q: &PinAt) -> bool {
    !p.power && p.pins.iter().all(|o| o.number == q.number || way(o.out) != way(q.out))
}

/// A box a little smaller: two frames that share an edge do not overlap.
fn tight(r: [f64; 4]) -> [f64; 4] {
    [r[0] + 0.05, r[1] + 0.05, r[2] - 0.05, r[3] - 0.05]
}

/// The turn of a label that reads out of a pin pointing this way.
fn angle_of(d: (f64, f64)) -> f64 {
    match way(d) {
        "right" => 0.0,
        "left" => 180.0,
        "up" => 90.0,
        _ => 270.0,
    }
}

/// Whether two wires touch or cross anywhere.
fn segs_touch(a: P, b: P, c: P, d: P) -> bool {
    let o = |p: P, q: P, r: P| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    let (d1, d2, d3, d4) = (o(c, d, a), o(c, d, b), o(a, b, c), o(a, b, d));
    let e = 1e-6;
    let across = |x: f64, y: f64| x > e && y < -e || x < -e && y > e;
    across(d1, d2) && across(d3, d4) || on_segment(a, c, d) || on_segment(b, c, d) || on_segment(c, a, b) || on_segment(d, a, b)
}

/// A port asked to move: its name, the place to go to or how far to go, and how to be turned.
type PortMove = (String, Option<P>, Option<P>, Option<f64>);

/// A framed label put at `e`, reading at `angle`: its place, and the side its name is set from.
fn turn_label(l: &mut Sx, e: P, angle: f64) {
    if let Some(a) = l.child_mut("at") {
        *a = at(e.0, e.1, angle);
    }
    let just = if (angle - 180.0).abs() < 1.0 || (angle - 270.0).abs() < 1.0 { "right" } else { "left" };
    if let Some(fx) = l.child_mut("effects").and_then(|f| f.items_mut()) {
        fx.retain(|x| x.head() != "justify");
        fx.push(Sx::list("justify", vec![Sx::atom(just)]));
    }
}

/// Which of the wires lead to one of `seeds`: those the points lie on, and every wire that ends
/// on one of them or has one of them end on it.
fn wired_from(segs: &[Seg], seeds: &[P]) -> Vec<bool> {
    let mut on: Vec<bool> = segs.iter().map(|(a, b)| seeds.iter().any(|p| on_segment(*p, *a, *b))).collect();
    loop {
        let mut more = false;
        for i in 0..segs.len() {
            if on[i] {
                continue;
            }
            let (a, b) = segs[i];
            if (0..segs.len()).any(|j| on[j] && (on_segment(a, segs[j].0, segs[j].1) || on_segment(b, segs[j].0, segs[j].1) || on_segment(segs[j].0, a, b) || on_segment(segs[j].1, a, b))) {
                on[i] = true;
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    on
}

fn overlaps(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn wire_pts(it: &Sx) -> Vec<(f64, f64)> {
    it.child("pts").map(|p| p.children("xy").map(|xy| (num(xy, 1), num(xy, 2))).collect()).unwrap_or_default()
}

fn on_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> bool {
    let e = 0.01;
    if (a.0 - b.0).abs() < e {
        (p.0 - a.0).abs() < e && p.1 >= a.1.min(b.1) - e && p.1 <= a.1.max(b.1) + e
    } else if (a.1 - b.1).abs() < e {
        (p.1 - a.1).abs() < e && p.0 >= a.0.min(b.0) - e && p.0 <= a.0.max(b.0) + e
    } else {
        false
    }
}

/// Square-cornered ways from a to b: one corner either way, two corners with the middle leg
/// in steps across.
fn candidates(a: (f64, f64), b: (f64, f64)) -> Vec<Vec<(f64, f64)>> {
    let mut v = vec![vec![a, (b.0, a.1), b], vec![a, (a.0, b.1), b]];
    if (a.0 - b.0).abs() < 0.01 || (a.1 - b.1).abs() < 0.01 {
        v.insert(0, vec![a, b]);
    }
    for n in 1..=12 {
        for s in [-1.0, 1.0] {
            let off = s * n as f64 * 2.54;
            let mx = snap((a.0 + b.0) / 2.0 + off);
            v.push(vec![a, (mx, a.1), (mx, b.1), b]);
            let my = snap((a.1 + b.1) / 2.0 + off);
            v.push(vec![a, (a.0, my), (b.0, my), b]);
            // Out past both, around what stands between.
            let ox = snap(a.0.max(b.0) + off.abs() * if s > 0.0 { 1.0 } else { 0.0 } + if s < 0.0 { -(a.0.max(b.0) - a.0.min(b.0)) - off.abs() } else { 0.0 });
            v.push(vec![a, (ox, a.1), (ox, b.1), b]);
            let oy = snap(a.1.max(b.1) + off.abs() * if s > 0.0 { 1.0 } else { 0.0 } + if s < 0.0 { -(a.1.max(b.1) - a.1.min(b.1)) - off.abs() } else { 0.0 });
            v.push(vec![a, (a.0, oy), (b.0, oy), b]);
        }
    }
    v
}

/// How many of `wires` a path goes straight across: through the middle of both, not at an end.
fn crossed(path: &[P], wires: &[Seg]) -> usize {
    let inside = |v: f64, a: f64, b: f64| v > a.min(b) + 0.01 && v < a.max(b) - 0.01;
    wires
        .iter()
        .filter(|(c, d)| {
            path.windows(2).any(|w| {
                let (a, b) = (w[0], w[1]);
                let (level, wire_level) = ((a.1 - b.1).abs() < 0.01, (c.1 - d.1).abs() < 0.01);
                let (upright, wire_upright) = ((a.0 - b.0).abs() < 0.01, (c.0 - d.0).abs() < 0.01);
                level && wire_upright && inside(c.0, a.0, b.0) && inside(a.1, c.1, d.1) || upright && wire_level && inside(a.0, c.0, d.0) && inside(c.1, a.1, b.1)
            })
        })
        .count()
}

fn seg_hits_box(a: (f64, f64), b: (f64, f64), r: &[f64; 4]) -> bool {
    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
    x0 < r[2] && r[0] < x1.max(x0 + 0.001) && y0 < r[3] && r[1] < y1.max(y0 + 0.001)
}

#[allow(clippy::too_many_arguments)]
fn path_clear(path: &[(f64, f64)], obstacles: &[[f64; 4]], pts: &HashMap<(i64, i64), Vec<String>>, wires: &[Seg], from: (f64, f64), to: (f64, f64), ours: &[(f64, f64)]) -> bool {
    for w in path.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a == b {
            continue;
        }
        if obstacles.iter().any(|r| seg_hits_box(a, b, r)) {
            return false;
        }
        // Nothing else may lie on it: that would join it.
        for (p, what) in pts {
            let pp = (p.0 as f64 / 100.0, p.1 as f64 / 100.0);
            let is_end = k(pp.0, pp.1) == k(from.0, from.1) || k(pp.0, pp.1) == k(to.0, to.1);
            if is_end || what.is_empty() {
                continue;
            }
            if on_segment(pp, a, b) && !ours.iter().any(|o| k(o.0, o.1) == *p) {
                return false;
            }
        }
        // Nor may it run along another wire, or end on its middle.
        for (c, d) in wires {
            let along = ((a.0 - b.0).abs() < 0.01 && (c.0 - d.0).abs() < 0.01 && (a.0 - c.0).abs() < 0.01 && a.1.max(b.1) > c.1.min(d.1) + 0.01 && c.1.max(d.1) > a.1.min(b.1) + 0.01)
                || ((a.1 - b.1).abs() < 0.01 && (c.1 - d.1).abs() < 0.01 && (a.1 - c.1).abs() < 0.01 && a.0.max(b.0) > c.0.min(d.0) + 0.01 && c.0.max(d.0) > a.0.min(b.0) + 0.01);
            if along {
                return false;
            }
        }
    }
    // Corners must not land on anything.
    for c in &path[1..path.len() - 1] {
        if pts.contains_key(&k(c.0, c.1)) {
            return false;
        }
        if wires.iter().any(|(p, q)| on_segment(*c, *p, *q)) {
            return false;
        }
    }
    true
}

/// How many units a library symbol has.
fn unit_count(lib: &Sx) -> u32 {
    lib.children("symbol")
        .filter_map(|u| {
            let name = u.text(1)?;
            let mut it = name.rsplitn(3, '_');
            it.next()?;
            it.next()?.parse::<u32>().ok()
        })
        .max()
        .unwrap_or(1)
        .max(1)
}

/// A library symbol's box and pins where it stands.
pub(crate) fn shape(lib: &Sx, unit: u32, style: u32, place: &Place) -> ([f64; 4], Vec<PinAt>) {
    let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut grow = |(px, py): (f64, f64)| {
        bb = [bb[0].min(px), bb[1].min(py), bb[2].max(px), bb[3].max(py)];
    };
    let mut pins = Vec::new();
    for u in units(lib, unit, style) {
        for it in u.items().iter().skip(1) {
            for p in item_points(it) {
                grow(place.map(p.0, p.1));
            }
            if it.head() == "pin" {
                let (px, py, pa) = at3(it);
                let len = it.child("length").map(|l| num(l, 1)).unwrap_or(0.0);
                let (c, s) = (pa.to_radians().cos().round(), pa.to_radians().sin().round());
                let q = place.map(px, py);
                grow(q);
                grow(place.map(px + len * c, py + len * s));
                let o = place.map(px - c, py - s);
                let out = ((o.0 - q.0).round(), (o.1 - q.1).round());
                pins.push(PinAt {
                    number: it.child("number").and_then(|n| n.text(1)).unwrap_or("").to_string(),
                    name: it.child("name").and_then(|n| n.text(1)).unwrap_or("").to_string(),
                    kind: it.text(1).unwrap_or("").to_string(),
                    x: q.0,
                    y: q.1,
                    out,
                });
            }
        }
    }
    if !bb[0].is_finite() {
        bb = [place.x - 1.0, place.y - 1.0, place.x + 1.0, place.y + 1.0];
    }
    (bb, pins)
}

#[derive(Default, Clone)]
pub struct AddOptions {
    pub reference: Option<String>,
    pub value: Option<String>,
    pub footprint: Option<String>,
    pub fields: Vec<(String, String)>,
    pub at: Option<(f64, f64)>,
    pub near: Option<String>,
    pub rot: f64,
    pub mirror: Option<char>,
    pub unit: Option<u32>,
    pub dnp: bool,
}

#[derive(Default, Clone)]
pub struct SetOptions {
    pub reference: Option<String>,
    pub value: Option<String>,
    pub footprint: Option<String>,
    pub fields: Vec<(String, String)>,
    pub at: Option<(f64, f64)>,
    pub by: Option<(f64, f64)>,
    pub rot: Option<f64>,
    pub mirror: Option<char>,
    pub unit: Option<u32>,
    pub dnp: Option<bool>,
}

// ---------------------------------------------------------------- a new schematic

/// A new, empty schematic and its project file. Writes nothing over what is there.
pub fn create(file: &Path, title: &str, paper: &str) -> Result<(), String> {
    if file.exists() {
        return Err(format!("{} exists already", file.display()));
    }
    let mut rng = Rng::new(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7));
    let uuid = rng.uuid();
    let stem = file.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let date = crate::release::today();
    let sx = Sx::list(
        "kicad_sch",
        vec![
            Sx::list("version", vec![Sx::atom("20250114")]),
            Sx::list("generator", vec![Sx::str("eeschema")]),
            Sx::list("generator_version", vec![Sx::str("9.0")]),
            Sx::list("uuid", vec![Sx::str(uuid.as_str())]),
            Sx::list("paper", vec![Sx::str(paper)]),
            Sx::list("title_block", vec![Sx::list("title", vec![Sx::str(title)]), Sx::list("date", vec![Sx::str(date.as_str())])]),
            Sx::list("lib_symbols", vec![]),
            Sx::list("sheet_instances", vec![Sx::list("path", vec![Sx::str("/"), Sx::list("page", vec![Sx::str("1")])])]),
            Sx::list("embedded_fonts", vec![Sx::atom("no")]),
        ],
    );
    std::fs::write(file, sx.write()).map_err(|e| format!("{}: {e}", file.display()))?;
    let pro = file.with_extension("kicad_pro");
    if !pro.exists() {
        let j = Json::obj(vec![
            ("meta", Json::obj(vec![("filename", format!("{stem}.kicad_pro").into()), ("version", 3.0.into())])),
            ("sheets", Json::Arr(vec![Json::Arr(vec![uuid.as_str().into(), "Root".into()])])),
            ("text_variables", Json::obj(vec![])),
        ]);
        std::fs::write(&pro, j.pretty()).map_err(|e| format!("{}: {e}", pro.display()))?;
    }
    Ok(())
}

// ---------------------------------------------------------------- learning a style

/// The habits of a drawn schematic, measured: how its pins are joined, how long its stubs are,
/// how its supplies are drawn, how far apart its parts stand. What a style can take from it.
pub fn learn(file: &Path) -> Result<Vec<(String, Json)>, String> {
    let sch = schematic::load(file, false)?;
    let mut wires = 0usize;
    let mut wire_len = Vec::new();
    let mut labels = 0usize;
    let mut globals = 0usize;
    let mut power_syms = 0usize;
    let mut power_labels = 0usize;
    let mut gaps = Vec::new();
    let mut seen_files = HashSet::new();
    for sh in &sch.sheets {
        if !seen_files.insert(sh.file.clone()) {
            continue;
        }
        wires += sh.wires.len();
        for w in &sh.wires {
            wire_len.push((w.a.0 - w.b.0).abs() + (w.a.1 - w.b.1).abs());
        }
        for l in &sh.labels {
            match l.kind {
                "local" => labels += 1,
                "global" => globals += 1,
                _ => {}
            }
            let up = l.text.to_uppercase();
            if up.starts_with('+') || up.starts_with("GND") || up.starts_with("PP") || up.starts_with("VCC") || up.starts_with("VDD") {
                power_labels += 1;
            }
        }
        power_syms += sh.symbols.iter().filter(|y| y.power).count();
        let parts: Vec<&schematic::Symbol> = sh.symbols.iter().filter(|y| !y.power).collect();
        for (i, a) in parts.iter().enumerate() {
            let mut best = f64::INFINITY;
            for (j, b) in parts.iter().enumerate() {
                if i == j {
                    continue;
                }
                let dx = (a.bbox[0] - b.bbox[2]).max(b.bbox[0] - a.bbox[2]).max(0.0);
                let dy = (a.bbox[1] - b.bbox[3]).max(b.bbox[1] - a.bbox[3]).max(0.0);
                best = best.min(dx.max(dy));
            }
            if best.is_finite() {
                gaps.push(best);
            }
        }
    }
    let median = |v: &mut Vec<f64>| {
        if v.is_empty() {
            return 0.0;
        }
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };
    let short = wire_len.iter().filter(|l| **l <= 5.1).count();
    let long = wires - short;
    let named = labels + globals;
    let connect = if long as f64 > named as f64 * 1.5 {
        if named < 3 {
            "wires"
        } else {
            "mixed"
        }
    } else if long * 3 < named {
        "labels"
    } else {
        "mixed"
    };
    let mut stubs: Vec<f64> = wire_len.iter().copied().filter(|l| *l > 0.0 && *l <= 7.62).collect();
    let stub = (median(&mut stubs) / 1.27).round().max(1.0) * 1.27;
    let mut long_lens: Vec<f64> = wire_len.iter().copied().filter(|l| *l > 5.1).collect();
    let wire_max = (median(&mut long_lens) * 2.0 / 2.54).round() * 2.54;
    let spacing = (median(&mut gaps) / 1.27).round().clamp(2.0, 16.0) * 1.27;
    let power = if power_syms >= power_labels { "symbols" } else { "labels" };
    let labels_kind = if globals > labels { "global" } else { "local" };
    let mut out: Vec<(String, Json)> = vec![
        ("connect".into(), connect.into()),
        ("stub".into(), crate::sexpr::fmt_num(stub).parse::<f64>().unwrap_or(2.54).into()),
        ("spacing".into(), crate::sexpr::fmt_num(spacing).parse::<f64>().unwrap_or(7.62).into()),
        ("power".into(), power.into()),
        ("labels".into(), labels_kind.into()),
    ];
    if connect != "labels" {
        out.push(("wire_max".into(), wire_max.max(10.16).into()));
    }
    let summary = format!(
        "learned from {}: {wires} wires ({long} longer than a stub), {labels} labels, {globals} global labels, {power_syms} power symbols, {power_labels} supply labels; parts stand {:.1} mm apart",
        file.file_name().unwrap_or_default().to_string_lossy(),
        spacing
    );
    out.push(("about".into(), summary.into()));
    Ok(out)
}
