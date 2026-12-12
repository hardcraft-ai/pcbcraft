# gpuplace: stage 1 of the placement funnel, a first test

A spike for [docs/placement-funnel.md](../../docs/placement-funnel.md): one real board placed a thousand
ways at once on the GPU, in Rust with wgpu (Metal on a Mac), and compared with the engine's own placer.
It is a crate of its own with the engine as a library, so the engine gets no new dependencies.

    cargo run --release -- [BOARD] [--cands 1024] [--iters 1500] [--asteps 300] [--gens 10] [--legal 200] [--polish 10] [--out DIR]
    sh run.sh --view [--secs 8] [--shots DIR]      (run.sh: Rust from the HOMEROS disk on minix)

`--view` opens a window onto the run: every candidate a board in a grid, drawn straight from the GPU's
buffers between pieces of the run, each part coloured by how much it moves now (blue still, through red
and orange to white hot). At the end the weak ones fade, the best ten are framed in gold and the winner is
drawn large. R runs again from new starts, F fills the screen, Esc closes. `--shots DIR` keeps three
pictures (smooth placement, annealing, the winner) and closes the window after the last.

Without BOARD it takes `~/PCBCraft/PGM2023/kicad/PGM2023.kicad_pcb`. Pictures (SVG) and boards
(`.kicad_pcb`) of the best results go to `--out`; the board read is not written.

## What it does

1. **The board as flat arrays** (`problem.rs`): every part as its box with the placer's halo round its
   middle in four turns, pins as offsets from the middle, nets as lists of pins. Power nets that go to a
   plane are weak (0.2), and the placer's ties (a decoupling capacitor to its pin, 3.0) and sheet groups
   (0.5) are nets too, as in `place.rs`.
2. **GPU** (`place.wgsl`, `gpu.rs`): 1000 candidates from random starts. Each step: smooth wire length
   (log-sum-exp per net, its slope a softmax), overlap of boxes pushed apart, Adam; the body held
   inside the board by projection. Every 40 steps each part takes the quarter turn that costs least
   where it stands. The smoothing gets finer and the overlap weight grows over the run.
3. **CPU** (`cpu.rs`): the same sums candidate by candidate on every core, to check the shader and to
   measure the gain.
4. **Legalizing** (`legal.rs`): the best 200 made free of overlap by moving each part as little as it
   can, largest first, each to the nearest free spot.
5. **Polish**: the 10 best through the engine's annealer with `refine 0.9` (only the end of its cooling).
6. **Yardstick**: the engine's `place` from scratch, one seed per core.

## Results, PGM2023 (12.12.2026, Mac mini M4, 10 cores)

Board 87 x 49 mm, 86 parts of which 76 move, 415 pins, 111 nets. The parts cover 43 % of the room inside the
edge margin, 61 % with their halos. The board has no wishes of component classes (edges, distances,
areas). By default the race is fair: the engine is run without what the GPU does not weigh (lining up of
small parts); `--wishes` gives the engine its defaults.

Stage 1 on the GPU is two parts: the smooth placement (gradient, overlap allowed and pushed out by a
growing weight), then annealing that never lets overlap grow. The result is legal boards, measured here
with the engine's own wire (minimum spanning trees); for the GPU the best and the median of its best ten:

| equal time | engine `place` alone, best | GPU best | GPU best ten, median |
|---|---|---|---|
| ~2.5 s (10 seeds / 1000 candidates, 300 rounds) | 2278 | 2340 | 2491 |
| ~5 s (20 seeds / 1000 candidates, 900 rounds) | 2278 | 2295 | 2404 |
| ~5-7 s (20 seeds / 3000 candidates) | 2278 | 2255 | 2356 |

- The GPU's best is level with the engine's best (within 3 %); runs differ by a few per cent (an earlier
  run gave 2233). The engine's results spread widely from seed to seed (2278 ... 4496 over 20 seeds);
  the GPU's best ten lie close together.
