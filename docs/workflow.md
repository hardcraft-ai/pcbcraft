# The work path in detail

This is the path PCBCraft is built around: what the tool does, what you decide, and what is planned.

## 0. The project in the workspace

All work happens in your workspace, where every project is a git repository of its own. An existing KiCad project is
taken in with `pcbcraft adopt FOLDER`: a copy, with a record of where every file came from; the old folder is not
changed, then or later. From there on the project goes by its name (`pcbcraft place widget`). The details are in
[workspace.md](workspace.md). The examples below write file names; in the workspace the project's name does the same.

## 1. Schematic in KiCad

Draw the schematic as usual, and let KiCad's electrical rules check pass before going on:

```sh
pcbcraft erc board.kicad_sch
```

`pcbcraft new` runs the same check and makes no board from a schematic with errors. An open pin or a net that nothing
drives is not found again by placing and routing; it only costs the work. A pin that is meant to stay open takes a
no-connect flag in the schematic. When you have looked at the errors and they are as you want them, `--accept-erc`
makes the board all the same; the app asks instead.

What PCBCraft takes from the schematic:

- **Footprints** of every symbol.
- **Net classes**: each class gives its nets a track width, a clearance and a via size (power, RF, and so on).
- **Hierarchical sheets**: parts of one sheet are kept together by the placer.
- **Fields**: a field named `LCSC` carries the supplier part number into the bill of materials. A manufacturer's
  part number (`MFG_PN`, `MPN`, `Manufacturer_Part_Number`) is what the part search looks for first.

## 2. Parts

`pcbcraft parts board.kicad_pcb` finds a part to buy for every part on the board from JLCPCB's part search, with a
policy you choose:

- `--policy cheapest` (default): a part from the maker's basic library when one fits, then the lowest price,
- `--policy stocked`: only parts that are plentiful in stock, the ones least likely to run out,
- `--policy best`: the tightest tolerance and the best temperature stability (C0G before X7R before X5R),
- `--passive-size 0402`: one package size for small resistors and capacitors. Current shunts (below 1 Ω), bulk
  capacitors (4.7 µF and up), inductors and parts already in 1206 or larger keep their package.

A part the maker does not have, or has none of in stock, is looked up at DigiKey: by the DigiKey number the schematic
carries (`DK_PN`), by the manufacturer's part number, or by the value when that is a part number. This needs your own
DigiKey API key; without one a DigiKey number from the schematic is passed on unchecked. The supplier is written into
the board (`Supplier`) and into the bill of materials.

The search is asked slowly, one part every few seconds, and the answers are kept on disk for a week. `--apply` writes
the sure matches into the board as the `LCSC` field, and exchanges footprints where the size changed. Lines marked
`?` are for you: out of stock, or a part whose name only resembles the one asked for. Connectors, switches and
mechanical parts are not searched at all.

## 3. Board from the schematic

`pcbcraft new board.kicad_sch` asks KiCad for the netlist and builds a board file from the footprint libraries
installed with KiCad and those in the footprint library tables. Each footprint keeps its link to the schematic symbol,
so KiCad's "Update PCB from Schematic" still works afterwards.

### Net classes

Before placing and routing, the nets are sorted by what they carry: pairs with their impedance, radio lines,
supplies sized for their current, fast digital lines, analog lines, plain signals. The parts are sorted too, into
component classes (analog, fast, radio, mixed), so that the placer can keep analog and radio parts away from the
fast ones. The sorting is a judgement from the schematic, made by you or by an AI working with you; the arithmetic and the bookkeeping are `pcbcraft calc` and `pcbcraft classes`. See
[netclasses.md](netclasses.md), and [the skill](../skill/netclasses/SKILL.md) for the method. Set the layer build-up
and the planes first: every width for an impedance follows from them.

### Planes

On a board of four layers or more, inner layers can be given over to solid copper:

```sh
pcbcraft planes board.kicad_pcb              # two planes: ground, and the most common supply
pcbcraft planes board.kicad_pcb --count 4    # four of them
pcbcraft planes board.kicad_pcb --list       # only show which nets would get them
```

Ground gets the first plane, then the supplies in the order of how many pads hang on them: what most of the board
needs gets the shortest way to it. The planes go next to the front, next to the back, then inwards, so that every
signal layer has a plane beside it for as long as there are planes to give. With more planes than supplies the rest
are ground again. `--net NAME` (several times, in order) binds the nets by hand. A net counts as a supply when its
pads are supply pins of their parts, or by its name (`+3V3`, `VDD`, `VBAT` …).

Each plane is a zone over the whole board on its layer; it follows the board when the placement gives it a new size.
Layers that have zones already are left alone. The router then treats the layer as a plane and gives the pads of its
net a via each, straight to the plane wherever there is room for the via; only a pad that finds none goes to copper
of its net instead. KiCad fills the copper (`pcbcraft fab` does it too).

The app shows the poured copper as the board file holds it, layer by layer, in the 3D view and in 2D (*Pours* turns
it off): a ring in the layer's colour marks each via and pin that is joined to the pour, one that only passes through
stands in its hole, and picking a net lights its pour too. A zone that is not filled, or whose fill is no longer true
because copper near it has changed, is a dashed outline, and the panel's title and the board's figures say so; the 2D
view then sketches the fill to come: the outline within the board, less a clearance around everything of another net.
`pcbcraft fill` fills the zones; the fill that is manufactured is KiCad's.

## 4. Placement and board size

`pcbcraft place` with `--fit` chooses the board size: a rectangle sized so that parts cover a given share of it, drawn
tight around the result. In the app the size is a proposal that you confirm or change. With `--size WxH` the size is
yours. An outline drawn this way has rounded corners from the start: 3 mm, less on a small board or where a pad stands in
the corner. `--corner R` gives another radius and `--corner 0` sharp ones; an outline that was rounded keeps its radius.

Styles are starting points, not rules: `balanced`, `compact`, `roomy`, `grouped` (each schematic sheet an island) and
`grid` (coarse grid, parts the same way round).

