// SPDX-License-Identifier: Apache-2.0
//! PCBCraft app: the engine behind a window. The work itself is the engine's (`session`), the same
//! as `pcbcraft serve` gives an editor's tab; here are the window's own commands and the commands
//! of the page handed through.

use pcbcraft::json::Json;
use pcbcraft::session::{self, App, Events};
use tauri::{AppHandle, Emitter, Manager, State};

/// The page's events, sent to the window.
fn events(app: &AppHandle) -> Events {
    let app = app.clone();
    Events::new(move |event, payload| {
        let _ = app.emit(event, payload);
    })
}

#[tauri::command]
fn startup_path() -> Option<String> {
    std::env::args().skip(1).find(|a| a.ends_with(".kicad_pcb") || a.ends_with(".kicad_sch") || a.ends_with(".kicad_pro") || a.ends_with(".brd"))
}

/// Unattended run from the command line:
/// `PCBCraft BOARD.kicad_pcb --auto place,route,optimize --snapshot OUT.png --view layers --quit`
/// runs the stages with their default parameters, saves pictures of the 3D view and closes.
/// `--set "p_charge=3,1,30;p_any=1"` gives fields of the panel their values first.
/// `--branch NAME` goes over to that branch of the project first, starting it when it is new.
#[tauri::command]
fn startup_script() -> String {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let val = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    Json::obj(vec![
        ("auto", Json::Arr(val("--auto").unwrap_or_default().split(',').filter(|s| !s.is_empty()).map(|s| s.into()).collect())),
        ("snapshot", val("--snapshot").unwrap_or_default().into()),
        ("view", val("--view").unwrap_or_default().into()),
        ("set", val("--set").unwrap_or_default().into()),
        ("move", val("--move").unwrap_or_default().into()),
        ("drag", val("--drag").unwrap_or_default().into()),
        ("hide", val("--hide").unwrap_or_default().into()),
        ("pick", val("--pick").unwrap_or_default().into()),
        ("rip", args.iter().any(|a| a == "--rip").into()),
        ("rest", args.iter().any(|a| a == "--rest").into()),
        ("undo", val("--undo").unwrap_or_default().into()),
        ("branch", val("--branch").unwrap_or_default().into()),
        ("outside", val("--outside").unwrap_or_default().into()),
        ("quit", args.iter().any(|a| a == "--quit").into()),
        ("build", env!("PCBCRAFT_BUILD").into()),
    ])
    .write()
}

