// SPDX-License-Identifier: Apache-2.0
//! Areas no track may enter, though parts may stand there: the gap between a high-voltage side and
//! the rest, the ground kept clear by an antenna. A part may bridge such an area, but a pad inside
//! it can be reached by nothing and its net stays open whatever the router does. On one board of
//! people the placement on the GPU put 53 pads there, and those were all the nets left open (PCB-518).

use super::homes::Cells;
use crate::board::{AbsPad, Board, PadKind, Part, NO_NET};
use crate::geom::{point_in_poly, Aabb, Pt, RBox};
use crate::place::Mask;

/// The sides of a wall, and of the pads it is closed to: surface pads of the front and of the back,
/// and pads through the board, which every layer must be closed to.
const FRONT: u32 = 1;
const BACK: u32 = 2;
const THROUGH: u32 = 4;
/// Parts that fill more of what is left than this do not fit there: nothing is closed then.
const FULL: f64 = 0.7;

/// The islands the areas cut the board into, each a bit of its own from this one on.
const ISLAND: u32 = 8;
/// So many islands at the most, the largest first.
const ISLANDS: usize = 8;

/// What is closed to pads, as boxes with the pads they are closed to: by their side, and by the
/// island their net lies on.
#[derive(Clone, Debug, Default)]
pub struct Trackless {
    pub walls: Vec<(Aabb, u32)>,
    /// Per part and pad, the bits of the walls that are closed to it.
    pads: Vec<Vec<u32>>,
    /// Per part, the same for its body: 0 for a part that can bridge the narrowest of the areas,
    /// whose pads alone keep out.
    bodies: Vec<u32>,
    /// The cells of the board, with the bits of the pads each is closed to.
    cells: Option<(Cells, Vec<u32>)>,
}

fn all_layers(b: &Board) -> u32 {
    ((1u64 << b.layers.len()) - 1) as u32
}

/// Whether nothing can reach a pad with its middle at `p` on any of `layers`.
fn closed(b: &Board, p: Pt, layers: u32) -> bool {
    let shut = b.keepouts.iter().filter(|k| k.no_tracks && k.layers & layers != 0 && point_in_poly(p, &k.poly)).fold(0, |m, k| m | k.layers);
    layers != 0 && layers & !shut == 0
}

/// The least extent of a polygon across any of its edges.
fn width(poly: &[Pt]) -> f64 {
    (0..poly.len())
        .filter_map(|i| {
            let d = poly[(i + 1) % poly.len()] - poly[i];
            let l = d.x.hypot(d.y);
            (l > 1e-6).then(|| {
                let (lo, hi) = poly.iter().map(|q| (q.x * d.y - q.y * d.x) / l).fold((f64::MAX, f64::MIN), |m, v| (m.0.min(v), m.1.max(v)));
                hi - lo
            })
        })
        .fold(f64::MAX, f64::min)
}

/// The board in cells: what each is closed to, and the island it belongs to (0 for none).
struct Map {
    g: Cells,
    shut: Vec<u32>,
    island: Vec<usize>,
    /// Cells per island, from island 1 on; the largest first.
    size: Vec<usize>,
}

impl Map {
    fn of(b: &Board) -> Option<Map> {
        let areas: Vec<(&crate::board::Keepout, Aabb)> =
            b.keepouts.iter().filter(|k| k.no_tracks && k.poly.len() >= 3).map(|k| (k, k.poly.iter().fold(Aabb::empty(), |mut b, q| { b.add(*q); b }))).collect();
        if areas.is_empty() || b.edges.is_empty() {
            return None;
        }
        let bb = b.bbox();
        let g = Cells::over(bb, (bb.w().max(bb.h()) / 800.0).clamp(0.2, 0.5));
        let (every, last) = (all_layers(b), b.layers.len() - 1);
        let mask = (b.edges.len() > 4).then(|| Mask::build(&b.edges, bb, 0.0));
        let shut: Vec<u32> = (0..g.len())
            .map(|c| {
                let p = g.at(c);
                let m = areas.iter().filter(|(k, a)| a.contains(p) && point_in_poly(p, &k.poly)).fold(0, |m, (k, _)| m | k.layers);
                ((m & 1) * FRONT) | ((m >> last & 1) * BACK) | if m & every == every { THROUGH } else { 0 }
            })
            .collect();
        // The islands: what is joined side by side without crossing an area closed on every layer.
        let mut island: Vec<usize> = (0..g.len()).map(|c| if shut[c] & THROUGH != 0 || mask.as_ref().is_some_and(|m| m.blocked(g.at(c))) { usize::MAX } else { 0 }).collect();
        let mut size = Vec::new();
        for c in 0..g.len() {
            if island[c] != 0 {
                continue;
            }
            size.push(0);
            let n = size.len();
            island[c] = n;
            let mut todo = vec![c];
            while let Some(u) = todo.pop() {
                size[n - 1] += 1;
                for v in g.beside(u).into_iter().flatten().filter(|v| island[*v] == 0).collect::<Vec<_>>() {
                    if island[v] == 0 {
                        island[v] = n;
                        todo.push(v);
                    }
                }
            }
        }
        let mut order: Vec<usize> = (1..=size.len()).collect();
        order.sort_by_key(|n| std::cmp::Reverse(size[n - 1]));
        let mut new = vec![0; size.len() + 1];
        for (k, n) in order.iter().enumerate() {
            new[*n] = k + 1;
        }
        for n in island.iter_mut() {
            *n = if *n == usize::MAX { 0 } else { new[*n] };
        }
        size.sort_by(|a, b| b.cmp(a));
        Some(Map { g, shut, island, size })
    }

