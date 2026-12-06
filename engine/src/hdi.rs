// SPDX-License-Identifier: Apache-2.0
//! Blind and buried vias as a maker builds them (HDI): which holes can be drilled between which
//! layers, of what size, and what it takes to make the board.
//!
//! A board with blind vias is pressed in steps. The layers in the middle (the package) are
//! pressed first and may be drilled through (buried vias). Then a layer of prepreg and copper is
//! pressed on each side, and the laser burns holes through that prepreg only, from the new outer
//! layer to the one under it (laser vias, microvias). Each such step is one order: a board of
//! the second order has two laser layers on each side (2+N+2). A hole over two layers is two laser
//! holes stacked, filled with copper. Last comes the drill through the whole board.
//!
//! So the holes that can be made are few, and depend on the build-up: a laser hole is no deeper
//! than it is wide, through a prepreg the laser can burn; a buried hole goes through the package
//! (or one core of it, before the package is pressed). The router uses only these, alone or
//! stacked; `check` tells what else a board has.

use crate::json::Json;
use crate::maker::{Maker, Stackup};

/// What a maker makes, from its profile's `hdi`.
#[derive(Clone, Debug)]
pub struct Limits {
    pub layers: (usize, usize),
    pub max_order: usize,
    pub stacked: bool,
    pub laser_drills: Vec<f64>,
    pub laser_default: f64,
    pub laser_ring: f64,
    pub dielectric: (f64, f64),
    pub aspect: f64,
    pub laser_edge: f64,
    pub laser_space_same: f64,
    pub laser_space: f64,
    pub buried_drill: (f64, f64),
    pub buried_ring: f64,
    pub core_min: f64,
    pub buried_aspect: f64,
}

impl Limits {
    pub fn of(maker: &Maker) -> Option<Limits> {
        let h = maker.data().get("hdi")?;
        let f = |o: &Json, k: &str| o.get(k).and_then(|v| v.as_f64());
        let pair = |o: &Json, k: &str| -> Option<(f64, f64)> {
            let a = o.get(k)?.as_arr();
            Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))
        };
        let l = h.get("laser")?;
        let b = h.get("buried")?;
        let (lo, hi) = pair(h, "layers")?;
        Some(Limits {
            layers: (lo as usize, hi as usize),
            max_order: f(h, "max_order")? as usize,
            stacked: h.get("stacked").and_then(|v| v.as_bool()).unwrap_or(false),
            laser_drills: l.get("drills")?.as_arr().iter().filter_map(|d| d.as_f64()).collect(),
            laser_default: f(l, "default")?,
            laser_ring: f(l, "ring")?,
            dielectric: pair(l, "dielectric")?,
            aspect: f(l, "aspect")?,
            laser_edge: f(l, "edge")?,
            laser_space_same: f(l, "space_same_net")?,
            laser_space: f(l, "space")?,
            buried_drill: pair(b, "drill")?,
            buried_ring: f(b, "ring")?,
            core_min: f(b, "core_min")?,
            buried_aspect: f(b, "aspect")?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Burned through one prepreg, from an outer layer of its step to the next one in.
    Laser,
    /// Drilled through a pressed package (or a core), inside the board.
    Buried,
    /// Drilled through the finished board.
    Through,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Laser => "laser",
            Kind::Buried => "buried",
            Kind::Through => "through",
        }
    }
}

/// One kind of hole the board may have.
#[derive(Clone, Debug)]
pub struct Drill {
    /// First and last copper layer it joins.
    pub span: (usize, usize),
    pub kind: Kind,
    /// Hole and pad, mm. A through or buried hole keeps the board's own via size (0.0 here).
    pub drill: f64,
    pub dia: f64,
}

/// The holes a board may have, and how it is made.
#[derive(Clone, Debug)]
pub struct Structure {
    /// As given and as the report says it: `1+N+1`, `2+N+2 cores`, `L1-L2,L2-L5`, `any`.
    pub name: String,
    pub nl: usize,
    /// Laser steps on each side.
    pub order: usize,
    pub drills: Vec<Drill>,
    /// Holes may be stacked on one another (filled). Else a path from one hole to the next goes
    /// aside on the layer between them (staggered).
    pub stacked: bool,
    /// Any span at all, as one hole: what the router did before it knew of makers.
    pub free: bool,
    /// The least distance from a laser hole to the board edge, mm.
    pub laser_edge: f64,
    /// How many times the board is pressed.
    pub pressings: usize,
    /// What the maker drills or burns, in order.
    pub steps: Vec<String>,
    /// For each pair of layers (a × nl + b, a < b): the layers a via joining them takes up.
    cover: Vec<Option<(usize, usize)>>,
}

/// The dielectric between copper layer `k` and `k + 1`: (thickness, all of it prepreg).
fn between(stack: &Stackup, k: usize) -> Option<(f64, bool)> {
    let mut copper = 0;
    let mut t = 0.0;
    let mut prepreg = true;
    let mut on = false;
    for l in &stack.layers {
        if l.kind == "copper" {
            if on {
                return Some((t, prepreg));
            }
            if copper == k {
                on = true;
            }
            copper += 1;
        } else if on {
            t += l.thickness;
            prepreg &= l.kind == "prepreg";
        }
    }
    None
}

