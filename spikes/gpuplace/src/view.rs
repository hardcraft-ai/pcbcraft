// SPDX-License-Identifier: Apache-2.0
//! A window onto stage 1: every candidate a board in a grid, drawn from the GPU's own buffers
//! between pieces of the run, the parts coloured by how much they move. At the end the best ten
//! are framed in gold and the winner is drawn large. R runs again from new starts, F fills the
//! screen, Esc closes.

use crate::gpu::{Gpu, Session};
use crate::problem::Problem;
use crate::Run;
use bytemuck::{Pod, Zeroable};
use std::sync::Arc;
use std::time::Instant;
use wgpu::util::DeviceExt;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ViewU {
    win: [f32; 2],
    cell: [f32; 2],
    grid: [f32; 2],
    origin: [f32; 2],
    board: [f32; 4],
    focus: [f32; 4],
    c: u32,
    np: u32,
    winner: u32,
    pad0: u32,
    fade: f32,
    show: f32,
    pad1: f32,
    pad2: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Wait,
    Descend,
    Anneal,
    Evolve,
    Done,
}

pub type Starts<'a> = dyn Fn(u64) -> (Vec<[f32; 2]>, Vec<u32>) + 'a;

struct Draw {
    groups: [wgpu::BindGroup; 2],
    view: wgpu::Buffer,
    cand: wgpu::Buffer,
}

struct App<'g> {
    gpu: &'g Gpu,
    pr: &'g Problem,
    run: &'g Run,
    starts: &'g Starts<'g>,
    seed: u64,
    board: [f32; 4],
    secs: f32,
    window: Option<Arc<Window>>,
    surface: Option<wgpu::Surface<'static>>,
    config: Option<wgpu::SurfaceConfiguration>,
    layout: Option<wgpu::BindGroupLayout>,
    pipes: Vec<wgpu::RenderPipeline>,
    session: Option<Session<'g>>,
    draw: Option<Draw>,
    phase: Phase,
    since: Instant,
    winner: u32,
    best: f32,
    legal: usize,
    /// Where to keep pictures of the run, and how many are taken; the window closes after the last.
    shots: Option<std::path::PathBuf>,
    taken: usize,
    /// Evolution after the annealing: the plan maker, and the best wire before each generation.
    evo: Option<crate::evo::Evo>,
    history: Vec<f32>,
}

pub fn show(gpu: &Gpu, pr: &Problem, run: &Run, starts: &Starts<'_>, seed: u64, board: [f32; 4], secs: f32, shots: Option<std::path::PathBuf>) -> Result<(), String> {
    let el = EventLoop::new().map_err(|e| e.to_string())?;
    let mut app = App {
        gpu,
        pr,
        run,
        starts,
        seed,
        board,
        secs,
        window: None,
        surface: None,
        config: None,
        layout: None,
        pipes: Vec::new(),
        session: None,
        draw: None,
        phase: Phase::Wait,
        since: Instant::now(),
        winner: 0,
        best: 0.0,
        legal: 0,
        shots,
        taken: 0,
        evo: None,
        history: Vec::new(),
    };
    el.run_app(&mut app).map_err(|e| e.to_string())
}

