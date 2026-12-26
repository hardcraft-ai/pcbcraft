// SPDX-License-Identifier: Apache-2.0
//! What a routing run does to its copper before the board is written: pulled tight where the
//! board checks no worse for it, pieces KiCad would call dangling and vias that join nothing
//! taken up, ends that lead nowhere settled. Only the copper the run laid is touched.

use crate::board::Board;
use crate::drc;
use std::time::Instant;

/// Is the time up, where there is a limit?
pub fn over(until: Option<Instant>) -> bool {
    until.is_some_and(|u| Instant::now() >= u)
}

/// The nets the project holds to a length (its .kicad_dru beside the board): the tidying leaves
/// them as they are.
pub fn matched_nets(board: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(board.with_extension("kicad_dru")).map(|t| crate::classes::read_matches(&t).into_iter().flat_map(|m| m.nets).collect()).unwrap_or_default()
}

/// The tidying after a linking run (`route --link`, `--pair`, a corridor from the command line
/// or the app): the run's fences held while its copper is pulled tight, inside the corridor's
/// `walls` with the lanes held as laid where there are walls, then the vias in pads that FLUVA
/// planned and no path came to. `before`: the board as it came, without what the run took up
/// (`without`).
pub fn finish_run(b: &mut Board, before: &Board, done: &crate::link::Done, ask: &crate::link::Ask, walls: &[crate::board::Keepout], p: &crate::route::RouteParams, f: &Finish, say: &dyn Fn(String)) {
    let corners = p.router == crate::route::RouterKind::Free;
    // The fences of this run hold for the tidy too: pulled tight past them the new copper would
    // be drawn back through a strip held for a corridor or a box --avoid kept it out of.
    let fenced = b.keepouts.len();
    b.keepouts.extend(ask.fence.iter().filter(|k| k.no_tracks || k.no_vias).cloned());
    if walls.is_empty() {
        tighten_after(b, before, f, corners, say);
    } else {
        // Tidied up inside the corridor still, the lanes held as they were laid: pulled tight
        // without its walls the bundle would be drawn straight across the board.
        let mut held = came_with(before, &ask.nets);
        held.tracks.extend(ask.lanes.iter().filter(|l| b.tracks.iter().any(|t| t.key() == l.key())).cloned());
        let own = b.keepouts.len();
        b.keepouts.extend(walls.iter().cloned());
        tighten_after(b, &held, f, corners, say);
        b.keepouts.truncate(own);
    }
    b.keepouts.truncate(fenced);
    for l in crate::link::lay_kept(b, &done.kept, p) {
        say(l);
    }
}

/// What a run asked that bears on the tidying after it.
#[derive(Clone, Debug, Default)]
pub struct Finish {
    /// `--no-tighten`: the copper stays as routed.
    pub no_tighten: bool,
    /// The run laid at a width or gap of its own (`--width`, `--gap`): an impedance line, which
    /// pulling tight would undo.
    pub own_size: bool,
    /// The run laid a pair (`--pair`).
    pub pair: bool,
    /// Nets held to a length (the project's .kicad_dru): left as they are.
    pub matched: Vec<String>,
    /// When the tidying is to end: what it has not come to by then stays as routed. None: no limit.
    pub until: Option<Instant>,
}

/// After pulling tight (`tight`, from `routed`): the nets with an acute corner they had not get
/// their copper as routed, again until none has; false when the board then checks worse than as
/// routed (it is to be kept as routed).
fn keep_corners(tight: &mut Board, routed: &Board, say: &dyn Fn(String)) -> bool {
    let acute = |x: &Board| -> std::collections::BTreeSet<(usize, usize, i64, i64)> { drc::check(x).corners.iter().filter(|c| c.acute).map(|c| (c.net, c.layer, (c.at.x * 1e4).round() as i64, (c.at.y * 1e4).round() as i64)).collect() };
    let was = acute(routed);
    // Nets with an acute corner, or a track KiCad calls dangling, they had not as routed.
    let back = crate::free::give_back(tight, routed, true);
    if !back.is_empty() {
        say(format!("  as routed  {} net(s) keep their copper: pulled tight they had an acute corner or a track KiCad takes for dangling", back.len()));
    }
    let (r0, r1) = (drc::check(routed), drc::check(tight));
    acute(tight).is_subset(&was)
        && hard_faults(tight) <= hard_faults(routed)
        && r1.missing_links() <= r0.missing_links()
        && r1.count("dangling") <= r0.count("dangling")
        && drc::kicad_dangling(tight).len() <= drc::kicad_dangling(routed).len()
}

