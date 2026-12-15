// SPDX-License-Identifier: Apache-2.0
// How a picked part is marked, the same on the board (3D and 2D) and on the schematic: a red
// dashed frame with round corners a little outside it, and the inside a shade darker. Red is
// used for nothing else, so the pick stands out wherever it is.

export const PICK = '#ff3344';
export const PICK_HEX = 0xff3344;
export const PICK_SHADE = 'rgba(0, 0, 0, 0.26)';
// In mm: the frame's distance out from the part, its line, its dashes, its corner.
export const PICK_GROW = 0.45;
export const PICK_LINE = 0.18;
export const PICK_DASH = [0.7, 0.45];
export const PICK_ROUND = 0.6;

// A locked part: the same idea in blue, closer to the part and finer, so that a part both locked
// and picked shows both frames; nothing is shaded or tinted.
export const LOCK = '#4da6ff';
export const LOCK_HEX = 0x4da6ff;
export const LOCK_GROW = 0.14;
export const LOCK_LINE = 0.13;
export const LOCK_DASH = [0.5, 0.35];
export const LOCK_ROUND = 0.35;

// A closed path with round corners through four corners in order (a turned rectangle too).
export function roundPath(g, corners, r) {
  const n = corners.length;
  const mid = (a, b) => [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
  const start = mid(corners[n - 1], corners[0]);
  g.beginPath();
  g.moveTo(start[0], start[1]);
  for (let i = 0; i < n; i++) {
    const c = corners[i];
    const next = corners[(i + 1) % n];
    const len = Math.min(Math.hypot(next[0] - c[0], next[1] - c[1]), Math.hypot(corners[(i + n - 1) % n][0] - c[0], corners[(i + n - 1) % n][1] - c[1]));
    g.arcTo(c[0], c[1], next[0], next[1], Math.min(r, len / 2));
  }
  g.closePath();
}
