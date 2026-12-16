# FLUVA, the router off the grid

PCBCraft has two routers. VINKA, the default, routes on a fine grid with negotiated congestion. FLUVA lays tracks by
exact geometry, at any point of the board and not only on a grid's points, and checks every piece of copper it lays
against the same rules as the final check. It is chosen per run:

```sh
pcbcraft route board.kicad_pcb --router fluva
```

The app has it under Route, Router. A job, a habit, `explore` and the queue carry the choice like any other route
option. The code is in `engine/src/free/`.

## When to try it

- **Fewer vias and less copper.** On the boards it was measured on, FLUVA laid about a third fewer vias than VINKA
  and about a tenth less track.
- **Every piece checked.** Nothing is laid that the exact rules refuse: clearances per net class pair, hole to hole,
  the board edge, keep-outs. The board it hands back has no fault the router answers for.
- **Every open link with a reason.** What it leaves open it names net by net, in its own words (below).

It is slower than VINKA (one and a half to six times as long on the dense board measured below) and, for now, leaves more links open. Try it where vias
or track length count, on a board VINKA routes with many vias, and compare the two on the queue (below).

What it does not do yet:

- blind and buried vias (`--blind`, `--hdi`): it lays through vias only, and says so;
- a narrower track into a pad narrower than the track (neck-down), and differential pairs (`route --pair`, which is a
  command of its own and not a router).

Its search can lay tracks at any angle; the runs use 45° steps for now, as VINKA does.

## Reading what is open

`route` lists every net left open with a reason. FLUVA's own words are:

- **needs the room of NET, …**: a path was found across the copper of those nets. Moving them was tried, and the
  board came out no better, so it was all put back. More room near those nets (a part moved, another layer) helps.
- **the search spent its N casts without getting through**: the search ran out of effort before it found a way.
  The way may be long, or there may be none.
- **walled in by pads (kept copper, the board edge, keep-outs, …)**: every way within reach was tried and none got
  through fixed things. Moving other nets will not help; moving parts or giving the net another layer may.
- **no place to start from or to go to**: its pads have no free end to leave from.

## Comparing the two routers

Run both on the queue, side by side, and let it rank them:

```sh
pcbcraft queue add board.kicad_pcb -- route --router vinka
pcbcraft queue add board.kicad_pcb -- route --router fluva
pcbcraft queue wait
pcbcraft queue --rank --board board
```

The ranking puts fewer open links first, then faults, vias and copper.

## How it works

**Obstacles and the one question.** Every pad, track, via, edge and keep-out is a core (a point, a segment, a turned
rectangle or a polygon) with a radius round it. Two questions are asked of this world: may a piece of track of this
width go from here to there on this layer, and may a via of this size stand here. Both answer with the exact
distance to everything near, with the clearance the check would ask for that pair of nets (class pair, hole
clearance, edge clearance, via beside a pad of its own net). The same answer is the check's: a test lays random
pieces on made-up boards and holds the two to agree within a micrometre. So the router is legal by construction:
copper goes in only after the question said yes, it is asked again as it is laid, and a path that would fault is
taken up whole.

**Where a search may turn.** Round each thing in its way the search sees a hull: the core grown by the clearance,
with corners cut at 45° (sixteen sides round a point). A path goes straight where it can and turns at the corners
of these hulls, tangent to what it passes. The graph of such corners is never built in full; its nodes are made
when a search reaches them. This is the visibility graph of motion planning (Lozano-Pérez and Wesley, 1979), built
lazily, searched with A* (Hart, Nilsson and Raphael, 1968). Searching only from the corners that a straight line
meets is close to RayScan (Hechenberger and others, 2020). Rows of pads too close for a track between them are
one hull, not many.

**Vias.** A layer change happens only at a via site: a point where a via of the net fits, found along the line
towards the target, pushed out of what blocks it, or where two blockers' via hulls cross. Sites found are pooled
for the pass and used again. Beside a target pad on another layer, sites along the pad's axis are tried.

**One link at a time, the pieces counted from the copper.** There is no fixed list of connections. A pass takes
the nets in turn (planes first, then those that failed before, then the shortest link first), and joins each net's
smallest piece to the rest. Which pieces there are is counted from the copper every time, as the check counts
them, so the open count FLUVA reports is the check's.

