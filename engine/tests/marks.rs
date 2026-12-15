// SPDX-License-Identifier: Apache-2.0
//! What a board says about itself in print, and the revisions it goes by.

use pcbcraft::board::{Board, PadKind};
use pcbcraft::code2d::{self, Kind};
use pcbcraft::geom::{Pt, RBox};
use pcbcraft::kicad;
use pcbcraft::marks::{self, MarkParams};
use pcbcraft::silk;
use pcbcraft::synth::{self, SynthParams};

fn board() -> (Board, kicad::Doc) {
    let (b, mut doc) = kicad::parse(&synth::board(&SynthParams { parts: 30, seed: 2, layers: 2, placed: true, ..Default::default() })).unwrap();
    doc.set_identity("demo", "r1-x", "2026-01-01").unwrap();
    (b, doc)
}

fn params(rev: &str) -> MarkParams {
    MarkParams { name: "demo".into(), rev: rev.into(), label: Some((20.0, 6.0)), ..Default::default() }
}

fn mark<'a>(b: &'a Board, kind: &str) -> &'a pcbcraft::board::Mark {
    b.marks.iter().find(|m| m.kind == kind).unwrap_or_else(|| panic!("no {kind} mark"))
}

/// A board with room gets its name and revision in letters, the same as a code and a frame for
/// a sticker, each clear of pads; the file's title block holds the two; and marking it again
/// moves nothing.
#[test]
fn a_board_says_what_it_is() {
    let (b, doc) = board();
    let (b, doc, rep) = marks::stamp(&b, &doc, &params("r1-x")).unwrap();
    assert!(rep.no_room.is_empty(), "{:?}", rep.no_room);
    assert_eq!((rep.text.as_str(), rep.code_text.as_str()), ("demo r1-x", "DEMO/R1-X"));
    assert_eq!((b.title.as_str(), b.rev.as_str()), ("demo", "r1-x"));
    assert_eq!(mark(&b, "name").texts[0].text, "demo r1-x");
    assert_eq!(mark(&b, "code").spec, ["qr", "0.5", "DEMO/R1-X"]);
    assert_eq!(mark(&b, "label").spec, ["20x6"]);
    let st = marks::status(&b);
    assert_eq!(st.printed.as_deref(), Some("demo r1-x"));
    assert!(st.label.as_ref().is_some_and(|l| l.1.is_empty()), "parts on the sticker's room: {:?}", st.label);

    let bb = b.bbox();
    for m in &b.marks {
        assert!(m.area.lo.x > bb.lo.x && m.area.lo.y > bb.lo.y && m.area.hi.x < bb.hi.x && m.area.hi.y < bb.hi.y, "{} off the board", m.kind);
        let room = RBox { c: m.area.center(), hx: m.area.w() / 2.0, hy: m.area.h() / 2.0, r: 0.0, rot: 0.0 };
        let layer = if m.back { b.layers.len() - 1 } else { 0 };
        for pad in b.abs_pads() {
            if pad.kind != PadKind::Smd || pad.layers & (1 << layer) != 0 {
                assert!(!silk::overlap(&room, &pad.shape), "{} on a pad of {}", m.kind, b.parts[pad.part].refdes);
            }
        }
    }
    // The parts' names stand clear of the marks, when they are placed after them.
    let plan = silk::plan(&b, &silk::SilkParams::default());
    for (part, d) in b.parts.iter().zip(&plan.decals) {
        if let Some(d) = d {
            assert!(b.marks.iter().filter(|m| m.back == part.back).all(|m| d.at.x < m.area.lo.x || d.at.x > m.area.hi.x || d.at.y < m.area.lo.y || d.at.y > m.area.hi.y), "{} named on a mark", part.refdes);
        }
    }

    let text = kicad::to_string(&b, &doc, &Default::default());
    let (b2, doc2, again) = marks::stamp(&b, &doc, &MarkParams { name: "demo".into(), rev: "r1-x".into(), ..Default::default() }).unwrap();
    assert!(again.drawn.iter().all(|d| d.4), "a mark moved: {:?}", again.drawn);
    assert_eq!(kicad::to_string(&b2, &doc2, &Default::default()), text, "marking again changed the file");
}

