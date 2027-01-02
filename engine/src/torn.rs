// SPDX-License-Identifier: Apache-2.0
//! Planes that the vias of a routing would tear (PCB-580). The router takes a plane for whole
//! within its outline, but each via of another net eats a hole in it, and where holes run together
//! a piece of the plane comes loose with the pins that stand in it. Here the copper a pour would
//! leave is reckoned on a fine grid, before and after, and the vias that tore it are named, so
//! that their nets can be laid again with those places closed to vias (`link::mend`).

use crate::board::{Board, Keepout, PadKind, Via, NO_NET};
use crate::drc;
use crate::geom::{dist_pt_seg, point_in_poly, Pt, RBox};
use std::collections::{HashMap, HashSet};

/// Grid of the reckoning, mm; coarser on a board so large that a layer would pass `MOST` points.
const STEP: f64 = 0.05;
const MOST: f64 = 12e6;
/// How far outside the hole round a via its neighbours are looked for, in grid steps.
const BESIDE: f64 = 3.0;

/// The middle lines of the copper the plane layers would be poured with, in the pieces that hang
/// together: a grid point is in a piece when a strip of the zone's least width fits round it.
pub struct Pour {
    lo: Pt,
    step: f64,
    nx: usize,
    ny: usize,
    layers: Vec<Layer>,
    /// By zone: its net and half its least width.
    zones: Vec<(usize, f64)>,
}

struct Layer {
    layer: usize,
    /// The zone that has the point, plus one; 0 none.
    owner: Vec<u16>,
    /// The piece of copper the point is in; 0 none.
    part: Vec<u32>,
}

impl Pour {
    /// The pour of `board`'s plane layers, as `mask` names them.
    pub fn of(board: &Board, mask: u32) -> Pour {
        let bb = board.bbox();
        let step = STEP.max((bb.area() / MOST).sqrt());
        let (nx, ny) = ((bb.w() / step).ceil() as usize + 1, (bb.h() / step).ceil() as usize + 1);
        let zones = board.zones.iter().map(|z| (z.net, z.min_width / 2.0)).collect();
        let mut pour = Pour { lo: bb.lo, step, nx, ny, layers: Vec::new(), zones };
        let keepouts = board.drawn_keepouts();
        for l in (0..board.layers.len()).filter(|l| mask & (1 << l) != 0) {
            let owner = pour.owners(board, l, &keepouts);
            let shut = pour.shut(board, l, &owner);
            let part = pour.pieces(&owner, &shut);
            pour.layers.push(Layer { layer: l, owner, part });
        }
        pour
    }

    fn at(&self, c: usize) -> Pt {
        Pt::new(self.lo.x + (c % self.nx) as f64 * self.step, self.lo.y + (c / self.nx) as f64 * self.step)
    }

