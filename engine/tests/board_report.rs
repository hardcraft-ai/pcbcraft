// SPDX-License-Identifier: Apache-2.0
//! The report of a board: told from the project's notes, with what the tool knows by itself, and
//! saying what nobody has written down.

use pcbcraft::board_report::{self, plain, wrap, Subject};
use pcbcraft::fab::FabReport;
use pcbcraft::kicad;
use std::path::{Path, PathBuf};

/// A folder with a small routed board in it, outside any workspace.
fn project(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pcbcraft-report-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "p" (layer "F.Cu") (at 5 10) (property "Reference" "R1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "p" (layer "F.Cu") (at 15 10) (property "Reference" "R2" (at 0 -2) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (segment (start 5 10) (end 15 10) (width 0.2) (layer "F.Cu") (net 1))
)"#;
    std::fs::write(dir.join("lamp.kicad_pcb"), text).unwrap();
    dir
}

fn has(pdf: &[u8], words: &[u8]) -> bool {
    pdf.windows(words.len()).any(|w| w == words)
}

fn subject<'a>(dir: &'a Path, fab: Option<&'a FabReport>) -> Subject<'a> {
    Subject { name: "lamp", rev: "r2-x", released: false, date: "2026-12-08", fab_dir: dir, fab }
}

#[test]
fn letters_the_face_lacks_are_written_with_those_it_has() {
    assert_eq!(plain("26 \u{2192} 7, R \u{2265} 10 k\u{3a9}, 5 \u{3bc}A"), "26 -> 7, R >= 10 kohm, 5 \u{b5}A");
    // Latin-1 and the dashes and quotes of the typewriter face stay as they are.
    assert_eq!(plain("p\u{e4}\u{e4}t\u{f6}s \u{2013} \u{201c}ok\u{201d} 7\u{d7}5"), "p\u{e4}\u{e4}t\u{f6}s \u{2013} \u{201c}ok\u{201d} 7\u{d7}5");
    assert_eq!(plain("\u{4e2d}"), "?");
}

#[test]
fn a_paragraph_breaks_at_the_spaces() {
    assert_eq!(wrap("one two three four", 9), vec!["one two", "three", "four"]);
    assert_eq!(wrap("abcdefghijklmnop qr", 8), vec!["abcdefgh", "ijklmnop", "qr"]);
    assert!(wrap("   ", 20).is_empty());
    for l in wrap("the quick brown fox jumps over the lazy dog and keeps on running for a while", 17) {
        assert!(l.chars().count() <= 17, "{l}");
    }
}

