// SPDX-License-Identifier: Apache-2.0
//! A part's 3D model: a plain box made for it, and a model put in place of the one it had.

use pcbcraft::kicad;
use pcbcraft::models::{box_model, set_model};

const BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (footprint "Lib:SW" (layer "F.Cu") (at 10 10) (property "Reference" "SW1" (at 0 -4) (layer "F.SilkS"))
    (fp_rect (start -3.25 -2) (end 3.25 3) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
    (pad "1" smd rect (at -2 0) (size 1 1) (layers "F.Cu" "F.Mask") (net "A"))
    (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu" "F.Mask") (net "B"))
    (model "${KICAD9_3DMODEL_DIR}/Old.3dshapes/Gone.step" (offset (xyz 1 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 90))))
)"#;

#[test]
fn a_box_over_the_courtyard_and_a_model_in_place_of_the_old() {
    let (b, mut doc) = kicad::parse(BOARD).unwrap();
    let p = &b.parts[0];
    let w = box_model(p, 2.54, 0.25, [0.1, 0.1, 0.1]);
    // The courtyard drawn in by 0.25: x -3..3, y -1.75..2.75 on the board, the model's y the
    // other way; a tenth of an inch to the unit, 2.54 mm high is 1 unit.
    for corner in ["-1.18110 -1.08268 0.00000", "1.18110 0.68898 1.00000"] {
        assert!(w.contains(corner), "{corner} not in {w}");
    }
    set_model(doc.part_node_mut(0).unwrap(), "${KIPRJMOD}/3dmodels/SW.box.wrl", [0.0; 3], [0.0; 3]);
    let text = doc.root.write();
    assert_eq!(text.matches("(model ").count(), 1, "{text}");
    assert!(text.contains("\"${KIPRJMOD}/3dmodels/SW.box.wrl\""));
    let (again, _) = kicad::parse(&text).unwrap();
    let m = again.parts[0].model.as_ref().unwrap();
    assert_eq!((m.offset, m.rotate), ([0.0; 3], [0.0; 3]));
}
