---
name: pcbcraft
description: Place and route a KiCad circuit board automatically with the pcbcraft command - taking an existing KiCad project into the workspace, board from a schematic, part placement, board size, routing, design rule check, test points, manufacturing files for JLCPCB, restore points to go back to and branches for trying another layout. Use when the user wants a board laid out or routed, asks "place the parts", "route this board", "make the Gerbers", wants to start on an old KiCad project, wants to compare routing results or try a variant, or a route or placement went wrong.
---

# PCBCraft

`pcbcraft` works on a `.kicad_pcb` file. Design rules and net classes come from the `.kicad_pro` next to it.

## The workspace first

Every project lives in the user's workspace (`pcbcraft home` shows where), each as a git repository. PCBCraft changes
nothing outside it. So before anything else:

```sh
pcbcraft home                               # the workspace and its projects
pcbcraft adopt ~/old/widget --dry-run       # where every file of an old project would go
pcbcraft adopt ~/old/widget                 # take it in: a copy; the old folder is never written to
```

An Eagle board is taken in the same way (`pcbcraft adopt old/lamp.brd`): KiCad converts it, the Eagle files are
kept under `eagle/`, and the parts' names are placed anew so that they can be read. Files from before Eagle 6 and
damaged files are turned away with the reason; pass that on. The schematic is not converted.

Read the report of `adopt` to the user: what stayed behind and why, what the project refers to outside its folder,
and whether the netlist of the copy is the same as the original's. From then on the project goes by its name
(`pcbcraft place widget`), and without `-o` a command writes the board itself and saves a restore point (a git commit
in the project), so nothing is lost by trying. Never work in the user's old folders: a command without `-o` refuses
there, and that is as it should be. `-o FILE` writes one file anywhere and keeps no history; use it for a quick trial
in a scratch folder.

At first use ask the user where their repositories are to go and set it with `pcbcraft home --remote
'git@host:user/{name}.git'`, or leave it unset when they want them on this machine only. Do not make repositories at
a service or push unless asked.

To try another layout or another outline, start a branch instead of working over what is there:

```sh
pcbcraft branch widget --new narrow         # from the board as it stands
pcbcraft place widget --size 40x30 && pcbcraft route widget
pcbcraft branch widget                      # every branch with its last result: read the table to the user
pcbcraft branch widget main                 # back; narrow keeps what it had
```

A board handed to you outside the workspace: take it in first (`pcbcraft adopt FOLDER`), and work on the
project by its name; every step then keeps a restore point, and `-o` is not needed.

## Notes kept with the project

What was decided about a board and why, what was measured, what is still open and what to watch out for is
kept in the project, not in your own memory: `pcbcraft-notes.md` beside the board, in its repository, so the next
session, another machine or another person has it too.

```sh
pcbcraft notes BOARD                     # read them first, at the start of every session on a board
pcbcraft notes BOARD U8 /+3V3            # those about a part or a net (points X,Y and areas X0,Y0,X1,Y1 too)
pcbcraft notes BOARD --add "no tracks under the relays: 230 V on the contacts" --about K1,K2 --kind decision --by claude
pcbcraft notes BOARD --done 2 --say "Ari sent the maker's STEP"
```

Kinds: `decision` (not to be undone without asking), `warn` (look out when changing the board), `open` (a
question or a thing still to do), `measure` (a figure with where it came from), `note`. Write one when the user
decides something, when a figure is measured or looked up (a datasheet's height, a current), when you leave
something unfinished, and when a choice would surprise the next one to read the board. One fact a note, in a
line or two, tied to what it is about.

Two kinds are about the board as a whole: `purpose` (why it exists, what for and for whom) and `plan` (what is
done with it once it is made). With the decisions they are what the board's report is told from: see "The report
of the board" below, and write them before the manufacturing files are made.

A command on the board tells the decisions, warnings and open questions about the parts, nets and places it
names before it runs (`note  N1 decision K1 K2: ...`): heed them, and ask before going against a decision. In
the workspace each note is committed at once; a restore point brings back the board, never the notes. The VS
Code tab shows them as pins on the board.

## The usual run

```sh
pcbcraft new board.kicad_sch          # board from the schematic (KiCad 9 must be installed)
pcbcraft parts board.kicad_pcb --apply  # part numbers from JLCPCB (slow on purpose: one question every 3 s)
pcbcraft place board.kicad_pcb --fit  # place, and choose the board size (replaces an outline there is: leave --fit out to keep it)
pcbcraft route board.kicad_pcb        # both routing stages
pcbcraft check board.kicad_pcb        # exit code 0 = no rule errors and nothing open
pcbcraft silk board.kicad_pcb --place # every part's name on the silkscreen
pcbcraft mark board.kicad_pcb         # the board's name and revision printed on it, in letters and as a code
                                      # before fab: the emc skill (below, EMC before the fab files)
pcbcraft fab board.kicad_pcb          # fab/ at the top of the project: gerber zip, BOM, placement list (a trial run)
```

With a GPU in the machine (any Mac with Apple silicon), `pcbcraft place board.kicad_pcb --gpu -o TRY.kicad_pcb` is
worth trying beside the plain `place`: a thousand placements at once from random starts, in about ten seconds for 230
parts, locked parts staying. It places from nothing, so not on a placement the user wants kept; only parts that
stand in regular rows or grids on the board already (keys, lamps, their diodes) stay, and a `note` tells how many
(`--loose-rows` moves them too). Where the zone of a ground or a supply covers a part of the board only (a
galvanically separate side, a high-voltage end), the parts with pins on it stand on it; the `note` line names those nets,
and `--loose-zones` lets the parts leave. Draw such zones before placing, for they say where the parts belong. An
isolation gap likewise: a rule area without tracks on every layer keeps pads out and each net on the side of its locked
pads, with the isolators across. Of up to 32 unlike placements it takes the least crowded; the `crowd` line gives that
figure before and after (wires wanted where the pins stand thick, less is better, comparable on one board only). Where the
board was placed already and every new placement is more crowded or has more faults of place, the parts stay as they stood and a `kept` line says
so: tell the user, and try another `--seed` or `--anyway` (takes the new one) only to route both and compare. Parts it names as back where they stood had no other room. Read its `overlaps` and
`clearance` lines as for `place`, and compare the two with `points --rank` or by routing both. On a full board it
leaves fewer overlaps; `pcbcraft-gpu info` says which GPU there is.

Read the output: `check` prints open connections and rule errors, `route` prints one line per round and warnings.
`route` starts with a `note` when the board has no net classes (every net then routes with the Default track) or
empty inner layers: sort the classes and lay the planes before the run, not after comparing results. Courtyard
overlaps between two locked parts (a probe by a guide pin) are counted apart and do not fail `place`.
`pcbcraft help` lists the commands, `pcbcraft COMMAND --help` gives one in full.

## Room before routing: think first, not in the knots

Before the first `route`, and again before a long run on a board that left links open, look at where the board will be
tight and settle it there, with the user. A router stuck in knots round one part costs hours and ends in narrow
track; a package or a millimetre of outline settled first costs a minute. Look at:

For a board placed for the first time, the new-board skill goes through all of this with the user as a
conversation. The checklist, in this order, with figures for each:

1. **Is the area used well?** Parts spread over the board with streets for the tracks, not packed into one end.
2. **Is there room for a coarser package?** The same chip in a package with a coarser pitch (QFN 0.5 mm to LQFP
   0.8 mm, or more pins than needed so that the used ones stand apart). Unless the chip's exact version is fixed by
   the user, try the other versions of the family too: the pins may be laid out anew.
3. **Are there layers enough?** Going from 4 to 6 copper layers costs little at most fabs; 8 is not forbidden.
   Propose it with the price (the board-setup skill) before narrowing anything.
4. **Are tracks wider than they need be?** A class wider than its current or its purpose asks only eats room.
5. **Are there signal layers enough, and do their directions alternate?** Each signal layer its own main
   direction (horizontal, vertical, the diagonals), so that crossings go through a via instead of round.
6. **Does the routing grid suit the parts?** Weigh it per board. Most fine-pitch parts are metric now: at 0.5 and
   0.8 mm pitch every pad can stand on a 0.1 mm grid, at 0.65 mm only every other one (all of them on 0.05 mm); inch
   pitches (1.27, 0.635) fit neither. A small pad with no grid point in it is entered off the grid, which is slower
   and tighter. `route --grid 0.05` costs four times the memory; `route` says how much it takes.
   When a part comes in several packages, prefer a metric pitch that suits the board's grid (and the other
   parts): one grid then serves the whole board.
   `place` snaps the parts it moves to the routing grid at the end (`--snap 0.1`, the default; give the grid
   `route --grid` will use): each moves by less than half a step so that the middles of its pads stand on
   grid points, the small pads first, and says how many do. Locked parts stay where they are.
   On a board that is placed already (by hand, or an old one to be routed again), `pcbcraft snap BOARD
   [--grid 0.127] [REF…]` does this and nothing else: no part is placed again. Snap before routing: the router
   meets a pad that stands off the grid through a short piece aside, and where many pads stand off it the board
   comes out with more corners. A part stays when locked copper ends on its pads or the move would bring its
   courtyard onto another's; other copper stays where it lay, still joined, and the line says so.
   The grid itself is set on the balls of the board's largest ball field (a part square to the board, at
   `--fanout-pitch` or finer; an inch pitch such as 0.8001 counts as 0.8): wherever that part lies, its balls
   are grid points, and so are the middles of four balls where a dog-bone via stands (0.8 mm on 0.1). A
   second ball field, or one turned at an angle, may still need `--grid 0.05` or `snap`.

Then the details:

- **Fine-pitch parts against the net classes.** A part at 0.5 mm pitch whose pins carry classes wider than its pads
  (signals at 0.4 mm, supplies at 0.6 mm) leaves each pin through a neck, and the wide tracks then need room to spread:
  roughly the class's track and clearance for every pin on a side, and a ring for the vias beyond. If its neighbours
  stand closer than that, propose first a package with a coarser pitch (a 0.8 mm LQFP leaves 0.4 mm tracks at their
  full width), or one with spare pins so that the used ones stand apart; the price is usually a euro or two, and the
  pins may be laid out anew in the schematic. Another chip of the same kind is fine when the firmware is written for
  it anyway; ask. Only then: move the neighbours out, or narrower classes.
- **Narrow passages of the outline.** A tongue, bridge or neck of the board (a sensor island held by a strip, a slot
  beside a connector) carries every net that crosses it: add up their tracks and clearances per layer, less the
  edge clearance on both sides, and widen the passage in the outline before routing if they do not fit.
  Outlines drawn by guess are the usual cause.
- **What the router warns of at the start**: "has no free grid point", classes wider than pads (`classes --apply`),
  parts so close that a pin has no way out (`pcbcraft room BOARD REF`).

- **How densely the parts stand.** Once the board's size is settled its area costs nothing: spread the parts over
  it rather than packing them, with streets between the groups for the tracks (`place --style grid`, a larger
  `--spacing`). A dense placement saves nothing and is paid for in the routing.

Say what you found and what you propose, with the figures, before routing; then route.

## The schematic first

`pcbcraft new` checks the schematic with KiCad's electrical rules check and stops on errors. Show the user the errors
(`pcbcraft erc board.kicad_sch` lists all of them, `--json` as data) and let them fix the schematic. Pass
`--accept-erc` only when the user has seen the errors and says they are intended. Do not place, route or start
helper agents on a board whose schematic the user has not accepted.

## Planes

On four layers or more, `pcbcraft planes board.kicad_pcb --list` shows which nets would get the inner planes: ground
first, then the supplies by the number of pads on them. Show the user the ranking and the number of planes you
propose (two is usual), then `pcbcraft planes board.kicad_pcb --count N`, or `--net NAME` in order when the user
wants it otherwise. Do it before routing: making planes removes the tracks.

A layer split between supplies (a core supply under the processor, the rest of the layer 3.3 V): the plane first,
then `pcbcraft planes board.kicad_pcb --island In2.Cu:+1V35` for each other supply - an island over the net's pads
(or `--island In2.Cu:+1V35:X0,Y0,X1,Y1` over a rectangle), above the plane in priority, so KiCad pours it there and
the router takes it as that net's plane. When the pads spread over most of the board it says so: give the
rectangle. Vias of the plane left in the island are said; `route --rest` gives them new ones.

## Blind and buried vias

Only as the fab makes them: `route --blind` uses laser holes one layer deep from each outer layer, buried holes
through the middle and stacks of them, on the board's build-up (`--hdi 2+N+2`, `cores`, `staggered` … for other
structures, see `route --help`; `--hdi no-laser` for buried holes only, which any build-up takes). A build-up the laser cannot go through is refused with the fab's build-ups that
it can; `layers BOARD N --hdi STRUCT` writes one. `probe` says on a board with fine parts what blind vias would
change. They make the board dearer: ask before using them (the board-setup skill has the questions), and say what
`check` and `fab` print about the order (`HDI: order 1 …`). `--hdi any` is the old way, any hole between any two
layers: no fab builds that; use it only to try.

## A frame for a prototype

A prototype board can be a couple of centimetres larger on every side; the margin costs nothing on a small batch.
`pcbcraft frame widget` (`--margin 20`) puts codes in its corners on both sides for a camera or glasses to find the
board, rulers in millimetres, three guide pin holes that `pcbcraft jig` uses (so the board goes into its fixture one
way only), and a legend. Offer it for prototypes and development boards, not for production ones; run it after
routing and `mark`, and again to change the margin.

## Try, look, keep or drop

`pcbcraft try route widget --link SDA --on F.Cu` runs any command that writes the board on a copy and tells what it
changed and how the check moved (open links, errors), leaving the board as it was. Try several ways side by side
this way; `--keep` on the one to take makes it the board, as a restore point. Undo of what was kept is
`pcbcraft restore widget N`.

Every command that saves a restore point records its command line. `pcbcraft session widget --script redo.sh`
writes them out as a script; after a change of the schematic, or for a branch, `BOARD=widget sh redo.sh` runs the
same steps again. Points made in the app or by hand in KiCad have no command: the script says where they were.

A project that is only looked at and reviewed gathers restore points all the same. `pcbcraft reset widget --dry-run`
fetches from the project's remote and says what a reset would drop (restore points, other commits and changes not on
the remote) and take in; `pcbcraft reset widget` then brings the branch to the remote's state (the app's Reset…). It
cannot be undone in the ordinary way, so tell the user what goes and ask first: the history as it was is kept in a
bundle in the git folder (`.git/pcbcraft/reset/`), from where `git fetch BUNDLE` takes something back. Other
branches stay; a project with no remote is refused.

