// SPDX-License-Identifier: Apache-2.0
//! A review of one board as a folder of plain files that any web server can serve: the board to
//! turn in 3D and 2D, its schematic, its Gerbers drawn as made, every manufacturing file to take,
//! and the questions of the review to answer and send. Whoever has the address sees the board;
//! nothing else is needed on their side than a browser.
//!
//! The folder holds:
//! - `index.html`, the review page, and `page/`, PCBCraft's own viewers beside it;
//! - `review.json`: what the page shows (board, revision, facts, files, questions, where answers go);
//! - `data/`: the board as the viewers read it, its 3D models, the schematic and its sheets drawn;
//! - `files/`: the manufacturing files and papers, as `pcbcraft fab` makes them.

use crate::board::Board;
use crate::json::Json;
use crate::notes::{Anchor, Notes};
use std::path::{Path, PathBuf};

/// What a review is made with.
#[derive(Default)]
pub struct Options {
    /// Where the page posts the answers (a form service); without one, the reviewer saves them as a file.
    pub send: Option<String>,
    /// A proof-of-work challenge the form service asks for, and the script of its widget.
    pub challenge: Option<String>,
    pub widget: Option<String>,
    /// More questions, from a file of the project (one a line, `# group` lines between).
    pub questions: Option<PathBuf>,
    /// Without the checklist that comes with PCBCraft: only the project's own questions.
    pub no_checklist: bool,
    /// Without 3D models of the parts: a smaller review, parts as boxes.
    pub no_models: bool,
    /// Who asks for the review, as the page says.
    pub by: Option<String>,
    /// The folder of PCBCraft's page (app/dist); found by itself when not given.
    pub page: Option<PathBuf>,
    /// A candidate of the next revision: the project is committed and tagged r2-rc1 … first, and
    /// the boards of the review say so in print.
    pub rc: bool,
    /// How many days the review is open for answers; the page says until when.
    pub days: Option<f64>,
    /// A design variant of the board: its parts as fitted in it, its files, its name on the page.
    pub variant: Option<String>,
}

/// The candidate a review was made of: its tag, its commit, and whether the tag was made now.
#[derive(Clone, Debug, Default)]
pub struct Candidate {
    pub tag: String,
    pub commit: String,
    pub new: bool,
    pub branch: String,
}

/// What was made.
pub struct Made {
    pub dir: PathBuf,
    pub id: String,
    pub files: usize,
    pub bytes: u64,
    pub questions: usize,
    pub models: usize,
    pub sheets: usize,
    pub warnings: Vec<String>,
    pub candidate: Option<Candidate>,
    pub deadline: Option<String>,
    /// The named reviewers of the project, each with the key of their own link (`#k=KEY`).
    pub keys: Vec<(crate::reviewers::Reviewer, String)>,
}

/// The checklist every review starts from: what goes wrong on boards most often, in the order a
/// reviewer would look.
const CHECKLIST: &[(&str, &str, &str)] = &[
    ("Fit", "Are the size, shape and thickness of the board right for where it goes?", "The box, the mating board, the space above and below."),
    ("Fit", "Do the mounting holes match what the board is fixed to, in place and in size?", ""),
    ("Fit", "Are the connectors at the right edge, facing out, with pin 1 where the cable or the mating part expects it?", ""),
    ("Fit", "Is there room around the tall parts, the connectors and the cables, inside the box and for fingers?", ""),
    ("Parts", "Are the parts in the bill of materials the right ones: value, rating, package, and can they be bought?", "The BOM is in the files."),
    ("Parts", "Do the footprints match the parts that will be fitted (package, pitch, pad size)?", ""),
    ("Parts", "Can polarised parts (diodes, LEDs, capacitors, chips) only go one way, and is pin 1 or the polarity clear on the print?", ""),
    ("Circuit", "Are the supply tracks and vias wide enough for their current, and is each chip decoupled close to its pins?", ""),
    ("Circuit", "Are the fast and the sensitive lines (clocks, pairs, radio, analog) short, over unbroken ground and away from noisy ones?", ""),
    ("Circuit", "Do the parts at higher voltage keep the clearance and creepage they need?", ""),
    ("Making", "Can every part be soldered, inspected and reworked: room round fine-pitch parts, nothing hidden that needs a hand?", ""),
    ("Making", "Can the board be programmed and tested once made: programming header, test points, a way to measure?", ""),
    ("Making", "Is the print legible and useful: part names, revision, polarity marks, nothing under a part or on a pad?", ""),
];