- The engine's annealing as polish makes the GPU's boards worse (2295 -> 2430): the GPU's result stands
  as it is.

**The annealing on the GPU.** A workgroup of 32 threads (one SIMD group) is one candidate. Its state,
the middles, turns and the box of every net, is held in workgroup memory for a round. Thread 0
proposes a move (a shift, a quarter turn, or a jump anywhere for a crowded part); all threads weigh its
overlap; thread 0 weighs its wire from the kept boxes: when none of the moving pins stands on the edge
of a net's box, the box only grows to take the moved pins in; a small net is read again by thread 0, a
large one by all threads. After the run the kept boxes are checked against boxes read anew: they agree
to 0.0000 mm.

How it got fast, 1000 candidates x 30 000 moves, measured by leaving parts of a move out:

| | annealing |
|---|---|
| one thread per candidate | 4.4 s |
| 64 threads per candidate, nets read anew | 3.7 s |
| net boxes kept (small nets still read anew: both pins of a two-pin net are on its edge) | 4.5 s |
| small nets by thread 0, large ones by all | 3.3 s |
| the candidate in workgroup memory, sized to the board | 3.3 s |
| 32 threads per candidate | 2.8 s |
| a part's pins sorted by net (no search for the pins of a net) | **1.45 s** |

The wire was 85 % of the time; the overlap is little. The smooth placement takes 1.1 s for 1000
candidates and is now the larger half.

Earlier, without the annealing: the GPU's smooth placements were good (the engine measured its best at
2071-2230) but kept 7-50 mm² of overlap; the engine's annealing cleared it by trading parts across the
board (2671 / 3640), and a least-movement legalizer between them cost some 15 % of wire.

**Evolution** (`evo.rs`, kernel `breed`). After the annealing the candidates are a population. Each
generation the best tenth (the elite) is kept as it is; every other slot gets a child of two parents
picked by tournament (the better of two at random), and the children get a short annealing of their own
(`--grounds 100` rounds, hotter at the start: `--gt0 1.0 --gr0 2.0`). Default 1024 candidates, 10
generations.

- Cross-over (`--cross 1`: the parts inside a random rectangle from parent a, the rest from b) makes
  children with overlap that the short annealing does not clear: after 5 generations only 150-300 of
  1024 were legal, and the best stood still. A copy of a good parent annealed again (the default,
  "go with the winners") was better on all three seeds:

  | seed | cross-over, best HPWL | copy + annealing, best HPWL |
  |---|---|---|
  | 1 | 2052 -> 2052 (152 legal) | 2142 -> 2040 (all legal) |
  | 2 | 2088 -> 2046 (197 legal) | 2045 -> 2004 (all legal) |
  | 3 | 2154 -> 2095 (295 legal) | 2065 -> 2006 (all legal) |

- Equal time with the engine, its own wire measured from what each gave:

  | | engine `place`, best | GPU + evolution, best |
  |---|---|---|
  | ~5 s (20 seeds / 1024 candidates, 5 generations) | 2278 | **2154** |
  | ~15 s (60 seeds / 1024 candidates, 30 generations) | 2278 | 2293 |

  Five generations beat the engine by some 5 %. Thirty did not do better than five: the population
  becomes copies of a few lines and stops finding new ground.
- Islands (`--islands N`: the population in N parts, each with its own elite) to keep it varied did not
  help over three seeds, 30 generations: 1 island 2325 / 2211 / 2066, 8 islands 2268 / 2234 / 2188, 32
  islands 2294 / 2250 / 2138. The spread between seeds is larger than the difference; default 1.

**Lines.** Each candidate after the annealing starts a line; a child belongs to its parent's line.
With the greedy choice the population is one line by the fourth generation (alive: 102, 6, 2, 1). The
cap (`--cap 0.1`, now the default) lets one line hold at most a tenth of the population, so ten or more
stay alive; `--pool` lets parents come from a wider share than the elite. In `--view` each board is
drawn in the colour of its line, the elite with a gold frame, so the take-over is plain to see.

