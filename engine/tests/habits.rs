// SPDX-License-Identifier: Apache-2.0
//! A change made by hand is seen for what it is, taken or put back, and made a habit that the
//! stages follow while it is on.

#![cfg(unix)]

use pcbcraft::geom::Pt;
use pcbcraft::habits::{self, Scope};
use pcbcraft::json::Json;
use pcbcraft::place::PlaceParams;
use pcbcraft::project::Project;
use pcbcraft::route::{self, RouteParams};
use pcbcraft::silk::SilkParams;
use pcbcraft::synth::{self, SynthParams};
use pcbcraft::{changes, kicad};
use std::path::{Path, PathBuf};

/// A routed board in a project of its own, with its first restore point.
fn project(home: &Path, name: &str, seed: u64) -> PathBuf {
    let dir = home.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{name}.kicad_pcb"));
    let (mut b, doc) = kicad::parse(&synth::board(&SynthParams { parts: 14, seed, layers: 2, placed: true, ..Default::default() })).unwrap();
    route::route(&mut b, &RouteParams { max_iter: 12, optimize_passes: 0, ..RouteParams::default() }, &mut |_, _| true);
    std::fs::write(dir.join(format!("{name}.kicad_pro")), "{}\n").unwrap();
    kicad::save(&b, &doc, &file, &kicad::SaveOptions::default()).unwrap();
    Project::of(&file).save_point("route", "", Json::Null, Json::obj(vec![])).unwrap();
    file
}

