// SPDX-License-Identifier: Apache-2.0
//! Board model: parts with pads, nets, outline, tracks and design rules. Lengths in millimetres.

use crate::geom::*;

pub const NO_NET: usize = 0;

/// A plated hole narrower than this, mm, holds no pin: a thermal via in a chip's pad.
const PIN_HOLE: f64 = 0.45;

/// The least side of a chip's heat pad, mm: a via with its ring stands in it with room to spare.
const HEAT_SIDE: f64 = 0.9;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PadKind {
    Smd,
    Thru,
    /// Hole without copper.
    NpThru,
}

#[derive(Clone, Debug)]
pub struct Pad {
    pub name: String,
    pub net: usize,
    /// Position in the part's own frame.
    pub pos: Pt,
    /// Rotation relative to the part.
    pub rot: f64,
    pub hx: f64,
    pub hy: f64,
    /// Corner radius.
    pub r: f64,
    pub kind: PadKind,
    /// Bit per copper layer, bit 0 is the front.
    pub layers: u32,
    /// The hole's largest size (a slot's length).
    pub drill: f64,
    /// The narrowest copper round the hole, from each side of a slot: what the hole clearance
    /// counts past. 0 without a hole.
    pub ring: f64,
    /// A supply pin of its part (a power input or output in the schematic symbol).
    pub power: bool,
    /// What the schematic symbol calls the pin: `USB_DP`, `VIN`, `RF_ANT`. Empty when it has
    /// no name.
    pub func: String,
    /// The pin's electrical type in the schematic as KiCad writes it: `power_in`, `power_out`,
    /// `input`, `passive` … Empty when the board does not say.
    pub pin_type: String,
}

/// An area where tracks or vias may not go.
#[derive(Clone, Debug)]
pub struct Keepout {
    /// Outline: in the part's own frame for a part, in board coordinates for the board.
    pub poly: Vec<Pt>,
    /// Bit per copper layer.
    pub layers: u32,
    pub no_tracks: bool,
    pub no_vias: bool,
    /// No zone copper is poured here.
    pub no_pour: bool,
    /// No part may stand here: the placer keeps the parts it moves out.
    pub no_parts: bool,
}

/// A footprint's 3D model: the file as the footprint names it (library variables unresolved)
/// and how the model sits on the footprint.
#[derive(Clone, Debug)]
pub struct Model3d {
    pub path: String,
    pub offset: [f64; 3],
    pub scale: [f64; 3],
    pub rotate: [f64; 3],
}

/// What a design variant changes on a part (KiCad 10's `(variant …)` in a footprint, and in a
/// symbol's instance): None keeps the part's own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartVariant {
    pub name: String,
    pub dnp: Option<bool>,
    pub in_bom: Option<bool>,
    pub in_pos: Option<bool>,
    pub fields: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct Part {
    pub refdes: String,
    pub value: String,
    pub footprint: String,
    /// Schematic sheet the part comes from, for example "/POWER/".
    pub sheet: String,
    /// Named fields from the schematic: datasheet, supplier part numbers and so on.
    pub fields: Vec<(String, String)>,
    /// Footprint attributes such as `smd`, `dnp`, `exclude_from_bom`.
    pub attrs: Vec<String>,
    /// What each design variant changes on it.
    pub variants: Vec<PartVariant>,
    /// Component classes the footprint carries: what kind of part it is (analog, fast, radio).
    pub classes: Vec<String>,
    /// 3D model named by the footprint, when it has one.
    pub model: Option<Model3d>,
    /// Areas the footprint keeps free of tracks or vias (under an antenna, around a mounting hole).
    pub keepouts: Vec<Keepout>,
    /// Outlines of every zone the footprint carries, in the part's own frame and in file order.
    /// The file stores them in board coordinates, so they have to be moved with the part.
    pub zone_polys: Vec<Vec<Vec<Pt>>>,
    pub pos: Pt,
    pub rot: f64,
    pub back: bool,
    pub locked: bool,
    /// The footprint's silkscreen: its drawing and its texts.
    pub silk: Vec<SilkLine>,
    pub texts: Vec<SilkText>,
    pub pads: Vec<Pad>,
    /// Courtyard in the part's own frame.
    pub body: Aabb,
    /// What stands on the board, in the part's own frame: the box round its pads and round its
    /// body as the footprint draws it (F.Fab), within the courtyard. The courtyard without the
    /// room it keeps round the part.
    pub core: Aabb,
    /// A frame: the box in its middle, in the part's own frame, where other parts may stand (the
    /// walls of a shield round what it covers). From a courtyard drawn as a ring, or, for a
    /// footprint with no courtyard, from pads of one net that ring an empty middle.
    pub hollow: Option<Aabb>,
}

impl Part {
    pub fn to_abs(&self, local: Pt) -> Pt {
        self.pos + rot(local, self.rot)
    }

    /// Courtyard on the board as an axis aligned box.
    pub fn abs_body(&self) -> Aabb {
        let mut b = Aabb::empty();
        for p in [self.body.lo, self.body.hi, Pt::new(self.body.lo.x, self.body.hi.y), Pt::new(self.body.hi.x, self.body.lo.y)] {
            b.add(self.to_abs(p));
        }
        b
    }

    /// The corners of the courtyard on the board, drawn in by `tol`, in order round it.
    pub fn turned_body(&self, tol: f64) -> [Pt; 4] {
        let b = self.body.grow(-tol);
        [b.lo, Pt::new(b.hi.x, b.lo.y), b.hi, Pt::new(b.lo.x, b.hi.y)].map(|p| self.to_abs(p))
    }

    /// The hollow of a frame on the board, as an axis aligned box.
    pub fn abs_hollow(&self) -> Option<Aabb> {
        let h = self.hollow?;
        let mut b = Aabb::empty();
        for p in [h.lo, h.hi, Pt::new(h.lo.x, h.hi.y), Pt::new(h.hi.x, h.lo.y)] {
            b.add(self.to_abs(p));
        }
        // Turned by other than a quarter turn, the box of the corners is larger than the hollow.
        let quarter = (self.rot / 90.0 - (self.rot / 90.0).round()).abs() < 1e-6;
        quarter.then_some(b)
    }

