# Changes by hand, and habits

PCBCraft makes a board; you open it in KiCad and put something right; PCBCraft learns from it. This page is about
that loop: how a change made by hand is noticed, what you can do with it, and how it becomes a *habit*: the way
such things are done from now on.

## The loop

1. Open the board in KiCad (*Open in KiCad* in the app).
2. Change what you do not like: move a part, draw a track anew, take out a via. Save.
3. Close the board in KiCad.
4. PCBCraft notices that the file is not what it made, says what is different, and asks what is to become of it.

In the app the question comes by itself, when you come back to its window or open the board. While KiCad still has
the board open nothing is asked, since KiCad may write again; a line at the bottom says the change was seen. On the
command line:

```sh
pcbcraft changes lamp
```

```
changes    by hand since the last restore point: 1 part(s), the copper of 2 net(s)
  part  C4 moved: (40.67, -11.21) → (41.47, -11.21), 0.80 mm
  net   +3V3 (Supply): 62 track(s) 90.0 mm (F 55.6 + B 34.4), width 0.4, 4 via(s) → 62 track(s) 91.8 mm (F 57.0 + B 34.8), width 0.4, 4 via(s)
  net   GND (Supply): 114 track(s) 202.1 mm (F 120.3 + B 81.9), width 0.4, 10 via(s) → 112 track(s) 202.1 mm (F 121.0 + B 81.1), width 0.4, 10 via(s)
```

The comparison is between the board file and the last restore point, in the board's own terms: parts that stand
elsewhere, were turned, changed sides, were locked, added or removed; nets whose copper is not the same, with
tracks, length per layer, widths and vias before and after; and the rest in a line each: the outline, zones,
keep-out areas, drawings and marks, design rules, net classes and which net is in which. A file that KiCad merely
saved again, with nothing different in it, is not asked about. `--json` gives the same for a program.

## What you can answer

| In the app | Command line | What happens |
| --- | --- | --- |
| *Take the changes* | `pcbcraft changes lamp --take` | The board as you left it is the board from now on, and a restore point (`kicad`). |
| the tick *lock the parts that were moved* | `--lock` | The parts you moved are locked, so that placing again leaves them where you put them. |
| *Put the board back* | `pcbcraft changes lamp --back` | The board is again what PCBCraft made. What you made is kept as a restore point first, so it can be brought back. |
| *Make a habit of it…* | `pcbcraft changes lamp --habit "NAME" [--scope …] [-m "…"]` | The changes are taken, and what they show becomes a habit. |
| *Later* | (do nothing) | Nothing is decided. The file keeps your change; before PCBCraft next writes the file it keeps what is there as a restore point, as always. |

A released board that is changed by hand says from then on that it is a trial of the next revision (`r4-x`), the
same as when PCBCraft changes it. Outside the workspace nothing is recorded, so nothing is asked.

## Habits

A habit is the answer to "do it this way from now on". It has

- a **name** you give it: a few words that say what it is about;
- a **scope**: this board only, every board of the project, or every project of your workspace (`--scope board`,
  `project`, `all`);
- **what you changed**, kept as it was seen, and **what you said** you meant (`-m`, in your own words);
- a **switch**: on or off. Run a stage with it and without it and compare; that is what the switch is for;
- **what it does**, once it has been worked out.

```sh
pcbcraft changes lamp --habit "few vias on supplies" --scope project -m "supply tracks stay on one side where they can"
pcbcraft habits lamp                       # the habits that hold for this board
pcbcraft habits lamp --off "few vias on supplies"
pcbcraft route lamp                        # … and compare
pcbcraft habits lamp --on "few vias on supplies"
pcbcraft habits lamp --drop "few vias on supplies"
pcbcraft route lamp --no-habits            # one run without any of them
```

In the app the habits of the board are a list at the right, each with a tick. Habits of a project live in
`habits.json` beside the board and are part of the project's history; those of the workspace in `habits.json` at its
top.

### What a habit can do

