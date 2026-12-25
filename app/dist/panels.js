// SPDX-License-Identifier: Apache-2.0
// The board flat, in panels: first the placement (parts only, to be dragged about), then what is
// still unrouted, then one panel per copper layer.

import { classColours, cssOf, rimOf, shown } from './classes.js';
import { came, filled, joined } from './pours.js';
import { layerColor, viaOn } from './view.js';
import { pullOf, pullLines, pullHeat, guidesOf, snapTo } from './pull.js';
import { fly } from './fly.js';
import { groupLayout, groupCss, outlineBox, edgeArrowOf, EDGE_CSS, EDGE_MISS_CSS } from './groups.js';
import { PICK, PICK_SHADE, PICK_GROW, PICK_LINE, PICK_DASH, PICK_ROUND, LOCK, LOCK_GROW, LOCK_LINE, LOCK_DASH, LOCK_ROUND, roundPath } from './mark.js';

const rad = (d) => (d * Math.PI) / 180;
const DARK = '#0b0e14';
const hex = (c) => `#${c.toString(16).padStart(6, '0')}`;

// The board outline as closed rings, chained from its segments end to end; cut-outs come out as
// rings of their own. Null when the segments do not close.
function outlinePath(edges) {
  const key = (x, y) => `${Math.round(x * 1000)},${Math.round(y * 1000)}`;
  const at = new Map();
  edges.forEach((e, i) => {
    for (const k of [key(e[0], e[1]), key(e[2], e[3])]) {
      if (!at.has(k)) at.set(k, []);
      at.get(k).push(i);
    }
  });
  const used = new Array(edges.length).fill(false);
  const path = new Path2D();
  let rings = 0;
  for (let start = 0; start < edges.length; start++) {
    if (used[start]) continue;
    used[start] = true;
    const first = key(edges[start][0], edges[start][1]);
    const pts = [[edges[start][0], edges[start][1]]];
    let [x, y] = [edges[start][2], edges[start][3]];
    let closed = false;
    for (let guard = 0; guard <= edges.length; guard++) {
      pts.push([x, y]);
      if (key(x, y) === first) {
        closed = true;
        break;
      }
      const next = (at.get(key(x, y)) || []).find((i) => !used[i]);
      if (next === undefined) break;
      used[next] = true;
      const e = edges[next];
      [x, y] = key(e[0], e[1]) === key(x, y) ? [e[2], e[3]] : [e[0], e[1]];
    }
    if (!closed || pts.length < 4) continue;
    pts.forEach((q, i) => (i ? path.lineTo(q[0], q[1]) : path.moveTo(q[0], q[1])));
    path.closePath();
    rings++;
  }
  return rings ? path : null;
}

export class LayerPanels {
  constructor(root) {
    this.root = root;
    this.panels = [];
    this.conflicts = [];
    this.selection = new Set();
    // What a search found, drawn in its own colour until cleared.
    this.found = new Set();
    this.foundNets = new Set();
    this.editable = true;
    this.open = null; // open links counted by a run in progress
    this.onPick = () => {};
    this.onLock = () => {};
    this.onHover = () => {};
    this.onMoved = () => {};
    this.onSnap = () => {};
    this.onNet = () => {};
    this.onDrag = () => {};
    this.net = null;
    // Net classes and component classes in their colours; `classOnly` names the one class to show.
    this.showClasses = true;
    this.classOnly = null;
    // One panel drawn over the whole area (its ⤢ button), or null for all side by side.
    this.big = null;
    // Where every panel looks: the board point in the middle and how much closer than the whole
    // board; null shows the whole board. All panels look at the same place.
    this.cam = null;
    this.space = false;
    this.coords = document.createElement('div');
    this.coords.className = 'pcoords';
    root.append(this.coords);
    window.addEventListener('keydown', (e) => {
      if (this.root.offsetParent === null || !this.data || e.metaKey || e.ctrlKey || e.altKey || e.target.matches?.('input:not([type=checkbox]):not([type=range]), select, textarea')) return;
      if (e.key === ' ') {
        // Space held: the pointer pans, as in drawing programs.
        if (!this.space) this.cursor('grab');
        this.space = true;
        e.preventDefault();
      } else if (e.key === 'f' || e.key === 'F' || e.key === 'Home') {
        e.preventDefault();
        this.fit();
      } else if ((e.key === 'PageDown' || e.key === 'PageUp') && this.big !== null) {
        // One panel over the whole area: the next or the one before, round.
        e.preventDefault();
        const n = this.panels.length;
        this.big = (this.big + (e.key === 'PageDown' ? 1 : n - 1)) % n;
        this.enlarge(-1);
      } else if (e.key === '+' || e.key === '=') this.zoomBy(1.4);
      else if (e.key === '-' || e.key === '_') this.zoomBy(1 / 1.4);
      else {
        const step = e.shiftKey ? 12 : 48;
        const by = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[e.key];
        if (by) {
          e.preventDefault();
          this.panBy(this.panels[this.big ?? 0], by[0], by[1]);
        }
      }
    });
    window.addEventListener('keyup', (e) => {
      if (e.key === ' ' && this.space) {
        this.space = false;
        this.cursor('');
      }
    });
    window.addEventListener('keydown', (e) => {
      if (e.key === 'Escape' && !this.drag && this.big !== null && this.root.offsetParent !== null && !e.target.matches?.('input, select, textarea')) this.enlarge(this.big);
    });
    new ResizeObserver(() => this.layout()).observe(root);
    window.addEventListener('pointerup', (e) => this.pointerUp(e));
  }

  setScene(data) {
    // Another board, or the same grown or shrunk: seen whole again.
    const box = JSON.stringify(data.bbox);
    if (box !== this.boxKey) this.cam = null;
    this.boxKey = box;
    this.data = data;
    came(data);
    this.cls = classColours(data);
    this.open = null;
    this.board = outlinePath(data.edges || []);
    this.milled = data.mill && data.mill.length ? outlinePath(data.mill) : null;
    const wanted = data.layers.length + 3;
    if (this.panels.length !== wanted) {
      this.root.innerHTML = '';
      this.root.append(this.coords);
      const make = (kind, layer, name) => {
        const box = document.createElement('div');
        box.className = 'panel';
        const label = document.createElement('div');
        label.className = 'plabel';
        const canvas = document.createElement('canvas');
        const big = document.createElement('button');
        big.className = 'pbig';
        big.textContent = '⤢';
        big.title = 'This panel over the whole area; PgUp and PgDn go to the others, again (or Esc) for all of them';
        big.addEventListener('click', () => this.enlarge(this.panels.findIndex((q) => q.box === box)));
        box.append(label, canvas, big);
        this.steer(canvas, () => this.panels.find((q) => q.box === box));
        this.root.append(box);
        return { kind, layer, name, box, label, canvas, t: null };
      };
      this.big = null;
      this.panels = [make('place', -1, 'Placement'), make('open', -1, 'Unrouted'), make('silk', -1, 'Silkscreen'), ...data.layers.map((name, l) => make('layer', l, name))];
      for (const p of this.panels.filter((q) => q.kind === 'layer'))
        p.canvas.addEventListener('click', (e) => {
          // The end of a pan is no click.
          if (this.panned) return void (this.panned = false);
          this.pickTrack(e, p);
        });
      const c = this.panels[0].canvas;
      c.addEventListener('pointerdown', (e) => this.pointerDown(e));
      c.addEventListener('pointermove', (e) => this.pointerMove(e));
      c.addEventListener('dblclick', (e) => {
        const i = this.partAt(e);
        if (i >= 0 && this.editable) this.onLock(i);
      });
    }
    this.layout();
  }

