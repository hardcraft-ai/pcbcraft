// SPDX-License-Identifier: Apache-2.0
// Net classes and component classes as colours: one colour per class name, the same for the nets
// and the parts that go by it, so that the analog tracks and the analog parts wear one colour.

// A class named after what it carries gets the colour of that on every board.
const KNOWN = [
  [/mains|high.?volt|\bhv\b|\b(110|120|230|240) ?v/i, 0xff4a3d],
  [/analog|\badc\b|sense|audio/i, 0xa3e635],
  [/radio|\brf\b|antenna/i, 0xc084fc],
  [/switch|smps|buck|boost/i, 0xff4fd8],
  [/fast|clock|usb|pair|diff|digital/i, 0x38d9f5],
  [/supply|power|\bpwr\b/i, 0x5b7cff],
  [/mixed/i, 0xd4d4d8],
];
// No amber, gold or orange among them: that is copper, pads and the front layer.
const REST = [0x2dd4bf, 0xfb7185, 0x9ae6b4, 0xf0abfc, 0x93c5fd, 0xfca5a5, 0xd9f99d, 0x67e8f9];

export const cssOf = (c, alpha = 1) => `rgba(${(c >> 16) & 255}, ${(c >> 8) & 255}, ${c & 255}, ${alpha})`;

// How far the colour of its class stands out around a track, a via or a pad, mm.
export const rimOf = (width) => Math.max(0.07, Math.min(0.16, width * 0.3));

// The classes of a board with their colours. `nets` and `parts` list them with what they hold;
// `net[i]` is the colour of net i and `part[i]` the colours of part i, empty for none.
export function classColours(data) {
  const colour = new Map();
  const taken = new Set();
  const give = (name) => {
    const key = name.toLowerCase();
    if (colour.has(key)) return colour.get(key);
    let c = KNOWN.find(([re, v]) => re.test(name) && !taken.has(v))?.[1];
    c ??= REST.find((v) => !taken.has(v)) ?? REST[colour.size % REST.length];
    taken.add(c);
    colour.set(key, c);
    return c;
  };
  const netClass = data.net_class || [];
  const nets = (data.classes || []).map((c, k) => ({ name: c.name, colour: give(c.name), count: netClass.filter((x) => x === k + 1).length }));
  const parts = [];
  for (const p of data.parts || []) {
    for (const name of p.classes || []) {
      let row = parts.find((r) => r.name === name);
      if (!row) parts.push((row = { name, colour: give(name), count: 0 }));
      row.count++;
    }
  }
  return {
    nets,
    parts,
    net: netClass.map((k) => (k > 0 && nets[k - 1] ? nets[k - 1].colour : null)),
    part: (data.parts || []).map((p) => (p.classes || []).map((name) => colour.get(name.toLowerCase()))),
    name: netClass.map((k) => (k > 0 && nets[k - 1] ? nets[k - 1].name : null)),
    index: netClass,
    any: nets.some((r) => r.count) || parts.length > 0,
  };
}

// With one class picked in the legend only that one is drawn.
export const shown = (only, name) => !only || (name || '').toLowerCase() === only.toLowerCase();
