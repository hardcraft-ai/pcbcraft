// SPDX-License-Identifier: Apache-2.0
//! Board picture as SVG: a quick look at a result without opening a CAD program.

use crate::board::*;
use crate::geom::*;
use std::fmt::Write;

const LAYER_COLORS: [&str; 6] = ["#f59e0b", "#a78bfa", "#34d399", "#f472b6", "#60a5fa", "#22d3ee"];

pub fn layer_color(layer: usize, layers: usize) -> &'static str {
    if layer + 1 == layers && layers > 1 {
        LAYER_COLORS[5]
    } else {
        LAYER_COLORS[layer.min(4)]
    }
}

/// `airwires` are drawn as thin lines: connections that are still missing.
pub fn render(board: &Board, airwires: &[(Pt, Pt, usize)]) -> String {
    render_in(board, airwires, None)
}

/// [`render`] with corridors over it: each path's strip, its name at the start (PCB-435).
pub fn render_corridors(board: &Board, airwires: &[(Pt, Pt, usize)], corridors: &[(String, Vec<Pt>, f64)]) -> String {
    let mut s = render(board, airwires);
    if corridors.is_empty() {
        return s;
    }
    let mut over = String::from(r##"<g fill="none" stroke-linejoin="round" stroke-linecap="round">"##);
    for (name, path, width) in corridors {
        let pts: Vec<String> = path.iter().map(|p| format!("{:.3},{:.3}", p.x, p.y)).collect();
        let _ = write!(over, r##"<polyline points="{}" stroke="#ffb000" stroke-opacity="0.22" stroke-width="{width:.3}"/>"##, pts.join(" "));
        let _ = write!(over, r##"<polyline points="{}" stroke="#ffb000" stroke-width="0.08" stroke-dasharray="0.6 0.4"/>"##, pts.join(" "));
        if let Some(p) = path.first() {
            let _ = write!(over, r##"<text x="{:.3}" y="{:.3}" font-size="1.2" fill="#ffb000" stroke="none" font-family="sans-serif">{}</text>"##, p.x, p.y - width / 2.0 - 0.3, name.replace('&', "&amp;").replace('<', "&lt;"));
        }
    }
    over.push_str("</g>");
    if let Some(i) = s.rfind("</g></svg>") {
        s.insert_str(i + 4, &over);
    }
    s
}

/// The board within a window only, when one is given: what lies outside it is left out, so that
/// a detail of a big board is a small picture.
pub fn render_in(board: &Board, airwires: &[(Pt, Pt, usize)], window: Option<Aabb>) -> String {
    let bb = window.unwrap_or_else(|| board.bbox().grow(2.0));
    let seen = |pts: &[Pt], grow: f64| -> bool {
        let Some(w) = window else { return true };
        let mut b = Aabb::empty();
        for p in pts {
            b.add(*p);
        }
        !b.is_empty() && w.gap(&b.grow(grow)) <= 0.0
    };
    let nl = board.layers.len();
    let mut s = String::new();
    let _ = write!(
        s,
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{:.3} {:.3} {:.3} {:.3}" width="{:.0}" height="{:.0}">"##,
        bb.lo.x,
        bb.lo.y,
        bb.w(),
        bb.h(),
        bb.w() * 12.0,
        bb.h() * 12.0
    );
    let _ = write!(s, r##"<rect x="{:.3}" y="{:.3}" width="{:.3}" height="{:.3}" fill="#0b1020"/>"##, bb.lo.x, bb.lo.y, bb.w(), bb.h());

    s.push_str(r##"<g stroke="#8b9bb4" stroke-width="0.15" stroke-linecap="round" fill="none">"##);
    for (a, b) in board.edges.iter().filter(|(a, b)| seen(&[*a, *b], 0.2)) {
        let _ = write!(s, r#"<line x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}"/>"#, a.x, a.y, b.x, b.y);
    }
    s.push_str("</g>");

    s.push_str(r##"<g stroke="#33415c" stroke-width="0.08" fill="none">"##);
    for p in &board.parts {
        if !seen(&[p.to_abs(p.body.lo), p.to_abs(p.body.hi)], 0.0) {
            continue;
        }
        let c = [p.body.lo, Pt::new(p.body.hi.x, p.body.lo.y), p.body.hi, Pt::new(p.body.lo.x, p.body.hi.y)].map(|q| p.to_abs(q));
        let _ = write!(
            s,
            r#"<polygon points="{:.3},{:.3} {:.3},{:.3} {:.3},{:.3} {:.3},{:.3}"{}/>"#,
            c[0].x,
            c[0].y,
            c[1].x,
            c[1].y,
            c[2].x,
            c[2].y,
            c[3].x,
            c[3].y,
            if p.back { r#" stroke-dasharray="0.3 0.2""# } else { "" }
        );
    }
    s.push_str("</g>");

    // Zones: their poured copper faint under the tracks, an outline where not poured.
    for l in (0..nl).rev() {
        let mut g = String::new();
        for z in board.zones.iter().filter(|z| z.layers & (1 << l) != 0) {
            let poured: Vec<&Vec<Pt>> = z.fills.iter().filter(|(fl, p)| *fl == l && seen(p, 0.0)).map(|(_, p)| p).collect();
            if poured.is_empty() && !z.polys.iter().any(|p| seen(p, 0.0)) {
                continue;
            }
            if poured.is_empty() {
                for poly in &z.polys {
                    let _ = write!(g, r#"<path d="{}" fill="none" stroke-width="0.08" stroke-dasharray="0.4 0.3"/>"#, path_of(poly));
                }
            } else {
                // In a window only the piece of the pour inside it, a little beyond its edges.
                let d: String = poured.iter().map(|p| match window {
                    Some(w) => path_of(&clip(p, &w.grow(0.5))),
                    None => path_of(p),
                }).collect();
                let _ = write!(g, r#"<path d="{d}" fill-rule="evenodd" stroke="none"/>"#);
            }
        }
        if !g.is_empty() {
            let c = layer_color(l, nl);
            let _ = write!(s, r#"<g fill="{c}" fill-opacity="0.18" stroke="{c}">{g}</g>"#);
        }
    }

    // Copper from the back layer up, so the front ends on top.
    for l in (0..nl).rev() {
        let _ = write!(s, r#"<g stroke="{}" stroke-linecap="round" fill="none" opacity="0.85">"#, layer_color(l, nl));
        for t in board.tracks.iter().filter(|t| t.layer == l && seen(&[t.a, t.b], t.width)) {
            let _ = write!(
                s,
                r#"<line x1="{:.4}" y1="{:.4}" x2="{:.4}" y2="{:.4}" stroke-width="{:.3}"/>"#,
                t.a.x, t.a.y, t.b.x, t.b.y, t.width
            );
        }
        s.push_str("</g>");
    }

    for ap in board.abs_pads() {
        let sh = &ap.shape;
        if !seen(&[sh.c], sh.hx.max(sh.hy) + sh.r) {
            continue;
        }
        let fill = match ap.kind {
            PadKind::NpThru => "#1f2937",
            PadKind::Thru => "#e2c36b",
            PadKind::Smd if ap.layers & 1 != 0 => "#d9a441",
            PadKind::Smd => "#2aa5b8",
        };
        let _ = write!(
            s,
            r#"<rect x="{:.4}" y="{:.4}" width="{:.4}" height="{:.4}" rx="{:.4}" fill="{}" transform="rotate({:.3} {:.4} {:.4})"/>"#,
            sh.c.x - sh.hx,
            sh.c.y - sh.hy,
            sh.hx * 2.0,
            sh.hy * 2.0,
            sh.r,
            fill,
            -sh.rot,
            sh.c.x,
            sh.c.y
        );
        if ap.drill > 0.0 && ap.kind != PadKind::NpThru {
            let _ = write!(s, r##"<circle cx="{:.4}" cy="{:.4}" r="{:.4}" fill="#0b1020"/>"##, sh.c.x, sh.c.y, ap.drill / 2.0);
        }
    }

    for v in board.vias.iter().filter(|v| seen(&[v.pos], v.dia)) {
        let _ = write!(
            s,
            r##"<circle cx="{:.4}" cy="{:.4}" r="{:.4}" fill="#e5e7eb"/><circle cx="{:.4}" cy="{:.4}" r="{:.4}" fill="#0b1020"/>"##,
            v.pos.x,
            v.pos.y,
            v.dia / 2.0,
            v.pos.x,
            v.pos.y,
            v.drill / 2.0
        );
    }

    // Silkscreen over it all, the front white and the back faint: its strokes, areas and texts.
    for back in [true, false] {
        let _ = write!(s, r##"<g stroke="#f4f4f5" fill="#f4f4f5" stroke-linecap="round" opacity="{}">"##, if back { 0.25 } else { 0.7 });
        let line = |s: &mut String, a: Pt, b: Pt, w: f64| {
            let _ = write!(s, r#"<line x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}" stroke-width="{:.3}"/>"#, a.x, a.y, b.x, b.y, w);
        };
        for l in board.silk.iter().filter(|l| l.back == back && seen(&[l.a, l.b], l.width)) {
            line(&mut s, l.a, l.b, l.width);
        }
        for p in &board.parts {
            for l in p.silk.iter().filter(|l| l.back == back && seen(&[p.to_abs(l.a), p.to_abs(l.b)], l.width)) {
                line(&mut s, p.to_abs(l.a), p.to_abs(l.b), l.width);
            }
        }
        for a in board.ink.iter().filter(|a| a.back == back && seen(&a.pts, 0.0)) {
            let _ = write!(s, r#"<path d="{}" stroke="none"/>"#, path_of(&a.pts));
        }
        // Several lines stand around the text's place a line's pitch apart, as KiCad sets them.
        let text = |s: &mut String, t: &SilkText, at: Pt, rot: f64| {
            let lines: Vec<&str> = t.text.trim_end().lines().collect();
            let pitch = t.height * 1.62;
            let first = -(lines.len().max(1) as f64 - 1.0) / 2.0 * pitch;
            let half = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as f64 * t.width * 0.43;
            let (anchor, x) = match t.align {
                -1 => ("start", at.x - half),
                1 => ("end", at.x + half),
                _ => ("middle", at.x),
            };
            let _ = write!(
                s,
                r#"<text font-size="{:.3}" font-family="sans-serif" stroke="none" text-anchor="{anchor}" dominant-baseline="central" transform="rotate({:.2} {:.3} {:.3})">"#,
                t.height, -rot, at.x, at.y
            );
            for (i, l) in lines.iter().enumerate() {
                let _ = write!(s, r#"<tspan x="{:.3}" y="{:.3}">{}</tspan>"#, x, at.y + first + i as f64 * pitch, l.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"));
            }
            s.push_str("</text>");
        };
        let big = |t: &SilkText| t.height * (t.text.chars().count() as f64 + 1.0);
        for t in board.texts.iter().filter(|t| t.back == back && !t.hidden && seen(&[t.pos], big(t))) {
            text(&mut s, t, t.pos, t.rot);
        }
        for p in &board.parts {
            for t in p.texts.iter().filter(|t| t.back == back && !t.hidden && t.reference && seen(&[p.to_abs(t.pos)], big(t))) {
                text(&mut s, t, p.to_abs(t.pos), p.rot + t.rot);
            }
        }
        s.push_str("</g>");
    }

    s.push_str(r##"<g stroke="#ff4d8d" stroke-width="0.1" stroke-dasharray="0.4 0.3">"##);
    for (a, b, _) in airwires {
        let _ = write!(s, r#"<line x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}"/>"#, a.x, a.y, b.x, b.y);
    }
    s.push_str("</g></svg>\n");
    s
}

/// A closed outline as SVG path data.
fn path_of(pts: &[Pt]) -> String {
    let mut d = String::new();
    for (i, p) in pts.iter().enumerate() {
        let _ = write!(d, "{}{:.3} {:.3}", if i == 0 { "M" } else { "L" }, p.x, p.y);
    }
    if !d.is_empty() {
        d.push('Z');
    }
    d
}

/// A polygon cut to a box (Sutherland–Hodgman): what of it lies inside, edges along the box where
/// it was cut.
fn clip(poly: &[Pt], b: &Aabb) -> Vec<Pt> {
    let mut out = poly.to_vec();
    // How far inside each side of the box a point is.
    let sides: [fn(Pt, &Aabb) -> f64; 4] = [|p, b| p.x - b.lo.x, |p, b| b.hi.x - p.x, |p, b| p.y - b.lo.y, |p, b| b.hi.y - p.y];
    for inside in sides {
        if out.is_empty() {
            break;
        }
        let input = std::mem::take(&mut out);
        for i in 0..input.len() {
            let (p, q) = (input[i], input[(i + 1) % input.len()]);
            let (dp, dq) = (inside(p, b), inside(q, b));
            if dp >= 0.0 {
                out.push(p);
            }
            if (dp >= 0.0) != (dq >= 0.0) {
                let t = dp / (dp - dq);
                out.push(p + (q - p) * t);
            }
        }
    }
    out
}