/// Faults that keep a board from being made: copper too near, at the edge, in a keep-out.
pub fn hard_faults(b: &Board) -> usize {
    drc::check(b).violations.iter().filter(|v| crate::drc::is_fault(v.kind)).count()
}

/// What `tighten` did, in a line.
pub fn tighten_line(rep: &crate::tighten::Report) -> String {
    let mut said: Vec<String> = Vec::new();
    for (n, one, many) in [(rep.cuts, "detour cut short", "detours cut short"), (rep.corners, "corner eased", "corners eased"), (rep.entries, "entry laid along its pad", "entries laid along their pads"), (rep.doubles + rep.twins, "piece that lay on another taken away", "pieces that lay on another taken away"), (rep.dead, "piece that ended in nothing taken up", "pieces that ended in nothing taken up")] {
        if n > 0 {
            said.push(format!("{n} {}", if n == 1 { one } else { many }));
        }
    }
    format!("{} net(s): {}; copper {:.1} → {:.1} mm", rep.nets, said.join(", "), rep.before_mm, rep.after_mm)
}

/// The board a run's tidying up is measured against: what the board came with and the run did not
/// take up. Of the nets laid again whole (`relaid`) only the locked copper stayed.
/// `before` without the copper given: what a run took up and laid again (`link::Done::taken_up`).
pub fn without(before: &Board, (tracks, vias): &(Vec<crate::board::Track>, Vec<crate::board::Via>)) -> Board {
    let gone: std::collections::HashSet<_> = tracks.iter().map(crate::board::Track::key).collect();
    let gone_vias: std::collections::HashSet<_> = vias.iter().map(crate::board::Via::key).collect();
    let mut c = before.clone();
    c.tracks.retain(|t| !gone.contains(&t.key()));
    c.vias.retain(|v| !gone_vias.contains(&v.key()));
    c
}

pub fn came_with(before: &Board, relaid: &[usize]) -> Board {
    let mut c = before.clone();
    c.tracks.retain(|t| t.locked || !relaid.contains(&t.net));
    c.vias.retain(|v| v.locked || !relaid.contains(&v.net));
    c
}

/// What was routed, pulled tight before it is written (`--no-tighten` leaves it as routed): only
/// when the board checks no worse for it, so it never costs anything. The halves of a pair and
/// the nets held to a length (the .kicad_dru beside the board) are left as they are: their
/// lengths and their gap are worked on by `pair` and `tune`, which pulling tight would undo; so is
/// a line laid at a width and gap of its own (an impedance line). Only the nets whose copper this
/// run changed are touched (`before` is the board as it was read): the rest stays as promised.
/// `corners`: the routing keeps every joint obtuse (the free router's): nets that come out of
/// the pulling with an acute corner they had not have their copper as routed.
pub fn tighten_after(b: &mut Board, before: &Board, f: &Finish, corners: bool, say: &dyn Fn(String)) {
    // Half the time for pulling tight at the most: what follows takes up loose ends.
    let now = Instant::now();
    let half = f.until.map(|u| now + u.saturating_duration_since(now) / 2);
    pull_tight(b, before, &Finish { until: half, ..f.clone() }, corners, say);
    if f.pair {
        return;
    }
    let n = drop_kicad_stubs(b, before, f.until);
    if n > 0 {
        say(format!("  stubs      {n} piece(s) KiCad would call dangling taken up: no link opened by it"));
    }
    let n = drc::drop_idle_vias(b, before, f.until);
    if n > 0 {
        say(format!("  vias       {n} via(s) that joined no two layers taken up: their copper goes on in its own layer"));
    }
    let (n, against) = drc::settle_ends_told(b, before, f.until);
    if n > 0 {
        say(format!("  ends       {n} track end(s) that ended in nothing taken up or led on to their net's copper"));
    }
    if over(f.until) {
        say("  time       up while loose ends were taken up: what was not come to stays as routed".to_string());
    }
    let left = drc::ends_left(b, before);
    if !left.is_empty() {
        // Each with why it is still there: what stood against settling its net, where that is
        // known, else what taking up the one piece would do.
        let some: Vec<String> = left
            .iter()
            .take(12)
            .map(|l| {
                let why = against.iter().find(|x| x.0 == l.net).map_or(l.why, |x| x.1.as_str());
                format!("{} ({:.3}, {:.3}) {}{}: {why}", b.net_name(l.net), l.at.x, l.at.y, b.layers[l.layer], if l.kicad_only { ", on its net's copper but not joined to it (KiCad's rule)" } else { "" })
            })
            .collect();
        say(format!("  ends left  {} track end(s) of this run still end in nothing: {}{}", left.len(), some.join("; "), if left.len() > 12 { " …" } else { "" }));
    }
}

