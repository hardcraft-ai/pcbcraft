// SPDX-License-Identifier: Apache-2.0
// Placement funnel, stage 1: many candidates of one board at once. Each candidate is the middles and
// turns of all parts; the energy is smooth wire length (log-sum-exp per net), the overlap of the
// parts' boxes and the bodies' distance outside the board; Adam moves the parts down its slope.
// Every so often each part takes the quarter turn that costs least where it stands.

struct Params {
    c: u32, np: u32, nn: u32, iters: u32,
    inner: vec4<f32>,
    gamma0: f32, gamma1: f32, lam0: f32, lam1: f32,
    lr0: f32, lr1: f32, mu: f32, penalty: f32,
    amoves: u32, asteps: u32, pad0: u32, pad1: u32,
    t0: f32, t1: f32, r0: f32, r1: f32,
}

@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read_write> it: array<u32>;
@group(0) @binding(2) var<storage, read> ext: array<vec4<f32>>;      // part*4 + turn: lo.xy hi.xy round the middle
@group(0) @binding(3) var<storage, read> part: array<vec4<u32>>;     // side, movable, first pin, end of pins
@group(0) @binding(4) var<storage, read> halo: array<f32>;
@group(0) @binding(5) var<storage, read> pins: array<vec2<u32>>;     // part, net
@group(0) @binding(6) var<storage, read> pinoff: array<vec2<f32>>;   // pin*4 + turn
@group(0) @binding(7) var<storage, read> netr: array<vec2<u32>>;     // range in netpins
@group(0) @binding(8) var<storage, read> netw: array<f32>;
@group(0) @binding(9) var<storage, read> netpins: array<u32>;
@group(0) @binding(10) var<storage, read_write> turn: array<u32>;    // cand*np + part
@group(0) @binding(11) var<storage, read_write> cur: array<vec2<f32>>;
@group(0) @binding(12) var<storage, read_write> nxt: array<vec2<f32>>;
@group(0) @binding(13) var<storage, read_write> adam: array<vec4<f32>>;
@group(0) @binding(14) var<storage, read_write> agg: array<vec4<f32>>; // (cand*nn + net)*2: max, sum
@group(0) @binding(15) var<storage, read_write> score: array<vec4<f32>>; // wire, overlap, overhang, total
@group(0) @binding(16) var<storage, read_write> rng: array<u32>;         // per candidate
@group(0) @binding(17) var<storage, read_write> heat: array<f32>;        // cand*np + part: how much it moves, for the view

// gamma (smoothing of wire length, mm), lambda (weight of overlap), step (mm), progress 0..1
fn sched() -> vec4<f32> {
    let t = f32(it[0]) / f32(P.iters);
    return vec4<f32>(P.gamma0 * pow(P.gamma1 / P.gamma0, t), P.lam0 * pow(P.lam1 / P.lam0, t),
                     P.lr0 * pow(P.lr1 / P.lr0, t), t);
}

fn pin_pos(c: u32, k: u32) -> vec2<f32> {
    let i = pins[k].x;
    let id = c * P.np + i;
    return cur[id] + pinoff[k * 4u + turn[id]];
}

fn quad(p: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(p.x, -p.x, p.y, -p.y);
}

@compute @workgroup_size(64)
fn net_agg(@builtin(global_invocation_id) g: vec3<u32>) {
    let id = g.x + g.y * 65535u * 64u;
    if (id >= P.c * P.nn) { return; }
    let c = id / P.nn;
    let n = id % P.nn;
    let ig = 1.0 / sched().x;
    let r = netr[n];
    var mx = vec4<f32>(-1e30);
    for (var k = r.x; k < r.y; k++) {
        mx = max(mx, quad(pin_pos(c, netpins[k])));
    }
    var sm = vec4<f32>(0.0);
    for (var k = r.x; k < r.y; k++) {
        sm += exp((quad(pin_pos(c, netpins[k])) - mx) * ig);
    }
    agg[id * 2u] = mx;
    agg[id * 2u + 1u] = sm;
}

