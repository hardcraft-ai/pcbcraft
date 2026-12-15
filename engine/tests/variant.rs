// SPDX-License-Identifier: Apache-2.0
// Design variants as KiCad 10 keeps them: added, parts changed in them, written to the board file
// and read back, and the board as fitted in one.

use pcbcraft::kicad;
use pcbcraft::sexpr::Sx;
use pcbcraft::synth::{self, SynthParams};
use pcbcraft::variant::{self, Change};

#[test]
fn a_variant_leaves_parts_out_and_changes_values() {
    let d = std::env::temp_dir().join(format!("pcbcraft-variant-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let file = d.join("koe.kicad_pcb");
    std::fs::write(&file, synth::board(&SynthParams { parts: 6, seed: 4, layers: 2, placed: true, ..Default::default() })).unwrap();
    let (mut b, mut doc) = kicad::load(&file).unwrap();
    let (r0, r1) = (b.parts[0].refdes.clone(), b.parts[1].refdes.clone());
    let value1 = b.parts[1].value.clone();

    assert!(variant::all(&b).is_empty());
    assert!(variant::find(&b, "Lite").is_err());
    assert_eq!(variant::add(&mut b, &mut doc, "Lite", None).unwrap(), "Lite");
    assert!(variant::add(&mut b, &mut doc, "lite", None).is_err(), "a name once, without case");
    assert!(variant::check_name("default").is_err() && variant::check_name("").is_err());
    variant::set(&mut b, &mut doc, "Lite", std::slice::from_ref(&r0), &Change { dnp: Some(true), ..Default::default() }).unwrap();
    variant::set(&mut b, &mut doc, "LITE", std::slice::from_ref(&r1), &Change { fields: vec![("Value".into(), "0R".into())], ..Default::default() }).unwrap();
    assert!(variant::set(&mut b, &mut doc, "Lite", &["NOPE9".into()], &Change { dnp: Some(true), ..Default::default() }).is_err());
    kicad::save(&b, &doc, &file, &Default::default()).unwrap();

    // Written as KiCad writes it, and read back the same.
    let text = std::fs::read_to_string(&file).unwrap();
    let root = Sx::parse(&text).unwrap();
    assert_eq!(variant::names_of(&root), ["Lite"]);
    let (b, mut doc) = kicad::load(&file).unwrap();
    assert_eq!(b.variants, ["Lite"]);
    let p0 = b.parts.iter().find(|p| p.refdes == r0).unwrap();
    assert_eq!((p0.variants[0].name.as_str(), p0.variants[0].dnp), ("Lite", Some(true)));
    assert!(!p0.has_attr("dnp"), "the part itself stays fitted");

    // As fitted in the variant: the one left out, the other with its new value; the default as is.
    let lite = variant::apply(&b, "lite").unwrap();
    assert!(!pcbcraft::fab::fitted(lite.parts.iter().find(|p| p.refdes == r0).unwrap()));
    assert_eq!(lite.parts.iter().find(|p| p.refdes == r1).unwrap().value, "0R");
    assert_eq!(variant::apply(&b, "").unwrap().parts.iter().find(|p| p.refdes == r1).unwrap().value, value1);
    let diff = variant::differences(&b, "Lite");
    assert_eq!(diff.len(), 2, "{diff:?}");

    // Written into a copy, the variant is the board KiCad's exports and PCBCraft's own read.
    variant::into_doc(&lite, &mut doc, "Lite");
    let copy = d.join("copy.kicad_pcb");
    kicad::save(&lite, &doc, &copy, &Default::default()).unwrap();
    let (c, _) = kicad::load(&copy).unwrap();
    assert!(c.parts.iter().find(|p| p.refdes == r0).unwrap().has_attr("dnp"));
    assert_eq!(c.parts.iter().find(|p| p.refdes == r1).unwrap().value, "0R");

    // Renamed and taken away: the list and every part.
    let (mut b, mut doc) = kicad::load(&file).unwrap();
    variant::rename(&mut b, &mut doc, "Lite", "Mittaus").unwrap();
    assert!(b.parts.iter().all(|p| p.variants.iter().all(|v| v.name != "Lite")));
    variant::remove(&mut b, &mut doc, "Mittaus").unwrap();
    kicad::save(&b, &doc, &file, &Default::default()).unwrap();
    assert!(!std::fs::read_to_string(&file).unwrap().contains("(variant"));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_schematic_s_variant_is_read_as_the_board_s() {
    // In a symbol's instance KiCad says in_bom and in_pos_files where the board says exclude_from_….
    let inst = Sx::parse("(path \"/x\" (reference \"R1\") (unit 1) (variant (name \"Lite\") (dnp yes) (in_bom no) (field (name \"Value\") (value \"0R\"))))").unwrap();
    let fp = Sx::parse("(footprint \"x\" (variant (name \"Lite\") (dnp yes) (exclude_from_bom yes) (field (name \"Value\") (value \"0R\"))))").unwrap();
    assert_eq!(variant::of_node(&inst), variant::of_node(&fp));
    assert_eq!(variant::of_node(&fp)[0].in_bom, Some(false));
}

/// A review of a variant shows the board as fitted in it, and says so.
#[test]
fn a_review_of_a_variant_is_of_the_board_as_fitted_in_it() {
    use pcbcraft::json::Json;
    use pcbcraft::review::{self, Options};
    let d = std::env::temp_dir().join(format!("pcbcraft-variant-review-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let file = d.join("koe.kicad_pcb");
    std::fs::write(&file, synth::board(&SynthParams { parts: 6, seed: 4, layers: 2, placed: true, ..Default::default() })).unwrap();
    let (mut b, mut doc) = kicad::load(&file).unwrap();
    let r0 = b.parts[0].refdes.clone();
    variant::add(&mut b, &mut doc, "Lite", None).unwrap();
    variant::set(&mut b, &mut doc, "Lite", &[r0], &Change { dnp: Some(true), ..Default::default() }).unwrap();
    kicad::save(&b, &doc, &file, &Default::default()).unwrap();
    let all = b.parts.iter().filter(|p| pcbcraft::fab::fitted(p)).count();

    let out = d.join("review");
    let page = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/dist");
    review::make(&file, &out, &Options { page: Some(page), no_models: true, variant: Some("lite".into()), ..Default::default() }).unwrap();
    let r = Json::parse(&std::fs::read_to_string(out.join("review.json")).unwrap()).unwrap();
    assert_eq!(r.get("variant").and_then(|v| v.as_str()), Some("Lite"));
    let parts = r.path(&["facts", "parts"]).and_then(|v| v.as_str()).unwrap().to_string();
    assert!(parts.contains(&format!("({} fitted)", all - 1)), "{parts}");
    assert!(review::make(&file, &out, &Options { page: None, variant: Some("Nope".into()), ..Default::default() }).is_err());
    let _ = std::fs::remove_dir_all(&d);
}

/// A two-pad part left out that was a net's only way to the rest of the board is told; a variant
/// that leaves nothing cut tells nothing.
#[test]
fn a_part_left_out_that_was_a_net_s_only_link_is_told() {
    let d = std::env::temp_dir().join(format!("pcbcraft-variant-cut-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let file = d.join("koe.kicad_pcb");
    std::fs::write(&file, synth::board(&SynthParams { parts: 12, seed: 7, layers: 2, placed: true, ..Default::default() })).unwrap();
    let (mut b, mut doc) = kicad::load(&file).unwrap();
    assert!(variant::cuts(&b).is_empty(), "every part fitted cuts nothing");
    // A part of two pads on two nets, and one of its nets.
    let (i, net) = b
        .parts
        .iter()
        .enumerate()
        .find_map(|(i, p)| {
            let mut n: Vec<usize> = p.pads.iter().map(|d| d.net).filter(|&n| n != 0).collect();
            n.dedup();
            (p.pads.len() == 2 && n.len() == 2).then(|| (i, n[0]))
        })
        .expect("a two-pad part");
    let p = b.parts[i].refdes.clone();
    let others: Vec<String> = b.parts.iter().filter(|q| q.refdes != p && q.pads.iter().any(|d| d.net == net)).map(|q| q.refdes.clone()).collect();
    assert!(!others.is_empty());
    // Everything else on the net but one left out too, then the part: the net reaches that one only.
    variant::add(&mut b, &mut doc, "Lite", None).unwrap();
    let mut out: Vec<String> = others[1..].to_vec();
    out.push(p.clone());
    variant::set(&mut b, &mut doc, "Lite", &out, &Change { dnp: Some(true), ..Default::default() }).unwrap();
    let cuts = variant::cuts(&b);
    let name = b.nets[net].clone();
    assert!(cuts.iter().any(|c| c.variant == "Lite" && c.part == p && c.net == name && c.left.as_deref() == Some(others[0].as_str())), "{cuts:?}");
    assert!(cuts.iter().all(|c| c.variant == "Lite"), "the default cuts nothing");

    // The default: the part itself left out, in the board file too.
    variant::set(&mut b, &mut doc, "default", std::slice::from_ref(&p), &Change { dnp: Some(true), ..Default::default() }).unwrap();
    assert!(variant::set(&mut b, &mut doc, "", std::slice::from_ref(&p), &Change { fields: vec![("Value".into(), "1k".into())], ..Default::default() }).is_err());
    kicad::save(&b, &doc, &file, &Default::default()).unwrap();
    let (b, _) = kicad::load(&file).unwrap();
    assert!(b.parts.iter().find(|q| q.refdes == p).unwrap().has_attr("dnp"));
    let _ = std::fs::remove_dir_all(&d);
}

/// Each build has an assembly drawing of its own, made by KiCad with the manufacturing files;
/// references in a title block are joined into runs.
#[test]
fn each_build_has_an_assembly_drawing() {
    assert_eq!(pcbcraft::assembly::ranges(&["R5".into(), "R3".into(), "C1".into(), "R4".into(), "R9".into(), "C2".into(), "U1A".into()]), vec!["C1, C2", "R3-R5", "R9", "U1A"]);
    if pcbcraft::kicad::run_cli(&["version"]).is_err() {
        eprintln!("no kicad-cli here: the drawing is not made");
        return;
    }
    let d = std::env::temp_dir().join(format!("pcbcraft-variant-asm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let file = d.join("koe.kicad_pcb");
    std::fs::write(&file, synth::board(&SynthParams { parts: 8, seed: 3, layers: 2, placed: true, ..Default::default() })).unwrap();
    let (mut b, mut doc) = kicad::load(&file).unwrap();
    let r = b.parts[0].refdes.clone();
    variant::add(&mut b, &mut doc, "Lite", None).unwrap();
    variant::set(&mut b, &mut doc, "Lite", std::slice::from_ref(&r), &Change { dnp: Some(true), ..Default::default() }).unwrap();
    kicad::save(&b, &doc, &file, &Default::default()).unwrap();
    let (_, _, made, _) = pcbcraft::release::fab_variant(&file, &d.join("fab"), "Lite").unwrap();
    let drawing = made.files.iter().find(|f| f.to_string_lossy().ends_with("-Lite-assembly-top.pdf"));
    assert!(drawing.is_some_and(|f| std::fs::read(f).unwrap().starts_with(b"%PDF")), "{:?} {:?}", made.files, made.warnings);
    assert!(!d.join("fab").read_dir().unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".kicad_pcb")), "the copy drawn from is taken away");
    let _ = std::fs::remove_dir_all(&d);
}

/// The fabrication drawing goes with the manufacturing files: its table of holes counts every
/// via and every hole of a part, and its notes say what the board is.
#[test]
fn the_fabrication_drawing_tells_the_holes_and_the_board() {
    let d = std::env::temp_dir().join(format!("pcbcraft-fabdwg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let file = d.join("koe.kicad_pcb");
    std::fs::write(&file, synth::board(&SynthParams { parts: 8, seed: 5, layers: 2, placed: true, ..Default::default() })).unwrap();
    let (b, doc) = kicad::load(&file).unwrap();
    let holes: usize = pcbcraft::fabdrawing::hole_table(&b).iter().map(|r| r.2).sum();
    let thru = b.parts.iter().flat_map(|p| p.pads.iter()).filter(|p| p.kind != pcbcraft::board::PadKind::Smd && p.drill > 0.0).count();
    assert_eq!(holes, b.vias.iter().filter(|v| v.drill > 0.0).count() + thru);
    let notes = pcbcraft::fabdrawing::notes(&b, &doc);
    assert!(notes[0].starts_with("Board ") && notes[0].contains("2 copper layers"), "{notes:?}");
    if pcbcraft::kicad::run_cli(&["version"]).is_err() {
        eprintln!("no kicad-cli here: the drawing is not made");
        return;
    }
    let f = pcbcraft::fabdrawing::write(&file, &d, "koe").unwrap();
    assert!(std::fs::read(&f).unwrap().starts_with(b"%PDF"));
    assert!(!d.join("koe-fabrication.kicad_pcb").exists(), "the copy drawn from is taken away");
    let _ = std::fs::remove_dir_all(&d);
}
