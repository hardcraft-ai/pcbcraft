// SPDX-License-Identifier: Apache-2.0
//! Parts that belong together, as macros: a small part most of whose own nets go to one other
//! part joins that part (a regulator and its capacitors, a relay and its transistor). The GPU
//! could then move a macro as one body, laid out once in its best way.

use pcbcraft::board::{Board, NO_NET};
use pcbcraft::names;

/// A macro: the part the others gather round, and the members (anchor first).
#[derive(Debug, Clone)]
pub struct Macro {
    pub anchor: usize,
    pub members: Vec<usize>,
}

/// Group the board's parts. `share`: how much of a part's own nets must go to the one other part
/// (0.8: more than four in five). A part's own nets leave out ground, supplies and nets of more
/// than `wide` pins (they go everywhere). The engine's ties (a capacitor to the pin it serves, a
/// crystal to its chip) join too. Only parts of at most `max_pins` pins join another; the one
/// they join keeps its own macro, so groups gather round their biggest part.
/// `conn` (0: off): a part of at most `conn_pins` pins also joins the connector that takes the
/// most of its own nets, when that is at least `conn` of them (a level shifter by its connector).
pub fn find(board: &Board, share: f64, wide: usize, max_pins: usize, conn: f64, conn_pins: usize) -> Vec<Macro> {
    let np = board.parts.len();
    let mut pins_on = vec![0usize; board.nets.len()];
    for p in &board.parts {
        for d in &p.pads {
            if d.net != NO_NET {
                pins_on[d.net] += 1;
            }
        }
    }
    let own = |net: usize| {
        let n = board.net_name(net);
        net != NO_NET && pins_on[net] >= 2 && pins_on[net] <= wide && !names::ground(n) && !names::supply(n)
    };
    let movable = |i: usize| !board.parts[i].locked && board.parts[i].pads.iter().any(|d| d.net != NO_NET);
    // Connectors, switches, test points and holes stand where the designer wants them (edges,
    // the hand): they may gather others but join none.
    let fixed_kind = |i: usize| matches!(names::prefix(&board.parts[i].refdes).as_str(), "J" | "P" | "CN" | "X" | "SW" | "S" | "TP" | "H" | "MH" | "BT");
    // Which part each small part joins.
    let mut join: Vec<Option<usize>> = vec![None; np];
    for t in pcbcraft::support::ties(board) {
        if movable(t.part) && movable(t.to) && !fixed_kind(t.part) && board.parts[t.part].pads.len() <= max_pins {
            join[t.part] = Some(t.to);
        }
    }
    for i in 0..np {
        let p = &board.parts[i];
        let small = p.pads.len() <= max_pins;
        if join[i].is_some() || !movable(i) || fixed_kind(i) || !(small || conn > 0.0 && p.pads.len() <= conn_pins) {
            continue;
        }
        let mut nets: Vec<usize> = p.pads.iter().map(|d| d.net).filter(|&n| own(n)).collect();
        nets.sort();
        nets.dedup();
        if nets.is_empty() {
            continue;
        }
        // Per other part, how many of i's own nets reach it.
        let mut reach = vec![0usize; np];
        for &n in &nets {
            let mut seen = vec![false; np];
            for (j, q) in board.parts.iter().enumerate() {
                if j != i && !seen[j] && q.pads.iter().any(|d| d.net == n) {
                    seen[j] = true;
                    reach[j] += 1;
                }
            }
        }
        // A connector first, when the rule is on.
        if conn > 0.0 {
            let bc = (0..np).filter(|&j| movable(j) && fixed_kind(j)).max_by_key(|&j| reach[j]);
            if let Some(j) = bc {
                if reach[j] > 0 && reach[j] as f64 >= conn * nets.len() as f64 {
                    join[i] = Some(j);
                    continue;
                }
            }
        }
        if !small {
            continue;
        }
        // The best: most nets reached, then the most pins (the bigger part is the anchor).
        let best = (0..np).filter(|&j| movable(j)).max_by_key(|&j| (reach[j], board.parts[j].pads.len()));
        if let Some(j) = best {
            if reach[j] as f64 >= share * nets.len() as f64 && reach[j] > 0 {
                join[i] = Some(j);
            }
        }
    }
    // Two that join each other: the one with more pins stays (on a tie the first).
    for i in 0..np {
        if let Some(j) = join[i] {
            if join[j] == Some(i) {
                let keep = if (board.parts[i].pads.len(), std::cmp::Reverse(i)) >= (board.parts[j].pads.len(), std::cmp::Reverse(j)) { i } else { j };
                join[keep] = None;
            }
        }
    }
    // Follow joins to the root (a cap that joins a transistor that joins a relay); a loop of two
    // small parts that join each other ends at the one with more pins.
    let root = |mut i: usize| {
        let mut steps = 0;
        while let Some(j) = join[i] {
            if steps > np {
                break;
            }
            i = j;
            steps += 1;
        }
        i
    };
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for i in 0..np {
        if join[i].is_some() {
            groups.entry(root(i)).or_default().push(i);
        }
    }
    groups
        .into_iter()
        .map(|(a, mut m)| {
            m.retain(|&x| x != a);
            m.insert(0, a);
            Macro { anchor: a, members: m }
        })
        .filter(|m| m.members.len() >= 2)
        .collect()
}

