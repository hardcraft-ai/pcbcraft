// SPDX-License-Identifier: Apache-2.0
//! What a board asks of a box, and a drawn box held against the board.

use pcbcraft::enclosure::{self as enc, Facts, Mesh};
use pcbcraft::kicad;
use pcbcraft::synth::{self, SynthParams};
use std::path::Path;

fn facts() -> Facts {
    let (b, doc) = kicad::parse(&synth::board(&SynthParams { parts: 30, seed: 2, layers: 2, placed: true, ..Default::default() })).unwrap();
    enc::facts(&b, enc::board_thickness(&doc), Path::new("."))
}

/// A block along the axes, its twelve triangles facing outwards.
fn block(lo: [f64; 3], hi: [f64; 3]) -> Vec<[[f64; 3]; 3]> {
    let p = |k: usize| [0, 1, 2].map(|i| if k >> i & 1 == 0 { lo[i] } else { hi[i] });
    let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    quads.iter().flat_map(|q| [[p(q[0]), p(q[1]), p(q[2])], [p(q[0]), p(q[2]), p(q[3])]]).collect()
}

fn mesh(name: &str, blocks: &[([f64; 3], [f64; 3])]) -> Mesh {
    Mesh { name: name.into(), tris: blocks.iter().flat_map(|(lo, hi)| block(*lo, *hi)).collect() }
}

/// The frame: the board's near left corner at its bottom face is the origin, y is turned over
/// from KiCad's, and the parts of the front stand on the top face.
#[test]
fn the_board_in_the_box_frame() {
    let (b, _) = kicad::parse(&synth::board(&SynthParams { parts: 30, seed: 2, layers: 2, placed: true, ..Default::default() })).unwrap();
    let f = facts();
    assert!(f.closed && f.corner_radius == Some(0.0), "a made-up board is a plain rectangle");
    assert!((f.thickness - 1.6).abs() < 1e-9);
    let bb = b.bbox();
    assert!((f.size.0 - bb.w()).abs() < 1e-9 && (f.size.1 - bb.h()).abs() < 1e-9);
    assert_eq!(f.parts.len(), b.parts.len());
    for (p, part) in f.parts.iter().zip(&b.parts) {
        let c = p.center();
        let k = part.to_abs(part.body.center());
        assert!((c.x - (k.x - bb.lo.x)).abs() < 1e-6, "{}: x runs as in KiCad", p.refdes);
        assert!((c.y - (bb.hi.y - k.y)).abs() < 1e-6, "{}: y is turned over", p.refdes);
        assert!(c.x > 0.0 && c.x < f.size.0 && c.y > 0.0 && c.y < f.size.1);
        assert!(p.z.0 >= f.thickness - 1e-9, "{} stands on the top face", p.refdes);
        assert_eq!(p.from, enc::HeightFrom::Guess, "no models on a made-up board");
    }
    let headers: Vec<_> = f.parts.iter().filter(|p| p.kind == "connector").collect();
    assert!(!headers.is_empty() && headers.iter().all(|p| f.notable(p)));
    // The outline runs counter-clockwise: seen from above in a frame with z up.
    let o = &f.outline;
    let area: f64 = (0..o.len()).map(|i| o[i].cross(o[(i + 1) % o.len()])).sum();
    assert!(area > 0.0);
}

#[test]
fn a_solid_is_closed_and_in_one_piece() {
    let one = mesh("one", &[([0.0, 0.0, 0.0], [10.0, 20.0, 5.0])]).solidity();
    assert_eq!((one.open_edges, one.shells.len()), (0, 1));
    assert!((one.volume() - 1000.0).abs() < 1e-6 && one.size() == [10.0, 20.0, 5.0]);

    let two = mesh("two", &[([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]), ([5.0, 0.0, 0.0], [6.0, 1.0, 1.0])]).solidity();
    assert_eq!((two.open_edges, two.shells.len()), (0, 2), "two blocks apart are two pieces");

    let mut torn = mesh("torn", &[([0.0, 0.0, 0.0], [1.0, 1.0, 1.0])]);
    torn.tris.pop();
    assert_eq!(torn.solidity().open_edges, 3, "a triangle missing leaves three edges open");

    let mut inside_out = mesh("inside out", &[([0.0, 0.0, 0.0], [1.0, 1.0, 1.0])]);
    for t in &mut inside_out.tris {
        t.swap(1, 2);
    }
    assert!(inside_out.solidity().volume() < 0.0);

    let wall = mesh("wall", &[([0.0, 0.0, 0.0], [40.0, 1.5, 30.0])]);
    assert!((wall.thinnest().unwrap().0 - 1.5).abs() < 1e-3, "{:?}", wall.thinnest());
}

