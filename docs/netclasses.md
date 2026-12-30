# Net classes and component classes

A net class says what kind of track a net gets: how wide, how far from other copper, with what via. PCBCraft's
router lays every net by its class, and KiCad checks every net against it. A component class says what kind a part
is (analog, fast digital, radio), and the placer keeps the kinds apart that ask for it. Which net and which part
belongs in which class is a judgement made from the schematic. PCBCraft does not make it for you: it gives the facts to judge by, does the
arithmetic, and writes the decision down where KiCad and the router both read it. The method for making the judgement
is in [skill/netclasses/SKILL.md](../skill/netclasses/SKILL.md), written for an AI working with you and readable by a
person.

## The build-up comes first

Every width for an impedance follows from the layer build-up: how far the track is from the plane under it, and
what lies between. `pcbcraft calc board.kicad_pcb` prints the build-up the board file carries and what every copper
layer runs over. A new KiCad board carries KiCad's own starting values, which no maker builds; the command says so.
Set the build-up the board will be made with (`pcbcraft stackups 4`, then
`pcbcraft layers board.kicad_pcb 4 --stackup NAME`) and the planes (`pcbcraft planes`) before anything else.

## The arithmetic

```sh
pcbcraft calc board.kicad_pcb --z0 50                 # width of a 50 ohm track, per layer
pcbcraft calc board.kicad_pcb --diff 90 --gap 0.2     # width of each track of a 90 ohm pair, 0.2 mm apart
pcbcraft calc board.kicad_pcb --z0 50 --coplanar 0.2  # 50 ohm with ground beside the track, 0.2 mm away
pcbcraft calc board.kicad_pcb --amps 2 --rise 10      # width for 2 A at 10 K, and how many vias
pcbcraft calc board.kicad_pcb --volts 48              # how far apart conductors must be at 48 V
pcbcraft calc board.kicad_pcb --width 0.3             # the other way: what a 0.3 mm track gives
```

The impedances come from closed formulas (Hammerstad and Jensen for the microstrip, the stripline as IPC-2141 gives
it, the conformal mapping of the grounded coplanar line, IPC-2141's coupling terms for pairs), the currents from the
fit to IPC-2221's chart, the spacing for a voltage from IPC-2221's table of electrical clearance. The impedances
and currents are good to a few percent and leave out the solder mask and the slope a track etches
to. For a board ordered with controlled impedance the maker's own calculator has the last word: compare, and take
the maker's width where they differ.

## What shows of the nets

`pcbcraft classes board.kicad_pcb --nets` lists the nets that show something: the other half of a pair (by the names
of the nets, `_P`/`_N`, `+`/`-`, `DP`/`DM`, `CANH`/`CANL`, or of the pins they end on), supplies and ground, pins
named like an antenna or a radio port, crystal and clock pins, fast data (SPI, a memory card, USB, PWM: `fast`, which
a clock is too), the switching node of a converter, pins named like the input of an amplifier or a converter or like
a reference, and the voltage a net's name speaks of (`+24V`, `VDD_1V8`). A name a person gave a net (`/SPI_MOSI`,
`/AIN2`) counts like a pin's, for fast and analog nets. For each net: its pads, its class, its pins with part and value, and its narrowest pad. `--all` lists every net. These are signs, not verdicts:
a net named `/ANT_SW` is a control line, and a supply's current is nowhere in the file.

## Writing the classes

The classes go into a file:

```json
{
  "classes": [
    {
      "name": "USB",
      "zdiff": 90, "diff_pair_gap": 0.2, "clearance": 0.2, "layers": ["F.Cu"],
      "nets": ["/USB_P", "/USB_N"],
      "pairs": [["/USB_P", "/USB_N"]], "within": 0.5,
      "why": "USB 2.0 to J1, 90 ohm, kept on the front over the ground plane."
    },
    {
      "name": "Analog",
      "nets": ["/AIN?", "/VREF"],
      "apart": {"from": ["USB", "Fast"], "by": 1.0},
      "why": "Inputs of the 16 bit converter U2 and its reference: away from the pair and the clocks."
    },
    {
      "name": "Fast",
      "nets": ["/SPI_*", "/MCO"],
      "why": "SPI to the converter at 8 MHz, the clock out of the microcontroller."
    },
    {
      "name": "Supply 2A",
      "track_width": 0.8, "via_diameter": 0.8, "via_drill": 0.4,
      "nets": ["+5V", "/VBUS*"],
      "why": "U3 is rated 2 A. 0.78 mm at 10 K on an outer layer; two 0.4 mm vias where it changes layer."
    }
  ]
}
```