#[test]
fn the_report_tells_what_the_notes_say() {
    let dir = project("told");
    let board = dir.join("lamp.kicad_pcb");
    std::fs::write(
        dir.join("pcbcraft-notes.md"),
        "# Notes on lamp\n\n\
         - **N1** `purpose` 2026-12-01 Ari: A lamp for the workbench, to see whether the driver stays cool.\n\
         - **N2** `decision` `R1` `/A` 2026-12-02 Ari: 0603 parts throughout \u{2013} they are in the drawer\n  and can be placed by hand\n\
         - **N3** `warn` `R2` 2026-12-02 claude: R2 runs hot\n\
         - **N4** `measure` 2026-12-03 claude: 26 \u{2192} 7 sharp corners\n\
         - **N5** `open` `R1` 2026-12-03 claude: value of R1 not settled\n\
         - **N6** `done` 2026-12-03 claude: was open once\n\
         - **N7** `plan` 2026-12-04 Ari: Five boards.\n  - bring-up on the bench\n  - one goes to the shed\n",
    )
    .unwrap();
    let (b, _) = kicad::load(&board).unwrap();
    let made = board_report::report(&b, &board, &subject(&dir.join("fab"), None)).unwrap();
    assert!(made.pdf.starts_with(b"%PDF-1.4"));
    assert_eq!(made.pages, 1);
    assert!(made.missing.is_empty(), "{:?}", made.missing);
    assert_eq!(made.told, vec![("purpose", 1), ("decision", 1), ("warn", 1), ("measure", 1), ("open", 1), ("plan", 1)]);
    for words in [
        &b"(lamp r2-x)"[..],
        b"a trial of r2, not released",
        b"(Why this board exists)",
        b"A lamp for the workbench",
        b"(Design decisions)",
        b"(N2  R1 /A)",
        // The lines of the notes file are joined, the dash is the face's own.
        b"0603 parts throughout \x96 they are in the drawer and can be placed by hand",
        b"(To look out for)",
        b"(Measured and worked out)",
        b"26 -> 7 sharp corners",
        b"(How it stands)",
        b"every link is made; no faults",
        b"1 question open, 1 settled",
        b"(Once it is made)",
        b"(- bring-up on the bench)",
        b"(- one goes to the shed)",
        b"30.0 x 20.0 mm",
        b"(Not made yet.)",
        b"page 1 of 1",
    ] {
        assert!(has(&made.pdf, words), "the report lacks: {}", String::from_utf8_lossy(words));
    }
    assert!(!has(&made.pdf, b"was open once"), "a settled note is not told again");
    // The same words as plain text, arrows and all, for a reader without a PDF viewer.
    assert!(made.text.starts_with("# lamp r2-x\nBoard report, 2026-12-08, a trial of r2, not released\n\nSize: 30.0 x 20.0 mm\n"), "{}", made.text);
    for words in [
        "\n## Why this board exists\n\nA lamp for the workbench, to see whether the driver stays cool.\n(N1, 2026-12-01 Ari)\n",
        "- N2 [R1 /A] (2026-12-02 Ari): 0603 parts throughout \u{2013} they are in the drawer and can be placed by hand\n",
        "- N4 (2026-12-03 claude): 26 \u{2192} 7 sharp corners\n",
        "Check: every link is made; no faults\n",
        "\n## Once it is made\n\nFive boards.\n- bring-up on the bench\n- one goes to the shed\n(N7, 2026-12-04 Ari)\n",
        "\n## Manufacturing files\n\nNot made yet.\n",
    ] {
        assert!(made.text.contains(words), "the text lacks: {words}\n{}", made.text);
    }
    assert!(!has(&made.pdf, b"Nobody has written this down yet."));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_nobody_wrote_down_is_said_to_be_missing() {
    let dir = project("untold");
    let board = dir.join("lamp.kicad_pcb");
    let (b, _) = kicad::load(&board).unwrap();
    let made = board_report::report(&b, &board, &subject(&dir.join("fab"), None)).unwrap();
    assert_eq!(made.missing.iter().map(|m| m.1).collect::<Vec<_>>(), vec!["purpose", "decision", "plan"]);
    assert!(has(&made.pdf, b"Nobody has written this down yet."));
    assert!(made.line().contains("from the notes: nothing"), "{}", made.line());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_long_telling_goes_on_to_the_next_page() {
    let dir = project("long");
    let board = dir.join("lamp.kicad_pcb");
    let mut notes = String::from("# Notes on lamp\n\n");
    for i in 1..=60 {
        notes.push_str(&format!("- **N{i}** `decision` `R1` 2026-12-02 Ari: decision number {i}, with a reason long enough to fill the line and go on to the next one, as a reason given in full does\n"));
    }
    std::fs::write(dir.join("pcbcraft-notes.md"), notes).unwrap();
    let (b, _) = kicad::load(&board).unwrap();
    let made = board_report::report(&b, &board, &subject(&dir.join("fab"), None)).unwrap();
    assert!(made.pages >= 3, "{} pages", made.pages);
    assert!(has(&made.pdf, format!("page {0} of {0}", made.pages).as_bytes()));
    assert!(has(&made.pdf, b"decision number 60,"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_report_goes_with_the_manufacturing_files() {
    let dir = project("fab");
    let board = dir.join("lamp.kicad_pcb");
    let fab = dir.join("fab");
    std::fs::create_dir_all(fab.join("gerber")).unwrap();
    std::fs::write(fab.join("gerber").join("lamp-F_Cu.gbr"), "G04*").unwrap();
    std::fs::write(fab.join("lamp-r2-x-bom.csv"), "Comment,Designator\n").unwrap();
    let (b, _) = kicad::load(&board).unwrap();
    let mut rep = FabReport { bom_lines: 3, placed: 2, ..Default::default() };
    pcbcraft::release::papers(&b, &board, "lamp", "r2-x", false, &fab, &mut rep);
    let file = fab.join("lamp-r2-x-report.pdf");
    assert!(rep.files.contains(&file), "{:?}", rep.files);
    // What the report cannot tell is no fault of the files: it is said apart from the warnings.
    assert!(rep.warnings.iter().all(|w| !w.contains("report")), "{:?}", rep.warnings);
    assert_eq!(rep.untold.iter().map(|u| u.1.as_str()).collect::<Vec<_>>(), vec!["purpose", "decision", "plan"]);
    let pdf = std::fs::read(&file).unwrap();
    for words in [&b"(gerber/  \\(1 file\\))"[..], b"lamp-r2-x-bom.csv", b"3 lines, 2 parts placed by the maker"] {
        assert!(has(&pdf, words), "the report lacks: {}", String::from_utf8_lossy(words));
    }
    // Made again, the report does not list itself.
    let again = board_report::write(&b, &board, &Subject { name: "lamp", rev: "r2-x", released: true, date: "2026-12-08", fab_dir: &fab, fab: None }).unwrap();
    assert_eq!(again.0, file);
    assert!(!has(&again.1.pdf, b"lamp-r2-x-report.pdf"));
    assert!(has(&again.1.pdf, b"released as r2-x"));
    let _ = std::fs::remove_dir_all(&dir);
}
