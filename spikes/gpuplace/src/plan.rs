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
