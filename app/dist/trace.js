// SPDX-License-Identifier: Apache-2.0
// Drawing copper by hand in the 3D view, the way a person does it in KiCad: X starts the tool, a
// click on copper starts a track of its net, the track follows the pointer straight and then at
// 45 degrees, a click fixes a corner, V sets a via and goes over to the other side, a click on
// copper of the same net ends it. Delete takes up the track or via under the pointer. What would
// come too near copper of another net shows red and is not laid. The engine checks every change
// again before it is taken.

import * as THREE from 'three';
import { viaOn } from './view.js';

const rad = (d) => (d * Math.PI) / 180;
const GRID = 0.05;

// A point's distance from a segment.
function segDist(px, py, ax, ay, bx, by) {
  const [dx, dy] = [bx - ax, by - ay];
  const u = Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy || 1)));
  return Math.hypot(px - ax - u * dx, py - ay - u * dy);
}

// The distance between two segments (0 where they cross).
function segSeg(a, b, c, d) {
  const cross = (o, p, q) => (p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0]);
  const [d1, d2, d3, d4] = [cross(c, d, a), cross(c, d, b), cross(a, b, c), cross(a, b, d)];
  if (((d1 > 0 && d2 < 0) || (d1 < 0 && d2 > 0)) && ((d3 > 0 && d4 < 0) || (d3 < 0 && d4 > 0))) return 0;
  return Math.min(segDist(a[0], a[1], c[0], c[1], d[0], d[1]), segDist(b[0], b[1], c[0], c[1], d[0], d[1]), segDist(c[0], c[1], a[0], a[1], b[0], b[1]), segDist(d[0], d[1], a[0], a[1], b[0], b[1]));
}

export class Tracer {
  constructor(view) {
    this.view = view;
    this.active = false;
    this.path = null; // { net, width, layer, nodes: [{x, y, layer, via}] }
    this.flip = false;
    this.preview = null;
    this.hover = null;
    this.group = null;
    // Spots of the board that look like what was drawn, as the engine found them; `lit` is the
    // one the pointer is on in the list.
    this.marks = [];
    this.lit = -1;
    // The page is told what to do with a finished drawing, a deletion, and what to say.
    this.onCommit = () => {};
    this.onDelete = () => {};
    this.onSay = () => {};
  }

  get data() {
    return this.view.data;
  }

  set(on) {
    this.active = on;
    this.cancel();
    this.view.canvas.style.cursor = on ? 'crosshair' : '';
    this.onSay(on ? 'Drawing copper: click on a pad, track or via to start a track of its net. <b>V</b> sets a via, <b>/</b> turns the corner the other way, <b>Backspace</b> takes back a corner, a click on the same net ends it, <b>Esc</b> stops. Over a track or via without drawing, <b>Delete</b> takes it up. <b>X</b> leaves the tool.' : '');
  }

  cancel() {
    this.path = null;
    this.preview = null;
    this.drawn();
  }

  // Pads on the board, worked out once per board shown.
  pads() {
    if (this.padsOf === this.data) return this.padList;
    const list = [];
    for (const part of this.data.parts) {
      const [c, sn] = [Math.cos(rad(part.rot)), Math.sin(rad(part.rot))];
      for (const d of part.pads) {
        const [px, py, hx, hy, r, prot, mask, kind, net, drill] = d;
        list.push({ x: part.x + px * c + py * sn, y: part.y - px * sn + py * c, hx, hy, r: Math.min(r, hx, hy), rot: part.rot + prot, mask, kind, net, drill });
      }
    }
    this.padsOf = this.data;
    this.padList = list;
    return list;
  }

  // Signed distance from a pad's edge, negative inside.
  padSdf(p, x, y) {
    if (p.kind === 2) return Math.hypot(x - p.x, y - p.y) - p.drill / 2;
    const [c, s] = [Math.cos(rad(p.rot)), Math.sin(rad(p.rot))];
    const [dx, dy] = [x - p.x, y - p.y];
    const [lx, ly] = [dx * c - dy * s, dx * s + dy * c];
    const qx = Math.abs(lx) - (p.hx - p.r);
    const qy = Math.abs(ly) - (p.hy - p.r);
    return Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - p.r;
  }

  onLayer(p, l) {
    return p.kind === 1 || p.kind === 2 || (p.mask & (1 << l)) !== 0;
  }

