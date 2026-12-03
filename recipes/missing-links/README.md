# Missing links

For a routed board with a few connections open: after a change of the schematic, a part moved without its tracks,
or tracks taken off by hand. Every open net is joined up on its own copper; the copper of every other net stays
as it was (`route --link open`).

Not for a board with most of its connections open: route it whole instead.

Decides on its own: nothing; a net that cannot be joined is reported with the pads that are walled in and the
copper that walls them. What to move is the person's choice.

Checked on: `synth --parts 40 --seed 7 --layers 2 --placed`, routed, the tracks of U2 taken up: all joined, no
fault, only U2's nets changed. Customer agents (Sonnet, Haiku) on a routed four-layer board with three nets'
tracks gone: those three joined, the other 81 nets untouched, KiCad's check with no new finding.
