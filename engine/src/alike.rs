// SPDX-License-Identifier: Apache-2.0
//! Spots like the one a person put right by hand, found by how they look and not by a rule.
//!
//! A person corrects a board in KiCad: a track comes into a pad square instead of at a slant, a
//! via steps back from the pad, a track keeps further from its neighbours. Saying in rules what
//! they meant is hard and seldom right; showing it was easy. So the spot they changed is taken
//! as a picture, as it was before and as it is after, and every pad and every stretch of track of
//! the board is pictured the same way. A spot whose picture is much like the one before, and less
//! like the one after, is one the person would likely have put right too.
//!
//! A picture is a small square of cells around the spot, a tenth of a millimetre each, turned so
//! that it faces the way the spot faces: outward from its part for a pad, along the track for a
//! track. A cell says what lies there on the spot's layer: copper of the spot's own net, copper of
//! another net, a via of either. Two pictures are alike where their cells say the same, near the
//! middle counting more than at the rim.
//!
//! What is to be done at a spot that is found is not decided here: that is for the person's AI to
//! judge, spot by spot, and to make with `copper`, checked as it goes (see `habits`).

use crate::board::{AbsPad, Board, PadKind, NO_NET};
use crate::changes;
use crate::geom::*;
use crate::json::Json;
use crate::project::Project;
use std::collections::BTreeSet;
use std::path::Path;

/// Size of a cell of a picture, mm.
const STEP: f64 = 0.1;

const EMPTY: u8 = 0;
const OWN: u8 = 1;
const OTHER: u8 = 2;
const OWN_VIA: u8 = 3;
const OTHER_VIA: u8 = 4;

/// A place on the board looked at as a whole: where it is, which way it faces, on which layer,
/// and whose copper is its own.
#[derive(Clone, Debug)]
pub struct Spot {
    pub at: Pt,
    /// The way the spot faces, degrees: outward from its part for a pad, along the track for a
    /// stretch of track.
    pub turn: f64,
    pub layer: usize,
    pub net: usize,
    /// How far around it the picture reaches, mm.
    pub radius: f64,
    /// The pad the spot is about, as REF.PIN; empty for a stretch of track.
    pub pad: String,
}

impl Spot {
    pub fn to_json(&self, b: &Board) -> Json {
        Json::obj(vec![
            ("x", round(self.at.x).into()),
            ("y", round(self.at.y).into()),
            ("layer", b.layers.get(self.layer).map(|s| s.as_str()).unwrap_or("").into()),
            ("net", b.net_name(self.net).into()),
            ("pad", self.pad.as_str().into()),
            ("radius", round(self.radius).into()),
        ])
    }

    /// Where it is, in words: "R3.1 on F.Cu at (12.40, 33.10)".
    pub fn text(&self, b: &Board) -> String {
        let what = if self.pad.is_empty() { format!("track of {}", b.net_name(self.net)) } else { format!("{} ({})", self.pad, b.net_name(self.net)) };
        format!("{what} on {} at ({:.2}, {:.2})", b.layers.get(self.layer).map(|s| s.as_str()).unwrap_or("?"), self.at.x, self.at.y)
    }
}

/// The width a spot's own net is drawn with there: its widest track within the spot's reach on
/// the spot's layer, or else the width of its class.
pub fn width_at(b: &Board, s: &Spot) -> f64 {
    b.tracks.iter().filter(|t| t.net == s.net && t.layer == s.layer && dist_pt_seg(s.at, t.a, t.b) <= s.radius).map(|t| t.width).fold(None, |m: Option<f64>, w| Some(m.map_or(w, |m| m.max(w)))).unwrap_or_else(|| b.class_of(s.net).track_width)
}

