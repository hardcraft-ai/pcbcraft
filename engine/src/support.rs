// SPDX-License-Identifier: Apache-2.0
//! The parts that serve a chip, at the chip: a bypass capacitor by the supply pin it serves, a
//! crystal by the processor pins it drives and its load capacitors by the crystal. Far off, the
//! track between them is an inductor and an antenna, and the part does little of what it is for.
//! Read from the board alone: a capacitor belongs to a crystal on its net, else to a regulator's
//! output on its sheet, else to the supply inputs of the chips of its sheet on its net (a sense
//! input that only measures the supply is none); a crystal to the chip its pins go to. Distances are pad centre to
//! pad centre, so the limits are what a hand-placed board meets with room for its tracks: past
//! them the part is in the wrong place, not merely a little loose.

use crate::board::*;
use crate::geom::*;
use crate::names::{self, own_ref, prefix, short};

/// A small bypass capacitor (0201 to 0603) wants to be this near its pin, mm.
pub const BYPASS: f64 = 5.0;
/// A bigger one (0805 and up, or a package with no size in its name), mm.
pub const BULK: f64 = 10.0;
/// A crystal from the chip's pins, mm.
pub const CRYSTAL: f64 = 8.0;
/// A load capacitor from its crystal, mm.
pub const LOAD: f64 = 6.0;
/// A small capacitor (100 pF or less) at the supply of a chip with radio pins, mm.
pub const RADIO: f64 = 3.0;


fn is_crystal(p: &Part) -> bool {
    let fp = p.footprint.to_lowercase();
    let pre = prefix(&p.refdes);
    (pre == "Y" || pre == "X" || pre == "XTAL") && (fp.contains("crystal") || fp.contains("xtal") || p.value.to_lowercase().contains("hz") || pre == "Y")
}

fn is_cap(p: &Part) -> bool {
    prefix(&p.refdes) == "C" && p.pads.len() == 2
}

/// Where a pad is on the board.
fn pad_at(board: &Board, part: usize, pad: usize) -> Pt {
    let p = &board.parts[part];
    p.to_abs(p.pads[pad].pos)
}

/// A capacitance in farads from a value such as 22p, 0.1u, 4.7µF, 100nF.
fn farads(v: &str) -> Option<f64> {
    let v = v.trim();
    let n: String = v.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let x: f64 = n.parse().ok()?;
    let scale = match v[n.len()..].chars().next() {
        Some('p') => 1e-12,
        Some('n') => 1e-9,
        Some('u' | 'µ' | 'μ') => 1e-6,
        Some('m') => 1e-3,
        _ => 1.0,
    };
    Some(x * scale)
}

/// A pin that measures a supply rather than feeds from it: a current sense input, IN+, VIN-.
fn sense_pin(func: &str) -> bool {
    let f = func.to_uppercase();
    f.starts_with("SENSE") || f.contains("SNS") || f.ends_with('+') || f.ends_with('-') || f == "CS"
}

/// What a regulator puts out by: its output pin, or the output end of the inductor of a switcher.
fn output_pin(q: &Pad) -> bool {
    let f = q.func.to_uppercase();
    q.pin_type == "power_out" || matches!(f.as_str(), "VOUT" | "VOS" | "OUT" | "VO") || f.starts_with("VOUT")
}

/// A pin's name without the pad's number that a board adds to names a part has several of (VDD_19).
fn pin_name(q: &Pad) -> &str {
    q.func.strip_suffix(q.name.as_str()).and_then(|f| f.strip_suffix('_')).unwrap_or(&q.func)
}

/// What a board tells about its chips, read once.
struct Look<'a> {
    board: &'a Board,
    chips: Vec<usize>,
    crystals: Vec<usize>,
    /// Pads of the crystals that are not ground: net, crystal, pad.
    crystal_pads: Vec<(usize, usize, usize)>,
    /// Regulator outputs: net, part, pad (a chip's output pin, or the far end of a switcher's
    /// inductor).
    outputs: Vec<(usize, usize, usize)>,
    /// The board says which pins are supply inputs.
    typed: bool,
}

