// SPDX-License-Identifier: Apache-2.0
//! What changed on a board between two of its states, as a person reads a diff of code: the
//! places where something is different, each as a detail of the board before and after with the
//! change picked out, and a line for each change.
//!
//! The changes themselves are `changes::between`; here they are gathered into places. Nearby
//! changes make one place, so that a part moved with its tracks drawn anew is one detail.

use crate::board::Board;
use crate::changes::{self, Changes, Pieces};
use crate::geom::{Aabb, Pt};
use crate::json::Json;
use std::collections::BTreeMap;
use std::fmt::Write;

/// Changes nearer to each other than this are shown as one place, mm.
const NEAR: f64 = 1.5;
/// Room around a place in its detail, and the least size of a detail, mm.
const ROOM: f64 = 2.0;
const LEAST: f64 = 6.0;
/// The most a place grows to by taking in changes near it, mm: a net drawn anew across the board
/// is shown as several places, not as the whole board.
const MOST: f64 = 20.0;

/// One place where the board changed.
#[derive(Clone, Debug)]
pub struct Spot {
    /// What the detail shows, room around the change included.
    pub view: Aabb,
    /// The change itself.
    pub area: Aabb,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Diff {
    pub changes: Changes,
    pub pieces: Pieces,
    pub spots: Vec<Spot>,
}

/// What is drawn over a board to pick out a change: boxes of parts, and copper.
#[derive(Default)]
struct Marks {
    boxes: Vec<[Pt; 4]>,
    lines: Vec<(Pt, Pt, f64)>,
    dots: Vec<(Pt, f64)>,
}

fn corners(p: &crate::board::Part) -> [Pt; 4] {
    [p.body.lo, Pt::new(p.body.hi.x, p.body.lo.y), p.body.hi, Pt::new(p.body.lo.x, p.body.hi.y)].map(|q| p.to_abs(q))
}

/// What of a part a change is about, as boxes: its body, or its names on the silkscreen when only
/// they moved.
fn shapes(b: &Board, c: &changes::PartChange) -> Vec<[Pt; 4]> {
    let Some(p) = b.parts.iter().find(|p| p.refdes == c.refdes) else {
        return Vec::new();
    };
    if !c.what.starts_with("texts") {
        return vec![corners(p)];
    }
    p.texts
        .iter()
        .filter(|t| !t.hidden)
        .map(|t| {
            let (hw, hh) = (0.5 * t.width.max(t.height * 0.8) * t.text.chars().count() as f64, 0.5 * t.height);
            let at = p.to_abs(t.pos);
            let r = (p.rot + t.rot).to_radians();
            let (c, s) = (r.cos(), -r.sin());
            [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)].map(|(x, y)| Pt::new(at.x + x * c - y * s, at.y + x * s + y * c))
        })
        .collect()
}

fn box_of(pts: &[Pt]) -> Aabb {
    let mut b = Aabb::empty();
    for p in pts {
        b.add(*p);
    }
    b
}

fn join(a: &Aabb, b: &Aabb) -> Aabb {
    box_of(&[a.lo, a.hi, b.lo, b.hi])
}

/// One change before it is gathered with others: where, a line, and per net what came and went.
struct Item {
    area: Aabb,
    line: Option<String>,
    net: Option<(String, usize, usize)>,
}

pub fn compare(before: &Board, after: &Board) -> Diff {
    gather(changes::between(before, after), changes::pieces(before, after), before, after)
}

