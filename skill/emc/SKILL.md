---
name: emc
description: Go through a KiCad board with the user for the design conditions that make it likely to pass its EMC tests (emissions and immunity) - ask what the product is and where it is sold, list where the board's noise comes from and where it gets out, then check the conditions one by one with figures and reasons - every signal layer next to an unbroken plane in the fab's real build-up, return current, board edges, clocks and fast nets, switching regulators, protection and filtering at every connector, reset lines, a radio on the board, decoupling, footprints placed now for tuning later, room to measure - each held against what pcbcraft shows, and noted. Use before a board is placed, again after routing, always before pcbcraft fab or release, and when the user asks about EMC, EMI, emissions, immunity, ESD, CE marking or FCC, a test lab, "will this pass", noise on a cable, a radio that hears the board's own noise, or which protection and filter parts a connector needs.
---

# A board that can pass its EMC tests

You go through the board with the user and hold it against the conditions below. `pcbcraft` gives the facts, does
the arithmetic, checks what it can and keeps the notes. The judgement is yours and the user's: nothing in the tool
knows which net is a clock at 50 MHz, which connector gets a three metre cable, or where the product is sold.

Say this to the user at the start, plainly: these are design conditions that make passing likely. They are not a
verdict. Only a test lab gives one, on the finished product with its cables and its box. What the user measures at
their own bench compares one state of the board with another; it is not the lab's figure.

Work in this order. Each step ends with something you show the user. Steps 1 to 3 come before placing, beside the
skills new-board, board-setup, netclasses and placement-groups: layers, classes and what stands by which connector
are decided there, and this skill says what EMC asks of them. Step 4 comes after placing and again after routing.

It is also run before every `pcbcraft fab` and `pcbcraft release`, on the board as it will be made. Where the notes
hold the answers of steps 1 to 3, take them from there and ask only whether they still hold: what is left is step
4, the table, and the note that the pcbcraft skill asks for (EMC before the fab files there).

## What must be there first

- **The board is in the workspace** (the pcbcraft skill: `pcbcraft adopt FOLDER`, or `pcbcraft new` from a
  schematic). Anywhere else it is only read: every command that writes, `notes --add` too, refuses.
- **The nets have their real names**, from a schematic. Step 2 reads names; on a board whose nets are N1, N2 …
  you ask the user instead, as step 2 says.
