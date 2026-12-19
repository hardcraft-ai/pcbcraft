// SPDX-License-Identifier: Apache-2.0
//! A corridor: the way a bundle of nets is to take across the board, given as a path with a
//! width (`route --link … --corridor X1,Y1,X2,Y2,…`). Whoever looks at the board, a person or
//! an AI, says where the bus goes; the router lays the tracks inside, and the check holds them to
//! the rules as ever.
//!
//! Along the path the bundle is laid here, not by a router: a lane for each net, side by side at
//! the nets' clearance, in the order their pads stand in as seen from the path's end, the corners
//! of the path cut so that no lane turns more than half the path's turn at once, and fanned out
//! towards the pads at each end, to twice that distance at most ([`lanes`]). A
//! router left to it lays one net after the other by its shortest way, and the first takes the
//! inside of the first bend and shuts the others out.
//!
//! The routers join the lanes' ends to the pads. For that the copper of the nets may go in the
//! strip along the path and round their own pads (a box about the nets' pads on each part, so
//! that the pins of a chip can be left before the strip is reached). Both are made of convex
//! pieces, and what bounds their union is given to the routers as thin walls, keep-outs like any
//! other ([`walls`]): nothing in the routers knows of corridors. A pad of the nets that stands
//! away from the strip is walled in with its part and is not reached; it is told.

use crate::board::{Board, Keepout, PadKind, Track, Via, NO_NET};
use crate::geom::{Aabb, Pt};

/// Half the thickness of a wall, mm.
const WALL: f64 = 0.005;
/// Corners of the round joint at each point of the path.
const JOINT: usize = 16;

/// A corridor made ready for a routing.
#[derive(Clone, Debug, Default)]
pub struct Walls {
    /// The walls, as keep-outs for tracks and vias on every layer.
    pub fence: Vec<Keepout>,
    /// The width used, mm.
    pub width: f64,
    /// The length of the path, mm.
    pub length: f64,
    /// Tracks of the nets that fit side by side on one layer.
    pub fits: usize,
    /// Pads of the nets joined to the strip, by part: the reference and how many.
    pub ends: Vec<(String, usize)>,
    /// Pads of the nets that stand away from the strip: walled in, not reached.
    pub away: Vec<String>,
}

/// `--corridor X1,Y1,X2,Y2[,X3,Y3…]`: the points of the path, mm.
pub fn parse(spec: &str) -> Result<Vec<Pt>, String> {
    let odd = || format!("--corridor {spec}: the points of the path as X1,Y1,X2,Y2,… in mm, two points or more");
    let n: Vec<f64> = spec.split([',', ';', ' ']).filter(|w| !w.trim().is_empty()).map(|w| w.trim().parse::<f64>().map_err(|_| odd())).collect::<Result<_, _>>()?;
    if n.len() < 4 || !n.len().is_multiple_of(2) {
        return Err(odd());
    }
    let mut path: Vec<Pt> = n.chunks(2).map(|c| Pt::new(c[0], c[1])).collect();
    path.dedup_by(|a, b| a.dist(*b) < 1e-6);
    if path.len() < 2 {
        return Err(odd());
    }
    Ok(path)
}

/// The width a bundle of these nets takes side by side on one layer, clearances at both sides.
pub fn bundle_width(b: &Board, nets: &[usize]) -> f64 {
    let gap = nets.iter().map(|&n| b.class_of(n).clearance).fold(b.rules.clearance, f64::max);
    nets.iter().map(|&n| b.class_of(n).track_width + gap).sum::<f64>() + gap
}

/// A convex piece, counter-clockwise in the mathematical sense for the sign used here.
fn turned(mut poly: Vec<Pt>) -> Vec<Pt> {
    let area: f64 = (0..poly.len()).map(|i| poly[i].cross(poly[(i + 1) % poly.len()])).sum();
    if area < 0.0 {
        poly.reverse();
    }
    poly
}

/// The part of the segment `a`–`c` that lies inside the convex piece, as a range of 0..1.
fn inside_span(a: Pt, c: Pt, poly: &[Pt]) -> Option<(f64, f64)> {
    let d = c - a;
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for i in 0..poly.len() {
        let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
        let e = q - p;
        let len = e.len().max(1e-12);
        // Inside is to the left of each side, and a hair's breadth in: a side lying along
        // another piece's side is not inside it.
        let (at, by) = (e.cross(a - p) / len - 1e-7, e.cross(d) / len);
        if by.abs() < 1e-12 {
            if at <= 0.0 {
                return None;
            }
        } else if by > 0.0 {
            t0 = t0.max(-at / by);
        } else {
            t1 = t1.min(-at / by);
        }
    }
    (t1 - t0 > 1e-9).then_some((t0, t1))
}

/// Do two convex pieces overlap? (One has a point well inside the other, or their sides cross.)
fn overlap(x: &[Pt], y: &[Pt]) -> bool {
    let crosses = |a: Pt, c: Pt, poly: &[Pt]| inside_span(a, c, poly).is_some();
    (0..x.len()).any(|i| crosses(x[i], x[(i + 1) % x.len()], y)) || (0..y.len()).any(|i| crosses(y[i], y[(i + 1) % y.len()], x))
}

/// The walls of a corridor for `nets` along `path`, `width` mm wide (None: room for the bundle
/// twice over, 1 mm at the least).
pub fn walls(b: &Board, nets: &[usize], path: &[Pt], width: Option<f64>) -> Result<Walls, String> {
    if nets.is_empty() {
        return Err("--corridor: no nets to lead along it (--link NET…, or --pair NET,NET)".into());
    }
    let bundle = bundle_width(b, nets);
    let width = width.unwrap_or_else(|| (2.0 * bundle).max(1.0));
    let widest = nets.iter().map(|&n| b.class_of(n).track_width).fold(0.0, f64::max);
    if width < widest + 2.0 * WALL {
        return Err(format!("--corridor-width {width}: narrower than a track of these nets ({widest} mm)"));
    }
    let h = width / 2.0;
    // The strip: a box along each leg and a round joint at each point.
    let mut pieces: Vec<Vec<Pt>> = Vec::new();
    for w in path.windows(2) {
        let d = w[1] - w[0];
        let n = Pt::new(-d.y, d.x) * (h / d.len());
        pieces.push(turned(vec![w[0] + n, w[1] + n, w[1] - n, w[0] - n]));
    }
    let r = h / (std::f64::consts::PI / JOINT as f64).cos();
    for &p in path {
        pieces.push(turned((0..JOINT).map(|k| p + crate::geom::rot(Pt::new(r, 0.0), 360.0 * k as f64 / JOINT as f64)).collect()));
    }
    let strip = pieces.len();
    // Round the nets' own pads on each part: a box about them, with room to leave them in.
    let room = h.max(1.0);
    let pads = b.abs_pads();
    let mut rooms: Vec<(usize, usize, Vec<String>)> = Vec::new();
    for (pi, part) in b.parts.iter().enumerate() {
        let mine: Vec<&crate::board::AbsPad> = pads.iter().filter(|ap| ap.part == pi && ap.net != NO_NET && ap.kind != PadKind::NpThru && nets.contains(&ap.net)).collect();
        if mine.is_empty() {
            continue;
        }
        let mut bb = Aabb::empty();
        for ap in &mine {
            let s = ap.shape.aabb();
            bb.add(s.lo);
            bb.add(s.hi);
        }
        let bb = bb.grow(room);
        rooms.push((pieces.len(), mine.len(), mine.iter().map(|ap| format!("{}.{}", part.refdes, part.pads[ap.pad].name)).collect()));
        pieces.push(turned(vec![bb.lo, Pt::new(bb.hi.x, bb.lo.y), bb.hi, Pt::new(bb.lo.x, bb.hi.y)]));
    }
    // Which rooms reach the strip, through other rooms too.
    let mut at_strip: Vec<bool> = (0..pieces.len()).map(|i| i < strip).collect();
    loop {
        let more: Vec<usize> = (strip..pieces.len()).filter(|&i| !at_strip[i] && (0..pieces.len()).any(|j| at_strip[j] && overlap(&pieces[i], &pieces[j]))).collect();
        if more.is_empty() {
            break;
        }
        for i in more {
            at_strip[i] = true;
        }
    }
    let mut out = Walls { width, length: path.windows(2).map(|w| w[0].dist(w[1])).sum(), ..Default::default() };
    let gap = nets.iter().map(|&n| b.class_of(n).clearance).fold(b.rules.clearance, f64::max);
    out.fits = (((width - gap) / (widest + gap)).floor().max(0.0)) as usize;
    for (i, count, names) in &rooms {
        if at_strip[*i] {
            let refdes = names[0].rsplit_once('.').map(|x| x.0.to_string()).unwrap_or_default();
            out.ends.push((refdes, *count));
        } else {
            out.away.extend(names.iter().cloned());
        }
    }
    if out.ends.is_empty() {
        return Err("--corridor: the path comes near no pad of these nets: lead it from their pads at one end to their pads at the other".into());
    }
    // The bounds of the union: of each side of each piece, what lies inside no other piece.
    let all = b.all_layers();
    for (i, poly) in pieces.iter().enumerate() {
        for k in 0..poly.len() {
            let (a, c) = (poly[k], poly[(k + 1) % poly.len()]);
            let mut gone: Vec<(f64, f64)> = pieces.iter().enumerate().filter(|(j, _)| *j != i).filter_map(|(_, other)| inside_span(a, c, other)).collect();
            gone.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut from = 0.0;
            let mut kept: Vec<(f64, f64)> = Vec::new();
            for (t0, t1) in gone {
                if t0 > from {
                    kept.push((from, t0));
                }
                from = from.max(t1);
            }
            if from < 1.0 {
                kept.push((from, 1.0));
            }
            let len = a.dist(c);
            for (t0, t1) in kept.into_iter().filter(|(t0, t1)| (t1 - t0) * len > 1e-6) {
                let (s, e) = (a + (c - a) * t0, a + (c - a) * t1);
                let u = (e - s) * (WALL / s.dist(e));
                let n = Pt::new(-u.y, u.x);
                out.fence.push(Keepout { poly: vec![s - u + n, e + u + n, e + u - n, s - u - n], layers: all, no_tracks: true, no_vias: true, no_pour: false, no_parts: false });
            }
        }
    }
    Ok(out)
}

/// Is the point in the corridor: in the strip of `width` along `path`, or within `room` of the
/// box about the pads of `nets` on one of their parts? For whoever checks a result.
pub fn holds(b: &Board, nets: &[usize], path: &[Pt], width: f64, p: Pt) -> bool {
    let h = width / 2.0;
    if path.windows(2).any(|w| crate::geom::dist_pt_seg(p, w[0], w[1]) <= h / (std::f64::consts::PI / JOINT as f64).cos() + 1e-6) {
        return true;
    }
    let room = h.max(1.0);
    let pads = b.abs_pads();
    (0..b.parts.len()).any(|pi| {
        let mut bb = Aabb::empty();
        for ap in pads.iter().filter(|ap| ap.part == pi && ap.net != NO_NET && ap.kind != PadKind::NpThru && nets.contains(&ap.net)) {
            let s = ap.shape.aabb();
            bb.add(s.lo);
            bb.add(s.hi);
        }
        !bb.is_empty() && bb.grow(room + 1e-6).contains(p)
    })
}

/// What a corridor made ready says of itself, a line each.
pub fn lines(w: &Walls, nets: usize, layers: Option<usize>) -> Vec<String> {
    let ends: Vec<String> = w.ends.iter().map(|(r, n)| format!("{r} ({n})")).collect();
    let mut out = vec![format!("corridor   {:.2} mm wide, {:.1} mm long: {} of these nets' tracks fit side by side on a layer; their pads at {}", w.width, w.length, w.fits, ends.join(", "))];
    if let Some(l) = layers.filter(|&l| w.fits * l < nets) {
        out.push(format!("  warning    {nets} nets and room for {} on {l} layer(s): a wider corridor (--corridor-width) or more layers (--on)", w.fits * l));
    }
    if !w.away.is_empty() {
        let few: Vec<&str> = w.away.iter().take(8).map(|s| s.as_str()).collect();
        out.push(format!("  note       {} pad(s) of these nets stand away from the corridor and are left open in this run: {}{} (a pad within the corridor's width of the path is the bundle's; join the others afterwards, pcbcraft route BOARD --link NET)", w.away.len(), few.join(", "), if w.away.len() > 8 { " …" } else { "" }));
    }
    out
}

/// The lanes of a bundle, ready to be laid.
#[derive(Clone, Debug, Default)]
pub struct Bundle {
    /// A lane for each net: straight pieces end to end, from the gate at one end of the path to
    /// the gate at the other.
    pub tracks: Vec<Track>,
    /// The nets from the left of the path to its right, as one goes along it.
    pub order: Vec<usize>,
    /// From the middle of the first lane to the middle of the last, plus half of each: mm.
    pub width: f64,
    /// The length of the middle of the bundle, gate to gate, mm.
    pub length: f64,
    /// How wide the lanes stand at the wider of the two gates, where they fan out to their pads: mm.
    pub gate: f64,
    /// How much of the path's first and last leg goes to coming clear of the pads and fanning in: mm.
    pub ends: [f64; 2],
    /// Nets whose pads at the far end stand in another order than the lanes arrive in.
    pub crossed: Vec<usize>,
    /// Whether the lanes fan out at the start and at the end of the path.
    pub fans: [bool; 2],
}

