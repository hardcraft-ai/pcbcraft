// SPDX-License-Identifier: Apache-2.0
//! The numbers a net class is made of: how wide a track must be for an impedance over a given
//! build-up, and how wide for a current.
//!
//! Closed formulas from the literature, good to a few percent: Hammerstad and Jensen (1980) for
//! the microstrip, Cohn's stripline in the form IPC-2141 gives it, the conformal mapping of the
//! grounded coplanar line (Wadell, Transmission Line Design Handbook, 1991), IPC-2141's coupling
//! terms for edge-coupled pairs, and the fit to IPC-2221's chart for current. They leave out the
//! solder mask and the slope a real track etches to. A maker that sells controlled impedance
//! runs a field solver, and has the last word.

use crate::maker::Stackup;
use std::f64::consts::{E, PI};

/// Impedance of free space, ohm.
const ETA0: f64 = 376.730_313_668;

/// Microstrip: a track of width `w` and thickness `t` a height `h` above a plane, on a
/// dielectric of relative permittivity `er`. Returns the impedance in ohms and the effective
/// permittivity, which sets the speed of the signal. Lengths in any one unit.
pub fn microstrip(w: f64, h: f64, t: f64, er: f64) -> (f64, f64) {
    let u = w / h;
    // A thick track acts a little wider than it is.
    let th = t / h;
    let du1 = if th > 0.0 { th / PI * (1.0 + 4.0 * E / (th * (1.0 / (6.517 * u).sqrt().tanh()).powi(2))).ln() } else { 0.0 };
    let dur = 0.5 * (1.0 + 1.0 / (er - 1.0).max(0.0).sqrt().cosh()) * du1;
    let z01 = |u: f64| {
        let f = 6.0 + (2.0 * PI - 6.0) * (-(30.666 / u).powf(0.7528)).exp();
        ETA0 / (2.0 * PI) * (f / u + (1.0 + 4.0 / (u * u)).sqrt()).ln()
    };
    let ee = |u: f64| {
        let a = 1.0 + ((u.powi(4) + (u / 52.0).powi(2)) / (u.powi(4) + 0.432)).ln() / 49.0 + (1.0 + (u / 18.1).powi(3)).ln() / 18.7;
        let b = 0.564 * ((er - 0.9) / (er + 3.0)).powf(0.053);
        (er + 1.0) / 2.0 + (er - 1.0) / 2.0 * (1.0 + 10.0 / u).powf(-a * b)
    };
    let (u1, ur) = (u + du1, u + dur);
    (z01(ur) / ee(ur).sqrt(), ee(ur) * (z01(u1) / z01(ur)).powi(2))
}

/// Stripline: a track between two planes, `h1` below it and `h2` above, in a dielectric of
/// permittivity `er1` below and `er2` above. The track need not be in the middle: the two halves
/// are worked out as if each were a centred line and taken in parallel.
pub fn stripline(w: f64, t: f64, h1: f64, er1: f64, h2: f64, er2: f64) -> f64 {
    let centred = |h: f64, er: f64| {
        let b = 2.0 * h + t;
        (60.0 / er.sqrt() * (4.0 * b / (0.67 * PI * (0.8 * w + t))).ln()).max(0.0)
    };
    let (a, b) = (centred(h1, er1), centred(h2, er2));
    if a + b <= 0.0 {
        0.0
    } else {
        2.0 * a * b / (a + b)
    }
}

/// Complete elliptic integral of the first kind, by the arithmetic-geometric mean.
fn ellip_k(k: f64) -> f64 {
    let (mut a, mut g) = (1.0, (1.0 - k * k).max(0.0).sqrt());
    for _ in 0..40 {
        if (a - g).abs() < 1e-15 {
            break;
        }
        (a, g) = ((a + g) / 2.0, (a * g).sqrt());
    }
    PI / (2.0 * a)
}

