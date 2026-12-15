// SPDX-License-Identifier: Apache-2.0
//! The candidates on the GPU natively (wgpu: Metal on a Mac, Vulkan or DX12 elsewhere). A session
//! keeps the buffers on the GPU and runs the stages a piece at a time, so that a caller can show
//! the run between pieces. The browser's driver (web/gplace.js) does the same with WebGPU.

use pcbcraft::gplace::evo::Evo;
use pcbcraft::gplace::problem::Problem;
use pcbcraft::gplace::{annealing_off, evo_words, m_words, params_words, shader_for, Breed, Limits, Out, Run, P_ASTEPS, P_BREEDS, P_TEMP};
use std::time::Instant;
use wgpu::util::DeviceExt;

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub name: String,
    pub limits: Limits,
}

fn bytes(w: &[u32]) -> Vec<u8> {
    w.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn words(b: &[u8]) -> Vec<u32> {
    b.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect()
}

/// What a caller sees of the run between pieces.
pub struct Snapshot {
    /// "descent", "anneal" or "evolve", and how far the whole run is (0..1).
    pub stage: &'static str,
    pub done: f32,
    pub pos: Vec<[f32; 2]>,
    pub turn: Vec<u32>,
    pub heat: Vec<f32>,
    pub score: Vec<[f32; 4]>,
}

pub struct Session<'g> {
    gpu: &'g Gpu,
    pub c: usize,
    pub np: usize,
    pub iters: usize,
    pub asteps: usize,
    rot_every: usize,
    rot_until: f32,
    /// Steps done of the smooth placement and of the annealing.
    pub k: usize,
    pub ka: usize,
    flip: usize,
    params: Vec<u32>,
    b_params: wgpu::Buffer,
    b_evo: wgpu::Buffer,
    b_pos: [wgpu::Buffer; 2],
    b_m: wgpu::Buffer,
    groups: [wgpu::BindGroup; 2],
    p_agg: wgpu::ComputePipeline,
    p_step: wgpu::ComputePipeline,
    /// The angles of the smooth stage into the turn words, when parts may stand at any angle.
    p_ang: Option<wgpu::ComputePipeline>,
    p_rot: wgpu::ComputePipeline,
    p_rot_commit: wgpu::ComputePipeline,
    p_score: wgpu::ComputePipeline,
    p_tick: wgpu::ComputePipeline,
    p_anneal: wgpu::ComputePipeline,
    p_tick_a: wgpu::ComputePipeline,
    p_nbox: wgpu::ComputePipeline,
    p_breed: wgpu::ComputePipeline,
    agg_grid: (u32, u32),
    part_grid: (u32, u32),
    /// Generations done.
    pub gen: usize,
}

/// Threads in groups of 64, more than 65535 groups spread over y.
fn grid(n: usize) -> (u32, u32) {
    let g = n.div_ceil(64).max(1) as u32;
    if g <= 65535 {
        (g, 1)
    } else {
        (65535, g.div_ceil(65535))
    }
}

