// SPDX-License-Identifier: Apache-2.0
//! The ways into a made board for whoever has to measure it: a logic analyser's header (the
//! `logic-header` skill: a 2x4 header whose part has the fields CH1, CH3, CH5, CH7), or the test
//! points of a bed-of-nails fixture (`pcbcraft jig`). A board with neither can only be measured
//! by soldering wires to it, so `release` does not make one a revision unless told why
//! (`--no-probe "why"`), `fab` warns and `check` says so.
//!
//! The rest is advice, never a refusal: a ground point near each corner (a probe's ground clip
//! has somewhere to go wherever the probe is), loops for hooks on the supplies in a colour that
//! says which supply each is, and loops and headers left unfitted, soldered on by hand to the
//! boards that are measured. The colours are the workspace's own (`probe` in its
//! `settings.json`); without them the ones below.

use crate::board::{Board, Part, PadKind, NO_NET};
use crate::json::Json;

/// A colour of loop and the nets it is for: `ground`, `input` (what the board is fed from), a
/// voltage as written in net names (`5V`, `3V3`), `supply` (any other), `signal`. `part` is the
/// number of the loop of that colour that the workspace buys, as its part's fields say it.
#[derive(Clone, Debug, PartialEq)]
pub struct Colour {
    pub colour: String,
    pub nets: String,
    pub part: String,
}

/// What the workspace has said of its loops, or the plain default.
#[derive(Clone, Debug)]
pub struct Settings {
    pub colours: Vec<Colour>,
    /// Names of the nets a board is fed from, without + and the like.
    pub input: Vec<String>,
}

impl Default for Settings {
    fn default() -> Settings {
        let c = |colour: &str, nets: &str| Colour { colour: colour.into(), nets: nets.into(), part: String::new() };
        Settings {
            colours: vec![c("black", "ground"), c("red", "input"), c("orange", "5V"), c("yellow", "3V3"), c("white", "supply"), c("green", "signal"), c("blue", "signal")],
            input: ["VIN", "VBAT", "BAT", "VBUS", "VSYS", "VUSB"].iter().map(|s| s.to_string()).collect(),
        }
    }
}

impl Settings {
    /// From the `probe` of a settings file: `{"colours": [{"colour", "nets", "part"}..],
    /// "input": [..]}`; what it leaves out stays as by default.
    pub fn from_json(j: Option<&Json>) -> Settings {
        let mut s = Settings::default();
        let Some(j) = j else { return s };
        let text = |x: &Json, k: &str| x.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        if let Some(cs) = j.get("colours") {
            let got: Vec<Colour> = cs.as_arr().iter().map(|x| Colour { colour: text(x, "colour").to_lowercase(), nets: text(x, "nets"), part: text(x, "part") }).filter(|c| !c.colour.is_empty() && !c.nets.is_empty()).collect();
            if !got.is_empty() {
                s.colours = got;
            }
        }
        if let Some(i) = j.get("input") {
            let got: Vec<String> = i.as_arr().iter().filter_map(|v| v.as_str()).map(|v| v.trim().to_uppercase()).filter(|v| !v.is_empty()).collect();
            if !got.is_empty() {
                s.input = got;
            }
        }
        s
    }

    /// The workspace's: `probe` in `settings.json` at its root.
    pub fn of_workspace() -> Settings {
        let file = crate::workspace::root().join("settings.json");
        let j = std::fs::read_to_string(file).ok().and_then(|t| Json::parse(&t).ok());
        Settings::from_json(j.as_ref().and_then(|j| j.get("probe")))
    }