/// A capacitor and the pins it may serve, nearest wins; how near it wants to be.
struct Serves {
    /// Where the pins came from: "field", "schematic" or "sheet" (every chip of the sheet).
    by: &'static str,
    pad: usize,
    net: usize,
    pins: Vec<(usize, usize)>,
    limit: f64,
    what: &'static str,
}

impl<'a> Look<'a> {
    fn new(board: &'a Board) -> Look<'a> {
        let parts = &board.parts;
        let name = |n: usize| board.net_name(n).to_string();
        let chips: Vec<usize> = (0..parts.len()).filter(|&i| names::chip(&parts[i])).collect();
        let crystals: Vec<usize> = (0..parts.len()).filter(|&i| is_crystal(&parts[i])).collect();
        let mut crystal_pads = Vec::new();
        for &y in &crystals {
            for (k, q) in parts[y].pads.iter().enumerate() {
                if q.net != 0 && !names::ground(&name(q.net)) {
                    crystal_pads.push((q.net, y, k));
                }
            }
        }
        let mut outputs = Vec::new();
        for &c in &chips {
            for (k, q) in parts[c].pads.iter().enumerate() {
                if q.net != 0 && output_pin(q) && !names::ground(&name(q.net)) {
                    outputs.push((q.net, c, k));
                }
            }
        }
        // A switcher's inductor: one end on a chip's SW or LX pin, the other its output.
        let sw_nets: Vec<usize> = chips
            .iter()
            .flat_map(|&c| parts[c].pads.iter())
            .filter(|q| {
                let f = q.func.to_uppercase();
                q.net != 0 && (f == "SW" || f.starts_with("SW") && f.len() <= 3 || f == "LX" || f.starts_with("LX"))
            })
            .map(|q| q.net)
            .collect();
        for (i, l) in parts.iter().enumerate().filter(|(_, l)| prefix(&l.refdes) == "L" && l.pads.len() == 2) {
            for k in 0..2 {
                if sw_nets.contains(&l.pads[k].net) && l.pads[1 - k].net != 0 && !names::ground(&name(l.pads[1 - k].net)) {
                    outputs.push((l.pads[1 - k].net, i, 1 - k));
                }
            }
        }
        let typed = chips.iter().any(|&c| parts[c].pads.iter().any(|q| !q.pin_type.is_empty()));
        Look { board, chips, crystals, crystal_pads, outputs, typed }
    }

    fn name(&self, n: usize) -> String {
        self.board.net_name(n).to_string()
    }

    /// The supply inputs of a chip: by the board's pin types, else by the net's name. A symbol that
    /// draws its supply pins on top of each other types one of them as a power input and the rest
    /// as passive, or KiCad's check would count them twice; those with the name and the net of a
    /// power input are as much supply inputs as it is.
    fn supply_in(&self, part: usize, q: &Pad) -> bool {
        if q.net == 0 || names::ground(&self.name(q.net)) {
            return false;
        }
        if q.func.to_uppercase().replace('_', "").contains("VCAP") {
            return true;
        }
        if output_pin(q) {
            return false;
        }
        if self.typed {
            q.pin_type == "power_in"
                || q.pin_type.starts_with("passive") && !q.func.is_empty() && self.board.parts[part].pads.iter().any(|o| o.net == q.net && o.pin_type == "power_in" && pin_name(o) == pin_name(q))
        } else {
            names::supply(&self.name(q.net)) && !sense_pin(&q.func)
        }
    }

    /// What a capacitor serves: a crystal's pin (a load capacitor), a regulator's output on its
    /// own sheet, else the supply inputs of the chips of its sheet on its net.
    fn serves(&self, i: usize) -> Option<Serves> {
        let parts = &self.board.parts;
        let p = &parts[i];
        if !is_cap(p) {
            return None;
        }
        let (a, b) = (p.pads[0].net, p.pads[1].net);
        let (net, pad) = match (names::ground(&self.name(a)), names::ground(&self.name(b))) {
            (true, false) => (b, 1),
            (false, true) => (a, 0),
            _ => return None,
        };
        if net == 0 {
            return None;
        }
        let small = matches!(crate::parts::chip_size(&p.footprint).as_deref(), Some("0201" | "0402" | "0603"));
        let crystal: Vec<(usize, usize)> = self.crystal_pads.iter().filter(|c| c.0 == net).map(|c| (c.1, c.2)).collect();
        if !crystal.is_empty() {
            return Some(Serves { by: "sheet", pad, net, pins: crystal, limit: LOAD, what: "load" });
        }
        // A regulator's output on its sheet and the supply inputs of the chips of its sheet: any
        // of them is a place for it, the output first.
        let mut pins: Vec<(usize, usize)> = self.outputs.iter().filter(|o| o.0 == net && parts[o.1].sheet == p.sheet).map(|o| (o.1, o.2)).collect();
        let outputs = pins.len();
        pins.extend(self
            .chips
            .iter()
            .filter(|&&c| parts[c].sheet == p.sheet)
            .flat_map(|&c| parts[c].pads.iter().enumerate().filter(move |(_, q)| q.net == net && self.supply_in(c, q)).map(move |(k, _)| (c, k))));
        // The chip it serves, when its field or the schematic says: that chip's pins only (the one
        // named, else its supply inputs on the net, else any of its pins on the net).
        let mut by = "sheet";
        if let Some((chip, pin, how)) = self.board.owners.get(own_ref(&p.refdes)).or_else(|| self.board.owners.get(&p.refdes)).cloned().or_else(|| serves_field(p).map(|(c, q)| (c, q, "field"))) {
            let on_chip = |c: usize| own_ref(&parts[c].refdes) == chip || parts[c].refdes == chip;
            let mine: Vec<(usize, usize)> = match &pin {
                Some(pn) => (0..parts.len()).filter(|&c| on_chip(c)).flat_map(|c| parts[c].pads.iter().enumerate().filter(|(_, q)| &q.name == pn).map(move |(k, _)| (c, k))).collect(),
                None => pins.iter().copied().filter(|&(c, _)| on_chip(c)).collect(),
            };
            let mine = if mine.is_empty() { (0..parts.len()).filter(|&c| on_chip(c)).flat_map(|c| parts[c].pads.iter().enumerate().filter(|(_, q)| q.net == net).map(move |(k, _)| (c, k))).collect() } else { mine };
            if !mine.is_empty() {
                pins = mine;
                by = how;
            }
        }
        if pins.is_empty() {
            return None;
        }
        // A small capacitor at a radio chip's supply: the radio's own frequencies, kept shortest.
        let radio = pins.iter().any(|&(c, _)| parts[c].pads.iter().any(|q| {
            let f = q.func.to_uppercase();
            f.contains("RF") || f.contains("ANT")
        }));
        let limit = if radio && farads(&p.value).is_some_and(|f| f <= 100e-12) {
            RADIO
        } else if small {
            BYPASS
        } else {
            BULK
        };
        let what = if limit == RADIO { "radio bypass" } else if outputs == pins.len() { "output" } else if small { "bypass" } else { "bulk" };
        Some(Serves { by, pad, net, pins, limit, what })
    }
}

/// A part's own word on the chip it serves: a field Serves = "U38" or "U38.16".
fn serves_field(p: &Part) -> Option<(String, Option<String>)> {
    let v = p.fields.iter().find(|(k, _)| k.eq_ignore_ascii_case("serves"))?.1.trim().to_string();
    if v.is_empty() {
        return None;
    }
    Some(match v.split_once('.') {
        Some((c, q)) => (c.to_string(), Some(q.to_string())),
        None => (v, None),
    })
}

/// Which chip each capacitor serves by the schematic: its Serves field, else the chip on its sheet
/// whose pin on the capacitor's net is drawn nearest it (a designer draws a chip's capacitors by
/// it). Only where more than one chip on the sheet feeds from the net; a capacitor alone with its
/// chip needs no telling.
pub fn learn_owners(board: &mut Board, sch: &crate::schematic::Schematic) {
    for sh in &sch.sheets {
        let ground = |n: usize| n == 0 || names::ground(&sch.nets[n]);
        for y in sh.symbols.iter().filter(|y| y.reference.starts_with('C') && y.pins.len() == 2) {
            if let Some((_, v)) = y.fields.iter().find(|(k, _)| k.eq_ignore_ascii_case("serves")).filter(|(_, v)| !v.trim().is_empty()) {
                let v = v.trim();
                let (c, q) = match v.split_once('.') {
                    Some((c, q)) => (c.to_string(), Some(q.to_string())),
                    None => (v.to_string(), None),
                };
                board.owners.insert(y.reference.clone(), (c, q, "field"));
                continue;
            }
            let Some(rail) = y.pins.iter().find(|q| !ground(q.net)) else { continue };
            if !y.pins.iter().any(|q| q.net != rail.net && ground(q.net)) {
                continue;
            }
            let mut near: Vec<(f64, String)> = Vec::new();
            // A chip not fitted (DNP) is the owner only when no fitted chip is on the net.
            let chips: Vec<&crate::schematic::Symbol> = sh.symbols.iter().filter(|c| !c.power && names::chip_named(&c.reference, c.pins.len()) && c.pins.iter().any(|q| q.net == rail.net)).collect();
            let fitted = chips.iter().any(|c| !c.dnp);
            for c in chips.into_iter().filter(|c| !fitted || !c.dnp) {
                for q in c.pins.iter().filter(|q| q.net == rail.net) {
                    let d = ((q.x - rail.x).powi(2) + (q.y - rail.y).powi(2)).sqrt();
                    match near.iter_mut().find(|n| n.1 == c.reference) {
                        Some(n) => n.0 = n.0.min(d),
                        None => near.push((d, c.reference.clone())),
                    }
                }
            }
            if near.len() < 2 && !sh.symbols.iter().any(|c| c.dnp && c.pins.iter().any(|q| q.net == rail.net) && names::chip_named(&c.reference, c.pins.len())) {
                continue;
            }
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            board.owners.insert(y.reference.clone(), (near[0].1.clone(), None, "schematic"));
        }
    }
}

/// The nearest of some pins to a point: distance, part, pad.
fn nearest(board: &Board, at: Pt, pins: &[(usize, usize)]) -> Option<(f64, usize, usize)> {
    pins.iter().map(|&(c, k)| (at.dist(pad_at(board, c, k)), c, k)).min_by(|a, b| a.0.total_cmp(&b.0))
}

/// A note for each part that is too far from the pin it serves, and for each supply input of a
/// chip with no bypass capacitor near; the farthest out first.
pub fn review(board: &Board) -> Vec<String> {
    let look = Look::new(board);
    let parts = &board.parts;
    let mut out: Vec<(f64, String)> = Vec::new();

    // Crystals: to the nearest chip pin on one of their nets.
    for &y in &look.crystals {
        let mut pins = Vec::new();
        for (k, q) in parts[y].pads.iter().enumerate() {
            if q.net == 0 || names::ground(&look.name(q.net)) {
                continue;
            }
            for &c in &look.chips {
                for (ck, cq) in parts[c].pads.iter().enumerate() {
                    if cq.net == q.net {
                        pins.push((pad_at(board, y, k).dist(pad_at(board, c, ck)), c, ck));
                    }
                }
            }
        }
        if let Some((d, c, ck)) = pins.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)) {
            if d > CRYSTAL + 0.05 {
                let y = &parts[y];
                out.push((d / CRYSTAL, format!("{} ({}) is {:.1} mm from {} pin {}: a crystal wants to be within {CRYSTAL} mm", y.refdes, y.value, d, parts[c].refdes, parts[c].pads[ck].name)));
            }
        }
    }

    // Capacitors: to the pin they serve.
    let mut told: Vec<(usize, usize)> = Vec::new();
    let mut caps_on: std::collections::HashMap<usize, Vec<(usize, Pt)>> = std::collections::HashMap::new();
    // Every capacitor from a net to ground counts for the pins of that net, whatever sheet it is on.
    for (i, p) in parts.iter().enumerate().filter(|(_, p)| is_cap(p)) {
        for k in 0..2 {
            if names::ground(&look.name(p.pads[1 - k].net)) && p.pads[k].net != 0 && !names::ground(&look.name(p.pads[k].net)) {
                caps_on.entry(p.pads[k].net).or_default().push((i, pad_at(board, i, k)));
            }
        }
    }
    for i in 0..parts.len() {
        let Some(s) = look.serves(i) else { continue };
        let end = pad_at(board, i, s.pad);
        let Some((d, c, ck)) = nearest(board, end, &s.pins) else { continue };
        if d <= s.limit + 0.05 {
            continue;
        }
        told.push((c, ck));
        let p = &parts[i];
        let (to, q) = (&parts[c], &parts[c].pads[ck]);
        let line = match s.what {
            "load" => format!("{} ({}) is {:.1} mm from crystal {}: a load capacitor wants to be within {} mm", p.refdes, p.value, d, to.refdes, s.limit),
            _ if look.outputs.iter().any(|o| o.1 == c && o.2 == ck) => format!("{} ({}, {}) is {:.1} mm from the output of {} (pin {}): an output capacitor wants to be within {} mm", p.refdes, p.value, short(&look.name(s.net)), d, to.refdes, q.name, s.limit),
            w => format!("{} ({}, {}) is {:.1} mm from {} pin {}: a {w} capacitor wants to be within {} mm", p.refdes, p.value, short(&look.name(s.net)), d, to.refdes, q.name, s.limit),
        };
        let line = match s.by {
            "field" => format!("{line} (its Serves field)"),
            "schematic" => format!("{line} (drawn nearest {} in the schematic; set a Serves field if another chip owns it)", to.refdes),
            _ => line,
        };
        out.push((d / s.limit, line));
    }

    // Supply inputs with no capacitor near, one line per chip and net. Only where the board
    // says which pins are supply inputs: by names alone it would guess too much.
    if look.typed {
        for &c in look.chips.iter().filter(|&&c| !parts[c].has_attr("dnp")) {
            let mut alone: Vec<(usize, Vec<String>, f64, Option<usize>)> = Vec::new();
            for (k, q) in parts[c].pads.iter().enumerate() {
                // A pin a capacitor's own line has named already is told.
                if !look.supply_in(c, q) || look.crystal_pads.iter().any(|y| y.0 == q.net) || told.contains(&(c, k)) {
                    continue;
                }
                let at = pad_at(board, c, k);
                let near = caps_on.get(&q.net).and_then(|v| v.iter().map(|(i, e)| (e.dist(at), *i)).min_by(|a, b| a.0.total_cmp(&b.0)));
                if near.is_some_and(|(d, _)| d <= BYPASS + 0.05) {
                    continue;
                }
                let label = if q.func.is_empty() { q.name.clone() } else { format!("{} {}", q.name, q.func) };
                match alone.iter_mut().find(|a| a.0 == q.net) {
                    Some(a) => {
                        a.1.push(label);
                        if let Some((d, i)) = near {
                            if d < a.2 {
                                a.2 = d;
                                a.3 = Some(i);
                            }
                        }
                    }
                    None => alone.push((q.net, vec![label], near.map(|n| n.0).unwrap_or(f64::INFINITY), near.map(|n| n.1))),
                }
            }
            for (net, pins, d, i) in alone {
                let nearest = match i {
                    Some(i) => format!("nearest {} {:.1} mm", parts[i].refdes, d),
                    None => "none on the net".to_string(),
                };
                let word = if pins.len() == 1 { "pin" } else { "pins" };
                let weight = if d.is_finite() { d / BYPASS } else { 100.0 };
                out.push((weight, format!("{} {word} {} ({}) has no bypass capacitor within {BYPASS} mm ({nearest})", parts[c].refdes, pins.join(", "), short(&look.name(net)))));
            }
        }
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.into_iter().map(|(_, s)| s).collect()
}