`pcbcraft place BOARD --gpu` places on the machine's graphics processor instead: `--cands` placements at once (1024)
from random starts, then `--gens` generations (10) in which the best are annealed again, and the best of all on the
board. It starts from nothing: where the parts that are not locked stand now does not guide it, and locked parts stay.
Parts that stand in regular rows or grids on the board already, six and more of one footprint with the same step
between them (the keys of a keyboard, lamps), stay as well, unless `--loose-rows` is given. Parts with pins on a zone that covers a part
of the board only, a separate ground for instance, stand on that zone, unless `--loose-zones` is given. Pads keep out of
rule areas no track may enter, though parts may stand there, and where such areas cut the board in two (the gap round a
high-voltage side), the parts of a net stay on the side of its locked pads; an isolator stands across. What a part has
on the other side of the board, a key switch its holes and the pads of its socket, keeps off the parts and the locked
copper there. A part too large for any other spot goes back to where it stood.

The GPU ranks its candidates by the length of their wires, which does not tell what will route. Up to 32 of them,
unlike each other, are therefore made free of overlap and measured on the board, and the one is taken whose wires want
least through the places where the pins stand thick. The line `crowd` gives that figure before and after.
Where the board was placed already and even that one is more crowded than the parts as they stood, or has more pads too near each other, they are left as they
stood and the line `kept` says so; `--anyway` takes the new placement all the same. A placement that is at most half as
crowded again is taken where it leaves half the courtyard overlaps or fewer.
It takes `--seed`, `--snap` and `--fit`; the styles and the other options are the processor's placer's. A program
beside `pcbcraft` does it, `pcbcraft-gpu`, which comes with the release; `pcbcraft-gpu info` names the GPU and what it
can hold. What the run prints:

Three trials go with it, each off unless given: `--charge S[,POWER[,REACH[,EDGE]]]` makes every pin a charge so
that pins of different nets push each other apart (`--charge 3,1,30` is the one measured; the pins of a net a
plane carries have no charge, as a via joins them where they stand), `--angle DEG[,ROUND[,LEAST]]`
lets parts stand at any angle, found together with their place (`--angle 5`; a part turned by less than LEAST
degrees off its quarter turn, 2 unless given, is left at the quarter turn), and `--settle STEP[,…]` turns the
parts where they stand after the placement. Parts at an angle are routed with `route --router fluva --any-angle`.
A fourth is the rule of the courtyards: with `--yards shared` courtyards may lie over one another, and no pad or
body of a part may stand on the courtyard of another, so that two parts keep the larger of their rooms between
them and not the sum. The choice is kept in the project beside the board, where KiCad's courtyard overlaps are
then ignored, and `check`, `probe` and `route` read it from there (`--yards apart` puts it back).
The skill's section "Trials" says what was measured and when to offer them. In the app the same three are fields
of *Place* when the placer is the GPU: *Net charge*, *parts at any angle* with its turning and corner rounding, and
*Turn in place*. The free router's two trials are fields of *Route* there when the router is Fluva: *tracks at any
angle* (`--any-angle`) and *Stages, parts placed again* (`--replace`) with the net charge and the turning of those
placements (`--charge`, `--angle`).

A fourth goes with `--charge`: `--net-charge FILE` gives each net's charge a factor of its own. The file has a net
on a line, `NET FACTOR` (the net's name, blanks, a number of 0 or more), and a net it does not name has 1. A routing
writes the file: `route --raise-open FILE` multiplies the factor of every net it left with open links by 1.5
(`FILE,FACTOR` for another), nets a plane carries aside, and leaves the other lines alone. So the two commands are
a loop: place with the file, route with `--raise-open`, place again. Keep each round's board and take the best, not
the last: two or three rounds help on a large board, after that the rounds swing. Count clearance faults and
dangling tracks with the open links when choosing. Doubling the factor was too much. `route --router fluva
--replace` takes `--net-charge` too, for the placements it asks. The free router has one more trial of its own,
`--balance BETA`, which spreads the copper evenly over the layers (`docs/fluva.md`). The app has no fields for
these three yet.

- `legal`: how many parts were moved at the end to stand free of one another, and how many found room only for
  their body or their pads, not their whole courtyard. Those are the parts to look at.
- `note     a full board`: the parts were placed closer to one another than usual, as there is no room for more.
- `off grid`: parts left where they were found, as on the grid their pads would have come too near another's.

A full board is where it helps most. Overlaps that stay mean that the parts do not fit: a bigger board, or parts on
the back.

## 5. Your check

Move what has a fixed place and lock it: connectors, mounting holes, anything the enclosure decides. In the app: click,
**M** to take it in hand (a click puts it down, **Escape** puts it back), **R** to turn (**Shift-R** an eighth), **L** to lock. In KiCad: the lock in the footprint's properties. Then place again; locked parts
stay.

## 6. Routing, stage one

Every layer has a direction: front horizontal, back vertical, and the inner signal layers in turn 45°, 135°, free,
horizontal and vertical, starting over after the fifth. An inner layer whose zones cover the board is a plane: nothing
is routed on it. A net with a zone on a plane layer is a plane net: each of its pads gets a via that lands on the
zone. The plane is only where its zone is drawn: a pad outside the outline runs a track to it first, or joins copper
of its net that already has its via. Where zones overlap, the one of higher priority has the copper, and nothing is
poured where a rule area forbids it. Teardrops belong to the tracks they were made for and go with the old routing.
Zones on layers that also carry tracks stay in the file, but are not trusted to connect: tracks cut them up.
`--layers h,plane,plane,v` sets the roles by hand.

Dense parts get their escapes first. A part with at least eight surface pads at a pitch of 0.8 mm or less
(`--fanout-pitch`, 0 turns it off) gets a short stub and a via next to each pin before any net is routed: straight
out of the pad, or inwards under the part when the outside is taken, neighbours in turn near and far. A via is set
only where it leaves the way out of every other pin free; a pin that cannot have one that way is routed like any
other pad. The router then starts from the pad, the stub or the via, whichever suits. An escape no track came to use
gives its room back after the first routing, and is not written to the board. On a plane net the escape is the
connection to the plane.

Some balls cannot get out at all. At 0.4 mm pitch no track passes between two balls and no via stands between four,
so every ball inside the outer ring is boxed in. When a part's pitch leaves room for neither, each of its inner balls
gets a via in the pad instead (a pad as large as the pitch, a thermal pad, is not counted as a ball). Its track then
leaves on an inner layer, under the balls of the outer ring, which go out on the surface. Vias in pads must be filled
and capped by the maker; the check says so in its maker line, and `probe` counts the pads that can only be reached
this way. Through vias at that pitch stand as a wall on every layer, so a ball inside two rings of signal balls can
still be boxed in: such a part wants its middle balls on ground or a supply, which reach their plane straight down.

The heat pad under a chip is another matter: it is large, shut in by the chip's own pins, and takes open vias in it as
a matter of course. The router goes down from it through a via of its net that stands wholly in the pad, where that is
the way. Once all is routed the pad gets more of them, a millimetre apart and at most five by five, down to the plane
or pour of its net, where they clear everything (the line `heat`; `--no-heat-vias` leaves them out). Vias of 0.3 mm
drill or less take up little solder. A footprint that comes with holes in its heat pad keeps them as drawn.

Before a whole routing every surface pad gets a short straight piece out along its length, so that tracks come into
pads cleanly. Beside a pin that wants another way out such a piece can stand in the way. A routing that leaves links
open is therefore made once more from the start without them, and the one with less undone is taken (the lines
`other way`; `--one-way` leaves the second out). Of 33 boards left open, 19 came out better for it and 7 without a
fault, none worse, for two thirds more time on those boards.

At the pins of a chip at 0.4 or 0.5 mm a track of 0.2 mm with 0.2 mm kept beside it fills the pitch, and one pin shuts
the next in. A hand lays a thinner track there. So where links stay open and the project allows a thinner track than
the default class has, the board is made once more with that class at the project's least track (the fab's where the
project names none, 0.1 mm at the least), and the tracks are then widened to the class's width wherever they keep
clear (the lines `thin` and `widened`; `--no-thin` leaves it out). The clearance stays as it was, pairs and nets
matched in length keep their width, and the board that has less undone is taken. What stays thin is in `check`: the
line `widths`, and by class in `narrow_by_class` of `--json`. A supply in the default class that carries real current
wants a class of its own.

