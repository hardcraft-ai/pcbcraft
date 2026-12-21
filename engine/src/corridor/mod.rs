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

mod walls;
mod flyby;
mod lanes;
mod escape;
mod change;
mod kept;
mod vias;
pub use walls::*;
pub use flyby::*;
pub use lanes::*;
use escape::*;
pub use change::*;
pub use kept::*;
pub use vias::*;

use crate::board::{Board, Keepout, PadKind, Track, Via, NO_NET};
use crate::geom::{Aabb, Pt};

/// Half the thickness of a wall, mm.
const WALL: f64 = 0.005;
/// Corners of the round joint at each point of the path.
const JOINT: usize = 16;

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
    /// How the lanes meet their pads at the start and at the end of the path.
    pub kinds: [End; 2],
}

/// How a bundle meets the pads at one end of its path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum End {
    /// The lanes stand as far apart as their pads, up to twice the bundle's own pitch, and come
    /// together over a fan.
    #[default]
    Fan,
    /// The lanes meet their pads at the bundle's own pitch: in a ball field, between rows no wider
    /// than the bundle.
    Straight,
    /// No pads: the lanes stop side by side, where the bundle goes on on another layer or the
    /// routing takes each line on to its pad.
    Open,
}

impl End {
    /// An end that meets pads, given as `Fan` or `Straight`; `Open` where `open`.
    pub fn open_or(open: bool, kind: End) -> End {
        if open {
            End::Open
        } else {
            kind
        }
    }
}

/// The pad of `net` nearest to `at`, of those a track on `layer` or a via can reach.
fn pad_near(pads: &[crate::board::AbsPad], net: usize, at: Pt) -> Option<&crate::board::AbsPad> {
    pads.iter().filter(|ap| ap.net == net && ap.kind != PadKind::NpThru).min_by(|x, y| x.shape.c.dist(at).total_cmp(&y.shape.c.dist(at)))
}

/// Why a bundle is not laid along a path.
#[derive(Clone, Debug, PartialEq)]
pub enum Refused {
    /// The path or the corridor will not do as given (its shape, its width); the words say why.
    Shape(String),
    /// Copper of other nets, the board's edge or a class's layers stand in the bundle's way:
    /// `things` names them (or the faults where nothing of another net is to be named).
    Blocked { width: f64, layer: String, things: Vec<String> },
    /// Still blocked after its legs were moved aside inside a corridor `corridor` mm wide.
    BlockedAside { blocked: Box<Refused>, corridor: f64 },
}

impl Refused {
    /// Something stands in the bundle's way (moved aside or not), as against a path or a
    /// corridor that will not do.
    pub fn is_blocked(&self) -> bool {
        !matches!(self, Refused::Shape(_))
    }

    /// What blocks the way, without the advice that ends the message.
    fn blocked_head(&self) -> String {
        match self {
            Refused::Blocked { width, layer, things } => format!(
                "--corridor: the way is not free for a bundle {width:.2} mm wide on {layer}: {}{}",
                things.iter().take(4).cloned().collect::<Vec<_>>().join("; "),
                if things.len() > 4 { format!(" and {} more", things.len() - 4) } else { String::new() }
            ),
            other => other.to_string(),
        }
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Refused::Shape(s) => f.write_str(s),
            Refused::Blocked { .. } => write!(f, "{}. Lead the path round what stands there, or move it", self.blocked_head()),
            Refused::BlockedAside { blocked, corridor } => write!(f, "{}. Moving its legs aside inside the corridor, {corridor:.2} mm wide, frees none of it: a wider corridor (--corridor-width) gives more room to look in", blocked.blocked_head()),
        }
    }
}

impl From<String> for Refused {
    fn from(s: String) -> Refused {
        Refused::Shape(s)
    }
}

impl From<&str> for Refused {
    fn from(s: &str) -> Refused {
        Refused::Shape(s.to_string())
    }
}

impl From<Refused> for String {
    fn from(r: Refused) -> String {
        r.to_string()
    }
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

impl Spec {
    /// A corridor from its parts as given, on the command line or by the app: the layers of
    /// `--on` by name, in the order named, and the path with points that repeat the one before
    /// taken out.
    pub fn from_parts(b: &Board, mut path: Vec<Pt>, width: Option<f64>, on: &[String], change_at: Option<Pt>) -> Result<Spec, String> {
        path.dedup_by(|a, c| a.dist(*c) < 1e-6);
        if path.len() < 2 {
            return Err("--corridor: a path of two points or more".into());
        }
        Ok(Spec { path, width, on: layer_list(b, on)?, change_at })
    }
}

/// The copper layers named (as F.Cu, or F), in the order named.
pub fn layer_list(b: &Board, on: &[String]) -> Result<Vec<usize>, String> {
    on.iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .map(|l| b.layers.iter().position(|x| x == l || x.trim_end_matches(".Cu") == l).ok_or_else(|| format!("--on {l}: the board's copper layers are {}", b.layers.join(" "))))
        .collect()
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
        let mut end_vias: Vec<Via> = Vec::new();
        for (nets, &layer) in groups.iter().zip(&layers) {
            // The path is where the bundle should go, the width how far from it it may: a lane
            // that would run into other copper moves its leg aside inside the strip.
            let mut cut_here = [false, false];
            let (mut bundle, way, aside) = match corridor::fit(&bare, nets, &path, layer, ask.width, ask.gap, c.width) {
                Err(e) if e.is_blocked() && !fields.is_empty() => {
                    if !told {
                        for (part, at) in &fields {
                            say(format!("  field      the path ends in {part}'s ball field, where the bundle finds no free way to the balls: it ends at the field's edge, at {:.2},{:.2}, and the routing takes each line from there to its ball", at.x, at.y));
                        }
                        told = true;
                    }
                    cut_here = open;
                    corridor::fit_open(&bare, nets, &cut, layer, ask.width, ask.gap, c.width, open.map(|o| End::open_or(o, End::Fan)))?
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
            // An end at a ball field: each lane ends in a via of its own before it, so that the
            // lines in the middle are not shut in by their neighbours' (PCB-475).
            for e in 0..2 {
                if std::env::var("PCBCRAFT_END_VIAS").is_err() || !corridor::ends_at_balls(&bare, nets, &bundle, &way, e, cut_here[e], 0.8) {
                    continue;
                }
                let at = if e == 0 { way[0] } else { way[way.len() - 1] };
                match corridor::end_in_vias(&bare, nets, &bundle, &way, e, ask.gap, ask.via) {
                    Ok((tracks, vias)) => {
                        say(format!("  end vias   at the ball field by {:.2},{:.2}: each of the {} lanes ends in a via of its own, staggered, and goes on from it to its ball on any layer", at.x, at.y, nets.len()));
                        bundle.tracks = tracks;
                        bare.vias.extend(vias.iter().cloned());
                        end_vias.extend(vias);
                    }
                    Err(why) => say(format!("  end vias   none at the ball field by {:.2},{:.2}: {why}; the lanes end side by side", at.x, at.y)),
                }
            }
            bare.tracks.extend(bundle.tracks.iter().cloned());
            lanes.extend(bundle.tracks);
        }
        (ask.lanes, ask.vias, ask.anew) = (lanes, end_vias, true);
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
    ask.away = away.clone();
    Ok(Prepared { walls, away, width: c.width })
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
