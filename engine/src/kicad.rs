// SPDX-License-Identifier: Apache-2.0
//! KiCad board files: read a `.kicad_pcb` into the board model and write placement and routing back.
//!
//! The file is kept as a tree, so everything PCBCraft does not understand (silkscreen, 3D models,
//! zones, settings) passes through untouched.

use crate::board::*;
use crate::geom::*;
use crate::json::Json;
use crate::rng::Rng;
use crate::sexpr::Sx;
use std::collections::HashMap;
use std::path::Path;

/// A loaded board file: the tree and where each part of the model sits in it.
#[derive(Clone)]
pub struct Doc {
    pub root: Sx,
    part_nodes: Vec<usize>,
    /// The file names its nets where they are used, as KiCad 10 writes them, and has no table of
    /// nets: they are numbered while it is read and named again when it is written.
    named_nets: bool,
    /// The copper as it was read: tracks, vias and where the parts stand. While a board being
    /// written still has this copper, the zone fills in the file are still true.
    copper: u64,
}

/// A number that changes when tracks, vias or the places of parts do.
fn copper_mark(board: &Board) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let pt = |p: Pt, h: &mut std::collections::hash_map::DefaultHasher| {
        p.x.to_bits().hash(h);
        p.y.to_bits().hash(h);
    };
    for t in &board.tracks {
        pt(t.a, &mut h);
        pt(t.b, &mut h);
        (t.width.to_bits(), t.layer, t.net).hash(&mut h);
    }
    for v in &board.vias {
        pt(v.pos, &mut h);
        (v.dia.to_bits(), v.drill.to_bits(), v.net).hash(&mut h);
    }
    for p in &board.parts {
        pt(p.pos, &mut h);
        (p.rot.to_bits(), p.back).hash(&mut h);
    }
    h.finish()
}

/// How far from what changed a zone's fill may still be true, mm: past the clearance and the
/// thermal spokes of what is near.
const FILL_REACH: f64 = 1.0;

/// Where the copper of the board differs from the file it was read from: boxes about the parts
/// that moved (where they stood and where they stand), the copper taken up and the copper laid.
/// Empty when nothing differs.
fn changed_boxes(board: &Board, doc: &Doc) -> Vec<Aabb> {
    let mut out = Vec::new();
    if copper_mark(board) == doc.copper {
        return out;
    }
    let items = doc.root.items();
    let found = doc.footprints();
    let nodes = if found.len() == board.parts.len() { found } else { doc.part_nodes.clone() };
    let pads = board.abs_pads();
    for (i, (part, &ni)) in board.parts.iter().zip(&nodes).enumerate() {
        let Some(at) = items.get(ni).and_then(|n| n.child("at")) else { continue };
        let (was, rot) = (Pt::new(at.f64(1).unwrap_or(0.0), at.f64(2).unwrap_or(0.0)), at.f64(3).unwrap_or(0.0));
        if was.dist(part.pos) < 1e-6 && (rot - part.rot).abs() < 1e-6 {
            continue;
        }
        let mut b = part.abs_body();
        for a in pads.iter().filter(|a| a.part == i) {
            let x = a.shape.aabb();
            b.add(x.lo);
            b.add(x.hi);
        }
        // Turned, it may reach anywhere within its half diagonal of where it stood.
        let r = (b.w().max(b.h()) / 2.0).max(0.0);
        out.push(b.grow(r));
        let d = was - part.pos;
        out.push(Aabb { lo: b.lo + d, hi: b.hi + d }.grow(r));
    }
    let mut left: std::collections::HashMap<Piece, usize> = std::collections::HashMap::new();
    for p in board.tracks.iter().map(piece_of_track).chain(board.vias.iter().map(piece_of_via)) {
        *left.entry(p).or_default() += 1;
    }
    let track_box = |t: &Track| {
        let mut b = Aabb::empty();
        b.add(t.a);
        b.add(t.b);
        b.grow(t.width / 2.0)
    };
    let via_box = |v: &Via| Aabb { lo: v.pos, hi: v.pos }.grow(v.dia / 2.0);
    for n in items.iter().filter(|n| matches!(n.head(), "segment" | "via" | "arc")) {
        let (tracks, via) = copper_of_node(n, &board.layers);
        let pieces: Vec<Piece> = tracks.iter().map(piece_of_track).chain(via.iter().map(piece_of_via)).collect();
        let mut need: std::collections::HashMap<Piece, usize> = std::collections::HashMap::new();
        for p in &pieces {
            *need.entry(*p).or_default() += 1;
        }
        if !pieces.is_empty() && need.iter().all(|(p, c)| left.get(p).copied().unwrap_or(0) >= *c) {
            for (p, c) in need {
                *left.get_mut(&p).unwrap() -= c;
            }
        } else {
            out.extend(tracks.iter().map(track_box));
            out.extend(via.iter().map(via_box));
        }
    }
    for t in &board.tracks {
        if let Some(c) = left.get_mut(&piece_of_track(t)).filter(|c| **c > 0) {
            *c -= 1;
            out.push(track_box(t));
        }
    }
    for v in &board.vias {
        if let Some(c) = left.get_mut(&piece_of_via(v)).filter(|c| **c > 0) {
            *c -= 1;
            out.push(via_box(v));
        }
    }
    out
}

/// Is the fill of a zone drawn within `outline` still true where the board `changed`?
fn fill_holds(changed: &[Aabb], outline: &Aabb) -> bool {
    changed.iter().all(|c| c.grow(FILL_REACH).gap(outline) > 0.0)
}

/// The box of a zone node's outlines.
fn zone_node_box(n: &Sx) -> Aabb {
    let mut b = Aabb::empty();
    for pg in n.items().iter().filter(|c| c.head() == "polygon") {
        for xy in pg.child("pts").map(|p| p.items()).unwrap_or_default().iter().filter(|c| c.head() == "xy") {
            b.add(Pt::new(xy.f64(1).unwrap_or(0.0), xy.f64(2).unwrap_or(0.0)));
        }
    }
    b
}

/// Take the fills off the board's zones that the file is written without, as `save` writes it:
/// those near copper or parts that changed since the file was read. The nets of those zones.
pub fn drop_stale_fills(board: &mut Board, doc: &Doc) -> Vec<usize> {
    let mut nets = Vec::new();
    for i in stale_fills(board, doc) {
        let z = &mut board.zones[i];
        z.fills.clear();
        if !nets.contains(&z.net) {
            nets.push(z.net);
        }
    }
    nets
}

/// The filled zones, by number, whose fill is no longer true: near copper or parts that changed
/// since the file was read.
pub fn stale_fills(board: &Board, doc: &Doc) -> Vec<usize> {
    let changed = changed_boxes(board, doc);
    let holds = |z: &Zone| {
        let mut b = Aabb::empty();
        z.polys.iter().flatten().for_each(|p| b.add(*p));
        fill_holds(&changed, &b)
    };
    (0..board.zones.len()).filter(|&i| !board.zones[i].fills.is_empty() && !holds(&board.zones[i])).collect()
}

impl Doc {
    /// Say whether the vias are covered by solder mask (tented) or left open in it, on both
    /// faces. That is a property of the whole board, kept in its setup.
    pub fn set_vias_covered(&mut self, covered: bool) -> Result<(), String> {
        let setup = self.root.child_mut("setup").and_then(|s| s.items_mut()).ok_or("the board file has no setup to keep this in")?;
        // In the form the file has: KiCad 10 says yes or no for each side.
        let kicad10 = setup.iter().find(|c| c.head() == "tenting").is_some_and(|t| t.child("front").is_some() || t.child("back").is_some());
        let node = if kicad10 {
            let yn = Sx::atom(if covered { "yes" } else { "no" });
            Sx::list("tenting", vec![Sx::list("front", vec![yn.clone()]), Sx::list("back", vec![yn])])
        } else if covered {
            Sx::list("tenting", vec![Sx::atom("front"), Sx::atom("back")])
        } else {
            Sx::list("tenting", vec![Sx::atom("none")])
        };
        match setup.iter().position(|c| c.head() == "tenting") {
            Some(i) => setup[i] = node,
            None => {
                // Before the plot settings, where KiCad writes it.
                let at = setup.iter().position(|c| c.head() == "pcbplotparams").unwrap_or(setup.len());
                setup.insert(at, node);
            }
        }
        Ok(())
    }

    /// Take parts out of the board and of the file tree alike.
    pub fn remove_parts(&mut self, board: &mut Board, gone: &[usize]) {
        let nodes: Vec<usize> = gone.iter().filter_map(|&i| self.part_nodes.get(i).copied()).collect();
        // The fills stay true without the parts: where they stood is only left unfilled.
        let held = copper_mark(board) == self.copper;
        let mut i = 0;
        board.parts.retain(|_| {
            i += 1;
            !gone.contains(&(i - 1))
        });
        let mut i = 0;
        self.part_nodes.retain(|_| {
            i += 1;
            !gone.contains(&(i - 1))
        });
        let Some(items) = self.root.items_mut() else { return };
        let mut i = 0;
        items.retain(|_| {
            i += 1;
            !nodes.contains(&(i - 1))
        });
        for n in self.part_nodes.iter_mut() {
            *n -= nodes.iter().filter(|&&m| m < *n).count();
        }
        if held {
            self.copper = copper_mark(board);
        }
    }

    /// Where the footprints are in the tree as it stands now, in the order of the board's parts.
    /// The parts are read in the order of their footprints and stay in it, so the footprints
    /// found are the parts as long as there are as many of them.
    fn footprints(&self) -> Vec<usize> {
        self.root.items().iter().enumerate().filter(|(_, c)| matches!(c.head(), "footprint" | "module")).map(|(i, _)| i).collect()
    }

    /// Find the parts in the tree again, after things were put into or taken out of its top by
    /// hand (`root.items_mut()`): what stands before a footprint moves it. Nothing is done while
    /// the tree holds another number of footprints than there are parts (one just added).
    pub fn reindex(&mut self) {
        let found = self.footprints();
        if found.len() == self.part_nodes.len() {
            self.part_nodes = found;
        }
    }

    /// Take things out of the top of the tree. The parts keep their places in it.
    pub fn retain(&mut self, keep: impl Fn(&Sx) -> bool) {
        let Some(items) = self.root.items_mut() else { return };
        let kept: Vec<bool> = items.iter().map(&keep).collect();
        let mut new = Vec::with_capacity(kept.len());
        let mut k = 0;
        for &b in &kept {
            new.push(k);
            k += b as usize;
        }
        let mut i = 0;
        items.retain(|_| {
            i += 1;
            kept[i - 1]
        });
        for n in self.part_nodes.iter_mut() {
            *n = new[*n];
        }
    }

    /// Write the board's name, its revision and the day into the title block, where KiCad keeps
    /// them and prints them on its drawings.
    pub fn set_identity(&mut self, title: &str, rev: &str, date: &str) -> Result<(), String> {
        let items = self.root.items_mut().ok_or("bad board file")?;
        let at = match items.iter().position(|c| c.head() == "title_block") {
            Some(i) => i,
            None => {
                // After the paper size, where KiCad writes it.
                let i = items.iter().position(|c| c.head() == "paper").or_else(|| items.iter().position(|c| c.head() == "general")).map(|i| i + 1).unwrap_or(1.min(items.len()));
                items.insert(i, Sx::list("title_block", vec![]));
                for n in self.part_nodes.iter_mut().filter(|n| **n >= i) {
                    *n += 1;
                }
                i
            }
        };
        let block = items[at].items_mut().ok_or("bad title block")?;
        for (k, (name, value)) in [("title", title), ("date", date), ("rev", rev)].into_iter().enumerate() {
            let node = Sx::list(name, vec![Sx::str(value)]);
            match block.iter().position(|c| c.head() == name) {
                Some(i) => block[i] = node,
                None => block.insert((k + 1).min(block.len()), node),
            }
        }
        Ok(())
    }

