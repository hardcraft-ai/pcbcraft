// SPDX-License-Identifier: Apache-2.0
// A box for a board, made from a .pc_box file: a tray and a lid, as solids. The file says what was
// decided (walls, room, screws, openings by the parts they are for); what the board is comes from
// `pcbcraft enclosure BOARD --json`. The solids are made with Manifold (manifold-3d), whose results
// are always closed, so what is printed is what is seen.
//
// Everything is in the frame of `pcbcraft enclosure`: x to the right, y away from you, z up, 0,0,0
// the near left corner of the board's outline at its bottom face. Lengths in mm. Both parts are
// made where they are when the box is closed; the lid is printed the other way up.
//
// On its own, for a script or a test: node pcbox.mjs FILE.pc_box [OUT_FOLDER]

/// The screws that hold board, tray and lid together: from below through the tray and the board's
/// mounting hole into a post of the lid, thread-forming in plastic. Clearance and pilot holes,
/// head and its depth, the posts' diameter and how deep the thread goes into the lid's post.
export const SCREWS = {
  M2: { clear: 2.4, pilot: 1.7, head: 4.5, headDepth: 2.0, post: 5.5, bite: 6.0 },
  'M2.5': { clear: 2.9, pilot: 2.1, head: 5.5, headDepth: 2.2, post: 6.5, bite: 7.5 },
  M3: { clear: 3.4, pilot: 2.5, head: 6.5, headDepth: 2.5, post: 7.5, bite: 9.0 },
};

/// What a .pc_box leaves out.
export const DEFAULTS = {
  process: 'fdm',
  gap: 0.5, // between the board's edge and the wall
  wall: 2.8, // the lap joint halves it: each half must be a wall the printer makes
  floor: 2.0,
  top: 2.0,
  under: 3.0, // room under the board: pins and parts of the back, and a little more
  over: null, // room over the board's top face; null: the tallest part of the front and 1 mm
  fit: 0.25, // between printed parts that go together
  lap: 2.0, // how far the tray's inner rim stands up into the lid
  screw: 'M3', // or "none": the board lies on a ledge and the lid presses it down
  rest: 1.2, // without screws: how far under the board's edge the ledge reaches
  press: [], // without screws: where the lid presses the board, as [x, y]
  chamfer: 0.6, // the outer edges of the floor and of the lid's top
  margin: 0.5, // around a part in its opening
  openings: [],
};

const FACES = { left: [-1, 0], right: [1, 0], front: [0, -1], back: [0, 1] };
const SEGMENTS = 64;
const INTO = 0.4;

/// The box's numbers, the file's over the defaults, and the heights that follow from them.
export function measures(box, facts) {
  const m = { ...DEFAULTS, ...box };
  const t = facts.board.thickness;
  const tallest = Math.max(2.0, ...facts.parts.filter((p) => p.side === 'front').map((p) => p.z[1] - t));
  const over = m.over ?? Math.round((tallest + 1.0) * 10) / 10;
  const out = m.gap + m.wall;
  return {
    ...m,
    over,
    t,
    out,
    zFloor: -m.under,
    zBottom: -m.under - m.floor,
    zSplit: t, // the lid begins at the board's top face: the board drops into the tray
    zCeil: t + over,
    zTop: t + over + m.top,
    tongue: m.gap + (m.wall - m.fit) / 2,
    size: [facts.board.size[0] + 2 * out, facts.board.size[1] + 2 * out, m.under + m.floor + t + over + m.top],
  };
}