  // Track width and clearance of a net, from its class.
  widthOf(net) {
    const k = this.data.net_class?.[net] || 0;
    return k > 0 && this.data.classes?.[k - 1] ? this.data.classes[k - 1].track_width : this.data.rules.track_width;
  }
  clearanceOf(net) {
    const k = this.data.net_class?.[net] || 0;
    return k > 0 && this.data.classes?.[k - 1] ? this.data.classes[k - 1].clearance : this.data.rules.clearance;
  }
  viaOf(net) {
    const k = this.data.net_class?.[net] || 0;
    const c = k > 0 ? this.data.classes?.[k - 1] : null;
    return c?.via_dia || this.data.rules.via_dia;
  }

  // Where the pointer is on a layer, in board millimetres.
  at(e, l) {
    const p = new THREE.Vector3();
    if (!this.view.pick(e).ray.intersectPlane(new THREE.Plane(new THREE.Vector3(0, 1, 0), -this.view.layerY(l)), p)) return null;
    return [p.x, p.z];
  }

  // How far the pointer reaches to take hold of copper: a few pixels, in millimetres at the
  // distance the board is seen from.
  reach() {
    const cam = this.view.camera;
    const h = this.view.canvas.clientHeight || 600;
    const mmPerPx = (2 * cam.position.distanceTo(this.view.controls.target) * Math.tan((cam.fov * Math.PI) / 360)) / h;
    return Math.max(0.05, 8 * mmPerPx);
  }

  // Copper of the board under a point of a layer: a pad, a via, or a track (the nearer end when
  // near one, else the point on it), the nearest within reach.
  copperAt(x, y, l, net = null) {
    const reach = this.reach();
    let best = null;
    const take = (dist, hit) => {
      if (dist <= reach && (net === null || hit.net === net) && (!best || dist < best.dist)) best = { dist, ...hit };
    };
    for (const p of this.pads()) {
      if (p.kind === 2 || !p.net || !this.onLayer(p, l)) continue;
      take(Math.max(0, this.padSdf(p, x, y)), { kind: 'pad', net: p.net, x: p.x, y: p.y, layer: l });
    }
    this.data.vias.forEach((v, i) => viaOn(v, l) && take(Math.max(0, Math.hypot(x - v[0], y - v[1]) - v[2] / 2), { kind: 'via', index: i, net: v[4], x: v[0], y: v[1], layer: l }));
    this.data.tracks.forEach((t, i) => {
      if (t[5] !== l) return;
      const d = segDist(x, y, t[0], t[1], t[2], t[3]) - t[4] / 2;
      const ends = [[t[0], t[1]], [t[2], t[3]]].map((q) => [Math.hypot(x - q[0], y - q[1]), q]).sort((a, b) => a[0] - b[0]);
      let [qx, qy] = ends[0][1];
      if (ends[0][0] > Math.max(reach, t[4])) {
        // The foot of the point on the track.
        const [dx, dy] = [t[2] - t[0], t[3] - t[1]];
        const u = Math.max(0, Math.min(1, ((x - t[0]) * dx + (y - t[1]) * dy) / (dx * dx + dy * dy || 1)));
        [qx, qy] = [t[0] + u * dx, t[1] + u * dy];
      }
      take(Math.max(0, d), { kind: 'track', index: i, net: t[6], x: qx, y: qy, layer: l, width: t[4] });
    });
    return best;
  }

  // The layers that show, the front first.
  layers() {
    const n = this.data.layers.length;
    const out = [];
    for (let l = 0; l < n; l++) if (this.view.layerOn[l] !== false && !this.view.trackMat?.[l]?.userData.hidden) out.push(l);
    return out;
  }

  // What lies under the pointer on any layer that shows.
  hitAny(e) {
    let best = null;
    for (const l of this.layers()) {
      const q = this.at(e, l);
      if (!q) continue;
      const h = this.copperAt(q[0], q[1], l);
      if (h && (!best || h.dist < best.dist)) best = h;
    }
    return best;
  }

