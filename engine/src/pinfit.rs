// SPDX-License-Identifier: Apache-2.0
//! Seating the 3D model of a part with pins by its pins: the tips of the model's pins are laid
//! over the footprint's holes, and the bottom of its body, not the tips, on the board's face.

use crate::board::Part;
use crate::enclosure::turn;

/// How far past a hole's rim a pin's outline may lie, mm: a bent tab, a model drawn a little fat.
const SLACK: f64 = 0.2;

/// Where a model's pins go into its footprint's holes.
#[derive(Clone, Debug, PartialEq)]
pub struct PinFit {
    pub offset: [f64; 3],
    pub rotate: [f64; 3],
    /// Holes with a pin in them, of all the footprint has.
    pub filled: usize,
    pub holes: usize,
    /// Turns (degrees, added to `rotate`) at which the pins go into as many holes: only pin 1
    /// tells them apart.
    pub also: Vec<f64>,
}

/// A hole in the model's axes: its middle, its radius, and the radius of the copper round it.
struct Hole {
    x: f64,
    y: f64,
    r: f64,
    land: f64,
}

/// Does the part hold the board's edge between its pads: pads without holes at one place on both
/// faces? Its body then reaches below the board's face on purpose.
pub fn edge_mounted(part: &Part) -> bool {
    let flat: Vec<_> = part.pads.iter().filter(|d| d.drill <= 0.0).collect();
    flat.iter().any(|a| flat.iter().any(|b| a.layers & 1 != 0 && b.layers & 1 == 0 && b.layers != 0 && a.pos.dist(b.pos) < 0.5))
}

fn holes(part: &Part) -> Vec<Hole> {
    // The model's y points away from the viewer; a part on the back is turned over about x.
    let s = if part.back { 1.0 } else { -1.0 };
    let mut v: Vec<Hole> = Vec::new();
    for d in part.pads.iter().filter(|d| d.drill > 0.0) {
        let h = Hole { x: d.pos.x, y: s * d.pos.y, r: d.drill / 2.0, land: d.hx.max(d.hy) };
        if !v.iter().any(|o| (o.x - h.x).hypot(o.y - h.y) < 0.1) {
            v.push(h);
        }
    }
    v
}

/// The model's outline seen from below, up to `lim` over its lowest point, each place once.
fn low(points: &[[f64; 3]], lim: f64) -> Vec<(f64, f64)> {
    let z0 = points.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    let mut v: Vec<(i64, i64)> = points.iter().filter(|p| p[2] < z0 + lim).map(|p| ((p[0] * 20.0).round() as i64, (p[1] * 20.0).round() as i64)).collect();
    v.sort_unstable();
    v.dedup();
    v.into_iter().map(|p| (p.0 as f64 / 20.0, p.1 as f64 / 20.0)).collect()
}

/// The middles of the separate groups the points stand in: one for a pin, more for a wide post
/// whose rim has its points far apart.
fn groups(pts: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut left: Vec<(f64, f64)> = pts.to_vec();
    let mut out = Vec::new();
    while let Some(first) = left.pop() {
        let mut g = vec![first];
        let mut i = 0;
        while i < g.len() {
            let at = g[i];
            left.retain(|q| {
                let near = (q.0 - at.0).hypot(q.1 - at.1) < 0.7;
                if near {
                    g.push(*q);
                }
                !near
            });
            i += 1;
        }
        out.push(middle(&g));
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    out
}

fn middle(g: &[(f64, f64)]) -> (f64, f64) {
    let (mut lo, mut hi) = ((f64::INFINITY, f64::INFINITY), (f64::NEG_INFINITY, f64::NEG_INFINITY));
    for p in g {
        lo = (lo.0.min(p.0), lo.1.min(p.1));
        hi = (hi.0.max(p.0), hi.1.max(p.1));
    }
    ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0)
}