    fn island_at(&self, p: Pt) -> usize {
        self.g.cell(p).map_or(0, |c| self.island[c])
    }
}

/// How many pads with a net no track can reach: those in an area closed to tracks, and those cut
/// off from the most of their net's pads by such areas.
pub fn unreached(b: &Board) -> usize {
    let Some(m) = Map::of(b) else { return 0 };
    let pads = b.abs_pads();
    let mut on: std::collections::HashMap<usize, Vec<usize>> = Default::default();
    let mut n = 0;
    for a in pads.iter().filter(|a: &&AbsPad| a.net != NO_NET) {
        if closed(b, a.shape.c, a.layers & all_layers(b)) {
            n += 1;
        } else {
            let at = m.island_at(a.shape.c);
            if at != 0 {
                let v = on.entry(a.net).or_insert_with(|| vec![0; m.size.len() + 1]);
                v[at] += 1;
            }
        }
    }
    n + on.values().map(|v| v.iter().sum::<usize>() - v.iter().max().unwrap_or(&0)).sum::<usize>()
}

impl Trackless {
    /// The areas of the board; none where the parts that move (`moves`) have no room beside them.
    pub fn of(b: &Board, moves: &dyn Fn(usize) -> bool) -> Trackless {
        let Some(m) = Map::of(b) else { return Trackless::default() };
        let g = &m.g;
        let area = |i: usize| b.parts[i].body.area();
        let movable: Vec<usize> = (0..b.parts.len()).filter(|i| moves(*i)).collect();
        let open = g.area(&m.shut.iter().map(|s| *s == 0).collect::<Vec<_>>());
        if movable.iter().map(|i| area(*i)).sum::<f64>() > FULL * open {
            return Trackless::default();
        }
        let narrow = b.keepouts.iter().filter(|k| k.no_tracks && k.poly.len() >= 3).map(|k| width(&k.poly)).fold(f64::MAX, f64::min);
        let bridge: Vec<bool> = b.parts.iter().map(|p| bridges(p, narrow)).collect();
        let mut home = if m.size.len() > 1 { net_islands(b, &m, &movable, &bridge) } else { vec![0; b.nets.len()] };
        // An island must have room for the parts whose nets lie there, or it is no home.
        let of_part = |i: usize, home: &[usize]| {
            let mut v: Vec<usize> = b.parts[i].pads.iter().filter(|d| d.net != NO_NET).map(|d| home[d.net]).filter(|h| *h != 0).collect();
            v.sort();
            v.dedup();
            v
        };
        for k in 1..=m.size.len() {
            let need: f64 = movable.iter().filter(|i| !bridge[**i] && of_part(**i, &home) == [k]).map(|i| area(*i)).sum();
            if k > ISLANDS || need > FULL * g.area(&m.island.iter().map(|n| *n == k).collect::<Vec<_>>()) {
                home.iter_mut().filter(|h| **h == k).for_each(|h| *h = 0);
            }
        }
        let bit = |h: usize| if h == 0 { 0 } else { ISLAND << (h - 1) };
        let mut t = Trackless::default();
        let mut used = 0;
        for (i, p) in b.parts.iter().enumerate() {
            let pads: Vec<u32> = p.pads.iter().map(|d| if d.net == NO_NET { 0 } else { pad_bit(d.kind == PadKind::Smd, p.back) | bit(home[d.net]) }).collect();
            let mut body = if bridge[i] { 0 } else { pads.iter().fold(0, |m, b| m | b) };
            // Pads that belong on two islands, too near each other to reach both: free of them.
            if of_part(i, &home).len() > 1 {
                body &= ISLAND - 1;
            }
            if moves(i) {
                used |= pads.iter().fold(body, |m, b| m | b);
            }
            t.pads.push(pads);
            t.bodies.push(body);
        }
        t.cells = Some((g.clone(), (0..g.len()).map(|c| m.shut[c] | (1..=m.size.len().min(ISLANDS)).filter(|k| m.island[c] != *k).fold(0, |b, k| b | bit(k))).collect()));
        let off = |keep: &dyn Fn(usize) -> bool| g.boxes_off(&(0..g.len()).map(keep).collect::<Vec<_>>());
        for s in (1..ISLAND).filter(|s| m.shut.contains(s)) {
            t.walls.extend(off(&|c| m.shut[c] != s).into_iter().map(|b| (b, s)));
        }
        for k in (1..=m.size.len().min(ISLANDS)).filter(|k| used & bit(*k) != 0) {
            t.walls.extend(off(&|c| m.island[c] == k).into_iter().map(|b| (b, bit(k))));
        }
        t
    }

