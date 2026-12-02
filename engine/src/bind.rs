// SPDX-License-Identifier: Apache-2.0
//! Small parts that belong to one pin of a chip: a decoupling capacitor to the supply pin it is
//! drawn at, a crystal to its two pins, a pull-up or a series resistor to the pin whose line it
//! carries. Placing keeps each beside its pin; the check tells how far each stands from it.
//!
//! Only resistors, capacitors, inductors, ferrites and crystals are bound unless the symbol says.
//! Which pin a part belongs to, best first: a field on its symbol (`PCBCraft_pin`, "U1.12"); for
//! a capacitor between a supply and ground, the supply pin of a chip of its sheet drawn nearest
//! to it in the schematic, or without a schematic the supply pins of that chip in turn; for any
//! other small part, a pad whose net has exactly one chip pin on it.

use crate::board::{Board, NO_NET};
use crate::geom::Pt;
use crate::sexpr::Sx;
use std::collections::HashMap;
use std::path::Path;

/// A pad of a small part and the chip pin it belongs to, as indices into the board's parts and
/// their pads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bind {
    pub part: usize,
    pub pad: usize,
    pub owner: usize,
    pub pin: usize,
}

/// Where the schematic draws the pins of each symbol: by sheet instance and reference, the pin
/// numbers with their places and the file they are drawn in.
#[derive(Default, Debug)]
pub struct Drawn {
    pins: HashMap<(String, String), Vec<DrawnPin>>,
}

/// A pin as drawn: its number, its place on the sheet, and which schematic file the sheet is.
type DrawnPin = (String, Pt, usize);

impl Drawn {
    pub fn is_empty(&self) -> bool {
        self.pins.is_empty()
    }

    fn of(&self, path: &str, refdes: &str) -> &[DrawnPin] {
        self.pins.get(&(path.to_string(), refdes.to_string())).map_or(&[], |v| v.as_slice())
    }
}

/// The sheet instance a footprint's symbol stands in: its path without the symbol's own part.
fn sheet_of(path: &str) -> &str {
    path.rfind('/').map_or("", |i| &path[..i])
}

/// A schematic instance path without the root sheet it starts with, as the board writes it.
fn norm(path: &str) -> String {
    let rest: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).skip(1).collect();
    if rest.is_empty() {
        String::new()
    } else {
        format!("/{}", rest.join("/"))
    }
}

/// Read the schematics of a project folder, and the folders one level down.
pub fn read_schematics(dir: &Path) -> Drawn {
    let mut files = Vec::new();
    let look = |d: &Path, deeper: bool, files: &mut Vec<std::path::PathBuf>| {
        let Ok(rd) = std::fs::read_dir(d) else { return Vec::new() };
        let mut subs = Vec::new();
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "kicad_sch") {
                files.push(p);
            } else if deeper && p.is_dir() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                subs.push(p);
            }
        }
        subs
    };
    for sub in look(dir, true, &mut files) {
        look(&sub, false, &mut files);
    }
    files.sort();
    let mut drawn = Drawn::default();
    for (fi, f) in files.iter().enumerate() {
        if let Some(root) = std::fs::read_to_string(f).ok().and_then(|t| Sx::parse(&t).ok()) {
            read_sheet(&root, fi, &mut drawn);
        }
    }
    drawn
}