A pad can be walled in by what was routed round it as well. A whole routing that leaves links open therefore ends by
setting a via beside each such pad, never in it: the places round the pad are tried side by side, the nets in the way
are routed again, and the result is kept where fewer links are open for it (the line `beside`; `--no-beside` leaves it
out). `--learn N` goes further: it also tries vias in the pads.

### A larger board

What is still open then, between two parts whose pads can be left, is short of room. If the size of the board is
free, `route --grow 20` takes the room it needs, up to 20 % more area: the board is cut from edge to edge beside the
open links, the halves are moved apart by 5 % of the side, and all is routed again. Everything on a half stays as it
was: a connector at its edge, a screw in its corner, a notch as wide as before. The cut never goes through a notch, a
hole, a curve, a keep-out or a part that stands at a shape of the edge, and a board with no such line across it is
not grown, nor one whose outline comes with a footprint. Kept is the smallest board with the fewest links open, and
its size and the reason are written into the board's notes. `pcbcraft grow BOARD 5` does one such step by itself.

Growing helps at once or not at all, so two steps that gain nothing end it. On 25 boards that the routing left open,
10 had such links: growing closed all of them on 4 and some on 4 more, with 5 to 22 % more area. The other two
had a part standing outside the outline, which `route` tells by itself (`off board`). Links shut in at the pins of a
fine-pitch part have as much room on a larger board as before, and growing does not start for those.

### More layers

Where the size is given, or growing did not do it, `route --layers-to 6` takes copper layers, two at a time and six
at the most here: the same placement is routed again on each number, for as long as links are left open for want of
room. The layers added are free in direction, the others keep theirs; a plane next to the back stays next to the back. The build-up is the
fab's usual one at the board's thickness, and classes held to an impedance get the widths it asks for. Kept is the
board with the fewest layers and the fewest links open, with the reason in its notes. With `--grow` as well, the board
grows first and gets layers for what is open then.

The layers added are for tracks, not planes. Where fast nets run on them, look at the plane beside each
(the emc skill) before the board is ordered. What a larger board or more layers cost is the fab's to tell: the line
`cost` says what was taken, and `pcbcraft quote` gives the figures its form asks for.

Where the maker can press the board in several steps, `route --blind` (in the app, "blind and buried vias") lets a
via join only the layers between the two it connects. The escape of a ball then goes only as deep as its ring needs:
a ground ball down to its plane, a ball of the first inner ring to the first signal layer below, one of the second
ring to the second, and so on, so that each ring has a layer of its own to leave on under the rings outside it. A
via that goes on deeper from the same point is written as one via over all its layers. On a 6-layer test card with a
10 x 10 part at 0.4 mm, through vias left 28 of 83 signals open; blind ones routed all in two seconds. Without the
option nothing changes: every via goes through, as before. The check lists the drill pairs used, which is what the
maker quotes the build-up from, and KiCad reads the vias as blind ones.

### Memory

The router keeps a grid over every copper layer of the board, at the grid step (0.1 mm unless chosen otherwise),
and about 70 bytes for every cell of it. A board of 90 × 90 mm on two layers is 1.9 million cells and some 130 MB;
one of 215 × 215 mm on four layers is 19 million cells and 1.3 GB. A step of 0.2 mm takes a quarter of that, 0.05 mm
four times as much. The Route panel says what the grid of the board will take before it is made, the Run panel what
the app holds now and at the most (and how much of it is the routing kept for *Optimise*), and the command line ends
a route with a line `memory`. The app lets go of the routing it kept before it starts a new one or moves a part, so
that two are never held at once. When the figure comes near what the machine has, the system starts to swap: choose a
coarser grid, or route on a machine with more memory.

### How much effort

Before spending work on a board, take a quick look:

```sh
pcbcraft probe board.kicad_pcb
```

The probe runs one round of routing and tells how hard the board looks and why (how much of the routing area the
wiring needs, how badly the nets overlap after one round, links that no amount of rerouting can get through the
fixed copper, pads too fine for the grid), how long one run takes on this machine, and what each amount of effort
would run and how long you would wait:

