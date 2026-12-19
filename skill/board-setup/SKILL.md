---
name: board-setup
description: Set up a KiCad board's make-up with the user by talking, not with a form - the number of copper layers and the fab's build-up, which inner layers are planes for which nets, the direction tracks take on each layer, the default track, clearance and via, vias covered by solder mask (tented) or open - shown as a short list of what the board is now, a few questions, then a list of proposed changes with the reason and the command for each, applied when the user agrees. Use when the user asks what a board's settings are, wants to change the layer count, planes, routing directions or rules per layer, tented or open vias, asks "what should this board be", or starts on a board that has never been set up.
---

# Setting up a board

The user does not fill in a form. You read the board, show what it is in a few lines, ask what only the user knows,
and propose the changes as a list they can say yes or no to, line by line. `pcbcraft` does the writing; every
command that writes the board saves a restore point first, so any change can be taken back
(`pcbcraft points BOARD`, `pcbcraft restore BOARD N`).

The board must be in the workspace (or opened in the editor in place) for commands to write it. A board anywhere
else is read only: take it in with `pcbcraft adopt` first.

## 1. Read the board

```sh
pcbcraft info BOARD          # size, parts, copper, rules, build-up, each layer's role and direction, classes, habits
pcbcraft calc BOARD          # the build-up in the file, layer by layer, and whether it is one of the fab's
pcbcraft classes BOARD       # net classes and how many nets each holds
pcbcraft planes BOARD --list # which nets would get planes, ranked by the pads hanging on them
pcbcraft check BOARD         # how it stands now: open links, faults, the fab's limits
```

## 2. Show what it is now

Not the commands' output: a short table in the user's language. For example:

| | now |
|---|---|
| layers | 4: F.Cu signal (h), In1 GND plane, In2 GND plane, B.Cu signal (v) |
| build-up | 1.51 mm, not one of the fab's |
| default rules | track 0.2, clearance 0.15, via 0.7/0.3 |
| classes | 3V3 0.35/0.1, GND, PGA 0.15/0.1 |
| vias | covered (tented) |
| state | 12 links open, 3 faults |

Say in one line what stands out: a build-up nobody makes, two planes for the same net, a supply class narrower
than its current needs, a radio line on a two-layer board.

## 3. Ask what only the user knows

Few questions, only those the board cannot answer, in one message. Pick from:

- What does the board carry? The largest current and the highest voltage, radio, USB/Ethernet/CAN pairs, fast
  clocks, sensitive analog.
- Who makes it and how many? Layer count is mostly a question of price: two layers are cheapest, four are the
  usual answer for radio, fast pairs or a dense board.
- Parts on one side or both? Hand soldering or rework?
- Will the board be probed: a test jig on vias and pads (`jig` skill), or a scope probe on vias?

If the user says "you decide", decide, and say what you assumed.

## 4. Propose, as a list

One row per change: what, now, proposed, why, the command. Leave out what stays. For example:

| | now | proposed | why |
|---|---|---|---|
| build-up | not the fab's | JLC04161H-7628 1.6 mm | impedances and the order need a real one |
| In2.Cu | GND plane | +3V3 plane | two GND planes, supply has none |
| directions | default | F h, In1 plane, In2 plane, B v | as the default; kept as a habit so every run uses it |
| default track | 0.2 | 0.2 | |
| vias | covered | open on the back | the jig probes vias from below |

Then the commands, in the order of step 5.

### What to propose

Layers and planes:
- **2 layers**: front h, back v; ground poured on the back where there is room. Fine for slow logic and supplies
  of a few amperes. Radio and fast pairs on two layers need wide tracks or coplanar ground: say so.
- **4 layers**: signal, GND, power, signal is the common choice; signal, GND, GND, signal when radio or fast
  pairs need ground under both outer layers and the supplies can run as wide tracks. An inner layer that carries
  tracks gets a direction across its neighbour's.
- **6 layers and up**: every signal layer next to a plane; ground planes more than power planes.
- Two planes for the same net, a plane with no zone filled, or a supply with many pads and no plane: point it out.
- For a product that must pass EMC tests, which plane each signal layer runs over and how far away
  (`pcbcraft calc BOARD`) decides more than the count: that is the `emc` skill. Point there, and do not repeat
  its work here.

Directions per layer (`h`, `v`, `45`, `135`, `x` both diagonals, `any`, `plane`, front first):
- Neighbouring signal layers cross: h over v, 45 over 135. Two signal layers with the same direction next to each
  other route badly and couple.