fn read_sheet(root: &Sx, file: usize, drawn: &mut Drawn) {
    // The library symbols the sheet uses: their pins by unit (0: every unit), in the symbol's own
    // frame, y up.
    let mut lib: HashMap<&str, Vec<(u32, String, Pt)>> = HashMap::new();
    if let Some(ls) = root.child("lib_symbols") {
        for sym in ls.children("symbol") {
            let Some(name) = sym.text(1) else { continue };
            let mut pins = Vec::new();
            let mut take = |s: &Sx, unit: u32| {
                for pin in s.children("pin") {
                    let (Some(at), Some(num)) = (pin.child("at"), pin.child("number").and_then(|n| n.text(1))) else { continue };
                    pins.push((unit, num.to_string(), Pt::new(at.f64(1).unwrap_or(0.0), at.f64(2).unwrap_or(0.0))));
                }
            };
            take(sym, 0);
            for unit in sym.children("symbol") {
                // Sub-symbols are named <name>_<unit>_<style>.
                let u = unit.text(1).and_then(|n| n.rsplit('_').nth(1)).and_then(|u| u.parse().ok()).unwrap_or(0);
                take(unit, u);
            }
            lib.insert(name, pins);
        }
    }
    for sym in root.children("symbol") {
        let (Some(id), Some(at)) = (sym.child("lib_id").and_then(|c| c.text(1)), sym.child("at")) else { continue };
        let Some(pins) = lib.get(id) else { continue };
        let (x, y, r) = (at.f64(1).unwrap_or(0.0), at.f64(2).unwrap_or(0.0), at.f64(3).unwrap_or(0.0));
        let unit = sym.child("unit").and_then(|u| u.f64(1)).unwrap_or(1.0) as u32;
        let mirror = sym.child("mirror").and_then(|m| m.text(1)).unwrap_or("");
        let (s, c) = r.to_radians().sin_cos();
        let placed: Vec<DrawnPin> = pins
            .iter()
            .filter(|(u, _, _)| *u == 0 || *u == unit)
            .map(|(_, num, p)| {
                // The sheet's y runs down, the library's up; a turn is counter-clockwise on the sheet.
                let (px, py) = (p.x, -p.y);
                let (mut dx, mut dy) = (px * c + py * s, -px * s + py * c);
                match mirror {
                    "x" => dy = -dy,
                    "y" => dx = -dx,
                    _ => {}
                }
                (num.clone(), Pt::new(x + dx, y + dy), file)
            })
            .collect();
        for inst in sym.children("instances").flat_map(|i| i.children("project")).flat_map(|p| p.children("path")) {
            let (Some(path), Some(refdes)) = (inst.text(1), inst.child("reference").and_then(|r| r.text(1))) else { continue };
            drawn.pins.entry((norm(path), refdes.to_string())).or_default().extend(placed.iter().cloned());
        }
    }
}

/// A net that carries power: one of the nets with a plane, one named like a supply or ground, or
/// one with many pads.
fn power_nets(board: &Board, planes: &[usize], pads_on: &[usize]) -> Vec<bool> {
    (0..board.nets.len())
        .map(|n| {
            let name = board.nets[n].to_ascii_uppercase();
            let named = ["GND", "VSS", "VCC", "VDD", "VBAT", "VIN", "AGND", "DGND"].iter().any(|k| name.trim_start_matches('/').starts_with(k)) || name.starts_with('+') || name.contains("V3") || name.contains("V8") || name.contains("V5");
            n != NO_NET && (planes.contains(&n) || named || pads_on[n] >= 8)
        })
        .collect()
}

/// A pin name for sorting: its letters, then its number ("A10" after "A9").
fn natural(name: &str) -> (String, u64) {
    let cut = name.find(|c: char| c.is_ascii_digit()).unwrap_or(name.len());
    (name[..cut].to_string(), name[cut..].parse().unwrap_or(0))
}

fn is_ground(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    n.contains("GND") || n.contains("VSS") || n == "0V"
}

