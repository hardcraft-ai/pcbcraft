// SPDX-License-Identifier: Apache-2.0
// A schematic to look at beside its board: KiCad's own drawing of each sheet, and over it what is
// under the pointer, what is picked and the nets lit. Clicked parts and nets are shown on the board
// too, and what is picked on the board is shown here. The placement groups and edges the symbols'
// fields ask for are marked. Not a drawing editor: the schematic is changed in KiCad, or by the AI in
// its file, and drawn again when the file changes. One thing is written from here, in the editor's
// extension only: picked parts into a placement group, or one bound to an edge (pcbcraft schematic
// group / edge, run by the host).
//
// The data is `pcbcraft schematic FILE --json --svg DIR` (engine/src/schematic.rs): every sheet as
// it is used, with its symbols, pins, wires and labels in page mm, each on its net.

import { search } from './find.js';
import { recolour, pageOf, isLight } from './schstyle.js';
import { fly } from './fly.js';
import { PICK, PICK_DASH } from './mark.js';
import { partTip, placeTip } from './tip.js';
import { fieldOf, isNone, groupCss, setGroupNames, NONE_CSS, EDGE_CSS, EDGE_DIR, GROUP_FIELD, EDGE_FIELD } from './groups.js';

const $ = (id) => document.getElementById(id);
const SVG = 'http://www.w3.org/2000/svg';
const esc = (s) => String(s ?? '').replace(/[<&>]/g, (c) => ({ '<': '&lt;', '&': '&amp;', '>': '&gt;' })[c]);
const natural = (a, b) => String(a).localeCompare(String(b), undefined, { numeric: true, sensitivity: 'base' });

// The extension's side: messages both ways. Without it (a browser), ?data=FILE.json&svg=DIR/.
// In a review page the schematic sits in a frame: its messages go to the page around it.
const reviewing = new URLSearchParams(location.search).has('review') && window.parent !== window;
const host = window.__pcbcraftHost || (reviewing ? frameHost() : { post() {}, on() {} });
function frameHost() {
  const handlers = {};
  window.addEventListener('message', (e) => {
    if (e.source !== window.parent || !e.data?.type) return;
    (handlers[e.data.type] || []).forEach((f) => f(e.data));
  });
  return { post: (m) => window.parent.postMessage({ from: 'schematic', ...m }, '*'), on: (t, f) => (handlers[t] ||= []).push(f) };
}
if (reviewing) document.head.insertAdjacentHTML('beforeend', '<style>#b_kicad, #b_claude, #style { display: none !important }</style>');

let sch = null; // the schematic
let svgs = {}; // sheet's picture name → URL
let at = 0; // the sheet shown
const view = { s: 4, ox: 0, oy: 0 }; // px per mm, where the page's corner is on the screen
let laid = { s: 0 }; // the size the page is laid out at; between, the browser scales it
let crispTimer = 0;
let picked = { refs: new Set(), nets: new Set() }; // what is picked here or on the board
let found = { refs: new Set(), nets: new Set() }; // what a search found
let hover = null;
let paper = true; // the style's page is light: what is drawn over it takes darker colours
let style = null; // the project's style: its colours
const pictures = new Map(); // picture URL and style → the recoloured picture's URL
let quiet = false; // a pick told from the board is not told back

// ---------------------------------------------------------------- reading

function load(data, urls, keep) {
  const before = sch?.sheets[at]?.path;
  sch = data;
  svgs = urls || {};
  setStyle(data.style, data.styles);
  // The groups of every sheet in one order, so that each wears the colour it has on the board.
  setGroupNames(data.sheets.flatMap((s) => s.symbols.map((y) => fieldOf(y.fields, GROUP_FIELD))).filter(Boolean));
  sch.board = boardLike(sch);
  // Parts of more than one unit are on several symbols: a part is its reference.
  $('empty').style.display = 'none';
  const back = keep && sch.sheets.findIndex((s) => s.path === before);
  sheetList();
  go(back >= 0 ? back : startSheet(), !keep || back < 0);
  // Opened again (a reload, the window opened again): where one was looking last time.
  if (!keep && saved) {
    const k = sch.sheets.findIndex((sh) => sh.path === saved.sheet);
    if (k >= 0 && saved.w > 0) {
      if (k !== at) go(k);
      Object.assign(view, viewOf(saved));
      layout(true);
      draw();
    }
  }
  saved = null;
}

// Where one was looking, kept over a reload: the sheet, the middle of what is seen and its width
// in mm (a tab of another size sees the same stretch). In VS Code the extension keeps it for the
// file; in a browser the page's own storage.
const KEPT = `pcbcraft.sch.camera${location.search}`;
let saved = window.__pcbcraftCamera || (() => {
  try {
    return JSON.parse(localStorage.getItem(KEPT));
  } catch {
    return null;
  }
})();
let keepTimer = 0;
function remember() {
  clearTimeout(keepTimer);
  keepTimer = setTimeout(() => {
    if (!sch) return;
    const camera = { sheet: sch.sheets[at].path, ...camOf(view) };
    host.post({ type: 'camera', camera });
    try {
      localStorage.setItem(KEPT, JSON.stringify(camera));
    } catch {
      // No storage here: kept by the extension only.
    }
  }, 400);
}

// The sheet of the file opened, when that was a sheet inside.
function startSheet() {
  const want = window.__pcbcraftFocus;
  const k = want ? sch.sheets.findIndex((s) => s.file === want) : -1;
  return k >= 0 ? k : 0;
}

