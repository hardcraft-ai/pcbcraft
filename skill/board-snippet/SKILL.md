---
name: board-snippet
description: Cut a piece of a KiCad board that can be shown to others - the parts round the place where pcbcraft fails, with their copper, pads, courtyards, zones, layers and rules, and every name replaced (nets, references, values, footprint names of one's own, texts, schematic links) - check that the fault still happens on the piece, check that nothing of the owner is left in it, and hand it over for a bug report or a question. Use when a fault happens only on a real board that may not be shared, when the user wants to attach "a model of the situation", a minimal example, a reproducer or a test case to an issue, or asks how to share a board without giving it away.
---

# A piece of the board that can be shown

A made-up board often does not bring a fault on: what does it is the real board's crowd of pads, its rules and
its copper. `pcbcraft snippet` cuts the real board down to the place where it happens and replaces every name,
so that the piece can go with a report without giving the board away. The owner reads the piece before it goes:
it is their board, and their yes.

## 1. Where it happens

From what failed, find the place:

- A crash names a net, a part or a point in its message or in the lines before it (`route` prints the net it was
  laying, `check` the place of a fault). A crash report (see the bug-report skill) has the command.
- A wrong result is somewhere on the board: the parts or the point where it shows.
- When nothing names a place, start from the whole board (no `--around`, no `--at`) and narrow it in step 3.

## 2. Cut it

Always on the board's own file read, written to a new file (`snippet` never writes the board itself):

```sh
pcbcraft snippet BOARD.kicad_pcb --around U3,U7 --margin 3 -o piece.kicad_pcb --map piece-names.json
pcbcraft snippet BOARD.kicad_pcb --at 41.5,22 --margin 5 -o piece.kicad_pcb
pcbcraft snippet BOARD.kicad_pcb -o piece.kicad_pcb              # the whole board, renamed
```

What it keeps: every part that reaches into the window (whole), the tracks and vias that lie within the piece,
the zones cut to it, the layers and build-up, the design rules and the net classes (bound to the new net names in
`piece.kicad_pro`), the pads with their shapes and settings, and the footprint drawings the tool reads (courtyard,
copper, mask, paste, board edge). The piece's outline is a rectangle round it; it is moved to (10, 10).

What it replaces: nets become `GND`, `VCC1`… for grounds and supplies (the tool reads them by those names) and
`N1`, `N2`… for the rest; references keep their letters (`U1`, `C4`); values that are only a quantity (`100n`,
`4k7`) stay, others become the letters; footprint names from KiCad's libraries stay, others become
`Snippet:QFN_3` (the kind and chip size kept, since the tool reads them).

What it leaves out, and says so: texts and drawings on the board and in footprints, the title block, fields,
3D models, pin names, schematic links, the custom rules file. When a fault needs a custom rule, write that rule
again with the new names.

`--map` writes which new name was which old one, for the user's own use (to read the result of the piece against
the board). It never goes with the piece. `--hide-classes` renames the net classes too, when their names say
something (`snippet` lists the names it kept).

### Point at it

A note on the piece shows the reader where to look, without words in the report about where the place is:

```
pcbcraft snippet BOARD.kicad_pcb --around U3 -o piece.kicad_pcb \
  --note "U3.7: the stub out of this pad is left dangling" --note "40,22,46,25: the stub runs into this keep-out"
```

Each `--note 'PLACE: TEXT'` draws a ring round the place (a box round an area), a line and the words on the drawing
layer (Dwgs.User), where no check and no command of pcbcraft or KiCad looks: the fault stays as it was. The place is
named as in the project's notes (`pcbcraft notes`): a part `U3`, a pad `U3.7`, a net, a point `X,Y` or an area
`X0,Y0,X1,Y1`, all of the board as it is; `snippet` moves them with the piece. `--notes all` puts the project's own
open notes that fall on the piece there too (`--notes N3,N5` those only), so a decision or a warning about the place
goes with it. Write the words in the piece's terms ("the stub", "the second pad"), not with the board's names: the
leak check reads the notes too, and an old net, value or reference in them is listed as `LEFT IN`.

## 3. Does it still fail?

Run the command that failed on the piece, the same way. Because the piece has an outline of its own and less round
it, a fault can go away:

- It fails the same way (the same place in the code, the same kind of wrong result): go on to step 4.
- It does not: make the window larger (`--margin`), take in the parts on the other end of the nets involved
  (`--around` with more references), or cut the whole board. A fault that needs the whole board is told so in the
  report.
- Then narrow it: a smaller margin, fewer parts. The smaller the piece, the quicker the fault is found, and the
  less of the board is shown. Stop when it would no longer fail.

## 4. Before it goes

- `snippet` checks its own text for the board's names and says `checked  no name of the board is left` or lists
  them (`LEFT IN`): a listed name means the piece does not go as it is. Tell the user which, and find out why
  (a name inside a field the tool does not know).
- Show the user what the piece is: its size, how many parts, nets, tracks, which class names stay. Shapes say
  something too: an expert may know a well-known chip by its pads, or a board by its outline. A piece round
  the fault shows much less than the whole board. The user decides whether it may go.
- Open the piece in KiCad when there is a doubt: it is an ordinary board file.

## 5. With the report

Attach `piece.kicad_pcb` and `piece.kicad_pro` (with its notes pointing at the place) to the issue (or paste the board inline in a fenced block when it is
short), with the command that fails on it, what it printed, and what was expected. The bug-report skill
has the rest of the report. Send nothing without the user's yes, and never the map.
