// SPDX-License-Identifier: Apache-2.0
// The board in 3D. Board x runs right, board y (which grows downwards in the CAD file) runs towards
// the viewer, and the board lies flat with its front side up.

import * as THREE from 'three';
import { OrbitControls } from './vendor/OrbitControls.js';
import { RoomEnvironment } from './vendor/RoomEnvironment.js';
import { VRMLLoader } from './vendor/loaders/VRMLLoader.js';

const T = 1.6; // board thickness, mm
const LAYER_COLORS = [0xffb000, 0xa78bfa, 0x34d399, 0xf472b6, 0x60a5fa, 0x22d3ee];
export const MASKS = {
  green: { mask: 0x0c5a31, trace: 0x1c8a4c, silk: 0xf2f2ea },
  black: { mask: 0x0b0c0e, trace: 0x1d2024, silk: 0xf2f2ea },
  blue: { mask: 0x0c2f6b, trace: 0x1b4fa3, silk: 0xf2f2ea },
  red: { mask: 0x7a1010, trace: 0xa82424, silk: 0xf2f2ea },
  purple: { mask: 0x3a1463, trace: 0x5a2896, silk: 0xf4e6b0 },
  white: { mask: 0xe6e6e0, trace: 0xcfcfc6, silk: 0x1b1b1b },
};

const rad = (d) => (d * Math.PI) / 180;

