// SPDX-License-Identifier: Apache-2.0
//! Copper drawn into a footprint reaches half its line's width past its outline, however the file
//! writes that width: in a `stroke` from KiCad 7 on, in the shape itself before.

use pcbcraft::kicad;

fn reach(width: &str) -> (f64, f64) {
    let text = format!(
        r#"(kicad_pcb (version 20171130) (host pcbnew "(5.1.6)-1")
  (layers (0 F.Cu signal) (31 B.Cu signal) (44 Edge.Cuts user))
  (net 0 "")
  (module LOGO (layer F.Cu) (at 20 20) (fp_text reference L1 (at 0 -3) (layer F.SilkS))
    (fp_poly (pts (xy -1 -0.5) (xy 1 -0.5) (xy 1 0.5) (xy -1 0.5)) (layer F.Cu) {width}))
  (gr_line (start 0 0) (end 40 0) (layer Edge.Cuts) (width 0.1))
  (gr_line (start 40 0) (end 40 40) (layer Edge.Cuts) (width 0.1))
  (gr_line (start 40 40) (end 0 40) (layer Edge.Cuts) (width 0.1))
  (gr_line (start 0 40) (end 0 0) (layer Edge.Cuts) (width 0.1)))"#
    );
    let (board, _) = kicad::parse(&text).unwrap();
    let pad = &board.parts[0].pads[0];
    (pad.hx, pad.hy)
}

#[test]
fn drawn_copper_is_as_wide_in_an_old_file_as_in_a_new_one() {
    for width in ["(width 0.2)", "(stroke (width 0.2) (type solid))"] {
        let (hx, hy) = reach(width);
        assert!((hx - 1.1).abs() < 1e-9 && (hy - 0.6).abs() < 1e-9, "{width}: {hx} x {hy}");
    }
}
