// SPDX-License-Identifier: Apache-2.0
//! Placement groups to propose: parts that belong together and are best placed together (a
//! regulator and its capacitors, a relay and its transistor, a level shifter by its connector),
//! and connectors that stand at an edge, read from the nets and from where the parts are drawn.
//!
//! What is proposed is only a proposal. A person (with their AI, skill `placement-groups`) looks it
//! over, changes it and writes what they agree on into the schematic as the fields `PCBCraft
//! Group` and `PCBCraft Edge` (`pcbcraft schematic group / edge`); placement reads those
//! (place.rs, classes::field_groups). Parts the schematic has grouped already, or kept out with
//! `none`, are left as they are and not proposed again.

use crate::board::{Board, NO_NET};
use crate::classes::{field_edge, EDGES, GROUP_FIELD};
use crate::names;

/// How eager the proposal is.
#[derive(Clone, Debug)]
pub struct Opts {
    /// How much of a small part's own nets must reach the one other part for it to join that part.
    pub share: f64,
    /// A net of more pins than this goes everywhere and says nothing of belonging.
    pub wide: usize,
    /// Only parts of at most so many pins join another.
    pub max_pins: usize,
    /// A part of at most `conn_pins` pins joins the connector that takes this much of its own
    /// nets (0: never): a level shifter, an ESD array, series resistors by their connector.
    pub conn: f64,
    pub conn_pins: usize,
    /// A connector whose body lies within this of the outline's box is proposed for that edge, mm.
    pub edge_near: f64,
}

impl Default for Opts {
    fn default() -> Self {
        Opts { share: 0.8, wide: 6, max_pins: 8, conn: 0.4, conn_pins: 32, edge_near: 2.5 }
    }
}

/// A proposed group: the anchor first, each member with why it joins.
#[derive(Clone, Debug)]
pub struct Proposal {
    pub anchor: usize,
    pub members: Vec<(usize, String)>,
}

/// What the schematic says already, and what is proposed beside it.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// The groups set in the schematic: name, parts (anchor first).
    pub set: Vec<(String, Vec<usize>)>,
    /// Parts the schematic keeps out of groups.
    pub kept_out: Vec<usize>,
    pub proposed: Vec<Proposal>,
    /// Edges set in the schematic, and those proposed: part, index into `EDGES`, why.
    pub edges_set: Vec<(usize, u8)>,
    pub edges_proposed: Vec<(usize, u8, String)>,
    /// Parts with nets in no group, set or proposed, and not kept out: to be looked at.
    pub alone: Vec<usize>,
}

/// Connectors, switches, test points and holes stand where the designer wants them (an edge, the
/// hand): they may gather others but join none.
pub fn fixed_kind(refdes: &str) -> bool {
    matches!(names::prefix(refdes).as_str(), "J" | "P" | "CN" | "X" | "SW" | "S" | "TP" | "H" | "MH" | "BT" | "USB")
}

