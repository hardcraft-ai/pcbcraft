---
name: enclosure
description: Design a box (enclosure, case, housing) that fits a KiCad board and get it 3D printed - on the user's own printer or ordered from a printing service such as JLC3DP - with openings in the walls for the connectors and cables and in the lid for the lights, buttons and displays. Use when the user wants a case or box for a board, asks for an STL or STEP of an enclosure, wants openings for connectors, cable entries, LEDs or buttons, asks whether a board fits a box, or wants a printed box checked or ordered.
---

# A box for a board

You design the box with the user. The common box, a tray and a lid held by the board's screws, is a `.pc_box`
file that PCBCraft's VS Code tab makes into solids and shows round the board (step 4); anything else you draw in a
solid modeller driven by a script (step 4b). The `pcbcraft` command gives you the board as a box has to know it,
in one frame of coordinates, and it checks the box against the board. The judgement is yours and the user's: nothing in the tool knows which connector is used from
outside, how large a plug's grip is, or that the display is a module standing on a pin header.

Work in this order. Each step ends with something you show the user.

## 1. What the board asks

```sh
pcbcraft enclosure board.kicad_pcb            # the listing
pcbcraft enclosure board.kicad_pcb --all      # every part
pcbcraft enclosure board.kicad_pcb --json     # the same as data, with the outline's points
```

**The frame.** x to the right, y away from you, z up, in millimetres. 0,0,0 is the near left corner of the board
at its bottom face; the front side is up, so its parts stand from z = the board's thickness, and the parts of the
back hang below z = 0. KiCad's own y grows towards you. A box drawn from KiCad's coordinates is the mirror image
of the one wanted, and looks right until the board is put in. Draw in this frame and in no other.

**What the listing shows.** The outline (a rectangle, one with rounded corners and their radius, or a ring of
points), the thickness, the mounting holes, the tallest part of each side, and the parts a box has to know one by
one: connectors, what is there for the hand, the eye and the ear, and whatever hangs over the edge. For each: its
side, which edge it looks out of (`faces`, or `up` for a connector that is plugged from above), how far its body
hangs over the edge (`+`) or stays inside it (`-`), and the box it takes in x, y and z.

**What it cannot know, and you must find out.**

- A height marked `~` is a guess from the kind of part, and the outline of such a part is its courtyard, which is
  drawn larger than the body. Settle every one that could decide a dimension: from the datasheet, from the part's
  STEP model loaded into your modeller, or by asking the user to measure. Never let a `~` set the height of a box.
- `kind` is a sign read from names. A connector at the edge may be for a cable inside the box. A header may carry
  a module: an OLED on four pins is listed as four pins.
- A plug is larger than its socket, and a cable needs room to bend. A battery, a module, a heat sink or an antenna
  wire that is not a footprint is not in the listing at all.
- Pins of through-hole parts stand out of the back. Where the part has a model the listing shows how far (z below
  0); where it has none, allow 2.5 mm.

Read the schematic too. It says what a connector is for.

## 2. What the user wants

Ask once, with your reading of the board beside each question:

- **Where it lives.** A desk, a wall, a rail, a pocket, a vehicle, outdoors. That sets how it is fixed, how it
  closes and what it is made of.
- **Each connector**: used from outside (an opening), a cable that comes in (an entry for the cable), or inside
  only (nothing).
- **Each light, button and display**: seen or pressed from outside, or not. A display module: its size and where
  it sits, if the board does not say.
- **How it closes**: screws (which ones they have), a snap, a sliding lid, or just a tray.
- **How it is made**: their own printer (which one, which nozzle, which plastic) or a service (which process).
  And how many.

Where the user has no view, propose: a tray and a lid, split at the board's top face, held by screws through the
board's mounting holes. That is what `example/box.py` draws.

Say plainly what a printed box is not: a mains enclosure (insulation distances and the plastic's fire rating come
from the product's safety standard: stop and ask which), or a sealed one (a gasket and its groove are a design of
their own).

## 3. What the way of printing asks

`pcbcraft enclosure board.kicad_pcb PART.stl --process NAME` holds a part against one of these. The figures are in
`engine/makers/printing.json`, with where they were read and when.

