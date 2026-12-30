// SPDX-License-Identifier: Apache-2.0
//! A box for the board. The box itself is not made here: whoever designs it (a person, or their
//! assistant with a solid modeller) gets from this module what the board asks of a box, in one
//! frame of coordinates, and gets a drawn box checked against the board: is it a closed solid,
//! does the board with its parts go in, which connectors can be reached, how thin is it.
//!
//! The frame: x to the right, y away from the viewer, z up. The origin is the near left corner of
//! the board's outline at the board's bottom face, with the front side of the board up. KiCad's y
//! grows towards the viewer, so y is turned here: a box drawn in KiCad's own coordinates would be
//! the mirror image of the one wanted.

use crate::board::{Board, PadKind, Part};
use crate::geom::{dist_pt_seg, point_in_poly, poly_sdf, Aabb, Pt};
use crate::json::Json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Where a part's height comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeightFrom {
    /// The footprint's 3D model.
    Model,
    /// A field `Height` on the part, in millimetres.
    Field,
    /// The kind and size of the part: a guess, to be replaced before it decides anything.
    Guess,
}

impl HeightFrom {
    pub fn name(self) -> &'static str {
        match self {
            HeightFrom::Model => "model",
            HeightFrom::Field => "field",
            HeightFrom::Guess => "guess",
        }
    }
}

#[derive(Clone, Debug)]
pub struct PartFact {
    /// Index of the part on the board.
    pub part: usize,
    pub refdes: String,
    pub value: String,
    pub footprint: String,
    pub back: bool,
    /// What the part looks like to a box: connector, switch, led, display, antenna, battery,
    /// sound, hole, mark, or nothing. A sign read from names, not a verdict.
    pub kind: &'static str,
    /// The body on the board, four corners in turn.
    pub corners: [Pt; 4],
    /// From where to where the body stands, z of the frame.
    pub z: (f64, f64),
    /// The body's shape by height, from the faces of its 3D model: a switch with a thin shaft is
    /// wide below and thin above. Empty when the faces are not known: the body is then the box of
    /// `corners` and `z`.
    pub slices: Vec<Slice>,
    /// How far the body stands out from its side of the board.
    pub height: f64,
    pub from: HeightFrom,
    /// The body's outline on the board is that of its 3D model. Without a model it is the
    /// footprint's courtyard, which is drawn larger than the body.
    pub exact: bool,
    /// The part's footprint says it stands upright: a connector plugged from above.
    pub upright: bool,
    /// The body against the board's edge: positive is how far it hangs over, negative how far
    /// inside it stays.
    pub reach: f64,
    /// Outward direction of the edge the body is nearest to.
    pub normal: Pt,
}

impl PartFact {
    pub fn center(&self) -> Pt {
        (self.corners[0] + self.corners[2]) * 0.5
    }

    /// The edge the part looks out of, when that edge runs along an axis.
    pub fn faces(&self) -> &'static str {
        let n = self.normal;
        if n.x < -0.94 {
            "left"
        } else if n.x > 0.94 {
            "right"
        } else if n.y < -0.94 {
            "front"
        } else if n.y > 0.94 {
            "back"
        } else {
            ""
        }
    }

    fn bounds(&self) -> Aabb {
        let mut b = Aabb::empty();
        for c in self.corners {
            b.add(c);
        }
        b
    }
}

/// The outline of a body between two heights: the convex shape around all of it there.
#[derive(Clone, Debug)]
pub struct Slice {
    pub z: (f64, f64),
    pub ring: Vec<Pt>,
}

#[derive(Clone, Debug)]
pub struct Hole {
    pub refdes: String,
    pub at: Pt,
    pub drill: f64,
    pub plated: bool,
    /// A hole meant for a screw, by its footprint.
    pub mounting: bool,
}

#[derive(Clone, Debug)]
pub struct Facts {
    /// The KiCad point that is the frame's origin.
    pub origin: Pt,
    /// The outline, counter-clockwise.
    pub outline: Vec<Pt>,
    pub cutouts: Vec<Vec<Pt>>,
    /// False when the board's edge is not one closed line: the outline is then the box around
    /// what there is.
    pub closed: bool,
    pub size: (f64, f64),
    /// Radius of the corners when the outline is a rectangle with rounded corners; 0 for a plain
    /// rectangle; None for any other shape.
    pub corner_radius: Option<f64>,
    pub thickness: f64,
    pub holes: Vec<Hole>,
    pub parts: Vec<PartFact>,
    /// A part on the front has pins through the board: they stand out of the back.
    pub pins_through: bool,
}

/// A part comes into a box's reckoning as "at the edge" when its body is this near to it, mm.
pub const NEAR: f64 = 2.0;

// ---------------------------------------------------------------------------------------------
// Heights from 3D models

/// Where KiCad keeps the 3D models of its libraries.
pub fn model_dir() -> Option<PathBuf> {
    let mut tries: Vec<PathBuf> = Vec::new();
    for v in ["KICAD10_3DMODEL_DIR", "KICAD9_3DMODEL_DIR", "KICAD8_3DMODEL_DIR", "KISYS3DMOD"] {
        if let Ok(d) = std::env::var(v) {
            tries.push(d.into());
        }
    }
    tries.push("/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels".into());
    tries.push("/usr/share/kicad/3dmodels".into());
    for v in ["9.0", "10.0", "8.0"] {
        tries.push(format!("C:\\Program Files\\KiCad\\{v}\\share\\kicad\\3dmodels").into());
    }
    tries.into_iter().find(|d| d.is_dir())
}

/// The file a footprint's model path names, with the library variables filled in.
pub fn model_file(path: &str, project: &Path) -> Option<PathBuf> {
    // A relative project folder would be joined twice: once for ${KIPRJMOD}, once as the base.
    let project = &crate::import::project_dir(project);
    let mut resolved = String::new();
    let mut rest = path;
    while let Some(i) = rest.find("${") {
        resolved.push_str(&rest[..i]);
        let j = rest[i..].find('}')?;
        let var = &rest[i + 2..i + j];
        let val = if var == "KIPRJMOD" {
            project.to_string_lossy().to_string()
        } else if var.ends_with("3DMODEL_DIR") || var == "KISYS3DMOD" {
            model_dir()?.to_string_lossy().to_string()
        } else {
            std::env::var(var).ok()?
        };
        resolved.push_str(&val);
        rest = &rest[i + j + 1..];
    }
    resolved.push_str(rest);
    let file = PathBuf::from(resolved);
    Some(if file.is_absolute() { file } else { project.join(file) })
}

/// A box in space: its least and its greatest corner.
pub type Span = ([f64; 3], [f64; 3]);

/// The box around every point of a VRML model, in the file's own units. KiCad's libraries carry a
/// VRML file beside each STEP file, flat lists of points without transforms, which is all that is
/// read here.
fn vrml_box(text: &str) -> Option<Span> {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    each_vrml_point(text, &mut |v| {
        for k in 0..3 {
            lo[k] = lo[k].min(v[k]);
            hi[k] = hi[k].max(v[k]);
        }
    })?;
    lo[0].is_finite().then_some((lo, hi))
}

/// Every point of a VRML model, in the file's own units; None when a number cannot be read.
fn each_vrml_point(text: &str, each: &mut dyn FnMut([f64; 3])) -> Option<()> {
    let mut rest = text;
    while let Some(i) = rest.find("point") {
        rest = &rest[i + 5..];
        let Some(open) = rest.find('[') else { break };
        if !rest[..open].trim().is_empty() {
            continue;
        }
        let Some(close) = rest[open..].find(']') else { break };
        let nums = rest[open + 1..open + close].split(|c: char| c.is_whitespace() || c == ',').filter(|s| !s.is_empty()).map(|s| s.parse::<f64>());
        let mut at = [0.0; 3];
        for (k, v) in nums.enumerate() {
            at[k % 3] = v.ok()?;
            if k % 3 == 2 {
                each(at);
            }
        }
        rest = &rest[open + close..];
    }
    Some(())
}