    /// The area the courtyards of the two parts share, each drawn in by `tol`: none when one
    /// stands wholly in the hollow of the other. The sides they are on are not looked at.
    pub fn shares(&self, o: &Part, tol: f64) -> f64 {
        self.box_shares(self.body, o, o.body, tol)
    }

    /// The area two parts stand on each other's ground, by the rule of the board's courtyards
    /// (`Rules::shared_yards`). Apart, as KiCad checks them: what the courtyards share. Shared
    /// (a trial, PCB-408): the courtyards may lie over one another, and no pad or body of a part
    /// may stand on the courtyard of another, so it is what the core of either shares with the
    /// courtyard of the other.
    pub fn meets(&self, o: &Part, tol: f64, shared: bool) -> f64 {
        if shared {
            self.box_shares(self.core, o, o.body, tol).max(self.box_shares(self.body, o, o.core, tol))
        } else {
            self.shares(o, tol)
        }
    }

    /// The holes of the part as it takes room on the other side of the board, in its own frame: a
    /// pin with its solder (true), which no part may stand on, or a hole nothing sticks out of,
    /// a locating peg's or a thermal via in a pad (false), which only a pad may not lie on.
    pub fn holes(&self) -> impl Iterator<Item = (Aabb, bool)> + '_ {
        self.pads.iter().filter(|d| d.kind != PadKind::Smd).map(|d| {
            let (s, c) = d.rot.to_radians().sin_cos();
            let (hx, hy) = (d.hx * c.abs() + d.hy * s.abs(), d.hx * s.abs() + d.hy * c.abs());
            let r = Pt::new(hx.max(d.drill / 2.0), hy.max(d.drill / 2.0));
            (Aabb { lo: d.pos - r, hi: d.pos + r }, d.kind == PadKind::Thru && d.drill >= PIN_HOLE)
        })
    }

    /// Does the part have pins soldered through the board?
    pub fn has_pins(&self) -> bool {
        self.holes().any(|h| h.1)
    }

    /// The area two parts of a board are in each other's way: on one side what their courtyards
    /// share ([`Part::meets`]); on opposite sides only the pins of one under the body of the
    /// other (a battery holder on the back is no bar to the parts in front of it, PCB-500).
    pub fn clashes(&self, o: &Part, tol: f64, shared: bool) -> f64 {
        if self.back == o.back {
            return self.meets(o, tol, shared);
        }
        let under = |a: &Part, b: &Part| a.holes().filter(|h| h.1).map(|h| a.box_shares(h.0, b, b.body, tol)).sum::<f64>();
        under(self, o) + under(o, self)
    }

    /// A box of the part's own frame on the board, as an axis aligned box.
    pub fn abs_box(&self, b: Aabb) -> Aabb {
        let mut out = Aabb::empty();
        for p in [b.lo, b.hi, Pt::new(b.lo.x, b.hi.y), Pt::new(b.hi.x, b.lo.y)] {
            out.add(self.to_abs(p));
        }
        out
    }

    /// The area a box of this part (`mine`, in its own frame) shares with a box of the other
    /// (`theirs`), each drawn in by `tol`: none when one stands wholly in the hollow of the other.
    fn box_shares(&self, mine: Aabb, o: &Part, theirs: Aabb, tol: f64) -> f64 {
        let (a, b) = (self.abs_box(mine).grow(-tol), o.abs_box(theirs).grow(-tol));
        let mut ov = a.overlap(&b);
        if ov <= 0.0 {
            return 0.0;
        }
        // A part at an angle off the quarter turns: its courtyard is the rectangle turned, not
        // the box round it. Where the two are apart along a side of either they share nothing.
        let quarter = |p: &Part| (p.rot / 90.0 - (p.rot / 90.0).round()).abs() < 1e-6;
        if !quarter(self) || !quarter(o) {
            let corners = |p: &Part, b: Aabb| {
                let b = b.grow(-tol);
                [b.lo, Pt::new(b.hi.x, b.lo.y), b.hi, Pt::new(b.lo.x, b.hi.y)].map(|q| p.to_abs(q))
            };
            let d = turned_overlap(&corners(self, mine), &corners(o, theirs));
            if d <= 0.0 {
                return 0.0;
            }
            ov = ov.min(d * d);
        }
        let within = |x: &Aabb, h: Option<Aabb>| h.is_some_and(|h| x.lo.x >= h.lo.x - 1e-9 && x.lo.y >= h.lo.y - 1e-9 && x.hi.x <= h.hi.x + 1e-9 && x.hi.y <= h.hi.y + 1e-9);
        if within(&a, o.abs_hollow()) || within(&b, self.abs_hollow()) { 0.0 } else { ov }
    }

    /// The box the placer on the GPU packs: the courtyard, or with shared courtyards (a trial,
    /// PCB-408) the box half way between the core and the courtyard, so that two parts of the same
    /// room round them stand with the core of each at the edge of the other's courtyard.
    pub fn packed(&self, shared: bool) -> Aabb {
        if !shared || self.core.is_empty() {
            return self.body;
        }
        let mid = |a: Pt, b: Pt| Pt::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
        Aabb { lo: mid(self.body.lo, self.core.lo), hi: mid(self.body.hi, self.core.hi) }
    }

    /// Middle of the part in its own frame: the middle of its pads, which is what the eye lines
    /// up, wherever the footprint's origin happens to be.
    pub fn center_local(&self) -> Pt {
        if self.pads.is_empty() {
            return self.body.center();
        }
        let mut b = Aabb::empty();
        for p in &self.pads {
            b.add(p.pos);
        }
        b.center()
    }

    pub fn center(&self) -> Pt {
        self.to_abs(self.center_local())
    }

    pub fn is_through(&self) -> bool {
        self.pads.iter().any(|p| p.kind != PadKind::Smd)
    }

    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields.iter().find(|f| f.0.eq_ignore_ascii_case(name)).map(|f| f.1.as_str()).filter(|v| !v.is_empty())
    }

    pub fn has_attr(&self, name: &str) -> bool {
        self.attrs.iter().any(|a| a == name)
    }

    /// Parts without any net stay where they are: mounting holes, fiducials, logos.
    pub fn has_nets(&self) -> bool {
        self.pads.iter().any(|p| p.net != NO_NET)
    }
}

