// SPDX-License-Identifier: Apache-2.0
//! A current-sense resistor put into a part's supply: the part's pins and its own capacitors go
//! behind it, the rest of the rail stays, and a shunt that cannot be made leaves the sheet as it
//! was. Needs KiCad's symbol libraries.

use pcbcraft::schedit::{self, AddOptions};
use pcbcraft::schematic;
use pcbcraft::shunt::{shunt, Params};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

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

/// Two memories and a capacitor by each, all on +3V3 and GND.
fn two_chips_on_a_rail(name: &str) -> Option<PathBuf> {
    if schedit::search(Path::new("."), &["Memory_EEPROM".into(), "24LC02".into()], 1).is_empty() {
        eprintln!("no KiCad symbol libraries here: skipped");
        return None;
    }
    let dir = std::env::temp_dir().join(format!("pcbcraft-shunt-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.kicad_sch");
    std::fs::remove_file(&file).ok();
    schedit::create(&file, "test", "A4").unwrap();
    edit(&file, |d| {
        d.add("Memory_EEPROM:24LC02", &AddOptions { at: Some((100.0, 100.0)), ..Default::default() })?;
        d.add("Memory_EEPROM:24LC02", &AddOptions { at: Some((160.0, 100.0)), ..Default::default() })?;
        d.add("Device:C", &AddOptions { at: Some((130.0, 100.0)), ..Default::default() })?;
        d.add("Device:C", &AddOptions { at: Some((190.0, 100.0)), ..Default::default() }).map(|_| ())
    })
    .unwrap();
    let pins = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    edit(&file, |d| d.connect(&pins(&["U1.8", "U2.8", "C1.1", "C2.1"]), Some("+3V3"), None, &[])).unwrap();
    edit(&file, |d| d.connect(&pins(&["U1.4", "U2.4", "C1.2", "C2.2"]), Some("GND"), None, &[])).unwrap();
    Some(file)
}

#[test]
fn a_part_and_its_capacitor_go_behind_the_shunt() {
    let Some(file) = two_chips_on_a_rail("in") else { return };
    let said = RefCell::new(Vec::new());
    let p = Params { spec: "U1".into(), caps: Some("C1".into()), ..Default::default() };
    let wrote = shunt(&file, &p, &|line| said.borrow_mut().push(line)).unwrap();
    assert_eq!(wrote, file);
    // The part and its capacitor are behind the shunt, the other chip and its capacitor on the rail.
    assert_eq!(net(&file, "U1", "8"), "+3V3_U1");
    assert_eq!(net(&file, "C1", "1"), "+3V3_U1");
    assert_eq!(net(&file, "U2", "8"), "+3V3");
    assert_eq!(net(&file, "C2", "1"), "+3V3");
    assert_eq!(net(&file, "RS1", "1"), "+3V3");
    assert_eq!(net(&file, "RS1", "2"), "+3V3_U1");
    // Ground is where it was, for all of them.
    for (r, pin) in [("U1", "4"), ("U2", "4"), ("C1", "2"), ("C2", "2")] {
        assert_eq!(net(&file, r, pin), "GND", "{r}.{pin}");
    }
    let s = schematic::load(&file, false).unwrap();
    let rs = s.sheets.iter().flat_map(|sh| &sh.symbols).find(|y| y.reference == "RS1").unwrap();
    assert_eq!(rs.value, "1R");
    assert!(rs.footprint.ends_with("R_0603_1608Metric"), "{}", rs.footprint);
    let said = said.borrow();
    assert!(said.last().unwrap().starts_with("shunt      RS1 1R between +3V3 and +3V3_U1"), "{said:?}");
}

#[test]
fn the_current_sizes_the_package() {
    let Some(file) = two_chips_on_a_rail("amps") else { return };
    let p = Params { spec: "U1.8".into(), caps: Some("none".into()), value: Some("0R1".into()), current: Some(1.0), net: Some("V_MEM".into()), ..Default::default() };
    shunt(&file, &p, &|_| {}).unwrap();
    assert_eq!(net(&file, "U1", "8"), "V_MEM");
    assert_eq!(net(&file, "C1", "1"), "+3V3");
    let s = schematic::load(&file, false).unwrap();
    let rs = s.sheets.iter().flat_map(|sh| &sh.symbols).find(|y| y.reference == "RS1").unwrap();
    // 100 mW through it: twice that in hand is 1206.
    assert!(rs.footprint.ends_with("R_1206_3216Metric"), "{}", rs.footprint);
}

#[test]
fn a_shunt_that_cannot_be_made_leaves_the_sheet_as_it_was() {
    let Some(file) = two_chips_on_a_rail("back") else { return };
    let before = std::fs::read(&file).unwrap();
    // Two chips on the rail: whose capacitors are whose must be said.
    let e = shunt(&file, &Params { spec: "U1".into(), ..Default::default() }, &|_| {}).unwrap_err();
    assert!(e.contains("feeds U2 too") && e.contains("C1") && e.contains("C2"), "{e}");
    assert_eq!(std::fs::read(&file).unwrap(), before);
    // Refused after the pins were already taken off the rail: the sheet is put back.
    let e = shunt(&file, &Params { spec: "U1".into(), caps: Some("C1".into()), current: Some(10.0), ..Default::default() }, &|_| {}).unwrap_err();
    assert!(e.contains("100.00 W"), "{e}");
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert_eq!(net(&file, "U1", "8"), "+3V3");
    // A capacitor that is not on the rail is no capacitor of the part.
    let e = shunt(&file, &Params { spec: "U1".into(), caps: Some("C9".into()), ..Default::default() }, &|_| {}).unwrap_err();
    assert!(e.contains("C9 is no capacitor"), "{e}");
}

#[test]
fn nets_that_an_edit_joined_are_told() {
    let Some(file) = two_chips_on_a_rail("join") else { return };
    edit(&file, |d| d.connect(&["U1.5".into()], Some("SDA_A"), Some("labels"), &[])).unwrap();
    edit(&file, |d| d.connect(&["U2.5".into()], Some("SDA_B"), Some("labels"), &[])).unwrap();
    let before = schematic::load(&file, false).unwrap();
    assert!(schematic::joined(&before, &before, "", &[]).is_empty());
    // One label renamed to the other's name: two nets are one.
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"SDA_B\""));
    // The same file name in a folder beside: the root sheet goes by its file's name.
    let beside = file.parent().unwrap().join("after");
    std::fs::create_dir_all(&beside).unwrap();
    let other = beside.join("t.kicad_sch");
    std::fs::write(&other, text.replace("\"SDA_B\"", "\"SDA_A\"")).unwrap();
    let after = schematic::load(&other, false).unwrap();
    let faults = schematic::joined(&before, &after, "", &[]);
    assert_eq!(faults.len(), 1, "{faults:?}");
    assert!(faults[0].contains("SDA_A") && faults[0].contains("SDA_B") && faults[0].contains("now joins"), "{faults:?}");
    // A pin moved to a net with pins that stayed is a fault of its own.
    let faults = schematic::joined(&before, &before, "", &["U1.8".into()]);
    assert!(faults.iter().any(|f| f.starts_with("U1.8 ended on")), "{faults:?}");
}
