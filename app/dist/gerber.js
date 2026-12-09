// SPDX-License-Identifier: Apache-2.0
// Gerber (RS-274X) and Excellon drill files read into plain shapes, and a canvas that draws them:
// the board as made, from above or below, or layer by layer. Written for what KiCad and PCBCraft put
// out (macros, regions, arcs in multi-quadrant mode, dark and clear polarity, decimal drill files);
// what is not understood is counted in `skipped`, never guessed at.

// ---------------------------------------------------------------------------------------------
// Reading

const TOL = 0.003; // mm: how far a drawn arc may stray from the true one

/// Points along an arc from (x0,y0) to (x1,y1) round (cx,cy); the first point is left out.
function arcPoints(x0, y0, x1, y1, cx, cy, ccw) {
  const r = Math.hypot(x0 - cx, y0 - cy);
  let a0 = Math.atan2(y0 - cy, x0 - cx);
  let a1 = Math.atan2(y1 - cy, x1 - cx);
  let sweep = a1 - a0;
  if (ccw) { if (sweep <= 1e-9) sweep += 2 * Math.PI; } else if (sweep >= -1e-9) sweep -= 2 * Math.PI;
  const step = r > TOL ? 2 * Math.acos(Math.max(-1, 1 - TOL / r)) : Math.PI / 4;
  const n = Math.min(720, Math.max(4, Math.ceil(Math.abs(sweep) / step)));
  const out = [];
  for (let i = 1; i < n; i++) {
    const a = a0 + (sweep * i) / n;
    out.push(cx + r * Math.cos(a), cy + r * Math.sin(a));
  }
  out.push(x1, y1);
  return out;
}

const circlePoly = (x, y, r, n = 48) => {
  const p = [];
  for (let i = 0; i < n; i++) p.push(x + r * Math.cos((2 * Math.PI * i) / n), y + r * Math.sin((2 * Math.PI * i) / n));
  return p;
};

const rotPts = (pts, deg) => {
  if (!deg) return pts;
  const a = (deg * Math.PI) / 180, c = Math.cos(a), s = Math.sin(a);
  const out = new Array(pts.length);
  for (let i = 0; i < pts.length; i += 2) { out[i] = pts[i] * c - pts[i + 1] * s; out[i + 1] = pts[i] * s + pts[i + 1] * c; }
  return out;
};

/// Arithmetic of aperture macros: numbers, $n, + - x / and brackets.
function evalExpr(src, vars) {
  const s = src.replace(/\s+/g, '');
  let i = 0;
  const num = () => {
    if (s[i] === '(') { i++; const v = sum(); i++; return v; }
    if (s[i] === '-') { i++; return -num(); }
    if (s[i] === '+') { i++; return num(); }
    if (s[i] === '$') { const m = /^\$(\d+)/.exec(s.slice(i)); i += m[0].length; return vars[+m[1]] ?? 0; }
    const m = /^\d*\.?\d+(e[+-]?\d+)?|^\d+\./i.exec(s.slice(i));
    if (!m) throw new Error(`macro: cannot read "${s}"`);
    i += m[0].length;
    return parseFloat(m[0]);
  };
  const prod = () => {
    let v = num();
    while (s[i] === 'x' || s[i] === 'X' || s[i] === '/') { const o = s[i++]; const w = num(); v = o === '/' ? v / w : v * w; }
    return v;
  };
  const sum = () => {
    let v = prod();
    while (s[i] === '+' || s[i] === '-') { const o = s[i++]; const w = prod(); v = o === '+' ? v + w : v - w; }
    return v;
  };
  const v = sum();
  if (i < s.length) throw new Error(`macro: cannot read "${s}"`);
  return v;
}

/// A macro's shape for given parameters: polygons and circles round the flash point.
function macroShape(body, params) {
  const vars = [0, ...params];
  const shape = { polys: [], circles: [] };
  for (const raw of body) {
    const st = raw.trim();
    if (!st || st[0] === '0') continue; // comment
    const def = /^\$(\d+)=(.*)$/.exec(st);
    if (def) { vars[+def[1]] = evalExpr(def[2], vars); continue; }
    const m = st.split(',').map((p) => evalExpr(p, vars));
    const code = m[0];
    const on = m[1] !== 0;
    if (!on && code !== 7) continue; // clear parts inside a macro: KiCad does not write them
    if (code === 1) {
      const [, , d, x, y, rot = 0] = m;
      const [cx, cy] = rotPts([x, y], rot);
      shape.circles.push([cx, cy, d / 2]);
    } else if (code === 20) {
      const [, , w, x1, y1, x2, y2, rot = 0] = m;
      const dx = x2 - x1, dy = y2 - y1, l = Math.hypot(dx, dy) || 1;
      const nx = (-dy / l) * (w / 2), ny = (dx / l) * (w / 2);
      shape.polys.push(rotPts([x1 + nx, y1 + ny, x2 + nx, y2 + ny, x2 - nx, y2 - ny, x1 - nx, y1 - ny], rot));
    } else if (code === 21) {
      const [, , w, h, x, y, rot = 0] = m;
      shape.polys.push(rotPts([x - w / 2, y - h / 2, x + w / 2, y - h / 2, x + w / 2, y + h / 2, x - w / 2, y + h / 2], rot));
    } else if (code === 4) {
      const n = m[2];
      const pts = m.slice(3, 3 + 2 * (n + 1));
      shape.polys.push(rotPts(pts, m[3 + 2 * (n + 1)] || 0));
    } else if (code === 5) {
      const [, , n, x, y, d, rot = 0] = m;
      const p = [];
      for (let k = 0; k < n; k++) p.push(x + (d / 2) * Math.cos((2 * Math.PI * k) / n), y + (d / 2) * Math.sin((2 * Math.PI * k) / n));
      shape.polys.push(rotPts(p, rot));
    } else if (code === 7) {
      // Thermal: a ring cut by a cross; drawn as its four quarters.
      const [, x, y, od, id, gap, rot = 0] = m;
      for (let q = 0; q < 4; q++) {
        const p = [];
        const a0 = (q * Math.PI) / 2, a1 = a0 + Math.PI / 2;
        const ga = Math.asin(Math.min(1, gap / od)), gi = Math.asin(Math.min(1, gap / Math.max(id, 1e-9)));
        for (let k = 0; k <= 12; k++) { const a = a0 + ga + ((a1 - a0 - 2 * ga) * k) / 12; p.push(x + (od / 2) * Math.cos(a), y + (od / 2) * Math.sin(a)); }
        for (let k = 12; k >= 0; k--) { const a = a0 + gi + ((a1 - a0 - 2 * gi) * k) / 12; p.push(x + (id / 2) * Math.cos(a), y + (id / 2) * Math.sin(a)); }
        shape.polys.push(rotPts(p, rot));
      }
    }
  }
  return shape;
}

