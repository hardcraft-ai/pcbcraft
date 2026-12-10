# What a board says about itself

A board on a bench has lost its file name. Whoever picks it up, a person or a camera over a test bench, must be
able to tell which board it is and of which revision. PCBCraft prints that on every board it makes, and keeps the
revision in step with the project's git repository.

## Name and revision

The **name** is short and is the one people say: the name of the project in your workspace, unless the board's title
block gives another (`pcbcraft mark BOARD --name NAME` writes one there). Twelve letters is about what fits on a
board and in a sentence; a longer name gets a remark.

The **revision** is `r1`, `r2`, `r3` … and nothing else. A revision is given by a release:

```sh
pcbcraft release myboard            # the next revision
pcbcraft release myboard --rev r20  # carry on from an older numbering
```

A release prints the revision on the board, writes the manufacturing files from exactly that board into
`releases/r3/` of the project, commits everything and names the commit with the git tag `r3`. From then on a board
that says r3 is what the tag r3 holds, with the very files that went to the board house. A revision is released
once. The release is refused while links are missing or copper is too near other copper or the edge; `--accept` says
they are as they should be.

Between releases the board is a **trial** of the next revision and says so: `r4-x`. The first change to a released
board, by any PCBCraft command or by saving in the app, moves what it says on to that. `pcbcraft fab` makes boards
of whatever the file is: a release as that revision, anything else as the trial, also when the board was changed by
hand in KiCad and still says the old revision in the file. A trial board in your hand is never taken for the
revision it was on its way to, nor for the one before.

`pcbcraft check` and `pcbcraft info` tell where the board stands: what is printed, whether that agrees with the
title block, and whether the file is the released one.

## The marks

```sh
pcbcraft mark myboard
pcbcraft mark myboard --code dm --label 37x8.5 --logo ~/art/logo.svg --logo-width 12
```

| Mark | What it is |
|---|---|
| name | `myboard r3` in letters, 1.5 mm high where there is room, down to 1.0 |
| code | the same as `MYBOARD/R3` in a QR code or a Data Matrix (`--code qr`, `dm`, `none`) |
| label | a thin frame kept free for a sticker put on after assembly (`--label WxH` in mm): what was fitted, the serial number |
| logo | a drawing of one colour from an SVG file (`--logo`), `--logo-width` mm wide |
| corner tags | a small Data Matrix `F1` … `F4` by each corner of the front, `B1` … `B4` mirrored on the back (`--tags both`, `front`, `back`, `none`) |

The print is the same on every board of a run, so it says which board and which revision, not which piece. The
piece is told apart by what is added after assembly: the sticker, or the serial number of a chip on it.

Each mark gets a clear spot near the edge of the board: off pads, parts and other ink, off vias where the board
leaves them open, on the front where there is room and else on the back (`--side` decides). Where the parts' names
leave no spot, the marks go first and the names are placed again around them. A mark that finds no room anywhere is
reported; a release then does not go through, because a board must say what it is. Try the other side, a Data
Matrix, a smaller square, or leave the sticker out.

Every mark is a group of its own in the board file, named `pcbcraft mark …`. Move it in KiCad like anything else:
running `mark` again, or a release, leaves each where it stands and only changes what it says. `--again` finds new
spots for all of them.

### The code

The code holds name and revision in capitals with a slash between: the shortest text that says both, so the symbol
stays the smallest there is, 21 squares a side as a QR code for a name of up to about 18 letters. At 0.5 mm a
square (`--module`) that is 12.5 mm with its light band around it. A Data Matrix is smaller, 18 squares and 10 mm
for a name of eleven letters, less for a shorter one, and is the one for a tight board. Every phone reads a QR code as it comes; a Data Matrix needs an app, or a
camera with software behind it, which reads both.

On a board with light ink on a dark mask the code is drawn as a patch of ink with the dark squares left open, so
that it reads the right way round. On a white board printed in black, say `--dark-ink` and the dark squares are
printed instead. `pcbcraft code TEXT` shows the symbol for any text in the terminal.

### Corner tags

The corner codes of `pcbcraft frame`, without the frame: the board stays its own size and the panel is not touched.
Each tag goes into the clear spot nearest its corner (1 top left, then round as a clock goes), off pads, parts and
other ink, so that a camera, a phone or glasses find where the board lies, how it is turned and which side is up,
and can lay the design over the picture. A tag says only its corner; the board's own code says which board it is.
At 0.3 mm a square (`--tag-module`) a tag is 3.6 mm across. A corner with no clear spot is reported (`corners`) and
the board goes without that tag: unlike the name and the code, a missing tag does not hold a release back. The tags
are drawn after the other marks, so they never take their room, and they stay where they stand when marked again.

### The sticker

The size of your sticker is a thing of your bench, not of one board: `pcbcraft home --label 37x8.5` sets it for the
workspace, and room for it is then kept on every board that is marked. The frame is half a millimetre larger than
the sticker all round. `pcbcraft check` says when a part has come to stand on it.

### The logo

Paths, rectangles, circles, ellipses, lines and polygons are read, with the transforms of the groups they are in.
Filled shapes become ink, strokes become lines of their own width (not below 0.12 mm, which is what print holds).
Letters set as text are left out with a remark: turn them into paths in the program the file was drawn in. The
drawing stays in your own files; only its shapes go into the board.

## In the app

The section **Marks** shows what the board says and takes the same choices: name, kind of code and the size of its
squares, the sticker, a logo, the side. **Manufacture** shows the revision the board stands at, makes the files for a
trial run, and has the button that releases the next revision. Marks are drawn in the realistic view as they will
be printed.
