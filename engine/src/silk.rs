// SPDX-License-Identifier: Apache-2.0
//! The silkscreen: what is printed on the board for people to read.
//!
//! For now a look at what the footprints bring: every reference text, where it lands, and whether
//! it can be read there. A text is no use under a pad's solder, on top of another text, off the
//! board or too small for the print.

use crate::board::{Board, PadKind};
use crate::geom::{dist_seg_seg, Pt, RBox};

/// Smallest text the maker prints legibly, by default: height of a capital, mm.
pub const MIN_HEIGHT: f64 = 0.8;

#[derive(Debug, Default)]
pub struct Report {
    /// Reference texts on the silkscreen, shown and hidden.
    pub shown: usize,
    pub hidden: usize,
    /// Parts that have no reference text on the silkscreen at all.
    pub none: usize,
    /// Of the shown ones: (part, why), one line per trouble.
    pub too_small: Vec<String>,
    pub on_pads: Vec<String>,
    pub on_text: Vec<(String, String)>,
    pub off_board: Vec<String>,
    /// Shown texts with nothing wrong.
    pub clean: usize,
    /// Strokes of footprint drawings, for the size of the picture.
    pub strokes: usize,
}

fn corners(b: &RBox) -> [Pt; 4] {
    [Pt::new(-b.hx, -b.hy), Pt::new(b.hx, -b.hy), Pt::new(b.hx, b.hy), Pt::new(-b.hx, b.hy)].map(|p| b.c + crate::geom::rot(p, b.rot))
}

/// Do two boxes overlap? Turned any way.
pub fn overlap(a: &RBox, b: &RBox) -> bool {
    if a.c.dist(b.c) > a.hx.hypot(a.hy) + b.hx.hypot(b.hy) {
        return false;
    }
    let (ca, cb) = (corners(a), corners(b));
    if ca.iter().any(|p| b.sdf(*p) < 0.0) || cb.iter().any(|p| a.sdf(*p) < 0.0) {
        return true;
    }
    (0..4).any(|i| (0..4).any(|j| dist_seg_seg(ca[i], ca[(i + 1) % 4], cb[j], cb[(j + 1) % 4]) < 1e-9))
}

/// Judge the reference texts as they stand.
pub fn report(board: &Board, min_height: f64) -> Report {
    let mut rep = Report::default();
    let pads = board.abs_pads();
    let bb = board.bbox();
    // Every shown reference with its box and side.
    let mut boxes: Vec<(String, RBox, bool)> = Vec::new();
    for part in &board.parts {
        rep.strokes += part.silk.len();
        let refs: Vec<_> = part.texts.iter().filter(|t| t.reference).collect();
        if refs.is_empty() {
            rep.none += 1;
        }
        for t in refs {
            if t.hidden {
                rep.hidden += 1;
                continue;
            }
            rep.shown += 1;
            boxes.push((part.refdes.clone(), t.bounds(part.pos, part.rot), t.back));
            if t.height < min_height - 1e-9 {
                rep.too_small.push(format!("{} ({} mm)", part.refdes, t.height));
            }
        }
    }
    rep.strokes += board.silk.len();
    let n = board.layers.len();
    let mut bad = vec![false; boxes.len()];
    for (i, (name, b, back)) in boxes.iter().enumerate() {
        let layer = if *back { n.saturating_sub(1) } else { 0 };
        // Solder: pads on that side, and through holes on either.
        if pads.iter().any(|p| (p.kind != PadKind::Smd || p.layers & (1 << layer) != 0) && overlap(b, &p.shape)) {
            rep.on_pads.push(name.clone());
            bad[i] = true;
        }
        if corners(b).iter().any(|p| p.x < bb.lo.x || p.x > bb.hi.x || p.y < bb.lo.y || p.y > bb.hi.y) {
            rep.off_board.push(name.clone());
            bad[i] = true;
        }
        for (j, (other, c, back2)) in boxes.iter().enumerate().skip(i + 1) {
            if back == back2 && overlap(b, c) {
                rep.on_text.push((name.clone(), other.clone()));
                bad[i] = true;
                bad[j] = true;
            }
        }
    }
    for (i, (_, _, _)) in boxes.iter().enumerate() {
        let small = board.parts.iter().any(|p| p.refdes == boxes[i].0 && p.texts.iter().any(|t| t.reference && !t.hidden && t.height < min_height - 1e-9));
        if !bad[i] && !small {
            rep.clean += 1;
        }
    }
    rep
}
