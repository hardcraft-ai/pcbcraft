---
name: ddr
description: Lay out a DDR memory (DDR3, DDR3L, LPDDR2, one chip beside a processor) on a KiCad board with pcbcraft - the classes of the byte lanes, the clock and the address, command and control group with their impedance, each byte lane matched to its strobe and the address group held to the clock's length, the memory placed tight to the processor, each byte lane and the address group led along a corridor of its own on the layers the processor's hardware guide names, the lengths tuned into their windows and checked. Use when a board has a DDR memory chip, when the user asks how to route DDR, byte lanes, DQS, fly-by or length matching against a clock, or when a processor board (i.MX, STM32MP, a SoC) is about to be placed.
---

# DDR memory on a board

A DDR memory is the hardest part of most processor boards and the one with the least freedom: the processor's
hardware guide says which layers, which impedance, which lengths, and the board follows. Read the guide first and
take its figures; where a figure is not in it, say so and ask, never invent one. pcbcraft does the clerk's work:
classes, corridors, lengths, the check.

## The groups

A DDR3 interface with one 16-bit chip is four groups. Each gets a class of its own:

| Group | Nets | Held to |
|---|---|---|
| Byte lane 0 | DQ0–DQ7, DM0, DQS0 pair | its strobe DQS0 |
| Byte lane 1 | DQ8–DQ15, DM1, DQS1 pair | its strobe DQS1 |
| Clock | CK pair | itself (the pair within a fraction of a mm) |
| Address, command, control | A*, BA*, RAS, CAS, WE, CS, CKE, ODT | the clock: a window below the clock's length |

The lanes are matched each to its own strobe, not to each other: lane 0 may be 10 mm longer than lane 1. That is
what `against` is for: the strobe is the lane's clock.

```json
{"classes": [
  {"name": "DDR_LANE0", "z0": 40, "layers": ["F.Cu", "In2.Cu"],
   "nets": ["/DDR_DQ0", "/DDR_DQ1", "/DDR_DQ2", "/DDR_DQ3", "/DDR_DQ4", "/DDR_DQ5", "/DDR_DQ6", "/DDR_DQ7", "/DDR_DM0", "/DDR_DQS0_P", "/DDR_DQS0_N"],
   "pairs": [["/DDR_DQS0_P", "/DDR_DQS0_N"]], "within": 0.1,
   "against": [{"nets": ["/DDR_DQ?", "/DDR_DM0"], "clock": ["/DDR_DQS0_P", "/DDR_DQS0_N"], "from": -1, "to": 1}]},
  {"name": "DDR_CLK", "zdiff": 80, "nets": ["/DDR_CK_P", "/DDR_CK_N"], "pairs": [["/DDR_CK_P", "/DDR_CK_N"]], "within": 0.1},
  {"name": "DDR_ADDR", "z0": 40,
   "nets": ["/DDR_A*", "/DDR_BA*", "/DDR_RAS", "/DDR_CAS", "/DDR_WE", "/DDR_CS*", "/DDR_CKE", "/DDR_ODT"],
   "against": [{"nets": ["/DDR_A*", "/DDR_BA*", "/DDR_RAS", "/DDR_CAS", "/DDR_WE", "/DDR_CS*", "/DDR_CKE", "/DDR_ODT"],
                "clock": ["/DDR_CK_P", "/DDR_CK_N"], "from": -5, "to": 0}]}
]}
```

The figures here are placeholders for the guide's. A name with `*` or `?` stands for every net it matches (`/DDR_DQ?`
is DQ0–DQ9: list a lane's nets one by one where the next lane's would match too). The names must be the board's: `pcbcraft classes BOARD --nets`
lists them. Write the file, then `pcbcraft classes BOARD --apply ddr.json`; `pcbcraft classes BOARD` shows the
classes, their widths worked out from the build-up, and the windows. See the netclasses skill for impedance and
how matches and windows are written into the rules.

## Layers before routing

The guide says how many layers and which carry the lanes; a DDR3 under a 0.8 mm ball field needs four at the
least, with an unbroken ground plane next to every layer a lane runs on. Set the build-up first (board-setup
skill, `pcbcraft layers BOARD N`). A supply on a plane layer under the memory (VDDQ, VREF) goes as an island:
`pcbcraft planes BOARD --island In3.Cu:/DDR_VDDQ:X0,Y0,X1,Y1`.

## Placing

The memory goes as close to the processor as the courtyards and the decoupling allow, turned so that its byte
lanes face the processor's DDR balls: the shorter the lanes, the less there is to match. Lock the two once they
stand (`pcbcraft lock`), so that a later placing does not move them.

## Routing: all of it in one run first

Route the memory before the rest of the board, while the ball fields are empty: a plain track or a via of another
net between the balls closes the way of a whole byte. Then try the simple thing first, on a copy: every DDR net in
one `--link`, the strobes and the clock with them. The router settles among them who gives way, which no order
chosen by hand does.

```sh
pcbcraft route BOARD --link /DDR_DQ0,/DDR_DQ1,…,/DDR_DQS0_P,/DDR_DQS0_N,…,/DDR_CK_P,/DDR_CK_N,/DDR_A0,…,/DDR_ODT -o one.kicad_pcb
pcbcraft tune one.kicad_pcb -o tuned.kicad_pcb
pcbcraft check tuned.kicad_pcb --json     # "unconnected", "skew" and "against": the lines of the plain check are cut short
```

