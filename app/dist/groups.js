// SPDX-License-Identifier: Apache-2.0
// What the schematic asks of placement, as the symbols' fields say it: a placement group
// (PCBCraft Group: the parts of one name are placed together) and an edge of the board (PCBCraft
// Edge: the part stands at it). One colour per group name, the same on the schematic and on the
// board, so that a group is found again from one to the other.

export const GROUP_FIELD = 'PCBCraft Group';
export const EDGE_FIELD = 'PCBCraft Edge';
// Out from the part, as the board is seen from its front (y down).
export const EDGE_DIR = { top: [0, -1], bottom: [0, 1], left: [-1, 0], right: [1, 0] };

// A field's value by its name, case aside; empty is none.
export const fieldOf = (fields, name) => (fields || []).find((f) => f[0].toLowerCase() === name.toLowerCase())?.[1]?.trim() || null;

// `none` is no group: the part is kept out of the groups a placer would make.
export const isNone = (g) => !!g && g.toLowerCase() === 'none';

// The hues of the groups: the names in order, each the golden angle on from the one before, so
// that groups side by side never look alike. The schematic and the board list the same names, so
// a group wears one colour on both. A name not listed falls back to a hue from its letters.
let order = [];
export function setGroupNames(names) {
  order = [...new Set(names)].filter((n) => n && !isNone(n)).sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
}
function hue(name) {
  const k = order.indexOf(name);
  if (k >= 0) return (25 + k * 137.508) % 360;
  let h = 2166136261;
  for (const c of name) h = Math.imul(h ^ c.codePointAt(0), 16777619);
  return (h >>> 0) % 360;
}

// A group's colour: darker on a light page, lighter on a dark one.
export const groupCss = (name, light = false, alpha = 1) => `hsla(${Math.round(hue(name))}, 78%, ${light ? 38 : 64}%, ${alpha})`;
// An edge the part stands at (or does not yet).
export const EDGE_MISS_CSS = (light = false) => (light ? '#be123c' : '#fb7185');
// Within so much of its edge a part stands at it, mm (as `pcbcraft groups` reads the board).
export const EDGE_NEAR = 2.5;

// A group is drawn as one region (a hull round its parts) when the hull holds none but its own: no
// other part inside it. A group spread over the board, or wound round other parts, is
// drawn as its parts tied to the anchor by lines, which show how far it is spread.
export function inside(pt, poly) {
  let c = false;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
    const [a, b] = [poly[i], poly[j]];
    if (a[1] > pt[1] !== b[1] > pt[1] && pt[0] < ((b[0] - a[0]) * (pt[1] - a[1])) / (b[1] - a[1]) + a[0]) c = !c;
  }
  return c;
}
// `others`: each other part as points spread over its body. One is inside when a fifth of it is.
export function compact(hullPts, others) {
  return hullPts.length >= 3 && !others.some((pts) => pts.filter((c) => inside(c, hullPts)).length >= pts.length / 5);
}

// The group's anchor among its parts, as the engine picks it (classes::field_groups): at an edge,
// then a connector, then the most pins.
const CONNECTOR = /^(J|P|CN|X|SW|S|TP|H|MH|BT|USB)\d/;
export function anchorOf(parts, members) {
  const rank = (p) => (p.edge ? 1e6 : 0) + (CONNECTOR.test(p.ref || '') ? 1e4 : 0) + (p.pads?.length || 0);
  return members.reduce((a, i) => (rank(parts[i]) > rank(parts[a]) ? i : a));
}

// How far a part's box lies from the side of the outline's box it is bound to, mm.
export function edgeGap(box, outline, edge) {
  const [x0, y0, x1, y1] = box;
  const [ox0, oy0, ox1, oy1] = outline;
  return { top: y0 - oy0, bottom: oy1 - y1, left: x0 - ox0, right: ox1 - x1 }[edge];
}
export const NONE_CSS = (light = false) => (light ? '#64748b' : '#94a3b8');
export const EDGE_CSS = (light = false) => (light ? '#0f766e' : '#5eead4');