## The service: every long run is queued and kept

`route`, `place` and `explore` (also under `try`) run through a daemon on the machine. Nothing changes in how
the commands are called or in what they print; the last line names the run (`run  #12 kept by the service`).
The first command starts the daemon when none runs.

- **What is kept of a run**: the board, schematic sheets, project file, rules and classes as they were read, the
  parameters in full (defaults too), and the board, log and figures that came out. `pcbcraft queue` lists the
  runs, `queue show N` one of them, `queue log N` what it said. So "what did the run with 2 open links use?" is
  answered from the service, not from memory.
- **Several at once**: add `--queue` to leave a run with the daemon and get the prompt back
  (`queued  run #13`); queue the variants one after another, then `pcbcraft queue wait` waits for all and prints
  their lines. The daemon runs as many side by side as it has room for (`pcbcraft daemon --jobs N`, default half
  the cores) and gives each its share of the cores. Runs wait their turn in the order they came.
- **Several placements of one design**: the router is the engine, the layout is yours to try. Make the
  variants as boards of their own (`pcbcraft move widget J1 --rot 90 --no-route -o variants/a.kicad_pcb`: another
  turn of a connector, another place for the regulator), then one command routes them all side by side with the same options:
  `pcbcraft queue add variants -- route --via-cost 3` (a folder, or the boards one by one; `--note TEXT` says
  what the batch tries). It answers with the batch's number. `pcbcraft queue wait --batch N`, then
  `pcbcraft queue --rank --batch N` sets the placements in order, and `pcbcraft queue take RUN widget` makes
  the board of the run you pick the project's board, as a restore point with the run's parameters and figures
  (`take RUN -o FILE` writes it to a file). The boards the runs write stay in the store until taken: no variant
  is written over. Read what the ranking says about why (open links where, vias, copper), change the placement
  that came closest, and queue the next batch: a few rounds of this do more than any option of one run.
- **An explore's branches are runs too**: `pcbcraft explore` leaves each branch in the same queue, so a route
  queued meanwhile gets its turn between them and every branch has its own record, picture and log.
  The explore prints its number as the batch: `pcbcraft queue --rank --batch N` ranks the branches,
  `pcbcraft queue take RUN widget` takes any of them, also one explore itself did not keep. The plain
  `pcbcraft queue` lists the explore and leaves its branches out (`--batch N` or `--all` shows them).
- **Ending a run**: Ctrl-C on the command ends its run (an explore's branches end with it); `pcbcraft queue cancel N` ends one that was queued.
- **Which was best**: `pcbcraft queue --rank --board widget` sets the runs that left a board in order, the best
  first: fewest open links, then faults, vias and copper, whatever made them (other parameters, other
  placements). `queue show N` gives the parameters of the one to go on from; its board is in the store
  (`queue show N --json`, the outputs), and the files it read are there too.
- **A page**: the daemon shows its runs at http://127.0.0.1:7262 on the machine itself: the list (newest or best
  first, one board at a time), a run with its picture, log, files and parameters, several runs side by side with
  what differs marked, and a form that makes a run again with other parameters. A run made from the page works
  on the files the store kept and writes into the store alone: it never touches the person's board. Take the
  board from the store when the person picks one. Point the person to the page when they want to look at the
  trials themselves; do the comparing with `queue --rank` yourself.
- **Behind a proxy** of the person's own: `pcbcraft daemon --host NAME` lets the proxy use that name,
  `--user-header NAME` is the header the proxy names the person with (kept with each run made from the page),
  `--view-only` leaves the page for looking only. Starting runs from a command takes a token only this user's
  commands can read.
- **In a database**: with `db` in the store's settings.json the daemon keeps the runs also in PostgreSQL, the
  runs of every machine in one place, and `queue` and the page ask it. `pcbcraft db` says where the runs are kept
  and whether all is well (JSON). Setting one up and looking after it is the database-setup skill: when runs
  pile up, more than one machine routes, or `pcbcraft db` or the daemon's log reports a database error.
- `--no-daemon` (or `PCBCRAFT_NO_DAEMON=1`) makes a run in the command itself and keeps nothing: for scripts
  that must not leave a daemon behind, and for comparing timings.
- **Always there, at an address of the local network**: a file `settings.json` in the store (`{"listen":
  "ADDRESS:7262", "hosts": ["NAME"], "jobs": N, "view_only": true}`, each line as needed) sets every daemon of the
  store up the same, whoever starts it: the person, the machine at login (a service that runs `pcbcraft daemon`
  and starts it again when it ends), or a command that found none running. A store has one daemon: a second is
  refused while the first answers. Setting this up on the person's machine is theirs to ask for.
- `pcbcraft daemon status` says whether one runs and where its store is; `daemon stop` ends it and its runs.
  After pcbcraft is updated the daemon makes way for the new one by itself, when nothing runs.
  The daemon of the person's own store is always the installed pcbcraft (the one on the path): a build of a
  working copy that asks for a run gets it run with itself, but does not become the machine's daemon; to try a
  daemon of such a build, give it a store of its own (`PCBCRAFT_SERVICE=FOLDER PCBCRAFT_DAEMON=127.0.0.1:PORT`).

## A board made better while nobody needs the machine: optimise

A board that is good enough to go on with is rarely as good as it could be, and the machine stands idle most of
the day and all night. Flag the board, `pcbcraft optimise widget`, and the service works on it in the cores
nobody else needs, at the lowest priority, without writing the board: what it finds stays in the store until
someone takes it. No other run waits for this work. Flag a board when the person says "optimise it", "tidy the
routing", "let it run overnight", or when a board is routed and the session moves on to something else.

- **Routed in full**: every net in turn is taken up and laid again with the rest of the board as it is
  (`route --link NET --anew`), all nets side by side. Those that came out better (fewer sharp corners, shorter,
  fewer vias) go into the board, the best first, each checked on the board as it then is. Rounds follow until one
  gains nothing. Supply nets (a class with a wider track than the default) weigh double, so their tracks are
  shortened first: set the net classes before flagging (skill netclasses).
- **Links open**: what is open is routed again with other parameters, and with a part or two near the trouble
  pushed half a millimetre to two aside. Only parts that are not locked are pushed: lock what must stay
  (`pcbcraft lock`) before flagging. The best board of a round starts the next; once nothing is open the work goes
  on as above. After three rounds without a gain it stops and names the nets still open: those want another
  placement or a route laid by hand, which is yours to do.
- `pcbcraft optimise` lists the flagged boards: which is being worked on, which is settled, the figures of the
  better board kept, and how much of the machine the work has now. `pcbcraft optimise take widget` makes what was
  found the board (the board as it was is kept as a restore point, and the parts that were pushed are in the
  run's log, `pcbcraft queue log N`); `take widget -o FILE` writes it to a file to look at first (`pcbcraft diff`).
  Taking is refused when the board was changed after the work read it: what was found would undo the change.
- A flag stays on. When the board's file changes (you routed something, the person moved a part, the better
  board was taken) the work starts anew from it once the file has been left alone for a little while.
  `pcbcraft optimise widget --off` takes the flag off.
- **How much of the machine**: `"optimise": {"night": "22-7", "night_share": 0.8, "day_share": 0.25}` in the
  store's `settings.json` (those are the defaults): a share of the cores by night and by day, less the cores other
  runs of the service have and less what else keeps the machine busy. Changing it on the person's machine is
  theirs to ask for.
- **Other machines of the person lend their cores** when they are set up to: `pcbcraft lend HOST:PORT --key KEY`
  on a machine with cores to spare takes trials from the daemon at that address, does them at the lowest priority
  by its own hours and shares, as far as its free memory goes, and gives the boards back. The daemon must listen
  where the other machine reaches it (`"listen"` in its `settings.json`) and name the key there:
  `"helpers": {"key": "16 characters or more"}`. On the lending machine the same file may hold it all for a
  service that starts with the machine: `"lend": {"to": "HOST:PORT", "key": "..."}`. `pcbcraft optimise` and
  `pcbcraft daemon status` list the machines that lend, what each has done, and when one has gone quiet; the
  daemon's page shows the same, and for each run on a flagged board which machine did how many of its trials. Nothing
  depends on a lender: what a silent or slow one holds is done elsewhere, and the daemon measures every board it
  gets back itself. A trial a lender gives back undone is done by the daemon's own machine, and the line of the
  lender says why the last one came back; a push of a part that the board would refuse (onto another part, too near
  its pads) is tried shorter or left out before the trials are handed out, so that is no longer a common reason.
  When the daemon's machine has no cores to spare itself, `daemon status` says that only the lenders are at work.
  Setting this up between a person's machines is theirs to ask for; the key is a secret of
  theirs and goes in no file that is shared.
- **Here and now**, when the result is wanted in this session: `pcbcraft optimise widget --now` does the same work
  on this machine's cores (`--jobs J`), waits, and writes the board with a restore point (`-o FILE` elsewhere).
  A small board takes seconds to a minute; a large one many minutes a round, which is what the flag is for.
- `--weights acute=10,right=1,via=3,power=2,neck=1,style=1` says what a sharp corner, a right angle, a via and a millimetre
  of a supply net weigh, in millimetres of plain track: `via=8` when vias are to go, `acute=0,right=0` when only
  length counts. `neck` is how much a track narrower than its class asks counts for it: at 1 as its resistance does
  (at half the width a millimetre counts as two), so that a net laid again where it has room to be wide wins over
  a shorter one that stays narrow; `neck=0` counts every millimetre alike. A board routed in full is first widened
  where its tracks lie (as `pcbcraft widen` does); then the nets with the most narrow track are laid again first,
  and each of them also from stubs kept at its pads, from which the router lays the rest at the class's width. Open links and faults always come before copper: a board with a fault fewer is better however long.
  Between them and the copper comes the style a hand would rate the board by (`pcbcraft style`, below): a net laid
  again is taken when the score rises by a twentieth of a point or more, and where it stays alike the copper
  decides. `style=0` leaves the style out, so that only the copper as weighed counts. The lines of the run give
  the score before and after.
- Check what you take as you check any board: `pcbcraft check`, and KiCad's own check after the zones are filled.
  Pull it tight first (`pcbcraft tighten BOARD`): the nets laid again have their small detours and corners again.

## Routing again in a style: explore, not one run after another

Asked to route a board again in some way ("keep to 90°", "fewer vias", "straighter"), do not try the routing
options one run after another: a full routing takes its quarter of a minute, and ten in a row keep the person
waiting. Run them side by side, one branch on each core: `pcbcraft explore BOARD --branches 8 [route options] -o DIR`
(outside the workspace `-o DIR` is needed), then compare the results it ranks and show the best with `diff`. For
corners of 90°: `--layers h,v,h,v` (every layer one way, front first; planes stay planes when named so), a higher
`--dir-penalty` keeps tracks to their layer's way, and `--grid` finer than 0.1 only where pads are fine-pitched, for
it costs time. In zsh a variable holding several options is not split into words: write the options out, or
`${=opts}`.

A board of two layers is routed by hand on one side where it can: the side the leads are soldered on (the back
for parts with leads through the board), and `pcbcraft style` counts copper on the other side against it.
`route --layer-cost F.Cu=1.5` makes a step on the front cost half as much again, so the copper keeps to the back
and the front is used where it must be. explore tries the front or the back dearer among its branches on a board
of two layers, and optimise lays each net with copper on the side a hand would not use again with that side
dearer; the style picks what came out better. On the corpus's leaded boards 1.5 brought the style from 86-90 to
100 with nothing open and no fault more; on a dense one it trades vias and length for it, and the style weighs it.

## Two routers: VINKA and FLUVA

`route` has two routers. VINKA (the default) routes on a grid and closes the most links. FLUVA
(`route --router fluva`, in the app Route, Router: Fluva) lays tracks by exact geometry off any grid, checks every
piece against the rules as it lays it, and moves other nets' copper only where the board comes out better. On
dense boards it lays about a third fewer vias and a tenth less copper, takes one and a half to six times as long, and leaves
more links open. Try it when the person wants fewer vias or less copper, or VINKA's result is full of vias; keep
VINKA for blind or buried vias (FLUVA says it does not do them). Vias in pads and escape vias (`--in-pad`,
`--learn`, `--fanout-pitch`) work with both: FLUVA takes them from VINKA's own planning. FLUVA runs ten variants
side by side and keeps the best (`--jobs J` sets how many; 1 for one run, when the machine is busy). Compare, do not guess:

```sh
pcbcraft queue add widget -- route --router vinka
pcbcraft queue add widget -- route --router fluva
pcbcraft queue wait
pcbcraft queue --rank --board widget     # fewest open first, then faults, vias, copper
```

FLUVA's reasons for a link left open (in `route`'s `failed` lines):

- **needs the room of NET, …**: it found a way across those nets' copper, moved them, and the board came out no
  better, so all went back. Room near those nets helps (move a part, open a layer), or route the link with VINKA
  (`route widget --link NET`).
- **the search spent its N casts**: it ran out of effort; the way is long or there is none. More passes rarely
  help; try another placement or VINKA.
- **walled in by pads / kept copper / the board edge / keep-outs**: no way through fixed things; moving other nets
  will not help, moving parts or another layer may.

How it works and what was measured: `docs/fluva.md`.

## Trials: charges, parts at any angle, the placement asked again while routing

Six things are in pcbcraft as trials: they work and check clean, they are measured on a handful of boards only,
and each is off unless its option is given. Offer them when the plain run leaves links open or the user asks for
them; do not use them unasked on a board that is on its way to the fab. Always make the plain run too, with `-o`
to another file, and show both: links open, track length, vias, and the two boards side by side. The plain run is
the same placer, router and `--seed` without the trial's option: `place --gpu` and `route --router fluva`.

```sh
# 0. The plain run to compare with
pcbcraft place board.kicad_pcb --gpu -o PLAIN.kicad_pcb
pcbcraft route PLAIN.kicad_pcb --router fluva -o PLAIN-ROUTED.kicad_pcb
```

