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
    amoves: u32, asteps: u32, metric: u32, pad1: u32,
    t0: f32, t1: f32, r0: f32, r1: f32,
    diag: f32, nblock: u32, charge: f32, cpow: f32,
    creach: f32, ccut: f32, nreal: u32, cedge: f32,
    aturn: f32, around: f32, apad0: u32, apad1: u32,
}

@group(0) @binding(0) var<uniform> P: Params;

// Six storage buffers in all, so that the same shader runs in a browser (WebGPU lets a stage have
// as few as eight; Chrome on a Mac gives ten) and natively (wgpu).
// S: the board's tables, all in one, read only. S[0..12] are where each table starts, in words.
@group(0) @binding(1) var<storage, read> S: array<u32>;
// E: evolution, read only: the breeds (8 words each, P.pad1 of them), then from word 8 * P.c one
// word per candidate, 1 if it is frozen.
@group(0) @binding(2) var<storage, read> E: array<u32>;
// The middles of the parts per candidate (cand*np + part), now and next.
@group(0) @binding(3) var<storage, read_write> cur: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read_write> nxt: array<vec2<f32>>;
// W: Adam's moments (cand*np + part), then the nets' log-sum-exp ((cand*nn + net)*2: max, sum),
// then the boxes of the nets kept by the annealing (cand*nn + net: lo.xy hi.xy).
@group(0) @binding(5) var<storage, read_write> W: array<vec4<f32>>;
// M: the step counters (M[0] smooth placement, M[1] annealing, 2 and 3 spare), per candidate its
// random state, then per cand*np + part its turn, then how much it moves (f32, for the view), then
// per candidate its figures (4 x f32: wire, overlap, overhang, total).
@group(0) @binding(6) var<storage, read_write> M: array<u32>;

fn OAGG() -> u32 { return P.c * P.np; }
fn OBOX() -> u32 { return P.c * P.np + 2u * P.c * P.nn; }
fn OT() -> u32 { return 4u + P.c; }
fn OH() -> u32 { return 4u + P.c + P.c * P.np; }
fn OS() -> u32 { return 4u + P.c + 2u * P.c * P.np; }
// Per cand*np + part three words: its angle as the smooth stage has it (radians), and Adam's moments of it.
fn OAF() -> u32 { return 4u + P.c + 2u * P.c * P.np + 4u * P.c; }

fn f4(o: u32) -> vec4<f32> { return vec4<f32>(bitcast<f32>(S[o]), bitcast<f32>(S[o + 1u]), bitcast<f32>(S[o + 2u]), bitcast<f32>(S[o + 3u])); }
fn u4(o: u32) -> vec4<u32> { return vec4<u32>(S[o], S[o + 1u], S[o + 2u], S[o + 3u]); }
fn u2(o: u32) -> vec2<u32> { return vec2<u32>(S[o], S[o + 1u]); }

// part*4 + turn: lo.xy hi.xy round the middle; after them per part its first box, count, edge, turn
fn ext(k: u32) -> vec4<f32> { return f4(S[0] + 4u * k); }
// side, movable, first pin, end of pins
fn part(i: u32) -> vec4<u32> { return u4(S[1] + 4u * i); }
fn halo(i: u32) -> f32 { return bitcast<f32>(S[S[2] + i]); }
// part, net
fn pins(k: u32) -> vec2<u32> { return u2(S[3] + 2u * k); }
// pin*4 + turn
fn pinoff(k: u32) -> vec2<f32> { let o = S[4] + 2u * k; return vec2<f32>(bitcast<f32>(S[o]), bitcast<f32>(S[o + 1u])); }

// Any angle (PCB-395, a trial; ANGLES false: none of it runs). A part's turn word holds its quarter
// turn in the two low bits and above them, in ten bits, an angle on top of it in tenths of a
// degree, -45.0 .. 45.0 (two's complement); nothing there is the quarter turn alone. The tables
// are per quarter turn: a pin's offset is turned on by the angle, and a part's box is the box
// round its body turned, the body's corners rounded by P.around (and its halo).
const ANG_UNIT = 0.0017453293;
// Set true by shader_for when the run asks for angles: a constant and no word of P, so that the
// compiler drops the torque's sums from a run without angles and its figures stay bit for bit
// what they were (Metal orders the sums of a slope otherwise when the torque is summed beside it).
const ANGLES = false;
const TURN_BITS = 0xFFFu;
fn ang_of(r: u32) -> f32 {
    let a = i32((r >> 2u) & 1023u);
    return f32(select(a, a - 1024, a >= 512)) * ANG_UNIT;
}
fn ang_code(phi: f32) -> u32 {
    let v = i32(round(clamp(phi / ANG_UNIT, -450.0, 450.0)));
    return (u32(v) & 1023u) << 2u;
}
fn pinq(k: u32, r: u32) -> vec2<f32> {
    let o = pinoff(k * 4u + (r & 3u));
    if (!ANGLES || (r >> 2u) == 0u) { return o; }
    let a = ang_of(r);
    let c = cos(a);
    let s = sin(a);
    return vec2<f32>(o.x * c + o.y * s, -o.x * s + o.y * c);
}
// The half sizes of part i's box at quarter turn r inside the rounding of its corners, and the rounding.
fn ext_in(i: u32, r: u32) -> vec3<f32> {
    let e = ext(i * 4u + (r & 3u));
    let hf = (e.zw - e.xy) * 0.5;
    let ro = min(P.around + bitcast<f32>(S[S[2] + i]), min(hf.x, hf.y));
    return vec3<f32>(hf - ro, ro);
}
fn extq(i: u32, r: u32) -> vec4<f32> {
    let e = ext(i * 4u + (r & 3u));
    if (!ANGLES || (r >> 2u) == 0u) { return e; }
    let a = ang_of(r);
    let c = cos(a);
    let s = sin(a);
    let m = (e.xy + e.zw) * 0.5;
    let mc = vec2<f32>(m.x * c + m.y * s, -m.x * s + m.y * c);
    let n = ext_in(i, r);
    let h = vec2<f32>(n.x * abs(c) + n.y * abs(s), n.x * abs(s) + n.y * abs(c)) + n.z;
    return vec4<f32>(mc - h, mc + h);
}
// How the half sizes of that box grow with the angle.
fn ext_dh(i: u32, r: u32) -> vec2<f32> {
    let a = ang_of(r);
    let c = cos(a);
    let s = sin(a);
    let n = ext_in(i, r);
    return vec2<f32>(-n.x * s + n.y * sign(s) * c, n.x * sign(s) * c - n.y * s);
}
// range in netpins
fn netr(n: u32) -> vec2<u32> { return u2(S[5] + 2u * n); }
fn netw(n: u32) -> f32 { return bitcast<f32>(S[S[6] + n]); }
fn netpins(k: u32) -> u32 { return S[S[7] + k]; }
// part: range of its distinct nets in pnl
fn pnr(i: u32) -> vec2<u32> { return u2(S[8] + 2u * i); }
// net, the part's pins on it (k0, k1)
fn pnl(t: u32) -> vec4<u32> { return u4(S[9] + 4u * t); }

