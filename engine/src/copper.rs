// SPDX-License-Identifier: Apache-2.0
//! Copper put right a few pieces at a time: tracks and vias taken up, tracks laid along given
//! points, vias set or moved, and the board checked before it is written.
//!
//! This is the hand of whoever puts a spot right without KiCad: the person's AI following a habit
//! spot by spot (see `alike` and `habits`). It does nothing clever. What it guards is the board:
//! a change that breaks a connection or brings a new fault is refused, and the board stays as it
//! was.

use crate::board::{Board, Track, Via};
use crate::drc::{self, Report};
use crate::geom::*;

/// What is to be done, in the board's own numbers: tracks and vias by their place in the file.
/// `list` names them by what they are (t.3fa2c1, v.9b01e2), names that hold from one write of
/// the board to the next; `resolve` turns those into the numbers.
#[derive(Clone, Debug, Default)]
pub struct Edit {
    pub drop_tracks: Vec<usize>,
    pub drop_vias: Vec<usize>,
    /// Tracks to lay: layer, width, net, and the points they run through.
    pub tracks: Vec<(usize, f64, usize, Vec<Pt>)>,
    /// Vias to set: where, net, diameter and drill.
    pub vias: Vec<(Pt, usize, f64, f64)>,
    /// Vias to move: which, and where to.
    pub move_vias: Vec<(usize, Pt)>,
}

/// A name for a track that stays its own while the track stays as it is: from its layer, net,
/// width and ends, whatever its place in the file.
pub fn track_id(b: &Board, t: &Track) -> String {
    let q = |v: f64| (v * 1e4).round() as i64;
    let (a, e) = if (q(t.a.x), q(t.a.y)) <= (q(t.b.x), q(t.b.y)) { (t.a, t.b) } else { (t.b, t.a) };
    format!("t.{}", short_hash(&format!("{}|{}|{}|{}|{}|{}|{}", t.layer, b.net_name(t.net), q(t.width), q(a.x), q(a.y), q(e.x), q(e.y))))
}

/// The same for a via: from its net and place.
pub fn via_id(b: &Board, v: &Via) -> String {
    let q = |v: f64| (v * 1e4).round() as i64;
    format!("v.{}", short_hash(&format!("{}|{}|{}", b.net_name(v.net), q(v.pos.x), q(v.pos.y))))
}

fn short_hash(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for c in s.bytes() {
        h = (h ^ c as u64).wrapping_mul(0x100000001b3);
    }
    format!("{:06x}", h & 0xff_ffff)
}

/// The tracks or vias a name stands for: t.3fa2c1 by what it is, t12 by its place in the file.
/// A track and its exact twin share a name, and both are meant.
pub fn resolve(b: &Board, id: &str) -> Result<(char, Vec<usize>), String> {
    let bad = || format!("'{id}' is not a track or via: t.3fa2c1 or v.9b01e2 as copper --at lists them (or t12, v3 by number)");
    let kind = id.chars().next().filter(|k| *k == 't' || *k == 'v').ok_or_else(bad)?;
    if id[1..].starts_with('.') {
        let found: Vec<usize> = if kind == 't' {
            b.tracks.iter().enumerate().filter(|(_, t)| track_id(b, t) == id).map(|(i, _)| i).collect()
        } else {
            b.vias.iter().enumerate().filter(|(_, v)| via_id(b, v) == id).map(|(i, _)| i).collect()
        };
        if found.is_empty() {
            return Err(format!("there is no {} {id} on the board now: list the copper again with --at", if kind == 't' { "track" } else { "via" }));
        }
        return Ok((kind, found));
    }
    let n: usize = id[1..].parse().map_err(|_| bad())?;
    Ok((kind, vec![n]))
}

/// The tracks and vias within `r` of `at`, a line each: "t.3fa2c1 F.Cu 0.20 /SDA (1.20, 3.40) → (2.00, 3.40)".
pub fn list(b: &Board, at: Pt, r: f64) -> Vec<String> {
    let mut out = Vec::new();
    for t in &b.tracks {
        if dist_pt_seg(at, t.a, t.b) <= r {
            out.push(format!("{:<8} {:<6} {:.2} {:<16} ({:.3}, {:.3}) → ({:.3}, {:.3})", track_id(b, t), b.layers.get(t.layer).map(|s| s.as_str()).unwrap_or("?"), t.width, b.net_name(t.net), t.a.x, t.a.y, t.b.x, t.b.y));
        }
    }
    for v in &b.vias {
        if v.pos.dist(at) <= r {
            out.push(format!("{:<8} via    {:.2}/{:.2} {:<10} ({:.3}, {:.3})", via_id(b, v), v.dia, v.drill, b.net_name(v.net), v.pos.x, v.pos.y));
        }
    }
    for p in b.abs_pads() {
        if p.shape.c.dist(at) <= r {
            let part = &b.parts[p.part];
            out.push(format!("pad    {}.{} {:<16} ({:.3}, {:.3}) {:.2} × {:.2} mm, turned {:.0}°", part.refdes, part.pads[p.pad].name, b.net_name(p.net), p.shape.c.x, p.shape.c.y, p.shape.hx * 2.0, p.shape.hy * 2.0, norm_angle(p.shape.rot)));
        }
    }
    out
}

