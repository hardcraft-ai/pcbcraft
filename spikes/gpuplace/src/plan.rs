// SPDX-License-Identifier: Apache-2.0
//! The plan of a placement as a text a person (or an AI with them) reads and changes before the
//! placer runs: which parts go together as macros, which parts are bound to which board edge, which
//! stay where they are. `--plan-out FILE` writes what was inferred, `--plan FILE` runs from it.
//!
//! ```text
//! # comments
//! macro J1: U5 D2 D3 C20      the anchor, then its members
//! edge J1 left                left, top, right or bottom; turned as drawn, free along the edge
//! lock K1 K2                  stay where the board has them
//! ```

#[derive(Debug, Default, Clone)]
pub struct Plan {
    pub macros: Vec<(String, Vec<String>)>,
    pub edges: Vec<(String, u32)>,
    pub locks: Vec<String>,
    /// Whether the file had a word on macros at all (`macro` lines or `macros none`): then they
    /// come from it and are not inferred.
    pub has_macros: bool,
    pub has_edges: bool,
}

pub const EDGES: [&str; 4] = ["left", "top", "right", "bottom"];

pub fn parse(text: &str) -> Result<Plan, String> {
    let mut p = Plan::default();
    for (n, line) in text.lines().enumerate() {
        let l = line.split('#').next().unwrap_or("").trim();
        if l.is_empty() {
            continue;
        }
        let mut w = l.split_whitespace();
        match w.next() {
            Some("macro") => {
                let rest = l["macro".len()..].trim();
                let (a, m) = rest.split_once(':').ok_or(format!("line {}: macro ANCHOR: MEMBERS", n + 1))?;
                p.macros.push((a.trim().to_string(), m.split_whitespace().map(String::from).collect()));
                p.has_macros = true;
            }
            Some("macros") if w.next() == Some("none") => p.has_macros = true,
            Some("edges") if w.next() == Some("none") => p.has_edges = true,
            Some("edge") => {
                let (r, e) = (w.next(), w.next());
                let k = e.and_then(|e| EDGES.iter().position(|x| *x == e)).ok_or(format!("line {}: edge REF left|top|right|bottom", n + 1))?;
                p.edges.push((r.unwrap_or_default().to_string(), k as u32 + 1));
                p.has_edges = true;
            }
            Some("lock") => p.locks.extend(w.map(String::from)),
            _ => return Err(format!("line {}: not understood: {l}", n + 1)),
        }
    }
    Ok(p)
}

/// What the schematic says, as fields of the symbols (KiCad carries them to the footprints when
/// the board is updated from the schematic):
///
/// - `PCBCraft Group` = a name: the parts with the same name are one macro, round the one bound to an
///   edge if there is one, else the one of most pins. `none`: never put in a macro by the inference.
/// - `PCBCraft Edge` = left, top, right or bottom: the part is bound to that edge.
///
/// The edges KiCad's component classes wish for (`class_edges`, as the engine reads them) count as
/// the same. Returns the plan and the parts kept out of macros.
pub fn from_fields(board: &pcbcraft::board::Board, class_edges: &[(String, String)]) -> (Plan, Vec<String>) {
    let mut p = Plan::default();
    let mut none = Vec::new();
    let mut groups: std::collections::BTreeMap<String, Vec<usize>> = Default::default();
    for (i, part) in board.parts.iter().enumerate() {
        match part.field("PCBCraft Group").map(str::trim) {
            Some(g) if g.eq_ignore_ascii_case("none") => none.push(part.refdes.clone()),
            Some(g) => groups.entry(g.to_string()).or_default().push(i),
            None => {}
        }
        let e = part.field("PCBCraft Edge").map(|e| e.trim().to_ascii_lowercase()).or_else(|| class_edges.iter().find(|w| part.classes.contains(&w.0)).map(|w| w.1.to_ascii_lowercase()));
        if let Some(k) = e.and_then(|e| EDGES.iter().position(|x| *x == e)) {
            p.edges.push((part.refdes.clone(), k as u32 + 1));
        }
    }
    for (_, mut m) in groups {
        if m.len() < 2 {
            continue;
        }
        // The anchor: a part bound to an edge if there is one (the macro is bound through it), else
        // the one of most pins.
        let edged = |i: &usize| p.edges.iter().any(|e| e.0 == board.parts[*i].refdes);
        m.sort_by_key(|i| (!edged(i), std::cmp::Reverse(board.parts[*i].pads.len())));
        let r = |i: usize| board.parts[i].refdes.clone();
        p.macros.push((r(m[0]), m[1..].iter().map(|&i| r(i)).collect()));
    }
    p.has_macros = !p.macros.is_empty();
    p.has_edges = !p.edges.is_empty();
    (p, none)
}
