// SPDX-License-Identifier: Apache-2.0
//! The board as flat arrays, the same for the GPU and the CPU: parts as boxes round their middle in
//! four turns, pins as offsets from that middle, nets as lists of pins.

use crate::board::{Board, PadKind, NO_NET};
use crate::place::{locked_copper, propose_size, Mask, PlaceParams, HOLE_ROOM, INNER};
use crate::geom::{rot, Aabb, Pt};
use crate::json::Json;

/// Spacing and pin room as the engine's placer has them by default (place.rs, PlaceParams).
pub const SPACING: f64 = 0.5;
pub const PIN_SPACE: f64 = 0.12;
pub const EDGE_MARGIN: f64 = 1.5;
pub const WEAK: f32 = 0.2;
pub const TIE_WEIGHT: f32 = 3.0;
pub const GROUP_WEIGHT: f32 = 0.5;
/// The most of the board's room the parts' boxes with their halos may take. On a fuller board the
/// halos and the margin at the edge are drawn in together until this holds (`Problem::ease`):
/// with the full spacing there would be no place for every part, and the legalizer, finding none,
/// would leave parts on one another (GitHub #30).
pub const FILL: f64 = 0.8;

/// The trial `PCBCRAFT_GPLACE_HALO=ADD[,FILL]` (`place --gpu --halo`, PCB-421): ADD mm more round
/// every part (less where below nought, a halo not below nought), and FILL in place of [`FILL`].
pub fn halo_trial() -> (f64, f64) {
    halo_of(&std::env::var("PCBCRAFT_GPLACE_HALO").unwrap_or_default()).unwrap_or((0.0, FILL))
}

/// What a text ADD[,FILL] says, None where it is no such thing: ADD any number of mm, FILL above
/// nought and at most 1.
pub fn halo_of(v: &str) -> Option<(f64, f64)> {
    if v.trim().is_empty() {
        return None;
    }
    let mut f = v.split(',');
    let add: f64 = f.next()?.trim().parse().ok().filter(|x: &f64| x.is_finite())?;
    let fill = match f.next() {
        Some(x) => x.trim().parse().ok().filter(|x: &f64| *x > 0.0 && *x <= 1.0)?,
        None => FILL,
    };
    if f.next().is_some() {
        return None;
    }
    Some((add, fill))
}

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
    /// Per net, the factor of its pins' charge (a trial, GitHub #34: `netq`). 1 unless the board's
    /// nets were given factors; always 1 for the nets that hold parts together.
    pub net_q: Vec<f32>,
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
    /// What else is closed to the bodies of the parts that move, in board coordinates with the
    /// sides it is closed to (1 front, 2 back, 4 parts with pins through the board): areas no part
    /// may stand in, the room outside an outline that is no plain rectangle, the pads of fixed
    /// frames and board-sized parts, locked copper with its clearance. The largest first.
    pub blocks: Vec<([f32; 4], u32)>,
    /// Per part, the bits of the zones it stands on (`homes`), as in `blocks`.
    pub homes: Vec<u32>,
    /// The areas no track may enter: closed to pads, and in `blocks` to most bodies.
    pub trackless: super::trackless::Trackless,
    /// Per part, where it can stand and how turned when it has pads on both sides of such an area
    /// (`Trackless::across`): with every pad on its own side, whatever other parts do. Empty for
    /// the rest, and for one with no such spot.
    pub spots: Vec<Vec<(u32, [f32; 2])>>,
    /// Per part and turn (4 per part), its pads as boxes round its middle, grown by half the
    /// clearance, with their sides as in `blocks`: what must not meet where bodies have to.
    pub pads: Vec<Vec<([f32; 4], u32)>>,
    /// Of those, the ones on a side its body does not count on (`side`), with that side alone: a
    /// switch's holes and the pads of its socket on the back. Holes with their own room.
    pub far: Vec<Vec<([f32; 4], u32)>>,
    /// The share of the usual spacing the parts have: 1, or less on a board too full for it.
    pub ease: f64,
    /// The first so many nets are the board's own; the rest hold parts together (ties, sheets).
    /// Only the pins of the board's own nets carry charge (PCB-386).
    pub n_real: usize,
    /// The board's own nets that carry none: a plane carries them, or locked copper joins them.
    pub n_quiet: usize,
    /// With shared courtyards (a trial, PCB-408): each part's courtyard and its core (pads and
    /// body) at each of the four turns, about its middle. Empty when courtyards are kept apart.
    /// The GPU packs the box half way between the two, which is the rule only where two
    /// neighbours' courtyards are as wide; the legalizer holds the rule itself with these.
    pub yards: Vec<[[f32; 4]; 2]>,
    /// Any angle (PCB-395, a trial): how far a body's corners are rounded when a part stands at an
    /// angle off the quarter turns, mm (`PCBCRAFT_GPLACE_ANGLE=rate[,radius]`, 1 unless said).
    pub around: f32,
    /// Any angle: a part turned by less than this off its quarter turn, degrees, stays at the
    /// quarter turn, for so small a turn helps no wiring and reads as a mistake on the assembled
    /// board (GitHub #31). The third number of the angle's text, 2 unless said; 0 keeps every turn.
    pub aleast: f32,
}