    /// What a net is to a loop: ground, input, a voltage (5V, 3V3), supply or signal.
    pub fn role(&self, net: &str) -> String {
        if crate::names::ground(net) {
            return "ground".into();
        }
        let short: String = crate::names::short(net).chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        // VIN, or VIN_3V3: the input with its voltage after it (VBAT_SENSE is a signal).
        let fed = self.input.iter().any(|i| short == *i || short.strip_prefix(i.as_str()).and_then(|r| r.strip_prefix('_')).is_some_and(|r| crate::parts::net_volts(r).is_some()));
        if fed {
            return "input".into();
        }
        match crate::parts::net_volts(net) {
            Some(v) if v > 0.0 => {
                let written = |n: &str| crate::parts::net_volts(n).is_some_and(|w| (w - v).abs() < 1e-6);
                match self.colours.iter().find(|c| written(&c.nets)) {
                    Some(c) => c.nets.clone(),
                    None => "supply".into(),
                }
            }
            _ if crate::names::supply(net) => "supply".into(),
            _ => "signal".into(),
        }
    }

    /// A role that is a voltage of its own (3V3, 5V) or any other supply: one where a board may
    /// have rails side by side.
    fn is_rail(&self, role: &str) -> bool {
        role == "supply" || crate::parts::net_volts(role).is_some()
    }

    /// The colours a net's loop may be. Where the board has several rails of the same voltage
    /// (`parallel`), a colour tells them apart: any colour of a rail will do for each.
    pub fn colours_for_on(&self, net: &str, parallel: bool) -> Vec<&Colour> {
        let mut v = self.colours_for(net);
        if parallel && self.is_rail(&self.role(net)) {
            for c in &self.colours {
                if self.is_rail(&c.nets) && !v.iter().any(|x| x.colour == c.colour) {
                    v.push(c);
                }
            }
        }
        v
    }

    /// The colours a net's loop may be.
    pub fn colours_for(&self, net: &str) -> Vec<&Colour> {
        let r = self.role(net);
        let same = |c: &&Colour| c.nets.eq_ignore_ascii_case(&r) || (crate::parts::net_volts(&c.nets).is_some() && crate::parts::net_volts(&c.nets) == crate::parts::net_volts(&r));
        self.colours.iter().filter(same).collect()
    }

    fn words(q: &Part) -> Vec<String> {
        std::iter::once(q.value.as_str()).chain(q.fields.iter().map(|(_, v)| v.as_str())).map(|w| w.to_lowercase()).collect()
    }

    /// The colour a loop is by its part's number (`5001` in a field matches `Maker 5001` in the
    /// settings, and the other way round).
    fn colour_by_number(&self, q: &Part) -> Option<&Colour> {
        let plain = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
        let alike = |a: &str, b: &str| {
            let (a, b) = (plain(a), plain(b));
            let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
            short.len() >= 4 && long.ends_with(&short)
        };
        let words = Settings::words(q);
        self.colours.iter().find(|c| !c.part.is_empty() && words.iter().any(|w| alike(w, &c.part)))
    }

    /// The colour a loop is, by its part's number or the colour's name in its value or fields.
    pub fn colour_of(&self, q: &Part) -> Option<&Colour> {
        let words = Settings::words(q);
        self.colour_by_number(q).or_else(|| self.colours.iter().find(|c| words.iter().any(|w| w.split(|ch: char| !ch.is_ascii_alphabetic()).any(|x| x == c.colour))))
    }

    /// Is the part a loop for a hook: a test point that is one, by its footprint or its number.
    pub fn is_loop(&self, q: &Part) -> bool {
        let f = q.footprint.to_lowercase();
        crate::jig::is_point(q) && (f.contains("loop") || f.contains("keystone") || self.colour_by_number(q).is_some())
    }
}

/// Is the part a logic analyser's header: one whose fields name the channels of its pins.
pub fn is_logic_header(q: &Part) -> bool {
    q.fields.iter().any(|(k, _)| matches!(k.to_uppercase().as_str(), "CH1" | "CH3" | "CH5" | "CH7"))
}

/// The ways into a board, and what is worth saying of them.
#[derive(Clone, Debug, Default)]
pub struct Access {
    /// Logic headers, by reference.
    pub headers: Vec<String>,
    /// Test points for a fixture (loops among them).
    pub points: usize,
    /// Holes a fixture's guide pins could go in.
    pub guides: usize,
    /// Advice: corners without a ground point, loops of the wrong colour, headers and loops fitted.
    pub notes: Vec<String>,
}