// The schematic as find.js reads a board: parts with their pins and the nets of them.
function boardLike(s) {
  const by = new Map();
  for (const sh of s.sheets)
    for (const y of sh.symbols) {
      if (y.power || !y.ref || y.ref.startsWith('#')) continue;
      let p = by.get(y.ref);
      if (!p) {
        const f = Object.fromEntries(y.fields);
        p = { ref: y.ref, value: y.value, footprint: y.footprint, mpn: f.MPN || f.Manufacturer_Part_Number || f.LCSC || '', pads: [], pins: [], funcs: [] };
        by.set(y.ref, p);
      }
      for (const q of y.pins) {
        if (p.pins.includes(q[2])) continue;
        p.pads.push([0, 0, 0, 0, 0, 0, 0, 0, q[4]]);
        p.pins.push(q[2]);
        p.funcs.push(q[3]);
      }
    }
  return { parts: [...by.values()], nets: s.nets };
}

// ---------------------------------------------------------------- sheets

function sheetName(sh) {
  return sh.names.length ? sh.names[sh.names.length - 1] : 'Top';
}

function sheetList() {
  const order = sch.sheets.map((s, i) => i).sort((a, b) => natural(sch.sheets[a].page, sch.sheets[b].page) || a - b);
  sch.order = order;
  $('sheets').innerHTML = order
    .map((i) => {
      const sh = sch.sheets[i];
      const lit = sheetLit(sh) ? ' ●' : '';
      return `<option value="${i}">${esc(sh.page)} · ${esc(sh.names.join(' / ') || 'Top')}${lit}</option>`;
    })
    .join('');
  $('sheets').value = String(at);
}

// Whether a sheet holds something picked or found.
function sheetLit(sh) {
  const nets = new Set([...picked.nets, ...found.nets]);
  const refs = new Set([...picked.refs, ...found.refs]);
  return sh.symbols.some((y) => refs.has(y.ref)) || sh.wires.some((w) => nets.has(w[4])) || sh.symbols.some((y) => y.pins.some((p) => nets.has(p[4])));
}

function go(i, fit = true) {
  at = Math.max(0, Math.min(sch.sheets.length - 1, i));
  hover = null;
  $('tip').style.display = 'none';
  const sh = sch.sheets[at];
  $('sheets').value = String(at);
  const url = sh.svg && svgs[sh.svg];
  $('img').style.display = url ? '' : 'none';
  showPicture(url);
  const [W, H] = sh.paper;
  $('over').setAttribute('viewBox', `0 0 ${W} ${H}`);
  crumbs();
  if (fit) fitPage();
  else layout(true);
  draw();
}

function crumbs() {
  const sh = sch.sheets[at];
  const parts = [`<a data-p="${esc(pathUp(sh.path, sh.names.length))}">Top</a>`];
  sh.names.forEach((n, k) => {
    parts.push('<span>›</span>');
    parts.push(`<a data-p="${esc(pathUp(sh.path, sh.names.length - k - 1))}">${esc(n)}</a>`);
  });
  $('crumbs').innerHTML = parts.join('');
}

// An instance path so many sheets up.
function pathUp(path, n) {
  const bits = path.split('/');
  return bits.slice(0, bits.length - n).join('/');
}

$('crumbs').addEventListener('click', (e) => {
  const a = e.target.closest('a[data-p]');
  if (!a) return;
  const k = sch.sheets.findIndex((s) => s.path === a.dataset.p);
  if (k >= 0) go(k);
});
$('sheets').addEventListener('change', () => go(+$('sheets').value));
$('b_up').addEventListener('click', up);
$('b_fit').addEventListener('click', () => fitPage(true));
$('style').addEventListener('change', () => host.post({ type: 'style', name: $('style').value }));

// The project's style: the picker shows it, the page and what is drawn over it take its colours.
function setStyle(st, names) {
  const was = JSON.stringify(style?.colours || {});
  style = st || null;
  paper = isLight(style);
  document.body.classList.toggle('paper', paper);
  document.documentElement.style.setProperty('--bg', paper ? '#d9d7d0' : '#0b0e14');
  const sel = $('style');
  const list = names && names.length ? names : style ? [style.name] : [];
  sel.innerHTML = list.map((n) => `<option value="${esc(n)}">${esc(n)}</option>`).join('');
  if (style) sel.value = style.name;
  sel.title = style ? `${style.name}: ${style.about}` : 'How the schematic is drawn';
  sel.style.display = list.length ? '' : 'none';
  if (was !== JSON.stringify(style?.colours || {})) pictures.clear();
}

// KiCad's picture of the sheet in the style's colours.
async function showPicture(url) {
  const img = $('img');
  if (!url) return void (img.src = '');
  const key = `${url}|${JSON.stringify(style?.colours || {})}`;
  let src = pictures.get(key);
  if (!src) {
    try {
      const text = await (await fetch(url)).text();
      src = URL.createObjectURL(new Blob([recolour(text, style)], { type: 'image/svg+xml' }));
    } catch {
      src = url;
    }
    pictures.set(key, src);
  }
  const sh = sch.sheets[at];
  if (sh.svg && svgs[sh.svg] === url) img.src = src;
}
$('b_board').addEventListener('click', () => host.post({ type: 'board' }));
$('b_kicad').addEventListener('click', () => host.post({ type: 'kicad' }));
$('b_claude').addEventListener('click', showClaude);

function up() {
  const sh = sch.sheets[at];
  if (!sh.names.length) return;
  const k = sch.sheets.findIndex((s) => s.path === pathUp(sh.path, 1));
  if (k >= 0) {
    go(k);
    // The sheet left, outlined in the one above.
    const box = sch.sheets[k].boxes.find((b) => b.path === sh.path);
    if (box) flash(box.at);
  }
}

// ---------------------------------------------------------------- the view

// The whole sheet; flown to when asked for, at once when a sheet is opened.
function fitPage(smooth = false) {
  const [W, H] = sch.sheets[at].paper;
  const r = $('stage').getBoundingClientRect();
  const top = 46;
  const bottom = 48;
  const s = Math.min((r.width - 24) / W, (r.height - top - bottom) / H);
  const to = { s, ox: (r.width - W * s) / 2, oy: top + (r.height - top - bottom - H * s) / 2 };
  if (smooth) return flyTo(to);
  stopFly();
  Object.assign(view, to);
  layout(true);
}

