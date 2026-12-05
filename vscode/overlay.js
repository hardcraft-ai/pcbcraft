// SPDX-License-Identifier: Apache-2.0
// Where the AI works, over the board in the VS Code tab: its pcbcraft commands tell the places
// they work on (engine/src/watch.rs), the extension hands them here as the event "ai". Rings,
// boxes, parts and nets are drawn over the 3D view while a command runs, fading when it is done,
// and a line for each in the corner.
(() => {
  // Where the AI works: rings, boxes, parts and nets drawn over the board while its commands run,
  // fading when they are done, and a line for each in the corner.
  const marks = new Map();
  // Marks the AI set for the person (pcbcraft highlight): they stay until set anew or cleared.
  let lit = null;
  let side;
  const esc = (s) => String(s).replace(/[<&]/g, (c) => (c === '<' ? '&lt;' : '&amp;'));
  const frameAt = (x, y, r) => window.pcbcraft?.view?.frameBox([x - 4 * r, y - 4 * r, x + 4 * r, y + 4 * r]);
  // The parts and nets marked lit as a search lights them, and the view moved to them.
  const lightUp = () => {
    const P = window.pcbcraft;
    const b = P?.board?.();
    if (!lit) return;
    // A tab just opened gets the marks before the board: try again shortly.
    if (!P?.finder || !b) return void setTimeout(lightUp, 800);
    const parts = lit.refs.map((r) => b.parts.findIndex((q) => q.ref === r)).filter((k) => k >= 0);
    const nets = lit.nets.map((n) => b.nets.indexOf(n)).filter((k) => k > 0);
    if (parts.length || nets.length) P.finder.show(parts, nets);
    else P.view.setFound([], []), P.flat?.setFound([], []);
  };
  const showList = () => {
    if (!side) return;
    const n = lit ? lit.marks.length + lit.refs.length + (lit.nets || []).length : 0;
    side.style.display = n ? 'block' : 'none';
    if (!n) return;
    const rows = lit.marks.map((m, i) => '<div data-i="' + i + '" style="cursor:pointer;padding:2px 4px"><b style="color:#fbbf24">' + (i + 1) + '</b> ' + esc(m.label || m.x.toFixed(2) + ', ' + m.y.toFixed(2)) + '</div>');
    const parts = lit.refs.map((r) => '<div data-r="' + esc(r) + '" style="cursor:pointer;padding:2px 4px"><b style="color:#fbbf24">▭</b> ' + esc(r) + '</div>');
    const nets = (lit.nets || []).map((r) => '<div style="padding:2px 4px"><b style="color:#fff1b8">~</b> ' + esc(r) + '</div>');
    side.innerHTML = '<div style="color:#fbbf24;margin-bottom:4px">' + esc(lit.title || 'Marked by the AI') + '</div>' + rows.join('') + parts.join('') + nets.join('');
  };
  // The project's notes (pcbcraft-notes.md): a pin on the board for each one tied to a part, a
  // point or an area, and a list in the corner.
  let notes = [];
  let notesBox;
  let notesOpen = false;
  const KIND = { decision: '#a78bfa', warn: '#f87171', open: '#38bdf8', measure: '#34d399', note: '#cbd5e1' };
  const where = (a) => {
    const n = a.split(',').map(Number);
    if (n.length === 2 && n.every(Number.isFinite)) return { x: n[0], y: n[1] };
    if (n.length === 4 && n.every(Number.isFinite)) return { x: (n[0] + n[2]) / 2, y: (n[1] + n[3]) / 2, area: n };
    const p = window.pcbcraft?.board?.()?.parts.find((q) => q.ref === a);
    return p ? { x: p.x, y: p.y, part: p } : null;
  };
  const showNotes = () => {
    if (!notesBox) return;
    notesBox.style.display = notes.length ? 'block' : 'none';
    if (!notes.length) return;
    const head = '<div data-h="1" style="cursor:pointer;color:#e5e7eb;font-weight:600">' + (notesOpen ? '▾' : '▸') + ' Notes ' + notes.length + '</div>';
    const rows = notesOpen
      ? notes.map((n, i) => '<div data-n="' + i + '" style="cursor:pointer;padding:3px 0;border-top:1px solid #1f2a44"><b style="color:' + (KIND[n.kind] || '#cbd5e1') + '">N' + n.id + ' ' + esc(n.kind) + '</b> <span style="opacity:.7">' + esc(n.about.join(' ')) + '</span><br>' + esc(n.text.split('\n')[0]) + '</div>')
      : [];
    notesBox.innerHTML = head + rows.join('');
  };
  window.__pcbcraftHost.on('notes', ({ payload }) => {
    notes = (payload || []).filter((n) => n.kind !== 'done');
    showNotes();
  });
  // The schematic beside (or another tab of the project) picked something: shown here, picked
  // too, and not told back.
  let quietProbe = false;
  window.__pcbcraftHost.on('probe', ({ payload }) => {
    const P = window.pcbcraft;
    const b = P?.board?.();
    if (!P?.finder || !b) return;
    const parts = (payload.refs || []).map((r) => b.parts.findIndex((q) => q.ref === r)).filter((k) => k >= 0);
    const nets = [];
    for (const n of payload.nets || []) {
      let k = b.nets.indexOf(n.name ?? n);
      // A net without a name of its own is named otherwise here: found by a pin on it.
      if (k <= 0 && n.ref) {
        const p = b.parts.find((q) => q.ref === n.ref);
        const i = p?.pins ? p.pins.indexOf(String(n.pin)) : -1;
        if (i >= 0) k = p.pads[i][8];
      }
      if (k > 0) nets.push(k);
    }
    quietProbe = true;
    try {
      P.view.select(-1);
      parts.forEach((k, i) => P.view.select(k, i > 0));
      P.finder.show(parts, nets);
    } finally {
      quietProbe = false;
    }
  });
  // What is picked here, told to the schematic beside: parts, and the net with one of its pins.
  const tellPick = () => {
    const P = window.pcbcraft;
    const b = P?.board?.();
    if (quietProbe || !b) return;
    const refs = [...P.view.selection].map((k) => b.parts[k]?.ref).filter(Boolean);
    const nets = [];
    const n = P.view.net?.net;
    if (n) {
      let pin = null;
      for (const p of b.parts) {
        const i = p.pads.findIndex((d) => d[8] === n);
        if (i >= 0) {
          pin = [p.ref, p.pins ? p.pins[i] : String(i + 1)];
          break;
        }
      }
      nets.push({ name: b.nets[n], ref: pin?.[0], pin: pin?.[1] });
    }
    window.__pcbcraftHost.post({ type: 'probe', refs, nets });
  };
  window.addEventListener('DOMContentLoaded', () => {
    const P = window.pcbcraft;
    if (!P?.view) return;
    const sel = P.view.onSelect;
    P.view.onSelect = (i) => {
      sel(i);
      tellPick();
    };
    for (const v of [P.view, P.flat]) {
      const on = v.onNet;
      v.onNet = (hit) => {
        on(hit);
        setTimeout(tellPick, 0);
      };
    }
  });
  window.__pcbcraftHost.on('ai', ({ payload: j }) => {
    if (j.highlight) {
      lit = { title: j.title || '', marks: j.marks || [], refs: j.refs || [], nets: j.nets || [] };
      showList();
      lightUp();
      return;
    }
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
    // Above the page's status line, however tall it has grown.
    const bar = document.getElementById('status');
    feed.style.bottom = (bar && bar.offsetHeight ? 10 + bar.offsetHeight + 6 : 56) + 'px';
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
    feed.style.cssText = 'position:absolute;left:10px;bottom:56px;z-index:6;pointer-events:none;font:12px ui-monospace,monospace;color:#7dd3fc;text-shadow:0 1px 2px #000';
    main.appendChild(feed);
    const bar = document.getElementById('status');
    if (bar && window.ResizeObserver) new ResizeObserver(list).observe(bar);
    side = document.createElement('div');
    side.style.cssText = 'position:absolute;right:10px;top:52px;z-index:6;max-height:60%;overflow:auto;display:none;background:rgba(11,16,32,.85);border:1px solid #33415c;border-radius:6px;padding:6px 8px;font:12px ui-sans-serif,system-ui,sans-serif;color:#e5e7eb;max-width:280px';
    main.appendChild(side);
    side.addEventListener('click', (e) => {
      const d = e.target.closest('[data-i],[data-r]');
      if (!d || !lit) return;
      if (d.dataset.i != null) {
        const m = lit.marks[+d.dataset.i];
        frameAt(m.x, m.y, m.r);
      } else {
        const p = window.pcbcraft?.board?.()?.parts.find((q) => q.ref === d.dataset.r);
        if (p) frameAt(p.x, p.y, Math.max(1.5, (p.body[2] - p.body[0]) / 2));
      }
    });
    showList();
    notesBox = document.createElement('div');
    notesBox.style.cssText = 'position:absolute;left:10px;top:52px;z-index:6;max-height:50%;overflow:auto;display:none;background:rgba(11,16,32,.85);border:1px solid #33415c;border-radius:6px;padding:6px 8px;font:12px ui-sans-serif,system-ui,sans-serif;color:#e5e7eb;max-width:300px';
    main.appendChild(notesBox);
    notesBox.addEventListener('click', (e) => {
      if (e.target.closest('[data-h]')) {
        notesOpen = !notesOpen;
        return showNotes();
      }
      const d = e.target.closest('[data-n]');
      const n = d && notes[+d.dataset.n];
      const w = n && n.about.map(where).find(Boolean);
      if (w) frameAt(w.x, w.y, w.area ? Math.max(1.5, (w.area[2] - w.area[0]) / 4) : 2);
    });
    showNotes();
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
      if (!b || flat || (!marks.size && !lit && !notes.length)) return;
      const cam = P.view.camera;
      const lift = P.view.layerY ? P.view.layerY(0) + 0.05 : 0.8;
      const v = cam.position.clone();
      const to = (x, y) => {
        v.set(x, lift, y).project(cam);
        return v.z > 1 ? null : [((v.x + 1) / 2) * W, ((1 - v.y) / 2) * H];
      };
      const now = performance.now();
      const partPoly = (p) => {
        const [a0, b0, a1, b1] = p.body;
        const rad = (p.rot * Math.PI) / 180, s = Math.sin(rad), c = Math.cos(rad);
        return [[a0, b0], [a1, b0], [a1, b1], [a0, b1]].map(([lx, ly]) => to(p.x + lx * c + ly * s, p.y - lx * s + ly * c));
      };
      // A pin for each note, in the colour of its kind; an area's outline dashed.
      g.font = 'bold 11px ui-sans-serif, system-ui, sans-serif';
      for (const n of notes) {
        const col = KIND[n.kind] || '#cbd5e1';
        for (const a of n.about) {
          const w = where(a);
          if (!w) continue;
          if (w.area) {
            const [x0, y0, x1, y1] = w.area;
            const q = [to(x0, y0), to(x1, y0), to(x1, y1), to(x0, y1)];
            if (q.every(Boolean)) {
              g.setLineDash([5, 4]);
              g.strokeStyle = col;
              g.lineWidth = 1.5;
              g.beginPath();
              q.forEach((p, i) => (i ? g.lineTo(p[0], p[1]) : g.moveTo(p[0], p[1])));
              g.closePath();
              g.stroke();
              g.setLineDash([]);
            }
          }
          const c = to(w.x, w.y);
          if (!c) continue;
          const label = 'N' + n.id;
          const tw = g.measureText(label).width + 8;
          g.fillStyle = 'rgba(11,16,32,0.85)';
          g.strokeStyle = col;
          g.lineWidth = 1.5;
          g.beginPath();
          g.moveTo(c[0], c[1]);
          g.lineTo(c[0] + 6, c[1] - 10);
          g.stroke();
          g.fillRect(c[0] + 6, c[1] - 24, tw, 15);
          g.strokeRect(c[0] + 6, c[1] - 24, tw, 15);
          g.fillStyle = col;
          g.fillText(label, c[0] + 10, c[1] - 12);
          g.beginPath();
          g.arc(c[0], c[1], 2.5, 0, 2 * Math.PI);
          g.fill();
        }
      }
      if (lit) {
        const breathe = 0.75 + 0.25 * Math.sin(now / 400);
        g.strokeStyle = 'rgba(251,191,36,' + breathe + ')';
        g.fillStyle = 'rgba(251,191,36,0.10)';
        g.lineWidth = 2;
        g.font = 'bold 12px ui-sans-serif, system-ui, sans-serif';
        lit.marks.forEach((m, i) => {
          const c = to(m.x, m.y), e = to(m.x + m.r, m.y);
          if (!c || !e) return;
          const rr = Math.max(8, Math.hypot(e[0] - c[0], e[1] - c[1]));
          g.beginPath();
          g.arc(c[0], c[1], rr, 0, 2 * Math.PI);
          g.fill();
          g.stroke();
          g.fillStyle = 'rgba(11,16,32,0.85)';
          g.fillRect(c[0] + rr * 0.7, c[1] - rr * 0.7 - 15, 20, 15);
          g.fillStyle = '#fbbf24';
          g.fillText(String(i + 1), c[0] + rr * 0.7 + 4, c[1] - rr * 0.7 - 3);
          g.fillStyle = 'rgba(251,191,36,0.10)';
        });
        for (const r of lit.refs) {
          const p = b.parts.find((q) => q.ref === r);
          if (!p) continue;
          const s = partPoly(p);
          if (s.some((q) => !q)) continue;
          g.beginPath();
          s.forEach((q, i) => (i ? g.lineTo(q[0], q[1]) : g.moveTo(q[0], q[1])));
          g.closePath();
          g.fill();
          g.stroke();
        }
      }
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

// The view kept over a reload of the window: the camera, the mode, the layers and buttons shown
// and the mask, saved by the extension for this board and set again when the board is first shown.
(() => {
  const host = window.__pcbcraftHost;
  const TOGGLES = ['t_parts', 't_labels', 't_nets', 't_classes', 't_air'];
  const $ = (id) => document.getElementById(id);
  const on = (el) => !!el && el.classList.contains('on');
  let wanted = null;
  let restored = false;
  let last = '';
  const now = () => {
    const v = window.pcbcraft?.view;
    if (!v || !v.data) return null;
    const c = v.camera.position, t = v.controls.target;
    return {
      cam: [c.x, c.y, c.z].map((n) => +n.toFixed(3)),
      target: [t.x, t.y, t.z].map((n) => +n.toFixed(3)),
      mode: document.querySelector('[data-mode].on')?.dataset.mode || 'real',
      toggles: Object.fromEntries(TOGGLES.map((id) => [id, on($(id))])),
      layers: [...document.querySelectorAll('#layerbtns button')].map(on),
      mask: $('t_mask')?.value,
    };
  };
  const apply = (s) => {
    const v = window.pcbcraft?.view;
    if (s.mask && $('t_mask') && $('t_mask').value !== s.mask) {
      $('t_mask').value = s.mask;
      $('t_mask').dispatchEvent(new Event('change'));
    }
    for (const id of TOGGLES) if (id in (s.toggles || {}) && on($(id)) !== s.toggles[id]) $(id)?.click();
    const lb = [...document.querySelectorAll('#layerbtns button')];
    if (s.layers && s.layers.length === lb.length) lb.forEach((b, i) => on(b) !== s.layers[i] && b.click());
    if (s.mode && document.querySelector('[data-mode].on')?.dataset.mode !== s.mode) document.querySelector('[data-mode="' + s.mode + '"]')?.click();
    if (v && s.cam && s.target) {
      v.camera.position.set(...s.cam);
      v.controls.target.set(...s.target);
      v.controls.update();
    }
  };
  host.on('view_state', ({ payload }) => (wanted = payload));
  // Asked when the page is up, so the answer is not lost before it listens.
  window.addEventListener('DOMContentLoaded', () => host.post({ type: 'view_ask' }));
  let since = 0;
  setInterval(() => {
    const v = window.pcbcraft?.view;
    if (!v || !v.data) return;
    if (!restored) {
      // The board is up: once it has settled and the kept view has come, the view as it was left.
      since ||= Date.now();
      if (!wanted && Date.now() - since < 3000) return;
      restored = true;
      setTimeout(() => {
        if (wanted && wanted.cam) apply(wanted);
        last = JSON.stringify(now());
      }, 400);
      return;
    }
    const s = now();
    const j = JSON.stringify(s);
    if (s && j !== last) {
      last = j;
      host.post({ type: 'view_state', state: s });
    }
  }, 1000);
})();
