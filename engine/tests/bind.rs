// SPDX-License-Identifier: Apache-2.0
//! Small parts that belong to a chip pin: found from the nets and the schematic, and placed beside
//! their pin.

use pcbcraft::bind;
use pcbcraft::place::{self, PlaceParams};
use pcbcraft::{drc, kicad};

/// A chip of 16 pads with two supply pins (1 and 9) and two crystal pins, two capacitors between
/// the supply and ground, a crystal, a pull-up, and a connector the other lines run to. Every part
/// starts in a heap in one corner.
fn board(dir: &std::path::Path) -> (pcbcraft::board::Board, std::path::PathBuf) {
    let mut pads = String::new();
    let net_of = |k: usize| match k {
        1 | 9 => (1, "VDD"),
        5 | 13 => (2, "GND"),
        3 => (3, "XI"),
        4 => (4, "XO"),
        7 => (5, "SDA"),
        _ => (5 + k, ""),
    };
    let mut nets: Vec<(usize, String)> = ["VDD", "GND", "XI", "XO", "SDA"].iter().enumerate().map(|(i, n)| (i + 1, n.to_string())).collect();
    for k in 1..=16 {
        let (side, i) = ((k - 1) / 4, (k - 1) % 4);
        let along = -0.75 + 0.5 * i as f64;
        let (x, y) = [(-1.9, along), (along, 1.9), (1.9, -along), (-along, -1.9)][side];
        let (n, name) = net_of(k);
        let name = if name.is_empty() { format!("L{k}") } else { name.to_string() };
        if n > 5 {
            nets.push((n, name.clone()));
        }
        pads.push_str(&format!(r#"(pad "{k}" smd rect (at {x} {y}) (size {} {}) (layers "F.Cu" "F.Mask") (net {n} "{name}"))"#, if side % 2 == 0 { 0.6 } else { 0.25 }, if side % 2 == 0 { 0.25 } else { 0.6 }));
    }
    let lines: Vec<usize> = (1..=16).filter(|k| net_of(*k).0 > 5).collect();
    let conn: String = lines.iter().enumerate().map(|(i, k)| format!(r#"(pad "{}" smd rect (at {} 0) (size 0.6 1.5) (layers "F.Cu" "F.Mask") (net {} "L{k}"))"#, i + 1, i as f64 * 1.0 - 4.5, k + 5)).collect();
    let two = |r: &str, v: &str, path: &str, a: (usize, &str), b: (usize, &str)| {
        format!(
            r#"(footprint "R_0402" (layer "F.Cu") (at 3 3) (path "/{path}") (property "Reference" "{r}" (at 0 -1) (layer "F.SilkS")) (property "Value" "{v}" (at 0 1) (layer "F.Fab"))
              (fp_rect (start -0.9 -0.45) (end 0.9 0.45) (layer "F.CrtYd") (stroke (width 0.05)))
              (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu" "F.Mask") (net {} "{}"))
              (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu" "F.Mask") (net {} "{}")))"#,
            a.0, a.1, b.0, b.1
        )
    };
    let netlist: String = (1..=21).map(|i| format!(r#"(net {i} "{}")"#, nets.iter().find(|n| n.0 == i).map_or(format!("N{i}"), |n| n.1.clone()))).collect();
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") {netlist}
  (footprint "QFN16" (layer "F.Cu") (at 15 15) (path "/u1") (property "Reference" "U1" (at 0 -3) (layer "F.SilkS"))
    (fp_rect (start -2.4 -2.4) (end 2.4 2.4) (layer "F.CrtYd") (stroke (width 0.05))) {pads})
  (footprint "Conn" (layer "F.Cu") (at 15 27) (locked yes) (path "/j1") (property "Reference" "J1" (at 0 -2) (layer "F.SilkS"))
    (fp_rect (start -5.2 -1) (end 5.2 1) (layer "F.CrtYd") (stroke (width 0.05))) {conn})
  {} {} {}
  (footprint "Crystal" (layer "F.Cu") (at 3 3) (path "/y1") (property "Reference" "Y1" (at 0 -2) (layer "F.SilkS")) (property "Value" "32M" (at 0 2) (layer "F.Fab"))
    (fp_rect (start -1.9 -1.5) (end 1.9 1.5) (layer "F.CrtYd") (stroke (width 0.05)))
    (pad "1" smd rect (at -1.1 0.8) (size 1 0.9) (layers "F.Cu" "F.Mask") (net 3 "XI"))
    (pad "2" smd rect (at 1.1 0.8) (size 1 0.9) (layers "F.Cu" "F.Mask") (net 2 "GND"))
    (pad "3" smd rect (at 1.1 -0.8) (size 1 0.9) (layers "F.Cu" "F.Mask") (net 4 "XO"))
    (pad "4" smd rect (at -1.1 -0.8) (size 1 0.9) (layers "F.Cu" "F.Mask") (net 2 "GND")))
  (gr_rect (start 0 0) (end 30 30) (layer "Edge.Cuts") (stroke (width 0.1))))"#,
        two("C1", "100n", "c1", (1, "VDD"), (2, "GND")),
        two("C2", "10u", "c2", (1, "VDD"), (2, "GND")),
        two("R1", "10k", "r1", (5, "SDA"), (1, "VDD")),
    );
    let path = dir.join("bind.kicad_pcb");
    std::fs::write(&path, &text).unwrap();
    (kicad::parse(&text).unwrap().0, path)
}

/// The schematic: the chip in the middle, C1 drawn at pin 9 (on the chip's right), C2 at pin 1
/// (on its left).
fn schematic(dir: &std::path::Path) {
    let pin = |n: usize, x: f64, y: f64| format!(r#"(pin power_in line (at {x} {y} 0) (length 2.54) (name "P{n}") (number "{n}"))"#);
    let chip_pins: String = (1..=16).map(|n| if n == 9 { pin(n, 10.16, 0.0) } else if n == 1 { pin(n, -10.16, 0.0) } else { pin(n, 0.0, 10.0 + n as f64) }).collect();
    let sym = |lib: &str, r: &str, x: f64, y: f64, uuid: &str| {
        format!(r#"(symbol (lib_id "{lib}") (at {x} {y} 0) (unit 1) (uuid "{uuid}") (property "Reference" "{r}" (at 0 0 0)) (instances (project "t" (path "/root" (reference "{r}") (unit 1)))))"#)
    };
    let text = format!(
        r#"(kicad_sch (version 20250114) (generator "test") (uuid "root")
  (lib_symbols
    (symbol "t:Chip" (symbol "Chip_1_1" {chip_pins}))
    (symbol "t:C" (symbol "C_1_1" (pin passive line (at 0 3.81 270) (length 1) (name "~") (number "1")) (pin passive line (at 0 -3.81 90) (length 1) (name "~") (number "2")))))
  {} {} {})"#,
        sym("t:Chip", "U1", 100.0, 100.0, "u1"),
        // Pin 9 is at x 110.16; C1's pin 1 just right of it.
        sym("t:C", "C1", 115.0, 100.0 + 3.81, "c1"),
        sym("t:C", "C2", 85.0, 100.0 + 3.81, "c2"),
    );
    std::fs::write(dir.join("bind.kicad_sch"), text).unwrap();
}

fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("pcbcraft-bind-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn parts_are_bound_to_their_pins() {
    let dir = scratch("find");
    let (b, path) = board(&dir);
    let name = |bd: &bind::Bind| (b.parts[bd.part].refdes.clone(), format!("{}.{}", b.parts[bd.owner].refdes, b.parts[bd.owner].pads[bd.pin].name));
    // Without a schematic: the two capacitors share the supply pins in turn.
    let mut found: Vec<_> = bind::find(&b, None, &[]).iter().map(name).collect();
    found.sort();
    assert_eq!(
        found,
        vec![
            ("C1".into(), "U1.1".into()),
            ("C2".into(), "U1.9".into()),
            ("R1".into(), "U1.7".into()),
            ("Y1".into(), "U1.3".into()),
            ("Y1".into(), "U1.4".into()),
        ]
    );
    // The schematic draws C1 at pin 9 and C2 at pin 1.
    schematic(&dir);
    let mut found: Vec<_> = bind::for_file(&b, &path, &[]).iter().map(name).collect();
    found.sort();
    assert_eq!(found[..2], [("C1".into(), "U1.9".into()), ("C2".into(), "U1.1".into())]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bound_parts_stand_beside_their_pins() {
    let dir = scratch("place");
    let (mut b, path) = board(&dir);
    schematic(&dir);
    let p = PlaceParams { binds: bind::for_file(&b, &path, &[2]), weak_nets: vec![1, 2], ..PlaceParams::default() };
    let rep = place::place(&mut b, &p, &mut |_, _| true);
    assert!(rep.seated >= 3, "{} seated", rep.seated);
    let d = bind::distances(&b, &p.binds);
    // The crystal's two pads stand at opposite corners of it: it is the farthest.
    for &(i, dist) in &d {
        let limit = if b.parts[i].refdes == "Y1" { 4.0 } else { 2.5 };
        assert!(dist < limit, "{} at {dist:.2} mm: {d:?}", b.parts[i].refdes);
    }
    let check = drc::check(&b);
    assert_eq!(check.count("courtyard"), 0, "{:?}", check.violations);
    // Each capacitor's supply pad is the one towards the chip.
    for c in ["C1", "C2"] {
        let part = b.parts.iter().find(|p| p.refdes == c).unwrap();
        let chip = b.parts.iter().find(|p| p.refdes == "U1").unwrap().pos;
        let (vdd, gnd) = (part.to_abs(part.pads[0].pos), part.to_abs(part.pads[1].pos));
        assert!(vdd.dist(chip) < gnd.dist(chip), "{c}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
