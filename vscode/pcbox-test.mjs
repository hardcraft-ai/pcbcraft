// SPDX-License-Identifier: Apache-2.0
// The box maker held against a board of its own: node pcbox-test.mjs (sh rakenna.sh ci runs it).
import assert from 'node:assert';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { make, manifold, screwHoles } from './pcbox.mjs';

// 60 x 40 mm: H1 and H2 of 3.2 mm in corners, H3 of 2.7 mm bare, H4 of 3.2 mm under a display that
// is turned 45 degrees, H5 of 3.2 mm inside the display's box but beside its body.
const hole = (ref, at, drill) => ({ ref, at, drill, plated: false, mounting: true });
const facts = {
  board: { size: [60, 40], thickness: 1.6, outline: [[0, 0], [60, 0], [60, 40], [0, 40]] },
  holes: [hole('H2', [56, 36], 3.2), hole('H1', [4, 4], 3.2), hole('H3', [56, 4], 2.7), hole('H4', [30, 20], 3.2), hole('H5', [22, 12], 3.2), { ref: 'J1', at: [30, 4], drill: 0.8, mounting: false }],
  parts: [
    { ref: 'DS1', kind: 'display', side: 'front', height: 8, z: [1.6, 9.6], x: [20, 40], y: [10, 30], corners: [[30, 10], [40, 20], [30, 30], [20, 20]] },
    { ref: 'H1', kind: 'hole', side: 'front', height: 0, z: [1.6, 1.6], x: [1, 7], y: [1, 7], corners: [[1, 1], [7, 1], [7, 7], [1, 7]] },
  ],
};
const used = (box) => screwHoles(box, facts).filter((h) => h.used).map((h) => h.ref).join(' ');
assert.equal(used({}), 'H1 H2 H5');
assert.equal(used({ screw: 'M2.5' }), 'H1 H2 H3 H5');
assert.equal(used({ screw_holes: ['H4', 'H3'] }), 'H3 H4', 'the choice goes before the rule');
assert.deepEqual(screwHoles({}, facts).filter((h) => !h.used).map((h) => `${h.ref} ${h.why}`), ['H3 a 2.7 mm hole', 'H4 under DS1']);

const here = path.dirname(fileURLToPath(import.meta.url));
const M = await manifold([here, path.join(here, 'media')]);
const all = make(M, {}, facts);
assert.equal(all.screws.count, 3);
assert.deepEqual(all.notes, []);
const two = make(M, { screw_holes: ['H1', 'H2'] }, facts);
assert.equal(two.screws.count, 2);
assert.ok(two.base.volume() < all.base.volume() && two.lid.volume() < all.lid.volume(), 'a post less in both');
const odd = make(M, { screw_holes: ['H1', 'H3', 'H9'] }, facts);
assert.ok(odd.notes.some((n) => n.startsWith('H9: no part')) && odd.notes.some((n) => n.startsWith('H3: an M3 screw needs')), odd.notes.join('\n'));
const none = make(M, { screw_holes: [] }, facts);
assert.ok(!none.screws && !none.notes.length, 'none chosen: a ledge, and nothing to tell');
const small = make(M, {}, { ...facts, holes: [hole('H3', [56, 4], 2.7)] });
assert.ok(!small.screws && small.notes[0].startsWith('no mounting hole takes an M3 screw (H3 a 2.7 mm hole)'), small.notes.join('\n'));
console.log('box        the screws go through the holes they fit, or those that are named');
