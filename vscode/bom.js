// SPDX-License-Identifier: Apache-2.0
// The bill of materials of a board, in a tab of its own: one line per thing to buy, what it costs for
// the number of boards asked and where, what is on the shelf, and what to know about each part,
// the problems first. It comes from `pcbcraft bom --json`, seen through the organisation's parts
// catalogue when SourceCraft is installed (`sourcecraft bom`). Out as CSV, JLCPCB's BOM or JSON.

/* global acquireVsCodeApi */
const host = acquireVsCodeApi();
const $ = (s) => document.querySelector(s);
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
const arr = (v) => (Array.isArray(v) ? v : []);
const num = (v) => (v === '' || v == null ? null : Number(v));

const kept = host.getState() || {};
let data = null;
let sort = kept.sort || { key: 'notes', up: false };
let board = '';

// ---------------------------------------------------------------- figures

function inHome(v, cur) {
  const r = data.rates?.[cur];
  return typeof r === 'number' ? v * r : v;
}

function unitPrice(s, qty) {
  const b = arr(s.breaks).filter(Array.isArray).sort((a, c) => a[0] - c[0]);
  if (!b.length) return null;
  let p = b[0][1];
  for (const [n, v] of b) if (n <= Math.max(qty, s.moq || 1)) p = v;
  return p;
}

// The offers of a line: the catalogue's sources, else what pcbcraft asked JLCPCB (--prices).
function offers(l) {
  if (l.part && arr(l.part.sources).length) return arr(l.part.sources);
  const p = num(l.unit_price);
  if (p == null) return [];
  return [{ seller: (l.supplier || '').toLowerCase(), code: l.number, stock: num(l.stock) ?? 0, moq: 1, currency: 'USD', breaks: [[1, p]] }];
}

function best(l) {
  const n = Math.max(1, num(l.for_boards) ?? num(l.qty) ?? 1);
  const ok = offers(l).filter((s) => (s.stock || 0) >= n).map((s) => ({ s, p: unitPrice(s, n) })).filter((x) => x.p != null);
  ok.sort((a, b) => inHome(a.p, a.s.currency) - inHome(b.p, b.s.currency));
  return ok[0] || null;
}

const money = (v, cur) => (v == null ? '' : `${v >= 1 ? v.toFixed(2) : v.toFixed(4)} ${cur || ''}`.trim());

// What to know about a line: [level, text], the worst first.
function notes(l) {
  const out = [];
  // A footprint that does not fit the datasheet's package is to be put right before the board is made.
  if (l.datasheet_check?.conflict) out.push(['bad', l.datasheet_check.said]);
  for (const w of arr(l.warnings)) out.push([w.level, w.what]);
  const n = num(l.for_boards) ?? 0;
  const shelf = l.part?.on_shelf || 0;
  // A mounting hole or a test pad has nothing to buy; anything else without a number does.
  if (!l.number && !l.manufacturer_number) out.push(/MountingHole|TestPoint|Fiducial/i.test(l.footprint || '') ? ['info', 'nothing to buy'] : ['warn', 'no number to buy by']);
  else if (offers(l).length && !best(l) && shelf < n) out.push(['warn', `no seller has ${n}`]);
  const life = String(l.part?.lifecycle || l.facts?.lifecycle || '').toLowerCase();
  if (!arr(l.warnings).length && /obsolete|discontinued/.test(life)) out.push(['bad', l.part?.lifecycle || l.facts?.lifecycle]);
  else if (!arr(l.warnings).length && /last time|nrnd|not recommended/.test(life)) out.push(['warn', l.part?.lifecycle || l.facts?.lifecycle]);
  if (shelf > 0) out.push([shelf >= n ? 'ok' : 'info', `shelf ${shelf}`]);
  const rank = { bad: 0, warn: 1, info: 2, ok: 3 };
  return out.sort((a, b) => rank[a[0]] - rank[b[0]]);
}

const tag = ([lvl, t]) => `<span class="tag ${lvl}">${esc(t)}</span>`;
const severity = (l) => { const n = notes(l)[0]; return n ? { bad: 0, warn: 1, info: 2, ok: 3 }[n[0]] : 4; };

// ---------------------------------------------------------------- the table

