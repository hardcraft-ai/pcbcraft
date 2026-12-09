// SPDX-License-Identifier: Apache-2.0
//! How a routed board looks beside boards routed by hand: a handful of figures, each a ratio that
//! does not grow with the board, and each scored against the range the hand-routed boards of a
//! corpus fall in. The check says whether a board can be made; this says whether a designer would
//! have laid it so. It is for ranking boards that all pass the check, never a rule the router obeys.

use crate::board::{Board, PadKind};
use crate::drc;
use crate::geom::Pt;
use crate::json::Json;
use std::collections::HashMap;

/// One figure of the style, with the range a hand-routed board falls in.
#[derive(Clone, Debug)]
pub struct Figure {
    pub key: &'static str,
    pub what: &'static str,
    pub value: f64,
    /// Up to here the figure is as good as a hand's.
    pub good: f64,
    /// From here on it is worse than nearly every hand-routed board.
    pub bad: f64,
    /// 1 at `good` or better, 0 at `bad` or worse, straight between.
    pub score: f64,
}

#[derive(Clone, Debug)]
pub struct Style {
    pub figures: Vec<Figure>,
    /// The mean of the scores, 0..100.
    pub score: f64,
    /// Figures left out, and why (no pours filled, nothing routed).
    pub left_out: Vec<String>,
    /// Links still open: a board not joined in full is not to be compared on its style.
    pub open: usize,
}

/// What each figure is. The ranges it is scored by are data, not code: they come from the
/// hand-routed boards of a corpus, measured and calibrated apart from PCBCraft, and arrive as
/// `data/style-bands.json` (good up to, bad from: a lower figure is the better one).
const WHAT: &[(&str, &str)] = &[
    ("signal_vias_per_link", "vias of nets without a pour, for each link those nets need"),
    ("detour", "copper of the nets joined with track against their straight links"),
    ("corners_per_100_links", "corners of 90 degrees or sharper for each 100 links"),
    ("off_angle_pct", "copper at angles other than 0, 45 and 90 degrees, %"),
    ("unbundled_pct", "copper with no track of another net alongside, % (surface-mount boards)"),
    ("bends_per_100mm", "turns of 30 degrees or more in a run, for each 100 mm of copper"),
    ("side_entries_pct", "pads with copper that a track enters from the side, %"),
    ("off_side_pct", "copper on the other side than the parts' leads ask, % (two layers)"),
    ("plane_split_pct", "share of a filled plane outside its largest piece, %"),
];

const BANDS_JSON: &str = include_str!("../data/style-bands.json");

/// The bands as the data file gives them: key, good, bad.
pub fn bands() -> &'static [(String, f64, f64)] {
    static BANDS: std::sync::OnceLock<Vec<(String, f64, f64)>> = std::sync::OnceLock::new();
    BANDS.get_or_init(|| {
        let j = Json::parse(BANDS_JSON).expect("data/style-bands.json is JSON");
        j.get("bands")
            .map(|b| b.as_arr())
            .unwrap_or(&[])
            .iter()
            .filter_map(|b| Some((b.get("key")?.as_str()?.to_string(), b.get("good")?.as_f64()?, b.get("bad")?.as_f64()?)))
            .collect()
    })
}

/// When and from how many boards the bands were made, as the data file says.
pub fn bands_made() -> String {
    let j = Json::parse(BANDS_JSON).unwrap_or(Json::Null);
    let made = j.get("made").and_then(|m| m.as_str()).unwrap_or("?").to_string();
    let n = j.get("corpus").and_then(|c| c.get("boards")).map(|b| b.as_arr().len()).unwrap_or(0);
    format!("{made}, {n} hand-routed boards")
}