/// Every triangle of a VRML model, in the file's own units; None when a face cannot be read or a
/// list of points has no faces of its own beside it.
fn vrml_faces(text: &str) -> Option<Vec<[V; 3]>> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("point") {
        rest = &rest[i + 5..];
        let open = rest.find('[')?;
        if !rest[..open].trim().is_empty() {
            continue;
        }
        let close = open + rest[open..].find(']')?;
        let nums = rest[open + 1..close].split(|c: char| c.is_whitespace() || c == ',').filter(|s| !s.is_empty()).map(|s| s.parse::<f64>().ok()).collect::<Option<Vec<f64>>>()?;
        let pts: Vec<V> = nums.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
        rest = &rest[close..];
        let faces = rest.find("coordIndex")?;
        if rest.find("point").is_some_and(|p| p < faces) {
            return None;
        }
        rest = &rest[faces..];
        let (open, close) = (rest.find('[')?, rest.find(']')?);
        let ids = rest.get(open + 1..close)?.split(|c: char| c.is_whitespace() || c == ',').filter(|s| !s.is_empty()).map(|s| s.parse::<i64>().ok()).collect::<Option<Vec<i64>>>()?;
        for face in ids.split(|i| *i < 0) {
            for k in 2..face.len() {
                let at = |i: i64| pts.get(i as usize).copied();
                out.push([at(face[0])?, at(face[k - 1])?, at(face[k])?]);
            }
        }
        rest = &rest[close..];
    }
    (!out.is_empty()).then_some(out)
}

/// The convex shape around some points, corners in turn.
fn hull(pts: &[Pt]) -> Vec<Pt> {
    let mut p = pts.to_vec();
    p.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    p.dedup_by(|a, b| a.dist(*b) < 1e-6);
    if p.len() < 3 {
        return p;
    }
    let mut out: Vec<Pt> = Vec::new();
    for pass in 0..2 {
        let start = out.len();
        for q in &p {
            while out.len() >= start + 2 && (out[out.len() - 1] - out[out.len() - 2]).cross(*q - out[out.len() - 1]) <= 1e-9 {
                out.pop();
            }
            out.push(*q);
        }
        out.pop();
        if pass == 0 {
            p.reverse();
        }
    }
    out
}

/// Heights nearer each other than this are one, mm.
const LEVEL: f64 = 0.05;
/// No more slices than this to a part.
const SLICES: usize = 48;

/// The shape of a body by height, x and y as given. Cut at the heights where the body has corners:
/// between two of them its outline changes evenly, if at all.
fn slices(tris: &[[V; 3]]) -> Vec<Slice> {
    let mut levels: Vec<f64> = tris.iter().flatten().map(|p| p[2]).collect();
    levels.sort_by(f64::total_cmp);
    levels.dedup_by(|b, a| *b - *a < LEVEL);
    let mut feel: Vec<Vec<Pt>> = vec![Vec::new(); levels.len().saturating_sub(1)];
    for t in tris {
        let (lo, hi) = t.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p[2]), b.max(p[2])));
        let first = levels.partition_point(|l| *l <= lo).saturating_sub(1);
        for k in first..feel.len() {
            let (a, b) = (levels[k], levels[k + 1]);
            if a > hi {
                break;
            }
            // What ends a hair over the lower height belongs to the slice under it.
            feel[k].extend(clip_z(t, a + LEVEL.min((b - a) / 2.0), b - 1e-3).iter().map(|p| Pt::new(p[0], p[1])));
        }
    }
    let bounds = |r: &[Pt]| {
        let mut b = Aabb::empty();
        r.iter().for_each(|p| b.add(*p));
        b
    };
    let mut out: Vec<Slice> = Vec::new();
    for (k, pts) in feel.iter().enumerate() {
        let ring = hull(pts);
        if ring.len() < 3 {
            continue;
        }
        let z = (levels[k], levels[k + 1]);
        if let Some(l) = out.last_mut().filter(|l| (l.z.1 - z.0).abs() < 1e-9) {
            let (a, b) = (bounds(&l.ring), bounds(&ring));
            if a.lo.dist(b.lo) < LEVEL && a.hi.dist(b.hi) < LEVEL && (area(&l.ring).abs() - area(&ring).abs()).abs() < LEVEL * (a.w() + a.h()) {
                *l = Slice { z: (l.z.0, z.1), ring: hull(&[l.ring.as_slice(), &ring].concat()) };
                continue;
            }
        }
        out.push(Slice { z, ring });
    }
    // Too many, a rounded body: the thinnest go together with the one over them.
    while out.len() > SLICES {
        let k = (0..out.len() - 1).min_by(|&a, &b| (out[a + 1].z.1 - out[a].z.0).total_cmp(&(out[b + 1].z.1 - out[b].z.0))).unwrap();
        let up = out.remove(k + 1);
        out[k] = Slice { z: (out[k].z.0, up.z.1), ring: hull(&[out[k].ring.as_slice(), &up.ring].concat()) };
    }
    out
}

/// The shape of a part's 3D model by height, in the part's own frame as [`model_box`] has it.
/// Models are read once for each way they are turned and scaled.
fn model_slices(part: &Part, project: &Path, seen: &mut HashMap<String, Vec<Slice>>) -> Vec<Slice> {
    let Some(m) = part.model.as_ref() else { return Vec::new() };
    let Some(file) = crate::models::drawable(&m.path, project) else { return Vec::new() };
    let own = seen.entry(format!("{} {:?} {:?}", file.display(), m.scale, m.rotate)).or_insert_with(|| {
        let Some(mut tris) = std::fs::read_to_string(&file).ok().and_then(|t| vrml_faces(&t)) else { return Vec::new() };
        for v in tris.iter_mut().flatten() {
            *v = [0, 1, 2].map(|i| v[i] * 2.54 * m.scale[i]);
            for axis in 0..3 {
                *v = turn(*v, axis, -m.rotate[axis]);
            }
        }
        slices(&tris)
    });
    let place = |p: &Pt| {
        let (x, y) = (p.x + m.offset[0], p.y + m.offset[1]);
        if part.back { Pt::new(x, y) } else { Pt::new(x, -y) }
    };
    own.iter().map(|s| Slice { z: (s.z.0 + m.offset[2], s.z.1 + m.offset[2]), ring: s.ring.iter().map(place).collect() }).collect()
}

/// Turn about one axis by `deg`, counter-clockwise seen from the axis' tip.
pub(crate) fn turn(v: [f64; 3], axis: usize, deg: f64) -> [f64; 3] {
    let (s, c) = deg.to_radians().sin_cos();
    let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
    let mut r = v;
    r[a] = v[a] * c - v[b] * s;
    r[b] = v[a] * s + v[b] * c;
    r
}

/// Every point of a part's 3D model in mm, scaled and turned as the footprint says but not moved,
/// in the model's axes (y away from the viewer, z up).
pub fn model_points(part: &Part, project: &Path) -> Option<Vec<[f64; 3]>> {
    let m = part.model.as_ref()?;
    let text = std::fs::read_to_string(crate::models::drawable(&m.path, project)?).ok()?;
    let mut out = Vec::new();
    each_vrml_point(&text, &mut |p| {
        let mut v = [0, 1, 2].map(|i| p[i] * 2.54 * m.scale[i]);
        for axis in 0..3 {
            v = turn(v, axis, -m.rotate[axis]);
        }
        out.push(v);
    })?;
    (!out.is_empty()).then_some(out)
}

