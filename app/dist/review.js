// SPDX-License-Identifier: Apache-2.0
// The review page of one board (pcbcraft review): its board, schematic and Gerbers to look at,
// the manufacturing files to take, and the questions of the review to answer and send. Everything
// it shows comes from review.json beside the page; nothing is fetched from elsewhere.

import { parseGerber, parseDrill, Layer, GerberView, LAYER_COLOURS } from './gerber.js';

const $ = (id) => document.getElementById(id);
const esc = (s) => String(s ?? '').replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
const page = new URL('.', import.meta.url);
const here = (p) => new URL(p, location.href).href;

// Asked again of the server each time: a review made again must not be read from the cache.
const R = await fetch('review.json', { cache: 'no-cache' }).then((r) => r.json()).catch(() => null);
// The mark of the page's files (pcbcraft review): the viewers in their frames are loaded as
// what they are now, not as a browser may have kept them.
const seen = R?.page ? `&v=${encodeURIComponent(R.page)}` : '';
if (!R) {
  document.body.innerHTML = '<div class="empty">This review could not be read (review.json is missing).</div>';
  throw new Error('no review.json');
}
const key = `pcbcraft-review:${R.id || location.pathname}`;

// A link of one's own (ADDRESS#k=KEY): the page knows who answers by the hash the review keeps of
// each key, and the key goes with the answers. Kept in this browser, so the plain address does too.
const KEYED = `${key}:k`;
let mykey = new URLSearchParams(location.hash.slice(1)).get('k');
try {
  if (mykey) localStorage.setItem(KEYED, mykey);
  else mykey = localStorage.getItem(KEYED);
} catch { /* private window: for this visit */ }
if (location.hash.includes('k=')) history.replaceState(null, '', location.pathname + location.search);
let me = null;
if (mykey && (R.reviewers || []).length && crypto.subtle) {
  const h = [...new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(mykey)))].map((b) => b.toString(16).padStart(2, '0')).join('');
  me = R.reviewers.find((r) => r.key === h) || null;
}
const mine = (group) => !!me?.areas?.some((a) => a.toLowerCase() === String(group || '').toLowerCase());
document.title = `${R.title} · review`;
$('title').textContent = R.title;
$('meta').textContent = [
  R.candidate ? `candidate ${R.candidate.tag} (${String(R.candidate.commit || '').slice(0, 10)})` : R.revision,
  R.made && new Date(R.made).toLocaleDateString(),
  R.by && `by ${R.by}`,
].filter(Boolean).join(' · ');

// A newer review of the board: this one stays to be looked at, the answers belong to that one.
if (R.superseded?.url) {
  $('newer').style.display = 'block';
  $('newer').innerHTML = `A newer review of this board is out${R.superseded.revision ? ` (${esc(R.superseded.revision)})` : ''}: <a href="${esc(R.superseded.url)}">go to it</a>. This one stays here to be looked at.`;
}