/// Grounded coplanar line: a track of width `w` with ground on its own layer a gap `s` away on
/// both sides, and a plane a height `h` below. The way to 50 ohms on a thick two layer board,
/// where a plain microstrip would be millimetres wide. The copper's thickness is left out.
pub fn coplanar(w: f64, s: f64, h: f64, er: f64) -> (f64, f64) {
    let k = w / (w + 2.0 * s);
    let k1 = (PI * w / (4.0 * h)).tanh() / (PI * (w + 2.0 * s) / (4.0 * h)).tanh();
    let dash = |k: f64| (1.0 - k * k).sqrt();
    let (side, down) = (ellip_k(k) / ellip_k(dash(k)), ellip_k(k1) / ellip_k(dash(k1)));
    let q = down / side;
    let eeff = (1.0 + er * q) / (1.0 + q);
    (60.0 * PI / eeff.sqrt() / (side + down), eeff)
}

/// What a track on a copper layer sees: the planes it runs over or between.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// One reference, `h` away through a dielectric of permittivity `er`.
    Microstrip { h: f64, er: f64 },
    /// Two references, one on each side.
    Stripline { h1: f64, er1: f64, h2: f64, er2: f64 },
}

/// A copper layer as a place for a line of given impedance.
#[derive(Clone, Debug)]
pub struct Seat {
    /// Copper layer, 0 is the front.
    pub layer: usize,
    /// Thickness of its copper, mm.
    pub t: f64,
    pub line: Line,
    /// The copper layers the line is referred to.
    pub refs: Vec<usize>,
    /// The board has no plane there: the figures hold only where there is copper on the
    /// reference layer under the track.
    pub assumed: bool,
}

/// Where a line on `layer` finds its reference in this build-up. `planes` has a bit for every
/// copper layer that is a plane; with none, the neighbouring copper layers are taken, and the
/// result marked as an assumption.
pub fn seat(stack: &Stackup, layer: usize, planes: u32) -> Option<Seat> {
    let copper: Vec<usize> = (0..stack.layers.len()).filter(|&i| stack.layers[i].kind == "copper").collect();
    let n = copper.len();
    if layer >= n || n < 2 {
        return None;
    }
    // Towards the front (-1) or the back (+1): the nearest plane, the distance to it, and the
    // permittivity of what lies between, layer upon layer as capacitors in series.
    let look = |dir: i32| -> Option<(usize, f64, f64)> {
        let mut k = layer as i32 + dir;
        while k >= 0 && (k as usize) < n {
            let to = k as usize;
            if planes == 0 || planes & (1 << to) != 0 {
                let (a, b) = (copper[layer.min(to)], copper[layer.max(to)]);
                let between = &stack.layers[a + 1..b];
                let h: f64 = between.iter().map(|l| l.thickness).sum();
                let series: f64 = between.iter().map(|l| l.thickness / if l.epsilon_r > 0.0 { l.epsilon_r } else { 4.5 }).sum();
                return (h > 0.0).then(|| (to, h, h / series));
            }
            k += dir;
        }
        None
    };
    let t = stack.layers[copper[layer]].thickness;
    let (line, refs) = match (look(-1), look(1)) {
        (Some((a, h2, er2)), Some((b, h1, er1))) => (Line::Stripline { h1, er1, h2, er2 }, vec![a, b]),
        (Some((a, h, er)), None) | (None, Some((a, h, er))) => (Line::Microstrip { h, er }, vec![a]),
        (None, None) => return None,
    };
    Some(Seat { layer, t, line, refs, assumed: planes == 0 })
}

impl Seat {
    /// Impedance of a single track of this width, ohm.
    pub fn z0(&self, w: f64) -> f64 {
        match self.line {
            Line::Microstrip { h, er } => microstrip(w, h, self.t, er).0,
            Line::Stripline { h1, er1, h2, er2 } => stripline(w, self.t, h1, er1, h2, er2),
        }
    }