#[test]
fn a_change_by_hand_becomes_a_habit() {
    let home = std::env::temp_dir().join(format!("pcbcraft-habits-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::env::set_var("PCBCRAFT_HOME", &home);
    // Somebody to commit as, on a machine where git has not been told who its user is.
    for (k, v) in [("GIT_AUTHOR_NAME", "test"), ("GIT_AUTHOR_EMAIL", "test@example.org"), ("GIT_COMMITTER_NAME", "test"), ("GIT_COMMITTER_EMAIL", "test@example.org")] {
        std::env::set_var(k, v);
    }
    let file = project(&home, "lamp", 4);
    assert!(changes::since_last_point(&file).unwrap().is_none(), "nothing was changed yet");

    // By hand, as in KiCad: a part moved and turned, one net's copper taken up, another's widened.
    let (mut b, doc) = kicad::load(&file).unwrap();
    let as_made = std::fs::read_to_string(&file).unwrap();
    let part = b.parts.iter().position(|p| p.has_nets() && !p.locked).unwrap();
    let name = b.parts[part].refdes.clone();
    b.parts[part].pos = b.parts[part].pos + Pt::new(1.5, 0.0);
    b.parts[part].rot = (b.parts[part].rot + 90.0) % 360.0;
    let mut nets: Vec<usize> = b.tracks.iter().map(|t| t.net).collect();
    nets.sort();
    nets.dedup();
    let (gone, wide) = (nets[0], nets[1]);
    b.tracks.retain(|t| t.net != gone);
    b.vias.retain(|v| v.net != gone);
    for t in b.tracks.iter_mut().filter(|t| t.net == wide) {
        t.width = 0.5;
    }
    kicad::save(&b, &doc, &file, &kicad::SaveOptions::default()).unwrap();

    let c = changes::since_last_point(&file).unwrap().expect("the file is not as its restore point has it");
    assert_eq!(c.moved(), [name.as_str()]);
    assert_eq!(c.parts[0].what, "moved and turned");
    let of = |net: usize| c.nets.iter().find(|n| n.name == b.nets[net]).unwrap_or_else(|| panic!("net {} was changed", b.nets[net]));
    assert_eq!((of(gone).after.tracks, of(gone).after.vias), (0, 0));
    assert!(of(gone).before.tracks > 0);
    assert_eq!(of(wide).after.widths, [0.5]);
    assert_eq!(c.nets.len(), 2, "{:?}", c.lines());
    assert!(c.lines().iter().any(|l| l.starts_with("part") && l.contains(&name)));
    assert_eq!(c.to_json().get("parts").unwrap().as_arr().len(), 1);

    // Made a habit: kept, the moved part locked, and nothing left to ask about.
    let h = habits::add(&file, "wide supplies", Scope::Project, "supplies are drawn wide", c.to_json()).unwrap();
    assert!(h.open() && h.on);
    assert!(habits::add(&file, "Wide Supplies", Scope::Board, "", Json::Null).is_err(), "a name is used once");
    let points = Project::of(&file).points().len();
    changes::take(&file, &c, true, "").unwrap();
    assert!(changes::since_last_point(&file).unwrap().is_none());
    assert_eq!(Project::of(&file).points().len(), points + 1);
    assert!(kicad::load(&file).unwrap().0.parts[part].locked);

    // Not worked out, it asks nothing. Worked out, its options reach the stage; off, they do not.
    assert!(habits::options(&file, "route").is_empty());
    assert!(habits::brief(&file, "wide supplies").unwrap().contains("--via-cost"));
    let bad = Json::parse(r#"{"options": {"route": "--no-such-thing 1"}}"#).unwrap();
    assert!(habits::set(&file, "wide supplies", &bad).is_err());
    let answer = Json::parse(r#"{"options": {"route": "--width 0.3 --via-cost 5 --no-centre", "silk": ["--height", "1.3"], "place": "--spacing 0.8"}, "does": "Tracks are 0.3 mm wide.", "why": "a test"}"#).unwrap();
    let h = habits::set(&file, "wide supplies", &answer).unwrap();
    assert!(!h.open());
    assert_eq!(h.options_text(), "route --width 0.3 --via-cost 5 --no-centre; silk --height 1.3; place --spacing 0.8");
    let (mut board, _) = kicad::load(&file).unwrap();
    let mut p = RouteParams::default();
    habits::apply_route(&mut p, &mut board, &habits::options(&file, "route")).unwrap();
    assert_eq!((p.via_cost, p.centre, board.rules.track_width), (5.0, false, 0.3));
    let mut s = SilkParams::default();
    habits::apply_silk(&mut s, &habits::options(&file, "silk")).unwrap();
    assert_eq!(s.height, 1.3);
    let mut pl = PlaceParams::default();
    habits::apply_place(&mut pl, &habits::options(&file, "place")).unwrap();
    assert_eq!(pl.spacing, 0.8);
    habits::switch(&file, "wide supplies", false).unwrap();
    assert!(habits::options(&file, "route").is_empty());
    habits::switch(&file, "wide supplies", true).unwrap();

    // One for every project lives in the workspace and reaches another project; the project's
    // own does not. The nearer habit has the last word.
    habits::add(&file, "few vias", Scope::All, "", Json::Null).unwrap();
    habits::set(&file, "few vias", &Json::parse(r#"{"options": {"route": "--via-cost 9"}, "does": "Vias cost more."}"#).unwrap()).unwrap();
    assert!(home.join(habits::FILE).is_file() && file.with_file_name(habits::FILE).is_file());
    let other = project(&home, "radio", 7);
    let names = |f: &Path| habits::for_board(f).iter().map(|h| h.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&other), ["few vias"]);
    assert_eq!(names(&file), ["few vias", "wide supplies"]);
    let mut p = RouteParams::default();
    habits::apply_route(&mut p, &mut board, &habits::options(&file, "route")).unwrap();
    assert_eq!(p.via_cost, 5.0);
    habits::drop(&file, "wide supplies").unwrap();
    assert_eq!(names(&file), ["few vias"]);

    // Put back: the board is as PCBCraft made it, and what was made by hand is a restore point.
    let taken = std::fs::read_to_string(&file).unwrap();
    let (mut b, doc) = kicad::load(&file).unwrap();
    b.parts[part].pos = b.parts[part].pos + Pt::new(0.0, 2.0);
    kicad::save(&b, &doc, &file, &kicad::SaveOptions::default()).unwrap();
    let c = changes::since_last_point(&file).unwrap().unwrap();
    assert_eq!(c.parts[0].what, "moved");
    let points = Project::of(&file).points();
    changes::put_back(&file, &c).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), taken);
    assert_ne!(taken, as_made);
    let after = Project::of(&file).points();
    assert_eq!(after.len(), points.len() + 2);
    assert!(Project::of(&file).point_text(after[after.len() - 2].id).unwrap() != taken, "the change by hand is kept");
    assert!(changes::since_last_point(&file).unwrap().is_none());

    // A board outside the workspace is never asked about.
    let away = home.parent().unwrap().join(format!("pcbcraft-habits-away-{}.kicad_pcb", std::process::id()));
    std::fs::write(&away, &as_made).unwrap();
    assert!(changes::since_last_point(&away).unwrap().is_none());
    let _ = std::fs::remove_file(&away);
    let _ = std::fs::remove_dir_all(&home);
}
