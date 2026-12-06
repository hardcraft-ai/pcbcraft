//! Lines of the reports the commands print: the same wording wherever a check, a route or a
//! move tells of faults, matched lengths out of range and nets nearer than their classes wish.

use crate::board::Board;
use crate::classes::Near;
use crate::drc::Violation;

/// A length match out of range: its nets, the millimetres allowed, and their lengths.
pub type Skew = (Vec<String>, f64, Vec<f64>);

/// One line per length match out of range.
pub fn skew_lines(skews: &[Skew]) -> Vec<String> {
    skews
        .iter()
        .map(|(nets, within, lens)| {
            let parts: Vec<String> = nets.iter().zip(lens).map(|(n, l)| format!("{n} {l:.2}")).collect();
            let spread = lens.iter().cloned().fold(f64::MIN, f64::max) - lens.iter().cloned().fold(f64::MAX, f64::min);
            format!("  skew       {:.2} mm apart, {within} allowed: {} mm (tracks and the height through each via; pcbcraft tune matches them)", spread, parts.join(", "))
        })
        .collect()
}

/// Nets nearer to each other than their classes wish: no fault of the check, and what KiCad's
/// check lists as warnings. The longest few, and the sum.
pub fn near_lines(b: &Board, near: &[Near]) -> Vec<String> {
    let mut out: Vec<String> = near
        .iter()
        .take(4)
        .map(|n| format!("  near       {} and {} on {}: {:.1} mm of track nearer than {} mm, {:.2} mm at the nearest (their classes wish apart; no fault)", b.net_name(n.a), b.net_name(n.b), b.layers[n.layer], n.length, n.by, n.least.max(0.0)))
        .collect();
    if near.len() > 4 {
        out.push(format!("  near       … and {} more pairs of nets, {:.1} mm of track in all (pcbcraft classes lists them)", near.len() - 4, near.iter().map(|n| n.length).sum::<f64>()));
    }
    out
}

/// One fault as a line: what and where, and for a fault of distance how near it is and how near
/// it may be. A kind without a distance (a track end that meets nothing) has no figures.
pub fn violation_line(v: &Violation) -> String {
    let head = format!("  {:<10} {} at ({:.2}, {:.2})", v.kind, v.what, v.at.x, v.at.y);
    if v.actual == 0.0 && v.required == 0.0 {
        head
    } else {
        format!("{head}: {:.3} mm, needs {:.3}", v.actual, v.required)
    }
}
