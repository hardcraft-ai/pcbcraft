// SPDX-License-Identifier: Apache-2.0
//! What would get the links left open routed (GitHub #33). The open links fall into kinds, and
//! each kind has its own cure: a link a zone of its net joins needs the zones filled; one with a
//! pad walled in at an end, by pads or locked copper, needs room by that pad, and more layers do
//! not help it; the rest have pads that can be left and found no way through, which is what more
//! signal layers, a larger board or another placement cure.

use crate::board::Board;
use crate::drc;
use crate::geom::Pt;
use crate::route::{self, LayerRole, RouteParams};

/// The open links of a board by what would cure them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cures {
    /// Links a zone of the net joins once it is filled.
    pub fill: usize,
    /// Links with a pad walled in at an end by what no routing moves: pads, locked copper.
    pub walled: usize,
    /// Those pads, as (part, pad).
    pub walled_pads: Vec<(usize, usize)>,
    /// Links with an end off the board, and the parts that stand there.
    pub off: usize,
    pub off_parts: Vec<usize>,
    /// Links whose pads can be left, with no way found between them.
    pub room: usize,
    /// Those links, end to end.
    pub room_links: Vec<(Pt, Pt)>,
}

impl Cures {
    pub fn links(&self) -> usize {
        self.fill + self.off + self.walled + self.room
    }

    /// What a routing left undone, all of it and the open links of that, without the links a fill
    /// joins: those are closed for nothing, and a larger board or more layers are not paid for them.
    pub fn beside_fill(&self, undone: (usize, usize)) -> (usize, usize) {
        (undone.0.saturating_sub(self.fill), undone.1.saturating_sub(self.fill))
    }
}

/// The open links of `b`, which `chk` is the check of, by their cures. A zone that is not filled
/// counts as poured over its whole outline, as `route --link open` takes it: what that joins, a
/// fill may join.
pub fn cures(b: &Board, chk: &drc::Report) -> Cures {
    let mut c = Cures::default();
    if chk.unconnected.is_empty() {
        return c;
    }
    let waiting: Vec<usize> = chk.unconnected.iter().map(|u| u.0).filter(|n| b.zones.iter().any(|z| z.net == *n && z.fills.is_empty())).collect();
    let poured = (!waiting.is_empty()).then(|| {
        let mut p = b.clone();
        let nl = b.layers.len();
        for z in p.zones.iter_mut().filter(|z| z.fills.is_empty() && waiting.contains(&z.net)) {
            z.fills = (0..nl).filter(|l| z.layers & (1 << l) != 0).flat_map(|l| z.polys.iter().map(move |q| (l, q.clone()))).collect();
        }
        drc::check(&p)
    });
    let left = poured.as_ref().unwrap_or(chk);
    c.fill = chk.missing_links().saturating_sub(left.missing_links());
    let pads = b.abs_pads();
    // Walled in by what stays whatever the routing: pads, locked copper, the edge. A pad shut in
    // by routed copper of other nets is short of room, and another routing may free it.
    let mut bare = b.clone();
    bare.tracks.retain(|t| t.locked);
    bare.vias.retain(|v| v.locked);
    for &(net, _) in &left.unconnected {
        let walled = crate::link::walled_pads(&bare, left, net);
        for &(p, q, _) in left.airwires.iter().filter(|w| w.2 == net) {
            let at_wall = |end| pads.iter().any(|ap| ap.net == net && walled.contains(&(ap.part, ap.pad)) && ap.shape.sdf(end) <= 1e-6);
            let off: Vec<usize> = pads.iter().filter(|ap| ap.net == net && [p, q].iter().any(|e| !b.holds(*e) && ap.shape.sdf(*e) <= 1e-6)).map(|ap| ap.part).collect();
            if !off.is_empty() {
                c.off += 1;
                c.off_parts.extend(off);
            } else if at_wall(p) || at_wall(q) {
                c.walled += 1;
            } else {
                c.room += 1;
                c.room_links.push((p, q));
            }
        }
        for w in walled {
            if !c.walled_pads.contains(&w) {
                c.walled_pads.push(w);
            }
        }
    }
    c.off_parts.sort_unstable();
    c.off_parts.dedup();
    c
}