    /// Differential impedance of two such tracks a gap `s` apart, ohm.
    pub fn zdiff(&self, w: f64, s: f64) -> f64 {
        match self.line {
            Line::Microstrip { h, .. } => 2.0 * self.z0(w) * (1.0 - 0.48 * (-0.96 * s / h).exp()),
            Line::Stripline { h1, h2, .. } => 2.0 * self.z0(w) * (1.0 - 0.347 * (-2.9 * s / (h1 + h2 + self.t)).exp()),
        }
    }

    /// Impedance with ground on the track's own layer a gap `s` away. Only for a line over one
    /// plane.
    pub fn z0_coplanar(&self, w: f64, s: f64) -> Option<f64> {
        match self.line {
            Line::Microstrip { h, er } => Some(coplanar(w, s, h, er).0),
            Line::Stripline { .. } => None,
        }
    }

    /// Delay of a signal along the line, picoseconds per millimetre.
    pub fn delay(&self, w: f64) -> f64 {
        let eeff = match self.line {
            Line::Microstrip { h, er } => microstrip(w, h, self.t, er).1,
            Line::Stripline { h1, er1, h2, er2 } => (er1 * h2 + er2 * h1) / (h1 + h2),
        };
        eeff.sqrt() / 0.299_792_458
    }
}

/// The width at which `z` (falling as the width grows) meets `target`, between `lo` and `hi`.
/// None when the target lies outside what those widths give.
pub fn width_for(z: impl Fn(f64) -> f64, target: f64, lo: f64, hi: f64) -> Option<f64> {
    if z(lo) < target || z(hi) > target {
        return None;
    }
    let (mut a, mut b) = (lo, hi);
    for _ in 0..60 {
        let m = (a + b) / 2.0;
        if z(m) > target {
            a = m;
        } else {
            b = m;
        }
    }
    Some((a + b) / 2.0)
}

const MM2_PER_MIL2: f64 = 0.000_645_16;

/// Copper cross-section, mm², that carries `amps` with a temperature rise of `rise` kelvin:
/// the fit to IPC-2221's chart, for a track on an outer layer or inside the board.
pub fn area_for_current(amps: f64, rise: f64, outer: bool) -> f64 {
    let k = if outer { 0.048 } else { 0.024 };
    (amps / (k * rise.powf(0.44))).powf(1.0 / 0.725) * MM2_PER_MIL2
}

/// The current a cross-section of `area` mm² carries with that rise.
pub fn current_of_area(area: f64, rise: f64, outer: bool) -> f64 {
    let k = if outer { 0.048 } else { 0.024 };
    k * rise.powf(0.44) * (area / MM2_PER_MIL2).powf(0.725)
}

/// The current one via carries: its barrel is a tube of plated copper, `plating` mm thick,
/// taken as a conductor in open air.
pub fn via_current(drill: f64, plating: f64, rise: f64) -> f64 {
    current_of_area(PI * (drill + plating) * plating, rise, true)
}

/// How far apart two conductors must be for the voltage between them (DC, or the peak of AC), mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spacing {
    /// Inside the board.
    pub inner: f64,
    /// On an outer layer under solder mask.
    pub coated: f64,
    /// On an outer layer, bare copper: pads.
    pub bare: f64,
    /// Between the leads and terminals of parts, bare.
    pub lead: f64,
}

