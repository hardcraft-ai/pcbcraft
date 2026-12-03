// SPDX-License-Identifier: Apache-2.0
//! Restore points and the board file: nothing a person made is written over without a copy, and a
//! result can be kept as a point without touching the file at all.

#![cfg(unix)]

use pcbcraft::json::Json;
use pcbcraft::project::Project;
use pcbcraft::synth::{self, SynthParams};

#[test]
fn the_file_is_the_persons() {
    // Restore points are kept only inside the workspace.
    std::env::set_var("PCBCRAFT_HOME", std::env::temp_dir());
    let dir = std::env::temp_dir().join(format!("pcbcraft-project-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(args).status().unwrap().success());
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "test"]);
    git(&["config", "user.email", "test@example.org"]);

    let file = dir.join("board.kicad_pcb");
    let original = synth::board(&SynthParams { parts: 12, seed: 1, layers: 2, placed: true });
    std::fs::write(&file, &original).unwrap();
    let project = Project::of(&file);

    // A result kept as a point: the file stays as it was, the point holds the result.
    let result = synth::board(&SynthParams { parts: 12, seed: 2, layers: 2, placed: true });
    let draft = project.save_draft("route", "", Json::Null, Json::Null, &result).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    assert_eq!(project.point_text(draft.id).unwrap(), result);

    // Before the file is written over, what it held becomes a point; once it is one, not again.
    let before = project.keep_before_change().unwrap().expect("the original is kept");
    assert_eq!(project.point_text(before.id).unwrap(), original);
    assert!(project.keep_before_change().unwrap().is_none());

    // Going back to the draft writes the file; going back to the original brings it back whole.
    project.restore(draft.id).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), result);
    project.restore(before.id).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    assert_eq!(project.points().len(), 4);

    // A point keeps the command line that made it, to be run again (pcbcraft session).
    pcbcraft::project::set_command(vec!["route".into(), "board.kicad_pcb".into(), "--link".into(), "SDA".into()]);
    let p = project.save_point("route", "", Json::Null, Json::Null).unwrap();
    let read = project.points().into_iter().find(|q| q.id == p.id).unwrap();
    assert_eq!(read.cmd, vec!["route", "board.kicad_pcb", "--link", "SDA"]);
    let _ = std::fs::remove_dir_all(&dir);
}