/// A standard aperture's shape (C, R, O, P); `round` is its width when it is a circle.
function standardShape(t, p) {
  const shape = { polys: [], circles: [], round: null, w: 0, h: 0 };
  const hole = (d) => { if (d > 0) shape.circles.push([0, 0, d / 2, true]); };
  if (t === 'C') {
    shape.round = p[0];
    shape.w = shape.h = p[0];
    if (p[0] > 0) shape.circles.push([0, 0, p[0] / 2]);
    hole(p[1]);
  } else if (t === 'R') {
    const [w, h] = p;
    shape.w = w; shape.h = h;
    shape.polys.push([-w / 2, -h / 2, w / 2, -h / 2, w / 2, h / 2, -w / 2, h / 2]);
    hole(p[2]);
  } else if (t === 'O') {
    const [w, h] = p;
    shape.w = w; shape.h = h;
    const r = Math.min(w, h) / 2;
    const pts = [];
    if (w >= h) {
      const c = w / 2 - r;
      for (let k = 0; k <= 16; k++) { const a = -Math.PI / 2 + (Math.PI * k) / 16; pts.push(c + r * Math.cos(a), r * Math.sin(a)); }
      for (let k = 0; k <= 16; k++) { const a = Math.PI / 2 + (Math.PI * k) / 16; pts.push(-c + r * Math.cos(a), r * Math.sin(a)); }
    } else {
      const c = h / 2 - r;
      for (let k = 0; k <= 16; k++) { const a = (Math.PI * k) / 16; pts.push(r * Math.cos(a), c + r * Math.sin(a)); }
      for (let k = 0; k <= 16; k++) { const a = Math.PI + (Math.PI * k) / 16; pts.push(r * Math.cos(a), -c + r * Math.sin(a)); }
    }
    shape.polys.push(pts);
    hole(p[2]);
  } else if (t === 'P') {
    const [d, n, rot = 0] = p;
    shape.w = shape.h = d;
    const pts = [];
    for (let k = 0; k < n; k++) pts.push((d / 2) * Math.cos((2 * Math.PI * k) / n), (d / 2) * Math.sin((2 * Math.PI * k) / n));
    shape.polys.push(rotPts(pts, rot));
    hole(p[3]);
  }
  return shape;
}

/// The convex hull of points (x,y,x,y…), as the same kind of list.
function hull(pts) {
  const p = [];
  for (let i = 0; i < pts.length; i += 2) p.push([pts[i], pts[i + 1]]);
  p.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const cross = (o, a, b) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
  const lo = [], hi = [];
  for (const q of p) { while (lo.length >= 2 && cross(lo[lo.length - 2], lo[lo.length - 1], q) <= 0) lo.pop(); lo.push(q); }
  for (let i = p.length - 1; i >= 0; i--) { const q = p[i]; while (hi.length >= 2 && cross(hi[hi.length - 2], hi[hi.length - 1], q) <= 0) hi.pop(); hi.push(q); }
  return [...lo.slice(0, -1), ...hi.slice(0, -1)].flat();
}

/// Split a Gerber file into its statements: [extended?, text].
function statements(text) {
  const out = [];
  let i = 0;
  const n = text.length;
  while (i < n) {
    const c = text[i];
    if (c === ' ' || c === '\n' || c === '\r' || c === '\t') { i++; continue; }
    if (c === '%') {
      const end = text.indexOf('%', i + 1);
      if (end < 0) break;
      const body = text.slice(i + 1, end).replace(/[\r\n]/g, '');
      // A macro keeps its statements together; other extended blocks are one statement each.
      if (body.startsWith('AM')) out.push([true, body]);
      else for (const b of body.split('*')) if (b.trim()) out.push([true, b.trim()]);
      i = end + 1;
      continue;
    }
    const end = text.indexOf('*', i);
    if (end < 0) break;
    out.push([false, text.slice(i, end).replace(/[\r\n]/g, '')]);
    i = end + 1;
  }
  return out;
}

