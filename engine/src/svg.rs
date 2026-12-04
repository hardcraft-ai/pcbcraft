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
    let bb = board.bbox().grow(2.0);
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
    for (a, b) in &board.edges {
        let _ = write!(s, r#"<line x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}"/>"#, a.x, a.y, b.x, b.y);
    }
    s.push_str("</g>");

    s.push_str(r##"<g stroke="#33415c" stroke-width="0.08" fill="none">"##);
    for p in &board.parts {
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
            let poured: Vec<&Vec<Pt>> = z.fills.iter().filter(|(fl, _)| *fl == l).map(|(_, p)| p).collect();
            if poured.is_empty() {
                for poly in &z.polys {
                    let _ = write!(g, r#"<path d="{}" fill="none" stroke-width="0.08" stroke-dasharray="0.4 0.3"/>"#, path_of(poly));
                }
            } else {
                let d: String = poured.iter().map(|p| path_of(p)).collect();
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
        for t in board.tracks.iter().filter(|t| t.layer == l) {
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

    for v in &board.vias {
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
        for l in board.silk.iter().filter(|l| l.back == back) {
            line(&mut s, l.a, l.b, l.width);
        }
        for p in &board.parts {
            for l in p.silk.iter().filter(|l| l.back == back) {
                line(&mut s, p.to_abs(l.a), p.to_abs(l.b), l.width);
            }
        }
        for a in board.ink.iter().filter(|a| a.back == back) {
            let _ = write!(s, r#"<path d="{}" stroke="none"/>"#, path_of(&a.pts));
        }
        let text = |s: &mut String, t: &SilkText, at: Pt, rot: f64| {
            let _ = write!(
                s,
                r#"<text x="{:.3}" y="{:.3}" font-size="{:.3}" font-family="sans-serif" stroke="none" text-anchor="middle" dominant-baseline="central" transform="rotate({:.2} {:.3} {:.3})">{}</text>"#,
                at.x,
                at.y,
                t.height,
                -rot,
                at.x,
                at.y,
                t.text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
            );
        };
        for t in board.texts.iter().filter(|t| t.back == back && !t.hidden) {
            text(&mut s, t, t.pos, t.rot);
        }
        for p in &board.parts {
            for t in p.texts.iter().filter(|t| t.back == back && !t.hidden && t.reference) {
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
