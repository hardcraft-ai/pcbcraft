// SPDX-License-Identifier: Apache-2.0
//! The 3D models of a board's parts: where each one's file is, a drawable copy of it, and a
//! simple one made where a part has none.
//!
//! KiCad's libraries now come with STEP files only. A STEP file is a solid described by its
//! surfaces, which a viewer cannot draw as it is; KiCad itself turns it into triangles. Each STEP
//! file a board names is handed once to `kicad-cli pcb export vrml --models-dir`, which writes
//! every model as a VRML file of its own, in the model's own frame, as the libraries' VRML files
//! were. Those are kept in a cache shared by every board, keyed by the file and its date.

use crate::board::{Board, Part};
use crate::sexpr::Sx;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// One conversion at a time: two tabs opening boards ask for the same files.
static CONVERTING: Mutex<()> = Mutex::new(());

/// Where the drawable copies are kept.
pub fn cache_dir() -> PathBuf {
    if let Ok(d) = std::env::var("PCBCRAFT_CACHE") {
        if !d.is_empty() {
            return PathBuf::from(d).join("models");
        }
    }
    let home: PathBuf = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| ".".into()).into();
    if cfg!(target_os = "macos") {
        return home.join("Library/Caches/pcbcraft/models");
    }
    if cfg!(windows) {
        if let Ok(d) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(d).join("pcbcraft").join("models");
        }
    }
    match std::env::var("XDG_CACHE_HOME") {
        Ok(d) if !d.is_empty() => PathBuf::from(d).join("pcbcraft/models"),
        _ => home.join(".cache/pcbcraft/models"),
    }
}

/// What a model path of a footprint leads to.
#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    /// A VRML file, drawn as it is.
    Vrml(PathBuf),
    /// A STEP (or other solid) file: drawn from its copy in the cache.
    Solid(PathBuf),
    /// No file of that name, with any of the usual endings.
    Missing(PathBuf),
    /// The path names a variable that is not set.
    Unresolved,
}

const SOLIDS: &[&str] = &["step", "stp", "STEP", "STP", "stpZ", "stpz", "igs", "iges", "IGS"];

/// Follow a footprint's model path to a file. KiCad looks for the VRML file of the same name when
/// the STEP file is named, and the other way round; so does this.
pub fn locate(path: &str, project: &Path) -> Found {
    let Some(file) = crate::enclosure::model_file(path, project) else { return Found::Unresolved };
    let wrl = file.with_extension("wrl");
    if wrl.is_file() {
        return Found::Vrml(wrl);
    }
    let ext = file.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
    if file.is_file() && SOLIDS.contains(&ext.as_str()) {
        return Found::Solid(file);
    }
    for e in SOLIDS {
        let f = file.with_extension(e);
        if f.is_file() {
            return Found::Solid(f);
        }
    }
    Found::Missing(file)
}

/// FNV-1a: a hash that stays the same from one build to the next, for names in the cache.
fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// The cache's name for a solid file: its place, size and date.
fn key(solid: &Path) -> String {
    let full = std::fs::canonicalize(solid).unwrap_or_else(|_| solid.to_path_buf());
    let meta = std::fs::metadata(&full).ok();
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let date = meta.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    let stem = full.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let stem: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).take(60).collect();
    format!("{stem}-{:016x}", fnv(format!("{}|{size}|{date}", full.to_string_lossy()).as_bytes()))
}

/// The drawable copy of a solid file, when it has been made.
fn cached(solid: &Path) -> Option<PathBuf> {
    let f = cache_dir().join(format!("{}.wrl", key(solid)));
    f.is_file().then_some(f)
}

/// KiCad could not turn this file into triangles: not tried again until the file changes.
fn failed(solid: &Path) -> bool {
    cache_dir().join(format!("{}.failed", key(solid))).is_file()
}

/// The VRML file to draw a footprint's model from, without making anything.
pub fn drawable(path: &str, project: &Path) -> Option<PathBuf> {
    match locate(path, project) {
        Found::Vrml(f) => Some(f),
        Found::Solid(s) => cached(&s),
        _ => None,
    }
}