fn base64(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' => continue,
            _ => return Err("bad base64".into()),
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

/// Save a picture the page made of its 3D view (a PNG data URL).
#[tauri::command]
fn save_png(path: String, data: String) -> Result<(), String> {
    let b64 = data.split_once(',').map(|x| x.1).unwrap_or(&data);
    std::fs::write(&path, base64(b64)?).map_err(|e| format!("{path}: {e}"))
}

#[tauri::command]
fn quit(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn workspace_list() -> String {
    session::workspace_list()
}

#[tauri::command]
fn workspace_place(path: String) -> Result<String, String> {
    session::workspace_place(path)
}

#[tauri::command]
fn adopt_project(path: String) -> Result<String, String> {
    session::adopt_project(path)
}

#[tauri::command]
fn branch_new(name: String, state: State<App>) -> Result<String, String> {
    session::branch_new(name, &state)
}

#[tauri::command]
fn branch_switch(name: String, save: bool, state: State<App>) -> Result<String, String> {
    session::branch_switch(name, save, &state)
}

#[tauri::command]
fn branch_delete(name: String, state: State<App>) -> Result<String, String> {
    session::branch_delete(name, &state)
}

#[tauri::command]
fn open_board(path: String, state: State<App>) -> Result<String, String> {
    session::open_board(path, &state)
}

#[tauri::command]
fn board_from_schematic(path: String, layers: usize, accept_erc: Option<bool>) -> Result<String, String> {
    session::board_from_schematic(path, layers, accept_erc)
}

#[tauri::command]
fn take_after(path: String, state: State<App>) -> Result<String, String> {
    session::take_after(path, &state)
}

#[tauri::command]
fn read_model(path: String, state: State<App>) -> Result<String, String> {
    session::read_model(path, &state)
}

#[tauri::command]
fn set_layers(layers: usize, stackup: Option<String>, thickness: Option<f64>, state: State<App>) -> Result<String, String> {
    session::set_layers(layers, stackup, thickness, &state)
}

#[tauri::command]
fn set_vias(covered: bool, state: State<App>) -> Result<String, String> {
    session::set_vias(covered, &state)
}

#[tauri::command]
fn set_planes(count: usize, state: State<App>) -> Result<String, String> {
    session::set_planes(count, &state)
}

#[tauri::command]
fn place_silk(height: f64, min_height: f64, over_vias: bool, pad_gap: f64, leader: f64, matrix: bool, state: State<App>) -> Result<String, String> {
    session::place_silk(height, min_height, over_vias, pad_gap, leader, matrix, &state)
}

#[tauri::command]
fn strip_silk(state: State<App>) -> Result<String, String> {
    session::strip_silk(&state)
}

#[tauri::command]
fn match_lengths(amplitude: f64, state: State<App>) -> Result<String, String> {
    session::match_lengths(amplitude, &state)
}

#[tauri::command]
fn make_fab(state: State<App>) -> Result<String, String> {
    session::make_fab(&state)
}

#[tauri::command]
fn mark_board(name: String, code: String, module: f64, label: String, side: String, again: bool, logo: String, logo_width: f64, state: State<App>) -> Result<String, String> {
    session::mark_board(name, code, module, label, side, again, logo, logo_width, &state)
}

#[tauri::command]
fn release_board(note: String, accept: bool, state: State<App>) -> Result<String, String> {
    session::release_board(note, accept, &state)
}

#[tauri::command]
fn make_proof(paper: String, state: State<App>) -> Result<String, String> {
    session::make_proof(paper, None, &state)
}

#[tauri::command]
fn board_view(state: State<App>) -> Result<String, String> {
    session::board_view(&state)
}

#[tauri::command]
fn propose_size(params: String, state: State<App>) -> Result<String, String> {
    session::propose_size(params, &state)
}

#[tauri::command]
fn run_place(params: String, app: AppHandle, state: State<App>) -> Result<(), String> {
    session::run_place(params, events(&app), &state)
}

/// Placing on the GPU natively (wgpu): the app drives the GPU on every machine, whether its view
/// has WebGPU or not (WKWebView has none before macOS 26), and sends the page the best candidates
/// to draw while they move.
#[tauri::command]
fn run_gplace(params: String, app: AppHandle, state: State<App>) -> Result<(), String> {
    // What this GPU gives goes with the request: the engine sizes the run by it.
    let g = pcbcraft_gplace::gpu::Gpu::new()?;
    let mut j = pcbcraft::json::Json::parse(&params)?;
    j.set("max_binding", (g.limits.binding as f64).into());
    j.set("max_workgroup", (g.limits.workgroup as f64).into());
    let params = j.write();
    session::run_gplace(
        params,
        events(&app),
        &state,
        Box::new(move |pr, run, pos0, turn0, look| {
            let mut last = std::time::Instant::now();
            let o = g.run(pr, run, pos0, turn0, 1, &mut |s| {
                // A few looks a second: each one is a read back from the GPU and a message.
                if last.elapsed().as_millis() < 90 {
                    return true;
                }
                last = std::time::Instant::now();
                look(pcbcraft_gplace::gpu::look_json(pr.np, s, 49))
            });
            let (b, np) = (o.best(), pr.np);
            Ok((o.pos[b * np..(b + 1) * np].to_vec(), o.turn[b * np..(b + 1) * np].to_vec()))
        }),
    )
}

#[tauri::command]
fn run_route(params: String, app: AppHandle, state: State<App>) -> Result<(), String> {
    session::run_route(params, events(&app), &state)
}

#[tauri::command]
fn corridor_preview(params: String, state: State<App>) -> Result<String, String> {
    session::corridor_preview(params, &state)
}

#[tauri::command]
fn corridor_route(params: String, state: State<App>) -> Result<String, String> {
    session::corridor_route(params, &state)
}

#[tauri::command]
fn run_optimize(params: String, app: AppHandle, state: State<App>) -> Result<(), String> {
    session::run_optimize(params, events(&app), &state)
}

#[tauri::command]
fn edit_part(index: usize, x: f64, y: f64, rot: f64, locked: bool, state: State<App>) -> Result<(), String> {
    session::edit_part(index, x, y, rot, locked, &state)
}

#[tauri::command]
fn undo(state: State<App>) -> Result<String, String> {
    session::undo(&state)
}

#[tauri::command]
fn redo(state: State<App>) -> Result<String, String> {
    session::redo(&state)
}

#[tauri::command]
fn move_part(index: usize, x: f64, y: f64, rot: f64, params: String, state: State<App>) -> Result<String, String> {
    session::move_part(index, x, y, rot, params, &state)
}

#[tauri::command]
fn rip_net(net: usize, x: f64, y: f64, state: State<App>) -> Result<String, String> {
    session::rip_net(net, x, y, &state)
}

#[tauri::command]
fn save_edits(note: String, state: State<App>) -> Result<String, String> {
    session::save_edits(note, &state)
}

#[tauri::command]
fn restore_point(id: usize, state: State<App>) -> Result<String, String> {
    session::restore_point(id, &state)
}

#[tauri::command]
fn start_over(state: State<App>) -> Result<String, String> {
    session::start_over(&state)
}

#[tauri::command]
fn reset_plan(state: State<App>) -> Result<String, String> {
    session::reset_plan(&state)
}

#[tauri::command]
fn reset_project(state: State<App>) -> Result<String, String> {
    session::reset_project(&state)
}

#[tauri::command]
fn remove_project(state: State<App>) -> Result<String, String> {
    session::remove_project(&state)
}

#[tauri::command]
fn open_in_kicad(state: State<App>) -> Result<(), String> {
    session::open_in_kicad(&state)
}

#[tauri::command]
fn memory(state: State<App>) -> String {
    session::memory(&state)
}

#[tauri::command]
fn outside_change(state: State<App>) -> Result<String, String> {
    session::outside_change(&state)
}

#[tauri::command]
fn outside_answer(answer: String, lock: bool, name: String, scope: String, said: String, state: State<App>) -> Result<String, String> {
    session::outside_answer(answer, lock, name, scope, said, &state)
}

#[tauri::command]
fn habit_switch(name: String, on: bool, state: State<App>) -> Result<String, String> {
    session::habit_switch(name, on, &state)
}

#[tauri::command]
fn habit_drop(name: String, state: State<App>) -> Result<String, String> {
    session::habit_drop(name, &state)
}

#[tauri::command]
fn habit_work(name: String, app: AppHandle, state: State<App>) -> Result<(), String> {
    session::habit_work(name, events(&app), &state)
}

#[tauri::command]
fn habit_finish(name: String, app: AppHandle, state: State<App>) -> Result<(), String> {
    session::habit_finish(name, events(&app), &state)
}

#[tauri::command]
fn copper_edit(edit: String, state: State<App>) -> Result<String, String> {
    session::copper_edit(edit, &state)
}

#[tauri::command]
fn hits_answer(answer: String, which: Vec<usize>, said: String, app: AppHandle, state: State<App>) -> Result<String, String> {
    session::hits_answer(answer, which, said, events(&app), &state)
}

#[tauri::command]
fn hits_habit(name: String, scope: String, said: String, state: State<App>) -> Result<String, String> {
    session::hits_habit(name, scope, said, &state)
}

#[tauri::command]
fn stop_run(state: State<App>) {
    session::stop_run(&state)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // The GPU is driven in this process: a routing that asks the placement again between its
    // stages (a trial) needs no pcbcraft-gpu beside the app.
    pcbcraft::gplace::ask::set_driver(Box::new(|q, out| {
        pcbcraft_gplace::answer(q, &mut |j| {
            out(j);
            true
        })
    }));
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(App::default())
        .invoke_handler(tauri::generate_handler![
            startup_path,
            startup_script,
            save_png,
            quit,
            workspace_list,
            workspace_place,
            adopt_project,
            branch_new,
            branch_switch,
            branch_delete,
            open_board,
            board_from_schematic,
            take_after,
            read_model,
            set_layers,
            set_vias,
            set_planes,
            place_silk,
            strip_silk,
            match_lengths,
            make_fab,
            mark_board,
            release_board,
            make_proof,
            board_view,
            propose_size,
            run_place,
            run_gplace,
            run_route,
            corridor_preview,
            corridor_route,
            run_optimize,
            stop_run,
            edit_part,
            undo,
            redo,
            move_part,
            rip_net,
            save_edits,
            restore_point,
            start_over,
            reset_plan,
            reset_project,
            remove_project,
            open_in_kicad,
            memory,
            outside_change,
            outside_answer,
            habit_switch,
            habit_drop,
            habit_work,
            habit_finish,
            copper_edit,
            hits_answer,
            hits_habit
        ])
        .setup(|app| {
            let _ = app.get_webview_window("main");
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("PCBCraft could not start");
}
