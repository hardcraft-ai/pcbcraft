// SPDX-License-Identifier: Apache-2.0
//! Placement on the GPU: many placements of one board at once, from random starts.
//!
//! Each candidate is the middles and turns of all parts. A smooth stage moves the parts down the
//! slope of wire length (log-sum-exp per net) and overlap (Adam); an annealing that never lets
//! overlap grow settles them; generations then keep the best and anneal copies of them again.
//! The best candidate is made free of overlap on the processor and put on the board.
//!
//! The work is one WGSL shader (`place.wgsl`) with six storage buffers, so that it runs the same
//! in a browser (WebGPU, `sandbox/web/gplace.js`) and natively (wgpu, crate `gplace`). This crate gives
//! the board as flat arrays for it (`Problem`, `Problem::pack`), the starts, the evolution's plan,
//! the legalizer, and on the processor the same sums as the shader to check it (`cpu`). The
//! native driver (wgpu) is the crate pcbcraft-gplace, beside the engine: the engine itself needs
//! nothing but the standard library.
//!
//! The way began as the spike `spikes/gpuplace` on the branch spike/gpu-place (PCB-350).

#[cfg(not(target_arch = "wasm32"))]
pub mod ask;
pub mod anyturn;
pub mod evo;
pub mod job;
pub mod legal;
pub mod netq;
pub mod problem;
pub mod homes;
pub mod trackless;
pub mod rows;

#[cfg(not(target_arch = "wasm32"))]
pub mod cpu;

pub use problem::Problem;

const SHADER: &str = include_str!("place.wgsl");

/// What the GPU gives: the largest storage buffer a shader may be bound to, and the memory of one
/// workgroup, bytes. By default what WebGPU promises everywhere; most GPUs give more when asked.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub binding: u64,
    pub workgroup: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { binding: 128 << 20, workgroup: 16 << 10 }
    }
}

/// The shader with the annealing's tables of this board's size. Without annealing (`annealing_off`)
/// they are of a small size, so that the module compiles on any GPU. The nets' charge factors are
/// read only when some net has one other than 1: the plain run's sums stay as they are to the bit.
pub fn shader_for(pr: &Problem, run: &Run, anneal: bool) -> String {
    let (np, nn, pn) = if anneal { (pr.np, pr.nn(), pr.max_part_nets()) } else { (96, 128, 48) };
    SHADER
        .replace("const MAX_NP = 96u;", &format!("const MAX_NP = {}u;", np.max(1)))
        .replace("const MAX_NN = 128u;", &format!("const MAX_NN = {}u;", nn.max(1)))
        .replace("const MAX_PART_NETS = 48u;", &format!("const MAX_PART_NETS = {}u;", pn.max(1)))
        .replace("const ANGLES = false;", &format!("const ANGLES = {};", run.aturn > 0.0))
        .replace("const NETQ = false;", &format!("const NETQ = {};", pr.net_charged()))
}

