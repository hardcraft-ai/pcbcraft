# gpuplace: stage 1 of the placement funnel, a first test

A spike for [docs/placement-funnel.md](../../docs/placement-funnel.md): one real board placed a thousand
ways at once on the GPU, in Rust with wgpu (Metal on a Mac), and compared with the engine's own placer.
It is a crate of its own with the engine as a library, so the engine gets no new dependencies.

    cargo run --release -- [BOARD] [--cands 1000] [--iters 1500] [--legal 200] [--polish 10] [--out DIR]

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
areas).

By default the race is fair: the engine is run without what the GPU does not weigh (lining up of small
parts, `align_weight`; class wishes, none on this board anyway). `--wishes` gives the engine its defaults.

| | time | wire (HPWL, ours) best / median | engine's own wire (MST) best / median |
|---|---|---|---|
| engine `place`, 10 seeds side by side | 5.0 s | 2117 / 2690 | 2278 / 2890 |
| GPU, 1000 x 1500 steps (not legal) | 1.2 s | 2390 / 1972 | |
| + legalizing 200 | 0.59 s | 2351 / 3059 | 2571 / 2819 (given to polish) |
| + engine refine 0.9, 10 best | 0.39 s | 2268 / 2744 | 2463 / 2964 |

With `--wishes` (the engine lines up small parts) the engine alone gave 2201 / 3070 of its own wire in
3.0 s; its time varies from run to run, so read the times loosely.

- **Speed:** 1.3 M candidate-steps a second on the GPU, about 8x the same sums on all 10 CPU cores. The
  shader is plain (each thread loops over all parts for overlap); there is room.
- **The shader is right:** the wire of the same starts on GPU and CPU differs by 2.5 % (median); runs
  drift apart because turns are chosen in parallel on the GPU and in order on the CPU.
- **The candidates are good, the hand-over is the problem.** Before legalizing, the engine measures the
  GPU's best candidates at 2071-2230 of its own wire, as good as its own best. Polished with `refine 0.7`
  straight from the GPU they came out at 2671 / 3640: with overlap left and a strong weight on it, the
  annealer clears it by trading parts across the board. Hence the legalizer between the stages. With it,
  on equal terms, the median is level with the engine alone and the best about 8 % behind; the loss is in
  the legalizer (parts left without a spot, wire longer by some 15 %).

## Next

- A better legalizer: it now leaves parts unplaced on a crowded board (388 of 200 x 76) and loses about
  15 % of the wire. Abacus-style rows, or a few GPU steps with the wire weight faded out before it.
- Rank for legalizing by what survives it, not by the smooth score.
- Edge wishes and line-up into the GPU energy (the engine's EDGE_PULL and align terms), for boards
  that have them and for the race with `--wishes`.
- Population search over the GPU candidates (cross-over of good ones) instead of independent starts.
- Larger boards: the overlap loop is all pairs (np² per candidate); a grid of bins at 300+ parts.
