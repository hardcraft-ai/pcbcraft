// SPDX-License-Identifier: Apache-2.0
// The board in 3D. Board x runs right, board y (which grows downwards in the CAD file) runs towards
// the viewer, and the board lies flat with its front side up.

import * as THREE from 'three';
import { OrbitControls } from './vendor/OrbitControls.js';
import { pullOf, pullLines, pullHeat, guidesOf, snapTo } from './pull.js';
import { RoomEnvironment } from './vendor/RoomEnvironment.js';
import { VRMLLoader } from './vendor/loaders/VRMLLoader.js';
import { classColours, rimOf, shown } from './classes.js';
import { came, filled, joined } from './pours.js';
import { groupLayout, groupCss, outlineBox, edgeArrowOf, partCorners, partMiddle, EDGE_CSS, EDGE_MISS_CSS } from './groups.js';
import { fly } from './fly.js';
import { glassFibre } from './fr4.js';
import { PICK_HEX, PICK_GROW, PICK_LINE, PICK_DASH, PICK_ROUND, LOCK_HEX, LOCK_GROW, LOCK_LINE, LOCK_DASH, LOCK_ROUND } from './mark.js';

let T = 1.6; // thickness of the board on show, mm: setScene takes it from the board
const OPEN = 0xff4d8d; // a link still to be made, of a net without a class
const OPEN_RED = 0xff2d2d; // a link left open by the routing
const LAYER_COLORS = [0xffb000, 0xa78bfa, 0x34d399, 0xf472b6, 0x60a5fa, 0x22d3ee];
export const MASKS = {
  // `net` is the colour of the net names laid over the tracks: one that is neither the ink of
  // the silkscreen nor lost on the mask. `weave`: how clearly the glass cloth shows through.
  green: { mask: 0x0c5a31, trace: 0x1c8a4c, silk: 0xf2f2ea, net: 0xffd84a },
  black: { mask: 0x0b0c0e, trace: 0x1d2024, silk: 0xf2f2ea, net: 0xffd84a },
  blue: { mask: 0x0c2f6b, trace: 0x1b4fa3, silk: 0xf2f2ea, net: 0xffd84a },
  red: { mask: 0x7a1010, trace: 0xa82424, silk: 0xf2f2ea, net: 0xffd84a },
  purple: { mask: 0x3a1463, trace: 0x5a2896, silk: 0xf4e6b0, net: 0x6ee7f5 },
  white: { mask: 0xe6e6e0, trace: 0xcfcfc6, silk: 0x1b1b1b, net: 0x1d4ed8, weave: 0.08 },
};

const rad = (d) => (d * Math.PI) / 180;
const cuts = new WeakMap(); // the triangles of a piece of poured copper

// Whether a via has copper on layer l: a blind or buried one names its first and last layer.
export function viaOn(v, l) {
  return v.length < 7 || (v[5] <= l && l <= v[6]);
}

export function layerColor(l, n) {
  return l === n - 1 && n > 1 ? LAYER_COLORS[5] : LAYER_COLORS[Math.min(l, 4)];
}

// A V-cut as the maker scores it: a groove a third of the board deep from each side, 30 degrees
// across, so a web of a third is left to break.
// A V-cut is shown broken through: the pieces stand this far apart, mm, so that the line shows
// at any zoom. (The groove itself is a third of the board deep from each face and 0.15 mm wide.)
const VCUT_HALF = 0.6;

// The board scored along the panel's V-cuts. The substrate is drawn once for every piece between
// the grooves, cut to it by clipping planes, and once more for the web under each groove; the
// groove's slopes, bare glass fibre, are laid where the board is.
function scored(geo, maskMat, edgeMat, vcuts, rings) {
  const group = new THREE.Group();
  // Board x and y are world x and z; up is world y.
  const keep = (nx, ny, c) => new THREE.Plane(new THREE.Vector3(nx, 0, ny), -c); // n.p >= c
  const cuts = vcuts.map(([ax, ay, bx, by]) => {
    const len = Math.hypot(bx - ax, by - ay);
    const [ux, uy] = [(bx - ax) / len, (by - ay) / len];
    let [nx, ny] = [-uy, ux];
    // Parallel cuts share one normal, so that they can be ordered along it.
    if (nx < -1e-9 || (Math.abs(nx) < 1e-9 && ny < 0)) [nx, ny] = [-nx, -ny];
    return { ax, ay, ux, uy, len, nx, ny, c: nx * ax + ny * ay };
  });
  const groups = [];
  for (const k of cuts) {
    const g = groups.find((q) => Math.abs(q[0].nx * k.ny - q[0].ny * k.nx) < 1e-6);
    if (g) g.push(k);
    else groups.push([k]);
  }
  // The pieces between the grooves: in each direction, the gaps between the cuts.
  let cells = [[]];
  for (const g of groups) {
    g.sort((a, b) => a.c - b.c);
    const gaps = [];
    for (let i = 0; i <= g.length; i++) {
      const planes = [];
      if (i > 0) planes.push(keep(g[i - 1].nx, g[i - 1].ny, g[i - 1].c + VCUT_HALF));
      if (i < g.length) planes.push(keep(-g[i].nx, -g[i].ny, -(g[i].c - VCUT_HALF)));
      gaps.push(planes);
    }
    cells = cells.flatMap((cell) => gaps.map((planes) => [...cell, ...planes]));
  }
  const piece = (planes) => {
    const mats = [maskMat, edgeMat].map((m) => {
      const c = m.clone();
      c.clippingPlanes = planes;
      return c;
    });
    group.add(new THREE.Mesh(geo, mats));
  };
  for (const planes of cells) piece(planes);
  const bare = edgeMat.clone();
  bare.side = THREE.DoubleSide;
  const pos = [];
  for (const k of cuts) {
    // The broken edges on both sides, where the line runs over the board.
    for (const side of [-1, 1]) {
      for (const [from, to] of insideAlong(rings, k, side * VCUT_HALF)) {
        const at = (t) => [k.ax + k.ux * t + k.nx * side * VCUT_HALF, k.ay + k.uy * t + k.ny * side * VCUT_HALF];
        const [e0, e1] = [at(from), at(to)];
        const q = [[e0, T], [e1, T], [e1, 0], [e0, T], [e1, 0], [e0, 0]];
        for (const [[x, z], h] of q) pos.push(x, h, z);
      }
    }
  }
  const slopes = new THREE.BufferGeometry();
  slopes.setAttribute('position', new THREE.Float32BufferAttribute(pos, 3));
  slopes.computeVertexNormals();
  group.add(new THREE.Mesh(slopes, bare));
  return group;
}

// Where along a cut, offset `off` to one side, the line runs over the board: [from, to] pairs.
function insideAlong(rings, k, off) {
  const [px, py] = [k.ax + k.nx * off, k.ay + k.ny * off];
  const ts = [];
  for (const r of rings) {
    for (let i = 0; i < r.length; i++) {
      const [a, b] = [r[i], r[(i + 1) % r.length]];
      // Where the segment crosses the line, as a distance along it.
      const da = (a[0] - px) * k.nx + (a[1] - py) * k.ny;
      const db = (b[0] - px) * k.nx + (b[1] - py) * k.ny;
      if ((da < 0) === (db < 0)) continue;
      const f = da / (da - db);
      const [x, y] = [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f];
      ts.push((x - px) * k.ux + (y - py) * k.uy);
    }
  }
  ts.sort((a, b) => a - b);
  const out = [];
  for (let i = 0; i + 1 < ts.length; i += 2) {
    const [from, to] = [Math.max(ts[i], 0), Math.min(ts[i + 1], k.len)];
    if (to > from) out.push([from, to]);
  }
  return out;
}

// Join outline segments into closed loops. Returns [] when the outline does not close.
function loops(edges) {
  const key = (x, y) => `${Math.round(x * 1000)},${Math.round(y * 1000)}`;
  const at = new Map();
  edges.forEach((e, i) => {
    for (const k of [key(e[0], e[1]), key(e[2], e[3])]) {
      if (!at.has(k)) at.set(k, []);
      at.get(k).push(i);
    }
  });
  const used = new Array(edges.length).fill(false);
  const out = [];
  for (let s = 0; s < edges.length; s++) {
    if (used[s]) continue;
    const pts = [[edges[s][0], edges[s][1]]];
    let cur = [edges[s][2], edges[s][3]];
    used[s] = true;
    let closed = false;
    for (let guard = 0; guard < edges.length + 2; guard++) {
      if (key(cur[0], cur[1]) === key(pts[0][0], pts[0][1])) {
        closed = true;
        break;
      }
      pts.push(cur);
      const next = (at.get(key(cur[0], cur[1])) || []).find((i) => !used[i]);
      if (next === undefined) break;
      used[next] = true;
      const e = edges[next];
      cur = key(e[0], e[1]) === key(cur[0], cur[1]) ? [e[2], e[3]] : [e[0], e[1]];
    }
    if (closed && pts.length >= 3) out.push(pts);
  }
  return out;
}

function area(pts) {
  let a = 0;
  for (let i = 0; i < pts.length; i++) {
    const [x1, y1] = pts[i];
    const [x2, y2] = pts[(i + 1) % pts.length];
    a += x1 * y2 - x2 * y1;
  }
  return Math.abs(a) / 2;
}

// An outline with its sharp outer corners eased a little, as a cut board's are; the corners of a
// cut-out and arcs already drawn stay as they are. Only for the eye: the board is not changed.
const CORNER = 1; // mm
function eased(pts) {
  let turn = 0;
  for (let i = 0, j = pts.length - 1; i < pts.length; j = i++) turn += pts[j][0] * pts[i][1] - pts[i][0] * pts[j][1];
  const way = Math.sign(turn);
  const out = [];
  pts.forEach((p, i) => {
    const a = pts[(i + pts.length - 1) % pts.length];
    const b = pts[(i + 1) % pts.length];
    const [la, lb] = [Math.hypot(a[0] - p[0], a[1] - p[1]), Math.hypot(b[0] - p[0], b[1] - p[1])];
    const [ux, uy, vx, vy] = [(p[0] - a[0]) / la, (p[1] - a[1]) / la, (b[0] - p[0]) / lb, (b[1] - p[1]) / lb];
    const bend = Math.atan2((ux * vy - uy * vx) * way, ux * vx + uy * vy);
    // How far from the corner the arc begins.
    const d = Math.min(CORNER * Math.tan(bend / 2), la * 0.3, lb * 0.3);
    if (!(bend > 0.6 && bend < 2.6 && d > 0.02)) return out.push(p);
    const r = d / Math.tan(bend / 2);
    const [cx, cy] = [p[0] - ux * d - uy * way * r, p[1] - uy * d + ux * way * r];
    const from = Math.atan2(p[1] - uy * d - cy, p[0] - ux * d - cx);
    for (let k = 0; k <= 8; k++) out.push([cx + r * Math.cos(from + (way * bend * k) / 8), cy + r * Math.sin(from + (way * bend * k) / 8)]);
  });
  return out;
}

// The plain body of a part, middle at the origin: every edge a little round but those on the
// board's side (down; up with `under`). `round`: a can standing on end.
function bodyGeometry(w, h, d, { round = false, under = false } = {}) {
  const [hx, hz] = round ? [Math.min(w, d) / 2, Math.min(w, d) / 2] : [w / 2, d / 2];
  const r = Math.min(0.3, 0.3 * h, 0.24 * Math.min(hx, hz));
  const R = round ? hx : r;
  const around = round ? 8 : 4; // steps of a quarter round the corner
  const over = 4; // steps from the side over to the top
  const pos = [];
  const nor = [];
  const index = [];
  const ring = (y, inset, up) => {
    for (let q = 0; q < 4; q++) {
      const [sx, sz] = [q === 0 || q === 3 ? 1 : -1, q < 2 ? 1 : -1];
      for (let k = 0; k <= around; k++) {
        const t = (q + k / around) * (Math.PI / 2);
        const [c, s] = [Math.cos(t), Math.sin(t)];
        pos.push(sx * (hx - R) + (R - inset) * c, y, sz * (hz - R) + (R - inset) * s);
        nor.push(c * Math.cos(up), Math.sin(up), s * Math.cos(up));
      }
    }
  };
  ring(-h / 2, 0, 0);
  for (let i = 0; i <= over; i++) {
    const a = (i / over) * (Math.PI / 2);
    ring(h / 2 - r + r * Math.sin(a), r * (1 - Math.cos(a)), a);
  }
  const n = 4 * (around + 1);
  for (let i = 0; i <= over; i++) {
    for (let k = 0; k < n; k++) {
      const [a, b] = [i * n + k, i * n + ((k + 1) % n)];
      index.push(a, a + n, b, b, a + n, b + n);
    }
  }
  // The top, and the underside with normals of its own.
  const top = (over + 1) * n;
  for (let k = 1; k < n - 1; k++) index.push(top, top + k + 1, top + k);
  const low = pos.length / 3;
  for (let k = 0; k < n; k++) {
    pos.push(pos[3 * k], pos[3 * k + 1], pos[3 * k + 2]);
    nor.push(0, -1, 0);
  }
  for (let k = 1; k < n - 1; k++) index.push(low, low + k, low + k + 1);
  const geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.Float32BufferAttribute(pos, 3));
  geo.setAttribute('normal', new THREE.Float32BufferAttribute(nor, 3));
  geo.setIndex(index);
  if (under) geo.rotateX(Math.PI);
  return geo;
}

// A PLCC drawn as one: a tall square body with the corner by pin 1 cut off, its leads folded
// under it on all four sides. (The small LED packages of that name are plain boxes.)
const PLCC_HIGH = 3.9; // mm
const isPlcc = (part) => /PLCC/i.test(part.footprint || '') && part.pads.length >= 18;
function plcc(part, bodyMat, real) {
  const xs = part.pads.map((p) => p[0]);
  const zs = part.pads.map((p) => p[1]);
  const [x0, x1, z0, z1] = [Math.min(...xs) - 0.2, Math.max(...xs) + 0.2, Math.min(...zs) - 0.2, Math.max(...zs) + 0.2];
  const h = PLCC_HIGH;
  const r = 0.18;
  const cut = 1.3;
  const s = new THREE.Shape();
  const [a0, a1, b0, b1] = [x0 + r, x1 - r, z0 + r, z1 - r];
  s.moveTo(a0 + cut, b0);
  s.lineTo(a1, b0);
  s.lineTo(a1, b1);
  s.lineTo(a0, b1);
  s.lineTo(a0, b0 + cut);
  s.closePath();
  const geo = new THREE.ExtrudeGeometry(s, { depth: h - 2 * r, bevelThickness: r, bevelSize: r, bevelSegments: 3 });
  // Lying on the board: the drawing's up is the part's down, middle at the origin.
  geo.rotateX(Math.PI / 2);
  geo.translate(-(part.body[0] + part.body[2]) / 2, h / 2 - r, -(part.body[1] + part.body[3]) / 2);
  const body = new THREE.Mesh(geo, bodyMat);
  const tin = new THREE.MeshStandardMaterial({ color: 0xc9ccd1, roughness: 0.28, metalness: 1, transparent: !real, opacity: real ? 1 : 0.05 });
  const leads = new THREE.InstancedMesh(bodyGeometry(0.7, 2.3, 0.36), tin, part.pads.length);
  const M = new THREE.Matrix4();
  const Q = new THREE.Quaternion();
  const up = new THREE.Vector3(0, 1, 0);
  const one = new THREE.Vector3(1, 1, 1);
  part.pads.forEach((p, i) => {
    // The side a pin is on: the edge of the body it lies nearest.
    const gaps = [p[1] - z0, x1 - p[0], z1 - p[1], p[0] - x0];
    const q = gaps.indexOf(Math.min(...gaps));
    const at = [[p[0], z0], [x1, p[1]], [p[0], z1], [x0, p[1]]][q];
    Q.setFromAxisAngle(up, q % 2 ? Math.PI / 2 : 0);
    M.compose(new THREE.Vector3(at[0] - (part.body[0] + part.body[2]) / 2, -h / 2 + 1.1, at[1] - (part.body[1] + part.body[3]) / 2), Q, one);
    leads.setMatrixAt(i, M);
  });
  leads.castShadow = real;
  leads.receiveShadow = real;
  body.add(leads);
  if (part.back) body.rotation.z = Math.PI;
  return body;
}

