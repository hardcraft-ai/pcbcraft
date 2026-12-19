---
name: netclasses
description: Sort the nets of a KiCad board into net classes, and its parts into component classes, before it is placed and routed - pairs and bundles with their impedance and length match, radio lines, supplies sized for their current, nets at higher voltage with the clearance they need, fast digital lines, analog lines kept away from the fast ones, plain signals; radio, analog, fast and mixed parts placed apart - using the board's real layer build-up. Use when a board has come from a schematic and is about to be placed or routed, or when the user asks how wide a track must be, about impedance, USB, Ethernet or CAN pairs, antenna lines, supply tracks and vias, matching lengths, or keeping analog or radio parts away from digital ones.
---

# Net classes for a board

You decide, with the user, what every net of the board is and what track it needs, and what kind every part is.
`pcbcraft` gives you the facts, does the arithmetic and writes the result where KiCad, the placer and the router read
it. The judgement is yours and the
user's: nothing in the tool knows that a regulator is good for two amperes or that a connector goes to an antenna.

Work in this order. Each step ends with something you show the user.

## 1. The build-up, before any number

```sh
pcbcraft calc board.kicad_pcb
```

It prints the layer build-up in the board file and what each copper layer runs over. Every impedance below follows
from it, so get it right first.

- If it says the build-up is none of the fab's, the file still has KiCad's starting values. Ask which board the
  user will order (layers, thickness), show `pcbcraft stackups N`, and set it:
  `pcbcraft layers board.kicad_pcb N --stackup NAME`. Do not compute widths over a build-up nobody makes.
- If the board has inner layers and no planes yet: `pcbcraft planes board.kicad_pcb --list`, agree the planes,
  set them. A track's impedance is set by the plane under it.
- If the board has two layers and the schematic has a radio or a fast pair, say so now: over 1.5 mm of board a
  50 ohm track is about 3 mm wide. The ways out are four layers, or ground beside the track (`--coplanar`).
  That is a decision for the user, with cost on one side and a workable board on the other.

## 2. Look at the nets

```sh
pcbcraft classes board.kicad_pcb --nets          # nets that show something
pcbcraft classes board.kicad_pcb --nets --all    # every net
pcbcraft classes board.kicad_pcb                 # classes the project has already
```

Read the schematic too (`.kicad_sch`): values, part numbers and datasheet links are there. What the listing shows
are signs, not verdicts. `/ANT_SW` is a control line. Two pins called `+` and `-` on an amplifier are not a pair
in the sense meant here. A net marked "supply" may carry microamperes.

If the project has classes already, a person made them. Start from them, and say what you would change and why.

## 3. Sort them, kind by kind

### Pairs and bundles

A pair is two nets that carry one signal between them. Recognise it from both ends: the names (`_P`/`_N`, `+`/`-`,
`DP`/`DM`) and what it connects (a USB connector, an Ethernet transformer, a transceiver). A series resistor or a
protection part cuts a pair into two pairs of nets: class them all.

| Interface | Between the two tracks | Length match worth having |
|---|---|---|
| USB 2.0 | 90 ohm | high speed: yes; full speed: for tidiness only |
| Ethernet 10/100/1000BASE-T, LVDS, HDMI, MIPI D-PHY | 100 ohm | yes, tightest for MIPI and HDMI |
| CAN, RS-485 | 120 ohm in the cable | no: on a board they are short against their wavelength |

These are the nominal figures. The interface's own layout guide, or the datasheet of the part at its end, rules
where it says otherwise: look it up rather than trust this table for anything unusual.

```sh
pcbcraft calc board.kicad_pcb --diff 90 --gap 0.2
```

gives the width of each track per layer. Choose the gap first: the board's clearance, or a little more. A pair
narrower than the fab makes means the gap is too small or the build-up too thin: the command says so.

In the class file give the target, not only the width: `"zdiff": 90, "diff_pair_gap": 0.2, "layers": ["F.Cu"]`.
`--apply` then works the width out from the build-up and keeps the 90 ohm in the rules file, so that a change of
the build-up later (`pcbcraft layers BOARD 6`, another stack-up tried in skill stackup-search) gives the pair its
new width by itself. A pair the router may take to another layer would need another width there: keep it to its
layer. The same for one track: `"z0": 50`, with `"coplanar": 0.2` for ground beside it.

How closely to match: `pcbcraft calc board.kicad_pcb --z0 50` prints the delay per millimetre (about 6 ps). A mismatch should stay a small part
of the signal's rise time. Where you have no figure from a guide, 0.5 mm is a sound default for fast pairs and
costs little; ask for less only when the interface demands it.

A bundle is several nets clocked together (a memory card, a parallel camera, RGMII). Give them one class and a
`match` over all of them with the clock. The tolerance comes from the bus's timing budget: ask the user or the
datasheet. If you cannot find one, say so and leave the match out rather than invent a figure.

