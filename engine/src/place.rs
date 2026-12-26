// SPDX-License-Identifier: Apache-2.0
//! Automatic placement by simulated annealing.
//!
//! Parts move, swap and turn at random. A change that shortens the wiring or reduces overlap is
//! kept; a change for the worse is kept with a probability that falls as the "temperature" drops,
//! so the layout first finds its overall shape and then settles into detail. Locked parts stay
//! where they are and pull the parts connected to them. Wiring is measured as the minimum spanning
//! tree of each net's pads, the same quantity the router later has to realise.

use crate::board::*;
use crate::geom::*;
use crate::rng::Rng;
use crate::clock::Instant;

#[derive(Clone, Debug)]
pub struct PlaceParams {
    pub seed: u64,
    /// Work per part; 1.0 is the default, more gives better results more slowly.
    pub effort: f64,
    /// Free space kept between courtyards, mm.
    pub spacing: f64,
    /// Extra space per side for parts with many pins (mm per square root of the pin count):
    /// room for the tracks that have to get out.
    pub pin_space: f64,
    /// Placement grid, mm.
    pub grid: f64,
    /// Start from the placement the board has and run only the end of the cooling: 0 places from
    /// scratch, 0.7 keeps the placement and gives it the last 30 % of the schedule, in which
    /// parts move a little and swap with their neighbours. A variation of a placement.
    pub refine: f64,
    /// Allow turning parts in 90 degree steps.
    pub rotate: bool,
    /// Choose the board size: lay out a rectangle and shrink it around the result.
    pub fit: bool,
    /// Board size given by the user (width, height in mm): used as it is, not shrunk. A side of
    /// zero is chosen, as without a size, and drawn tight round the result.
    pub size: Option<(f64, f64)>,
    /// Corner radius of an outline drawn, mm (0 = sharp). None: as the board had it, or
    /// [`crate::outline::CORNER`].
    pub corner: Option<f64>,
    /// Share of the board area covered by parts when the size is chosen.
    pub utilization: f64,
    /// Width to height ratio of a chosen board.
    pub aspect: f64,
    /// Distance from parts to the board edge, mm.
    pub edge_margin: f64,
    /// Nets that pull only weakly: power and ground that go to a plane.
    pub weak_nets: Vec<usize>,
    /// How strongly the parts of one schematic sheet hold together (0 = not at all).
    pub group_weight: f64,
    /// How strongly a part that serves a chip is pulled to the pin it serves (a bypass capacitor
    /// to its supply pin, a crystal to its chip, a load capacitor to its crystal), as a net of
    /// those two pads alone (0 = only by their nets).
    pub tie_weight: f64,
    /// Cost in mm of wiring for a part that lies across the board's main direction:
    /// above zero the parts line up the same way round.
    pub orient_weight: f64,
    /// How much two small parts next to each other gain from standing in one line, in mm of
    /// wiring: resistors and capacitors form rows instead of lying about.
    pub align_weight: f64,
    /// What a millimetre missing from a wished distance between two parts costs, in mm of wiring.
    /// Parts whose component classes wish to stand apart do, where the board has the room.
    pub shy: f64,
    /// The routing grid the parts are snapped to at the end, so that the middles of their pads
    /// stand on its points (0 = not snapped).
    pub snap: f64,
}

pub const STYLES: [&str; 5] = ["balanced", "compact", "roomy", "grouped", "grid"];

impl PlaceParams {
    /// Placement styles: ready-made parameter sets to start from.
    pub fn style(name: &str) -> Option<PlaceParams> {
        let d = PlaceParams::default();
        Some(match name {
            "balanced" => d,
            // Small board, parts close together: harder to route.
            "compact" => PlaceParams { utilization: 0.42, spacing: 0.3, pin_space: 0.08, group_weight: 0.3, align_weight: 1.5, ..d },
            // Room for tracks, test points and rework.
            "roomy" => PlaceParams { utilization: 0.2, spacing: 1.0, pin_space: 0.18, ..d },
            // Functional blocks first: each schematic sheet becomes an island.
            "grouped" => PlaceParams { group_weight: 3.0, ..d },
            // Rows and columns on a coarse grid, parts the same way round: the look of a
            // classic instrument board.
            "grid" => PlaceParams { grid: 1.0, orient_weight: 4.0, align_weight: 5.0, spacing: 0.8, utilization: 0.25, ..d },
            _ => return None,
        })
    }
}