**Moving other nets.** A search may cross copper laid in this run for other nets, at a price. The crossing is
then tried as a transaction: what is crossed is taken up, with the paths of those nets that hang on it, the new
path is laid, the nets taken up are routed again at once (three levels deep at most, eight searches in all), and
the whole is kept only when fewer links are open on the board, or as many and the copper is cheaper. Otherwise
every step is undone and the link stays open, needing the room of those nets. So the links open never rise during
a run. This is rip-up and reroute with priced conflicts, the "least invalid routing" of Finch et al. (1985) and of
Mighty (Shin and Sangiovanni-Vincentelli, 1987), with a transaction round each move.

**Escapes and vias in pads.** Before its first pass FLUVA asks VINKA's planner (`Router::new`, the code VINKA
itself runs) for the escapes of dense parts and the vias in pads named (`--fanout-pitch`, `--in-pad`, what
`--learn` names round by round), and lays them as copper of their nets. The run builds on them; those no path came
to are left off the board at the end, unless leaving them off would open a link. So `--in-pad` and `--learn` work
the same with both routers, from one piece of code. A ball of a fine-pitch part that no track can leave even on the
bare board, walled in by the part's own balls, is named for a via in its pad before routing, without `--learn`:
what its first round would find, known without a round (issue #28). Balls walled in only by routed copper still
need `--learn`, which routes and looks.

**The rescue.** After the passes, the nets still open are tried once more, shortest open link first, with every
path movable again (nothing stands from the passes) and the moves given more room: 24 searches to a move, and
evictions eight deep instead of three, up to 8 M casts in all, in rounds while a round closes something. A move is
kept, as in the passes, only when fewer links are open after it.

**Runs side by side.** On a dense board a small change in how a search looks ahead, or in the order of the nets,
moves which links stay open, both ways and by several. So a routing is ten runs side by side, on as many cores,
each a little different (the weight of the distance still to go, a cost field round what is fixed, the order of
the nets stirred by a fixed number), and the one with the fewest links open is kept, then the fewest vias, then
the least copper. Which ten, and so the result, is the same on every machine (with fewer cores it takes longer);
`--jobs J` sets how many (1: one run). On the seven placements below: one run leaves 86 links open, three side by
side 74, six 71, ten 65, each in about the time of one run on a ten-core machine.

**Passes and polish.** Passes go on while they close links. A net whose search ran out of effort gets twice the
effort in the next pass (a search that failed for another reason gets no more). When no more close, a polish sweep takes each path up in turn and searches again at other
prices (vias dearer, direction freer), keeping what is cheaper.

**After the router.** Tracks are slid to the middle of the gaps they pass and pulled tight, as after VINKA; a net
that comes out of that with a new acute corner or with a track KiCad would call dangling keeps its copper as
routed. The board's own check has the last word: a path in any fault is taken back and named.

## Trials

Four options are trials, off unless given, and say so in a `fluva:` line when they run.

- `--any-angle`: runs at any angle, not in steps of 45°. For boards whose parts stand at any angle
  (`place --gpu --angle`), whose pads no 45° run meets squarely.
- `--terrain W[,POWER[,REACH[,EDGE[,DROP]]]]`: every pad carries the charge of its net, a peak that falls
  off with distance; all nets' charges summed are a terrain per layer, and a piece of track costs its length
  times one plus `W` times the mean height along it, the track's own net left out. Tracks laid carry no charge
  and the clearance stays the hard rule. The pads of a net a plane carries have no charge. With `DROP` a net
  that is joined lets its charges go.
- `--replace STAGES[,CANDS[,GENS]]`: the nets are routed in stages, shortest link first, those a plane carries
  last. After each stage the parts no copper has come to are placed again on the GPU (`pcbcraft-gpu`): the other
  parts and the copper laid stand in the way, and nets the copper joins completely carry no charge, so there is
  less that pushes apart as the wires are laid. The last stage routes the whole board anew on that placement. A
  placement after which the board would check worse is not taken. `--charge`, `--angle` and `--net-charge FILE`
  say how those placements are made, as for `place --gpu`.
- `--balance BETA`: the copper is spread evenly over the layers for tracks. Before each net every such layer
  costs its own cost (`--layer-cost`, 1 unless given) times 1 + `BETA` × (the copper area on it − that on the
  emptiest such layer) / the mean of them. Tracks, vias and pads count alike by their area, so an outer layer
  full of surface pads is dear from the start. It is the knob of `--layer-cost`, set anew as the board fills.
  On a 108-part six-layer card in three placements, `1` evened the layers out (394 / 158 / 116 / 263 mm of track
  on the four signal layers became 312 / 206 / 181 / 200), with 3 to 7 % less copper and 15 to 20 % more vias;
  the links left open went either way (4, 5, 5 became 5, 3, 5). `3` left more open on every placement.

## Measured

A 4-layer, 86-part board with two signal layers and 0.4 mm pitch parts, in seven placements; KiCad's check with
the zones poured again is the judge (KiCad 10.0.8). Both routers at their defaults; every figure is VINKA / FLUVA.
Seconds are wall-clock on a 10-core machine running two or three such jobs at once (VINKA with `--jobs 2`).

| placement | links open | vias | track mm | tracks KiCad calls dangling | seconds |
|---|---|---|---|---|---|
| 1 | 5 / 14 | 260 / 165 | 2220 / 1943 | 1 / 0 | 73 / 101 |
| 2 | 2 / 10 | 213 / 155 | 2015 / 1994 | 0 / 0 | 15 / 93 |
| 3 | 1 / 13 | 236 / 172 | 2162 / 1954 | 0 / 0 | 38 / 90 |
| 4 | 4 / 12 | 242 / 174 | 2111 / 2061 | 3 / 0 | 67 / 93 |
| 5 | 4 / 15 | 251 / 164 | 2550 / 2137 | 4 / 0 | 48 / 91 |
| 6 | 7 / 10 | 226 / 167 | 2320 / 2136 | 3 / 0 | 52 / 93 |
| 7 | 3 / 17 | 243 / 139 | 2151 / 1791 | 1 / 0 | 48 / 91 |
| all | 26 / 91 | 1671 / 1136 | 15527 / 14017 | 12 / 0 | 341 / 652 |

FLUVA laid 32 % fewer vias and 10 % less track, with no clearance or other fault in KiCad's check, and left three
and a half times as many links open. Its open count is KiCad's to the link on every placement. On a made-up
80-part, 4-layer board both close every link: VINKA with 59 vias and 1366 mm in 3.7 s, FLUVA with 53 vias and
1415 mm in 0.9 s.

With the escapes and the rescue (PCB-375), one run, the seven placements leave 86 links open (12, 12, 9, 9, 16, 13, 15),
with 1179 vias and 14070 mm of track. The rescue gains on one placement (12 → 9); on the others its moves are
undone, because the nets they take up find no way back. Of the links left open about six in ten end with the
search out of casts, the rest needing the room of other nets.

## For developers

`PCBCRAFT_FREE_PROFILE=1` makes a FLUVA run print what it spent: searches and how they ended, transactions and
roll-backs, the rescue's searches and moves, the escapes kept, casts per search, what failed searches met first.
The figures in the design notes were read from it. For trials: `PCBCRAFT_FREE_RESCUE=rounds,searches,depth,casts,price,weight`
sets the rescue's limits (`0,…` turns it off), `PCBCRAFT_FREE_CASTS=first,most` a search's casts, and
`PCBCRAFT_FREE_ESCAPES=0` leaves VINKA's escapes out.

The constants (prices, effort, cascade depth) are FLUVA's own, at the top of `engine/src/free/mod.rs`, each with
what it was measured on.

## References

The ideas FLUVA builds on, from the published literature; the code is PCBCraft's own.

- P. E. Hart, N. J. Nilsson, B. Raphael, a formal basis for the heuristic determination of minimum cost paths
  (A*), 1968.
- T. Lozano-Pérez, M. A. Wesley, planning collision-free paths among polyhedral obstacles (visibility graphs),
  Communications of the ACM, 1979.
- Finch et al., least invalid routing, Design Automation Conference, 1985.
- H. Shin, A. Sangiovanni-Vincentelli, Mighty, a rip-up and reroute detailed router, 1987.
- Contour, a gridless router on exact geometry (Dion and Monier, Digital Equipment, 1995): routing printed boards
  off any grid.
- RayScan, any-angle path search from the corners a ray meets (Hechenberger et al., 2020).
- Dr. CU, detailed routing in passes with rip-up and growing effort (Chen et al., 2020).
