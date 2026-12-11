// SPDX-License-Identifier: Apache-2.0
// The assembly variants of a board as a table: a part a row, a variant a column, ticked where the
// part is fitted. A tick, a value, a new name: each goes to `pcbcraft variant` and the table is read again.
(() => {
  const vscode = acquireVsCodeApi();
  const $ = (id) => document.getElementById(id);
  const esc = (s) => String(s ?? '').replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
  let data = null;
  let q = '';

  $('q').addEventListener('input', (e) => {
    q = e.target.value.trim().toLowerCase();
    draw();
  });
  $('add').addEventListener('click', () => vscode.postMessage({ add: true }));

  window.addEventListener('message', (e) => {
    const m = e.data;
    if (m.busy !== undefined) $('busy').textContent = m.busy;
    if (m.error) {
      $('busy').textContent = '';
      $('table').innerHTML = `<div class="empty">${esc(m.error)}</div>`;
    }
    if (m.data) {
      data = m.data;
      $('busy').textContent = '';
      draw();
    }
  });

  function label(n) {
    return n === '' ? 'default' : n;
  }

  function draw() {
    const vs = data.variants;
    const cuts = data.cuts || [];
    $('cuts').innerHTML = cuts
      .map((c) => `<div class="warn-t">⚠ ${esc(c.text)}</div>`)
      .join('');
    $('summary').innerHTML = vs.map((v) => `<span class="tag info">${esc(label(v.name))} ${v.fitted} fitted</span>`).join('') +
      (vs.length < 2 ? ' <span class="muted">One build only: add a variant to say which parts another build leaves out.</span>' : '');
    const rows = data.parts.filter((p) => !q || [p.ref, p.value, p.footprint].some((s) => s.toLowerCase().includes(q)));
    const head = vs
      .map((v) => {
        const acts = v.name === '' ? '<span class="muted">the board</span>' : `<a data-rename="${esc(v.name)}" title="Rename">✎</a><a data-remove="${esc(v.name)}" title="Take away">✕</a>`;
        return `<th class="tick">${esc(label(v.name))}<span class="acts">${acts}</span></th>`;
      })
      .join('');
    const body = rows
      .map((p) => {
        const cells = vs
          .map((v) => {
            const on = p.fitted[v.name];
            const val = p.values[v.name];
            const tip = v.name === '' ? 'Fitted on the board itself (KiCad: Do not populate)' : `Fitted in ${v.name}`;
            return `<td class="tick"><input type="checkbox" title="${esc(tip)}" data-ref="${esc(p.ref)}" data-v="${esc(v.name)}"${on ? ' checked' : ''}>` +
              (v.name === '' ? '' : `<span class="val${val ? '' : ' none'}" data-ref="${esc(p.ref)}" data-v="${esc(v.name)}" data-was="${esc(val || p.value)}" title="Value in ${esc(v.name)}">${esc(val || 'value…')}</span>`) +
              '</td>';
          })
          .join('');
        return `<tr class="${p.fitted[''] ? '' : 'out'}"><td class="ref mono">${esc(p.ref)}</td><td>${esc(p.value)}</td><td class="muted clip">${esc(p.footprint)}</td>${cells}</tr>`;
      })
      .join('');
    $('table').innerHTML = rows.length
      ? `<table><thead><tr><th>Ref</th><th>Value</th><th>Footprint</th>${head}</tr></thead><tbody>${body}</tbody></table>`
      : '<div class="empty">No parts.</div>';
  }

  $('table').addEventListener('click', (e) => {
    const t = e.target;
    if (t.matches('input[type=checkbox]')) {
      $('busy').textContent = 'writing…';
      vscode.postMessage({ set: { ref: t.dataset.ref, variant: t.dataset.v, fit: t.checked } });
    } else if (t.dataset.rename) vscode.postMessage({ rename: t.dataset.rename });
    else if (t.dataset.remove) vscode.postMessage({ remove: t.dataset.remove });
    else if (t.classList.contains('val')) vscode.postMessage({ value: { ref: t.dataset.ref, variant: t.dataset.v, was: t.dataset.was } });
  });

  vscode.postMessage({ ready: true });
})();
