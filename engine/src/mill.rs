//! The board as the maker cuts it out: the outline milled with a round bit, and the straight
//! V-cuts of a panel. Both are for the eye; the fabrication files keep the outline as drawn.

use crate::geom::{point_in_poly, Pt};

/// The milling bit JLCPCB and most makers use, mm across. Its radius is what the inner corners
/// of a cut-out are left with.
pub const BIT: f64 = 2.0;

/// The outline as the bit leaves it: every corner the bit cannot reach into, a corner of the
/// board pointing inwards, is rounded to the bit's radius. Segments that close no loop are kept
/// as they are.
pub fn milled(edges: &[(Pt, Pt)], bit: f64) -> Vec<(Pt, Pt)> {
    let (rings, _) = crate::enclosure::loops(edges);
    let mut out = Vec::new();
    for (k, ring) in rings.iter().enumerate() {
        // A ring inside an odd number of others is a hole: the board lies outside it.
        let depth = rings.iter().enumerate().filter(|&(j, other)| j != k && point_in_poly(ring[0], other)).count();
        let mut ring = ring.clone();
        if (area(&ring) > 0.0) != (depth % 2 == 0) {
            ring.reverse();
        }
        // Now the board is on the left of the way round.
        let pts = round_corners(&ring, bit / 2.0);
        for i in 0..pts.len() {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            if a.dist(b) > 1e-6 {
                out.push((a, b));
            }
        }
    }
    let joined: usize = rings.iter().map(|r| r.len()).sum();
    if joined < edges.len() {
        // Loose ends: what does not close stays as drawn.
        let on_ring = |p: Pt| rings.iter().flatten().any(|q| q.dist(p) <= 0.005);
        out.extend(edges.iter().copied().filter(|(a, b)| !(on_ring(*a) && on_ring(*b))));
    }
    out
}

fn area(ring: &[Pt]) -> f64 {
    (0..ring.len()).map(|i| ring[i].cross(ring[(i + 1) % ring.len()])).sum::<f64>() / 2.0
}

/// A ring with the board on its left, its right turns rounded to radius `r`, or as near to it as
/// the sides allow.
fn round_corners(ring: &[Pt], r: f64) -> Vec<Pt> {
    let n = ring.len();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (p, v, q) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
        let (l1, l2) = (v.dist(p), q.dist(v));
        if l1 < 1e-9 || l2 < 1e-9 {
            out.push(v);
            continue;
        }
        let (d1, d2) = ((v - p) * (1.0 / l1), (q - v) * (1.0 / l2));
        let turn = d1.cross(d2).atan2(d1.dot(d2));
        // A left turn the bit goes round outside; a near-straight one is no corner.
        if turn > -2f64.to_radians() {
            out.push(v);
            continue;
        }
        let th = -turn;
        let half = (th / 2.0).tan();
        let t = (r * half).min(l1 / 2.0).min(l2 / 2.0);
        let rr = t / half;
        let a = v - d1 * t;
        // The bit's centre, on the right: off the board.
        let c = a + Pt::new(d1.y, -d1.x) * rr;
        let steps = ((th / 10f64.to_radians()).ceil() as usize).max(2);
        let (ax, ay) = (a.x - c.x, a.y - c.y);
        for s in 0..=steps {
            let g = -th * s as f64 / steps as f64;
            out.push(Pt::new(c.x + ax * g.cos() - ay * g.sin(), c.y + ax * g.sin() + ay * g.cos()));
        }
    }
    out
}

/// The V-cuts of a panel: straight lines on the comments layer with a "V-CUT" text at one end, as
/// KiKit draws them. `lines` are the layer's lines, `labels` where its V-CUT texts stand.
pub fn vcuts(lines: &[(Pt, Pt)], labels: &[Pt]) -> Vec<(Pt, Pt)> {
    // KiKit sets the text 3 mm beyond the end of the line, in line with it.
    const BEYOND: f64 = 6.0;
    const ASIDE: f64 = 1.0;
    lines
        .iter()
        .copied()
        .filter(|&(a, b)| {
            let len = a.dist(b);
            if len < 1.0 {
                return false;
            }
            let u = (b - a) * (1.0 / len);
            labels.iter().any(|&p| {
                let (s, off) = (u.dot(p - a), u.cross(p - a).abs());
                off <= ASIDE && ((-BEYOND..=0.0).contains(&s) || (len..=len + BEYOND).contains(&s))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Pt {
        Pt::new(x, y)
    }

    fn rect(a: Pt, b: Pt) -> Vec<(Pt, Pt)> {
        let c = [a, p(b.x, a.y), b, p(a.x, b.y)];
        (0..4).map(|i| (c[i], c[(i + 1) % 4])).collect()
    }

    #[test]
    fn inner_corners_of_a_slot_are_rounded_and_the_outer_ones_not() {
        let mut edges = rect(p(0.0, 0.0), p(20.0, 10.0));
        edges.extend(rect(p(5.0, 3.0), p(15.0, 7.0)));
        let m = milled(&edges, BIT);
        // The outer corners stay sharp.
        for c in [p(0.0, 0.0), p(20.0, 0.0), p(20.0, 10.0), p(0.0, 10.0)] {
            assert!(m.iter().any(|(a, _)| a.dist(c) < 1e-9), "{c:?}");
        }
        // The slot's corners are gone: the nearest the edge comes is 1 mm - 1 mm/sqrt 2 off.
        for c in [p(5.0, 3.0), p(15.0, 3.0), p(15.0, 7.0), p(5.0, 7.0)] {
            let near = m.iter().map(|(a, b)| crate::geom::dist_pt_seg(c, *a, *b)).fold(f64::INFINITY, f64::min);
            assert!((near - (2f64.sqrt() - 1.0)).abs() < 0.02, "{c:?} {near}");
        }
    }

    #[test]
    fn a_notch_in_the_outline_is_rounded_where_it_points_in() {
        // A U-shaped board: the notch's two bottom corners point into the board.
        let pts = [p(0.0, 0.0), p(20.0, 0.0), p(20.0, 10.0), p(12.0, 10.0), p(12.0, 4.0), p(8.0, 4.0), p(8.0, 10.0), p(0.0, 10.0)];
        let edges: Vec<(Pt, Pt)> = (0..pts.len()).map(|i| (pts[i], pts[(i + 1) % pts.len()])).collect();
        let m = milled(&edges, BIT);
        assert!(!m.iter().any(|(a, _)| a.dist(p(12.0, 4.0)) < 1e-6 || a.dist(p(8.0, 4.0)) < 1e-6));
        assert!(m.iter().any(|(a, _)| a.dist(p(12.0, 10.0)) < 1e-9));
    }

    #[test]
    fn v_cuts_are_the_lines_with_a_label_at_an_end() {
        let lines = [(p(0.0, 10.0), p(100.0, 10.0)), (p(0.0, 20.0), p(100.0, 20.0)), (p(50.0, 0.0), p(50.0, 30.0))];
        let labels = [p(103.0, 10.0), p(50.0, 33.0)];
        assert_eq!(vcuts(&lines, &labels), vec![lines[0], lines[2]]);
    }
}