/// A new revision, and another kind of code: what the marks say changes, where they stand does not.
#[test]
fn a_new_revision_changes_what_is_said_not_where() {
    let (b, doc) = board();
    let (b, doc, _) = marks::stamp(&b, &doc, &params("r1-x")).unwrap();
    let (name_at, code_at, label) = (mark(&b, "name").area.center(), mark(&b, "code").area.center(), mark(&b, "label").area);
    let next = MarkParams { name: "demo".into(), rev: "r2".into(), code: Some(Kind::DataMatrix), ..Default::default() };
    let (b, _, _) = marks::stamp(&b, &doc, &next).unwrap();
    assert_eq!(mark(&b, "name").texts[0].text, "demo r2");
    assert_eq!(mark(&b, "code").spec, ["dm", "0.5", "DEMO/R2"]);
    assert!(mark(&b, "name").area.center().dist(name_at) < 0.6 && mark(&b, "code").area.center().dist(code_at) < 1e-6);
    assert!(mark(&b, "label").area.lo.dist(label.lo) < 1e-6 && mark(&b, "label").area.hi.dist(label.hi) < 1e-6);
    assert_eq!(b.marks.iter().filter(|m| !m.kind.starts_with("tag")).count(), 3);
    // Taking marks away again.
    let (b, _, _) = marks::stamp(&b, &doc, &MarkParams { name: "demo".into(), rev: "r2".into(), no_code: true, no_label: true, ..Default::default() }).unwrap();
    assert_eq!(b.marks.iter().map(|m| m.kind.as_str()).filter(|k| !k.starts_with("tag")).collect::<Vec<_>>(), ["name"]);
}

/// The patch of ink drawn for a code is that code: every square light where there is ink and
/// dark where there is none, on the front as it is, on the back mirrored.
#[test]
fn the_ink_drawn_is_the_code() {
    for (kind, back) in [(Kind::Qr, false), (Kind::DataMatrix, false), (Kind::Qr, true)] {
        let (b, doc) = board();
        let p = MarkParams { name: "demo".into(), rev: "r7".into(), code: Some(kind), back: Some(back), ..Default::default() };
        let (b, _, rep) = marks::stamp(&b, &doc, &p).unwrap();
        assert!(rep.no_room.is_empty(), "{:?}", rep.no_room);
        let m = mark(&b, "code");
        assert_eq!(m.back, back);
        let code = code2d::encode(kind, "DEMO/R7").unwrap();
        let side = code.size + 2 * code.quiet;
        assert!((m.area.w() - side as f64 * 0.5).abs() < 1e-6 && (m.area.h() - side as f64 * 0.5).abs() < 1e-6);
        for y in 0..code.size {
            for x in 0..code.size {
                let col = if back { side - 1 - (x + code.quiet) } else { x + code.quiet };
                let at = Pt::new(m.area.lo.x + (col as f64 + 0.5) * 0.5, m.area.lo.y + ((y + code.quiet) as f64 + 0.5) * 0.5);
                let ink = m.ink.iter().any(|a| pcbcraft::geom::point_in_poly(at, &a.pts));
                assert_eq!(ink, !code.at(x, y), "square {x},{y} of the {kind:?} on the {}", if back { "back" } else { "front" });
            }
        }
    }
}

