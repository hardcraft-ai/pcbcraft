# Net classes

A net class says what kind of track a net gets: how wide, how far from other copper, with what via. PCBCraft's
router lays every net by its class, and KiCad checks every net against it. Which net belongs in which class is a
judgement made from the schematic. PCBCraft does not make it for you: it gives the facts to judge by, does the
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
pcbcraft calc board.kicad_pcb --width 0.3             # the other way: what a 0.3 mm track gives
```

The impedances come from closed formulas (Hammerstad and Jensen for the microstrip, the stripline as IPC-2141 gives
it, the conformal mapping of the grounded coplanar line, IPC-2141's coupling terms for pairs), the currents from the
fit to IPC-2221's chart. They are good to a few percent and leave out the solder mask and the slope a track etches
to. For a board ordered with controlled impedance the maker's own calculator has the last word: compare, and take
the maker's width where they differ.

## What shows of the nets

`pcbcraft classes board.kicad_pcb --nets` lists the nets that show something: the other half of a pair (by the names
of the nets, `_P`/`_N`, `+`/`-`, `DP`/`DM`, `CANH`/`CANL`, or of the pins they end on), supplies and ground, pins
named like an antenna or a radio port, crystal pins, the switching node of a converter. For each net: its pads, its
class, its pins with part and value, and its narrowest pad. `--all` lists every net. These are signs, not verdicts:
a net named `/ANT_SW` is a control line, and a supply's current is nowhere in the file.

## Writing the classes

The classes go into a file:

```json
{
  "classes": [
    {
      "name": "USB",
      "track_width": 0.3, "clearance": 0.2,
      "diff_pair_width": 0.3, "diff_pair_gap": 0.2,
      "nets": ["/USB_P", "/USB_N"],
      "pairs": [["/USB_P", "/USB_N"]], "within": 0.5,
      "why": "USB 2.0 to J1. 90 ohm on F.Cu over In1 (JLC04161H-7628): 0.30 mm at 0.2 mm gap."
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
| `via_diameter`, `via_drill` | mm. |
| `diff_pair_width`, `diff_pair_gap` | mm, for KiCad's pair router and its checks. |
| `nets` | Net names. `*` stands for any run of characters, `?` for any one. A plain name means that net and no other. Left out for a class the project has already: its nets stay as they are. |
| `pairs`, `within` | Pairs of nets whose routed lengths may differ by `within` mm at most. |
| `match` | The same for more than two nets: `[{"nets": ["/D0", "/D1", "/CLK"], "within": 1.0}]`. |
| `why` | The reasoning, for whoever reviews the file. Not written into the project. |

`pcbcraft classes board.kicad_pcb --apply classes.json` writes the classes and their nets into the `.kicad_pro`
(a class of the same name keeps the figures you did not give; its list of nets is replaced when you give one and
kept when you give none; other classes are left alone) and the lengths that must agree into the `.kicad_dru` beside it, as `skew` rules that KiCad's own check
reads. Rules you wrote yourself in that file stay. It warns about a name that matches no net, a net asked into two
classes, a figure below what the maker makes, and nets that end on pads narrower than their track.

`pcbcraft classes board.kicad_pcb` shows the classes as they stand and, for every match, the routed lengths.

## Lengths that must agree

After routing, `pcbcraft tune board.kicad_pcb` (in the app: *Match lengths*) makes the shorter nets of every match
as long as the longest. It folds part of a straight run into a meander: bumps to one side with cut corners, their
legs three track widths apart, standing out a millimetre at most (`--amplitude`, `--spacing`). Bumps go to one side of a run where that is enough, and to both, turn and turn about, where one side has too little room. A bump is laid only
where all of it keeps the clearance to everything else. Where there is no room the net stays short and the command
says by how much: move the parts apart, allow a higher bump, or decide the difference does not matter.

A length is the tracks of the net and, through every via, the height between the layers its tracks meet there, the
way KiCad counts it.

## Not there yet

- The two tracks of a pair are routed as two tracks, each at the class's width, not side by side at the pair's gap.
  Where the coupling matters, route the pair in KiCad with its pair router: the width and gap are in the project.
- A class cannot yet hold a net to one layer or forbid it vias, as a radio line wants. Look at such nets after
  routing.
- A track wider than a pad on its net: the router lays the whole net at the default width, with a warning.
- A net on a plane gets one via at each pad, whatever its current.