/// The pad of `net` nearest to `at`, of those a track on `layer` or a via can reach.
fn pad_near(pads: &[crate::board::AbsPad], net: usize, at: Pt) -> Option<&crate::board::AbsPad> {
    pads.iter().filter(|ap| ap.net == net && ap.kind != PadKind::NpThru).min_by(|x, y| x.shape.c.dist(at).total_cmp(&y.shape.c.dist(at)))
}

/// A corridor asked for: the path, its width (None: twice the bundle's), the layers of `--on`
/// (empty: the layer most of the nets' pads are on), and where the bundle changes layer.
#[derive(Clone, Debug, Default)]
pub struct Spec {
    pub path: Vec<Pt>,
    pub width: Option<f64>,
    pub on: Vec<usize>,
    pub change_at: Option<Pt>,
}

/// What [`prepare`] leaves for after the routing.
#[derive(Clone, Debug, Default)]
pub struct Prepared {
    /// The corridor's walls: held while the routing is tidied up after.
    pub walls: Vec<Keepout>,
    /// Pads left outside the corridor on purpose, by net: not links that failed.
    pub away: Vec<(usize, Vec<String>)>,
    /// How wide the corridor is, mm (the width asked, or the one taken when none was).
    pub width: f64,
}

/// A corridor made ready for linking its nets (`route --link … --corridor …`, and the app): the
/// walls go into `ask.fence`, and unless it is a pair the bundle is laid along the path into
/// `ask.lanes` (cut across onto the layers of `on`, or changing layer at `change_at`), with the
/// vias of a change and of fly-by stubs into `ask.vias` and the pads of parts on the way left to
/// the router into `ask.taps`. What it made of it is told line by line through `say`, as the
/// route command prints it.
pub fn prepare(b: &Board, ask: &mut crate::link::Ask, spec: &Spec, say: &mut dyn FnMut(String)) -> Result<Prepared, String> {
    use crate::corridor;
    let path = spec.path.clone();
    let mut away: Vec<(usize, Vec<String>)> = Vec::new();
    let c = corridor::walls(b, &ask.nets, &path, spec.width)?;
    for l in corridor::lines(&c, ask.nets.len(), (!spec.on.is_empty()).then_some(spec.on.len())) {
        say(l);
    }
    if ask.pair.is_none() {
        // The bundle is laid along the path here, the nets' old copper up first; the routing
        // joins its ends to the pads. On the first layer of --on, else on the layer most of
        // the nets' pads are on.
        let named = spec.on.clone();
        let layers = if named.is_empty() {
            let pads = b.abs_pads();
            vec![(0..b.layers.len()).max_by_key(|&l| (pads.iter().filter(|ap| ask.nets.contains(&ap.net) && ap.layers & (1 << l) != 0).count(), std::cmp::Reverse(l))).unwrap_or(0)]
        } else {
            named
        };
        let mut bare = b.clone();
        bare.tracks.retain(|t| t.locked || !ask.nets.contains(&t.net));
        bare.vias.retain(|v| v.locked || !ask.nets.contains(&v.net));
        // A bundle that changes layer at one place: the first layer of --on before it, the
        // second after (PCB-436).
        if let Some(at) = spec.change_at {
            let [first, second] = layers[..] else {
                return Err(format!("--change-at X,Y: --on names the layer before the change and the one after it, as --on F.Cu,B.Cu ({} named)", layers.len()));
            };
            if ask.nets.len() > c.fits {
                return Err(format!("--change-at: {} nets and room for {} side by side in the corridor: a wider corridor, or the bundle cut across onto two layers (--on without --change-at)", ask.nets.len(), c.fits));
            }
            let ch = corridor::change(&bare, &ask.nets, &path, at, (first, second), ask.width, ask.gap, ask.via, c.width)?;
            for l in corridor::change_lines(b, &ch, (first, second)) {
                say(l);
            }
            let mut lanes = ch.before.tracks;
            lanes.extend(ch.tracks);
            lanes.extend(ch.after.tracks);
            (ask.lanes, ask.vias, ask.anew) = (lanes, ch.vias, true);
        } else {
        // More nets than fit side by side on one layer go to the next layers of --on, as
        // many on each as fit, the bundle cut across where the nets stand side by side at
        // the start of the path, so that each layer's part keeps its order (PCB-436).
        let groups = corridor::split(&bare, &ask.nets, &path, c.fits, layers.len());
        // An end in a ball field, where the bundle cannot be led along the path to the balls
        // (a channel without balls it can): it stops at the field's edge (PCB-468).
        let (cut, open, fields) = corridor::out_of_fields(b, &path, 0.8, corridor::bundle_width(b, &ask.nets) / 2.0);
        let mut told = false;
        if groups.len() > 1 {
            let names: Vec<String> = groups.iter().zip(&layers).map(|(g, &l)| format!("{} on {}", g.len(), b.layers[l])).collect();
            say(format!("  layers     {} nets and room for {} side by side on a layer: the bundle is cut in {} across the path, {}", ask.nets.len(), c.fits, groups.len(), names.join(", ")));
        }
        let mut lanes = Vec::new();
        for (nets, &layer) in groups.iter().zip(&layers) {
            // The path is where the bundle should go, the width how far from it it may: a lane
            // that would run into other copper moves its leg aside inside the strip.
            let (bundle, way, aside) = match corridor::fit(&bare, nets, &path, layer, ask.width, ask.gap, c.width) {
                Err(e) if e.contains("the way is not free") && !fields.is_empty() => {
                    if !told {
                        for (part, at) in &fields {
                            say(format!("  field      the path ends in {part}'s ball field, where the bundle finds no free way to the balls: it ends at the field's edge, at {:.2},{:.2}, and the routing takes each line from there to its ball", at.x, at.y));
                        }
                        told = true;
                    }
                    corridor::fit_open(&bare, nets, &cut, layer, ask.width, ask.gap, c.width, open)?
                }
                other => other?,
            };
            if bundle.gate > c.width + 1e-9 {
                return Err(format!("--corridor-width {}: the bundle is {:.2} mm across and {:.2} mm where it fans out to its pads at the ends; left out, the width is twice the bundle's with its clearances", c.width, bundle.width, bundle.gate));
            }
            if aside > 0.0 {
                say(format!("  fitted     the legs of the path moved aside by up to {aside:.2} mm inside the corridor, to meet the middle of the pads at its ends and to clear other nets' copper: {}", way.iter().map(|p| format!("{:.2},{:.2}", p.x, p.y)).collect::<Vec<_>>().join(",")));
            }
            for l in corridor::bundle_lines(b, &bundle, layer) {
                say(l);
            }
            bare.tracks.extend(bundle.tracks.iter().cloned());
            lanes.extend(bundle.tracks);
        }
        (ask.lanes, ask.anew) = (lanes, true);
        }
    }
    // A pad left outside the corridor on purpose is not a link that failed.
    for name in &c.away {
        let net = b.parts.iter().flat_map(|part| part.pads.iter().map(move |pad| (part, pad))).find(|(part, pad)| format!("{}.{}", part.refdes, pad.name) == *name).map(|x| x.1.net);
        if let Some(n) = net {
            match away.iter_mut().find(|x| x.0 == n) {
                Some(x) => x.1.push(name.clone()),
                None => away.push((n, vec![name.clone()])),
            }
        }
    }
    // Fly-by: the parts the bundle passes get their pads joined to the lanes once it is laid
    // from end to end (PCB-437).
    if ask.pair.is_none() {
        let parts = corridor::taps(b, &ask.nets, &path, &c.away);
        let mut bare = b.clone();
        bare.tracks.retain(|t| t.locked || !ask.nets.contains(&t.net));
        bare.vias.retain(|v| v.locked || !ask.nets.contains(&v.net));
        for q in parts {
            // On the layer most of the lanes by the part are on.
            let Some(layer) = (0..b.layers.len()).max_by_key(|&l| ask.lanes.iter().filter(|t| t.layer == l).count()) else { continue };
            let t = corridor::tap(&bare, &mut ask.lanes, &ask.nets, q, layer, ask.width, ask.gap, ask.via);
            let pads = b.parts[q].pads.iter().filter(|p| ask.nets.contains(&p.net)).count();
            say(format!("  fly-by     {} on the way: {} of its {} pad(s) a via on the lane across and a stub, {:.1} mm at most{}{}",
                b.parts[q].refdes,
                t.stubs.len(),
                pads,
                t.longest,
                if t.spread { "; the lanes spread out by it to make room for the vias" } else { "" },
                if t.left.is_empty() { String::new() } else { format!("; {} left to the router after the bundle", t.left.len()) }
            ));
            ask.lanes.extend(t.stubs);
            ask.vias.extend(t.vias);
            ask.taps.extend(t.left);
        }
    }
    let walls = c.fence.clone();
    ask.fence.extend(c.fence);
    Ok(Prepared { walls, away, width: c.width })
}

/// The parts a bundle passes on its way (fly-by, PCB-437): those with pads of the nets, other than
/// the parts at the two ends of the path (those of each net's pad nearest each end), and not only
/// with pads left away from the corridor (`away`, as REF.PAD).
pub fn taps(b: &Board, nets: &[usize], path: &[Pt], away: &[String]) -> Vec<usize> {
    if path.len() < 2 {
        return Vec::new();
    }
    let pads = b.abs_pads();
    let mut ends: Vec<usize> = Vec::new();
    for at in [path[0], path[path.len() - 1]] {
        ends.extend(nets.iter().filter_map(|&n| pad_near(&pads, n, at)).map(|ap| ap.part));
    }
    let mut out: Vec<usize> = Vec::new();
    for ap in pads.iter().filter(|ap| nets.contains(&ap.net) && ap.kind != PadKind::NpThru && !ends.contains(&ap.part)) {
        let name = format!("{}.{}", b.parts[ap.part].refdes, b.parts[ap.part].pads[ap.pad].name);
        if !away.contains(&name) && !out.contains(&ap.part) {
            out.push(ap.part);
        }
    }
    // In the order the bundle comes to them.
    let along = |q: usize| -> f64 {
        let c = b.parts[q].pos;
        let mut run = 0.0;
        let mut best = (f64::INFINITY, 0.0);
        for w in path.windows(2) {
            let len = w[0].dist(w[1]);
            let d = (w[1] - w[0]) * (1.0 / len.max(1e-12));
            let t = (c - w[0]).dot(d).clamp(0.0, len);
            let dist = (w[0] + d * t).dist(c);
            if dist < best.0 {
                best = (dist, run + t);
            }
            run += len;
        }
        best.1
    };
    out.sort_by(|&x, &y| along(x).total_cmp(&along(y)));
    out
}

/// What [`tap`] laid at a part the bundle passes.
#[derive(Clone, Debug, Default)]
pub struct Tapped {
    /// The stubs from the vias to the pads.
    pub stubs: Vec<Track>,
    pub vias: Vec<Via>,
    /// Pads of the part it laid no stub to, (part, pad): the router's to join.
    pub left: Vec<(usize, usize)>,
    /// The longest stub, mm.
    pub longest: f64,
    /// Whether the lanes were spread out under the part to make room for the vias.
    pub spread: bool,
}

