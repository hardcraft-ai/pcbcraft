// SPDX-License-Identifier: Apache-2.0
// PCBCraft page: parameters on the left, the board in the middle, the run and its history on the right.

import { BoardView, layerColor } from './view.js';
import { LayerPanels } from './panels.js';
import { Tracer } from './trace.js';
import { classColours, cssOf } from './classes.js';
import { unfilled } from './pours.js';
import { Finder } from './find.js';
import { partTip, placeTip } from './tip.js';
import { groupsOf, groupCss } from './groups.js';

const $ = (id) => document.getElementById(id);
const tauri = window.__TAURI__;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// Without the app around it the page replays recorded runs from ./demo (made with `--record`).
function demoBackend() {
  const handlers = {};
  const emit = (ev, data) => (handlers[ev] || []).forEach((f) => f(data));
  const load = async (name) => (await (await fetch(`demo/${name}.jsonl`)).text()).trim().split('\n').map((l) => JSON.parse(l));
  let scene = null;
  let stop = false;
  const points = [];
  const finish = (stage, last, seconds) => {
    scene.metrics = {
      unconnected_links: last.open ?? 0, clearance: 0, edge: 0, courtyard: 0, track_mm: last.length ?? 0, vias: last.vias_n ?? 0,
      acute_corners: 0, right_corners: 0, board_w: scene.bbox[2] - scene.bbox[0], board_h: scene.bbox[3] - scene.bbox[1], seconds,
    };
    points.push({ id: points.length + 1, time: new Date().toISOString(), stage, note: 'replay', metrics: { ...scene.metrics } });
    scene.points = points;
    scene.airwires = [];
    emit('done', scene);
  };
  const replay = async (name, stage, ms, apply) => {
    const lines = await load(name);
    const t0 = performance.now();
    stop = false;
    if (apply) scene = { ...lines[0], file: 'demo', roles: scene?.roles, can_optimize: false };
    let last = {};
    for (const ev of lines.slice(1)) {
      if (stop) break;
      await sleep(ms);
      emit('progress', ev);
      last = ev;
    }
    if (last.tracks) Object.assign(scene, { tracks: last.tracks, vias: last.vias });
    if (last.positions) last.positions.forEach((p, i) => Object.assign(scene.parts[i], { x: p[0], y: p[1], rot: p[2] }));
    if (last.bbox) scene.bbox = last.bbox;
    finish(stage, last, (performance.now() - t0) / 1000);
  };
  return {
    demo: true,
    listen: (ev, fn) => (handlers[ev] ||= []).push(fn),
    call: async (cmd) => {
      if (cmd === 'open_board') {
        scene = { ...(await load('place'))[0], file: 'demo: recorded run', points, airwires: [], metrics: {}, can_optimize: false };
        scene.roles = scene.layers.map((_, i) => (i === 0 ? 'h' : i === scene.layers.length - 1 ? 'v' : i % 2 ? '45' : '135'));
        return JSON.stringify(scene);
      }
      if (cmd === 'run_place') replay('place', 'place', 25, false).then(async () => {
        const placed = (await load('route'))[0];
        Object.assign(scene, { edges: placed.edges, outline: placed.outline, bbox: placed.bbox, parts: placed.parts, tracks: [], vias: [] });
        emit('done', scene);
      });
      if (cmd === 'run_route' || cmd === 'run_optimize') replay('route', 'route', 420, false);
      if (cmd === 'stop_run') stop = true;
      if (cmd === 'propose_size') return JSON.stringify({ width: 90, height: 65 });
      if (cmd === 'startup_path') return 'demo';
      return JSON.stringify(scene);
    },
  };
}

const backend = tauri
  ? {
      call: (cmd, args) => tauri.core.invoke(cmd, args),
      listen: (ev, fn) => tauri.event.listen(ev, (e) => fn(typeof e.payload === 'string' ? JSON.parse(e.payload || 'null') : e.payload)),
    }
  : demoBackend();

const view = new BoardView($('view'));
if (tauri) view.readModel = (path) => tauri.core.invoke('read_model', { path });
const flat = new LayerPanels($('panels'));
const tracer = new Tracer(view);
view.tool = tracer;
window.pcbcraft = { view, flat }; // for the browser console
let board = null;
let finder = null;
// For a host the page lives in (the VS Code tab): what it shows, to point an AI at.
window.pcbcraft = { view, flat, board: () => board, gpuPlace: (o) => gpuPlace(o) };
let busy = false;
let series = [];
let chartKind = '';
let runStart = 0;
let boxKey = '';
let onDone = null;

const STYLES = {
  balanced: { util: 0.3, spacing: 0.5, group: 0.5 },
  compact: { util: 0.42, spacing: 0.3, group: 0.3 },
  roomy: { util: 0.2, spacing: 1.0, group: 0.5 },
  grouped: { util: 0.3, spacing: 0.5, group: 3 },
  grid: { util: 0.25, spacing: 0.8, group: 0.5 },
};

// Small sounds, made here rather than played from files: a click for a part put down, a bright
// pair of notes when the work came out whole, a low falling one with every red message.
let audio = null;
function sound(kind) {
  if (!$('m_sound')?.checked) return;
  try {
    audio = audio || new (window.AudioContext || window.webkitAudioContext)();
    if (audio.state === 'suspended') audio.resume();
    const t = audio.currentTime;
    const note = (freq, to, start, length, level, type = 'sine') => {
      const osc = audio.createOscillator();
      const gain = audio.createGain();
      osc.type = type;
      osc.frequency.setValueAtTime(freq, t + start);
      if (to !== freq) osc.frequency.exponentialRampToValueAtTime(to, t + start + length);
      gain.gain.setValueAtTime(0.0001, t + start);
      gain.gain.exponentialRampToValueAtTime(level, t + start + 0.008);
      gain.gain.exponentialRampToValueAtTime(0.0001, t + start + length);
      osc.connect(gain).connect(audio.destination);
      osc.start(t + start);
      osc.stop(t + start + length + 0.02);
    };
    if (typeof kind === 'object') {
      // A track laid: a tiny tick, lower for a long track, a moment after the one before it.
      const freq = Math.max(900, Math.min(3400, 3400 - kind.mm * 45));
      note(freq, freq * 0.8, kind.after, 0.012, 0.035, 'triangle');
    } else if (kind === 'click') note(1800, 900, 0, 0.035, 0.12, 'square');
    else if (kind === 'tick') note(2600, 2600, 0, 0.014, 0.05);
    else if (kind === 'bling') {
      note(1175, 1175, 0, 0.22, 0.14);
      note(1760, 1760, 0.09, 0.42, 0.14);
    } else if (kind === 'blong') {
      note(233, 147, 0, 0.5, 0.2, 'triangle');
      note(117, 73, 0, 0.5, 0.12);
    }
  } catch {
    // No sound on this machine: the messages say the same.
  }
}

function status(html, err = false) {
  $('status').innerHTML = err ? `<span class="err">${html}</span>` : html;
  if (err) sound('blong');
}

const esc = (t) => String(t ?? '').replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);

// A question on the page itself, answered with one of two buttons (Enter and Escape do the same).
let answer = null;
function ask(html, yes = 'OK') {
  return new Promise((resolve) => {
    $('ask_text').innerHTML = html;
    $('ask_yes').textContent = yes;
    $('ask').style.display = 'grid';
    answer = (v) => {
      $('ask').style.display = 'none';
      answer = null;
      resolve(v);
    };
  });
}
$('ask_yes').addEventListener('click', () => answer?.(true));
$('ask_no').addEventListener('click', () => answer?.(false));

function setBusy(b) {
  busy = b;
  view.editable = !b;
  flat.editable = !b;
  const has = !!board;
  for (const id of ['place', 'route', 'route_anew', 'optimize', 'open', 'projects', 'fab', 'silk', 'silk_off', 'lock_all', 'unlock_all', 'lock_chips', 'start_over', 'reset', 'remove_project', 'tune', 'mark', 'release', 'proof']) $(id).disabled = b || (id !== 'open' && id !== 'projects' && !has);
  $('br_new').disabled = b;
  if (backend.demo) $('projects').disabled = true;
  if (backend.demo) $('fab').disabled = $('silk').disabled = $('silk_off').disabled = $('start_over').disabled = $('reset').disabled = $('remove_project').disabled = $('tune').disabled = $('mark').disabled = $('release').disabled = $('proof').disabled = true;
  if (!board?.project) $('release').disabled = true;
  if (!(board?.tracks || []).length) $('tune').disabled = true;
  $('stop').disabled = !b;
  $('kicad').disabled = !has || backend.demo;
  $('save').disabled = b || !board?.dirty;
  // The button that matters next wears the brass: Open until there is a board, Save while the
  // board here is ahead of its file.
  $('save').classList.toggle('go', !!board?.dirty);
  $('open').classList.toggle('go', !has);
  $('undo').disabled = b || !board?.undo;
  $('redo').disabled = b || !board?.redo;
  $('lock').disabled = b || view.selected < 0;
  $('b_layers_set').disabled = b || !has || backend.demo;
  $('b_planes_set').disabled = b || !has || backend.demo || (board?.layers.length ?? 0) < 4;
  $('b_vias').disabled = b || !has || backend.demo;
  $('b_like').disabled = b || !has || backend.demo;
}

const fmt = (v, d = 0) => (v === undefined || v === null ? '–' : Number(v).toFixed(d));

function show(data, keepCamera = false) {
  if (!data || data.error) {
    status(data?.error || 'no board', true);
    return;
  }
  const sameBox = boxKey === JSON.stringify(data.bbox);
  boxKey = JSON.stringify(data.bbox);
  board = data;
  $('drop').style.display = 'none';
  $('drop').classList.remove('over');
  // Stages and hand edits live here and in the restore points; the file changes only on Save.
  const on = (data.branches || []).find((b) => b.current)?.name;
  $('file').textContent = (data.project ? `${data.project}${on ? ` · ${on}` : ''}  ·  ` : '') + data.file + (data.dirty ? '  ·  not saved to the file' : '');
  view.setRegion(null);
  view.setScene(data, keepCamera && sameBox);
  flat.setScene(data);
  finder?.refresh();
  tracer.cancel();
  if (data.alike) alike(data.alike);
  legend(data);
  habits(data);
  gridEstimate();
  pollMemory();
  const m = data.metrics || {};
  const pads = data.parts.reduce((n, p) => n + p.pads.length, 0);
  const r = data.rules;
  $('info').innerHTML = [
    ['size', `${fmt(data.bbox[2] - data.bbox[0], 1)} × ${fmt(data.bbox[3] - data.bbox[1], 1)} mm${data.outline ? '' : ' (no outline yet)'}`],
    ['layers', data.layers.join(' ')],
    ['parts', `${data.parts.length} (${data.parts.filter((p) => p.locked).length} locked), ${pads} pads`],
    ['nets', `${m.nets ?? '–'}${data.zones.length ? `, planes/pours: ${data.zones.join(' ')}${unfilled(data) ? ` <b title="The file holds no copper for these zones, so only their outlines are drawn. pcbcraft fill pours them, or KiCad (B).">(${unfilled(data)})</b>` : ''}` : ''}`],
    ['rules', `track ${r.track_width}, clearance ${r.clearance}, via ${r.via_dia}/${r.via_drill}`],
    ...data.classes.map((c) => [c.name, `track ${c.track_width}, clearance ${c.clearance}`]),
  ].map(([k, v]) => `<span>${k}</span><span>${v}</span>`).join('');

  // One direction choice and one visibility button per copper layer.
  const roles = data.roles || [];
  if ($('r_layers').dataset.n !== String(data.layers.length)) {
    $('r_layers').dataset.n = data.layers.length;
    $('r_layers').innerHTML = data.layers
      .map((l, i) => `<label>${l} <select data-layer="${i}">${['h', 'v', '45', '135', 'x', 'any', 'plane'].map((o) => `<option ${o === roles[i] ? 'selected' : ''}>${o}</option>`).join('')}</select></label>`)
      .join('');
    $('layerbtns').innerHTML = data.layers
      .map((l, i) => `<button data-l="${i}" class="on" style="border-bottom:2px solid #${layerColor(i, data.layers.length).toString(16).padStart(6, '0')}">${l.replace('.Cu', '')}</button>`)
      .join('');
    $('layerbtns').querySelectorAll('button').forEach((b) =>
      b.addEventListener('click', () => {
        b.classList.toggle('on');
        view.layerOn[+b.dataset.l] = b.classList.contains('on');
        view.set('layerOn', view.layerOn);
      }),
    );
    $('p_board').value = data.outline ? 'keep' : 'size';
    propose();
  }
  const counts = [...new Set([2, 4, 6, 8, ...(data.fab_layers || []), data.layers.length])].sort((a, b) => a - b);
  $('b_layers').innerHTML = counts.map((n) => `<option ${n === data.layers.length ? 'selected' : ''}>${n}</option>`).join('');
  stackupChoices();
  $('b_vias').value = data.vias_open?.[0] ? 'open' : 'covered';
  marksInfo(data);
  $('b_fab').innerHTML = data.fab
    ? `Layer build-up and limits: <b>${data.fab}</b>.${(data.fab_notes || []).map((w) => `<br>⚠ ${w}`).join('')}`
    : '';
  metrics(m);
  points(data.points || []);
  branches(data.branches || []);
  $('optimize').title = data.can_optimize ? '' : data.can_tighten ? 'Pulls the copper tight where it lies: there is no routing from this session to re-route from' : 'Runs both stages: there is no routing from this session to continue from';
  select(-1);
  setBusy(false);
}