/// Every pad of a small part that belongs to a chip pin. `planes` are the nets with a plane
/// (they count as power); `drawn` is the schematic, when there is one.
pub fn find(board: &Board, drawn: Option<&Drawn>, planes: &[usize]) -> Vec<Bind> {
    let mut pads_on = vec![0usize; board.nets.len()];
    for part in &board.parts {
        for pad in part.pads.iter().filter(|p| p.net != NO_NET) {
            pads_on[pad.net] += 1;
        }
    }
    let power = power_nets(board, planes, &pads_on);
    let net_pads = |i: usize| board.parts[i].pads.iter().filter(|p| p.net != NO_NET).count();
    let owner = |i: usize| net_pads(i) >= 5 && !crate::place::is_small(&board.parts[i]);
    // Parts that serve a pin: resistors, capacitors, inductors, ferrites, crystals. A connector or
    // a jumper of few pads is a part of its own.
    let kind = |i: usize| {
        let r = board.parts[i].refdes.trim_end_matches(|c: char| c.is_ascii_digit());
        ["R", "C", "L", "FB", "Y", "X", "RN", "CN"].contains(&r)
    };
    let small = |i: usize| (2..=4).contains(&net_pads(i)) && !owner(i) && board.parts[i].body.area() <= 40.0;
    // Chip pins per net.
    let mut pins_on: Vec<Vec<(usize, usize)>> = vec![Vec::new(); board.nets.len()];
    for (i, part) in board.parts.iter().enumerate().filter(|(i, _)| owner(*i)) {
        for (k, pad) in part.pads.iter().enumerate().filter(|(_, p)| p.net != NO_NET) {
            pins_on[pad.net].push((i, k));
        }
    }
    let mut binds = Vec::new();
    // Supply pins already given a capacitor, for handing them out in turn.
    let mut handed: HashMap<(usize, usize), usize> = HashMap::new();
    for i in (0..board.parts.len()).filter(|&i| small(i)) {
        let part = &board.parts[i];
        // Said on the symbol.
        if let Some((_, v)) = part.fields.iter().find(|(k, _)| k.eq_ignore_ascii_case("PCBCraft_pin")) {
            if let Some((r, pin)) = v.trim().split_once('.') {
                if let Some(o) = board.parts.iter().position(|p| p.refdes == r) {
                    if let Some(k) = board.parts[o].pads.iter().position(|p| p.name == pin) {
                        let net = board.parts[o].pads[k].net;
                        let pad = part.pads.iter().position(|p| p.net == net && net != NO_NET).unwrap_or(0);
                        binds.push(Bind { part: i, pad, owner: o, pin: k });
                        continue;
                    }
                }
            }
        }
        if !kind(i) {
            continue;
        }
        let mut nets: Vec<usize> = part.pads.iter().map(|p| p.net).filter(|&n| n != NO_NET).collect();
        nets.sort();
        nets.dedup();
        if nets.len() == 2 && nets.iter().all(|&n| power[n]) {
            // A capacitor between a supply and ground belongs to a supply pin.
            let g = if is_ground(&board.nets[nets[0]]) || (!is_ground(&board.nets[nets[1]]) && pads_on[nets[0]] > pads_on[nets[1]]) { 0 } else { 1 };
            let supply = nets[1 - g];
            if is_ground(&board.nets[supply]) {
                continue;
            }
            let Some(pad) = part.pads.iter().position(|p| p.net == supply) else { continue };
            if let Some(b) = drawn.and_then(|d| nearest_drawn(board, d, i, pad, &pins_on[supply])) {
                binds.push(b);
                continue;
            }
            // Without a schematic: a chip of the same sheet, its supply pins in turn.
            let mut chips: Vec<usize> = pins_on[supply].iter().map(|&(o, _)| o).filter(|&o| board.parts[o].sheet == part.sheet).collect();
            chips.dedup();
            let Some(&o) = chips.iter().max_by_key(|&&o| pins_on[supply].iter().filter(|p| p.0 == o).count()) else { continue };
            let mut mine: Vec<usize> = pins_on[supply].iter().filter(|p| p.0 == o).map(|p| p.1).collect();
            mine.sort_by(|&a, &b| natural(&board.parts[o].pads[a].name).cmp(&natural(&board.parts[o].pads[b].name)));
            let n = handed.entry((o, supply)).or_insert(0);
            binds.push(Bind { part: i, pad, owner: o, pin: mine[*n % mine.len()] });
            *n += 1;
            continue;
        }
        // A line that runs to a single chip pin.
        for (pad, p) in part.pads.iter().enumerate() {
            if p.net == NO_NET || power[p.net] || pins_on[p.net].len() != 1 || binds.iter().any(|b: &Bind| b.part == i && b.pad == pad) {
                continue;
            }
            let (o, k) = pins_on[p.net][0];
            binds.push(Bind { part: i, pad, owner: o, pin: k });
        }
    }
    binds
}

/// The bindings of a board read from `file`, with the schematics that stand beside it.
pub fn for_file(board: &Board, file: &Path, planes: &[usize]) -> Vec<Bind> {
    let drawn = file.parent().map(read_schematics).unwrap_or_default();
    find(board, (!drawn.is_empty()).then_some(&drawn), planes)
}

/// The chip pin on the net drawn nearest to the part's pin, among the chips of the part's sheet.
fn nearest_drawn(board: &Board, d: &Drawn, i: usize, pad: usize, pins: &[(usize, usize)]) -> Option<Bind> {
    let part = &board.parts[i];
    let sheet = sheet_of(&part.path);
    let mine = d.of(sheet, &part.refdes);
    let (_, at, file) = mine.iter().find(|(num, _, _)| *num == part.pads[pad].name).or(mine.first())?;
    let mut best: Option<(f64, Bind)> = None;
    for &(o, k) in pins {
        let chip = &board.parts[o];
        if sheet_of(&chip.path) != sheet {
            continue;
        }
        for (num, p, f) in d.of(sheet, &chip.refdes) {
            if f == file && *num == chip.pads[k].name {
                let dist = p.dist(*at);
                if best.as_ref().is_none_or(|b| dist < b.0) {
                    best = Some((dist, Bind { part: i, pad, owner: o, pin: k }));
                }
            }
        }
    }
    best.map(|b| b.1)
}