  setCopper(tracks, vias) {
    if (!this.data) return;
    this.data.tracks = tracks;
    this.data.vias = vias;
    this.draw();
  }

  setPositions(pos) {
    if (!this.data) return;
    pos.forEach((p, i) => this.data.parts[i] && Object.assign(this.data.parts[i], { x: p[0], y: p[1], rot: p[2] }));
    this.draw();
  }

  setConflicts(points) {
    this.conflicts = points || [];
    this.draw();
  }

  setFound(parts, nets) {
    this.found = new Set(parts);
    this.foundNets = new Set(nets);
    this.draw();
  }

  setSelection(selection) {
    this.selection = selection;
    this.draw();
  }

  setRoles(roles) {
    this.roles = roles;
    this.draw();
  }

  // Links still open according to the run in progress; the lines themselves come when it is done.
  setOpen(n) {
    this.open = n;
    this.draw(1);
  }

  // All panels in one picture, as a PNG data URL.
  snapshot() {
    this.draw();
    const r = this.root.getBoundingClientRect();
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const out = document.createElement('canvas');
    out.width = Math.round(r.width * dpr);
    out.height = Math.round(r.height * dpr);
    const g = out.getContext('2d');
    g.fillStyle = '#0b0e14';
    g.fillRect(0, 0, out.width, out.height);
    g.font = `${13 * dpr}px system-ui, sans-serif`;
    for (const p of this.panels) {
      const b = p.box.getBoundingClientRect();
      const [x, y] = [(b.left - r.left) * dpr, (b.top - r.top) * dpr];
      g.fillStyle = '#0d111a';
      g.fillRect(x, y, b.width * dpr, b.height * dpr);
      g.drawImage(p.canvas, x, y, b.width * dpr, b.height * dpr);
      g.fillStyle = '#c9d2e3';
      g.fillText(p.label.textContent, x + 8 * dpr, y + 18 * dpr);
    }
    return out.toDataURL('image/png');
  }

  // One panel over the whole area, or back to all of them.
  enlarge(index) {
    // -1: keep `big` as it was set, only show it.
    if (index !== -1) this.big = this.big === index ? null : index;
    this.panels.forEach((p, i) => {
      p.box.style.display = this.big === null || this.big === i ? '' : 'none';
      p.box.querySelector('.pbig').textContent = this.big === i ? '⤡' : '⤢';
    });
    this.layout();
  }

  // As many columns as make the panels closest to the board's own shape.
  layout() {
    if (!this.data || !this.panels.length) return;
    if (this.big !== null) {
      this.root.style.gridTemplateColumns = '1fr';
      this.root.style.gridTemplateRows = '1fr';
      requestAnimationFrame(() => this.draw());
      return;
    }
    const n = this.panels.length;
    const r = this.root.getBoundingClientRect();
    if (r.width < 10 || r.height < 10) return;
    const [x0, y0, x1, y1] = this.data.bbox;
    const aspect = (x1 - x0) / Math.max(y1 - y0, 1);
    let best = { cols: 1, scale: 0 };
    for (let cols = 1; cols <= n; cols++) {
      const rows = Math.ceil(n / cols);
      const scale = Math.min(r.width / cols / aspect, (r.height - 8) / rows);
      if (scale > best.scale) best = { cols, scale };
    }
    this.root.style.gridTemplateColumns = `repeat(${best.cols}, 1fr)`;
    this.root.style.gridTemplateRows = `repeat(${Math.ceil(n / best.cols)}, 1fr)`;
    requestAnimationFrame(() => this.draw());
  }

  // A part's corner or pad in board coordinates.
  abs(part, x, y) {
    const [c, sn] = [Math.cos(rad(part.rot)), Math.sin(rad(part.rot))];
    return [part.x + x * c + y * sn, part.y - x * sn + y * c];
  }

  outline(g, part) {
    const [bx0, by0, bx1, by1] = part.body;
    g.beginPath();
    [[bx0, by0], [bx1, by0], [bx1, by1], [bx0, by1]].forEach(([x, y], i) => {
      const q = this.abs(part, x, y);
      i ? g.lineTo(q[0], q[1]) : g.moveTo(q[0], q[1]);
    });
    g.closePath();
  }

  // The corners of a frame `m` outside a part.
  around(part, m) {
    const [bx0, by0, bx1, by1] = part.body;
    return [[bx0 - m, by0 - m], [bx1 + m, by0 - m], [bx1 + m, by1 + m], [bx0 - m, by1 + m]].map(([x, y]) => this.abs(part, x, y));
  }

  // A picked part: the red dashed frame with round corners, the inside shaded (mark.js).
  pickMark(g, part) {
    roundPath(g, this.around(part, PICK_GROW), PICK_ROUND);
    g.fillStyle = PICK_SHADE;
    g.fill();
    g.setLineDash(PICK_DASH);
    g.strokeStyle = PICK;
    g.lineWidth = PICK_LINE;
    g.stroke();
    g.setLineDash([]);
  }

  // Whether a net's class is to be seen now.
  classed(net) {
    return this.showClasses && this.cls.net[net] != null && shown(this.classOnly, this.cls.name[net]);
  }

  // A part with a component class stands on a tile of the class's colour; one with a foot in
  // two classes on a tile of two stripes.
  tile(g, part, index, alpha) {
    const kinds = this.showClasses ? part.classes || [] : [];
    const [bx0, by0, bx1, by1] = part.body;
    const grow = 0.3;
    const w = (bx1 - bx0 + 2 * grow) / (kinds.length || 1);
    kinds.forEach((name, k) => {
      if (!shown(this.classOnly, name)) return;
      const [x0, x1] = [bx0 - grow + k * w, bx0 - grow + (k + 1) * w];
      g.beginPath();
      [[x0, by0 - grow], [x1, by0 - grow], [x1, by1 + grow], [x0, by1 + grow]].forEach(([x, y], i) => {
        const q = this.abs(part, x, y);
        i ? g.lineTo(q[0], q[1]) : g.moveTo(q[0], q[1]);
      });
      g.closePath();
      g.fillStyle = cssOf(this.cls.part[index][k], alpha);
      g.fill();
      g.strokeStyle = cssOf(this.cls.part[index][k], 0.9);
      g.lineWidth = 0.08;
      g.stroke();
    });
  }

  pads(g, part, bit, fill, rims = false) {
    for (const d of part.pads) {
      const [px, py, hx, hy, r, prot, mask, kind, net, drill] = d;
      if (bit && !(mask & bit)) continue;
      const q = this.abs(part, px, py);
      g.save();
      g.translate(q[0], q[1]);
      g.rotate(-rad(part.rot + prot));
      g.fillStyle = kind === 2 ? '#1c2230' : fill;
      g.beginPath();
      g.roundRect(-hx, -hy, 2 * hx, 2 * hy, Math.min(r, hx, hy));
      if (rims && kind !== 2 && this.classed(net)) {
        // A pad of a net with a class wears a rim of the class's colour.
        const rim = Math.max(rimOf(2 * Math.min(hx, hy)), this.rimLeast || 0);
        g.strokeStyle = cssOf(this.cls.net[net]);
        g.lineWidth = 3.2 * rim;
        g.stroke();
        g.strokeStyle = DARK;
        g.lineWidth = 1.6 * rim;
        g.stroke();
      }
      g.fill();
      if (drill > 0 && kind !== 2) {
        g.fillStyle = '#0b0e14';
        g.beginPath();
        g.arc(0, 0, drill / 2, 0, Math.PI * 2);
        g.fill();
      }
      g.restore();
    }
  }

