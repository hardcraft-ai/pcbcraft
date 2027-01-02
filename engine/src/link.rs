// SPDX-License-Identifier: Apache-2.0
//! `route --link`: the nets named are joined up, on their own copper or laid anew, and nothing else
//! is touched. Here is all of it but the reading of the options and the writing of the file: the
//! nets by their names, the fences, the copper taken up for --anew, a width and gap for this
//! routing only, the net taken back when its new copper brings a fault, and the tidy after.

use crate::board::{Board, Keepout};
use crate::drc;
use crate::geom::Pt;
use crate::rework::LinkReport;
use crate::route::{RouteParams, Router, RouterKind};

/// What is asked of one linking.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    pub nets: Vec<usize>,
    /// Two nets laid side by side, anew.
    pub pair: Option<(usize, usize)>,
    /// Where the new copper may not go.
    pub fence: Vec<Keepout>,
    /// The nets' own copper is taken up first.
    pub anew: bool,
    /// A width and a gap for this routing only.
    pub width: Option<f64>,
    pub gap: Option<f64>,
    /// A via for this routing only: its diameter and drill, mm.
    pub via: Option<(f64, f64)>,
    /// Copper of the nets laid beforehand, to be built on: the lanes of a bundle led along a
    /// corridor (`corridor::lanes`). It goes onto the board once the nets' old copper is up.
    pub lanes: Vec<crate::board::Track>,
    /// And the vias between them, where a bundle changes layer (`corridor::change`).
    pub vias: Vec<crate::board::Via>,
    /// Pads of the parts the bundle passes on its way (fly-by, `corridor::taps`), (part, pad),
    /// that have no stub yet: joined to the lanes after the bundle is laid from end to end.
    pub taps: Vec<(usize, usize)>,
    /// Pads left open on purpose, by net (those away from a corridor, `corridor::prepare`): told
    /// as left, not as links no way was found for, and not counted against the run.
    pub away: Vec<(usize, Vec<String>)>,
}

/// How it went. The board is as it is to be written.
pub struct Done {
    pub report: LinkReport,
    /// Nets taken back: their new copper brought a fault.
    pub backed: Vec<usize>,
    /// Nets joined by the routing and open again after the tidy.
    pub reopened: Vec<usize>,
    /// The check of the board as it is left.
    pub check: drc::Report,
    /// Vias in pads for `lay_kept`, when all else is done.
    pub kept: Vec<(String, crate::board::Via)>,
    /// What `--anew` took up of the nets' copper and did not bring back: the board's no more, so
    /// that a piece laid again just where one lay is this run's when the run is tidied up after
    /// (issue #29, PCB-427).
    pub taken_up: (Vec<crate::board::Track>, Vec<crate::board::Via>),
    /// A pair was asked and no way was found for it: the copper the two nets came with is on
    /// the board again, as it was.
    pub unlaid: bool,
}

impl Done {
    /// Every net asked is whole and the board has no fault of clearance, edge or keep-out.
    pub fn good(&self) -> bool {
        self.backed.is_empty() && self.reopened.is_empty() && self.report.nets.iter().all(|x| x.2 == 0) && self.check.count("clearance") == 0 && self.check.count("edge") == 0 && self.check.count("keepout") == 0
    }
}

/// The nets of --link: by name, by a pad on them (U1.12), or every open one ("open"). Each word
/// may be a comma separated list.
pub fn nets_named(b: &Board, words: &[String]) -> Result<Vec<usize>, String> {
    let mut nets: Vec<usize> = Vec::new();
    for v in words {
        for w in v.split(',').map(|w| w.trim()).filter(|w| !w.is_empty()) {
            let found: Vec<usize> = if w == "open" {
                drc::check(b).unconnected.iter().map(|u| u.0).collect()
            } else if let Some(n) = b.net_id(w).or_else(|| b.net_id(&format!("/{w}"))) {
                vec![n]
            } else if let Some((r, pad)) = w.split_once('.') {
                let part = b.parts.iter().find(|q| q.refdes == r).ok_or_else(|| format!("--link {w}: no part {r}"))?;
                let pd = part.pads.iter().find(|q| q.name == pad).ok_or_else(|| format!("--link {w}: {r} has no pad {pad}"))?;
                if pd.net == crate::board::NO_NET {
                    return Err(format!("--link {w}: the pad is on no net"));
                }
                vec![pd.net]
            } else {
                return Err(format!("--link {w}: no net, pad (REF.PAD) or 'open' by that name"));
            };
            for n in found {
                if !nets.contains(&n) {
                    nets.push(n);
                }
            }
        }
    }
    Ok(nets)
}

/// The two nets of --pair NET,NET.
pub fn pair_named(b: &Board, v: &str) -> Result<(usize, usize), String> {
    let names: Vec<&str> = v.split(',').map(|w| w.trim()).filter(|w| !w.is_empty()).collect();
    let [x, y] = names[..] else { return Err(format!("--pair {v}: two nets, NET,NET")) };
    let id = |w: &str| b.net_id(w).or_else(|| b.net_id(&format!("/{w}"))).ok_or_else(|| format!("--pair: no net '{w}'"));
    Ok((id(x)?, id(y)?))
}

/// The layers named by --on F.Cu,In2.Cu as a mask.
pub fn on_layers(b: &Board, on: &str) -> Result<u32, String> {
    let names: Vec<String> = on.split(',').map(str::to_string).collect();
    Ok(crate::corridor::layer_list(b, &names)?.into_iter().fold(0u32, |m, i| m | 1 << i))
}

/// Where --on names layers that the class of a net keeps it off: the route of such a net is looked
/// for only on the layers both allow, and on none when they share none. Said before the run, one
/// line per class, so that the reason does not come out as a net walled in.
pub fn on_beside_classes(b: &Board, nets: &[usize], on: &str) -> Result<Vec<String>, String> {
    let allowed = on_layers(b, on)?;
    let names = |m: u32| b.layers.iter().enumerate().filter(|(i, _)| m & (1 << i) != 0).map(|(_, l)| l.as_str()).collect::<Vec<_>>().join(" ");
    let mut by_class: Vec<(String, u32, Vec<&str>)> = Vec::new();
    for &n in nets {
        let kept = b.layers_of(n);
        if allowed & !kept == 0 {
            continue;
        }
        let class = b.class_of(n).name;
        match by_class.iter_mut().find(|c| c.0 == class) {
            Some(c) => c.2.push(b.net_name(n)),
            None => by_class.push((class, kept, vec![b.net_name(n)])),
        }
    }
    let mut out = Vec::new();
    for (class, kept, nets) in by_class {
        let both = allowed & kept;
        let shown = if nets.len() > 4 { format!("{} and {} more", nets[..3].join(" "), nets.len() - 3) } else { nets.join(" ") };
        let what = if both == 0 { "none of them, so nothing is laid".to_string() } else { format!("only on {}", names(both)) };
        out.push(format!("layers     --on {}: class {class} keeps {shown} to {}: routed {what}; to let {} on {}, give the class those layers (pcbcraft classes BOARD --apply FILE) or the nets a class of their own", names(allowed), names(kept), if nets.len() == 1 { "it" } else { "them" }, names(allowed & !kept)));
    }
    Ok(out)
}

/// Fences for the new copper: areas to keep out of (--avoid X1,Y1,X2,Y2) and the layers it may
/// use (--on F.Cu,In2.Cu); on one layer only, no vias either.
pub fn fence(b: &Board, avoid: &[String], on: Option<&str>) -> Result<Vec<Keepout>, String> {
    let bb = b.bbox().grow(5.0);
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| vec![Pt::new(x0, y0), Pt::new(x1, y0), Pt::new(x1, y1), Pt::new(x0, y1)];
    let all = b.all_layers();
    let mut fence: Vec<Keepout> = Vec::new();
    for v in avoid {
        let n: Vec<f64> = v.split(',').map(|x| x.trim().parse::<f64>().map_err(|_| format!("--avoid {v}: X1,Y1,X2,Y2 in mm"))).collect::<Result<_, _>>()?;
        let [x0, y0, x1, y1] = n[..] else { return Err(format!("--avoid {v}: X1,Y1,X2,Y2 in mm")) };
        fence.push(Keepout { poly: rect(x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)), layers: all, no_tracks: true, no_vias: true, no_pour: false, no_parts: false });
    }
    if let Some(on) = on {
        let allowed = on_layers(b, on)?;
        let whole = rect(bb.lo.x, bb.lo.y, bb.hi.x, bb.hi.y);
        fence.push(Keepout { poly: whole.clone(), layers: all & !allowed, no_tracks: true, no_vias: false, no_pour: false, no_parts: false });
        if allowed.count_ones() == 1 {
            fence.push(Keepout { poly: whole, layers: all, no_tracks: false, no_vias: true, no_pour: false, no_parts: false });
        }
    }
    Ok(fence)
}

/// Does a track lie in a fence that keeps tracks out of its layer: an end inside, or an edge of
/// the fence nearer than half its width?
fn in_fence(fence: &[Keepout], t: &crate::board::Track) -> bool {
    fence.iter().filter(|k| k.no_tracks && k.layers & (1 << t.layer) != 0).any(|k| {
        let n = k.poly.len();
        crate::geom::point_in_poly(t.a, &k.poly) || crate::geom::point_in_poly(t.b, &k.poly) || (0..n).any(|i| crate::geom::dist_seg_seg(t.a, t.b, k.poly[i], k.poly[(i + 1) % n]) < t.width / 2.0)
    })
}

/// Does a via stand in a fence that keeps vias out of a layer it goes through?
fn via_in_fence(fence: &[Keepout], v: &crate::board::Via, nl: usize) -> bool {
    fence.iter().any(|k| k.no_vias && k.layers & v.layer_mask(nl) != 0 && crate::geom::point_in_poly(v.pos, &k.poly))
}