/// Fly-by at part `q` (PCB-437): where the bundle runs straight past the part on `layer`, its
/// lanes are spread out there far enough apart for a via on each between its neighbours, and each
/// pad of the nets on the part gets a via on its own lane right across from it and a straight
/// stub from there to the pad on a layer of the pad's. `board` is the board without the lanes;
/// `lanes` are changed where they are spread. A stub or via that would come too near anything is
/// not laid, and its pad is left to the router.
#[allow(clippy::too_many_arguments)]
pub fn tap(board: &Board, lanes: &mut Vec<Track>, nets: &[usize], q: usize, layer: usize, track: Option<f64>, gap: Option<f64>, via: Option<(f64, f64)>) -> Tapped {
    use crate::geom::dist_pt_seg;
    let pads = board.abs_pads();
    let mine: Vec<&crate::board::AbsPad> = pads.iter().filter(|ap| ap.part == q && nets.contains(&ap.net) && ap.kind != PadKind::NpThru).collect();
    let mut out = Tapped { left: mine.iter().map(|ap| (ap.part, ap.pad)).collect(), ..Default::default() };
    if mine.is_empty() {
        return out;
    }
    let gap = gap.unwrap_or_else(|| nets.iter().map(|&n| board.class_of(n).clearance).fold(board.rules.clearance, f64::max));
    let w_of = |n: usize| track.unwrap_or_else(|| board.class_of(n).track_width);
    let (dia, drill) = via.unwrap_or_else(|| nets.iter().map(|&n| (board.class_of(n).via_dia, board.class_of(n).via_drill)).fold((0.0, 0.0), |m, v| (m.0.max(v.0), m.1.max(v.1))));
    let wmax = nets.iter().map(|&n| w_of(n)).fold(0.0, f64::max);
    let pitch = wmax + gap;
    let r = dia / 2.0 + wmax / 2.0 + gap;
    let centre = mine.iter().fold(Pt::new(0.0, 0.0), |m, ap| m + ap.shape.c) * (1.0 / mine.len() as f64);
    // Each net's lane piece by the part: on the layer, the nearest to the middle of the part's pads.
    let piece = |n: usize| lanes.iter().enumerate().filter(|(_, t)| t.net == n && t.layer == layer && t.a.dist(t.b) > 1e-6).min_by(|x, y| dist_pt_seg(centre, x.1.a, x.1.b).total_cmp(&dist_pt_seg(centre, y.1.a, y.1.b))).map(|x| x.0);
    let Some(first) = mine.iter().find_map(|ap| piece(ap.net)) else { return out };
    let unit = |d: Pt| d * (1.0 / d.len().max(1e-12));
    let d = unit(lanes[first].b - lanes[first].a);
    let left = Pt::new(-d.y, d.x);
    let o = lanes[first].a;
    let at = |p: Pt| ((p - o).dot(d), (p - o).dot(left));
    // The lanes running along beside the part: every net's, so that the others are spread too.
    let mut beside: Vec<(usize, usize, f64)> = Vec::new();
    for &n in nets {
        if let Some(i) = piece(n) {
            let t = &lanes[i];
            if unit(t.b - t.a).cross(d).abs() < 1e-3 && (at(t.a).1 - at(t.b).1).abs() < 1e-6 {
                beside.push((n, i, at(t.a).1));
            }
        }
    }
    let us: Vec<f64> = mine.iter().map(|ap| at(ap.shape.c).0).collect();
    let (umin, umax) = (us.iter().copied().fold(f64::INFINITY, f64::min), us.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    beside.sort_by(|x, y| y.2.total_cmp(&x.2));
    let from: Vec<f64> = beside.iter().map(|x| x.2).collect();
    let m = from.len();
    let tight = from.windows(2).any(|w| w[0] - w[1] < r - 1e-6);
    let to: Vec<f64> = if tight {
        let mid = (from[0] + from[m - 1]) / 2.0;
        (0..m).map(|k| mid + ((m - 1) as f64 / 2.0 - k as f64) * r).collect()
    } else {
        from.clone()
    };
    let s = steps(&from, &to, pitch);
    let jog = (0..m).map(|k| s[k] + (to[k] - from[k]).abs()).fold(0.0, f64::max);
    let (ua, ub) = (umin - r - jog, umax + r + jog);
    let faults = |x: &Board| -> usize { crate::drc::check(x).violations.iter().filter(|v| crate::drc::is_fault(v.kind)).count() };
    let mut spread = lanes.clone();
    if tight {
        // Each lane piece must run past the whole stretch, the jogs at its ends included.
        let covers = beside.iter().all(|&(_, i, _)| {
            let (x, y) = (at(lanes[i].a).0, at(lanes[i].b).0);
            x.min(y) <= ua - 0.01 && x.max(y) >= ub + 0.01
        });
        if !covers {
            return out;
        }
        let world = |u: f64, v: f64| o + d * u + left * v;
        let mut gone: Vec<usize> = Vec::new();
        for (k, &(n, i, v)) in beside.iter().enumerate() {
            let t = &lanes[i];
            let (lo, hi) = if at(t.a).0 <= at(t.b).0 { (t.a, t.b) } else { (t.b, t.a) };
            let dv = (to[k] - v).abs();
            let pts = [lo, world(ua + s[k], v), world(ua + s[k] + dv, to[k]), world(ub - s[k] - dv, to[k]), world(ub - s[k], v), hi];
            for w in pts.windows(2).filter(|w| w[0].dist(w[1]) > 1e-6) {
                spread.push(Track { a: w[0], b: w[1], width: t.width, layer, net: n, locked: false });
            }
            gone.push(i);
        }
        let mut k = 0;
        spread.retain(|_| {
            k += 1;
            !gone.contains(&(k - 1))
        });
    }
    let mut test = board.clone();
    test.tracks.extend(lanes.iter().cloned());
    let was = faults(&test);
    let mut test = board.clone();
    test.tracks.extend(spread.iter().cloned());
    if faults(&test) > was {
        return out;
    }
    let mut now = was;
    // A via on each pad's lane across from it, a stub to the pad.
    for ap in &mine {
        let Some(k) = beside.iter().position(|x| x.0 == ap.net) else { continue };
        let Some(sl) = (0..board.layers.len()).find(|&l| l != layer && ap.layers & (1 << l) != 0) else { continue };
        let (u, _) = at(ap.shape.c);
        let pos = o + d * u + left * to[k];
        let stub = Track { a: pos, b: ap.shape.c, width: w_of(ap.net), layer: sl, net: ap.net, locked: false };
        let v = Via { pos, dia, drill, net: ap.net, span: None, locked: false };
        test.tracks.push(stub.clone());
        test.vias.push(v.clone());
        let f = faults(&test);
        if f > now {
            test.tracks.pop();
            test.vias.pop();
            continue;
        }
        now = f;
        out.longest = out.longest.max(stub.a.dist(stub.b));
        out.stubs.push(stub);
        out.vias.push(v);
        out.left.retain(|&x| x != (ap.part, ap.pad));
    }
    if !out.stubs.is_empty() {
        out.spread = tight;
        *lanes = spread;
    }
    out
}

/// The nets of a bundle cut across into `layers` groups, one for each layer, where `fits` of
/// them fit side by side on a layer: as many in each as can be shared out evenly, the nets taken
/// in the order their pads stand across the path at its start, so that no group's lanes cross
/// another's. All the nets in one group where they fit on one layer, or there is one layer.
pub fn split(b: &Board, nets: &[usize], path: &[Pt], fits: usize, layers: usize) -> Vec<Vec<usize>> {
    if layers <= 1 || nets.len() <= fits.max(1) || path.len() < 2 {
        return vec![nets.to_vec()];
    }
    let pads = b.abs_pads();
    let d = path[1] - path[0];
    let left = Pt::new(-d.y, d.x);
    let mut seated: Vec<(f64, usize)> = nets.iter().map(|&n| (pad_near(&pads, n, path[0]).map_or(0.0, |ap| (ap.shape.c - path[0]).dot(left)), n)).collect();
    seated.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
    let each = nets.len().div_ceil(layers);
    seated.chunks(each).map(|c| c.iter().map(|x| x.1).collect()).collect()
}

/// The lanes for `nets` along `path` on `layer`, `gap` mm between them (None: the largest
/// clearance of their classes), each as wide as its class's track (or `track`). The board is to
/// be without the nets' own copper. Refused, with the reason, where the path turns too sharply
/// for the bundle or something stands in its way.
fn lay(b: &Board, nets: &[usize], path: &[Pt], layer: usize, track: Option<f64>, gap: Option<f64>, open: [bool; 2]) -> Result<Bundle, String> {
    lay_to(b, nets, path, layer, track, gap, false, [true, true], open)
}

/// [`lay`], and with `into` a lane whose end stands in line with its pad goes on straight into it.
/// An end that is `open` has no pads: the lanes stop there side by side, where the bundle goes
/// on on another layer ([`change`]), and their order is taken from the other end.
#[allow(clippy::too_many_arguments)]
fn lay_to(b: &Board, nets: &[usize], path: &[Pt], layer: usize, track: Option<f64>, gap: Option<f64>, into: bool, fans: [bool; 2], open: [bool; 2]) -> Result<Bundle, String> {
    let fans = [fans[0] && !open[0], fans[1] && !open[1]];
    if nets.is_empty() || path.len() < 2 {
        return Err("--corridor: nets and a path of two points or more".into());
    }
    let pads = b.abs_pads();
    let gap = gap.unwrap_or_else(|| nets.iter().map(|&n| b.class_of(n).clearance).fold(b.rules.clearance, f64::max));
    let width_of = |n: usize| track.unwrap_or_else(|| b.class_of(n).track_width);
    let left = |d: Pt| Pt::new(-d.y, d.x);
    let unit = |d: Pt| d * (1.0 / d.len());
    let (d0, d1) = (unit(path[1] - path[0]), unit(path[path.len() - 1] - path[path.len() - 2]));
    let (start, end) = (path[0], path[path.len() - 1]);
    // As wide as the lanes with the gaps between them, whatever their order.
    let width = nets.iter().map(|&n| width_of(n)).sum::<f64>() + gap * (nets.len() - 1) as f64;
    // The gates: each end of the path drawn in until the lanes begin clear of the pads they are
    // for, with room to fan in from pads that stand wider than the bundle.
    let drawn = |from: Pt, d: Pt| -> (f64, f64) {
        let mine: Vec<Pt> = nets.iter().filter_map(|&n| pad_near(&pads, n, from)).map(|ap| ap.shape.c).collect();
        let reach = pads.iter().filter(|ap| nets.contains(&ap.net) && mine.iter().any(|c| c.dist(ap.shape.c) < 1e-9)).map(|ap| (ap.shape.c - from).dot(d) + ap.shape.hx.max(ap.shape.hy)).fold(f64::NEG_INFINITY, f64::max);
        let across: Vec<f64> = mine.iter().map(|c| (*c - from).dot(left(d))).collect();
        let spread = across.iter().copied().fold(f64::NEG_INFINITY, f64::max) - across.iter().copied().fold(f64::INFINITY, f64::min);
        let room = ((spread - 2.0 * width) / 2.0 + 0.5).max(1.0);
        ((reach + room).max(0.0), spread)
    };
    let ((in0, spread0), (in1, spread1)) = (if open[0] { (0.0, 0.0) } else { drawn(start, d0) }, if open[1] { (0.0, 0.0) } else { drawn(end, d1 * -1.0) });
    // The order: where each net comes to the gate by the shortest way from its pad that keeps
    // clear of every other pad and copper ([`escape`]), from left to right across the path.
    // Shortest ways to one line need not cross, so an order taken from them can be laid on one
    // layer: out of a ball field between the balls, from rows one behind the other in between
    // the pads of the row before. Where no such way is found, the pad's own place across the
    // path stands in. Of two that come to the same place, the angle from the gate tells which
    // goes round the other.
    // How far to the left a net comes to the gate, the angle its pad is seen at, and its way out.
    type Seat = (f64, f64, Option<Way>, Pt, bool);
    let mut seen: Vec<(usize, Seat, Seat)> = Vec::new();
    let (g0, g1) = (start + d0 * in0, end - d1 * in1);
    // How far to either side of its middle a gate takes the lanes in: the bundle, fanned out
    // where it is.
    let span = |spread: f64, fan: bool| {
        let half = width / 2.0;
        let f = if fan && half > 1e-9 { (spread / width).clamp(1.0, 2.0) } else { 1.0 };
        half * f + 0.05
    };
    let (s0, s1) = (span(spread0, fans[0]), span(spread1, fans[1]));
    let mut ends = Vec::new();
    for &n in nets {
        let (Some(a), Some(z)) = (pad_near(&pads, n, start), pad_near(&pads, n, end)) else { return Err(format!("--corridor: {} has no pad", b.net_name(n))) };
        ends.push((n, a, z));
    }
    let firsts: Vec<(usize, &crate::board::AbsPad)> = ends.iter().map(|&(n, a, _)| (n, a)).collect();
    let lasts: Vec<(usize, &crate::board::AbsPad)> = ends.iter().map(|&(n, _, z)| (n, z)).collect();
    let mut ways0 = if open[0] { vec![None; nets.len()] } else { escapes(b, &pads, &firsts, layer, &width_of, (g0, s0), d0) };
    let mut ways1 = if open[1] { vec![None; nets.len()] } else { escapes(b, &pads, &lasts, layer, &width_of, (g1, s1), d1 * -1.0) };
    for (k, &(n, a, z)) in ends.iter().enumerate() {
        let (ra, rz) = (a.shape.c - g0, z.shape.c - g1);
        let um = |v: f64| (v * 1e3).round() / 1e3;
        let wa = ways0[k].take();
        let wz = ways1[k].take();
        let la = wa.as_ref().map_or(ra.dot(left(d0)), |x| x.at);
        let lz = wz.as_ref().map_or(rz.dot(left(d1)), |x| -x.at);
        seen.push((n, (um(la), ra.dot(left(d0)).atan2(-ra.dot(d0)), wa, left(d0), false), (um(lz), rz.dot(left(d1)).atan2(rz.dot(d1)), wz, left(d1) * -1.0, true)));
    }
    // Ways out to the same place are told apart where they meet; the far end's measure runs the
    // other way across its gate, so what is left there comes out right of it here.
    let by = |x: &Seat, y: &Seat| {
        let ways = match (&x.2, &y.2) {
            (Some(a), Some(c)) => lefter(a, c, x.3),
            _ => None,
        };
        match ways {
            Some(o) if (x.0 - y.0).abs() <= 0.06 => {
                if x.4 {
                    o.reverse()
                } else {
                    o
                }
            }
            _ => x.0.total_cmp(&y.0).then(x.1.total_cmp(&y.1)),
        }
    };
    // Without pads at the start, the order is the far end's.
    seen.sort_by(|x, y| if open[0] { by(&x.2, &y.2) } else { by(&x.1, &y.1) }.then(x.0.cmp(&y.0)));
    let order: Vec<usize> = seen.iter().map(|x| x.0).collect();
    let crossed: Vec<usize> = if open[0] || open[1] { Vec::new() } else { seen.windows(2).filter(|w| by(&w[0].2, &w[1].2).is_gt()).flat_map(|w| [w[0].0, w[1].0]).collect() };
    // Where each lane runs: so far from the middle of the bundle, to the left.
    let mut at = vec![0.0; order.len()];
    for k in 1..order.len() {
        at[k] = at[k - 1] + width_of(order[k - 1]) / 2.0 + gap + width_of(order[k]) / 2.0;
    }
    let mid = at[order.len() - 1] / 2.0;
    // At each gate the lanes stand as far apart as the pads they are for, up to twice the
    // bundle's own pitch, and come together over a fan: a short piece straight in, then at 45
    // degrees to the lane. Pads at the bundle's pitch or closer are met without one.
    let stub = nets.iter().map(|&n| width_of(n)).fold(0.0, f64::max) + gap;
    let wider = |spread: f64| if mid > 1e-9 { (spread / (2.0 * mid)).clamp(1.0, 2.0) } else { 1.0 };
    // Without a fan at an end (`fans`), the lanes meet their pads at the bundle's own pitch: in a
    // ball field, between rows no wider than the bundle.
    let (f0, f1) = (if fans[0] { wider(spread0) } else { 1.0 }, if fans[1] { wider(spread1) } else { 1.0 });
    // Slanted pieces that begin in one line lie closer than the lanes they come from by the
    // square root of two: where the gate is not that much wider than the bundle, each begins
    // later the farther out its lane is, and they keep the lanes' own distance.
    let later = |f: f64| if f > 1.0 + 1e-9 { (1.4143 - f).max(0.0) } else { 0.0 };
    let (s0, s1) = (later(f0), later(f1));
    let (fan0, fan1) = (stub + (s0 + f0 - 1.0) * mid, stub + (s1 + f1 - 1.0) * mid);
    // The middle line: the path between the gates, every turn cut into two of half the angle.
    let mut line: Vec<Pt> = vec![start + d0 * in0];
    let n = path.len();
    for i in 1..n - 1 {
        let (a, c) = (unit(path[i] - path[i - 1]), unit(path[i + 1] - path[i]));
        if a.cross(c).abs() < 0.02 && a.dot(c) > 0.0 {
            continue;
        }
        if a.dot(c) < -0.5 {
            return Err(format!("--corridor: the path turns back on itself at ({:.2}, {:.2}): a bundle takes turns of up to 120 degrees, lead it round in two", path[i].x, path[i].y));
        }
        // Less than half of each leg, so that a piece of it is left between two turns.
        let room_in = (path[i].dist(path[i - 1]) - if i == 1 { in0 + fan0 } else { 0.0 }) * 0.45;
        let room_out = (path[i].dist(path[i + 1]) - if i == n - 2 { in1 + fan1 } else { 0.0 }) * 0.45;
        let cut = width.max(1.0).min(room_in).min(room_out);
        if cut < 0.05 {
            return Err(format!("--corridor: no room to turn at ({:.2}, {:.2}): the legs of the path there are too short", path[i].x, path[i].y));
        }
        line.push(path[i] - a * cut);
        line.push(path[i] + c * cut);
    }
    line.push(end - d1 * in1);
    let short = if line.len() == 2 { (line[1] - line[0]).dot(d0) < fan0 + fan1 + 0.05 } else { (line[1] - line[0]).dot(d0) < fan0 + 0.05 || (line[line.len() - 1] - line[line.len() - 2]).dot(d1) < fan1 + 0.05 };
    if short {
        return Err(format!(
            "--corridor: the first or the last leg of the path is too short for a bundle {width:.2} mm wide: {:.1} mm at the one end and {:.1} mm at the other go to coming clear of the pads and fanning in. Start it farther from the pads or make those legs longer",
            in0 + fan0,
            in1 + fan1
        ));
    }
    let dirs: Vec<Pt> = line.windows(2).map(|w| unit(w[1] - w[0])).collect();
    let gate = f0.max(f1) * at[order.len() - 1] + nets.iter().map(|&n| width_of(n)).fold(0.0, f64::max);
    let mut out = Bundle { order: order.clone(), width, gate, ends: [in0 + fan0, in1 + fan1], length: line.windows(2).map(|w| w[0].dist(w[1])).sum(), crossed, fans, tracks: Vec::new() };
    for (k, &net) in order.iter().enumerate() {
        let o = at[k] - mid;
        let pts: Vec<Pt> = (0..line.len())
            .map(|i| {
                if i == 0 {
                    line[0] + left(dirs[0]) * o
                } else if i == line.len() - 1 {
                    line[i] + left(dirs[i - 1]) * o
                } else {
                    // Where the two shifted legs meet.
                    let (na, nc) = (left(dirs[i - 1]), left(dirs[i]));
                    line[i] + (na + nc) * (o / (1.0 + na.dot(nc)))
                }
            })
            .collect();
        // The lane proper begins where its fan ends.
        let mut pts = pts;
        let last = pts.len() - 1;
        let (g0, g1) = (pts[0], pts[last]);
        let (stub0, stub1) = (stub + s0 * o.abs(), stub + s1 * o.abs());
        pts[0] = g0 + dirs[0] * (stub0 + (f0 - 1.0) * o.abs());
        pts[last] = g1 - dirs[last - 1] * (stub1 + (f1 - 1.0) * o.abs());
        for (i, w) in pts.windows(2).enumerate() {
            if (w[1] - w[0]).dot(dirs[i]) < 0.05 {
                return Err(format!("--corridor: the path turns too sharply near ({:.2}, {:.2}) for a bundle {width:.2} mm wide: longer legs there, or a gentler turn", line[i].x, line[i].y));
            }
        }
        // From the gate: straight in, then across to the lane; and the same out at the far end.
        let (out0, out1) = (g0 + left(dirs[0]) * ((f0 - 1.0) * o), g1 + left(dirs[last - 1]) * ((f1 - 1.0) * o));
        let mut whole = vec![out0, out0 + dirs[0] * stub0];
        whole.extend(pts);
        whole.extend([out1 - dirs[last - 1] * stub1, out1]);
        // A lane in line with its pad goes on into it: the router has nothing left to do there,
        // and a pad row off its grid is met without a jog.
        if into {
            let on = |at: Pt, ahead: Pt| pad_near(&pads, net, at).filter(|ap| ap.layers & (1 << layer) != 0).map(|ap| ap.shape.c).filter(|c| (*c - at).cross(ahead).abs() < 0.01 && (*c - at).dot(ahead) > 0.0);
            if let Some(c) = on(out0, dirs[0] * -1.0).filter(|_| !open[0]) {
                whole.insert(0, c);
            }
            if let Some(c) = on(out1, dirs[last - 1]).filter(|_| !open[1]) {
                whole.push(c);
            }
        }
        whole.dedup_by(|x, y| x.dist(*y) < 1e-6);
        for w in whole.windows(2) {
            out.tracks.push(Track { a: w[0], b: w[1], width: width_of(net), layer, net, locked: false });
        }
    }
    // Nothing may stand in the lanes' way.
    Ok(out)
}

/// The nets, the gate, its width and way out, and the layer of a set of [`escapes`].
type EscapeKey = (Vec<usize>, i64, i64, i64, i64, usize);

thread_local! {
    /// Ways out already found while one bundle is fitted: (net, gate, way out, layer) to where
    /// across the gate the net came, so that a path tried many times over is not searched again.
    static ESCAPES: std::cell::RefCell<Option<std::collections::HashMap<EscapeKey, Vec<Option<Way>>>>> = const { std::cell::RefCell::new(None) };
}

/// A way out of a pad to a gate: where across the gate it comes (to the left of the way out),
/// and the points it goes by, from the pad to the gate.
#[derive(Clone)]
struct Way {
    at: f64,
    points: Vec<Pt>,
}

/// Of two ways out to one gate (`left`: to the left across it), whether `a` comes farther to
/// the left than `b`. Where they come to the same place they ran together the last part of the
/// way: the one that came into the other from its left stays to the left.
fn lefter(a: &Way, b: &Way, left: Pt) -> Option<std::cmp::Ordering> {
    if (a.at - b.at).abs() > 0.06 {
        return Some(a.at.total_cmp(&b.at));
    }
    let near = |p: Pt, w: &[Pt]| w.iter().any(|q| q.dist(p) < 0.15);
    let off = |x: &[Pt], y: &[Pt]| x.iter().rposition(|p| !near(*p, y));
    let (Some(i), Some(j)) = (off(&a.points, &b.points), off(&b.points, &a.points)) else { return None };
    // Where they meet, and the way on from there.
    let m = a.points[(i + 1).min(a.points.len() - 1)];
    let ahead = a.points[a.points.len() - 1] - m;
    let side = if ahead.len() > 1e-9 { Pt::new(-ahead.y, ahead.x) * (1.0 / ahead.len()) } else { left };
    let (sa, sb) = ((a.points[i] - m).dot(side), (b.points[j] - m).dot(side));
    if (sa - sb).abs() < 1e-9 {
        return None;
    }
    // `side` turns with the way; across the gate, left is `left`.
    let same = side.dot(left) >= 0.0;
    Some(if same { sa.total_cmp(&sb) } else { sb.total_cmp(&sa) })
}

/// Runs `f` with the ways out remembered for the time of it (the outermost call keeps them).
fn remembering<T>(f: impl FnOnce() -> T) -> T {
    let outer = ESCAPES.with(|e| {
        let mut e = e.borrow_mut();
        let outer = e.is_none();
        if outer {
            *e = Some(Default::default());
        }
        outer
    });
    let out = f();
    if outer {
        ESCAPES.with(|e| *e.borrow_mut() = None);
    }
    out
}

/// Where across the gate a track of `net`, `w` mm wide, comes by the shortest way from its pad
/// `from` on `layer`, past every other pad and other nets' copper at their clearances: the
/// distance to the left of the middle of the gate, a line `span` mm to either side of `gate`
/// across the way `out` (left as one looks along `out`). A search on a fine raster round the pad and the gate. None when there is no way.
fn escapes(b: &Board, pads: &[crate::board::AbsPad], ends: &[(usize, &crate::board::AbsPad)], layer: usize, width_of: &dyn Fn(usize) -> f64, (gate, span): (Pt, f64), out: Pt) -> Vec<Option<Way>> {
    let nets: Vec<usize> = ends.iter().map(|e| e.0).collect();
    let key = (nets, (gate.x * 4.0).round() as i64, (gate.y * 4.0).round() as i64, (out.x * 100.0).round() as i64 * 1000 + (span * 10.0).round() as i64, (out.y * 100.0).round() as i64, layer);
    if let Some(known) = ESCAPES.with(|e| e.borrow().as_ref().and_then(|m| m.get(&key).cloned())) {
        return known;
    }
    // The pads nearest the gate find their way first; each way after them keeps clear of those
    // found before it. Ways laid so cannot cross, and where they come to the gate is the order.
    // The gate is taken wider than the bundle, so that every way finds room on it.
    let mut by_near: Vec<usize> = (0..ends.len()).collect();
    let near = |k: usize| -(ends[k].1.shape.c - gate).dot(out);
    by_near.sort_by(|&x, &y| near(x).total_cmp(&near(y)).then(x.cmp(&y)));
    let mut found: Vec<Option<Way>> = vec![None; ends.len()];
    let mut taken: Vec<(usize, f64, Vec<Pt>)> = Vec::new();
    for k in by_near {
        let (net, from) = ends[k];
        let w = width_of(net);
        found[k] = escape(b, pads, net, from, layer, w, (gate, span * 1.5 + 0.5), out, &taken);
        if let Some(way) = &found[k] {
            taken.push((net, w, way.points.clone()));
        }
    }
    ESCAPES.with(|e| {
        if let Some(m) = e.borrow_mut().as_mut() {
            m.insert(key, found.clone());
        }
    });
    found
}

/// Tracks that lead the lanes of `x` on from where they stop at one end of the path (`last`:
/// the end, else the start) to their pads near `at`, clear of the copper `laid` already: one
/// lane after another, each clear of those before it, so that none crosses another. Tried from
/// either side of the bundle and from the nearest and the farthest pad; a lane that finds no way
/// goes first in the next try. The shortest set that leads them all, or None.
#[allow(clippy::too_many_arguments)]
fn lead(b: &Board, pads: &[crate::board::AbsPad], x: &Bundle, laid: &[Track], layer: usize, at: Pt, last: bool) -> Option<Vec<Track>> {
    let lanes: Vec<(usize, f64, Vec<Pt>)> = laid.iter().map(|t| (t.net, t.width, vec![t.a, t.b])).collect();
    let mut best: Option<(f64, Vec<Track>)> = None;
    let far = |n: usize| {
        let mine: Vec<&Track> = x.tracks.iter().filter(|t| t.net == n).collect();
        let from = if last { mine.last().map(|t| t.b) } else { mine.first().map(|t| t.a) };
        match (from, pad_near(pads, n, at)) {
            (Some(f), Some(p)) => f.dist(p.shape.c),
            _ => 0.0,
        }
    };
    let mut nearest = x.order.clone();
    nearest.sort_by(|&p, &q| far(p).total_cmp(&far(q)));
    let mut farthest = nearest.clone();
    farthest.reverse();
    let mut backward = x.order.clone();
    backward.reverse();
    // A lane that finds no way goes first in the next try, up to once for each lane.
    for first in [x.order.clone(), backward, nearest, farthest] {
        let mut seq = first;
        for _ in 0..=seq.len() {
            match lead_in(b, pads, x, layer, at, last, &seq, &lanes) {
                Ok((length, laid)) => {
                    if best.as_ref().is_none_or(|(l, _)| length < *l) {
                        best = Some((length, laid));
                    }
                    break;
                }
                Err(n) => {
                    seq.retain(|&m| m != n);
                    seq.insert(0, n);
                }
            }
        }
    }
    best.map(|(_, t)| t)
}

/// The lanes of [`lead`] led on in the order `seq`: their length and tracks, or the first net
/// that finds no way.
#[allow(clippy::too_many_arguments)]
fn lead_in(b: &Board, pads: &[crate::board::AbsPad], x: &Bundle, layer: usize, at: Pt, last: bool, seq: &[usize], lanes: &[(usize, f64, Vec<Pt>)]) -> Result<(f64, Vec<Track>), usize> {
    let mut taken = lanes.to_vec();
    let (mut laid, mut length) = (Vec::new(), 0.0);
    for &n in seq {
        let mine: Vec<&Track> = x.tracks.iter().filter(|t| t.net == n).collect();
        let (Some(first), Some(end)) = (mine.first(), mine.last()) else { return Err(n) };
        let from = if last { end.b } else { first.a };
        // A pad on another layer is the router's to reach, by a via.
        let Some(pad) = pad_near(pads, n, at).filter(|ap| ap.layers & (1 << layer) != 0) else { return Err(n) };
        if pad.shape.sdf(from) <= 0.0 {
            continue;
        }
        let w = end.width;
        let mut bb = Aabb::empty();
        bb.add(from);
        bb.add(pad.shape.c);
        let bb = bb.grow(1.5);
        let deep = -(pad.shape.hx.min(pad.shape.hy) * 0.5).min(w / 2.0);
        let Some(mut pts) = search(b, pads, n, layer, w, bb, Some(from), &taken, &|p| p.dist(from) < 1e-3, &|p| pad.shape.sdf(p) <= deep, true) else { return Err(n) };
        pts[0] = from;
        length += pts.windows(2).map(|s| s[0].dist(s[1])).sum::<f64>();
        for s in pts.windows(2) {
            laid.push(Track { a: s[0], b: s[1], width: w, layer, net: n, locked: false });
        }
        taken.push((n, w, pts));
    }
    Ok((length, laid))
}

/// One way of [`escapes`], clear of the ways `taken` before it.
#[allow(clippy::too_many_arguments)]
fn escape(b: &Board, pads: &[crate::board::AbsPad], net: usize, from: &crate::board::AbsPad, layer: usize, w: f64, (gate, span): (Pt, f64), out: Pt, taken: &[(usize, f64, Vec<Pt>)]) -> Option<Way> {
    let left = Pt::new(-out.y, out.x);
    let mut bb = Aabb::empty();
    bb.add(from.shape.c);
    bb.add(gate + left * span);
    bb.add(gate - left * span);
    let bb = bb.grow(1.5 + from.shape.hx.max(from.shape.hy));
    let points = search(b, pads, net, layer, w, bb, None, taken, &|p| from.shape.sdf(p) <= 0.0, &|p| (p - gate).dot(out) >= 0.0 && (p - gate).dot(left).abs() <= span, false)?;
    let end = *points.last()?;
    Some(Way { at: (end - gate).dot(left), points })
}

/// The shortest way for a track of `net`, `w` mm wide, on `layer` inside `bb`, from the cells
/// `start` says to the first cell `goal` says, past every pad of another net, other nets'
/// copper, the board's edge and the ways `taken` at their clearances, searched on a fine raster.
/// The raster is laid through `anchor` where one is given, else on the same lines for every
/// search. `straight`: the way drawn in pieces at 0, 45 or 90 degrees, each as long as it can
/// be; else every cell of it.
#[allow(clippy::too_many_arguments)]
fn search(b: &Board, pads: &[crate::board::AbsPad], net: usize, layer: usize, w: f64, mut bb: Aabb, anchor: Option<Pt>, taken: &[(usize, f64, Vec<Pt>)], start: &dyn Fn(Pt) -> bool, goal: &dyn Fn(Pt) -> bool, straight: bool) -> Option<Vec<Pt>> {
    use crate::geom::{dist_pt_seg, dist_seg_seg};
    let size = (bb.hi.x - bb.lo.x).max(bb.hi.y - bb.lo.y);
    let g = (size / 400.0).max(0.025);
    let o = anchor.unwrap_or(Pt::new(0.0, 0.0));
    bb.lo = Pt::new(o.x + ((bb.lo.x - o.x) / g).floor() * g, o.y + ((bb.lo.y - o.y) / g).floor() * g);
    let (nx, ny) = (((bb.hi.x - bb.lo.x) / g).ceil() as usize + 1, ((bb.hi.y - bb.lo.y) / g).ceil() as usize + 1);
    let at = |i: usize| Pt::new(bb.lo.x + (i % nx) as f64 * g, bb.lo.y + (i / nx) as f64 * g);
    let mut blocked = vec![false; nx * ny];
    let half = w / 2.0;
    let mut stamp = |lo: Pt, hi: Pt, hit: &dyn Fn(Pt) -> bool| {
        if lo.x > bb.hi.x || lo.y > bb.hi.y || hi.x < bb.lo.x || hi.y < bb.lo.y {
            return;
        }
        let (x0, x1) = (((lo.x - bb.lo.x) / g).floor().max(0.0) as usize, (((hi.x - bb.lo.x) / g).ceil().max(0.0) as usize).min(nx - 1));
        let (y0, y1) = (((lo.y - bb.lo.y) / g).floor().max(0.0) as usize, (((hi.y - bb.lo.y) / g).ceil().max(0.0) as usize).min(ny - 1));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let i = y * nx + x;
                if !blocked[i] && hit(at(i)) {
                    blocked[i] = true;
                }
            }
        }
    };
    // Every other pad is a wall, the bundle's own too, and so are the ways found before.
    for (other, ow, points) in taken.iter().filter(|t| t.0 != net) {
        let need = half + ow / 2.0 + b.pair_clearance(net, *other);
        for s in points.windows(2) {
            let (lo, hi) = (Pt::new(s[0].x.min(s[1].x) - need, s[0].y.min(s[1].y) - need), Pt::new(s[0].x.max(s[1].x) + need, s[0].y.max(s[1].y) + need));
            stamp(lo, hi, &|p| dist_pt_seg(p, s[0], s[1]) < need);
        }
    }
    for ap in pads.iter().filter(|ap| ap.layers & (1 << layer) != 0 && ap.net != net) {
        let need = half + b.pair_clearance(net, ap.net);
        let a = ap.shape.aabb().grow(need);
        stamp(a.lo, a.hi, &|p| ap.shape.sdf(p) < need);
    }
    for t in b.tracks.iter().filter(|t| t.layer == layer && t.net != net) {
        let need = half + t.width / 2.0 + b.pair_clearance(net, t.net);
        let (lo, hi) = (Pt::new(t.a.x.min(t.b.x) - need, t.a.y.min(t.b.y) - need), Pt::new(t.a.x.max(t.b.x) + need, t.a.y.max(t.b.y) + need));
        stamp(lo, hi, &|p| dist_pt_seg(p, t.a, t.b) < need);
    }
    for v in b.vias.iter().filter(|v| v.net != net && v.layer_mask(b.layers.len()) & (1 << layer) != 0) {
        let need = half + v.dia / 2.0 + b.via_gap(net, v);
        stamp(v.pos - Pt::new(need, need), v.pos + Pt::new(need, need), &|p| p.dist(v.pos) < need);
    }
    for &(m, e) in &b.edges {
        let need = half + b.rules.edge_clearance;
        let (lo, hi) = (Pt::new(m.x.min(e.x) - need, m.y.min(e.y) - need), Pt::new(m.x.max(e.x) + need, m.y.max(e.y) + need));
        stamp(lo, hi, &|p| dist_seg_seg(p, p, m, e) < need);
    }
    // A state is a cell and the way it was entered (8 for a start). With `straight` every turn
    // costs as much as a few cells, 90 degrees twice 45, so that of ways as short the one with
    // the fewest corners wins.
    const STEPS: [(i64, i64); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];
    let turn = if straight { 3.0 * g } else { 0.0 };
    let states = nx * ny * 9;
    let mut dist = vec![f64::INFINITY; states];
    let mut prev = vec![usize::MAX; states];
    let mut heap = std::collections::BinaryHeap::new();
    for i in 0..nx * ny {
        if start(at(i)) {
            dist[i * 9 + 8] = 0.0;
            blocked[i] = false;
            heap.push(std::cmp::Reverse((0u64, i * 9 + 8)));
        }
    }
    let mut cells = None;
    while let Some(std::cmp::Reverse((d, st))) = heap.pop() {
        let d = d as f64 / 1e6;
        if d > dist[st] + 1e-12 {
            continue;
        }
        let (i, came) = (st / 9, st % 9);
        if goal(at(i)) {
            let mut way = vec![i];
            let mut k = st;
            while prev[k] != usize::MAX {
                k = prev[k];
                if way.last() != Some(&(k / 9)) {
                    way.push(k / 9);
                }
            }
            way.reverse();
            cells = Some(way);
            break;
        }
        let (x, y) = ((i % nx) as i64, (i / nx) as i64);
        for (dir, &(dx, dy)) in STEPS.iter().enumerate() {
            let (x2, y2) = (x + dx, y + dy);
            if x2 < 0 || y2 < 0 || x2 >= nx as i64 || y2 >= ny as i64 {
                continue;
            }
            let j = y2 as usize * nx + x2 as usize;
            if blocked[j] {
                continue;
            }
            let bend = if came == 8 { 0 } else { (dir as i64 - came as i64).rem_euclid(8).min((came as i64 - dir as i64).rem_euclid(8)) };
            if bend > 2 {
                continue;
            }
            let nd = d + if dx != 0 && dy != 0 { g * std::f64::consts::SQRT_2 } else { g } + turn * bend as f64;
            let sj = j * 9 + dir;
            if nd < dist[sj] - 1e-12 {
                dist[sj] = nd;
                prev[sj] = st;
                heap.push(std::cmp::Reverse(((nd * 1e6) as u64, sj)));
            }
        }
    }
    let cells = cells?;
    if !straight {
        return Some(cells.into_iter().map(at).collect());
    }
    // From each corner on, the farthest cell of the way reached by a free straight piece at
    // 0, 45 or 90 degrees.
    let line_free = |a: usize, c: usize| {
        let (ax, ay, cx, cy) = ((a % nx) as i64, (a / nx) as i64, (c % nx) as i64, (c / nx) as i64);
        let (dx, dy) = (cx - ax, cy - ay);
        if !(dx == 0 || dy == 0 || dx.abs() == dy.abs()) {
            return false;
        }
        let n = dx.abs().max(dy.abs());
        (1..n).all(|s| !blocked[((ay + dy.signum() * s) as usize) * nx + (ax + dx.signum() * s) as usize])
    };
    let mut corners = vec![cells[0]];
    let mut i = 0;
    while i < cells.len() - 1 {
        let j = (i + 1..cells.len()).rev().find(|&j| line_free(cells[i], cells[j])).unwrap_or(i + 1);
        corners.push(cells[j]);
        i = j;
    }
    Some(corners.into_iter().map(at).collect())
}

