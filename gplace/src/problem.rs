// SPDX-License-Identifier: Apache-2.0
//! The board as flat arrays, the same for the GPU and the CPU: parts as boxes round their middle in
//! four turns, pins as offsets from that middle, nets as lists of pins.

use pcbcraft::board::{Board, NO_NET};
use pcbcraft::place::{propose_size, PlaceParams};
use pcbcraft::geom::{rot, Aabb, Pt};

/// Spacing and pin room as the engine's placer has them by default (place.rs, PlaceParams).
pub const SPACING: f64 = 0.5;
pub const PIN_SPACE: f64 = 0.12;
pub const EDGE_MARGIN: f64 = 1.5;
pub const WEAK: f32 = 0.2;
pub const TIE_WEIGHT: f32 = 3.0;
pub const GROUP_WEIGHT: f32 = 0.5;

pub struct Problem {
    /// Parts (all of them, fixed ones too).
    pub np: usize,
    pub movable: Vec<bool>,
    /// 1 front, 2 back, 3 both; 0 no obstacle (a fixed part the size of the board).
    pub side: Vec<u32>,
    pub halo: Vec<f32>,
    /// Per part and turn r (0..4): the box with its halo round the middle, lo.x lo.y hi.x hi.y.
    pub ext: Vec<[f32; 4]>,
    /// Middle of every part as the board has it, and the turn of a fixed part (always 0: its
    /// boxes and pins are those of the board in all four slots).
    pub start: Vec<[f32; 2]>,
    /// The angle of turn 0 of a part, degrees: the angle on the board.
    pub base_rot: Vec<f64>,
    /// Pins sorted by part: (part, net), and per pin and turn the offset from the middle.
    pub pin_part: Vec<u32>,
    pub pin_net: Vec<u32>,
    pub pin_off: Vec<[f32; 2]>,
    pub part_pins: Vec<[u32; 2]>,
    /// Nets: their pins, and weight.
    pub net_pins: Vec<u32>,
    pub net_range: Vec<[u32; 2]>,
    pub net_w: Vec<f32>,
    /// Per part, its distinct nets (each once), as a range into part_nets; each entry the net and
    /// the range of the part's pins on it (a part's pins are sorted by net).
    pub part_net_range: Vec<[u32; 2]>,
    pub part_nets: Vec<[u32; 4]>,
    /// Where the bodies must stay: the outline drawn in by the edge margin.
    pub inner: [f32; 4],
    pub refdes: Vec<String>,
    /// A part of several boxes (a macro, "tetris"): per part, where its boxes start in `sub` and
    /// how many it has per turn (0: just its box in `ext`). Its boxes for turn r are
    /// sub[start + r*count ..][..count], each already with its own halo.
    pub sub_range: Vec<[u32; 2]>,
    pub sub: Vec<[f32; 4]>,
    /// Per part, the board edge it is bound to: 0 none, 1 left (x low), 2 top (y low), 3 right,
    /// 4 bottom. A bound part's body stays flush with that edge and slides along it.
    pub edge: Vec<u32>,
    /// Per part, a turn it must keep (a connector facing out), or -1.
    pub fix_turn: Vec<i32>,
}

/// The shape of a macro in its anchor's own frame: boxes with each its halo (mm), and the halo
/// the whole keeps from the board's edge.
#[derive(Clone, Debug, Default)]
pub struct Shape {
    pub boxes: Vec<(Aabb, f64)>,
    pub halo: f64,
}

impl Problem {
    pub fn npin(&self) -> usize {
        self.pin_part.len()
    }
    pub fn nn(&self) -> usize {
        self.net_range.len()
    }
    /// The most distinct nets of one part: the annealing keeps that many boxes in workgroup memory.
    pub fn max_part_nets(&self) -> usize {
        self.part_net_range.iter().map(|r| (r[1] - r[0]) as usize).max().unwrap_or(0)
    }
    pub fn n_movable(&self) -> usize {
        self.movable.iter().filter(|m| **m).count()
    }

    /// `room`: the room round a part's pins, as a multiple of the engine's (`PIN_SPACE` per square
    /// root of its pads); above 1 the parts stand apart, leaving way for tracks.
    pub fn from_board(board: &Board, room: f64) -> Problem {
        Self::from_board_shaped(board, room, &Default::default())
    }