Where a guide sets the lengths beside the clock's rather than among themselves (DDR3 address, command and control:
from the clock's length less 5 mm up to the clock's), give the class an `against` instead:
`"against": [{"nets": ["/DDR_A*", "/DDR_BA*"], "clock": ["/DDR_CK_P", "/DDR_CK_N"], "from": -5, "to": 0}]`. The
clock's length is its shortest net's. KiCad's check holds the nets to one another by the window's width (a skew rule);
`pcbcraft check` names a net outside the window, and `pcbcraft tune` lengthens the short ones into it (a net longer
than the clock allows is said: route it shorter or the clock longer). A DDR memory as a whole, its byte lanes each
held to their strobe this way: the `ddr` skill.

### Radio lines

A net from a radio's antenna pin through a matching network to an antenna or a coaxial connector: 50 ohm unless
the part says otherwise. `--nets` marks pins named like `RF`, `ANT`. Follow the chain in the schematic: every net
between the radio and the antenna belongs, the control lines of an antenna switch do not.

```sh
pcbcraft calc board.kicad_pcb --z0 50
pcbcraft calc board.kicad_pcb --z0 50 --coplanar 0.2
```

In the class: `"z0": 50` (and `"coplanar": 0.2` when that is the figure taken), with `"layers": ["F.Cu"]`.

- The width must make sense against the pads it runs into. If 50 ohm comes out many times wider than the pads of
  the matching parts, use the coplanar figure (and tell the user it needs ground poured beside the track, which
  they add in KiCad), or go back to step 1.
- Give the class a clearance of at least its track width, so that other copper stays out of its field.
- The short pieces between the parts of a matching network are far shorter than a wavelength. Their width matters
  less than their length: this is a placement matter. Tell the user to keep those parts in a tight row.
- The router does not yet know that such a net wants one layer, no vias and no stubs. Say so, and look at these
  nets after routing (`pcbcraft classes board.kicad_pcb` shows nothing about layers: open the board).

### Supplies

For every supply net find its source and what hangs on it. The current to design for is the smallest honest upper
bound you can name: the regulator's rated output, a fuse, a connector's rating, the sum of the loads from their
datasheets. **Do not guess a current.** Where the schematic does not settle it, ask the user: "what is the most
this rail must carry?" Use one question for all rails you could not settle, with your best reading beside each.

```sh
pcbcraft calc board.kicad_pcb --amps 2 --rise 10
```

gives the width per layer and the number of vias. 10 K of temperature rise is the default; a board in a hot
enclosure or a rail where millivolts matter wants less, and the command prints the voltage drop per 10 mm for that.

- Group rails of like current into one class, named by its current (`Supply 2A`), instead of a class per net.
- Small currents still get a floor: 0.3 to 0.4 mm for anything called a supply. It costs nothing and forgives a
  later change.
- Ground goes with the largest supply class, or wider: name it in the file, it is easy to leave out. Left in a
  narrower class, every ground track from a pad to the via of its plane is laid at that width. `--apply` warns of
  it, `route` notes it at its start and `check` has a `classes` line for it.
- The switching node of a converter (`SW`, `LX`) carries the inductor's peak current: class it by that, and tell
  the user it must be short. That too is placement.
- A net on a plane is carried by the plane. Its class then sets only the stubs and the via.
- `--apply` warns when a class's track is wider than pads on its nets. The router leaves such a pad through a
  neck as wide as the pad, a millimetre or so long, and lays the rest of the net at the class's width. Decide per
  net: a class no wider than the pad, or the neck, and say so. Where many such pads stand close (a 0.5 mm pitch
  part with wide signal classes), the wide tracks have no room to spread; a larger package with a coarser pitch is
  often the easy way out, and costs little. A fine-pitch regulator
  pin cannot take a 1 mm track, and does not need to over two millimetres.

### Voltages

Find the voltage of every net: from its name (`--nets` prints what a name like `+24V` says), from the source that
drives it (a boost converter's output, a transformer, a relay contact, a motor bridge, power over Ethernet). What
counts is the voltage between a net and its neighbours, at its peak.

```sh
pcbcraft calc board.kicad_pcb --volts 48
```

- Up to 30 V the spacing is less than any board's default clearance: no class, nothing to do.
- Above that, a class per voltage level (`48V`) with the bare figure as its clearance: 0.6 mm from 31 V,
  1.25 mm from 151 V. Give it to every net at that voltage, the low side of a part that switches it included.
- `--apply` warns when the pads of such a net stand nearer to other pads than the clearance asked. The footprint
  is then too tight for the voltage: that is for the user to hear, and to solve with another part or a slot. Do
  not lower the clearance to make the warning go.
- Mains, and anything a person can touch above extra-low voltage: stop and say that this is safety insulation.
  Its distances come from the safety standard for the product (creepage along the surface as well as clearance),
  not from this table. Ask the user which standard and which distances apply, and use theirs.
- With the user's distance in hand, make one class of all the nets on the high side (live, neutral, the switched
  line after a relay, protective earth) with that distance as its `clearance` and the figure from `--volts` as
  `among`, the clearance between its own conductors. The router, the check and KiCad then keep the large distance
  to everything else and the small one inside the group. Do not use `apart` for insulation: that is a wish.
