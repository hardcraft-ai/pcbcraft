---
name: schematic
description: Draw and change a KiCad schematic by talking, with the pcbcraft command - start a new one, find symbols in KiCad's libraries (a part by its name, family or package), put them on the sheet, join pins with labels, wires and power symbols the way the project's drawing style says, set values, footprints and part numbers, move, turn and remove parts - and pick, change or learn the drawing style (where parts go, how pins are joined, the colours), from a style that comes with PCBCraft or from examples. Use when the user asks to start a board from nothing ("let's make a board, start with a DB15 and an STM32F072 in 64 pins"), add or change parts in a schematic, connect pins, asks how the schematic is drawn or wants it drawn like an old radio, a lab instrument or a phone, or wants a style of their own.
---

# Drawing a schematic with pcbcraft

The schematic is KiCad's own file, changed one command at a time: each command reads the file, changes it and
writes it back, and the Schematic tab in VS Code draws it again. It stays a schematic the person opens and edits in
KiCad as ever. Do not change it while KiCad has the project open (pcbcraft refuses).

## From nothing to a board

The person says what they want in a sentence or two; you do the steps and show the result.

> "Let's make a board: start with a DB15 connector and an STM32F072 in its 64-pin package."

```sh
pcbcraft schematic new ~/PCBCraft/name/name.kicad_sch --title "Name"      # in the workspace, see the pcbcraft skill
pcbcraft schematic symbols stm32f072 64          # pick the one whose package fits: LQFP-64 is ...RBTx / ...R8Tx
pcbcraft schematic symbols db15                  # a DB15 is DA15 in KiCad (DE15 is the 3-row VGA one): ask which
pcbcraft schematic add name.kicad_sch MCU_ST_STM32F0:STM32F072RBTx
pcbcraft schematic add name.kicad_sch Connector:DA15_Socket --footprint Connector_Dsub:DSUB-15_Socket_Horizontal_P2.77x2.84mm_EdgePinOffset9.40mm
pcbcraft schematic connect name.kicad_sch U1.VDD U1.VDDA U1.VBAT U1.VDDIO2 --net +3V3
pcbcraft schematic connect name.kicad_sch U1.VSS U1.VSSA --net GND
```

> "Make a 10 cm × 12 cm four-layer board for it."

```sh
pcbcraft erc name.kicad_sch                      # the person sees the errors first (open pins are expected while drawing)
pcbcraft new name.kicad_sch --layers 4           # the board from the schematic
pcbcraft place name.kicad_pcb --size 100x120
```

Then on as the pcbcraft skill says (planes, routing, checks). When the schematic changes after that,
`pcbcraft update BOARD` brings the board along.

Say what you did in a line or two, and what is still open: the `check` line after every change lists the pins with
nothing at them yet. A pin meant to stay open takes `noconnect`.

## Finding a part

`pcbcraft schematic symbols WORDS…` searches every library KiCad has (and the project's own): each word must be in the
symbol's name, description, key words or footprint. Words may be the part (`stm32f072`), the package (`lqfp64`,
`0402`), what it is (`ldo 3.3`, `usb c receptacle`). The list shows pins, the description and the footprint.

- The organisation's preferred parts come first when it keeps a SourceCraft catalogue: `★` a preferred part with
  nothing missing, `☆` one that still misses something (`sourcecraft preferred` says what), with its number.
  Take a ★ part when it does the job; say so when you take another.
- Choose the plainest symbol that fits; when the choice matters (pins or socket, which package, which variant),
  ask, naming the two or three choices in a line each.
- A symbol without a footprint (`footprints DSUB*` in the list): give one with `--footprint LIB:NAME` when adding.
  Generic parts (`Device:R`, `Device:C`, `Device:LED`) need the size: `Resistor_SMD:R_0402_1005Metric`, and so on.
- Prefer parts JLCPCB stocks: `--field LCSC=C25744` when you know the number (the pcbcraft skill's `parts`
  command fills them on the board).

## Putting parts on

`pcbcraft schematic add FILE LIB:NAME` numbers it on (R1, R2 …), puts it in free room on the sheet and prints where.

- `--near REF.PIN` puts it by that pin, on the side the pin points to: a decoupling capacitor `--near U1.VDD`, a
  pull-up `--near U1.NRST`.
