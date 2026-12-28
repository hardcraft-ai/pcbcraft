// SPDX-License-Identifier: Apache-2.0
//! A board routed with thin tracks and widened after (PCB-219). At the pins of a chip at 0.4 or
//! 0.5 mm a track of the default class leaves its neighbour no way out: 0.2 mm wide with 0.2 mm
//! kept beside it fills the pitch. A hand lays the board's thinnest track there, keeps the same
//! clearance, and goes on wide where there is room. So a routing that leaves links open is made
//! again with the default class at the least width the board may have, and each track then grows
//! back to its class's width as far as it keeps its clearance (`widen`).
//!
//! The clearance is never touched. Pairs and nets matched in length keep the width they have:
//! their impedance hangs on it.

use crate::board::{Board, ClassesKept, NetClass};
use crate::{drc, widen};

/// Never thinner than this, mm: what the common processes make at no extra cost.
const THINNEST: f64 = 0.1;
/// Without a word from the project or the fab, mm.
const UNSAID: f64 = 0.127;

/// The width the default class may be routed at: the project's own least track, or the fab's
/// where the project names none. None where that is hardly thinner than the class.
pub fn width(b: &Board, fab: Option<f64>) -> Option<f64> {
    let least = if b.rules.min_track > 0.0 { b.rules.min_track } else { fab.unwrap_or(UNSAID) };
    let w = least.max(THINNEST);
    (w < b.rules.track_width - 0.02).then_some(w)
}

/// What the board had before it was thinned.
pub struct Thinned {
    width: f64,
    classes: ClassesKept,
}

/// The default class at `w`. The nets of pairs, and those of `spared` (matched in length), get
/// a class of their own at the width they had.
pub fn thin(b: &mut Board, w: f64, spared: &[String]) -> Thinned {
    let was = Thinned { width: b.rules.track_width, classes: b.keep_classes() };
    let names: Vec<String> = (0..b.nets.len()).map(|n| b.net_name(n).to_string()).collect();
    let keep: Vec<usize> = (1..names.len()).filter(|&n| b.net_class.get(n).is_none_or(|&k| k == 0) && (spared.contains(&names[n]) || crate::classes::partner(&names[n], &names).is_some())).collect();
    if !keep.is_empty() {
        let wide = NetClass { name: "Default, pairs".into(), ..b.class_of(keep[0]) };
        b.add_run_class(wide, "Default", &keep, true);
    }
    b.rules.track_width = w;
    was
}

/// The classes as they were, and the tracks grown back towards their widths. A growth that
/// checks worse than the thin board is not taken.
pub fn grow_back(b: &mut Board, was: Thinned) -> widen::Report {
    b.rules.track_width = was.width;
    was.classes.restore(b);
    let thin = b.clone();
    let before = drc::check(b);
    let nets: Vec<usize> = (1..b.nets.len()).collect();
    let r = widen::widen(b, &nets, &widen::Params::default());
    let now = drc::check(b);
    if now.faults() > before.faults() || now.missing_links() > before.missing_links() {
        *b = thin;
        return widen::Report::default();
    }
    r
}
