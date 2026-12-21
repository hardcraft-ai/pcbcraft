// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::around::{Around, Piece};

/// Where across the bundle each net's lane crosses the line through `c0` square to `d`: its
/// offset to the left of `d`, of the lane's piece nearest the path there.
fn offsets(bundle: &Bundle, nets: &[usize], c0: Pt, d: Pt) -> Option<Vec<f64>> {
    let left = Pt::new(-d.y, d.x);
    let mut out = Vec::new();
    for &n in nets {
        let mut best: Option<f64> = None;
        for t in bundle.tracks.iter().filter(|t| t.net == n) {
            let (sa, sb) = ((t.a - c0).dot(d), (t.b - c0).dot(d));
            if (sa > 1e-9 && sb > 1e-9) || (sa < -1e-9 && sb < -1e-9) || (sa - sb).abs() < 1e-12 {
                continue;
            }
            let q = t.a + (t.b - t.a) * (sa / (sa - sb));
            let o = (q - c0).dot(left);
            if best.is_none_or(|x| o.abs() < x.abs()) {
                best = Some(o);
            }
        }
        out.push(best?);
    }
    Some(out)
}

/// The lanes' pieces and vias in the frame of the row: `along` from where it starts towards the
/// end, `across` to the left. `at[k]` is where lane `k` comes in across. The outer lanes end
/// first, each stepping out at 45 degrees by as much as keeps its via clear of the next lane
/// inward, which passes it; the next via a step on, as far as keeps the two vias apart. So the
/// vias stand in two slanting rows from either edge of the bundle to its middle, and the bundle
/// grows no wider than that step out at its edges.
struct Echelon {
    pieces: Vec<Vec<(f64, f64)>>,
    vias: Vec<(f64, f64)>,
    length: f64,
}

fn echelon(at: &[f64], widths: &[f64], gap: f64, dia: f64, with_vias: bool) -> Echelon {
    let n = at.len();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&x, &y| at[y].total_cmp(&at[x]));
    let mut out = Echelon { pieces: vec![Vec::new(); n], vias: vec![(0.0, 0.0); n], length: 0.0 };
    // The left half from its outer edge inwards, then the right half likewise.
    let half = n.div_ceil(2);
    let sides: [(Vec<usize>, f64); 2] = [(order[..half].to_vec(), 1.0), (order[half..].iter().rev().copied().collect(), -1.0)];
    for (lanes, sign) in sides {
        let mut along = dia / 2.0 + gap;
        let mut last: Option<(f64, f64)> = None;
        for (i, &k) in lanes.iter().enumerate() {
            // Out by as much as keeps the via `r` from the next lane inward.
            let out_by = match lanes.get(i + 1) {
                Some(&j) if with_vias => (dia / 2.0 + widths[j] / 2.0 + gap - (at[k] - at[j]).abs()).max(0.0),
                _ => 0.0,
            };
            if !with_vias {
                // Only the ends staggered: each a step on from the one outside it, so that the
                // side of each end is free.
                along = dia / 2.0 + gap + i as f64 * (widths[k] + 2.0 * gap).max(0.3);
                out.pieces[k] = vec![(0.0, at[k]), (along, at[k])];
                out.vias[k] = (along, at[k]);
                out.length = out.length.max(along);
                continue;
            }
            let y = at[k] + sign * out_by;
            if let Some((x0, y0)) = last {
                let lat = (y - y0).abs();
                let need = ((dia + gap).powi(2) - lat * lat).max(0.0).sqrt();
                along = along.max(x0 + need.max(out_by) + 0.01);
            }
            along = along.max(out_by);
            out.pieces[k] = vec![(0.0, at[k]), (along - out_by, at[k]), (along, y)];
            out.vias[k] = (along, y);
            last = Some((along, y));
            out.length = out.length.max(along + dia / 2.0);
        }
    }
    out
}

