// SPDX-License-Identifier: Apache-2.0

use super::*;

/// A corridor made ready for a routing.
#[derive(Clone, Debug, Default)]
pub struct Walls {
    /// The walls, as keep-outs for tracks and vias on every layer.
    pub fence: Vec<Keepout>,
    /// The width used, mm.
    pub width: f64,
    /// The length of the path, mm.
    pub length: f64,
    /// Tracks of the nets that fit side by side on one layer.
    pub fits: usize,
    /// Pads of the nets joined to the strip, by part: the reference and how many.
    pub ends: Vec<(String, usize)>,
    /// Pads of the nets that stand away from the strip: walled in, not reached.
    pub away: Vec<String>,
}

/// A convex piece, counter-clockwise in the mathematical sense for the sign used here.
pub(super) fn turned(mut poly: Vec<Pt>) -> Vec<Pt> {
    let area: f64 = (0..poly.len()).map(|i| poly[i].cross(poly[(i + 1) % poly.len()])).sum();
    if area < 0.0 {
        poly.reverse();
    }
    poly
}

/// The part of the segment `a`–`c` that lies inside the convex piece, as a range of 0..1.
pub(super) fn inside_span(a: Pt, c: Pt, poly: &[Pt]) -> Option<(f64, f64)> {
    let d = c - a;
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for i in 0..poly.len() {
        let (p, q) = (poly[i], poly[(i + 1) % poly.len()]);
        let e = q - p;
        let len = e.len().max(1e-12);
        // Inside is to the left of each side, and a hair's breadth in: a side lying along
        // another piece's side is not inside it.
        let (at, by) = (e.cross(a - p) / len - 1e-7, e.cross(d) / len);
        if by.abs() < 1e-12 {
            if at <= 0.0 {
                return None;
            }
        } else if by > 0.0 {
            t0 = t0.max(-at / by);
        } else {
            t1 = t1.min(-at / by);
        }
    }
    (t1 - t0 > 1e-9).then_some((t0, t1))
}

/// Do two convex pieces overlap? (One has a point well inside the other, or their sides cross.)
pub(super) fn overlap(x: &[Pt], y: &[Pt]) -> bool {
    let crosses = |a: Pt, c: Pt, poly: &[Pt]| inside_span(a, c, poly).is_some();
    (0..x.len()).any(|i| crosses(x[i], x[(i + 1) % x.len()], y)) || (0..y.len()).any(|i| crosses(y[i], y[(i + 1) % y.len()], x))
}

/// The walls of a corridor for `nets` along `path`, `width` mm wide (None: room for the bundle
/// twice over, 1 mm at the least).
pub fn walls(b: &Board, nets: &[usize], path: &[Pt], width: Option<f64>) -> Result<Walls, String> {
    if nets.is_empty() {
        return Err("--corridor: no nets to lead along it (--link NET…, or --pair NET,NET)".into());
    }
    let bundle = bundle_width(b, nets);
    let width = width.unwrap_or_else(|| (2.0 * bundle).max(1.0));
    let widest = nets.iter().map(|&n| b.class_of(n).track_width).fold(0.0, f64::max);
    if width < widest + 2.0 * WALL {
        return Err(format!("--corridor-width {width}: narrower than a track of these nets ({widest} mm)"));
    }
    let h = width / 2.0;
    let mut pieces = strip(path, h, true);
    let strip = pieces.len();
    // Round the nets' own pads on each part: a box about them, with room to leave them in.
    let room = h.max(1.0);
    let pads = b.abs_pads();
    let mut rooms: Vec<(usize, usize, Vec<String>)> = Vec::new();
    for (pi, part) in b.parts.iter().enumerate() {
        let (bb, mine) = pads_box(&pads, pi, nets);
        if mine.is_empty() {
            continue;
        }
        let bb = bb.grow(room);
        rooms.push((pieces.len(), mine.len(), mine.iter().map(|ap| format!("{}.{}", part.refdes, part.pads[ap.pad].name)).collect()));
        pieces.push(turned(vec![bb.lo, Pt::new(bb.hi.x, bb.lo.y), bb.hi, Pt::new(bb.lo.x, bb.hi.y)]));
    }
    // Which rooms reach the strip, through other rooms too.
    let mut at_strip: Vec<bool> = (0..pieces.len()).map(|i| i < strip).collect();
    loop {
        let more: Vec<usize> = (strip..pieces.len()).filter(|&i| !at_strip[i] && (0..pieces.len()).any(|j| at_strip[j] && overlap(&pieces[i], &pieces[j]))).collect();
        if more.is_empty() {
            break;
        }
        for i in more {
            at_strip[i] = true;
        }
    }
    let mut out = Walls { width, length: path.windows(2).map(|w| w[0].dist(w[1])).sum(), ..Default::default() };
    let gap = nets.iter().map(|&n| b.class_of(n).clearance).fold(b.rules.clearance, f64::max);
    out.fits = (((width - gap) / (widest + gap)).floor().max(0.0)) as usize;
    for (i, count, names) in &rooms {
        if at_strip[*i] {
            let refdes = names[0].rsplit_once('.').map(|x| x.0.to_string()).unwrap_or_default();
            out.ends.push((refdes, *count));
        } else {
            out.away.extend(names.iter().cloned());
        }
    }
    if out.ends.is_empty() {
        return Err("--corridor: the path comes near no pad of these nets: lead it from their pads at one end to their pads at the other".into());
    }
    // The bounds of the union: of each side of each piece, what lies inside no other piece.
    let all = b.all_layers();
    for (i, poly) in pieces.iter().enumerate() {
        for k in 0..poly.len() {
            let (a, c) = (poly[k], poly[(k + 1) % poly.len()]);
            let mut gone: Vec<(f64, f64)> = pieces.iter().enumerate().filter(|(j, _)| *j != i).filter_map(|(_, other)| inside_span(a, c, other)).collect();
            gone.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut from = 0.0;
            let mut kept: Vec<(f64, f64)> = Vec::new();
            for (t0, t1) in gone {
                if t0 > from {
                    kept.push((from, t0));
                }
                from = from.max(t1);
            }
            if from < 1.0 {
                kept.push((from, 1.0));
            }
            let len = a.dist(c);
            for (t0, t1) in kept.into_iter().filter(|(t0, t1)| (t1 - t0) * len > 1e-6) {
                let (s, e) = (a + (c - a) * t0, a + (c - a) * t1);
                let u = (e - s) * (WALL / s.dist(e));
                let n = Pt::new(-u.y, u.x);
                out.fence.push(Keepout { poly: vec![s - u + n, e + u + n, e + u - n, s - u - n], layers: all, no_tracks: true, no_vias: true, no_pour: false, no_parts: false });
            }
        }
    }
    Ok(out)
}