/// The openings with their places worked out: what is cut, from which part, and why. An opening
/// that cannot be made says so in `problem` and is left out.
export function openings(box, facts) {
  const m = measures(box, facts);
  const parts = new Map(facts.parts.map((p) => [p.ref, p]));
  return (m.openings || []).map((o, index) => {
    // One opening for several parts (connectors side by side): their outlines taken together.
    const refs = o.parts || (o.part ? [o.part] : []);
    const name = o.name || refs.join('+') || `opening ${index + 1}`;
    const missing = refs.filter((r) => !parts.has(r));
    if (missing.length) return { index, name, problem: `no part ${missing.join(', ')} on the board` };
    const p = refs.length ? together(refs.map((r) => parts.get(r))) : null;
    const through = o.through || (p && p.faces) || (p ? 'top' : null);
    if (!through) return { index, name, problem: 'says neither the part nor where it goes through (through)' };
    const shape = o.shape || 'rect';
    const margin = o.margin ?? m.margin;
    if (through === 'top' || through === 'bottom') {
      const z = through === 'top' ? [m.zCeil - 0.1, m.zTop + 0.1] : [m.zBottom - 0.1, m.zFloor + 0.1];
      let at, size;
      if (o.at) [at, size] = [o.at, o.size];
      else if (p) {
        at = [(p.x[0] + p.x[1]) / 2, (p.y[0] + p.y[1]) / 2];
        size = o.size ?? (shape === 'round' ? Math.min(p.x[1] - p.x[0], p.y[1] - p.y[0]) + 2 * margin : [p.x[1] - p.x[0] + 2 * margin, p.y[1] - p.y[0] + 2 * margin]);
      }
      if (!at || size == null) return { index, name, problem: 'a free opening needs at and size' };
      return { index, name, through, shape, at, size, z, parts: refs };
    }
    const n = FACES[through];
    if (!n) return { index, name, problem: `through "${through}": it is left, right, front, back, top or bottom` };
    // Along the wall and up: the part's body as the listing has it, or the size the file gives.
    let along, z, across, up;
    if (o.at) {
      [along, z] = o.at;
      if (shape === 'round') across = up = o.size;
      else [across, up] = o.size || [];
      if (across == null) return { index, name, problem: 'a free opening needs at and size' };
      z = [z - up / 2, z + up / 2];
    } else {
      along = n[0] ? (p.y[0] + p.y[1]) / 2 : (p.x[0] + p.x[1]) / 2;
      across = (o.across ?? (n[0] ? p.y[1] - p.y[0] : p.x[1] - p.x[0])) + 2 * margin;
      const bottom = p.side === 'back' ? p.z[0] : m.zSplit;
      const height = o.up ?? (p.side === 'back' ? -p.z[0] : p.z[1] - m.t);
      // A part of the front stands on the board's top face, one of the back hangs from the bottom.
      z = p.side === 'back' ? [bottom - margin, 0] : [bottom, bottom + height + margin];
      up = z[1] - z[0];
    }
    return { index, name, through, shape, along, across, z, plug: o.plug || 0, reach: p ? Math.max(p.reach, 0) : 0, parts: refs };
  });
}

/// Parts taken as one: the box round their outlines, the farthest reach, the side of the first.
function together(ps) {
  if (ps.length === 1) return ps[0];
  const span = (k) => [Math.min(...ps.map((p) => p[k][0])), Math.max(...ps.map((p) => p[k][1]))];
  return { ...ps[0], x: span('x'), y: span('y'), z: span('z'), reach: Math.max(...ps.map((p) => p.reach)) };
}

/// Openings the board asks for, to start a new box with: each connector at an edge through its
/// wall (connectors side by side, nearer than a wall to each other, through one opening), each
/// light and button through the lid over it, a display as a window. Every one says why, for the
/// person and their AI to keep, change or take out.
export function proposals(facts, box = {}) {
  const m = { ...DEFAULTS, ...box };
  const out = [];
  const edge = facts.parts.filter((p) => p.notable && p.side === 'front' && p.kind === 'connector' && p.faces && !p.upright);
  for (const face of Object.keys(FACES)) {
    const along = FACES[face][0] ? 'y' : 'x';
    const row = edge.filter((p) => p.faces === face).sort((a, b) => a[along][0] - b[along][0]);
    let group = [];
    const flush = () => {
      if (!group.length) return;
      const refs = group.map((p) => p.ref);
      out.push(refs.length === 1 ? { part: refs[0], through: face, why: `a connector at the ${face} edge` } : { parts: refs, through: face, why: `connectors side by side at the ${face} edge: one opening, no thin wall between` });
      group = [];
    };
    for (const p of row) {
      const last = group[group.length - 1];
      if (last && p[along][0] - last[along][1] - 2 * m.margin >= m.wall) flush();
      group.push(p);
    }
    flush();
  }
  for (const p of facts.parts) {
    if (!p.notable || p.side !== 'front') continue;
    if (p.kind === 'connector') continue;
    if (p.kind === 'led') out.push({ part: p.ref, through: 'top', shape: 'round', size: 2.0, why: 'a light: a hole over it' });
    else if (p.kind === 'switch') out.push({ part: p.ref, through: 'top', shape: 'round', size: 3.0, why: 'a button: a hole for a pin or a printed plunger' });
    else if (p.kind === 'display') out.push({ part: p.ref, through: 'top', why: 'a display: a window over it (its module may be larger than its header)' });
  }
  return out;
}