/// Short jogs a router leaves where it takes up a lane's end off its raster: a piece no longer
/// than the track is wide between two others of the net, at corners on no pad. The longer of the
/// two pieces either side is drawn to the far end of the jog instead, so the jog and the sharp
/// corner it makes are gone; and a stub as short that ends on nothing is taken up. Kept only
/// where that brings nothing too near anything else.
fn drop_jogs(b: &mut Board, nets: &[usize]) {
    let before = drc::check(b);
    let open = before.missing_links();
    let was: Vec<drc::Violation> = before.violations.into_iter().filter(|v| drc::is_fault(v.kind)).collect();
    let saved = b.tracks.clone();
    let pads = b.abs_pads();
    let mut dropped = 0;
    'again: loop {
        for i in 0..b.tracks.len() {
            let t = b.tracks[i].clone();
            let len = t.a.dist(t.b);
            if !nets.contains(&t.net) || len > t.width + 1e-9 || len < 1e-9 {
                continue;
            }
            let at = |p: Pt| -> Vec<(usize, bool)> {
                b.tracks
                    .iter()
                    .enumerate()
                    .filter(|(k, o)| *k != i && o.net == t.net && o.layer == t.layer)
                    .filter_map(|(k, o)| if o.a.dist(p) < 1e-6 { Some((k, true)) } else if o.b.dist(p) < 1e-6 { Some((k, false)) } else { None })
                    .collect()
            };
            let (na, nb) = (at(t.a), at(t.b));
            let on_pad = |p: Pt| pads.iter().any(|ap| ap.net == t.net && ap.layers & (1 << t.layer) != 0 && ap.shape.sdf(p) <= 0.0) || b.vias.iter().any(|v| v.net == t.net && v.pos.dist(p) < 1e-6);
            // A stub that ends on nothing goes first.
            if (na.is_empty() && !nb.is_empty() && !on_pad(t.a)) || (nb.is_empty() && !na.is_empty() && !on_pad(t.b)) {
                b.tracks.remove(i);
                dropped += 1;
                continue 'again;
            }
            if na.len() != 1 || nb.len() != 1 || on_pad(t.a) || on_pad(t.b) {
                continue;
            }
            let length = |k: usize| b.tracks[k].a.dist(b.tracks[k].b);
            // The longer neighbour reaches over the jog to its other end.
            let ((k, k_a), to) = if length(na[0].0) >= length(nb[0].0) { (na[0], t.b) } else { (nb[0], t.a) };
            if k_a {
                b.tracks[k].a = to;
            } else {
                b.tracks[k].b = to;
            }
            b.tracks.remove(i);
            dropped += 1;
            continue 'again;
        }
        break;
    }
    if dropped > 0 {
        // Nothing new too near anything, and no link opened.
        let after = drc::check(b);
        let open_now = after.missing_links();
        if open_now > open || !drc::new_faults(after.violations.into_iter().filter(|v| drc::is_fault(v.kind)).collect(), nets, &[&was]).is_empty() {
            b.tracks = saved;
        }
    }
}

/// Whether what a run laid anew is worth writing: nets laid anew (a pair, a bundle along a
/// corridor, `--anew`) that leave no fewer of themselves open than they came with took their old
/// copper up for nothing, and pieces of a bundle joined to nothing are no start (PCB-465,
/// PCB-472). None when it is worth it (or nothing was laid anew); else the line that says why
/// not, and the board is to be left as it was. `start`: the board as it came.
pub fn not_worth_keeping(start: &Board, done: &Done, ask: &Ask) -> Option<String> {
    if ask.pair.is_none() && !ask.anew && ask.lanes.is_empty() {
        return None;
    }
    let open = |r: &drc::Report| r.unconnected.iter().filter(|u| ask.nets.contains(&u.0)).map(|u| u.1).sum::<usize>();
    // Pads left away from a corridor on purpose are open before and after alike.
    let told: usize = ask.away.iter().map(|x| x.1.len()).sum();
    let (was, now) = (open(&drc::check(start)).saturating_sub(told), open(&done.check).saturating_sub(told));
    // As many open as before, and some: nothing joined, only copper added.
    if !(done.unlaid || now > was || (now == was && now > 0)) {
        return None;
    }
    let what = if ask.pair.is_some() { "pair      " } else { "link      " };
    let names: Vec<&str> = ask.nets.iter().map(|&n| start.net_name(n)).collect();
    let mut list = names.iter().take(6).copied().collect::<Vec<_>>().join(", ");
    if names.len() > 6 {
        list.push_str(&format!(" and {} more", names.len() - 6));
    }
    Some(if done.unlaid {
        format!("{what} {list} not laid: no way was found for the pair; the board is left as it was and nothing is written")
    } else {
        format!("{what} {list} not laid: {now} link(s) of these nets would be open, {was} before; the board is left as it was and nothing is written")
    })
}

/// Planes that the new vias of a run tear are made whole again (PCB-580): a via that did it is
/// taken up with the tracks that end at it, and its net joined again with that place closed to
/// vias, and again where that tears elsewhere; one via at a time, then all of them together.
/// What is laid is kept when fewer planes are torn, no more links are open and no fault is new;
/// where no such way is found the board stays as routed and that is said. `start`: the board as
/// it came, `done` the run. At most `seconds`, or a little over.
pub fn mend(b: &mut Board, start: &Board, done: &mut Done, ask: &Ask, p: &RouteParams, seconds: f64, say: &dyn Fn(String)) {
    // A pair or a bundle is laid as one, and lanes drawn for it stay where they are.
    if ask.pair.is_some() || !ask.lanes.is_empty() || !ask.taps.is_empty() {
        return;
    }
    let mut torn = crate::torn::tears(start, b);
    if torn.is_empty() {
        return;
    }
    const DEEP: usize = 4;
    const SINGLY: usize = 12;
    let t0 = std::time::Instant::now();
    let nl = b.layers.len();
    let first = tear_list(b, &torn);
    let weight = |t: &[crate::torn::Tear]| t.iter().map(|x| x.loose).sum::<usize>();
    let mut shut: Vec<Keepout> = Vec::new();
    let mut moved: Vec<usize> = Vec::new();
    'better: loop {
        // The vias of other nets first: one of the plane's own that stands on the loose piece
        // is seldom what cut it off.
        let (mut by, mut own): (Vec<crate::board::Via>, Vec<crate::board::Via>) = Default::default();
        for t in &torn {
            for v in &t.by {
                let list = if v.net == t.net { &mut own } else { &mut by };
                if !list.iter().any(|x| x.key() == v.key()) {
                    list.push(v.clone());
                }
            }
        }
        by.extend(own);
        let mut groups: Vec<Vec<crate::board::Via>> = by.iter().take(SINGLY).map(|v| vec![v.clone()]).collect();
        if by.len() > 1 {
            groups.push(by);
        }
        for group in groups {
            let mut closed = shut.clone();
            let mut nb = b.clone();
            let mut out = group;
            let mut nets: Vec<usize> = Vec::new();
            for _ in 0..DEEP {
                let left = seconds - t0.elapsed().as_secs_f64();
                if left <= 0.0 {
                    break 'better;
                }
                closed.extend(out.iter().map(|v| crate::torn::shut_to_vias(v, nl)));
                for v in &out {
                    if !nets.contains(&v.net) {
                        nets.push(v.net);
                    }
                }
                nb.vias.retain(|v| !out.iter().any(|o| o.key() == v.key()));
                nb.tracks.retain(|t| t.locked || !out.iter().any(|o| o.net == t.net && (t.a.dist(o.pos) < 1e-4 || t.b.dist(o.pos) < 1e-4)));
                let again = Ask { nets: nets.clone(), fence: ask.fence.iter().chain(&closed).cloned().collect(), anew: false, ..ask.clone() };
                let more = run_on(&mut nb, &again, &RouteParams { max_minutes: left / 60.0, ..p.clone() }, &|_| {});
                if more.check.missing_links() > done.check.missing_links() || more.check.faults() > done.check.faults() || more.check.count("dangling") > done.check.count("dangling") {
                    break;
                }
                let now = crate::torn::tears(start, &nb);
                if weight(&now) < weight(&torn) {
                    *b = nb;
                    for x in done.report.nets.iter_mut() {
                        x.2 = more.check.unconnected.iter().find(|u| u.0 == x.0).map_or(0, |u| u.1);
                    }
                    done.kept.extend(more.kept);
                    done.check = more.check;
                    moved.extend(nets.iter().filter(|n| !moved.contains(n)).copied().collect::<Vec<_>>());
                    (torn, shut) = (now, closed);
                    if torn.is_empty() {
                        break 'better;
                    }
                    continue 'better;
                }
                // The same net's via tears it elsewhere: that place is closed too.
                out = now.iter().flat_map(|t| &t.by).filter(|v| nets.contains(&v.net) && !b.vias.iter().any(|o| o.key() == v.key())).cloned().collect();
                if out.is_empty() {
                    break;
                }
            }
        }
        break;
    }
    let names = || moved.iter().map(|&n| b.net_name(n)).collect::<Vec<_>>().join(", ");
    if torn.is_empty() {
        say(format!("planes     {first}: {} led round, and the planes stay whole", names()));
    } else if !moved.is_empty() {
        say(format!("planes     {first}: {} led round, which mends a part of it", names()));
    }
}

/// [`mend`] after a whole routing of the board from `start`.
pub fn mend_whole(b: &mut Board, start: &Board, p: &RouteParams, seconds: f64, say: &dyn Fn(String)) {
    let mut done = Done { report: LinkReport::default(), backed: Vec::new(), reopened: Vec::new(), check: drc::check(b), kept: Vec::new(), taken_up: Default::default(), unlaid: false };
    mend(b, start, &mut done, &Ask::default(), p, seconds, say);
    for l in lay_kept(b, &done.kept, p) {
        say(l);
    }
}

