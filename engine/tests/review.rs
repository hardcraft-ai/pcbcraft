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
    std::fs::write(&board, synth::board(&SynthParams { parts: 12, seed: 3, layers: 2, placed: true, ..Default::default() })).unwrap();
    std::fs::write(d.join("more.txt"), "# Ours\n- Is @U1 turned the right way?\n- Is @net:GND whole under the clock?\n- And the fuse (@F99)?\n").unwrap();
    let out = d.join("review");
    let opt = Options { questions: Some(d.join("more.txt")), page: Some(page()), send: Some("/api/forms/x".into()), ..Default::default() };
    let made = review::make(&board, &out, &opt).unwrap();

    assert_eq!(made.id.len(), 26);
    let r = Json::parse(&std::fs::read_to_string(out.join("review.json")).unwrap()).unwrap();
    assert_eq!(r.get("id").and_then(|v| v.as_str()), Some(made.id.as_str()));
    assert_eq!(r.path(&["send", "url"]).and_then(|v| v.as_str()), Some("/api/forms/x"));
    let qs = r.get("questions").unwrap().as_arr();
    let ours: Vec<&Json> = qs.iter().filter(|q| q.get("group").and_then(|g| g.as_str()) == Some("Ours")).collect();
    assert_eq!(ours.len(), 3);
    assert_eq!(ours[0].get("text").and_then(|t| t.as_str()), Some("Is U1 turned the right way?"));
    assert_eq!(ours[0].get("about").unwrap().as_arr()[0].as_str(), Some("U1"));
    assert_eq!(ours[1].get("about").unwrap().as_arr()[0].as_str(), Some("net GND"));
    assert!(made.warnings.iter().any(|w| w.contains("names F99, which is not on the board")), "{:?}", made.warnings);
    assert!(!made.warnings.iter().any(|w| w.contains("names U1") || w.contains("names net GND")), "{:?}", made.warnings);
    assert!(!made.warnings.iter().any(|w| w.contains("another version")), "{:?}", made.warnings);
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

/// The marks of the sentence round a name are not part of the name, and the name stays in the sentence.
#[test]
fn a_question_names_its_parts_without_the_commas() {
    let is = |line: &str, text: &str, about: &[&str]| {
        let (t, a) = review::question(line);
        assert_eq!((t.as_str(), a.iter().map(String::as_str).collect::<Vec<_>>()), (text, about.to_vec()), "{line}");
    };
    is("Is @U3 cool enough?", "Is U3 cool enough?", &["U3"]);
    is("The supply (@U12, @U13) from @J4: is it right?", "The supply (U12, U13) from J4: is it right?", &["U12", "U13", "J4"]);
    is("Are @U3's capacitors near @net:/RX_CLK_P?", "Are U3's capacitors near /RX_CLK_P?", &["U3", "net /RX_CLK_P"]);
    is("Is @net:Net-(U1-Pad3) short, and (@net:Net-(U1-Pad4))?", "Is Net-(U1-Pad3) short, and (Net-(U1-Pad4))?", &["net Net-(U1-Pad3)", "net Net-(U1-Pad4)"]);
    is("Is @net:~{RST} filtered, @net:USB_D- and @net:VIN+ too?", "Is ~{RST} filtered, USB_D- and VIN+ too?", &["net ~{RST}", "net USB_D-", "net VIN+"]);
    // Listed after the sentence's end: shown beside the question, not in it.
    is("Is the filter right? @C4 @C5", "Is the filter right?", &["C4", "C5"]);
    is("Is the filter right? (@C4, @C5)", "Is the filter right?", &["C4", "C5"]);
    is("Anything to change in @C4", "Anything to change in C4", &["C4"]);
    is("@U1 @U1", "U1 U1", &["U1"]);
    is("5 V @ 1 A, mail a@b.example", "5 V @ 1 A, mail a@b.example", &[]);
}

/// A page folder left from another version is said: it does not show what this one writes.
#[test]
fn a_page_of_another_version_is_said() {
    let d = dir("oldpage");
    let board = d.join("koe.kicad_pcb");
    std::fs::write(&board, synth::board(&SynthParams { parts: 6, seed: 1, layers: 2, placed: true, ..Default::default() })).unwrap();
    let old = d.join("page");
    std::fs::create_dir_all(&old).unwrap();
    for e in std::fs::read_dir(page()).unwrap().flatten().filter(|e| e.path().is_file()) {
        std::fs::copy(e.path(), old.join(e.file_name())).unwrap();
    }
    std::fs::write(old.join("review.js"), "// an older page\n").unwrap();
    let made = review::make(&board, &d.join("review"), &Options { page: Some(old), no_models: true, ..Default::default() }).unwrap();
    assert!(made.warnings.iter().any(|w| w.contains("of another version")), "{:?}", made.warnings);
}