| `--process` | Wall, by the part's longest side | Smallest hole | Between parts that go together | Largest part |
|---|---|---|---|---|
| `fdm` (the user's own printer) | 1.2 (three lines of a 0.4 mm nozzle) | 2.0 | 0.25 | their bed |
| `jlc3dp-sla` (resin) | 0.8 to 10, 1.0 to 50, 1.5 to 100, 2.0 beyond | 1.0 | 0.2 | 780 x 780 x 530 |
| `jlc3dp-mjf` (nylon) | 1.2 to 10, 1.5 to 50, 2.0 beyond | 1.5 | 0.2 to 0.4 | 370 x 276 x 360 |
| `jlc3dp-sls` (nylon) | 1.2 to 10, 1.5 to 50, 2.0 beyond | 1.5 | 0.2 to 0.4 | 350 x 350 x 400 |
| `jlc3dp-fdm` | 1.6 to 50, 2.0 to 100, 2.5 beyond | 1.5 | 0.5 | 250 x 250 x 300 (PLA) |

The `fdm` row is a place to start, not a measurement: the user's printer has its own figures, and a fit test
printed on it (two small pieces of the joint) gives them. Ask for one before a large print.

What each asks of the design:

- **FDM.** It prints in layers from the bed up and cannot print over air. Print the tray floor down and the lid
  top down. Keep inner faces upright; let an overhang lean no more than 45 degrees. An opening in a wall is
  bridged across its top: fine up to some 20 mm, and avoided altogether when the opening reaches the joint between
  tray and lid. A round hole in a wall sags at its top. On the face that lies on the bed use a chamfer, never a
  rounding. Screw posts print well; thin tall pins do not.
- **SLA resin.** Fine detail and thin walls, but brittle: a thread-forming screw splits a post, and a snap breaks.
  Use through bolts with nuts, or threaded inserts. It softens at 46 to 69 C depending on the resin and does not
  like sunlight: not for a windowsill or a car.
- **MJF and SLS nylon.** Tough and a little flexible: screws into posts and snaps work. The surface is grainy
  and sizes vary by 0.3 mm, so give joints the larger figure. No closed hollows: the powder must come out.

**Ordering from JLC3DP.** One part to a file: tray and lid are two files. STL (in millimetres) or STEP, up to
100 MB. There is no smallest order. The price comes from their quote page when the file is uploaded; the order is
placed there by the user (their ordering interface is for trade partners). Your part is the files and a note of
what to choose: process, material, colour, finish, how many. Their engineers review every order and may come back
with questions: tell the user to expect that. Never order anything yourself.

## 4. Write it down, as a .pc_box

When the user works in VS Code with PCBCraft's extension, the box is a file beside the board, `NAME.pc_box`:
JSON that says what was decided. **PCBCraft: Make a box for the board** (right click on the `.kicad_pcb`) writes
one with the openings the board asks for; outside VS Code,
`node ~/.vscode/extensions/hardcraft.pcbcraft-*/pcbox.mjs --new BOARD.kicad_pcb` does the same, and
`node …/pcbox.mjs NAME.pc_box` writes the two STL files. The file opens in a tab of its own: the tray and the lid round the board in 3D, the
numbers and the openings beside, the check under them and in the **Problems** panel. The tab writes what the user
changes there into the file; what you write into the file is drawn again at once. So you work on the box by
editing the file, and read the Problems panel (or the tab's check) after each change. **Show Claude** in the tab
sends you a picture and what the user pointed at.

```json
{
  "board": "NAME.kicad_pcb",
  "process": "fdm",
  "wall": 2.8,
  "over": 14,
  "screw": "M3",
  "openings": [
    { "parts": ["J1", "J2"], "through": "left", "why": "two connectors side by side: one opening" },
    { "part": "J9", "through": "right", "across": 12.0, "up": 11.0, "plug": 1.5 },
    { "part": "SW1", "through": "top", "shape": "round", "size": 3 },
    { "part": "U4", "through": "top", "size": [36, 20], "why": "the display module, larger than its header" },
    { "name": "cable", "through": "back", "shape": "round", "at": [40, 6], "size": 5 }
  ],
  "color": "#e8742a",
  "texts": [
    { "text": "PGM2023", "on": "top", "at": [20, 8], "size": 6 },
    { "text": "USB", "on": "right", "size": 4, "style": "raised" }
  ]
}
```

Everything left out is the default; the file's schema (the extension gives it to VS Code) names each key and its
default, and the frame is the one of step 1. What each key does:

| Key | What |
|---|---|
| `gap`, `wall`, `floor`, `top` | between the board and the wall; the walls. The lap joint halves `wall`: each half must be a wall the process makes (step 3) |
| `under`, `over` | room under the board's bottom face (the screw posts are this high) and over its top face; `over` left out: the tallest part and 1 mm |
| `fit`, `lap` | the play of the lap joint and how far the tray's rim stands up into the lid |
| `screw` | `M2`, `M2.5`, `M3` through the mounting holes from below into a post of the lid, or `none`: the board lies on a ledge (`rest`) and posts of the lid press it down where `press` says |
| `screw_holes` | the mounting holes that take a screw, by name: `["H1", "H2"]`. Left out: every one the screw goes through that has no part over or under it, so a display module's standoff holes get no post |
| `process` | the way of printing the check holds the box to |
| `material`, `color` | what the own printer prints it of (PETG, ASA, PLA, PC; skill print) and the spool's colour as `#rrggbb`, which only the picture uses |
| `texts` | markings in PCBCraft's own stroke font: `text` (`\n` a new line; capitals, digits, ÄÖÅÜ, common signs), `on` a face (`top` the lid, `bottom` the floor, a wall as seen from outside), `at` its middle (`[x, y]` on top and bottom, `[x, z]` on front and back, `[y, z]` on left and right; left out: the middle of the face), `size` the capitals' height (5), `style` `sunk` or `raised`, `depth` (0.6), `rotate` |
| `openings` | each with `part` or `parts` (sized and placed from the listing), or `name` with `at` and `size` (free). `through`: `left`, `right`, `front`, `back`, `top`, `bottom`. `shape`: `rect` or `round` (`size` the diameter). Through a wall: `across` and `up` in place of the listing's body when that is a courtyard or a guess, `plug` for a grip larger than the connector. `why` is kept for the user |

The tab tells, beside its check, what it could not do: an opening for a part that is not on the board, openings
in one wall with less than a wall between them (make them one, with `parts`), crumbs of wall left between openings
(left out of the file). **Export STL** writes `NAME-base.stl` and `NAME-lid.stl` beside the file, as they sit when
the box is closed: the lid is turned over to print it.

Markings print well sunk 0.6 mm and at least 4 mm high on an own printer. The lid's top and the tray's floor lie
on the bed when printed, so text there is sunk, never raised (the tab says so); on the walls either. Sunk text is
easy to fill with a paint marker on a prototype; two colours are for printers with more than one filament.

What the tab does not do: snap fits, mounting ears, bosses for anything but the board's screws, logos, ribs, a
shape other than the board's outline grown. For those, draw the box as a script (4b), starting from the `.pc_box`'s
numbers.

## 4b. Draw it, as a script

Use a modeller that runs from a script, so that the box is a file in the project that can be run again when the
board changes: build123d or CadQuery (Python; STEP and STL out, real roundings and chamfers), or OpenSCAD (STL
out). Use the one the user has. If they have none, build123d in a Python environment of its own is one command
to install; ask before installing anything. Do not hand-write a mesh.

Keep everything in the project, in a folder `enclosure` at its top:

```
enclosure/board.json     what pcbcraft said, as the script read it
enclosure/box.py         the box: what was decided at the top, the drawing below
enclosure/NAME-base.stl  each printed part, standing where it does when the box is closed
enclosure/NAME-base.step the same for a service or for a CAD program
enclosure/README.md      what was decided and why, the screws to buy, how to print or what to order
```

`example/box.py` in this skill is a working start: a tray and a lid around any outline, posts under the mounting
holes with screws from below, a lap joint, and tables for openings through the walls and the lid, windows and
cable entries. `example/view.py` makes pictures. Copy them, fill in what was decided, change the drawing where
the box wants to be another box. They are an example, not a limit.

The script reads `board.json` and takes every position from it by reference (`PART["J3"]`), never as a number
typed over. Put every decision in one block at the top with a word on where it came from.

Rules that hold for any box:

- **The board must go in.** Think the assembly through: with the lid off, can the board be lowered into the tray
  with its connectors hanging over the edge? An opening that reaches the joint is a slot the connector drops
  into. One that does not is a hole the board must be tilted into, and with two such on opposite sides it cannot
  be done.
- **Room.** 0.5 mm between the board's edge and the wall. Over the tallest part 1 mm; under the board the pins
  and 1 mm. A support touches the board only where the board is bare, on both faces.
- **A lap joint halves the wall.** Each half is a rim that must be printable: for a service count it among the
  locating features (JLC3DP asks more than 1.5 mm of those), for the user's printer three lines of the nozzle.
  A 2 mm wall cannot carry one; 2.8 to 3.2 mm can.
- **Screws.** Into nylon or FDM plastic a thread-forming screw holds in a pilot hole of about 0.8 of its
  diameter (2.5 mm for M3), in a post of at least twice the diameter, with five turns of bite and a millimetre
  of hole to spare. For a box that is opened often, or in resin, use heat-set or pressed inserts and take the
  hole from the insert's datasheet. Printed threads below M6 do not work.
- **Without mounting holes** the board lies on a ledge or on ribs of the tray and is pressed down by ribs or pins
  of the lid on bare places, and the lid needs its own hold: a snap, or screw posts beside the board.
- **An opening for a connector** is its body and 0.3 to 0.5 mm all round, from the datasheet's body, not the
  courtyard. The face of the connector should come within a millimetre of the outer surface. Where it sits
  deeper, widen the opening outside the face for the plug's grip (the connector's standard gives the largest
  grip: 12.35 x 6.5 mm for USB-C).
- **A cable** comes in through a round opening on the joint, half in each part, so that it drops in; one with a
  gland needs a full hole in one part and a flat wall around it.
- **A light** shows through a hole of its own size, through a light pipe, or through a skin of 0.4 to 0.6 mm in a
  pale plastic. A tube from the lid down to the light keeps two lights from mixing.
- **A button** on the board is reached by a cap that rides in a hole, or by a tongue cut into the lid (nylon and
  FDM plastic bend; resin breaks). A bare hole is for a pen.
- **Heat.** Ask what gets warm. A regulator or a radio in a closed box wants slots above and below it.

## 5. Check it

Write each printed part as its own STL file, standing where it does when the box is closed, and:

```sh
pcbcraft enclosure board.kicad_pcb enclosure/NAME-base.stl enclosure/NAME-lid.stl --process fdm
```

| Line | It says | Do |
|---|---|---|
| `solid` | closed and in one piece, the volume, the size | Anything else is not printable: an open surface, or several pieces in one file. Fix the drawing. |
| `thinnest` | the thinnest place found, and where | Measured from the middle of a face straight through, over a sample of faces: it finds thin rims and walls, not every sliver. Compare with the process. |
| `ridge` | the thinnest low ridge (1 mm high at most) standing on something thick | What engraved letters leave between their strokes. No wall, and not held against the process: too thin to print, it is left out. Raised letters this thin do not come out. |
| `process` | what the way of printing would not take | Fix it, do not argue with it. |
| `CLASH` | material where the board or a part's body is, and where | A real collision. Move the material. A body is taken in the shape its 3D model has at each height, so a knob's shaft goes through its hole; a part with a `Height` field is a box that high. |
| `near` | material inside the courtyard of a part that has no model | Not known either way. Get the body's real size and judge it yourself, and say that you did. |
| `room` | the least free height over and under the parts, and beside the board | Over and under: what you intended? Beside: the gap you drew. |
| `way` | for each connector, light, button and display: `open`, or how much material is before it | Every one the user wants reached must read `open`. Every `open` must be one the user wants. |

Exit code 0 means: every part a closed solid in one piece, no certain clash, nothing the process refuses. It does
not mean the box is good. The check knows nothing of plugs, cables, the order of assembly, strength, or how the
part lies on the printer.

Then look at it. Make pictures (`example/view.py`: the tray with the board in it, the lid lifted) and look at
them yourself before showing them: an opening on the wrong side shows at a glance. Show the user the pictures,
the check's output, and the list of what was decided.

## 6. Hand it over

- Write `enclosure/README.md`: what was decided and why, the parts and their volume, the screws or inserts to
  buy with their lengths, and either how to print (which face on the bed, material, no supports or where) or
  what to choose at the service.
- On the user's own printer: skill print slices the two parts with the printer maker's profiles, says how long,
  how many grams and what prints in the air, and sends them over PrusaLink when the user says so. In the box tab
  the same is the **Slice** button, with the material in the file (`"material": "PETG"`).
- The first print is a fit test. Say so, and say what to try: the board in the tray, every plug in its opening,
  the lid on, the screws in. What comes back (a tight joint, a hole too small) goes into the block of decisions
  at the top of the script as a corrected figure with its reason, not into the drawing as a patch.
- When the board changes, run the listing again, compare with `board.json`, run the script and the check again.
- Commit the folder to the project's repository when the user says the box is right. Ask first.

## What you must tell the user is not there

- `pcbcraft` does not draw the box and does not choose its form. The example draws one kind.
- The check sees the board and its parts as boxes. A part without a 3D model is its courtyard and a guessed
  height.
- Nothing checks that a plug goes in, that a cable bends, that the box can be assembled, or that it is strong
  enough to be dropped.
- The figures for the user's own printer are a start. Only a print on that printer settles them.
