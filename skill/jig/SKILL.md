---
name: jig
description: Make a bed-of-nails test fixture for a KiCad board with pcbcraft - test points and guide pin holes on the board, the fixture board with a spring probe under every point, the pin map, and the work around it that the tool does not do - deciding what each net is to the tester, the height the board rests at, the tester's own circuit and the printed frame that holds board and fixture together. Use when the user asks for a test jig, test fixture, bed of nails, pogo pins, production test or programming fixture for a board, or how to hold a board on probes.
---

# A test fixture for a board

A fixture is a second board that the first one lies on: a spring probe stands under every test point, guide pins
hold the board in place, and every probed net comes out where a tester can reach it. `pcbcraft` is the clerk: it
puts the pads and holes on the board, lays the fixture out as the board's mirror image, checks that the probes fit,
and writes down which probe touches which net. What a net is to the tester, how high the board rests, what the
tester is made of and what holds it all together are for you and the user to decide.

Work in this order. Each step ends with something you show the user.

## 1. Know the parts in hand

Ask what probes and guide pins the user has, or will buy, before anything is laid out. Have them measured with a
caliper: listings round, and holes are drilled to a tenth.

| Asked of | What | Where it goes |
|---|---|---|
| Probe | size (named after its pitch in thousandths of an inch: P50 1.27 mm, P75 1.91 mm, P100 2.54 mm) | `jig --probe` |
| Probe | soldered in, or pushed into a socket that is soldered in | `jig --sockets` |
| Probe | barrel diameter, whole length, travel from free to fully pressed, spring force | the hole, and the height in step 4 |
| Guide pin | diameter of the pin that goes through the board | `--pin` (the board's hole is made 0.1 mm larger) |
| Guide pin | the collar between pin and shank, which the board rests on | `--collar` (its diameter: the board is kept bare of copper under it) |
| Guide pin | thread or shank that goes through the fixture | `--pin-mount` (the hole: the thread and 0.2 mm) |
| Guide pin | lengths: the pin, the collar, the thread | the height in step 4 |

The tool's drills for a probe are round numbers with room for the plating. When the measured barrel says otherwise,
say so to the user rather than order a fixture the probes do not go into.

## 2. Points and holes on the board

```sh
pcbcraft testpoints board.kicad_pcb --guides          # pads for P75 or finer, three holes for 1.6 mm pins
pcbcraft testpoints board.kicad_pcb --guides --pitch 2.54   # pads far enough apart for P100
```

This changes the user's board: do it on a branch (`pcbcraft branch`) or with their word, and route again afterwards.

All the points go on one side, the one without parts: a bed of nails touches one side. Points made by hand or by
an older run on the other side are turned over with `pcbcraft testpoints board.kicad_pcb --turn back` (their tracks
there are taken up: `route --link open`, then `fill`). `pcbcraft check` tells what to look at among the points: both
sides in use, the points on the side of the parts, a point named for another net than the one it is on (a copied
name), two points on one signal. A name of the form `connector:role` is a role and is not compared.
It also tells what a fixture wants and has no point on: each processor's SWDIO, SWCLK, reset and BOOT0 (by the
pin's name, an STM32's PA13 and PA14 whatever they are called), one UART pair for its console, every supply rail
(driven by a supply output, or named a supply and feeding a chip or a capacitor) and ground at least twice. With the
schematic beside the board the pin types come from it. Offer the points these lines name; the user strikes what
the test does not need.

Making a board testable is your work to offer, not the designer's to remember. The designer draws what the board
does; you add what a fixture needs, show what you added and why, and let them strike what they do not want:
guide holes, a pad on every signal a test can learn something from, and a shunt wherever the current of one
part of the board is worth knowing by itself.

- **Which nets.** Every named net gets a pad unless you say otherwise (`--net`). Worth having whatever else is left
  out: ground more than once and far apart, every supply rail, the programming lines of every controller (clock,
  data, reset, boot select), a serial port of every controller, each bus once.
- **Which nets not.** A pad and a probe add a few picofarads and a stub. Leave out crystal pins, antenna and other
  radio lines, the switching node of a converter, and feedback nodes of high resistance. Read the schematic for
  them: the net names do not tell.
- **One side.** Points go to the back by default, and a fixture probes one side. Points on the other side get no
  probe; `jig` lists them.
- **Guide holes.** Three, near three corners, so the board goes on one way only. With two it also goes on turned
  half a turn and turned over, and `jig` says so. Each hole stands in a ring bare of copper, where the pin's
  collar rests, and the test pads keep off the room the pin's nut takes on the fixture. A board that has holes
  already (without a net, 0.05 to 0.3 mm larger than the pin) keeps them: only what is missing is made.
