// SPDX-License-Identifier: Apache-2.0
//! The sheet boxes of a sheet (the top sheet most often) laid out as a block diagram: the box
//! with the most links in the middle, the boxes it is joined to round it (right, left, below,
//! above, the most links first), the rest in the corners; all boxes one size, each a colour of
//! its own. A box's pins go to the side that faces the box they join, opposite each other at the
//! same height, so that each link is one straight wire. A net that goes anywhere else on the
//! sheet as well (a third box, a connector, a test point) is named on its wire, or on a short
//! wire out of the pin. What else stands on the sheet keeps its shape and moves below the boxes;
//! a part that was wired to a box gets its net's name on a short wire instead. The circuit is
//! compared before and after: when it is not the same, nothing is written.

use super::*;
use std::collections::BTreeMap;

pub struct BoxesOptions {
    /// The box in the middle; the one with the most links without.
    pub hub: Option<String>,
    /// Width and height of every box, mm; as the pins need, at least 60.96 × 50.8, without.
    pub size: Option<(f64, f64)>,
    pub colours: bool,
    /// Let a straight wire lose the name its net had on the sheet: the net is then named from
    /// inside a box (/EC/ADC_CS), and the board takes the new name with pcbcraft update.
    pub rename: bool,
    pub write: bool,
}

#[derive(Default)]
pub struct BoxesDone {
    pub hub: String,
    /// Each box and where it went: middle, right, left, below, above, or a corner.
    pub places: Vec<(String, String)>,
    /// Box to box: the two and how many nets join them.
    pub links: Vec<(String, String, usize)>,
    /// Nets named with a label where they leave a straight wire or a pin.
    pub named: Vec<String>,
    pub size: (f64, f64),
    pub said: Vec<String>,
    pub renamed: Vec<(String, String)>,
}

const PITCH: f64 = 2.54;
/// Items of the sheet that touch, and the box round them.
type Group = (Vec<usize>, [f64; 4]);
const SIDES: [&str; 4] = ["right", "left", "below", "above"];
const COLOURS: [(u8, u8, u8); 8] = [(187, 222, 251), (255, 224, 178), (200, 230, 201), (248, 200, 220), (255, 245, 190), (225, 210, 240), (200, 235, 235), (240, 220, 200)];

fn opposite(s: &str) -> &'static str {
    match s {
        "right" => "left",
        "left" => "right",
        "below" => "above",
        _ => "below",
    }
}

/// The way out of a box on a side, as a unit step.
fn out_of(s: &str) -> (f64, f64) {
    match s {
        "right" => (1.0, 0.0),
        "left" => (-1.0, 0.0),
        "below" => (0.0, 1.0),
        _ => (0.0, -1.0),
    }
}

fn up_grid(v: f64) -> f64 {
    (v / PITCH - 1e-6).ceil() * PITCH
}

fn find_up(up: &mut [usize], mut i: usize) -> usize {
    while up[i] != i {
        up[i] = up[up[i]];
        i = up[i];
    }
    i
}

/// One box on the sheet: its name, and its pins with their nets.
struct BoxAt {
    name: String,
    pins: Vec<(String, usize)>,
}