/// The tray and the lid as Manifold solids, with what was found on the way.
export function make(M, box, facts) {
  const { Manifold, CrossSection } = M;
  const m = measures(box, facts);
  const notes = [];
  const outline = CrossSection.ofPolygons([facts.board.outline]);
  const rings = new Map();
  const ring = (grow) => {
    if (!rings.has(grow)) rings.set(grow, grow ? outline.offset(grow, 'Round', 2, SEGMENTS) : outline);
    return rings.get(grow);
  };
  const slab = (grow, z0, z1) => Manifold.extrude(ring(grow), z1 - z0).translate([0, 0, z0]);
  const pillar = (at, dia, z0, z1) => Manifold.cylinder(z1 - z0, dia / 2, dia / 2, SEGMENTS).translate([at[0], at[1], z0]);
  const block = (x, y, z) => Manifold.cube([x[1] - x[0], y[1] - y[0], z[1] - z[0]]).translate([x[0], y[0], z[0]]);
  const [W, H] = facts.board.size;
  const convex = isConvex(facts.board.outline);
  const c = convex ? Math.min(m.chamfer, m.wall / 2, m.floor / 2, m.top / 2) : 0;
  if (m.chamfer && !convex) notes.push('the outline is not convex: the outer edges are left sharp');
  // A band of the outer shell whose edge is chamfered, at the floor (down) or at the top (up). It
  // reaches into the slab above or below it: solids that only touch would stay two in one file,
  // so every piece added to another goes into it a little (INTO).
  const band = (z, down) => {
    const thin = 0.01;
    const narrow = slab(m.out - c, down ? z : z - thin, down ? z + thin : z);
    const wide = down ? slab(m.out, z + c, z + c + INTO) : slab(m.out, z - c - INTO, z - c);
    return Manifold.hull([narrow, wide]);
  };

  // --- The tray
  let base = slab(m.out, m.zBottom + c, m.zSplit).add(slab(m.tongue, m.zSplit - INTO, m.zSplit + m.lap - m.fit));
  if (c) base = base.add(band(m.zBottom, true));
  base = base.subtract(slab(m.gap, m.zFloor, m.zSplit + m.lap));
  const mounting = facts.holes.filter((h) => h.mounting).map((h) => h.at);
  const screw = m.screw === 'none' ? null : SCREWS[m.screw];
  if (m.screw !== 'none' && !screw) notes.push(`no screw ${m.screw}: one of ${Object.keys(SCREWS).join(', ')} or none`);
  const screwed = screw && mounting.length;
  if (screwed) {
    for (const at of mounting) base = base.add(pillar(at, screw.post, m.zFloor - INTO, 0));
    for (const at of mounting) base = base.subtract(pillar(at, screw.clear, m.zBottom - 0.1, 0.1)).subtract(pillar(at, screw.head, m.zBottom - 0.1, m.zBottom + screw.headDepth));
  } else {
    // No screws: the board lies on a ledge all the way round. The check shows where a part or a
    // pin of the back is in its way.
    base = base.add(slab(m.gap + m.wall / 2, m.zFloor - INTO, 0).subtract(slab(-m.rest, m.zFloor - 1, 0.1)));
    if (screw && !mounting.length) notes.push('the board has no mounting holes: it lies on a ledge');
  }

  // --- The lid
  let lid = slab(m.out, m.zSplit, m.zTop - c);
  if (c) lid = lid.add(band(m.zTop, false));
  lid = lid.subtract(slab(m.tongue + m.fit, m.zSplit - 0.1, m.zSplit + m.lap)).subtract(slab(m.gap, m.zSplit + m.lap - 0.1, m.zCeil));
  let screwLength = null;
  if (screwed) {
    const bite = Math.min(screw.bite, m.zTop - m.zSplit - 0.8);
    for (const at of mounting) lid = lid.add(pillar(at, screw.post, m.zSplit + 0.1, m.zCeil + INTO));
    for (const at of mounting) lid = lid.subtract(pillar(at, screw.pilot, m.zSplit, m.zSplit + bite));
    const reach = m.zSplit + bite - (m.zBottom + screw.headDepth);
    screwLength = { most: Math.floor(reach - 0.5), least: Math.ceil(reach - bite + 4.5), count: mounting.length, kind: m.screw };
    if (bite < screw.bite) notes.push(`the lid is low: the screws bite ${bite.toFixed(1)} mm, not ${screw.bite}`);
  } else {
    for (const at of m.press || []) lid = lid.add(pillar(at, 3.0, m.zSplit + 0.1, m.zCeil + INTO));
  }

  // --- Openings: cut from both, so that an opening at the joint is open in both
  const made = openings(box, facts);
  for (const o of made) {
    if (o.problem) {
      notes.push(`${o.name}: ${o.problem}`);
      continue;
    }
    const cuts = [];
    if (o.through === 'top' || o.through === 'bottom') {
      if (o.shape === 'round') cuts.push(pillar(o.at, o.size, o.z[0], o.z[1]));
      else {
        const [w, h] = Array.isArray(o.size) ? o.size : [o.size, o.size];
        cuts.push(block([o.at[0] - w / 2, o.at[0] + w / 2], [o.at[1] - h / 2, o.at[1] + h / 2], o.z));
      }
    } else {
      const n = FACES[o.through];
      // From 1 mm inside the board's edge out through the wall.
      const wall = (half, z, start = -1.0) => {
        if (n[0]) return block(n[0] > 0 ? [W + start, W + m.out + 1] : [-m.out - 1, -start], [o.along - half, o.along + half], z);
        return block([o.along - half, o.along + half], n[1] > 0 ? [H + start, H + m.out + 1] : [-m.out - 1, -start], z);
      };
      if (o.shape === 'round') {
        const length = m.out + 2.0;
        const zMid = (o.z[0] + o.z[1]) / 2;
        let cyl = Manifold.cylinder(length, o.across / 2, o.across / 2, SEGMENTS);
        if (n[0]) cyl = cyl.rotate([0, 90 * n[0], 0]).translate([n[0] > 0 ? W - 1 : 1, o.along, zMid]);
        else cyl = cyl.rotate([-90 * n[1], 0, 0]).translate([o.along, n[1] > 0 ? H - 1 : 1, zMid]);
        cuts.push(cyl);
      } else {
        cuts.push(wall(o.across / 2, o.z));
        // A plug whose grip is larger than the connector: the opening wider outside its face.
        if (o.plug) cuts.push(wall(o.across / 2 + o.plug, [o.z[0] - o.plug, o.z[1] + o.plug], o.reach + 0.2));
      }
    }
    for (const cut of cuts) {
      base = base.subtract(cut);
      lid = lid.subtract(cut);
    }
  }
  // Openings that nearly meet leave crumbs of wall between them: a file is one part, so the
  // largest piece is kept and the crumbs are told.
  const whole = (solid, what) => {
    const pieces = solid.decompose();
    if (pieces.length < 2) return solid;
    pieces.sort((a, b) => b.volume() - a.volume());
    notes.push(`${pieces.length - 1} crumb${pieces.length > 2 ? 's' : ''} of the ${what} left out (${pieces.slice(1).reduce((s, p) => s + p.volume(), 0).toFixed(1)} mm³): openings nearly meet, make them one`);
    return pieces[0];
  };
  base = whole(base, 'tray');
  lid = whole(lid, 'lid');
  // Openings in the same wall closer than the wall is thick: what is left between them breaks.
  const placed = made.filter((o) => !o.problem && o.along != null).sort((a, b) => a.along - b.along);
  for (let i = 1; i < placed.length; i++) {
    const [a, b] = [placed[i - 1], placed[i]];
    if (a.through !== b.through || a.z[1] < b.z[0] || b.z[1] < a.z[0]) continue;
    const between = b.along - b.across / 2 - (a.along + a.across / 2);
    if (between < m.wall) notes.push(`${a.name} and ${b.name}: ${Math.max(between, 0).toFixed(1)} mm of wall between their openings, less than the wall (${m.wall}): make them one opening, or less margin`);
  }
  return { base, lid, measures: m, openings: made, notes, screws: screwLength };
}