fn layer_name(l: usize, nl: usize) -> String {
    if l == 0 {
        "F.Cu".into()
    } else if l + 1 == nl {
        "B.Cu".into()
    } else {
        format!("In{l}.Cu")
    }
}

/// `L1-L2`, `F.Cu-In1.Cu`, `1-2`: a span, layers counted from 1 as the maker counts them.
fn parse_span(t: &str, nl: usize) -> Option<(usize, usize)> {
    let one = |s: &str| -> Option<usize> {
        let s = s.trim();
        match s {
            "F.Cu" | "F" | "top" => Some(0),
            "B.Cu" | "B" | "bottom" => Some(nl - 1),
            _ => {
                if let Some(n) = s.strip_prefix("In").and_then(|r| r.strip_suffix(".Cu")) {
                    return n.parse().ok().filter(|&n: &usize| n >= 1 && n + 1 < nl);
                }
                let n: usize = s.trim_start_matches(['L', 'l']).parse().ok()?;
                (n >= 1 && n <= nl).then(|| n - 1)
            }
        }
    };
    let (a, b) = t.split_once('-')?;
    let (a, b) = (one(a)?, one(b)?);
    (a != b).then(|| (a.min(b), a.max(b)))
}

impl Structure {
    /// Every span, as one hole: no maker would make most of them.
    pub fn free(nl: usize) -> Structure {
        let mut s = Structure { name: "any".into(), nl, order: 0, drills: Vec::new(), stacked: false, free: true, laser_edge: 0.0, pressings: 1, steps: vec!["any hole between any two layers (no maker builds this as it is)".into()], cover: Vec::new() };
        s.cover = (0..nl * nl).map(|i| (i / nl < i % nl).then_some((i / nl, i % nl))).collect();
        s
    }