use pcbcraft::geom::{rot, Aabb, Pt};

/// Where a member sits in its anchor's own frame: the offset of its origin and its turn.
#[derive(Debug, Clone)]
pub struct Seat {
    pub part: usize,
    pub anchor: usize,
    pub off: Pt,
    pub rot: f64,
}

fn body_of(p: &pcbcraft::board::Part) -> Aabb {
    if !p.body.is_empty() {
        return p.body;
    }
    let mut b = Aabb::empty();
    for d in &p.pads {
        b.add(d.pos);
    }
    b.grow(0.2)
}

fn moved(b: Aabb, off: Pt, a: f64) -> Aabb {
    let mut o = Aabb::empty();
    for q in [b.lo, b.hi, Pt::new(b.lo.x, b.hi.y), Pt::new(b.hi.x, b.lo.y)] {
        o.add(off + rot(q, a));
    }
    o
}

/// Lay a macro out round its anchor (in the anchor's frame), the biggest members first: each on a
/// 0.25 mm grid in four turns where its pads come nearest the pads already laid on their nets,
/// clear of the anchor by `gap_anchor` and of the others by `gap`, and further by `link_pitch` for
/// each link beyond `free` it has with that part (nets they share, pours left out): room for the
/// tracks between them. Members on the other side of the board are left out (they stay single).
/// How far a member of a locked anchor's macro keeps its courtyard from the board's edge, mm.
const EDGE_KEEP: f64 = 0.5;