- **The build-up and the planes are agreed** (skill board-setup). When `pcbcraft calc BOARD` says `the board has
  no plane`, stop and settle that first: nothing in step 4 can be judged without one.
  `pcbcraft planes BOARD --net GND --net +3V3` gives the inner layers to those nets (`+3V3` stands for the
  board's own supply net; it takes the tracks up: route again). A two-layer board has no inner layer: ground
  is poured on its back in KiCad, or it gets four.
- **The nets are sorted into classes** (skill netclasses). Without them `route` says that every net goes with
  the Default track.

Where one is missing, do that skill's work first, or ask the user whether to go on without it, and say what
cannot be checked then.

## 1. What the board must meet

Ask, in one message, what the board cannot tell you:

- What is the product, and where is it sold and used: homes, offices, industry, vehicles, a laboratory?
- Which ports does it have, and how long may the cable on each be, as the manual will say? Which leave the
  building?
- How is it supplied: mains, a mains adapter (its own, or any USB charger), DC from an installation, a battery?
- Does it have a radio, and on which bands? A module certified by its maker, or a radio designed on this board?
- What is round it: a metal box, a plastic box, nothing? Which parts can a person touch?
- What is the highest frequency inside it: the fastest clock, a processor's internal clock, the radio?
- Is there a standard the customer or the trade already names?

Then say in a sentence or two what follows. Every such product is tested two ways. Emissions: the noise it puts
on its supply and network cables (conducted, 150 kHz to 30 MHz) and into the air (radiated, from 30 MHz up).
Immunity: it must go on working, or recover by itself, when a charged person touches it (ESD), in a radio field,
with radio current driven onto its cables, with bursts of fast pulses on them, with surges, and on mains with
dips of the supply. Limits are stricter for homes than for industry; immunity levels are the other way round.

What the answers decide in the usual standards; the lab says what holds for this product:

- **Cable lengths.** Bursts and conducted radio current come to signal, network and DC supply ports only where
  the cable may be longer than 3 m, and conducted emission is measured on a DC supply port on the same
  condition. Surge comes to a signal line that leaves the building, and under the radio standards to a network
  port whose indoor cable may be longer than 30 m: Ethernet allows 100 m unless the manual says less. A length
  written into the manual is thus a design decision, and the user's.
- **A mains adapter.** A product fed from one, a USB charger included, is measured on the adapter's mains side,
  with its own adapter or a typical one; bursts, surges and dips reach the board through it.
- **How far up.** The radiated measurement stops at 1 GHz when nothing inside runs above 108 MHz, at 2 GHz up
  to 500 MHz, at 5 GHz up to 1 GHz, and above that at five times the highest frequency, 6 GHz at most. A radio
  at 2.4 or 5 GHz takes it to 6 GHz. (In the United States the same steps, without the stop at 6 GHz.)
- **A radio.** The product is then radio equipment as a whole: in Europe the radio equipment directive covers
  its EMC and safety too, in place of the EMC directive, and the field test sweeps to 6 GHz with the radio link
  holding. A module certified by its maker brings the test reports of the radio itself, and they count only
  when it is fitted as its instructions say: an approved antenna, the antenna line of the reference design, a
  host like the one it was tested in. The maker of the product answers for the whole: its EMC with the radio
  working, the unwanted emissions of the combination, exposure, safety, security for a product on the internet.
  How much of the radio is measured again is not agreed: ETSI's guide asks for nothing more when the module is
  fitted as instructed, a notified body's guidance asks for spot checks on the product and a part for itself.
  Say that it differs, and that the lab is to be asked early.
- **The board's noise against the radio's limits.** In that check a clock harmonic may be held to the limit
  for the radio's unwanted emissions while it receives: from 230 MHz to 1 GHz about 6 dB under the general
  limit for homes (both taken to one distance), and measured on past 6 GHz. Whether a lab does so is its
  practice: design for the tighter of the two.

Names to give the user, for them and their lab to settle; do not quote limits from memory. For computing and
audio-visual equipment EN 55032 (emission; class B for homes, class A elsewhere) and EN 55035 (immunity);
EN 61000-6-3 and 6-4 (emission) and 6-1 and 6-2 (immunity) where no product standard fits; EN 61326 for
measuring and laboratory equipment; with a radio, EN 301 489-1 and its part for that kind of radio beside
them, and the radio's own standard (EN 300 328 at 2.4 GHz). The tests are in EN 61000-4: part 2 ESD, 3 radiated
field, 4 bursts, 5 surge, 6 conducted radio current, 11 dips. In the United States FCC Part 15 sets emission
limits and asks for no immunity test; a product with an approved module is still checked as a whole.

A pass by a decibel or two is not safe: the uncertainty allowed in a lab's radiated measurement is about 6 dB,
and two labs may differ by several on one unit. That is the margin to aim for.

Write the answers down now (step 5): every later choice leans on them.

## 2. Where the noise comes from and where it gets out

Make three lists from the schematic and the board, and show them as tables.

```sh
pcbcraft classes BOARD --nets          # clocks, fast data, pairs, radio and analog pins, supplies: signs only
pcbcraft classes BOARD --parts         # each part as radio, analog, fast, switching or mixed
pcbcraft follow BOARD J1               # what each pin of a connector reaches, through series parts
pcbcraft info BOARD                    # size, layers and their roles, classes
```

The first two list only what shows something by its name (`--all` lists the rest, with nothing beside them). On
a board whose nets and pins have no telling names they come out nearly empty: that is no finding. Ask the user
which nets are clocks and fast lines, with their frequencies and what drives them, which parts are regulators
and which the radio, and write the answers down as notes (step 5). The same without a schematic beside the
board: frequencies are then asked, not read.

**Sources**, each with its frequency and what drives it: every clock and oscillator, every bus with fast edges
(memory, SD card, SPI, display, Ethernet, USB), every switching regulator (its switching frequency, and the
ringing of its switch node, often between 100 and 300 MHz), every crystal. It is the edge that counts, not the
rate: an edge of rise time t carries energy up to about 0.35/t (1 ns: 350 MHz; a rule of thumb) and falls off
slowly above. Read the frequencies from the schematic and the datasheets; ask the user for those set in firmware.

**Ways out**: every connector and cable (`follow` shows which nets reach its pins), the supply input, slots and
the edges of the board, and a radio's own antenna, which hears the board. A cable is the best antenna the product
has: by the textbooks' rule of thumb a few microamperes of noise current flowing the same way on all its wires is
enough to fail a radiated limit for homes.

**Sensitive inputs**: reset, boot and enable pins, interrupt lines, crystal pins, high impedance analog nodes, a
radio's antenna line.

For a board with a radio, compute which harmonics of each source land in each band the radio uses: every n with
band low ≤ n × f ≤ band high. A 16 MHz crystal has its 54th harmonic at 864 MHz, inside the European 863 to
870 MHz band; a 25 MHz clock has four (2400, 2425, 2450, 2475 MHz) in the 2.4 GHz band. A receiver hears signals
around a ten-billionth of a milliwatt, so the hundredth harmonic of a clock still matters. Show the list; where
the user can choose a frequency, a choice with no harmonic in the band is free.

## 3. The conditions

One group at a time: what you found, the condition, a proposal. A figure marked "rule of thumb" is a starting
point from common practice, not a law. A layout guide from the maker of a chip, a module or a connector rules
where it says otherwise. Where a condition asks for a part, it is added in the schematic (skill schematic) when
the user agrees, with a group so that it is placed where it belongs (skill placement-groups).

### Layers and reference planes

- **Every signal layer lies next to an unbroken plane, and for fast nets that plane is ground.** The return
  current of a fast edge flows in the nearest plane, right under its track. The loop between the two is what
  radiates, and its area is the track's length times its height over the plane.
- **Read the real build-up**: `pcbcraft calc BOARD` says of each signal layer which plane it runs over and how
  far away, and `pcbcraft info BOARD` which net that plane carries. A layer refers to the nearer plane. In a
  six-layer build with thin outer and middle dielectrics and thick cores, layer 3 is 0.1 mm from layer 4 and
  0.5 mm from layer 2: its return current is in layer 4, whatever layer 4 is. Put ground there, or keep fast
  nets off that layer. The usual builds give 0.1 to 0.2 mm; a layer half a millimetre or more from its plane is
  no layer for fast nets.
- A layer whose nearest plane is a supply carries slow nets. Where a fast net must run there, the supply plane is
  whole under it, and a capacitor of 10 to 100 nF joins that supply to ground near each end of the run, to let
  the return current across.
- **Two layers**: a ground pour on the back, whole under every fast net, tracks on the back short and few. The
  track is then 1.5 mm from its return, about ten times what four layers give. Say that a board with fast clocks
  and cables, or a radio, is far more likely to pass on four layers; what that costs is for the fab's quote to
  say (`pcbcraft quote BOARD` lists what the price depends on).
- **Plane pairs**: a supply plane and a ground plane 0.1 mm apart make about 40 pF per square centimetre, of use
  above a few hundred megahertz. At 1 mm apart, the usual four-layer build, it is 4 pF: do not count on it.

### Return current

- **No fast net crosses a gap in its reference plane**: a split, a slot, a row of via holes run together, the
  border between two supply areas. The return current goes round the gap, and the loop it makes radiates.
- **A ground via beside every layer change of a fast net**, within 2 to 3 mm (the figure chip makers' guides give;
  nearer is better): the return current changes plane where the signal does. When the two planes are a ground and
  a supply, a capacitor between them there, as above.
- **Ground is not split.** Experts disagree here: older guides and some converter datasheets ask for separate
  analog and digital grounds joined at one point; most EMC literature now says one whole plane, with the parts
  placed apart by kind. Where a datasheet asks for a split, tell the user both views. Whatever is chosen, no
  track crosses a split.

### Board edges

- **Fast nets and their vias stay in from the edge**: 2 mm, or ten times their height over the plane where that
  is more (rule of thumb). At the edge the plane ends, and the track's field reaches past it.
- **A row of ground vias round the board**, about every 2.5 mm, joining every ground layer and pour. It closes the
  slot between the planes at the edge. The pitch is small against the wavelength: a twentieth of a wavelength
  inside the board is 7 mm at 1 GHz and 3 mm at 2.4 GHz.
- The 20H rule (the supply plane pulled in from the edge by twenty times its distance to ground) is disputed:
  measurements have been published that found no gain. Do not spend board area on it.

### Clocks and fast nets

- **Short**: the source beside its load. That is placement, so it is settled before routing.
- **On an inner layer between two planes** where the build-up has one, with a ground via at each end. A front
  layer straight over ground, with no via, beats an inner layer next to a broken supply plane.
- **A series resistor footprint at the source** of every clock, and of every fast line longer than a few
  centimetres or going to a connector, within a few millimetres of the driving pin. Fit 0 ohm first; 22 to 33 ohm
  is the usual value to try. It matches the driver to the line and slows the edge. Beside it an unfitted
  capacitor to ground (10 to 33 pF) gives a second way to slow the edge.
- **Room beside a clock**: other nets three track widths away (rule of thumb), above all nets that go to a
  connector. A clock coupled onto such a net leaves on its cable. A class can carry the wish (`"apart"`, skill
  netclasses).
- **No stubs**, and no clock taken to a header without a series part.
- **Crystals**: the crystal and its two capacitors within millimetres of the pins, ground under them, no other
  net between or under, away from edges and connectors.
- **For the firmware**, written down as notes (step 5): the lowest drive strength and the slowest slew that
  still work, on every pin; clock outputs that are not used switched off; the slowest bus speed that does the
  job; spread spectrum where the chip has it, which takes several decibels off each harmonic's peak (not for
  clocks that USB, Ethernet or a radio take their timing from, and timing is tested again with it on).