```sh
# 1. Charges: pins of different nets push each other apart, so the nets get room between them
pcbcraft place board.kicad_pcb --gpu --charge 3,1,30 -o CHARGED.kicad_pcb
# 2. Parts at any angle, found with the place; then tracks at any angle too
pcbcraft place board.kicad_pcb --gpu --charge 3,1,30 --angle 5 -o ANGLED.kicad_pcb
pcbcraft route ANGLED.kicad_pcb --router fluva --any-angle -o ANGLED-ROUTED.kicad_pcb
# 3. The placement asked again while routing: parts no track has come to yet are placed again between stages
pcbcraft route CHARGED.kicad_pcb --router fluva --replace 3 --charge 3,1,30 -o REPLACED.kicad_pcb
# 4. The charges as a terrain for the router: a track costs more among other nets' pads
pcbcraft route CHARGED.kicad_pcb --router fluva --terrain 1 -o TERRAIN.kicad_pcb
# 5. A charge factor for each net, raised on the nets a routing left open: a loop of two commands
pcbcraft route CHARGED.kicad_pcb --raise-open Q.txt -o ROUND0.kicad_pcb
pcbcraft place board.kicad_pcb --gpu --charge 3,1,30 --net-charge Q.txt -o PLACED1.kicad_pcb
pcbcraft route PLACED1.kicad_pcb --raise-open Q.txt -o ROUND1.kicad_pcb
# 6. The copper spread evenly over the layers
pcbcraft route CHARGED.kicad_pcb --router fluva --balance 1 -o BALANCED.kicad_pcb
```

- `--charge S[,POWER[,REACH[,EDGE]]]` (with `place --gpu`). `3,1,30` is the one that was measured: on seven
  four-layer boards, two seeds each, the routing after it left 183 links open where the plain GPU placement left 232;
  on single boards it went either way, so try two or three `--seed`s. A short reach (`3`, which is `3,2,4`) did less.
  The charges make the airwires and the tracks longer (a fifth on a small board): that is the room they buy. Where the
  plain run closes every link already, the plain run is the better board.
  It is what `place --gpu` does by itself on boards of up to 170 parts (on 32 boards drawn by people 229 nets left
  open with it, 248 without); `--charge none` leaves it out, and a larger board takes it when asked, slowly.
  Harder than that (`10,1,30`, `30,1,30`) or farther (`10,1,60`) did no better.
  `EDGE` (the fourth number) pushes pins in from the board's edge; it did not help in sum.
  The pins of a net a plane carries (a ground or a supply with a layer of its own) carry no charge: a via joins
  them where they stand, so they need no room among the tracks. The figures above were measured while they did.
- `--angle DEG[,ROUND[,LEAST]]` (with `place --gpu`): parts stand at any angle to a tenth of a degree. Pick-and-place
  machines place at any angle; the board looks unusual, so say so before the user opens it. `ROUND` is how far the
  courtyards' corners are rounded when parts are packed (1 mm): KiCad checks square courtyards and may name
  overlaps at corners, `--angle 5,0` keeps them square. A part turned by less than `LEAST` degrees off its quarter
  turn (2) is left at the quarter turn: a turn that small does not help the wiring and looks like a mistake on the
  assembled board (`--angle 5,1,0` keeps every turn). `--settle 1` turns the parts after the placement instead
  (`--settle 1,4,1,300` shifts them as well). Route such a board with `--router fluva --any-angle`; VINKA's grid
  does not suit pads that stand askew.
- `--yards shared` (with `place --gpu`): the rule of the courtyards. KiCad lets no two courtyards overlap, which
  counts the room round a part twice between two neighbours. Shared, courtyards may lie over one another and no
  pad or body of a part (its pads and what the footprint draws on F.Fab) may stand on the courtyard of another:
  two parts with 0.25 mm of room each stand 0.25 mm apart, not 0.5. That is a third less ground for a small chip
  part, little for a large one. The choice is written to the project beside the board (KiCad's courtyard overlaps
  ignored there), so `check`, `probe`, `route` and KiCad's own check follow it; without a project it holds for the
  run only (`PCBCRAFT_YARDS=shared`). `--yards apart` puts KiCad's rule back. Say to the user what it means before
  using it: less room for the nozzle and for rework by hand, and the fab's own least spacing for assembly still
  applies and is not checked here. The body is the footprint's drawing, not the datasheet's figure.
  Measured on a made-up board of 120 parts, courtyards 64 % of its area, three seeds, with `--charge 3,1,30`:
  airwires 6 % shorter, with the grid router 7 % less copper and 6 % fewer vias, with FLUVA one link open in all
  against six. The same board narrower (72 %): both rules place it clean, shared with 11 % less copper and one
  link open; narrower still (78 %) neither is clean, and the placement holds together only with shared (9 links
  open against 57). On a roomy board few courtyards do overlap, as the placer keeps room for tracks between the
  parts besides: each pair comes a quarter of a millimetre nearer. The GPU packs a box half way between a part's
  courtyard and its core, and the step after it holds the rule itself for each pair.
- `--replace STAGES[,CANDS[,GENS]]` (with `route --router fluva`; `CANDS` and `GENS` are the candidates and
  generations of each asking, 128 and 2, as `place --gpu` has them): it **moves parts**, those no track or via had come to when a
  stage ended, and the output holds the new placement. Never on a board whose placement the user has settled; locked
  parts stay as always. Give `--charge` (and `--angle`) as the board was placed with them. It needs `pcbcraft-gpu`
  and takes several times the plain routing's time. It prints a `fluva: stage` line for each stage: the parts free
  of copper and how many of them moved; the last stage routes the whole board. On the one board measured the tracks
  came out 2 to 3 % shorter with 3 and 6 stages.
- `--terrain W` (with `route --router fluva`): first measurements are mixed (fewer vias and less track on one board,
  two links more open); `1` is the weight to start from.
- `--net-charge FILE` (with `place --gpu --charge`) and `--raise-open FILE[,FACTOR]` (with `route`, any router):
  each net's charge gets a factor of its own, so that the nets a routing could not close get more room round
  their pins in the next placement. `FILE` has a net on a line, `NET FACTOR`; nets it does not name have 1.
  `--raise-open` multiplies the factor of every net left with open links by 1.5, nets a plane carries (GND and
  such) aside, makes the file if it is not there and leaves the other lines alone; it prints a `raise-open` line
  with the number of nets and the largest factor. Place and route again with the same file, each round to files
  of its own. Measured on two boards: an 800-part six-layer board went from 22 links open to 16 in round 2 and was
  worse after (28, 28, 30); a 108-part card went from 2 to 6 open to 1 on three seeds. So: two or three rounds,
  and **keep the best round, not the last**, for the rounds swing. Choose it by open links plus half the clearance
  faults and dangling tracks, or a round with faults wins. Doubling (`FILE,2`) made every round worse on the
  large board: the parts pushed apart ran into others. `route --router fluva --replace … --charge … --net-charge
  FILE` gives the factors to the placements asked while routing; that is not measured yet.
- `--balance BETA` (with `route --router fluva`): before each net a layer costs more the more copper it holds,
  pads and vias counted. `1` evened the layers out on a six-layer card in three placements, with 3 to 7 % less
  copper and 15 to 20 % more vias; the links left open went either way. `3` was too much. Offer it for shorter
  copper or even layers, not for closing links.

Each prints a `note` or a `fluva:` line saying it is a trial and with which numbers. What is not there: the grid
router takes none of them but `--raise-open`, and `explore` and `optimise` do not try them by themselves. In the
app the charge, the angle and the turning in place are fields of *Place*, tracks at any angle and the stages
fields of *Route*; `--net-charge`, `--raise-open` and `--balance` have no fields there yet. If one of them makes a board better or worse, say which board kind and by how much in an issue
(`pcbcraft report`): that is what the trials are for.

## Where does a part fit

`pcbcraft room board.kicad_pcb C12 --near X,Y --count 5` (or `--near U3` for a part's middle, `--near U3.7` for a
pad) lists the nearest places where C12 fits by the board's
rules (courtyards, clearance of its pads to other nets' copper, the edge, keep-outs), nearest first, each with the
`move` that puts it there. Nothing moves. For a part not on the board yet: `--footprint
Capacitor_SMD:C_0805_2012Metric` (or a `.kicad_mod` file). The `nearest` line says why the closest place did not fit
and what is in the way; `--json` gives the same as data. Ask this before moving a part, rather than moving and checking.

A frame is a part that others may stand inside: the walls of a shield round what it covers. pcbcraft takes a part
for one when its courtyard is drawn as a ring (an inner rectangle within the outline), or when it has no courtyard
at all and its pads, all of one net, stand round an empty middle. `check` names them in a `frames` line with the
room inside and how many parts stand there; `room`, `place` and the courtyard check then count a part wholly inside
as clear of the frame (its pads keep their clearance as ever). A shield whose footprint draws one whole courtyard
is taken at its word, as KiCad's own check takes it: draw the courtyard as a ring if parts belong inside.

Parts on both sides: a body takes room on its own side only. On the other side `place` (with `--gpu` too), `room` and
the courtyard check count what comes through the board: a soldered pin, which no part may stand on, and a locating
peg's hole or a thermal via, which only a pad may not lie on. So parts may stand in front of a battery holder or a
module on the back. KiCad's own check does not name a pin that comes out under a part of the other side; pcbcraft
does (`courtyard`): ask whether the pin is cut flush or the part has room under it before moving anything.

A part that serves a pin (a decoupling capacitor, a pull-up) is ranked by its pad, not its middle:
`room board.kicad_pcb C12 --near U1.E5 --pad 1` puts pad 1 of C12 as near the centre of U1.E5 as it fits.
`--clear U1:0.3` keeps the courtyard that far from U1's, to leave the ways out of the pins at its rim free
(`exits U1.E4` shows them). `pcbcraft pads board.kicad_pcb U1 C12.1 /SDA --json` gives where pads are, as data.

## Tracks into pads

A track should leave a surface pad from its middle and along its length, run straight a little way and only then
turn: small parts take solder and heat evenly and stand up less, a radio line goes on without a step, and a pin in a
fine row keeps the most room from the pins beside it. `route` of the whole board first gives every surface pad a
short straight piece out of its middle where it fits, and meets the pad at its end; a net left open so loses its
pieces and is routed again freely. After routing (whole board, `--link`, `--rest`) an entry still from the side
is laid again where there is room. A track from a large pad's middle to a point beside it at a slant is bent once
inside the pad, so that both pieces run along the axes or at 45 degrees (a line laid with `--width` or `--gap`
keeps its run). `--no-axial` (or the habit `no-axial`) turns both off: use it where the
pieces cost more than they give, a dense board left with open links or much longer tracks. `check` names the pads a track
still comes into from the side, at a slant or off the middle line (a wish, not a fault).
`pcbcraft entries board.kicad_pcb [NET…]` lists them by kind with the track's name, and `--fix` lays each again
where there is room, refusing the whole if anything would break. Round pads, pads narrower than their track (a
supply track or pour) and pads with a via in them are not asked of. A square pad, and one nearly so (the pads of
0402 and 0603 parts, the shorter side at least 0.8 of the longer), may be left along either of its axes.
`--fix` leaves an entry whose first piece carries a branch or a via part-way along, and one with no clear way
for a short straight piece and one turn; those are moved in KiCad or the net is laid again (`route --link NET --anew`).

## How a hand would rate it: style

`pcbcraft style BOARD` measures how the copper looks beside boards routed by hand, in figures that do
not grow with the board: signal vias for each link, the detour of the nets joined with track, corners of
90 degrees or sharper for each 100 links, copper at odd angles, copper with no track of another net
alongside (surface-mount boards: a hand lays rows of pins out as a bundle), turns for each 100 mm, pads
entered from the side, copper on the other side than the parts' leads ask (two layers: a hand routes a
board of leaded parts on the back) and the share of a filled plane outside its largest piece. Each is
scored 0..1 against the range the hand-routed boards of a corpus fall in, and the board gets 0..100
(`--json` the same as data; fill the planes first, or that figure is left out).

It is a measure, not a rule: the check says whether a board can be made, the style which of several
that can be made a designer would sooner have. `explore` and `queue --rank` use it so: results alike in
faults and open links are set in order by their style (whole points), then by copper. A board with links
open has its style printed with a note, and is not to be compared with one joined in full. Read the
figures with the lowest scores to the person: they say what to work on (`tighten` for corners and odd
angles, laying a net again for its detour, the planes when they fall into pieces).

## Pulling the copper tight: tighten

A router leaves copper that is whole and legal and still not as a hand would lay it: a run that goes out of its
way and comes back, a corner of 90 degrees or sharper, a track that leaves a pad at a slant or beside its middle,
a piece laid twice, a track laid beside another of its own net. `pcbcraft tighten BOARD [NET…]` puts these right
where the copper lies, in about a second on a board of a hundred parts. `route` (whole, `--link`, `--rest`) and a
`move` that routes run it themselves on what they laid, when the board checks no worse for it (`--no-tighten` to
see the copper as routed); the copper the board had before, pairs, nets held to a length and lines laid with
`--width`/`--gap` are left alone. Run it yourself after copper is changed otherwise, before `widen`, `fill` and
the checks, and whenever the person says "tidy the tracks", "straighten the corners",
"the tracks leave the pads badly" or points at such a place in a picture. It works stretch by stretch, a stretch
being the copper of a net from one point that holds it (a pad, a via, a branch) to the next:

- **Copper that joins nothing more** is taken away: a piece lying on another piece of its net or wholly on one
  of its pads, a stretch running
  along other copper of its net between points that are joined without it, a loop that leaves a pad and comes
  back into it or over it. The dead end this leaves is cut back to where something holds the track.
- **A short joint goes**: the piece of a tenth of a millimetre or so, at any angle, by which a track met the
  straight piece out of a pad that stands off the routing grid. The two pieces it joined are drawn out to where
  their lines cross, or the way out of the pad is laid again; the sharp corner at the pad goes with it.
- **A detour is cut short**: from a corner, or a point along a piece, one straight piece goes on or 45 degrees
  aside to where it meets the stretch again, when that is shorter and keeps clear. The corner of 90 degrees
  between two pieces is cut the same way.
- **A corner sharper than 90 degrees** is taken out of the run in turns of 45.
- **An entry is laid along its pad**: a track that leaves a pad longer than it is wide at a slant, from its side
  or beside its middle line is laid again from the pad's middle along its length, straight to at least 0.2 mm
  past the pad's end, out of the part where there is room and into it otherwise, and joined to the stretch by
  one piece. The two pads of a small part then have their copper the same way round, which is what keeps one
  end from lifting in the oven (a part standing up, "tombstoning", comes of the two ends taking heat and solder
  unevenly). A right angle into the pad is not always to be had: where there is no room the entry stays and
  `check` names it.