pub fn arrange(board: &Board, m: &Macro, gap: f64, gap_anchor: f64, area_w: f64, link_pitch: f64, free: usize) -> Vec<Seat> {
    let a = &board.parts[m.anchor];
    let zones = board.zone_nets();
    let nets_of = |i: usize| -> std::collections::BTreeSet<usize> { board.parts[i].pads.iter().map(|d| d.net).filter(|&n| n != NO_NET && !zones.contains(&n)).collect() };
    let mut owner: Vec<usize> = vec![m.anchor];
    let mut laid: Vec<(Pt, usize)> = a.pads.iter().filter(|d| d.net != NO_NET).map(|d| (d.pos, d.net)).collect();
    let abody = body_of(a);
    let mut boxes: Vec<Aabb> = vec![abody.grow(gap_anchor - gap)];
    // A locked anchor stands where it is: its members must then keep off the other parts that stay
    // (fiducials, mounting holes, locked parts) and inside the board, all in the anchor's frame.
    // A free anchor's macro is moved whole by the placer, which keeps it clear of them.
    let mut fixed: Vec<Aabb> = Vec::new();
    let mut inside: Option<Aabb> = None;
    if a.locked {
        let to_local = |q: Pt| rot(q - a.pos, -a.rot);
        let local = |b: Aabb| {
            let mut o = Aabb::empty();
            for q in [b.lo, b.hi, Pt::new(b.lo.x, b.hi.y), Pt::new(b.hi.x, b.lo.y)] {
                o.add(to_local(q));
            }
            o
        };
        for (j, q) in board.parts.iter().enumerate() {
            let moves = !q.locked && q.pads.iter().any(|d| d.net != NO_NET);
            if j != m.anchor && !m.members.contains(&j) && !moves && q.back == a.back {
                fixed.push(local(q.abs_body()));
            }
        }
        let o = board.bbox();
        if !o.is_empty() {
            inside = Some(local(o.grow(-EDGE_KEEP)));
        }
    }
    let mut order: Vec<usize> = m.members[1..].iter().copied().filter(|&i| board.parts[i].back == a.back).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(board.parts[i].pads.len()));
    let mut seats = Vec::new();
    for i in order {
        let p = &board.parts[i];
        let pb = body_of(p);
        let mine = nets_of(i);
        let extra: Vec<f64> = owner.iter().map(|&j| link_pitch * nets_of(j).intersection(&mine).count().saturating_sub(free) as f64).collect();
        let reach = pb.w().max(pb.h()) + 4.0;
        let mut area = Aabb::empty();
        for b in &boxes {
            area.add(b.lo);
            area.add(b.hi);
        }
        let area = area.grow(reach);
        let mid = p.center_local();
        // The macro's box so far: a member that makes it bigger costs `area_w` per mm².
        let mut hull = Aabb::empty();
        for b in &boxes {
            hull.add(b.lo);
            hull.add(b.hi);
        }
        let hull_area = hull.area();
        let mut best: Option<(f64, Pt, f64)> = None;
        let nx = (area.w() / 0.25) as i32;
        let ny = (area.h() / 0.25) as i32;
        for r in 0..4 {
            let ang = 90.0 * r as f64;
            for gx in 0..=nx {
                for gy in 0..=ny {
                    // The grid places the member's middle; its origin follows.
                    let c = Pt::new(area.lo.x + gx as f64 * 0.25, area.lo.y + gy as f64 * 0.25);
                    let off = c - rot(mid, ang);
                    let bx = moved(pb, off, ang).grow(gap);
                    if boxes.iter().zip(&extra).any(|(b, e)| b.grow(*e).overlap(&bx) > 0.0) {
                        continue;
                    }
                    let body = moved(pb, off, ang);
                    if fixed.iter().any(|f| f.overlap(&body.grow(gap)) > 0.0) || inside.is_some_and(|o| !(o.contains(body.lo) && o.contains(body.hi))) {
                        continue;
                    }
                    let mut grown = hull;
                    grown.add(bx.lo);
                    grown.add(bx.hi);
                    let mut cost = 0.1 * (c.x.abs() + c.y.abs()) + area_w * (grown.area() - hull_area);
                    for d in p.pads.iter().filter(|d| d.net != NO_NET) {
                        let q = off + rot(d.pos, ang);
                        let near = laid.iter().filter(|l| l.1 == d.net).map(|l| (l.0.x - q.x).abs() + (l.0.y - q.y).abs()).fold(f64::MAX, f64::min);
                        if near < f64::MAX {
                            cost += near;
                        }
                    }
                    if best.as_ref().is_none_or(|b| cost < b.0) {
                        best = Some((cost, off, ang));
                    }
                }
            }
        }
        let Some((_, off, ang)) = best else { continue };
        boxes.push(moved(pb, off, ang));
        owner.push(i);
        for d in p.pads.iter().filter(|d| d.net != NO_NET) {
            laid.push((off + rot(d.pos, ang), d.net));
        }
        seats.push(Seat { part: i, anchor: m.anchor, off, rot: ang });
    }
    seats
}

/// The board with each macro as one part: the anchor takes its members' pads and bodies, the
/// members leave the board.
pub fn build(board: &Board, seats: &[Seat]) -> Board {
    let mut b = board.clone();
    for s in seats {
        let p = &board.parts[s.part];
        let a = &mut b.parts[s.anchor];
        for d in &p.pads {
            let mut d = d.clone();
            d.pos = s.off + rot(d.pos, s.rot);
            d.rot += s.rot;
            a.pads.push(d);
        }
        let mb = moved(body_of(p), s.off, s.rot);
        let mut u = body_of(a);
        u.add(mb.lo);
        u.add(mb.hi);
        a.body = u;
        a.hollow = None;
    }
    let gone: std::collections::HashSet<usize> = seats.iter().map(|s| s.part).collect();
    let mut k = 0;
    b.parts.retain(|_| {
        let keep = !gone.contains(&k);
        k += 1;
        keep
    });
    b
}