/// How far each bound part stands from its pin, mm: pad middle to pin middle. A part bound to
/// two pins of one chip counts the farther; one between two chips the nearer, since it can stand
/// by only one of them. Part by part, in the order of the board.
pub fn distances(board: &Board, binds: &[Bind]) -> Vec<(usize, f64)> {
    let mut out: Vec<(usize, f64, usize, bool)> = Vec::new();
    for b in binds {
        let (part, owner) = (&board.parts[b.part], &board.parts[b.owner]);
        if b.pad >= part.pads.len() || b.pin >= owner.pads.len() {
            continue;
        }
        let d = part.to_abs(part.pads[b.pad].pos).dist(owner.to_abs(owner.pads[b.pin].pos));
        match out.iter_mut().find(|e| e.0 == b.part) {
            Some(e) if e.2 == b.owner && !e.3 => e.1 = e.1.max(d),
            Some(e) => {
                e.1 = e.1.min(d);
                e.3 = true;
            }
            None => out.push((b.part, d, b.owner, false)),
        }
    }
    out.into_iter().map(|e| (e.0, e.1)).collect()
}

/// Beyond this a bound part is far from its pin, mm.
pub const FAR: f64 = 3.0;

/// One line on how near the bound parts stand to their pins.
pub fn summary(board: &Board, binds: &[Bind]) -> Option<String> {
    let d = distances(board, binds);
    if d.is_empty() {
        return None;
    }
    let mean = d.iter().map(|e| e.1).sum::<f64>() / d.len() as f64;
    let (far_i, far) = d.iter().copied().fold((0, 0.0), |a, e| if e.1 > a.1 { e } else { a });
    let beyond = d.iter().filter(|e| e.1 > FAR).count();
    Some(format!(
        "{} parts belong to a pin: {mean:.1} mm from it on average, the farthest {} at {far:.1} mm, {beyond} beyond {FAR} mm",
        d.len(),
        board.parts[far_i].refdes
    ))
}

/// A capacitor's value in farads, from what its value field says ("100n", "4.7uF", "1µ"); none
/// for anything else.
fn farads(value: &str) -> Option<f64> {
    let v = value.trim().trim_end_matches(['F', 'f']);
    let (num, unit) = v.split_at(v.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(v.len()));
    let scale = match unit.chars().next() {
        None => 1.0,
        Some('p') => 1e-12,
        Some('n') => 1e-9,
        Some('u' | 'µ' | 'μ') => 1e-6,
        Some('m') => 1e-3,
        _ => return None,
    };
    num.parse::<f64>().ok().map(|n| n * scale)
}

