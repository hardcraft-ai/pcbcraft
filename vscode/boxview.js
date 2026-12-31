// SPDX-License-Identifier: Apache-2.0
// The box tab's page: the tray and the lid round the board in 3D, the box's numbers and openings
// beside, and its check. Every change made here goes to the .pc_box file as an edit; the tab draws
// what the file says, whoever wrote it.

import * as THREE from 'three';
import { OrbitControls } from 'three/orbit';

// Acquired by the page's first script, which also sends its errors to the extension's log.
const host = window.host;
const $ = (s) => document.querySelector(s);
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
const f1 = (v) => (v == null ? '' : Number(v).toFixed(1));
// A setting as it is: 0.25 stays 0.25.
const f2 = (v) => (v == null ? '' : String(Math.round(Number(v) * 100) / 100));

const kept = host.getState() || {};
let model = null;
let check = null;
let sliced = null; // the slicer's answer for the tray and the lid
let picked = null; // a part's reference
let view = kept.view || 'open';
let editing = null;

// ---------------------------------------------------------------- the scene

const canvas = $('#view');
const renderer = new THREE.WebGLRenderer({ canvas, antialias: true, preserveDrawingBuffer: true });
renderer.setPixelRatio(window.devicePixelRatio);
renderer.localClippingEnabled = true;
const scene = new THREE.Scene();
const camera = new THREE.PerspectiveCamera(35, 1, 0.5, 5000);
camera.up.set(0, 0, 1);
const controls = new OrbitControls(camera, canvas);
controls.enableDamping = true;
scene.add(new THREE.HemisphereLight(0xffffff, 0x404858, 1.6));
const sun = new THREE.DirectionalLight(0xffffff, 1.6);
sun.position.set(-1, -2, 3);
scene.add(sun);
const sun2 = new THREE.DirectionalLight(0xffffff, 0.5);
sun2.position.set(2, 1.5, -1);
scene.add(sun2);

const groups = { board: new THREE.Group(), parts: new THREE.Group(), base: new THREE.Group(), lid: new THREE.Group() };
Object.values(groups).forEach((g) => scene.add(g));
const section = new THREE.Plane(new THREE.Vector3(0, 1, 0), 0);
const KIND = { connector: 0xd9b45a, switch: 0x35d6ee, led: 0xff6b6b, display: 0x7c9cff, antenna: 0xb388ff, battery: 0x9aa0a6, sound: 0x9aa0a6 };

function clear(g) {
  for (const c of [...g.children]) {
    g.remove(c);
    c.traverse((o) => {
      o.geometry?.dispose();
      if (o.material) [].concat(o.material).forEach((m) => m.dispose());
    });
  }
}

function solid({ pos, tri }, colour) {
  let geo = new THREE.BufferGeometry();
  geo.setAttribute('position', new THREE.BufferAttribute(new Float32Array(pos), 3));
  geo.setIndex(new THREE.BufferAttribute(new Uint32Array(tri), 1));
  // Flat faces: the solid's corners are shared between faces at sharp edges.
  geo = geo.toNonIndexed();
  geo.computeVertexNormals();
  const mat = new THREE.MeshStandardMaterial({ color: colour, roughness: 0.75, metalness: 0.0, side: THREE.DoubleSide });
  const mesh = new THREE.Mesh(geo, mat);
  const lines = new THREE.LineSegments(new THREE.EdgesGeometry(geo, 25), new THREE.LineBasicMaterial({ color: 0x5b6270, transparent: true, opacity: 0.55 }));
  const g = new THREE.Group();
  g.add(mesh, lines);
  return g;
}

function prism(points, z0, z1, colour, opacity = 1) {
  const shape = new THREE.Shape(points.map(([x, y]) => new THREE.Vector2(x, y)));
  const geo = new THREE.ExtrudeGeometry(shape, { depth: Math.max(z1 - z0, 0.05), bevelEnabled: false });
  geo.translate(0, 0, z0);
  const mat = new THREE.MeshStandardMaterial({ color: colour, roughness: 0.6, transparent: opacity < 1, opacity });
  return new THREE.Mesh(geo, mat);
}

