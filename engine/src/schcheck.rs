//! What is wrong with a sheet as it is drawn, with the place of each thing. Looked at only:
//! nothing is changed.

use super::*;

/// One thing found on a sheet: what it is, in words, and where.
#[derive(Clone, Debug)]
pub struct Seen {
    pub what: String,
    pub at: (f64, f64),
}

/// The middle of the piece of a wire that lies inside a box, if any does.
pub(super) fn inside(a: P, b: P, r: &[f64; 4]) -> Option<P> {
    let d = (b.0 - a.0, b.1 - a.1);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-d.0, a.0 - r[0]), (d.0, r[2] - a.0), (-d.1, a.1 - r[1]), (d.1, r[3] - a.1)] {
        if p.abs() < 1e-9 {
            if q <= 0.0 {
                return None;
            }
        } else if p < 0.0 {
            t0 = t0.max(q / p);
        } else {
            t1 = t1.min(q / p);
        }
    }
    let len = d.0.hypot(d.1) * (t1 - t0);
    (len > 0.05).then(|| (a.0 + d.0 * (t0 + t1) / 2.0, a.1 + d.1 * (t0 + t1) / 2.0))
}

/// The room a label's name surely takes as KiCad draws it: narrower than what a new label is
/// given room for, so that only a wire that is on the name is said to be.
fn drawn(it: &Sx) -> [f64; 4] {
    let (x, y, a) = at3(it);
    let size = label_size(it);
    let n = it.text(1).unwrap_or("").chars().count() as f64;
    let (len, lo, hi) = if it.head() == "label" { (n * 0.85 * size, -1.5 * size, -0.25 * size) } else { ((n * 0.85 + 1.3) * size, -size, size) };
    match (a.round() as i64).rem_euclid(360) {
        0 => [x, y + lo, x + len, y + hi],
        180 => [x - len, y + lo, x, y + hi],
        90 => [x + lo, y - len, x + hi, y],
        _ => [x + lo, y, x + hi, y + len],
    }
}

impl Doc {
    /// What each part takes on the page: its place among the items, what to call it, and the
    /// box of its body without the pins. A supply symbol is all body.
    pub(super) fn bodies(&self) -> Vec<(usize, String, [f64; 4])> {
        let mut v: Vec<(usize, String, [f64; 4])> = self.drawings().into_iter().filter_map(|d| d.body.map(|b| (d.item, d.reference, b))).collect();
        v.extend(self.placed().into_iter().filter(|p| p.power).map(|p| (p.item, format!("the {} symbol {}", p.value, p.reference), p.bbox)));
        v
    }

    /// Parts drawn on each other: both by name, and the middle of what they share. The units of
    /// one part may lie on each other (a supply unit on its amplifier).
    pub fn parts_on_each_other(&self) -> Vec<Seen> {
        let b = self.bodies();
        let mut out = Vec::new();
        for (n, (_, an, a)) in b.iter().enumerate() {
            let inner = [a[0] + 0.2, a[1] + 0.2, a[2] - 0.2, a[3] - 0.2];
            if inner[0] >= inner[2] || inner[1] >= inner[3] {
                continue;
            }
            for (_, bn, r) in &b[n + 1..] {
                if an != bn && overlaps(&inner, r) {
                    let at = ((inner[0].max(r[0]) + inner[2].min(r[2])) / 2.0, (inner[1].max(r[1]) + inner[3].min(r[3])) / 2.0);
                    out.push(Seen { what: format!("{an} lies on {bn}"), at });
                }
            }
        }
        out
    }

    /// Wires drawn through a part, through a sheet's box, or over the name of a label that is
    /// not theirs. A wire that leaves a pin the way the pin points is on its way out, wherever
    /// in the symbol's drawing the pin ends.
    pub fn wires_through(&self) -> Vec<Seen> {
        let segs = self.wire_segs();
        let mut out = Vec::new();
        for p in self.placed().iter().filter(|p| !p.power) {
            let r = [p.bbox[0] + 0.3, p.bbox[1] + 0.3, p.bbox[2] - 0.3, p.bbox[3] - 0.3];
            if r[0] >= r[2] || r[1] >= r[3] {
                continue;
            }
            for (a, b) in &segs {
                let leaves = |from: &P, to: &P| {
                    p.pins.iter().any(|q| {
                        let d = (to.0 - from.0, to.1 - from.1);
                        k(q.x, q.y) == k(from.0, from.1) && d.0 * q.out.0 + d.1 * q.out.1 > 0.0 && (d.0 * q.out.1 - d.1 * q.out.0).abs() < 0.01
                    })
                };
                if leaves(a, b) || leaves(b, a) {
                    continue;
                }
                if let Some(at) = inside(*a, *b, &r) {
                    out.push(Seen { what: format!("a wire goes through {}", p.reference), at });
                }
            }
        }
        for it in self.items() {
            match it.head() {
                "sheet" => {
                    let (x, y, _) = at3(it);
                    let s = it.child("size").map(|s| (num(s, 1), num(s, 2))).unwrap_or((0.0, 0.0));
                    let name = prop(it, "Sheetname").unwrap_or("").to_string();
                    for (a, b) in &segs {
                        if let Some(at) = inside(*a, *b, &[x + 0.3, y + 0.3, x + s.0 - 0.3, y + s.1 - 0.3]) {
                            out.push(Seen { what: format!("a wire goes through the sheet {name}"), at });
                        }
                    }
                }
                "label" | "global_label" | "hierarchical_label" => {
                    let (x, y, _) = at3(it);
                    let room = tight(drawn(it));
                    for (a, b) in &segs {
                        if on_segment((x, y), *a, *b) {
                            continue;
                        }
                        if let Some(at) = inside(*a, *b, &room) {
                            out.push(Seen { what: format!("a wire goes over the label {}", it.text(1).unwrap_or("")), at });
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }
}
