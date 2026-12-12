// SPDX-License-Identifier: Apache-2.0
//! The candidates on the GPU (wgpu: Metal on a Mac, Vulkan or DX12 elsewhere). A session keeps the
//! buffers on the GPU and runs the stages a piece at a time, so a window can draw between pieces.

use crate::problem::Problem;
use crate::Run;
use bytemuck::{Pod, Zeroable};
use std::time::Instant;
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Params {
    pub c: u32,
    pub np: u32,
    pub nn: u32,
    pub iters: u32,
    pub inner: [f32; 4],
    pub gamma0: f32,
    pub gamma1: f32,
    pub lam0: f32,
    pub lam1: f32,
    pub lr0: f32,
    pub lr1: f32,
    pub mu: f32,
    pub penalty: f32,
    pub amoves: u32,
    pub asteps: u32,
    pub metric: u32,
    pub pad1: u32,
    pub t0: f32,
    pub t1: f32,
    pub r0: f32,
    pub r1: f32,
    pub diag: f32,
    pub e: [f32; 3],
}

/// One child of a generation: parents a and b (both of the elite), its slot, and the rectangle of
/// the board (mm) inside which it takes a's parts.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Breed {
    pub a: u32,
    pub b: u32,
    pub child: u32,
    pub pad: u32,
    pub rect: [f32; 4],
}

pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub name: String,
}

pub struct Out {
    pub pos: Vec<[f32; 2]>,
    pub turn: Vec<u32>,
    pub score: Vec<[f32; 4]>,
    /// Time of the smooth placement, of the annealing, and in all.
    pub ms_descent: f64,
    pub ms_anneal: f64,
    pub ms: f64,
    /// Largest difference between the net boxes the annealing kept and boxes read anew, mm.
    pub cache_err: f32,
    /// Evolution: the figures of the best candidate before each generation and at the end, and
    /// the time of all generations.
    pub history: Vec<[f32; 4]>,
    pub ms_evolve: f64,
    /// Lines still alive after each generation.
    pub lines: Vec<usize>,
}

/// The buffers a window needs to draw the candidates straight from the GPU. `pos` holds both
/// halves of the ping-pong; `flip` says which one is now.
pub struct Views<'a> {
    pub ext: &'a wgpu::Buffer,
    pub part: &'a wgpu::Buffer,
    pub halo: &'a wgpu::Buffer,
    pub turn: &'a wgpu::Buffer,
    pub pos: [&'a wgpu::Buffer; 2],
    pub heat: &'a wgpu::Buffer,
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
    b_ext: wgpu::Buffer,
    b_halo: wgpu::Buffer,
    b_part: wgpu::Buffer,
    b_turn: wgpu::Buffer,
    b_pos: [wgpu::Buffer; 2],
    b_heat: wgpu::Buffer,
    b_score: wgpu::Buffer,
    groups: [wgpu::BindGroup; 2],
    p_agg: wgpu::ComputePipeline,
    p_step: wgpu::ComputePipeline,
    p_rot: wgpu::ComputePipeline,
    p_rot_commit: wgpu::ComputePipeline,
    p_score: wgpu::ComputePipeline,
    p_tick: wgpu::ComputePipeline,
    p_anneal: wgpu::ComputePipeline,
    p_tick_a: wgpu::ComputePipeline,
    p_nbox: wgpu::ComputePipeline,
    p_breed: wgpu::ComputePipeline,
    b_nbox: wgpu::Buffer,
    b_breeds: wgpu::Buffer,
    b_frozen: wgpu::Buffer,
    b_params: wgpu::Buffer,
    b_it: wgpu::Buffer,
    params: Params,
    /// Generations done.
    pub gen: usize,
    nn: usize,
    agg_grid: (u32, u32),
    part_grid: (u32, u32),
}

