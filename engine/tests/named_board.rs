// SPDX-License-Identifier: Apache-2.0
//! Which board a project's name means when its folder holds several.

#![cfg(unix)]

use pcbcraft::workspace;

#[test]
fn a_projects_name_means_the_board_named_after_it() {
    let home = std::env::temp_dir().join(format!("pcbcraft-named-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::env::set_var("PCBCRAFT_HOME", &home);
    let put = |dir: &str, names: &[&str]| {
        let d = home.join(dir);
        std::fs::create_dir_all(&d).unwrap();
        for n in names {
            std::fs::write(d.join(format!("{n}.kicad_pro")), "{}\n").unwrap();
            std::fs::write(d.join(format!("{n}.kicad_pcb")), "(kicad_pcb)\n").unwrap();
        }
    };
    let board = |name: &str| workspace::find(name).unwrap().board.unwrap().file_stem().unwrap().to_string_lossy().to_string();

    // A copy for the enclosure sorts before the board itself ('-' before '.').
    put("meter", &["meter-box", "meter"]);
    put("deep/kicad", &["deep-box", "deep"]);
    for name in ["meter", "deep"] {
        assert_eq!(board(name), name);
        assert!(workspace::undecided(name).is_empty());
    }
    // One board of another name is the board; two of which neither is named after it are asked for.
    put("lone", &["widget"]);
    assert_eq!(board("lone"), "widget");
    assert!(workspace::undecided("lone").is_empty());
    put("takes/kicad", &["v1", "v2"]);
    assert_eq!(workspace::undecided("takes").len(), 2);
    let _ = std::fs::remove_dir_all(&home);
}