/// The box a part's 3D model takes in the part's own frame (KiCad's, y towards the viewer), and
/// its height range over the face the part stands on. None when there is no model to read.
pub fn model_box(part: &Part, project: &Path, seen: &mut HashMap<PathBuf, Option<Span>>) -> Option<(Aabb, f64, f64)> {
    let m = part.model.as_ref()?;
    let file = crate::models::drawable(&m.path, project)?;
    let (lo, hi) = (*seen.entry(file.clone()).or_insert_with(|| std::fs::read_to_string(&file).ok().and_then(|t| vrml_box(&t))))?;
    let mut body = Aabb::empty();
    let (mut z0, mut z1) = (f64::INFINITY, f64::NEG_INFINITY);
    for k in 0..8 {
        // A VRML unit is a tenth of an inch. The model is scaled, turned about x, y and z in
        // that order (KiCad counts those angles clockwise) and moved, as KiCad's viewer does.
        let mut v = [0, 1, 2].map(|i| if k >> i & 1 == 0 { lo[i] } else { hi[i] } * 2.54 * m.scale[i]);
        for axis in 0..3 {
            v = turn(v, axis, -m.rotate[axis]);
        }
        let v = [v[0] + m.offset[0], v[1] + m.offset[1], v[2] + m.offset[2]];
        // The model's y points away from the viewer. A part on the back is the model turned
        // over about its x axis.
        body.add(if part.back { Pt::new(v[0], v[1]) } else { Pt::new(v[0], -v[1]) });
        z0 = z0.min(v[2]);
        z1 = z1.max(v[2]);
    }
    Some((body, z0, z1))
}

fn prefix(part: &Part) -> String {
    crate::names::prefix(&part.refdes)
}

/// A height for a part without a model, from what its reference says it is and how large it is.
fn guessed_height(part: &Part) -> f64 {
    let p = prefix(part);
    let small = part.body.w().min(part.body.h());
    let smd = !part.is_through();
    let starts = |list: &[&str]| list.iter().any(|s| p.starts_with(s));
    if part.pads.is_empty() || ["H", "MH", "FID", "TP", "LOGO", "G", "REF"].contains(&p.as_str()) {
        0.0
    } else if p == "C" {
        if smd {
            (small * 0.6).min(1.2)
        } else {
            (small * 1.1).min(11.0)
        }
    } else if p == "R" {
        (small * 0.4).min(0.6)
    } else if p == "L" || p == "FB" {
        (small * 0.7).min(3.0)
    } else if p == "D" || p == "LED" {
        (small * 0.6).min(1.2)
    } else if ["Y", "X", "XTAL"].contains(&p.as_str()) {
        (small * 0.5).min(3.5)
    } else if starts(&["J", "P", "CN", "CON", "USB", "K", "RL", "PWR", "AUX", "SW", "S", "BT"]) {
        if smd {
            (small * 0.6).clamp(1.5, 4.0)
        } else {
            (small * 0.9).clamp(4.0, 12.0)
        }
    } else {
        (small * 0.22).clamp(0.8, 2.6)
    }
}

/// What a part looks like to a box, from its reference, footprint and value.
fn kind(part: &Part) -> &'static str {
    let p = prefix(part);
    let words = format!("{} {}", part.footprint, part.value).to_lowercase();
    let has = |list: &[&str]| list.iter().any(|w| words.contains(w));
    let is = |list: &[&str]| list.contains(&p.as_str());
    if has(&["mountinghole", "mounting_hole"]) || (is(&["H", "MH"]) && part.pads.iter().all(|d| d.drill > 0.0)) {
        "hole"
    } else if is(&["FID", "TP", "LOGO", "G", "REF"]) || has(&["fiducial", "testpoint"]) || part.pads.is_empty() {
        "mark"
    } else if is(&["DS", "LCD", "DISP", "OLED"]) || has(&["display", "oled", "lcd"]) {
        "display"
    } else if is(&["LED"]) || (p == "D" && has(&["led"])) {
        "led"
    } else if is(&["SW", "S", "BTN", "KEY"]) || has(&["button", "switch"]) {
        "switch"
    } else if is(&["ANT", "AE"]) || has(&["antenna"]) {
        "antenna"
    } else if is(&["BT", "BAT"]) || has(&["battery"]) {
        "battery"
    } else if is(&["BZ", "LS", "MK", "SP"]) || has(&["buzzer", "speaker", "microphone"]) {
        "sound"
    } else if is(&["J", "P", "CN", "CON", "X", "USB"]) || ["connector", "pinheader", "pinsocket", "terminalblock", "jack"].iter().any(|w| part.footprint.to_lowercase().contains(w)) {
        "connector"
    } else {
        ""
    }
}

// ---------------------------------------------------------------------------------------------
// The outline

/// Closed lines made of the outline's segments, and how many loose ends were left over.
pub(crate) fn loops(edges: &[(Pt, Pt)]) -> (Vec<Vec<Pt>>, usize) {
    // Ends that should meet may differ in the last digits: an arc's end is computed.
    const TOL: f64 = 0.005;
    let cell = |p: Pt| ((p.x / TOL).floor() as i64, (p.y / TOL).floor() as i64);
    let mut at: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let edges: Vec<(Pt, Pt)> = edges.iter().copied().filter(|(a, b)| a.dist(*b) > TOL).collect();
    for (i, (a, b)) in edges.iter().enumerate() {
        at.entry(cell(*a)).or_default().push(i);
        at.entry(cell(*b)).or_default().push(i);
    }
    let mut used = vec![false; edges.len()];
    let next = |p: Pt, used: &[bool]| {
        let (cx, cy) = cell(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &i in at.get(&(cx + dx, cy + dy)).map(|v| v.as_slice()).unwrap_or(&[]) {
                    if !used[i] && (edges[i].0.dist(p) <= TOL || edges[i].1.dist(p) <= TOL) {
                        return Some(i);
                    }
                }
            }
        }
        None
    };
    let (mut rings, mut loose) = (Vec::new(), 0);
    for start in 0..edges.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let mut ring = vec![edges[start].0, edges[start].1];
        loop {
            let end = *ring.last().unwrap();
            if ring.len() > 2 && end.dist(ring[0]) <= TOL {
                ring.pop();
                rings.push(ring);
                break;
            }
            let Some(i) = next(end, &used) else {
                loose += 1;
                break;
            };
            used[i] = true;
            ring.push(if edges[i].0.dist(end) <= TOL { edges[i].1 } else { edges[i].0 });
        }
    }
    (rings, loose)
}

fn area(ring: &[Pt]) -> f64 {
    (0..ring.len()).map(|i| ring[i].cross(ring[(i + 1) % ring.len()])).sum::<f64>() / 2.0
}

/// Points that lie on the line between their neighbours say nothing: take them out.
fn tidy(ring: &mut Vec<Pt>) {
    let mut i = 0;
    while ring.len() > 3 && i < ring.len() {
        let n = ring.len();
        let (a, b, c) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
        if dist_pt_seg(b, a, c) < 1e-6 {
            ring.remove(i);
        } else {
            i += 1;
        }
    }
}

/// Is the ring a rectangle along the axes with all four corners rounded alike? The radius if so.
pub(crate) fn rounded(ring: &[Pt], w: f64, h: f64) -> Option<f64> {
    // Drawings are not exact: a line and the arc that continues it may miss by some micrometres.
    const TOL: f64 = 0.02;
    if w * h - area(ring).abs() < 1e-6 {
        return Some(0.0);
    }
    // The straight part of the right-hand edge begins where the corner's arc ends.
    let r = ring.iter().filter(|p| p.x > w - TOL / 2.0).map(|p| p.y).fold(f64::INFINITY, f64::min);
    let r = (r * 100.0).round() / 100.0;
    let on = |p: &Pt| {
        let q = Pt::new((p.x - w / 2.0).abs() - (w / 2.0 - r), (p.y - h / 2.0).abs() - (h / 2.0 - r));
        (q.x.max(0.0).hypot(q.y.max(0.0)) + q.x.max(q.y).min(0.0) - r).abs() < TOL
    };
    // Four arcs and no more: a notch in a straight edge is not a rounded rectangle.
    let cut = (4.0 - std::f64::consts::PI) * r * r;
    (r > 0.0 && r * 2.0 <= w.min(h) + TOL && ring.iter().all(on) && (w * h - area(ring).abs() - cut).abs() < 0.05 * cut + 0.05).then_some(r)
}