// The convex hull of points [x, y], round the outside in order.
export function hull(points) {
  const p = [...points].sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  if (p.length < 3) return p;
  const cross = (o, a, b) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
  const half = (list) => {
    const h = [];
    for (const q of list) {
      while (h.length >= 2 && cross(h[h.length - 2], h[h.length - 1], q) <= 0) h.pop();
      h.push(q);
    }
    h.pop();
    return h;
  };
  return [...half(p), ...half([...p].reverse())];
}

// The board's parts by group: name → indices, `none` and parts without one left out.
export function groupsOf(parts) {
  const g = new Map();
  parts.forEach((p, i) => {
    if (!p.group || isNone(p.group)) return;
    if (!g.has(p.group)) g.set(p.group, []);
    g.get(p.group).push(i);
  });
  return g;
}

// What a tip says of a part's group and edge (from the board's part, or a symbol's fields).
export function placementLines(group, edge) {
  const out = [];
  if (group) out.push(isNone(group) ? '<i>placement</i> kept out of groups' : `<i>placement group</i> ${group}`);
  if (edge && EDGE_DIR[edge.toLowerCase()]) out.push(`<i>placed at</i> the ${edge.toLowerCase()} edge`);
  return out;
}

// A point of a part's own frame on the board, as the board views place a part.
export function partPoint(p, x, y) {
  const r = (p.rot * Math.PI) / 180;
  const [c, sn] = [Math.cos(r), Math.sin(r)];
  return [p.x + x * c + y * sn, p.y - x * sn + y * c];
}
export const partCorners = (p, m = 0) => {
  const [x0, y0, x1, y1] = p.body;
  return [[x0 - m, y0 - m], [x1 + m, y0 - m], [x1 + m, y1 + m], [x0 - m, y1 + m]].map(([x, y]) => partPoint(p, x, y));
};
export const partMiddle = (p) => partPoint(p, (p.body[0] + p.body[2]) / 2, (p.body[1] + p.body[3]) / 2);

// The groups of the board's parts as they stand now: name, members, anchor, the hull round them
// (grown 0.7 mm) and whether it is drawn as one region. Sets the colours' order too.
export function groupLayout(parts) {
  const all = groupsOf(parts);
  setGroupNames([...all.keys()]);
  const out = [];
  for (const [name, members] of all) {
    const h = hull(members.flatMap((i) => partCorners(parts[i], 0.7)));
    const mine = new Set(members);
    const others = [];
    parts.forEach((q, k) => {
      if (mine.has(k)) return;
      const [x0, y0, x1, y1] = q.body;
      const pts = [];
      for (let u = 0; u < 5; u++) for (let v = 0; v < 5; v++) pts.push(partPoint(q, x0 + ((x1 - x0) * (u + 0.5)) / 5, y0 + ((y1 - y0) * (v + 0.5)) / 5));
      others.push(pts);
    });
    out.push({ name, members, anchor: anchorOf(parts, members), hull: h, compact: compact(h, others) });
  }
  return out;
}

// The outline's box from the board's edge segments.
export function outlineBox(data) {
  const e = data.edges || [];
  if (!e.length) return data.bbox;
  const xs = e.flatMap((l) => [l[0], l[2]]);
  const ys = e.flatMap((l) => [l[1], l[3]]);
  return [Math.min(...xs), Math.min(...ys), Math.max(...xs), Math.max(...ys)];
}

// The arrow of a part bound to an edge: where it starts, its way out, and whether the part
// stands at that edge now. Null for a part bound to none.
export function edgeArrowOf(p, outline) {
  const dir = EDGE_DIR[p.edge];
  if (!dir) return null;
  const c = partCorners(p);
  const xs = c.map((q) => q[0]);
  const ys = c.map((q) => q[1]);
  const box = [Math.min(...xs), Math.min(...ys), Math.max(...xs), Math.max(...ys)];
  const [cx, cy] = [(box[0] + box[2]) / 2, (box[1] + box[3]) / 2];
  const from = [dir[0] ? (dir[0] < 0 ? box[0] : box[2]) + dir[0] * 0.4 : cx, dir[1] ? (dir[1] < 0 ? box[1] : box[3]) + dir[1] * 0.4 : cy];
  return { from, dir, at: edgeGap(box, outline, p.edge) <= EDGE_NEAR };
}