@compute @workgroup_size(64)
fn step(@builtin(global_invocation_id) g: vec3<u32>) {
    let id = g.x + g.y * 65535u * 64u;
    if (id >= P.c * P.np) { return; }
    let c = id / P.np;
    let i = id % P.np;
    let info = part[i];
    let pc = cur[id];
    if (info.y == 0u) { nxt[id] = pc; return; }
    let s = sched();
    let ig = 1.0 / s.x;
    let r = turn[id];
    var gr = vec2<f32>(0.0);
    // Wire: the slope of log-sum-exp is a softmax over the net's pins.
    for (var k = info.z; k < info.w; k++) {
        let n = pins[k].y;
        let p = pc + pinoff[k * 4u + r];
        let a = (c * P.nn + n) * 2u;
        let e = exp((quad(p) - agg[a]) * ig) / agg[a + 1u];
        gr += netw[n] * vec2<f32>(e.x - e.y, e.z - e.w);
    }
    // Overlap: pushed apart along the axis where they overlap least, in proportion to the other.
    let ea = ext[i * 4u + r];
    let alo = pc + ea.xy;
    let ahi = pc + ea.zw;
    let ca = (alo + ahi) * 0.5;
    for (var j = 0u; j < P.np; j++) {
        if (j == i || (info.x & part[j].x) == 0u) { continue; }
        let jd = c * P.np + j;
        let q = cur[jd];
        let eb = ext[j * 4u + turn[jd]];
        let blo = q + eb.xy;
        let bhi = q + eb.zw;
        let o = min(ahi, bhi) - max(alo, blo);
        if (o.x <= 0.0 || o.y <= 0.0) { continue; }
        var d = ca - (blo + bhi) * 0.5;
        // Same middle: a fixed direction that differs from part to part.
        if (d.x == 0.0 && d.y == 0.0) { d = select(vec2<f32>(-1.0, 1.0), vec2<f32>(1.0, -1.0), i > j); }
        gr -= s.y * vec2<f32>(o.y * sign(d.x), o.x * sign(d.y));
    }
    // Outside the board: quadratic in the distance of the body (box without halo).
    let h = halo[i];
    let blo = alo + h;
    let bhi = ahi - h;
    gr += 2.0 * P.mu * (max(bhi - P.inner.zw, vec2<f32>(0.0)) - max(P.inner.xy - blo, vec2<f32>(0.0)));
    // Adam.
    let m = adam[id];
    let mm = 0.9 * m.xy + 0.1 * gr;
    let vv = 0.999 * m.zw + 0.001 * gr * gr;
    let t = f32(it[0] + 1u);
    let mh = mm / (1.0 - pow(0.9, t));
    let vh = vv / (1.0 - pow(0.999, t));
    let np_ = keep_in(pc - s.z * mh / (sqrt(vh) + 1e-6), ea, h);
    nxt[id] = np_;
    heat[id] = 0.8 * heat[id] + 0.2 * length(np_ - pc) / max(s.z, 1e-3);
    adam[id] = vec4<f32>(mm, vv);
}

// The middle held where the body stays inside the board; a body wider than the board in the middle.
fn keep_in(p: vec2<f32>, e: vec4<f32>, h: f32) -> vec2<f32> {
    let lo = P.inner.xy - (e.xy + h);
    let hi = P.inner.zw - (e.zw - h);
    return select(clamp(p, lo, hi), (lo + hi) * 0.5, lo > hi);
}

fn box_overlap(alo: vec2<f32>, ahi: vec2<f32>, blo: vec2<f32>, bhi: vec2<f32>) -> f32 {
    let o = max(min(ahi, bhi) - max(alo, blo), vec2<f32>(0.0));
    return o.x * o.y;
}

fn outside(lo: vec2<f32>, hi: vec2<f32>) -> f32 {
    let d = max(P.inner.xy - lo, vec2<f32>(0.0)) + max(hi - P.inner.zw, vec2<f32>(0.0));
    return dot(d, d);
}

// Wire of the nets of part i of candidate c, the part standing at p turned r (each net once).
fn part_wire(c: u32, i: u32, p: vec2<f32>, r: u32) -> f32 {
    let info = part[i];
    var cost = 0.0;
    for (var k = info.z; k < info.w; k++) {
        let n = pins[k].y;
        var seen = false;
        for (var k2 = info.z; k2 < k; k2++) { if (pins[k2].y == n) { seen = true; break; } }
        if (seen) { continue; }
        var lo = vec2<f32>(1e30);
        var hi = vec2<f32>(-1e30);
        let nr = netr[n];
        for (var q = nr.x; q < nr.y; q++) {
            let pk = netpins[q];
            var x: vec2<f32>;
            if (pins[pk].x == i) { x = p + pinoff[pk * 4u + r]; } else { x = pin_pos(c, pk); }
            lo = min(lo, x);
            hi = max(hi, x);
        }
        cost += netw[n] * (hi.x - lo.x + hi.y - lo.y);
    }
    return cost;
}