// Flying the view to another: out, across and in, so the eye sees where it went.
let stopFly = () => {};
function camOf(v) {
  const r = $('stage').getBoundingClientRect();
  return { x: (r.width / 2 - v.ox) / v.s, y: (r.height / 2 - v.oy) / v.s, w: r.width / v.s };
}
function viewOf(c) {
  const r = $('stage').getBoundingClientRect();
  const s = r.width / c.w;
  return { s, ox: r.width / 2 - c.x * s, oy: r.height / 2 - c.y * s };
}
function flyTo(to) {
  stopFly();
  stopFly = fly(
    camOf(view),
    camOf(to),
    (c) => {
      Object.assign(view, viewOf(c));
      layout(false);
    },
    () => layout(true),
  );
}

// Look at a box of the sheet [x0, y0, x1, y1] in mm, with a margin.
function zoomTo(b) {
  const r = $('stage').getBoundingClientRect();
  const m = Math.max(6, 0.3 * Math.max(b[2] - b[0], b[3] - b[1]));
  const w = b[2] - b[0] + 2 * m;
  const h = b[3] - b[1] + 2 * m;
  const [W, H] = sch.sheets[at].paper;
  const fit = Math.min((r.width - 24) / W, (r.height - 94) / H);
  // Never closer than a stretch of about 65 mm of the sheet: enough around it to see where it is.
  const close = Math.min(r.width / 65, (r.height - 94) / 45);
  const s = Math.min(Math.max(fit, Math.min(r.width / w, (r.height - 94) / h)), fit * 12, Math.max(fit, close));
  flyTo({ s, ox: r.width / 2 - ((b[0] + b[2]) / 2) * s, oy: 46 + (r.height - 94) / 2 - ((b[1] + b[3]) / 2) * s });
}

// The page at the view: scaled by the browser at once, laid out sharp again once still.
function layout(now) {
  const [W, H] = sch.sheets[at].paper;
  const page = $('page');
  if (now || !laid.s) {
    laid = { s: view.s };
    page.style.width = `${W * view.s}px`;
    page.style.height = `${H * view.s}px`;
    page.style.transform = `translate(${view.ox}px, ${view.oy}px)`;
    remember();
    return;
  }
  page.style.transform = `translate(${view.ox}px, ${view.oy}px) scale(${view.s / laid.s})`;
  clearTimeout(crispTimer);
  crispTimer = setTimeout(() => layout(true), 160);
}

function toPage(e) {
  const r = $('stage').getBoundingClientRect();
  return [(e.clientX - r.left - view.ox) / view.s, (e.clientY - r.top - view.oy) / view.s];
}

function zoomAt(e, k) {
  stopFly();
  const r = $('stage').getBoundingClientRect();
  const [px, py] = [e.clientX - r.left, e.clientY - r.top];
  const s = Math.min(400, Math.max(0.3, view.s * k));
  view.ox = px - ((px - view.ox) * s) / view.s;
  view.oy = py - ((py - view.oy) * s) / view.s;
  view.s = s;
  layout(false);
}

function panBy(dx, dy) {
  stopFly();
  view.ox -= dx;
  view.oy -= dy;
  layout(false);
}

// ---------------------------------------------------------------- what is where

function dist(p, a, b) {
  const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
  const u = Math.max(0, Math.min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy || 1)));
  return Math.hypot(p[0] - a[0] - u * dx, p[1] - a[1] - u * dy);
}

// What is under a page point: a pin, a wire, a label, a symbol or a sheet box.
function hit(p) {
  const sh = sch.sheets[at];
  const reach = Math.max(0.5, 6 / view.s);
  for (const y of sh.symbols)
    for (const q of y.pins) if (!q[5] && Math.hypot(p[0] - q[0], p[1] - q[1]) < reach * 0.8) return { kind: 'pin', y, pin: q, net: q[4] };
  let best = null;
  for (const w of sh.wires) {
    const d = dist(p, [w[0], w[1]], [w[2], w[3]]);
    if (d < reach && (!best || d < best.d)) best = { kind: 'wire', w, net: w[4], d };
  }
  if (best) return best;
  for (const l of sh.labels) {
    const len = l[0].length * 1.0 + 2;
    if (Math.abs(p[1] - l[3]) < 1.2 && p[0] > l[2] - len && p[0] < l[2] + len) return { kind: 'label', l, net: l[4] };
  }
  let sym = null;
  for (const y of sh.symbols) {
    const [x0, y0, x1, y1] = y.bbox;
    if (p[0] >= x0 - 0.3 && p[0] <= x1 + 0.3 && p[1] >= y0 - 0.3 && p[1] <= y1 + 0.3) {
      const a = (x1 - x0) * (y1 - y0);
      if (!sym || a < sym.a) sym = { kind: 'symbol', y, a };
    }
  }
  if (sym) return sym;
  for (const b of sh.boxes) {
    const [x0, y0, x1, y1] = b.at;
    if (p[0] >= x0 && p[0] <= x1 && p[1] >= y0 && p[1] <= y1) return { kind: 'box', b };
  }
  return null;
}

// ---------------------------------------------------------------- drawing over the page

function el(name, attrs, parent) {
  const e = document.createElementNS(SVG, name);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  parent?.appendChild(e);
  return e;
}