### Switching regulators

- **The hot loop small.** In a step-down regulator it runs from the input capacitor through the two switches
  (or switch and diode) and back. The capacitor stands at the input and ground pins on the regulator's own
  layer, with no via in the loop, and whole ground on the next layer under it.
- **The switch node small**: copper enough for the current, no more. No signal runs under it or under the coil.
- **A shielded coil**, away from connectors, antennas and analog inputs. Where the datasheet marks the start
  of the winding, that end goes to the switch node.
- **An input filter** between the supply connector and the regulator: a ferrite bead or small coil with
  capacitors on both sides. With ceramic capacitors alone it can ring: a bulk capacitor with resistance of its
  own (electrolytic or polymer, several times the ceramic value) damps it.
- Unfitted footprints: a resistor and capacitor in series from the switch node to ground (a snubber), and a
  resistor in series with the bootstrap capacitor where the chip has that pin.

### Every connector

- **Connectors together**, on one edge where the product allows. Noise voltage across the ground plane between
  two cables drives them as the two halves of an antenna.
- **Protection first**: on every pin a person or a cable can reach, a protection diode at the connector. The track
  runs from the pin through the diode's pad and on, with no branch to it, and the diode's ground pad has its via
  to the plane beside it. Every millimetre of track in that path adds voltage during a discharge. The diode's
  capacitance must suit the line: a few picofarads at most on USB 2.0 at high speed.
