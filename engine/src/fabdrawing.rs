// SPDX-License-Identifier: Apache-2.0
//! The fabrication drawing: what the board house is to make, on one sheet beside the Gerbers -
//! the outline with its width and height, every hole at its size, the table of holes (size,
//! plated or not, how many, what for), the layer build-up as the board file carries it, and
//! numbered notes: size, thickness and layers, material and copper, the finest track, gap and
//! hole, the vias and the mask, the finish. Everything on it is KiCad's own (dimensions, lines,
//! circles and texts on the drawings layer of a copy of the board) and KiCad plots it, with the
//! board's title block.

use crate::board::{Board, PadKind};
use crate::geom::Pt;
use crate::kicad::{self, Doc};
use crate::rng::Rng;
use crate::sexpr::Sx;
use std::path::{Path, PathBuf};

const LAYER: &str = "Dwgs.User";

/// Write `STEM-fabrication.pdf` into `out_dir` for the board in `board_file`.
pub fn write(board_file: &Path, out_dir: &Path, stem: &str) -> Result<PathBuf, String> {
    let (board, doc) = kicad::load(board_file)?;
    if board.edges.is_empty() {
        return Err("the board has no outline".into());
    }
    std::fs::create_dir_all(out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
    let copy = out_dir.join(format!("{stem}-fabrication.kicad_pcb"));
    let mut beside = vec![copy.clone(), copy.with_extension("kicad_prl")];
    let pro = board_file.with_extension("kicad_pro");
    if pro.exists() && std::fs::copy(&pro, copy.with_extension("kicad_pro")).is_ok() {
        beside.push(copy.with_extension("kicad_pro"));
    }
    let file = out_dir.join(format!("{stem}-fabrication.pdf"));
    let _ = std::fs::remove_file(&file);
    let made = draw(&board, &doc, &copy).and_then(|_| {
        let (o, c) = (file.to_string_lossy().to_string(), copy.to_string_lossy().to_string());
        kicad::run_cli(&["pcb", "export", "pdf", "--mode-single", "-l", &format!("Edge.Cuts,{LAYER}"), "--include-border-title", "--black-and-white", "--scale", "0", "-o", &o, &c])
    });
    for f in beside {
        let _ = std::fs::remove_file(f);
    }
    made?;
    if !file.exists() {
        return Err(format!("KiCad wrote no {}", file.display()));
    }
    Ok(file)
}

/// A hole of the board: its finished size and whether it is plated, and what it is for.
struct Hole {
    at: Pt,
    size: f64,
    plated: bool,
    via: bool,
}

fn holes(board: &Board) -> Vec<Hole> {
    let mut v: Vec<Hole> = board.vias.iter().filter(|v| v.drill > 0.0).map(|v| Hole { at: v.pos, size: v.drill, plated: true, via: true }).collect();
    for p in board.abs_pads() {
        if p.kind != PadKind::Smd && p.drill > 0.0 {
            v.push(Hole { at: p.shape.c, size: p.drill, plated: p.kind == PadKind::Thru, via: false });
        }
    }
    v
}

/// One line of the table of holes: size, plated, how many, what for.
pub fn hole_table(board: &Board) -> Vec<(f64, bool, usize, String)> {
    let mut rows: Vec<(f64, bool, usize, bool, bool)> = Vec::new();
    for h in holes(board) {
        let size = (h.size * 100.0).round() / 100.0;
        match rows.iter_mut().find(|r| (r.0 - size).abs() < 1e-6 && r.1 == h.plated) {
            Some(r) => {
                r.2 += 1;
                r.3 |= h.via;
                r.4 |= !h.via;
            }
            None => rows.push((size, h.plated, 1, h.via, !h.via)),
        }
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
    rows.into_iter().map(|(s, p, n, via, part)| (s, p, n, match (via, part) {
        (true, true) => "vias, parts".to_string(),
        (true, false) => "vias".to_string(),
        _ => "parts".to_string(),
    })).collect()
}

/// The board's layer build-up as its file says, front to back: name, kind, thickness, material.
pub fn build_up(doc: &Doc) -> Vec<[String; 4]> {
    let Some(st) = doc.root.child("setup").and_then(|s| s.child("stackup")) else { return Vec::new() };
    // The paste is the stencil's, not the board house's.
    st.children("layer")
        .filter(|l| !l.child("type").and_then(|t| t.text(1)).unwrap_or("").contains("Paste"))
        .map(|l| {
            let name = l.text(1).unwrap_or("").to_string();
            let kind = l.child("type").and_then(|t| t.text(1)).unwrap_or("").to_string();
            let thick = l.child("thickness").and_then(|t| t.f64(1)).map(|t| format!("{}", (t * 10000.0).round() / 10000.0)).unwrap_or_default();
            let mut material = l.child("material").and_then(|t| t.text(1)).unwrap_or("").to_string();
            if let Some(e) = l.child("epsilon_r").and_then(|t| t.f64(1)) {
                material = format!("{material} εr {e}").trim().to_string();
            }
            if let Some(c) = l.child("color").and_then(|t| t.text(1)) {
                material = format!("{material} {c}").trim().to_string();
            }
            [name, kind, thick, material]
        })
        .collect()
}

/// The notes of the drawing, numbered by the caller.
pub fn notes(board: &Board, doc: &Doc) -> Vec<String> {
    let thickness = crate::enclosure::board_thickness(doc);
    let f = crate::quote::figures(board, thickness);
    let mut v = Vec::new();
    let shape = if f.shaped { ", shaped outline" } else { "" };
    let cut = if f.cutouts > 0 { format!(", {} cut-out(s) inside", f.cutouts) } else { String::new() };
    v.push(format!("Board {:.2} x {:.2} mm{shape}{cut}, {:.2} mm thick finished, {} copper layers.", f.width, f.height, thickness, f.layers));
    let stack = crate::maker::stack_of(doc);
    let materials: Vec<String> = stack.iter().flat_map(|s| s.layers.iter()).filter(|l| l.kind != "copper" && !l.material.is_empty()).map(|l| l.material.clone()).fold(Vec::new(), |mut a, m| {
        if !a.contains(&m) {
            a.push(m);
        }
        a
    });
    if !materials.is_empty() {
        v.push(format!("Dielectrics: {} (see the build-up).", materials.join(", ")));
    }
    if let Some(s) = &stack {
        let oz = |o: f64| format!("{}", (o * 2.0).round() / 2.0);
        v.push(if s.inner_oz > 0.0 { format!("Copper: outer layers {} oz, inner layers {} oz.", oz(s.outer_oz), oz(s.inner_oz)) } else { format!("Copper: {} oz.", oz(s.outer_oz)) });
    }
    let finest: Vec<String> = [("track", f.track), ("gap", f.clearance), ("hole", f.hole)].iter().filter(|(_, x)| x.is_finite() && *x > 0.0).map(|(k, x)| format!("{k} {x:.2} mm")).collect();
    if !finest.is_empty() {
        v.push(format!("Finest: {}.", finest.join(", ")));
    }
    if f.vias > 0 {
        let open = kicad::open_vias(&doc.root);
        let mask = match open {
            [false, false] => "covered by solder mask on both faces",
            [true, true] => "open in the solder mask",
            [false, true] => "covered on the top, open on the bottom",
            [true, false] => "open on the top, covered on the bottom",
        };
        let blind = if f.blind > 0 { format!(", {} of them blind or buried", f.blind) } else { String::new() };
        v.push(format!("Vias: {}{blind}, {mask}.", f.vias));
    }
    let st = doc.root.child("setup").and_then(|s| s.child("stackup"));
    if let Some(fin) = st.and_then(|s| s.child("copper_finish")).and_then(|c| c.text(1)).filter(|c| !c.is_empty() && *c != "None") {
        v.push(format!("Surface finish: {fin}."));
    }
    v.push("Hole sizes are finished sizes. Dimensions in mm, seen from the top.".into());
    v.push("The Gerber and drill files are the master: where this drawing differs, they hold.".into());
    v
}

/// Put the drawing into a copy of the board and write it to `copy`.
fn draw(board: &Board, doc: &Doc, copy: &Path) -> Result<(), String> {
    let bb = board.bbox();
    let (w, h) = (bb.hi.x - bb.lo.x, bb.hi.y - bb.lo.y);
    // Letters in proportion to the board: the sheet is fitted to everything drawn.
    let u = (w.max(h) / 45.0).clamp(0.8, 5.0);
    let mut rng = Rng::new(0x05ee_dfab);
    let mut out: Vec<Sx> = Vec::new();

    // Width under the board, height left of it: KiCad's own dimensions, measured as it loads them.
    out.push(dimension(&mut rng, Pt::new(bb.lo.x, bb.hi.y), Pt::new(bb.hi.x, bb.hi.y), 3.0 * u, u));
    out.push(dimension(&mut rng, Pt::new(bb.lo.x, bb.hi.y), Pt::new(bb.lo.x, bb.lo.y), -3.0 * u, u));
    for hole in holes(board) {
        out.push(circle(&mut rng, hole.at, hole.size / 2.0, (u * 0.04).max(0.05)));
    }

    // The notes under the board, the holes and the build-up beside it.
    let mut y = bb.hi.y + 7.0 * u;
    out.push(text(&mut rng, "Notes", Pt::new(bb.lo.x, y), u * 1.2, true));
    y += 2.0 * u;
    // As wide as the board (and no narrower than a line of forty letters), wrapped, each
    // following line under the text of its note.
    let room = ((w.max(40.0 * u)) / (0.9 * u)) as usize;
    for (i, n) in notes(board, doc).iter().enumerate() {
        let mark = format!("{}. ", i + 1);
        for (k, l) in wrap(n, room.saturating_sub(mark.len()).max(20)).iter().enumerate() {
            let at = if k == 0 { format!("{mark}{l}") } else { format!("{}{l}", " ".repeat(mark.len())) };
            out.push(text(&mut rng, &at, Pt::new(bb.lo.x, y), u, false));
            y += 1.7 * u;
        }
    }
    let left_bottom = y;
    let x = bb.lo.x + w.max(40.0 * u) + 6.0 * u;
    let mut y = bb.lo.y;
    let rows: Vec<Vec<String>> = hole_table(board).into_iter().map(|(s, p, n, what)| vec![format!("{s:.2}"), if p { "plated" } else { "unplated" }.into(), n.to_string(), what]).collect();
    if !rows.is_empty() {
        y = table(&mut out, &mut rng, Pt::new(x, y), u, "Holes", &["Ø mm", "Plating", "Count", "For"], &rows) + 2.5 * u;
    }
    let stack: Vec<Vec<String>> = build_up(doc).into_iter().map(|r| r.to_vec()).collect();
    if !stack.is_empty() {
        y = table(&mut out, &mut rng, Pt::new(x, y), u, "Layer build-up, top to bottom", &["Layer", "Kind", "mm", "Material"], &stack);
    }
    // KiCad fits the sheet to what is drawn and puts its title block in the bottom right corner:
    // a dot far enough below keeps a band free for it.
    let top = bb.lo.y - 4.0 * u;
    let bottom = left_bottom.max(y);
    out.push(circle(&mut rng, Pt::new(bb.lo.x, bottom + (bottom - top) * 0.3), 0.005, 0.001));

    // The copy holds the outline and the drawing only: KiCad fits the sheet to all there is.
    let mut root = doc.root.clone();
    let items = root.items_mut().ok_or("bad board file")?;
    items.retain(|x| match x.head() {
        "footprint" | "zone" | "segment" | "arc" | "via" | "group" | "dimension" | "image" | "generated" | "target" | "table" => false,
        h if h.starts_with("gr_") => x.child("layer").and_then(|l| l.text(1)) == Some("Edge.Cuts"),
        _ => true,
    });
    items.extend(out);
    let mut d = doc.clone();
    d.root = root;
    d.set_comments(&["", "", "Dimensions in mm, seen from the top", "Fabrication drawing"])?;
    std::fs::write(copy, d.root.write()).map_err(|e| format!("{}: {e}", copy.display()))
}

fn layer() -> Sx {
    Sx::list("layer", vec![Sx::str(LAYER)])
}

fn xy(head: &str, p: Pt) -> Sx {
    Sx::list(head, vec![Sx::num(r4(p.x)), Sx::num(r4(p.y))])
}

fn r4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

fn stroke(w: f64) -> Sx {
    Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(r4(w))]), Sx::list("type", vec![Sx::atom("solid")])])
}