    /// As `from_board`, and the parts named in `shapes` (by reference) of several boxes.
    pub fn from_board_shaped(board: &Board, room: f64, shapes: &std::collections::HashMap<String, Shape>) -> Problem {
        let outline = Self::room(board);
        let board_area = outline.area();
        let np = board.parts.len();
        let mut p = Problem {
            np,
            movable: Vec::new(),
            side: Vec::new(),
            halo: Vec::new(),
            ext: Vec::new(),
            start: Vec::new(),
            base_rot: Vec::new(),
            pin_part: Vec::new(),
            pin_net: Vec::new(),
            pin_off: Vec::new(),
            part_pins: Vec::new(),
            net_pins: Vec::new(),
            net_range: Vec::new(),
            net_w: Vec::new(),
            part_net_range: Vec::new(),
            part_nets: Vec::new(),
            inner: [0.0; 4],
            refdes: Vec::new(),
            sub_range: Vec::new(),
            sub: Vec::new(),
            edge: vec![0; np],
            fix_turn: vec![-1; np],
        };
        let weak = board.zone_nets();
        // Per part, its pins: (offset from the middle in the frame of the part, net id).
        let mut net_of: Vec<Option<usize>> = vec![None; board.nets.len()];
        let mut nets: Vec<(Vec<(usize, Pt)>, f32)> = Vec::new();
        let mut net_for = |nets: &mut Vec<(Vec<(usize, Pt)>, f32)>, board_net: Option<usize>, w: f32| -> usize {
            if let Some(b) = board_net {
                if let Some(i) = net_of[b] {
                    return i;
                }
                net_of[b] = Some(nets.len());
            }
            nets.push((Vec::new(), w));
            nets.len() - 1
        };
        for (i, part) in board.parts.iter().enumerate() {
            let mid = part.center_local();
            let movable = !part.locked && part.pads.iter().any(|d| d.net != NO_NET);
            let shape = shapes.get(&part.refdes);
            let halo = match shape {
                Some(s) => s.halo,
                None => SPACING / 2.0 + room * PIN_SPACE * (part.pads.len() as f64).sqrt(),
            };
            let big = !movable && part.abs_body().area() > 0.4 * board_area;
            p.movable.push(movable);
            p.side.push(if big { 0 } else if part.is_through() { 3 } else if part.back { 2 } else { 1 });
            p.halo.push(halo as f32);
            p.base_rot.push(part.rot);
            p.refdes.push(part.refdes.clone());
            let c = part.center();
            p.start.push([c.x as f32, c.y as f32]);
            for r in 0..4 {
                let a = if movable { part.rot + 90.0 * r as f64 } else { part.rot };
                let mut b = Aabb::empty();
                let body = part.body;
                for q in [body.lo, body.hi, Pt::new(body.lo.x, body.hi.y), Pt::new(body.hi.x, body.lo.y)] {
                    b.add(rot(q - mid, a));
                }
                let b = b.grow(halo);
                p.ext.push([b.lo.x as f32, b.lo.y as f32, b.hi.x as f32, b.hi.y as f32]);
            }
            match shape {
                Some(sh) if !sh.boxes.is_empty() => {
                    p.sub_range.push([p.sub.len() as u32, sh.boxes.len() as u32]);
                    for r in 0..4 {
                        let a = if movable { 90.0 * r as f64 } else { 0.0 };
                        for (bx, h) in &sh.boxes {
                            let mut b = Aabb::empty();
                            for q in [bx.lo, bx.hi, Pt::new(bx.lo.x, bx.hi.y), Pt::new(bx.hi.x, bx.lo.y)] {
                                b.add(rot(q - mid, part.rot + a));
                            }
                            let b = b.grow(*h);
                            p.sub.push([b.lo.x as f32, b.lo.y as f32, b.hi.x as f32, b.hi.y as f32]);
                        }
                    }
                }
                _ => p.sub_range.push([0, 0]),
            }
            for d in part.pads.iter().filter(|d| d.net != NO_NET) {
                let w = if weak.contains(&d.net) { WEAK } else { 1.0 };
                let n = net_for(&mut nets, Some(d.net), w);
                nets[n].0.push((i, d.pos - mid));
            }
        }
        // A part that serves a chip at the pin it serves: a net of those two pads (as the engine).
        for t in pcbcraft::support::ties(board) {
            let (a, b) = (&board.parts[t.part], &board.parts[t.to]);
            let n = net_for(&mut nets, None, TIE_WEIGHT);
            nets[n].0.push((t.part, a.pads[t.pad].pos - a.center_local()));
            nets[n].0.push((t.to, b.pads[t.to_pad].pos - b.center_local()));
        }
        // Parts of one schematic sheet hold together by their middles.
        let with_nets = board.parts.iter().filter(|q| q.has_nets()).count();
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
        for (_, members) in sheets {
            if members.len() < 2 || members.len() * 10 > with_nets * 6 {
                continue;
            }
            let n = net_for(&mut nets, None, GROUP_WEIGHT);
            nets[n].0.extend(members.into_iter().map(|i| (i, Pt::default())));
        }
        // Only nets that reach two pins and a part that moves.
        nets.retain(|(pins, _)| pins.len() >= 2 && pins.iter().any(|(i, _)| p.movable[*i]));

        // Pins sorted by part, each pin of one net; then the nets as lists of pin numbers.
        let mut by_part: Vec<Vec<(usize, Pt)>> = vec![Vec::new(); np];
        for (n, (pins, _)) in nets.iter().enumerate() {
            for (i, off) in pins {
                by_part[*i].push((n, *off));
            }
        }
        for pins in by_part.iter_mut() {
            pins.sort_by_key(|(n, _)| *n);
        }
        let mut net_members: Vec<Vec<u32>> = vec![Vec::new(); nets.len()];
        for (i, pins) in by_part.iter().enumerate() {
            let s = p.pin_part.len() as u32;
            for (n, off) in pins {
                net_members[*n].push(p.pin_part.len() as u32);
                p.pin_part.push(i as u32);
                p.pin_net.push(*n as u32);
                for r in 0..4 {
                    let a = if p.movable[i] { 90.0 * r as f64 } else { 0.0 };
                    let o = rot(*off, board.parts[i].rot + a);
                    p.pin_off.push([o.x as f32, o.y as f32]);
                }
            }
            p.part_pins.push([s, p.pin_part.len() as u32]);
        }
        for (n, m) in net_members.into_iter().enumerate() {
            let s = p.net_pins.len() as u32;
            p.net_pins.extend(m);
            p.net_range.push([s, p.net_pins.len() as u32]);
            p.net_w.push(nets[n].1);
        }
        for i in 0..np {
            let [a, b] = p.part_pins[i];
            let s = p.part_nets.len() as u32;
            for k in a..b {
                let n = p.pin_net[k as usize];
                let len = p.part_nets.len() as u32;
                match p.part_nets.last_mut() {
                    Some(e) if len > s && e[0] == n => e[2] = k + 1,
                    _ => p.part_nets.push([n, k, k + 1, 0]),
                }
            }
            p.part_net_range.push([s, p.part_nets.len() as u32]);
        }
        let inner = outline.grow(-EDGE_MARGIN);
        p.inner = [inner.lo.x as f32, inner.lo.y as f32, inner.hi.x as f32, inner.hi.y as f32];
        p
    }