- **Then a filter**, by the connector. Slow lines (buttons, lights, serial lines, sensor wires): a ferrite bead
  of some hundreds of ohms at 100 MHz, or 100 ohm to 1 kilohm, in series, and 100 pF to 1 nF to ground. Fast
  pairs: a footprint for a common-mode choke made for that interface, bridged at first; never single beads on
  the two lines of a pair. The supply input: a bead or coil with capacitors, as above.
- **Shield and shell.** In a metal box the shell joins the box all round, where the cable enters. Without one,
  experts disagree: straight to the ground plane at several points (best against emissions and ESD), or through
  a capacitor with a large resistor beside it (keeps supply-frequency current off the shield). Place footprints
  that allow both, at two points or more, and name it as a thing to try at the bench.
- **USB**: diode array at the socket, then the choke footprint, a bead and capacitor on the supply pin, whole
  ground under the pair (its impedance: skill netclasses).
- **Ethernet**: a jack with the transformer inside is the simple way, with the cable side inside its can. With
  a separate transformer the board's ground and supply planes stop at it: none under it on any layer, and none
  under the cable side between it and the jack (some guides put a separate shield ground there). The
  termination of the unused pairs through 75 ohm resistors and a high voltage capacitor ("Bob Smith") is in
  most reference designs and its worth is disputed; makers also differ on whether protection diodes go on the
  cable side or the chip side of the transformer. Follow the guide of the transceiver's maker, and say so.