function isConvex(points) {
  let sign = 0;
  for (let i = 0; i < points.length; i++) {
    const [a, b, c] = [points[i], points[(i + 1) % points.length], points[(i + 2) % points.length]];
    const cross = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
    if (Math.abs(cross) < 1e-9) continue;
    if (sign && Math.sign(cross) !== sign) return false;
    sign = Math.sign(cross);
  }
  return true;
}

/// A solid's triangles: positions and corners, for the view and for a file.
export function triangles(solid) {
  const mesh = solid.getMesh();
  const n = mesh.numProp;
  const pos = new Float32Array((mesh.vertProperties.length / n) * 3);
  for (let i = 0, j = 0; i < mesh.vertProperties.length; i += n, j += 3) {
    pos[j] = mesh.vertProperties[i];
    pos[j + 1] = mesh.vertProperties[i + 1];
    pos[j + 2] = mesh.vertProperties[i + 2];
  }
  return { pos, tri: Uint32Array.from(mesh.triVerts) };
}

/// A binary STL of triangles.
export function stl({ pos, tri }, name = 'pcbcraft box') {
  const count = tri.length / 3;
  const buf = Buffer.alloc(84 + 50 * count);
  buf.write(name.slice(0, 79), 0, 'ascii');
  buf.writeUInt32LE(count, 80);
  let o = 84;
  for (let t = 0; t < tri.length; t += 3) {
    const [a, b, c] = [tri[t] * 3, tri[t + 1] * 3, tri[t + 2] * 3];
    const u = [pos[b] - pos[a], pos[b + 1] - pos[a + 1], pos[b + 2] - pos[a + 2]];
    const v = [pos[c] - pos[a], pos[c + 1] - pos[a + 1], pos[c + 2] - pos[a + 2]];
    const nx = u[1] * v[2] - u[2] * v[1];
    const ny = u[2] * v[0] - u[0] * v[2];
    const nz = u[0] * v[1] - u[1] * v[0];
    const len = Math.hypot(nx, ny, nz) || 1;
    for (const x of [nx / len, ny / len, nz / len]) (buf.writeFloatLE(x, o), (o += 4));
    for (const k of [a, b, c]) for (let i = 0; i < 3; i++) (buf.writeFloatLE(pos[k + i], o), (o += 4));
    buf.writeUInt16LE(0, o);
    o += 2;
  }
  return buf;
}