- Read the warnings of `--apply` about pads to the user one by one. A relay whose coil pins stand nearer to its
  contact pins than the distance asked, or a supply module with its output pin near a mains track, is a finding
  about the part or the layout, not something to tune away.

### Fast digital lines

A net with fast edges: clocks, SPI and its data, a memory or camera bus, a trace port, PWM, USB and other pairs.
`--nets` marks them `fast` (a clock is marked `clock` as well), from the names of the pins and from the names
people gave the nets (`/SPI_MOSI`, `/SD_DAT2`). It is the edge that counts, not the rate: a slow PWM from a modern
microcontroller still has edges of a nanosecond or two.

What need not be here: I2C, a UART at ordinary speed, chip selects, enables, resets, buttons, LEDs. A pin that can
be both (`SDI/SDA`) is listed by what it is used for: look at the schematic.

Give them a class `Fast` at the signal width. It asks for nothing itself: it is there so that the analog and the
radio lines have something to keep away from. Pairs already in a class of their own (`USB`) stay there, and are
named beside `Fast` wherever a class keeps apart. The switching node of a converter is not digital, and disturbs in
the same way: its class (`Switching`) is named there too.

What a product's EMC tests ask of these nets beyond a class (ground under them all the way, a ground via at each
layer change, a series resistor at the source, room from the edge and from nets that go to a connector) is in
skill emc.

### Analog lines

A net whose voltage is the information: the inputs and the reference of a converter, a sensor bridge, a thermocouple
or an RTD, the inputs of an amplifier, the sense lines of a shunt, audio. `--nets` marks pins named like `AIN`,
`VREF`, `IN+`, and nets named so; the schematic tells the rest. A microcontroller's pin used as an analog input has
an ordinary name: find those from what is connected to them.

Give them a class of their own (`Analog`), at the signal width, and ask it to keep apart from the classes that
would disturb it:

```json
{"name": "Analog", "nets": ["/AIN?", "/VREF"], "apart": {"from": ["Fast", "USB", "Switching"], "by": 1.0}}
```

- How far: over a plane a millimetre is far, ten times the height of the track above the plane on a four layer
  board. On a two layer board with no plane under the tracks the fields reach further: wish 2 to 3 mm there. A
  larger wish never costs a connection, and the nearer two tracks come inside it the more the router pays, so
  there is no harm in asking. What tracks cannot do, the placing of the parts must: see step 4.
- A radio line keeps apart from the same classes, by the same reasoning: `"apart"` on its class too.
- It is a wish. The router keeps it where it can without giving up a connection, and KiCad warns where it is not
  kept. After routing, `pcbcraft classes board.kicad_pcb` lists where the two come near (`near`): read that list
  to the user. Where a converter's analog and digital pins stand side by side, nearness at the part cannot be
  helped; long runs side by side can, by moving parts, and that is for the user to decide.
- What a wish cannot do: keep an analog net off the layer above a noisy one, or give it a ground of its own. Say
  so where the schematic shows a sensitive front end (microvolts, a high impedance node): that wants a person's
  eye on the placement.

### Signals

