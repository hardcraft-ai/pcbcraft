//! pcbcraft in a web page: the sandbox of pcbcraft.hardcraft.ai. A made-up board (`pcbcraft synth`)
//! is placed and routed in the browser, by the same engine as the command, compiled to WebAssembly;
//! nothing goes to a server.
//!
//! One call, `pcbcraft_call`, takes a request as JSON and gives an answer as JSON:
//!   {"op":"synth","parts":40,"seed":1,"layers":2,"placed":false,"plcc":0,"leds":4,"width":0,"height":0,"fill":0.4}
//!   {"op":"place","board":TEXT,"seed":1,"effort":1,"width":0,"height":0}   a side of 0 or none is chosen
//!   {"op":"route","board":TEXT,"router":"vinka"|"fluva","max_iter":40,"passes":3,"via_cost":2,"any_angle":false,...}
//!      with "project":TEXT and "rules":TEXT, the .kicad_pro and .kicad_dru beside the board, its net classes and
//!      widths hold; "print":false leaves the silkscreen as the board has it
//!   {"op":"view","board":TEXT}
//!   {"op":"gplace","board":TEXT,"cands":512,"seed":1,"width":0,"height":0,"angle":"5,1"}  the board for the GPU (web/gplace.js)
//!   {"op":"gplace_evo","score":[...]}                       the next generation's plan
//!   {"op":"gplace_apply","board":TEXT,"pos":[...],"turn":[...],"fit":true,"width":0,"height":0}
//!   {"op":"pack","board":TEXT}                              its placement as a word for a link: "at"
//!   {"op":"unpack","board":TEXT,"at":WORD}                  that placement on the board made up again
//! Each answer but that of "pack" has the board as text ("board"), what to draw ("scene", as pcbcraft's app has it,
//! drawn by the app's own viewer in the page),
//! the board's figures ("metrics", as the queue keeps them) and "ok"; or "ok": false and "error".
//! A board size the parts do not fit on is said before anything is placed: "ok": false, "full": true,
//! "error": why, and "width" and "height" of a board that would do.
//! While it works it tells the page how far it is through `pcbcraft_progress` (a line of JSON),
//! which the page's worker passes on to the page; a routing with "live": true tells the copper of
//! every net as it changes too, {"live": [[net, tracks, vias], ...]}, as pcbcraft's app draws it.

mod pack;

use pcbcraft::board::Board;
use pcbcraft::json::Json;
use pcbcraft::geom::{Aabb, Pt};
use pcbcraft::{kicad, marks, outline, place, route, scene, silk, svgin, synth};
use pcbcraft::gplace::job::Job;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

thread_local! {
    /// The board on the GPU now and its evolution, between the page's calls.
    static GPLACE: RefCell<Option<Job>> = const { RefCell::new(None) };
}

/// The answer to one request, as JSON text.
pub fn call(req: &str, progress: &mut dyn FnMut(&Json)) -> String {
    let ans = match Json::parse(req).and_then(|r| answer(&r, progress)) {
        Ok(mut j) => {
            j.set("ok", j.get("full").is_none().into());
            j
        }
        Err(e) => Json::obj(vec![("ok", false.into()), ("error", e.into())]),
    };
    ans.write()
}

fn num(r: &Json, k: &str) -> Option<f64> {
    r.get(k).and_then(|v| v.as_f64()).filter(|v| v.is_finite())
}

/// The board size the person gave, mm: "width" and "height", a side of 0 or none chosen.
fn size_of(r: &Json) -> Option<(f64, f64)> {
    let side = |k| num(r, k).unwrap_or(0.0).clamp(0.0, 1000.0);
    let (w, h) = (side("width"), side("height"));
    (w > 0.0 || h > 0.0).then_some((w, h))
}

/// Parts whose courtyards take this share of a board are not placed on it: what is left is too
/// little for the placer to make them free of each other and for tracks to pass. (Measured with
/// 120 parts: at 50 % placed in a second and routed without a fault, at 55 % placed in eighteen
/// with parts left on each other.)
const FULL: f64 = 0.5;
/// The share of the board offered instead: room for the print too.
const ROOMY: f64 = 0.45;
/// Thickness of the sandbox's boards, mm: these are small ones, and 1.6 looks like a slab on them.
const THICK: f64 = 1.0;
/// How near its edge the parts may stand, mm.
const EDGE: f64 = 1.5;