#[derive(Clone, Debug)]
pub struct Track {
    pub a: Pt,
    pub b: Pt,
    pub width: f64,
    pub layer: usize,
    pub net: usize,
    /// Laid by hand and to stay: routing, placing and the other steps that take copper up leave
    /// it where it is.
    pub locked: bool,
}

impl Track {
    /// What knows this piece again on a copy of the board, or after the tracks were laid anew.
    pub fn key(&self) -> TrackKey {
        TrackKey { a: key_of(self.a), b: key_of(self.b), layer: self.layer, net: self.net }
    }

    /// The box round its centre line, without its width.
    pub fn bbox(&self) -> Aabb {
        Aabb { lo: Pt::new(self.a.x.min(self.b.x), self.a.y.min(self.b.y)), hi: Pt::new(self.a.x.max(self.b.x), self.a.y.max(self.b.y)) }
    }
}

/// A point to 0.1 µm, as a key.
fn key_of(p: Pt) -> (i64, i64) {
    ((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64)
}

/// A track known by its ends (to 0.1 µm, in their order), layer and net: the same piece of
/// copper on a copy of the board, or after the tracks were laid anew.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TrackKey {
    a: (i64, i64),
    b: (i64, i64),
    layer: usize,
    net: usize,
}

/// A via known by its place (to 0.1 µm) and net.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ViaKey {
    at: (i64, i64),
    net: usize,
}

/// A board's net classes and their rules as they stand, to be put back after a run that gave
/// nets classes of its own ([`Board::add_run_class`]).
#[derive(Clone, Debug)]
pub struct ClassesKept {
    pub classes: Vec<NetClass>,
    pub net_class: Vec<usize>,
    pub apart: Vec<(String, String, f64)>,
    pub class_layers: Vec<(String, Vec<String>)>,
    pub class_no_vias: Vec<String>,
}

impl ClassesKept {
    /// Puts the board's classes and their rules back as they were.
    pub fn restore(self, b: &mut Board) {
        (b.classes, b.net_class, b.apart, b.class_layers, b.class_no_vias) = (self.classes, self.net_class, self.apart, self.class_layers, self.class_no_vias);
    }
}

/// Copper held where it lies for a while, as locked copper that routing and tidying leave be:
/// [`Board::hold`] locks it, [`Board::release`] lets it go again.
#[derive(Clone, Debug, Default)]
pub struct Held {
    pub tracks: std::collections::HashSet<TrackKey>,
    pub vias: std::collections::HashSet<ViaKey>,
}

impl Held {
    /// The loose (not locked) tracks and vias of `b` that `track` and `via` choose.
    pub fn loose(b: &Board, track: impl Fn(&Track) -> bool, via: impl Fn(&Via) -> bool) -> Held {
        Held { tracks: b.tracks.iter().filter(|t| !t.locked && track(t)).map(Track::key).collect(), vias: b.vias.iter().filter(|v| !v.locked && via(v)).map(Via::key).collect() }
    }

    /// These tracks, and no vias.
    pub fn tracks<'a>(tracks: impl IntoIterator<Item = &'a Track>) -> Held {
        Held { tracks: tracks.into_iter().map(Track::key).collect(), ..Default::default() }
    }
}

#[derive(Clone, Debug)]
pub struct Via {
    pub pos: Pt,
    pub dia: f64,
    pub drill: f64,
    pub net: usize,
    /// The copper layers it joins, first and last, for a blind or buried via. None: from the
    /// front to the back.
    pub span: Option<(usize, usize)>,
    /// As for a track: it stays.
    pub locked: bool,
}

impl Via {
    /// What knows this via again on a copy of the board.
    pub fn key(&self) -> ViaKey {
        ViaKey { at: key_of(self.pos), net: self.net }
    }

    /// The layers it has copper on.
    pub fn layer_mask(&self, nl: usize) -> u32 {
        let (a, b) = self.span.unwrap_or((0, nl.max(1) - 1));
        (a..=b.min(nl.max(1) - 1)).fold(0, |m, l| m | (1 << l))
    }

    /// A laser hole: one layer pair deep and smaller than any drill bit (KiCad's micro via). A
    /// buried hole between two adjacent layers (a core) is drilled, at 0.15 mm or more.
    pub fn laser(&self) -> bool {
        self.span.is_some_and(|(a, b)| b == a + 1) && self.drill < 0.15 - 1e-6
    }

    /// Does it go through the whole board?
    pub fn through(&self, nl: usize) -> bool {
        self.span.is_none_or(|(a, b)| a == 0 && b + 1 >= nl)
    }
}

#[derive(Clone, Debug)]
pub struct Rules {
    pub clearance: f64,
    pub track_width: f64,
    pub via_dia: f64,
    pub via_drill: f64,
    pub edge_clearance: f64,
    pub hole_clearance: f64,
    pub hole_to_hole: f64,
    /// Smallest text the project's own rules allow, mm. 0: the project does not say.
    pub text_height: f64,
    /// Courtyards may lie over one another, and no pad or body of a part may stand on the
    /// courtyard of another (a trial, PCB-408). So when the project ignores KiCad's courtyard
    /// overlaps (`rule_severities.courtyards_overlap`), or `PCBCRAFT_YARDS=shared` says so.
    pub shared_yards: bool,
    /// The project's board minimums for a via through the board: its diameter, its hole and its
    /// ring, mm. 0: the project does not say. KiCad's check calls a via under them an error.
    pub min_via: f64,
    pub min_drill: f64,
    pub min_ring: f64,
    /// The project's least track width, mm. 0: the project does not say.
    pub min_track: f64,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            clearance: 0.2,
            track_width: 0.2,
            via_dia: 0.6,
            via_drill: 0.3,
            edge_clearance: 0.5,
            hole_clearance: 0.25,
            hole_to_hole: 0.25,
            text_height: 0.0,
            shared_yards: false,
            min_via: 0.0,
            min_drill: 0.0,
            min_ring: 0.0,
            min_track: 0.0,
        }
    }
}

