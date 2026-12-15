// SPDX-License-Identifier: Apache-2.0
//! A frame round a prototype board: the outline grows by the margin, the frame holds its codes,
//! rulers and guide holes, and a second run replaces the first.

use pcbcraft::frame::{self, FrameParams};
use pcbcraft::kicad;
use pcbcraft::synth::{self, SynthParams};

#[test]
fn a_frame_grows_the_board_and_a_second_one_replaces_it() {
    let text = synth::board(&SynthParams { parts: 20, seed: 3, layers: 2, placed: true, ..Default::default() });
    let (b, mut doc) = kicad::parse(&text).unwrap();
    let inner = b.bbox();
    let p = FrameParams { margin: 20.0, tags: true, rulers: true, pins: Some(1.7), legend: true, name: "t".into() };
    let r = frame::apply(&b, &mut doc, &p).unwrap();
    assert_eq!(r.tags.len(), 8, "four corners, both sides");
    assert_eq!(r.holes.len(), 3);
    let (b2, mut doc2) = kicad::parse(&doc.root.write()).unwrap();
    assert!((b2.bbox().w() - (inner.w() + 40.0)).abs() < 1e-6, "the outline grew by the margin on both sides");
    assert_eq!(b2.parts.iter().filter(|q| q.refdes.starts_with("FH")).count(), 3);
    assert_eq!(b2.parts.len(), b.parts.len() + 3);
    // Again, narrower: the board's own outline is found again, nothing is left of the first frame.
    let r2 = frame::apply(&b2, &mut doc2, &FrameParams { margin: 15.0, ..p }).unwrap();
    assert!((r2.inner.w() - inner.w()).abs() < 1e-6);
    let out = doc2.root.write();
    assert_eq!(out.matches("pcbcraft frame").count(), 1);
    assert_eq!(out.matches("PCBCraft:FrameHole").count(), 3);
    let (b3, _) = kicad::parse(&out).unwrap();
    assert!((b3.bbox().w() - (inner.w() + 30.0)).abs() < 1e-6);
    assert_eq!(b3.tracks.len(), b.tracks.len(), "no copper touched");
}