/// The outline for a size given: the one the board has when that is its size already, else one
/// with the fixed parts (the headers) at its left edge, as a board made up at that size has them;
/// headers that do not stand on it so are put in columns anew. A side not given is the placer's.
fn room_for(b: &mut Board, size: (f64, f64)) -> Aabb {
    let same = |want: f64, have: f64| want <= 0.0 || (want - have).abs() < 0.01;
    let now = b.bbox();
    let fixed: Vec<usize> = (0..b.parts.len()).filter(|&i| b.parts[i].locked).collect();
    let inside = |b: &Board, o: Aabb| fixed.iter().all(|&i| within(b.parts[i].abs_body(), o));
    if !b.edges.is_empty() && same(size.0, now.w()) && same(size.1, now.h()) && inside(b, now) {
        return now;
    }
    let (w, h) = place::propose_size(b, &place::PlaceParams { size: Some(size), ..Default::default() });
    let mut bb = Aabb::empty();
    for &i in &fixed {
        let a = b.parts[i].abs_body();
        bb.add(a.lo);
        bb.add(a.hi);
    }
    if bb.is_empty() {
        let lo = Pt::new(100.0, 60.0);
        return Aabb { lo, hi: Pt::new(lo.x + w, lo.y + h) };
    }
    let snap = |v: f64| (v * 2.0).round() / 2.0;
    let lo = Pt::new(snap(bb.lo.x - EDGE - 0.2), snap(bb.lo.y - 3.0));
    let o = Aabb { lo, hi: Pt::new(lo.x + w, lo.y + h) };
    if !inside(b, o) {
        let (mut x, mut y, mut wide) = (o.lo.x + EDGE + 0.2, o.lo.y + 3.0, 0.0f64);
        for &i in &fixed {
            let a = b.parts[i].abs_body();
            if y + a.h() > o.hi.y - EDGE && y > o.lo.y + 3.0 {
                x += wide + 1.4;
                y = o.lo.y + 3.0;
                wide = 0.0;
            }
            let p = &mut b.parts[i].pos;
            *p = Pt::new(p.x + x - a.lo.x, p.y + y - a.lo.y);
            y += a.h() + 1.5;
            wide = wide.max(a.w());
        }
    }
    o
}

fn within(a: Aabb, o: Aabb) -> bool {
    a.lo.x >= o.lo.x - 1e-6 && a.lo.y >= o.lo.y - 1e-6 && a.hi.x <= o.hi.x + 1e-6 && a.hi.y <= o.hi.y + 1e-6
}

/// Why the parts do not fit on the outline, if they do not.
fn too_full(b: &Board, o: Aabb) -> Option<String> {
    let inner = o.grow(-EDGE);
    let size = format!("{} × {} mm", o.w(), o.h());
    for p in &b.parts {
        let a = p.abs_body();
        let (long, short) = (a.w().max(a.h()), a.w().min(a.h()));
        let fits = if p.locked { within(a, o) } else { !inner.is_empty() && long <= inner.w().max(inner.h()) && short <= inner.w().min(inner.h()) };
        if !fits {
            return Some(format!("{} is {:.0} × {:.0} mm and does not fit on a board of {size}", p.refdes, a.w(), a.h()));
        }
    }
    let share = b.parts.iter().map(|p| p.body.area()).sum::<f64>() / o.area().max(1e-9);
    (share > FULL).then(|| format!("{} parts would take {:.0} % of a board of {size}: no room is left for tracks", b.parts.len(), 100.0 * share))
}

/// The answer for a board the parts do not fit on, with a size that would do: the one asked for
/// grown until the parts take half of it; a side not given stays chosen (0).
fn full(b: &Board, size: (f64, f64)) -> Option<Json> {
    let mut b = b.clone();
    let o = room_for(&mut b, size);
    let why = too_full(&b, o)?;
    let parts: f64 = b.parts.iter().map(|p| p.body.area()).sum();
    let mut s = size;
    if size.0 > 0.0 && size.1 > 0.0 {
        let k = (parts / (ROOMY * size.0 * size.1)).sqrt().max(1.0);
        s = ((size.0 * k).ceil(), (size.1 * k).ceil());
    }
    for _ in 0..200 {
        let mut t = b.clone();
        let o = room_for(&mut t, s);
        if too_full(&t, o).is_none() {
            break;
        }
        let up = |v: f64| if v > 0.0 { (v * 1.05).ceil() } else { 0.0 };
        s = (up(s.0), up(s.1));
    }
    Some(Json::obj(vec![("full", true.into()), ("error", why.into()), ("width", s.0.into()), ("height", s.1.into())]))
}

/// The outline after placing in `room`: the sides given as they are, the others drawn round the
/// parts. `middle`: the parts in the middle of a height given (the GPU packs them tight, not spread
/// over the room); the width keeps the headers at its left edge.
fn kept(b: &Board, size: (f64, f64), room: Aabb, middle: bool) -> Aabb {
    let mut bb = Aabb::empty();
    for p in &b.parts {
        let a = p.abs_body();
        bb.add(a.lo);
        bb.add(a.hi);
    }
    let half = |v: f64| (v * 2.0).ceil() / 2.0;
    let mut o = room;
    if size.0 <= 0.0 {
        o.hi.x = o.lo.x + half(bb.hi.x + EDGE - o.lo.x);
    }
    if size.1 <= 0.0 {
        o.hi.y = o.lo.y + half(bb.hi.y + EDGE - o.lo.y);
    } else if middle {
        let d = (((bb.lo.y + bb.hi.y) - (o.lo.y + o.hi.y)) / 2.0 * 2.0).round() / 2.0;
        o.lo.y += d;
        o.hi.y += d;
    }
    o
}

/// PCBCraft's octopus in one colour.
const OCTOPUS: &str = include_str!("../../app/art/silk.svg");

/// Take the print off: the parts' names, and the marks with their groups.
fn unprint(doc: &mut kicad::Doc) {
    silk::strip(doc);
    doc.retain(|c| !(c.head() == "group" && c.text(1).is_some_and(|n| n.starts_with(marks::GROUP))));
}