It routes nothing: every stretch stays between the same two points, on its layer, and the copper of other nets
is not moved. New copper keeps the clearance, and the distance two classes wish to keep apart (an entry among
the pads of other classes, where the pads themselves stand nearer than the wish, keeps the clearance only).
Locked copper stays, and so does a piece that something of its net touches part-way along. A stretch that was
widened (`widen`) and is laid again is widened again where it then lies. A net that would cost a link or a
clearance when pulled tight keeps the copper it had, and the line `as it was` names it; the other nets keep what
they gained (`given_back` in `--json`). Lay such a net again (`route --link NET --anew`) if its corners matter.

- Read its line to the user: `tighten N net(s): … detours cut short, … corners eased, … entries laid along their
  pads, … pieces … taken away; copper A → B mm`, and `corners sharp A → B, right angles A → B`. `--json` has the
  same figures and `entries_left`.
- What it leaves has no room where it lies: an entry between two fine pins whose own tracks stand in the way, a
  corner in a tight pass. That is a matter of placement or of laying the net again (`route --link NET --anew`,
  then `tighten` once more), not of running it twice.
- On a board with filled zones fill again afterwards (`pcbcraft fill BOARD`) and check with KiCad
  (`pcbcraft check BOARD --kicad`).
- After `optimise take` or `optimise --now` (below) run it too: laying nets again brings the same small faults
  back.
- In the app the Optimise step does this after its re-routing, and on a board routed elsewhere it does this only.

## Wide tracks and small pads

A net whose class is wider than one of its pads (a supply at 0.6 mm into a QFN pin 0.25 mm across) leaves that pad
through a neck as wide as the pad (never narrower than the default track), long enough that the class's track fits
at its end; the rest of the net is routed at the class's width. This holds for every class, the default one too: a
default track of 0.4 mm into a pad 0.35 mm across gets a 0.35 mm neck, and no track wider than a pad ends on it.
The neck leaves a long pad along its length, past its end, and only there turns aside to the routing grid, so that a
pad between grid lines is left as cleanly as one on them. Narrow is acceptable there and nowhere else. When a
fine-pitch part has many such pins, the wide tracks have no room to spread and links stay open round it: make room
(move its neighbours out) or, often easier, pick a package with a coarser pitch, or one with spare pins so that the
used ones can stand apart. Where a board has track narrower than its class for other reasons (routed with an older
version, or by hand), `pcbcraft widen BOARD [NET…]` widens its tracks where they lie: each track is cut
into pieces of 1 mm (`--piece`), and every piece grows towards its class's width (`--to MM` for another) as far as it
keeps its clearance to the other nets' copper, the edge and the keep-outs, and the distance two classes wish to keep
apart. The run comes to the class's width; what stays narrow is the piece on a pad smaller than the width (it grows
to the pad's width, no wider) and a pass too tight for more: the necks. Two runs side by side grow together and
share the room. Nothing is moved, locked tracks stay as they are, and the whole is refused if the board would check
worse.

- When: after routing, when `check` has the line `widths … mm
  narrower than the net class's width, in N stretch(es) (necks)` (`check --json`: `necks`, `narrow_mm`).
- Pull the copper tight first (`pcbcraft tighten BOARD`): a run is widened where it lies, so it should lie
  well before it grows, and an entry is easier to lay along its pad while the track is narrow.
- On a board with filled zones fill again afterwards (`pcbcraft fill BOARD`) and check (`pcbcraft check BOARD
  --kicad`): the wider tracks take room from the pour, and a pour cut in two shows as an open link only then.
- Tell the user what stayed narrow and where it matters (a long run that is still thin because it passes between two
  others): more room there is a matter of placement or of another layer, not of `widen`.

## Vias by pads, on boards routed before 0.0.3