/// The spacing IPC-2221's table of electrical clearance gives, for boards used below 3000 m.
/// It is spacing for function. Insulation that protects people follows the safety standard of
/// the product, which asks for more and counts the path along the surface.
pub fn spacing(volts: f64) -> Spacing {
    // Up to this voltage: inside, bare, under mask, leads.
    const ROWS: [(f64, [f64; 4]); 9] = [
        (15.0, [0.05, 0.1, 0.05, 0.13]),
        (30.0, [0.05, 0.1, 0.05, 0.25]),
        (50.0, [0.1, 0.6, 0.13, 0.4]),
        (100.0, [0.1, 0.6, 0.13, 0.5]),
        (150.0, [0.2, 0.6, 0.4, 0.8]),
        (170.0, [0.2, 1.25, 0.4, 0.8]),
        (250.0, [0.2, 1.25, 0.4, 0.8]),
        (300.0, [0.2, 1.25, 0.4, 0.8]),
        (500.0, [0.25, 2.5, 0.8, 1.5]),
    ];
    let v = volts.abs();
    let r = match ROWS.iter().find(|r| v <= r.0) {
        Some(r) => r.1,
        // Above 500 V the table grows by the volt.
        None => {
            let over = v - 500.0;
            [0.25 + 0.0025 * over, 2.5 + 0.005 * over, 0.8 + 0.00305 * over, 1.5 + 0.00305 * over]
        }
    };
    Spacing { inner: r[0], bare: r[1], coated: r[2], lead: r[3] }
}