/// The tracks KiCad's DRC calls dangling (`drc::kicad_dangling`) that this run laid: each taken
/// up where the board has no more open links without it, again while one goes (PCB-374). What
/// the board had before the run stays.
fn drop_kicad_stubs(b: &mut Board, before: &Board, until: Option<Instant>) -> usize {
    // Net by net on the net's own copper: whether a link opens and what dangles is the net's own
    // affair, and the whole board's check at each try took the most of the time on a large board.
    let mut nets: Vec<usize> = drc::kicad_dangling(b).into_iter().filter(|x| !b.tracks[x.0].locked).map(|x| b.tracks[x.0].net).collect();
    nets.sort_unstable();
    nets.dedup();
    let mut dropped = 0;
    let mut faults = None;
    for n in nets {
        if over(until) {
            return dropped;
        }
        let mut sub = drc::only_net(b, n);
        let k = drop_net_stubs(&mut sub, before, until);
        if k == 0 {
            continue;
        }
        let mut c = b.clone();
        c.tracks.retain(|t| t.net != n);
        c.tracks.append(&mut sub.tracks);
        let (now, was) = (hard_faults(&c), *faults.get_or_insert_with(|| hard_faults(b)));
        if now <= was {
            (*b, faults) = (c, Some(now));
            dropped += k;
        }
    }
    // A via taken off may leave a piece hanging, a piece taken off a via: round again until none.
    let vias = drop_lone_vias(b, before);
    if vias > 0 && dropped < 64 {
        return dropped + vias + drop_kicad_stubs(b, before, until);
    }
    dropped + vias
}

/// `drop_kicad_stubs` for the one net whose copper alone is on `b` (`drc::only_net`).
fn drop_net_stubs(b: &mut Board, before: &Board, until: Option<Instant>) -> usize {
    let old: std::collections::HashSet<_> = before.tracks.iter().map(crate::board::Track::key).collect();
    let mut dropped = 0;
    for _ in 0..8 {
        let open = drc::open_links(b);
        let hanging = drc::kicad_dangling(b).len();
        let mut tried: Vec<usize> = drc::kicad_dangling(b).into_iter().map(|x| x.0).filter(|&i| !b.tracks[i].locked && !old.contains(&b.tracks[i].key())).collect();
        tried.sort_unstable();
        tried.dedup();
        let mut gone = false;
        // From the last, so that the indices before it stay.
        for &i in tried.iter().rev() {
            if over(until) {
                return dropped;
            }
            let t = b.tracks.remove(i);
            if drc::open_links(b) > open || drc::kicad_dangling(b).len() > hanging {
                b.tracks.insert(i, t);
                // Needed for what touches it on the way: its hanging end drawn back to the
                // farthest copper of its net that meets it, ending on that copper's own end.
                if cut_back(b, i) {
                    dropped += 1;
                    gone = true;
                }
            } else {
                dropped += 1;
                gone = true;
            }
        }
        if !gone {
            break;
        }
    }
    dropped
}

