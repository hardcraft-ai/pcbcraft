// SPDX-License-Identifier: Apache-2.0
//! A sheet taken in from elsewhere brought up to its original in place: the parts that stay keep
//! their references and identities, the box its place, pins and nets; what was set in the copy is
//! kept and what was drawn in it stops the update; nothing is written when it is refused.

use pcbcraft::schedit::{add_sheet, update_sheet, AddSheetOptions, UpdateSheetDone, UpdateSheetOptions};
use pcbcraft::schematic::load;
use std::path::{Path, PathBuf};
use std::process::Command;

const LIB: &str = r#"(lib_symbols (symbol "Device:R" (symbol "R_0_1" (rectangle (start -1 -2.5) (end 1 2.5)))
  (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
                  (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))"#;

/// A resistor at (x, 50): pin 1 at 46.19, pin 2 at 53.81.
fn r(uuid: &str, reference: &str, value: &str, x: f64, more: &str) -> String {
    format!(
        r#"(symbol (lib_id "Device:R") (at {x} 50 0) (unit 1) {more} (uuid "{uuid}") (property "Reference" "{reference}" (at {x} 48 0)) (property "Value" "{value}" (at {x} 52 0)))
"#
    )
}

fn port(name: &str, x: f64, y: f64) -> String {
    format!("(hierarchical_label \"{name}\" (shape passive) (at {x} {y} 0) (uuid \"h-{name}\"))\n")
}

fn wire(x1: f64, x2: f64) -> String {
    format!("(wire (pts (xy {x1} 46.19) (xy {x2} 46.19)) (stroke (width 0) (type default)) (uuid \"w{x1}\"))\n")
}

fn sheet(body: &[String]) -> String {
    format!("(kicad_sch (version 20250114) (generator \"eeschema\") (uuid \"blk\") (paper \"A4\") {LIB}\n{})\n", body.concat())
}

/// The first version: R1 and R2 joined at A, their other ends B and C.
fn first() -> String {
    sheet(&[r("u1", "R1", "10k", 50.0, ""), r("u2", "R2", "22k", 70.0, "(dnp yes)"), wire(50.0, 70.0), port("A", 50.0, 46.19), port("B", 70.0, 53.81), port("C", 50.0, 53.81)])
}

/// The second, drawn again with identities of its own: R1 another value, R2 fitted, R3 new from A
/// to D, and the port C gone.
fn second() -> String {
    sheet(&[
        r("n1", "R1", "12k", 50.0, ""),
        r("n2", "R2", "22k", 80.0, "(dnp no)"),
        r("n3", "R3", "1k", 60.0, ""),
        wire(50.0, 60.0),
        wire(60.0, 80.0),
        port("A", 50.0, 46.19),
        port("B", 80.0, 53.81),
        port("D", 60.0, 53.81),
    ])
}

