// SPDX-License-Identifier: Apache-2.0
//! Texts of a sheet moved off each other: a part's reference or value over another part, over a
//! wire or over another text is moved the least way to where it is clear. Where each text lies is
//! read from KiCad's own drawing of the sheet (kicad-cli draws every text as strokes with the
//! text beside them), so the boxes are the ones the eye sees. Labels stay: they sit on their
//! wires, and are only said when they collide.

use super::*;
use crate::schematic::hidden;

/// A text as KiCad drew it, and what it belongs to.
#[derive(Clone, Debug)]
struct Drawn {
    text: String,
    bbox: [f64; 4],
    owner: Owner,
}

#[derive(Clone, Debug, PartialEq)]
enum Owner {
    /// A field of a symbol: the symbol's item index, the field's name, the symbol's reference.
    Field(usize, String, String),
    /// A free text: its item index.
    Text(usize),
    /// A label of some kind: its item index.
    Label(usize),
    /// Pin names and numbers, sheet names, the title block: in the way, not moved.
    Other,
}

pub struct TidyDone {
    pub moved: Vec<String>,
    /// Collisions left: labels, and texts with no clear place near.
    pub left: Vec<String>,
    /// Every text found lying over something, moved or left: what it is and where it stood.
    pub found: Vec<(String, (f64, f64))>,
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#39;", "'").replace("&amp;", "&")
}