/// The full board from a placed macro board: every part where the macro board has it, members
/// where their anchor puts them.
pub fn expand(full: &Board, placed: &Board, seats: &[Seat]) -> Board {
    let mut out = full.clone();
    let by_ref: std::collections::HashMap<&str, usize> = placed.parts.iter().enumerate().map(|(i, p)| (p.refdes.as_str(), i)).collect();
    for p in out.parts.iter_mut() {
        if let Some(&j) = by_ref.get(p.refdes.as_str()) {
            p.pos = placed.parts[j].pos;
            p.rot = placed.parts[j].rot;
        }
    }
    for s in seats {
        let a = &placed.parts[by_ref[full.parts[s.anchor].refdes.as_str()]];
        let (pos, ang) = (a.pos + rot(s.off, a.rot), pcbcraft::geom::norm_angle(a.rot + s.rot));
        out.parts[s.part].pos = pos;
        out.parts[s.part].rot = ang;
    }
    out
}

/// How full a macro's box is: its parts' bodies over the box round them all (1 is full).
pub fn fill(board: &Board, built: &Board, anchor: usize) -> (f64, f64) {
    let a = &built.parts.iter().find(|p| p.refdes == board.parts[anchor].refdes).unwrap();
    let total = a.body.area();
    let mut own = body_of(&board.parts[anchor]).area();
    let _ = &mut own;
    (own, total)
}

/// A macro's own copper, routed once in the anchor's frame.
#[derive(Debug, Clone, Default)]
pub struct Copper {
    pub anchor: usize,
    pub tracks: Vec<pcbcraft::board::Track>,
    pub vias: Vec<pcbcraft::board::Via>,
    /// Links among the macro's own pads the router left open.
    pub open: usize,
    pub ms: f64,
}