/// A track KiCad calls dangling that cannot go, for copper of its net meets it on the way: its
/// hanging end drawn back to the end point of that copper farthest along it (a track's end, a
/// via), so that the two end in one point. Kept where no link opens and fewer tracks dangle.
fn cut_back(b: &mut Board, i: usize) -> bool {
    let hanging = drc::kicad_dangling(b);
    let Some(&(_, e)) = hanging.iter().find(|x| x.0 == i) else { return false };
    let t = b.tracks[i].clone();
    let (keep, end_a) = if t.a.dist(e) < 1e-6 { (t.b, true) } else { (t.a, false) };
    let len = keep.dist(e);
    if len < 1e-6 {
        return false;
    }
    let nl = b.layers.len();
    let along = |p: crate::geom::Pt| ((p.x - keep.x) * (e.x - keep.x) + (p.y - keep.y) * (e.y - keep.y)) / len;
    let mut ends: Vec<crate::geom::Pt> = b
        .tracks
        .iter()
        .enumerate()
        .filter(|&(j, u)| j != i && u.net == t.net && u.layer == t.layer)
        .flat_map(|(_, u)| [(u.a, u.width), (u.b, u.width)])
        .filter(|&(p, w)| crate::geom::dist_pt_seg(p, t.a, t.b) <= (t.width + w) / 2.0 + 1e-6)
        .map(|(p, _)| p)
        .collect();
    ends.extend(b.vias.iter().filter(|v| v.net == t.net && v.layer_mask(nl) & (1 << t.layer) != 0 && crate::geom::dist_pt_seg(v.pos, t.a, t.b) <= (t.width + v.dia) / 2.0 + 1e-6).map(|v| v.pos));
    let Some(to) = ends.into_iter().filter(|&p| along(p) > 1e-3 && along(p) < len - 1e-6).max_by(|p, q| along(*p).total_cmp(&along(*q))) else { return false };
    let open = drc::open_links(b);
    let faults = hard_faults(b);
    if end_a {
        b.tracks[i].a = to;
    } else {
        b.tracks[i].b = to;
    }
    if drc::open_links(b) > open || drc::kicad_dangling(b).len() >= hanging.len() || hard_faults(b) > faults {
        b.tracks[i] = t;
        return false;
    }
    true
}

/// Vias of this run that copper of their net meets on one layer or none (tracks ending on them,
/// pads under them, a zone of the net round them): KiCad calls them dangling. Such a via is left
/// when a piece it joined was taken away (`drop_kicad_stubs`); it goes, where no link opens.
fn drop_lone_vias(b: &mut Board, before: &Board) -> usize {
    let old: std::collections::HashSet<_> = before.vias.iter().map(crate::board::Via::key).collect();
    let nl = b.layers.len();
    let pads = b.abs_pads();
    let keepouts = b.abs_keepouts();
    let layers_met = |x: &Board, v: &crate::board::Via| -> usize {
        (0..nl)
            .filter(|&l| v.layer_mask(nl) & (1 << l) != 0)
            .filter(|&l| {
                x.tracks.iter().any(|t| t.net == v.net && t.layer == l && (t.a.dist(v.pos) <= v.dia / 2.0 + 1e-6 || t.b.dist(v.pos) <= v.dia / 2.0 + 1e-6))
                    || pads.iter().any(|q| q.net == v.net && q.layers & (1 << l) != 0 && q.shape.sdf(v.pos) <= 1e-6)
                    || x.zone_at(v.pos, l, &keepouts).is_some_and(|z| x.zones[z].net == v.net)
            })
            .count()
    };
    // A via in a pad of its net that is open stays: the way into a walled ball, kept by FLUVA for a
    // later run (GitHub #28).
    let open_nets: std::collections::HashSet<usize> = drc::check(b).airwires.iter().map(|w| w.2).collect();
    let kept_in_pad = |v: &crate::board::Via| open_nets.contains(&v.net) && pads.iter().any(|q| q.net == v.net && q.shape.sdf(v.pos) <= 1e-6);
    let lone: Vec<usize> = (0..b.vias.len()).filter(|&i| !b.vias[i].locked && !old.contains(&b.vias[i].key()) && layers_met(b, &b.vias[i]) < 2 && !kept_in_pad(&b.vias[i])).collect();
    let mut dropped = 0;
    for &i in lone.iter().rev() {
        // Only the via's own net can come apart by it.
        let open = drc::links_open(b, b.vias[i].net);
        let v = b.vias.remove(i);
        // Tracks that end on its ring, not in its middle, led on to the middle: the via joined
        // them there, on its one layer. The new copper lies inside the ring.
        let n0 = b.tracks.len();
        let leads: Vec<crate::board::Track> = b
            .tracks
            .iter()
            .filter(|t| t.net == v.net)
            .flat_map(|t| [(t.a, t), (t.b, t)])
            .filter(|(e, _)| e.dist(v.pos) <= v.dia / 2.0 + 1e-6 && e.dist(v.pos) > 1e-6)
            .map(|(e, t)| crate::board::Track { a: e, b: v.pos, ..t.clone() })
            .collect();
        b.tracks.extend(leads);
        if drc::links_open(b, v.net) > open {
            b.tracks.truncate(n0);
            b.vias.insert(i, v);
        } else {
            dropped += 1;
        }
    }
    dropped
}

