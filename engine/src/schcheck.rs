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
pub(super) fn drawn(it: &Sx) -> [f64; 4] {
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

    /// Wires that turn more than once on their way from one thing to the next: a pin, a name, a
    /// dot where wires meet. A line with no corner or one reads at a glance; a step or a way
    /// round says that something stands out of line. Each with its two ends by name, how often
    /// it turns, and its first corner.
    pub fn bends(&self) -> Vec<Seen> {
        let pts = self.points();
        let at = |key: &(i64, i64)| (key.0 as f64 / 100.0, key.1 as f64 / 100.0);
        // Every wire cut at each point where something is, so that a wire ending on the middle
        // of another meets it at a point of both.
        let mut next: HashMap<(i64, i64), Vec<(i64, i64)>> = HashMap::new();
        for (a, b) in self.wire_segs() {
            let mut on: Vec<(i64, i64)> = pts.keys().filter(|key| on_segment(at(key), a, b)).copied().collect();
            on.sort_by(|p, q| ((p.0 as f64 / 100.0 - a.0).abs() + (p.1 as f64 / 100.0 - a.1).abs()).total_cmp(&((q.0 as f64 / 100.0 - a.0).abs() + (q.1 as f64 / 100.0 - a.1).abs())));
            for w in on.windows(2) {
                next.entry(w[0]).or_default().push(w[1]);
                next.entry(w[1]).or_default().push(w[0]);
            }
        }
        let is_end = |key: &(i64, i64)| next.get(key).is_none_or(|n| n.len() != 2) || pts.get(key).is_some_and(|h| h.iter().any(|x| x != "wire"));
        let supplies: HashMap<String, String> = self.placed().into_iter().filter(|p| p.power).map(|p| (p.reference, p.value)).collect();
        let called = |key: &(i64, i64)| {
            let here = pts.get(key).map(|h| h.as_slice()).unwrap_or(&[]);
            let pin = here.iter().find_map(|x| x.strip_prefix("pin "));
            let name = here.iter().find_map(|x| x.strip_prefix("label "));
            match (pin, name) {
                (Some(p), _) => match supplies.get(p.split('.').next().unwrap_or(p)) {
                    Some(v) => format!("the {v} symbol"),
                    None => p.to_string(),
                },
                (None, Some(n)) => format!("the name {n}"),
                _ => {
                    let p = at(key);
                    format!("the join at ({}, {})", fmt(p.0), fmt(p.1))
                }
            }
        };
        let mut out = Vec::new();
        let mut ends: Vec<&(i64, i64)> = next.keys().filter(|key| is_end(key)).collect();
        ends.sort();
        for e in ends {
            for n in &next[e] {
                let (mut before, mut here) = (*e, *n);
                let mut corners: Vec<(i64, i64)> = Vec::new();
                let mut steps = 0;
                while !is_end(&here) && steps < 10_000 {
                    let Some(on) = next[&here].iter().find(|x| **x != before).copied() else { break };
                    if (before.0 == here.0) != (here.0 == on.0) {
                        corners.push(here);
                    }
                    (before, here) = (here, on);
                    steps += 1;
                }
                // Each way once, from the end that sorts first.
                if corners.len() < 2 || *e >= here {
                    continue;
                }
                let (a, b) = (at(e), at(&here));
                let step = (a.0 - b.0).abs().min((a.1 - b.1).abs());
                let how = if corners.len() == 2 && step > 0.0 && step <= 2.55 {
                    format!("steps aside by {} mm: with one of them moved that much it runs straight", fmt(step))
                } else {
                    format!("turns {} times: with one of them in line with the other it has one corner or none", corners.len())
                };
                out.push(Seen { what: format!("the wire from {} to {} {how}", called(e), called(&here)), at: at(&corners[0]) });
            }
        }
        out
    }

    /// Wires drawn through a part, through a sheet's box, or over the name of a label that is
    /// not theirs. A wire that leaves a pin the way the pin points is on its way out, wherever
    /// in the symbol's drawing the pin ends.
    /// Pins that sit on a line where it branches: two wire ends at the pin, or a wire running on
    /// past it. A short wire from a dot on the line to the pin shows the join better.
    pub fn pins_on_lines(&self) -> Vec<Seen> {
        let segs = self.wire_segs();
        let mut out = Vec::new();
        for p in self.placed().iter().filter(|p| !p.power) {
            for q in &p.pins {
                let at = k(q.x, q.y);
                let ends = segs.iter().filter(|(a, b)| k(a.0, a.1) == at || k(b.0, b.1) == at).count();
                let past = segs.iter().any(|(a, b)| on_segment((q.x, q.y), *a, *b) && k(a.0, a.1) != at && k(b.0, b.1) != at);
                if ends >= 2 || past {
                    let away = (-q.out.0 * 2.54, -q.out.1 * 2.54);
                    out.push(Seen {
                        what: format!("{}.{} sits on a line where it branches: a short wire from a dot on the line reads better (pcbcraft schematic move FILE {}+{},{} keeps the line and draws it)", p.reference, q.number, p.reference, fmt(away.0 + 0.0), fmt(away.1 + 0.0)),
                        at: (q.x, q.y),
                    });
                }
            }
        }
        out
    }

    /// Points where three or more lines meet with no dot there: wire ends and pins together (a
    /// wire running past through the point counts as two). A dot says the lines are joined.
    pub fn dots_missing(&self) -> Vec<P> {
        let pts = self.points();
        let segs = self.wire_segs();
        let mut out: Vec<P> = pts
            .iter()
            .filter(|(_, v)| !v.iter().any(|x| x == "junction") && v.iter().any(|x| x == "wire"))
            .filter_map(|(key, v)| {
                let p = (key.0 as f64 / 100.0, key.1 as f64 / 100.0);
                // Pins of one part on one point (a chip's ground pins stacked) are one line.
                let mut parts: Vec<&str> = v.iter().filter_map(|x| x.strip_prefix("pin ")).map(|x| x.rsplit_once('.').map_or(x, |r| r.0)).collect();
                parts.sort();
                parts.dedup();
                let ends = v.iter().filter(|x| *x == "wire").count() + parts.len();
                let through = segs.iter().filter(|(a, b)| on_segment(p, *a, *b) && k(a.0, a.1) != *key && k(b.0, b.1) != *key).count();
                (ends + 2 * through >= 3).then_some(p)
            })
            .collect();
        out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        out
    }

    /// Pins with nothing at them standing near the free end of a wire: a part moved off the wire
    /// that led to it (dragged in KiCad without its wires). Each with how far and where.
    pub fn pins_off_wires(&self) -> Vec<Seen> {
        let pts = self.points();
        let segs = self.wire_segs();
        let free: Vec<P> = pts
            .iter()
            .filter(|(_, v)| v.len() == 1 && v[0] == "wire")
            .map(|(key, _)| (key.0 as f64 / 100.0, key.1 as f64 / 100.0))
            .filter(|e| !segs.iter().any(|(a, b)| k(a.0, a.1) != k(e.0, e.1) && k(b.0, b.1) != k(e.0, e.1) && on_segment(*e, *a, *b)))
            .collect();
        let mut out = Vec::new();
        for p in self.placed().iter().filter(|p| !p.power) {
            for q in &p.pins {
                let alone = pts.get(&k(q.x, q.y)).is_some_and(|v| v.len() == 1) && !segs.iter().any(|(a, b)| on_segment((q.x, q.y), *a, *b));
                if !alone {
                    continue;
                }
                let near = free.iter().map(|e| (*e, (e.0 - q.x).abs() + (e.1 - q.y).abs())).filter(|(_, d)| *d <= 5.08).min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((e, d)) = near {
                    out.push(Seen {
                        what: format!("{}.{} stands {} mm from the free end of a wire at ({}, {}): moved off it? pcbcraft schematic connect FILE {}.{} PIN joins it again", p.reference, q.number, fmt(d), fmt(e.0), fmt(e.1), p.reference, q.number),
                        at: (q.x, q.y),
                    });
                }
            }
        }
        out
    }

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
        // A supply symbol and its name are a drawing of their own: a wire runs to its point, not
        // across it.
        for p in self.placed().iter().filter(|p| p.power) {
            // Touching counts: a wire along the tip of the arrow or just under the name reads as
            // going through them.
            let grow = |r: [f64; 4]| [r[0] - 0.3, r[1] - 0.3, r[2] + 0.3, r[3] + 0.3];
            let body = grow(p.bbox);
            let texts: Vec<[f64; 4]> = super::shown_fields(&self.items()[p.item]).into_iter().map(grow).collect();
            for (a, b) in &segs {
                let own = p.pins.iter().any(|q| k(q.x, q.y) == k(a.0, a.1) || k(q.x, q.y) == k(b.0, b.1));
                if own && !texts.iter().any(|t| inside(*a, *b, t).is_some()) {
                    continue;
                }
                let hit = (!own).then(|| inside(*a, *b, &body)).flatten().or_else(|| texts.iter().find_map(|t| inside(*a, *b, t)));
                if let Some(at) = hit {
                    out.push(Seen { what: format!("a wire goes over the supply symbol {} ({})", p.value, p.reference), at });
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
                        // A wire through the name's own point is its wire: what of it runs on
                        // past that point lies under the name's text as much as a stranger's.
                        let pieces: Vec<(P, P)> = if on_segment((x, y), *a, *b) {
                            let past = |e: &P| {
                                let d = ((e.0 - x).abs() + (e.1 - y).abs()).max(0.001);
                                ((x + (e.0 - x) / d * 0.2, y + (e.1 - y) / d * 0.2), *e)
                            };
                            [a, b].into_iter().filter(|e| k(e.0, e.1) != k(x, y)).map(past).collect()
                        } else {
                            vec![(*a, *b)]
                        };
                        if let Some(at) = pieces.iter().find_map(|(a, b)| inside(*a, *b, &room)) {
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