/// Net class: how the nets in it are drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct NetClass {
    pub name: String,
    pub clearance: f64,
    pub track_width: f64,
    pub via_dia: f64,
    pub via_drill: f64,
}

#[derive(Clone, Debug)]
pub struct Zone {
    pub net: usize,
    /// Bit per copper layer.
    pub layers: u32,
    /// Area inside the zone's outline, mm².
    pub area: f64,
    /// The outlines, as drawn.
    pub polys: Vec<Vec<Pt>>,
    /// Where zones overlap, the one with the higher number gets the copper.
    pub priority: i64,
    /// The copper KiCad poured, when the file holds it and the copper around it has not changed
    /// since: one outline per piece, with the layer it is on.
    pub fills: Vec<(usize, Vec<Pt>)>,
    /// How far its copper keeps from other nets' at the least, mm, whatever their classes say,
    /// and the narrowest strip of it that is poured.
    pub gap: f64,
    pub min_width: f64,
}

/// Pad placed on the board.
#[derive(Clone, Debug)]
pub struct AbsPad {
    pub part: usize,
    pub pad: usize,
    pub net: usize,
    pub shape: RBox,
    pub layers: u32,
    pub kind: PadKind,
    pub drill: f64,
    /// As `Pad::ring`.
    pub ring: f64,
}

/// How far other nets' copper keeps from a pad, mm: the clearance `gap` between the two nets, or
/// more where the pad has a hole that wants it - the board's hole clearance `hc` (KiCad's
/// `hole_clearance`, copper to the hole's edge) less the ring round the hole; a hole without copper
/// wants the whole of it.
pub fn pad_keep(kind: PadKind, drill: f64, ring: f64, hc: f64, gap: f64) -> f64 {
    match kind {
        PadKind::NpThru => hc,
        PadKind::Thru if drill > 0.0 => gap.max(hc - ring),
        _ => gap,
    }
}

impl AbsPad {
    /// As [`pad_keep`].
    pub fn keep(&self, hc: f64, gap: f64) -> f64 {
        pad_keep(self.kind, self.drill, self.ring, hc, gap)
    }
    /// Does the track end in this pad, on a layer the pad has? `within` mm past the pad's edge
    /// counts too (half the track's width: its round end reaches in). The net is not looked at.
    pub fn holds_end(&self, t: &Track, within: f64) -> bool {
        self.layers & (1 << t.layer) != 0 && (self.shape.sdf(t.a) <= within || self.shape.sdf(t.b) <= within)
    }
}

/// How far two rectangles (corners in order) reach into each other: the least of their overlaps
/// along the sides of both, mm; nothing or less when a side of one has the other wholly beyond it.
pub fn turned_overlap(a: &[Pt; 4], b: &[Pt; 4]) -> f64 {
    let mut least = f64::INFINITY;
    for r in [a, b] {
        for k in 0..2 {
            let (p, q) = (r[k], r[k + 1]);
            let len = p.dist(q);
            if len < 1e-9 {
                continue;
            }
            // The normal of this side; both rectangles cast on it.
            let (nx, ny) = (-(q.y - p.y) / len, (q.x - p.x) / len);
            let span = |c: &[Pt; 4]| c.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                let d = v.x * nx + v.y * ny;
                (lo.min(d), hi.max(d))
            });
            let (sa, sb) = (span(a), span(b));
            least = least.min(sa.1.min(sb.1) - sa.0.max(sb.0));
        }
    }
    least
}

/// A stroke of silkscreen ink. On a part: in the part's own frame.
#[derive(Clone, Debug)]
pub struct SilkLine {
    pub a: Pt,
    pub b: Pt,
    pub width: f64,
    pub back: bool,
    /// Drawn by the placer of names, which takes it away and draws it anew when it runs.
    pub placed: bool,
}

/// A text printed on the silkscreen. On a part: placed in the part's own frame, with `rot` on top
/// of the part's rotation.
#[derive(Clone, Debug)]
pub struct SilkText {
    pub text: String,
    pub pos: Pt,
    pub rot: f64,
    /// Height of a capital letter and width of a letter's cell, mm.
    pub height: f64,
    pub width: f64,
    /// Stroke of the letters, mm.
    pub thickness: f64,
    pub back: bool,
    pub hidden: bool,
    /// The part's reference (R1, U3 …) and not some other text.
    pub reference: bool,
    /// Written by the placer of names: an entry of a table.
    pub placed: bool,
    /// How the lines of a text of several lines line up in the text's own frame: -1 their left
    /// ends, 1 their right ends, 0 their middles.
    pub align: i8,
}

impl SilkText {
    /// The box the text takes on the board, when its frame is at `origin`, turned by `turn`.
    pub fn bounds(&self, origin: Pt, turn: f64) -> RBox {
        // Several lines stand around the text's place, a line's pitch apart.
        let lines = self.text.trim_end().lines().count().max(1) as f64;
        let n = self.text.lines().map(|l| l.chars().count()).max().unwrap_or(0).max(1) as f64;
        RBox { c: origin + rot(self.pos, turn), hx: n * self.width * 0.43 + self.thickness / 2.0, hy: (lines - 1.0) * self.height * 0.81 + self.height / 2.0 + self.thickness / 2.0, r: 0.0, rot: turn + self.rot }
    }
}

/// A filled shape of ink on the silkscreen.
#[derive(Clone, Debug)]
pub struct SilkArea {
    pub pts: Vec<Pt>,
    pub back: bool,
}

/// Something the board says about itself, drawn by `marks`: its name and revision in letters,
/// the same as a code for a camera, a frame kept free for a sticker, a logo.
#[derive(Clone, Debug)]
pub struct Mark {
    /// "name", "code", "label" or "logo".
    pub kind: String,
    /// What was asked for when it was drawn, as kept in the file: the kind of code and the size
    /// of its squares, the size of the sticker.
    pub spec: Vec<String>,
    /// The room it takes on the board.
    pub area: Aabb,
    pub back: bool,
    /// Its drawing.
    pub lines: Vec<SilkLine>,
    pub texts: Vec<SilkText>,
    pub ink: Vec<SilkArea>,
}

