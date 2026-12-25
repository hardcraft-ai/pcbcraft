// SPDX-License-Identifier: Apache-2.0
//! What a fab's price for a board depends on, read from the board: its size and shape, layers
//! and thickness, the smallest track and hole, the vias, and for assembly the parts fitted on each
//! side, their kinds and their joints. These are the figures a fab's order form asks for, and
//! the ones a quote is kept with, so that later boards can be priced from earlier quotes.

use crate::board::{Board, PadKind};
use crate::fab;
use crate::json::Json;

/// The figures of one board.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Figures {
    /// The box around the outline, mm.
    pub width: f64,
    pub height: f64,
    /// Copper layers.
    pub layers: usize,
    /// Thickness of the finished board, mm.
    pub thickness: f64,
    /// Is the outline anything but its own box: corners cut, a point, a curve?
    pub shaped: bool,
    /// Closed cuts inside the outline: slots and openings a mill makes.
    pub cutouts: usize,
    /// All that the mill travels: the outline and the cuts inside it, mm.
    pub milled: f64,
    /// The narrowest track on the board, mm (0 with no tracks yet).
    pub track: f64,
    /// The clearance the board's rules ask, mm.
    pub clearance: f64,
    /// The smallest drilled hole, of a via or a pad, mm.
    pub hole: f64,
    pub vias: usize,
    /// Vias that do not go from the front to the back.
    pub blind: usize,
    /// Drilled holes in all: vias and the holes of pads.
    pub holes: usize,
    /// Parts fitted (in the bill of materials) on the front and on the back.
    pub front: usize,
    pub back: usize,
    /// Kinds of part: the lines of the bill of materials.
    pub kinds: usize,
    /// Joints of surface-mounted pads and of leads through holes, on fitted parts.
    pub smd_joints: usize,
    pub hole_joints: usize,
    /// Fitted parts with leads through holes.
    pub hole_parts: usize,
    /// Parts on the board that are not fitted.
    pub not_fitted: usize,
}

impl Figures {
    /// Area of the box the board is cut from, cm².
    pub fn area(&self) -> f64 {
        self.width * self.height / 100.0
    }

    /// Sides with parts to fit.
    pub fn sides(&self) -> usize {
        (self.front > 0) as usize + (self.back > 0) as usize
    }

    pub fn to_json(&self) -> Json {
        let n = |v: usize| Json::from(v as f64);
        let r = |v: f64| Json::from((v * 1000.0).round() / 1000.0);
        Json::obj(vec![
            ("width", r(self.width)),
            ("height", r(self.height)),
            ("area_cm2", r(self.area())),
            ("layers", n(self.layers)),
            ("thickness", r(self.thickness)),
            ("shaped", self.shaped.into()),
            ("cutouts", n(self.cutouts)),
            ("milled_mm", r(self.milled)),
            ("track", r(self.track)),
            ("clearance", r(self.clearance)),
            ("hole", r(self.hole)),
            ("vias", n(self.vias)),
            ("blind_vias", n(self.blind)),
            ("holes", n(self.holes)),
            ("parts_front", n(self.front)),
            ("parts_back", n(self.back)),
            ("sides", n(self.sides())),
            ("kinds", n(self.kinds)),
            ("smd_joints", n(self.smd_joints)),
            ("hole_joints", n(self.hole_joints)),
            ("hole_parts", n(self.hole_parts)),
            ("not_fitted", n(self.not_fitted)),
        ])
    }
}

/// The figures of `board`, `thickness` mm thick.
pub fn figures(board: &Board, thickness: f64) -> Figures {
    let bb = board.bbox();
    let (width, height) = if bb.is_empty() { (0.0, 0.0) } else { (bb.hi.x - bb.lo.x, bb.hi.y - bb.lo.y) };
    let (rings, _) = crate::enclosure::loops(&board.edges);
    let ring_area = |r: &[crate::geom::Pt]| (0..r.len()).map(|i| r[i].x * r[(i + 1) % r.len()].y - r[(i + 1) % r.len()].x * r[i].y).sum::<f64>().abs() / 2.0;
    let rings: Vec<&Vec<crate::geom::Pt>> = rings.iter().filter(|r| r.len() >= 3).collect();
    // The largest ring is the outline; it is a plain board when it fills its own box.
    let outer = rings.iter().map(|r| ring_area(r)).fold(0.0, f64::max);
    let milled: f64 = board.edges.iter().map(|(p, q)| ((q.x - p.x).powi(2) + (q.y - p.y).powi(2)).sqrt()).sum();
    let fitted: Vec<&crate::board::Part> = board.parts.iter().filter(|p| fab::fitted(p)).collect();
    let joints = |kind: PadKind| fitted.iter().map(|p| p.pads.iter().filter(|d| d.kind == kind && !d.name.is_empty()).count()).sum::<usize>();
    let pad_holes: Vec<f64> = board.parts.iter().flat_map(|p| p.pads.iter()).filter(|d| d.kind != PadKind::Smd && d.drill > 0.0).map(|d| d.drill).collect();
    let smallest = |v: &mut dyn Iterator<Item = f64>| v.fold(f64::INFINITY, f64::min);
    let hole = smallest(&mut board.vias.iter().map(|v| v.drill).chain(pad_holes.iter().copied()).filter(|d| *d > 0.0));
    let track = smallest(&mut board.tracks.iter().map(|t| t.width).filter(|w| *w > 0.0));
    Figures {
        width,
        height,
        layers: board.layers.len(),
        thickness,
        // Rounded corners are no shape of their own: no fab asks more for them.
        shaped: outer > 0.0 && (outer - width * height).abs() > 0.01 * width * height && crate::outline::corner_of(&board.edges).is_none(),
        cutouts: rings.len().saturating_sub(1),
        milled,
        track: if track.is_finite() { track } else { 0.0 },
        clearance: board.rules.clearance,
        hole: if hole.is_finite() { hole } else { 0.0 },
        vias: board.vias.len(),
        blind: board.vias.iter().filter(|v| v.span.is_some_and(|(a, b)| a != 0 || b + 1 != board.layers.len())).count(),
        holes: board.vias.len() + pad_holes.len(),
        front: fitted.iter().filter(|p| !p.back).count(),
        back: fitted.iter().filter(|p| p.back).count(),
        kinds: fab::bom_lines(board).0.len(),
        smd_joints: joints(PadKind::Smd),
        hole_joints: joints(PadKind::Thru),
        hole_parts: fitted.iter().filter(|p| p.pads.iter().any(|d| d.kind == PadKind::Thru)).count(),
        not_fitted: board.parts.iter().filter(|p| !p.pads.is_empty() && p.has_attr("dnp")).count(),
    }
}