/// A box that keeps clear of the board passes; one with material where a part stands does not,
/// and how sure that is depends on whether the part's outline is known.
#[test]
fn the_board_and_its_parts_must_go_in() {
    let mut f = facts();
    let (w, h, t) = (f.size.0, f.size.1, f.thickness);
    let floor = ([-3.0, -3.0, -5.0], [w + 3.0, h + 3.0, -3.0]);
    let clear = enc::check(&f, &[mesh("floor", &[floor])]);
    assert!(clear.clashes.is_empty(), "{:?}", clear.clashes);
    assert!((clear.under.as_ref().unwrap().0 - 3.0).abs() < 1e-6, "3 mm under the board: {:?}", clear.under);
    assert!(clear.over.is_none() && clear.beside.is_none(), "nothing over or beside");

    // A post that comes up through the board.
    let post = ([w / 2.0 - 1.0, h / 2.0 - 1.0, -3.0], [w / 2.0 + 1.0, h / 2.0 + 1.0, t + 0.5]);
    let c = enc::check(&f, &[mesh("post", &[post])]);
    assert!(c.clashes.iter().any(|k| k.what == "board" && k.certain), "{:?}", c.clashes);

    // A block where a part stands: inside its courtyard for a part without a model, a clash
    // for one whose outline is its model's.
    let i = f.parts.iter().position(|p| p.kind == "connector").unwrap();
    let (c0, z) = (f.parts[i].center(), f.parts[i].z);
    let lump = ([c0.x - 0.5, c0.y - 0.5, z.0 + 0.5], [c0.x + 0.5, c0.y + 0.5, z.1 + 5.0]);
    let name = f.parts[i].refdes.clone();
    let c = enc::check(&f, &[mesh("lump", &[lump])]);
    assert!(c.clashes.iter().any(|k| k.what == name && !k.certain), "{:?}", c.clashes);
    f.parts[i].exact = true;
    let c = enc::check(&f, &[mesh("lump", &[lump])]);
    assert!(c.clashes.iter().any(|k| k.what == name && k.certain), "{:?}", c.clashes);
    // The same block lifted clear of the part is over it and nothing more.
    let lifted = ([c0.x - 0.5, c0.y - 0.5, z.1 + 2.0], [c0.x + 0.5, c0.y + 0.5, z.1 + 5.0]);
    let c = enc::check(&f, &[mesh("lifted", &[lifted])]);
    assert!(c.clashes.is_empty(), "{:?}", c.clashes);
    assert!((c.over.as_ref().unwrap().0 - 2.0).abs() < 1e-6 && c.over.as_ref().unwrap().1 == name, "{:?}", c.over);
}

/// A connector at the edge is reached when nothing stands before its face, and is behind a wall
/// when one does: how thick the wall is and how far off.
#[test]
fn ways_out_of_the_box() {
    let f = facts();
    let p = f.parts.iter().find(|p| p.kind == "connector" && p.reach > -enc::NEAR).expect("a header at the edge");
    assert_eq!(p.faces(), "left");
    let open = enc::check(&f, &[mesh("far", &[([0.0, 0.0, 50.0], [1.0, 1.0, 51.0])])]);
    assert!(open.ways.iter().find(|w| w.refdes == p.refdes).unwrap().wall.is_none());
    let wall = ([-2.5, -3.0, -3.0], [-0.5, f.size.1 + 3.0, 20.0]);
    let shut = enc::check(&f, &[mesh("wall", &[wall])]);
    let way = shut.ways.iter().find(|w| w.refdes == p.refdes).unwrap();
    assert_eq!(way.towards, "left");
    let (begins, thick) = way.wall.unwrap();
    assert!((thick - 2.0).abs() < 1e-6 && (begins - (0.5 - p.reach)).abs() < 1e-6, "{begins} {thick}, reach {}", p.reach);
    assert!((shut.beside.unwrap() - 0.5).abs() < 1e-6);
}

#[test]
fn stl_files_text_and_binary() {
    let dir = std::env::temp_dir().join(format!("pcbcraft-enclosure-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tris = block([0.0, 0.0, 0.0], [2.0, 3.0, 4.0]);
    let mut text = String::from("solid block\n");
    let mut bin = vec![0u8; 80];
    bin.extend((tris.len() as u32).to_le_bytes());
    for t in &tris {
        text.push_str(" facet normal 0 0 0\n  outer loop\n");
        bin.extend([0u8; 12]);
        for v in t {
            text.push_str(&format!("   vertex {} {} {}\n", v[0], v[1], v[2]));
            for c in v {
                bin.extend((*c as f32).to_le_bytes());
            }
        }
        text.push_str("  endloop\n endfacet\n");
        bin.extend([0u8; 2]);
    }
    text.push_str("endsolid block\n");
    std::fs::write(dir.join("text.stl"), text).unwrap();
    std::fs::write(dir.join("binary.stl"), bin).unwrap();
    for name in ["text.stl", "binary.stl"] {
        let s = enc::read_stl(&dir.join(name)).unwrap().solidity();
        assert_eq!((s.triangles, s.open_edges, s.shells.len()), (12, 0, 1), "{name}");
        assert!((s.volume() - 24.0).abs() < 1e-6, "{name}");
    }
    std::fs::write(dir.join("not.stl"), "hello").unwrap();
    assert!(enc::read_stl(&dir.join("not.stl")).is_err());
    std::fs::remove_dir_all(&dir).ok();
}

/// What a way of printing takes: walls by the size of the part.
#[test]
fn ways_of_printing() {
    let all = enc::processes();
    let mjf = all.iter().find(|p| p.name == "jlc3dp-mjf").unwrap();
    assert_eq!((mjf.wall(8.0), mjf.wall(64.0), mjf.wall(500.0)), (1.2, 2.0, 2.0));
    let part = mesh("part", &[([0.0, 0.0, 0.0], [64.0, 47.0, 8.0])]).solidity();
    assert!(enc::against(mjf, &part, Some(2.5)).is_empty());
    assert_eq!(enc::against(mjf, &part, Some(1.3)).len(), 1);
    let huge = mesh("huge", &[([0.0, 0.0, 0.0], [400.0, 47.0, 8.0])]).solidity();
    assert!(enc::against(mjf, &huge, None).iter().any(|w| w.contains("larger")));
    assert!(all.iter().any(|p| p.name == "fdm") && all.iter().all(|p| !p.walls.is_empty() && p.fit > 0.0));
}