// ---------------------------------------------------------------------------------------------
// The facts

/// Thickness of the finished board as its file gives it.
pub fn board_thickness(doc: &crate::kicad::Doc) -> f64 {
    doc.root.child("general").and_then(|g| g.child("thickness")).and_then(|t| t.f64(1)).filter(|t| *t > 0.0).unwrap_or(1.6)
}

/// What the board asks of a box around it. `project` is the folder the board file is in, where
/// its own 3D models are looked for.
pub fn facts(board: &Board, thickness: f64, project: &Path) -> Facts {
    let (rings, loose) = loops(&board.edges);
    let mut rings: Vec<Vec<Pt>> = rings.into_iter().filter(|r| r.len() >= 3).collect();
    rings.sort_by(|a, b| area(b).abs().total_cmp(&area(a).abs()));
    let closed = !rings.is_empty() && loose == 0;
    let bb = board.bbox();
    if rings.is_empty() {
        rings.push(vec![bb.lo, Pt::new(bb.hi.x, bb.lo.y), bb.hi, Pt::new(bb.lo.x, bb.hi.y)]);
    }
    let mut frame_box = Aabb::empty();
    for p in &rings[0] {
        frame_box.add(*p);
    }
    let origin = Pt::new(frame_box.lo.x, frame_box.hi.y);
    let to = |p: Pt| Pt::new(p.x - origin.x, origin.y - p.y);
    let mut rings: Vec<Vec<Pt>> = rings
        .into_iter()
        .map(|r| {
            let mut r: Vec<Pt> = r.into_iter().map(to).collect();
            if area(&r) < 0.0 {
                r.reverse();
            }
            tidy(&mut r);
            r
        })
        .collect();
    let outline = rings.remove(0);
    let cutouts: Vec<Vec<Pt>> = rings.into_iter().filter(|r| point_in_poly(r[0], &outline)).collect();
    let size = (frame_box.w(), frame_box.h());

    let mut holes = Vec::new();
    let mut parts = Vec::new();
    let mut seen = HashMap::new();
    let mut shapes = HashMap::new();
    // Heights come from the models: STEP models are made drawable first (once, kept in a cache).
    let _ = crate::models::prepare(board, project);
    for (i, part) in board.parts.iter().enumerate() {
        let kind = kind(part);
        // A mounting hole may stand in a ring of small vias: the screw's hole is the largest.
        let screw = part.pads.iter().map(|d| d.drill).fold(0.0, f64::max);
        for pad in part.pads.iter().filter(|d| d.drill > 0.0 && (kind == "hole" || d.kind == PadKind::NpThru)) {
            holes.push(Hole { refdes: part.refdes.clone(), at: to(part.to_abs(pad.pos)), drill: pad.drill, plated: pad.kind == PadKind::Thru, mounting: kind == "hole" && pad.drill == screw });
        }
        let model = model_box(part, project, &mut seen);
        let field = part.field("Height").and_then(|v| v.trim().trim_end_matches("mm").trim().parse::<f64>().ok()).filter(|v| *v >= 0.0);
        let exact = model.is_some();
        let (body, lo, hi, from) = match (field, model) {
            (Some(h), m) => (m.map(|m| m.0).unwrap_or(part.body), m.map(|m| m.1).unwrap_or(0.0).min(0.0), h, HeightFrom::Field),
            (None, Some((body, lo, hi))) => (body, lo, hi, HeightFrom::Model),
            (None, None) => (part.body, 0.0, guessed_height(part), HeightFrom::Guess),
        };
        let corners = [body.lo, Pt::new(body.hi.x, body.lo.y), body.hi, Pt::new(body.lo.x, body.hi.y)].map(|c| to(part.to_abs(c)));
        // Turning y over turns the corners' sense too; nothing below depends on it.
        let z = if part.back { (-hi, -lo) } else { (thickness + lo, thickness + hi) };
        // A height told in a field is over the model's: the model's shape says nothing then.
        let slices = if from == HeightFrom::Model { model_slices(part, project, &mut shapes) } else { Vec::new() };
        let slices = slices
            .into_iter()
            .map(|s| Slice { z: if part.back { (-s.z.1, -s.z.0) } else { (thickness + s.z.0, thickness + s.z.1) }, ring: hull(&s.ring.iter().map(|c| to(part.to_abs(*c))).collect::<Vec<_>>()) })
            .collect();
        // The body against the edge, felt at its corners and the middles of its sides.
        let feel: Vec<Pt> = (0..4).flat_map(|k| [corners[k], (corners[k] + corners[(k + 1) % 4]) * 0.5]).collect();
        let (reach, far) = feel.iter().map(|p| (poly_sdf(*p, &outline), *p)).fold((f64::NEG_INFINITY, feel[0]), |m, v| if v.0 > m.0 { v } else { m });
        let n = outline.len();
        let nearest = (0..n).map(|k| (dist_pt_seg(far, outline[k], outline[(k + 1) % n]), k)).fold((f64::INFINITY, 0), |m, v| if v.0 < m.0 { v } else { m }).1;
        let along = outline[(nearest + 1) % n] - outline[nearest];
        let normal = Pt::new(along.y, -along.x) * (1.0 / along.len().max(1e-9));
        parts.push(PartFact { part: i, refdes: part.refdes.clone(), value: part.value.clone(), footprint: part.footprint.clone(), back: part.back, kind, corners, z, slices, height: hi.max(0.0), from, exact, upright: part.footprint.to_lowercase().contains("vertical"), reach, normal });
    }
    let pins_through = board.parts.iter().any(|p| !p.back && p.pads.iter().any(|d| d.kind == PadKind::Thru) && kind(p) != "hole");
    Facts { origin, corner_radius: if closed { rounded(&outline, size.0, size.1) } else { None }, outline, cutouts, closed, size, thickness, holes, parts, pins_through }
}

fn n(v: f64) -> Json {
    Json::Num((v * 1e3).round() / 1e3)
}

fn xy(p: Pt) -> Json {
    Json::Arr(vec![n(p.x), n(p.y)])
}

impl Facts {
    /// The tallest part of a side that stands out of it at all.
    pub fn tallest(&self, back: bool) -> Option<&PartFact> {
        self.parts.iter().filter(|p| p.back == back && p.height > 0.0).max_by(|a, b| a.height.total_cmp(&b.height))
    }

    /// The parts a box has to know one by one: connectors, what is there for the hand, the eye or
    /// the ear, and whatever hangs over the edge.
    pub fn notable(&self, p: &PartFact) -> bool {
        match p.kind {
            "hole" | "mark" => false,
            // Any other part only when it hangs over the edge: a wall has to make way for it.
            "" => p.reach > 0.0,
            _ => true,
        }
    }