/// The lanes of a bundle along `path` ([`lay`]), checked on the board: what they would run into
/// is named, and nothing is laid.
pub fn lanes(b: &Board, nets: &[usize], path: &[Pt], layer: usize, track: Option<f64>, gap: Option<f64>) -> Result<Bundle, String> {
    remembering(|| lanes_here(b, nets, path, layer, track, gap, [false, false]))
}

fn lanes_here(b: &Board, nets: &[usize], path: &[Pt], layer: usize, track: Option<f64>, gap: Option<f64>, open: [bool; 2]) -> Result<Bundle, String> {
    let faults = |x: &Board| -> Vec<String> { crate::drc::check(x).violations.iter().filter(|v| crate::drc::is_fault(v.kind)).map(|v| format!("{} at ({:.2}, {:.2})", v.what, v.at.x, v.at.y)).collect() };
    let was = faults(b);
    // Into the pads where the lanes stand in line with them and that is clear; with a fan at each
    // end where there is room for it, else without (a gate inside a ball field).
    let free = |x: &Bundle| {
        let mut laid = b.clone();
        laid.tracks.extend(x.tracks.iter().cloned());
        faults(&laid).iter().all(|f| was.contains(f))
    };
    for fans in [[true, true], [false, true], [true, false], [false, false]] {
        for into in [true, false] {
            if (fans[0] && open[0]) || (fans[1] && open[1]) {
                continue;
            }
            let mut x = lay_to(b, nets, path, layer, track, gap, into, fans, open)?;
            if free(&x) {
                // Without a fan the lanes end inside a ball field: they are led on to their pads
                // here, where the order of all of them is known, and the router has none of
                // them to untangle.
                let pads = b.abs_pads();
                let lanes = x.clone();
                for (k, at) in [(0, path[0]), (1, path[path.len() - 1])] {
                    // And where the pads at the far end stand in another order than the lanes.
                    if open[k] || (fans[k] && !(k == 1 && !x.crossed.is_empty())) {
                        continue;
                    }
                    if let Some(more) = lead(b, &pads, &lanes, &x.tracks, layer, at, k == 1) {
                        let mut y = x.clone();
                        y.tracks.extend(more);
                        if free(&y) {
                            x = y;
                        }
                    }
                }
                return Ok(x);
            }
        }
    }
    let out = lay(b, nets, path, layer, track, gap, open)?;
    let mut laid = b.clone();
    laid.tracks.extend(out.tracks.iter().cloned());
    let new: Vec<String> = faults(&laid).into_iter().filter(|f| !was.contains(f)).collect();
    if !new.is_empty() {
        // What stands in the way, where it stands; the faults themselves where nothing of
        // another net is to be named (the edge, a class's layers).
        let things = in_the_way(b, &out.tracks);
        let new = if things.is_empty() { new } else { things };
        return Err(format!(
            "--corridor: the way is not free for a bundle {:.2} mm wide on {}: {}{}. Lead the path round what stands there, or move it",
            out.width,
            b.layers[layer],
            new.iter().take(4).cloned().collect::<Vec<_>>().join("; "),
            if new.len() > 4 { format!(" and {} more", new.len() - 4) } else { String::new() }
        ));
    }
    Ok(out)
}