/// The lines `route` ends with when links are left open: each kind with its count and its cure,
/// and for the links short of room the commands that try two more layers beside the board.
pub fn lines(b: &Board, c: &Cures, params: &RouteParams, board: &str) -> Vec<String> {
    if c.links() == 0 {
        return Vec::new();
    }
    let mut out = vec![format!("cure       {} link(s) open, by what would get them routed:", c.links())];
    if c.fill > 0 {
        out.push(format!("  fill       {}: a zone of the net reaches both ends and is not filled: pcbcraft fill {board}", c.fill));
    }
    if c.off > 0 {
        let names: Vec<&str> = c.off_parts.iter().map(|&i| b.parts[i].refdes.as_str()).collect();
        out.push(format!("  off board  {}: a pad at an end lies outside the board's outline ({}): no routing reaches it. Move the part onto the board, or the outline round it", c.off, names.join(", ")));
    }
    if c.walled > 0 {
        let names: Vec<String> = c.walled_pads.iter().take(6).map(|&(p, d)| format!("{}.{}", b.parts[p].refdes, b.parts[p].pads[d].name)).collect();
        let more = if c.walled_pads.len() > 6 { " …" } else { "" };
        out.push(format!(
            "  walled     {}: a pad at an end has no way out on its layer past the pads and locked copper round it ({}{more}; pcbcraft exits {board} REF.PAD says by what): room by the pad, or a via beside it or in it (route --learn 3). More layers will not help these",
            c.walled,
            names.join(", ")
        ));
    }
    if c.room > 0 {
        let nl = b.layers.len();
        let signal = route::roles_for(b, params).iter().filter(|r| **r != LayerRole::Plane).count();
        let trial = if nl < 16 {
            format!(". To try {} beside the board: pcbcraft layers {board} {} -o trial.kicad_pcb, then route trial.kicad_pcb the same way and compare; route --layers-to {} does both and keeps the better", nl + 2, nl + 2, nl + 2)
        } else {
            String::new()
        };
        out.push(format!("  room       {}: their pads can be left, and no way through was found: more signal layers (now {signal} of {nl}), a larger board or another placement{trial}", c.room));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kicad;

    /// Three nets left open: one a zone would join, one with a pad shut in by another net's
    /// copper, one with nothing in its way.
    #[test]
    fn open_links_are_sorted_by_their_cure() {
        let text = r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND") (net 2 "IN") (net 3 "FREE") (net 4 "WALL")
  (gr_rect (start 0 0) (end 40 30) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  (footprint "pad" (layer "F.Cu") (at 5 5) (property "Reference" "G1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "GND")))
  (footprint "pad" (layer "F.Cu") (at 15 5) (property "Reference" "G2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "GND")))
  (footprint "pad" (layer "F.Cu") (at 30 20) (property "Reference" "U1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 2 "IN")))
  (footprint "pad" (layer "F.Cu") (at 10 20) (property "Reference" "U2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 0.6 0.6) (layers "F.Cu" "F.Mask") (net 2 "IN")))
  (footprint "pad" (layer "F.Cu") (at 5 26) (property "Reference" "F1" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 3 "FREE")))
  (footprint "pad" (layer "F.Cu") (at 15 26) (property "Reference" "F2" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 3 "FREE")))
  (segment (start 28.9 18.9) (end 31.1 18.9) (width 0.2) (layer "F.Cu") (net 4) (locked yes) (uuid "w1"))
  (segment (start 31.1 18.9) (end 31.1 21.1) (width 0.2) (layer "F.Cu") (net 4) (locked yes) (uuid "w2"))
  (segment (start 31.1 21.1) (end 28.9 21.1) (width 0.2) (layer "F.Cu") (net 4) (locked yes) (uuid "w3"))
  (segment (start 28.9 21.1) (end 28.9 18.9) (width 0.2) (layer "F.Cu") (net 4) (locked yes) (uuid "w4"))
  (zone (net 1) (net_name "GND") (layer "F.Cu") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2)
    (fill (thermal_gap 0.3) (thermal_bridge_width 0.3))
    (polygon (pts (xy 2 2) (xy 18 2) (xy 18 8) (xy 2 8))))
)"#;
        let (b, _) = kicad::parse(text).unwrap();
        let chk = drc::check(&b);
        assert_eq!(chk.missing_links(), 3, "{:?}", chk.unconnected);
        let c = cures(&b, &chk);
        assert_eq!((c.fill, c.walled, c.room), (1, 1, 1), "{c:?}");
        let u1 = b.parts.iter().position(|p| p.refdes == "U1").unwrap();
        assert_eq!(c.walled_pads, vec![(u1, 0)]);
        let l = lines(&b, &c, &RouteParams::default(), "board.kicad_pcb");
        assert_eq!(l.len(), 4, "{l:?}");
        assert!(l[1].contains("pcbcraft fill board.kicad_pcb") && l[2].contains("U1.1") && l[3].contains("now 2 of 2") && l[3].contains("layers board.kicad_pcb 4"), "{l:?}");
        // A step to a larger board or more layers is weighed by the links left when it is filled.
        let open = chk.missing_links();
        assert_eq!(c.beside_fill((open + 5, open)), (open + 5 - c.fill, open - c.fill));
        assert_eq!(c.beside_fill((0, 0)), (0, 0));
    }

    /// A part left outside the outline is no want of room.
    #[test]
    fn a_link_to_a_part_off_the_board_is_told_as_such() {
        let part = |r: &str, x: f64| format!(r#"(footprint "pad" (layer "F.Cu") (at {x} 5) (property "Reference" "{r}" (at 0 -1.5) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net 1 "A")))"#);
        let text = format!(r#"(kicad_pcb (version 20241229) (generator "test")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 0 "") (net 1 "A")
  (gr_rect (start 0 0) (end 20 10) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
  {} {} {})"#, part("J1", 5.0), part("J2", 15.0), part("J3", 21.5));
        let (b, _) = kicad::parse(&text).unwrap();
        let c = cures(&b, &drc::check(&b));
        assert_eq!((c.off, c.room, c.links()), (1, 1, 2), "{c:?}");
        let said = lines(&b, &c, &RouteParams::default(), "x.kicad_pcb").join("\n");
        assert!(said.contains("off board  1") && said.contains("(J3)"), "{said}");
    }
}