  // The corners from a point to the pointer: straight, then at 45 degrees (or the other way
  // round with /).
  posture(a, b) {
    const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    const [ax, ay] = [Math.abs(dx), Math.abs(dy)];
    const d = Math.min(ax, ay);
    const [sx, sy] = [Math.sign(dx), Math.sign(dy)];
    let mid;
    if (this.flip) mid = [a[0] + sx * d, a[1] + sy * d];
    else mid = ax > ay ? [b[0] - sx * d, a[1]] : [a[0], b[1] - sy * d];
    const pts = [a, mid, b].filter((p, i, all) => i === 0 || Math.hypot(p[0] - all[i - 1][0], p[1] - all[i - 1][1]) > 1e-4);
    return pts;
  }

  // Where a track of the path would come too near copper of another net: the first such place,
  // or null.
  blocked(pts, l, net, width) {
    const clr = this.clearanceOf(net);
    const nearer = (other) => Math.max(clr, this.clearanceOf(other));
    for (let i = 1; i < pts.length; i++) {
      const [a, b] = [pts[i - 1], pts[i]];
      for (const t of this.data.tracks) {
        if (t[5] !== l || t[6] === net) continue;
        if (segSeg(a, b, [t[0], t[1]], [t[2], t[3]]) < width / 2 + t[4] / 2 + nearer(t[6]) - 1e-4) return { what: 'a track', net: t[6], x: (t[0] + t[2]) / 2, y: (t[1] + t[3]) / 2 };
      }
      for (const v of this.data.vias) {
        if (v[4] === net || !viaOn(v, l)) continue;
        if (segDist(v[0], v[1], a[0], a[1], b[0], b[1]) < width / 2 + v[2] / 2 + nearer(v[4]) - 1e-4) return { what: 'a via', net: v[4], x: v[0], y: v[1] };
      }
      const len = Math.hypot(b[0] - a[0], b[1] - a[1]);
      const steps = Math.max(1, Math.ceil(len / 0.04));
      for (const p of this.pads()) {
        if (p.net === net && p.net) continue;
        if (!this.onLayer(p, l)) continue;
        const far = Math.max(p.hx, p.hy) + width + 1;
        if (segDist(p.x, p.y, a[0], a[1], b[0], b[1]) > far) continue;
        for (let k = 0; k <= steps; k++) {
          const [x, y] = [a[0] + ((b[0] - a[0]) * k) / steps, a[1] + ((b[1] - a[1]) * k) / steps];
          if (this.padSdf(p, x, y) < width / 2 + nearer(p.net) - 1e-4) return { what: 'a pad', net: p.net, x: p.x, y: p.y };
        }
      }
      for (const e of this.data.edges || []) {
        if (segSeg(a, b, [e[0], e[1]], [e[2], e[3]]) < width / 2 + (this.data.rules.edge_clearance ?? 0.5) - 1e-4) return { what: 'the board edge', net: 0, x: e[0], y: e[1] };
      }
    }
    return null;
  }

  // Whether a via fits at a point: clear of everything of another net on every layer.
  viaBlocked(x, y, net) {
    const dia = this.viaOf(net);
    const clr = this.clearanceOf(net);
    for (const t of this.data.tracks) if (t[6] !== net && segDist(x, y, t[0], t[1], t[2], t[3]) < dia / 2 + t[4] / 2 + clr - 1e-4) return { what: 'a track', net: t[6] };
    for (const v of this.data.vias) if (v[4] !== net && Math.hypot(x - v[0], y - v[1]) < dia / 2 + v[2] / 2 + clr - 1e-4) return { what: 'a via', net: v[4] };
    for (const p of this.pads()) if ((p.net !== net || !p.net) && this.padSdf(p, x, y) < dia / 2 + clr - 1e-4) return { what: 'a pad', net: p.net };
    // Nor close beside a surface pad of its own net, where the pad's paste would run into it. A
    // via with its centre in the pad is meant so.
    for (const p of this.pads()) {
      if (p.kind !== 0 || !net || p.net !== net) continue;
      const d = this.padSdf(p, x, y);
      if (d > 0 && d < dia / 2 + this.viaPadGap(p) - 1e-4) return { what: 'a pad of its own net (its paste would run into the via)', net: 0 };
    }
    return null;
  }

  // The gap a via keeps from a surface pad, as the engine's check has it: more where the vias are
  // open in the solder mask.
  viaPadGap(p) {
    const n = this.data.layers.length;
    const open = this.data.vias_open || [];
    return (p.mask & 1 && open[0]) || (n > 1 && p.mask & (1 << (n - 1)) && open[1]) ? 0.25 : 0.15;
  }