fn git(d: &Path, args: &[&str]) {
    let o = Command::new("git").arg("-C").arg(d).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

struct Case {
    dir: PathBuf,
    top: PathBuf,
    src: PathBuf,
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The first version kept in git, taken onto a board that has an R1 and an R3 of its own, with A
/// and C on nets.
fn case(name: &str, kept: bool) -> Case {
    let dir = std::env::temp_dir().join(format!("pcbcraft-sheet-update-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("archive/blk")).unwrap();
    std::fs::create_dir_all(dir.join("board")).unwrap();
    let src = dir.join("archive/blk/blk.kicad_sch");
    std::fs::write(&src, first()).unwrap();
    std::fs::write(dir.join("archive/blk/sheet.toml"), "version = \"1.0.0\"\n").unwrap();
    if kept {
        git(&dir.join("archive"), &["init", "-q"]);
        git(&dir.join("archive"), &["add", "."]);
        git(&dir.join("archive"), &["commit", "-qm", "first"]);
    }
    let top = dir.join("board/top.kicad_sch");
    std::fs::write(&top, sheet(&[r("t1", "R1", "1", 150.0, ""), r("t3", "R3", "3", 170.0, "")]).replace("\"blk\"", "\"topu\"")).unwrap();
    std::fs::write(dir.join("board/top.kicad_pro"), "{}\n").unwrap();
    let nets = vec![("A".into(), "NET_A".into()), ("C".into(), "NET_C".into())];
    add_sheet(&top, None, &src, &AddSheetOptions { name: None, at: None, nets }).unwrap();
    Case { dir, top, src }
}

impl Case {
    fn move_on(&self) {
        std::fs::write(&self.src, second()).unwrap();
        std::fs::write(self.src.with_file_name("sheet.toml"), "version = \"1.1.0\"\n").unwrap();
    }
    fn copy(&self) -> PathBuf {
        self.dir.join("board/blk.kicad_sch")
    }
    fn files(&self) -> (String, String) {
        (std::fs::read_to_string(&self.top).unwrap(), std::fs::read_to_string(self.copy()).unwrap())
    }
    fn update(&self, o: UpdateSheetOptions) -> Result<UpdateSheetDone, String> {
        update_sheet(&self.top, None, "blk", &o)
    }
    fn edit(&self, from: &str, to: &str) {
        let t = std::fs::read_to_string(self.copy()).unwrap();
        assert!(t.contains(from), "{from}: {t}");
        std::fs::write(self.copy(), t.replacen(from, to, 1)).unwrap();
    }
    fn net(&self, part: &str, pin: &str) -> String {
        let s = load(&self.top, false).unwrap();
        let y = s.sheets.iter().flat_map(|x| &x.symbols).find(|y| y.reference == part).unwrap_or_else(|| panic!("no {part}"));
        s.nets[y.pins.iter().find(|q| q.number == pin).unwrap().net].clone()
    }
    /// The identity of a part of the copy.
    fn uuid(&self, part: &str) -> String {
        let s = pcbcraft::sexpr::Sx::parse(&std::fs::read_to_string(self.copy()).unwrap()).unwrap();
        let y = s.children("symbol").find(|y| y.children("property").any(|p| p.text(1) == Some("Reference") && p.text(2) == Some(part))).unwrap();
        y.child("uuid").unwrap().text(1).unwrap().to_string()
    }
}

#[test]
fn a_sheet_is_brought_up_to_its_original_and_its_parts_stay_who_they_are() {
    let c = case("plain", true);
    // The board has an R1: the sheet's is R4 here (R3 is the board's too), R2 is its own.
    assert_eq!((c.net("R4", "1"), c.net("R4", "2")), ("/NET_A".into(), "/NET_C".into()));
    assert!(c.update(UpdateSheetOptions::default()).unwrap().current, "nothing has changed yet");
    let path = load(&c.top, false).unwrap().sheets[1].path.clone();
    let (r4, r2) = (c.uuid("R4"), c.uuid("R2"));
    c.move_on();

    let was = c.files();
    let dry = c.update(UpdateSheetOptions { dry_run: true, ..Default::default() }).unwrap();
    assert!(c.files() == was, "a dry run writes nothing");

    let d = c.update(UpdateSheetOptions { nets: vec![("D".into(), "NET_D".into())], ..Default::default() }).unwrap();
    assert_eq!((dry.added.clone(), dry.set.clone()), (d.added.clone(), d.set.clone()));
    assert!(d.base && !d.current && d.kept.is_empty() && d.lost.is_empty() && d.removed.is_empty(), "{d:?}");
    assert_eq!((d.was_version.as_deref(), d.version.as_deref(), d.parts), (Some("1.0.0"), Some("1.1.0"), 3));
    // Its R3 is new, and R3 is the board's.
    assert_eq!(d.added, vec![("R3".to_string(), "R5".to_string())]);
    let set: Vec<String> = d.set.iter().map(|s| format!("{} {} {} {}", s.part, s.key, s.was, s.is)).collect();
    assert_eq!(set, ["R4 Value 10k 12k", "R2 dnp yes no"]);
    assert_eq!(d.diff.only_b, ["R5"]);
    assert_eq!((c.uuid("R4"), c.uuid("R2")), (r4, r2), "a board finds its footprints by these");
    assert_eq!(load(&c.top, false).unwrap().sheets[1].path, path);

    // The box: C is gone with its stub and its name, D is new and joined, A is where it was.
    assert_eq!(d.pins_gone, vec![("C".to_string(), "/NET_C".to_string())]);
    assert_eq!(d.pins_new.iter().map(|p| (p.0.as_str(), p.2.as_deref())).collect::<Vec<_>>(), [("D", Some("NET_D"))]);
    assert_eq!((c.net("R4", "1"), c.net("R5", "1"), c.net("R5", "2")), ("/NET_A".into(), "/NET_A".into(), "/NET_D".into()));
    let (top, _) = c.files();
    assert!(!top.contains("NET_C") && top.contains(&d.sha256) && top.contains("\"1.1.0\"") && !top.contains("\"1.0.0\""), "{top}");
    assert!(c.update(UpdateSheetOptions::default()).unwrap().current);
}

#[test]
fn what_was_set_in_the_copy_is_kept() {
    let c = case("kept", true);
    c.edit("\"22k\"", "\"24k\"");
    c.edit("\"10k\"", "\"11k\"");
    let at = "(property \"Reference\" \"R2\"";
    c.edit(at, &format!("(property \"LCSC\" \"C25\" (at 71 51 0) (hide yes))\n{at}"));
    c.move_on();
    let d = c.update(UpdateSheetOptions::default()).unwrap();
    let kept: Vec<String> = d.kept.iter().map(|s| format!("{} {} {:?} {:?} {:?}", s.part, s.key, s.was, s.is, s.theirs)).collect();
    // R4's value has moved on in the original too: the one here stays, and it is told.
    assert_eq!(kept, ["R4 Value \"10k\" \"11k\" Some(\"12k\")", "R2 LCSC \"\" \"C25\" None", "R2 Value \"22k\" \"24k\" None"]);
    let copy = c.files().1;
    assert!(copy.contains("\"24k\"") && copy.contains("\"11k\"") && !copy.contains("\"12k\"") && copy.contains("(property \"LCSC\" \"C25\""), "{copy}");
    // The field moves with its part, which stands 10 mm further in the new drawing.
    assert!(copy.contains("81 51"), "{copy}");
}

#[test]
fn parts_and_joins_changed_in_the_copy_stop_it() {
    let c = case("drawn", true);
    let at = "(symbol (lib_id";
    let t = std::fs::read_to_string(c.copy()).unwrap();
    let at = if t.contains(at) { at } else { "(symbol\n\t\t(lib_id" };
    c.edit(at, &format!("{}{at}", r("mine", "R9", "0", 100.0, "")));
    c.move_on();
    let was = c.files();
    let e = c.update(UpdateSheetOptions::default()).unwrap_err();
    assert!(e.contains("R9") && e.contains("--discard") && !e.contains("R2"), "{e}");
    assert!(c.files() == was);
    let d = c.update(UpdateSheetOptions { discard: true, ..Default::default() }).unwrap();
    assert_eq!(d.removed, ["R9"]);
    assert!(d.lost.iter().any(|l| l.contains("R9")), "{:?}", d.lost);
}

#[test]
fn without_its_history_differences_are_told_and_not_guessed() {
    let c = case("bare", false);
    c.move_on();
    let e = c.update(UpdateSheetOptions::default()).unwrap_err();
    assert!(e.contains("not found") && e.contains("R4: 10k → 12k"), "{e}");
    let (r4, r2) = (c.uuid("R4"), c.uuid("R2"));
    let d = c.update(UpdateSheetOptions { discard: true, ..Default::default() }).unwrap();
    assert!(!d.base);
    assert_eq!((c.uuid("R4"), c.uuid("R2")), (r4, r2), "matched by what they are");
}

#[test]
fn what_cannot_be_done_is_said_and_nothing_is_written() {
    let c = case("refused", true);
    c.move_on();
    let was = c.files();
    let nets = |a: &str, b: &str| UpdateSheetOptions { nets: vec![(a.into(), b.into())], ..Default::default() };
    assert!(c.update(nets("Q", "X")).unwrap_err().contains("no port"));
    assert!(c.update(nets("A", "X")).unwrap_err().contains("joined already"));
    assert!(update_sheet(&c.top, None, "nope", &UpdateSheetOptions::default()).unwrap_err().contains("blk"));
    let own = UpdateSheetOptions { from: Some(c.copy()), ..Default::default() };
    assert!(c.update(own).unwrap_err().contains("the copy itself"));
    std::fs::remove_file(&c.src).unwrap();
    assert!(c.update(UpdateSheetOptions::default()).unwrap_err().contains("--from"));
    assert!(c.files() == was);
}
