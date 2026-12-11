// SPDX-License-Identifier: Apache-2.0
// A thousand boards in a grid, drawn straight from the placement's buffers: every part a box,
// coloured by how much it moves now (its heat). At the end the weak ones fade, the best ten get a
// gold frame and the winner is drawn large in the middle.

struct View {
    win: vec2<f32>,       // window, px
    cell: vec2<f32>,      // one cell of the grid, px
    grid: vec2<f32>,      // columns, rows
    origin: vec2<f32>,    // top left of the grid, px
    board: vec4<f32>,     // outline, mm: lo.x lo.y hi.x hi.y
    focus: vec4<f32>,     // the winner's panel, px: x y w h
    c: u32, np: u32, winner: u32, pad0: u32,
    fade: f32,            // 0 while running, to 1 at the end
    show: f32,            // the winner's panel, 0..1
    pad1: f32, pad2: f32,
}

@group(0) @binding(0) var<uniform> V: View;
@group(0) @binding(1) var<storage, read> ext: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> part: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read> halo: array<f32>;
@group(0) @binding(4) var<storage, read> turn: array<u32>;
@group(0) @binding(5) var<storage, read> pos: array<vec2<f32>>;
@group(0) @binding(6) var<storage, read> heat: array<f32>;
@group(0) @binding(7) var<storage, read> cand: array<vec4<f32>>;   // rank share 0..1 (0 best), place among the best ten (1..10, 0 none), elite (1), hue of its line (-1 none)

struct Out {
    @builtin(position) at: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) frame: f32,
}

const CORNERS = array<vec2<f32>, 6>(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0));

fn ndc(px: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(px.x / V.win.x * 2.0 - 1.0, 1.0 - px.y / V.win.y * 2.0, 0.0, 1.0);
}

// Board millimetres into a rectangle of the window (x y w h, px), the board's shape kept.
fn place_in(mm: vec2<f32>, r: vec4<f32>) -> vec2<f32> {
    let bw = V.board.z - V.board.x;
    let bh = V.board.w - V.board.y;
    let s = min(r.z / bw, r.w / bh);
    let off = r.xy + (r.zw - vec2<f32>(bw, bh) * s) * 0.5;
    return off + (mm - V.board.xy) * s;
}

fn cell_rect(c: u32) -> vec4<f32> {
    let cols = u32(V.grid.x);
    let at = V.origin + vec2<f32>(f32(c % cols), f32(c / cols)) * V.cell;
    let pad = V.cell * 0.06;
    return vec4<f32>(at + pad, V.cell - 2.0 * pad);
}

// Cold to hot: deep blue, violet, red, orange, near white.
fn hot(t: f32) -> vec3<f32> {
    let x = clamp(t, 0.0, 1.0);
    let a = vec3<f32>(0.10, 0.22, 0.55);
    let b = vec3<f32>(0.55, 0.15, 0.65);
    let c = vec3<f32>(0.95, 0.20, 0.15);
    let d = vec3<f32>(1.00, 0.62, 0.10);
    let e = vec3<f32>(1.00, 0.97, 0.80);
    if (x < 0.25) { return mix(a, b, x / 0.25); }
    if (x < 0.5) { return mix(b, c, (x - 0.25) / 0.25); }
    if (x < 0.75) { return mix(c, d, (x - 0.5) / 0.25); }
    return mix(d, e, (x - 0.75) / 0.25);
}

fn hue(h: f32) -> vec3<f32> {
    let k = vec3<f32>(0.0, 2.0 / 3.0, 1.0 / 3.0);
    return clamp(abs(fract(vec3<f32>(h) + k) * 6.0 - 3.0) - 1.0, vec3<f32>(0.0), vec3<f32>(1.0));
}

// How bright a candidate stays at the end: the best ten fully, the rest by their rank.
fn keep(c: u32) -> f32 {
    let k = cand[c];
    if (k.y > 0.0) { return 1.0; }
    return mix(1.0, 0.18 + 0.3 * (1.0 - k.x), V.fade);
}

