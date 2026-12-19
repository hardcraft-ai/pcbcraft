// SPDX-License-Identifier: Apache-2.0
//! A part whose balls stand too close for a via between them: the inner ones are reached through
//! a via in the pad, through the board or, where vias may be blind, only as deep as needed.

use pcbcraft::route::{self, RouteParams};
use pcbcraft::{drc, kicad};

/// A small six-layer card with a 6 x 6 ball part at 0.4 mm pitch, two corners without a ball,
/// ground on the first and last inner layers, and a test pad on the edge for every other ball.
fn board_doc() -> (pcbcraft::board::Board, kicad::Doc) {
    board_doc_at((11.0, 15.0), 0.2, 0.15)
}

/// [`board_doc`] with the part at `(cx, cy)`, balls of `ball` mm and the board's hole clearance.
fn board_doc_at((cx, cy): (f64, f64), ball: f64, hole_clearance: f64) -> (pcbcraft::board::Board, kicad::Doc) {
    let pitch = 0.4;
    let mut nets = vec!["GND".to_string()];
    let mut balls = String::new();
    let mut pads = String::new();
    let mut n = 0;
    for row in 0..6 {
        for col in 0..6 {
            if (row, col) == (0, 0) || (row, col) == (5, 5) {
                continue;
            }
            let ring = [row, col, 5 - row, 5 - col].into_iter().min().unwrap();
            // The middle four and two of the outer ring are ground, the rest signals.
            let net = if ring == 2 || (ring == 0 && (row, col) == (0, 3)) || (ring == 0 && (row, col) == (5, 2)) {
                1
            } else {
                nets.push(format!("S{}", nets.len()));
                let k = nets.len();
                // Test pads in two rows along the top and bottom of the card.
                let (x, y) = (2.0 + (n % 14) as f64 * 1.3, if n < 14 { 4.0 } else { 26.0 });
                n += 1;
                pads.push_str(&format!(
                    r#"(footprint "tp" (layer "F.Cu") (at {x} {y}) (property "Reference" "TP{k}" (at 0 -1) (layer "F.SilkS")) (pad "1" smd circle (at 0 0) (size 0.6 0.6) (layers "F.Cu" "F.Mask" "F.Paste") (net {k} "S{}")))"#,
                    k - 1
                ));
                k
            };
            let (x, y) = ((col as f64 - 2.5) * pitch, (row as f64 - 2.5) * pitch);
            balls.push_str(&format!(r#"(pad "{}{}" smd circle (at {x:.3} {y:.3}) (size {ball} {ball}) (layers "F.Cu" "F.Mask" "F.Paste") (net {net} "{}"))"#, (b'A' + row as u8) as char, col + 1, nets[net - 1]));
        }
    }
    let netlist: String = nets.iter().enumerate().map(|(i, s)| format!(r#"(net {} "{s}")"#, i + 1)).collect();
    let zone = |layer: &str| format!(r#"(zone (net 1) (net_name "GND") (layer "{layer}") (polygon (pts (xy 0 0) (xy 22 0) (xy 22 30) (xy 0 30))))"#);
    let edge = |a: (f64, f64), b: (f64, f64)| format!(r#"(gr_line (start {} {}) (end {} {}) (layer "Edge.Cuts") (stroke (width 0.1)))"#, a.0, a.1, b.0, b.1);
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (8 "In3.Cu" signal) (10 "In4.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") {netlist}
  (footprint "wlp" (layer "F.Cu") (at {cx} {cy}) (property "Reference" "U1" (at 0 -2) (layer "F.SilkS")) {balls})
  {pads} {} {} {} {} {} {})"#,
        zone("In1.Cu"),
        zone("In4.Cu"),
        edge((0.0, 0.0), (22.0, 0.0)),
        edge((22.0, 0.0), (22.0, 30.0)),
        edge((22.0, 30.0), (0.0, 30.0)),
        edge((0.0, 30.0), (0.0, 0.0)),
    );
    let (mut b, doc) = kicad::parse(&text).unwrap();
    b.rules.track_width = 0.09;
    b.rules.clearance = 0.09;
    b.rules.via_dia = 0.25;
    b.rules.via_drill = 0.15;
    b.rules.hole_to_hole = 0.2;
    // A fine-pitch board's hole clearance: KiCad's default of 0.25 mm leaves no via in a 0.4 mm
    // ball (its hole stands 0.2 mm from the next ball).
    b.rules.hole_clearance = hole_clearance;
    b.rules.edge_clearance = 0.3;
    (b, doc)
}

fn board() -> pcbcraft::board::Board {
    board_doc().0
}

#[test]
fn inner_balls_are_reached_through_a_via_in_the_pad() {
    let mut b = board();
    let r = route::route(&mut b, &RouteParams::default(), &mut |_, _| true);
    let check = drc::check(&b);
    assert_eq!(check.missing_links(), 0, "open: {:?}", check.unconnected);
    assert_eq!(check.count("clearance"), 0, "{:?}", check.violations.iter().find(|v| v.kind == "clearance"));
    assert_eq!(check.count("via_pad"), 0);
    // The inner signal balls have their via in the pad.
    let inner = b.abs_pads().into_iter().filter(|p| p.net != 1 && (p.shape.c.x - 11.0).abs() < 0.7 && (p.shape.c.y - 15.0).abs() < 0.7).count();
    let in_pad = b.abs_pads().into_iter().filter(|p| b.vias.iter().any(|v| v.pos.dist(p.shape.c) < 0.01)).count();
    assert!(in_pad >= inner, "{in_pad} vias in pads for {inner} inner balls");
    assert!(r.in_pad >= inner);
    assert_eq!(drc::vias_in_pads(&b), in_pad);
}

#[test]
fn blind_vias_go_only_as_deep_as_the_ring_needs() {
    let (mut b, doc) = board_doc();
    let params = RouteParams { blind: true, ..RouteParams::default() };
    let r = route::route(&mut b, &params, &mut |_, _| true);
    let check = drc::check(&b);
    assert_eq!(check.missing_links(), 0, "open: {:?}", check.unconnected);
    assert_eq!(check.count("clearance"), 0, "{:?}", check.violations.iter().find(|v| v.kind == "clearance"));
    assert_eq!(check.count("via_pad"), 0);
    assert!(r.in_pad > 0);
    // The vias in the pads of the inner balls stop short of the back.
    let nl = b.layers.len();
    let near = |p: pcbcraft::geom::Pt| (p.x - 11.0).abs() < 0.7 && (p.y - 15.0).abs() < 0.7;
    let in_pads: Vec<_> = b.vias.iter().filter(|v| near(v.pos)).collect();
    assert!(!in_pads.is_empty());
    // Only a via whose net goes on on the back runs through; it is the escape and the way down in one.
    for v in in_pads.iter().filter(|v| v.through(nl)) {
        assert!(b.tracks.iter().any(|t| t.net == v.net && t.layer == nl - 1 && (t.a.dist(v.pos) < 1e-6 || t.b.dist(v.pos) < 1e-6)), "{:?}", in_pads.iter().map(|v| v.span).collect::<Vec<_>>());
    }
    assert!(in_pads.iter().filter(|v| !v.through(nl)).count() > in_pads.len() / 2);
    // Ground balls go down to the ground plane on In1 and no further.
    assert!(in_pads.iter().filter(|v| v.net == 1).all(|v| v.span == Some((0, 1))));

    // KiCad gets them as blind vias, and they read back the same.
    let text = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
    assert!(text.contains("(via blind"));
    let back = kicad::parse(&text).unwrap().0;
    let spans = |b: &pcbcraft::board::Board| {
        let mut v: Vec<_> = b.vias.iter().map(|v| v.span).collect();
        v.sort();
        v
    };
    assert_eq!(spans(&back), spans(&b));
}

#[test]
fn blind_vias_are_holes_the_fab_makes() {
    use pcbcraft::hdi::{Kind, Limits, Structure};
    let m = pcbcraft::maker::Maker::load("jlcpcb").unwrap();
    let lim = Limits::of(&m).unwrap();
    let st = m.stackup(6).unwrap();
    for spec in ["1+N+1", "1+N+1 staggered", "1+N+1 no-buried", "2+N+2 cores"] {
        let (mut b, _) = board_doc();
        // The second order needs prepreg in its steps, which no catalogue build-up has: as made
        // to order, with the fab's default laser hole.
        let s = Structure::parse(spec, 6, if spec.starts_with('2') { None } else { Some(&st) }, &lim).unwrap();
        let params = RouteParams { blind: true, vias: Some(s.clone()), ..RouteParams::default() };
        route::route(&mut b, &params, &mut |_, _| true);
        let check = drc::check(&b);
        assert_eq!(check.missing_links(), 0, "{spec}: open {:?}", check.unconnected);
        assert_eq!(check.count("clearance"), 0, "{spec}: {:?}", check.violations.iter().find(|v| v.kind == "clearance"));
        let nl = b.layers.len();
        for v in b.vias.iter().filter(|v| !v.through(nl)) {
            let d = s.drill(v.span.unwrap()).unwrap_or_else(|| panic!("{spec}: {:?} is no hole of {}", v.span, s.describe()));
            if d.kind == Kind::Laser {
                assert!((v.drill - d.drill).abs() < 1e-9 && (v.dia - d.dia).abs() < 1e-9, "{spec}: laser {v:?}");
            }
        }
        // Holes at one place are a stack: end to end, none through another.
        let mut at: std::collections::HashMap<(i64, i64), Vec<(usize, usize)>> = std::collections::HashMap::new();
        for v in &b.vias {
            at.entry(((v.pos.x * 1e4).round() as i64, (v.pos.y * 1e4).round() as i64)).or_default().push(v.span.unwrap_or((0, nl - 1)));
        }
        for (p, mut spans) in at {
            spans.sort();
            assert!(spans.len() == 1 || s.stacked, "{spec}: stacked at {p:?}: {spans:?}");
            assert!(spans.windows(2).all(|w| w[0].1 == w[1].0), "{spec}: holes at {p:?} overlap: {spans:?}");
        }
        assert!(!pcbcraft::hdi::check(&b, None, &lim).iter().any(|w| w.contains("no hole the fab makes")), "{spec}");
    }
}

#[test]
fn probe_sees_what_blind_vias_would_change() {
    let b = board();
    let thru = pcbcraft::probe::probe(&b, &RouteParams::default());
    let blind = pcbcraft::probe::probe(&b, &RouteParams { blind: true, ..RouteParams::default() });
    assert!(thru.fine_parts > 0);
    // Blind vias leave the layers under the ball part's escapes free: never harder.
    assert!(blind.difficulty <= thru.difficulty + 1e-9 && blind.walled <= thru.walled, "blind {:.3}/{} through {:.3}/{}", blind.difficulty, blind.walled, thru.difficulty, thru.walled);
    eprintln!("blind {:.3}/{} through {:.3}/{}", blind.difficulty, blind.walled, thru.difficulty, thru.walled);
}

/// A ball of the outer ring named in `in_pad` (as route --learn names the walled ones) is given a
/// via in the pad before routing; here it has a way out on top as well, which the router takes,
/// and the via gives its room back as any escape not used does (GitHub #13).
#[test]
fn a_ball_named_gets_its_via_in_the_pad() {
    let at = pcbcraft::geom::Pt::new(11.0 + (1.0 - 2.5) * 0.4, 15.0 + (0.0 - 2.5) * 0.4);
    let in_pad = |b: &pcbcraft::board::Board| b.vias.iter().any(|v| v.pos.dist(at) < 0.06);
    let mut plain = board();
    let r0 = route::route(&mut plain, &RouteParams::default(), &mut |_, _| true);
    assert!(!in_pad(&plain), "an outer ball escapes outward");
    let mut named = board();
    let p = RouteParams { in_pad: vec!["U1.A2".into()], ..Default::default() };
    let r = route::route(&mut named, &p, &mut |_, _| true);
    assert_eq!(r.in_pad, r0.in_pad + 1, "A2 named: one via in a pad more");
    assert!(pcbcraft::link::fine_ball(&named, 0, 0, 0.8), "the balls are fine-pitch");
    assert_eq!(drc::check(&named).count("clearance"), 0);
}

/// The top row of balls walled in on top by fixed copper of another net: the ends left open are
/// named as walled in, and those balls, given a via in the pad, are reached from below. What
/// `route --learn` does round by round (GitHub #13).
#[test]
fn walled_balls_named_are_reached_through_their_pads() {
    let p = RouteParams::default();
    let mut b = board();
    wall(&mut b); open_on_top(&mut b);
    let r = route::route(&mut b, &p, &mut |_, _| true);
    let chk = drc::check(&b);
    let mut walled = Vec::new();
    for (n, _) in r.failed() {
        walled.extend(pcbcraft::link::walled_pads(&b, &chk, n));
    }
    let names: Vec<String> = walled.iter().filter(|&&(q, d)| pcbcraft::link::fine_ball(&b, q, d, p.fanout_pitch)).map(|&(q, d)| format!("{}.{}", b.parts[q].refdes, b.parts[q].pads[d].name)).collect();
    eprintln!("open {} walled {:?}", chk.airwires.len(), names);
    assert!(!names.is_empty(), "open {}: the walled balls are named", chk.airwires.len());
    let mut again = board();
    wall(&mut again); open_on_top(&mut again);
    let r2 = route::route(&mut again, &RouteParams { in_pad: names.clone(), ..p.clone() }, &mut |_, _| true);
    let chk2 = drc::check(&again);
    eprintln!("open {} -> {}, in pad {} -> {}", chk.airwires.len(), chk2.airwires.len(), r.in_pad, r2.in_pad);
    assert!(chk2.airwires.len() < chk.airwires.len());
    assert_eq!(chk2.count("clearance"), 0);
}

/// FLUVA gives the vias in pads named, and the escapes of the ball part, by the grid router's own
/// planning (`Router::escapes`): a ball named gets its via in the pad, the board has no fault, no
/// via is left joining nothing, and no more links are open than without it (PCB-375).
#[test]
fn fluva_gives_a_ball_named_its_via_in_the_pad() {
    let p = RouteParams { router: route::RouterKind::Free, ..RouteParams::default() };
    let mut b = board();
    wall(&mut b);
    let r = route::route(&mut b, &p, &mut |_, _| true);
    let open = drc::check(&b).airwires.len();
    let mut again = board();
    wall(&mut again);
    let r2 = route::route(&mut again, &RouteParams { in_pad: vec!["U1.B6".into()], ..p.clone() }, &mut |_, _| true);
    let chk = drc::check(&again);
    eprintln!("FLUVA open {open} -> {}, in pad {} -> {}, missed {:?}", chk.airwires.len(), r.in_pad, r2.in_pad, r2.in_pad_missed);
    assert_eq!(r2.in_pad, r.in_pad + 1, "B6 named: one via in a pad more");
    let pads = again.abs_pads();
    let b6 = pads.iter().find(|q| again.parts[q.part].refdes == "U1" && again.parts[q.part].pads[q.pad].name == "B6").unwrap();
    assert!(again.vias.iter().any(|v| v.net == b6.net && b6.shape.sdf(v.pos) <= 1e-6), "a via in B6's pad");
    assert!(chk.airwires.len() <= open);
    for k in ["clearance", "via_pad", "edge", "keepout"] {
        assert_eq!(chk.count(k), 0, "{k}");
    }
    for v in &again.vias {
        let joined = pads.iter().any(|q| q.net == v.net && q.shape.sdf(v.pos) <= 1e-6) || again.tracks.iter().any(|t| t.net == v.net && (t.a.dist(v.pos) < 1e-6 || t.b.dist(v.pos) < 1e-6));
        assert!(joined, "via of net {} at {:?} joins nothing", v.net, v.pos);
    }
}

/// A thin card's build-up whose outer prepreg wants a laser hole wider than the board's via
/// (0.125 mm through 0.116 mm, a pad of 0.275 against a via of 0.25): the router keeps the room
/// the laser hole needs, and a hole between two inner layers drilled at the via's size is no
/// laser hole (GitHub #16).
#[test]
fn a_laser_hole_wider_than_the_via_keeps_its_room() {
    let m = pcbcraft::maker::Maker::load("jlcpcb").unwrap();
    let (_, s, _) = pcbcraft::hdi::build_up(&m, 6, "1+N+1", Some(0.8)).unwrap();
    let laser = s.drills.iter().find(|d| d.kind == pcbcraft::hdi::Kind::Laser).unwrap();
    assert!(laser.dia > 0.25 + 1e-9, "the case asked for: {:?}", laser);
    let (mut b, _) = board_doc();
    let params = RouteParams { blind: true, vias: Some(s.clone()), grid: 0.05, ..RouteParams::default() };
    assert!(route::Router::new(&b, &params).via_room() >= laser.dia - 1e-9, "room kept for the laser hole's pad");
    route::route(&mut b, &params, &mut |_, _| true);
    let check = drc::check(&b);
    assert_eq!(check.count("clearance"), 0, "{:?}", check.violations.iter().filter(|v| v.kind == "clearance").take(3).collect::<Vec<_>>());
    assert!(b.vias.iter().any(|v| v.laser() && (v.dia - laser.dia).abs() < 1e-9), "laser holes laid at their size");
    let core = pcbcraft::board::Via { pos: pcbcraft::geom::Pt::new(0.0, 0.0), dia: 0.25, drill: 0.15, net: 1, span: Some((2, 3)), locked: false };
    assert!(!core.laser(), "a drilled core hole is no micro via");
}

/// The rescue of the nets left open keeps to its time: with none left, it tries no net and says
/// how many it left (a large board's rescue ran for hours without a word).
#[test]
fn the_rescue_keeps_to_its_budget_and_says_what_it_left() {
    let mut b = board();
    let gnd = b.net_id("GND").unwrap();
    let seg = |a: (f64, f64), c: (f64, f64)| pcbcraft::board::Track { a: pcbcraft::geom::Pt::new(a.0, a.1), b: pcbcraft::geom::Pt::new(c.0, c.1), width: 0.1, layer: 0, net: gnd, locked: true };
    b.tracks.push(seg((9.75, 13.75), (12.65, 13.75)));
    b.tracks.push(seg((9.75, 13.75), (9.75, 14.2)));
    b.tracks.push(seg((12.65, 13.75), (12.65, 14.6)));
    let p = RouteParams { rescue_seconds: 1e-9, ..RouteParams::default() };
    let r = route::route(&mut b, &p, &mut |_, _| true);
    assert!(drc::check(&b).missing_links() > 0);
    assert!(r.warnings.iter().any(|w| w.starts_with("rescue stopped after") && w.contains("not tried again")), "{:?}", r.warnings);
}

/// The rescue on many cores ends where it ends on one: the nets of a batch are tried side by
/// side on copies of the router as the batch found it, and only those that gained there are
/// tried again for good, so the result does not hang on the number of cores.
#[test]
fn the_rescue_side_by_side_ends_as_on_one_core() {
    let run = |jobs: usize| {
        let mut b = board();
        wall(&mut b);
        let r = route::route(&mut b, &RouteParams { rescue_jobs: jobs, ..RouteParams::default() }, &mut |_, _| true);
        let chk = drc::check(&b);
        (chk.airwires.len(), b.tracks.len(), b.vias.len(), r.rescue_side)
    };
    let (two, four) = (run(2), run(4));
    assert_eq!((two.0, two.1, two.2), (four.0, four.1, four.2), "the same board on 2 and on 4 cores");
    assert!(four.3 .2 == 0 || four.3 .0 == 4, "{:?}", four.3);
}

/// Vias left open in the mask on the top: a via keeps 0.25 mm from a ball of its own net there, so
/// no dog-bone stands between four balls and a ball walled in is reached only through a via in
/// its pad. With covered vias (0.1 mm) a dog-bone frees one of the three walled balls by itself.
fn open_on_top(b: &mut pcbcraft::board::Board) {
    b.open_vias = [true, false];
}

/// A locked GND track round three balls of the BGA: they are walled in.
fn wall(b: &mut pcbcraft::board::Board) {
    let gnd = b.net_id("GND").unwrap();
    let seg = |a: (f64, f64), c: (f64, f64)| pcbcraft::board::Track { a: pcbcraft::geom::Pt::new(a.0, a.1), b: pcbcraft::geom::Pt::new(c.0, c.1), width: 0.1, layer: 0, net: gnd, locked: true };
    b.tracks.push(seg((9.75, 13.75), (12.65, 13.75)));
    b.tracks.push(seg((9.75, 13.75), (9.75, 14.2)));
    b.tracks.push(seg((12.65, 13.75), (12.65, 14.6)));
}

/// A ball named for a via in the pad that cannot have one says so, and why: here a locked track
/// of another net runs under it on the bottom; and a name on a part not fanned out is told too
/// (GitHub #17).
#[test]
fn a_named_ball_left_without_a_via_says_why() {
    let at = pcbcraft::geom::Pt::new(11.0 + (1.0 - 2.5) * 0.4, 15.0 + (0.0 - 2.5) * 0.4);
    let mut b = board();
    let other = b.net_id("S2").unwrap();
    b.tracks.push(pcbcraft::board::Track { a: pcbcraft::geom::Pt::new(at.x - 1.0, at.y), b: pcbcraft::geom::Pt::new(at.x + 1.0, at.y), width: 0.1, layer: 5, net: other, locked: true });
    let p = RouteParams { in_pad: vec!["U1.A2".into(), "U1.B3".into()], ..Default::default() };
    let r = route::route(&mut b, &p, &mut |_, _| true);
    assert_eq!(r.in_pad_missed.len(), 1, "{:?}", r.in_pad_missed);
    let why = &r.in_pad_missed[0];
    assert!(why.starts_with("U1.A2: a via of") && why.contains("from a track of S2 on B.Cu that stays"), "{why}");
    assert!(why.ends_with("no via fits there"), "it runs right under the ball: {why}");
    let mut c = board();
    let p = RouteParams { in_pad: vec!["U1.A2".into()], fanout_pitch: 0.3, ..Default::default() };
    let r = route::route(&mut c, &p, &mut |_, _| true);
    assert!(r.in_pad_missed.len() == 1 && r.in_pad_missed[0].contains("not one the router fans out"), "{:?}", r.in_pad_missed);
}

/// A named ground ball beside another ground ball gets its via in the pad: the via is filled and
/// capped, so the neighbour's paste has nothing to run into, and `check` counts no via by pad
/// (GitHub #17, the reasons 0.0.25 gave).
#[test]
fn a_named_ball_beside_one_of_its_own_net_gets_its_via() {
    let mut b = board();
    let gnd = b.net_id("GND").unwrap();
    let a3 = b.parts[0].pads.iter().position(|d| d.name == "A3").unwrap();
    b.parts[0].pads[a3].net = gnd;
    b.open_vias = [true, true]; // vias not covered by mask: the wider gap a pad's paste needs
    let p = RouteParams { in_pad: vec!["U1.A4".into()], ..Default::default() };
    let r = route::route(&mut b, &p, &mut |_, _| true);
    assert!(r.in_pad_missed.is_empty(), "{:?}", r.in_pad_missed);
    let at = pcbcraft::geom::Pt::new(11.0 + (3.0 - 2.5) * 0.4, 15.0 + (0.0 - 2.5) * 0.4);
    assert!(b.vias.iter().any(|v| v.pos.dist(at) < 0.06 && v.net == gnd), "a via in A4");
    let chk = drc::check(&b);
    assert_eq!(chk.count("via_pad"), 0);
    assert_eq!(chk.count("clearance"), 0);
}

/// The radio's line first, then the rest: balls named for a via in the pad get it in the run that
/// routes their net, `--rest` as well as a whole-board route, and a run that does not route their
/// net (`--link` of another) says so (GitHub #20).
#[test]
fn named_balls_get_their_vias_when_the_rest_is_routed() {
    let p = RouteParams::default();
    // The balls a whole-board route leaves walled in, as route --learn names them.
    let mut first = board();
    wall(&mut first); open_on_top(&mut first);
    let r = route::route(&mut first, &p, &mut |_, _| true);
    let chk = drc::check(&first);
    let mut walled = Vec::new();
    for (n, _) in r.failed() {
        walled.extend(pcbcraft::link::walled_pads(&first, &chk, n));
    }
    let names: Vec<String> = walled.iter().filter(|&&(q, d)| pcbcraft::link::fine_ball(&first, q, d, p.fanout_pitch)).map(|&(q, d)| format!("{}.{}", first.parts[q].refdes, first.parts[q].pads[d].name)).collect();
    assert!(!names.is_empty());
    let named = RouteParams { in_pad: names.clone(), ..p.clone() };
    // One line first, of a ball that is not named, then the rest: with the names and without.
    let run = |q: &RouteParams| {
        let mut b = board();
        wall(&mut b); open_on_top(&mut b);
        let line = b.parts[0].pads.iter().find(|d| d.name == "F1").unwrap().net;
        let (_, r1) = pcbcraft::rework::link(&mut b, &[line], &[], q, &mut |_, _| true);
        let (_, r2) = pcbcraft::rework::complete(&mut b, q, &mut |_, _| true);
        (b, r1.unwrap(), r2.unwrap())
    };
    // What a whole-board route with the same names gives, to hold the two runs against.
    let mut whole = board();
    wall(&mut whole); open_on_top(&mut whole);
    let rw = route::route(&mut whole, &named, &mut |_, _| true);
    let (plain, _, _) = run(&p);
    let (b, r1, r2) = run(&named);
    // The line's run routes none of their nets, and says so of each.
    assert_eq!(r1.in_pad_missed.len(), names.len(), "{:?}", r1.in_pad_missed);
    assert!(r1.in_pad_missed.iter().all(|m| m.contains("is not routed in this run")), "{:?}", r1.in_pad_missed);
    let said = pcbcraft::link::escape_lines(&named, &r1);
    assert!(said.iter().any(|l| l.starts_with("  named      0 of")) && said.iter().filter(|l| l.starts_with("  no via ")).count() == names.len(), "{said:?}");
    // The rest gives the vias the whole-board route gives, and says the same of the others (here
    // the wall on top stands too near the top row for a via through the board).
    assert_eq!(r2.in_pad_missed, rw.in_pad_missed);
    assert!(r2.in_pad_missed.len() < names.len() && r2.in_pad_missed.iter().all(|m| m.contains("from a track of GND on F.Cu that stays")), "{:?}", r2.in_pad_missed);
    let given = names.len() - r2.in_pad_missed.len();
    assert!(pcbcraft::link::escape_lines(&named, &r2).iter().any(|l| l.starts_with(&format!("  named      {given} of {}", names.len()))));
    let pads = b.abs_pads();
    for w in names.iter().filter(|w| !r2.in_pad_missed.iter().any(|m| m.starts_with(&format!("{w}:")))) {
        let (_, n) = w.split_once('.').unwrap();
        let at = pads.iter().find(|ap| ap.part == 0 && b.parts[0].pads[ap.pad].name == n).unwrap().shape.c;
        assert!(b.vias.iter().any(|v| v.pos.dist(at) < 0.06), "{w} has no via in its pad");
    }
    // And it gets further than the same two runs without the names.
    let (open, open_plain) = (drc::check(&b).airwires.len(), drc::check(&plain).airwires.len());
    assert!(open < open_plain, "{open} open with the names, {open_plain} without");
    assert_eq!(drc::check(&b).count("clearance"), 0);
}

/// A via named for a pad is given before routing, and is in the board only when a track came to
/// it: of one whose net stayed open the run says that it was taken back (GitHub #20).
#[test]
fn a_named_via_no_track_came_to_is_said_to_be_taken_back() {
    let mut b = board();
    let net = b.parts[0].pads.iter().find(|d| d.name == "B2").unwrap().net;
    let pads = b.abs_pads();
    let ball = pads.iter().find(|ap| ap.part == 0 && b.parts[0].pads[ap.pad].name == "B2").unwrap().shape.c;
    // The net's test pad is fenced in on its only layer by locked copper: the net stays open.
    let tp = pads.iter().find(|ap| ap.part != 0 && ap.net == net).unwrap().shape.c;
    let gnd = b.net_id("GND").unwrap();
    let corner = |i: usize| {
        let t = i as f64 * std::f64::consts::TAU / 16.0;
        pcbcraft::geom::Pt::new(tp.x + 0.5 * t.cos(), tp.y + 0.5 * t.sin())
    };
    for i in 0..16 {
        b.tracks.push(pcbcraft::board::Track { a: corner(i), b: corner(i + 1), width: 0.1, layer: 0, net: gnd, locked: true });
    }
    let p = RouteParams { in_pad: vec!["U1.B2".into()], ..RouteParams::default() };
    let r = route::route(&mut b, &p, &mut |_, _| true);
    assert!(r.in_pad_missed.is_empty(), "{:?}", r.in_pad_missed);
    assert!(r.failed().iter().any(|f| f.0 == net), "the fenced net stays open");
    assert_eq!(r.in_pad_unused(), vec![("U1.B2".to_string(), true)]);
    assert!(!b.vias.iter().any(|v| v.pos.dist(ball) < 0.06), "the via no track came to is not in the board");
    let said = pcbcraft::link::escape_lines(&p, &r);
    assert!(said.iter().any(|l| l.starts_with("  taken back U1.B2:") && l.contains("its net stayed open")), "{said:?}");
    // Routed without the fence the via is used, and nothing is said of it.
    let mut whole = board();
    let rw = route::route(&mut whole, &p, &mut |_, _| true);
    assert!(rw.in_pad_unused().is_empty(), "{:?}", rw.in_pad_unused());
    assert!(!pcbcraft::link::escape_lines(&p, &rw).iter().any(|l| l.starts_with("  taken back")));
}

/// A 16-pad DFN (pads 0.2 x 0.6 mm at 0.4 mm, a ground pad between the rows) hemmed in by copper
/// of another net 0.2 mm outside its rows (#13, item 5). Its pads have no way out but a via in the
/// pad: named, each gets one towards an end of the pad, neighbours by turns, and the nets join.
fn dfn_board() -> pcbcraft::board::Board {
    let mut nets = String::from("(net 0 \"\") (net 1 \"GND\") (net 2 \"W\")");
    for i in 0..16 {
        nets.push_str(&format!(" (net {} \"S{i}\")", i + 3));
    }
    let mut dfn = String::new();
    let mut far = String::new();
    for k in 0..8 {
        let x = -1.4 + 0.4 * k as f64;
        dfn.push_str(&format!("(pad \"{}\" smd rect (at {x:.2} 1.0) (size 0.2 0.6) (layers \"F.Cu\" \"F.Mask\") (net {} \"S{k}\"))\n", k + 1, k + 3));
        dfn.push_str(&format!("(pad \"{}\" smd rect (at {x:.2} -1.0) (size 0.2 0.6) (layers \"F.Cu\" \"F.Mask\") (net {} \"S{}\"))\n", 16 - k, 18 - k, 15 - k));
    }
    for i in 0..16 {
        far.push_str(&format!("(pad \"{}\" smd rect (at {:.2} 0) (size 0.6 0.6) (layers \"F.Cu\" \"F.Mask\") (net {} \"S{i}\"))\n", i + 1, 3.0 + 1.5 * i as f64, i + 3));
    }
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  {nets}
  (gr_rect (start 0 0) (end 30 30) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "DFN16" (layer "F.Cu") (at 15 15) (property "Reference" "U1" (at 0 -2.5) (layer "F.SilkS"))
    {dfn}(pad "17" smd rect (at 0 0) (size 3.0 1.0) (layers "F.Cu" "F.Mask") (net 1 "GND")))
  (footprint "WALL" (layer "F.Cu") (at 15 15) (property "Reference" "J9" (at 0 4) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 1.8) (size 4.0 0.6) (layers "F.Cu" "F.Mask") (net 2 "W"))
    (pad "2" smd rect (at 0 -1.8) (size 4.0 0.6) (layers "F.Cu" "F.Mask") (net 2 "W"))
    (pad "3" smd rect (at -2.2 0) (size 0.6 4.2) (layers "F.Cu" "F.Mask") (net 2 "W"))
    (pad "4" smd rect (at 2.2 0) (size 0.6 4.2) (layers "F.Cu" "F.Mask") (net 2 "W")))
  (footprint "FAR" (layer "F.Cu") (at 0 27) (property "Reference" "J1" (at 15 2) (layer "F.SilkS"))
    {far})
)"#
    );
    let mut b = kicad::parse(&text).unwrap().0;
    (b.rules.clearance, b.rules.hole_clearance, b.rules.hole_to_hole, b.rules.track_width, b.rules.via_dia, b.rules.via_drill) = (0.1, 0.1, 0.2, 0.1, 0.3, 0.15);
    for c in b.classes.iter_mut() {
        (c.clearance, c.track_width, c.via_dia, c.via_drill) = (0.1, 0.1, 0.3, 0.15);
    }
    b
}

#[test]
fn the_row_pads_of_a_hemmed_in_dfn_get_a_via_in_the_pad() {
    let mut b = dfn_board();
    let u1 = b.parts.iter().position(|q| q.refdes == "U1").unwrap();
    let rows: Vec<String> = (0..b.parts[u1].pads.len()).filter(|&d| pcbcraft::link::fine_in_pad(&b, u1, d, RouteParams::default().fanout_pitch)).map(|d| format!("U1.{}", b.parts[u1].pads[d].name)).collect();
    assert_eq!(rows.len(), 16, "the ground pad is not one: {rows:?}");
    let r = route::route(&mut b, &RouteParams { in_pad: rows, ..RouteParams::default() }, &mut |_, _| true);
    assert_eq!(r.in_pad, 16, "{:?}", r.in_pad_missed);
    let check = drc::check(&b);
    assert_eq!(check.count("clearance"), 0, "{:?}", check.violations.iter().find(|v| v.kind == "clearance"));
    let open: Vec<_> = check.unconnected.iter().filter(|u| b.net_name(u.0).starts_with('S')).collect();
    assert!(open.is_empty(), "signals open: {open:?}");
    // Towards one end and the other by turns: two neighbours' vias stand more than the pitch apart.
    let pads = b.abs_pads();
    let mut vias: Vec<_> = pads.iter().filter(|p| p.part == u1 && p.net != 1).filter_map(|p| b.vias.iter().find(|v| p.shape.sdf(v.pos) <= 1e-6).map(|v| v.pos)).collect();
    assert_eq!(vias.len(), 16);
    vias.sort_by(|a, c| (a.y > 15.0).cmp(&(c.y > 15.0)).then(a.x.total_cmp(&c.x)));
    for w in vias.windows(2).filter(|w| (w[0].y > 15.0) == (w[1].y > 15.0)) {
        assert!(w[0].dist(w[1]) > 0.45, "{:?} and {:?}", w[0], w[1]);
    }
}

/// The part off the planner's grid, with balls of 0.225 mm and the hole clearance JLCPCB asks
/// (0.2 mm): a via of 0.25/0.15 in the middle of an inner ball fits (copper 0.1625 mm from the
/// next ball, hole 0.2125), so FLUVA gives the balls named their vias there and not on the grid
/// point nearest the middle, which may stand too near the next ball (GitHub #28).
#[test]
fn a_ball_off_the_grid_gets_its_via_in_the_middle() {
    let (mut b, _) = board_doc_at((11.037, 15.063), 0.225, 0.2);
    let named = vec!["U1.B3".to_string(), "U1.C2".to_string()];
    let p = RouteParams { router: route::RouterKind::Free, in_pad: named.clone(), ..RouteParams::default() };
    let r = route::route(&mut b, &p, &mut |_, _| true);
    eprintln!("missed {:?}", r.in_pad_missed);
    assert!(r.in_pad_missed.is_empty(), "{:?}", r.in_pad_missed);
    let pads = b.abs_pads();
    for w in ["B3", "C2"] {
        let q = pads.iter().find(|q| b.parts[q.part].pads[q.pad].name == w).unwrap();
        assert!(b.vias.iter().any(|v| v.pos.dist(q.shape.c) < 1e-6), "{w}: a via in the middle of the ball");
    }
    let chk = drc::check(&b);
    for k in ["clearance", "via_pad"] {
        assert_eq!(chk.count(k), 0, "{k}");
    }
}

/// FLUVA keeps a via in a named ball that no path came to while the ball's net is open: the via is
/// what reaches the ball later, and a later `--link open` only has to go on from it. The run says
/// so; routed without the fence the via is used (GitHub #28).
#[test]
fn fluva_keeps_the_via_of_a_named_ball_whose_net_stays_open() {
    let mut b = board();
    let net = b.parts[0].pads.iter().find(|d| d.name == "B2").unwrap().net;
    let pads = b.abs_pads();
    let ball = pads.iter().find(|ap| ap.part == 0 && b.parts[0].pads[ap.pad].name == "B2").unwrap().shape.c;
    let tp = pads.iter().find(|ap| ap.part != 0 && ap.net == net).unwrap().shape.c;
    let gnd = b.net_id("GND").unwrap();
    let corner = |i: usize| {
        let t = i as f64 * std::f64::consts::TAU / 16.0;
        pcbcraft::geom::Pt::new(tp.x + 0.5 * t.cos(), tp.y + 0.5 * t.sin())
    };
    for i in 0..16 {
        b.tracks.push(pcbcraft::board::Track { a: corner(i), b: corner(i + 1), width: 0.1, layer: 0, net: gnd, locked: true });
    }
    let p = RouteParams { router: route::RouterKind::Free, in_pad: vec!["U1.B2".into()], ..RouteParams::default() };
    let r = route::route(&mut b, &p, &mut |_, _| true);
    assert!(r.in_pad_missed.is_empty(), "{:?}", r.in_pad_missed);
    // Not on the board as routed: what comes after (the rounds of --learn, the tidying) has the
    // room. It is laid when all else is done.
    let in_ball = |b: &pcbcraft::board::Board| b.vias.iter().any(|v| v.net == net && v.pos.dist(ball) < 1e-6);
    assert!(!in_ball(&b), "the via is laid only at the end");
    let mut said = pcbcraft::link::escape_lines(&p, &r);
    said.extend(pcbcraft::link::lay_kept(&mut b, &r.in_pad_kept, &p));
    let chk = drc::check(&b);
    assert!(chk.airwires.iter().any(|w| w.2 == net), "the fenced net stays open");
    assert!(in_ball(&b), "the via stays in B2");
    // Once there it is not laid twice.
    let n = b.vias.len();
    assert!(pcbcraft::link::lay_kept(&mut b, &r.in_pad_kept, &p).is_empty());
    assert_eq!(b.vias.len(), n);
    assert!(said.iter().any(|l| l.starts_with("  via kept   U1.B2:")), "{said:?}");
    assert!(!said.iter().any(|l| l.starts_with("  taken back")), "{said:?}");
    for k in ["clearance", "via_pad"] {
        assert_eq!(chk.count(k), 0, "{k}");
    }
}

/// The inner signal layers closed to tracks, as `--on F.Cu,B.Cu` or a class kept to the outer
/// layers closes them: a via through them still goes into a named ball. Every ball of the outer
/// ring is named, so no ball is left a way out of its own to hold the room of the next.
#[test]
fn named_balls_get_their_vias_through_layers_closed_to_tracks() {
    let mut b = board();
    let closed = ["In2.Cu", "In3.Cu"].iter().fold(0u32, |m, l| m | 1 << b.layers.iter().position(|x| x == l).unwrap());
    let pt = pcbcraft::geom::Pt::new;
    b.keepouts.push(pcbcraft::board::Keepout { poly: vec![pt(0.0, 0.0), pt(22.0, 0.0), pt(22.0, 30.0), pt(0.0, 30.0)], layers: closed, no_tracks: true, no_vias: false, no_pour: false, no_parts: false });
    let names: Vec<String> = ["A2", "A3", "A5", "B1", "C1", "D1", "E1"].iter().map(|n| format!("U1.{n}")).collect();
    let p = RouteParams { in_pad: names.clone(), ..Default::default() };
    let r = route::route(&mut b, &p, &mut |_, _| true);
    assert!(r.in_pad_missed.is_empty(), "{:?}", r.in_pad_missed);
    assert_eq!(drc::check(&b).count("clearance"), 0);
}

/// A via asked for one link run (`route --link … --on B.Cu --via 0.25/0.15`) is the size of the
/// vias it lays, the one into a named ball too, over the net's class.
#[test]
fn a_link_run_lays_the_via_asked_into_a_named_ball() {
    let mut b = board();
    let net = b.parts[0].pads.iter().find(|d| d.name == "B2").unwrap().net;
    b.classes.push(pcbcraft::board::NetClass { name: "wide".into(), clearance: 0.1, track_width: 0.1, via_dia: 0.45, via_drill: 0.2 });
    if b.net_class.len() <= net {
        b.net_class.resize(net + 1, 0);
    }
    b.net_class[net] = b.classes.len();
    // Its test pad on the bottom, so that the way to it is through a via in the ball.
    let bottom = 1 << b.layers.iter().position(|l| l == "B.Cu").unwrap();
    let tp = b.parts.iter().position(|q| q.refdes.starts_with("TP") && q.pads[0].net == net).unwrap();
    b.parts[tp].pads[0].layers = bottom;
    let p = RouteParams { in_pad: vec!["U1.B2".into()], ..Default::default() };
    // On the bottom only, as --on B.Cu: the ball is reached through its via.
    let fence = pcbcraft::link::fence(&b, &[], Some("B.Cu")).unwrap();
    let ask = pcbcraft::link::Ask { nets: vec![net], fence, via: Some((0.25, 0.15)), ..Default::default() };
    let said = std::cell::RefCell::new(Vec::new());
    pcbcraft::link::run(&mut b, &ask, &p, &|l| said.borrow_mut().push(l));
    let mine: Vec<_> = b.vias.iter().filter(|v| v.net == net).collect();
    assert!(!mine.is_empty(), "{}", said.borrow().join("\n"));
    assert!(mine.iter().all(|v| (v.dia - 0.25).abs() < 1e-9 && (v.drill - 0.15).abs() < 1e-9), "{:?}", mine.iter().map(|v| (v.dia, v.drill)).collect::<Vec<_>>());
    assert_eq!(b.class_of(net).via_dia, 0.45, "the project's class stays as it was");
}

/// A run kept to one layer (`route --link … --on F.Cu`) lays no via into a ball, named or found
/// walled: through layers closed to the net it would lead nowhere and only take the room of others.
#[test]
fn a_run_on_one_layer_lays_no_via_into_a_ball() {
    let mut b = board();
    let net = b.parts[0].pads.iter().find(|d| d.name == "B2").unwrap().net;
    let p = RouteParams { in_pad: vec!["U1.B2".into()], ..Default::default() };
    let fence = pcbcraft::link::fence(&b, &[], Some("F.Cu")).unwrap();
    let ask = pcbcraft::link::Ask { nets: vec![net], fence, ..Default::default() };
    let said = std::cell::RefCell::new(Vec::new());
    pcbcraft::link::run(&mut b, &ask, &p, &|l| said.borrow_mut().push(l));
    let said = said.borrow().join("\n");
    assert!(b.vias.iter().all(|v| v.net != net), "{said}");
    assert!(said.contains("U1.B2") && said.contains("would lead nowhere"), "{said}");
}

/// A ball with a via of its net in it from an earlier run: the run that routes the net again
/// lays no second via on it (a hole drilled twice), and where it goes on by the ball's own layer
/// the old via, left joining nothing on another, is taken up.
#[test]
fn a_via_in_a_ball_from_an_earlier_run_is_not_drilled_again() {
    let mut b = board();
    let ball = b.abs_pads().into_iter().find(|ap| b.parts[ap.part].refdes == "U1" && b.parts[ap.part].pads[ap.pad].name == "B2").unwrap();
    let net = ball.net;
    b.vias.push(pcbcraft::board::Via { pos: ball.shape.c, dia: 0.25, drill: 0.15, net, span: None, locked: false });
    let p = RouteParams { in_pad: vec!["U1.B2".into()], ..Default::default() };
    let ask = pcbcraft::link::Ask { nets: vec![net], ..Default::default() };
    let said = std::cell::RefCell::new(Vec::new());
    pcbcraft::link::run(&mut b, &ask, &p, &|l| said.borrow_mut().push(l));
    let said = said.borrow().join("\n");
    let rep = drc::check(&b);
    assert_eq!(rep.count("hole_to_hole"), 0, "{said}\n{:?}", rep.violations);
    assert!(!rep.violations.iter().any(|v| v.kind == "dangling" && v.what.contains("one layer only")), "{said}\n{:?}", rep.violations);
    assert!(!rep.airwires.iter().any(|w| w.2 == net), "{said}");
}

/// Gives `net` a class of its own whose track is `w` mm wide.
fn widen(b: &mut pcbcraft::board::Board, net: usize, w: f64) {
    b.classes.push(pcbcraft::board::NetClass { name: "supply".into(), clearance: 0.09, track_width: w, via_dia: 0.25, via_drill: 0.15 });
    if b.net_class.len() <= net {
        b.net_class.resize(net + 1, 0);
    }
    b.net_class[net] = b.classes.len();
}

/// A ball named whose class's track is wider than the ball (a supply) still gets its via in the
/// pad: a via needs no room for a track end on the pad.
#[test]
fn a_ball_of_a_wide_class_named_gets_its_via_in_the_pad() {
    let mut b = board();
    let ball = b.abs_pads().into_iter().find(|ap| b.parts[ap.part].refdes == "U1" && b.parts[ap.part].pads[ap.pad].name == "A2").unwrap();
    widen(&mut b, ball.net, 0.3);
    // Its test pad on the bottom, so that the way to it is through a via.
    let bottom = 1 << b.layers.iter().position(|l| l == "B.Cu").unwrap();
    let tp = b.parts.iter().position(|q| q.refdes.starts_with("TP") && q.pads[0].net == ball.net).unwrap();
    b.parts[tp].pads[0].layers = bottom;
    let p = RouteParams { in_pad: vec!["U1.A2".into()], ..Default::default() };
    let r = route::route(&mut b, &p, &mut |_, _| true);
    let mine: Vec<_> = b.vias.iter().filter(|v| v.net == ball.net).map(|v| (v.pos, ball.shape.sdf(v.pos))).collect();
    assert!(mine.iter().any(|v| v.1 <= 0.0), "{mine:?} {:?}", r.in_pad_missed);
    assert_eq!(drc::check(&b).count("clearance"), 0);
}

/// The ground balls of a ground class wider than the balls: the inner ones get their vias in
/// the middle of the ball, not at the end of a neck beside it, and no track at the class's width
/// leaves a ball among the others.
#[test]
fn the_balls_of_a_class_wider_than_them_keep_their_vias_in_the_ball() {
    let mut b = board();
    widen(&mut b, 1, 0.3);
    route::route(&mut b, &RouteParams::default(), &mut |_, _| true);
    let balls: Vec<_> = b.abs_pads().into_iter().filter(|ap| ap.net == 1 && b.parts[ap.part].refdes == "U1").collect();
    let inner: Vec<_> = balls.iter().filter(|ap| (ap.shape.c.x - 11.0).abs() < 0.3 && (ap.shape.c.y - 15.0).abs() < 0.3).collect();
    assert_eq!(inner.len(), 4);
    for ap in &inner {
        assert!(b.vias.iter().any(|v| v.net == 1 && ap.shape.sdf(v.pos) <= 0.0), "a via in the ball at {:?}: {:?}", ap.shape.c, b.vias.iter().filter(|v| v.net == 1).map(|v| v.pos).collect::<Vec<_>>());
    }
    let wide: Vec<_> = b.tracks.iter().filter(|t| t.net == 1 && t.width > 0.2 + 1e-9 && balls.iter().any(|ap| ap.shape.c.dist(t.a) < 1e-6 || ap.shape.c.dist(t.b) < 1e-6)).map(|t| (t.a, t.b, t.width)).collect();
    assert!(wide.is_empty(), "{wide:?}");
    assert_eq!(drc::check(&b).count("clearance"), 0);
}

/// A named ball whose via stands too near a locked track of another net is told how near, and
/// the via that fits there: with that via, the ball gets it.
#[test]
fn a_named_ball_too_near_a_track_is_told_the_via_that_fits() {
    let at = pcbcraft::geom::Pt::new(11.0 + (1.0 - 2.5) * 0.4, 15.0 + (0.0 - 2.5) * 0.4);
    let with = |dia: f64, drill: f64| {
        let mut b = board();
        b.rules.via_dia = dia;
        b.rules.via_drill = drill;
        let other = b.net_id("S2").unwrap();
        b.tracks.push(pcbcraft::board::Track { a: pcbcraft::geom::Pt::new(at.x - 1.0, at.y - 0.3), b: pcbcraft::geom::Pt::new(at.x + 1.0, at.y - 0.3), width: 0.1, layer: 5, net: other, locked: true });
        let p = RouteParams { in_pad: vec!["U1.A2".into()], ..Default::default() };
        route::route(&mut b, &p, &mut |_, _| true).in_pad_missed
    };
    let missed = with(0.35, 0.15);
    assert_eq!(missed.len(), 1, "{missed:?}");
    let why = &missed[0];
    assert!(why.contains("from a track of S2 on B.Cu that stays") && why.contains("fits there"), "{why}");
    // The via it names: "a via of D mm or less, its hole H mm or less, fits there".
    let num = |after: &str| why.rsplit(after).next().and_then(|s| s.split_whitespace().next()).and_then(|s| s.parse::<f64>().ok()).unwrap();
    let (dia, drill) = (num("a via of "), num("its hole "));
    assert!(dia < 0.35 && drill <= 0.15, "{why}");
    let left = with(dia, drill.min(dia - 0.1));
    assert!(left.is_empty(), "the via named fits: {left:?}");
}