function build() {
  const { facts, base, lid, measures: m } = model;
  for (const g of Object.values(groups)) clear(g);
  const t = facts.board.thickness;
  groups.board.add(prism(facts.board.outline, 0, t, 0x1f6f43));
  for (const p of facts.parts) {
    const colour = p.notable ? KIND[p.kind] ?? 0x8a93a3 : 0x59606c;
    const mesh = prism(p.corners, p.z[0], p.z[1], colour, p.height_from === 'guess' ? 0.6 : 1);
    mesh.userData.ref = p.ref;
    if (p.ref === picked) mesh.material.emissive = new THREE.Color(0x0b5f6b);
    groups.parts.add(mesh);
  }
  // The spool's colour when the file says one, else two light greys that tell the parts apart.
  const colour = /^#[0-9a-f]{6}$/i.test(model.box.color || '') ? model.box.color : null;
  groups.base.add(solid(base, colour || 0xd8d2c4));
  groups.lid.add(solid(lid, colour || 0xc9d3dc));
  groups.lid.userData.lift = m.size[2] * 1.4;
  if (!kept.camera) fit();
  place();
}

function place() {
  const lift = view === 'open' ? groups.lid.userData.lift || 0 : 0;
  groups.lid.position.z = lift;
  groups.lid.visible = view !== 'tray';
  const clip = view === 'section' ? [section] : [];
  if (model) section.constant = model.facts.parts.find((p) => p.ref === picked) ? -centre(model.facts.parts.find((p) => p.ref === picked))[1] : -model.facts.board.size[1] / 2;
  for (const g of [groups.base, groups.lid])
    g.traverse((o) => {
      if (!o.material) return;
      o.material.clippingPlanes = clip;
      const xray = view === 'xray' && o.isMesh;
      o.material.transparent = xray || o.isLineSegments;
      o.material.opacity = xray ? 0.25 : o.isLineSegments ? 0.55 : 1;
      o.material.depthWrite = !xray;
    });
  document.querySelectorAll('#views button').forEach((b) => b.classList.toggle('on', b.dataset.view === view));
}

function centre(p) {
  return [(p.x[0] + p.x[1]) / 2, (p.y[0] + p.y[1]) / 2, (p.z[0] + p.z[1]) / 2];
}

/// The whole box in view, the lid lifted as it is shown, from the near left and above.
function fit() {
  resize();
  const s = model.measures.size;
  const lift = view === 'open' ? groups.lid.userData.lift || 0 : 0;
  const c = new THREE.Vector3(model.facts.board.size[0] / 2, model.facts.board.size[1] / 2, (model.measures.zBottom + model.measures.zTop + lift) / 2);
  const r = Math.hypot(s[0], s[1], s[2] + lift) / 2;
  const v = THREE.MathUtils.degToRad(camera.fov) / 2;
  const h = Math.atan(Math.tan(v) * camera.aspect);
  const d = (r / Math.sin(Math.min(v, h))) * 1.05;
  controls.target.copy(c);
  camera.position.copy(c).add(new THREE.Vector3(-0.35, -0.75, 0.56).normalize().multiplyScalar(d));
  controls.update();
}

function resize() {
  const w = canvas.clientWidth;
  const h = canvas.clientHeight;
  if (canvas.width !== Math.floor(w * devicePixelRatio) || canvas.height !== Math.floor(h * devicePixelRatio)) {
    renderer.setSize(w, h, false);
    camera.aspect = w / Math.max(h, 1);
    camera.updateProjectionMatrix();
  }
}

(function loop() {
  requestAnimationFrame(loop);
  resize();
  controls.update();
  renderer.render(scene, camera);
})();

controls.addEventListener('end', () => {
  kept.camera = { p: camera.position.toArray(), t: controls.target.toArray() };
  host.setState(kept);
});
if (kept.camera) {
  camera.position.fromArray(kept.camera.p);
  controls.target.fromArray(kept.camera.t);
}