A habit makes a stage run as if options had been given to it: the same options the command line takes for
`place`, `route` and `silk` (spacing between parts, what a via or a corner costs, the width and clearance of plain
tracks, the directions of the layers, the height of the names, and so on; `pcbcraft habits BOARD --show NAME`
lists them all). With the habit on, `place`, `route` and *Place names* follow it, on the command line and in the
app; on the command line a stage says which habits it followed. What you ask for yourself on the command line has the last word, and
of two habits the nearer one: the board's over the project's over the workspace's. In the app a habit has the last
word over the panel, so untick it to try the panel's own figure.

That is on purpose a small vocabulary. What a habit cannot be made to do is not hidden: see the next section.

### Working a habit out

Between "this is what I changed" and "this is how such things are to be done" lies a judgement. A habit that is
new has not been worked out: it is listed, and does nothing. Working it out means reading what was changed and
said, deciding what was meant, and writing down one of two things:

- **options** that make PCBCraft do it that way, with a sentence on what they do and why that follows; or
- under **needs**, what the engine cannot do yet: a part that belongs next to a certain pin, a net that must keep
  the copper drawn by hand, a rule for one kind of part. Such a habit changes nothing, and says so. It is a wish
  for development, written at the moment it was felt, with the board that shows it.

```sh
pcbcraft habits lamp --show "few vias on supplies"      # what was changed and said, the options there are, how to answer
pcbcraft habits lamp --set "few vias on supplies" '{"options": {"route": "--via-cost 5"},
  "does": "Vias cost more than twice what they did, so tracks change sides less.",
  "why": "Four vias were taken out of +3V3 by hand and the tracks drawn on one side."}'
```

Who does the working out is up to you:

- **Your AI assistant, asked by you.** `--show` prints everything it needs, instructions included. With the
  PCBCraft skill installed, "work out my habit" is enough.
- **An assistant PCBCraft starts itself** (teaching mode). Name the command once:

  ```sh
  pcbcraft home --assistant "claude -p {task} --allowedTools 'Bash(pcbcraft:*)'"
  ```

  It is a command of your own that takes a task as text, in place of `{task}` or as its last argument, and may run
  `pcbcraft`; any agent that does that will serve. From then on *Make a habit of it…* in the app hands the new
  habit to it straight away, the line at the bottom shows what it says, and the habit appears worked out in the
  list a minute or so later. `pcbcraft habits BOARD --work NAME` does the same from the command line, and the ↻
  button beside a habit has it worked out anew. The assistant is told to change nothing but the habit.
  `--assistant none` turns it off.
- **You**, with `--set`.

Without an assistant set, habits still work: they are made, kept and switched, and worked out whenever somebody
does it.

### A finishing pass: spots like the one you put right

Much of what a person corrects by hand is a matter of taste at one spot: a track that comes into a pad square
instead of at a slant, a via that stands back from its pad with a short straight track between, a track that keeps
further from its neighbours where there is room. No option of the router says that, and writing it down as a rule
is hard and seldom right. Showing it was easy, so the example is the rule.

A habit worked out with `"finish": true` is followed as a finishing pass after routing:

1. **The example.** The restore point the habit was made from holds the board as you left it, and the one before
   it the board as PCBCraft made it. Where their copper differs are the spots you changed. A spot that touches a
   pad of its net is about that pad; otherwise it is about a stretch of track.
2. **Spots that look like it.** Every pad with track on it, or a point every millimetre along every track, is
   pictured the way the example is: a small square of cells a tenth of a millimetre each, around the spot and turned
   to face the way it faces (outward from its part for a pad, along the track for a track). A cell says what lies
   there on the spot's layer: copper of the spot's own net, copper of another net, a via. A spot is a candidate when
   its surroundings look much like the example's, and where your change is, it looks more like the example before
   than after. No rule about angles or distances is written anywhere: the pictures are compared.

   ```sh
   pcbcraft habits lamp --alike "square into pads"     # the example's spots, and the spots like them, likest first
   ```