/// The things of other nets the lanes come too near, each named once where it itself stands: a
/// via or a pad by its middle, a track by its ends (PCB-473). Not where the lanes touch them.
fn in_the_way(b: &Board, lanes: &[Track]) -> Vec<String> {
    use crate::geom::{dist_pt_seg, dist_seg_seg};
    let pads = b.abs_pads();
    let mut out: Vec<String> = Vec::new();
    let mut add = |s: String| {
        if !out.contains(&s) {
            out.push(s);
        }
    };
    for t in lanes {
        let half = t.width / 2.0;
        for o in b.tracks.iter().filter(|o| o.net != t.net && o.layer == t.layer) {
            if dist_seg_seg(t.a, t.b, o.a, o.b) < half + o.width / 2.0 + b.pair_clearance(t.net, o.net) - 1e-6 {
                add(format!("track {} from ({:.2}, {:.2}) to ({:.2}, {:.2})", b.net_name(o.net), o.a.x, o.a.y, o.b.x, o.b.y));
            }
        }
        for v in b.vias.iter().filter(|v| v.net != t.net && v.layer_mask(b.layers.len()) & (1 << t.layer) != 0) {
            if dist_pt_seg(v.pos, t.a, t.b) < half + v.dia / 2.0 + b.via_gap(t.net, v) - 1e-6 {
                add(format!("via {} at ({:.2}, {:.2})", b.net_name(v.net), v.pos.x, v.pos.y));
            }
        }
        for ap in pads.iter().filter(|ap| ap.net != t.net && ap.layers & (1 << t.layer) != 0) {
            if ap.shape.dist_seg(t.a, t.b) < half + b.pair_clearance(t.net, ap.net) - 1e-6 {
                add(format!("pad {}.{} at ({:.2}, {:.2})", b.parts[ap.part].refdes, b.parts[ap.part].pads[ap.pad].name, ap.shape.c.x, ap.shape.c.y));
            }
        }
    }
    out
}