/// Planes that lie in pieces still when a run is done and tidied are joined by tracks on the
/// signal layers (PCB-581): those the run left so, counted from `start`, and of the nets asked
/// those that came so. Nothing else is touched, and what is laid is kept only when it joins
/// pieces and brings no fault. The lines to say.
pub fn bridge(b: &mut Board, start: &Board, ask: &Ask, p: &RouteParams, seconds: f64) -> Vec<String> {
    let was = crate::torn::loose(b);
    if was.is_empty() {
        return Vec::new();
    }
    let mut nets: Vec<usize> = crate::torn::tears(start, b).iter().map(|t| t.net).chain(ask.nets.iter().copied().filter(|n| was.contains_key(n))).collect();
    nets.sort();
    nets.dedup();
    let t0 = std::time::Instant::now();
    let mut said = Vec::new();
    for net in nets {
        let left = seconds - t0.elapsed().as_secs_f64();
        if left <= 0.0 {
            break;
        }
        let mut nb = b.clone();
        let held = crate::board::Held::loose(&nb, |_| true, |_| true);
        nb.hold(&held);
        let fences = nb.keepouts.len();
        nb.keepouts.extend(ask.fence.iter().cloned());
        // The grid router: it is the one that knows of the pieces.
        let q = RouteParams { router: RouterKind::Grid, keep: true, only_nets: vec![net], in_pieces: vec![net], fanout_pitch: 0.0, max_minutes: left / 60.0, ..p.clone() };
        crate::route::route(&mut nb, &q, &mut |_, _| true);
        nb.keepouts.truncate(fences);
        nb.release(&held);
        let (before, after) = (drc::check(b), drc::check(&nb));
        let now = crate::torn::loose(&nb);
        let count = |m: &std::collections::HashMap<usize, usize>| m.values().sum::<usize>();
        let (had, has) = (count(&was), count(&now));
        let bad = |r: &drc::Report| r.faults() + r.count("dangling");
        let on = || (0..b.layers.len()).filter(|&l| b.plane_layer_mask() & b.zone_layers(net) & (1 << l) != 0).map(|l| b.layers[l].as_str()).collect::<Vec<_>>().join(", ");
        if has < count(&crate::torn::loose(b)) && after.missing_links() <= before.missing_links() && bad(&after) <= bad(&before) {
            let (t, v) = (nb.tracks.len() - b.tracks.len(), nb.vias.len() - b.vias.len());
            let rest = now.get(&net).copied().unwrap_or(0);
            said.push(format!("bridged    {} on {} lay in pieces that do not meet: joined with {t} track(s) and {v} via(s){}", b.net_name(net), on(), if rest > 0 { format!(", {rest} still loose") } else { String::new() }));
            *b = nb;
        } else if had > 0 {
            said.push(format!("bridged    {} on {} lies in pieces that do not meet, and no way was found to join them with a track", b.net_name(net), on()));
        }
    }
    said
}

/// The planes torn, in words: net, layer and the places of the vias.
fn tear_list(b: &Board, torn: &[crate::torn::Tear]) -> String {
    let each: Vec<String> = torn
        .iter()
        .take(4)
        .map(|t| {
            let at: Vec<String> = t.by.iter().take(3).map(|v| format!("{} via at ({:.2}, {:.2})", b.net_name(v.net), v.pos.x, v.pos.y)).collect();
            let more = if t.by.len() > 3 { " and more" } else { "" };
            if t.by.iter().all(|v| v.net == t.net) {
                // Its own ways down: the piece was loose before they came.
                format!("{} on {} lies in pieces that do not meet, the smaller reached by the {}{more}", b.net_name(t.net), b.layers[t.layer], at.join(", "))
            } else {
                format!("{} on {} would be cut by the {}{more}", b.net_name(t.net), b.layers[t.layer], at.join(", "))
            }
        })
        .collect();
    format!("{}{}", each.join("; "), if torn.len() > 4 { " and more" } else { "" })
}

/// What a run leaves torn of the planes, told when all is done: None when they are whole.
pub fn torn_line(start: &Board, b: &Board) -> Option<String> {
    let torn = crate::torn::tears(start, b);
    (!torn.is_empty()).then(|| format!("torn       {}: a piece of the plane comes loose with pins on it (pcbcraft fill and check show it): join the two with a track on another layer, or move the via", tear_list(b, &torn)))
}

/// The links a whole routing left open, tried once more net by net when its copper has been pulled
/// tight: a detour cut short can leave the room a net found none of while every net wanted its
/// way (the corpus of human boards: such a net joined at once by `route BOARD --link NET`). Each
/// net is laid with the copper of the others kept; it stays where it is joined and the board has
/// no fault more, dangling ends counted. At most `seconds` in all, the net at work included. The
/// nets joined.
pub fn late(b: &mut Board, p: &RouteParams, seconds: f64) -> Vec<usize> {
    let t0 = std::time::Instant::now();
    let bad = |r: &drc::Report| r.faults() + r.count("dangling");
    let mut now = drc::check(b);
    let open: Vec<usize> = now.unconnected.iter().map(|u| u.0).collect();
    let mut joined = Vec::new();
    for net in open {
        let left = seconds - t0.elapsed().as_secs_f64();
        if left <= 0.0 {
            break;
        }
        // The whole run's limit would let one net of a crowded board go on for as long again.
        let p = RouteParams { max_minutes: left / 60.0, ..p.clone() };
        let mut nb = b.clone();
        let done = run(&mut nb, &Ask { nets: vec![net], ..Default::default() }, &p, &|_| {});
        if done.unlaid || done.check.unconnected.iter().any(|u| u.0 == net) || done.check.missing_links() >= now.missing_links() || bad(&done.check) > bad(&now) {
            continue;
        }
        *b = nb;
        now = done.check;
        joined.push(net);
    }
    joined
}

/// Join the nets up as asked. `say` is given each line of what was done, as it is done.
pub fn run(b: &mut Board, ask: &Ask, p: &RouteParams, say: &dyn Fn(String)) -> Done {
    if ask.taps.is_empty() {
        return run_lanes(b, ask, p, say);
    }
    // Fly-by (PCB-437): the bundle is laid and joined from end to end first, with the pads of the
    // parts it passes left out of its nets for that time, so that nothing of it is led round by
    // them; then each of those pads is joined to its lane, the lanes held as they are, and the
    // router's shortest way from a pad to the copper of its net is the stub.
    let mut hidden: Vec<(usize, usize, usize)> = Vec::new();
    for &(q, d) in &ask.taps {
        let pad = &mut b.parts[q].pads[d];
        if ask.nets.contains(&pad.net) {
            hidden.push((q, d, pad.net));
            pad.net = crate::board::NO_NET;
        }
    }
    let mut done = run_lanes(b, ask, p, say);
    for &(q, d, n) in &hidden {
        b.parts[q].pads[d].net = n;
    }
    let had: Vec<(Pt, Pt, usize, usize)> = b.tracks.iter().map(|t| (t.a, t.b, t.layer, t.net)).collect();
    let names: Vec<String> = ask.taps.iter().map(|&(q, d)| format!("{}.{}", b.parts[q].refdes, b.parts[q].pads[d].name)).collect();
    say(format!("taps       {} pad(s) of the parts the bundle passes, joined to their lanes by the router: {}", names.len(), names.join(" ")));
    let stubs = Ask { nets: ask.nets.clone(), fence: ask.fence.clone(), width: ask.width, gap: ask.gap, via: ask.via, ..Default::default() };
    let more = run_on(b, &stubs, p, say);
    done.backed.extend(more.backed);
    done.reopened.extend(more.reopened);
    done.kept.extend(more.kept);
    done.check = drc::check(b);
    for x in done.report.nets.iter_mut() {
        x.2 = done.check.unconnected.iter().find(|u| u.0 == x.0).map_or(0, |u| u.1);
    }
    // How long the stubs are: the new copper of each net laid to the pad of its own nearest to it.
    let pads = b.abs_pads();
    let mut long: Vec<(usize, f64)> = Vec::new();
    for &(q, _) in &ask.taps {
        if !long.iter().any(|x| x.0 == q) {
            long.push((q, 0.0));
        }
    }
    let mut per_pad: std::collections::HashMap<(usize, usize), f64> = std::collections::HashMap::new();
    for t in b.tracks.iter().filter(|t| ask.nets.contains(&t.net) && !had.iter().any(|h| h.0 == t.a && h.1 == t.b && h.2 == t.layer && h.3 == t.net)) {
        let mid = (t.a + t.b) * 0.5;
        if let Some(ap) = pads.iter().filter(|ap| ap.net == t.net && ask.taps.contains(&(ap.part, ap.pad))).min_by(|x, y| x.shape.c.dist(mid).total_cmp(&y.shape.c.dist(mid))) {
            *per_pad.entry((ap.part, ap.pad)).or_insert(0.0) += t.a.dist(t.b);
        }
    }
    for ((q, _), l) in per_pad {
        if let Some(x) = long.iter_mut().find(|x| x.0 == q) {
            x.1 = x.1.max(l);
        }
    }
    let told: Vec<String> = long.iter().map(|&(q, l)| format!("{} {:.1} mm", b.parts[q].refdes, l)).collect();
    say(format!("  stubs      longest the router laid from a pad to its lane: {}", told.join(", ")));
    done
}