/// The silkscreen of a finished board: every part's name where there is room for it, and
/// PCBCraft's name and octopus where they fit, the octopus as large as goes.
fn printed(text: &str) -> Result<String, String> {
    let read = |b: &Board, d: &kicad::Doc| kicad::to_string(b, d, &Default::default());
    let (b, mut d) = kicad::parse(text)?;
    silk::apply(&b, &mut d, &silk::plan(&b, &silk::SilkParams::default()))?;
    let (b, d) = kicad::parse(&read(&b, &d))?;
    let o = b.bbox();
    let largest = (o.w().min(o.h()) * 0.2).clamp(5.0, 14.0);
    let mut p = marks::MarkParams { name: "PCBCraft".into(), no_code: true, no_label: true, tags: Some([false, false]), back: Some(false), height: Some(2.0), ..Default::default() };
    for k in [1.0, 0.75, 0.55] {
        let w = largest * k;
        if w < 4.5 {
            break;
        }
        p.logo = Some(svgin::logo_of(OCTOPUS, "the octopus", w)?);
        let (b, d, rep) = marks::stamp(&b, &d, &p)?;
        if rep.no_room.is_empty() {
            return Ok(read(&b, &d));
        }
    }
    p.logo = None;
    let (b, d, _) = marks::stamp(&b, &d, &p)?;
    Ok(read(&b, &d))
}

fn edges_of(r: Aabb) -> Vec<(Pt, Pt)> {
    vec![(r.lo, Pt::new(r.hi.x, r.lo.y)), (Pt::new(r.hi.x, r.lo.y), r.hi), (r.hi, Pt::new(r.lo.x, r.hi.y)), (Pt::new(r.lo.x, r.hi.y), r.lo)]
}

/// The copper as the routing lays it, net by net, told to the page a screen refresh apart.
struct Live {
    /// Nets changed and not told yet: [net, tracks, vias], nothing in them when taken up.
    waiting: Vec<Json>,
    sent: pcbcraft::clock::Instant,
    /// Each net's copper as last told, for a router that tells only how the whole board stands.
    nets: BTreeMap<usize, String>,
}

impl Live {
    fn new() -> Live {
        Live { waiting: Vec::new(), sent: pcbcraft::clock::Instant::now(), nets: BTreeMap::new() }
    }

    fn send(&mut self) {
        if !self.waiting.is_empty() {
            tell(&Json::obj(vec![("op", "route".into()), ("live", Json::Arr(std::mem::take(&mut self.waiting)))]));
        }
        self.sent = pcbcraft::clock::Instant::now();
    }

    /// The whole board as it stands: the nets that differ from what was told last.
    fn whole(&mut self, tracks: &[pcbcraft::board::Track], vias: &[pcbcraft::board::Via]) {
        let mut now: BTreeMap<usize, (Vec<_>, Vec<_>)> = BTreeMap::new();
        for t in tracks {
            now.entry(t.net).or_default().0.push(t.clone());
        }
        for v in vias {
            now.entry(v.net).or_default().1.push(v.clone());
        }
        let gone: Vec<usize> = self.nets.keys().filter(|n| !now.contains_key(n)).cloned().collect();
        for n in gone {
            self.nets.remove(&n);
            self.waiting.push(Json::Arr(vec![n.into(), Json::Arr(vec![]), Json::Arr(vec![])]));
        }
        for (n, (t, v)) in now {
            let (t, v) = scene::copper(&t, &v);
            let line = Json::Arr(vec![n.into(), t, v]);
            let text = line.write();
            if self.nets.get(&n) != Some(&text) {
                self.nets.insert(n, text);
                self.waiting.push(line);
            }
        }
    }
}

/// Tell the page something from inside the routing, where the caller's `progress` is not at hand.
#[cfg(target_arch = "wasm32")]
fn tell(j: &Json) {
    web::tell(j);
}

#[cfg(not(target_arch = "wasm32"))]
fn tell(j: &Json) {
    TOLD.with(|t| t.borrow_mut().push(j.write()));
}