/// Have KiCad turn solid files into VRML copies in the cache. Returns how many were made; a file
/// KiCad cannot read is marked and left.
pub fn convert(solids: &[PathBuf]) -> Result<usize, String> {
    let _held = CONVERTING.lock().unwrap_or_else(|e| e.into_inner());
    let mut todo: Vec<&PathBuf> = solids.iter().filter(|s| cached(s).is_none() && !failed(s)).collect();
    todo.sort();
    todo.dedup();
    if todo.is_empty() {
        return Ok(0);
    }
    let cache = cache_dir();
    std::fs::create_dir_all(&cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    // KiCad names each copy by its file's name: files of one name go in runs of their own.
    let mut runs: Vec<Vec<&PathBuf>> = Vec::new();
    for s in todo {
        let stem = s.file_stem().map(|x| x.to_string_lossy().to_lowercase());
        match runs.iter_mut().find(|r| r.iter().all(|o| o.file_stem().map(|x| x.to_string_lossy().to_lowercase()) != stem)) {
            Some(r) => r.push(s),
            None => runs.push(vec![s]),
        }
    }
    let mut made = 0;
    for (n, run) in runs.iter().enumerate() {
        let dir = std::env::temp_dir().join(format!("pcbcraft-models-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let xyz = |name: &str, v: f64| Sx::list(name, vec![Sx::list("xyz", vec![Sx::num(v), Sx::num(v), Sx::num(v)])]);
        let mut items = vec![
            Sx::atom("kicad_pcb"),
            Sx::list("version", vec![Sx::atom("20240108")]),
            Sx::list("generator", vec![Sx::str("pcbcraft")]),
            Sx::list("general", vec![Sx::list("thickness", vec![Sx::num(1.6)])]),
            Sx::list(
                "layers",
                vec![
                    Sx::list("0", vec![Sx::str("F.Cu"), Sx::atom("signal")]),
                    Sx::list("31", vec![Sx::str("B.Cu"), Sx::atom("signal")]),
                    Sx::list("44", vec![Sx::str("Edge.Cuts"), Sx::atom("user")]),
                ],
            ),
        ];
        for (i, s) in run.iter().enumerate() {
            let full = std::fs::canonicalize(s).unwrap_or_else(|_| s.to_path_buf());
            items.push(Sx::list(
                "footprint",
                vec![
                    Sx::str(format!("m:m{i}")),
                    Sx::list("layer", vec![Sx::str("F.Cu")]),
                    Sx::list("at", vec![Sx::num(0.0), Sx::num(0.0)]),
                    Sx::list("property", vec![Sx::str("Reference"), Sx::str(format!("M{i}")), Sx::list("at", vec![Sx::num(0.0), Sx::num(0.0)]), Sx::list("layer", vec![Sx::str("F.SilkS")])]),
                    Sx::list("model", vec![Sx::str(full.to_string_lossy()), xyz("offset", 0.0), xyz("scale", 1.0), xyz("rotate", 0.0)]),
                ],
            ));
        }
        let board = dir.join("models.kicad_pcb");
        std::fs::write(&board, Sx::List(items).write()).map_err(|e| format!("{}: {e}", board.display()))?;
        let out = dir.join("all.wrl");
        let ran = crate::kicad::run_cli(&["pcb", "export", "vrml", "--units", "mm", "--models-dir", &dir.join("m").to_string_lossy(), "-f", "-o", &out.to_string_lossy(), &board.to_string_lossy()]);
        for s in run {
            let got = s.file_stem().and_then(|stem| {
                let want = format!("{}.wrl", stem.to_string_lossy()).to_lowercase();
                std::fs::read_dir(dir.join("m")).ok()?.flatten().map(|e| e.path()).find(|p| p.file_name().map(|f| f.to_string_lossy().to_lowercase() == want).unwrap_or(false))
            });
            match got {
                Some(f) if std::fs::rename(&f, cache.join(format!("{}.wrl", key(s)))).is_ok() || std::fs::copy(&f, cache.join(format!("{}.wrl", key(s)))).is_ok() => made += 1,
                _ => {
                    let why = ran.as_ref().err().cloned().unwrap_or_else(|| "kicad-cli wrote no model for it".into());
                    let _ = std::fs::write(cache.join(format!("{}.failed", key(s))), why);
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        ran.as_ref().map_err(|e| e.clone())?;
    }
    Ok(made)
}

/// Make drawable copies of every solid model a board names that has none yet.
pub fn prepare(board: &Board, project: &Path) -> Result<usize, String> {
    let solids: Vec<PathBuf> = board
        .parts
        .iter()
        .filter_map(|p| p.model.as_ref())
        .filter_map(|m| match locate(&m.path, project) {
            Found::Solid(s) => Some(s),
            _ => None,
        })
        .collect();
    convert(&solids)
}

/// Whether a part ought to have a model: it is soldered on (it has nets), and is not a hole. A
/// test point is a pad of the board, except a loop for a hook (a part that stands several mm high
/// and has a colour) and one whose footprint names a model.
pub fn wanted(part: &Part) -> bool {
    let f = part.footprint.to_lowercase();
    let standing = f.contains("loop") || f.contains("keystone") || part.model.is_some();
    part.has_nets() && !f.contains("mountinghole") && !f.contains("fiducial") && (!f.contains("testpoint") || standing)
}

/// Where a part's model stands.
#[derive(Clone, Debug)]
pub struct Row {
    pub part: usize,
    /// library, project, elsewhere, missing, unresolved, none
    pub state: &'static str,
    pub file: Option<PathBuf>,
    /// The file can be drawn now (VRML, or a solid already in the cache).
    pub drawn: bool,
    /// Library models that could stand for a missing one, best first, as KiCad names them.
    pub like: Vec<String>,
    /// How high the model stands over the board, mm.
    pub height: Option<f64>,
    /// What is wrong with the way the model sits on the pads, when something is.
    pub fit: Option<String>,
}

/// Whether a model sits on its footprint: over the pads, the right way round, on the board's face.
fn fit(part: &Part, body: crate::geom::Aabb, z0: f64, project: &Path) -> Option<String> {
    if part.pads.is_empty() {
        return None;
    }
    let n = crate::sexpr::fmt_num;
    // A part with pins is told by its pins: a connector's body stands off its pads' middle, across
    // them and over the edge as its maker drew it (PCB-504).
    if part.is_through() {
        if let Some(points) = crate::enclosure::model_points(part, project) {
            if let Some(z) = crate::pinfit::stands(part, &points) {
                return (z > 0.5).then(|| format!("it floats {z:.1} mm over the board: --seat {}", part.refdes));
            }
            if let Some(f) = crate::pinfit::fit(part, &points) {
                let (o, r) = (f.offset, f.rotate);
                return Some(format!("its pins are not in the holes: --seat {} puts {} of {} in (--offset {},{},{} --rotate {},{},{})", part.refdes, f.filled, f.holes, n(o[0]), n(o[1]), n(o[2]), n(r[0]), n(r[1]), n(r[2])));
            }
        }
    }
    let edge = crate::pinfit::edge_mounted(part);
    let mut pads = crate::geom::Aabb::empty();
    for d in &part.pads {
        pads.add(d.pos);
    }
    let (m, c) = (body.center(), pads.center());
    let off = ((m.x - c.x).powi(2) + (m.y - c.y).powi(2)).sqrt();
    let (bw, bh, pw, ph) = (body.hi.x - body.lo.x, body.hi.y - body.lo.y, pads.hi.x - pads.lo.x, pads.hi.y - pads.lo.y);
    let mut v = Vec::new();
    // A connector or a part with pins out to one side stands off its pads' middle on purpose.
    // What would put it right, in the terms of --offset: x as the board's, y up (the board's y the
    // other way on the front), z up.
    let o = part.model.as_ref().map(|m| m.offset).unwrap_or([0.0; 3]);
    let r = |v: f64| (v * 100.0).round() / 100.0;
    let ny = if part.back { o[1] + (c.y - m.y) } else { o[1] - (c.y - m.y) };
    if off > 0.5 && off > 0.25 * bw.max(bh) {
        v.push(format!("its middle is {off:.1} mm from the pads' middle (a connector may be so on purpose); over the pads with --offset {},{},{}", n(r(o[0] + c.x - m.x)), n(r(ny)), n(r(o[2]))));
    }
    // A model far smaller than the copper it stands on is another part's: a wrong part number.
    let mut copper = crate::geom::Aabb::empty();
    for d in &part.pads {
        let r = d.hx.max(d.hy);
        copper.add(crate::geom::Pt::new(d.pos.x - r, d.pos.y - r));
        copper.add(crate::geom::Pt::new(d.pos.x + r, d.pos.y + r));
    }
    let (cw, ch) = (copper.hi.x - copper.lo.x, copper.hi.y - copper.lo.y);
    if !part.is_through() && cw * ch > 1.0 && bw * bh < 0.2 * cw * ch {
        v.push(format!("its body ({bw:.1} x {bh:.1} mm) is far smaller than the pads it stands on ({cw:.1} x {ch:.1}): another part's model, or a wrong part number"));
    }
    if pw > 1.0 && ph > 1.0 && (bw - bh).abs() > 0.5 && (pw - ph).abs() > 0.5 && (bw > bh) != (pw > ph) {
        v.push("it lies across the pads: turned 90 degrees".into());
    }
    if z0 < -0.3 && !part.is_through() && !edge {
        v.push(format!("it goes {:.1} mm into the board: --seat {}", -z0, part.refdes));
    }
    if z0 > 0.5 {
        v.push(format!("it floats {z0:.1} mm over the board: --seat {}", part.refdes));
    }
    (!v.is_empty()).then(|| v.join("; "))
}

/// Every part's model, and for those without a file, models of the library that look like it.
pub fn survey(board: &Board, project: &Path) -> Vec<Row> {
    let lib = crate::enclosure::model_dir();
    let index = lib.as_deref().map(library).unwrap_or_default();
    let project_dir = std::fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
    let mut rows = Vec::new();
    let mut seen = std::collections::HashMap::new();
    for (i, p) in board.parts.iter().enumerate() {
        let (state, file, drawn) = match &p.model {
            None => ("none", None, false),
            Some(m) => match locate(&m.path, project) {
                Found::Unresolved => ("unresolved", None, false),
                Found::Missing(f) => ("missing", Some(f), false),
                Found::Vrml(f) | Found::Solid(f) => {
                    let full = std::fs::canonicalize(&f).unwrap_or_else(|_| f.clone());
                    let inside = |d: &Path| std::fs::canonicalize(d).map(|d| full.starts_with(d)).unwrap_or(false);
                    let state = if lib.as_deref().is_some_and(inside) {
                        "library"
                    } else if full.starts_with(&project_dir) {
                        "project"
                    } else {
                        "elsewhere"
                    };
                    let drawn = drawable(&m.path, project).is_some();
                    (state, Some(f), drawn)
                }
            },
        };
        let like = if matches!(state, "none" | "missing" | "unresolved") && wanted(p) { alike(p, &index) } else { vec![] };
        let placed = if drawn { crate::enclosure::model_box(p, project, &mut seen) } else { None };
        let height = placed.map(|(_, _, z1)| z1);
        let fit = placed.and_then(|(body, z0, _)| fit(p, body, z0, project));
        rows.push(Row { part: i, state, file, drawn, like, height, fit });
    }
    rows
}

/// The models of KiCad's libraries: (folder, file name without its ending).
fn library(dir: &Path) -> Vec<(String, String)> {
    let mut v = Vec::new();
    for d in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let folder = d.file_name().to_string_lossy().to_string();
        if !folder.ends_with(".3dshapes") {
            continue;
        }
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            let p = f.path();
            let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if ext == "step" || ext == "wrl" {
                let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                v.push((folder.clone(), stem));
            }
        }
    }
    v.sort();
    v.dedup();
    v
}

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_ascii_alphanumeric() && c != '.').filter(|w| !w.is_empty()).map(|w| w.to_lowercase()).collect()
}

/// Library models whose names share the most with the part's footprint and its old model.
fn alike(part: &Part, index: &[(String, String)]) -> Vec<String> {
    let name = part.footprint.rsplit(':').next().unwrap_or(&part.footprint);
    let old = part.model.as_ref().and_then(|m| Path::new(&m.path).file_stem().map(|s| s.to_string_lossy().to_string()));
    let old_dir = part.model.as_ref().and_then(|m| Path::new(&m.path).parent().and_then(|d| d.file_name()).map(|d| d.to_string_lossy().to_string()));
    let mut want = words(name);
    if let Some(o) = &old {
        want.extend(words(o));
    }
    want.sort();
    want.dedup();
    let mut scored: Vec<(f64, String)> = index
        .iter()
        .filter_map(|(dir, stem)| {
            if stem.eq_ignore_ascii_case(name) || old.as_deref().is_some_and(|o| stem.eq_ignore_ascii_case(o)) {
                return Some((1000.0, format!("{dir}/{stem}.step")));
            }
            let have = words(stem);
            // Long shared words (a series, a size) count more than short ones (L, SMD).
            let mut s: f64 = have.iter().filter(|w| want.contains(w)).map(|w| (w.len() as f64).min(8.0)).sum();
            if old_dir.as_deref() == Some(dir.as_str()) {
                s += 2.0;
            }
            (s >= 6.0).then(|| (s - 0.05 * have.len() as f64, format!("{dir}/{stem}.step")))
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().take(3).map(|s| s.1).collect()
}

/// A plain box for a part that has no model: its courtyard drawn in by `inset`, `height` high,
/// written as VRML in KiCad's units (a tenth of an inch), in the part's own frame.
pub fn box_model(part: &Part, height: f64, inset: f64, color: [f64; 3]) -> String {
    let b = part.body;
    let (mut x0, mut x1, mut y0, mut y1) = (b.lo.x + inset, b.hi.x - inset, b.lo.y + inset, b.hi.y - inset);
    if x1 - x0 < 0.2 {
        let c = (b.lo.x + b.hi.x) / 2.0;
        (x0, x1) = (c - 0.1, c + 0.1);
    }
    if y1 - y0 < 0.2 {
        let c = (b.lo.y + b.hi.y) / 2.0;
        (y0, y1) = (c - 0.1, c + 0.1);
    }
    let u = |v: f64| v / 2.54;
    // The model's y points away from the viewer, the board's towards them.
    let (ya, yb) = (u(-y1), u(-y0));
    let (xa, xb, z) = (u(x0), u(x1), u(height));
    let pts = [[xa, ya, 0.0], [xb, ya, 0.0], [xb, yb, 0.0], [xa, yb, 0.0], [xa, ya, z], [xb, ya, z], [xb, yb, z], [xa, yb, z]];
    let points: Vec<String> = pts.iter().map(|p| format!("{:.5} {:.5} {:.5}", p[0], p[1], p[2])).collect();
    format!(
        "#VRML V2.0 utf8\n# A plain box made by pcbcraft models --make: {} mm high\nShape {{\n appearance Appearance {{ material Material {{ diffuseColor {:.3} {:.3} {:.3} specularColor 0.1 0.1 0.1 shininess 0.2 }} }}\n geometry IndexedFaceSet {{\n  coord Coordinate {{ point [ {} ] }}\n  coordIndex [ 0 3 2 1 -1 4 5 6 7 -1 0 1 5 4 -1 1 2 6 5 -1 2 3 7 6 -1 3 0 4 7 -1 ]\n  solid FALSE\n }}\n}}\n",
        height,
        color[0],
        color[1],
        color[2],
        points.join(", ")
    )
}

/// The variable a board's library models start with: the one it uses most, else the installed
/// KiCad's own.
pub fn library_var(board: &Board) -> String {
    let mut count: Vec<(String, usize)> = Vec::new();
    for m in board.parts.iter().filter_map(|p| p.model.as_ref()) {
        if let Some(v) = m.path.strip_prefix("${").and_then(|r| r.split_once('}')).map(|(v, _)| v.to_string()).filter(|v| v.ends_with("3DMODEL_DIR")) {
            match count.iter_mut().find(|c| c.0 == v) {
                Some(c) => c.1 += 1,
                None => count.push((v, 1)),
            }
        }
    }
    if let Some((v, _)) = count.into_iter().max_by_key(|c| c.1) {
        return v;
    }
    let major = crate::kicad::run_cli(&["version"]).ok().and_then(|v| v.trim().split('.').next().and_then(|m| m.parse::<u32>().ok())).unwrap_or(9);
    format!("KICAD{major}_3DMODEL_DIR")
}

/// The path a footprint is to name a model file by: a library file by the library's variable, a
/// file of the project by `${KIPRJMOD}`. Any other file is copied into the project's `3dmodels`
/// first, so the project carries it along. Returns the path and the copy made, if any.
pub fn name_for(file: &Path, board: &Board, project: &Path) -> Result<(String, Option<PathBuf>), String> {
    let full = std::fs::canonicalize(file).map_err(|e| format!("{}: {e}", file.display()))?;
    if let Some(lib) = crate::enclosure::model_dir().and_then(|d| std::fs::canonicalize(d).ok()) {
        if let Ok(rest) = full.strip_prefix(&lib) {
            return Ok((format!("${{{}}}/{}", library_var(board), rest.to_string_lossy().replace('\\', "/")), None));
        }
    }
    let proj = std::fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
    if let Ok(rest) = full.strip_prefix(&proj) {
        return Ok((format!("${{KIPRJMOD}}/{}", rest.to_string_lossy().replace('\\', "/")), None));
    }
    let dir = proj.join("3dmodels");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let name = full.file_name().ok_or("the model has no file name")?;
    let copy = dir.join(name);
    std::fs::copy(&full, &copy).map_err(|e| format!("{}: {e}", copy.display()))?;
    // A STEP file's VRML twin comes along, and the other way round.
    for e in ["wrl", "step", "stp"] {
        let twin = full.with_extension(e);
        if twin != full && twin.is_file() {
            let _ = std::fs::copy(&twin, copy.with_extension(e));
        }
    }
    Ok((format!("${{KIPRJMOD}}/3dmodels/{}", name.to_string_lossy()), Some(copy)))
}

/// Give a footprint node this model, in place of the ones it has.
pub fn set_model(node: &mut Sx, path: &str, offset: [f64; 3], rotate: [f64; 3]) {
    let xyz = |name: &str, v: [f64; 3]| Sx::list(name, vec![Sx::list("xyz", v.iter().map(|x| Sx::num(*x)).collect())]);
    let model = Sx::list("model", vec![Sx::str(path), xyz("offset", offset), xyz("scale", [1.0; 3]), xyz("rotate", rotate)]);
    if let Some(items) = node.items_mut() {
        items.retain(|c| c.head() != "model");
        items.push(model);
    }
}

/// What LCSC's library has for a part number: the model's name and the STEP file, fetched into
/// `dir`. The part's page on LCSC offers the same file; it is the user's, kept in their project.
pub fn fetch_lcsc(code: &str, dir: &Path, stem: &str) -> Result<(PathBuf, String), String> {
    let code = code.trim().to_uppercase();
    if !(code.starts_with('C') && code.len() > 1 && code[1..].chars().all(|c| c.is_ascii_digit())) {
        return Err(format!("{code}: not an LCSC part number (C and digits)"));
    }
    let agent = concat!("pcbcraft/", env!("CARGO_PKG_VERSION"), " (3D model of a part, one request a part)");
    let get = |url: &str, out: Option<&Path>| -> Result<Vec<u8>, String> {
        let mut c = std::process::Command::new("curl");
        c.args(["-s", "-f", "-L", "-m", "60", "-A", agent, url]);
        if let Some(o) = out {
            c.arg("-o").arg(o);
        }
        let r = c.output().map_err(|e| format!("curl: {e}"))?;
        if !r.status.success() {
            return Err(format!("{url}: no answer (curl {})", r.status.code().unwrap_or(-1)));
        }
        Ok(r.stdout)
    };
    let body = get(&format!("https://easyeda.com/api/products/{code}/components?version=6.4.19.5"), None)?;
    let j = crate::json::Json::parse(&String::from_utf8_lossy(&body)).map_err(|_| format!("{code}: LCSC's library did not answer as expected"))?;
    let detail = j.path(&["result", "packageDetail", "dataStr"]).ok_or(format!("{code}: LCSC's library has no footprint and no 3D model for it"))?;
    // The data is an object, or the same as text.
    let parsed;
    let data = match detail.as_str() {
        Some(t) => {
            parsed = crate::json::Json::parse(t).map_err(|_| format!("{code}: LCSC's footprint data could not be read"))?;
            &parsed
        }
        None => detail,
    };
    let node = data
        .get("shape")
        .map(|s| s.as_arr())
        .unwrap_or(&[])
        .iter()
        .filter_map(|s| s.as_str())
        .find_map(|s| s.strip_prefix("SVGNODE~"))
        .and_then(|t| crate::json::Json::parse(t).ok())
        .ok_or(format!("{code}: LCSC has no 3D model for it"))?;
    let uuid = node.path(&["attrs", "uuid"]).and_then(|u| u.as_str()).filter(|u| u.chars().all(|c| c.is_ascii_alphanumeric())).ok_or(format!("{code}: LCSC's 3D model has no file"))?.to_string();
    let title = node.path(&["attrs", "title"]).and_then(|u| u.as_str()).unwrap_or("model").to_string();
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let clean = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect::<String>();
    let file = dir.join(format!("{}_{}_{code}.step", clean(stem), clean(&title)));
    get(&format!("https://modules.easyeda.com/qAxj6KHrDKw4blvCG8QJPs7Y/{uuid}"), Some(&file))?;
    let head = std::fs::read(&file).map(|b| b.iter().take(64).copied().collect::<Vec<u8>>()).unwrap_or_default();
    if !String::from_utf8_lossy(&head).starts_with("ISO-10303-21") {
        let _ = std::fs::remove_file(&file);
        return Err(format!("{code}: what LCSC sent is not a STEP file"));
    }
    Ok((file, title))
}