fn uuid(rng: &mut Rng) -> Sx {
    Sx::list("uuid", vec![Sx::str(rng.uuid())])
}

fn line(rng: &mut Rng, a: Pt, b: Pt, w: f64) -> Sx {
    Sx::list("gr_line", vec![xy("start", a), xy("end", b), stroke(w), layer(), uuid(rng)])
}

fn circle(rng: &mut Rng, c: Pt, r: f64, w: f64) -> Sx {
    Sx::list("gr_circle", vec![xy("center", c), xy("end", Pt::new(c.x + r, c.y)), stroke(w), Sx::list("fill", vec![Sx::atom("no")]), layer(), uuid(rng)])
}

/// A text with its top left corner at `at`.
fn text(rng: &mut Rng, s: &str, at: Pt, h: f64, bold: bool) -> Sx {
    let mut font = vec![Sx::list("size", vec![Sx::num(r4(h)), Sx::num(r4(h))]), Sx::list("thickness", vec![Sx::num(r4(h * if bold { 0.2 } else { 0.13 }))])];
    if bold {
        font.push(Sx::list("bold", vec![Sx::atom("yes")]));
    }
    let effects = Sx::list("effects", vec![Sx::list("font", font), Sx::list("justify", vec![Sx::atom("left"), Sx::atom("top")])]);
    Sx::list("gr_text", vec![Sx::str(s), Sx::list("at", vec![Sx::num(r4(at.x)), Sx::num(r4(at.y))]), layer(), uuid(rng), effects])
}