  // Reference (and part number, when it fits) inside the outline, never upside down.
  text(g, part, s, dpr, strong) {
    const [bx0, by0, bx1, by1] = part.body;
    const [bw, bd] = [bx1 - bx0, by1 - by0];
    const upright = bd > bw * 1.15;
    const [long, short] = upright ? [bd, bw] : [bw, bd];
    const size = (text, share) => Math.min(short * share, (long * 0.88) / (text.length * 0.62), 2.2);
    let mpn = part.mpn || '';
    if (mpn && size(mpn, 0.24) * s < 6 * dpr) mpn = '';
    const fs = size(part.ref || '', mpn ? 0.36 : 0.5);
    if (this.labels === false || !part.ref || fs * s < 6 * dpr) return;
    const c0 = this.abs(part, (bx0 + bx1) / 2, (by0 + by1) / 2);
    let a = -rad(part.rot) + (upright ? -Math.PI / 2 : 0);
    a = Math.atan2(Math.sin(a), Math.cos(a));
    if (a > Math.PI / 2 + 1e-6 || a < -Math.PI / 2 - 1e-6) a += Math.PI;
    g.save();
    g.translate(c0[0], c0[1]);
    g.rotate(a);
    g.scale(1 / s, 1 / s);
    g.textAlign = 'center';
    g.textBaseline = 'middle';
    g.fillStyle = strong ? '#eef2fa' : 'rgba(223, 230, 243, 0.62)';
    g.font = `600 ${fs * s}px system-ui, sans-serif`;
    g.fillText(part.ref, 0, mpn ? -short * 0.14 * s : 0);
    if (mpn) {
      g.fillStyle = strong ? '#a9b4c8' : 'rgba(139, 151, 173, 0.7)';
      g.font = `${size(mpn, 0.24) * s}px system-ui, sans-serif`;
      g.fillText(mpn, 0, short * 0.22 * s);
    }
    g.restore();
  }

  pin1(g, part) {
    if (!part.pin1 || !(part.pads.length >= 3 || /^(D|LED|U|Q)/.test(part.ref || ''))) return;
    const [bx0, by0, bx1, by1] = part.body;
    const q = this.abs(part, part.pin1[0], part.pin1[1]);
    g.fillStyle = '#ffffff';
    g.beginPath();
    g.arc(q[0], q[1], Math.max(0.12, Math.min(Math.min(bx1 - bx0, by1 - by0) * 0.06, 0.35)), 0, Math.PI * 2);
    g.fill();
  }

  lockMark(g, part) {
    if (!part.locked) return;
    // A locked part: the blue dashed frame close around it (mark.js).
    roundPath(g, this.around(part, LOCK_GROW), LOCK_ROUND);
    g.setLineDash(LOCK_DASH);
    g.strokeStyle = LOCK;
    g.lineWidth = LOCK_LINE;
    g.stroke();
    g.setLineDash([]);
  }

  // Draw every panel, or only the one with the given index.
  draw(only) {
    const data = this.data;
    if (!data || this.root.offsetParent === null) return;
    const n = data.layers.length;
    const [x0, y0, x1, y1] = data.bbox;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    this.panels.forEach((p, index) => {
      if (only !== undefined && only !== index) return;
      const r = p.canvas.getBoundingClientRect();
      if (r.width < 4 || r.height < 4) return;
      const [w, h] = [Math.round(r.width * dpr), Math.round(r.height * dpr)];
      if (p.canvas.width !== w || p.canvas.height !== h) {
        p.canvas.width = w;
        p.canvas.height = h;
      }
      const g = p.canvas.getContext('2d');
      g.setTransform(1, 0, 0, 1, 0, 0);
      g.clearRect(0, 0, w, h);
      const pad = 10 * dpr;
      const s0 = Math.min((w - 2 * pad) / (x1 - x0), (h - 2 * pad) / (y1 - y0));
      const c = this.cam || { cx: (x0 + x1) / 2, cy: (y0 + y1) / 2, zoom: 1 };
      const s = s0 * c.zoom;
      const [ox, oy] = [w / 2 - s * c.cx, h / 2 - s * c.cy];
      p.t = { s, ox, oy, dpr, s0, w, h };
      g.translate(ox, oy);
      g.scale(s, s);
      g.lineCap = 'round';
      g.lineJoin = 'round';
      this.drawCuts(g, data, x0, y0, x1, y1);
      if (p.kind === 'place') this.drawPlacement(g, p, s, dpr);
      else if (p.kind === 'open') this.drawOpen(g, p);
      else if (p.kind === 'silk') this.drawSilk(g, p);
      else this.drawLayer(g, p, s, dpr, n);
    });
  }

  // The outline as the bit mills it: a band as wide as the bit on the side it cuts away, the
  // inner corners left round. Then the panel's V-cuts, a scored line straight across.
  drawCuts(g, data, x0, y0, x1, y1) {
    const bit = data.bit || 2;
    if (this.milled) {
      g.save();
      const away = new Path2D();
      away.rect(x0 - 2 * bit, y0 - 2 * bit, x1 - x0 + 4 * bit, y1 - y0 + 4 * bit);
      away.addPath(this.milled);
      g.clip(away, 'evenodd');
      g.strokeStyle = 'rgba(232, 150, 60, 0.22)';
      g.lineWidth = 2 * bit;
      g.stroke(this.milled);
      g.restore();
    }
    g.strokeStyle = this.milled ? '#c08a4a' : '#6f7f9c';
    g.lineWidth = 0.15;
    g.beginPath();
    for (const e of this.milled ? data.mill : data.edges) {
      g.moveTo(e[0], e[1]);
      g.lineTo(e[2], e[3]);
    }
    g.stroke();
    if (!(data.vcuts || []).length) return;
    g.save();
    g.strokeStyle = '#d070e0';
    g.lineWidth = 0.3;
    g.lineCap = 'butt';
    g.beginPath();
    for (const e of data.vcuts) {
      g.moveTo(e[0], e[1]);
      g.lineTo(e[2], e[3]);
    }
    g.stroke();
    g.restore();
  }

  // Parts only: bodies to pick and drag, the front on top of the back.
  // What pulls the parts being dragged, worked out once when the drag starts (and again when
  // they are turned): the map does not change while they move, the lines do.
  startPull() {
    const moving = this.drag.moving.map((m) => m.k);
    this.drag.pull = pullOf(this.data, moving);
    this.drag.heat = pullHeat(this.drag.pull, this.data, moving);
    this.drag.guides = guidesOf(this.data, moving);
    this.drag.snap = snapTo(this.drag.guides, this.data, moving);
  }