/// A Gerber file as shapes. Groups follow one another in the polarity they are drawn in:
/// { dark, strokes: Map(width → [[x,y,x,y…]]), polys: [[x,y…]], circles: [[x,y,r,hole]] }.
export function parseGerber(text) {
  const g = { kind: 'gerber', func: null, unit: 'mm', groups: [], skipped: [], bbox: [Infinity, Infinity, -Infinity, -Infinity] };
  let dec = 6, scale = 1, inch = false;
  const macros = {};
  const aps = {};
  let ap = null;
  let x = 0, y = 0;
  let interp = 1; // 1 line, 2 clockwise, 3 counter-clockwise
  let dcode = 2;
  let region = null; // contours being drawn in G36…G37
  let contour = null;
  let run = null; // the stroke being drawn on, so joined lines become one
  let group = null;
  const skip = (s) => { if (g.skipped.length < 50) g.skipped.push(s); };
  const grp = (dark) => {
    if (!group || group.dark !== dark) { group = { dark, strokes: new Map(), polys: [], circles: [] }; g.groups.push(group); run = null; }
    return group;
  };
  let dark = true;
  const grow = (px, py, r = 0) => {
    const b = g.bbox;
    if (px - r < b[0]) b[0] = px - r;
    if (py - r < b[1]) b[1] = py - r;
    if (px + r > b[2]) b[2] = px + r;
    if (py + r > b[3]) b[3] = py + r;
  };
  const coord = (v) => (v.includes('.') ? parseFloat(v) : parseInt(v, 10) / 10 ** dec) * scale;
  const endContour = () => {
    if (contour && contour.length >= 6) region.push(contour);
    contour = null;
  };

  for (const [ext, st] of statements(text)) {
    if (ext) {
      if (st.startsWith('FS')) {
        const m = /X(\d)(\d)/.exec(st);
        if (m) dec = +m[2];
      } else if (st.startsWith('MO')) {
        inch = st.startsWith('MOIN');
        scale = inch ? 25.4 : 1;
      } else if (st.startsWith('AM')) {
        const parts = st.split('*');
        macros[parts[0].slice(2)] = parts.slice(1);
      } else if (st.startsWith('AD')) {
        const m = /^ADD(\d+)([^,]+),?(.*)$/.exec(st);
        if (!m) { skip(st); continue; }
        const params = m[3] ? m[3].split('X').map((v) => parseFloat(v) * scale) : [];
        const name = m[2];
        if (['C', 'R', 'O', 'P'].includes(name)) {
          if (name === 'P') { params[1] /= scale; if (params[2] !== undefined) params[2] /= scale; }
          aps[m[1]] = standardShape(name, params);
        } else if (macros[name]) {
          // Macro parameters are in the file's unit; scale the shape after.
          const raw = m[3] ? m[3].split('X').map(parseFloat) : [];
          const s = macroShape(macros[name], raw);
          if (scale !== 1) { s.polys = s.polys.map((p) => p.map((v) => v * scale)); s.circles = s.circles.map((c) => [c[0] * scale, c[1] * scale, c[2] * scale]); }
          aps[m[1]] = { ...s, round: null };
        } else skip(st);
      } else if (st.startsWith('LP')) {
        dark = st[2] !== 'C';
        run = null;
      } else if (st.startsWith('TF.FileFunction')) {
        g.func = st.slice('TF.FileFunction,'.length);
      } else if (/^(TF|TA|TO|TD|IN|IP|LN|SR|OF|AS|IR|MI|SF|LM|LR|LS)/.test(st)) {
        // attributes and names: nothing to draw
        if (/^SR[XY]/.test(st) || /^L[MRS]/.test(st)) skip(st);
      } else skip(st);
      continue;
    }
    if (st.startsWith('G04')) {
      const m = /TF\.FileFunction,(.*)$/.exec(st);
      if (m) g.func = m[1];
      continue;
    }
    if (st === 'M02' || st === 'M00' || st === 'M01') break;
    let nx = x, ny = y, i = 0, j = 0, moved = false, dSeen = null;
    for (const m of st.matchAll(/([GDXYIJ])([+-]?[\d.]+)/g)) {
      const v = m[2];
      switch (m[1]) {
        case 'G': {
          const c = +v;
          if (c === 1 || c === 2 || c === 3) interp = c;
          else if (c === 36) { region = []; contour = null; run = null; }
          else if (c === 37) {
            endContour();
            const gr = grp(dark);
            for (const c2 of region) gr.polys.push(c2);
            region = null;
          } else if (c === 74) skip('G74 single-quadrant arcs');
          // G75, G70/G71 (old units), G90/G91, G54/G55: nothing to keep
          else if (c === 70) { scale = 25.4; } else if (c === 71) scale = 1;
          break;
        }
        case 'D': {
          const c = +v;
          if (c >= 10) { ap = aps[v.replace(/^0+/, '')] || aps[String(c)]; run = null; if (!ap) skip(`D${v} not defined`); } else dSeen = c;
          break;
        }
        case 'X': nx = coord(v); moved = true; break;
        case 'Y': ny = coord(v); moved = true; break;
        case 'I': i = coord(v); break;
        case 'J': j = coord(v); break;
      }
    }
    if (dSeen !== null) dcode = dSeen;
    else if (!moved) continue;
    if (dcode === 2) {
      if (region) { endContour(); contour = [nx, ny]; }
      run = null;
    } else if (dcode === 1) {
      const pts = interp === 1 ? [nx, ny] : arcPoints(x, y, nx, ny, x + i, y + j, interp === 3);
      if (region) {
        if (!contour) contour = [x, y];
        contour.push(...pts);
        for (let k = 0; k < pts.length; k += 2) grow(pts[k], pts[k + 1]);
      } else if (ap) {
        const gr = grp(dark);
        if (ap.round !== null) {
          if (ap.round > 0) {
            if (run && run.w === ap.round && run.pts[run.pts.length - 2] === x && run.pts[run.pts.length - 1] === y) run.pts.push(...pts);
            else {
              run = { w: ap.round, pts: [x, y, ...pts] };
              if (!gr.strokes.has(run.w)) gr.strokes.set(run.w, []);
              gr.strokes.get(run.w).push(run.pts);
            }
            grow(x, y, ap.round / 2);
            for (let k = 0; k < pts.length; k += 2) grow(pts[k], pts[k + 1], ap.round / 2);
          }
        } else {
          // A drawn rectangle or other shape: the area it sweeps, piece by piece.
          let px = x, py = y;
          for (let k = 0; k < pts.length; k += 2) {
            const all = [];
            for (const poly of ap.polys) for (let q = 0; q < poly.length; q += 2) all.push(poly[q] + px, poly[q + 1] + py, poly[q] + pts[k], poly[q + 1] + pts[k + 1]);
            for (const c of ap.circles) for (let q = 0; q < 8; q++) { const a = (q * Math.PI) / 4; all.push(c[0] + px + c[2] * Math.cos(a), c[1] + py + c[2] * Math.sin(a), c[0] + pts[k] + c[2] * Math.cos(a), c[1] + pts[k + 1] + c[2] * Math.sin(a)); }
            if (all.length) gr.polys.push(hull(all));
            px = pts[k]; py = pts[k + 1];
            grow(px, py, Math.max(ap.w, ap.h) / 2);
          }
        }
      }
    } else if (dcode === 3 && ap) {
      const gr = grp(dark);
      for (const poly of ap.polys) {
        const p = new Array(poly.length);
        for (let k = 0; k < poly.length; k += 2) { p[k] = poly[k] + nx; p[k + 1] = poly[k + 1] + ny; grow(p[k], p[k + 1]); }
        gr.polys.push(p);
      }
      for (const c of ap.circles) { gr.circles.push([c[0] + nx, c[1] + ny, c[2], !!c[3]]); grow(c[0] + nx, c[1] + ny, c[2]); }
      run = null;
    }
    x = nx; y = ny;
  }
  return g;
}