/// Parameters of a run.
#[derive(Clone, Debug)]
pub struct Run {
    pub cands: usize,
    pub iters: usize,
    pub gamma0: f32,
    pub gamma1: f32,
    pub lam0: f32,
    pub lam1: f32,
    pub lr0: f32,
    pub lr1: f32,
    pub mu: f32,
    pub penalty: f32,
    /// Turns are chosen every so many steps, until this share of the run.
    pub rot_every: usize,
    pub rot_until: f32,
    /// Annealing at the end: rounds, moves per candidate in a round, temperature and reach (mm)
    /// from start to end.
    pub asteps: usize,
    pub amoves: usize,
    pub t0: f32,
    pub t1: f32,
    pub r0: f32,
    pub r1: f32,
    /// Evolution after the annealing: generations, rounds of annealing for each generation's
    /// children, the share kept as the elite, and the children's temperature and reach.
    pub gens: usize,
    pub grounds: usize,
    pub elite: f32,
    pub gt0: f32,
    pub gt1: f32,
    pub gr0: f32,
    pub gr1: f32,
    /// Most of the population one line may hold (0: no limit).
    pub cap: f32,
    /// Length of a net's box: 0 Manhattan, 1 a share `diag` straight, 2 octilinear.
    pub metric: u32,
    pub diag: f32,
    /// Charge (PCB-386, a trial): every pin of a board's net carries a charge, and pins of
    /// different nets on different parts push each other apart with `charge` (mm of wire at no
    /// distance) times (1 + r/0.5 mm)^-cpow, out to `creach` mm. 0: no charge, as before. Each
    /// net's charge has a factor of its own besides (`Problem::net_q`), 1 unless said.
    pub charge: f32,
    pub cpow: f32,
    pub creach: f32,
    /// The edge of the board as a slope (PCB-393): each side of the room pushes every charged
    /// pin as so many charges standing on it straight across would. 0: no slope.
    pub cedge: f32,
    /// Any angle (PCB-395, a trial): how far a part turns per mm the smooth stage steps, radians
    /// (0: quarter turns only).
    pub aturn: f32,
    /// A warm start (PCB-389, a trial): every candidate starts where the parts stand, all but the
    /// first shaken by up to this many mm, and the run is a short one that keeps near (0: random
    /// starts and the whole search).
    pub warm: f32,
}

/// The distance (mm) at which a charge's push has its soft start.
pub const CHARGE_R0: f32 = 0.5;

impl Run {
    /// The charge as PCBCRAFT_GPLACE_CHARGE gives it: strength[,power[,reach mm[,edge]]].
    pub fn charge_from_env(&mut self) {
        if let Ok(v) = std::env::var("PCBCRAFT_GPLACE_CHARGE") {
            self.charge_from(&v);
        }
    }

    /// The charge as a text gives it (the environment's, or a request's "charge"):
    /// strength[,power[,reach mm[,edge]]].
    pub fn charge_from(&mut self, v: &str) {
        let n: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        self.charge = n.first().copied().unwrap_or(0.0).max(0.0);
        self.cpow = n.get(1).copied().unwrap_or(self.cpow).clamp(0.25, 12.0);
        self.creach = n.get(2).copied().unwrap_or(self.creach).clamp(0.5, 50.0);
        self.cedge = n.get(3).copied().unwrap_or(self.cedge).clamp(0.0, 1000.0);
    }

    /// Any angle, as the environment asks: `PCBCRAFT_GPLACE_ANGLE=degrees per mm[,rounding mm]`.
    pub fn angle_from_env(&mut self) {
        if let Ok(v) = std::env::var("PCBCRAFT_GPLACE_ANGLE") {
            self.angle_from(&v);
        }
    }

    /// Any angle as a text gives it (the environment's, or a request's "angle"): degrees per
    /// mm[,rounding mm]; nothing above zero leaves the quarter turns.
    pub fn angle_from(&mut self, v: &str) {
        self.aturn = 0.0;
        if let Some(d) = v.split(',').next().and_then(|d| d.trim().parse::<f32>().ok()).filter(|d| *d > 0.0) {
            self.aturn = d.to_radians();
        }
    }

    /// What the charge's law is worth at its reach: taken off, so that it ends at nothing there.
    pub fn charge_cut(&self) -> f32 {
        (1.0 + self.creach / CHARGE_R0).powf(-self.cpow)
    }
}