    /// The comments of the title block, comment 1 first: an empty one is taken away.
    pub fn set_comments(&mut self, comments: &[&str]) -> Result<(), String> {
        let items = self.root.items_mut().ok_or("bad board file")?;
        let at = match items.iter().position(|c| c.head() == "title_block") {
            Some(i) => i,
            None => {
                let i = items.iter().position(|c| c.head() == "paper").or_else(|| items.iter().position(|c| c.head() == "general")).map(|i| i + 1).unwrap_or(1.min(items.len()));
                items.insert(i, Sx::list("title_block", vec![]));
                for n in self.part_nodes.iter_mut().filter(|n| **n >= i) {
                    *n += 1;
                }
                i
            }
        };
        let block = items[at].items_mut().ok_or("bad title block")?;
        for (k, text) in comments.iter().enumerate() {
            let no = (k + 1).to_string();
            let here = block.iter().position(|c| c.head() == "comment" && c.text(1) == Some(no.as_str()));
            let node = Sx::list("comment", vec![Sx::atom(no.clone()), Sx::str(*text)]);
            match (here, text.is_empty()) {
                (Some(i), true) => {
                    block.remove(i);
                }
                (Some(i), false) => block[i] = node,
                (None, false) => block.push(node),
                (None, true) => {}
            }
        }
        Ok(())
    }

    /// The footprint of part `i` in the file tree.
    pub fn part_node(&self, i: usize) -> Option<&Sx> {
        self.part_nodes.get(i).and_then(|&n| self.root.items().get(n))
    }

    pub fn part_node_mut(&mut self, i: usize) -> Option<&mut Sx> {
        let n = *self.part_nodes.get(i)?;
        self.root.items_mut()?.get_mut(n)
    }

    /// Set the component classes of a part, in place of those the footprint had.
    pub fn set_classes(&mut self, i: usize, classes: &[String]) {
        let Some(v) = self.part_node_mut(i).and_then(|n| n.items_mut()) else { return };
        v.retain(|c| c.head() != "component_classes");
        if classes.is_empty() {
            return;
        }
        // Where KiCad writes it: after the fields, before the path to the symbol.
        let at = v.iter().position(|c| ["path", "sheetname", "attr"].contains(&c.head())).unwrap_or(v.len());
        v.insert(at, Sx::list("component_classes", classes.iter().map(|c| Sx::list("class", vec![Sx::str(c.as_str())])).collect()));
    }

    /// Set a named field of a part, adding it (hidden) when the footprint has none.
    pub fn set_field(&mut self, i: usize, name: &str, value: &str) {
        let Some(v) = self.part_node_mut(i).and_then(|n| n.items_mut()) else { return };
        match v.iter_mut().find(|c| c.head() == "property" && c.text(1) == Some(name)).and_then(|c| c.items_mut()) {
            Some(prop) => prop[2] = Sx::str(value),
            None => v.push(Sx::list(
                "property",
                vec![
                    Sx::str(name),
                    Sx::str(value),
                    Sx::list("at", vec![Sx::num(0.0), Sx::num(0.0), Sx::num(0.0)]),
                    Sx::list("layer", vec![Sx::str("F.Fab")]),
                    Sx::list("hide", vec![Sx::atom("yes")]),
                    Sx::list("effects", vec![Sx::list("font", vec![Sx::list("size", vec![Sx::num(1.0), Sx::num(1.0)]), Sx::list("thickness", vec![Sx::num(0.15)])])]),
                ],
            )),
        }
    }
}

/// Turn a footprint over to the other side of the board, the way KiCad's flip does: every layer
/// to its twin on the other side (F.Cu to B.Cu, F.SilkS to B.SilkS…), what is drawn mirrored
/// left to right about the part's own centre, and its texts read mirrored. The part stays where it
/// is. For one-pad parts such as test points this is all there is to it; the board's copper to the
/// pad is the caller's to mend.
pub fn turn_over(node: &mut Sx) {
    fn layer_twin(s: &str) -> Option<String> {
        if let Some(r) = s.strip_prefix("F.") {
            Some(format!("B.{r}"))
        } else {
            s.strip_prefix("B.").map(|r| format!("F.{r}"))
        }
    }
    fn swap_layers(x: &mut Sx) {
        if let Some(v) = x.items_mut() {
            for c in v.iter_mut() {
                match c {
                    Sx::Str(s) | Sx::Atom(s) => {
                        if let Some(t) = layer_twin(s) {
                            *s = t;
                        }
                    }
                    Sx::List(_) => swap_layers(c),
                }
            }
        }
    }
    fn mirror_points(x: &mut Sx, top: bool, pad: bool) {
        let head = x.head().to_string();
        if !top && matches!(head.as_str(), "at" | "start" | "end" | "center" | "mid" | "xy") {
            if let Some(v) = x.items_mut() {
                if let Some(n) = v.get(1).and_then(|n| match n {
                    Sx::Atom(a) => a.parse::<f64>().ok(),
                    _ => None,
                }) {
                    v[1] = Sx::num(if n == 0.0 { 0.0 } else { -n });
                }
                // A pad's angle mirrors too; a text keeps its own and reads mirrored instead.
                if head == "at" && pad {
                    if let Some(a) = v.get(3).and_then(|n| match n {
                        Sx::Atom(a) => a.parse::<f64>().ok(),
                        _ => None,
                    }) {
                        v[3] = Sx::num(norm_angle(180.0 - a));
                    }
                }
            }
            return;
        }
        // The footprint's own place on the board stays; zones inside it are in board coordinates.
        if !top && head == "zone" {
            return;
        }
        if let Some(v) = x.items_mut() {
            for c in v.iter_mut() {
                if top && c.head() == "at" {
                    continue;
                }
                if matches!(c, Sx::List(_)) {
                    let p = head == "pad";
                    mirror_points(c, false, p);
                }
            }
        }
    }
    fn mirror_texts(x: &mut Sx) {
        if let Some(v) = x.items_mut() {
            for c in v.iter_mut() {
                if c.head() == "effects" {
                    let e = c.items_mut().unwrap();
                    match e.iter_mut().find(|j| j.head() == "justify") {
                        Some(j) => {
                            let jv = j.items_mut().unwrap();
                            let had = jv.iter().position(|a| matches!(a, Sx::Atom(s) if s == "mirror"));
                            match had {
                                Some(i) => {
                                    jv.remove(i);
                                    if jv.len() == 1 {
                                        e.retain(|k| k.head() != "justify");
                                    }
                                }
                                None => jv.push(Sx::atom("mirror")),
                            }
                        }
                        None => e.push(Sx::list("justify", vec![Sx::atom("mirror")])),
                    }
                } else if matches!(c, Sx::List(_)) {
                    mirror_texts(c);
                }
            }
        }
    }
    swap_layers(node);
    mirror_points(node, true, false);
    mirror_texts(node);
}

pub fn load(path: &Path) -> Result<(Board, Doc), String> {
    let src = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let read = |ext: &str| std::fs::read_to_string(path.with_extension(ext)).ok();
    from_texts(&src, read("kicad_pro").as_deref(), read("kicad_dru").as_deref())
}

/// A board from the text of its file, with the project file and the design rules file that lie
/// beside it given as text too: the board as it was at some point in its history.
pub fn from_texts(src: &str, project: Option<&str>, rules: Option<&str>) -> Result<(Board, Doc), String> {
    let (mut board, doc) = parse(src)?;
    if let Some(j) = project.and_then(|t| Json::parse(t).ok()) {
        rules_from_project(&j, &mut board);
    }
    // Wishes for classes to keep apart are written beside the project, as design rules.
    if let Some(txt) = rules {
        board.apart = crate::classes::read_aparts(txt);
        board.among = crate::classes::read_amongs(txt);
        board.part_apart = crate::classes::read_part_aparts(txt);
        board.part_out_of = crate::classes::read_part_out_ofs(txt);
        board.part_edge = crate::classes::read_part_edges(txt);
        board.class_layers = crate::classes::read_class_layers(txt);
        board.class_no_vias = crate::classes::read_no_vias(txt);
    }
    net_ties(&mut board);
    Ok((board, doc))
}

/// A net tie is copper of two nets at once: a drawing from one pad of its footprint to another.
/// Given to the one net it would shut the other out of its own pad, and to which one would hang
/// on the order the pads stand in. Each net keeps its pad, and of the copper between them stays,
/// as copper of no net, what lies further from both pads than their clearance: a track of either
/// net that ends on its pad is clear of it, and a third net finds no way across. Where nothing
/// stays, the clearance to the two pads leaves it none, unless its class keeps less than the
/// board's default.
///
/// Only copper that keeps between the pads it joins is a tie. What reaches past them, an antenna
/// from its feed to ground or a shield, is a shape of its own and stays whole.
fn net_ties(board: &mut Board) {
    for k in 0..board.parts.len() {
        let pads = &board.parts[k].pads;
        let bounds = |p: &Pad| RBox { c: p.pos, hx: p.hx, hy: p.hy, r: p.r, rot: p.rot }.aabb();
        // For each drawing that is a tie, its place among the pads and what is left of it.
        let mut ties: Vec<(usize, Vec<Pad>)> = Vec::new();
        for (i, g) in pads.iter().enumerate().filter(|(_, g)| g.name.is_empty() && g.kind == PadKind::Smd) {
            let b = bounds(g);
            let mut met: Vec<(Aabb, usize)> =
                pads.iter().filter(|p| !p.name.is_empty() && p.net != NO_NET && p.layers & g.layers != 0).map(|p| (bounds(p), p.net)).filter(|(a, _)| a.overlap(&b) > 0.0).collect();
            if met.iter().all(|m| m.1 == met[0].1) {
                continue;
            }
            let mut hull = Aabb::empty();
            for (a, _) in &met {
                hull.add(a.lo);
                hull.add(a.hi);
            }
            let hull = hull.grow(0.05);
            if b.lo.x < hull.lo.x || b.lo.y < hull.lo.y || b.hi.x > hull.hi.x || b.hi.y > hull.hi.y {
                continue;
            }
            let upright = hull.h() > hull.w();
            let span = |a: &Aabb| if upright { (a.lo.y, a.hi.y) } else { (a.lo.x, a.hi.x) };
            met.sort_by(|p, q| span(&p.0).0.total_cmp(&span(&q.0).0));
            let mut left = Vec::new();
            for w in met.windows(2) {
                let ((a, na), (c, nc)) = (&w[0], &w[1]);
                let same = na == nc;
                let gap = |n: usize| if same { 0.0 } else { board.pair_clearance(n, NO_NET) };
                let (lo, hi) = (span(a).1 + gap(*na), span(c).0 - gap(*nc));
                if hi - lo <= 1e-6 {
                    continue;
                }
                let area = if upright { Aabb { lo: Pt::new(b.lo.x, lo), hi: Pt::new(b.hi.x, hi) } } else { Aabb { lo: Pt::new(lo, b.lo.y), hi: Pt::new(hi, b.hi.y) } };
                left.push(Pad { net: if same { *na } else { NO_NET }, pos: area.center(), hx: area.w() / 2.0, hy: area.h() / 2.0, ..g.clone() });
            }
            ties.push((i, left));
        }
        let pads = &mut board.parts[k].pads;
        for (i, left) in ties.into_iter().rev() {
            pads.splice(i..=i, left);
        }
    }
}

/// The board read again from a document changed in place: as `load` reads the file at `path`
/// (its project's rules and classes too, from the files beside it), and written back the way the
/// file came (nets by name, as KiCad 10 writes them, or numbered).
pub fn reparse(doc: &Doc, path: &Path) -> Result<(Board, Doc), String> {
    let read = |ext: &str| std::fs::read_to_string(path.with_extension(ext)).ok();
    reparse_with(doc, read("kicad_pro").as_deref(), read("kicad_dru").as_deref())
}

/// As [`reparse`], by the project and the design rules given.
pub fn reparse_with(doc: &Doc, project: Option<&str>, rules: Option<&str>) -> Result<(Board, Doc), String> {
    let (b, mut d) = from_texts(&doc.root.write(), project, rules)?;
    d.named_nets = doc.named_nets;
    Ok((b, d))
}