const COLUMNS = [
  { key: 'notes', label: '', get: (l) => severity(l), html: (l) => notes(l).map(tag).join(''), csv: (l) => notes(l).map((n) => n[1]).join('; '), title: 'Problems first' },
  { key: 'qty', label: 'Qty', get: (l) => num(l.qty) ?? 0, cls: 'num' },
  { key: 'for_boards', label: 'For boards', get: (l) => num(l.for_boards) ?? 0, cls: 'num' },
  { key: 'value', label: 'Value', get: (l) => l.value },
  { key: 'package', label: 'Package', get: (l) => l.facts?.package?.name || l.footprint, html: (l) => (l.datasheet_check?.conflict ? `<span class="mono">${esc(l.footprint)}</span> <span class="tag bad" title="${esc(l.datasheet_check.said)}">✗</span>` : l.facts ? `${esc(l.facts.package?.name)} <span class="tag ok" title="${esc(l.datasheet_check?.said || 'checked against the datasheet')}">✓</span>` : `<span class="mono">${esc(l.footprint)}</span>`), csv: (l) => l.footprint },
  { key: 'references', label: 'References', get: (l) => l.references, html: (l) => `<div class="clip mono" title="${esc(l.references)}">${esc(l.references)}</div>` },
  { key: 'part', label: 'Part', get: (l) => l.part?.mpn || l.manufacturer_number || '', html: (l) => { const m = l.part?.mpn || l.manufacturer_number; return m ? `<span class="mono">${esc(m)}</span>${l.part?.preferred ? (arr(l.part.gaps).length ? ` <span class="muted" title="preferred, but: ${esc(arr(l.part.gaps).join('; '))}">☆</span>` : ' <span class="star" title="preferred">★</span>') : ''}<div class="muted">${esc(l.part?.maker || '')}</div>` : ''; } },
  { key: 'number', label: 'Seller code', get: (l) => l.number || '', html: (l) => (l.number ? `<span class="mono">${esc(l.number)}</span> <span class="muted">${esc(l.supplier || '')}</span>` : '') },
  { key: 'each', label: 'Each', get: (l) => { const b = best(l); return b ? inHome(b.p, b.s.currency) : Infinity; }, html: (l) => { const b = best(l); return b ? `${esc(money(b.p, b.s.currency))} <div class="muted">${esc(b.s.seller)} · stock ${esc(b.s.stock)}</div>` : ''; }, csv: (l) => { const b = best(l); return b ? `${b.p} ${b.s.currency} ${b.s.seller} ${b.s.code}` : ''; }, cls: 'num' },
  { key: 'cost', label: 'Line', get: (l) => { const b = best(l); return b ? inHome(b.p, b.s.currency) * (num(l.for_boards) ?? 0) : -1; }, html: (l) => { const b = best(l); return b ? esc(money(b.p * (num(l.for_boards) ?? 0), b.s.currency)) : ''; }, csv: (l) => { const b = best(l); return b ? `${(b.p * (num(l.for_boards) ?? 0)).toFixed(4)} ${b.s.currency}` : ''; }, cls: 'num' },
];

function rows() {
  const q = $('#q').value.trim().toLowerCase();
  let r = arr(data?.lines);
  if (q) r = r.filter((l) => JSON.stringify(l).toLowerCase().includes(q));
  const c = COLUMNS.find((x) => x.key === sort.key) || COLUMNS[0];
  return [...r].sort((a, b) => {
    const x = c.get(a), y = c.get(b);
    const d = typeof x === 'number' && typeof y === 'number' ? x - y : String(x ?? '').localeCompare(String(y ?? ''), undefined, { numeric: true });
    return sort.up ? -d : d;
  });
}

function summary() {
  const lines = arr(data.lines);
  const boards = data.boards || 1;
  let total = 0, missing = 0;
  const cur = new Set();
  for (const l of lines) {
    const b = best(l);
    if (!b) { missing++; continue; }
    const v = b.p * (num(l.for_boards) ?? 0);
    total += data.currency ? inHome(v, b.s.currency) : v;
    cur.add(b.s.currency);
  }
  const c = data.currency || (cur.size === 1 ? [...cur][0] : cur.size ? 'mixed currencies' : '');
  const bad = lines.filter((l) => severity(l) === 0).length;
  const warn = lines.filter((l) => severity(l) === 1).length;
  const parts = [`<b>${lines.length}</b> lines, <b>${data.parts ?? ''}</b> parts a board`];
  if (total > 0) parts.push(`<b>${esc(money(total, c))}</b> for ${boards} board${boards > 1 ? 's' : ''} (${esc(money(total / boards, c))} each)${missing ? `, <span class="warn-t">${missing} line${missing > 1 ? 's' : ''} without an offer</span>` : ''}`);
  else parts.push('<span class="muted">no prices yet: Ask prices, or keep the parts in SourceCraft</span>');
  if (bad || warn) parts.push(`${bad ? tag(['bad', `${bad} to fix`]) : ''}${warn ? tag(['warn', `${warn} to look at`]) : ''}`);
  parts.push(data.org ? `<span class="muted">catalogue ${esc(data.org)}</span>` : '<span class="muted">no SourceCraft catalogue</span>');
  return parts.join(' · ');
}