Judge it by three things, not by the open links alone:

- **Open links** of the DDR nets.
- **Lengths** after `tune`: how many nets are outside their window still, and which way. Many too long in one byte
  mean a strobe that came out shorter than its data: it is the strobe that wants a longer way.
- **The pairs**: `--link` lays the two lines of a pair each for itself. Look whether they run side by side
  (`pcbcraft render`); a clock that does not is laid anew with `--pair`.

What this gave on one board (a processor with a 0.8 mm ball field and one 16-bit DDR3L chip, six layers, nothing
else routed): the one run left one signal net open in 16 s, the groups one after another below left seven to
twelve. But after `tune` 18 of its nets were still outside their windows, and laying the clock, or the clock and the
strobes, as pairs first left the clock's resistors and one strobe line open. So the one run is where to start, not
a finished memory: keep it when what is left can be put right by hand or net by net, and go on group by group
where a byte or the address group does not come within its window. With the rest of the board's copper in place it left
five open, the groups more than twenty: another reason to route the memory first.

## Routing, group by group

Where the one run does not do, lay each group along a corridor of its own, named so that every later routing of the
board lays it first:

```sh
pcbcraft route BOARD --pair /DDR_CK_P,/DDR_CK_N
pcbcraft route BOARD --link /DDR_DQ0,/DDR_DQ1,/DDR_DQ2,/DDR_DQ3,/DDR_DQ4,/DDR_DQ5,/DDR_DQ6,/DDR_DQ7,/DDR_DM0,/DDR_DQS0_P,/DDR_DQS0_N \
    --corridor X1,Y1,X2,Y2 --on F.Cu,In2.Cu --name LANE0
pcbcraft route BOARD --link /DDR_A0,/DDR_A1,…,/DDR_ODT --corridor … --on In2.Cu,B.Cu --name ADDR
pcbcraft corridors BOARD            # the corridors kept with the board
```

A path may start or end in a ball field: where the bundle cannot be led along it over the other balls, it ends
at the field's edge (`field` line) and the routing takes each line from there to its ball; a channel without
balls is used as given. The clock pair runs between the SoC and the memory; its terminating resistor and a probe on it are joined
afterwards by plain tracks. `--link` takes the nets by their names, one by one (no wildcards). `--name` keeps a corridor that was laid (one refused is not kept); a pair routed
without one is not kept, so route the clock first and lock it (`pcbcraft lock`) before the rest.
The strobes go in their byte's bundle, in the `--link` list with its data lines, not as a `--pair` of their own
first: a strobe pair laid before its byte takes the room the byte's corridor needs at the chips' edges, and the
bundle then finds its way blocked by it. Only the clock is laid as a pair before the lanes.
A corridor kept with the board (`--name`) holds its strip, a bundle wide along its path outside the ball fields,
against every later `--link` and `--pair` of other nets, laid or not (`corridor … is kept` line): where the clock
and a byte want the same room between the chips, the byte gets it and the clock goes round its strip.
`--no-corridors` lets a run through; `--avoid X1,Y1,X2,Y2` keeps a single run out of a box.

Out of a ball field the lanes come between the balls; `--in-pad` puts a lane's via into its ball where the field
is too dense for that (see the pcbcraft skill). A group wider than one layer's corridor is cut across onto the
next layers of `--on` (the `layers` line); a group that must go to the other layer on the way, or come out in
another bit order at the memory, changes layer at one place (`--change-at X,Y --on L1,L2`). Clock first, then the lanes, then the address group: the address
window is the clock's length, so the clock must be there.

Look at each group before the next (`pcbcraft render BOARD --at X,Y`); route the rest of the board afterwards
with a whole `pcbcraft route BOARD`, which lays the kept corridors first and the rest round them.

## Lengths

```sh
pcbcraft check BOARD      # names each net outside its window, and the lane or pair it belongs to
pcbcraft tune BOARD       # meanders the short ones into their windows
pcbcraft check BOARD
```

A net longer than its window allows is not tuned shorter. Where the clock or strobe is what is short, `tune` makes it
longer instead, its pair together, and says so (`clock … longer`): only if that leaves fewer nets outside, counted over
every group held against that clock. What is named `(longer)` after that is to be routed more directly.
Tune the clock pair before the address group, as the window follows it.

## Two chips or more (fly-by)

Two chips side by side on one interface share the address group as a fly-by: one line from the processor past
each chip in turn, ending at a termination. Draw the corridor from the processor's pads past the chips to the
termination resistors, on a layer the chips' balls are not on (an inner layer under them), and name both layers:

```sh
pcbcraft route BOARD --link /DDR_A0,/DDR_A1,… --corridor X1,Y1,…,Xn,Yn --corridor-width 14 --on In1.Cu,F.Cu --name ADDR
```

The parts the path passes are taps: the bundle is laid from end to end past them, its lanes spread out by each
chip, and each ball of the group gets a via on its own lane across from it and a stub to the ball. A `fly-by`
line per chip tells how many got one and the longest stub; balls a straight stub cannot reach (one behind
another in the field) are joined by the router afterwards, and a `stubs` line gives their length. Keep the stubs
short (the hardware guide gives a limit): the path close along the chips. The chips are passed in the order the
path comes to them.