    /// The bits of the walls the body of part `i` keeps out of.
    pub fn body_bits(&self, i: usize) -> u32 {
        self.bodies.get(i).copied().unwrap_or(0)
    }

    /// The walls the body of part `i` keeps out of.
    pub fn walls_of(&self, i: usize) -> impl Iterator<Item = Aabb> + '_ {
        let bits = self.body_bits(i);
        self.walls.iter().filter(move |w| w.1 & bits != 0).map(|w| w.0)
    }

    /// What a person is told, when the board has such areas.
    pub fn note(&self, names: &[String]) -> Option<String> {
        let v: Vec<&str> = (0..self.pads.len()).filter(|i| self.across(*i)).map(|i| names[i].as_str()).collect();
        (!self.walls.is_empty()).then(|| {
            let bridge = if v.is_empty() { String::new() } else { format!("; {} stand(s) across, each row of pads on its side", v.join(" ")) };
            format!("areas no track may enter: pads are kept out of them, and the parts of a net on one side{bridge}")
        })
    }

    /// Whether part `i` has pads on more than one island: few spots and one way round fit it.
    pub fn across(&self, i: usize) -> bool {
        self.pads.get(i).is_some_and(|v| {
            let on: Vec<u32> = v.iter().map(|b| b & !(ISLAND - 1)).filter(|b| *b != 0).collect();
            on.iter().any(|b| *b != on[0])
        })
    }

    /// Whether no pad of part `i` stands where it is closed to it, the cells under each looked at.
    pub fn reached(&self, i: usize, pads: &[([f32; 4], u32)], p: [f32; 2]) -> bool {
        let Some((g, closed)) = &self.cells else { return true };
        pads.iter().zip(&self.pads[i]).filter(|(_, s)| **s != 0).all(|((q, _), s)| {
            let q = core(q, p);
            g.under(&q).is_some_and(|mut v| v.all(|c| closed[c] & s == 0))
        })
    }

    /// Whether one of the pads of part `i` (as boxes round its middle) would stand in a wall that
    /// is closed to it, the part's middle at `p`.
    pub fn meets(&self, i: usize, pads: &[([f32; 4], u32)], p: [f32; 2]) -> bool {
        self.pads.get(i).is_some_and(|bits| {
            pads.iter().zip(bits).filter(|(_, s)| **s != 0).any(|((q, _), s)| {
                let q = core(q, p);
                self.walls.iter().any(|(w, on)| on & s != 0 && q.lo.x < w.hi.x && w.lo.x < q.hi.x && q.lo.y < w.hi.y && w.lo.y < q.hi.y)
            })
        })
    }
}