/// With the model moved by `by`: which hole each outline point is in. None when more than one
/// point in fifty is in no hole, or fewer than half the holes (two at least) have a pin.
fn filled(pts: &[(f64, f64)], holes: &[Hole], by: (f64, f64)) -> Option<Vec<Vec<(f64, f64)>>> {
    let mut inside = vec![Vec::new(); holes.len()];
    let mut stray = 0;
    for p in pts {
        let (x, y) = (p.0 + by.0, p.1 + by.1);
        match holes.iter().position(|h| (h.x - x).hypot(h.y - y) <= h.r + SLACK) {
            Some(i) => inside[i].push((x, y)),
            None => {
                stray += 1;
                if stray * 50 > pts.len() {
                    return None;
                }
            }
        }
    }
    let n = inside.iter().filter(|g| !g.is_empty()).count();
    (n >= 2 && 2 * n >= holes.len()).then_some(inside)
}

/// How far below the board's face the model's body hangs when moved by `by`: the lowest point
/// that is over no hole. None when the pins are no longer than the body.
fn body_bottom(points: &[[f64; 3]], holes: &[Hole], by: (f64, f64)) -> Option<f64> {
    let tips = points.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    let body = points.iter().filter(|p| holes.iter().all(|h| (h.x - p[0] - by.0).hypot(h.y - p[1] - by.1) > (h.r + SLACK).max(h.land))).map(|p| p[2]).fold(f64::INFINITY, f64::min);
    (body.is_finite() && body - tips > 0.5).then_some(body)
}

/// How high the body stands over the board as the model is placed now, when its pins are in the
/// holes; None when they are not, or the part has no holes to tell by.
pub fn stands(part: &Part, points: &[[f64; 3]]) -> Option<f64> {
    let (holes, o) = (holes(part), part.model.as_ref()?.offset);
    [2.0, 1.0, 0.3].iter().find_map(|&lim| filled(&low(points, lim), &holes, (o[0], o[1])))?;
    body_bottom(points, &holes, (o[0], o[1])).map(|z| z + o[2])
}

/// The place of the model at which its pins go into the holes, `points` being the model's as
/// [`crate::enclosure::model_points`] gives them. The turn it has is kept when it fits as well as
/// another. None when the part has fewer than two holes or the model no pins that match them.
pub fn fit(part: &Part, points: &[[f64; 3]]) -> Option<PinFit> {
    let (holes, m) = (holes(part), part.model.as_ref()?);
    if holes.len() < 2 {
        return None;
    }
    let mut best: Option<PinFit> = None;
    for extra in [0.0, 90.0, 180.0, 270.0] {
        let turned: Vec<[f64; 3]> = points.iter().map(|p| turn(*p, 2, -extra)).collect();
        let mut here: Option<(usize, (f64, f64))> = None;
        for lim in [2.0, 1.0, 0.3] {
            let pts = low(&turned, lim);
            for g in groups(&pts).iter().take(24) {
                for h in &holes {
                    let Some(inside) = filled(&pts, &holes, (h.x - g.0, h.y - g.1)) else { continue };
                    let n = inside.iter().filter(|g| !g.is_empty()).count();
                    if here.is_some_and(|b| b.0 >= n) {
                        continue;
                    }
                    // Each pin over the middle of its hole, on the average.
                    let off: Vec<(f64, f64)> = inside.iter().zip(&holes).filter(|(g, _)| !g.is_empty()).map(|(g, h)| (h.x - middle(g).0, h.y - middle(g).1)).collect();
                    let k = off.len() as f64;
                    here = Some((n, (h.x - g.0 + off.iter().map(|o| o.0).sum::<f64>() / k, h.y - g.1 + off.iter().map(|o| o.1).sum::<f64>() / k)));
                }
            }
            if here.is_some() {
                break;
            }
        }
        let Some((n, by)) = here else { continue };
        let Some(z) = body_bottom(&turned, &holes, by) else { continue };
        if let Some(b) = best.as_mut().filter(|b| b.filled >= n) {
            if b.filled == n {
                b.also.push(extra - (b.rotate[2] - m.rotate[2]));
            }
            continue;
        }
        let r = |v: f64| (v * 100.0).round() / 100.0 + 0.0;
        best = Some(PinFit { offset: [r(by.0), r(by.1), r(-z)], rotate: [m.rotate[0], m.rotate[1], (m.rotate[2] + extra).rem_euclid(360.0)], filled: n, holes: holes.len(), also: Vec::new() });
    }
    best
}
