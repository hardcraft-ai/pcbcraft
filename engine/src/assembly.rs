// SPDX-License-Identifier: Apache-2.0
//! Assembly drawings: where each part goes on the board, a page a face that has parts, for
//! whoever fits or checks the boards by hand. KiCad draws them from the board's fabrication
//! layers (`kicad-cli pcb export pdf`): the outline, each part's body and pads with its
//! reference, pin 1 marked, and a part not fitted crossed out. The title block says which build
//! it is: the variant, the parts left out, the values it changes and how many parts go on each face.

use crate::board::Board;
use crate::fab::{fitted, ref_key};
use crate::kicad;
use crate::sexpr::Sx;
use std::path::{Path, PathBuf};

/// Room of a line of the title block, in letters.
const LINE: usize = 72;

/// Write the drawings of the board in `board_file` (fitted as it stands there) into `out_dir`:
/// `STEM-assembly-top.pdf`, and `STEM-assembly-bottom.pdf` (seen from below) when parts go on the
/// back too. `variant` names the build for the title block ("" for the board itself); `base`,
/// the board as it is without the variant, tells the values the variant changes.
pub fn write(board_file: &Path, board: &Board, out_dir: &Path, stem: &str, variant: &str, base: Option<&Board>) -> Result<Vec<PathBuf>, String> {
    let parts: Vec<_> = board.parts.iter().filter(|p| !p.pads.is_empty() && !p.has_attr("board_only")).collect();
    let top = parts.iter().filter(|p| fitted(p) && !p.back).count();
    let bottom = parts.iter().filter(|p| fitted(p) && p.back).count();
    let left: Vec<String> = parts.iter().filter(|p| p.has_attr("dnp")).map(|p| p.refdes.clone()).collect();
    let mut values: Vec<(String, String)> = match base {
        Some(b) => parts
            .iter()
            .filter(|p| fitted(p))
            .filter_map(|p| b.parts.iter().find(|q| q.refdes == p.refdes).filter(|q| q.value != p.value).map(|_| (p.refdes.clone(), p.value.clone())))
            .collect(),
        None => Vec::new(),
    };
    values.sort_by_key(|(r, _)| ref_key(r));
    let build = if variant.is_empty() { String::new() } else { format!(" - variant {variant}") };
    let count = format!("{} part(s) fitted: {top} on the top, {bottom} on the bottom", top + bottom);
    let out = if left.is_empty() { "Every part fitted".to_string() } else { line("Not fitted: ", &ranges(&left), "the BOM") };
    let changed = if values.is_empty() {
        String::new()
    } else {
        line(&format!("Values in {variant}: "), &values.iter().map(|(r, v)| format!("{r} {v}")).collect::<Vec<_>>(), "the BOM")
    };

    std::fs::create_dir_all(out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
    let (b, mut doc) = kicad::load(board_file)?;
    let copy = out_dir.join(format!("{stem}-assembly.kicad_pcb"));
    let mut beside = vec![copy.clone(), copy.with_extension("kicad_prl")];
    let pro = board_file.with_extension("kicad_pro");
    if pro.exists() && std::fs::copy(&pro, copy.with_extension("kicad_pro")).is_ok() {
        beside.push(copy.with_extension("kicad_pro"));
    }
    let mut files = Vec::new();
    let mut made = Ok(());
    for (face, layer, any) in [("top", "F.Fab", true), ("bottom", "B.Fab", bottom > 0)] {
        if !any {
            continue;
        }
        let file = out_dir.join(format!("{stem}-assembly-{face}.pdf"));
        let _ = std::fs::remove_file(&file);
        // KiCad's title block shows comment 4 at the top and comment 1 at the bottom.
        let heading = format!("Assembly drawing, {face}{}{build}", if face == "bottom" { " (seen from below)" } else { "" });
        doc.set_comments(&[changed.as_str(), out.as_str(), count.as_str(), heading.as_str()])?;
        let drawn = kicad::save(&b, &doc, &copy, &kicad::SaveOptions::default()).and_then(|_| only_drawn(&copy)).and_then(|_| {
            let mut args = vec!["pcb", "export", "pdf", "--mode-single", "-l"];
            let layers = format!("{layer},Edge.Cuts");
            args.push(&layers);
            args.extend(["--crossout-DNP-footprints-on-fab-layers", "--sketch-pads-on-fab-layers", "--include-border-title", "--black-and-white", "--exclude-value", "--scale", "0"]);
            if face == "bottom" {
                args.push("--mirror");
            }
            let o = file.to_string_lossy().to_string();
            let c = copy.to_string_lossy().to_string();
            args.extend(["-o", o.as_str(), c.as_str()]);
            kicad::run_cli(&args)
        });
        match drawn {
            Ok(_) if file.exists() => files.push(file),
            Ok(_) => made = Err(format!("KiCad wrote no {}", file.display())),
            Err(e) => {
                made = Err(e);
                break;
            }
        }
    }
    for f in beside {
        let _ = std::fs::remove_file(f);
    }
    made.map(|_| files)
}

/// Keep in the copy drawn from only what the drawing shows and what KiCad sizes the page by.
/// KiCad scales the drawing to the box round everything on the board, drawn or not: a keep-out
/// of a footprint far out, a hidden datasheet address in large letters, copper past the edge
/// shrink the board on the paper to a stamp. Zones, tracks, vias and the drawings of other
/// layers go, and hidden fields are emptied; references, bodies, pads and the outline stay.
fn only_drawn(copy: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(copy).map_err(|e| format!("{}: {e}", copy.display()))?;
    let mut root = Sx::parse(&text)?;
    let drawn = |x: &Sx| x.child("layer").and_then(|l| l.text(1)).is_some_and(|l| matches!(l, "Edge.Cuts" | "F.Fab" | "B.Fab"));
    let Some(items) = root.items_mut() else { return Err("bad board file".into()) };
    items.retain(|x| match x.head() {
        "zone" | "segment" | "arc" | "via" | "group" | "dimension" | "image" | "generated" | "target" => false,
        h if h.starts_with("gr_") => drawn(x),
        _ => true,
    });
    for fp in items.iter_mut().filter(|x| x.head() == "footprint") {
        let Some(parts) = fp.items_mut() else { continue };
        parts.retain(|x| !matches!(x.head(), "zone" | "group" | "dimension"));
        for p in parts.iter_mut().filter(|x| x.head() == "property") {
            let hidden = p.flag("hide") || p.child("effects").is_some_and(|e| e.flag("hide"));
            if hidden {
                if let Some(v) = p.items_mut().and_then(|v| v.get_mut(2)) {
                    *v = Sx::str("");
                }
            }
        }
    }
    std::fs::write(copy, root.write()).map_err(|e| format!("{}: {e}", copy.display()))
}

/// A line of the title block: what is said and the items, cut where the line ends with where the rest is.
fn line(what: &str, items: &[String], rest: &str) -> String {
    let mut s = what.to_string();
    for (i, it) in items.iter().enumerate() {
        let sep = if i == 0 { "" } else { ", " };
        let tail = format!(" … ({} more, see {rest})", items.len() - i);
        if s.len() + sep.len() + it.len() + if i + 1 < items.len() { tail.len() } else { 0 } > LINE {
            return format!("{s}{tail}");
        }
        s.push_str(sep);
        s.push_str(it);
    }
    s
}

/// References in natural order with runs joined: R3, R4, R5, R9 as R3-R5, R9.
pub fn ranges(refs: &[String]) -> Vec<String> {
    let mut r: Vec<(String, u64, String)> = refs.iter().map(|x| {
        let (p, n) = ref_key(x);
        (p, n, x.clone())
    }).collect();
    r.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < r.len() {
        let mut j = i;
        // A run is of plain references (a prefix and a number), each one more than the last.
        while j + 1 < r.len() && r[j + 1].0 == r[i].0 && r[j + 1].1 == r[j].1 + 1 && r[j + 1].2 == format!("{}{}", r[j + 1].0, r[j + 1].1) && r[i].2 == format!("{}{}", r[i].0, r[i].1) {
            j += 1;
        }
        out.push(match j - i {
            0 => r[i].2.clone(),
            1 => format!("{}, {}", r[i].2, r[j].2),
            _ => format!("{}-{}", r[i].2, r[j].2),
        });
        i = j + 1;
    }
    out
}