// What else is closed to the bodies: a box, and the sides it is closed to (P.nblock of them).
fn block(k: u32) -> vec4<f32> { return f4(S[10] + 5u * k); }
// The bits of a part's or a box's sides that say a side of the board; those above them say which
// zones' ground a part belongs on, and only the boxes that close the rest of the board carry them.
const SIDES: u32 = 7u;
fn block_side(k: u32) -> u32 { return S[S[10] + 5u * k + 4u]; }
// The factor of a net's charge (a trial). NETQ: some net of the board was given a factor other
// than 1. Without it the factors are not read at all, so that the sums are the plain ones to the bit.
const NETQ = false;
fn netq(n: u32) -> f32 { return bitcast<f32>(S[S[11] + n]); }

fn heat(id: u32) -> f32 { return bitcast<f32>(M[OH() + id]); }
fn set_heat(id: u32, v: f32) { M[OH() + id] = bitcast<u32>(v); }
fn set_score(c: u32, v: vec4<f32>) {
    let o = OS() + 4u * c;
    M[o] = bitcast<u32>(v.x);
    M[o + 1u] = bitcast<u32>(v.y);
    M[o + 2u] = bitcast<u32>(v.z);
    M[o + 3u] = bitcast<u32>(v.w);
}

// Evolution: a child is made from parents a and b: the parts that stand inside rect on a come from a,
// the others from b where b has them outside rect, else from a too. So nothing of b lands in the
// rectangle a fills. Parents are of the elite, which is frozen (not annealed, not overwritten).
struct Breed { a: u32, b: u32, child: u32, rect: vec4<f32> }
fn breeds(k: u32) -> Breed {
    let o = 8u * k;
    return Breed(E[o], E[o + 1u], E[o + 2u], vec4<f32>(bitcast<f32>(E[o + 4u]), bitcast<f32>(E[o + 5u]), bitcast<f32>(E[o + 6u]), bitcast<f32>(E[o + 7u])));
}
fn frozen(c: u32) -> u32 { return E[8u * P.c + c]; }

// gamma (smoothing of wire length, mm), lambda (weight of overlap), step (mm), progress 0..1
fn sched() -> vec4<f32> {
    let t = f32(M[0]) / f32(P.iters);
    return vec4<f32>(P.gamma0 * pow(P.gamma1 / P.gamma0, t), P.lam0 * pow(P.lam1 / P.lam0, t),
                     P.lr0 * pow(P.lr1 / P.lr0, t), t);
}

fn pin_pos(c: u32, k: u32) -> vec2<f32> {
    let i = pins(k).x;
    let id = c * P.np + i;
    return cur[id] + pinq(k, M[OT() + id] & TURN_BITS);
}

// The length a net's box stands for (d: its width and height): 0 Manhattan (across, a via, along),
// 1 a share P.diag of it straight (on layers that allow lines at any slope) and the rest Manhattan,
// 2 lines at 45 degrees (octilinear).
fn blen(d: vec2<f32>) -> f32 {
    if (P.metric == 1u) { return (1.0 - P.diag) * (d.x + d.y) + P.diag * length(d); }
    if (P.metric == 2u) { return max(d.x, d.y) + 0.41421356 * min(d.x, d.y); }
    return d.x + d.y;
}

// The slope of blen by width and by height.
fn blen_slope(d: vec2<f32>) -> vec2<f32> {
    if (P.metric == 1u) { return (1.0 - P.diag) * vec2<f32>(1.0) + P.diag * d / max(length(d), 1e-6); }
    if (P.metric == 2u) { return select(vec2<f32>(0.41421356, 1.0), vec2<f32>(1.0, 0.41421356), d.x >= d.y); }
    return vec2<f32>(1.0);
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
    let r = netr(n);
    var mx = vec4<f32>(-1e30);
    for (var k = r.x; k < r.y; k++) {
        mx = max(mx, quad(pin_pos(c, netpins(k))));
    }
    var sm = vec4<f32>(0.0);
    for (var k = r.x; k < r.y; k++) {
        sm += exp((quad(pin_pos(c, netpins(k))) - mx) * ig);
    }
    W[OAGG() + id * 2u] = mx;
    W[OAGG() + id * 2u + 1u] = sm;
}