impl<'g> App<'g> {
    fn start(&mut self) {
        let (pos, turn) = (self.starts)(self.seed);
        let s = self.gpu.session(self.pr, self.run, &pos, &turn);
        let d = &self.gpu.device;
        let v = s.views();
        let view = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("view"),
            size: std::mem::size_of::<ViewU>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cand = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("cand"),
            contents: &vec![0u8; self.run.cands * 16],
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let layout = self.layout.as_ref().unwrap();
        let group = |pos: &wgpu::Buffer| {
            let all = [&view, v.ext, v.part, v.halo, v.turn, pos, v.heat, &cand];
            let e: Vec<wgpu::BindGroupEntry> = all.iter().enumerate().map(|(i, b)| wgpu::BindGroupEntry { binding: i as u32, resource: b.as_entire_binding() }).collect();
            d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &e })
        };
        let groups = [group(v.pos[0]), group(v.pos[1])];
        self.draw = Some(Draw { groups, view, cand });
        self.session = Some(s);
        self.phase = Phase::Wait;
        self.since = Instant::now();
        self.evo = None;
        self.history.clear();
        self.winner = 0;
    }

    /// The figures of every candidate for the drawing: rank share, place among the best ten (at the
    /// end), elite (1), the hue of its line (-1 before the evolution).
    fn mark(&mut self, scores: &[[f32; 4]], frozen: Option<&[u32]>, ten: bool) -> Vec<usize> {
        let c = scores.len();
        let mut order: Vec<usize> = (0..c).collect();
        order.sort_by(|a, b| scores[*a][3].total_cmp(&scores[*b][3]));
        let mut cand = vec![[0f32; 4]; c];
        for (r, &k) in order.iter().enumerate() {
            let hue = self.evo.as_ref().map_or(-1.0, |e| ((e.line[k] as f32 * 0.618_034) % 1.0));
            let elite = frozen.map_or(0.0, |f| f[k] as f32);
            cand[k] = [r as f32 / c as f32, if ten && r < 10 { r as f32 + 1.0 } else { 0.0 }, elite, hue];
        }
        self.gpu.queue.write_buffer(&self.draw.as_ref().unwrap().cand, 0, bytemuck::cast_slice(&cand));
        order
    }

    /// The next generation, or the end when all are run.
    fn generation(&mut self) {
        let s = self.session.as_ref().unwrap();
        let sc = s.scores();
        let evo = self.evo.as_mut().unwrap();
        if self.history.len() >= evo.gens {
            self.history.push(sc.iter().map(|x| x[3]).fold(f32::MAX, f32::min));
            self.end(&sc);
            return;
        }
        let plan = evo.plan(&sc, self.pr.inner);
        self.history.push(sc[plan.order[0]][3]);
        let (rounds, t) = (evo.rounds, evo.t);
        self.mark(&sc, Some(&plan.frozen), false);
        self.session.as_mut().unwrap().begin_generation(&plan.breeds, &plan.frozen, rounds, t);
    }

    fn end(&mut self, sc: &[[f32; 4]]) {
        let order = self.mark(sc, None, true);
        self.winner = order[0] as u32;
        self.best = sc[order[0]][0];
        self.legal = sc.iter().filter(|x| x[1] + x[2] < 0.01).count();
        self.phase = Phase::Done;
        self.since = Instant::now();
    }

    fn pipelines(&mut self, format: wgpu::TextureFormat) {
        let d = &self.gpu.device;
        let module = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("view.wgsl"), source: wgpu::ShaderSource::Wgsl(include_str!("view.wgsl").into()) });
        let entry = |b: u32| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: if b == 0 { wgpu::BufferBindingType::Uniform } else { wgpu::BufferBindingType::Storage { read_only: true } },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let entries: Vec<_> = (0..8).map(entry).collect();
        let bgl = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &entries });
        let pl = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&bgl)], immediate_size: 0 });
        let targets = [Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })];
        let pipe = |vs: &str| {
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(vs),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &module, entry_point: Some(vs), compilation_options: Default::default(), buffers: &[] },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs"), compilation_options: Default::default(), targets: &targets }),
                multiview_mask: None,
                cache: None,
            })
        };
        self.pipes = vec![pipe("vs_board"), pipe("vs_part"), pipe("vs_focus_back"), pipe("vs_focus")];
        self.layout = Some(bgl);
    }

    /// Advance the run by one frame's worth, then draw.
    fn frame(&mut self) {
        let now = self.since.elapsed().as_secs_f32();
        let s = self.session.as_mut().unwrap();
        // Of the time asked for: the smooth placement, the annealing, the generations.
        let share = if self.run.gens > 0 { [0.2, 0.3, 0.5] } else { [1.0 / 3.0, 2.0 / 3.0, 0.0] };
        let frames = |secs: f32| (secs * 60.0).max(1.0);
        match self.phase {
            Phase::Wait => {
                if now > 0.8 {
                    self.phase = Phase::Descend;
                }
            }
            Phase::Descend => {
                let n = (s.iters as f32 / frames(self.secs * share[0])).ceil() as usize;
                if !s.descend(n.max(1)) {
                    self.phase = Phase::Anneal;
                }
            }
            Phase::Anneal => {
                let n = (s.asteps as f32 / frames(self.secs * share[1])).ceil() as usize;
                if !s.anneal(n.max(1)) {
                    if self.run.gens > 0 {
                        let r = self.run;
                        let mut e = crate::evo::Evo::new(r.gens, r.grounds, r.elite, [r.gt0, r.gt1, r.gr0, r.gr1], self.seed);
                        e.cross = r.cross;
                        e.islands = r.islands;
                        e.pool = r.pool;
                        e.cap = r.cap;
                        self.evo = Some(e);
                        self.phase = Phase::Evolve;
                        self.generation();
                    } else {
                        let sc = s.scores();
                        self.end(&sc);
                    }
                }
            }
            Phase::Evolve => {
                let n = (s.asteps as f32 / frames(self.secs * share[2] / self.run.gens as f32)).ceil() as usize;
                if !s.anneal(n.max(1)) {
                    self.generation();
                }
            }
            Phase::Done => {}
        }
        let s = self.session.as_ref().unwrap();
        let window = self.window.as_ref().unwrap();
        window.set_title(&match self.phase {
            Phase::Wait => format!("gpuplace: {} boards, {} parts each, from random starts", s.c, self.pr.n_movable()),
            Phase::Descend => format!("gpuplace: smooth placement, step {} of {}", s.k, s.iters),
            Phase::Anneal => format!("gpuplace: annealing without overlap, round {} of {}", s.ka, s.asteps),
            Phase::Evolve => {
                let e = self.evo.as_ref().unwrap();
                format!(
                    "gpuplace: generation {} of {}, best {:.0}, {} lines alive  (gold: the elite, kept; the rest children of theirs, born hot)",
                    self.history.len(),
                    e.gens,
                    self.history.last().unwrap_or(&0.0),
                    e.lines()
                )
            }
            Phase::Done => {
                let h = self.history.iter().map(|x| format!("{x:.0}")).collect::<Vec<_>>().join(" ");
                format!("gpuplace: the winner {}, wire {:.0} mm, {} of {} legal  {}  (R again, Esc close)", self.winner, self.best, self.legal, s.c, h)
            }
        });

        let config = self.config.as_ref().unwrap();
        let (w, h) = (config.width as f32, config.height as f32);
        let c = s.c;
        let (bw, bh) = (self.board[2] - self.board[0], self.board[3] - self.board[1]);
        // Columns that give each board the most room.
        let (mut cols, mut best) = (1usize, 0f32);
        for k in 1..=c {
            let rows = c.div_ceil(k);
            let sc = (w / k as f32 / bw).min(h / rows as f32 / bh);
            if sc > best {
                best = sc;
                cols = k;
            }
        }
        let rows = c.div_ceil(cols);
        let cell = [w / cols as f32, h / rows as f32];
        let fw = (w * 0.62).min(h * 0.72 * bw / bh);
        let fh = fw * bh / bw;
        let done = if self.phase == Phase::Done { self.since.elapsed().as_secs_f32() } else { 0.0 };
        let u = ViewU {
            win: [w, h],
            cell,
            grid: [cols as f32, rows as f32],
            origin: [0.0, 0.0],
            board: self.board,
            focus: [(w - fw) / 2.0, (h - fh) / 2.0, fw, fh],
            c: c as u32,
            np: self.pr.np as u32,
            winner: self.winner,
            pad0: 0,
            fade: (done / 1.2).clamp(0.0, 1.0),
            show: ((done - 1.6) / 0.8).clamp(0.0, 1.0),
            pad1: 0.0,
            pad2: 0.0,
        };
        let dr = self.draw.as_ref().unwrap();
        self.gpu.queue.write_buffer(&dr.view, 0, bytemuck::bytes_of(&u));

        let surface = self.surface.as_ref().unwrap();
        let tex = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            _ => {
                surface.configure(&self.gpu.device, config);
                return;
            }
        };
        let tv = tex.texture.create_view(&Default::default());
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &tv,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.008, g: 0.01, b: 0.016, a: 1.0 }), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &dr.groups[s.flip()], &[]);
            pass.set_pipeline(&self.pipes[0]);
            pass.draw(0..6, 0..c as u32);
            pass.set_pipeline(&self.pipes[1]);
            pass.draw(0..6, 0..(c * self.pr.np) as u32);
            if u.show > 0.0 {
                pass.set_pipeline(&self.pipes[2]);
                pass.draw(0..6, 0..3);
                pass.set_pipeline(&self.pipes[3]);
                pass.draw(0..6, 0..self.pr.np as u32);
            }
        }
        // Pictures: half way through the smooth placement, half way through the annealing, half way
        // through the generations (just after a birth), and the winner.
        let want = match (self.taken, self.phase) {
            (0, Phase::Descend) => s.k >= s.iters / 2,
            (1, Phase::Anneal) => s.ka >= s.asteps / 2,
            (2, Phase::Evolve) => self.history.len() > self.run.gens / 2 && s.ka >= s.asteps / 3,
            (t, Phase::Done) if t == if self.run.gens > 0 { 3 } else { 2 } => done > 3.0,
            _ => false,
        };
        let shot = if self.shots.is_some() && want {
            let (tw, th) = (tex.texture.width(), tex.texture.height());
            let bpr = (tw * 4).div_ceil(256) * 256;
            let b = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("shot"),
                size: (bpr * th) as u64,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            enc.copy_texture_to_buffer(
                tex.texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo { buffer: &b, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: None } },
                wgpu::Extent3d { width: tw, height: th, depth_or_array_layers: 1 },
            );
            Some((b, tw, th, bpr))
        } else {
            None
        };
        self.gpu.queue.submit([enc.finish()]);
        self.gpu.queue.present(tex);
        if let Some((b, tw, th, bpr)) = shot {
            b.map_async(wgpu::MapMode::Read, .., |r| r.expect("map"));
            s.wait();
            let data = b.get_mapped_range(..).expect("range").to_vec();
            let bgra = matches!(config.format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
            let dir = self.shots.as_ref().unwrap();
            let path = dir.join(format!("view-{}.bmp", self.taken + 1));
            write_bmp(&path, &data, tw, th, bpr, bgra);
            println!("picture {}", path.display());
            self.taken += 1;
        }
    }
}

