// SPDX-License-Identifier: Apache-2.0
//! Planes: ground first, then the supplies by how common they are, bound to inner layers.

use pcbcraft::route::{self, LayerRole, RouteParams};
use pcbcraft::synth::{self, SynthParams};
use pcbcraft::board::{PadKind, Via};
use pcbcraft::geom::{rot, Pt};
use pcbcraft::{drc, kicad, planes};

#[test]
fn layers_from_the_outside_in() {
    let (four, _) = kicad::parse(&synth::board(&SynthParams { parts: 10, seed: 1, layers: 4, placed: true, ..Default::default() })).unwrap();
    assert_eq!(planes::plane_layers(&four, 2), vec![1, 2]);
    assert_eq!(planes::plane_layers(&four, 9), vec![1, 2]);
    let (two, _) = kicad::parse(&synth::board(&SynthParams { parts: 10, seed: 1, layers: 2, placed: true, ..Default::default() })).unwrap();
    assert!(planes::plane_layers(&two, 2).is_empty());
}

/// A board without zones gets its planes, and routes on them.
#[test]
fn planes_are_made_and_used() {
    let src = synth::board(&SynthParams { parts: 30, seed: 2, layers: 4, placed: true, ..Default::default() });
    let (mut board, mut doc) = kicad::parse(&src).unwrap();
    // Take the board's own zones away: the planes are to come from the ranking.
    board.zones.clear();
    doc.root.items_mut().unwrap().retain(|n| n.head() != "zone");
    let ranked = planes::rank(&board);
    assert!(ranked.first().is_some_and(|c| c.ground), "ground leads: {ranked:?}");
    assert!(ranked.windows(2).skip(1).all(|w| w[0].pads >= w[1].pads));

    let plan = planes::plan(&board, 2, &[]);
    assert_eq!(plan.len(), 2);
    assert_eq!(plan[0].net, ranked[0].net);
    let rep = planes::apply(&board, &mut doc, &plan).unwrap();
    assert_eq!(rep.made.len(), 2);

    let text = kicad::to_string(&board, &doc, &kicad::SaveOptions::default());
    let (mut board, _) = kicad::parse(&text).unwrap();
    assert_eq!(board.plane_layer_mask(), 0b0110);
    // A second time leaves them alone.
    let (again, mut doc2) = kicad::parse(&text).unwrap();
    assert_eq!(planes::apply(&again, &mut doc2, &plan).unwrap().skipped.len(), 2);

    let router = route::route(&mut board, &RouteParams::default(), &mut |_, _| true);
    assert_eq!(router.roles[1], LayerRole::Plane);
    assert!(router.plane_nets().contains(&ranked[0].net));
    let check = drc::check(&board);
    assert_eq!(check.count("clearance"), 0);
    assert_eq!(check.count("via_pad"), 0, "{:?}", check.violations.iter().find(|v| v.kind == "via_pad"));
    assert_eq!(check.missing_links(), 0, "open: {:?}", check.unconnected);

    // A via close beside a surface pad of its net takes the pad's paste; one in the pad is meant so.
    // Open in the mask, it keeps further away.
    let pad = board.abs_pads().into_iter().find(|p| p.kind == PadKind::Smd && p.net == ranked[0].net).unwrap();
    let beside = |gap: f64, dia: f64| pad.shape.c + rot(Pt::new(pad.shape.hx + gap + dia / 2.0, 0.0), pad.shape.rot);
    let with_via = |at: Pt, open: bool| {
        let mut b = board.clone();
        b.open_vias = [open, open];
        let before = drc::check(&b).count("via_pad");
        b.vias.push(Via { pos: at, dia: 0.6, drill: 0.3, net: pad.net, span: None, locked: false });
        drc::check(&b).count("via_pad") - before
    };
    assert_eq!(with_via(beside(0.05, 0.6), false), 1);
    assert_eq!(with_via(beside(0.2, 0.6), false), 0);
    assert_eq!(with_via(beside(0.2, 0.6), true), 1);
    assert_eq!(with_via(pad.shape.c, false), 0);
}

