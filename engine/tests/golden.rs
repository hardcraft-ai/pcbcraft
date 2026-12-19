// SPDX-License-Identifier: Apache-2.0
//! The copper of led routing, kept: corridors, pairs and plain links on small boards, each run as
//! the command line runs it and its copper compared with what the same run laid when it was
//! recorded. A safety net for moving code about: a change that is to move code and not copper
//! leaves these as they are, whatever it does to the lines printed.
//!
//! Every case is run twice and must lay the same copper both times. The copper kept is compared
//! only on the kind of machine it was recorded on (the first line of each file): the last digit
//! of a sine may differ between machines and tip a choice between two ways as good.
//!
//! A change that is meant to lay other copper records it anew, and the difference is read before
//! it is committed:
//!
//! ```sh
//! PCBCRAFT_GOLDEN=write cargo test --release --test golden
//! git diff tests/golden
//! ```

use pcbcraft::{corridor, kicad};
use std::path::{Path, PathBuf};

const BUS: &str = "5,8.5,12,8.5,12,24,28,24,28,8.5,35,8.5";
const D6: &str = "D1,D2,D3,D4,D5,D6";

/// A case: its name, the board it starts from, the corridors kept beside the board (name and the
/// words of the run that laid each), and the words of the run after `route BOARD`.
struct Case {
    name: &'static str,
    board: &'static str,
    kept: &'static [(&'static str, &'static [&'static str])],
    words: &'static [&'static str],
}

const CASES: &[Case] = &[
    Case { name: "bus-corridor", board: "bus", kept: &[], words: &["--link", D6, "--corridor", BUS, "--corridor-width", "5", "--on", "F.Cu"] },
    Case { name: "bus-two-layers", board: "bus", kept: &[], words: &["--link", D6, "--corridor", BUS, "--corridor-width", "2.2", "--on", "F.Cu,B.Cu"] },
    Case { name: "bus-corridor-fluva", board: "bus", kept: &[], words: &["--link", D6, "--corridor", BUS, "--corridor-width", "5", "--on", "F.Cu", "--router", "fluva"] },
    Case { name: "back-change", board: "back", kept: &[], words: &["--link", D6, "--corridor", BUS, "--on", "F.Cu,B.Cu", "--change-at", "20,24"] },
    Case { name: "back-reversed-change", board: "back-reversed", kept: &[], words: &["--link", D6, "--corridor", BUS, "--on", "F.Cu,B.Cu", "--change-at", "20,24"] },
    Case { name: "fly-by", board: "fly-by", kept: &[], words: &["--link", "A1,A2,A3,A4,A5,A6", "--corridor", "5,14.5,44,14.5", "--corridor-width", "14", "--on", "B.Cu,F.Cu"] },
    Case { name: "fly-by-by-the-router", board: "fly-by", kept: &[], words: &["--link", "A1,A2,A3,A4,A5,A6", "--corridor", "5,14.5,44,14.5", "--corridor-width", "14", "--on", "F.Cu,B.Cu"] },
    Case { name: "field", board: "field", kept: &[], words: &["--link", "D1,D2,D3,D4", "--corridor", "7,14,34,14.35", "--corridor-width", "3", "--on", "F.Cu", "--clearance", "0.1", "--width", "0.1", "--grid", "0.05"] },
    Case { name: "channel", board: "channel", kept: &[], words: &["--link", "D1,D2,D3,D4", "--corridor", "6.2,15,34,15", "--on", "F.Cu", "--clearance", "0.1", "--width", "0.1", "--grid", "0.05"] },
    Case { name: "bus-link", board: "bus", kept: &[], words: &["--link", "D1,D2"] },
    Case { name: "bus-link-round-a-kept-corridor", board: "bus", kept: &[("BUS", &["--link", "D1,D2,D3", "--corridor", "5,7,12,7,12,24,28,24,28,7,35,7", "--on", "F.Cu"])], words: &["--link", "D6", "--on", "F.Cu"] },
    Case { name: "bus-whole-with-a-kept-corridor", board: "bus", kept: &[("BUS", &["--link", D6, "--corridor", BUS, "--corridor-width", "5", "--on", "F.Cu"])], words: &[] },
    Case { name: "pair", board: "pair", kept: &[], words: &["--pair", "DP,DN"] },
    Case { name: "pair-wall", board: "pair-wall", kept: &[], words: &["--pair", "DP,DN"] },
    Case { name: "pair-field", board: "pair-field", kept: &[], words: &["--pair", "AP,AN", "--width", "0.12", "--gap", "0.2", "--via", "0.45/0.2", "--clearance", "0.1", "--grid", "0.05", "--in-pad", "U1.C6,U1.D6"] },
    Case { name: "pair-terminator", board: "pair-terminator", kept: &[], words: &["--pair", "DP,DN", "--width", "0.2", "--gap", "0.2", "--via", "0.6/0.3"] },
];

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// The copper of a board as sorted lines: each track with its net, layer, width and ends (the
/// lesser end first), each via with its net, place and size, to a tenth of a micrometre.
fn copper(file: &Path) -> Vec<String> {
    let b = kicad::load(file).unwrap().0;
    let n = |v: f64| {
        let s = format!("{v:.4}");
        if s.trim_start_matches('-').chars().all(|c| c == '0' || c == '.') { "0.0000".to_string() } else { s }
    };
    let mut out: Vec<String> = Vec::new();
    for t in &b.tracks {
        let (a, z) = if (t.a.x, t.a.y) <= (t.b.x, t.b.y) { (t.a, t.b) } else { (t.b, t.a) };
        out.push(format!("track {} {} {} {} {} {} {}", b.net_name(t.net), b.layers[t.layer], n(t.width), n(a.x), n(a.y), n(z.x), n(z.y)));
    }
    for v in &b.vias {
        out.push(format!("via {} {} {} {} {}", b.net_name(v.net), n(v.pos.x), n(v.pos.y), n(v.dia), n(v.drill)));
    }
    out.sort();
    out
}