| Effort | What runs | Assistants afterwards |
|---|---|---|
| look | one run | none |
| normal | one generation of branches, one per core | none |
| thorough | four generations, the best breeding the next | one |
| relentless | eight generations of twice the branches | two, three in a hurry |

`pcbcraft explore board.kicad_pcb --effort thorough` runs that level; `--hurry` uses every core instead of leaving
two free. The assistants are a suggestion to whoever drives the tool, a person or an AI assistant: that many may be
set on the nets that are still open afterwards. The tool starts none itself. The difficulty is an estimate from one
round, not a promise, and the choice is yours: you get what you order, no more and no less.

### Many branches at once

One routing run uses one processor core. `pcbcraft explore` uses the others for more attempts at the same board and
ranks what comes out:

```sh
pcbcraft explore board.kicad_pcb --branches 8            # the placement stays, routing parameters vary
pcbcraft explore board.kicad_pcb --branches 8 --place    # each branch places with its own seed, then routes
```

The first branch is always the board with the parameters as given; the others change the via cost, the direction
rule, the pressure of the negotiation, the turn cost and the escapes. With `--place` the branches differ by seed
only, so that the placements compare fairly. The ranking is: rule errors in the copper, then what is left for you to
settle (open connections, overlapping courtyards), then copper. The best three become restore points, the best one
last, so it is the board on disk (`--keep K`); with `-o DIR` they are written to a directory instead.

**Generations.** `--generations G` lets the results breed. You say how many boards you want in the end (`--keep K`);
the best K of each generation are the parents of the next. With `--place` a child is its parent's placement shaken a
little, parts moving a short way and swapping with neighbours, and routed again; without it, a child is its parent's
routing parameters with a knob or two turned, and no set of parameters is run twice. Parents stay in the running, so
a generation never loses what the one before had. It stops when all K boards have nothing left to settle, or after
G generations.

```sh
pcbcraft explore board.kicad_pcb --place --branches 16 --generations 6 --keep 3
```

At the end `explore` names the nets that stayed open in at least half of the branches. Such a net is not bad luck:
it is hard on this board whatever the placement or the parameters, and no amount of trying will route it. Look at
it yourself: a pad that cannot be reached, a rule too tight for the pitch, a plane that is missing.

A branch takes about half a gigabyte for a 150 × 110 mm six layer board on the 0.1 mm grid.

**Other machines** can take branches. The queue is a git repository that all of them may push to: the board's own
remote, or a repository made for the purpose.

```sh
pcbcraft explore board.kicad_pcb --branches 32 --share origin       # here: queue the run, work on it, collect
pcbcraft worker git@example.org:team/boards.git --idle 1            # there: lend the machine while it is idle
```

A worker claims a job by pushing a ref, which only one can win, runs it and pushes the result. Everything lives
under `refs/pcbcraft/` of the remote, outside its branches and tags, and the run is taken out when it is collected.
The machine that started the run does not wait for slow ones: when nothing is free any more, it does the jobs
others are still working on as well, and the first result counts. Among workers, a claim without a result is taken
over after 15 minutes (`--stale S`). A worker that is slow or goes away costs nothing but its own time. What to know before lending or borrowing time:

- A worker runs nothing it receives. A job is a board file and numbers, read by the same parser as any board. A
  board too large for the grid is refused, and a failure inside the engine fails the job, not the worker.
- Whoever can read the repository can read the boards queued in it. Share only with those who may see the board.
- A result is measured again where it is collected, from the board itself, before it is kept. Figures that do not
  match their board are left out.
- Workers and the one who started the run must be the same version of PCBCraft; others skip the run.

### What happens to a net that does not get through

- **Tracks at their clearance.** Two tracks on the grid may run exactly their clearance apart. (Against pads, whose
  edges lie anywhere, a margin for what happens between two grid points still applies.)
- **Small pads.** A pad too small or too hemmed in for a grid point of its own is entered through a short stub from
  its middle to a grid point beside it, checked against the exact shapes.
- **Rescue.** A net still open after the negotiation is routed once more with the other nets merely in its way; the
  nets it crosses are taken out and put back around it, and the exchange is kept when fewer connections are open
  afterwards. This runs again after stage two.
- **Why.** For every net that stays open `route` says which it is: other nets in the way (more room, another
  placement or more effort may help), or fixed copper in the way, with no route even if every other net yielded
  (nothing but a change to the board will help).
- **What would cure them.** When links are left open, `route` ends with `cure` lines that sort them by what would
  get them routed: `fill` (a zone of the net reaches both ends and is not filled: `pcbcraft fill`), `walled` (a pad
  at an end has no way out on its layer past the pads and locked copper round it: room by the pad, or a via beside it or in it; more layers will not help)
  and `room` (the pads can be left and no way through was found: more signal layers, a larger board or another
  placement). For the last kind the line gives the command that makes a copy of the board with two more layers to
  route beside it: `pcbcraft layers BOARD N -o trial.kicad_pcb`.

### The schematic changed after routing

`pcbcraft update board.kicad_pcb` reads the schematic beside the board (or `--schematic`) and lists what differs, in
the board's terms: a value, a footprint, a pad onto another net, a net renamed, a part new or gone. With `--apply` it
writes them as KiCad's "Update PCB from Schematic" would: a footprint is exchanged where the part stands, a renamed
net keeps its copper, a new part waits beside the board, a part gone is taken off. Only the copper that ended in a
changed pad is taken up, with the stubs and vias it leaves; those nets stay open, and the command says which:
`pcbcraft route board.kicad_pcb --link NET …` joins them and touches nothing else. Then `fill` and `check`.

### Leading a bundle where it should go: a corridor

A router takes each net the shortest way it finds. A bus, a memory's byte lane or a connector's row of signals
is better led: all of it together, round the part that is in the way, by the way the designer has in mind.

```sh
pcbcraft route board.kicad_pcb --link D0,D1,D2,D3,D4,D5,D6,D7 --on F.Cu --corridor 9,7.75,14,7.75,14,17,32,17
```

