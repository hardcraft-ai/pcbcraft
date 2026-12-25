---
name: part-models
description: Find and fit the 3D models of a KiCad board's parts with pcbcraft - list which parts have a model from KiCad's libraries, which are missing (a renamed or dropped library file) and which have none, pick a library model that matches, take in a STEP file the user downloads from the maker or the parts seller, make a plain box of the right height where nothing else is to be had, and check that each model sits on its pads. Use when the user asks about 3D models, the board looks bare or wrong in the 3D view, a part shows as a grey box, KiCad's 3D viewer misses models, or an enclosure needs the real heights of the parts.
---

# The 3D models of a board's parts

A model is drawn in the 3D view (the VS Code tab, the app, KiCad's viewer), gives the enclosure its heights
(`enclosure` skill), and goes into a STEP file of the whole board. A part without one is a grey box of a
guessed height.

`pcbcraft models` does the reading and the writing. Every command that writes the board saves a restore point
first (`pcbcraft points BOARD`, `pcbcraft restore BOARD N`). A board outside the workspace is read only: take it
in with `pcbcraft adopt`, or write a copy with `-o`.

## 1. Read what there is

```sh
pcbcraft models BOARD           # the parts to model by where their model comes from, and the ones to look at
pcbcraft models BOARD --json    # every part: model, state, file, height, fit, look-alikes
```

States:
- **library**: a file of KiCad's libraries. Fine.
- **project**: a file in the project (`${KIPRJMOD}/...`), carried with it. Fine.
- **elsewhere**: a file on this machine outside the project and the libraries. It works here and nowhere else:
  `--set REF:FILE` copies it into the project.
- **missing**: the footprint names a file that is not there. Usually a footprint from an older KiCad whose
  library file was renamed or dropped (KiCad 10's libraries hold STEP files only; an old `.wrl` name is still
  found by its STEP twin).
- **none**: the footprint names no model, typically a footprint made by hand.

Holes, fiducials, logos and test points need no model and are left out.

STEP files are read through VRML copies that KiCad makes once (a second for a whole board), kept in a cache
shared by every board. Without KiCad installed, STEP models are not read.

Each line `sits wrong` is a model that does not sit on its pads: off their middle, turned 90 degrees, sunk into
the board or floating over it. A connector whose body overhangs the edge on purpose may stand off the middle;
judge by the footprint.

## 2. Tell the user, briefly

One line of counts, then only the parts that need something, with what you propose for each:

| part | footprint | now | proposed |
|---|---|---|---|
| L1 | L_Bourns_SRP7028A_7.3x6.6mm | missing | a model from Bourns (STEP) |
| U8 | TPS63811YFFR | none | box 0.6 mm (datasheet: 0.625 max) |
| SW1 | PTS647SK38SMTR2LFS | none | C&K's STEP, or a box 3.8 mm |

## 3. Where a model comes from, in this order

1. **KiCad's libraries.** `models` lists up to three look-alikes for a part without a file. They are picked by
   name; check the size before taking one: a look-alike of another size is wrong in the enclosure and in the
   3D view. Take one when the body is the same (the same package, the same series and size):

   ```sh
   pcbcraft models BOARD --set L1:Inductor_SMD.3dshapes/L_Bourns_SRP6060FA.step
   ```

   The library's other models can be searched by name in KiCad's model folder (macOS
   `/Applications/KiCad/KiCad.app/Contents/SharedSupport/3dmodels`, Linux `/usr/share/kicad/3dmodels`,
   Windows `C:\Program Files\KiCad\<version>\share\kicad\3dmodels`).

2. **LCSC's library, by the part number.** A part with an LCSC number (the `LCSC` field, as `pcbcraft parts`
   writes it for JLCPCB) usually has a STEP model there. `--fetch` takes it into the project's `3dmodels` and
   seats it on the board's face:

   ```sh
   pcbcraft models BOARD --fetch U8 --fetch SW1 --fetch J9:C46393   # a number given where the field has none
   ```

   A part with pins is seated by them: moved and turned until the pins are in the footprint's holes, the
   body's bottom on the board (`J6 seated by its pins, 16 of 16 holes`). When it says that the pins fit as well
   turned by 180 degrees, look at the 3D view for where pin 1 is. A surface-mounted part is only put on the
   board's face: read the `sits wrong` lines after it, as LCSC's model and the KiCad footprint may still differ
   in x, y or turn. A model far smaller than its pads means the part
   number is wrong: tell the user, it is a fault of the bill of materials too. A part with no model there
   often has a sister of the same series and body that has one (another inductance of the same inductor):
   `--fetch L1:C1329579`, and a note saying so.

