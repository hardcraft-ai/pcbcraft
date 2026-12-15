// SPDX-License-Identifier: Apache-2.0
//! Names on the silkscreen: beside the part, further off with a line, or in a table.

use pcbcraft::board::{Board, PadKind};
use pcbcraft::geom::{Pt, RBox};
use pcbcraft::silk::{self, SilkParams};
use pcbcraft::synth::{self, SynthParams};
use pcbcraft::kicad;

fn board() -> (Board, kicad::Doc) {
    kicad::parse(&synth::board(&SynthParams { parts: 30, seed: 2, layers: 2, placed: true, ..Default::default() })).unwrap()
}

/// Every pad of the front side, grown by the gap ink keeps from it.
fn pads(board: &Board, gap: f64) -> Vec<RBox> {
    board.abs_pads().into_iter().filter(|p| p.kind != PadKind::Smd || p.layers & 1 != 0).map(|p| RBox { hx: p.shape.hx + gap, hy: p.shape.hy + gap, ..p.shape }).collect()
}

/// On a board with room every part gets its name beside it, clear of pads and of other names,
/// and a second run changes nothing.
#[test]
fn names_stand_beside_their_parts() {
    let (b, mut doc) = board();
    let p = SilkParams::default();
    let plan = silk::plan(&b, &p);
    assert_eq!(plan.beside, 30, "{} with a line, {} in tables, without: {:?}", plan.led, plan.tabled, plan.omitted);
    assert!(plan.decals.iter().flatten().all(|d| d.height == p.height || d.height == p.min_height), "two sizes and no more");
    silk::apply(&b, &mut doc, &plan).unwrap();
    let text = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());

    let (b, mut doc) = kicad::parse(&text).unwrap();
    let r = silk::report(&b, p.min_height);
    assert_eq!((r.shown, r.clean), (30, 30), "on pads {:?}, on text {:?}, off board {:?}", r.on_pads, r.on_text, r.off_board);
    // The names read in the file stand where the plan put them.
    for (part, d) in b.parts.iter().zip(&plan.decals) {
        let t = part.texts.iter().find(|t| t.reference).expect("a reference text");
        let at = t.bounds(part.pos, part.rot).c;
        assert!(at.dist(d.as_ref().unwrap().at) < 1e-3, "{} at {at:?}", part.refdes);
    }
    let again = silk::plan(&b, &p);
    silk::apply(&b, &mut doc, &again).unwrap();
    assert_eq!(kicad::to_string(&b, &doc, &kicad::SaveOptions::default()), text, "a second run moves nothing");
}

/// Texts too large to stand beside the parts: crowds get tables, with a cell for every part
/// they name, laid out as the parts stand and clear of every pad.
#[test]
fn a_crowd_gets_a_table() {
    let (b, mut doc) = board();
    let p = SilkParams { height: 2.0, min_height: 2.0, leader: 0.0, ..SilkParams::default() };
    let plan = silk::plan(&b, &p);
    assert!(!plan.tables.is_empty(), "{} beside, without: {:?}", plan.beside, plan.omitted);
    assert_eq!(plan.beside + plan.led + plan.tabled + plan.omitted.len(), 30);
    assert_eq!(plan.led, 0, "no lines were asked for");
    let pads = pads(&b, p.pad_gap);
    for t in &plan.tables {
        assert_eq!(t.cells.len(), t.parts.len());
        let frame = RBox { c: Pt::new((t.lo.x + t.hi.x) / 2.0, (t.lo.y + t.hi.y) / 2.0), hx: (t.hi.x - t.lo.x) / 2.0, hy: (t.hi.y - t.lo.y) / 2.0, r: 0.0, rot: 0.0 };
        assert!(pads.iter().all(|pad| !silk::overlap(&frame, pad)), "a table on a pad");
        for (name, at, _) in &t.cells {
            assert!(at.x > t.lo.x && at.x < t.hi.x && at.y > t.lo.y && at.y < t.hi.y, "{name} outside its table");
            // Left of it in the table what is left of it on the board, and above what is above.
            let i = b.parts.iter().position(|q| &q.refdes == name).unwrap();
            assert!(t.parts.contains(&i));
            assert!(plan.decals[i].is_none(), "{name} named twice");
        }
        for w in t.cells.windows(2) {
            let (i, j) = (b.parts.iter().position(|q| q.refdes == w[0].0).unwrap(), b.parts.iter().position(|q| q.refdes == w[1].0).unwrap());
            let (pi, pj) = (b.parts[i].to_abs(b.parts[i].body.center()), b.parts[j].to_abs(b.parts[j].body.center()));
            if (w[0].1.y - w[1].1.y).abs() < 1e-6 && (pi.y - pj.y).abs() < 0.5 {
                assert!((w[0].1.x < w[1].1.x) == (pi.x < pj.x), "{} and {} swapped", w[0].0, w[1].0);
            }
        }
    }
    // Written and read back: the table is drawn on the board, the named parts' own texts hidden,
    // and a second run takes the old table away before it draws the new one.
    silk::apply(&b, &mut doc, &plan).unwrap();
    let text = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
    let (b2, mut doc2) = kicad::parse(&text).unwrap();
    assert_eq!(b2.texts.iter().filter(|t| t.placed).count(), plan.tabled);
    assert!(b2.silk.iter().filter(|l| l.placed).count() >= 4 * plan.tables.len());
    for t in &plan.tables {
        for &i in &t.parts {
            assert!(b2.parts[i].texts.iter().filter(|t| t.reference).all(|t| t.hidden), "{} shows beside a table", b2.parts[i].refdes);
        }
    }
    silk::apply(&b2, &mut doc2, &silk::plan(&b2, &p)).unwrap();
    assert_eq!(kicad::to_string(&b2, &doc2, &kicad::SaveOptions::default()), text);
}