pub fn parse(src: &str) -> Result<(Board, Doc), String> {
    let mut root = Sx::parse(src)?;
    let named_nets = number_nets(&mut root);
    if root.head() != "kicad_pcb" {
        return Err("not a KiCad board file".into());
    }
    plain_layer_names(&mut root);
    let mut board = Board::default();
    board.rules.shared_yards = yards_from_env().unwrap_or(false);

    // Copper layers, front first and back last.
    let mut copper: Vec<(i64, String)> = Vec::new();
    if let Some(layers) = root.child("layers") {
        for l in layers.items().iter().skip(1) {
            if let (Some(num), Some(name)) = (l.text(0).and_then(|t| t.parse::<i64>().ok()), l.text(1)) {
                if name.ends_with(".Cu") {
                    let order = match name {
                        "F.Cu" => i64::MIN,
                        "B.Cu" => i64::MAX,
                        _ => num,
                    };
                    copper.push((order, name.to_string()));
                }
            }
        }
    }
    copper.sort();
    board.layers = copper.into_iter().map(|(_, n)| n).collect();
    if board.layers.is_empty() {
        board.layers = vec!["F.Cu".into(), "B.Cu".into()];
    }
    let layer_of = |name: &str| board.layers.iter().position(|l| l == name);

    board.open_vias = open_vias(&root);
    // What the placer of names drew on the board the last time it ran.
    let drawn: std::collections::HashSet<&str> = root
        .children("group")
        .filter(|g| g.text(1) == Some(crate::silk::GROUP))
        .filter_map(|g| g.child("members"))
        .flat_map(|m| (1..m.items().len()).filter_map(|i| m.text(i)))
        .collect();
    let placed = |node: &Sx| node.child("uuid").and_then(|u| u.text(1)).is_some_and(|u| drawn.contains(u));
    // What the board says about itself: each mark a group of its own, found by its drawing's ids.
    let mut marked: HashMap<&str, usize> = HashMap::new();
    for g in root.children("group") {
        let Some(spec) = g.text(1).and_then(|n| n.strip_prefix(crate::marks::GROUP)) else { continue };
        let mut words = spec.split_whitespace().map(String::from);
        let Some(kind) = words.next() else { continue };
        for id in g.child("members").map(|m| (1..m.items().len()).filter_map(|i| m.text(i)).collect::<Vec<_>>()).unwrap_or_default() {
            marked.insert(id, board.marks.len());
        }
        board.marks.push(Mark { kind, spec: words.collect(), area: Aabb::empty(), back: false, lines: Vec::new(), texts: Vec::new(), ink: Vec::new() });
    }
    let mark_of = |node: &Sx| node.child("uuid").and_then(|u| u.text(1)).and_then(|u| marked.get(u).copied());
    board.thickness = root.child("general").and_then(|g| g.child("thickness")).and_then(|t| t.f64(1)).filter(|t| *t > 0.0).unwrap_or(0.0);
    if let Some(t) = root.child("title_block") {
        board.title = t.child("title").and_then(|c| c.text(1)).unwrap_or("").to_string();
        board.rev = t.child("rev").and_then(|c| c.text(1)).unwrap_or("").to_string();
    }
    board.variants = crate::variant::names_of(&root);

    for n in root.children("net") {
        let id = n.f64(1).unwrap_or(0.0) as usize;
        if board.nets.len() <= id {
            board.nets.resize(id + 1, String::new());
        }
        board.nets[id] = n.text(2).unwrap_or("").to_string();
    }
    if board.nets.is_empty() {
        board.nets.push(String::new());
    }

    let mut part_nodes = Vec::new();
    // KiKit draws a panel's V-cuts as lines on the comments layer, each with a V-CUT text.
    let (mut notes, mut vcut_labels) = (Vec::new(), Vec::new());
    for (i, node) in root.items().iter().enumerate() {
        match node.head() {
            "footprint" | "module" => {
                let part = parse_footprint(node, &board.layers);
                // Outline drawn inside a footprint (connectors that define the board edge).
                for g in node.items().iter().filter(|g| g.head().starts_with("fp_") && layer_name(g) == Some("Edge.Cuts")) {
                    let mut segs = Vec::new();
                    outline(g, &mut segs);
                    board.edges.extend(segs.into_iter().map(|(a, b)| (part.to_abs(a), part.to_abs(b))));
                }
                board.parts.push(part);
                part_nodes.push(i);
            }
            "segment" | "arc" | "via" => {
                let (tracks, via) = copper_of_node(node, &board.layers);
                board.tracks.extend(tracks);
                board.vias.extend(via);
            }
            "zone" => {
                let net = num(node, "net", 0.0) as usize;
                let mut layers = layer_mask(node, &board.layers);
                if let Some(k) = layer_name(node).and_then(layer_of) {
                    layers |= 1 << k;
                }
                // A teardrop belongs to the track it was made for, and goes with it.
                if net != NO_NET && layers != 0 && !is_teardrop(node) {
                    let polys = zone_polys(node);
                    let area = polys.iter().map(|p| (0..p.len()).map(|i| p[i].cross(p[(i + 1) % p.len()])).sum::<f64>().abs() / 2.0).fold(0.0, f64::max);
                    let fills = node
                        .children("filled_polygon")
                        .filter_map(|f| Some((layer_name(f).and_then(layer_of)?, f.child("pts")?.children("xy").filter_map(|p| Some(Pt::new(p.f64(1)?, p.f64(2)?))).collect::<Vec<Pt>>())))
                        .filter(|(_, poly)| poly.len() >= 3)
                        .collect();
                    board.zones.push(Zone { net, layers, area, polys, priority: num(node, "priority", 0.0) as i64, fills, gap: node.child("connect_pads").map_or(0.0, |c| num(c, "clearance", 0.0)), min_width: num(node, "min_thickness", 0.25) });
                }
                board.keepouts.extend(keepouts_of(node, layers, |p| p));
                // A rule area with a name can be spoken of by rules, whatever it forbids itself.
                if let (Some(_), Some(name)) = (node.child("keepout"), node.child("name").and_then(|n| n.text(1)).filter(|n| !n.is_empty())) {
                    board.areas.extend(zone_polys(node).into_iter().filter(|p| p.len() >= 3).map(|p| (name.to_string(), p)));
                }
            }
            h if h.starts_with("gr_") && layer_name(node) == Some("Edge.Cuts") => outline(node, &mut board.edges),
            "gr_line" if layer_name(node) == Some("Cmts.User") => outline(node, &mut notes),
            "gr_text" if layer_name(node) == Some("Cmts.User") => {
                if node.text(1).is_some_and(|t| t.starts_with("V-CUT")) {
                    vcut_labels.extend(node.child("at").and_then(|a| Some(Pt::new(a.f64(1)?, a.f64(2)?))));
                }
            }
            "gr_text" => {
                let text = silk_text(node, node.text(1).unwrap_or(""), 0.0, false, false).map(|t| SilkText { placed: placed(node), ..t });
                match (mark_of(node), text) {
                    (Some(m), Some(t)) => {
                        let mark = &mut board.marks[m];
                        for c in crate::silk::corners(&t.bounds(Pt::default(), 0.0)) {
                            mark.area.add(c);
                        }
                        mark.back = t.back;
                        mark.texts.push(t);
                    }
                    (_, t) => board.texts.extend(t),
                }
            }
            h if h.starts_with("gr_") => {
                let lines: Vec<SilkLine> = silk_lines(node).into_iter().map(|l| SilkLine { placed: placed(node), ..l }).collect();
                // A filled shape is ink all over; its outline alone would not show that.
                let filled = node.child("fill").and_then(|f| f.text(1)).is_some_and(|f| f == "yes" || f == "solid");
                let area = (filled && !lines.is_empty()).then(|| SilkArea { pts: lines.iter().map(|l| l.a).collect(), back: lines[0].back });
                match mark_of(node) {
                    Some(m) => {
                        let mark = &mut board.marks[m];
                        for l in &lines {
                            mark.area.add(l.a);
                            mark.area.add(l.b);
                            mark.back = l.back;
                        }
                        // A filled shape of a mark is kept as its area only: a code has hundreds.
                        match area {
                            Some(a) => mark.ink.push(a),
                            None => mark.lines.extend(lines),
                        }
                    }
                    None => {
                        board.ink.extend(area);
                        board.silk.extend(lines);
                    }
                }
            }
            _ => {}
        }
    }
    board.vcuts = crate::mill::vcuts(&notes, &vcut_labels);
    let copper = copper_mark(&board);
    board.hold_parts();
    Ok((board, Doc { root, part_nodes, copper, named_nets }))
}

fn xy(node: &Sx, name: &str) -> Option<Pt> {
    let c = node.child(name)?;
    Some(Pt::new(c.f64(1)?, c.f64(2)?))
}

fn num(node: &Sx, name: &str, default: f64) -> f64 {
    node.child(name).and_then(|c| c.f64(1)).unwrap_or(default)
}

fn layer_name(node: &Sx) -> Option<&str> {
    node.child("layer").and_then(|c| c.text(1))
}

/// Which silkscreen a thing is on: Some(false) the front, Some(true) the back.
fn silk_side(node: &Sx) -> Option<bool> {
    match layer_name(node) {
        Some("F.SilkS") | Some("F.Silkscreen") => Some(false),
        Some("B.SilkS") | Some("B.Silkscreen") => Some(true),
        _ => None,
    }
}

/// A drawing on a silkscreen layer as strokes; nothing for a drawing on another layer.
fn silk_lines(node: &Sx) -> Vec<SilkLine> {
    let Some(back) = silk_side(node) else { return Vec::new() };
    let mut segs = Vec::new();
    outline(node, &mut segs);
    let width = node.child("stroke").map(|s| num(s, "width", 0.12)).unwrap_or_else(|| num(node, "width", 0.12)).max(0.05);
    segs.into_iter().map(|(a, b)| SilkLine { a, b, width, back, placed: false }).collect()
}

/// Are the vias open in the solder mask, front and back? Newer files say which sides are covered
/// in the board setup; older ones say in the plot settings whether vias get an opening.
pub fn open_vias(root: &Sx) -> [bool; 2] {
    let Some(setup) = root.child("setup") else { return [false; 2] };
    if let Some(t) = setup.child("tenting") {
        // KiCad 9: `(tenting front back)`; KiCad 10: `(tenting (front yes) (back yes))`.
        let has = |side: &str| (1..t.items().len()).any(|i| t.text(i) == Some(side)) || t.child(side).and_then(|c| c.text(1)) == Some("yes");
        return [!has("front"), !has("back")];
    }
    let open = setup.child("pcbplotparams").and_then(|p| p.child("viasonmask")).and_then(|v| v.text(1)).is_some_and(|v| v == "yes" || v == "true");
    [open; 2]
}

/// A text on a silkscreen layer. `turn` is the rotation of the footprint it belongs to: the file
/// gives a footprint's text its angle on the board, we keep the angle on top of the part's.
/// A text as KiCad shows it: every `${NAME}` the footprint knows replaced with what it stands for
/// (the reference, the value, a field by its name, `${NET_NAME(1)}`, `${SHORT_NET_NAME(1)}` and
/// `${PIN_NAME(1)}` of a pad). A name that is not known stays as written, as it does in KiCad.
/// The text is what is drawn and measured; the file keeps what was written.
fn shown_text(raw: &str, known: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find("${") {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(j) = rest.find('}') else { break };
        match known(&rest[2..j]) {
            Some(v) => out.push_str(&v),
            None => out.push_str(&rest[..=j]),
        }
        rest = &rest[j + 1..];
    }
    out.push_str(rest);
    out
}

fn silk_text(node: &Sx, text: &str, turn: f64, reference: bool, in_part: bool) -> Option<SilkText> {
    let back = silk_side(node)?;
    let at = node.child("at")?;
    let font = node.child("effects").and_then(|e| e.child("font"));
    let size = font.and_then(|f| f.child("size"));
    let (height, width) = (size.and_then(|s| s.f64(1)).unwrap_or(1.0), size.and_then(|s| s.f64(2)).unwrap_or(1.0));
    let thickness = font.map(|f| num(f, "thickness", 0.15)).unwrap_or(0.15);
    let rot = norm_angle(at.f64(3).unwrap_or(0.0) - turn);
    // We keep the middle of the text. The file may hang it by an edge instead.
    let mut hang = Pt::default();
    if let Some(j) = node.child("effects").and_then(|e| e.child("justify")) {
        let has = |word: &str| (1..j.items().len()).any(|i| j.text(i) == Some(word));
        // A text of several lines hangs by its longest line.
        let longest = text.lines().map(|l| l.chars().count()).max().unwrap_or(0).max(1);
        let lines = text.trim_end().lines().count().max(1) as f64;
        let (hx, hy) = (longest as f64 * width * 0.43, (lines - 1.0) * height * 0.81 + height / 2.0);
        let flip = if has("mirror") { -1.0 } else { 1.0 };
        hang.x = flip * if has("left") { hx } else if has("right") { -hx } else { 0.0 };
        hang.y = if has("top") { hy } else if has("bottom") { -hy } else { 0.0 };
        // A text of a footprint is kept upright by KiCad unless it is unlocked: one that would stand
        // on its head (its angle on the board over 90 and up to 270 degrees) is drawn turned half
        // round about the point it hangs by, and so hangs to the other side of it. KiCad does not
        // change which edge the file names when the footprint is turned, so this is where a text
        // hung by an edge moves over when its part is turned round.
        let on_board = norm_angle(at.f64(3).unwrap_or(0.0)).rem_euclid(360.0);
        if in_part && !node.flag("unlocked") && on_board > 90.0 && on_board <= 270.0 {
            hang = Pt::new(-hang.x, -hang.y);
        }
    }
    // The lines meet at the edge the text hangs by.
    let align = if hang.x > 0.0 { -1 } else if hang.x < 0.0 { 1 } else { 0 };
    Some(SilkText {
        text: text.to_string(),
        pos: Pt::new(at.f64(1)?, at.f64(2)?) + crate::geom::rot(hang, rot),
        rot,
        height,
        width,
        thickness,
        back,
        hidden: node.flag("hide"),
        reference,
        placed: false,
        align,
    })
}