function draw() {
  const o = $('over');
  o.replaceChildren();
  if (!sch) return;
  const sh = sch.sheets[at];
  const [W, H] = sh.paper;
  const nets = new Set([...picked.nets, ...found.nets]);
  const refs = new Set([...picked.refs, ...found.refs]);
  if (nets.size) {
    // The rest of the sheet steps back, so that the net stands out.
    el('rect', { x: 0, y: 0, width: W, height: H, fill: paper ? 'rgba(255,255,255,.5)' : 'rgba(11,14,20,.45)' }, o);
    const g = el('g', { stroke: paper ? '#d97706' : '#ffd76a', 'stroke-linecap': 'round', fill: 'none' }, o);
    for (const w of sh.wires) if (nets.has(w[4])) el('line', { x1: w[0], y1: w[1], x2: w[2], y2: w[3], 'stroke-width': 0.55 }, g);
    for (const j of sh.junctions) if (nets.has(j[2])) el('circle', { cx: j[0], cy: j[1], r: 0.55, fill: paper ? '#d97706' : '#ffd76a', stroke: 'none' }, o);
    for (const y of sh.symbols) for (const q of y.pins) if (nets.has(q[4]) && !q[5]) el('circle', { cx: q[0], cy: q[1], r: 0.6, fill: 'none', stroke: paper ? '#d97706' : '#ffd76a', 'stroke-width': 0.3 }, o);
    for (const l of sh.labels) if (nets.has(l[4])) el('circle', { cx: l[2], cy: l[3], r: 0.7, fill: paper ? '#d97706' : '#ffd76a', stroke: 'none' }, o);
    for (const b of sh.boxes) for (const q of b.pins) if (nets.has(q[3])) el('circle', { cx: q[1], cy: q[2], r: 0.7, fill: paper ? '#d97706' : '#ffd76a', stroke: 'none' }, o);
  }
  marks(o, sh);
  for (const y of sh.symbols) {
    const isPicked = picked.refs.has(y.ref);
    const isFound = !isPicked && found.refs.has(y.ref);
    if (!isPicked && !isFound) continue;
    if (isPicked) box(o, y.bbox, PICK, 0.35, PICK_DASH.map((v) => v * 1.6).join(' '), paper ? 'rgba(0,0,0,0.07)' : 'rgba(0,0,0,0.26)');
    else box(o, y.bbox, '#ff4fd8', 0.6);
  }
  // Sheet boxes that hold a lit net or part a level down.
  for (const b of sh.boxes) {
    const inside = sch.sheets.filter((s) => s.path.startsWith(b.path));
    if (inside.some((s) => s.symbols.some((y) => refs.has(y.ref)) || s.wires.some((w) => nets.has(w[4])))) box(o, b.at, '#ffd76a', 0.8, '1.2 0.8');
  }
  if (hover) {
    const hb = hover.kind === 'symbol' || hover.kind === 'pin' ? hover.y.bbox : hover.kind === 'box' ? hover.b.at : null;
    if (hb) box(o, hb, paper ? '#334155' : '#e2e8f0', 0.35, '0.8 0.6');
    if (hover.kind === 'wire' && !nets.has(hover.net)) {
      const g = el('g', { stroke: paper ? '#0369a1' : '#7dd3fc', 'stroke-width': 0.4, 'stroke-linecap': 'round', opacity: 0.9 }, o);
      for (const w of sh.wires) if (w[4] === hover.net) el('line', { x1: w[0], y1: w[1], x2: w[2], y2: w[3] }, g);
    }
  }
  if (flashBox) box(o, flashBox, '#ffd76a', 1, '');
}

// What the symbols' fields ask of placement (groups.js): a placement group (one colour a name, the
// same as on the board, its name on each of its parts) and an edge of the board (an arrow out that way).
function marks(o, sh) {
  // Texts with a rim of the page's colour, to be read over the drawing.
  const halo = { 'font-family': 'sans-serif', stroke: paper ? '#f5f4ef' : '#0b0e14', 'stroke-width': 0.45, 'paint-order': 'stroke', 'stroke-linejoin': 'round' };
  // The members of a group on this sheet tied to its anchor (the one at an edge, else the one of
  // most pins) by a faint line, so that a group spread over the sheet reads as one.
  const byGroup = new Map();
  const anchors = new Map();
  for (const y of sh.symbols) {
    const g = fieldOf(y.fields, GROUP_FIELD);
    if (!g || isNone(g)) continue;
    if (!byGroup.has(g)) byGroup.set(g, []);
    byGroup.get(g).push(y);
  }
  for (const [g, ys] of byGroup) {
    if (ys.length < 2) continue;
    // As the engine picks it (classes::field_groups): at an edge, then a connector, then most pins.
    const rank = (y) => (fieldOf(y.fields, EDGE_FIELD) ? 1e6 : 0) + (/^(J|P|CN|X|SW|S|TP|H|MH|BT|USB)\d/.test(y.ref) ? 1e4 : 0) + y.pins.length;
    const anchor = ys.reduce((a, y) => (rank(y) > rank(a) ? y : a));
    const mid = (y) => [(y.bbox[0] + y.bbox[2]) / 2, (y.bbox[1] + y.bbox[3]) / 2];
    const [ax, ay] = mid(anchor);
    const line = el('g', { stroke: groupCss(g, paper, 0.4), 'stroke-width': 0.3, 'stroke-dasharray': '0.25 1.1', 'stroke-linecap': 'round' }, o);
    for (const y of ys) if (y !== anchor) el('line', { x1: ax, y1: ay, x2: mid(y)[0], y2: mid(y)[1] }, line);
    anchors.set(g, anchor);
  }
  // A group's name and size (on this sheet) on its anchor only; `none` on each part kept out.
  const count = new Map([...byGroup].map(([g, ys]) => [g, ys.length]));
  for (const y of sh.symbols) {
    const g = fieldOf(y.fields, GROUP_FIELD);
    const e = fieldOf(y.fields, EDGE_FIELD)?.toLowerCase();
    const [x0, y0, x1, y1] = y.bbox;
    if (g) {
      const out = isNone(g);
      const c = out ? NONE_CSS(paper) : groupCss(g, paper);
      box(o, y.bbox, c, 0.3, out ? '0.4 0.8' : '1.6 0.8');
      const lone = !out && (count.get(g) || 0) < 2;
      if (out || lone || anchors.get(g) === y) {
        const t = el('text', { x: x0 - 0.6, y: y0 - 1.1, 'font-size': 1.9, 'font-weight': 600, fill: c, ...halo }, o);
        t.textContent = out ? 'no group' : lone ? `group ${g}` : `group ${g} · ${count.get(g)}`;
      }
    }
    const dir = EDGE_DIR[e];
    if (dir) {
      const c = EDGE_CSS(paper);
      const [cx, cy] = [(x0 + x1) / 2, (y0 + y1) / 2];
      // From the side of the symbol that way, an arrow 3 mm out, and the edge named at its tip.
      const sx = dir[0] ? (dir[0] < 0 ? x0 : x1) + dir[0] * 0.8 : cx;
      const sy = dir[1] ? (dir[1] < 0 ? y0 : y1) + dir[1] * 0.8 : cy;
      const [tx, ty] = [sx + dir[0] * 4.5, sy + dir[1] * 4.5];
      el('line', { x1: sx, y1: sy, x2: tx, y2: ty, stroke: c, 'stroke-width': 0.5 }, o);
      const [px, py] = [-dir[1], dir[0]];
      el('path', { d: `M${tx + dir[0] * 1.2},${ty + dir[1] * 1.2} L${tx + px * 0.8},${ty + py * 0.8} L${tx - px * 0.8},${ty - py * 0.8} Z`, fill: c }, o);
      const t = el('text', { x: tx + dir[0] * 1.8, y: ty + dir[1] * 1.8 + (dir[1] ? (dir[1] > 0 ? 1.2 : 0) : 0.5), 'font-size': 1.9, 'font-weight': 600, fill: c, ...halo, 'text-anchor': dir[0] < 0 ? 'end' : dir[0] > 0 ? 'start' : 'middle' }, o);
      t.textContent = `${e} edge`;
    }
  }
}

