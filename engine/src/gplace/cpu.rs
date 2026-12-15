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

impl Cand<'_> {
    fn sched(&self) -> [f32; 3] {
        let r = self.run;
        let t = self.it as f32 / r.iters as f32;
        [r.gamma0 * (r.gamma1 / r.gamma0).powf(t), r.lam0 * (r.lam1 / r.lam0).powf(t), r.lr0 * (r.lr1 / r.lr0).powf(t)]
    }

    fn pin(&self, k: usize) -> V2 {
        let i = self.pr.pin_part[k] as usize;
        let o = self.pr.pin_off[k * 4 + self.turn[i] as usize];
        [self.pos[i][0] + o[0], self.pos[i][1] + o[1]]
    }

    fn bx(&self, i: usize, r: u32, at: V2) -> (V2, V2) {
        let e = self.pr.ext[i * 4 + r as usize];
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
                let o = pr.pin_off[k * 4 + r as usize];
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
                let e = pr.ext[i * 4 + r as usize];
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
                    let o = pr.pin_off[pk * 4 + r as usize];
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
        }
        ov += pr.block_overlap(i, pc, r, pr.gpu_blocks());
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
        let o = pr.pin_off[k * 4 + turn[i] as usize];
        [pos[i][0] + o[0], pos[i][1] + o[1]]
    };
    let bx = |i: usize| {
        let e = pr.ext[i * 4 + turn[i] as usize];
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
                    let sc = score(pr, &cd.pos, &cd.turn, run.penalty);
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