$('#views').innerHTML = [
  ['open', 'Open', 'The lid lifted off the tray'],
  ['closed', 'Closed', 'The box as it is closed'],
  ['tray', 'Tray', 'The tray and the board, without the lid'],
  ['section', 'Section', 'Cut through the picked part, or through the middle'],
  ['xray', 'X-ray', 'The box seen through'],
]
  .map(([v, label, title]) => `<button data-view="${v}" title="${title}">${label}</button>`)
  .join('') + '<button data-fit title="The whole box in view">Fit</button>';
$('#views').addEventListener('click', (e) => {
  const b = e.target.closest('button');
  if (!b) return;
  if (b.dataset.fit != null) return model && fit();
  const lifted = view === 'open';
  view = b.dataset.view;
  kept.view = view;
  host.setState(kept);
  place();
  if (model && lifted !== (view === 'open')) fit();
});

// A part picked in the view: shown beside, with the openings it could have. A point of the box:
// where it is, for Show Claude.
let down = null;
let point = null;
canvas.addEventListener('pointerdown', (e) => (down = [e.clientX, e.clientY]));
canvas.addEventListener('pointerup', (e) => {
  if (!down || Math.hypot(e.clientX - down[0], e.clientY - down[1]) > 4 || !model) return;
  const r = canvas.getBoundingClientRect();
  const ray = new THREE.Raycaster();
  ray.setFromCamera(new THREE.Vector2(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1), camera);
  const targets = [groups.parts, groups.base, groups.lid].filter((g) => g.visible);
  const hit = ray.intersectObjects(targets, true).find((h) => h.object.isMesh && (view !== 'section' || section.distanceToPoint(h.point) >= -1e-6 || h.object.userData.ref));
  if (!hit) {
    picked = null;
    point = null;
  } else if (hit.object.userData.ref) {
    picked = hit.object.userData.ref;
    point = null;
  } else {
    const on = groups.lid.getObjectById(hit.object.id) ? 'lid' : 'tray';
    const p = hit.point.clone();
    if (on === 'lid') p.z -= groups.lid.position.z;
    const n = hit.face.normal.clone().transformDirection(hit.object.matrixWorld);
    const big = [Math.abs(n.x), Math.abs(n.y), Math.abs(n.z)];
    const axis = big.indexOf(Math.max(...big));
    const face = axis === 2 ? (n.z > 0 ? 'top' : 'bottom') : axis === 0 ? (n.x > 0 ? 'right' : 'left') : n.y > 0 ? 'back' : 'front';
    point = { at: p.toArray(), on, face };
  }
  build();
  side();
  tip();
});

function tip() {
  const el = $('#tip');
  const p = picked && model.facts.parts.find((q) => q.ref === picked);
  if (p) {
    el.innerHTML = `<b>${esc(p.ref)}</b> ${esc(p.value)} · ${esc(p.kind || 'part')} · ${esc(p.side)}${p.faces ? ` · at the ${esc(p.faces)} edge` : ''}<br><span class="small">${esc(p.footprint)} · ${f1(p.z[1] - p.z[0])} mm high (${p.height_from === 'guess' ? 'a guess: no 3D model' : 'from its model'})</span>`;
  } else if (point) {
    el.innerHTML = `the ${point.on} at ${point.at.map(f1).join(', ')} mm`;
  }
  el.style.display = p || point ? 'block' : 'none';
}

// ---------------------------------------------------------------- the side

const NUMBERS = [
  ['gap', 'Gap to the wall', "between the board's edge and the wall"],
  ['wall', 'Wall', 'the lap joint halves it: each half must be a wall the printer makes'],
  ['floor', 'Floor', ''],
  ['top', 'Top', "the lid's top"],
  ['under', 'Room under', "under the board's bottom face: pins and parts of the back"],
  ['over', 'Room over', "over the board's top face; empty: the tallest part and 1 mm"],
  ['fit', 'Fit', 'between printed parts that go together'],
  ['lap', 'Lap', "how far the tray's rim stands up into the lid"],
  ['margin', 'Margin', 'round a part in its opening'],
  ['chamfer', 'Chamfer', 'the outer edges of the floor and of the top'],
];
const refsOf = (o) => o.parts || (o.part ? [o.part] : []);
const THROUGH = ['left', 'right', 'front', 'back', 'top', 'bottom'];
const TEXT_FACES = ['top', 'front', 'back', 'left', 'right', 'bottom'];
const MATERIALS = ['PETG', 'ASA', 'PLA', 'PC'];

