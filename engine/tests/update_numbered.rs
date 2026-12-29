// SPDX-License-Identifier: Apache-2.0
//! A footprint exchanged on a board with a table of nets, when the new one brings nets the table
//! does not have: the part it takes the place of goes, and no other.

use pcbcraft::kicad;
use pcbcraft::sexpr::Sx;
use pcbcraft::update::{plan, write};

const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (gr_rect (start 0 0) (end 40 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "R_0603" (layer "F.Cu") (at 5 10) (property "Reference" "R1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "R_0603" (layer "F.Cu") (at 15 10) (property "Reference" "R2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net 1 "A")))
  (footprint "R_0603" (layer "F.Cu") (at 25 10) (property "Reference" "U1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net 1 "A")))
)"#;

const NETLIST: &str = r#"(export (version "E") (components
    (comp (ref "R1") (value "") (footprint "R_0603")) (comp (ref "R2") (value "") (footprint "R_0603")) (comp (ref "U1") (value "") (footprint "mylib:SOT")))
  (nets (net (code "1") (name "A") (node (ref "R1") (pin "1")) (node (ref "R2") (pin "1")) (node (ref "U1") (pin "1")))
    (net (code "2") (name "NEW1") (node (ref "U1") (pin "2"))) (net (code "3") (name "NEW2") (node (ref "U1") (pin "3")))))"#;

#[test]
fn an_exchanged_footprint_takes_no_other_parts_place() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-update-numbered-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("mylib.pretty")).unwrap();
    std::fs::write(dir.join("fp-lib-table"), "(fp_lib_table (version 7) (lib (name \"mylib\") (type \"KiCad\") (uri \"${KIPRJMOD}/mylib.pretty\") (options \"\") (descr \"\")))\n").unwrap();
    let pad = |n: u8| format!("(pad \"{n}\" smd rect (at {n} 0) (size 0.5 1) (layers \"F.Cu\" \"F.Mask\"))");
    std::fs::write(dir.join("mylib.pretty/SOT.kicad_mod"), format!("(footprint \"SOT\" (layer \"F.Cu\") {} {} {})\n", pad(1), pad(2), pad(3))).unwrap();
    let path = dir.join("board.kicad_pcb");
    let (b, mut doc) = kicad::parse(BOARD).unwrap();
    let net = Sx::parse(NETLIST).unwrap();
    let mut p = plan(&b, &net);
    write(&mut doc, &b, &mut p, &net, &path).unwrap();
    let (now, _) = kicad::reparse(&doc, &path).unwrap();
    let parts: Vec<(&str, &str)> = now.parts.iter().map(|q| (q.refdes.as_str(), q.footprint.as_str())).collect();
    assert_eq!(parts, vec![("R1", "R_0603"), ("R2", "R_0603"), ("U1", "mylib:SOT")], "{:?}", p.notes);
    let _ = std::fs::remove_dir_all(&dir);
}