let flashBox = null;
function flash(b) {
  flashBox = b;
  draw();
  setTimeout(() => {
    flashBox = null;
    draw();
  }, 1200);
}

function box(o, b, colour, w, dash = '', fill = 'none') {
  const m = 0.6;
  el('rect', { x: b[0] - m, y: b[1] - m, width: b[2] - b[0] + 2 * m, height: b[3] - b[1] + 2 * m, rx: 0.9, fill, stroke: colour, 'stroke-width': w, 'stroke-dasharray': dash }, o);
}

// ---------------------------------------------------------------- placement groups

// The parts picked here put into a placement group, taken out or kept out, or one bound to an edge:
// written into the schematic by the host (the editor's extension runs `pcbcraft schematic group /
// edge`), which then draws the schematic again. Not in a review, nor in a plain browser.
const editing = !!window.__pcbcraftHost && !reviewing;
let grpKey = '';
const symbolOf = (ref) => {
  for (const sh of sch.sheets) for (const y of sh.symbols) if (y.ref === ref) return y;
  return null;
};
function allGroups() {
  const g = new Map();
  const seen = new Set();
  for (const sh of sch.sheets)
    for (const y of sh.symbols) {
      const n = fieldOf(y.fields, GROUP_FIELD);
      if (!n || isNone(n) || seen.has(y.ref)) continue;
      seen.add(y.ref);
      if (!g.has(n)) g.set(n, []);
      g.get(n).push(y.ref);
    }
  return g;
}
function pickedParts() {
  return [...picked.refs].filter((r) => symbolOf(r) && !symbolOf(r).power && !r.startsWith('#')).sort(natural);
}
function groupPanel() {
  const p = $('grp');
  const refs = sch && editing ? pickedParts() : [];
  if (!refs.length) {
    p.classList.remove('on');
    grpKey = '';
    return;
  }
  const groups = allGroups();
  $('grp_names').innerHTML = [...groups.keys()].map((n) => `<option value="${esc(n)}">`).join('');
  const sw = (n) => `<i class="sw" style="background:${groupCss(n)}"></i>`;
  const of = refs.map((r) => [r, fieldOf(symbolOf(r).fields, GROUP_FIELD)]);
  const shown = refs.length > 8 ? `${refs.slice(0, 8).join(' ')} …` : refs.join(' ');
  const inGroups = [...new Set(of.map((x) => x[1]).filter(Boolean))];
  $('grp_what').innerHTML = `<span><b>${refs.length}</b> picked: ${esc(shown)}</span>${inGroups.length ? `<span>· now in ${inGroups.map((n) => (isNone(n) ? 'none (kept out)' : `${sw(n)}${esc(n)}`)).join(', ')}</span>` : '<span>· in no group</span>'}<span class="hint">Shift-click adds a part · Esc or a click on nothing clears</span>`;
  // A new pick offers the group they share, else a name from the part the group would gather round.
  const key = refs.join(' ');
  if (key !== grpKey) {
    grpKey = key;
    const shared = inGroups.length === 1 && !isNone(inGroups[0]) ? inGroups[0] : '';
    $('grp_name').value = shared;
    const conn = refs.find((r) => /^(J|P|CN|X|USB)\d/.test(r));
    const big = refs.reduce((a, r) => (symbolOf(r).pins.length > symbolOf(a).pins.length ? r : a));
    $('grp_name').placeholder = `name, e.g. ${(conn || big).toLowerCase()}`;
  }
  // One part: its edge.
  $('grp_edge').style.display = refs.length === 1 ? 'flex' : 'none';
  const edge = refs.length === 1 ? (fieldOf(symbolOf(refs[0]).fields, EDGE_FIELD) || 'none').toLowerCase() : '';
  for (const b of $('grp_edge').querySelectorAll('button')) b.classList.toggle('on', b.dataset.edge === edge);
  p.classList.add('on');
}
function writeGroup(how) {
  const refs = pickedParts();
  if (!refs.length) return;
  let name = '';
  if (how === 'set') {
    name = $('grp_name').value.trim().replace(/\s+/g, '-');
    if (!name) name = $('grp_name').placeholder.replace(/^name, e\.g\. /, '');
    if (isNone(name)) how = 'none';
  }
  host.post({ type: 'group', how, name, refs });
  status(`<span class="busy">Writing into the schematic: ${how === 'set' ? `group ${esc(name)}` : how === 'none' ? 'kept out of groups' : 'out of their groups'} for ${esc(refs.join(' '))}…</span>`);
}
$('grp_set').addEventListener('click', () => writeGroup('set'));
$('grp_out').addEventListener('click', () => writeGroup('remove'));
$('grp_none').addEventListener('click', () => writeGroup('none'));
$('grp_name').addEventListener('keydown', (e) => {
  if (e.key === 'Enter') writeGroup('set');
  if (e.key === 'Escape') e.target.blur();
});
for (const b of $('grp_edge').querySelectorAll('button'))
  b.addEventListener('click', () => {
    const refs = pickedParts();
    if (refs.length !== 1) return;
    host.post({ type: 'edge', ref: refs[0], edge: b.dataset.edge });
    status(`<span class="busy">Writing into the schematic: ${esc(refs[0])} ${b.dataset.edge === 'none' ? 'at no edge' : `at the ${b.dataset.edge} edge`}…</span>`);
  });

