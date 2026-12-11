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
    nxt[id] = keep_in(pc - s.z * mh / (sqrt(vh) + 1e-6), ea, h);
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

// What part i of candidate c costs standing at turn r: its nets, its overlap, its distance outside.
fn part_cost(c: u32, i: u32, r: u32, lam: f32) -> f32 {
    let info = part[i];
    let pc = cur[c * P.np + i];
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
            var p: vec2<f32>;
            if (pins[pk].x == i) { p = pc + pinoff[pk * 4u + r]; } else { p = pin_pos(c, pk); }
            lo = min(lo, p);
            hi = max(hi, p);
        }
        cost += netw[n] * (hi.x - lo.x + hi.y - lo.y);
    }
    let ea = ext[i * 4u + r];
    let alo = pc + ea.xy;
    let ahi = pc + ea.zw;
    var ov = 0.0;
    for (var j = 0u; j < P.np; j++) {
        if (j == i || (info.x & part[j].x) == 0u) { continue; }
        let jd = c * P.np + j;
        let q = cur[jd];
        let eb = ext[j * 4u + turn[jd]];
        ov += box_overlap(alo, ahi, q + eb.xy, q + eb.zw);
    }
    let h = halo[i];
    return cost + lam * ov + P.mu * outside(alo + h, ahi - h);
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