fn figure(key: &'static str, value: f64) -> Option<Figure> {
    let what = WHAT.iter().find(|w| w.0 == key).map(|w| w.1).unwrap_or("");
    let (_, good, bad) = bands().iter().find(|b| b.0 == key)?;
    let (good, bad) = (*good, *bad);
    let score = if value <= good { 1.0 } else if value >= bad { 0.0 } else { (bad - value) / (bad - good) };
    Some(Figure { key, what, value, good, bad, score })
}

/// Links a net needs: its pads less one.
fn links(b: &Board) -> usize {
    b.net_pads().iter().skip(1).map(|p| p.len().saturating_sub(1)).sum()
}

/// Share of copper length, of pieces 0.3 mm or longer, that runs beside a parallel track of another
/// net on its layer within 1 mm. Sampled every 0.25 mm, found through a grid of 2 mm cells.
pub fn bundled_share(b: &Board) -> f64 {
    const NEAR: f64 = 1.0;
    const CELL: f64 = 2.0;
    let segs: Vec<(Pt, Pt, f64, usize, usize)> = b.tracks.iter().map(|t| (t.a, t.b, t.a.dist(t.b), t.layer, t.net)).filter(|s| s.2 >= 0.3).collect();
    let mut grid: HashMap<(usize, i64, i64), Vec<usize>> = HashMap::new();
    for (k, s) in segs.iter().enumerate() {
        let (x0, x1) = ((s.0.x.min(s.1.x) / CELL).floor() as i64, (s.0.x.max(s.1.x) / CELL).floor() as i64);
        let (y0, y1) = ((s.0.y.min(s.1.y) / CELL).floor() as i64, (s.0.y.max(s.1.y) / CELL).floor() as i64);
        for i in x0..=x1 {
            for j in y0..=y1 {
                grid.entry((s.3, i, j)).or_default().push(k);
            }
        }
    }
    let (mut all, mut beside) = (0.0, 0.0);
    for s in &segs {
        let u = Pt::new((s.1.x - s.0.x) / s.2, (s.1.y - s.0.y) / s.2);
        let n = (s.2 / 0.25).round().max(1.0) as usize;
        for t in 0..n {
            let p = Pt::new(s.0.x + u.x * (t as f64 + 0.5) * s.2 / n as f64, s.0.y + u.y * (t as f64 + 0.5) * s.2 / n as f64);
            all += s.2 / n as f64;
            let (ci, cj) = ((p.x / CELL).floor() as i64, (p.y / CELL).floor() as i64);
            let found = (ci - 1..=ci + 1).any(|i| {
                (cj - 1..=cj + 1).any(|j| {
                    grid.get(&(s.3, i, j)).is_some_and(|v| {
                        v.iter().any(|&k| {
                            let o = &segs[k];
                            if o.4 == s.4 {
                                return false;
                            }
                            let w = Pt::new((o.1.x - o.0.x) / o.2, (o.1.y - o.0.y) / o.2);
                            if (u.x * w.y - u.y * w.x).abs() > 0.02 {
                                return false;
                            }
                            let d = Pt::new(p.x - o.0.x, p.y - o.0.y);
                            let along = d.x * w.x + d.y * w.y;
                            (0.0..=o.2).contains(&along) && (d.x * w.y - d.y * w.x).abs() <= NEAR
                        })
                    })
                })
            });
            if found {
                beside += s.2 / n as f64;
            }
        }
    }
    if all > 0.0 {
        100.0 * beside / all
    } else {
        0.0
    }
}

fn poly_area(p: &[Pt]) -> f64 {
    let n = p.len();
    (0..n).map(|i| p[i].x * p[(i + 1) % n].y - p[(i + 1) % n].x * p[i].y).sum::<f64>().abs() / 2.0
}

/// A place where track ends meet: net, layer, and the point in micrometres.
type Joint = (usize, usize, (i64, i64));