function side() {
  if (!model) return;
  const { box, measures: m, openings, facts, notes, screws, holes, volume, ms } = model;
  const ops = box.openings || [];
  const asked = new Set(ops.flatMap(refsOf));
  const free = facts.parts.filter((p) => p.notable && !asked.has(p.ref));
  const lines = [];
  lines.push(`<h1>${esc(box.board)}</h1>`);
  lines.push(`<div class="row"><button id="export" title="The tray and the lid as STL files beside this file">Export STL</button><button id="claude" class="quiet" title="The view as you see it and what you picked, into the chat with Claude">Show Claude</button><button id="board" class="quiet" title="The board in its own tab">Board</button><button id="source" class="quiet" title="The .pc_box file as text">File</button></div>`);
  lines.push(`<div class="muted small">outer ${m.size.map(f1).join(' × ')} mm · tray ${f1(volume.base)} cm³, lid ${f1(volume.lid)} cm³${screws ? ` · ${screws.count} × ${screws.kind}, ${screws.least}–${screws.most} mm under the head` : ''} · made in ${ms} ms</div>`);
  for (const n of notes) lines.push(`<div class="warn small">${esc(n)}</div>`);

  lines.push('<h2>Print</h2><div class="grid">');
  lines.push(`<label>Process</label><select data-key="process">${model.processes.map((p) => `<option ${p === m.process ? 'selected' : ''}>${p}</option>`).join('')}</select>`);
  if (m.process === 'fdm') lines.push(`<label title="What the own printer prints it of (skill print)">Material</label><select data-key="material">${MATERIALS.map((x) => `<option ${x === (box.material || 'PETG') ? 'selected' : ''}>${x}</option>`).join('')}</select>`);
  lines.push(`<label title="The spool's colour: for the picture only, the printer takes what is loaded">Colour</label><span class="row" style="margin:0"><input type="color" data-key="color" value="${esc(/^#[0-9a-f]{6}$/i.test(box.color || '') ? box.color : '#d8d2c4')}">${box.color ? '<button class="quiet x" data-uncolour title="No colour: the two greys">✕</button>' : ''}</span>`);
  lines.push(`<label>Screws</label><select data-key="screw">${['M2', 'M2.5', 'M3', 'none'].map((s) => `<option ${s === m.screw ? 'selected' : ''}>${s}</option>`).join('')}</select>`);
  if (m.screw !== 'none' && holes.length) lines.push(`<label title="The mounting holes that take a screw. Untouched: every one the screw goes through that has no part over or under it">Through</label><span class="row small" style="margin:0">${holes.map((h) => `<label title="${esc(`${f1(h.drill)} mm hole${h.used ? '' : `: no screw, ${h.why}`}`)}"><input type="checkbox" data-hole="${esc(h.ref)}" ${h.used ? 'checked' : ''}>${esc(h.ref)}</label>`).join('')}${box.screw_holes ? '<button class="quiet x" data-anyhole title="Forget the choice: every hole that takes the screw">✕</button>' : ''}</span>`);
  for (const [k, label, title] of NUMBERS) {
    const set = box[k] != null;
    lines.push(`<label title="${esc(title)}">${label}</label><input type="number" step="0.1" min="0" data-key="${k}" value="${set ? box[k] : ''}" placeholder="${f2(m[k])}" title="${esc(title)}${set ? '' : ' (the default; type to set)'}">`);
  }
  lines.push('</div>');
  if (m.process === 'fdm') lines.push(`<div class="row"><button id="slice" class="quiet" title="The tray and the lid sliced with the printer maker's profiles: time, grams, how each lies, what prints in the air">Slice</button></div><div id="sliced"></div>`);

  lines.push(`<h2>Openings (${ops.length})</h2>`);
  ops.forEach((o, i) => {
    const made = openings[i] || {};
    const round = (o.shape || 'rect') === 'round';
    const refs = refsOf(o);
    const sizeTitle = round ? 'diameter, mm' : refs.length ? 'room round the part, mm' : 'width and height, mm';
    const size = round ? `<input type="number" step="0.1" data-op="${i}" data-field="size" value="${o.size ?? ''}" placeholder="${f1(made.size ?? made.across)}" title="${sizeTitle}"> Ø` : refs.length ? `<input type="number" step="0.1" data-op="${i}" data-field="margin" value="${o.margin ?? ''}" placeholder="${f1(m.margin)}" title="${sizeTitle}"> margin` : `<span class="muted small">${esc(JSON.stringify(o.size))}</span>`;
    lines.push(`<div class="op ${refs.includes(picked) ? 'picked' : ''}" data-ref="${esc(refs[0] || '')}">
      <div class="head"><b>${esc(o.name || refs.join(' + ') || `opening ${i + 1}`)}</b>
      <select data-op="${i}" data-field="through">${THROUGH.map((t) => `<option ${t === (o.through || made.through) ? 'selected' : ''}>${t}</option>`).join('')}</select>
      <select data-op="${i}" data-field="shape">${['rect', 'round'].map((s) => `<option ${s === (o.shape || 'rect') ? 'selected' : ''}>${s}</option>`).join('')}</select>
      <button class="quiet x" data-del="${i}" title="Take the opening out">✕</button></div>
      <div class="row small">${size}</div>
      ${made.problem ? `<div class="bad small">${esc(made.problem)}</div>` : ''}${o.why ? `<div class="muted small">${esc(o.why)}</div>` : ''}</div>`);
  });

  const texts = box.texts || [];
  lines.push(`<h2>Markings (${texts.length})</h2>`);
  texts.forEach((t, i) => {
    const made = (model.texts || []).find((k) => k.index === i);
    lines.push(`<div class="op">
      <div class="head"><input type="text" data-text="${i}" data-field="text" value="${esc(String(t.text ?? '').replace(/\n/g, '\\n'))}" title="The text; a new line as \\n in the file" style="flex:1;min-width:0">
      <button class="quiet x" data-deltext="${i}" title="Take the marking out">✕</button></div>
      <div class="row small"><select data-text="${i}" data-field="on">${TEXT_FACES.map((f) => `<option ${f === (t.on || 'top') ? 'selected' : ''}>${f}</option>`).join('')}</select>
      <select data-text="${i}" data-field="style">${['sunk', 'raised'].map((f) => `<option ${f === (t.style || 'sunk') ? 'selected' : ''}>${f}</option>`).join('')}</select>
      <input type="number" step="0.5" min="2" data-text="${i}" data-field="size" value="${t.size ?? ''}" placeholder="5" title="height of the capitals, mm"> mm
      <input type="number" step="0.1" min="0.2" data-text="${i}" data-field="depth" value="${t.depth ?? ''}" placeholder="0.6" title="how deep it is sunk or how high it stands, mm"> deep
      <input type="number" step="15" data-text="${i}" data-field="rotate" value="${t.rotate ?? ''}" placeholder="0" title="turned, degrees"> °</div>
      ${made ? `<div class="muted small">at ${made.at.map(f1).join(', ')} on the ${made.parts.map((p) => (p === 'base' ? 'tray' : p)).join(' and ')}</div>` : ''}</div>`);
  });
  lines.push(`<div class="row"><button class="quiet" data-newtext title="${point?.face ? `Text where you clicked, on the ${point.face}` : 'Text in the middle of the lid; click a face of the box first to put it there'}">+ Text${point?.face ? ` on the ${point.face}` : ''}</button></div>`);

  lines.push(`<h2>Parts without an opening (${free.length})</h2>`);
  if (!free.length) lines.push('<div class="muted small">every part a box has to know has one</div>');
  for (const p of free) {
    const wall = p.faces ? `<button class="quiet" data-add="${esc(p.ref)}" data-through="${p.faces}" title="An opening in the ${p.faces} wall">${p.faces}</button>` : '';
    lines.push(`<div class="part ${p.ref === picked ? 'picked' : ''}" data-ref="${esc(p.ref)}"><span><b>${esc(p.ref)}</b> <span class="muted small">${esc(p.kind)} ${esc(p.value)}</span></span>${wall}<button class="quiet" data-add="${esc(p.ref)}" data-through="top" title="An opening in the lid over it">top</button><button class="quiet" data-add="${esc(p.ref)}" data-through="top" data-shape="round" title="A round hole in the lid over its middle">○</button></div>`);
  }

  lines.push('<h2>Check</h2><div id="check"></div>');
  $('#side').innerHTML = lines.join('');
  showCheck();
  showSliced();
}