- **Shunts.** The current of the whole board is measured in its supply, on the fixture. The current of one part
  of it (a radio, a sensor, the controller alone) needs a resistor in that part's supply line on the board, and a
  pad on each side of it, with the tracks taken from the resistor's own pads. Choose the value so that the largest
  current gives some tens of millivolts: less is lost in noise, more starves the part. A place for a 0 Ω link
  costs nothing and takes the shunt when it is wanted. A shunt is a change to the circuit, not only to the board:
  it goes into the schematic, and the board follows. With the user's word, `pcbcraft schematic shunt FILE REF
  --value 2R2` puts one in (skill schematic, "Changing and taking away"), already of class `Shunt`; update the
  board from the schematic after it. Shunts drawn by hand: give them the component class `Shunt` (the field
  `Component Class` on the symbol, or `pcbcraft classes --apply`): `testpoints` puts a pad of its own by each end
  of such a part, within 3 mm of it, and the pin map lists the shunt with its two points under `shunts`. Where
  no spot that near is free the point goes further off and a `note` says how far: it then measures the track's
  drop with the shunt's. Turn or move the shunt so that both ends have room (`pcbcraft room BOARD RS6 --rot any`,
  `move`), take the far point off and run `testpoints` again. `jig` prints a `shunt` line for each with the point
  at each end, or "no point".
- Nets that found no room are listed. Make room (move a part, a larger board) or leave the net out, with the user.

## 3. The fixture

```sh
pcbcraft jig board.kicad_pcb                 # a project of its own: NAME_jig, with the board and NAME_jig.pins.json
pcbcraft route NAME_jig                      # two layers; it is a board like any other from here on
```

Read every note it prints to the user: they are what goes wrong on the bench.

Without more said the fixture is as large as the board needs. Someone who will have more than one fixture is
better served by sizes from a grid: fixtures of a size share a frame, and they stand side by side on a shelf.

```sh
pcbcraft jig board.kicad_pcb --module auto            # the smallest module that holds the board
pcbcraft jig board.kicad_pcb --module auto --room 40  # and a strip of 40 mm free above the board
pcbcraft jig board.kicad_pcb --module 6x4             # this one: six steps wide, four deep
```

A step is 36 mm unless `--unit` says otherwise: twelve of them go across a 19-inch rack. Ask where the fixtures
will be kept before the first one is ordered, since the step is chosen once. Take a roomy size rather than a tight
one: a size larger costs little, and room that is missing costs a new fixture. `--room` is for what the fixture
carries besides probes, such as a tester's parts, a display or connectors.

`auto` takes only the standard sizes, which share frames and shelves, so the room left can be far more than
`--room` asked: it is a least, not a target. When a size between them would hold the board, the output names it
(`smaller 6 x 7 steps ...`); take it with `--module 6x7` if a frame of its own is fine. A size is written wide by
deep and turned only when the board does not go in that way. With `--tester` the strip is 60 mm unless `--room`
says otherwise, also with a named module.

- Points nearer than the probes can stand stop it, with the pairs named and the probe size that would reach them.
  Finer probes are frailer: moving two pads apart is the better cure when there is room.
- No guide holes: nothing holds the board over the probes. Go back to step 2.
- A point by a guide hole: the pin's nut is in the way of that probe.
- Parts on the probed side: see step 4.

The pin map is the contract between the fixture, the tester's program and the next fixture: for every probe its
name, net, place on the board and on the fixture, and the header pin its net comes out at. One header pin serves a
net however many points it has. Keep the map in the repository with the board it was made from.

### A panel

Boards made on one panel (KiKit's, whose nets carry each board's prefix: `T-/VDD`, `M-GND`) are tested on it
before they are cut apart, by one fixture:

```sh
pcbcraft jig panel.kicad_pcb --pin 2.9 --bridge M-J21=T-J24 --bridge M-J22=B-J23
```

- The pin map gets a section for each board (`sections`: its prefix, area and points), and each point its
  `section` and `board_net`, the net's name on its own board. Two boards' TP1 become `T-TP1` and `M-TP1`.
- Guide pins go in the rails' holes, beyond all of the boards; the boards' own screw holes are named and left.
  A hole beyond the boards' copper that is a board's own is taken too: then name the holes, `--guides PH1,PH2,PH3`.
  The rails' holes are often larger than a board's (3 mm): the note says which `--pin` fits them.
- A board whose points are all on the other side gets no probe here: it is told, and it wants a fixture of its own
  or points on this side.
- `--bridge` joins the boards as the product's cable does, so that they work together on the fixture: two
  connectors pin for pin (`M-J21=T-J24`, the board's prefix before the part's name) or two nets by name. Each
  bridge is a DIP switch on the fixture, one position per pair of nets, so the boards are tested alone or joined.
  The boards' grounds are joined outright, with no switch: the fixture's ground is one. A pair that feeds a board
  (+5V, V_CAN_5V, a regulator's VOUT) is told: a DIP switch carries some 100 mA, so feed that board from the
  tester's own supply or switch it by a relay.
  The fixture reaches a net only through a probe: a pair whose nets have no test point on the probed side is not
  joined, and the note lists them. Put points on those nets (step 2) when the boards must talk on the fixture,
  ground first.

A fixture belongs to one outline, one set of points and one set of holes. When the board changes and those do not,
the old fixture serves; compare the pin maps to know. When they change, make a new fixture and order it with the
new boards: it costs less than an afternoon with adapters.

Finish it like any board: `pcbcraft check`, KiCad's design rule check, `pcbcraft fab`. Probes, guide pins and
headers are put in by hand: they are in neither the bill of materials nor the placement list, which go to the
assembly house. The pin map counts the probes and the pins to buy.

## 4. The height the board rests at

A probe makes contact over its travel, and wants to be pressed about two thirds of it. Work the stack out with the
user before the fixture is ordered, from the measurements of step 1:

- tip height = how far a probe's tip stands above the fixture when it is soldered in (set it with a spacer under
  the probes while soldering, the same for all);
- the board rests at tip height minus two thirds of the travel;
- that must be more than the tallest part on the probed side of the board, leads of through-hole parts included
  (`pcbcraft scene` lists the parts and their sides; heights are in the datasheets and the 3D models).

What the board rests on must be at that height: the collars of the guide pins, set with a nut on each side of the
fixture, or posts of the frame. When the tallest part is higher than the probes reach, the ways out are longer
probes, a cutout in the
fixture under that part, or test points on the other side. That is the user's choice.

Count the force: probes times the spring force of one. Sixty probes of one newton press the board up with the
weight of six kilograms. Something must press it down evenly: see step 6.

## 5. What each net is to the tester

The headers bring every net out; what is connected to them decides what can be tested. Sort the nets with the user,
from the schematic. The tool does not read this table yet: keep it in the project's `doc/` folder beside the pin map.

| Kind | Signs | What the tester needs |
|---|---|---|
| Ground | the net with most pads | tied to the tester's ground at every point; one of them can tell that a board is in place |
| Supply in | comes from a connector or a battery | a feed that can be switched, limits its current and measures it; power comes on only after a check for shorts |
| Rail | output of a regulator | a voltage measurement, through a divider when it is above the tester's range |
| Programming | clock, data, reset, boot select, serial pair | lines straight to the tester's controller, at the board's logic voltage |
| Bus | I2C, SPI, CAN, USB | a counterpart that talks, or only a look at the levels |
| Digital | enables, chip selects, status lines | driven or read, through a series resistor |
| Analog | sensor inputs, references | a known source, or a measurement that does not load the node |

Two rules hold for every kind. Nothing of the tester may feed the board through a signal pin while the board's
supply is off. And every line has a series resistor at the tester's end, so that a board with a fault does not take
the tester with it.

A fixture with headers is wired to a controller board and to instruments, and the test is a program that reads the
pin map. A tester can also live on the fixture itself. Its circuit is a schematic of the user's own: the
controller, the front end each kind of net needs, and one part named after every test point (`TP1` …) connected
to it. `pcbcraft new` makes the tester's board from that schematic, and

```sh
pcbcraft jig board.kicad_pcb --tester tester.kicad_pcb --module auto --room 40
```

puts every such part under its point, locks it, and adds the holes, the outline and the print. The area under
the board gets the name `board under test`. Say with component classes (`pcbcraft classes --apply`, see the
netclasses skill) which of the tester's parts keep out of it and where the connectors go:

```json
{"component_classes": [
  {"name": "Connectors", "parts": ["J1", "J4"], "edge": "top", "out_of": ["board under test"]},
  {"name": "Tester", "parts": ["U*", "J*", "D*", "SW*"], "out_of": ["board under test"]}
]}
```

Small low parts may well stand among the probes; connectors, lamps, switches and whatever a person must see or
reach may not. Put all connectors on one side. Make the fixture roomy, not tight: nobody is helped by a small
fixture. Then place, and when the connectors stand where the user wants them, lock them
(`pcbcraft lock NAME_jig --class Connectors`): probes and guide holes are locked already, and with the connectors
fixed too the rest can be placed again and again, in other styles, without anything a frame or a cable depends
on moving. Then route. The tool does not design the tester: never draw one by hand into a fixture's board file, since the next
run of `jig` would not know about it. Tall parts of the tester (connectors, displays) belong in the strip that
`--room` keeps free, not under the board.

## 6. The frame

The fixture board is the base of the frame, and the pin map holds what a frame is designed from: the board's
outline, where the guide pins stand, where the probes are. Design the frame as a parametric model in a text-based
3D tool (OpenSCAD or CadQuery), which you can write, render and change, and keep its source in the fixture's own
project, in a `frame/` folder.

- **Under the fixture**: feet or a tray, with room for the probes' tails, the pin nuts and the header's cable. The
  fixture has four 3.2 mm mounting holes in its corners.
- **Over the board**: a lid or a bar that presses the board down by the travel worked out in step 4, on posts that
  land where the board's upper side is bare. Take the parts' boxes from `pcbcraft scene` and keep every post clear
  of them; press near the probes, not far from them, or the board bends.
- **Straight down**: the board must be on the guide pins before the first probe touches it, and the lid must come
  down without sliding the board sideways. A hinge far from the board, or posts the lid slides on, do that.
- **Tolerances**: a printed hole comes out a few tenths small. Leave 0.2 to 0.3 mm around everything that must
  fit, and say which dimensions the user should measure on the first print.

Then go round: render the model, show it, let the user print it and try the board in it, change what did not fit.
Expect two or three rounds. The first print is a measurement, not a product.