#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    /// Off the web there is no page: what it would have been told, for the tests.
    static TOLD: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn answer(r: &Json, progress: &mut dyn FnMut(&Json)) -> Result<Json, String> {
    let op = r.get("op").and_then(|v| v.as_str()).ok_or("a request names its op")?;
    if op == "synth" {
        let mut p = synth::SynthParams::default();
        if let Some(v) = num(r, "parts") {
            p.parts = (v as usize).clamp(4, 400);
        }
        if let Some(v) = num(r, "seed") {
            p.seed = v.max(0.0) as u64;
        }
        if let Some(v) = num(r, "layers") {
            p.layers = if v >= 4.0 { 4 } else { 2 };
        }
        p.placed = r.get("placed").and_then(|v| v.as_bool()).unwrap_or(false);
        p.plcc = num(r, "plcc").map_or(0, |v| v as usize);
        p.leds = num(r, "leds").map_or(p.parts / 10, |v| v as usize);
        p.circuit = true;
        p.size = size_of(r);
        p.thickness = THICK;
        // "fill": the size at which the parts take that share of the board, told in the answer.
        if let (Some(share), None) = (num(r, "fill"), p.size) {
            let (b, _) = kicad::parse(&synth::board(&p))?;
            let area = b.parts.iter().map(|q| q.body.area()).sum::<f64>() / share.clamp(0.1, ROOMY);
            let w = (area * 1.3).sqrt().ceil();
            let s = (w, (area / w).ceil());
            p.size = Some(full(&b, s).and_then(|j| Some((num(&j, "width")?, num(&j, "height")?))).unwrap_or(s));
        }
        let text = synth::board(&p);
        if let Some(size) = p.size {
            let (b, _) = kicad::parse(&text)?;
            if let Some(j) = full(&b, size) {
                return Ok(j);
            }
            // The tidy rows take more room than a placement does.
            if p.placed && b.parts.iter().any(|q| !within(q.abs_body(), b.bbox())) {
                return Err("the tidy rows do not fit on a board of that size: leave the size empty, or start with a quick placement".into());
            }
        }
        let mut j = shown(&text, None)?;
        if let Some((w, h)) = p.size {
            j.set("width", w.into());
            j.set("height", h.into());
        }
        return Ok(j);
    }
    if op == "gplace_evo" {
        return gplace_evo(r);
    }
    let text = r.get("board").and_then(|v| v.as_str()).ok_or("a request names its board")?;
    if op == "gplace" {
        return gplace(text, r);
    }
    if op == "pack" {
        let at = pack::pack(&kicad::parse(text)?.0).ok_or("this placement does not go into a link")?;
        return Ok(Json::obj(vec![("at", at.into())]));
    }
    // The project file and the design rules beside the board, when the page has them: its widths, clearances and net
    // classes. A made-up board has none and gets the engine's own.
    let beside = |k: &str| r.get(k).and_then(|v| v.as_str());
    let (mut b, mut doc) = kicad::from_texts(text, beside("project"), beside("rules"))?;
    // A new placement takes the tracks and vias of the old one away, as `pcbcraft place` does.
    if matches!(op, "place" | "gplace_apply" | "unpack") {
        b.drop_copper();
    }
    // The print is of the board as it was: a routed board gets its own at the end.
    if op != "view" && r.get("print").and_then(|v| v.as_bool()).unwrap_or(true) {
        unprint(&mut doc);
    }
    let size = if matches!(op, "place" | "gplace_apply") { size_of(r) } else { None };
    if let Some(s) = size {
        if let Some(j) = full(&b, s) {
            return Ok(j);
        }
    }
    let room = size.map(|s| room_for(&mut b, s));
    if let Some(o) = room {
        b.edges = edges_of(o);
    }
    let mut stats = Json::obj(vec![]);
    let mut save = kicad::SaveOptions::default();
    match op {
        "view" => {}
        "unpack" => {
            let o = pack::unpack(&mut b, r.get("at").and_then(|v| v.as_str()).ok_or("no placement given")?)?;
            save.outline = Some(outline::draw(&mut b, o, None, None));
        }
        "place" => {
            let mut p = place::PlaceParams::default();
            if let Some(v) = num(r, "seed") {
                p.seed = v.max(0.0) as u64;
            }
            if let Some(v) = num(r, "effort") {
                p.effort = v.clamp(0.1, 10.0);
            }
            // The board drawn round what was placed, as `pcbcraft place --fit` does; "fit": false keeps it.
            // A size given is the outline already: the parts are placed inside it.
            p.fit = room.is_none() && r.get("fit").and_then(|v| v.as_bool()).unwrap_or(true);
            let rep = place::place(&mut b, &p, &mut |_, st| {
                progress(&Json::obj(vec![("op", "place".into()), ("step", st.step.into()), ("steps", st.steps.into()), ("wire", st.wire.into())]));
                true
            });
            stats = Json::obj(vec![("wire_before", rep.wire_before.into()), ("wire_after", rep.wire_after.into()), ("ms", (rep.ms as f64).into())]);
            save.outline = rep.outline;
            if let (Some(s), Some(o)) = (size, room) {
                let o = kept(&b, s, o, false);
                save.outline = Some(outline::draw(&mut b, o, None, None));
            }
        }
        "route" => {
            let mut p = route::RouteParams::default();
            if let Some(v) = r.get("router").and_then(|v| v.as_str()) {
                p.router = route::RouterKind::named(v)?;
            }
            let set = |k: &str, to: &mut f64| {
                if let Some(v) = num(r, k) {
                    *to = v;
                }
            };
            set("grid", &mut p.grid);
            set("via_cost", &mut p.via_cost);
            set("dir_penalty", &mut p.dir_penalty);
            set("turn_cost", &mut p.turn_cost);
            if let Some(v) = num(r, "max_iter") {
                p.max_iter = (v as usize).clamp(1, 200);
            }
            if let Some(v) = num(r, "passes") {
                p.optimize_passes = (v as usize).min(10);
            }
            // The rescue has a time limit of its own: a page keeps it short.
            p.rescue_seconds = num(r, "rescue_seconds").unwrap_or(10.0).clamp(0.0, 60.0);
            p.grid = p.grid.clamp(0.05, 1.0);
            // Tracks at any angle (FLUVA's alone): as asked, and when not asked, when some part
            // stands at an angle that is not a quarter turn (placed on the GPU at any angle).
            let askew = b.parts.iter().any(|q| (0.01..89.99).contains(&q.rot.rem_euclid(90.0)));
            p.any_angle = p.router == route::RouterKind::Free && r.get("any_angle").and_then(|v| v.as_bool()).unwrap_or(askew);
            let live = r.get("live").and_then(|v| v.as_bool()).unwrap_or(false).then(|| Arc::new(Mutex::new(Live::new())));
            let tap = live.clone().map(|l| -> route::Tap {
                Box::new(move |net, tracks, vias| {
                    let (t, v) = scene::copper(&tracks, &vias);
                    let Ok(mut l) = l.lock() else { return };
                    l.waiting.push(Json::Arr(vec![net.into(), t, v]));
                    if l.sent.elapsed().as_millis() >= 16 {
                        l.send();
                    }
                })
            });
            let free = p.router == route::RouterKind::Free;
            let r = route::route_told(&mut b, &p, tap, &mut |rt, st| {
                if let Some(mut l) = live.as_ref().and_then(|l| l.lock().ok()) {
                    if free {
                        let (t, v) = rt.emit();
                        l.whole(&t, &v);
                    }
                    l.send();
                }
                progress(&Json::obj(vec![
                    ("op", "route".into()),
                    ("stage", st.stage.into()),
                    ("iter", st.iter.into()),
                    ("missing", st.missing.into()),
                    ("vias", st.vias.into()),
                    ("length", st.length.into()),
                    ("ms", (st.ms as f64).into()),
                ]));
                true
            });
            stats = Json::obj(vec![("router", p.router.name().into()), ("centred", r.centred.moved.into())]);
        }
        "gplace_apply" => {
            let (legal, words, outline) = GPLACE.with(|g| match g.borrow().as_ref() {
                Some(job) => job.apply(&mut b, r).map(|(l, o)| (l.moved, l.words(&job.pr), o)),
                None => Err("no board on the GPU: op gplace first".to_string()),
            })?;
            stats = Json::obj(vec![("legalized", legal.into()), ("legalizer", words.into())]);
            save.outline = outline;
            if let (Some(s), Some(o)) = (size, room) {
                let o = kept(&b, s, o, true);
                save.outline = Some(outline::draw(&mut b, o, None, None));
            }
        }
        _ => return Err(format!("no op {op}: synth, place, route, view, gplace, gplace_evo, gplace_apply, pack or unpack")),
    }
    let mut text = kicad::to_string(&b, &doc, &save);
    if op == "route" {
        if r.get("print").and_then(|v| v.as_bool()).unwrap_or(true) {
            text = printed(&text)?;
        }
    }
    let mut j = shown(&text, Some(stats))?;
    j.set("op", op.into());
    Ok(j)
}

