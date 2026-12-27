// SPDX-License-Identifier: Apache-2.0
//! Inner signal layers are free in direction, and a board short of room gets more of them until
//! its links get through (PCB-539).

use pcbcraft::route::{default_roles, widened_roles, LayerRole};
use pcbcraft::{drc, kicad};

/// Two connectors each side of a wall of locked copper on both faces, from edge to edge: nothing
/// passes on two layers.
fn walled_board() -> String {
    r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A") (net 2 "WALL")
  (gr_rect (start 0 0) (end 20 16) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "pad" (layer "F.Cu") (at 3 8) (property "Reference" "J1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "pad" (layer "F.Cu") (at 17 8) (property "Reference" "J2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (segment (start 10 0.6) (end 10 15.4) (width 0.4) (layer "F.Cu") (net 2) (locked yes) (uuid "w1"))
  (segment (start 10 0.6) (end 10 15.4) (width 0.4) (layer "B.Cu") (net 2) (locked yes) (uuid "w2"))
)"#
    .into()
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
fn a_board_gets_layers_until_the_link_gets_through() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-layers-to-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("w.kicad_pcb"), walled_board()).unwrap();
    let read = |f: &str| {
        let (b, _) = kicad::load(&dir.join(f)).unwrap();
        (drc::check(&b).missing_links(), b)
    };
    run(&dir, &["route", "w.kicad_pcb", "-o", "two.kicad_pcb"]);
    assert_eq!(read("two.kicad_pcb").0, 1, "nothing passes the wall on two layers");

    // Six are allowed, four are enough.
    let said = run(&dir, &["route", "w.kicad_pcb", "-o", "more.kicad_pcb", "--layers-to", "6"]);
    let (open, b) = read("more.kicad_pcb");
    assert_eq!((open, b.layers.len()), (0, 4), "{said}");
    assert!(said.contains("added      2 -> 4 copper layers: open links 1 -> 0"), "{said}");
    assert!(said.contains("cost       2 -> 4 copper layers"), "{said}");
    assert!(b.tracks.iter().filter(|t| t.locked).count() == 2, "the locked copper stays: {said}");
    assert!(b.tracks.iter().any(|t| t.locked && t.layer == 3), "on the back it was on: {said}");

    // Directions given are for the layers the board came with.
    let said = run(&dir, &["route", "w.kicad_pcb", "-o", "given.kicad_pcb", "--layers-to", "4", "--layers", "v,h"]);
    assert!(said.contains("layers v,any,any,h"), "{said}");

    let said = run(&dir, &["route", "w.kicad_pcb", "-o", "no.kicad_pcb", "--layers-to", "3"]);
    assert!(said.contains("an even number"), "{said}");
    let said = run(&dir, &["route", "w.kicad_pcb", "--link", "A", "--layers-to", "4"]);
    assert!(said.contains("--layers-to goes with a whole routing"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn inner_layers_are_free_and_those_added_come_before_the_last_plane() {
    use LayerRole::{Any, Horizontal as H, Plane, Vertical as V};
    let six = walled_board().replace(r#"(2 "B.Cu" signal)"#, r#"(4 "In1.Cu" signal) (6 "In2.Cu" signal) (8 "In3.Cu" signal) (10 "In4.Cu" signal) (2 "B.Cu" signal)"#);
    assert_eq!(default_roles(&kicad::parse(&six).unwrap().0), [H, Any, Any, Any, Any, V]);
    assert_eq!(widened_roles(&[H, V], 4), [H, Any, Any, V]);
    assert_eq!(widened_roles(&[H, Plane, Plane, V], 6), [H, Plane, Any, Any, Plane, V]);
    assert_eq!(widened_roles(&[H, Plane, Any, V], 6), [H, Plane, Any, Any, Any, V]);
    assert_eq!(widened_roles(&[H, V], 2), [H, V]);
}

#[test]
fn no_routing_is_begun_that_the_time_left_does_not_hold() {
    use pcbcraft::route::no_time_for;
    assert!(!no_time_for(1.0, 20.0, 30.0));
    assert!(no_time_for(1.0, 40.0, 30.0), "70 s of a minute");
    assert!(!no_time_for(-1.0, 1e9, 1e9), "no limit");
}
