// SPDX-License-Identifier: Apache-2.0
//! Made-up boards for tests, benchmarks and demos: random parts and nets that look enough like a
//! real design to exercise the placer and the router. The footprints are generic shapes with
//! round-number dimensions, not copies of any library.

use crate::geom::Pt;
use crate::rng::Rng;
use std::fmt::Write;

#[derive(Clone, Debug)]
pub struct SynthParams {
    pub parts: usize,
    pub seed: u64,
    /// Copper layers: 2 or 4.
    pub layers: usize,
    /// Leave the parts in the tidy arrangement the nets were made for, instead of scattering them.
    pub placed: bool,
    /// So many of the chips (as far as there are chips) in square packages with pins on all four
    /// sides, PLCC-28 or PLCC-44.
    pub plcc: usize,
    /// The board's size, mm, a side of 0 chosen: the headers stand at its left edge, in as many
    /// columns as its height asks for. None: sized for the parts.
    pub size: Option<(f64, f64)>,
    /// Thickness of the finished board, mm.
    pub thickness: f64,
}

impl Default for SynthParams {
    fn default() -> SynthParams {
        SynthParams { parts: 40, seed: 1, layers: 2, placed: false, plcc: 0, size: None, thickness: 1.6 }
    }
}

struct Proto {
    name: &'static str,
    prefix: &'static str,
    /// Pad positions in the footprint's frame.
    pads: Vec<Pt>,
    pad_size: (f64, f64),
    drill: f64,
    /// Courtyard half size.
    half: (f64, f64),
}

fn chip() -> Proto {
    Proto { name: "CHIP", prefix: "R", pads: vec![Pt::new(-0.825, 0.0), Pt::new(0.825, 0.0)], pad_size: (0.9, 0.95), drill: 0.0, half: (1.5, 0.75) }
}

fn dual_row(pins: usize) -> Proto {
    let n = pins / 2;
    let y0 = -((n - 1) as f64) * 1.27 / 2.0;
    let mut pads = Vec::new();
    for i in 0..n {
        pads.push(Pt::new(-2.7, y0 + i as f64 * 1.27));
    }
    for i in 0..n {
        pads.push(Pt::new(2.7, -y0 - i as f64 * 1.27));
    }
    Proto { name: "DUAL", prefix: "U", pads, pad_size: (1.55, 0.6), drill: 0.0, half: (3.75, n as f64 * 1.27 / 2.0 + 0.4) }
}

/// A square package with J leads, the pins numbered from the middle of the upper side to the left
/// and on round. `pad_size` is that of the pads at the left and right; those above and below lie
/// the other way.
fn plcc(pins: usize) -> Proto {
    let n = pins / 4;
    let end = (n - 1) as f64 * 1.27 / 2.0;
    let out = end + 1.6;
    let mut pads = Vec::new();
    for i in 0..n {
        pads.push(Pt::new(end - i as f64 * 1.27, -out));
    }
    for i in 0..n {
        pads.push(Pt::new(-out, -end + i as f64 * 1.27));
    }
    for i in 0..n {
        pads.push(Pt::new(-end + i as f64 * 1.27, out));
    }
    for i in 0..n {
        pads.push(Pt::new(out, end - i as f64 * 1.27));
    }
    pads.rotate_left(n / 2);
    Proto { name: "PLCC", prefix: "U", pads, pad_size: (2.1, 0.6), drill: 0.0, half: (out + 1.3, out + 1.3) }
}

fn header(pins: usize) -> Proto {
    let y0 = -((pins - 1) as f64) * 2.54 / 2.0;
    Proto {
        name: "HEADER",
        prefix: "J",
        pads: (0..pins).map(|i| Pt::new(0.0, y0 + i as f64 * 2.54)).collect(),
        pad_size: (1.7, 1.7),
        drill: 1.0,
        half: (1.8, pins as f64 * 2.54 / 2.0 + 0.5),
    }
}

struct Inst {
    proto: Proto,
    refdes: String,
    pos: Pt,
    rot: f64,
    locked: bool,
    nets: Vec<usize>,
}