/// The angle a turn word carries on top of its quarter turn, degrees: ten bits above the two of
/// the quarter turn, tenths of a degree in two's complement (place.wgsl, `ang_of`).
pub fn turn_deg(code: u32) -> f64 {
    let a = ((code >> 2) & 1023) as i32;
    (if a >= 512 { a - 1024 } else { a }) as f64 * 0.1
}

/// The rounding the environment asks for bodies at an angle, mm.
pub fn around_from_env() -> f32 {
    std::env::var("PCBCRAFT_GPLACE_ANGLE").ok().and_then(|v| around_of(&v)).unwrap_or(1.0)
}

/// The least turn the environment asks for parts at an angle, degrees.
pub fn least_from_env() -> f32 {
    std::env::var("PCBCRAFT_GPLACE_ANGLE").ok().and_then(|v| least_of(&v)).unwrap_or(LEAST_TURN)
}

/// The least turn kept unless the angle's text says another, degrees.
pub const LEAST_TURN: f32 = 2.0;

/// The least turn a text of the angle says (`rate,rounding,least`), degrees, when it says one.
pub fn least_of(v: &str) -> Option<f32> {
    v.split(',').nth(2).and_then(|r| r.trim().parse::<f32>().ok()).filter(|r| *r >= 0.0 && r.is_finite())
}

/// The rounding a text of the angle says (`rate,rounding`), mm, when it says one.
pub fn around_of(v: &str) -> Option<f32> {
    v.split(',').nth(1).and_then(|r| r.trim().parse::<f32>().ok()).filter(|r| *r >= 0.0 && r.is_finite())
}

/// The tables of `Problem::pack`: so many words at its start say where each begins.
pub const TABLES: usize = 12;

/// A net while the problem is made: its pins (part, offset from the part's middle), its weight and
/// the factor of its charge.
type Net = (Vec<(usize, Pt)>, f32, f32);

/// The sides of a pad, as in `Problem::blocks`.
fn pad_sides(d: &crate::board::Pad, nl: usize) -> u32 {
    if d.kind == PadKind::Smd {
        (d.layers & 1 != 0) as u32 | ((d.layers >> (nl - 1) & 1 != 0) as u32) << 1
    } else {
        3 | INNER as u32
    }
}