#[test]
fn a_folder_of_other_things_is_not_written_over() {
    let d = dir("refused");
    let board = d.join("koe.kicad_pcb");
    std::fs::write(&board, synth::board(&SynthParams { parts: 6, seed: 1, layers: 2, placed: true, ..Default::default() })).unwrap();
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

/// A candidate: the project is tagged r1-rc1 before the review is made of it, the boards say so,
/// the same board again is the same candidate, and a changed one the next.
#[cfg(unix)]
#[test]
fn a_candidate_is_tagged_and_said() {
    use pcbcraft::project::Project;
    std::env::set_var("PCBCRAFT_HOME", std::env::temp_dir());
    let d = std::env::temp_dir().join(format!("pcbcraft-review-rc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&d).args(args).status().unwrap().success());
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "test"]);
    git(&["config", "user.email", "test@example.org"]);
    std::fs::write(d.join(".gitignore"), "/fab/\n").unwrap();
    let board = d.join("koe.kicad_pcb");
    std::fs::write(&board, synth::board(&SynthParams { parts: 8, seed: 5, layers: 2, placed: true, ..Default::default() })).unwrap();
    let out = d.join("fab/review");
    let opt = Options { page: Some(page()), rc: true, days: Some(7.0), no_models: true, ..Default::default() };

    let made = review::make(&board, &out, &opt).unwrap();
    let c = made.candidate.clone().unwrap();
    assert_eq!((c.tag.as_str(), c.new), ("r1-rc1", true));
    assert_eq!(c.commit.len(), 40);
    let r = Json::parse(&std::fs::read_to_string(out.join("review.json")).unwrap()).unwrap();
    assert_eq!(r.get("revision").and_then(|v| v.as_str()), Some("r1-rc1"));
    assert_eq!(r.path(&["candidate", "tag"]).and_then(|v| v.as_str()), Some("r1-rc1"));
    let until = r.get("deadline").and_then(|v| v.as_str()).unwrap().to_string();
    assert!(until > pcbcraft::project::now_iso() && until.ends_with('Z'), "{until}");
    // The manufacturing files need KiCad's command; without it (the hosted Linux run) there are none.
    if pcbcraft::kicad::cli().is_ok() {
        let names: Vec<String> = std::fs::read_dir(out.join("files")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        assert!(names.iter().any(|n| n.contains("r1-rc1")), "the files are made as the candidate: {names:?}");
    } else {
        eprintln!("no KiCad here to make the manufacturing files: their names not checked");
    }
    let proj = Project::of(&board);
    assert_eq!(proj.candidate_now().as_deref(), Some("r1-rc1"));
    assert_eq!(proj.next_rev(), "r1", "a candidate is no release");

    // Unchanged: the same candidate. Changed: the next one.
    let again = review::make(&board, &out, &opt).unwrap().candidate.unwrap();
    assert_eq!((again.tag.as_str(), again.new, again.commit.as_str()), ("r1-rc1", false, c.commit.as_str()));
    std::fs::write(&board, synth::board(&SynthParams { parts: 8, seed: 6, layers: 2, placed: true, ..Default::default() })).unwrap();
    assert_eq!(proj.candidate_now(), None);
    let next = review::make(&board, &out, &opt).unwrap().candidate.unwrap();
    assert_eq!((next.tag.as_str(), next.new), ("r1-rc2", true));
    assert_eq!(proj.candidates(), [1, 2]);

    assert!(review::make(&board, &out, &Options { days: Some(0.0), ..opt }).is_err(), "no review open for no days");
    assert_eq!(pcbcraft::project::candidate_of("r2-rc3"), Some(("r2".to_string(), 3)));
    for no in ["r2", "r2-rc", "r2-rc0", "r2-rc01", "x2-rc1", "r2-rc1x"] {
        assert_eq!(pcbcraft::project::candidate_of(no), None, "{no}");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Named reviewers: kept by name in the project, each given a key of their own in a review, of
/// which the review keeps only the hash the page tells them by.
#[test]
fn each_named_reviewer_has_a_link_of_their_own() {
    use pcbcraft::reviewers::{self, Reviewer};
    let d = dir("reviewers");
    let board = d.join("koe.kicad_pcb");
    std::fs::write(&board, synth::board(&SynthParams { parts: 6, seed: 2, layers: 2, placed: true, ..Default::default() })).unwrap();
    pcbcraft::workspace::work_here(&board);
    reviewers::add(&board, Reviewer { name: "Matti".into(), required: true, areas: vec!["Power".into()] }).unwrap();
    reviewers::add(&board, Reviewer { name: "Liisa".into(), required: false, areas: vec![] }).unwrap();
    reviewers::add(&board, Reviewer { name: "matti".into(), required: true, areas: vec!["Power".into(), "Radio".into()] }).unwrap();
    let list = reviewers::read(&board).unwrap();
    assert_eq!(list.len(), 2, "a name once, told apart without case");
    assert_eq!(list[0].areas, ["Power", "Radio"]);
    assert!(reviewers::remove(&board, "Nobody").is_err());

    let out = d.join("review");
    let made = review::make(&board, &out, &Options { page: Some(page()), no_models: true, ..Default::default() }).unwrap();
    assert_eq!(made.keys.len(), 2);
    assert_ne!(made.keys[0].1, made.keys[1].1);
    let text = std::fs::read_to_string(out.join("review.json")).unwrap();
    let r = Json::parse(&text).unwrap();
    let rs = r.get("reviewers").unwrap().as_arr();
    assert_eq!(rs[0].get("name").and_then(|v| v.as_str()), Some("matti"));
    assert_eq!(rs[0].get("key").and_then(|v| v.as_str()), Some(reviewers::key_hash(&made.keys[0].1).as_str()));
    for (_, k) in &made.keys {
        assert!(!text.contains(k.as_str()), "the key itself is not in the review");
    }
    // The page hashes as the browser does: SHA-256 in lower-case hex.
    assert_eq!(reviewers::key_hash("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
}