function showSliced() {
  const el = $('#sliced');
  if (!el || !sliced) return;
  if (sliced.busy) return (el.innerHTML = `<div class="muted small">${esc(sliced.busy)}</div>`);
  if (sliced.error) return (el.innerHTML = `<div class="bad small">${esc(sliced.error)}</div>`);
  const out = [];
  for (const c of sliced.parts) {
    const part = c.part.includes('-lid') ? 'lid' : 'tray';
    out.push(`<div class="line small"><b>${part}</b> ${esc(c.time)}, ${f1(c.grams)} g, laid ${esc(c.laid)}</div>`);
    for (const a of c.air) out.push(`<div class="line small muted">in the air: ${esc(a.kind.toLowerCase())} ${f1(a.mm)} mm at z ${a.z}</div>`);
    out.push(c.verdict.length ? `<div class="line small warn">${esc(c.verdict.join('; '))}</div>` : `<div class="line small ok">ready to print${sliced.host ? ` <button class="quiet" data-send="${esc(c.file)}" title="To the printer ${esc(sliced.host)}: asked first">Send</button>` : ''}</div>`);
  }
  out.push(`<div class="muted small">${esc(sliced.parts[0]?.material || '')} · ${esc(sliced.parts[0]?.print || '')}</div>`);
  el.innerHTML = out.join('');
}