/// A logo read from a drawing: strokes, a filled shape, and a shape with a hole cut into pieces.
#[test]
fn a_logo_from_a_drawing() {
    let file = std::env::temp_dir().join(format!("pcbcraft-logo-{}.svg", std::process::id()));
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50">
      <g transform="translate(10 0)" fill="none" stroke="black" stroke-width="2"><path d="M0 10 L40 10 l0 30"/></g>
      <rect x="60" y="10" width="20" height="30"/>
      <path d="M0 0H50V50H0Z M10 10V40H40V10Z"/>
      <text x="0" y="0">words</text></svg>"#;
    std::fs::write(&file, svg).unwrap();
    let logo = pcbcraft::svgin::logo(&file, 20.0).unwrap();
    let _ = std::fs::remove_file(&file);
    assert!((logo.w - 20.0).abs() < 1e-9 && (logo.h - 12.5).abs() < 1e-9, "{} x {}", logo.w, logo.h);
    assert_eq!(logo.lines.len(), 2);
    assert!((logo.lines[0].2 - 0.5).abs() < 1e-9, "stroke {}", logo.lines[0].2);
    // The rectangle whole, the frame as pieces whose area is the frame's: 50·50 − 30·30 drawing units.
    let area = |p: &Vec<Pt>| (0..p.len()).map(|i| p[i].cross(p[(i + 1) % p.len()])).sum::<f64>().abs() / 2.0;
    let k = 20.0 / 80.0;
    let total: f64 = logo.areas.iter().map(area).sum();
    assert!((total - (20.0 * 30.0 + 2500.0 - 900.0) * k * k).abs() < 1e-6, "ink area {total}");
    assert!(logo.notes.iter().any(|n| n.contains("letters")));

    let (b, doc) = board();
    let (b, _, rep) = marks::stamp(&b, &doc, &MarkParams { name: "demo".into(), rev: "r1".into(), logo: Some(logo), ..Default::default() }).unwrap();
    assert!(rep.no_room.is_empty(), "{:?}", rep.no_room);
    let m = mark(&b, "logo");
    assert!((m.area.w() - 20.0).abs() < 0.3 && m.lines.len() == 2 && !m.ink.is_empty());
}