/// Tracks of this many nets (besides the pour's own) on a poured inner layer make it a signal
/// layer with a fill, not a plane (PCB-482): a plane carries none, or a short piece or two.
pub const SIGNAL_POUR_NETS: usize = 4;

#[derive(Clone, Debug, Default)]
pub struct Board {
    /// Which chip a capacitor serves, as its schematic says: its reference, the chip's, a pin of
    /// it when one is named, and how it was told ("field" for a Serves field, "schematic" for the
    /// chip drawn nearest it). Read with the schematic, not written to the board.
    pub owners: std::collections::HashMap<String, (String, Option<String>, &'static str)>,
    /// Copper layers from front to back.
    pub layers: Vec<String>,
    /// Net names, index is the net number, 0 is "no net".
    pub nets: Vec<String>,
    pub parts: Vec<Part>,
    /// The design variants of the board besides the default one (KiCad 10 `(variants …)`).
    pub variants: Vec<String>,
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
    /// Board outline as line segments.
    pub edges: Vec<(Pt, Pt)>,
    /// V-cuts of a panel, as straight lines across it.
    pub vcuts: Vec<(Pt, Pt)>,
    pub rules: Rules,
    /// Copper zones: net and the layers it fills.
    pub zones: Vec<Zone>,
    /// Keep-out areas drawn on the board itself.
    pub keepouts: Vec<Keepout>,
    /// Net classes besides the default one, which lives in `rules`.
    pub classes: Vec<NetClass>,
    /// Class per net: 0 is the default, k > 0 is `classes[k - 1]`.
    pub net_class: Vec<usize>,
    /// Classes whose tracks should keep apart where there is room: the two class names and the
    /// distance wished for, mm. A wish, not a rule: the router pays to come nearer, and may.
    pub apart: Vec<(String, String, f64)>,
    /// Classes that keep one clearance among their own nets and a larger one, the class's, to
    /// everything else: the class and the clearance among its own, mm. This is how a group of
    /// nets at one high voltage is insulated from the rest of the board without being pushed
    /// apart from each other.
    pub among: Vec<(String, f64)>,
    /// Component classes whose parts should stand apart where there is room: the two class names
    /// and the distance wished for between the parts, mm. A wish too: the placer pays to come nearer.
    pub part_apart: Vec<(String, String, f64)>,
    /// Areas closed to component classes: the class and the area's name. The placer keeps the
    /// parts it moves out; what is locked there stays.
    pub part_out_of: Vec<(String, String)>,
    /// Edges wished by component classes: the class and top, bottom, left or right.
    pub part_edge: Vec<(String, String)>,
    /// Classes whose tracks are kept to some layers, as KiCad's rules keep them: the class and
    /// the layer names.
    pub class_layers: Vec<(String, Vec<String>)>,
    /// Classes that take no vias.
    pub class_no_vias: Vec<String>,
    /// Named rule areas of the board, with their outlines.
    pub areas: Vec<(String, Vec<Pt>)>,
    /// Per side, front and back: the vias are open in the solder mask there, not covered by it.
    pub open_vias: [bool; 2],
    /// Silkscreen drawn on the board itself, not as part of a footprint.
    pub silk: Vec<SilkLine>,
    pub texts: Vec<SilkText>,
    /// Filled shapes on the silkscreen of the board.
    pub ink: Vec<SilkArea>,
    /// What the board says about itself in print. Their drawing is here and not in `silk`,
    /// `texts` and `ink`.
    pub marks: Vec<Mark>,
    /// Name and revision as the file's title block gives them; empty when it gives none.
    pub title: String,
    pub rev: String,
    /// Thickness of the finished board as its file gives it, mm; 0 when it gives none.
    pub thickness: f64,
}

impl Board {
    /// Locks the loose tracks and vias that `what` names; gives what it locked, for
    /// [`Board::release`]. What was locked already stays as it is.
    pub fn hold(&mut self, what: &Held) -> Held {
        let mut done = Held::default();
        for t in self.tracks.iter_mut().filter(|t| !t.locked && what.tracks.contains(&t.key())) {
            t.locked = true;
            done.tracks.insert(t.key());
        }
        for v in self.vias.iter_mut().filter(|v| !v.locked && what.vias.contains(&v.key())) {
            v.locked = true;
            done.vias.insert(v.key());
        }
        done
    }

    /// The classes and their rules as they stand, for [`ClassesKept::restore`].
    pub fn keep_classes(&self) -> ClassesKept {
        ClassesKept { classes: self.classes.clone(), net_class: self.net_class.clone(), apart: self.apart.clone(), class_layers: self.class_layers.clone(), class_no_vias: self.class_no_vias.clone() }
    }

    /// A class of its own for `nets` for one run: `class`, under the rules of layers and vias
    /// of the class `like`, and with `apart` its wishes to keep apart from other classes too.
    /// Gives the class's number as `net_class` holds it.
    pub fn add_run_class(&mut self, class: NetClass, like: &str, nets: &[usize], apart: bool) -> usize {
        let name = class.name.clone();
        if apart {
            let wishes: Vec<(String, String, f64)> = self
                .apart
                .iter()
                .filter_map(|(x, y, d)| match (x == like, y == like) {
                    (true, _) => Some((name.clone(), y.clone(), *d)),
                    (_, true) => Some((x.clone(), name.clone(), *d)),
                    _ => None,
                })
                .collect();
            self.apart.extend(wishes);
        }
        if let Some(l) = self.class_layers.iter().find(|(c, _)| c == like).map(|x| x.1.clone()) {
            self.class_layers.push((name.clone(), l));
        }
        if self.class_no_vias.iter().any(|c| c == like) {
            self.class_no_vias.push(name);
        }
        self.classes.push(class);
        let own = self.classes.len();
        if let Some(&top) = nets.iter().max() {
            if self.net_class.len() <= top {
                self.net_class.resize(top + 1, 0);
            }
        }
        for &n in nets {
            self.net_class[n] = own;
        }
        own
    }