/// Turns of at least `min_deg` where two pieces of one net meet end to end on a layer and nothing
/// else meets them there (a branch is no turn).
pub fn bends(b: &Board, min_deg: f64) -> usize {
    let key = |p: Pt| ((p.x * 1e3).round() as i64, (p.y * 1e3).round() as i64);
    let mut ends: HashMap<Joint, Vec<(usize, bool)>> = HashMap::new();
    for (i, t) in b.tracks.iter().enumerate() {
        if t.a.dist(t.b) < 1e-6 {
            continue;
        }
        ends.entry((t.net, t.layer, key(t.a))).or_default().push((i, true));
        ends.entry((t.net, t.layer, key(t.b))).or_default().push((i, false));
    }
    let dir = |i: usize, at_a: bool| {
        let t = &b.tracks[i];
        let (p, q) = if at_a { (t.a, t.b) } else { (t.b, t.a) };
        (q.y - p.y).atan2(q.x - p.x)
    };
    ends.values()
        .filter(|v| v.len() == 2)
        .filter(|v| {
            // Both directions point away from the joint: a straight run has them opposite.
            let d = (dir(v[0].0, v[0].1) - dir(v[1].0, v[1].1)).abs().to_degrees() % 360.0;
            let between = if d > 180.0 { 360.0 - d } else { d };
            180.0 - between >= min_deg
        })
        .count()
}

/// On two layers, whether a hand would route on the back: the side the leads of most parts are
/// soldered on, the back for parts with leads through the board standing on the front.
pub fn expect_back(b: &Board) -> bool {
    let abs = b.abs_pads();
    let thru = abs.iter().filter(|p| p.kind == PadKind::Thru).count();
    let smd = abs.iter().filter(|p| p.kind == PadKind::Smd).count();
    let front_parts = b.parts.iter().filter(|p| !p.back).count() >= b.parts.len().div_ceil(2);
    (thru > smd) == front_parts
}

/// The style of the board's copper.
pub fn measure(b: &Board) -> Style {
    measure_with(b, &drc::check(b))
}

