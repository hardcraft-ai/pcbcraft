// SPDX-License-Identifier: Apache-2.0
//! The app's Optimise on a board that was not routed in this session: the copper is pulled tight
//! where it lies, and the result is a restore point like any other.

use pcbcraft::json::Json;
use pcbcraft::session::{self, App, Events};
use std::sync::mpsc;
use std::time::Duration;

#[test]
fn optimise_pulls_a_board_routed_elsewhere_tight() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-app-optimise-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("detour")).unwrap();
    // The folder is the workspace of this test: the app changes nothing outside one.
    std::env::set_var("PCBCRAFT_HOME", &dir);
    // A machine where git has not been told who its user is: the restore point is saved all the
    // same, under a name the project gets of its own.
    let nobody = dir.join("gitconfig");
    std::fs::write(&nobody, "[user]\n\tuseConfigOnly = true\n").unwrap();
    std::env::set_var("GIT_CONFIG_GLOBAL", &nobody);
    std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    for k in ["GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL", "GIT_COMMITTER_NAME", "GIT_COMMITTER_EMAIL", "EMAIL"] {
        std::env::remove_var(k);
    }
    let path = dir.join("detour").join("detour.kicad_pcb");
    // Two pads on one line, and a track between them that goes up and comes back down.
    let pts = [(5.0, 10.0), (8.0, 10.0), (10.0, 8.0), (10.0, 6.0), (10.2, 6.0), (14.2, 10.0), (15.0, 10.0)];
    let tracks: String = pts.windows(2).map(|w| format!("  (segment (start {} {}) (end {} {}) (width 0.2) (layer \"F.Cu\") (net 1))\n", w[0].0, w[0].1, w[1].0, w[1].1)).collect();
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (gr_rect (start 0 0) (end 30 30) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "p" (layer "F.Cu") (at 5 10) (property "Reference" "P1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "p" (layer "F.Cu") (at 15 10) (property "Reference" "P2" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
{tracks})"#
    );
    std::fs::write(&path, text).unwrap();

    let app = App::default();
    let opened = Json::parse(&session::open_board(path.to_string_lossy().to_string(), &app).unwrap()).unwrap();
    assert_eq!(opened.get("can_optimize").and_then(|v| v.as_bool()), Some(false));
    assert_eq!(opened.get("can_tighten").and_then(|v| v.as_bool()), Some(true), "routed in full: Optimise has work");
    assert_eq!(opened.get("tracks").map(|v| v.as_arr().len()), Some(6));

    let (tx, rx) = mpsc::channel();
    let events = Events::new(move |name, payload| {
        if name == "done" {
            let _ = tx.send(payload);
        }
    });
    session::call(&app, &events, "run_optimize", &Json::obj(vec![("params", "{}".into())])).unwrap();
    let done = Json::parse(&rx.recv_timeout(Duration::from_secs(60)).expect("the run ends")).unwrap();
    assert!(done.get("error").is_none(), "{}", done.write());
    assert_eq!(done.get("tracks").map(|v| v.as_arr().len()), Some(1), "one straight track");
    let m = done.get("metrics").unwrap();
    assert_eq!(m.get("unconnected_links").and_then(|v| v.as_f64()), Some(0.0));
    assert!((m.get("track_mm").and_then(|v| v.as_f64()).unwrap() - 10.0).abs() < 0.05, "{}", m.write());
    let _ = std::fs::remove_dir_all(&dir);
}