/// An Excellon drill file: holes { x, y, d } and slots { x0, y0, x1, y1, d }.
export function parseDrill(text) {
  const out = { kind: 'drill', func: null, holes: [], slots: [], skipped: [], bbox: [Infinity, Infinity, -Infinity, -Infinity] };
  const tools = {};
  let tool = 0, scale = 1, intDiv = 1000, x = 0, y = 0, routing = false, down = false, mode = 5;
  const grow = (px, py, r) => {
    const b = out.bbox;
    b[0] = Math.min(b[0], px - r); b[1] = Math.min(b[1], py - r); b[2] = Math.max(b[2], px + r); b[3] = Math.max(b[3], py + r);
  };
  const val = (v) => (v.includes('.') ? parseFloat(v) : parseInt(v, 10) / intDiv) * scale;
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line) continue;
    if (line[0] === ';') {
      const m = /TF\.FileFunction,(.*)$/.exec(line);
      if (m) out.func = m[1];
      continue;
    }
    if (/^(METRIC|INCH)/.test(line)) {
      scale = line.startsWith('INCH') ? 25.4 : 1;
      const f = /(\d+)\.(\d+)/.exec(line);
      intDiv = f ? 10 ** f[2].length : line.startsWith('INCH') ? 10000 : 1000;
      continue;
    }
    const td = /^T(\d+)C([\d.]+)/.exec(line);
    if (td) { tools[+td[1]] = parseFloat(td[2]) * scale; continue; }
    const ts = /^T(\d+)$/.exec(line);
    if (ts) { tool = +ts[1]; continue; }
    if (line === 'M15') { down = true; continue; }
    if (line === 'M16' || line === 'M17') { down = false; continue; }
    if (/^G0?5/.test(line)) { routing = false; mode = 5; continue; }
    const d = tools[tool] || 0;
    const slot = /^(.*)G85(.*)$/.exec(line);
    if (slot) {
      const a = /X([+-]?[\d.]+)/.exec(slot[1]), b = /Y([+-]?[\d.]+)/.exec(slot[1]);
      const c = /X([+-]?[\d.]+)/.exec(slot[2]), e = /Y([+-]?[\d.]+)/.exec(slot[2]);
      const x0 = a ? val(a[1]) : x, y0 = b ? val(b[1]) : y;
      const x1 = c ? val(c[1]) : x0, y1 = e ? val(e[1]) : y0;
      out.slots.push({ x0, y0, x1, y1, d });
      grow(x0, y0, d / 2); grow(x1, y1, d / 2);
      x = x1; y = y1;
      continue;
    }
    const g = /^G0?([0-3])/.exec(line);
    if (g) { mode = +g[1]; routing = true; }
    const mx = /X([+-]?[\d.]+)/.exec(line), my = /Y([+-]?[\d.]+)/.exec(line);
    if (!mx && !my) {
      if (!/^(M48|M30|M95|%|G90|FMAT|G0?[0-3]|M7[12]|ICI|VER|FMAT)/.test(line)) { if (out.skipped.length < 50) out.skipped.push(line); }
      continue;
    }
    const nx = mx ? val(mx[1]) : x, ny = my ? val(my[1]) : y;
    if (routing && down && mode === 1) { out.slots.push({ x0: x, y0: y, x1: nx, y1: ny, d }); grow(nx, ny, d / 2); }
    else if (!routing) { out.holes.push({ x: nx, y: ny, d }); grow(nx, ny, d / 2); }
    x = nx; y = ny;
  }
  return out;
}