fn round(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// What the person showed: the board before and after their change, the restore points that
/// hold the two, and the spots where the copper differs.
pub struct Example {
    pub before: Board,
    pub after: Board,
    pub points: (usize, usize),
    pub spots: Vec<Spot>,
}

/// A spot of the board that looks like one the person put right.
#[derive(Clone, Debug)]
pub struct Found {
    pub spot: Spot,
    /// How much its surroundings look like the example's, 0…1.
    pub context: f64,
    /// How much it looks like the example before and after the change, where the change is, 0…1.
    pub before: f64,
    pub after: f64,
    /// Which spot of the example it looks like.
    pub example: usize,
}

impl Found {
    pub fn to_json(&self, b: &Board) -> Json {
        let mut j = self.spot.to_json(b);
        if let Json::Obj(o) = &mut j {
            o.push(("context".into(), round(self.context).into()));
            o.push(("like_before".into(), round(self.before).into()));
            o.push(("like_after".into(), round(self.after).into()));
            o.push(("example".into(), (self.example + 1).into()));
        }
        j
    }
}

/// The boards of the restore point that holds a change by hand, and of the point before it. The
/// point is `point` when it is known; otherwise the newest one whose change touched just the nets
/// and parts named in `names`, as the habit wrote them down.
pub fn example(board: &Path, point: usize, names: &[String]) -> Result<Example, String> {
    let project = Project::of(board);
    let points = project.points();
    let load = |id: usize| -> Result<Board, String> { crate::kicad::from_texts(&project.point_text(id)?, None, None).map(|(b, _)| b) };
    let pair = |i: usize| -> Result<(Board, Board), String> { Ok((load(points[i - 1].id)?, load(points[i].id)?)) };
    let mut found = None;
    if point > 0 {
        let i = points.iter().position(|p| p.id == point).ok_or_else(|| format!("no restore point #{point}"))?;
        if i == 0 {
            return Err(format!("restore point #{point} has none before it"));
        }
        found = Some((i, pair(i)?));
    } else {
        for i in (1..points.len()).rev().filter(|&i| points[i].stage == "kicad") {
            let (b, a) = pair(i)?;
            let c = changes::between(&b, &a);
            let mut seen: Vec<String> = c.nets.iter().map(|n| n.name.clone()).chain(c.parts.iter().map(|p| p.refdes.clone())).collect();
            let mut want = names.to_vec();
            seen.sort();
            want.sort();
            if !want.is_empty() && seen == want {
                found = Some((i, (b, a)));
                break;
            }
        }
    }
    let (i, (before, after)) = found.ok_or("no restore point holds the change the habit was made of")?;
    let spots = spots_of(&before, &after);
    Ok(Example { points: (points[i - 1].id, points[i].id), spots, before, after })
}

/// The example between two restore points: the board in `from` before the person's change, and
/// in `to` after it.
pub fn example_between(board: &Path, from: usize, to: usize) -> Result<Example, String> {
    let project = Project::of(board);
    let load = |id: usize| -> Result<Board, String> { crate::kicad::from_texts(&project.point_text(id)?, None, None).map(|(b, _)| b) };
    let (before, after) = (load(from)?, load(to)?);
    Ok(Example { spots: spots_of(&before, &after), points: (from, to), before, after })
}

/// What the person said of a spot that was offered as one like theirs: yes, put it right; or
/// no, it is not one. Kept beside the board, a line each (`lessons.jsonl`), as what one day
/// teaches a model of its own; a spot answered no is not offered again for the same example.
pub fn record(board: &Path, ex: &Example, found: &Found, yes: bool, said: &str) -> Result<(), String> {
    let project = Project::of(board);
    let file = project.dir.join(LESSONS);
    let mut j = Json::obj(vec![
        ("time", crate::project::now_iso().into()),
        ("board", board.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into()),
        ("example", Json::Arr(vec![ex.points.0.into(), ex.points.1.into()])),
        ("spots", Json::Arr(ex.spots.iter().map(|s| s.to_json(&ex.before)).collect())),
        ("spot", found.to_json(&ex.after)),
        ("answer", (if yes { "yes" } else { "no" }).into()),
    ]);
    if !said.is_empty() {
        j.set("said", said.into());
    }
    let mut text = std::fs::read_to_string(&file).unwrap_or_default();
    text.push_str(&(j.write() + "\n"));
    std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
    if project.is_repo() {
        project.commit_file(&file, &format!("pcbcraft lesson: {} {}", if yes { "yes" } else { "no" }, found.spot.text(&ex.after)))?;
    }
    Ok(())
}

/// The file of answers beside a board.
pub const LESSONS: &str = "lessons.jsonl";

/// The spots answered no for the example between restore points `from` and `to`: (net name, place).
pub fn refused(board: &Path, from: usize, to: usize) -> Vec<(String, Pt)> {
    let text = std::fs::read_to_string(Project::of(board).dir.join(LESSONS)).unwrap_or_default();
    text.lines()
        .filter_map(|l| Json::parse(l).ok())
        .filter(|j| j.get("answer").and_then(|a| a.as_str()) == Some("no"))
        .filter(|j| j.get("example").map(|e| e.as_arr().iter().filter_map(|v| v.as_f64()).map(|v| v as usize).collect::<Vec<_>>()) == Some(vec![from, to]))
        .filter_map(|j| {
            let s = j.get("spot")?;
            Some((s.get("net")?.as_str()?.to_string(), Pt::new(s.get("x")?.as_f64()?, s.get("y")?.as_f64()?)))
        })
        .collect()
}

/// Copper as something to compare: (x1, y1, x2, y2, width, layer) in ten-thousandths, a via with
/// the layer -1.
type Key = (i64, i64, i64, i64, i64, i64);

fn key(v: f64) -> i64 {
    (v * 1e4).round() as i64
}

fn copper_keys(b: &Board, net: usize) -> BTreeSet<Key> {
    let mut s = BTreeSet::new();
    for t in b.tracks.iter().filter(|t| t.net == net) {
        let (p, q) = ((key(t.a.x), key(t.a.y)), (key(t.b.x), key(t.b.y)));
        let (p, q) = if p <= q { (p, q) } else { (q, p) };
        s.insert((p.0, p.1, q.0, q.1, key(t.width), t.layer as i64));
    }
    for v in b.vias.iter().filter(|v| v.net == net) {
        s.insert((key(v.pos.x), key(v.pos.y), key(v.pos.x), key(v.pos.y), key(v.dia), -1));
    }
    s
}

/// The spots where the person changed copper: changed tracks and vias that lie near each other
/// make one spot. A spot that touches a pad of its net is about that pad.
pub fn spots_of(before: &Board, after: &Board) -> Vec<Spot> {
    let pads = before.abs_pads();
    let mut out = Vec::new();
    for (net, name) in before.nets.iter().enumerate().skip(1) {
        let Some(an) = after.net_id(name) else { continue };
        let (old, new) = (copper_keys(before, net), copper_keys(after, an));
        if old == new {
            continue;
        }
        // What went and what came, as pieces: (a, b, layer, went); a via has the layer MAX.
        let piece = |k: &Key, went: bool| {
            let f = |v: i64| v as f64 / 1e4;
            (Pt::new(f(k.0), f(k.1)), Pt::new(f(k.2), f(k.3)), if k.5 < 0 { usize::MAX } else { k.5 as usize }, went)
        };
        let pieces: Vec<(Pt, Pt, usize, bool)> = old.difference(&new).map(|k| piece(k, true)).chain(new.difference(&old).map(|k| piece(k, false))).collect();
        // Pieces within a millimetre of each other belong to one spot.
        let mut group: Vec<usize> = (0..pieces.len()).collect();
        fn root(g: &mut [usize], i: usize) -> usize {
            let mut i = i;
            while g[i] != i {
                g[i] = g[g[i]];
                i = g[i];
            }
            i
        }
        for i in 0..pieces.len() {
            for j in i + 1..pieces.len() {
                if dist_seg_seg(pieces[i].0, pieces[i].1, pieces[j].0, pieces[j].1) <= 1.0 {
                    let (a, b) = (root(&mut group, i), root(&mut group, j));
                    group[a] = b;
                }
            }
        }
        let mut roots: Vec<usize> = (0..pieces.len()).map(|i| root(&mut group, i)).collect();
        let members = roots.clone();
        roots.sort();
        roots.dedup();
        for r in roots {
            let mine: Vec<&(Pt, Pt, usize, bool)> = pieces.iter().zip(&members).filter(|(_, &m)| m == r).map(|(p, _)| p).collect();
            // The layer the most track of it is on, what went counting first.
            let mut len = vec![0.0; before.layers.len()];
            for p in mine.iter().filter(|p| p.2 != usize::MAX) {
                len[p.2] += p.0.dist(p.1) * if p.3 { 1.5 } else { 1.0 } + 1e-6;
            }
            let layer = (0..len.len()).max_by(|&a, &b| len[a].total_cmp(&len[b])).unwrap_or(0);
            let mut mid = Pt::default();
            for p in &mine {
                mid = mid + (p.0 + p.1) * (0.5 / mine.len() as f64);
            }
            // A pad of the net that the changed copper ends on, the nearest one.
            let touches = |pad: &AbsPad| mine.iter().any(|p| pad.shape.sdf(p.0) <= 0.05 || pad.shape.sdf(p.1) <= 0.05);
            let pad = pads.iter().filter(|p| p.net == net && p.layers & (1 << layer) != 0 && touches(p)).min_by(|a, b| a.shape.c.dist(mid).total_cmp(&b.shape.c.dist(mid)));
            let (at, turn, label) = match pad {
                Some(p) => (p.shape.c, facing(before, p), pad_name(before, p)),
                None => {
                    let longest = mine.iter().filter(|p| p.2 != usize::MAX).max_by(|a, b| (a.0.dist(a.1) * if a.3 { 2.0 } else { 1.0 }).total_cmp(&(b.0.dist(b.1) * if b.3 { 2.0 } else { 1.0 })));
                    match longest {
                        Some(p) => ((p.0 + p.1) * 0.5, (p.1.y - p.0.y).atan2(p.1.x - p.0.x).to_degrees(), String::new()),
                        None => (mid, 0.0, String::new()),
                    }
                }
            };
            let reach = mine.iter().map(|p| at.dist(p.0).max(at.dist(p.1))).fold(0.0, f64::max);
            out.push(Spot { at, turn, layer, net, radius: (reach + 0.5).clamp(1.0, 3.0), pad: label });
        }
    }
    out
}

fn pad_name(b: &Board, p: &AbsPad) -> String {
    format!("{}.{}", b.parts[p.part].refdes, b.parts[p.part].pads[p.pad].name)
}

/// The way a pad faces: outward from the middle of its part, along the pad's nearest axis, so
/// that the pads of one row all face the same way.
fn facing(b: &Board, p: &AbsPad) -> f64 {
    let out = p.shape.c - b.parts[p.part].center();
    if out.len() < 0.01 {
        return p.shape.rot;
    }
    let a = out.y.atan2(out.x).to_degrees();
    let axis = (0..4).map(|k| p.shape.rot + 90.0 * k as f64).min_by(|x, y| angle_gap(*x, a).total_cmp(&angle_gap(*y, a))).unwrap_or(a);
    norm_angle(axis)
}

fn angle_gap(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

/// The board's copper sorted into squares of a millimetre, to find what lies near a spot.
pub struct Near<'a> {
    b: &'a Board,
    pads: Vec<AbsPad>,
    lo: Pt,
    w: usize,
    h: usize,
    /// Per square: tracks, pads and vias by number, a pad as `1 << 30 | i`, a via as `1 << 31 | i`.
    cells: Vec<Vec<u32>>,
}

const PAD_BIT: u32 = 1 << 30;
const VIA_BIT: u32 = 1 << 31;

impl<'a> Near<'a> {
    pub fn new(b: &'a Board) -> Near<'a> {
        let pads = b.abs_pads();
        let mut bb = b.bbox();
        for t in &b.tracks {
            bb.add(t.a);
            bb.add(t.b);
        }
        for p in &pads {
            bb.add(p.shape.c);
        }
        let bb = if bb.is_empty() { Aabb { lo: Pt::default(), hi: Pt::new(1.0, 1.0) } } else { bb.grow(4.0) };
        let (w, h) = (bb.w().ceil() as usize + 1, bb.h().ceil() as usize + 1);
        let mut n = Near { b, pads, lo: bb.lo, w, h, cells: vec![Vec::new(); w * h] };
        for (i, t) in b.tracks.iter().enumerate() {
            let mut a = Aabb::empty();
            a.add(t.a);
            a.add(t.b);
            n.put(a.grow(t.width / 2.0), i as u32);
        }
        for i in 0..n.pads.len() {
            let a = n.pads[i].shape.aabb();
            n.put(a, PAD_BIT | i as u32);
        }
        for (i, v) in b.vias.iter().enumerate() {
            n.put(Aabb { lo: v.pos, hi: v.pos }.grow(v.dia / 2.0), VIA_BIT | i as u32);
        }
        n
    }

    fn span(&self, a: &Aabb) -> (usize, usize, usize, usize) {
        let c = |v: f64, n: usize| (v.max(0.0) as usize).min(n - 1);
        (c(a.lo.x - self.lo.x, self.w), c(a.hi.x - self.lo.x, self.w), c(a.lo.y - self.lo.y, self.h), c(a.hi.y - self.lo.y, self.h))
    }

    fn put(&mut self, a: Aabb, id: u32) {
        let (x0, x1, y0, y1) = self.span(&a);
        for y in y0..=y1 {
            for x in x0..=x1 {
                self.cells[y * self.w + x].push(id);
            }
        }
    }

    fn around(&self, at: Pt, r: f64) -> Vec<u32> {
        let (x0, x1, y0, y1) = self.span(&Aabb { lo: at, hi: at }.grow(r));
        let mut v: Vec<u32> = (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (x, y))).flat_map(|(x, y)| self.cells[y * self.w + x].iter().copied()).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// The picture of a spot: (2n+1)² cells, row by row, turned to face the way the spot faces.
    pub fn picture(&self, s: &Spot) -> Vec<u8> {
        let n = (s.radius / STEP).ceil() as i64;
        let side = (2 * n + 1) as usize;
        let ids = self.around(s.at, s.radius * std::f64::consts::SQRT_2 + 0.1);
        let bit = 1u32 << s.layer;
        let all = self.b.all_layers();
        let mut out = vec![EMPTY; side * side];
        for (k, cell) in out.iter_mut().enumerate() {
            let (i, j) = ((k % side) as i64 - n, (k / side) as i64 - n);
            let p = s.at + rot(Pt::new(i as f64 * STEP, j as f64 * STEP), s.turn);
            let mut label = EMPTY;
            for &id in &ids {
                if id & VIA_BIT != 0 {
                    let v = &self.b.vias[(id & !VIA_BIT) as usize];
                    if v.pos.dist(p) <= v.dia / 2.0 {
                        label = if v.net == s.net && v.net != NO_NET { OWN_VIA } else { OTHER_VIA };
                        break;
                    }
                } else if id & PAD_BIT != 0 {
                    let pad = &self.pads[(id & !PAD_BIT) as usize];
                    let layers = if pad.kind == PadKind::Smd { pad.layers } else { all };
                    if pad.kind != PadKind::NpThru && layers & bit != 0 && label == EMPTY && pad.shape.sdf(p) <= 0.0 {
                        label = if pad.net == s.net && pad.net != NO_NET { OWN } else { OTHER };
                    }
                } else {
                    let t = &self.b.tracks[id as usize];
                    if t.layer == s.layer && label != OWN && dist_pt_seg(p, t.a, t.b) <= t.width / 2.0 {
                        label = if t.net == s.net && t.net != NO_NET { OWN } else { OTHER };
                    }
                }
            }
            *cell = label;
        }
        out
    }

    /// Every spot of the board of the kind of `like`: every pad with track of its net on a
    /// layer, or a point every millimetre along every track. Its own picture's reach.
    pub fn spots(&self, like: &Spot) -> Vec<Spot> {
        let mut out = Vec::new();
        if like.pad.is_empty() {
            for t in &self.b.tracks {
                let len = t.a.dist(t.b);
                if len < 0.05 || t.net == NO_NET {
                    continue;
                }
                let turn = (t.b.y - t.a.y).atan2(t.b.x - t.a.x).to_degrees();
                let k = (len / 1.0).floor().max(1.0) as usize;
                for i in 0..k {
                    let at = t.a + (t.b - t.a) * ((i as f64 + 0.5) / k as f64);
                    out.push(Spot { at, turn, layer: t.layer, net: t.net, radius: like.radius, pad: String::new() });
                }
            }
        } else {
            for p in self.pads.iter().filter(|p| p.net != NO_NET && p.kind != PadKind::NpThru) {
                for layer in 0..self.b.layers.len() {
                    if p.layers & (1 << layer) == 0 && p.kind == PadKind::Smd {
                        continue;
                    }
                    let tracked = self.b.tracks.iter().any(|t| t.net == p.net && t.layer == layer && (p.shape.sdf(t.a) <= 0.05 || p.shape.sdf(t.b) <= 0.05));
                    if tracked {
                        out.push(Spot { at: p.shape.c, turn: facing(self.b, p), layer, net: p.net, radius: like.radius, pad: pad_name(self.b, p) });
                    }
                }
            }
        }
        out
    }
}

/// How alike two pictures of one size are, 0…1: the share of what either shows that the other
/// shows too, within a cell, the middle weighing more than the rim. `flip` mirrors the second
/// across its x axis (bit 1) and its y axis (bit 2).
fn likeness(x: &[u8], p: &[u8], flip: u8) -> f64 {
    likeness_in(x, p, flip, None)
}

/// The same, counting only the cells `only` marks, in the frame of the first picture.
fn likeness_in(x: &[u8], p: &[u8], flip: u8, only: Option<&[bool]>) -> f64 {
    let side = (x.len() as f64).sqrt().round() as i64;
    let n = side / 2;
    let at = |v: &[u8], i: i64, j: i64| -> u8 {
        if i < 0 || j < 0 || i >= side || j >= side {
            EMPTY
        } else {
            v[(j * side + i) as usize]
        }
    };
    let pf = |i: i64, j: i64| {
        let i = if flip & 2 != 0 { side - 1 - i } else { i };
        let j = if flip & 1 != 0 { side - 1 - j } else { j };
        at(p, i, j)
    };
    let near = |f: &dyn Fn(i64, i64) -> u8, i: i64, j: i64, l: u8| (-1..=1).any(|dj| (-1..=1).any(|di| f(i + di, j + dj) == l));
    let xf = |i: i64, j: i64| at(x, i, j);
    let (mut hit, mut all) = (0.0, 0.0);
    for j in 0..side {
        for i in 0..side {
            let r = (((i - n) * (i - n) + (j - n) * (j - n)) as f64).sqrt() / n.max(1) as f64;
            let w = (-1.5 * r * r).exp();
            if only.is_some_and(|m| !m[(j * side + i) as usize]) {
                continue;
            }
            let (a, b) = (xf(i, j), pf(i, j));
            if a != EMPTY {
                all += w;
                if near(&pf, i, j, a) {
                    hit += w;
                }
            }
            if b != EMPTY {
                all += w;
                if near(&xf, i, j, b) {
                    hit += w;
                }
            }
        }
    }
    if all == 0.0 {
        1.0
    } else {
        hit / all
    }
}

/// The best likeness over the mirrorings the spot allows: a pad faces one way, so it may be
/// mirrored only across that way; a track runs both ways.
fn best(x: &[u8], p: &[u8], pad: bool) -> (f64, u8) {
    let flips: &[u8] = if pad { &[0, 1] } else { &[0, 1, 2, 3] };
    flips.iter().map(|&f| (likeness(x, p, f), f)).fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a })
}

