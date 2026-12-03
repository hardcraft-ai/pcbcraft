# Small board

From unplaced parts to a routed board, for a small two- or four-layer board without special nets: place inside the
outline it has (no `--fit`: the size is the person's), look at how hard it is, route, check.

Not for a board with radio lines, pairs or dense ball-grid parts: sort the nets into classes first
(`skill/netclasses`), and expect to do parts of the work by hand-sized steps (`route --link`, `room`).

Decides on its own: the placement within the outline, the effort (`route` once; read `probe` to see whether
`explore` with more effort is worth it).

Checked on: `synth --parts 40 --seed 7 --layers 2`. Customer agents (Sonnet, Haiku) on the same board: KiCad's
check with no error and nothing unconnected, in five to eleven calls.