/// What a file is, from what it says of itself (FileFunction) or else its name.
/// { type: copper|mask|silk|paste|outline|drill|other, side: top|bottom|inner|all, n (copper layer
/// from the top, 1…), plated }
export function identify(name, data) {
  const f = (data?.func || '').toLowerCase();
  const nm = name.toLowerCase();
  const sideOf = (s) => (/top/.test(s) ? 'top' : /bot/.test(s) ? 'bottom' : 'inner');
  if (data?.kind === 'drill' || /\.(drl|xln|exc)$/.test(nm)) {
    return { type: 'drill', side: 'all', plated: !(/nonplated|npth/.test(f) || /npth/.test(nm)) };
  }
  if (f) {
    if (f.startsWith('copper')) {
      const m = /l(\d+)/.exec(f);
      return { type: 'copper', side: sideOf(f.split(',').pop()), n: m ? +m[1] : 0 };
    }
    if (f.startsWith('soldermask')) return { type: 'mask', side: sideOf(f) };
    if (f.startsWith('legend')) return { type: 'silk', side: sideOf(f) };
    if (f.startsWith('paste')) return { type: 'paste', side: sideOf(f) };
    if (f.startsWith('profile')) return { type: 'outline', side: 'all' };
  }
  const by = [
    [/(f[._]cu|\.gtl$)/, { type: 'copper', side: 'top', n: 1 }],
    [/(b[._]cu|\.gbl$)/, { type: 'copper', side: 'bottom', n: 99 }],
    [/(f[._]mask|\.gts$)/, { type: 'mask', side: 'top' }],
    [/(b[._]mask|\.gbs$)/, { type: 'mask', side: 'bottom' }],
    [/(f[._]silk|\.gto$)/, { type: 'silk', side: 'top' }],
    [/(b[._]silk|\.gbo$)/, { type: 'silk', side: 'bottom' }],
    [/(f[._]paste|\.gtp$)/, { type: 'paste', side: 'top' }],
    [/(b[._]paste|\.gbp$)/, { type: 'paste', side: 'bottom' }],
    [/(edge[._]cuts|\.gm1$|\.gko$|profile)/, { type: 'outline', side: 'all' }],
  ];
  for (const [re, what] of by) if (re.test(nm)) return { ...what };
  const inner = /in(\d+)[._]cu|\.g(\d+)$/.exec(nm);
  if (inner) return { type: 'copper', side: 'inner', n: 1 + +(inner[1] || inner[2]) };
  return { type: 'other', side: 'all' };
}

/// Closed loops of the board's outline, chained from its drawn lines: [[x,y,x,y…]].
export function outlineLoops(g) {
  const segs = [];
  for (const gr of g.groups) for (const list of gr.strokes.values()) for (const p of list) segs.push(p);
  const key = (x, y) => `${Math.round(x * 200)},${Math.round(y * 200)}`;
  const loops = [];
  const used = new Array(segs.length).fill(false);
  const ends = new Map();
  segs.forEach((p, i) => {
    for (const k of [key(p[0], p[1]), key(p[p.length - 2], p[p.length - 1])]) {
      if (!ends.has(k)) ends.set(k, []);
      ends.get(k).push(i);
    }
  });
  for (let s = 0; s < segs.length; s++) {
    if (used[s]) continue;
    used[s] = true;
    const loop = [...segs[s]];
    const start = key(loop[0], loop[1]);
    for (let guard = 0; guard < segs.length; guard++) {
      const k = key(loop[loop.length - 2], loop[loop.length - 1]);
      if (k === start && loop.length > 4) break;
      const next = (ends.get(k) || []).find((i) => !used[i]);
      if (next === undefined) break;
      used[next] = true;
      const p = segs[next];
      if (key(p[0], p[1]) === k) loop.push(...p.slice(2));
      else for (let q = p.length - 4; q >= 0; q -= 2) loop.push(p[q], p[q + 1]);
    }
    if (key(loop[0], loop[1]) === key(loop[loop.length - 2], loop[loop.length - 1]) && loop.length >= 8) loops.push(loop);
  }
  return loops;
}

// ---------------------------------------------------------------------------------------------
// Drawing