impl Gpu {
    pub fn new() -> Result<Gpu, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        Gpu::with(instance, None)
    }

    /// On an instance that may draw into a window, with an adapter that can.
    pub fn with(instance: wgpu::Instance, surface: Option<&wgpu::Surface>) -> Result<Gpu, String> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            ..Default::default()
        }))
        .map_err(|e| format!("no GPU: {e}"))?;
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("gpuplace"),
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .map_err(|e| format!("GPU: {e}"))?;
        Ok(Gpu { instance, adapter, device, queue, name: format!("{} ({:?})", info.name, info.backend) })
    }

    pub fn session(&self, pr: &Problem, run: &Run, pos0: &[[f32; 2]], turn0: &[u32]) -> Session<'_> {
        let d = &self.device;
        let (c, np, nn) = (run.cands, pr.np, pr.nn());
        let params = Params {
            c: c as u32,
            np: np as u32,
            nn: nn as u32,
            iters: run.iters as u32,
            inner: pr.inner,
            gamma0: run.gamma0,
            gamma1: run.gamma1,
            lam0: run.lam0,
            lam1: run.lam1,
            lr0: run.lr0,
            lr1: run.lr1,
            mu: run.mu,
            penalty: run.penalty,
            amoves: run.amoves as u32,
            asteps: run.asteps as u32,
            metric: run.metric,
            diag: run.diag,
            e: [0.0; 3],
            pad1: 0,
            t0: run.t0,
            t1: run.t1,
            r0: run.r0,
            r1: run.r1,
        };
        let part: Vec<[u32; 4]> = (0..np).map(|i| [pr.side[i], pr.movable[i] as u32, pr.part_pins[i][0], pr.part_pins[i][1]]).collect();
        let pins: Vec<[u32; 2]> = (0..pr.npin()).map(|k| [pr.pin_part[k], pr.pin_net[k]]).collect();
        let ro = wgpu::BufferUsages::STORAGE;
        let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST;
        let buf = |label: &str, data: &[u8], usage| d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: data, usage });
        // A storage buffer may not be empty.
        let nz = |v: &[u8]| if v.is_empty() { vec![0u8; 16] } else { v.to_vec() };
        let b_params = buf("params", bytemuck::bytes_of(&params), wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
        let b_it = buf("it", bytemuck::cast_slice(&[0u32; 4]), rw);
        let gb = pr.gpu_boxes();
        let b_ext = buf("ext", bytemuck::cast_slice(&gb), ro);
        let b_part = buf("part", bytemuck::cast_slice(&part), ro);
        let b_halo = buf("halo", bytemuck::cast_slice(&pr.halo), ro);
        let b_pins = buf("pins", &nz(bytemuck::cast_slice(&pins)), ro);
        let b_pinoff = buf("pinoff", &nz(bytemuck::cast_slice(&pr.pin_off)), ro);
        let b_netr = buf("netr", &nz(bytemuck::cast_slice(&pr.net_range)), ro);
        let b_netw = buf("netw", &nz(bytemuck::cast_slice(&pr.net_w)), ro);
        let b_netpins = buf("netpins", &nz(bytemuck::cast_slice(&pr.net_pins)), ro);
        let b_turn = buf("turn", bytemuck::cast_slice(turn0), rw);
        let b_pos = [buf("posA", bytemuck::cast_slice(pos0), rw), buf("posB", bytemuck::cast_slice(pos0), rw)];
        let b_adam = buf("adam", &vec![0u8; c * np * 16], rw);
        let b_agg = buf("agg", &vec![0u8; (c * nn * 2 * 16).max(16)], rw);
        let b_score = buf("score", &vec![0u8; c * 16], rw);
        let seeds: Vec<u32> = (0..c as u32).map(|k| k.wrapping_mul(2654435761).wrapping_add(12345)).collect();
        let b_rng = buf("rng", bytemuck::cast_slice(&seeds), rw);
        let b_heat = buf("heat", &vec![0u8; c * np * 4], rw);
        // The annealing holds a candidate in workgroup memory: MAX_NP, MAX_NN, MAX_PART_NETS in place.wgsl.
        assert!(np <= 96 && nn <= 128 && pr.max_part_nets() <= 48, "board too large for the annealing's workgroup memory ({np} parts, {nn} nets, {} nets on one part)", pr.max_part_nets());
        let b_pnr = buf("pnr", bytemuck::cast_slice(&pr.part_net_range), ro);
        let b_pnl = buf("pnl", &nz(bytemuck::cast_slice(&pr.part_nets)), ro);
        let b_nbox = buf("nbox", &vec![0u8; (c * nn * 16).max(16)], rw);
        let b_breeds = buf("breeds", &vec![0u8; c * 32], rw);
        let b_frozen = buf("frozen", &vec![0u8; c * 4], rw);

        let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("place.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("place.wgsl").into()),
        });
        let entry = |b: u32, ty: wgpu::BufferBindingType| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let mut entries = vec![entry(0, wgpu::BufferBindingType::Uniform)];
        for b in 1..23 {
            let read_only = (2..=9).contains(&b) || (18..=19).contains(&b) || (21..=22).contains(&b);
            entries.push(entry(b, wgpu::BufferBindingType::Storage { read_only }));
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
            let all = [
                &b_params, &b_it, &b_ext, &b_part, &b_halo, &b_pins, &b_pinoff, &b_netr, &b_netw, &b_netpins, &b_turn, cur, nxt, &b_adam, &b_agg, &b_score, &b_rng,
                &b_heat, &b_pnr, &b_pnl, &b_nbox, &b_breeds, &b_frozen,
            ];
            let e: Vec<wgpu::BindGroupEntry> = all.iter().enumerate().map(|(i, b)| wgpu::BindGroupEntry { binding: i as u32, resource: b.as_entire_binding() }).collect();
            d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &bgl, entries: &e })
        };
        let groups = [group(&b_pos[0], &b_pos[1]), group(&b_pos[1], &b_pos[0])];
        // Threads in groups of 64, more than 65535 groups spread over y.
        let grid = |n: usize| -> (u32, u32) {
            let g = n.div_ceil(64) as u32;
            if g <= 65535 {
                (g, 1)
            } else {
                (65535, g.div_ceil(65535))
            }
        };
        Session {
            gpu: self,
            c,
            np,
            iters: run.iters,
            asteps: run.asteps,
            rot_every: run.rot_every,
            rot_until: run.rot_until,
            k: 0,
            ka: 0,
            flip: 0,
            p_agg: pipe("net_agg"),
            p_step: pipe("step"),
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
            b_ext,
            b_halo,
            b_nbox,
            b_breeds,
            b_frozen,
            b_params,
            b_it,
            params,
            gen: 0,
            nn,
            b_part,
            b_turn,
            b_pos,
            b_heat,
            b_score,
        }
    }

    /// The whole of stage 1 at full speed, timed.
    pub fn run(&self, pr: &Problem, run: &Run, pos0: &[[f32; 2]], turn0: &[u32]) -> Out {
        let mut s = self.session(pr, run, pos0, turn0);
        // Rest between pieces when asked to work only part of the time.
        let mut since = Instant::now();
        let mut rest = |s: &Session| {
            if run.duty < 1.0 {
                s.wait();
                let busy = since.elapsed();
                let r = busy.mul_f32((1.0 - run.duty.max(0.05)) / run.duty.max(0.05));
                std::thread::sleep(r);
                since = Instant::now();
            }
        };
        let t0 = Instant::now();
        while s.descend(50) {
            rest(&s);
        }
        s.wait();
        let ms_descent = t0.elapsed().as_secs_f64() * 1000.0;
        let t1 = Instant::now();
        while s.anneal(20) {
            rest(&s);
        }
        s.wait();
        let ms_anneal = t1.elapsed().as_secs_f64() * 1000.0;
        let t2 = Instant::now();
        let mut history = Vec::new();
        let mut evo = crate::evo::Evo::new(run.gens, run.grounds, run.elite, [run.gt0, run.gt1, run.gr0, run.gr1], run.cands as u64);
        evo.cross = run.cross;
        evo.islands = run.islands;
        evo.pool = run.pool;
        evo.cap = run.cap;
        let mut lines = Vec::new();
        for _ in 0..evo.gens {
            let sc = s.scores();
            let plan = evo.plan(&sc, pr.inner);
            lines.push(evo.lines());
            history.push(sc[plan.order[0]]);
            s.begin_generation(&plan.breeds, &plan.frozen, evo.rounds, evo.t);
            while s.anneal(50) {
                rest(&s);
            }
        }
        s.wait();
        let ms_evolve = t2.elapsed().as_secs_f64() * 1000.0;
        let ms_total = t0.elapsed().as_secs_f64() * 1000.0;
        let boxes = if run.asteps > 0 { s.net_boxes() } else { Vec::new() };
        let mut o = s.finish();
        o.ms = ms_total;
        if !boxes.is_empty() {
            for c in 0..run.cands {
                for n in 0..pr.nn() {
                    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
                    let [a, b] = pr.net_range[n];
                    for q in a..b {
                        let k = pr.net_pins[q as usize] as usize;
                        let i = pr.pin_part[k] as usize;
                        let id = c * pr.np + i;
                        let off = pr.pin_off[k * 4 + o.turn[id] as usize];
                        let x = [o.pos[id][0] + off[0], o.pos[id][1] + off[1]];
                        for d in 0..2 {
                            lo[d] = lo[d].min(x[d]);
                            hi[d] = hi[d].max(x[d]);
                        }
                    }
                    let kept = boxes[c * pr.nn() + n];
                    let e = (kept[0] - lo[0]).abs().max((kept[1] - lo[1]).abs()).max((kept[2] - hi[0]).abs()).max((kept[3] - hi[1]).abs());
                    o.cache_err = o.cache_err.max(e);
                }
            }
        }
        o.ms_descent = ms_descent;
        o.ms_anneal = ms_anneal;
        o.ms_evolve = ms_evolve;
        if !history.is_empty() {
            let mut best = o.score.clone();
            best.sort_by(|a, b| a[3].total_cmp(&b[3]));
            history.push(best[0]);
        }
        o.history = history;
        o.lines = lines;
        o
    }
}