/// Is the point in the corridor: in the strip of `width` along `path`, or within `room` of the
/// box about the pads of `nets` on one of their parts? For whoever checks a result.
pub fn holds(b: &Board, nets: &[usize], path: &[Pt], width: f64, p: Pt) -> bool {
    let h = width / 2.0;
    if path.windows(2).any(|w| crate::geom::dist_pt_seg(p, w[0], w[1]) <= joint_radius(h) + 1e-6) {
        return true;
    }
    let room = h.max(1.0);
    let pads = b.abs_pads();
    (0..b.parts.len()).any(|pi| {
        let (bb, _) = pads_box(&pads, pi, nets);
        !bb.is_empty() && bb.grow(room + 1e-6).contains(p)
    })
}

/// The strip `h` either side of `path`, as convex pieces turned one way: a box along each leg
/// and a round joint at each point between two legs, and at the two ends as well with `ends`.
pub(super) fn strip(path: &[Pt], h: f64, ends: bool) -> Vec<Vec<Pt>> {
    let mut pieces = Vec::new();
    for w in path.windows(2) {
        let d = w[1] - w[0];
        if d.len() < 1e-9 {
            continue;
        }
        let n = Pt::new(-d.y, d.x) * (h / d.len());
        pieces.push(turned(vec![w[0] + n, w[1] + n, w[1] - n, w[0] - n]));
    }
    let r = joint_radius(h);
    let joints = if ends || path.len() < 2 { path } else { &path[1..path.len() - 1] };
    for &p in joints {
        pieces.push(turned((0..JOINT).map(|k| p + crate::geom::rot(Pt::new(r, 0.0), 360.0 * k as f64 / JOINT as f64)).collect()));
    }
    pieces
}

/// How far the corners of a round joint stand from its point, so that its sides stand `h` off.
pub(super) fn joint_radius(h: f64) -> f64 {
    h / (std::f64::consts::PI / JOINT as f64).cos()
}

/// The box about the pads of `nets` on one part, and those pads.
pub(super) fn pads_box<'a>(pads: &'a [crate::board::AbsPad], part: usize, nets: &[usize]) -> (Aabb, Vec<&'a crate::board::AbsPad>) {
    let mine: Vec<&crate::board::AbsPad> = pads.iter().filter(|ap| ap.part == part && ap.net != NO_NET && ap.kind != PadKind::NpThru && nets.contains(&ap.net)).collect();
    let mut bb = Aabb::empty();
    for ap in &mine {
        let s = ap.shape.aabb();
        bb.add(s.lo);
        bb.add(s.hi);
    }
    (bb, mine)
}

/// What a corridor made ready says of itself, a line each.
pub fn lines(w: &Walls, nets: usize, layers: Option<usize>) -> Vec<String> {
    let ends: Vec<String> = w.ends.iter().map(|(r, n)| format!("{r} ({n})")).collect();
    let mut out = vec![format!("corridor   {:.2} mm wide, {:.1} mm long: {} of these nets' tracks fit side by side on a layer; their pads at {}", w.width, w.length, w.fits, ends.join(", "))];
    if let Some(l) = layers.filter(|&l| w.fits * l < nets) {
        out.push(format!("  warning    {nets} nets and room for {} on {l} layer(s): a wider corridor (--corridor-width) or more layers (--on)", w.fits * l));
    }
    if !w.away.is_empty() {
        let few: Vec<&str> = w.away.iter().take(8).map(|s| s.as_str()).collect();
        out.push(format!("  note       {} pad(s) of these nets stand away from the corridor and are left open in this run: {}{} (a pad within the corridor's width of the path is the bundle's; join the others afterwards, pcbcraft route BOARD --link NET)", w.away.len(), few.join(", "), if w.away.len() > 8 { " …" } else { "" }));
    }
    out
}