/// The changes between two boards gathered into places.
pub fn gather(changes: Changes, pieces: Pieces, before: &Board, after: &Board) -> Diff {
    let mut items = Vec::new();
    let find = |b: &Board, c: &changes::PartChange| Some(shapes(b, c).concat()).filter(|v| !v.is_empty());
    for c in &changes.parts {
        let line = changes.lines().into_iter().find(|l| l.starts_with(&format!("part  {} ", c.refdes))).map(|l| l.trim_start_matches("part  ").to_string());
        let was = c.from.and_then(|_| find(before, c)).map(|q| box_of(&q));
        let is = c.to.and_then(|_| find(after, c)).map(|q| box_of(&q));
        match (was, is) {
            // Moved far: where it went from and where it came to are places of their own.
            (Some(w), Some(i)) if w.gap(&i) > NEAR => {
                items.push(Item { area: w, line: Some(format!("{} (left from here)", line.clone().unwrap_or_default())), net: None });
                items.push(Item { area: i, line: Some(format!("{} (came here)", line.unwrap_or_default())), net: None });
            }
            (Some(w), Some(i)) => items.push(Item { area: join(&w, &i), line, net: None }),
            (Some(a), None) | (None, Some(a)) => items.push(Item { area: a, line, net: None }),
            (None, None) => {}
        }
    }
    let name = |b: &Board, n: usize| b.nets.get(n).cloned().unwrap_or_default();
    for (t, came, b) in pieces.added_tracks.iter().map(|t| (t, true, after)).chain(pieces.removed_tracks.iter().map(|t| (t, false, before))) {
        let area = box_of(&[t.a, t.b]).grow(t.width / 2.0);
        items.push(Item { area, line: None, net: Some((name(b, t.net), came as usize, !came as usize)) });
    }
    for (v, came, b) in pieces.added_vias.iter().map(|v| (v, true, after)).chain(pieces.removed_vias.iter().map(|v| (v, false, before))) {
        let area = box_of(&[v.pos]).grow(v.dia / 2.0);
        items.push(Item { area, line: None, net: Some((name(b, v.net), came as usize, !came as usize)) });
    }
    // Gather: a place takes in every change near it, until none is left near another.
    let mut groups: Vec<(Aabb, Vec<usize>)> = items.iter().enumerate().map(|(i, it)| (it.area, vec![i])).collect();
    loop {
        let mut merged = false;
        'outer: for i in 0..groups.len() {
            for j in i + 1..groups.len() {
                let both = join(&groups[i].0, &groups[j].0);
                if groups[i].0.gap(&groups[j].0) <= NEAR && both.w() <= MOST && both.h() <= MOST {
                    let (a, mut ids) = groups.swap_remove(j);
                    groups[i].0 = join(&groups[i].0, &a);
                    groups[i].1.append(&mut ids);
                    merged = true;
                    break 'outer;
                }
            }
        }
        if !merged {
            break;
        }
    }
    let mut spots: Vec<Spot> = groups
        .into_iter()
        .map(|(area, ids)| {
            let mut lines: Vec<String> = ids.iter().filter_map(|&i| items[i].line.clone()).collect();
            let mut nets: BTreeMap<String, (usize, usize)> = BTreeMap::new();
            for (n, came, went) in ids.iter().filter_map(|&i| items[i].net.clone()) {
                let e = nets.entry(if n.is_empty() { "no net".into() } else { n }).or_default();
                e.0 += came;
                e.1 += went;
            }
            for (n, (came, went)) in nets {
                let mut v = Vec::new();
                if came > 0 {
                    v.push(format!("{came} new"));
                }
                if went > 0 {
                    v.push(format!("{went} gone"));
                }
                lines.push(format!("{n}: copper {}", v.join(", ")));
            }
            let c = area.center();
            let (w, h) = ((area.w() + 2.0 * ROOM).max(LEAST), (area.h() + 2.0 * ROOM).max(LEAST));
            let view = Aabb { lo: Pt::new(c.x - w / 2.0, c.y - h / 2.0), hi: Pt::new(c.x + w / 2.0, c.y + h / 2.0) };
            Spot { view, area, lines }
        })
        .collect();
    // Read as a page: top to bottom, left to right.
    spots.sort_by(|a, b| (a.area.lo.y, a.area.lo.x).partial_cmp(&(b.area.lo.y, b.area.lo.x)).unwrap_or(std::cmp::Ordering::Equal));
    Diff { changes, pieces, spots }
}

impl Diff {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    pub fn to_json(&self) -> Json {
        let mut j = self.changes.to_json();
        j.set("places", self.places_json());
        j
    }

    /// The places, each with what the detail shows and its lines.
    pub fn places_json(&self) -> Json {
        let b = |a: &Aabb| Json::Arr([a.lo.x, a.lo.y, a.hi.x, a.hi.y].iter().map(|v| ((v * 1000.0).round() / 1000.0).into()).collect());
        Json::Arr(self.spots.iter().map(|s| Json::obj(vec![("area", b(&s.area)), ("view", b(&s.view)), ("lines", Json::Arr(s.lines.iter().map(|l| l.as_str().into()).collect()))])).collect())
    }
}