impl Session<'_> {
    pub fn views(&self) -> Views<'_> {
        Views { ext: &self.b_ext, part: &self.b_part, halo: &self.b_halo, turn: &self.b_turn, pos: [&self.b_pos[0], &self.b_pos[1]], heat: &self.b_heat }
    }

    pub fn flip(&self) -> usize {
        self.flip
    }

    /// Up to n steps of the smooth placement; false when it is done.
    pub fn descend(&mut self, n: usize) -> bool {
        if self.k >= self.iters {
            return false;
        }
        let d = &self.gpu.device;
        let mut enc = d.create_command_encoder(&Default::default());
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
                // The boxes of the nets as the smooth placement left them.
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

    /// The figures of every candidate, into the score buffer (for the view too).
    pub fn score(&self) {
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

    /// The figures of every candidate now (a small read back).
    pub fn scores(&self) -> Vec<[f32; 4]> {
        self.score();
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        let b = self.read::<[f32; 4]>(&mut enc, &self.b_score, self.c);
        self.gpu.queue.submit([enc.finish()]);
        b.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
        self.wait();
        let v = b.get_mapped_range(..).expect("range").to_vec();
        bytemuck::cast_slice(&v).to_vec()
    }

    /// Start a generation: the children made from their parents, the elite frozen, and then
    /// `rounds` rounds of annealing for the children (run them with `anneal`), cooling from t0 to t1
    /// with the reach from r0 to r1.
    pub fn begin_generation(&mut self, breeds: &[Breed], frozen: &[u32], rounds: usize, t: [f32; 4]) {
        let q = &self.gpu.queue;
        q.write_buffer(&self.b_breeds, 0, bytemuck::cast_slice(breeds));
        q.write_buffer(&self.b_frozen, 0, bytemuck::cast_slice(frozen));
        self.params.pad1 = breeds.len() as u32;
        self.params.asteps = rounds as u32;
        [self.params.t0, self.params.t1, self.params.r0, self.params.r1] = t;
        q.write_buffer(&self.b_params, 0, bytemuck::bytes_of(&self.params));
        q.write_buffer(&self.b_it, 4, bytemuck::bytes_of(&0u32));
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_bind_group(0, &self.groups[self.flip], &[]);
            pass.set_pipeline(&self.p_breed);
            let g = (breeds.len() * self.np).div_ceil(64) as u32;
            pass.dispatch_workgroups(g.min(65535), g.div_ceil(65535), 1);
        }
        q.submit([enc.finish()]);
        self.asteps = rounds;
        self.ka = 0;
        self.gen += 1;
    }

    /// The boxes of the nets as the annealing kept them, for checking against boxes read anew.
    pub fn net_boxes(&self) -> Vec<[f32; 4]> {
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        let b = self.read::<[f32; 4]>(&mut enc, &self.b_nbox, self.c * self.nn);
        self.gpu.queue.submit([enc.finish()]);
        b.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
        self.wait();
        let v = b.get_mapped_range(..).expect("range").to_vec();
        bytemuck::cast_slice(&v).to_vec()
    }

    pub fn finish(&self) -> Out {
        self.score();
        let d = &self.gpu.device;
        let mut enc = d.create_command_encoder(&Default::default());
        let pos = self.read::<[f32; 2]>(&mut enc, &self.b_pos[self.flip], self.c * self.np);
        let turn = self.read::<u32>(&mut enc, &self.b_turn, self.c * self.np);
        let score = self.read::<[f32; 4]>(&mut enc, &self.b_score, self.c);
        self.gpu.queue.submit([enc.finish()]);
        for b in [&pos, &turn, &score] {
            b.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
        }
        self.wait();
        let take = |b: &wgpu::Buffer| b.get_mapped_range(..).expect("range").to_vec();
        Out {
            pos: bytemuck::cast_slice(&take(&pos)).to_vec(),
            turn: bytemuck::cast_slice(&take(&turn)).to_vec(),
            score: bytemuck::cast_slice(&take(&score)).to_vec(),
            ms_descent: 0.0,
            ms_anneal: 0.0,
            ms: 0.0,
            cache_err: 0.0,
            history: Vec::new(),
            ms_evolve: 0.0,
            lines: Vec::new(),
        }
    }

    fn read<T>(&self, enc: &mut wgpu::CommandEncoder, src: &wgpu::Buffer, n: usize) -> wgpu::Buffer {
        let size = (n * std::mem::size_of::<T>()) as u64;
        let b = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        enc.copy_buffer_to_buffer(src, 0, &b, 0, size);
        b
    }
}