/// How many things of other nets the lanes come too near: tracks, vias and pads on their layer,
/// and the board's edge. A quick count for trying many paths; [`lanes`] is the judge.
fn blocked(b: &Board, pads: &[crate::board::AbsPad], lanes: &[Track]) -> usize {
    use crate::geom::{dist_pt_seg, dist_seg_seg};
    let mut n = 0;
    for t in lanes {
        let half = t.width / 2.0;
        let mut bb = Aabb::empty();
        bb.add(t.a);
        bb.add(t.b);
        let bb = bb.grow(half + 1.5);
        let near = |p: Pt| p.x >= bb.lo.x && p.x <= bb.hi.x && p.y >= bb.lo.y && p.y <= bb.hi.y;
        n += b.tracks.iter().filter(|o| o.net != t.net && o.layer == t.layer && (near(o.a) || near(o.b) || o.a.dist(o.b) > 1.0)).filter(|o| dist_seg_seg(t.a, t.b, o.a, o.b) < half + o.width / 2.0 + b.pair_clearance(t.net, o.net) - 1e-6).count();
        n += b.vias.iter().filter(|v| v.net != t.net && near(v.pos) && v.layer_mask(b.layers.len()) & (1 << t.layer) != 0).filter(|v| dist_pt_seg(v.pos, t.a, t.b) < half + v.dia / 2.0 + b.via_gap(t.net, v) - 1e-6).count();
        n += pads.iter().filter(|ap| ap.net != t.net && ap.layers & (1 << t.layer) != 0 && near(ap.shape.c)).filter(|ap| ap.shape.dist_seg(t.a, t.b) < half + b.pair_clearance(t.net, ap.net) - 1e-6).count();
        n += b.edges.iter().filter(|&&(m, e)| dist_seg_seg(t.a, t.b, m, e) < half + b.rules.edge_clearance - 1e-6).count();
    }
    n
}

/// The path with each of its legs moved aside by so much, to the left of the way it goes: the
/// turns are where the moved legs meet.
fn moved(path: &[Pt], by: &[f64]) -> Vec<Pt> {
    let left = |d: Pt| Pt::new(-d.y, d.x);
    let unit = |d: Pt| d * (1.0 / d.len().max(1e-12));
    let legs: Vec<(Pt, Pt)> = path.windows(2).zip(by).map(|(w, &o)| (w[0] + left(unit(w[1] - w[0])) * o, unit(w[1] - w[0]))).collect();
    let mut out = vec![legs[0].0];
    for k in 1..legs.len() {
        let ((p, d), (q, e)) = (legs[k - 1], legs[k]);
        let x = d.cross(e);
        // Legs in one line have no meeting point: the turn stays where the first leg ends.
        out.push(if x.abs() < 1e-6 { path[k] + left(d) * by[k - 1] } else { p + d * ((q - p).cross(e) / x) });
    }
    let last = legs.len() - 1;
    out.push(path[path.len() - 1] + left(legs[last].1) * by[last]);
    out
}

/// A bundle along the path, or along one near it, inside a corridor `width` mm wide. The ends are
/// first brought to the middle of the pads they are for (lanes that come in beside their pads
/// step over to them one by one): the end leg is moved aside whole, or where that is not free
/// its last few millimetres are slanted over. Where the lanes would then run into other nets'
/// copper, each leg is moved aside, the least that frees the way, a leg at a time. The path the
/// bundle took comes back with it, and how far it was moved at most (0 when the path was taken
/// as given).
pub fn fit(b: &Board, nets: &[usize], path: &[Pt], layer: usize, track: Option<f64>, gap: Option<f64>, width: f64) -> Result<(Bundle, Vec<Pt>, f64), String> {
    remembering(|| fit_here(b, nets, path, layer, track, gap, width, [false, false]))
}

/// [`fit`] with ends that meet no pads (`open`): the bundle stops there and the routing goes on.
#[allow(clippy::too_many_arguments)]
pub fn fit_open(b: &Board, nets: &[usize], path: &[Pt], layer: usize, track: Option<f64>, gap: Option<f64>, width: f64, open: [bool; 2]) -> Result<(Bundle, Vec<Pt>, f64), String> {
    remembering(|| fit_here(b, nets, path, layer, track, gap, width, open))
}