/// Releases are tags in the project's repository; a board changed after its release says so.
#[cfg(unix)]
#[test]
fn a_released_board_that_changes_moves_on() {
    use pcbcraft::project::Project;
    std::env::set_var("PCBCRAFT_HOME", std::env::temp_dir());
    let dir = std::env::temp_dir().join(format!("pcbcraft-marks-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("releases/r1")).unwrap();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(args).status().unwrap().success());
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "test"]);
    git(&["config", "user.email", "test@example.org"]);
    let file = dir.join("demo.kicad_pcb");
    let project = Project::of(&file);

    let (b, mut doc) = board();
    assert_eq!((project.next_rev(), project.working_rev(""), project.working_rev("r5")), ("r1".to_string(), "r1-x".to_string(), "r5".to_string()));
    doc.set_identity("demo", "r1", "2026-01-01").unwrap();
    let (b, doc, _) = marks::stamp(&b, &doc, &MarkParams { name: "demo".into(), rev: "r1".into(), ..Default::default() }).unwrap();
    kicad::save(&b, &doc, &file, &Default::default()).unwrap();
    std::fs::write(dir.join("releases/r1/demo-r1-bom.csv"), "what was ordered\n").unwrap();
    assert!(project.release("3", "", &dir.join("releases/r1")).is_err());
    project.release("r1", "first", &dir.join("releases/r1")).unwrap();
    assert!(project.release("r1", "", &dir.join("releases/r1")).is_err(), "a revision is released once");
    assert_eq!(project.revs(), [1]);
    assert!(project.is_release("r1"));
    assert_eq!((project.next_rev(), project.working_rev("r1")), ("r2".to_string(), "r2-x".to_string()));

    // The released board as it is stays r1; with a part moved it is a trial of r2, in print too.
    let (mut b, doc) = kicad::load(&file).unwrap();
    assert_eq!(pcbcraft::release::standing(&b, &file), ("r1".to_string(), true));
    assert!(pcbcraft::release::moved_on(&b, &doc, &file).unwrap().is_none());
    b.parts[0].pos.x += 1.0;
    let (nb, nd, rev) = pcbcraft::release::moved_on(&b, &doc, &file).unwrap().expect("a changed board moves on");
    assert_eq!(rev, "r2-x");
    assert_eq!((nb.rev.as_str(), mark(&nb, "name").texts[0].text.as_str(), mark(&nb, "code").spec[2].as_str()), ("r2-x", "demo r2-x", "DEMO/R2-X"));
    kicad::save(&nb, &nd, &file, &Default::default()).unwrap();
    let (b, doc) = kicad::load(&file).unwrap();
    assert_eq!(pcbcraft::release::standing(&b, &file), ("r2-x".to_string(), false));
    assert!(pcbcraft::release::moved_on(&b, &doc, &file).unwrap().is_none(), "a trial stays the trial it is");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Corner tags: a Data Matrix F1 … F4 (B1 … B4 on the back) in the clear spot nearest each corner,
/// each in the quarter of the board its corner is in, saying what its name says; marking again
/// leaves them where they stand, and --tags none takes them away.
#[test]
fn corner_tags_find_the_corners() {
    let (b, doc) = board();
    let (b, doc, rep) = marks::stamp(&b, &doc, &params("r1-x")).unwrap();
    assert!(rep.tags_short.is_empty(), "{:?}", rep.tags_short);
    let bb = b.bbox();
    let c = bb.center();
    for (kind, says, back, k) in marks::TAGS {
        let m = mark(&b, kind);
        assert_eq!(m.back, back, "{kind}");
        assert_eq!(m.spec, ["0.3"], "{kind}");
        let at = m.area.center();
        let quarter = [(at.x < c.x, at.y < c.y), (at.x > c.x, at.y < c.y), (at.x > c.x, at.y > c.y), (at.x < c.x, at.y > c.y)][k];
        assert!(quarter.0 && quarter.1, "{kind} at {at:?}, not by its corner");
        // The ink is the code: the dark squares are the gaps in it.
        let code = code2d::datamatrix(says).unwrap();
        assert!((m.area.w() - (code.size + 2 * code.quiet) as f64 * 0.3).abs() < 0.05, "{kind} {} mm", m.area.w());
    }
    assert_eq!(marks::status(&b).tags, ["F1", "F2", "F3", "F4", "B1", "B2", "B3", "B4"]);
    let (b2, _, rep) = marks::stamp(&b, &doc, &params("r2-x")).unwrap();
    assert!(rep.drawn.iter().filter(|d| d.0.starts_with("tag")).all(|d| d.4), "a tag moved");
    assert_eq!(mark(&b2, "tagF3").area.center(), mark(&b, "tagF3").area.center());
    let (b3, _, _) = marks::stamp(&b, &doc, &MarkParams { tags: Some([false, false]), ..params("r1-x") }).unwrap();
    assert!(marks::status(&b3).tags.is_empty());
    let _ = Pt::default();
}

/// Only the corners asked for get a tag, and each keeps the number of its corner; a word that is
/// no corner is refused.
#[test]
fn corner_tags_in_the_corners_asked_for() {
    let (b, doc) = board();
    let three = marks::parse_corners("tl, tr,bl").unwrap();
    assert_eq!(three, [true, true, false, true]);
    assert_eq!(marks::parse_corners("1,3").unwrap(), [true, false, true, false]);
    assert!(marks::parse_corners("middle").is_err() && marks::parse_corners("").is_err());
    let (b, doc, rep) = marks::stamp(&b, &doc, &MarkParams { tag_corners: Some(three), ..params("r1-x") }).unwrap();
    assert!(rep.tags_short.is_empty(), "{:?}", rep.tags_short);
    assert_eq!(marks::status(&b).tags, ["F1", "F2", "F4", "B1", "B2", "B4"]);
    let (bb, c) = (b.bbox(), b.bbox().center());
    let f4 = mark(&b, "tagF4").area.center();
    assert!(f4.x < c.x && f4.y > c.y && bb.contains(f4), "F4 is the bottom left corner's: {f4:?}");
    // Asked for one corner more, the three stay where they stand.
    let (b2, _, _) = marks::stamp(&b, &doc, &params("r1-x")).unwrap();
    assert_eq!(marks::status(&b2).tags.len(), 8);
    assert_eq!(mark(&b2, "tagF4").area.center(), f4);
}

/// Marks and the marks of the assembly machine know of each other, and a logo drawn on the
/// board as a filled shape is print like any other: no mark is drawn over them.
#[test]
fn marks_keep_clear_of_fiducials_and_of_filled_print() {
    use pcbcraft::fiducial;
    let (b, mut doc) = board();
    let bb = b.bbox();
    // A filled shape in the top left corner of the front, where F1 would go.
    let logo = pcbcraft::geom::Aabb { lo: Pt::new(bb.lo.x + 0.8, bb.lo.y + 0.8), hi: Pt::new(bb.lo.x + 5.8, bb.lo.y + 4.8) };
    let poly = format!(
        r#"(gr_poly (pts (xy {} {}) (xy {} {}) (xy {} {}) (xy {} {})) (stroke (width 0) (type solid)) (fill yes) (layer "F.SilkS") (uuid "11111111-2222-3333-4444-555555555555"))"#,
        logo.lo.x, logo.lo.y, logo.hi.x, logo.lo.y, logo.hi.x, logo.hi.y, logo.lo.x, logo.hi.y
    );
    let text = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
    let at = text.rfind(')').unwrap();
    let (b, d) = kicad::parse(&format!("{}{poly}\n)", &text[..at])).unwrap();
    doc = d;
    assert_eq!(b.ink.len(), 1, "the filled shape is read as ink");
    // The machine's marks first, then the board's own.
    let rep = fiducial::add(&b, &mut doc, &fiducial::Params::default());
    assert!(!rep.added.is_empty());
    let (b, doc) = kicad::parse(&kicad::to_string(&b, &doc, &kicad::SaveOptions::default())).unwrap();
    let fids = fiducial::fids(&b, &doc);
    assert!(fids.len() >= 3);
    let (b, doc, _) = marks::stamp(&b, &doc, &params("r1-x")).unwrap();
    assert!(marks::status(&b).tags.len() >= 6, "{:?}", marks::status(&b).tags);
    for m in &b.marks {
        for f in fids.iter().filter(|f| f.back == m.back) {
            let near = Pt::new(f.at.x.clamp(m.area.lo.x, m.area.hi.x), f.at.y.clamp(m.area.lo.y, m.area.hi.y));
            assert!(near.dist(f.at) >= f.dia - 1e-6, "{} stands {:.2} mm from {} ({} mm wide)", m.kind, near.dist(f.at), f.refdes, f.dia);
        }
        if !m.back {
            assert!(m.area.overlap(&logo) <= 1e-9, "{} is drawn over the filled shape", m.kind);
        }
    }
    // And the other way round: marks for the machine added after the board's own keep off them.
    let mut doc2 = doc.clone();
    fiducial::remove(&mut b.clone(), &mut doc2);
    let (bare, mut doc2) = kicad::parse(&kicad::to_string(&b, &doc2, &kicad::SaveOptions::default())).unwrap();
    assert!(fiducial::fids(&bare, &doc2).is_empty());
    fiducial::add(&bare, &mut doc2, &fiducial::Params::default());
    let (again, doc2) = kicad::parse(&kicad::to_string(&bare, &doc2, &kicad::SaveOptions::default())).unwrap();
    for f in fiducial::fids(&again, &doc2) {
        for m in again.marks.iter().filter(|m| m.back == f.back) {
            assert!(!m.area.contains(f.at), "{} was put on the board's {}", f.refdes, m.kind);
        }
    }
}