/// The same, from a check of the board already made.
pub fn measure_with(b: &Board, chk: &drc::Report) -> Style {
    let mut figures = Vec::new();
    let mut left_out = Vec::new();
    let n_links = links(b).max(1) as f64;
    let length: f64 = b.tracks.iter().map(|t| t.a.dist(t.b)).sum();
    if length < 1e-6 {
        return Style { figures, score: 0.0, left_out: vec!["no copper: nothing routed".into()], open: chk.missing_links() };
    }
    // Nets with a pour reach most pads through it, and a hand stitches its planes with vias of
    // its own: their vias and airwires say nothing of how the signals were laid.
    let poured: Vec<usize> = b.zones.iter().map(|z| z.net).collect();
    let pads = b.net_pads();
    let signal_links: usize = pads.iter().enumerate().skip(1).filter(|(n, _)| !poured.contains(n)).map(|(_, p)| p.len().saturating_sub(1)).sum();
    if signal_links > 0 {
        figures.extend(figure("signal_vias_per_link", b.vias.iter().filter(|v| !poured.contains(&v.net)).count() as f64 / signal_links as f64));
    }
    // A net left open has less copper than its links ask: only the nets joined in full count.
    let open: Vec<usize> = chk.unconnected.iter().map(|u| u.0).collect();
    let (mut air, mut laid) = (0.0, 0.0);
    for (n, p) in pads.iter().enumerate().skip(1) {
        if poured.contains(&n) || open.contains(&n) || p.len() < 2 {
            continue;
        }
        air += crate::board::mst_length(p, false);
        laid += b.tracks.iter().filter(|t| t.net == n).map(|t| t.a.dist(t.b)).sum::<f64>();
    }
    if air > 0.0 {
        figures.extend(figure("detour", laid / air));
    }
    figures.extend(figure("corners_per_100_links", 100.0 * (chk.acute_corners + chk.right_corners) as f64 / n_links));

    let off: f64 = b
        .tracks
        .iter()
        .filter(|t| t.a.dist(t.b) >= 0.3)
        .filter(|t| {
            let a = (t.b.y - t.a.y).atan2(t.b.x - t.a.x).to_degrees().rem_euclid(45.0);
            a > 1.0 && a < 44.0
        })
        .map(|t| t.a.dist(t.b))
        .sum();
    figures.extend(figure("off_angle_pct", 100.0 * off / length));
    let abs = b.abs_pads();
    // Bundles come of rows of fine pins; a board of leaded parts has none, by hand or not.
    let thru = abs.iter().filter(|p| p.kind == PadKind::Thru).count();
    let smd = abs.iter().filter(|p| p.kind == PadKind::Smd).count();
    if smd > thru {
        figures.extend(figure("unbundled_pct", 100.0 - bundled_share(b)));
    }
    figures.extend(figure("bends_per_100mm", 100.0 * bends(b, 30.0) as f64 / length));

    let with_copper = abs.iter().filter(|p| b.tracks.iter().any(|t| t.net == p.net && p.layers & (1 << t.layer) != 0 && (p.shape.sdf(t.a) <= 0.01 || p.shape.sdf(t.b) <= 0.01))).count();
    if with_copper > 0 {
        let mut side: Vec<(usize, usize)> = crate::entries::entries(b).iter().map(|e| (e.part, e.pad)).collect();
        side.sort_unstable();
        side.dedup();
        figures.extend(figure("side_entries_pct", 100.0 * side.len() as f64 / with_copper as f64));
    }

    // On two layers a hand routes on the side the leads are soldered on: the back for parts with
    // leads through the board, the front for parts on the surface.
    if b.layers.len() == 2 {
        let expect_back = expect_back(b);
        let on_back: f64 = b.tracks.iter().filter(|t| t.layer == b.layers.len() - 1).map(|t| t.a.dist(t.b)).sum();
        let other = if expect_back { length - on_back } else { on_back };
        figures.extend(figure("off_side_pct", 100.0 * other / length));
    }

    // A plane is a zone over most of its layer; a filled one should stay in one piece, small
    // islands aside: what counts is the share outside its largest piece.
    let mut planes: HashMap<(usize, usize), Vec<f64>> = HashMap::new();
    let board_area = b.bbox().area().max(1.0);
    let mut unfilled = false;
    for z in b.zones.iter().filter(|z| z.area > 0.3 * board_area) {
        if z.fills.is_empty() {
            unfilled = true;
            continue;
        }
        for (l, poly) in &z.fills {
            planes.entry((z.net, *l)).or_default().push(poly_area(poly));
        }
    }
    if !planes.is_empty() {
        let split: f64 = planes.values().map(|a| {
            let total: f64 = a.iter().sum();
            let most = a.iter().cloned().fold(0.0, f64::max);
            if total > 0.0 { 100.0 * (1.0 - most / total) } else { 0.0 }
        }).sum::<f64>() / planes.len() as f64;
        figures.extend(figure("plane_split_pct", split));
    } else if unfilled {
        left_out.push("plane_split_pct: the planes are not filled (pcbcraft fill)".into());
    }

    let score = 100.0 * figures.iter().map(|f| f.score).sum::<f64>() / figures.len() as f64;
    Style { figures, score, left_out, open: chk.missing_links() }
}

impl Style {
    pub fn json(&self) -> Json {
        Json::obj(vec![
            ("score", ((self.score * 10.0).round() / 10.0).into()),
            ("open", self.open.into()),
            (
                "figures",
                Json::Arr(
                    self.figures
                        .iter()
                        .map(|f| {
                            Json::obj(vec![
                                ("key", f.key.into()),
                                ("what", f.what.into()),
                                ("value", ((f.value * 1000.0).round() / 1000.0).into()),
                                ("good", f.good.into()),
                                ("bad", f.bad.into()),
                                ("score", ((f.score * 100.0).round() / 100.0).into()),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("left_out", Json::Arr(self.left_out.iter().map(|s| s.as_str().into()).collect())),
        ])
    }
}