    /// Where the parts go: the board's outline, or on a board without one (made from a
    /// schematic) a rectangle of the size the engine's placer would choose, round the parts that
    /// are held or round the middle of the sheet.
    pub fn room(board: &Board) -> Aabb {
        if !board.edges.is_empty() {
            return board.bbox();
        }
        let (w, h) = propose_size(board, &PlaceParams::default());
        let mut held = Aabb::empty();
        for p in board.parts.iter().filter(|p| p.locked) {
            let b = p.abs_body();
            held.add(b.lo);
            held.add(b.hi);
        }
        let c = if held.is_empty() { Pt::new(148.5, 105.0) } else { held.center() };
        let mut r = Aabb { lo: Pt::new(c.x - w / 2.0, c.y - h / 2.0), hi: Pt::new(c.x + w / 2.0, c.y + h / 2.0) };
        if !held.is_empty() {
            let f = held.grow(EDGE_MARGIN);
            r.add(f.lo);
            r.add(f.hi);
        }
        r
    }

    /// The board's tables in one buffer for the shader (`S` in place.wgsl): ten words saying where
    /// each table starts, then the tables, floats as their bits.
    pub fn pack(&self) -> Vec<u32> {
        let mut v = vec![0u32; 10];
        let put = |v: &mut Vec<u32>, slot: usize, words: Vec<u32>| {
            v[slot] = v.len() as u32;
            v.extend(words);
        };
        let fl = |a: &[f32]| a.iter().map(|x| x.to_bits()).collect::<Vec<u32>>();
        put(&mut v, 0, self.gpu_boxes().iter().flat_map(|b| fl(b)).collect());
        put(&mut v, 1, (0..self.np).flat_map(|i| [self.side[i], self.movable[i] as u32, self.part_pins[i][0], self.part_pins[i][1]]).collect());
        put(&mut v, 2, fl(&self.halo));
        put(&mut v, 3, (0..self.npin()).flat_map(|k| [self.pin_part[k], self.pin_net[k]]).collect());
        put(&mut v, 4, self.pin_off.iter().flat_map(|o| fl(o)).collect());
        put(&mut v, 5, self.net_range.iter().flatten().copied().collect());
        put(&mut v, 6, fl(&self.net_w));
        put(&mut v, 7, self.net_pins.clone());
        put(&mut v, 8, self.part_net_range.iter().flatten().copied().collect());
        put(&mut v, 9, self.part_nets.iter().flatten().copied().collect());
        // A storage buffer may not be empty, and is read in whole words of four.
        while v.len() % 4 != 0 {
            v.push(0);
        }
        v
    }