// Overlap of part i of candidate c with all others, standing at p turned r, mm².
fn part_overlap(c: u32, i: u32, p: vec2<f32>, r: u32) -> f32 {
    let side = part[i].x;
    let ea = ext[i * 4u + r];
    let alo = p + ea.xy;
    let ahi = p + ea.zw;
    var ov = 0.0;
    for (var j = 0u; j < P.np; j++) {
        if (j == i || (side & part[j].x) == 0u) { continue; }
        let jd = c * P.np + j;
        let q = cur[jd];
        let eb = ext[j * 4u + turn[jd]];
        ov += box_overlap(alo, ahi, q + eb.xy, q + eb.zw);
    }
    return ov;
}

// What part i of candidate c costs standing at turn r: its nets, its overlap, its distance outside.
fn part_cost(c: u32, i: u32, r: u32, lam: f32) -> f32 {
    let pc = cur[c * P.np + i];
    let ea = ext[i * 4u + r];
    let h = halo[i];
    return part_wire(c, i, pc, r) + lam * part_overlap(c, i, pc, r) + P.mu * outside(pc + ea.xy + h, pc + ea.zw - h);
}

@compute @workgroup_size(64)
fn rotate(@builtin(global_invocation_id) g: vec3<u32>) {
    let id = g.x + g.y * 65535u * 64u;
    if (id >= P.c * P.np) { return; }
    let c = id / P.np;
    let i = id % P.np;
    if (part[i].y == 0u) { return; }
    let lam = sched().y;
    let now = turn[id];
    var best = now;
    var bc = part_cost(c, i, now, lam) - 1e-3;
    for (var r = 0u; r < 4u; r++) {
        if (r == now) { continue; }
        let k = part_cost(c, i, r, lam);
        if (k < bc) { bc = k; best = r; }
    }
    turn[id] = best;
}

@compute @workgroup_size(64)
fn score_all(@builtin(global_invocation_id) g: vec3<u32>) {
    let c = g.x;
    if (c >= P.c) { return; }
    var wire = 0.0;
    for (var n = 0u; n < P.nn; n++) {
        var lo = vec2<f32>(1e30);
        var hi = vec2<f32>(-1e30);
        let nr = netr[n];
        for (var q = nr.x; q < nr.y; q++) {
            let p = pin_pos(c, netpins[q]);
            lo = min(lo, p);
            hi = max(hi, p);
        }
        wire += netw[n] * (hi.x - lo.x + hi.y - lo.y);
    }
    var ov = 0.0;
    var oh = 0.0;
    for (var i = 0u; i < P.np; i++) {
        let id = c * P.np + i;
        let ea = ext[i * 4u + turn[id]];
        let alo = cur[id] + ea.xy;
        let ahi = cur[id] + ea.zw;
        for (var j = i + 1u; j < P.np; j++) {
            if ((part[i].x & part[j].x) == 0u || (part[i].y == 0u && part[j].y == 0u)) { continue; }
            let jd = c * P.np + j;
            let eb = ext[j * 4u + turn[jd]];
            ov += box_overlap(alo, ahi, cur[jd] + eb.xy, cur[jd] + eb.zw);
        }
        if (part[i].y == 1u) {
            let h = halo[i];
            let blo = alo + h;
            let bhi = ahi - h;
            let a = max(bhi - blo, vec2<f32>(0.0));
            let o = max(min(bhi, P.inner.zw) - max(blo, P.inner.xy), vec2<f32>(0.0));
            oh += a.x * a.y - o.x * o.y;
        }
    }
    score[c] = vec4<f32>(wire, ov, oh, wire + P.penalty * (ov + oh));
}

@compute @workgroup_size(1)
fn tick() {
    it[0] = it[0] + 1u;
}

// PCG: one stream per candidate.
fn pcg(s: ptr<function, u32>) -> u32 {
    *s = *s * 747796405u + 2891336453u;
    let w = ((*s >> ((*s >> 28u) + 4u)) ^ *s) * 277803737u;
    return (w >> 22u) ^ w;
}
fn unit(s: ptr<function, u32>) -> f32 {
    return f32(pcg(s) >> 8u) / 16777216.0;
}

// The end of stage 1: annealing that never lets overlap grow. A workgroup of 64 threads is one
// candidate: thread 0 proposes a move, all 64 weigh it (overlap with every other part, the wire of
// every net of the part) and thread 0 takes it or not. A move that adds overlap is refused; one
// that takes it away is welcome, and a jump anywhere on the board lets a crowded part find room.
var<workgroup> w_i: u32;
var<workgroup> w_r: u32;
var<workgroup> w_p: vec2<f32>;
var<workgroup> red: array<vec4<f32>, 64>;
var<workgroup> rlo: array<vec4<f32>, 64>;
var<workgroup> rhi: array<vec4<f32>, 64>;

