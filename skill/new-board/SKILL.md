---
name: new-board
description: Start a new circuit board with the user as a conversation before anything is placed or routed - ask the first measures (size, shape, what is fixed at the edges, how high, what box) and choose a roomy size when none is given, then go through the checklist of what makes a board routable one point at a time (the area used, packages and their pitch, layers, track widths, signal layers and their directions, the routing grid, narrow passages of the outline, room round fine-pitch parts, holes for the fixing screws), check that the whole makes sense, and write the decisions down before the first place and route. Use when the user starts a board from a schematic, says "new board", "let's lay this out", "make a board of this", asks what size a board should be, or when a board is about to be placed for the first time.
---

# A new board

A router stuck in knots round one part costs hours and ends in narrow track; a package, a layer or a millimetre of
outline settled before the first run costs a minute. So a new board starts as a conversation: you read what there
is, ask what only the user knows, go through the checklist below with figures, and place and route only when the
user has agreed. Talk in the user's language; keep each step short: what you found, what you propose, a question.

The board must be in the workspace for commands to write it and for notes to be kept: take the project in first
(`pcbcraft adopt PROJECT`, or `pcbcraft new` there). A board outside it is only read, and written with `-o`. Every
command that writes saves a restore point, so nothing agreed here is final (`pcbcraft points`, `pcbcraft restore`).

## 0. The skills this work leans on

Read them before the first command and work the way they say, not from memory: `pcbcraft` (the commands),
`schematic`, `part-lookup` (every part with a function of its own is asked of SourceCraft first: a debug connector,
a regulator, a crystal), `netclasses`, `board-setup`, `placement-groups`, `logic-header` (headers and test points
to measure at), `jig`, `part-models`, `emc`, and `ddr` for a board with DDR memory. The skills folder shows which
are installed. When a step of this skill is covered by another skill, load that skill at that step.

## 1. Read what there is

```sh
pcbcraft erc board.kicad_sch           # the schematic must be clean first (the pcbcraft skill: The schematic first)
pcbcraft new board.kicad_sch           # the board file: every footprint and net, nothing placed
pcbcraft info BOARD                    # parts, nets, layers, rules, classes; how full the board is (fill)
                                       # and the finest pitch, with the parts that have it
pcbcraft packages BOARD                # each part's package and size
pcbcraft classes BOARD                 # the net classes and their nets (the netclasses skill sorts them)
```