fn board_quad(r: vec4<f32>, v: u32, color: vec4<f32>) -> Out {
    let lo = place_in(V.board.xy, r);
    let hi = place_in(V.board.zw, r);
    let k = CORNERS[v];
    var o: Out;
    o.at = ndc(mix(lo, hi, k));
    o.color = color;
    o.uv = k;
    return o;
}

// The board of every candidate, with a frame for the best ten at the end.
@vertex
fn vs_board(@builtin(vertex_index) v: u32, @builtin(instance_index) c: u32) -> Out {
    let k = cand[c];
    var col = vec4<f32>(0.04, 0.16, 0.10, 1.0) * keep(c);
    // In the evolution the board takes the colour of its line: whose descendant it is.
    if (k.w >= 0.0) {
        col = vec4<f32>(mix(vec3<f32>(0.03, 0.05, 0.05), hue(k.w), 0.32) * keep(c), 1.0);
    }
    if (k.y > 0.0) {
        col = mix(col, vec4<f32>(0.95, 0.75, 0.2, 1.0), V.fade * (0.35 + 0.65 * select(0.0, 1.0, k.y == 1.0)));
    }
    col.a = 1.0;
    var o = board_quad(cell_rect(c), v, col);
    o.frame = k.z;
    return o;
}

fn part_quad(c: u32, i: u32, v: u32, r: vec4<f32>, dim: f32) -> Out {
    let id = c * V.np + i;
    let info = part[i];
    var o: Out;
    if (info.x == 0u) {
        o.at = vec4<f32>(2.0, 2.0, 0.0, 1.0);
        return o;
    }
    let e = ext[i * 4u + turn[id]];
    let h = halo[i];
    let p = pos[id];
    let lo = place_in(p + e.xy + h, r);
    let hi = place_in(p + e.zw - h, r);
    let k = CORNERS[v];
    o.at = ndc(mix(lo, hi, k));
    var col: vec3<f32>;
    if (info.y == 0u) {
        col = vec3<f32>(0.55, 0.57, 0.6);
    } else {
        col = hot(sqrt(heat[id] / 1.6));
    }
    // Parts on the back are drawn paler.
    let a = select(0.95, 0.55, info.x == 2u);
    o.color = vec4<f32>(col * dim, a);
    o.uv = k;
    return o;
}

@vertex
fn vs_part(@builtin(vertex_index) v: u32, @builtin(instance_index) n: u32) -> Out {
    let c = n / V.np;
    let i = n % V.np;
    return part_quad(c, i, v, cell_rect(c), keep(c));
}

// The winner's panel: a dark backdrop, its board and its parts, large.
@vertex
fn vs_focus_back(@builtin(vertex_index) v: u32, @builtin(instance_index) n: u32) -> Out {
    var o: Out;
    let k = CORNERS[v];
    if (n == 0u) {
        let r = V.focus + vec4<f32>(-24.0, -24.0, 48.0, 48.0);
        o.at = ndc(r.xy + r.zw * k);
        o.color = vec4<f32>(0.0, 0.0, 0.0, 0.82 * V.show);
        o.uv = k;
        return o;
    }
    let lo = place_in(V.board.xy, V.focus);
    let hi = place_in(V.board.zw, V.focus);
    let g = vec2<f32>(6.0);
    o.at = ndc(mix(lo - g, hi + g, k));
    o.color = vec4<f32>(0.95, 0.75, 0.2, V.show);
    if (n == 2u) {
        o.at = ndc(mix(lo, hi, k));
        o.color = vec4<f32>(0.04, 0.2, 0.12, V.show);
    }
    o.uv = k;
    return o;
}

@vertex
fn vs_focus(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Out {
    var o = part_quad(V.winner, i, v, V.focus, 1.0);
    o.color.a *= V.show;
    return o;
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    // A soft edge on every box, so a part reads as a part and not as a blur.
    let d = min(min(in.uv.x, 1.0 - in.uv.x), min(in.uv.y, 1.0 - in.uv.y));
    // The elite's board: a thin gold frame.
    if (in.frame > 0.5 && d < 0.035) {
        return vec4<f32>(0.95, 0.75, 0.2, 1.0);
    }
    let edge = smoothstep(0.0, 0.12, d);
    return vec4<f32>(in.color.rgb * (0.65 + 0.35 * edge), in.color.a);
}
