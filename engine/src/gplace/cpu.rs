// SPDX-License-Identifier: Apache-2.0
//! The same sums as place.wgsl on the processor, candidate by candidate on every core: to check
//! the shader and to see what the GPU gains.

use super::Out;
use super::problem::Problem;
use super::Run;
use crate::clock::Instant;

type V2 = [f32; 2];

struct Cand<'a> {
    pr: &'a Problem,
    run: &'a Run,
    pos: Vec<V2>,
    nxt: Vec<V2>,
    turn: Vec<u32>,
    adam: Vec<[f32; 4]>,
    agg: Vec<[[f32; 4]; 2]>,
    it: u32,
}

fn quad(p: V2) -> [f32; 4] {
    [p[0], -p[0], p[1], -p[1]]
}

fn overlap(alo: V2, ahi: V2, blo: V2, bhi: V2) -> f32 {
    let ox = (ahi[0].min(bhi[0]) - alo[0].max(blo[0])).max(0.0);
    let oy = (ahi[1].min(bhi[1]) - alo[1].max(blo[1])).max(0.0);
    ox * oy
}

/// The charges of part i at p turned ri against those of part j at q turned rj, as place.wgsl
/// has them (PCB-386): the energy, and its slope by where part i stands. Each pair of pins counts
/// times the factors of both its nets (`Problem::net_q`).
pub fn pair_charge(pr: &Problem, run: &Run, i: usize, p: V2, ri: u32, j: usize, q: V2, rj: u32) -> (f32, V2) {
    let (ea, eb) = (pr.ext_of(i, ri), pr.ext_of(j, rj));
    let gap = [(p[0] + ea[0] - (q[0] + eb[2])).max(q[0] + eb[0] - (p[0] + ea[2])), (p[1] + ea[1] - (q[1] + eb[3])).max(q[1] + eb[1] - (p[1] + ea[3]))];
    let (mut e, mut g) = (0.0, [0f32; 2]);
    if run.charge <= 0.0 || gap[0] >= run.creach || gap[1] >= run.creach {
        return (e, g);
    }
    let cut = run.charge_cut();
    for k in pr.part_pins[i][0] as usize..pr.part_pins[i][1] as usize {
        let n1 = pr.pin_net[k] as usize;
        if n1 >= pr.n_real {
            continue;
        }
        let o = pr.pin_of(k, ri);
        for m in pr.part_pins[j][0] as usize..pr.part_pins[j][1] as usize {
            let n2 = pr.pin_net[m] as usize;
            if n2 >= pr.n_real || n2 == n1 {
                continue;
            }
            let o2 = pr.pin_of(m, rj);
            let d = [p[0] + o[0] - (q[0] + o2[0]), p[1] + o[1] - (q[1] + o2[1])];
            let r = (d[0] * d[0] + d[1] * d[1]).sqrt();
            if r < run.creach {
                let base = 1.0 + r / super::CHARGE_R0;
                let qq = pr.net_q[n1] * pr.net_q[n2];
                e += qq * (base.powf(-run.cpow) - cut);
                let f = qq * base.powf(-run.cpow - 1.0) / r.max(1e-4);
                g[0] += d[0] * f;
                g[1] += d[1] * f;
            }
        }
    }
    let s = -run.charge * run.cpow / super::CHARGE_R0;
    (run.charge * e, [s * g[0], s * g[1]])
}

/// The charges of part i at p turned r against the edges of the room, as place.wgsl has them
/// (PCB-393): the energy and its slope by where the part stands.
pub fn part_edge(pr: &Problem, run: &Run, i: usize, p: V2, r: u32) -> (f32, V2) {
    let (mut e, mut g) = (0.0, [0f32; 2]);
    if run.charge <= 0.0 || run.cedge <= 0.0 {
        return (e, g);
    }
    let cut = run.charge_cut();
    let k = |d: f32| if d.max(0.0) >= run.creach { 0.0 } else { (1.0 + d.max(0.0) / super::CHARGE_R0).powf(-run.cpow) - cut };
    let dk = |d: f32| if d.max(0.0) >= run.creach { 0.0 } else { (1.0 + d.max(0.0) / super::CHARGE_R0).powf(-run.cpow - 1.0) };
    for n in pr.part_pins[i][0] as usize..pr.part_pins[i][1] as usize {
        if pr.pin_net[n] as usize >= pr.n_real {
            continue;
        }
        let o = pr.pin_of(n, r);
        for a in 0..2 {
            let q = p[a] + o[a];
            e += k(q - pr.inner[a]) + k(pr.inner[a + 2] - q);
            g[a] += dk(pr.inner[a + 2] - q) - dk(q - pr.inner[a]);
        }
    }
    let s = run.charge * run.cedge;
    (s * e, [s * run.cpow / super::CHARGE_R0 * g[0], s * run.cpow / super::CHARGE_R0 * g[1]])
}