// An LED with leads (KiCad's LED_D5.0mm, LED_D3.0mm and their like): a coloured lens on a flange
// that is cut flat on the cathode's side, the lead frame showing through.
const LED_COLOURS = [[/red/i, 0xff2418], [/green/i, 0x16d94a], [/yellow/i, 0xffd000], [/blue/i, 0x1f6bff], [/white|clear/i, 0xf2f6ff], [/orange|amber/i, 0xff8a10]];
function ledOf(part) {
  const m = /LED_D(\d+(?:\.\d+)?)mm/i.exec(part.footprint || '');
  if (!m || !part.through || part.pads.length !== 2) return null;
  const d = Number(m[1]);
  const said = `${part.footprint} ${part.value || ''}`;
  const color = (LED_COLOURS.find(([re]) => re.test(said)) || LED_COLOURS[0])[1];
  return { d, h: d === 5 ? 8.6 : d === 3 ? 5.3 : d * 1.75, color };
}
function ledBody(part, led, mat, real) {
  const [R, h] = [led.d / 2, led.h];
  const F = R + 0.4; // the flange
  const fh = Math.min(1, h * 0.15);
  const line = [new THREE.Vector2(0, fh), new THREE.Vector2(R, fh), new THREE.Vector2(R, h - R)];
  for (let i = 1; i <= 10; i++) line.push(new THREE.Vector2(Math.max(0, R * Math.cos((i / 20) * Math.PI)), h - R + R * Math.sin((i / 20) * Math.PI)));
  const body = new THREE.Mesh(new THREE.LatheGeometry(line, 32).translate(0, -h / 2, 0), mat);
  const a = Math.acos(R / F);
  const s = new THREE.Shape();
  s.absarc(0, 0, F, a, 2 * Math.PI - a);
  s.closePath();
  const flange = new THREE.Mesh(new THREE.ExtrudeGeometry(s, { depth: fh, bevelEnabled: false, curveSegments: 32 }).rotateX(-Math.PI / 2).translate(0, -h / 2, 0), mat);
  const [p, q] = part.pads;
  const flip = part.back ? -1 : 1; // a part on the back is turned over about the board's y
  const ang = Math.atan2(p[1] - q[1], flip * (p[0] - q[0]));
  // The drawing's +x, where the flange is flat, towards the cathode, pad 1.
  const inner = new THREE.Group();
  inner.rotation.y = -ang;
  const tin = new THREE.MeshStandardMaterial({ color: 0xc9ccd1, roughness: 0.3, metalness: 0.9, transparent: !real, opacity: real ? 1 : 0.05 });
  const bar = (x, w, y0, y1, t) => {
    const m = new THREE.Mesh(new THREE.BoxGeometry(w, y1 - y0, t), tin);
    m.position.set(x, (y0 + y1) / 2 - h / 2, 0);
    inner.add(m);
  };
  const top = h - R * 1.35;
  const at = Math.min(1.27, R * 0.62);
  bar(at, 0.5, 0.05, top, 0.5);
  bar(at * 0.45, at * 1.3, top - R * 0.45, top, 0.7); // the cup, on the cathode
  bar(-at, 0.5, 0.05, top - R * 0.1, 0.5);
  inner.add(flange);
  body.add(inner);
  flange.castShadow = real;
  if (part.back) body.rotation.z = Math.PI;
  return body;
}

// Parts as toy bricks: a bright colour for each, studs on top.
const BRICKS = [0xd6000a, 0xffb400, 0x0050c8, 0x008a32, 0xff5a00, 0x7cc000, 0x0098c0, 0xff2f88, 0xf0f0ea, 0x6a22c8];
const STUD = 1.27; // mm from stud to stud on small parts, twice that on others
function brickLook(part, w, d) {
  const led = ledOf(part);
  const pitch = Math.min(w, d) < 2.8 ? STUD : 2 * STUD;
  let n = 7;
  for (const c of part.ref) n = (n * 31 + c.charCodeAt(0)) >>> 0;
  n = (n ^ (n >>> 7)) >>> 0;
  return { color: led ? led.color : BRICKS[n % BRICKS.length], h: pitch * (part.through ? 1.2 : 0.8), rough: 0.22, pitch, round: !!led, clear: !!led };
}
function brick(part, look, w, d, mat, real) {
  const body = new THREE.Mesh(bodyGeometry(w, look.h, d, { round: look.round, under: part.back }), mat);
  const fit = (l) => Math.max(1, Math.round(l / look.pitch));
  const [nx, nz] = [fit(w), fit(d)];
  // Studs no farther apart than the part is wide.
  const step = Math.min(look.pitch, w / nx, d / nz);
  const r = step * 0.3;
  const high = step * 0.21;
  const studs = new THREE.InstancedMesh(new THREE.CylinderGeometry(r * 0.97, r, high, 20), mat, nx * nz);
  const M = new THREE.Matrix4();
  for (let i = 0; i < nx; i++) {
    for (let k = 0; k < nz; k++) studs.setMatrixAt(i * nz + k, M.makeTranslation((i - (nx - 1) / 2) * step, ((part.back ? -1 : 1) * (look.h + high)) / 2, (k - (nz - 1) / 2) * step));
  }
  studs.castShadow = real;
  studs.receiveShadow = real;
  body.add(studs);
  return body;
}

function roundedRect(hx, hy, r) {
  const s = new THREE.Shape();
  r = Math.min(r, hx, hy);
  if (r >= Math.min(hx, hy) - 1e-6 && Math.abs(hx - hy) < 1e-6) {
    s.absarc(0, 0, hx, 0, Math.PI * 2);
    return s;
  }
  s.moveTo(-hx + r, -hy);
  s.lineTo(hx - r, -hy);
  if (r > 0) s.absarc(hx - r, -hy + r, r, -Math.PI / 2, 0);
  s.lineTo(hx, hy - r);
  if (r > 0) s.absarc(hx - r, hy - r, r, 0, Math.PI / 2);
  s.lineTo(-hx + r, hy);
  if (r > 0) s.absarc(-hx + r, hy - r, r, Math.PI / 2, Math.PI);
  s.lineTo(-hx, -hy + r);
  if (r > 0) s.absarc(-hx + r, -hy + r, r, Math.PI, Math.PI * 1.5);
  return s;
}

// How much of a part that holds other parts is left to see, and how many parts it must hold: a
// chip with a capacitor or two inside its outline stays a chip.
const GLASS = 0.16;
const HOLDS = 4;

// What a part probably is, from its reference: colour, finish and height of the body.
function bodyLook(part, w, d) {
  const p = (part.ref.match(/^[A-Za-z]+/) || [''])[0].toUpperCase();
  const small = Math.min(w, d);
  const smd = !part.through;
  if (/^(H|MH|FID|TP|LOGO|G|REF)$/.test(p) || part.pads.length === 0) return null;
  if (p === 'C') return smd ? { color: 0xb59a6d, h: Math.min(small * 0.6, 1.2), rough: 0.7 } : { color: 0x1a2a4a, h: Math.min(small * 1.1, 11), rough: 0.4, round: true };
  if (p === 'R') return { color: 0x16171a, h: Math.min(small * 0.4, 0.6), rough: 0.6 };
  if (p === 'L' || p === 'FB') return { color: 0x2d2f33, h: Math.min(small * 0.7, 3), rough: 0.8 };
  const led = ledOf(part);
  if (led) return { color: led.color, h: led.h, rough: 0.12, clear: true };
  if (p === 'D' || p === 'LED') return { color: p === 'LED' ? 0xe8e4d8 : 0x141414, h: Math.min(small * 0.6, 1.2), rough: 0.5 };
  if (p === 'Y' || p === 'X' || p === 'XTAL') return { color: 0xc4c7cc, h: Math.min(small * 0.5, 3.5), rough: 0.25, metal: 1 };
  if (/^(J|P|CN|CON|USB|K|RL|PWR|AUX|SW|S|BT)/.test(p)) {
    const h = smd ? Math.min(Math.max(small * 0.6, 1.5), 4) : Math.min(Math.max(small * 0.9, 4), 12);
    return /^(USB|SW|S)/.test(p) ? { color: 0xb9bcc2, h, rough: 0.3, metal: 1 } : { color: 0x232427, h, rough: 0.55 };
  }
  if (isPlcc(part)) return { color: 0x17181b, h: PLCC_HIGH, rough: 0.5 };
  return { color: 0x121316, h: Math.min(Math.max(small * 0.22, 0.8), 2.6), rough: 0.45 };
}

// A picked part on the board: a red dashed frame with round corners lying on the board around it,
// the inside a shade darker (mark.js: the same as the 2D panels and the schematic). `lock`: the
// frame of a locked part, blue, closer in, without the shade.
function partMark(x0, z0, x1, z1, y, lock = false) {
  const g = new THREE.Group();
  const m = lock ? LOCK_GROW : PICK_GROW;
  const [a0, b0, a1, b1] = [x0 - m, z0 - m, x1 + m, z1 + m];
  const r = Math.min(lock ? LOCK_ROUND : PICK_ROUND, (a1 - a0) / 2, (b1 - b0) / 2);
  // The way round, corners rounded.
  const pts = [];
  const arc = (cx, cz, from) => {
    for (let k = 0; k <= 6; k++) {
      const t = from + (k / 6) * (Math.PI / 2);
      pts.push([cx + r * Math.cos(t), cz + r * Math.sin(t)]);
    }
  };
  arc(a1 - r, b0 + r, -Math.PI / 2);
  arc(a1 - r, b1 - r, 0);
  arc(a0 + r, b1 - r, Math.PI / 2);
  arc(a0 + r, b0 + r, Math.PI);
  pts.push(pts[0]);
  // The dashes along it, each a flat ribbon.
  const half = Math.max(0.06, (lock ? LOCK_LINE : PICK_LINE) * 0.6) / 2;
  const [on, off] = lock ? LOCK_DASH : PICK_DASH;
  const pos = [];
  const quad = (p, q) => {
    const dx = q[0] - p[0];
    const dz = q[1] - p[1];
    const l = Math.hypot(dx, dz);
    if (l < 1e-6) return;
    const [nx, nz] = [(-dz / l) * half, (dx / l) * half];
    const v = [
      [p[0] + nx, p[1] + nz],
      [q[0] + nx, q[1] + nz],
      [q[0] - nx, q[1] - nz],
      [p[0] - nx, p[1] - nz],
    ];
    for (const k of [0, 1, 2, 0, 2, 3]) pos.push(v[k][0], y + 0.01, v[k][1]);
  };
  // Dash and gap in turn, what is left of the one under way carried from piece to piece.
  let dash = true;
  let left = on;
  for (let i = 0; i + 1 < pts.length; i++) {
    const [p, q] = [pts[i], pts[i + 1]];
    const l = Math.hypot(q[0] - p[0], q[1] - p[1]);
    let s = 0;
    while (l - s > 1e-6) {
      const step = Math.min(l - s, left);
      if (dash) {
        const f0 = s / l;
        const f1 = (s + step) / l;
        quad([p[0] + (q[0] - p[0]) * f0, p[1] + (q[1] - p[1]) * f0], [p[0] + (q[0] - p[0]) * f1, p[1] + (q[1] - p[1]) * f1]);
      }
      s += step;
      left -= step;
      if (left <= 1e-6) {
        dash = !dash;
        left = dash ? on : off;
      }
    }
  }
  const geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.Float32BufferAttribute(pos, 3));
  const line = new THREE.Mesh(geo, new THREE.MeshBasicMaterial({ color: lock ? LOCK_HEX : PICK_HEX, side: THREE.DoubleSide, toneMapped: false }));
  line.renderOrder = 6;
  g.visible = false;
  g.add(line);
  if (lock) return g;
  // The shade inside.
  const shape = new THREE.Shape();
  shape.moveTo(pts[0][0], -pts[0][1]);
  for (const p of pts.slice(1)) shape.lineTo(p[0], -p[1]);
  const shade = new THREE.Mesh(
    new THREE.ShapeGeometry(shape).rotateX(-Math.PI / 2),
    new THREE.MeshBasicMaterial({ color: 0x000000, transparent: true, opacity: 0.32, depthWrite: false, side: THREE.DoubleSide }),
  );
  shade.position.y = y;
  shade.renderOrder = 5;
  g.add(shade);
  return g;
}

