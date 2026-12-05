// SPDX-License-Identifier: Apache-2.0
//! Notes kept beside a board: written, read back from a file edited by hand, settled, and told to
//! a command about what they concern.

use pcbcraft::notes::{remind, Anchor, Notes};

#[test]
fn notes_written_read_settled_and_told() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-notes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let board = dir.join("b.kicad_pcb");
    std::fs::write(&board, "(kicad_pcb)").unwrap();
    // A file begun by hand: a heading, a line of its own, a note of two lines.
    std::fs::write(
        dir.join("pcbcraft-notes.md"),
        "# Mine\n\nfree text stays\n\n- **N1** `decision` `K1` `K2` 2026-12-01 Ari: no tracks under the relays\n  230 V on the contacts\n\ntail\n",
    )
    .unwrap();
    let mut n = Notes::read(&board).unwrap();
    assert_eq!(n.notes.len(), 1);
    assert_eq!(n.notes[0].text, "no tracks under the relays\n230 V on the contacts");
    assert_eq!(n.notes[0].about, vec![Anchor::Part("K1".into()), Anchor::Part("K2".into())]);
    let id = n.add("open", vec![Anchor::Net("/+3V3".into()), Anchor::Area([1.0, 2.0, 3.0, 4.0])], "claude", "is 0.3 mm wide enough", &board);
    assert_eq!(id, 2);
    n.settle(2, Some("yes, 0.4 now")).unwrap();
    n.save().unwrap();
    let text = std::fs::read_to_string(dir.join("pcbcraft-notes.md")).unwrap();
    assert!(text.contains("free text stays") && text.trim_end().ends_with("tail"), "{text}");
    let again = Notes::read(&board).unwrap();
    assert_eq!(again.notes.len(), 2);
    assert_eq!(again.notes[1].kind, "done");
    assert!(again.notes[1].text.ends_with("done: yes, 0.4 now"));

    let b = board.to_string_lossy().to_string();
    let told = remind(&["move".into(), b.clone(), "K2".into(), "--to".into(), "5,5".into()]);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("N1 decision K1 K2"));
    assert!(remind(&["move".into(), b, "R1".into()]).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