impl ApplicationHandler for App<'_> {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes().with_title("gpuplace").with_inner_size(winit::dpi::LogicalSize::new(1680.0, 1000.0));
        let window = Arc::new(el.create_window(attrs).expect("window"));
        let surface = self.gpu.instance.create_surface(window.clone()).expect("surface");
        let size = window.inner_size();
        let mut config = surface.get_default_config(&self.gpu.adapter, size.width.max(1), size.height.max(1)).expect("surface config");
        config.usage |= wgpu::TextureUsages::COPY_SRC;
        surface.configure(&self.gpu.device, &config);
        self.pipelines(config.format);
        self.window = Some(window.clone());
        self.surface = Some(surface);
        self.config = Some(config);
        self.start();
        window.request_redraw();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(size) => {
                if let (Some(s), Some(c)) = (&self.surface, &mut self.config) {
                    c.width = size.width.max(1);
                    c.height = size.height.max(1);
                    s.configure(&self.gpu.device, c);
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => match event.logical_key {
                Key::Named(NamedKey::Escape) => el.exit(),
                Key::Named(NamedKey::Space) => self.restart(),
                Key::Character(ref k) if k.eq_ignore_ascii_case("r") => self.restart(),
                Key::Character(ref k) if k.eq_ignore_ascii_case("q") => el.exit(),
                Key::Character(ref k) if k.eq_ignore_ascii_case("f") => {
                    let w = self.window.as_ref().unwrap();
                    w.set_fullscreen(if w.fullscreen().is_some() { None } else { Some(Fullscreen::Borderless(None)) });
                }
                _ => {}
            },
            WindowEvent::RedrawRequested => {
                self.frame();
                if self.shots.is_some() && self.taken >= if self.run.gens > 0 { 4 } else { 3 } {
                    el.exit();
                }
                self.window.as_ref().unwrap().request_redraw();
            }
            _ => {}
        }
    }
}

impl App<'_> {
    fn restart(&mut self) {
        if let Some(s) = &self.session {
            s.wait();
        }
        self.seed += 1;
        self.draw = None;
        self.session = None;
        self.start();
    }
}

/// A plain 32-bit BMP, top row first: enough for `sips` to make a PNG of it.
fn write_bmp(path: &std::path::Path, data: &[u8], w: u32, h: u32, bpr: u32, bgra: bool) {
    let mut out = Vec::with_capacity(54 + (w * h * 4) as usize);
    let size = 54 + w * h * 4;
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(-(h as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    for y in 0..h {
        let row = &data[(y * bpr) as usize..(y * bpr + w * 4) as usize];
        for px in row.chunks(4) {
            if bgra {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            } else {
                out.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
        }
    }
    let _ = std::fs::write(path, out);
}