/// Where PCBCraft's page is: the folder given, $PCBCRAFT_PAGE, the one installed with the
/// skills, or the source tree this command was built from.
pub fn page_dir(given: Option<&Path>) -> Result<PathBuf, String> {
    let mut tries: Vec<PathBuf> = Vec::new();
    if let Some(p) = given {
        tries.push(p.to_path_buf());
    }
    if let Ok(p) = std::env::var("PCBCRAFT_PAGE") {
        tries.push(PathBuf::from(p));
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        tries.push(PathBuf::from(home).join(".local/share/pcbcraft/page"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            tries.push(d.join("page"));
            tries.push(d.join("../share/pcbcraft/page"));
        }
    }
    tries.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/dist"));
    tries
        .iter()
        .find(|d| d.join("review.html").is_file() && d.join("index.html").is_file())
        .cloned()
        .ok_or_else(|| {
            format!(
                "PCBCraft's page was not found (looked in {}): install the skills of this version (install.sh puts the page beside them), or name the folder with --page",
                tries.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", ")
            )
        })
}

/// The review page this command was built beside: the page reads what `make` writes, so the two
/// go together. A page folder left from an older version showed no closing time and took no
/// reviewer's key, and nothing said so.
fn page_is_ours(page: &Path) -> bool {
    let same = |name: &str, ours: &str| {
        // A checkout on Windows may have other line ends than the page as released.
        std::fs::read_to_string(page.join(name)).is_ok_and(|t| t.replace('\r', "") == ours.replace('\r', ""))
    };
    same("review.js", include_str!("../../app/dist/review.js")) && same("review.html", include_str!("../../app/dist/review.html"))
}

fn copy_dir(from: &Path, to: &Path, skip: &[&str]) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for e in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if skip.contains(&name.as_str()) || name.starts_with('.') {
            continue;
        }
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(&name), &[])?;
        } else {
            std::fs::copy(&p, to.join(&name)).map_err(|e| format!("{}: {e}", p.display()))?;
        }
    }
    Ok(())
}

/// The page's own files named with a mark of what they are: every `./x.js` a page file loads
/// becomes `./x.js?v=<mark>`. A browser keeps a module it has once loaded for as long as it
/// guesses it may (a server that sends no Cache-Control), so a review made again with a mended
/// viewer would still run the old one; with the mark changed it is a file it has not seen.
fn mark_page(page: &Path, also: &[PathBuf]) -> Result<String, String> {
    use std::hash::{Hash, Hasher};
    let mut files = Vec::new();
    walk(page, &mut files);
    files.sort();
    let text = |p: &PathBuf| p.extension().is_some_and(|e| e == "js" || e == "html" || e == "mjs");
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for f in files.iter().filter(|f| text(f)) {
        std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?.hash(&mut h);
    }
    let mark = format!("{}-{:08x}", env!("CARGO_PKG_VERSION"), h.finish() as u32);
    for f in files.iter().filter(|f| text(f)).chain(also) {
        let src = std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
        let marked = mark_refs(&src, &mark);
        if marked != src {
            std::fs::write(f, marked).map_err(|e| format!("{}: {e}", f.display()))?;
        }
    }
    Ok(mark)
}