// The time the review is open for answers, and whether it still is.
const until = R.deadline ? new Date(R.deadline) : null;
const closed = () => !!(until && Date.now() > until.getTime()) || !!R.superseded?.url;
function term() {
  if (!until && !R.superseded?.url) return;
  const day = until?.toLocaleString(undefined, { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
  if (closed()) {
    $('term').className = 'closed';
    $('term').textContent = R.superseded?.url ? 'This review is closed: a newer one has taken its place.' : `The review closed on ${day}. The board can still be looked at; answers are no longer taken.`;
    $('send').disabled = true;
    return;
  }
  const left = (until.getTime() - Date.now()) / 864e5;
  const say = left >= 2 ? `${Math.floor(left)} days left` : left >= 1 ? '1 day left' : `${Math.max(1, Math.round(left * 24))} hours left`;
  $('term').className = 'open';
  $('term').textContent = `Open for answers until ${day} (${say}).`;
}

// ---------------------------------------------------------------------------------------------
// Tabs: frames are made when first shown, the Gerbers read then too.

const opened = {};
function tab(name) {
  const narrow = matchMedia('(max-width: 820px)').matches;
  document.body.classList.toggle('review', name === 'review');
  if (name === 'review' && !narrow) {
    document.body.classList.toggle('wide');
    $('t_review').classList.toggle('on', !document.body.classList.contains('wide'));
    return;
  }
  document.querySelectorAll('#tabs button').forEach((b) => b.dataset.tab !== 'review' && b.classList.toggle('on', b.dataset.tab === name));
  // Side by side: the board's and the schematic's own frames, both shown, the splitter between.
  const both = name === 'both';
  document.querySelector('main').classList.toggle('split', both);
  document.querySelectorAll('main > section').forEach((s) => s.classList.toggle('on', s.id === name || (both && (s.id === 'board' || s.id === 'schematic'))));
  if (name !== 'review') history.replaceState(null, '', `#${name}`);
  for (const n of both ? ['board', 'schematic'] : [name]) open(n);
}
function open(name) {
  if (opened[name]) return;
  opened[name] = true;
  if (name === 'board') frame('board', R.scene ? `${new URL('board.html', page)}?scene=${encodeURIComponent(here(R.scene))}${seen}` : null, 'This review has no board to show.');
  if (name === 'schematic') {
    frame('schematic', R.schematic ? `${new URL('sch.html', page)}?review=1&data=${encodeURIComponent(here(R.schematic.data))}&svg=${encodeURIComponent(here(R.schematic.svg))}${seen}` : null, 'This review has no schematic: the board was made without one, or its sheets could not be drawn.');
  }
  if (name === 'gerbers') gerbers();
  if (name === 'files') files();
}

// The splitter: dragged, the room is shared anew; kept for the next visit.
{
  const main = document.querySelector('main');
  const set = (pc) => main.style.setProperty('--split', `${Math.min(85, Math.max(15, pc))}%`);
  const was = +localStorage.getItem('pcbcraft-review:split');
  if (was) set(was);
  const sp = $('splitter');
  sp.addEventListener('pointerdown', (e) => {
    sp.setPointerCapture(e.pointerId);
    main.classList.add('dragging');
  });
  sp.addEventListener('pointermove', (e) => {
    if (!main.classList.contains('dragging')) return;
    const r = main.getBoundingClientRect();
    set(((e.clientX - r.left) / r.width) * 100);
  });
  sp.addEventListener('pointerup', () => {
    main.classList.remove('dragging');
    const pc = parseFloat(main.style.getPropertyValue('--split'));
    try { if (pc) localStorage.setItem('pcbcraft-review:split', String(pc)); } catch { /* kept for this visit */ }
  });
  sp.addEventListener('dblclick', () => { set(50); try { localStorage.removeItem('pcbcraft-review:split'); } catch { /* */ } });
}
const frames = {};
function frame(id, src, none) {
  if (!src) return void ($(id).innerHTML = `<div class="empty">${esc(none)}</div>`);
  const f = document.createElement('iframe');
  f.src = src;
  f.title = id;
  $(id).appendChild(f);
  frames[id] = f;
}
document.querySelectorAll('#tabs button').forEach((b) => b.addEventListener('click', () => tab(b.dataset.tab)));
$('t_review').classList.add('on');

// What is picked on the board or the schematic: shown on the other, and kept for a remark.
let picked = { refs: [], nets: [] };
window.addEventListener('message', (e) => {
  const m = e.data;
  if (!m || !m.from) return;
  if (m.type === 'probe') {
    picked = { refs: m.refs || [], nets: (m.nets || []).map((n) => n.name ?? n).filter(Boolean) };
    const other = m.from === 'board' ? frames.schematic : frames.board;
    other?.contentWindow.postMessage({ type: 'probe', payload: { refs: m.refs, nets: m.nets } }, '*');
    showPicked();
  }
  if (m.type === 'board' && !document.querySelector('main').classList.contains('split')) tab('board');
  if (m.type === 'ready' && m.from === 'board') {
    boardReady = true;
    if (waiting) frames.board.contentWindow.postMessage(waiting, '*');
    waiting = null;
  }
});
function showPicked() {
  const what = [...picked.refs, ...picked.nets.map((n) => `net ${n}`)];
  $('picked').style.display = what.length ? 'block' : 'none';
  $('picked').innerHTML = what.length ? `Picked: <b>${esc(what.slice(0, 8).join(', '))}${what.length > 8 ? ' …' : ''}</b> · “tie to remark” under a question adds it` : '';
}
// A part or net named in a question or a remark: shown on the board, once it is there.
let boardReady = false;
let waiting = null;
function showOn(refs) {
  const nets = refs.filter((r) => r.startsWith('net ')).map((r) => ({ name: r.slice(4) }));
  const parts = refs.filter((r) => !r.startsWith('net '));
  if (!document.querySelector('main').classList.contains('split')) tab('board');
  const m = { type: 'probe', payload: { refs: parts, nets } };
  if (boardReady) frames.board?.contentWindow.postMessage(m, '*');
  else waiting = m;
}

// ---------------------------------------------------------------------------------------------
// Questions and answers, kept in the browser until sent.

const LABEL = { ok: 'OK', issue: 'Issue', unsure: 'Not sure', na: 'N/A' };
let saved = {};
try { saved = JSON.parse(localStorage.getItem(key) || '{}'); } catch { saved = {}; }
const answers = saved.answers || {};
const keep = () => {
  saved = { answers, general: $('general').value, who: $('who').value, email: $('email').value };
  try { localStorage.setItem(key, JSON.stringify(saved)); } catch { /* private window: kept for this visit */ }
  count();
};
function questions() {
  // The reviewer's own groups first, the rest as they come.
  const qs = (R.questions || []).map((q, i) => [q, i]).sort((a, b) => (mine(b[0].group) - mine(a[0].group)) || a[1] - b[1]).map(([q]) => q);
  let group = null;
  const html = [];
  for (const q of qs) {
    if (q.group !== group) { group = q.group; html.push(`<div class="group">${esc(group || 'Questions')}${mine(group) ? ' · yours' : ''}</div>`); }
    const a = answers[q.id] || {};
    const about = (q.about || []).length ? ` <span class="about" data-about="${esc(q.about.join('|'))}" title="Show on the board">${esc(q.about.join(', '))}</span>` : '';
    html.push(`<div class="q ${a.a || ''} ${a.text ? 'open' : ''}" data-q="${esc(q.id)}">
      <div class="t">${esc(q.text)}${about}</div>${q.why ? `<div class="why">${esc(q.why)}</div>` : ''}
      <div class="ans">${Object.entries(LABEL).map(([k, v]) => `<button data-a="${k}" class="${a.a === k ? 'on' : ''}">${v}</button>`).join('')}<button data-a="remark" title="A remark without an answer">Remark</button></div>
      <textarea placeholder="What you see, and where">${esc(a.text || '')}</textarea>
      <div class="pin"><a data-pin>tie to remark</a> what is picked on the board or schematic${a.refs?.length ? ` · <span class="refs" data-about="${esc(a.refs.join('|'))}">${esc(a.refs.join(', '))}</span> <a data-unpin>×</a>` : ''}</div>
    </div>`);
  }
  $('questions').innerHTML = html.join('') || '<p class="intro">No questions were set: your remarks below are the review.</p>';
}
$('questions').addEventListener('click', (e) => {
  const qEl = e.target.closest('.q');
  const about = e.target.closest('[data-about]');
  if (about) return showOn(about.dataset.about.split('|'));
  if (!qEl) return;
  const id = qEl.dataset.q;
  const a = (answers[id] ||= {});
  const b = e.target.closest('button[data-a]');
  if (b) {
    if (b.dataset.a === 'remark') qEl.classList.add('open');
    else {
      a.a = a.a === b.dataset.a ? undefined : b.dataset.a;
      qEl.className = `q ${a.a || ''} ${a.text ? 'open' : ''}`;
      qEl.querySelectorAll('button[data-a]').forEach((x) => x.classList.toggle('on', x.dataset.a === a.a));
      if (a.a === 'issue' || a.a === 'unsure') qEl.querySelector('textarea').focus();
    }
    keep();
  }
  if (e.target.matches('[data-pin]')) {
    a.refs = [...new Set([...(a.refs || []), ...picked.refs, ...picked.nets.map((n) => `net ${n}`)])];
    keep();
    questions();
  }
  if (e.target.matches('[data-unpin]')) {
    a.refs = [];
    keep();
    questions();
  }
});
$('questions').addEventListener('input', (e) => {
  const qEl = e.target.closest('.q');
  if (!qEl || e.target.tagName !== 'TEXTAREA') return;
  (answers[qEl.dataset.q] ||= {}).text = e.target.value;
  keep();
});
for (const id of ['general', 'who', 'email']) {
  $(id).value = saved[id] || '';
  $(id).addEventListener('input', keep);
}
if (me) {
  $('who').value = me.name;
  $('who').closest('label').style.display = 'none';
  const areas = (me.areas || []).length ? ` Yours first: ${me.areas.map(esc).join(', ')}.` : '';
  $('intro').innerHTML = `Reviewing as <b>${esc(me.name)}</b>, with your own link: your answers go under your name.${areas} ${$('intro').innerHTML}`;
}
function count() {
  const qs = R.questions || [];
  const n = qs.filter((q) => answers[q.id]?.a).length;
  const issues = qs.filter((q) => answers[q.id]?.a === 'issue').length;
  $('count').textContent = qs.length ? `${n} of ${qs.length} answered${issues ? `, ${issues} issue${issues > 1 ? 's' : ''}` : ''}.` : '';
}

/// The answers as text: what the mail says and what is kept. Sent, only the questions answered or
/// remarked on go, each by its id and beginning, since a form service takes so much at a time;
/// saved as a file, every question in full.
function asText(full = true) {
  const qs = R.questions || [];
  const n = qs.filter((q) => answers[q.id]?.a).length;
  const by = me?.name || $('who').value.trim();
  const lines = [`Review of ${R.title}${R.revision ? ` ${R.revision}` : ''}${R.candidate?.commit ? ` (${R.candidate.commit.slice(0, 10)})` : ''}`, `${location.href.split('#')[0]}`, `${n} of ${qs.length} questions answered`, ...(by ? [`By ${by}${me ? ' (own link)' : ''}`] : []), ''];
  let group = null;
  for (const q of qs) {
    const a = answers[q.id] || {};
    if (!full && !a.a && !a.text && !a.refs?.length) continue;
    if (q.group !== group) { group = q.group; lines.push(`## ${group || 'Questions'}`); }
    const t = full || q.text.length <= 140 ? q.text : `${q.text.slice(0, 137)}…`;
    lines.push(`[${a.a ? LABEL[a.a] : '–'}] ${full ? '' : `(${q.id}) `}${t}`);
    if (a.refs?.length) lines.push(`    at: ${a.refs.join(', ')}`);
    if (a.text) for (const l of a.text.trim().split('\n')) lines.push(`    ${l}`);
  }
  if ($('general').value.trim()) lines.push('', '## Remarks', $('general').value.trim());
  return lines.join('\n');
}

// Sending: to the address the review was made with, or, without one, as a file to pass on.
const send = R.send;
if (send?.widget) {
  const s = document.createElement('script');
  s.type = 'module';
  s.src = send.widget;
  document.head.appendChild(s);
  $('captcha').innerHTML = `<altcha-widget challengeurl="${esc(send.challenge)}" challenge="${esc(send.challenge)}" name="altcha" auto="onload" hidelogo hidefooter></altcha-widget>`;
}
if (!send?.url) $('send').textContent = 'Save the review as a file';
$('send').addEventListener('click', async () => {
  if (closed()) return term();
  const text = asText();
  if (!send?.url) {
    const a = document.createElement('a');
    a.href = URL.createObjectURL(new Blob([text], { type: 'text/plain' }));
    a.download = `review-${R.board || 'board'}${R.revision ? `-${R.revision}` : ''}.txt`;
    a.click();
    $('sent').className = 'ok';
    $('sent').textContent = 'Saved: send the file to whoever asked for the review.';
    return;
  }
  const body = new URLSearchParams(new FormData($('sendform')));
  if (send.widget && !body.get('altcha')) {
    $('sent').className = 'err';
    $('sent').textContent = 'A moment: the page is checking that a person sends this. Try again in a few seconds.';
    $('captcha').querySelector('altcha-widget')?.verify?.();
    return;
  }
  body.set('board', R.board || R.title);
  body.set('revision', R.revision || '');
  body.set('review', R.id || '');
  if (R.candidate) { body.set('candidate', R.candidate.tag || ''); body.set('commit', R.candidate.commit || ''); }
  if (R.deadline) body.set('deadline', R.deadline);
  body.set('link', location.href.split('#')[0]);
  body.set('name', me?.name || $('who').value);
  if (mykey) body.set('key', mykey);
  body.set('email', $('email').value);
  body.set('answers', asText(false));
  // The same as data, for a service that files each issue on its own: only what was answered or remarked.
  const items = (R.questions || [])
    .map((q) => [q, answers[q.id] || {}])
    .filter(([, a]) => a.a || a.text?.trim() || a.refs?.length)
    .map(([q, a]) => ({ id: q.id, group: q.group || '', text: q.text, a: a.a || null, remark: (a.text || '').trim(), refs: a.refs || [] }));
  if ($('general').value.trim()) items.push({ id: '_general', group: 'Remarks', text: 'General remarks', a: null, remark: $('general').value.trim(), refs: [] });
  body.set('items', JSON.stringify(items));
  $('send').disabled = true;
  $('sent').className = '';
  $('sent').textContent = 'Sending…';
  try {
    const r = await fetch(send.url, { method: 'POST', headers: { Accept: 'application/json' }, body });
    const j = await r.json().catch(() => ({}));
    if (!r.ok || j.ok === false) throw new Error(j.virhe || j.error || `the server answered ${r.status}`);
    $('sent').className = 'ok';
    $('sent').textContent = `Sent${j.nro ? ` (no. ${j.nro})` : ''}. Thank you! You can still change answers and send again.`;
  } catch (e) {
    $('sent').className = 'err';
    $('sent').textContent = `Not sent: ${e.message}. Your answers are kept in this browser; try again, or save them as a file.`;
    const save = document.createElement('a');
    save.textContent = ' Save as a file';
    save.href = URL.createObjectURL(new Blob([text], { type: 'text/plain' }));
    save.download = `review-${R.board || 'board'}.txt`;
    $('sent').appendChild(save);
  } finally {
    $('send').disabled = false;
  }
});

// ---------------------------------------------------------------------------------------------
// Files: what the board is, and everything to take.

const size = (n) => (n > 1e6 ? `${(n / 1e6).toFixed(1)} MB` : n > 1e3 ? `${Math.round(n / 1e3)} kB` : `${n} B`);
function files() {
  const facts = Object.entries(R.facts || {}).map(([k, v]) => `<span>${esc(k)}</span><span>${esc(v)}</span>`).join('');
  const rows = (R.files || [])
    .map((f) => `<tr><td><a href="${esc(f.path)}" download>${esc(f.name)}</a>${f.gerber ? ` · <a data-g="${esc(f.path)}" href="#gerbers">view</a>` : ''}</td><td>${esc(f.what || '')}</td><td class="n">${size(f.size || 0)}</td></tr>`)
    .join('');
  $('files').innerHTML = `${facts ? `<h2>The board</h2><div class="facts">${facts}</div>` : ''}
    ${R.about ? `<h2>About it</h2><div class="about">${esc(R.about)}</div>` : ''}
    <h2>Files</h2><table><tr><th>File</th><th>What it is</th><th class="n">Size</th></tr>${rows}</table>
    <p class="count">Made with PCBCraft ${esc(R.pcbcraft || '')}${R.made ? ` on ${esc(new Date(R.made).toLocaleString())}` : ''}.</p>`;
  $('files').querySelectorAll('[data-g]').forEach((a) => a.addEventListener('click', (e) => { e.preventDefault(); gerbers(a.dataset.g); }));
}

// ---------------------------------------------------------------------------------------------
// Gerbers: read once, drawn as made or layer by layer.

let gv = null;
let measure = null;
async function gerbers(solo) {
  tab('gerbers');
  if (!gv) {
    const list = (R.files || []).filter((f) => f.gerber);
    if (!list.length) return void ($('gwrap').innerHTML = '<div class="empty">This review has no Gerber files.</div>');
    $('gstat').textContent = `Reading ${list.length} files…`;
    const layers = await Promise.all(
      list.map(async (f) => {
        const t = await (await fetch(f.path)).text();
        const data = /\.(drl|xln|exc)$/i.test(f.name) ? parseDrill(t) : parseGerber(t);
        const l = new Layer(f.name, data);
        l.path = f.path;
        return l;
      }),
    );
    const useful = layers.filter((l) => l.what.type !== 'other' || l.data.groups?.length);
    gv = new GerberView($('gcanvas'), { onPointer });
    gv.setLayers(useful);
    layerList();
    $('gstat').textContent = 'Scroll to zoom, drag to move, double-click for the whole board.';
  }
  if (solo) {
    gv.layers.forEach((l) => (l.on = l.path === solo || l.what.type === 'outline'));
    setMode('layers');
    layerList();
  }
}
const GROUPS = [['top', 'Top'], ['inner', 'Inner'], ['bottom', 'Bottom'], ['all', 'Board']];
function colourOf(l) {
  if (l.what.type === 'copper') {
    const cu = gv.layers.filter((x) => x.what.type === 'copper').sort((a, b) => (a.what.n || 0) - (b.what.n || 0));
    return LAYER_COLOURS.copper[cu.indexOf(l) % LAYER_COLOURS.copper.length];
  }
  return l.colour;
}
const KIND = { copper: 'copper', mask: 'solder mask', silk: 'print', paste: 'paste', outline: 'outline', drill: 'drill', other: 'other' };
function layerList() {
  const html = [];
  for (const [side, name] of GROUPS) {
    const ls = gv.layers.filter((l) => l.what.side === side);
    if (!ls.length) continue;
    html.push(`<div class="grp">${name}</div>`);
    for (const l of ls) {
      const i = gv.layers.indexOf(l);
      const what = l.what.type === 'drill' ? (l.what.plated ? 'plated holes' : 'unplated holes') : KIND[l.what.type];
      html.push(`<label title="${esc(l.name)}"><input type="checkbox" data-i="${i}" ${l.on ? 'checked' : ''}><span class="dot" style="background:${colourOf(l)}"></span>${esc(what)}${l.what.type === 'copper' && side === 'inner' ? ` ${l.what.n}` : ''}</label>`);
    }
  }
  $('glist').innerHTML = html.join('');
  $('glist').querySelectorAll('input').forEach((c) => c.addEventListener('change', () => { gv.layers[+c.dataset.i].on = c.checked; gv.draw(); }));
}
function setMode(m) {
  document.querySelectorAll('#gmode button').forEach((b) => b.classList.toggle('on', b.dataset.m === m));
  gv.set('mode', m);
}
document.querySelectorAll('#gmode button').forEach((b) => b.addEventListener('click', () => gv && setMode(b.dataset.m)));
$('gmask').addEventListener('change', (e) => gv?.set('mask', e.target.value));
$('gfinish').addEventListener('change', (e) => gv?.set('finish', e.target.value));
$('gfit').addEventListener('click', () => gv?.fit());
$('gmeasure').addEventListener('click', (e) => {
  measure = e.target.classList.toggle('on') ? [] : null;
  if (gv) { gv.ruler = null; gv.draw(); }
  $('gstat').textContent = measure ? 'Click the first point.' : 'Scroll to zoom, drag to move, double-click for the whole board.';
});
function onPointer(p, e, kind) {
  const at = `<b>${p.x.toFixed(3)}</b>, <b>${p.y.toFixed(3)}</b> mm`;
  if (measure && kind === 'click') {
    measure.push(p);
    if (measure.length > 2) measure = [p];
    gv.ruler = measure.length === 2 ? measure : null;
    gv.draw();
  }
  if (measure?.length === 1) {
    const a = measure[0];
    gv.ruler = [a, p];
    gv.draw();
    $('gstat').innerHTML = `${at} · distance <b>${Math.hypot(p.x - a.x, p.y - a.y).toFixed(3)}</b> mm (dx ${(p.x - a.x).toFixed(3)}, dy ${(p.y - a.y).toFixed(3)})`;
  } else if (measure?.length === 2) {
    const [a, b] = measure;
    $('gstat').innerHTML = `distance <b>${Math.hypot(b.x - a.x, b.y - a.y).toFixed(3)}</b> mm (dx ${(b.x - a.x).toFixed(3)}, dy ${(b.y - a.y).toFixed(3)}) · click to start again`;
  } else $('gstat').innerHTML = at;
}

// ---------------------------------------------------------------------------------------------

questions();
count();
term();
setInterval(term, 60e3);
// First the board and its schematic side by side when there are both and the room for them.
const first = location.hash.slice(1);
const wide = !matchMedia('(max-width: 820px)').matches;
tab(['board', 'schematic', 'both', 'gerbers', 'files'].includes(first) ? first : R.scene && R.schematic && wide ? 'both' : R.scene ? 'board' : 'files');
