// SPDX-License-Identifier: Apache-2.0
//! Grid router with negotiated congestion.
//!
//! Stage one routes every net along its cheapest path and lets nets overlap. Overlaps get more
//! expensive round by round, both for the moment (present cost) and for good (history cost), until
//! the nets have negotiated who goes where. Each layer has a preferred direction, which keeps the
//! first result orderly. Stage two takes the legal result and re-routes net after net with the
//! direction rule relaxed, keeping a new path only when it is shorter or needs fewer vias.
//!
//! Spacing is exact at the grid points: a cell is closed to a net when a track centred there would
//! come too close to foreign copper. Distances carry a small margin for what can happen between
//! two grid points, so the finished tracks pass an exact design rule check.

use crate::board::*;
use crate::geom::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::time::Instant;

const FREE: u16 = 0;
const ALL: u16 = u16::MAX;
const SRC: u8 = 255;
const MOVES: [(i32, i32); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LayerRole {
    Horizontal,
    Vertical,
    /// Rising diagonal: up to the right.
    Diag45,
    /// Falling diagonal: down to the right.
    Diag135,
    /// Both diagonals.
    Diagonal,
    Any,
    /// Plane layer: no tracks, vias pass through.
    Plane,
}

impl LayerRole {
    pub fn parse(s: &str) -> Option<LayerRole> {
        Some(match s {
            "h" | "horizontal" => LayerRole::Horizontal,
            "v" | "vertical" => LayerRole::Vertical,
            "45" => LayerRole::Diag45,
            "135" => LayerRole::Diag135,
            "x" | "d" | "diagonal" => LayerRole::Diagonal,
            "any" | "a" => LayerRole::Any,
            "plane" | "p" => LayerRole::Plane,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            LayerRole::Horizontal => "h",
            LayerRole::Vertical => "v",
            LayerRole::Diag45 => "45",
            LayerRole::Diag135 => "135",
            LayerRole::Diagonal => "x",
            LayerRole::Any => "any",
            LayerRole::Plane => "plane",
        }
    }
}

/// Directions the inner signal layers take in turn; after the last the list starts again.
pub const INNER_PALETTE: [LayerRole; 5] = [LayerRole::Diag45, LayerRole::Diag135, LayerRole::Any, LayerRole::Horizontal, LayerRole::Vertical];

/// Front horizontal, back vertical. The inner signal layers take their directions from
/// [`INNER_PALETTE`] in order: 45 degrees, 135 degrees, free, horizontal, vertical, and round
/// again. Inner layers whose zones cover the board are planes.
pub fn default_roles(board: &Board) -> Vec<LayerRole> {
    let n = board.layers.len();
    let planes = board.plane_layer_mask();
    let mut inner = 0;
    (0..n)
        .map(|l| {
            if l == 0 {
                LayerRole::Horizontal
            } else if l == n - 1 {
                LayerRole::Vertical
            } else if planes & (1 << l) != 0 {
                LayerRole::Plane
            } else {
                inner += 1;
                INNER_PALETTE[(inner - 1) % INNER_PALETTE.len()]
            }
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct RouteParams {
    /// Grid pitch in mm.
    pub grid: f64,
    /// Negotiation rounds at most.
    pub max_iter: usize,
    /// What a via costs, as mm of track.
    pub via_cost: f64,
    /// What a 45 degree bend costs, as mm of track.
    pub turn_cost: f64,
    /// Extra cost of running against a layer's direction: 1.0 doubles the cost of a cross move.
    pub dir_penalty: f64,
    pub pres_start: f64,
    pub pres_mul: f64,
    pub hist_inc: f64,
    /// Rounds without progress before the remaining overlaps are settled by force.
    pub patience: usize,
    /// Role per copper layer; empty picks [`default_roles`].
    pub roles: Vec<LayerRole>,
    /// Nets carried by a plane: their surface pads only get a via.
    pub plane_nets: Vec<usize>,
    /// Also treat every net with a zone on a plane layer as a plane net.
    pub auto_planes: bool,
    /// Nets left alone.
    pub skip_nets: Vec<usize>,
    /// Stage two: passes, and the costs it uses.
    pub optimize_passes: usize,
    pub opt_dir_penalty: f64,
    pub opt_via_cost: f64,
}

impl Default for RouteParams {
    fn default() -> RouteParams {
        RouteParams {
            grid: 0.1,
            max_iter: 40,
            via_cost: 2.0,
            turn_cost: 0.05,
            dir_penalty: 1.0,
            pres_start: 0.5,
            pres_mul: 1.5,
            hist_inc: 0.4,
            patience: 6,
            roles: Vec::new(),
            plane_nets: Vec::new(),
            auto_planes: true,
            skip_nets: Vec::new(),
            optimize_passes: 3,
            opt_dir_penalty: 0.1,
            opt_via_cost: 6.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct IterStat {
    pub stage: &'static str,
    pub iter: usize,
    pub rerouted: usize,
    pub conflict_nets: usize,
    pub conflict_cells: usize,
    pub missing: usize,
    pub length: f64,
    pub vias: usize,
    pub ms: u128,
}

struct Term {
    center: Pt,
    cells: Vec<u32>,
}

#[derive(Clone)]
struct Path {
    nodes: Vec<u32>,
    from: Option<usize>,
    to: Option<usize>,
}

struct NetState {
    net: usize,
    /// Routing class: index into the router's list of distinct track and via sizes.
    k: usize,
    plane: bool,
    terms: Vec<Term>,
    paths: Vec<Path>,
    /// Occupancy entries per routing class.
    claims_t: Vec<Vec<u32>>,
    claims_v: Vec<Vec<u32>>,
    missing: usize,
    len_est: f64,
}

/// Track and via size of a routing class.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Size {
    w: f64,
    cl: f64,
    vd: f64,
    drill: f64,
}

enum Goal<'a> {
    Cells(&'a [u32]),
    /// Any place where the net may drop a via.
    Via,
}

pub struct Router {
    pub nx: usize,
    pub ny: usize,
    pub nl: usize,
    plane: usize,
    x0: f64,
    y0: f64,
    g: f64,
    p: RouteParams,
    pub roles: Vec<LayerRole>,
    sizes: Vec<Size>,
    /// Per routing class: where a track centre line (t) or a via centre (v) may not go.
    hard_t: Vec<Vec<u16>>,
    hard_v: Vec<Vec<u16>>,
    /// Per routing class: how many nets' copper is too close for a centre line or via there.
    occ_t: Vec<Vec<u16>>,
    occ_v: Vec<Vec<u16>>,
    hist_t: Vec<f32>,
    hist_v: Vec<f32>,
    mark_t: Vec<u32>,
    mark_v: Vec<u32>,
    mark_gen: u32,
    gcost: Vec<f32>,
    seen: Vec<u32>,
    closed: Vec<u32>,
    goal: Vec<u32>,
    parent: Vec<u8>,
    sgen: u32,
    intree: Vec<u32>,
    tgen: u32,
    /// Directions in which the net's tree leaves each of its cells, one bit per direction.
    tdir: Vec<u8>,
    vblock: Vec<u32>,
    vgen: u32,
    /// Keep-out discs `[from class][against class]`: track or via of one class against the
    /// centre line (t) or via centre (v) of another.
    disc_tt: Vec<Vec<Vec<i64>>>,
    disc_tv: Vec<Vec<Vec<i64>>>,
    disc_vt: Vec<Vec<Vec<i64>>>,
    disc_vv: Vec<Vec<Vec<i64>>>,
    disc_own: Vec<Vec<i64>>,
    off: [i64; 8],
    mcost: Vec<[f32; 8]>,
    turn: [f32; 5],
    via_cells: f32,
    pres: f32,
    hist_w: f32,
    heap: BinaryHeap<Reverse<(u32, u32)>>,
    nets: Vec<NetState>,
    pub stats: Vec<IterStat>,
    pub warnings: Vec<String>,
}

fn disc(r: f64, g: f64, nx: usize) -> Vec<i64> {
    let rc = r / g;
    let n = rc.ceil() as i64;
    let mut v = Vec::new();
    for dy in -n..=n {
        for dx in -n..=n {
            if ((dx * dx + dy * dy) as f64) < rc * rc {
                v.push(dy * nx as i64 + dx);
            }
        }
    }
    v
}

struct Grid {
    nx: usize,
    ny: usize,
    x0: f64,
    y0: f64,
    g: f64,
}

impl Grid {
    /// Mark the cells closer than `radius` to a shape. A cell reached by two different owners is
    /// closed to everyone.
    fn stamp<F: Fn(Pt) -> f64>(&self, map: &mut [u16], bb: Aabb, radius: f64, owner: u16, f: F) {
        let bb = bb.grow(radius);
        let cl = |v: f64, n: usize| (v.max(0.0) as usize).min(n - 1);
        let ix0 = cl(((bb.lo.x - self.x0) / self.g).floor(), self.nx);
        let ix1 = cl(((bb.hi.x - self.x0) / self.g).ceil(), self.nx);
        let iy0 = cl(((bb.lo.y - self.y0) / self.g).floor(), self.ny);
        let iy1 = cl(((bb.hi.y - self.y0) / self.g).ceil(), self.ny);
        for iy in iy0..=iy1 {
            for ix in ix0..=ix1 {
                let p = Pt::new(self.x0 + ix as f64 * self.g, self.y0 + iy as f64 * self.g);
                if f(p) < radius {
                    let c = &mut map[iy * self.nx + ix];
                    *c = if *c == FREE || *c == owner { owner } else { ALL };
                }
            }
        }
    }
}

impl Router {
    pub fn new(b: &Board, params: &RouteParams) -> Router {
        let rules = b.rules.clone();
        let g = params.grid;
        // Margin for the dip a distance can take between two grid points one diagonal step apart.
        let m = |d: f64| (d * d + g * g / 2.0).sqrt();
        let size_of = |net: usize| {
            let c = b.class_of(net);
            Size { w: c.track_width, cl: c.clearance, vd: c.via_dia, drill: c.via_drill }
        };
        // Routing classes: the distinct sizes in use, the default first.
        let mut sizes = vec![size_of(NO_NET)];
        let mut net_k = vec![0usize; b.nets.len()];
        for net in 1..b.nets.len() {
            let sz = size_of(net);
            net_k[net] = sizes.iter().position(|s| *s == sz).unwrap_or_else(|| {
                sizes.push(sz);
                sizes.len() - 1
            });
        }
        // A class with a wide track gets a narrow twin: the default track and via with the class's
        // own clearance. A net whose wide track cannot reach a pad falls back to the twin, and so
        // keeps the spacing its class asks for.
        let mut narrow_of = vec![0usize; sizes.len()];
        for k in 1..narrow_of.len() {
            let twin = Size { cl: sizes[k].cl, ..sizes[0] };
            narrow_of[k] = if sizes[k].w <= sizes[0].w {
                k
            } else {
                sizes.iter().position(|s| *s == twin).unwrap_or_else(|| {
                    sizes.push(twin);
                    sizes.len() - 1
                })
            };
        }
        let nk = sizes.len();
        let pair = |a: &Size, c: &Size| a.cl.max(c.cl);
        let mut rmax: f64 = 0.0;
        for a in &sizes {
            for c in &sizes {
                rmax = rmax.max(m(a.vd / 2.0 + c.vd / 2.0 + pair(a, c))).max(m(a.w / 2.0 + c.w / 2.0 + pair(a, c)));
            }
            rmax = rmax.max(m(a.drill + rules.hole_to_hole));
        }
        let bw = (rmax / g).ceil() as usize + 2;
        let bb = b.bbox();
        let x0 = (bb.lo.x / g).floor() * g - bw as f64 * g;
        let y0 = (bb.lo.y / g).floor() * g - bw as f64 * g;
        let nx = ((bb.hi.x - x0) / g).ceil() as usize + 1 + bw;
        let ny = ((bb.hi.y - y0) / g).ceil() as usize + 1 + bw;
        let nl = b.layers.len();
        let plane = nx * ny;
        let grid = Grid { nx, ny, x0, y0, g };
        let mut warnings = Vec::new();

        let mut roles = if params.roles.len() == nl { params.roles.clone() } else { default_roles(b) };
        if roles.iter().all(|r| *r == LayerRole::Plane) {
            roles = vec![LayerRole::Any; nl];
        }

        let pads = b.abs_pads();
        let mut inpad = vec![FREE; plane * nl];
        for ap in &pads {
            if ap.net != NO_NET && ap.kind != PadKind::NpThru {
                let sh = ap.shape;
                for l in 0..nl {
                    if ap.layers & (1 << l) != 0 {
                        grid.stamp(&mut inpad[l * plane..(l + 1) * plane], sh.aabb(), 1e-9, 1, |p| sh.sdf(p));
                    }
                }
            }
        }

        // Outside of the board, found by flooding from a corner up to the outline.
        let mut outside = vec![false; plane];
        if !b.edges.is_empty() {
            let mut wall = vec![FREE; plane];
            for &(a, c) in &b.edges {
                let mut ebb = Aabb::empty();
                ebb.add(a);
                ebb.add(c);
                grid.stamp(&mut wall, ebb, g * 1.5, ALL, |p| dist_pt_seg(p, a, c));
            }
            let mut stack = vec![0usize];
            outside[0] = true;
            while let Some(c) = stack.pop() {
                let (ix, iy) = (c % nx, c / nx);
                let mut go = |n: usize| {
                    if !outside[n] && wall[n] == FREE {
                        outside[n] = true;
                        stack.push(n);
                    }
                };
                if ix > 0 {
                    go(c - 1);
                }
                if ix + 1 < nx {
                    go(c + 1);
                }
                if iy > 0 {
                    go(c - nx);
                }
                if iy + 1 < ny {
                    go(c + nx);
                }
            }
            let cell_of = |p: Pt| {
                let ix = (((p.x - x0) / g).round().max(0.0) as usize).min(nx - 1);
                let iy = (((p.y - y0) / g).round().max(0.0) as usize).min(ny - 1);
                iy * nx + ix
            };
            let net_pads = pads.iter().filter(|p| p.net != NO_NET).count();
            let out_pads = pads.iter().filter(|p| p.net != NO_NET && outside[cell_of(p.shape.c)]).count();
            if out_pads * 2 > net_pads {
                warnings.push("board outline is not closed: routing without an outline".into());
                outside.iter_mut().for_each(|o| *o = false);
            }
        }

        let keepouts = b.abs_keepouts();
        let mut hard_t: Vec<Vec<u16>> = Vec::new();
        let mut hard_v: Vec<Vec<u16>> = Vec::new();
        for sz in &sizes {
            let (w, vd) = (sz.w, sz.vd);
            let mut ht = vec![FREE; plane * nl];
            let mut hv = vec![FREE; plane];
            for ap in &pads {
                let hole = ap.kind == PadKind::NpThru;
                let owner = if ap.net == NO_NET || hole || ap.net >= ALL as usize { ALL } else { ap.net as u16 };
                let cl = if hole { rules.hole_clearance } else { sz.cl.max(size_of(ap.net).cl) };
                let sh = ap.shape;
                let bbx = sh.aabb();
                for l in 0..nl {
                    if ap.layers & (1 << l) != 0 {
                        grid.stamp(&mut ht[l * plane..(l + 1) * plane], bbx, m(cl + w / 2.0), owner, |p| sh.sdf(p));
                    }
                }
                grid.stamp(&mut hv, bbx, m(cl + vd / 2.0), owner, |p| sh.sdf(p));
                // No via on top of a pad, the net's own pads included.
                grid.stamp(&mut hv, bbx, m(vd / 2.0), ALL, |p| sh.sdf(p));
            }
            let mut edge_t = vec![FREE; plane];
            let mut edge_v = vec![FREE; plane];
            for &(a, c) in &b.edges {
                let mut ebb = Aabb::empty();
                ebb.add(a);
                ebb.add(c);
                grid.stamp(&mut edge_t, ebb, m(rules.edge_clearance + w / 2.0), ALL, |p| dist_pt_seg(p, a, c));
                grid.stamp(&mut edge_v, ebb, m(rules.edge_clearance + vd / 2.0), ALL, |p| dist_pt_seg(p, a, c));
            }
            // Keep-out areas: no track centre line where the track would reach in, no via likewise.
            let mut keep_t = vec![FREE; plane * nl];
            for k in &keepouts {
                let mut kbb = Aabb::empty();
                for p in &k.poly {
                    kbb.add(*p);
                }
                if k.no_tracks {
                    for l in 0..nl {
                        if k.layers & (1 << l) != 0 {
                            grid.stamp(&mut keep_t[l * plane..(l + 1) * plane], kbb, m(w / 2.0), ALL, |p| poly_sdf(p, &k.poly));
                        }
                    }
                }
                if k.no_vias {
                    grid.stamp(&mut edge_v, kbb, m(vd / 2.0), ALL, |p| poly_sdf(p, &k.poly));
                }
            }
            for iy in 0..ny {
                for ix in 0..nx {
                    let c = iy * nx + ix;
                    // A closed band around the grid, so that searches and stamps need no bounds checks.
                    let band = ix < bw || iy < bw || ix >= nx - bw || iy >= ny - bw;
                    if band || edge_v[c] != FREE || outside[c] {
                        hv[c] = ALL;
                    }
                    for l in 0..nl {
                        let n = l * plane + c;
                        // A pad at the board edge stays reachable inside its own copper.
                        if band || roles[l] == LayerRole::Plane || ((edge_t[c] != FREE || outside[c] || keep_t[n] != FREE) && inpad[n] == FREE) {
                            ht[n] = ALL;
                        }
                    }
                }
            }
            hard_t.push(ht);
            hard_v.push(hv);
        }

        // Nets and the cells where a track may end on each pad.
        let allowed = |h: u16, net: usize| h == FREE || h as usize == net;
        let mut by_net: Vec<Vec<usize>> = vec![Vec::new(); b.nets.len()];
        for (i, ap) in pads.iter().enumerate() {
            if ap.net != NO_NET && ap.net < ALL as usize && ap.kind != PadKind::NpThru {
                by_net[ap.net].push(i);
            }
        }
        let plane_mask = (0..nl).filter(|&l| roles[l] == LayerRole::Plane).fold(0u32, |m, l| m | (1 << l));
        let mut nets = Vec::new();
        for (net, list) in by_net.iter().enumerate() {
            if params.skip_nets.contains(&net) {
                continue;
            }
            let zone_layers = b.plane_layers(net) & plane_mask;
            let is_plane = params.plane_nets.contains(&net) || (params.auto_planes && zone_layers != 0);
            let term_cells = |k: usize| -> Vec<(usize, Vec<u32>)> {
                let w = sizes[k].w;
                let mut out = Vec::new();
                for &pi in list {
                    let ap = &pads[pi];
                    if is_plane && (ap.kind == PadKind::Thru || ap.layers & zone_layers != 0) {
                        continue; // the plane reaches a through-hole pad directly
                    }
                    let sh = ap.shape;
                    let bbx = sh.aabb();
                    let mut cells = Vec::new();
                    let ix0 = ((bbx.lo.x - x0) / g).floor().max(0.0) as usize;
                    let ix1 = (((bbx.hi.x - x0) / g).ceil() as usize).min(nx - 1);
                    let iy0 = ((bbx.lo.y - y0) / g).floor().max(0.0) as usize;
                    let iy1 = (((bbx.hi.y - y0) / g).ceil() as usize).min(ny - 1);
                    for l in 0..nl {
                        if ap.layers & (1 << l) == 0 {
                            continue;
                        }
                        for iy in iy0..=iy1 {
                            for ix in ix0..=ix1 {
                                let p = Pt::new(x0 + ix as f64 * g, y0 + iy as f64 * g);
                                let n = l * plane + iy * nx + ix;
                                // Inside the pad by half a track: the track end stays within the pad copper.
                                if sh.sdf(p) <= -w / 2.0 + 1e-9 && allowed(hard_t[k][n], net) {
                                    cells.push(n as u32);
                                }
                            }
                        }
                    }
                    if cells.is_empty() {
                        // Pad narrower than the track or between grid lines: the nearest grid point.
                        let ix = (((sh.c.x - x0) / g).round().max(0.0) as usize).min(nx - 1);
                        let iy = (((sh.c.y - y0) / g).round().max(0.0) as usize).min(ny - 1);
                        for l in 0..nl {
                            let n = l * plane + iy * nx + ix;
                            if ap.layers & (1 << l) != 0 && allowed(hard_t[k][n], net) {
                                cells.push(n as u32);
                            }
                        }
                    }
                    out.push((pi, cells));
                }
                out
            };
            let mut k = net_k[net];
            let mut tc = term_cells(k);
            if k != 0 && narrow_of[k] != k && tc.iter().any(|t| t.1.is_empty()) {
                // A wide class that cannot reach a pad: the net falls back to the default width.
                let narrow = term_cells(narrow_of[k]);
                if narrow.iter().filter(|t| t.1.is_empty()).count() < tc.iter().filter(|t| t.1.is_empty()).count() {
                    warnings.push(format!(
                        "net {} routed at the default width {} mm: its class width {} mm does not fit every pad",
                        b.net_name(net),
                        sizes[0].w,
                        sizes[k].w
                    ));
                    k = narrow_of[k];
                    tc = narrow;
                }
            }
            let mut terms = Vec::new();
            for (pi, cells) in tc {
                let ap = &pads[pi];
                if cells.is_empty() {
                    let part = &b.parts[ap.part];
                    warnings.push(format!(
                        "pad {}.{} ({}) has no free grid point: use a finer grid or a narrower track",
                        part.refdes,
                        part.pads[ap.pad].name,
                        b.net_name(net)
                    ));
                }
                terms.push(Term { center: ap.shape.c, cells });
            }
            if (is_plane && terms.is_empty()) || (!is_plane && terms.len() < 2) {
                continue;
            }
            let centers: Vec<Pt> = terms.iter().map(|t| t.center).collect();
            nets.push(NetState {
                net,
                k,
                plane: is_plane,
                len_est: if is_plane { 0.0 } else { mst_length(&centers, false) },
                terms,
                paths: Vec::new(),
                claims_t: vec![Vec::new(); nk],
                claims_v: vec![Vec::new(); nk],
                missing: 0,
            });
        }

        let discs = |f: &dyn Fn(&Size, &Size) -> f64| -> Vec<Vec<Vec<i64>>> {
            sizes.iter().map(|a| sizes.iter().map(|c| disc(m(f(a, c)), g, nx)).collect()).collect()
        };
        let disc_tt = discs(&|a, c| a.w / 2.0 + c.w / 2.0 + pair(a, c));
        let disc_tv = discs(&|a, c| a.w / 2.0 + c.vd / 2.0 + pair(a, c));
        let disc_vt = discs(&|a, c| a.vd / 2.0 + c.w / 2.0 + pair(a, c));
        let disc_vv = discs(&|a, c| (a.vd / 2.0 + c.vd / 2.0 + pair(a, c)).max(a.drill / 2.0 + c.drill / 2.0 + rules.hole_to_hole));
        let disc_own: Vec<Vec<i64>> = sizes.iter().map(|a| disc(m(a.drill + rules.hole_to_hole), g, nx)).collect();

        let mut off = [0i64; 8];
        for d in 0..8 {
            off[d] = MOVES[d].1 as i64 * nx as i64 + MOVES[d].0 as i64;
        }
        let mut r = Router {
            nx,
            ny,
            nl,
            plane,
            x0,
            y0,
            g,
            p: params.clone(),
            roles,
            sizes,
            hard_t,
            hard_v,
            occ_t: vec![vec![0; plane * nl]; nk],
            occ_v: vec![vec![0; plane]; nk],
            hist_t: vec![0.0; plane * nl],
            hist_v: vec![0.0; plane],
            mark_t: vec![0; plane * nl],
            mark_v: vec![0; plane],
            mark_gen: 0,
            gcost: vec![0.0; plane * nl],
            seen: vec![0; plane * nl],
            closed: vec![0; plane * nl],
            goal: vec![0; plane * nl],
            parent: vec![SRC; plane * nl],
            sgen: 0,
            intree: vec![0; plane * nl],
            tgen: 0,
            tdir: vec![0; plane * nl],
            vblock: vec![0; plane],
            vgen: 0,
            disc_tt,
            disc_tv,
            disc_vt,
            disc_vv,
            disc_own,
            off,
            mcost: Vec::new(),
            turn: [0.0; 5],
            via_cells: 0.0,
            pres: 0.0,
            hist_w: 1.0,
            heap: BinaryHeap::new(),
            nets,
            stats: Vec::new(),
            warnings,
        };
        r.set_costs(params.dir_penalty, params.via_cost);
        r
    }

    fn set_costs(&mut self, dir_pen: f64, via_mm: f64) {
        self.mcost = self
            .roles
            .iter()
            .map(|role| {
                let mut c = [0f32; 8];
                for (d, cost) in c.iter_mut().enumerate() {
                    let diag = d % 2 == 1;
                    let horizontal = d == 0 || d == 4;
                    // How far the move is from the layer's direction: 0, 0.5 (45 degrees) or 1 (across).
                    let cross = match role {
                        LayerRole::Horizontal => if horizontal { 0.0 } else if diag { 0.5 } else { 1.0 },
                        LayerRole::Vertical => if horizontal { 1.0 } else if diag { 0.5 } else { 0.0 },
                        // The grid's y axis points down: moves 3 and 7 rise to the right, 1 and 5 fall.
                        LayerRole::Diag45 => if d == 3 || d == 7 { 0.0 } else if diag { 1.0 } else { 0.5 },
                        LayerRole::Diag135 => if d == 1 || d == 5 { 0.0 } else if diag { 1.0 } else { 0.5 },
                        LayerRole::Diagonal => if diag { 0.0 } else { 0.5 },
                        _ => 0.0,
                    };
                    let len = if diag { std::f64::consts::SQRT_2 } else { 1.0 };
                    *cost = (len * (1.0 + dir_pen * cross)) as f32;
                }
                c
            })
            .collect();
        let t = (self.p.turn_cost / self.g) as f32;
        // By bend angle: 0, 45, 90, 135 and 180 degrees. Sharp corners are priced out.
        let sharp = (4.0 / self.g) as f32;
        self.turn = [0.0, t, 3.0 * t, sharp, sharp];
        self.via_cells = (via_mm / self.g) as f32;
    }

    fn window(&self, pts: &[Pt], margin_mm: f64) -> [i32; 4] {
        let mut bb = Aabb::empty();
        for p in pts {
            bb.add(*p);
        }
        let bb = bb.grow(margin_mm);
        [
            (((bb.lo.x - self.x0) / self.g).floor() as i32).max(0),
            (((bb.lo.y - self.y0) / self.g).floor() as i32).max(0),
            (((bb.hi.x - self.x0) / self.g).ceil() as i32).min(self.nx as i32 - 1),
            (((bb.hi.y - self.y0) / self.g).ceil() as i32).min(self.ny as i32 - 1),
        ]
    }

    fn backtrack(&self, mut n: usize) -> Vec<u32> {
        let mut v = vec![n as u32];
        loop {
            let pd = self.parent[n];
            if pd == SRC {
                break;
            }
            n = if pd < 8 { (n as i64 - self.off[pd as usize]) as usize } else { (pd as usize - 8) * self.plane + n % self.plane };
            v.push(n as u32);
        }
        v.reverse();
        v
    }

    /// Cheapest path from any source to the goal. `Err` carries the number of cells searched.
    fn search(&mut self, net: u16, k: usize, sources: &[u32], goal: Goal, target: Pt, hard: bool, win: [i32; 4]) -> Result<Vec<u32>, usize> {
        self.sgen += 1;
        let sg = self.sgen;
        let via_goal = matches!(goal, Goal::Via);
        if let Goal::Cells(cells) = goal {
            for &c in cells {
                self.goal[c as usize] = sg;
            }
        }
        let tx = ((target.x - self.x0) / self.g) as f32;
        let ty = ((target.y - self.y0) / self.g) as f32;
        let h = |ix: i32, iy: i32| -> f32 {
            if via_goal {
                return 0.0;
            }
            let dx = (ix as f32 - tx).abs();
            let dy = (iy as f32 - ty).abs();
            dx.max(dy) + 0.414_213_57 * dx.min(dy)
        };
        let (nx, plane) = (self.nx, self.plane);
        self.heap.clear();
        for &s in sources {
            let n = s as usize;
            self.seen[n] = sg;
            self.gcost[n] = 0.0;
            self.parent[n] = SRC;
            let c = n % plane;
            self.heap.push(Reverse((h((c % nx) as i32, (c / nx) as i32).to_bits(), s)));
        }
        let mut expanded = 0usize;
        while let Some(Reverse((_, n32))) = self.heap.pop() {
            let n = n32 as usize;
            if self.closed[n] == sg {
                continue;
            }
            self.closed[n] = sg;
            let pd = self.parent[n];
            let done = if via_goal { pd >= 8 && pd != SRC } else { self.goal[n] == sg };
            if done {
                return Ok(self.backtrack(n));
            }
            expanded += 1;
            let l = n / plane;
            let c = n % plane;
            let (ix, iy) = ((c % nx) as i32, (c / nx) as i32);
            let gn = self.gcost[n];
            let mc = self.mcost[l];
            for d in 0..8usize {
                let nn = (n as i64 + self.off[d]) as usize;
                let hd = self.hard_t[k][nn];
                if (hd != FREE && hd != net) || self.closed[nn] == sg {
                    continue;
                }
                let (jx, jy) = (ix + MOVES[d].0, iy + MOVES[d].1);
                if jx < win[0] || jy < win[1] || jx > win[2] || jy > win[3] {
                    continue;
                }
                let occ = self.occ_t[k][nn];
                if hard && occ > 0 {
                    continue;
                }
                let mut cost = mc[d] * (1.0 + self.hist_w * self.hist_t[nn]) * (1.0 + self.pres * occ as f32);
                if pd < 8 {
                    let diff = (d as i32 - pd as i32).rem_euclid(8);
                    cost += self.turn[diff.min(8 - diff) as usize];
                } else if pd == SRC && self.intree[n] == self.tgen {
                    // A branch must not leave the net's own track at a sharp angle either.
                    let sharp = (1u8 << ((d + 1) % 8)) | (1u8 << ((d + 7) % 8));
                    if self.tdir[n] & sharp != 0 {
                        cost += self.turn[3];
                    }
                }
                let ng = gn + cost;
                if self.seen[nn] != sg || ng < self.gcost[nn] {
                    self.seen[nn] = sg;
                    self.gcost[nn] = ng;
                    self.parent[nn] = d as u8;
                    self.heap.push(Reverse(((ng + h(jx, jy)).to_bits(), nn as u32)));
                }
            }
            let hv = self.hard_v[k][c];
            if (hv == FREE || hv == net) && self.vblock[c] != self.vgen {
                let ov = self.occ_v[k][c];
                if hard && ov > 0 {
                    continue;
                }
                for l2 in 0..self.nl {
                    if l2 == l {
                        continue;
                    }
                    let nn = l2 * plane + c;
                    let hd = self.hard_t[k][nn];
                    if (hd != FREE && hd != net) || self.closed[nn] == sg {
                        continue;
                    }
                    let o2 = self.occ_t[k][nn];
                    if hard && o2 > 0 {
                        continue;
                    }
                    let ng = gn + self.via_cells * (1.0 + self.hist_w * self.hist_v[c]) * (1.0 + self.pres * (ov + o2) as f32);
                    if self.seen[nn] != sg || ng < self.gcost[nn] {
                        self.seen[nn] = sg;
                        self.gcost[nn] = ng;
                        self.parent[nn] = 8 + l as u8;
                        self.heap.push(Reverse(((ng + h(ix, iy)).to_bits(), nn as u32)));
                    }
                }
            }
        }
        Err(expanded)
    }

    fn add_term(&mut self, term: &Term, t: usize, tree: &mut Vec<u32>, pad_of: &mut HashMap<u32, usize>) {
        for &c in &term.cells {
            if self.intree[c as usize] != self.tgen {
                self.intree[c as usize] = self.tgen;
                self.tdir[c as usize] = 0;
                tree.push(c);
            }
            pad_of.entry(c).or_insert(t);
        }
    }

    /// Keep later vias of the same net a hole spacing away from the vias on this path.
    fn block_own_vias(&mut self, k: usize, nodes: &[u32]) {
        for w in nodes.windows(2) {
            let (a, b) = (w[0] as usize % self.plane, w[1] as usize % self.plane);
            if a == b {
                for &o in &self.disc_own[k] {
                    self.vblock[(a as i64 + o) as usize] = self.vgen;
                }
            }
        }
    }

    /// Route one net from scratch. The net must hold no claims. With `hard` set, cells used by
    /// other nets are closed; otherwise they only cost more.
    fn route_net(&mut self, ni: usize, hard: bool) {
        let mut terms = std::mem::take(&mut self.nets[ni].terms);
        let net = self.nets[ni].net as u16;
        let k = self.nets[ni].k;
        let is_plane = self.nets[ni].plane;
        let full = [0, 0, self.nx as i32 - 1, self.ny as i32 - 1];
        let mut paths: Vec<Path>;
        'restart: loop {
            paths = Vec::new();
            self.vgen += 1;
            self.tgen += 1;
            if is_plane {
                for t in 0..terms.len() {
                    if terms[t].cells.is_empty() {
                        continue;
                    }
                    let c = terms[t].center;
                    let win = self.window(&[c], 5.0);
                    let mut r = self.search(net, k, &terms[t].cells, Goal::Via, c, hard, win);
                    if r.is_err() && win != full {
                        r = self.search(net, k, &terms[t].cells, Goal::Via, c, hard, full);
                    }
                    match r {
                        Ok(nodes) => {
                            self.block_own_vias(k, &nodes);
                            paths.push(Path { nodes, from: Some(t), to: None });
                        }
                        Err(_) if !hard => terms[t].cells.clear(),
                        Err(_) => {}
                    }
                }
                break;
            }
            let order = prim_order(&terms);
            if order.len() < 2 {
                break;
            }
            let centers: Vec<Pt> = order.iter().map(|&t| terms[t].center).collect();
            let win = self.window(&centers, 8.0);
            let mut tree: Vec<u32> = Vec::new();
            let mut pad_of: HashMap<u32, usize> = HashMap::new();
            self.add_term(&terms[order[0]], order[0], &mut tree, &mut pad_of);
            for &t in &order[1..] {
                let c = terms[t].center;
                let mut r = self.search(net, k, &tree, Goal::Cells(&terms[t].cells), c, hard, win);
                if r.is_err() && win != full {
                    r = self.search(net, k, &tree, Goal::Cells(&terms[t].cells), c, hard, full);
                }
                match r {
                    Ok(nodes) => {
                        let from = pad_of.get(&nodes[0]).copied();
                        for &n in &nodes {
                            if self.intree[n as usize] != self.tgen {
                                self.intree[n as usize] = self.tgen;
                                self.tdir[n as usize] = 0;
                                tree.push(n);
                            }
                        }
                        for w in nodes.windows(2) {
                            let step = w[1] as i64 - w[0] as i64;
                            if let Some(d) = self.off.iter().position(|&o| o == step) {
                                self.tdir[w[0] as usize] |= 1 << d;
                                self.tdir[w[1] as usize] |= 1 << ((d + 4) % 8);
                            }
                        }
                        self.block_own_vias(k, &nodes);
                        self.add_term(&terms[t], t, &mut tree, &mut pad_of);
                        paths.push(Path { nodes, from, to: Some(t) });
                    }
                    Err(expanded) if !hard => {
                        // Fixed copper walls a pad in for good. A small search means it was the
                        // starting pad: start again without it.
                        if paths.is_empty() && expanded < 4000 {
                            terms[order[0]].cells.clear();
                            continue 'restart;
                        }
                        terms[t].cells.clear();
                    }
                    Err(_) => {}
                }
            }
            break;
        }
        let ns = &mut self.nets[ni];
        ns.missing = if is_plane { terms.len() - paths.len() } else { terms.len().saturating_sub(1 + paths.len()) };
        ns.terms = terms;
        ns.paths = paths;
    }

    /// Enter the net's copper into the occupancy maps of every routing class.
    fn stamp(&mut self, ni: usize) {
        let plane = self.plane;
        let ka = self.nets[ni].k;
        let paths = std::mem::take(&mut self.nets[ni].paths);
        for kb in 0..self.sizes.len() {
            self.mark_gen += 1;
            let gen = self.mark_gen;
            let mut ct = std::mem::take(&mut self.nets[ni].claims_t[kb]);
            let mut cv = std::mem::take(&mut self.nets[ni].claims_v[kb]);
            let (occ_t, occ_v) = (&mut self.occ_t[kb], &mut self.occ_v[kb]);
            for path in &paths {
                for (i, &n) in path.nodes.iter().enumerate() {
                    let n = n as usize;
                    let (l, c) = (n / plane, n % plane);
                    for &o in &self.disc_tt[ka][kb] {
                        let q = l * plane + (c as i64 + o) as usize;
                        if self.mark_t[q] != gen {
                            self.mark_t[q] = gen;
                            occ_t[q] += 1;
                            ct.push(q as u32);
                        }
                    }
                    for &o in &self.disc_tv[ka][kb] {
                        let q = (c as i64 + o) as usize;
                        if self.mark_v[q] != gen {
                            self.mark_v[q] = gen;
                            occ_v[q] += 1;
                            cv.push(q as u32);
                        }
                    }
                    if i > 0 && path.nodes[i - 1] as usize % plane == c {
                        // Via: copper on every layer.
                        for l2 in 0..self.nl {
                            for &o in &self.disc_vt[ka][kb] {
                                let q = l2 * plane + (c as i64 + o) as usize;
                                if self.mark_t[q] != gen {
                                    self.mark_t[q] = gen;
                                    occ_t[q] += 1;
                                    ct.push(q as u32);
                                }
                            }
                        }
                        for &o in &self.disc_vv[ka][kb] {
                            let q = (c as i64 + o) as usize;
                            if self.mark_v[q] != gen {
                                self.mark_v[q] = gen;
                                occ_v[q] += 1;
                                cv.push(q as u32);
                            }
                        }
                    }
                }
            }
            self.nets[ni].claims_t[kb] = ct;
            self.nets[ni].claims_v[kb] = cv;
        }
        self.nets[ni].paths = paths;
    }

    fn ripup(&mut self, ni: usize) {
        for kb in 0..self.sizes.len() {
            let ct = std::mem::take(&mut self.nets[ni].claims_t[kb]);
            let cv = std::mem::take(&mut self.nets[ni].claims_v[kb]);
            for q in ct {
                self.occ_t[kb][q as usize] -= 1;
            }
            for q in cv {
                self.occ_v[kb][q as usize] -= 1;
            }
        }
        self.nets[ni].paths.clear();
    }

    /// Cells where the net runs into another net. With `learn` set they also gain history cost.
    fn conflicts(&mut self, ni: usize, learn: bool) -> usize {
        let plane = self.plane;
        let inc = self.p.hist_inc as f32;
        let k = self.nets[ni].k;
        let mut n = 0;
        for path in &self.nets[ni].paths {
            for (i, &node) in path.nodes.iter().enumerate() {
                let node = node as usize;
                if self.occ_t[k][node] >= 2 {
                    n += 1;
                    if learn {
                        self.hist_t[node] += inc;
                    }
                }
                let c = node % plane;
                if i > 0 && path.nodes[i - 1] as usize % plane == c && self.occ_v[k][c] >= 2 {
                    n += 1;
                    if learn {
                        self.hist_v[c] += inc;
                    }
                }
            }
        }
        n
    }

    fn stat(&self, stage: &'static str, iter: usize, rerouted: usize, conflict_nets: usize, conflict_cells: usize, t0: Instant) -> IterStat {
        let (length, vias) = self.length_vias();
        IterStat {
            stage,
            iter,
            rerouted,
            conflict_nets,
            conflict_cells,
            missing: self.nets.iter().map(|n| n.missing).sum(),
            length,
            vias,
            ms: t0.elapsed().as_millis(),
        }
    }

    fn length_vias(&self) -> (f64, usize) {
        let mut len = 0.0;
        let mut vias = 0;
        for ns in &self.nets {
            let (l, v) = self.path_metric(&ns.paths);
            len += l;
            vias += v;
        }
        (len * self.g, vias)
    }

    /// Track length in cells and number of vias.
    fn path_metric(&self, paths: &[Path]) -> (f64, usize) {
        let mut len = 0.0;
        let mut vias = 0;
        for p in paths {
            for w in p.nodes.windows(2) {
                let d = (w[1] as i64 - w[0] as i64).abs();
                if d == 1 || d == self.nx as i64 {
                    len += 1.0;
                } else if d < self.plane as i64 {
                    len += std::f64::consts::SQRT_2;
                } else {
                    vias += 1;
                }
            }
        }
        (len, vias)
    }

    /// Stage one: negotiate until no two nets overlap, then settle what is left by force.
    /// The callback sees every round and may stop the run by returning false.
    pub fn negotiate(&mut self, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) {
        self.set_costs(self.p.dir_penalty, self.p.via_cost);
        self.hist_w = 1.0;
        let mut order: Vec<usize> = (0..self.nets.len()).collect();
        order.sort_by(|&a, &b| self.nets[a].len_est.total_cmp(&self.nets[b].len_est).then(a.cmp(&b)));
        let mut conf = vec![usize::MAX; self.nets.len()];
        let mut best = (usize::MAX, 0);
        for iter in 0..self.p.max_iter {
            let t0 = Instant::now();
            self.pres = (self.p.pres_start * self.p.pres_mul.powi(iter as i32)).min(1e4) as f32;
            // All nets in trouble come out first, so the first ones back see free ground. The
            // order turns round by round: who yields is not always the same net.
            let mut todo: Vec<usize> = order.iter().cloned().filter(|&ni| conf[ni] > 0).collect();
            if iter > 0 && !todo.is_empty() {
                let k = iter % todo.len();
                todo.rotate_left(k);
            }
            for &ni in &todo {
                self.ripup(ni);
            }
            for &ni in &todo {
                self.route_net(ni, false);
                self.stamp(ni);
            }
            let (mut cells, mut nets) = (0, 0);
            for ni in 0..self.nets.len() {
                conf[ni] = self.conflicts(ni, true);
                cells += conf[ni];
                nets += (conf[ni] > 0) as usize;
            }
            let st = self.stat("negotiate", iter + 1, todo.len(), nets, cells, t0);
            self.stats.push(st.clone());
            if cells < best.0 {
                best = (cells, iter);
            }
            // No progress for a while: the rest is settled by force.
            if !cb(self, &st) || cells == 0 || iter - best.1 >= self.p.patience {
                break;
            }
        }
        self.legalize(cb);
    }

    /// Take out nets until nothing overlaps, then put them back around what stayed.
    fn legalize(&mut self, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) {
        let t0 = Instant::now();
        let mut ripped = Vec::new();
        loop {
            let mut worst = (0usize, usize::MAX);
            for ni in 0..self.nets.len() {
                let c = self.conflicts(ni, false);
                if c > worst.0 {
                    worst = (c, ni);
                }
            }
            if worst.0 == 0 {
                break;
            }
            self.ripup(worst.1);
            ripped.push(worst.1);
        }
        if ripped.is_empty() {
            return;
        }
        ripped.sort_by(|&a, &b| self.nets[a].len_est.total_cmp(&self.nets[b].len_est).then(a.cmp(&b)));
        self.hist_w = 0.0;
        for &ni in &ripped {
            self.route_net(ni, true);
            self.stamp(ni);
        }
        self.hist_w = 1.0;
        let st = self.stat("legalize", 1, ripped.len(), 0, 0, t0);
        self.stats.push(st.clone());
        cb(self, &st);
    }

    /// Stage two: re-route net after net around the others with the direction rule relaxed and
    /// vias dearer. A new route is kept when it connects at least as much and costs less.
    pub fn optimize(&mut self, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) {
        self.set_costs(self.p.opt_dir_penalty, self.p.opt_via_cost);
        self.hist_w = 0.0;
        let via_w = self.via_cells as f64;
        let mut order: Vec<usize> = (0..self.nets.len()).collect();
        order.sort_by(|&a, &b| self.nets[b].len_est.total_cmp(&self.nets[a].len_est).then(a.cmp(&b)));
        for pass in 0..self.p.optimize_passes {
            let t0 = Instant::now();
            let mut improved = 0;
            for &ni in &order {
                let old_paths = self.nets[ni].paths.clone();
                let old_missing = self.nets[ni].missing;
                let (ol, ov) = self.path_metric(&old_paths);
                self.ripup(ni);
                self.route_net(ni, true);
                let (nl, nv) = self.path_metric(&self.nets[ni].paths);
                let new_missing = self.nets[ni].missing;
                let better = new_missing < old_missing || (new_missing == old_missing && nl + nv as f64 * via_w < ol + ov as f64 * via_w - 1e-6);
                if better {
                    improved += 1;
                } else {
                    self.nets[ni].paths = old_paths;
                    self.nets[ni].missing = old_missing;
                }
                self.stamp(ni);
            }
            let st = self.stat("optimize", pass + 1, improved, 0, 0, t0);
            self.stats.push(st.clone());
            if !cb(self, &st) || improved == 0 {
                break;
            }
        }
    }

    fn pos(&self, node: u32) -> (usize, Pt) {
        let n = node as usize;
        let c = n % self.plane;
        (n / self.plane, Pt::new(self.x0 + (c % self.nx) as f64 * self.g, self.y0 + (c / self.nx) as f64 * self.g))
    }

    /// The routing as tracks and vias.
    pub fn emit(&self) -> (Vec<Track>, Vec<Via>) {
        let mut tracks = Vec::new();
        let mut vias = Vec::new();
        for ns in &self.nets {
            let Size { w, vd, drill, .. } = self.sizes[ns.k];
            for path in &ns.paths {
                let nodes = &path.nodes;
                let mut stub = |node: u32, term: Option<usize>| {
                    if let Some(t) = term {
                        let (l, p) = self.pos(node);
                        let c = ns.terms[t].center;
                        if p.dist(c) > 1e-6 {
                            tracks.push(Track { a: c, b: p, width: w, layer: l, net: ns.net });
                        }
                    }
                };
                stub(nodes[0], path.from);
                stub(nodes[nodes.len() - 1], path.to);
                let mut i = 0;
                while i + 1 < nodes.len() {
                    let d = nodes[i + 1] as i64 - nodes[i] as i64;
                    if d.unsigned_abs() as usize >= self.plane {
                        vias.push(Via { pos: self.pos(nodes[i]).1, dia: vd, drill, net: ns.net });
                        i += 1;
                        continue;
                    }
                    let mut j = i + 1;
                    while j + 1 < nodes.len() && nodes[j + 1] as i64 - nodes[j] as i64 == d {
                        j += 1;
                    }
                    let (l, a) = self.pos(nodes[i]);
                    tracks.push(Track { a, b: self.pos(nodes[j]).1, width: w, layer: l, net: ns.net });
                    i = j;
                }
            }
        }
        (tracks, vias)
    }

    /// Cells where two nets currently overlap, as board positions with their layer.
    pub fn conflict_points(&self) -> Vec<(usize, Pt)> {
        let mut v = Vec::new();
        for ns in &self.nets {
            for path in &ns.paths {
                for &n in &path.nodes {
                    if self.occ_t[ns.k][n as usize] >= 2 {
                        v.push(self.pos(n));
                    }
                }
            }
        }
        v
    }

    /// Change what stage two works with before calling [`Router::optimize`] again.
    pub fn set_optimize(&mut self, passes: usize, dir_penalty: f64, via_cost: f64) {
        self.p.optimize_passes = passes;
        self.p.opt_dir_penalty = dir_penalty;
        self.p.opt_via_cost = via_cost;
    }

    /// Nets that were handed to a plane.
    pub fn plane_nets(&self) -> Vec<usize> {
        self.nets.iter().filter(|n| n.plane).map(|n| n.net).collect()
    }

    /// Nets with connections that could not be made: (net, missing links).
    pub fn failed(&self) -> Vec<(usize, usize)> {
        self.nets.iter().filter(|n| n.missing > 0).map(|n| (n.net, n.missing)).collect()
    }

    pub fn net_count(&self) -> usize {
        self.nets.len()
    }
}

/// Order in which a net's pads join the tree: each next pad is the one nearest to those already in.
fn prim_order(terms: &[Term]) -> Vec<usize> {
    let live: Vec<usize> = (0..terms.len()).filter(|&t| !terms[t].cells.is_empty()).collect();
    if live.is_empty() {
        return live;
    }
    let mut order = vec![live[0]];
    let mut rest: Vec<usize> = live[1..].to_vec();
    let mut best: Vec<f64> = rest.iter().map(|&t| terms[t].center.dist(terms[live[0]].center)).collect();
    while !rest.is_empty() {
        let mut k = 0;
        for i in 1..rest.len() {
            if best[i] < best[k] {
                k = i;
            }
        }
        let t = rest.swap_remove(k);
        best.swap_remove(k);
        for (i, &u) in rest.iter().enumerate() {
            best[i] = best[i].min(terms[u].center.dist(terms[t].center));
        }
        order.push(t);
    }
    order
}

/// Route the board in both stages and put the result on it.
pub fn route(board: &mut Board, params: &RouteParams, cb: &mut dyn FnMut(&Router, &IterStat) -> bool) -> Router {
    let mut r = Router::new(board, params);
    r.negotiate(cb);
    if params.optimize_passes > 0 {
        r.optimize(cb);
    }
    let (tracks, vias) = r.emit();
    board.tracks = tracks;
    board.vias = vias;
    r
}