/// `'./x.js'`, `"./page/x.js"`: a quoted path of the page's own that starts with `./` and ends in
/// `.js` gets `?v=<mark>`. Nothing else is touched.
pub fn mark_refs(src: &str, mark: &str) -> String {
    let b = src.as_bytes();
    let mut out = String::with_capacity(src.len() + 64);
    let mut last = 0;
    let mut i = 0;
    while i + 2 < b.len() {
        let q = b[i];
        if (q == b'\'' || q == b'"') && b[i + 1] == b'.' && b[i + 2] == b'/' {
            let mut j = i + 3;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b"._-/".contains(&b[j])) {
                j += 1;
            }
            if j < b.len() && b[j] == q && src[i + 1..j].ends_with(".js") {
                out.push_str(&src[last..j]);
                out.push_str("?v=");
                out.push_str(mark);
                last = j;
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    out.push_str(&src[last..]);
    out
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// An address nobody can guess: 128 bits from the system, as 26 letters and digits.
pub fn new_id() -> String {
    let mut bytes = [0u8; 16];
    let got = std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut bytes)).is_ok();
    if !got {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let mut r = crate::rng::Rng::new((t as u64) ^ ((t >> 64) as u64) ^ (std::process::id() as u64) << 32);
        for b in bytes.iter_mut() {
            *b = r.next_u64() as u8;
        }
    }
    const ABC: &[u8] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut v = u128::from_be_bytes(bytes);
    (0..26).map(|_| {
        let c = ABC[(v & 31) as usize] as char;
        v >>= 5;
        c
    }).collect()
}

/// What a file of the review is, in a few words, from its name.
fn what_of(name: &str) -> (&'static str, bool) {
    let n = name.to_lowercase();
    let ext = n.rsplit('.').next().unwrap_or("");
    if n.ends_with("-gerbers.zip") || n.ends_with("_gerbers.zip") {
        return ("Gerber and drill files, zipped for the fab", false);
    }
    if n.ends_with("bom.csv") {
        return ("bill of materials", false);
    }
    if n.ends_with("cpl.csv") {
        return ("where each part is placed (pick and place)", false);
    }
    if n.ends_with("-assembly-top.pdf") {
        return ("assembly drawing, top: where each part goes, parts not fitted crossed out", false);
    }
    if n.ends_with("-assembly-bottom.pdf") {
        return ("assembly drawing, bottom, seen from below", false);
    }
    if n.ends_with("-fabrication.pdf") {
        return ("fabrication drawing: outline and size, holes, layer build-up, notes for the board house", false);
    }
    if n.ends_with("-report.pdf") {
        return ("the report of the board: purpose, decisions, standing", false);
    }
    if n.ends_with("-schematic.pdf") {
        return ("the schematic, every sheet", false);
    }
    if n.contains("-proof-") && ext == "pdf" {
        return ("the board on paper at its true size: print at 100 %", false);
    }
    if ext == "drl" {
        return (if n.contains("npth") { "drill file: unplated holes" } else { "drill file: plated holes" }, true);
    }
    if ext == "gbrjob" {
        return ("Gerber job file: the layers and build-up", false);
    }
    if ext == "gbr" || ext == "gm1" || ext == "gko" || (ext.len() == 3 && ext.starts_with('g')) || (ext.starts_with('g') && ext[1..].chars().all(|c| c.is_ascii_digit())) {
        return ("Gerber layer", true);
    }
    ("", false)
}

/// A question as it is read, and what it is about: `@U3` names a part, `@net:VCC` a net. What stands
/// round the name - a bracket before it, a comma, a full stop, an `'s` after it - belongs to the
/// sentence and not to the name; a closing bracket is the name's own where the name opens it, as in
/// `Net-(U1-Pad3)`. In the middle of a sentence the name stays as a word of it; those listed after its
/// end (`Is the filter right? @C4 @C5`) are left out, as the page shows them beside the question.
pub fn question(line: &str) -> (String, Vec<String>) {
    let mut about: Vec<String> = Vec::new();
    // The words, and whether each is but a name; the last run of those is dropped after a sentence's end.
    let mut words: Vec<(String, bool)> = Vec::new();
    for w in line.split_whitespace() {
        let at = w.find(|c: char| !"([{\"'“‘".contains(c)).unwrap_or(w.len());
        let Some(rest) = w[at..].strip_prefix('@') else {
            words.push((w.to_string(), false));
            continue;
        };
        let (net, rest) = match rest.strip_prefix("net:") {
            Some(r) => (true, r),
            None => (false, rest),
        };
        let mut name = rest;
        loop {
            let opened = |o: char, c: char| name.matches(o).count() >= name.matches(c).count();
            let cut = match name.chars().last() {
                Some('.' | ',' | ':' | ';' | '?' | '!' | '"' | '\'' | '”' | '’') => true,
                Some(')') => !opened('(', ')'),
                Some(']') => !opened('[', ']'),
                Some('}') => !opened('{', '}'),
                _ => false,
            };
            if cut {
                name = &name[..name.len() - name.chars().last().map_or(0, char::len_utf8)];
            } else if let Some(n) = name.strip_suffix("'s").or_else(|| name.strip_suffix("’s")) {
                name = n;
            } else {
                break;
            }
        }
        if name.is_empty() {
            words.push((w.to_string(), false));
            continue;
        }
        let a = if net { format!("net {name}") } else { name.to_string() };
        if !about.contains(&a) {
            about.push(a);
        }
        let after = &rest[name.len()..];
        words.push((format!("{}{name}{after}", &w[..at]), after.chars().all(|c| ",;.)]".contains(c))));
    }
    let end = words.iter().rposition(|(_, name)| !name).map_or(0, |i| i + 1);
    if end > 0 && words[end - 1].0.trim_end_matches([')', '"', '\'', '”', '’']).ends_with(['?', '.', '!']) {
        words.truncate(end);
    }
    (words.into_iter().map(|(w, _)| w).collect::<Vec<_>>().join(" "), about)
}

/// The project's questions: open notes as the designer's questions, warnings to check, and the
/// questions of a file.
fn questions(path: &Path, opt: &Options, known: &dyn Fn(&str) -> bool, warnings: &mut Vec<String>) -> Vec<Json> {
    let mut out = Vec::new();
    let q = |id: String, group: &str, text: &str, why: &str, about: Vec<String>| {
        Json::obj(vec![
            ("id", id.into()),
            ("group", group.into()),
            ("text", text.into()),
            ("why", why.into()),
            ("about", Json::Arr(about.into_iter().map(Json::from).collect())),
        ])
    };
    let anchors = |a: &[Anchor]| -> Vec<String> {
        a.iter()
            .filter_map(|x| match x {
                Anchor::Part(r) => Some(r.clone()),
                Anchor::Net(n) => Some(format!("net {n}")),
                _ => None,
            })
            .collect()
    };
    match Notes::read(path) {
        Ok(notes) => {
            for n in notes.notes.iter().filter(|n| n.kind == "open") {
                out.push(q(format!("n{}", n.id), "The designer asks", n.text.trim(), "", anchors(&n.about)));
            }
            for n in notes.notes.iter().filter(|n| n.kind == "warn") {
                out.push(q(format!("n{}", n.id), "Check what the designer warns of", n.text.trim(), "", anchors(&n.about)));
            }
        }
        Err(e) => warnings.push(format!("the project's notes could not be read: {e}")),
    }
    if let Some(f) = &opt.questions {
        match std::fs::read_to_string(f) {
            Ok(text) => {
                let mut group = "Questions".to_string();
                for (i, line) in text.lines().enumerate() {
                    let l = line.trim();
                    if l.is_empty() {
                        continue;
                    }
                    if let Some(g) = l.strip_prefix('#') {
                        group = g.trim_start_matches('#').trim().to_string();
                        continue;
                    }
                    let l = l.trim_start_matches(['-', '*']).trim();
                    let (text, about) = question(l);
                    for a in about.iter().filter(|a| !known(a)) {
                        warnings.push(format!("{}:{}: the question names {a}, which is not on the board", f.display(), i + 1));
                    }
                    out.push(q(format!("f{}", i + 1), &group, &text, "", about));
                }
            }
            Err(e) => warnings.push(format!("{}: {e}", f.display())),
        }
    }
    if !opt.no_checklist {
        for (i, (group, text, why)) in CHECKLIST.iter().enumerate() {
            out.push(q(format!("c{}", i + 1), group, text, why, vec![]));
        }
    }
    out
}

/// The board as the viewer reads it, with nothing of the machine it was made on: the file's
/// name without its folders, no restore points or branches, models by their place in the review.
fn scene_of(board: &Board, path: &Path, data: &Path, models: bool, warnings: &mut Vec<String>) -> (Json, usize) {
    let mut j = crate::scene::view(board, path, false);
    j.set("file", path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default().into());
    j.set("points", Json::Arr(vec![]));
    j.set("branches", Json::Arr(vec![]));
    j.set("dirty", false.into());
    let project = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut copied: Vec<(String, Option<String>)> = Vec::new();
    let mut prepared = false;
    let mut n = 0;
    if let Json::Obj(items) = &mut j {
        for (k, v) in items.iter_mut() {
            if k != "parts" {
                continue;
            }
            let Json::Arr(parts) = v else { continue };
            for p in parts.iter_mut() {
                let Json::Obj(fields) = p else { continue };
                let Some((_, m)) = fields.iter_mut().find(|(k, _)| k == "model") else { continue };
                let Some(src) = m.get("path").and_then(|s| s.as_str()).map(str::to_string) else { continue };
                if !models {
                    *m = Json::Null;
                    continue;
                }
                let url = match copied.iter().find(|(s, _)| *s == src) {
                    Some((_, u)) => u.clone(),
                    None => {
                        let mut file = crate::models::drawable(&src, &project);
                        if file.is_none() && !prepared && matches!(crate::models::locate(&src, &project), crate::models::Found::Solid(_)) {
                            prepared = true;
                            if let Err(e) = crate::models::prepare(board, &project) {
                                warnings.push(format!("3D models from STEP files could not be made: {e}"));
                            }
                            file = crate::models::drawable(&src, &project);
                        }
                        let u = file.and_then(|f| {
                            let name = format!("models/{}.wrl", copied.len() + 1);
                            std::fs::copy(&f, data.join(&name)).ok().map(|_| name)
                        });
                        if u.is_some() {
                            n += 1;
                        }
                        copied.push((src.clone(), u.clone()));
                        u
                    }
                };
                match url {
                    Some(u) => m.set("path", u.into()),
                    None => *m = Json::Null,
                }
            }
        }
    }
    let missing = copied.iter().filter(|(_, u)| u.is_none()).count();
    if missing > 0 {
        warnings.push(format!("{missing} 3D model(s) were not found: those parts are drawn as boxes (pcbcraft models BOARD tells which)"));
    }
    (j, n)
}

/// Facts of the board for the top of the files tab.
fn facts(board: &Board, scene: &Json, rev: &str) -> Json {
    let m = scene.get("metrics");
    let num = |k: &str| m.and_then(|m| m.get(k)).and_then(|v| v.as_f64());
    let mut f: Vec<(&str, Json)> = Vec::new();
    f.push(("revision", rev.into()));
    if let (Some(w), Some(h)) = (num("board_w"), num("board_h")) {
        f.push(("size", format!("{w:.1} × {h:.1} mm").into()));
    }
    f.push(("copper layers", board.layers.len().to_string().into()));
    let fitted = board.parts.iter().filter(|p| crate::fab::fitted(p)).count();
    f.push(("parts", format!("{} ({} fitted)", board.parts.len(), fitted).into()));
    if let Some(n) = num("nets") {
        f.push(("nets", format!("{n:.0}").into()));
    }
    let r = &board.rules;
    f.push(("rules", format!("track {} mm, clearance {} mm, via {}/{} mm", r.track_width, r.clearance, r.via_dia, r.via_drill).into()));
    let open = num("unconnected_links").unwrap_or(0.0);
    let clear = num("clearance").unwrap_or(0.0);
    f.push((
        "check",
        if open == 0.0 && clear == 0.0 { "every link routed, no clearance faults".to_string() } else { format!("{open:.0} link(s) open, {clear:.0} clearance fault(s)") }.into(),
    ));
    Json::obj(f)
}

/// Make the review of `path` into `out`. An `out` that holds anything but an earlier review is
/// refused, so that nothing of the person's is written over.
pub fn make(path: &Path, out: &Path, opt: &Options) -> Result<Made, String> {
    let page = page_dir(opt.page.as_deref())?;
    if out.exists() {
        let empty = std::fs::read_dir(out).map(|mut d| d.next().is_none()).unwrap_or(false);
        if !empty && !out.join("review.json").is_file() {
            return Err(format!("{}: the folder holds other things; name an empty folder or one with an earlier review", out.display()));
        }
        for sub in ["page", "data", "files"] {
            let _ = std::fs::remove_dir_all(out.join(sub));
        }
        for f in ["index.html", "review.json"] {
            let _ = std::fs::remove_file(out.join(f));
        }
    }
    // A candidate is named before anything is made of it: the files are made as the candidate.
    let candidate = if opt.rc {
        crate::workspace::guard(path).map_err(|e| format!("a candidate is a tag in the project's repository: {e}"))?;
        let proj = crate::project::Project::of(path);
        let (tag, new, commit) = proj.candidate("")?;
        Some(Candidate { tag, commit, new, branch: proj.branch().unwrap_or_default() })
    } else {
        None
    };
    let deadline = match opt.days {
        Some(d) if !(d > 0.0 && d < 3650.0) => return Err(format!("--days {d}: a number of days, more than none")),
        Some(d) => Some(crate::project::iso(std::time::SystemTime::now() + std::time::Duration::from_secs_f64(d * 86400.0))),
        None => None,
    };
    let data = out.join("data");
    std::fs::create_dir_all(data.join("models")).map_err(|e| format!("{}: {e}", data.display()))?;
    let mut warnings = Vec::new();
    if !page_is_ours(&page) {
        warnings.push(format!(
            "the page in {} is of another version than this pcbcraft: what a review holds (its closing time, the reviewers' links) may not show. Install the page of this version (install.sh, or sh rakenna.sh from the source), or name its folder with --page",
            page.display()
        ));
    }
    let (whole, _) = crate::kicad::load(path)?;
    let variant = crate::variant::find(&whole, opt.variant.as_deref().unwrap_or(""))?;
    let board = crate::variant::apply(&whole, &variant)?;
    let name = crate::marks::name_of(&board, path);

    // The manufacturing files and papers, as fab makes them.
    let files_dir = out.join("files");
    let standing = crate::release::standing(&board, path).0;
    let rev = match crate::release::fab_variant(path, &files_dir, &variant) {
        Ok((rev, _, rep, _)) => {
            warnings.extend(rep.warnings.iter().map(|w| format!("fab: {w}")));
            if rev.trim().is_empty() { standing } else { rev }
        }
        Err(e) => {
            warnings.push(format!("no manufacturing files: {e}"));
            standing
        }
    };

    // The board for the viewer, with its models.
    let (scene, models) = scene_of(&board, path, &data, !opt.no_models, &mut warnings);
    std::fs::write(data.join("scene.json"), scene.write()).map_err(|e| e.to_string())?;

    // The schematic and its sheets as KiCad draws them.
    let mut sheets = 0;
    let root = path.with_extension("kicad_sch");
    let schematic = if root.is_file() {
        let svg = data.join("sch");
        let made = crate::schematic::load(&root, true).and_then(|s| {
            crate::schematic::draw(&s.root, &svg)?;
            let mut j = s.to_json(Some(&svg));
            if let Ok(st) = crate::schstyle::of(&s.root) {
                j.set("style", crate::schstyle::to_json(&st));
            }
            sheets = s.sheets.len();
            std::fs::write(data.join("schematic.json"), j.write()).map_err(|e| e.to_string())
        });
        match made {
            Ok(()) => Json::obj(vec![("data", "data/schematic.json".into()), ("svg", "data/sch/".into())]),
            Err(e) => {
                warnings.push(format!("no schematic in the review: {e}"));
                Json::Null
            }
        }
    } else {
        Json::Null
    };

    // The page: the review page at the top, PCBCraft's viewers beside it.
    let page_out = out.join("page");
    copy_dir(&page, &page_out, &["demo", "review.html", "node_modules"])?;
    if !page_out.join("vendor/three.module.js").is_file() {
        warnings.push("the 3D view of the board needs three.js beside the page (sh app/rakenna.sh vendor in PCBCraft's source): the board tab stays empty without it".into());
    }
    let index = std::fs::read_to_string(page.join("index.html")).map_err(|e| e.to_string())?;
    let board_html = index.replacen("<head>", "<head>\n<meta name=\"robots\" content=\"noindex, nofollow\">\n<script src=\"./review-board.js\"></script>", 1);
    std::fs::write(page_out.join("board.html"), board_html).map_err(|e| e.to_string())?;
    let review_html = std::fs::read_to_string(page.join("review.html")).map_err(|e| e.to_string())?;
    std::fs::write(out.join("index.html"), review_html.replace("src=\"./review.js\"", "src=\"./page/review.js\"")).map_err(|e| e.to_string())?;
    let page_mark = mark_page(&page_out, &[out.join("index.html")])?;
    // Nothing of the review is for search engines.
    std::fs::write(out.join("robots.txt"), "User-agent: *\nDisallow: /\n").map_err(|e| e.to_string())?;

    // The files to take, Gerbers first after the zip.
    let mut listed: Vec<PathBuf> = Vec::new();
    walk(&files_dir, &mut listed);
    listed.retain(|p| !p.extension().is_some_and(|e| e == "rpt" || e == "kicad_pcb" || e == "kicad_pro" || e == "kicad_prl"));
    let rank = |p: &PathBuf| {
        let n = p.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
        let (_, gerber) = what_of(&n);
        if n.ends_with(".zip") { 0 } else if n.ends_with(".pdf") { 1 } else if n.ends_with(".csv") { 2 } else if gerber { 3 } else { 4 }
    };
    listed.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a.cmp(b)));
    let files: Vec<Json> = listed
        .iter()
        .map(|p| {
            let rel = p.strip_prefix(out).unwrap_or(p).to_string_lossy().replace('\\', "/");
            let name = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            let (what, gerber) = what_of(&name);
            Json::obj(vec![
                ("path", rel.into()),
                ("name", name.into()),
                ("size", (size as f64).into()),
                ("what", what.into()),
                ("gerber", gerber.into()),
            ])
        })
        .collect();

    let known = |a: &str| match a.strip_prefix("net ") {
        Some(n) => board.nets.iter().any(|x| x == n),
        None => board.parts.iter().any(|p| p.refdes == a),
    };
    let qs = questions(path, opt, &known, &mut warnings);
    let about = Notes::read(path)
        .ok()
        .map(|n| n.notes.iter().filter(|n| n.kind == "purpose").map(|n| n.text.trim().to_string()).collect::<Vec<_>>().join("\n\n"))
        .unwrap_or_default();
    let id = new_id();
    let mut send = Json::Null;
    if let Some(url) = &opt.send {
        send = Json::obj(vec![("url", url.as_str().into())]);
        if let Some(c) = &opt.challenge {
            send.set("challenge", c.as_str().into());
        }
        if let Some(w) = &opt.widget {
            send.set("widget", w.as_str().into());
        }
    }
    // Every named reviewer gets a key of their own; the review keeps only its hash.
    let keys: Vec<(crate::reviewers::Reviewer, String)> = crate::reviewers::read(path)
        .unwrap_or_else(|e| {
            warnings.push(format!("reviewers: {e}"));
            Vec::new()
        })
        .into_iter()
        .map(|r| (r, new_id()))
        .collect();
    let reviewers = Json::Arr(
        keys.iter()
            .map(|(r, k)| {
                let mut j = r.to_json();
                j.set("key", crate::reviewers::key_hash(k).into());
                j
            })
            .collect(),
    );
    let n_files = files.len();
    let n_q = qs.len();
    let review = Json::obj(vec![
        ("id", id.as_str().into()),
        ("title", if variant.is_empty() { name.clone() } else { format!("{name} ({variant})") }.into()),
        ("variant", if variant.is_empty() { Json::Null } else { variant.as_str().into() }),
        ("board", name.as_str().into()),
        ("revision", rev.as_str().into()),
        ("made", crate::project::now_iso().into()),
        ("by", opt.by.clone().map(Json::from).unwrap_or(Json::Null)),
        ("pcbcraft", env!("CARGO_PKG_VERSION").into()),
        ("page", page_mark.as_str().into()),
        ("about", about.into()),
        ("facts", {
            let mut f = facts(&board, &scene, &rev);
            if !variant.is_empty() {
                f.set("variant", format!("{variant}: {} part(s) differ from the default", crate::variant::differences(&whole, &variant).len()).into());
            }
            f
        }),
        ("scene", "data/scene.json".into()),
        ("schematic", schematic),
        ("files", Json::Arr(files)),
        ("questions", Json::Arr(qs)),
        ("send", send),
        ("deadline", deadline.clone().map(Json::from).unwrap_or(Json::Null)),
        ("reviewers", reviewers),
        (
            "candidate",
            candidate
                .as_ref()
                .map(|c| Json::obj(vec![("tag", c.tag.as_str().into()), ("commit", c.commit.as_str().into()), ("branch", c.branch.as_str().into())]))
                .unwrap_or(Json::Null),
        ),
    ]);
    std::fs::write(out.join("review.json"), review.pretty()).map_err(|e| e.to_string())?;
    let mut all = Vec::new();
    walk(out, &mut all);
    let total: u64 = all.iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum();
    Ok(Made { dir: out.to_path_buf(), id, files: n_files, bytes: total, questions: n_q, models, sheets, warnings, candidate, deadline, keys })
}