@compute @workgroup_size(64)
fn anneal(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) l: u32) {
    let c = wg.x + wg.y * 65535u;
    if (c >= P.c) { return; }
    let t = f32(it[1]) / f32(max(P.asteps, 1u));
    let temp = P.t0 * pow(P.t1 / P.t0, t);
    let reach = P.r0 * pow(P.r1 / P.r0, t);
    var s = rng[c];
    for (var m = 0u; m < P.amoves; m++) {
        if (l == 0u) {
            var i = pcg(&s) % P.np;
            for (var tries = 0u; tries < 8u && part[i].y == 0u; tries++) { i = pcg(&s) % P.np; }
            let id = c * P.np + i;
            let old = cur[id];
            var nr = turn[id];
            var p = old;
            let kind = unit(&s);
            if (kind < 0.1) {
                nr = pcg(&s) % 4u;
            } else if (kind < 0.25) {
                p = mix(P.inner.xy, P.inner.zw, vec2<f32>(unit(&s), unit(&s)));
            } else {
                p = old + (vec2<f32>(unit(&s), unit(&s)) * 2.0 - 1.0) * reach;
            }
            w_i = i;
            w_r = nr;
            w_p = keep_in(p, ext[i * 4u + nr], halo[i]);
        }
        let i = workgroupUniformLoad(&w_i);
        let nr = w_r;
        let p = w_p;
        let id = c * P.np + i;
        let old = cur[id];
        let oldr = turn[id];
        let info = part[i];
        let e0 = ext[i * 4u + oldr];
        let e1 = ext[i * 4u + nr];
        // Overlap before and after, over the other parts in parallel.
        var acc = vec4<f32>(0.0);
        for (var j = l; j < P.np; j += 64u) {
            if (j == i || (info.x & part[j].x) == 0u) { continue; }
            let jd = c * P.np + j;
            let q = cur[jd];
            let eb = ext[j * 4u + turn[jd]];
            acc.x += box_overlap(old + e0.xy, old + e0.zw, q + eb.xy, q + eb.zw);
            acc.y += box_overlap(p + e1.xy, p + e1.zw, q + eb.xy, q + eb.zw);
        }
        red[l] = acc;
        workgroupBarrier();
        for (var st = 32u; st > 0u; st >>= 1u) {
            if (l < st) { red[l] += red[l + st]; }
            workgroupBarrier();
        }
        let ov = red[0].xy;
        workgroupBarrier();
        // Wire before and after: the part's nets one by one, each net's pins in parallel.
        var w01 = vec2<f32>(0.0);
        for (var k = info.z; k < info.w; k++) {
            let n = pins[k].y;
            var seen = false;
            for (var k2 = info.z; k2 < k; k2++) { if (pins[k2].y == n) { seen = true; break; } }
            if (seen) { continue; }
            var lo = vec4<f32>(1e30);
            var hi = vec4<f32>(-1e30);
            let rg = netr[n];
            for (var q = rg.x + l; q < rg.y; q += 64u) {
                let pk = netpins[q];
                var a = vec2<f32>(0.0);
                var b = vec2<f32>(0.0);
                if (pins[pk].x == i) {
                    a = old + pinoff[pk * 4u + oldr];
                    b = p + pinoff[pk * 4u + nr];
                } else {
                    a = pin_pos(c, pk);
                    b = a;
                }
                lo = min(lo, vec4<f32>(a, b));
                hi = max(hi, vec4<f32>(a, b));
            }
            rlo[l] = lo;
            rhi[l] = hi;
            workgroupBarrier();
            for (var st = 32u; st > 0u; st >>= 1u) {
                if (l < st) {
                    rlo[l] = min(rlo[l], rlo[l + st]);
                    rhi[l] = max(rhi[l], rhi[l + st]);
                }
                workgroupBarrier();
            }
            let d = rhi[0] - rlo[0];
            w01 += netw[n] * vec2<f32>(d.x + d.y, d.z + d.w);
            workgroupBarrier();
        }
        let a = vec4<f32>(ov, w01);
        if (l == 0u && part[i].y == 1u) {
            if (a.y <= a.x + 1e-6) {
                let d = a.w - a.z + P.penalty * (a.y - a.x);
                if (d <= 0.0 || unit(&s) < exp(-d / temp)) {
                    cur[id] = p;
                    turn[id] = nr;
                    heat[id] = min(heat[id] + 0.3 + length(p - old) / max(reach, 0.1), 3.0);
                }
            }
        }
        storageBarrier();
        workgroupBarrier();
    }
    // Heat fades, so the view shows where the moves are now.
    for (var i = l; i < P.np; i += 64u) {
        heat[c * P.np + i] *= 0.85;
    }
    if (l == 0u) { rng[c] = s; }
}

@compute @workgroup_size(1)
fn tick_anneal() {
    it[1] = it[1] + 1u;
}