Everything else stays in Default. Set Default's width and clearance once, deliberately: comfortably above what the
fab makes (`pcbcraft calc board.kicad_pcb` prints the fab's limits), and no wider than the finest pitch on
the board allows. On most boards that is 0.15 to 0.2 mm. The via is the fab's via without surcharge.

Nets that want care without a class of their own (a crystal's two nets): name them to the user as things to look
at after routing. Do not invent classes for them.

## 4. The parts, kind by kind

Tracks kept a millimetre apart do little when the converter stands beside the clock oscillator. The parts are
sorted the same way as the nets, and **before placing**:

```sh
pcbcraft classes board.kicad_pcb --parts
```

lists every part with the pins it has on radio, analog, fast and switching nets, and what that makes it: `radio`,
`analog`, `fast`, `switching`, or `mixed` for a part with pins of more than one kind (a converter, a
microcontroller with analog inputs, a radio chip with its SPI). Supplies and ground count for nothing. These are
signs again: a debug header is fast because one of its pins is called a clock, a battery holder analog because a
current monitor listens to its net. Go through the list with the schematic open and decide.

- A passive goes with the net it serves: the resistor and capacitor at a converter's input are analog, the series
  resistor in a clock line is fast, the parts of an antenna's matching network are radio.
- Decoupling capacitors get no class. They go where their chip goes.
- A converter's chip, inductor and diode are `Switching`.
- A mixed part gets the class `Mixed`, for the record, and wishes nothing. It belongs on the border between its
  two kinds, and the wiring pulls it there.
- Connectors and anything the user has locked in place: class them by what they carry. They do not move, and the
  others move away from them.
- Connectors that are not locked: ask which side of the board the cables leave on, and give them a class with
  that `edge`. One side for all of them is what a person plugging cables in wants.
- Parts that must stay out of some part of the board (tall ones from under a lid or another board, anything from
  where a hand must reach): draw a rule area there in KiCad, give it a name, and name it in the class's `out_of`.

```json
{"component_classes": [
  {"name": "Analog", "parts": ["U7", "R12", "R15", "C13"], "apart": {"from": ["Fast", "Switching"], "by": 5.0},
   "why": "The current monitor and its shunt and filter."},
  {"name": "Radio", "parts": ["U25", "L18", "L19", "C10?"], "apart": {"from": ["Fast", "Switching"], "by": 5.0}},
  {"name": "Fast", "parts": ["Y1", "IC1", "R42"]},
  {"name": "Switching", "parts": ["U10", "L1"]},
  {"name": "Mixed", "parts": ["IC4", "U23"]}
]}
```

`by` is the room between the outlines of two parts. 5 mm is a start on a board with room, 2 to 3 mm on a small
one. It is a wish: the placer pays for every millimetre missing as for a millimetre of wiring (`place --shy`,
default 1), and gives way where the board is too small or two parts that wish apart are wired to each other.
With a plane inside the board the two sides do not see each other, and a part under another is not near it; on a
two layer board it is.

What it does not do, and you must say: turn a mixed part so that its analog pins face the analog side (the wiring
mostly does), split a ground, or judge a sensitive front end. Where the schematic shows microvolts or a high
impedance node, a person looks at the placement.

The classes are written onto the footprints, as KiCad's component classes. KiCad takes those from the schematic
when the board is updated from it: tell the user that classes given here may be taken off again by that, that
`--apply` puts them back, and that the lasting way is the field `Component Class` on the symbols.

## 5. Write it down and show it

Write `classes.json` next to the board, in the form given in `docs/netclasses.md`: the net classes under
`classes`, the parts under `component_classes`, in one file. Every class gets a `why`: where the current came
from, which layer and build-up the width was computed over, which guide gave the tolerance.

Show the user the classes as a table (class, nets, width, clearance, via, why), the parts by kind as another, and
wait for a yes before:

```sh
pcbcraft try classes board.kicad_pcb --apply classes.json   # on a copy: what the file would change, and the warnings
pcbcraft classes board.kicad_pcb --apply classes.json
pcbcraft classes board.kicad_pcb
```

Read the warnings to the user. A name that matches no net or no part is a typing slip: fix it. Then place and
route as usual. After placing, `pcbcraft classes board.kicad_pcb` lists under `close` the parts that stand nearer
than wished: read that list to the user too. Moving a part or making the board larger is theirs to decide.

## 6. After routing

```sh
pcbcraft tune board.kicad_pcb       # folds the shorter nets of every match into meanders
pcbcraft check board.kicad_pcb
```

`pcbcraft classes board.kicad_pcb` then shows the matches with their lengths and, under `near`, where classes that
wished to keep apart did not, with the length of track in all.

`tune` prints every match with its lengths. `SHORT` means there was no room: tell the user by how much, and offer
the choices (move the parts apart, `--amplitude` for higher bumps, a looser tolerance, or leaving it). Never loosen
a tolerance yourself to make the line read "match".

KiCad's own check has the last word: fill the zones, run its design rule check. The lengths that must agree are in
the `.kicad_dru` file as `skew` rules, so KiCad checks them too.

For a board ordered with controlled impedance, compare your widths with the fab's own calculator and take the
fab's where they differ. Say which you used.

## What you must tell the user is not there

- The two tracks of a pair are routed as two tracks at the class's width, not side by side at the pair's gap. For
  a short pair that is of no account. Where it matters, the user routes that pair with KiCad's pair router: the
  width and gap are already in the project.
- A radio line is not held to one layer or kept free of vias.
- A track wider than a pad on its net leaves that pad through a neck as wide as the pad; the rest of the net is
  routed at the class's width (the pcbcraft skill, Wide tracks and small pads).
- A net on a plane gets one via per pad, whatever its current.
- Parts are kept apart by kind, and that is all the placer knows of analog design: no separate grounds, no guard
  rings, no thought for what lies on the layer above.
