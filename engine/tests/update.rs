// SPDX-License-Identifier: Apache-2.0
//! A changed schematic against a routed board: what differs, in the board's terms.

use pcbcraft::kicad;
use pcbcraft::sexpr::Sx;
use pcbcraft::update::{plan, take_up, Change, Plan};

const BOARD: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (gr_rect (start 0 0) (end 40 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "R_0603" (layer "F.Cu") (at 10 10) (property "Reference" "R1" (at 0 -1.5) (layer "F.SilkS")) (property "Value" "10k" (at 0 1.5) (layer "F.Fab"))
    (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net "A"))
    (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net "Net-(R1-Pad2)")))
  (footprint "R_0603" (layer "F.Cu") (at 20 10) (property "Reference" "R2" (at 0 -1.5) (layer "F.SilkS")) (property "Value" "1k" (at 0 1.5) (layer "F.Fab"))
    (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net "Net-(R1-Pad2)"))
    (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net "B")))
  (footprint "R_0603" (layer "F.Cu") (at 30 10) (property "Reference" "R3" (at 0 -1.5) (layer "F.SilkS")) (property "Value" "1k" (at 0 1.5) (layer "F.Fab"))
    (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net "B"))
    (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu" "F.Mask") (net "A")))
  (segment (start 10.8 10) (end 19.2 10) (width 0.25) (layer "F.Cu") (net "Net-(R1-Pad2)") (uuid "s1"))
  (segment (start 20.8 10) (end 29.2 10) (width 0.25) (layer "F.Cu") (net "B") (uuid "s2"))
)"#;

/// R1 gets another value, the net between R1 and R2 a name, R2's second pad goes from B to A, R3
/// is gone and R4 is new.
const NETLIST: &str = r#"(export (version "E")
  (components
    (comp (ref "R1") (value "22k") (footprint "R_0603"))
    (comp (ref "R2") (value "1k") (footprint "R_0603"))
    (comp (ref "R4") (value "100") (footprint "R_0603")))
  (nets
    (net (code "1") (name "A") (node (ref "R1") (pin "1")) (node (ref "R2") (pin "2")) (node (ref "R4") (pin "1")))
    (net (code "2") (name "/MID") (node (ref "R1") (pin "2")) (node (ref "R2") (pin "1")))))"#;

#[test]
fn the_differences_in_the_boards_terms() {
    let (b, _) = kicad::parse(BOARD).unwrap();
    let net = Sx::parse(NETLIST).unwrap();
    let p = plan(&b, &net);
    let has = |c: Change| assert!(p.changes.contains(&c), "{c:?} not in {:#?}", p.changes);
    has(Change::Value { part: "R1".into(), from: "10k".into(), to: "22k".into() });
    has(Change::Rename { from: "Net-(R1-Pad2)".into(), to: "/MID".into() });
    has(Change::PadNet { part: "R2".into(), pad: "2".into(), from: "B".into(), to: "A".into() });
    has(Change::Removed { part: "R3".into() });
    has(Change::Added { part: "R4".into(), footprint: "R_0603".into() });
    assert_eq!(p.changes.len(), 5, "{:#?}", p.changes);

    // The copper that ended in R2's changed pad goes, and so does R3's; the renamed net's stays.
    let mut now = b.clone();
    now.parts.retain(|q| q.refdes != "R3");
    let only_pad = Plan { changes: p.changes.iter().filter(|c| matches!(c, Change::PadNet { .. } | Change::Removed { .. })).cloned().collect(), notes: vec![] };
    let done = take_up(&b, &mut now, &only_pad);
    assert_eq!(done.tracks, 1, "the track from R2.2 to R3.1");
    assert_eq!(now.tracks.len(), 1);
    assert_eq!(now.net_name(now.tracks[0].net), "Net-(R1-Pad2)");
}