fn run_lanes(b: &mut Board, ask: &Ask, p: &RouteParams, say: &dyn Fn(String)) -> Done {
    if ask.lanes.is_empty() {
        return run_on(b, ask, p, say);
    }
    // A lane touches no pad yet, and the routers join pads: copper of a net that hangs on none of
    // them is in their eyes only in the way. For the time of the routing each lane has a pad of
    // its own, a round one as wide as the lane in the middle of its longest piece, and is joined
    // from both of its ends like any pad with copper on it.
    let parts = b.parts.len();
    let mut seen: Vec<usize> = Vec::new();
    for t in &ask.lanes {
        if seen.contains(&t.net) {
            continue;
        }
        seen.push(t.net);
        let Some(long) = ask.lanes.iter().filter(|o| o.net == t.net).max_by(|x, y| x.a.dist(x.b).total_cmp(&y.a.dist(y.b))) else { continue };
        let h = long.width / 2.0;
        // Named by its net, so that a lane the router could not leave is told by what it carries.
        let pad = crate::board::Pad { name: "1".into(), net: long.net, pos: Pt::new(0.0, 0.0), rot: 0.0, hx: h, hy: h, r: h, kind: crate::board::PadKind::Smd, layers: 1 << long.layer, drill: 0.0, ring: 0.0, power: false, func: String::new(), pin_type: String::new() };
        let room = crate::geom::Aabb { lo: Pt::new(-h, -h), hi: Pt::new(h, h) };
        b.parts.push(crate::board::Part {
            refdes: format!("(lane of {})", b.net_name(long.net)),
            value: String::new(),
            footprint: String::new(),
            sheet: String::new(),
            fields: Vec::new(),
            attrs: Vec::new(),
            variants: Vec::new(),
            classes: Vec::new(),
            model: None,
            keepouts: Vec::new(),
            zone_polys: Vec::new(),
            pos: (long.a + long.b) * 0.5,
            rot: 0.0,
            back: false,
            locked: true,
            silk: Vec::new(),
            texts: Vec::new(),
            pads: vec![pad],
            body: room,
            core: room,
            hollow: None,
        });
    }
    let mut done = run_on(b, ask, p, say);
    b.parts.truncate(parts);
    drop_jogs(b, &seen);
    done.check = drc::check(b);
    // The links told were counted with the lanes' pads; what is open now is counted without
    // (drop_jogs opens none).
    for x in done.report.nets.iter_mut() {
        x.2 = done.check.unconnected.iter().find(|u| u.0 == x.0).map_or(0, |u| u.1);
    }
    done
}

