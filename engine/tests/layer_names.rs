// SPDX-License-Identifier: Apache-2.0
//! Boards of KiCad 5 and before whose copper layers go by names of their maker's own.

use pcbcraft::{drc, kicad};

/// A two-pad part on the front, one on the back and a track of another net on the front, over the
/// first part's pad; the layers by the names and numbers given.
fn board(layers: &str, front: &str, back: &str) -> String {
    format!(
        "(kicad_pcb (version 20171130) (host pcbnew 5.1.8) (general (thickness 1.6)) (page A4) (layers {layers} (44 Edge.Cuts user)) (net 0 \"\") (net 1 A) (net 2 B)
 (gr_line (start 0 0) (end 20 0) (layer Edge.Cuts) (width 0.1)) (gr_line (start 20 0) (end 20 20) (layer Edge.Cuts) (width 0.1))
 (gr_line (start 20 20) (end 0 20) (layer Edge.Cuts) (width 0.1)) (gr_line (start 0 20) (end 0 0) (layer Edge.Cuts) (width 0.1))
 (module R (layer {front}) (at 5 5) (fp_text reference R1 (at 0 0) (layer F.SilkS))
  (pad 1 smd rect (at -1 0) (size 1 1) (layers {front} F.Mask) (net 1 A)) (pad 2 smd rect (at 1 0) (size 1 1) (layers {front} F.Mask) (net 1 A)))
 (module R (layer {back}) (at 5 15) (fp_text reference R2 (at 0 0) (layer B.SilkS))
  (pad 1 smd rect (at -1 0) (size 1 1) (layers {back} B.Mask) (net 1 A)) (pad 2 smd rect (at 1 0) (size 1 1) (layers {back} B.Mask) (net 1 A)))
 (segment (start 2 5) (end 4.2 5) (width 0.2) (layer {front}) (net 2)))"
    )
}

#[test]
fn copper_layers_of_the_makers_own_names_are_read_by_their_number() {
    for (layers, front, back, names) in [
        ("(0 F.Cu signal) (31 B.Cu signal)", "F.Cu", "B.Cu", vec!["F.Cu", "B.Cu"]),
        ("(0 Top signal) (31 Bottom signal)", "Top", "Bottom", vec!["F.Cu", "B.Cu"]),
        ("(0 C1F.Cu signal) (1 GND power) (2 PWR mixed) (31 \"C4 B.Cu\" signal)", "C1F.Cu", "\"C4 B.Cu\"", vec!["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]),
        // Counted from the back, as the first files with names were.
        ("(15 Fronte signal) (0 Retro signal)", "Fronte", "Retro", vec!["F.Cu", "B.Cu"]),
    ] {
        let (b, doc) = kicad::parse(&board(layers, front, back)).unwrap();
        assert_eq!(b.layers, names, "{layers}");
        let (f, k) = (1, 1 << (names.len() - 1));
        assert!(b.parts[0].pads.iter().all(|p| p.layers == f), "{layers}");
        assert!(b.parts[1].pads.iter().all(|p| p.layers == k), "{layers}");
        assert_eq!(drc::check(&b).count("clearance"), 1, "the track over the pad: {layers}");
        // Written out by KiCad's names, the maker's kept beside them, and read the same again.
        let text = doc.root.write();
        assert_eq!(kicad::parse(&text).unwrap().0.layers, names);
        if front == "Top" {
            assert!(text.contains("\"F.Cu\" signal \"Top\"") && !text.contains("(layer Top)"), "{text}");
        }
    }
}
