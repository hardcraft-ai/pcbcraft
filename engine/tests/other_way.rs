// SPDX-License-Identifier: Apache-2.0
//! A routing that leaves links open is made once more without the straight pieces out of the
//! pads, and the one with less undone is taken (PCB-540).

/// A link that nothing can close: its one pad stands in a ring of a net's locked copper.
const SHUT_IN: &str = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "IN") (net 2 "WALL") (net 3 "FREE")
  (gr_rect (start 0 0) (end 40 30) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "pads" (layer "F.Cu") (at 30 20) (property "Reference" "U1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 1 "IN"))
    (pad "2" smd rect (at -6 0) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 3 "FREE")))
  (footprint "pads" (layer "F.Cu") (at 10 20) (property "Reference" "U2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 1 "IN"))
    (pad "2" smd rect (at 0 4) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 3 "FREE")))
  (segment (start 29.3 19.3) (end 30.7 19.3) (width 0.2) (layer "F.Cu") (net 2) (locked yes) (uuid "w1"))
  (segment (start 30.7 19.3) (end 30.7 20.7) (width 0.2) (layer "F.Cu") (net 2) (locked yes) (uuid "w2"))
  (segment (start 30.7 20.7) (end 29.3 20.7) (width 0.2) (layer "F.Cu") (net 2) (locked yes) (uuid "w3"))
  (segment (start 29.3 20.7) (end 29.3 19.3) (width 0.2) (layer "F.Cu") (net 2) (locked yes) (uuid "w4"))
)"#;

#[test]
fn a_board_left_open_is_routed_once_more_and_the_better_one_kept() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-other-way-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.kicad_pcb"), SHUT_IN).unwrap();
    let route = |more: &[&str]| {
        let o = std::process::Command::new(env!("CARGO_BIN_EXE_pcbcraft"))
            .args(["route", "a.kicad_pcb", "-o", "r.kicad_pcb"])
            .args(more)
            .current_dir(&dir)
            .env("PCBCRAFT_NO_DAEMON", "1")
            .env("PCBCRAFT_NO_KICAD_CHECK", "1")
            .env("PCBCRAFT_HOME", dir.join("home"))
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    let said = route(&[]);
    assert!(said.contains("other way  1 link(s) open: the board once more"), "{said}");
    assert!(said.contains("open 1 → 1") && said.contains("the first is kept"), "no better, no change: {said}");
    assert!(said.contains(" 1 missing links in 1 nets"), "{said}");
    for once in ["--one-way", "--no-axial"] {
        let said = route(&[once]);
        assert!(!said.contains("other way"), "{once}: {said}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
