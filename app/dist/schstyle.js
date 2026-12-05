// SPDX-License-Identifier: Apache-2.0
// A schematic in its style's colours. KiCad draws each sheet in its default theme; the style
// (engine/src/schstyle.rs, `pcbcraft schematic style`) names a colour for each thing drawn, and
// they are put in place of KiCad's before the picture is shown. A colour the style does not name
// (a field's own colour, a part not fitted drawn faded) is worked out from the page: kept on a
// light one, its lightness turned over on a dark one.

// KiCad's default theme: the colour each thing is drawn in.
const KICAD = {
  page: 'F5F4EF',
  line: '840000',
  body: 'FFFFC2',
  text: '006464',
  number: 'A90000',
  wire: '009600',
  bus: '000084',
  cross: '0000C2',
  label: '0F0F0F',
  hier: '725600',
  sheet: '840084',
  dnp: 'DC090D',
};
// Drawn in KiCad's colours too, for the same things.
const ALSO = { '000000': 'label', FF2222: 'dnp' };

const rgb = (h) => [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16) / 255);
const hex = (c) => c.map((v) => Math.round(Math.max(0, Math.min(1, v)) * 255).toString(16).padStart(2, '0')).join('').toUpperCase();
const lum = (h) => {
  const [r, g, b] = rgb(h);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};

function other(h, light, mono) {
  if (mono) return lum(h) > 0.8 ? mono.page : mono.ink;
  if (light) return h;
  const [r, g, b] = rgb(h);
  const l = (Math.max(r, g, b) + Math.min(r, g, b)) / 2;
  return hex([r, g, b].map((v) => v - l + (1 - l) * 0.9 + 0.05));
}

const same = (colours) => Object.entries(KICAD).every(([k, v]) => (colours[k] || v).toUpperCase() === v);

// The picture's text in the style's colours.
export function recolour(svg, style) {
  const colours = style?.colours || {};
  if (same(colours)) return svg;
  const light = style?.light !== false;
  // Everything drawn in one ink: the colours KiCad has for other things are that ink too.
  const inks = new Set(Object.entries(colours).filter(([k]) => k !== 'page' && k !== 'body').map(([, v]) => v.toUpperCase()));
  const mono = inks.size === 1 ? { ink: [...inks][0], page: (colours.page || 'FFFFFF').toUpperCase() } : null;
  const to = {};
  for (const [k, from] of Object.entries(KICAD)) to[from] = (colours[k] || from).toUpperCase();
  for (const [from, k] of Object.entries(ALSO)) to[from] = (colours[k] || from).toUpperCase();
  return svg.replace(/#([0-9A-Fa-f]{6})\b/g, (_, h) => {
    const u = h.toUpperCase();
    return '#' + (to[u] || (to[u] = other(u, light, mono)));
  });
}

// The colour of the page, for around it and for pictures made of it.
export const pageOf = (style) => '#' + ((style?.colours || {}).page || KICAD.page);
export const isLight = (style) => style?.light !== false;