// ---------------------------------------------------------------- picking

function tell() {
  sheetList();
  draw();
  groupPanel();
  if (quiet) return;
  // A net goes with one of its pins: the board may name an unnamed net otherwise.
  const nets = [...picked.nets].map((n) => {
    let pin = null;
    for (const sh of sch.sheets)
      for (const y of sh.symbols)
        for (const q of y.pins)
          if (!pin && q[4] === n && !y.power) pin = [y.ref, q[2]];
    return { name: sch.nets[n], ref: pin?.[0], pin: pin?.[1] };
  });
  host.post({ type: 'probe', refs: [...picked.refs], nets });
}

function pick(h, add) {
  if (!add) picked = { refs: new Set(), nets: new Set() };
  // A plain click on nothing clears what a search or the AI marked too, as Esc does.
  if (!h && !add) found = { refs: new Set(), nets: new Set() };
  if (!h) return tell();
  if (h.kind === 'symbol') {
    if (h.y.power) picked.nets.add(h.y.pins[0]?.[4]);
    else {
      if (add) picked.nets.clear();
      picked.refs.add(h.y.ref);
    }
    say(h);
  } else if (h.kind === 'pin') {
    // Shift adds parts, for a group: a pin then stands for its part, and its net is not lit (the
    // sheet would step back round it). A plain click on a pin shows the part and its net.
    if (add) picked.nets.clear();
    picked.refs.add(h.y.ref);
    if (h.net && !add) picked.nets.add(h.net);
    say(h);
  } else if (h.net) {
    picked.nets.add(h.net);
    say(h);
  }
  tell();
}

// What is picked, in words at the bottom.
function say(h) {
  if (h.kind === 'symbol' || h.kind === 'pin') {
    const y = h.y;
    const where = sheetsOf(y.ref);
    const pin = h.kind === 'pin' ? ` · pin <b>${esc(h.pin[2])}</b>${h.pin[3] && h.pin[3] !== h.pin[2] ? ` ${esc(h.pin[3])}` : ''} on <b>${esc(sch.nets[h.pin[4]] || 'no net')}</b>` : '';
    status(`<b>${esc(y.ref)}</b> ${esc(y.value)} · ${esc(y.footprint || 'no footprint')}${pin}${where.length > 1 ? ` · on ${where.length} sheets` : ''}`);
  } else if (h.net) {
    const n = sch.nets[h.net];
    const on = sch.sheets.filter((s) => s.wires.some((w) => w[4] === h.net) || s.symbols.some((y) => y.pins.some((q) => q[4] === h.net)));
    const pins = sch.board.parts.reduce((k, p) => k + p.pads.filter((d) => d[8] === h.net).length, 0);
    status(`Net <b>${esc(n)}</b> · ${pins} pins · on ${on.length} sheet${on.length > 1 ? 's' : ''}: ${on.map((s) => esc(sheetName(s))).join(', ')}`);
  }
}

function sheetsOf(ref) {
  return sch.sheets.filter((s) => s.symbols.some((y) => y.ref === ref));
}

function status(html) {
  $('status').innerHTML = html;
}

// Shown from outside: the board's pick, or the AI's marks. Parts by reference, nets by name or by
// a pin on them.
function show(refs, nets, from) {
  const want = new Set();
  for (const n of nets || []) {
    let k = sch.nets.indexOf(n.name ?? n);
    if (k <= 0 && n.ref) {
      for (const sh of sch.sheets) for (const y of sh.symbols) if (y.ref === n.ref) for (const q of y.pins) if (q[2] === n.pin) k = q[4];
    }
    if (k > 0) want.add(k);
  }
  const target = { refs: new Set(refs || []), nets: want };
  if (from === 'ai') found = target;
  else picked = target;
  quiet = true;
  tell();
  quiet = false;
  goTo([...target.refs], [...target.nets]);
}

// To the sheet where the most of these are, and close to them there.
function goTo(refs, nets) {
  if (!refs.length && !nets.length) return;
  const score = (s) => s.symbols.filter((y) => refs.includes(y.ref)).length * 10 + s.wires.filter((w) => nets.includes(w[4])).length;
  const here = score(sch.sheets[at]);
  let best = at;
  sch.sheets.forEach((s, i) => {
    if (score(s) > score(sch.sheets[best])) best = i;
  });
  if (score(sch.sheets[best]) > here || here === 0) go(best, false);
  const sh = sch.sheets[at];
  const b = [Infinity, Infinity, -Infinity, -Infinity];
  const grow = (x, y) => ((b[0] = Math.min(b[0], x)), (b[1] = Math.min(b[1], y)), (b[2] = Math.max(b[2], x)), (b[3] = Math.max(b[3], y)));
  for (const y of sh.symbols) if (refs.includes(y.ref)) (grow(y.bbox[0], y.bbox[1]), grow(y.bbox[2], y.bbox[3]));
  if (!refs.length) for (const w of sh.wires) if (nets.includes(w[4])) (grow(w[0], w[1]), grow(w[2], w[3]));
  if (b[0] <= b[2]) zoomTo(b);
  draw();
}