/// The cells where the example before and after differ, and two cells around them: where the
/// person's change is.
fn change_mask(before: &[u8], after: &[u8]) -> Vec<bool> {
    let side = (before.len() as f64).sqrt().round() as i64;
    let mut m = vec![false; before.len()];
    for j in 0..side {
        for i in 0..side {
            if before[(j * side + i) as usize] == after[(j * side + i) as usize] {
                continue;
            }
            for dj in -2..=2 {
                for di in -2..=2 {
                    let (x, y) = (i + di, j + dj);
                    if x >= 0 && y >= 0 && x < side && y < side {
                        m[(y * side + x) as usize] = true;
                    }
                }
            }
        }
    }
    m
}

/// The spots of `board` that look like what the person changed in `ex`: their surroundings much
/// like the example's (at least `least`), and where the change is, more like the example before
/// than after. At most `most`, the likest first.
pub fn find(board: &Board, ex: &Example, least: f64, most: usize) -> Vec<Found> {
    let (nb, na, nn) = (Near::new(&ex.before), Near::new(&ex.after), Near::new(board));
    let mut found: Vec<Found> = Vec::new();
    for (k, s) in ex.spots.iter().enumerate() {
        let (before, after) = pictures(ex, k, &nb, &na);
        let mask = change_mask(&before, &after);
        let pad = !s.pad.is_empty();
        for c in nn.spots(s) {
            let p = nn.picture(&c);
            let (context, flip) = best(&before, &p, pad);
            if context < least {
                continue;
            }
            let (lb, la) = (likeness_in(&before, &p, flip, Some(&mask)), likeness_in(&after, &p, flip, Some(&mask)));
            if lb > la + 0.1 {
                found.push(Found { spot: c, context, before: lb, after: la, example: k });
            }
        }
    }
    // One find per net and place: the likest of those within a spot's reach of each other.
    let score = |f: &Found| f.context * (f.before - f.after);
    found.sort_by(|a, b| score(b).total_cmp(&score(a)));
    let mut kept: Vec<Found> = Vec::new();
    for f in found {
        if !kept.iter().any(|k| k.spot.net == f.spot.net && k.spot.layer == f.spot.layer && k.spot.at.dist(f.spot.at) < f.spot.radius) {
            kept.push(f);
        }
    }
    // The spots of the example take turns, so that one of them does not crowd out the others.
    let mut per: Vec<Vec<Found>> = vec![Vec::new(); ex.spots.len()];
    for f in kept {
        per[f.example].push(f);
    }
    let mut out = Vec::new();
    for i in 0.. {
        if out.len() >= most || per.iter().all(|p| p.len() <= i) {
            break;
        }
        for p in &per {
            if let Some(f) = p.get(i) {
                if out.len() < most {
                    out.push(f.clone());
                }
            }
        }
    }
    out
}