/// One run of a case in a folder of its own: the copper it wrote, or that it wrote nothing.
fn run(case: &Case, turn: usize) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!("pcbcraft-golden-{}-{}-{turn}", case.name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let board = dir.join("board.kicad_pcb");
    std::fs::copy(golden().join(format!("{}.kicad_pcb", case.board)), &board).unwrap();
    for (name, words) in case.kept {
        corridor::keep(&board, corridor::Saved { name: name.to_string(), args: words.iter().map(|w| w.to_string()).collect() }).unwrap();
    }
    let out = dir.join("out.kicad_pcb");
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_pcbcraft"))
        .arg("route")
        .arg(&board)
        .args(case.words)
        .arg("-o")
        .arg(&out)
        .current_dir(&dir)
        .env("PCBCRAFT_NO_DAEMON", "1")
        .env("PCBCRAFT_NO_KICAD_CHECK", "1")
        .env("PCBCRAFT_HOME", dir.join("home"))
        .output()
        .unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    let lines = if out.exists() { copper(&out) } else { vec!["nothing written".to_string()] };
    assert!(out.exists() || said.contains("nothing is written"), "{}: neither written nor refused:\n{said}", case.name);
    let _ = std::fs::remove_dir_all(&dir);
    lines
}

#[test]
fn led_routing_lays_the_copper_it_laid_when_recorded() {
    let machine = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let write = std::env::var("PCBCRAFT_GOLDEN").is_ok_and(|v| v == "write");
    let mut wrong: Vec<String> = Vec::new();
    for case in CASES {
        let (first, second) = (run(case, 1), run(case, 2));
        assert_eq!(first, second, "{}: the same run laid other copper the second time", case.name);
        let file = golden().join(format!("{}.copper", case.name));
        if write {
            std::fs::write(&file, format!("# recorded on {machine}: pcbcraft route {}.kicad_pcb {}\n{}\n", case.board, case.words.join(" "), first.join("\n"))).unwrap();
            continue;
        }
        let kept = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}; record it with PCBCRAFT_GOLDEN=write", file.display()));
        let mut lines = kept.lines();
        let head = lines.next().unwrap_or("");
        if !head.starts_with(&format!("# recorded on {machine}:")) {
            println!("{}: recorded on another kind of machine, only run twice here", case.name);
            continue;
        }
        let kept: Vec<&str> = lines.collect();
        if kept != first.iter().map(|s| s.as_str()).collect::<Vec<_>>() {
            let gone = kept.iter().filter(|l| !first.iter().any(|f| f == *l)).count();
            let new = first.iter().filter(|l| !kept.contains(&l.as_str())).count();
            wrong.push(format!("{}: {gone} piece(s) of the copper kept are gone, {new} new", case.name));
        }
    }
    assert!(wrong.is_empty(), "the copper differs from what was recorded (meant: PCBCRAFT_GOLDEN=write cargo test --release --test golden, then read git diff tests/golden):\n{}", wrong.join("\n"));
}