pub fn lay_out_boxes(file: &Path, sheet: Option<&str>, o: &BoxesOptions) -> Result<BoxesDone, String> {
    let mut doc = open(file, sheet)?;
    let root_file = doc.sch.root.clone();
    let before = crate::same::of_schematic(&doc.sch);
    let here_path = doc.paths[0].clone();
    let this = doc.sch.sheets.iter().position(|s| s.path == here_path).ok_or("the sheet is not in the schematic")?;
    let here = doc.sch.sheets[this].clone();
    let items = doc.root.items().to_vec();

    // The boxes, by their items, with their pins' nets as the schematic has them.
    let mut boxes: Vec<BoxAt> = Vec::new();
    for it in items.iter().filter(|it| it.head() == "sheet") {
        let name = it.children("property").find(|p| p.text(1) == Some("Sheetname")).and_then(|p| p.text(2)).unwrap_or("").to_string();
        let sb = here.boxes.iter().find(|b| b.name == name);
        let pins = it
            .children("pin")
            .map(|p| {
                let pn = p.text(1).unwrap_or("").to_string();
                let net = sb.and_then(|b| b.pins.iter().find(|q| q.0 == pn)).map(|q| q.3).unwrap_or(0);
                (pn, net)
            })
            .collect();
        boxes.push(BoxAt { name, pins });
    }
    if boxes.len() < 2 {
        return Err(format!("the sheet has {} sheet box(es): a layout of boxes needs two or more", boxes.len()));
    }
    let n = boxes.len();
    let shared = |a: &BoxAt, b: &BoxAt| -> Vec<usize> {
        let mut v: Vec<usize> = a.pins.iter().map(|p| p.1).filter(|&x| x != 0 && b.pins.iter().any(|q| q.1 == x)).collect();
        v.sort();
        v.dedup();
        v
    };
    let mut w = vec![vec![0usize; n]; n];
    let mut links = Vec::new();
    for a in 0..n {
        for b in a + 1..n {
            let s = shared(&boxes[a], &boxes[b]).len();
            w[a][b] = s;
            w[b][a] = s;
            if s > 0 {
                links.push((boxes[a].name.clone(), boxes[b].name.clone(), s));
            }
        }
    }

    // The middle and what goes round it.
    let hub = match &o.hub {
        Some(h) => boxes.iter().position(|b| &b.name == h).ok_or_else(|| format!("{h}: no such box; {}", boxes.iter().map(|b| b.name.as_str()).collect::<Vec<_>>().join(", ")))?,
        None => (0..n).max_by_key(|&i| (w[i].iter().sum::<usize>(), boxes[i].pins.len(), std::cmp::Reverse(i))).unwrap_or(0),
    };
    let mut round: Vec<usize> = (0..n).filter(|&i| i != hub && w[hub][i] > 0).collect();
    round.sort_by_key(|&i| (std::cmp::Reverse(w[hub][i]), i));
    let mut side_of: Vec<Option<&'static str>> = vec![None; n];
    for (k, &i) in round.iter().take(4).enumerate() {
        side_of[i] = Some(SIDES[k]);
    }
    // Grid cells: the middle is (1, 1).
    let corners = [(2usize, 2usize), (0, 2), (2, 0), (0, 0)];
    let mut cell: Vec<(usize, usize)> = vec![(1, 1); n];
    let mut place_name: Vec<String> = vec!["middle".into(); n];
    let mut free_corner = corners.iter();
    let mut extra_row = 3usize;
    let mut extra_col = 0usize;
    for i in (0..n).filter(|&i| i != hub) {
        match side_of[i] {
            Some(s) => {
                cell[i] = match s {
                    "right" => (2, 1),
                    "left" => (0, 1),
                    "below" => (1, 2),
                    _ => (1, 0),
                };
                place_name[i] = s.to_string();
            }
            None => match free_corner.next() {
                Some(&c) => {
                    cell[i] = c;
                    place_name[i] = "corner".into();
                }
                None => {
                    cell[i] = (extra_col, extra_row);
                    place_name[i] = "below the rest".into();
                    extra_col += 1;
                    if extra_col == 3 {
                        extra_col = 0;
                        extra_row += 1;
                    }
                }
            },
        }
    }

    // Each box's pins, side by side: what faces a neighbour first, in one order on both sides.
    let mut sides: Vec<BTreeMap<&'static str, Vec<String>>> = vec![BTreeMap::new(); n];
    let mut facing: Vec<(usize, String, usize, String, usize)> = Vec::new(); // hub, its pin, neighbour, its pin, net
    let mut placed_pin: Vec<HashSet<String>> = vec![HashSet::new(); n];
    for &i in round.iter().take(4) {
        let s = side_of[i].unwrap();
        let nets = shared(&boxes[hub], &boxes[i]);
        let mut pairs: Vec<(String, String, usize)> = Vec::new();
        for net in nets {
            let a = boxes[hub].pins.iter().find(|p| p.1 == net && !placed_pin[hub].contains(&p.0)).map(|p| p.0.clone());
            let b = boxes[i].pins.iter().find(|p| p.1 == net && !placed_pin[i].contains(&p.0)).map(|p| p.0.clone());
            if let (Some(a), Some(b)) = (a, b) {
                placed_pin[hub].insert(a.clone());
                placed_pin[i].insert(b.clone());
                pairs.push((a, b, net));
            }
        }
        pairs.sort_by(|x, y| x.0.cmp(&y.0));
        for (a, b, net) in pairs {
            sides[hub].entry(s).or_default().push(a.clone());
            sides[i].entry(opposite(s)).or_default().push(b.clone());
            facing.push((hub, a, i, b, net));
        }
    }
    // The other pins: a box round the middle puts them on its far side, the middle and the
    // corners on their emptiest sides.
    for i in 0..n {
        let mut rest: Vec<String> = boxes[i].pins.iter().map(|p| p.0.clone()).filter(|p| !placed_pin[i].contains(p)).collect();
        rest.sort();
        for p in rest {
            let s = match side_of[i] {
                Some(s) if i != hub => s,
                _ => {
                    let empty = |s: &&str| sides[i].get(*s).map_or(0, |v| v.len());
                    let open: Vec<&'static str> = if i == hub { SIDES.iter().copied().filter(|s| !round.iter().take(4).any(|&r| side_of[r] == Some(*s))).collect() } else { vec!["right", "left"] };
                    let pool: Vec<&'static str> = if open.is_empty() { SIDES.to_vec() } else { open };
                    *pool.iter().min_by_key(|s| empty(s)).unwrap()
                }
            };
            sides[i].entry(s).or_default().push(p);
        }
    }

    // One size for all: the default, or what the most crowded side needs.
    let most = |vert: bool| sides.iter().flat_map(|m| m.iter()).filter(|(s, _)| (**s == "left" || **s == "right") == vert).map(|(_, v)| v.len()).max().unwrap_or(0) as f64;
    let longest = boxes.iter().flat_map(|b| b.pins.iter()).map(|p| p.0.chars().count()).max().unwrap_or(4) as f64;
    let (bw, bh) = match o.size {
        Some((x, y)) => (up_grid(x), up_grid(y)),
        None => (up_grid(60.96f64.max((most(false) + 4.0) * PITCH).max(2.0 * longest * 1.0 + 10.16)), up_grid(50.8f64.max((most(true) + 4.0) * PITCH))),
    };
    for (i, m) in sides.iter().enumerate() {
        for (s, v) in m {
            let room = if *s == "left" || *s == "right" { bh } else { bw };
            if (v.len() + 1) as f64 * PITCH > room {
                return Err(format!("{}: {} pins on its {s} side do not fit a box {} × {} mm: --size W,H", boxes[i].name, v.len(), fmt(bw), fmt(bh)));
            }
        }
    }
    // Between boxes: room for a name along a wire.
    // The name starts two steps out of the middle's pin and needs a step to spare at its end.
    let gap = up_grid((longest * 1.27 * 0.85 + 3.0 * PITCH).max(20.32));
    let x0 = 25.4;
    let y0 = 25.4;
    let origin = |c: (usize, usize)| (x0 + c.0 as f64 * (bw + gap), y0 + c.1 as f64 * (bh + gap));

    // Where each pin goes: a block in the middle of its side, on the grid.
    let mut pin_at: HashMap<(usize, String), (f64, f64, &'static str)> = HashMap::new();
    for i in 0..n {
        let (bx, by) = origin(cell[i]);
        for (s, v) in &sides[i] {
            let len = if *s == "left" || *s == "right" { bh } else { bw };
            // The facing side of a neighbour takes the middle's places, so that they meet.
            let count = if i != hub && side_of[i].map(opposite) == Some(*s) { sides[hub].get(side_of[i].unwrap()).map_or(v.len(), |h| h.len()) } else { v.len() };
            let start = ((len - (count as f64 - 1.0) * PITCH) / 2.0 / PITCH).floor() * PITCH;
            for (k, p) in v.iter().enumerate() {
                let along = start + k as f64 * PITCH;
                let at = match *s {
                    "right" => (bx + bw, by + along),
                    "left" => (bx, by + along),
                    "below" => (bx + along, by + bh),
                    _ => (bx + along, by),
                };
                pin_at.insert((i, p.clone()), (at.0, at.1, *s));
            }
        }
    }

    // Everything joined at points, so that what is wired to a box pin is known.
    let placed = doc.placed();
    #[derive(Clone, Copy, PartialEq)]
    enum Node {
        Pin(usize, usize),
        Item(usize),
        BoxPin,
    }
    let mut nodes: Vec<(Node, Vec<(f64, f64)>)> = Vec::new();
    for (i, p) in placed.iter().enumerate() {
        for (j, q) in p.pins.iter().enumerate() {
            nodes.push((Node::Pin(i, j), vec![(q.x, q.y)]));
        }
    }
    let mut wire_nodes: Vec<(usize, Vec<(f64, f64)>)> = Vec::new();
    for (i, it) in items.iter().enumerate() {
        match it.head() {
            "wire" => {
                wire_nodes.push((nodes.len(), wire_pts(it)));
                nodes.push((Node::Item(i), wire_pts(it)));
            }
            "junction" | "label" | "global_label" | "hierarchical_label" | "no_connect" => {
                let (x, y, _) = at3(it);
                nodes.push((Node::Item(i), vec![(x, y)]));
            }
            "sheet" => {
                for p in it.children("pin") {
                    let (x, y, _) = at3(p);
                    nodes.push((Node::BoxPin, vec![(x, y)]));
                }
            }
            _ => {}
        }
    }
    let mut up: Vec<usize> = (0..nodes.len()).collect();
    let mut at_point: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (ni, (_, pts)) in nodes.iter().enumerate() {
        for p in pts {
            at_point.entry(k(p.0, p.1)).or_default().push(ni);
        }
    }
    for ns in at_point.values() {
        for w2 in ns.windows(2) {
            let (a, b) = (find_up(&mut up, w2[0]), find_up(&mut up, w2[1]));
            up[a] = b;
        }
    }
    for (wn, pts) in &wire_nodes {
        for seg in pts.windows(2) {
            for (key, ns) in &at_point {
                let p = (key.0 as f64 / 100.0, key.1 as f64 / 100.0);
                if on_segment(p, seg[0], seg[1]) {
                    for nn in ns {
                        let (a, b) = (find_up(&mut up, *nn), find_up(&mut up, *wn));
                        up[a] = b;
                    }
                }
            }
        }
    }
    // The islands that hold a box pin: their wires, dots and local labels go; the pins of parts
    // and the ports on them get their net's name instead.
    let mut with_box: HashSet<usize> = HashSet::new();
    for ni in 0..nodes.len() {
        if nodes[ni].0 == Node::BoxPin {
            with_box.insert(find_up(&mut up, ni));
        }
    }
    let mut gone: HashSet<usize> = HashSet::new();
    let mut anchored: Vec<Node> = Vec::new();
    for ni in 0..nodes.len() {
        if !with_box.contains(&find_up(&mut up, ni)) {
            continue;
        }
        match nodes[ni].0 {
            Node::Item(i) if matches!(items[i].head(), "wire" | "junction" | "label") => {
                gone.insert(i);
            }
            Node::BoxPin => {}
            other => anchored.push(other),
        }
    }

    // The net at each point of the sheet, for naming.
    let mut net_at: HashMap<(i64, i64), usize> = HashMap::new();
    for y in &here.symbols {
        for q in y.pins.iter().filter(|q| q.net != 0) {
            net_at.insert(k(q.x, q.y), q.net);
        }
    }
    for l in here.labels.iter().filter(|l| l.net != 0) {
        net_at.insert(k(l.x, l.y), l.net);
    }
    // A name for each net of a box: a label of it on this sheet, a power symbol's, else a pin's.
    let mut taken: HashSet<String> = doc.sch.nets.iter().map(|x| x.rsplit('/').next().unwrap_or("").to_string()).collect();
    let mut name_of: HashMap<usize, String> = HashMap::new();
    for l in here.labels.iter().filter(|l| l.net != 0) {
        name_of.entry(l.net).or_insert_with(|| l.text.clone());
    }
    for y in here.symbols.iter().filter(|y| y.power) {
        for q in y.pins.iter().filter(|q| q.net != 0 && q.kind == "power_in") {
            name_of.entry(q.net).or_insert_with(|| y.value.clone());
        }
    }
    for b in &boxes {
        for (pn, net) in &b.pins {
            if *net != 0 && !name_of.contains_key(net) {
                let mut nm = pn.clone();
                let mut c = 2;
                while taken.contains(&nm) {
                    nm = format!("{pn}_{c}");
                    c += 1;
                }
                taken.insert(nm.clone());
                name_of.insert(*net, nm);
            }
        }
    }
    // Which nets need a name: more than the two ends of one straight wire on this sheet.
    let mut members: HashMap<usize, usize> = HashMap::new();
    for b in &boxes {
        for (_, net) in b.pins.iter().filter(|p| p.1 != 0) {
            *members.entry(*net).or_default() += 1;
        }
    }
    for y in &here.symbols {
        for q in y.pins.iter().filter(|q| q.net != 0) {
            *members.entry(q.net).or_default() += 1;
        }
    }
    for l in here.labels.iter().filter(|l| l.net != 0) {
        // A label that goes with the wires is not one more member.
        let gone_label = items.iter().enumerate().any(|(i, it)| gone.contains(&i) && it.head() == "label" && k(at3(it).0, at3(it).1) == k(l.x, l.y));
        if !gone_label {
            *members.entry(l.net).or_default() += 1;
        }
    }
    let straight: HashSet<usize> = facing.iter().map(|f| f.4).collect();
    // A net named on this sheet keeps its name (net classes and the board go by it).
    let had_name: HashSet<usize> = here.labels.iter().filter(|l| l.net != 0 && l.kind == "local").map(|l| l.net).collect();
    let keep = !o.rename;
    let needs_name = |net: usize| -> bool { members.get(&net).copied().unwrap_or(0) > if straight.contains(&net) { 2 } else { 1 } || keep && had_name.contains(&net) };

    // The page as it will be: what goes, the rest moved below the boxes, the boxes made anew.
    let rows = cell.iter().map(|c| c.1).max().unwrap_or(2) + 1;
    let below = y0 + rows as f64 * (bh + gap);
    // What else is on the sheet, in groups that touch (a part with its wires and names, a
    // text), packed in rows below the boxes in the order they stood, top to bottom.
    let mut boxes_of: Vec<(usize, [f64; 4])> = Vec::new();
    for (i, it) in items.iter().enumerate() {
        if gone.contains(&i) || it.head() == "sheet" || layout::NOT_DRAWN.contains(&it.head()) || i == 0 {
            continue;
        }
        if let Some(r) = item_box(it, i, &placed) {
            boxes_of.push((i, r));
        }
    }
    let m = boxes_of.len();
    let mut grp: Vec<usize> = (0..m).collect();
    for a in 0..m {
        for b in a + 1..m {
            let (ra, rb) = (boxes_of[a].1, boxes_of[b].1);
            if ra[0] - 1.27 <= rb[2] && rb[0] - 1.27 <= ra[2] && ra[1] - 1.27 <= rb[3] && rb[1] - 1.27 <= ra[3] {
                let (x, y) = (find_up(&mut grp, a), find_up(&mut grp, b));
                grp[x] = y;
            }
        }
    }
    let mut groups: BTreeMap<usize, (Vec<usize>, [f64; 4])> = BTreeMap::new();
    for a in 0..m {
        let g = find_up(&mut grp, a);
        let e = groups.entry(g).or_insert((Vec::new(), [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY]));
        e.0.push(boxes_of[a].0);
        let r = boxes_of[a].1;
        e.1 = [e.1[0].min(r[0]), e.1[1].min(r[1]), e.1[2].max(r[2]), e.1[3].max(r[3])];
    }
    let mut groups: Vec<(Vec<usize>, [f64; 4])> = groups.into_values().collect();
    // Reading order: rows of groups whose tops are near each other, top to bottom, each row
    // left to right. Rows go by the tops themselves, not by fixed bands, so a sheet already
    // packed comes out in the same order and the same places when laid out again.
    groups.sort_by(|a, b| a.1[1].total_cmp(&b.1[1]).then(a.1[0].total_cmp(&b.1[0])));
    let mut row_of = vec![0i64; groups.len()];
    let mut top = f64::NEG_INFINITY;
    for (n, g) in groups.iter().enumerate() {
        if g.1[1] > top + 2.0 * PITCH {
            top = g.1[1];
        }
        row_of[n] = (top * 1000.0).round() as i64;
    }
    let mut keyed: Vec<(i64, Group)> = row_of.into_iter().zip(groups).collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1 .1[0].total_cmp(&b.1 .1[0])));
    let groups: Vec<(Vec<usize>, [f64; 4])> = keyed.into_iter().map(|k| k.1).collect();
    // Below the boxes, in rows as wide as they are, or right of them, in rows no higher than
    // they are: whichever fits the smaller paper.
    let cols = cell.iter().map(|c| c.0).max().unwrap_or(2) + 1;
    let grid_w = cols as f64 * (bw + gap) - gap;
    let grid_h = below - gap - y0;
    let pack = |sx: f64, sy: f64, row_width: f64| -> (HashMap<usize, (f64, f64)>, f64, f64) {
        let mut shift: HashMap<usize, (f64, f64)> = HashMap::new();
        let (mut cx, mut cy, mut row_h, mut wide) = (sx, sy, 0.0f64, 0.0f64);
        for (members, r) in &groups {
            let (w, h) = (r[2] - r[0], r[3] - r[1]);
            if cx > sx && cx + w > sx + row_width {
                cx = sx;
                cy += row_h + 3.0 * PITCH;
                row_h = 0.0;
            }
            let d = (((cx - r[0]) / PITCH).round() * PITCH, ((cy - r[1]) / PITCH).round() * PITCH);
            for &i in members {
                shift.insert(i, d);
            }
            cx += w + 3.0 * PITCH;
            wide = wide.max(cx - 3.0 * PITCH - sx);
            row_h = row_h.max(h);
        }
        (shift, wide, cy + row_h - sy)
    };
    let widest = groups.iter().map(|g| g.1[2] - g.1[0]).fold(0.0, f64::max);
    let (under, uw, uh) = pack(x0, below, grid_w.max(widest));
    let mut best = (under, grid_w.max(uw), grid_h + gap + uh);
    if !groups.is_empty() {
        let mut width = widest;
        loop {
            let (side, sw, sh) = pack(x0 + grid_w + gap, y0, width);
            if sh <= grid_h || width > 2.0 * grid_w {
                let size = (grid_w + gap + sw, grid_h.max(sh));
                if layout::paper_for(size) < layout::paper_for((best.1, best.2)) || layout::paper_for(size) == layout::paper_for((best.1, best.2)) && size.0 * size.1 < best.1 * best.2 {
                    best = (side, size.0, size.1);
                }
                break;
            }
            width += 25.4;
        }
    }
    let shift_of = best.0;

    let mut said = Vec::new();
    {
        let v = doc.root.items_mut().ok_or("the sheet is empty")?;
        let mut keep: Vec<Sx> = Vec::new();
        for (i, it) in v.drain(..).enumerate() {
            if gone.contains(&i) {
                continue;
            }
            let mut it = it;
            if let Some(&(dx, dy)) = shift_of.get(&i) {
                layout::shift(&mut it, dx, dy);
            }
            keep.push(it);
        }
        *v = keep;
    }
    // The items moved: indices changed. The boxes, found again by name.
    for (bi, b) in boxes.iter().enumerate() {
        let (bx, by) = origin(cell[bi]);
        let colour = COLOURS[if bi == hub { 0 } else { 1 + (bi - usize::from(bi > hub)) % (COLOURS.len() - 1) }];
        let v = doc.root.items_mut().unwrap();
        let Some(it) = v.iter_mut().find(|it| it.head() == "sheet" && it.children("property").any(|p| p.text(1) == Some("Sheetname") && p.text(2) == Some(b.name.as_str()))) else { continue };
        let Some(parts) = it.items_mut() else { continue };
        if o.colours && !parts.iter().any(|x| x.head() == "fill") {
            let at = parts.iter().position(|x| x.head() == "size").map_or(parts.len(), |n| n + 1);
            parts.insert(at, Sx::list("fill", vec![]));
        }
        for x in parts.iter_mut() {
            match x.head() {
                "at" => *x = Sx::list("at", vec![Sx::num(bx), Sx::num(by)]),
                "size" => *x = Sx::list("size", vec![Sx::num(bw), Sx::num(bh)]),
                "fill" if o.colours => *x = Sx::list("fill", vec![Sx::list("color", vec![Sx::num(colour.0 as f64), Sx::num(colour.1 as f64), Sx::num(colour.2 as f64), Sx::num(1.0)])]),
                "property" => {
                    let which = x.text(1).unwrap_or("").to_string();
                    let (py, just) = if which == "Sheetname" { (by - 0.7116, ["left", "bottom"]) } else { (by + bh + 0.5846, ["left", "top"]) };
                    if let Some(pv) = x.items_mut() {
                        for y in pv.iter_mut() {
                            if y.head() == "at" {
                                *y = Sx::list("at", vec![Sx::num(bx), Sx::num((py * 10000.0).round() / 10000.0), Sx::num(0.0)]);
                            }
                            if y.head() == "effects" {
                                if let Some(ev) = y.items_mut() {
                                    ev.retain(|e| e.head() != "justify");
                                    ev.push(Sx::list("justify", just.iter().map(|j| Sx::atom(*j)).collect()));
                                }
                            }
                        }
                    }
                }
                "pin" => {
                    let pn = x.text(1).unwrap_or("").to_string();
                    if let Some(&(px, py, s)) = pin_at.get(&(bi, pn)) {
                        let (angle, just) = match s {
                            "right" => (0.0, "right"),
                            "left" => (180.0, "left"),
                            "below" => (270.0, "left"),
                            _ => (90.0, "right"),
                        };
                        if let Some(pv) = x.items_mut() {
                            for y in pv.iter_mut() {
                                if y.head() == "at" {
                                    *y = Sx::list("at", vec![Sx::num(px), Sx::num(py), Sx::num(angle)]);
                                }
                                if y.head() == "effects" {
                                    if let Some(ev) = y.items_mut() {
                                        ev.retain(|e| e.head() != "justify");
                                        ev.push(Sx::list("justify", vec![Sx::atom(just)]));
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // The straight wires, a name on those that go on elsewhere; a short wire and a name out of
    // every other pin whose net goes on.
    let mut named: Vec<String> = Vec::new();
    let mut adds: Vec<Sx> = Vec::new();
    for (h, hp, nb, np, net) in &facing {
        let a = pin_at[&(*h, hp.clone())];
        let b = pin_at[&(*nb, np.clone())];
        adds.push(doc.wire((a.0, a.1), (b.0, b.1)));
        if needs_name(*net) {
            let nm = name_of[net].clone();
            // Along the wire, a little way out of the middle's pin.
            let d = out_of(a.2);
            let e = (a.0 + d.0 * 2.0 * PITCH, a.1 + d.1 * 2.0 * PITCH);
            adds.push(along(&mut doc, &nm, e, d));
            named.push(nm);
        }
    }
    let facing_pins: HashSet<(usize, String)> = facing.iter().flat_map(|f| [(f.0, f.1.clone()), (f.2, f.3.clone())]).collect();
    for (bi, b) in boxes.iter().enumerate() {
        for (pn, net) in &b.pins {
            if *net == 0 || facing_pins.contains(&(bi, pn.clone())) || !needs_name(*net) {
                continue;
            }
            let Some(&(px, py, s)) = pin_at.get(&(bi, pn.clone())) else { continue };
            let d = out_of(s);
            let e = (px + d.0 * 2.0 * PITCH, py + d.1 * 2.0 * PITCH);
            adds.push(doc.wire((px, py), e));
            let nm = name_of[net].clone();
            adds.push(along(&mut doc, &nm, e, d));
            named.push(nm);
        }
    }
    for it in adds {
        doc.push(it);
    }
    doc.settle()?;
    // What was wired to a box and stays: a part's pin gets its net's name on a stub.
    let now = doc.placed();
    for node in &anchored {
        if let Node::Pin(i, j) = node {
            let was = &placed[*i];
            let q0 = &was.pins[*j];
            let Some(net) = net_at.get(&k(q0.x, q0.y)).copied() else { continue };
            let Some(nm) = name_of.get(&net).cloned() else { continue };
            let Some(p) = now.iter().find(|p| p.reference == was.reference && p.unit == was.unit && p.lib_id == was.lib_id) else { continue };
            let Some(q) = p.pins.iter().find(|q| q.number == q0.number).cloned() else { continue };
            doc.label_at_stub(p, &q, &nm)?;
            doc.settle()?;
            named.push(nm);
        }
    }
    named.sort();
    named.dedup();
    // A free text named as a box is that sheet's heading from before it was a sheet: it goes
    // onto its sheet. Another that stands by no part here is said (PCB-432).
    let mut headings: Vec<(Sx, String)> = Vec::new();
    {
        let names: Vec<String> = boxes.iter().map(|b| b.name.clone()).collect();
        let v = doc.root.items_mut().ok_or("the sheet is empty")?;
        let mut i = 0;
        while i < v.len() {
            if v[i].head() == "text" {
                let w = v[i].text(1).unwrap_or("").lines().next().unwrap_or("").trim().to_lowercase();
                if let Some(b) = names.iter().find(|b| b.to_lowercase() == w) {
                    headings.push((v.remove(i), b.clone()));
                    continue;
                }
            }
            i += 1;
        }
    }
    for (it, b) in &headings {
        said.push(format!("text       \"{}\" {} onto its sheet {b}", it.text(1).unwrap_or("").replace('\n', "\\n"), if o.write { "moved" } else { "would go" }));
    }
    let parts: Vec<[f64; 4]> = doc.placed().iter().filter(|p| !p.power).map(|p| p.bbox).collect();
    for it in doc.items().iter().filter(|it| it.head() == "text") {
        let (x, y, _) = at3(it);
        let by = parts.iter().any(|r| x > r[0] - 10.16 && x < r[2] + 10.16 && y > r[1] - 10.16 && y < r[3] + 10.16);
        if !by {
            let t = it.text(1).unwrap_or("").replace('\n', "\\n");
            said.push(format!("text       \"{t}\" stands by no part here: pcbcraft schematic text {} \"{t}\" --to SHEET, or --remove", file.display()));
        }
    }
    said.append(&mut doc.said);

    let mut done = BoxesDone {
        hub: boxes[hub].name.clone(),
        places: boxes.iter().enumerate().map(|(i, b)| (b.name.clone(), place_name[i].clone())).collect(),
        links,
        named,
        size: (bw, bh),
        said,
        renamed: Vec::new(),
    };
    let after = schematic::load_over(&root_file, false, Some((&doc.file, &doc.written())))?;
    let diff = crate::same::compare(&before, &crate::same::of_schematic(&after));
    if !diff.same(false) {
        let lines = crate::same::lines(&diff, false).into_iter().filter(|l| !l.starts_with("name")).collect::<Vec<_>>().join("; ");
        return Err(format!("the circuit would not be the same, so nothing was written: {lines}"));
    }
    done.renamed = diff.renamed;
    if o.write {
        doc.save()?;
        for (it, b) in headings {
            let full: Vec<String> = here.names.iter().cloned().chain(std::iter::once(b)).collect();
            let mut t = open(file, Some(&full.join("/")))?;
            t.push_item(it);
            t.save()?;
        }
        // The smallest paper the drawing fits, the drawing in its middle.
        layout::layout(file, sheet, None, false, 127.0, true)?;
    }
    Ok(done)
}

/// A local label that reads along its wire, the way out of the pin it starts from.
fn along(doc: &mut Doc, name: &str, e: (f64, f64), d: (f64, f64)) -> Sx {
    let (angle, just): (f64, [&str; 2]) = match way(d) {
        "right" => (0.0, ["left", "bottom"]),
        "left" => (180.0, ["right", "bottom"]),
        "up" => (90.0, ["left", "bottom"]),
        _ => (270.0, ["right", "bottom"]),
    };
    let u = doc.uuid();
    Sx::list("label", vec![Sx::str(name), at(e.0, e.1, angle), Sx::list("fields_autoplaced", vec![Sx::atom("yes")]), effects(&just, false), u])
}

/// The box an item of the sheet takes, roughly: a symbol by its drawing, a text or a label by
/// its letters.
fn item_box(it: &Sx, i: usize, placed: &[Placed]) -> Option<[f64; 4]> {
    let grow = |pts: &[(f64, f64)]| -> Option<[f64; 4]> {
        if pts.is_empty() {
            return None;
        }
        Some(pts.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]))
    };
    match it.head() {
        "symbol" => placed.iter().find(|p| p.item == i).map(|p| p.bbox),
        "wire" | "bus" => grow(&wire_pts(it)),
        "junction" | "no_connect" | "bus_entry" => {
            let (x, y, _) = at3(it);
            Some([x - 0.5, y - 0.5, x + 0.5, y + 0.5])
        }
        "label" | "global_label" | "hierarchical_label" | "text" => {
            let (x, y, a) = at3(it);
            let size = it.child("effects").and_then(|e| e.child("font")).and_then(|f| f.child("size")).and_then(|s| s.f64(1)).unwrap_or(1.27);
            let len = it.text(1).map(|t| t.lines().map(|l| l.chars().count()).max().unwrap_or(0)).unwrap_or(0) as f64 * size * 0.85 + 0.5 * size;
            let tall = it.text(1).map(|t| t.lines().count().max(1)).unwrap_or(1) as f64 * size * 1.5;
            let just: Vec<&str> = it.child("effects").and_then(|e| e.child("justify")).map(|j| (1..j.items().len()).filter_map(|k| j.text(k)).collect()).unwrap_or_default();
            // A label reads away from its point; a text stands round it as it is justified.
            let (lo, hi) = match it.head() {
                "text" if just.contains(&"left") => (0.0, len),
                "text" if just.contains(&"right") => (-len, 0.0),
                "text" => (-len / 2.0, len / 2.0),
                _ if just.contains(&"right") => (-len, 0.0),
                _ => (0.0, len),
            };
            Some(match (a as i64).rem_euclid(360) {
                90 => [x - tall, y - hi, x + 0.5, y - lo],
                270 => [x - 0.5, y + lo, x + tall, y + hi],
                _ => [x + lo, y - tall, x + hi, y + 0.5],
            })
        }
        "text_box" | "rectangle" | "polyline" | "circle" | "arc" | "bezier" => grow(&item_points(it)),
        "image" => {
            let (x, y, _) = at3(it);
            Some([x - 10.0, y - 10.0, x + 10.0, y + 10.0])
        }
        _ => None,
    }
}