- `any` on a crowded outer layer under fine-pitch parts lets short escapes go their own way.
- A plane layer is `plane`: no tracks, vias pass through.
- The default (front h, back v, inner layers 45, 135, any …, planes where zones cover the board) is often right.
  Store a different one as a habit so every later run follows it:

  ```sh
  pcbcraft habits BOARD --set "layer directions" '{"options": {"route": "--layers h,plane,plane,v"}, "does": "front across, back along, inner layers planes", "why": "agreed when the board was set up"}'
  ```

  The habit is made if there is none of that name; `--scope project` makes it hold for every board of the
  project. A habit for a different number of layers is ignored, so after changing the layer count set it again.

Rules per layer and per net: these are class rules, not layer rules. A radio line kept to the front, a pair
without vias, a supply at its width: that is the `netclasses` skill. Point there when the answers show such nets,
and do not repeat its work here. The default class you may set here:

```sh
cat > /tmp/default.json <<'EOF'
{"classes": [{"name": "Default", "track_width": 0.2, "clearance": 0.15, "via_diameter": 0.6, "via_drill": 0.3}]}
EOF
pcbcraft classes BOARD --apply /tmp/default.json
```

Narrower than the fab allows is refused by `check`; wider than the narrowest pad's width means necks at pads.

Blind and buried vias (HDI), when through vias leave no room - balls at 0.5 mm pitch or less, a card too
small for its parts:
- They cost: the board is pressed more than once and the fab quotes it after an engineer's review. Offer
  them when `pcbcraft probe` says the board is hard and shows that blind vias make it easier (its `blind` line),
  or the user asks; not as a default.
- **1+N+1** is the usual and cheapest: laser holes from each outer layer to the next one in (0.1 mm, pad
  0.25 mm, filled with copper, so they may stand in a pad), buried holes through the middle, stacked where a via
  goes deeper. The fab's catalogue has build-ups for it on 4 to 10 layers (the laser goes only through a thin
  prepreg such as 1080, 2116 or 3313 between the outer two layers): `pcbcraft layers BOARD N --hdi 1+N+1` picks one.
- **2+N+2, 3+N+3**: two or three laser steps a side, for the densest parts; no catalogue build-up has them, so
  `layers --hdi 2+N+2` writes one to agree with the fab, and prints how the board is made, step by step.
- **No laser** (`no-laser`): buried holes only, through the middle of the board, so inner layers join without
  taking room on the outer ones. Any build-up takes it, the fab's usual 4-layer one too (its 7628 prepreg is
  too thick for a laser). `no-laser cores no-buried` drills the cores alone before the one pressing: the cheapest
  step past through vias. Offer it when the outer layers are crowded but the parts are not so fine that only a
  hole in the pad will do.
- Words: `cores` (buried through each core too), `steps` (after each pressing), `no-buried` (cheaper: no drilling
  of the middle), `staggered` (no hole stacked on another: better yield, more room taken).
- Then route with `--blind` (the structure written into the board) or `--hdi STRUCT`; `check` and `fab` name the
  order and every hole the fab does not make.

Vias in the solder mask:
- **Covered (tented)**: the default. No solder runs into them, no bridge to a pad nearby, the board looks clean.
- **Open**: when a jig or a probe touches vias, or the vias are to be soldered (a wire, a thermal via under a part
  meant to take solder). Open on one side only is possible.

## 5. Apply, when the user agrees

Only the rows agreed, in this order, because each one depends on the one before:

```sh
pcbcraft layers BOARD 4 --stackup JLC04161H-7628   # layer count and build-up; a new count takes the tracks up
pcbcraft planes BOARD --net /GND --net +3V3        # inner layers to planes (layers with zones are left alone)
pcbcraft planes BOARD --island In2.Cu:+1V35        # another supply's island on a plane layer, over its pads
pcbcraft classes BOARD --minimums                  # the fab's minimums where the project sets none (check says when)
pcbcraft classes BOARD --apply default.json        # default rules
pcbcraft habits BOARD --set "layer directions" '…' # directions, kept
pcbcraft layers BOARD --vias covered               # or open
```

Keep what was agreed and why as a note, so the next session knows it was decided:
`pcbcraft notes BOARD --add "4 layers: radio and USB need ground under both outer layers" --kind decision --by claude`.

Then show the same table as in step 2, with the new values, and say what is next: a board whose layer count
changed has no tracks, so `pcbcraft route BOARD`, or `route --rest` where tracks were kept. When the board is open
in VS Code the tab shows each command as it runs; `pcbcraft diff BOARD` after routing shows what changed place by
place.

## Do not

- Do not change the layer count of a routed board without saying that its tracks go.
- Do not propose what the user did not ask about and the board does not need: a setting that is fine stays out
  of the list.
- Do not write a configuration file of your own. The board file, the `.kicad_pro`, the `.kicad_dru` and the habits
  hold everything; KiCad reads the first three.