/// Fill in what a board's pads do not say from its schematic: each pin's electrical type and
/// name, by the part's reference and the pin's number. What the board says already stays.
pub fn learn_pins(board: &mut Board, sch: &crate::schematic::Schematic) {
    let mut by: std::collections::HashMap<(&str, &str), (&str, &str)> = std::collections::HashMap::new();
    for y in sch.sheets.iter().flat_map(|s| &s.symbols) {
        for q in &y.pins {
            by.insert((y.reference.as_str(), q.number.as_str()), (q.kind.as_str(), q.name.as_str()));
        }
    }
    for p in board.parts.iter_mut() {
        for q in p.pads.iter_mut() {
            if let Some((kind, name)) = by.get(&(p.refdes.as_str(), q.name.as_str())) {
                if q.pin_type.is_empty() {
                    q.pin_type = kind.to_string();
                }
                if q.func.is_empty() && *name != "~" {
                    q.func = name.to_string();
                }
            }
        }
    }
}

/// Two pads that want to be side by side: a part that serves a chip and the pin it serves.
#[derive(Clone, Debug, PartialEq)]
pub struct Tie {
    /// The serving part and its pad, by index in the board's parts and that part's pads.
    pub part: usize,
    pub pad: usize,
    /// The part and pad it serves.
    pub to: usize,
    pub to_pad: usize,
    /// How near the pin `check` wants it, mm.
    pub limit: f64,
}

