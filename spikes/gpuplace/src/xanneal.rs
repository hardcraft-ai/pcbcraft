//! A CPU test of a routability term before it goes to the GPU: anneal a candidate with the energy
//! tree length + λ · weighted crossings (crossings of short net-tree links weigh most), moving
//! and turning one part at a time and never letting the overlap of the rooms grow. With λ = 0 it is
//! the control: the same moves on the wire alone.

use crate::problem::Problem;
use crate::{cpu, crossings, judge};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// The energy of one candidate.
pub fn energy(pr: &Problem, pos: &[[f32; 2]], turn: &[u32], lam: f32) -> f32 {
    let w = if lam > 0.0 { crossings(pr, pos, turn).1 as f32 } else { 0.0 };
    judge(pr, pos, turn, 0, 0.0) + lam * w
}

/// Anneal `steps` moves; returns the new places and turns.
pub fn anneal(pr: &Problem, pos: &[[f32; 2]], turn: &[u32], lam: f32, steps: usize, seed: u64) -> (Vec<[f32; 2]>, Vec<u32>) {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let (mut p, mut t) = (pos.to_vec(), turn.to_vec());
    let bad = |p: &[[f32; 2]], t: &[u32]| {
        let s = cpu::score(pr, p, t, 0.0);
        s[1] + s[2]
    };
    let mut ov = bad(&p, &t);
    let mut e = energy(pr, &p, &t, lam);
    let mov: Vec<usize> = (0..pr.np).filter(|&i| pr.movable[i]).collect();
    let (t0, t1) = (20.0f32, 0.3f32);
    let (s0, s1) = (4.0f32, 0.3f32);
    for k in 0..steps {
        let f = k as f32 / steps as f32;
        let temp = t0 * (t1 / t0).powf(f);
        let step = s0 * (s1 / s0).powf(f);
        let i = mov[rng.next() as usize % mov.len()];
        let (oldp, oldt) = (p[i], t[i]);
        if rng.unit() < 0.1 {
            t[i] = (t[i] + 1 + (rng.next() % 3) as u32) % 4;
        } else {
            p[i][0] += (rng.unit() * 2.0 - 1.0) * step;
            p[i][1] += (rng.unit() * 2.0 - 1.0) * step;
        }
        let o = bad(&p, &t);
        if o > ov + 1e-4 {
            (p[i], t[i]) = (oldp, oldt);
            continue;
        }
        let en = energy(pr, &p, &t, lam);
        if en <= e || rng.unit() < ((e - en) / temp).exp() {
            (e, ov) = (en, o);
        } else {
            (p[i], t[i]) = (oldp, oldt);
        }
    }
    (p, t)
}