/// The energy of all the charges of a placement.
pub fn charge(pr: &Problem, run: &Run, pos: &[V2], turn: &[u32]) -> f32 {
    let mut e = 0.0;
    for i in 0..pr.np {
        if pr.movable[i] {
            e += part_edge(pr, run, i, pos[i], turn[i]).0;
        }
        for j in i + 1..pr.np {
            if pr.side[i] & pr.side[j] != 0 && (pr.movable[i] || pr.movable[j]) {
                e += pair_charge(pr, run, i, pos[i], turn[i], j, pos[j], turn[j]).0;
            }
        }
    }
    e
}

impl Cand<'_> {
    fn sched(&self) -> [f32; 3] {
        let r = self.run;
        let t = self.it as f32 / r.iters as f32;
        [r.gamma0 * (r.gamma1 / r.gamma0).powf(t), r.lam0 * (r.lam1 / r.lam0).powf(t), r.lr0 * (r.lr1 / r.lr0).powf(t)]
    }

    fn pin(&self, k: usize) -> V2 {
        let i = self.pr.pin_part[k] as usize;
        let o = self.pr.pin_of(k, self.turn[i]);
        [self.pos[i][0] + o[0], self.pos[i][1] + o[1]]
    }

    fn bx(&self, i: usize, r: u32, at: V2) -> (V2, V2) {
        let e = self.pr.ext_of(i, r);
        ([at[0] + e[0], at[1] + e[1]], [at[0] + e[2], at[1] + e[3]])
    }

    fn net_agg(&mut self) {
        let ig = 1.0 / self.sched()[0];
        for n in 0..self.pr.nn() {
            let [s, e] = self.pr.net_range[n];
            let mut mx = [-1e30f32; 4];
            for q in s..e {
                let p = quad(self.pin(self.pr.net_pins[q as usize] as usize));
                for a in 0..4 {
                    mx[a] = mx[a].max(p[a]);
                }
            }
            let mut sm = [0f32; 4];
            for q in s..e {
                let p = quad(self.pin(self.pr.net_pins[q as usize] as usize));
                for a in 0..4 {
                    sm[a] += ((p[a] - mx[a]) * ig).exp();
                }
            }
            self.agg[n] = [mx, sm];
        }
    }

    fn step(&mut self) {
        let pr = self.pr;
        let [gamma, lam, lr] = self.sched();
        let ig = 1.0 / gamma;
        let inner = pr.inner;
        let t = (self.it + 1) as f32;
        for i in 0..pr.np {
            let pc = self.pos[i];
            if !pr.movable[i] {
                self.nxt[i] = pc;
                continue;
            }
            let r = self.turn[i];
            let mut g = [0f32; 2];
            let [s, e] = pr.part_pins[i];
            for k in s as usize..e as usize {
                let n = pr.pin_net[k] as usize;
                let o = pr.pin_of(k, r);
                let p = quad([pc[0] + o[0], pc[1] + o[1]]);
                let [mx, sm] = self.agg[n];
                let ex: Vec<f32> = (0..4).map(|a| ((p[a] - mx[a]) * ig).exp() / sm[a]).collect();
                g[0] += pr.net_w[n] * (ex[0] - ex[1]);
                g[1] += pr.net_w[n] * (ex[2] - ex[3]);
            }
            let (alo, ahi) = self.bx(i, r, pc);
            let ca = [(alo[0] + ahi[0]) * 0.5, (alo[1] + ahi[1]) * 0.5];
            for j in 0..pr.np {
                if j == i || pr.side[i] & pr.side[j] == 0 {
                    continue;
                }
                let cg = pair_charge(pr, self.run, i, pc, r, j, self.pos[j], self.turn[j]).1;
                g[0] += cg[0];
                g[1] += cg[1];
                let (blo, bhi) = self.bx(j, self.turn[j], self.pos[j]);
                let o = [ahi[0].min(bhi[0]) - alo[0].max(blo[0]), ahi[1].min(bhi[1]) - alo[1].max(blo[1])];
                if o[0] <= 0.0 || o[1] <= 0.0 {
                    continue;
                }
                let mut dd = [ca[0] - (blo[0] + bhi[0]) * 0.5, ca[1] - (blo[1] + bhi[1]) * 0.5];
                if dd == [0.0, 0.0] {
                    dd = if i > j { [1.0, -1.0] } else { [-1.0, 1.0] };
                }
                let sg = |v: f32| if v > 0.0 { 1.0 } else if v < 0.0 { -1.0 } else { 0.0 };
                g[0] -= lam * o[1] * sg(dd[0]);
                g[1] -= lam * o[0] * sg(dd[1]);
            }
            let eg = part_edge(pr, self.run, i, pc, r).1;
            g[0] += eg[0];
            g[1] += eg[1];
            let h = pr.halo[i];
            let body = pr.body_at(i, pc, r);
            for (b, _) in pr.blocks[..pr.gpu_blocks()].iter().filter(|b| b.1 & pr.sides(i) != 0) {
                let o = [body[2].min(b[2]) - body[0].max(b[0]), body[3].min(b[3]) - body[1].max(b[1])];
                if o[0] <= 0.0 || o[1] <= 0.0 {
                    continue;
                }
                // The axis it reaches in least: pushed out along that one.
                let a = (o[1] < o[0]) as usize;
                g[a] -= lam * o[1 - a] * if ca[a] - (b[a] + b[a + 2]) * 0.5 >= 0.0 { 1.0 } else { -1.0 };
            }
            for a in 0..2 {
                let (lo, hi) = (alo[a] + h, ahi[a] - h);
                g[a] += 2.0 * self.run.mu * ((hi - inner[a + 2]).max(0.0) - (inner[a] - lo).max(0.0));
            }
            let m = self.adam[i];
            let mut out = [0f32; 4];
            for a in 0..2 {
                let mm = 0.9 * m[a] + 0.1 * g[a];
                let vv = 0.999 * m[a + 2] + 0.001 * g[a] * g[a];
                let mh = mm / (1.0 - 0.9f32.powf(t));
                let vh = vv / (1.0 - 0.999f32.powf(t));
                let v = pc[a] - lr * mh / (vh.sqrt() + 1e-6);
                let e = pr.ext_of(i, r);
                let (lo, hi) = (inner[a] - (e[a] + h), inner[a + 2] - (e[a + 2] - h));
                self.nxt[i][a] = if lo > hi { (lo + hi) * 0.5 } else { v.clamp(lo, hi) };
                out[a] = mm;
                out[a + 2] = vv;
            }
            self.adam[i] = out;
        }
        std::mem::swap(&mut self.pos, &mut self.nxt);
    }

    fn part_cost(&self, i: usize, r: u32, lam: f32) -> f32 {
        let pr = self.pr;
        let pc = self.pos[i];
        let [s, e] = pr.part_pins[i];
        let mut cost = 0.0;
        for k in s as usize..e as usize {
            let n = pr.pin_net[k];
            if (s as usize..k).any(|k2| pr.pin_net[k2] == n) {
                continue;
            }
            let (mut lo, mut hi) = ([1e30f32; 2], [-1e30f32; 2]);
            let [ns, ne] = pr.net_range[n as usize];
            for q in ns..ne {
                let pk = pr.net_pins[q as usize] as usize;
                let p = if pr.pin_part[pk] as usize == i {
                    let o = pr.pin_of(pk, r);
                    [pc[0] + o[0], pc[1] + o[1]]
                } else {
                    self.pin(pk)
                };
                for a in 0..2 {
                    lo[a] = lo[a].min(p[a]);
                    hi[a] = hi[a].max(p[a]);
                }
            }
            cost += pr.net_w[n as usize] * (hi[0] - lo[0] + hi[1] - lo[1]);
        }
        let (alo, ahi) = self.bx(i, r, pc);
        let mut ov = 0.0;
        for j in 0..pr.np {
            if j == i || pr.side[i] & pr.side[j] == 0 {
                continue;
            }
            let (blo, bhi) = self.bx(j, self.turn[j], self.pos[j]);
            ov += overlap(alo, ahi, blo, bhi);
            cost += pair_charge(pr, self.run, i, pc, r, j, self.pos[j], self.turn[j]).0;
        }
        ov += pr.block_overlap(i, pc, r, pr.gpu_blocks());
        cost += part_edge(pr, self.run, i, pc, r).0;
        let h = pr.halo[i];
        let mut out = 0.0;
        for a in 0..2 {
            let d = (pr.inner[a] - (alo[a] + h)).max(0.0) + ((ahi[a] - h) - pr.inner[a + 2]).max(0.0);
            out += d * d;
        }
        cost + lam * ov + self.run.mu * out
    }

    fn rotate(&mut self) {
        let lam = self.sched()[1];
        for i in 0..self.pr.np {
            if !self.pr.movable[i] {
                continue;
            }
            let now = self.turn[i];
            let (mut best, mut bc) = (now, self.part_cost(i, now, lam) - 1e-3);
            for r in 0..4 {
                if r != now {
                    let k = self.part_cost(i, r, lam);
                    if k < bc {
                        bc = k;
                        best = r;
                    }
                }
            }
            self.turn[i] = best;
        }
    }
}