/// Seat every bound part beside its pin: on the side of its chip the pin is on, turned so that
/// the pad of the pin's net faces the chip, at the free place nearest the pin. The first row
/// stands `spacing` off the chip, the next behind it. The smallest capacitor of a pin comes
/// first and so stands nearest. A part stays where it is when its chip is on the other face of
/// the board or no free place is near. Small parts that belong to no pin make way; where one has
/// nowhere to go, the part seated on it goes back. Returns how many parts were seated.
pub fn seat(board: &mut Board, binds: &[Bind], spacing: f64, edge_margin: f64) -> usize {
    use crate::geom::{point_in_poly, rot, Aabb};
    let (rings, _) = crate::enclosure::loops(&board.edges);
    let outer = rings.iter().max_by(|a, b| poly_area(a).total_cmp(&poly_area(b))).cloned();
    let holes: Vec<Vec<Pt>> = rings.iter().filter(|r| outer.as_ref().is_some_and(|o| *r != o && point_in_poly(r[0], o))).cloned().collect();
    let board_area = outer.as_ref().map_or(f64::INFINITY, |o| poly_area(o));
    let keep_off: Vec<Vec<Pt>> = board.abs_keepouts().into_iter().filter(|k| k.no_parts).map(|k| k.poly).collect();
    let within = |g: &Aabb, p: &Pt| p.x >= g.lo.x && p.x <= g.hi.x && p.y >= g.lo.y && p.y <= g.hi.y;
    let inside = |b: &Aabb| {
        let g = b.grow(edge_margin);
        let corners = [g.lo, Pt::new(g.hi.x, g.lo.y), g.hi, Pt::new(g.lo.x, g.hi.y)];
        let on_board = outer.as_ref().is_none_or(|o| corners.iter().all(|c| point_in_poly(*c, o)));
        on_board && !holes.iter().any(|h| corners.iter().any(|c| point_in_poly(*c, h)) || h.iter().any(|p| within(&g, p))) && !keep_off.iter().any(|k| corners.iter().any(|c| point_in_poly(*c, k)) || k.iter().any(|p| within(&g, p)))
    };
    // Parts in the order they are seated: crystals, then capacitors from the smallest, then the rest.
    let mut order: Vec<usize> = binds.iter().map(|b| b.part).collect();
    order.sort();
    order.dedup();
    let rank = |i: usize| {
        let p = &board.parts[i];
        if p.refdes.starts_with('Y') || p.refdes.starts_with('X') {
            (0, 0.0)
        } else if let Some(f) = p.refdes.starts_with('C').then(|| farads(&p.value)).flatten() {
            (1, f)
        } else {
            (2, 0.0)
        }
    };
    order.sort_by(|&a, &b| {
        let (ra, rb) = (rank(a), rank(b));
        ra.0.cmp(&rb.0).then(ra.1.total_cmp(&rb.1))
    });
    let side = |p: &crate::board::Part| if p.is_through() { 3u8 } else if p.back { 2 } else { 1 };
    // Small parts that belong to no pin give way: they are set aside afterwards.
    let bound: Vec<bool> = (0..board.parts.len()).map(|i| binds.iter().any(|b| b.part == i)).collect();
    let loose: Vec<bool> = (0..board.parts.len()).map(|i| !bound[i] && !board.parts[i].locked && crate::place::is_small(&board.parts[i])).collect();
    let mut seated: Vec<usize> = Vec::new();
    let before: Vec<(Pt, f64)> = board.parts.iter().map(|p| (p.pos, p.rot)).collect();
    let mut moved = 0;
    for i in order {
        let mine: Vec<&Bind> = binds.iter().filter(|b| b.part == i).collect();
        let o = mine[0].owner;
        if mine.iter().any(|b| b.owner != o) || board.parts[o].locked || board.parts[i].locked || side(&board.parts[i]) != side(&board.parts[o]) || board.parts[o].pads.len() <= mine.iter().map(|b| b.pin).max().unwrap_or(0) {
            continue; // between two chips, fixed, or on the other face: the placing has it
        }
        let chip = board.parts[o].abs_body();
        let pins: Vec<Pt> = mine.iter().map(|b| board.parts[o].to_abs(board.parts[o].pads[b.pin].pos)).collect();
        let at = pins.iter().fold(Pt::default(), |s, p| s + *p) * (1.0 / pins.len() as f64);
        // The sides of the chip from the one the pin is nearest to: outwards, and along it.
        let gaps = [at.x - chip.lo.x, chip.hi.x - at.x, at.y - chip.lo.y, chip.hi.y - at.y];
        let mut sides = [0, 1, 2, 3];
        sides.sort_by(|&a, &b| gaps[a].total_cmp(&gaps[b]));
        let others_bb: Vec<Aabb> = board
            .parts
            .iter()
            .enumerate()
            .filter(|&(j, p)| j != i && !loose[j] && (!bound[j] || seated.contains(&j) || j == o || board.parts[j].locked || !crate::place::is_small(p)) && side(p) & side(&board.parts[i]) != 0 && p.abs_body().area() < 0.4 * board_area)
            .map(|(_, p)| p.abs_body())
            .collect();
        let mut found = None;
        for s in sides.into_iter().take(2) {
        let n = [Pt::new(-1.0, 0.0), Pt::new(1.0, 0.0), Pt::new(0.0, -1.0), Pt::new(0.0, 1.0)][s];
        let t = Pt::new(-n.y, n.x);
        let part = &board.parts[i];
        // Turned so that the bound pad faces the chip; a part bound by two pads keeps them along the side.
        let lp: Vec<Pt> = mine.iter().map(|b| part.pads[b.pad].pos).collect();
        let others: Vec<Pt> = part.pads.iter().enumerate().filter(|(k, _)| !mine.iter().any(|b| b.pad == *k)).map(|(_, p)| p.pos).collect();
        let towards = |r: f64| -> f64 {
            if lp.len() >= 2 {
                let v = rot(lp[1] - lp[0], r);
                // The pins and the pads in the same order along the side.
                (v.x * (pins[1] - pins[0]).x + v.y * (pins[1] - pins[0]).y).signum() * (v.x * t.x + v.y * t.y).abs()
            } else {
                let c = others.iter().fold(Pt::default(), |s, p| s + *p) * (1.0 / others.len().max(1) as f64);
                let v = rot(lp[0] - c, r);
                -(v.x * n.x + v.y * n.y)
            }
        };
        let r = [0.0, 90.0, 180.0, 270.0].into_iter().max_by(|a, b| towards(*a).total_cmp(&towards(*b))).unwrap();
        let mid_local = part.center_local();
        let mut trial = part.clone();
        trial.rot = r;
        trial.pos = Pt::default();
        let body0 = trial.abs_body();
        let mid0 = rot(mid_local, r);
        // Half the part's depth away from the chip, and along the side.
        let depth = (body0.hi.x - body0.lo.x) * n.x.abs() + (body0.hi.y - body0.lo.y) * n.y.abs();
        let edge = [chip.lo.x, chip.hi.x, chip.lo.y, chip.hi.y][s];
        // The pin's place on this side.
        let at = if n.x != 0.0 { Pt::new(at.x, at.y.clamp(chip.lo.y, chip.hi.y)) } else { Pt::new(at.x.clamp(chip.lo.x, chip.hi.x), at.y) };
        let base = if n.x != 0.0 { Pt::new(edge, at.y) } else { Pt::new(at.x, edge) };
        let step = 0.25;
        'rows: for row in 0..3 {
            let out = spacing + depth / 2.0 + row as f64 * (depth + spacing);
            for k in 0..=24 {
                for sign in [1.0, -1.0] {
                    if k == 0 && sign < 0.0 {
                        continue;
                    }
                    let c = base + n * out + t * (sign * k as f64 * step);
                    // Where the part's middle goes, and so its origin.
                    let pos = c - mid0;
                    let body = Aabb { lo: body0.lo + pos, hi: body0.hi + pos };
                    if inside(&body) && others_bb.iter().all(|b| b.overlap(&body.grow(spacing)) <= 0.0) {
                        found = Some((pos, r));
                        break 'rows;
                    }
                }
            }
        }
        if found.is_some() {
            break;
        }
        }
        if let Some((pos, r)) = found {
            let p = &mut board.parts[i];
            moved += 1;
            p.pos = pos;
            p.rot = r;
            seated.push(i);
        }
    }
    // Small parts that the seated ones came to stand on, or that stand on anything else, go to the
    // nearest free place: those that belong to no pin and those that found no seat.
    let faces: Vec<u8> = board.parts.iter().map(side).collect();
    let movable: Vec<usize> = (0..board.parts.len()).filter(|&j| loose[j] || (bound[j] && !seated.contains(&j) && !board.parts[j].locked && crate::place::is_small(&board.parts[j]))).collect();
    for j in movable {
        let bodies: Vec<Aabb> = board.parts.iter().map(|p| p.abs_body()).collect();
        let body = bodies[j];
        let near = |q: usize, b: &Aabb| q != j && faces[q] & faces[j] != 0 && bodies[q].area() < 0.4 * board_area && bodies[q].overlap(&b.grow(spacing)) > 0.0;
        if !(0..bodies.len()).any(|q| near(q, &body)) {
            continue;
        }
        let step = 0.25;
        let to = (1..120).find_map(|ring| {
            let r = ring as f64 * step;
            let around = ring * 8;
            (0..around).find_map(|k| {
                let a = k as f64 / around as f64 * std::f64::consts::TAU;
                let off = Pt::new(r * a.cos(), r * a.sin());
                let b = Aabb { lo: body.lo + off, hi: body.hi + off };
                (inside(&b) && !(0..bodies.len()).any(|q| near(q, &b))).then_some(off)
            })
        });
        match to {
            Some(off) => board.parts[j].pos = board.parts[j].pos + off,
            // Nowhere to go: the seated parts on it go back where the placing had them.
            None => {
                for q in seated.iter().copied().filter(|&q| near(q, &body)).collect::<Vec<_>>() {
                    let (pos, r) = before[q];
                    board.parts[q].pos = pos;
                    board.parts[q].rot = r;
                    seated.retain(|&x| x != q);
                    moved -= 1;
                }
            }
        }
    }
    moved
}

fn poly_area(r: &[Pt]) -> f64 {
    ((0..r.len()).map(|i| r[i].cross(r[(i + 1) % r.len()])).sum::<f64>() / 2.0).abs()
}
