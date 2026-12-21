# Changes

The extension is released with the `pcbcraft` program and carries its version: what the program learned in each
release is in [the releases](https://github.com/hardcraft-ai/pcbcraft/releases). Here is what changed in the
extension itself.

## 0.1.12

Nothing new in the extension itself: it carries the program's 0.1.12. Buses are laid in corridors: `route --corridor`
leads a bundle of nets side by side along a path, changes layer at one place or across the layers of `--on` when it
is too wide for one, passes the parts on the way (fly-by), stops at the edge of a ball field and leads each line on to
its ball; corridors are kept by name, held against later runs and laid first by a whole routing, in the desktop app
too. `route --pair` lays pairs of more than two pads, fans out of ball fields between the balls and finds room for a
second pair. Lengths can be held against a clock's, `planes --island` makes supplies' islands on a plane layer, `tune`
keeps hole clearances, and `check` counts holes too near each other. Inside, the routing code was put in order.

## 0.1.11

Nothing new in the extension itself: it carries the program's 0.1.11. In the schematic a name goes with the wire it
stood on and stays with the pins that are left; two supply names on each other are told, and
tidying leaves the texts it put upright where they are. The sandbox has LEDs with leads, resistors on the pins of
chips and parts shown as toy bricks, and gives a link to the board it shows.

## 0.1.10

Nothing new in the extension itself: it carries the program's 0.1.10. In the desktop app *Route* has the free
router's two trials as fields when the router is Fluva: tracks at any angle, and stages in which the parts no copper
has come to yet are placed again on the GPU, with the net charge and the turning of those placements. Fixed in the
app: on a Mac whose view has WebGPU (macOS 26), placing on the GPU ended in "Command gplace_start not found"; the
app now drives the GPU itself on every machine.

In the program: `route` that leaves links open ends with what would cure them, kind by kind (`fill`, `walled`,
`room`), with the command that tries two more layers beside the board. `layers` keeps locked copper and moves a
plane and the keep-outs to the new layers. New trials: `place --gpu --net-charge FILE` (a charge factor for each
net) with `route --raise-open FILE`, which raises it for the nets a routing left open, and `route --router fluva
--balance BETA` (copper spread evenly over the layers). `--angle` takes a least turn, below which a part stays at
its quarter turn (2°). Fixed: the grid router laid a track too near the board's edge inside a pad that stands at
the edge; `probe` and `check` counted the overlaps with a locked part the size of the board; a via that joined no
two layers could stay after routing; `ends left` says for each end why it stays.

Placing with `--charge`: a net a plane carries has no charge any more, in the placer and in FLUVA's terrain, as
its pads need no track (3 % shorter airwires and copper on a made-up board with two planes). A new trial, `place
--gpu --yards shared`: courtyards may lie over one another, and no pad or body of a part may stand on the courtyard
of another, so that two parts keep the larger of their rooms between them and not the sum. The choice is kept in
the project, where KiCad's courtyard overlaps are then ignored.

## 0.1.9

Nothing new in the extension itself: it carries the program's 0.1.9. The desktop app has the trials of placing on
the GPU as fields of *Place*: a net charge, parts at any angle (how freely they turn, how far courtyards' corners
are rounded) and turning the parts in place afterwards. The candidates are drawn at their angles while the GPU
works.

## 0.1.8

Nothing new in the extension itself: it carries the program's 0.1.8. Trials of a charge model, each off unless its
option is given: `place --gpu --charge` (pins of different nets push each other apart), `--angle` (parts at any
angle, found with the place) and `--settle`; `route --router fluva --any-angle`, `--terrain` and `--replace` (the
placement asked again of the GPU while the board is routed). `check` takes the courtyard of a part at an angle as
the rectangle turned, not the box round it.

## 0.1.7

- The 3D view draws the board's glass fibre: the weave faint through the solder mask, the plies at the cut edges.
- The board's corners and the edges of plain part bodies are drawn a little round, and a locked part has a blue
  dashed frame.
- It carries the program's 0.1.7: `pcbcraft place --gpu` places on the graphics processor, boards of any size (GitHub
  #30, #31); FLUVA follows track ends left in nothing back to their net and says why one stays, and its tidying after
  routing is many times faster on large boards (GitHub #29); `probe` counts neither pads on two faces as a pitch nor
  overlaps between locked parts (GitHub #31); `info` and `place` say how full the board is.

## 0.1.6

Nothing new in the extension itself: it carries the program's 0.1.6 (FLUVA lays the vias it keeps in walled balls only
when all else is done, so that they cost no net its room, GitHub #28; track ends left beside their net's copper are taken
up or led on, GitHub #29; `pcbcraft queue` lists the runs also while those of the spare time are on).

## 0.1.5

Nothing new in the extension itself: it carries the program's 0.1.5 (FLUVA keeps a via in a ball's pad while the ball's net
is open, so that a later `--link open` goes on from it, GitHub #28).

## 0.1.4

Nothing new in the extension itself: it carries the program's 0.1.4 (FLUVA lays a via named in a ball in its very middle,
off the grid, where the next ball leaves only hundredths of a millimetre to spare, GitHub #28).

## 0.1.3

- Nothing new in the extension itself: it carries the program's 0.1.3 (route --link --anew keeps a net's copper
  where laid again it would be more open, GitHub #28).

## 0.1.2

- Route: with FLUVA chosen, the settings only VINKA reads (grid, patience, blind vias) are dimmed and say so.

## 0.1.1

- Route: a choice of router, **VINKA** (the grid router, the default) or **FLUVA** (gridless, fewer vias).
- Once a board is routed, the links left open are drawn thick and red with their net's name along them, in the 3D
  view and the Unrouted panel, and the copper those nets already have is lit red beneath (the app's page, shared).
- **PCBCraft: Assembly variants** opens a board's assembly variants as a table: a part a row, a variant a column,
  ticked where the part is fitted. A tick, a variant's own value, adding, renaming and taking away a variant go
  through `pcbcraft variant`, which writes KiCad 10's variants into the board and its schematic. A part left out
  that was a net's only way to the rest of the board is warned of above the table.

## 0.1.0

The first version in the VS Code Marketplace and in Open VSX. Until now the extension was a file in each release.

- The `pcbcraft` program is offered from the project's releases when it is not on the machine, and an update when
  it is older than the extension was made with. **PCBCraft: Install or update the pcbcraft program** does the same
  when asked.
- The program's folder is added to the PATH of VS Code's terminals when it is not there, so that an AI in the
  terminal finds it.
- The program is made for Macs with an Intel processor too.
- The extension stays off in folders that are not trusted (Restricted Mode).