export class BoardView {
  constructor(canvas) {
    this.canvas = canvas;
    this.renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true });
    // The V-cuts of a panel are carved out of the board with clipping planes.
    this.renderer.localClippingEnabled = true;
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
    this.renderer.toneMapping = THREE.ACESFilmicToneMapping;
    this.renderer.toneMappingExposure = 0.8;
    this.renderer.shadowMap.enabled = true;
    this.renderer.shadowMap.type = THREE.PCFSoftShadowMap;
    this.scene = new THREE.Scene();
    const pmrem = new THREE.PMREMGenerator(this.renderer);
    this.scene.environment = pmrem.fromScene(new RoomEnvironment(), 0.04).texture;
    this.camera = new THREE.PerspectiveCamera(32, 1, 0.5, 5000);
    this.controls = new OrbitControls(this.camera, canvas);
    this.controls.enableDamping = true;
    this.controls.dampingFactor = 0.12;
    this.controls.maxPolarAngle = Math.PI;
    // The person taking the view over stops a flight where it is.
    this.controls.addEventListener('start', () => this.stopFly?.());
    this.sun = new THREE.DirectionalLight(0xfff4e0, 1.8);
    this.sun.castShadow = true;
    this.sun.shadow.mapSize.set(2048, 2048);
    this.sun.shadow.bias = -0.0005;
    this.scene.add(this.sun, this.sun.target);
    this.scene.add(new THREE.HemisphereLight(0xdfe8ff, 0x20242c, 0.35));
    this.scene.environmentIntensity = 0.75;

    this.root = new THREE.Group();
    this.scene.add(this.root);
    this.mode = 'real';
    this.maskName = 'green';
    this.showParts = true;
    // How solid a part's plain body is drawn: less than 1 lets the tracks under it show.
    this.bodyOpacity = 1;
    this.bricks = false; // the parts drawn as toy bricks
    this.showAir = true;
    this.layerOn = [];
    this.parts = [];
    this.selected = -1;
    // Every part picked, the last one being `selected`. Shift-click adds and removes.
    this.selection = new Set();
    // What a search found: parts in their own colour, nets glowing as a picked one does.
    this.found = new Set();
    this.foundNets = new Set();
    this.onLock = () => {};
    // Reads a footprint's 3D model as VRML text; set by the app, absent in the browser demo.
    this.readModel = null;
    this.models = new Map();
    this.showModels = true;
    this.showLabels = true;
    this.showNets = true;
    this.showPours = true;
    // Net classes and component classes in their colours; `classOnly` names the one class to show.
    this.showClasses = true;
    this.classOnly = null;
    this.onSelect = () => {};
    // The part under the pointer (-1: none), for the box beside it.
    this.onHover = () => {};
    this.onMove = () => {};
    this.onSnap = () => {};
    this.onNet = () => {};
    this.onDrag = () => {};
    this.net = null;
    this.editable = true;
    this.ray = new THREE.Raycaster();
    this.drag = null;
    // A tool that takes the pointer first when it is on: drawing copper (trace.js).
    this.tool = null;
    // Ways to move the view sideways besides the right button: both buttons at once, the arrow
    // keys, a sideways swipe on a trackpad, and the wheel with Shift. (Shift-drag does it too.)
    canvas.addEventListener(
      'wheel',
      (e) => {
        const sideways = Math.abs(e.deltaX) > Math.abs(e.deltaY);
        if (!e.shiftKey && !sideways) return;
        e.preventDefault();
        e.stopImmediatePropagation();
        this.panBy(-(sideways ? e.deltaX : e.deltaY), 0);
      },
      { capture: true, passive: false },
    );
    window.addEventListener('keydown', (e) => {
      if (e.target?.matches?.('input:not([type=checkbox]):not([type=range]), select, textarea') || e.metaKey || e.ctrlKey) return;
      const step = e.shiftKey ? 12 : 48;
      const by = { ArrowLeft: [step, 0], ArrowRight: [-step, 0], ArrowUp: [0, step], ArrowDown: [0, -step] }[e.key];
      if (!by || !this.data) return;
      e.preventDefault();
      this.panBy(by[0], by[1]);
    });
    canvas.addEventListener('contextmenu', (e) => e.preventDefault());
    canvas.addEventListener('pointerdown', (e) => this.pointerDown(e));
    canvas.addEventListener('pointermove', (e) => this.pointerMove(e));
    canvas.addEventListener('pointerleave', (e) => this.onHover(-1, e));
    canvas.addEventListener('dblclick', (e) => this.doubleClick(e));
    window.addEventListener('pointerup', (e) => this.pointerUp(e));
    new ResizeObserver(() => this.resize()).observe(canvas.parentElement);
    this.resize();
    const tick = () => {
      this.controls.update();
      if (this.conflicts) this.conflicts.material.opacity = 0.55 + 0.4 * Math.sin(performance.now() / 140);
      this.twinkle();
      this.depthRange();
      this.renderer.render(this.scene, this.camera);
      requestAnimationFrame(tick);
    };
    tick();
  }

  resize() {
    const r = this.canvas.parentElement.getBoundingClientRect();
    this.renderer.setSize(r.width, r.height, false);
    const first = this.camera.aspect === 1;
    this.camera.aspect = r.width / Math.max(r.height, 1);
    this.camera.updateProjectionMatrix();
    if (first && this.data) this.frame();
  }

  // The nearest and the farthest the camera draws, close about what there is to see. Copper, mask,
  // ink and the colours of the classes lie thousandths of a millimetre apart: with the range far
  // wider than the board, the depths of two of them come out the same and they flicker.
  depthRange() {
    if (!this.data) return;
    if (!this.extent) {
      const [x0, y0, x1, y1] = this.data.bbox;
      const n = this.data.layers.length;
      this.extent = new THREE.Box3().setFromObject(this.partGroup);
      for (const y of [this.layerY(0), this.layerY(n - 1), 0, T]) {
        this.extent.expandByPoint(new THREE.Vector3(x0, y, y0));
        this.extent.expandByPoint(new THREE.Vector3(x1, y, y1));
      }
      this.extent.expandByScalar(2);
    }
    const eye = this.camera.position;
    const { min, max } = this.extent;
    const far = Math.hypot(...['x', 'y', 'z'].map((k) => Math.max(Math.abs(eye[k] - min[k]), Math.abs(eye[k] - max[k]))));
    const near = Math.max(0.8 * this.extent.distanceToPoint(eye), 0.02 * eye.distanceTo(this.controls.target), 0.05);
    // Only when it has changed by something: the rest of the picture does not depend on it.
    if (Math.abs(near - this.camera.near) < 0.02 * near && Math.abs(1.3 * far - this.camera.far) < 0.1 * far) return;
    this.camera.near = near;
    this.camera.far = 1.3 * far;
    this.camera.updateProjectionMatrix();
  }

  // Height of a copper layer: the real stack-up, or pulled apart in the layers view.
  layerY(l) {
    const n = this.data.layers.length;
    const f = n > 1 ? l / (n - 1) : 0;
    // The copper alone stands closer together than the layers pulled apart for study.
    const spread = this.mode === 'copper' ? Math.min(this.spread, 1.6) : this.spread;
    if (this.mode !== 'real') return T + (n - 1) * spread * (0.5 - f) - T / 2;
    return T * (1 - f);
  }

  // How thick copper is drawn: one figure for tracks, pads and the rings of vias alike.
  copperThick() {
    return this.mode === 'real' ? 0.045 : 0.06;
  }

  // Where a pad or a via's ring stands on a layer: the slab its tracks lie in, and a hair more on
  // both sides, so that a track running into it ends at its edge instead of lying on top.
  padSlab(l) {
    const n = this.data.layers.length;
    const thick = this.copperThick();
    const over = 0.003;
    const y = this.layerY(l);
    if (l === 0) return { top: y + 0.002 + thick + over, height: thick + 2 * over };
    if (l === n - 1) return { top: y - 0.002 + over, height: thick + 2 * over };
    return { top: y + thick / 2 + over, height: thick + 2 * over };
  }

  setScene(data, keepCamera = false) {
    this.data = data;
    came(data);
    T = data.thickness || 1.6;
    const n = data.layers.length;
    if (this.layerOn.length !== n) this.layerOn = new Array(n).fill(true);
    const [x0, y0, x1, y1] = data.bbox;
    this.center = new THREE.Vector3((x0 + x1) / 2, T / 2, (y0 + y1) / 2);
    this.size = Math.max(x1 - x0, y1 - y0, 10);
    this.spread = Math.max(this.size * 0.06, 3);
    this.build();
    if (!keepCamera) this.frame();
  }

  // The poured copper: a thin sheet on every layer that has some, seen through where the layers
  // are pulled apart, with a bright ring where a via or a pin of its net is joined to it (one that
  // only passes through stands in a hole). A zone not filled is its outline, dashed.
  setPours() {
    const old = this.pours;
    if (old) {
      old.traverse((o) => {
        o.geometry?.dispose();
        o.material?.dispose();
      });
      this.root.remove(old);
    }
    this.pours = null;
    if (!this.showPours || !(this.data.pours || []).length) return;
    const group = new THREE.Group();
    const data = this.data;
    const n = data.layers.length;
    const real = this.mode === 'real';
    const M = new THREE.Matrix4();
    for (let l = 0; l < n; l++) {
      if (!this.layerOn[l] || this.trackMat[l].userData.hidden) continue;
      const zones = data.pours.filter((z) => z.layers.includes(l));
      const y = this.layerY(l) + (l === 0 ? 1 : l === n - 1 ? -1 : 0) * 0.005;
      const pieces = zones.flatMap((z) => filled(data, z, l));
      if (pieces.length) {
        const mat = this.trackMat[l].clone();
        Object.assign(mat, { side: THREE.DoubleSide, transparent: !real, opacity: real ? 1 : 0.3, depthWrite: real });
        const mesh = new THREE.Mesh(this.sheet(pieces), mat);
        mesh.position.y = y;
        mesh.receiveShadow = real;
        group.add(mesh);
      }
      // Outside the rim its class gives the via.
      const wide = (z, r) => r + (this.showClasses && this.classed(z.net) ? rimOf(2 * r) : 0);
      const rings = real ? [] : zones.flatMap((z) => joined(data, z, l).map(([x, y, r]) => [x, y, wide(z, r)]));
      if (rings.length) {
        const mesh = new THREE.InstancedMesh(new THREE.RingGeometry(1, 1.6, 24).rotateX(-Math.PI / 2), new THREE.MeshBasicMaterial({ color: layerColor(l, n), side: THREE.DoubleSide, toneMapped: false }), rings.length);
        rings.forEach(([x, z, r], i) => mesh.setMatrixAt(i, M.makeScale(r, 1, r).setPosition(x, y + 0.01, z)));
        mesh.frustumCulled = false;
        group.add(mesh);
      }
      const pts = [];
      for (const z of zones) {
        if (filled(data, z, l).length) continue;
        for (const poly of z.polys) {
          poly.forEach((a, i) => {
            const b = poly[(i + 1) % poly.length];
            pts.push(a[0], y + 0.05 * (l === n - 1 ? -1 : 1), a[1], b[0], y + 0.05 * (l === n - 1 ? -1 : 1), b[1]);
          });
        }
      }
      if (pts.length) {
        const geo = new THREE.BufferGeometry();
        geo.setAttribute('position', new THREE.Float32BufferAttribute(pts, 3));
        const lines = new THREE.LineSegments(geo, new THREE.LineDashedMaterial({ color: layerColor(l, n), dashSize: 1, gapSize: 0.6, toneMapped: false }));
        lines.computeLineDistances();
        group.add(lines);
      }
    }
    this.pours = group;
    this.root.add(group);
  }

  // Pieces of a pour as one flat sheet. A piece's holes are cut in from its rim, so its outline
  // alone tells all of it. Kept until another board comes: cutting it up takes a moment.
  sheet(pieces) {
    const pos = [];
    const index = [];
    for (const p of pieces) {
      let cut = cuts.get(p);
      if (!cut) {
        const pts = [];
        for (let i = 0; i + 1 < p.length; i += 2) pts.push(new THREE.Vector2(p[i], p[i + 1]));
        // Turned so that the sheet faces up.
        cut = THREE.ShapeUtils.triangulateShape(pts, []).flatMap(([a, b, c]) => (pts[b].clone().sub(pts[a]).cross(pts[c].clone().sub(pts[a])) > 0 ? [a, c, b] : [a, b, c]));
        cuts.set(p, cut);
      }
      const from = pos.length / 3;
      for (let i = 0; i + 1 < p.length; i += 2) pos.push(p[i], 0, p[i + 1]);
      for (const i of cut) index.push(from + i);
    }
    const geo = new THREE.BufferGeometry();
    geo.setAttribute('position', new THREE.Float32BufferAttribute(pos, 3));
    geo.setAttribute('normal', new THREE.Float32BufferAttribute(pos.map((_, i) => (i % 3 === 1 ? 1 : 0)), 3));
    geo.setIndex(index);
    return geo;
  }

  // Look at another area, for example the one the placer is working in.
  frameBox(bbox) {
    const [x0, y0, x1, y1] = bbox;
    this.center = new THREE.Vector3((x0 + x1) / 2, T / 2, (y0 + y1) / 2);
    this.size = Math.max(x1 - x0, y1 - y0, 10);
    this.frame();
  }

  frame(fromBelow = false) {
    // Far enough to see the whole board, in a wide or a tall window.
    const half = Math.tan(rad(this.camera.fov / 2));
    const d = ((this.size * 0.62) / half / Math.min(1, this.camera.aspect)) * 1.05;
    this.stopFly?.();
    this.controls.target.copy(this.center);
    this.camera.position.set(this.center.x, (fromBelow ? -1 : 1) * d * 0.82, this.center.z + d * 0.58);
    this.light();
  }

  // The sun over what is looked at, its shadows as large as that.
  light() {
    this.sun.position.set(this.center.x - this.size * 0.5, this.size * 1.4, this.center.z - this.size * 0.4);
    this.sun.target.position.copy(this.center);
    const s = this.size * 0.8;
    Object.assign(this.sun.shadow.camera, { left: -s, right: s, top: s, bottom: -s, near: 1, far: this.size * 4 });
    this.sun.shadow.camera.updateProjectionMatrix();
  }

  flip() {
    this.frame(this.camera.position.y > this.center.y);
  }

  build() {
    this.extent = null;
    this.root.clear();
    const data = this.data;
    const look = MASKS[this.maskName];
    const real = this.mode === 'real';
    // The copper alone: no board, no parts, every layer in metal.
    const bare = this.mode === 'copper';
    const n = data.layers.length;

    // Substrate with its solder mask.
    // The outline as the bit mills it, inner corners round; as drawn if that does not close.
    let ls = data.mill && data.mill.length ? loops(data.mill) : [];
    if (!ls.length) ls = loops(data.edges);
    const [x0, y0, x1, y1] = data.bbox;
    if (!ls.length) ls = [[[x0, y0], [x1, y0], [x1, y1], [x0, y1]]];
    ls.sort((a, b) => area(b) - area(a));
    if (real) ls[0] = eased(ls[0]);
    const shape = new THREE.Shape(ls[0].map(([x, y]) => new THREE.Vector2(x, y)));
    for (const h of ls.slice(1)) shape.holes.push(new THREE.Path(h.map(([x, y]) => new THREE.Vector2(x, y))));
    // Round holes of pads and vias are drawn as dark plugs instead of cutting the substrate.
    const geo = new THREE.ExtrudeGeometry(shape, { depth: T, bevelEnabled: false, curveSegments: 6 });
    geo.rotateX(Math.PI / 2);
    geo.translate(0, T, 0);
    const maskMat = new THREE.MeshPhysicalMaterial({
      color: look.mask,
      roughness: 0.38,
      metalness: 0.0,
      clearcoat: 0.7,
      clearcoatRoughness: 0.22,
      transparent: !real,
      opacity: real ? 1 : 0.1,
      depthWrite: real,
      side: THREE.DoubleSide,
    });
    const edgeMat = new THREE.MeshStandardMaterial({ color: 0xb9a35a, roughness: 0.8, transparent: !real, opacity: real ? 1 : 0.1, depthWrite: real });
    if (!data.outline) {
      // No outline yet: only a faint table to stand on.
      maskMat.transparent = true;
      maskMat.opacity = 0.18;
      maskMat.depthWrite = false;
      edgeMat.transparent = true;
      edgeMat.opacity = 0.18;
    }
    this.board = (data.vcuts || []).length ? scored(geo, maskMat, edgeMat, data.vcuts, ls) : new THREE.Mesh(geo, [maskMat, edgeMat]);
    this.board.traverse((m) => (m.receiveShadow = real));
    // The glass fibre: faint through the mask, cut open at the edges.
    if (real && data.outline) {
      this.board.traverse((m) => {
        if (!m.isMesh) return;
        if (!Array.isArray(m.material)) return glassFibre(THREE, m.material, { edge: true, thick: T });
        glassFibre(THREE, m.material[0], { strength: look.weave, thick: T });
        glassFibre(THREE, m.material[1], { edge: true, thick: T });
      });
    }
    this.board.visible = (data.outline || real) && !bare;
    this.root.add(this.board);

    // Copper: one instanced mesh of bars and one of round joints per layer.
    this.trackMat = [];
    this.trackMesh = [];
    this.capMesh = [];
    (this.nameMesh || []).forEach((m) => m && m.geometry.dispose());
    this.nameMesh = [];
    // Names on the tracks: white on bare copper and on the layers pulled apart; on the board as
    // it is made a colour of their own, so that they are not taken for print.
    this.nameColor = real ? look.net : 0xffffff;
    for (let l = 0; l < n; l++) {
      const outer = l === 0 || l === n - 1;
      // Bare copper: polished on the outside, a shade deeper layer by layer inwards.
      const depth = n > 1 ? Math.min(l, n - 1 - l) / Math.max(1, (n - 1) / 2) : 0;
      const mat = real
        ? new THREE.MeshPhysicalMaterial({ color: look.trace, roughness: 0.34, clearcoat: 0.7, clearcoatRoughness: 0.22 })
        : bare
          ? new THREE.MeshPhysicalMaterial({ color: new THREE.Color(0xd9824a).lerp(new THREE.Color(0x8f4a2c), depth * 0.7), metalness: 1, roughness: 0.24, clearcoat: 0.35, clearcoatRoughness: 0.3 })
          : new THREE.MeshBasicMaterial({ color: layerColor(l, n) });
      this.trackMat.push(mat);
      this.trackMesh.push(null);
      this.capMesh.push(null);
      mat.userData.hidden = real && !outer;
    }
    // On the board as it is made, a via covered by solder mask looks like a track under the
    // mask and shows no hole; an open one shows its bare ring.
    this.viasCovered = real && !(data.vias_open && data.vias_open[0]);
    this.viaMat = real
      ? this.viasCovered
        ? new THREE.MeshPhysicalMaterial({ color: look.trace, roughness: 0.34, clearcoat: 0.7, clearcoatRoughness: 0.22 })
        : new THREE.MeshStandardMaterial({ color: 0xd8b452, metalness: 1, roughness: 0.32 })
      : bare
        ? new THREE.MeshPhysicalMaterial({ color: 0xc9783f, metalness: 1, roughness: 0.28, clearcoat: 0.3 })
        : new THREE.MeshBasicMaterial({ color: 0xe5e7eb });
    this.holeMat = new THREE.MeshBasicMaterial({ color: 0x06070a });
    this.copper = new THREE.Group();
    this.viaMesh = null;
    // The classes in their colours: a rim around the copper of a net, a tile under a part.
    this.cls = classColours(data);
    this.rimMat = new THREE.MeshBasicMaterial({ toneMapped: false });
    this.rimMesh = [];
    this.rimCap = [];
    this.gapMesh = [];
    this.gapCap = [];
    this.viaRim = null;
    this.classMarks = [];
    const tint = new Map();
    const tintOf = (colour) => {
      if (!tint.has(colour)) tint.set(colour, new THREE.MeshBasicMaterial({ color: colour, toneMapped: false, side: THREE.DoubleSide }));
      return tint.get(colour);
    };
    this.root.add(this.copper);
    this.setCopper(data.tracks, data.vias);

    // Parts: pads, a body and the silkscreen frame, moving together.
    const gold = new THREE.MeshStandardMaterial({ color: 0xdcb859, metalness: 1, roughness: 0.3, side: THREE.DoubleSide });
    const silk = new THREE.LineBasicMaterial({ color: real ? look.silk : 0x5b6b8c, transparent: true, opacity: real ? 0.9 : bare ? 0 : 0.5 });
    const padGeo = new Map();
    this.parts = [];
    this.selection = new Set([...this.selection].filter((k) => k < data.parts.length));
    this.partGroup = new THREE.Group();
    this.root.add(this.partGroup);
    // The ink on the board itself: drawings, texts, and what the board says about itself.
    if (real) {
      const ink = new THREE.Group();
      const faces = data.layers.length;
      for (const back of [false, true]) {
        const face = back ? this.layerY(faces - 1) : this.layerY(0);
        this.inkPart(ink, { silk: data.silk, texts: data.texts, ink: data.ink, back, rot: 0 }, face + (back ? -0.052 : 0.052), look.silk);
      }
      this.root.add(ink);
    }
    data.parts.forEach((part, index) => {
      const g = new THREE.Group();
      g.userData.index = index;
      g.position.set(part.x, 0, part.y);
      g.rotation.y = rad(part.rot);
      for (const p of part.pads) {
        const [px, py, hx, hy, r, prot, mask, kind, , drill] = p;
        if (kind === 2) {
          // A hole without copper: nothing of it is left when only the copper shows.
          if (!bare) {
            const hole = new THREE.Mesh(new THREE.CylinderGeometry(hx, hx, T + 0.02, 20), this.holeMat);
            hole.position.set(px, T / 2, py);
            g.add(hole);
          }
          continue;
        }
        const k = `${hx},${hy},${r}`;
        if (!padGeo.has(k)) {
          // A slab one unit deep hanging down from its top face; each pad gives it its thickness.
          const pg = new THREE.ExtrudeGeometry(roundedRect(hx, hy, r), { depth: 1, bevelEnabled: false, curveSegments: 6 });
          pg.rotateX(Math.PI / 2);
          padGeo.set(k, pg);
        }
        for (let l = 0; l < n; l++) {
          if (!(mask & (1 << l))) continue;
          if (real && l !== 0 && l !== n - 1) continue;
          const m = new THREE.Mesh(padGeo.get(k), gold);
          const slab = this.padSlab(l);
          m.position.set(px, slab.top, py);
          m.scale.y = slab.height;
          m.rotation.y = rad(prot);
          g.add(m);
          if (this.cls.net[p[8]] != null) {
            // A pad of a net with a class: the same shape a little larger under it, in the colour.
            const rim = rimOf(2 * Math.min(hx, hy));
            const kr = `${k},rim`;
            if (!padGeo.has(kr)) {
              const pg = new THREE.ExtrudeGeometry(roundedRect(hx + rim, hy + rim, r + rim), { depth: 1, bevelEnabled: false, curveSegments: 6 });
              pg.rotateX(Math.PI / 2);
              padGeo.set(kr, pg);
            }
            const ring = new THREE.Mesh(padGeo.get(kr), tintOf(this.cls.net[p[8]]));
            // A hair apart by class, and from the rims of the tracks: rims of close pads meet.
            const lift = (this.classLift(p[8]) + 0.0005) * (l === n - 1 ? -1 : 1);
            ring.position.set(px, slab.top - slab.height * 0.25 + lift, py);
            ring.scale.y = slab.height * 0.5;
            ring.rotation.y = rad(prot);
            g.add(ring);
            this.classMarks.push({ mark: ring, name: this.cls.name[p[8]] });
          }
        }
        if (drill > 0) {
          const top = this.padSlab(0).top;
          const low = this.padSlab(n - 1);
          const bot = low.top - low.height;
          // With only the copper showing, a plated hole is its barrel: copper from top to bottom,
          // closed by its pads. Otherwise it is a dark hole through them.
          const hole = new THREE.Mesh(new THREE.CylinderGeometry(drill / 2, drill / 2, top - bot + (bare ? -0.004 : 0.02), 16), bare ? this.viaMat : this.holeMat);
          hole.position.set(px, (top + bot) / 2, py);
          g.add(hole);
        }
      }
      const [bx0, by0, bx1, by1] = part.body;
      const w = bx1 - bx0;
      const d = by1 - by0;
      const side = part.back ? -1 : 1;
      const yFace = part.back ? this.layerY(n - 1) : this.layerY(0);
      const frame = new THREE.LineLoop(
        new THREE.BufferGeometry().setFromPoints([
          new THREE.Vector3(bx0, yFace + side * 0.05, by0),
          new THREE.Vector3(bx1, yFace + side * 0.05, by0),
          new THREE.Vector3(bx1, yFace + side * 0.05, by1),
          new THREE.Vector3(bx0, yFace + side * 0.05, by1),
        ]),
        silk,
      );
      // The outline of the part stands in for a drawing only where the real silkscreen is not
      // shown: on the board as it is made, the ink below is what there is.
      frame.visible = !real;
      g.add(frame);
      if (real) this.inkPart(g, part, yFace + side * 0.052, look.silk);
      // A part with a component class stands on a tile of the class's colour; one with a foot
      // in two classes on a tile of two stripes.
      const kinds = part.classes || [];
      kinds.forEach((name, k) => {
        const colour = this.cls.part[index][k];
        const grow = 0.3;
        const tw = (w + 2 * grow) / kinds.length;
        const [tx0, tx1] = [bx0 - grow + k * tw, bx0 - grow + (k + 1) * tw];
        const ty = yFace + side * 0.009;
        const tile = new THREE.Group();
        const face = new THREE.Mesh(
          new THREE.PlaneGeometry(tw, d + 2 * grow),
          new THREE.MeshBasicMaterial({ color: colour, transparent: true, opacity: real ? 0.5 : 0.3, depthWrite: false, toneMapped: false, side: THREE.DoubleSide, polygonOffset: true, polygonOffsetFactor: -1, polygonOffsetUnits: -1 }),
        );
        // Tiles that overlap are always painted in the same order.
        face.renderOrder = -1 - index / data.parts.length;
        face.rotation.x = -Math.PI / 2;
        face.position.set((tx0 + tx1) / 2, ty, (by0 + by1) / 2);
        const rimLine = new THREE.LineLoop(
          new THREE.BufferGeometry().setFromPoints([[tx0, by0 - grow], [tx1, by0 - grow], [tx1, by1 + grow], [tx0, by1 + grow]].map(([x, z]) => new THREE.Vector3(x, ty + side * 0.002, z))),
          new THREE.LineBasicMaterial({ color: colour, toneMapped: false }),
        );
        tile.add(face, rimLine);
        g.add(tile);
        this.classMarks.push({ mark: tile, name });
      });
      // A solid frame around the part, for what a search found.
      const border = (color, grow, lift) => {
        const b = new THREE.Group();
        const mat = new THREE.MeshBasicMaterial({ color });
        const t = Math.max(0.16, Math.min(w, d) * 0.05);
        const [fx0, fy0, fx1, fy1] = [bx0 - grow, by0 - grow, bx1 + grow, by1 + grow];
        for (const [cx, cz, sx, sz] of [
          [(fx0 + fx1) / 2, fy0, fx1 - fx0 + t, t],
          [(fx0 + fx1) / 2, fy1, fx1 - fx0 + t, t],
          [fx0, (fy0 + fy1) / 2, t, fy1 - fy0 + t],
          [fx1, (fy0 + fy1) / 2, t, fy1 - fy0 + t],
        ]) {
          const m = new THREE.Mesh(new THREE.BoxGeometry(sx, 0.06, sz), mat);
          m.position.set(cx, yFace + side * lift, cz);
          b.add(m);
        }
        b.visible = false;
        g.add(b);
        return b;
      };
      const lockFrame = partMark(bx0, by0, bx1, by1, yFace + side * 0.09, true);
      const pickFrame = partMark(bx0, by0, bx1, by1, yFace + side * 0.1);
      g.add(lockFrame, pickFrame);
      const foundFrame = border(0xff4fd8, 0.5, 0.12);
      // A footprint as large as the board (an edge connector drawn with the outline) is the
      // board itself: it gets no box, and is no glass either.
      const bb = data.bbox || [0, 0, 0, 0];
      part.huge = w * d > 0.5 * (bb[2] - bb[0]) * (bb[3] - bb[1]);
      let lookB = part.huge ? null : bodyLook(part, w, d);
      if (lookB && this.bricks) lookB = brickLook(part, w, d);
      let body = null;
      if (lookB && w > 0.3 && d > 0.3) {
        const inset = Math.min(0.25, w * 0.15, d * 0.15);
        const bw = w - 2 * inset;
        const bd = d - 2 * inset;
        // A part with other parts inside its outline (a shield can, a module, a socket) is glass:
        // what stands under it is the thing to see.
        const glass = real && part.holds >= HOLDS;
        const bm = new THREE.MeshStandardMaterial({
          color: lookB.color,
          roughness: glass ? 0.15 : lookB.rough,
          metalness: lookB.metal || 0,
          transparent: true,
          opacity: glass ? GLASS : !real ? 0.05 : lookB.clear ? 0.8 : this.bricks ? 1 : this.bodyOpacity,
          depthWrite: real && !glass,
        });
        const led = ledOf(part);
        if (this.bricks) body = brick(part, lookB, bw, bd, bm, real);
        else if (led) body = ledBody(part, led, bm, real);
        else if (isPlcc(part)) body = plcc(part, bm, real);
        else body = new THREE.Mesh(bodyGeometry(bw, lookB.h, bd, { round: lookB.round, under: side < 0 }), bm);
        // A coloured lens has a little light of its own.
        body.userData.glow = lookB.clear ? lookB.color : 0;
        body.position.set((bx0 + bx1) / 2, yFace + side * (lookB.h / 2 + 0.06), (by0 + by1) / 2);
        body.castShadow = real && !glass;
        body.receiveShadow = real;
        body.userData.index = index;
        body.visible = this.showParts;
        g.add(body);
      }
      // Something to click on even when the body is hidden or missing.
      const hit = new THREE.Mesh(new THREE.BoxGeometry(Math.max(w, 0.6), 0.3, Math.max(d, 0.6)), new THREE.MeshBasicMaterial({ visible: false }));
      hit.position.set((bx0 + bx1) / 2, yFace + side * 0.2, (by0 + by1) / 2);
      hit.userData.index = index;
      g.add(hit);
      this.partGroup.add(g);
      // Reference, part number and the pin 1 mark on top of the part.
      const label = part.huge || this.bricks || ledOf(part) ? null : this.makeLabel(part, bx0, by0, bx1, by1);
      if (label) {
        // The name of a glass part is written faintly, so that the names under it can be read.
        if (part.holds >= HOLDS && !part.huge) label.material.opacity = 0.45;
        // A holder at the part's middle carries the text and the pin 1 dot; the dot does not turn with the text.
        const holder = new THREE.Group();
        holder.position.set((bx0 + bx1) / 2, yFace + (lookB ? lookB.h + 0.09 : 0.12), (by0 + by1) / 2);
        holder.add(label);
        if (label.userData.dot) holder.add(label.userData.dot);
        holder.visible = this.showLabels && this.showParts && !bare;
        g.add(holder);
        label.userData.holder = holder;
      }
      const item = { group: g, body, hit, frame, part, model: null, lockFrame, pickFrame, foundFrame, label };
      this.orientLabel(item);
      this.parts.push(item);
      if (real && part.model && this.readModel && this.showModels && !this.bricks) this.addModel(item, yFace, part.back);
    });
    this.markParts();
    this.markClasses();
    this.groupMarks = null;
    this.markGroups();

    // Missing connections and overlapping copper.
    this.air = new THREE.LineSegments(new THREE.BufferGeometry(), new THREE.LineBasicMaterial({ vertexColors: true, transparent: true, opacity: 0.85, toneMapped: false }));
    this.root.add(this.air);
    this.setAirwires(data.airwires || []);
    // The corridors kept with the board: the strip's edges and its middle, over the top layer.
    this.corridors = new THREE.LineSegments(new THREE.BufferGeometry(), new THREE.LineBasicMaterial({ color: 0xffb000, transparent: true, opacity: 0.9, depthTest: false, toneMapped: false }));
    this.root.add(this.corridors);
    this.setCorridors(data.corridors || []);
    this.conflicts = new THREE.Points(
      new THREE.BufferGeometry(),
      new THREE.PointsMaterial({ color: 0xff2a2a, size: this.size * 0.012, transparent: true, depthTest: false, blending: THREE.AdditiveBlending }),
    );
    this.root.add(this.conflicts);
  }

  // Text and the pin 1 mark for the top of a part, as a picture laid on it. Front side only.
  makeLabel(part, bx0, by0, bx1, by1) {
    const [w, d] = [bx1 - bx0, by1 - by0];
    if (part.back || !part.ref || Math.min(w, d) < 0.45 || /^(H|MH|FID|G|LOGO|REF)/.test(part.ref)) return null;
    const upright = d > w * 1.15;
    const [long, short] = upright ? [d, w] : [w, d];
    const ppm = Math.min(72, Math.max(20, 560 / long)); // pixels per millimetre
    const [cw, ch] = [Math.ceil(long * ppm), Math.ceil(short * ppm)];
    const canvas = document.createElement('canvas');
    canvas.width = cw;
    canvas.height = ch;
    const g = canvas.getContext('2d');
    const fit = (text, share) => Math.min(ch * share, (cw * 0.88) / (text.length * 0.62));
    // The reference is not written again when the part's silkscreen already shows it: the less
    // there is to read, the sooner a fault stands out.
    const onSilk = (part.texts || []).some((t) => !t[7] && t[8] === part.ref);
    // A chip of many legs carries its type under a smaller reference, as a real one is marked;
    // a long type loses its tail.
    const chip = /^(U|IC)\d/.test(part.ref) && part.pads.length >= 8;
    const lines = []; // [text, share of the height]
    // The maker's marking, when the datasheet has been read for it: written as it is printed,
    // a line for each, what changes from part to part (a date, a lot) without its braces.
    const marking = (part.marking || '').split('|').map((l) => l.trim().replace(/[{}]/g, '')).filter(Boolean);
    if (marking.length) {
      if (!onSilk) lines.push([part.ref, Math.min(0.26, (ppm * 1.8) / ch)]);
      const left = 0.8 - (lines.length ? 0.3 : 0);
      for (const m of marking) lines.push([m, Math.min(left / marking.length, (ppm * 1.1) / ch)]);
    } else if (chip) {
      if (!onSilk) lines.push([part.ref, Math.min(0.26, (ppm * 1.8) / ch)]);
      let type = part.value || part.mpn || '';
      // Never larger than a maker's marking, about a millimetre, however big the package.
      const size = Math.min(ch * 0.16, ppm * 1.1, fit('0'.repeat(Math.min(type.length, 12)), 1));
      const room = Math.floor((cw * 0.88) / (size * 0.62));
      if (type.length > room) type = `${type.slice(0, Math.max(1, room - 1))}…`;
      if (type && size / ppm >= 0.3) lines.push([type, size / ch]);
    } else if (!onSilk) {
      // The part number goes under the reference when it can be read at 0.3 mm or more.
      const mpn = part.mpn || '';
      if (mpn && fit(mpn, 0.24) / ppm >= 0.3) lines.push([part.ref, 0.36], [mpn, 0.24]);
      else lines.push([part.ref, 0.5]);
    }
    const sizes = lines.map(([t, share]) => fit(t, share));
    if (lines.length && sizes[0] / ppm < 0.22) lines.length = 0;
    const write = (text, size, y) => {
      g.font = `600 ${size}px -apple-system, "Segoe UI", system-ui, sans-serif`;
      g.textAlign = 'center';
      g.textBaseline = 'middle';
      g.lineJoin = 'round';
      g.lineWidth = size * 0.2;
      g.strokeStyle = 'rgba(8, 10, 14, 0.8)';
      g.strokeText(text, cw / 2, y);
      g.fillStyle = '#f5f2e8';
      g.fillText(text, cw / 2, y);
    };
    // The lines stacked about the middle, a little room between them.
    const total = sizes.reduce((a, b) => a + b * 1.25, 0);
    let y = (ch - total) / 2;
    lines.forEach(([t], i) => {
      write(t, sizes[i], y + (sizes[i] * 1.25) / 2);
      y += sizes[i] * 1.25;
    });
    const dotted = part.pin1 && (part.pads.length >= 3 || /^(D|LED|U|Q)/.test(part.ref));
    if (!lines.length && !dotted) return null;
    const tex = new THREE.CanvasTexture(canvas);
    tex.colorSpace = THREE.SRGBColorSpace;
    tex.anisotropy = 4;
    const geo = new THREE.PlaneGeometry(long, short);
    geo.rotateX(-Math.PI / 2);
    const mesh = new THREE.Mesh(geo, new THREE.MeshBasicMaterial({ map: tex, transparent: true, depthWrite: false, toneMapped: false }));
    mesh.userData.upright = upright;
    mesh.renderOrder = 2;
    // Pin 1: a dot where it is, as on a real package. Its own mesh, so it stays put when the
    // text is turned to stay readable.
    if (dotted) {
      const r = Math.max(0.14, Math.min(short * 0.07, 0.5));
      const cg = new THREE.CircleGeometry(r, 18);
      cg.rotateX(-Math.PI / 2);
      const dot = new THREE.Mesh(cg, new THREE.MeshBasicMaterial({ color: 0xf5f2e8, toneMapped: false, depthWrite: false }));
      // A PLCC's body ends short of its pads.
      const m = r * 2.2 + (isPlcc(part) ? 1.2 : 0);
      dot.position.set(
        Math.min(bx1 - m, Math.max(bx0 + m, part.pin1[0])) - (bx0 + bx1) / 2,
        0.005,
        Math.min(by1 - m, Math.max(by0 + m, part.pin1[1])) - (by0 + by1) / 2,
      );
      dot.renderOrder = 3;
      mesh.userData.dot = dot;
    }
    return mesh;
  }

  // Turn a part's text so that it reads from the front or from the right, never upside down.
  orientLabel(it) {
    const label = it.label;
    if (!label) return;
    const upright = label.userData.upright;
    const a = (((it.part.rot + (upright ? 90 : 0)) % 360) + 360) % 360;
    const flip = a > 90.5 && a < 270.5;
    label.rotation.y = (upright ? Math.PI / 2 : 0) + (flip ? Math.PI : 0);
  }

  // A library model, parsed once and shared by every part that uses it.
  loadModel(path) {
    if (!this.models.has(path)) {
      this.models.set(
        path,
        this.readModel(path)
          .then((text) => new VRMLLoader().parse(text, ''))
          .catch(() => null),
      );
    }
    return this.models.get(path);
  }

  async addModel(item, yFace, back) {
    const m = item.part.model;
    const proto = await this.loadModel(m.path);
    // The scene may have been rebuilt while the file was read.
    if (!proto || !this.parts.includes(item)) return;
    // KiCad's model space: x right, y to the far edge of the board, z up, in units of 0.1 inch.
    const inner = proto.clone(true);
    const fit = new THREE.Group();
    fit.add(inner);
    fit.scale.set(m.scale[0] * 2.54, m.scale[1] * 2.54, m.scale[2] * 2.54);
    fit.rotation.set(-rad(m.rotate[0]), -rad(m.rotate[1]), -rad(m.rotate[2]), 'ZYX');
    fit.position.set(m.offset[0], m.offset[1], m.offset[2]);
    const up = new THREE.Group(); // z up becomes y up
    up.rotation.x = -Math.PI / 2;
    up.add(fit);
    const seat = new THREE.Group();
    seat.position.y = yFace;
    if (back) seat.rotation.z = Math.PI;
    seat.add(up);
    seat.traverse((o) => {
      if (o.isMesh) {
        o.castShadow = true;
        o.receiveShadow = true;
      }
    });
    if (item.part.holds >= HOLDS && !item.part.huge) {
      // A library model of a part that holds others turns to glass like its box would.
      seat.traverse((o) => {
        if (!o.isMesh) return;
        o.material = (Array.isArray(o.material) ? o.material : [o.material]).map((m) => {
          const c = m.clone();
          c.transparent = true;
          c.opacity = GLASS;
          c.depthWrite = false;
          return c;
        });
        if (o.material.length === 1) o.material = o.material[0];
        o.castShadow = false;
      });
    }
    seat.visible = this.showParts;
    item.group.add(seat);
    item.model = seat;
    this.extent = null;
    if (item.label) {
      // The label lies on top of the model, whatever its height.
      item.group.updateWorldMatrix(true, true);
      const top = new THREE.Box3().setFromObject(seat).max.y;
      if (Number.isFinite(top)) item.label.userData.holder.position.y = top + 0.04;
    }
    if (item.body) item.body.visible = false;
  }

  instanced(geo, mat, count) {
    const cap = Math.max(64, Math.ceil(count * 1.3));
    const m = new THREE.InstancedMesh(geo, mat, cap);
    m.castShadow = false;
    m.receiveShadow = this.mode === 'real';
    m.frustumCulled = false;
    this.copper.add(m);
    return m;
  }

  setCopper(tracks, vias) {
    if (!this.data) return;
    this.data.tracks = tracks;
    this.data.vias = vias;
    const n = this.data.layers.length;
    const real = this.mode === 'real';
    const M = new THREE.Matrix4();
    const Q = new THREE.Quaternion();
    const up = new THREE.Vector3(0, 1, 0);
    const thick = this.copperThick();
    const per = Array.from({ length: n }, () => []);
    for (const t of tracks) if (per[t[5]]) per[t[5]].push(t);
    if (!this.barGeo) {
      this.barGeo = new THREE.BoxGeometry(1, 1, 1);
      this.capGeo = new THREE.CylinderGeometry(0.5, 0.5, 1, 14);
      this.viaGeo = new THREE.CylinderGeometry(0.5, 0.5, 1, 20);
    }
    for (let l = 0; l < n; l++) {
      const list = per[l];
      const show = this.layerOn[l] && !this.trackMat[l].userData.hidden;
      if (!this.trackMesh[l] || this.trackMesh[l].instanceMatrix.count < list.length) {
        if (this.trackMesh[l]) this.copper.remove(this.trackMesh[l], this.capMesh[l]);
        this.trackMesh[l] = this.instanced(this.barGeo, this.trackMat[l], list.length);
        this.capMesh[l] = this.instanced(this.capGeo, this.trackMat[l], list.length * 2);
      }
      const bars = this.trackMesh[l];
      const caps = this.capMesh[l];
      const y = this.layerY(l) + (l === 0 ? 1 : l === n - 1 ? -1 : 0) * (thick / 2 + 0.002);
      list.forEach((t, i) => {
        const [ax, ay, bx, by, w] = t;
        const len = Math.hypot(bx - ax, by - ay);
        Q.setFromAxisAngle(up, -Math.atan2(by - ay, bx - ax));
        M.compose(new THREE.Vector3((ax + bx) / 2, y, (ay + by) / 2), Q, new THREE.Vector3(Math.max(len, 1e-4), thick, w));
        bars.setMatrixAt(i, M);
        M.compose(new THREE.Vector3(ax, y, ay), Q, new THREE.Vector3(w, thick, w));
        caps.setMatrixAt(2 * i, M);
        M.compose(new THREE.Vector3(bx, y, by), Q, new THREE.Vector3(w, thick, w));
        caps.setMatrixAt(2 * i + 1, M);
      });
      bars.count = list.length;
      caps.count = list.length * 2;
      bars.visible = caps.visible = show;
      bars.instanceMatrix.needsUpdate = caps.instanceMatrix.needsUpdate = true;
      this.rimTracks(l, list, y, show);
      this.nameTracks(l, list, y, show);
    }
    if (!this.viaMesh || this.viaMesh.instanceMatrix.count < vias.length) {
      if (this.viaMesh) this.copper.remove(this.viaMesh, this.viaHole);
      this.viaMesh = this.instanced(this.viaGeo, this.viaMat, vias.length);
      this.viaHole = this.instanced(this.viaGeo, this.holeMat, vias.length);
    }
    // A via stands as high as the pads on the layers it joins, both faces for one that goes
    // through: a track ends at its rim too.
    const ends = (v) => {
      const [a, b] = v.length < 7 ? [0, n - 1] : [v[5], v[6]];
      const low = this.padSlab(b);
      return [this.padSlab(a).top, low.top - low.height];
    };
    Q.identity();
    vias.forEach((v, i) => {
      const [vt, vb] = ends(v);
      M.compose(new THREE.Vector3(v[0], (vt + vb) / 2, v[1]), Q, new THREE.Vector3(v[2], vt - vb, v[2]));
      this.viaMesh.setMatrixAt(i, M);
      M.compose(new THREE.Vector3(v[0], (vt + vb) / 2, v[1]), Q, new THREE.Vector3(v[3], vt - vb + 0.03, v[3]));
      this.viaHole.setMatrixAt(i, M);
    });
    this.viaMesh.count = this.viaHole.count = vias.length;
    this.viaHole.visible = this.mode !== 'copper' && !this.viasCovered;
    this.viaMesh.instanceMatrix.needsUpdate = this.viaHole.instanceMatrix.needsUpdate = true;
    // A via of a net with a class: a ring of the colour around it on both faces.
    const classed = this.showClasses ? vias.filter((v) => this.classed(v[4])) : [];
    if (classed.length && (!this.viaRim || this.viaRim.instanceMatrix.count < classed.length)) {
      if (this.viaRim) this.copper.remove(this.viaRim);
      this.viaRim = this.instanced(this.viaGeo, this.rimMat, classed.length);
      this.viaRim.receiveShadow = false;
    }
    if (this.viaRim) {
      const C = new THREE.Color();
      classed.forEach((v, i) => {
        const wide = v[2] + 2 * rimOf(v[2]);
        const [vt, vb] = ends(v);
        M.compose(new THREE.Vector3(v[0], (vt + vb) / 2, v[1]), Q, new THREE.Vector3(wide, vt - vb - thick + 2 * this.classLift(v[4]), wide));
        this.viaRim.setMatrixAt(i, M);
        this.viaRim.setColorAt(i, C.setHex(this.cls.net[v[4]]));
      });
      this.viaRim.count = classed.length;
      this.viaRim.visible = classed.length > 0;
      this.viaRim.instanceMatrix.needsUpdate = true;
      if (this.viaRim.instanceColor) this.viaRim.instanceColor.needsUpdate = true;
    }
    this.setPours();
    if (this.net || this.foundNets.size) this.glowNet();
    if (this.airLines) this.markOpen();
  }

  // Whether a net's class is to be seen now.
  classed(net) {
    return this.cls.net[net] != null && shown(this.classOnly, this.cls.name[net]);
  }

  // The colour of its class along both edges of every track that has one: a band a little wider
  // than the track and half as thick, lying inside it. Where the tracks wear the colour of their
  // layer the rim is wider and a dark line keeps it apart from the track.
  rimTracks(l, list, y, show) {
    const mine = this.showClasses && show ? list.filter((t) => this.classed(t[6])) : [];
    const lined = this.mode === 'layers';
    const thick = this.copperThick();
    const rim = (t) => rimOf(t[4]) * (lined ? 1.6 : 1);
    // Rims of two classes may meet between two tracks: each class lies a hair apart in height.
    const lift = (t) => this.classLift(t[6]);
    this.band(this.rimMesh, this.rimCap, l, mine, (t) => t[4] + 2 * rim(t), (t) => this.cls.net[t[6]], (t) => y + lift(t), thick * 0.5);
    this.band(this.gapMesh, this.gapCap, l, lined ? mine : [], (t) => t[4] + rim(t), () => 0x0b0e14, () => y, thick * 0.75);
  }

  classLift(net) {
    return ((this.cls.index[net] % 7) - 3) * 0.0012;
  }

  // One band per track of a list, in its own width, colour and height.
  band(barsOf, capsOf, l, mine, width, colour, height, thick) {
    let bars = barsOf[l];
    let caps = capsOf[l];
    if (mine.length && (!bars || bars.instanceMatrix.count < mine.length)) {
      if (bars) this.copper.remove(bars, caps);
      bars = barsOf[l] = this.instanced(this.barGeo, this.rimMat, mine.length);
      caps = capsOf[l] = this.instanced(this.capGeo, this.rimMat, mine.length * 2);
      bars.receiveShadow = caps.receiveShadow = false;
    }
    if (!bars) return;
    const M = new THREE.Matrix4();
    const Q = new THREE.Quaternion();
    const C = new THREE.Color();
    const up = new THREE.Vector3(0, 1, 0);
    mine.forEach((t, i) => {
      const [ax, ay, bx, by] = t;
      const wide = width(t);
      const y = height(t);
      const len = Math.hypot(bx - ax, by - ay);
      Q.setFromAxisAngle(up, -Math.atan2(by - ay, bx - ax));
      M.compose(new THREE.Vector3((ax + bx) / 2, y, (ay + by) / 2), Q, new THREE.Vector3(Math.max(len, 1e-4), thick, wide));
      bars.setMatrixAt(i, M);
      M.compose(new THREE.Vector3(ax, y, ay), Q, new THREE.Vector3(wide, thick, wide));
      caps.setMatrixAt(2 * i, M);
      M.compose(new THREE.Vector3(bx, y, by), Q, new THREE.Vector3(wide, thick, wide));
      caps.setMatrixAt(2 * i + 1, M);
      C.setHex(colour(t));
      bars.setColorAt(i, C);
      caps.setColorAt(2 * i, C);
      caps.setColorAt(2 * i + 1, C);
    });
    bars.count = mine.length;
    caps.count = mine.length * 2;
    bars.visible = caps.visible = mine.length > 0;
    bars.instanceMatrix.needsUpdate = caps.instanceMatrix.needsUpdate = true;
    if (bars.instanceColor) bars.instanceColor.needsUpdate = caps.instanceColor.needsUpdate = true;
  }

  // The marks of the classes on the parts: all of them, those of the one class picked, or none.
  markClasses() {
    for (const m of this.classMarks) m.mark.visible = this.showClasses && shown(this.classOnly, m.name);
  }

  // The names of all nets drawn once into one picture; a label on a track is a piece of it.
  // A name in a sheet of the schematic goes by its last part, as in KiCad.
  netAtlas() {
    const nets = this.data.nets || [];
    const key = nets.join('\n');
    if (this.atlas && this.atlas.key === key) return this.atlas;
    if (this.atlas) this.atlas.tex.dispose();
    const short = nets.map((s) => (s || '').split('/').pop());
    const W = 2048;
    const face = (px) => `600 ${px}px ui-sans-serif, system-ui, Helvetica, Arial, sans-serif`;
    const canvas = document.createElement('canvas');
    const g = canvas.getContext('2d');
    let px = 44;
    let spots;
    let H;
    for (;;) {
      // Rows of names, as many to a row as fit; smaller letters when there are many nets.
      g.font = face(px);
      const row = Math.ceil(px * 1.3);
      let x = 0;
      let y = 0;
      spots = short.map((s) => {
        if (!s) return null;
        const w = Math.min(W, Math.ceil(g.measureText(s).width) + 10);
        if (x + w > W) {
          x = 0;
          y += row;
        }
        x += w;
        return { x: x - w, y, w, h: row };
      });
      H = y + row;
      if (H <= 4096 || px <= 14) break;
      px = Math.floor(px * 0.8);
    }
    canvas.width = W;
    canvas.height = Math.min(H, 4096);
    g.font = face(px);
    g.fillStyle = '#fff';
    g.textAlign = 'center';
    g.textBaseline = 'middle';
    spots.forEach((p, i) => {
      if (p && p.y + p.h <= canvas.height) g.fillText(short[i], p.x + p.w / 2, p.y + p.h / 2 + px * 0.04, p.w - 4);
      else spots[i] = null;
    });
    const tex = new THREE.CanvasTexture(canvas);
    tex.colorSpace = THREE.SRGBColorSpace;
    tex.anisotropy = this.renderer.capabilities.getMaxAnisotropy();
    this.atlas = { key, tex, spots, W, H: canvas.height };
    return this.atlas;
  }

  // The name of its net on every track long enough to carry it, as KiCad shows them: along the
  // track, as high as the track is wide, again and again on a long one, never on its head.
  nameTracks(l, list, yTrack, show) {
    const old = this.nameMesh[l];
    if (old) {
      this.copper.remove(old);
      old.geometry.dispose();
      this.nameMesh[l] = null;
    }
    if (!this.showNets || !show || !list.length) return;
    const atlas = this.netAtlas();
    const n = this.data.layers.length;
    // On the board as it is made the back is read from behind: its names lie under the tracks
    // and are mirrored. Everywhere else every layer is read from above.
    const under = this.mode === 'real' && n > 1 && l === n - 1;
    const y = yTrack + (under ? -1 : 1) * (this.copperThick() / 2 + 0.004);
    const pos = [];
    const uv = [];
    for (const t of list) {
      const [ax, ay, bx, by, w, , net] = t;
      const spot = atlas.spots[net];
      const len = Math.hypot(bx - ax, by - ay);
      if (!spot || len < 1e-6) continue;
      const long = (w * spot.w) / spot.h;
      if (len < long + w * 0.5) continue;
      let dx = (bx - ax) / len;
      let dz = (by - ay) / len;
      // Read from left to right, and upwards on a track that stands (seen from behind, up is
      // the other way).
      if (dx < -1e-6 || (Math.abs(dx) <= 1e-6 && (under ? dz < 0 : dz > 0))) {
        dx = -dx;
        dz = -dz;
      }
      const [ux, uz] = under ? [-dz, dx] : [dz, -dx];
      const [u0, u1] = [spot.x / atlas.W, (spot.x + spot.w) / atlas.W];
      const [v1, v0] = [1 - spot.y / atlas.H, 1 - (spot.y + spot.h) / atlas.H];
      const count = Math.max(1, Math.floor(len / Math.max(4 * long, 14 * w)));
      for (let k = 0; k < count; k++) {
        const f = (k + 0.5) / count;
        const [cx, cz] = [ax + (bx - ax) * f, ay + (by - ay) * f];
        const corner = (a, b) => [cx + (dx * a * long) / 2 + (ux * b * w) / 2, y, cz + (dz * a * long) / 2 + (uz * b * w) / 2];
        const [bl, br, tr, tl] = [corner(-1, -1), corner(1, -1), corner(1, 1), corner(-1, 1)];
        pos.push(...bl, ...br, ...tr, ...bl, ...tr, ...tl);
        uv.push(u0, v0, u1, v0, u1, v1, u0, v0, u1, v1, u0, v1);
      }
    }
    if (!pos.length) return;
    if (!this.nameMat) {
      this.nameMat = new THREE.MeshBasicMaterial({ transparent: true, opacity: 0.85, depthWrite: false, side: THREE.DoubleSide, toneMapped: false, polygonOffset: true, polygonOffsetFactor: -2, polygonOffsetUnits: -2 });
    }
    this.nameMat.map = atlas.tex;
    this.nameMat.color.setHex(this.nameColor ?? 0xffffff);
    this.nameMat.opacity = this.mode === 'real' ? 0.9 : 0.85;
    const geo = new THREE.BufferGeometry();
    geo.setAttribute('position', new THREE.Float32BufferAttribute(pos, 3));
    geo.setAttribute('uv', new THREE.Float32BufferAttribute(uv, 2));
    const mesh = new THREE.Mesh(geo, this.nameMat);
    mesh.renderOrder = 2;
    this.nameMesh[l] = mesh;
    this.copper.add(mesh);
  }

  setPositions(pos) {
    this.extent = null;
    pos.forEach((p, i) => {
      const it = this.parts[i];
      if (!it) return;
      it.group.position.set(p[0], 0, p[1]);
      it.group.rotation.y = rad(p[2]);
      Object.assign(it.part, { x: p[0], y: p[1], rot: p[2] });
      this.orientLabel(it);
    });
    this.regroup();
  }

  // The placement groups and edges the schematic asks for (groups.js), drawn on the board's top:
  // each group a hull round its parts in the group's colour with its name, each part bound to an
  // edge an arrow out that way. Made again when parts move (once a frame at the most).
  regroup() {
    if (this.regroupSoon) return;
    this.regroupSoon = requestAnimationFrame(() => {
      this.regroupSoon = 0;
      this.markGroups();
    });
  }

  markGroups() {
    if (this.groupMarks) {
      this.root.remove(this.groupMarks);
      this.groupMarks.traverse((o) => {
        o.geometry?.dispose();
        o.material?.map?.dispose();
        o.material?.dispose();
      });
    }
    const all = new THREE.Group();
    this.groupMarks = all;
    this.root.add(all);
    all.visible = this.showClasses;
    const parts = this.parts.map((it) => it.part);
    if (!parts.some((p) => p.group || p.edge)) return;
    const y = this.layerY(0) + 0.07;
    const flat = (geo, mat, lift = 0) => {
      const m = new THREE.Mesh(geo, mat);
      m.rotation.x = Math.PI / 2;
      m.position.y = y + lift;
      m.renderOrder = 3;
      return m;
    };
    const loop = (pts, mat, lift = 0.002) => {
      const l = new THREE.LineLoop(new THREE.BufferGeometry().setFromPoints(pts.map(([a, b]) => new THREE.Vector3(a, y + lift, b))), mat);
      l.computeLineDistances();
      return l;
    };
    // A name flat on the board, 1.8 mm high, its middle at x and its foot at z.
    const name = (text, css, x, z) => {
      const cv = document.createElement('canvas');
      const px = 64;
      const ctx = cv.getContext('2d');
      ctx.font = `600 ${px}px system-ui, sans-serif`;
      cv.width = Math.ceil(ctx.measureText(text).width + px * 0.5);
      cv.height = Math.ceil(px * 1.35);
      ctx.font = `600 ${px}px system-ui, sans-serif`;
      ctx.textBaseline = 'middle';
      ctx.lineJoin = 'round';
      ctx.lineWidth = px * 0.18;
      ctx.strokeStyle = 'rgba(11, 14, 20, 0.9)';
      ctx.strokeText(text, px * 0.25, cv.height / 2);
      ctx.fillStyle = css;
      ctx.fillText(text, px * 0.25, cv.height / 2);
      const tex = new THREE.CanvasTexture(cv);
      tex.colorSpace = THREE.SRGBColorSpace;
      const hgt = 1.8;
      const plane = new THREE.Mesh(new THREE.PlaneGeometry((hgt * cv.width) / cv.height, hgt), new THREE.MeshBasicMaterial({ map: tex, transparent: true, depthWrite: false, toneMapped: false }));
      plane.rotation.x = -Math.PI / 2;
      plane.position.set(x, y + 0.004, z - hgt / 2 - 0.2);
      plane.renderOrder = 4;
      return plane;
    };
    for (const gr of groupLayout(parts)) {
      const colour = new THREE.Color().setStyle(groupCss(gr.name, false));
      const label = `${gr.name} · ${gr.members.length}`;
      if (gr.compact) {
        // Close together: one region round them.
        const shape = new THREE.Shape(gr.hull.map(([a, b]) => new THREE.Vector2(a, b)));
        all.add(flat(new THREE.ShapeGeometry(shape), new THREE.MeshBasicMaterial({ color: colour, transparent: true, opacity: 0.12, depthWrite: false, side: THREE.DoubleSide, toneMapped: false })));
        all.add(loop(gr.hull, new THREE.LineDashedMaterial({ color: colour, dashSize: 0.9, gapSize: 0.5, toneMapped: false })));
        const xs = gr.hull.map((q) => q[0]);
        all.add(name(label, groupCss(gr.name, false), (Math.min(...xs) + Math.max(...xs)) / 2, Math.min(...gr.hull.map((q) => q[1]))));
        continue;
      }
      // Spread: each part's outline, and a line from the anchor to each.
      const line = new THREE.LineBasicMaterial({ color: colour, toneMapped: false });
      for (const i of gr.members) all.add(loop(partCorners(parts[i], 0.45), line));
      const a = partMiddle(parts[gr.anchor]);
      const pts = [];
      for (const i of gr.members) {
        if (i === gr.anchor) continue;
        const m = partMiddle(parts[i]);
        pts.push(new THREE.Vector3(a[0], y + 0.003, a[1]), new THREE.Vector3(m[0], y + 0.003, m[1]));
      }
      const tether = new THREE.LineSegments(new THREE.BufferGeometry().setFromPoints(pts), new THREE.LineDashedMaterial({ color: colour, dashSize: 0.25, gapSize: 0.45, transparent: true, opacity: 0.6, toneMapped: false }));
      tether.computeLineDistances();
      all.add(tether);
      const c = partCorners(parts[gr.anchor]);
      const xs = c.map((q) => q[0]);
      all.add(name(label, groupCss(gr.name, false), (Math.min(...xs) + Math.max(...xs)) / 2, Math.min(...c.map((q) => q[1])) - 0.45));
    }
    const outline = outlineBox(this.data);
    const mats = {};
    for (const p of parts) {
      const arrow = edgeArrowOf(p, outline);
      if (!arrow) continue;
      const { dir, at } = arrow;
      const [sx, sz] = arrow.from;
      // A shaft 2.2 mm out and a head, flat on the board; red and broken while the part is not at its edge.
      const [qx, qz] = [-dir[1], dir[0]];
      const pt = (along, side) => new THREE.Vector2(sx + dir[0] * along + qx * side, sz + dir[1] * along + qz * side);
      const css = at ? EDGE_CSS(false) : EDGE_MISS_CSS(false);
      const mat = (mats[css] ||= new THREE.MeshBasicMaterial({ color: new THREE.Color().setStyle(css), side: THREE.DoubleSide, toneMapped: false, depthWrite: false }));
      const head = new THREE.Shape([pt(2.2, -0.55), pt(3.1, 0), pt(2.2, 0.55)]);
      all.add(flat(new THREE.ShapeGeometry(head), mat, 0.003));
      const dashes = at ? [[0, 2.2]] : [[0, 0.45], [0.8, 1.25], [1.6, 2.05]];
      for (const [u, v] of dashes) all.add(flat(new THREE.ShapeGeometry(new THREE.Shape([pt(u, -0.11), pt(v, -0.11), pt(v, 0.11), pt(u, 0.11)])), mat, 0.003));
    }
  }

  // A link still to be made wears the colour of its net's class, like the copper that is there.
  // Each corridor as kept: its path's middle and the two edges of its strip, a segment at a time.
  setCorridors(list) {
    if (!this.corridors) return;
    const y = this.layerY(0) + 0.7;
    const pts = [];
    for (const c of list) {
      const p = c.path || [];
      const h = (c.width || 0) / 2;
      for (let i = 0; i + 3 < p.length; i += 2) {
        const [x0, z0, x1, z1] = [p[i], p[i + 1], p[i + 2], p[i + 3]];
        const len = Math.hypot(x1 - x0, z1 - z0) || 1;
        const [nx, nz] = [(-(z1 - z0) / len) * h, ((x1 - x0) / len) * h];
        pts.push(x0, y, z0, x1, y, z1);
        pts.push(x0 + nx, y, z0 + nz, x1 + nx, y, z1 + nz);
        pts.push(x0 - nx, y, z0 - nz, x1 - nx, y, z1 - nz);
      }
    }
    this.corridors.geometry.dispose();
    this.corridors.geometry = new THREE.BufferGeometry();
    this.corridors.geometry.setAttribute('position', new THREE.Float32BufferAttribute(pts, 3));
    this.corridors.visible = pts.length > 0;
  }

  setAirwires(lines) {
    if (!this.air) return;
    this.airLines = lines;
    const y = this.layerY(0) + 0.6;
    const pts = [];
    const tint = [];
    const C = new THREE.Color();
    for (const l of lines) {
      pts.push(l[0], y, l[1], l[2], y, l[3]);
      C.setHex(this.showClasses && this.classed(l[4]) ? this.cls.net[l[4]] : OPEN);
      tint.push(C.r, C.g, C.b, C.r, C.g, C.b);
    }
    this.air.geometry.dispose();
    this.air.geometry = new THREE.BufferGeometry();
    this.air.geometry.setAttribute('position', new THREE.Float32BufferAttribute(pts, 3));
    this.air.geometry.setAttribute('color', new THREE.Float32BufferAttribute(tint, 3));
    this.air.visible = this.showAir;
    this.markOpen();
  }

  // Once the board is routed, what is left open stands out: a thick red band from end to end
  // with the net's name on it, and the copper the net already has lit red beneath it. Before
  // routing every link is open and the thin lines above are enough.
  markOpen() {
    if (this.openMarks) {
      this.root.remove(this.openMarks);
      this.openMarks.traverse((o) => {
        if (o.geometry) o.geometry.dispose();
        if (o.material) {
          if (o.material.map) o.material.map.dispose();
          o.material.dispose();
        }
      });
      this.openMarks = null;
    }
    const d = this.data;
    const lines = this.airLines || [];
    if (!d || !lines.length || !(d.tracks || []).length || !this.showAir) return;
    const g = (this.openMarks = new THREE.Group());
    const y = this.layerY(0) + 0.7;
    const W = Math.max(0.3, this.size * 0.0035);
    const red = () => new THREE.MeshBasicMaterial({ color: OPEN_RED, transparent: true, opacity: 0.92, depthTest: false, toneMapped: false });
    const M = new THREE.Matrix4();
    const Q = new THREE.Quaternion();
    const up = new THREE.Vector3(0, 1, 0);
    const bar = (list, mat, width, at) => {
      const m = new THREE.InstancedMesh(new THREE.BoxGeometry(1, 0.01, 1), mat, list.length);
      list.forEach((l, i) => {
        const len = Math.hypot(l[2] - l[0], l[3] - l[1]);
        Q.setFromAxisAngle(up, -Math.atan2(l[3] - l[1], l[2] - l[0]));
        M.compose(new THREE.Vector3((l[0] + l[2]) / 2, at(l), (l[1] + l[3]) / 2), Q, new THREE.Vector3(Math.max(len, 1e-3), 0.01, width(l)));
        m.setMatrixAt(i, M);
      });
      m.frustumCulled = false;
      g.add(m);
      return m;
    };
    // The copper the open nets have: lit red, a little wider than the track, over its layer.
    const open = new Set(lines.map((l) => l[4]));
    const n = d.layers.length;
    const mine = d.tracks.filter((t) => open.has(t[6]) && this.layerOn[t[5]] !== false);
    if (mine.length) {
      const lit = new THREE.MeshBasicMaterial({ color: OPEN_RED, transparent: true, opacity: 0.45, depthTest: false, toneMapped: false });
      bar(mine, lit, (t) => t[4] + 0.12, (t) => this.layerY(t[5]) + (t[5] === 0 ? 0.05 : t[5] === n - 1 ? -0.05 : 0)).renderOrder = 9;
    }
    // The open links: a band and a dot at each end.
    bar(lines, red(), () => W, () => y).renderOrder = 10;
    const dot = new THREE.InstancedMesh(new THREE.CylinderGeometry(0.5, 0.5, 0.01, 18), red(), lines.length * 2);
    lines.forEach((l, i) => {
      for (const [k, x, z] of [[0, l[0], l[1]], [1, l[2], l[3]]]) {
        M.compose(new THREE.Vector3(x, y, z), Q.identity(), new THREE.Vector3(W * 2.4, 0.01, W * 2.4));
        dot.setMatrixAt(2 * i + k, M);
      }
    });
    dot.frustumCulled = false;
    dot.renderOrder = 10;
    g.add(dot);
    // The net's name in the middle of each band, along it, never on its head.
    const nets = d.nets || [];
    for (const l of lines) {
      const name = (nets[l[4]] || `net ${l[4]}`).split('/').pop() || nets[l[4]];
      const px = 64;
      const cv = document.createElement('canvas');
      const cx = cv.getContext('2d');
      cx.font = `600 ${px}px system-ui, sans-serif`;
      cv.width = Math.ceil(cx.measureText(name).width) + px;
      cv.height = Math.ceil(px * 1.5);
      cx.font = `600 ${px}px system-ui, sans-serif`;
      cx.fillStyle = 'rgba(20, 4, 6, 0.82)';
      cx.beginPath();
      cx.roundRect(0, 0, cv.width, cv.height, px * 0.35);
      cx.fill();
      cx.fillStyle = '#ff6b6b';
      cx.textAlign = 'center';
      cx.textBaseline = 'middle';
      cx.fillText(name, cv.width / 2, cv.height / 2 + px * 0.05);
      const tex = new THREE.CanvasTexture(cv);
      tex.colorSpace = THREE.SRGBColorSpace;
      const h = Math.max(0.9, this.size * 0.012);
      const w = (h * cv.width) / cv.height;
      const mat = new THREE.MeshBasicMaterial({ map: tex, transparent: true, depthTest: false, toneMapped: false, side: THREE.DoubleSide });
      const label = new THREE.Mesh(new THREE.PlaneGeometry(w, h), mat);
      let a = -Math.atan2(l[3] - l[1], l[2] - l[0]);
      if (a > Math.PI / 2) a -= Math.PI;
      if (a < -Math.PI / 2) a += Math.PI;
      label.rotation.set(-Math.PI / 2, 0, a);
      label.position.set((l[0] + l[2]) / 2, y + 0.02, (l[1] + l[3]) / 2);
      label.renderOrder = 11;
      g.add(label);
    }
    this.root.add(g);
  }

  setConflicts(points) {
    if (!this.conflicts) return;
    const pts = [];
    for (const p of points) pts.push(p[0], this.layerY(p[2]) + 0.1, p[1]);
    this.conflicts.geometry.dispose();
    this.conflicts.geometry = new THREE.BufferGeometry();
    this.conflicts.geometry.setAttribute('position', new THREE.Float32BufferAttribute(pts, 3));
  }

  // Board area as a rectangle while the placer is still choosing it.
  setRegion(bbox) {
    if (this.region) this.root.remove(this.region);
    if (!bbox) return;
    const [x0, y0, x1, y1] = bbox;
    const g = new THREE.BufferGeometry().setFromPoints([
      new THREE.Vector3(x0, T + 0.05, y0),
      new THREE.Vector3(x1, T + 0.05, y0),
      new THREE.Vector3(x1, T + 0.05, y1),
      new THREE.Vector3(x0, T + 0.05, y1),
    ]);
    this.region = new THREE.LineLoop(g, new THREE.LineBasicMaterial({ color: 0x8b9bb4 }));
    this.root.add(this.region);
  }

  // The view as a PNG data URL.
  snapshot() {
    this.controls.update();
    this.depthRange();
    this.renderer.render(this.scene, this.camera);
    return this.canvas.toDataURL('image/png');
  }

  set(option, value) {
    this[option] = value;
    if (!this.data) return;
    if (option === 'showParts')
      this.parts.forEach((p) => {
        if (p.model) p.model.visible = value;
        else if (p.body) p.body.visible = value;
        if (p.label) p.label.userData.holder.visible = value && this.showLabels;
      });
    else if (option === 'showLabels') this.parts.forEach((p) => p.label && (p.label.userData.holder.visible = value && this.showParts));
    else if (option === 'showAir') {
      this.air.visible = value;
      this.markOpen();
    }
    else if (option === 'layerOn' || option === 'showNets' || option === 'showPours') this.setCopper(this.data.tracks, this.data.vias);
    else if (option === 'showClasses' || option === 'classOnly') {
      this.markClasses();
      if (this.groupMarks) this.groupMarks.visible = this.showClasses;
      this.setCopper(this.data.tracks, this.data.vias);
      this.setAirwires(this.airLines || []);
    }
    else this.build();
  }

  markParts() {
    this.parts.forEach((it, i) => {
      const chosen = this.selection.has(i);
      const found = this.found.has(i);
      it.lockFrame.visible = !!it.part.locked;
      it.pickFrame.visible = chosen;
      it.foundFrame.visible = found && !chosen;
      if (!it.body) return;
      const m = it.body.material;
      m.emissive.setHex(chosen ? 0x5a1016 : found ? 0x8a1f74 : it.body.userData.glow || 0);
      m.emissiveIntensity = chosen ? 0.9 : found ? 0.6 : 0.28;
      if (it.model) {
        // A part drawn from its library model shows its box only as the selection glow.
        it.body.visible = (chosen || found) && this.showParts;
        m.opacity = 0.4;
        m.depthWrite = false;
      }
    });
  }

  // What a search found: parts by their indices and nets by their numbers, shown until cleared.
  setFound(parts, nets) {
    this.found = new Set(parts);
    this.foundNets = new Set(nets);
    this.markParts();
    this.glowNet();
  }

  // Where things stand on the board, as a box [x0, y0, x1, y1]: parts by index, nets by number.
  boxOf(parts, nets) {
    const b = [Infinity, Infinity, -Infinity, -Infinity];
    const add = (x, y) => {
      b[0] = Math.min(b[0], x);
      b[1] = Math.min(b[1], y);
      b[2] = Math.max(b[2], x);
      b[3] = Math.max(b[3], y);
    };
    const at = new THREE.Vector3();
    for (const k of parts) {
      const it = this.parts[k];
      if (!it) continue;
      const [bx0, by0, bx1, by1] = it.part.body;
      for (const [x, y] of [[bx0, by0], [bx1, by0], [bx1, by1], [bx0, by1]]) {
        at.set(x, 0, y).applyEuler(it.group.rotation).add(it.group.position);
        add(at.x, at.z);
      }
    }
    if (nets.size) {
      for (const t of this.data.tracks) if (nets.has(t[6])) (add(t[0], t[1]), add(t[2], t[3]));
      for (const v of this.data.vias) if (nets.has(v[4])) add(v[0], v[1]);
      for (const it of this.parts)
        for (const p of it.part.pads)
          if (nets.has(p[8])) {
            at.set(p[0], 0, p[1]).applyEuler(it.group.rotation).add(it.group.position);
            add(at.x, at.z);
          }
    }
    return b[0] <= b[2] ? b : null;
  }

  // Look at a box closely, with a margin around it; a small box is seen at a size one can read.
  zoomTo(box) {
    const [x0, y0, x1, y1] = box;
    const m = Math.max(4, 0.25 * Math.max(x1 - x0, y1 - y0));
    const [cx, cy] = [(x0 + x1) / 2, (y0 + y1) / 2];
    // Never closer than about 40 mm of board in view: enough around it to see where it is.
    const size = Math.max(x1 - x0 + 2 * m, y1 - y0 + 2 * m, 30);
    // Flown there, looking the way one looks now: out, across and in (fly.js).
    this.stopFly?.();
    const half = Math.tan(rad(this.camera.fov / 2));
    const d1 = ((size * 0.62) / half / Math.min(1, this.camera.aspect)) * 1.05;
    const t0 = this.controls.target.clone();
    const off = this.camera.position.clone().sub(t0);
    const d0 = off.length() || d1;
    const dir = off.normalize();
    const h0 = t0.y;
    const h1 = T / 2;
    this.stopFly = fly(
      { x: t0.x, y: t0.z, w: d0 },
      { x: cx, y: cy, w: d1 },
      (v) => {
        const across = Math.hypot(cx - t0.x, cy - t0.z);
        const k = across > 1e-6 ? Math.min(1, Math.hypot(v.x - t0.x, v.y - t0.z) / across) : 1;
        this.controls.target.set(v.x, h0 + (h1 - h0) * k, v.y);
        this.camera.position.copy(this.controls.target).addScaledVector(dir, v.w);
        this.controls.update();
      },
      () => {
        this.center = new THREE.Vector3(cx, h1, cy);
        this.size = size;
        this.light();
      },
    );
  }

  // Pick one part, or with `add` put it into or take it out of what is picked already.
  select(index, add = false) {
    if (!add) this.selection.clear();
    if (index >= 0) {
      if (add && this.selection.has(index)) this.selection.delete(index);
      else this.selection.add(index);
    }
    this.selected = this.selection.has(index) ? index : this.selection.size ? [...this.selection].pop() : -1;
    this.markParts();
    this.onSelect(this.selected);
  }

  hitPart(e) {
    const hits = this.pick(e).intersectObjects(this.parts.flatMap((p) => (p.body && p.body.visible ? [p.body, p.hit] : [p.hit])), false);
    if (!hits.length) return -1;
    // A glass part is looked through: when the pointer is over something inside it, that is
    // what is meant, the nearest such thing. With only glass under the pointer the smallest wins.
    const under = [...new Set(hits.map((h) => h.object.userData.index))];
    const glass = (k) => this.parts[k].part.holds >= HOLDS && !this.parts[k].part.huge;
    const area = (k) => {
      const [x0, y0, x1, y1] = this.parts[k].part.body;
      return (x1 - x0) * (y1 - y0);
    };
    const solid = under.find((k) => !glass(k));
    if (solid !== undefined) return solid;
    return under.reduce((best, k) => (area(k) < area(best) ? k : best), under[0]);
  }

  doubleClick(e) {
    if (!this.data || !this.editable) return;
    const i = this.hitPart(e);
    if (i >= 0) this.onLock(i);
  }

  pick(e) {
    const r = this.canvas.getBoundingClientRect();
    const p = new THREE.Vector2(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1);
    this.ray.setFromCamera(p, this.camera);
    return this.ray;
  }

  // Move the view sideways by a distance on the screen, in pixels.
  panBy(dx, dy) {
    const cam = this.camera;
    const target = this.controls.target;
    const h = this.renderer.domElement.clientHeight || 1;
    const scale = (2 * cam.position.distanceTo(target) * Math.tan((cam.fov * Math.PI) / 360)) / h;
    const right = new THREE.Vector3().setFromMatrixColumn(cam.matrix, 0).multiplyScalar(-dx * scale);
    const up = new THREE.Vector3().setFromMatrixColumn(cam.matrix, 1).multiplyScalar(dy * scale);
    const move = right.add(up);
    cam.position.add(move);
    target.add(move);
    this.controls.update();
  }

  pointerDown(e) {
    if (!this.data || e.button !== 0 || this.pan) return;
    if (this.tool?.active) {
      if (this.editable) this.tool.down(e);
      return;
    }
    // A part in hand (M): the click puts it down, and the button's release is no pick.
    if (this.drag) {
      this.dropMove();
      this.dropped = true;
      return;
    }
    const i = this.hitPart(e);
    this.down = { x: e.clientX, y: e.clientY, index: i, add: e.shiftKey || e.metaKey || e.ctrlKey };
  }

  // What is under the pointer while it only looks: once a frame, not while a part or the view moves.
  hoverPart(e) {
    if (this.drag || this.pan || e.buttons || this.tool?.active || !this.data) {
      this.hoverAt = null;
      return void this.onHover(-1, e);
    }
    const asked = !!this.hoverAt;
    this.hoverAt = { clientX: e.clientX, clientY: e.clientY };
    if (asked) return;
    requestAnimationFrame(() => {
      const at = this.hoverAt;
      this.hoverAt = null;
      if (at && this.data) this.onHover(this.hitPart(at), at);
    });
  }

  // M: what is picked and not locked follows the pointer, from where the pointer is, until a
  // click puts it down; Escape puts it back where it was. A press and a drag only turn the view,
  // so nothing moves by accident.
  startMove() {
    if (!this.data || !this.editable || this.drag) return false;
    const moving = [...this.selection]
      .filter((k) => this.parts[k] && !this.parts[k].part.locked)
      .map((k) => ({ k, x: this.parts[k].group.position.x, z: this.parts[k].group.position.z, rot: this.parts[k].part.rot }));
    if (!moving.length) return false;
    const plane = new THREE.Plane(new THREE.Vector3(0, 1, 0), -T);
    const at = new THREE.Vector3();
    const from = this.hover && this.pick(this.hover).ray.intersectPlane(plane, at);
    this.drag = { plane, x: from ? at.x : null, z: from ? at.z : null, moving, moved: false };
    this.controls.enabled = false;
    this.canvas.style.cursor = 'move';
    this.startPull();
    return true;
  }

  dropMove() {
    const drag = this.drag;
    if (!drag) return false;
    this.drag = null;
    this.down = null;
    this.controls.enabled = true;
    this.canvas.style.cursor = '';
    this.endPull();
    if (drag.moved) {
      for (const m of drag.moving) {
        const it = this.parts[m.k];
        it.part.x = it.group.position.x;
        it.part.y = it.group.position.z;
      }
      // All of them at once: one part moved alone is handled differently from several.
      this.onMove(drag.moving.map((m) => m.k));
    }
    return true;
  }

  cancelMove() {
    const drag = this.drag;
    if (!drag) return false;
    this.drag = null;
    this.controls.enabled = true;
    this.canvas.style.cursor = '';
    this.endPull();
    for (const m of drag.moving) {
      const it = this.parts[m.k];
      Object.assign(it.part, { x: m.x, y: m.z, rot: m.rot });
      it.group.position.set(m.x, 0, m.z);
      it.group.rotation.y = rad(m.rot);
      this.orientLabel(it);
    }
    this.regroup();
    if (drag.moved) this.onDrag(drag.moving.map((m) => m.k));
    return true;
  }

  pointerMove(e) {
    // Both buttons held: the view goes where the hand goes. (The second button going down
    // arrives as a move, not as a press.) It ends when both are let go.
    if ((e.buttons & 3) === 3) {
      if (this.pan) this.panBy(e.clientX - this.pan.x, e.clientY - this.pan.y);
      this.pan = { x: e.clientX, y: e.clientY };
      this.down = null;
      this.controls.enabled = false;
      return;
    }
    this.hover = { clientX: e.clientX, clientY: e.clientY };
    this.hoverPart(e);
    if (this.pan) return;
    if (this.tool?.move(e)) return;
    if (!this.drag) return;
    const at = new THREE.Vector3();
    if (!this.pick(e).ray.intersectPlane(this.drag.plane, at)) return;
    // Taken in hand with the pointer elsewhere: it follows from here on.
    if (this.drag.x === null) return void Object.assign(this.drag, { x: at.x, z: at.z });
    const step = e.shiftKey ? 0.1 : 0.5;
    const dx = Math.round((at.x - this.drag.x) / step) * step;
    const dz = Math.round((at.z - this.drag.z) / step) * step;
    for (const m of this.drag.moving) {
      this.parts[m.k].part.x = m.x + dx;
      this.parts[m.k].part.y = m.z + dz;
    }
    // Close to a neighbour's line the part falls into it. Shift moves in fine steps, freely.
    const was = this.pull?.snap?.on || 0;
    const snap = snapTo(this.pull?.guides || [], this.data, this.drag.moving.map((m) => m.k), 16, e.shiftKey ? 0 : 0.7);
    for (const m of this.drag.moving) {
      const it = this.parts[m.k];
      it.part.x += snap.dx;
      it.part.y += snap.dy;
      it.group.position.set(it.part.x, 0, it.part.y);
    }
    this.regroup();
    if (this.pull) this.pull.snap = snap;
    if (snap.on & ~was) this.onSnap();
    this.drag.moved = this.drag.moved || dx !== 0 || dz !== 0 || snap.dx !== 0 || snap.dy !== 0;
    this.drawPull();
    if (this.drag.moved) this.onDrag(this.drag.moving.map((m) => m.k));
  }

  // What pulls the parts in hand: a map over the board of where their wiring would be shorter
  // (green) or longer (red), worked out when the drag starts, and lines to where their nets go,
  // drawn anew as they move.
  startPull() {
    this.endPull();
    const moving = this.drag.moving.map((m) => m.k);
    const pull = pullOf(this.data, moving);
    const y = this.layerY(0) + 0.07;
    const group = new THREE.Group();
    const picture = pullHeat(pull, this.data, moving);
    if (picture) {
      const [x0, y0, x1, y1] = this.data.bbox;
      const tex = new THREE.CanvasTexture(picture);
      tex.colorSpace = THREE.SRGBColorSpace;
      tex.magFilter = THREE.LinearFilter;
      const geo = new THREE.PlaneGeometry(x1 - x0, y1 - y0);
      geo.rotateX(-Math.PI / 2);
      const heat = new THREE.Mesh(geo, new THREE.MeshBasicMaterial({ map: tex, transparent: true, depthWrite: false, toneMapped: false }));
      heat.position.set((x0 + x1) / 2, y, (y0 + y1) / 2);
      heat.renderOrder = 3;
      group.add(heat);
    }
    const lines = new THREE.LineSegments(new THREE.BufferGeometry(), new THREE.LineBasicMaterial({ color: 0xf4f7ff, transparent: true, opacity: 0.95, depthTest: false }));
    lines.renderOrder = 4;
    group.add(lines);
    // The lines of the neighbours the part could fall into: grey, and bright where it sits on one.
    const dim = new THREE.LineSegments(new THREE.BufferGeometry(), new THREE.LineBasicMaterial({ color: 0x98a2b4, transparent: true, opacity: 0.6, depthTest: false }));
    const lit = new THREE.LineSegments(new THREE.BufferGeometry(), new THREE.LineBasicMaterial({ color: 0xeef2fa, transparent: true, opacity: 1, depthTest: false }));
    dim.renderOrder = 4;
    lit.renderOrder = 5;
    group.add(dim, lit);
    this.root.add(group);
    const guides = guidesOf(this.data, moving);
    this.pull = { pull, group, lines, dim, lit, guides, snap: snapTo(guides, this.data, moving), y: y + 0.6 };
    this.drawPull();
  }

  drawPull() {
    if (!this.pull) return;
    const pts = [];
    for (const l of pullLines(this.pull.pull, this.data)) pts.push(l[0], this.pull.y, l[1], l[2], this.pull.y, l[3]);
    const set = (mesh, list) => {
      mesh.geometry.dispose();
      mesh.geometry = new THREE.BufferGeometry();
      mesh.geometry.setAttribute('position', new THREE.Float32BufferAttribute(list, 3));
    };
    set(this.pull.lines, pts);
    const [dim, lit] = [[], []];
    for (const l of this.pull.snap?.lines || []) (l[4] ? lit : dim).push(l[0], this.pull.y, l[1], l[2], this.pull.y, l[3]);
    set(this.pull.dim, dim);
    set(this.pull.lit, lit);
  }

  endPull() {
    if (!this.pull) return;
    this.pull.group.traverse((o) => {
      o.geometry?.dispose();
      o.material?.map?.dispose();
      o.material?.dispose();
    });
    this.root.remove(this.pull.group);
    this.pull = null;
  }

  pointerUp(e) {
    if (this.pan) {
      if (e.buttons === 0) {
        this.pan = null;
        this.controls.enabled = !this.drag;
      }
      return;
    }
    if (this.dropped) {
      this.dropped = false;
      return;
    }
    if (this.drag) return;
    if (this.down) {
      const d = this.down;
      this.down = null;
      // A click picks; a drag only turned the view. With no part under the pointer, a track.
      if (Math.hypot(e.clientX - d.x, e.clientY - d.y) < 5) {
        const hit = d.index < 0 && !d.add ? this.hitTrack(e) : null;
        this.pickNet(hit);
        if (d.add || d.index !== this.selected || this.selection.size > 1) this.select(d.index, d.add);
      }
    }
  }

  // The silkscreen of a part as it would be printed: its drawing as flat strokes of ink, and
  // the texts that are not hidden.
  inkPart(g, part, y, color) {
    // Filled shapes: [back, x, y, x, y …].
    const fills = (part.ink || []).filter((a) => !!a[0] === !!part.back && a.length >= 7);
    if (fills.length) {
      const mat = new THREE.MeshStandardMaterial({ color, roughness: 0.85, side: THREE.DoubleSide });
      const pos = [];
      for (const a of fills) {
        const pts = [];
        for (let i = 1; i + 1 < a.length; i += 2) pts.push(new THREE.Vector2(a[i], a[i + 1]));
        for (const [i, j, k] of THREE.ShapeUtils.triangulateShape(pts, [])) {
          for (const q of [pts[i], pts[j], pts[k]]) pos.push(q.x, y, q.y);
        }
      }
      const geo = new THREE.BufferGeometry();
      geo.setAttribute('position', new THREE.Float32BufferAttribute(pos, 3));
      geo.computeVertexNormals();
      const mesh = new THREE.Mesh(geo, mat);
      mesh.receiveShadow = true;
      g.add(mesh);
    }
    const strokes = (part.silk || []).filter((l) => !!l[5] === !!part.back);
    if (strokes.length) {
      if (!this.inkGeo) this.inkGeo = new THREE.BoxGeometry(1, 1, 1);
      if (!this.inkMat || this.inkMat.userData.color !== color) {
        this.inkMat = new THREE.MeshStandardMaterial({ color, roughness: 0.85 });
        this.inkMat.userData.color = color;
      }
      const mesh = new THREE.InstancedMesh(this.inkGeo, this.inkMat, strokes.length);
      const M = new THREE.Matrix4();
      const Q = new THREE.Quaternion();
      const up = new THREE.Vector3(0, 1, 0);
      strokes.forEach((l, i) => {
        const [ax, ay, bx, by, w] = l;
        const len = Math.hypot(bx - ax, by - ay);
        Q.setFromAxisAngle(up, -Math.atan2(by - ay, bx - ax));
        M.compose(new THREE.Vector3((ax + bx) / 2, y, (ay + by) / 2), Q, new THREE.Vector3(len + w, 0.012, w));
        mesh.setMatrixAt(i, M);
      });
      mesh.receiveShadow = true;
      g.add(mesh);
    }
    for (const t of part.texts || []) {
      const [x, z, rot, h, w, , back, hidden, text, align = 0] = t;
      if (hidden || !text || !!back !== !!part.back) continue;
      // Never upside down for someone looking at the board the right way up.
      let turn = ((rot + part.rot) % 360 + 360) % 360;
      const over = turn > 90 && turn <= 270;
      if (over) turn -= 180;
      const side = over ? -align : align;
      // Several lines stand around the place, a line's pitch apart.
      const rows = text.trimEnd().split('\n');
      const long = rows.reduce((a, r) => (r.length > a.length ? r : a), '');
      const wide = Math.max(h, long.length * w * 0.86);
      const ppm = Math.min(96, Math.max(24, 220 / wide));
      const canvas = document.createElement('canvas');
      canvas.width = Math.ceil(wide * ppm) + 8;
      canvas.height = Math.ceil(h * (1.5 + (rows.length - 1) * 1.62) * ppm) + 8;
      const c = canvas.getContext('2d');
      c.font = `${h * 1.38 * ppm}px ui-monospace, Menlo, monospace`;
      c.textAlign = 'center';
      c.textBaseline = 'middle';
      c.fillStyle = `#${color.toString(16).padStart(6, '0')}`;
      const got = c.measureText(long).width || 1;
      c.translate(canvas.width / 2, canvas.height / 2);
      c.scale(Math.min(1.25, (wide * ppm) / got), 1);
      // The lines meet at the edge the text hangs by.
      c.textAlign = side < 0 ? 'left' : side > 0 ? 'right' : 'center';
      rows.forEach((r, i) => c.fillText(r, (side * got) / 2, (i - (rows.length - 1) / 2) * h * 1.62 * ppm));
      const tex = new THREE.CanvasTexture(canvas);
      tex.colorSpace = THREE.SRGBColorSpace;
      tex.anisotropy = 4;
      const geo = new THREE.PlaneGeometry(canvas.width / ppm, canvas.height / ppm);
      geo.rotateX(part.back ? Math.PI / 2 : -Math.PI / 2);
      const mesh = new THREE.Mesh(geo, new THREE.MeshBasicMaterial({ map: tex, transparent: true, depthWrite: false, toneMapped: false }));
      mesh.position.set(x, y + (part.back ? -0.004 : 0.004), z);
      mesh.rotation.y = rad(turn - part.rot);
      g.add(mesh);
    }
  }

  // The track under the pointer: the nearest one on a layer that shows, within a hand's
  // unsteadiness of it. Returns its net and the spot, or null.
  hitTrack(e) {
    if (!this.data?.tracks?.length) return null;
    const ray = this.pick(e).ray;
    const n = this.data.layers.length;
    const reach = Math.max(0.25, this.camera.position.distanceTo(this.controls.target) * 0.006);
    let best = null;
    for (let l = 0; l < n; l++) {
      if (!this.layerOn[l] || this.trackMat[l]?.userData.hidden) continue;
      const at = new THREE.Vector3();
      if (!ray.intersectPlane(new THREE.Plane(new THREE.Vector3(0, 1, 0), -this.layerY(l)), at)) continue;
      for (const t of this.data.tracks) {
        if (t[5] !== l) continue;
        const [ax, ay, bx, by] = t;
        const [dx, dy] = [bx - ax, by - ay];
        const u = Math.max(0, Math.min(1, ((at.x - ax) * dx + (at.z - ay) * dy) / (dx * dx + dy * dy || 1)));
        const dist = Math.hypot(at.x - ax - u * dx, at.z - ay - u * dy) - t[4] / 2;
        if (dist < reach && (!best || dist < best.dist)) best = { dist, net: t[6], x: ax, y: ay, layer: l };
      }
    }
    return best;
  }

  // Pick a net (or none): its copper lights up along its whole length, on every layer.
  pickNet(hit) {
    if (!hit && !this.net) return;
    this.net = hit ? { net: hit.net, x: hit.x, y: hit.y } : null;
    this.glowNet();
    this.onNet(this.net);
  }

  // The picked net (or the nets a search found) drawn again in its own shape, seen through the
  // board: tracks as wide as they are with round ends, vias as rings round their holes, pads as
  // they are cut. It beats in colour (twinkle).
  glowNet() {
    if (this.glow) {
      this.glow.traverse((o) => {
        if (o.geometry && !o.userData.shared) o.geometry.dispose();
        o.material?.dispose();
      });
      for (const g of this.glow.userData.dispose || []) g.dispose();
      this.root.remove(this.glow);
      this.glow = null;
    }
    if (!this.data) return;
    const nets = this.net ? new Set([this.net.net]) : this.foundNets;
    if (!nets.size) return;
    const tracks = this.data.tracks.filter((t) => nets.has(t[6]));
    const vias = this.data.vias.filter((v) => nets.has(v[4]));
    // Its pads too: a net not yet routed is seen by them.
    const pads = [];
    const n = this.data.layers.length;
    this.parts.forEach((it) => {
      for (const p of it.part.pads) if (nets.has(p[8]) && p[7] !== 2) pads.push([it, p]);
    });
    // And its poured copper, as a veil under the rest.
    const veils = [];
    for (let l = 0; l < n && this.showPours; l++) {
      if (!this.layerOn[l]) continue;
      const pieces = (this.data.pours || []).filter((z) => nets.has(z.net) && z.layers.includes(l)).flatMap((z) => filled(this.data, z, l));
      if (pieces.length) veils.push([l, pieces]);
    }
    if (!tracks.length && !vias.length && !pads.length && !veils.length) {
      this.net = null;
      return;
    }
    const group = new THREE.Group();
    // Solid and over everything: where pieces overlap nothing doubles up.
    const mat = new THREE.MeshBasicMaterial({ color: 0xffe08a, depthTest: false, depthWrite: false, side: THREE.DoubleSide, toneMapped: false });
    const hole = new THREE.MeshBasicMaterial({ color: 0x0b0e14, depthTest: false, depthWrite: false, side: THREE.DoubleSide, toneMapped: false });
    const M = new THREE.Matrix4();
    const Q = new THREE.Quaternion();
    const up = new THREE.Vector3(0, 1, 0);
    const thick = this.copperThick() * 1.2;
    const face = (l) => this.layerY(l) + (l === 0 ? 1 : l === n - 1 ? -1 : 0) * (thick / 2 + 0.004);
    this.veilMat = new THREE.MeshBasicMaterial({ color: 0xffe08a, transparent: true, opacity: this.mode === 'real' ? 0.2 : 0.35, depthTest: this.mode !== 'real', depthWrite: false, side: THREE.DoubleSide, toneMapped: false });
    for (const [l, pieces] of veils) {
      const m = new THREE.Mesh(this.sheet(pieces), this.veilMat);
      m.position.y = face(l);
      if (this.mode === 'real') m.renderOrder = 5;
      group.add(m);
    }
    if (tracks.length) {
      const bars = new THREE.InstancedMesh(this.barGeo, mat, tracks.length);
      const caps = new THREE.InstancedMesh(this.capGeo, mat, tracks.length * 2);
      tracks.forEach((t, i) => {
        const [ax, ay, bx, by, w, l] = t;
        const y = face(l);
        const len = Math.hypot(bx - ax, by - ay);
        Q.setFromAxisAngle(up, -Math.atan2(by - ay, bx - ax));
        M.compose(new THREE.Vector3((ax + bx) / 2, y, (ay + by) / 2), Q, new THREE.Vector3(Math.max(len, 1e-4), thick, w));
        bars.setMatrixAt(i, M);
        M.compose(new THREE.Vector3(ax, y, ay), Q, new THREE.Vector3(w, thick, w));
        caps.setMatrixAt(2 * i, M);
        M.compose(new THREE.Vector3(bx, y, by), Q, new THREE.Vector3(w, thick, w));
        caps.setMatrixAt(2 * i + 1, M);
      });
      bars.userData.shared = caps.userData.shared = true;
      bars.renderOrder = caps.renderOrder = 6;
      group.add(bars, caps);
    }
    // A via: a ring on each face it reaches, the hole dark in it.
    const ring = new THREE.RingGeometry(0.5, 1, 28).rotateX(-Math.PI / 2);
    const disc = new THREE.CircleGeometry(1, 20).rotateX(-Math.PI / 2);
    for (const v of vias) {
      const faces = v.length < 7 ? [0, n - 1] : [v[5], v[6]];
      for (const l of faces) {
        const y = face(l) + (l === n - 1 ? -1 : 1) * thick / 2;
        const r = new THREE.Mesh(ring, mat);
        r.scale.set(v[2] / 2, 1, v[2] / 2);
        r.position.set(v[0], y, v[1]);
        r.renderOrder = 7;
        const h = new THREE.Mesh(disc, hole);
        h.scale.set(v[3] / 2, 1, v[3] / 2);
        h.position.set(v[0], y, v[1]);
        h.renderOrder = 8;
        r.userData.shared = h.userData.shared = true;
        group.add(r, h);
      }
    }
    // A pad in its own outline, on the face of its part (both faces for one through the board).
    const shapes = new Map();
    const at = new THREE.Vector3();
    for (const [it, p] of pads) {
      const [px, py, hx, hy, r, prot, , kind, , drill] = p;
      const k = `${hx},${hy},${r}`;
      if (!shapes.has(k)) shapes.set(k, new THREE.ShapeGeometry(roundedRect(hx, hy, r), 6).rotateX(Math.PI / 2));
      at.set(px, 0, py).applyEuler(it.group.rotation).add(it.group.position);
      const faces = kind === 1 ? [0, n - 1] : [it.part.back ? n - 1 : 0];
      for (const l of faces) {
        const y = face(l) + (l === n - 1 ? -1 : 1) * thick / 2;
        const m = new THREE.Mesh(shapes.get(k), mat);
        m.position.set(at.x, y, at.z);
        m.rotation.y = it.group.rotation.y + rad(prot);
        m.renderOrder = 7;
        m.userData.shared = true;
        group.add(m);
        if (drill > 0) {
          const h = new THREE.Mesh(disc, hole);
          h.scale.set(drill / 2, 1, drill / 2);
          h.position.set(at.x, y, at.z);
          h.renderOrder = 8;
          h.userData.shared = true;
          group.add(h);
        }
      }
    }
    group.userData.dispose = [ring, disc, ...shapes.values()];
    this.root.add(group);
    this.glow = group;
    this.glowMat = mat;
  }

  // Every picture: the lit copper beats between warm copper and pale gold.
  twinkle() {
    if (!this.glow) return;
    const k = 0.5 + 0.5 * Math.sin((performance.now() / 1000) * 5);
    this.glowMat.color.setRGB(1, 0.62 + 0.34 * k, 0.22 + 0.6 * k);
    this.veilMat.color.copy(this.glowMat.color);
  }

  rotateSelected(step = 90) {
    const turned = [];
    for (const k of this.selection) {
      const it = this.parts[k];
      if (!it || it.part.locked) continue;
      it.part.rot = (it.part.rot + step) % 360;
      it.group.rotation.y = rad(it.part.rot);
      this.orientLabel(it);
      turned.push(k);
    }
    this.regroup();
    if (!turned.length) return;
    if (this.drag) {
      // Turned while in hand: it is put down when the button is let go.
      this.drag.moved = true;
      this.startPull();
      return;
    }
    this.onMove(turned);
  }
}
