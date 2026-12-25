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

/// A plain box's points, mm, as a VRML shape.
fn solid(x: [f64; 2], y: [f64; 2], z: [f64; 2]) -> String {
    let mut pts = Vec::new();
    for a in x {
        for b in y {
            for c in z {
                pts.push(format!("{:.5} {:.5} {:.5}", a / 2.54, b / 2.54, c / 2.54));
            }
        }
    }
    format!("Shape {{ geometry IndexedFaceSet {{ coord Coordinate {{ point [ {} ] }} coordIndex [ 0 1 3 2 -1 4 5 7 6 -1 ] }} }}\n", pts.join(", "))
}

/// A connector with three pins in an L and its body off to one side, its model's origin in the
/// middle of the body and the pins' tips 3 mm under it (PCB-504).
fn connector(dir: &std::path::Path, offset: &str, rotate: &str) -> pcbcraft::board::Part {
    let pins = [[-4.0, 3.0], [0.0, 3.0], [4.0, 5.0]];
    let mut wrl = String::from("#VRML V2.0 utf8\n");
    wrl += &solid([-8.0, 8.0], [-10.0, 6.0], [-5.0, 5.0]);
    for p in pins {
        wrl += &solid([p[0] - 0.25, p[0] + 0.25], [p[1] - 0.25, p[1] + 0.25], [-8.0, -5.0]);
    }
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("J.wrl"), wrl).unwrap();
    // The footprint's origin is at pin 1: the model has to go 4 to the right and 3 down.
    let pads: String = pins.iter().enumerate().map(|(i, p)| format!("(pad \"{}\" thru_hole circle (at {} {}) (size 1.6 1.6) (drill 1) (layers \"*.Cu\" \"*.Mask\"))\n", i + 1, p[0] + 4.0, 3.0 - p[1])).collect();
    let text = format!(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\")\n (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n (footprint \"Lib:J\" (layer \"F.Cu\") (at 50 50) (property \"Reference\" \"J1\" (at 0 0) (layer \"F.SilkS\"))\n {pads} (model \"${{KIPRJMOD}}/J.wrl\" (offset (xyz {offset})) (scale (xyz 1 1 1)) (rotate (xyz {rotate})))))"
    );
    kicad::parse(&text).unwrap().0.parts.remove(0)
}

#[test]
fn a_part_with_pins_is_seated_by_its_pins() {
    use pcbcraft::enclosure::model_points;
    use pcbcraft::pinfit::{fit, stands};
    let dir = std::env::temp_dir().join(format!("pcbcraft-pinfit-{}", std::process::id()));
    // Wherever it lies and whichever way it is turned, the pins find their holes, and the body's
    // bottom, not the pins' tips, stands on the board.
    for (offset, rotate) in [("0 0 0", "0 0 0"), ("4 -3 8", "0 0 0"), ("0 0 0", "0 0 90"), ("1 2 3", "0 0 180")] {
        let p = connector(&dir, offset, rotate);
        let f = fit(&p, &model_points(&p, &dir).unwrap()).unwrap();
        assert_eq!((f.offset, f.rotate, f.filled, f.holes), ([4.0, -3.0, 5.0], [0.0; 3], 3, 3), "from {offset} turned {rotate}");
        assert!(f.also.is_empty(), "{:?}", f.also);
    }
    // Pins in the holes: how high the body stands, right and on the pins' tips.
    for (z, high) in [("5", 0.0), ("8", 3.0)] {
        let p = connector(&dir, &format!("4 -3 {z}"), "0 0 0");
        let at = stands(&p, &model_points(&p, &dir).unwrap()).unwrap();
        assert!((at - high).abs() < 0.01, "{at} at {z}");
    }
    let p = connector(&dir, "0 0 5", "0 0 0");
    assert_eq!(stands(&p, &model_points(&p, &dir).unwrap()), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_connector_at_the_edge_holds_the_board_between_its_pads() {
    let part = |back: &str| {
        let text = format!(
            r#"(kicad_pcb (version 20260206) (generator "pcbnew") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (footprint "Lib:SMA" (layer "F.Cu") (at 10 10) (property "Reference" "J7" (at 0 -4) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 4 1.5) (layers "F.Cu" "F.Mask"))
    (pad "2" smd rect (at 0 4) (size 4 1.5) (layers "F.Cu" "F.Mask"))
    (pad "2" smd rect (at 0 4) (size 4 1.5) (layers "{back}"))))"#
        );
        kicad::parse(&text).unwrap().0.parts.remove(0)
    };
    assert!(pcbcraft::pinfit::edge_mounted(&part("B.Cu")));
    assert!(!pcbcraft::pinfit::edge_mounted(&part("F.Cu")));
}

#[test]
fn a_fabs_file_is_in_letters_every_code_page_has() {
    assert_eq!(pcbcraft::fab::csv("2.2µF ±10%"), "2.2uF +/-10%");
    assert_eq!(pcbcraft::fab::csv("4.7\u{3bc}H"), "4.7uH");
    assert_eq!(pcbcraft::fab::csv("10\u{3a9}, 1%"), "\"10ohm, 1%\"");
}