// The fab's build-ups for the chosen layer count, the usual one first.
function stackupChoices() {
  const n = +$('b_layers').value;
  const list = (board?.fab_stackups || []).filter((s) => s.layers === n);
  $('b_stackup').innerHTML = list.length
    ? list.map((s, i) => `<option value="${i}">${s.name} · ${s.thickness} mm · ${s.outer_oz}/${s.inner_oz} oz${s.default ? ' · default' : ''}</option>`).join('')
    : '<option value="">none in the fab profile</option>';
  $('b_stackup').dataset.n = n;
}

function metrics(m) {
  const errors = (m.clearance ?? 0) + (m.edge ?? 0) + (m.courtyard ?? 0) + (m.via_pad ?? 0);
  const tile = (v, label, cls = '') => `<div class="${cls}"><b>${v}</b><span>${label}</span></div>`;
  $('big').innerHTML =
    tile(fmt(m.unconnected_links), 'open links', m.unconnected_links ? 'no' : 'ok') +
    tile(fmt(errors), 'rule errors', errors ? 'no' : 'ok') +
    tile(fmt(m.vias), 'vias') +
    tile(fmt(m.track_mm, 0), 'track mm') +
    tile(fmt(m.airwire_mm, 0), 'airwire mm') +
    tile(`${fmt(m.acute_corners)} / ${fmt(m.right_corners)}`, 'sharp / 90° corners', m.acute_corners ? 'no' : '');
}

// The same tiles while a run is going, with what the run knows round by round. What it does not
// know yet (rule errors as the check counts them, corners) waits for the end.
function liveMetrics(ev) {
  const tile = (v, label, cls = '') => `<div class="${cls}"><b>${v}</b><span>${label}</span></div>`;
  if (ev.kind === 'place') {
    $('big').innerHTML =
      tile(`${ev.step}/${ev.steps}`, 'step') +
      tile(fmt(ev.overlap, 1), 'overlap mm²', ev.overlap > 0 ? 'no' : 'ok') +
      tile(`${fmt(ev.accepted * 100)} %`, 'moves accepted') +
      tile(fmt(ev.wire, 0), 'wiring mm') +
      tile(fmt(ev.temperature, 2), 'temperature') +
      tile('…', 'when done');
    return;
  }
  $('big').innerHTML =
    tile(fmt(ev.open), 'open links', ev.open ? 'no' : 'ok') +
    tile(fmt(ev.overlaps), `overlaps, ${fmt(ev.overlap_nets)} nets`, ev.overlaps ? 'no' : 'ok') +
    tile(fmt(ev.vias_n), 'vias') +
    tile(fmt(ev.length, 0), 'track mm') +
    tile(`${esc(ev.stage)} ${ev.iter}`, 'step and round') +
    tile(fmt(ev.rerouted), 're-routed nets');
}

// Memory: what the app holds now and at the most, and what the routing grid of the board will
// take before it is made (about 70 bytes a cell, from measured boards).
const GB = 1024 ** 3;
const bytes = (b) => (b >= GB ? `${fmt(b / GB, 1)} GB` : `${fmt(b / 1024 ** 2, 0)} MB`);
let memory = {};
function memLine(extra = {}) {
  Object.assign(memory, extra);
  const m = memory;
  if (m.now == null) {
    $('mem').innerHTML = '';
    return;
  }
  const high = m.installed && m.now > 0.5 * m.installed;
  const parts = [`memory <b class="${high ? 'high' : ''}">${bytes(m.now)}</b>`];
  if (m.peak) parts.push(`at the most ${bytes(m.peak)}${m.installed ? ` of ${bytes(m.installed)}` : ''}`);
  if (busy && m.maps) parts.push(`the router's maps ${bytes(m.maps)}`);
  else if (!busy && m.kept) parts.push(`${bytes(m.kept)} of it kept for Optimise`);
  $('mem').innerHTML = parts.join(' · ');
}
async function pollMemory() {
  if (backend.demo) return;
  try {
    memLine(JSON.parse(await backend.call('memory')));
  } catch {
    // An older app without the figure: nothing shown.
  }
}
// Every 2.5 s while a run is going, every 10 s otherwise.
let memTick = 0;
setInterval(() => (busy || ++memTick % 4 === 0) && pollMemory(), 2500);
function gridEstimate() {
  if (!board) return;
  // FLUVA has no grid to take memory.
  if ($('r_router').value === 'fluva') {
    $('r_mem').innerHTML = '';
    return;
  }
  const g = +$('r_grid').value;
  const [x0, y0, x1, y1] = board.bbox;
  const cells = ((x1 - x0) / g + 40) * ((y1 - y0) / g + 40) * board.layers.length;
  const est = cells * 70;
  const big = memory.installed && est > 0.25 * memory.installed;
  $('r_mem').innerHTML = `The routing grid: ${fmt(cells / 1e6, 1)} M cells, about <b${big ? ' style="color:var(--bad)"' : ''}>${bytes(est)}</b> of memory${big ? '. A coarser grid takes a quarter of it at 0.2 mm.' : '.'}`;
}
$('r_grid').addEventListener('change', gridEstimate);
$('r_router').addEventListener('change', gridEstimate);
// The settings FLUVA passes by are dimmed while it is chosen, and come back with VINKA: the grid,
// the patience of its negotiation, and blind vias (FLUVA lays through vias only).
const VINKA_ONLY = { r_grid: 'FLUVA has no grid', r_patience: 'FLUVA runs passes until one closes nothing, not to a patience', r_blind: 'FLUVA lays through vias only' };
function routerOnly() {
  const fluva = $('r_router').value === 'fluva';
  for (const [id, why] of Object.entries(VINKA_ONLY)) {
    const el = $(id);
    const label = el.closest('label');
    if (el.dataset.title === undefined) el.dataset.title = label?.title ?? '';
    el.disabled = fluva;
    if (label) {
      label.style.opacity = fluva ? 0.45 : '';
      label.title = fluva ? `VINKA only: ${why}.` : el.dataset.title;
    }
  }
  // FLUVA's trials (tracks at any angle, the placement asked again in stages): the app's fields.
  const app = !!tauri && !backend.demo && !window.__pcbcraftHost, staged = +$('r_stages').value > 0;
  document.querySelectorAll('.fluvaonly').forEach((e) => {
    const c = e.classList;
    e.style.display = fluva && (!c.contains('apponly') || app) && (!c.contains('stagedonly') || staged) ? '' : 'none';
  });
}
$('r_router').addEventListener('change', routerOnly);
$('r_stages').addEventListener('input', routerOnly);
$('r_stages').addEventListener('change', routerOnly);
routerOnly();
// FLUVA's trials as a request to route names them: what the fields say, nothing where they are not shown.
function routeTrials() {
  const t = {};
  if ($('r_router').value !== 'fluva' || $('r_any').closest('label').style.display === 'none') return t;
  if ($('r_any').checked) t.any_angle = true;
  const stages = Math.floor(+$('r_stages').value || 0);
  if (stages > 0) {
    t.replace = String(stages);
    const charge = $('r_charge').value.trim();
    if (charge) t.replace_charge = charge;
    if (+$('r_aturn').value > 0) t.replace_angle = String(+$('r_aturn').value);
  }
  return t;
}