/// Which pin each serving part belongs to, by the same reading as `review` but without looking
/// at where the parts are, so that placement can pull each to its own: a crystal's pins to the
/// chip pins they drive, a load capacitor to its crystal's pin, a regulator's output capacitors to
/// its output, bypass capacitors shared out over the supply inputs of their net on the chips of
/// their sheet, the small ones first.
pub fn ties(board: &Board) -> Vec<Tie> {
    let look = Look::new(board);
    let parts = &board.parts;
    let mut out = Vec::new();
    for &y in &look.crystals {
        for (k, q) in parts[y].pads.iter().enumerate() {
            if q.net == 0 || names::ground(&look.name(q.net)) {
                continue;
            }
            if let Some((c, ck)) = look.chips.iter().find_map(|&c| parts[c].pads.iter().position(|cq| cq.net == q.net).map(|ck| (c, ck))) {
                out.push(Tie { part: y, pad: k, to: c, to_pad: ck, limit: CRYSTAL });
            }
        }
    }
    let mut caps: Vec<(usize, Serves)> = (0..parts.len()).filter_map(|i| look.serves(i).map(|s| (i, s))).collect();
    let big = |i: usize| !matches!(crate::parts::chip_size(&parts[i].footprint).as_deref(), Some("0201" | "0402" | "0603"));
    // The big ones first: they go to a regulator's output, which comes first among the pins.
    caps.sort_by(|a, b| (a.1.net, &parts[a.0].sheet, !big(a.0), &parts[a.0].refdes).cmp(&(b.1.net, &parts[b.0].sheet, !big(b.0), &parts[b.0].refdes)));
    let mut turn: std::collections::HashMap<Vec<(usize, usize)>, usize> = std::collections::HashMap::new();
    for (i, s) in caps {
        let t = turn.entry(s.pins.clone()).or_insert(0);
        let (c, ck) = s.pins[*t % s.pins.len()];
        *t += 1;
        out.push(Tie { part: i, pad: s.pad, to: c, to_pad: ck, limit: s.limit });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// U1 with a supply pin at x 10; C1 by it, C2 far off, C3 by it but on another sheet's chip
    /// net only; Y1 far from U1's crystal pin, C4 its load capacitor far from it.
    #[test]
    fn far_bypass_crystal_and_load_capacitors_are_told() {
        let nets = ["+3V3", "GND", "/OSC_IN"];
        let mut src = String::from("(kicad_pcb (version 20240108) (generator test) (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal) (44 \"Edge.Cuts\" user)) (net 0 \"\")");
        for (i, n) in nets.iter().enumerate() {
            src += &format!(" (net {} \"{n}\")", i + 1);
        }
        src += " (gr_rect (start 0 0) (end 80 40) (layer \"Edge.Cuts\") (stroke (width 0.1)))";
        let pad = |name: &str, x: f64, net: usize| format!("(pad \"{name}\" smd rect (at {x} 0) (size 0.5 0.5) (layers \"F.Cu\") (net {net} \"{}\"))", nets[net - 1]);
        let part = |r: &str, v: &str, fp: &str, x: f64, y: f64, pads: String| {
            format!(" (footprint \"{fp}\" (layer \"F.Cu\") (at {x} {y}) (property \"Reference\" \"{r}\") (property \"Value\" \"{v}\") (sheetname \"/\") {pads})")
        };
        src += &part("U1", "MCU", "Package_QFP:LQFP-48", 10.0, 10.0, format!("{}{}{}", pad("1", 0.0, 1), pad("2", 1.0, 2), pad("3", 2.0, 3)));
        src += &part("C1", "100n", "Capacitor_SMD:C_0402_1005Metric", 10.0, 12.0, format!("{}{}", pad("1", 0.0, 1), pad("2", 1.0, 2)));
        src += &part("C2", "100n", "Capacitor_SMD:C_0402_1005Metric", 50.0, 30.0, format!("{}{}", pad("1", 0.0, 1), pad("2", 1.0, 2)));
        src += &part("Y1", "8MHz", "Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm", 60.0, 10.0, format!("{}{}", pad("1", 0.0, 3), pad("2", 1.0, 2)));
        src += &part("C4", "10p", "Capacitor_SMD:C_0402_1005Metric", 30.0, 10.0, format!("{}{}", pad("1", 0.0, 3), pad("2", 1.0, 2)));
        src += ")";
        let (b, _) = crate::kicad::parse(&src).unwrap();
        let said = review(&b).join("\n");
        assert!(!said.contains("C1 "), "{said}");
        assert!(said.contains("C2 (100n, +3V3) is"), "{said}");
        assert!(said.contains("Y1 (8MHz) is"), "{said}");
        assert!(said.contains("C4 (10p) is") && said.contains("from crystal Y1"), "{said}");
        // The farthest out first: C2 is about 45 mm off a 5 mm limit.
        assert!(said.starts_with("C2 "), "{said}");
        // Placement's ties: C1 and C2 shared out to U1's supply pin, Y1 to U1 pin 3, C4 to Y1.
        let refs = |i: usize| b.parts[i].refdes.clone();
        let t: Vec<(String, String)> = ties(&b).iter().map(|t| (refs(t.part), refs(t.to))).collect();
        for want in [("C1", "U1"), ("C2", "U1"), ("Y1", "U1"), ("C4", "Y1")] {
            assert!(t.contains(&(want.0.into(), want.1.into())), "{t:?}");
        }
    }

    /// U1's symbol draws its two VDD pins on top of each other, pin 2 passive and unseen: the
    /// capacitor by pin 2 serves pin 2, and is not told off for being far from pin 1; with C2 gone
    /// it is pin 1 that has none near, and a passive pin of another name is no supply input.
    #[test]
    fn supply_pins_drawn_on_top_of_each_other_are_all_supply_pins() {
        let board = |c2: f64| {
            let pad = |name: &str, x: f64, net: &str, more: &str| format!("(pad \"{name}\" smd rect (at {x} 0) (size 0.3 0.3) (layers \"F.Cu\") (net \"{net}\") {more})");
            let part = |r: &str, fp: &str, x: f64, pads: String| format!(" (footprint \"{fp}\" (layer \"F.Cu\") (at {x} 10) (property \"Reference\" \"{r}\") (property \"Value\" \"100n\") (sheetname \"/\") {pads})");
            let mut src = String::from("(kicad_pcb (version 20241229) (generator test) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))");
            src += &part("U1", "Package_QFP:LQFP-48", 10.0, [
                pad("1", 0.0, "+3V3", "(pinfunction \"VDD_1\") (pintype \"power_in\")"),
                pad("2", 20.0, "+3V3", "(pinfunction \"VDD_2\") (pintype \"passive\")"),
                pad("3", 40.0, "+3V3", "(pinfunction \"BOOT\") (pintype \"passive\")"),
                pad("4", 1.0, "GND", "(pinfunction \"VSS\") (pintype \"power_in\")"),
            ].concat());
            for (r, x) in [("C1", 31.0), ("C2", c2)] {
                src += &part(r, "Capacitor_SMD:C_0402_1005Metric", x, format!("{}{}", pad("1", 0.0, "+3V3", ""), pad("2", 1.0, "GND", "")));
            }
            crate::kicad::parse(&(src + ")")).unwrap().0
        };
        assert!(review(&board(11.0)).is_empty(), "{:?}", review(&board(11.0)));
        let said = review(&board(32.0));
        assert!(said.len() == 1 && said[0].contains("U1 pin 1 VDD_1 (+3V3) has no bypass"), "{said:?}");
        let b = board(11.0);
        let to: std::collections::BTreeSet<String> = ties(&b).iter().map(|t| b.parts[t.to].pads[t.to_pad].name.clone()).collect();
        assert_eq!(to.into_iter().collect::<Vec<_>>(), ["1", "2"]);
    }

    /// Two chips on one rail: C1 and C2 by their references would be shared out in turn; the
    /// owners say C1 is U2's and C2 is U1's, and a Serves field on C3 names U2's pin 1.
    #[test]
    fn the_owner_decides_which_chip_a_capacitor_serves() {
        let nets = ["+3V3", "GND"];
        let mut src = String::from("(kicad_pcb (version 20240108) (generator test) (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal) (44 \"Edge.Cuts\" user)) (net 0 \"\")");
        for (i, n) in nets.iter().enumerate() {
            src += &format!(" (net {} \"{n}\")", i + 1);
        }
        let pad = |name: &str, x: f64, net: usize| format!("(pad \"{name}\" smd rect (at {x} 0) (size 0.5 0.5) (layers \"F.Cu\") (net {net} \"{}\"))", nets[net - 1]);
        let part = |r: &str, fp: &str, x: f64, extra: &str, pads: String| format!(" (footprint \"{fp}\" (layer \"F.Cu\") (at {x} 10) (property \"Reference\" \"{r}\") (property \"Value\" \"x\") {extra} (sheetname \"/\") {pads})");
        src += &part("U1", "Package_SO:SOIC-8", 10.0, "", format!("{}{}{}", pad("1", 0.0, 1), pad("2", 1.0, 2), pad("3", 2.0, 2)));
        src += &part("U2", "Package_SO:SOIC-8", 40.0, "", format!("{}{}{}", pad("1", 0.0, 1), pad("2", 1.0, 2), pad("3", 2.0, 2)));
        src += &part("C1", "Capacitor_SMD:C_0402_1005Metric", 12.0, "", format!("{}{}", pad("1", 0.0, 1), pad("2", 1.0, 2)));
        src += &part("C2", "Capacitor_SMD:C_0402_1005Metric", 42.0, "", format!("{}{}", pad("1", 0.0, 1), pad("2", 1.0, 2)));
        src += &part("C3", "Capacitor_SMD:C_0402_1005Metric", 25.0, "(property \"Serves\" \"U2.1\")", format!("{}{}", pad("1", 0.0, 1), pad("2", 1.0, 2)));
        src += ")";
        let (mut b, _) = crate::kicad::parse(&src).unwrap();
        b.owners.insert("C1".into(), ("U2".into(), None, "schematic"));
        b.owners.insert("C2".into(), ("U1".into(), None, "schematic"));
        let refs = |i: usize| b.parts[i].refdes.clone();
        let t: Vec<(String, String)> = ties(&b).iter().map(|t| (refs(t.part), refs(t.to))).collect();
        for want in [("C1", "U2"), ("C2", "U1"), ("C3", "U2")] {
            assert!(t.contains(&(want.0.into(), want.1.into())), "{t:?}");
        }
        let said = review(&b).join("\n");
        assert!(said.contains("C1 (x, +3V3) is") && said.contains("from U2 pin 1") && said.contains("drawn nearest U2"), "{said}");
        assert!(said.contains("C3 (x, +3V3) is") && said.contains("(its Serves field)"), "{said}");
    }
}