fn run_on(b: &mut Board, ask: &Ask, p: &RouteParams, say: &dyn Fn(String)) -> Done {
    let (nets, pair, fence) = (&ask.nets, ask.pair, &ask.fence);
    // --anew: the nets' own copper is taken up first (what is locked stays), and they are laid again.
    // A neck, narrower than the line, out of one of its pads, was laid on purpose and stays.
    let pads_now = b.abs_pads();
    let line_width = |n: usize| ask.width.unwrap_or_else(|| b.class_of(n).track_width);
    let mut necks: Vec<crate::board::Track> = Vec::new();
    for t in b.tracks.iter().filter(|t| nets.contains(&t.net)) {
        // Out of a pad narrower than the line, and no wider than that pad.
        let w = line_width(t.net);
        let at_pad = pads_now.iter().any(|ap| {
            let across = 2.0 * ap.shape.hx.min(ap.shape.hy);
            ap.net == t.net && across + 1e-6 < w && t.width <= across + 1e-6 && ap.holds_end(t, 1e-6)
        });
        if at_pad && t.width < w - 1e-6 && t.a.dist(t.b) < 3.0 {
            necks.push(t.clone());
        }
    }
    // As the board came, before --anew takes the nets' copper up: a net taken back goes to this.
    let came = b.clone();
    let mut taken_up: (Vec<crate::board::Track>, Vec<crate::board::Via>) = Default::default();
    if ask.anew || pair.is_some() {
        // A net with a zone keeps its copper: its vias to the plane would go with it, and neither
        // the router nor filling brings them all back.
        let planes: Vec<usize> = if pair.is_some() { Vec::new() } else { nets.iter().copied().filter(|&n| b.zone_layers(n) != 0).collect() };
        if !planes.is_empty() {
            say(format!("  note       {} has a zone: --anew leaves its copper as it is (its vias to the plane would go); what is open of it is joined", planes.iter().map(|&n| b.net_name(n)).collect::<Vec<_>>().join(", ")));
        }
        let stays = |t: &crate::board::Track| t.locked || !nets.contains(&t.net) || planes.contains(&t.net) || necks.iter().any(|k| k.a == t.a && k.b == t.b && k.layer == t.layer);
        let via_stays = |v: &crate::board::Via| v.locked || !nets.contains(&v.net) || planes.contains(&v.net);
        taken_up = (b.tracks.iter().filter(|t| !stays(t)).cloned().collect(), b.vias.iter().filter(|v| !via_stays(v)).cloned().collect());
        b.tracks.retain(stays);
        b.vias.retain(via_stays);
        if !necks.is_empty() {
            say(format!("  kept       {} neck(s) out of pads, narrower than the line: the line starts from them", necks.len()));
        }
    }
    b.tracks.extend(ask.lanes.iter().cloned());
    b.vias.extend(ask.vias.iter().cloned());
    // A width, a gap and a via for this routing only: the nets go into a class of their own for it, and
    // the project's classes are left as they are.
    let classes_before = b.keep_classes();
    if (ask.width.is_some() || ask.gap.is_some() || ask.via.is_some()) && pair.is_none() {
        let mut noted: Vec<String> = Vec::new();
        for &n in nets {
            let base = b.class_of(n);
            if let Some(g) = ask.gap.filter(|g| *g < base.clearance - 1e-9 && !noted.contains(&base.name)) {
                say(format!("  note       --gap {g} is less than the {} mm of class {}: copper nearer than that is a fault by the project's rules, KiCad's check too, and is taken back", base.clearance, base.name));
                noted.push(base.name.clone());
            }
            // The class's wishes to keep apart, and its rules of layers and vias, go with it
            // into the one for this routing.
            let class = crate::board::NetClass {
                name: format!("link {}", b.net_name(n)),
                clearance: ask.gap.unwrap_or(base.clearance),
                track_width: ask.width.unwrap_or(base.track_width),
                via_dia: ask.via.map_or(base.via_dia, |v| v.0),
                via_drill: ask.via.map_or(base.via_drill, |v| v.1),
            };
            b.add_run_class(class, &base.name, &[n], true);
        }
    }
    // Pads too narrow for the width asked: the track cannot leave them at full width.
    if let Some(w) = ask.width {
        for ap in b.abs_pads().iter().filter(|ap| nets.contains(&ap.net)) {
            let narrow = 2.0 * ap.shape.hx.min(ap.shape.hy);
            let has_neck = necks.iter().any(|k| k.net == ap.net && (ap.shape.sdf(k.a) <= 1e-6 || ap.shape.sdf(k.b) <= 1e-6));
            if narrow + 1e-6 < w && !has_neck {
                let part = &b.parts[ap.part];
                say(format!("  neck?      pad {}.{} is {:.2} mm across, narrower than {w} mm: the track will meet it at full width, wider than the pad; for a neck lay one out of it first (copper --track LAYER:{:.2}:NET:…)", part.refdes, part.pads[ap.pad].name, narrow, narrow));
            }
        }
    }
    let start = b.clone();
    let mut unlaid = false;
    let (rep, router) = match pair {
        Some((x, y)) => {
            let c = b.class_of(x);
            let (w, gap) = (ask.width.unwrap_or(c.track_width), ask.gap.unwrap_or(c.clearance));
            let open_before = |n: usize, r: &drc::Report| r.unconnected.iter().find(|u| u.0 == n).map_or(0, |u| u.1);
            let before = drc::check(b);
            let t0 = crate::clock::Instant::now();
            let (vd, drill) = ask.via.unwrap_or((c.via_dia, c.via_drill));
            let r = crate::pair::route(b, x, y, (w, gap, vd, drill), fence, p);
            say(format!("pair       {} and {}: {w} mm, {gap} mm apart", b.net_name(x), b.net_name(y)));
            match &r.why {
                None => {
                    match &r.note {
                        Some(note) => say(format!("  laid       {note}: {} track(s), {} via(s)", r.tracks, r.vias)),
                        None => say(format!("  laid       side by side: {} track(s), {} via(s)", r.tracks, r.vias)),
                    }
                    if let Some(ends) = &r.ends {
                        say(format!("  ends       the pair runs {ends}; the other pads joined to it by plain tracks: {}", r.joined.join(", ")));
                        if !r.branches.is_empty() {
                            say(format!("  branches   {} hang off the pair on branches, more than 3 mm from its ends: a fast pair (USB, LVDS) runs through such pads in turn; lay that by hand", r.branches.join(", ")));
                        }
                    }
                }
                Some(why) => {
                    say(format!("  failed     {why}"));
                    for f in &r.failed {
                        say(format!("    {f}"));
                    }
                    // Its old copper was taken up for the new pair: with none laid it comes back,
                    // whoever called (the command line, the app, a round of learning).
                    b.tracks.retain(|t| t.net != x && t.net != y);
                    b.vias.retain(|v| v.net != x && v.net != y);
                    b.tracks.extend(came.tracks.iter().filter(|t| t.net == x || t.net == y).cloned());
                    b.vias.extend(came.vias.iter().filter(|v| v.net == x || v.net == y).cloned());
                    taken_up = Default::default();
                    unlaid = true;
                }
            }
            let after = drc::check(b);
            let mut lr = crate::rework::LinkReport { ms: t0.elapsed().as_millis(), ..Default::default() };
            for n in [x, y] {
                let (tracks, vias) = (b.tracks.iter().filter(|t| t.net == n).count(), b.vias.iter().filter(|v| v.net == n).count());
                // Not laid: as open as it came, its old copper kept and nothing added.
                lr.nets.push(if unlaid { (n, open_before(n, &after), open_before(n, &after), tracks, 0, 0) } else { (n, open_before(n, &before), open_before(n, &after), 0, tracks, vias) });
            }
            (lr, None)
        }
        None => crate::rework::link(b, nets, fence, p, &mut |_, _| true),
    };
    match &router {
        Some(r) => escape_lines(p, r).into_iter().for_each(say),
        // No router ran (a pair laid side by side, or every net whole): the pads named are told by
        // the vias that stand in them now (PCB-443).
        None if !p.in_pad.is_empty() => {
            let pads = b.abs_pads();
            let has_via = |w: &String| -> bool {
                let Some((r, n)) = w.split_once('.') else { return false };
                pads.iter().any(|ap| b.parts[ap.part].refdes == r && b.parts[ap.part].pads[ap.pad].name == n && b.vias.iter().any(|v| v.net == ap.net && ap.shape.sdf(v.pos) <= 1e-6))
            };
            let given = p.in_pad.iter().filter(|w| has_via(w)).count();
            let none: Vec<&str> = p.in_pad.iter().filter(|w| !has_via(w)).map(|w| w.as_str()).collect();
            say(format!(
                "  named      {given} of {} pad(s) named with --in-pad have their via in the pad{}",
                p.in_pad.len(),
                if none.is_empty() { String::new() } else { format!("; none in {} (the pair found its way without them)", none.join(" ")) }
            ))
        }
        None => {}
    }
    // The wishes to keep apart and the rules of layers are the project's again before the ends
    // are tidied; the widths of this run hold until after.
    (b.apart, b.class_layers, b.class_no_vias) = (classes_before.apart.clone(), classes_before.class_layers.clone(), classes_before.class_no_vias.clone());
    // The passes that tidy the ends lay only the new copper again: what the nets had before stays
    // as it was, held for the time of them.
    let old = crate::board::Held::loose(&start, |_| true, |_| false);
    b.hold(&old);
    // Off-grid pads: the jog onto the grid is taken out where the run beside can move over. The
    // free router lays no such jog: it has no grid to step onto.
    let straight = if pair.is_some() || p.router == RouterKind::Free { 0 } else { crate::rework::straighten_ends(b, nets, p.grid) };
    if straight > 0 {
        say(format!("  straight   {straight} jog(s) at pads off the {} mm grid taken out: the runs meet the pads' middles", p.grid));
    }
    if p.axial && pair.is_none() {
        if let Some(l) = crate::entries::axial_line(crate::entries::straighten(b, nets)) {
            say(l);
        }
    }
    // What the nets had before is theirs again to change.
    b.release(&old);
    classes_before.restore(b);
    // A fault the new copper brought, by the project's own rules: the net it came with is taken
    // back to what it was, as copper refuses a new fault, and stays open with the fault named.
    let mut start_ruled = start.clone();
    (start_ruled.classes, start_ruled.net_class) = (b.classes.clone(), b.net_class.clone());
    let old = drc::faults(&start_ruled);
    let faults_came = if ask.anew {
        let mut c = came.clone();
        (c.classes, c.net_class) = (b.classes.clone(), b.net_class.clone());
        drc::faults(&c)
    } else {
        Vec::new()
    };
    let new = drc::new_faults(drc::faults(b), nets, &[&old]);
    let mut backed: Vec<usize> = nets.iter().copied().filter(|n| new.iter().any(|v| v.nets.0 == *n || v.nets.1 == *n)).collect();
    backed.dedup();
    for &n in &backed {
        b.tracks.retain(|t| t.net != n);
        b.vias.retain(|v| v.net != n);
        b.tracks.extend(start.tracks.iter().filter(|t| t.net == n).cloned());
        b.vias.extend(start.vias.iter().filter(|v| v.net == n).cloned());
        let why: Vec<String> = new.iter().filter(|v| v.nets.0 == n || v.nets.1 == n).take(3).map(|v| format!("{} at ({:.2}, {:.2}) {:.3} mm, needs {:.3}", v.what, v.at.x, v.at.y, v.actual.max(0.0), v.required)).collect();
        // With --anew what it was is the copper it came with, taken up before the routing: back
        // onto the board when it still fits beside what the other nets got; else the net is left
        // with what was kept of it, and that is said.
        let mut state = "so it stays as it was";
        if ask.anew {
            let mut with = b.clone();
            let have: std::collections::HashSet<_> = with.tracks.iter().filter(|t| t.net == n).map(crate::board::Track::key).collect();
            with.tracks.extend(came.tracks.iter().filter(|t| t.net == n && !have.contains(&t.key())).cloned());
            with.vias.extend(came.vias.iter().filter(|v| v.net == n && !b.vias.iter().any(|x| x.net == n && x.pos.dist(v.pos) < 1e-4)).cloned());
            let clash = !drc::new_faults(drc::faults(&with), &[n], &[&old, &faults_came]).is_empty();
            if clash {
                state = "and the copper it came with no longer fits beside the new of the others: it is left without, open";
            } else {
                *b = with;
                state = "so it has the copper it came with again";
            }
        }
        say(format!("  taken back {}: its new copper brought a fault, {state}: {}", b.net_name(n), why.join("; ")));
    }
    // --anew that left a net with more open than the copper it came with (no legal way found,
    // the old copper only a little off): that copper is better to finish by hand than nothing, so
    // it comes back, faults and all, where it still fits beside what the others got (issue #28).
    if ask.anew {
        let open_of = |x: &Board| -> std::collections::HashMap<usize, usize> { drc::check(x).unconnected.iter().map(|u| (u.0, u.1)).collect() };
        let (was, now) = (open_of(&came), open_of(b));
        for &n in nets {
            if backed.contains(&n) || b.zone_layers(n) != 0 {
                continue;
            }
            let (w, o) = (was.get(&n).copied().unwrap_or(0), now.get(&n).copied().unwrap_or(0));
            if o <= w {
                continue;
            }
            // Copper it came with where --avoid or --on keeps the new out was asked away: it
            // does not come back (PCB-453).
            let fenced = came.tracks.iter().filter(|t| t.net == n && !t.locked).filter(|t| in_fence(fence, t)).count() + came.vias.iter().filter(|v| v.net == n && !v.locked && via_in_fence(fence, v, b.layers.len())).count();
            if fenced > 0 {
                say(format!(
                    "  open       {}: laid again it has {o} link(s) open where it came with {w}; {fenced} piece(s) of the copper it came with lie where --avoid or --on keeps it out, so it is left open (no way round was found: a smaller --avoid, more layers in --on, or --gap)",
                    b.net_name(n)
                ));
                continue;
            }
            let mut with = b.clone();
            with.tracks.retain(|t| t.net != n || t.locked);
            with.vias.retain(|v| v.net != n || v.locked);
            let have: std::collections::HashSet<_> = with.tracks.iter().filter(|t| t.net == n).map(crate::board::Track::key).collect();
            with.tracks.extend(came.tracks.iter().filter(|t| t.net == n && !have.contains(&t.key())).cloned());
            let back: Vec<crate::board::Via> = came.vias.iter().filter(|v| v.net == n && !with.vias.iter().any(|x| x.net == n && x.pos.dist(v.pos) < 1e-4)).cloned().collect();
            with.vias.extend(back);
            let clash = !drc::new_faults(drc::faults(&with), &[n], &[&old, &faults_came]).is_empty();
            if clash || open_of(&with).get(&n).copied().unwrap_or(0) > w {
                say(format!("  open       {}: laid again it has {o} link(s) open where it came with {w}, and the copper it came with no longer fits beside the new of the others: it is left open", b.net_name(n)));
                continue;
            }
            let carried: Vec<String> = drc::faults(&with).iter().filter(|v| v.nets.0 == n || v.nets.1 == n).take(3).map(|v| format!("{} at ({:.2}, {:.2}) {:.3} mm, needs {:.3}", v.what, v.at.x, v.at.y, v.actual.max(0.0), v.required)).collect();
            *b = with;
            backed.push(n);
            if carried.is_empty() {
                say(format!("  taken back {}: laid again it had {o} link(s) open where it came with {w}, so it has the copper it came with again", b.net_name(n)));
            } else {
                say(format!("  taken back {}: laid again it had {o} link(s) open where it came with {w}, so it has the copper it came with again, with its faults to fix by hand (pcbcraft copper, pcbcraft move): {}", b.net_name(n), carried.join("; ")));
            }
        }
    }
    let open_now: std::collections::HashMap<usize, usize> = if backed.is_empty() { Default::default() } else { drc::check(b).unconnected.iter().map(|u| (u.0, u.1)).collect() };
    say(format!("link       {} net(s), {:.1} s; the copper of every other net kept as it was", nets.len(), rep.ms as f64 / 1000.0));
    for &(n, before, after, kept, tracks, vias) in &rep.nets {
        if backed.contains(&n) {
            // Taken back: what the routing did to it is gone, the count is of the board as it is.
            say(format!("  {:<10} {before} link(s) open → taken back, {} open now", b.net_name(n), open_now.get(&n).copied().unwrap_or(0)));
            continue;
        }
        let state = match (before, after) {
            (0, _) => "whole already, left as it was".to_string(),
            (_, 0) => format!("{before} link(s) open → joined"),
            _ => format!("{before} link(s) open → {after} still open"),
        };
        say(format!("  {:<10} {state}; its {kept} piece(s) kept, {tracks} track(s) and {vias} via(s) added", b.net_name(n)));
    }
    if let Some(r) = &router {
        let anew: Vec<&str> = if ask.anew { nets.iter().map(|&n| b.net_name(n)).collect() } else { Vec::new() };
        // A net taken back and whole again is not told as failed.
        let whole: Vec<usize> = backed.iter().copied().filter(|n| open_now.get(n).copied().unwrap_or(0) == 0).collect();
        for l in failed_lines_but(b, r, &whole, &ask.away) {
            say(laid_again_already(l, &anew));
        }
        for l in fenced_pads(b, r, fence, &whole) {
            say(l);
        }
    }
    // What leads nowhere is taken up: a track cut where another meets it part-way, a via that
    // joins one layer only, and on until every end meets something.
    // The vias the nets had before stay, set by hand or by `copper --via` for the router to use.
    let old_vias = crate::board::Held::loose(&start, |_| false, |_| true);
    // But not one in a pad of its net that the routing left joining one layer: its tracks and the
    // pad all on the pad's layer, the hole carries nothing (an earlier run's via in the pad that
    // this one went round by the pad's own layer).
    let idle_in_pad = |b: &Board, v: &crate::board::Via| {
        let nl = b.layers.len();
        let span = v.layer_mask(nl);
        let pads: Vec<_> = b.abs_pads().into_iter().filter(|ap| ap.net == v.net && ap.shape.sdf(v.pos) <= 0.0).collect();
        let tracks: Vec<&crate::board::Track> = b.tracks.iter().filter(|t| t.net == v.net && span & (1 << t.layer) != 0 && crate::geom::dist_pt_seg(v.pos, t.a, t.b) <= v.dia / 2.0 + t.width / 2.0).collect();
        let met = tracks.iter().fold(0u32, |m, t| m | 1 << t.layer) | pads.iter().fold(0u32, |m, ap| m | (ap.layers & span));
        !pads.is_empty() && !tracks.is_empty() && met.count_ones() == 1 && !b.zones.iter().any(|z| z.net == v.net && z.layers & span & !met != 0)
    };
    let idle: Vec<bool> = b.vias.iter().map(|v| nets.contains(&v.net) && idle_in_pad(b, v)).collect();
    for (v, idle) in b.vias.iter_mut().zip(idle) {
        v.locked |= old_vias.vias.contains(&v.key()) && !idle;
    }
    // A net taken back is as it was, loose ends and all: the tidy is for what this routing laid.
    let tidied: Vec<usize> = nets.iter().copied().filter(|n| !backed.contains(n)).collect();
    let (tidy, tidy_vias) = drc::tidy(b, &tidied, 2);
    b.release(&old_vias);
    if tidy + tidy_vias > 0 {
        say(format!("  tidy       {tidy} track(s) and {tidy_vias} via(s) of these nets that led nowhere taken up or cut short"));
    }
    let check = drc::check(b);
    // A net said joined above that the tidy left open again.
    let reopened: Vec<usize> = rep.nets.iter().filter(|x| x.2 == 0 && x.1 > 0 && check.unconnected.iter().any(|u| u.0 == x.0)).map(|x| x.0).collect();
    let kept = router.map(|r| r.in_pad_kept).unwrap_or_default();
    // A net taken back has the copper it came with again: the board's own.
    taken_up.0.retain(|t| !backed.contains(&t.net));
    taken_up.1.retain(|v| !backed.contains(&v.net));
    Done { report: rep, backed, reopened, check, kept, taken_up, unlaid }
}