3. **The maker or the seller.** Makers publish STEP files on the part's page (TI, ST, C&K, Würth, Bourns,
   Molex, TE ...); LCSC's page of a JLCPCB part has one too. They often need a login or a click through a
   licence, so the user downloads the file; ask them for it, with the link to the part's page when you have
   it. Then:

   ```sh
   pcbcraft models BOARD --set SW1:~/Downloads/PTS647SK38SMTR2LFS.step
   ```

   The file is copied into the `3dmodels` folder beside the board written and named by `${KIPRJMOD}`, so the
   project carries it (written with `-o` to another folder, the project's models are carried there too). A
   maker's model and a KiCad footprint seldom agree on where the origin is or which way is up. Read the
   `sits wrong` line: it gives the `--offset` that puts the model over the pads and says `--seat REF` when it
   sinks into the board or floats over it (models with their origin in the body's middle, as LCSC's and many
   makers' are, sink by half their height). Offsets are in mm as KiCad has them: x to the right, y up the
   board (towards smaller board y on the front), z up. Turn it with `--rotate X,Y,Z` (degrees). Read again
   until the line is gone:

   ```sh
   pcbcraft models BOARD --set SW1:3dmodels/PTS647SK38SMTR2LFS.step --rotate 0,0,90 --seat SW1
   ```

   `--seat` puts a part with pins by its pins, x, y and turn included. `its pins are not in the holes` names
   the place it would give; trust it over your eye when all or nearly all the holes have a pin.

   A connector meant to overhang the board's edge stands off its pads' middle on purpose: leave its x and y.
   One that holds the board's edge between its pads (an edge-mounted SMA) also reaches below the face on
   purpose, and `--seat` leaves its height alone.
   When a part has no model of its own, one of the same series and body often has (another value of the same
   inductor): say so in a note.

   Models downloaded from makers stay in the user's project. They are not copied into pcbcraft or any other
   repository of ours.

4. **A model of one's own.** Where nothing is to be had but the maker's drawing, or the part comes in colours
   one model cannot show (test loops, LEDs): plain shapes measured from the drawing, the `model-make` skill.

5. **A plain box.** Where nothing else is to be had, or the user only needs the height right (an enclosure, a
   check that a part does not hit a lid), a box over the courtyard is honest and quick. The height is the
   datasheet's maximum package height, not a guess:

   ```sh
   pcbcraft models BOARD --make U8:0.625 --make SW1:3.8     # --inset 0.25 (default) draws it in from the courtyard
   ```

   The box is written to `3dmodels/<footprint>.box.wrl` in the project. Say that it is a box.

Several `--set` and `--make` go in one command. After writing, run `pcbcraft models BOARD` again: the counts and
the `sits wrong` lines show whether it took.

## 4. Afterwards

- What is still missing (a model the user is to fetch) goes into the project's notes, so it is not forgotten:
  `pcbcraft notes BOARD --add "J9: USB-B model to fetch from OST" --about J9 --kind open --by claude`; a box's
  height and where it came from as `--kind measure`.

- The VS Code tab and the app draw the new models when the board is opened again.
- `pcbcraft enclosure` takes its heights from the models: a box made here counts as a model.
- KiCad's 3D viewer and its STEP export see the same files (`${KIPRJMOD}` is the project's folder).

## Do not

- Do not take a look-alike of another size to fill a gap: a box of the right height is better than a model of
  the wrong part.
- Do not copy a maker's model into pcbcraft or another shared repository; it belongs to the user's project.
- Do not touch the footprints' pads or courtyards here; only the model.