@compute @workgroup_size(64)
fn step(@builtin(global_invocation_id) g: vec3<u32>) {
    let id = g.x + g.y * 65535u * 64u;
    if (id >= P.c * P.np) { return; }
    let c = id / P.np;
    let i = id % P.np;
    let info = part(i);
    let pc = cur[id];
    if (info.y == 0u) { nxt[id] = pc; return; }
    let s = sched();
    let ig = 1.0 / s.x;
    let r = M[OT() + id];
    var gr = vec2<f32>(0.0);
    // The slope by the part's angle, where it may stand at any.
    let ang = ANGLES && may_angle(i);
    var tq = 0.0;
    var dh = vec2<f32>(0.0);
    if (ang) { dh = ext_dh(i, r); }
    // Wire: the slope of log-sum-exp is a softmax over the net's pins.
    for (var k = info.z; k < info.w; k++) {
        let n = pins(k).y;
        let po = pinq(k, r);
        let p = pc + po;
        let a = (c * P.nn + n) * 2u;
        let e = exp((quad(p) - W[OAGG() + a]) * ig) / W[OAGG() + a + 1u];
        var f = vec2<f32>(1.0);
        if (P.metric != 0u) {
            // The smooth width and height of the net (log-sum-exp of both ends).
            let m = W[OAGG() + a] + s.x * log(W[OAGG() + a + 1u]);
            f = blen_slope(max(vec2<f32>(m.x + m.y, m.z + m.w), vec2<f32>(0.0)));
        }
        let gk = netw(n) * f * vec2<f32>(e.x - e.y, e.z - e.w);
        gr += gk;
        tq += dot(gk, vec2<f32>(po.y, -po.x));
    }
    // Overlap: pushed apart along the axis where they overlap least, in proportion to the other.
    let ea = extq(i, r);
    let alo = pc + ea.xy;
    let ahi = pc + ea.zw;
    for (var j = 0u; j < P.np; j++) {
        if (j == i || (info.x & part(j).x & SIDES) == 0u) { continue; }
        let jd = c * P.np + j;
        gr -= s.y * pair_push(i, pc, r, j, cur[jd], M[OT() + jd]);
        if (P.charge > 0.0) {
            let cs = pair_charge_slope(i, pc, r, j, cur[jd], M[OT() + jd]);
            gr += cs.xy;
            tq += cs.z;
        }
        if (ang) {
            // Overlap grows with the box: by the sides of this part's box that bound what they share.
            let eb = extq(j, M[OT() + jd]);
            let blo = cur[jd] + eb.xy;
            let bhi = cur[jd] + eb.zw;
            let o = min(ahi, bhi) - max(alo, blo);
            if (o.x > 0.0 && o.y > 0.0) {
                let nx = select(0.0, 1.0, ahi.x < bhi.x) + select(0.0, 1.0, alo.x > blo.x);
                let ny = select(0.0, 1.0, ahi.y < bhi.y) + select(0.0, 1.0, alo.y > blo.y);
                tq += s.y * (o.y * nx * dh.x + o.x * ny * dh.y);
            }
        }
    }
    let es = part_edge_slope(i, pc, r);
    gr += es.xy;
    tq += es.z;
    // Outside the board: quadratic in the distance of the body (box without halo).
    let h = halo(i);
    // Off what is closed to the body, along the axis where it reaches in least.
    for (var k = 0u; k < P.nblock; k++) {
        if ((info.x & block_side(k)) == 0u) { continue; }
        let b = block(k);
        let o = min(ahi - h, b.zw) - max(alo + h, b.xy);
        if (o.x <= 0.0 || o.y <= 0.0) { continue; }
        let d = (alo + ahi) * 0.5 - (b.xy + b.zw) * 0.5;
        gr -= s.y * select(vec2<f32>(o.y * select(-1.0, 1.0, d.x >= 0.0), 0.0), vec2<f32>(0.0, o.x * select(-1.0, 1.0, d.y >= 0.0)), o.y < o.x);
    }
    let blo = alo + h;
    let bhi = ahi - h;
    gr += 2.0 * P.mu * (max(bhi - P.inner.zw, vec2<f32>(0.0)) - max(P.inner.xy - blo, vec2<f32>(0.0)));
    // Adam.
    let m = W[id];
    let mm = 0.9 * m.xy + 0.1 * gr;
    let vv = 0.999 * m.zw + 0.001 * gr * gr;
    let t = f32(M[0] + 1u);
    let mh = mm / (1.0 - pow(0.9, t));
    let vh = vv / (1.0 - pow(0.999, t));
    let np_ = hold(i, pc - s.z * mh / (sqrt(vh) + 1e-6), r);
    nxt[id] = np_;
    set_heat(id, 0.8 * heat(id) + 0.2 * length(np_ - pc) / max(s.z, 1e-3));
    W[id] = vec4<f32>(mm, vv);
    if (ang) {
        // Adam on the angle too; ang_commit puts it into the turn word once all have stepped.
        let o = OAF() + 3u * id;
        let am = 0.9 * bitcast<f32>(M[o + 1u]) + 0.1 * tq;
        let av = 0.999 * bitcast<f32>(M[o + 2u]) + 0.001 * tq * tq;
        let phi = bitcast<f32>(M[o]) - s.z * P.aturn * (am / (1.0 - pow(0.9, t))) / (sqrt(av / (1.0 - pow(0.999, t))) + 1e-6);
        M[o] = bitcast<u32>(phi);
        M[o + 1u] = bitcast<u32>(am);
        M[o + 2u] = bitcast<u32>(av);
    }
}

// The angles the smooth stage stepped to, into the turn words (tenths of a degree). Past 45
// degrees the quarter turn goes on by one and the angle starts from the other side.
@compute @workgroup_size(64)
fn ang_commit(@builtin(global_invocation_id) g: vec3<u32>) {
    let id = g.x + g.y * 65535u * 64u;
    if (id >= P.c * P.np || !ANGLES) { return; }
    if (!may_angle(id % P.np)) { return; }
    let o = OAF() + 3u * id;
    var phi = bitcast<f32>(M[o]);
    var r = M[OT() + id] & 3u;
    let q = 0.78539816;
    if (phi > q) { phi -= 2.0 * q; r = (r + 1u) & 3u; }
    if (phi < -q) { phi += 2.0 * q; r = (r + 3u) & 3u; }
    phi = clamp(phi, -q, q);
    M[o] = bitcast<u32>(phi);
    M[OT() + id] = r | ang_code(phi);
}

