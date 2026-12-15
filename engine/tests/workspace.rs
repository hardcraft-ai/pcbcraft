// SPDX-License-Identifier: Apache-2.0
//! The workspace: a project is taken in as a copy that becomes a repository of its own, the folder
//! it came from is not written to, nothing outside the workspace gets a history, and branches hold
//! different takes on one board.

#![cfg(unix)]

use pcbcraft::json::Json;
use pcbcraft::project::Project;
use pcbcraft::synth::{self, SynthParams};
use pcbcraft::workspace::{self, AdoptParams};
use std::path::{Path, PathBuf};

/// Every file under a folder with its size and the moment it was last changed.
fn snapshot(dir: &Path) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap().map(|e| e.unwrap()) {
            let m = e.metadata().unwrap();
            if m.is_dir() {
                todo.push(e.path());
            }
            out.push((e.path(), m.len(), m.modified().unwrap()));
        }
    }
    out.sort();
    out
}

#[test]
fn a_project_is_taken_in_and_the_old_folder_left_alone() {
    let base = std::env::temp_dir().join(format!("pcbcraft-workspace-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (old, home) = (base.join("archive/widget"), base.join("home"));
    std::env::set_var("PCBCRAFT_HOME", &home);

    // An old project folder as people keep them: the project, papers, plots, backups, a script.
    let board = |seed| synth::board(&SynthParams { parts: 12, seed, layers: 2, placed: true, ..Default::default() });
    let put = |rel: &str, text: &str| {
        let f = old.join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    };
    put("widget.kicad_pro", "{}\n");
    put("widget.kicad_pcb", &board(1));
    put("widget.pretty/pad.kicad_mod", "(footprint \"pad\")\n");
    put("fp-lib-table", "(fp_lib_table (lib (name \"widget\")(type \"KiCad\")(uri \"${KIPRJMOD}/widget.pretty\")) (lib (name \"far\")(type \"KiCad\")(uri \"/elsewhere/far.pretty\")))\n");
    put("generate.py", "print('the schematic is made by this')\n");
    put("notes.pdf", "%PDF-1.4\n");
    put("doc/datasheet.pdf", "%PDF-1.4\n");
    put("gerber/widget-F_Cu.gbr", "G04*\n");
    put("widget-top-pos.csv", "Ref,X,Y\n");
    put("measurements.csv", "t,v\n");
    put("README.md", "# widget\n");
    put("widget-backups/widget-2020.zip", "old\n");
    put("fp-info-cache", "0\n");
    put("pcbcraft-log.jsonl", "{\"id\":1,\"time\":\"\",\"stage\":\"place\"}\n");
    let before = snapshot(&old);

    // A look first changes nothing anywhere.
    let dry = workspace::adopt(&old, &AdoptParams { dry: true, ..Default::default() }).unwrap();
    assert!(!dry.written && !home.exists());

    let rep = workspace::adopt(&old.join("widget.kicad_pcb"), &AdoptParams::default()).unwrap();
    assert!(rep.written);
    let dir = home.join("widget");
    let to = |from: &str| rep.files.iter().find(|f| f.from == from).map(|f| f.to.clone()).unwrap_or_else(|| panic!("{from} was not taken"));
    // The project and everything that may be read by its place keeps its layout under kicad/.
    assert_eq!(to("widget.kicad_pcb"), "kicad/widget.kicad_pcb");
    assert_eq!(to("widget.pretty/pad.kicad_mod"), "kicad/widget.pretty/pad.kicad_mod");
    assert_eq!(to("fp-lib-table"), "kicad/fp-lib-table");
    assert_eq!(to("generate.py"), "kicad/generate.py");
    // Papers, old output, and what belongs at the top of a repository.
    assert_eq!(to("notes.pdf"), "doc/notes.pdf");
    assert_eq!(to("doc/datasheet.pdf"), "doc/datasheet.pdf");
    assert_eq!(to("measurements.csv"), "doc/measurements.csv");
    assert_eq!(to("gerber/widget-F_Cu.gbr"), "fab-old/widget-F_Cu.gbr");
    assert_eq!(to("widget-top-pos.csv"), "fab-old/widget-top-pos.csv");
    assert_eq!(to("README.md"), "README.md");
    for f in &rep.files {
        assert!(dir.join(&f.to).is_file(), "{} is missing", f.to);
    }
    // Backups, KiCad's caches and the restore points of the old folder stay behind, each with a reason.
    for gone in ["widget-backups/", "fp-info-cache", "pcbcraft-log.jsonl"] {
        assert!(rep.left.iter().any(|(f, why)| f == gone && !why.is_empty()), "{gone} should have stayed behind");
    }
    assert_eq!(rep.outside, vec!["/elsewhere/far.pretty".to_string()]);
    assert_ne!(rep.netlist, "differs");
    assert_eq!(rep.board.as_deref(), Some(dir.join("kicad/widget.kicad_pcb").as_path()));

    // The copy is the original byte for byte and keeps its date; the old folder is as it was.
    assert_eq!(std::fs::read(dir.join("kicad/widget.kicad_pcb")).unwrap(), std::fs::read(old.join("widget.kicad_pcb")).unwrap());
    assert_eq!(std::fs::metadata(dir.join("doc/notes.pdf")).unwrap().modified().unwrap(), std::fs::metadata(old.join("notes.pdf")).unwrap().modified().unwrap());
    assert_eq!(snapshot(&old), before);

    // Where and when everything came from is written down, and the whole is one commit.
    let origin = Json::parse(&std::fs::read_to_string(dir.join(workspace::ORIGIN_FILE)).unwrap()).unwrap();
    assert_eq!(origin.get("from").and_then(|f| f.as_str()), Some(std::fs::canonicalize(&old).unwrap().to_str().unwrap()));
    assert!(origin.get("taken").and_then(|t| t.as_str()).is_some_and(|t| t.ends_with('Z')));
    assert_eq!(origin.get("files").map(|f| f.as_arr().len()), Some(rep.files.len()));
    let git = |args: &[&str]| String::from_utf8(std::process::Command::new("git").arg("-C").arg(&dir).args(args).output().unwrap().stdout).unwrap();
    assert_eq!(git(&["rev-list", "--count", "HEAD"]).trim(), "1");
    assert!(git(&["status", "--porcelain"]).is_empty());

    // The same project is not taken twice under one name, and is known by where it came from.
    assert!(workspace::adopt(&old, &AdoptParams::default()).is_err());
    assert_eq!(workspace::taken_from(&old).map(|p| p.name), Some("widget".to_string()));
    assert_eq!(workspace::find("widget").and_then(|p| p.board), rep.board);

    // Outside the workspace nothing gets a history: no repository, no log, the file as it was.
    let loose = old.join("widget.kicad_pcb");
    let outside = Project::of(&loose);
    assert!(outside.save_draft("route", "", Json::Null, Json::Null, &board(2)).is_err());
    assert!(outside.keep_before_change().is_err());
    assert_eq!(snapshot(&old), before);

    // Branches: two takes on the board, each with its own points, numbered apart.
    let file = rep.board.clone().unwrap();
    let project = Project::of(&file);
    let first = project.save_point("place", "", Json::Null, Json::Null).unwrap();
    project.branch_new("narrow").unwrap();
    assert_eq!(project.branch().unwrap(), "narrow");
    std::fs::write(&file, board(2)).unwrap();
    let second = project.save_point("place", "", Json::Null, Json::Null).unwrap();
    // Work left on disk without a point is not lost by going over to another branch.
    std::fs::write(&file, board(3)).unwrap();
    assert!(project.branch_switch("main").unwrap());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), board(1));
    let third = project.save_point("manual", "", Json::Null, Json::Null).unwrap();
    assert!(first.id < second.id && second.id < third.id);
    assert_eq!(project.points().len(), 2);
    project.branch_switch("narrow").unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), board(3));
    assert_eq!(project.point_text(second.id).unwrap(), board(2));
    let branches = project.branches().unwrap();
    assert_eq!(branches.iter().map(|b| (b.name.as_str(), b.current, b.points)).collect::<Vec<_>>(), vec![("narrow", true, 2), ("main", false, 2)]);
    assert!(project.branch_delete("narrow").is_err());
    project.branch_switch("main").unwrap();
    project.branch_delete("narrow").unwrap();
    assert_eq!(project.branches().unwrap().len(), 1);

    // A board drawn in Eagle, in a folder that holds another one: only the files named after it
    // are taken, its own files under eagle/, and the board is to be KiCad's conversion of it.
    // (The conversion itself needs KiCad and is not run here.)
    let eagle = base.join("archive/eagle");
    let put = |rel: &str, text: &str| {
        std::fs::create_dir_all(eagle.join(rel).parent().unwrap()).unwrap();
        std::fs::write(eagle.join(rel), text).unwrap();
    };
    let xml = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE eagle SYSTEM \"eagle.dtd\">\n<eagle version=\"6.1\"><drawing><board><plain><hole x=\"1\" y=\"1\" drill=\"3\"/></plain><elements><element name=\"R1\" library=\"x\" package=\"R0603\" x=\"0\" y=\"0\"/><element name=\"C1\" library=\"x\" package=\"C0603\" x=\"2\" y=\"0\"/></elements><signals><signal name=\"GND\"></signal></signals></board></drawing></eagle>\n";
    put("lamp.brd", xml);
    put("lamp.sch", xml);
    put("lamp.b#1", xml);
    put("lamp-rev2.pdf", "%PDF-1.4\n");
    put("lamp.lbr", xml);
    put("other.brd", xml);
    put("other.sch", xml);
    put("notes.txt", "about all of them\n");
    std::fs::write(eagle.join("old.brd"), [0x10u8, 0x80, 0x5e, 0, 0, 0]).unwrap();
    assert!(pcbcraft::eagle::is_eagle(&eagle.join("lamp.brd")) && !pcbcraft::eagle::is_eagle(&eagle.join("old.brd")));
    assert!(pcbcraft::eagle::is_old_eagle(&eagle.join("old.brd")));
    assert_eq!(pcbcraft::eagle::counts(&eagle.join("lamp.brd")), pcbcraft::eagle::Counts { parts: 3, nets: 1 });
    let seen = snapshot(&eagle);
    let plan = workspace::adopt(&eagle.join("lamp.brd"), &AdoptParams { dry: true, ..Default::default() }).unwrap();
    assert!(plan.eagle);
    let mut went: Vec<(&str, &str)> = plan.files.iter().map(|f| (f.from.as_str(), f.to.as_str())).collect();
    went.sort();
    assert_eq!(went, vec![("lamp-rev2.pdf", "doc/lamp-rev2.pdf"), ("lamp.brd", "eagle/lamp.brd"), ("lamp.lbr", "eagle/lamp.lbr"), ("lamp.sch", "eagle/lamp.sch")]);
    assert!(plan.left.iter().any(|(f, _)| f == "lamp.b#1"));
    assert!(plan.left.iter().any(|(f, why)| f.contains("other files") && why.contains("several boards")));
    assert_eq!(plan.board.as_deref(), Some(home.join("lamp/kicad/lamp.kicad_pcb").as_path()));
    // A folder of several boards does not say which one is meant; a board from before Eagle 6
    // is named for what it is.
    assert!(workspace::adopt(&eagle, &AdoptParams { dry: true, ..Default::default() }).unwrap_err().contains("several Eagle boards"));
    assert!(workspace::adopt(&eagle.join("old.brd"), &AdoptParams { dry: true, ..Default::default() }).unwrap_err().contains("before version 6"));
    assert_eq!(snapshot(&eagle), seen);

    let _ = std::fs::remove_dir_all(&base);
}