function extra() {
  const out = [];
  if (arr(data.no_number).length) out.push(`<div><span class="tag bad">no number</span> ${arr(data.no_number).map((r) => `<span class="mono">${esc(r)}</span>`).join(' ')}</div>`);
  if (arr(data.left_out).length) out.push(`<div class="muted">Left out: ${arr(data.left_out).map((x) => `<span class="mono">${esc(x.ref)}</span> (${esc(x.why)})`).join(', ')}</div>`);
  return out.join('');
}

function draw() {
  if (!data) return;
  $('#summary').innerHTML = summary();
  $('#extra').innerHTML = extra();
  const r = rows();
  const head = COLUMNS.map((c) => `<th data-k="${c.key}" class="${c.cls || ''} ${sort.key === c.key ? `sorted${sort.up ? ' up' : ''}` : ''}" title="${esc(c.title || '')}">${esc(c.label)}</th>`).join('');
  const body = r.map((l) => `<tr class="${['bad', 'warn', 'info', 'ok', ''][severity(l)]}">${COLUMNS.map((c) => `<td class="${c.cls || ''}">${c.html ? c.html(l) : esc(c.get(l))}</td>`).join('')}</tr>`).join('');
  $('#table').innerHTML = `<table><thead><tr>${head}</tr></thead><tbody>${body || '<tr><td colspan="10" class="muted">Nothing here.</td></tr>'}</tbody></table>`;
  for (const th of document.querySelectorAll('th[data-k]')) {
    th.onclick = () => {
      sort = { key: th.dataset.k, up: sort.key === th.dataset.k ? !sort.up : false };
      host.setState({ ...host.getState(), sort });
      draw();
    };
  }
}

// ---------------------------------------------------------------- out

const cell = (v) => { const s = String(v ?? ''); return /[",\n;]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s; };

function csv() {
  return [COLUMNS.map((c) => cell(c.label || 'Notes')).join(','), ...rows().map((l) => COLUMNS.map((c) => cell(c.csv ? c.csv(l) : c.get(l))).join(','))].join('\n') + '\n';
}

// JLCPCB's assembly BOM: comment, designators, footprint, their part number.
function jlcpcb() {
  const lines = arr(data.lines).map((l) => {
    const code = l.number && /^C\d+$/i.test(l.number) ? l.number : arr(l.part?.sources).find((s) => /^(jlcpcb|lcsc)$/.test(s.seller))?.code || '';
    return [l.value, l.references, l.footprint, code].map(cell).join(',');
  });
  return ['Comment,Designator,Footprint,JLCPCB Part #', ...lines].join('\n') + '\n';
}

function save(kind) {
  if (!data) return;
  const name = board.replace(/\.kicad_pcb$/, '');
  if (kind === 'csv') host.postMessage({ save: { name: `${name}-bom.csv`, text: csv() } });
  if (kind === 'jlcpcb') host.postMessage({ save: { name: `${name}-bom-jlcpcb.csv`, text: jlcpcb() } });
  if (kind === 'json') host.postMessage({ save: { name: `${name}-bom.json`, text: JSON.stringify(data, null, 2) } });
}

// ---------------------------------------------------------------- the host

window.addEventListener('message', (e) => {
  const m = e.data;
  if (m.busy != null) $('#busy').textContent = m.busy || '';
  if (m.error) {
    $('#busy').textContent = '';
    $('#table').innerHTML = `<div class="empty">${esc(m.error)}</div>`;
  }
  if (m.data) {
    data = m.data;
    board = m.board || board;
    $('#boards').value = data.boards || 1;
    $('#busy').textContent = '';
    draw();
  }
});

$('#q').value = kept.q || '';
$('#q').oninput = () => { host.setState({ ...host.getState(), q: $('#q').value }); draw(); };
$('#boards').onchange = () => host.postMessage({ boards: Math.max(1, Number($('#boards').value) || 1) });
$('#prices').onclick = () => host.postMessage({ prices: true, boards: Math.max(1, Number($('#boards').value) || 1) });
$('#csv').onclick = () => save('csv');
$('#jlc').onclick = () => save('jlcpcb');
$('#json').onclick = () => save('json');
host.postMessage({ ready: true });