impl Gpu {
    pub fn new() -> Result<Gpu, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() }))
            .map_err(|e| format!("no GPU: {e}"))?;
        let info = adapter.get_info();
        // WebGPU's least but for the sizes of buffers and of a workgroup's memory, where the adapter
        // gives what it has: a large board with many candidates needs more than 128 MB (GitHub #31).
        let has = adapter.limits();
        let base = wgpu::Limits::default();
        let want = wgpu::Limits {
            max_storage_buffer_binding_size: has.max_storage_buffer_binding_size.max(base.max_storage_buffer_binding_size),
            max_buffer_size: has.max_buffer_size.max(base.max_buffer_size),
            max_compute_workgroup_storage_size: has.max_compute_workgroup_storage_size.max(base.max_compute_workgroup_storage_size),
            ..base
        };
        let limits = Limits { binding: (want.max_storage_buffer_binding_size as u64).min(want.max_buffer_size), workgroup: want.max_compute_workgroup_storage_size as u64 };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { label: Some("gplace"), required_limits: want, ..Default::default() }))
            .map_err(|e| format!("GPU: {e}"))?;
        Ok(Gpu { device, queue, name: format!("{} ({:?})", info.name, info.backend), limits })
    }

    /// Whether the annealing can take this board here.
    pub fn anneals(&self, pr: &Problem) -> bool {
        annealing_off(pr, &self.limits).is_none()
    }

    pub fn session(&self, pr: &Problem, run: &Run, pos0: &[[f32; 2]], turn0: &[u32]) -> Session<'_> {
        let d = &self.device;
        let (c, np, nn) = (run.cands, pr.np, pr.nn());
        let params = params_words(pr, run);
        let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST;
        let buf = |label: &str, data: &[u8], usage| d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: data, usage });
        let b_params = buf("params", &bytes(&params), wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
        let b_s = buf("S", &bytes(&pr.pack()), wgpu::BufferUsages::STORAGE);
        let b_evo = buf("E", &bytes(&evo_words(&[], &[], c)), rw);
        let posw: Vec<u32> = pos0.iter().flat_map(|p| [p[0].to_bits(), p[1].to_bits()]).collect();
        let b_pos = [buf("posA", &bytes(&posw), rw), buf("posB", &bytes(&posw), rw)];
        // W: Adam, log-sum-exp, net boxes.
        let b_w = buf("W", &vec![0u8; (c * np + 3 * c * nn).max(1) * 16], rw);
        // M: counters, random states, turns, heat, figures.
        let mut m = vec![0u32; m_words(run, np)];
        for k in 0..c {
            m[4 + k] = (k as u32).wrapping_mul(2654435761).wrapping_add(12345);
        }
        m[4 + c..4 + c + c * np].copy_from_slice(turn0);
        let b_m = buf("M", &bytes(&m), rw);

        let module = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("place.wgsl"), source: wgpu::ShaderSource::Wgsl(shader_for(pr, run, self.anneals(pr)).into()) });
        let entry = |b: u32, ty: wgpu::BufferBindingType| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let mut entries = vec![entry(0, wgpu::BufferBindingType::Uniform)];
        for b in 1..7 {
            entries.push(entry(b, wgpu::BufferBindingType::Storage { read_only: b <= 2 }));
        }
        let bgl = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &entries });
        let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&bgl)], immediate_size: 0 });
        let pipe = |name: &str| {
            d.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&layout),
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let group = |cur: &wgpu::Buffer, nxt: &wgpu::Buffer| {
            let all = [&b_params, &b_s, &b_evo, cur, nxt, &b_w, &b_m];
            let e: Vec<wgpu::BindGroupEntry> = all.iter().enumerate().map(|(i, b)| wgpu::BindGroupEntry { binding: i as u32, resource: b.as_entire_binding() }).collect();
            d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &bgl, entries: &e })
        };
        let groups = [group(&b_pos[0], &b_pos[1]), group(&b_pos[1], &b_pos[0])];
        Session {
            gpu: self,
            c,
            np,
            iters: run.iters,
            asteps: if self.anneals(pr) { run.asteps } else { 0 },
            rot_every: run.rot_every,
            rot_until: run.rot_until,
            k: 0,
            ka: 0,
            flip: 0,
            params,
            p_agg: pipe("net_agg"),
            p_step: pipe("step"),
            p_ang: (run.aturn > 0.0).then(|| pipe("ang_commit")),
            p_rot: pipe("rotate"),
            p_rot_commit: pipe("rot_commit"),
            p_score: pipe("score_all"),
            p_tick: pipe("tick"),
            p_anneal: pipe("anneal"),
            p_tick_a: pipe("tick_anneal"),
            p_nbox: pipe("net_box"),
            p_breed: pipe("breed"),
            agg_grid: grid(c * nn),
            part_grid: grid(c * np),
            groups,
            b_params,
            b_evo,
            b_pos,
            b_m,
            gen: 0,
        }
    }

    /// The whole run: the smooth stage, the annealing, the generations. `look` is called between
    /// pieces with a snapshot when `every` pieces have passed (0: never); false from it stops.
    pub fn run(&self, pr: &Problem, run: &Run, pos0: &[[f32; 2]], turn0: &[u32], every: usize, look: &mut dyn FnMut(&Snapshot) -> bool) -> Out {
        let mut s = self.session(pr, run, pos0, turn0);
        let anneal = self.anneals(pr);
        let gens = if anneal { run.gens } else { 0 };
        let total = (run.iters.div_ceil(50) + s.asteps.div_ceil(20) + gens * run.grounds.div_ceil(50)).max(1) as f32;
        let mut piece = 0usize;
        let mut go = true;
        let mut tick = |s: &Session, stage: &'static str, go: &mut bool| {
            piece += 1;
            if every > 0 && piece.is_multiple_of(every) && *go {
                *go = look(&s.snapshot(stage, piece as f32 / total));
            }
        };
        let t0 = Instant::now();
        while go && s.descend(50) {
            tick(&s, "descent", &mut go);
        }
        s.wait();
        let ms_descent = t0.elapsed().as_secs_f64() * 1000.0;
        let t1 = Instant::now();
        while go && s.anneal(20) {
            tick(&s, "anneal", &mut go);
        }
        s.wait();
        let ms_anneal = t1.elapsed().as_secs_f64() * 1000.0;
        let t2 = Instant::now();
        let mut history = Vec::new();
        let mut lines = Vec::new();
        let mut evo = Evo::new(gens, run.grounds, run.elite, [run.gt0, run.gt1, run.gr0, run.gr1], run.cands as u64);
        evo.cap = run.cap;
        for _ in 0..evo.gens {
            if !go {
                break;
            }
            let sc = s.scores();
            let plan = evo.plan(&sc, pr.inner);
            lines.push(evo.lines());
            history.push(sc[plan.order[0]]);
            s.begin_generation(&plan.breeds, &plan.frozen, evo.rounds, evo.t);
            while go && s.anneal(50) {
                tick(&s, "evolve", &mut go);
            }
        }
        s.wait();
        let mut o = s.finish();
        o.ms_descent = ms_descent;
        o.ms_anneal = ms_anneal;
        o.ms_evolve = t2.elapsed().as_secs_f64() * 1000.0;
        o.ms = t0.elapsed().as_secs_f64() * 1000.0;
        o.history = history;
        o.lines = lines;
        o
    }
}

