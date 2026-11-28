// SPDX-License-Identifier: Apache-2.0
// What pulls a part while it is dragged: lines to where its nets go, and a map of the board
// that shows where the part would have shorter wiring (green) and where longer (red).

const rad = (d) => (d * Math.PI) / 180;

// A pad of a part on the board. KiCad's turn: positive angles go counter-clockwise on screen.
function abs(part, x, y) {
  const [c, s] = [Math.cos(rad(part.rot)), Math.sin(rad(part.rot))];
  return [part.x + x * c + y * s, part.y - x * s + y * c];
}

// The pins of the parts being moved and, per net, the pads they are wired to elsewhere. Nets
// with poured copper and nets all over the board say nothing about where a part belongs.
export function pullOf(data, moving) {
  const set = new Set(moving);
  const poured = new Set((data.pours || []).map((z) => z.net));
  const count = new Map();
  for (const part of data.parts) for (const d of part.pads) if (d[8]) count.set(d[8], (count.get(d[8]) || 0) + 1);
  const wanted = (net) => net && !poured.has(net) && count.get(net) <= 40;
  const pins = [];
  for (const k of moving) for (const d of data.parts[k].pads) if (wanted(d[8])) pins.push({ k, x: d[0], y: d[1], net: d[8] });
  const nets = new Set(pins.map((p) => p.net));
  const others = new Map();
  data.parts.forEach((part, i) => {
    if (set.has(i)) return;
    for (const d of part.pads) {
      if (!nets.has(d[8])) continue;
      if (!others.has(d[8])) others.set(d[8], []);
      others.get(d[8]).push(abs(part, d[0], d[1]));
    }
  });
  return { pins: pins.filter((p) => others.has(p.net)), others };
}

function nearest(q, list) {
  let best = null;
  let bd = Infinity;
  for (const o of list) {
    const d = (o[0] - q[0]) ** 2 + (o[1] - q[1]) ** 2;
    if (d < bd) {
      bd = d;
      best = o;
    }
  }
  return [best, Math.sqrt(bd)];
}

// One line per pin, to the nearest pad of its net, with the parts where they are now.
export function pullLines(pull, data) {
  return pull.pins.map((p) => {
    const q = abs(data.parts[p.k], p.x, p.y);
    const [o] = nearest(q, pull.others.get(p.net));
    return [q[0], q[1], o[0], o[1]];
  });
}

// The map: for every place on the board, how the wiring of the moved parts would change if the
// first of them were put there (the others keeping their places beside it). Returns a small
// picture to stretch over the board, green where shorter, red where longer, clear where the same.
export function pullHeat(pull, data, moving, cells = 64) {
  const [x0, y0, x1, y1] = data.bbox;
  const [w, h] = [x1 - x0, y1 - y0];
  if (!pull.pins.length || w <= 0 || h <= 0) return null;
  const nx = cells;
  const ny = Math.max(8, Math.round((cells * h) / w));
  const lead = data.parts[moving[0]];
  const pins = pull.pins.map((p) => ({ q: abs(data.parts[p.k], p.x, p.y), list: pull.others.get(p.net) }));
  const total = (tx, ty) => pins.reduce((sum, p) => sum + nearest([p.q[0] + tx, p.q[1] + ty], p.list)[1], 0);
  const now = total(0, 0);
  const delta = new Float32Array(nx * ny);
  let most = 1e-6;
  for (let iy = 0; iy < ny; iy++) {
    for (let ix = 0; ix < nx; ix++) {
      const d = total(x0 + ((ix + 0.5) * w) / nx - lead.x, y0 + ((iy + 0.5) * h) / ny - lead.y) - now;
      delta[iy * nx + ix] = d;
      most = Math.max(most, Math.abs(d));
    }
  }
  const canvas = document.createElement('canvas');
  canvas.width = nx;
  canvas.height = ny;
  const g = canvas.getContext('2d');
  const img = g.createImageData(nx, ny);
  for (let i = 0; i < nx * ny; i++) {
    const a = Math.min(1, Math.abs(delta[i]) / most) ** 0.6;
    const [r, gr, b] = delta[i] < 0 ? [40, 210, 95] : [235, 60, 50];
    img.data.set([r, gr, b, Math.round(170 * a)], i * 4);
  }
  g.putImageData(img, 0, 0);
  return canvas;
}

// The middle of a part's outline on the board: what parts are lined up by.
function middle(part) {
  const [x0, y0, x1, y1] = part.body;
  return abs(part, (x0 + x1) / 2, (y0 + y1) / 2);
}

// The parts a part in hand could line up with: those staying put on its side of the board.
export function guidesOf(data, moving) {
  const set = new Set(moving);
  const lead = data.parts[moving[0]];
  const [bx0, by0, bx1, by1] = data.bbox;
  const board = (bx1 - bx0) * (by1 - by0);
  const list = [];
  data.parts.forEach((part, i) => {
    const [x0, y0, x1, y1] = part.body;
    if (set.has(i) || part.back !== lead.back || (x1 - x0) * (y1 - y0) > 0.5 * board) return;
    const m = middle(part);
    list.push({ x: m[0], y: m[1] });
  });
  return list;
}

// Where the part in hand would fall into line with a neighbour. `dx`, `dy`: how far to shift it
// so that its middle lies on a neighbour's middle line (zero when none is within `grab`).
// `lines`: the lines to draw, [x1, y1, x2, y2, on]: every line of a neighbour that passes close
// by, and `on` for the ones the part now sits on.
export function snapTo(guides, data, moving, reach = 16, grab = 0.7, show = 3) {
  const m = middle(data.parts[moving[0]]);
  let bx = null;
  let by = null;
  for (const g of guides) {
    const [ax, ay] = [Math.abs(g.x - m[0]), Math.abs(g.y - m[1])];
    if (ay <= reach && ax < grab && (!bx || ax < Math.abs(bx.x - m[0]))) bx = g;
    if (ax <= reach && ay < grab && (!by || ay < Math.abs(by.y - m[1]))) by = g;
  }
  const dx = bx ? bx.x - m[0] : 0;
  const dy = by ? by.y - m[1] : 0;
  const [cx, cy] = [m[0] + dx, m[1] + dy];
  const lines = [];
  const seen = new Set();
  for (const g of guides) {
    const [ax, ay] = [Math.abs(g.x - cx), Math.abs(g.y - cy)];
    if (ay <= reach && ax < show) {
      const key = `x${g.x.toFixed(2)}`;
      const on = ax < 1e-6;
      if (!seen.has(key) || on) lines.push([g.x, Math.min(g.y, cy) - 1.5, g.x, Math.max(g.y, cy) + 1.5, on]);
      seen.add(key);
    }
    if (ax <= reach && ay < show) {
      const key = `y${g.y.toFixed(2)}`;
      const on = ay < 1e-6;
      if (!seen.has(key) || on) lines.push([Math.min(g.x, cx) - 1.5, g.y, Math.max(g.x, cx) + 1.5, g.y, on]);
      seen.add(key);
    }
  }
  return { dx, dy, lines, on: (bx ? 1 : 0) + (by ? 2 : 0) };
}
