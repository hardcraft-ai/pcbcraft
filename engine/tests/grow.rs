// SPDX-License-Identifier: Apache-2.0
//! A board with no way through for a link gets larger until there is one (PCB-538).

use pcbcraft::{drc, kicad};

/// Two connectors of a net each side of a wall of pads that reaches from edge to edge with gaps
/// too narrow for a track, on one layer that may be used: nothing passes until the wall parts.
fn walled_board() -> String {
    let mut wall = String::new();
    for i in 0..9 {
        wall += &format!(
            r#"  (footprint "pad" (layer "F.Cu") (at 10 {}) (property "Reference" "W{i}" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" thru_hole rect (at 0 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask")))
"#,
            1.6 + 2.0 * i as f64
        );
    }
    format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (gr_rect (start 0 0) (end 20 19.2) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "pad" (layer "F.Cu") (at 3 10) (property "Reference" "J1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 17 10) (property "Reference" "J2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
{wall})"#
    )
}

fn run(dir: &std::path::Path, words: &[&str]) -> String {
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_pcbcraft"))
        .args(words)
        .current_dir(dir)
        .env("PCBCRAFT_NO_DAEMON", "1")
        .env("PCBCRAFT_NO_KICAD_CHECK", "1")
        .env("PCBCRAFT_HOME", dir.join("home"))
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
}

#[test]
fn a_board_grows_until_the_link_gets_through() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-grow-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("w.kicad_pcb"), walled_board()).unwrap();
    let links = |f: &str| {
        let (b, _) = kicad::load(&dir.join(f)).unwrap();
        (drc::check(&b).missing_links(), b.bbox())
    };
    run(&dir, &["route", "w.kicad_pcb", "-o", "as_is.kicad_pcb"]);
    let (open, size) = links("as_is.kicad_pcb");
    assert_eq!(open, 1, "nothing passes the wall");
    let said = run(&dir, &["route", "w.kicad_pcb", "-o", "larger.kicad_pcb", "--grow", "30"]);
    let (open, larger) = links("larger.kicad_pcb");
    assert_eq!(open, 0, "{said}");
    assert!(larger.area() > size.area() && larger.area() < 1.3 * size.area() + 1e-6, "{said}");
    assert!(said.contains("grown      20.0 x 19.2 mm -> "), "{said}");
    let said = run(&dir, &["route", "w.kicad_pcb", "--link", "A", "--grow", "30"]);
    assert!(said.contains("--grow goes with a whole routing"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}