    /// The boxes of part i at turn r (its one box, or a macro's several).
    pub fn boxes(&self, i: usize, r: u32) -> &[[f32; 4]] {
        let [s, n] = self.sub_range[i];
        if n == 0 {
            let k = i * 4 + r as usize;
            &self.ext[k..k + 1]
        } else {
            let a = (s + r * n) as usize;
            &self.sub[a..a + n as usize]
        }
    }

    /// Overlap (mm²) of part i at p turned ri with part j at q turned rj.
    pub fn pair_overlap(&self, i: usize, p: [f32; 2], ri: u32, j: usize, q: [f32; 2], rj: u32) -> f32 {
        let mut o = 0.0;
        for a in self.boxes(i, ri) {
            for b in self.boxes(j, rj) {
                let w = (p[0] + a[2]).min(q[0] + b[2]) - (p[0] + a[0]).max(q[0] + b[0]);
                let h = (p[1] + a[3]).min(q[1] + b[3]) - (p[1] + a[1]).max(q[1] + b[1]);
                if w > 0.0 && h > 0.0 {
                    o += w * h;
                }
            }
        }
        o
    }

    /// The buffer of boxes for the GPU: `ext` (4 per part), then per part its first box and count
    /// (as floats), then the macros' boxes. A part of one box points at its own four in `ext`.
    pub fn gpu_boxes(&self) -> Vec<[f32; 4]> {
        let mut v = self.ext.clone();
        let base = (self.np * 5) as u32;
        for i in 0..self.np {
            let [s, n] = self.sub_range[i];
            if n == 0 {
                v.push([(i * 4) as f32, 1.0, self.edge[i] as f32, (self.fix_turn[i] + 1) as f32]);
            } else {
                v.push([(base + s) as f32, n as f32, self.edge[i] as f32, (self.fix_turn[i] + 1) as f32]);
            }
        }
        v.extend(&self.sub);
        v
    }

    /// Where part i may stand turned r: inside the board, and on its edge if it is bound to one.
    pub fn hold(&self, i: usize, p: [f32; 2], r: u32) -> [f32; 2] {
        let e = self.ext[i * 4 + r as usize];
        let h = self.halo[i];
        let lo = [self.inner[0] - (e[0] + h), self.inner[1] - (e[1] + h)];
        let hi = [self.inner[2] - (e[2] - h), self.inner[3] - (e[3] - h)];
        let mut q = [0.0; 2];
        for a in 0..2 {
            q[a] = if lo[a] > hi[a] { (lo[a] + hi[a]) * 0.5 } else { p[a].clamp(lo[a], hi[a]) };
        }
        match self.edge[i] {
            1 => q[0] = lo[0],
            2 => q[1] = lo[1],
            3 => q[0] = hi[0],
            4 => q[1] = hi[1],
            _ => {}
        }
        q
    }

    /// Put a candidate on the board: middles and turns of the parts that move.
    pub fn apply(&self, board: &mut Board, pos: &[[f32; 2]], turn: &[u32]) {
        for i in 0..self.np {
            if !self.movable[i] {
                continue;
            }
            let part = &mut board.parts[i];
            let a = pcbcraft::geom::norm_angle(self.base_rot[i] + 90.0 * turn[i] as f64);
            let mid = part.center_local();
            part.rot = a;
            part.pos = Pt::new(pos[i][0] as f64, pos[i][1] as f64) - rot(mid, a);
        }
    }

    /// A placement on the board as a candidate: middles, and the turn nearest each part's angle.
    pub fn read(&self, board: &Board) -> (Vec<[f32; 2]>, Vec<u32>) {
        let mut pos = Vec::with_capacity(self.np);
        let mut turn = Vec::with_capacity(self.np);
        for (i, part) in board.parts.iter().enumerate() {
            let c = part.center();
            pos.push([c.x as f32, c.y as f32]);
            let d = (part.rot - self.base_rot[i]) / 90.0;
            turn.push(if self.movable[i] { (d.round() as i64).rem_euclid(4) as u32 } else { 0 });
        }
        (pos, turn)
    }
}
