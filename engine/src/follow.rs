// SPDX-License-Identifier: Apache-2.0
//! Following a part's signals out across the board: from each of its pins along the net, through
//! parts of two pins in series (a resistor, a bead, a capacitor in line), to the parts at the far
//! end. What drives an LED is found this way: the LED, its resistor, and the pin of the
//! microcontroller behind it.
//!
//! Supplies and grounds are where following stops: every part touches them, and they say nothing
//! of what drives what.

use crate::board::{Board, NO_NET};

/// How many parts in series are followed through before giving up.
const DEEPEST: usize = 4;

/// A net with more pads than this is a bus or a supply, not a wire to follow.
const CROWD: usize = 12;

/// Which nets are supplies or grounds: by the schematic's power pins, by name, or by a crowd of pads.
pub fn supplies(board: &Board) -> Vec<bool> {
    let mut s = vec![false; board.nets.len()];
    for c in crate::planes::rank(board) {
        s[c.net] = true;
    }
    let mut count = vec![0usize; board.nets.len()];
    for pad in board.parts.iter().flat_map(|p| &p.pads) {
        if pad.net != NO_NET && pad.net < count.len() {
            count[pad.net] += 1;
        }
    }
    for (n, c) in count.iter().enumerate() {
        if *c > CROWD {
            s[n] = true;
        }
    }
    if !s.is_empty() {
        s[NO_NET] = true;
    }
    s
}

/// A pin as a person names it: the part, the pad, and what the schematic calls it.
#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    pub part: usize,
    pub pad: String,
    pub func: String,
}

/// One way out from a pin of the part: the nets and the parts in series, and where it ends.
#[derive(Clone, Debug)]
pub struct Path {
    pub from: Pin,
    /// Net, then part in series, then net ...: the nets are `nets`, the parts between them `through`.
    pub nets: Vec<usize>,
    pub through: Vec<usize>,
    pub end: End,
}

#[derive(Clone, Debug)]
pub enum End {
    /// A pin of a part of more than two pins, or of a part that is not in series.
    Pin(Pin),
    /// A supply or ground: the pin (or a part in series) goes to it.
    Supply(usize),
    /// Nothing more on the net: an open end.
    Open,
    /// Followed too far.
    Far,
}

/// The pads of a part that carry a net, by pad name once.
fn wired(board: &Board, part: usize) -> Vec<(String, usize, String)> {
    let mut out: Vec<(String, usize, String)> = Vec::new();
    for p in &board.parts[part].pads {
        // KiCad names a pin left open `unconnected-(…)`: a net of one pad, no wire.
        if p.net != NO_NET && !board.net_name(p.net).starts_with("unconnected-") && !out.iter().any(|(n, _, _)| *n == p.name) {
            out.push((p.name.clone(), p.net, p.func.clone()));
        }
    }
    out
}

/// Every way out from a part, pin by pin.
pub fn follow(board: &Board, part: usize) -> Vec<Path> {
    let supply = supplies(board);
    let mut out = Vec::new();
    for (pad, net, func) in wired(board, part) {
        let from = Pin { part, pad, func };
        if supply[net] {
            out.push(Path { from, nets: vec![net], through: vec![], end: End::Supply(net) });
            continue;
        }
        walk(board, &supply, &from, vec![net], vec![part], &mut out);
    }
    out
}

fn walk(board: &Board, supply: &[bool], from: &Pin, nets: Vec<usize>, seen: Vec<usize>, out: &mut Vec<Path>) {
    let net = *nets.last().unwrap();
    let through: Vec<usize> = seen[1..].to_vec();
    let mut any = false;
    for (q, part) in board.parts.iter().enumerate() {
        if seen.contains(&q) {
            continue;
        }
        let pins = wired(board, q);
        for (pad, _, func) in pins.iter().filter(|(_, n, _)| *n == net) {
            any = true;
            // A part of two pins in series: on to its other side.
            if pins.len() == 2 && part.pads.len() <= 3 {
                let other = pins.iter().find(|(p, _, _)| p != pad).map(|(_, n, _)| *n).unwrap_or(NO_NET);
                let mut t = through.clone();
                t.push(q);
                if other == net {
                    continue;
                }
                if supply[other] {
                    let mut ns = nets.clone();
                    ns.push(other);
                    out.push(Path { from: from.clone(), nets: ns, through: t, end: End::Supply(other) });
                } else if t.len() >= DEEPEST {
                    out.push(Path { from: from.clone(), nets: nets.clone(), through: t, end: End::Far });
                } else {
                    let mut ns = nets.clone();
                    ns.push(other);
                    let mut s = seen.clone();
                    s.push(q);
                    walk(board, supply, from, ns, s, out);
                }
            } else {
                out.push(Path { from: from.clone(), nets: nets.clone(), through: through.clone(), end: End::Pin(Pin { part: q, pad: pad.clone(), func: func.clone() }) });
            }
        }
    }
    if !any {
        out.push(Path { from: from.clone(), nets, through, end: End::Open });
    }
}

/// A pin as text: `U1.12 PA5`.
pub fn pin_text(board: &Board, p: &Pin) -> String {
    let f = if p.func.is_empty() || p.func == p.pad { String::new() } else { format!(" {}", p.func) };
    format!("{}.{}{f}", board.parts[p.part].refdes, p.pad)
}

/// A way out as a line: `LED1.1 → /LED_K → R5 → /LED_DRV → U1.12 PA5`.
pub fn path_text(board: &Board, p: &Path) -> String {
    let mut s = pin_text(board, &p.from);
    let to_supply = matches!(p.end, End::Supply(_));
    for i in 0..p.nets.len().max(p.through.len()) {
        // The supply a way ends in is told at its end.
        if i < p.nets.len() && !(to_supply && i == p.nets.len() - 1) {
            s.push_str(&format!(" → {}", board.net_name(p.nets[i])));
        }
        if let Some(&q) = p.through.get(i) {
            s.push_str(&format!(" → {}", board.parts[q].refdes));
        }
    }
    match &p.end {
        End::Pin(q) => s.push_str(&format!(" → {}", pin_text(board, q))),
        End::Supply(n) => s.push_str(&format!(" → {} (supply)", board.net_name(*n))),
        End::Open => s.push_str(" (nothing more on it)"),
        End::Far => s.push_str(" … (further than followed)"),
    }
    s
}