/// Route a macro's own links once: a small board with only its parts as `arrange` laid them, the
/// edge just round them, routed in full; the copper comes back in the anchor's frame.
pub fn preroute(full: &Board, anchor: usize, seats: &[Seat]) -> Copper {
    use pcbcraft::route::{self, IterStat, RouteParams, Router};
    let t = std::time::Instant::now();
    let c = full.bbox().center();
    let mut b = full.clone();
    b.drop_copper();
    b.tracks.clear();
    b.vias.clear();
    b.zones.clear();
    b.keepouts.clear();
    b.part_edge.clear();
    b.part_apart.clear();
    b.part_out_of.clear();
    let mine: Vec<&Seat> = seats.iter().filter(|s| s.anchor == anchor).collect();
    let mut parts = Vec::new();
    let mut a = full.parts[anchor].clone();
    a.pos = c;
    a.rot = 0.0;
    a.locked = false;
    parts.push(a);
    for s in &mine {
        let mut p = full.parts[s.part].clone();
        p.pos = c + s.off;
        p.rot = s.rot;
        p.locked = false;
        parts.push(p);
    }
    let mut hull = Aabb::empty();
    for p in &parts {
        let bb = p.abs_body();
        hull.add(bb.lo);
        hull.add(bb.hi);
        for d in &p.pads {
            hull.add(p.to_abs(d.pos));
        }
    }
    // Nets that go on beyond the macro (pours left out: they join by their zone). Each gets a
    // stand-in pad just outside the macro's box, nearest its pad, so that the routing leaves it a
    // way out; afterwards the copper of such signal nets is taken away again, leaving the way free
    // for the main routing. Supplies keep theirs (a stub out of the macro).
    let inside: std::collections::HashSet<usize> = std::iter::once(anchor).chain(mine.iter().map(|s| s.part)).collect();
    let zones = full.zone_nets();
    let mut outside_nets: std::collections::HashSet<usize> = Default::default();
    for (j, q) in full.parts.iter().enumerate() {
        if !inside.contains(&j) {
            outside_nets.extend(q.pads.iter().map(|d| d.net).filter(|&n| n != NO_NET));
        }
    }
    let src = parts.iter().flat_map(|p| p.pads.iter()).find(|d| d.kind == pcbcraft::board::PadKind::Smd).cloned();
    let ring = hull.grow(0.6);
    let mut used: Vec<Pt> = Vec::new();
    let mut stand_ins = Vec::new();
    let mut leave: std::collections::HashSet<usize> = Default::default();
    let mut seen: std::collections::HashSet<usize> = Default::default();
    for p in &parts {
        for d in &p.pads {
            let n = d.net;
            if n == NO_NET || zones.contains(&n) || !outside_nets.contains(&n) || !seen.insert(n) {
                continue;
            }
            let nm = full.net_name(n);
            if !names::supply(nm) && !names::ground(nm) {
                leave.insert(n);
            }
            let Some(src) = &src else { continue };
            let q = p.to_abs(d.pos);
            // Slots every 0.5 mm round the ring; the free one nearest the pad.
            let per = 2.0 * (ring.w() + ring.h());
            let k = (per / 0.5) as usize;
            let at = |i: usize| {
                let t = i as f64 * 0.5;
                if t < ring.w() {
                    Pt::new(ring.lo.x + t, ring.lo.y)
                } else if t < ring.w() + ring.h() {
                    Pt::new(ring.hi.x, ring.lo.y + t - ring.w())
                } else if t < 2.0 * ring.w() + ring.h() {
                    Pt::new(ring.hi.x - (t - ring.w() - ring.h()), ring.hi.y)
                } else {
                    Pt::new(ring.lo.x, ring.hi.y - (t - 2.0 * ring.w() - ring.h()))
                }
            };
            let best = (0..k).map(at).filter(|s| used.iter().all(|u| (u.x - s.x).abs() + (u.y - s.y).abs() > 0.45)).min_by(|x, y| ((x.x - q.x).abs() + (x.y - q.y).abs()).total_cmp(&((y.x - q.x).abs() + (y.y - q.y).abs())));
            let Some(slot) = best else { continue };
            used.push(slot);
            let mut sp = full.parts[anchor].clone();
            sp.refdes = format!("ESC{}", stand_ins.len());
            let mut pad = src.clone();
            pad.net = n;
            pad.pos = Pt::new(0.0, 0.0);
            pad.rot = 0.0;
            pad.hx = 0.12;
            pad.hy = 0.12;
            sp.pads = vec![pad];
            sp.pos = slot;
            sp.rot = 0.0;
            sp.locked = true;
            sp.body = Aabb::empty();
            sp.body.add(Pt::new(-0.15, -0.15));
            sp.body.add(Pt::new(0.15, 0.15));
            sp.hollow = None;
            stand_ins.push(sp);
        }
    }
    parts.extend(stand_ins);
    let h = ring.grow(0.6);
    b.edges = vec![(h.lo, Pt::new(h.hi.x, h.lo.y)), (Pt::new(h.hi.x, h.lo.y), h.hi), (h.hi, Pt::new(h.lo.x, h.hi.y)), (Pt::new(h.lo.x, h.hi.y), h.lo)];
    b.parts = parts;
    // Nets with a pour on the board join through it: left out here (their copper would stand
    // alone on the full board).
    let p = RouteParams { rescue_seconds: 2.0, rescue_jobs: 1, skip_nets: zones.clone(), ..Default::default() };
    let _r: Router = route::route(&mut b, &p, &mut |_: &Router, _: &IterStat| true);
    let open = pcbcraft::drc::check(&b).unconnected.len();
    let back = |q: Pt| q - c;
    b.tracks.retain(|t| !leave.contains(&t.net));
    b.vias.retain(|v| !leave.contains(&v.net));
    // The stubs out to the stand-ins: whatever reaches beyond the macro's own box goes.
    let own = hull.grow(0.1);
    b.tracks.retain(|t| own.contains(t.a) && own.contains(t.b));
    b.vias.retain(|v| own.contains(v.pos));
    let tracks = b.tracks.iter().map(|tr| pcbcraft::board::Track { a: back(tr.a), b: back(tr.b), locked: true, ..tr.clone() }).collect();
    let vias = b.vias.iter().map(|v| pcbcraft::board::Via { pos: back(v.pos), locked: true, ..v.clone() }).collect();
    Copper { anchor, tracks, vias, open, ms: t.elapsed().as_secs_f64() * 1000.0 }
}

/// Put the macros' copper on an expanded board, where its anchors stand, locked.
pub fn lay_copper(full: &Board, out: &mut Board, copper: &[Copper]) {
    for cu in copper {
        let refd = &full.parts[cu.anchor].refdes;
        let Some(a) = out.parts.iter().find(|p| &p.refdes == refd) else { continue };
        let (pos, ang) = (a.pos, a.rot);
        let to = |q: Pt| pos + rot(q, ang);
        for tr in &cu.tracks {
            out.tracks.push(pcbcraft::board::Track { a: to(tr.a), b: to(tr.b), ..tr.clone() });
        }
        for v in &cu.vias {
            out.vias.push(pcbcraft::board::Via { pos: to(v.pos), ..v.clone() });
        }
    }
}