/// A path whose end lies in a ball field (PCB-468): the lanes cannot be led over the other balls
/// to theirs, so the bundle ends at the field's edge, where the path comes out of it, and the
/// routing takes each line from there to its ball. The path cut there, which ends were cut, and
/// for each the part and the point. `half`: half the bundle's width.
pub fn out_of_fields(b: &Board, path: &[Pt], fanout_pitch: f64, half: f64) -> (Vec<Pt>, [bool; 2], Vec<(String, Pt)>) {
    let pads = b.abs_pads();
    // The ball fields: per part with fine balls, the box of its balls out to half a pitch.
    let mut fields: Vec<(usize, crate::geom::Pt, crate::geom::Pt)> = Vec::new();
    for (q, part) in b.parts.iter().enumerate() {
        if !(0..part.pads.len()).any(|d| crate::link::fine_ball(b, q, d, fanout_pitch)) {
            continue;
        }
        let mine: Vec<Pt> = pads.iter().filter(|ap| ap.part == q).map(|ap| ap.shape.c).collect();
        let (mut lo, mut hi) = (Pt::new(f64::INFINITY, f64::INFINITY), Pt::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
        for c in &mine {
            (lo.x, lo.y, hi.x, hi.y) = (lo.x.min(c.x), lo.y.min(c.y), hi.x.max(c.x), hi.y.max(c.y));
        }
        let m = fanout_pitch / 2.0;
        fields.push((q, Pt::new(lo.x - m, lo.y - m), Pt::new(hi.x + m, hi.y + m)));
    }
    let inside = |p: Pt, lo: Pt, hi: Pt| p.x > lo.x && p.x < hi.x && p.y > lo.y && p.y < hi.y;
    let mut way = path.to_vec();
    let mut open = [false, false];
    let mut said = Vec::new();
    for end in 0..2 {
        if end == 1 {
            way.reverse();
        }
        if let Some(&(q, lo, hi)) = fields.iter().find(|f| inside(way[0], f.1, f.2)) {
            // Along the path from this end to where it leaves the box, and on until the bundle,
            // `half` to each side of the path, is clear of it.
            let mut cut = None;
            for i in 0..way.len() - 1 {
                if inside(way[i + 1], lo, hi) {
                    continue;
                }
                let (a, d) = (way[i], way[i + 1] - way[i]);
                let len = d.len();
                let mut t = 0.0;
                while t < len && inside(a + d * (t / len), lo, hi) {
                    t += 0.01;
                }
                let t = (t + half * 1.5 + fanout_pitch / 2.0).min(len);
                cut = Some((i, a + d * (t / len)));
                break;
            }
            if let Some((i, at)) = cut {
                // A leg left shorter than the bundle is wide gives it no room to turn at the
                // next corner: the bundle starts there.
                let turns = i + 2 < way.len();
                if at.dist(way[i + 1]) > if turns { 2.0 * half + fanout_pitch } else { 0.05 } {
                    way.splice(0..=i, [at]);
                } else {
                    way.drain(0..=i);
                }
                if way.len() >= 2 {
                    open[end] = true;
                    said.push((b.parts[q].refdes.clone(), way[0]));
                }
            }
        }
        if end == 1 {
            way.reverse();
        }
    }
    if way.len() < 2 {
        return (path.to_vec(), [false, false], Vec::new());
    }
    (way, open, said)
}

#[allow(clippy::too_many_arguments)]
fn fit_here(b: &Board, nets: &[usize], path: &[Pt], layer: usize, track: Option<f64>, gap: Option<f64>, width: f64, open: [bool; 2]) -> Result<(Bundle, Vec<Pt>, f64), String> {
    // The room a leg has to either side: the corridor less the bundle, which at the two ends is
    // as wide as its fan.
    let as_given = lay(b, nets, path, layer, track, gap, open)?;
    let room = |leg: usize, legs: usize| ((width - if leg == 0 || leg + 1 == legs { as_given.gate } else { as_given.width }) / 2.0 - 0.01).max(0.0);
    let pads = b.abs_pads();
    let left = |d: Pt| Pt::new(-d.y, d.x);
    let unit = |d: Pt| d * (1.0 / d.len().max(1e-12));
    let legs = path.len() - 1;
    let (d0, d1) = (unit(path[1] - path[0]), unit(path[legs] - path[legs - 1]));
    // How far to the left of the path's end the middle of its pads stands, as far as the corridor
    // has room for the fan there.
    let off = |at: Pt, d: Pt| -> f64 {
        let lat: Vec<f64> = nets.iter().filter_map(|&n| pad_near(&pads, n, at)).map(|ap| (ap.shape.c - at).dot(left(d))).collect();
        if lat.is_empty() {
            return 0.0;
        }
        let mid = (lat.iter().copied().fold(f64::INFINITY, f64::min) + lat.iter().copied().fold(f64::NEG_INFINITY, f64::max)) / 2.0;
        mid.clamp(-room(0, legs), room(0, legs))
    };
    // An open end has no pads to meet: it stays on the path.
    let (o0, o1) = (if open[0] { 0.0 } else { off(path[0], d0) }, if open[1] { 0.0 } else { off(path[legs], d1) });
    let most = |by: &[f64]| by.iter().fold(0.0, |m: f64, o| m.max(o.abs()));
    // The ways to begin from: the end legs moved over whole, the ends slanted over, the path as
    // it was given.
    let mut starts: Vec<(Vec<Pt>, Vec<f64>, f64)> = Vec::new();
    if o0.abs().max(o1.abs()) > 0.02 {
        let mut met = vec![0.0; legs];
        if legs == 1 {
            met[0] = (o0 + o1) / 2.0;
        } else {
            (met[0], met[legs - 1]) = (o0, o1);
        }
        starts.push((path.to_vec(), met.clone(), most(&met)));
        // The slant: over two or three times what it steps aside and no shorter than the bundle
        // is wide, before the bundle comes clear of the pads and fans in, so that it reaches its
        // pads straight; after the fan a straight piece for the turn, of a millimetre or as long
        // as the bundle is wide. The slant nearest the pads first.
        for (slope, extra) in [(3.0, 1.0), (2.0, 1.0), (3.0, as_given.width.max(1.0)), (2.0, as_given.width.max(1.0))] {
            let straight = |end: f64| end + extra;
            let over = |o: f64, end: f64| (slope * o.abs()).max(as_given.width.min(2.0 * slope * o.abs())).max(1.0) + straight(end);
            let mut bent = path.to_vec();
            if o1.abs() > 0.02 && path[legs].dist(path[legs - 1]) > over(o1, as_given.ends[1]) + 0.5 {
                bent[legs] = path[legs] + left(d1) * o1;
                bent.insert(legs, path[legs] - d1 * over(o1, as_given.ends[1]));
                bent.insert(legs + 1, bent[legs + 1] - d1 * straight(as_given.ends[1]));
            }
            if o0.abs() > 0.02 && path[0].dist(path[1]) > over(o0, as_given.ends[0]) + 0.5 && (legs > 1 || bent.len() == path.len()) {
                bent[0] = path[0] + left(d0) * o0;
                bent.insert(1, path[0] + d0 * over(o0, as_given.ends[0]));
                bent.insert(1, bent[0] + d0 * straight(as_given.ends[0]));
            }
            if bent.len() > path.len() {
                let n = bent.len() - 1;
                starts.push((bent, vec![0.0; n], o0.abs().max(o1.abs())));
            }
        }
    }
    starts.push((path.to_vec(), vec![0.0; legs], 0.0));
    let cost = |way: &[Pt], by: &[f64]| lay(b, nets, &moved(way, by), layer, track, gap, open).map_or(usize::MAX, |bundle| blocked(b, &pads, &bundle.tracks));
    let mut first = String::new();
    for (way, by, aside) in &starts {
        let taken = moved(way, by);
        match lanes_here(b, nets, &taken, layer, track, gap, open) {
            Ok(bundle) => return Ok((bundle, taken, *aside)),
            // What is told is what stands in the way of the path as it was given.
            Err(e) => first = e,
        }
    }
    let Some((way, base, aside)) = starts.iter().min_by_key(|(way, by, _)| cost(way, by)).cloned() else { return Err(first) };
    let legs = way.len() - 1;
    if !first.contains("the way is not free") || (0..legs).map(|l| room(l, legs)).fold(0.0, f64::max) < 0.05 {
        return Err(first);
    }
    let mut by = base.clone();
    let mut now = cost(&way, &by);
    for _round in 0..4 {
        if now == 0 {
            break;
        }
        let before = now;
        for leg in 0..legs {
            let mut best = (now, by[leg]);
            let steps = (room(leg, legs) / 0.05).floor() as i64;
            for k in -steps..=steps {
                let o = k as f64 * 0.05;
                let mut tried = by.clone();
                tried[leg] = o;
                let c = cost(&way, &tried);
                if c < best.0 || (c == best.0 && (o - base[leg]).abs() < (best.1 - base[leg]).abs() - 1e-9) {
                    best = (c, o);
                }
            }
            (now, by[leg]) = best;
        }
        if now >= before {
            break;
        }
    }
    let taken = moved(&way, &by);
    match lanes_here(b, nets, &taken, layer, track, gap, open) {
        Ok(bundle) => Ok((bundle, taken, most(&by).max(aside))),
        Err(_) => Err(format!("{}. Moving its legs aside inside the corridor, {width:.2} mm wide, frees none of it: a wider corridor (--corridor-width) gives more room to look in", first.trim_end_matches(". Lead the path round what stands there, or move it"))),
    }
}

/// What a bundle says of itself.
/// A bundle that goes on on another layer at one place of its path (PCB-436): along the path
/// on the first layer up to there, each lane through a via of its own, then on along the path on
/// the second.
#[derive(Clone, Debug, Default)]
pub struct Change {
    /// The bundle before the change of layer, on the first layer.
    pub before: Bundle,
    /// And after it, on the second.
    pub after: Bundle,
    /// The pieces that lead each lane to its via and on from it, on both layers.
    pub tracks: Vec<Track>,
    /// A via for each net.
    pub vias: Vec<Via>,
    /// Along the path, mm.
    pub length: f64,
    /// Whether the lanes come out of the change in another order than they went in: the vias
    /// stand along the bundle then, else in a row across it.
    pub crossing: bool,
    /// Where on the path it is.
    pub at: Pt,
}

/// A change of layer laid out where the path runs along the first axis and across the second
/// (to the left): for each net its pieces on the first layer and on the second, its via, and how
/// long it all is.
struct Plan {
    first: Vec<Vec<(f64, f64)>>,
    second: Vec<Vec<(f64, f64)>>,
    vias: Vec<(f64, f64)>,
    length: f64,
}

/// Where along the way each lane of a bundle begins to step over at 45 degrees from `from` to `to`
/// across it, the lanes given from the left of the bundle to its right and kept in that order,
/// `pitch` mm from middle to middle at least: a lane begins later than the one before it on the
/// side it steps to by as much as keeps their slants apart. Where lanes step towards each other,
/// those stepping to the left go first and the others after them.
fn steps(from: &[f64], to: &[f64], pitch: f64) -> Vec<f64> {
    const STILL: f64 = 1e-6;
    let n = from.len();
    let d: Vec<f64> = (0..n).map(|k| to[k] - from[k]).collect();
    let mut s = vec![0.0; n];
    let mut prev: Option<usize> = None;
    for k in 0..n {
        if d[k] > STILL {
            if let Some(j) = prev {
                s[k] = s[j] + (std::f64::consts::SQRT_2 * pitch - (from[j] - from[k])).max(0.0);
            }
            prev = Some(k);
        }
    }
    let movers: Vec<usize> = (0..n).filter(|&k| d[k].abs() > STILL).collect();
    let meet = movers.windows(2).any(|w| d[w[0]] < 0.0 && d[w[1]] > 0.0);
    let base = if meet { (0..n).filter(|&k| d[k] > STILL).map(|k| s[k] + d[k]).fold(0.0, f64::max) } else { 0.0 };
    let mut prev: Option<usize> = None;
    for k in (0..n).rev() {
        if d[k] < -STILL {
            s[k] = match prev {
                Some(j) => s[j] + (std::f64::consts::SQRT_2 * pitch - (from[k] - from[j])).max(0.0),
                None => base,
            };
            prev = Some(k);
        }
    }
    s
}

/// The order the vias go in along a bundle whose lanes cross over: `far[k]` is where across the
/// far side the lane `k`-th from the left on the near side comes out. Each via farther along
/// takes on the near side the next lane outward from the first (the lanes to it go over or
/// under the vias before it), and on the far side the next lane inward from either edge, so that
/// nothing crosses on either layer. The lanes in that order, each with whether it leaves its via
/// to the left on the far side; None where the far order cannot be reached so.
fn peel(far: &[usize]) -> Option<Vec<(usize, bool)>> {
    let n = far.len();
    fn grow(lo: usize, hi: usize, left: usize, far: &[usize], seq: &mut Vec<(usize, bool)>, dead: &mut std::collections::HashSet<(usize, usize, usize)>) -> bool {
        let n = far.len();
        let size = hi - lo + 1;
        if size == n {
            return true;
        }
        let right = size - left;
        for next in [lo.checked_sub(1), (hi + 1 < n).then_some(hi + 1)].into_iter().flatten() {
            for to_left in [true, false] {
                if (to_left && far[next] != left) || (!to_left && far[next] != n - 1 - right) {
                    continue;
                }
                let key = (lo.min(next), hi.max(next), left + to_left as usize);
                if dead.contains(&key) {
                    continue;
                }
                seq.push((next, to_left));
                if grow(key.0, key.1, key.2, far, seq, dead) {
                    return true;
                }
                seq.pop();
                dead.insert(key);
            }
        }
        false
    }
    let mut first: Vec<usize> = (0..n).collect();
    first.sort_by_key(|&x| (2 * x).abs_diff(n - 1));
    let mut dead = std::collections::HashSet::new();
    for k in first {
        for to_left in [true, false] {
            if (to_left && far[k] != 0) || (!to_left && far[k] != n - 1) {
                continue;
            }
            let mut seq = vec![(k, to_left)];
            if grow(k, k, to_left as usize, far, &mut seq, &mut dead) {
                return Some(seq);
            }
        }
    }
    None
}

/// The change laid out: `near[n]` and `far[n]` are where across the bundle net `n`'s lane comes
/// in at the start (along 0) and goes out at the end; `width[n]` its track.
fn plan(near: &[f64], far: &[f64], width: &[f64], gap: f64, via: f64) -> Result<Plan, String> {
    let n = near.len();
    let sqrt2 = std::f64::consts::SQRT_2;
    let wmax = width.iter().copied().fold(0.0, f64::max);
    let pitch = wmax + gap;
    // From the middle of a via to the middle of a lane of another net that passes it.
    let r = via / 2.0 + wmax / 2.0 + gap;
    let mut a: Vec<usize> = (0..n).collect();
    a.sort_by(|&x, &y| near[y].total_cmp(&near[x]));
    let mut z: Vec<usize> = (0..n).collect();
    z.sort_by(|&x, &y| far[y].total_cmp(&far[x]));
    let from_a: Vec<f64> = a.iter().map(|&k| near[k]).collect();
    let from_z: Vec<f64> = z.iter().map(|&k| far[k]).collect();
    let mut out = Plan { first: vec![Vec::new(); n], second: vec![Vec::new(); n], vias: vec![(0.0, 0.0); n], length: 0.0 };
    if a == z {
        // In the same order on both sides: a row of vias across the bundle, the lanes spread to
        // let a lane pass between two vias, every other via a step farther on where two side by
        // side would stand too near.
        let spread = r.max(pitch);
        let step = if spread >= via + gap { 0.0 } else { ((via + gap).powi(2) - spread * spread).sqrt() };
        let mid = (from_a[0] + from_a[n - 1]) / 2.0;
        let y: Vec<f64> = (0..n).map(|k| mid + ((n - 1) as f64 / 2.0 - k as f64) * spread).collect();
        let (sa, sz) = (steps(&from_a, &y, pitch), steps(&from_z, &y, pitch));
        let row = (0..n).map(|k| sa[k] + (y[k] - from_a[k]).abs()).fold(0.0, f64::max) + r;
        let length = row + step + r + (0..n).map(|k| sz[k] + (y[k] - from_z[k]).abs()).fold(0.0, f64::max);
        for k in 0..n {
            let net = a[k];
            let at = row + (k % 2) as f64 * step;
            out.first[net] = vec![(0.0, from_a[k]), (sa[k], from_a[k]), (sa[k] + (y[k] - from_a[k]).abs(), y[k]), (at, y[k])];
            out.second[net] = vec![(at, y[k]), (length - sz[k] - (y[k] - from_z[k]).abs(), y[k]), (length - sz[k], from_z[k]), (length, from_z[k])];
            out.vias[net] = (at, y[k]);
        }
        out.length = length;
        return Ok(out);
    }
    // Crossing over: the vias along the bundle on one line, each lane led over or under the
    // vias before its own on the first layer and over or under those after it on the second.
    let far_of: Vec<usize> = a.iter().map(|&k| z.iter().position(|&m| m == k).unwrap_or(0)).collect();
    let Some(seq) = peel(&far_of) else {
        return Err("the pads at the far end stand in an order the lanes cannot be brought into with one change of layer: change layer twice (two corridors), or let the router join the far end (--change-at left out)".into());
    };
    let along = (via + gap).max(sqrt2 * r).max(sqrt2 * pitch);
    let first = seq[0].0;
    // The line the vias stand on: between the first lane to its via and the one right of it.
    let line = if first + 1 < n { (from_a[first] + from_a[first + 1]) / 2.0 } else { from_a[first] - pitch / 2.0 };
    // On the first layer the lanes left of the line are moved over to clear the vias, those
    // right of it under; on the second those that leave their via to the left and the others.
    let ha: Vec<f64> = (0..n).map(|k| if k <= first { from_a[k] + (line + r - from_a[first]) } else { from_a[k] + (line - r - from_a[first + 1]) }).collect();
    let lefts = seq.iter().filter(|x| x.1).count();
    let hz: Vec<f64> = (0..n).map(|k| if k < lefts { from_z[k] + (line + r - from_z[lefts - 1]) } else { from_z[k] + (line - r - from_z[lefts]) }).collect();
    let (sa, sz) = (steps(&from_a, &ha, pitch), steps(&from_z, &hz, pitch));
    let ends: Vec<f64> = (0..n).map(|k| sa[k] + (ha[k] - from_a[k]).abs()).collect();
    let nth: Vec<usize> = (0..n).map(|k| seq.iter().position(|x| x.0 == k).unwrap_or(0)).collect();
    let start = (0..n).map(|k| ends[k] + (ha[k] - line).abs() - nth[k] as f64 * along).fold(0.0, f64::max).max(ends.iter().copied().fold(0.0, f64::max) + r);
    let at = |k: usize| start + nth[k] as f64 * along;
    let last = start + (n - 1) as f64 * along;
    let z_of = |net: usize| z.iter().position(|&m| m == net).unwrap_or(0);
    let length = (0..n)
        .map(|k| {
            let j = z_of(a[k]);
            (at(k) + (hz[j] - line).abs()).max(last + sqrt2 * r) + sz[j] + (hz[j] - from_z[j]).abs()
        })
        .fold(0.0, f64::max)
        + pitch;
    for k in 0..n {
        let (net, j, u) = (a[k], z_of(a[k]), at(k));
        out.first[net] = vec![(0.0, from_a[k]), (sa[k], from_a[k]), (ends[k], ha[k]), (u - (ha[k] - line).abs(), ha[k]), (u, line)];
        out.second[net] = vec![(u, line), (u + (hz[j] - line).abs(), hz[j]), (length - sz[j] - (hz[j] - from_z[j]).abs(), hz[j]), (length - sz[j], from_z[j]), (length, from_z[j])];
        out.vias[net] = (u, line);
    }
    out.length = length;
    Ok(out)
}

/// A bundle along `path` that goes from the first of `layers` to the second at the point of the
/// path nearest `at` (PCB-436), inside a corridor `width` mm wide: each half fitted as [`fit`]
/// fits a bundle, the lanes of the first ending side by side where the change begins and those
/// of the second beginning where it ends, and between them each lane led to a via of its own and
/// on. Where the pads at the two ends stand in one order the vias stand in a row across the
/// bundle; where the far order is another, along it, and the lanes cross over to it there.
#[allow(clippy::too_many_arguments)]
pub fn change(b: &Board, nets: &[usize], path: &[Pt], at: Pt, layers: (usize, usize), track: Option<f64>, gap: Option<f64>, via: Option<(f64, f64)>, width: f64) -> Result<Change, String> {
    remembering(|| change_here(b, nets, path, at, layers, track, gap, via, width))
}

#[allow(clippy::too_many_arguments)]
fn change_here(b: &Board, nets: &[usize], path: &[Pt], at: Pt, layers: (usize, usize), track: Option<f64>, gap: Option<f64>, via: Option<(f64, f64)>, width: f64) -> Result<Change, String> {
    if layers.0 == layers.1 {
        return Err("--change-at: the bundle changes from the first layer of --on to the second, and they are one".into());
    }
    if nets.is_empty() || path.len() < 2 {
        return Err("--corridor: nets and a path of two points or more".into());
    }
    let unit = |d: Pt| d * (1.0 / d.len().max(1e-12));
    let (mut near, mut leg, mut c) = (f64::INFINITY, 0, path[0]);
    for (k, w) in path.windows(2).enumerate() {
        let d = unit(w[1] - w[0]);
        let t = (at - w[0]).dot(d).clamp(0.0, w[0].dist(w[1]));
        let q = w[0] + d * t;
        if q.dist(at) < near {
            (near, leg, c) = (q.dist(at), k, q);
        }
    }
    if near > width / 2.0 + 1e-9 {
        return Err(format!("--change-at {:.2},{:.2} is {near:.2} mm from the path, outside the corridor: a point on the path, where the bundle is to go on on the other layer", at.x, at.y));
    }
    let d = unit(path[leg + 1] - path[leg]);
    let left = Pt::new(-d.y, d.x);
    let gap_v = gap.unwrap_or_else(|| nets.iter().map(|&n| b.class_of(n).clearance).fold(b.rules.clearance, f64::max));
    let w_of = |n: usize| track.unwrap_or_else(|| b.class_of(n).track_width);
    let (dia, drill) = via.unwrap_or_else(|| nets.iter().map(|&n| (b.class_of(n).via_dia, b.class_of(n).via_drill)).fold((0.0, 0.0), |m, v| (m.0.max(v.0), m.1.max(v.1))));
    let widths: Vec<f64> = nets.iter().map(|&n| w_of(n)).collect();
    // Where a lane ends: the end of its pieces nearest the change.
    let end_of = |x: &Bundle, n: usize, from: Pt| x.tracks.iter().filter(|t| t.net == n).flat_map(|t| [t.a, t.b]).min_by(|p, q| p.dist(from).total_cmp(&q.dist(from)));
    let mut long = 2.0;
    for _ in 0..4 {
        let (c0, c1) = (c - d * (long / 2.0), c + d * (long / 2.0));
        if (c0 - path[leg]).dot(d) < 0.5 || (path[leg + 1] - c1).dot(d) < 0.5 {
            return Err(format!("--change-at: the change of layer takes {long:.1} mm of the path, and the leg it is on is {:.1} mm long: put it on a longer leg, with room for it and half a millimetre either side", path[leg].dist(path[leg + 1])));
        }
        let mut p1 = path[..=leg].to_vec();
        p1.push(c0);
        let mut p2 = vec![c1];
        p2.extend_from_slice(&path[leg + 1..]);
        let (before, _, _) = fit_here(b, nets, &p1, layers.0, track, gap, width, [false, true]).map_err(|e| format!("{e} (before the change of layer)"))?;
        let (after, _, _) = fit_here(b, nets, &p2, layers.1, track, gap, width, [true, false]).map_err(|e| format!("{e} (after the change of layer)"))?;
        let mut va = Vec::new();
        let mut vb = Vec::new();
        for &n in nets {
            let (Some(x), Some(y)) = (end_of(&before, n, c0), end_of(&after, n, c1)) else { return Err(format!("--change-at: {} has no lane", b.net_name(n))) };
            va.push((x - c0).dot(left));
            vb.push((y - c1).dot(left));
        }
        let p = plan(&va, &vb, &widths, gap_v, dia).map_err(|e| format!("--change-at: {e}"))?;
        if p.length > long + 1e-6 {
            long = p.length + 0.1;
            continue;
        }
        let across = p.first.iter().chain(&p.second).flatten().map(|q| q.1.abs()).fold(0.0, f64::max) + widths.iter().copied().fold(0.0, f64::max) / 2.0;
        if across > width / 2.0 + 1e-6 {
            return Err(format!("--corridor-width {width:.2}: where the bundle changes layer it spreads out to make room for the vias, to {:.2} mm across with the path in the middle: a corridor at least that wide", 2.0 * across));
        }
        let world = |q: (f64, f64)| c0 + d * q.0 + left * q.1;
        let mut out = Change { before, after, length: long, crossing: false, at: c, ..Default::default() };
        let mut ranks: Vec<usize> = (0..nets.len()).collect();
        ranks.sort_by(|&x, &y| va[y].total_cmp(&va[x]));
        let mut ranks_b = ranks.clone();
        ranks_b.sort_by(|&x, &y| vb[y].total_cmp(&vb[x]));
        out.crossing = ranks != ranks_b;
        for (k, &n) in nets.iter().enumerate() {
            let mut second = p.second[k].clone();
            second.push((long, vb[k]));
            for (pts, layer) in [(&p.first[k], layers.0), (&second, layers.1)] {
                let mut pts: Vec<Pt> = pts.iter().map(|&q| world(q)).collect();
                pts.dedup_by(|x, y| x.dist(*y) < 1e-6);
                for w in pts.windows(2) {
                    out.tracks.push(Track { a: w[0], b: w[1], width: widths[k], layer, net: n, locked: false });
                }
            }
            out.vias.push(Via { pos: world(p.vias[k]), dia, drill, net: n, span: None, locked: false });
        }
        return Ok(out);
    }
    Err("--change-at: the change of layer did not settle on a length: try the point on a straighter, longer leg".into())
}

/// What a change of layer is, in the words of the route's report.
pub fn change_lines(b: &Board, c: &Change, layers: (usize, usize)) -> Vec<String> {
    let mut out = bundle_lines(b, &c.before, layers.0);
    out.push(format!(
        "  change     at ({:.2}, {:.2}) from {} to {}, over {:.1} mm: {} via(s) {}",
        c.at.x,
        c.at.y,
        b.layers[layers.0],
        b.layers[layers.1],
        c.length,
        c.vias.len(),
        if c.crossing { "along the bundle, where the lanes cross over to the order of the pads at the far end" } else { "in a row across the bundle" }
    ));
    out.extend(bundle_lines(b, &c.after, layers.1));
    out
}

pub fn bundle_lines(b: &Board, w: &Bundle, layer: usize) -> Vec<String> {
    let names: Vec<&str> = w.order.iter().map(|&n| b.net_name(n)).collect();
    let mut out = vec![format!("  bundle     {} lane(s) side by side on {}, {:.2} mm across and {:.1} mm long between the fans at its ends, from the left of the path: {}", w.order.len(), b.layers[layer], w.width, w.length, names.join(" "))];
    if !w.crossed.is_empty() {
        let mut c: Vec<&str> = w.crossed.iter().map(|&n| b.net_name(n)).collect();
        c.dedup();
        out.push(format!("  note       at the far end the pads stand in another order than the lanes arrive in ({}): they are joined as the router finds a way, across each other where there is another layer", c.join(" ")));
    }
    out
}

/// A corridor kept by name with its project (PCB-434): the words of the `route --link …
/// --corridor …` run that laid it, so that a whole routing of the board lays it again first.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub name: String,
    pub args: Vec<String>,
}