/// Resistance of a track in ohms, at a copper temperature in °C.
pub fn resistance(w: f64, t: f64, length: f64, temp: f64) -> f64 {
    1.724e-5 * (1.0 + 0.00393 * (temp - 20.0)) * length / (w * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::maker::{StackLayer, Stackup};

    fn near(got: f64, want: f64, by: f64) -> bool {
        (got - want).abs() <= by
    }

    /// Figures known from tables and from practice.
    #[test]
    fn lines_agree_with_known_figures() {
        // 3 mm on 1.6 mm FR-4: the 50 ohm line every two layer RF board has.
        assert!(near(microstrip(3.0, 1.6, 0.035, 4.4).0, 50.0, 2.0), "{}", microstrip(3.0, 1.6, 0.035, 4.4).0);
        // On alumina the 50 ohm line is about as wide as the substrate is thick.
        assert!(near(microstrip(0.62, 0.635, 0.005, 9.8).0, 50.0, 2.0), "{}", microstrip(0.62, 0.635, 0.005, 9.8).0);
        // Wider is lower, a thicker board higher.
        assert!(microstrip(0.4, 0.2, 0.035, 4.4).0 < microstrip(0.3, 0.2, 0.035, 4.4).0);
        assert!(microstrip(0.3, 0.3, 0.035, 4.4).0 > microstrip(0.3, 0.2, 0.035, 4.4).0);
        // Effective permittivity lies between air's and the board's.
        let ee = microstrip(0.35, 0.21, 0.035, 4.4).1;
        assert!(ee > 2.5 && ee < 4.4, "{ee}");
        // A centred stripline, and the same from two unequal halves that add up to it.
        let z = stripline(0.35, 0.035, 0.4825, 4.4, 0.4825, 4.4);
        assert!(near(z, 51.4, 1.0), "{z}");
        assert!(stripline(0.35, 0.035, 0.2, 4.4, 0.8, 4.4) < z);
        // Grounded coplanar on a 1.6 mm board: about a millimetre wide for 50 ohms.
        let (z, ee) = coplanar(1.1, 0.2, 1.6, 4.4);
        assert!(near(z, 52.0, 3.0) && ee > 2.0 && ee < 3.5, "{z} {ee}");
        // A wide gap leaves the microstrip: both formulas then give about the same.
        assert!(near(coplanar(3.0, 6.0, 1.6, 4.4).0, microstrip(3.0, 1.6, 0.0, 4.4).0, 4.0));
    }

    fn four_layers() -> Stackup {
        let l = |kind: &str, thickness: f64, er: f64| StackLayer { kind: kind.into(), thickness, material: String::new(), epsilon_r: er };
        Stackup {
            name: "test".into(),
            nominal: 1.6,
            outer_oz: 1.0,
            inner_oz: 0.5,
            default: true,
            layers: vec![l("copper", 0.035, 0.0), l("prepreg", 0.21, 4.4), l("copper", 0.0152, 0.0), l("core", 1.065, 4.6), l("copper", 0.0152, 0.0), l("prepreg", 0.21, 4.4), l("copper", 0.035, 0.0)],
        }
    }

    #[test]
    fn a_layer_finds_its_reference() {
        let st = four_layers();
        // Planes on the two inner layers: the outer layers are microstrips over them.
        let front = seat(&st, 0, 0b0110).unwrap();
        assert_eq!(front.refs, vec![1]);
        assert_eq!(front.line, Line::Microstrip { h: 0.21, er: 4.4 });
        assert!(!front.assumed);
        let back = seat(&st, 3, 0b0110).unwrap();
        assert_eq!(back.refs, vec![2]);
        // A plane only on the third layer: the front looks through the second, copper and all.
        let far = seat(&st, 0, 0b0100).unwrap();
        assert_eq!(far.refs, vec![2]);
        match far.line {
            Line::Microstrip { h, er } => assert!(near(h, 0.21 + 0.0152 + 1.065, 1e-9) && er > 4.4 && er < 4.6, "{h} {er}"),
            _ => panic!("a stripline?"),
        }
        // An inner layer between two planes is a stripline; without planes it is an assumption.
        let inner = seat(&st, 1, 0b1001).unwrap();
        assert!(matches!(inner.line, Line::Stripline { .. }));
        assert_eq!(inner.refs, vec![0, 3]);
        assert!(seat(&st, 0, 0).unwrap().assumed);
        assert!(seat(&st, 4, 0).is_none());

        // 50 ohms over 0.21 mm of prepreg: between a third and half a millimetre.
        let w = width_for(|w| front.z0(w), 50.0, 0.05, 5.0).unwrap();
        assert!(w > 0.3 && w < 0.45, "{w}");
        assert!(near(front.z0(w), 50.0, 1e-6));
        // A pair for 90 ohms is narrower apart than close together.
        let close = width_for(|w| front.zdiff(w, 0.1), 90.0, 0.05, 5.0).unwrap();
        let apart = width_for(|w| front.zdiff(w, 0.3), 90.0, 0.05, 5.0).unwrap();
        assert!(close < apart && apart < w + 0.1, "{close} {apart}");
        // What no width gives is not made up.
        assert!(width_for(|w| front.z0(w), 300.0, 0.05, 5.0).is_none());
        // Light is slower in the board: 5 to 7 ps a millimetre.
        assert!(front.delay(w) > 5.0 && front.delay(w) < 7.0, "{}", front.delay(w));
    }

    #[test]
    fn current_agrees_with_the_chart() {
        // 1 A at 10 K on an outer layer of 35 um copper: about 0.3 mm.
        let w = area_for_current(1.0, 10.0, true) / 0.035;
        assert!(near(w, 0.30, 0.02), "{w}");
        // Inside the board it takes more than twice the copper.
        assert!(area_for_current(1.0, 10.0, false) > 2.0 * area_for_current(1.0, 10.0, true));
        assert!(near(current_of_area(area_for_current(2.5, 20.0, false), 20.0, false), 2.5, 1e-9));
        // A 0.3 mm via with 18 um of plating: between one and two amperes.
        let i = via_current(0.3, 0.018, 10.0);
        assert!(i > 1.0 && i < 2.0, "{i}");
        // Low voltages need no more room than any track gets; 48 V needs 0.6 mm between pads.
        assert_eq!(spacing(12.0), Spacing { inner: 0.05, coated: 0.05, bare: 0.1, lead: 0.13 });
        assert_eq!(spacing(48.0), Spacing { inner: 0.1, coated: 0.13, bare: 0.6, lead: 0.4 });
        assert_eq!(spacing(-48.0), spacing(48.0));
        assert_eq!(spacing(230.0).bare, 1.25);
        assert!((spacing(600.0).bare - 3.0).abs() < 1e-9 && (spacing(600.0).inner - 0.5).abs() < 1e-9);
        // 10 mm of 0.3 mm track in 35 um copper: about 16 milliohms.
        assert!(near(resistance(0.3, 0.035, 10.0, 20.0), 0.0164, 0.0005));
    }
}