// The middle held where the body stays inside the board; a body wider than the board in the middle.
fn keep_in(p: vec2<f32>, e: vec4<f32>, h: f32) -> vec2<f32> {
    let lo = P.inner.xy - (e.xy + h);
    let hi = P.inner.zw - (e.zw - h);
    return select(clamp(p, lo, hi), (lo + hi) * 0.5, lo > hi);
}

// Part i's place held inside the board, and flush with its edge if it is bound to one.
fn hold(i: u32, p: vec2<f32>, r: u32) -> vec2<f32> {
    let e = extq(i, r);
    let h = halo(i);
    var q = keep_in(p, e, h);
    let ed = u32(ext(P.np * 4u + i).z);
    let lo = P.inner.xy - (e.xy + h);
    let hi = P.inner.zw - (e.zw - h);
    if (ed == 1u) { q.x = lo.x; }
    if (ed == 2u) { q.y = lo.y; }
    if (ed == 3u) { q.x = hi.x; }
    if (ed == 4u) { q.y = hi.y; }
    return q;
}

// The turn part i must keep, or 4 if it may turn.
fn fixed_turn(i: u32) -> u32 {
    let f = u32(ext(P.np * 4u + i).w);
    return select(4u, f - 1u, f > 0u);
}

fn box_overlap(alo: vec2<f32>, ahi: vec2<f32>, blo: vec2<f32>, bhi: vec2<f32>) -> f32 {
    let o = max(min(ahi, bhi) - max(alo, blo), vec2<f32>(0.0));
    return o.x * o.y;
}

// A part's boxes ("tetris": a macro has several): the first of them in ext and how many per turn.
// A part of one box points at its own four in ext.
fn nsub(i: u32) -> vec2<u32> {
    let v = ext(P.np * 4u + i);
    return vec2<u32>(u32(v.x), u32(v.y));
}

// Box s of part i turned r: its one box at any angle, or one of a macro's at its quarter turn.
fn subq(i: u32, a: vec2<u32>, r: u32, s: u32) -> vec4<f32> {
    if (a.y == 1u) { return extq(i, r); }
    return ext(a.x + (r & 3u) * a.y + s);
}

// May part i stand at any angle: it moves, no turn is asked of it, no edge holds it, it is one box.
fn may_angle(i: u32) -> bool {
    let v = ext(P.np * 4u + i);
    return part(i).y == 1u && u32(v.w) == 0u && u32(v.z) == 0u && u32(v.y) == 1u;
}

// Do the outer boxes of two parts meet (the quick test before their own boxes)?
fn outer_meet(i: u32, p: vec2<f32>, ri: u32, j: u32, q: vec2<f32>, rj: u32) -> bool {
    let ea = extq(i, ri);
    let eb = extq(j, rj);
    let o = min(p + ea.zw, q + eb.zw) - max(p + ea.xy, q + eb.xy);
    return o.x > 0.0 && o.y > 0.0;
}

// Overlap of part i at p turned ri with part j at q turned rj, box by box (mm²).
fn pair_ov(i: u32, p: vec2<f32>, ri: u32, j: u32, q: vec2<f32>, rj: u32) -> f32 {
    if (!outer_meet(i, p, ri, j, q, rj)) { return 0.0; }
    let a = nsub(i);
    let b = nsub(j);
    var o = 0.0;
    for (var s = 0u; s < a.y; s++) {
        let ea = subq(i, a, ri, s);
        for (var t = 0u; t < b.y; t++) {
            let eb = subq(j, b, rj, t);
            o += box_overlap(p + ea.xy, p + ea.zw, q + eb.xy, q + eb.zw);
        }
    }
    return o;
}

// The push on part i from part j: per pair of boxes that overlap, along the axis where they
// overlap least, in proportion to the other.
fn pair_push(i: u32, p: vec2<f32>, ri: u32, j: u32, q: vec2<f32>, rj: u32) -> vec2<f32> {
    var g = vec2<f32>(0.0);
    if (!outer_meet(i, p, ri, j, q, rj)) { return g; }
    let a = nsub(i);
    let b = nsub(j);
    for (var s = 0u; s < a.y; s++) {
        let ea = subq(i, a, ri, s);
        let alo = p + ea.xy;
        let ahi = p + ea.zw;
        for (var t = 0u; t < b.y; t++) {
            let eb = subq(j, b, rj, t);
            let blo = q + eb.xy;
            let bhi = q + eb.zw;
            let o = min(ahi, bhi) - max(alo, blo);
            if (o.x <= 0.0 || o.y <= 0.0) { continue; }
            var d = (alo + ahi) * 0.5 - (blo + bhi) * 0.5;
            if (d.x == 0.0 && d.y == 0.0) { d = select(vec2<f32>(-1.0, 1.0), vec2<f32>(1.0, -1.0), i > j); }
            g += vec2<f32>(o.y * sign(d.x), o.x * sign(d.y));
        }
    }
    return g;
}

// Charge (PCB-386, a trial). Every pin of a board's net (the first P.nreal nets) carries a charge.
// Pins of different nets on different parts push each other apart: P.charge times
// (1 + r/R0)^-P.cpow, less what that is at the reach P.creach, where it ends, times the factors
// of both their nets (netq). Pins of one net do not push: the wire's length pulls them together.
// P.charge 0: none of this runs.
const CHARGE_R0 = 0.5;