export const FINISH = { hasl: '#c9ccd1', enig: '#d8b45c' };
const MASK = { green: ['#1f6a3c', '#2c8a52'], black: ['#161a1d', '#2a3036'], blue: ['#1b3f8a', '#2a5bc0'], red: ['#8a1e1e', '#b83232'], white: ['#e6e8ea', '#f6f7f8'], purple: ['#4b2a7a', '#6a40a8'] };
const SUBSTRATE = '#b7a06a';
const SILK = { white: '#f4f4f0', black: '#141414' };

export const LAYER_COLOURS = {
  copper: ['#e05a47', '#3b82f6', '#22c55e', '#eab308', '#a855f7', '#06b6d4', '#f97316', '#ec4899'],
  mask: '#a3e635', silk: '#f5f5f5', paste: '#94a3b8', outline: '#facc15', drill: '#e2e8f0', other: '#cbd5e1',
};

/// Every outline of a group is filled on its own (as Gerber has it: a region's contours and an
/// aperture's primitives add up), so all of them go round the same way, and so do the circles.
/// Drawn the other way round, two overlapping parts of one rounded pad (its middle, its corner
/// circles) would cancel out under the nonzero rule and leave a hole.
function pathOf(gr) {
  const fill = new Path2D();
  for (const p of gr.polys) {
    let area = 0;
    for (let k = 0; k < p.length; k += 2) {
      const j = (k + 2) % p.length;
      area += p[k] * p[j + 1] - p[j] * p[k + 1];
    }
    const n = p.length / 2;
    const at = area >= 0 ? (i) => i : (i) => (n - i) % n;
    fill.moveTo(p[2 * at(0)], p[2 * at(0) + 1]);
    for (let i = 1; i < n; i++) fill.lineTo(p[2 * at(i)], p[2 * at(i) + 1]);
    fill.closePath();
  }
  for (const c of gr.circles) {
    fill.moveTo(c[0] + c[2], c[1]);
    fill.arc(c[0], c[1], c[2], 0, 2 * Math.PI, !!c[3]);
    fill.closePath();
  }
  const strokes = [];
  for (const [w, list] of gr.strokes) {
    const s = new Path2D();
    for (const p of list) {
      s.moveTo(p[0], p[1]);
      for (let k = 2; k < p.length; k += 2) s.lineTo(p[k], p[k + 1]);
      if (p.length === 2 || (p.length === 4 && p[0] === p[2] && p[1] === p[3])) s.lineTo(p[0] + 1e-6, p[1]);
    }
    strokes.push([w, s]);
  }
  return { dark: gr.dark, fill, strokes };
}

function drillPath(d) {
  const p = new Path2D();
  for (const h of d.holes) { p.moveTo(h.x + h.d / 2, h.y); p.arc(h.x, h.y, h.d / 2, 0, 2 * Math.PI); p.closePath(); }
  const slots = [];
  for (const s of d.slots) slots.push(s);
  return { holes: p, slots };
}

/// One layer of a file for the canvas: its shapes as Path2D, made once.
export class Layer {
  constructor(name, data) {
    this.name = name;
    this.data = data;
    this.what = identify(name, data);
    this.on = true;
    this.colour = LAYER_COLOURS[this.what.type] || LAYER_COLOURS.other;
    this._paths = null;
  }
  get paths() {
    if (!this._paths) this._paths = this.data.kind === 'drill' ? drillPath(this.data) : this.data.groups.map(pathOf);
    return this._paths;
  }
  /// Draw in one colour on a context whose transform is set; clear parts are cut out.
  draw(g, colour, scale) {
    if (this.data.kind === 'drill') {
      const { holes, slots } = this.paths;
      g.globalCompositeOperation = 'source-over';
      g.fillStyle = g.strokeStyle = colour;
      g.fill(holes);
      g.lineCap = 'round';
      for (const s of slots) { g.lineWidth = s.d; g.beginPath(); g.moveTo(s.x0, s.y0); g.lineTo(s.x1, s.y1); g.stroke(); }
      return;
    }
    g.lineCap = g.lineJoin = 'round';
    const min = 1 / scale; // a hair at least one pixel wide stays visible
    for (const p of this.paths) {
      g.globalCompositeOperation = p.dark ? 'source-over' : 'destination-out';
      g.fillStyle = g.strokeStyle = p.dark ? colour : '#000';
      g.fill(p.fill, 'nonzero');
      for (const [w, s] of p.strokes) { g.lineWidth = Math.max(w, min); g.stroke(s); }
    }
    g.globalCompositeOperation = 'source-over';
  }
}