`--corridor` is a path in the board's millimetres, X1,Y1,X2,Y2,…, with a point at every turn, from two or three
millimetres in front of the pads at one end to as far in front of the pads at the other, its last leg at each end
a straight one of a few millimetres in line with the pads' row (the bundle fans out along it). The nets are laid as
one bundle along it, side by side at their classes' widths and clearance, in the order their pads stand in
across the path at its first end, each corner cut so that no track turns more than half the path's turn at once
(45 degrees at a square corner). At each end the bundle fans out towards its pads (to twice its pitch at most),
and the router (either of them, `--router`) joins those ends to the pads; nothing of these nets is laid outside
the strip and the neighbourhoods of the pads. `--on` names the layer the bundle lies on (left out: the layer
most of the nets' pads are on).

Out of a ball field (a processor's or a memory's BGA) the path may start inside the field, in an empty row or
between the balls, where there is no room for a fan. The order of the lanes is then the order in which each net
comes out to the path by the shortest way from its ball, between the other balls: the balls nearest the path
first, each way after them clear of those found before it. Ways laid so cannot cross, so the order lies on one
layer. At an end without a fan the lanes are led on to their balls there, each clear of the lanes before it,
so that the router has nothing of the bundle left to untangle. Where the balls at the other end stand in a different order, only one end can be led
whole on one layer, and the router joins the other.

The path is where the bundle should go, and the corridor's width how far from it it may: `--corridor-width`,
left out twice the bundle's width with its clearances. Inside the corridor the legs of the path are moved aside
where that helps, the least that does it: its ends to the middle of their pads (the end leg moved over whole, or
slanted over just before the fan), any leg aside to get clear of other nets' copper. Lanes that so stand in line
with their pads go on straight into them. A `fitted` line says which path the bundle took. A rough path in a wide
corridor is so enough on a dense board.

More nets than fit side by side in the corridor go onto more layers when `--on` names them: the bundle is cut
across where the nets' pads stand at the first end, shared out evenly, and each part is laid on its layer.
With `--change-at X,Y` and two layers in `--on` the whole bundle goes on on the second layer at that point of
the path instead, a via for each lane: in a row across the bundle where the pads at both ends stand in one order,
in a line along it where the far order is another, the lanes crossing over there without a crossing on either
layer:

```sh
pcbcraft route board.kicad_pcb --link D0,D1,D2,D3 --corridor 9,7.75,14,7.75,14,17,32,17 --on F.Cu,B.Cu --change-at 22,17
```

Parts the path passes between its ends (a fly-by: memory chips along an address bus) get their pads joined from
the lanes: a via on each pad's lane across from it and a straight stub to the pad, with the bundle on a layer the
pads are not on (`--on In1.Cu,F.Cu`). The `fly-by` lines tell the stubs.

The command tells what it made of it before it routes: how wide and long the corridor is, how many of these
tracks fit side by side, at which parts the pads are, and the order of the lanes. It refuses, with the reason,
a path whose end is too close to the pads for the bundle to fan in, a turn too sharp for the bundle's width, a
corridor narrower than the fans at the ends, and a way that is not free anywhere in the corridor: copper of
other nets, a keepout or the board's edge in a lane. Nets whose pads stand in another order at the far end
cross there, and the command says so (`crossed`): such a bundle is better turned at one end, or its nets
swapped where the part allows it. A pad of these nets farther from the path itself than the corridor is wide is
named and left open (`note` before the run, `left` after it): join it afterwards with a plain `route --link NET`.
Try it on a copy first (`pcbcraft try route board --link … --corridor …`), and see the result drawn before it
is kept.

A corridor kept by name holds its strip against the runs that come after it: a later `--link` or `--pair` of
other nets goes round where its bundle goes, outside the ball fields, whether the bundle is laid yet or not
(`--no-corridors` lets a run through).

The app does the same from two calls a page can make while a corridor is drawn over the board:
`corridor_preview` lays the lanes and vias the bundle would get and shows them, with what the command above would
say, without changing the board, so the path can be moved until it fits; `corridor_route` lays and routes it as
one step that can be undone, a restore point like any routing, and with a name keeps the corridor with the
project as `--name` does. It takes the same way as the command: a bundle that joins nothing more is refused
and the board stays as it was, and what is laid is tidied up the same way. Both take the nets, the path, and as wished the width, the layers, the point of the
layer change, the track width and gap and the name; the answer names the route command that would do the same.

### Moving a part after routing

A routed board does not have to be routed again because one part should sit elsewhere:

```sh
pcbcraft move board.kicad_pcb U8 --by 0.5,0.3      # or --to X,Y, and --rot DEG to turn it
```

The tracks that went to the part are taken up, the part goes to its new place, and its nets are routed again around
everything that stays. Copper of other nets that lies where the part goes makes room: those nets are taken up and
routed again too. When something still does not get through, the nets within 2 mm of the part are taken up as well,
then within 6 mm, and the attempt that leaves the least open is kept; the report says how far it went. Every track
further away is where it was. Of a plane net only the copper on the pads concerned is redone. The move is refused,
and the board left as it was, when the part would lie on another part or its pads, too near the edge or in a
keep-out area: making room there is yours to decide. In the
app this is what happens when you move one part on a routed board (*a moved part takes its tracks along*); several
parts moved at once still mean routing again.

### Taking a net up by hand, and routing the rest

`pcbcraft route board.kicad_pcb --rest` routes only the nets that have something open and keeps every other track
where it is: for a board where a net did not get through, or where nets were taken up to make room. In the app a
click on a track picks its net, which lights up along its whole length on every layer; Backspace takes it up (of a
plane net only the copper at that spot), and the Route button, or Cmd-R, routes what is open again. *Route anew*
starts the whole board from bare pads.

While a part is dragged, nothing is routed: its tracks are worked out once it is let go. Routing while the hand
moves made the part stick on any but the simplest board.

### Locked copper

Copper laid by hand that must stay, such as an RF line drawn straight with `copper`, is locked:
`pcbcraft lock board.kicad_pcb --net 'RF_*'` locks the tracks and vias of those nets (KiCad's own lock, so KiCad
keeps it too). Nothing takes locked copper up: not routing, *Route anew*, `--rest`, placing, moving a part, new
planes or test points. The router treats it as copper of its net that other nets go round, and a net that its locked
copper joins completely is not routed again. The placer keeps parts off it on its side of the board.

A part that locked copper ends on is held by it. It is locked when the board is read, `unlock` and *Unlock all*
leave it, and the app will not move it. To move it, free the copper first: `pcbcraft unlock board.kicad_pcb --net
'RF_*'`. After that the part has an ordinary lock.

### Lengths that must agree

Where a net class asks for it (the two tracks of a pair, a bundle clocked together), `pcbcraft tune board.kicad_pcb`
makes the shorter tracks as long as the longest by folding straight runs into meanders, in the app *Match lengths*.
A stub to pads of parts not fitted (DNP: a probe header, a part left off) is no part of a net's length and gets
no meander; a way that goes through such a pad, in at one side and on at another, counts. `pcbcraft line` tells the
stubs' length apart. Run it after the last routing stage: routing a net again takes its meanders away. More in
[netclasses.md](netclasses.md).

## 7. Routing, stage two

Net after net is taken out and routed again around the others, with the direction rule relaxed and vias dearer. A new
route is kept only when it connects as much and costs less. Sharp corners are priced out.

Last of all the tracks are moved to the middle of the gaps they pass through. The search works on a grid and takes
the first shortest way it finds: between two pads that is as often right beside one of them as in the middle. So
every stretch of track that has copper or the board's edge on both sides, within a millimetre and a half of room,
is slid sideways until it has the same room on either. Its ends move along the tracks that lead to it, which grow or
shrink; every direction stays as it was, and tracks that run side by side through a channel end up evenly spaced
in it. Only stretches between two corners move: what ends on a pad or a via, or carries a branch, stays. A track
with room on one side is left alone, and nothing is brought nearer than the rules allow. `--no-centre` leaves the
tracks where the search laid them.

## 8. Checks

`pcbcraft check` is PCBCraft's own check. KiCad's check has the last word: open the board, fill the zones (B), run DRC.

Beside clearances, edges, courtyards and open links it counts **vias by a pad**: a via of a pad's own net closer
than 0.1 mm (copper to copper) beside a surface pad, or 0.25 mm where the vias are open in the solder mask
(0.1 mm is the web a dog-bone via between four balls of a 0.8 mm field leaves; ask the fab for its least web of
mask before production). The
paste printed on the pad would run into the hole and starve the joint. KiCad does not check that by itself. The
router keeps its vias that far from surface pads, so a pad reaches its via over a short track; a via with its
centre inside the pad (thermal vias, via in pad) is taken as meant, and the drawing tool in the app refuses a via
too close beside a pad.

## 9. Names on the silkscreen

`pcbcraft silk board.kicad_pcb` shows what the footprints bring: how many reference texts show, and which of them
cannot be read where they are. `pcbcraft silk board.kicad_pcb --place` sets them, in the app the *Place names* button:

1. **Beside the part**, lying above or below it, then at a side, then standing, then pushed to a corner. Chips and
   connectors choose first, then the parts in the tightest spots.
2. **A neighbour moves over.** A name that found no room has a neighbour's name lifted, takes its place, and the
   neighbour's is set down anew. Both must end up with a place, or everything stays as it was.
3. **A line.** The name stands up to `--leader` millimetres off (5 by default), joined to its part by a thin line that
   crosses nothing.
4. **A table.** Parts in a crowd that are still without a name are named in a framed table beside the crowd, the names
   laid out as the parts stand: left of each other what is left of each other on the board. A crowd too large for
   one clear spot is halved. A table further than 12 mm from its parts would only be a riddle and is not made.
5. **No name.** What is left gets none, and is listed. A sparser placement is the cure, not a smaller text.

Texts come in two sizes and no more: `--height` (1.0 mm) where it fits and `--min-height` (0.8 mm) where it does not.
Below about 0.8 mm the print of most makers blurs. Ink keeps `--pad-gap` (0.15 mm) from every pad, stays off other
ink (the footprints' drawings, texts on the board) and out from under part bodies. A part that stands over others, a
shield can or a module on pin rows, does not count: the names under it are read when it is off. Vias take ink where
the board covers them with solder mask, which the board file says; where it leaves them open, ink stays off them.

Lines and tables are drawn on the board as a group named `pcbcraft silkscreen`. Running the command again takes the
group away and draws it anew, and with nothing changed in between moves nothing. Move a name by hand in KiCad if you
like it elsewhere; the next run will put it back where it thinks best, so run it before the hand work, not after.

KiCad's own check has the last word here too: `silk_overlap`, `silk_over_copper` and `text_height` are its names for
what can go wrong. A project whose own rules ask for larger texts than you gave gets a note saying so.

## 10. Test points and fixtures

`pcbcraft testpoints` adds a test pad to every named net, on the back by default, at the free spot nearest to the
middle of the net. The pads it makes stand at least 2 mm apart, which suits spring probes of the P75 size and finer;
`--pitch 2.54` spreads them for P100. `--guides` makes holes for the guide pins of a fixture: three, near three
corners, so that the board goes on the pins one way only. A hole is 0.1 mm larger than the pin (`--pin`, 1.6 mm unless
told), stands in a ring bare of copper where the pin's collar rests (`--collar`, its diameter, 5.5 mm), and keeps the test pads off the room the pin's
nut takes on the fixture. Holes the board has already count: only the missing ones are made. Route again afterwards.

`pcbcraft fiducial` adds the marks an assembly machine's camera finds the board by: three on each side that has parts
to place, in three corners of four, so that the board turned round or over does not look the same. Each is a copper
dot of 1 mm (`--dia`) in a mask opening of 2 mm (`--mask`), with an area 3 mm across (`--clear`) bare of copper,
holes, parts and print, at least 3 mm (`--edge`) from the edge and from a V-cut. A keep-out on the mark's copper layer
and its courtyard keep it bare afterwards. The marks are named FID1 … and are in neither the bill of materials nor
the placement list. On a panel they go on the rails, the strips past the V-cuts that hold no board's copper (in the
middle of a rail narrower than twice the edge distance), and the boards in it need none. `pcbcraft check` lists the
marks of each side and what is wrong with them; `--remove` takes away those it made.

A shunt is a resistor in the supply line of one part of the board, across which a fixture measures that part's
current. A part of the component class `Shunt` (two pads on two nets) gets a test pad of its own by each end,
within 3 mm of the pad, whatever points its nets have elsewhere: the voltage across a shunt is measured at the
shunt, not along its tracks. The fixture's pin map lists every shunt with its value and its two points, and `jig`
says when a shunt's end has no point near enough.

`pcbcraft jig` lays out the fixture: a second board, which the first lies on with its probed side down. It is
therefore the board's mirror image, left to right.

| On the fixture | Rule |
|---|---|
| Probes | One under every test point of the side that has more of them, a plated hole to solder the probe into (`--sockets`: a larger hole for a socket). Points on the other side get none and are listed. |
| Probe sizes | `--probe P50`, `P75` (default) or `P100`. Two points may be as near as the probes' pitch, or as their pads on the fixture need, whichever is more. Nearer pairs stop the command, named, with the size that would reach them. |
| Guide pins | A hole for the pin's shank (`--pin-mount`, 3.7 mm for a 3.5 mm thread) under every hole of the board that fits the pin and has no net, in a ring bare of copper for the nuts. None, one, or holes that also fit with the board turned round: a note says so. |
| Nets out | Pin headers along one edge, 2.54 mm, forty pins at most in each. One pin for a net, however many points it has. `--no-headers` leaves them out. |
| Outline | The board's box and 10 mm around it (`--margin`), a strip for the headers, a 3.2 mm mounting hole in every corner. The board's own outline is printed on the fixture. |
| Sizes from a grid | `--module auto` takes the smallest module that holds all of the above; `--module 6x4` takes that one, steps wide and deep, or says that it is too small. A step is 36 mm (`--unit`): twelve make 432 mm, which goes between the rails of a 19-inch rack. Sizes on offer: 2 x 3, 2 x 6, 3 x 4, 4 x 6, 6 x 6 and 6 x 12 steps, either way round. The fixture is 1 mm smaller than its module. The board stays at the lower edge; what is left over is one strip above it. `--room 40` asks for a strip at least that wide. |

Beside the fixture goes its pin map, `NAME-jig.pins.json`: every probe with its name, net, place on the board and on
the fixture, and the header and pin its net comes out at; the guide holes; the board's box and the fixture's, its
module and the strip left free. A tester's program is
written against it, and two maps compared tell whether an old fixture serves a changed board.

The fixture's parts are locked where the board puts them, so there is nothing to place: route it (`pcbcraft route`),
check it and make its files like any board. In the workspace it is a project of its own, named after the board
with `_jig` at the end, so that it is opened and looked at like any other; its restore points are commits of its
own repository.

What the tool leaves to you and your assistant: which nets are worth a point and which are harmed by one, the height
the board rests at over the probes, what is wired to the headers, and the frame that presses the board down. The
method is in [skill/jig/SKILL.md](../skill/jig/SKILL.md).

A tester can live on the fixture itself. Its circuit is a schematic of your own, with a part named after every test
point (`TP1` …) connected to what tests that net; `pcbcraft new` makes its board. `pcbcraft jig BOARD --tester
TESTER.kicad_pcb` then puts each of those parts under its point and locks it, adds the guide holes, the mounting
holes and the outline, and leaves the rest of the tester to `pcbcraft place` and `pcbcraft route`. The area under
the board becomes a rule area named `board under test`, which forbids nothing by itself: component classes say
which parts keep out of it (`out_of`) and at which edge the connectors stand (`edge`), see
[netclasses.md](netclasses.md). A fixture with a tester gets a module with a strip of 60 mm unless told otherwise:
a fixture is better roomy than tight. `pcbcraft lock BOARD --class Connectors` (or by reference, `J*`) locks parts
where they stand, on any board: what a frame or a cable depends on stays, and the rest can be placed anew as
often as you like. `pcbcraft unlock` frees them. The tool does
not draw the tester's circuit: which controller, what front end for which net, is your design.

## 11. Manufacturing

First the board is told what it is: `pcbcraft mark` prints its name and revision on it in letters and as a code,
keeps room for a sticker and adds a logo if you have one. [marks.md](marks.md) has all of it.

`pcbcraft fab` writes Gerbers and drill files (plotted by KiCad, zones filled first), a bill of materials and a
placement list in the form JLCPCB takes them, into the `fab` folder at the top of the project. That folder is not
committed: it is made again from the board whenever it is wanted. These are files for a trial run, and the boards
made from them say so: `myboard r4-x`. With them come the papers for whoever reviews the design: the schematic as
a PDF, every sheet, the proof and the report below. Where the board is not what the schematic beside it says (a part marked
"do not populate" after the board was made), `fab` lists the differences, and a release is refused until
`pcbcraft update --apply` has brought them over or `--accept` says the board is right as it is.

`pcbcraft proof` puts the board on paper before any of that is ordered: a PDF for A4 or A3 (`--paper`) with the
board at its true size in panels side by side, as in the flat view of the app: where the parts stand, by name; what
is printed on each face, pads, holes and silkscreen, the back as seen from the back; and every copper layer on its
own. Lay the real parts on it, hold it against the box. Print at 100 %, not fitted to the page: every page carries a
ruler of 100 mm, and a second one upright, to measure that the printer did. A release keeps such a proof with its
other files.

`pcbcraft report` writes the report of the board, a PDF on A4 for whoever reviews the design or picks the project
up later: why the board exists, the design decisions with their reasons, what to look out for, what was measured,
how the board stands (its revision, what the check finds, the restore points, the questions still open), what is
done with it once it is made, and the list of the manufacturing files, under a picture of the board with its size
and make-up. The telling comes from the project's notes (`pcbcraft notes`): notes of the kind `purpose` open the
report, `decision`, `warn` and `measure` notes are its middle, `open` ones its unfinished business and `plan` notes
its end. Nothing is made up: a part of the story that nobody wrote down is printed as missing, and the command
names the kind of note that would tell it. `fab` and `release` write the report with their other files, so a
release keeps the story of its revision with the files it was made from.

The app shows the board as the maker cuts it out. The outline is milled with a 2 mm bit: a band that wide is drawn
on the side it takes away, and the corners that point into the board come out with the bit's 1 mm radius, in the 3D
view too. A panel made with KiKit has its V-cuts drawn as lines on the comments layer, each with a "V-CUT" text at
one end; PCBCraft reads them from there, draws them across the flat view, and in 3D shows the board broken along
them, the pieces 1.2 mm apart, so that the lines show at any zoom (the groove itself is a third of the board deep
from each face). This is for the eye: the files for the maker keep the outline as drawn.

`pcbcraft release` is the same for good: the board gets its next revision (`r4`), printed on it, the files are
written into `releases/r4/` from exactly that board, and everything is committed under the git tag `r4`. Order a
run that matters from a release, so that every board of it can be traced to one state of the project.

## 12. A box

PCBCraft does not draw the box. It is drawn in a solid modeller that runs from a script, by you or by your AI, so
that the box is a file in the project that can be run again when the board changes. The program's part is the two
ends of that work.

`pcbcraft enclosure BOARD` lists what the board asks of a box (`--json` gives the same as data): the outline, the
thickness, the mounting holes, the tallest part of each side, and one by one the connectors, the lights, buttons
and displays, and whatever hangs over the edge, each with the box it takes. Heights and bodies come from the
footprints' 3D models; a part without one gets its courtyard and a guessed height, marked `~`. Everything is in one
frame: x to the right, y away from you, z up, the near left corner of the board at its bottom face as the origin.
KiCad's y runs the other way, and a box drawn in KiCad's coordinates is a mirror image.

`pcbcraft enclosure BOARD BASE.stl LID.stl --process NAME` checks a drawn box, each printed part its own file in
that frame, standing where it does when the box is closed. Each must be a closed solid in one piece. Nothing of
them may be where the board or a part's body is (inside the courtyard of a part without a model is reported as
`near`, since the body is not known). It prints the least room over, under and beside the board, for every
connector, light, button and display whether the way out is open or how much material is before it, the thinnest
place found, and what the way of printing would not take. A part's body has the shape of its 3D model at each height:
a lid may lie around a knob's shaft, over its body. A ridge up to 1 mm high that engraved letters leave standing is told
apart from the thinnest wall and is not held against the way of printing. The ways of printing are data, `engine/makers/printing.json`:
a printer of your own, and JLC3DP's resin, nylon and FDM as their design guideline gives them.