3. **Put right one by one.** Your assistant (the one named with `--assistant`) looks at each candidate, beside the
   example before and after, judges whether it is really the same kind of spot, and if so puts it right the way the
   example shows, with small edits of copper:

   ```sh
   pcbcraft copper lamp --at 133.1,96.4 --radius 1.5          # the tracks (t.3fa2c1), vias (v.9b01e2) and pads there
   pcbcraft render lamp --at 133.1,96.4 --radius 1.5 --layer F.Cu --net /GND -o spot.png
   pcbcraft copper lamp --drop t.4c19e0,t.a2771b --move v.0d93f5:132.0,96.38 --track 'F.Cu:0.2:/GND:133.096,96.38;132.0,96.38' -m "C3.1"
   ```

   An edit that loses a connection or brings a fault that was not there is refused, and the board stays as it was.
   Every edit that is accepted is a restore point of its own, so each one can be taken back.

`pcbcraft habits BOARD --finish NAME` starts the pass from the command line, and *Finish* beside the habit in the
app does the same (save the board first: the pass works on the file). `--finish-brief NAME` prints what the
assistant is told.

On a board of 87 × 49 mm with 2300 mm of track, the search takes half a second; a pass over six candidates took
the assistant two and a half minutes, put three right and left three with its reasons (no room for the via, a track
that only looked alike).

What is kept of every pass (your example, the spots found, which were put right and which left) is what would one
day teach a model of its own: many people's hand corrections, each with what they said about it.

### Live, while you draw

The app has a tool for copper: **X**, or *Track* above the 3D view. A click on a pad, track or via starts a track of
its net, of its class's width; it follows the pointer straight and then at 45° (**/** the other way round), a click
fixes a corner, **V** sets a via and goes on on the other side, **Backspace** takes a corner back, and a click on
copper of the same net ends it. Where the track would come too near copper of another net, or the board's edge,
it shows red and is not laid. Over a track or via, without drawing, **Delete** takes it up. Every change is a step
that Cmd-Z takes back, and a restore point; the engine checks it again before taking it (a change that brings a
fault is refused).

Changes by hand one after another make a drawing. When the copper is whole again (no more links open than when
the drawing began), the board is searched at once for spots that look like what you did, the same way as the
finishing pass searches. They are ringed on the board and listed under *Like this*, each with **✓** and **✗**:

- **✓** hands the spot to your assistant, to be put right the same way (the board is saved first, and every
  spot it puts right is a restore point). **✓ all** hands them all.
- **✗** says it is not one. It is left, and not offered again for that drawing.
- **Habit** makes a habit of the drawing, a finishing pass with it as the example, for later boards and later
  routings. What you write under *What you meant* goes with it, and to the assistant.

Every answer, yes or no, is written to `lessons.jsonl` beside the board, with the drawing it was about and the
spot. That is the material a model of its own would one day be taught with.

## Not there yet

- A habit sets options of `place`, `route` and `silk`. Net classes (a width or clearance for certain nets, classes
  kept apart) are not switched by habits; they are written into the project with `pcbcraft classes --apply`.
- Copper drawn by hand is taken as it is, but the router does not know it is yours: optimising or routing anew
  draws those nets again. Until tracks can be held like locked parts, take a net up and route the rest
  (`route --rest`) instead of routing anew.
- The comparison is with the last restore point. A change made before the board ever had one is not seen.
- The tool draws on the outer layers' way of changing sides: V goes from the front to the back and back again.
  Inner layers are reached by starting on copper that is there.
- A finishing pass looks at one layer at a time, and at copper only: pours, the silkscreen and parts are not in
  its pictures. Its candidates are found on the board as it is; run it after routing, since routing anew draws the
  spots the router's way again.
- The assistant needs to be allowed to read the pictures it draws to look at them (with Claude Code:
  `--allowedTools 'Bash(pcbcraft:*)' Read`); without that it judges from the numbers alone.
