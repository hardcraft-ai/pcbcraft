// SPDX-License-Identifier: Apache-2.0
// Finding things on the board as one types (Cmd-F). What is found lights up in both views while
// the words are typed, and the 3D view moves to it; Enter goes from one find to the next.
//
//   R5, 10k, 0402, STM32   parts by reference, value, part number or footprint
//   gnd, /LED              nets by name
//   U1.12, U1.PA5          a pin, by its pad or by what the schematic calls it, and its net
//   >LED1                  what a part is wired to: from each pin along the net, through parts of
//                          two pins in series, to the pins at the far end (what drives an LED);
//                          the same as `pcbcraft follow`

// References in the order a person counts them: R2 before R10.
const natural = (a, b) => a.localeCompare(b, undefined, { numeric: true, sensitivity: 'base' });

// How well a text answers the words: 0 the same, 1 begins with them, 2 has them, -1 not at all.
function rank(text, q) {
  const t = (text || '').toLowerCase();
  if (!t) return -1;
  if (t === q) return 0;
  if (t.startsWith(q)) return 1;
  return t.includes(q) ? 2 : -1;
}

// The nets where following stops: supplies and grounds. The engine says which (follow.rs); a board
// from before it said is judged by the names and the crowd of pads.
function supplies(board) {
  if (board.supplies) return new Set(board.supplies);
  const count = new Map();
  for (const p of board.parts) for (const d of p.pads) count.set(d[8], (count.get(d[8]) || 0) + 1);
  const s = new Set([0]);
  board.nets.forEach((name, n) => {
    const t = (name || '').split('/').pop().toUpperCase();
    if (/^GND|^[+-]\d|VCC|VDD|VSS|VBAT|VBUS|VIN|3V3|5V/.test(t) || (count.get(n) || 0) > 12) s.add(n);
  });
  return s;
}

// The pads of a part that carry a net, each pad name once: { pad, net, func }.
function wired(part, nets) {
  const out = [];
  part.pads.forEach((d, i) => {
    const pad = part.pins?.[i] ?? String(i + 1);
    // KiCad names a pin left open `unconnected-(…)`: a net of one pad, no wire.
    if (d[8] && !(nets[d[8]] || '').startsWith('unconnected-') && !out.some((o) => o.pad === pad)) out.push({ pad, net: d[8], func: part.funcs?.[i] || '' });
  });
  return out;
}

// Every way out from part k: { from, nets, through, end: { pin } | { supply } | { open } | { far } }.
export function follow(board, k) {
  const sup = supplies(board);
  const wires = board.parts.map((p) => wired(p, board.nets));
  const ways = [];
  const walk = (from, nets, seen) => {
    const net = nets[nets.length - 1];
    const through = seen.slice(1);
    let any = false;
    board.parts.forEach((part, q) => {
      if (seen.includes(q)) return;
      const pins = wires[q];
      for (const pin of pins.filter((p) => p.net === net)) {
        any = true;
        if (pins.length === 2 && part.pads.length <= 3) {
          // In series: on to its other side.
          const other = pins.find((p) => p.pad !== pin.pad).net;
          if (other === net) continue;
          if (sup.has(other)) ways.push({ from, nets: [...nets, other], through: [...through, q], end: { supply: other } });
          else if (through.length + 1 >= 4) ways.push({ from, nets, through: [...through, q], end: { far: true } });
          else walk(from, [...nets, other], [...seen, q]);
        } else ways.push({ from, nets, through, end: { pin: { part: q, ...pin } } });
      }
    });
    if (!any) ways.push({ from, nets, through, end: { open: true } });
  };
  for (const pin of wires[k] || []) {
    const from = { part: k, ...pin };
    if (sup.has(pin.net)) ways.push({ from, nets: [pin.net], through: [], end: { supply: pin.net } });
    else walk(from, [pin.net], [k]);
  }
  return ways;
}

const pinText = (board, p) => `${board.parts[p.part].ref}.${p.pad}${p.func && p.func !== p.pad ? ` ${p.func}` : ''}`;

