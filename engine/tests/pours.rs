// SPDX-License-Identifier: Apache-2.0
//! The poured copper as the viewers get it: what the file holds, where vias and pins of the net
//! meet it, and none of it once the copper round it has changed (PCB-507).

use pcbcraft::json::Json;
use pcbcraft::{kicad, scene};

/// A ground plane on In1 filled round a via of another net, one on In2 not filled; a pin joined
/// by spokes only, its middle clear of the pour.
const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND") (net 2 "SIG")
  (gr_rect (start 0 0) (end 20 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "PIN" (layer "F.Cu") (at 15 10) (property "Reference" "J1" (at 0 -2) (layer "F.SilkS"))
    (pad "1" thru_hole circle (at 0 0) (size 2 2) (drill 1) (layers "*.Cu" "*.Mask") (net 1 "GND")))
  (segment (start 2 2) (end 5 5) (width 0.2) (layer "F.Cu") (net 1))
  (via (at 5 5) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1))
  (via (at 5 15) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 2))
  (zone (net 1) (net_name "GND") (layer "In1.Cu") (hatch edge 0.5) (fill yes)
    (polygon (pts (xy 1 1) (xy 19 1) (xy 19 19) (xy 1 19)))
    (filled_polygon (layer "In1.Cu") (pts (xy 1 1) (xy 19 1) (xy 19 8) (xy 15.2 8) (xy 15.2 9.2) (xy 14.8 9.2) (xy 14.8 8) (xy 12 8) (xy 12 14) (xy 1 14))))
  (zone (net 1) (net_name "GND") (layer "In2.Cu") (hatch edge 0.5) (fill yes)
    (polygon (pts (xy 1 1) (xy 19 1) (xy 19 19) (xy 1 19))))
)"#;

fn len(j: Option<&Json>) -> usize {
    j.map_or(0, |a| a.as_arr().len())
}

#[test]
fn the_scene_holds_the_pour_and_what_it_joins() {
    let (b, _) = kicad::parse(BOARD).unwrap();
    let s = scene::scene(&b);
    let pours = s.get("pours").unwrap().as_arr();
    let fill = pours[0].get("fills").unwrap().as_arr();
    assert_eq!((fill.len(), fill[0].as_arr()[0].as_f64()), (1, Some(1.0)));
    assert_eq!(fill[0].as_arr()[1].as_arr().len(), 20);
    // The ground via and the pin on its spoke; not the signal's via.
    let joins = pours[0].get("joins").unwrap().as_arr()[0].as_arr()[1].as_arr();
    let at: Vec<(f64, f64)> = joins.iter().map(|j| (j.as_arr()[0].as_f64().unwrap(), j.as_arr()[1].as_f64().unwrap())).collect();
    assert_eq!(at, [(5.0, 5.0), (15.0, 10.0)]);
    // The zone not filled: its outline alone.
    assert_eq!((len(pours[1].get("fills")), len(pours[1].get("joins")), len(pours[1].get("polys"))), (0, 0, 1));
    assert_eq!(pours[1].get("stale").and_then(|v| v.as_bool()), Some(false));
}

#[test]
fn a_pour_is_no_longer_shown_when_copper_near_it_changed() {
    let (mut b, doc) = kicad::parse(BOARD).unwrap();
    assert!(kicad::stale_fills(&b, &doc).is_empty());
    b.vias[1].pos.x += 1.0;
    let stale = kicad::stale_fills(&b, &doc);
    assert_eq!(stale, [0]);
    let pours = scene::pours(&b, &stale);
    let z = &pours.as_arr()[0];
    assert_eq!((len(z.get("fills")), len(z.get("joins")), z.get("stale").and_then(|v| v.as_bool())), (0, 0, Some(true)));
    // The board keeps it, for the save that decides.
    assert_eq!(b.zones[0].fills.len(), 1);
}

/// A track goes round another net's supply pour on the layer that is free there, as it would cut
/// the pour in two (PCB-560), with either router (PCB-566); with the weight at 0 pours are left
/// out of account.
#[test]
fn a_track_takes_the_layer_where_it_cuts_no_supply_pour() {
    use pcbcraft::route::{route, LayerRole, RouteParams, RouterKind};
    let run = |router: RouterKind, layer: &str, cut_pour: f64| -> f64 {
        let text = format!(
            r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "SIG") (net 2 "+5V")
  (gr_rect (start -5 -10) (end 45 10) (layer "Edge.Cuts") (stroke (width 0.05)))
  (footprint "tp" (layer "F.Cu") (at 0 0) (property "Reference" "TP1") (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu") (net 1 "SIG")))
  (footprint "tp" (layer "F.Cu") (at 40 0) (property "Reference" "TP2") (pad "1" thru_hole circle (at 0 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu") (net 1 "SIG")))
  (zone (net 2) (net_name "+5V") (layer "{layer}") (hatch edge 0.5) (fill yes) (polygon (pts (xy 12 -9) (xy 28 -9) (xy 28 9) (xy 12 9)))))"#
        );
        let (mut b, _) = kicad::parse(&text).unwrap();
        let p = RouteParams { roles: vec![LayerRole::Any, LayerRole::Any], cut_pour, router, ..Default::default() };
        route(&mut b, &p, &mut |_, _| true);
        assert!(pcbcraft::drc::check(&b).unconnected.is_empty());
        let l = b.layers.iter().position(|x| x == layer).unwrap();
        b.tracks.iter().filter(|t| t.layer == l).map(|t| (t.a.x.max(t.b.x).min(28.0) - t.a.x.min(t.b.x).max(12.0)).max(0.0)).sum()
    };
    for router in [RouterKind::Grid, RouterKind::Free] {
        assert_eq!((run(router, "F.Cu", 1.0), run(router, "B.Cu", 1.0)), (0.0, 0.0));
        assert!(run(router, "F.Cu", 0.0) + run(router, "B.Cu", 0.0) > 15.0, "the pour is crossed on one of the layers when nothing weighs against it");
    }
}
