//! pcbcraft in a web page: the sandbox of pcbcraft.hardcraft.ai. A made-up board (`pcbcraft synth`)
//! is placed and routed in the browser, by the same engine as the command, compiled to WebAssembly;
//! nothing goes to a server.
//!
//! One call, `pcbcraft_call`, takes a request as JSON and gives an answer as JSON:
//!   {"op":"synth","parts":40,"seed":1,"layers":2,"placed":false}
//!   {"op":"place","board":TEXT,"seed":1,"effort":1}
//!   {"op":"route","board":TEXT,"router":"vinka"|"fluva","max_iter":40,"passes":3,"via_cost":2,...}
//!   {"op":"view","board":TEXT}
//! Each answer has the board as text ("board"), what to draw ("scene", as pcbcraft's app has it),
//! the board's figures ("metrics", as the queue keeps them) and "ok"; or "ok": false and "error".
//! While it works it tells the page how far it is through `pcbcraft_progress` (a line of JSON),
//! which the page's worker passes on to the page.

use pcbcraft::json::Json;
use pcbcraft::{drc, kicad, place, project, route, scene, synth};

/// The answer to one request, as JSON text.
pub fn call(req: &str, progress: &mut dyn FnMut(&Json)) -> String {
    let ans = match Json::parse(req).and_then(|r| answer(&r, progress)) {
        Ok(mut j) => {
            j.set("ok", true.into());
            j
        }
        Err(e) => Json::obj(vec![("ok", false.into()), ("error", e.into())]),
    };
    ans.write()
}

fn num(r: &Json, k: &str) -> Option<f64> {
    r.get(k).and_then(|v| v.as_f64()).filter(|v| v.is_finite())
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
        return shown(&synth::board(&p), None);
    }
    let text = r.get("board").and_then(|v| v.as_str()).ok_or("a request names its board")?;
    let (mut b, doc) = kicad::parse(text)?;
    let mut stats = Json::obj(vec![]);
    let mut save = kicad::SaveOptions::default();
    match op {
        "view" => {}
        "place" => {
            let mut p = place::PlaceParams::default();
            if let Some(v) = num(r, "seed") {
                p.seed = v.max(0.0) as u64;
            }
            if let Some(v) = num(r, "effort") {
                p.effort = v.clamp(0.1, 10.0);
            }
            // The board drawn round what was placed, as `pcbcraft place --fit` does; "fit": false keeps it.
            p.fit = r.get("fit").and_then(|v| v.as_bool()).unwrap_or(true);
            let rep = place::place(&mut b, &p, &mut |_, st| {
                progress(&Json::obj(vec![("op", "place".into()), ("step", st.step.into()), ("steps", st.steps.into()), ("wire", st.wire.into())]));
                true
            });
            stats = Json::obj(vec![("wire_before", rep.wire_before.into()), ("wire_after", rep.wire_after.into()), ("ms", (rep.ms as f64).into())]);
            if p.fit {
                save.outline = Some(rep.region);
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
            let r = route::route(&mut b, &p, &mut |_, st| {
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
        _ => return Err(format!("no op {op}: synth, place, route or view")),
    }
    let text = kicad::to_string(&b, &doc, &save);
    let mut j = shown(&text, Some(stats))?;
    j.set("op", op.into());
    Ok(j)
}

/// A board as the page has it: its text, what to draw, its figures.
fn shown(text: &str, stats: Option<Json>) -> Result<Json, String> {
    let (b, _) = kicad::parse(text)?;
    let rep = drc::check(&b);
    let mut sc = scene::scene(&b);
    sc.set("airwires", scene::lines(&rep.airwires));
    let mut j = Json::obj(vec![("board", text.into()), ("scene", sc), ("metrics", project::characterize(&b, &rep))]);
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
        let out = super::call(&req, &mut |j| {
            let s = j.write();
            // SAFETY: a function of the page that reads `len` bytes at `ptr` and keeps nothing.
            unsafe { pcbcraft_progress(s.as_ptr(), s.len()) }
        });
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
            let req = Json::obj(vec![("op", "route".into()), ("board", placed.clone().into()), ("router", router.into())]).write();
            let r = got(call(&req, &mut |_| said += 1));
            assert_eq!(r.get("ok").and_then(|v| v.as_bool()), Some(true), "{router}: {}", r.write());
            assert!(said > 0, "{router} told nothing on the way");
            let m = r.get("metrics").unwrap();
            assert!(m.get("tracks").is_some() || m.get("track_mm").is_some(), "{router}: {}", m.write());
            assert!(r.get("scene").and_then(|s| s.get("tracks")).is_some());
        }
        let bad = got(call(r#"{"op":"nothing"}"#, &mut quiet));
        assert_eq!(bad.get("ok").and_then(|v| v.as_bool()), Some(false));
    }
}
