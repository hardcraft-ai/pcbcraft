// SPDX-License-Identifier: Apache-2.0
//! Negotiation on boards with hardly room for their nets: two rows of pins at 0.5 mm facing each
//! other, joined in a shuffled order. Nets that are rerouted one at a time, each seeing the
//! copper of all the others, come to terms. Taken out all together they brought the same overlaps
//! back round after round, and two to six of these links were left open (PCB-199).

use pcbcraft::route::{self, RouteParams};
use pcbcraft::{drc, kicad};

/// `n` pins a row, the rows `gap` mm apart; pin i of one goes to the pin of the other that has
/// net i, `step` places on from the one before.
fn rows(n: usize, step: usize, gap: f64, margin: f64) -> pcbcraft::board::Board {
    let mut t = String::from("(kicad_pcb (version 20241229) (generator \"test\")\n  (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n  (net 0 \"\")");
    for i in 1..=n {
        t += &format!(" (net {i} \"N{i}\")");
    }
    t += &format!("\n  (gr_rect (start 0 0) (end {} {}) (stroke (width 0.05) (type solid)) (fill no) (layer \"Edge.Cuts\"))\n", gap + 6.0, n as f64 * 0.5 + 2.0 * margin);
    for (name, x, step) in [("U1", 3.0, 1), ("U2", 3.0 + gap, step)] {
        t += &format!("  (footprint \"row\" (layer \"F.Cu\") (at {x} {margin}) (property \"Reference\" \"{name}\" (at 0 -1.5) (layer \"F.SilkS\"))\n");
        for i in 0..n {
            let net = i * step % n + 1;
            t += &format!("    (pad \"{}\" smd rect (at 0 {}) (size 1.2 0.25) (layers \"F.Cu\" \"F.Mask\") (net {net} \"N{net}\"))\n", i + 1, 0.25 + 0.5 * i as f64);
        }
        t += "  )\n";
    }
    kicad::parse(&(t + ")")).unwrap().0
}

#[test]
fn nets_that_share_little_room_come_to_terms() {
    for (n, step, gap, margin) in [(24, 7, 7.0, 1.5), (24, 7, 8.0, 1.0), (24, 5, 6.0, 1.0)] {
        let mut b = rows(n, step, gap, margin);
        let r = route::route(&mut b, &RouteParams::default(), &mut |_, _| true);
        let left = r.stats.iter().rfind(|s| s.stage == "negotiate").unwrap().clone();
        let chk = drc::check(&b);
        assert_eq!((chk.missing_links(), chk.faults()), (0, 0), "{n} nets, step {step}, {gap} mm: {left:?}");
    }
}