  // Turn the parts in hand a quarter, each about its own origin.
  // The silkscreen as it would be printed: the footprints' drawings and the texts that are not
  // hidden, front in white and back in blue, over the pads, where no ink goes.
  drawSilk(g, p) {
    const data = this.data;
    for (const part of data.parts) this.pads(g, part, 0, part.back ? 'rgba(42, 165, 184, 0.28)' : 'rgba(217, 180, 90, 0.38)');
    const ink = (back) => (back ? '#6fb6d8' : '#f2f2ea');
    const stroke = (list, at) => {
      for (const l of list) {
        const [a, b] = [at(l[0], l[1]), at(l[2], l[3])];
        g.strokeStyle = ink(l[5]);
        g.lineWidth = l[4];
        g.beginPath();
        g.moveTo(a[0], a[1]);
        g.lineTo(b[0], b[1]);
        g.stroke();
      }
    };
    const write = (list, at, turn) => {
      for (const t of list) {
        const [x, y, rot, h, w, , back, hidden, text, align = 0] = t;
        if (hidden || !text) continue;
        shown++;
        const q = at(x, y);
        let a = -rad(turn + rot);
        a = Math.atan2(Math.sin(a), Math.cos(a));
        let side = align;
        if (a > Math.PI / 2 + 1e-6 || a < -Math.PI / 2 - 1e-6) {
          a += Math.PI;
          side = -side;
        }
        g.save();
        g.translate(q[0], q[1]);
        g.rotate(a);
        // Letters as tall as the board's text, and squeezed to the width it would take.
        g.font = `${h * 1.38}px ui-monospace, Menlo, monospace`;
        g.textAlign = 'center';
        g.textBaseline = 'middle';
        g.fillStyle = ink(back);
        // Several lines stand around the place, a line's pitch apart.
        const rows = text.trimEnd().split('\n');
        const long = rows.reduce((a, r) => (r.length > a.length ? r : a), '');
        const wide = g.measureText(long).width || 1;
        g.scale(Math.min(1.25, (long.length * w * 0.86) / wide), 1);
        // The lines meet at the edge the text hangs by.
        g.textAlign = side < 0 ? 'left' : side > 0 ? 'right' : 'center';
        rows.forEach((r, i) => g.fillText(r, (side * wide) / 2, (i - (rows.length - 1) / 2) * h * 1.62));
        g.restore();
      }
    };
    let shown = 0;
    let all = 0;
    for (const part of data.parts) {
      stroke(part.silk || [], (x, y) => this.abs(part, x, y));
      write(part.texts || [], (x, y) => this.abs(part, x, y), part.rot);
      all += (part.texts || []).length ? 1 : 0;
    }
    const beside = shown;
    stroke(data.silk || [], (x, y) => [x, y]);
    write(data.texts || [], (x, y) => [x, y], 0);
    p.label.innerHTML = `<b style="color:#f2f2ea">Silkscreen</b> · ${beside} texts of ${all} parts shown${shown > beside ? `, ${shown - beside} on the board` : ''}`;
  }

  // A net picked here or in the 3D view: drawn bright on every layer panel.
  setNet(net) {
    this.net = net;
    this.draw();
  }

