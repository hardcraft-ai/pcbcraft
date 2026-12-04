// SPDX-License-Identifier: Apache-2.0
// Where the AI works, over the board in the VS Code tab: its pcbcraft commands tell the places
// they work on (engine/src/watch.rs), the extension hands them here as the event "ai". Rings,
// boxes, parts and nets are drawn over the 3D view while a command runs, fading when it is done,
// and a line for each in the corner.
(() => {
  // Where the AI works: rings, boxes, parts and nets drawn over the board while its commands run,
  // fading when they are done, and a line for each in the corner.
  const marks = new Map();
  window.__pcbcraftHost.on('ai', ({ payload: j }) => {
    const now = performance.now();
    if (j.done) {
      const m = marks.get(j.id);
      if (m) Object.assign(m, { end: now, ok: j.ok });
    } else marks.set(j.id, { j, start: now, end: null, ok: null });
    list();
  });
  let feed;
  const list = () => {
    if (!feed) return;
    const rows = [...marks.values()].slice(-5).reverse();
    feed.innerHTML = rows.map((m) => `<div style="opacity:${m.end ? 0.6 : 1}">${m.end ? (m.ok ? '✓' : '✗') : '◌'} AI · ${m.j.text.replace(/[<&]/g, (c) => (c === '<' ? '&lt;' : '&amp;'))}${m.end ? ` <span style="opacity:.6">${((m.end - m.start) / 1000).toFixed(1)} s</span>` : ''}</div>`).join('');
  };
  window.addEventListener('DOMContentLoaded', () => {
    const main = document.querySelector('main');
    const view = document.getElementById('view');
    if (!main || !view) return;
    const cv = document.createElement('canvas');
    cv.style.cssText = 'position:absolute;inset:0;width:100%;height:100%;pointer-events:none;z-index:5';
    main.appendChild(cv);
    feed = document.createElement('div');
    feed.style.cssText = 'position:absolute;left:10px;bottom:34px;z-index:6;pointer-events:none;font:12px ui-monospace,monospace;color:#7dd3fc;text-shadow:0 1px 2px #000';
    main.appendChild(feed);
    const g = cv.getContext('2d');
    const frame = () => {
      requestAnimationFrame(frame);
      const dpr = window.devicePixelRatio || 1;
      const W = view.clientWidth, H = view.clientHeight;
      if (cv.width !== Math.round(W * dpr) || cv.height !== Math.round(H * dpr)) {
        cv.width = Math.round(W * dpr);
        cv.height = Math.round(H * dpr);
      }
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.clearRect(0, 0, W, H);
      const P = window.pcbcraft;
      const b = P?.board?.();
      const flat = document.querySelector('[data-mode="flat"]')?.classList.contains('on');
      if (!b || flat || !marks.size) return;
      const cam = P.view.camera;
      const lift = P.view.layerY ? P.view.layerY(0) + 0.05 : 0.8;
      const v = cam.position.clone();
      const to = (x, y) => {
        v.set(x, lift, y).project(cam);
        return v.z > 1 ? null : [((v.x + 1) / 2) * W, ((1 - v.y) / 2) * H];
      };
      const now = performance.now();
      for (const [id, m] of marks) {
        const fade = m.end ? 1 - (now - m.end) / 5000 : 1;
        if (fade <= 0) {
          marks.delete(id);
          list();
          continue;
        }
        const pulse = m.end ? 1 : 0.65 + 0.35 * Math.sin((now - m.start) / 180);
        const col = m.end == null ? '56,189,248' : m.ok ? '74,222,128' : '248,113,113';
        g.strokeStyle = `rgba(${col},${0.95 * fade * pulse})`;
        g.fillStyle = `rgba(${col},${0.12 * fade})`;
        g.lineWidth = 2;
        let label = null;
        const poly = (pts) => {
          const s = pts.map((p) => to(p[0], p[1]));
          if (s.some((p) => !p)) return;
          g.beginPath();
          s.forEach((p, i) => (i ? g.lineTo(p[0], p[1]) : g.moveTo(p[0], p[1])));
          g.closePath();
          g.fill();
          g.stroke();
          label ||= s.reduce((a, p) => (p[1] < a[1] ? p : a));
        };
        for (const [x, y, r] of m.j.at || []) {
          const c = to(x, y), e = to(x + r, y);
          if (!c || !e) continue;
          g.beginPath();
          g.arc(c[0], c[1], Math.max(6, Math.hypot(e[0] - c[0], e[1] - c[1])), 0, 2 * Math.PI);
          g.fill();
          g.stroke();
          label ||= [c[0], c[1] - Math.hypot(e[0] - c[0], e[1] - c[1])];
        }
        for (const [x0, y0, x1, y1] of m.j.boxes || []) poly([[x0, y0], [x1, y0], [x1, y1], [x0, y1]]);
        for (const r of m.j.refs || []) {
          const p = b.parts.find((q) => q.ref === r);
          if (!p) continue;
          const [a0, b0, a1, b1] = p.body;
          const rad = (p.rot * Math.PI) / 180, s = Math.sin(rad), c = Math.cos(rad);
          poly([[a0, b0], [a1, b0], [a1, b1], [a0, b1]].map(([lx, ly]) => [p.x + lx * c + ly * s, p.y - lx * s + ly * c]));
        }
        const nets = (m.j.nets || []).map((n) => b.nets.indexOf(n)).filter((k) => k > 0);
        if (nets.length) {
          g.lineWidth = 3;
          let n = 0;
          for (const t of b.tracks || []) {
            if (!nets.includes(t[6]) || n++ > 1500) continue;
            const p = to(t[0], t[1]), q = to(t[2], t[3]);
            if (!p || !q) continue;
            g.beginPath();
            g.moveTo(p[0], p[1]);
            g.lineTo(q[0], q[1]);
            g.stroke();
            label ||= p;
          }
          for (const p of b.parts) for (const d of p.pads || []) {
            if (!nets.includes(d[8])) continue;
            const rad = (p.rot * Math.PI) / 180, s = Math.sin(rad), c = Math.cos(rad);
            const at = to(p.x + d[0] * c + d[1] * s, p.y - d[0] * s + d[1] * c);
            if (!at) continue;
            g.beginPath();
            g.arc(at[0], at[1], 4, 0, 2 * Math.PI);
            g.stroke();
            label ||= at;
          }
        }
        if (label) {
          g.font = '12px ui-sans-serif, system-ui, sans-serif';
          const s = `AI · ${m.j.cmd}${m.end ? (m.ok ? ' ✓' : ' ✗') : ' …'}`;
          const w = g.measureText(s).width + 10;
          g.fillStyle = `rgba(11,16,32,${0.85 * fade})`;
          g.fillRect(label[0] - w / 2, label[1] - 26, w, 18);
          g.fillStyle = `rgba(${col},${fade})`;
          g.fillText(s, label[0] - w / 2 + 5, label[1] - 13);
        }
      }
    };
    requestAnimationFrame(frame);
  });
})();