export function layerColor(l, n) {
  return l === n - 1 && n > 1 ? LAYER_COLORS[5] : LAYER_COLORS[Math.min(l, 4)];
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

// What a part probably is, from its reference: colour, finish and height of the body.
function bodyLook(part, w, d) {
  const p = (part.ref.match(/^[A-Za-z]+/) || [''])[0].toUpperCase();
  const small = Math.min(w, d);
  const smd = !part.through;
  if (/^(H|MH|FID|TP|LOGO|G|REF)$/.test(p) || part.pads.length === 0) return null;
  if (p === 'C') return smd ? { color: 0xb59a6d, h: Math.min(small * 0.6, 1.2), rough: 0.7 } : { color: 0x1a2a4a, h: Math.min(small * 1.1, 11), rough: 0.4, round: true };
  if (p === 'R') return { color: 0x16171a, h: Math.min(small * 0.4, 0.6), rough: 0.6 };
  if (p === 'L' || p === 'FB') return { color: 0x2d2f33, h: Math.min(small * 0.7, 3), rough: 0.8 };
  if (p === 'D' || p === 'LED') return { color: p === 'LED' ? 0xe8e4d8 : 0x141414, h: Math.min(small * 0.6, 1.2), rough: 0.5 };
  if (p === 'Y' || p === 'X' || p === 'XTAL') return { color: 0xc4c7cc, h: Math.min(small * 0.5, 3.5), rough: 0.25, metal: 1 };
  if (/^(J|P|CN|CON|USB|K|RL|PWR|AUX|SW|S|BT)/.test(p)) {
    const h = smd ? Math.min(Math.max(small * 0.6, 1.5), 4) : Math.min(Math.max(small * 0.9, 4), 12);
    return /^(USB|SW|S)/.test(p) ? { color: 0xb9bcc2, h, rough: 0.3, metal: 1 } : { color: 0x232427, h, rough: 0.55 };
  }
  return { color: 0x121316, h: Math.min(Math.max(small * 0.22, 0.8), 2.6), rough: 0.45 };
}

export class BoardView {
  constructor(canvas) {
    this.canvas = canvas;
    this.renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true });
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
    this.showAir = true;
    this.layerOn = [];
    this.parts = [];
    this.selected = -1;
    // Reads a footprint's 3D model as VRML text; set by the app, absent in the browser demo.
    this.readModel = null;
    this.models = new Map();
    this.showModels = true;
    this.onSelect = () => {};
    this.onMove = () => {};
    this.editable = true;
    this.ray = new THREE.Raycaster();
    this.drag = null;
    canvas.addEventListener('pointerdown', (e) => this.pointerDown(e));
    canvas.addEventListener('pointermove', (e) => this.pointerMove(e));
    window.addEventListener('pointerup', (e) => this.pointerUp(e));
    new ResizeObserver(() => this.resize()).observe(canvas.parentElement);
    this.resize();
    const tick = () => {
      this.controls.update();
      if (this.conflicts) this.conflicts.material.opacity = 0.55 + 0.4 * Math.sin(performance.now() / 140);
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

  // Height of a copper layer: the real stack-up, or pulled apart in the layers view.
  layerY(l) {
    const n = this.data.layers.length;
    const f = n > 1 ? l / (n - 1) : 0;
    if (this.mode === 'layers') return T + (n - 1) * this.spread * (0.5 - f) - T / 2;
    return T * (1 - f);
  }

  setScene(data, keepCamera = false) {
    this.data = data;
    const n = data.layers.length;
    if (this.layerOn.length !== n) this.layerOn = new Array(n).fill(true);
    const [x0, y0, x1, y1] = data.bbox;
    this.center = new THREE.Vector3((x0 + x1) / 2, T / 2, (y0 + y1) / 2);
    this.size = Math.max(x1 - x0, y1 - y0, 10);
    this.spread = Math.max(this.size * 0.06, 3);
    this.build();
    if (!keepCamera) this.frame();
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
    this.controls.target.copy(this.center);
    this.camera.position.set(this.center.x, (fromBelow ? -1 : 1) * d * 0.82, this.center.z + d * 0.58);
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
    this.root.clear();
    const data = this.data;
    const look = MASKS[this.maskName];
    const real = this.mode === 'real';
    const n = data.layers.length;

    // Substrate with its solder mask.
    let ls = loops(data.edges);
    const [x0, y0, x1, y1] = data.bbox;
    if (!ls.length) ls = [[[x0, y0], [x1, y0], [x1, y1], [x0, y1]]];
    ls.sort((a, b) => area(b) - area(a));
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
    this.board = new THREE.Mesh(geo, [maskMat, edgeMat]);
    this.board.receiveShadow = real;
    this.board.visible = data.outline || real;
    this.root.add(this.board);
    if (!data.outline) {
      // No outline yet: only a faint table to stand on.
      maskMat.transparent = true;
      maskMat.opacity = 0.18;
      maskMat.depthWrite = false;
      edgeMat.transparent = true;
      edgeMat.opacity = 0.18;
    }

    // Copper: one instanced mesh of bars and one of round joints per layer.
    this.trackMat = [];
    this.trackMesh = [];
    this.capMesh = [];
    for (let l = 0; l < n; l++) {
      const outer = l === 0 || l === n - 1;
      const mat = real
        ? new THREE.MeshPhysicalMaterial({ color: look.trace, roughness: 0.34, clearcoat: 0.7, clearcoatRoughness: 0.22 })
        : new THREE.MeshBasicMaterial({ color: layerColor(l, n) });
      this.trackMat.push(mat);
      this.trackMesh.push(null);
      this.capMesh.push(null);
      mat.userData.hidden = real && !outer;
    }
    this.viaMat = real
      ? new THREE.MeshStandardMaterial({ color: 0xd8b452, metalness: 1, roughness: 0.32 })
      : new THREE.MeshBasicMaterial({ color: 0xe5e7eb });
    this.holeMat = new THREE.MeshBasicMaterial({ color: 0x06070a });
    this.copper = new THREE.Group();
    this.viaMesh = null;
    this.root.add(this.copper);
    this.setCopper(data.tracks, data.vias);

    // Parts: pads, a body and the silkscreen frame, moving together.
    const gold = new THREE.MeshStandardMaterial({ color: 0xdcb859, metalness: 1, roughness: 0.3, side: THREE.DoubleSide });
    const silk = new THREE.LineBasicMaterial({ color: real ? look.silk : 0x5b6b8c, transparent: true, opacity: real ? 0.9 : 0.5 });
    const padGeo = new Map();
    this.parts = [];
    this.partGroup = new THREE.Group();
    this.root.add(this.partGroup);
    data.parts.forEach((part, index) => {
      const g = new THREE.Group();
      g.userData.index = index;
      g.position.set(part.x, 0, part.y);
      g.rotation.y = rad(part.rot);
      for (const p of part.pads) {
        const [px, py, hx, hy, r, prot, mask, kind, , drill] = p;
        if (kind === 2) {
          const hole = new THREE.Mesh(new THREE.CylinderGeometry(hx, hx, T + 0.02, 20), this.holeMat);
          hole.position.set(px, T / 2, py);
          g.add(hole);
          continue;
        }
        const k = `${hx},${hy},${r}`;
        if (!padGeo.has(k)) {
          const pg = new THREE.ShapeGeometry(roundedRect(hx, hy, r), 6);
          pg.rotateX(Math.PI / 2);
          padGeo.set(k, pg);
        }
        for (let l = 0; l < n; l++) {
          if (!(mask & (1 << l))) continue;
          if (real && l !== 0 && l !== n - 1) continue;
          const m = new THREE.Mesh(padGeo.get(k), gold);
          const y = this.layerY(l) + (l === 0 ? 0.045 : l === n - 1 ? -0.045 : 0);
          m.position.set(px, y, py);
          m.rotation.y = rad(prot);
          g.add(m);
        }
        if (drill > 0) {
          const top = this.layerY(0);
          const bot = this.layerY(n - 1);
          const hole = new THREE.Mesh(new THREE.CylinderGeometry(drill / 2, drill / 2, top - bot + 0.12, 16), this.holeMat);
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
      g.add(frame);
      const lookB = bodyLook(part, w, d);
      let body = null;
      if (lookB && w > 0.3 && d > 0.3) {
        const inset = Math.min(0.25, w * 0.15, d * 0.15);
        const bw = w - 2 * inset;
        const bd = d - 2 * inset;
        const bgeo = lookB.round ? new THREE.CylinderGeometry(Math.min(bw, bd) / 2, Math.min(bw, bd) / 2, lookB.h, 28) : new THREE.BoxGeometry(bw, lookB.h, bd);
        const bm = new THREE.MeshStandardMaterial({
          color: lookB.color,
          roughness: lookB.rough,
          metalness: lookB.metal || 0,
          transparent: true,
          opacity: real ? 1 : 0.05,
          depthWrite: real,
        });
        body = new THREE.Mesh(bgeo, bm);
        body.position.set((bx0 + bx1) / 2, yFace + side * (lookB.h / 2 + 0.06), (by0 + by1) / 2);
        body.castShadow = real;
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
      const item = { group: g, body, hit, frame, part, model: null };
      this.parts.push(item);
      if (real && part.model && this.readModel && this.showModels) this.addModel(item, yFace, part.back);
    });
    this.markParts();

    // Missing connections and overlapping copper.
    this.air = new THREE.LineSegments(new THREE.BufferGeometry(), new THREE.LineBasicMaterial({ color: 0xff4d8d, transparent: true, opacity: 0.85 }));
    this.root.add(this.air);
    this.setAirwires(data.airwires || []);
    this.conflicts = new THREE.Points(
      new THREE.BufferGeometry(),
      new THREE.PointsMaterial({ color: 0xff2a2a, size: this.size * 0.012, transparent: true, depthTest: false, blending: THREE.AdditiveBlending }),
    );
    this.root.add(this.conflicts);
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
    seat.visible = this.showParts;
    item.group.add(seat);
    item.model = seat;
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
    const thick = real ? 0.045 : 0.06;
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
    }
    if (!this.viaMesh || this.viaMesh.instanceMatrix.count < vias.length) {
      if (this.viaMesh) this.copper.remove(this.viaMesh, this.viaHole);
      this.viaMesh = this.instanced(this.viaGeo, this.viaMat, vias.length);
      this.viaHole = this.instanced(this.viaGeo, this.holeMat, vias.length);
    }
    const top = this.layerY(0);
    const bot = this.layerY(n - 1);
    Q.identity();
    vias.forEach((v, i) => {
      M.compose(new THREE.Vector3(v[0], (top + bot) / 2, v[1]), Q, new THREE.Vector3(v[2], top - bot + 0.1, v[2]));
      this.viaMesh.setMatrixAt(i, M);
      M.compose(new THREE.Vector3(v[0], (top + bot) / 2, v[1]), Q, new THREE.Vector3(v[3], top - bot + 0.13, v[3]));
      this.viaHole.setMatrixAt(i, M);
    });
    this.viaMesh.count = this.viaHole.count = vias.length;
    this.viaMesh.instanceMatrix.needsUpdate = this.viaHole.instanceMatrix.needsUpdate = true;
  }

  setPositions(pos) {
    pos.forEach((p, i) => {
      const it = this.parts[i];
      if (!it) return;
      it.group.position.set(p[0], 0, p[1]);
      it.group.rotation.y = rad(p[2]);
      Object.assign(it.part, { x: p[0], y: p[1], rot: p[2] });
    });
  }

  setAirwires(lines) {
    if (!this.air) return;
    const y = this.layerY(0) + 0.6;
    const pts = [];
    for (const l of lines) pts.push(l[0], y, l[1], l[2], y, l[3]);
    this.air.geometry.dispose();
    this.air.geometry = new THREE.BufferGeometry();
    this.air.geometry.setAttribute('position', new THREE.Float32BufferAttribute(pts, 3));
    this.air.visible = this.showAir;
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
      });
    else if (option === 'showAir') this.air.visible = value;
    else if (option === 'layerOn') this.setCopper(this.data.tracks, this.data.vias);
    else this.build();
  }

  markParts() {
    this.parts.forEach((it, i) => {
      if (!it.body) return;
      const m = it.body.material;
      const chosen = i === this.selected;
      m.emissive.setHex(chosen ? 0x1d6fa8 : it.part.locked ? 0x4a3500 : 0x000000);
      m.emissiveIntensity = chosen ? 0.9 : 0.6;
      if (it.model) {
        // A part drawn from its library model shows its box only as the selection glow.
        it.body.visible = chosen && this.showParts;
        m.opacity = 0.4;
        m.depthWrite = false;
      }
    });
  }

  select(index) {
    this.selected = index;
    this.markParts();
    this.onSelect(index);
  }

  pick(e) {
    const r = this.canvas.getBoundingClientRect();
    const p = new THREE.Vector2(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1);
    this.ray.setFromCamera(p, this.camera);
    return this.ray;
  }

  pointerDown(e) {
    if (!this.data || e.button !== 0) return;
    const ray = this.pick(e);
    const hits = ray.intersectObjects(this.parts.flatMap((p) => (p.body && p.body.visible ? [p.body, p.hit] : [p.hit])), false);
    this.down = { x: e.clientX, y: e.clientY, index: hits.length ? hits[0].object.userData.index : -1 };
    const i = this.down.index;
    if (this.editable && i >= 0 && i === this.selected && !this.parts[i].part.locked) {
      // Dragging the selected part moves it; anything else turns the view.
      const plane = new THREE.Plane(new THREE.Vector3(0, 1, 0), -T);
      const at = new THREE.Vector3();
      ray.ray.intersectPlane(plane, at);
      const g = this.parts[i].group;
      this.drag = { index: i, plane, dx: g.position.x - at.x, dz: g.position.z - at.z, moved: false };
      this.controls.enabled = false;
    }
  }

  pointerMove(e) {
    if (!this.drag) return;
    const at = new THREE.Vector3();
    if (!this.pick(e).ray.intersectPlane(this.drag.plane, at)) return;
    const step = e.shiftKey ? 0.1 : 0.5;
    const g = this.parts[this.drag.index].group;
    g.position.x = Math.round((at.x + this.drag.dx) / step) * step;
    g.position.z = Math.round((at.z + this.drag.dz) / step) * step;
    this.drag.moved = true;
  }

  pointerUp(e) {
    if (this.drag) {
      const it = this.parts[this.drag.index];
      this.controls.enabled = true;
      if (this.drag.moved) {
        it.part.x = it.group.position.x;
        it.part.y = it.group.position.z;
        this.onMove(this.drag.index);
      }
      this.drag = null;
      this.down = null;
      return;
    }
    if (this.down) {
      const d = this.down;
      this.down = null;
      // A click selects; a drag only turned the view.
      if (Math.hypot(e.clientX - d.x, e.clientY - d.y) < 5 && d.index !== this.selected) this.select(d.index);
    }
  }

  rotateSelected() {
    const it = this.parts[this.selected];
    if (!it || it.part.locked) return;
    it.part.rot = (it.part.rot + 90) % 360;
    it.group.rotation.y = rad(it.part.rot);
    this.onMove(this.selected);
  }
}