  // A click on a layer panel picks the track under it.
  pickTrack(e, p) {
    if (!this.data || !p.t) return;
    const r = p.canvas.getBoundingClientRect();
    const dpr = p.canvas.width / r.width;
    const x = ((e.clientX - r.left) * dpr - p.t.ox) / p.t.s;
    const y = ((e.clientY - r.top) * dpr - p.t.oy) / p.t.s;
    const reach = Math.max(0.25, (6 * dpr) / p.t.s);
    let best = null;
    for (const t of this.data.tracks) {
      if (t[5] !== p.layer) continue;
      const [ax, ay, bx, by] = t;
      const [dx, dy] = [bx - ax, by - ay];
      const u = Math.max(0, Math.min(1, ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy || 1)));
      const dist = Math.hypot(x - ax - u * dx, y - ay - u * dy) - t[4] / 2;
      if (dist < reach && (!best || dist < best.dist)) best = { dist, net: t[6], x: ax, y: ay };
    }
    this.onNet(best ? { net: best.net, x: best.x, y: best.y } : null);
  }

  turnDragged(step = 90) {
    if (!this.drag) return false;
    for (const m of this.drag.moving) this.data.parts[m.k].rot = (this.data.parts[m.k].rot + step) % 360;
    this.drag.moved = true;
    this.startPull();
    this.draw(0);
    return true;
  }

  // The placement groups the schematic asks for (groups.js), made again on every drawing so that
  // they follow a drag. A group whose parts lie close is a hull round them, grown a little; one
  // spread over the board is its parts' outlines, tied to the anchor by lines.
  groupHulls() {
    return groupLayout(this.data.parts);
  }

  centre(part) {
    const [bx0, by0, bx1, by1] = part.body;
    return this.abs(part, (bx0 + bx1) / 2, (by0 + by1) / 2);
  }

  groupShape(g, gr) {
    const parts = this.data.parts;
    if (gr.compact) {
      roundPath(g, gr.hull, 0.8);
      g.fillStyle = groupCss(gr.name, false, 0.1);
      g.fill();
      g.setLineDash([0.9, 0.5]);
      g.strokeStyle = groupCss(gr.name, false, 0.9);
      g.lineWidth = 0.16;
      g.stroke();
      g.setLineDash([]);
      return;
    }
    // Spread: a line from the anchor to each part, then each part's own outline.
    const a = this.centre(parts[gr.anchor]);
    g.strokeStyle = groupCss(gr.name, false, 0.55);
    g.lineWidth = 0.14;
    g.setLineDash([0.25, 0.45]);
    g.beginPath();
    for (const i of gr.members) {
      if (i === gr.anchor) continue;
      const c = this.centre(parts[i]);
      g.moveTo(a[0], a[1]);
      g.lineTo(c[0], c[1]);
    }
    g.stroke();
    g.setLineDash([]);
    for (const i of gr.members) {
      const part = parts[i];
      const [bx0, by0, bx1, by1] = part.body;
      const m = 0.45;
      roundPath(g, [[bx0 - m, by0 - m], [bx1 + m, by0 - m], [bx1 + m, by1 + m], [bx0 - m, by1 + m]].map(([x, y]) => this.abs(part, x, y)), 0.4);
      g.fillStyle = groupCss(gr.name, false, 0.12);
      g.fill();
      g.strokeStyle = groupCss(gr.name, false, 0.9);
      g.lineWidth = i === gr.anchor ? 0.2 : 0.12;
      g.stroke();
    }
  }

  // The group's name and its number of parts above it (above its anchor when spread), at a size that reads
  // whatever the zoom.
  groupName(g, gr, s, dpr) {
    let at;
    if (gr.compact) {
      const top = Math.min(...gr.hull.map((q) => q[1]));
      const xs = gr.hull.map((q) => q[0]);
      at = [(Math.min(...xs) + Math.max(...xs)) / 2, top];
    } else {
      const part = this.data.parts[gr.anchor];
      const [bx0, by0, bx1, by1] = part.body;
      const c = [[bx0, by0], [bx1, by0], [bx1, by1], [bx0, by1]].map(([x, y]) => this.abs(part, x, y));
      at = [(Math.min(...c.map((q) => q[0])) + Math.max(...c.map((q) => q[0]))) / 2, Math.min(...c.map((q) => q[1])) - 0.45];
    }
    g.save();
    g.translate(at[0], at[1]);
    g.scale(1 / s, 1 / s);
    g.font = `600 ${11 * dpr}px system-ui, sans-serif`;
    g.textAlign = 'center';
    g.textBaseline = 'bottom';
    g.lineWidth = 3 * dpr;
    g.strokeStyle = 'rgba(11, 14, 20, 0.85)';
    g.lineJoin = 'round';
    const label = `${gr.name} · ${gr.members.length}`;
    g.strokeText(label, 0, -3 * dpr);
    g.fillStyle = groupCss(gr.name, false, 1);
    g.fillText(label, 0, -3 * dpr);
    g.restore();
  }

  outlineBox() {
    return outlineBox(this.data);
  }

  // A part bound to an edge (PCBCraft Edge): an arrow from its body out towards that edge; whole
  // when the part stands at it, dashed in red while it does not yet.
  edgeArrow(g, part, outline) {
    const a = edgeArrowOf(part, outline);
    if (!a) return;
    const { dir, at } = a;
    const [sx, sy] = a.from;
    const len = 2.2;
    const [tx, ty] = [sx + dir[0] * len, sy + dir[1] * len];
    const [px, py] = [-dir[1], dir[0]];
    const colour = at ? EDGE_CSS(false) : EDGE_MISS_CSS(false);
    g.strokeStyle = colour;
    g.fillStyle = colour;
    g.lineWidth = 0.22;
    g.setLineDash(at ? [] : [0.35, 0.3]);
    g.beginPath();
    g.moveTo(sx, sy);
    g.lineTo(tx, ty);
    g.stroke();
    g.setLineDash([]);
    g.beginPath();
    g.moveTo(tx + dir[0] * 0.9, ty + dir[1] * 0.9);
    g.lineTo(tx + px * 0.55, ty + py * 0.55);
    g.lineTo(tx - px * 0.55, ty - py * 0.55);
    g.closePath();
    g.fill();
  }

  drawPlacement(g, p, s, dpr) {
    const data = this.data;
    if (this.drag?.heat) {
      const [x0, y0, x1, y1] = data.bbox;
      g.save();
      g.imageSmoothingEnabled = true;
      g.globalAlpha = 0.9;
      g.drawImage(this.drag.heat, x0, y0, x1 - x0, y1 - y0);
      g.restore();
    }
    const order = data.parts.map((part, i) => i).sort((a, b) => (data.parts[b].back ? 1 : 0) - (data.parts[a].back ? 1 : 0));
    const groups = this.showClasses ? this.groupHulls() : [];
    for (const gr of groups) this.groupShape(g, gr);
    for (const i of order) {
      const part = data.parts[i];
      const picked = this.selection.has(i);
      const found = !picked && this.found.has(i);
      this.tile(g, part, i, 0.3);
      this.outline(g, part);
      g.fillStyle = found ? 'rgba(255, 79, 216, 0.28)' : part.back ? 'rgba(34, 211, 238, 0.07)' : 'rgba(217, 180, 90, 0.10)';
      g.fill();
      this.pads(g, part, 0, part.back ? 'rgba(42, 165, 184, 0.55)' : 'rgba(217, 180, 90, 0.6)');
      this.outline(g, part);
      g.setLineDash(part.back ? [0.5, 0.35] : []);
      g.strokeStyle = found ? '#ff4fd8' : part.back ? '#3d6a78' : '#5a6b8c';
      g.lineWidth = found ? 0.3 : 0.1;
      g.stroke();
      g.setLineDash([]);
      this.text(g, part, s, dpr, true);
      this.pin1(g, part);
      this.lockMark(g, part);
      if (picked) this.pickMark(g, part);
    }
    if (this.showClasses) {
      const outline = this.outlineBox();
      for (const part of data.parts) this.edgeArrow(g, part, outline);
    }
    for (const gr of groups) this.groupName(g, gr, s, dpr);
    for (const l of this.drag?.snap?.lines || []) {
      // The lines of the neighbours: grey, and bright where the part sits on one.
      g.strokeStyle = l[4] ? 'rgba(235, 240, 250, 0.95)' : 'rgba(150, 160, 178, 0.55)';
      g.lineWidth = l[4] ? 0.16 : 0.08;
      g.setLineDash(l[4] ? [] : [0.6, 0.4]);
      g.beginPath();
      g.moveTo(l[0], l[1]);
      g.lineTo(l[2], l[3]);
      g.stroke();
    }
    g.setLineDash([]);
    if (this.drag?.pull) {
      g.strokeStyle = '#f4f7ff';
      g.lineWidth = 0.12;
      g.beginPath();
      for (const l of pullLines(this.drag.pull, data)) {
        g.moveTo(l[0], l[1]);
        g.lineTo(l[2], l[3]);
      }
      g.stroke();
    }
    const locked = data.parts.filter((q) => q.locked).length;
    p.label.innerHTML = `<b style="color:#d9b45a">Placement</b> · ${data.parts.length} parts, ${locked} locked`;
    p.canvas.title = 'Click to pick (Shift for several); M moves what is picked, a click puts it down, Escape puts it back; R turns; double-click locks or unlocks';
  }

  // Only what is still to be connected.
  drawOpen(g, p) {
    const data = this.data;
    for (const part of data.parts) {
      this.outline(g, part);
      g.strokeStyle = '#232d42';
      g.lineWidth = 0.07;
      g.stroke();
      this.pads(g, part, 0, 'rgba(139, 151, 173, 0.28)');
    }
    const air = data.airwires || [];
    // Once routed, what is left open is drawn thick and red with its net's name, over the copper
    // the net already has, lit red too; before routing every link is open and thin lines do.
    const routed = (data.tracks || []).length > 0;
    if (routed && air.length) {
      const open = new Set(air.map((l) => l[4]));
      g.lineCap = 'round';
      g.strokeStyle = 'rgba(255, 45, 45, 0.5)';
      for (const t of data.tracks) {
        if (!open.has(t[6])) continue;
        g.lineWidth = t[4] + 0.12;
        g.beginPath();
        g.moveTo(t[0], t[1]);
        g.lineTo(t[2], t[3]);
        g.stroke();
      }
      const w = Math.max(0.3, 4 / p.t.s);
      g.strokeStyle = g.fillStyle = '#ff2d2d';
      g.lineWidth = w;
      g.beginPath();
      for (const l of air) {
        g.moveTo(l[0], l[1]);
        g.lineTo(l[2], l[3]);
      }
      g.stroke();
      for (const l of air) {
        for (const [x, y] of [[l[0], l[1]], [l[2], l[3]]]) {
          g.beginPath();
          g.arc(x, y, w * 1.2, 0, Math.PI * 2);
          g.fill();
        }
      }
      // The names, along each line, never on their heads.
      const px = Math.max(0.8, 13 / p.t.s);
      g.font = `600 ${px}px system-ui, sans-serif`;
      g.textAlign = 'center';
      g.textBaseline = 'middle';
      for (const l of air) {
        const name = ((data.nets || [])[l[4]] || `net ${l[4]}`).split('/').pop();
        let a = Math.atan2(l[3] - l[1], l[2] - l[0]);
        if (a > Math.PI / 2) a -= Math.PI;
        if (a < -Math.PI / 2) a += Math.PI;
        g.save();
        g.translate((l[0] + l[2]) / 2, (l[1] + l[3]) / 2);
        g.rotate(a);
        const tw = g.measureText(name).width + px * 0.8;
        g.fillStyle = 'rgba(20, 4, 6, 0.85)';
        g.fillRect(-tw / 2, -px * 0.75, tw, px * 1.5);
        g.fillStyle = '#ff6b6b';
        g.fillText(name, 0, 0);
        g.restore();
      }
      const count = this.open !== null ? this.open : air.length;
      p.label.innerHTML = `<b style="color:#ff2d2d">Unrouted</b> · ${count} link${count === 1 ? '' : 's'} left open: ${[...open].map((n) => ((data.nets || [])[n] || n).toString().split('/').pop()).slice(0, 8).join(', ')}${open.size > 8 ? ' …' : ''}`;
      return;
    }
    // A link of a net with a class wears the class's colour, like the copper that is there.
    const byColour = new Map();
    for (const l of air) {
      const colour = this.classed(l[4]) ? cssOf(this.cls.net[l[4]]) : '#ff4d8d';
      if (!byColour.has(colour)) byColour.set(colour, []);
      byColour.get(colour).push(l);
    }
    g.lineWidth = Math.max(0.12, 1.4 / p.t.s);
    for (const [colour, list] of byColour) {
      g.strokeStyle = g.fillStyle = colour;
      g.beginPath();
      for (const l of list) {
        g.moveTo(l[0], l[1]);
        g.lineTo(l[2], l[3]);
      }
      g.stroke();
      for (const l of list) {
        for (const [x, y] of [[l[0], l[1]], [l[2], l[3]]]) {
          g.beginPath();
          g.arc(x, y, Math.max(0.3, 3 / p.t.s), 0, Math.PI * 2);
          g.fill();
        }
      }
    }
    const running = this.open !== null;
    const count = running ? this.open : air.length;
    p.label.innerHTML = `<b style="color:#ff4d8d">Unrouted</b> · ${count} link${count === 1 ? '' : 's'}${running ? ' (lines appear when the run is done)' : count ? '' : ' · everything is connected'}`;
  }

  drawLayer(g, p, s, dpr, n) {
    const data = this.data;
    const l = p.layer;
    const color = hex(layerColor(l, n));
    const bit = 1 << l;
    // A rim is never thinner than can be seen: the dark line and the colour a pixel each.
    this.rimLeast = 1.25 / s;
    if (this.showPours !== false) this.pours(g, l);
    // Part outlines on the outer layers, pads wherever they have copper.
    for (let i = 0; i < data.parts.length; i++) {
      const part = data.parts[i];
      if ((l === 0 && !part.back) || (l === n - 1 && part.back)) {
        const picked = this.selection.has(i);
        const found = !picked && this.found.has(i);
        this.tile(g, part, i, 0.2);
        this.outline(g, part);
        g.strokeStyle = found ? '#ff4fd8' : '#2c3a55';
        g.lineWidth = found ? 0.28 : 0.08;
        g.stroke();
        this.text(g, part, s, dpr, false);
        this.pin1(g, part);
        this.lockMark(g, part);
        if (picked) this.pickMark(g, part);
      }
      this.pads(g, part, bit, '#d9b45a', true);
    }
    // The colour of its class along both edges of every track that has one, and around its vias.
    const rims = new Map();
    for (const t of data.tracks) {
      if (t[5] !== l || !this.classed(t[6])) continue;
      const key = `${t[4]} ${this.cls.net[t[6]]}`;
      if (!rims.has(key)) rims.set(key, []);
      rims.get(key).push(t);
    }
    // The tracks wear the colour of their layer: a dark line keeps the rim apart from them.
    const rim = (w) => Math.max(rimOf(w), this.rimLeast);
    for (const [width, colour] of [[3.2, null], [1.6, DARK]]) {
      for (const list of rims.values()) {
        g.strokeStyle = colour || cssOf(this.cls.net[list[0][6]]);
        g.lineWidth = list[0][4] + width * rim(list[0][4]);
        g.beginPath();
        for (const t of list) {
          g.moveTo(t[0], t[1]);
          g.lineTo(t[2], t[3]);
        }
        g.stroke();
      }
    }
    for (const v of data.vias) {
      if (!this.classed(v[4]) || !viaOn(v, l)) continue;
      g.fillStyle = cssOf(this.cls.net[v[4]]);
      g.beginPath();
      g.arc(v[0], v[1], v[2] / 2 + 1.6 * rim(v[2]), 0, Math.PI * 2);
      g.fill();
      g.fillStyle = DARK;
      g.beginPath();
      g.arc(v[0], v[1], v[2] / 2 + 0.8 * rim(v[2]), 0, Math.PI * 2);
      g.fill();
    }
    let length = 0;
    g.strokeStyle = color;
    // One path per width keeps thousands of segments fast.
    const byWidth = new Map();
    for (const t of data.tracks) {
      if (t[5] !== l) continue;
      if (!byWidth.has(t[4])) byWidth.set(t[4], []);
      byWidth.get(t[4]).push(t);
      length += Math.hypot(t[2] - t[0], t[3] - t[1]);
    }
    for (const [width, list] of byWidth) {
      g.lineWidth = width;
      g.beginPath();
      for (const t of list) {
        g.moveTo(t[0], t[1]);
        g.lineTo(t[2], t[3]);
      }
      g.stroke();
    }
    for (const v of data.vias) {
      if (!viaOn(v, l)) continue;
      g.fillStyle = '#e5e7eb';
      g.beginPath();
      g.arc(v[0], v[1], v[2] / 2, 0, Math.PI * 2);
      g.fill();
      g.fillStyle = '#0b0e14';
      g.beginPath();
      g.arc(v[0], v[1], v[3] / 2, 0, Math.PI * 2);
      g.fill();
    }
    // Where a via or a pin is joined to the pour of its net: a ring in the layer's colour.
    const pours = this.showPours === false ? [] : (data.pours || []).filter((z) => z.layers.includes(l));
    g.strokeStyle = color;
    for (const z of pours) {
      for (const [x, y, r] of joined(data, z, l)) {
        g.lineWidth = 0.4 * r;
        g.beginPath();
        g.arc(x, y, 1.2 * r, 0, Math.PI * 2);
        g.stroke();
      }
    }
    const lit = this.net ? new Set([this.net.net]) : this.foundNets;
    if (lit.size) {
      g.fillStyle = 'rgba(255, 215, 106, 0.4)';
      for (const z of pours) {
        if (!lit.has(z.net)) continue;
        for (const p of filled(data, z, l)) {
          this.piece(g, p);
          g.fill();
        }
      }
      // The picked net (or the nets a search found), bright, with a glow about it.
      g.save();
      g.strokeStyle = '#fff3c4';
      g.shadowColor = '#ffd76a';
      g.shadowBlur = 14;
      g.lineCap = 'round';
      for (const t of data.tracks) {
        if (t[5] !== l || !lit.has(t[6])) continue;
        g.lineWidth = t[4] * 1.5;
        g.beginPath();
        g.moveTo(t[0], t[1]);
        g.lineTo(t[2], t[3]);
        g.stroke();
      }
      g.restore();
    }
    g.fillStyle = 'rgba(255, 60, 60, 0.85)';
    for (const c of this.conflicts) {
      if (c[2] !== l) continue;
      g.beginPath();
      g.arc(c[0], c[1], 0.35, 0, Math.PI * 2);
      g.fill();
    }
    const role = (this.roles || data.roles || [])[l];
    // Which nets have copper poured on this layer: on a plane layer, what the plane is bound to.
    const poured = [...new Set((data.pours || []).filter((z) => z.layers.includes(l)).map((z) => z.name + (filled(data, z, l).length ? '' : z.stale || (z.fills || []).length ? ' (to be filled again)' : ' (not filled)')))];
    const bound = poured.length ? ` · <b>${poured.slice(0, 4).join(', ')}</b>${poured.length > 4 ? ' …' : ''}` : '';
    p.label.innerHTML = `<b style="color:${color}">${p.name}</b>${role ? ` · ${role}` : ''}${bound} · ${length.toFixed(0)} mm`;
  }

  // The copper of a piece of a pour, as a path.
  piece(g, p) {
    g.beginPath();
    for (let i = 0; i + 1 < p.length; i += 2) i ? g.lineTo(p[i], p[i + 1]) : g.moveTo(p[0], p[1]);
    g.closePath();
  }

  // The poured copper of a layer: as the board file holds it, or for a zone not filled a sketch of
  // what it will be, its outline less a clearance around everything of another net, the outline
  // dashed. A sketch for the eye; the fill that is manufactured is KiCad's.
  pours(g, l) {
    const data = this.data;
    const zones = (data.pours || []).filter((z) => z.layers.includes(l)).sort((a, b) => a.priority - b.priority);
    if (!zones.length) return;
    const c = data.rules?.clearance ?? 0.2;
    const bit = 1 << l;
    const w = g.canvas.width;
    const h = g.canvas.height;
    if (!this.scratch) this.scratch = document.createElement('canvas');
    const off = this.scratch;
    if (off.width !== w || off.height !== h) {
      off.width = w;
      off.height = h;
    }
    const o = off.getContext('2d');
    const ring = (poly) => {
      o.beginPath();
      poly.forEach((q, i) => (i ? o.lineTo(q[0], q[1]) : o.moveTo(q[0], q[1])));
      o.closePath();
    };
    zones.forEach((z, zi) => {
      const copper = filled(data, z, l);
      if (copper.length) {
        g.save();
        g.globalAlpha = 0.3;
        g.fillStyle = hex(layerColor(l, data.layers.length));
        for (const p of copper) {
          this.piece(g, p);
          g.fill();
        }
        g.restore();
        return;
      }
      g.save();
      g.strokeStyle = hex(layerColor(l, data.layers.length));
      g.lineWidth = Math.max(0.1, this.rimLeast);
      g.setLineDash([1, 0.6]);
      for (const poly of z.polys) {
        this.piece(g, poly.flat());
        g.stroke();
      }
      g.restore();
      o.setTransform(1, 0, 0, 1, 0, 0);
      o.clearRect(0, 0, w, h);
      o.setTransform(g.getTransform());
      o.globalCompositeOperation = 'source-over';
      o.fillStyle = hex(layerColor(l, data.layers.length));
      // Copper ends where the board does.
      o.save();
      if (this.board) o.clip(this.board, 'evenodd');
      for (const poly of z.polys) {
        ring(poly);
        o.fill();
      }
      o.restore();
      // Everything of another net keeps its distance from the pour.
      o.globalCompositeOperation = 'destination-out';
      o.fillStyle = '#000';
      o.strokeStyle = '#000';
      o.lineCap = 'round';
      for (const t of data.tracks) {
        if (t[5] !== l || t[6] === z.net) continue;
        o.lineWidth = t[4] + 2 * c;
        o.beginPath();
        o.moveTo(t[0], t[1]);
        o.lineTo(t[2], t[3]);
        o.stroke();
      }
      for (const v of data.vias) {
        if (v[4] === z.net || !viaOn(v, l)) continue;
        o.beginPath();
        o.arc(v[0], v[1], v[2] / 2 + c, 0, Math.PI * 2);
        o.fill();
      }
      for (const part of data.parts) {
        for (const d of part.pads) {
          const [px, py, hx, hy, r, prot, mask, kind, net, drill] = d;
          const through = kind === 1 || kind === 2;
          if (net === z.net || !(through || mask & bit)) continue;
          const q = this.abs(part, px, py);
          o.save();
          o.translate(q[0], q[1]);
          o.rotate(-rad(part.rot + prot));
          o.beginPath();
          if (kind === 2) o.arc(0, 0, drill / 2 + c, 0, Math.PI * 2);
          else o.roundRect(-hx - c, -hy - c, 2 * (hx + c), 2 * (hy + c), Math.min(r, hx, hy) + c);
          o.fill();
          o.restore();
        }
      }
      // A zone of higher priority takes the ground from this one.
      for (const above of zones.slice(zi + 1)) {
        if (above.net === z.net) continue;
        for (const poly of above.polys) {
          ring(poly);
          o.fill();
        }
      }
      o.globalCompositeOperation = 'source-over';
      g.save();
      g.setTransform(1, 0, 0, 1, 0, 0);
      g.globalAlpha = 0.3;
      g.drawImage(off, 0, 0);
      g.restore();
    });
  }

  // Board coordinates under the pointer, in the placement panel.
  point(e) {
    const p = this.panels.find((q) => q.canvas === e.target) || this.panels[0];
    if (!p || !p.t) return null;
    const r = p.canvas.getBoundingClientRect();
    return [((e.clientX - r.left) * p.t.dpr - p.t.ox) / p.t.s, ((e.clientY - r.top) * p.t.dpr - p.t.oy) / p.t.s];
  }

  // The part under the pointer: the smallest one whose body holds the point, front before back.
  partAt(e) {
    const q = this.point(e);
    if (!q) return -1;
    let best = -1;
    let bestKey = Infinity;
    this.data.parts.forEach((part, i) => {
      const [c, sn] = [Math.cos(rad(part.rot)), Math.sin(rad(part.rot))];
      const [dx, dy] = [q[0] - part.x, q[1] - part.y];
      const [lx, ly] = [dx * c - dy * sn, dx * sn + dy * c];
      const [bx0, by0, bx1, by1] = part.body;
      const m = 0.15;
      if (lx < bx0 - m || lx > bx1 + m || ly < by0 - m || ly > by1 + m) return;
      const key = (bx1 - bx0) * (by1 - by0) + (part.back ? 1e6 : 0);
      if (key < bestKey) {
        bestKey = key;
        best = i;
      }
    });
    return best;
  }

  // Zoom and pan on a panel's canvas, as drawing programs do: the wheel or a pinch zooms at the
  // pointer, two fingers on a trackpad pan, and so does a drag with the middle or right button,
  // with Space held, or from a place with no part under it.
  steer(canvas, panel) {
    canvas.addEventListener(
      'wheel',
      (e) => {
        if (!this.data) return;
        e.preventDefault();
        const p = panel();
        // A mouse wheel turns in notches (120 a notch, or a large step); a trackpad scrolls finely,
        // sideways too. One gesture keeps the kind it began with: a fast flick on a trackpad does
        // not turn into zooming halfway.
        const now = performance.now();
        if (!this.wheel || now - this.wheel.t > 200) {
          const notch = e.wheelDeltaY && e.wheelDeltaY % 120 === 0;
          this.wheel = { mouse: e.deltaMode !== 0 || notch || (e.deltaX === 0 && Math.abs(e.deltaY) >= 50) };
        }
        this.wheel.t = now;
        if (e.ctrlKey || this.wheel.mouse) this.zoomAt(p, e, Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.0015)));
        else this.panBy(p, e.deltaX, e.deltaY);
      },
      { passive: false },
    );
    canvas.addEventListener('contextmenu', (e) => e.preventDefault());
    canvas.addEventListener(
      'pointerdown',
      (e) => {
        if (!this.data) return;
        const p = panel();
        // A part in hand: the click puts it down (pointerDown), no pan.
        if (this.drag && p.kind === 'place' && e.button === 0 && !this.space) return;
        // Middle, right or Space: a pan at once. The left button on an empty place: a pan once it moves.
        const now = e.button === 1 || e.button === 2 || this.space;
        if (e.button !== 0 && !now) return;
        this.pan = { p, x: e.clientX, y: e.clientY, on: now, id: e.pointerId };
        if (now) {
          e.preventDefault();
          e.stopImmediatePropagation();
          canvas.setPointerCapture(e.pointerId);
          this.cursor('grabbing');
        }
      },
      { capture: true },
    );
    canvas.addEventListener('pointermove', (e) => {
      const p = panel();
      if (p?.t && this.data) {
        const r = canvas.getBoundingClientRect();
        const x = ((e.clientX - r.left) * p.t.dpr - p.t.ox) / p.t.s;
        const y = ((e.clientY - r.top) * p.t.dpr - p.t.oy) / p.t.s;
        const z = this.cam ? `  ·  ×${this.cam.zoom.toFixed(this.cam.zoom < 10 ? 1 : 0)}` : '';
        this.coords.textContent = `${x.toFixed(2)}, ${y.toFixed(2)} mm${z}`;
        // The part under the pointer, while it only looks.
        this.onHover(!this.pan?.on && !this.drag && e.buttons === 0 ? this.partAt(e) : -1, e);
      }
      const pan = this.pan;
      if (!pan) return;
      if (!pan.on && Math.hypot(e.clientX - pan.x, e.clientY - pan.y) > 4) {
        pan.on = true;
        this.down = null;
        canvas.setPointerCapture(e.pointerId);
        this.cursor('grabbing');
      }
      if (pan.on) {
        this.panBy(pan.p, pan.x - e.clientX, pan.y - e.clientY);
        pan.x = e.clientX;
        pan.y = e.clientY;
      }
    });
    canvas.addEventListener('pointerleave', (e) => {
      this.coords.textContent = '';
      this.onHover(-1, e);
    });
    const end = () => {
      if (!this.pan) return;
      if (this.pan.on) this.panned = true;
      this.pan = null;
      this.cursor(this.space ? 'grab' : '');
      setTimeout(() => (this.panned = false), 0);
    };
    canvas.addEventListener('pointerup', end);
    canvas.addEventListener('pointercancel', end);
  }

  cursor(c) {
    for (const p of this.panels) p.canvas.style.cursor = c || (this.drag && p.kind === 'place' ? 'move' : '');
  }

  camNow() {
    const [x0, y0, x1, y1] = this.data.bbox;
    return this.cam || { cx: (x0 + x1) / 2, cy: (y0 + y1) / 2, zoom: 1 };
  }

  // Move what is seen by a distance on the screen, in CSS pixels.
  panBy(p, dx, dy) {
    if (!p?.t) return;
    this.stopFly?.();
    // From the camera as it is now, not as last drawn: several events may come in one frame.
    const c = this.camNow();
    const s = p.t.s0 * c.zoom;
    this.cam = { ...c, cx: c.cx + (dx * p.t.dpr) / s, cy: c.cy + (dy * p.t.dpr) / s };
    this.redraw();
  }

  // Closer by a factor, the board point under the pointer staying under it.
  zoomAt(p, e, k) {
    if (!p?.t) return;
    this.stopFly?.();
    const c = this.camNow();
    const zoom = Math.min(400, Math.max(0.5, c.zoom * k));
    const r = p.canvas.getBoundingClientRect();
    const s = p.t.s0 * c.zoom;
    const [px, py] = [c.cx + ((e.clientX - r.left) * p.t.dpr - p.t.w / 2) / s, c.cy + ((e.clientY - r.top) * p.t.dpr - p.t.h / 2) / s];
    const f = c.zoom / zoom;
    this.cam = { zoom, cx: px - (px - c.cx) * f, cy: py - (py - c.cy) * f };
    this.redraw();
  }

  zoomBy(k) {
    this.stopFly?.();
    const c = this.camNow();
    this.cam = { ...c, zoom: Math.min(400, Math.max(0.5, c.zoom * k)) };
    this.redraw();
  }

  // The whole board again, flown to.
  fit() {
    if (!this.data || !this.cam) return void ((this.cam = null), this.redraw());
    const [x0, y0, x1, y1] = this.data.bbox;
    this.flyTo({ cx: (x0 + x1) / 2, cy: (y0 + y1) / 2, zoom: 1 }, () => (this.cam = null));
  }

  // Out, across and in to another view, so the eye sees where it went (fly.js).
  flyTo(to, done) {
    this.stopFly?.();
    const W = this.data.bbox[2] - this.data.bbox[0] || 1;
    const c = this.camNow();
    const a = { x: c.cx, y: c.cy, w: W / c.zoom };
    const b = { x: to.cx, y: to.cy, w: W / to.zoom };
    this.stopFly = fly(
      a,
      b,
      (v) => {
        this.cam = { cx: v.x, cy: v.y, zoom: W / v.w };
        this.redraw();
      },
      () => {
        done?.();
        this.redraw();
      },
    );
  }

  // Look at a box [x0, y0, x1, y1] of the board, with a margin.
  zoomTo(box) {
    if (!this.data) return;
    const [x0, y0, x1, y1] = this.data.bbox;
    const m = Math.max(3, 0.25 * Math.max(box[2] - box[0], box[3] - box[1]));
    // Never closer than about 40 mm of board: enough around it to see where it is.
    const w = Math.max(box[2] - box[0] + 2 * m, 40);
    const h = Math.max(box[3] - box[1] + 2 * m, 30);
    const zoom = Math.min(400, Math.max(1, Math.min((x1 - x0) / w, (y1 - y0) / h)));
    this.flyTo({ cx: (box[0] + box[2]) / 2, cy: (box[1] + box[3]) / 2, zoom });
  }

  redraw() {
    if (this.frameAsked) return;
    this.frameAsked = true;
    requestAnimationFrame(() => {
      this.frameAsked = false;
      this.draw();
    });
  }

  pointerDown(e) {
    if (!this.data || e.button !== 0) return;
    // A part in hand (M): the click puts it down, and the button's release is no pick.
    if (this.drag) {
      this.dropMove();
      this.dropped = true;
      return;
    }
    const i = this.partAt(e);
    const add = e.shiftKey || e.metaKey || e.ctrlKey;
    this.down = { x: e.clientX, y: e.clientY, index: i, add };
  }

  // M: what is picked and not locked follows the pointer in the placement panel until a click
  // puts it down; Escape puts it back. A press and a drag only move the view.
  startMove() {
    if (!this.data || !this.editable || this.drag) return false;
    const moving = [...this.selection]
      .filter((k) => this.data.parts[k] && !this.data.parts[k].locked)
      .map((k) => ({ k, x: this.data.parts[k].x, y: this.data.parts[k].y, rot: this.data.parts[k].rot }));
    if (!moving.length) return false;
    const over = this.hover && this.hover.target === this.panels[0]?.canvas;
    this.drag = { at: over ? this.point(this.hover) : null, moving, moved: false };
    this.startPull();
    this.cursor('move');
    this.draw(0);
    return true;
  }

  dropMove() {
    const drag = this.drag;
    if (!drag) return false;
    this.drag = null;
    this.down = null;
    this.cursor('');
    this.draw(0);
    if (drag.moved) this.onMoved(drag.moving.map((m) => m.k));
    return true;
  }

  cancelMove() {
    const drag = this.drag;
    if (!drag) return false;
    this.drag = null;
    for (const m of drag.moving) Object.assign(this.data.parts[m.k], { x: m.x, y: m.y, rot: m.rot });
    this.cursor('');
    this.draw(0);
    if (drag.moved) this.onDrag(drag.moving.map((m) => m.k));
    return true;
  }

  pointerMove(e) {
    this.hover = { clientX: e.clientX, clientY: e.clientY, target: e.target };
    if (!this.drag) return;
    const at = this.point(e);
    if (!at) return;
    // Taken in hand with the pointer elsewhere: it follows from here on.
    if (!this.drag.at) return void (this.drag.at = at);
    const step = e.shiftKey ? 0.1 : 0.5;
    const dx = Math.round((at[0] - this.drag.at[0]) / step) * step;
    const dy = Math.round((at[1] - this.drag.at[1]) / step) * step;
    for (const m of this.drag.moving) Object.assign(this.data.parts[m.k], { x: m.x + dx, y: m.y + dy });
    // Close to a neighbour's line the part falls into it. Shift moves in fine steps, freely.
    const was = this.drag.snap?.on || 0;
    const snap = snapTo(this.drag.guides || [], this.data, this.drag.moving.map((m) => m.k), 16, e.shiftKey ? 0 : 0.7);
    for (const m of this.drag.moving) Object.assign(this.data.parts[m.k], { x: this.data.parts[m.k].x + snap.dx, y: this.data.parts[m.k].y + snap.dy });
    this.drag.snap = snap;
    if (snap.on & ~was) this.onSnap();
    this.drag.moved = this.drag.moved || dx !== 0 || dy !== 0 || snap.dx !== 0 || snap.dy !== 0;
    this.draw(0);
    if (this.drag.moved) this.onDrag(this.drag.moving.map((m) => m.k));
  }

  pointerUp(e) {
    if (this.dropped) {
      this.dropped = false;
      return;
    }
    if (this.drag) return;
    if (this.down) {
      const d = this.down;
      this.down = null;
      if (Math.hypot(e.clientX - d.x, e.clientY - d.y) < 5 && e.target === this.panels[0]?.canvas) this.onPick(d.index, d.add);
    }
  }
}
