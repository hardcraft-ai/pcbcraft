// SPDX-License-Identifier: Apache-2.0
//! The candidates on the GPU (wgpu: Metal on a Mac, Vulkan or DX12 elsewhere).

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
}

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pub name: String,
}

pub struct Out {
    pub pos: Vec<[f32; 2]>,
    pub turn: Vec<u32>,
    pub score: Vec<[f32; 4]>,
    pub ms: f64,
}

impl Gpu {
    pub fn new() -> Result<Gpu, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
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
        Ok(Gpu { device, queue, name: format!("{} ({:?})", info.name, info.backend) })
    }

    pub fn run(&self, pr: &Problem, run: &Run, pos0: &[[f32; 2]], turn0: &[u32]) -> Out {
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
        };
        let part: Vec<[u32; 4]> = (0..np).map(|i| [pr.side[i], pr.movable[i] as u32, pr.part_pins[i][0], pr.part_pins[i][1]]).collect();
        let pins: Vec<[u32; 2]> = (0..pr.npin()).map(|k| [pr.pin_part[k], pr.pin_net[k]]).collect();
        let ro = wgpu::BufferUsages::STORAGE;
        let rw = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST;
        let buf = |label: &str, data: &[u8], usage| d.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: data, usage });
        // A storage buffer may not be empty.
        let nz = |v: &[u8]| if v.is_empty() { vec![0u8; 16] } else { v.to_vec() };
        let b_params = buf("params", bytemuck::bytes_of(&params), wgpu::BufferUsages::UNIFORM);
        let b_it = buf("it", bytemuck::cast_slice(&[0u32; 4]), rw);
        let b_ext = buf("ext", bytemuck::cast_slice(&pr.ext), ro);
        let b_part = buf("part", bytemuck::cast_slice(&part), ro);
        let b_halo = buf("halo", bytemuck::cast_slice(&pr.halo), ro);
        let b_pins = buf("pins", &nz(bytemuck::cast_slice(&pins)), ro);
        let b_pinoff = buf("pinoff", &nz(bytemuck::cast_slice(&pr.pin_off)), ro);
        let b_netr = buf("netr", &nz(bytemuck::cast_slice(&pr.net_range)), ro);
        let b_netw = buf("netw", &nz(bytemuck::cast_slice(&pr.net_w)), ro);
        let b_netpins = buf("netpins", &nz(bytemuck::cast_slice(&pr.net_pins)), ro);
        let b_turn = buf("turn", bytemuck::cast_slice(turn0), rw);
        let b_a = buf("posA", bytemuck::cast_slice(pos0), rw);
        let b_b = buf("posB", bytemuck::cast_slice(pos0), rw);
        let b_adam = buf("adam", &vec![0u8; c * np * 16], rw);
        let b_agg = buf("agg", &vec![0u8; (c * nn * 2 * 16).max(16)], rw);
        let b_score = buf("score", &vec![0u8; c * 16], rw);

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
        for b in 1..16 {
            let read_only = (2..=9).contains(&b);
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
        let (p_agg, p_step, p_rot, p_score, p_tick) = (pipe("net_agg"), pipe("step"), pipe("rotate"), pipe("score_all"), pipe("tick"));
        let group = |cur: &wgpu::Buffer, nxt: &wgpu::Buffer| {
            let all = [&b_params, &b_it, &b_ext, &b_part, &b_halo, &b_pins, &b_pinoff, &b_netr, &b_netw, &b_netpins, &b_turn, cur, nxt, &b_adam, &b_agg, &b_score];
            let e: Vec<wgpu::BindGroupEntry> = all.iter().enumerate().map(|(i, b)| wgpu::BindGroupEntry { binding: i as u32, resource: b.as_entire_binding() }).collect();
            d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &bgl, entries: &e })
        };
        let groups = [group(&b_a, &b_b), group(&b_b, &b_a)];
        // Threads in groups of 64, more than 65535 groups spread over y.
        let grid = |n: usize| -> (u32, u32) {
            let g = n.div_ceil(64) as u32;
            if g <= 65535 { (g, 1) } else { (65535, g.div_ceil(65535)) }
        };
        let (ax, ay) = grid(c * nn);
        let (sx, sy) = grid(c * np);

        let t0 = Instant::now();
        let mut flip = 0;
        let chunk = 50;
        let mut k = 0;
        while k < run.iters {
            let mut enc = d.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                for _ in 0..chunk.min(run.iters - k) {
                    pass.set_bind_group(0, &groups[flip], &[]);
                    pass.set_pipeline(&p_agg);
                    pass.dispatch_workgroups(ax, ay, 1);
                    pass.set_pipeline(&p_step);
                    pass.dispatch_workgroups(sx, sy, 1);
                    flip ^= 1;
                    pass.set_bind_group(0, &groups[flip], &[]);
                    if run.rot_every > 0 && k % run.rot_every == run.rot_every - 1 && (k as f32) < run.rot_until * run.iters as f32 {
                        pass.set_pipeline(&p_rot);
                        pass.dispatch_workgroups(sx, sy, 1);
                    }
                    pass.set_pipeline(&p_tick);
                    pass.dispatch_workgroups(1, 1, 1);
                    k += 1;
                }
            }
            self.queue.submit([enc.finish()]);
        }
        let mut enc = d.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_bind_group(0, &groups[flip], &[]);
            pass.set_pipeline(&p_score);
            pass.dispatch_workgroups(c.div_ceil(64) as u32, 1, 1);
        }
        let cur = if flip == 0 { &b_a } else { &b_b };
        let pos = self.read::<[f32; 2]>(&mut enc, cur, c * np);
        let turn = self.read::<u32>(&mut enc, &b_turn, c * np);
        let score = self.read::<[f32; 4]>(&mut enc, &b_score, c);
        self.queue.submit([enc.finish()]);
        let get = |b: &wgpu::Buffer| {
            b.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
        };
        get(&pos);
        get(&turn);
        get(&score);
        d.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).expect("poll");
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let take = |b: &wgpu::Buffer| b.get_mapped_range(..).expect("range").to_vec();
        Out {
            pos: bytemuck::cast_slice(&take(&pos)).to_vec(),
            turn: bytemuck::cast_slice(&take(&turn)).to_vec(),
            score: bytemuck::cast_slice(&take(&score)).to_vec(),
            ms,
        }
    }

    fn read<T>(&self, enc: &mut wgpu::CommandEncoder, src: &wgpu::Buffer, n: usize) -> wgpu::Buffer {
        let size = (n * std::mem::size_of::<T>()) as u64;
        let b = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        enc.copy_buffer_to_buffer(src, 0, &b, 0, size);
        b
    }
}