- **SD card**: a series resistor footprint at the host on the clock, a diode array at the socket (a person
  touches it), the socket's shell to ground at several points.
- **Buttons, lights, headers**: each line its series part and capacitor at the connector, a diode where a
  person can touch; a debug header resistors in its lines.

### Reset and other sensitive lines

- **A filter at the pin**: a capacitor to ground at the receiving pin (10 to 100 nF on a reset, where the chip's
  datasheet allows) and a resistor in series from whatever drives it (rule of thumb: 1 to 10 kilohm). ESD and
  bursts get in here: a reset that fires at every discharge fails the test.
- **Short, and away from edges and connectors**, not alongside a net that goes to a connector, over whole ground.
- For the firmware, as notes: the watchdog on, and interfaces that recover by themselves after an upset. In the
  tests with pulses (ESD, bursts, surge) a function that drops and comes back by itself is commonly accepted,
  and one that needs a person to start it again is not. In a radio field the product must simply go on working.

### A radio on the board

- **The antenna at an edge or a corner**, as its maker says, with the copper-free area of the maker's drawing on
  every layer, and nothing tall near it. The board's ground is the antenna's other half: the maker says how much.
- **Far from clocks, memory, switching regulators and connectors**: the opposite edge where the board allows.
- The harmonics of step 2 that land in its band: the series resistors and drive settings of those sources matter
  most, and are named in the notes.
- Footprints: small capacitors (10 to 100 pF) to ground at the supply pins of fast drivers near the radio, since
  100 nF does little at gigahertz; a ring of bare ground with vias every 2 to 3 mm round the noisy part or the
  radio, for a shield can; tracks then leave under the ring on inner layers.

### Decoupling

- A capacitor at every supply pin, as the chip's datasheet lists them, with its vias to the planes at its own
  pads. The path's length matters more than the value: a millimetre of track is about a nanohenry (rule of
  thumb). A bulk capacitor on each rail where it enters, and at each regulator's output.

### Footprints placed now, fitted later

List them for the user with what each is for; they cost room, not money, when left unfitted (`pcbcraft
schematic set FILE REF --dnp yes`, or a variant: skill variants). Series resistors at clock sources; capacitor
pads after them; common-mode chokes on pairs; beads and capacitors on slow lines at connectors; the two ways of
joining each shell to ground; snubber and bootstrap resistor at each regulator; small capacitors near the radio;
the shield can ring; capacitors between supply and ground where fast nets change reference; spare capacitor
places on each rail.

### Room to measure

- A ground post or loop near each noisy source and each connector, for the short ground of a scope probe and for
  a near-field probe to be held the same way each time.
- A test point on every supply rail.
- Each cable reachable with a clamp-on current probe where it leaves the board, one cable at a time. That
  current is the best cheap sign of radiated trouble below a few hundred megahertz.
- Tell the user what such measurements are worth: a near-field probe finds a source and compares before with
  after, and cannot be turned into the lab's figure; indoors, reflections move a reading by up to 20 dB.

## 4. Check with the tool

After placing, and again after routing. Each line of the table is shown to the user as held, not held, or looked
at by eye. Where no command checks a condition, you look, and you say that you looked and how.

