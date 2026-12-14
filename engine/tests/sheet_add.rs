// SPDX-License-Identifier: Apache-2.0
//! A sheet drawn elsewhere taken in as a hierarchical sheet: a copy beside the sheet it goes on,
//! its symbols used by this project under the new box, references that are taken renumbered, a
//! pin on the box for each hierarchical label, where it came from kept on the box, pins put on
//! nets of the sheet above, and nothing written when it is refused.

use pcbcraft::schedit::{self, add_sheet, AddSheetOptions};
use pcbcraft::schematic::load;
use std::path::{Path, PathBuf};

const LIB: &str = r#"(lib_symbols (symbol "Device:R" (symbol "R_0_1" (rectangle (start -1 -2.5) (end 1 2.5)))
  (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
                  (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))"#;

/// A resistor standing upright at (x, y): pin 1 at y - 3.81, pin 2 at y + 3.81, used once by
/// the project `project` on the sheet `path`.
fn r(reference: &str, x: f64, y: f64, project: &str, path: &str) -> String {
    format!(
        r#"(symbol (lib_id "Device:R") (at {x} {y} 0) (unit 1) (uuid "u-{reference}-{x}") (property "Reference" "{reference}" (at 0 0 0)) (property "Value" "10k" (at 0 0 0))
  (instances (project "{project}" (path "{path}" (reference "{reference}") (unit 1)))))"#
    )
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pcbcraft-sheet-add-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("archive/blk")).unwrap();
    std::fs::create_dir_all(d.join("board")).unwrap();
    d
}

/// The archived sheet: R1 and R2 joined at their first pins and brought out as A; R2.2 as B,
/// R1.2 as VCC_IN, drawn as a sheet of another project. A sheet.toml beside it gives its version.
fn archive(d: &Path) -> PathBuf {
    let p = "/aaaa/bbbb";
    let text = format!(
        r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "blk") (paper "A4") {LIB} {} {}
  (wire (pts (xy 50 46.19) (xy 70 46.19)) (stroke (width 0) (type default)) (uuid "w1"))
  (hierarchical_label "A" (shape passive) (at 50 46.19 180) (effects (font (size 1.27 1.27)) (justify right)) (uuid "h1"))
  (hierarchical_label "B" (shape input) (at 70 53.81 0) (effects (font (size 1.27 1.27)) (justify left)) (uuid "h2"))
  (hierarchical_label "VCC_IN" (shape passive) (at 50 53.81 180) (effects (font (size 1.27 1.27)) (justify right)) (uuid "h3")))"#,
        r("R1", 50.0, 50.0, "lib", p),
        r("R2", 70.0, 50.0, "lib", p)
    );
    let f = d.join("archive/blk/blk.kicad_sch");
    std::fs::write(&f, text).unwrap();
    std::fs::write(d.join("archive/blk/sheet.toml"), "id = \"blk\"\nversion = \"1.2.0\" # the sheet's own\n").unwrap();
    f
}

/// A board's top sheet with a resistor R1 of its own, and its project file.
fn top_with_r1(d: &Path) -> PathBuf {
    let text = format!(r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "topu") (paper "A4") {LIB} {}
  (sheet_instances (path "/" (page "1"))))"#, r("R1", 150.0, 150.0, "top", "/topu"));
    let f = d.join("board/top.kicad_sch");
    std::fs::write(&f, text).unwrap();
    std::fs::write(d.join("board/top.kicad_pro"), "{\n  \"sheets\": [[\"topu\", \"Root\"]]\n}\n").unwrap();
    f
}

fn opts(nets: &[(&str, &str)]) -> AddSheetOptions {
    AddSheetOptions { name: None, at: None, nets: nets.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() }
}

fn net(file: &Path, part: &str, pin: &str) -> String {
    let s = load(file, false).unwrap();
    let y = s.sheets.iter().flat_map(|sh| &sh.symbols).find(|y| y.reference == part).unwrap();
    s.nets[y.pins.iter().find(|q| q.number == pin).unwrap().net].clone()
}