pub fn propose(board: &Board, o: &Opts) -> Plan {
    let np = board.parts.len();
    let mut plan = Plan { set: crate::classes::field_groups(board), ..Default::default() };
    for (i, p) in board.parts.iter().enumerate() {
        if p.field(GROUP_FIELD).is_some_and(|g| g.trim().eq_ignore_ascii_case("none")) {
            plan.kept_out.push(i);
        }
        if let Some(k) = field_edge(p) {
            plan.edges_set.push((i, k));
        }
    }
    // Parts the schematic has spoken for are neither proposed nor proposed to.
    let mut taken = vec![false; np];
    for &i in plan.set.iter().flat_map(|g| g.1.iter()).chain(&plan.kept_out) {
        taken[i] = true;
    }
    let mut pins_on = vec![0usize; board.nets.len()];
    for d in board.parts.iter().flat_map(|p| &p.pads).filter(|d| d.net != NO_NET) {
        pins_on[d.net] += 1;
    }
    let own = |net: usize| {
        let n = board.net_name(net);
        net != NO_NET && pins_on[net] >= 2 && pins_on[net] <= o.wide && !names::ground(n) && !names::supply(n)
    };
    let free = |i: usize| !taken[i] && !board.parts[i].locked && board.parts[i].pads.iter().any(|d| d.net != NO_NET);
    // A locked part stays where it is, but parts may gather round it (a relay locked under its cover).
    let anchor_ok = |i: usize| !taken[i] && board.parts[i].pads.iter().any(|d| d.net != NO_NET);
    let fixed = |i: usize| fixed_kind(&board.parts[i].refdes);
    let pins = |i: usize| board.parts[i].pads.len();
    let name = |i: usize| board.parts[i].refdes.as_str();

    // Which part each joins, and why.
    let mut join: Vec<Option<(usize, String)>> = vec![None; np];
    for t in crate::support::ties(board) {
        if free(t.part) && anchor_ok(t.to) && !fixed(t.part) && pins(t.part) <= o.max_pins {
            let pad = board.parts[t.to].pads.get(t.to_pad).map(|d| d.name.as_str()).unwrap_or("?");
            join[t.part] = Some((t.to, format!("serves {} pin {pad}", name(t.to))));
        }
    }
    for i in 0..np {
        let small = pins(i) <= o.max_pins;
        if join[i].is_some() || !free(i) || fixed(i) || !(small || o.conn > 0.0 && pins(i) <= o.conn_pins) {
            continue;
        }
        let mut nets: Vec<usize> = board.parts[i].pads.iter().map(|d| d.net).filter(|&n| own(n)).collect();
        nets.sort();
        nets.dedup();
        if nets.is_empty() {
            continue;
        }
        // Per other part, how many of i's own nets reach it.
        let mut reach = vec![0usize; np];
        for &n in &nets {
            for (j, q) in board.parts.iter().enumerate() {
                if j != i && q.pads.iter().any(|d| d.net == n) {
                    reach[j] += 1;
                }
            }
        }
        let of = |j: usize| match (reach[j], nets.len()) {
            (1, 1) => format!("its signal net goes to {}", name(j)),
            (2, 2) => format!("both its signal nets go to {}", name(j)),
            (r, n) if r == n => format!("all {n} of its signal nets go to {}", name(j)),
            (1, n) => format!("1 of its {n} signal nets goes to {}", name(j)),
            (r, n) => format!("{r} of its {n} signal nets go to {}", name(j)),
        };
        if o.conn > 0.0 {
            if let Some(j) = (0..np).filter(|&j| anchor_ok(j) && fixed(j)).max_by_key(|&j| reach[j]) {
                if reach[j] > 0 && reach[j] as f64 >= o.conn * nets.len() as f64 {
                    join[i] = Some((j, format!("{}, a connector: it sits by it", of(j))));
                    continue;
                }
            }
        }
        if !small {
            continue;
        }
        if let Some(j) = (0..np).filter(|&j| anchor_ok(j)).max_by_key(|&j| (reach[j], pins(j))) {
            if reach[j] > 0 && reach[j] as f64 >= o.share * nets.len() as f64 {
                join[i] = Some((j, of(j)));
            }
        }
    }
    // Two that join each other: the one with more pins stays the anchor.
    for i in 0..np {
        if let Some((j, _)) = join[i].clone() {
            if join[j].as_ref().is_some_and(|x| x.0 == i) {
                let keep = if (pins(i), std::cmp::Reverse(i)) >= (pins(j), std::cmp::Reverse(j)) { i } else { j };
                join[keep] = None;
            }
        }
    }
    // Follow the joins to the root: a capacitor that joins a transistor that joins a relay.
    let root = |mut i: usize| {
        for _ in 0..=np {
            match &join[i] {
                Some((j, _)) => i = *j,
                None => break,
            }
        }
        i
    };
    let mut groups: std::collections::BTreeMap<usize, Vec<(usize, String)>> = Default::default();
    for i in 0..np {
        if let Some((_, why)) = &join[i] {
            groups.entry(root(i)).or_default().push((i, why.clone()));
        }
    }
    plan.proposed = groups.into_iter().filter(|(a, m)| m.iter().any(|x| x.0 != *a)).map(|(a, mut m)| {
        m.retain(|x| x.0 != a);
        // In the order of their references: C9 before C10.
        let key = |r: &str| {
            let k = r.find(|c: char| c.is_ascii_digit()).unwrap_or(r.len());
            (r[..k].to_string(), r[k..].parse::<u64>().unwrap_or(0))
        };
        m.sort_by_key(|x| key(&board.parts[x.0].refdes));
        Proposal { anchor: a, members: m }
    }).collect();
    // Biggest first.
    plan.proposed.sort_by_key(|p| (std::cmp::Reverse(p.members.len()), p.anchor));
    let mut placed = taken.clone();
    for p in &plan.proposed {
        placed[p.anchor] = true;
        for m in &p.members {
            placed[m.0] = true;
        }
    }
    plan.alone = (0..np).filter(|&i| !placed[i] && board.parts[i].pads.iter().any(|d| d.net != NO_NET)).collect();

    // Connectors at an edge as drawn, where the schematic names no edge.
    let outline = board.bbox();
    if !board.edges.is_empty() {
        for (i, p) in board.parts.iter().enumerate() {
            if !matches!(names::prefix(&p.refdes).as_str(), "J" | "P" | "CN" | "X" | "USB") || plan.edges_set.iter().any(|e| e.0 == i) {
                continue;
            }
            let b = p.abs_body();
            // Distance to each edge of the outline's box, in the order of `EDGES`.
            let d = [b.lo.y - outline.lo.y, outline.hi.y - b.hi.y, b.lo.x - outline.lo.x, outline.hi.x - b.hi.x];
            let (k, dk) = d.iter().enumerate().min_by(|x, y| x.1.total_cmp(y.1)).unwrap();
            if *dk < o.edge_near {
                plan.edges_proposed.push((i, k as u8, format!("drawn {:.1} mm from the {} edge", dk.max(0.0), EDGES[k])));
            }
        }
    }
    plan
}