// Do the outer boxes of two parts come nearer than the charges reach?
fn charge_near(i: u32, p: vec2<f32>, ri: u32, j: u32, q: vec2<f32>, rj: u32) -> bool {
    let ea = extq(i, ri);
    let eb = extq(j, rj);
    let gap = max(p + ea.xy - (q + eb.zw), q + eb.xy - (p + ea.zw));
    return gap.x < P.creach && gap.y < P.creach;
}

// The energy of the charges of part i at p turned ri against those of part j at q turned rj.
fn pair_charge(i: u32, p: vec2<f32>, ri: u32, j: u32, q: vec2<f32>, rj: u32) -> f32 {
    if (!charge_near(i, p, ri, j, q, rj)) { return 0.0; }
    let a = part(i);
    let b = part(j);
    var e = 0.0;
    for (var k = a.z; k < a.w; k++) {
        let n1 = pins(k).y;
        if (n1 >= P.nreal) { continue; }
        let pa = p + pinq(k, ri);
        for (var m = b.z; m < b.w; m++) {
            let n2 = pins(m).y;
            if (n2 >= P.nreal || n2 == n1) { continue; }
            let r = distance(pa, q + pinq(m, rj));
            if (r < P.creach) {
                if (NETQ) {
                    e += netq(n1) * netq(n2) * (pow(1.0 + r / CHARGE_R0, -P.cpow) - P.ccut);
                } else {
                    e += pow(1.0 + r / CHARGE_R0, -P.cpow) - P.ccut;
                }
            }
        }
    }
    return P.charge * e;
}

// The slope of that energy by where part i stands (x, y) and by its angle (z).
fn pair_charge_slope(i: u32, p: vec2<f32>, ri: u32, j: u32, q: vec2<f32>, rj: u32) -> vec3<f32> {
    var g = vec3<f32>(0.0);
    if (!charge_near(i, p, ri, j, q, rj)) { return g; }
    let a = part(i);
    let b = part(j);
    for (var k = a.z; k < a.w; k++) {
        let n1 = pins(k).y;
        if (n1 >= P.nreal) { continue; }
        let oa = pinq(k, ri);
        let pa = p + oa;
        for (var m = b.z; m < b.w; m++) {
            let n2 = pins(m).y;
            if (n2 >= P.nreal || n2 == n1) { continue; }
            let d = pa - (q + pinq(m, rj));
            let r = length(d);
            if (r < P.creach) {
                var w = d / max(r, 1e-4) * pow(1.0 + r / CHARGE_R0, -P.cpow - 1.0);
                if (NETQ) { w *= netq(n1) * netq(n2); }
                g += vec3<f32>(w, dot(w, vec2<f32>(oa.y, -oa.x)));
            }
        }
    }
    return -P.charge * P.cpow / CHARGE_R0 * g;
}

// The edge of the board is a slope the charges are pushed off (PCB-393): every charged pin has,
// for each side of the room, the energy of P.cedge charges standing on that side straight across
// from it. Without it charges that reach far gather along the edges.
fn edge_k(d: f32) -> f32 {
    let x = max(d, 0.0);
    if (x >= P.creach) { return 0.0; }
    return pow(1.0 + x / CHARGE_R0, -P.cpow) - P.ccut;
}
fn edge_dk(d: f32) -> f32 {
    let x = max(d, 0.0);
    if (x >= P.creach) { return 0.0; }
    return pow(1.0 + x / CHARGE_R0, -P.cpow - 1.0);
}

// The energy of part i's charges at p turned r against the edges, and its slope by p.
fn part_edge(i: u32, p: vec2<f32>, r: u32) -> f32 {
    if (P.charge <= 0.0 || P.cedge <= 0.0) { return 0.0; }
    let a = part(i);
    var e = 0.0;
    for (var k = a.z; k < a.w; k++) {
        if (pins(k).y >= P.nreal) { continue; }
        let q = p + pinq(k, r);
        e += edge_k(q.x - P.inner.x) + edge_k(P.inner.z - q.x) + edge_k(q.y - P.inner.y) + edge_k(P.inner.w - q.y);
    }
    return P.charge * P.cedge * e;
}
fn part_edge_slope(i: u32, p: vec2<f32>, r: u32) -> vec3<f32> {
    var g = vec3<f32>(0.0);
    if (P.charge <= 0.0 || P.cedge <= 0.0) { return g; }
    let a = part(i);
    for (var k = a.z; k < a.w; k++) {
        if (pins(k).y >= P.nreal) { continue; }
        let o = pinq(k, r);
        let q = p + o;
        let w = vec2<f32>(edge_dk(P.inner.z - q.x) - edge_dk(q.x - P.inner.x), edge_dk(P.inner.w - q.y) - edge_dk(q.y - P.inner.y));
        g += vec3<f32>(w, dot(w, vec2<f32>(o.y, -o.x)));
    }
    return P.charge * P.cedge * P.cpow / CHARGE_R0 * g;
}

fn outside(lo: vec2<f32>, hi: vec2<f32>) -> f32 {
    let d = max(P.inner.xy - lo, vec2<f32>(0.0)) + max(hi - P.inner.zw, vec2<f32>(0.0));
    return dot(d, d);
}

// Wire of the nets of part i of candidate c, the part standing at p turned r (each net once).
fn part_wire(c: u32, i: u32, p: vec2<f32>, r: u32) -> f32 {
    let info = part(i);
    var cost = 0.0;
    for (var k = info.z; k < info.w; k++) {
        let n = pins(k).y;
        var seen = false;
        for (var k2 = info.z; k2 < k; k2++) { if (pins(k2).y == n) { seen = true; break; } }
        if (seen) { continue; }
        var lo = vec2<f32>(1e30);
        var hi = vec2<f32>(-1e30);
        let nr = netr(n);
        for (var q = nr.x; q < nr.y; q++) {
            let pk = netpins(q);
            var x: vec2<f32>;
            if (pins(pk).x == i) { x = p + pinq(pk, r); } else { x = pin_pos(c, pk); }
            lo = min(lo, x);
            hi = max(hi, x);
        }
        cost += netw(n) * blen(hi - lo);
    }
    return cost;
}