    /// The points of the box from `lo` to `hi`.
    fn within(&self, lo: Pt, hi: Pt) -> impl Iterator<Item = usize> + '_ {
        let cell = |v: f64, n: usize| (v.max(0.0) as usize).min(n);
        let (x0, x1) = (cell(((lo.x - self.lo.x) / self.step).ceil(), self.nx), cell(((hi.x - self.lo.x) / self.step).floor() + 1.0, self.nx));
        let (y0, y1) = (cell(((lo.y - self.lo.y) / self.step).ceil(), self.ny), cell(((hi.y - self.lo.y) / self.step).floor() + 1.0, self.ny));
        (y0..y1).flat_map(move |y| (x0..x1).map(move |x| y * self.nx + x))
    }

    fn fill(&self, own: &mut [u16], poly: &[Pt], with: u16) {
        let mut xs: Vec<f64> = Vec::new();
        for iy in 0..self.ny {
            let y = self.lo.y + iy as f64 * self.step + 1e-7;
            xs.clear();
            for i in 0..poly.len() {
                let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                if (a.y > y) != (b.y > y) {
                    xs.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
                }
            }
            xs.sort_by(f64::total_cmp);
            for s in xs.as_chunks::<2>().0 {
                let (i0, i1) = (((s[0] - self.lo.x) / self.step).ceil().max(0.0) as usize, ((s[1] - self.lo.x) / self.step).floor());
                if i1 >= 0.0 && i0 < self.nx {
                    own[iy * self.nx + i0..=iy * self.nx + (i1 as usize).min(self.nx - 1).max(i0)].fill(with);
                }
            }
        }
    }

    fn owners(&self, board: &Board, l: usize, keepouts: &[Keepout]) -> Vec<u16> {
        let mut own = vec![0u16; self.nx * self.ny];
        let mut order: Vec<usize> = (0..board.zones.len()).filter(|&z| board.zones[z].layers & (1 << l) != 0 && z < u16::MAX as usize - 1).collect();
        order.sort_by(|&a, &b| board.zones[a].priority.cmp(&board.zones[b].priority).then(board.zones[b].area.total_cmp(&board.zones[a].area)));
        for z in order {
            for poly in &board.zones[z].polys {
                self.fill(&mut own, poly, z as u16 + 1);
            }
        }
        for k in keepouts.iter().filter(|k| k.no_pour && k.layers & (1 << l) != 0) {
            self.fill(&mut own, &k.poly, 0);
        }
        own
    }

    /// Where the middle of a strip of the zone cannot run: too near other copper, a hole, the
    /// board's edge, or the edge of the zone.
    fn shut(&self, board: &Board, l: usize, own: &[u16]) -> Vec<bool> {
        let mut shut = vec![false; own.len()];
        let zones: Vec<usize> = (0..board.zones.len()).filter(|&z| board.zones[z].layers & (1 << l) != 0).collect();
        let half = zones.iter().map(|&z| self.zones[z].1).fold(0.0, f64::max);
        // By zone, how far its copper keeps from the net.
        let keeps = |net: usize| -> Vec<Option<f64>> { board.zones.iter().map(|z| (z.net != net || net == NO_NET).then(|| if net == NO_NET { board.rules.clearance.max(z.gap) } else { board.pair_clearance(net, z.net).max(z.gap) })).collect() };
        let mut by_net: HashMap<usize, Vec<Option<f64>>> = HashMap::new();
        let mut stamp = |net: usize, (lo, hi): (Pt, Pt), least: f64, dist: &dyn Fn(Pt) -> f64| {
            let keep = by_net.entry(net).or_insert_with(|| keeps(net));
            let most = zones.iter().filter_map(|&z| keep[z]).fold(least, f64::max) + half;
            for c in self.within(Pt::new(lo.x - most, lo.y - most), Pt::new(hi.x + most, hi.y + most)) {
                if own[c] == 0 || shut[c] {
                    continue;
                }
                let z = own[c] as usize - 1;
                if keep[z].is_some_and(|k| dist(self.at(c)) < k.max(least) + self.zones[z].1 - self.step / 2.0) {
                    shut[c] = true;
                }
            }
        };
        let hole = board.rules.hole_clearance;
        for v in board.vias.iter().filter(|v| v.layer_mask(board.layers.len()) & (1 << l) != 0) {
            let r = (v.dia / 2.0).max(v.drill / 2.0 + hole);
            stamp(v.net, (Pt::new(v.pos.x - r, v.pos.y - r), Pt::new(v.pos.x + r, v.pos.y + r)), 0.0, &|p| (p.dist(v.pos) - v.dia / 2.0).min(p.dist(v.pos) - v.drill / 2.0 - hole + board.rules.clearance));
        }
        for p in board.abs_pads().iter().filter(|p| p.layers & (1 << l) != 0 || p.kind != PadKind::Smd) {
            let bb = p.shape.aabb();
            let (net, least) = if p.kind == PadKind::NpThru { (NO_NET, hole) } else { (p.net, (hole - p.ring).max(0.0)) };
            stamp(net, (bb.lo, bb.hi), least, &|q| p.shape.sdf(q));
        }
        let between = |a: Pt, b: Pt| (Pt::new(a.x.min(b.x), a.y.min(b.y)), Pt::new(a.x.max(b.x), a.y.max(b.y)));
        for t in board.tracks.iter().filter(|t| t.layer == l) {
            let (lo, hi) = between(t.a, t.b);
            let w = t.width / 2.0;
            stamp(t.net, (Pt::new(lo.x - w, lo.y - w), Pt::new(hi.x + w, hi.y + w)), 0.0, &|p| dist_pt_seg(p, t.a, t.b) - w);
        }
        for &(a, b) in &board.edges {
            stamp(NO_NET, between(a, b), board.rules.edge_clearance, &|p| dist_pt_seg(p, a, b));
        }
        // The edge of a zone, and of one laid over it, which it keeps off.
        for &z in &zones {
            for &y in &zones {
                let (me, other) = (&board.zones[z], &board.zones[y]);
                let over = y != z && (other.priority > me.priority || (other.priority == me.priority && other.area < me.area));
                if y != z && (!over || other.net == me.net) {
                    continue;
                }
                let reach = self.zones[z].1 + if y == z { 0.0 } else { board.pair_clearance(me.net, other.net).max(me.gap) };
                let over_edge = reach + self.step;
                for poly in &other.polys {
                    for i in 0..poly.len() {
                        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                        let (lo, hi) = between(a, b);
                        for c in self.within(Pt::new(lo.x - reach, lo.y - reach), Pt::new(hi.x + reach, hi.y + reach)) {
                            // Where a zone of its own net goes on past its edge the copper does too.
                            if own[c] as usize == z + 1 && !shut[c] && dist_pt_seg(self.at(c), a, b) < reach - self.step / 2.0 && !(y == z && zones.iter().any(|&o| o != z && board.zones[o].net == me.net && [(0.0, 0.0), (over_edge, 0.0), (-over_edge, 0.0), (0.0, over_edge), (0.0, -over_edge)].iter().any(|&(dx, dy)| board.zones[o].polys.iter().any(|q| point_in_poly(self.at(c) + Pt::new(dx, dy), q))))) {
                                shut[c] = true;
                            }
                        }
                    }
                }
            }
        }
        shut
    }

    fn pieces(&self, own: &[u16], shut: &[bool]) -> Vec<u32> {
        let mut part = vec![0u32; own.len()];
        let mut stack: Vec<usize> = Vec::new();
        let mut n = 0;
        let net = |c: usize| self.zones[own[c] as usize - 1].0;
        for s in 0..own.len() {
            if own[s] == 0 || shut[s] || part[s] != 0 {
                continue;
            }
            n += 1;
            part[s] = n;
            stack.push(s);
            while let Some(c) = stack.pop() {
                let (x, y) = (c % self.nx, c / self.nx);
                for d in [(x > 0).then(|| c - 1), (x + 1 < self.nx).then(|| c + 1), (y > 0).then(|| c - self.nx), (y + 1 < self.ny).then(|| c + self.nx)].into_iter().flatten() {
                    if own[d] != 0 && !shut[d] && part[d] == 0 && net(d) == net(c) {
                        part[d] = n;
                        stack.push(d);
                    }
                }
            }
        }
        part
    }

    /// The pieces of copper of `net` on layer `l` that reach `shape`.
    pub(crate) fn parts(&self, l: usize, net: usize, shape: &RBox) -> Vec<u32> {
        let Some(la) = self.layers.iter().find(|x| x.layer == l) else { return Vec::new() };
        let bb = shape.aabb().grow(self.zones.iter().filter(|z| z.0 == net).map(|z| z.1).fold(0.0, f64::max) + self.step);
        let mut out: Vec<u32> = Vec::new();
        for c in self.within(bb.lo, bb.hi) {
            let p = la.part[c];
            if p != 0 && !out.contains(&p) {
                let (n, half) = self.zones[la.owner[c] as usize - 1];
                if n == net && shape.sdf(self.at(c)) <= half + self.step {
                    out.push(p);
                }
            }
        }
        out
    }
}