In VS Code the common box needs no modeller: **PCBCraft: Make a box for the board** writes `NAME.pc_box` beside the
board (what was decided: walls, room, screws, openings by the parts they are for) and opens it in a tab that makes
the tray and the lid, shows them round the board and checks them as above, into the Problems panel. The file is
the box: you change it in the tab, your AI in the chat, and **Export STL** writes the two parts. For a printer of
your own, **Slice** slices them with PrusaSlicer and the printer maker's profiles in the material the file says
(`material`: PETG, ASA, PLA or PC) and shows the time, the grams, which way each lies and what prints in the air;
with the setting `pcbcraft.printerHost` each part ready to print can be sent to the printer over PrusaLink. The
same from the command line, for any STL: the skill [skill/print](../skill/print/SKILL.md) and its `printjob.py`.

What stands between the two is the skill [skill/enclosure](../skill/enclosure/SKILL.md): what to ask, what each way
of printing wants of a design, rules for joints, screws and openings, and an example script for build123d that draws
a tray and a lid around any board. Keep the script and its results in a folder `enclosure` at the top of the project.

## Vias under the mask, or open

Whether the vias are covered by solder mask (tented) or left open in it is a property of the board, set once:
`pcbcraft layers board.kicad_pcb --vias covered` or `--vias open`, or the *Vias* choice under *Board* in the app. It
is written into the board file where KiCad keeps it. Two things go by it: names are printed over covered vias and
kept off open ones (`pcbcraft silk --place`), and the realistic view shows a covered via as a bump under the mask
and an open one as a bare ring with its hole.