// Overlap of part i's body at p turned r with block k, mm².
fn block_ov(i: u32, side: u32, p: vec2<f32>, r: u32, k: u32) -> f32 {
    if ((side & block_side(k)) == 0u) { return 0.0; }
    let e = extq(i, r);
    let h = halo(i);
    let b = block(k);
    return box_overlap(p + e.xy + h, p + e.zw - h, b.xy, b.zw);
}

// The energy of part i's charges against all others', standing at p turned r.
fn part_charge(c: u32, i: u32, p: vec2<f32>, r: u32) -> f32 {
    let side = part(i).x;
    var e = 0.0;
    if (P.charge <= 0.0) { return e; }
    for (var j = 0u; j < P.np; j++) {
        if (j == i || (side & part(j).x & SIDES) == 0u) { continue; }
        let jd = c * P.np + j;
        e += pair_charge(i, p, r, j, cur[jd], M[OT() + jd] & TURN_BITS);
    }
    return e + part_edge(i, p, r);
}

// Overlap of part i of candidate c with all others, standing at p turned r, mm².
fn part_overlap(c: u32, i: u32, p: vec2<f32>, r: u32) -> f32 {
    let side = part(i).x;
    var ov = 0.0;
    for (var j = 0u; j < P.np; j++) {
        if (j == i || (side & part(j).x & SIDES) == 0u) { continue; }
        let jd = c * P.np + j;
        ov += pair_ov(i, p, r, j, cur[jd], M[OT() + jd] & TURN_BITS);
    }
    for (var k = 0u; k < P.nblock; k++) { ov += block_ov(i, side, p, r, k); }
    return ov;
}

// What part i of candidate c costs standing at turn r: its nets, its overlap, its distance outside.
fn part_cost(c: u32, i: u32, r: u32, lam: f32) -> f32 {
    let pc = cur[c * P.np + i];
    let ea = extq(i, r);
    let h = halo(i);
    return part_wire(c, i, pc, r) + lam * part_overlap(c, i, pc, r) + P.mu * outside(pc + ea.xy + h, pc + ea.zw - h) + part_charge(c, i, pc, r);
}

@compute @workgroup_size(64)
fn rotate(@builtin(global_invocation_id) g: vec3<u32>) {
    let id = g.x + g.y * 65535u * 64u;
    if (id >= P.c * P.np) { return; }
    let c = id / P.np;
    let i = id % P.np;
    if (part(i).y == 0u || fixed_turn(i) < 4u) { return; }
    let lam = sched().y;
    let now = M[OT() + id] & TURN_BITS;
    var best = now;
    var bc = part_cost(c, i, now, lam) - 1e-3;
    for (var q = 0u; q < 4u; q++) {
        // The angle on top of the quarter turn stays.
        let r = (now & 0xFFCu) | q;
        if (r == now) { continue; }
        let k = part_cost(c, i, r, lam);
        if (k < bc) { bc = k; best = r; }
    }
    // The new turn waits in the high bits (from bit 16) while the others still read the old one in the low
    // bits; rot_commit puts it in place once all have chosen (so the result does not hang on
    // which thread runs first).
    M[OT() + id] = now | ((best + 1u) << 16u);
}

@compute @workgroup_size(64)
fn rot_commit(@builtin(global_invocation_id) g: vec3<u32>) {
    let id = g.x + g.y * 65535u * 64u;
    if (id >= P.c * P.np) { return; }
    let t = M[OT() + id];
    if (t > 0xFFFFu) { M[OT() + id] = (t >> 16u) - 1u; }
}

@compute @workgroup_size(64)
fn score_all(@builtin(global_invocation_id) g: vec3<u32>) {
    let c = g.x;
    if (c >= P.c) { return; }
    var wire = 0.0;
    for (var n = 0u; n < P.nn; n++) {
        var lo = vec2<f32>(1e30);
        var hi = vec2<f32>(-1e30);
        let nr = netr(n);
        for (var q = nr.x; q < nr.y; q++) {
            let p = pin_pos(c, netpins(q));
            lo = min(lo, p);
            hi = max(hi, p);
        }
        wire += netw(n) * blen(hi - lo);
    }
    var ov = 0.0;
    var oh = 0.0;
    var ch = 0.0;
    for (var i = 0u; i < P.np; i++) {
        let id = c * P.np + i;
        let ea = extq(i, M[OT() + id]);
        let alo = cur[id] + ea.xy;
        let ahi = cur[id] + ea.zw;
        for (var j = i + 1u; j < P.np; j++) {
            if ((part(i).x & part(j).x & SIDES) == 0u || (part(i).y == 0u && part(j).y == 0u)) { continue; }
            let jd = c * P.np + j;
            ov += pair_ov(i, cur[id], M[OT() + id], j, cur[jd], M[OT() + jd]);
            if (P.charge > 0.0) { ch += pair_charge(i, cur[id], M[OT() + id], j, cur[jd], M[OT() + jd]); }
        }
        if (part(i).y == 1u) {
            ch += part_edge(i, cur[id], M[OT() + id]);
            let h = halo(i);
            let blo = alo + h;
            let bhi = ahi - h;
            let a = max(bhi - blo, vec2<f32>(0.0));
            let o = max(min(bhi, P.inner.zw) - max(blo, P.inner.xy), vec2<f32>(0.0));
            oh += a.x * a.y - o.x * o.y;
            for (var k = 0u; k < P.nblock; k++) { ov += block_ov(i, part(i).x, cur[id], M[OT() + id], k); }
        }
    }
    set_score(c, vec4<f32>(wire, ov, oh, wire + P.penalty * (ov + oh) + ch));
}