Measured over a night (12.12.2026), the engine's own wire of the best of the GPU's top 20; at half power
(`light.sh`), so the times are some 2.8 x those at full power:

| 10 generations, 10 seeds | mean |
|---|---|
| cap 10 % | **2214** |
| greedy | 2226 |
| hotter children (`--gt0 2 --gr0 4`) | 2254 |
| annealing only, as long (1200 rounds) | 2274 |
| elite 25 % | 2286 |

| generations, 5 seeds | greedy | cap 10 % |
|---|---|---|
| 5 | 2275 | |
| 20 | 2161 | |
| 40 | 2191 | |
| 80 | 2202 | **2046** |
| 1300 (seed 1, half an hour) | 2272 | 2110 |

- Greedy evolution gets better to some 20 generations and then worse: one line polishes the GPU's own
  measure (box half perimeters) past where it agrees with the engine's trees. At 1300 generations its
  box wire is the lowest of all (1888) and the engine's measure of it among the worst (2272).
- With the cap, more time pays: 80 generations (some 40 s at full power) give 2046 on average, better
  than greedy on four seeds of five, and some 10 % better than the engine's best (2278).
- Over ten seeds the choices at 10 generations lie within the spread; the cap is no worse there.

**Measure of a net.** `--metric 1 --diag a`: a net's box counted as (1 - a) Manhattan + a straight,
for boards where some layers allow lines at any slope; `--metric 2` lines at 45 degrees. A judge of
our own measures the weighted trees of every net in all three measures. Over five seeds the mean
(a = 0.5) looked better in every measure (Manhattan 2200 vs 2235); over ten seeds it was not:

| GPU measure, 10 seeds | judge Manhattan | judge 45 degrees |
|---|---|---|
| Manhattan | **2193** | 1923 |
| a 0.25 | 2213 | 1934 |
| a 0.5 | 2225 | 1939 |
| a 0.75 | 2210 | 1921 |
| a 1 (straight) | 2240 | 1936 |

The default stays Manhattan. `--mstw 1` (nets weighed by a table of their pin count, as the trees of
large nets are longer than their boxes) did not help either (2330 vs 2178 over five seeds).

`light.sh` runs at about half power for a machine in use: the GPU rests as long as it works
(`--duty 0.5`), the engine's runs on five cores (`GP_CORES`), all at background priority.

## Stage 2 quick, and the hunt for routability (12.12.2026)

**Full routing for comparison** (`route/route.sh`: Freerouting 2.6 CLI and `pcbcraft route`, measured by
kicad-cli DRC):

| board | router | time | length | vias | unconnected | DRC errors |
|---|---|---|---|---|---|---|
| as drawn (hand-routed by arik) | – | – | 2292 | 189 | 1 | 426 |
| as drawn, copper taken up | Freerouting | 954 s | 2574 | 197 | 0 | 54 |
| as drawn, copper taken up | pcbcraft | 19 s | 2291 | 192 | 12 | 30 |
| engine's placement | Freerouting | 1714 s | 2521 | 146 | 0 | 51 |
| engine's placement | pcbcraft | 46 s | 1907 | 193 | 24 | 21 |
| GPU, gpu-01 | Freerouting | 6291 s | 2016 | 229 | 1 | 50 |
| GPU, gpu-01 | pcbcraft | 33 s | 1849 | 193 | 20 | 21 |

pcbcraft is 40–190 x faster; Freerouting joins (nearly) all. The 12 open on the drawn board are U8, a
0.4 mm WLCSP walled in by the router's stubs (through the library, without stubs, it joined all).

**Quick routing as the judge** (`--quick N`, stage2.rs): the engine's router negotiates 5 rounds
(`negotiate_only`, no legalising or rescue), some 6–8 s a board on one core; cells still taken by two
nets say how hard the placement is. The board as drawn by arik is the easiest of all (827) though its
wire is twice the GPU's; the GPU's compact boards 950–1500, the engine's 1300–1600.

