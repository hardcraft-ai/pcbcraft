// SPDX-License-Identifier: Apache-2.0
// Finding things on the board as one types (Cmd-F): parts by their reference, value, part number
// or footprint, nets by their name. What is found lights up in both views while the words are
// typed, and the 3D view moves to it; Enter goes from one find to the next.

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

// Everything the words find, best first: { kind: 'part' | 'net', index, rank, name, about }.
export function search(board, words) {
  const q = words.trim().toLowerCase();
  if (!q || !board) return [];
  const out = [];
  board.parts.forEach((p, i) => {
    // The reference counts most; a value or part number is next, a footprint last.
    const r = [rank(p.ref, q), Math.max(rank(p.value, q), rank(p.mpn, q)) >= 0 ? 2 : -1, rank(p.footprint, q) >= 0 ? 3 : -1].filter((v) => v >= 0);
    if (r.length) out.push({ kind: 'part', index: i, rank: Math.min(...r), name: p.ref || `#${i}`, about: [p.value, p.mpn].filter(Boolean).join(' ') });
  });
  (board.nets || []).forEach((name, i) => {
    if (!name) return;
    const r = Math.min(...[rank(name, q), rank(name.replace(/^\//, ''), q)].map((v) => (v < 0 ? 9 : v)));
    if (r < 9) out.push({ kind: 'net', index: i, rank: r, name, about: 'net' });
  });
  return out.sort((a, b) => a.rank - b.rank || (a.kind === b.kind ? natural(a.name, b.name) : a.kind === 'part' ? -1 : 1));
}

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

  open() {
    this.ui.box.style.display = 'flex';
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

  light(list) {
    const parts = list.filter((f) => f.kind === 'part').map((f) => f.index);
    // A search for a common word finds half the nets: only the best few glow.
    const nets = list.filter((f) => f.kind === 'net').slice(0, 24).map((f) => f.index);
    this.view.setFound(parts, nets);
    this.flat.setFound(parts, nets);
  }

  update(move = true) {
    this.found = search(this.ui.board(), this.ui.input.value);
    this.at = -1;
    this.light(this.found);
    const parts = this.found.filter((f) => f.kind === 'part').length;
    const nets = this.found.length - parts;
    const words = [parts && `${parts} part${parts > 1 ? 's' : ''}`, nets && `${nets} net${nets > 1 ? 's' : ''}`].filter(Boolean).join(', ');
    this.ui.count.textContent = this.ui.input.value.trim() ? words || 'nothing' : '';
    this.ui.box.classList.toggle('none', !!this.ui.input.value.trim() && !this.found.length);
    clearTimeout(this.timer);
    if (!move || !this.found.length) return;
    // The view follows once the typing pauses, to the best of what is found.
    this.timer = setTimeout(() => {
      const best = this.found.filter((f) => f.rank === this.found[0].rank);
      this.zoom(best);
    }, 220);
  }

  zoom(list) {
    if (this.ui.flatShown()) return;
    const parts = list.filter((f) => f.kind === 'part').map((f) => f.index);
    const nets = new Set(list.filter((f) => f.kind === 'net').slice(0, 24).map((f) => f.index));
    const box = this.view.boxOf(parts, nets);
    if (box) this.view.zoomTo(box);
  }

  // Enter: to the next find, picked when it is a part; Shift-Enter back.
  step(by) {
    clearTimeout(this.timer);
    if (!this.found.length) return;
    const n = this.found.length;
    this.at = this.at < 0 ? (by > 0 ? 0 : n - 1) : (this.at + by + n) % n;
    const f = this.found[this.at];
    this.ui.count.textContent = `${this.at + 1} / ${n}`;
    if (f.kind === 'part') this.ui.pick(f.index);
    this.zoom([f]);
    this.ui.status(`<b>${f.name}</b>${f.about && f.kind === 'part' ? ` ${f.about}` : f.kind === 'net' ? ' (net)' : ''} · ${this.at + 1} of ${n}. <b>Enter</b> the next, <b>Shift-Enter</b> back, <b>Esc</b> closes.`);
  }
}