/// The canvas: pan with the mouse, zoom with the wheel, double-click to see all.
/// mode: 'top' and 'bottom' as made; 'layers' each layer in its colour.
export class GerberView {
  constructor(canvas, { onPointer } = {}) {
    this.canvas = canvas;
    this.g = canvas.getContext('2d');
    this.layers = [];
    this.mode = 'top';
    this.mask = 'green';
    this.finish = 'hasl';
    this.silk = 'white';
    this.cx = 0; this.cy = 0; this.k = 10;
    this.onPointer = onPointer;
    this.offs = [0, 1, 2].map(() => document.createElement('canvas'));
    this.marks = []; // [{x, y, text}] drawn over the board
    let drag = null;
    canvas.addEventListener('pointerdown', (e) => { drag = { x: e.clientX, y: e.clientY, cx: this.cx, cy: this.cy, moved: false }; canvas.setPointerCapture(e.pointerId); });
    canvas.addEventListener('pointermove', (e) => {
      if (drag) {
        const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
        if (Math.abs(dx) + Math.abs(dy) > 3) drag.moved = true;
        this.cx = drag.cx - (this.flipX ? -dx : dx) / this.k;
        this.cy = drag.cy + dy / this.k;
        this.draw();
      }
      this.onPointer?.(this.toBoard(e), e, 'move');
    });
    canvas.addEventListener('pointerup', (e) => {
      if (drag && !drag.moved) this.onPointer?.(this.toBoard(e), e, 'click');
      drag = null;
    });
    canvas.addEventListener('wheel', (e) => {
      e.preventDefault();
      const before = this.toBoard(e);
      this.k *= Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.0015));
      this.k = Math.min(2000, Math.max(0.2, this.k));
      const after = this.toBoard(e);
      this.cx += before.x - after.x;
      this.cy += before.y - after.y;
      this.draw();
    }, { passive: false });
    canvas.addEventListener('dblclick', () => this.fit());
    new ResizeObserver(() => this.draw()).observe(canvas);
  }
  get flipX() { return this.mode === 'bottom'; }
  toBoard(e) {
    const r = this.canvas.getBoundingClientRect();
    const sx = e.clientX - r.left - r.width / 2, sy = e.clientY - r.top - r.height / 2;
    return { x: this.cx + (this.flipX ? -sx : sx) / this.k, y: this.cy - sy / this.k };
  }
  setLayers(layers) {
    this.layers = layers;
    const out = layers.find((l) => l.what.type === 'outline');
    this.loops = out ? outlineLoops(out.data) : [];
    this.fit();
  }
  bbox() {
    const out = this.layers.find((l) => l.what.type === 'outline');
    const list = out && isFinite(out.data.bbox[0]) ? [out] : this.layers;
    const b = [Infinity, Infinity, -Infinity, -Infinity];
    for (const l of list) {
      const q = l.data.bbox;
      if (!isFinite(q[0])) continue;
      b[0] = Math.min(b[0], q[0]); b[1] = Math.min(b[1], q[1]); b[2] = Math.max(b[2], q[2]); b[3] = Math.max(b[3], q[3]);
    }
    return isFinite(b[0]) ? b : [0, 0, 10, 10];
  }
  fit() {
    const b = this.bbox();
    const r = this.canvas.getBoundingClientRect();
    this.cx = (b[0] + b[2]) / 2; this.cy = (b[1] + b[3]) / 2;
    this.k = Math.min((r.width || 800) / (b[2] - b[0] || 1), (r.height || 600) / (b[3] - b[1] || 1)) * 0.9;
    this.draw();
  }
  zoomTo(x, y, k) { this.cx = x; this.cy = y; if (k) this.k = k; this.draw(); }
  set(option, value) { this[option] = value; this.draw(); }
  transform(g, dpr) {
    const W = this.canvas.width, H = this.canvas.height;
    const k = this.k * dpr;
    g.setTransform(this.flipX ? -k : k, 0, 0, -k, W / 2 + (this.flipX ? k : -k) * this.cx, H / 2 + k * this.cy);
  }
  boardPath() {
    if (!this.loops?.length) {
      const b = this.bbox();
      const p = new Path2D();
      p.rect(b[0], b[1], b[2] - b[0], b[3] - b[1]);
      return p;
    }
    const p = new Path2D();
    for (const l of this.loops) { p.moveTo(l[0], l[1]); for (let k = 2; k < l.length; k += 2) p.lineTo(l[k], l[k + 1]); p.closePath(); }
    return p;
  }
  draw() {
    if (this._pending) return;
    this._pending = requestAnimationFrame(() => { this._pending = 0; this.paint(); });
  }
  paint() {
    const c = this.canvas, dpr = window.devicePixelRatio || 1;
    const r = c.getBoundingClientRect();
    const W = Math.max(1, Math.round(r.width * dpr)), H = Math.max(1, Math.round(r.height * dpr));
    if (c.width !== W || c.height !== H) { c.width = W; c.height = H; }
    for (const o of this.offs) if (o.width !== W || o.height !== H) { o.width = W; o.height = H; }
    const g = this.g;
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.clearRect(0, 0, W, H);
    if (this.mode === 'layers') this.paintLayers(g, dpr);
    else this.paintSide(g, dpr, this.mode);
    this.paintMarks(g, dpr);
  }
  off(i, dpr) {
    const o = this.offs[i];
    const g = o.getContext('2d');
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.globalCompositeOperation = 'source-over';
    g.clearRect(0, 0, o.width, o.height);
    this.transform(g, dpr);
    return [o, g];
  }
  blit(g, o, alpha = 1) {
    g.save();
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.globalAlpha = alpha;
    g.drawImage(o, 0, 0);
    g.restore();
  }
  ordered() {
    const rank = (l) => {
      const w = l.what;
      if (w.type === 'copper') return 100 - (w.n || (w.side === 'top' ? 1 : w.side === 'bottom' ? 99 : 50));
      return { paste: 0, mask: 1, silk: 2, outline: 300, drill: 400, other: 200 }[w.type] + (w.side === 'bottom' ? -500 : 100);
    };
    return [...this.layers].sort((a, b) => rank(a) - rank(b));
  }
  paintLayers(g, dpr) {
    const copper = this.layers.filter((l) => l.what.type === 'copper').sort((a, b) => (a.what.n || 0) - (b.what.n || 0));
    for (const l of this.ordered()) {
      if (!l.on) continue;
      const colour = l.what.type === 'copper' ? (l.colourSet || LAYER_COLOURS.copper[copper.indexOf(l) % LAYER_COLOURS.copper.length]) : l.colour;
      const [o, og] = this.off(0, dpr);
      l.draw(og, colour, this.k * dpr);
      this.blit(g, o, l.what.type === 'outline' || l.what.type === 'drill' ? 1 : 0.72);
    }
  }
  paintSide(g, dpr, side) {
    const find = (type) => this.layers.filter((l) => l.on && l.what.type === type && (l.what.side === side || l.what.side === 'all'));
    const copper = find('copper')[0];
    const mask = find('mask')[0];
    const silk = find('silk')[0];
    const [maskC, maskOpen] = MASK[this.mask] || MASK.green;
    this.transform(g, dpr);
    const board = this.boardPath();
    // The board under its mask, and the copper seen through the mask a shade lighter. With the
    // outline turned off, the board itself is not drawn either: only the layers that are on.
    const outline = this.layers.find((l) => l.what.type === 'outline');
    if (!outline || outline.on) {
      g.fillStyle = mask ? maskC : SUBSTRATE;
      g.fill(board, 'evenodd');
    }
    if (copper) {
      const [o, og] = this.off(0, dpr);
      copper.draw(og, mask ? maskOpen : FINISH[this.finish], this.k * dpr);
      this.blit(g, o);
    }
    if (mask) {
      // Openings: the bare board, and where copper is, its finish.
      const [mo, mg] = this.off(1, dpr);
      mask.draw(mg, SUBSTRATE, this.k * dpr);
      mg.globalCompositeOperation = 'destination-in';
      mg.fillStyle = '#000';
      mg.fill(board, 'evenodd');
      this.blit(g, mo);
      if (copper) {
        const [co, cg] = this.off(0, dpr);
        copper.draw(cg, FINISH[this.finish], this.k * dpr);
        cg.setTransform(1, 0, 0, 1, 0, 0);
        cg.globalCompositeOperation = 'destination-in';
        cg.drawImage(mo, 0, 0);
        this.blit(g, co);
      }
    }
    if (silk) {
      const [so, sg] = this.off(2, dpr);
      silk.draw(sg, SILK[this.silk] || SILK.white, this.k * dpr);
      if (mask) {
        // The maker leaves the print off where the mask is open.
        sg.setTransform(1, 0, 0, 1, 0, 0);
        sg.globalCompositeOperation = 'destination-out';
        sg.drawImage(this.offs[1], 0, 0);
      }
      this.blit(g, so);
    }
    // Holes through everything.
    const [ho, hg] = this.off(0, dpr);
    for (const d of this.layers.filter((l) => l.on && l.what.type === 'drill')) d.draw(hg, '#000', this.k * dpr);
    g.save();
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.globalCompositeOperation = 'destination-out';
    g.drawImage(ho, 0, 0);
    g.restore();
    // The edge, thin.
    this.transform(g, dpr);
    g.lineWidth = 1 / (this.k * dpr);
    g.strokeStyle = 'rgba(255,255,255,.35)';
    g.stroke(board);
  }
  paintMarks(g, dpr) {
    if (!this.marks.length && !this.ruler) return;
    g.save();
    g.setTransform(1, 0, 0, 1, 0, 0);
    const W = this.canvas.width, H = this.canvas.height;
    const sx = (x) => W / 2 + (this.flipX ? -1 : 1) * (x - this.cx) * this.k * dpr;
    const sy = (y) => H / 2 - (y - this.cy) * this.k * dpr;
    if (this.ruler) {
      const [a, b] = this.ruler;
      g.strokeStyle = '#ff4fd8';
      g.lineWidth = 1.5 * dpr;
      g.setLineDash([6 * dpr, 4 * dpr]);
      g.beginPath();
      g.moveTo(sx(a.x), sy(a.y));
      g.lineTo(sx(b.x), sy(b.y));
      g.stroke();
      g.setLineDash([]);
      for (const p of [a, b]) { g.beginPath(); g.arc(sx(p.x), sy(p.y), 3 * dpr, 0, 2 * Math.PI); g.fillStyle = '#ff4fd8'; g.fill(); }
    }
    for (const m of this.marks) {
      const sx = W / 2 + (this.flipX ? -1 : 1) * (m.x - this.cx) * this.k * dpr;
      const sy = H / 2 - (m.y - this.cy) * this.k * dpr;
      g.beginPath();
      g.arc(sx, sy, 9 * dpr, 0, 2 * Math.PI);
      g.fillStyle = m.colour || '#ff4fd8';
      g.globalAlpha = 0.9;
      g.fill();
      g.globalAlpha = 1;
      g.fillStyle = '#0b0e14';
      g.font = `bold ${11 * dpr}px ui-sans-serif, system-ui, sans-serif`;
      g.textAlign = 'center';
      g.textBaseline = 'middle';
      g.fillText(m.text, sx, sy + 0.5 * dpr);
    }
    g.restore();
  }
}