/// The pictures of an example's spot before and after the change.
fn pictures(ex: &Example, k: usize, nb: &Near, na: &Near) -> (Vec<u8>, Vec<u8>) {
    let s = &ex.spots[k];
    let after_net = ex.after.net_id(ex.before.net_name(s.net)).unwrap_or(NO_NET);
    (nb.picture(s), na.picture(&Spot { net: after_net, ..s.clone() }))
}

/// How much of the picture of an example's spot the change covers, 0…1: a check that the
/// pictures see the change at all.
pub fn change_seen(ex: &Example, k: usize) -> f64 {
    let (b, a) = pictures(ex, k, &Near::new(&ex.before), &Near::new(&ex.after));
    let changed = b.iter().zip(&a).filter(|(x, y)| x != y).count();
    let shown = b.iter().zip(&a).filter(|(x, y)| **x != EMPTY || **y != EMPTY).count();
    changed as f64 / shown.max(1) as f64
}

/// A picture of a place on the board for a person or an AI to look at: copper of the layer,
/// the net picked out, as a PNG of `px` pixels per millimetre. North is up, as KiCad shows it.
pub fn png(b: &Board, at: Pt, radius: f64, layer: usize, net: usize, px: f64) -> Vec<u8> {
    let side = ((2.0 * radius * px).ceil() as usize).max(8);
    let near = Near::new(b);
    let ids = near.around(at, radius * std::f64::consts::SQRT_2 + 0.1);
    let all = b.all_layers();
    let bit = 1u32 << layer;
    let mut rgb = vec![0u8; side * side * 3];
    let put = |rgb: &mut [u8], k: usize, c: u32| {
        rgb[k * 3] = (c >> 16) as u8;
        rgb[k * 3 + 1] = (c >> 8) as u8;
        rgb[k * 3 + 2] = c as u8;
    };
    for y in 0..side {
        for x in 0..side {
            let p = at + Pt::new((x as f64 + 0.5) / px - radius, (y as f64 + 0.5) / px - radius);
            let mut c = 0x0b0e14u32;
            // Other layers dim beneath, then pads, the layer's tracks, vias on top.
            for &id in ids.iter().filter(|id| *id & (PAD_BIT | VIA_BIT) == 0) {
                let t = &b.tracks[id as usize];
                if t.layer != layer && dist_pt_seg(p, t.a, t.b) <= t.width / 2.0 {
                    c = 0x1f3354;
                }
            }
            for &id in ids.iter().filter(|id| *id & PAD_BIT != 0) {
                let pad = &near.pads[(id & !PAD_BIT) as usize];
                let layers = if pad.kind == PadKind::Smd { pad.layers } else { all };
                if pad.shape.sdf(p) <= 0.0 {
                    c = if pad.kind == PadKind::NpThru {
                        0x000000
                    } else if layers & bit == 0 {
                        0x2a3650
                    } else if pad.net == net && net != NO_NET {
                        0xffd166
                    } else {
                        0xc9a227
                    };
                    if pad.kind != PadKind::Smd && pad.shape.c.dist(p) <= pad.drill / 2.0 {
                        c = 0x000000;
                    }
                }
            }
            for &id in ids.iter().filter(|id| *id & (PAD_BIT | VIA_BIT) == 0) {
                let t = &b.tracks[id as usize];
                if t.layer == layer && dist_pt_seg(p, t.a, t.b) <= t.width / 2.0 {
                    c = if t.net == net && net != NO_NET { 0xff9f1c } else { 0xb8742a };
                }
            }
            for &id in ids.iter().filter(|id| *id & VIA_BIT != 0) {
                let v = &b.vias[(id & !VIA_BIT) as usize];
                let d = v.pos.dist(p);
                if d <= v.dia / 2.0 {
                    c = if d <= v.drill / 2.0 {
                        0x000000
                    } else if v.net == net && net != NO_NET {
                        0xf2f2f2
                    } else {
                        0x9aa0a6
                    };
                }
            }
            // A cross at the middle, and a tick every millimetre along the rim.
            let (dx, dy) = (p.x - at.x, p.y - at.y);
            let tick = |v: f64| (v - v.round()).abs() * px < 0.5;
            if (dx.abs() * px < 0.5 && dy.abs() < 0.3) || (dy.abs() * px < 0.5 && dx.abs() < 0.3) || ((y < 4 || y + 4 >= side) && tick(p.x)) || ((x < 4 || x + 4 >= side) && tick(p.y)) {
                c = 0x38d9f5;
            }
            put(&mut rgb, y * side + x, c);
        }
    }
    png_rgb(side, side, &rgb)
}

/// An RGB picture as a PNG file, its data stored without compression.
pub fn png_rgb(w: usize, h: usize, rgb: &[u8]) -> Vec<u8> {
    let mut table = [0u32; 256];
    for (i, t) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *t = c;
    }
    let crc = |data: &[u8]| !data.iter().fold(!0u32, |c, &b| table[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8));
    let mut raw = Vec::with_capacity(h * (w * 3 + 1));
    for y in 0..h {
        raw.push(0);
        raw.extend_from_slice(&rgb[y * w * 3..(y + 1) * w * 3]);
    }
    let mut z = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, c) in chunks.iter().enumerate() {
        z.push(if i + 1 == chunks.len() { 1 } else { 0 });
        z.extend_from_slice(&(c.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        z.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut chunk = |kind: &[u8], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc(&body).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    out
}
