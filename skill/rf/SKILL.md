---
name: rf
description: Lay the radio part of a KiCad board with pcbcraft before the rest is placed and routed - the chain from the radio chip through its matching network and filter to the antenna or connector, placed in a row, joined by straight lines of the right impedance on one layer without vias, which routing then keeps by their class and gives ground vias and a whole reference layer each time. Use when a board has an antenna, a radio module or chip with an RF pin, a u.FL or SMA connector, a balun or a matching network, or when the user asks about RF layout, 50 ohm lines, stitching vias, or why the router made a radio line narrow or took it through vias.
---

# The radio line

The router is good at many nets that must all get through. A radio line is the opposite: a few millimetres of
copper where the shape *is* the circuit. Its width sets the impedance, every via and bend adds a discontinuity,
and a part standing a millimetre off the line adds a stub. So the line is laid by hand, by you, before the rest of
the board. Its class is what keeps it: every routing afresh leaves the copper of a class with limits where it is,
lays the ground beside it anew and routes the rest around it. `pcbcraft` does the mechanical parts: the width from
the build-up, the rules KiCad and the router obey, the ground vias, and the check.

Do this after the net classes (`skill/netclasses/SKILL.md`) and before `place`.

## 1. The class

The radio nets get a class asked for by what the line must be, not by a width:

```json
{"name": "RF", "z0": 50, "layers": ["F.Cu"], "vias": 0,
 "ground": {"layer": "In1.Cu", "margin": 0.5},
 "nets": ["/RF_*", "/ANT", "Net-(C12-Pad2)"], "why": "2.4 GHz chain from U3 to the antenna, 50 ohm, over the ground on In1"}
```

- `z0`: `classes --apply` works the width out from the board's build-up on the first layer named, and prints it
  with the reference layer it assumed. Set the build-up first (`pcbcraft layers`, with the maker's build-ups listed by `pcbcraft stackups`); a width from the wrong
  build-up is worse than none. A line whose datasheet asks for something other than 50 ohm says so.
- `layers` and `vias: 0` become KiCad's own rules too: KiCad's check flags a radio track on another layer, or a via.
- `ground`: the layer under the line that is its return path, and how far beyond its edges it must be whole.
  Take the margin as at least three times the height of the line above that layer; a millimetre is plenty on a
  four-layer card. On a two-layer card the reference is the back: `"layer": "B.Cu"`. `"pitch"` sets how far apart
  the ground vias beside the line stand (1 mm if not given; 2 mm is enough up to 2.4 GHz, keep 1 mm at 5 GHz),
  `"gap"` how far from its edge.

## 2. The chain and its parts

Find every chain, not only the first: a board often has several radios. Start from each antenna, antenna
connector (U.FL, SMA, IPEX) and RF pin of a chip or module, and walk the two-pin parts between them; every net
on the way belongs to the line, whatever its name (`RF_*`, `ANT`, or an unnamed `Net-(C101-Pad2)`). Bias chokes
and supply feeds (a large inductor to a supply pin, `VDD_PA`, `VR_PA`) end the walk: the net beyond them is a
supply. List the chains with their nets before writing the class, and check the count against the radios in the
schematic. From the chip's RF pin the chain runs through series parts (matching inductors and capacitors, a
filter, a balun) to the antenna feed or connector. The shunt parts hang from it to ground. Read the chip's and
the antenna's application notes for their recommended layout; their distances and part order win over anything
here.

Keep each chain short and together: the router lays radio lines first, and a chain scattered over the board
becomes long lines that take the room other nets need. Place it first, by hand, with `pcbcraft move BOARD REF --to X,Y --rot DEG --no-route`:

- The chip where its RF pin faces the antenna, with nothing between them.
- The series parts in a row along the line, pad to pad, turned so that the line runs straight through them.
  Each part is a short piece of the line: no gaps longer than the part itself.
- Each shunt part with one pad on the line and the other away from it, to ground, on the side away from the
  chip's other pins. Its ground pad gets a via to the reference layer right beside it (step 4 sets them).
- The antenna or connector at the board edge its datasheet asks for, with its keep-out (no copper under a chip
  antenna) respected: the board file may carry it as a rule area on the footprint.

Then lock them: `pcbcraft lock BOARD U3 L1 C5 C6 AE1`.

## 3. The line

Lay each piece straight from pad to pad with `pcbcraft copper BOARD --track F.Cu:NET:X1,Y1;X2,Y2` (where no copper
of the net is yet, the class's width is taken; give `F.Cu:0.37:NET:...` only to override). Rules of thumb:

- Straight. Where a bend cannot be avoided, two 45° turns or a curve, never a right angle.
- Into a pad narrower than the line, the line keeps its width up to the pad edge; do not narrow it earlier.
  The router does the same when it routes a class with a wider track than a pad (`route` names such pads).
- No test pads, no branches, nothing else on the line.

No lock is needed: the class keeps the copper. Placing, routing afresh and the other steps that take copper up
leave it; the placer keeps other parts off it.

## 4. Its ground, and the rest

`route` (and *Route anew* in the app) now does the rest by itself: it keeps the lines, takes up the ground vias it
set before, routes everything else around the lines, and then sets the ground vias anew along both sides of every
line where there is room (at the class's pitch; each checked against the copper around it, the ones that do not fit
counted and left out), and makes the ground pour around each line and the whole copper under it on its reference
layer. The ground comes last so that it never leaves a connection open. Its note says how many vias it
set: `ground beside /RF_ANT: 14 vias to GND, 3 places left out`. A long stretch with no vias beside it is a gap to
close by moving a part. `pcbcraft stitch BOARD --net NAME --pitch MM` does the same for one line by hand, at
another pitch (at 5 GHz keep to 1 mm; at 2.4 GHz 1 to 2 mm is plenty).

The router also lays radio lines itself, first and before anything else, when a line has no copper, no longer
joins its pads (a part moved) or is laid badly (a right-angle corner, a detour, a track off its layers, a via). It
says so: `line /RF_ANT no longer joins its pads (a part of it moved): laid again`. Its lines are straight where the
parts let them be; where they still show as `line !` in the check, the parts stand in the way: place them again
(step 2) and lay the line by hand.

## 5. The check

```
pcbcraft check BOARD
  line       /RF_ANT (RF, 50 Ω): 0.37 mm (down to 0.25 at a pad) on F.Cu, 8.4 mm, 0 vias, 14 ground vias beside it; In1.Cu whole under it
```

A row marked `line !` breaks something its class asks: a track off its layers, a via, a corner of a right angle
or more, a detour (more than a tenth and half a millimetre longer than straight between its pads), copper of
another net under it on the reference layer, or stretches of it with no zone under it there. A detour that remains
after routing is nearly always a part in the way: a shunt part turned along the line, its ground pad where the
line should run. Fill the zones (`pcbcraft fill`)
before trusting the last of these. `check --json` gives the same as a `lines` list.

## What not to do

- Do not let the router lay a radio line. It will get it connected; it will not get it right.
- Do not leave a line as the router made it after a part moved: lay it again (step 3).
- Do not stitch over the antenna's keep-out, and do not pour ground under a chip antenna.