/// A second supply gets an island on the plane layer of the first: KiCad's priority gives it
/// the copper there, the rest of the layer stays the first's, and the router uses both (PCB-426).
#[test]
fn an_island_of_another_supply_on_a_plane_layer_is_poured_and_used() {
    let src = synth::board(&SynthParams { parts: 30, seed: 2, layers: 4, placed: true, ..Default::default() });
    let (mut board, mut doc) = kicad::parse(&src).unwrap();
    board.zones.clear();
    doc.root.items_mut().unwrap().retain(|n| n.head() != "zone");
    let ranked = planes::rank(&board);
    // Ground on both inner layers; the supply gets an island on the second.
    assert!(ranked.len() >= 2 && ranked[0].ground, "{ranked:?}");
    let plan = planes::plan(&board, 2, &[ranked[0].net]);
    assert_eq!(plan.len(), 2);
    planes::apply(&board, &mut doc, &plan).unwrap();
    let text = kicad::to_string(&board, &doc, &kicad::SaveOptions::default());
    let (board, mut doc) = kicad::parse(&text).unwrap();
    let layer = plan[1].layer;
    let other = ranked[1].net;
    let pads: Vec<Pt> = board.abs_pads().into_iter().filter(|p| p.net == other).map(|p| p.shape.c).collect();
    // Over a corner of the board where some of its pads are.
    let bb = board.bbox();
    let rect = [pads[0].x - 3.0, pads[0].y - 3.0, pads[0].x + 3.0, pads[0].y + 3.0];
    let i = planes::island(&board, &mut doc, layer, other, Some(rect), 0).unwrap();
    assert!(i.priority >= 1 && i.pads_in >= 1, "{i:?}");
    let text = kicad::to_string(&board, &doc, &kicad::SaveOptions::default());
    let (mut board, _) = kicad::parse(&text).unwrap();
    let ko = board.abs_keepouts();
    let island_zone = board.zone_at(pads[0], layer, &ko).unwrap();
    assert_eq!(board.zones[island_zone].net, other, "the island has the copper over its pad");
    let far = Pt::new(if pads[0].x - bb.lo.x > bb.hi.x - pads[0].x { bb.lo.x + 1.0 } else { bb.hi.x - 1.0 }, if pads[0].y - bb.lo.y > bb.hi.y - pads[0].y { bb.lo.y + 1.0 } else { bb.hi.y - 1.0 });
    assert_eq!(board.zones[board.zone_at(far, layer, &ko).unwrap()].net, plan[1].net, "the plane keeps the rest");
    let router = route::route(&mut board, &RouteParams::default(), &mut |_, _| true);
    assert!(router.plane_nets().contains(&other), "the island's net is a plane net: {:?}", router.plane_nets());
    let check = drc::check(&board);
    assert_eq!(check.count("clearance"), 0, "{:?}", check.violations.iter().find(|v| v.kind == "clearance"));
    assert_eq!(check.missing_links(), 0, "open: {:?}", check.unconnected);
}

/// An inner layer poured over that carries tracks of several nets under its pour is a signal layer
/// with a fill, not a plane, and the router lays on it (PCB-482); one with no tracks, or with a
/// piece or two, stays a plane.
#[test]
fn a_poured_layer_with_tracks_of_its_own_is_a_signal_layer() {
    let (board, mut doc) = kicad::parse(&synth::board(&SynthParams { parts: 10, seed: 1, layers: 4, placed: true, ..Default::default() })).unwrap();
    let plan = planes::plan(&board, 2, &[]);
    planes::apply(&board, &mut doc, &plan).unwrap();
    let (mut board, _) = kicad::parse(&kicad::to_string(&board, &doc, &kicad::SaveOptions::default())).unwrap();
    board.tracks.clear();
    assert_eq!(board.plane_layer_mask(), 0b0110, "both inner layers poured, no tracks: planes");
    let poured = board.zones.iter().filter(|z| z.layers & 0b0100 != 0).map(|z| z.net).collect::<Vec<_>>();
    let others: Vec<usize> = (1..board.nets.len()).filter(|n| !poured.contains(n)).collect();
    let track = |net: usize, y: f64| pcbcraft::board::Track { a: Pt::new(2.0, y), b: Pt::new(8.0, y), width: 0.2, layer: 2, net, locked: false };
    // Three nets on it: a supply crossing, a stray piece; still a plane.
    for (i, &n) in others.iter().take(pcbcraft::board::SIGNAL_POUR_NETS - 1).enumerate() {
        board.tracks.push(track(n, 2.0 + i as f64));
    }
    assert_eq!(board.plane_layer_mask(), 0b0110);
    // A fourth: tracks of that many nets make it a signal layer with a fill.
    board.tracks.push(track(others[pcbcraft::board::SIGNAL_POUR_NETS - 1], 6.0));
    assert_eq!(board.plane_layer_mask(), 0b0010);
    assert_eq!(board.poured_layer_mask(), 0b0110, "poured all the same");
    // Tracks of the pour's own net do not count.
    board.tracks.retain(|t| t.layer != 2);
    for i in 0..6 {
        board.tracks.push(track(poured[0], 2.0 + i as f64));
    }
    assert_eq!(board.plane_layer_mask(), 0b0110);
    // The router's roles follow: the signal layer gets a direction.
    board.tracks.retain(|t| t.layer != 2);
    for (i, &n) in others.iter().take(5).enumerate() {
        board.tracks.push(track(n, 2.0 + i as f64));
    }
    let roles = route::default_roles(&board);
    assert_eq!(roles[1], LayerRole::Plane);
    assert_ne!(roles[2], LayerRole::Plane);
}