fn pull_tight(b: &mut Board, before: &Board, f: &Finish, corners: bool, say: &dyn Fn(String)) {
    if f.no_tighten || b.tracks.is_empty() || f.own_size || f.pair {
        return;
    }
    let copper = |x: &Board, n: usize| {
        let mut v: Vec<String> = x.tracks.iter().filter(|t| t.net == n).map(|t| format!("{:.4},{:.4},{:.4},{:.4},{},{:.4}", t.a.x, t.a.y, t.b.x, t.b.y, t.layer, t.width)).collect();
        v.extend(x.vias.iter().filter(|v| v.net == n).map(|v| format!("v{:.4},{:.4}", v.pos.x, v.pos.y)));
        v.sort();
        v
    };
    let matched = &f.matched;
    let changed = |n: usize| before.net_id(&b.nets[n]).map(|m| copper(before, m) != copper(b, n)).unwrap_or(true);
    let nets: Vec<usize> = (1..b.nets.len()).filter(|&n| crate::classes::partner(&b.nets[n], &b.nets).is_none() && !matched.iter().any(|m| m == &b.nets[n]) && changed(n)).collect();
    if nets.is_empty() {
        return;
    }
    // What the board had before this run stays as it was: locked while it is pulled tight.
    let mut tight = b.clone();
    let held = tight.hold(&crate::board::Held::tracks(&before.tracks));
    let (rep, kept, _) = crate::tighten::tighten_kept(&mut tight, &nets, &["clearance", "edge", "keepout", "via_pad", "hole_to_hole", "dangling"], f.until);
    tight.release(&held);
    if rep.late > 0 {
        say(format!("  time       up: {} of {} net(s) not pulled tight (pcbcraft tighten BOARD goes on with them)", rep.late, nets.len()));
    }
    if kept.all {
        say("tighten    nothing kept: pulled tight, the board checked worse whichever nets were given back their copper (pcbcraft tighten BOARD NET... tries nets by name)".to_string());
        return;
    }
    if rep.nets == 0 {
        return;
    }
    if corners && !keep_corners(&mut tight, b, say) {
        say("tighten    nothing kept: pulled tight, the board had acute corners it had not, whichever nets were given back their copper".to_string());
        return;
    }
    if !corners {
        // VINKA too (PCB-374): a net that came out with a track KiCad calls dangling, which it had
        // not as routed, gets its copper as routed back.
        // Kept only where it brings no fault: the copper given back may lie where a neighbour
        // pulled tight has gone meanwhile. What stays is left to drop_kicad_stubs.
        let mut g = tight.clone();
        let back = crate::free::give_back(&mut g, b, false);
        if !back.is_empty() && hard_faults(&g) <= hard_faults(&tight) {
            tight = g;
            say(format!("  as routed  {} net(s) keep their copper: pulled tight they had a track KiCad takes for dangling", back.len()));
        }
    }
    *b = tight;
    say(format!("tighten    {} (--no-tighten leaves it as routed)", tighten_line(&rep)));
    if let Some(l) = given_back(b, &kept) {
        say(l);
    }
}

/// The nets that `tighten` gave their copper back, in a line; nothing when there were none.
pub fn given_back(b: &Board, kept: &crate::tighten::Kept) -> Option<String> {
    if kept.back.is_empty() || kept.all {
        return None;
    }
    let mut names: Vec<&str> = kept.back.iter().map(|&n| b.net_name(n)).collect();
    names.sort_unstable();
    let more = names.len().saturating_sub(12);
    Some(format!("  as it was  {} net(s) keep the copper they had: pulled tight they cost a link or a clearance ({}{})", names.len(), names.iter().take(12).copied().collect::<Vec<_>>().join(" "), if more > 0 { format!(" … {more} more") } else { String::new() }))
}
