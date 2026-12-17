// SPDX-License-Identifier: Apache-2.0
// pcbcraft's placement on the GPU, in a browser (WebGPU): the driver of engine/src/gplace/place.wgsl, as
// gplace/src/gpu.rs is natively, and a drawing of the candidates while they move. The page of the
// app (Tauri, VS Code's tab) and the sandbox (sandbox/rakenna.sh copies it) both load this file.
//
//   pcbcraftGPlace.available()                     -> Promise<string|null>   null, or why not
//   pcbcraftGPlace.limits()                        -> Promise<{max_binding, max_workgroup}>   for the engine's request
//   pcbcraftGPlace.run(prob, { look, plan, stop }) -> Promise<{pos, turn, score, best, ms}>
//   pcbcraftGPlace.draw(ctx, w, h, prob, look)     draws the candidates into a 2D context
//
// `prob` is what the engine gives for the board (the sandbox's op "gplace", the app's
// gplace_problem): the shader, the board's tables (S), the uniform words, the random starts and
// what is needed to draw the parts. `plan(score)` returns the next generation (op "gplace_evo"):
// {E, breeds, rounds, t}. `look(l)` gets {stage, done, pos, turn, heat, score} now and then;
// returning false stops the run, as does `stop()` returning true.
(function () {
  'use strict';

  async function available() {
    if (!('gpu' in navigator)) return 'this browser has no WebGPU';
    try {
      const a = await navigator.gpu.requestAdapter({ powerPreference: 'high-performance' });
      return a ? null : 'no GPU adapter';
    } catch (e) {
      return String(e && e.message || e);
    }
  }

  const grid = (n) => {
    const g = Math.max(1, Math.ceil(n / 64));
    return g <= 65535 ? [g, 1] : [65535, Math.ceil(g / 65535)];
  };

  // What the GPU gives beyond WebGPU's least: larger buffers and more memory for a workgroup. The
  // engine is told (max_binding, max_workgroup) and sizes the run by it.
  const wanted = (a) => {
    const q = {};
    for (const k of ['maxStorageBufferBindingSize', 'maxBufferSize', 'maxComputeWorkgroupStorageSize']) if (a.limits[k]) q[k] = a.limits[k];
    return q;
  };
  async function limits() {
    const a = await navigator.gpu.requestAdapter({ powerPreference: 'high-performance' });
    if (!a) return {};
    return { max_binding: Math.min(a.limits.maxStorageBufferBindingSize, a.limits.maxBufferSize), max_workgroup: a.limits.maxComputeWorkgroupStorageSize };
  }

  async function run(prob, opts = {}) {
    const look = opts.look || (() => true);
    const stop = opts.stop || (() => false);
    const adapter = await navigator.gpu.requestAdapter({ powerPreference: 'high-performance' });
    if (!adapter) throw new Error('no GPU adapter');
    const dev = await adapter.requestDevice({ requiredLimits: wanted(adapter) });
    let lost = null;
    dev.lost.then((i) => { lost = i.message || 'the GPU was lost'; });
    const c = prob.c, np = prob.np, nn = prob.nn;
    const U = GPUBufferUsage;
    const RW = U.STORAGE | U.COPY_SRC | U.COPY_DST;
    const make = (words, usage) => {
      const b = dev.createBuffer({ size: Math.max(16, words.byteLength), usage, mappedAtCreation: true });
      new Uint8Array(b.getMappedRange()).set(new Uint8Array(words.buffer, words.byteOffset, words.byteLength));
      b.unmap();
      return b;
    };
    const params = new Uint32Array(prob.params);
    const paramsF = new Float32Array(params.buffer);
    const bParams = make(params, U.UNIFORM | U.COPY_DST);
    const bS = make(new Uint32Array(prob.S), U.STORAGE);
    const bE = make(new Uint32Array(9 * c), RW);
    const pos0 = new Float32Array(prob.pos0);
    const bPos = [make(pos0, RW), make(pos0, RW)];
    const bW = dev.createBuffer({ size: Math.max(16, (c * np + 3 * c * nn) * 16), usage: RW });
    // With any angle the shader keeps three words more a part (gplace::m_words): the engine says how many.
    const m = new Uint32Array(prob.m || 4 + c + 2 * c * np + 4 * c);
    for (let k = 0; k < c; k++) m[4 + k] = (Math.imul(k, 2654435761) + 12345) >>> 0;
    m.set(prob.turn0, 4 + c);
    const bM = make(m, RW);

    const module = dev.createShaderModule({ code: prob.shader });
    const info = await module.getCompilationInfo();
    const bad = info.messages.filter((x) => x.type === 'error');
    if (bad.length) throw new Error('shader: ' + bad.map((x) => `${x.lineNum}: ${x.message}`).join('; '));
    const entries = [{ binding: 0, visibility: GPUShaderStage.COMPUTE, buffer: { type: 'uniform' } }];
    for (let b = 1; b < 7; b++) entries.push({ binding: b, visibility: GPUShaderStage.COMPUTE, buffer: { type: b <= 2 ? 'read-only-storage' : 'storage' } });
    const bgl = dev.createBindGroupLayout({ entries });
    const layout = dev.createPipelineLayout({ bindGroupLayouts: [bgl] });
    const names = ['net_agg', 'step', 'rotate', 'rot_commit', 'score_all', 'tick', 'anneal', 'tick_anneal', 'net_box', 'breed'];
    const pipes = {};
    await Promise.all(names.map(async (n) => { pipes[n] = await dev.createComputePipelineAsync({ layout, compute: { module, entryPoint: n } }); }));
    const group = (cur, nxt) => dev.createBindGroup({
      layout: bgl,
      entries: [bParams, bS, bE, cur, nxt, bW, bM].map((buffer, binding) => ({ binding, resource: { buffer } })),
    });
    const groups = [group(bPos[0], bPos[1]), group(bPos[1], bPos[0])];
    const aggGrid = grid(c * nn), partGrid = grid(c * np);
    let flip = 0, k = 0, ka = 0, asteps = prob.asteps;

    const submit = (fn) => {
      const enc = dev.createCommandEncoder();
      const pass = enc.beginComputePass();
      fn(pass);
      pass.end();
      dev.queue.submit([enc.finish()]);
    };
    const descend = (n) => submit((pass) => {
      for (let s = 0; s < n && k < prob.iters; s++) {
        pass.setBindGroup(0, groups[flip]);
        pass.setPipeline(pipes.net_agg); pass.dispatchWorkgroups(...aggGrid);
        pass.setPipeline(pipes.step); pass.dispatchWorkgroups(...partGrid);
        flip ^= 1;
        pass.setBindGroup(0, groups[flip]);
        if (prob.rot_every > 0 && k % prob.rot_every === prob.rot_every - 1 && k < prob.rot_until * prob.iters) {
          pass.setPipeline(pipes.rotate); pass.dispatchWorkgroups(...partGrid);
          pass.setPipeline(pipes.rot_commit); pass.dispatchWorkgroups(...partGrid);
        }
        pass.setPipeline(pipes.tick); pass.dispatchWorkgroups(1);
        k++;
      }
    });
    const anneal = (n) => submit((pass) => {
      pass.setBindGroup(0, groups[flip]);
      if (ka === 0) { pass.setPipeline(pipes.net_box); pass.dispatchWorkgroups(...aggGrid); }
      for (let s = 0; s < n && ka < asteps; s++) {
        pass.setPipeline(pipes.anneal); pass.dispatchWorkgroups(Math.min(c, 65535), Math.ceil(c / 65535));
        pass.setPipeline(pipes.tick_anneal); pass.dispatchWorkgroups(1);
        ka++;
      }
    });
    const score = () => submit((pass) => {
      pass.setBindGroup(0, groups[flip]);
      pass.setPipeline(pipes.score_all); pass.dispatchWorkgroups(Math.ceil(c / 64));
    });
    // Words of a buffer, from word `from`, `n` of them.
    const read = async (src, from, n) => {
      const size = Math.max(4, n * 4);
      const b = dev.createBuffer({ size, usage: U.MAP_READ | U.COPY_DST });
      const enc = dev.createCommandEncoder();
      enc.copyBufferToBuffer(src, from * 4, b, 0, size);
      dev.queue.submit([enc.finish()]);
      await b.mapAsync(GPUMapMode.READ);
      const out = new Uint32Array(b.getMappedRange().slice(0));
      b.unmap();
      b.destroy();
      return out;
    };
    const oT = 4 + c;
    const scores = async () => { score(); return new Float32Array((await read(bM, oT + 2 * c * np, 4 * c)).buffer); };
    const snapshot = async (stage, done) => {
      const pos = new Float32Array((await read(bPos[flip], 0, 2 * c * np)).buffer);
      const mm = await read(bM, oT, 2 * c * np);
      // The whole turn word: its quarter turn and, with any angle, the angle above it.
      const turn = mm.slice(0, c * np);
      const heat = new Float32Array(mm.slice(c * np).buffer);
      return { stage, done, pos, turn, heat, score: await scores(), c, np };
    };

    const gens = prob.anneal ? prob.gens : 0;
    const total = Math.max(1, Math.ceil(prob.iters / 50) + Math.ceil(asteps / 20) + gens * Math.ceil(prob.grounds / 50));
    let piece = 0, last = 0, going = true;
    const t0 = performance.now();
    const tick = async (stage) => {
      piece++;
      await dev.queue.onSubmittedWorkDone();
      if (lost) throw new Error(lost);
      if (stop()) going = false;
      // A look a few times a second: reading back costs little, drawing more.
      if (going && performance.now() - last > 90) {
        last = performance.now();
        if ((await look(await snapshot(stage, piece / total))) === false) going = false;
      }
    };
    while (going && k < prob.iters) { descend(50); await tick('descent'); }
    while (going && ka < asteps) { anneal(20); await tick('anneal'); }
    let history = [];
    for (let gen = 0; going && gen < gens; gen++) {
      const sc = await scores();
      const p = await opts.plan(sc);
      history.push(p.best);
      dev.queue.writeBuffer(bE, 0, new Uint32Array(p.E));
      params[19] = p.breeds;
      params[17] = p.rounds;
      for (let q = 0; q < 4; q++) paramsF[20 + q] = p.t[q];
      dev.queue.writeBuffer(bParams, 0, params);
      dev.queue.writeBuffer(bM, 4, new Uint32Array([0]));
      submit((pass) => {
        pass.setBindGroup(0, groups[flip]);
        pass.setPipeline(pipes.breed);
        const g = Math.max(1, Math.ceil(p.breeds * np / 64));
        pass.dispatchWorkgroups(Math.min(g, 65535), Math.ceil(g / 65535));
      });
      asteps = p.rounds;
      ka = 0;
      while (going && ka < asteps) { anneal(50); await tick('evolve'); }
    }
    const s = await snapshot('done', 1);
    let best = 0;
    for (let q = 1; q < c; q++) if (s.score[4 * q + 3] < s.score[4 * best + 3]) best = q;
    dev.destroy();
    return { ...s, best, ms: performance.now() - t0, stopped: !going, history };
  }

  // ---- drawing ----

  // Blue still, through red and orange to white hot, as the native view.
  const HEAT = [[40, 90, 190], [200, 50, 40], [240, 150, 40], [255, 255, 235]];
  function heatColour(h) {
    const x = Math.max(0, Math.min(2.999, h));
    const i = Math.floor(x), f = x - i, a = HEAT[i], b = HEAT[i + 1];
    return `rgb(${a.map((v, j) => Math.round(v + (b[j] - v) * f)).join(',')})`;
  }

  // The angle a turn word carries on top of its quarter turn, radians: ten bits above the two of
  // the quarter turn, tenths of a degree in two's complement (place.wgsl, ang_of).
  function angleOf(t) {
    const a = (t >> 2) & 1023;
    return ((a >= 512 ? a - 1024 : a) * Math.PI) / 1800;
  }

  // One candidate into the box (x, y, w, h) of the canvas.
  function drawOne(g, prob, l, cand, x, y, w, h, big) {
    const inner = prob.inner, m = 1.5;
    const bw = inner[2] - inner[0] + 2 * m, bh = inner[3] - inner[1] + 2 * m;
    const s = Math.min(w / bw, h / bh);
    const ox = x + (w - bw * s) / 2 - (inner[0] - m) * s, oy = y + (h - bh * s) / 2 - (inner[1] - m) * s;
    g.fillStyle = 'rgba(30,70,40,.55)';
    g.fillRect(ox + (inner[0] - m) * s, oy + (inner[1] - m) * s, bw * s, bh * s);
    const np = prob.np, base = cand * np;
    for (let i = 0; i < np; i++) {
      const px = l.pos[2 * (base + i)], py = l.pos[2 * (base + i) + 1];
      const t = prob.movable[i] ? l.turn[base + i] : 0, r = t & 3, a = angleOf(t), e = 4 * (4 * i + r), hl = prob.halo[i];
      const x0 = prob.ext[e] + hl, y0 = prob.ext[e + 1] + hl, x1 = prob.ext[e + 2] - hl, y1 = prob.ext[e + 3] - hl;
      g.fillStyle = prob.movable[i] ? heatColour(l.heat[base + i] || 0) : '#777';
      if (a) {
        // A part at an angle: its box turned about the part's own middle, as the shader turns it.
        g.save();
        g.translate(ox + px * s, oy + py * s);
        g.rotate(-a);
        g.fillRect(x0 * s, y0 * s, Math.max(1, (x1 - x0) * s), Math.max(1, (y1 - y0) * s));
        g.restore();
      } else g.fillRect(ox + (px + x0) * s, oy + (py + y0) * s, Math.max(1, (x1 - x0) * s), Math.max(1, (y1 - y0) * s));
    }
    if (big) {
      g.fillStyle = 'rgba(255,230,120,.9)';
      for (let k = 0; k < prob.pin_part.length; k++) {
        const i = prob.pin_part[k], t = prob.movable[i] ? l.turn[base + i] : 0, o = 2 * (4 * k + (t & 3)), a = angleOf(t);
        const c = Math.cos(a), sn = Math.sin(a), px = prob.pin_off[o], py = prob.pin_off[o + 1];
        const qx = l.pos[2 * (base + i)] + px * c + py * sn, qy = l.pos[2 * (base + i) + 1] - px * sn + py * c;
        g.fillRect(ox + qx * s - 1, oy + qy * s - 1, 2, 2);
      }
      if (s > 9) {
        g.fillStyle = 'rgba(0,0,0,.75)'; g.font = `${Math.min(12, s)}px ui-monospace, Menlo, monospace`; g.textAlign = 'center'; g.textBaseline = 'middle';
        for (let i = 0; i < np; i++) g.fillText(prob.refdes[i], ox + l.pos[2 * (base + i)] * s, oy + l.pos[2 * (base + i) + 1] * s);
      }
    }
  }

  // The best candidate large on the left, the next best in a grid on the right, the best framed.
  function draw(g, w, h, prob, l) {
    g.clearRect(0, 0, w, h);
    const order = Array.from({ length: l.c }, (_, i) => i).sort((a, b) => l.score[4 * a + 3] - l.score[4 * b + 3]);
    const pad = 8, wide = w > h * 1.2;
    const bigW = wide ? w * 0.58 : w, bigH = wide ? h : h * 0.55;
    drawOne(g, prob, l, order[0], pad, pad, bigW - 2 * pad, bigH - 2 * pad, true);
    g.fillStyle = 'rgba(255,255,255,.8)'; g.font = '12px ui-monospace, Menlo, monospace'; g.textAlign = 'left'; g.textBaseline = 'top';
    g.fillText(`best of ${l.c} · wire ${l.score[4 * order[0]].toFixed(0)} mm · overlap ${l.score[4 * order[0] + 1].toFixed(1)} mm²`, pad + 4, pad + 2);
    const gx = wide ? bigW : 0, gy = wide ? 0 : bigH, gw = wide ? w - bigW : w, gh = wide ? h : h - bigH;
    const n = Math.min(l.c - 1, 48);
    if (n <= 0) return;
    const cols = Math.max(1, Math.round(Math.sqrt(n * gw / gh))), rows = Math.ceil(n / cols);
    const cw = gw / cols, ch = gh / rows;
    for (let q = 0; q < n; q++) {
      const cx = gx + (q % cols) * cw, cy = gy + Math.floor(q / cols) * ch;
      drawOne(g, prob, l, order[q + 1], cx + 2, cy + 2, cw - 4, ch - 4, false);
    }
  }

  globalThis.pcbcraftGPlace = { available, limits, run, draw };
})();