/// The inside of a board's SVG picture, and the marks over it in a colour.
fn layer(board: &Board, marks: &Marks, color: &str, window: Option<Aabb>) -> String {
    let svg = crate::svg::render_in(board, &[], window);
    let start = svg.find('>').map(|i| i + 1).unwrap_or(0);
    let end = svg.rfind("</svg>").unwrap_or(svg.len());
    let mut s = svg[start..end].to_string();
    let _ = write!(s, r#"<g fill="none" stroke="{color}" stroke-linecap="round" opacity="0.9">"#);
    for (a, b, w) in &marks.lines {
        let _ = write!(s, r#"<line x1="{:.4}" y1="{:.4}" x2="{:.4}" y2="{:.4}" stroke-width="{:.3}" stroke-opacity="0.55"/>"#, a.x, a.y, b.x, b.y, w + 0.35);
    }
    for (p, d) in &marks.dots {
        let _ = write!(s, r#"<circle cx="{:.4}" cy="{:.4}" r="{:.4}" stroke-width="0.15"/>"#, p.x, p.y, d / 2.0 + 0.15);
    }
    for c in &marks.boxes {
        let _ = write!(s, r#"<polygon points="{:.3},{:.3} {:.3},{:.3} {:.3},{:.3} {:.3},{:.3}" stroke-width="0.18" stroke-dasharray="0.5 0.25"/>"#, c[0].x, c[0].y, c[1].x, c[1].y, c[2].x, c[2].y, c[3].x, c[3].y);
    }
    s.push_str("</g>");
    s
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The diff as a page of its own: the board with its places numbered, then each place before and
/// after, and the rest of what changed as lines.
/// What is picked out on each board: what went on the one before, what came on the one after.
fn marks(d: &Diff, before: &Board, after: &Board) -> (Marks, Marks) {
    let (mut gone, mut came) = (Marks::default(), Marks::default());
    for c in &d.changes.parts {
        if c.from.is_some() {
            gone.boxes.extend(shapes(before, c));
        }
        if c.to.is_some() {
            came.boxes.extend(shapes(after, c));
        }
    }
    gone.lines = d.pieces.removed_tracks.iter().map(|t| (t.a, t.b, t.width)).collect();
    came.lines = d.pieces.added_tracks.iter().map(|t| (t.a, t.b, t.width)).collect();
    gone.dots = d.pieces.removed_vias.iter().map(|v| (v.pos, v.dia)).collect();
    came.dots = d.pieces.added_vias.iter().map(|v| (v.pos, v.dia)).collect();
    (gone, came)
}

pub fn html(d: &Diff, before: &Board, after: &Board, from: &str, to: &str) -> String {
    let (gone, came) = marks(d, before, after);

    let mut h = String::new();
    let _ = write!(
        h,
        r#"<!doctype html><html><head><meta charset="utf-8"><title>Board changes {from} → {to}</title><style>
body{{background:#0b1020;color:#d6deeb;font:13px/1.45 system-ui,sans-serif;margin:16px}}
h1{{font-size:16px;margin:0 0 4px}} .sub{{color:#8b9bb4;margin-bottom:12px}}
.spot{{border-top:1px solid #1e2a44;padding:12px 0}} .pair{{display:flex;gap:12px;flex-wrap:wrap}}
.side{{flex:1 1 320px;max-width:480px}} .side svg.d{{max-height:340px}} .side b{{display:block;font-weight:600;margin-bottom:2px}}
.was b{{color:#ff6b6b}} .now b{{color:#4ade80}} svg.d{{width:100%;height:auto;background:#0b1020;border:1px solid #1e2a44;border-radius:4px}}
ul{{margin:6px 0 0;padding-left:18px}} li{{font-family:ui-monospace,monospace;font-size:12px}}
.all svg{{max-width:900px;width:100%;height:auto}} .n{{font:bold 1.6px sans-serif}}
</style></head><body><h1>Board changes: {} → {}</h1><div class="sub">{}; {} place(s)</div>"#,
        esc(from),
        esc(to),
        esc(&d.changes.headline()),
        d.spots.len()
    );
    // The two boards once, shown through windows below.
    let _ = write!(h, r#"<svg width="0" height="0" style="position:absolute"><defs><g id="was">{}</g><g id="now">{}</g></defs></svg>"#, layer(before, &gone, "#ff4d4d", None), layer(after, &came, "#33dd77", None));
    let bb = after.bbox().grow(2.0);
    let _ = write!(h, r##"<div class="all"><svg class="d" viewBox="{:.3} {:.3} {:.3} {:.3}"><use href="#now"/><g fill="none" stroke="#ffd166" stroke-width="0.25">"##, bb.lo.x, bb.lo.y, bb.w(), bb.h());
    for (i, s) in d.spots.iter().enumerate() {
        let a = s.area.grow(0.5);
        let _ = write!(h, r##"<rect x="{:.3}" y="{:.3}" width="{:.3}" height="{:.3}"/><text class="n" x="{:.3}" y="{:.3}" fill="#ffd166" stroke="none">{}</text>"##, a.lo.x, a.lo.y, a.w(), a.h(), a.lo.x, a.lo.y - 0.4, i + 1);
    }
    h.push_str("</g></svg></div>");
    for (i, s) in d.spots.iter().enumerate() {
        let v = &s.view;
        let vb = format!("{:.3} {:.3} {:.3} {:.3}", v.lo.x, v.lo.y, v.w(), v.h());
        let _ = write!(
            h,
            r##"<div class="spot" id="s{n}" data-x="{:.3}" data-y="{:.3}"><b>{n}.</b> around ({:.1}, {:.1}), {:.1} × {:.1} mm<div class="pair"><div class="side was"><b>before ({})</b><svg class="d" viewBox="{vb}"><use href="#was"/></svg></div><div class="side now"><b>after ({})</b><svg class="d" viewBox="{vb}"><use href="#now"/></svg></div></div><ul>"##,
            s.area.center().x,
            s.area.center().y,
            s.area.center().x,
            s.area.center().y,
            s.area.w(),
            s.area.h(),
            esc(from),
            esc(to),
            n = i + 1
        );
        for l in &s.lines {
            let _ = write!(h, "<li>{}</li>", esc(l));
        }
        h.push_str("</ul></div>");
    }
    let rest: Vec<&String> = d.changes.notes.iter().collect();
    if !rest.is_empty() {
        h.push_str(r#"<div class="spot"><b>Else</b> (not drawn: zones, drawings, rules)<ul>"#);
        for l in rest {
            let _ = write!(h, "<li>{}</li>", esc(l));
        }
        h.push_str("</ul></div>");
    }
    h.push_str("</body></html>\n");
    h
}

/// One place as a picture of its own, before and after side by side: what a comment on a pull
/// request shows. Only what lies in the place is drawn.
pub fn picture(d: &Diff, before: &Board, after: &Board, place: usize, from: &str, to: &str) -> Option<String> {
    let s = d.spots.get(place)?;
    let (gone, came) = marks(d, before, after);
    let v = s.view;
    let w = 440.0;
    let h = (w * v.h() / v.w()).clamp(120.0, 440.0);
    let mut o = String::new();
    let _ = write!(
        o,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{tw:.0}" height="{th:.0}" viewBox="0 0 {tw:.0} {th:.0}" font-family="sans-serif" font-size="13"><rect width="100%" height="100%" fill="#0b1020"/><text x="8" y="17" fill="#ff6b6b">before ({})</text><text x="{x2:.0}" y="17" fill="#4ade80">after ({})</text>"##,
        esc(from),
        esc(to),
        tw = 2.0 * w + 24.0,
        th = h + 32.0,
        x2 = w + 16.0
    );
    let vb = format!("{:.3} {:.3} {:.3} {:.3}", v.lo.x, v.lo.y, v.w(), v.h());
    let _ = write!(o, r#"<svg x="8" y="24" width="{w:.0}" height="{h:.0}" viewBox="{vb}">{}</svg>"#, layer(before, &gone, "#ff4d4d", Some(v)));
    let _ = write!(o, r#"<svg x="{:.0}" y="24" width="{w:.0}" height="{h:.0}" viewBox="{vb}">{}</svg>"#, w + 16.0, layer(after, &came, "#33dd77", Some(v)));
    o.push_str("</svg>\n");
    Some(o)
}

/// The diff as a comment in Markdown: the headline, then each place with its picture
/// (`url` followed by place-N.svg) and its lines, the first `most` of them.
pub fn markdown(d: &Diff, title: &str, from: &str, to: &str, url: &str, most: usize) -> String {
    let mut m = format!("### {}: {} → {}\n\n{}; {} place(s)\n\n", title, from, to, d.changes.headline(), d.spots.len());
    if d.is_empty() {
        m.push_str("The board is the same.\n");
        return m;
    }
    for (i, s) in d.spots.iter().enumerate().take(most) {
        let _ = write!(m, "**{}.** around ({:.1}, {:.1}), {:.1} × {:.1} mm\n\n![place {}]({}place-{}.svg)\n\n", i + 1, s.area.center().x, s.area.center().y, s.area.w(), s.area.h(), i + 1, url, i + 1);
        for l in &s.lines {
            let _ = writeln!(m, "- `{l}`");
        }
        m.push('\n');
    }
    if d.spots.len() > most {
        let _ = writeln!(m, "… and {} place(s) more.\n", d.spots.len() - most);
    }
    if !d.changes.notes.is_empty() {
        m.push_str("Else (not drawn):\n\n");
        for n in &d.changes.notes {
            let _ = writeln!(m, "- {n}");
        }
    }
    m
}
