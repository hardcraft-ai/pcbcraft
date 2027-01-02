// SPDX-License-Identifier: Apache-2.0
//! Design rule check on the finished geometry: clearances, board edge, connectivity and courtyards.
//!
//! The check works on exact shapes and shares no code with the router's grid, so it is an
//! independent judge of what the router produced.

use crate::board::*;
use crate::geom::*;
use crate::json::Json;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct Violation {
    pub kind: &'static str,
    pub nets: (usize, usize),
    pub at: Pt,
    pub actual: f64,
    pub required: f64,
    pub what: String,
}

/// A corner where two tracks of a net meet end to end, at a right angle or sharper.
#[derive(Clone, Debug, PartialEq)]
pub struct Corner {
    pub at: Pt,
    pub layer: usize,
    pub net: usize,
    pub acute: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub violations: Vec<Violation>,
    /// Missing connections: (net, number of links still needed).
    pub unconnected: Vec<(usize, usize)>,
    /// One line per missing link, for drawing.
    pub airwires: Vec<(Pt, Pt, usize)>,
    pub nets_total: usize,
    pub track_length: f64,
    pub vias: usize,
    /// Corners sharper than a right angle within a net.
    pub acute_corners: usize,
    pub right_corners: usize,
    /// Where those corners are, the acute ones first.
    pub corners: Vec<Corner>,
    /// Parts beside the board, not placed yet, and the faults among them, which are left out of
    /// `violations`: they are no fault of the board.
    pub waiting: usize,
    pub waiting_faults: usize,
}

impl Report {
    pub fn missing_links(&self) -> usize {
        self.unconnected.iter().map(|u| u.1).sum()
    }

    pub fn count(&self, kind: &str) -> usize {
        self.violations.iter().filter(|v| v.kind == kind).count()
    }

    /// Courtyard overlaps that no placement can change or that are meant: between two locked parts,
    /// put so by the designer (a probe by a guide pin), and of a part with a locked part the size
    /// of the board (an outline or edge connector footprint), which the placers take for no
    /// obstacle as a whole: only its pads are.
    pub fn courtyard_fixed(&self, board: &Board) -> usize {
        let locked: std::collections::HashSet<&str> = board.parts.iter().filter(|p| p.locked).map(|p| p.refdes.as_str()).collect();
        let board_area = if board.edges.is_empty() { f64::INFINITY } else { board.bbox().area() };
        let whole: std::collections::HashSet<&str> = board.parts.iter().filter(|p| p.locked && p.abs_body().area() >= 0.4 * board_area).map(|p| p.refdes.as_str()).collect();
        self.violations.iter().filter(|v| v.kind == "courtyard" && (v.what.split(" – ").all(|r| locked.contains(r)) || v.what.split(" – ").any(|r| whole.contains(r)))).count()
    }

    /// The faults that make a board wrong to make: copper too near (holes too), off the edge, in
    /// a keep-out, a via beside a pad.
    pub fn faults(&self) -> usize {
        self.violations.iter().filter(|v| is_fault(v.kind)).count()
    }

    pub fn clean(&self) -> bool {
        self.violations.is_empty() && self.unconnected.is_empty()
    }