/// A name that finds no room beside its part stands off with a line that ends at the part and
/// crosses no pad; where the vias are open in the mask no ink goes over them.
#[test]
fn lines_and_open_vias() {
    let (mut b, _) = board();
    let p = SilkParams { height: 2.0, min_height: 2.0, leader: 8.0, matrix: false, ..SilkParams::default() };
    let plan = silk::plan(&b, &p);
    assert!(plan.led > 0, "{} beside, without: {:?}", plan.beside, plan.omitted);
    assert!(plan.tables.is_empty());
    let pads = pads(&b, 0.0);
    for &(i, from, to, _) in &plan.leaders {
        let line = RBox { c: Pt::new((from.x + to.x) / 2.0, (from.y + to.y) / 2.0), hx: from.dist(to) / 2.0, hy: 0.06, r: 0.0, rot: -(to.y - from.y).atan2(to.x - from.x).to_degrees() };
        assert!(pads.iter().all(|pad| !silk::overlap(&line, pad)), "the line of {} crosses a pad", b.parts[i].refdes);
        let body = b.parts[i].abs_body();
        let near = Pt::new(to.x.clamp(body.lo.x, body.hi.x), to.y.clamp(body.lo.y, body.hi.y));
        assert!(to.dist(near) < 1.5, "the line of {} ends {:.2} mm from it", b.parts[i].refdes, to.dist(near));
    }

    // A via under every name of the first plan: covered, the names stay; open, they move off.
    let first = silk::plan(&b, &SilkParams::default());
    for d in first.decals.iter().flatten() {
        b.vias.push(pcbcraft::board::Via { pos: d.at, dia: 0.6, drill: 0.3, net: 0, span: None, locked: false });
    }
    let covered = silk::plan(&b, &SilkParams::default());
    assert!(first.decals.iter().flatten().zip(covered.decals.iter().flatten()).all(|(x, y)| x.at.dist(y.at) < 1e-9));
    b.open_vias = [true, true];
    let open = silk::plan(&b, &SilkParams::default());
    for d in open.decals.iter().flatten() {
        assert!(b.vias.iter().all(|v| v.pos.dist(d.at) > 0.3), "a name on an open via");
    }
}

/// Whether the vias are covered by solder mask is the board's to say, and can be changed.
#[test]
fn vias_covered_or_open() {
    let text = pcbcraft::synth::board(&pcbcraft::synth::SynthParams { parts: 8, seed: 1, layers: 2, placed: true, ..Default::default() });
    let (board, mut doc) = pcbcraft::kicad::parse(&text).unwrap();
    doc.set_vias_covered(false).unwrap();
    let open = pcbcraft::kicad::to_string(&board, &doc, &pcbcraft::kicad::SaveOptions::default());
    let (board, mut doc) = pcbcraft::kicad::parse(&open).unwrap();
    assert_eq!(board.open_vias, [true, true]);
    doc.set_vias_covered(true).unwrap();
    let covered = pcbcraft::kicad::to_string(&board, &doc, &pcbcraft::kicad::SaveOptions::default());
    assert_eq!(pcbcraft::kicad::parse(&covered).unwrap().0.open_vias, [false, false]);
    assert_eq!(covered.matches("(tenting").count(), 1);
}

/// Parts added after the silkscreen was drawn stand after its lines in the file (fiducials, at
/// the end). When the lines are drawn anew the old ones go and those parts move up in the file:
/// what is written for a part must still go into its own footprint. It went into whatever stood
/// where the part had been: `(locked yes)` of three locked fiducials into two lines and a
/// keep-out, and KiCad could not read the board.
#[test]
fn parts_added_after_the_lines_keep_their_own_footprints() {
    use pcbcraft::sexpr::Sx;
    let (b, mut doc) = board();
    // Tables: lines and texts of the board's own, in a group, at the end of the file.
    let p = SilkParams { height: 2.0, min_height: 2.0, leader: 0.0, ..SilkParams::default() };
    silk::apply(&b, &mut doc, &silk::plan(&b, &p)).unwrap();
    let text = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
    assert!(text.contains("gr_line"), "the tables are drawn");
    // Fiducials after them, each with its keep-out, locked where they stand.
    let (b, mut doc) = kicad::parse(&text).unwrap();
    let rep = pcbcraft::fiducial::add(&b, &mut doc, &pcbcraft::fiducial::Params::default());
    assert!(!rep.added.is_empty());
    let (mut b, doc) = kicad::parse(&kicad::to_string(&b, &doc, &kicad::SaveOptions::default())).unwrap();
    for part in b.parts.iter_mut().filter(|q| q.refdes.starts_with("FID")) {
        part.locked = true;
    }
    let (b, mut doc) = kicad::parse(&kicad::to_string(&b, &doc, &kicad::SaveOptions::default())).unwrap();
    assert!(b.parts.iter().filter(|q| q.locked).count() >= 3, "the fiducials are locked");
    // The names anew: the old lines go, new ones come at the end.
    silk::apply(&b, &mut doc, &silk::plan(&b, &p)).unwrap();
    let text = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
    let root = Sx::parse(&text).unwrap();
    for n in root.items() {
        if !matches!(n.head(), "footprint" | "module") {
            assert!(n.child("locked").is_none(), "a {} of the board says locked: {}", n.head(), n.write().chars().take(120).collect::<String>());
        }
    }
    let (after, _) = kicad::parse(&text).unwrap();
    assert_eq!(after.parts.len(), b.parts.len());
    for (x, y) in b.parts.iter().zip(&after.parts) {
        assert!(x.refdes == y.refdes && x.locked == y.locked && x.pos.dist(y.pos) < 1e-6, "{} became {}", x.refdes, y.refdes);
    }
}