// ---------------------------------------------------------------- the pointer

const stage = $('stage');
let pan = null;
let space = false;

stage.addEventListener(
  'wheel',
  (e) => {
    if (!sch) return;
    e.preventDefault();
    // The wheel always zooms, whatever sends it: telling a mouse from a trackpad by the size of
    // its steps failed on mice that scroll smoothly, and the paper slid away instead. The paper is
    // moved by dragging (the middle or right button, or with the space bar held) or with Shift.
    const step = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? 400 : 1;
    if (e.shiftKey) panBy((e.deltaX || e.deltaY) * step, e.deltaX ? e.deltaY * step : 0);
    else zoomAt(e, Math.exp(-e.deltaY * step * (e.ctrlKey ? 0.01 : 0.0015)));
  },
  { passive: false },
);
stage.addEventListener('contextmenu', (e) => e.preventDefault());
stage.addEventListener('pointerdown', (e) => {
  if (!sch) return;
  const now = e.button === 1 || e.button === 2 || space;
  pan = { x: e.clientX, y: e.clientY, on: now, moved: false, add: e.shiftKey || e.metaKey || e.ctrlKey, button: e.button };
  if (now) {
    stage.setPointerCapture(e.pointerId);
    stage.className = 'grabbing';
  }
});
stage.addEventListener('pointermove', (e) => {
  if (!sch) return;
  const p = toPage(e);
  $('coords').textContent = `${p[0].toFixed(2)}, ${p[1].toFixed(2)} mm · ${sheetName(sch.sheets[at])}`;
  if (pan) {
    if (!pan.on && Math.hypot(e.clientX - pan.x, e.clientY - pan.y) > 4) {
      pan.on = true;
      stage.setPointerCapture(e.pointerId);
      stage.className = 'grabbing';
    }
    if (pan.on) {
      panBy(pan.x - e.clientX, pan.y - e.clientY);
      pan.x = e.clientX;
      pan.y = e.clientY;
      pan.moved = true;
      return;
    }
  }
  const h = hit(p);
  const same = h && hover && h.kind === hover.kind && (h.y || h.w || h.l || h.b) === (hover.y || hover.w || hover.l || hover.b) && h.pin === hover.pin;
  if (!same) {
    hover = h;
    draw();
  }
  tip(e, h);
});
stage.addEventListener('pointerleave', () => {
  hover = null;
  $('tip').style.display = 'none';
  draw();
});
stage.addEventListener('pointerup', (e) => {
  const was = pan;
  pan = null;
  stage.className = space ? 'grab' : '';
  if (!was || was.moved || was.button !== 0) return;
  pick(hit(toPage(e)), was.add);
});
stage.addEventListener('dblclick', (e) => {
  const h = hit(toPage(e));
  if (h?.kind === 'box') {
    const k = sch.sheets.findIndex((s) => s.path === h.b.path);
    if (k >= 0) go(k);
  }
});

function tip(e, h) {
  const t = $('tip');
  if (!h || pan?.on) return (t.style.display = 'none');
  let html = '';
  if (h.kind === 'symbol') {
    const y = h.y;
    html = y.power ? `power <b>${esc(y.value)}</b>` : partTip(y);
  } else if (h.kind === 'pin') html = `<b>${esc(h.y.ref)}.${esc(h.pin[2])}</b> ${esc(h.pin[3] !== h.pin[2] ? h.pin[3] : '')}<br>net <b>${esc(sch.nets[h.net] || '—')}</b>`;
  else if (h.kind === 'wire' || h.kind === 'label') html = `net <b>${esc(sch.nets[h.net] || '—')}</b>`;
  else if (h.kind === 'box') html = `sheet <b>${esc(h.b.name)}</b> <i>${esc(h.b.file)}</i><br><i>double-click to go in</i>`;
  placeTip(t, html, e);
}

// ---------------------------------------------------------------- keys

window.addEventListener('keydown', (e) => {
  if (!sch) return;
  if ((e.metaKey || e.ctrlKey) && (e.key === 'f' || e.key === 'F')) {
    e.preventDefault();
    openFind();
    return;
  }
  if (e.target.matches?.('input, select, textarea') || e.metaKey || e.ctrlKey) return;
  if (e.key === ' ') {
    space = true;
    stage.className = 'grab';
    e.preventDefault();
  } else if ((e.key === 'g' || e.key === 'G') && $('grp').classList.contains('on')) {
    e.preventDefault();
    $('grp_name').focus();
    $('grp_name').select();
  } else if (e.key === 'f' || e.key === 'F' || e.key === 'Home') fitPage(true);
  else if (e.key === 'PageDown' || e.key === 'PageUp') {
    e.preventDefault();
    const o = sch.order;
    const k = o.indexOf(at);
    go(o[(k + (e.key === 'PageDown' ? 1 : o.length - 1)) % o.length]);
  } else if (e.key === 'Backspace' || (e.altKey && e.key === 'ArrowUp')) {
    e.preventDefault();
    up();
  } else if (e.key === 'Escape') {
    // Everything lit goes: the pick, and what a search or the AI marked.
    picked = { refs: new Set(), nets: new Set() };
    found = { refs: new Set(), nets: new Set() };
    tell();
  } else if (e.key === '+' || e.key === '=') zoomCentre(1.4);
  else if (e.key === '-') zoomCentre(1 / 1.4);
  else {
    const step = e.shiftKey ? 12 : 48;
    const by = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[e.key];
    if (by) {
      e.preventDefault();
      panBy(by[0], by[1]);
    }
  }
});
window.addEventListener('keyup', (e) => {
  if (e.key === ' ') {
    space = false;
    stage.className = '';
  }
});