    /// The structure `spec` names, for a board of `nl` layers on build-up `stack`, as `lim` allows.
    ///
    /// `spec`: words separated by commas or spaces.
    /// - `1+N+1`, `2+N+2`, `3+N+3` (or `1`, `2`, `3`): laser steps on each side, and buried holes
    ///   through the package;
    /// - `no-buried`: none through the package; `cores`: buried holes through each core of the
    ///   package too, drilled before it is pressed; `steps`: a buried hole after each pressing,
    ///   through what is pressed by then;
    /// - `staggered`: no hole stacked on another;
    /// - `L1-L2`, `In1.Cu-In4.Cu`: holes named one by one, instead of an order;
    /// - `any`: any hole between any two layers (as one hole), which no maker builds.
    ///
    /// Empty: `1+N+1`.
    pub fn parse(spec: &str, nl: usize, stack: Option<&Stackup>, lim: &Limits) -> Result<Structure, String> {
        let words: Vec<&str> = spec.split([',', ' ']).map(str::trim).filter(|w| !w.is_empty()).collect();
        if words.contains(&"any") {
            return Ok(Structure::free(nl));
        }
        if nl < lim.layers.0 || nl > lim.layers.1 {
            return Err(format!("blind and buried vias are made on {} to {} layers; the board has {nl}", lim.layers.0, lim.layers.1));
        }
        let mut order = None;
        let mut buried = true;
        let mut laser_ok = true;
        let (mut cores, mut steps_drill, mut stacked) = (false, false, lim.stacked);
        let mut named: Vec<(usize, usize)> = Vec::new();
        for w in &words {
            let ord = w.split('+').next().and_then(|n| n.parse::<usize>().ok()).filter(|_| w.chars().all(|c| c.is_ascii_digit() || c == '+' || c == 'N' || c == 'n'));
            match *w {
                "no-buried" => buried = false,
                "no-laser" => laser_ok = false,
                "cores" => cores = true,
                "steps" => steps_drill = true,
                "staggered" => stacked = false,
                "stacked" => {
                    if !lim.stacked {
                        return Err("the maker does not stack holes on one another".into());
                    }
                    stacked = true
                }
                _ if ord.is_some() => order = ord,
                _ => named.push(parse_span(w, nl).ok_or_else(|| format!("'{w}' is not a structure (1+N+1, 2+N+2, 3+N+3), a word (no-buried, no-laser, cores, steps, staggered, any) nor two layers (L1-L2)"))?),
            }
        }
        if !named.is_empty() && order.is_some() {
            return Err("either an order (1+N+1 …) or holes named one by one (L1-L2 …), not both".into());
        }
        if !laser_ok && order.is_some_and(|o| o > 1) {
            return Err("no-laser: buried holes only, through the middle and its cores; 2+N+2 and 3+N+3 are laser steps".into());
        }
        if !laser_ok && !buried && !cores {
            return Err("no-laser and no-buried leave no hole but through the board".into());
        }
        let order = match order {
            Some(o) => o,
            None if named.is_empty() => 1,
            // Named holes: the order is how deep the laser holes go on either side.
            None => named.iter().filter(|&&(a, b)| b == a + 1 && (a < nl / 2 || b >= nl - nl / 2)).map(|&(a, b)| if a < nl / 2 { b } else { nl - 1 - a }).max().unwrap_or(0),
        };
        if order > lim.max_order {
            return Err(format!("the maker builds up to the order {} ({}+N+{}): {order} is more", lim.max_order, lim.max_order, lim.max_order));
        }
        if nl < 2 * order + 2 {
            return Err(format!("{order}+N+{order} needs at least {} layers: {order} laser steps on each side and a package of two", 2 * order + 2));
        }
        let pkg = (order, nl - 1 - order);
        let mut s = Structure { name: words.join(" "), nl, order, drills: Vec::new(), stacked, free: false, laser_edge: lim.laser_edge, pressings: 0, steps: Vec::new(), cover: Vec::new() };
        if s.name.is_empty() {
            s.name = "1+N+1".into();
        }

        // The laser holes: through each prepreg of the steps, the size from its depth.
        let laser = |k: usize| -> Result<Drill, String> {
            let (lo, hi) = (k, k + 1);
            let drill = match stack.and_then(|st| between(st, k)) {
                Some((t, prepreg)) => {
                    if !prepreg {
                        return Err(format!("{}-{}: the laser burns through prepreg only, and the build-up has a core there: a build-up for {order}+N+{order} has prepreg between the outer {order} layers on each side (pcbcraft layers BOARD --hdi {order}+N+{order} writes one)", layer_name(lo, nl), layer_name(hi, nl)));
                    }
                    if t < lim.dielectric.0 - 1e-9 || t > lim.dielectric.1 + 1e-9 {
                        return Err(format!("{}-{}: the prepreg is {t:.3} mm; the laser goes through {} to {} mm", layer_name(lo, nl), layer_name(hi, nl), lim.dielectric.0, lim.dielectric.1));
                    }
                    // No deeper than it is wide: the default hole if it does, else the smallest that does.
                    let need = t / lim.aspect;
                    let d = if lim.laser_default + 1e-9 >= need { Some(lim.laser_default) } else { lim.laser_drills.iter().copied().filter(|&d| d + 1e-9 >= need).reduce(f64::min) };
                    d.ok_or_else(|| format!("{}-{}: the prepreg is {t:.3} mm, deeper than the widest laser hole ({} mm) is wide", layer_name(lo, nl), layer_name(hi, nl), lim.laser_drills.iter().copied().fold(0.0, f64::max)))?
                }
                None => lim.laser_default,
            };
            Ok(Drill { span: (lo, hi), kind: Kind::Laser, drill, dia: drill + 2.0 * lim.laser_ring })
        };
        let mut lasers: Vec<Drill> = Vec::new();
        if named.is_empty() && laser_ok {
            for k in 0..order {
                lasers.push(laser(k)?);
                lasers.push(laser(nl - 2 - k)?);
            }
        }
        let mut buried_drills: Vec<(Drill, &'static str)> = Vec::new();
        let core_of = |a: usize, b: usize| -> Result<(), String> {
            if let Some((t, prepreg)) = stack.and_then(|st| if b == a + 1 { between(st, a) } else { None }) {
                if prepreg || t < lim.core_min - 1e-9 {
                    return Err(format!("{}-{}: a buried hole through one core needs a core of {} mm or more; the build-up has {}", layer_name(a, nl), layer_name(b, nl), lim.core_min, if prepreg { "prepreg there".to_string() } else { format!("{t:.2} mm") }));
                }
            }
            Ok(())
        };
        let mech = |span: (usize, usize)| Drill { span, kind: Kind::Buried, drill: 0.0, dia: 0.0 };
        if named.is_empty() {
            if cores {
                for k in pkg.0..pkg.1 {
                    if stack.and_then(|st| between(st, k)).is_some_and(|(t, prepreg)| !prepreg && t + 1e-9 >= lim.core_min) || (stack.is_none() && (k - pkg.0) % 2 == 0) {
                        buried_drills.push((mech((k, k + 1)), "core"));
                    }
                }
                if buried_drills.is_empty() {
                    return Err(format!("no core of {} mm or more in the package {}-{} to drill", lim.core_min, layer_name(pkg.0, nl), layer_name(pkg.1, nl)));
                }
            }
            if buried && !buried_drills.iter().any(|d| d.0.span == pkg) {
                if pkg.1 == pkg.0 + 1 {
                    core_of(pkg.0, pkg.1)?;
                }
                buried_drills.push((mech(pkg), "package"));
            }
            if steps_drill {
                for st in 1..order {
                    buried_drills.push((mech((order - st, nl - 1 - order + st)), "step"));
                }
            }
        } else {
            // Holes named one by one: each must be one the maker makes.
            for &(a, b) in &named {
                if a == 0 && b + 1 == nl {
                    continue;
                }
                let outer = a < order || b > nl - 1 - order || a == 0 || b + 1 == nl;
                if b == a + 1 && (a < order || b > nl - 1 - order) {
                    if !laser_ok {
                        return Err(format!("{}-{} is a laser hole, and no-laser was asked", layer_name(a, nl), layer_name(b, nl)));
                    }
                    lasers.push(laser(a)?);
                } else if outer {
                    return Err(format!("{}-{}: from an outer step deeper than the next layer is no hole a maker drills: two laser holes stacked, or a buried one", layer_name(a, nl), layer_name(b, nl)));
                } else {
                    if b == a + 1 {
                        core_of(a, b)?;
                    }
                    buried_drills.push((mech((a, b)), if (a, b) == pkg { "package" } else { "named" }));
                }
            }
        }
        lasers.sort_by_key(|d| d.span);
        lasers.dedup_by_key(|d| d.span);
        buried_drills.sort_by_key(|d| d.0.span);
        buried_drills.dedup_by_key(|d| d.0.span);

        // How it is made, step by step. A package with a hole through it is pressed and drilled
        // first; else it is pressed with the first step, or with the whole board.
        let has_cores = buried_drills.iter().any(|d| d.1 == "core");
        let pkg_layers = pkg.1 - pkg.0 + 1;
        let pkg_drilled = buried_drills.iter().any(|d| d.0.span == pkg);
        if has_cores {
            let list: Vec<String> = buried_drills.iter().filter(|d| d.1 == "core").map(|d| format!("{}-{}", layer_name(d.0.span.0, nl), layer_name(d.0.span.1, nl))).collect();
            s.steps.push(format!("drill the cores {} (buried) before pressing", list.join(", ")));
        }
        if pkg_drilled && pkg_layers > 2 {
            s.pressings += 1;
            s.steps.push(format!("press the package {}-{}", layer_name(pkg.0, nl), layer_name(pkg.1, nl)));
        }
        if pkg_drilled {
            s.steps.push(format!("drill the package {}-{} (buried), fill with resin and cap", layer_name(pkg.0, nl), layer_name(pkg.1, nl)));
        }
        for st in 1..=order {
            let (a, b) = (order - st, nl - 1 - order + st);
            s.pressings += 1;
            s.steps.push(if st == 1 && !pkg_drilled && pkg_layers > 2 { format!("press the board up to {} and {}", layer_name(a, nl), layer_name(b, nl)) } else { format!("press {} and {} on", layer_name(a, nl), layer_name(b, nl)) });
            let burned: Vec<String> = lasers.iter().filter(|d| d.span == (a, a + 1) || d.span == (b - 1, b)).map(|d| format!("{}-{} ({} mm)", layer_name(d.span.0, nl), layer_name(d.span.1, nl), d.drill)).collect();
            if !burned.is_empty() {
                s.steps.push(format!("laser {}, fill with copper", burned.join(", ")));
            }
            if st < order && buried_drills.iter().any(|d| d.0.span == (a, b)) {
                s.steps.push(format!("drill {}-{} (buried)", layer_name(a, nl), layer_name(b, nl)));
            }
        }
        s.pressings = s.pressings.max(1);
        if !laser_ok {
            s.order = 0;
        }
        s.steps.push("drill through the board".into());
        s.drills = lasers;
        s.drills.extend(buried_drills.into_iter().map(|d| d.0));
        s.drills.push(Drill { span: (0, nl - 1), kind: Kind::Through, drill: 0.0, dia: 0.0 });
        s.cover = (0..nl * nl).map(|i| (i / nl < i % nl).then(|| s.best_cover(i / nl, i % nl)).flatten()).collect();
        Ok(s)
    }

    /// The structure the board's own vias show, for the check: the order is how deep its laser
    /// holes (one layer deep, from an outer step) go.
    pub fn order_of(spans: &[(usize, usize)], nl: usize) -> usize {
        let mut order = 0;
        let most = nl.saturating_sub(2) / 2;
        for &(a, b) in spans {
            if b == a + 1 {
                if a < nl / 2 && (0..=a).all(|k| spans.iter().any(|&s| s == (k, k + 1))) {
                    order = order.max(b);
                }
                if b >= nl - nl / 2 && (b..nl - 1).all(|k| spans.iter().any(|&s| s == (k, k + 1))) {
                    order = order.max(nl - 1 - a);
                }
            }
        }
        order.min(most)
    }

    /// The drills that make exactly the layers `lo..=hi`, one stacked on the next: fewest first.
    pub fn decompose(&self, lo: usize, hi: usize) -> Option<Vec<usize>> {
        if self.free {
            return None;
        }
        // Shortest chain from lo to hi, each drill starting where the last ended.
        let mut best: Vec<Option<Vec<usize>>> = vec![None; self.nl];
        best[lo] = Some(Vec::new());
        for at in lo..hi {
            let Some(chain) = best[at].clone() else { continue };
            if !chain.is_empty() && !self.stacked {
                continue;
            }
            for (i, d) in self.drills.iter().enumerate() {
                if d.span.0 == at && d.span.1 <= hi {
                    let mut c = chain.clone();
                    c.push(i);
                    if best[d.span.1].as_ref().is_none_or(|b| b.len() > c.len()) {
                        best[d.span.1] = Some(c);
                    }
                }
            }
        }
        best[hi].clone()
    }

    fn best_cover(&self, a: usize, b: usize) -> Option<(usize, usize)> {
        // The fewest layers taken up, then the fewest holes.
        let mut cands: Vec<(usize, usize, usize)> = Vec::new();
        for lo in 0..=a {
            for hi in b..self.nl {
                if let Some(c) = self.decompose(lo, hi) {
                    cands.push((hi - lo, c.len(), lo * self.nl + hi));
                }
            }
        }
        cands.into_iter().min().map(|(_, _, k)| (k / self.nl, k % self.nl))
    }

    /// The layers a via from layer `a` to `b` takes up: None if no hole or stack of holes joins them.
    pub fn cover(&self, a: usize, b: usize) -> Option<(usize, usize)> {
        if a == b {
            return Some((a, a));
        }
        self.cover[a.min(b) * self.nl + a.max(b)]
    }

    /// The holes the via over `lo..=hi` is made of, with their size: the board's own for a
    /// drilled one. Free: the one hole.
    pub fn holes(&self, (lo, hi): (usize, usize), via: (f64, f64)) -> Vec<((usize, usize), f64, f64, Kind)> {
        if self.free {
            return vec![((lo, hi), via.0, via.1, if lo == 0 && hi + 1 == self.nl { Kind::Through } else { Kind::Buried })];
        }
        match self.decompose(lo, hi) {
            Some(c) => c
                .into_iter()
                .map(|i| {
                    let d = &self.drills[i];
                    if d.kind == Kind::Laser {
                        (d.span, d.dia, d.drill, d.kind)
                    } else {
                        (d.span, via.0, via.1, d.kind)
                    }
                })
                .collect(),
            None => vec![((lo, hi), via.0, via.1, Kind::Buried)],
        }
    }

    /// The drill a hole over this span is, if the structure has one.
    pub fn drill(&self, span: (usize, usize)) -> Option<&Drill> {
        self.drills.iter().find(|d| d.span == span)
    }

    /// One line: `1+N+1: laser F.Cu-In1.Cu, In4.Cu-B.Cu (0.1 mm), buried In1.Cu-In4.Cu, stacked; 2 pressings`.
    pub fn describe(&self) -> String {
        if self.free {
            return "any: every hole between any two layers, as one hole (no maker builds most of them)".into();
        }
        let list = |k: Kind| -> Vec<String> { self.drills.iter().filter(|d| d.kind == k).map(|d| format!("{}-{}", layer_name(d.span.0, self.nl), layer_name(d.span.1, self.nl))).collect() };
        let mut parts = Vec::new();
        let l = list(Kind::Laser);
        if !l.is_empty() {
            let sizes: Vec<String> = {
                let mut v: Vec<f64> = self.drills.iter().filter(|d| d.kind == Kind::Laser).map(|d| d.drill).collect();
                v.sort_by(f64::total_cmp);
                v.dedup();
                v.iter().map(|d| format!("{d}")).collect()
            };
            parts.push(format!("laser {} ({} mm hole)", l.join(", "), sizes.join("/")));
        }
        let b = list(Kind::Buried);
        if !b.is_empty() {
            parts.push(format!("buried {}", b.join(", ")));
        }
        // Stacking matters where two holes can meet end to end.
        let inner: Vec<&Drill> = self.drills.iter().filter(|d| d.kind != Kind::Through).collect();
        if inner.iter().any(|a| inner.iter().any(|b| a.span.1 == b.span.0)) {
            parts.push(if self.stacked { "stacked".into() } else { "staggered".into() });
        }
        format!("{}: {}; {} pressing(s)", self.name, parts.join(", "), self.pressings.max(1))
    }
}

/// The maker's build-ups for `nl` layers on which the structure `spec` can be made, the usual
/// first, each with the structure as made on it.
pub fn stackups_for(maker: &Maker, nl: usize, spec: &str) -> Vec<(Stackup, Structure)> {
    let Some(lim) = Limits::of(maker) else { return Vec::new() };
    maker.stackups(nl).into_iter().filter_map(|st| Structure::parse(spec, nl, Some(st), &lim).ok().map(|s| (st.clone(), s))).collect()
}

/// A build-up for the structure `spec` on `nl` layers, `thickness` mm finished (default 1.6): one
/// of the maker's own if one takes it, else one made for it, to agree with the maker - its
/// package for the middle layers, and a laser prepreg (the thinnest the catalogue uses that the
/// laser goes through, with its dielectric constant) for each step, the package's dielectrics
/// scaled so that the board keeps its thickness. Returns the build-up, the structure on it, and
/// whether it is the maker's own.
pub fn build_up(maker: &Maker, nl: usize, spec: &str, thickness: Option<f64>) -> Result<(Stackup, Structure, bool), String> {
    let lim = Limits::of(maker).ok_or_else(|| format!("{} has no blind or buried vias in its profile", maker.name))?;
    let t = thickness.unwrap_or(1.6);
    if let Some((st, s)) = stackups_for(maker, nl, spec).into_iter().find(|(st, _)| (st.nominal - t).abs() < 1e-6) {
        return Ok((st, s, true));
    }
    let order = Structure::parse(spec, nl, None, &lim)?.order;
    if order == 0 {
        return Err("holes named one by one with no laser step: the maker's build-ups take them as they are".into());
    }
    // The laser prepreg: the commonest ply in the catalogue that the default hole goes through.
    let mut plies: Vec<(String, f64, f64, usize)> = Vec::new();
    for st in maker.catalogue() {
        for l in st.layers.iter().filter(|l| l.kind == "prepreg") {
            if l.thickness >= lim.dielectric.0 && l.thickness * lim.aspect <= lim.laser_default + 1e-9 {
                match plies.iter_mut().find(|p| p.0 == l.material && (p.1 - l.thickness).abs() < 1e-4) {
                    Some(p) => p.3 += 1,
                    None => plies.push((l.material.clone(), l.thickness, l.epsilon_r, 1)),
                }
            }
        }
    }
    let ply = plies.into_iter().max_by_key(|p| p.3).ok_or("the catalogue has no prepreg the laser goes through")?;
    let pkg_n = nl - 2 * order;
    let base = maker.stackup(pkg_n).or_else(|| maker.stackups(pkg_n).first().map(|s| (*s).clone())).ok_or_else(|| format!("{} has no {pkg_n}-layer build-up for the package", maker.name))?;
    let (outer_cu, inner_cu) = (0.035, 0.0152);
    // Copper: every layer inner but the two outer ones.
    let copper = 2.0 * outer_cu + (nl - 2) as f64 * inner_cu;
    let steps = 2.0 * order as f64 * ply.1;
    let diel: f64 = base.layers.iter().filter(|l| l.kind != "copper").map(|l| l.thickness).sum();
    let scale = (t - copper - steps) / diel;
    if scale <= 0.2 {
        return Err(format!("{t} mm is too thin for {order}+N+{order} on {nl} layers"));
    }
    let mut layers = Vec::new();
    let cu = |th: f64| crate::maker::StackLayer { kind: "copper".into(), thickness: th, material: String::new(), epsilon_r: 0.0 };
    let pp = || crate::maker::StackLayer { kind: "prepreg".into(), thickness: ply.1, material: ply.0.clone(), epsilon_r: ply.2 };
    layers.push(cu(outer_cu));
    for _ in 0..order {
        layers.push(pp());
        layers.push(cu(inner_cu));
    }
    // The package, its outer copper now inside the board.
    let inner: Vec<_> = base.layers.iter().skip(1).take(base.layers.len() - 2).cloned().collect();
    for l in inner {
        if l.kind == "copper" {
            layers.push(cu(inner_cu));
        } else {
            layers.push(crate::maker::StackLayer { thickness: (l.thickness * scale * 1e4).round() / 1e4, ..l });
        }
    }
    for k in 0..order {
        layers.push(cu(inner_cu));
        layers.push(pp());
        if k + 1 == order {
            layers.push(cu(outer_cu));
        }
    }
    // The package's own outer copper was pushed once on each side above: drop the doubles.
    let mut out: Vec<crate::maker::StackLayer> = Vec::new();
    for l in layers {
        if l.kind == "copper" && out.last().is_some_and(|p: &crate::maker::StackLayer| p.kind == "copper") {
            continue;
        }
        out.push(l);
    }
    let st = Stackup {
        name: format!("HDI {order}+N+{order}, {} {} in the middle, {} steps (to agree with {})", pkg_n, base.name, ply.0, maker.name),
        nominal: t,
        outer_oz: 1.0,
        inner_oz: 0.5,
        default: false,
        layers: out,
    };
    if st.copper_layers() != nl {
        return Err(format!("made a build-up of {} copper layers for {nl}", st.copper_layers()));
    }
    let s = Structure::parse(spec, nl, Some(&st), &lim)?;
    Ok((st, s, false))
}

/// What is wrong with a board's blind and buried vias, for the maker: holes no structure of the
/// maker's has, laser holes of the wrong size or too near the edge or one another, and how the
/// board is made.
pub fn check(board: &crate::board::Board, stack: Option<&Stackup>, lim: &Limits) -> Vec<String> {
    let nl = board.layers.len();
    let mut out = Vec::new();
    let blind: Vec<&crate::board::Via> = board.vias.iter().filter(|v| !v.through(nl)).collect();
    if blind.is_empty() {
        return out;
    }
    if nl < lim.layers.0 || nl > lim.layers.1 {
        out.push(format!("blind or buried vias on {nl} layers: the maker makes them on {} to {}", lim.layers.0, lim.layers.1));
        return out;
    }
    let mut spans: Vec<(usize, usize)> = blind.iter().filter_map(|v| v.span).collect();
    spans.sort();
    spans.dedup();
    // The structure the board's holes fit: the lowest order that has them all, with every
    // buried hole the maker drills; else the plain 1+N+1, to name what does not fit.
    let with = |o: usize| Structure::parse(&format!("{o}+N+{o} cores steps"), nl, stack, lim).or_else(|_| Structure::parse(&format!("{o}+N+{o} steps"), nl, stack, lim)).ok();
    let s = (1..=lim.max_order).filter_map(with).find(|s| spans.iter().all(|&sp| s.drill(sp).is_some())).or_else(|| with(1));
    let name = |(a, b): (usize, usize)| format!("{}-{}", layer_name(a, nl), layer_name(b, nl));
    match &s {
        Some(s) => {
            let odd: Vec<String> = spans.iter().filter(|&&sp| s.drill(sp).is_none()).map(|&sp| name(sp)).collect();
            if !odd.is_empty() {
                out.push(format!("blind or buried vias {} are no hole the maker makes: a laser hole goes one layer in from an outer step, a buried one through the package or a core; route with --blind to use only those", odd.join(", ")));
            }
            let used: Vec<&Drill> = s.drills.iter().filter(|d| spans.contains(&d.span)).collect();
            let order = used.iter().filter(|d| d.kind == Kind::Laser).map(|d| if d.span.0 < nl / 2 { d.span.1 } else { nl - 1 - d.span.0 }).max().unwrap_or(0);
            let buried = used.iter().filter(|d| d.kind == Kind::Buried).count();
            let lasers = used.iter().filter(|d| d.kind == Kind::Laser).count();
            if lasers == 0 {
                out.push(format!("buried vias only, no laser: {buried} buried span(s); order the board with buried vias, the maker quotes it after review"));
            } else {
                out.push(format!("HDI: order {order} ({order}+N+{order}), {lasers} laser span(s), {buried} buried span(s): order the board as HDI; the maker quotes it after an engineer's review"));
            }
        }
        None => out.push(format!("blind or buried vias {}: the build-up has no laser step for them (prepreg of {} to {} mm between the outer layers)", spans.iter().map(|&sp| name(sp)).collect::<Vec<_>>().join(", "), lim.dielectric.0, lim.dielectric.1)),
    }
    // Sizes, the edge and the gaps of the laser holes.
    let mut small = 0;
    let mut odd_size = Vec::new();
    for v in &blind {
        let (a, b) = v.span.unwrap_or((0, nl - 1));
        let laser = b == a + 1 && (a == 0 || b + 1 == nl || s.as_ref().is_some_and(|s| s.drill((a, b)).is_some_and(|d| d.kind == Kind::Laser)));
        if laser {
            if !lim.laser_drills.iter().any(|&d| (d - v.drill).abs() < 1e-6) {
                odd_size.push(format!("{:.3}", v.drill));
            }
            if v.dia + 1e-9 < v.drill + 2.0 * lim.laser_ring {
                small += 1;
            }
        } else if v.drill + 1e-9 < lim.buried_drill.0 || v.drill > lim.buried_drill.1 + 1e-9 {
            odd_size.push(format!("{:.3} (buried)", v.drill));
        }
    }
    odd_size.sort();
    odd_size.dedup();
    if !odd_size.is_empty() {
        out.push(format!("blind or buried hole sizes {} mm: laser holes are {} mm, buried ones {} to {} mm", odd_size.join(", "), lim.laser_drills.iter().map(|d| format!("{d}")).collect::<Vec<_>>().join("/"), lim.buried_drill.0, lim.buried_drill.1));
    }
    if small > 0 {
        out.push(format!("{small} laser via(s) with a pad smaller than the hole and {} mm all round", lim.laser_ring));
    }
    let lasers: Vec<&&crate::board::Via> = blind.iter().filter(|v| v.span.is_some_and(|(a, b)| b == a + 1 && (a == 0 || b + 1 == nl))).collect();
    let near_edge = lasers.iter().filter(|v| board.edges.iter().any(|&(a, c)| crate::geom::dist_pt_seg(v.pos, a, c) - v.dia / 2.0 < lim.laser_edge - 1e-9)).count();
    if near_edge > 0 {
        out.push(format!("{near_edge} laser via(s) with the pad nearer the board edge than {} mm", lim.laser_edge));
    }
    let mut close = 0;
    for (i, v) in lasers.iter().enumerate() {
        for w in &lasers[i + 1..] {
            if v.span != w.span {
                continue;
            }
            let gap = v.pos.dist(w.pos) - (v.drill + w.drill) / 2.0;
            let need = if v.net == w.net { lim.laser_space_same } else { lim.laser_space };
            if gap < need - 1e-9 {
                close += 1;
            }
        }
    }
    if close > 0 {
        out.push(format!("{close} pair(s) of laser vias closer than {} mm (same net) or {} mm (other nets), hole to hole", lim.laser_space_same, lim.laser_space));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lim() -> Limits {
        Limits::of(&Maker::load("jlcpcb").unwrap()).unwrap()
    }

    #[test]
    fn one_n_one_on_six_layers_of_the_makers_build_up() {
        let m = Maker::load("jlcpcb").unwrap();
        let st = m.stackup(6).unwrap();
        let s = Structure::parse("", 6, Some(&st), &lim()).unwrap();
        let spans: Vec<(usize, usize)> = s.drills.iter().map(|d| d.span).collect();
        assert_eq!(spans, vec![(0, 1), (4, 5), (1, 4), (0, 5)], "{}", s.describe());
        assert_eq!(s.pressings, 2);
        // A via from the front to In2: a laser hole stacked on the buried one, taking up F.Cu-In4.Cu.
        assert_eq!(s.cover(0, 2), Some((0, 4)));
        assert_eq!(s.cover(0, 1), Some((0, 1)));
        assert_eq!(s.cover(1, 3), Some((1, 4)));
        assert_eq!(s.decompose(0, 4).unwrap().len(), 2);
        // Staggered: no stack, so the front reaches In2 only by a hole through the board.
        let g = Structure::parse("1+N+1 staggered", 6, Some(&st), &lim()).unwrap();
        assert_eq!(g.cover(0, 2), Some((0, 5)));
    }

    #[test]
    fn a_second_order_needs_prepreg_in_the_steps() {
        let m = Maker::load("jlcpcb").unwrap();
        let st = m.stackup(8).unwrap();
        let e = Structure::parse("2+N+2", 8, Some(&st), &lim()).unwrap_err();
        assert!(e.contains("prepreg"), "{e}");
        // Without a build-up to go by, the maker's default sizes.
        let s = Structure::parse("2+N+2 cores", 8, None, &lim()).unwrap();
        assert!(s.drill((1, 2)).is_some_and(|d| d.kind == Kind::Laser && (d.drill - 0.1).abs() < 1e-9 && (d.dia - 0.25).abs() < 1e-9));
        assert!(s.drill((2, 5)).is_some_and(|d| d.kind == Kind::Buried));
        // F.Cu to In3: two laser holes and the core In2-In3 under them, stacked.
        assert_eq!(s.cover(0, 3), Some((0, 3)));
        assert_eq!(s.decompose(0, 3).map(|c| c.len()), Some(3));
        assert!(Structure::parse("4+N+4", 10, None, &lim()).is_err());
        // A build-up made for it: 1080 steps on a four-layer package, 1.6 mm all told.
        let (st, s, own) = build_up(&m, 8, "2+N+2", None).unwrap();
        assert!(!own && st.copper_layers() == 8 && (st.thickness() - 1.6).abs() < 0.01, "{} {:.3}", st.name, st.thickness());
        assert_eq!(s.order, 2);
        assert!(s.drill((1, 2)).is_some_and(|d| d.kind == Kind::Laser));
        // The maker's own where it has one.
        assert!(build_up(&m, 6, "1+N+1", None).unwrap().2);
    }

    #[test]
    fn buried_only_without_a_laser() {
        let m = Maker::load("jlcpcb").unwrap();
        // The maker's usual 4 layers: 7628 outside, which no laser goes through; buried holes do.
        let st = m.stackup(4).unwrap();
        assert!(Structure::parse("1+N+1", 4, Some(&st), &lim()).is_err());
        let s = Structure::parse("no-laser", 4, Some(&st), &lim()).unwrap();
        assert!(s.drills.iter().all(|d| d.kind != Kind::Laser), "{}", s.describe());
        assert_eq!((s.order, s.pressings), (0, 1));
        assert_eq!(s.cover(1, 2), Some((1, 2)));
        assert_eq!(s.cover(0, 1), Some((0, 3)));
        // Six layers: the middle pressed and drilled first (two pressings), or its cores alone (one).
        let st6 = m.stackup(6).unwrap();
        assert_eq!(Structure::parse("no-laser", 6, Some(&st6), &lim()).unwrap().pressings, 2);
        let c = Structure::parse("no-laser cores no-buried", 6, Some(&st6), &lim()).unwrap();
        assert_eq!(c.pressings, 1, "{:?}", c.steps);
        assert!(c.drill((1, 2)).is_some() && c.drill((3, 4)).is_some() && c.drill((1, 4)).is_none());
        // A laser board without buried holes is pressed once and burned after.
        assert_eq!(Structure::parse("1+N+1 no-buried", 6, Some(&st6), &lim()).unwrap().pressings, 1);
        assert!(Structure::parse("2+N+2 no-laser", 8, None, &lim()).is_err());
        assert!(Structure::parse("no-laser no-buried", 6, None, &lim()).is_err());
    }

    #[test]
    fn named_holes_are_checked_against_what_is_made() {
        assert!(Structure::parse("L1-L3", 6, None, &lim()).is_err());
        let s = Structure::parse("L1-L2,L2-L5", 6, None, &lim()).unwrap();
        assert_eq!(s.order, 1);
        assert_eq!(s.cover(0, 3), Some((0, 4)));
        // B.Cu has no laser hole: from it, only through the board.
        assert_eq!(s.cover(4, 5), Some((0, 5)));
    }
}
