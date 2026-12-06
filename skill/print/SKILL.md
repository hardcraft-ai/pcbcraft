---
name: print
description: 3D print a part on the user's own Prusa printer (CORE One, MK4S, MINI, XL) without the user touching a slicer - pick the material from what the part is for, lay the part on its face, slice it with PrusaSlicer's own profiles by their names, read the sliced file for time, material, supports and what prints in the air, send it to the printer over PrusaLink, and keep a log of every print. Use when the user wants something printed, asks how long a print takes or how much material it needs, wants an STL sliced or checked, wants a box from PCBCraft printed, or asks why a print failed.
---

# Printing a part

The user does not want to learn a slicer, and a print goes wrong mostly for four reasons: the part lies the wrong
way, the material or its profile is wrong, the first layer comes off, or parts that go together do not fit. You
take care of the first two before anything is printed, and of the fourth by measuring once; the first layer is
watched. Never change a single slicer setting by hand: the printer maker's profiles are tested, a setting
you change is not. If a part does not print well with them, the part is changed, or the profile chosen.

Everything goes through `printjob.py` beside this file (Python's standard library and PrusaSlicer, nothing else):

```sh
python3 printjob.py slice PART.stl [MORE.stl] --material PETG       # lay, slice, check; G-code beside the part
python3 printjob.py check PART-petg.gcode                           # what a sliced file says
python3 printjob.py send PART-petg.gcode --host PRINTER [--start]   # to the printer over PrusaLink
python3 printjob.py status --host PRINTER
python3 printjob.py done PART-petg.gcode ok|failed "what happened"  # into the log
python3 printjob.py profiles [--printer "Prusa CORE One HF0.4 nozzle"]
```

`--json` gives `slice` and `check` as data. Each slice and send is a line in `print-log.jsonl` beside the part
(`--log DIR` before the command puts it elsewhere): the log is how the next print learns from this one.

## 1. What is it for

Ask, if it is not plain from the part, and choose the material from the answer, not from habit:

| Where and what | Material | Why |
|---|---|---|
| indoors: a box, a holder, a jig | PETG | tough, does not creep at room heat, prints without a heated chamber |
| outdoors, in the sun, by a warm machine | ASA | stands sun and heat to about 90 °C; needs the closed, warm chamber |
| a quick look at a shape, a test of fit | PLA | fastest and easiest, but softens at about 55 °C: never for use |
| near heat, with a load | PC Blend | stiffest and stands heat; ask before using it, it is slow and fussy |

The printer's profile sets the nozzle, the bed and the chamber for the material (ASA on a CORE One: 265 °C, bed
110 °C, chamber 55 °C, and it waits until the chamber is 40 °C). Say which material you chose and why.

The printer is `Prusa CORE One HF0.4 nozzle` unless the user says another (`--printer`, or
`PCBCRAFT_PRINTER_PROFILE`); `profiles` lists them. Ask which nozzle the printer has when it is new to you: the
CORE One comes with a high flow (HF) 0.4 nozzle. The quality is `BALANCED` at 0.2 mm; `STRUCTURAL` for a part
that carries a load, `DETAIL` for small text and fine fits, `SPEED` for a look.

## 2. Lay it on its face

`slice` turns the part each of the six ways and lays it the way that puts most of it flat on the bed: a box's
tray on its floor, its lid on its top. That is right for most parts. When it is not (a part whose look matters
on one face, a hole that must be round rather than flat-topped, a part loaded along its layers, which split
apart), say so and slice it turned (rotate the STL first, or ask the person who drew it to draw it lying).

A box from PCBCraft (`.pc_box`, skill enclosure) is written as it sits when closed; the lid lies on its top when
sliced. No supports are needed for a box drawn that way.

## 3. Read the sliced file before it is sent

`slice` tells, for each part:

- the time, the material in grams and its price (the profile's price of the maker's own filament);
- the temperatures, and the time of the first layer;
- where it is on the bed, and whether it fits;
- **what prints in the air**: overhang perimeters and supports, each at its height and place. The printer maker's
  profiles make no supports by themselves, so a part that needs them prints into the air. A few millimetres
  (the roof of a screw head's pocket, the top of a round hole) print well; hundreds of millimetres do not.
- `ready to print`, or what to do first. A part that is not ready is turned or changed, never sent anyway.

Bridges are not listed: a bridge over the infill inside a part is normal and prints well.

Tell the user, in one line a part: how long, how many grams, which way it lies, and anything in the air.

## 4. Send it

PrusaLink is the printer's own web service on the local network. It needs the printer's address (its name on the
network or its IP) and its API key, which the printer shows under Settings > Network > PrusaLink. The key goes in
`PRUSALINK_KEY` or, on a Mac, in the keychain as `prusalink-HOST`; the user puts it there, you never type it.

`send` refuses a file that is not ready. Without `--start` the file waits on the printer's USB drive; with it the
print starts at once. Start a print only when the user has said to start it, and say before you do: what, which
material, how long. A print is a hot machine running for hours.

Then the first layer: ask the user to watch the first few minutes (the time is in the check), or look with a
camera if there is one. A first layer that comes off is stopped at once, not left to make spaghetti.

## 5. After the print

Ask how it came out and write it down with `done`: `ok`, or `failed` and what happened (came off the bed,
stringing, warped corner, did not fit, split along the layers). For parts that go together, ask the user to
measure the fit once (a tight or loose lid, a screw that does not bite) and put the measured figure into the
next drawing: into `fit` of the `.pc_box`, into the process figures of the box, and into the log. The figures
for an own printer in PCBCraft's `printing.json` are starting values until measured.

## What you must tell the user is not known

- The time is PrusaSlicer's estimate for the profile; the printer's own time is close, not the same.
- The price is the profile's price of the maker's own filament, not what the user paid.
- Whether a part is strong enough is not in the check: layers are weakest pulled apart.
- Nothing here sees the printer's bed, nozzle or filament: a dirty bed, a wet spool or a worn nozzle spoil a
  print the file cannot tell of.