/// What the router did for the pads of dense parts before routing: the escapes, the vias in
/// pads, and of the pads named with `--in-pad` how many got their via and why the others did not.
/// The same lines after a whole-board route, `--rest` and `--link`.
pub fn escape_lines(p: &RouteParams, r: &Router) -> Vec<String> {
    let mut out = Vec::new();
    if r.fans > 0 {
        out.push(format!("  escapes    {} pads of dense parts got a via before routing, {} came into use", r.fans, r.fans_used));
        if r.in_pad > 0 {
            out.push(format!("  in pads    {} of them in the pad: balls boxed in by their neighbours, or pads named (filled and capped vias)", r.in_pad));
        }
    }
    if !p.in_pad.is_empty() {
        let given = p.in_pad.len() - r.in_pad_missed.len();
        out.push(format!("  named      {given} of {} pad(s) named with --in-pad got their via in the pad", p.in_pad.len()));
        for m in &r.in_pad_missed {
            out.push(format!("  no via     {m}"));
        }
        // A via given before routing is in the board only when a track came to it.
        let back = r.in_pad_unused();
        for (open, why) in [(true, "its net stayed open"), (false, "its net was joined without it")] {
            let names: Vec<&str> = back.iter().filter(|b| b.1 == open).map(|b| b.0.as_str()).collect();
            if !names.is_empty() {
                out.push(format!("  taken back {}: the via given in the pad is not in the board, {why}", names.join(" ")));
            }
        }
    }
    out
}

/// Lay the vias in pads that FLUVA planned and no path came to (`Router::in_pad_kept`) where their
/// net is still open: the way into a walled ball, for a later `--link open` to go on from (GitHub
/// #28). Called when all else is done with the board: the rounds of `--learn`, the rescue and the
/// tidying never see them, so they cost no net its room. A ball that a track or a via of its net
/// has reached meanwhile gets none, nor one whose via would bring a fault. Told in lines: those
/// named with `--in-pad` by name, the others counted.
pub fn lay_kept(b: &mut Board, kept: &[(String, crate::board::Via)], p: &RouteParams) -> Vec<String> {
    if kept.is_empty() {
        return Vec::new();
    }
    let chk = drc::check(b);
    let open: std::collections::HashSet<usize> = chk.airwires.iter().map(|w| w.2).collect();
    let pads = b.abs_pads();
    let todo: Vec<&(String, crate::board::Via)> = kept
        .iter()
        .filter(|(_, v)| open.contains(&v.net))
        .filter(|(_, v)| {
            pads.iter().find(|q| q.net == v.net && q.shape.sdf(v.pos) <= 1e-6).is_some_and(|q| !b.vias.iter().any(|w| w.net == v.net && q.shape.sdf(w.pos) <= 1e-6) && !b.tracks.iter().any(|t| t.net == v.net && q.holds_end(t, 1e-6)))
        })
        .collect();
    let was: Vec<drc::Violation> = chk.violations.iter().filter(|v| drc::is_fault(v.kind)).cloned().collect();
    let nets: Vec<usize> = todo.iter().map(|k| k.1.net).collect();
    let brings = |b: &Board| !drc::new_faults(drc::faults(b), &nets, &[&was]).is_empty();
    let n0 = b.vias.len();
    b.vias.extend(todo.iter().map(|k| k.1.clone()));
    let mut laid: Vec<&str> = todo.iter().map(|k| k.0.as_str()).collect();
    if brings(b) {
        // Copper laid since stands where one would go: one by one.
        b.vias.truncate(n0);
        laid.clear();
        for (name, v) in todo {
            b.vias.push(v.clone());
            if brings(b) {
                b.vias.pop();
            } else {
                laid.push(name);
            }
        }
    }
    let (names, others): (Vec<&str>, Vec<&str>) = laid.into_iter().partition(|w| p.in_pad.iter().any(|q| q == w));
    let mut out = Vec::new();
    if !names.is_empty() {
        out.push(format!("  via kept   {}: no path came to the via in the pad and its net is open; it stays, so a later --link open only has to go on from it", names.join(" ")));
    }
    if !others.is_empty() {
        out.push(format!("  via kept   {} via(s) in walled balls with their nets open: they stay for a later --link open", others.len()));
    }
    out
}

const FREE_IT: &str = "    to free it: pcbcraft route BOARD ";
/// A wall net with this many pads or more is not offered to be laid anew for one pad (issue #28).
const BIG_WALL_PADS: usize = 24;

/// A "to free it" line that would ask for the very run just made, every net of it laid again
/// with --anew already: told instead what is left to try (PCB-377), so that the advice does not
/// go round in a circle.
pub fn laid_again_already(line: String, anew: &[&str]) -> String {
    let Some(rest) = line.strip_prefix(FREE_IT) else { return line };
    let Some(rest) = rest.split(" --anew").next() else { return line };
    let named: Vec<&str> = rest.split("--link ").map(str::trim).filter(|w| !w.is_empty()).collect();
    if anew.is_empty() || named.is_empty() || !named.iter().all(|w| anew.contains(w)) {
        return line;
    }
    format!(
        "    its walls were laid again with it in this run already: a via beside the pad may free it, pcbcraft route BOARD --link {} --learn 2; else the part in the way moved (pcbcraft room BOARD REF, pcbcraft move)",
        named[0]
    )
}

/// What the router warns of, the plane nets, and every net that did not get through with the
/// reason why.
pub fn failed_lines(b: &Board, r: &Router) -> Vec<String> {
    failed_lines_but(b, r, &[], &[])
}

/// So many open nets are told of with what walls their pads in.
const TOLD: usize = 40;

