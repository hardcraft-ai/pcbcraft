---
name: stackup-search
description: Find out which layer stack-ups a KiCad board routes on before working hard on any one of them - the layer count, which inner layers are planes, a plane layer opened to tracks in any direction, inner signal layers free in direction or held to 45/135 - each tried on a few placements through pcbcraft's queue, then the ones that route shown with a plain description (and their price when pcbcraft quote gives one), and only then the user asked how cheap the board must be, before honing the cheapest that works or choosing one. Use when a board leaves links open after routing, when the user asks how many layers a board needs, whether to go from 4 to 6 layers, whether a plane layer can carry tracks, or says "try other stack-ups", "what does this board need", "it does not route".
---

# Which stack-ups does the board route on

A board that leaves a few links open is not to be won by hours of tuning: another layer costs about as much as a
lunch in a small batch, and a plane layer opened to tracks may cost nothing. So first find the stack-ups on which
the board routes at all, cheapest first, describe them, and let the user choose: hone the cheapest that works, or
take a more generous one and be done.

Everything runs through the queue (`pcbcraft queue add … -- route …`), so the user follows it on the queue's page
and nothing of theirs is written over. Work on copies; the user's board is changed only at the end, when they
have chosen.

## 0. The nets sorted first

The search answers "on which stack-up does this board route, and route right", and right includes the lines that
need an impedance, a current or a clearance. That is known only when the nets are sorted into classes (skill
netclasses): pairs with their impedance, supplies with their current, radio lines, nets at a higher voltage.
`pcbcraft classes BOARD` shows how they stand. A board with nothing but the Default class and a supply class or
two, and nets named like `D+`/`D-`, `CANH`/`CANL`, `TX_P`/`TX_N` or an antenna pin, is not sorted: sort it before
step 1, it is a standard step and not an extra. A board whose nets truly carry nothing special says so in a line.

A class that gives its target (`"zdiff": 90`, `"z0": 50`, skill netclasses) keeps the impedance in the rules
file, not only the width. `pcbcraft layers BOARD N -o COPY.kicad_pcb` then works the widths out again for the
copy's build-up and prints them (`impedance  USB: 90 ohm pair on F.Cu over In1.Cu: 0.186 mm … (was 0.304 mm)`),
so every candidate of another layer count or fab build-up routes with its own widths. Candidates of one build-up
(the same layer count, only the directions changed) share them. A class with a width and no target is not
fitted: give it its target before the search, on the board itself (`classes --apply` writes only in the
workspace), and the copies made after carry it. The table in step 4 names the width each candidate gives the
pairs; `pcbcraft classes COPY` prints it.

## 1. What the board is and how it stands

```sh
pcbcraft info BOARD          # layers, each one's role (signal h/v/45/135/any, plane and its net), zones
pcbcraft check BOARD         # open links and faults as it stands
pcbcraft stackups N          # the fab's build-ups for N layers (the default first)
```

A board with no tracks yet is not "a few links open": candidate A below (the stack-up as it is) is then its first
routing, and the search is worth it only if A leaves links open. A board with copper of its own the user drew or
locked keeps it: `route --link open` adds to the copper there is and touches nothing else.

Placement matters as much as the stack-up: one placement can route where the next does not. Take three to five
placements to try every stack-up on: the board as placed, and `pcbcraft place BOARD --seed S -o …` for seeds
1, 2, 3 … (a second or two each; `place -o` writes the `.kicad_pro` beside its board itself). With placement groups set (skill placement-groups) place with them; place once
without too, the groups are a wish, not a law.

## 2. The candidates, cheapest first

The price follows the layer count, not the rules of a layer: every variant of the same count costs the same.
So all the variants of the board's own count first, then two layers more. Write the list down before running
it. For a 4-layer board with GND on In1 and 3V3 on In2, for example:

| # | layers | the layers, front first | `route --layers` |
|---|---|---|---|
| A | 4 | F h · In1 GND plane · In2 3V3 plane · B v | `h,plane,plane,v` (as it is) |
| B | 4 | F h · In1 GND plane · In2 3V3 plane, tracks any way · B v | `h,plane,any,v` |
| C | 4 | F any · In1 GND plane · In2 3V3 plane · B any | `any,plane,plane,any` |
| D | 6 | F h · GND · 3V3 · In3 45 · In4 135 · B v | `h,plane,plane,45,135,v` |
| E | 6 | F h · GND · 3V3 · In3 any · In4 any · B v | `h,plane,plane,any,any,v` |