impl Session<'_> {
    /// Up to n steps of the smooth placement; false when it is done.
    pub fn descend(&mut self, n: usize) -> bool {
        if self.k >= self.iters {
            return false;
        }
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            for _ in 0..n.min(self.iters - self.k) {
                pass.set_bind_group(0, &self.groups[self.flip], &[]);
                pass.set_pipeline(&self.p_agg);
                pass.dispatch_workgroups(self.agg_grid.0, self.agg_grid.1, 1);
                pass.set_pipeline(&self.p_step);
                pass.dispatch_workgroups(self.part_grid.0, self.part_grid.1, 1);
                self.flip ^= 1;
                pass.set_bind_group(0, &self.groups[self.flip], &[]);
                if let Some(p) = &self.p_ang {
                    pass.set_pipeline(p);
                    pass.dispatch_workgroups(self.part_grid.0, self.part_grid.1, 1);
                }
                let k = self.k;
                if self.rot_every > 0 && k % self.rot_every == self.rot_every - 1 && (k as f32) < self.rot_until * self.iters as f32 {
                    pass.set_pipeline(&self.p_rot);
                    pass.dispatch_workgroups(self.part_grid.0, self.part_grid.1, 1);
                    pass.set_pipeline(&self.p_rot_commit);
                    pass.dispatch_workgroups(self.part_grid.0, self.part_grid.1, 1);
                }
                pass.set_pipeline(&self.p_tick);
                pass.dispatch_workgroups(1, 1, 1);
                self.k += 1;
            }
        }
        self.gpu.queue.submit([enc.finish()]);
        true
    }

    /// Up to n rounds of the annealing that never adds overlap; false when it is done.
    pub fn anneal(&mut self, n: usize) -> bool {
        if self.ka >= self.asteps {
            return false;
        }
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_bind_group(0, &self.groups[self.flip], &[]);
            if self.ka == 0 {
                // The boxes of the nets as the smooth placement or the breeding left them.
                pass.set_pipeline(&self.p_nbox);
                pass.dispatch_workgroups(self.agg_grid.0, self.agg_grid.1, 1);
            }
            for _ in 0..n.min(self.asteps - self.ka) {
                pass.set_pipeline(&self.p_anneal);
                // One workgroup per candidate.
                let c = self.c as u32;
                pass.dispatch_workgroups(c.min(65535), c.div_ceil(65535), 1);
                pass.set_pipeline(&self.p_tick_a);
                pass.dispatch_workgroups(1, 1, 1);
                self.ka += 1;
            }
        }
        self.gpu.queue.submit([enc.finish()]);
        true
    }

    /// The figures of every candidate, into M.
    fn score(&self) {
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_bind_group(0, &self.groups[self.flip], &[]);
            pass.set_pipeline(&self.p_score);
            pass.dispatch_workgroups((self.c as u32).div_ceil(64), 1, 1);
        }
        self.gpu.queue.submit([enc.finish()]);
    }

    pub fn wait(&self) {
        self.gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).expect("poll");
    }

    /// Words from a buffer, a range of them.
    fn read(&self, src: &wgpu::Buffer, from: usize, n: usize) -> Vec<u32> {
        let size = (n.max(1) * 4) as u64;
        let b = self.gpu.device.create_buffer(&wgpu::BufferDescriptor { label: Some("readback"), size, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(src, (from * 4) as u64, &b, 0, size);
        self.gpu.queue.submit([enc.finish()]);
        b.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
        self.wait();
        let v = words(&b.get_mapped_range(..).expect("range"));
        v[..n].to_vec()
    }

    fn o_turn(&self) -> usize {
        4 + self.c
    }

    /// The figures of every candidate now.
    pub fn scores(&self) -> Vec<[f32; 4]> {
        self.score();
        let w = self.read(&self.b_m, self.o_turn() + 2 * self.c * self.np, 4 * self.c);
        w.as_chunks::<4>().0.iter().map(|q| [f32::from_bits(q[0]), f32::from_bits(q[1]), f32::from_bits(q[2]), f32::from_bits(q[3])]).collect()
    }

    /// Start a generation: the children made from their parents, the elite frozen, and then
    /// `rounds` rounds of annealing for the children (run them with `anneal`).
    pub fn begin_generation(&mut self, breeds: &[Breed], frozen: &[u32], rounds: usize, t: [f32; 4]) {
        let q = &self.gpu.queue;
        q.write_buffer(&self.b_evo, 0, &bytes(&evo_words(breeds, frozen, self.c)));
        self.params[P_BREEDS] = breeds.len() as u32;
        self.params[P_ASTEPS] = rounds as u32;
        for (k, v) in t.iter().enumerate() {
            self.params[P_TEMP + k] = v.to_bits();
        }
        q.write_buffer(&self.b_params, 0, &bytes(&self.params));
        q.write_buffer(&self.b_m, 4, &0u32.to_le_bytes());
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_bind_group(0, &self.groups[self.flip], &[]);
            pass.set_pipeline(&self.p_breed);
            let g = (breeds.len() * self.np).div_ceil(64).max(1) as u32;
            pass.dispatch_workgroups(g.min(65535), g.div_ceil(65535), 1);
        }
        q.submit([enc.finish()]);
        self.asteps = rounds;
        self.ka = 0;
        self.gen += 1;
    }

    pub fn snapshot(&self, stage: &'static str, done: f32) -> Snapshot {
        let (c, np) = (self.c, self.np);
        let pos = self.read(&self.b_pos[self.flip], 0, 2 * c * np).as_chunks::<2>().0.iter().map(|q| [f32::from_bits(q[0]), f32::from_bits(q[1])]).collect();
        let m = self.read(&self.b_m, self.o_turn(), 2 * c * np);
        Snapshot { stage, done, pos, turn: m[..c * np].iter().map(|t| t & 0xFFF).collect(), heat: m[c * np..].iter().map(|h| f32::from_bits(*h)).collect(), score: self.scores() }
    }

    pub fn finish(&self) -> Out {
        let s = self.snapshot("done", 1.0);
        Out { pos: s.pos, turn: s.turn, score: s.score, ..Default::default() }
    }
}