/// A plane torn: its net, the layer, and the vias that did it.
#[derive(Clone, Debug)]
pub struct Tear {
    pub net: usize,
    pub layer: usize,
    pub by: Vec<Via>,
    /// Pieces of the net more than its outlines tell, and than before.
    pub loose: usize,
}

/// The nets a pour would leave with more pieces than the outlines of their planes tell, and by
/// how many.
fn loose_by(b: &Board, pour: &Pour) -> HashMap<usize, usize> {
    let told = drc::open_by_outline(b);
    drc::open_by_pour(b, pour).into_iter().map(|(n, o)| (n, o.saturating_sub(told.get(&n).copied().unwrap_or(0)))).filter(|x| x.1 > 0).collect()
}

/// The nets whose planes lie in pieces with pins on them that nothing joins, and how many links
/// that leaves open beyond those the check counts before a pour.
pub fn loose(b: &Board) -> HashMap<usize, usize> {
    match b.plane_layer_mask() {
        0 => HashMap::new(),
        mask => loose_by(b, &Pour::of(b, mask)),
    }
}

/// The planes of `after` that the vias it has and `before` has not would tear: a net that a pour
/// would leave with more pieces than its outlines tell, by more than on `before`. Empty also when
/// nothing new stands in a plane.
pub fn tears(before: &Board, after: &Board) -> Vec<Tear> {
    let had: HashSet<_> = before.vias.iter().map(|v| v.key()).collect();
    let new: Vec<&Via> = after.vias.iter().filter(|v| !had.contains(&v.key())).collect();
    let mask = before.plane_layer_mask();
    let nl = after.layers.len();
    if mask == 0 || !new.iter().any(|v| v.layer_mask(nl) & mask != 0) {
        return Vec::new();
    }
    let (was, now) = (Pour::of(before, mask), Pour::of(after, mask));
    let (h0, h1) = (loose_by(before, &was), loose_by(after, &now));
    let mut out = Vec::new();
    let mut torn: Vec<usize> = h1.iter().filter(|(n, &o)| o > h0.get(n).copied().unwrap_or(0)).map(|(&n, _)| n).collect();
    torn.sort();
    for net in torn {
        for l in (0..nl).filter(|l| mask & after.zone_layers(net) & (1 << l) != 0) {
            // How many pins stand in each piece: what the largest lacks is what came loose.
            let mut pins: HashMap<u32, usize> = HashMap::new();
            let pads = after.abs_pads();
            let stands = after.vias.iter().filter(|v| v.net == net && v.layer_mask(nl) & (1 << l) != 0).map(|v| RBox::circle(v.pos, v.dia / 2.0)).chain(pads.iter().filter(|p| p.net == net && p.kind == PadKind::Thru).map(|p| p.shape));
            for s in stands {
                for p in now.parts(l, net, &s) {
                    *pins.entry(p).or_default() += 1;
                }
            }
            let Some(main) = pins.iter().max_by_key(|(&p, &n)| (n, std::cmp::Reverse(p))).map(|(&p, _)| p) else { continue };
            let by: Vec<Via> = new
                .iter()
                .filter(|v| v.layer_mask(nl) & (1 << l) != 0)
                .filter(|v| {
                    if v.net == net {
                        // A way down onto a piece that hangs on nothing.
                        let on = now.parts(l, net, &RBox::circle(v.pos, v.dia / 2.0));
                        return !on.contains(&main);
                    }
                    let reach = after.zones.iter().filter(|z| z.net == net).map(|z| z.gap + z.min_width / 2.0).fold(0.0, f64::max).max(after.pair_clearance(v.net, net) + after.zones.iter().filter(|z| z.net == net).map(|z| z.min_width / 2.0).fold(0.0, f64::max));
                    let round = RBox::circle(v.pos, v.dia / 2.0 + reach + (BESIDE - 1.0) * now.step);
                    let beside = now.parts(l, net, &round);
                    beside.iter().filter(|p| pins.contains_key(p)).count() > 1 && was.parts(l, net, &round).len() < beside.len()
                })
                .map(|v| (*v).clone())
                .collect();
            if !by.is_empty() {
                out.push(Tear { net, layer: l, by, loose: h1[&net] - h0.get(&net).copied().unwrap_or(0) });
            }
        }
    }
    out
}

/// The place of a via closed to vias: a via's copper keeps out of the square, so no via stands
/// within its radius of it either.
pub fn shut_to_vias(v: &Via, nl: usize) -> Keepout {
    const HALF: f64 = 0.1;
    let p = v.pos;
    Keepout {
        poly: vec![Pt::new(p.x - HALF, p.y - HALF), Pt::new(p.x + HALF, p.y - HALF), Pt::new(p.x + HALF, p.y + HALF), Pt::new(p.x - HALF, p.y + HALF)],
        layers: v.layer_mask(nl),
        no_tracks: false,
        no_vias: true,
        no_pour: false,
        no_parts: false,
    }
}