| Condition | Command | What it shows |
|---|---|---|
| The build-up; the plane each signal layer runs over, and how far away | `pcbcraft calc BOARD` | says when the build-up is none of the fab's; `pcbcraft stackups N` lists those, `pcbcraft layers BOARD N --stackup NAME` sets one (writes) |
| Which net each plane carries | `pcbcraft info BOARD`, `pcbcraft planes BOARD --list` | each layer's role and zones |
| Ground whole under a fast net | `pcbcraft line BOARD NET…` | `reference whole under all of it`, or the length and places where it is broken and by what (it then ends with status 1: a finding, not a failure) |
| A fast net on a layer over a supply plane | the same | told as `no ground on LAYER`; `--ground SUPPLY` then asks whether that plane is whole under it |
| Ground vias beside a fast net | `pcbcraft line BOARD NET --reach 2.5` | how many, and the longest stretch without one |
| Ground vias laid (writes) | `pcbcraft fence BOARD NET --pitch 2.5`; one at a time `pcbcraft copper BOARD --via GND:X,Y` | each via checked; those with no room left out and counted |
| A fast net kept to its layers, or without vias | `"layers"`, `"vias": 0` in its class (skill netclasses), then `pcbcraft check BOARD` | copper elsewhere is named under `keepout` |
| Planes cut into pieces | `pcbcraft fill BOARD` (writes), then `pcbcraft style BOARD` | `plane_split_pct`: the share of a plane outside its largest piece |
| Analog and radio apart from fast and switching | `pcbcraft classes BOARD` | `near` for nets, `close` for parts |
| Capacitors and crystals at their pins | `pcbcraft check BOARD` | each one too far from the pin it serves, and supply pins with none near |
| Ground points and test points | `pcbcraft check BOARD` (`probe` lines); `pcbcraft testpoints BOARD --net NAME` adds (writes) | corners without a ground point |
| A fast net's distance from the edge; the nearest ground via to each of its vias | `pcbcraft scene BOARD \| python3 SKILL_FOLDER/emc_distances.py NET… [--ground GND] [--edge 2] [--via 2.5]` | a line per net and per via; `<` marks copper nearer the edge than `--edge` mm and a via with no ground via within `--via` mm |
| What is near a place | `pcbcraft copper BOARD --at X,Y --radius R`, `pcbcraft pads BOARD REF`, `pcbcraft render BOARD --at X,Y --layer L -o FILE.png` | the copper, pads and a picture |