#[test]
fn a_sheet_goes_into_a_fresh_schematic_as_a_copy_that_remembers_its_source() {
    let d = scratch("fresh");
    let src = archive(&d);
    let top = d.join("board/fresh.kicad_sch");
    schedit::create(&top, "fresh", "A4").unwrap();
    let done = add_sheet(&top, None, &src, &opts(&[])).unwrap();
    assert_eq!(done.file, d.join("board/blk.kicad_sch"));
    assert_eq!(done.parts, 2);
    assert!(done.refs.is_empty(), "{:?}", done.refs);
    let pins: Vec<(&str, &str)> = done.pins.iter().map(|p| (p.0.as_str(), p.1.as_str())).collect();
    assert_eq!(pins, vec![("A", "passive"), ("B", "input"), ("VCC_IN", "passive")]);
    assert!(done.pins.iter().all(|p| p.2.is_none()));
    assert_eq!(done.version.as_deref(), Some("1.2.0"));
    assert_eq!(done.sha256, pcbcraft::service::sha256(&std::fs::read(&src).unwrap()));

    // Read back: the sheet is there with its parts by their references, used by this project.
    let s = load(&top, false).unwrap();
    assert_eq!(s.sheets.len(), 2);
    assert_eq!(s.sheets[1].names, vec!["blk".to_string()]);
    let mut refs: Vec<&str> = s.sheets[1].symbols.iter().map(|y| y.reference.as_str()).collect();
    refs.sort();
    assert_eq!(refs, vec!["R1", "R2"]);
    let copy = std::fs::read_to_string(&done.file).unwrap();
    assert!(copy.contains("(project \"fresh\""), "{copy}");
    assert!(!copy.contains("(project \"lib\""), "the source's uses are gone: {copy}");
    assert!(copy.contains(&format!("(path \"{}\"", s.sheets[1].path)), "{copy}");
    // The box keeps where the copy came from.
    let text = std::fs::read_to_string(&top).unwrap();
    for key in ["Source", "Source_sha256", "Source_version"] {
        assert!(text.contains(&format!("(property \"{key}\"")), "{key}: {text}");
    }
    assert!(text.contains(&done.sha256));
    // In the file as KiCad writes strings: a backslash of a Windows path doubled.
    let source = std::fs::canonicalize(&src).unwrap().display().to_string().replace('\\', "\\\\");
    assert!(text.contains(&format!("\"{source}\"")) || text.contains("blk.kicad_sch@"), "{text}");
    let pro = std::fs::read_to_string(d.join("board/fresh.kicad_pro")).unwrap();
    assert!(pro.contains("\"blk\""), "{pro}");

    // The same sheet again is refused: a second use is not made yet; nor is a file written over.
    let again = add_sheet(&top, None, &src, &opts(&[])).unwrap_err();
    assert!(again.contains("by that name already"), "{again}");
    std::fs::write(d.join("board/other.kicad_sch"), "").unwrap();
    let other = AddSheetOptions { name: Some("other".into()), at: None, nets: vec![] };
    let e = add_sheet(&top, None, &src, &other).unwrap_err();
    assert!(e.contains("exists already"), "{e}");
}

#[test]
fn references_taken_in_the_design_get_the_next_free_number() {
    let d = scratch("refs");
    let src = archive(&d);
    let top = top_with_r1(&d);
    let done = add_sheet(&top, None, &src, &opts(&[])).unwrap();
    // R1 is the board's; R2 is the copy's own, so its R1 becomes R3.
    assert_eq!(done.refs, vec![("R1".to_string(), "R3".to_string())]);
    let s = load(&top, false).unwrap();
    let mut refs: Vec<&str> = s.sheets.iter().flat_map(|sh| sh.symbols.iter().map(|y| y.reference.as_str())).collect();
    refs.sort();
    assert_eq!(refs, vec!["R1", "R2", "R3"]);
    let copy = std::fs::read_to_string(&done.file).unwrap();
    assert!(copy.contains("(property \"Reference\" \"R3\""), "the field follows the reference: {copy}");
}

#[test]
fn pins_are_put_on_the_nets_asked_and_the_rest_stay_open() {
    let d = scratch("nets");
    let src = archive(&d);
    let top = top_with_r1(&d);
    let done = add_sheet(&top, None, &src, &opts(&[("A", "NET_A")])).unwrap();
    assert_eq!(done.pins.iter().find(|p| p.0 == "A").unwrap().2.as_deref(), Some("NET_A"));
    assert!(done.pins.iter().filter(|p| p.0 != "A").all(|p| p.2.is_none()));
    // R3 is the copy's R1: both first pins are on the label's net from above.
    assert_eq!(net(&top, "R3", "1"), "/NET_A");
    assert_eq!(net(&top, "R2", "1"), "/NET_A");

    // A supply by its power symbol, when KiCad's power library is here.
    if schedit::search(Path::new("."), &["power".into(), "+3V3".into()], 1).is_empty() {
        eprintln!("no KiCad symbol libraries here: the supply is not tried");
        return;
    }
    let d = scratch("supply");
    let src = archive(&d);
    let top = top_with_r1(&d);
    let done = add_sheet(&top, None, &src, &opts(&[("VCC_IN", "+3V3"), ("B", "CTRL")])).unwrap();
    assert_eq!(net(&top, "R3", "2"), "+3V3");
    assert_eq!(net(&top, "R2", "2"), "/CTRL");
    assert!(std::fs::read_to_string(&top).unwrap().contains("(lib_id \"power:+3V3\")"));
    assert_eq!(done.pins.iter().filter(|p| p.2.is_none()).map(|p| p.0.as_str()).collect::<Vec<_>>(), vec!["A"]);
}

#[test]
fn a_port_the_sheet_has_not_is_refused_and_nothing_is_written() {
    let d = scratch("refused");
    let src = archive(&d);
    let top = top_with_r1(&d);
    let pro = d.join("board/top.kicad_pro");
    let (was, pro_was) = (std::fs::read_to_string(&top).unwrap(), std::fs::read_to_string(&pro).unwrap());
    let e = add_sheet(&top, None, &src, &opts(&[("A", "NET_A"), ("SCL", "I2C_SCL")])).unwrap_err();
    assert!(e.contains("SCL") && e.contains("no port"), "{e}");
    assert!(add_sheet(&top, None, &src, &AddSheetOptions { name: Some("a/b".into()), at: None, nets: vec![] }).is_err());
    assert_eq!(std::fs::read_to_string(&top).unwrap(), was);
    assert_eq!(std::fs::read_to_string(&pro).unwrap(), pro_was);
    assert!(!d.join("board/blk.kicad_sch").exists());
}