**Measures that do not explain it** (rank correlation with the quick overlaps over 26–41 boards, and
whether arik's board comes out best): tree length 0.15–0.57, RUDY 0.2–0.6, pins per bin, spread,
crossings of net trees (weighted by short links: up to 0.76, best on arik once, but annealing it down,
`--xlam`, makes boards harder, so it is fooled), links leaving pins backwards (0.50, arik best by a few
per cent), links over other bodies, escape shortfall, pins facing a near edge (separates the engine's
boards, not arik's). No global figure tells the GPU's boards apart.

**Conflict map** (`--qmap DIR`): the cells still overlapping, on the board, per part. On the GPU's boards
the MCU and the three 0.5 mm level shifters (FXMA108) sit in one heap and 170–230 cells crowd U2 alone;
arik puts each shifter by its connector and U2 is not among his top ten. The wire pulls every part with
many links to the MCU into the middle.

**Macros** (`--mplace S`, macros.rs): a small part with at least S of its own nets (not ground or
supply, at most 6 pins) going to one other part joins it, and so do the engine's ties (a capacitor to
the pin it serves); connectors and switches only gather. At 0.8: 12 macros of 42 parts (the buck-boost
U8 with its coil and eight capacitors, the regulators, ESD by their connectors). Each is laid out once
round its anchor (greedy on a 0.25 mm grid, wire to its nets plus the growth of its box) and the GPU
places the macro as one part. `--preroute` routes each macro's own links once on a small board, with
stand-in pads on its rim for nets that go on beyond it so their way out stays free (without them the
copper walled in 13–16 links); the signal copper of such nets is taken away again, supplies keep
theirs, and the copper rides with the macro, locked, for the main routing. `--tetris` gives the placer
a macro as its members' own boxes (and its copper merged into a few) instead of one box round them all:
with one box nothing was legal (the empty corners), with tetris all 1024 were.

**Deterministic.** Two races made one seed give different results: the turn pass wrote a part's turn
where the others of its candidate read theirs (now chosen into the high bits and committed in a pass
of its own), and a child of a generation could also be a parent in it. Fixed; runs repeat exactly.

Six seeds, 20 generations, the GPU's 8 best per run, overlaps after 5 quick rounds:

| | best, mean | mean of all | median of all | beats plain |
|---|---|---|---|---|
| arik's board | 827 | | | |
| plain | 1119 | 1263 | 1201 | |
| macros 0.8, tetris | **1014** | **1159** | **1150** | 5 of 6 seeds |
| macros 0.8, tetris, prerouted | 1083 | 1197 | 1156 | 4 of 6 |

Macros as tetris help some 9 %; prerouting adds nothing yet (one seed failed outright).

The share S varied (same six seeds; 0.9 gives the same macros as 0.8, and the same figures to the cell):

| S | macros / parts | tetris: best, mean / mean of all | tetris + prerouted |
|---|---|---|---|
| 0.5 | 12 / 53 | 1711 / 1956 | 1281 / 1571 |
| 0.65 | 13 / 43 | 1430 / 1553 | **1019 / 1141** (best 879) |
| 0.8 | 12 / 42 | **1014 / 1159** (best 900) | 1083 / 1197 |

0.5 pulls too much in (the MCU's series resistors). 0.65 differs from 0.8 by one macro only, the
connector J7 with its ESD array U9: as tetris it makes the boards much harder, prerouted the best of
all. The macro's members are laid 0.25 mm apart, with no room for the eight links between them; routed
beforehand, their copper is already there. The layout of a macro should leave room for its own links.

### Connectors bound to the edges as drawn (`--edges-as-drawn`, six seeds, 20 generations)

Nine connectors bound (J5 J11 J2 J4 top, J6 J10 J8 bottom, J1 left, J9 right). Best quick overlap per
seed (seeds 8–13), mean:

| variant | 8 | 9 | 10 | 11 | 12 | 13 | mean | free edges (earlier) |
|---|---|---|---|---|---|---|---|---|
| no macros | 1071 | 927 | 1117 | 1223 | 965 | 964 | **1045** | 1119 |
| macros 0.8, tetris | 1214 | 1198 | 1185 | 990 | 1237 | 1141 | 1161 | 1014 |
| 0.8 + connector rule 0.4, tetris (± preroute) | – | – | – | – | – | – | no legal board | |

Binding the connectors costs the plain placement nothing (it gets a little easier: the GPU no longer
puts connectors inside), but it takes away the gain of the tetris macros: a macro is stiff, and with
nine parts held at the edges there is less room to fit stiff shapes. With the connector rule the
level shifters ride with their connectors into the edge bands, 56 parts in 13 macros, and no layout
of 1024 is legal (two or so parts find no spot). Macros with a bound connector need room along
the edge, or the shifter should be a loose member pulled to its connector (as the engine now does
with `PCBCraft Group`) rather than a stiff part of it.

### The plan: file and schematic fields

`--plan-out FILE` writes the macros, edges and locks in use as text a person changes; `--plan FILE`
places from it (macros, edges or locks the file has a word on replace the inferred ones). The same can
stand in the schematic as symbol fields, read from the footprints: `PCBCraft Group = NAME` (same name,
one macro; `none` keeps the part out of the inference) and `PCBCraft Edge = left|top|right|bottom`, and
the edges of KiCad's component classes. The order: plan file, schematic, inferred (round the
schematic's groups, without their parts), connectors as drawn (`--edges-as-drawn`). A group's anchor
is its part bound to an edge, else the one of most pins; a member bound to an edge that is not the
anchor is not bound. Tried on a copy of PGM2023 with fields on J1, U5, U2, J6: J1 + U5 one macro on
the right edge, U2 out of the macros, J6 on top; the plan written and read back places the same.
The skill `skill/placement-plan` walks a person through it.

## Next

- Swaps of two parts as an annealing move, as the engine has.
- Edge wishes and line-up into the GPU energy (the engine's EDGE_PULL and align terms), for boards
  that have them and for the race with `--wishes`.
- Variety in the population: restarts of the weakest from fresh smooth placements, or a distance
  between candidates in the choice of parents.
- A cross-over that keeps children legal (take a cluster of connected parts, not a rectangle, and
  place it into the free room of the other parent).
- The GPU's measure and the engine's part ways when pushed far: the real judge is routing; route the
  top candidates of a long run (stage 2) and see which measure tracks routed length.
- Larger boards: the overlap loop is all pairs (np² per candidate); a grid of bins at 300+ parts.

## The right outlines, and routed (PGM2023 with the user's groups, 12.12.2026)

The schematic's groups (12, J9 at the right edge), K1 and K2 locked. Two faults made the GPU's "legal"
boards wrong: a locked anchor's macro was laid out without looking at the parts that stay (J8 of the K1
macro on fiducial FID3, a courtyard fault on every board), and the polish ran the engine on the macro
board, where a macro is one box round all its members with a halo for all their pins (the engine saw
177-261 of overlap in a layout the GPU called legal, and pushed it apart: 2450 mm became 3300-3900).
Now a locked anchor's members keep off the parts that stay and inside the edge, and the polish runs on
the board as it is, every part with its own courtyard, the groups held by their fields.

Routed with `route --link open` through the queue (links left open; DRC clean on all):

| | GPU legal (snapped) | + engine polish |
| --- | --- | --- |
| 4096 candidates | 2026 mm, 11 open | 2467 mm, 6 open |
| 32768 candidates | 1903 mm, 5 open | 2477 mm, **3 open** |
| engine `place`, 12 seeds, no groups | | best 2, median 5 |
| engine `place`, 12 seeds, groups | | best 4, median 6.5 |

A GPU board must be snapped to the routing grid before it is routed (the engine's place snaps; the
spike wrote its boards as they came): unsnapped, 1024 candidates left 8 open, snapped 5. The shortest
wire is not the best routed: the polish lengthens the GPU's wire by a quarter and routes better.