| Field | Meaning |
|---|---|
| `name` | The class. `Default` changes the default class. |
| `track_width`, `clearance` | mm. What is left out is taken from the Default class. |
| `among` | mm. The clearance among the class's own nets, where that is to be less than its `clearance` to everything else: see "A class insulated from the rest" below. |
| `via_diameter`, `via_drill` | mm. |
| `diff_pair_width`, `diff_pair_gap` | mm, for KiCad's pair router and its checks. |
| `zdiff` | ohm. The class is a pair held to this differential impedance at its `diff_pair_gap` (0.2 mm when none): the pair's width, and the track width with it, are worked out from the board's build-up. See "Held to an impedance" below. |
| `z0` | ohm. One track held to this impedance; its track width is worked out the same way. |
| `coplanar` | mm, with `z0`: ground poured beside the track on its own layer this far from it (a grounded coplanar line). |
| `nets` | Net names. `*` stands for any run of characters, `?` for any one. A plain name means that net and no other. Left out for a class the project has already: its nets stay as they are. |
| `pairs`, `within` | Pairs of nets whose routed lengths may differ by `within` mm at most. |
| `match` | The same for more than two nets: `[{"nets": ["/D0", "/D1", "/CLK"], "within": 1.0}]`. A name with `*` or `?` stands for every net it matches, as in `nets`: `["/DDR_A*", "/DDR_CK"]`. |
| `layers` | Copper layers its tracks are kept to: `["F.Cu"]` for a radio line on the front. A rule, written into the `.kicad_dru` as KiCad's `disallow track`: the router looks for a route only there and leaves a link open rather than leave them, and `check` counts a track elsewhere as KiCad does. |
| `vias` | `0`: no vias on its nets, the same way (`disallow via`). |
| `apart` | Classes this one should keep away from, and by how many mm: `{"from": ["Fast"], "by": 1.0}`. A wish, kept where there is room. |
| `why` | The reasoning, for whoever reviews the file. Not written into the project. |

`pcbcraft classes board.kicad_pcb --apply classes.json` writes the classes and their nets into the `.kicad_pro`
(a class of the same name keeps the figures you did not give; its list of nets is replaced when you give one and
kept when you give none; other classes are left alone, except that a net named outright for a class here leaves the
class that named it before) and the lengths that must agree into the `.kicad_dru` beside it, as `skew` rules that KiCad's own check
reads. Rules you wrote yourself in that file stay, and so do the rules of classes not in this file. It warns about
a name that matches no net, a net asked into two classes, a figure below the fab's standard (a via by the fab's own rule:
at JLCPCB a 0.2 mm hole in a 0.45 mm pad costs nothing extra), nets that end on
pads narrower than their track, a clearance larger than the gaps between the pads themselves, and ground left in a
class with a narrower track than the supplies' (its tracks from a pad to the via of its plane would be laid that
thin; `route` and `check` say the same for as long as it stands).

`pcbcraft try classes board.kicad_pcb --apply classes.json` does it on a copy and tells what would change: the
classes that are new or changed and the nets that move from one class to another, with the same warnings. The
project is left as it was; `--keep` takes the result. With `-o OUT` the board goes to `OUT` with its project file
and rules beside it instead.

`pcbcraft classes board.kicad_pcb` shows the classes as they stand, for every match the routed lengths, and where
classes that wish to keep apart come nearer than wished.

## Held to an impedance

A width for an impedance holds for one build-up only: the same 90 ohm pair is 0.30 mm wide on a 4-layer board
with 0.2 mm prepreg under the front, and 0.19 mm on a 6-layer one with thinner prepreg. A class that says
`"zdiff": 90` or `"z0": 50` keeps the target, not only the width it gave last time:

- `classes --apply` works the widths out from the build-up the board carries (`calc`'s formulas), on the first
  layer in the class's `layers`, else the board's first layer that is not a plane, and prints what it found.
- The target goes into the `.kicad_dru` as a rule named after it (`pcbcraft impedance zdiff 90 gap 0.2 on F.Cu:
  USB`), which also gives KiCad's interactive router the width on that layer (`track_width (opt …)`).
- `pcbcraft layers BOARD N` and `layers BOARD N --stackup NAME` work the widths out again for the new build-up,
  into the output's project and rules, and say what they were; `layers BOARD --refit` does only that.
- `pcbcraft classes BOARD` says, for every class held to an impedance, the width the build-up gives and whether
  the class still has it.

The width is for one layer. A pair the router may take to an inner layer would need another width there: keep a
class held to an impedance to its layer (`"layers": ["F.Cu"]`), or say in `why` that the other layers do not
matter for it.

## Voltage and clearance

The clearance of a class is the room its nets keep from all other copper. For most nets the default is right. A
net at a higher voltage needs more: `pcbcraft calc board.kicad_pcb --volts 48` gives the spacing inside the board,
under solder mask, between bare pads and between the leads of parts. A track ends on bare pads, so the class takes
the bare figure. Up to 30 V that is 0.1 mm, less than any board's default, and nothing needs doing; from 31 V it is
0.6 mm, and from 151 V 1.25 mm.

The voltage that counts is the one between two conductors, and a class's clearance holds against everything, the
net's own neighbours at the same voltage included. That is on the safe side and costs room.

### A class insulated from the rest

A group of nets that must stand well away from everything else, but not from each other: the mains side of a board,
the high side of an isolated converter. Give the class the distance to everything else as its `clearance` and the
distance between its own conductors as `among`:

```json
{"name": "Mains", "clearance": 5.0, "among": 1.25, "track_width": 4.7,
 "nets": ["AC_L", "AC_N", "AC_SW", "PE"],
 "why": "230 V. 5 mm to the low voltage side by the product's safety standard; 1.25 mm between its own conductors."}
```

The router and `pcbcraft check` keep both figures as hard clearances. For KiCad the class carries the large
clearance, so its zone fills and its check keep it too, and a rule in the `.kicad_dru` takes it back to the smaller
figure between two nets that are both in the class. `--apply` warns where the pads themselves stand nearer than
either figure allows: there the part's own geometry is tighter than what was asked, and no routing can mend that.

These are spacings for function. Insulation that protects people (mains, anything that can be touched) follows the
safety standard of the product, which asks for more and counts the path along the surface as well. That is not
worked out here.

## Keeping apart

Some nets are better off away from others: the input of a converter from a clock, a reference from a switching
node. A class says so with `apart`. It is a wish, not a clearance:

- The router keeps to it in its second stage. First every net gets through, with the wishes left out. Then, as
  each net is routed again around the others, a step inside the wished distance of a net of the other class costs
  double, and inside half that distance three times (`--shy`, default 1): the nearer, the dearer. A new way is
  taken when it is cheaper counted so. No connection is given up for a wish, and a larger wish costs none either.
- KiCad shows a warning, not an error, wherever the two classes come nearer than wished: the wish is written into
  the `.kicad_dru` as a rule of severity `warning`. Pads of one part that stand side by side show up there too,
  and cannot be helped.
- `pcbcraft classes board.kicad_pcb` lists the pairs of nets that run nearer than wished, with the length of track
  and the nearest approach, the longest first, and the length in all.

Tracks on different layers do not count: with a plane between them they do not see each other.

How far is far depends on the board. Over a plane the field of a track stays close to it, and a millimetre is ten
times the height of a track above the plane of a four layer board. Without a plane under the tracks it reaches
further, and what really keeps two circuits apart is where their parts stand.

## Component classes

Parts are sorted like nets. `pcbcraft classes board.kicad_pcb --parts` lists what shows of each part: how many of
its pins stand on radio, analog, fast and switching nets (supplies and ground count for nothing), and what that
makes it: `radio`, `analog`, `fast`, `switching`, or `mixed` for a part with pins of more than one kind, as a
converter or a microcontroller with analog inputs has. Signs again, for a person or an AI to judge.

The decision goes into the same file as the net classes:

```json
{
  "component_classes": [
    {"name": "Analog", "parts": ["U7", "R1?", "C13"], "apart": {"from": ["Fast", "Switching"], "by": 5.0},
     "why": "The current monitor with its shunt and filter."},
    {"name": "Fast", "parts": ["Y1", "IC1", "R42"]},
    {"name": "Switching", "parts": ["U10", "L1"]},
    {"name": "Mixed", "parts": ["IC4"]}
  ]
}
```

| Field | Meaning |
|---|---|
| `name` | The class. Net classes and component classes are named apart: an `Analog` of each is two things. |
| `parts` | References. `*` stands for any run of characters, `?` for any one. A class given with parts is taken off every part that had it and put on these. |
| `apart` | Classes whose parts this one should stand away from, and the room wished between the outlines of two parts, mm. |
| `edge` | The edge of the board these parts stand at: `top`, `bottom`, `left` or `right`, as the board is seen from its front. For connectors that should all leave on one side. A part whose body reaches past its pins on one side (a connector's opening, a lamp's lens) is turned so that this front looks out over the edge, and is not turned again. |
| `out_of` | Names of rule areas of the board that these parts keep out of. The area is a rule area drawn in KiCad and given a name; it need forbid nothing by itself. |
| `why` | The reasoning, for whoever reviews the file. |

`--apply` writes the classes onto the footprints of the board, as KiCad's own component classes, and each wish
into the `.kicad_dru` as a `courtyard_clearance` rule of severity `warning`. The board file is written only when a
part's classes change; the zone fills stay, since no copper moves. From there:

- `pcbcraft place` puts the parts of a class with an `edge` at that edge, and keeps the parts of a class out of
  the areas it names; in the rules file the area is a `disallow footprint` rule that KiCad's check reads too, and
  the edge a remark that only the placer reads. A rule area that forbids footprints outright keeps every part the
  placer moves out of it, class or none.
- `pcbcraft place` pays for every millimetre missing between two parts that wish apart, as for that much wiring
  (`--shy`, default 1; 0 leaves the wishes out). Overlaps and the board's edge still come first. A board without
  component classes is placed exactly as before.
- KiCad's check warns where the courtyards of two such parts are nearer than wished.
- `pcbcraft classes board.kicad_pcb` lists the classes with their parts and, under `close`, the pairs of parts
  that stand nearer than wished, the nearest first. It measures between the boxes around the parts, which is a
  little stricter than KiCad's measure between the courtyards as drawn.

With a plane inside the board, parts on opposite sides wish nothing of each other: the plane stands between them.
On a board without one, a part under another is as near as one beside it. (KiCad's check looks at one side at a
time, and so says nothing about those.)

A part of two kinds (`Mixed`) wishes nothing and stands where its wiring puts it, which is between the two.

KiCad keeps a footprint's component classes in step with the schematic: when a board is updated from its
schematic, classes written only onto the board may be taken off again. Running `--apply` once more puts them
back. The lasting way is to give the symbols the field `Component Class` in the schematic.

## Seeing the classes

The app draws the classes in colour, in all three views (*Classes* in the bar above the board turns it off):

- A net with a class wears the class's colour as a rim around its tracks, vias and pads. In the views where
  the copper wears the colour of its layer a dark line keeps the rim apart from it.
- A link still to be made wears the colour too, in 3D and in the *Unrouted* panel: before a track is laid it
  shows where the mains, the supplies and the pairs will have to go. Links of nets without a class stay pink.
- A part with a component class stands on a tile of the class's colour, a little larger than the part; a part of
  two classes on a tile of two stripes.
- A class of one name wears one colour, on nets and parts alike: the analog tracks and the analog parts are the
  same green. Names that say what a class carries (mains, analog, radio, switching, fast, USB, supply) get the
  same colour on every board; other names take theirs in the order they come.
- The classes of the board stand as chips beside the buttons, each with the number of its nets and parts and,
  as a tip, its figures and what it wishes to keep away from. Pointing at a chip shows that class alone.

That is for the eye: a part of one colour standing among another, a lone track of a class far from the rest of
it, an analog net running beside the switching ones. What the classes wish in millimetres, and where the board
does not keep it, is said by `pcbcraft classes` under `near` and `close`.

`pcbcraft scene` gives a viewer the same: `net_class` (per net, 0 for the default class, k for the k-th of
`classes`), `classes` on every part, and the wishes as `apart` and `part_apart`. The app's list of open links names the net
of each (`[x1, y1, x2, y2, net]`).

## Lengths that must agree

After routing, `pcbcraft tune board.kicad_pcb` (in the app: *Match lengths*) makes the shorter nets of every match
as long as the longest. It folds part of a straight run into a meander: bumps to one side with cut corners, their
legs three track widths apart, standing out a millimetre at most (`--amplitude`, `--spacing`). Bumps go to one side of a run where that is enough, and to both, turn and turn about, where one side has too little room. A bump is laid only
where all of it keeps the clearance to everything else. Where there is no room the net stays short and the command
says by how much: move the parts apart, allow a higher bump, or decide the difference does not matter.

`--match DDR_B0` (a class's name, or a net of the match; several with commas) lengthens only those matches. A tighter
match inside one, such as the pair DQS0_P/DQS0_N inside the byte, still holds its two nets together: they are
lengthened as one, or left as they are where one of them has no room. A net of a match that is not joined yet is
named `open`: its length is of the copper laid so far, so route it first. Meanders that would bring a fault are not
written over the board; each new fault is named with its place, and with `-o OUT` the board goes to OUT anyway for a
look (the command then ends with 1).

Nets held against a clock (`against`) are lengthened into their window beside it. Tune shortens nothing, so where some
are longer than the window allows, the clock itself is tried longer, its pair together, and kept so where fewer nets are
left outside, counted over every group held against that clock. The line `clock` names it. A clock not joined yet, or
one that also holds a group `--match` leaves out, is left as it is.

A length is the tracks of the net and, through every via, the height between the layers its tracks meet there, the
way KiCad counts it.

## Not there yet

- The two tracks of a pair are routed as two tracks, each at the class's width, not side by side at the pair's gap.
  Where the coupling matters, route the pair in KiCad with its pair router: the width and gap are in the project.
- A class cannot yet hold a net to one layer or forbid it vias, as a radio line wants. Look at such nets after
  routing.
- A track wider than a pad on its net: the router lays the whole net at the default width, with a warning.
- A net on a plane gets one via at each pad, whatever its current.
- Keeping kinds of parts apart is all the placer knows of analog design. It does not turn a converter so that its
  analog pins face the analog side, split a ground or draw a guard ring.