    pub fn to_json(&self) -> Json {
        let tall = |back: bool| match self.tallest(back) {
            Some(p) => Json::obj(vec![("ref", p.refdes.as_str().into()), ("height", n(p.height)), ("from", p.from.name().into())]),
            None => Json::Null,
        };
        Json::obj(vec![
            (
                "frame",
                Json::obj(vec![
                    ("x", "to the right".into()),
                    ("y", "away from the viewer (KiCad's y turned over)".into()),
                    ("z", "up; 0 is the bottom face of the board, the front side is up".into()),
                    ("origin_in_kicad", xy(self.origin)),
                ]),
            ),
            (
                "board",
                Json::obj(vec![
                    ("size", Json::Arr(vec![n(self.size.0), n(self.size.1)])),
                    ("thickness", n(self.thickness)),
                    ("closed", self.closed.into()),
                    ("corner_radius", self.corner_radius.map(n).unwrap_or(Json::Null)),
                    ("outline", Json::Arr(self.outline.iter().map(|p| xy(*p)).collect())),
                    ("cutouts", Json::Arr(self.cutouts.iter().map(|r| Json::Arr(r.iter().map(|p| xy(*p)).collect())).collect())),
                ]),
            ),
            (
                "holes",
                Json::Arr(
                    self.holes
                        .iter()
                        .map(|h| Json::obj(vec![("ref", h.refdes.as_str().into()), ("at", xy(h.at)), ("drill", n(h.drill)), ("plated", h.plated.into()), ("mounting", h.mounting.into())]))
                        .collect(),
                ),
            ),
            ("tallest", Json::obj(vec![("front", tall(false)), ("back", tall(true)), ("pins_through", self.pins_through.into())])),
            (
                "parts",
                Json::Arr(
                    self.parts
                        .iter()
                        .map(|p| {
                            let b = p.bounds();
                            Json::obj(vec![
                                ("ref", p.refdes.as_str().into()),
                                ("value", p.value.as_str().into()),
                                ("footprint", p.footprint.as_str().into()),
                                ("side", if p.back { "back" } else { "front" }.into()),
                                ("kind", p.kind.into()),
                                ("notable", self.notable(p).into()),
                                ("corners", Json::Arr(p.corners.iter().map(|c| xy(*c)).collect())),
                                ("x", Json::Arr(vec![n(b.lo.x), n(b.hi.x)])),
                                ("y", Json::Arr(vec![n(b.lo.y), n(b.hi.y)])),
                                ("z", Json::Arr(vec![n(p.z.0), n(p.z.1)])),
                                ("height", n(p.height)),
                                ("height_from", p.from.name().into()),
                                ("outline_from", if p.exact { "model" } else { "courtyard" }.into()),
                                ("upright", p.upright.into()),
                                ("reach", n(p.reach)),
                                ("faces", if p.reach > -NEAR { p.faces() } else { "" }.into()),
                                ("normal", xy(p.normal)),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])
    }
}

// ---------------------------------------------------------------------------------------------
// Checking a drawn box

type V = [f64; 3];

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn along(o: V, d: V, t: f64) -> V {
    [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t]
}

/// A solid as its surface: triangles, counter-clockwise seen from outside.
#[derive(Clone, Debug)]
pub struct Mesh {
    pub name: String,
    pub tris: Vec<[V; 3]>,
}

/// Read an STL file, binary or text.
pub fn read_stl(path: &Path) -> Result<Mesh, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let name = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    let mut tris = Vec::new();
    let count = if data.len() >= 84 { u32::from_le_bytes([data[80], data[81], data[82], data[83]]) as usize } else { usize::MAX };
    if data.len() >= 84 && data.len() == 84 + count.saturating_mul(50) {
        for t in data[84..].as_chunks::<50>().0 {
            let f = |i: usize| f32::from_le_bytes([t[i], t[i + 1], t[i + 2], t[i + 3]]) as f64;
            tris.push([0, 1, 2].map(|k| [f(12 + k * 12), f(16 + k * 12), f(20 + k * 12)]));
        }
    } else {
        let text = String::from_utf8_lossy(&data);
        let mut v: Vec<V> = Vec::new();
        for line in text.lines() {
            let mut w = line.split_whitespace();
            if w.next() == Some("vertex") {
                let p: Vec<f64> = w.filter_map(|s| s.parse().ok()).collect();
                if p.len() != 3 {
                    return Err(format!("{name}: a vertex without three numbers"));
                }
                v.push([p[0], p[1], p[2]]);
            }
        }
        if v.is_empty() || !v.len().is_multiple_of(3) {
            return Err(format!("{name}: not an STL file"));
        }
        tris = v.as_chunks::<3>().0.to_vec();
    }
    if tris.is_empty() {
        return Err(format!("{name}: no triangles"));
    }
    Ok(Mesh { name, tris })
}

/// What a mesh is as a solid.
#[derive(Clone, Debug)]
pub struct Solidity {
    pub triangles: usize,
    /// Edges that are not shared by two triangles running opposite ways: holes in the surface.
    pub open_edges: usize,
    /// Volume of each separate piece, mm³, largest first.
    pub shells: Vec<f64>,
    pub lo: V,
    pub hi: V,
}

impl Solidity {
    pub fn volume(&self) -> f64 {
        self.shells.iter().sum()
    }
    pub fn size(&self) -> V {
        sub(self.hi, self.lo)
    }
}

impl Mesh {
    pub fn solidity(&self) -> Solidity {
        // Corners that are the same point to a tenth of a micrometre are one corner.
        let mut ids: HashMap<[i64; 3], u32> = HashMap::new();
        let mut id = |p: V| {
            let next = ids.len() as u32;
            *ids.entry(p.map(|c| (c * 1e4).round() as i64)).or_insert(next)
        };
        let corners: Vec<[u32; 3]> = self.tris.iter().map(|t| [id(t[0]), id(t[1]), id(t[2])]).collect();
        let mut group: Vec<u32> = (0..ids.len() as u32).collect();
        fn top(g: &mut [u32], mut i: u32) -> u32 {
            while g[i as usize] != i {
                g[i as usize] = g[g[i as usize] as usize];
                i = g[i as usize];
            }
            i
        }
        let mut edges: HashMap<(u32, u32), i32> = HashMap::new();
        for c in &corners {
            for k in 0..3 {
                let (a, b) = (c[k], c[(k + 1) % 3]);
                if a == b {
                    continue;
                }
                *edges.entry((a.min(b), a.max(b))).or_insert(0) += if a < b { 1 } else { -1 };
                let (ra, rb) = (top(&mut group, a), top(&mut group, b));
                group[ra as usize] = rb;
            }
        }
        let open_edges = edges.values().map(|v| v.unsigned_abs() as usize).sum();
        let mut vol: HashMap<u32, f64> = HashMap::new();
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for (t, c) in self.tris.iter().zip(&corners) {
            *vol.entry(top(&mut group, c[0])).or_insert(0.0) += dot(t[0], cross(t[1], t[2])) / 6.0;
            for p in t {
                for i in 0..3 {
                    lo[i] = lo[i].min(p[i]);
                    hi[i] = hi[i].max(p[i]);
                }
            }
        }
        let mut shells: Vec<f64> = vol.into_values().collect();
        shells.sort_by(|a, b| b.abs().total_cmp(&a.abs()));
        Solidity { triangles: self.tris.len(), open_edges, shells, lo, hi }
    }

    /// How far along the ray from `o` in direction `d` (a unit vector) the surface is met, nearest
    /// first.
    fn hits(&self, o: V, d: V) -> Vec<f64> {
        let mut v: Vec<f64> = self.tris.iter().filter_map(|t| ray_tri(o, d, t)).collect();
        v.sort_by(|a, b| a.total_cmp(b));
        v
    }

    /// Is the point inside the material? Counted along a ray that runs along no face of a box.
    fn holds(&self, p: V) -> bool {
        let d = [0.0113, 0.0271, 0.99957];
        self.tris.iter().filter(|t| ray_tri(p, d, t).is_some()).count() % 2 == 1
    }

    /// The thinnest place found: from the middle of a face straight in to the other side of the
    /// material, over a sample of the faces. And, apart from it, the thinnest low ridge: what is
    /// left standing between two engraved letters is no wall, and nothing leans on it.
    pub fn thinnest(&self) -> Thin {
        let most = (400_000_000 / self.tris.len().max(1)).clamp(200, 4000);
        let stride = self.tris.len().div_ceil(most).max(1);
        let mut best = Thin::default();
        for t in self.tris.iter().step_by(stride) {
            let nrm = cross(sub(t[1], t[0]), sub(t[2], t[0]));
            let len = dot(nrm, nrm).sqrt();
            // Slivers say nothing of a wall.
            if len < 0.1 {
                continue;
            }
            let d = nrm.map(|c| -c / len);
            let mid = [0, 1, 2].map(|i| (t[0][i] + t[1][i] + t[2][i]) / 3.0);
            let o = along(mid, d, 1e-4);
            if let Some(far) = self.tris.iter().filter_map(|u| ray_tri(o, d, u)).min_by(|a, b| a.total_cmp(b)) {
                if best.wall.is_some_and(|b| far >= b.0) {
                    continue;
                }
                match self.ridge(along(mid, d, far / 2.0), d, far) {
                    Some(high) if best.ridge.is_none_or(|b| far < b.0) => best.ridge = Some((far, high, mid)),
                    Some(_) => {}
                    None => best.wall = Some((far, mid)),
                }
            }
        }
        best
    }

    /// Is the thin place at `m`, `thin` through along `d`, a low ridge on something thick? Then how
    /// high it stands. A ridge has a flat top square to it, in the open, and on the other side,
    /// no deeper than an engraving, it has grown into a body. A thin wall goes on for longer than
    /// that; the bridge between two openings of a lid is open on both sides, or on neither.
    fn ridge(&self, m: V, d: V, thin: f64) -> Option<f64> {
        const LOW: f64 = 1.0;
        const NEAR_BY: f64 = 4.0;
        if thin >= NEAR_BY / 2.0 {
            return None;
        }
        let near: Vec<&[V; 3]> = self.tris.iter().filter(|t| (0..3).all(|i| t.iter().any(|p| p[i] > m[i] - NEAR_BY) && t.iter().any(|p| p[i] < m[i] + NEAR_BY))).collect();
        let hit = |o: V, d: V| near.iter().filter_map(|t| ray_tri(o, d, t).map(|f| (f, *t))).min_by(|a, b| a.0.total_cmp(&b.0));
        // Two directions across `d`, and those between them.
        let least = (0..3).min_by(|&a, &b| d[a].abs().total_cmp(&d[b].abs())).unwrap();
        let mut e = [0.0; 3];
        e[least] = 1.0;
        let unit = |v: V| v.map(|c| c / dot(v, v).sqrt());
        let a = unit(cross(d, e));
        let b = cross(d, a);
        (0..24).find_map(|k| {
            let (s, c) = (k as f64 * std::f64::consts::PI / 12.0).sin_cos();
            let up = [0, 1, 2].map(|i| a[i] * c + b[i] * s);
            let (top, face) = hit(m, up)?;
            let nrm = cross(sub(face[1], face[0]), sub(face[2], face[0]));
            if top > LOW || dot(nrm, up) < 0.97 * dot(nrm, nrm).sqrt() {
                return None;
            }
            let down = up.map(|c| -c);
            let deep = hit(m, down).map_or(NEAR_BY, |h| h.0);
            let mut s = 0.1;
            while top + s <= LOW + 1e-9 && s < deep {
                let q = along(m, down, s);
                let through = [d, d.map(|c| -c)].iter().map(|d| hit(q, *d).map_or(NEAR_BY, |h| h.0)).sum::<f64>();
                if through >= (2.0 * thin).max(1.5) && deep - s > 0.3 {
                    return Some(top + s - 0.1);
                }
                s += 0.1;
            }
            None
        })
    }
}

/// The thin places of a solid: how thin, and where.
#[derive(Clone, Copy, Debug, Default)]
pub struct Thin {
    pub wall: Option<(f64, V)>,
    /// A ridge left standing on something thick: how thin, how high, and where.
    pub ridge: Option<(f64, f64, V)>,
}

/// Where a ray meets a triangle: the distance along it, if in front of the start.
fn ray_tri(o: V, d: V, t: &[V; 3]) -> Option<f64> {
    let (e1, e2) = (sub(t[1], t[0]), sub(t[2], t[0]));
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-12 {
        return None;
    }
    let s = sub(o, t[0]);
    let u = dot(s, p) / det;
    let q = cross(s, e1);
    let v = dot(d, q) / det;
    if u < 0.0 || v < 0.0 || u + v > 1.0 {
        return None;
    }
    let far = dot(e2, q) / det;
    (far > 1e-7).then_some(far)
}

/// What of a triangle is further than `slack` inside the convex outline `ring`, between two heights.
fn inside(t: &[V; 3], ring: &[Pt], z: (f64, f64), slack: f64) -> Vec<V> {
    let mut poly = clip_z(t, z.0, z.1);
    let turn = if area(ring) < 0.0 { -1.0 } else { 1.0 };
    for i in 0..ring.len() {
        let (a, e) = (ring[i], ring[(i + 1) % ring.len()] - ring[i]);
        if e.len() < 1e-9 {
            continue;
        }
        let n = Pt::new(-e.y, e.x) * (turn / e.len());
        let deep = |p: &V| (Pt::new(p[0], p[1]) - a).dot(n) - slack;
        let mut out = Vec::with_capacity(poly.len() + 1);
        for k in 0..poly.len() {
            let (p, q) = (poly[k], poly[(k + 1) % poly.len()]);
            let (dp, dq) = (deep(&p), deep(&q));
            if dp >= 0.0 {
                out.push(p);
            }
            if (dp >= 0.0) != (dq >= 0.0) {
                out.push(along(p, sub(q, p), dp / (dp - dq)));
            }
        }
        poly = out;
        if poly.is_empty() {
            break;
        }
    }
    poly
}

/// Something of the box where the board or a part is.
#[derive(Clone, Debug)]
pub struct Clash {
    /// The part's reference, or "board".
    pub what: String,
    pub mesh: String,
    pub at: V,
    /// False when the part's outline is its courtyard: the box is then inside the courtyard, and
    /// may or may not be where the body is.
    pub certain: bool,
}

/// Whether a part can be reached from outside.
#[derive(Clone, Debug)]
pub struct Way {
    pub refdes: String,
    pub kind: &'static str,
    /// "left", "right", "front", "back" for the way out through a wall, "up" or "down" through
    /// the lid or the floor.
    pub towards: &'static str,
    /// None: nothing in the way. Otherwise how far from the part the box begins, and how much
    /// material there is before the open air.
    pub wall: Option<(f64, f64)>,
}

/// One printed part as a solid.
#[derive(Clone, Debug)]
pub struct Printed {
    pub name: String,
    pub solid: Solidity,
    /// The thinnest places found and where: see [`Mesh::thinnest`].
    pub thin: Thin,
}

#[derive(Clone, Debug)]
pub struct Check {
    pub solids: Vec<Printed>,
    pub clashes: Vec<Clash>,
    pub ways: Vec<Way>,
    /// Least free height over the parts of the front, and under those of the back (or the board
    /// itself): the room, and the part it was measured at. None when nothing is over or under.
    pub over: Option<(f64, String)>,
    pub under: Option<(f64, String)>,
    /// Least room between the board's edge and the box around it, at the board's mid height.
    pub beside: Option<f64>,
}

/// The box must keep this far out of the board and the parts to count as clear of them: less is
/// touching, which a support does.
const SLACK: f64 = 0.05;

/// Check a box, drawn as one or more solids in the frame of [`facts`], against the board.
pub fn check(f: &Facts, meshes: &[Mesh]) -> Check {
    let solids = meshes.iter().map(|m| Printed { name: m.name.clone(), solid: m.solidity(), thin: m.thinnest() }).collect();
    let mut clashes = Vec::new();
    let through: Vec<&Hole> = f.holes.iter().collect();

    // The board: a slab the shape of its outline. Felt at points of every triangle that passes
    // through its thickness, since the outline may be any shape.
    let in_board = |p: Pt| poly_sdf(p, &f.outline) < -2.0 * SLACK && !f.cutouts.iter().any(|c| point_in_poly(p, c)) && !through.iter().any(|h| h.at.dist(p) < h.drill / 2.0);
    for m in meshes {
        'board: for t in &m.tris {
            let piece = clip_z(t, SLACK, f.thickness - SLACK);
            if piece.len() < 3 {
                continue;
            }
            let k = piece.len();
            let mid = piece.iter().fold([0.0; 3], |s, p| [s[0] + p[0] / k as f64, s[1] + p[1] / k as f64, s[2] + p[2] / k as f64]);
            let mut feel = vec![mid];
            for i in 0..k {
                let (a, b) = (piece[i], piece[(i + 1) % k]);
                let steps = (dot(sub(b, a), sub(b, a)).sqrt() / 0.5).ceil().max(1.0) as usize;
                feel.extend((0..steps).map(|s| along(a, sub(b, a), s as f64 / steps as f64)));
            }
            for p in feel {
                if in_board(Pt::new(p[0], p[1])) {
                    clashes.push(Clash { what: "board".into(), mesh: m.name.clone(), at: p, certain: true });
                    break 'board;
                }
            }
        }
    }

    // The parts: each standing on its side of the board in the shape its model has at each height,
    // or as a box, and under the board where a model shows pins coming through.
    for p in f.parts.iter().filter(|p| p.height > 2.0 * SLACK && p.kind != "hole") {
        let whole = [Slice { z: p.z, ring: p.corners.to_vec() }];
        let shape = if p.slices.is_empty() { &whole[..] } else { &p.slices[..] };
        for s in shape {
            let mut spans = vec![if p.back { (s.z.0, s.z.1.min(0.0)) } else { (s.z.0.max(f.thickness), s.z.1) }];
            if p.exact {
                spans.push(if p.back { (s.z.0.max(f.thickness), s.z.1) } else { (s.z.0, s.z.1.min(0.0)) });
            }
            let mut b = Aabb::empty();
            s.ring.iter().for_each(|c| b.add(*c));
            if b.w() < 4.0 * SLACK || b.h() < 4.0 * SLACK {
                continue;
            }
            let c = s.ring.iter().fold(Pt::new(0.0, 0.0), |a, q| a + *q) * (1.0 / s.ring.len() as f64);
            for (z0, z1) in spans.into_iter().filter(|z| z.1 - z.0 > 1e-3) {
                // A slice may be thinner than the slack itself.
                let give = SLACK.min((z1 - z0) / 3.0);
                let (z0, z1) = (z0 + give, z1 - give);
                for m in meshes {
                    if clashes.iter().any(|k: &Clash| k.what == p.refdes && k.mesh == m.name) {
                        continue;
                    }
                    let near = |t: &[V; 3]| {
                        t.iter().any(|q| q[0] > b.lo.x) && t.iter().any(|q| q[0] < b.hi.x) && t.iter().any(|q| q[1] > b.lo.y) && t.iter().any(|q| q[1] < b.hi.y) && t.iter().any(|q| q[2] > z0) && t.iter().any(|q| q[2] < z1)
                    };
                    let hit = m.tris.iter().filter(|t| near(t)).find_map(|t| {
                        let in_it = inside(t, &s.ring, (z0, z1), SLACK);
                        (in_it.len() >= 3).then(|| in_it.iter().fold([0.0; 3], |a, q| [0, 1, 2].map(|i| a[i] + q[i] / in_it.len() as f64)))
                    });
                    let mid = [c.x, c.y, (z0 + z1) / 2.0];
                    if let Some(at) = hit.or_else(|| m.holds(mid).then_some(mid)) {
                        clashes.push(Clash { what: p.refdes.clone(), mesh: m.name.clone(), at, certain: p.exact });
                    }
                }
            }
        }
    }

    // What is in the way of a ray: where the box begins and how much of it there is.
    let wall = |o: V, d: V| -> Option<(f64, f64)> {
        let mut first = f64::INFINITY;
        let mut thick = 0.0;
        for m in meshes {
            let h = m.hits(o, d);
            if let Some(a) = h.first() {
                first = first.min(*a);
            }
            // In and out by turns; a ray that starts inside the material leaves it first.
            let inside = h.len() % 2 == 1;
            let mut k = 0;
            if inside && !h.is_empty() {
                thick += h[0];
                k = 1;
            }
            while k + 1 < h.len() {
                thick += h[k + 1] - h[k];
                k += 2;
            }
        }
        first.is_finite().then_some((first, thick))
    };
    let mut ways = Vec::new();
    for p in f.parts.iter().filter(|p| f.notable(p) && p.height > 0.0) {
        let c = p.center();
        let zm = (p.z.0 + p.z.1) / 2.0;
        // Out through the wall for what stands at the edge, unless its footprint says it is plugged
        // from above; up through the lid for that, and for what is there for the hand, eye or ear.
        let sideways = p.reach > -NEAR && !p.upright && matches!(p.kind, "connector" | "switch" | "");
        if sideways {
            let reach = p.corners.iter().map(|q| (*q - c).dot(p.normal)).fold(f64::NEG_INFINITY, f64::max);
            let o = [c.x + p.normal.x * reach, c.y + p.normal.y * reach, zm];
            let towards = match p.faces() {
                "" => "out",
                s => s,
            };
            ways.push(Way { refdes: p.refdes.clone(), kind: p.kind, towards, wall: wall(o, [p.normal.x, p.normal.y, 0.0]) });
        }
        if matches!(p.kind, "led" | "display" | "sound") || (matches!(p.kind, "connector" | "switch") && !sideways) {
            let (o, d, towards) = if p.back { ([c.x, c.y, p.z.0], [0.0, 0.0, -1.0], "down") } else { ([c.x, c.y, p.z.1], [0.0, 0.0, 1.0], "up") };
            ways.push(Way { refdes: p.refdes.clone(), kind: p.kind, towards, wall: wall(o, d) });
        }
    }

    // Room over and under: from the top of every part, at its middle and near its corners.
    let room = |back: bool| {
        let d = [0.0, 0.0, if back { -1.0 } else { 1.0 }];
        let mut spots: Vec<(V, &str)> = Vec::new();
        for p in f.parts.iter().filter(|p| p.back == back && p.height > 0.0 && p.kind != "hole") {
            let c = p.center();
            let z = if back { p.z.0 } else { p.z.1 };
            spots.push(([c.x, c.y, z], &p.refdes));
            spots.extend(p.corners.iter().map(|q| c + (*q - c) * 0.9).map(|q| ([q.x, q.y, z], p.refdes.as_str())));
        }
        if spots.is_empty() {
            // A bare side: the room is over the board itself, felt at its middle.
            spots.push(([f.size.0 / 2.0, f.size.1 / 2.0, if back { 0.0 } else { f.thickness }], "board"));
        }
        spots.into_iter().filter_map(|(o, name)| wall(o, d).map(|w| (w.0, name.to_string()))).min_by(|a, b| a.0.total_cmp(&b.0))
    };
    let (over, under) = (room(false), room(true));

    // Room beside the board: outwards from the middle of every straight stretch of its edge.
    let mut beside: Option<f64> = None;
    let k = f.outline.len();
    for i in 0..k {
        let (a, b) = (f.outline[i], f.outline[(i + 1) % k]);
        let e = b - a;
        if e.len() < 1.0 {
            continue;
        }
        let nrm = Pt::new(e.y, -e.x) * (1.0 / e.len());
        let mid = (a + b) * 0.5;
        if let Some((first, _)) = wall([mid.x, mid.y, f.thickness / 2.0], [nrm.x, nrm.y, 0.0]) {
            beside = Some(beside.map_or(first, |v: f64| v.min(first)));
        }
    }
    Check { solids, clashes, ways, over, under, beside }
}

/// The part of a triangle between two heights.
fn clip_z(t: &[V; 3], lo: f64, hi: f64) -> Vec<V> {
    let mut poly: Vec<V> = t.to_vec();
    for (level, keep_above) in [(lo, true), (hi, false)] {
        let inside = |p: &V| if keep_above { p[2] >= level } else { p[2] <= level };
        let mut out = Vec::with_capacity(poly.len() + 1);
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            if inside(&a) {
                out.push(a);
            }
            if inside(&a) != inside(&b) {
                out.push(along(a, sub(b, a), (level - a[2]) / (b[2] - a[2])));
            }
        }
        poly = out;
        if poly.is_empty() {
            break;
        }
    }
    poly
}

// ---------------------------------------------------------------------------------------------
// Ways of printing

/// What a way of printing asks of a part: read from the printer's or the service's own figures,
/// kept as data in `makers/printing.json`.
#[derive(Clone, Debug)]
pub struct Process {
    pub name: String,
    pub title: String,
    /// Thinnest wall by the part's longest side: (up to this size, wall), smallest size first.
    pub walls: Vec<(f64, f64)>,
    /// Smallest hole that comes out open.
    pub hole: f64,
    /// Room to leave between two printed parts that are to go together.
    pub fit: f64,
    /// Largest part, and the smallest the service takes.
    pub largest: V,
    pub smallest: V,
    pub note: String,
}

impl Process {
    /// Thinnest wall for a part whose longest side is `span`.
    pub fn wall(&self, span: f64) -> f64 {
        self.walls.iter().find(|w| span <= w.0).or(self.walls.last()).map(|w| w.1).unwrap_or(0.0)
    }
}

pub fn processes() -> Vec<Process> {
    let j = Json::parse(include_str!("../makers/printing.json")).expect("makers/printing.json");
    let v3 = |p: &Json, k: &str| {
        let a = p.get(k).map(|a| a.as_arr()).unwrap_or(&[]);
        [0, 1, 2].map(|i| a.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0))
    };
    j.get("processes")
        .map(|p| p.as_arr())
        .unwrap_or(&[])
        .iter()
        .map(|p| Process {
            name: p.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            title: p.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            walls: p.get("walls").map(|w| w.as_arr()).unwrap_or(&[]).iter().filter_map(|w| Some((w.as_arr().first()?.as_f64()?, w.as_arr().get(1)?.as_f64()?))).collect(),
            hole: p.get("hole").and_then(|v| v.as_f64()).unwrap_or(0.0),
            fit: p.get("fit").and_then(|v| v.as_f64()).unwrap_or(0.0),
            largest: v3(p, "largest"),
            smallest: v3(p, "smallest"),
            note: p.get("note").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        })
        .collect()
}

/// What of a solid a way of printing would not take, in words.
pub fn against(p: &Process, s: &Solidity, thinnest: Option<f64>) -> Vec<String> {
    let mut v = Vec::new();
    let mut size = s.size();
    size.sort_by(|a, b| b.total_cmp(a));
    let mut most = p.largest;
    most.sort_by(|a, b| b.total_cmp(a));
    if most[0] > 0.0 && (0..3).any(|i| size[i] > most[i]) {
        v.push(format!("larger than {} takes ({:.0} x {:.0} x {:.0} mm)", p.title, p.largest[0], p.largest[1], p.largest[2]));
    }
    let mut least = p.smallest;
    least.sort_by(|a, b| b.total_cmp(a));
    if (0..3).any(|i| size[i] < least[i]) {
        v.push(format!("smaller than {} takes ({:.0} x {:.0} x {:.0} mm)", p.title, p.smallest[0], p.smallest[1], p.smallest[2]));
    }
    let wall = p.wall(size[0]);
    if let Some(t) = thinnest.filter(|t| *t < wall - 0.01) {
        v.push(format!("thinnest place {t:.2} mm, {} asks {wall:.1} mm of a part this size", p.title));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vrml_points() {
        let (lo, hi) = vrml_box("Shape { geometry IndexedFaceSet { coord Coordinate { point [ -1 0 0, 1 2 0.5,\n 0 -3 0 ] } coordIndex [ 0, 1, 2, -1 ] } }").unwrap();
        assert_eq!((lo, hi), ([-1.0, -3.0, 0.0], [1.0, 2.0, 0.5]));
        assert!(vrml_box("no geometry here").is_none());
    }

    #[test]
    fn outline_from_loose_segments() {
        // A rectangle given as four segments in no order and with one turned round, and a hole in it.
        let p = |x: f64, y: f64| Pt::new(x, y);
        let mut edges = vec![(p(0.0, 0.0), p(10.0, 0.0)), (p(10.0, 6.0), p(0.0, 6.0)), (p(10.0, 6.0), p(10.0, 0.0)), (p(0.0, 6.0), p(0.0, 0.0))];
        edges.extend([(p(4.0, 2.0), p(6.0, 2.0)), (p(6.0, 2.0), p(6.0, 4.0)), (p(6.0, 4.0), p(4.0, 2.0))]);
        let (rings, loose) = loops(&edges);
        assert_eq!((rings.len(), loose), (2, 0));
        assert!((area(&rings[0]).abs() - 60.0).abs() < 1e-9);
        assert_eq!(rounded(&rings[0], 10.0, 6.0), Some(0.0));
    }

    #[test]
    fn triangle_against_outline() {
        let box_ = [Pt::new(-1.0, -2.0), Pt::new(1.0, -2.0), Pt::new(1.0, 2.0), Pt::new(-1.0, 2.0)];
        let into = |t: [V; 3]| {
            let turned: Vec<Pt> = box_.iter().rev().copied().collect();
            let (a, b) = (inside(&t, &box_, (-1.0, 1.0), 0.0), inside(&t, &turned, (-1.0, 1.0), 0.0));
            assert_eq!(a.is_empty(), b.is_empty(), "either way round");
            !a.is_empty()
        };
        assert!(into([[-3.0, 0.0, 0.0], [3.0, 0.1, 0.0], [0.0, 3.0, 0.2]]), "passes through");
        assert!(into([[-9.0, -9.0, 0.5], [9.0, -9.0, 0.5], [0.0, 9.0, 0.5]]), "the outline is in the middle of it");
        assert!(!into([[2.0, 2.0, 0.0], [3.0, 2.0, 0.0], [2.0, 3.0, 0.0]]), "beside");
        assert!(!into([[4.5, -1.0, 0.0], [-1.0, 4.5, 0.0], [4.5, 4.5, 0.0]]), "past a corner, inside the box around it");
        assert!(!into([[-3.0, 0.0, 1.5], [3.0, 0.1, 1.5], [0.0, 3.0, 1.7]]), "over it");
    }

    /// A flat body with a round shaft on it: two slices, the upper one as round as the shaft.
    #[test]
    fn the_shape_of_a_body_by_height() {
        let mut faces = String::new();
        let mut prism = |ring: &[(f64, f64)], z: (f64, f64)| {
            let n = ring.len();
            let pts: Vec<String> = [z.0, z.1].iter().flat_map(|h| ring.iter().map(move |p| format!("{} {} {h}", p.0, p.1))).collect();
            let mut ids: Vec<String> = (0..n).map(|k| format!("{k}, {}, {}, {}, -1", (k + 1) % n, n + (k + 1) % n, n + k)).collect();
            ids.push((0..n).map(|k| format!("{k}, ")).collect::<String>() + "-1");
            ids.push((n..2 * n).map(|k| format!("{k}, ")).collect::<String>() + "-1");
            faces += &format!("Shape {{ geometry IndexedFaceSet {{ coord Coordinate {{ point [ {} ] }} coordIndex [ {} ] }} }}\n", pts.join(", "), ids.join(", "));
        };
        prism(&[(-6.0, -6.0), (6.0, -6.0), (6.0, 6.0), (-6.0, 6.0)], (0.0, 5.0));
        let round: Vec<(f64, f64)> = (0..24).map(|k| (k as f64 * std::f64::consts::PI / 12.0).sin_cos()).map(|(s, c)| (3.0 * c, 3.0 * s)).collect();
        prism(&round, (5.0, 20.0));
        let s = slices(&vrml_faces(&faces).unwrap());
        assert_eq!(s.len(), 2, "{s:?}");
        assert!((s[0].z.1 - 5.0).abs() < 1e-9 && (s[1].z.1 - 20.0).abs() < 1e-9);
        assert_eq!((s[0].ring.len(), s[1].ring.len()), (4, 24));
        assert!((area(&s[0].ring).abs() - 144.0).abs() < 1e-6 && (area(&s[1].ring).abs() - 27.95).abs() < 0.01);
        assert!(vrml_faces("point [ 0 0 0 ] coordIndex [ 0, 7, 8, -1 ]").is_none(), "a face of points that are not there");
        assert!(vrml_faces("point [ 0 0 0 ]").is_none(), "no faces");
    }
}