/// As [`failed_lines`], without the nets in `skip` (those taken back whole, issue #28). A net
/// whose links open are just its pads in `away` (left open on purpose) is told as left.
pub fn failed_lines_but(b: &Board, r: &Router, skip: &[usize], away: &[(usize, Vec<String>)]) -> Vec<String> {
    let mut out = Vec::new();
    for w in &r.warnings {
        out.push(format!("  warning: {w}"));
    }
    let planes: Vec<&str> = r.plane_nets().iter().map(|&n| b.net_name(n)).collect();
    if !planes.is_empty() {
        out.push(format!("  planes     {} (pads get a via to the plane)", planes.join(" ")));
    }
    let failed = r.failed();
    let mut told = 0;
    let chk = if failed.is_empty() { drc::Report::default() } else { drc::check(b) };
    for (n, k) in failed {
        if skip.contains(&n) {
            continue;
        }
        let walled = r.walled.iter().find(|w| w.0 == n).map_or(0, |w| w.1);
        // The free router may give a reason of its own; else it is told from what walls the net in.
        let why = match (r.why_open(n), walled) {
            (Some(own), _) => own,
            (None, 0) => "other nets are in the way",
            (None, w) if w >= k => "fixed copper is in the way: no route even with every other net yielding",
            _ => "partly fixed copper, partly other nets in the way",
        };
        if let Some((_, pads)) = away.iter().find(|x| x.0 == n && x.1.len() == k) {
            out.push(format!("  left       {}: {} away from the corridor, as told (pcbcraft route BOARD --link {} joins it afterwards)", b.net_name(n), pads.join(", "), b.net_name(n)));
            continue;
        }
        out.push(format!("  failed     {} ({} link(s)): {why}", b.net_name(n), k));
        // A supply with many links open and no zone: tracks are the wrong tool for it.
        if k >= 8 && crate::names::supply(b.net_name(n)) && b.zone_layers(n) == 0 {
            out.push(format!("    a supply with {k} links open and no plane: a plane serves it better than tracks (pcbcraft planes BOARD --net {} -o …, then route again)", b.net_name(n)));
        }
        // A class that keeps to some layers or takes no vias has less room than the others.
        let class = b.class_of(n).name;
        let mut kept: Vec<String> = Vec::new();
        if b.layers_of(n) != b.all_layers() {
            kept.push(format!("to {}", b.layers.iter().enumerate().filter(|(i, _)| b.layers_of(n) & (1 << i) != 0).map(|(_, l)| l.as_str()).collect::<Vec<_>>().join(" ")));
        }
        if b.no_vias(n) {
            kept.push("without vias".into());
        }
        if !kept.is_empty() {
            out.push(format!("    its class {class} keeps it {}: the route was looked for only there", kept.join(" and ")));
        }
        // What walls a net in is looked at pad by pad: on a board with hundreds of nets open that
        // took a quarter of an hour for a list nobody reads (PCB-512).
        told += 1;
        if told <= TOLD {
            out.extend(walled_ends_in(b, &chk, n));
        }
    }
    if told > TOLD {
        out.push(format!("    what walls the pads in is told of the first {TOLD} of these {told} nets: a board with so many open wants more room, layers or time first"));
    }
    out
}

/// For the nets left open: their pads the fence of `--on` leaves no way out of. A pad all of whose
/// layers the fence keeps tracks off is reached only by a via in it; without one, the net comes
/// out as walled in by keep-outs, which does not say why. Each such pad is named, with the layers
/// it is on, and with why its via named with `--in-pad` did not go in, if one was named.
pub fn fenced_pads(b: &Board, r: &Router, fence: &[Keepout], skip: &[usize]) -> Vec<String> {
    let mut out = Vec::new();
    if fence.is_empty() {
        return out;
    }
    let names = |m: u32| b.layers.iter().enumerate().filter(|(i, _)| m & (1 << i) != 0).map(|(_, l)| l.as_str()).collect::<Vec<_>>().join(" ");
    let pads = b.abs_pads();
    for (n, _) in r.failed() {
        if skip.contains(&n) {
            continue;
        }
        for ap in pads.iter().filter(|ap| ap.net == n && ap.layers != 0) {
            let at = |no_vias: bool| fence.iter().filter(|k| (if no_vias { k.no_vias } else { k.no_tracks }) && crate::geom::point_in_poly(ap.shape.c, &k.poly)).fold(0u32, |m, k| m | k.layers);
            let barred = at(false);
            if ap.layers & !barred != 0 {
                continue;
            }
            // Reached already: a track of the net leaves it, or a via of the net stands in it.
            if b.tracks.iter().any(|t| t.net == n && ap.holds_end(t, 1e-6)) || b.vias.iter().any(|v| v.net == n && ap.shape.sdf(v.pos) <= 0.0) {
                continue;
            }
            let q = &b.parts[ap.part];
            let name = format!("{}.{}", q.refdes, q.pads[ap.pad].name);
            let on = names(ap.layers);
            let head = format!("    pad {name} is on {on} only, which --on keeps tracks off");
            let missed = r.in_pad_missed.iter().find(|m| m.starts_with(&format!("{name}:")));
            out.push(if let Some(m) = missed {
                format!("{head}, and its via named with --in-pad did not go in ({}): it stays behind the fence; give --on with {on}", m[name.len() + 1..].trim())
            } else if at(true) & ap.layers != 0 {
                format!("{head}, and on one layer no vias are set: give --on with {on}")
            } else {
                format!("{head}: only a via in the pad reaches it (--in-pad {name}), or give --on with {on}")
            });
        }
    }
    out
}

/// For a net left open: the pads at the ends of its open links that are walled in (every way out
/// ends within 1.5 mm) and that no copper of the net leaves yet, as (part, pad): what
/// `route --learn` gives a via in the pad.
pub fn walled_pads(b: &Board, chk: &drc::Report, net: usize) -> Vec<(usize, usize)> {
    let pads = b.abs_pads();
    let class_width = b.class_of(net).track_width;
    let mut out = Vec::new();
    for &(p, q, n) in chk.airwires.iter().filter(|w| w.2 == net) {
        for end in [p, q] {
            let Some(ap) = pads.iter().find(|ap| ap.net == n && ap.shape.sdf(end) <= 1e-6) else { continue };
            // A chip's heat pad is left through a via in it.
            if out.contains(&(ap.part, ap.pad)) || b.heat_pad(ap.part, ap.pad) || b.tracks.iter().any(|t| t.net == net && ap.holds_end(t, 1e-6)) {
                continue;
            }
            // A neck leaves a pad narrower than the class's track at the pad's own width.
            let width = class_width.min((2.0 * ap.shape.hx.min(ap.shape.hy)).max(b.rules.track_width));
            let ex = crate::room::exits(b, ap.part, ap.pad, width, 0.5);
            if ex.iter().all(|e| e.blocked.is_some() || e.free < 1.5) {
                out.push((ap.part, ap.pad));
            }
        }
    }
    out
}

/// Whether parts at `pitch` are fanned out under `--fanout-pitch`: a pitch drawn in inches and
/// rounded (31.5 mil is 0.8001 mm) counts as the round one it stands for.
pub fn fans_out(pitch: f64, fanout_pitch: f64) -> bool {
    fanout_pitch > 0.0 && pitch <= fanout_pitch + 0.01
}

/// Whether a pad is a ball of a fine-pitch part, as the router fans them out: one of eight or more
/// surface pads with nets, at a pitch of `fanout_pitch` or less, and smaller than the pitch.
pub fn fine_ball(b: &Board, part: usize, pad: usize, fanout_pitch: f64) -> bool {
    let q = &b.parts[part];
    let mine: Vec<&crate::board::Pad> = q.pads.iter().filter(|d| d.kind == crate::board::PadKind::Smd && d.net != crate::board::NO_NET).collect();
    if mine.len() < 8 {
        return false;
    }
    let mut pitch = f64::INFINITY;
    for (i, a) in mine.iter().enumerate() {
        for c in &mine[i + 1..] {
            pitch = pitch.min(a.pos.dist(c.pos));
        }
    }
    let d = &q.pads[pad];
    fans_out(pitch, fanout_pitch) && 2.0 * d.hx.max(d.hy) < pitch
}

/// A pad in a row of a fine-pitch leadless part (a DFN or QFN, 0.2 x 0.6 mm at 0.4): narrower
/// than the pitch across the row, longer along it. Hemmed in by parts outside its row and its own
/// ground pad inside, it may have no way out but a via in the pad, set towards one end.
pub fn fine_edge(b: &Board, part: usize, pad: usize, fanout_pitch: f64) -> bool {
    let q = &b.parts[part];
    let mine: Vec<&crate::board::Pad> = q.pads.iter().filter(|d| d.kind == crate::board::PadKind::Smd && d.net != crate::board::NO_NET).collect();
    if mine.len() < 8 {
        return false;
    }
    let mut pitch = f64::INFINITY;
    for (i, a) in mine.iter().enumerate() {
        for c in &mine[i + 1..] {
            pitch = pitch.min(a.pos.dist(c.pos));
        }
    }
    let d = &q.pads[pad];
    d.kind == crate::board::PadKind::Smd && fans_out(pitch, fanout_pitch) && 2.0 * d.hx.min(d.hy) < pitch && 2.0 * d.hx.max(d.hy) >= pitch
}

/// A pad that may have a via in it: a ball of a fine-pitch part, or a pad in a row of one.
pub fn fine_in_pad(b: &Board, part: usize, pad: usize, fanout_pitch: f64) -> bool {
    fine_ball(b, part, pad, fanout_pitch) || fine_edge(b, part, pad, fanout_pitch)
}

/// For a net left open: the pads at the ends of its open links whose ways out all end within
/// 1.5 mm, with what ends them, and what would free the pad: a via of a plane net that joins
/// nothing but its plane and can be dropped by name, tracks of other nets that can be laid again
/// with this one, or, where neither would do, what stays in the way whatever is laid again.
pub fn walled_ends(b: &Board, net: usize) -> Vec<String> {
    walled_ends_in(b, &drc::check(b), net)
}