function showCheck() {
  const el = $('#check');
  if (!el) return;
  if (!check) return (el.innerHTML = '<div class="muted small">checking…</div>');
  if (check.error) return (el.innerHTML = `<div class="bad small">${esc(check.error)}</div>`);
  const out = [];
  out.push(check.ok ? '<div class="ok">the box is whole, the board goes in, nothing the process cannot make</div>' : '<div class="warn">see below and the Problems panel</div>');
  for (const s of check.solids || []) {
    const part = s.file.includes('-lid') ? 'lid' : 'tray';
    out.push(`<div class="line small ${s.closed && s.pieces === 1 ? '' : 'bad'}">${part}: ${s.closed ? 'closed' : `${s.open_edges} open edges`}, ${s.pieces} piece${s.pieces === 1 ? '' : 's'}, thinnest ${f1(s.thinnest?.mm)} mm${s.ridge && s.ridge.mm < (s.thinnest?.mm ?? Infinity) ? `, a ridge ${s.ridge.mm} mm wide between engraved letters` : ''}</div>`);
    for (const p of s.process || []) out.push(`<div class="line small warn">${part}: ${esc(p)}</div>`);
  }
  const clashes = check.clashes || [];
  if (!clashes.length) out.push('<div class="line small ok">the board and its parts go in</div>');
  for (const c of clashes) out.push(`<div class="line small ${c.certain === false ? 'info' : 'bad'}">${c.certain === false ? 'near' : 'clash'}: ${esc(c.what)}</div>`);
  const r = check.room || {};
  out.push(`<div class="line small muted">room: over ${f1(r.over?.mm)} mm (${esc(r.over?.at)}), under ${f1(r.under?.mm)} mm, beside ${f1(r.beside)} mm</div>`);
  const shut = (check.ways || []).filter((w) => !w.open);
  const open = (check.ways || []).filter((w) => w.open);
  if (open.length) out.push(`<div class="line small ok">out: ${open.map((w) => `${esc(w.ref)} ${esc(w.towards)}`).join(', ')}</div>`);
  if (shut.length) out.push(`<div class="line small muted">closed in: ${shut.map((w) => esc(w.ref)).join(', ')}</div>`);
  el.innerHTML = out.join('');
}

// Changes made here: into the box object as the file has it, then to the file.
function change(fn) {
  const box = structuredClone(model.box);
  fn(box);
  model.box = box;
  clearTimeout(editing);
  editing = setTimeout(() => host.postMessage({ type: 'edit', box }), 300);
}

