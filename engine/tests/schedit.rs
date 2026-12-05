// SPDX-License-Identifier: Apache-2.0
//! Changing a schematic by commands: parts from KiCad's libraries put on a sheet, pins joined the
//! way the style says, a part moved with what hangs off it, taken away without taking more.
//! Needs KiCad's symbol libraries; without them there is nothing to test against.

use pcbcraft::schedit::{self, AddOptions, SetOptions};
use pcbcraft::schematic;
use std::path::Path;

fn net(file: &Path, part: &str, pin: &str) -> String {
    let s = schematic::load(file, false).unwrap();
    let y = s.sheets.iter().flat_map(|sh| &sh.symbols).find(|y| y.reference == part).unwrap();
    let q = y.pins.iter().find(|q| q.number == pin).unwrap();
    s.nets[q.net].trim_start_matches('/').to_string()
}

fn edit(file: &Path, f: impl FnOnce(&mut schedit::Doc) -> Result<(), String>) -> Result<(), String> {
    let mut d = schedit::open(file, None)?;
    f(&mut d)?;
    d.save()
}

#[test]
fn parts_are_put_on_joined_moved_and_taken_away() {
    if schedit::search(Path::new("."), &["Device".into(), "R".into()], 1).is_empty() {
        eprintln!("no KiCad symbol libraries here: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pcbcraft-schedit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::remove_file(&file).ok();
    schedit::create(&file, "test", "A4").unwrap();

    edit(&file, |d| {
        d.add("Device:R", &AddOptions { value: Some("1k".into()), at: Some((100.0, 80.0)), rot: 90.0, ..Default::default() })?;
        d.add("Device:LED", &AddOptions { at: Some((100.0, 100.0)), ..Default::default() }).map(|_| ())
    })
    .unwrap();
    // Labels: both ends of the name on one net, the supply by its symbol.
    edit(&file, |d| d.connect(&["R1.2".into(), "D1.2".into()], Some("LED_A"), Some("labels"))).unwrap();
    edit(&file, |d| d.connect(&["D1.1".into()], Some("GND"), None)).unwrap();
    assert_eq!(net(&file, "R1", "2"), "LED_A");
    assert_eq!(net(&file, "D1", "2"), "LED_A");
    assert_eq!(net(&file, "D1", "1"), "GND");
    assert_ne!(net(&file, "R1", "1"), "LED_A");

    // Joining a pin of one net to another is refused.
    assert!(edit(&file, |d| d.connect(&["R1.2".into()], Some("OTHER"), None)).is_err());

    // Moved, its label goes with it and stays on its net.
    edit(&file, |d| d.set("R1", &SetOptions { by: Some((-25.4, 0.0)), ..Default::default() })).unwrap();
    assert_eq!(net(&file, "R1", "2"), "LED_A");
    assert_ne!(net(&file, "R1", "1"), "LED_A");

    // A wire, then: R1.1 to D1.1 along square corners.
    edit(&file, |d| d.connect(&["R1.1".into(), "D1.1".into()], None, Some("wires"))).unwrap();
    assert_eq!(net(&file, "R1", "1"), "GND");

    // Taking the LED away leaves the resistor's label.
    edit(&file, |d| d.remove(&["D1".into()])).unwrap();
    assert_eq!(net(&file, "R1", "2"), "LED_A");
    std::fs::remove_dir_all(&dir).ok();
}