Most of these only read. Those marked "writes" change the board, as do `planes`, `route` and `classes --apply`
(the project's rules). In the workspace they write the board file itself and save a restore point
(`pcbcraft points BOARD`, `pcbcraft restore BOARD N`). To see what one would do and leave the board as it is:
`-o FILE` (all of them but `copper`), or `pcbcraft try fence BOARD NET --pitch 2.5`, which runs the command on a
copy and says what changed. `fill` only pours the zones, and still writes: say so before it is run.

How to read them:

- `line` reads the ground zones as they are drawn, so it needs the planes and not `fill`. On a board with no
  zone on the layer next to a track every net reads `no ground on LAYER`: that is a board without planes, not a
  finding about the net (see "What must be there first"). Ground is the net called GND; `--ground NET` names
  another (AGND, VSS), or asks the same of a supply plane. It changes nothing where no zone of that net lies
  next to the track. `--reach` is 1 mm unless given.
- `line` takes as the reference the layer next to the track that has ground under it, on either side. It does
  not weigh the distances: hold its answer against `calc`. A break is where the plane's zone ends, or where a
  track, via or pad of another net lies right under the track. A track between two holes whose clearances have
  run together is not seen.
- `line` counts ground vias along the track, not at each layer change: `emc_distances.py` gives the nearest
  ground via to each via (`SKILL_FOLDER` is the folder this file is in; Python's standard library only). It
  counts vias only: a ground pin of a through-hole part serves as well, so look at what it marks (`copper --at`).
- `check` prints a line only where something is wrong. No line about capacitors or crystals also means that
  the board has none: say which it is. Without a schematic beside the board it guesses pin types and which chip
  a capacitor serves from the nets' names, and says so in its `schematic` line.
- The `probe` lines of `check` about corners are advice: each names a corner with no ground point for a probe's
  clip. A ground point near a noisy source or a connector is what "Room to measure" asks: a loop or test point
  on ground in the schematic, or `pcbcraft testpoints BOARD --net GND`, which chooses the place itself. Where
  none is wanted, the note the line suggests lets the corner be. They may wait until the layout has settled.
- A class kept to one layer is set before routing. Laid again on a routed board (`route --link NET --anew`), a
  net with no room on its layer is taken back as it was, and `check` goes on naming it.
- `fence` and `copper --via` refuse a via that would stand too near other copper. A place with no room for one
  is a finding: say so, and move a part or a track if the user agrees.
- `style` sees a plane cut in two, not a long slot that leaves it in one piece. The pictures draw tracks, vias
  and pads, not the poured plane: what is left of a plane after filling is seen in KiCad or in the editor. Look
  there under every fast net, and where vias stand in rows.

`pcbcraft highlight BOARD --nets A,B --title "…"` shows the user the nets you are talking about, when the board
is open in their editor (otherwise it says that no editor shows the board, and the marks wait for one).

## 5. Write it down

The answers of step 1, every decision, every condition not held and every open point go into the project's
notes, tied to the nets, parts or places they are about. The next session, the reviewer and the board's report
(`pcbcraft report BOARD`) read them there.

```sh
pcbcraft notes BOARD --add "EMC: for homes, class B; USB and Ethernet cables to 3 m; plastic box" --kind decision
pcbcraft notes BOARD --add "EMC: SD_CLK on the back over the 3V3 plane; 10 nF to ground at both ends" \
    --kind decision --about /SD_CLK,C41,C42
pcbcraft notes BOARD --add "EMC: no room for a ground via by the layer change of /CLK50" --kind warn --about /CLK50
pcbcraft notes BOARD --add "Firmware: lowest drive and slow slew on /SD_CLK, /CLK50; spread spectrum on" \
    --kind open --about U1
```

`decision` for what was agreed and why, `warn` for a condition not held, `open` for what someone must still do
or try: firmware settings, values of unfitted parts, things to measure. Later measurements are `--kind measure`,
and an open point is settled with `pcbcraft notes BOARD --done N --say "…"`. Each note is committed to the
project's repository as it is written, under git's name unless `--by WHO` says who wrote it.

Then show the user one table: each condition, held or not, where, and what is proposed.

## Never without asking

- Add, remove or change a part. Protection, filters and optional footprints are proposals until the user agrees.
- Split a ground plane, open a ground plane to tracks, or change the layer count, the build-up or the planes.
- Lay ground vias or add test points (`fence`, `copper --via`, `testpoints`), or route. Show first what it
  would do (`-o FILE`, `pcbcraft try`); each is a restore point the user can go back from.
- Drop a condition, or loosen a figure, so that a check reads well. A condition not held is a `warn` note.
- Say that the board passes, meets a standard, or is ready for the lab. Say which conditions hold.

## What is not there

- No verdict: no limit is computed, no field is solved, nothing is simulated. The conditions come from common
  practice and makers' guides; a board that holds them all can still fail, and its cables and box count as much
  as its copper.
- No command lays the row of ground vias round the board, or checks that it is there.
- `check` knows only the rules' edge clearance; a fast net's distance from the edge, and a ground via by each
  of its vias, come from the script beside this file, not from a command. A capacitor between two planes at a
  layer change nothing finds.
- `calc` names the plane a layer runs over and `info` the net on it. `line` tells it of one net; nothing warns
  of a whole signal layer over a supply plane or far from any plane. After a change of layer count, read both
  again: the planes stay on the layers they had.
- A slot in a plane made by holes in a row, or a plane narrowed without being cut, is not found.
- Nothing measures a regulator's hot loop, the size of its switch node, or what runs under its coil.
- Nothing checks that a protection diode stands at its connector with a short way to ground, that a filter is
  by its connector, or that a series resistor is at the driving pin: placement groups put them there, and you
  look after placing.
- A radio's copper-free area is held only when it is drawn as a rule area in KiCad; nothing compares it with the
  maker's drawing. Harmonics in a radio's band are your arithmetic.
- Sources and their frequencies are not known to the tool: `classes --nets` reads names.
