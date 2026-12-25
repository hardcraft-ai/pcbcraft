// SPDX-License-Identifier: Apache-2.0
//! The outline drawn with a placement has round corners, in the board held and in its file alike.

use pcbcraft::kicad::{self, SaveOptions};
use pcbcraft::outline::corner_of;
use pcbcraft::place::{place, PlaceParams};
use pcbcraft::synth::{self, SynthParams};

fn placed(src: &str, p: PlaceParams) -> (pcbcraft::board::Board, pcbcraft::board::Board, String, Option<pcbcraft::outline::Outline>) {
    let (mut b, doc) = kicad::parse(src).unwrap();
    b.drop_copper();
    let rep = place(&mut b, &PlaceParams { effort: 0.1, ..p }, &mut |_, _| true);
    let text = kicad::to_string(&b, &doc, &SaveOptions { outline: rep.outline });
    let (again, _) = kicad::parse(&text).unwrap();
    (b, again, text, rep.outline)
}

#[test]
fn a_chosen_outline_is_round_in_the_file_too() {
    let src = synth::board(&SynthParams { parts: 20, ..Default::default() });
    let (b, again, text, o) = placed(&src, PlaceParams { size: Some((80.0, 60.0)), ..Default::default() });
    assert_eq!(o.unwrap().corner, 3.0);
    assert_eq!(text.matches("(gr_arc").count(), 4);
    assert_eq!(corner_of(&b.edges), Some(3.0));
    assert_eq!(corner_of(&again.edges), Some(3.0));
    let (x, y) = (b.bbox(), again.bbox());
    assert!((x.w() - y.w()).abs() < 1e-3 && (y.h() - 60.0).abs() < 1e-3);
    let chk = pcbcraft::drc::check(&again);
    assert_eq!(chk.count("edge"), 0);

    // Fitted anew, the corners stay as they were; asked sharp, they are, as one rectangle.
    let (_, fit, ..) = placed(&text.clone(), PlaceParams { fit: true, corner: Some(2.0), ..Default::default() });
    assert_eq!(corner_of(&fit.edges), Some(2.0));
    let (_, sharp, text, _) = placed(&text, PlaceParams { fit: true, corner: Some(0.0), ..Default::default() });
    assert_eq!((sharp.edges.len(), text.matches("(gr_arc").count()), (4, 0));
}

#[test]
fn an_old_file_gets_arcs_as_its_version_writes_them() {
    let src = synth::board(&SynthParams { parts: 20, ..Default::default() });
    let v = src.split("(version ").nth(1).unwrap().split(')').next().unwrap().to_string();
    let (_, again, text, _) = placed(&src.replacen(&v, "20171130", 1), PlaceParams { fit: true, ..Default::default() });
    assert_eq!((text.matches("(angle 90)").count(), text.matches("(mid ").count()), (4, 0));
    assert_eq!(corner_of(&again.edges), Some(3.0));
}

#[test]
fn an_outline_the_board_has_is_left_alone() {
    let src = synth::board(&SynthParams { parts: 20, size: Some((90.0, 70.0)), ..Default::default() });
    let (before, _) = kicad::parse(&src).unwrap();
    let (_, again, text, o) = placed(&src, PlaceParams::default());
    assert!(o.is_none() && text.contains("gr_rect"));
    assert_eq!(before.edges, again.edges);
}