impl Access {
    /// Can the made board be measured without wires soldered on?
    pub fn way_in(&self) -> bool {
        !self.headers.is_empty() || self.points > 0
    }

    /// One line of what there is.
    pub fn summary(&self) -> String {
        let mut v = Vec::new();
        if !self.headers.is_empty() {
            v.push(format!("logic header{} {}", if self.headers.len() == 1 { "" } else { "s" }, self.headers.join(", ")));
        }
        if self.points > 0 {
            v.push(format!("{} test point{}", self.points, if self.points == 1 { "" } else { "s" }));
        }
        if v.is_empty() {
            "no logic header and no test points: the made board can be measured only with wires soldered on (the logic-header skill, or pcbcraft jig)".into()
        } else {
            v.join(", ")
        }
    }

    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("way_in", self.way_in().into()),
            ("headers", Json::Arr(self.headers.iter().map(|h| h.as_str().into()).collect())),
            ("test_points", self.points.into()),
            ("guide_holes", self.guides.into()),
            ("notes", Json::Arr(self.notes.iter().map(|n| n.as_str().into()).collect())),
        ])
    }
}

/// A board up to this size each way is small: one ground point anywhere is enough.
const SMALL: f64 = 30.0;

/// Look at a board's ways in, with the colours of the workspace.
pub fn review(board: &Board, s: &Settings) -> Access {
    review_excusing(board, s, &[])
}

/// The areas whose corners need no ground point: those of `decision` notes about an area that
/// mention a probe (the far end of a long sensor stick, which goes into the ground).
pub fn excused(board_file: &std::path::Path) -> Vec<[f64; 4]> {
    let Ok(n) = crate::notes::Notes::read(board_file) else { return Vec::new() };
    n.notes
        .iter()
        .filter(|x| x.kind == "decision" && x.text.to_lowercase().contains("probe"))
        .flat_map(|x| x.about.iter().filter_map(|a| if let crate::notes::Anchor::Area(r) = a { Some(*r) } else { None }))
        .collect()
}