    pub fn to_json(&self, board: &Board) -> Json {
        Json::obj(vec![
            ("nets", self.nets_total.into()),
            ("unconnected_links", self.missing_links().into()),
            ("waiting_parts", self.waiting.into()),
            ("waiting_faults", self.waiting_faults.into()),
            ("unconnected_nets", self.unconnected.len().into()),
            ("clearance", self.count("clearance").into()),
            ("edge", self.count("edge").into()),
            ("courtyard", self.count("courtyard").into()),
            ("keepout", self.count("keepout").into()),
            ("via_pad", self.count("via_pad").into()),
            ("hole_to_hole", self.count("hole_to_hole").into()),
            ("dangling", self.count("dangling").into()),
            ("track_mm", ((self.track_length * 10.0).round() / 10.0).into()),
            ("vias", self.vias.into()),
            ("acute_corners", self.acute_corners.into()),
            ("right_corners", self.right_corners.into()),
            ("necks", crate::widen::necks(board).stretches.into()),
            ("narrow_mm", ((crate::widen::necks(board).narrow_mm * 10.0).round() / 10.0).into()),
            (
                "narrow_by_class",
                Json::Arr(
                    crate::widen::necks(board)
                        .by_class
                        .iter()
                        .map(|(c, narrow, of)| Json::obj(vec![("class", c.as_str().into()), ("narrow_mm", ((narrow * 10.0).round() / 10.0).into()), ("track_mm", ((of * 10.0).round() / 10.0).into())]))
                        .collect(),
                ),
            ),
            ("thin_ground", crate::classes::thin_grounds(board).map(Json::from).unwrap_or(Json::Null)),
            (
                "corners",
                Json::Arr(
                    self.corners
                        .iter()
                        .take(400)
                        .map(|c| {
                            Json::obj(vec![
                                ("kind", if c.acute { "acute" } else { "right" }.into()),
                                ("net", board.net_name(c.net).into()),
                                ("layer", board.layers.get(c.layer).cloned().unwrap_or_default().into()),
                                ("x", c.at.x.into()),
                                ("y", c.at.y.into()),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "violations",
                Json::Arr(
                    self.violations
                        .iter()
                        .take(200)
                        .map(violation_json)
                        .collect(),
                ),
            ),
            (
                "unconnected",
                Json::Arr(
                    self.unconnected
                        .iter()
                        .map(|(n, k)| Json::obj(vec![("net", board.net_name(*n).into()), ("links", (*k).into())]))
                        .collect(),
                ),
            ),
            ("open", self.open_links(board)),
        ])
    }

    /// Where each missing link is: its two ends, with the pad standing at each end when there is one.
    fn open_links(&self, board: &Board) -> Json {
        let pads = board.abs_pads();
        let end = |p: Pt, net: usize| {
            let mut v = vec![("x", ((p.x * 1e4).round() / 1e4).into()), ("y", ((p.y * 1e4).round() / 1e4).into())];
            if let Some(ap) = pads.iter().find(|ap| ap.net == net && ap.shape.sdf(p) <= 1e-6) {
                v.push(("pad", format!("{}.{}", board.parts[ap.part].refdes, board.parts[ap.part].pads[ap.pad].name).into()));
            }
            Json::obj(v)
        };
        Json::Arr(self.airwires.iter().take(200).map(|&(a, b, net)| Json::obj(vec![("net", board.net_name(net).into()), ("from", end(a, net)), ("to", end(b, net))])).collect())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Kind {
    Pad(usize),
    Seg(usize),
    Via(usize),
}

struct Item {
    kind: Kind,
    net: usize,
    layers: u32,
    bb: Aabb,
}

struct Ctx<'a> {
    b: &'a Board,
    pads: Vec<AbsPad>,
}

impl Ctx<'_> {
    /// Copper to copper distance; negative when the shapes overlap.
    fn gap(&self, a: &Item, b: &Item) -> f64 {
        let (a, b) = if a.kind <= b.kind { (a, b) } else { (b, a) };
        match (a.kind, b.kind) {
            (Kind::Pad(i), Kind::Pad(j)) => {
                let (p, q) = (&self.pads[i], &self.pads[j]);
                p.shape.sdf(q.shape.c) - q.shape.hx.min(q.shape.hy)
            }
            (Kind::Pad(i), Kind::Seg(j)) => {
                let t = &self.b.tracks[j];
                self.pads[i].shape.dist_seg(t.a, t.b) - t.width / 2.0
            }
            (Kind::Pad(i), Kind::Via(j)) => {
                let v = &self.b.vias[j];
                self.pads[i].shape.sdf(v.pos) - v.dia / 2.0
            }
            (Kind::Seg(i), Kind::Seg(j)) => {
                let (t, u) = (&self.b.tracks[i], &self.b.tracks[j]);
                dist_seg_seg(t.a, t.b, u.a, u.b) - (t.width + u.width) / 2.0
            }
            (Kind::Seg(i), Kind::Via(j)) => {
                let (t, v) = (&self.b.tracks[i], &self.b.vias[j]);
                dist_pt_seg(v.pos, t.a, t.b) - t.width / 2.0 - v.dia / 2.0
            }
            (Kind::Via(i), Kind::Via(j)) => {
                let (v, w) = (&self.b.vias[i], &self.b.vias[j]);
                v.pos.dist(w.pos) - (v.dia + w.dia) / 2.0
            }
            _ => f64::INFINITY,
        }
    }

    fn name(&self, it: &Item) -> String {
        match it.kind {
            Kind::Pad(i) => {
                let p = &self.pads[i];
                format!("pad {}.{}", self.b.parts[p.part].refdes, self.b.parts[p.part].pads[p.pad].name)
            }
            Kind::Seg(_) => format!("track {}", self.b.net_name(it.net)),
            Kind::Via(_) => format!("via {}", self.b.net_name(it.net)),
        }
    }
}

fn find(uf: &mut [usize], mut i: usize) -> usize {
    while uf[i] != i {
        uf[i] = uf[uf[i]];
        i = uf[i];
    }
    i
}

/// Whether a piece of poured copper (its outline, and the box round it) joins a pad or a via. The
/// pour stops at a drilled hole and may reach a pad by narrow spokes only, so the shape is looked
/// at all over its copper, not at its middle alone. A pour that overlaps the pad anywhere joins it,
/// as KiCad's connectivity has it: a long pad reached only at its very end too (GitHub #21). The
/// pad is looked at every 0.05 mm, and a corner of the pour standing in the pad counts.
pub(crate) fn pour_joins(poly: &[Pt], (lo, hi): (Pt, Pt), shape: &RBox) -> bool {
    let bb = shape.aabb();
    if hi.x < bb.lo.x || lo.x > bb.hi.x || hi.y < bb.lo.y || lo.y > bb.hi.y {
        return false;
    }
    let within = |p: Pt| p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y && point_in_poly(p, poly);
    let (nx, ny) = (((bb.w() / 0.05).ceil() as usize).clamp(6, 64), ((bb.h() / 0.05).ceil() as usize).clamp(6, 64));
    poly.iter().any(|&v| shape.sdf(v) < -0.01)
        || (0..=nx).any(|i| {
            (0..=ny).any(|j| {
                let q = Pt::new(bb.lo.x + bb.w() * i as f64 / nx as f64, bb.lo.y + bb.h() * j as f64 / ny as f64);
                shape.sdf(q) < -0.01 && within(q)
            })
        })
}

/// Whether two pieces of poured copper of one net on one layer, each with the box round it, meet:
/// a zone that gives way to another of its net is poured right up to it, so to touch is enough.
fn pours_meet(a: &[Pt], (alo, ahi): (Pt, Pt), b: &[Pt], (blo, bhi): (Pt, Pt)) -> bool {
    const TOUCH: f64 = 0.002;
    if ahi.x < blo.x - TOUCH || alo.x > bhi.x + TOUCH || ahi.y < blo.y - TOUCH || alo.y > bhi.y + TOUCH {
        return false;
    }
    let edge = |p: &[Pt], i: usize| (p[i], p[(i + 1) % p.len()]);
    let near = |(p, q): (Pt, Pt), lo: Pt, hi: Pt| p.x.max(q.x) >= lo.x - TOUCH && p.x.min(q.x) <= hi.x + TOUCH && p.y.max(q.y) >= lo.y - TOUCH && p.y.min(q.y) <= hi.y + TOUCH;
    let eb: Vec<(Pt, Pt)> = (0..b.len()).map(|i| edge(b, i)).filter(|&e| near(e, alo, ahi)).collect();
    point_in_poly(a[0], b)
        || point_in_poly(b[0], a)
        || (0..a.len()).map(|i| edge(a, i)).filter(|&e| near(e, blo, bhi)).any(|e| eb.iter().any(|&f| near(e, Pt::new(f.0.x.min(f.1.x), f.0.y.min(f.1.y)), Pt::new(f.0.x.max(f.1.x), f.0.y.max(f.1.y))) && dist_seg_seg(e.0, e.1, f.0, f.1) <= TOUCH))
}

/// How far a via keeps from a surface pad of its own net, copper to copper, mm: the paste printed
/// on the pad must not run into the hole. A via covered by solder mask needs a web of mask between
/// it and the pad's opening; one left open in the mask needs more, since solder wicks into it.
/// 0.1 mm for a covered via is the web the usual dog-bone of a 0.8 mm ball field leaves (a ball of
/// 0.4 mm, a via of 0.45 mm between four of them: 0.14 mm; boards made so keep 0.10 to 0.14 mm).
/// A fab's own least web of mask is asked before a board goes to production.
/// Courtyards may touch, and overlap by no more than this, mm: KiCad's own check counts any overlap
/// of its nanometre grid.
pub const COURTYARD_TOL: f64 = 0.00005;
pub const VIA_PAD_GAP: f64 = 0.10;
pub const VIA_PAD_GAP_OPEN: f64 = 0.25;

/// Vias with their centre in a small surface pad, such as a ball's: meant so, and made only when
/// filled and capped. Vias in a large pad or in a chip's heat pad are left out: they are common open.
pub fn vias_in_pads(board: &Board) -> usize {
    let pads: Vec<_> = board.abs_pads().into_iter().filter(|p| p.kind == PadKind::Smd).collect();
    let nl = board.layers.len();
    board.vias.iter().filter(|v| pads.iter().any(|p| p.net == v.net && p.layers & v.layer_mask(nl) != 0 && 2.0 * p.shape.hx.min(p.shape.hy) < 3.0 * v.dia && p.shape.sdf(v.pos) <= 0.0 && !board.heat_pad(p.part, p.pad))).count()
}

/// The gap a via keeps from a surface pad on these layers, as the board covers its vias.
/// Whether a via stands in a surface pad (its centre in the pad): a via in the pad, filled and
/// capped by the fab, whose neighbours' paste has nothing to run into.
pub fn via_in_a_pad(pads: &[crate::board::AbsPad], v: &crate::board::Via, nl: usize) -> bool {
    pads.iter().any(|p| p.kind == PadKind::Smd && p.layers & v.layer_mask(nl) != 0 && p.shape.sdf(v.pos) <= 1e-6)
}

pub fn via_pad_gap(board: &Board, pad_layers: u32) -> f64 {
    let n = board.layers.len();
    let open = (pad_layers & 1 != 0 && board.open_vias[0]) || (n > 1 && pad_layers & (1 << (n - 1)) != 0 && board.open_vias[1]);
    if open {
        VIA_PAD_GAP_OPEN
    } else {
        VIA_PAD_GAP
    }
}

pub fn check(board: &Board) -> Report {
    check_for(board, false, Planes::Outline)
}

/// [`check`] of a board whose fills are those of its copper, as a file KiCad or `pcbcraft fill`
/// has just poured: a plane then joins what its poured pieces join, not all that stands inside
/// its outline, and a pin on a piece that vias have cut off is open (PCB-574). Not for a board
/// whose copper has changed since: its fills know nothing of a new via.
pub fn check_poured(board: &Board) -> Report {
    check_for(board, false, Planes::Filled)
}

/// How many links are open, as [`check`] counts them, without the rest of what it looks at.
pub fn open_links(board: &Board) -> usize {
    check_for(board, true, Planes::Outline).missing_links()
}

/// The nets with links open when each plane joins what its copper would once poured round the
/// board's copper as it is now (`torn::Pour`), by net.
pub(crate) fn open_by_pour(board: &Board, pour: &crate::torn::Pour) -> HashMap<usize, usize> {
    check_for(board, true, Planes::Pour(pour)).unconnected.into_iter().collect()
}

/// The surface pads of a net that none of its copper comes to: no track or via of the net on the
/// pad, nor a pour. Part and pad of each.
pub fn bare_pads(b: &Board, net: usize) -> Vec<(usize, usize)> {
    let on = |layers: u32, l: usize| layers & (1 << l) != 0;
    let pads = b.abs_pads();
    let bare = |p: &AbsPad| {
        // A line comes to the pad when it ends on it, or passes over its middle.
        let inner = p.shape.hx.min(p.shape.hy);
        let meets = |a: Pt, c: Pt, half: f64| p.shape.sdf(a) <= half || p.shape.sdf(c) <= half || dist_pt_seg(p.shape.c, a, c) <= inner + half;
        let track = || b.tracks.iter().any(|t| t.net == net && on(p.layers, t.layer) && meets(t.a, t.b, t.width / 2.0));
        let via = || b.vias.iter().any(|v| v.net == net && p.shape.sdf(v.pos) <= v.dia / 2.0);
        let poured = |f: &[Pt]| point_in_poly(p.shape.c, f) || (0..f.len()).any(|i| meets(f[i], f[(i + 1) % f.len()], 0.0));
        let pour = || b.zones.iter().filter(|z| z.net == net).flat_map(|z| &z.fills).any(|(l, f)| on(p.layers, *l) && poured(f));
        !track() && !via() && !pour()
    };
    pads.iter().filter(|p| p.net == net && p.kind == PadKind::Smd && bare(p)).map(|p| (p.part, p.pad)).collect()
}

/// The nets with links open as [`check`] counts them, by net.
pub(crate) fn open_by_outline(board: &Board) -> HashMap<usize, usize> {
    check_for(board, true, Planes::Outline).unconnected.into_iter().collect()
}

/// What tells which pins a plane joins.
enum Planes<'a> {
    /// The outline of its zone: all that stands in it.
    Outline,
    /// The fills of the file.
    Filled,
    /// The copper a pour would leave, reckoned.
    Pour(&'a crate::torn::Pour),
}

/// [`check`], or with `links` only what it needs to say which links are open: what tidies a net
/// asks that after each piece it takes up, and the rest of the check took the most of its time.
/// `planes` says what a plane joins.
fn check_for(board: &Board, links: bool, planes: Planes) -> Report {
    let poured = matches!(planes, Planes::Filled);
    let rules = &board.rules;
    let ctx = Ctx { b: board, pads: board.abs_pads() };
    let mut items: Vec<Item> = Vec::new();
    for (i, p) in ctx.pads.iter().enumerate() {
        items.push(Item { kind: Kind::Pad(i), net: p.net, layers: p.layers, bb: p.shape.aabb() });
    }
    for (i, t) in board.tracks.iter().enumerate() {
        let mut bb = Aabb::empty();
        bb.add(t.a);
        bb.add(t.b);
        items.push(Item { kind: Kind::Seg(i), net: t.net, layers: 1 << t.layer, bb: bb.grow(t.width / 2.0) });
    }
    for (i, v) in board.vias.iter().enumerate() {
        let mut bb = Aabb::empty();
        bb.add(v.pos);
        items.push(Item { kind: Kind::Via(i), net: v.net, layers: v.layer_mask(board.layers.len()), bb: bb.grow(v.dia / 2.0) });
    }

    let mut rep = Report { track_length: board.track_length(), vias: board.vias.len(), ..Default::default() };
    let reach = board.classes.iter().map(|c| c.clearance).fold(rules.clearance.max(rules.hole_clearance).max(VIA_PAD_GAP_OPEN), f64::max);
    const CELL: f64 = 2.0;
    let cell = |v: f64| (v / CELL).floor() as i64;
    let mut buckets: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, it) in items.iter().enumerate() {
        let bb = it.bb.grow(reach / 2.0 + 1e-6);
        for cy in cell(bb.lo.y)..=cell(bb.hi.y) {
            for cx in cell(bb.lo.x)..=cell(bb.hi.x) {
                buckets.entry((cx, cy)).or_default().push(i);
            }
        }
    }
    let mut keys: Vec<(i64, i64)> = buckets.keys().cloned().collect();
    keys.sort();

    let mut uf: Vec<usize> = (0..items.len()).collect();
    for key in keys {
        let list = &buckets[&key];
        for (k, &i) in list.iter().enumerate() {
            for &j in &list[k + 1..] {
                let (a, b) = (&items[i], &items[j]);
                if a.layers & b.layers == 0 {
                    continue;
                }
                let (ga, gb) = (a.bb.grow(reach / 2.0 + 1e-6), b.bb.grow(reach / 2.0 + 1e-6));
                let (ox, oy) = (ga.lo.x.max(gb.lo.x), ga.lo.y.max(gb.lo.y));
                if ox > ga.hi.x.min(gb.hi.x) || oy > ga.hi.y.min(gb.hi.y) {
                    continue;
                }
                // A pair that spans several buckets is handled in one of them only.
                if (cell(ox), cell(oy)) != key {
                    continue;
                }
                let same_net = a.net == b.net && a.net != NO_NET;
                let one_part = matches!((a.kind, b.kind), (Kind::Pad(p), Kind::Pad(q)) if ctx.pads[p].part == ctx.pads[q].part);
                if one_part && !same_net {
                    continue; // the spacing of a footprint's own pads is its maker's
                }
                let gap = ctx.gap(a, b);
                if same_net {
                    if gap <= 1e-6 {
                        let (ri, rj) = (find(&mut uf, i), find(&mut uf, j));
                        uf[ri] = rj;
                    }
                    // A via close beside a surface pad of its net takes the pad's paste. One with
                    // its centre in the pad is meant to be there (thermal vias, via in pad).
                    if let (Kind::Pad(p), Kind::Via(v)) | (Kind::Via(v), Kind::Pad(p)) = (a.kind, b.kind) {
                        let pad = &ctx.pads[p];
                        let need = via_pad_gap(board, pad.layers);
                        if pad.kind == PadKind::Smd && pad.shape.sdf(board.vias[v].pos) > 0.0 && gap < need - 1e-6 && !via_in_a_pad(&ctx.pads, &board.vias[v], board.layers.len()) {
                            rep.violations.push(Violation {
                                kind: "via_pad",
                                nets: (a.net, b.net),
                                at: board.vias[v].pos,
                                actual: gap.max(0.0),
                                required: need,
                                what: format!("{} – {}: the pad's paste would run into the via", ctx.name(a), ctx.name(b)),
                            });
                        }
                    }
                    continue;
                }
                let hole = |it: &Item| matches!(it.kind, Kind::Pad(p) if ctx.pads[p].kind == PadKind::NpThru);
                // A drilled hole wants the board's hole clearance from any copper of another net
                // to its edge, as KiCad checks it: past the ring round it, what is left of that.
                let ring = |it: &Item| match it.kind {
                    Kind::Via(v) => Some((board.vias[v].dia - board.vias[v].drill) / 2.0),
                    Kind::Pad(p) if ctx.pads[p].kind == PadKind::Thru && ctx.pads[p].drill > 0.0 => Some(ctx.pads[p].ring),
                    _ => None,
                };
                let by_hole = [ring(a), ring(b)].into_iter().flatten().map(|r| rules.hole_clearance - r).fold(0.0, f64::max);
                let need = if hole(a) || hole(b) { rules.hole_clearance } else { board.pair_clearance(a.net, b.net).max(by_hole) };
                if gap < need - 1e-6 {
                    rep.violations.push(Violation {
                        kind: "clearance",
                        nets: (a.net, b.net),
                        at: Pt::new(ox, oy),
                        actual: gap,
                        required: need,
                        what: format!("{} – {}", ctx.name(a), ctx.name(b)),
                    });
                }
            }
        }
    }

    // A zone on a plane layer joins the vias and through-hole pads of its net that stand inside
    // its outline, and no others. Zones of one net that overlap on a layer are one piece of
    // copper. This trusts each fill to be in one piece, until there is a fill to look at
    // (`poured`): then what the pieces join is counted below, and the outline joins nothing.
    let plane_mask = board.plane_layer_mask();
    let keepouts = board.drawn_keepouts();
    let nz = board.zones.len();
    let mut piece: Vec<usize> = (0..nz).collect();
    for a in 0..nz {
        for b in a + 1..nz {
            let (za, zb) = (&board.zones[a], &board.zones[b]);
            let inside = |x: &Zone, y: &Zone| x.polys.iter().flatten().any(|p| y.polys.iter().any(|poly| point_in_poly(*p, poly)));
            if za.net == zb.net && za.layers & zb.layers & plane_mask != 0 && (inside(za, zb) || inside(zb, za)) {
                let (ra, rb) = (find(&mut piece, a), find(&mut piece, b));
                piece[ra] = rb;
            }
        }
    }
    let mut zone_root: HashMap<usize, usize> = HashMap::new();
    let mut pour_root: HashMap<(usize, u32), usize> = HashMap::new();
    for (i, it) in items.iter().enumerate() {
        if it.net == NO_NET || board.zone_layers(it.net) & plane_mask == 0 {
            continue;
        }
        let (at, layers) = match it.kind {
            Kind::Via(v) => (board.vias[v].pos, it.layers & plane_mask),
            Kind::Pad(p) if ctx.pads[p].kind == PadKind::Thru => (ctx.pads[p].shape.c, plane_mask),
            Kind::Pad(p) => (ctx.pads[p].shape.c, it.layers & plane_mask),
            Kind::Seg(t) => {
                // A track on a plane layer that ends in the pour of its net is joined by it.
                if let Planes::Pour(pour) = planes {
                    let t = &board.tracks[t];
                    for part in [t.a, t.b].iter().filter(|_| plane_mask & (1 << t.layer) != 0).flat_map(|&e| pour.parts(t.layer, it.net, &RBox::circle(e, t.width / 2.0))) {
                        let r = *pour_root.entry((t.layer, part)).or_insert(i);
                        let (ri, rr) = (find(&mut uf, i), find(&mut uf, r));
                        uf[ri] = rr;
                    }
                }
                continue;
            }
        };
        for l in (0..board.layers.len()).filter(|l| layers & (1 << l) != 0) {
            let Some(z) = board.zone_at(at, l, &keepouts).filter(|&z| board.zones[z].net == it.net) else { continue };
            if poured && !board.zones[z].fills.is_empty() {
                continue;
            }
            if let Planes::Pour(pour) = planes {
                let shape = match it.kind {
                    Kind::Via(v) => RBox::circle(at, board.vias[v].dia / 2.0),
                    Kind::Pad(p) => ctx.pads[p].shape,
                    Kind::Seg(_) => continue,
                };
                for part in pour.parts(l, it.net, &shape) {
                    let r = *pour_root.entry((l, part)).or_insert(i);
                    let (ri, rr) = (find(&mut uf, i), find(&mut uf, r));
                    uf[ri] = rr;
                }
                continue;
            }
            let z = find(&mut piece, z);
            let ri = find(&mut uf, i);
            match zone_root.get(&z) {
                Some(&r) => {
                    let rr = find(&mut uf, r);
                    uf[ri] = rr;
                }
                None => {
                    zone_root.insert(z, ri);
                }
            }
        }
    }

    // Where the file holds the copper KiCad poured, the pour itself says what it joins: every
    // piece of it is one conductor, and whatever of its net stands in it (a via, a pad, the end
    // of a track on its layer) is joined through it. This is how a ground pour on an outer layer
    // connects, which no outline can tell.
    type Piece<'a> = ((usize, usize), &'a [Pt], (Pt, Pt), usize);
    let mut pieces: Vec<Piece> = Vec::new();
    for z in &board.zones {
        for (l, poly) in &z.fills {
            // The pour reckoned takes the place of a plane's old fill.
            if matches!(planes, Planes::Pour(_)) && plane_mask & (1 << l) != 0 {
                continue;
            }
            let bit = 1u32 << l;
            let (mut lo, mut hi) = (poly[0], poly[0]);
            for p in poly {
                lo = Pt::new(lo.x.min(p.x), lo.y.min(p.y));
                hi = Pt::new(hi.x.max(p.x), hi.y.max(p.y));
            }
            let within = |p: Pt| p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y && point_in_poly(p, poly);
            let mut root: Option<usize> = None;
            if poured {
                // Pieces of two zones of a net that meet are one conductor, with a pin in each
                // of them or not.
                let me = uf.len();
                uf.push(me);
                root = Some(me);
                for &(_, other, ob, node) in pieces.iter().filter(|q| q.0 == (z.net, *l)) {
                    if pours_meet(poly, (lo, hi), other, ob) {
                        let (a, b) = (find(&mut uf, me), find(&mut uf, node));
                        uf[a] = b;
                    }
                }
                pieces.push(((z.net, *l), poly, (lo, hi), me));
            }
            for (i, it) in items.iter().enumerate() {
                if it.net != z.net {
                    continue;
                }
                let touches = |shape: &RBox| pour_joins(poly, (lo, hi), shape);
                let hit = match it.kind {
                    Kind::Via(v) => it.layers & bit != 0 && touches(&RBox::circle(board.vias[v].pos, board.vias[v].dia / 2.0)),
                    Kind::Pad(p) => (ctx.pads[p].kind == PadKind::Thru || it.layers & bit != 0) && touches(&ctx.pads[p].shape),
                    Kind::Seg(t) => board.tracks[t].layer == *l && (within(board.tracks[t].a) || within(board.tracks[t].b)),
                };
                if !hit {
                    continue;
                }
                let ri = find(&mut uf, i);
                match root {
                    Some(r) => {
                        let rr = find(&mut uf, r);
                        uf[ri] = rr;
                    }
                    None => root = Some(ri),
                }
            }
        }
    }

    if !links {
        off_limits(&ctx, &items, &mut rep);
    }

    // Connectivity: every net's pads must end up in one piece of copper.
    let mut by_net: Vec<Vec<usize>> = vec![Vec::new(); board.nets.len()];
    for (i, it) in items.iter().enumerate() {
        if let Kind::Pad(p) = it.kind {
            if it.net != NO_NET && it.net < by_net.len() && ctx.pads[p].kind != PadKind::NpThru {
                by_net[it.net].push(i);
            }
        }
    }
    for (net, pads) in by_net.iter().enumerate() {
        if pads.len() < 2 {
            continue;
        }
        rep.nets_total += 1;
        let mut groups: Vec<(usize, Vec<Pt>)> = Vec::new();
        for &i in pads {
            let root = find(&mut uf, i);
            let c = match items[i].kind {
                Kind::Pad(p) => ctx.pads[p].shape.c,
                _ => unreachable!(),
            };
            match groups.iter_mut().find(|g| g.0 == root) {
                Some(g) => g.1.push(c),
                None => groups.push((root, vec![c])),
            }
        }
        if groups.len() > 1 {
            rep.unconnected.push((net, groups.len() - 1));
            if links {
                continue;
            }
            // Join the pieces greedily, nearest first, to show what is missing.
            let mut joined: Vec<Pt> = groups[0].1.clone();
            let mut rest: Vec<Vec<Pt>> = groups[1..].iter().map(|g| g.1.clone()).collect();
            while !rest.is_empty() {
                let mut best = (f64::INFINITY, 0, Pt::default(), Pt::default());
                for (gi, g) in rest.iter().enumerate() {
                    for &p in g {
                        for &q in &joined {
                            let d = p.dist(q);
                            if d < best.0 {
                                best = (d, gi, q, p);
                            }
                        }
                    }
                }
                rep.airwires.push((best.2, best.3, net));
                joined.extend(rest.remove(best.1));
            }
        }
    }

    if links {
        return rep;
    }

    // Courtyards of parts on the same side must not overlap, and no pin may come through under a
    // part on the other side; where the board's courtyards are
    // shared (a trial, PCB-408), no pad or body of a part may stand on the courtyard of another.
    for i in 0..board.parts.len() {
        for j in i + 1..board.parts.len() {
            let (p, q) = (&board.parts[i], &board.parts[j]);
            let (a, b) = (p.abs_body(), q.abs_body());
            // What stands wholly inside a frame (a shield's walls) is not on it.
            let ov = p.clashes(q, COURTYARD_TOL, board.rules.shared_yards);
            if ov > 0.0 {
                rep.violations.push(Violation {
                    kind: "courtyard",
                    nets: (NO_NET, NO_NET),
                    at: Pt::new(a.lo.x.max(b.lo.x), a.lo.y.max(b.lo.y)),
                    actual: -ov,
                    required: 0.0,
                    what: format!("{} – {}", p.refdes, q.refdes),
                });
            }
        }
    }

    corners(board, &ctx.pads, &mut rep);
    for (i, e) in dangling(board) {
        let t = &board.tracks[i];
        rep.violations.push(Violation { kind: "dangling", nets: (t.net, t.net), at: e, actual: 0.0, required: 0.0, what: format!("track of {} on {} ends in nothing", board.net_name(t.net), board.layers[t.layer]) });
    }
    // A via that joins copper on one layer or none, as KiCad warns of it (GitHub #21).
    for (i, items, _) in dangling_vias(board) {
        let v = &board.vias[i];
        let what = if items == 0 { "joins nothing" } else { "ends a track and joins it to nothing" };
        rep.violations.push(Violation { kind: "dangling", nets: (v.net, v.net), at: v.pos, actual: 0.0, required: 0.0, what: format!("via of {} {what}", board.net_name(v.net)) });
    }
    // And one that tracks meet, all of them and what else meets it on one layer: a pad and the
    // track out of it, so that the hole carries nothing (KiCad's via_dangling). One track alone is
    // said above; a via that only a pad or a zone meets stands in a pad or stitches by intent.
    for (i, items, tracks, layers) in via_meetings(board, None) {
        if tracks >= 1 && items >= 2 && layers == 1 {
            let v = &board.vias[i];
            rep.violations.push(Violation { kind: "dangling", nets: (v.net, v.net), at: v.pos, actual: 0.0, required: 0.0, what: format!("via of {} joins copper on one layer only: the hole carries nothing", board.net_name(v.net)) });
        }
    }
    // Holes nearer each other than the fab drills them, of any nets, a via on a via too.
    rep.violations.extend(hole_to_hole(board));
    let waiting = board.waiting();
    rep.waiting = waiting.iter().filter(|w| **w).count();
    if rep.waiting > 0 {
        let piles: Vec<Aabb> = board.parts.iter().zip(&waiting).filter(|(_, w)| **w).map(|(p, _)| p.abs_body().grow(reach)).collect();
        let before = rep.violations.len();
        rep.violations.retain(|v| !piles.iter().any(|b| b.contains(v.at)));
        rep.waiting_faults = before - rep.violations.len();
    }
    rep
}

/// Copper too near the board's edge or where none may be, and parts where no part may stand.
fn off_limits(ctx: &Ctx, items: &[Item], rep: &mut Report) {
    let (board, rules) = (ctx.b, &ctx.b.rules);
    // Copper against the board edge.
    for it in items {
        let (d, at) = match it.kind {
            Kind::Seg(i) => {
                let t = &board.tracks[i];
                let d = board.edges.iter().map(|e| dist_seg_seg(t.a, t.b, e.0, e.1)).fold(f64::INFINITY, f64::min);
                (d - t.width / 2.0, t.a)
            }
            Kind::Via(i) => {
                let v = &board.vias[i];
                let d = board.edges.iter().map(|e| dist_pt_seg(v.pos, e.0, e.1)).fold(f64::INFINITY, f64::min);
                (d - v.dia / 2.0, v.pos)
            }
            Kind::Pad(_) => continue,
        };
        if d < rules.edge_clearance - 1e-6 {
            rep.violations.push(Violation {
                kind: "edge",
                nets: (it.net, NO_NET),
                at,
                actual: d,
                required: rules.edge_clearance,
                what: format!("{} – board edge", ctx.name(it)),
            });
        }
    }

    // Tracks and vias in areas that are to stay free of them.
    for k in board.drawn_keepouts() {
        let mut kbb = Aabb::empty();
        for p in &k.poly {
            kbb.add(*p);
        }
        let n = k.poly.len();
        for it in items {
            if it.bb.overlap(&kbb) <= 0.0 {
                continue;
            }
            let hit = match it.kind {
                Kind::Seg(i) if k.no_tracks && it.layers & k.layers != 0 => {
                    let t = &board.tracks[i];
                    let d = (0..n).map(|e| dist_seg_seg(t.a, t.b, k.poly[e], k.poly[(e + 1) % n])).fold(f64::INFINITY, f64::min);
                    (point_in_poly(t.a, &k.poly) || point_in_poly(t.b, &k.poly) || d < t.width / 2.0 - 1e-6).then_some(t.a)
                }
                Kind::Via(i) if k.no_vias && it.layers & k.layers != 0 => {
                    let v = &board.vias[i];
                    (poly_sdf(v.pos, &k.poly) < v.dia / 2.0 - 1e-6).then_some(v.pos)
                }
                _ => None,
            };
            if let Some(at) = hit {
                rep.violations.push(Violation { kind: "keepout", nets: (it.net, NO_NET), at, actual: 0.0, required: 0.0, what: format!("{} in a keep-out area", ctx.name(it)) });
            }
        }
    }

    // Copper a class's rules disallow: tracks off its layers, vias where it takes none. KiCad's
    // check calls both items not allowed, as it does copper in a keep-out area.
    for t in &board.tracks {
        if t.net != NO_NET && board.layers_of(t.net) & (1 << t.layer) == 0 {
            let class = board.class_of(t.net).name;
            let on = board.class_layers.iter().filter(|(c, _)| *c == class).flat_map(|(_, l)| l.iter().map(String::as_str)).collect::<Vec<_>>().join(" ");
            rep.violations.push(Violation {
                kind: "keepout",
                nets: (t.net, NO_NET),
                at: (t.a + t.b) * 0.5,
                actual: 0.0,
                required: 0.0,
                what: format!("track of {} on {}: its class {class} keeps to {on}", board.net_name(t.net), board.layers[t.layer]),
            });
        }
    }
    for v in &board.vias {
        if v.net != NO_NET && board.no_vias(v.net) {
            rep.violations.push(Violation {
                kind: "keepout",
                nets: (v.net, NO_NET),
                at: v.pos,
                actual: 0.0,
                required: 0.0,
                what: format!("via of {}: its class {} takes no vias", board.net_name(v.net), board.class_of(v.net).name),
            });
        }
    }

    // Parts in areas where no part may stand: the board's own, and those other parts carry (the
    // free area under an antenna). A part's own area is no bar to itself.
    let nl = board.layers.len();
    let mut no_parts: Vec<(Option<usize>, Keepout)> = board.keepouts.iter().filter(|k| k.no_parts).map(|k| (None, k.clone())).collect();
    for (pi, part) in board.parts.iter().enumerate() {
        for k in part.keepouts.iter().filter(|k| k.no_parts) {
            no_parts.push((Some(pi), Keepout { poly: k.poly.iter().map(|p| part.to_abs(*p)).collect(), ..k.clone() }));
        }
    }
    for (owner, k) in no_parts.iter().filter(|(_, k)| k.poly.len() >= 3) {
        for (pi, part) in board.parts.iter().enumerate() {
            if Some(pi) == *owner {
                continue;
            }
            let side: u32 = if part.back { 1 << (nl - 1) } else { 1 };
            if side & k.layers == 0 {
                continue;
            }
            let body = part.abs_body();
            let corners = [body.lo, body.hi, Pt::new(body.lo.x, body.hi.y), Pt::new(body.hi.x, body.lo.y)];
            let boxed = RBox { c: body.center(), hx: body.w() / 2.0, hy: body.h() / 2.0, r: 0.0, rot: 0.0 };
            let n = k.poly.len();
            let crosses = (0..n).any(|e| boxed.dist_seg(k.poly[e], k.poly[(e + 1) % n]) < -1e-6);
            if corners.iter().any(|c| point_in_poly(*c, &k.poly)) || k.poly.iter().any(|v| boxed.sdf(*v) < -1e-6) || crosses {
                let whose = owner.map(|o| format!(" of {}", board.parts[o].refdes)).unwrap_or_default();
                rep.violations.push(Violation {
                    kind: "keepout",
                    nets: (NO_NET, NO_NET),
                    at: body.center(),
                    actual: 0.0,
                    required: 0.0,
                    what: format!("part {} in an area{whose} where no part may stand", part.refdes),
                });
            }
        }
    }
}

/// Count the corners where two tracks of a net meet end to end.
fn corners(board: &Board, pads: &[AbsPad], rep: &mut Report) {
    let key = |p: Pt, l: usize, n: usize| ((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64, l, n);
    let mut ends: HashMap<(i64, i64, usize, usize), Vec<Pt>> = HashMap::new();
    for t in &board.tracks {
        if t.a.dist(t.b) < 1e-6 {
            continue;
        }
        ends.entry(key(t.a, t.layer, t.net)).or_default().push(t.b - t.a);
        ends.entry(key(t.b, t.layer, t.net)).or_default().push(t.a - t.b);
    }
    for (k, dirs) in &ends {
        // Track ends meeting on a pad or a via are covered by it.
        let p = Pt::new(k.0 as f64 / 1e4, k.1 as f64 / 1e4);
        if dirs.len() < 2
            || pads.iter().any(|ap| ap.net == k.3 && ap.layers & (1 << k.2) != 0 && ap.shape.sdf(p) <= 0.0)
            || board.vias.iter().any(|v| v.net == k.3 && v.pos.dist(p) < 1e-4)
        {
            continue;
        }
        for i in 0..dirs.len() {
            for j in i + 1..dirs.len() {
                let cos = dirs[i].dot(dirs[j]) / (dirs[i].len() * dirs[j].len());
                if cos > 0.01 {
                    rep.acute_corners += 1;
                    rep.corners.push(Corner { at: p, layer: k.2, net: k.3, acute: true });
                } else if cos > -0.01 {
                    rep.right_corners += 1;
                    rep.corners.push(Corner { at: p, layer: k.2, net: k.3, acute: false });
                }
            }
        }
    }
    // In one order whatever the map's: the acute ones first, then by place.
    rep.corners.sort_by(|a, c| c.acute.cmp(&a.acute).then(a.at.x.total_cmp(&c.at.x)).then(a.at.y.total_cmp(&c.at.y)).then(a.layer.cmp(&c.layer)));
}

/// Track ends that touch nothing of their net: no other track, via, pad or zone. KiCad's check
/// calls such an end dangling. Each as the track's index and the end.
pub fn dangling(board: &Board) -> Vec<(usize, Pt)> {
    dangling_of(board, None)
}

/// The copper of a board sorted by net, so that what asks about one track looks at its own net's
/// copper and not at the whole board's.
struct ByNet {
    /// Tracks by net and layer, in their order on the board.
    tracks: HashMap<(usize, usize), Vec<usize>>,
    vias: HashMap<usize, Vec<usize>>,
    pads: HashMap<usize, Vec<AbsPad>>,
}

impl ByNet {
    /// Of the nets named, or of all.
    fn new(board: &Board, nets: Option<&[usize]>) -> ByNet {
        let asked = |n: usize| n != NO_NET && nets.is_none_or(|v| v.contains(&n));
        let mut by = ByNet { tracks: HashMap::new(), vias: HashMap::new(), pads: HashMap::new() };
        for (i, t) in board.tracks.iter().enumerate().filter(|(_, t)| asked(t.net)) {
            by.tracks.entry((t.net, t.layer)).or_default().push(i);
        }
        for (i, v) in board.vias.iter().enumerate().filter(|(_, v)| asked(v.net)) {
            by.vias.entry(v.net).or_default().push(i);
        }
        for p in board.abs_pads().into_iter().filter(|p| asked(p.net)) {
            by.pads.entry(p.net).or_default().push(p);
        }
        by
    }

    fn tracks(&self, net: usize, layer: usize) -> &[usize] {
        self.tracks.get(&(net, layer)).map_or(&[], |v| v)
    }

    fn vias(&self, net: usize) -> &[usize] {
        self.vias.get(&net).map_or(&[], |v| v)
    }

    fn pads(&self, net: usize) -> &[AbsPad] {
        self.pads.get(&net).map_or(&[], |v| v)
    }
}

/// Is the point within the box round a track, grown by `r`? Whatever is within `r` of it is.
fn within_box(p: Pt, t: &Track, r: f64) -> bool {
    let r = r + 1e-9;
    p.x >= t.a.x.min(t.b.x) - r && p.x <= t.a.x.max(t.b.x) + r && p.y >= t.a.y.min(t.b.y) - r && p.y <= t.a.y.max(t.b.y) + r
}

/// Do the boxes round two tracks come within `r` of each other? The tracks do not where they do not.
fn boxes_within(t: &Track, u: &Track, r: f64) -> bool {
    let r = r + 1e-9;
    let apart = |a: f64, b: f64, c: f64, d: f64| a.min(b) - c.max(d) > r || c.min(d) - a.max(b) > r;
    !apart(t.a.x, t.b.x, u.a.x, u.b.x) && !apart(t.a.y, t.b.y, u.a.y, u.b.y)
}

/// [`dangling`] on the nets named alone (all when none are): what tidies net after net asks this,
/// for the whole board's ends at each net took most of the time on a large board (GitHub #29).
pub fn dangling_of(board: &Board, nets: Option<&[usize]>) -> Vec<(usize, Pt)> {
    let nl = board.layers.len();
    let by = ByNet::new(board, nets);
    let near = 1e-3;
    let mut out = Vec::new();
    // A track laid twice, end on end: the copy joins nothing to it. Of the two the first is
    // looked at, as if the other were not there; the other is not looked at.
    let twin = |t: &Track, u: &Track| ((u.a.x - t.a.x).abs() < 1e-4 || (u.b.x - t.a.x).abs() < 1e-4) && u.net == t.net && u.layer == t.layer && ((u.a.dist(t.a) < 1e-4 && u.b.dist(t.b) < 1e-4) || (u.a.dist(t.b) < 1e-4 && u.b.dist(t.a) < 1e-4));
    for (i, t) in board.tracks.iter().enumerate() {
        // A track of no net, or of one not asked for, has none beside it here.
        let mates = by.tracks(t.net, t.layer);
        if mates.is_empty() || mates.iter().take_while(|&&j| j < i).any(|&j| twin(t, &board.tracks[j])) {
            continue;
        }
        let bit = 1u32 << t.layer;
        // Most of a large net's tracks are nowhere near: told by their box, not by the distance.
        let touches = |u: &Track, p: Pt| {
            let r = u.width / 2.0 + near;
            within_box(p, u, r) && !twin(t, u) && dist_pt_seg(p, u.a, u.b) <= r
        };
        // What else meets each end: other tracks by their index, and whether a via, pad or zone does.
        let meets = |e: Pt| -> (Vec<usize>, bool) {
            let tracks = mates.iter().copied().filter(|&j| j != i && touches(&board.tracks[j], e)).collect();
            let other = by.vias(t.net).iter().map(|&k| &board.vias[k]).any(|v| v.layer_mask(nl) & bit != 0 && e.dist(v.pos) <= v.dia / 2.0 + near)
                || by.pads(t.net).iter().any(|p| p.layers & bit != 0 && p.shape.sdf(e) <= t.width / 2.0)
                || board.zones.iter().any(|z| {
                    z.net == t.net
                        && z.layers & bit != 0
                        && (z.fills.iter().any(|(l, poly)| *l == t.layer && point_in_poly(e, poly)) || z.polys.iter().any(|poly| point_in_poly(e, poly)))
                });
            (tracks, other)
        };
        let (ma, mb) = (meets(t.a), meets(t.b));
        // Both ends in one and the same track and nothing else: the track joins nothing to it, a
        // leftover lying in that track's copper, as KiCad sees it too.
        let alone = !ma.1 && !mb.1 && ma.0.len() == 1 && ma.0 == mb.0;
        for (e, m) in [(t.a, &ma), (t.b, &mb)] {
            if alone || (m.0.is_empty() && !m.1) {
                out.push((i, e));
            }
        }
    }
    out
}

/// The tracks KiCad's DRC calls dangling (`track_dangling`), by KiCad's rule as measured on test
/// boards with `kicad-cli pcb drc` (KiCad 10.0.8), which is not quite [`dangling`]'s "an end touches
/// nothing". Each item of the net whose copper overlaps the track is asked whether it reaches the
/// track's start and its end (within half the track's width). A pad, via or zone that reaches both
/// ends counts for both; another track that reaches both counts for one of them only: the end
/// nearer one of that track's end points (the far end on a tie, in KiCad's whole nanometres). A track with an end nothing counted
/// for dangles. So a short piece whose two ends both reach a trunk, its far end the nearer the
/// trunk's end point, dangles in KiCad although its copper lies in the trunk's: the trunk counted
/// for the far end. Each as the track's index and the end nothing counted for.
pub fn kicad_dangling(board: &Board) -> Vec<(usize, Pt)> {
    let nl = board.layers.len();
    let pads = board.abs_pads();
    let tol = 1e-6;
    let mut by: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (i, t) in board.tracks.iter().enumerate() {
        if t.net != NO_NET {
            by.entry((t.net, t.layer)).or_default().push(i);
        }
    }
    let mut out = Vec::new();
    for (i, t) in board.tracks.iter().enumerate() {
        if t.net == NO_NET {
            continue;
        }
        let bit = 1u32 << t.layer;
        let half = t.width / 2.0;
        let (mut at_start, mut at_end) = (0usize, 0usize);
        // An item that overlaps the track: whether it reaches each end, and how far each end is
        // from it as KiCad measures that.
        // A track that reaches both ends is given to the end nearer its end points (`one`); any
        // other item to both.
        let mut give = |hit_a: bool, hit_b: bool, one: Option<(f64, f64)>| {
            if hit_a && hit_b {
                match one {
                    Some((da, db)) if da < db => at_start += 1,
                    Some(_) => at_end += 1,
                    None => {
                        at_start += 1;
                        at_end += 1;
                    }
                }
            } else if hit_a {
                at_start += 1;
            } else if hit_b {
                at_end += 1;
            }
        };
        for &j in by.get(&(t.net, t.layer)).map(|v| v.as_slice()).unwrap_or(&[]) {
            let u = &board.tracks[j];
            let r = (t.width + u.width) / 2.0 + tol;
            if j == i || !boxes_within(t, u, r) || dist_seg_seg(t.a, t.b, u.a, u.b) > r {
                continue;
            }
            let reach = |p: Pt| dist_pt_seg(p, u.a, u.b) <= u.width / 2.0 + half + tol;
            // In whole nanometres, as KiCad has them: two ends as far off must tie here too, and
            // not be told apart by the last digit of a millimetre (PCB-374).
            let to_ends = |p: Pt| (p.dist(u.a).min(p.dist(u.b)) * 1e6).round();
            give(reach(t.a), reach(t.b), Some((to_ends(t.a), to_ends(t.b))));
        }
        for v in board.vias.iter().filter(|v| v.net == t.net && v.layer_mask(nl) & bit != 0) {
            let r = v.dia / 2.0 + half + tol;
            if !within_box(v.pos, t, r) || dist_pt_seg(v.pos, t.a, t.b) > r {
                continue;
            }
            let reach = |p: Pt| p.dist(v.pos) <= v.dia / 2.0 + half + tol;
            give(reach(t.a), reach(t.b), None);
        }
        for p in pads.iter().filter(|p| p.net == t.net && p.layers & bit != 0) {
            if p.shape.dist_seg(t.a, t.b) > half + tol {
                continue;
            }
            let reach = |e: Pt| p.shape.sdf(e) <= half + tol;
            give(reach(t.a), reach(t.b), None);
        }
        for z in board.zones.iter().filter(|z| z.net == t.net && z.layers & bit != 0) {
            let polys: Vec<&Vec<Pt>> = if z.fills.is_empty() { z.polys.iter().collect() } else { z.fills.iter().filter(|(l, _)| *l == t.layer).map(|(_, p)| p).collect() };
            let near = |e: Pt, r: f64| polys.iter().any(|poly| point_in_poly(e, poly) || (0..poly.len()).any(|k| dist_pt_seg(e, poly[k], poly[(k + 1) % poly.len()]) <= r));
            let overlaps = polys.iter().any(|poly| point_in_poly(t.a, poly) || (0..poly.len()).any(|k| dist_seg_seg(t.a, t.b, poly[k], poly[(k + 1) % poly.len()]) <= half + tol));
            if !overlaps {
                continue;
            }
            give(near(t.a, half + tol), near(t.b, half + tol), None);
        }
        if at_start == 0 || at_end == 0 {
            out.push((i, if at_start == 0 { t.a } else { t.b }));
        }
    }
    out
}

/// Whether a kind of violation is a fault that makes the board wrong to make (the others, such as
/// dangling copper and courtyards, are warnings or the placer's).
pub fn is_fault(kind: &str) -> bool {
    matches!(kind, "clearance" | "edge" | "keepout" | "via_pad" | "hole_to_hole")
}

/// The faults of a board ([`is_fault`]), by its own rules.
pub fn faults(b: &Board) -> Vec<Violation> {
    check(b).violations.into_iter().filter(|v| is_fault(v.kind)).collect()
}

/// Whether `v` is one of `old`: of the same kind between the same nets, and within 0.05 mm.
pub fn among(v: &Violation, old: &[Violation]) -> bool {
    old.iter().any(|o| o.kind == v.kind && o.nets == v.nets && o.at.dist(v.at) < 0.05)
}

/// Whether a fault touches any of `nets`.
pub fn touches(v: &Violation, nets: &[usize]) -> bool {
    nets.contains(&v.nets.0) || nets.contains(&v.nets.1)
}

/// The faults of `after` that touch `nets` and none of `before` (each a list of faults, as
/// [`faults`] gives them) was.
pub fn new_faults(after: Vec<Violation>, nets: &[usize], before: &[&[Violation]]) -> Vec<Violation> {
    after.into_iter().filter(|v| touches(v, nets) && !before.iter().any(|old| among(v, old))).collect()
}

/// Holes nearer each other than the board's hole-to-hole distance, as KiCad counts them: every
/// via and drilled pad against every other, of any nets (two vias of one net in one place too,
/// KiCad's holes_co_located), with the check's tolerance of 1 µm. Pads of one part are left out
/// (their spacing is the footprint's). Kind "hole_to_hole"; `actual` and `required` are
/// edge-to-edge gaps.
pub fn hole_to_hole(board: &Board) -> Vec<Violation> {
    let need = board.rules.hole_to_hole;
    // (centre, drill, net, part, what)
    let mut holes: Vec<(Pt, f64, usize, Option<usize>, String)> = Vec::new();
    for ap in board.abs_pads() {
        if ap.kind != PadKind::Smd && ap.drill > 0.0 {
            let part = &board.parts[ap.part];
            holes.push((ap.shape.c, ap.drill, ap.net, Some(ap.part), format!("hole of pad {}.{}", part.refdes, part.pads[ap.pad].name)));
        }
    }
    for v in &board.vias {
        holes.push((v.pos, v.drill, v.net, None, format!("via {}", board.net_name(v.net))));
    }
    // Swept along x: a pair further apart in x than the largest reach cannot fault.
    holes.sort_by(|p, q| p.0.x.total_cmp(&q.0.x).then(p.0.y.total_cmp(&q.0.y)));
    let big = holes.iter().map(|h| h.1).fold(0.0, f64::max);
    let mut out = Vec::new();
    for i in 0..holes.len() {
        for j in i + 1..holes.len() {
            let (a, b) = (&holes[i], &holes[j]);
            if b.0.x - a.0.x > big + need + 1e-6 {
                break;
            }
            if a.3.is_some() && a.3 == b.3 {
                continue;
            }
            let gap = a.0.dist(b.0) - (a.1 + b.1) / 2.0;
            if gap < need - 1e-6 {
                let what = if a.0.dist(b.0) < 1e-3 { format!("{} – {}: one hole on the other", a.4, b.4) } else { format!("{} – {}", a.4, b.4) };
                out.push(Violation { kind: "hole_to_hole", nets: (a.2, b.2), at: (a.0 + b.0) * 0.5, actual: gap, required: need, what });
            }
        }
    }
    out
}

/// The vias that lead nowhere: by index, with how many pieces of copper meet them (tracks, pads,
/// zones, vias stacked on them) and on how many layers. A via that nothing meets, or that one
/// track meets and nothing else, is the end of a way that goes on nowhere. A via that only a zone
/// or a pad meets is left out: it stitches a plane, or stands in a pad, by intent.
pub fn dangling_vias(board: &Board) -> Vec<(usize, usize, usize)> {
    dangling_vias_of(board, None)
}

/// [`dangling_vias`] on the nets named alone (all when none are).
pub fn dangling_vias_of(board: &Board, nets: Option<&[usize]>) -> Vec<(usize, usize, usize)> {
    via_meetings(board, nets).into_iter().filter(|m| m.1 == 0 || (m.1 == 1 && m.2 == 1)).map(|m| (m.0, m.1, m.3)).collect()
}

/// Every via of the nets named (all when none are) with what of its net's copper meets it: by
/// index, the pieces (tracks, pads, zones, vias stacked on it), how many of them are tracks, and
/// the number of layers they meet it on.
fn via_meetings(board: &Board, nets: Option<&[usize]>) -> Vec<(usize, usize, usize, usize)> {
    let nl = board.layers.len();
    let by = ByNet::new(board, nets);
    let near = 1e-3;
    let mut out = Vec::new();
    for (i, v) in board.vias.iter().enumerate() {
        if by.vias(v.net).is_empty() {
            continue;
        }
        let mask = v.layer_mask(nl);
        let r = v.dia / 2.0 + near;
        let (mut items, mut layers, mut tracks) = (0usize, 0u32, 0usize);
        for t in (0..nl).filter(|l| mask & (1 << l) != 0).flat_map(|l| by.tracks(v.net, l)).map(|&j| &board.tracks[j]) {
            let r = r + t.width / 2.0;
            if within_box(v.pos, t, r) && dist_pt_seg(v.pos, t.a, t.b) <= r {
                items += 1;
                tracks += 1;
                layers |= 1 << t.layer;
            }
        }
        for p in by.pads(v.net).iter().filter(|p| p.shape.sdf(v.pos) <= v.dia / 2.0) {
            items += 1;
            layers |= p.layers & mask;
        }
        // Another via of the net at the same place (holes stacked) joins it on the layers it has.
        for (j, u) in by.vias(v.net).iter().map(|&j| (j, &board.vias[j])) {
            if j != i && u.pos.dist(v.pos) < near {
                items += 1;
                layers |= u.layer_mask(nl) & mask;
            }
        }
        for z in board.zones.iter().filter(|z| z.net == v.net) {
            for l in (0..nl).filter(|l| mask & z.layers & (1 << l) != 0) {
                let poured = if z.fills.is_empty() { z.polys.iter().any(|poly| point_in_poly(v.pos, poly)) } else { z.fills.iter().any(|(fl, poly)| *fl == l && point_in_poly(v.pos, poly)) };
                if poured {
                    items += 1;
                    layers |= 1 << l;
                }
            }
        }
        out.push((i, items, tracks, layers.count_ones() as usize));
    }
    out
}

/// The vias new since `before` that join no two layers: tracks of the net meet one, and all that
/// meets it lies on one layer, so the hole carries nothing (an escape made before routing that the
/// path left in its own layer, GitHub #34). Each is taken up where its net has no more links open
/// and no more ends in nothing without it. A via that only a pad or a zone meets stays: it stands
/// in a pad or stitches a plane by intent. Locked vias stay. How many went.
pub fn drop_idle_vias(board: &mut Board, before: &Board, until: Option<std::time::Instant>) -> usize {
    let vkey = |v: &Via| ((v.pos.x * 1e4).round() as i64, (v.pos.y * 1e4).round() as i64, v.net);
    let old: std::collections::HashSet<_> = before.vias.iter().map(vkey).collect();
    let idle = |b: &Board| -> Vec<usize> { via_meetings(b, None).into_iter().filter(|m| m.2 >= 1 && m.3 <= 1 && !b.vias[m.0].locked && !old.contains(&vkey(&b.vias[m.0]))).map(|m| m.0).collect() };
    let mut nets: Vec<usize> = idle(board).into_iter().map(|i| board.vias[i].net).collect();
    nets.sort_unstable();
    nets.dedup();
    let mut gone = 0;
    for n in nets {
        if crate::finish::over(until) {
            break;
        }
        // On the net's own copper, every zone beside it (as `links_open` has it).
        let mut sub = only_net(board, n);
        sub.zones = board.zones.clone();
        let count = |b: &Board| (open_links(b), dangling(b).len(), kicad_dangling(b).len());
        let mut now = count(&sub);
        let mut tried: Vec<(i64, i64, usize)> = Vec::new();
        while let Some(i) = idle(&sub).into_iter().find(|&i| !tried.contains(&vkey(&sub.vias[i]))) {
            let k = vkey(&sub.vias[i]);
            tried.push(k);
            let mut c = sub.clone();
            c.vias.remove(i);
            let then = count(&c);
            if then.0 <= now.0 && then.1 <= now.1 && then.2 <= now.2 {
                (sub, now) = (c, then);
                if let Some(j) = board.vias.iter().position(|v| !v.locked && vkey(v) == k) {
                    board.vias.remove(j);
                    gone += 1;
                }
            }
        }
    }
    gone
}

/// Take up the tracks that lead nowhere: a track with an end that touches nothing, and then the
/// one that led to it, until every end left touches something. A track that another track or a
/// via meets part-way along is cut there instead, and only the piece beyond goes. Tracks laid by
/// hand and locked stay, and so do the tracks of nets not named. Returns how many were taken up
/// or cut.
pub fn drop_dangling(board: &mut Board, nets: &[usize]) -> usize {
    let mut taken = 0;
    loop {
        // A via that one piece of copper meets, or none, is the end of a run that leads nowhere.
        let dead: Vec<usize> = dangling_vias_of(board, Some(nets)).into_iter().filter(|&(i, items, _)| items <= 1 && !board.vias[i].locked).map(|(i, _, _)| i).collect();
        taken += dead.len();
        for &i in dead.iter().rev() {
            board.vias.remove(i);
        }
        let mut loose: Vec<(usize, Pt)> = dangling_of(board, Some(nets)).into_iter().filter(|&(i, _)| !board.tracks[i].locked).collect();
        loose.sort_by_key(|d| d.0);
        loose.dedup_by_key(|d| d.0);
        if loose.is_empty() {
            if dead.is_empty() {
                return taken;
            }
            continue;
        }
        taken += loose.len();
        let mut gone = Vec::new();
        for (i, e) in loose {
            match part_way(board, i, e) {
                Some(cut) => {
                    let t = &mut board.tracks[i];
                    if t.a.dist(e) < t.b.dist(e) {
                        t.a = cut;
                    } else {
                        t.b = cut;
                    }
                }
                None => gone.push(i),
            }
        }
        for i in gone.into_iter().rev() {
            board.tracks.remove(i);
        }
    }
}

/// Where another track's end or a via of its net meets track `i` part-way, the nearest to its
/// loose end `e`: the track is cut there. None when nothing does short of its other end.
fn part_way(board: &Board, i: usize, e: Pt) -> Option<Pt> {
    let t = &board.tracks[i];
    let far = if t.a.dist(e) < t.b.dist(e) { t.b } else { t.a };
    let len = e.dist(far);
    if len < 1e-6 {
        return None;
    }
    let dir = (far - e) * (1.0 / len);
    let nl = board.layers.len();
    let along = |p: Pt, reach: f64| -> Option<f64> {
        let s = (p - e).dot(dir);
        let on = e + dir * s;
        (s > 1e-3 && s < len - 1e-3 && on.dist(p) <= reach).then_some(s)
    };
    let mut best: Option<f64> = None;
    for (j, u) in board.tracks.iter().enumerate() {
        if j == i || u.net != t.net || u.layer != t.layer {
            continue;
        }
        for p in [u.a, u.b] {
            if let Some(s) = along(p, (t.width / 2.0).max(1e-3)) {
                best = Some(best.map_or(s, |b: f64| b.min(s)));
            }
        }
    }
    for v in board.vias.iter().filter(|v| v.net == t.net && v.layer_mask(nl) & (1 << t.layer) != 0) {
        if let Some(s) = along(v.pos, (v.dia / 2.0).max(1e-3)) {
            best = Some(best.map_or(s, |b: f64| b.min(s)));
        }
    }
    best.map(|s| e + dir * s)
}

/// Take up the vias of `nets` that join fewer than `least` copper layers by tracks and pads, and
/// stand in no area of their net: with 1 a via that joins nothing, with 2 also the end of a run
/// that goes nowhere through it. Locked vias stay. Returns how many went.
pub fn drop_loose_vias(board: &mut Board, nets: &[usize], least: u32) -> usize {
    let nl = board.layers.len();
    let pads = board.abs_pads();
    let keep: Vec<bool> = board
        .vias
        .iter()
        .map(|v| {
            if v.locked || !nets.contains(&v.net) {
                return true;
            }
            let span = v.layer_mask(nl);
            if board.zones.iter().any(|z| z.net == v.net && z.layers & span != 0 && z.polys.iter().any(|poly| point_in_poly(v.pos, poly))) {
                return true;
            }
            let mut met = 0u32;
            for t in board.tracks.iter().filter(|t| t.net == v.net && span & (1 << t.layer) != 0) {
                if dist_pt_seg(v.pos, t.a, t.b) <= v.dia / 2.0 + t.width / 2.0 {
                    met |= 1 << t.layer;
                }
            }
            for ap in pads.iter().filter(|ap| ap.net == v.net && ap.shape.sdf(v.pos) <= v.dia / 2.0) {
                met |= ap.layers & span;
            }
            met.count_ones() >= least
        })
        .collect();
    let before = board.vias.len();
    let mut k = keep.iter();
    board.vias.retain(|_| *k.next().unwrap());
    before - board.vias.len()
}

/// One fault as `check --json` gives it.
pub fn violation_json(v: &Violation) -> Json {
    Json::obj(vec![
        ("kind", v.kind.into()),
        ("what", v.what.clone().into()),
        ("x", v.at.x.into()),
        ("y", v.at.y.into()),
        ("actual", ((v.actual * 1e4).round() / 1e4).into()),
        ("required", v.required.into()),
    ])
}

/// Take up the copper that ends in the pads of some parts, as far back as the nearest via or
/// junction, and the vias in those pads: the parts may move, the rest of each run stays for
/// `route --link` to build on. Locked copper stays. Returns tracks and vias taken up.
pub fn take_up_at(board: &mut Board, parts: &[usize]) -> (usize, usize) {
    let pads: Vec<crate::board::AbsPad> = board.abs_pads().into_iter().filter(|ap| parts.contains(&ap.part)).collect();
    let mut nets: Vec<usize> = pads.iter().map(|ap| ap.net).filter(|&n| n != NO_NET).collect();
    nets.sort_unstable();
    nets.dedup();
    take_up_runs(board, &TakeUp { pads: &pads, nets: &nets, ..TakeUp::default() })
}

/// What `take_up_runs` takes up.
#[derive(Default)]
pub struct TakeUp<'a> {
    /// Tracks that end in these pads go (half the track's width in counts), and vias in them.
    pub pads: &'a [crate::board::AbsPad],
    /// Copper of any net goes from the pads, not only the pad's own.
    pub any_net: bool,
    /// Tracks and vias that go besides, by index.
    pub tracks: HashSet<usize>,
    pub vias: HashSet<usize>,
    /// The nets whose runs are tidied back to the nearest junction afterwards.
    pub nets: &'a [usize],
    /// A plane via left joining nothing but its zone goes with the run that led to it.
    pub orphan_vias: bool,
}

/// Take up copper as `what` says, then what led to it and now leads nowhere, back to the nearest
/// junction, via or pad. Locked copper stays. Returns tracks and vias taken up.
pub fn take_up_runs(board: &mut Board, what: &TakeUp) -> (usize, usize) {
    let own = |ap: &crate::board::AbsPad, net: usize| what.any_net || ap.net == net;
    let tracks: Vec<bool> = board
        .tracks
        .iter()
        .enumerate()
        .map(|(i, t)| !t.locked && (what.tracks.contains(&i) || what.pads.iter().any(|ap| own(ap, t.net) && ap.holds_end(t, t.width / 2.0))))
        .collect();
    let vias: Vec<bool> = board
        .vias
        .iter()
        .enumerate()
        .map(|(i, v)| !v.locked && (what.vias.contains(&i) || what.pads.iter().any(|ap| own(ap, v.net) && ap.shape.sdf(v.pos) <= v.dia / 2.0)))
        .collect();
    let tracks_were = if what.orphan_vias { board.tracks.clone() } else { Vec::new() };
    let (t0, v0) = (board.tracks.len(), board.vias.len());
    let mut k = tracks.iter();
    board.tracks.retain(|_| !*k.next().unwrap());
    let mut k = vias.iter();
    board.vias.retain(|_| !*k.next().unwrap());
    tidy(board, what.nets, 1);
    if what.orphan_vias {
        drop_orphan_vias(board, what.nets, &tracks_were);
    }
    (t0 - board.tracks.len(), v0 - board.vias.len())
}

/// A via at the end of a run that went, left joining nothing but its net's zone: it was a pad's
/// way down to the plane, and would stand in the way of that pad's new track. `tracks_were` is
/// the board's tracks before the run was taken up. A via that never had a track (one that
/// stitches the plane) stays, and so does a locked one. Returns how many went.
pub fn drop_orphan_vias(board: &mut Board, nets: &[usize], tracks_were: &[Track]) -> usize {
    let same = |x: &Track, t: &Track| x.net == t.net && x.layer == t.layer && x.a.dist(t.a) < 1e-6 && x.b.dist(t.b) < 1e-6;
    let gone: Vec<&Track> = tracks_were.iter().filter(|t| nets.contains(&t.net) && !board.tracks.iter().any(|x| same(x, t))).collect();
    let nl = board.layers.len();
    let pads = board.abs_pads();
    let orphan: Vec<bool> = board
        .vias
        .iter()
        .map(|v| {
            !v.locked && nets.contains(&v.net) && gone.iter().any(|t| via_meets(v, t, nl)) && joins_nothing(board, &pads, v)
        })
        .collect();
    let mut k = orphan.iter();
    board.vias.retain(|_| !*k.next().unwrap());
    orphan.iter().filter(|o| **o).count()
}

/// Does the via meet the track: of its net, on a layer it spans, the two touching?
pub fn via_meets(v: &Via, t: &Track, layers: usize) -> bool {
    t.net == v.net && v.layer_mask(layers) & (1 << t.layer) != 0 && dist_pt_seg(v.pos, t.a, t.b) <= v.dia / 2.0 + t.width / 2.0
}

/// A via that meets no track and no pad of its net (`pads` are the board's): it joins nothing but
/// its net's zone, if that.
pub fn joins_nothing(board: &Board, pads: &[AbsPad], v: &Via) -> bool {
    let nl = board.layers.len();
    let span = v.layer_mask(nl);
    !board.tracks.iter().any(|t| via_meets(v, t, nl)) && !pads.iter().any(|ap| ap.net == v.net && ap.layers & span != 0 && ap.shape.sdf(v.pos) <= v.dia / 2.0)
}

/// Take up what leads nowhere of these nets, and on until every end meets something: a track with
/// a loose end (cut where another meets it part-way), a via that joins fewer than `least` things.
/// Locked copper stays. Returns the tracks and the vias taken up or cut short.
pub fn tidy(board: &mut Board, nets: &[usize], least: u32) -> (usize, usize) {
    let (mut tracks, mut vias) = (0, 0);
    loop {
        let (t, v) = (drop_dangling(board, nets), drop_loose_vias(board, nets, least));
        (tracks, vias) = (tracks + t, vias + v);
        if t + v == 0 {
            return (tracks, vias);
        }
    }
}

/// The board with the copper, the pads and the zones of one net only: what its links and its ends
/// ask, at a fraction of what the whole board's check costs.
pub fn only_net(board: &Board, net: usize) -> Board {
    let mut b = board.clone();
    b.tracks.retain(|t| t.net == net);
    b.vias.retain(|v| v.net == net);
    b.zones.retain(|z| z.net == net);
    for p in b.parts.iter_mut() {
        p.pads.retain(|d| d.net == net);
    }
    b.parts.retain(|p| !p.pads.is_empty());
    b
}

/// The links open on one net, as the whole board's check counts them, at a fraction of its cost:
/// every zone stays, and the parts that hold areas, for what another net's zone of a higher
/// priority covers is not this one's.
pub fn links_open(board: &Board, net: usize) -> usize {
    let mut b = only_net(board, net);
    b.zones = board.zones.clone();
    for p in board.parts.iter().filter(|p| !p.keepouts.is_empty() && p.pads.iter().all(|d| d.net != net)) {
        b.parts.push(crate::board::Part { pads: Vec::new(), ..p.clone() });
    }
    open_links(&b)
}

/// The ends that KiCad lets pass, for the copper overlaps, and that still end in nothing
/// ([`dangling`]): a piece out of a pad beside which the path went its own way, a track that stops
/// short of the track it goes on in (GitHub #29). On the tracks that are new since `before`: the
/// piece goes or is cut back to what meets it where no link opens by it, else the end is led on to
/// the copper it overlaps. How many were taken up or led on. Kept only where the board is no worse
/// for it in any count.
pub fn settle_ends(board: &mut Board, before: &Board) -> usize {
    settle_ends_told(board, before, None).0
}

/// [`settle_ends`], and for each net whose ends could not be settled what stood against it: no
/// piece that could go, or what the whole board would have checked worse in.
pub fn settle_ends_told(board: &mut Board, before: &Board, until: Option<std::time::Instant>) -> (usize, Vec<(usize, String)>) {
    let key = |t: &Track| ((t.a.x * 1e4).round() as i64, (t.a.y * 1e4).round() as i64, (t.b.x * 1e4).round() as i64, (t.b.y * 1e4).round() as i64, t.layer, t.net);
    let vkey = |v: &crate::board::Via| ((v.pos.x * 1e4).round() as i64, (v.pos.y * 1e4).round() as i64, v.net);
    let old: std::collections::HashSet<_> = before.tracks.iter().map(key).collect();
    let old_vias: std::collections::HashSet<_> = before.vias.iter().map(vkey).collect();
    let mine = |t: &Track| !t.locked && !old.contains(&key(t));
    let mut nets: Vec<usize> = dangling(board).into_iter().filter(|x| mine(&board.tracks[x.0])).map(|x| board.tracks[x.0].net).collect();
    nets.sort_unstable();
    nets.dedup();
    if nets.is_empty() {
        return (0, Vec::new());
    }
    let faults = |r: &Report| r.violations.iter().filter(|v| v.kind != "dangling").count();
    let chk = check(board);
    let (was, open) = (faults(&chk), chk.airwires.len());
    let kinds = |r: &Report| -> std::collections::BTreeMap<&'static str, usize> {
        let mut m = std::collections::BTreeMap::new();
        for v in r.violations.iter().filter(|v| v.kind != "dangling") {
            *m.entry(v.kind).or_default() += 1;
        }
        m
    };
    let kinds_was = kinds(&chk);
    let mut done = 0;
    let mut told: Vec<(usize, String)> = Vec::new();
    for n in nets {
        if crate::finish::over(until) {
            break;
        }
        let mut against = String::new();
        // What the net had before is held, as if locked, for the time of this.
        let mut sub = only_net(board, n);
        let locks: (Vec<_>, Vec<_>) = (sub.tracks.iter().filter(|t| t.locked).map(key).collect(), sub.vias.iter().filter(|v| v.locked).map(vkey).collect());
        sub.tracks.iter_mut().for_each(|t| t.locked |= old.contains(&key(t)));
        sub.vias.iter_mut().for_each(|v| v.locked |= old_vias.contains(&vkey(v)));
        let unsettled = sub;
        // Once with ends led on, and where that costs a fault beside another net, without.
        for lead in [true, false] {
            let mut sub = unsettled.clone();
            let got = settle_net(&mut sub, lead);
            if got == 0 {
                if against.is_empty() {
                    against = "no piece of the net can go or be led on without a link opening or another end left in nothing".into();
                }
                break;
            }
            sub.tracks.iter_mut().for_each(|t| t.locked &= locks.0.contains(&key(t)));
            sub.vias.iter_mut().for_each(|v| v.locked &= locks.1.contains(&vkey(v)));
            let mut c = board.clone();
            c.tracks.retain(|t| t.net != n);
            c.vias.retain(|v| v.net != n);
            c.tracks.append(&mut sub.tracks);
            c.vias.append(&mut sub.vias);
            let chk = check(&c);
            if faults(&chk) <= was && chk.airwires.len() <= open {
                *board = c;
                done += got;
                against.clear();
                break;
            }
            // What the whole board would check worse in with the net's ends settled.
            let mut worse: Vec<String> = kinds(&chk).iter().filter(|(k, c)| **c > kinds_was.get(*k).copied().unwrap_or(0)).map(|(k, c)| format!("{k} {} -> {c}", kinds_was.get(k).copied().unwrap_or(0))).collect();
            if chk.airwires.len() > open {
                worse.push(format!("open links {open} -> {}", chk.airwires.len()));
            }
            against = format!("settled on its own net, but the board would check worse ({}){}", worse.join(", "), if lead { " with the ends led on" } else { "" });
        }
        if !against.is_empty() {
            told.push((n, against));
        }
    }
    (done, told)
}

/// A track end in nothing that `settle_ends` left, and why.
pub struct EndLeft {
    pub net: usize,
    pub layer: usize,
    pub at: Pt,
    pub why: &'static str,
    /// KiCad's rule alone calls it dangling: the end lies on its net's copper without being joined.
    pub kicad_only: bool,
}

/// The ends in nothing on the tracks that are new since `before`, each with what holds it: told
/// after the settling, so that one left is not a riddle. What the board came with is not named.
pub fn ends_left(board: &Board, before: &Board) -> Vec<EndLeft> {
    let same = |t: &Track, u: &Track| t.net == u.net && t.layer == u.layer && t.a.dist(u.a) < 1e-4 && t.b.dist(u.b) < 1e-4;
    let plain = dangling(board);
    // What KiCad alone calls dangling is named too: an end that lies on its net's copper unjoined.
    let kicad: Vec<(usize, Pt)> = kicad_dangling(board).into_iter().filter(|k| !plain.iter().any(|p| p.0 == k.0 && p.1.dist(k.1) < 1e-6)).collect();
    plain
        .into_iter()
        .map(|x| (x, false))
        .chain(kicad.into_iter().map(|x| (x, true)))
        .filter(|&((i, _), _)| !before.tracks.iter().any(|u| same(&board.tracks[i], u)))
        .map(|((i, at), kicad_only)| {
            let t = &board.tracks[i];
            let mut c = only_net(board, t.net);
            let open = open_links(&c);
            c.tracks.retain(|u| !same(t, u));
            let why = if t.locked {
                "it is locked"
            } else if open_links(&c) > open {
                "it stays, a link of its net hangs on the piece"
            } else {
                "it stays, with the piece taken up as many ends would end in nothing"
            };
            EndLeft { net: t.net, layer: t.layer, at, why, kicad_only }
        })
        .collect()
}

/// `settle_ends` for the one net whose copper alone is on `b` ([`only_net`]), what is held locked.
/// Each end is followed back for itself, so that one that has to stay does not hold the others:
/// the piece goes or is cut back to what meets it, and the one before it, as long as no link
/// opens, until fewer ends are left than before. A branch of two pieces leaves as many ends with
/// its outer piece gone as with it; only when both are gone is the board better.
fn settle_net(b: &mut Board, lead: bool) -> usize {
    type Count = (usize, usize, usize);
    let count = |b: &Board| -> Count { (open_links(b), kicad_dangling(b).len(), dangling(b).len()) };
    let better = |c: Count, now: Count| c.0 <= now.0 && c.1 <= now.1 && c.2 < now.2;
    let mut now = count(b);
    let mut got = 0;
    'again: while now.2 > 0 {
        let ends: Vec<(usize, Pt)> = dangling(b).into_iter().filter(|x| !b.tracks[x.0].locked).collect();
        for &(i, e) in &ends {
            // Taken up, and on back along the branch: on to whatever end hangs that did not before,
            // a second piece laid on this one too.
            let hang = |c: &Board| [dangling(c), kicad_dangling(c)].concat();
            let held: Vec<Pt> = hang(b).into_iter().map(|x| x.1).filter(|h| h.dist(e) > 1e-6).collect();
            let mut c = b.clone();
            let (mut j, mut at) = (i, e);
            for step in 1..=64 {
                match part_way(&c, j, at) {
                    Some(cut) => {
                        let t = &mut c.tracks[j];
                        if t.a.dist(at) < t.b.dist(at) {
                            t.a = cut;
                        } else {
                            t.b = cut;
                        }
                    }
                    None => {
                        c.tracks.remove(j);
                    }
                }
                // A via the branch came through, met by nothing more.
                let dead: Vec<usize> = dangling_vias(&c).into_iter().filter(|&(v, items, _)| items <= 1 && !c.vias[v].locked && dangling_vias(b).iter().all(|o| b.vias[o.0].pos != c.vias[v].pos)).map(|x| x.0).collect();
                for &v in dead.iter().rev() {
                    c.vias.remove(v);
                }
                let k = count(&c);
                if k.0 > now.0 {
                    break;
                }
                if better(k, now) {
                    (*b, now) = (c, k);
                    got += step;
                    continue 'again;
                }
                let Some(next) = hang(&c).into_iter().find(|x| !c.tracks[x.0].locked && held.iter().all(|h| h.dist(x.1) > 1e-6)) else { break };
                (j, at) = next;
            }
        }
        if !lead {
            break;
        }
        // The end is led on to the copper of its net that it overlaps.
        let nl = b.layers.len();
        for &(i, e) in &ends {
            let t = b.tracks[i].clone();
            let to_track = b.tracks.iter().enumerate().filter(|&(j, u)| j != i && u.layer == t.layer).flat_map(|(_, u)| {
                let near = |p: Pt| p.dist(e) <= (t.width + u.width) / 2.0 + 1e-6;
                let len2 = (u.b - u.a).dot(u.b - u.a);
                let f = if len2 > 1e-12 { ((e - u.a).dot(u.b - u.a) / len2).clamp(0.0, 1.0) } else { 0.0 };
                // An end of that track first, then the nearest point along it.
                [(u.a, 0), (u.b, 0), (u.a + (u.b - u.a) * f, 1)].into_iter().filter(move |x| near(x.0)).map(move |(p, k)| (k, p, t.width.min(u.width)))
            });
            let to_via = b.vias.iter().filter(|v| v.layer_mask(nl) & (1 << t.layer) != 0 && v.pos.dist(e) <= (t.width + v.dia) / 2.0 + 1e-6).map(|v| (0, v.pos, t.width));
            let mut ways: Vec<(i32, Pt, f64)> = to_track.chain(to_via).filter(|w| w.1.dist(e) > 1e-6).collect();
            ways.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.dist(e).total_cmp(&y.1.dist(e))));
            for (_, p, width) in ways {
                let mut c = b.clone();
                c.tracks.push(Track { a: e, b: p, width, locked: false, ..t.clone() });
                let k = count(&c);
                if better(k, now) {
                    (*b, now) = (c, k);
                    got += 1;
                    continue 'again;
                }
            }
        }
        break;
    }
    got
}