$('#side').addEventListener('change', (e) => {
  const el = e.target;
  if (!model) return;
  if (el.dataset.key) {
    const k = el.dataset.key;
    change((b) => {
      if (el.tagName === 'SELECT' || el.type === 'color') b[k] = el.value;
      else if (el.value === '') delete b[k];
      else b[k] = Number(el.value);
    });
  } else if (el.dataset.hole) {
    change((b) => (b.screw_holes = [...document.querySelectorAll('[data-hole]')].filter((x) => x.checked).map((x) => x.dataset.hole)));
  } else if (el.dataset.text) {
    const i = Number(el.dataset.text);
    const f = el.dataset.field;
    change((b) => {
      const t = b.texts[i];
      if (el.value === '') delete t[f];
      else t[f] = el.tagName === 'SELECT' || el.type === 'text' ? (el.type === 'text' ? el.value.replace(/\\n/g, '\n') : el.value) : Number(el.value);
    });
  } else if (el.dataset.op) {
    const i = Number(el.dataset.op);
    const f = el.dataset.field;
    change((b) => {
      const o = b.openings[i];
      if (el.value === '') delete o[f];
      else o[f] = el.tagName === 'SELECT' ? el.value : Number(el.value);
      if (f === 'shape' && el.value === 'rect') delete o.size;
    });
  }
});

$('#side').addEventListener('click', (e) => {
  const b = e.target.closest('button');
  if (b?.id === 'export') return host.postMessage({ type: 'export' });
  if (b?.id === 'slice') return host.postMessage({ type: 'slice' });
  if (b?.dataset.send) return host.postMessage({ type: 'send', file: b.dataset.send });
  if (b?.id === 'board') return host.postMessage({ type: 'board' });
  if (b?.id === 'source') return host.postMessage({ type: 'source' });
  if (b?.id === 'claude') return host.postMessage({ type: 'show', png: canvas.toDataURL('image/png'), view: `${view} view`, part: picked, at: point?.at, on: point?.on });
  if (b?.dataset.del != null) return change((x) => x.openings.splice(Number(b.dataset.del), 1));
  if (b?.dataset.deltext != null) return change((x) => x.texts.splice(Number(b.dataset.deltext), 1));
  if (b?.dataset.uncolour != null) return change((x) => delete x.color);
  if (b?.dataset.anyhole != null) return change((x) => delete x.screw_holes);
  if (b?.dataset.newtext != null) {
    const t = { text: model.box.board.replace(/\.kicad_pcb$/, ''), on: point?.face || 'top' };
    if (point?.face) {
      const [x, y, z] = point.at;
      t.at = ['top', 'bottom'].includes(point.face) ? [x, y] : ['front', 'back'].includes(point.face) ? [x, z] : [y, z];
      t.at = t.at.map((v) => Math.round(v * 10) / 10);
    }
    return change((x) => (x.texts ||= []).push(t));
  }
  if (b?.dataset.add) {
    const o = { part: b.dataset.add, through: b.dataset.through };
    if (b.dataset.shape) o.shape = b.dataset.shape;
    return change((x) => (x.openings ||= []).push(o));
  }
  const row = e.target.closest('[data-ref]');
  if (row?.dataset.ref && !e.target.closest('select,input')) {
    picked = row.dataset.ref;
    point = null;
    build();
    side();
    tip();
  }
});

// ---------------------------------------------------------------- from the extension

window.addEventListener('message', (e) => {
  const m = e.data;
  if (m.type === 'model') {
    model = m;
    check = null;
    sliced = null;
    build();
    side();
  } else if (m.type === 'sliced') {
    sliced = m;
    showSliced();
  } else if (m.type === 'check') {
    check = m.check;
    showCheck();
  } else if (m.type === 'error') {
    $('#side').insertAdjacentHTML('afterbegin', `<div class="bad">${esc(m.text)}</div>`);
  } else if (m.type === 'busy' && !model) {
    $('#side').innerHTML = `<div class="muted">${esc(m.text)}</div>`;
  }
});

host.postMessage({ type: 'ready' });
