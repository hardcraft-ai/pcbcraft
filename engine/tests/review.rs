// SPDX-License-Identifier: Apache-2.0
// A review is a folder of plain files: the page with its viewers, the board as they read it, the
// questions, and nothing of the machine it was made on.

use pcbcraft::json::Json;
use pcbcraft::review::{self, Options};
use pcbcraft::synth::{self, SynthParams};
use std::path::{Path, PathBuf};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pcbcraft-review-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn page() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/dist")
}

#[test]
fn a_review_holds_the_page_the_board_and_the_questions() {
    let d = dir("made");
    let board = d.join("koe.kicad_pcb");
    std::fs::write(&board, synth::board(&SynthParams { parts: 12, seed: 3, layers: 2, placed: true })).unwrap();
    std::fs::write(d.join("more.txt"), "# Ours\n- Is @U1 turned the right way?\n- Is @net:GND whole under the clock?\n").unwrap();
    let out = d.join("review");
    let opt = Options { questions: Some(d.join("more.txt")), page: Some(page()), send: Some("/api/forms/x".into()), ..Default::default() };
    let made = review::make(&board, &out, &opt).unwrap();

    assert_eq!(made.id.len(), 26);
    let r = Json::parse(&std::fs::read_to_string(out.join("review.json")).unwrap()).unwrap();
    assert_eq!(r.get("id").and_then(|v| v.as_str()), Some(made.id.as_str()));
    assert_eq!(r.path(&["send", "url"]).and_then(|v| v.as_str()), Some("/api/forms/x"));
    let qs = r.get("questions").unwrap().as_arr();
    let ours: Vec<&Json> = qs.iter().filter(|q| q.get("group").and_then(|g| g.as_str()) == Some("Ours")).collect();
    assert_eq!(ours.len(), 2);
    assert_eq!(ours[0].get("text").and_then(|t| t.as_str()), Some("Is turned the right way?"));
    assert_eq!(ours[0].get("about").unwrap().as_arr()[0].as_str(), Some("U1"));
    assert_eq!(ours[1].get("about").unwrap().as_arr()[0].as_str(), Some("net GND"));
    assert!(qs.len() > 10, "the checklist comes with every review");

    // The board as the viewer reads it: its own name only, no history.
    let scene = Json::parse(&std::fs::read_to_string(out.join("data/scene.json")).unwrap()).unwrap();
    assert_eq!(scene.get("file").and_then(|f| f.as_str()), Some("koe.kicad_pcb"));
    assert!(scene.get("points").unwrap().as_arr().is_empty());
    let text = std::fs::read_to_string(out.join("data/scene.json")).unwrap();
    assert!(!text.contains(&d.to_string_lossy().to_string()), "the folder the board came from is not told");

    // The page at the top, the viewers beside it, the board viewer with its stand-in backend.
    assert!(std::fs::read_to_string(out.join("index.html")).unwrap().contains("src=\"./page/review.js?v="), "the page's scripts carry its mark");
    assert!(std::fs::read_to_string(out.join("page/board.html")).unwrap().contains("review-board.js"));
    for f in ["page/gerber.js", "page/sch.html", "page/view.js", "robots.txt"] {
        assert!(out.join(f).is_file(), "{f}");
    }
    assert!(!out.join("page/demo").exists());

    // Made again into the same folder: the earlier review is replaced.
    let again = review::make(&board, &out, &opt).unwrap();
    assert_ne!(again.id, made.id);
}

#[test]
fn a_folder_of_other_things_is_not_written_over() {
    let d = dir("refused");
    let board = d.join("koe.kicad_pcb");
    std::fs::write(&board, synth::board(&SynthParams { parts: 6, seed: 1, layers: 2, placed: true })).unwrap();
    let out = d.join("mine");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("notes.txt"), "keep me").unwrap();
    let opt = Options { page: Some(page()), ..Default::default() };
    let e = review::make(&board, &out, &opt).err().unwrap();
    assert!(e.contains("holds other things"), "{e}");
    assert_eq!(std::fs::read_to_string(out.join("notes.txt")).unwrap(), "keep me");
}

#[test]
fn ids_are_not_repeated() {
    let a = review::new_id();
    let b = review::new_id();
    assert_ne!(a, b);
    assert!(a.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
}

/// The page's own scripts are named with the page's mark, so that a browser loads a mended viewer
/// and not the one it kept; other quoted text stays as it was.
#[test]
fn the_page_s_scripts_carry_its_mark() {
    let src = r#"import { a } from './gerber.js';
<script type="module" src="./page/review.js"></script>
{ "imports": { "three": "./vendor/three.module.js" } }
const s = './not a path.js'; const t = 'x.js'; const u = './style.css'; import('../up.js');"#;
    let m = pcbcraft::review::mark_refs(src, "1.2.3-abc");
    assert!(m.contains("from './gerber.js?v=1.2.3-abc';"), "{m}");
    assert!(m.contains(r#"src="./page/review.js?v=1.2.3-abc""#), "{m}");
    assert!(m.contains(r#""./vendor/three.module.js?v=1.2.3-abc""#), "{m}");
    assert!(m.contains("'./not a path.js'") && m.contains("'x.js'") && m.contains("'./style.css'") && m.contains("'../up.js'"), "{m}");
}