/// Take up the copper of other nets that comes nearer the pads of these parts than its clearance
/// allows, and a via of a pad's own net that stands beside the pad where its paste would run in
/// (as the check counts "via by pad"): parts newly put on a routed board, as test points are.
/// Locked copper stays. Returns the tracks and vias taken up, and their nets.
pub fn take_up_near(board: &mut Board, parts: &[usize]) -> (usize, usize, Vec<usize>) {
    let new_pads: Vec<crate::board::AbsPad> = board.abs_pads().into_iter().filter(|ap| parts.contains(&ap.part)).collect();
    let (cl, nl) = (|a: usize, c: usize| board.pair_clearance(a, c), board.layers.len());
    let drop_t: Vec<bool> = board.tracks.iter().map(|t| !t.locked && new_pads.iter().any(|ap| ap.net != t.net && ap.layers & (1 << t.layer) != 0 && ap.shape.dist_seg(t.a, t.b) - t.width / 2.0 < cl(ap.net, t.net) - 1e-6)).collect();
    let all_pads = board.abs_pads();
    let by_pad = |ap: &crate::board::AbsPad, v: &crate::board::Via| ap.net == v.net && ap.kind == crate::board::PadKind::Smd && ap.shape.sdf(v.pos) > 0.0 && ap.shape.sdf(v.pos) - v.dia / 2.0 < via_pad_gap(board, ap.layers) - 1e-6 && !via_in_a_pad(&all_pads, v, nl);
    let drop_v: Vec<bool> = board.vias.iter().map(|v| !v.locked && new_pads.iter().any(|ap| ap.layers & v.layer_mask(nl) != 0 && ((ap.net != v.net && ap.shape.sdf(v.pos) - v.dia / 2.0 < cl(ap.net, v.net) - 1e-6) || by_pad(ap, v)))).collect();
    let (nt, nv) = (drop_t.iter().filter(|d| **d).count(), drop_v.iter().filter(|d| **d).count());
    let mut taken: Vec<usize> = board.tracks.iter().zip(&drop_t).filter(|x| *x.1).map(|x| x.0.net).chain(board.vias.iter().zip(&drop_v).filter(|x| *x.1).map(|x| x.0.net)).collect();
    taken.sort();
    taken.dedup();
    let (mut it, mut iv) = (drop_t.iter(), drop_v.iter());
    board.tracks.retain(|_| !*it.next().unwrap());
    board.vias.retain(|_| !*iv.next().unwrap());
    (nt, nv, taken)
}

/// The vias through the board under the project's minimums (`Rules::min_via`, `min_drill`,
/// `min_ring`), as (diameter, drill, how many), most first: KiCad's check calls them errors.
pub fn vias_under_minimums(b: &Board) -> Vec<(f64, f64, usize)> {
    let r = &b.rules;
    let nl = b.layers.len();
    let mut out: Vec<(f64, f64, usize)> = Vec::new();
    for v in b.vias.iter().filter(|v| v.through(nl)) {
        let under = v.dia < r.min_via - 1e-9 || v.drill < r.min_drill - 1e-9 || (v.dia - v.drill) / 2.0 < r.min_ring - 1e-9;
        if !under {
            continue;
        }
        match out.iter_mut().find(|o| (o.0 - v.dia).abs() < 1e-6 && (o.1 - v.drill).abs() < 1e-6) {
            Some(o) => o.2 += 1,
            None => out.push((v.dia, v.drill, 1)),
        }
    }
    out.sort_by_key(|o| std::cmp::Reverse(o.2));
    out
}