  netName(n) {
    return this.data.nets?.[n] || `net ${n}`;
  }

  // The pointer moved: the track in hand follows it; without one, what is under it lights up.
  move(e) {
    if (!this.active || !this.data) return false;
    if (!this.path) {
      this.hover = this.hitAny(e);
      this.drawn();
      return false;
    }
    const l = this.path.layer;
    const q = this.at(e, l);
    if (!q) return false;
    let end = [Math.round(q[0] / GRID) * GRID, Math.round(q[1] / GRID) * GRID];
    // Copper of the same net close by pulls the end onto it.
    const last = this.path.nodes[this.path.nodes.length - 1];
    let target = this.copperAt(q[0], q[1], l, this.path.net);
    // The copper the track starts from is not where it ends.
    if (target && Math.hypot(target.x - last.x, target.y - last.y) < 1e-3) target = null;
    if (target) end = [target.x, target.y];
    const pts = this.posture([last.x, last.y], end);
    const bad = this.blocked(pts, l, this.path.net, this.path.width);
    this.preview = { pts, bad, target };
    this.drawn();
    return true;
  }

  down(e) {
    if (!this.active || !this.data || e.button !== 0) return false;
    if (!this.path) {
      const h = this.hitAny(e);
      if (!h) {
        this.onSay('Start on copper: a pad, a track or a via. Its net is the track’s net.', true);
        return true;
      }
      this.path = { net: h.net, layer: h.layer, width: h.kind === 'track' ? h.width : this.widthOf(h.net), nodes: [{ x: h.x, y: h.y, layer: h.layer, via: false }] };
      this.onSay(`Drawing <b>${this.netName(h.net)}</b> on ${this.data.layers[h.layer]}, ${this.path.width} mm wide.`);
      this.move(e);
      return true;
    }
    const pv = this.preview;
    if (!pv) return true;
    if (pv.bad) {
      this.onSay(`Too near ${pv.bad.what}${pv.bad.net ? ` of ${this.netName(pv.bad.net)}` : ''}: not laid.`, true);
      return true;
    }
    for (const p of pv.pts.slice(1)) this.path.nodes.push({ x: p[0], y: p[1], layer: this.path.layer, via: false });
    if (pv.target && this.path.nodes.length > 1) this.finish();
    else this.drawn();
    return true;
  }

  key(e) {
    if (!this.active) return false;
    const k = e.key;
    if (k === 'Escape') {
      if (this.path) this.cancel();
      else this.set(false);
      return true;
    }
    if (!this.path) {
      if ((k === 'Delete' || k === 'Backspace') && this.hover && (this.hover.kind === 'track' || this.hover.kind === 'via')) {
        this.onDelete([`${this.hover.kind === 'track' ? 't' : 'v'}${this.hover.index}`], this.hover);
        this.hover = null;
        return true;
      }
      return false;
    }
    if (k === '/') {
      this.flip = !this.flip;
      this.drawn();
      return true;
    }
    if (k === 'Backspace') {
      const n = this.path.nodes;
      if (n.length <= 1) this.cancel();
      else {
        const gone = n.pop();
        if (gone.via) this.path.layer = n[n.length - 1].layer;
        this.drawn();
      }
      return true;
    }
    if (k === 'Enter') {
      this.finish();
      return true;
    }
    if (k === 'v' || k === 'V') {
      const last = this.path.nodes[this.path.nodes.length - 1];
      const bad = this.viaBlocked(last.x, last.y, this.path.net);
      if (bad) {
        this.onSay(`No room for a via here: too near ${bad.what}${bad.net ? ` of ${this.netName(bad.net)}` : ''}.`, true);
        return true;
      }
      const n = this.data.layers.length;
      const to = this.path.layer === 0 ? n - 1 : 0;
      last.via = true;
      this.path.layer = to;
      this.path.nodes.push({ x: last.x, y: last.y, layer: to, via: false });
      this.onSay(`A via: on to ${this.data.layers[to]}.`);
      this.drawn();
      return true;
    }
    return false;
  }

