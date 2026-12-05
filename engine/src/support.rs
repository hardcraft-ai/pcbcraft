// SPDX-License-Identifier: Apache-2.0
//! The parts that serve a chip, at the chip: a bypass capacitor by the supply pin it serves, a
//! crystal by the processor pins it drives and its load capacitors by the crystal. Far off, the
//! track between them is an inductor and an antenna, and the part does little of what it is for.
//! Read from the board alone: a capacitor belongs to the chip of its own sheet that has a supply
//! pin on the capacitor's net; a crystal to the chip its pins go to. Distances are pad centre to
//! pad centre, so the limits are what a hand-placed board meets with room for its tracks: past
//! them the part is in the wrong place, not merely a little loose.

use crate::board::*;
use crate::geom::*;

/// A small bypass capacitor (0201 to 0603) wants to be this near its pin, mm.
pub const BYPASS: f64 = 5.0;
/// A bigger one (0805 and up, or a package with no size in its name), mm.
pub const BULK: f64 = 10.0;
/// A crystal from the chip's pins, mm.
pub const CRYSTAL: f64 = 8.0;
/// A load capacitor from its crystal, mm.
pub const LOAD: f64 = 6.0;

/// The reference without a panel's board prefix: T-C165 is C165.
fn own_ref(r: &str) -> &str {
    r.rsplit_once('-').map(|(_, b)| b).unwrap_or(r)
}

fn prefix(r: &str) -> String {
    own_ref(r).chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_uppercase()
}

fn short(name: &str) -> String {
    name.rsplit('/').next().unwrap_or(name).to_uppercase()
}

fn is_ground(name: &str) -> bool {
    let s = short(name);
    let s = s.split_once('-').filter(|(a, _)| a.len() == 1).map(|(_, b)| b.to_string()).unwrap_or(s);
    let numbered = s.strip_prefix("GND").is_some_and(|rest| rest.is_empty() || rest.starts_with('_') || rest.chars().all(|c| c.is_ascii_digit()));
    matches!(s.as_str(), "GNDD" | "GNDA" | "AGND" | "DGND" | "PGND" | "VSS" | "VSSA" | "GROUND" | "0V" | "EARTH") || numbered
}

/// A supply by its name, for boards whose pads do not say which pins are supply pins.
fn named_supply(name: &str) -> bool {
    let s = short(name);
    let rail = (s.starts_with('+') || s.starts_with('-')) && s.chars().nth(1).is_some_and(|c| c.is_ascii_digit());
    let bare: String = s.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    rail || ["VCC", "VDD", "VBAT", "VBUS", "VIN", "VSYS", "VCAP", "3V3", "1V8", "5V0", "12V"].iter().any(|k| bare.contains(k)) || matches!(s.as_str(), "5V" | "3V" | "12V" | "24V")
}

fn is_chip(p: &Part) -> bool {
    matches!(prefix(&p.refdes).as_str(), "U" | "IC") && p.pads.len() >= 3
}

fn is_crystal(p: &Part) -> bool {
    let fp = p.footprint.to_lowercase();
    let pre = prefix(&p.refdes);
    (pre == "Y" || pre == "X" || pre == "XTAL") && (fp.contains("crystal") || fp.contains("xtal") || p.value.to_lowercase().contains("hz") || pre == "Y")
}

fn is_cap(p: &Part) -> bool {
    prefix(&p.refdes) == "C" && p.pads.len() == 2
}

/// Where each pad is on the board.
fn pads_at(p: &Part) -> Vec<(usize, Pt, &Pad)> {
    p.pads.iter().map(|q| (q.net, p.to_abs(q.pos), q)).collect()
}

/// A note for each part that is too far from the pin it serves, the farthest out first.
pub fn review(board: &Board) -> Vec<String> {
    let mut out: Vec<(f64, String)> = Vec::new();
    let name = |n: usize| board.net_name(n).to_string();
    let chips: Vec<&Part> = board.parts.iter().filter(|p| is_chip(p)).collect();
    let crystals: Vec<&Part> = board.parts.iter().filter(|p| is_crystal(p)).collect();
    // Nets a crystal drives: its pins that are not ground.
    let mut crystal_nets: Vec<(usize, &Part, Pt)> = Vec::new();
    for y in &crystals {
        for (n, at, _) in pads_at(y) {
            if n != 0 && !is_ground(&name(n)) {
                crystal_nets.push((n, y, at));
            }
        }
    }

    // Crystals: to the nearest chip pin on one of their nets.
    for y in &crystals {
        let mut best: Option<(f64, &Part, String)> = None;
        for (n, at, _) in pads_at(y) {
            if n == 0 || is_ground(&name(n)) {
                continue;
            }
            for c in &chips {
                for (m, cat, q) in pads_at(c) {
                    if m == n {
                        let d = at.dist(cat);
                        if best.as_ref().is_none_or(|b| d < b.0) {
                            best = Some((d, c, q.name.clone()));
                        }
                    }
                }
            }
        }
        if let Some((d, c, pin)) = best {
            if d > CRYSTAL + 0.05 {
                out.push((d / CRYSTAL, format!("{} ({}) is {:.1} mm from {} pin {pin}: a crystal wants to be within {CRYSTAL} mm", y.refdes, y.value, d, c.refdes)));
            }
        }
    }

    for p in board.parts.iter().filter(|p| is_cap(p)) {
        let at = pads_at(p);
        let (a, b) = (&at[0], &at[1]);
        // One end on ground, the other on the net it serves.
        let (n, end) = match (is_ground(&name(a.0)), is_ground(&name(b.0))) {
            (true, false) => (b.0, b.1),
            (false, true) => (a.0, a.1),
            _ => continue,
        };
        if n == 0 {
            continue;
        }
        // A crystal's load capacitor: by the crystal.
        if let Some((_, y, yat)) = crystal_nets.iter().filter(|c| c.0 == n).min_by(|x, z| x.2.dist(end).total_cmp(&z.2.dist(end))) {
            let d = yat.dist(end);
            if d > LOAD + 0.05 {
                out.push((d / LOAD, format!("{} ({}) is {:.1} mm from crystal {}: a load capacitor wants to be within {LOAD} mm", p.refdes, p.value, d, y.refdes)));
            }
            continue;
        }
        // A bypass capacitor: by the nearest supply pin on its net of a chip on its own sheet.
        let supply = named_supply(&name(n));
        let mut best: Option<(f64, &Part, String)> = None;
        for c in chips.iter().filter(|c| c.sheet == p.sheet) {
            for (m, cat, q) in pads_at(c) {
                if m == n && (q.power || supply || q.func.to_uppercase().contains("VCAP")) {
                    let d = end.dist(cat);
                    if best.as_ref().is_none_or(|bb| d < bb.0) {
                        best = Some((d, c, q.name.clone()));
                    }
                }
            }
        }
        let Some((d, c, pin)) = best else { continue };
        let small = matches!(crate::parts::chip_size(&p.footprint).as_deref(), Some("0201" | "0402" | "0603"));
        let limit = if small { BYPASS } else { BULK };
        if d > limit + 0.05 {
            out.push((d / limit, format!(
                "{} ({}, {}) is {:.1} mm from {} pin {pin}: a {} capacitor wants to be within {limit} mm",
                p.refdes,
                p.value,
                short(&name(n)),
                d,
                c.refdes,
                if small { "bypass" } else { "bulk" }
            )));
        }
    }
    // The farthest out first.
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.into_iter().map(|(_, s)| s).collect()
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
    }
}