impl Default for PlaceParams {
    fn default() -> PlaceParams {
        PlaceParams {
            seed: 1,
            effort: 1.0,
            refine: 0.0,
            spacing: 0.5,
            pin_space: 0.12,
            grid: 0.5,
            snap: 0.1,
            rotate: true,
            fit: false,
            size: None,
            corner: None,
            utilization: 0.3,
            aspect: 1.4,
            edge_margin: 1.5,
            weak_nets: Vec::new(),
            group_weight: 0.5,
            tie_weight: 3.0,
            orient_weight: 0.0,
            align_weight: 2.5,
            shy: 1.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PlaceStat {
    pub step: usize,
    pub steps: usize,
    pub temperature: f64,
    /// Weighted wiring length, mm.
    pub wire: f64,
    /// Courtyard overlap and overhang, mm².
    pub overlap: f64,
    pub accepted: f64,
    /// Area the parts are being placed in.
    pub region: Aabb,
}

#[derive(Clone, Debug)]
pub struct PlaceReport {
    pub movable: usize,
    pub fixed: usize,
    pub wire_before: f64,
    pub wire_after: f64,
    pub overlap: f64,
    pub region: Aabb,
    /// The outline when it was drawn here: a size was chosen or given, or the board had none.
    pub outline: Option<crate::outline::Outline>,
    pub moves: u64,
    pub ms: u128,
    /// Small two-pad parts, and how many of them stand in line with a neighbour.
    pub small: usize,
    pub in_line: usize,
    /// Snapping to the routing grid: parts moved, and of the small pads how many stand on a grid
    /// point now, how many did before, out of how many.
    pub snapped: Snapped,
    /// Pairs of parts that wish to stand apart, and how many of them stand nearer than wished.
    pub wished: usize,
    pub close: usize,
    /// Parts held in a rule area named for them (its name has the part's reference as a word of
    /// its own, as saareke-U2 has U2), and those of them left standing outside it: (part, area).
    pub homed: usize,
    pub astray: Vec<(String, String)>,
}

/// The rule area named for a part, if any: an area whose name has the part's reference as a word
/// of its own (saareke-U2, U2_island, "keep U2"), and that its classes do not keep it out of.
pub fn home_of(board: &Board, part: usize) -> Option<usize> {
    let p = &board.parts[part];
    if p.refdes.is_empty() {
        return None;
    }
    board.areas.iter().position(|(name, poly)| {
        poly.len() >= 3
            && name.split(|c: char| !c.is_alphanumeric()).any(|w| w == p.refdes)
            && !board.part_out_of.iter().any(|w| p.classes.contains(&w.0) && w.1 == *name)
    })
}

/// The room round a hole on the other side of the board, mm.
pub(crate) const HOLE_ROOM: f64 = 0.25;

/// What a millimetre between a part and the edge its class wishes for costs, in mm of wiring.
const EDGE_PULL: f64 = 50.0;

struct Item {
    movable: bool,
    pos: Pt,
    rot: f64,
    /// The side the body stands on: 1 front, 2 back (3 a single pad with a hole, on both).
    side: u8,
    /// The holes, which are on the other side too, in the part's own frame and on the board: a pin
    /// with its solder keeps the bodies there off, any other hole their pads ([`Part::holes`]).
    holes: Vec<(Aabb, bool)>,
    hole_abs: Vec<(Aabb, bool)>,
    /// Its pads, as the holes: only kept on a board with parts on both sides.
    pads: Vec<Aabb>,
    pad_abs: Vec<Aabb>,
    body: Aabb,
    halo: f64,
    bb: Aabb,
    area: f64,
    pins: Vec<(Pt, usize)>,
    pin_abs: Vec<Pt>,
    nets: Vec<usize>,
    /// Small two-pad part: lines up with its like.
    small: bool,
    /// Areas this part keeps out of, as boxes, and the edge it wishes to stand at.
    shut: Vec<Aabb>,
    /// The rule area named for the part, as a box: it is held inside.
    home: Option<Aabb>,
    edge: Option<u8>,
    /// The part has a front that was turned to its edge: it is moved but not turned any more.
    faces: bool,
    /// Middle of the part, in its own frame and on the board. Parts are put on the grid, turned
    /// and lined up by their middle, not by the footprint's origin.
    mid_local: Pt,
    mid: Pt,
}

/// Small parts further apart than this do not care about each other's line, mm.
pub const ALIGN_REACH: f64 = 7.0;
/// Within this offset two parts pull into line, mm.
const ALIGN_CATCH: f64 = 1.5;

/// A two-pad part with a small body: resistors, capacitors, ferrites, LEDs, small diodes.
pub fn is_small(part: &Part) -> bool {
    part.pads.len() == 2 && part.body.area() <= 16.0
}

impl Item {
    /// Put the middle of the part at `mid`.
    fn set_mid(&mut self, mid: Pt) {
        self.pos = mid - rot(self.mid_local, self.rot);
    }

    fn update(&mut self) {
        let mut b = Aabb::empty();
        for c in [self.body.lo, self.body.hi, Pt::new(self.body.lo.x, self.body.hi.y), Pt::new(self.body.hi.x, self.body.lo.y)] {
            b.add(self.pos + rot(c, self.rot));
        }
        self.bb = b.grow(self.halo);
        self.mid = self.pos + rot(self.mid_local, self.rot);
        for (k, (p, _)) in self.pins.iter().enumerate() {
            self.pin_abs[k] = self.pos + rot(*p, self.rot);
        }
        for k in 0..self.holes.len() {
            self.hole_abs[k].0 = self.on_board(self.holes[k].0);
        }
        for k in 0..self.pads.len() {
            self.pad_abs[k] = self.on_board(self.pads[k]);
        }
    }

    fn on_board(&self, b: Aabb) -> Aabb {
        let mut out = Aabb::empty();
        for c in [b.lo, b.hi, Pt::new(b.lo.x, b.hi.y), Pt::new(b.hi.x, b.lo.y)] {
            out.add(self.pos + rot(c, self.rot));
        }
        out
    }

    /// How much two parts are in each other's way, mm²: their bodies on one side, and on opposite
    /// sides the holes of either with what stands over them.
    fn over(&self, o: &Item) -> f64 {
        if self.side & o.side != 0 {
            return self.bb.overlap(&o.bb);
        }
        if self.side == 0 || o.side == 0 || (self.holes.is_empty() && o.holes.is_empty()) || self.bb.overlap(&o.bb) <= 0.0 {
            return 0.0;
        }
        let through = |a: &Item, b: &Item| {
            let body = b.bb.grow(-b.halo);
            a.hole_abs.iter().map(|(h, pin)| if *pin { h.overlap(&body) } else { b.pad_abs.iter().map(|p| h.overlap(p)).sum::<f64>() }).sum::<f64>()
        };
        through(self, o) + through(o, self)
    }
}

struct NetP {
    pins: Vec<(usize, usize)>,
    w: f64,
    len: f64,
}

/// Where a part may lie on a board that is not a plain rectangle: inside the outline and
/// away from every edge, cut-outs included.
pub(crate) struct Mask {
    x0: f64,
    y0: f64,
    step: f64,
    nx: usize,
    ny: usize,
    blocked: Vec<bool>,
}

impl Mask {
    pub(crate) fn build(edges: &[(Pt, Pt)], bb: Aabb, margin: f64) -> Mask {
        let step = 0.25;
        let (x0, y0) = (bb.lo.x - 2.0, bb.lo.y - 2.0);
        let nx = ((bb.w() + 4.0) / step).ceil() as usize + 1;
        let ny = ((bb.h() + 4.0) / step).ceil() as usize + 1;
        let mut near = vec![false; nx * ny];
        let mut wall = vec![false; nx * ny];
        let idx = |v: f64, o: f64, n: usize| (((v - o) / step).max(0.0) as usize).min(n - 1);
        for &(a, b) in edges {
            let r = margin.max(step * 1.5);
            let (ix0, ix1) = (idx(a.x.min(b.x) - r, x0, nx), idx(a.x.max(b.x) + r + step, x0, nx));
            let (iy0, iy1) = (idx(a.y.min(b.y) - r, y0, ny), idx(a.y.max(b.y) + r + step, y0, ny));
            for iy in iy0..=iy1 {
                for ix in ix0..=ix1 {
                    let d = dist_pt_seg(Pt::new(x0 + ix as f64 * step, y0 + iy as f64 * step), a, b);
                    if d < margin {
                        near[iy * nx + ix] = true;
                    }
                    if d < step * 1.5 {
                        wall[iy * nx + ix] = true;
                    }
                }
            }
        }
        // Everything reached from a corner without crossing the outline is outside.
        let open = near.clone();
        let mut blocked = near;
        let mut seen = vec![false; nx * ny];
        let mut stack = vec![0usize];
        seen[0] = true;
        while let Some(c) = stack.pop() {
            blocked[c] = true;
            let (ix, iy) = (c % nx, c / nx);
            let mut go = |n: usize| {
                if !seen[n] && !wall[n] {
                    seen[n] = true;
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
        // What was not reached lies inside: the board, and cut-outs in it, which are no room for
        // parts either. An outline with a gap lets the flood in and leaves nothing inside: then
        // only the lines themselves are kept clear of.
        let mut pieces: Vec<Vec<usize>> = Vec::new();
        for c0 in 0..nx * ny {
            if seen[c0] || wall[c0] {
                continue;
            }
            seen[c0] = true;
            let (mut piece, mut k) = (vec![c0], 0);
            while k < piece.len() {
                let c = piece[k];
                k += 1;
                let (ix, iy) = (c % nx, c / nx);
                for (ok, n) in [(ix > 0, c.wrapping_sub(1)), (ix + 1 < nx, c + 1), (iy > 0, c.wrapping_sub(nx)), (iy + 1 < ny, c + nx)] {
                    if ok && !seen[n] && !wall[n] {
                        seen[n] = true;
                        piece.push(n);
                    }
                }
            }
            pieces.push(piece);
        }
        pieces.sort_by_key(|p| std::cmp::Reverse(p.len()));
        if (pieces.first().map_or(0, Vec::len) as f64) * step * step < 0.1 * bb.area() {
            return Mask { x0, y0, step, nx, ny, blocked: open };
        }
        for piece in pieces.iter().skip(1) {
            // Inside an even number of lines: in a cut-out.
            let c = piece[piece.len() / 2];
            let q = Pt::new(x0 + (c % nx) as f64 * step + 1.3e-5, y0 + (c / nx) as f64 * step + 1.7e-5);
            let over = edges.iter().filter(|(a, b)| (a.y > q.y) != (b.y > q.y) && q.x < a.x + (q.y - a.y) / (b.y - a.y) * (b.x - a.x)).count();
            if over % 2 == 0 {
                for c in piece {
                    blocked[*c] = true;
                }
            }
        }
        Mask { x0, y0, step, nx, ny, blocked }
    }

    pub(crate) fn blocked(&self, p: Pt) -> bool {
        let ix = ((p.x - self.x0) / self.step).round();
        let iy = ((p.y - self.y0) / self.step).round();
        if ix < 0.0 || iy < 0.0 || ix as usize >= self.nx || iy as usize >= self.ny {
            return true;
        }
        self.blocked[iy as usize * self.nx + ix as usize]
    }

    /// Share of the box that lies where parts may not be, from nine sample points.
    fn share(&self, b: &Aabb) -> f64 {
        let c = b.center();
        let mut n = 0;
        for x in [b.lo.x, c.x, b.hi.x] {
            for y in [b.lo.y, c.y, b.hi.y] {
                n += self.blocked(Pt::new(x, y)) as usize;
            }
        }
        n as f64 / 9.0
    }
}

struct State {
    items: Vec<Item>,
    nets: Vec<NetP>,
    region: Aabb,
    inner: Aabb,
    mask: Option<Mask>,
    scratch: Vec<Pt>,
    /// Per part, the parts it should stand apart from and the distance wished, mm.
    foes: Vec<Vec<(usize, f64)>>,
    /// Areas of the board where no part may stand (rule areas that forbid footprints), as boxes.
    /// Areas closed to parts, and the sides they are closed on (1 front, 2 back, 3 both).
    keep_off: Vec<(Aabb, u8)>,
}

impl State {
    fn net_len(&mut self, n: usize) -> f64 {
        self.scratch.clear();
        for &(i, k) in &self.nets[n].pins {
            self.scratch.push(self.items[i].pin_abs[k]);
        }
        if self.scratch.len() > 48 {
            let mut b = Aabb::empty();
            for p in &self.scratch {
                b.add(*p);
            }
            return b.w() + b.h();
        }
        mst_length(&self.scratch, true)
    }

    /// Overlap of one part with the others plus what hangs over the placement area, mm².
    /// A part's overlap split in two: what it may push away (movable parts smaller than it) and
    /// what it may not (the rest, and the board's edge and closed areas), mm².
    fn split_penalty(&self, i: usize) -> (f64, f64) {
        let a = &self.items[i];
        let (mut hard, mut soft) = (0.0, 0.0);
        for (j, b) in self.items.iter().enumerate() {
            if j != i {
                let o = a.over(b);
                if o > 0.0 && b.movable && b.area < a.area {
                    soft += o;
                } else {
                    hard += o;
                }
            }
        }
        (hard + self.overhang(a), soft)
    }

    fn penalty(&self, i: usize) -> f64 {
        let a = &self.items[i];
        let mut p = 0.0;
        for (j, b) in self.items.iter().enumerate() {
            if j != i {
                p += a.over(b);
            }
        }
        p + self.overhang(a)
    }

    /// Area of a part that hangs over the placement area or sits on the board edge, mm².
    fn overhang(&self, a: &Item) -> f64 {
        let body = a.bb.grow(-a.halo);
        let mut p = (body.area() - body.overlap(&self.inner)).max(0.0);
        // A part that may be moved keeps out of the areas closed to parts; what is locked there stays.
        if a.movable {
            p += self.keep_off.iter().filter(|k| k.1 & a.side != 0).map(|k| &k.0).chain(a.shut.iter()).map(|k| body.overlap(k)).sum::<f64>();
            // Copper locked on the inner layers and on the other side keeps off the holes alone.
            if !a.holes.is_empty() {
                p += self.keep_off.iter().filter(|k| k.1 & a.side == 0 && k.0.overlap(&body) > 0.0).map(|k| a.hole_abs.iter().map(|h| h.0.overlap(&k.0)).sum::<f64>()).sum::<f64>();
            }
            if let Some(h) = &a.home {
                p += (body.area() - body.overlap(h)).max(0.0);
            }
        }
        if let Some(m) = &self.mask {
            p += m.share(&body) * body.area().max(1.0);
        }
        p
    }

    /// How much is missing between two parts from the distance wished, courtyard to courtyard, mm.
    fn short(a: &Item, b: &Item, by: f64) -> f64 {
        (by - a.bb.grow(-a.halo).gap(&b.bb.grow(-b.halo))).max(0.0)
    }

    /// What one part is short of all the distances wished of it, mm.
    fn crowd(&self, i: usize) -> f64 {
        self.foes[i].iter().map(|&(j, by)| State::short(&self.items[i], &self.items[j], by)).sum::<f64>() + self.off_edge(i)
    }

    /// How far a part stands from the edge its class wishes for, weighed so that the wish
    /// holds against the pull of a connector's many wires, mm.
    fn off_edge(&self, i: usize) -> f64 {
        let a = &self.items[i];
        let b = a.bb.grow(-a.halo);
        let d = match a.edge {
            Some(0) => b.lo.y - self.inner.lo.y,
            Some(1) => self.inner.hi.y - b.hi.y,
            Some(2) => b.lo.x - self.inner.lo.x,
            Some(3) => self.inner.hi.x - b.hi.x,
            _ => 0.0,
        };
        EDGE_PULL * d.max(0.0)
    }

    /// What two small parts gain from standing in one line: 1 when they share a row or a column
    /// exactly, falling to 0 as they drift apart; less when they lie crosswise to each other,
    /// and less the further apart they are.
    fn in_line(a: &Item, b: &Item) -> f64 {
        let (dx, dy) = ((a.mid.x - b.mid.x).abs(), (a.mid.y - b.mid.y).abs());
        let far = dx.max(dy);
        let off = dx.min(dy);
        if far >= ALIGN_REACH || off >= ALIGN_CATCH || far < 1e-9 {
            return 0.0;
        }
        let same_way = (a.rot - b.rot).rem_euclid(180.0) == 0.0;
        (1.0 - off / ALIGN_CATCH) * (1.0 - far / ALIGN_REACH) * if same_way { 1.0 } else { 0.35 }
    }

    /// Line-up gain of one small part with all the others.
    fn align(&self, i: usize) -> f64 {
        let a = &self.items[i];
        if !a.small {
            return 0.0;
        }
        self.items.iter().enumerate().filter(|(j, b)| *j != i && b.small && a.side & b.side != 0).map(|(_, b)| State::in_line(a, b)).sum()
    }

    /// Small parts, and how many of them share a row or column exactly with a near neighbour.
    fn lined_up(&self) -> (usize, usize) {
        let small: Vec<&Item> = self.items.iter().filter(|i| i.small).collect();
        let lined = small
            .iter()
            .filter(|a| {
                small.iter().any(|b| {
                    let (dx, dy) = ((a.mid.x - b.mid.x).abs(), (a.mid.y - b.mid.y).abs());
                    dx.max(dy) > 1e-9 && dx.max(dy) < ALIGN_REACH && dx.min(dy) < 1e-4 && a.side & b.side != 0
                })
            })
            .count();
        (small.len(), lined)
    }

    fn total_penalty(&self) -> f64 {
        let mut p = 0.0;
        for i in 0..self.items.len() {
            let a = &self.items[i];
            for b in &self.items[i + 1..] {
                if a.movable || b.movable {
                    p += a.over(b);
                }
            }
            if a.movable {
                p += self.overhang(a);
            }
        }
        p
    }

    fn wire(&self) -> f64 {
        self.nets.iter().map(|n| n.w * n.len).sum()
    }

    fn snap(&self, v: f64, grid: f64) -> f64 {
        (v / grid).round() * grid
    }
}

/// A board whose fuller side has this share of its room under courtyards is tight. Measured on
/// 1163 routed boards made by hand (the learning split of the corpus, 15.12.2026): half of them
/// are under 47 %, three in four under 61 %, nine in ten under 77 %; 5.6 % are over 90 %, with
/// courtyards on one another or a module larger than its board.
pub const FILL_TIGHT: f64 = 0.75;
/// And at this share, a tenth free, the parts do not fit with room for tracks between them: the
/// user is told before anything is placed, to enlarge the board or choose smaller packages.
pub const FILL_FULL: f64 = 0.9;
/// The share a larger board is proposed for: where the boards made by hand are in the middle.
pub const FILL_EASY: f64 = 0.5;

/// How full a board is: the courtyards of its parts against the room inside its outline, side by
/// side. A part with pins through the board takes its courtyard on its own side and the room of
/// those pins on the other. What hangs over the edge of the board (a plug's front, an antenna's
/// free end) takes no room on it.
#[derive(Clone, Debug)]
pub struct Fill {
    /// The room inside the outline, cut-outs taken off, mm², and the outline's box (w, h).
    pub room: f64,
    pub size: (f64, f64),
    /// The courtyards on the front and on the back, mm².
    pub front: f64,
    pub back: f64,
    /// The largest courtyards on the fuller side: reference, footprint, mm².
    pub largest: Vec<(String, String, f64)>,
}

impl Fill {
    /// The share of the room the fuller side's courtyards take.
    pub fn share(&self) -> f64 {
        self.front.max(self.back) / self.room.max(1e-9)
    }

    /// 0 roomy, 1 tight, 2 full.
    pub fn level(&self) -> usize {
        (self.share() >= FILL_TIGHT) as usize + (self.share() >= FILL_FULL) as usize
    }

    /// The outline's box grown alike on both sides until the fuller side is at `share`.
    pub fn size_for(&self, share: f64) -> (f64, f64) {
        let k = (self.share() / share).sqrt().max(1.0);
        let up = |v: f64| (v * k).ceil();
        (up(self.size.0), up(self.size.1))
    }

    /// What to tell the user: the figures in one line, and on a tight board what can be done.
    pub fn lines(&self) -> Vec<String> {
        let pct = |a: f64| 100.0 * a / self.room.max(1e-9);
        let mut l = vec![format!(
            "fill       the parts' courtyards take {:.0} % of the board's room on the front, {:.0} % on the back ({:.1} cm2 inside the outline; {:.0} % of the fuller side is free)",
            pct(self.front),
            pct(self.back),
            self.room / 100.0,
            100.0 * (1.0 - self.share()).max(0.0)
        )];
        if self.level() == 0 {
            return l;
        }
        let (w, h) = self.size_for(FILL_EASY);
        let big: Vec<String> = self.largest.iter().map(|(r, f, a)| format!("{r} {f} {a:.0} mm2")).collect();
        let (full, other) = (self.front.max(self.back), self.front.min(self.back));
        l.push(format!(
            "  {}  {}; a board of {w:.0} x {h:.0} mm would leave them room ({:.0} % taken), or smaller packages for the largest ({}){}",
            if self.level() == 2 { "FULL   " } else { "tight  " },
            if self.level() == 2 {
                "the parts do not fit with room for tracks between them: enlarge the board or choose smaller packages before placing".to_string()
            } else {
                format!("fuller than nine in ten boards made by hand (half of them are under {:.0} %): tracks and vias will have little room", 100.0 * FILL_EASY)
            },
            100.0 * FILL_EASY,
            big.join(", "),
            if other >= 0.5 * full {
                ""
            } else if self.back > self.front {
                ", or parts moved to the front, the emptier side (place --sides front)"
            } else {
                ", or parts moved to the back, the emptier side (by hand in KiCad: pcbcraft does not move parts to the back)"
            }
        ));
        l
    }

    pub fn to_json(&self) -> crate::json::Json {
        let r = |v: f64| crate::json::Json::from((v * 1000.0).round() / 1000.0);
        crate::json::Json::obj(vec![
            ("share", r(self.share())),
            ("front", r(self.front / self.room.max(1e-9))),
            ("back", r(self.back / self.room.max(1e-9))),
            ("room_cm2", r(self.room / 100.0)),
            ("level", ["roomy", "tight", "full"][self.level()].into()),
        ])
    }
}

/// How full the board is, or None on a board without an outline (its size is still to be chosen)
/// or without parts.
pub fn fill(board: &Board) -> Option<Fill> {
    if board.edges.is_empty() {
        return None;
    }
    let bb = board.bbox();
    // The room: the largest closed line of the outline, the others (cut-outs) taken off; the
    // outline's box where it does not close.
    let ring_area = |r: &Vec<Pt>| ((0..r.len()).map(|i| r[i].cross(r[(i + 1) % r.len()])).sum::<f64>() / 2.0).abs();
    let (rings, loose) = crate::enclosure::loops(&board.edges);
    let mut areas: Vec<f64> = rings.iter().map(ring_area).collect();
    areas.sort_by(|a, b| b.total_cmp(a));
    let room = match areas.first() {
        // A line as large again is the outline drawn twice, no cut-out.
        Some(a) if loose == 0 && *a > 0.25 * bb.area() => (a - areas[1..].iter().filter(|c| **c < 0.5 * a).sum::<f64>()).max(0.25 * a),
        _ => bb.area(),
    };
    if room <= 0.0 {
        return None;
    }
    let (mut front, mut back) = (0.0, 0.0);
    let mut parts: Vec<(&Part, f64, bool, bool)> = Vec::new();
    for part in &board.parts {
        // A part's own middle open to others (the walls of a shield) is not taken; a locked part
        // the size of the board (a frame, a panel's drawing) is no part to find room for.
        let whole = part.body.area();
        if whole <= 0.0 || (part.locked && whole > 0.4 * room) {
            continue;
        }
        // On the board: the share of its courtyard inside the outline's box. Beside it, not placed
        // yet: all of it.
        let on = part.abs_body().overlap(&bb);
        let inside = if on > 0.0 { on / whole } else { 1.0 };
        let a = (whole - part.hollow.map_or(0.0, |h| h.area())).max(0.0) * inside;
        // The other side: the pads with holes, each with a quarter of a millimetre round it.
        let holes: f64 = part.pads.iter().filter(|d| d.kind != PadKind::Smd).map(|d| (2.0 * d.hx + 0.5) * (2.0 * d.hy + 0.5)).sum();
        let other = (holes * inside).min(a);
        let (f, b) = if part.back { (other, a) } else { (a, other) };
        front += f;
        back += b;
        parts.push((part, a, !part.back, part.back));
    }
    if parts.is_empty() {
        return None;
    }
    let fuller_front = front >= back;
    parts.retain(|p| if fuller_front { p.2 } else { p.3 });
    if parts.is_empty() {
        return None;
    }
    parts.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.refdes.cmp(&b.0.refdes)));
    let name = |f: &str| f.rsplit(':').next().unwrap_or(f).to_string();
    let largest = parts.iter().take(3).map(|(p, a, ..)| (p.refdes.clone(), name(&p.footprint), *a)).collect();
    Some(Fill { room, size: (bb.w(), bb.h()), front, back, largest })
}

/// Board size the placer would choose for these parts and parameters: (width, height) in mm.
/// The finished board comes out a little smaller, drawn tight around the placed parts.
pub fn propose_size(board: &Board, p: &PlaceParams) -> (f64, f64) {
    let mut total = 0.0;
    let mut widest: f64 = 0.0;
    for part in &board.parts {
        let b = part.abs_body().grow(p.spacing / 2.0 + p.pin_space * (part.pads.len() as f64).sqrt());
        total += b.area();
        widest = widest.max(b.w().max(b.h()));
    }
    let area = total / p.utilization.clamp(0.05, 0.9);
    let span = widest + 2.0 * p.edge_margin;
    let up = |v: f64| (v / p.grid).ceil() * p.grid;
    // A side the user gave is kept, the other made to hold the parts.
    match p.size {
        Some((sw, sh)) if sw > 0.0 && sh > 0.0 => return (sw, sh),
        Some((sw, _)) if sw > 0.0 => return (sw, up((area / sw).max(span))),
        Some((_, sh)) if sh > 0.0 => return (up((area / sh).max(span)), sh),
        _ => {}
    }
    let w = (area * p.aspect).sqrt().max(span);
    let h = (area / w).max(span / p.aspect.max(1.0));
    (up(w), up(h))
}

/// Locked copper as areas closed to parts: on the outer layers to parts on that side, on the
/// inner layers to parts with pins through the board. A track in pieces of a millimetre or so,
/// so that a slanting one does not close the square around it.
/// The side bit of the inner layers: a part with pins through the board stands on them too.
pub(crate) const INNER: u8 = 4;

pub(crate) fn locked_copper(board: &Board) -> Vec<(Aabb, u8)> {
    let nl = board.layers.len();
    let room = board.rules.clearance;
    let side = |l: usize| if l == 0 { 1 } else if l + 1 == nl { 2 } else { INNER };
    let mut out = Vec::new();
    for t in board.tracks.iter().filter(|t| t.locked) {
        let n = (t.a.dist(t.b) / 1.0).ceil().max(1.0) as usize;
        for k in 0..n {
            let (a, b) = (t.a + (t.b - t.a) * (k as f64 / n as f64), t.a + (t.b - t.a) * ((k + 1) as f64 / n as f64));
            let mut bb = Aabb::empty();
            bb.add(a);
            bb.add(b);
            out.push((bb.grow(t.width / 2.0 + room), side(t.layer)));
        }
    }
    for v in board.vias.iter().filter(|v| v.locked) {
        let m = v.layer_mask(nl);
        let s = (m & 1 != 0) as u8 | (((m >> (nl - 1)) & 1 != 0) as u8) << 1 | if m & !(1 | 1 << (nl - 1)) != 0 { INNER } else { 0 };
        let mut bb = Aabb::empty();
        bb.add(v.pos);
        out.push((bb.grow(v.dia / 2.0 + room), s));
    }
    out
}

/// Place the unlocked parts of the board. The callback sees the board at every temperature step
/// and may stop the run by returning false.
pub fn place(board: &mut Board, p: &PlaceParams, cb: &mut dyn FnMut(&Board, &PlaceStat) -> bool) -> PlaceReport {
    let t0 = Instant::now();
    let mut rng = Rng::new(p.seed ^ 0x504C_4143);
    let both = board.parts.iter().any(|q| q.back) && board.parts.iter().any(|q| !q.back);
    let mut items: Vec<Item> = board
        .parts
        .iter()
        .map(|part| {
            let holes: Vec<(Aabb, bool)> = part.holes().map(|(b, pin)| (b.grow(HOLE_ROOM), pin)).collect();
            let pads: Vec<Aabb> = part.pads.iter().filter(|_| both).map(|d| Aabb { lo: d.pos, hi: d.pos }.grow(d.hx.max(d.hy))).collect();
            let pins: Vec<(Pt, usize)> = part.pads.iter().filter(|d| d.net != NO_NET).map(|d| (d.pos, d.net)).collect();
            let mut nets: Vec<usize> = pins.iter().map(|x| x.1).collect();
            nets.sort();
            nets.dedup();
            let movable = !part.locked && (p.fit || !pins.is_empty());
            let mut it = Item {
                movable,
                pos: part.pos,
                rot: part.rot,
                side: if part.back { 2 } else { 1 },
                hole_abs: holes.clone(),
                holes,
                pad_abs: pads.clone(),
                pads,
                body: part.body,
                halo: p.spacing / 2.0 + p.pin_space * (part.pads.len() as f64).sqrt(),
                bb: Aabb::empty(),
                area: 0.0,
                pin_abs: vec![Pt::default(); pins.len()],
                pins,
                nets,
                small: is_small(part),
                shut: Vec::new(),
                home: None,
                edge: None,
                faces: false,
                mid_local: part.center_local(),
                mid: Pt::default(),
            };
            it.update();
            it.area = it.bb.area();
            it
        })
        .collect();

    // A fixed part the size of the board (an outline or edge connector footprint) is no obstacle
    // as a whole: its pads are. The same for a fixed frame (the walls of a shield): parts may
    // stand inside it.
    let board_area = if board.edges.is_empty() { f64::INFINITY } else { board.bbox().area() };
    let n_parts = items.len();
    for i in 0..n_parts {
        if items[i].movable || (items[i].bb.area() < 0.4 * board_area && board.parts[i].hollow.is_none()) {
            continue;
        }
        items[i].side = 0;
        let part = &board.parts[i];
        for pad in &part.pads {
            let e = pad.hx.max(pad.hy) + 0.5;
            let c = part.to_abs(pad.pos);
            items.push(Item {
                movable: false,
                pos: c,
                rot: 0.0,
                side: if pad.kind == PadKind::Smd { if part.back { 2 } else { 1 } } else { 3 | INNER },
                holes: Vec::new(),
                hole_abs: Vec::new(),
                pads: Vec::new(),
                pad_abs: Vec::new(),
                body: Aabb { lo: Pt::new(-e, -e), hi: Pt::new(e, e) },
                halo: 0.0,
                bb: Aabb { lo: Pt::new(c.x - e, c.y - e), hi: Pt::new(c.x + e, c.y + e) },
                area: 0.0,
                pins: Vec::new(),
                pin_abs: Vec::new(),
                nets: Vec::new(),
                small: false,
                shut: Vec::new(),
                home: None,
                edge: None,
                faces: false,
                mid_local: Pt::default(),
                mid: c,
            });
        }
    }

    // Nets as lists of pins; map net number -> index.
    let mut net_idx = vec![usize::MAX; board.nets.len()];
    let mut nets: Vec<NetP> = Vec::new();
    for (i, it) in items.iter().enumerate() {
        for (k, (_, net)) in it.pins.iter().enumerate() {
            if net_idx[*net] == usize::MAX {
                net_idx[*net] = nets.len();
                nets.push(NetP { pins: Vec::new(), w: if p.weak_nets.contains(net) { 0.2 } else { 1.0 }, len: 0.0 });
            }
            nets[net_idx[*net]].pins.push((i, k));
        }
    }
    for it in items.iter_mut() {
        for n in it.nets.iter_mut() {
            *n = net_idx[*n];
        }
    }

    // Parts of one schematic sheet hold together like a net between their centres.
    if p.group_weight > 0.0 {
        let mut sheets: Vec<(&str, Vec<usize>)> = Vec::new();
        for (i, part) in board.parts.iter().enumerate() {
            if part.sheet.is_empty() || !part.has_nets() {
                continue;
            }
            match sheets.iter_mut().find(|s| s.0 == part.sheet) {
                Some(s) => s.1.push(i),
                None => sheets.push((&part.sheet, vec![i])),
            }
        }
        let with_nets = board.parts.iter().filter(|p| p.has_nets()).count();
        for (_, members) in sheets {
            // A sheet that holds most of the design says nothing about grouping.
            if members.len() < 2 || members.len() * 10 > with_nets * 6 {
                continue;
            }
            let n = nets.len();
            nets.push(NetP { pins: Vec::new(), w: p.group_weight, len: 0.0 });
            for i in members {
                let it = &mut items[i];
                nets[n].pins.push((i, it.pins.len()));
                it.pins.push((Pt::default(), NO_NET));
                it.pin_abs.push(it.pos);
                it.nets.push(n);
            }
        }
    }

    let mut tie_from = usize::MAX;
    // A part that serves a chip at the pin it serves: a net of those two pads, pulling harder than
    // the supply net it shares with everything else.
    if p.tie_weight > 0.0 {
        tie_from = nets.len();
        for t in crate::support::ties(board) {
            let pin_of = |part: usize, pad: usize| board.parts[part].pads.iter().take(pad + 1).filter(|d| d.net != NO_NET).count().checked_sub(1);
            let (Some(ka), Some(kb)) = (pin_of(t.part, t.pad), pin_of(t.to, t.to_pad)) else { continue };
            let n = nets.len();
            nets.push(NetP { pins: vec![(t.part, ka), (t.to, kb)], w: p.tie_weight, len: 0.0 });
            items[t.part].nets.push(n);
            items[t.to].nets.push(n);
        }
    }
    // The groups of the parts' fields (PCBCraft Group): each member pulled to its anchor at the
    // pin of a net they share (else at their first pins), as a tie pulls, and fetched back after
    // the room is made.
    let groups = crate::classes::field_groups(board);
    if !groups.is_empty() && tie_from == usize::MAX {
        tie_from = nets.len();
    }
    for (_, m) in &groups {
        let an = m[0];
        let netted = |part: usize| board.parts[part].pads.iter().filter(|d| d.net != NO_NET).map(|d| d.net).collect::<Vec<_>>();
        let an_nets = netted(an);
        for &i in &m[1..] {
            let mine = netted(i);
            if mine.is_empty() || an_nets.is_empty() {
                continue;
            }
            let shared = mine.iter().enumerate().find_map(|(k, n)| an_nets.iter().position(|x| x == n).map(|ka| (k, ka)));
            let (k, ka) = shared.unwrap_or((0, 0));
            let n = nets.len();
            nets.push(NetP { pins: vec![(i, k), (an, ka)], w: p.tie_weight.max(3.0), len: 0.0 });
            items[i].nets.push(n);
            items[an].nets.push(n);
        }
    }

    // Placement area: the outline, or a rectangle sized for the parts.
    let fit = p.fit || p.size.is_some() || board.edges.is_empty();
    let was = crate::outline::corner_of(&board.edges);
    let region = if fit {
        let total: f64 = items.iter().map(|i| i.area).sum();
        let area = total / p.utilization.clamp(0.05, 0.9);
        let mut w = (area * p.aspect).sqrt();
        let mut h = area / w;
        let widest = items.iter().map(|i| i.bb.w().max(i.bb.h())).fold(0.0, f64::max) + 2.0 * p.edge_margin;
        w = w.max(widest);
        h = h.max(widest / p.aspect.max(1.0));
        match p.size {
            Some((sw, sh)) if sw > 0.0 && sh > 0.0 => (w, h) = (sw, sh),
            Some((sw, _)) if sw > 0.0 => (w, h) = (sw, (area / sw).max(widest)),
            Some((_, sh)) if sh > 0.0 => (w, h) = ((area / sh).max(widest), sh),
            _ => {}
        }
        let mut fixed = Aabb::empty();
        for it in items.iter().filter(|i| !i.movable) {
            fixed.add(it.bb.lo);
            fixed.add(it.bb.hi);
        }
        let c = if fixed.is_empty() { Pt::new(148.5, 105.0) } else { fixed.center() };
        let snap = |v: f64| (v / p.grid).round() * p.grid;
        let mut r = Aabb { lo: Pt::new(snap(c.x - w / 2.0), snap(c.y - h / 2.0)), hi: Pt::new(snap(c.x + w / 2.0), snap(c.y + h / 2.0)) };
        if !fixed.is_empty() {
            let f = fixed.grow(p.edge_margin);
            r.add(f.lo);
            r.add(f.hi);
        }
        r
    } else {
        board.bbox()
    };
    let mask = if fit || board.edges.len() <= 4 { None } else { Some(Mask::build(&board.edges, region, p.edge_margin)) };
    // Parts whose component classes wish to stand apart.
    let mut foes: Vec<Vec<(usize, f64)>> = vec![Vec::new(); items.len()];
    if p.shy > 0.0 && !board.part_apart.is_empty() {
        for a in 0..n_parts {
            for b in a + 1..n_parts {
                if let Some(by) = board.part_wish(a, b) {
                    foes[a].push((b, by));
                    foes[b].push((a, by));
                }
            }
        }
    }
    // Areas closed to a part's classes, those no track could reach its pads in, and the edge its
    // classes wish for.
    let trackless = crate::gplace::trackless::Trackless::of(board, &|i| items[i].movable);
    for i in 0..n_parts {
        let classes = &board.parts[i].classes;
        let shut = board
            .part_out_of
            .iter()
            .filter(|w| classes.contains(&w.0))
            .flat_map(|w| board.areas.iter().filter(move |a| a.0 == w.1))
            .map(|a| a.1.iter().fold(Aabb::empty(), |mut b, q| { b.add(*q); b }))
            .chain(trackless.walls_of(i))
            .collect();
        // The part's own field (PCBCraft Edge, from its symbol) before its classes' wish.
        let edge = crate::classes::field_edge(&board.parts[i]).or_else(|| board.part_edge.iter().find(|w| classes.contains(&w.0)).and_then(|w| crate::classes::EDGES.iter().position(|e| *e == w.1)).map(|k| k as u8));
        items[i].shut = shut;
        items[i].home = home_of(board, i).map(|h| board.areas[h].1.iter().fold(Aabb::empty(), |mut b, q| { b.add(*q); b }));
        items[i].edge = edge;
        // A part at an edge looks outwards. Its front is where its body reaches past its pins:
        // a connector's opening, a lamp's lens. Turn that way once, and keep it so.
        let it = &mut items[i];
        if let (true, Some(e), false) = (it.movable, edge, it.pins.is_empty()) {
            let pins = it.pins.iter().fold(Pt::default(), |a, p| a + p.0) * (1.0 / it.pins.len() as f64);
            let front = it.body.center() - pins;
            if front.x.abs().max(front.y.abs()) > 0.5 {
                let out = [Pt::new(0.0, -1.0), Pt::new(0.0, 1.0), Pt::new(-1.0, 0.0), Pt::new(1.0, 0.0)][e as usize];
                let turned = |r: f64| { let f = rot(front, r); f.x * out.x + f.y * out.y };
                let best = [0.0, 90.0, 180.0, 270.0].into_iter().fold(0.0, |b: f64, r| if turned(r) > turned(b) + 1e-9 { r } else { b });
                let mid = it.mid;
                it.rot = best;
                it.set_mid(mid);
                it.update();
                it.faces = true;
            }
        }
    }
    let wished = foes.iter().map(|f| f.len()).sum::<usize>() / 2;
    // Wishes cost time to weigh: they are looked at only on a board that has some.
    let wishing = wished > 0 || items.iter().any(|it| it.edge.is_some());
    let mut keep_off: Vec<(Aabb, u8)> = board.keepouts.iter().filter(|k| k.no_parts && k.poly.len() >= 3).flat_map(|k| crate::gplace::trackless::boxes_of(&k.poly)).map(|b| (b, 3)).collect();
    keep_off.extend(locked_copper(board));
    let mut st = State { items, nets, inner: region.grow(-p.edge_margin), region, mask, scratch: Vec::new(), foes, keep_off };
    for n in 0..st.nets.len() {
        st.nets[n].len = st.net_len(n);
    }
    let wire_before = st.wire();
    let movable: Vec<usize> = (0..st.items.len()).filter(|&i| st.items[i].movable).collect();
    let fixed = n_parts - movable.len();
    let mut moves = 0u64;

    let write_back = |st: &State, board: &mut Board| {
        for (it, part) in st.items.iter().zip(board.parts.iter_mut()) {
            part.pos = it.pos;
            part.rot = norm_angle(it.rot);
        }
    };

    let refining = p.refine > 0.0;
    if !movable.is_empty() {
        // Start from a random scatter: the result must not depend on where the parts happened to lie.
        // A variation starts from the placement as it is.
        for &i in movable.iter().filter(|_| !refining) {
            let it = &mut st.items[i];
            // A part with an area of its own starts in it.
            let r = it.home.unwrap_or(st.inner);
            it.set_mid(Pt::new((rng.range(r.lo.x, r.hi.x) / p.grid).round() * p.grid, (rng.range(r.lo.y, r.hi.y) / p.grid).round() * p.grid));
            it.update();
        }
        for n in 0..st.nets.len() {
            st.nets[n].len = st.net_len(n);
        }

        let span = st.region.w().max(st.region.h());
        let steps = 140usize;
        let per_step = ((60.0 * p.effort) as usize).max(4) * movable.len();
        let mut ov_w = 0.5;
        let ov_growth = (200.0f64).powf(1.0 / steps as f64);
        let mut temp = 0.0;
        let mut touched: Vec<usize> = Vec::new();
        let mut old_len: Vec<f64> = Vec::new();

        let first = if refining { ((p.refine.min(0.98) * steps as f64) as usize).max(1) } else { 1 };
        for step in 0..=steps {
            if step > 0 && step < first {
                continue;
            }
            let frac = step as f64 / steps as f64;
            let range = (span * 0.5 * (1.0 - frac).powi(2)).max(2.0 * p.grid);
            let mut accepted = 0usize;
            let mut sum_up = 0.0;
            let mut n_up = 0usize;
            // The first step only measures how much a typical move costs, to set the temperature.
            let measure = step == 0;
            let n_moves = if measure { 20 * movable.len() } else { per_step };
            for _ in 0..n_moves {
                moves += 1;
                let i = movable[rng.below(movable.len())];
                let kind = rng.f64();
                let mut j = usize::MAX;
                let (old_i, mut old_j) = ((st.items[i].pos, st.items[i].rot), (Pt::default(), 0.0));
                if kind < 0.2 && movable.len() > 1 {
                    j = movable[rng.below(movable.len())];
                    // A part held in its area does not trade places out of it.
                    if j == i || st.items[i].side != st.items[j].side || st.items[i].holes.is_empty() != st.items[j].holes.is_empty() || st.items[i].home.is_some() || st.items[j].home.is_some() {
                        continue;
                    }
                    old_j = (st.items[j].pos, st.items[j].rot);
                }
                touched.clear();
                touched.extend_from_slice(&st.items[i].nets);
                if j != usize::MAX {
                    for &n in &st.items[j].nets {
                        if !touched.contains(&n) {
                            touched.push(n);
                        }
                    }
                }
                let pen_pair = |st: &State| {
                    if j == usize::MAX {
                        st.penalty(i)
                    } else {
                        st.penalty(i) + st.penalty(j) - st.items[i].bb.overlap(&st.items[j].bb)
                    }
                };
                let across = |st: &State| if st.items[i].rot.rem_euclid(180.0) != 0.0 { p.orient_weight } else { 0.0 };
                let orient0 = across(&st);
                let lined = |st: &State| {
                    if p.align_weight <= 0.0 {
                        0.0
                    } else if j == usize::MAX {
                        st.align(i)
                    } else {
                        st.align(i) + st.align(j) - if st.items[i].small && st.items[j].small { State::in_line(&st.items[i], &st.items[j]) } else { 0.0 }
                    }
                };
                let crowd = |st: &State| {
                    if !wishing {
                        0.0
                    } else if j == usize::MAX {
                        st.crowd(i)
                    } else {
                        // The two swapped are counted once between themselves.
                        st.crowd(i) + st.crowd(j) - st.foes[i].iter().find(|f| f.0 == j).map_or(0.0, |f| State::short(&st.items[i], &st.items[j], f.1))
                    }
                };
                let crowd0 = crowd(&st);
                let lined0 = lined(&st);
                let pen0 = pen_pair(&st);
                let mut wire0 = 0.0;
                old_len.clear();
                for &n in &touched {
                    wire0 += st.nets[n].w * st.nets[n].len;
                    old_len.push(st.nets[n].len);
                }

                if j != usize::MAX {
                    let (mi, mj) = (st.items[i].mid, st.items[j].mid);
                    st.items[i].set_mid(mj);
                    st.items[j].set_mid(mi);
                    st.items[j].update();
                } else if kind < 0.35 && p.rotate && !st.items[i].faces {
                    // Turn about the middle.
                    let mid = st.items[i].mid;
                    st.items[i].rot += 90.0 * (1 + rng.below(3)) as f64;
                    st.items[i].set_mid(mid);
                } else {
                    let it = &st.items[i];
                    let half = Pt::new(it.bb.w() / 2.0 - it.halo, it.bb.h() / 2.0 - it.halo);
                    let c = it.bb.center() - it.pos;
                    // A part with an area of its own moves only within it.
                    let (inner, range) = match it.home {
                        Some(h) => (h, range.min(h.w().max(h.h()))),
                        None => (st.inner, range),
                    };
                    let nx = (it.pos.x + rng.range(-range, range)).clamp(inner.lo.x + half.x - c.x, (inner.hi.x - half.x - c.x).max(inner.lo.x + half.x - c.x));
                    let ny = (it.pos.y + rng.range(-range, range)).clamp(inner.lo.y + half.y - c.y, (inner.hi.y - half.y - c.y).max(inner.lo.y + half.y - c.y));
                    // The middle goes on the grid, so that parts with different origins still line up.
                    let off = st.items[i].mid - st.items[i].pos;
                    let (sx, sy) = (st.snap(nx + off.x, p.grid), st.snap(ny + off.y, p.grid));
                    st.items[i].set_mid(Pt::new(sx, sy));
                }
                st.items[i].update();

                let mut wire1 = 0.0;
                for k in 0..touched.len() {
                    let n = touched[k];
                    let l = st.net_len(n);
                    st.nets[n].len = l;
                    wire1 += st.nets[n].w * l;
                }
                let delta = (wire1 - wire0) + ov_w * (pen_pair(&st) - pen0) + across(&st) - orient0 - p.align_weight * (lined(&st) - lined0) + p.shy * (crowd(&st) - crowd0);
                let keep = if measure {
                    if delta > 0.0 {
                        sum_up += delta;
                        n_up += 1;
                    }
                    // Measuring stirs a fresh scatter further, but must leave a placement alone.
                    !refining
                } else {
                    delta <= 0.0 || rng.f64() < (-delta / temp).exp()
                };
                if keep {
                    accepted += 1;
                } else {
                    st.items[i].pos = old_i.0;
                    st.items[i].rot = old_i.1;
                    st.items[i].update();
                    if j != usize::MAX {
                        st.items[j].pos = old_j.0;
                        st.items[j].update();
                    }
                    for (k, &n) in touched.iter().enumerate() {
                        st.nets[n].len = old_len[k];
                    }
                }
            }
            if measure {
                // Hot enough that a typical bad move passes about every other time.
                temp = if n_up > 0 { sum_up / n_up as f64 / 0.7 } else { 1.0 };
                if refining {
                    // Where the full schedule would be by now.
                    temp *= 0.955f64.powi(first as i32 - 1);
                    ov_w *= ov_growth.powi(first as i32 - 1);
                }
            } else {
                temp *= 0.955;
                ov_w *= ov_growth;
            }
            write_back(&st, board);
            let stat = PlaceStat { step, steps, temperature: temp, wire: st.wire(), overlap: st.total_penalty(), accepted: accepted as f64 / n_moves.max(1) as f64, region: st.region };
            if !cb(board, &stat) {
                break;
            }
        }
        legalize(&mut st, &movable, p);
        // Making room moves chips away from what serves them: fetch those back.
        if tie_from < st.nets.len() {
            gather(&mut st, tie_from, p);
        }
        // Making room also leaves parts further from their nets than the free places nearby.
        polish(&mut st, &movable, p);
    }

    // A chosen board is drawn tight around the result.
    let mut region = st.region;
    if fit {
        let mut b = Aabb::empty();
        for it in &st.items {
            let body = it.bb.grow(-it.halo);
            b.add(body.lo);
            b.add(body.hi);
        }
        // A side the user gave stays as it is; a side chosen is drawn tight.
        let (kw, kh) = p.size.map_or((false, false), |(w, h)| (w > 0.0, h > 0.0));
        if !b.is_empty() && !(kw && kh) {
            let b = b.grow(p.edge_margin);
            let up = |v: f64| (v / p.grid).ceil() * p.grid;
            let down = |v: f64| (v / p.grid).floor() * p.grid;
            let (lx, hx) = if kw { (region.lo.x, region.hi.x) } else { (down(b.lo.x), up(b.hi.x)) };
            let (ly, hy) = if kh { (region.lo.y, region.hi.y) } else { (down(b.lo.y), up(b.hi.y)) };
            region = Aabb { lo: Pt::new(lx, ly), hi: Pt::new(hx, hy) };
        }
        board.edges = crate::outline::Outline::from(region).edges();
    }
    write_back(&st, board);
    let snapped = if p.snap > 0.0 { snap_to_grid(board, p.snap, None) } else { Snapped::default() };
    let outline = fit.then(|| crate::outline::draw(board, region, p.corner, was));
    let (small, in_line) = st.lined_up();
    let close = (0..st.items.len()).map(|i| st.foes[i].iter().filter(|f| f.0 > i && State::short(&st.items[i], &st.items[f.0], f.1) > 1e-9).count()).sum();
    let homes: Vec<(usize, usize)> = (0..board.parts.len()).filter(|&i| st.items[i].movable).filter_map(|i| home_of(board, i).map(|h| (i, h))).collect();
    let astray = homes
        .iter()
        .filter(|&&(i, h)| !crate::geom::point_in_poly(board.parts[i].pos, &board.areas[h].1))
        .map(|&(i, h)| (board.parts[i].refdes.clone(), board.areas[h].0.clone()))
        .collect();
    PlaceReport {
        homed: homes.len(),
        astray,
        small,
        in_line,
        wished,
        close,
        snapped,
        movable: movable.len(),
        fixed,
        wire_before,
        wire_after: st.wire(),
        overlap: st.total_penalty(),
        region,
        outline,
        moves,
        ms: t0.elapsed().as_millis(),
    }
}

/// What `snap_to_grid` did.
#[derive(Debug, Clone, Copy, Default)]
pub struct Snapped {
    pub moved: usize,
    /// Of the pads with copper of the parts looked at: how many stand on a grid point with their
    /// middles, after and before.
    pub on_after: usize,
    pub on_before: usize,
    pub pads: usize,
    /// Parts that stay because locked copper ends on their pads.
    pub held: usize,
    /// Parts that stay because the move would bring their courtyard onto another's.
    pub blocked: usize,
    /// Parts moved that have copper at their pads: it stays where it lay.
    pub with_copper: usize,
    /// The longest move, mm.
    pub farthest: f64,
}

/// A pad small enough that where its middle stands on the routing grid counts the most: narrower
/// than this, a track at its class's width may find no grid point inside it.
const SNAP_SMALL: f64 = 0.6;

/// Each part that is not locked moved by less than half a step of the routing grid `g`, each
/// axis on its own, so that as many middles of its pads as can stand on the grid's points: its
/// small pads first (a small pad with no grid point in it is entered from off the grid: slower
/// and tighter), then the others (a track meets a pad off the grid through a short piece at a
/// slant, which leaves a sharp corner at the pad). The grid is the router's: points at whole
/// multiples of `g` from the origin. A part whose move would bring its courtyard onto another's
/// stays, and so does one with locked copper on its pads. `only` names the parts looked at
/// (all when None).
pub fn snap_to_grid(board: &mut Board, g: f64, only: Option<&[usize]>) -> Snapped {
    let mut out = Snapped::default();
    if g <= 0.0 {
        return out;
    }
    let pads = board.abs_pads();
    let on = |v: f64| ((v / g).round() * g - v).abs() < 1e-4;
    let residue = |v: f64| {
        let d = (v / g).round() * g - v;
        (d * 1e4).round() / 1e4
    };
    let nl = board.layers.len();
    // Copper that ends on a pad of the part: any, and locked.
    let copper_at = |i: usize, locked_only: bool| -> bool {
        pads.iter().filter(|ap| ap.part == i && ap.net != crate::board::NO_NET).any(|ap| {
            board.tracks.iter().any(|t| t.net == ap.net && (t.locked || !locked_only) && t.layer < nl && ap.holds_end(t, 1e-6))
                || board.vias.iter().any(|v| v.net == ap.net && (v.locked || !locked_only) && ap.layers & v.layer_mask(nl) != 0 && ap.shape.sdf(v.pos) <= 1e-6)
        })
    };
    for i in 0..board.parts.len() {
        if only.is_some_and(|o| !o.contains(&i)) {
            continue;
        }
        let mine: Vec<(Pt, bool)> = pads
            .iter()
            .filter(|ap| ap.part == i && ap.kind != PadKind::NpThru)
            .map(|ap| (ap.shape.c, ap.kind == PadKind::Smd && 2.0 * ap.shape.hx.min(ap.shape.hy) < SNAP_SMALL))
            .collect();
        if mine.is_empty() {
            continue;
        }
        out.pads += mine.len();
        let before = mine.iter().filter(|(c, _)| on(c.x) && on(c.y)).count();
        out.on_before += before;
        if board.parts[i].locked {
            out.on_after += before;
            continue;
        }
        // Per axis: the shift that puts the most middles on a grid line, those of the small pads
        // counted first, and the smallest of such shifts.
        let best = |vals: Vec<(f64, bool)>| -> f64 {
            let mut cand: Vec<f64> = vals.iter().map(|&(v, _)| residue(v)).collect();
            cand.push(0.0);
            let score = |d: f64| (vals.iter().filter(|&&(v, small)| small && on(v + d)).count(), vals.iter().filter(|&&(v, _)| on(v + d)).count());
            cand.iter().copied().max_by(|a, b| score(*a).cmp(&score(*b)).then(b.abs().total_cmp(&a.abs()))).unwrap_or(0.0)
        };
        let d = Pt::new(best(mine.iter().map(|(c, s)| (c.x, *s)).collect()), best(mine.iter().map(|(c, s)| (c.y, *s)).collect()));
        let count = |d: Pt| (mine.iter().filter(|(c, small)| *small && on(c.x + d.x) && on(c.y + d.y)).count(), mine.iter().filter(|(c, _)| on(c.x + d.x) && on(c.y + d.y)).count());
        let after = count(d);
        if after <= count(Pt::new(0.0, 0.0)) || (d.x.abs() < 1e-9 && d.y.abs() < 1e-9) {
            out.on_after += before;
            continue;
        }
        if copper_at(i, true) {
            out.held += 1;
            out.on_after += before;
            continue;
        }
        let hits = |parts: &[crate::board::Part]| (0..parts.len()).filter(|&j| j != i && parts[j].back == parts[i].back && parts[i].shares(&parts[j], 0.0) > 1e-9).count();
        let had = hits(&board.parts);
        let with_copper = copper_at(i, false);
        board.parts[i].pos = board.parts[i].pos + d;
        if hits(&board.parts) > had {
            board.parts[i].pos = board.parts[i].pos - d;
            out.blocked += 1;
            out.on_after += before;
            continue;
        }
        out.with_copper += with_copper as usize;
        out.moved += 1;
        out.farthest = out.farthest.max(d.len());
        out.on_after += after.1;
    }
    out
}

/// What snapping did, as lines to tell.
pub fn snap_lines(sn: &Snapped, g: f64) -> Vec<String> {
    let mut l = Vec::new();
    if sn.pads == 0 {
        return l;
    }
    if sn.moved == 0 {
        l.push(format!("snapped    no part moved: {} of {} pads stand on a point of the {g} mm routing grid with their middles, and no move of less than half a step brings more of them there", sn.on_before, sn.pads));
    } else {
        l.push(format!("snapped    {} part(s) moved by less than half a step ({:.3} mm at the most) onto the {g} mm routing grid: {} of {} pads stand on a grid point with their middles (were {})", sn.moved, sn.farthest, sn.on_after, sn.pads, sn.on_before));
    }
    if sn.held > 0 {
        l.push(format!("  held       {} part(s) have locked copper on their pads and stay", sn.held));
    }
    if sn.blocked > 0 {
        l.push(format!("  held       {} part(s) stay: the move would bring their courtyard onto another's", sn.blocked));
    }
    if sn.with_copper > 0 {
        l.push(format!("  copper     {} of the parts moved have tracks or vias at their pads: the copper stays where it lay, joined still, and meets the pads up to {:.3} mm off their middles (route again, or pcbcraft tighten lays the entries again)", sn.with_copper, sn.farthest));
    }
    l
}

/// Remove the last overlaps: each part still in trouble goes to the nearest free spot,
/// and among equally near spots to the one with the shortest wiring.
/// Parts that serve a chip, left behind when making room moved the chip: each put on the free spot
/// nearest the pin it serves, rings out from there, the spot that costs least wiring in the
/// nearest ring that has one. Crystals come before their load capacitors (ties are in that order).
/// How far around itself a part looks for a place with shorter wires once all are legal, mm.
const POLISH_REACH: f64 = 6.0;

/// Each part in turn to the free place nearby where its wires are shortest, keeping the distances
/// wished of it; twice, since a part that moves opens room for another.
fn polish(st: &mut State, movable: &[usize], p: &PlaceParams) {
    let reach = (POLISH_REACH / p.grid).ceil() as i64;
    for _ in 0..2 {
        for &i in movable {
            if st.penalty(i) > 1e-9 {
                continue;
            }
            let home = st.items[i].pos;
            let nets = st.items[i].nets.clone();
            let wire = |st: &mut State| nets.iter().map(|&m| st.nets[m].w * st.net_len(m)).sum::<f64>();
            let (before, crowd) = (wire(st), st.crowd(i));
            let mut best: Option<(f64, Pt)> = None;
            for dy in -reach..=reach {
                for dx in -reach..=reach {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    st.items[i].pos = Pt::new(home.x + dx as f64 * p.grid, home.y + dy as f64 * p.grid);
                    st.items[i].update();
                    if st.penalty(i) > 1e-9 || st.crowd(i) > crowd + 1e-9 {
                        continue;
                    }
                    let w = wire(st);
                    if w < before - 1e-6 && best.is_none_or(|b| w < b.0) {
                        best = Some((w, st.items[i].pos));
                    }
                }
            }
            st.items[i].pos = best.map_or(home, |b| b.1);
            st.items[i].update();
            for m in nets.iter() {
                st.nets[*m].len = st.net_len(*m);
            }
        }
    }
}

fn gather(st: &mut State, from: usize, p: &PlaceParams) {
    let max_r = (12.0 / p.grid).ceil() as i64;
    for n in from..st.nets.len() {
        let (a, _) = st.nets[n].pins[0];
        let (b, kb) = st.nets[n].pins[1];
        if !st.items[a].movable || st.net_len(n) <= 3.0 {
            continue;
        }
        let to = st.items[b].pin_abs[kb];
        let (home, rot) = (st.items[a].pos, st.items[a].rot);
        let before: f64 = st.items[a].nets.clone().iter().map(|&m| st.nets[m].w * st.net_len(m)).sum();
        let mut best: Option<(f64, Pt, f64)> = None;
        st.items[a].set_mid(to);
        let centre = st.items[a].pos;
        'rings: for r in 0..=max_r {
            for k in -r..=r {
                for (dx, dy) in [(k, -r), (k, r), (-r, k), (r, k)] {
                    for &turn in if p.rotate && !st.items[a].faces { &[0.0, 90.0][..] } else { &[0.0][..] } {
                        st.items[a].rot = rot + turn;
                        st.items[a].pos = Pt::new(st.snap(centre.x + dx as f64 * p.grid, p.grid), st.snap(centre.y + dy as f64 * p.grid, p.grid));
                        st.items[a].update();
                        if st.penalty(a) <= 1e-9 {
                            let w: f64 = st.items[a].nets.clone().iter().map(|&m| st.nets[m].w * st.net_len(m)).sum();
                            if best.is_none_or(|bb| w < bb.0) {
                                best = Some((w, st.items[a].pos, st.items[a].rot));
                            }
                        }
                    }
                }
            }
            if best.is_some() {
                break 'rings;
            }
        }
        match best {
            Some((w, at, r)) if w < before => {
                st.items[a].pos = at;
                st.items[a].rot = r;
            }
            _ => {
                st.items[a].pos = home;
                st.items[a].rot = rot;
            }
        }
        st.items[a].update();
        for m in st.items[a].nets.clone() {
            st.nets[m].len = st.net_len(m);
        }
    }
}

/// How many rings further than the first place to push from a part looks for a better one.
const PUSH_RINGS: i64 = 3;

fn legalize(st: &mut State, movable: &[usize], p: &PlaceParams) {
    let max_r = (st.region.w().max(st.region.h()) / p.grid).ceil() as i64;
    for _ in 0..16 {
        let mut bad: Vec<usize> = movable.iter().cloned().filter(|&i| st.penalty(i) > 1e-9).collect();
        if bad.is_empty() {
            break;
        }
        // Parts held in an area of their own first: they have the fewest places to go, and push the
        // loose ones out of it.
        bad.sort_by(|&a, &b| st.items[b].home.is_some().cmp(&st.items[a].home.is_some()).then(st.items[b].area.total_cmp(&st.items[a].area)).then(a.cmp(&b)));
        for &i in &bad {
            if st.penalty(i) <= 1e-9 {
                continue;
            }
            let home = st.items[i].pos;
            let mut best: Option<(f64, Pt)> = None;
            // Where no place is free on a crowded board: one where only smaller movable parts
            // are in the way, the least of them; those find room of their own on the next round.
            let mut push: Option<(f64, f64, Pt)> = None;
            let mut push_ring: Option<i64> = None;
            // A part held in its area looks only within it.
            let max_r = st.items[i].home.map_or(max_r, |h| ((h.w().max(h.h())) / p.grid).ceil() as i64);
            'rings: for r in 1..=max_r {
                for k in -r..=r {
                    for (dx, dy) in [(k, -r), (k, r), (-r, k), (r, k)] {
                        st.items[i].pos = Pt::new(home.x + dx as f64 * p.grid, home.y + dy as f64 * p.grid);
                        st.items[i].update();
                        if st.penalty(i) <= 1e-9 {
                            let nets = st.items[i].nets.clone();
                            let w: f64 = nets.iter().map(|&n| st.nets[n].w * st.net_len(n)).sum();
                            if best.is_none_or(|b| w < b.0) {
                                best = Some((w, st.items[i].pos));
                            }
                        } else if best.is_none() {
                            let (hard, soft) = st.split_penalty(i);
                            if hard <= 1e-9 {
                                let nets = st.items[i].nets.clone();
                                let w: f64 = nets.iter().map(|&n| st.nets[n].w * st.net_len(n)).sum();
                                if push.is_none_or(|b| soft < b.0 - 1e-9 || soft < b.0 + 1e-9 && w < b.1) {
                                    push = Some((soft, w, st.items[i].pos));
                                }
                                push_ring.get_or_insert(r);
                            }
                        }
                    }
                }
                // Near: a free place, or a few rings past the first place to push from.
                if best.is_some() || push_ring.is_some_and(|r0| r >= r0 + PUSH_RINGS) {
                    break 'rings;
                }
            }
            st.items[i].pos = best.map(|b| b.1).or(push.map(|b| b.2)).unwrap_or(home);
            st.items[i].update();
            for n in st.items[i].nets.clone() {
                st.nets[n].len = st.net_len(n);
            }
        }
    }
}