/// As `review`, with corners in `excused` areas left alone.
pub fn review_excusing(board: &Board, s: &Settings, excused: &[[f64; 4]]) -> Access {
    let mut a = Access::default();
    // Rails of the same voltage side by side, told apart by colour.
    let mut rails: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for n in board.nets.iter().skip(1) {
        let r = s.role(n);
        if s.is_rail(&r) {
            *rails.entry(r).or_default() += 1;
        }
    }
    for q in &board.parts {
        if is_logic_header(q) {
            a.headers.push(q.refdes.clone());
            if crate::fab::fitted(q) {
                a.notes.push(format!("{} (logic header) is fitted at assembly: leave it unfitted (dnp) and fit it in a variant for the boards that are measured (pcbcraft variant BOARD Measured --add, then --set {} --fit), or solder it on by hand", q.refdes, q.refdes));
            }
        } else if crate::jig::is_point(q) {
            a.points += 1;
            if s.is_loop(q) {
                let net = board.net_name(q.pads[0].net).to_string();
                let parallel = rails.get(&s.role(&net)).is_some_and(|n| *n > 1);
                let may = s.colours_for_on(&net, parallel);
                if let Some(c) = s.colour_of(q) {
                    if !may.is_empty() && !may.iter().any(|m| m.colour == c.colour) {
                        let names: Vec<&str> = may.iter().map(|m| m.colour.as_str()).collect();
                        a.notes.push(format!("{} on {net} is {} {} loop: {} is for {} (the colours are in probe of the workspace's settings.json)", q.refdes, if c.colour.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" }, c.colour, names.join(" or "), may[0].nets));
                    }
                }
                if crate::fab::fitted(q) {
                    a.notes.push(format!("{} is a loop fitted at assembly: loops are soldered on by hand to the boards that are measured (dnp)", q.refdes));
                }
            }
        } else if q.pads.len() == 1 && q.pads[0].kind != PadKind::Smd && q.pads[0].net == NO_NET && q.pads[0].drill >= 1.0 && q.pads[0].drill <= 3.5 {
            a.guides += 1;
        }
    }
    if a.points > 0 && a.headers.is_empty() && a.guides == 0 {
        a.notes.push("test points but no holes for a fixture's guide pins: pcbcraft jig adds them".into());
    }
    a.notes.extend(corners(board, excused));
    a
}

/// Places a ground clip can go: pads on ground of test points, loops, logic headers and plated
/// holes (a mounting hole on ground).
fn ground_points(board: &Board) -> Vec<crate::geom::Pt> {
    board
        .abs_pads()
        .into_iter()
        .filter(|p| p.net != NO_NET && crate::names::ground(board.net_name(p.net)))
        .filter(|p| {
            let q = &board.parts[p.part];
            crate::jig::is_point(q) || is_logic_header(q) || (q.pads.len() == 1 && p.kind != PadKind::Smd && p.drill >= 1.0)
        })
        .map(|p| p.shape.c)
        .collect()
}

/// Corners of the board without a ground point near them: within a third of the board's width
/// and height from the corner. A small board needs one anywhere.
fn corners(board: &Board, excused: &[[f64; 4]]) -> Vec<String> {
    if board.edges.is_empty() {
        return Vec::new();
    }
    let (mut lo, mut hi) = (crate::geom::Pt::new(f64::MAX, f64::MAX), crate::geom::Pt::new(f64::MIN, f64::MIN));
    for (a, b) in &board.edges {
        for p in [a, b] {
            lo = crate::geom::Pt::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = crate::geom::Pt::new(hi.x.max(p.x), hi.y.max(p.y));
        }
    }
    let (w, h) = (hi.x - lo.x, hi.y - lo.y);
    let g = ground_points(board);
    if w <= SMALL && h <= SMALL {
        return if g.is_empty() { vec!["no ground point for a probe's clip: a test point, a loop or a plated hole on ground".into()] } else { Vec::new() };
    }
    let mut out = Vec::new();
    for (name, cx, cy) in [("top left", lo.x, lo.y), ("top right", hi.x, lo.y), ("bottom left", lo.x, hi.y), ("bottom right", hi.x, hi.y)] {
        let let_be = excused.iter().any(|r| cx >= r[0] - 0.5 && cx <= r[2] + 0.5 && cy >= r[1] - 0.5 && cy <= r[3] + 0.5);
        if !let_be && !g.iter().any(|p| (p.x - cx).abs() <= w / 3.0 && (p.y - cy).abs() <= h / 3.0) {
            out.push(format!("no ground point near the {name} corner (within a third of the board from it) for a probe's clip; where none is wanted, a decision note about that area says so: pcbcraft notes BOARD --add \"no probe ground here: …\" --kind decision --about X1,Y1,X2,Y2"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_net_is_given_the_colour_of_what_it_is() {
        let s = Settings::default();
        assert_eq!(s.role("/GND"), "ground");
        assert_eq!(s.role("+3V3"), "3V3");
        assert_eq!(s.role("/3.3V"), "3V3");
        assert_eq!(s.role("+5V"), "5V");
        assert_eq!(s.role("VBUS"), "input");
        assert_eq!(s.role("+VIN"), "input");
        assert_eq!(s.role("/VIN_3V3"), "input");
        assert_ne!(s.role("VIN_SENSE"), "input");
        assert_eq!(s.role("+1V8"), "supply");
        assert_eq!(s.role("/I2C_SCL"), "signal");
        let names = |n: &str| s.colours_for(n).iter().map(|c| c.colour.clone()).collect::<Vec<_>>();
        assert_eq!(names("+3V3"), ["yellow"]);
        assert_eq!(names("/SDA"), ["green", "blue"]);
        let own = Settings::from_json(Json::parse(r#"{"colours":[{"colour":"black","nets":"ground","part":"5001"},{"colour":"Red","nets":"3V3","part":"5000"}],"input":["VIN"]}"#).ok().as_ref());
        assert_eq!(own.role("VBUS"), "supply");
        assert_eq!(own.colours_for("+3V3")[0].colour, "red");
    }
}