/// The board for the GPU (gplace::Job::start); the job stays here for the evolution's plans and
/// for putting the winner on the board.
fn gplace(text: &str, r: &Json) -> Result<Json, String> {
    let (mut b, _) = kicad::parse(text)?;
    // A size given is the room the candidates move in.
    if let Some(s) = size_of(r) {
        if let Some(j) = full(&b, s) {
            return Ok(j);
        }
        let o = room_for(&mut b, s);
        b.edges = edges_of(o);
    }
    let (job, mut j) = Job::start(&b, r)?;
    j.set("op", "gplace".into());
    GPLACE.with(|g| *g.borrow_mut() = Some(job));
    Ok(j)
}

fn gplace_evo(r: &Json) -> Result<Json, String> {
    let mut j = GPLACE.with(|g| match g.borrow_mut().as_mut() {
        Some(job) => job.plan(r),
        None => Err("no board on the GPU: op gplace first".to_string()),
    })?;
    j.set("op", "gplace_evo".into());
    Ok(j)
}

/// A board as the page has it: its text, what to draw (the app's view of it, without 3D models:
/// the page has none), its figures.
fn shown(text: &str, stats: Option<Json>) -> Result<Json, String> {
    let (b, _) = kicad::parse(text)?;
    let mut sc = scene::view(&b, std::path::Path::new("sandbox.kicad_pcb"), false);
    if let Json::Obj(items) = &mut sc {
        for (k, v) in items.iter_mut() {
            if let (true, Json::Arr(parts)) = (k == "parts", v) {
                for p in parts.iter_mut() {
                    p.set("model", Json::Null);
                }
            }
        }
    }
    let metrics = sc.get("metrics").cloned().unwrap_or(Json::obj(vec![]));
    let mut j = Json::obj(vec![("board", text.into()), ("scene", sc), ("metrics", metrics)]);
    if let Some(s) = stats {
        j.set("stats", s);
    }
    Ok(j)
}

