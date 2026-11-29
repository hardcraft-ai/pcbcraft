// SPDX-License-Identifier: Apache-2.0
//! A pour that KiCad has filled joins what stands in it, and stays in the file for as long as the
//! copper around it is what it was poured around.

use pcbcraft::synth::{self, SynthParams};
use pcbcraft::{drc, kicad};

#[test]
fn a_filled_pour_joins_its_net() {
    let text = synth::board(&SynthParams { parts: 20, seed: 3, layers: 2, placed: true });
    let (bare, _) = kicad::parse(&text).unwrap();
    let gnd = bare.net_id("GND").expect("the made-up board has a ground net");
    let open_of = |b: &pcbcraft::board::Board| drc::check(b).unconnected.iter().filter(|(n, _)| *n == gnd).map(|(_, k)| *k).sum::<usize>();
    assert!(open_of(&bare) > 0, "ground starts out unrouted");

    // A ground zone on the front over the whole board: drawn only, then with the pour in it.
    let bb = bare.bbox();
    let ring = format!("(xy {} {}) (xy {} {}) (xy {} {}) (xy {} {})", bb.lo.x - 5.0, bb.lo.y - 5.0, bb.hi.x + 5.0, bb.lo.y - 5.0, bb.hi.x + 5.0, bb.hi.y + 5.0, bb.lo.x - 5.0, bb.hi.y + 5.0);
    let zone = |fill: &str| format!("  (zone (net {gnd}) (net_name \"GND\") (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-00000000f111\") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill yes) (polygon (pts {ring})){fill})\n)");
    let with = |fill: &str| {
        let body = text.trim_end().strip_suffix(')').unwrap();
        format!("{body}\n{}\n", zone(fill))
    };
    let (drawn, _) = kicad::parse(&with("")).unwrap();
    assert_eq!(open_of(&drawn), open_of(&bare), "a zone that is not poured joins nothing on an outer layer");

    let poured_text = with(&format!(" (filled_polygon (layer \"F.Cu\") (pts {ring}))"));
    let (mut poured, doc) = kicad::parse(&poured_text).unwrap();
    assert_eq!(poured.zones.iter().map(|z| z.fills.len()).sum::<usize>(), 1);
    // Parts on the back have no copper on the front for the pour to reach.
    let front_only = poured.parts.iter().all(|p| !p.back);
    if front_only {
        assert_eq!(open_of(&poured), 0, "everything of the net that stands in the pour is joined");
    } else {
        assert!(open_of(&poured) < open_of(&bare));
    }

    // Written back with the copper as it was, the pour stays; move a part and it goes.
    let same = kicad::to_string(&poured, &doc, &kicad::SaveOptions::default());
    assert!(same.contains("filled_polygon"));
    poured.parts[0].pos.x += 1.0;
    let moved = kicad::to_string(&poured, &doc, &kicad::SaveOptions::default());
    assert!(!moved.contains("filled_polygon"));
}
