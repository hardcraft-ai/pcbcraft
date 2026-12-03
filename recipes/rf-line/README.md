# A radio line

One 50 ohm line (`NET`, default N5) on one layer (`LAYER`, default the front), laid before everything else at the
width the board's build-up gives (`pcbcraft calc --z0`), fenced with ground vias every millimetre, and the rest of
the board routed around it with `route --link open`. `pcbcraft line` reports it at the end: width and impedance,
vias, the ground under it, the ground vias beside it.

Needs a ground plane next to the line's layer (`planes --net GND`). A pad smaller than the width needs a neck
first (`copper --track`), which this recipe does not lay.

Checked on: placed four-layer made-up boards with a ground plane: the line on the front only, no vias, about
50 ohm, its ground whole, 20 ground vias beside it with at most 1.1 mm between; the rest routed, nothing open.
