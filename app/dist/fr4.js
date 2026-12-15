// SPDX-License-Identifier: Apache-2.0
// The board's glass fibre, worked out on the GPU for every point: plies of plain weave in resin,
// one solid pattern in the board's own millimetres. The faces show the outermost ply faintly
// through the solder mask; an edge shows whatever of the plies the cutter went through, at any
// angle. No picture is loaded, and nothing repeats: each yarn and each ply is a little different.
//
// The cloth is style 7628, the usual one: 44 by 31 yarns to the inch, 0.2 mm a
// ply, so eight of them in a 1.6 mm board and five in a 1.0 mm one.

const GLSL = /* glsl */ `
varying vec3 vFr4;
varying vec3 vFr4Side;
const vec2 FR4_PITCH = vec2(25.4 / 44.0, 25.4 / 31.0); // mm from yarn to yarn, along x and along z
uniform float uFr4Thick; // the board, mm
uniform float uFr4Plies; // sheets of cloth in it
const float FR4_PI = 3.14159265;

float fr4Hash(vec2 p) {
  vec3 q = fract(vec3(p.xyx) * vec3(0.1031, 0.1030, 0.0973));
  q += dot(q, q.yzx + 33.33);
  return fract((q.x + q.y) * q.z);
}
float fr4Noise(vec2 p) {
  vec2 i = floor(p), f = fract(p);
  f = f * f * (3.0 - 2.0 * f);
  return mix(mix(fr4Hash(i), fr4Hash(i + vec2(1.0, 0.0)), f.x), mix(fr4Hash(i + vec2(0.0, 1.0)), fr4Hash(i + vec2(1.0, 1.0)), f.x), f.y);
}
// Where a point is in the weave of ply k, in yarns: each ply lies where it happened to, and its
// yarns wander a little.
vec2 fr4Weave(vec2 p, float k) {
  vec2 wander = vec2(fr4Noise(p * 0.21 + k * 17.0), fr4Noise(p * 0.21 + k * 17.0 + 51.0)) - 0.5;
  return (p + wander * 0.45) / FR4_PITCH + vec2(fr4Hash(vec2(k, 3.0)), fr4Hash(vec2(k, 7.0)));
}
// How much of the weave a pixel can still show: none when a yarn is about as small as the pixel,
// where it would only shimmer.
float fr4Seen(vec2 perPixel) {
  return 1.0 - smoothstep(0.10, 0.34, max(perPixel.x, perPixel.y));
}
`;

// The face: yarns catch the light, the resin between them is darker. About 0 on average.
const FACE = /* glsl */ `
#include <color_fragment>
float fr4Sheen = 0.0;
{
  vec2 p = vFr4.xz;
  float seen = fr4Seen(fwidth(p) / FR4_PITCH.x);
  float cloud = fr4Noise(p * 0.11) + 0.5 * fr4Noise(p * 0.37 + 9.0) - 0.75;
  float w = 0.0;
  if (seen > 0.0) {
    vec2 q = fr4Weave(p, vFr4.y > 0.5 * uFr4Thick ? 0.0 : uFr4Plies - 1.0);
    vec2 n = floor(q), c = (fract(q) - 0.5) * 2.0;
    float odd = mod(n.x + n.y, 2.0) * 2.0 - 1.0;
    // Over and under in turn: the height of the yarn along z and of the one along x.
    float a = (1.0 - c.x * c.x) * (0.62 + 0.38 * odd * cos(c.y * FR4_PI * 0.5));
    float b = (1.0 - c.y * c.y) * (0.62 - 0.38 * odd * cos(c.x * FR4_PI * 0.5));
    float yarn = a > b ? fr4Hash(vec2(n.x, 11.0)) : fr4Hash(vec2(n.y, 23.0));
    w = (max(a, b) - 0.66 + (yarn - 0.5) * 0.22) * seen;
  }
  fr4Sheen = w;
  diffuseColor.rgb *= 1.0 + uFr4 * (w + 0.28 * cloud);
}
`;