/// The texts of a KiCad SVG drawing: each `stroked-text` group's text and the box of its strokes.
fn drawn_texts(svg: &str) -> Vec<(String, [f64; 4])> {
    let mut out = Vec::new();
    let mut rest = svg;
    while let Some(i) = rest.find("<g class=\"stroked-text\"><desc>") {
        rest = &rest[i + 30..];
        let Some(e) = rest.find("</desc>") else { break };
        let text = unescape(&rest[..e]);
        let Some(end) = rest.find("</g>") else { break };
        let body = &rest[e..end];
        let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for chunk in body.split(['M', 'L']).skip(1) {
            let mut it = chunk.split_whitespace();
            if let (Some(x), Some(y)) = (it.next().and_then(|v| v.parse::<f64>().ok()), it.next().and_then(|v| v.trim_end_matches(['"', '/']).parse::<f64>().ok())) {
                b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
        }
        // KiCad draws some texts twice on the same spot: one is enough.
        let same = |o: &(String, [f64; 4])| o.0 == text && o.1.iter().zip(&b).all(|(p, q)| (p - q).abs() < 0.01);
        if b[0].is_finite() && !out.iter().any(same) {
            out.push((text, b));
        }
        rest = &rest[end..];
    }
    out
}

fn area(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    let w = a[2].min(b[2]) - a[0].max(b[0]);
    let h = a[3].min(b[3]) - a[1].max(b[1]);
    if w > 0.0 && h > 0.0 {
        w * h
    } else {
        0.0
    }
}

fn moved(b: &[f64; 4], d: (f64, f64)) -> [f64; 4] {
    [b[0] + d.0, b[1] + d.1, b[2] + d.0, b[3] + d.1]
}

fn dist(p: (f64, f64), b: &[f64; 4]) -> f64 {
    let dx = (b[0] - p.0).max(0.0).max(p.0 - b[2]);
    let dy = (b[1] - p.1).max(0.0).max(p.1 - b[3]);
    (dx * dx + dy * dy).sqrt()
}

/// What a text box may not cover: other texts, symbols, wires, sheet boxes; a little room kept.
/// `room` round the text: a little to call it a collision, more where it is put.
fn hits(b: &[f64; 4], others: &[[f64; 4]], room: f64) -> bool {
    let r = [b[0] - room, b[1] - room, b[2] + room, b[3] + room];
    others.iter().any(|o| area(&r, o) > 0.02)
}

impl Doc {
    /// Take away free texts with these words; `near` picks the one nearest a point. The number taken.
    pub fn remove_text(&mut self, words: &str, near: Option<(f64, f64)>) -> Result<usize, String> {
        let n = self.take_text(words, near)?.len();
        self.said.push(format!("text       \"{words}\" taken away{}", if n > 1 { format!(" ({n} of them)") } else { String::new() }));
        Ok(n)
    }

    /// The texts with those words taken off this sheet and given back, to go onto another.
    pub fn take_text(&mut self, words: &str, near: Option<(f64, f64)>) -> Result<Vec<Sx>, String> {
        // `\n` typed in the words is a new line, as `text` writes it and KiCad keeps it (PCB-432).
        let lines = words.replace("\\n", "\n");
        let mut hits: Vec<(usize, f64)> = self
            .items()
            .iter()
            .enumerate()
            .filter(|(_, it)| it.head() == "text" && it.text(1) == Some(lines.as_str()))
            .map(|(i, it)| {
                let (x, y, _) = at3(it);
                (i, near.map(|(nx, ny)| ((x - nx).powi(2) + (y - ny).powi(2)).sqrt()).unwrap_or(0.0))
            })
            .collect();
        if hits.is_empty() {
            let all: Vec<String> = self.items().iter().filter(|it| it.head() == "text").filter_map(|it| it.text(1)).map(|t| format!("\"{}\"", t.replace('\n', "\\n"))).take(12).collect();
            return Err(format!("no text \"{words}\" on this sheet; it has {}", if all.is_empty() { "none".to_string() } else { all.join(", ") }));
        }
        if near.is_some() {
            hits.sort_by(|a, b| a.1.total_cmp(&b.1));
            hits.truncate(1);
        }
        let mut idx: Vec<usize> = hits.iter().map(|h| h.0).collect();
        idx.sort();
        let v = self.root.items_mut().ok_or("the sheet is empty")?;
        let mut taken = Vec::new();
        for &i in idx.iter().rev() {
            taken.push(v.remove(i));
        }
        taken.reverse();
        Ok(taken)
    }
}

/// The texts of one sheet moved apart; written unless `write` is false.
pub fn tidy(file: &Path, sheet: Option<&str>, write: bool) -> Result<TidyDone, String> {
    let mut doc = open(file, sheet)?;
    let before = doc.sch.clone();
    let this = before.sheets.iter().find(|s| s.path == doc.paths[0]).ok_or("the sheet is not in the schematic")?.clone();
    // A folder of this call's own: tidies run side by side in one process (the tests) would
    // otherwise draw into one folder and take it away under each other (PCB-464).
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("pcbcraft-tidy-{}-{}", std::process::id(), CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    schematic::draw(&before.root, &dir)?;
    let svg = std::fs::read_to_string(dir.join(schematic::svg_name(&before.root, &this))).map_err(|e| format!("KiCad's drawing of the sheet: {e}"));
    let _ = std::fs::remove_dir_all(&dir);
    let drawn = drawn_texts(&svg?);

    // What each drawn text is: the nearest item that says the same.
    let mut cands: Vec<(String, (f64, f64), Owner)> = Vec::new();
    for (i, it) in doc.items().iter().enumerate() {
        match it.head() {
            "symbol" => {
                let (reference, _) = doc.instance(it);
                for p in it.children("property") {
                    if hidden(p) {
                        continue;
                    }
                    let name = p.prop_name().unwrap_or("").to_string();
                    let val = if name == "Reference" { reference.clone() } else { p.prop_value().unwrap_or("").to_string() };
                    let (x, y, _) = at3(p);
                    cands.push((val, (x, y), Owner::Field(i, name, reference.clone())));
                }
            }
            "text" => {
                let (x, y, _) = at3(it);
                cands.push((it.text(1).unwrap_or("").to_string(), (x, y), Owner::Text(i)));
            }
            "label" | "global_label" | "hierarchical_label" => {
                let (x, y, _) = at3(it);
                cands.push((it.text(1).unwrap_or("").to_string(), (x, y), Owner::Label(i)));
            }
            _ => {}
        }
    }
    // Pairs nearest first, over the whole sheet: two GNDs side by side each find their own.
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for (t, (text, bbox)) in drawn.iter().enumerate() {
        for (c, cand) in cands.iter().enumerate().filter(|(_, c)| &c.0 == text) {
            let d = dist(cand.1, bbox);
            if d < 6.0 {
                pairs.push((d, t, c));
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut owner_of: Vec<Option<usize>> = vec![None; drawn.len()];
    let mut used = vec![false; cands.len()];
    for (_, t, c) in pairs {
        if owner_of[t].is_none() && !used[c] {
            owner_of[t] = Some(c);
            used[c] = true;
        }
    }
    // A power symbol's name stays with the symbol: it is the symbol.
    let power_items: HashSet<usize> = doc.placed().iter().filter(|p| p.power).map(|p| p.item).collect();
    // Its name may still be moved off a wire it touches: the owner kept aside for that.
    let mut power_texts: Vec<(usize, Owner)> = Vec::new();
    let texts_init: Vec<Drawn> = drawn
        .into_iter()
        .zip(owner_of)
        .enumerate()
        .map(|(j, ((text, bbox), c))| {
            let owner = match c.map(|c| cands[c].2.clone()) {
                Some(o @ Owner::Field(i, ..)) if power_items.contains(&i) => {
                    power_texts.push((j, o));
                    Owner::Other
                }
                Some(o) => o,
                None => Owner::Other,
            };
            Drawn { text, bbox, owner }
        })
        .collect();
    let mut texts = texts_init;

    // What texts must keep off, each with its name: the bodies of symbols and their pins'
    // lines, wires, sheet boxes. A text beside a body, between two pins, is in free room.
    let mut solid: Vec<[f64; 4]> = Vec::new();
    let mut solid_name: Vec<String> = Vec::new();
    let line = |a: P, b: P| [a.0.min(b.0) - 0.075, a.1.min(b.1) - 0.075, a.0.max(b.0) + 0.075, a.1.max(b.1) + 0.075];
    for d in doc.drawings() {
        if let Some(b) = d.body {
            solid.push(b);
            solid_name.push(d.reference.clone());
        }
        for (n, a, b) in d.pins {
            solid.push(line(a, b));
            solid_name.push(format!("pin {n} of {}", d.reference));
        }
    }
    let body: HashMap<usize, [f64; 4]> = doc.placed().iter().map(|p| (p.item, p.bbox)).collect();
    let short = |n: &str| n.rsplit('/').next().unwrap_or(n).to_string();
    for it in doc.items() {
        match it.head() {
            "wire" | "bus" => {
                for s in wire_pts(it).windows(2) {
                    solid.push(line(s[0], s[1]));
                    let net = this.wires.iter().find(|w| (k(w.a.0, w.a.1) == k(s[0].0, s[0].1) && k(w.b.0, w.b.1) == k(s[1].0, s[1].1)) || (k(w.a.0, w.a.1) == k(s[1].0, s[1].1) && k(w.b.0, w.b.1) == k(s[0].0, s[0].1))).and_then(|w| before.nets.get(w.net)).filter(|n| !n.is_empty());
                    solid_name.push(match net {
                        Some(n) => format!("the wire of {}", short(n)),
                        None => "a wire".to_string(),
                    });
                }
            }
            "sheet" => {
                let (x, y, _) = at3(it);
                let s = it.child("size").map(|s| (num(s, 1), num(s, 2))).unwrap_or((0.0, 0.0));
                solid.push([x, y, x + s.0, y + s.1]);
                solid_name.push(format!("the sheet {}", prop(it, "Sheetname").unwrap_or("")));
            }
            _ => {}
        }
    }
    // A text is over something when it reaches a tenth of a millimetre into it: strokes that
    // only touch are not.
    let inner = |b: &[f64; 4]| {
        let (tx, ty) = (0.1f64.min((b[2] - b[0]) / 4.0), 0.1f64.min((b[3] - b[1]) / 4.0));
        [b[0] + tx, b[1] + ty, b[2] - tx, b[3] - ty]
    };
    let by = |b: &[f64; 4], o: &[f64; 4]| format!("{} × {} mm", fmt(b[2].min(o[2]) - b[0].max(o[0])), fmt(b[3].min(o[3]) - b[1].max(o[1])));
    let called = |t: &Drawn| match &t.owner {
        Owner::Field(_, name, r) => format!("the {} \"{}\" of {r}", name.to_lowercase(), t.text),
        Owner::Text(_) => format!("the text \"{}\"", t.text),
        Owner::Label(_) => format!("the label {}", t.text),
        Owner::Other => format!("\"{}\"", t.text),
    };
    let [pw, ph] = this.paper;
    let frame = [12.7, 12.7, pw - 12.7, ph - 12.7];
    let title = [pw - 12.7 - 115.0, ph - 12.7 - 38.0, pw, ph];

    let supplies: Vec<(String, [f64; 4])> = doc.placed().into_iter().filter(|p| p.power).map(|p| (format!("the {} symbol {}", p.value, p.reference), p.bbox)).collect();
    let mut done = TidyDone { moved: Vec::new(), left: Vec::new(), found: Vec::new() };
    let mut shifts: Vec<(Owner, (f64, f64))> = Vec::new();
    // Offsets to try, nearest first: a field on half the grid up to 12.7 mm from where it was, a
    // free text (a heading over a block) on the grid up to 50.8 mm.
    let ring = |step: f64, reach: f64| {
        let n = (reach / step).round() as i32;
        let mut v: Vec<(f64, f64)> = Vec::new();
        for i in -n..=n {
            for j in -n..=n {
                let d = (i as f64 * step, j as f64 * step);
                if d.0.hypot(d.1) <= reach && (i, j) != (0, 0) {
                    v.push(d);
                }
            }
        }
        v.sort_by(|a, b| a.0.hypot(a.1).total_cmp(&b.0.hypot(b.1)));
        v
    };
    let near = ring(0.635, 12.7);
    let far = ring(1.27, 50.8);
    // What a text is over, with how much of it: other texts first (and how many those are),
    // then what is drawn.
    let over_of = |k: usize, texts: &[Drawn]| -> (Vec<String>, usize) {
        let b = texts[k].bbox;
        let core = inner(&b);
        let mut over: Vec<String> = texts.iter().enumerate().filter(|(j, t)| *j != k && area(&core, &t.bbox) > 0.02).map(|(_, t)| format!("{} by {}", called(t), by(&b, &t.bbox))).collect();
        let on_text = over.len();
        over.extend(solid.iter().zip(&solid_name).filter(|(o, _)| area(&core, o) > 0.02).map(|(o, n)| format!("{n} by {}", by(&b, o))));
        (over, on_text)
    };
    let list = |v: &[String]| format!("{}{}", v.iter().take(3).cloned().collect::<Vec<_>>().join(", "), if v.len() > 3 { format!(" and {} more", v.len() - 3) } else { String::new() });
    let what_of = |t: &Drawn| match &t.owner {
        Owner::Field(_, name, r) => format!("{r} {} \"{}\"", name.to_lowercase(), t.text),
        Owner::Text(_) => format!("text \"{}\"", t.text),
        Owner::Label(_) => format!("label {}", t.text),
        Owner::Other => format!("\"{}\"", t.text),
    };
    // Small parts first. The texts of one whose reference or value lies on something, stands
    // upright or stands apart from the other are put beside the part as a block: level, one
    // under the other, on the side where they are clear.
    let mut spots: Vec<(usize, String, fields::Spot)> = Vec::new();
    let mut hidden: Vec<usize> = Vec::new();
    for d in doc.drawings().into_iter().filter(fields::small) {
        let mut mine: Vec<usize> = (0..texts.len()).filter(|k| matches!(&texts[*k].owner, Owner::Field(i, ..) if *i == d.item)).collect();
        if mine.is_empty() {
            continue;
        }
        let boxes: Vec<[f64; 4]> = mine.iter().map(|k| texts[*k].bbox).collect();
        let upright = |b: &[f64; 4]| b[3] - b[1] > (b[2] - b[0]).max(1.6);
        let over: Vec<(usize, Vec<String>)> = mine.iter().map(|k| (*k, over_of(*k, &texts).0)).filter(|(_, o)| !o.is_empty()).collect();
        if over.is_empty() && !boxes.iter().any(upright) && !fields::apart(&boxes) {
            continue;
        }
        // A value that only repeats the symbol's name goes from sight rather than take room.
        if fields::names_itself(&doc.items()[d.item], &d.reference) {
            if let Some(at) = mine.iter().position(|k| matches!(&texts[*k].owner, Owner::Field(_, n, _) if n == "Value")) {
                let k = mine.remove(at);
                done.moved.push(format!("{} value \"{}\": the symbol's own name, hidden", d.reference, texts[k].text));
                texts[k].bbox = [0.0; 4];
                hidden.push(d.item);
            }
        }
        let boxes: Vec<[f64; 4]> = mine.iter().map(|k| texts[*k].bbox).collect();
        let others: Vec<[f64; 4]> = texts.iter().enumerate().filter(|(j, _)| !mine.contains(j)).map(|(_, t)| t.bbox).chain(solid.iter().copied()).chain(supplies.iter().map(|s| s.1)).collect();
        let hit = |b: &[f64; 4]| b[0] < frame[0] || b[1] < frame[1] || b[2] > frame[2] || b[3] > frame[3] || area(b, &title) > 0.0 || hits(b, &others, fields::ROOM);
        let sizes: Vec<(f64, f64)> = boxes.iter().map(|b| (if upright(b) { b[3] - b[1] } else { b[2] - b[0] }, fields::LINE)).collect();
        let pins: Vec<(P, P)> = d.pins.iter().map(|(_, a, b)| (*a, *b)).collect();
        // No clear side: each text is then moved on its own below, as far as it must.
        let Some(found) = fields::settle(&fields::body_of(&d), &pins, &sizes, &hit) else { continue };
        // Where the only clear room is upright beside the part, its texts stand there already
        // after the first time: nothing moves when the part would be written as it is.
        let was = &doc.items()[d.item];
        let mut now = was.clone();
        for (k, s) in mine.iter().zip(&found) {
            if let Owner::Field(_, name, _) = &texts[*k].owner {
                fields::put(&mut now, name, s);
            }
        }
        if over.is_empty() && !hidden.contains(&d.item) && now == *was {
            continue;
        }
        for (k, o) in &over {
            let b = texts[*k].bbox;
            done.found.push((format!("{} lies over {}", what_of(&texts[*k]), list(o)), ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0)));
        }
        let mut names = Vec::new();
        for ((k, s), (w, h)) in mine.iter().zip(&found).zip(&sizes) {
            texts[*k].bbox = s.bbox(*w, *h);
            if let Owner::Field(_, name, _) = &texts[*k].owner {
                names.push(name.to_lowercase());
                spots.push((d.item, name.clone(), *s));
            }
        }
        done.moved.push(format!("{} {}: {} beside it", d.reference, names.join(" and "), if found.iter().any(|s| s.upright) { "upright" } else { "level" }));
    }
    for k in 0..texts.len() {
        let movable = matches!(texts[k].owner, Owner::Field(..) | Owner::Text(_));
        let b = texts[k].bbox;
        let core = inner(&b);
        let (over, on_text) = over_of(k, &texts);
        // A label over a supply symbol's drawing is something found as well.
        let on_supply = matches!(texts[k].owner, Owner::Label(_)) && supplies.iter().any(|(_, o)| area(&core, o) > 0.02);
        if over.is_empty() && !on_supply {
            continue;
        }
        let what = what_of(&texts[k]);
        let mid = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
        if !movable {
            // A label stays on its wire, and is said when it is over another text. Two labels on
            // each other are one thing found, said at the first of them.
            // So is one over the body of a part or a sheet's box; on a wire and at a pin is
            // where a label belongs.
            if matches!(texts[k].owner, Owner::Label(_)) {
                let mut bodies: Vec<String> = solid.iter().zip(&solid_name).filter(|(o, n)| !n.starts_with("pin ") && !n.contains("wire") && area(&core, o) > 0.02).map(|(o, n)| format!("{n} by {}", by(&b, o))).collect();
                // A supply symbol's drawing as well.
                bodies.extend(supplies.iter().filter(|(_, o)| area(&core, o) > 0.02).map(|(n, o)| format!("{n} by {}", by(&b, o))));
                let mut news: Vec<String> = texts.iter().enumerate().filter(|(j, t)| *j > k || !matches!(t.owner, Owner::Label(_))).filter(|(j, t)| *j != k && area(&core, &t.bbox) > 0.02).map(|(_, t)| format!("{} by {}", called(t), by(&b, &t.bbox))).collect();
                news.extend(bodies.iter().cloned());
                if !news.is_empty() {
                    done.found.push((format!("{what} lies over {}", list(&news)), mid));
                }
                if on_text > 0 || !bodies.is_empty() {
                    let all: Vec<String> = over[..on_text].iter().cloned().chain(bodies).collect();
                    done.left.push(format!("{what} lies over {} (a label stays on its wire)", list(&all)));
                }
            }
            continue;
        }
        let others: Vec<[f64; 4]> = texts.iter().enumerate().filter(|(j, _)| *j != k).map(|(_, t)| t.bbox).chain(solid.iter().copied()).collect();
        let offsets = if matches!(texts[k].owner, Owner::Text(_)) { &far } else { &near };
        // A field stays by its own symbol: no farther from it than it was, or 2.54 mm.
        let own = match &texts[k].owner {
            Owner::Field(i, ..) => body.get(i).copied(),
            _ => None,
        };
        let gap = |r: &[f64; 4], o: &[f64; 4]| (o[0] - r[2]).max(r[0] - o[2]).max(0.0).hypot((o[1] - r[3]).max(r[1] - o[3]).max(0.0));
        let keep = own.map(|o| gap(&b, &o).max(2.54));
        let clear = offsets.iter().copied().find(|d| {
            let nb = moved(&b, *d);
            if let (Some(o), Some(k)) = (own, keep) {
                if gap(&nb, &o) > k {
                    return false;
                }
            }
            nb[0] >= frame[0] && nb[1] >= frame[1] && nb[2] <= frame[2] && nb[3] <= frame[3] && area(&nb, &title) == 0.0 && !hits(&nb, &others, 0.5)
        });
        done.found.push((format!("{what} lies over {}", list(&over)), mid));
        match clear {
            Some(d) => {
                texts[k].bbox = moved(&b, d);
                shifts.push((texts[k].owner.clone(), d));
                done.moved.push(format!("{what} by ({}, {}) mm", fmt(d.0), fmt(d.1)));
            }
            None => done.left.push(format!("{what}: no clear place within {} mm", if matches!(texts[k].owner, Owner::Text(_)) { "50.8" } else { "12.7" })),
        }
    }
    // A supply's name on a wire or touching one, or written over the name of another supply,
    // goes the least way clear, near its symbol.
    let supply_texts: Vec<usize> = power_texts.iter().map(|p| p.0).collect();
    for (k, owner) in &power_texts {
        let Owner::Field(_, _, r) = owner else { continue };
        let grow = |b: &[f64; 4]| [b[0] - 0.3, b[1] - 0.3, b[2] + 0.3, b[3] + 0.3];
        let b = texts[*k].bbox;
        let wires: Vec<[f64; 4]> = solid.iter().zip(&solid_name).filter(|(_, n)| n.contains("wire")).map(|(o, _)| *o).collect();
        let on_wire = wires.iter().any(|o| area(&grow(&b), o) > 0.0);
        let core = inner(&b);
        let on_names: Vec<String> = supply_texts.iter().filter(|j| *j != k && area(&core, &texts[**j].bbox) > 0.02).map(|j| format!("the supply name \"{}\" by {}", texts[*j].text, by(&b, &texts[*j].bbox))).collect();
        if !on_wire && on_names.is_empty() {
            continue;
        }
        let mut others: Vec<[f64; 4]> = texts.iter().enumerate().filter(|(j, _)| j != k).map(|(_, t)| t.bbox).chain(solid.iter().zip(&solid_name).filter(|(_, n)| !n.ends_with(r.as_str()) && *n != r).map(|(o, _)| *o)).collect();
        // Off another name it goes farther, to the side, and not onto a supply's own drawing.
        let reach = if on_names.is_empty() { 2.54 } else { 7.62 };
        if !on_names.is_empty() {
            others.extend(supplies.iter().map(|s| s.1));
        }
        let what = format!("{r} value \"{}\"", texts[*k].text);
        let mid = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
        done.found.push((if on_names.is_empty() { format!("{what} touches a wire") } else { format!("{what} lies over {}", list(&on_names)) }, mid));
        match near.iter().copied().filter(|d| d.0.abs() + d.1.abs() <= reach).find(|d| {
            let nb = moved(&b, *d);
            nb[0] >= frame[0] && nb[1] >= frame[1] && nb[2] <= frame[2] && nb[3] <= frame[3] && !wires.iter().any(|o| area(&grow(&nb), o) > 0.0) && !hits(&nb, &others, 0.3)
        }) {
            Some(d) => {
                texts[*k].bbox = moved(&b, d);
                shifts.push((owner.clone(), d));
                done.moved.push(format!("{what} by ({}, {}) mm", fmt(d.0), fmt(d.1)));
            }
            None => done.left.push(format!("{what}: no clear place within {} mm", fmt(reach))),
        }
    }
    if !write || shifts.is_empty() && spots.is_empty() && hidden.is_empty() {
        return Ok(done);
    }
    let v = doc.root.items_mut().ok_or("the sheet is empty")?;
    for item in &hidden {
        fields::hide(&mut v[*item], "Value");
    }
    for (item, name, spot) in &spots {
        fields::put(&mut v[*item], name, spot);
    }
    let shift_at = |node: &mut Sx, d: (f64, f64)| {
        if let Some(a) = node.child_mut("at").and_then(|a| a.items_mut()) {
            let x = a.get(1).and_then(|s| if let Sx::Atom(t) = s { t.parse::<f64>().ok() } else { None }).unwrap_or(0.0);
            let y = a.get(2).and_then(|s| if let Sx::Atom(t) = s { t.parse::<f64>().ok() } else { None }).unwrap_or(0.0);
            a[1] = Sx::num(((x + d.0) * 1e4).round() / 1e4);
            a[2] = Sx::num(((y + d.1) * 1e4).round() / 1e4);
        }
    };
    for (owner, d) in &shifts {
        match owner {
            Owner::Field(i, name, _) => {
                let sym = &mut v[*i];
                if let Some(list) = sym.items_mut() {
                    // Placed by hand now: KiCad is not to put the fields back where it would.
                    list.retain(|x| x.head() != "fields_autoplaced");
                    if let Some(p) = list.iter_mut().find(|x| x.head() == "property" && x.text(1) == Some(name.as_str())) {
                        shift_at(p, *d);
                    }
                }
            }
            Owner::Text(i) => shift_at(&mut v[*i], *d),
            _ => {}
        }
    }
    doc.save_apart(&before, &[])?;
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawn_text_is_its_strokes_box_once() {
        let svg = r#"<g class="stroked-text"><desc>R1 &amp; 2</desc>
<path d="M10.0 20.0
L12.5 21.0
" />
</g><g class="stroked-text"><desc>R1 &amp; 2</desc>
<path d="M10.0 20.0
L12.5 21.0
" />
</g><g class="stroked-text"><desc>100n</desc>
<path d="M30 5 L31 7" />
</g>"#;
        let t = drawn_texts(svg);
        assert_eq!(t.len(), 2, "{t:?}");
        assert_eq!(t[0].0, "R1 & 2");
        assert_eq!(t[0].1, [10.0, 20.0, 12.5, 21.0]);
        assert_eq!(t[1].1, [30.0, 5.0, 31.0, 7.0]);
    }

    #[test]
    fn boxes_that_touch_are_not_a_collision_and_room_counts() {
        let a = [0.0, 0.0, 2.0, 1.0];
        assert!(!hits(&a, &[[2.3, 0.0, 4.0, 1.0]], 0.1));
        assert!(hits(&a, &[[2.3, 0.0, 4.0, 1.0]], 0.5));
        assert!(hits(&a, &[[1.0, 0.5, 3.0, 2.0]], 0.0));
    }
}