/// The island each net belongs on (0: any). The pads that stay say it, and a part that cannot
/// bridge the areas has all its nets on one: what hangs together by such parts goes together. A
/// group no pad that stays holds goes where the most of its pads stand now.
fn net_islands(b: &Board, m: &Map, movable: &[usize], bridge: &[bool]) -> Vec<usize> {
    let none = m.size.len() + 1;
    let stays: std::collections::HashSet<usize> = (0..b.parts.len()).filter(|i| !movable.contains(i)).collect();
    let mut held = vec![vec![0usize; none]; b.nets.len()];
    let mut stand = held.clone();
    for a in b.abs_pads().iter().filter(|a| a.net != NO_NET) {
        let at = m.island_at(a.shape.c);
        if at != 0 {
            (if stays.contains(&a.part) { &mut held } else { &mut stand })[a.net][at] += 1;
        }
    }
    let islands = |v: &[usize]| v.iter().filter(|n| **n > 0).count();
    // A net held on two islands is joined some other way (a cable, another board): it says nothing.
    let split: Vec<bool> = held.iter().map(|v| islands(v) > 1).collect();
    let mut up: Vec<usize> = (0..b.nets.len()).collect();
    fn root(up: &mut [usize], mut n: usize) -> usize {
        while up[n] != n {
            up[n] = up[up[n]];
            n = up[n];
        }
        n
    }
    for &i in movable.iter().filter(|i| !bridge[**i]) {
        let nets: Vec<usize> = b.parts[i].pads.iter().map(|d| d.net).filter(|n| *n != NO_NET && !split[*n]).collect();
        for w in nets.windows(2) {
            let (x, y) = (root(&mut up, w[0]), root(&mut up, w[1]));
            up[x] = y;
        }
    }
    let mut group = vec![(vec![0usize; none], vec![0usize; none]); b.nets.len()];
    for n in (0..b.nets.len()).filter(|n| !split[*n]) {
        let r = root(&mut up, n);
        for k in 0..none {
            group[r].0[k] += held[n][k];
            group[r].1[k] += stand[n][k];
        }
    }
    let most = |v: &[usize]| (1..none).rev().max_by_key(|k| v[*k]).filter(|k| v[*k] > 0).unwrap_or(0);
    (0..b.nets.len())
        .map(|n| {
            if split[n] {
                return 0;
            }
            let (held, stand) = &group[root(&mut up, n)];
            match islands(held) {
                0 => most(stand),
                1 => most(held),
                // Held on two islands through a part that cannot reach both: the net's own say.
                _ => 0,
            }
        })
        .collect()
}

/// The middle half of a pad, its part at `p`: with that free a track reaches it, though its end may
/// lie over the edge of an area.
fn core(q: &[f32; 4], p: [f32; 2]) -> Aabb {
    let (c, h) = ([(q[0] + q[2]) / 2.0 + p[0], (q[1] + q[3]) / 2.0 + p[1]], [(q[2] - q[0]) / 4.0, (q[3] - q[1]) / 4.0]);
    Aabb { lo: Pt::new((c[0] - h[0]) as f64, (c[1] - h[1]) as f64), hi: Pt::new((c[0] + h[0]) as f64, (c[1] + h[1]) as f64) }
}

/// The boxes a polygon is made of: itself where it is an upright rectangle, and otherwise rows of
/// boxes that cover it, for the box round a slanting one closes far more than the area.
pub fn boxes_of(poly: &[Pt]) -> Vec<Aabb> {
    let bb = poly.iter().fold(Aabb::empty(), |mut b, q| { b.add(*q); b });
    let twice: f64 = (0..poly.len()).map(|i| { let (a, b) = (poly[i], poly[(i + 1) % poly.len()]); a.x * b.y - b.x * a.y }).sum();
    if twice.abs() / 2.0 >= 0.98 * bb.area() {
        return vec![bb];
    }
    let g = Cells::over(bb, (bb.w().max(bb.h()) / 60.0).max(0.25));
    g.boxes_off(&(0..g.len()).map(|c| !point_in_poly(g.at(c), poly)).collect::<Vec<_>>())
}

/// Whether the pads of a part leave a gap at least `narrow` mm wide between them.
fn bridges(p: &Part, narrow: f64) -> bool {
    [|q: Pt| q.x, |q: Pt| q.y].iter().any(|along| {
        let mut v: Vec<(f64, f64)> = p.pads.iter().filter(|d| d.net != NO_NET).map(|d| RBox { c: d.pos, hx: d.hx, hy: d.hy, r: d.r, rot: d.rot }.aabb()).map(|a| (along(a.lo), along(a.hi))).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut end = f64::MAX;
        v.iter().any(|(lo, hi)| {
            let wide = lo - end >= narrow;
            end = if end == f64::MAX { *hi } else { end.max(*hi) };
            wide
        })
    })
}

/// The wall bit of a pad: of a surface pad its side, of any other all layers.
fn pad_bit(surface: bool, back: bool) -> u32 {
    match (surface, back) {
        (false, _) => THROUGH,
        (true, false) => FRONT,
        (true, true) => BACK,
    }
}