    /// Lets go of the tracks and vias that `held` names: they are loose again.
    pub fn release(&mut self, held: &Held) {
        for t in self.tracks.iter_mut().filter(|t| t.locked && held.tracks.contains(&t.key())) {
            t.locked = false;
        }
        for v in self.vias.iter_mut().filter(|v| v.locked && held.vias.contains(&v.key())) {
            v.locked = false;
        }
    }

    /// Take up the copper that may be taken up: all but what is locked.
    /// The zones' fills go with it when anything was taken up: they were poured round copper that
    /// is gone (the clearance holes of another net's vias), and a via laid later where such a hole
    /// was would read as standing outside its plane and be taken away as leading nowhere. Without
    /// fills a zone counts by its outline until it is poured again (`pcbcraft fill`).
    pub fn drop_copper(&mut self) {
        let before = self.tracks.len() + self.vias.len();
        self.tracks.retain(|t| t.locked);
        self.vias.retain(|v| v.locked);
        if self.tracks.len() + self.vias.len() < before {
            for z in self.zones.iter_mut() {
                z.fills.clear();
            }
        }
    }

    /// For each part, a net whose locked copper ends on one of its pads. Such a part is held by
    /// that copper: it stays locked as long as the copper is.
    pub fn held(&self) -> Vec<Option<usize>> {
        let nl = self.layers.len();
        let mut out = vec![None; self.parts.len()];
        let ends: Vec<(Pt, u32, usize)> = self
            .tracks
            .iter()
            .filter(|t| t.locked)
            .flat_map(|t| [(t.a, 1u32 << t.layer, t.net), (t.b, 1u32 << t.layer, t.net)])
            .chain(self.vias.iter().filter(|v| v.locked).map(|v| (v.pos, v.layer_mask(nl), v.net)))
            .collect();
        if ends.is_empty() {
            return out;
        }
        for p in self.abs_pads() {
            if out[p.part].is_none() {
                out[p.part] = ends.iter().find(|e| e.2 == p.net && e.1 & p.layers != 0 && p.shape.sdf(e.0) <= 1e-6).map(|e| e.2);
            }
        }
        out
    }

    /// Lock the parts locked copper holds. Returns how many were not locked before.
    pub fn hold_parts(&mut self) -> usize {
        let mut n = 0;
        let held = self.held();
        for (p, h) in self.parts.iter_mut().zip(held) {
            if h.is_some() && !p.locked {
                p.locked = true;
                n += 1;
            }
        }
        n
    }

    /// The nets that locked copper joins completely: nothing is left to route on them.
    pub fn locked_nets(&self) -> Vec<usize> {
        let mut nets: Vec<usize> = self.tracks.iter().filter(|t| t.locked).map(|t| t.net).chain(self.vias.iter().filter(|v| v.locked).map(|v| v.net)).collect();
        nets.sort_unstable();
        nets.dedup();
        if nets.is_empty() {
            return nets;
        }
        let mut only = self.clone();
        only.drop_copper();
        let open: Vec<usize> = crate::drc::check(&only).unconnected.iter().map(|u| u.0).collect();
        nets.retain(|n| *n != 0 && !open.contains(n));
        nets
    }

    pub fn abs_pads(&self) -> Vec<AbsPad> {
        let all = self.all_layers();
        let mut v = Vec::new();
        for (pi, part) in self.parts.iter().enumerate() {
            for (di, pad) in part.pads.iter().enumerate() {
                let shape = RBox { c: part.to_abs(pad.pos), hx: pad.hx, hy: pad.hy, r: pad.r, rot: part.rot + pad.rot };
                let layers = if pad.kind == PadKind::Smd { pad.layers } else { all };
                v.push(AbsPad { part: pi, pad: di, net: pad.net, shape, layers, kind: pad.kind, drill: pad.drill, ring: pad.ring });
            }
        }
        v
    }

    /// Whether a pad is the heat pad of a chip: a surface pad under its body, with pads of the
    /// part standing in a row on two opposite sides of it. Such a pad has little or no way out on
    /// its own layer and takes open vias in it as a matter of course: they are how it is joined
    /// and cooled.
    pub fn heat_pad(&self, part: usize, pad: usize) -> bool {
        let q = &self.parts[part];
        let d = &q.pads[pad];
        if d.kind != PadKind::Smd || d.net == NO_NET || d.layers == 0 || q.pads.len() < 5 || 2.0 * d.hx.min(d.hy) < HEAT_SIDE {
            return false;
        }
        // Larger than the pins round it, as a ball among balls is not. A pad may be drawn in pieces
        // of one name, the heat pad and the pins alike: all the pieces of a name count together.
        let mut names: Vec<(&str, f64)> = Vec::new();
        for o in q.pads.iter().filter(|o| !o.name.is_empty() && o.kind == PadKind::Smd && o.layers & d.layers != 0) {
            let size = 4.0 * o.hx * o.hy;
            match names.iter_mut().find(|n| n.0 == o.name) {
                Some(n) => n.1 += size,
                None => names.push((&o.name, size)),
            }
        }
        let whole = names.iter().find(|n| n.0 == d.name).map_or(4.0 * d.hx * d.hy, |n| n.1);
        let mut pins: Vec<f64> = names.iter().filter(|n| n.0 != d.name).map(|n| n.1).collect();
        pins.sort_by(f64::total_cmp);
        if pins.get(pins.len() / 2).is_none_or(|p| whole < 2.0 * p) {
            return false;
        }
        // Where the others stand, in the pad's own frame.
        let others: Vec<Pt> = q.pads.iter().filter(|o| o.name != d.name && !o.name.is_empty() && o.layers & d.layers != 0).map(|o| rot(o.pos - d.pos, -d.rot)).collect();
        let row = |out: &dyn Fn(&Pt) -> bool| others.iter().filter(|p| out(p)).count() >= 2;
        let beside = |p: &Pt| p.y.abs() <= d.hy.max(1.0);
        let along = |p: &Pt| p.x.abs() <= d.hx.max(1.0);
        (row(&|p| p.x > d.hx && beside(p)) && row(&|p| p.x < -d.hx && beside(p))) || (row(&|p| p.y > d.hy && along(p)) && row(&|p| p.y < -d.hy && along(p)))
    }

