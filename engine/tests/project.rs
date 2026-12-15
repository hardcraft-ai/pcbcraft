// SPDX-License-Identifier: Apache-2.0
//! Restore points and the board file: nothing a person made is written over without a copy, and a
//! result can be kept as a point without touching the file at all.

#![cfg(unix)]

use pcbcraft::json::Json;
use pcbcraft::project::{self, Project};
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
    let original = synth::board(&SynthParams { parts: 12, seed: 1, layers: 2, placed: true, ..Default::default() });
    std::fs::write(&file, &original).unwrap();
    let project = Project::of(&file);

    // A result kept as a point: the file stays as it was, the point holds the result.
    let result = synth::board(&SynthParams { parts: 12, seed: 2, layers: 2, placed: true, ..Default::default() });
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

/// Where the open links gather (GitHub #13): every end of an open link in one cell, the fullest
/// first, with the parts they are at; kept with the figures of a restore point.
#[test]
fn the_ends_of_open_links_are_counted_by_cell() {
    let (b, _) = pcbcraft::kicad::parse(&synth::board(&SynthParams { parts: 20, seed: 4, layers: 2, placed: true, ..Default::default() })).unwrap();
    let rep = pcbcraft::drc::check(&b);
    assert!(!rep.airwires.is_empty());
    let hot = project::hot_cells(&b, &rep, 3.0);
    assert_eq!(hot.iter().map(|h| h.ends).sum::<usize>(), 2 * rep.airwires.len());
    assert!(hot.windows(2).all(|w| w[0].ends >= w[1].ends));
    assert!(!hot[0].parts.is_empty());
    let area = pcbcraft::room::parse_area(&hot[0].area()).unwrap();
    assert!((area.w() - 3.0).abs() < 1e-9);
    let m = project::characterize(&b, &rep);
    assert!(m.get("hot").is_some() && m.get("open_by_part").is_some());
}

/// Reset (#13, item 6): the branch brought in line with its remote. The restore points made here
/// and a change not committed go, the board is the remote's again, and the history as it was is
/// kept in a bundle first. Without a remote it is refused.
#[test]
fn reset_brings_the_branch_to_its_remote() {
    std::env::set_var("PCBCRAFT_HOME", std::env::temp_dir());
    let base = std::env::temp_dir().join(format!("pcbcraft-reset-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (dir, remote) = (base.join("card"), base.join("card.git"));
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(args).status().unwrap().success(), "git {args:?}");
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "test"]);
    git(&["config", "user.email", "test@example.org"]);
    let file = dir.join("card.kicad_pcb");
    let original = synth::board(&SynthParams { parts: 12, seed: 1, layers: 2, placed: true, ..Default::default() });
    std::fs::write(&file, &original).unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "the card"]);
    let project = Project::of(&file);
    assert!(project.reset_plan().unwrap_err().contains("no remote"), "refused without a remote");

    assert!(std::process::Command::new("git").args(["init", "-q", "--bare"]).arg(&remote).status().unwrap().success());
    git(&["remote", "add", "origin", &remote.to_string_lossy()]);
    git(&["push", "-q", "-u", "origin", "main"]);

    // Two restore points of other boards, and a change not committed.
    for seed in [2, 3] {
        std::fs::write(&file, synth::board(&SynthParams { parts: 12, seed, layers: 2, placed: true, ..Default::default() })).unwrap();
        project.save_point("route", "", Json::Null, Json::Null).unwrap();
    }
    std::fs::write(&file, "changed").unwrap();
    let plan = project.reset_plan().unwrap();
    assert_eq!((plan.points, plan.commits, plan.changed, plan.behind), (2, 0, 1, 0), "{plan:?}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "changed", "a plan changes nothing");

    let (done, bundle) = project.reset().unwrap();
    assert_eq!(done.points, 2);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    assert!(project.points().is_empty());
    assert!(bundle.is_file());
    // The bundle holds the points that went.
    let heads = std::process::Command::new("git").arg("-C").arg(&dir).args(["bundle", "list-heads"]).arg(&bundle).output().unwrap();
    assert!(String::from_utf8_lossy(&heads.stdout).contains("refs/heads/main"));
    assert_eq!(project.reset_plan().unwrap().points, 0, "nothing left to go");
    let _ = std::fs::remove_dir_all(&base);
}