impl Default for Run {
    /// As measured on the spike (PCB-350): 1024 candidates, 1500 smooth steps, 300 rounds of
    /// annealing, 10 generations with a cap of a tenth per line.
    fn default() -> Run {
        Run {
            cands: 1024,
            iters: 1500,
            gamma0: 4.0,
            gamma1: 0.3,
            lam0: 0.02,
            lam1: 1000.0,
            lr0: 2.0,
            lr1: 0.02,
            mu: 5.0,
            penalty: 100.0,
            rot_every: 40,
            rot_until: 0.8,
            asteps: 300,
            amoves: 100,
            t0: 3.0,
            t1: 0.02,
            r0: 3.0,
            r1: 0.25,
            gens: 10,
            grounds: 100,
            elite: 0.1,
            gt0: 1.0,
            gt1: 0.02,
            gr0: 2.0,
            gr1: 0.25,
            cap: 0.1,
            metric: 0,
            diag: 0.5,
            charge: 0.0,
            cpow: 2.0,
            creach: 4.0,
            cedge: 0.0,
            aturn: 0.0,
            warm: 0.0,
        }
    }
}

/// The uniform block of the shader (`Params` in place.wgsl): 36 words, 144 bytes. A generation
/// changes words `P_ASTEPS`, `P_BREEDS` and `P_TEMP..P_TEMP + 4` (t0, t1, r0, r1).
pub fn params_words(pr: &Problem, run: &Run) -> Vec<u32> {
    let f = |x: f32| x.to_bits();
    vec![
        run.cands as u32, pr.np as u32, pr.nn() as u32, run.iters as u32,
        f(pr.inner[0]), f(pr.inner[1]), f(pr.inner[2]), f(pr.inner[3]),
        f(run.gamma0), f(run.gamma1), f(run.lam0), f(run.lam1),
        f(run.lr0), f(run.lr1), f(run.mu), f(run.penalty),
        run.amoves as u32, run.asteps as u32, run.metric, 0,
        f(run.t0), f(run.t1), f(run.r0), f(run.r1),
        f(run.diag), pr.gpu_blocks() as u32, f(run.charge), f(run.cpow),
        f(run.creach), f(run.charge_cut()), if run.charge > 0.0 { pr.n_real as u32 } else { 0 }, f(run.cedge),
        f(run.aturn), f(pr.around), 0, 0,
    ]
}
/// The words of the shader's `M`: counters, random states, turns, heat, figures, and with any
/// angle on the angles of the smooth stage with their moments (three words a part).
pub fn m_words(run: &Run, np: usize) -> usize {
    let c = run.cands;
    4 + c + 2 * c * np + 4 * c + if run.aturn > 0.0 { 3 * c * np } else { 0 }
}
pub const P_ASTEPS: usize = 17;
pub const P_BREEDS: usize = 19;
pub const P_TEMP: usize = 20;

/// One child of a generation: parents a and b (both of the elite), its slot, and the rectangle of
/// the board (mm) inside which it takes a's parts.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Breed {
    pub a: u32,
    pub b: u32,
    pub child: u32,
    pub pad: u32,
    pub rect: [f32; 4],
}

/// The evolution's buffer for the shader: the breeds (8 words each) in `cands` slots, then one
/// word per candidate, 1 if it is frozen.
pub fn evo_words(breeds: &[Breed], frozen: &[u32], cands: usize) -> Vec<u32> {
    let mut v = vec![0u32; 9 * cands.max(1)];
    for (k, b) in breeds.iter().enumerate().take(cands) {
        let r = &b.rect;
        v[8 * k..8 * k + 8].copy_from_slice(&[b.a, b.b, b.child, 0, r[0].to_bits(), r[1].to_bits(), r[2].to_bits(), r[3].to_bits()]);
    }
    for (c, f) in frozen.iter().enumerate().take(cands) {
        v[8 * cands + c] = *f;
    }
    v
}

/// The result of a run: per candidate the middles and turns of all parts and its figures
/// (wire, overlap, overhang, total).
#[derive(Clone, Debug, Default)]
pub struct Out {
    pub pos: Vec<[f32; 2]>,
    pub turn: Vec<u32>,
    pub score: Vec<[f32; 4]>,
    pub ms_descent: f64,
    pub ms_anneal: f64,
    pub ms: f64,
    /// Largest difference between the net boxes the annealing kept and boxes read anew, mm.
    pub cache_err: f32,
    pub history: Vec<[f32; 4]>,
    pub ms_evolve: f64,
    pub lines: Vec<usize>,
}