/// An aligned dimension from `a` to `b`, its line `height` to the side, in millimetres.
fn dimension(rng: &mut Rng, a: Pt, b: Pt, height: f64, u: f64) -> Sx {
    let id = uuid(rng);
    Sx::list(
        "dimension",
        vec![
            Sx::list("type", vec![Sx::atom("aligned")]),
            layer(),
            id.clone(),
            Sx::list("pts", vec![xy("xy", a), xy("xy", b)]),
            Sx::list("height", vec![Sx::num(r4(height))]),
            Sx::list(
                "format",
                vec![
                    Sx::list("prefix", vec![Sx::str("")]),
                    Sx::list("suffix", vec![Sx::str("")]),
                    Sx::list("units", vec![Sx::num(2.0)]),
                    Sx::list("units_format", vec![Sx::num(1.0)]),
                    Sx::list("precision", vec![Sx::num(2.0)]),
                ],
            ),
            Sx::list(
                "style",
                vec![
                    Sx::list("thickness", vec![Sx::num(r4((u * 0.1).max(0.1)))]),
                    Sx::list("arrow_length", vec![Sx::num(r4(u))]),
                    Sx::list("text_position_mode", vec![Sx::num(0.0)]),
                    Sx::list("arrow_direction", vec![Sx::atom("outward")]),
                    Sx::list("extension_height", vec![Sx::num(r4(u * 0.6))]),
                    Sx::list("extension_offset", vec![Sx::num(r4(u * 0.3))]),
                    Sx::list("keep_text_aligned", vec![Sx::atom("yes")]),
                ],
            ),
            Sx::list(
                "gr_text",
                vec![
                    Sx::str(""),
                    Sx::list("at", vec![Sx::num(0.0), Sx::num(0.0), Sx::num(0.0)]),
                    layer(),
                    id,
                    Sx::list("effects", vec![Sx::list("font", vec![Sx::list("size", vec![Sx::num(r4(u)), Sx::num(r4(u))]), Sx::list("thickness", vec![Sx::num(r4(u * 0.13))])])]),
                ],
            ),
        ],
    )
}