- Open the supply plane, never the ground plane unless the user agrees: ground under the fast signals, the radio
  and the analog parts is what the planes are for.
- Fewer layers is cheaper still, but `pcbcraft layers BOARD 2` drops the inner planes and their zones: a 2-layer
  candidate has no ground plane unless one is poured on an outer layer. Try it only on a board that routes easily
  on its own count, and say what it loses.
- More layers: `pcbcraft layers BOARD N -o COPY.kicad_pcb` for each placement writes the fab's default build-up
  for N and keeps the planes and the net classes; the new inner layers are signal layers. `--layers` also takes
  `x` (both diagonals); `route --no-planes` routes the plane nets as tracks, a candidate when a supply has a
  plane only for want of room.
- A plane opened to tracks still carries its net: the zone is poured round the tracks. Look at what is left of
  it afterwards (step 4); a plane cut in two is a fault even when the check finds every pad joined.

## 3. Run them

One folder per candidate, every placement in it (a board copied by hand takes its `.kicad_pro` along, for the
rules), one batch per candidate:

```sh
pcbcraft queue add DIR_B --note "stack-up B: 4 layers, In2 3V3 opened (any)" -- route --link open --layers h,plane,any,v --learn 2
pcbcraft queue wait --batch N
pcbcraft queue --rank --batch N --top 20      # open links, faults, vias, copper, best first
```

`--learn 2` belongs in every candidate: the links left open on a dense board are mostly a ball or a fine pad
walled in, and a via in the pad or beside it frees them (on PGM2023 it took 3 of 8 placements from 1-3 open to 0).
Without it a stack-up is judged by what one pass leaves, not by what it can carry.

Routing a placement takes a minute or two; the daemon runs as many at once as the machine allows, so 5 candidates
on 5 placements (25 runs) take a quarter of an hour or so on a machine of ten cores. Tell the user the batch
numbers and that estimate, so they can watch.

## 4. Show what routes

Not the queue's output: one table, a line per stack-up, in the user's language, made from each batch's
`pcbcraft queue --rank --batch N --json` (open links, faults, vias, copper of every run).

| stack-up | routes (0 open, no faults) | best: vias, copper | 90 ohm pair | price |
|---|---|---|---|---|
| A 4 layers as they are | 0 of 7 (best 2 open) | | 0.30 / 0.20 | |
| B 4 layers, 3V3 plane opened | 2 of 7 | 220 vias, 2138 mm | 0.30 / 0.20 | |
| E 6 layers, inner any | 3 of 7 | 180 vias, 1950 mm | 0.27 / 0.20 | |

- The share that routes is the answer the user can plan on: a stack-up that routes on most placements routes
  again after the next change to the board; one on which a single lucky seed routed does not. Promise the one with
  the share, and say how long its batch took: that is the time the next round takes too.

- The description says what a fab and a designer need: layer count, the fab's build-up (`pcbcraft stackups`),
  which layers are planes for which nets, which carry tracks and how.
- Price: when `pcbcraft quote BOARD` gives an estimate for a stack-up, put it in the table. Until it does, say the
  layer count is what the price follows, and that the user's fab quote (skill jlcpcb-tarjous) gives the figure.
- Of a plane opened, say what is left of it: `pcbcraft render` of that layer, or the board in the editor.
- A stack-up on which nothing routes is a result too: say so in a line, do not hide it.

## 5. Ask, then hone or choose

Ask in one message: how cheap must the board be, and which of the stack-ups that route is acceptable (a cut supply
plane, a layer of tracks under the radio). Then:

- **Choose:** the user takes one that routes. Write it to their board: `pcbcraft layers BOARD N` for the count,
  the directions kept as a habit so that every later run uses them:
  `pcbcraft habits BOARD --set "layer directions" '{"options": {"route": "--layers h,plane,any,v"}, "does": "In2 3V3 opened to tracks", "why": "the board routes on it; chosen by the user"}'`,
  and the placement that routed: `pcbcraft queue take RUN BOARD`.
- **Hone:** the user wants the cheaper stack-up on which the board did not quite route. Then the work is worth it:
  more placements (`pcbcraft explore BOARD --place --generations G`), the placement groups looked at again, the
  parts round the open links given room (`place --make-room`). Stop when it routes or when the user says enough,
  and say what the cheaper stack-up saves against the time it took.

Record what was tried and what routed in the project's notes (`pcbcraft notes BOARD --add "…" --kind decision`),
so that the next revision starts from the stack-up chosen and not from the search.