@compute @workgroup_size(1)
fn tick() {
    M[0] = M[0] + 1u;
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
// candidate, and the candidate's own state (middles, turns, the boxes of its nets) is held in the
// workgroup's memory for the round: only the board's shared tables are read from the GPU's memory.
// Thread 0 proposes a move; all threads weigh its overlap; thread 0 weighs its wire from the kept
// boxes of the nets (a net is read again only when a moving pin stood on the edge of its box, a
// large one by all threads); thread 0 takes the move or not. A move that adds overlap is refused,
// one that takes it away is welcome, and a jump anywhere lets a crowded part find room.
// The sizes here are put to the board's own by `shader_for` (mod.rs), as far as the GPU's
// workgroup memory goes.
const MAX_NP = 96u;
const MAX_NN = 128u;
const MAX_PART_NETS = 48u;
// Nets of at most this many pins are read again by thread 0 alone.
const SMALL_NET = 16u;
// Threads per candidate in the annealing: one SIMD group on Apple GPUs.
const WG = 32u;
// A pin nearer the edge of its net's box than this counts as on it.
const ON_EDGE = 1e-4;

var<workgroup> s_pos: array<vec2<f32>, MAX_NP>;
var<workgroup> s_turn: array<u32, MAX_NP>;
var<workgroup> s_box: array<vec4<f32>, MAX_NN>;
var<workgroup> w_i: u32;
var<workgroup> w_r: u32;
var<workgroup> w_p: vec2<f32>;
var<workgroup> w_flag: u32;
var<workgroup> red: array<vec4<f32>, WG>;
var<workgroup> rlo: array<vec2<f32>, WG>;
var<workgroup> rhi: array<vec2<f32>, WG>;
var<workgroup> nb: array<vec4<f32>, MAX_PART_NETS>;
var<workgroup> bigs: array<u32, MAX_PART_NETS>;

// The box of every net of every candidate, before the annealing keeps it up to date.
@compute @workgroup_size(64)
fn net_box(@builtin(global_invocation_id) g: vec3<u32>) {
    let id = g.x + g.y * 65535u * 64u;
    if (id >= P.c * P.nn) { return; }
    let c = id / P.nn;
    let r = netr(id % P.nn);
    var lo = vec2<f32>(1e30);
    var hi = vec2<f32>(-1e30);
    for (var k = r.x; k < r.y; k++) {
        let x = pin_pos(c, netpins(k));
        lo = min(lo, x);
        hi = max(hi, x);
    }
    W[OBOX() + id] = vec4<f32>(lo, hi);
}

// A pin where the candidate in the workgroup's memory has it, part i moved to p turned r.
fn s_pin_moved(k: u32, i: u32, p: vec2<f32>, r: u32) -> vec2<f32> {
    let j = pins(k).x;
    if (j == i) { return p + pinq(k, r); }
    return s_pos[j] + pinq(k, s_turn[j]);
}

@compute @workgroup_size(WG)
fn anneal(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) l: u32) {
    let c = wg.x + wg.y * 65535u;
    if (c >= P.c || frozen(c) == 1u) { return; }
    for (var j = l; j < P.np; j += WG) {
        s_pos[j] = cur[c * P.np + j];
        s_turn[j] = M[OT() + c * P.np + j];
    }
    for (var n = l; n < P.nn; n += WG) {
        s_box[n] = W[OBOX() + c * P.nn + n];
    }
    workgroupBarrier();
    let t = f32(M[1]) / f32(max(P.asteps, 1u));
    let temp = P.t0 * pow(P.t1 / P.t0, t);
    let reach = P.r0 * pow(P.r1 / P.r0, t);
    var s = M[4u + c];
    for (var m = 0u; m < P.amoves; m++) {
        if (l == 0u) {
            var i = pcg(&s) % P.np;
            for (var tries = 0u; tries < 8u && part(i).y == 0u; tries++) { i = pcg(&s) % P.np; }
            let old = s_pos[i];
            var nr = s_turn[i];
            var p = old;
            let kind = unit(&s);
            if (kind < 0.1) {
                nr = (nr & 0xFFCu) | (pcg(&s) % 4u);
                if (fixed_turn(i) < 4u) { nr = fixed_turn(i); }
                if (ANGLES && may_angle(i) && unit(&s) < 0.5) {
                    // Half of the turns are a nudge of the angle instead, smaller as the reach shrinks.
                    let a = i32((s_turn[i] >> 2u) & 1023u);
                    let v = select(a, a - 1024, a >= 512);
                    let nv = clamp(v + i32(round((unit(&s) * 2.0 - 1.0) * (5.0 + 40.0 * reach))), -450, 450);
                    nr = (s_turn[i] & 3u) | ((u32(nv) & 1023u) << 2u);
                }
            } else if (kind < 0.25) {
                p = mix(P.inner.xy, P.inner.zw, vec2<f32>(unit(&s), unit(&s)));
            } else {
                p = old + (vec2<f32>(unit(&s), unit(&s)) * 2.0 - 1.0) * reach;
            }
            w_i = i;
            w_r = nr;
            w_p = hold(i, p, nr);
        }
        let i = workgroupUniformLoad(&w_i);
        let nr = w_r;
        let p = w_p;
        let old = s_pos[i];
        let oldr = s_turn[i];
        let info = part(i);
        let pn = pnr(i);
        // Overlap before and after (x, y), and the charges' energy (z, w), over the other parts in
        // parallel.
        var acc = vec4<f32>(0.0);
        for (var j = l; j < P.np; j += WG) {
            if (j == i || (info.x & part(j).x & SIDES) == 0u) { continue; }
            let q = s_pos[j];
            acc.x += pair_ov(i, old, oldr, j, q, s_turn[j]);
            acc.y += pair_ov(i, p, nr, j, q, s_turn[j]);
            if (P.charge > 0.0) {
                acc.z += pair_charge(i, old, oldr, j, q, s_turn[j]);
                acc.w += pair_charge(i, p, nr, j, q, s_turn[j]);
            }
        }
        for (var k = l; k < P.nblock; k += WG) {
            acc.x += block_ov(i, info.x, old, oldr, k);
            acc.y += block_ov(i, info.x, p, nr, k);
        }
        red[l] = acc;
        workgroupBarrier();
        for (var st = WG / 2u; st > 0u; st >>= 1u) {
            if (l < st) { red[l] += red[l + st]; }
            workgroupBarrier();
        }
        // Wire: the new box of each of the part's nets, by thread 0 where it can.
        let pend = pn.y;
        if (l == 0u) {
            var big = 0u;
            for (var t = pn.x; t < pend; t++) {
                let pe = pnl(t);
                let n = pe.x;
                let ob = s_box[n];
                var inside = true;
                var bx = ob;
                for (var k = pe.y; k < pe.z; k++) {
                    let a0 = old + pinq(k, oldr);
                    let b0 = p + pinq(k, nr);
                    if (any(a0 <= ob.xy + ON_EDGE) || any(a0 >= ob.zw - ON_EDGE)) { inside = false; }
                    bx = vec4<f32>(min(bx.xy, b0), max(bx.zw, b0));
                }
                let rg = netr(n);
                if (!inside) {
                    if (rg.y - rg.x <= SMALL_NET) {
                        var lo = vec2<f32>(1e30);
                        var hi = vec2<f32>(-1e30);
                        for (var q = rg.x; q < rg.y; q++) {
                            let b0 = s_pin_moved(netpins(q), i, p, nr);
                            lo = min(lo, b0);
                            hi = max(hi, b0);
                        }
                        bx = vec4<f32>(lo, hi);
                    } else {
                        bigs[big] = t;
                        big += 1u;
                    }
                }
                nb[t - pn.x] = bx;
            }
            w_flag = big;
        }
        let nbig = workgroupUniformLoad(&w_flag);
        for (var u = 0u; u < nbig; u++) {
            let t = workgroupUniformLoad(&bigs[u]);
            let rg = netr(pnl(t).x);
            var lo = vec2<f32>(1e30);
            var hi = vec2<f32>(-1e30);
            for (var q = rg.x + l; q < rg.y; q += WG) {
                let b0 = s_pin_moved(netpins(q), i, p, nr);
                lo = min(lo, b0);
                hi = max(hi, b0);
            }
            rlo[l] = lo;
            rhi[l] = hi;
            workgroupBarrier();
            for (var st = WG / 2u; st > 0u; st >>= 1u) {
                if (l < st) {
                    rlo[l] = min(rlo[l], rlo[l + st]);
                    rhi[l] = max(rhi[l], rhi[l + st]);
                }
                workgroupBarrier();
            }
            if (l == 0u) { nb[t - pn.x] = vec4<f32>(rlo[0], rhi[0]); }
            workgroupBarrier();
        }
        if (l == 0u && info.y == 1u) {
            var w01 = vec2<f32>(0.0);
            for (var t = pn.x; t < pend; t++) {
                let n = pnl(t).x;
                let d0 = s_box[n].zw - s_box[n].xy;
                let d1 = nb[t - pn.x].zw - nb[t - pn.x].xy;
                w01 += netw(n) * vec2<f32>(blen(d0), blen(d1));
            }
            let ov = red[0];
            if (ov.y <= ov.x + 1e-6) {
                let d = w01.y - w01.x + P.penalty * (ov.y - ov.x) + ov.w - ov.z + part_edge(i, p, nr) - part_edge(i, old, oldr);
                if (d <= 0.0 || unit(&s) < exp(-d / temp)) {
                    s_pos[i] = p;
                    s_turn[i] = nr;
                    let id = c * P.np + i;
                    set_heat(id, min(heat(id) + 0.3 + length(p - old) / max(reach, 0.1), 3.0));
                    for (var t = pn.x; t < pend; t++) {
                        s_box[pnl(t).x] = nb[t - pn.x];
                    }
                }
            }
        }
        workgroupBarrier();
    }
    // Back to the GPU's memory; heat fades, so the view shows where the moves are now.
    for (var j = l; j < P.np; j += WG) {
        cur[c * P.np + j] = s_pos[j];
        M[OT() + c * P.np + j] = s_turn[j];
        set_heat(c * P.np + j, heat(c * P.np + j) * 0.85);
    }
    for (var n = l; n < P.nn; n += WG) {
        W[OBOX() + c * P.nn + n] = s_box[n];
    }
    if (l == 0u) { M[4u + c] = s; }
}

@compute @workgroup_size(64)
fn breed(@builtin(global_invocation_id) g: vec3<u32>) {
    let id = g.x + g.y * 65535u * 64u;
    if (id >= P.pad1 * P.np) { return; }
    let br = breeds(id / P.np);
    let i = id % P.np;
    let pa = cur[br.a * P.np + i];
    let pb = cur[br.b * P.np + i];
    let in_a = all(pa >= br.rect.xy) && all(pa <= br.rect.zw);
    let in_b = all(pb >= br.rect.xy) && all(pb <= br.rect.zw);
    let src = select(br.b, br.a, in_a || in_b) * P.np + i;
    let dst = br.child * P.np + i;
    cur[dst] = cur[src];
    M[OT() + dst] = M[OT() + src];
    // A new child glows, so the view shows each generation being born.
    set_heat(dst, select(0.0, 2.0, part(i).y == 1u));
}

@compute @workgroup_size(1)
fn tick_anneal() {
    M[1] = M[1] + 1u;
}