/// Manifold, from beside the extension's page or from the extension's own node_modules.
export async function manifold(dirs) {
  const fs = await import('node:fs');
  const path = await import('node:path');
  const { pathToFileURL } = await import('node:url');
  const tries = dirs.flatMap((d) => [path.join(d, 'vendor', 'manifold', 'manifold.js'), path.join(d, 'node_modules', 'manifold-3d', 'manifold.js')]);
  const file = tries.find((f) => fs.existsSync(f));
  if (!file) throw new Error('manifold-3d was not found beside the extension');
  const Module = (await import(pathToFileURL(file).href)).default;
  const M = await Module();
  M.setup();
  return M;
}

// On its own: make the box of a .pc_box and write its two STL files.
if (process.argv[1] && import.meta.url === (await import('node:url')).pathToFileURL(process.argv[1]).href) {
  const fs = await import('node:fs');
  const path = await import('node:path');
  const cp = await import('node:child_process');
  const enclosure = (board) => JSON.parse(cp.execFileSync(process.env.PCBCRAFT || 'pcbcraft', ['enclosure', board, '--json'], { maxBuffer: 1 << 28 }).toString());
  let [file, outDir] = process.argv.slice(2);
  if (!file) {
    console.error('node pcbox.mjs FILE.pc_box [OUT_FOLDER]\nnode pcbox.mjs --new BOARD.kicad_pcb     a .pc_box beside the board, with the openings it asks for');
    process.exit(2);
  }
  if (file === '--new') {
    const board = outDir;
    file = board.replace(/\.kicad_pcb$/, '.pc_box');
    if (fs.existsSync(file)) {
      console.error(`${file} is there already`);
      process.exit(1);
    }
    const box = { board: path.basename(board), process: 'fdm', openings: proposals(enclosure(board)) };
    fs.writeFileSync(file, JSON.stringify(box, null, 2) + '\n');
    console.log(`${file}: ${box.openings.length} openings proposed`);
    process.exit(0);
  }
  const box = JSON.parse(fs.readFileSync(file, 'utf8'));
  const board = path.resolve(path.dirname(file), box.board);
  const facts = enclosure(board);
  const M = await manifold([path.dirname(new URL(import.meta.url).pathname), path.join(path.dirname(new URL(import.meta.url).pathname), 'media')]);
  const made = make(M, box, facts);
  const out = outDir || path.dirname(file);
  const stem = path.basename(file, '.pc_box');
  for (const [part, solid] of [['base', made.base], ['lid', made.lid]]) {
    const to = path.join(out, `${stem}-${part}.stl`);
    fs.writeFileSync(to, stl(triangles(solid), `${stem} ${part}`));
    console.log(`${to}: ${(solid.volume() / 1000).toFixed(1)} cm3, genus ${solid.genus()}`);
  }
  for (const n of made.notes) console.log(`note: ${n}`);
  if (made.screws) console.log(`screws: ${made.screws.count} × ${made.screws.kind}, ${made.screws.least} to ${made.screws.most} mm under the head`);
}
