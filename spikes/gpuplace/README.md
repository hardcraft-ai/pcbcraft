# gpuplace: stage 1 of the placement funnel, a first test

A spike for [docs/placement-funnel.md](../../docs/placement-funnel.md): one real board placed a thousand
ways at once on the GPU, in Rust with wgpu (Metal on a Mac), and compared with the engine's own placer.
It is a crate of its own with the engine as a library, so the engine gets no new dependencies.

    cargo run --release -- [BOARD] [--cands 1000] [--iters 1500] [--asteps 300] [--legal 200] [--polish 10] [--out DIR]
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
growing weight), then annealing that never lets overlap grow, a workgroup of 64 threads per candidate.
The result is legal boards, measured here with the engine's own wire (minimum spanning trees):

| equal time | engine `place` alone, best | GPU stage 1, best legal |
|---|---|---|
| ~2.3 s (300 candidates / 10 seeds) | 2278 | 2320 |
| ~4.8 s (1000 candidates / 20 seeds) | 2278 | **2233** |

- The engine's annealing as polish makes the GPU's boards worse (2233 -> 2351): the GPU's result stands
  as it is.
- The engine's own results spread widely from seed to seed (2278 ... 4496 over 20 seeds); the GPU's best
  ten lie close together.
- **Speed:** the smooth placement runs at 1.3 M candidate-steps a second, about 8x the same sums on all
  10 CPU cores. The annealing (30 000 moves per candidate) takes 3.7 s for 1000 candidates and grows with
  their number: it is bound by work per move, not by parallelism. Most of it is the large nets (ground,
  supply) read anew on every move.

Earlier, without the annealing: the GPU's smooth placements were good (the engine measured its best at
2071-2230) but kept 7-50 mm² of overlap; the engine's annealing cleared it by trading parts across the
board (2671 / 3640), and a least-movement legalizer between them cost some 15 % of wire.

## Next

- Bounding boxes of the nets kept per candidate, updated on a move (a pin inside the box does not need the
  net read again): the annealing several times faster, and then more moves or more candidates.
- Swaps of two parts as an annealing move, as the engine has.
- Edge wishes and line-up into the GPU energy (the engine's EDGE_PULL and align terms), for boards
  that have them and for the race with `--wishes`.
- Population search over the GPU candidates (cross-over of good ones) instead of independent starts.
- Larger boards: the overlap loop is all pairs (np² per candidate); a grid of bins at 300+ parts.
