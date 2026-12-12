---
name: placement-groups
description: Agree with the user which parts of a KiCad board are placed together as groups (a regulator with its capacitors and inductor, a chip with its decoupling and crystal, a connector with its ESD array, series resistors and level shifter, a relay with its driver and diode) and which connectors stand at which edge of the board, and write that into the schematic as the fields PCBCraft Group and PCBCraft Edge, which the placer, the schematic view and the board view all read. Starts from pcbcraft groups, which proposes groups and edges with the reason for each part; the judgement of what belongs together is made with the user. Use before a board is placed, when the user wants parts kept together or a connector at an edge, asks why the placer pulled parts apart, wants to see or change the groups, or says "group these", "this goes to the left edge", "keep the regulator tight".
---

# Placement groups

A board places well when the parts that work together lie together: the switching loop of a regulator short, a
chip's decoupling at its pins, the protection of a connector at the connector. The placer cannot know all of that
from the nets; the user knows it, and you know a great deal of it from what the parts are. This skill turns that
knowledge into two fields of the schematic's symbols, so that it is said once and holds for every later placement:

| field | value | means |
|---|---|---|
| `PCBCraft Group` | a name, one word | the parts of one name are placed together, round their anchor |
| `PCBCraft Group` | `none` | never put in a group by a proposal |
| `PCBCraft Edge` | `top`, `bottom`, `left`, `right` | the part stands at that edge, facing out |

A group's anchor is the part bound to an edge, else a connector, else the part of most pins (between two of a kind,
the one of more pins, then the lower reference). A locked part may be an anchor: the others gather round it where it
stands. The placer pulls each
member to the anchor (at a pin they share) and fetches the members back after it has made room; a part bound to an
edge goes to that edge before anything its component class wishes for.

Work in this order. Nothing is written into the schematic before the user has agreed it.

## 1. What is there, and what is proposed

```sh
pcbcraft groups board.kicad_pcb
```

It reads the groups from the schematic (what is set there counts at once) and says on a `board` line whether the
footprints carry them yet. It lists what the schematic sets already (`set`, left as it is), the parts in no group
with their values (`alone`: look at each), then the proposed groups, each part with why it
joins (`serves U8 pin A3`: a capacitor at a supply pin; `both its signal nets go to J4, a connector: it sits by it`),
and the connectors drawn at an edge. `--json` gives the same to read. `--share 0.8` (how much of a small part's
signal nets must go to one part) and `--conn 0.4` (how much to a connector) make it bolder or shyer.

Read what the parts are before you judge: the values are in the proposal and the `alone` line, `pcbcraft follow
board REF` follows a part's signals out to where they end. What a part is decides more than its nets: the
arithmetic misses a relay's transistor whose gate comes from the MCU, or a flyback diode that is locked.

## 2. Judge each proposal

The proposal is arithmetic on the nets. Check it against what the parts do:

- **Keep together, tight**: a switching regulator, its input and output capacitors, its inductor and the feedback
  divider (the loop that carries the switching current is the one thing that must be short); a crystal with its
  load capacitors at the chip; a chip with the capacitors at its own supply pins; a relay with its transistor and
  flyback diode; an LED with its resistor.
- **At the connector**: ESD arrays, series resistors, common-mode chokes and filters of the lines that leave the
  board; a level shifter or a transceiver whose other side is the connector (RS-485, CAN, USB).
- **Not a group**: bulk capacitors shared by a whole rail, pull-ups of a bus many chips share, test points, mounting
  holes, parts that only share ground or a supply. A group of more than a dozen parts is two groups, or a sheet.
- **Between two anchors** (a level shifter between a connector and the MCU): it goes where its fast or noisy side
  is; ask when it is not clear. A protection part shared by two connectors goes with the one whose lines are
  longer or more exposed; two connectors of one bus (two I2C headers) may be one group.
- **Pull-ups**: of a bus between two parts, with the part that is the master (the MCU); of a bus many chips share,
  in no group.
- Give each group a name that says what it is: `buck`, `ldo-3v3`, `usb-in`, `rs485`, `shifter-j1`, `mcu`.
- **Edges**: which connectors go to which edge is the user's (the enclosure, the cable, the hand). Propose what
  the board as drawn says, and ask.

## 3. Show it and ask, in one message

A short table: each group with its name, anchor, members and one line of why; then the edges. Say what you changed
from the proposal and why (`C14 left out: 100 µF bulk on the whole 3V3 rail`). Then ask: these groups and edges, any
to change, merge or drop, any part to keep out (`none`)?

## 4. Write what was agreed

```sh
pcbcraft schematic group board.kicad_sch buck U8 L1 C9 C10 C11 C12 C16
pcbcraft schematic group board.kicad_sch none C14        # kept out of every proposal
pcbcraft schematic group board.kicad_sch --remove R8      # out of its group
pcbcraft schematic edge  board.kicad_sch J1 left          # none frees it
pcbcraft fields board.kicad_pcb                           # the fields onto the footprints
```

`schematic group` and `edge` say what the group (or edge) now is; `pcbcraft groups board.kicad_pcb` shows all of
it, with a `board` line until `fields` has carried it over. `fields` writes the board itself only for a project of
the workspace (`pcbcraft adopt FOLDER` takes a project in, as copies); for a board elsewhere it writes a new file
with `-o OUT.kicad_pcb`. It brings every field of the symbols over, not only these two (a datasheet link changed in
the schematic comes along), as KiCad's update from the schematic does.

Each part is found on whichever sheet it is drawn. The fields are hidden on the sheet. `pcbcraft groups` prints
the commands for its whole proposal; run the ones agreed, with the names agreed, not all of them blindly.

The user can do the same by hand in the schematic view of the editor (the PCBCraft extension): pick parts
(Shift-click adds), and a panel at the bottom offers a name (the group they share, else the connector's or the
biggest part's), `G` to type one, Enter or **Group** to write it; **Take out** and **Keep out** do `--remove` and
`none`; with one part picked, the edge buttons bind it. The view runs the same `pcbcraft schematic group / edge`
and draws the sheet again. When the user says "I grouped these in the view", read them back with
`pcbcraft groups BOARD` rather than asking.

## 5. Place and look

Place as usual (skill pcbcraft). The app shows what was set, in one colour per group on both sides:

- schematic: a dashed frame round each member, the name and size on the anchor, faint lines to the anchor;
- board: a group whose parts lie close is one region with its name; a group spread over the board is its parts'
  outlines tied to the anchor by lines, which show how far it is spread; pointing at a group in the legend lights
  its parts;
- edges: an arrow out of the part, whole when the part stands at its edge, red and broken while it does not.

A group still spread after placing, or a red arrow, is the thing to talk about next: a member that belongs to two
groups, an anchor locked in the wrong place, an edge too crowded for every connector the user wants there.
Change the fields and place again; the schematic keeps what was decided.