- `--at X,Y` (mm from the sheet's top left, y down) when you have laid the area out yourself; `--rot 90` turns it
  (a resistor lying down), `--mirror x|y`.
- A part of several units (a dual op-amp) goes on whole; `--unit N` puts one unit on.
- `--value`, `--footprint`, `--field NAME=VALUE` (MPN, LCSC, …), `--dnp` for a part not fitted.

`pcbcraft schematic pins FILE REF` lists a part's pins: number, name, kind, which way it points, net. Read it before
joining: pin names are what you join by.

## Joining pins

`pcbcraft schematic connect FILE REF.PIN… --net NAME` joins the pins on one net. A pin is named by number or name
(`U1.12`, `U1.PA9`); a name on several pins is every one of them (`U1.VSS`).

How it is drawn is the project's style (below): a short stub and a net label at each pin, or wires with square
corners between pins near each other, and power symbols for supplies and grounds (`+3V3`, `GND`, `+5V`, …: those in
KiCad's power library). Pins side by side get one rail and one symbol. `--as labels|wires|mixed` draws one join
another way.

- Name nets for what they carry: `USART1_TX`, `LED_RED`, `I2C1_SDA`, not `NET1`. Wires need no name.
- Joining a pin that is on another named net is refused, with or without `--net`: two nets would become one.
  `disconnect` it first.
- A wire that would cross a part or touch something else is not drawn. In `mixed` (and a style that wires) such
  pins are joined by a label instead, and the command says so; with `--as wires` asked, the command refuses and
  changes nothing, so no label stands where a wire was meant. A made-up label name is one no net has yet.
- A pin's net goes by the name it has on that sheet (the sheet's own label of it, or a supply or global name), never
  by another sheet's path. A supply name that is a label on the sheet (a hierarchical `VDD_1V8`) is joined by that
  label, not by a power symbol: a symbol would make a second net of the same name.
- `pcbcraft schematic disconnect FILE PIN…` takes away what joins a pin (its stub and label, or the wire up to the
  next branch). Several pins at once each stop where the wires branched before any was cut, so what stays keeps
  its wire; a wire left leading to nothing goes too, and so does the name that stood on it;
  pins still wired together keep the name, put on what is left of their wire. `noconnect` flags pins that stay open. It says the net each
  pin was on: give that name back with `connect … --net NAME`. A hierarchical label at a cut pin goes only when
  another label of its name stays on the sheet (it is the sheet's port).
- `connect` without `--net`, on pins with no name on the sheet, takes the name the project's board has for them,
  so a net cut and joined again keeps its name and its copper. Only pins the board does not know get a made-up name
  (`U7_7`): name those with `--net`.
- A wire that cannot go straight or round one or two corners finds its way round parts and texts on the 1.27 mm
  grid, and round other wires too: a longer way with no crossing is taken before a shorter one across a wire, and
  a wire never runs along another, through a part or over a reference, a value or a label. A pin with a label or
  wires on it already is joined from wherever on them is nearest, with a dot where three ends meet, and no stub.
- Only when no way round is left does a wire cross another, straight across, and only with `--as wires`: the
  command then says how many it crossed. In `mixed` the pins get a label instead, and `rewire` leaves the labels
  as they are. A style that does not mind crossings says `"crossings": "free"` (the default is `avoid`).
- After every change the command lists the wires of two nets that cross on the sheets, each with its place
  (`check  1 wire(s) cross: A and B at (x, y)`): a crossing drawn by hand shows there too.
- `--via X,Y` says where a wire runs, when the way found is not the way wanted: `connect FILE J1.1 U12.1 --via
  45.72,63.5` draws from the first pin by the point to the second, and several `--via` are passed in order. Each
  leg still finds its own way and keeps off everything, so a point is a corner you choose, on clear paper: not on
  a wire, a pin or a label, nor beside a part. A wire leaves a pin straight out, never sideways across its end.
- A port (hierarchical label) or a name gets its place the same way: `connect FILE U12.3 --net PWR_EN --via
  101.6,91.44 --via 109.22,91.44` draws a wire from the pin, or from the wires it has, to the last point and puts
  the name there, reading the way the wire arrives. Ports of one name on one run of wire become one: the newest
  stays, the other goes with the piece of wire that led only to it, and the command says so. So `connect PIN
  --net PORT` on a pin wired to that port moves the port to the pin.
- A port that stands joined to nothing is where the net of its name is led: `connect PIN --net NAME` draws a wire
  from the pin, or from the wires it has, to the port, from behind it when there is a way so that it reads on as
  it was turned. Pins wired without `--net` are only wired, and the command says that the port waits. The pins
  wired to the one named go onto the net with it.
- A point of `--via` that lies on the first pin's own wire is where the new wire leaves the net, and one on the
  second pin's wire is where it meets it.
- Two pins in line are joined by one straight wire: a wire that comes level with a pin runs straight into it,
  with no step at the end of the pin's stub.
- A supply the board has the pins on (`+3V3`) is drawn by its symbol on the wire, where its drawing has clear room,
  never by a label beside a symbol; `connect PIN --net +3V3` on a pin that has the symbol on its wires adds nothing.
- A label that a flag or a part brought along at the end of its stub goes when the stub is wired to a wire that
  carries the name already.
- A wired net that has a name gets it once, as a plain label on the wire where the name has clear paper: along a
  level run, then running past its end, then up an upright run, then across the wire as a flag, up or down. Only
  when none of these is clear does it stand at the first pin, and the command says that it lies over something:
  the parts are then nearer each other than the name is long, and moving them apart is what makes room.

- Boards that end up on one panel (a main board and its daughters) each keep a series of references, so that the
  panel has no two TP12: `schematic add FILE Connector:TestPoint --ref TP70+` takes the first free number from 70.
  A test point is added out of the BOM (`in_bom no`): nothing to buy.

## Changing and taking away

- `pcbcraft schematic set FILE REF --value 4k7 --footprint … --field LCSC=C25900 --ref R10 --dnp yes`;
  `--field NAME=` takes a field away.
- What placement needs from the person, kept in the schematic so that no one says it twice:
  `pcbcraft schematic group FILE regu U6 C1 C14 C18` puts parts in one placement group (they are placed together,
  round the one bound to an edge, else the one of most pins; `group FILE none U2` keeps a part out of every group a
  placer infers, `group FILE --remove U6` takes it out), `pcbcraft schematic edge FILE J1 right` binds a part to
  that edge of the board (`none` frees it). They are the fields `PCBCraft Group` and `PCBCraft Edge`, hidden on
  the sheet; `pcbcraft schematic FILE` lists them, the app's schematic view marks them (a coloured frame with the
  group's name, an arrow to the edge; in the editor the user can pick parts there and group them or bind one to an
  edge from the panel at the bottom), and `pcbcraft fields BOARD` carries them to the footprints, where
  `pcbcraft place` pulls a group together and puts an edge part at its edge. Group a connector with its own
  protection or level shifter, a regulator with its capacitors, a relay with its driver; ask before grouping
  across what the sheet keeps apart. A part is found on whichever sheet it is drawn. To agree the groups of a whole
  board with the user, from a proposal (`pcbcraft groups BOARD`), use the skill placement-groups.
- `set FILE REF --at X,Y | --by DX,DY | --rot 90 | --mirror none`: the stubs, labels, ports and power symbols at its
  pins go with it. A longer wire at a pin follows the pin with square corners, round what is in its way; when it
  cannot without crossing or touching something the move is refused and says which pin to `disconnect` first.
  A move that would put a pin on a wire of another net, or the part on another part, is refused too.
- `pcbcraft schematic move FILE R3@60.96,76.2 R4.2@71.12,82.55 C25.1@96.52,66.04/90 R7+2.54,0 U3/180` moves several
  parts as one change: all of them, or none, with the reason. `REF@X,Y` puts the part's own point there,
  `REF.PIN@X,Y` that pin, `REF+DX,DY` moves by, `/ROT` after any of them turns, `REF/ROT` only turns. `--plan FILE`
  reads them from a file, one on a line (`# ` starts a remark). A part may come to rest where another of them
  stood. A supply symbol or a flag moves by its reference (`'#PWR86@66.04,58.42'`), which a refusal names.
- A port (hierarchical label) moves by its name in the same command: `PWR_EN@109.22,91.44`, with `/180` to have it
  read to the left. It leaves the pin it hung at (the command says which pin is then off the net) and stands on
  clear paper, joined to nothing, until `connect` leads the net to it. A port on a longer wire of its net is not
  moved this way: `connect PIN --net NAME --via X,Y` gives that one another place.
- `pcbcraft schematic shunt FILE REF[.PIN] [--pins 1,8] [--caps C1,C2|none] [--with TP4] [--value 1R] [--net NAME] [--sheet S]`
  puts a current-sense resistor into a part's supply: the part's supply pins (one pin, the pins of `--pins`, or all
  of its power inputs) and their bypass capacitors (those between the rail and ground on the sheet; when another
  chip there feeds from the rail too it lists them and asks for `--caps`) go onto a new
  net (default `<rail>_<REF>`), and a resistor of class `Shunt` (`--ref RS1+`, footprint 0603) joins it to the
  rail. `--with TP4` takes other parts' pins on the rail along (a test point there becomes the shunt's sense
  point on the part's side); test points left on the rail are named, since one may be wanted there. What the
  cut left hanging goes back on the rail by a label, a hierarchical label of the rail moves to the
  shunt, a power symbol of the rail left feeding nothing is taken away, and a PWR_FLAG on the new net keeps ERC
  quiet. When the rail has no capacitor left it says so: copy one to the regulator's output.
  `REF.PIN,REF.PIN…` puts pins of several parts behind one shunt (a chip and the module fitted instead of it:
  `U22.7,U22.15,U22.18,U21.2 --caps C169,C170,C85,C86`). `--current A` (the peak) picks the package by the power,
  twice in hand, and says the drop; a value under 1 Ω without it gets a note. `--at X,Y` puts the resistor there.
  The nets are read again before anything is kept: if any net joined another (a wire's end on a wire running
  past, which KiCad joins and its check does not report), or a moved pin ended on a net with other pins, the
  whole shunt is refused and nothing is written. Run `erc` after it and show the user the two nets.
- `connect … --net NAME` takes the name as the sheet knows it. A name the sheet has as a hierarchical label gets
  another hierarchical label (a local one would rename the whole net after it). The board's name of a net
  (`/TOP-MCU/VDD_1V8`) is turned into what the net is called on the sheet (`BME_VDD_1V8`). A name new on the sheet
  makes a net of the named pins alone and a `note` says so, with the sheet's names that look like it: on a
  sheet fed through the hierarchy read the note, and give the sheet's name or the board's.
- Every edit (add, set, connect, remove…) reads the nets again after writing: an edit that joined two nets that
  were apart is refused and the sheet put back, with the nets and a pin of each named.
- `pcbcraft schematic remove FILE REF…` takes parts away with what hangs off their pins, nothing further.
  `pcbcraft schematic remove FILE --loose-labels` takes away labels joined to nothing (ERC: "Label not connected");
  hierarchical labels stay, they are the sheet's ports.
- `pcbcraft schematic text FILE "Power" --at 20,20 --size 2.5` for a heading over an area;
  `pcbcraft schematic page FILE --paper A3 --title … --rev …` for the paper and the title block.

After a series of changes run `pcbcraft erc FILE` and tell the person what is left.

## Sheets of their own

A drawing grown too big for one page is split into hierarchical sheets, a block of the circuit each (supply,
controller, a measuring front end):

`pcbcraft schematic sheet FILE --new NAME --parts U7,U8,R9,C13,… [--sheet S] [--at X,Y] [--file F.kicad_sch]`

- The parts go with every unit, and so do their wires, labels, junctions and flags that touch nothing else. The new
  sheet (`NAME.kicad_sch` beside the one they leave) keeps them where they stood; its box takes their place on the
  sheet they leave (`--at` puts it elsewhere).
- Names go as KiCad gives them: a net that crosses the box's edge gets a pin and keeps the name it had above; a net
  wholly inside gets the sheet's path (`/TDT/TDT_MIX`); a supply (power symbol, global label) gets its own symbol
  inside and no pin. A crossing net with no name is named after a moved pin (`R2_1`): name it first with
  `connect … --net` when a better name is wanted.
- The circuit is compared before and after; when it is not the same, the files are put back and the differences
  said. Ask which parts go together before running it: the boundary nets it prints are the sheet's interface,
  and few is good.
- The new sheet keeps the parent's paper and the places the parts had: put it in order as told under "Laying the
  sheet out", run `pcbcraft erc FILE` after, and tidy the parent sheet where the box went.
- A board made from the flat drawing follows with `pcbcraft update BOARD --apply`: each footprint's link to its
  symbol (path, sheet name and file) is set to the new sheet, the nets wholly inside are renamed, and their copper
  stays to the last segment. The net class patterns in the `.kicad_pro` follow the names (a wide one such as
  `/EC_*` gets `/EC/EC_*` beside it), and so do net names in the project's JSON files (classes.json, measuring
  points, logic analyser headers). Notes are only named. Run `check` after: it should say what it said before.

