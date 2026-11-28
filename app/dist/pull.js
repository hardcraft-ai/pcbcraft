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
