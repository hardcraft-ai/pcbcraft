// SPDX-License-Identifier: Apache-2.0
// The board flat, one panel per copper layer: what is on each layer at a glance.

import { layerColor } from './view.js';

const rad = (d) => (d * Math.PI) / 180;
const hex = (c) => `#${c.toString(16).padStart(6, '0')}`;

export class LayerPanels {
  constructor(root) {
    this.root = root;
    this.panels = [];
    this.conflicts = [];
    new ResizeObserver(() => this.layout()).observe(root);
  }

  setScene(data) {
    this.data = data;
    if (this.panels.length !== data.layers.length) {
      this.root.innerHTML = '';
      this.panels = data.layers.map((name) => {
        const box = document.createElement('div');
        box.className = 'panel';
        const label = document.createElement('div');
        label.className = 'plabel';
        const canvas = document.createElement('canvas');
        box.append(label, canvas);
        this.root.append(box);
        return { name, box, label, canvas };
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

  setSelection(selection) {
    this.selection = selection;
    this.draw();
  }

  setRoles(roles) {
    this.roles = roles;
    this.draw();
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

  // As many columns as make the panels closest to the board's own shape.
  layout() {
    if (!this.data || !this.panels.length) return;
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

  draw() {
    const data = this.data;
    if (!data || this.root.offsetParent === null) return;
    const n = data.layers.length;
    const [x0, y0, x1, y1] = data.bbox;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    this.panels.forEach((p, l) => {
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
      const s = Math.min((w - 2 * pad) / (x1 - x0), (h - 2 * pad) / (y1 - y0));
      g.translate((w - s * (x1 - x0)) / 2 - s * x0, (h - s * (y1 - y0)) / 2 - s * y0);
      g.scale(s, s);
      const color = hex(layerColor(l, n));
      const bit = 1 << l;

      g.lineCap = 'round';
      g.lineJoin = 'round';
      g.strokeStyle = '#6f7f9c';
      g.lineWidth = 0.15;
      g.beginPath();
      for (const e of data.edges) {
        g.moveTo(e[0], e[1]);
        g.lineTo(e[2], e[3]);
      }
      g.stroke();

      // Part outlines on the outer layers, pads wherever they have copper.
      for (const part of data.parts) {
        const [c, sn] = [Math.cos(rad(part.rot)), Math.sin(rad(part.rot))];
        const abs = (x, y) => [part.x + x * c + y * sn, part.y - x * sn + y * c];
        if ((l === 0 && !part.back) || (l === n - 1 && part.back)) {
          const [bx0, by0, bx1, by1] = part.body;
          const picked = this.selection && this.selection.has(data.parts.indexOf(part));
          g.strokeStyle = picked ? '#35b8ff' : part.locked ? '#e0b040' : '#2c3a55';
          g.lineWidth = picked || part.locked ? 0.22 : 0.08;
          g.beginPath();
          [[bx0, by0], [bx1, by0], [bx1, by1], [bx0, by1]].forEach(([x, y], i) => {
            const q = abs(x, y);
            i ? g.lineTo(q[0], q[1]) : g.moveTo(q[0], q[1]);
          });
          g.closePath();
          g.stroke();
          // Reference (and part number, when it fits) inside the outline, never upside down.
          const [bw, bd] = [bx1 - bx0, by1 - by0];
          const upright = bd > bw * 1.15;
          const [long, short] = upright ? [bd, bw] : [bw, bd];
          const size = (text, share) => Math.min(short * share, (long * 0.88) / (text.length * 0.62), 2.2);
          let mpn = part.mpn || '';
          if (mpn && size(mpn, 0.24) * s < 6 * dpr) mpn = '';
          const fs = size(part.ref || '', mpn ? 0.36 : 0.5);
          if (this.labels !== false && part.ref && fs * s >= 6 * dpr) {
            const c0 = abs((bx0 + bx1) / 2, (by0 + by1) / 2);
            let a = -rad(part.rot) + (upright ? -Math.PI / 2 : 0);
            a = Math.atan2(Math.sin(a), Math.cos(a));
            if (a > Math.PI / 2 + 1e-6 || a < -Math.PI / 2 - 1e-6) a += Math.PI;
            g.save();
            g.translate(c0[0], c0[1]);
            g.rotate(a);
            g.scale(1 / s, 1 / s);
            g.textAlign = 'center';
            g.textBaseline = 'middle';
            g.fillStyle = 'rgba(223, 230, 243, 0.62)';
            g.font = `600 ${fs * s}px system-ui, sans-serif`;
            g.fillText(part.ref, 0, mpn ? -short * 0.14 * s : 0);
            if (mpn) {
              g.fillStyle = 'rgba(139, 151, 173, 0.7)';
              g.font = `${size(mpn, 0.24) * s}px system-ui, sans-serif`;
              g.fillText(mpn, 0, short * 0.22 * s);
            }
            g.restore();
          }
          if (part.pin1 && (part.pads.length >= 3 || /^(D|LED|U|Q)/.test(part.ref || ''))) {
            const q = abs(part.pin1[0], part.pin1[1]);
            g.fillStyle = '#ffffff';
            g.beginPath();
            g.arc(q[0], q[1], Math.max(0.12, Math.min(short * 0.06, 0.35)), 0, Math.PI * 2);
            g.fill();
          }
          if (part.locked) {
            // A locked part carries a brass corner, like a pin through it.
            const q = abs(bx0, by0);
            g.fillStyle = '#e0b040';
            g.beginPath();
            g.arc(q[0], q[1], Math.min(0.45, (bx1 - bx0) * 0.2), 0, Math.PI * 2);
            g.fill();
          }
        }
        for (const d of part.pads) {
          const [px, py, hx, hy, r, prot, mask, kind, , drill] = d;
          if (!(mask & bit)) continue;
          const q = abs(px, py);
          g.save();
          g.translate(q[0], q[1]);
          g.rotate(-rad(part.rot + prot));
          g.fillStyle = kind === 2 ? '#1c2230' : '#d9b45a';
          g.beginPath();
          g.roundRect(-hx, -hy, 2 * hx, 2 * hy, Math.min(r, hx, hy));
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
        g.fillStyle = '#e5e7eb';
        g.beginPath();
        g.arc(v[0], v[1], v[2] / 2, 0, Math.PI * 2);
        g.fill();
        g.fillStyle = '#0b0e14';
        g.beginPath();
        g.arc(v[0], v[1], v[3] / 2, 0, Math.PI * 2);
        g.fill();
      }
      g.fillStyle = 'rgba(255, 60, 60, 0.85)';
      for (const c of this.conflicts) {
        if (c[2] !== l) continue;
        g.beginPath();
        g.arc(c[0], c[1], 0.35, 0, Math.PI * 2);
        g.fill();
      }
      const role = (this.roles || data.roles || [])[l];
      p.label.innerHTML = `<b style="color:${color}">${p.name}</b>${role ? ` · ${role}` : ''} · ${length.toFixed(0)} mm`;
    });
  }
}