/// Each lane of `bundle` at end `e` of `way` (0 its start, 1 its end) ended in a via of its own
/// before the end (PCB-475): the vias side by side across the bundle, every other a step on, the
/// lanes spread to pass between them, as where a bundle changes layer ([`change()`]), and the
/// bundle's copper beyond them taken away. From its via each line goes on to its ball on any
/// layer its class allows, where lanes that end side by side at a ball field can each leave only
/// forwards, and those in the middle find the way shut by the lines of their neighbours. The row
/// stands as near the end as it is clear of other nets' copper. The lanes then, and the vias; or
/// why not.
#[allow(clippy::too_many_arguments)]
pub fn end_in_vias(b: &Board, nets: &[usize], bundle: &Bundle, way: &[Pt], e: usize, gap: Option<f64>, via: Option<(f64, f64)>) -> Result<(Vec<Track>, Vec<Via>), String> {
    let mut pts = way.to_vec();
    if e == 0 {
        pts.reverse();
    }
    let m = pts.len();
    if m < 2 {
        return Err("the path has no leg".into());
    }
    let end = pts[m - 1];
    let leg = end.dist(pts[m - 2]);
    let d = (end - pts[m - 2]) * (1.0 / leg.max(1e-12));
    let left = Pt::new(-d.y, d.x);
    let gap_v = gap.unwrap_or_else(|| nets.iter().map(|&n| b.class_of(n).clearance).fold(b.rules.clearance, f64::max));
    let (dia, drill) = via.unwrap_or_else(|| nets.iter().map(|&n| (b.class_of(n).via_dia, b.class_of(n).via_drill)).fold((0.0, 0.0), |m, v| (m.0.max(v.0), m.1.max(v.1))));
    let widths: Vec<f64> = nets.iter().map(|&n| bundle.tracks.iter().filter(|t| t.net == n).map(|t| t.width).fold(0.0, f64::max)).collect();
    let around = Around::new(b).ignoring(nets);
    // How far back from the end the row may start: the corridor's last leg less half a
    // millimetre, the bundle's own fan at the far end of a one-leg path left alone.
    let room = if m == 2 { leg - bundle.ends[1 - e] - 0.5 } else { leg - 0.5 };
    let mut long = 0.0;
    let mut why = String::from("no room on the end leg");
    while long <= room {
        let c0 = end - d * long;
        let Some(va) = offsets(bundle, nets, c0, d) else {
            why = "a lane does not reach the row".into();
            long += 0.1;
            continue;
        };
        let with_vias = std::env::var("PCBCRAFT_END_STAGGER").is_err();
        let p = echelon(&va, &widths, gap_v, dia, with_vias);
        let reach = p.length;
        if reach > long + 1e-9 {
            long = reach;
            continue;
        }
        let world = |q: (f64, f64)| c0 + d * q.0 + left * q.1;
        let mut tracks: Vec<Track> = Vec::new();
        let mut vias: Vec<Via> = Vec::new();
        for (k, &n) in nets.iter().enumerate() {
            let layer = bundle.tracks.iter().find(|t| t.net == n).map_or(0, |t| t.layer);
            // The lane to the row, the pieces beyond it gone.
            let ahead = |q: Pt| (q - c0).dot(d) > 1e-9 && (q - c0).dot(left).abs() < bundle.gate.max(bundle.width) + 2.0 && (q - c0).dot(d) < long + 2.0;
            for t in bundle.tracks.iter().filter(|t| t.net == n) {
                match (ahead(t.a), ahead(t.b)) {
                    (true, true) => {}
                    (false, false) => tracks.push(t.clone()),
                    (x, _) => {
                        let (sa, sb) = ((t.a - c0).dot(d), (t.b - c0).dot(d));
                        let q = t.a + (t.b - t.a) * (sa / (sa - sb));
                        let keep = if x { t.b } else { t.a };
                        if keep.dist(q) > 1e-6 {
                            tracks.push(Track { a: keep, b: q, ..t.clone() });
                        }
                    }
                }
            }
            let mut ps: Vec<Pt> = p.pieces[k].iter().map(|&q| world(q)).collect();
            ps.dedup_by(|x, y| x.dist(*y) < 1e-6);
            for w in ps.windows(2) {
                tracks.push(Track { a: w[0], b: w[1], width: widths[k], layer, net: n, locked: false });
            }
            if with_vias {
                vias.push(Via { pos: world(p.vias[k]), dia, drill, net: n, span: None, locked: false });
            }
        }
        let new: Vec<&Track> = tracks.iter().filter(|t| (t.a - c0).dot(d) > -1e-6 && (t.b - c0).dot(d) > -1e-6).collect();
        let free = new.iter().all(|t| around.free(b, Piece::Seg { a: t.a, b: t.b, width: t.width, layer: t.layer }, t.net))
            && vias.iter().all(|v| around.free(b, Piece::Via { at: v.pos, dia, drill }, v.net));
        if free {
            return Ok((tracks, vias));
        }
        why = format!("other nets' copper in the way of the row of vias as far as {long:.1} mm back from the end");
        long += 0.1;
    }
    Err(why)
}

/// Whether the lanes at end `e` of `bundle` meet a ball field: the bundle was cut at its edge,
/// or most of the nets' pads nearest that end are fine balls.
pub fn ends_at_balls(b: &Board, nets: &[usize], bundle: &Bundle, way: &[Pt], e: usize, cut: bool, fanout_pitch: f64) -> bool {
    if cut {
        return true;
    }
    if bundle.kinds[e] == End::Open {
        return false;
    }
    let at = if e == 0 { way[0] } else { way[way.len() - 1] };
    let pads = b.abs_pads();
    let near: Vec<&crate::board::AbsPad> = nets.iter().filter_map(|&n| pad_near(&pads, n, at)).collect();
    let balls = near.iter().filter(|ap| crate::link::fine_ball(b, ap.part, ap.pad, fanout_pitch)).count();
    !near.is_empty() && 2 * balls > near.len()
}