    /// Every keep-out area in board coordinates: the board's own and those of the parts.
    pub fn abs_keepouts(&self) -> Vec<Keepout> {
        let mut v = self.drawn_keepouts();
        v.extend(crate::barrier::strips(self).into_iter().map(|(_, k)| k));
        v
    }

    /// The keep-out areas the file holds, in board coordinates: without the strips under
    /// isolating parts ([`crate::barrier`]), which nobody drew and which are no fault to cross.
    pub fn drawn_keepouts(&self) -> Vec<Keepout> {
        let mut v = self.keepouts.clone();
        for part in &self.parts {
            for k in &part.keepouts {
                v.push(Keepout { poly: k.poly.iter().map(|p| part.to_abs(*p)).collect(), ..k.clone() });
            }
        }
        v
    }

    pub fn all_layers(&self) -> u32 {
        (1u32 << self.layers.len()) - 1
    }

    /// Is the point on the board: inside its outline and in no hole of it? Every point is on a
    /// board that has no outline.
    pub fn holds(&self, p: Pt) -> bool {
        self.edges.is_empty() || self.edges.iter().filter(|(a, b)| (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x).count() % 2 == 1
    }

    /// Per part: whether it waits beside the board, not placed yet: its courtyard wholly outside
    /// the box of the outline. None waits on a board without an outline.
    pub fn waiting(&self) -> Vec<bool> {
        if self.edges.is_empty() {
            return vec![false; self.parts.len()];
        }
        let outline = self.bbox();
        self.parts.iter().map(|p| p.abs_body().overlap(&outline) <= 0.0).collect()
    }

    /// Outline box, or the box around the parts when the board has no outline yet.
    pub fn bbox(&self) -> Aabb {
        let mut b = Aabb::empty();
        for (p, q) in &self.edges {
            b.add(*p);
            b.add(*q);
        }
        if b.is_empty() {
            for part in &self.parts {
                let a = part.abs_body();
                b.add(a.lo);
                b.add(a.hi);
            }
            for t in &self.tracks {
                b.add(t.a);
                b.add(t.b);
            }
            if b.is_empty() {
                b.add(Pt::new(0.0, 0.0));
            }
            b = b.grow(2.0);
        }
        b
    }

    /// Width, clearance and via size of a net, from its class.
    /// The copper layers a net's tracks may use, by the rules of its class: all where it has none.
    pub fn layers_of(&self, net: usize) -> u32 {
        let class = self.class_of(net).name;
        let names: Vec<&String> = self.class_layers.iter().filter(|(c, _)| *c == class).flat_map(|(_, l)| l).collect();
        if names.is_empty() {
            return self.all_layers();
        }
        (0..self.layers.len()).filter(|&i| names.iter().any(|n| **n == self.layers[i])).fold(0, |m, i| m | 1 << i)
    }

    /// Whether a net's class forbids vias.
    pub fn no_vias(&self, net: usize) -> bool {
        let class = self.class_of(net).name;
        self.class_no_vias.contains(&class)
    }

    pub fn class_of(&self, net: usize) -> NetClass {
        match self.net_class.get(net) {
            Some(&k) if k > 0 && k <= self.classes.len() => self.classes[k - 1].clone(),
            _ => NetClass {
                name: "Default".into(),
                clearance: self.rules.clearance,
                track_width: self.rules.track_width,
                via_dia: self.rules.via_dia,
                via_drill: self.rules.via_drill,
            },
        }
    }

    /// The distance the classes of two nets should keep where there is room, if any is wished.
    pub fn wish(&self, a: usize, b: usize) -> Option<f64> {
        if self.apart.is_empty() {
            return None;
        }
        let (x, y) = (self.class_of(a).name, self.class_of(b).name);
        self.apart.iter().filter(|w| (w.0 == x && w.1 == y) || (w.0 == y && w.1 == x)).map(|w| w.2).fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))))
    }

    /// The distance two parts should keep where there is room, by their component classes.
    /// Two parts on opposite sides of a board with a plane inside wish nothing of each other:
    /// the plane stands between them. Without a plane, a part under another is as near as one
    /// beside it.
    pub fn part_wish(&self, a: usize, b: usize) -> Option<f64> {
        let (x, y) = (&self.parts[a].classes, &self.parts[b].classes);
        if x.is_empty() || y.is_empty() || self.part_apart.is_empty() {
            return None;
        }
        let (p, q) = (&self.parts[a], &self.parts[b]);
        if p.back != q.back && !p.has_pins() && !q.has_pins() && self.poured_layer_mask() != 0 {
            return None;
        }
        self.part_apart.iter().filter(|w| (x.contains(&w.0) && y.contains(&w.1)) || (y.contains(&w.0) && x.contains(&w.1))).map(|w| w.2).fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))))
    }

    /// The clearance a class keeps among its own nets, when it sets one.
    pub fn among_of(&self, class: &str) -> Option<f64> {
        self.among.iter().find(|(c, _)| c == class).map(|(_, v)| *v)
    }

    /// What a via's hole asks of the copper of other nets beyond its clearance: the board's hole
    /// clearance (KiCad's `hole_clearance`, copper to the hole's edge) less the ring round the
    /// hole, as a gap from the via's copper. 0 where the ring is wide enough.
    pub fn hole_room(&self, v: &Via) -> f64 {
        (self.rules.hole_clearance - (v.dia - v.drill) / 2.0).max(0.0)
    }

    /// The gap the copper of `net` keeps from via `v` of another net: the clearance of the two,
    /// or what its hole asks, whichever is more.
    pub fn via_gap(&self, net: usize, v: &Via) -> f64 {
        self.pair_clearance(net, v.net).max(self.hole_room(v))
    }

    /// The gap the copper of `net` keeps from a pad of another net: the clearance of the two, or
    /// what the pad's hole asks (a hole without copper the board's whole hole clearance). As the
    /// check counts it.
    pub fn pad_gap(&self, net: usize, p: &AbsPad) -> f64 {
        p.keep(self.rules.hole_clearance, self.pair_clearance(net, p.net))
    }

    /// Clearance between copper of two nets: the larger of the two classes' values, or, for two
    /// nets of one class that sets a clearance among its own, that.
    pub fn pair_clearance(&self, a: usize, b: usize) -> f64 {
        if self.classes.is_empty() {
            return self.rules.clearance;
        }
        let (x, y) = (self.class_of(a), self.class_of(b));
        match self.among_of(&x.name) {
            Some(own) if x.name == y.name => own,
            _ => x.clearance.max(y.clearance),
        }
    }

    /// Layers on which the net has a zone.
    pub fn zone_layers(&self, net: usize) -> u32 {
        self.zones.iter().filter(|z| z.net == net).fold(0, |m, z| m | z.layers)
    }

    /// Plane layers on which the net has a zone. Such a zone connects the vias and through-hole
    /// pads of its net that stand inside its outline, and only those: see `zone_at`. A pour on a
    /// layer that also carries tracks gets cut up by them and is not trusted to connect.
    pub fn plane_layers(&self, net: usize) -> u32 {
        self.zone_layers(net) & self.plane_layer_mask()
    }

    /// The zone whose copper is at a point of a layer: the one of highest priority, of the
    /// smallest among equals, whose outline holds the point. None where nothing is poured.
    /// `keepouts` are the board's, from `abs_keepouts`.
    pub fn zone_at(&self, p: Pt, layer: usize, keepouts: &[Keepout]) -> Option<usize> {
        let bit = 1u32 << layer;
        if keepouts.iter().any(|k| k.no_pour && k.layers & bit != 0 && point_in_poly(p, &k.poly)) {
            return None;
        }
        (0..self.zones.len())
            .filter(|&i| self.zones[i].layers & bit != 0 && self.zones[i].polys.iter().any(|poly| point_in_poly(p, poly)))
            .max_by(|&a, &b| self.zones[a].priority.cmp(&self.zones[b].priority).then(self.zones[b].area.total_cmp(&self.zones[a].area)))
    }

    /// Inner layers poured over: their zones together cover most of the board. A plane, or a
    /// signal layer with a fill round its tracks; either stands between the two sides.
    pub fn poured_layer_mask(&self) -> u32 {
        let n = self.layers.len();
        let most = self.bbox().area() * 0.7;
        (1..n.saturating_sub(1)).filter(|&l| self.zones.iter().filter(|z| z.layers & (1 << l) != 0).map(|z| z.area).sum::<f64>() >= most).fold(0, |m, l| m | (1 << l))
    }

    /// Layers given over to planes: inner layers poured over ([`Board::poured_layer_mask`]) that
    /// carry no tracks of their own. One with tracks of several nets that have no zone on it is a
    /// signal layer with a fill round them, as fast lines are often laid between ground pours, and
    /// is routed as a signal layer (PCB-482).
    pub fn plane_layer_mask(&self) -> u32 {
        let poured = self.poured_layer_mask();
        if poured == 0 {
            return 0;
        }
        let mut signal = 0u32;
        for l in 0..self.layers.len() {
            if poured & (1 << l) == 0 {
                continue;
            }
            let poured_nets: Vec<usize> = self.zones.iter().filter(|z| z.layers & (1 << l) != 0).map(|z| z.net).collect();
            let mut nets: Vec<usize> = Vec::new();
            for t in self.tracks.iter().filter(|t| t.layer == l && t.net != NO_NET && !poured_nets.contains(&t.net)) {
                if !nets.contains(&t.net) {
                    nets.push(t.net);
                    if nets.len() >= SIGNAL_POUR_NETS {
                        signal |= 1 << l;
                        break;
                    }
                }
            }
        }
        poured & !signal
    }

    /// Nets that have a zone.
    pub fn zone_nets(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self.zones.iter().map(|z| z.net).collect();
        v.sort();
        v.dedup();
        v
    }

    pub fn net_id(&self, name: &str) -> Option<usize> {
        self.nets.iter().position(|n| n == name).filter(|&i| i != NO_NET)
    }

    pub fn net_name(&self, net: usize) -> &str {
        self.nets.get(net).map(|s| s.as_str()).unwrap_or("?")
    }

    pub fn track_length(&self) -> f64 {
        self.tracks.iter().map(|t| t.a.dist(t.b)).sum::<f64>() + 0.0
    }

    /// Pad positions per net.
    pub fn net_pads(&self) -> Vec<Vec<Pt>> {
        let mut v = vec![Vec::new(); self.nets.len()];
        for part in &self.parts {
            for pad in &part.pads {
                if pad.net != NO_NET && pad.kind != PadKind::NpThru && pad.net < v.len() {
                    v[pad.net].push(part.to_abs(pad.pos));
                }
            }
        }
        v
    }

    /// Total length of the shortest straight connections between the pads of every net:
    /// the wiring a placement asks for, before any routing.
    pub fn airwire_length(&self) -> f64 {
        self.net_pads().iter().map(|p| mst_length(p, false)).sum()
    }
}

/// Length of the minimum spanning tree over the points.
pub fn mst_length(pts: &[Pt], manhattan: bool) -> f64 {
    let n = pts.len();
    if n < 2 {
        return 0.0;
    }
    let d = |a: Pt, b: Pt| if manhattan { a.manhattan(b) } else { a.dist(b) };
    let mut best = vec![f64::INFINITY; n];
    let mut used = vec![false; n];
    let mut cur = 0;
    let mut total = 0.0;
    used[0] = true;
    for _ in 1..n {
        let mut next = usize::MAX;
        let mut nd = f64::INFINITY;
        for j in 0..n {
            if used[j] {
                continue;
            }
            let dj = d(pts[cur], pts[j]);
            if dj < best[j] {
                best[j] = dj;
            }
            if best[j] < nd {
                nd = best[j];
                next = j;
            }
        }
        used[next] = true;
        total += nd;
        cur = next;
    }
    total
}