/// A name for a proposed group: its anchor's reference, small (`u8`, `j1`). The person and their AI
/// give it a better one when they agree it (`buck`, `usb-in`, `shifter-j1`).
pub fn name_for(board: &Board, anchor: usize) -> String {
    board.parts[anchor].refdes.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board() -> Board {
        // pads: (net number, net name) at x steps; the part at (x, y).
        let fp = |r: &str, at: (f64, f64), extra: &str, nets: &[usize]| {
            let p: String = nets.iter().enumerate().map(|(k, n)| format!(r#"(pad "{}" smd rect (at {} 0) (size 0.5 0.5) (layers "F.Cu") (net {n} "N{n}"))"#, k + 1, k as f64)).collect();
            format!(r#"(footprint "x" (layer "F.Cu") (at {} {}) (property "Reference" "{r}") {extra} {p})"#, at.0, at.1)
        };
        let nets: String = (1..=12).map(|n| format!(r#"(net {n} "N{n}")"#)).collect();
        let edges = r#"(gr_line (start 0 0) (end 50 0) (layer "Edge.Cuts")) (gr_line (start 50 0) (end 50 40) (layer "Edge.Cuts")) (gr_line (start 50 40) (end 0 40) (layer "Edge.Cuts")) (gr_line (start 0 40) (end 0 0) (layer "Edge.Cuts"))"#;
        let parts = [
            fp("U1", (20.0, 20.0), "", &[1, 2, 3, 4, 5, 6, 7, 8]),
            fp("R1", (25.0, 25.0), "", &[1, 2]),
            fp("R2", (26.0, 25.0), r#"(property "PCBCraft Group" "none")"#, &[3, 4]),
            fp("J1", (1.5, 20.0), "", &[9, 10, 11, 12]),
            fp("D1", (8.0, 20.0), "", &[9, 10, 11, 12]),
            fp("R3", (30.0, 30.0), r#"(property "PCBCraft Group" "pull")"#, &[5, 6]),
            fp("R4", (31.0, 30.0), r#"(property "PCBCraft Group" "pull")"#, &[5, 7]),
        ];
        let text = format!(r#"(kicad_pcb (version 20240108) (net 0 "") {nets} {edges} {})"#, parts.join(" "));
        crate::kicad::from_texts(&text, None, None).unwrap().0
    }

    #[test]
    fn proposes_round_what_is_set() {
        let b = board();
        let plan = propose(&b, &Opts::default());
        let r = |i: usize| b.parts[i].refdes.as_str();
        // Set in the schematic: listed, not proposed again; `none` kept out.
        assert_eq!(plan.set.len(), 1);
        assert_eq!(plan.kept_out.iter().map(|&i| r(i)).collect::<Vec<_>>(), ["R2"]);
        let groups: Vec<(&str, Vec<&str>)> = plan.proposed.iter().map(|p| (r(p.anchor), p.members.iter().map(|m| r(m.0)).collect())).collect();
        assert!(groups.contains(&("U1", vec!["R1"])), "{groups:?}");
        assert!(groups.contains(&("J1", vec!["D1"])), "{groups:?}");
        assert!(plan.proposed.iter().all(|p| p.members.iter().all(|m| !["R2", "R3", "R4"].contains(&r(m.0)))));
        // Why, in words.
        let d1 = plan.proposed.iter().flat_map(|p| &p.members).find(|m| r(m.0) == "D1").unwrap();
        assert!(d1.1.contains("all 4 of its signal nets go to J1"), "{}", d1.1);
        // The connector drawn at the left edge.
        assert_eq!(plan.edges_proposed.iter().map(|e| (r(e.0), EDGES[e.1 as usize])).collect::<Vec<_>>(), [("J1", "left")]);
    }
}