function zoomCentre(k) {
  const r = stage.getBoundingClientRect();
  zoomAt({ clientX: r.left + r.width / 2, clientY: r.top + r.height / 2 }, k);
}

// ---------------------------------------------------------------- finding (Cmd-F)

let finds = [];
let findAt = -1;
let findTimer = 0;

function openFind() {
  $('find').style.display = 'flex';
  $('find_q').focus();
  $('find_q').select();
}

$('find_q').addEventListener('input', findNow);
$('find_q').addEventListener('keydown', (e) => {
  e.stopPropagation();
  if (e.key === 'Escape') {
    e.preventDefault();
    $('find').style.display = 'none';
    found = { refs: new Set(), nets: new Set() };
    sheetList();
    draw();
    $('find_q').blur();
  } else if (e.key === 'Enter') {
    e.preventDefault();
    stepFind(e.shiftKey ? -1 : 1);
  }
});

function findNow() {
  const words = $('find_q').value.trim();
  finds = search(sch.board, words);
  findAt = -1;
  const parts = sch.board.parts;
  found = { refs: new Set(finds.flatMap((f) => f.parts.map((k) => parts[k].ref))), nets: new Set(finds.flatMap((f) => f.nets).slice(0, 24)) };
  const ways = finds.filter((f) => f.way).length;
  $('find_n').textContent = words ? (ways ? `${ways} ways` : `${finds.length} found`) : '';
  $('find').classList.toggle('none', !!words && !finds.length);
  if (ways) status(finds.slice(0, 6).map((f) => esc(f.name)).join('<br>'));
  sheetList();
  draw();
  clearTimeout(findTimer);
  if (finds.length) findTimer = setTimeout(() => goTo([...found.refs].slice(0, 40), [...found.nets]), 250);
}

function stepFind(by) {
  if (!finds.length) return;
  const n = finds.length;
  findAt = findAt < 0 ? (by > 0 ? 0 : n - 1) : (findAt + by + n) % n;
  const f = finds[findAt];
  $('find_n').textContent = `${findAt + 1} / ${n}`;
  const refs = f.parts.map((k) => sch.board.parts[k].ref);
  if (f.pick != null) {
    picked = { refs: new Set([sch.board.parts[f.pick].ref]), nets: new Set(f.nets) };
    tell();
  }
  goTo(refs, f.nets);
  status(`<b>${esc(f.name)}</b> ${esc(f.about || '')} · ${findAt + 1} of ${n}. <b>Enter</b> the next, <b>Esc</b> closes.`);
}

// ---------------------------------------------------------------- to Claude

async function showClaude() {
  const sh = sch.sheets[at];
  const img = $('img');
  const r = $('stage').getBoundingClientRect();
  const c = document.createElement('canvas');
  c.width = Math.round(r.width);
  c.height = Math.round(r.height);
  const g = c.getContext('2d');
  g.fillStyle = pageOf(style);
  g.fillRect(0, 0, c.width, c.height);
  try {
    const [W, H] = sh.paper;
    // KiCad's picture and what is drawn over it, as they stand on the screen.
    const over = new XMLSerializer().serializeToString($('over'));
    const pics = [img.src, `data:image/svg+xml;charset=utf-8,${encodeURIComponent(over.replace('<svg ', `<svg width="${W * view.s}" height="${H * view.s}" `))}`];
    for (const src of pics) {
      if (!src) continue;
      const im = new Image();
      im.src = src;
      await im.decode();
      g.drawImage(im, view.ox, view.oy, W * view.s, H * view.s);
      g.filter = 'none';
    }
  } catch {}
  const refs = [...picked.refs];
  const parts = refs.map((ref) => sch.board.parts.find((p) => p.ref === ref)).filter(Boolean).map((p) => ({ ref: p.ref, value: p.value, footprint: p.footprint }));
  host.post({ type: 'show', png: c.toDataURL('image/png'), sheet: `${sh.page} ${sh.names.join(' / ') || 'Top'} (${sh.file})`, parts, nets: [...picked.nets].map((n) => sch.nets[n]) });
}

// ---------------------------------------------------------------- from the extension

host.on('schematic', ({ payload }) => (load(payload.data, payload.svgs, payload.keep), groupPanel()));
// What a change written into the schematic came to (the extension ran `pcbcraft schematic group / edge`).
host.on('said', ({ payload }) => status(esc(payload)));
host.on('probe', ({ payload }) => sch && show(payload.refs, payload.nets, 'board'));
host.on('ai', ({ payload }) => {
  if (!sch || !payload.highlight) return;
  show(payload.refs || [], payload.nets || [], 'ai');
});
host.on('error', ({ payload }) => {
  $('empty').style.display = 'grid';
  $('empty').innerHTML = `<div class="err" style="max-width:600px;text-align:center">${esc(payload)}</div>`;
});
window.addEventListener('resize', () => sch && layout(true));
host.post({ type: 'ready' });

// In a browser, for trying: ?data=FILE.json&svg=DIR/
const q = new URLSearchParams(location.search);
if (q.get('data') && !window.__pcbcraftHost) {
  fetch(q.get('data'))
    .then((r) => r.json())
    .then((d) => {
      const dir = q.get('svg') || '';
      load(d, Object.fromEntries(d.sheets.filter((s) => s.svg).map((s) => [s.svg, dir + encodeURIComponent(s.svg)])));
    });
}
// For the console.
window.pcbcraftSch = { get sch() { return sch; }, show, go };
