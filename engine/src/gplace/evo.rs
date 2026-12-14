// SPDX-License-Identifier: Apache-2.0
//! Evolution over the candidates on the GPU. After each generation's annealing the candidates are
//! ranked; the best share is the elite, kept as it is (frozen: neither annealed nor overwritten, so
//! the best never gets worse). Every other slot gets a child of two parents from the elite: a
//! rectangle of the board is drawn, the child takes the parts that stand inside it on the first
//! parent from that parent and the rest from the second. Whole groups of parts pass on together;
//! where the two halves meet, parts overlap, and the child's annealing clears that.

use super::Breed;

pub struct Evo {
    pub gens: usize,
    /// Rounds of annealing for the children of a generation.
    pub rounds: usize,
    /// Share of the population that is the elite.
    pub elite: f32,
    /// Temperature and reach of the children's annealing, from start to end: t0, t1, r0, r1.
    pub t: [f32; 4],
    /// Cross the parents; without (the default, better on the spike), a child is a copy of its first parent.
    pub cross: bool,
    /// Islands: the population is split into this many parts, each with its own elite and its own
    /// children, so that one line does not take over all of it.
    pub islands: usize,
    /// Share of the population (best first) the parents come from; 0: the elite.
    pub pool: f32,
    /// Most of the population one line (the descendants of one candidate after the annealing) may
    /// hold; 0: no limit.
    pub cap: f32,
    /// The line of every candidate: whose descendant it is.
    pub line: Vec<u32>,
    rng: u64,
}

pub struct Plan {
    pub breeds: Vec<Breed>,
    pub frozen: Vec<u32>,
    /// Candidates from best to worst.
    pub order: Vec<usize>,
    pub n_elite: usize,
}

impl Evo {
    pub fn new(gens: usize, rounds: usize, elite: f32, t: [f32; 4], seed: u64) -> Evo {
        Evo { gens, rounds, elite, t, cross: false, islands: 1, pool: 0.0, cap: 0.1, line: Vec::new(), rng: seed ^ 0x45564F }
    }

    fn next(&mut self) -> u64 {
        self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Of two of the first `n` drawn at random, the better: good parents more often, not only the best.
    fn parent(&mut self, n: usize) -> usize {
        let a = (self.next() % n as u64) as usize;
        let b = (self.next() % n as u64) as usize;
        a.min(b)
    }

    /// How many lines are still alive.
    pub fn lines(&self) -> usize {
        let mut v = self.line.clone();
        v.sort_unstable();
        v.dedup();
        v.len()
    }

    /// The next generation from the figures of this one (`inner`: where parts may stand, mm).
    pub fn plan(&mut self, scores: &[[f32; 4]], inner: [f32; 4]) -> Plan {
        let c = scores.len();
        if self.line.len() != c {
            self.line = (0..c as u32).collect();
        }
        let old = self.line.clone();
        let limit = if self.cap > 0.0 { ((self.cap * c as f32).ceil() as usize).max(1) } else { usize::MAX };
        let mut count = vec![0usize; c];
        let rank = |v: &mut Vec<usize>| v.sort_by(|a, b| scores[*a][3].total_cmp(&scores[*b][3]));
        let mut order: Vec<usize> = (0..c).collect();
        rank(&mut order);
        let islands = self.islands.clamp(1, c / 2);
        let mut frozen = vec![0u32; c];
        let mut breeds = Vec::with_capacity(c);
        let mut n_elite = 0;
        let (w, h) = (inner[2] - inner[0], inner[3] - inner[1]);
        for k in 0..islands {
            let mut isl: Vec<usize> = (k * c / islands..(k + 1) * c / islands).collect();
            rank(&mut isl);
            let ne = ((isl.len() as f32 * self.elite).round() as usize).clamp(2, isl.len());
            n_elite += ne;
            for &e in &isl[..ne] {
                frozen[e] = 1;
                count[old[e] as usize] += 1;
            }
            let np = if self.pool > 0.0 { ((isl.len() as f32 * self.pool).round() as usize).clamp(2, isl.len()) } else { ne };
            for &child in &isl[ne..] {
                let mut pa = self.parent(np);
                // A line that holds its share already gives way: another draw, and at last the best of
                // a line that has room.
                if count[old[isl[pa]] as usize] >= limit {
                    let mut found = false;
                    for _ in 0..20 {
                        pa = self.parent(np);
                        if count[old[isl[pa]] as usize] < limit {
                            found = true;
                            break;
                        }
                    }
                    if !found {
                        pa = (0..isl.len()).find(|&r| count[old[isl[r]] as usize] < limit).unwrap_or(pa);
                    }
                }
                count[old[isl[pa]] as usize] += 1;
                self.line[child] = old[isl[pa]];
                let mut pb = self.parent(np);
                if pb == pa {
                    pb = (pa + 1) % np;
                }
                let (rw, rh) = (w * (0.3 + 0.5 * self.unit()), h * (0.3 + 0.5 * self.unit()));
                let x = inner[0] + self.unit() * (w - rw);
                let y = inner[1] + self.unit() * (h - rh);
                // Without crossing: a rectangle round the whole board, so every part comes from a.
                let (x, y, rw, rh) = if self.cross { (x, y, rw, rh) } else { (inner[0] - 1e4, inner[1] - 1e4, 3e4, 3e4) };
                breeds.push(Breed { a: isl[pa] as u32, b: isl[pb] as u32, child: child as u32, pad: 0, rect: [x, y, x + rw, y + rh] });
            }
        }
        // A child that is also some parent's source this generation would be read and written at
        // once on the GPU: it lives on unchanged instead (frozen), and its own breed is dropped.
        let sources: std::collections::HashSet<u32> = breeds.iter().flat_map(|b| [b.a, b.b]).collect();
        breeds.retain(|b| {
            if sources.contains(&b.child) {
                frozen[b.child as usize] = 1;
                self.line[b.child as usize] = old[b.child as usize];
                false
            } else {
                true
            }
        });
        Plan { breeds, frozen, order, n_elite }
    }
}
