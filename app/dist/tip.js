// SPDX-License-Identifier: Apache-2.0
// The small box beside the pointer that tells what is under it, the same in the schematic and on
// the board: the reference and value, the package as the footprint's name says it (chip sizes in
// inches, engine/src/package.rs), the footprint's own name only when the package could not be told
// from it for sure, a few fields. The less there is to read, the sooner a fault stands out.

import { placementLines, fieldOf, GROUP_FIELD, EDGE_FIELD } from './groups.js';
const esc = (s) => String(s ?? '').replace(/[<&>]/g, (c) => ({ '<': '&lt;', '&': '&amp;', '>': '&gt;' })[c]);

// The package line: `0603  chip 1.6 × 0.8 mm (1608 metric)`; a `?` when the name could be read
// two ways.
export function packageLine(pkg) {
  if (!pkg) return '';
  return `${esc(pkg.name)}${pkg.sure ? '' : '?'}${pkg.about ? ` <i>${esc(pkg.about)}</i>` : ''}`;
}

// A part: { ref, value, footprint, package, fields: [[name, value]…], dnp, more: [html…] }.
export function partTip(p) {
  const lines = [`<b>${esc(p.ref)}</b> ${esc(p.value)}`];
  const pkg = packageLine(p.package);
  if (pkg) lines.push(pkg);
  if (!p.package?.sure) lines.push(`<i>${esc(p.footprint || 'no footprint')}</i>`);
  for (const [k, v] of (p.fields || []).filter(([k]) => !/^(Datasheet|Description|ki_|Sim\.|PCBCraft (Group|Edge)$)/.test(k)).slice(0, 4)) lines.push(`<i>${esc(k)}</i> ${esc(v)}`);
  lines.push(...placementLines(esc(p.group || fieldOf(p.fields, GROUP_FIELD) || ''), p.edge || fieldOf(p.fields, EDGE_FIELD)));
  for (const m of p.more || []) lines.push(m);
  if (p.dnp) lines.push('<b>not fitted</b>');
  return lines.join('<br>');
}

// Shown at the pointer, kept inside the window.
export function placeTip(el, html, e) {
  if (!html) return void (el.style.display = 'none');
  el.innerHTML = html;
  el.style.display = 'block';
  const w = el.offsetWidth;
  const h = el.offsetHeight;
  const x = e.clientX + 14 + w > innerWidth ? e.clientX - 14 - w : e.clientX + 14;
  const y = e.clientY + 14 + h > innerHeight ? e.clientY - 14 - h : e.clientY + 14;
  el.style.left = `${Math.max(2, x)}px`;
  el.style.top = `${Math.max(2, y)}px`;
}