/// Where a board's corridors are kept: beside it.
pub fn saved_file(board: &std::path::Path) -> std::path::PathBuf {
    board.with_extension("corridors.json")
}

/// The corridors kept for a board, in the order they were named.
pub fn saved(board: &std::path::Path) -> Result<Vec<Saved>, String> {
    let f = saved_file(board);
    let Ok(text) = std::fs::read_to_string(&f) else { return Ok(Vec::new()) };
    let j = crate::json::Json::parse(&text).map_err(|e| format!("{}: {e}", f.display()))?;
    Ok(j.get("corridors")
        .map(|c| c.as_arr())
        .unwrap_or(&[])
        .iter()
        .filter_map(|c| Some(Saved { name: c.get("name")?.as_str()?.to_string(), args: c.get("args")?.as_arr().iter().filter_map(|w| w.as_str().map(String::from)).collect() }))
        .collect())
}

/// Write the corridors kept for a board; none left: the file goes.
pub fn save(board: &std::path::Path, list: &[Saved]) -> Result<(), String> {
    use crate::json::Json;
    let f = saved_file(board);
    if list.is_empty() {
        let _ = std::fs::remove_file(&f);
        return Ok(());
    }
    let j = Json::obj(vec![("corridors", Json::Arr(list.iter().map(|c| Json::obj(vec![("name", c.name.as_str().into()), ("args", Json::Arr(c.args.iter().map(|w| w.as_str().into()).collect()))])).collect()))]);
    std::fs::write(&f, j.pretty() + "\n").map_err(|e| format!("{}: {e}", f.display()))
}

/// Keep a corridor by name, in place of one of that name.
pub fn keep(board: &std::path::Path, c: Saved) -> Result<bool, String> {
    let mut list = saved(board)?;
    let had = match list.iter_mut().find(|x| x.name == c.name) {
        Some(x) => {
            *x = c;
            true
        }
        None => {
            list.push(c);
            false
        }
    };
    save(board, &list)?;
    Ok(had)
}

/// The nets a kept corridor's run named with `--link`.
pub fn link_words(args: &[String]) -> Vec<String> {
    args.windows(2).filter(|w| w[0] == "--link" || w[0] == "--pair").flat_map(|w| w[1].split(',').map(|s| s.trim().to_string()).collect::<Vec<_>>()).filter(|s| !s.is_empty()).collect()
}

/// A kept corridor as it is drawn: its path and the width of its strip, mm (the width given, or
/// twice the bundle's as a routing takes it). None when its words no longer read.
pub fn drawn(b: &Board, c: &Saved) -> Option<(Vec<Pt>, f64)> {
    let at = |flag: &str| c.args.iter().position(|w| w == flag).and_then(|i| c.args.get(i + 1));
    let path = parse(at("--corridor")?).ok()?;
    let width = match at("--corridor-width").and_then(|w| w.parse::<f64>().ok()) {
        Some(w) => w,
        None => {
            let nets = crate::link::nets_named(b, &link_words(&c.args)).ok()?;
            walls(b, &nets, &path, None).ok()?.width
        }
    };
    Some((path, width))
}

/// The strips the corridors kept for a board hold for their bundles, as fences for a run of other
/// nets: tracks and vias of those nets stay out of each strip, a bundle wide along its path, on
/// the layers the corridor was given (PCB-477). A corridor that shares a net with `nets` holds
/// nothing for this run. Each with the corridor's name.
pub fn reserved(b: &Board, kept: &[Saved], nets: &[usize]) -> Vec<(String, Vec<crate::board::Keepout>)> {
    let mut out = Vec::new();
    for c in kept {
        let Ok(own) = crate::link::nets_named(b, &link_words(&c.args)) else { continue };
        if own.is_empty() || own.iter().any(|n| nets.contains(n)) {
            continue;
        }
        let at = |flag: &str| c.args.iter().position(|w| w == flag).and_then(|i| c.args.get(i + 1));
        let Some(Ok(path)) = at("--corridor").map(|s| parse(s)) else { continue };
        let layers = match at("--on") {
            Some(on) => match crate::link::on_layers(b, on) {
                Ok(l) => l,
                Err(_) => continue,
            },
            None => b.all_layers(),
        };
        let h = bundle_width(b, &own) / 2.0;
        // In a ball field the lines go each its own way to its ball, not as a bundle: the strip is
        // held from the field's edge, as the corridor lays it.
        let (path, _, _) = out_of_fields(b, &path, 0.8, h);
        if path.len() < 2 {
            continue;
        }
        let fence = |poly: Vec<Pt>| crate::board::Keepout { poly, layers, no_tracks: true, no_vias: true, no_pour: false, no_parts: false };
        let mut f: Vec<crate::board::Keepout> = Vec::new();
        for w in path.windows(2) {
            let d = w[1] - w[0];
            if d.len() < 1e-9 {
                continue;
            }
            let n = Pt::new(-d.y, d.x) * (h / d.len());
            f.push(fence(turned(vec![w[0] + n, w[1] + n, w[1] - n, w[0] - n])));
        }
        // The bends: a round joint where two legs meet (the ends are left to the pads).
        let r = h / (std::f64::consts::PI / JOINT as f64).cos();
        for &p in &path[1..path.len() - 1] {
            f.push(fence(turned((0..JOINT).map(|k| p + crate::geom::rot(Pt::new(r, 0.0), 360.0 * k as f64 / JOINT as f64)).collect())));
        }
        out.push((c.name.clone(), f));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::peel;

    #[test]
    fn lanes_cross_over_to_an_order_that_one_change_of_layer_reaches() {
        assert!(peel(&[0, 1, 2, 3]).is_some());
        assert!(peel(&[3, 2, 1, 0]).is_some());
        assert!(peel(&[1, 3, 0, 2]).is_some());
        // The middle two swapped and the outer two kept: each lane would have to pass a via on
        // one layer or the other.
        assert!(peel(&[0, 2, 1, 3]).is_none());
        // What comes back holds every lane once.
        let seq = peel(&[2, 0, 3, 1, 4]).map(|s| s.iter().map(|x| x.0).collect::<Vec<_>>());
        if let Some(mut s) = seq {
            s.sort();
            assert_eq!(s, vec![0, 1, 2, 3, 4]);
        }
    }
}
