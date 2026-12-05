// SPDX-License-Identifier: Apache-2.0
//! Following an LED out: through its resistor to the pin of the chip that drives it, and to the
//! supply on its other side.

use pcbcraft::follow::{follow, path_text};
use pcbcraft::kicad;

fn part(r: &str, x: f64, pads: &[(&str, &str)]) -> String {
    let p: String = pads.iter().enumerate().map(|(i, (n, net))| format!("(pad \"{n}\" smd rect (at {} 0) (size 0.5 0.5) (layers \"F.Cu\") (net \"{net}\"))", i as f64)).collect();
    format!("(footprint \"X\" (layer \"F.Cu\") (at {x} 10) (property \"Reference\" \"{r}\" (at 0 -2) (layer \"F.SilkS\")) {p})")
}

#[test]
fn an_led_is_followed_through_its_resistor_to_the_chip() {
    let chip: Vec<(&str, &str)> = vec![("1", "/LED_DRV"), ("2", "/GND"), ("3", "/+3V3"), ("4", "/OTHER")];
    let src = format!(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal)) {} {} {} {})",
        part("LED1", 5.0, &[("1", "/LED_K"), ("2", "/+3V3")]),
        part("R5", 10.0, &[("1", "/LED_K"), ("2", "/LED_DRV")]),
        part("U1", 20.0, &chip),
        // Three more on the supply make it one by the name alone.
        part("C1", 30.0, &[("1", "/+3V3"), ("2", "/GND")]),
    );
    let (b, _) = kicad::parse(&src).unwrap();
    let led = b.parts.iter().position(|p| p.refdes == "LED1").unwrap();
    let ways: Vec<String> = follow(&b, led).iter().map(|w| path_text(&b, w)).collect();
    assert!(ways.contains(&"LED1.1 → /LED_K → R5 → /LED_DRV → U1.1".to_string()), "{ways:?}");
    assert!(ways.contains(&"LED1.2 → /+3V3 (supply)".to_string()), "{ways:?}");
    assert_eq!(ways.len(), 2, "{ways:?}");
}