`check` counts "via by pad": a via of a pad's own net so near the surface pad that its paste runs into the hole
(0.1 mm, 0.25 mm with open vias; 0.1 mm lets the usual dog-bone via stand between four balls of a 0.8 mm field,
and the fab's least web of solder mask is asked before production). The router keeps that gap since 0.0.3 (1.12.2026); a board routed before it can
have a hundred of them, mostly ground. Lay the nets the check names anew, the rest untouched:
`pcbcraft route BOARD --link NET --link NET … --anew` (on PGM2023: ten nets, 8 s, 102 → 0, nothing open, no new
errors). Show the change with `pcbcraft diff` before it is committed.

## The schematic changed after routing

Do not make the board anew. `pcbcraft update BOARD` lists what differs from the schematic in the board's terms; show
the list to the user. A net most of whose pads go to one new name is renamed and keeps its copper, though a pin
left it. `pcbcraft try update BOARD` does the whole of it on a copy and tells the copper and links it would cost. `pcbcraft update BOARD --apply` writes it, takes up the copper of the changed pads only as far as the nearest via or
junction (the run beyond, shaped by hand perhaps, stays) and names the nets it opened on its `next` line;
`pcbcraft route BOARD --link NET …` with exactly those, then `fill`, `check`. A change it could not make (a footprint in
no library, a part on the back) is a `not done` line, the part and its copper stay, and the exit code is not 0. A new part waits
beside the board: `room` finds it a place, `move` puts it there. Show the result with `pcbcraft diff`.
A part the symbol marks "do not populate" (or back to populated) is a line too (`not fitted`, `fitted`), as is one
the symbol keeps out of the bill of materials: no copper changes, but the BOM and the placement list do.
A via of a particular size: `copper --via NET:X,Y:0.45/0.3`, or `NET:X,Y:like` for the size most of the net's vias not of the class's size have (the router's pad-to-plane vias).

`route --rest` and `route --link` keep the wishes of the classes as the full routing does: a net laid again keeps
apart from the copper that stays, pads too, where there is room. Where it could not, a `near` line after the check
names the two nets and how long a track of one runs nearer than wished to copper of the other, a track, a via or a
pad (no fault; `--link NET --anew` may find a way further off, or the pins simply stand side by side). `check`
prints the same lines for the whole board: they are what KiCad's own check lists as clearance warnings of the
"pcbcraft apart" rules. A `skew` line names a matched pair or bundle that the new copper has put out of
its range: `pcbcraft tune BOARD` brings the lengths together again. Look for both after a `make-room
--clear-copper`, which takes up every net's copper near the chips, the analog and the paired ones too.

After a failed `route` the lines under a net tell what holds each open pad and what to do, in this order. A
`via NET at (X, Y) joins nothing but its plane … copper BOARD --drop v.xxxxxx` line names a via of a plane's net
that meets no track and no pad: what a pad left behind when a change of the schematic took it off that net (a shunt
put before a supply pin), or a via that stitches the plane. Look at it (`render --at X,Y`), drop the ones that stand
before the pin, then `route --link NET`: that is often all it takes. A "to free it" line names the nets whose tracks
wall the pad in, to be laid again with `--anew`; "after the via: … if the pad stays open" gives both steps, the plain
`--link` first. "RS6 stands in the way out of pad IC7.28, pad IC7.29" names a part in the room where the vias of
this pin or the pins beside it go: where three pins in a row find room for one via, no order of routing and no
`--anew` gets them all out, so move the part first (`room BOARD RS6`, `move … --no-route`, then
`route --link open` with the pins' nets `--anew`). "does not free it" means no routing helps: a pad of another part stands in the way, so the part is
moved or the copper drawn by hand. A pad its own track already leaves is not listed. A net with a zone (GND, a
supply plane) is never among the nets to lay anew and `--anew` leaves its copper alone: its vias
to the plane would go with it. Move that one piece with `copper --drop` or `--move`. A net "taken back" (its new
copper brought a fault) has the copper it came with again, or says that it is left without; its line gives the
count as the board now is.

## Track ends that lead nowhere

`check` counts "dangling": a track end that touches nothing of its net, no track, via, pad or zone (KiCad's
`track_dangling`). `move` and `route --link` take up such stubs of the nets they worked on, and say so on a `tidy`
line. A track that another meets part-way is cut there and only the piece beyond goes; a net that the tidy leaves open
again is named on an `open again` line and the call fails. A stub left from older work or from KiCad goes with
`pcbcraft route BOARD --link NET`, which tidies that net. `pcbcraft check BOARD --kind dangling` lists every one, not
only the first among the other faults (`--json` the same).
A board with zones not poured reads them by their outlines; KiCad's own check wants them poured (`pcbcraft fill`).

`check` also prints `support` lines, the farthest first (`--json`: `support`): a part that serves a chip standing
too far from the pin it serves, and a chip's supply input with no capacitor near. Pin types (supply input, output)
come from the board, else from the schematic beside it (`BOARD.kicad_sch`); without either, from the net names.
- A capacitor to ground serves a crystal on its net (a load capacitor, 6 mm), else a regulator's output on its
  sheet (an output pin, or the far end of a switcher's inductor) or the supply inputs of the chips of its sheet on
  its net, whichever is nearest: 5 mm for 0201–0603, 10 mm bigger, 3 mm for 100 pF or less at a radio chip. A sense
  input (INA's Vin±) serves nothing.
- Which chip, when several on the sheet feed from the rail: a `Serves` field on the capacitor (`U38` or `U38.16`)
  says it; else the chip whose pin on the net is drawn nearest the capacitor in the schematic. The line says which
  ("its Serves field", "its chip by the schematic"); `place` pulls it to that chip. When the schematic is drawn
  otherwise, move the capacitor symbol by its chip (`pcbcraft schematic set FILE C158 --at X,Y`) or write the field
  (`pcbcraft schematic set FILE C158 --field Serves=U38.16`). `check` and `place` read the schematic beside the
  board, so the field counts at once; `pcbcraft fields BOARD` (or `update --apply`, which brings the fields too)
  writes it onto the footprint as well, for a board read without its schematic. A chip not fitted (DNP) is not
  taken as the owner while a fitted chip is on the rail, and gets no "no bypass" line.
- A crystal wants to be within 8 mm of the chip pin it drives.
- "U6 pin 16 VDD33 (+3.3V) has no bypass capacitor within 5 mm": every supply input wants one of its own.
Distances are pad centre to pad centre. Tens of mm is a part left where it was put; a few mm over can be the
tracks' room, weigh it with the user.

`place` pulls each such part to its pin (`--tie X`, default 3; 0 = no pull) and, after making room, fetches the
ones left behind back to the free spot nearest their pin. On a board that is placed already, or routed, do not
place it all again for that: for each line, `pcbcraft room BOARD C59 --near IC7.21 --pad 1 --within 5` (the pad on
the served net) gives the spots and the `move` that puts it there; `move` gives it its tracks back.
When `room` finds no spot because the area round a chip is full (a crystal or a shunt beside the board, capacitors
two chips away), `pcbcraft place BOARD --make-room IC4,IC7 --radius 6 [--clear-copper] -o TRY.kicad_pcb` takes the
small parts within the radius off, with what serves those chips wherever it stands and what waits beside the board,
and puts them back one at a time by their pins: crystals, then capacitors (the one held nearest its pin first, a
radio bypass before a bulk one; then the big ones), then the rest where they stood. A capacitor is sought within
the distance `check` wants of it first; one that finds room only farther out is named (`too far`). Shield clips and
other small parts that are not passives are named when freed (`freed too`): lock what must stay. Every other part stays and so does its copper; `--clear-copper` takes up every net's copper within the
radius as well, so that the parts can come right up to the chips. Parts on nets of a class kept to its layers or
without vias (RF lines and their matching) stay, with their copper, so that the line keeps its one way out;
`--free-rf` frees them too. Locked parts never move; they are named when they stand in the area. `room` (and so
`make-room` and what you `move` to its spots) keeps the way out of a chip's pads free of parts not on the pad's net:
for a pad on such a net 1 mm of lane, and for every edge pad of a chip of fine pitch (0.65 mm or less) room for a
via right outside the pad, for two rows of vias where the pins are closer than a via and its clearance (0.4 and
0.5 mm pitch with the usual via: every other via stands a row further out). A refused spot says "the way out of
pad IC7.28". A part placed before this rule may stand there still: a failed `route` names it. `pcbcraft lock BOARD J1 J2` or `lock BOARD J1,J2` locks parts by name (a name that matches no part is an error, nothing is locked); `pcbcraft lock BOARD --net-class RF` locks the parts on a net class's nets. Then `route TRY --link open`, `check`, and compare
with the board before (`pcbcraft diff`): keep it or drop it.

A dense board (a small card that is nearly all courtyard) is seldom placed from nothing: annealing heaps the small
parts on the chips. Place the chips, connectors and the parts at the edge first, by hand or where an earlier
revision has them (`move`, then `lock`), set the rest near where they belong, and then
`pcbcraft place BOARD --from-here [--radius 2] -o TRY.kicad_pcb`: only the small parts that stand in one another's
way (courtyards, pads too near) and those within the radius of them are put back as `--make-room` does, by the pins
they serve; everything else stays. Chips that overlap one another are named and stay: move them first.
Two locked parts whose courtyards overlap were put so on purpose and are not counted as in one another's way,
nor is a part inside a frame. To put the parts of such a board on the routing grid and move nothing else, use
`pcbcraft snap BOARD`, not `place --from-here --snap`.

## A small change to a routed board

When the user wants one part elsewhere on a board that is routed, do not route the board again:
`pcbcraft move board.kicad_pcb REF --by DX,DY` (or `--to X,Y`, `--rot DEG`) takes up the runs that lead to that
part's pads, back to the nearest junction, via or pad, and routes only those again: the rest of its nets stays. A refusal names what the part would lie on; tell the user, do not force it. Two parts that
are to change places: `pcbcraft move board.kicad_pcb TP60 --swap TP93` does it in one step (each keeps its own
turn), where a move of either onto the other would be refused.

## Links missing on a routed board

When a routed board has a few connections open (a schematic change, tracks taken off by hand), do not route it
again. `pcbcraft route board.kicad_pcb --link NET` (or `--link U1.12` by a pad on it, `--link open` for every open
net, several `--link` at once) adds what joins those nets up and touches nothing else: their own copper stays and is
built on, every other net's copper stays where it is. Bound it with `--avoid X1,Y1,X2,Y2` (keep the new copper out
of a rectangle) and `--on F.Cu,In1.Cu` (only those layers; one layer means no vias). Its output gives, per net, the
links open before and after, the pieces kept and what was added. No `probe` is needed first. On a board outside the workspace
name the output with `-o` (the project file goes along); a refusal comes before any routing. `--rest` is the older, blunter way: it lays every
net with something open again as a whole. `pcbcraft check
board.kicad_pcb --json` lists each open link with its net, both ends and the pad at each end; look at a spot with
`pcbcraft render board.kicad_pcb --at X,Y --radius R --net NET -o spot.png`. `pcbcraft exits board.kicad_pcb U1.45`
gives the ways out of a pad: per layer and direction, how far a track of its width gets and what stops it (a failed
`route` prints this for the pads that are walled in). A pad walled in by other nets' copper cannot be reached without
moving that copper: report which copper, rather than take other nets up.

To show what a run changed, keep a copy of the board before it and compare:
`pcbcraft diff before.kicad_pcb after.kicad_pcb` (each with its `.kicad_pro` beside it, or rules are not compared) lists moved parts and, for each net whose copper differs, the pieces
kept, new and gone, and how many nets kept their copper as it was (`--json` with every piece and its place, exit code
1 when they differ). `--svg diff.svg` draws it for a person: new copper green, gone copper red, moved parts as arrows.
`pcbcraft diff BOARD [FROM [TO]]` does the same for two states of one board out of git: FROM and TO are anything git
names (HEAD, HEAD~1, a branch, a commit), `point:N` or `work` for the file as it lies; the defaults are HEAD and work,
what is not committed yet. The changes are gathered into places (the JSON's `places`, the text's `place` lines), and
`-o diff.html` writes a page a person reads as a diff of code: each place as a detail before and after, the change
picked out. Show a person what you changed this way rather than in words, after a change and before a commit. In VS
Code, **PCBCraft: What changed on the board** gives that page for any commit of the board.
In VS Code the person can press **Show Claude** on the board's tab: a note `look-….md` and a picture `look-….png` of
what they see come into the chat (in the board repository's `.git/pcbcraft/look/`). Read both: the note names the
board, the parts they picked with where they stand and the net; the picture shows what they mean. Answer about that
place, and change the board with pcbcraft; the tab draws the file again when it is written.

To show the person places on the board rather than list coordinates, mark them: `pcbcraft highlight BOARD --at
X,Y[,R] --label TEXT …` (labels pair with the --at in order), `--parts J7,U4`, `--nets /SDA,/SCL` (they glow), or `--check courtyard` (clearance,
via_pad, all) for what the check finds; `--title` heads the list. The tab draws numbered rings and outlined parts and
lists them, a click takes the view there. Marks stay until set anew; `--clear` when done. While you work, the tab
also shows by itself where each pcbcraft command works (its --at, parts, nets), so the person follows along.

When the person asks for a part by what it does ("the part that drives the LED", "where does the reset go", "which
pin reads the button"), find it from the wiring and show it rather than guess from names:
- The LED, button or connector itself: `pcbcraft pads BOARD --json` gives parts, pads and nets; the value
  and footprint say which part is an LED (`pcbcraft fields BOARD` for the values).
- `pcbcraft follow BOARD D3` follows each of its pins along the net, through parts of two pins in series (the
  resistor), to the pins at the far end, naming the pin as the schematic does: `D3.1 → /LED_K → R5 → /LED_DRV →
  U1.12 PA5`. That pin is what drives it; supplies and grounds end a way. `--show` lights the part, what is in
  series, the far end and the nets on the board in the editor, and moves the view there.
- Answer in a sentence with the chain, and mark what else you name with `highlight --parts --nets`.
The person can do the same in the tab with **Cmd-F**: `R5`, `10k`, `gnd`, `U1.PA5` for a pin, `>D3` for what a
part is wired to.

For a pull request, `--pictures DIR --markdown FILE --picture-url URL` writes a picture of each place and a comment
that shows them; `ci/board-diff.yml` with `ci/board-diff.mjs` does it in GitHub or Forgejo Actions on every pull request
that changes a board.

## A bundle led by hand: corridor

A router takes each net the shortest way it finds, one by one. When the person says where a group of nets should
go ("take the data bus round the left of the regulator", "the row from J3 goes up along the edge"), or a bus came
out scattered over the board, lead it:

```sh
pcbcraft try route widget --link D0,D1,D2,D3,D4,D5,D6,D7 --on F.Cu --corridor 9,7.75,14,7.75,14,17,32,17
```

`--corridor` is a path in millimetres on the board, X1,Y1,X2,Y2,…, a point at every turn. It starts two or three
millimetres in front of the pads at one end (in front of the pads nearest the path, where a part has rows one
behind the other), about at the middle of their row, and ends as far in front of the pads at the other. Make
the last leg at each end a straight one of a few millimetres, in line with the pads' row and level with its
middle: the bundle fans out to the pads along it. Put the turns before it; a path that comes to the pads at a
slant gives a ragged fan. The bundle is about (track + clearance) × nets wide, 0.4 mm a net with KiCad's
default rules; the `bundle` line gives it exactly (`pcbcraft pads BOARD` lists where the pads are; `render --at X,Y` shows what stands between).
The nets are laid along it as one bundle, side by side at their classes' widths and clearance, in the order of
their pads at the first end, corners cut, fanned out towards the pads at both ends; the router joins the ends to
the pads. `--on` names the layer. When more nets than fit side by side in the corridor are given, and `--on` names
more layers (`--on In1.Cu,In2.Cu`), the bundle is cut across where the pads stand at the first end, as many on each
layer as share out evenly, each part laid on its layer (a `layers` line tells the cut); the router joins the ends
with vias where a pad is on another layer. The nets' old copper is taken up first, as with `--anew`.

To have the whole bundle go on on another layer at one place, give that place, `--change-at X,Y` (a point on a
straight leg of the path, with room either side), and two layers, `--on F.Cu,B.Cu`: the bundle runs on the first
up to there and on the second after it, a via for each lane. Where the pads at both ends stand in one order the
vias stand in a row across the bundle, the lanes spread out to pass between them and every other via a step on;
where the far pads stand in another order (a connector on the back, the other way up) the vias stand in a line
along the bundle and the lanes cross over there, each going over or under the vias before its own, so that
neither layer has a crossing. A `change` line tells which and how long it is (a row a few millimetres, a cross
over about a millimetre a lane). An order one change cannot reach is refused, with the reason: two corridors,
or the far end left to the router. The change spreads wider than the bundle; a corridor too narrow for it is
refused with the width it needs.

A part of these nets that the path passes on its way, not at either end (fly-by: memory chips on an address bus,
a row of connectors), is a tap: the bundle is laid from end to end past it, and each pad of the nets on it gets a
via on its own lane right across from the pad and a straight stub to it on the pad's layer, the lanes spread out
by the part where they stand too close for the vias. For that the bundle goes on a layer the pads are not on
(`--on In1.Cu,F.Cu`, the bundle's layer first). A `fly-by` line per part tells how many pads got a stub and the
longest; a pad a straight stub cannot reach is joined by the router after the bundle (`taps` and `stubs` lines).
A pad left outside the corridor on purpose is not a tap.

- **The path says where the bundle should go, the corridor's width how far from it it may.** Left out, the width
  is twice the bundle's with its clearances, which always holds the fans at the ends; `--corridor-width` gives
  more (a narrower one than the fans need is refused, with the figure). Inside it the path is moved where that
  helps: its ends to the middle of their pads (the end leg moved over whole, or slanted over just before the fan
  where something stands beside it), and any leg aside to get clear of a via, a pad or a track of another net,
  the least that frees the way. A `fitted` line gives the path the bundle took. Lanes that so come in line with
  their pads go on straight into them. So a
  rough path is enough, also on a routed, dense board (four layers, three nets past a via and two pads: 0.35 mm
  aside, a second in all). When no leg moved inside the corridor frees the way, the refusal names what stands
  there with its place: widen the corridor, lead the path another way, or lay those nets again afterwards.
- Read the `corridor` and `bundle` lines before the result: how many tracks fit side by side, the order of the
  lanes, the parts at the ends. `crossed` names nets whose pads stand in another order at the far end: they must
  cross there, which one layer cannot do. Turn the part, swap the nets where the part allows it, or lead those
  nets on another layer in a run of their own.
- The lanes are laid before the routing, so the net lines count them: "its N piece(s) kept" are the lanes, a
  lane is one more piece to join, and a net whose lanes went straight into both its pads is "whole already".
- A refusal of the path's shape says what to change. "The first or the last leg is too short": start the path
  farther from the pads. "Turns too sharply" or "no room to turn" at a place: the legs there are short for a
  bundle this wide; make them longer, or put that turn farther from the pads.
- A pad of these nets no farther from the path itself than the corridor is wide (twice as far as the corridor's
  edge) is taken as the bundle's, listed among the parts in the `corridor` line, and joined in the same run. One
  farther off (a test point, a pull-up) is named in a `note` before the run and in a `left` line after it, and
  the command ends with 1, as whenever a link of the nets named is open (other nets' links do not count): `route widget --link NET` joins it afterwards and keeps
  the bundle (with `--on LAYER` where it should stay on the bundle's layer).
- A corridor that came out well is kept with the project by `--name NAME` on its run: the board's whole routing
  (`route widget`, and Route in the app) lays the kept corridors first, as they were laid but with the whole
  routing's own settings (`--grid`, `--router`, `--clearance`), and routes the rest round them, as one run with one
  restore point; `pcbcraft corridors widget` lists them, `--remove NAME` lets one go, `route widget --no-corridors` leaves them
  out once. Keep the corridors of a bus before trying whole routings, so that each try keeps the bus's way.
- Judge the result by the picture (`render --at X,Y` at each end) and by the `copper` line: a bundle that came
  out well has no acute and few or no right-angle corners. Many right angles at one end mean the lanes step
  sideways into their pads: the corridor was too narrow there to meet the pads' middle; widen it. An acute
  corner, jogs or a lane dipping in a V at one end mean the last leg came to the pads at a slant or too short:
  end the path with a straight leg in line with the pads.
- Out of a ball field (BGA) the path may start inside the field, in an empty row or between the balls, where
  there is no room for a fan. The lanes are then ordered by how each net gets out from its ball to the path
  between the other balls, and led on to their balls there, so nothing of the bundle is left to untangle. Where
  the balls at the other end stand in another order (`crossed`), that end is left to the router.
- Lead the widest and the fastest groups first, each on a copy (`try`), and keep what reads well.

## Impedance lines: radio, USB, Ethernet, fast signals

A line that must keep an impedance is laid by you, step by step, with the command line; the autorouter does not
know what such a line needs. What each kind asks:

| Line | Impedance | What matters most |
|---|---|---|
| Radio (antenna, RF chain) | 50 Ω single | short, one layer, no vias, whole ground under it, ground vias beside it |
| USB 2.0 high speed | 90 Ω pair | the two tracks together, the same length, whole ground under them |
| Ethernet (after the magnetics) | 100 Ω pair | as USB; keep it apart from the rest |
| Fast single-ended (LVTTL, clocks, SPI over a few cm) | about 50 Ω | whole ground under it; a series resistor at the driver; short |

The steps, in this order, before the rest of the board is routed:

0. **Which pads it joins.** `pcbcraft line BOARD NET` lists the pads on the net; if they are not what you were
   told (the radio's pin, the connector), ask before laying anything.
1. **The build-up first.** The width comes from the layers: `pcbcraft calc BOARD` shows them; set the board's real
   build-up (`pcbcraft layers`) if it still has KiCad's default.
2. **Ground under it.** A whole plane on the layer next to the line's: `pcbcraft planes BOARD --net GND`.
3. **The width.** `pcbcraft calc BOARD --z0 50` (with `--coplanar GAP` when ground runs beside it on its own
   layer; a pair: `--diff 90 --gap GAP`). Use the width for the line's layer.
4. **A neck where a pad is smaller than the width.** Lay the short narrow piece from the pad yourself:
   `pcbcraft copper BOARD --track F.Cu:0.2:RF_OUT:X1,Y1;X2,Y2`, only as far as the full width does not fit.
5. **The line, alone.** `pcbcraft route BOARD --link RF_OUT --width 0.37 --gap 0.3 --on F.Cu` (one layer: no
   vias). `--anew` lays a line again that was routed before; necks out of pads stay, and the line continues from
   their free ends. Where a pad stands off the routing grid the end jog is taken out ("straight"). A new fault
   the line would bring is refused: the net is taken back and named ("taken back"), so look before going on.
   A class with `"layers"` or `"vias": 0` keeps every route of its nets there, without `--on`. A pair: each of its two nets the same way;
   `pcbcraft line BOARD USB_DP USB_DN` says how far their lengths part (mm and ps), `pcbcraft tune` matches them
   (the matches come from the classes). Better for a pair: `pcbcraft route BOARD --pair USB_DP,USB_DN --width W
   --gap G` lays the two side by side at that gap all the way, changing layer only together through a via pair,
   and into the pads at each end. Where an end's two pins stand far apart (a jack with them in two rows, another
   pin between), the pair comes side by side to the front of the part and each line goes its own way to its pin
   from there (a fan-out), at the pair's `--width` and `--via`. Out of a ball field (the strobe of a DDR lane,
   two balls rows apart) the fan-out goes down through a via in each ball and runs between the balls below,
   leaving every other ball that has no way out yet the room for its own via, so lay the pair before the
   lanes round it (`--in-pad` names the two balls). It is refused, with the reason, where the pair would cross (pins the other way
   round at one end; where an end fans out the two lines cross there instead, each on its way to its pin through
   vias, as the strobes of a DDR lane often must), has no room, or a line of the fan-out finds no way to its pin. Nets with more pads than two (a
   terminating resistor across the pair, a probe resistor) run as a pair between the two parts with a pad of each and
   the most pins, the chips; the other pads are joined to it afterwards by plain tracks (the `ends` line names them).
   When a pair is laid again and comes out worse than before, nothing is written. Its centre line is as wide as both tracks and the gap: lay pairs (but for the strobes of a DDR byte lane,
   which go with their byte's bundle, see the ddr skill) before
   the rest of the board, like radio lines, and `route --link open` after.
6. **Ground vias beside it.** `pcbcraft fence BOARD RF_OUT --pitch 1 --gap 0.3`: a row on each side, each via
   checked against the copper around it and standing in ground, the others left out and counted by why. A pitch of
   1 to 2 mm is enough far above 2.4 GHz. Run it again after the rest is routed (step 8): places that were free
   may be taken, and new tracks may have left room; it adds only where there is none yet.
7. **Look at it.** `pcbcraft line BOARD RF_OUT` gives its length, its widths on each layer with the impedance each
   gives there, its vias, where the ground under it is broken and by what, and the longest stretch with no ground
   via beside it (`--json` the same as data). A break under the line is fixed by moving what cuts the plane
   (`exits`, `room`, `route --link NET --avoid …` for the crossing net), not by living with it.
8. **The rest around it.** `pcbcraft route BOARD --link open` routes everything else and leaves the line as it is.

Say plainly what the tool did not do: a ground pour beside the line on its own layer is drawn in KiCad for now;
the placement of a matching network is the person's.

## Sense lines (Kelvin)

A line that reads a voltage where the current does not flow: from a header pin, an ADC input or a current-sense
amplifier to the pads of a shunt, a supply's remote sense to the load. `pcbcraft route BOARD --sense J1.1:R1.1,J1.2:R1.2`
lays each from the first pad to the second, a pad of the same net, touching no other copper of the net on its
way: it keeps the net's clearance from it as if it were another net's, and comes into the second pad by a short
stub from the side away from where the net's own copper comes in. What joined the first pad to the net elsewhere
(a `route --link` to the nearest supply track) is taken up. The line is locked: later `route`, `tighten` and
`optimise` leave it, and laying it again needs it taken up first (`copper --drop`). `--width` sets its width
(the net's class otherwise), `--on` and `--avoid` keep it to layers and out of places as with `--link`.

- Lay sense lines after the supply copper, before `route --link open` and the rest, so they find room.
- A zone of the net on the line's layer pours up to the line and joins it: the line says so (`zone …`); keep the
  zone off the line with a keep-out, or lay the line on another layer.
- "no side free": the pad is boxed in by copper; move the supply track off one end of the pad, or lay it wider
  somewhere else first.

## Net classes


Which nets are pairs, radio lines or supplies, and how wide each must be, is decided before routing; which parts
are analog, fast digital or radio, and must stand apart, before placing. That is a job
of its own with its own skill: `skill/netclasses/SKILL.md`. Do it when the board has anything beyond plain signals
(a USB connector, an antenna, a regulator, a converter), and before `place`: the classes are in the project file
and on the footprints from then on.
The board's make-up (layers, build-up, planes, the direction per layer, default rules, tented vias) is set up with
the user in its own skill too: `skill/board-setup/SKILL.md`. `pcbcraft info` shows it.
Which parts are placed together (a regulator with its capacitors, a connector with its protection) and which
connectors stand at which edge is agreed with the user before placing too, with its own skill:
`skill/placement-groups/SKILL.md`. `pcbcraft groups BOARD` proposes them with the reason for each part; what is
agreed goes into the schematic as the fields `PCBCraft Group` and `PCBCraft Edge`, which `place` follows and the
app shows on the schematic and the board.
Under a chip that isolates two circuits (a digital isolator, an isolated transceiver or supply) the strip between
its two sides stays bare: tracks and vias go round it on every layer. It is known by a ground of its own on each
side that nothing joins (a net tie, 0 ohm, a ferrite bead, a transistor); an analog, digital or power ground (GNDA,
DGND, PGND) beside GND is not taken for one. A part that isolates without two grounds (an
optocoupler, a relay, a transformer) gets the field `PCBCraft Barrier` = `yes`, and `no` lets a chip be routed
under all the same. Copper already there is no fault, but `check` names it in an `isolation` line. Zones are not
kept out: how near each circuit's zones come is the designer's to draw.
A board that leaves links open after a fair try is not tuned for hours. `route` ends with `cure` lines that sort
the open links by what would get them routed, and each kind has its own answer: `fill` links need only
`pcbcraft fill`; `walled` links have a pad with no way out on its layer past pads and locked copper (`pcbcraft exits BOARD REF.PAD` says by
what) and want room by that pad or a via beside it or in it (`route --learn`), and more layers will not help
them; `room` links are short of room, which is what layers cure. For those, first find the layer stack-ups the
board routes on (a plane layer opened to tracks, inner layers free in direction, two layers more), each on a few
placements through the queue, show them and let the user choose or hone the cheapest:
`skill/stackup-search/SKILL.md`. Two more layers often cost a little a board against days of work by hand, so
say that choice early, with the fab's price for both layer counts when the user has it; pcbcraft does not know
the fab's board prices. The other choices to put beside it: a larger board, parts in packages that are easier to
route, another placement, other roles for the layers.
Two options do the trying in one run, and say in the line `cost` and the board's notes what was taken and why:
`route BOARD --grow 20` makes the board larger by up to 20 % where links are short of room (the size must be free:
ask), and `route BOARD --layers-to 4` (or 6) adds copper layers two at a time. Ask which of the two the user can pay
for and try that one; both together take twice the time and seldom finish more boards. From two layers to four
finishes many boards, from four to six mostly leaves fewer links open. Neither helps `walled` links.
The heat pad under a chip (an exposed pad on ground) needs nothing named: the router goes down through a via in it,
and once all is routed it gets more of them to the plane or pour of its net (the line `heat`; `--no-heat-vias` leaves
them out). They are open vias and cost nothing; for a chip that gets hot hold their number against its datasheet.
Where links stay open and the project's least track is thinner than the default class, the router tries that class thin
and widens it after (the lines `thin` and `widened`; `--no-thin` leaves it out). Look at the line `widths` of `check`
then: a supply left thin over a distance wants a net class of its own, which is never thinned. A project whose least
track equals its class allows none of this: for a chip at 0.4 or 0.5 mm ask whether the fab's least may be used.
A product that must pass EMC tests (anything sold with a cable, a clock or a radio) has its design conditions
gone through with the user before placing and checked after routing: what it must meet, where its noise comes
from and gets out, reference planes, return current, edges, clocks, regulators, every connector, reset lines,
footprints for tuning later, each held against what `calc`, `line`, `check` and `style` show:
`skill/emc/SKILL.md`. It gives no verdict; a test lab does.
The parts' 3D models (missing, none, sitting off their pads, a box of the right height) have theirs:
`skill/part-models/SKILL.md`, with `pcbcraft models BOARD`.
After the last routing stage, `pcbcraft tune board.kicad_pcb` matches the lengths the classes ask for; `--match CLASS`
tunes one group at a time (a pair inside it still goes as one), and the `new fault` lines name what a meander would
break.

## A box for the board

A printed enclosure is a job of its own with its own skill: `skill/enclosure/SKILL.md`. `pcbcraft enclosure` tells
what the board asks of a box and checks the box you draw; the drawing is done in a solid modeller. Before placing,
ask whether the board goes into a box: connectors and mounting holes then have places the box decides, and the user
locks them first.

## Names on the silkscreen

`pcbcraft silk board.kicad_pcb --place` after every placement, as a habit, and again after routing: the names
show the person where things went while the layout is still changing. It prints how many names stand beside their part, how many
with a line, how many in tables, and which parts got none (`no room`). Tell the user that list: on a dense board it
is the price of the density, and the cure is a sparser placement or accepting it, not a text below 0.8 mm. Ask before
changing `--height` or `--min-height`; the fab's smallest legible text decides, not the wish to fit everything.

## EMC before the fab files

Before `pcbcraft fab` or `pcbcraft release`, go through the board with the `emc` skill, on the copper that is about to be made: its
checks (step 4) after the last route and fill, its table shown to the user, its findings in the notes. This holds
for every board, a prototype or one with no radio too: a missing ground via or filter costs nothing now and a new
board later. Close it with a note that names the board as it was looked at:

```sh
pcbcraft points BOARD                    # the restore point the board is at
pcbcraft notes BOARD --add "EMC gone through at restore point #12: 14 held, 2 not (N8, N9)" --kind measure --by claude
```

- Look for that note first (`pcbcraft notes BOARD`). Nothing in copper, parts or layers changed since it: it
  stands. Something changed: check again what the change touches, and write a new note.
- A condition not held does not stop the files. It is the user's to decide: say it, propose, and keep the answer
  as a note. Only the user leaves the whole step out; write that down too, with their reason.
- No command asks for this: `fab` and `release` run without it. It is yours to remember.

## What the board says about itself, and releases

`pcbcraft mark board.kicad_pcb` prints the board's name and revision on it (`myboard r3`), the same as a QR code,
and keeps a frame free for a sticker when the workspace has one set (`pcbcraft home` shows it). Read what it
prints: each mark with its side and place, and `no room` for one that found none. For `no room` offer the user the
choices in this order: the back (`--side back`), a Data Matrix (`--code dm`), a smaller square (`--module 0.4`),
leaving the sticker out (`--label none`). Do not move parts to make room without asking. A mark the user moved in
KiCad stays where they put it; `--again` is only for when they ask for new spots. The name comes from the title
block or the project; a long one gets a remark, and a shorter one is the user's to choose (`--name`).
`mark` also puts corner tags on the board: a small Data Matrix F1-F4 by the front's corners and B1-B4 by the back's,
for a camera to find the board, its turn and its side (the codes of `pcbcraft frame` without the frame). A
`corners` line names a tag that found no room near its corner: the board goes without it and a release still goes
through. Offer `--tag-module 0.25` only if the user wants that corner tagged; `--tags none|front|back` when asked,
and `--corners tl,tr,bl` for some corners only (three are enough to tell how the board is turned). A tag keeps the
number of its corner (1 top left as the front is seen, then round as a clock goes), so a reader knows which corner
it sees. Marks keep clear of pads, holes, open vias, parts and their print, the outline with the notches that
connectors cut into it, a logo drawn as a filled shape, and the bare ring round the assembly machine's marks;
`fiducial` in turn keeps off the board's marks, so the two can be run in either order.

`pcbcraft proof board.kicad_pcb` writes the board at its true size as a PDF (A4, or `--paper a3`) for checking
footprints against real parts before ordering; tell the user to print at 100 % and to measure the ruler on the page.

Before a board is ordered, others can look it over: `pcbcraft review` makes a folder with the board in 3D and 2D,
the schematic, the Gerbers drawn as made, the manufacturing files and questions to answer, for any web server to
serve under an address only the reviewers get. The `board-review` skill has the way through it.

`pcbcraft fab` is for trial runs and says so on the boards (`r4-x`). `pcbcraft release board.kicad_pcb` gives the
next revision for good: it cannot be taken back, so **never release without being asked to in so many words**. It
is refused while links are missing, copper is too near or the board is not what its schematic says; pass
`--accept` only after showing the user the list and hearing that it is as it should be. It is refused too when the
made board could be measured only with wires soldered on: no logic header (the `logic-header` skill) and no test
points (the `jig` skill). Offer those first; `--no-probe "why"` releases it without, with the user's own reason,
which goes into the board's notes and the release. `pcbcraft check` tells where a board stands: released, or a
trial of which revision, and on its `probe` lines what a probe has to go on. Details: `docs/marks.md`.

The `probe` lines of `check` and `fab` are advice: a ground point near each corner, loops on the supplies in the
colour of what they are on, headers and loops left unfitted (soldered by hand to the boards that are measured).
The colours are the workspace's, `probe` in the `settings.json` at its root; without it black is ground, red the
input (VIN, VBAT, VBUS …), orange 5 V, yellow 3.3 V, white any other supply, green and blue signals:

```json
"probe": {"colours": [{"colour": "black", "nets": "ground", "part": "MAKER 1234"},
                      {"colour": "yellow", "nets": "3V3", "part": "MAKER 1237"}],
          "input": ["VIN", "VBAT", "VBUS"]}
```

`part` is the number the loop of that colour is bought by, as the part's value or a field of it says; a loop is
also known by its footprint (`Loop`, `Keystone` in the name) or by a colour's name in its value. Red is for the
input by the net's name (VIN, or VIN_3V3 with its voltage after it). Where a board has several rails of one
voltage (+3V3, +3V3A, +3V3T), any rail colour will do for each, so that the colours tell them apart. A corner
where no ground is wanted (the far end of a sensor stick) is let be by a decision note about that area that
says so: `pcbcraft notes BOARD --add "no probe ground here: the electrodes" --kind decision --about X1,Y1,X2,Y2`.

## The report of the board: why it exists, and what comes after

`pcbcraft report BOARD` writes one paper, `…-report.pdf` in the fab folder, and `fab` and `release` write it with
their other files. It tells a reviewer, or the person themselves a year on, **why the board exists, what was
decided on the way and why, how it stands, and what is done with it once it is made**. What the tool knows it adds
by itself: a picture of the board, its size and make-up, what the check finds, the revisions and restore points,
the open questions, the list of the files. The telling it takes from the notes and it makes nothing up: a part
nobody wrote down is printed as missing, and the command says which (`missing  why the board exists: ... --kind
purpose`; `fab` says the same on its `report` lines).

So the telling is your work with the person, done before `fab` and not after it. What the person has already said
in the conversation is theirs: write it down in their words under their name, and ask only for what is still
missing.

- **Purpose.** If the conversation has not said it, ask: what is the board for, who is it for, what must it show
  or do, what came before it (an older revision, a bought device it replaces)? Write it the way the person would
  tell a colleague, in two to five sentences: `pcbcraft notes BOARD --add "..." --kind purpose --by NAME`. One note
  is one paragraph; a second note is a second paragraph.
- **Decisions.** The `decision` notes written along the way are the middle of the report. Before `fab`, read the
  list as a stranger would: is every choice that shaped the board there (the number of layers and the build-up,
  the main parts and why those, the supply, what was left out on purpose, what was given up for what)? Write the
  ones that are not. A decision the person made carries their name (`--by`), one you made carries yours.
- **Plan.** What happens when the boards arrive: how many are ordered, the steps of bringing one up, what is
  measured first, which open questions the first boards answer, where the boards go after that. `--kind plan`; a
  list is written as lines that start with `- `.
- **Not from guesses.** The purpose and the plan are the person's to say. With no one to ask, leave them out, and
  say in your own report that the paper lacks them.
- **One truth.** When the purpose or the plan changes, settle the old note (`--done N --say "..."`) and write a
  new one: settled notes are left out of the report, two that disagree are both printed.

`fab` and `release` write the report themselves; run `pcbcraft report BOARD` on its own when only the notes have
changed since. Read what the paper says with `pcbcraft report BOARD --text` (the same words as plain text, nothing
written), and look at the PDF once when you can: it is what the reviewer gets.
Write the notes in the language the person uses with you. The paper is set in a typewriter face with the letters
of Western European languages; arrows and the like are written out (`->`, `>=`, `ohm`), and letters of other
scripts print as `?`.

**The files for the fab and for a design review** are one folder, made by one command: `fab/` from
`pcbcraft fab` (a trial, to look through and to ask a price with), `releases/rN/` from `pcbcraft release` (what is
ordered, kept under the git tag). In it, all named after the board and its revision:

- `…-gerbers.zip`: the Gerbers and drill files as KiCad plots them, zones filled, as the fab takes them;
- `…-bom.csv` and `…-cpl.csv`: the bill of materials and the placement list in JLCPCB's form. The list's angles
  and places are JLCPCB's, not KiCad's: its library draws an SO-8 a quarter turn and a SOT-23 half a turn from
  KiCad's, and `fab` tells the difference by laying the library's footprint over the board's (asked once for each
  LCSC number, slowly, and kept). A right-angle connector whose pins the library numbers from the other end is
  turned by the side its body is on. Upload it as it is, with no correction of your own on top. `look at` names the
  parts it could not tell or that it moved: go through those, and every part with a pin 1 or a cathode, in
  JLCPCB's placement preview before the order. One that lies wrong there gets the field `JLCPCB Rotation Offset`
  (degrees counter-clockwise) or `JLCPCB Position Offset` (`x,y` in mm) in the schematic, which wins;
- `…-assembly-top.pdf` (and `…-assembly-bottom.pdf`, seen from below, when parts go on the back): the assembly
  drawing, drawn by KiCad from the fabrication layers - each part's body, pads and reference, pin 1 marked, a part
  not fitted crossed out; the title block names the variant, lists the parts left out and the values it changes,
  and counts the parts on each face. A variant gets its own (`fab/NAME/`). The references come from the
  footprints' F.Fab text: a footprint without one shows its body only;
- `…-fabrication.pdf`: the fabrication drawing for the board house, drawn by KiCad from what the board file
  says - the outline with its width and height, every hole at its size, the table of holes (size, plated or not,
  how many, for vias or parts), the layer build-up of the file's setup, and notes: size, thickness, copper layers,
  dielectrics, copper weight, the finest track, gap and hole, the vias and whether the mask covers them, the
  finish when the file names one. Set the build-up first (the board-setup skill): what the file does not say,
  the drawing does not say either;
- `…-schematic.pdf`: every sheet of the schematic;
- `…-proof-a4.pdf` (or `a3`): the board at its true size: where the parts stand, each face, each copper layer;
- `…-report.pdf`: the report of the board, told from the notes (above).

Before either, in this order: the purpose, the decisions and the plan in the notes (above), `pcbcraft update BOARD` (nothing to bring over from the schematic; `fab` lists what
there is, a part marked "do not populate" in the schematic after the board was made is the usual one), `pcbcraft
check BOARD` (no links missing, nothing too near), `pcbcraft bom BOARD --prices` (no line without a number, no
misfit, nothing short), and for a review `pcbcraft quote BOARD --prices` beside the folder (the figures of the
board on one page). Tell the user what each said, and give them the folder; uploading the files and ordering is
theirs.

## When the person changed the board by hand

People open the board in KiCad and put things right. Before any stage, and whenever the user says they edited the
board, look:

```sh
pcbcraft changes widget                     # what is different from the last restore point, in the board's terms
```

Read the lines to the user and ask what is to become of the change; do not decide for them:

- `--take` keeps it (`--lock` also locks the parts they moved, so that placing leaves them);
- `--back` puts the board back as PCBCraft made it (their version stays as a restore point);
- `--habit "NAME" --scope board|project|all -m "what they said they meant"` keeps it and makes a habit of it: the
  way such things are to be done from now on. Ask for the name and the scope; write their own words after `-m`.

A new habit does nothing until it is worked out, and working it out is your job when you are asked to:

```sh
pcbcraft habits widget --show "NAME"        # what was changed and said, every option a habit may set, how to answer
pcbcraft habits widget --set "NAME" '{"options": {"route": "--via-cost 5"}, "does": "…", "why": "…", "needs": ""}'
```

Follow what `--show` prints. Two things matter most. Find what the person meant, not what they did: one moved
capacitor is a wish about capacitors. And when no option makes PCBCraft do it, say so under `needs`, exactly, and
set no options: a habit that pretends is worse than one that waits for the engine. Then tell the user what the
habit does, and that `pcbcraft habits widget --off "NAME"` and `--on` let them compare a run with it and without.
`place`, `route` and `silk --place` follow the habits that are on and say which. Details: `docs/habits.md`.

When the change was one of copper at a spot (how a track comes into a pad, where a via stands, how far a track
keeps from its neighbours) and no option serves, the habit can be a finishing pass: `"finish": true` in `--set`.
Then, after routing, `pcbcraft habits widget --finish-brief "NAME"` prints the example, the spots that look like it
and how to put each right with `pcbcraft copper` (refused when a connection is lost or a fault is new). Look at each
spot (`pcbcraft render widget --at X,Y --radius R --layer L --net NET -o spot.png`) beside the example's pictures,
leave the ones that only look alike, and tell the user which you put right and which you left and why.

## How much effort: ask, do not assume

Before the first routing of a board, run `pcbcraft probe board.kicad_pcb` (a few seconds) and show the user its
difficulty, its reasons and the effort table with the waiting times. Let the user choose a level (look, normal,
thorough, relentless) and whether they are in a hurry; then run exactly that with
`pcbcraft explore board.kicad_pcb --effort NAME [--hurry]`, or `pcbcraft route` for look. Do not raise the level on
your own when the result disappoints: report what stayed open and offer the next level.

The table also gives a number of assistants per level. That is the most helper agents you may start to look into
the nets that stay open afterwards (`stubborn` and `failed` lines in the output): none for look and normal, one for
thorough, two for relentless, three for relentless in a hurry. In a hurry they may work side by side; otherwise one
at a time. `pcbcraft probe --json` gives the same as data.

## When there is no one to ask

Run as a helper with no user at hand (a script, another agent, a task given in advance), keep to what was asked and
decide the open questions this way, and say in the report what you decided:

- Schematic errors: do not pass `--accept-erc` unless the task says the schematic is accepted; report the errors.
- Effort: run `probe`, then the level whose time fits the time the task gives; `normal` when it gives none.
- Board size: keep the outline (`place` without `--fit` and `--size`) unless the task asks for a size or a smaller board.
- Corners: an outline drawn by `place` is rounded, 3 mm or a tenth of the shorter side; `--corner R` only when the task or the enclosure gives a radius.
- Nothing for good: no `release`, no push, no repository at a service.
- A board outside the workspace: `adopt` it, or work with `-o` in a folder of your own.

## When the result is not good

- **"the routing's time of N min was over"**: routing, rescue and tidying together stop after two hours. A run that long
  mostly means a board far too crowded, the overlaps growing round by round: look at the placement and the layers first
  (`probe`, the `crowd` line of `place --gpu`). A large board that was still getting better gets `--max-minutes 360`. The tidying
  after the routing (tracks pulled tight, loose ends taken up) has what is left of the time, a twentieth of the limit at the
  least, and says what it did not come to: `pcbcraft tighten BOARD` goes on with it. The checks come on top.
- **"rescue stopped after N s, its budget"**: the last stage, which tries the nets left open again, has a time limit
  (as long as the routing before it, ten minutes at the least). On a large board give it more with
  `--rescue-seconds 3600` or `--rescue-seconds none`, or go on from the result with `route --rest`. The rescue tries the open nets
  on several cores side by side (`--jobs J`, by default the cores but one, as many as the memory holds copies of the
  router); `--learn` tries more than one way per round side by side. Ask the person
  which they prefer when the run took long already.

- **Open connections after routing**: more room helps most. Place again with `--style roomy` or a lower
  `--utilization`, or a larger `--size WxH`. Then route again.
- **`fill` says `tight` or `FULL`** (`info`, and `place` before it places into an outline there is): the parts'
  courtyards take much of the board's room on its fuller side. Tell the user, with what the line proposes: a larger
  board (the size it gives), smaller packages for the largest parts (named there), or parts moved to the emptier
  side (`place --sides front` moves them to the front; to the back is the user's work in KiCad, and the line says
  which of the two it is). On `FULL`, a tenth of the room free or less, do not place and route to see what happens,
  not on a copy either: the size or the packages are decided first. When the user has said the outline is fixed,
  leave the larger board out of what you propose. Run as a helper, report it and stop there unless the task says to
  go on.
- **"has no free grid point"**: the pad is too fine for the grid. Use `--grid 0.05`.
- **Links open round a fine-pitch part whose nets have wide classes**: the necks leave the pins, but the wide
  tracks find no room to spread. Make room round the part, or pick a package with a coarser pitch (see Wide tracks
  and small pads).
- **A fine-pitch part does not get out**: `route` gives the pins of parts at 0.8 mm pitch or finer an escape via each
  before routing (`escapes` in the output). `--fanout-pitch 1.3` extends that to SOIC-size parts, `--fanout-pitch 0`
  turns it off; compare the open connections of both. Balls of the outer rings that the failure lines name as walled
  in: `route BOARD --learn 3` routes, gives each walled-in ball of a fine-pitch part, and each ball of a plane net its plane
  did not reach (`GND needs N more links`), a via in the pad (filled and capped), routes again from the start, and stops when a round no longer lowers the open links; it keeps the best
  round and prints its pads as `--in-pad U1.A3,…` to give on the next `route`. Named balls get their via before
  anything else; `named  N of M` counts them, and a `no via  U1.A3: …` line says why one could not have it (a
  pad too near for the via, a track that stays, a part not fanned out): act on that, not by naming it again. Tell the user the via in the pad costs
  at the fab (filled and capped).
  A leadless part in two rows (a DFN, pads 0.2 x 0.6 mm at 0.4) hemmed in by parts outside its rows and its own
  ground pad between them has no way out but through its pads: `--learn` gives its walled row pads the via too,
  and `--in-pad Q11` (the part's name alone) names every pad of it that can have one. The via stands towards one
  end of the pad, neighbours by turns towards the one and the other, so that two vias are farther apart than the
  pitch; it wants a via small enough for the row (0.3 mm on 0.15 at 0.4 mm pitch and 0.1 clearance).
  After the rounds `--learn` gives each pad still walled in (any part, not only balls) a via of its own beside it:
  24 places round the pad tried side by side, other nets' copper in the way taken up and routed again with it. A
  `learn  via beside U6.2 at (x, y): open 39 → 38` line is one kept; a via the routing did not go on from is not
  kept. It works for as long as the rounds took (a minute at the least) and says `time up` when it stops. Go on
  from the board it wrote with `route --rest` or `--link`: a whole `route` lays everything anew, these vias too. They are plain vias, not in pads: no cost at the maker.
  `--in-pad` goes with `route --rest` and `route --link` too, and they print the same `named` and `no via`
  lines: a ball gets its via in the run that routes its net. Lines laid first (`route --link RF1 --link RF2`
  on the bare board) and then the rest (`route --rest --in-pad …`) is the order for a card where the radio
  must not be walled in: give `--in-pad` to the `--rest` run, where the balls' nets are routed. Given to a
  `--link` of other nets it says of each ball `its net … is not routed in this run`, and nothing is lost.
  A via given in the pad is in the board only when a track came to it: `taken back U1.C4 …: … its net stayed
  open` names the balls whose via is not there, so a ball the `failed` lines call walled in may have had its
  via and lost it. In the middle of a dense array more vias are then the trouble, not the cure: with a through
  via in every ball the gap left between two vias on each inner layer is the pitch less the via (0.4 mm pitch,
  0.25 mm via: 0.15 mm), and a track with its clearance on both sides needs more (0.09 + 2 × 0.09 = 0.27 mm),
  so the middle balls cannot leave on any layer. Free some via sites: neighbouring balls of one net (ground, a
  supply) can share one via when they are joined on the outer layer, and `--in-pad` then names one ball of the
  group instead of all. On a 6 × 6 array at 0.4 mm, four ground balls joined to one via opened a channel and
  the three middle balls got out at once. pcbcraft has no command yet that joins named pads of a plane net:
  the short joins are drawn in KiCad and locked (`pcbcraft lock`), then `route --rest --in-pad …`.
- **Where the trouble gathers**: `pcbcraft check BOARD --hot` counts the ends of the open links on a 3 mm grid
  (`--cell`) and names the parts in the fullest cells. Many in one band says the placement is the matter, not the
  layers or vias: `pcbcraft place BOARD --area X0,Y0,X1,Y1 -o TRY.kicad_pcb` frees the small parts standing in
  that cell and puts them back by the pins they serve, then `route TRY.kicad_pcb --link open`.
- **Sharp corners**: `check` counts the corners where two tracks of a net meet at a right angle or sharper and
  names where the acute ones are (`acute NET on LAYER at X Y`); `check --json` lists every one under `corners`
  (kind, net, layer, x, y). A corner on a pad or a via is covered by it and is not counted. `pcbcraft tighten
  BOARD` eases them where there is room (section "Pulling the copper tight"); a corner where a branch leaves a
  run at 45 degrees stays, and so does one in a pass too tight: `route --link NET --anew` lays that net again.
- **Not sure which parameters or which placement**: let the machine try several at once.
  `pcbcraft explore board.kicad_pcb --branches 8` varies the routing parameters, `--place` varies the placement seed;
  the best three become restore points and the best is the board on disk. Read the ranked table to the user.
  `--generations 4` breeds the best ones further; use it when the first round leaves connections open.
- **Many vias**: raise `--via-cost` (default 2 mm of track per via), or lower `--dir-penalty` (default 1.0).
- **Compare**: `pcbcraft points board.kicad_pcb` lists every result with its figures; `pcbcraft restore board.kicad_pcb N`
  brings one back. Try a few seeds (`place --seed N`) and keep the best. `pcbcraft points BOARD --rank --all` is the
  ledger of trials: the routed restore points of every branch, the best first (open links, faults, vias, copper),
  each with its holes in pads and the cell where its open links gather. Make each variant of the board (a part
  left out, another placement) on its own branch, and the ledger compares them.

## The schematic

`pcbcraft schematic FILE.kicad_sch --json` reads the whole hierarchy: every sheet as it is used (path, page, name),
its symbols with their pins and where they are on the page (mm, y down), wires, labels, sheet boxes, and the net of
every pin, wire and label - named as KiCad names them on the board, so a net found here is the same net on the board.
Use it to find where a part or net is drawn before telling the user or changing the file. Without `--json` it prints
the sheets, the net count and pins that touch nothing (often a symbol a little off grid).

In VS Code the **Schematic** button on the board tab (or **PCBCraft: Show the schematic**, or Open With on a
`.kicad_sch`) opens the schematic as KiCad draws it, beside the board. It is a viewer, not an editor: click a part,
pin or wire and the board beside shows it, and what is picked on the board is shown on the schematic; double-click a
sheet box to go in, Backspace to go up, Cmd-F to find. `pcbcraft highlight` shows its marks on the schematic as well.
To change the schematic, use `pcbcraft schematic add | connect | set | remove …` (the schematic skill tells how: a
new schematic from nothing, parts from KiCad's libraries, pins joined in the project's drawing style); the tab draws it
again when the file is written. Do not change it while KiCad has the project open.

## Parts

`pcbcraft parts` asks JLCPCB's public part search. A part with a manufacturer's part number in its fields is looked
up by that number; the rest by value and package, or by the value when it is a part number. Never speed it up or run several at once: the answers are cached
on disk, so a second run costs nothing. Lines marked `?` or `nothing` are yours to settle with the user: read the
schematic and the datasheet, check that a variant is electrically the same part (a suffix can mean another package, a
latching relay, another voltage), and say what you chose and why. Special needs are yours to notice too: a current
shunt, a part that sets a reference or a filter corner, a capacitor on a regulator output. Those want `--policy best`
or a hand-picked part, whatever the board-wide policy is. `--only R5,C12` looks up single parts.

A capacitor rated below its nets' voltage is left out, where the net's name says the voltage (+3V3, +5V, VBUS); a net
named otherwise (VCC, VADJ) says none, so check the rating yourself there. When the value fits no package of the
board at a sound rating (100 µF in 0603 is 2.5 V), take a larger one: `pcbcraft parts BOARD --only C14
--passive-size 1206 --apply` exchanges the footprint, keeps reference, fields and nets, and on a routed board lays
its nets again where it stands or at the nearest place with room, saying where it went.

Every part's footprint must be the package its datasheet says: `pcbcraft packages BOARD` lists the package each
footprint's name gives (chip sizes in inches, 0603 not 1608) beside the part number and datasheet; compare them as the
schematic skill says ("Checking each part's package") after `parts`, and before `fab`. A package that differs is an
error that blocks `fab` and `release` until the person has decided; a custom footprint whose name tells nothing is
only info. Fill each part's `Marking` field from the datasheet at the same time (the schematic skill, "The marking on
each package").

A part whose number has public facts (SourceCraft's `facts/`, found by the maker's number, by a seller's code
through the SourceCraft catalogue, or by a value that is the number itself) is checked by `packages` on its own:
`checked fits the datasheet`, `the datasheet's package …` (same package, another footprint) or `CONFLICT` (another
package, or fewer pads than the datasheet's pins). A conflict ends `packages` with 1 and is the same blocker; the
marking it prints `(from the datasheet)` is ready for the `Marking` field. Where there are no facts, read the
datasheet as above; a part checked that way is worth writing as facts with the sourcecraft skill, so the next board
has it.

## Bill of materials

`pcbcraft bom BOARD` is the bill of materials on its own, read from the board and nothing written: one line per thing
to buy, the parts without a number, the parts left out (not fitted, board only). Show it to the user as a table.

```sh
pcbcraft bom BOARD --prices --boards 10    # price, stock, basic or extended, what is short for 10, the cost
pcbcraft bom BOARD --from r2               # what changed since a release tag, a commit or point:N
pcbcraft bom BOARD -o bom.md               # or .csv, .json; --json to read it yourself
pcbcraft bom BOARD --json --catalogue      # each line as the SourceCraft catalogue sees it: part, offers, shelf, warnings
```

The `datasheet` line says how many lines were checked against the public facts of their part, and names each
conflict.

`--prices` asks JLCPCB's part search once per number, slowly, and keeps the answers on disk: the first run of a large board
takes a minute or two, later ones nothing. Lines it flags are yours to settle with the user: `misfit` (the number is
for another package than the footprint: left from a footprint change), `short` (not enough in stock for the boards
asked), `unknown` (JLCPCB does not know the number), `no number`. `extended` counts the part types outside the
fab's basic library, each a set-up fee at assembly: a basic part of the same value and package is often a
cheaper choice (`pcbcraft parts BOARD --only REF`). The cost is the parts at small-quantity prices; boards, assembly
and fees come on top. The file the assembly house reads is still the one `pcbcraft fab` writes.
The numbers `bom` reads are the fields on the board's footprints. A field taken out of the schematic
(`pcbcraft schematic set FILE R2 --field LCSC=`) stays on the footprint until it is taken off there too:
`pcbcraft fields BOARD` lists such fields as `extra`, and `pcbcraft fields BOARD --remove LCSC` takes the named
ones away where the symbol has none. Do this after a part was changed for another (a size, a value), before the
bill of materials is priced or handed on: the old part's number would otherwise price and order the wrong part.

## Variants: one board fitted in several ways

A board often goes out in more than one fitting: the measured boards with their logic header and test loops, a
cheaper one without the radio, a sensor with another resistor. That is a design variant: the copper and the print
are the same, the parts fitted and their values are not. PCBCraft keeps them as KiCad 10 does, in the board and its
schematic both, so KiCad shows and changes them too (and `pcbcraft update` carries them from the schematic):

```
pcbcraft variant BOARD                                  # the variants and what each does differently
pcbcraft variant BOARD Measured --add                   # a new one (--from OTHER: as that one)
pcbcraft variant BOARD Measured --set J5,TP1-TP9 --fit  # fitted in it (the default leaves them out)
pcbcraft variant BOARD Lite --set U4,C20 --dnp          # left out in it
pcbcraft variant BOARD Lite --set R12 --value 0R        # another value (--field NAME=VALUE for a part number)
pcbcraft fab BOARD --variant Lite                       # its files in fab/Lite, named …-r2-x-Lite-bom.csv
pcbcraft fab BOARD --variant all                        # the default and every variant
pcbcraft quote BOARD --variant Lite --prices            # what it costs fitted so
pcbcraft parts BOARD --variant Lite [--apply]           # part numbers for the values it changes, kept in it
pcbcraft review BOARD --variant Lite --rc               # a review of it (the board-review skill)
```

`pcbcraft release` releases every variant with the revision: the copper is one, so a revision is one; each
variant's files go beside the default's, in `releases/r2/NAME/`.

The default variant is the board as it is: `pcbcraft variant BOARD default --set REFS --dnp|--fit` leaves its
parts out or fits them, in the board and the schematic. A part left out that was a net's only link (a 0 Ω bridge, a
series resistor) is warned of by `pcbcraft variant` and `pcbcraft check`: read each warning to the user.
`pcbcraft variant BOARD --json` gives the table of parts fitted in each; in VS Code it is **PCBCraft: Assembly
variants**, with ticks. The `variants` skill has the conversation that finds the builds and names them.
The variant's name is not printed on the board; the label on the board or the box tells which it is.
Variants need KiCad 10: files written by KiCad 9 open only in KiCad 10 once they hold one.

## What the fab will ask for it

`pcbcraft quote BOARD` reads from the board what a fab's price depends on, in the words of an order form: the
box the board is cut from and whether the outline is anything but that box, the cuts inside it and what the mill
travels, layers, thickness, the narrowest track, the clearance, the smallest hole, the vias (blind ones apart) and
all drilled holes; for assembly the parts fitted on the front and on the back, the kinds of part, the
surface-mount joints, and the through-hole joints with the number of parts they are on. Nothing is written.

```sh
pcbcraft quote BOARD --boards 5            # the figures, to fill the order form from
pcbcraft quote BOARD --boards 5 --prices   # and the fab's view of the parts: basic and extended kinds, their cost
```

Use it when the user is about to ask a fab for a price: the figures are what the form wants, and the lines to
bring up before the price comes are the ones that cost extra: a second side with parts, parts with leads through
the board (soldered by hand), extended kinds (a fee each), a track or hole below the fab's ordinary limit, blind
vias, a thickness or layer count out of the ordinary, a board longer or wider than its ordinary size. `quote` gives
the figures and does not know any fab's limits: where a figure looks out of the ordinary, say that it may cost
extra and that the fab's page tells, not that it does. `--boards` is 5 when not given. The cost of the parts is
at the fab's price for a few pieces, without the kinds that have no number (`pcbcraft bom BOARD --prices` shows
each line): for many boards the fab's own parts line comes out lower. The user asks for the quote on the fab's
page; you do not order, upload or sign in for them.

When the quote has come, it is kept with the product in the SourceCraft catalogue, with the same figures beside
it (the skill `sourcecraft` says how the price and its lines are given):

```sh
pcbcraft quote BOARD --boards 5 --prices --json | sourcecraft product quote PRODUCT - --fab jlcpcb --total 231.40 \
  --lines board=31.20,assembly=80.50,parts=96.22,shipping=23.48
```

`--boards` in that line is the number the fab quoted for, and `--options` the choices made on its form (the
`sourcecraft` skill): a quote for 20 boards is kept with `--boards 20`.
A quote asked at another thickness than the board file says is kept with `--thickness MM` in the same line
(`pcbcraft quote BOARD --boards 5 --thickness 1.6 --prices --json | …`), so the figures say what was quoted.

When the boards are ordered, the run is kept with the product too, with the build-up the board was made with
(`sourcecraft product run PRODUCT --fab jlcpcb --boards 50 --stackup JLC04161H-7628 --order NUMBER`, the
`sourcecraft` skill). The fabs' limits and build-ups `--fab` reads are SourceCraft's catalogue of fabs
(`sourcecraft fab stackups jlcpcb --layers 4`): one catalogue for both tools.

Kept quotes are what a later board is priced from before it is ordered. `pcbcraft quote` does not estimate a
price itself: say so when asked what a board will cost, give the cost of the parts from `--prices`, and for the
rest show the quotes kept for boards like it (`sourcecraft product quotes`): what the same board cost a piece at
each number quoted. A number between two quotes of the same board lies between their prices a board; beyond them
it is a guess, and the answer is a new quote. Do not make a price up.

## When pcbcraft itself fails

A crash says `pcbcraft hit a fault of its own, not of the board` and writes a report without the board's names.
Tell the user, and report it with the skill `bug-report` (`skill/bug-report/SKILL.md`): it makes the fault
happen again on a made-up board, so the user's board is never sent.

A board a command writes is shown to KiCad before the command ends (when KiCad is on the machine; a third of a
second). `the board this command wrote is one KiCad cannot load` means pcbcraft wrote a file with a fault in it:
the board is left as it was before the command, nothing is lost, and the file that failed is kept where the
message says, for the report. Do not try to mend the file by hand; tell the user, report it the same way, and
go on without that step or another way round. A step with KiCad's own Python (`fill`, parts to the front) that
does not come back is stopped after ten minutes and says so (`PCBCRAFT_KICAD_SECONDS` sets another limit).

## Things to know

- KiCad and pcbcraft do not write over each other: while KiCad has the board open (its lock file beside the
  board), pcbcraft does not write the board and says so. Do not tell the person to reload or revert in KiCad
  before saving; when a command says KiCad has the board open, ask them to close it there, nothing more.
- Parts locked in KiCad stay where they are. Ask the user to place and lock connectors and mounting holes first.
- A rule area whose name has a part's reference as a word of its own (`island-U2`, `saareke-U2`, `U2_keep`) holds
  that part: `place` moves it only inside the area, and says `areas … stand in the rule area named for them`, with a
  warning for a part that found no room there. Locked copper keeps parts off it on every layer it is on: parts with
  pins through the board keep off locked tracks of the inner layers too.
- Nets with a zone on an inner layer are planes: their pads get a via, no tracks. Zones are poured by KiCad:
  `pcbcraft fill board.kicad_pcb` does it (and `fab` before plotting; in KiCad the user presses B). A pour on an
  outer layer counts in `check` only when it is in the file; after routing or moving parts it is dropped and must be
  made again. When `check` says a net "has a zone that is not filled", run `fill` before calling anything open.
- `testpoints` keeps the copper: it takes up only what comes too near a new point and names those nets;
  `route --link open` then lays them and the points' own links. A test fixture for the board (`pcbcraft jig`) has a skill of
  its own: `skill/jig/SKILL.md`.
- Machine assembly (JLCPCB SMT) wants fiducials: `pcbcraft fiducial BOARD` puts three on each side with parts to
  place, in three corners of four (so the board turned round or over looks different), copper 1 mm in a 2 mm mask
  opening with 3 mm kept bare (a keep-out and the courtyard hold it), not in the BOM nor the placement file. On a
  KiKit panel run it on the panel, after KiKit: the marks go on the rails (strips past the V-cuts without a board's
  copper; `--rail X0,Y0,X1,Y1` names them by hand) and the boards need none. `check` lists the marks and what is
  wrong with them (fewer than 3, lying alike turned round, something in the bare area, mask too small) as a wish, not
  a fault. `--remove` takes away the marks it made; `--at X,Y` puts them where told.
- KiCad's own check, the board held to its schematic, from here: `pcbcraft check BOARD --kicad` counts what it
  finds by kind (rules, unconnected, parity). A footprint missing its symbol's fields (KiCad 10 counts them):
  `pcbcraft fields BOARD` brings them over. `fill` gives zones that overlap on a layer priorities of their own
  first, as KiCad 10 asks. Boards saved by KiCad 10 (nets named where used) are read and written back as they are.
- KiCad's own design rule check has the last word:
  `kicad-cli pcb drc --severity-all --format json -o drc.json board.kicad_pcb` (fill zones first); the JSON lists `violations`
  (each with `type` and `severity`) and `unconnected_items`. Count warnings too: a project can set clearance, courtyard and its own rules to "warning", and then real faults are not errors.
  Report them by type. On a board made by `pcbcraft synth` the footprints come from a library named `pcbcraft`
  that KiCad does not know (`lib_footprint_issues`); that is expected.
- The rules come from the `.kicad_pro` beside the board. A board copied without it is checked and routed by KiCad's
  defaults, and the output says so (`rules      no … .kicad_pro`): copy the project file along. A board written
  with `-o` takes the project file along to the new place by itself.
- `pcbcraft render board.kicad_pcb -o board.svg` makes a picture you can look at.
- Differential pairs, length matching and moving parts to the back side are not supported yet. Say so rather than
  work around it.
