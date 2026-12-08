---
name: model-make
description: Make a 3D model of a part yourself, for KiCad and pcbcraft, when none is to be had - a few plain shapes (boxes, cylinders, cones, rings) measured from the maker's drawing, written as a VRML file with a small Python script, in as many colours as the part comes in, fitted to the parts with pcbcraft models --set and checked for its height and how it sits on its pads. Use when a part has no model in KiCad's libraries, at the parts seller or at the maker, when the file a footprint names is not in the installed library, when a part comes in colours that a single model cannot show (test loops, LEDs, buttons, wires), or when the user asks for a model of their own.
---

# A model of one's own

A part without a model is a grey nothing in the 3D view, and an enclosure does not know how tall it is. The
`part-models` skill finds one where there is one; this is for where there is none, or where the one there is
shows only one colour of a part that comes in several (a test loop for each supply, an LED).

A model made here is a likeness in plain shapes, true where it matters: the height over the board, the body's
outline, the leads under the board, the colour. It is not the maker's model, and not a solid for mechanical
work (below).

## 1. First look for one

```sh
pcbcraft models BOARD                 # what is there, missing, or none
pcbcraft models BOARD --fetch REF     # the parts seller's model, when it has one
```

A model from KiCad's libraries, the seller or the maker comes first (the `part-models` skill). Make one only
when none of them has it, or when the colours are wanted and theirs has one. A missing file the footprint names
(a library model that the installed KiCad does not have) is such a case too: say which file is missing.

## 2. The measures

Read them from the maker's drawing of the part: the height over the board, the body (width, depth, height),
where the leads are and how long they are under the board, the round parts (a loop's wire and its diameter, a
lens). Write down where each came from: the document, its revision or date, the page or figure. When the part has
a digest (`sourcecraft digest PART`, the `part-lookup` skill), the measures belong there too, so the next model of
the same part starts from them.

Only what the drawing says. Where it gives no figure, leave the detail out rather than guess it; the height
over the board and the outline must be right, the rest is a likeness. When the user gives the measures
themselves, `source` says so ("measures from the user, 8.12.2026") and the note in 5. asks for the drawing.

## 3. The file

Describe the part in a JSON file, in millimetres, in the footprint's own frame: x right, y down as on the
board, z up from the board's face, 0,0 the footprint's origin (pin 1 or the middle, as the footprint has it).

```json
{
  "name": "loop-mini",
  "source": "maker's drawing, rev C, page 2: 4.6 mm over the board",
  "materials": {"body": "red", "wire": "silver"},
  "shapes": [
    {"box":      {"at": [0, 0, 1.5], "size": [2.5, 1.2, 3.0]}, "material": "body"},
    {"cylinder": {"at": [-0.8, 0, -3.0], "r": 0.25, "h": 3.0}, "material": "wire"},
    {"cylinder": {"at": [0.8, 0, -3.0], "r": 0.25, "h": 3.0}, "material": "wire"},
    {"cone":     {"at": [0, 0, 3.0], "r1": 1.0, "r2": 0.5, "h": 0.4}, "material": "body"},
    {"ring":     {"at": [0, 0, 3.9], "r": 0.6, "t": 0.2, "axis": "y"}, "material": "wire"}
  ],
  "variants": {"red": {}, "black": {"body": "black"}, "yellow": {"body": "yellow"}}
}
```

- `box`: `at` its middle, `size` x, y, z.
- `cylinder` and `cone`: `at` the middle of the end they stand on, `h` along `axis` (x, y or z; z when not
  said), `r` or `r1` (that end) and `r2` (the other; 0 for a point).
- `ring`: a torus, `at` its middle, `r` to the middle of the wire, `t` the wire's radius, `axis` the line it
  turns round (`y` stands it up across the board's y, `x` along it). From a drawing's outside diameter D and
  wire diameter d: `r` = (D - d) / 2, `t` = d / 2, and its top stands at `at` z + `r` + `t`.
- A flat lead or pin is a thin `box`; a round one a `cylinder`.
- Shapes that touch in the part must touch in the model: a ring on a body has its bottom (z - r - t) at the
  body's top, or a short `cylinder` between them where the drawing shows a stem. `pcbcraft models` checks the
  whole model on its pads, not the gaps inside it: look at the picture (4.).
- A colour is a name (black, white, red, orange, yellow, green, blue, brown, grey, violet; silver, gold, copper
  and tin shine as metal) or `[r, g, b]` from 0 to 1.
- `variants` writes one file a colour, `NAME-VARIANT.wrl`, each with its materials over the others. The colours
  of test loops are the workspace's (`probe` in its `settings.json`, the `pcbcraft` skill): make a variant for
  each colour the board uses.

Write it into the project and make the files there:

```sh
python3 SKILL_FOLDER/model_wrl.py PROJECT/3dmodels/loop-mini.json PROJECT/3dmodels
```

`SKILL_FOLDER` is the folder this file is in. The script writes VRML 2.0 in KiCad's unit (a tenth of an inch),
every shape as faces, which KiCad, pcbcraft's views and its enclosure all read. It needs nothing but Python.
Keep the JSON beside the models: it is the source, and the measures' origin is in its `source` and at the top of
each file.

## 4. Fit and check

Each part gets the file of its own colour (parts on one footprint may differ in colour):

```sh
pcbcraft models BOARD --set TP3:3dmodels/loop-mini-black.wrl --set TP6:3dmodels/loop-mini-red.wrl
```

A path is found from where the command runs, then from the board's folder. The command ends with a line for
each part given a model: `4.6 mm high, sits right`, or `sits wrong:` and why (`pcbcraft models BOARD --json`
has the height of every part).

`sits wrong` says what to put right: off the pads' middle (the origin in the JSON is another than the
footprint's), turned (x and y the other way), floating or sunk (the z of the shapes). Put the JSON right and make
the files again rather than moving the model with `--offset`: the file is then right for every board.

Look at it as well: `kicad-cli pcb render BOARD -o FILE.png --rotate -55,0,25` and read the picture, or the 3D
view of the app. When the part is in a box (`enclosure` skill), its height is now the one the lid keeps clear of.

A footprint of one's own that always takes the same model names it itself (a `(model …)` in the footprint with
`${KIPRJMOD}/3dmodels/NAME.wrl`); `--set` is for a model a part has on this board only.

## 5. Keep a note

`pcbcraft notes BOARD --add "TP3–TP9: models made of plain shapes, measures from <document>" --about TP3,TP9
--kind measure --by WHO`, so nobody later takes the likeness for the maker's model. Notes are kept for a board
in the workspace; for one outside it, put the same line in the JSON's `source` and tell the user.

## Do not

- Do not copy a maker's or seller's model file to make one's own from it; measure from the drawing.
- Do not put a model made for a user's part into pcbcraft or another shared repository; it belongs to the
  project.
- Not for mechanical work: a VRML model is a picture, not a solid. Where a STEP is needed (a part that must fit a
  cut-out, a board's STEP for the mechanical designer), say that this does not make one, and get the maker's.
