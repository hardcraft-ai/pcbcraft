// SPDX-License-Identifier: Apache-2.0
// The copper poured on the board, for the 3D view and the panels. The board file holds the pour as
// it was when it was filled; copper laid since makes it untrue, and then only the outlines count.

const laid = new WeakMap(); // the tracks a board came with

export function came(data) {
  if (!laid.has(data)) laid.set(data, data.tracks);
}

// The pieces of a zone's pour on layer l, each a flat list x, y, x, y …; none: not filled.
export function filled(data, z, l) {
  if (laid.get(data) !== data.tracks) return [];
  return (z.fills || []).filter((f) => f[0] === l).map((f) => f[1]);
}

// Where vias and pins of its net meet the pour on layer l, [x, y, radius].
export function joined(data, z, l) {
  if (laid.get(data) !== data.tracks) return [];
  return (z.joins || []).filter((f) => f[0] === l).flatMap((f) => f[1]);
}

// The zones whose copper is not there to be seen, and why, in words; '' when all are filled.
export function unfilled(data) {
  const none = (data.pours || []).filter((z) => !(z.fills || []).length);
  if (!none.length) return '';
  const names = (list) => [...new Set(list.map((z) => z.name.split('/').pop()))].join(', ');
  const [old, never] = [none.filter((z) => z.stale), none.filter((z) => !z.stale)];
  return [never.length ? `not filled: ${names(never)}` : '', old.length ? `to be filled again: ${names(old)}` : ''].filter(Boolean).join('; ');
}