From these, note for yourself: the parts with the finest pitch (`info`'s `pitch` line), the nets on them and their
classes, the connectors and what must stand at an edge, and how full the board is (`info`'s `fill` line: the share
of the room inside the outline that the parts' courtyards take, on the front and on the back, the fuller side
counted). When a line `tight` or `FULL` follows it, say so before anything else is discussed, with the three ways
out it names: a larger board (it gives a size), smaller packages for the largest parts (it names them), or parts
moved to the emptier side. `FULL` (a tenth of the room free or less) is no board to place: the size or the packages
change first. On `tight` the user may go on, knowing that tracks and vias will have little room. A board that
comes without a schematic (one drawn by hand, or made up with `pcbcraft synth`) skips `erc` and `new`; say that
parts and nets are then as the board file has them. Without a `.kicad_pro` beside it the board has KiCad's default
rules and no classes: say so, since every figure below rests on them.

## 2. Ask the first measures

Ask, in one message:

- the size and shape, if they are fixed (a box, a slot, a panel to fit), and how high the parts may stand;
- what is fixed: connectors at an edge, mounting holes, buttons and lights where a lid has its holes, an antenna's
  free corner, a sensor's place;
- cut-outs, slots, islands and tongues the outline must have, and why;
- the corner radius, when a box gives one (`place --corner R`); otherwise say that the corners are rounded by 3 mm, less
  on a small board, and that `--corner 0` leaves them sharp;
- how the board is fastened: screws and their size (M3 when nothing is said), or something else.

When the user gives no size, choose one yourself, roomy: the parts' area at a fifth to a quarter of the board
(`place --fit --utilization 0.2 --style grid`), the edges' length from the connectors that must stand on them.
`--fit` draws a new outline round the result: it may come out smaller than an outline the board had, so say the
size before and after. A board's area costs nothing until the fab's price changes with it: `pcbcraft quote BOARD
--prices` asks the fab (it goes out to the fab's site; say so) and shows at which size the price steps. Never
pack the parts into a small board to save area that is free.

## 3. The checklist

One point at a time, each with the figures you found and a proposal; the user says yes, no or something else.

1. **Is the area used well?** Parts spread over the board in groups with streets for the tracks between them, not
   packed into one end. `place --style grid` lays them in rows on a metric grid.
2. **Is there room for a coarser package?** For every part at 0.5 mm pitch or finer whose nets have classes wider
   than its pads: the same chip in a coarser package (QFN 0.5 mm to LQFP 0.8 mm), or one with spare pins so that the
   used ones stand apart. Unless the user has fixed the chip's exact version, look at the other versions of its
   family too: the pins may be laid out anew, and the firmware follows the chip. A euro or two is the usual price.
3. **Are there layers enough?** From 4 to 6 copper layers costs little at most fabs; 8 is not forbidden. Give the
   price of each (the board-setup skill, `pcbcraft quote`) before anything is narrowed to fit fewer.
4. **Are tracks wider than they need be?** A class wider than its current or its purpose asks only eats room
   (the netclasses skill sizes them). Narrow track is acceptable only where it leaves a small pad.
5. **Are there signal layers enough, and do their directions alternate?** Each signal layer its own main direction
   (horizontal, vertical, the diagonals), so that crossings change layer through a via instead of going round
   (the board-setup skill sets them).
6. **Does the routing grid suit the parts?** Most fine pitches are metric now: at 0.5 and 0.8 mm every pad can
   stand on a 0.1 mm grid, at 0.65 mm every other one (all on 0.05 mm); inch pitches are mostly coarse and have room
   inside their pads. Where a part comes in several packages, prefer a metric one that suits the grid. `place`
   snaps the parts it moves to the grid (`--snap`, the grid `route --grid` will use); `pcbcraft snap BOARD` does
   the same to a board that is placed already, without placing anything again.
7. **Are the narrow passages of the outline wide enough?** For a tongue, bridge or neck of the board: add up the
   tracks and clearances of every net that must cross it, per layer, plus the edge clearance on both sides. Widen it
   in the outline when they do not fit; outlines drawn by guess are the usual cause.
8. **Is there room round the fine-pitch parts?** About the class's track and clearance for every pin on a side,
   and a ring beyond for the vias; move the neighbours out if they stand closer (`pcbcraft room BOARD REF`).
9. **Are there holes for the fixing screws?** A hole near each corner, about 4 mm from both edges
   (`MountingHole:MountingHole_3.2mm_M3` for M3), unless the user has said that the board is held another way.
   Put them in the schematic before placing (`pcbcraft schematic add FILE Mechanical:MountingHole --ref H1
   --footprint MountingHole:MountingHole_3.2mm_M3`), move them to their corners first and lock them
   (`pcbcraft lock BOARD H*`), so that parts and tracks keep clear of them. Where a connector takes a corner, the
   hole goes to the nearest free place at the edge: say where it went. Test loops and other small parts give way
   to the holes, not the other way round.

## 4. Does the whole make sense?

Before placing, look for what does not add up, and say it plainly:

- the parts' area is more than half the board, or the board is far larger than anything asks (the box?);
- a part is outside the outline, a connector away from every edge, a mounting hole under a part, a board with no
  hole for a screw and nothing said of how it is held;
- a class wider than the pads of many of its pins, or a supply class too narrow for its current;
- more layers than the nets need, or too few for the pins per square centimetre of the densest part;
- an inner layer with nothing on it, a four-layer board without a ground plane;
- a product sold with a cable, a fast clock or a radio, and nothing said yet of what its EMC tests ask of the
  layers, the edges and the connectors (the emc skill goes through it, before placing);
- a via larger than the room between the pins of the finest part;
- parts without a footprint, a number to buy, or a 3D model where the height matters (the part-models skill);
- anything outside the fab's limits (`pcbcraft check BOARD` says so).

Each point as one line: what is wrong, why it matters, what you propose.

## 5. Write it down, then place and route

When the user has agreed, write each decision as a note of the project, with its reason:

```sh
pcbcraft notes BOARD --add "MCU in LQFP-32 0.8 mm instead of QFN 0.5: supply and signal classes need room to spread" --kind decision
```

Then apply what was agreed (layers, classes, outline, packages in the schematic and `pcbcraft update`) and run
the usual sequence of the pcbcraft skill: `place` (with the style and size agreed), `check` (no part on another,
none outside the outline), `route`, `check`. Show the result with its figures: `check`'s first line says how many
links are missing ("open" in `route`'s words) and how many faults of each kind. When links stay open, come back to
the checklist before trying routing parameters.

Before the manufacturing files (`pcbcraft fab`, `pcbcraft release`) the routed board goes through the emc skill,
every time (the pcbcraft skill: EMC before the fab files).