// A way as a line, as `pcbcraft follow` writes it.
export function wayText(board, w) {
  const toSupply = w.end.supply != null;
  let s = pinText(board, w.from);
  for (let i = 0; i < Math.max(w.nets.length, w.through.length); i++) {
    if (i < w.nets.length && !(toSupply && i === w.nets.length - 1)) s += ` → ${board.nets[w.nets[i]]}`;
    if (i < w.through.length) s += ` → ${board.parts[w.through[i]].ref}`;
  }
  if (w.end.pin) s += ` → ${pinText(board, w.end.pin)}`;
  else if (toSupply) s += ` → ${board.nets[w.end.supply]} (supply)`;
  else if (w.end.open) s += ' (nothing more on it)';
  else s += ' … (further than followed)';
  return s;
}

// Everything the words find, best first. Each find is { name, about, rank, parts, nets, pick }:
// the parts and nets it lights, and the part picked when Enter comes to it.
export function search(board, words) {
  const q = words.trim().toLowerCase();
  if (!q || !board) return [];
  const byRef = (r) => board.parts.findIndex((p) => (p.ref || '').toLowerCase() === r);
  const sup = () => supplies(board);

  // >REF: what the part is wired to. The ways that end on a pin of a larger part come first: that
  // is what drives it.
  if (q.startsWith('>')) {
    const k = byRef(q.slice(1).trim());
    if (k < 0) return [];
    const ways = follow(board, k);
    const order = (w) => (w.end.pin ? 0 : w.end.far ? 1 : w.end.open ? 2 : 3);
    return ways
      .sort((a, b) => order(a) - order(b))
      .map((w) => {
        const s = sup();
        const parts = [k, ...w.through, ...(w.end.pin ? [w.end.pin.part] : [])];
        return { name: wayText(board, w), about: '', rank: order(w), parts, nets: w.nets.filter((n) => !s.has(n)), pick: w.end.pin ? w.end.pin.part : undefined, way: true };
      });
  }

  // REF.PIN: a pin by its pad's name or what the schematic calls it.
  const pin = q.match(/^([a-z]+\d+)[.:](.+)$/);
  if (pin) {
    const k = byRef(pin[1]);
    if (k < 0) return [];
    const p = board.parts[k];
    const out = [];
    p.pads.forEach((d, i) => {
      const name = p.pins?.[i] ?? String(i + 1);
      const func = p.funcs?.[i] || '';
      const r = Math.min(...[rank(name, pin[2]), rank(func, pin[2])].map((v) => (v < 0 ? 9 : v)));
      if (r < 9 && !out.some((o) => o.pad === name)) out.push({ pad: name, rank: r, name: `${p.ref}.${name}${func && func !== name ? ` ${func}` : ''}`, about: board.nets[d[8]] || 'not connected', parts: [k], nets: d[8] ? [d[8]] : [], pick: k });
    });
    return out.sort((a, b) => a.rank - b.rank || natural(a.pad, b.pad));
  }

  const out = [];
  board.parts.forEach((p, i) => {
    // The reference counts most; a value or part number is next, a footprint last.
    const r = [rank(p.ref, q), Math.max(rank(p.value, q), rank(p.mpn, q)) >= 0 ? 2 : -1, rank(p.footprint, q) >= 0 ? 3 : -1].filter((v) => v >= 0);
    if (r.length) out.push({ name: p.ref || `#${i}`, about: [p.value, p.mpn].filter(Boolean).join(' '), rank: Math.min(...r), parts: [i], nets: [], pick: i });
  });
  (board.nets || []).forEach((name, i) => {
    if (!name) return;
    const r = Math.min(...[rank(name, q), rank(name.replace(/^\//, ''), q)].map((v) => (v < 0 ? 9 : v)));
    if (r < 9) out.push({ name, about: '(net)', rank: r, parts: [], nets: [i], net: true });
  });
  return out.sort((a, b) => a.rank - b.rank || (!!a.net === !!b.net ? natural(a.name, b.name) : a.net ? 1 : -1));
}

const esc = (s) => String(s).replace(/[<&]/g, (c) => (c === '<' ? '&lt;' : '&amp;'));

export class Finder {
  // view: the 3D view, flat: the 2D panels, ui: { box, input, count, board(), status(html), flatShown(), pick(index) }.
  constructor(view, flat, ui) {
    Object.assign(this, { view, flat, ui });
    this.found = [];
    this.at = -1;
    this.timer = 0;
    ui.input.addEventListener('input', () => this.update());
    ui.input.addEventListener('keydown', (e) => {
      e.stopPropagation();
      if (e.key === 'Escape') {
        e.preventDefault();
        this.close();
      } else if (e.key === 'Enter') {
        e.preventDefault();
        this.step(e.shiftKey ? -1 : 1);
      } else if ((e.metaKey || e.ctrlKey) && (e.key === 'f' || e.key === 'F')) {
        e.preventDefault();
        ui.input.select();
      }
    });
  }

  get shown() {
    return this.ui.box.style.display !== 'none';
  }

  open(words) {
    this.ui.box.style.display = 'flex';
    if (words != null) this.ui.input.value = words;
    this.ui.input.focus();
    this.ui.input.select();
    if (this.ui.input.value) this.update();
  }

  close() {
    this.ui.box.style.display = 'none';
    clearTimeout(this.timer);
    this.found = [];
    this.at = -1;
    this.light([]);
    this.ui.input.blur();
  }

  // The board changed under the search (a new scene): find again, without moving the view.
  refresh() {
    if (this.shown && this.ui.input.value.trim()) this.update(false);
  }

  // Light parts and nets, gathered from the finds. A search for a common word finds half the
  // nets: only the first few glow.
  light(list) {
    const parts = new Set(list.flatMap((f) => f.parts));
    const nets = new Set(list.flatMap((f) => f.nets).slice(0, 24));
    this.view.setFound(parts, nets);
    this.flat.setFound(parts, nets);
  }

  // Light what is named from outside (the AI's `pcbcraft highlight`), and look at it.
  show(parts, nets) {
    this.view.setFound(parts, nets);
    this.flat.setFound(parts, nets);
    this.zoom([{ parts: [...parts], nets: [...nets] }]);
  }

  update(move = true) {
    const words = this.ui.input.value.trim();
    this.found = search(this.ui.board(), words);
    this.at = -1;
    this.light(this.found);
    const ways = this.found.filter((f) => f.way).length;
    const parts = this.found.filter((f) => !f.net && !f.way).length;
    const nets = this.found.filter((f) => f.net).length;
    const told = ways
      ? `${ways} way${ways > 1 ? 's' : ''}`
      : [parts && `${parts} ${words.match(/^[a-z]+\d+[.:]/i) ? 'pin' : 'part'}${parts > 1 ? 's' : ''}`, nets && `${nets} net${nets > 1 ? 's' : ''}`].filter(Boolean).join(', ');
    this.ui.count.textContent = words ? told || 'nothing' : '';
    this.ui.box.classList.toggle('none', !!words && !this.found.length);
    if (ways) this.ui.status(this.found.slice(0, 6).map((f) => esc(f.name)).join('<br>') + (ways > 6 ? `<br>… ${ways - 6} more: <b>Enter</b> steps through them` : ''));
    clearTimeout(this.timer);
    if (!move || !this.found.length) return;
    // The view follows once the typing pauses, to the best of what is found.
    this.timer = setTimeout(() => this.zoom(ways ? this.found : this.found.filter((f) => f.rank === this.found[0].rank)), 220);
  }

  zoom(list) {
    const parts = list.flatMap((f) => f.parts);
    const nets = new Set(list.flatMap((f) => f.nets).slice(0, 24));
    const box = this.view.boxOf(parts, nets);
    if (!box) return;
    if (this.ui.flatShown()) this.flat.zoomTo(box);
    else this.view.zoomTo(box);
  }

  // Enter: to the next find, its part picked; Shift-Enter back.
  step(by) {
    clearTimeout(this.timer);
    if (!this.found.length) return;
    const n = this.found.length;
    this.at = this.at < 0 ? (by > 0 ? 0 : n - 1) : (this.at + by + n) % n;
    const f = this.found[this.at];
    this.ui.count.textContent = `${this.at + 1} / ${n}`;
    if (f.pick != null) this.ui.pick(f.pick);
    this.zoom([f]);
    this.ui.status(`<b>${esc(f.name)}</b>${f.about ? ` ${esc(f.about)}` : ''} · ${this.at + 1} of ${n}. <b>Enter</b> the next, <b>Shift-Enter</b> back, <b>Esc</b> closes.`);
  }
}