/// Exact figures of one placement: weighted half-perimeter wire, overlap of the boxes, area of
/// the bodies outside the board, and the total the candidates are ranked by.
pub fn score(pr: &Problem, pos: &[V2], turn: &[u32], penalty: f32) -> [f32; 4] {
    let pin = |k: usize| {
        let i = pr.pin_part[k] as usize;
        let o = pr.pin_of(k, turn[i]);
        [pos[i][0] + o[0], pos[i][1] + o[1]]
    };
    let bx = |i: usize| {
        let e = pr.ext_of(i, turn[i]);
        ([pos[i][0] + e[0], pos[i][1] + e[1]], [pos[i][0] + e[2], pos[i][1] + e[3]])
    };
    let mut wire = 0.0;
    for n in 0..pr.nn() {
        let (mut lo, mut hi) = ([1e30f32; 2], [-1e30f32; 2]);
        let [s, e] = pr.net_range[n];
        for q in s..e {
            let p = pin(pr.net_pins[q as usize] as usize);
            for a in 0..2 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
        wire += pr.net_w[n] * (hi[0] - lo[0] + hi[1] - lo[1]);
    }
    let (mut ov, mut oh) = (0.0, 0.0);
    for i in 0..pr.np {
        let (alo, ahi) = bx(i);
        for j in i + 1..pr.np {
            if pr.side[i] & pr.side[j] == 0 || (!pr.movable[i] && !pr.movable[j]) {
                continue;
            }
            ov += pr.pair_overlap(i, pos[i], turn[i], j, pos[j], turn[j]);
        }
        if pr.movable[i] {
            ov += pr.block_overlap(i, pos[i], turn[i], pr.gpu_blocks());
            let h = pr.halo[i];
            let (lo, hi) = ([alo[0] + h, alo[1] + h], [ahi[0] - h, ahi[1] - h]);
            let a = (hi[0] - lo[0]).max(0.0) * (hi[1] - lo[1]).max(0.0);
            oh += a - overlap(lo, hi, [pr.inner[0], pr.inner[1]], [pr.inner[2], pr.inner[3]]);
        }
    }
    [wire, ov, oh, wire + penalty * (ov + oh)]
}

pub fn run(pr: &Problem, run: &Run, pos0: &[V2], turn0: &[u32], cands: usize) -> Out {
    let np = pr.np;
    let t0 = Instant::now();
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let mut res: Vec<(Vec<V2>, Vec<u32>, [f32; 4])> = vec![(Vec::new(), Vec::new(), [0.0; 4]); cands];
    std::thread::scope(|s| {
        for (t, chunk) in res.chunks_mut(cands.div_ceil(threads)).enumerate() {
            let base = t * cands.div_ceil(threads);
            s.spawn(move || {
                for (k, slot) in chunk.iter_mut().enumerate() {
                    let c = base + k;
                    let mut cd = Cand {
                        pr,
                        run,
                        pos: pos0[c * np..(c + 1) * np].to_vec(),
                        nxt: vec![[0.0; 2]; np],
                        turn: turn0[c * np..(c + 1) * np].to_vec(),
                        adam: vec![[0.0; 4]; np],
                        agg: vec![[[0.0; 4]; 2]; pr.nn()],
                        it: 0,
                    };
                    for k in 0..run.iters {
                        cd.net_agg();
                        cd.step();
                        if run.rot_every > 0 && k % run.rot_every == run.rot_every - 1 && (k as f32) < run.rot_until * run.iters as f32 {
                            cd.rotate();
                        }
                        cd.it += 1;
                    }
                    let mut sc = score(pr, &cd.pos, &cd.turn, run.penalty);
                    sc[3] += charge(pr, run, &cd.pos, &cd.turn);
                    *slot = (cd.pos, cd.turn, sc);
                }
            });
        }
    });
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let mut out = Out { pos: Vec::new(), turn: Vec::new(), score: Vec::new(), ms_descent: ms, ms_anneal: 0.0, ms, cache_err: 0.0, history: Vec::new(), ms_evolve: 0.0, lines: Vec::new() };
    for (p, t, s) in res {
        out.pos.extend(p);
        out.turn.extend(t);
        out.score.push(s);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The slope of the charges' energy is the energy's own: a small step along it changes the
    /// energy by what the slope says. And charges of different nets push apart.
    #[test]
    fn the_charges_slope_is_the_energys() {
        let text = crate::synth::board(&crate::synth::SynthParams { parts: 30, seed: 8, ..Default::default() });
        let (board, _) = crate::kicad::parse(&text).unwrap();
        let pr = Problem::from_board(&board, 1.0);
        assert!(pr.n_real > 0 && pr.n_real <= pr.nn());
        let (held, _) = pr.read(&board);
        let (pos, turn) = super::super::starts(&pr, &held, 1, 5);
        let mut seen = 0;
        for cpow in [1.0, 2.0, 4.0] {
            let run = Run { charge: 3.0, cpow, creach: 6.0, ..Default::default() };
            for i in 0..pr.np {
                for j in 0..pr.np {
                    if i == j {
                        continue;
                    }
                    let (e, g) = pair_charge(&pr, &run, i, pos[i], turn[i], j, pos[j], turn[j]);
                    if e <= 1e-3 {
                        continue;
                    }
                    seen += 1;
                    let h = 1e-2;
                    for a in 0..2 {
                        let (mut lo, mut hi) = (pos[i], pos[i]);
                        lo[a] -= h;
                        hi[a] += h;
                        let d = (pair_charge(&pr, &run, i, hi, turn[i], j, pos[j], turn[j]).0 - pair_charge(&pr, &run, i, lo, turn[i], j, pos[j], turn[j]).0) / (2.0 * h);
                        assert!((d - g[a]).abs() <= 0.05 * g[a].abs().max(d.abs()) + 0.02, "power {cpow}, parts {i} and {j}: slope {} against {}", g[a], d);
                    }
                    // The same energy seen from the other part.
                    let back = pair_charge(&pr, &run, j, pos[j], turn[j], i, pos[i], turn[i]).0;
                    assert!((back - e).abs() < 1e-3 * e.max(1.0));
                }
            }
        }
        assert!(seen > 10, "{seen} pairs of parts in reach");
        // The edge: its slope is its energy's too, and it pushes a part off the nearer side.
        let run = Run { charge: 3.0, cpow: 1.0, creach: 30.0, cedge: 5.0, ..Default::default() };
        let mid = [(pr.inner[0] + pr.inner[2]) / 2.0, (pr.inner[1] + pr.inner[3]) / 2.0];
        let mut edged = 0;
        for i in (0..pr.np).filter(|&i| pr.movable[i]) {
            let p = [pr.inner[0] + 0.3 * (mid[0] - pr.inner[0]), pr.inner[1] + 0.6 * (mid[1] - pr.inner[1])];
            let (e, g) = part_edge(&pr, &run, i, p, 0);
            if e <= 1e-3 {
                continue;
            }
            edged += 1;
            assert!(g[0] < 0.0 && g[1] < 0.0, "part {i} near the low corner is pushed up and right: {g:?}");
            for a in 0..2 {
                let (mut lo, mut hi) = (p, p);
                lo[a] -= 1e-2;
                hi[a] += 1e-2;
                let d = (part_edge(&pr, &run, i, hi, 0).0 - part_edge(&pr, &run, i, lo, 0).0) / 2e-2;
                assert!((d - g[a]).abs() <= 0.05 * g[a].abs().max(d.abs()) + 0.02, "part {i}: edge slope {} against {}", g[a], d);
            }
        }
        assert!(edged > 5, "{edged} parts with charged pins");
        assert_eq!(part_edge(&pr, &Run { charge: 3.0, ..Default::default() }, 0, mid, 0).0, 0.0);
        // No charge, no energy.
        assert_eq!(charge(&pr, &Run::default(), &pos, &turn), 0.0);
        assert!(charge(&pr, &Run { charge: 3.0, ..Default::default() }, &pos, &turn) > 0.0);
    }

    /// A factor for each net's charge (GitHub #34): a pair of pins counts times the factors of both
    /// its nets. With every net but two at 0 the energy is that of the two alone, times both their
    /// factors; with every net at 1 it is the plain energy to the bit; and the slope stays the
    /// energy's own.
    #[test]
    fn the_nets_factors_scale_the_charge() {
        let text = crate::synth::board(&crate::synth::SynthParams { parts: 30, seed: 8, ..Default::default() });
        let (board, _) = crate::kicad::parse(&text).unwrap();
        let with = |q: &[f32]| Problem::from_board_charged(&board, 1.0, &Default::default(), Some(q));
        let plain = Problem::from_board(&board, 1.0);
        let (held, _) = plain.read(&board);
        let (pos, turn) = super::super::starts(&plain, &held, 1, 5);
        let run = Run { charge: 3.0, cpow: 1.0, creach: 30.0, ..Default::default() };
        let nb = board.nets.len();
        assert_eq!(charge(&with(&vec![1.0; nb]), &run, &pos, &turn), charge(&plain, &run, &pos, &turn));
        assert_eq!(charge(&with(&vec![0.0; nb]), &run, &pos, &turn), 0.0);
        // The two nets of the board with the most pads.
        let mut pads = vec![0usize; nb];
        for d in board.parts.iter().flat_map(|p| &p.pads).filter(|d| d.net != crate::board::NO_NET) {
            pads[d.net] += 1;
        }
        let mut by: Vec<usize> = (0..nb).collect();
        by.sort_by_key(|n| std::cmp::Reverse(pads[*n]));
        let two = |qa: f32, qb: f32| {
            let mut q = vec![0.0; nb];
            (q[by[0]], q[by[1]]) = (qa, qb);
            charge(&with(&q), &run, &pos, &turn)
        };
        let (one, six) = (two(1.0, 1.0), two(2.0, 3.0));
        assert!(one > 1e-2, "the two nets push each other: {one}");
        assert!((six - 6.0 * one).abs() < 1e-4 * six, "{six} against 6 x {one}");
        assert_eq!(two(1.0, 0.0), 0.0);
        // The slope with factors of all sorts.
        let q: Vec<f32> = (0..nb).map(|n| 0.5 * (1 + n % 4) as f32).collect();
        let pr = with(&q);
        let mut seen = 0;
        for i in 0..pr.np {
            for j in (0..pr.np).filter(|&j| j != i) {
                let (e, g) = pair_charge(&pr, &run, i, pos[i], turn[i], j, pos[j], turn[j]);
                if e <= 1e-3 {
                    continue;
                }
                seen += 1;
                for a in 0..2 {
                    let (mut lo, mut hi) = (pos[i], pos[i]);
                    lo[a] -= 1e-2;
                    hi[a] += 1e-2;
                    let d = (pair_charge(&pr, &run, i, hi, turn[i], j, pos[j], turn[j]).0 - pair_charge(&pr, &run, i, lo, turn[i], j, pos[j], turn[j]).0) / 2e-2;
                    assert!((d - g[a]).abs() <= 0.05 * g[a].abs().max(d.abs()) + 0.02, "parts {i} and {j}: slope {} against {}", g[a], d);
                }
            }
        }
        assert!(seen > 10, "{seen} pairs of parts in reach");
    }
}