/// The sides the body of part i takes: its own. A part with pins that may move takes both on a
/// board with parts on both sides, since what its pins do there is not weighed one by one; on a
/// board with parts on one side the other is empty, and any part with holes keeps off the copper
/// locked there.
pub(crate) fn sides_of(board: &Board, i: usize) -> u32 {
    let part = &board.parts[i];
    let alone = board.parts.iter().all(|q| q.back == part.back);
    if part.is_through() && (alone || !part.locked && part.has_pins()) {
        3
    } else if part.back {
        2
    } else {
        1
    }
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
    /// Whether a net that carries charge has a factor of its own (`net_q` other than 1).
    pub fn net_charged(&self) -> bool {
        self.net_q.iter().take(self.n_real).any(|q| *q != 1.0)
    }

    /// `room`: the room round a part's pins, as a multiple of the engine's (`PIN_SPACE` per square
    /// root of its pads); above 1 the parts stand apart, leaving way for tracks.
    pub fn from_board(board: &Board, room: f64) -> Problem {
        Self::from_board_shaped(board, room, &Default::default())
    }

    /// As `from_board`, and the parts named in `shapes` (by reference) of several boxes.
    pub fn from_board_shaped(board: &Board, room: f64, shapes: &std::collections::HashMap<String, Shape>) -> Problem {
        Self::from_board_charged(board, room, shapes, None)
    }

    /// As `from_board_shaped`, and the charge of each of the board's nets with a factor of its own
    /// (a trial, GitHub #34): `net_q` per net of the board (`netq::of_board`), or None for 1.
    pub fn from_board_charged(board: &Board, room: f64, shapes: &std::collections::HashMap<String, Shape>, net_q: Option<&[f32]>) -> Problem {
        let outline = Self::room(board);
        let board_area = outline.area();
        let nl = board.layers.len().max(1);
        // A fixed part the size of the board, and a fixed frame (the walls of a shield), is no
        // obstacle as a whole, for parts may stand in it: its pads are.
        let open = |part: &crate::board::Part, movable: bool| !movable && (part.abs_body().area() > 0.4 * board_area || part.hollow.is_some());
        let moves = |part: &crate::board::Part| !part.locked && part.pads.iter().any(|d| d.net != NO_NET);
        let (add, most) = halo_trial();
        let full_halo = |part: &crate::board::Part| (SPACING / 2.0 + room * PIN_SPACE * (part.pads.len() as f64).sqrt() + add).max(0.0);
        // How near the edge a part may come at the least.
        let near = (board.rules.edge_clearance + 0.05).min(EDGE_MARGIN);
        let margin = |ease: f64| near + (EDGE_MARGIN - near) * ease;
        // How full the fuller side is with that share of the spacing.
        let fill = |ease: f64| {
            let mut side = [0.0f64; 2];
            for part in board.parts.iter().filter(|q| !open(q, moves(q))) {
                let h = 2.0 * ease * full_halo(part);
                let a = (part.body.w() + h) * (part.body.h() + h);
                let far = if part.is_through() { part.holes().map(|(b, _)| b.grow(HOLE_ROOM).area()).sum::<f64>().min(a) } else { 0.0 };
                side[0] += if part.back { far } else { a };
                side[1] += if part.back { a } else { far };
            }
            let inner = outline.grow(-margin(ease));
            side[0].max(side[1]) / if inner.is_empty() { 1e-9 } else { inner.area().max(1e-9) }
        };
        let ease = if board.edges.is_empty() || fill(1.0) <= most {
            1.0
        } else {
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..20 {
                let m = (lo + hi) / 2.0;
                if fill(m) <= most { lo = m } else { hi = m }
            }
            lo
        };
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
            net_q: Vec::new(),
            part_net_range: Vec::new(),
            part_nets: Vec::new(),
            inner: [0.0; 4],
            refdes: Vec::new(),
            sub_range: Vec::new(),
            sub: Vec::new(),
            edge: vec![0; np],
            fix_turn: vec![-1; np],
            blocks: Vec::new(),
            homes: Vec::new(),
            trackless: Default::default(),
            spots: Vec::new(),
            pads: Vec::new(),
            far: Vec::new(),
            ease,
            n_real: 0,
            n_quiet: 0,
            yards: Vec::new(),
            around: around_from_env(),
            aleast: least_from_env(),
        };
        let mut walls: Vec<([f32; 4], u32)> = Vec::new();
        let words = |b: &Aabb| [b.lo.x as f32, b.lo.y as f32, b.hi.x as f32, b.hi.y as f32];
        let weak = board.zone_nets();
        // Per part, its pins: (offset from the middle in the frame of the part, net id). A net is
        // its pins, its weight and the factor of its charge.
        let mut net_of: Vec<Option<usize>> = vec![None; board.nets.len()];
        let mut nets: Vec<Net> = Vec::new();
        let mut net_for = |nets: &mut Vec<Net>, board_net: Option<usize>, w: f32| -> usize {
            if let Some(b) = board_net {
                if let Some(i) = net_of[b] {
                    return i;
                }
                net_of[b] = Some(nets.len());
            }
            let q = board_net.and_then(|b| net_q?.get(b).copied()).unwrap_or(1.0);
            nets.push((Vec::new(), w, q));
            nets.len() - 1
        };
        for (i, part) in board.parts.iter().enumerate() {
            let mid = part.center_local();
            let movable = moves(part);
            let shape = shapes.get(&part.refdes);
            let halo = match shape {
                Some(s) => s.halo,
                None => ease * full_halo(part),
            };
            let big = open(part, movable);
            let own = sides_of(board, i);
            // Its pads in each turn, each with half the clearance; two of them clear touch at most.
            for r in 0..4 {
                let a = if movable { part.rot + 90.0 * r as f64 } else { part.rot };
                let boxes = part.pads.iter().map(|d| {
                    let mut b = Aabb::empty();
                    for q in [Pt::new(d.hx, d.hy), Pt::new(-d.hx, d.hy), Pt::new(d.hx, -d.hy), Pt::new(-d.hx, -d.hy)] {
                        b.add(rot(d.pos + rot(q, d.rot) - mid, a));
                    }
                    (words(&b.grow(board.rules.clearance / 2.0)), pad_sides(d, nl))
                });
                p.pads.push(boxes.collect());
                // Those on a side its body does not count on: a switch's holes, the pads of its socket.
                let far = part.pads.iter().zip(&p.pads[4 * i + r]).filter(|(_, b)| b.1 & 3 & !own != 0).map(|(d, (b, s))| {
                    let more = if d.kind == PadKind::Smd { 0.0 } else { (HOLE_ROOM - board.rules.clearance / 2.0).max(0.0) as f32 };
                    ([b[0] - more, b[1] - more, b[2] + more, b[3] + more], s & 3 & !own)
                });
                p.far.push(far.collect());
            }
            if big {
                let c = part.center();
                let (x, y) = (c.x as f32, c.y as f32);
                walls.extend(p.pads[4 * i].iter().map(|(b, s)| ([b[0] + x, b[1] + y, b[2] + x, b[3] + y], *s)));
            }
            p.movable.push(movable);
            let side = if big { 0 } else { own };
            // The holes of a part that stands still, on the side its body is not on.
            if !movable && (side == 1 || side == 2) {
                walls.extend(part.holes().map(|(b, _)| (words(&part.abs_box(b).grow(HOLE_ROOM)), 3 - side)));
            }
            p.side.push(side);
            p.halo.push(halo as f32);
            p.base_rot.push(part.rot);
            p.refdes.push(part.refdes.clone());
            let c = part.center();
            p.start.push([c.x as f32, c.y as f32]);
            for r in 0..4 {
                let a = if movable { part.rot + 90.0 * r as f64 } else { part.rot };
                let mut b = Aabb::empty();
                // With shared courtyards (a trial, PCB-408) the box half way to the part's core.
                let body = part.packed(board.rules.shared_yards);
                for q in [body.lo, body.hi, Pt::new(body.lo.x, body.hi.y), Pt::new(body.hi.x, body.lo.y)] {
                    b.add(rot(q - mid, a));
                }
                let b = b.grow(halo);
                p.ext.push([b.lo.x as f32, b.lo.y as f32, b.hi.x as f32, b.hi.y as f32]);
                if board.rules.shared_yards {
                    let turned = |k: Aabb| {
                        let mut b = Aabb::empty();
                        for q in [k.lo, k.hi, Pt::new(k.lo.x, k.hi.y), Pt::new(k.hi.x, k.lo.y)] {
                            b.add(rot(q - mid, a));
                        }
                        [b.lo.x as f32, b.lo.y as f32, b.hi.x as f32, b.hi.y as f32]
                    };
                    p.yards.push([turned(part.body), turned(if part.core.is_empty() { part.body } else { part.core })]);
                }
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
        let board_nets = nets.len();
        // A part that serves a chip at the pin it serves: a net of those two pads (as the engine).
        for t in crate::support::ties(board) {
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
        // Nets their locked copper joins completely carry no charge (PCB-389: a wire laid pushes
        // nothing apart any more), nor do the nets a plane carries (PCB-384: a ground or a supply
        // with a layer of its own needs a via and no room among the tracks). They come after the
        // board's other nets, which do.
        let mut charged = board_nets;
        let mut done = board.locked_nets();
        done.extend((0..board.nets.len()).filter(|&n| n != NO_NET && board.plane_layers(n) != 0));
        if !done.is_empty() {
            let mut is_done = vec![false; board_nets];
            for b in done {
                if let Some(n) = net_of.get(b).copied().flatten() {
                    is_done[n] = true;
                }
            }
            let rest = nets.split_off(board_nets);
            let (live, dead): (Vec<_>, Vec<_>) = nets.into_iter().zip(is_done).partition(|(_, d)| !*d);
            charged = live.len();
            nets = live.into_iter().chain(dead).map(|(n, _)| n).chain(rest).collect();
        }
        // Only nets that reach two pins and a part that moves.
        let kept = |(pins, ..): &Net| pins.len() >= 2 && pins.iter().any(|(i, _)| p.movable[*i]);
        p.n_real = nets[..charged].iter().filter(|n| kept(n)).count();
        p.n_quiet = nets[charged..board_nets].iter().filter(|n| kept(n)).count();
        nets.retain(kept);

        // Pins sorted by part, each pin of one net; then the nets as lists of pin numbers.
        let mut by_part: Vec<Vec<(usize, Pt)>> = vec![Vec::new(); np];
        for (n, (pins, ..)) in nets.iter().enumerate() {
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
            p.net_q.push(nets[n].2);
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
        let inner = outline.grow(-margin(ease));
        p.inner = words(&inner);
        // What is closed to parts: areas, the room outside an outline that is no plain rectangle.
        for k in board.keepouts.iter().filter(|k| k.no_parts && k.poly.len() >= 3) {
            walls.extend(super::trackless::boxes_of(&k.poly).iter().map(|b| (words(b), 3 | INNER as u32)));
        }
        if board.edges.len() > 4 {
            walls.extend(outside_of(&Mask::build(&board.edges, outline, margin(ease)), &inner).iter().map(|b| (words(b), 3 | INNER as u32)));
        }
        let homes = super::homes::homes(board, &|i| p.movable[i]);
        walls.extend(homes.walls.iter().map(|(b, s)| (words(b), *s)));
        p.homes = homes.of;
        // And where no track may go: to the bodies whose pads would be left there.
        p.trackless = super::trackless::Trackless::of(board, &|i| p.movable[i]);
        walls.extend(p.trackless.walls.iter().map(|(b, s)| (words(b), s << super::homes::DRY)));
        for i in (0..np).filter(|i| p.movable[*i]) {
            // A part across such an area stands on the ground of one side with half its pads only.
            if p.trackless.across(i) {
                p.homes[i] = 0;
            }
            p.homes[i] |= p.trackless.body_bits(i) << super::homes::DRY;
        }
        let area = |b: &[f32; 4]| (b[2] - b[0]) * (b[3] - b[1]);
        walls.sort_by(|a, b| area(&b.0).total_cmp(&area(&a.0)));
        let mut copper: Vec<([f32; 4], u32)> = locked_copper(board).iter().map(|(b, s)| (words(b), *s as u32)).collect();
        copper.sort_by(|a, b| area(&b.0).total_cmp(&area(&a.0)));
        walls.extend(copper);
        p.blocks = walls;
        p.spots = (0..np).map(|i| if p.movable[i] && p.trackless.across(i) { p.spots_of(i) } else { Vec::new() }).collect();
        p
    }

    fn spots_of(&self, i: usize) -> Vec<(u32, [f32; 2])> {
        const STEP: f32 = 0.25;
        let mut out = Vec::new();
        for r in (0..4).filter(|r| self.fix_turn[i] < 0 || self.fix_turn[i] as u32 == *r) {
            let (e, h) = (self.ext_of(i, r), self.halo[i]);
            let (lo, hi) = ([self.inner[0] - e[0] - h, self.inner[1] - e[1] - h], [self.inner[2] - e[2] + h, self.inner[3] - e[3] + h]);
            let steps = |k: usize| if hi[k] < lo[k] { 0 } else { ((hi[k] - lo[k]) / STEP) as usize + 1 };
            let pads = &self.pads[i * 4 + r as usize];
            for y in 0..steps(1) {
                for x in 0..steps(0) {
                    let p = [lo[0] + x as f32 * STEP, lo[1] + y as f32 * STEP];
                    if self.trackless.reached(i, pads, p) && self.block_overlap(i, p, r, self.blocks.len()) <= 0.0 {
                        out.push((r, p));
                    }
                }
            }
        }
        out
    }

    /// How many of the `blocks` the GPU weighs: every step of every part looks at all of them, so
    /// no more than double the work of looking at the parts. The legalizer keeps to them all.
    pub fn gpu_blocks(&self) -> usize {
        // A trial (PCB-389): PCBCRAFT_GPLACE_BLOCKS=N weighs more of them, for a board with its copper in the way.
        let most = std::env::var("PCBCRAFT_GPLACE_BLOCKS").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(self.np.max(128));
        self.blocks.len().min(most)
    }

    /// The box of part i turned `code` round its middle: the table's for a quarter turn alone, and
    /// at an angle on top of it the box round the body turned, its corners rounded (as `extq` in
    /// place.wgsl).
    pub fn ext_of(&self, i: usize, code: u32) -> [f32; 4] {
        let e = self.ext[i * 4 + (code & 3) as usize];
        if code >> 2 == 0 {
            return e;
        }
        let a = (turn_deg(code) as f32).to_radians();
        let (s, c) = a.sin_cos();
        let m = [(e[0] + e[2]) * 0.5, (e[1] + e[3]) * 0.5];
        let mc = [m[0] * c + m[1] * s, -m[0] * s + m[1] * c];
        let hf = [(e[2] - e[0]) * 0.5, (e[3] - e[1]) * 0.5];
        let ro = (self.around + self.halo[i]).min(hf[0].min(hf[1]));
        let n = [hf[0] - ro, hf[1] - ro];
        let h = [n[0] * c.abs() + n[1] * s.abs() + ro, n[0] * s.abs() + n[1] * c.abs() + ro];
        [mc[0] - h[0], mc[1] - h[1], mc[0] + h[0], mc[1] + h[1]]
    }

    /// The offset of pin k from its part's middle, the part turned `code` (as `pinq` in place.wgsl).
    pub fn pin_of(&self, k: usize, code: u32) -> [f32; 2] {
        let o = self.pin_off[k * 4 + (code & 3) as usize];
        if code >> 2 == 0 {
            return o;
        }
        let (s, c) = (turn_deg(code) as f32).to_radians().sin_cos();
        [o[0] * c + o[1] * s, -o[0] * s + o[1] * c]
    }

    /// The body (the box without its halo) of part i at p turned r.
    pub fn body_at(&self, i: usize, p: [f32; 2], r: u32) -> [f32; 4] {
        let (e, h) = (self.ext_of(i, r), self.halo[i]);
        [p[0] + e[0] + h, p[1] + e[1] + h, p[0] + e[2] - h, p[1] + e[3] - h]
    }

    /// The sides part i stands on, and its homes, as in `blocks`.
    pub fn sides(&self, i: usize) -> u32 {
        (if self.side[i] == 3 { 3 | INNER as u32 } else { self.side[i] }) | self.homes.get(i).copied().unwrap_or(0)
    }

    /// Overlap (mm²) of part i's body at p turned r with the first `n` blocks.
    pub fn block_overlap(&self, i: usize, p: [f32; 2], r: u32, n: usize) -> f32 {
        let (b, s) = (self.body_at(i, p, r), self.sides(i));
        self.blocks[..n].iter().filter(|k| k.1 & s != 0).map(|(k, _)| (b[2].min(k[2]) - b[0].max(k[0])).max(0.0) * (b[3].min(k[3]) - b[1].max(k[1])).max(0.0)).sum()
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

    /// The board's tables in one buffer for the shader (`S` in place.wgsl): twelve words saying where
    /// each table starts, then the tables, floats as their bits.
    pub fn pack(&self) -> Vec<u32> {
        let mut v = vec![0u32; TABLES];
        let put = |v: &mut Vec<u32>, slot: usize, words: Vec<u32>| {
            v[slot] = v.len() as u32;
            v.extend(words);
        };
        let fl = |a: &[f32]| a.iter().map(|x| x.to_bits()).collect::<Vec<u32>>();
        put(&mut v, 0, self.gpu_boxes().iter().flat_map(|b| fl(b)).collect());
        put(&mut v, 1, (0..self.np).flat_map(|i| [self.sides(i), self.movable[i] as u32, self.part_pins[i][0], self.part_pins[i][1]]).collect());
        put(&mut v, 2, fl(&self.halo));
        put(&mut v, 3, (0..self.npin()).flat_map(|k| [self.pin_part[k], self.pin_net[k]]).collect());
        put(&mut v, 4, self.pin_off.iter().flat_map(|o| fl(o)).collect());
        put(&mut v, 5, self.net_range.iter().flatten().copied().collect());
        put(&mut v, 6, fl(&self.net_w));
        put(&mut v, 7, self.net_pins.clone());
        put(&mut v, 8, self.part_net_range.iter().flatten().copied().collect());
        put(&mut v, 9, self.part_nets.iter().flatten().copied().collect());
        put(&mut v, 10, self.blocks[..self.gpu_blocks()].iter().flat_map(|(b, s)| [b[0].to_bits(), b[1].to_bits(), b[2].to_bits(), b[3].to_bits(), *s]).collect());
        put(&mut v, 11, fl(&self.net_q));
        // A storage buffer may not be empty, and is read in whole words of four.
        while !v.len().is_multiple_of(4) {
            v.push(0);
        }
        v
    }

    /// The tables the GPU's work needs, for another program (pcbcraft-gpu): numbers as the bits of
    /// their words, so that nothing is rounded on the way. The legalizer's part (pads, the blocks
    /// past the GPU's) stays here.
    pub fn to_json(&self) -> Json {
        let f = |a: &mut dyn Iterator<Item = f32>| Json::Arr(a.map(|x| Json::Num(x.to_bits() as f64)).collect());
        let u = |a: &mut dyn Iterator<Item = u32>| Json::Arr(a.map(|x| Json::Num(x as f64)).collect());
        let blocks = &self.blocks[..self.gpu_blocks()];
        Json::obj(vec![
            ("np", self.np.into()),
            ("ease", self.ease.into()),
            ("n_real", self.n_real.into()),
            ("n_quiet", self.n_quiet.into()),
            ("around", (self.around as f64).into()),
            ("aleast", (self.aleast as f64).into()),
            ("movable", u(&mut self.movable.iter().map(|m| *m as u32))),
            ("side", u(&mut self.side.iter().copied())),
            ("homes", u(&mut self.homes.iter().copied())),
            ("halo", f(&mut self.halo.iter().copied())),
            ("ext", f(&mut self.ext.iter().flatten().copied())),
            ("pin_part", u(&mut self.pin_part.iter().copied())),
            ("pin_net", u(&mut self.pin_net.iter().copied())),
            ("pin_off", f(&mut self.pin_off.iter().flatten().copied())),
            ("part_pins", u(&mut self.part_pins.iter().flatten().copied())),
            ("net_pins", u(&mut self.net_pins.iter().copied())),
            ("net_range", u(&mut self.net_range.iter().flatten().copied())),
            ("net_w", f(&mut self.net_w.iter().copied())),
            ("net_q", f(&mut self.net_q.iter().copied())),
            ("part_net_range", u(&mut self.part_net_range.iter().flatten().copied())),
            ("part_nets", u(&mut self.part_nets.iter().flatten().copied())),
            ("inner", f(&mut self.inner.iter().copied())),
            ("sub_range", u(&mut self.sub_range.iter().flatten().copied())),
            ("sub", f(&mut self.sub.iter().flatten().copied())),
            ("edge", u(&mut self.edge.iter().copied())),
            ("fix_turn", u(&mut self.fix_turn.iter().map(|t| (t + 1) as u32))),
            ("blocks", f(&mut blocks.iter().flat_map(|b| b.0))),
            ("block_sides", u(&mut blocks.iter().map(|b| b.1))),
        ])
    }

    pub fn from_json(j: &Json) -> Result<Problem, String> {
        let u = |k: &str| -> Vec<u32> { j.get(k).map(|a| a.as_arr().iter().filter_map(|x| x.as_f64()).map(|x| x as u32).collect()).unwrap_or_default() };
        let f = |k: &str| -> Vec<f32> { u(k).into_iter().map(f32::from_bits).collect() };
        let np = j.get("np").and_then(|v| v.as_f64()).ok_or("a problem says how many parts it has")? as usize;
        // A question that says nothing of the nets' charge factors has 1 for every net.
        let net_q = if j.get("net_q").is_some() { f("net_q") } else { vec![1.0; u("net_range").len() / 2] };
        let p = Problem {
            trackless: Default::default(),
            spots: vec![Vec::new(); np],
            np,
            movable: u("movable").iter().map(|m| *m != 0).collect(),
            side: u("side"),
            halo: f("halo"),
            ext: f("ext").as_chunks::<4>().0.to_vec(),
            start: Vec::new(),
            base_rot: Vec::new(),
            pin_part: u("pin_part"),
            pin_net: u("pin_net"),
            pin_off: f("pin_off").as_chunks::<2>().0.to_vec(),
            part_pins: u("part_pins").as_chunks::<2>().0.to_vec(),
            net_pins: u("net_pins"),
            net_range: u("net_range").as_chunks::<2>().0.to_vec(),
            net_w: f("net_w"),
            net_q,
            part_net_range: u("part_net_range").as_chunks::<2>().0.to_vec(),
            part_nets: u("part_nets").as_chunks::<4>().0.to_vec(),
            inner: *f("inner").as_chunks::<4>().0.first().ok_or("a problem has a room")?,
            refdes: Vec::new(),
            sub_range: u("sub_range").as_chunks::<2>().0.to_vec(),
            sub: f("sub").as_chunks::<4>().0.to_vec(),
            edge: u("edge"),
            fix_turn: u("fix_turn").iter().map(|t| *t as i32 - 1).collect(),
            blocks: f("blocks").as_chunks::<4>().0.iter().copied().zip(u("block_sides")).collect(),
            homes: u("homes"),
            pads: Vec::new(),
            far: Vec::new(),
            ease: j.get("ease").and_then(|v| v.as_f64()).unwrap_or(1.0),
            n_real: j.get("n_real").and_then(|v| v.as_f64()).unwrap_or(0.0) as usize,
            n_quiet: j.get("n_quiet").and_then(|v| v.as_f64()).unwrap_or(0.0) as usize,
            yards: Vec::new(),
            around: j.get("around").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
            aleast: j.get("aleast").and_then(|v| v.as_f64()).unwrap_or(LEAST_TURN as f64) as f32,
        };
        let whole = p.movable.len() == np && p.side.len() == np && p.halo.len() == np && p.ext.len() == 4 * np && p.part_pins.len() == np && p.edge.len() == np && p.net_q.len() == p.net_range.len();
        if whole { Ok(p) } else { Err("a problem whose tables do not fit together".into()) }
    }

    /// The boxes of part i at turn r (its one box, or a macro's several).
    pub fn boxes(&self, i: usize, r: u32) -> Vec<[f32; 4]> {
        let [s, n] = self.sub_range[i];
        if n == 0 {
            vec![self.ext_of(i, r)]
        } else {
            let a = (s + (r & 3) * n) as usize;
            self.sub[a..a + n as usize].to_vec()
        }
    }

    /// Overlap (mm²) of part i at p turned ri with part j at q turned rj.
    pub fn pair_overlap(&self, i: usize, p: [f32; 2], ri: u32, j: usize, q: [f32; 2], rj: u32) -> f32 {
        let mut o = 0.0;
        let (ba, bb) = (self.boxes(i, ri), self.boxes(j, rj));
        for a in &ba {
            for b in &bb {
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
        let e = self.ext_of(i, r);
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
            let a = crate::geom::norm_angle(self.base_rot[i] + 90.0 * (turn[i] & 3) as f64 + turn_deg(turn[i]));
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

/// Where parts may not stand for the outline, as boxes over the cells of a coarse grid inside
/// `inner`: runs along the rows, equal runs of rows below one another made one.
fn outside_of(m: &Mask, inner: &Aabb) -> Vec<Aabb> {
    if inner.is_empty() {
        return Vec::new();
    }
    let step = (inner.w().max(inner.h()) / 200.0).max(0.5);
    let (nx, ny) = ((inner.w() / step).ceil() as usize, (inner.h() / step).ceil() as usize);
    let mut done: Vec<Aabb> = Vec::new();
    let mut open: Vec<(usize, usize, usize)> = Vec::new();
    let cell = |a: usize, b: usize, y0: usize, y1: usize| Aabb {
        lo: Pt::new(inner.lo.x + a as f64 * step, inner.lo.y + y0 as f64 * step),
        hi: Pt::new(inner.lo.x + b as f64 * step, inner.lo.y + y1 as f64 * step),
    };
    for y in 0..=ny {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for x in 0..if y < ny { nx } else { 0 } {
            if m.blocked(Pt::new(inner.lo.x + (x as f64 + 0.5) * step, inner.lo.y + (y as f64 + 0.5) * step)) {
                match runs.last_mut() {
                    Some(r) if r.1 == x => r.1 = x + 1,
                    _ => runs.push((x, x + 1)),
                }
            }
        }
        open.retain(|&(a, b, y0)| {
            let on = runs.contains(&(a, b));
            if !on {
                done.push(cell(a, b, y0, y));
            }
            on
        });
        for (a, b) in runs {
            if !open.iter().any(|o| (o.0, o.1) == (a, b)) {
                open.push((a, b, y));
            }
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::{halo_of, FILL};

    #[test]
    fn the_halo_trial_is_read_as_add_and_fill() {
        assert_eq!(halo_of("-0.125"), Some((-0.125, FILL)));
        assert_eq!(halo_of("0.2,0.7"), Some((0.2, 0.7)));
        assert_eq!(halo_of(" 0 , 1 "), Some((0.0, 1.0)));
        for bad in ["", "x", "0.1,0", "0.1,1.5", "0.1,0.5,3", "inf"] {
            assert_eq!(halo_of(bad), None, "{bad}");
        }
    }
}
