---
name: placement-plan
description: Agree with the user, before a board is placed, on the plan the placer follows - which parts belong together and move as one (a regulator and its capacitors, a level shifter by its connector, ESD parts and series resistors by the connector they guard), which parts sit on which board edge (connectors facing out), which stay where they are (locked) - proposed from the board's nets, shown as a short list and a picture, changed by talking, then given to the placer as a plan file. Use when a board is about to be placed automatically, when the user asks how the parts will be grouped or why a part landed far from its connector, wants a connector on another edge, or wants parts kept together or apart.
---

# The placement plan

Draft, for the GPU placer spike (`spikes/gpuplace`): the commands below are the spike's; when the GPU stage
becomes a `pcbcraft` command they take its form. The plan is a text file the placer reads; you propose it, the
user changes it by talking, nothing is placed before they agree.

## 1. Propose

```sh
sh spikes/gpuplace/run.sh BOARD --mplace 0.8 --mconn 0.4 --tetris --edges-as-drawn \
   --plan-out plan.txt --gens 0 --quick 0 --out OUT
```

- `--mplace 0.8`: a small part (8 pins or fewer) joins the part that takes 80 % or more of its own nets
  (ground and supplies left out), and so does a capacitor tied to the pin it serves.
- `--mconn 0.4`: a part of up to 32 pins joins the connector that takes 40 % or more of its own nets (a level
  shifter, an ESD array, series resistors by their connector). Connectors and switches only gather.
- `--edges-as-drawn`: connectors that lie at an edge now are bound to it. On a new board there is no
  "as drawn": ask (step 3).

`plan.txt` has one line per macro with the values of its parts, one per edge, one of locked parts.
`OUT/macros-as-drawn.svg` shows each macro laid out round its anchor.

## 2. Show it

Not the file: a short table in the user's language, one row per macro, then the edges and locks. For example:

| group | parts | why |
|---|---|---|
| J1 ATTENUATOR | U5 level shifter, D2 D3 ESD, C20 | U5's signals go to J1 |
| U8 buck-boost | L1, 8 capacitors | its coil and capacitors |
| U1 MCU | 4 decoupling caps, R5 R7 pull-ups | |

| edge | connectors |
|---|---|
| top | J2 J4 J5 J11 |
| bottom | J6 J8 J10 |
| left / right | J1 / J9 USB |

Locked: K1 K2 (relays), D7 D11 C5.

Say in one line what you would question: a big group (it packs badly), a part pulled to the MCU that
belongs to a connector, a connector with no edge.

## 3. Ask

Only what the nets cannot tell, in one message:

- Which connectors go on which edge, and facing which way? Are some at fixed places (a housing, a panel)?
- Parts that must stay where they are (mounting holes, relays under a cover, a display)?
- Parts that must be near each other or apart (a crystal by its chip, a switcher away from the radio)?

What the person wants to keep for good belongs in the schematic, as fields of the symbols; KiCad
carries them to the board on *Update PCB from schematic*, and every later run reads them:

| field | value | means |
|---|---|---|
| `PCBCraft Group` | a name | the symbols with the same name are one macro |
| `PCBCraft Group` | `none` | never put in a macro by the inference |
| `PCBCraft Edge` | `left`, `top`, `right`, `bottom` | bound to that edge |

A group's anchor is its part bound to an edge, else its part of most pins. The edge a component class
wishes for counts as `PCBCraft Edge`. KiCad's own lock is the lock. The plan file goes before the
fields, and the fields before what is inferred; `plan.txt` says on each line where it came from
(`plan`, `schematic`, `inferred`, `as drawn`). Offer to write an agreed change into the schematic, so
that it need not be said again.

## 4. Change and run

Edit `plan.txt` as agreed (move a part from one `macro` line to another, drop a line, `macros none`,
`edge J9 right`, `lock K1 K2`) and place from it:

```sh
sh spikes/gpuplace/run.sh BOARD --plan plan.txt --tetris --gens 20 --quick 8 --keep 3 --out OUT
```

A name the board does not have stops the run with the names listed. Show the best boards and the quick
routing figures (cells still overlapping after five rounds: lower is easier), and ask whether to change the
plan again.