/// A table of lines and texts with its title above, its top left at `at`. Returns its bottom.
fn table(out: &mut Vec<Sx>, rng: &mut Rng, at: Pt, u: f64, title: &str, head: &[&str], rows: &[Vec<String>]) -> f64 {
    let pad = 0.7 * u;
    let row_h = 1.7 * u;
    // KiCad's stroke font is about 0.8 of its height wide, a letter.
    let width = |s: &str| s.chars().count() as f64 * 0.95 * u + 2.0 * pad;
    // A bold head is wider.
    let cols: Vec<f64> = (0..head.len()).map(|c| rows.iter().map(|r| width(r.get(c).map(|s| s.as_str()).unwrap_or(""))).fold(width(head[c]) * 1.15, f64::max)).collect();
    let total: f64 = cols.iter().sum();
    out.push(text(rng, title, at, u * 1.2, true));
    let top = at.y + 2.0 * u;
    let n = rows.len() + 1;
    let lw = (u * 0.06).max(0.05);
    for k in 0..=n {
        let y = top + k as f64 * row_h;
        out.push(line(rng, Pt::new(at.x, y), Pt::new(at.x + total, y), if k == 1 { lw * 2.0 } else { lw }));
    }
    let mut x = at.x;
    for c in 0..=cols.len() {
        out.push(line(rng, Pt::new(x, top), Pt::new(x, top + n as f64 * row_h), lw));
        if c < cols.len() {
            x += cols[c];
        }
    }
    for (k, cells) in std::iter::once(head.iter().map(|s| s.to_string()).collect::<Vec<_>>()).chain(rows.iter().cloned()).enumerate() {
        let mut x = at.x;
        for (c, s) in cells.iter().enumerate() {
            out.push(text(rng, s, Pt::new(x + pad, top + k as f64 * row_h + 0.35 * u), u, k == 0));
            x += cols.get(c).copied().unwrap_or(0.0);
        }
    }
    top + n as f64 * row_h
}

/// Words into lines of at most `room` letters.
fn wrap(s: &str, room: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        if !cur.is_empty() && cur.chars().count() + 1 + word.chars().count() > room {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}