function points(list) {
  const routed = list.filter((p) => ['route', 'optimize'].includes(p.stage));
  const score = (p) => (p.metrics.unconnected_links ?? 0) * 1e6 + ((p.metrics.clearance ?? 0) + (p.metrics.edge ?? 0)) * 1e5 + (p.metrics.vias ?? 0) * 5 + (p.metrics.track_mm ?? 0);
  const best = routed.length ? routed.reduce((a, b) => (score(b) < score(a) ? b : a)) : null;
  $('points').innerHTML = [...list]
    .reverse()
    .map((p) => {
      const m = p.metrics || {};
      const err = (m.clearance ?? 0) + (m.edge ?? 0) + (m.courtyard ?? 0) + (m.via_pad ?? 0);
      const tip = `${p.time}\n${p.note || ''}\n${JSON.stringify(p.params || {})}`.replace(/"/g, '&quot;');
      return `<tr class="${best && p.id === best.id ? 'best' : ''}" title="${tip}"><td>${p.id}</td><td>${p.stage}</td><td>${fmt(m.unconnected_links)}</td><td>${fmt(err)}</td><td>${fmt(m.track_mm)}</td><td>${fmt(m.vias)}</td><td>${fmt(m.seconds, 1)}</td><td><button data-id="${p.id}">Back</button></td></tr>`;
    })
    .join('');
  $('points').querySelectorAll('button').forEach((b) =>
    b.addEventListener('click', async () => {
      if (busy) return;
      try {
        show(JSON.parse(await backend.call('restore_point', { id: +b.dataset.id })), true);
        status(`Restore point <b>#${b.dataset.id}</b> is on the screen. The board file is as it was: <b>Save</b> when this is the one you want.`);
      } catch (e) {
        status(String(e), true);
      }
    }),
  );
}

// The branches of the project: other takes on this board, each with its last result.
function branches(list) {
  $('branchbox').style.display = list.length ? '' : 'none';
  $('branches').innerHTML = list
    .map((b) => {
      const m = b.last?.metrics || {};
      const mm = (v) => String(+Number(v).toFixed(1));
      const size = b.last && m.board_w ? `${mm(m.board_w)} × ${mm(m.board_h)}` : '–';
      const act = b.current ? '<i>in use</i>' : `<button data-del="${esc(b.name)}" title="Remove this branch and its restore points">×</button>`;
      const tip = `${b.current ? '' : 'Click to open this branch. '}${b.points} restore point${b.points === 1 ? '' : 's'}${b.last ? `, the last: #${b.last.id} ${b.last.stage}` : ''}${b.time ? `\nlast commit ${b.time}` : ''}`;
      return `<tr class="${b.current ? 'best' : ''}" data-go="${b.current ? '' : esc(b.name)}" title="${esc(tip)}"><td>${esc(b.name)}</td><td>${fmt(m.unconnected_links)}</td><td>${fmt(m.track_mm)}</td><td>${size}</td><td>${act}</td></tr>`;
    })
    .join('');
  $('branches').querySelectorAll('tr').forEach((tr) =>
    tr.addEventListener('click', (e) => {
      if (tr.dataset.go && !e.target.closest('button')) goBranch(tr.dataset.go);
    }),
  );
  $('branches').querySelectorAll('button[data-del]').forEach((b) => b.addEventListener('click', () => dropBranch(b.dataset.del)));
}

async function goBranch(name) {
  if (busy || !board) return;
  const from = (board.branches || []).find((b) => b.current)?.name;
  if (board.dirty && !(await ask(`The board has changes that are not in its file yet.\n\nThey are saved to <b>${esc(from)}</b> before <b>${esc(name)}</b> is opened.`, 'Save and go'))) return;
  try {
    $('r_layers').dataset.n = '';
    show(JSON.parse(await backend.call('branch_switch', { name, save: !!board.dirty })));
    status(`Branch <b>${esc(name)}</b> is open. <b>${esc(from)}</b> is kept as it stood.`);
  } catch (e) {
    status(String(e), true);
  }
}

async function newBranch() {
  const name = $('br_name').value.trim();
  if (busy || !board || !name) return;
  try {
    show(JSON.parse(await backend.call('branch_new', { name })), true);
    $('br_name').value = '';
    status(`Branch <b>${esc(name)}</b> started from the board as it stands, and in use. What you do now stays on it.`);
  } catch (e) {
    status(String(e), true);
  }
}

async function dropBranch(name) {
  if (busy || !board) return;
  if (!(await ask(`Remove the branch <b>${esc(name)}</b>?\n\nIts board and its restore points go with it.`, 'Remove'))) return;
  try {
    show(JSON.parse(await backend.call('branch_delete', { name })), true);
    status(`Branch <b>${esc(name)}</b> removed.`);
  } catch (e) {
    status(String(e), true);
  }
}
$('b_vias').addEventListener('change', async () => {
  if (!board || busy) return;
  const covered = $('b_vias').value === 'covered';
  try {
    show(JSON.parse(await backend.call('set_vias', { covered })), true);
    status(covered ? 'Vias are covered by solder mask: names may be printed over them.' : 'Vias are open in the mask: their rings show, and no ink goes on them. Place the names again to move ink off them.');
  } catch (e) {
    status(String(e), true);
  }
});
$('br_new').addEventListener('click', newBranch);
$('br_name').addEventListener('keydown', (e) => {
  if (e.key === 'Enter') newBranch();
});

// The projects of the workspace, on the sheet the app opens with.
async function listProjects() {
  if (backend.demo) return;
  try {
    const w = JSON.parse(await backend.call('workspace_list'));
    $('ws_root').innerHTML =
      `Your workspace: <b>${esc(w.root)}</b>` +
      (w.synced ? `<br>⚠ This folder is copied back and forth by ${esc(w.synced)}, which breaks git repositories. Set PCBCRAFT_HOME to a folder that is not.` : '');
    $('projbox').style.display = w.projects.length ? '' : 'none';
    $('projlist').innerHTML = w.projects
      .map((p, i) => {
        const m = p.last?.metrics || {};
        const what = !p.board ? 'a schematic, no board yet' : p.last ? `${m.board_w ? `${fmt(m.board_w, 1)} × ${fmt(m.board_h, 1)} mm, ` : ''}${fmt(m.unconnected_links)} open` : 'not worked on yet';
        const tip = p.from ? `taken ${p.taken} from ${p.from}` : p.dir;
        return `<tr data-i="${i}" title="${esc(tip)}"><td>${esc(p.name)}</td><td>${esc(p.branch || '')}</td><td>${what}</td></tr>`;
      })
      .join('');
    $('projlist').querySelectorAll('tr').forEach((tr) =>
      tr.addEventListener('click', () => {
        const p = w.projects[+tr.dataset.i];
        if (busy || !(p.board || p.schematic)) return;
        hideProjects();
        openBoard(p.board || p.schematic);
      }),
    );
  } catch (e) {
    status(String(e), true);
  }
}

function showProjects() {
  listProjects();
  $('drop').style.display = 'grid';
  $('drop').classList.toggle('over', !!board);
}

function hideProjects() {
  if (board) $('drop').style.display = 'none';
  $('drop').classList.remove('over');
}
$('projects').addEventListener('click', () => (board && $('drop').style.display !== 'none' ? hideProjects() : showProjects()));
$('drop').addEventListener('click', (e) => {
  if (e.target === $('drop')) hideProjects();
});

function chart() {
  const c = $('chart');
  const g = c.getContext('2d');
  const [w, h] = [c.width, c.height];
  g.clearRect(0, 0, w, h);
  if (!series.length) return;
  const names = chartKind === 'place' ? ['wiring mm', 'overlap mm²'] : ['overlaps', 'track mm'];
  const colors = ['#35d6ee', '#d9b45a'];
  g.font = '22px system-ui';
  [0, 1].forEach((k) => {
    const vals = series.map((s) => s[k]);
    const max = Math.max(...vals, 1e-9);
    g.strokeStyle = colors[k];
    g.fillStyle = colors[k];
    g.lineWidth = 3;
    g.beginPath();
    vals.forEach((v, i) => {
      const x = 16 + (i / Math.max(vals.length - 1, 1)) * (w - 32);
      const y = h - 18 - (v / max) * (h - 70);
      i ? g.lineTo(x, y) : g.moveTo(x, y);
      if (vals.length < 60) g.fillRect(x - 3, y - 3, 6, 6);
    });
    g.stroke();
    g.fillText(`${names[k]}: ${fmt(vals[vals.length - 1], vals[vals.length - 1] < 100 ? 1 : 0)}`, 16 + k * (w / 2), 30);
  });
  // Where stage two starts.
  const split = series.findIndex((s) => s.stage === 'optimize');
  if (split > 0) {
    const x = 16 + (split / Math.max(series.length - 1, 1)) * (w - 32);
    g.strokeStyle = '#263042';
    g.setLineDash([6, 6]);
    g.beginPath();
    g.moveTo(x, 44);
    g.lineTo(x, h - 10);
    g.stroke();
    g.setLineDash([]);
  }
}

function placeParams() {
  const mode = $('p_board').value;
  return {
    style: $('p_style').value,
    seed: +$('p_seed').value,
    effort: +$('p_effort').value,
    spacing: +$('p_spacing').value,
    utilization: +$('p_util').value,
    group: +$('p_group').value,
    rotate: $('p_rotate').checked,
    sides: $('p_sides').value,
    fit: mode === 'fit',
    ...(mode === 'size' ? { width: +$('p_w').value, height: +$('p_h').value } : {}),
    // Empty: the corners as the board had them, or the usual rounding.
    ...($('p_corner').value !== '' ? { corner: +$('p_corner').value } : {}),
  };
}

function routeParams(passes) {
  return {
    router: $('r_router').value,
    grid: +$('r_grid').value,
    max_iter: +$('r_iter').value,
    via_cost: +$('r_via').value,
    dir_penalty: +$('r_dir').value,
    patience: +$('r_patience').value,
    fanout_pitch: +$('r_fanout').value,
    planes: $('r_planes').checked,
    blind: $('r_blind').checked,
    layers: [...$('r_layers').querySelectorAll('select')].map((s) => s.value),
    passes,
    opt_via_cost: +$('o_via').value,
    opt_dir_penalty: +$('o_dir').value,
    centre: $('o_centre').checked,
    live: $('r_live').checked,
    ...routeTrials(),
  };
}

// The copper net by net while a routing runs, for drawing every track as it is laid.
let live = null;
let liveDue = false;
function liveFrom(tracks, vias) {
  live = new Map();
  const of = (net) => {
    if (!live.has(net)) live.set(net, [[], []]);
    return live.get(net);
  };
  for (const t of tracks) of(t[6])[0].push(t);
  for (const v of vias) of(v[4])[1].push(v);
}
function liveDraw() {
  liveDue = false;
  if (!live) return;
  const tracks = [];
  const vias = [];
  for (const [t, v] of live.values()) {
    tracks.push(...t);
    vias.push(...v);
  }
  view.setCopper(tracks, vias);
  flat.setCopper(tracks, vias);
}
backend.listen('live', (changes) => {
  if (!live || !busy) return;
  let ticks = 0;
  for (const [net, t, v] of changes) {
    if (t.length || v.length) live.set(net, [t, v]);
    else live.delete(net);
    // Every net laid ticks, a few to a picture at most: the rhythm of the board coming about.
    if (t.length && ticks < 6) {
      const mm = t.reduce((sum, q) => sum + Math.hypot(q[2] - q[0], q[3] - q[1]), 0);
      sound({ mm, after: ticks * 0.005 });
      ticks++;
    }
  }
  // One picture per screen refresh, however fast the nets come.
  if (!liveDue) {
    liveDue = true;
    requestAnimationFrame(liveDraw);
  }
});

async function propose() {
  $('p_util_v').textContent = `${Math.round(+$('p_util').value * 100)} %`;
  $('r_dir_v').textContent = (+$('r_dir').value).toFixed(1);
  if (!board) return;
  try {
    const s = JSON.parse(await backend.call('propose_size', { params: JSON.stringify({ ...placeParams(), width: 0, height: 0 }) }));
    $('p_w').value = s.width;
    $('p_h').value = s.height;
  } catch (e) {
    status(String(e), true);
  }
}

async function run(cmd, params, kind) {
  if (!board || busy) return;
  series = [];
  chartKind = kind;
  runStart = performance.now();
  $('warn').innerHTML = '';
  view.setConflicts([]);
  flat.setConflicts([]);
  flat.setRoles(routeParams(0).layers);
  if (kind === 'place') {
    view.setCopper([], []);
    view.setAirwires([]);
    flat.setCopper([], []);
  }
  // A new routing starts from bare pads; stage two, and routing the rest, carry on from the
  // copper that is there.
  if (cmd === 'run_route' && params.rest) liveFrom(board.tracks || [], board.vias || []);
  else if (cmd === 'run_route') {
    liveFrom([], []);
    view.setCopper([], []);
    flat.setCopper([], []);
  } else if (cmd === 'run_optimize') liveFrom(board.tracks || [], board.vias || []);
  else live = null;
  setBusy(true);
  status(`${cmd.replace('run_', '')} started…`);
  try {
    await backend.call(cmd, { params: JSON.stringify(params) });
  } catch (e) {
    setBusy(false);
    status(String(e), true);
  }
}

backend.listen('progress', (ev) => {
  if (!ev) return;
  if (ev.kind === 'place') {
    view.setPositions(ev.positions);
    flat.setPositions(ev.positions);
    if (JSON.stringify(ev.bbox) !== boxKey) {
      // The placer works in another area than the board was drawn in: follow it.
      boxKey = JSON.stringify(ev.bbox);
      view.board.visible = false;
      view.setRegion(ev.bbox);
      view.frameBox(ev.bbox);
    }
    series.push([ev.wire, ev.overlap]);
    liveMetrics(ev);
    status(`placing <b>${ev.step}/${ev.steps}</b> · wiring <b>${fmt(ev.wire, 0)} mm</b> · overlap <b>${fmt(ev.overlap, 1)} mm²</b> · accepted ${fmt(ev.accepted * 100)} %`);
  } else {
    view.setCopper(ev.tracks, ev.vias);
    view.setConflicts(ev.conflicts);
    // The whole board as it stands after the round: the track-by-track picture starts over from it.
    if (live) liveFrom(ev.tracks, ev.vias);
    flat.setCopper(ev.tracks, ev.vias);
    flat.setConflicts(ev.conflicts);
    flat.setOpen(ev.open);
    series.push(Object.assign([ev.overlaps, ev.length], { stage: ev.stage }));
    liveMetrics(ev);
    if (ev.mem != null) memLine({ now: ev.mem, maps: ev.maps, peak: Math.max(memory.peak || 0, ev.mem) });
    status(
      `${ev.stage} <b>${ev.iter}</b> · re-routed <b>${ev.rerouted}</b> nets · overlaps <b>${ev.overlaps}</b> in ${ev.overlap_nets} nets · open ${ev.open} · <b>${fmt(ev.length, 0)} mm</b> · ${ev.vias_n} vias · ${ev.ms} ms`,
    );
  }
  chart();
});

// A change made outside: the board file was written by another program (KiCad) since it was
// read or written here. Taken once KiCad has let go of the board.
let outside = null;
let kicadSaid = false;
async function checkOutside() {
  if (!board || busy || backend.demo || outside || answer) return;
  let found;
  try {
    found = JSON.parse(await backend.call('outside_change'));
  } catch {
    return;
  }
  if (!found) return;
  if (found.kicad) {
    if (!kicadSaid) status(`KiCad has the board open and has saved changes (${esc(found.headline)}). They are taken once it is closed there.`);
    kicadSaid = true;
    return;
  }
  kicadSaid = false;
  // Taken without asking: the file as it was changed is the board now, and what was on the
  // screen stays a restore point. A dialog here stopped the work whenever another tool (an
  // assistant's) wrote the file; a better way to tell such changes apart comes later.
  outside = found;
  try {
    const r = JSON.parse(await backend.call('outside_answer', { answer: 'take', lock: false, name: '', scope: 'board', said: '' }));
    show(r, true);
    setBusy(false);
    status(`Changed outside PCBCraft and taken: <b>${esc(found.headline)}</b>. What was here before is a restore point (Restore points brings it back).`);
  } catch (e) {
    status(`<span class="err">The board was changed outside PCBCraft, and taking it failed: ${esc(String(e))}</span>`);
  } finally {
    outside = null;
  }
}
// The dialog that asked what to do with a change made outside (take it, go back, later, or make a
// habit of it). Not shown for now (see checkOutside); kept for the better way.
// eslint-disable-next-line no-unused-vars
function outsideDialog(found) {
  outside = found;
  $('out_title').textContent = `The board was changed outside PCBCraft: ${found.headline}`;
  $('out_lines').innerHTML = found.lines.map((l) => `<li><b>${esc(l.slice(0, 5).trim())}</b> ${esc(l.slice(6))}</li>`).join('');
  $('out_note').innerHTML = found.dirty
    ? 'The board on the screen has results that were never saved to the file. They stay as restore points, but what is taken now is the file as it was changed outside.'
    : 'Take them as they are, or make a habit of them: then this is how such things are done from now on.';
  $('out_lock_row').style.display = found.moved.length ? 'grid' : 'none';
  $('out_lock').checked = true;
  $('out_habit').style.display = 'none';
  $('out_teach').textContent = 'Make a habit of it…';
  $('out_teach').disabled = $('out_back').disabled = !found.workspace;
  for (const id of ['out_name', 'out_said']) $(id).value = '';
  $('out_scope').value = 'board';
  $('out_scope').options[1].textContent = found.project ? `every board of the project ${found.project}` : 'every board of this project';
  $('out_how').innerHTML = board.assistant
    ? 'Your assistant works out what the habit is to do, from what you changed and what you say here. You see what it came to under Habits, and can switch it off.'
    : 'The habit is kept with what you changed and said. It does nothing until it is worked out: by your AI assistant with <code>pcbcraft habits … --show</code>, or by the one set with <code>pcbcraft home --assistant</code>.';
  $('outside').style.display = 'grid';
  sound('tick');
}
async function answerOutside(what) {
  const args = { answer: what, lock: $('out_lock').checked && outside.moved.length > 0, name: $('out_name').value.trim(), scope: $('out_scope').value, said: $('out_said').value.trim() };
  try {
    const r = JSON.parse(await backend.call('outside_answer', args));
    $('outside').style.display = 'none';
    const was = outside;
    outside = null;
    show(r, true);
    setBusy(false);
    if (what === 'take') status(`Taken: <b>${esc(was.headline)}</b> changed by hand is the board now, and a restore point.`);
    else if (what === 'back') status('The board is back as PCBCraft made it. What was changed by hand is kept as a restore point.');
    else if (what === 'later') status('Not decided. The file keeps what was changed outside; the board here is as it was.');
    else if (what === 'habit') {
      status(`Taken, and the habit <b>${esc(args.name)}</b> is made.${r.assistant ? ' Your assistant is working it out …' : ' It does nothing until it is worked out.'}`);
      if (r.assistant) workHabit(args.name);
    }
  } catch (e) {
    $('out_note').innerHTML = `<span class="err">${esc(String(e))}</span>`;
    sound('blong');
  }
}
$('out_take').addEventListener('click', () => answerOutside('take'));
$('out_back').addEventListener('click', () => answerOutside('back'));
$('out_later').addEventListener('click', () => answerOutside('later'));
$('out_teach').addEventListener('click', () => {
  if ($('out_habit').style.display === 'none') {
    $('out_habit').style.display = 'block';
    $('out_teach').textContent = 'Make the habit';
    $('out_name').focus();
    return;
  }
  if (!$('out_name').value.trim()) {
    $('out_name').focus();
    return;
  }
  answerOutside('habit');
});
window.addEventListener('focus', () => setTimeout(checkOutside, 300));
setInterval(checkOutside, 4000);

// Copper drawn by hand. Every change goes to the engine, which takes it or says why not; the
// spots of the board that look like what was done come back with it.
function trackTool(on) {
  if (on && (busy || !board || !view.editable)) return;
  tracer.set(on);
  $('t_track').classList.toggle('on', tracer.active);
}
$('t_track').addEventListener('click', () => trackTool(!tracer.active));
tracer.onSay = (html, bad) => {
  if (html) status(html, bad);
  if (bad) sound('blong');
};
async function copperEdit(edit) {
  try {
    const r = JSON.parse(await backend.call('copper_edit', { edit: JSON.stringify(edit) }));
    show(r, true);
    setBusy(false);
    const n = r.alike?.hits?.length || 0;
    status(`${esc(edit.note || 'Copper changed')}: ${esc(r.copper || '')}${n ? `. <b>${n} spot${n === 1 ? '' : 's'}</b> of the board look like what you did: see <i>Like this</i> on the right.` : ''}`);
    sound(n ? 'bling' : 'tick');
  } catch (e) {
    status(esc(String(e)), true);
    sound('blong');
  }
}
tracer.onCommit = (edit) => copperEdit(edit);
tracer.onDelete = (ids, hit) => copperEdit({ drop: ids, note: `${hit.kind === 'via' ? 'A via' : 'A track'} of ${board?.nets?.[hit.net] || 'its net'} taken up` });

// The spots like what was drawn: marked on the board, listed with yes and no.
let hits = [];
function alike(a) {
  hits = a.hits || [];
  tracer.marks = hits;
  tracer.drawn();
  $('alikebox').style.display = hits.length ? 'block' : 'none';
  $('alike').innerHTML = hits
    .map((h, i) => `<div class="hit" data-i="${i}"><span class="n">${i + 1}</span><span class="where">${esc(h.pad || 'track')} <i>${esc(h.net)}</i> ${esc(h.layer)}</span><span class="like" title="How much the surroundings look like yours; where you changed it, how much it looks like before → after">${Math.round(h.context * 100)} %</span><button data-yes="${i}" title="Yes: put it right the same way (your assistant does it)">✓</button><button data-no="${i}" title="No: it is not one; it is not offered again">✗</button></div>`)
    .join('');
  $('alike').querySelectorAll('.hit').forEach((d) => {
    d.addEventListener('mouseenter', () => {
      tracer.lit = +d.dataset.i;
      tracer.drawn();
    });
    d.addEventListener('mouseleave', () => {
      tracer.lit = -1;
      tracer.drawn();
    });
  });
  $('alike').querySelectorAll('[data-yes]').forEach((b) => b.addEventListener('click', () => answerHits('yes', [+b.dataset.yes])));
  $('alike').querySelectorAll('[data-no]').forEach((b) => b.addEventListener('click', () => answerHits('no', [+b.dataset.no])));
}
async function answerHits(answer, which) {
  try {
    const r = JSON.parse(await backend.call('hits_answer', { answer, which, said: $('al_said').value.trim() }));
    if (answer === 'no') {
      show(r, true);
      setBusy(false);
      status(`Left as ${which.length === 1 ? 'it is' : 'they are'}, and noted: not offered again.`);
      return;
    }
    hits = [];
    alike({ hits: [] });
    working.add('hits');
    status(`Your assistant puts ${which.length} spot${which.length === 1 ? '' : 's'} right like your drawing … (the board is saved first)`);
  } catch (e) {
    status(esc(String(e)), true);
    sound('blong');
  }
}
$('al_yes').addEventListener('click', () => hits.length && answerHits('yes', hits.map((_, i) => i)));
$('al_no').addEventListener('click', () => hits.length && answerHits('no', hits.map((_, i) => i)));
$('al_habit').addEventListener('click', async () => {
  const name = $('al_name').value.trim();
  if (!name) {
    $('al_name').focus();
    return;
  }
  try {
    const r = JSON.parse(await backend.call('hits_habit', { name, scope: $('al_scope').value, said: $('al_said').value.trim() }));
    show(r, true);
    setBusy(false);
    status(`The habit <b>${esc(name)}</b> is made of your drawing: <i>Finish</i> beside it puts such spots right after a later routing.`);
  } catch (e) {
    status(esc(String(e)), true);
  }
});

// The habits that hold for the board: each with a tick to switch it off and on.
const working = new Set();
function habits(data) {
  const list = data.habits || [];
  $('habitbox').style.display = list.length ? 'block' : 'none';
  const scope = { board: 'board', project: 'project', all: 'all projects' };
  $('habits').innerHTML = list
    .map((h, i) => {
      const what = working.has(h.name)
        ? h.finish ? 'the assistant is putting such spots right …' : 'the assistant is working it out …'
        : h.open
          ? 'not worked out yet: it does nothing'
          : `${esc(h.does)}${Object.entries(h.options).filter(([, o]) => o.length).map(([s, o]) => ` <code>${esc(s)} ${esc(o.join(' '))}</code>`).join('')}${h.needs ? `<div class="needs">needs: ${esc(h.needs)}</div>` : ''}`;
      const tip = [h.said ? `You said: ${h.said}` : '', `Learned on ${h.board}, ${h.made}:`, ...h.changes.slice(0, 12), h.why ? `Why: ${h.why}` : ''].filter(Boolean).join('\n');
      const work = data.assistant && !working.has(h.name) ? `<button data-work="${i}" title="Hand it to your assistant to be worked out${h.open ? '' : ' anew'}">${h.open ? 'Work out' : '↻'}</button>` : '';
      const finish = data.assistant && h.finish && h.on && !working.has(h.name) ? `<button data-finish="${i}" title="Finishing pass: your assistant finds the spots that look like the one you put right, and puts them right the same way, one by one">Finish</button>` : '';
      return `<div class="habit${h.on ? '' : ' off'}" title="${esc(tip)}"><div class="top"><input type="checkbox" data-on="${i}" ${h.on ? 'checked' : ''}><b>${esc(h.name)}</b><i>${scope[h.scope] || h.scope}</i>${finish}${work}<button data-drop="${i}" title="Drop this habit for good">×</button></div><div class="what">${what}</div></div>`;
    })
    .join('');
  const call = async (cmd, args, said) => {
    try {
      show(JSON.parse(await backend.call(cmd, args)), true);
      setBusy(false);
      status(said);
    } catch (e) {
      status(String(e), true);
    }
  };
  $('habits').querySelectorAll('[data-on]').forEach((b) =>
    b.addEventListener('change', () => {
      const h = list[+b.dataset.on];
      call('habit_switch', { name: h.name, on: b.checked }, `The habit <b>${esc(h.name)}</b> is ${b.checked ? 'on' : 'off'}. Run the stage again to see what it changes.`);
    }),
  );
  $('habits').querySelectorAll('[data-drop]').forEach((b) =>
    b.addEventListener('click', async () => {
      const h = list[+b.dataset.drop];
      if (await ask(`Drop the habit <b>${esc(h.name)}</b> for good?\nTo try a run without it, untick it instead.`, 'Drop')) call('habit_drop', { name: h.name }, `The habit <b>${esc(h.name)}</b> is dropped.`);
    }),
  );
  $('habits').querySelectorAll('[data-work]').forEach((b) => b.addEventListener('click', () => workHabit(list[+b.dataset.work].name)));
  $('habits').querySelectorAll('[data-finish]').forEach((b) => b.addEventListener('click', () => workHabit(list[+b.dataset.finish].name, 'habit_finish')));
}
async function workHabit(name, cmd = 'habit_work') {
  if (working.has(name)) return;
  working.add(name);
  if (board) habits(board);
  try {
    await backend.call(cmd, { name });
  } catch (e) {
    working.delete(name);
    if (board) habits(board);
    status(String(e), true);
  }
}
backend.listen('assistant', (ev) => {
  if (ev.line.trim()) status(`Assistant, on <b>${esc(ev.name)}</b>: ${esc(ev.line.slice(0, 200))}`);
});
backend.listen('assistant_done', (ev) => {
  working.delete(ev.habit.name);
  working.delete('hits');
  if (ev.view && ev.view.parts && !busy) {
    show(ev.view, true);
    setBusy(false);
  } else if (board) habits(board);
  if (ev.habit.error) {
    status(esc(ev.habit.error), true);
    sound('blong');
  } else if (ev.habit.finished !== undefined) {
    status(`Finishing pass with <b>${esc(ev.habit.name)}</b>: ${ev.habit.finished ? `${ev.habit.finished} spot(s) put right, each a restore point of its own` : 'nothing was changed'}.`);
    sound('bling');
  } else {
    status(`The habit <b>${esc(ev.habit.name)}</b> is worked out: ${esc(ev.habit.does || ev.habit.options || '')}${ev.habit.needs ? ` It needs: ${esc(ev.habit.needs)}` : ''}`);
    sound('bling');
  }
});

backend.listen('warnings', (list) => {
  $('warn').innerHTML = (list || []).slice(0, 12).map((w) => `<li>${w}</li>`).join('');
});

// From an editor the page lives in (VS Code): the board file as it is now, written by another
// program, and a place on the board to look at.
backend.listen('reload', (data) => {
  show(data, true);
  status('The board file was written: shown as it is now.');
});
backend.listen('look', (p) => {
  view.frameBox([p.x - 4, p.y - 4, p.x + 4, p.y + 4]);
  view.setConflicts([[p.x, p.y, p.layer ?? 0]]);
});

backend.listen('done', (data) => finished(data));
function finished(data) {
  hideGpu();
  setTimeout(() => onDone && onDone(), 50);
  if (data?.error) {
    setBusy(false);
    // Back to the figures of the board as it is: the run's own are of no account.
    if (board) metrics(board.metrics || {});
    status(data.error, true);
    return;
  }
  show(data, true);
  const m = data.metrics || {};
  const p = (data.points || []).at(-1);
  const stage = p?.stage;
  const routedNow = stage === 'route' || stage === 'optimize';
  const whole = !m.unconnected_links && !((m.clearance ?? 0) + (m.edge ?? 0) + (m.keepout ?? 0) + (m.via_pad ?? 0));
  status(
    `Done in <b>${fmt((performance.now() - runStart) / 1000, 1)} s</b> · open links <b>${fmt(m.unconnected_links)}</b> · rule errors <b>${fmt((m.clearance ?? 0) + (m.edge ?? 0) + (m.courtyard ?? 0) + (m.via_pad ?? 0))}</b>${p ? ` · kept as restore point <b>#${p.id}</b>` : ''}. The board file is untouched until you save.`,
    routedNow && !whole,
  );
  if (routedNow && whole) sound('bling');
}

// Open a board, a schematic or a project file. A file outside the workspace is not worked on
// where it lies: its project is copied into the workspace first (asked, unless `sure`), or the
// copy made earlier is opened.
async function openBoard(path, sure = false) {
  try {
    let note = 'Board loaded. Place the parts, or route the layout as it is.';
    let took = '';
    let odd = [];
    if (!backend.demo) {
      const w = JSON.parse(await backend.call('workspace_place', { path }));
      if (w.inside) {
        path = w.path;
      } else if (w.known) {
        path = w.known.board || w.known.schematic;
        took = `This project was taken into your workspace on ${esc(w.known.taken.slice(0, 10))} as <b>${esc(w.known.name)}</b>: that one is open now, not the folder you picked. `;
      } else {
        const d = w.would;
        const counts = d.counts.map((c) => `${c.files} to ${esc(c.folder)}`).join(', ');
        const stay = d.left.length ? `\n${d.left.length} stay behind: backups, caches, what its old repository ignored.` : '';
        const eagle = d.eagle ? '\n\nIt is an Eagle board: KiCad converts it to a KiCad board, the parts’ names are placed anew so that they can be read, and the Eagle files are kept beside it as they are.' : '';
        const go = sure || (await ask(`<b>${esc(d.name)}</b> is outside your workspace.\n\nPCBCraft copies it to\n${esc(d.dir)}\nas a git repository of its own and works on the copy. The folder it is in now is read, never changed.${eagle}\n\n${d.files} files: ${counts}.${stay}`, 'Take it in'));
        if (!go) return;
        status('Taking the project into the workspace…');
        const r = JSON.parse(await backend.call('adopt_project', { path }));
        path = r.board || r.schematic;
        took = `Taken into the workspace as <b>${esc(r.name)}</b>, ${r.files} files; the folder it came from is as it was. `;
        if (r.converted) took += `Converted from Eagle with ${esc(r.converted.with)}: ${r.converted.parts} parts, ${r.converted.nets} nets${r.names ? `; names placed anew, ${r.names[2]} of ${r.names[3]} readable (before: ${r.names[0]} of ${r.names[1]})` : ''}. `;
        odd = r.outside.map((o) => `The project refers to ${esc(o)}, outside its own folder: that was not taken.`);
        if (r.netlist === 'differs') odd.unshift('The netlist of the copy differs from the original’s: something the schematic reads did not come along.');
      }
    }
    if (path.endsWith('.kicad_sch')) {
      status('Reading the schematic…');
      let r = JSON.parse(await backend.call('board_from_schematic', { path, layers: 2 }));
      if (r.erc_errors) {
        // A schematic with electrical rule errors: the board is made only if the person says so.
        $('warn').innerHTML = r.erc.map((w) => `<li>${w}</li>`).join('');
        const go = window.confirm(`The schematic has ${r.erc_errors} electrical rule error(s):\n\n${r.erc.slice(0, 6).join('\n')}\n\nFix them in KiCad first (a pin meant to stay open takes a no-connect flag).\nMake the board all the same?`);
        if (!go) {
          status(`The schematic has <b>${r.erc_errors}</b> electrical rule errors. Fix them in KiCad and open it again.`, true);
          return;
        }
        r = JSON.parse(await backend.call('board_from_schematic', { path, layers: 2, acceptErc: true }));
      }
      path = r.board;
      if (r.made) {
        note = `Board made from the schematic: <b>${r.parts}</b> parts, <b>${r.nets}</b> nets. Next: place.`;
        $('warn').innerHTML = [...r.missing, ...r.unassigned].map((w) => `<li>${w}</li>`).join('');
      }
    }
    $('r_layers').dataset.n = '';
    show(JSON.parse(await backend.call('open_board', { path })));
    if (odd.length) $('warn').innerHTML = odd.map((w) => `<li>${w}</li>`).join('') + $('warn').innerHTML;
    status(took + note);
  } catch (e) {
    status(String(e), true);
  }
}

function select(i) {
  const p = board?.parts[i];
  const many = view.selection.size;
  const picked = [...view.selection].map((k) => board.parts[k]).filter(Boolean);
  $('sel').innerHTML = many > 1
    ? `<span>picked</span><span>${many} parts: ${picked.slice(0, 8).map((q) => q.ref).join(' ')}${many > 8 ? ' …' : ''}</span><span>state</span><span>${picked.filter((q) => q.locked).length} locked</span>`
    : p
      ? [['part', `${p.ref} ${p.value}`], ['footprint', p.footprint], ['at', `${fmt(p.x, 2)}, ${fmt(p.y, 2)} mm, ${fmt(p.rot)}°`], ['sheet', p.sheet || '–'], ['state', p.locked ? 'locked' : 'free']]
          .map(([k, v]) => `<span>${k}</span><span>${v}</span>`)
          .join('')
      : '<span>—</span><span>nothing selected</span>';
  // One button for the whole pick: lock when anything in it is free, otherwise unlock.
  $('lock').textContent = picked.length && picked.every((q) => q.locked) ? 'Unlock' : 'Lock';
  $('lock').disabled = busy || !picked.length;
  flat.setSelection(view.selection);
}

async function edited(i) {
  const p = board.parts[i];
  try {
    await backend.call('edit_part', { index: i, x: p.x, y: p.y, rot: p.rot, locked: p.locked });
    board.dirty = true;
    setBusy(busy);
    select(i);
    status('Edited by hand. <b>Save</b> writes the board file and makes a restore point; moved parts need routing again.');
  } catch (e) {
    status(String(e), true);
  }
}

view.onSelect = select;

// Cmd-F: find a part or a net as one types.
finder = new Finder(view, flat, {
  box: $('find'),
  input: $('find_q'),
  count: $('find_n'),
  board: () => board,
  status,
  flatShown: () => $('panels').style.display === 'grid',
  pick: (i) => view.select(i),
});
window.pcbcraft.finder = finder;

// A net picked by a click on one of its tracks, in either view.
let netPicked = null;
function pickedNet(hit) {
  netPicked = hit;
  if (view.net?.net !== hit?.net) {
    view.net = hit;
    view.glowNet();
  }
  flat.setNet(hit);
  if (hit) status(`Net <b>${board.nets[hit.net] || hit.net}</b> picked. <b>Backspace</b> takes it up; <b>Cmd-R</b> routes what is open again.`);
}
view.onNet = pickedNet;
flat.onNet = pickedNet;

async function ripPicked() {
  if (!netPicked || !board || busy || backend.demo) return;
  try {
    const r = JSON.parse(await backend.call('rip_net', { net: netPicked.net, x: netPicked.x, y: netPicked.y }));
    pickedNet(null);
    show(r, true);
    setBusy(false);
    sound('click');
    status(`<b>${r.ripped.name}</b> taken up: ${r.ripped.tracks} tracks and ${r.ripped.vias} vias. <b>Cmd-R</b> routes what is open again.`);
  } catch (e) {
    status(String(e), true);
  }
}

// A soft tick when a part in hand falls into line with a neighbour.
view.onSnap = () => sound('tick');
flat.onSnap = () => sound('tick');
// The placement panel of the 2D view picks, locks and moves the same parts as the 3D view.
flat.onPick = (i, add) => view.select(i, add);
flat.onLock = (i) => view.onLock(i);
// One part moved on a routed board takes its tracks along; anything else means routing again.
async function moved(list) {
  sound('click');
  const routed = (board.tracks || []).length > 0;
  if (routed && list.length === 1 && $('m_reroute').checked && !backend.demo) {
    const p = board.parts[list[0]];
    status(`Moving <b>${p.ref}</b> and routing its nets again…`);
    try {
      const r = JSON.parse(await backend.call('move_part', { index: list[0], x: p.x, y: p.y, rot: p.rot, params: JSON.stringify(routeParams(+$('o_passes').value)) }));
      show(r, true);
      select(list[0]);
      const m = r.moved;
      status(
        m.open
          ? `<b>${m.ref}</b> moved, ${m.nets} nets routed again in ${fmt(m.seconds, 1)} s, but <b>${m.open}</b> connection(s) did not get through: another place, or the restore point before this one.`
          : `<b>${m.ref}</b> moved and ${m.nets} nets routed again in ${fmt(m.seconds, 1)} s${m.others ? ` (${m.others} of them not its own: ${m.widened ? `everything within ${m.widened} mm made room` : 'their copper lay in the way'})` : ''}. The rest of the board is as it was.`,
        !!m.open,
      );
      if (!m.open) sound('bling');
    } catch (e) {
      // Refused: the part goes back to where it was.
      show(JSON.parse(await backend.call('board_view')), true);
      status(`${String(e)}: it is back where it was.`, true);
    }
    return;
  }
  view.setCopper([], []);
  view.setAirwires([]);
  board.airwires = [];
  flat.setCopper([], []);
  for (const k of list) await edited(k);
}
flat.onMoved = (list) => {
  for (const k of list) {
    const it = view.parts[k];
    if (it) it.group.position.set(it.part.x, 0, it.part.y);
  }
  moved(list);
};
view.onMove = (list) => moved(list);

// The box beside the pointer: the part under it, as the schematic tells it (tip.js).
const tipBox = document.createElement('div');
tipBox.id = 'ptip';
document.body.append(tipBox);
function hoverTip(i, e) {
  const p = i >= 0 ? board?.parts[i] : null;
  const more = [];
  if (p?.locked) more.push('<i>locked</i>');
  if (p?.back) more.push('<i>on the back</i>');
  placeTip(tipBox, p ? partTip({ ref: p.ref, value: p.value, footprint: p.footprint, package: p.package, fields: p.mpn ? [['MPN', p.mpn]] : [], more }) : '', e);
}
view.onHover = hoverTip;
flat.onHover = hoverTip;

async function setLock(indices, locked) {
  for (const k of indices) {
    const p = board?.parts[k];
    if (!p || p.locked === locked) continue;
    // Held by locked copper: stays locked until the copper is freed.
    if (!locked && p.held) continue;
    p.locked = locked;
    await edited(k);
  }
  view.markParts();
  select(view.selected);
  flat.draw();
}

function toggleLock() {
  if (!board || busy || !view.selection.size) return;
  const picked = [...view.selection];
  setLock(picked, !picked.every((k) => board.parts[k].locked));
}

// Double-click: lock or unlock that one part.
view.onLock = (i) => {
  if (!board || busy) return;
  setLock([i], !board.parts[i].locked);
};

$('open').addEventListener('click', async () => {
  if (backend.demo) return openBoard('demo');
  const path = await tauri.dialog.open({ multiple: false, filters: [{ name: 'KiCad board, schematic or project, or an Eagle board', extensions: ['kicad_pcb', 'kicad_sch', 'kicad_pro', 'brd'] }] });
  if (path) openBoard(path);
});
$('kicad').addEventListener('click', () => backend.call('open_in_kicad').catch((e) => status(String(e), true)));
$('place').addEventListener('click', () => ($('p_placer').value === 'gpu' ? gpuPlace() : run('run_place', placeParams(), 'place')));

// ---- Placing on the GPU --------------------------------------------------------------------------
// In an editor's tab or a browser the page drives the GPU itself where it has WebGPU (gplace.js)
// and asks the session for the board's tables, each generation's plan and at the end to take the
// winner; the app drives the GPU natively, whether its view has WebGPU or not, and sends the
// candidates as events. Either way the candidates are drawn over the board while they move.
const gview = $('gview');
let gprob = null;
let gpuShot = '';
function drawGpu(look) {
  if (!gprob || !look) return;
  const dpr = window.devicePixelRatio || 1, r = gview.getBoundingClientRect();
  if (gview.width !== Math.round(r.width * dpr) || gview.height !== Math.round(r.height * dpr)) {
    gview.width = Math.round(r.width * dpr);
    gview.height = Math.round(r.height * dpr);
  }
  const g = gview.getContext('2d');
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  pcbcraftGPlace.draw(g, r.width, r.height, gprob, look);
  if (gpuShot && look.done > 0.5) {
    backend.call('save_png', { path: gpuShot, data: gview.toDataURL('image/png') });
    gpuShot = '';
  }
}
function hideGpu() {
  gview.style.display = 'none';
  gprob = null;
}
const STAGES = { descent: 'smooth placement', anneal: 'annealing', evolve: 'generations', done: 'done' };
function gpuStatus(l) {
  let b = 0;
  for (let q = 1; q < l.c; q++) if (l.score[4 * q + 3] < l.score[4 * b + 3]) b = q;
  status(`GPU · ${STAGES[l.stage] || l.stage} <b>${Math.round(100 * l.done)} %</b> · ${gprob.c} candidates · best wiring <b>${fmt(l.score[4 * b], 0)} mm</b>` + (gprob.notes || []).map((n) => ` · ${n}`).join(''));
}
let gpuWeb = null;
const gpuHere = () => (gpuWeb ??= window.pcbcraftGPlace ? pcbcraftGPlace.available() : Promise.resolve('no gplace.js'));
async function gpuPlace(opts = {}) {
  if (!board || busy) return;
  const p = placeParams();
  // The trials (a charge, parts at any angle) are the app's: its own driver of the GPU runs them.
  const trials = gpuTrials();
  const req = { cands: +$('p_cands').value || 1024, gens: +$('p_gens').value, seed: p.seed, fit: p.fit || !board.edges?.length, corner: p.corner, note: opts.note || '', ...trials };
  // The app drives the GPU itself, whether its view has WebGPU or not: the session's commands
  // the page's own driver asks (gplace_start …) are the editor's and the browser's.
  const app = inApp();
  const why = app ? '' : await gpuHere();
  view.setCopper([], []);
  view.setAirwires([]);
  flat.setCopper([], []);
  runStart = performance.now();
  if (app) {
    // The app: the GPU driven natively, the candidates sent as events ('gplace_start', 'gplace_look').
    setBusy(true);
    status('GPU · starting…');
    try {
      await backend.call('run_gplace', { params: JSON.stringify(req) });
    } catch (e) {
      setBusy(false);
      hideGpu();
      status(String(e), true);
    }
    return;
  }
  if (why) return status(`No GPU here: ${why}`, true);
  setBusy(true);
  status('GPU · preparing…');
  try {
    gprob = JSON.parse(await backend.call('gplace_start', { params: JSON.stringify({ ...req, ...await pcbcraftGPlace.limits() }) }));
    gview.style.display = 'block';
    const res = await pcbcraftGPlace.run(gprob, {
      look: (l) => { drawGpu(l); gpuStatus(l); return true; },
      plan: async (score) => JSON.parse(await backend.call('gplace_plan', { params: JSON.stringify({ score: Array.from(score) }) })),
      stop: () => stopAsked,
    });
    drawGpu(res);
    const np = gprob.np, b = res.best;
    const data = JSON.parse(await backend.call('gplace_apply', {
      params: JSON.stringify({
        pos: Array.from(res.pos.subarray(2 * b * np, 2 * (b + 1) * np)),
        turn: Array.from(res.turn.subarray(b * np, (b + 1) * np)),
        fit: req.fit,
        corner: req.corner,
        note: req.note,
        seconds: (performance.now() - runStart) / 1000,
        run: { placer: 'gpu', cands: gprob.c, gens: gprob.gens, seed: req.seed, gpu_ms: Math.round(res.ms) },
      }),
    }));
    stopAsked = false;
    finished(data);
    if (opts.save) {
      const saved = JSON.parse(await backend.call('save_edits', { note: req.note || `placed on the GPU (${gprob.c} candidates)` }));
      show(saved, true);
    }
  } catch (e) {
    stopAsked = false;
    setBusy(false);
    hideGpu();
    status(`GPU placing failed: ${e.message || e}`, true);
  }
}
let stopAsked = false;
backend.listen('gplace_start', (prob) => {
  gprob = prob;
  gview.style.display = 'block';
});
backend.listen('gplace_look', (l) => {
  if (!gprob) return;
  for (const k of ['pos', 'heat', 'score']) l[k] = Float32Array.from(l[k]);
  l.turn = Uint32Array.from(l.turn);
  drawGpu(l);
  gpuStatus(l);
});
// The app itself (not the page in a browser or in an editor): there the GPU has a driver of its own.
const inApp = () => !!tauri && !backend.demo && !window.__pcbcraftHost;
// The trials of placing on the GPU as the request names them: what the fields say, nothing when empty.
function gpuTrials() {
  const t = {};
  if (!inApp()) return t;
  const charge = $('p_charge').value.trim();
  if (charge) t.charge = charge;
  const num = (id, d) => ($(id).value !== '' && +$(id).value >= 0 ? +$(id).value : d);
  if ($('p_any').checked) t.angle = `${num('p_aturn', 5) || 5},${num('p_around', 1)}`;
  if (num('p_settle', 0) > 0) t.settle = String(num('p_settle', 0));
  return t;
}
function showPlacer() {
  const gpu = $('p_placer').value === 'gpu', app = inApp(), any = $('p_any').checked;
  document.querySelectorAll('.gpuonly, .cpuonly').forEach((e) => {
    const c = e.classList;
    const on = (c.contains('gpuonly') ? gpu : !gpu) && (!c.contains('apponly') || app) && (!c.contains('anyonly') || any);
    e.style.display = on ? '' : 'none';
  });
}
$('p_placer').addEventListener('change', showPlacer);
$('p_any').addEventListener('change', showPlacer);
showPlacer();
// Route: what is open, keeping the rest; everything, when the board has no tracks yet.
function routeSmart() {
  if (!board || busy) return;
  const rest = (board.tracks || []).length > 0;
  run('run_route', { ...routeParams(rest ? +$('o_passes').value : 0), rest }, 'route');
}
$('route').addEventListener('click', routeSmart);
$('route_anew').addEventListener('click', () => run('run_route', routeParams(0), 'route'));
$('optimize').addEventListener('click', () => {
  const p = routeParams(+$('o_passes').value);
  run(board.can_optimize || board.can_tighten ? 'run_optimize' : 'run_route', p, 'route');
});
$('stop').addEventListener('click', () => {
  stopAsked = true;
  backend.call('stop_run');
});
$('lock').addEventListener('click', toggleLock);
// Every part at once: all locked, all free, or the chips locked and the small parts free.
async function lockWhere(want) {
  if (!board || busy) return;
  const parts = board.parts.map((p, k) => [p, k]);
  for (const locked of [true, false]) await setLock(parts.filter(([p, k]) => want(p, k) === locked).map(([, k]) => k), locked);
  const n = board.parts.filter((p) => p.locked).length;
  status(`<b>${n}</b> of ${board.parts.length} parts locked. Save keeps it in the file.`);
}
$('lock_all').addEventListener('click', () => lockWhere(() => true));
$('unlock_all').addEventListener('click', () => lockWhere(() => false));
$('lock_chips').addEventListener('click', () => lockWhere((p) => (p.pads?.length ?? 0) > 4));
// For trying things out: back to the beginning, or the project gone.
$('start_over').addEventListener('click', async () => {
  if (!board || busy) return;
  if (!window.confirm('Start over: the board, project and rules go back to how they were when the project was taken in, and the restore points are cleared from the list.\n\nWhat is not saved is lost. The git history keeps every point.')) return;
  try {
    show(JSON.parse(await backend.call('start_over')), true);
    status('Started over: the board as it was taken in, no restore points.');
  } catch (e) {
    status(String(e), true);
  }
});
// For a project that is looked at and reviewed: this branch as the remote has it, the restore
// points made here gone. What goes is told first and asked once; the history is kept in a bundle.
$('reset').addEventListener('click', async () => {
  if (!board || busy) return;
  try {
    status('Asking the remote…');
    const plan = JSON.parse(await backend.call('reset_plan'));
    const goes = plan.points + plan.commits + plan.changed;
    if (!goes && !plan.behind) {
      status(`Nothing to reset: ${plan.branch} is as ${plan.upstream} has it.`);
      return;
    }
    if (!window.confirm(`Reset ${plan.line}.\n\nThe board becomes what the remote has. Other branches stay. The history as it is now is kept in a bundle in the project's git folder, from where something can be taken back.`)) {
      status('Reset left undone.');
      return;
    }
    show(JSON.parse(await backend.call('reset_project')), true);
    status(`Reset: ${plan.line}.`);
  } catch (e) {
    status(String(e), true);
  }
});
$('remove_project').addEventListener('click', async () => {
  if (!board || busy) return;
  const name = board.project || 'this project';
  if (!window.confirm(`Remove ${name}?\n\nThe whole project folder goes to the waste basket, with its history and branches. It can be taken back from there.`)) return;
  try {
    const to = await backend.call('remove_project');
    board = null;
    showProjects();
    status(`${name} removed: it is in the waste basket (${to}).`);
  } catch (e) {
    status(String(e), true);
  }
});
$('save').addEventListener('click', async () => {
  try {
    show(JSON.parse(await backend.call('save_edits', { note: 'saved from the app' })), true);
    status('Saved to the board file. What the file held before is kept as a restore point.');
  } catch (e) {
    status(String(e), true);
  }
});
// What the board says about itself, and what it is called.
let logoFile = '';
function marksInfo(data) {
  const marks = data.marks || [];
  const of = (kind) => marks.find((m) => m.kind === kind);
  const st = data.standing || {};
  const said = of('name')?.text;
  const code = of('code');
  const rows = [['Says', said ? `<b>${esc(said)}</b>` : 'nothing yet']];
  if (code) rows.push(['Code', `${code.spec[0] === 'dm' ? 'Data Matrix' : 'QR code'} ${esc(code.spec[2] || '')}`]);
  if (of('label')) rows.push(['Sticker', `room for ${of('label').spec[0]} mm, on the ${of('label').back ? 'back' : 'front'}`]);
  if (of('logo')) rows.push(['Logo', `${of('logo').spec[0]} mm wide`]);
  $('k_info').innerHTML = rows.map(([k, v]) => `<span>${k}</span><span>${v}</span>`).join('');
  $('k_name').value = data.name || data.project || '';
  if (code) {
    $('k_code').value = code.spec[0] === 'dm' ? 'dm' : 'qr';
    if (+code.spec[1]) $('k_module').value = +code.spec[1];
  }
  $('k_label').value = of('label')?.spec[0] || st.label || '';
  const state = st.released ? `<b>${st.rev}</b>, released` : `<b>${st.rev || '–'}</b>, a trial${st.last ? ` (the last release is ${st.last})` : ' (nothing released yet)'}`;
  $('rev_info').innerHTML = `<span>Revision</span><span>${state}</span>`;
  $('release').textContent = st.next && !st.released ? `Release ${st.next}…` : 'Release…';
}
$('k_logo').addEventListener('click', async () => {
  const path = await tauri.dialog.open({ multiple: false, filters: [{ name: 'Drawing', extensions: ['svg'] }] });
  if (!path) return;
  logoFile = path;
  $('k_logo').textContent = path.split(/[\\/]/).pop();
});
async function markBoard() {
  if (!board || busy) return;
  try {
    const data = JSON.parse(
      await backend.call('mark_board', {
        name: $('k_name').value,
        code: $('k_code').value,
        module: +$('k_module').value || 0.5,
        label: $('k_label').value,
        side: $('k_side').value,
        again: $('k_again').checked,
        logo: logoFile,
        logoWidth: +$('k_logo_w').value || 10,
      }),
    );
    show(data, true);
    $('k_again').checked = false;
    const m = data.marked;
    const none = m.no_room.length ? ` <b>No room</b> for ${m.no_room.join(', ')}: try the other side, a smaller square, a Data Matrix, or move parts.` : '';
    const names = m.names ? ' The parts’ names stood in the way and were placed again around the marks.' : '';
    status(`The board says <b>${esc(m.text)}</b>${m.drawn.some((d) => d.kind === 'code') ? `, and <b>${esc(m.code_text)}</b> as a code` : ''}.${names}${none}`, m.no_room.length > 0);
  } catch (e) {
    status(String(e), true);
  }
}
$('mark').addEventListener('click', markBoard);
$('release').addEventListener('click', async () => {
  if (!board || busy) return;
  const st = board.standing || {};
  const name = esc(board.name || board.project);
  const sure = await ask(
    `Release <b>${name} ${st.next}</b>?<br><br>The revision is printed on the board, the manufacturing files are made from exactly that, and both are kept in the project under the tag <b>${st.next}</b>. From then on a board that says ${st.next} is this one. It cannot be taken back; the next change makes the board a trial of the revision after it.`,
    `Release ${st.next}`,
  );
  if (!sure) return;
  const go = async (accept) => JSON.parse(await backend.call('release_board', { note: '', accept }));
  status(`Releasing ${st.next}…`);
  try {
    let data;
    try {
      data = await go(false);
    } catch (e) {
      // Faults the check found: the person may know them to be as they should.
      if (!String(e).includes('not released:') || !String(e).includes('missing links')) throw e;
      if (!(await ask(`${String(e).replace(/^.*not released: /, '').replace(/\. Put them right.*$/, '')}.<br><br>Release it as it is?`, 'Release anyway'))) return status('Not released.');
      data = await go(true);
    }
    show(data, true);
    const r = data.released;
    $('warn').innerHTML = r.warnings.map((w) => `<li>${w}</li>`).join('');
    status(`Released <b>${r.name} ${r.rev}</b>. Its manufacturing files are in <b>${r.dir}</b>, kept in the project under the tag ${r.rev}.`);
  } catch (e) {
    status(String(e), true);
  }
});
$('proof').addEventListener('click', async () => {
  if (!board || busy) return;
  try {
    const r = JSON.parse(await backend.call('make_proof', { paper: $('proof_paper').value }));
    status(`The board at its true size: ${r.panels} panels on ${r.pages} page${r.pages > 1 ? 's' : ''} of ${r.paper}, opened to be printed. Print at <b>100 %</b>, not fitted to the page, and measure the ruler at the top. The file is <b>${r.file}</b>.`);
  } catch (e) {
    status(String(e), true);
  }
});
$('fab').addEventListener('click', async () => {
  status('Plotting the manufacturing files…');
  try {
    const r = JSON.parse(await backend.call('make_fab'));
    $('warn').innerHTML = [...r.warnings, ...(r.no_part_number.length ? [`${r.no_part_number.length} parts have no LCSC part number: ${r.no_part_number.slice(0, 20).join(' ')}${r.no_part_number.length > 20 ? ' …' : ''}`] : [])]
      .map((w) => `<li>${w}</li>`)
      .join('');
    const what = r.rev ? (r.released ? ` of <b>${r.rev}</b> as released` : ` for a trial run: the boards say <b>${r.rev}</b>`) : '';
    status(`Manufacturing files${what} written to <b>${r.dir}</b>: ${r.bom_lines} lines in the bill of materials, ${r.placed} parts in the placement list.`);
  } catch (e) {
    status(String(e), true);
  }
});
$('b_like').addEventListener('click', async () => {
  if (!board || busy) return;
  const path = await tauri.dialog.open({ multiple: false, filters: [{ name: 'KiCad board', extensions: ['kicad_pcb'] }] });
  if (!path) return;
  try {
    const data = JSON.parse(await backend.call('take_after', { path }));
    $('r_layers').dataset.n = '';
    show(data);
    status(`Taken ${data.note}. Place and route again.`);
  } catch (e) {
    status(String(e), true);
  }
});
$('b_layers').addEventListener('change', stackupChoices);
$('b_layers_set').addEventListener('click', async () => {
  const n = +$('b_layers').value;
  if (!board || busy) return;
  const pick = (board.fab_stackups || []).filter((s) => s.layers === n)[+$('b_stackup').value];
  try {
    show(JSON.parse(await backend.call('set_layers', { layers: n, stackup: pick?.name ?? null, thickness: pick?.thickness ?? null })), true);
    status(`The board now has <b>${n}</b> copper layers. Tracks that are not locked were removed: route again.`);
  } catch (e) {
    status(String(e), true);
  }
});
// Names on the silkscreen. Quick enough to run without the progress of a stage.
async function placeNames() {
  if (!board || busy) return;
  try {
    const r = JSON.parse(
      await backend.call('place_silk', {
        height: +$('s_height').value,
        minHeight: +$('s_min').value,
        overVias: $('s_vias').checked,
        padGap: +$('s_gap').value,
        leader: +$('s_leader').value,
        matrix: $('s_matrix').checked,
      }),
    );
    show(r, true);
    const p = r.silk_placed;
    const left = p.omitted.length ? ` No room for <b>${p.omitted.length}</b>: ${p.omitted.slice(0, 10).join(' ')}${p.omitted.length > 10 ? ' …' : ''}.` : '';
    const open = p.vias_open ? ' The vias are open in the mask on this board: ink was kept off them.' : '';
    const rule = p.project_min > +$('s_min').value ? ` The project’s own rules ask for texts of ${p.project_min} mm or more: KiCad’s check will remark on the smaller ones.` : '';
    status(`Names: <b>${p.beside}</b> beside their part, <b>${p.led}</b> with a line, <b>${p.tabled}</b> in ${p.tables} table${p.tables === 1 ? '' : 's'}.${left}${open}${rule}`);
    sound('bling');
  } catch (e) {
    status(String(e), true);
  }
}
$('silk').addEventListener('click', placeNames);
$('silk_off').addEventListener('click', async () => {
  if (!board || busy) return;
  try {
    const r = JSON.parse(await backend.call('strip_silk'));
    show(r, true);
    status(`Silkscreen off: <b>${r.silk_stripped}</b> lines, shapes and texts taken off or hidden. <b>Undo</b> brings them back.`);
  } catch (e) {
    status(String(e), true);
  }
});

// Lengths that a net class asks to agree.
async function matchLengths() {
  if (!board || busy) return;
  try {
    const r = JSON.parse(await backend.call('match_lengths', { amplitude: +$('t_amp').value }));
    show(r, true);
    const line = (t) => (t.missing.length ? `${t.missing.join(', ')}: no track` : `${t.nets.join(' / ')}: ${t.ok ? 'agree' : `<b>${t.spread.toFixed(2)} mm apart</b>, no room for more`}`);
    const short = r.tuned.filter((t) => !t.ok);
    const bumps = r.tuned.reduce((n, t) => n + t.bumps, 0);
    status(`Lengths: <b>${r.tuned.length - short.length}</b> of ${r.tuned.length} matches agree, ${bumps} bump${bumps === 1 ? '' : 's'} laid.${short.length ? ' ' + short.map(line).join('; ') + '.' : ''}`, short.length > 0);
    if (!short.length) sound('bling');
  } catch (e) {
    status(String(e), true);
  }
}
$('tune').addEventListener('click', matchLengths);

$('b_planes_set').addEventListener('click', async () => {
  if (!board || busy) return;
  try {
    const r = JSON.parse(await backend.call('set_planes', { count: +$('b_planes').value }));
    show(r, true);
    const kept = r.planes_kept.length ? ` Left as they were (zones there already): ${r.planes_kept.join(', ')}.` : '';
    status(r.planes_made.length ? `Planes: <b>${r.planes_made.join('</b>, <b>')}</b>. Tracks were removed: route again.${kept}` : `No plane made.${kept}`);
  } catch (e) {
    status(String(e), true);
  }
});
$('p_propose').addEventListener('click', propose);
$('p_style').addEventListener('change', () => {
  const s = STYLES[$('p_style').value];
  $('p_util').value = s.util;
  $('p_spacing').value = s.spacing;
  $('p_group').value = s.group;
  propose();
});
for (const id of ['p_util', 'p_spacing', 'r_dir']) $(id).addEventListener('input', propose);

document.querySelectorAll('[data-mode]').forEach((b) =>
  b.addEventListener('click', () => {
    document.querySelectorAll('[data-mode]').forEach((x) => x.classList.toggle('on', x === b));
    const is2d = b.dataset.mode === 'flat';
    $('panels').style.display = is2d ? 'grid' : 'none';
    $('view').style.visibility = is2d ? 'hidden' : 'visible';
    if (is2d) flat.layout();
    else {
      view.set('mode', b.dataset.mode);
      hidden = view.showParts ? 0 : 1;
    }
  }),
);
$('t_parts').addEventListener('click', (e) => {
  view.set('showParts', e.target.classList.toggle('on'));
  hidden = view.showParts ? 0 : 1;
});
$('t_labels').addEventListener('click', (e) => {
  const on = e.target.classList.toggle('on');
  view.set('showLabels', on);
  flat.labels = on;
  flat.draw();
});
$('t_air').addEventListener('click', (e) => view.set('showAir', e.target.classList.toggle('on')));
$('t_nets').addEventListener('click', (e) => view.set('showNets', e.target.classList.toggle('on')));
$('t_pours').addEventListener('click', (e) => {
  flat.showPours = e.target.classList.toggle('on');
  view.set('showPours', flat.showPours);
  flat.draw();
});

// The classes of the board as a row of chips in their colours. Pointing at one shows that class
// alone, in 3D and in the panels.
function classesOnly(name) {
  view.set('classOnly', name);
  flat.classOnly = name;
  flat.draw();
  for (const c of $('legend').children) c.classList.toggle('on', !!name && c.dataset.name === name);
}
function legend(data) {
  const cls = classColours(data);
  const rows = new Map();
  for (const r of cls.nets.filter((r) => r.count)) rows.set(r.name.toLowerCase(), { ...r, nets: r.count, parts: 0 });
  for (const r of cls.parts) {
    const row = rows.get(r.name.toLowerCase()) || { ...r, nets: 0, parts: 0 };
    row.parts = r.count;
    rows.set(r.name.toLowerCase(), row);
  }
  const apart = (list, what) => (r) =>
    (list || [])
      .filter(([a, b]) => [a, b].some((x) => x.toLowerCase() === r.name.toLowerCase()))
      .map(([a, b, by]) => `${what} keep ${by} mm from ${a.toLowerCase() === r.name.toLowerCase() ? b : a} where there is room`);
  const tip = (r) => {
    const c = data.classes.find((c) => c.name === r.name);
    return [c && r.nets ? `track ${c.track_width} mm, clearance ${c.clearance} mm` : '', ...apart(data.apart, 'its tracks')(r), ...apart(data.part_apart, 'its parts')(r), 'Point here to see this class alone.'].filter(Boolean).join('\n');
  };
  const count = (r) => [r.nets ? `${r.nets} net${r.nets === 1 ? '' : 's'}` : '', r.parts ? `${r.parts} part${r.parts === 1 ? '' : 's'}` : ''].filter(Boolean).join(', ');
  const el = $('legend');
  // The placement groups the schematic asks for (PCBCraft Group), in their colours; pointing at
  // one lights its parts on the board.
  const groups = [...groupsOf(data.parts || [])];
  const groupRow = ([name, members]) =>
    `<span data-group="${esc(name)}" title="${esc(`placement group: ${members.map((i) => data.parts[i].ref).join(' ')}\nset in the schematic (PCBCraft Group); point here to see its parts`)}"><i style="background:${groupCss(name, false, 0.25)};outline:1.5px dashed ${groupCss(name)};outline-offset:-1px"></i>${esc(name)} <small>${members.length}</small></span>`;
  el.innerHTML = [...rows.values()].map((r) => `<span data-name="${esc(r.name)}" title="${esc(tip(r))}"><i style="background:${cssOf(r.colour)}"></i>${esc(r.name)} <small>${count(r)}</small></span>`).join('') + groups.map(groupRow).join('');
  el.style.display = (rows.size || groups.length) && view.showClasses ? 'flex' : 'none';
  for (const c of el.children) {
    if (c.dataset.group !== undefined) {
      const members = groups.find(([n]) => n === c.dataset.group)[1];
      // What a search had found comes back when the pointer leaves.
      let before = null;
      c.addEventListener('pointerenter', () => {
        before = [[...(view.found || [])], [...(view.foundNets || [])]];
        view.setFound(members, []);
        flat.setFound(members, []);
      });
      c.addEventListener('pointerleave', () => {
        if (!before) return;
        view.setFound(...before);
        flat.setFound(...before);
        before = null;
      });
      continue;
    }
    c.addEventListener('pointerenter', () => classesOnly(c.dataset.name));
    c.addEventListener('pointerleave', () => classesOnly(null));
  }
  if (view.classOnly) classesOnly(null);
}
$('t_classes').addEventListener('click', (e) => {
  const on = e.target.classList.toggle('on');
  view.set('showClasses', on);
  flat.showClasses = on;
  flat.draw();
  $('legend').style.display = on && $('legend').children.length ? 'flex' : 'none';
});
// The panels begin below the bar, however many rows its buttons and legend take.
{
  const bar = document.querySelector('main .bar');
  const fit = () => {
    document.documentElement.style.setProperty('--bar-h', `${bar.offsetTop + bar.offsetHeight}px`);
    flat.draw();
  };
  new ResizeObserver(fit).observe(bar);
}
$('t_flip').addEventListener('click', () => view.flip());
// The whole board again, in whichever view is shown.
function fitAll() {
  if ($('panels').style.display === 'grid') flat.fit();
  else if (view.data) view.frameBox(view.data.bbox);
}
$('t_fit').addEventListener('click', fitAll);
$('t_mask').addEventListener('change', (e) => view.set('maskName', e.target.value));

// One change back, or forth again. Only the board on the screen changes.
async function stepBack(back) {
  if (!board || busy || backend.demo) return;
  try {
    const r = JSON.parse(await backend.call(back ? 'undo' : 'redo'));
    show(r, true);
    setBusy(false);
    sound('click');
    status(`${back ? 'Undone' : 'Done again'}: <b>${r.stepped}</b>. ${r.undo} step(s) back and ${r.redo} forward from here.`);
  } catch (e) {
    $('status').innerHTML = String(e);
  }
}
$('undo').addEventListener('click', () => stepBack(true));
$('redo').addEventListener('click', () => stepBack(false));

// H: all of it, then the bare board, then the copper alone, and round again.
let hidden = 0;
let modeBefore = 'real';
function hideCycle() {
  if ($('panels').style.display === 'grid') return;
  hidden = (hidden + 1) % 3;
  if (hidden === 1) {
    view.set('showParts', false);
    status('Parts hidden: the bare board. <b>H</b> again for the copper alone.');
  } else if (hidden === 2) {
    modeBefore = view.mode;
    view.set('mode', 'copper');
    status('The copper alone, layer above layer. <b>H</b> again brings everything back.');
  } else {
    view.set('mode', modeBefore);
    view.set('showParts', true);
    status('Everything back.');
  }
  $('t_parts').classList.toggle('on', hidden === 0);
}

window.addEventListener('keydown', (e) => {
  // A question on the page takes the keys until it is answered.
  if (answer) {
    if (e.key === 'Enter' || e.key === 'Escape') {
      e.preventDefault();
      answer(e.key === 'Enter');
    }
    return;
  }
  if (e.key === 'Escape' && $('drop').classList.contains('over')) {
    hideProjects();
    return;
  }
  // Keys belong to a field only while something is typed there: a tick box that was clicked
  // last does not take the R away.
  const typing = e.target.matches?.('input:not([type=checkbox]):not([type=range]), select, textarea');
  if (!typing && (e.metaKey || e.ctrlKey) && (e.key === 'z' || e.key === 'Z' || e.key === 'y')) {
    e.preventDefault();
    stepBack(!(e.shiftKey || e.key === 'y'));
    return;
  }
  // Cmd-F finds a part or a net on the board.
  if ((e.metaKey || e.ctrlKey) && (e.key === 'f' || e.key === 'F') && board) {
    e.preventDefault();
    finder.open();
    return;
  }
  // Cmd-S is the Save button.
  if ((e.metaKey || e.ctrlKey) && (e.key === 's' || e.key === 'S')) {
    e.preventDefault();
    if (!$('save').disabled) $('save').click();
    return;
  }
  // Cmd-R is the Route button (and never a reload of the page).
  if ((e.metaKey || e.ctrlKey) && (e.key === 'r' || e.key === 'R')) {
    e.preventDefault();
    routeSmart();
    return;
  }
  if (!typing && !e.metaKey && !e.ctrlKey && tracer.key(e)) {
    e.preventDefault();
    if (!tracer.active) $('t_track').classList.remove('on');
    return;
  }
  if (!typing && (e.key === 'Backspace' || e.key === 'Delete') && netPicked) {
    e.preventDefault();
    ripPicked();
    return;
  }
  if (typing || busy || !board || e.metaKey || e.ctrlKey) return;
  if (e.key === 'h' || e.key === 'H') hideCycle();
  // F (or Home) shows the whole board; the 2D panels take the key themselves.
  if ((e.key === 'f' || e.key === 'F' || e.key === 'Home') && $('panels').style.display !== 'grid') fitAll();
  if (e.key === 'r' || e.key === 'R') {
    // R turns a quarter, Shift-R an eighth: a part can stand at 45 degrees. In the placement
    // panel a part in hand turns there; otherwise what is picked turns.
    const step = e.key === 'R' ? 45 : 90;
    if (!flat.turnDragged(step)) view.rotateSelected(step);
  }
  // M takes what is picked in hand: it follows the pointer, a click puts it down, Escape back.
  if (e.key === 'm' || e.key === 'M') {
    const started = $('panels').style.display === 'grid' ? flat.startMove() : view.startMove();
    if (started) status('Moving: a click puts it down, <b>R</b> turns it, <b>Escape</b> puts it back.');
    else if (view.selected < 0) status('Pick a part first, then <b>M</b> moves it.');
    else if (view.editable) status('Locked: <b>L</b> unlocks it before it moves.');
  }
  if (e.key === 'l' || e.key === 'L') toggleLock();
  if (e.key === 'x' || e.key === 'X') trackTool(!tracer.active);
  if (e.key === 'Escape') {
    if (flat.cancelMove() || view.cancelMove()) status('Back where it was.');
    else view.select(-1);
  }
});

if (tauri) {
  tauri.event.listen('tauri://drag-drop', (e) => {
    const path = (e.payload.paths || []).find((p) => p.endsWith('.kicad_pcb') || p.endsWith('.kicad_sch') || p.endsWith('.kicad_pro') || p.endsWith('.brd'));
    if (path && !busy) openBoard(path);
  });
}

// Unattended run: stages one after the other, a picture after each, then close.
async function script(s) {
  const done = () => new Promise((resolve) => (onDone = resolve));
  const shot = async (tag) => {
    if (!s.snapshot) return;
    await sleep(600);
    const path = tag ? s.snapshot.replace(/\.png$/, `-${tag}.png`) : s.snapshot;
    const is2d = $('panels').style.display === 'grid';
    await backend.call('save_png', { path, data: is2d ? flat.snapshot() : view.snapshot() });
  };
  if (s.branch) {
    // --branch NAME: that branch of the project, started here when there is none of that name.
    if ((board.branches || []).some((b) => b.name === s.branch)) await goBranch(s.branch);
    else {
      $('br_name').value = s.branch;
      await newBranch();
    }
  }
  if (s.outside) {
    // --outside take|back|later|habit:NAME:SCOPE:WHAT WAS MEANT: a board changed outside
    // before it was opened, answered without a hand.
    await checkOutside();
    if (outside) {
      const [what, name, scope, said] = s.outside.split(':');
      $('out_name').value = name || '';
      $('out_scope').value = scope || 'board';
      $('out_said').value = said || '';
      await answerOutside(what);
    }
  }
  if (s.view) document.querySelector(`[data-mode="${s.view}"]`)?.click();
  // --set "p_charge=3,1,30;p_any=1": fields of the panel given their values before the stages run.
  for (const kv of (s.set || '').split(';')) {
    const at = kv.indexOf('='), e = at > 0 ? $(kv.slice(0, at).trim()) : null;
    if (!e) continue;
    const v = kv.slice(at + 1).trim();
    if (e.type === 'checkbox') e.checked = v === '1' || v === 'true';
    else e.value = v;
    e.dispatchEvent(new Event('change'));
  }
  await shot(s.auto.length ? 'start' : '');
  for (const stage of s.auto) {
    const wait = done();
    if (stage === 'silk') {
      await placeNames();
      await shot('silk');
      continue;
    }
    if (stage === 'tune') {
      await matchLengths();
      await shot('tune');
      continue;
    }
    if (stage === 'mark') {
      await markBoard();
      await shot('mark');
      continue;
    }
    if (stage === 'gplace') {
      // Placing on the GPU; with --snapshot also a picture of the candidates half way.
      $('p_placer').value = 'gpu';
      showPlacer();
      if (s.snapshot) gpuShot = s.snapshot.replace(/\.png$/, '-gplace-run.png');
      gpuPlace();
    } else if (stage === 'place') await run('run_place', placeParams(), 'place');
    else if (stage === 'route') await run('run_route', routeParams(0), 'route');
    else if (stage === 'optimize') await run(board.can_optimize || board.can_tighten ? 'run_optimize' : 'run_route', routeParams(+$('o_passes').value), 'route');
    else continue;
    await wait;
    await shot(stage);
    view.set('showParts', false);
    await shot(`${stage}-copper`);
    view.set('showParts', true);
  }
  if (s.drag) {
    // --drag REF: the picture of a part in hand (the lines to its nets and the map of where its
    // wiring would be shorter or longer), in whichever view is showing.
    const k = board.parts.findIndex((p) => p.ref === s.drag);
    if (k >= 0) {
      view.select(k, false);
      const p = board.parts[k];
      const is2d = $('panels').style.display === 'grid';
      if (is2d) {
        flat.drag = { at: [p.x, p.y], moving: [{ k, x: p.x, y: p.y }], moved: false };
        flat.startPull();
        flat.draw(0);
      } else {
        view.drag = { moving: [{ k, x: p.x, z: p.y }], moved: false };
        view.startPull();
      }
      await shot('drag');
      flat.drag = null;
      view.drag = null;
      view.endPull();
      flat.draw(0);
    }
  }
  if (s.pick) {
    // --pick NET: a click on a track of that net; --rip: Backspace; --rest: Cmd-R.
    const net = board.nets.indexOf(s.pick);
    const t = (board.tracks || []).find((q) => q[6] === net);
    if (t) {
      pickedNet({ net, x: t[0], y: t[1] });
      await shot('pick');
      if (s.rip) {
        await ripPicked();
        await sleep(300);
        await shot('rip');
      }
      if (s.rest) {
        const wait = done();
        routeSmart();
        await wait;
        await shot('rest');
      }
    }
  }
  if (s.hide) {
    // --hide N: the H key pressed N times.
    for (let i = 0; i < +s.hide; i++) hideCycle();
    await shot('hide');
  }
  if (s.move) {
    // --move REF:DX,DY: a part moved by hand, for trying the move without a hand.
    const [ref, by] = s.move.split(':');
    const [dx, dy] = (by || '0,0').split(',').map(Number);
    const k = board.parts.findIndex((p) => p.ref === ref);
    if (k >= 0) {
      board.parts[k].x += dx;
      board.parts[k].y += dy;
      await moved([k]);
      await sleep(400);
      await shot('move');
    }
  }
  if (s.undo) {
    // --undo N: Ctrl-Z pressed N times.
    for (let i = 0; i < +s.undo; i++) await stepBack(true);
    await sleep(300);
    await shot('undo');
  }
  if (s.quit) backend.call('quit');
}

setBusy(false);
propose();
backend.call('startup_path').then(async (p) => {
  // A run without a person at the screen has nobody to answer questions.
  const s = backend.demo ? null : JSON.parse(await backend.call('startup_script'));
  if (s?.build) $('build').textContent = s.build;
  if (!p) return listProjects();
  await openBoard(p, !!s && (s.auto.length > 0 || !!s.snapshot || s.quit));
  if (s) script(s);
});