/// A board file with `parts` parts, as text.
pub fn board(p: &SynthParams) -> String {
    let mut rng = Rng::new(p.seed ^ 0x53_594E);
    let n_ic = (p.parts / 8).max(1);
    let n_hdr = (p.parts / 16).max(2);
    let n_chip = p.parts.saturating_sub(n_ic + n_hdr);
    let mut protos: Vec<Proto> = Vec::new();
    for _ in 0..n_hdr {
        protos.push(header(3 + rng.below(6)));
    }
    let n_plcc = p.plcc.min(n_ic);
    for k in 0..n_plcc {
        protos.push(plcc([44, 28][k % 2]));
    }
    for _ in n_plcc..n_ic {
        protos.push(dual_row([8, 14, 16][rng.below(3)]));
    }
    for _ in 0..n_chip {
        protos.push(chip());
    }

    // Board sized for about a quarter of it covered by parts.
    let area: f64 = protos.iter().map(|q| 4.0 * (q.half.0 + 0.5) * (q.half.1 + 0.5)).sum::<f64>() / 0.25;
    let w = ((area * 1.4).sqrt() / 0.5).ceil() * 0.5;
    let h = ((area / w) / 0.5).ceil() * 0.5;
    let up = |v: f64| (v / 0.5).ceil() * 0.5;
    let longest = 2.0 * protos.iter().map(|q| q.half.0.max(q.half.1)).fold(0.0, f64::max) + 6.0;
    let (w, h) = match p.size {
        Some((sw, sh)) if sw > 0.0 && sh > 0.0 => (sw, sh),
        Some((sw, _)) if sw > 0.0 => (sw, up((area / sw).max(longest))),
        Some((_, sh)) if sh > 0.0 => (up((area / sh).max(longest)), sh),
        _ => (w, h),
    };
    let (ox, oy) = (100.0, 60.0);

    // Tidy arrangement: headers down the left edge, the rest in rows. The nets are made for it.
    let mut insts: Vec<Inst> = Vec::new();
    let mut counts = std::collections::HashMap::new();
    let (mut hx, mut hy) = (ox + 3.5, oy + 3.0);
    let (mut cx, mut cy, mut row_h) = (ox + 9.0, oy + 3.0, 0.0f64);
    for (i, proto) in protos.into_iter().enumerate() {
        let count = counts.entry(proto.prefix).or_insert(0);
        *count += 1;
        let refdes = format!("{}{}", proto.prefix, count);
        let (pos, locked) = if i < n_hdr {
            if hy + 2.0 * proto.half.1 > oy + h - 2.0 && (p.size.is_none() || hy > oy + 3.0) {
                hx += 5.0;
                hy = oy + 3.0;
            }
            let pos = Pt::new(hx, hy + proto.half.1);
            hy += 2.0 * proto.half.1 + 1.5;
            (pos, true)
        } else {
            let (bw, bh) = (2.0 * proto.half.0 + 2.2, 2.0 * proto.half.1 + 2.2);
            if cx + bw > ox + w - 2.0 {
                cx = hx + 5.5;
                cy += row_h;
                row_h = 0.0;
            }
            let pos = Pt::new(cx + bw / 2.0, cy + bh / 2.0);
            cx += bw;
            row_h = row_h.max(bh);
            (pos, false)
        };
        insts.push(Inst { nets: vec![0; proto.pads.len()], proto, refdes, pos, rot: 0.0, locked });
    }

    // Nets: ground and supply first, then signals between pins that lie close together.
    let mut names = vec![String::new(), "GND".to_string(), "VCC".to_string()];
    for inst in insts.iter_mut() {
        let n = inst.proto.pads.len();
        match inst.proto.prefix {
            "U" => {
                inst.nets[n / 2 - 1] = 1;
                inst.nets[n - 1] = 2;
            }
            "J" => {
                inst.nets[0] = 1;
                inst.nets[1] = 2;
            }
            _ => {
                let r = rng.f64();
                if r < 0.25 {
                    inst.nets[1] = 1;
                } else if r < 0.37 {
                    inst.nets[1] = 2;
                }
            }
        }
    }
    let mut pins: Vec<(usize, usize)> = Vec::new();
    for (i, inst) in insts.iter().enumerate() {
        for k in 0..inst.proto.pads.len() {
            pins.push((i, k));
        }
    }
    for i in (1..pins.len()).rev() {
        pins.swap(i, rng.below(i + 1));
    }
    let at = |insts: &[Inst], (i, k): (usize, usize)| insts[i].pos + insts[i].proto.pads[k];
    for a in 0..pins.len() {
        let (i, k) = pins[a];
        if insts[i].nets[k] != 0 {
            continue;
        }
        let want = match rng.f64() {
            r if r < 0.7 => 1,
            r if r < 0.9 => 2,
            _ => 3,
        };
        let here = at(&insts, pins[a]);
        let mut near: Vec<(f64, usize)> = pins
            .iter()
            .enumerate()
            .filter(|(_, &(j, m))| j != i && insts[j].nets[m] == 0)
            .map(|(b, &q)| (at(&insts, q).dist(here), b))
            .filter(|(d, _)| *d < 18.0)
            .collect();
        near.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        let mut members = vec![i];
        let net = names.len();
        for (_, b) in near {
            let (j, m) = pins[b];
            if members.len() > want {
                break;
            }
            if !members.contains(&j) {
                insts[j].nets[m] = net;
                members.push(j);
            }
        }
        if members.len() > 1 {
            insts[i].nets[k] = net;
            names.push(format!("N{}", net - 2));
        }
    }

    if !p.placed {
        for inst in insts.iter_mut().filter(|i| !i.locked) {
            inst.pos = Pt::new(ox + rng.range(4.0, (w - 4.0).max(4.5)).round(), oy + rng.range(4.0, (h - 4.0).max(4.5)).round());
            inst.rot = 90.0 * rng.below(4) as f64;
        }
    }

    let mut s = String::new();
    s.push_str("(kicad_pcb (version 20241229) (generator \"pcbcraft\") (generator_version \"0.0\")\n");
    let _ = write!(s, " (general (thickness {})) (paper \"A4\")\n (layers (0 \"F.Cu\" signal)", p.thickness);
    if p.layers >= 4 {
        s.push_str(" (4 \"In1.Cu\" signal) (6 \"In2.Cu\" signal)");
    }
    s.push_str(" (2 \"B.Cu\" signal) (5 \"F.SilkS\" user) (1 \"F.Mask\" user) (3 \"B.Mask\" user) (13 \"F.Paste\" user) (25 \"Edge.Cuts\" user) (31 \"F.CrtYd\" user) (35 \"F.Fab\" user))\n");
    s.push_str(" (setup (pad_to_mask_clearance 0))\n");
    for (i, n) in names.iter().enumerate() {
        let _ = writeln!(s, " (net {i} \"{n}\")");
    }
    for inst in &insts {
        let q = &inst.proto;
        let _ = write!(s, " (footprint \"pcbcraft:{}{}\"", q.name, q.pads.len());
        if inst.locked {
            s.push_str(" (locked yes)");
        }
        let _ = writeln!(s, " (layer \"F.Cu\") (at {} {} {})", inst.pos.x, inst.pos.y, inst.rot);
        let _ = writeln!(
            s,
            "  (property \"Reference\" \"{}\" (at 0 {} {}) (layer \"F.Fab\") (effects (font (size 0.8 0.8) (thickness 0.12))))",
            inst.refdes,
            -q.half.1 - 0.8,
            inst.rot
        );
        let _ = writeln!(s, "  (attr {})", if q.drill > 0.0 { "through_hole" } else { "smd" });
        let _ = writeln!(
            s,
            "  (fp_rect (start {} {}) (end {} {}) (stroke (width 0.05) (type solid)) (fill no) (layer \"F.CrtYd\"))",
            -q.half.0, -q.half.1, q.half.0, q.half.1
        );
        for (k, pad) in q.pads.iter().enumerate() {
            let net = inst.nets[k];
            let net_s = if net > 0 { format!(" (net {} \"{}\")", net, names[net]) } else { String::new() };
            if q.drill > 0.0 {
                let _ = writeln!(
                    s,
                    "  (pad \"{}\" thru_hole circle (at {} {} {}) (size {} {}) (drill {}) (layers \"*.Cu\" \"*.Mask\"){})",
                    k + 1, pad.x, pad.y, inst.rot, q.pad_size.0, q.pad_size.1, q.drill, net_s
                );
            } else {
                // Pads along the upper and lower side of a square package lie upright.
                let (pw, ph) = if q.name == "PLCC" && pad.y.abs() > pad.x.abs() { (q.pad_size.1, q.pad_size.0) } else { q.pad_size };
                let _ = writeln!(
                    s,
                    "  (pad \"{}\" smd roundrect (at {} {} {}) (size {} {}) (layers \"F.Cu\" \"F.Mask\" \"F.Paste\") (roundrect_rratio 0.25){})",
                    k + 1, pad.x, pad.y, inst.rot, pw, ph, net_s
                );
            }
        }
        s.push_str(" )\n");
    }
    let _ = writeln!(
        s,
        " (gr_rect (start {} {}) (end {} {}) (stroke (width 0.05) (type solid)) (fill no) (layer \"Edge.Cuts\"))\n)",
        ox,
        oy,
        ox + w,
        oy + h
    );
    s
}