### The top sheet: boxes round the one most joined

Once the circuit is in sheets, the sheet that holds their boxes is drawn as a block diagram:

`pcbcraft schematic sheets FILE --layout [--hub NAME] [--size W,H] [--no-colours] [--rename] [--sheet S] [--dry-run] [--json]`

- The box joined to the others by the most nets goes in the middle (`--hub` names another), and up to four
  boxes most joined to it stand at its sides, right, left, below and above in that order; others go to the
  corners. Every box gets the same size, at least 60.96 × 50.8 mm and larger when its pins need it (`--size`
  sets it; a size too small for a side's pins is refused), and a fill colour of its own, the middle one light
  blue (`--no-colours` keeps the fills).
- The pins a box and its neighbour share go on their facing sides, opposite each other, joined by straight
  wires. A pin that goes elsewhere too, or to a part on the sheet, gets a short stub and a label along it.
  Other pins go on the side away from the neighbours.
- The wires and labels that joined the boxes before are taken away and drawn anew; what else is on the sheet
  (connectors, notes, a part or two) is moved in its groups below or beside the boxes, whichever fits the
  smaller paper, and the paper is set.
- A free text that says a box's name (a heading from before the parts went into their sheet) goes onto that
  sheet; one that stands by no part on this sheet is said, with the command to move it (`text --to SHEET`) or
  take it away.
- A net that had a label on the sheet keeps its name, even where a straight wire alone would join it: net
  classes and the board go by the names. `--rename` lets a net joined by a plain wire lose its label (KiCad
  then names it after a pin): run `update BOARD` after.
- The circuit is compared before and after and nothing is written when it is not the same. `--dry-run` prints
  where each box would go and the links. Run it again after adding a sheet: boxes stay where they were when
  nothing else changed. Run `pcbcraft erc FILE` and look at the sheet after: long notes that overlapped
  something before still do, and they set the paper size; move them into a box or make them shorter.

### A sheet drawn elsewhere

A tested block kept in a sheet archive (a `.kicad_sch` with a `sheet.toml` beside it) comes in as a hierarchical
sheet of its own:

`pcbcraft schematic sheet FILE --add SRC.kicad_sch [--name NAME] [--at X,Y] [--sheet S] [--nets PORT=NET,…]`

- A copy `NAME.kicad_sch` (SRC's file name without `--name`) goes beside the sheet it is added to. The archive is
  only read. Each symbol is used by this project under the new box, so KiCad shows its reference, not `R?`.
- A reference taken anywhere in the design gets the next free number of its letters (`ref R1 → R7`), power
  symbols too; the units of one part keep one reference. Tell the person the renumbering it prints.
- The box gets a pin for each hierarchical label of SRC, shaped like the label, at `--at` or in free room.
- Hidden fields on the box say where the copy came from: `Source` (the git remote, the path in the repository and
  the last commit that changed it, ` (modified)` when the file differs from it; the absolute path when git does not
  keep it), `Source_sha256` (of the bytes read) and `Source_version` (from `sheet.toml`). Comparing them with the
  archive later tells whether it moved on: for a sheet from ModuleCraft `pcbcraft check` says so in a `module` line, where
  `modulecraft` is installed, and `modulecraft outdated BOARD` says what changed. Take the new sheet into the next
  revision with `--update` (below), or before this one is ordered; a board already made keeps its own.
- `--nets 5V=+5V,SIG=IR_TX` draws a stub out of each named pin with the net at its end: a supply by its power
  symbol, any other name by a label, as `connect` does. Pins not named stay open and are listed (`open`); join them
  later with labels of the port's net above. A port the sheet does not have is refused. The schematic is read back
  (KiCad's netlist where KiCad is) to see each pin on its net; on any failure every file is as it was.
- A second use of one sheet (the same file twice) is not made yet: a copy under another `--name` is a sheet apart.
  A sheet with sheets inside is not taken in yet.
- KiCad's check reports a label above that reaches nothing but the box as `Label not connected` (or as connected
  to one pin) until a part on that sheet is joined to it; the nets are right, the netlist shows them.

To bring such a sheet up to what its original is now, in place:

`pcbcraft schematic sheet FILE --update NAME [--from SRC.kicad_sch] [--nets PORT=NET,…] [--sheet S] [--discard] [--dry-run]`

- Run it with `--dry-run` first, go through what it says with the person, then without. The original is found by the
  box's `Source` (`modulecraft show` says where the module is); `--from` when it has moved.
- A part the original still has keeps its reference and its identity, so `pcbcraft update BOARD` keeps its footprint,
  place and tracks. `new` parts get free references, `gone` ones leave. `set` lines are what the original sets
  otherwise now (value, footprint, fields, `dnp`); `circuit` what joins otherwise, A before and B after.
- The box stays where it is with its pins and their nets. A new pin comes under the last one (`pin new`; `--nets` puts
  it on a net, else it is `open`), one no more there goes with its stub and label (`pin gone`, with the net it was
  on). A port that was renamed shows as one of each: give the new one the old one's net.
- `kept`: values, footprints, fields and fitting changed in the copy since it was taken, told by the original as it was
  then, from its git history. Where the original has changed the same thing too, the line says so: ask which is right.
- Parts, joins or texts changed in the copy cannot be merged: it stops, lists them and writes nothing. `--discard` lets them
  go. A copy that was developed on for this board is better left as it is, taking over by hand what is wanted. Without
  the history every difference is listed that way.
- Then `pcbcraft erc FILE`, and `pcbcraft update BOARD` for what it means on the board.

## Labels that could be wires

`pcbcraft schematic rewire FILE [--sheet S] [--nets A,B] [--max MM]` joins the labels of a net on one sheet by
wires where a wire runs clear of parts, other wires and other labels, and is no longer than `--max` (50.8 mm);
the label the wire stands for goes. One label of each net stays so the net keeps its name; hierarchical and
global labels stay, they join sheets. What could not be wired is said and stays a label. The circuit is checked
to be the same, names too, and the sheet is put back when it is not. Run it on a sheet whose parts stand near
each other (after `sheet`, once the sheet is laid out): on a sheet where they stand far apart little fits, and a
label is the better drawing there. `--dry-run` says what it would do. Run `tidy` after: a new wire can run under
a value.

## A sheet tidied by hand: back on the grid

A part dragged in KiCad may come to rest off the grid, and what is then drawn to it is off the grid too: wires
that look joined and are a quarter of a millimetre apart come of this. After the user has tidied a sheet by hand,
run `pcbcraft schematic snap FILE [--sheet S]`: each part moves by the one step that puts its pins on the grid
(the style's, 1.27 mm), and wire ends and corners, junctions, labels and no-connect flags go to the nearest grid
point, less than half a step each. The circuit is compared before and after, and nothing is written when it
would differ: two pins less than a step apart that are not joined are then named with their places, for the
user to move apart. `--dry-run` lists what is off the grid and where (exit 1 if anything is). Run on the top file
without `--sheet` it goes through every sheet below it as well, and says under which sheet each thing is.

## The file as KiCad writes it

A sheet pcbcraft saves is written the way KiCad 10 itself saves it: the items in KiCad's order (by kind, then by
uuid), points side by side on a line, each new part, name and field in KiCad's form. When the user then opens the
sheet in KiCad, moves a few things and saves, the difference between the two files is what they moved and
nothing else. A sheet that an older pcbcraft wrote is put in this form the next time something on it changes:
that one change is larger than what was asked for, and says nothing about the circuit. Files of KiCad 9 are left
in their own form.

## Checking a sheet: everything in one run

`pcbcraft schematic check FILE [BOARD] [--sheet S]` looks at every sheet of the schematic and changes nothing. Run
it after drawing, and after the user has tidied a sheet by hand:

- `erc`: KiCad's electrical check, each error and warning with its place (`pcbcraft erc FILE --json` alone gives
  the same as data: `errors` and `kinds`, `warned` and `warning_kinds`).
- `same`: with BOARD named, that the schematic is still the circuit the board was made from.
- `grid`: what joins and stands off the grid (`snap` puts it back).
- `crossings`: wires of two nets across each other.
- `through`: a wire through a part, through a sheet's box, or over the text of a label or port, its own
  included (a wire that runs on past a port's point lies under its frame: end the wire at the port, or put the
  port at the end of the line); and a part drawn on another (`R3 lies on the PWR_FLAG symbol #PWR86`).
- `dots`: a join of three or more lines (wire ends and pins, a wire running on past counting twice) with no
  dot. pcbcraft puts the dot in at every join whenever it writes a sheet; `snap` does it for a sheet tidied by hand.
- A wire over a supply symbol or its name, or touching them, is told under `through`; `connect` keeps off them.
- `moved off`: a pin with nothing at it standing next to the free end of a wire, as a part dragged in KiCad
  without its wires leaves it; join it again with `connect`.
- `texts`: a reference, a value, a label or a free text over a part's body, a pin, a wire or another text,
  measured from KiCad's drawing. Each line names what the text is over and by how much (`R4 value "4k7" lies over
  R4 by 2.03 × 1.33 mm`); strokes that reach less than a tenth of a millimetre into something are not counted, and
  a text beside a body between two pins is in free room. A label over a part's body or a supply symbol is told as well,
  and so are the names of two supply symbols over each other (a GND under one part, a +3V3 above the next). `tidy` moves references and values clear; labels and
  wires are for moving by hand or with `disconnect` and `connect`.
- `bends`: a wire that turns more than once between two things (pins, names, supply symbols, dots), with its two
  ends and its first corner: a step of a grid step or two says that one of the parts stands out of line by that much,
  a way round says that something stands in the way. These are told but not counted as wrong (a loop round a part
  turns by its nature); move the part in line (`set REF --by 0,-1.27`) and join again, or join a rail's pins in the
  order they lie along it.

Told but not counted: `bends` (a wire that turns more than once) and `branches` (a pin that sits on a line where
the line branches: a pull-up, a capacitor between two lines). A part reads as joined to a line by a short wire from
a dot on the line; `move REF+0,-2.54` lifts it off and draws that wire, the line staying whole.

Each thing found is one line with its sheet and place, `at (x, y)` in the sheet's millimetres, so it can be gone
to and put right; the last line counts them, and the exit code is 1 if there are any (warnings alone do not
count). `--sheet S` keeps the drawing checks to one sheet (`/` is the top one); `--json` gives the same as data.
Without KiCad (`--no-kicad`) the electrical check and the texts are left out, and open pins and labels on each
other are named by pcbcraft's own, rougher measure. A sheet is done when this says `nothing found`.

## Texts that lie over each other

Every text has a box the size KiCad draws it, and no box may lie over another, a part's body, a pin or a wire.
The texts of a small part (a resistor, a capacitor, a test point: up to three pins) stand as one block beside it,
level, the reference above the value: right of the part, else left, above or below, a side without pins first.
They stand upright only where no level place is clear. A value that only repeats the symbol's name
(`SolderJumper_2_Bridged`, `TestPoint`) is hidden when the texts are placed; a resistor's, capacitor's or
inductor's value never is. `add` places them so, `move` and `connect` place them again
when the part turned or a new wire or name came onto them, and a part whose texts stay clear is left as it is.

`pcbcraft schematic tidy FILE [--sheet S]` puts the texts of a small part that lie over something, stand upright
or apart, back as that block, measured from KiCad's drawing; any other reference or value that lies over a part's
body, a pin, a wire or another text goes the least way to where it is clear, near its own part; a free text (a
heading) may go further.
It reads where KiCad draws each text (kicad-cli), so it needs KiCad. A supply symbol's name that touches a wire goes the least way clear, within 2.54 mm of where it was.
`--dry-run` lists the collisions without
writing: use it as the check after any change to a sheet. Labels stay on their wires and power symbols with their
names: what is left is said, and is for moving the wires or the parts (`set --at`). `\n` in the words of `text` starts a new line. A free text no longer wanted:
`pcbcraft schematic text FILE "Words" --remove [--at X,Y]`. One that belongs on another sheet:
`pcbcraft schematic text FILE "Words" --to SHEET [--at X,Y]` (it keeps its place). `sheet --new` takes a heading
along with its parts: a free text within 10 mm of the parts that go, nearer to them than to any part that stays.

## Checking that the circuit did not change

`pcbcraft schematic same FILE --rev HEAD` compares the schematic with what git has of it: the same parts, values
and footprints, and every net joining the same pins. Nets are matched by their pins, so a renamed net shows as a
`name` line and does not count (`--names` makes it count). `pcbcraft schematic same A B` compares two schematics,
or a schematic and its board (`B.kicad_pcb`; the board's holes and logos with no symbol are left out). Exit 1
when they differ, with each difference on a line: a part only on one side, a value or footprint changed, a pin
the part has on one side only, and `nets A … ≠ B …` for pins that moved between nets, with `(loose)` for a pin
joined to nothing. Run it after tidying a drawing or moving parts about, before the work is committed, and show
the person what it says.

## Checking each part's package

A part's package is said twice: by its footprint's name (`Capacitor_SMD:C_0603_1608Metric` is a plain 0603 chip)
and by its datasheet. They must be the same: a wrong footprint is the costliest mistake a board can carry.

```sh
pcbcraft packages FILE            # schematic or board: each part's package as the footprint says it,
pcbcraft packages FILE --json     # with its part number and datasheet beside
```

- Always tell chip sizes in inches (0402, 0603, 0805), the metric size in brackets when it helps: "0603 (1608
  metric)". A bare `C_0603`, `R_0402`, `L_0805` is KiCad's older naming and means inches too.
- For each part with a datasheet or a part number, read the package from the datasheet (its ordering or package
  section, or the maker's product page; for chip passives the part number says it: Samsung CL10… is 0603, CL05… 0402;
  Yageo RC0603…, UniOhm 0603WAF…): the package name, pins, pitch, body size.
- Compare: the same family, the same number of pins, the same pitch, the body within a tenth of a millimetre or so.
  An exposed pad, a different variant (a QFN without its pad, a wide SOIC against a narrow one) counts as different.
- This is part of your review, not something shown on the screen. Report it in three kinds:
  - **error, blocking**: the footprint and the datasheet say different packages (what each says). The board does not
    go to `fab` or `release` while one is open, unless the person has looked at it and says it is right.
  - **info**: a custom footprint whose name tells no package (`arilib:…`, a module's own): say what the datasheet
    says it should be, but it does not block.
  - could not tell (no datasheet, no number): list them in a line, not blocking.
  Parts that agree need no line each; say how many agreed.
- Change a footprint only when the person says so (`pcbcraft schematic set FILE REF --footprint …`).
- Do it when parts are added, and in the review before a board goes to be made.

## The marking on each package

What the maker prints on a part is in its datasheet: a "package marking", "marking information", "device marking" or
"top marking" table, often by order code. Small parts carry a short code instead of the name (a SOT-23 regulator
`2A7`, a SOD-323 diode `A2`). Read it when you check the package, and keep it in the part's `Marking` field:

```sh
pcbcraft schematic set FILE U1 --field "Marking=STM32U535 | RET6 | {YWW}"
pcbcraft schematic set FILE U5 --field "Marking=2A7"
```

- Lines parted by ` | `, top to bottom as printed; what changes from part to part (date code, lot, assembly site) in
  braces with the datasheet's letters: `{YWW}`, `{lot}`. Leave out logos.
- Take the row of the part's own order code: a suffix (temperature range, reel, revision) can change the marking.
- Only what the datasheet says. When it gives none, leave the field out rather than guess, and say so.
- The board view writes the marking on the part as it will look, and a camera check of an assembled board knows what
  to read on each part: a wrong or turned part shows.
- `pcbcraft packages FILE` lists the markings beside the packages.

## Laying the sheet out

The commands place parts where there is room; the layout is your judgement, following the style's rules
(`pcbcraft schematic style FILE` prints them). In general:

- Group by function, each group in its own area with a heading (`text`): power, the processor, each connector and
  what serves it.
- Signals run left to right; supplies up, grounds down.
- Before adding a group, choose its area (look at `pcbcraft schematic FILE --json`: where each part stands and its
  box) and add with `--at`, so the sheet reads as a whole and not in order of adding.
- After a group, ask the person to look at the Schematic tab, or show it with `pcbcraft highlight`.

`pcbcraft schematic layout FILE [--sheet S] [--paper A4] [--no-edges] [--max MM]` does the mechanical part of a
page: each hierarchical label goes out to the edge it faces, with a wire from the pin it stood at (a second label
of the same name joins the first port by a wire and goes); the smallest paper the drawing fits is chosen (or
`--paper`), and the drawing is moved to the middle of it, by whole steps of twice the style's grid (2.54 mm). Where no clear wire of `--max`
(127 mm) reaches, the label stays by its pin and is said: move the parts in its way, or leave it. Parts keep their
places to each other, so the grouping stays yours. A sheet split off with `sheet`, in order:

1. Move the groups near each other and in the order signals run (`set REF --by DX,DY` moves a part with its stubs
   and labels); a sheet whose parts stand where they stood on a big page has room for little else.
2. `layout`: ports to the edges, paper, middle.
3. `rewire`: labels between parts that now stand near each other become wires.
4. `tidy`: texts off the new wires.
5. `pcbcraft erc FILE` and `schematic same FILE --rev HEAD`.

Each step checks that the circuit is the same and keeps the sheet as it was when it is not; a second run of
`layout` finds nothing to do.

`layout` and `rewire` draw their wires as `connect` does: on the style's grid, round other wires where the style
says `crossings: avoid`. A port or a label that only a wire across another would reach stays where it is and is
said.

## Drawing a sheet anew

When the parts of a sheet are to stand somewhere else altogether, do it in this order; `--sheet S` on each.

1. `disconnect` every pin of the parts that move. Each net's port stays at one of its pins, and a flag joined by
   a label keeps the label. A pin flagged as not connected loses the flag: `disconnect` names those pins, and
   `noconnect FILE PIN…` flags them again once they stand in their places.
2. `move --plan FILE`: every part to its new place in one change, and every port to the place it is to have
   (`PWR_EN@109.22,91.44`). A port given no turn is turned to the wire that comes to it, unless coming from
   behind it is no more than two grid steps longer; give the turn (`PWR_EN@109.22,91.44/180`) to have it read
   one way. A port left hanging at a pin stands in the way of other nets' wires, and two of them
   can shut each other's nets out whatever the order. A refusal names the part or the pin in the way; nothing has
   moved, so mend the plan and run it again. Put flags and supply symbols that stood alone into the plan too.
3. Join again: the signal nets first, pin to pin (`connect A B`), then each port's net to its port (`connect PIN
   --net NAME`), with `--via` where the way matters. A pin whose wires reach the port or a label of the net
   already gets no second one, also in `connect A B --as labels`.
4. Then the rails and long runs, then the short joins, then supplies and grounds (`connect … --net +3V3`,
   `--net GND`).
5. `tidy`, then `check FILE BOARD`: the same circuit, nothing crossing, nothing on anything.

The order of the joins decides the picture: a wire drawn early is in the way of the later ones. When a wire takes
a long way round, it is being kept off something: look at the picture (`--svg`), then say the way with `--via` or
move what stands in it, and draw that wire before the ones it shut out.

## Shapes a reader knows

A style's rules say in words how its sheets are drawn (`pcbcraft schematic style FILE` prints them). Most rules
come to a few shapes, and a reader finds their way on a sheet by them. Place the parts for the shape first
(`add --at`, `set REF --at X,Y --rot 90`), then join: `connect --as wires` draws the short clear way between two
pins and goes round what stands between them, so where the parts stand decides the shape.

- **Stage after stage.** Signals go from left to right, a stage beside the next with two or three grid steps
  between them. Inputs come in as ports at the left edge, the output leaves as a port at the right, straight on from
  the last stage's output pin. A line from a port to its pin has one step in it at most: put the part at the
  port's height.
- **A pull-up or pull-down** stands upright right beside the port or pin it serves, above or below the line, a
  grid step or two off it: a short wire from a dot on the line to its pin, its supply or ground straight above or
  below it. Plan its pin 2.54 mm off the line, or `move` it off after joining: the line stays and the short wire
  is drawn.
- **Feedback round a part** (a gate made an oscillator, the resistor over an amplifier): a short loop round the
  symbol. From the output side straight down or up, level under or over the symbol clear of its reference and
  value, and in at the pin on the other side; the part in the loop lies in the level run. Join it pin by pin in
  the order of the loop.
- **A flip-flop halving a clock** (its inverted output back to its data input): a rectangle over the symbol and
  its supply's name; the output goes on level to its port, from a dot on the line.
- **A net with several ends** leaves the line at a dot, and each branch goes to the height of its pin before it
  turns in. Join the pins in the order they lie along the line, nearest first: branches then do not cross.
- **Supplies up, grounds down.** A supply pin gets a short upright stub with the supply's name at its end, a
  ground pin the ground symbol under it. No supply wire runs across the sheet. A pin that points sideways (a
  connector's) gets a stub out and a short leg up or down, so the symbol stands upright as on any other pin; only
  where that has no room does it lie on its side.
- **The supply in a row of its own** along the bottom of the sheet: the power unit of a part drawn in several
  units, its bypass capacitors side by side on one level rail with their grounds under them, the bead or regulator
  that feeds the rail at its left end, the power flag and a test point onto the rail from above.
- **Channels alike, one above the other.** Channels that do the same (a measuring one and its reference, left and
  right) are drawn the same, at the same x, one above the other; the stage that takes them both stands after
  them, halfway between them in height. Draw one, then give the parts of the next the same places a fixed step
  lower.
- **A connector's lines.** Each line leaves its connector pin level, at the pin's height, and stays at that
  height; its port stands at the end of the line where the line stops, not at the edge of the page (give the port
  that place in the plan, `NAME@X,Y`). Pull-ups hang from the supply symbol straight down onto their own lines,
  one a few steps further along than the next, so that no pull-up's wire crosses another line. A resistor in
  series lies level in the line; a pull-down goes straight down from a dot on it. The supply pin rises to a level
  rail above the lines: the rail goes on to the switch or regulator, capacitors hang down from it, the test point
  and the power flag stand on it from above. Join the rail's pins in the order they lie along it (`connect J1.1 TP6.1
  --via X,Y`, then `TP6.1 '#PWR86.1'`, then on to the regulator): the line runs straight under the test point and the
  flag, meeting each at its tip.
- **A part between two pins of a chip** (a timing capacitor, a divider) stands level at the height of the pin it
  serves; its other end goes by one upright to the rail, and a part in parallel with it shares that upright.
- **Room for a name.** A name takes its length in letters times 1.27 mm and a step at each end. Where a line is to
  carry a name, put the parts at its ends that far apart before joining: no name then lies on a part. A name or a port at
  the end of an upright wire reads level where it has room.
- **A name only where it tells something** (an oscillator's output, a test point's net): level, on the wire right
  after the pin. Texts level; a reference and a value beside their symbol (right of an upright resistor), never on
  a wire or another text.

Two things hold whatever the style: wires of two nets do not cross where a way round is to be had, however long,
and everything stands on the grid. When `connect` says that a wire crosses, or draws the loop the wrong way round,
the parts stand wrong for the shape: `disconnect` the pin, move the part (`set --by`) so that the way wanted is
the short one, and join again. After each shape run `pcbcraft schematic check FILE BOARD --sheet S`; the sheet is
done when it finds nothing.

## The drawing style

A style is how the project's schematic is drawn, as data in `schematic-style.json` beside the schematic: how pins are
joined (`connect`: labels, wires, mixed; `stub`; `power`: symbols or labels; `labels`: local or global; `wire_max`;
`crossings`: avoid or free),
room around parts (`spacing`), which way signals run (`flow`), rules in words (`rules`) and the colours the
Schematic tab shows it in (`colours`: page, line, body, text, number, wire, bus, cross, label, hier, sheet, dnp).

```sh
pcbcraft schematic style FILE                      # the project's style, its rules, and the styles there are
pcbcraft schematic style FILE tube-radio           # pick one
pcbcraft schematic style FILE --set spacing=12.7 --set colours.page=FFFFFF   # change it for this project
pcbcraft schematic style FILE --save-as mine      # keep it as one's own, for every project
```

Styles that come with PCBCraft:

| style | looks like |
| --- | --- |
| labels | stubs and net labels, power symbols; KiCad's colours (the default) |
| wires | wires between near parts, labels for far ones; KiCad's colours |
| tube-radio | the service sheets of old valve radios: one signal line stage after stage, rails top and bottom, all wired; dark ink on aged paper |
| instrument | the service manuals of lab instruments: assemblies in boxes (A1, A2 …), test points with their readings, wires inside, labels between; black on white |
| phone | the dense sheets of phone boards: labels everywhere, rails named PP3V3_MAIN, one function a sheet; grey on white |
| dark | labels, on a dark page |

The person picks one in the Schematic tab too (the list at the top). One's own styles are files in
`~/.config/pcbcraft/styles/NAME.json`: `{"style": "wires", "rules": [...], "colours": {...}}`, starting from another.

### Learning a style from examples

The person may want the look of something they like: "draw it like an old Philips radio", "like the HP 3478A manual".

1. **From a KiCad schematic they have**: `pcbcraft schematic style FILE --learn THEIRS.kicad_sch --save-as NAME`
   measures it (wires against labels, stub length, room between parts, supplies by symbols or labels) and keeps the
   result as their own style.
2. **From pictures** (a scanned service sheet, a PDF page they give, or public pages you find): look at two or three
   and write down what makes the look, in the style's terms: how signals run across the sheet, how supplies and ground
   are drawn, wires or labels, how nets are named, how parts are grouped and labelled, how dense it is, the ink and
   paper colours. Start from the nearest style that comes with PCBCraft and save the rest as their own:
   `--set` for the values, and the rules and colours into `~/.config/pcbcraft/styles/NAME.json`. Read the rules back
   to the person in a few lines and ask whether that is the feel they meant.
3. Keep only what was learned (the rules in your own words, the measures, the colours). The example pictures and
   documents are someone else's work: do not copy them into the project or a repository.

Then draw with it, and when the person corrects something ("labels, not wires, between the boards"), change the
style so the next sheet follows it too.
