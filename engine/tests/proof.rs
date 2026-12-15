// SPDX-License-Identifier: Apache-2.0
//! The board on paper at its true size.

use pcbcraft::kicad;
use pcbcraft::proof::{self, Paper};
use pcbcraft::synth::{self, SynthParams};

fn count(hay: &[u8], needle: &[u8]) -> usize {
    hay.windows(needle.len()).filter(|w| *w == needle).count()
}

/// A board fits on a sheet in panels: parts, print and every copper layer, a millimetre on the
/// board a millimetre on the paper, with a ruler on every page.
#[test]
fn a_board_at_its_true_size() {
    let (b, _) = kicad::parse(&synth::board(&SynthParams { parts: 30, seed: 2, layers: 4, placed: true, ..Default::default() })).unwrap();
    let p = proof::proof(&b, Paper::A4, "demo r1-x", "2026-01-01", &[]).unwrap();
    assert_eq!(p.panels.len(), 2 + 4, "{:?}", p.panels);
    assert!(p.pdf.starts_with(b"%PDF-1.4") && p.pdf.ends_with(b"%%EOF\n"));
    assert_eq!(count(&p.pdf, b"/Type /Page "), p.pages);
    // A4, standing or lying, and millimetres in points: 72 / 25.4.
    let sheet: &[u8] = if p.landscape { b"/MediaBox [0 0 841.890 595.276]" } else { b"/MediaBox [0 0 595.276 841.890]" };
    assert_eq!(count(&p.pdf, sheet), p.pages);
    assert_eq!(count(&p.pdf, b"2.834646 0 0 -2.834646 0 "), p.pages);
    assert_eq!(count(&p.pdf, b"this is 100 mm"), p.pages);
    assert!(count(&p.pdf, b"(demo r1-x) Tj") >= p.pages);
    // The file says where its parts are, truthfully.
    let text = String::from_utf8_lossy(&p.pdf);
    let at: usize = text[text.rfind("startxref\n").unwrap() + 10..].lines().next().unwrap().parse().unwrap();
    assert!(p.pdf[at..].starts_with(b"xref\n"));

    // More panels than a sheet holds go on to the next; a board larger than the sheet is refused.
    let a3 = proof::proof(&b, Paper::A3, "demo r1-x", "2026-01-01", &[]).unwrap();
    assert!(a3.pages <= p.pages);
    let mut big = b.clone();
    let far = pcbcraft::geom::Pt::new(big.bbox().lo.x + 400.0, big.bbox().lo.y);
    big.edges.push((big.bbox().lo, far));
    let refused = proof::proof(&big, Paper::A4, "demo", "", &[]).unwrap_err();
    assert!(refused.contains("does not fit on A4") && refused.contains("A3"), "{refused}");
    assert!(proof::proof(&big, Paper::A3, "demo", "", &[]).unwrap_err().contains("does not fit on A3"));
}

/// A title longer than its panel is wide would run into the next panel's: it is set smaller, and
/// on two lines where one would be too small to read.
#[test]
fn a_panels_title_stays_over_its_panel() {
    use pcbcraft::proof::title_lines;
    let wide = |l: &[(String, f64, f64)]| l.iter().map(|(s, _, w)| s.chars().count() as f64 * w).fold(0.0, f64::max);
    // A board wide enough: as it always was.
    assert_eq!(title_lines("In1.Cu, seen from the front", 80.0), vec![("In1.Cu, seen from the front".to_string(), 2.2, 2.0)]);
    // A narrow board, 40 mm and its air: one line, smaller.
    let l = title_lines("In1.Cu, seen from the front", 43.0);
    assert!(l.len() == 1 && l[0].1 < 2.2 && l[0].1 > 1.5 && wide(&l) <= 43.0 + 1e-9, "{l:?}");
    // Narrower still: two lines, each within the panel.
    let l = title_lines("Parts, back, seen from the back", 23.0);
    assert_eq!(l.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), vec!["Parts,", "back, seen from the back"]);
    assert!(wide(&l) <= 23.0 + 1e-9 && l.iter().all(|x| x.1 <= 1.6), "{l:?}");
    assert_eq!(title_lines("F.Cu", 23.0), vec![("F.Cu".to_string(), 2.2, 2.0)]);
}