// The edge: the plies cut through. Yarns that run into the cut show their pale round ends, those
// that run along it long streaks.
const EDGE = /* glsl */ `
#include <color_fragment>
{
  vec3 d = fwidth(vFr4);
  float ply = vFr4.y / uFr4Thick * uFr4Plies;
  // The plies are pressed together unevenly.
  ply += (fr4Noise(vFr4.xz * 0.35) - 0.5) * 0.35;
  float k = clamp(floor(ply), 0.0, uFr4Plies - 1.0);
  float h = (ply - k - 0.5) * 2.0;
  float seenPly = 1.0 - smoothstep(0.3, 0.8, d.y / uFr4Thick * uFr4Plies);
  float seen = fr4Seen(d.xz / FR4_PITCH) * seenPly;
  vec2 q = fr4Weave(vFr4.xz, k);
  vec2 n = floor(q), c = (fract(q) - 0.5) * 2.0;
  float odd = mod(n.x + n.y, 2.0) * 2.0 - 1.0;
  float wa = odd * cos(c.y * FR4_PI * 0.5), wb = -odd * cos(c.x * FR4_PI * 0.5);
  // Inside a bundle where this is above zero: flat ellipses, one over and one under.
  float a = 1.0 - c.x * c.x * 1.15 - pow((h - 0.42 * wa) / 0.52, 2.0);
  float b = 1.0 - c.y * c.y * 1.15 - pow((h - 0.42 * wb) / 0.52, 2.0);
  float glass = smoothstep(-0.3, 0.75, max(a, b));
  float yarn = a > b ? fr4Hash(vec2(n.x, k)) : fr4Hash(vec2(n.y, k + 40.0));
  // The mean of it where single yarns are too small to see: paler in the middle of each ply.
  float mean = mix(0.62, 0.85 - 0.45 * h * h, seenPly);
  glass = mix(mean, glass * (0.78 + 0.44 * yarn), seen);
  float cut = fr4Noise(vec2((vFr4.x + vFr4.z) * 9.0, vFr4.y * 2.0)) - 0.5;
  // The single fibres of a bundle: grains where it is cut across, lines where it runs along.
  float thread = fr4Noise(vec2((vFr4.x + vFr4.z) * (a > b == abs(vFr4Side.x) > abs(vFr4Side.z) ? 5.0 : 38.0), vFr4.y * 55.0)) - 0.5;
  float threads = 1.0 - smoothstep(0.006, 0.02, max(max(d.x, d.z), d.y));
  float fine = 1.0 - smoothstep(0.03, 0.12, max(d.x, d.z));
  vec3 col = mix(uFr4Resin, uFr4Glass, clamp(glass, 0.0, 1.0));
  col *= 1.0 + 0.10 * (fr4Hash(vec2(k, 5.0)) - 0.5) * seenPly + 0.22 * (fr4Noise(vFr4.xz * 0.5 + 3.0) - 0.5) + 0.16 * cut * fine + 0.34 * thread * threads * glass;
  diffuseColor.rgb = col;
}
`;

// Put the glass fibre in a material: `edge` for a cut through the board, else a face under its
// mask, `strength` how clearly the weave shows there, `thick` the board's thickness. A clone does not take it along: ask again.
export function glassFibre(THREE, mat, { edge = false, strength = 0.28, thick = 1.6 } = {}) {
  const uniforms = edge
    ? { uFr4Resin: { value: new THREE.Color(0x9c8748) }, uFr4Glass: { value: new THREE.Color(0xd2c086) } }
    : { uFr4: { value: strength } };
  uniforms.uFr4Thick = { value: thick };
  uniforms.uFr4Plies = { value: Math.max(2, Math.round(thick / 0.2)) };
  mat.onBeforeCompile = (s) => {
    Object.assign(s.uniforms, uniforms);
    s.vertexShader = s.vertexShader
      .replace('#include <common>', '#include <common>\nvarying vec3 vFr4;\nvarying vec3 vFr4Side;')
      .replace('#include <begin_vertex>', '#include <begin_vertex>\nvFr4 = position;\nvFr4Side = normal;');
    s.fragmentShader = s.fragmentShader
      .replace('#include <common>', `#include <common>\n${edge ? 'uniform vec3 uFr4Resin, uFr4Glass;' : 'uniform float uFr4;'}\n${GLSL}`)
      .replace('#include <color_fragment>', edge ? EDGE : FACE);
    if (!edge) s.fragmentShader = s.fragmentShader.replace('#include <roughnessmap_fragment>', '#include <roughnessmap_fragment>\nroughnessFactor = clamp(roughnessFactor - 0.13 * fr4Sheen, 0.05, 1.0);');
  };
  mat.customProgramCacheKey = () => (edge ? 'fr4-edge' : 'fr4-face');
  mat.needsUpdate = true;
  return mat;
}
