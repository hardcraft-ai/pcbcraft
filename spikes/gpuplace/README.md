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
