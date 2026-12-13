# Small board with FLUVA

The small-board job with FLUVA, the router off the grid (`route --router fluva`), in place of VINKA: place inside
the outline the board has, look at how hard it is, route, check. Set beside small-board, it shows on the same test
boards what the choice of router gives: open links, copper and time.

For the same boards as small-board. FLUVA lays fewer vias and less copper and takes longer; where it leaves a link
open, small-board (VINKA) or `route --link NET` closes it.

Decides on its own: the placement within the outline, and FLUVA's own prices (via 2.5, direction 0.3).

Checked on: the small-board job's test boards (`jobs/small-board.targets`).