/// What a page draws of a snapshot: the best `n` candidates (by total), as JSON with the names
/// gplace.js's drawing uses (c, np, stage, done, pos, turn, heat, score).
pub fn look_json(np: usize, s: &Snapshot, n: usize) -> pcbcraft::json::Json {
    use pcbcraft::json::Json;
    let c = s.score.len();
    let mut order: Vec<usize> = (0..c).collect();
    order.sort_by(|a, b| s.score[*a][3].total_cmp(&s.score[*b][3]));
    order.truncate(n.max(1));
    let num = |v: f32| Json::Num(v as f64);
    let mut pos = Vec::new();
    let mut turn = Vec::new();
    let mut heat = Vec::new();
    let mut score = Vec::new();
    for &k in &order {
        for i in 0..np {
            let id = k * np + i;
            pos.push(num(s.pos[id][0]));
            pos.push(num(s.pos[id][1]));
            turn.push(Json::Num(s.turn[id] as f64));
            heat.push(num(s.heat.get(id).copied().unwrap_or(0.0)));
        }
        score.extend(s.score[k].iter().map(|v| num(*v)));
    }
    Json::obj(vec![
        ("stage", s.stage.into()),
        ("done", (s.done as f64).into()),
        ("c", order.len().into()),
        ("np", np.into()),
        ("pos", Json::Arr(pos)),
        ("turn", Json::Arr(turn)),
        ("heat", Json::Arr(heat)),
        ("score", Json::Arr(score)),
    ])
}