  // The track in hand as the engine takes it: a track per run on one layer, and the vias.
  finish() {
    const p = this.path;
    if (!p) return;
    const tracks = [];
    const vias = [];
    let run = [p.nodes[0]];
    const flush = () => {
      if (run.length >= 2) tracks.push([run[0].layer, p.width, p.net, run.map((q) => [round(q.x), round(q.y)])]);
    };
    for (let i = 1; i < p.nodes.length; i++) {
      const q = p.nodes[i];
      if (q.layer !== run[0].layer) {
        flush();
        run = [q];
      } else run.push(q);
    }
    flush();
    for (const q of p.nodes) if (q.via) vias.push([round(q.x), round(q.y), p.net]);
    this.cancel();
    if (tracks.length || vias.length) this.onCommit({ tracks, vias, note: `${this.netName(p.net)} drawn by hand` });
  }

  // What the tool shows: the track in hand, its next corners (green, or red where they may not
  // go), its vias, and what is under the pointer.
  drawn() {
    const v = this.view;
    if (this.group) {
      this.group.traverse((o) => {
        o.geometry?.dispose();
        o.material?.dispose();
      });
      v.root.remove(this.group);
      this.group = null;
    }
    if (!this.data) return;
    const group = new THREE.Group();
    const bar = (a, b, l, w, color, opacity = 0.95) => {
      const len = Math.hypot(b[0] - a[0], b[1] - a[1]);
      const geo = new THREE.BoxGeometry(len + w, 0.08, w);
      const m = new THREE.Mesh(geo, new THREE.MeshBasicMaterial({ color, transparent: true, opacity, depthTest: false, toneMapped: false }));
      m.position.set((a[0] + b[0]) / 2, v.layerY(l) + 0.05, (a[1] + b[1]) / 2);
      m.rotation.y = -Math.atan2(b[1] - a[1], b[0] - a[0]);
      m.renderOrder = 9;
      group.add(m);
    };
    const ring = (x, y, l, r, color) => {
      const geo = new THREE.RingGeometry(r * 0.55, r, 32);
      geo.rotateX(-Math.PI / 2);
      const m = new THREE.Mesh(geo, new THREE.MeshBasicMaterial({ color, transparent: true, opacity: 0.95, depthTest: false, toneMapped: false, side: THREE.DoubleSide }));
      m.position.set(x, v.layerY(l) + 0.07, y);
      m.renderOrder = 10;
      group.add(m);
    };
    // The spots like what was drawn: a cyan ring each, the one picked in the list larger.
    this.marks.forEach((m, i) => {
      const l = Math.max(0, this.data.layers.indexOf(m.layer));
      const r = Math.max(0.6, (m.radius || 1) * 0.6) * (i === this.lit ? 1.6 : 1);
      ring(m.x, m.y, l, r, i === this.lit ? 0xffffff : 0x38d9f5);
    });
    if (!this.active) {
      v.root.add(group);
      this.group = group;
      return;
    }
    if (this.path) {
      const n = this.path.nodes;
      for (let i = 1; i < n.length; i++) if (n[i].layer === n[i - 1].layer) bar([n[i - 1].x, n[i - 1].y], [n[i].x, n[i].y], n[i].layer, this.path.width, 0xffe08a);
      for (const q of n) if (q.via) ring(q.x, q.y, 0, this.viaOf(this.path.net) / 2, 0xf2f2f2);
      const pv = this.preview;
      if (pv) {
        for (let i = 1; i < pv.pts.length; i++) bar(pv.pts[i - 1], pv.pts[i], this.path.layer, this.path.width, pv.bad ? 0xff4a3d : 0x6ee7a0, 0.85);
        if (pv.bad) ring(pv.bad.x, pv.bad.y, this.path.layer, 0.5, 0xff4a3d);
        if (pv.target) ring(pv.target.x, pv.target.y, this.path.layer, Math.max(0.35, this.path.width * 1.5), 0x6ee7a0);
      }
    } else if (this.hover) {
      const h = this.hover;
      if (h.kind === 'track') {
        const t = this.data.tracks[h.index];
        bar([t[0], t[1]], [t[2], t[3]], t[5], t[4] * 1.6, 0x35b8ff, 0.7);
      }
      ring(h.x, h.y, h.layer, Math.max(0.3, (h.kind === 'via' ? this.data.vias[h.index][2] / 2 : 0.25) * 1.4), 0x35b8ff);
    }
    v.root.add(group);
    this.group = group;
  }
}

const round = (v) => Math.round(v * 10000) / 10000;