// ---------------------------------------------------------------------------------------------
// The page's side: memory to put a request in, one call, the answer's place and length.
// ---------------------------------------------------------------------------------------------

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::RefCell;

    #[link(wasm_import_module = "env")]
    extern "C" {
        fn pcbcraft_progress(ptr: *const u8, len: usize);
    }

    thread_local! {
        static ANSWER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    /// A line for the page, as `progress` gives it.
    pub fn tell(j: &super::Json) {
        let s = j.write();
        // SAFETY: a function of the page that reads `len` bytes at `ptr` and keeps nothing.
        unsafe { pcbcraft_progress(s.as_ptr(), s.len()) }
    }

    /// Room for a request of `len` bytes, which the page writes and `pcbcraft_call` frees.
    #[no_mangle]
    pub extern "C" fn pcbcraft_alloc(len: usize) -> *mut u8 {
        let mut v = Vec::<u8>::with_capacity(len.max(1));
        let p = v.as_mut_ptr();
        std::mem::forget(v);
        p
    }

    /// Answer the request at `ptr` (`len` bytes of JSON); the answer is then at
    /// `pcbcraft_answer_ptr` for `pcbcraft_answer_len` bytes, until the next call.
    #[no_mangle]
    pub extern "C" fn pcbcraft_call(ptr: *mut u8, len: usize) {
        // SAFETY: the page wrote `len` bytes at a place `pcbcraft_alloc(len)` gave it.
        let bytes = unsafe { Vec::from_raw_parts(ptr, len, len.max(1)) };
        let req = String::from_utf8_lossy(&bytes).to_string();
        let out = super::call(&req, &mut |j| tell(j));
        ANSWER.with(|a| *a.borrow_mut() = out.into_bytes());
    }

    #[no_mangle]
    pub extern "C" fn pcbcraft_answer_ptr() -> *const u8 {
        ANSWER.with(|a| a.borrow().as_ptr())
    }

    #[no_mangle]
    pub extern "C" fn pcbcraft_answer_len() -> usize {
        ANSWER.with(|a| a.borrow().len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole way on the machine: a board made up, placed, routed by both routers.
    #[test]
    fn made_placed_routed() {
        let got = |s: String| Json::parse(&s).unwrap();
        let mut quiet = |_: &Json| {};
        let a = got(call(r#"{"op":"synth","parts":12,"seed":3}"#, &mut quiet));
        assert_eq!(a.get("ok").and_then(|v| v.as_bool()), Some(true), "{}", a.write());
        let board = a.get("board").and_then(|v| v.as_str()).unwrap().to_string();
        let req = Json::obj(vec![("op", "place".into()), ("board", board.into())]).write();
        let p = got(call(&req, &mut quiet));
        assert_eq!(p.get("ok").and_then(|v| v.as_bool()), Some(true), "{}", p.write());
        let placed = p.get("board").and_then(|v| v.as_str()).unwrap().to_string();
        for router in ["vinka", "fluva"] {
            let mut said = 0;
            TOLD.with(|t| t.borrow_mut().clear());
            let req = Json::obj(vec![("op", "route".into()), ("board", placed.clone().into()), ("router", router.into()), ("live", true.into())]).write();
            let r = got(call(&req, &mut |_| said += 1));
            assert_eq!(r.get("ok").and_then(|v| v.as_bool()), Some(true), "{router}: {}", r.write());
            assert!(said > 0, "{router} told nothing on the way");
            // Drawn on the way: many nets, with copper in them.
            let told = TOLD.with(|t| t.borrow().clone());
            let nets: std::collections::BTreeSet<String> = told
                .iter()
                .flat_map(|s| Json::parse(s).unwrap().get("live").unwrap().as_arr().to_vec())
                .filter(|n| !n.as_arr()[1].as_arr().is_empty())
                .map(|n| n.as_arr()[0].write())
                .collect();
            assert!(nets.len() > 3, "{router} told the copper of {} nets", nets.len());
            let m = r.get("metrics").unwrap();
            assert!(m.get("tracks").is_some() || m.get("track_mm").is_some(), "{router}: {}", m.write());
            assert!(r.get("scene").and_then(|s| s.get("tracks")).is_some());
            // Printed at the end, and not twice when it is routed again; a new placement has none.
            let text = r.get("board").and_then(|v| v.as_str()).unwrap().to_string();
            let (b, _) = kicad::parse(&text).unwrap();
            let kinds = |b: &Board| b.marks.iter().map(|m| m.kind.clone()).collect::<Vec<_>>();
            assert!(kinds(&b).contains(&"name".to_string()) && kinds(&b).contains(&"logo".to_string()), "{:?}", kinds(&b));
            let again = |op: &str| got(call(&Json::obj(vec![("op", op.into()), ("board", text.clone().into()), ("effort", 0.2.into())]).write(), &mut |_| {}));
            let (c, _) = kicad::parse(again("route").get("board").and_then(|v| v.as_str()).unwrap()).unwrap();
            assert_eq!((kinds(&c).len(), c.ink.len()), (kinds(&b).len(), b.ink.len()));
            let (c, _) = kicad::parse(again("place").get("board").and_then(|v| v.as_str()).unwrap()).unwrap();
            assert!(c.marks.is_empty() && c.ink.is_empty() && c.silk.is_empty() && c.texts.is_empty());
        }
        let bad = got(call(r#"{"op":"nothing"}"#, &mut quiet));
        assert_eq!(bad.get("ok").and_then(|v| v.as_bool()), Some(false));
    }

    /// A placement through a link: the receiver's board is the sender's to the letter, and routes
    /// the same; a link cut short or of another board is told, not drawn.
    #[test]
    fn link() {
        let ask = |j: Json| Json::parse(&call(&j.write(), &mut |_| {})).unwrap();
        let text = |j: &Json, k: &str| j.get(k).and_then(|v| v.as_str()).unwrap_or_else(|| panic!("{}", j.write())).to_string();
        let synth = |parts: f64, seed: f64, w: f64| ask(Json::obj(vec![("op", "synth".into()), ("parts", parts.into()), ("seed", seed.into()), ("plcc", 1.0.into()), ("width", w.into())]));
        for (parts, seed, w) in [(24.0, 3.0, 0.0), (40.0, 8.0, 90.0), (150.0, 2.0, 0.0)] {
            let made = text(&synth(parts, seed, w), "board");
            let placed = text(&ask(Json::obj(vec![("op", "place".into()), ("board", made.clone().into()), ("effort", 0.2.into()), ("width", w.into())])), "board");
            let at = text(&ask(Json::obj(vec![("op", "pack".into()), ("board", placed.clone().into())])), "at");
            assert!(at.len() < 100 + 10 * parts as usize, "{parts} parts in {} letters", at.len());
            let un = |board: &str, at: &str| ask(Json::obj(vec![("op", "unpack".into()), ("board", board.into()), ("at", at.into())]));
            let got = un(&made, &at);
            assert_eq!(text(&got, "board"), placed);
            if parts < 30.0 {
                let route = |b: &str| ask(Json::obj(vec![("op", "route".into()), ("board", b.into())]));
                let routed = route(&placed);
                assert_eq!(text(&route(&text(&got, "board")), "board"), text(&routed, "board"));
                // The same word from the routed board: its tracks and print are not in it.
                assert_eq!(text(&ask(Json::obj(vec![("op", "pack".into()), ("board", text(&routed, "board").into())])), "at"), at);
            }
            // Parts anywhere, as the GPU leaves them.
            let (mut b, d) = kicad::parse(&placed).unwrap();
            for (i, p) in b.parts.iter_mut().enumerate() {
                p.pos = Pt::new(p.pos.x + 0.000317 * i as f64, p.pos.y - 0.000001 * i as f64);
            }
            let loose = kicad::to_string(&b, &d, &kicad::SaveOptions::default());
            let at_loose = text(&ask(Json::obj(vec![("op", "pack".into()), ("board", loose.clone().into())])), "at");
            assert_eq!(text(&un(&made, &at_loose), "board"), loose);
            assert!(text(&un(&made, &at[..at.len() / 2]), "error").contains("damaged"));
            assert!(text(&un(&made, "Ä<b>"), "error").contains("damaged"));
            assert!(text(&un(&text(&synth(parts, seed + 1.0, w), "board"), &at), "error").contains("another version"));
        }
    }

    /// A board size given is kept; a side left out is chosen round the parts.
    #[test]
    fn sized_board() {
        let got = |s: String| Json::parse(&s).unwrap();
        let mut quiet = |_: &Json| {};
        let a = got(call(r#"{"op":"synth","parts":16,"seed":2}"#, &mut quiet));
        let board = a.get("board").and_then(|v| v.as_str()).unwrap().to_string();
        let size = |j: &Json| {
            let m = j.get("metrics").unwrap();
            (m.get("board_w").and_then(|v| v.as_f64()).unwrap(), m.get("board_h").and_then(|v| v.as_f64()).unwrap())
        };
        let place = |w: f64, h: f64| {
            let req = Json::obj(vec![("op", "place".into()), ("board", board.clone().into()), ("effort", 0.2.into()), ("width", w.into()), ("height", h.into())]).write();
            got(call(&req, &mut |_| {}))
        };
        assert_eq!(size(&place(60.0, 40.0)), (60.0, 40.0));
        let (w, h) = size(&place(70.0, 0.0));
        assert_eq!(w, 70.0);
        assert!(h > 5.0 && h < 70.0, "{h}");
        let (w, h) = size(&place(0.0, 0.0));
        assert!(w > 5.0 && h > 5.0);
    }

    /// Parts too many for the size given are said before anything is placed, with a size that does.
    #[test]
    fn full_board() {
        let ask = |j: Json| Json::parse(&call(&j.write(), &mut |_| {})).unwrap();
        let ok = |j: &Json| j.get("ok").and_then(|v| v.as_bool()).unwrap();
        let n = |j: &Json, k: &str| j.get(k).and_then(|v| v.as_f64()).unwrap();
        let synth = |parts: f64, w: f64, h: f64| ask(Json::obj(vec![("op", "synth".into()), ("parts", parts.into()), ("plcc", 2.0.into()), ("width", w.into()), ("height", h.into())]));
        let bad = synth(40.0, 40.0, 25.0);
        assert!(!ok(&bad) && bad.get("full").is_some(), "{}", bad.write());
        assert!(ok(&synth(40.0, n(&bad, "width"), n(&bad, "height"))), "{}", bad.write());
        // A share of the board asked for instead of a size.
        let dense = ask(Json::parse(r#"{"op":"synth","parts":150,"seed":57519,"fill":0.4}"#).unwrap());
        assert!(ok(&dense));
        let (b, _) = kicad::parse(dense.get("board").and_then(|v| v.as_str()).unwrap()).unwrap();
        let share = b.parts.iter().map(|p| p.body.area()).sum::<f64>() / b.bbox().area();
        assert!((0.36..0.41).contains(&share) && b.bbox().w() == n(&dense, "width"), "{share}");
        // A side too short for the largest part, the other chosen: that side alone grows.
        let thin = synth(16.0, 0.0, 12.0);
        assert!(!ok(&thin) && n(&thin, "width") == 0.0 && n(&thin, "height") > 12.0, "{}", thin.write());
        // A board made at no size, then one given: both placers say it, and where it fits, every
        // part comes to lie on the board, the headers too.
        let a = ask(Json::obj(vec![("op", "synth".into()), ("parts", 40.0.into()), ("plcc", 2.0.into())]));
        let board = a.get("board").and_then(|v| v.as_str()).unwrap().to_string();
        let sized = |op: &str, w: f64, h: f64| ask(Json::obj(vec![("op", op.into()), ("board", board.clone().into()), ("effort", 0.25.into()), ("cands", 8.0.into()), ("width", w.into()), ("height", h.into())]));
        assert!(sized("place", 40.0, 25.0).get("full").is_some() && sized("gplace", 40.0, 25.0).get("full").is_some());
        assert!(ok(&sized("gplace", 90.0, 45.0)));
        for (w, h) in [(90.0, 45.0), (70.0, 60.0), (0.0, 50.0)] {
            let p = sized("place", w, h);
            assert!(ok(&p), "{}", p.write());
            let (b, _) = kicad::parse(p.get("board").and_then(|v| v.as_str()).unwrap()).unwrap();
            let o = b.bbox();
            // Read back from round corners: the size to the arcs' rounding.
            let is = |have: f64, want: f64| (have - want).abs() < 1e-6;
            assert!((w == 0.0 || is(o.w(), w)) && is(o.h(), h), "{} x {}", o.w(), o.h());
            assert!(outline::corner_of(&b.edges).is_some(), "sharp corners on {w} x {h}");
            for q in &b.parts {
                assert!(within(q.abs_body(), o), "{} hangs over a board of {w} x {h}", q.refdes);
            }
        }
    }

    /// The GPU's way without a GPU: the board for it, a generation's plan from made-up figures,
    /// and a start put on the board, made free of overlap.
    #[test]
    fn gplace_ops() {
        let got = |s: String| Json::parse(&s).unwrap();
        let ok = |j: &Json| assert_eq!(j.get("ok").and_then(|v| v.as_bool()), Some(true), "{}", j.write());
        let mut quiet = |_: &Json| {};
        let a = got(call(r#"{"op":"synth","parts":20,"seed":5}"#, &mut quiet));
        let board = a.get("board").and_then(|v| v.as_str()).unwrap().to_string();
        // Routed first: the placement must take the old copper away.
        let routed = got(call(&Json::obj(vec![("op", "route".into()), ("board", board.into())]).write(), &mut quiet));
        ok(&routed);
        assert!(!routed.get("scene").and_then(|s| s.get("tracks")).unwrap().as_arr().is_empty());
        let board = routed.get("board").and_then(|v| v.as_str()).unwrap().to_string();
        let g = got(call(&Json::obj(vec![("op", "gplace".into()), ("board", board.clone().into()), ("cands", 16.0.into())]).write(), &mut quiet));
        ok(&g);
        let np = g.get("np").and_then(|v| v.as_f64()).unwrap() as usize;
        assert_eq!(g.get("pos0").unwrap().as_arr().len(), 16 * np * 2);
        assert_eq!(g.get("params").unwrap().as_arr().len(), 36);
        assert!(g.get("shader").and_then(|v| v.as_str()).unwrap().contains("fn anneal"));
        let score: Vec<Json> = (0..16).flat_map(|c| [Json::Num(100.0 + c as f64), Json::Num(0.0), Json::Num(0.0), Json::Num(100.0 + c as f64)]).collect();
        let e = got(call(&Json::obj(vec![("op", "gplace_evo".into()), ("score", Json::Arr(score))]).write(), &mut quiet));
        ok(&e);
        assert_eq!(e.get("E").unwrap().as_arr().len(), 9 * 16);
        assert_eq!(e.get("best").and_then(|v| v.as_f64()), Some(0.0));
        let pos: Vec<Json> = g.get("pos0").unwrap().as_arr()[..2 * np].to_vec();
        let turn: Vec<Json> = g.get("turn0").unwrap().as_arr()[..np].to_vec();
        let req = Json::obj(vec![("op", "gplace_apply".into()), ("board", board.into()), ("pos", Json::Arr(pos)), ("turn", Json::Arr(turn))]).write();
        let r = got(call(&req, &mut quiet));
        ok(&r);
        assert!(r.get("stats").and_then(|s| s.get("legalized")).is_some());
        let sc = r.get("scene").unwrap();
        assert!(sc.get("tracks").unwrap().as_arr().is_empty() && sc.get("vias").unwrap().as_arr().is_empty(), "the old copper stayed");
    }
}
