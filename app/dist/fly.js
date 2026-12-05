// SPDX-License-Identifier: Apache-2.0
// Flying from one view to another instead of jumping: out far enough to see where one is going
// from where one is, across, and in again (J. J. van Wijk and W. A. A. Nuij, "Smooth and efficient
// zooming and panning", 2003). A view is the middle of what is seen (x, y) and how wide it is (w),
// in the drawing's own units. The way the eye is shown tells where the new place lies from the old.

const RHO = 1.42; // how much it rather zooms out than pans: √2 as in the paper

// The way from a to b: a function of 0…1 to a view, and its length (in widths seen, roughly).
export function flight(a, b) {
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  const u1 = Math.hypot(dx, dy);
  const w0 = Math.max(a.w, 1e-9);
  const w1 = Math.max(b.w, 1e-9);
  const r2 = RHO * RHO;
  // Hardly a move: zoom only.
  if (u1 < 1e-6 * Math.max(w0, w1)) {
    const k = Math.log(w1 / w0);
    return { length: Math.abs(k) / RHO, at: (t) => ({ x: a.x + dx * t, y: a.y + dy * t, w: w0 * Math.exp(k * t) }) };
  }
  const b0 = (w1 * w1 - w0 * w0 + r2 * r2 * u1 * u1) / (2 * w0 * r2 * u1);
  const b1 = (w1 * w1 - w0 * w0 - r2 * r2 * u1 * u1) / (2 * w1 * r2 * u1);
  const r0 = Math.log(-b0 + Math.sqrt(b0 * b0 + 1));
  const r1 = Math.log(-b1 + Math.sqrt(b1 * b1 + 1));
  const S = (r1 - r0) / RHO;
  return {
    length: S,
    at: (t) => {
      const s = t * S;
      const u = (w0 / r2) * (Math.cosh(r0) * Math.tanh(RHO * s + r0) - Math.sinh(r0));
      const w = (w0 * Math.cosh(r0)) / Math.cosh(RHO * s + r0);
      return { x: a.x + (dx * u) / u1, y: a.y + (dy * u) / u1, w };
    },
  };
}

const ease = (t) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);
const still = () => typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;

// Fly from a to b, calling `show` with each view on the way; the last call is b itself. Returns
// a function that stops the flight where it is (when the person takes over with the mouse).
export function fly(a, b, show, done) {
  const f = flight(a, b);
  if (still() || !Number.isFinite(f.length) || f.length < 0.02) {
    show(b);
    done?.();
    return () => {};
  }
  const ms = Math.min(1400, Math.max(280, 380 * f.length));
  const t0 = performance.now();
  let stopped = false;
  const step = (now) => {
    if (stopped) return;
    const t = Math.min(1, (now - t0) / ms);
    show(t < 1 ? f.at(ease(t)) : b);
    if (t < 1) requestAnimationFrame(step);
    else done?.();
  };
  requestAnimationFrame(step);
  return () => {
    stopped = true;
  };
}