/// Make each macro's body on the macro board cover its copper too (tracks with their width,
/// vias), so that the placer keeps other parts off it.
pub fn cover_copper(full: &Board, built: &mut Board, copper: &[Copper]) {
    for cu in copper {
        let refd = &full.parts[cu.anchor].refdes;
        let Some(a) = built.parts.iter_mut().find(|p| &p.refdes == refd) else { continue };
        let mut u = a.body;
        for t in &cu.tracks {
            for q in [t.a, t.b] {
                u.add(q - Pt::new(t.width / 2.0, t.width / 2.0));
                u.add(q + Pt::new(t.width / 2.0, t.width / 2.0));
            }
        }
        for v in &cu.vias {
            u.add(v.pos - Pt::new(v.dia / 2.0, v.dia / 2.0));
            u.add(v.pos + Pt::new(v.dia / 2.0, v.dia / 2.0));
        }
        if std::env::var("GP_MDBG").is_ok() {
            eprintln!("  cover {}: body {:?} -> {:?}", refd, a.body, u);
        }
        a.body = u;
    }
}

/// The macro as boxes for the placer ("tetris"): the anchor's body and each member's, each with
/// the room its own pins want, and its copper merged into few boxes. `room` as for the placer.
pub fn shape(full: &Board, anchor: usize, seats: &[Seat], copper: &[Copper], room: f64) -> crate::problem::Shape {
    use crate::problem::{PIN_SPACE, SPACING};
    let halo = |p: &pcbcraft::board::Part| SPACING / 2.0 + room * PIN_SPACE * (p.pads.len() as f64).sqrt();
    let a = &full.parts[anchor];
    let mut boxes: Vec<(Aabb, f64)> = vec![(body_of(a), halo(a))];
    let mine: Vec<&Seat> = seats.iter().filter(|s| s.anchor == anchor).collect();
    for s in &mine {
        let p = &full.parts[s.part];
        boxes.push((moved(body_of(p), s.off, s.rot), halo(p)));
    }
    let bodies = boxes.len();
    // Copper: boxes of tracks and vias not already inside a body, then merged two at a time where
    // the union wastes least, down to `bodies + 4` boxes or none left to merge.
    let mut cu: Vec<Aabb> = Vec::new();
    if let Some(c) = copper.iter().find(|c| c.anchor == anchor) {
        for t in &c.tracks {
            let mut b = Aabb::empty();
            b.add(t.a);
            b.add(t.b);
            cu.push(b.grow(t.width / 2.0));
        }
        for v in &c.vias {
            let mut b = Aabb::empty();
            b.add(v.pos);
            cu.push(b.grow(v.dia / 2.0));
        }
    }
    let inside = |c: &Aabb, b: &Aabb| c.lo.x >= b.lo.x - 0.05 && c.lo.y >= b.lo.y - 0.05 && c.hi.x <= b.hi.x + 0.05 && c.hi.y <= b.hi.y + 0.05;
    cu.retain(|c| !boxes.iter().any(|(b, _)| inside(c, b)));
    let union = |a: &Aabb, b: &Aabb| {
        let mut u = *a;
        u.add(b.lo);
        u.add(b.hi);
        u
    };
    while cu.len() > 4 {
        let mut best = (f64::MAX, 0, 0);
        for i in 0..cu.len() {
            for j in i + 1..cu.len() {
                let w = union(&cu[i], &cu[j]).area() - cu[i].area() - cu[j].area() + cu[i].overlap(&cu[j]);
                if w < best.0 {
                    best = (w, i, j);
                }
            }
        }
        let (_, i, j) = best;
        let u = union(&cu[i], &cu[j]);
        cu.swap_remove(j);
        cu[i] = u;
    }
    boxes.extend(cu.into_iter().map(|c| (c, SPACING / 2.0)));
    let edge = boxes.iter().map(|b| b.1).fold(0.0, f64::max);
    let _ = bodies;
    crate::problem::Shape { boxes, halo: edge }
}

/// Whether a part's pins stand so close (0.45 mm or less) that they want vias in their pads: such a
/// macro is not routed beforehand (its fan-out is the main router's business, with the board's
/// rules round it).
pub fn fine_pitch(p: &pcbcraft::board::Part) -> bool {
    let pads: Vec<Pt> = p.pads.iter().filter(|d| d.net != NO_NET).map(|d| d.pos).collect();
    for a in 0..pads.len() {
        for b in a + 1..pads.len() {
            let d = (pads[a].x - pads[b].x).abs().max((pads[a].y - pads[b].y).abs());
            if d > 1e-3 && d <= 0.45 {
                return true;
            }
        }
    }
    false
}