/// [`walled_ends`] with the board's check at hand: for net after net on one board.
fn walled_ends_in(b: &Board, chk: &drc::Report, net: usize) -> Vec<String> {
    let mut out = Vec::new();
    use crate::room;
    let pads = b.abs_pads();
    // The width a track leaves a pad at: the class's, or a neck as wide as a pad narrower than
    // that (never narrower than the default track).
    let class_width = b.class_of(net).track_width;
    let walled = |x: &Board, part: usize, pad: usize| {
        let narrow = pads.iter().find(|ap| ap.part == part && ap.pad == pad).map_or(class_width, |ap| 2.0 * ap.shape.hx.min(ap.shape.hy));
        let width = class_width.min(narrow.max(b.rules.track_width));
        let ex = room::exits(x, part, pad, width, 0.5);
        (ex.iter().all(|e| e.blocked.is_some() || e.free < 1.5), ex)
    };
    // What ends the ways, as the exits name it.
    let ends = |ex: &[room::Exit]| -> Vec<String> { ex.iter().filter_map(|e| e.blocked.as_ref().map(|x| x.0.clone()).or(e.stop.clone())).collect() };
    let mut seen = Vec::new();
    for &(p, q, n) in chk.airwires.iter().filter(|w| w.2 == net).take(4) {
        for end in [p, q] {
            let Some(ap) = pads.iter().find(|ap| ap.net == n && ap.shape.sdf(end) <= 1e-6) else { continue };
            if seen.contains(&(ap.part, ap.pad)) {
                continue;
            }
            seen.push((ap.part, ap.pad));
            let (is, ex) = walled(b, ap.part, ap.pad);
            // A pad its own copper already leaves is not what holds the link, however close its
            // neighbours stand: the link goes on from that copper.
            let left_already = b.tracks.iter().any(|t| t.net == net && ap.holds_end(t, 1e-6));
            if !is || left_already {
                continue;
            }
            let part = &b.parts[ap.part];
            for l in room::exits_lines(b, &ex) {
                out.push(format!("    pad {}.{} {l}", part.refdes, part.pads[ap.pad].name));
            }
            // A part in the lane of this pad or of the pads right beside it: no routing makes
            // room where a part stands.
            for (r, of) in room::in_the_way(b, ap.part, ap.pad) {
                out.push(format!("    {r} stands in the way out of {}, where the pins' vias go: pcbcraft room BOARD {r} shows where else it fits, pcbcraft move puts it there", of.join(", ")));
            }
            let stops = ends(&ex);
            // A via of a net with a zone that joins nothing but the plane: the way down of a pad
            // that has since left the net, or a via that stitches the plane. It can go by name.
            let lone: Vec<usize> = (0..b.vias.len())
                .filter(|&i| {
                    let v = &b.vias[i];
                    !v.locked
                        && v.net != net
                        && b.zone_layers(v.net) != 0
                        && stops.contains(&format!("via {} at ({:.2}, {:.2})", b.net_name(v.net), v.pos.x, v.pos.y))
                        && crate::drc::joins_nothing(b, &pads, v)
                })
                .collect();
            // The tracks and vias of other nets that wall it in may move: laid again with this
            // net, they make room for it. A net with a zone is not laid anew for this: its vias
            // to the plane would go with it, and filling does not bring them back.
            let mut walls: Vec<String> = stops.iter().filter_map(|w| w.strip_prefix("track ").or_else(|| w.strip_prefix("via "))).filter_map(|w| w.rsplit_once(" at (").map(|x| x.0.to_string())).collect();
            walls.sort();
            walls.dedup();
            let (planes, walls): (Vec<String>, Vec<String>) = walls.into_iter().partition(|w| b.net_id(w).is_some_and(|n| b.zone_layers(n) != 0));
            // A net of many pads (a ground or supply carried by tracks) is not laid anew for one pad:
            // that would be most of the board again (issue #28). Its pieces in the way are named to
            // take up; the open links that leaves are joined after, round the pad.
            let pads_of = |n: usize| pads.iter().filter(|q| q.net == n).count();
            let (big, walls): (Vec<String>, Vec<String>) = walls.into_iter().partition(|w| b.net_id(w).is_some_and(|n| pads_of(n) >= BIG_WALL_PADS));
            let mut big_pieces: Vec<String> = Vec::new();
            for st in &stops {
                let (kind, rest) = if let Some(r) = st.strip_prefix("track ") { ('t', r) } else if let Some(r) = st.strip_prefix("via ") { ('v', r) } else { continue };
                let Some((w, at)) = rest.rsplit_once(" at (") else { continue };
                if !big.iter().any(|x| x == w) {
                    continue;
                }
                let Some(n) = b.net_id(w) else { continue };
                let xy: Vec<f64> = at.trim_end_matches(')').split(',').filter_map(|v| v.trim().parse().ok()).collect();
                if xy.len() != 2 {
                    continue;
                }
                let p = crate::geom::Pt::new(xy[0], xy[1]);
                let id = if kind == 't' {
                    b.tracks.iter().filter(|t| t.net == n && !t.locked).min_by(|x, y| crate::geom::dist_pt_seg(p, x.a, x.b).total_cmp(&crate::geom::dist_pt_seg(p, y.a, y.b))).filter(|t| crate::geom::dist_pt_seg(p, t.a, t.b) <= t.width / 2.0 + 0.02).map(|t| crate::copper::track_id(b, t))
                } else {
                    b.vias.iter().filter(|v| v.net == n && !v.locked && v.pos.dist(p) <= v.dia / 2.0 + 0.02).map(|v| crate::copper::via_id(b, v)).next()
                };
                if let Some(id) = id {
                    if !big_pieces.contains(&id) {
                        big_pieces.push(id);
                    }
                }
            }
            let big_line = (!big.is_empty()).then(|| {
                let names = big.join(", ");
                if big_pieces.is_empty() {
                    format!("    a wall is of {names}, a net of many pads: not to be laid anew for one pad (that is most of the board again). Its piece beside the pad: pcbcraft copper BOARD --at X,Y names it, --drop takes it up; then pcbcraft route BOARD --link open")
                } else {
                    format!("    a wall is of {names}, a net of many pads: not to be laid anew for one pad (that is most of the board again). Take its pieces beside the pad up and join what that leaves open round the pad: pcbcraft copper BOARD --drop {} -o …, then pcbcraft route BOARD --link open", big_pieces.join(","))
                }
            });
            let wall_ids: Vec<usize> = walls.iter().chain(big.iter()).filter_map(|w| b.net_id(w)).collect();
            // Would it be free without the lone vias? Without the tracks that can be laid again too?
            let mut bare = b.clone();
            let mut k = 0;
            bare.vias.retain(|_| {
                k += 1;
                !lone.contains(&(k - 1))
            });
            let free_without_vias = !lone.is_empty() && !walled(&bare, ap.part, ap.pad).0;
            bare.tracks.retain(|t| t.locked || !wall_ids.contains(&t.net));
            bare.vias.retain(|v| v.locked || !wall_ids.contains(&v.net));
            let left = walled(&bare, ap.part, ap.pad).1;
            // Shut: no way out at all, not even a short one.
            let shut = left.iter().all(|e| e.blocked.is_some());
            for &i in &lone {
                let v = &b.vias[i];
                out.push(format!("    via {} at ({:.2}, {:.2}) joins nothing but its plane (the way down of a pad that has left the net, or a stitching via): pcbcraft copper BOARD --drop {} takes it out of the way", b.net_name(v.net), v.pos.x, v.pos.y, crate::copper::via_id(b, v)));
            }
            let other_planes: Vec<&String> = planes.iter().filter(|w| lone.iter().all(|&i| b.net_name(b.vias[i].net) != w.as_str()) || stops.iter().any(|s| s.starts_with(&format!("track {w} at ")))).collect();
            if !other_planes.is_empty() && !free_without_vias {
                out.push(format!("    a wall is of {}, a net with a zone: not to be laid anew (its vias to the plane would go). Move that piece: pcbcraft copper BOARD --at X,Y names it, --drop or --move takes it out of the way", other_planes.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
            }
            let name = b.net_name(net);
            let anew: Vec<String> = std::iter::once(name.to_string()).chain(walls.iter().cloned()).map(|n| format!("--link {n}")).collect();
            if shut && walls.is_empty() && lone.is_empty() && big.is_empty() {
                out.push("    nothing of that is laid again by routing: a part in the way is moved (pcbcraft move), copper by hand (pcbcraft copper)".to_string());
            } else if shut {
                // Nothing that can be laid again frees it: what stays is named, and no routing
                // is advised that could not help.
                out.push(format!(
                    "    laying the tracks beside it again does not free it; what holds it then: {}. A part in the way is moved (pcbcraft move), copper by hand (pcbcraft copper)",
                    room::exits_lines(&bare, &left).join("; ")
                ));
            } else if free_without_vias {
                out.push(format!("    with that via gone the pad has a way out: pcbcraft route BOARD --link {name}"));
            } else if let Some(l) = big_line {
                out.push(l);
                if !walls.is_empty() {
                    out.push(format!("{FREE_IT}{} --anew (the other walls laid again with it)", anew.join(" ")));
                }
            } else if !walls.is_empty() && lone.is_empty() {
                out.push(format!("{FREE_IT}{} --anew (the walls laid again with it)", anew.join(" ")));
            } else if !walls.is_empty() {
                out.push(format!("    after the via: pcbcraft route BOARD --link {name}; if the pad stays open, the walls laid again with it: pcbcraft route BOARD {} --anew", anew.join(" ")));
            } else if !lone.is_empty() {
                out.push(format!("    after the via: pcbcraft route BOARD --link {name}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advice_does_not_ask_for_the_run_just_made() {
        let line = format!("{FREE_IT}--link /A --link /B --anew (the walls laid again with it)");
        // The walls were laid again with it already: something else is told.
        let told = laid_again_already(line.clone(), &["/A", "/B", "/C"]);
        assert!(told.contains("--link /A --learn 2"), "{told}");
        // A wall not in the run, or no --anew at all: the advice stays.
        assert_eq!(laid_again_already(line.clone(), &["/A"]), line);
        assert_eq!(laid_again_already(line.clone(), &[]), line);
        assert_eq!(laid_again_already("  failed     /A".into(), &["/A"]), "  failed     /A");
    }
}