/// Outline graphics as line segments.
fn outline(node: &Sx, out: &mut Vec<(Pt, Pt)>) {
    let mut poly = |pts: &[Pt], close: bool| {
        for w in pts.windows(2) {
            out.push((w[0], w[1]));
        }
        if close && pts.len() > 2 {
            out.push((pts[pts.len() - 1], pts[0]));
        }
    };
    match node.head().trim_start_matches("gr_").trim_start_matches("fp_") {
        "line" => {
            if let (Some(a), Some(b)) = (xy(node, "start"), xy(node, "end")) {
                poly(&[a, b], false);
            }
        }
        "rect" => {
            if let (Some(a), Some(b)) = (xy(node, "start"), xy(node, "end")) {
                poly(&[a, Pt::new(b.x, a.y), b, Pt::new(a.x, b.y)], true);
            }
        }
        "arc" => {
            if let (Some(s), Some(m), Some(e)) = (xy(node, "start"), xy(node, "mid"), xy(node, "end")) {
                poly(&arc_points(s, m, e), false);
            } else if let (Some(c), Some(from), Some(deg)) = (xy(node, "start"), xy(node, "end"), node.child("angle").and_then(|a| a.f64(1))) {
                // KiCad 5 and before: "start" is the middle of the circle, "end" where the arc
                // starts, and the angle runs clockwise as the board is seen.
                let n = ((deg.abs() / 10.0).ceil() as usize).max(2);
                let r = from - c;
                let pts: Vec<Pt> = (0..=n)
                    .map(|i| {
                        let (s, k) = (deg * i as f64 / n as f64).to_radians().sin_cos();
                        Pt::new(c.x + r.x * k - r.y * s, c.y + r.x * s + r.y * k)
                    })
                    .collect();
                poly(&pts, false);
            }
        }
        // A cubic curve through its first and last point, the two between pull it.
        "curve" => {
            let p = node.child("pts").map(poly_points).unwrap_or_default();
            if let [a, b, c, d] = p[..] {
                let pts: Vec<Pt> = (0..=16)
                    .map(|i| {
                        let t = i as f64 / 16.0;
                        let u = 1.0 - t;
                        let (w0, w1, w2, w3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                        Pt::new(w0 * a.x + w1 * b.x + w2 * c.x + w3 * d.x, w0 * a.y + w1 * b.y + w2 * c.y + w3 * d.y)
                    })
                    .collect();
                poly(&pts, false);
            }
        }
        "circle" => {
            if let (Some(c), Some(e)) = (xy(node, "center"), xy(node, "end")) {
                let r = c.dist(e);
                let pts: Vec<Pt> = (0..48)
                    .map(|i| {
                        let a = i as f64 / 48.0 * std::f64::consts::TAU;
                        Pt::new(c.x + r * a.cos(), c.y + r * a.sin())
                    })
                    .collect();
                poly(&pts, true);
            }
        }
        "poly" => {
            if let Some(pts) = node.child("pts") {
                poly(&poly_points(pts), true);
            }
        }
        _ => {}
    }
}

/// The corners of a polygon's `pts`: its `xy` points, and its `arc`s (KiCad 7 on, rounded
/// outlines) as short straight pieces, in the order the file gives them.
fn poly_points(pts: &Sx) -> Vec<Pt> {
    let mut v: Vec<Pt> = Vec::new();
    for c in pts.items() {
        match c.head() {
            "xy" => {
                if let (Some(x), Some(y)) = (c.f64(1), c.f64(2)) {
                    v.push(Pt::new(x, y));
                }
            }
            "arc" => {
                let xy = |k: &str| c.child(k).and_then(|p| Some(Pt::new(p.f64(1)?, p.f64(2)?)));
                if let (Some(s), Some(m), Some(e)) = (xy("start"), xy("mid"), xy("end")) {
                    for q in arc_points(s, m, e) {
                        if v.last().is_none_or(|l| l.dist(q) > 1e-6) {
                            v.push(q);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    v
}

/// The copper one segment, arc or via of the file stands for in the model. An arc is kept as
/// short straight pieces.
fn copper_of_node(node: &Sx, layers: &[String]) -> (Vec<Track>, Option<Via>) {
    let layer_of = |name: &str| layers.iter().position(|l| l == name);
    let net = num(node, "net", 0.0) as usize;
    let locked = node.flag("locked");
    let width = num(node, "width", 0.2);
    match node.head() {
        "segment" => match (xy(node, "start"), xy(node, "end"), layer_name(node).and_then(layer_of)) {
            (Some(a), Some(b), Some(layer)) => (vec![Track { a, b, width, layer, net, locked }], None),
            _ => (Vec::new(), None),
        },
        "arc" => match (xy(node, "start"), xy(node, "mid"), xy(node, "end"), layer_name(node).and_then(layer_of)) {
            (Some(s), Some(m), Some(e), Some(layer)) => {
                let pts = arc_points(s, m, e);
                (pts.windows(2).map(|w| Track { a: w[0], b: w[1], width, layer, net, locked }).collect(), None)
            }
            _ => (Vec::new(), None),
        },
        "via" => {
            let Some(pos) = xy(node, "at") else { return (Vec::new(), None) };
            // A blind, buried or micro via names the two layers it joins.
            let ends = node.child("layers").and_then(|ls| Some((layer_of(ls.text(1)?)?, layer_of(ls.text(2)?)?)));
            let span = ends.filter(|_| node.flag("blind") || node.flag("micro")).map(|(a, b)| (a.min(b), a.max(b)));
            let mut via = Via { pos, dia: num(node, "size", 0.6), drill: num(node, "drill", 0.3), net, span, locked };
            if via.through(layers.len()) {
                via.span = None;
            }
            (Vec::new(), Some(via))
        }
        _ => (Vec::new(), None),
    }
}

/// A piece of copper as something to find again: tracks either way round, to a ten-thousandth.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Piece {
    Track(i64, i64, i64, i64, i64, usize, usize, bool),
    Via(i64, i64, i64, i64, usize, Option<(usize, usize)>, bool),
}

fn piece_of_track(t: &Track) -> Piece {
    let k = |v: f64| (v * 1e4).round() as i64;
    let (p, q) = ((k(t.a.x), k(t.a.y)), (k(t.b.x), k(t.b.y)));
    let (p, q) = if p <= q { (p, q) } else { (q, p) };
    Piece::Track(p.0, p.1, q.0, q.1, k(t.width), t.layer, t.net, t.locked)
}

fn piece_of_via(v: &Via) -> Piece {
    let k = |v: f64| (v * 1e4).round() as i64;
    Piece::Via(k(v.pos.x), k(v.pos.y), k(v.dia), k(v.drill), v.net, v.span, v.locked)
}

fn is_teardrop(zone: &Sx) -> bool {
    zone.child("attr").is_some_and(|a| a.child("teardrop").is_some())
}

/// Outlines of a zone, as the file gives them.
fn zone_polys(zone: &Sx) -> Vec<Vec<Pt>> {
    zone.children("polygon")
        .filter_map(|pg| pg.child("pts"))
        .map(|pts| pts.children("xy").filter_map(|p| Some(Pt::new(p.f64(1)?, p.f64(2)?))).collect())
        .collect()
}

/// The keep-out areas a zone stands for, with its outline passed through `frame`.
fn keepouts_of(zone: &Sx, layers: u32, frame: impl Fn(Pt) -> Pt) -> Vec<Keepout> {
    let Some(k) = zone.child("keepout") else { return Vec::new() };
    let not = |what: &str| k.child(what).and_then(|c| c.text(1)) == Some("not_allowed");
    let (no_tracks, no_vias, no_pour, no_parts) = (not("tracks"), not("vias"), not("copperpour"), not("footprints"));
    if layers == 0 || !(no_tracks || no_vias || no_pour || no_parts) {
        return Vec::new();
    }
    zone_polys(zone)
        .into_iter()
        .filter(|p| p.len() >= 3)
        .map(|p| Keepout { poly: p.into_iter().map(&frame).collect(), layers, no_tracks, no_vias, no_pour, no_parts })
        .collect()
}

fn layer_mask(node: &Sx, copper: &[String]) -> u32 {
    let all = (1u32 << copper.len()) - 1;
    let mut m = 0;
    if let Some(l) = node.child("layers") {
        for i in 1..l.items().len() {
            match l.text(i) {
                Some("*.Cu") => m |= all,
                Some("F&B.Cu") => m |= 1 | (1 << (copper.len() - 1)),
                Some(name) => {
                    if let Some(k) = copper.iter().position(|c| c == name) {
                        m |= 1 << k;
                    }
                }
                None => {}
            }
        }
    }
    m
}

/// A footprint from a library: a .kicad_mod file, or LIB:NAME looked up in KiCad's own library
/// folder (KICAD9_FOOTPRINT_DIR, or where KiCad installs it). The part stands at the origin.
pub fn footprint(spec: &str, copper: &[String]) -> Result<Part, String> {
    let path = if spec.ends_with(".kicad_mod") {
        std::path::PathBuf::from(spec)
    } else {
        let (lib, name) = spec.split_once(':').ok_or_else(|| format!("footprint '{spec}': a .kicad_mod file or LIB:NAME"))?;
        let mut dirs: Vec<std::path::PathBuf> = ["KICAD9_FOOTPRINT_DIR", "KICAD_FOOTPRINT_DIR"].iter().filter_map(|v| std::env::var(v).ok()).map(Into::into).collect();
        dirs.push("/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints".into());
        dirs.push("/usr/share/kicad/footprints".into());
        dirs.push("C:\\Program Files\\KiCad\\9.0\\share\\kicad\\footprints".into());
        dirs.iter()
            .map(|d| d.join(format!("{lib}.pretty")).join(format!("{name}.kicad_mod")))
            .find(|p| p.is_file())
            .ok_or_else(|| format!("footprint {spec} not found in KiCad's library folder (set KICAD9_FOOTPRINT_DIR, or give the .kicad_mod file)"))?
    };
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let sx = Sx::parse(&text)?;
    if !matches!(sx.head(), "footprint" | "module") {
        return Err(format!("{}: not a footprint", path.display()));
    }
    let mut part = parse_footprint(&sx, copper);
    part.pos = Pt::default();
    part.rot = 0.0;
    if part.footprint.is_empty() {
        part.footprint = spec.to_string();
    }
    Ok(part)
}

fn parse_footprint(fp: &Sx, copper: &[String]) -> Part {
    let at = fp.child("at");
    let pos = at.and_then(|a| Some(Pt::new(a.f64(1)?, a.f64(2)?))).unwrap_or_default();
    let prot = at.and_then(|a| a.f64(3)).unwrap_or(0.0);
    let back = layer_name(fp) == Some("B.Cu");
    let mut refdes = String::new();
    let mut value = String::new();
    let mut fields = Vec::new();
    for p in fp.children("property").filter(|p| !p.is_private()) {
        match p.prop_name() {
            Some("Reference") => refdes = p.prop_value().unwrap_or("").to_string(),
            Some("Value") => value = p.prop_value().unwrap_or("").to_string(),
            Some(name) => fields.push((name.to_string(), p.prop_value().unwrap_or("").to_string())),
            None => {}
        }
    }
    // The classes KiCad wrote for the footprint, and those its "Component Class" field names (one
    // or several, with commas): KiCad writes the first from the second when it updates a board from
    // its schematic, and a board updated by other means has the field alone.
    let mut classes: Vec<String> = fp.children("component_classes").flat_map(|c| c.children("class")).filter_map(|c| c.text(1)).map(String::from).collect();
    for (_, v) in fields.iter().filter(|f: &&(String, String)| f.0 == "Component Class") {
        for c in v.split(',').map(|c| c.trim()).filter(|c| !c.is_empty()) {
            if !classes.iter().any(|x| x == c) {
                classes.push(c.to_string());
            }
        }
    }
    let attrs: Vec<String> = fp.child("attr").map(|a| (1..a.items().len()).filter_map(|i| a.text(i)).map(String::from).collect()).unwrap_or_default();
    // Silkscreen: the footprint's drawing, its reference and any other text printed there.
    let mut silk: Vec<SilkLine> = Vec::new();
    let mut texts: Vec<SilkText> = Vec::new();
    // What a text may name in `${…}`: the footprint's own name parts, its fields, and what each
    // pad is joined to. Nets are numbered with their names beside them by the time this is read.
    let (lib, name) = fp.text(1).unwrap_or("").rsplit_once(':').unwrap_or(("", fp.text(1).unwrap_or("")));
    let of_pad = |pad: &str, what: &str| -> Option<String> {
        let p = fp.children("pad").find(|p| p.text(1) == Some(pad))?;
        Some(match what {
            "PIN_NAME" => p.child("pinfunction").and_then(|t| t.text(1)).unwrap_or("").to_string(),
            _ => {
                let net = p.child("net").and_then(|n| n.text(2).or(n.text(1))).unwrap_or("");
                if what == "SHORT_NET_NAME" { net.rsplit('/').next().unwrap_or("").to_string() } else { net.to_string() }
            }
        })
    };
    let known = |var: &str| -> Option<String> {
        if let Some((what, pad)) = var.strip_suffix(')').and_then(|v| v.split_once('(')) {
            return matches!(what, "NET_NAME" | "SHORT_NET_NAME" | "PIN_NAME").then(|| of_pad(pad.trim(), what)).flatten();
        }
        match var {
            "REFERENCE" => Some(refdes.clone()),
            "VALUE" => Some(value.clone()),
            "FOOTPRINT_NAME" => Some(name.to_string()),
            "FOOTPRINT_LIBRARY" => Some(lib.to_string()),
            _ => fields.iter().find(|f| f.0 == var).or_else(|| fields.iter().find(|f| f.0.eq_ignore_ascii_case(var))).map(|f| f.1.clone()),
        }
    };
    for c in fp.items() {
        match c.head() {
            "property" => {
                let reference = c.text(1) == Some("Reference");
                texts.extend(silk_text(c, &shown_text(c.text(2).unwrap_or(""), &known), prot, reference, true));
            }
            "fp_text" => {
                let reference = c.text(1) == Some("reference");
                let shown = shown_text(c.text(2).unwrap_or(""), &known);
                texts.extend(silk_text(c, &shown, prot, reference || c.text(2) == Some("${REFERENCE}"), true));
            }
            h if h.starts_with("fp_") => silk.extend(silk_lines(c)),
            _ => {}
        }
    }
    for t in fp.children("fp_text") {
        match t.text(1) {
            Some("reference") if refdes.is_empty() => refdes = t.text(2).unwrap_or("").to_string(),
            Some("value") if value.is_empty() => value = t.text(2).unwrap_or("").to_string(),
            _ => {}
        }
    }

    let mut pads = Vec::new();
    // Copper drawn onto pads of custom shape, added after the pads themselves.
    let mut drawn: Vec<Pad> = Vec::new();
    for p in fp.children("pad") {
        let kind = match p.text(2) {
            Some("thru_hole") => PadKind::Thru,
            Some("np_thru_hole") => PadKind::NpThru,
            _ => PadKind::Smd,
        };
        let layers = layer_mask(p, copper);
        if layers == 0 && kind == PadKind::Smd {
            continue; // paste or mask aperture only
        }
        let pat = p.child("at");
        let ppos = pat.and_then(|a| Some(Pt::new(a.f64(1)?, a.f64(2)?))).unwrap_or_default();
        // The file holds the pad's rotation on the board, footprint rotation included.
        let pad_rot = pat.and_then(|a| a.f64(3)).unwrap_or(0.0) - prot;
        let size = p.child("size");
        let sx = size.and_then(|s| s.f64(1)).unwrap_or(1.0);
        let sy = size.and_then(|s| s.f64(2)).unwrap_or(sx);
        let (hx, hy) = (sx / 2.0, sy / 2.0);
        let r = match p.text(3) {
            Some("circle") => hx.min(hy),
            Some("oval") => hx.min(hy),
            Some("roundrect") => num(p, "roundrect_rratio", 0.25) * sx.min(sy),
            _ => 0.0,
        };
        // `(drill 0.9)` or `(drill oval 1.3 2.3)`: a slot's sizes across and along the pad's own x
        // and y. The ring round it is the narrowest copper left on either side.
        let sizes: Vec<f64> = p.child("drill").map(|d| (1..d.items().len()).filter_map(|i| d.f64(i)).collect()).unwrap_or_default();
        let drill = sizes.iter().cloned().fold(0.0, f64::max);
        let ring = match sizes[..] {
            [] => 0.0,
            [d] => hx.min(hy) - d / 2.0,
            [dx, dy, ..] => (hx - dx / 2.0).min(hy - dy / 2.0),
        }
        .max(0.0);
        // A pad of custom shape is its anchor and what is drawn onto it (a solder jumper's rounded
        // halves): the drawn copper is kept as a piece of the pad's net, as large as the box of
        // what is drawn, so that no track or part is laid across it.
        if p.text(3) == Some("custom") {
            let mut bx = Aabb::empty();
            for g in p.child("primitives").map(|c| c.items()).unwrap_or(&[]) {
                if !g.head().starts_with("gr_") {
                    continue;
                }
                let mut segs = Vec::new();
                outline(g, &mut segs);
                let half = num(g, "width", 0.0).max(g.child("stroke").map(|st| num(st, "width", 0.0)).unwrap_or(0.0)) / 2.0;
                for (a, b) in segs {
                    for q in [a, b] {
                        bx.add(Pt::new(q.x - half, q.y - half));
                        bx.add(Pt::new(q.x + half, q.y + half));
                    }
                }
            }
            if !bx.is_empty() && layers != 0 {
                drawn.push(Pad {
                    name: String::new(),
                    net: num(p, "net", 0.0) as usize,
                    pos: ppos + crate::geom::rot(bx.center(), pad_rot),
                    rot: norm_angle(pad_rot),
                    hx: (bx.w() / 2.0).max(0.01),
                    hy: (bx.h() / 2.0).max(0.01),
                    r: 0.0,
                    kind: PadKind::Smd,
                    layers,
                    drill: 0.0,
                    ring: 0.0,
                    power: false,
                    func: String::new(),
                    pin_type: String::new(),
                });
            }
        }
        pads.push(Pad {
            name: p.text(1).unwrap_or("").to_string(),
            net: num(p, "net", 0.0) as usize,
            pos: ppos,
            rot: norm_angle(pad_rot),
            hx,
            hy,
            r: r.min(hx).min(hy),
            kind,
            layers,
            drill,
            ring,
            power: p.child("pintype").and_then(|t| t.text(1)).is_some_and(|t| t.starts_with("power")),
            func: p.child("pinfunction").and_then(|t| t.text(1)).unwrap_or("").to_string(),
            pin_type: p.child("pintype").and_then(|t| t.text(1)).unwrap_or("").to_string(),
        });
    }

    // Copper drawn into the footprint (a shield land, an antenna, a ring around a microphone
    // port) is copper like a pad. It takes the net of a pad it lies on, otherwise it has none.
    let real = pads.len();
    for g in fp.items() {
        if !matches!(g.head(), "fp_rect" | "fp_poly" | "fp_line" | "fp_circle" | "fp_arc") {
            continue;
        }
        let mut layers = layer_mask(g, copper);
        if let Some(k) = layer_name(g).and_then(|n| copper.iter().position(|c| c == n)) {
            layers |= 1 << k;
        }
        if layers == 0 {
            continue;
        }
        let mut segs = Vec::new();
        outline(g, &mut segs);
        let mut b = Aabb::empty();
        for (p, q) in segs {
            b.add(p);
            b.add(q);
        }
        if b.is_empty() {
            continue;
        }
        // Up to KiCad 6 the width stands in the shape itself, without a stroke around it.
        let b = b.grow(g.child("stroke").map_or_else(|| num(g, "width", 0.0), |st| num(st, "width", 0.0)) / 2.0);
        let net = pads[..real]
            .iter()
            .find(|p| p.net != NO_NET && p.layers & layers != 0 && RBox { c: p.pos, hx: p.hx, hy: p.hy, r: p.r, rot: p.rot }.aabb().overlap(&b) > 0.0)
            .map(|p| p.net)
            .unwrap_or(NO_NET);
        pads.push(Pad {
            name: String::new(),
            net,
            pos: b.center(),
            rot: 0.0,
            hx: (b.w() / 2.0).max(0.01),
            hy: (b.h() / 2.0).max(0.01),
            r: 0.0,
            kind: PadKind::Smd,
            layers,
            drill: 0.0,
            ring: 0.0,
            power: false,
            func: String::new(),
            pin_type: String::new(),
        });
    }

    pads.append(&mut drawn);

    // Zones inside the footprint are stored in board coordinates: here they are kept in the
    // part's own frame, so that they follow it.
    let local = |p: Pt| unrot(p - pos, prot);
    let mut keepouts = Vec::new();
    let mut zone_outlines = Vec::new();
    for z in fp.children("zone") {
        let mut layers = layer_mask(z, copper);
        if let Some(k) = layer_name(z).and_then(|n| copper.iter().position(|c| c == n)) {
            layers |= 1 << k;
        }
        keepouts.extend(keepouts_of(z, layers, local));
        zone_outlines.push(zone_polys(z).into_iter().map(|poly| poly.into_iter().map(local).collect()).collect());
    }

    // What the part occupies: its courtyard, or the outline on the fabrication layer when the
    // footprint has no usable courtyard. The pads are always inside it, whatever the footprint
    // draws: a part must never be placed onto another part's pads.
    let extent = |layers: [&str; 2]| {
        let mut b = Aabb::empty();
        for g in fp.items() {
            if !g.head().starts_with("fp_") || g.head() == "fp_text" || !layers.contains(&layer_name(g).unwrap_or("")) {
                continue;
            }
            let mut segs = Vec::new();
            outline(g, &mut segs);
            for (p, q) in segs {
                b.add(p);
                b.add(q);
            }
        }
        b
    };
    let mut body = extent(["F.CrtYd", "B.CrtYd"]);
    let mut margin = 0.0;
    let drawn = !(body.is_empty() || body.area() < 0.01);
    // A frame, inside which other parts may stand: a courtyard drawn as a ring (a rectangle
    // within its outline), or, with no courtyard at all, pads of one net round an empty middle.
    let hollow = if drawn {
        let mut segs = Vec::new();
        for g in fp.items().iter().filter(|g| g.head().starts_with("fp_") && g.head() != "fp_text" && ["F.CrtYd", "B.CrtYd"].contains(&layer_name(g).unwrap_or(""))) {
            outline(g, &mut segs);
        }
        ring_hollow(&segs)
    } else {
        pad_hollow(&pads).map(|h| h.grow(-0.25))
    };
    if body.is_empty() || body.area() < 0.01 {
        body = extent(["F.Fab", "B.Fab"]);
        margin = 0.25;
        if body.area() < 0.01 {
            body = Aabb::empty();
        }
    }
    for p in &pads {
        let a = RBox { c: p.pos, hx: p.hx, hy: p.hy, r: p.r, rot: p.rot }.aabb();
        body.add(a.lo);
        body.add(a.hi);
    }
    if body.is_empty() {
        body.add(Pt::new(0.0, 0.0));
        margin = 0.25;
    }
    let body = body.grow(margin);
    // What stands there: the pads and the body as drawn, within the courtyard. A footprint that
    // draws no body has its courtyard less the usual room round a part.
    let mut core = extent(["F.Fab", "B.Fab"]);
    if core.is_empty() || core.area() < 0.01 {
        core = if pads.is_empty() { body.grow(-0.25) } else { Aabb::empty() };
    }
    for p in &pads {
        let a = RBox { c: p.pos, hx: p.hx, hy: p.hy, r: p.r, rot: p.rot }.aabb();
        core.add(a.lo);
        core.add(a.hi);
    }
    let core = Aabb { lo: Pt::new(core.lo.x.max(body.lo.x), core.lo.y.max(body.lo.y)), hi: Pt::new(core.hi.x.min(body.hi.x), core.hi.y.min(body.hi.y)) };
    let core = if core.is_empty() { body } else { core };

    Part {
        silk,
        texts,
        refdes,
        value,
        footprint: fp.text(1).unwrap_or("").to_string(),
        sheet: fp.child("sheetname").and_then(|c| c.text(1)).unwrap_or("").to_string(),
        fields,
        attrs,
        variants: crate::variant::of_node(fp),
        classes,
        keepouts,
        zone_polys: zone_outlines,
        model: fp.children("model").find(|m| !m.flag("hide")).and_then(|m| {
            let xyz = |name: &str, d: f64| {
                let v = m.child(name).and_then(|c| c.child("xyz"));
                [0, 1, 2].map(|i| v.and_then(|v| v.f64(i + 1)).unwrap_or(d))
            };
            Some(Model3d { path: m.text(1)?.to_string(), offset: xyz("offset", 0.0), scale: xyz("scale", 1.0), rotate: xyz("rotate", 0.0) })
        }),
        pos,
        rot: prot,
        back,
        locked: fp.flag("locked"),
        pads,
        body,
        core,
        hollow,
    }
}

/// The inner rectangle of a courtyard drawn as a ring: the lines in loops (pieces that share
/// their ends), the largest loop that is a rectangle along the axes and lies within the outline
/// of the whole.
fn ring_hollow(segs: &[(Pt, Pt)]) -> Option<Aabb> {
    let key = |p: Pt| ((p.x * 1e3).round() as i64, (p.y * 1e3).round() as i64);
    let mut group: Vec<usize> = (0..segs.len()).collect();
    let mut at: HashMap<(i64, i64), usize> = HashMap::new();
    fn root(g: &mut [usize], mut i: usize) -> usize {
        while g[i] != i {
            g[i] = g[g[i]];
            i = g[i];
        }
        i
    }
    for (i, s) in segs.iter().enumerate() {
        for p in [s.0, s.1] {
            match at.get(&key(p)) {
                Some(&j) => {
                    let (a, b) = (root(&mut group, i), root(&mut group, j));
                    group[a] = b;
                }
                None => {
                    at.insert(key(p), i);
                }
            }
        }
    }
    let mut loops: HashMap<usize, (Aabb, f64, bool)> = HashMap::new();
    for i in 0..segs.len() {
        let r = root(&mut group, i);
        let e = loops.entry(r).or_insert((Aabb::empty(), 0.0, true));
        e.0.add(segs[i].0);
        e.0.add(segs[i].1);
        e.1 += segs[i].0.dist(segs[i].1);
        e.2 &= (segs[i].0.x - segs[i].1.x).abs() < 1e-6 || (segs[i].0.y - segs[i].1.y).abs() < 1e-6;
    }
    if loops.len() < 2 {
        return None;
    }
    let mut whole = Aabb::empty();
    for l in loops.values() {
        whole.add(l.0.lo);
        whole.add(l.0.hi);
    }
    loops
        .values()
        .filter(|(b, len, straight)| *straight && (len - 2.0 * (b.w() + b.h())).abs() < 1e-3 && b.w() >= 1.0 && b.h() >= 1.0)
        .filter(|(b, ..)| b.lo.x > whole.lo.x + 0.05 && b.lo.y > whole.lo.y + 0.05 && b.hi.x < whole.hi.x - 0.05 && b.hi.y < whole.hi.y - 0.05)
        .map(|l| l.0)
        .max_by(|a, b| a.area().total_cmp(&b.area()))
}

/// The empty middle of a footprint whose pads, all of one net, stand round it (the walls of a
/// shield): the largest box about the middle of the pads that none of them reaches into, when it
/// is a good part of what the pads span.
fn pad_hollow(pads: &[Pad]) -> Option<Aabb> {
    let copper: Vec<&Pad> = pads.iter().filter(|p| p.kind != PadKind::NpThru).collect();
    if copper.len() < 2 || copper[0].net == NO_NET || copper.iter().any(|p| p.net != copper[0].net) {
        return None;
    }
    let boxes: Vec<Aabb> = copper.iter().map(|p| RBox { c: p.pos, hx: p.hx, hy: p.hy, r: p.r, rot: p.rot }.aabb()).collect();
    let mut span = Aabb::empty();
    for a in &boxes {
        span.add(a.lo);
        span.add(a.hi);
    }
    let c = span.center();
    let mut inner = span;
    for a in &boxes {
        if inner.overlap(a) <= 0.0 {
            continue;
        }
        // The box gives way on the side that costs it least, its middle staying in it.
        let mut ways: Vec<Aabb> = Vec::new();
        if a.hi.x <= c.x {
            ways.push(Aabb { lo: Pt::new(a.hi.x, inner.lo.y), hi: inner.hi });
        }
        if a.lo.x >= c.x {
            ways.push(Aabb { lo: inner.lo, hi: Pt::new(a.lo.x, inner.hi.y) });
        }
        if a.hi.y <= c.y {
            ways.push(Aabb { lo: Pt::new(inner.lo.x, a.hi.y), hi: inner.hi });
        }
        if a.lo.y >= c.y {
            ways.push(Aabb { lo: inner.lo, hi: Pt::new(inner.hi.x, a.lo.y) });
        }
        inner = ways.into_iter().max_by(|x, y| x.area().total_cmp(&y.area()))?;
    }
    (inner.w() >= 2.0 && inner.h() >= 2.0 && inner.area() >= 0.4 * span.area()).then_some(inner)
}

/// The rule of the courtyards the environment asks for (a trial, PCB-408): `PCBCRAFT_YARDS=shared`
/// or `apart`, whatever the project says. None: as the project says.
pub fn yards_from_env() -> Option<bool> {
    match std::env::var("PCBCRAFT_YARDS").ok()?.as_str() {
        "shared" => Some(true),
        "apart" => Some(false),
        _ => None,
    }
}

/// The project's text with KiCad's courtyard overlaps ignored (`shared`) or errors again: the
/// rule of the courtyards kept with the board. None when the text is no project.
pub fn project_with_yards(project: &str, shared: bool) -> Option<String> {
    let mut j = Json::parse(project).ok().filter(|j| matches!(j, Json::Obj(_)))?;
    let of = |j: &Json, k: &str| j.get(k).cloned().filter(|v| matches!(v, Json::Obj(_))).unwrap_or_else(|| Json::obj(vec![]));
    let mut board = of(&j, "board");
    let mut settings = of(&board, "design_settings");
    let mut severities = of(&settings, "rule_severities");
    severities.set("courtyards_overlap", if shared { "ignore" } else { "error" }.into());
    settings.set("rule_severities", severities);
    board.set("design_settings", settings);
    j.set("board", board);
    Some(j.write())
}

/// Design rules from a KiCad project file: board minimums, net classes and which net is in which class.
pub fn rules_from_project(j: &Json, board: &mut Board) {
    let m = |k: &str| j.path(&["board", "design_settings", "rules", k]).and_then(|v| v.as_f64());
    let (min_cl, min_w) = (m("min_clearance").unwrap_or(0.0), m("min_track_width").unwrap_or(0.0));
    let (min_via, min_drill) = (m("min_via_diameter").unwrap_or(0.0), m("min_through_hole_diameter").unwrap_or(0.0));
    let r = &mut board.rules;
    if let Some(v) = m("min_copper_edge_clearance") {
        r.edge_clearance = v;
    }
    // A project that ignores KiCad's courtyard overlaps has its courtyards shared (PCB-408).
    r.shared_yards = yards_from_env().unwrap_or(j.path(&["board", "design_settings", "rule_severities", "courtyards_overlap"]).and_then(|v| v.as_str()) == Some("ignore"));
    if let Some(v) = m("min_hole_clearance") {
        r.hole_clearance = v;
    }
    if let Some(v) = m("min_hole_to_hole") {
        r.hole_to_hole = v;
    }
    if let Some(v) = m("min_text_height") {
        r.text_height = v;
    }
    r.min_via = min_via;
    r.min_drill = min_drill;
    r.min_track = min_w;
    r.min_ring = m("min_via_annular_width").unwrap_or(0.0);
    let defaults = NetClass {
        name: "Default".into(),
        clearance: r.clearance,
        track_width: r.track_width,
        via_dia: r.via_dia,
        via_drill: r.via_drill,
    };
    let mut classes: Vec<NetClass> = Vec::new();
    let mut members: Vec<(String, String)> = Vec::new(); // (pattern, class)
    let list = j.path(&["net_settings", "classes"]).map(|c| c.as_arr()).unwrap_or(&[]);
    let read = |c: &Json, name: &str, from: &NetClass| {
        let g = |k: &str, d: f64, min: f64| c.get(k).and_then(|v| v.as_f64()).filter(|v| *v > 0.0).unwrap_or(d).max(min);
        NetClass {
            name: name.to_string(),
            clearance: g("clearance", from.clearance, min_cl),
            track_width: g("track_width", from.track_width, min_w),
            via_dia: g("via_diameter", from.via_dia, min_via),
            via_drill: g("via_drill", from.via_drill, min_drill),
        }
    };
    // What a class leaves open it takes from the Default class, so that one is read first.
    let is_default = |c: &&Json| c.get("name").and_then(|n| n.as_str()).unwrap_or("Default") == "Default";
    let mut default = match list.iter().find(is_default) {
        Some(c) => read(c, "Default", &defaults),
        None => defaults.clone(),
    };
    for c in list {
        let name = c.get("name").and_then(|n| n.as_str()).unwrap_or("Default").to_string();
        let nc = read(c, &name, &default.clone());
        // KiCad 6 lists the nets inside the class.
        for n in c.get("nets").map(|n| n.as_arr()).unwrap_or(&[]) {
            if let Some(n) = n.as_str() {
                members.push((n.to_string(), name.clone()));
            }
        }
        if name == "Default" {
            default = nc;
        } else {
            classes.push(nc);
        }
    }
    board.rules.clearance = default.clearance;
    board.rules.track_width = default.track_width;
    board.rules.via_dia = default.via_dia;
    board.rules.via_drill = default.via_drill;
    if let Some(Json::Obj(v)) = j.path(&["net_settings", "netclass_assignments"]) {
        for (net, class) in v {
            let c = class.as_str().or_else(|| class.as_arr().first().and_then(|c| c.as_str()));
            if let Some(c) = c {
                members.push((net.clone(), c.to_string()));
            }
        }
    }
    for p in j.path(&["net_settings", "netclass_patterns"]).map(|p| p.as_arr()).unwrap_or(&[]) {
        if let (Some(pat), Some(c)) = (p.get("pattern").and_then(|v| v.as_str()), p.get("netclass").and_then(|v| v.as_str())) {
            members.push((pat.to_string(), c.to_string()));
        }
    }
    board.net_class = vec![0; board.nets.len()];
    for (pat, class) in &members {
        let Some(k) = classes.iter().position(|c| &c.name == class) else { continue };
        for (i, name) in board.nets.iter().enumerate() {
            if i != NO_NET && class_match(pat, name) {
                board.net_class[i] = k + 1;
            }
        }
    }
    board.classes = classes;
    // Wishes handed along with the project settings, for a run that has no files to read.
    for w in j.get("pcbcraft_apart").map(|w| w.as_arr()).unwrap_or(&[]) {
        if let (Some(a), Some(b), Some(by)) = (w.as_arr().first().and_then(|x| x.as_str()), w.as_arr().get(1).and_then(|x| x.as_str()), w.as_arr().get(2).and_then(|x| x.as_f64())) {
            board.apart.push((a.to_string(), b.to_string(), by));
        }
    }
    for w in j.get("pcbcraft_among").map(|w| w.as_arr()).unwrap_or(&[]) {
        if let (Some(c), Some(v)) = (w.as_arr().first().and_then(|x| x.as_str()), w.as_arr().get(1).and_then(|x| x.as_f64())) {
            board.among.push((c.to_string(), v));
        }
    }
    for w in j.get("pcbcraft_part_apart").map(|w| w.as_arr()).unwrap_or(&[]) {
        if let (Some(a), Some(b), Some(by)) = (w.as_arr().first().and_then(|x| x.as_str()), w.as_arr().get(1).and_then(|x| x.as_str()), w.as_arr().get(2).and_then(|x| x.as_f64())) {
            board.part_apart.push((a.to_string(), b.to_string(), by));
        }
    }
}

/// Does a net class pattern take this net? KiCad reads a pattern both ways, as a wildcard and as
/// a regular expression over the whole name, and so is it read here.
pub fn class_match(pattern: &str, name: &str) -> bool {
    glob(pattern, name) || regex_full(pattern, name)
}

/// The part of regular expressions net class patterns are written in: plain characters, `.`,
/// a backslash before a character meant as itself, and `*`, `+` or `?` after any of them.
/// Anything else (groups, sets, alternatives) matches nothing here.
fn regex_full(pattern: &str, text: &str) -> bool {
    // (the character, or None for any; may be absent; may repeat)
    let mut atoms: Vec<(Option<char>, bool, bool)> = Vec::new();
    let mut it = pattern.chars().peekable();
    while let Some(c) = it.next() {
        let atom = match c {
            '\\' => match it.next() {
                Some(e) if !e.is_ascii_alphanumeric() => Some(e),
                _ => return false,
            },
            '.' => None,
            '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | '^' | '$' => return false,
            c => Some(c),
        };
        let (absent, repeat) = match it.peek() {
            Some('*') => (true, true),
            Some('+') => (false, true),
            Some('?') => (true, false),
            _ => (false, false),
        };
        if absent || repeat {
            it.next();
        }
        atoms.push((atom, absent, repeat));
    }
    fn go(atoms: &[(Option<char>, bool, bool)], t: &[char]) -> bool {
        let Some((&(atom, absent, repeat), rest)) = atoms.split_first() else { return t.is_empty() };
        if absent && go(rest, t) {
            return true;
        }
        let mut k = 0;
        while k < t.len() && atom.is_none_or(|a| a == t[k]) {
            k += 1;
            if go(rest, &t[k..]) {
                return true;
            }
            if !repeat {
                break;
            }
        }
        false
    }
    go(&atoms, &text.chars().collect::<Vec<_>>())
}

/// Wildcard match: `*` is any run of characters, `?` any one character.
pub fn glob(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, usize::MAX, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = pi;
            mark = ti;
            pi += 1;
        } else if star != usize::MAX {
            pi = star + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// The last file version whose arcs are written by their middle and angle.
const LAST_OLD_ARC: f64 = 20210925.0;

#[derive(Clone, Debug, Default)]
pub struct SaveOptions {
    /// Replace the outline with this one (used when PCBCraft chose the board size).
    pub outline: Option<crate::outline::Outline>,
}

/// Write the board back: part positions, tracks and vias from the model, everything else from the
/// loaded file. A zone's fill is dropped where the copper near it has changed, because it no longer
/// matches it (fill again); a zone away from every change keeps it.
pub fn save(board: &Board, doc: &Doc, path: &Path, opts: &SaveOptions) -> Result<(), String> {
    crate::changes::not_open(path)?;
    std::fs::write(path, to_string(board, doc, opts)).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn to_string(board: &Board, doc: &Doc, opts: &SaveOptions) -> String {
    let mut root = doc.root.clone();
    let items = root.items_mut().expect("board file is a list");
    let fills_hold = opts.outline.is_none() && copper_mark(board) == doc.copper;
    // A zone away from all that changed keeps its fill (GitHub #21): what moved or was laid
    // elsewhere does not change it.
    let changed = if fills_hold || opts.outline.is_some() { Vec::new() } else { changed_boxes(board, doc) };
    let zone_holds = |n: &Sx| fills_hold || (opts.outline.is_none() && fill_holds(&changed, &zone_node_box(n)));

    // The footprints as they stand in the tree now: a command that took a drawing out of the top
    // of the tree, or put one in, may have left the places it knows behind (a `locked` meant for a
    // part then went into a line or a zone, and KiCad could not read the file).
    let found = doc.footprints();
    let nodes = if found.len() == board.parts.len() { &found } else { &doc.part_nodes };
    for (part, &ni) in board.parts.iter().zip(nodes) {
        let node = &mut items[ni];
        if !matches!(node.head(), "footprint" | "module") {
            continue;
        }
        let old_rot = node.child("at").and_then(|a| a.f64(3)).unwrap_or(0.0);
        let d = part.rot - old_rot;
        if let Some(at) = node.child_mut("at") {
            *at = at_node(part.pos, part.rot);
        }
        // Zones inside the footprint are written in board coordinates: they go where the part went.
        for (zi, c) in node.items_mut().unwrap().iter_mut().filter(|c| c.head() == "zone").enumerate() {
            if let (Some(polys), Some(list)) = (part.zone_polys.get(zi), c.items_mut()) {
                for (k, pg) in list.iter_mut().filter(|x| x.head() == "polygon").enumerate() {
                    if let Some(poly) = polys.get(k) {
                        let pts: Vec<Sx> = poly.iter().map(|p| part.to_abs(*p)).map(|p| Sx::list("xy", vec![Sx::num(p.x), Sx::num(p.y)])).collect();
                        *pg = Sx::list("polygon", vec![Sx::list("pts", pts)]);
                    }
                }
                if !fills_hold {
                    list.retain(|x| !matches!(x.head(), "filled_polygon" | "fill_segments"));
                }
            }
        }
        if part.locked != node.flag("locked") {
            let v = node.items_mut().unwrap();
            v.retain(|c| !(c.head() == "locked" || matches!(c, Sx::Atom(a) if a == "locked")));
            if part.locked {
                v.insert(2.min(v.len()), Sx::list("locked", vec![Sx::atom("yes")]));
            }
        }
        if d.abs() > 1e-9 {
            // Pads and texts carry their rotation on the board, so they turn with the part.
            for c in node.items_mut().unwrap().iter_mut() {
                if !matches!(c.head(), "pad" | "property" | "fp_text") {
                    continue;
                }
                if let Some(at) = c.child_mut("at") {
                    let (x, y, a) = (at.f64(1).unwrap_or(0.0), at.f64(2).unwrap_or(0.0), at.f64(3).unwrap_or(0.0));
                    *at = at_node(Pt::new(x, y), norm_angle(a + d));
                }
            }
        }
    }

    // Copper the model still has stays in the file as it was read, node for node: an arc stays an
    // arc and keeps its uuid. A node with any piece gone goes; what the model has new is appended.
    let mut left: std::collections::HashMap<Piece, usize> = std::collections::HashMap::new();
    for p in board.tracks.iter().map(piece_of_track).chain(board.vias.iter().map(piece_of_via)) {
        *left.entry(p).or_default() += 1;
    }
    let mut touched: std::collections::HashSet<usize> = std::collections::HashSet::new();
    items.retain(|n| {
        if !matches!(n.head(), "segment" | "via" | "arc") {
            return true;
        }
        let (tracks, via) = copper_of_node(n, &board.layers);
        let pieces: Vec<Piece> = tracks.iter().map(piece_of_track).chain(via.iter().map(piece_of_via)).collect();
        let mut need: std::collections::HashMap<Piece, usize> = std::collections::HashMap::new();
        for p in &pieces {
            *need.entry(*p).or_default() += 1;
        }
        let stays = !pieces.is_empty() && need.iter().all(|(p, c)| left.get(p).copied().unwrap_or(0) >= *c);
        if stays {
            for (p, c) in need {
                *left.get_mut(&p).unwrap() -= c;
            }
        } else {
            touched.insert(num(n, "net", 0.0) as usize);
        }
        stays
    });
    let mut new_tracks = Vec::new();
    for t in &board.tracks {
        if let Some(c) = left.get_mut(&piece_of_track(t)).filter(|c| **c > 0) {
            *c -= 1;
            touched.insert(t.net);
            new_tracks.push(t);
        }
    }
    let mut new_vias = Vec::new();
    for v in &board.vias {
        if let Some(c) = left.get_mut(&piece_of_via(v)).filter(|c| **c > 0) {
            *c -= 1;
            touched.insert(v.net);
            new_vias.push(v);
        }
    }
    // A teardrop goes with the copper of its net: it stays where that copper is as it was.
    items.retain(|n| !(n.head() == "zone" && is_teardrop(n) && touched.contains(&(num(n, "net", 0.0) as usize))));
    for n in items.iter_mut() {
        if n.head() == "zone" && !zone_holds(n) {
            n.items_mut().unwrap().retain(|c| !matches!(c.head(), "filled_polygon" | "fill_segments"));
        }
    }
    if let Some(o) = opts.outline {
        let b = o.bb;
        // KiCad 5 and before give an arc by its middle, its start and its angle, and KiCad reads a
        // file by the version it names: the other way it does not open at all.
        let old_arcs = items.iter().find(|n| n.head() == "version").and_then(|n| n.f64(1)).is_some_and(|v| v <= LAST_OLD_ARC);
        // Planes drawn over the whole board follow it to its new size.
        for z in items.iter_mut().filter(|n| n.head() == "zone" && n.child("name").and_then(|x| x.text(1)).is_some_and(|x| x.starts_with(crate::planes::PLANE_NAME))) {
            let xy = |x: f64, y: f64| Sx::list("xy", vec![Sx::num(x), Sx::num(y)]);
            let ring = Sx::list("polygon", vec![Sx::list("pts", vec![xy(b.lo.x, b.lo.y), xy(b.hi.x, b.lo.y), xy(b.hi.x, b.hi.y), xy(b.lo.x, b.hi.y)])]);
            if let Some(list) = z.items_mut() {
                list.retain(|c| c.head() != "polygon");
                list.push(ring);
            }
        }
        items.retain(|n| !(n.head().starts_with("gr_") && layer_name(n) == Some("Edge.Cuts")));
        let at = |k: &str, p: Pt| Sx::list(k, vec![Sx::num(p.x), Sx::num(p.y)]);
        let mut push = |head: &str, mut what: Vec<Sx>| {
            what.push(Sx::list("stroke", vec![Sx::list("width", vec![Sx::num(0.05)]), Sx::list("type", vec![Sx::atom("solid")])]));
            if head == "gr_rect" {
                what.push(Sx::list("fill", vec![Sx::atom("no")]));
            }
            what.push(Sx::list("layer", vec![Sx::str("Edge.Cuts")]));
            items.push(Sx::list(head, what));
        };
        if o.corner > 0.0 {
            for (s, e) in o.sides().into_iter().filter(|(s, e)| s.dist(*e) > 1e-6) {
                push("gr_line", vec![at("start", s), at("end", e)]);
            }
            for (i, (s, m, e)) in o.arcs().into_iter().enumerate() {
                if old_arcs {
                    push("gr_arc", vec![at("start", o.centres()[i]), at("end", s), Sx::list("angle", vec![Sx::num(90.0)])]);
                } else {
                    push("gr_arc", vec![at("start", s), at("mid", m), at("end", e)]);
                }
            }
        } else {
            push("gr_rect", vec![at("start", b.lo), at("end", b.hi)]);
        }
    }

    let mut rng = Rng::new(0x5043_4243 ^ (board.tracks.len() as u64) << 20 ^ board.vias.len() as u64);
    // Fresh uuids must not repeat ones the file keeps.
    let mut taken: std::collections::HashSet<String> = items.iter().filter_map(|n| n.child("uuid").and_then(|u| u.text(1)).map(String::from)).collect();
    let mut fresh = move |rng: &mut Rng| loop {
        let u = rng.uuid();
        if taken.insert(u.clone()) {
            break u;
        }
    };
    let q = |v: f64| (v * 1e6).round() / 1e6;
    let locked = || Sx::list("locked", vec![Sx::atom("yes")]);
    for t in new_tracks {
        let mut body = vec![
            Sx::list("start", vec![Sx::num(q(t.a.x)), Sx::num(q(t.a.y))]),
            Sx::list("end", vec![Sx::num(q(t.b.x)), Sx::num(q(t.b.y))]),
            Sx::list("width", vec![Sx::num(t.width)]),
        ];
        if t.locked {
            body.push(locked());
        }
        body.extend([
            Sx::list("layer", vec![Sx::str(board.layers[t.layer].clone())]),
            Sx::list("net", vec![Sx::num(t.net as f64)]),
            Sx::list("uuid", vec![Sx::str(fresh(&mut rng))]),
        ]);
        items.push(Sx::list("segment", body));
    }
    let (first, last) = (board.layers[0].clone(), board.layers[board.layers.len() - 1].clone());
    for v in new_vias {
        let mut body = Vec::new();
        let (a, b) = match v.span {
            Some((a, b)) if !v.through(board.layers.len()) => {
                // A laser hole, one layer deep and laser small, is KiCad's micro via.
                body.push(Sx::atom(if b == a + 1 && v.laser() { "micro" } else { "blind" }));
                (board.layers[a].clone(), board.layers[b].clone())
            }
            _ => (first.clone(), last.clone()),
        };
        if v.locked {
            body.push(locked());
        }
        body.extend([
            Sx::list("at", vec![Sx::num(q(v.pos.x)), Sx::num(q(v.pos.y))]),
            Sx::list("size", vec![Sx::num(v.dia)]),
            Sx::list("drill", vec![Sx::num(v.drill)]),
            Sx::list("layers", vec![Sx::str(a), Sx::str(b)]),
            Sx::list("net", vec![Sx::num(v.net as f64)]),
            Sx::list("uuid", vec![Sx::str(fresh(&mut rng))]),
        ]);
        items.push(Sx::list("via", body));
    }
    if doc.named_nets {
        name_nets(&mut root);
    }
    root.write()
}

/// Every `(net …)` in the tree, depth first.
fn each_net(node: &mut Sx, f: &mut dyn FnMut(&mut Sx)) {
    if node.head() == "net" {
        f(node);
        return;
    }
    if let Some(items) = node.items_mut() {
        for c in items.iter_mut() {
            each_net(c, f);
        }
    }
}

/// Copper layers by KiCad's own names. In files of KiCad 5 and before a copper layer goes by the
/// name its maker gave it ("Top", "GND") wherever it is named, and only its number tells which it
/// is: with the name not known the pads of surface parts would be on no copper at all, and tracks
/// go over them. The maker's name stays as the one shown, where KiCad 6 and later keep it.
fn plain_layer_names(root: &mut Sx) {
    let mut own: HashMap<String, String> = HashMap::new();
    if let Some(layers) = root.child_mut("layers").and_then(Sx::items_mut) {
        let copper = |l: &Sx| matches!(l.text(2), Some("signal" | "power" | "mixed" | "jumper"));
        let number = |l: &Sx| l.text(0).and_then(|t| t.parse::<u32>().ok());
        // The first files with names had sixteen copper layers, counted from the back.
        let from_back = !layers.iter().any(|l| copper(l) && number(l).is_some_and(|n| n > 15)) && layers.iter().any(|l| copper(l) && number(l) == Some(15));
        for l in layers.iter_mut().skip(1).filter(|l| copper(l)) {
            let (Some(n), Some(name)) = (number(l), l.text(1).map(String::from)) else { continue };
            let inner = name.strip_prefix("In").and_then(|r| r.strip_suffix(".Cu")).is_some_and(|r| r.parse::<u32>().is_ok());
            if inner || name == "F.Cu" || name == "B.Cu" {
                continue;
            }
            let plain = match if from_back { 15 - n.min(15) } else { n } {
                0 => "F.Cu".to_string(),
                15 if from_back => "B.Cu".to_string(),
                31 => "B.Cu".to_string(),
                k => format!("In{k}.Cu"),
            };
            if let Some(items) = l.items_mut() {
                items[1] = Sx::str(plain.clone());
                if items.len() == 3 {
                    items.push(Sx::str(name.clone()));
                }
            }
            own.insert(name, plain);
        }
    }
    if !own.is_empty() {
        rename_layers(root, &own);
    }
}

/// Every `(layer NAME)` and `(layers NAME …)` in and under `node`, renamed.
fn rename_layers(node: &mut Sx, own: &HashMap<String, String>) {
    let names = matches!(node.head(), "layer" | "layers");
    for x in node.items_mut().into_iter().flatten().skip(1) {
        match x {
            Sx::Atom(n) | Sx::Str(n) if names => {
                if let Some(plain) = own.get(n.as_str()) {
                    *x = Sx::str(plain.clone());
                }
            }
            Sx::List(_) => rename_layers(x, own),
            _ => {}
        }
    }
}

/// A board written by KiCad 10 names its nets where they are used, `(net "GND")`, and has no table
/// of them. Number them as older files do, with the table, so that the rest reads them alike.
/// Returns whether the file was so.
fn number_nets(root: &mut Sx) -> bool {
    if root.children("net").next().is_some() {
        return false;
    }
    let mut names: Vec<String> = vec![String::new()];
    let mut any = false;
    each_net(root, &mut |n: &mut Sx| {
        if let Some(Sx::Str(name)) = n.items().get(1).cloned() {
            any = true;
            let i = names.iter().position(|x| *x == name).unwrap_or_else(|| {
                names.push(name.clone());
                names.len() - 1
            });
            *n = Sx::list("net", vec![Sx::num(i as f64), Sx::str(name)]);
        }
    });
    if !any {
        return false;
    }
    let Some(items) = root.items_mut() else { return false };
    // Where older files keep the table: before the first footprint, drawing or track.
    let at = items.iter().skip(1).position(|c| !matches!(c.head(), "version" | "generator" | "generator_version" | "general" | "paper" | "title_block" | "layers" | "setup" | "property")).map_or(items.len(), |i| i + 1);
    for (i, name) in names.iter().enumerate().rev() {
        items.insert(at, Sx::list("net", vec![Sx::num(i as f64), Sx::str(name.clone())]));
    }
    true
}

/// The other way: the nets named where they are used, and the table gone.
fn name_nets(root: &mut Sx) {
    let names: Vec<(i64, String)> = root.children("net").filter_map(|n| Some((n.f64(1)? as i64, n.text(2).unwrap_or("").to_string()))).collect();
    if let Some(items) = root.items_mut() {
        items.retain(|c| c.head() != "net");
    }
    each_net(root, &mut |n: &mut Sx| {
        let Some(id) = n.f64(1).map(|v| v as i64) else { return };
        let name = names.iter().find(|x| x.0 == id).map(|x| x.1.clone()).unwrap_or_default();
        *n = Sx::list("net", vec![Sx::str(name)]);
    });
}


fn at_node(p: Pt, rot: f64) -> Sx {
    let mut v = vec![Sx::num(p.x), Sx::num(p.y)];
    if rot.abs() > 1e-9 {
        v.push(Sx::num(rot));
    }
    Sx::list("at", v)
}

/// Where KiCad's command line tool is on this machine.
pub fn cli() -> Result<std::path::PathBuf, String> {
    let mut tries: Vec<std::path::PathBuf> = Vec::new();
    for var in ["PCBCRAFT_KICAD_CLI", "KICAD_CLI"] {
        if let Ok(v) = std::env::var(var) {
            tries.push(v.into());
        }
    }
    tries.push("kicad-cli".into());
    tries.push("/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli".into());
    for v in ["9.0", "10.0", "8.0"] {
        tries.push(format!("C:\\Program Files\\KiCad\\{v}\\bin\\kicad-cli.exe").into());
    }
    for t in tries {
        let mut c = std::process::Command::new(&t);
        c.arg("version");
        match output_within(&mut c, std::time::Duration::from_secs(30)) {
            Ok(o) if o.status.success() => return Ok(t),
            Err(e) if e.starts_with(NO_ANSWER) => return Err(e),
            _ => {}
        }
    }
    Err("KiCad's kicad-cli was not found: install KiCad 9 or set KICAD_CLI to its path".into())
}

/// How the fault of a KiCad that did not answer begins.
pub const NO_ANSWER: &str = "KiCad did not answer";

/// Run a KiCad program, and stop waiting for it after `limit`. KiCad reads its own folder in the
/// user's documents as it starts, and on a Mac the first read by a program run from another one
/// (an editor, an agent) waits for the person to allow it on the screen: without a limit every
/// command that asks KiCad anything would wait with it, for as long as nobody is at the machine.
pub fn output_within(cmd: &mut std::process::Command, limit: std::time::Duration) -> Result<std::process::Output, String> {
    use std::process::Stdio;
    use std::time::{Duration, Instant};
    // Into files, not pipes: a program that says much does not stop on a full pipe.
    static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let stem = std::env::temp_dir().join(format!("pcbcraft-kicad-{}-{}", std::process::id(), RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let (out_file, err_file) = (stem.with_extension("out"), stem.with_extension("err"));
    let mk = |f: &std::path::Path| std::fs::File::create(f).map_err(|e| format!("{}: {e}", f.display()));
    let mut child = cmd.stdin(Stdio::null()).stdout(mk(&out_file)?).stderr(mk(&err_file)?).spawn().map_err(|e| format!("{}: {e}", cmd.get_program().to_string_lossy()))?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if started.elapsed() > limit => {
                // A program held by the system may not go at once: it is left, not waited for.
                let _ = child.kill();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(e.to_string()),
        }
    };
    let stdout = std::fs::read(&out_file).unwrap_or_default();
    let stderr = std::fs::read(&err_file).unwrap_or_default();
    let _ = (std::fs::remove_file(&out_file), std::fs::remove_file(&err_file));
    match status {
        Some(status) => Ok(std::process::Output { status, stdout, stderr }),
        None => Err(format!(
            "{NO_ANSWER} in {} s ({} was stopped). On a Mac this is most often a question on the screen: KiCad reads its folder in Documents, and the program pcbcraft was run from has to be allowed to. Answer it at the machine, or give that program access to the Documents folder (System Settings, Privacy & Security, Files and Folders)",
            limit.as_secs(),
            std::path::Path::new(cmd.get_program()).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
        )),
    }
}

/// Run kicad-cli and return what it printed.
pub fn run_cli(args: &[&str]) -> Result<String, String> {
    let out = output_within(std::process::Command::new(cli()?).args(args), std::time::Duration::from_secs(600))?;
    if !out.status.success() {
        return Err(format!("kicad-cli {}: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// KiCad 10 asks every two copper zones that overlap on a layer to have priorities of their own,
/// zones of one net too, or it may pour them wrongly. Where two such zones share a priority, the
/// zones of the board are numbered anew in the order they had (by priority, then as they stand in
/// the file), every one with a priority of its own; keep-out areas are left out. Returns how many
/// pairs shared a priority.
pub fn distinct_zone_priorities(root: &mut Sx) -> usize {
    let Some(items) = root.items_mut() else { return 0 };
    struct Z {
        at: usize,
        prio: i64,
        layers: Vec<String>,
        bb: Aabb,
    }
    let mut zones: Vec<Z> = Vec::new();
    for (i, c) in items.iter().enumerate() {
        if c.head() != "zone" || c.child("keepout").is_some() {
            continue;
        }
        let mut layers: Vec<String> = c.child("layer").and_then(|l| l.text(1)).map(|l| vec![l.to_string()]).unwrap_or_default();
        if let Some(ls) = c.child("layers") {
            layers.extend((1..ls.items().len()).filter_map(|k| ls.text(k)).map(String::from));
        }
        let mut bb = Aabb::empty();
        for p in zone_polys(c).into_iter().flatten() {
            bb.add(p);
        }
        let prio = c.child("priority").and_then(|p| p.f64(1)).unwrap_or(0.0) as i64;
        zones.push(Z { at: i, prio, layers, bb });
    }
    let mut shared = 0;
    for x in 0..zones.len() {
        for y in x + 1..zones.len() {
            let (a, b) = (&zones[x], &zones[y]);
            if a.prio == b.prio && a.layers.iter().any(|l| b.layers.contains(l) || l.contains('*')) && a.bb.overlap(&b.bb) > 0.0 {
                shared += 1;
            }
        }
    }
    if shared == 0 {
        return 0;
    }
    let mut order: Vec<usize> = (0..zones.len()).collect();
    order.sort_by_key(|&k| (zones[k].prio, zones[k].at));
    for (n, &k) in order.iter().enumerate() {
        let zone = &mut items[zones[k].at];
        let Some(list) = zone.items_mut() else { continue };
        match list.iter_mut().find(|c| c.head() == "priority") {
            Some(p) => *p = Sx::list("priority", vec![Sx::num(n as f64)]),
            None => {
                let at = list.iter().position(|c| c.head() == "hatch" || c.head() == "connect_pads").unwrap_or(list.len());
                list.insert(at, Sx::list("priority", vec![Sx::num(n as f64)]));
            }
        }
    }
    shared
}