## Pours

A zone is drawn by its outline; the copper in it is poured by KiCad. `pcbcraft fill board.kicad_pcb` has KiCad pour
every zone of the board. `pcbcraft check` then counts what a pour joins: each piece of poured copper is one conductor,
and the pads, vias and track ends of its net that stand in it are connected through it. That is how a ground pour on
an outer layer connects pads no track goes to. Without the pour in the file such connections show as open, and the
check says that the net has a zone that is not filled.

A pour fits the copper it was poured around. When tracks, vias or parts change, PCBCraft drops the pours from the
file it writes, and `fill` makes them anew; a change to the silkscreen or to the classes leaves them in place. Zones
on inner plane layers are counted as whole without being poured, as before. `pcbcraft fab` pours before it plots.

## Changes by hand, and habits

Open the board in KiCad, put something right, save and close: PCBCraft notices that the file is not what it made,
says what is different (`pcbcraft changes`, in the app a question when you come back) and asks what is to become of
it. Take the change as it is, put the board back, or make a *habit* of it: a named way of doing things, for this
board, the project or every project, that `place`, `route` and the placing of names follow while it is switched on.
[habits.md](habits.md) has all of it.

## Restore points

Every stage is kept with one line in `pcbcraft-log.jsonl`: stage, parameters, figures. The figures are what a result
is judged by: open connections, rule errors, track length, vias, sharp and right-angle corners, airwire length, board
size, time. Going back to a point is itself a new point, so history only grows. For trying two directions side by
side there are branches (`pcbcraft branch`, the *Branches* table in the app): each is a take on the board with its
own restore points, and going from one to another loses nothing. See [workspace.md](workspace.md).

Restore points exist in the workspace only. A board anywhere else gets no repository and no commits from PCBCraft; a
command writes there only the file named with `-o`.

**Your file stays yours.** In the app a stage does not write the board file. Its result lives in the app and as a
restore point in git (on a line of commits of its own, `refs/pcbcraft/points`, outside your branches). The file
changes when you press *Save to file*, or when you make the manufacturing files. Close the app without saving and the
file is as you left it; the results of the session are still there as restore points. On the command line a command
without `-o` writes the board file, because that is what was asked for; but before any file is written over, what it
held is kept as a restore point of its own (`before`), unless a point holds it already. A run with poor settings costs
nothing: `pcbcraft points` shows the way back.