impl Out {
    /// The candidate with the least total (wire plus weighed overlap).
    pub fn best(&self) -> usize {
        (0..self.score.len()).min_by(|&a, &b| self.score[a][3].total_cmp(&self.score[b][3])).unwrap_or(0)
    }
}

/// A small random generator of its own, so that starts are the same everywhere.
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn f(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Random starts: middles anywhere on the board, half the parts turned; parts that do not move
/// stand where the board has them.
pub fn starts(pr: &Problem, held: &[[f32; 2]], cands: usize, seed: u64) -> (Vec<[f32; 2]>, Vec<u32>) {
    let np = pr.np;
    let mut rng = Rng(seed);
    let mut pos = Vec::with_capacity(cands * np);
    let mut turn = Vec::with_capacity(cands * np);
    let inner = pr.inner;
    for _ in 0..cands {
        for i in 0..np {
            if pr.movable[i] {
                pos.push([inner[0] + rng.f() * (inner[2] - inner[0]), inner[1] + rng.f() * (inner[3] - inner[1])]);
                let t = if rng.f() < 0.5 { 0 } else { (rng.next_u64() % 4) as u32 };
                turn.push(if pr.fix_turn[i] >= 0 { pr.fix_turn[i] as u32 } else { t });
            } else {
                pos.push(held[i]);
                turn.push(0);
            }
        }
    }
    (pos, turn)
}

/// Warm starts: every candidate where the parts stand at the turn they have, the parts that move
/// shaken by up to `shake` mm in all candidates but the first.
pub fn starts_warm(pr: &Problem, held: &[[f32; 2]], cands: usize, seed: u64, shake: f32) -> (Vec<[f32; 2]>, Vec<u32>) {
    let mut rng = Rng(seed);
    let mut pos = Vec::with_capacity(cands * pr.np);
    for c in 0..cands {
        for i in 0..pr.np {
            if pr.movable[i] && c > 0 {
                let p = [held[i][0] + (2.0 * rng.f() - 1.0) * shake, held[i][1] + (2.0 * rng.f() - 1.0) * shake];
                pos.push(pr.hold(i, p, 0));
            } else {
                pos.push(held[i]);
            }
        }
    }
    (pos, vec![0; cands * pr.np])
}

/// The memory of one workgroup the annealing needs for this board, bytes: the parts' middles and
/// turns, the boxes of the nets, those of one part's nets twice over, and the threads' own sums.
pub fn workgroup_bytes(pr: &Problem) -> u64 {
    (pr.np * 12 + pr.nn() * 16 + pr.max_part_nets() * 20 + 32 * 32 + 64) as u64
}

/// Why the annealing cannot take this board on this GPU, or None when it can; without it only the
/// smooth stage runs.
pub fn annealing_off(pr: &Problem, lim: &Limits) -> Option<String> {
    let need = workgroup_bytes(pr);
    (need > lim.workgroup).then(|| {
        format!(
            "annealing off, smooth placement only: {} parts and {} nets need {:.1} kB of the GPU's workgroup memory, it gives {:.1}",
            pr.np,
            pr.nn(),
            need as f64 / 1024.0,
            lim.workgroup as f64 / 1024.0
        )
    })
}

/// The most candidates of this board whose tables fit the GPU's buffers.
pub fn most_cands(pr: &Problem, lim: &Limits) -> usize {
    let (np, nn) = (pr.np as u64, pr.nn() as u64);
    // The largest of them per candidate: Adam's moments and the nets' sums and boxes.
    let per = ((np + 3 * nn) * 16).max(4 * (5 + 2 * np)).max(1);
    (lim.binding.saturating_sub(64) / per) as usize
}