/// "t.3fa2c1,v.9b01e2" (or "t12,v4") as track and via numbers.
pub fn parse_ids(b: &Board, s: &str, e: &mut Edit) -> Result<(), String> {
    for id in s.split(',').map(str::trim).filter(|x| !x.is_empty()) {
        match resolve(b, id)? {
            ('t', n) => e.drop_tracks.extend(n),
            (_, n) => e.drop_vias.extend(n),
        }
    }
    Ok(())
}

pub fn parse_pt(s: &str) -> Result<Pt, String> {
    let (x, y) = s.split_once(',').ok_or_else(|| format!("'{s}' is not a point: X,Y"))?;
    Ok(Pt::new(x.trim().parse().map_err(|_| format!("'{s}' is not a point"))?, y.trim().parse().map_err(|_| format!("'{s}' is not a point"))?))
}

impl Edit {
    pub fn is_empty(&self) -> bool {
        self.drop_tracks.is_empty() && self.drop_vias.is_empty() && self.tracks.is_empty() && self.vias.is_empty() && self.move_vias.is_empty()
    }

    /// The board with the edit made. Numbers that name nothing are refused.
    pub fn apply(&self, b: &Board) -> Result<Board, String> {
        let mut n = b.clone();
        for &i in &self.drop_tracks {
            if i >= b.tracks.len() {
                return Err(format!("there is no track t{i}"));
            }
        }
        for &i in self.drop_vias.iter().chain(self.move_vias.iter().map(|m| &m.0)) {
            if i >= b.vias.len() {
                return Err(format!("there is no via v{i}"));
            }
        }
        for &(i, to) in &self.move_vias {
            n.vias[i].pos = to;
        }
        n.tracks = n.tracks.into_iter().enumerate().filter(|(i, _)| !self.drop_tracks.contains(i)).map(|(_, t)| t).collect();
        n.vias = n.vias.into_iter().enumerate().filter(|(i, _)| !self.drop_vias.contains(i)).map(|(_, v)| v).collect();
        for (layer, width, net, pts) in &self.tracks {
            if *layer >= b.layers.len() {
                return Err(format!("no copper layer {layer}"));
            }
            for w in pts.windows(2) {
                if w[0].dist(w[1]) > 1e-6 {
                    n.tracks.push(Track { a: w[0], b: w[1], width: *width, layer: *layer, net: *net, locked: false });
                }
            }
        }
        for &(pos, net, dia, drill) in &self.vias {
            n.vias.push(Via { pos, dia, drill, net, span: None, locked: false });
        }
        Ok(n)
    }
}

/// Whether `after` may stand in for `before`: no connection lost, no fault that was not there.
/// Ok says what changed; Err says why not.
pub fn judge(before: &Board, after: &Board) -> Result<String, String> {
    judge_with(before, after, false)
}

/// The links still open on a board.
pub fn open_links(b: &Board) -> usize {
    drc::check(b).unconnected.iter().map(|u| u.1).sum()
}

/// The same; with `rip` a connection may be lost (copper taken up by hand, to be drawn anew),
/// but still no fault may come.
pub fn judge_with(before: &Board, after: &Board, rip: bool) -> Result<String, String> {
    let (rb, ra) = (drc::check(before), drc::check(after));
    let open = |r: &Report| r.unconnected.iter().map(|u| u.1).sum::<usize>();
    let mut why = Vec::new();
    if open(&ra) > open(&rb) && !rip {
        let lost: Vec<String> = ra.unconnected.iter().filter(|u| !rb.unconnected.iter().any(|o| o.0 == u.0 && o.1 >= u.1)).map(|u| after.net_name(u.0).to_string()).collect();
        why.push(format!("a connection is lost: {} link(s) open, {} before ({})", open(&ra), open(&rb), lost.join(" ")));
    }
    // A track end left in nothing is work not done, like an open link, and not a fault of the
    // edit: copper is laid and taken up a piece at a time.
    let new: Vec<&drc::Violation> = ra.violations.iter().filter(|v| v.kind != "dangling" && !rb.violations.iter().any(|o| o.kind == v.kind && o.at.dist(v.at) < 0.3)).collect();
    for v in new.iter().take(6) {
        why.push(format!("{} at ({:.2}, {:.2}): {}", v.kind, v.at.x, v.at.y, v.what));
    }
    if new.len() > 6 {
        why.push(format!("… {} faults more", new.len() - 6));
    }
    if !why.is_empty() {
        return Err(format!("refused, the board stays as it was:\n  {}", why.join("\n  ")));
    }
    Ok(format!(
        "track {:.1} → {:.1} mm, vias {} → {}, faults {} → {}, open links {} → {}",
        rb.track_length,
        ra.track_length,
        rb.vias,
        ra.vias,
        rb.violations.len(),
        ra.violations.len(),
        open(&rb),
        open(&ra)
    ))
}
