<img src="app/art/icon.svg" width="96" align="right" alt="PCBCraft icon">

# PCBCraft

Automatic placement and routing for printed circuit boards. You draw the schematic in KiCad; PCBCraft places the
parts, proposes a board size, routes the tracks and writes the result back as a KiCad board, with every step saved so
you can go back, compare and try again with other settings.

[PCBCraft](https://hardcraft.ai/pcbcraft/) is part of [Hardcraft](https://hardcraft.ai): open bench tools for embedded developers, designed with AI.

**Try it in your browser:** [pcbcraft.hardcraft.ai](https://pcbcraft.hardcraft.ai) places and routes made-up boards with the same
engine, compiled to WebAssembly; nothing is uploaded (`sandbox/`).

> **Status:** in development, usable. It places and routes real boards of two, four and six layers, and the copper it
> lays passes KiCad's design rule check. See [what is not there yet](#not-there-yet).
>
> **With your own AI assistant.** This is one working implementation and a frame to build on. For a demanding
> project, give your AI assistant this repository to read: it can take you through the work, fit the tool to your
> manufacturer, part sources and taste, and produce the manufacturing files. [AGENTS.md](AGENTS.md) is written for it.

## The work path

| Step | Who | What happens |
|---|---|---|
| 1. Schematic | you, in KiCad | Symbols, footprints, net classes. |
| 2. Board from the schematic | `pcbcraft new` | A board file with every footprint and net, no board editor needed. |
| 3. Parts | `pcbcraft parts` | A part to buy for every part on the board, from JLCPCB's part search: cheapest, well stocked or best; optionally all small passives in one package size. |
| 3. Pattern | `pcbcraft like` | Size and shape, layers and build-up, design rules, mounting holes and zones from an earlier board. |
| 3. Layers | `pcbcraft layers` | The number of copper layers, with the manufacturer's layer build-up written into the board. |
| 3. Placement | `pcbcraft place` | Parts placed by simulated annealing in a chosen style, small parts in rows; board size proposed, you confirm it. |
| 4. Check and lock | you | Move what matters (connectors, mounting holes), lock it. |
| 5. Placement again | `pcbcraft place` | Locked parts stay, the rest settle around them. Repeat as needed. |
| 6. Routing, stage one | `pcbcraft route --passes 0` | Every net routed, one direction per layer: front horizontal, back vertical, inner layers in turn 45°, 135°, free, horizontal and vertical, planes left alone. |
| 7. Check | you | Look at the result, in the app or in KiCad. |
| 8. Routing, stage two | `pcbcraft route` | Net after net re-routed around the others: shorter, fewer vias, no sharp corners. Then tracks are slid to the middle of the gaps they pass through. |
| 9. Check | `pcbcraft check` | Clearances, board edge, open connections, courtyards, vias too close beside a pad. Then KiCad's own check. |
| 10. Test points and fixture | `pcbcraft testpoints`, `pcbcraft jig` | A test pad on every named net and holes for guide pins; then a bed-of-nails fixture as a board of its own, a spring probe under every pad, with its pin map. |
| 11. Marks | `pcbcraft mark` | The board's name and revision printed on it in letters and as a QR code or Data Matrix, room kept for a sticker, a logo. |
| 11. Fiducials | `pcbcraft fiducial` | Three marks a side for the assembly machine's camera, in three corners of four, kept bare; on a panel on its rails. |
| 11. Manufacturing | `pcbcraft fab`, `pcbcraft release` | Gerbers and drill files in a zip, bill of materials, placement list, assembly drawings (each variant its own) and the fabrication drawing for JLCPCB: for a trial run, or as the next revision, kept under a git tag of its name. A revision needs a way in for a probe: a logic analyser's header or test points for a fixture, or a reason why not. |
| 11. Proof | `pcbcraft proof` | The board on A4 or A3 at its true size, as a PDF: parts, print and every copper layer side by side, to lay real parts on. |
| 11. Report | `pcbcraft report` | The report of the board as a PDF for whoever reviews it: why it exists, the design decisions, how it stands and what is done with it once it is made, told from the project's notes. Written with the manufacturing files too. |
| 11. Review | `pcbcraft review` | The board for others to review, as a folder any web server serves: the board in 3D and 2D, the schematic, the Gerbers drawn as made, every manufacturing file, and questions to answer and send, from a checklist and the project's open notes. One link, nothing to install; the board-review skill. |
| 12. A box | the VS Code tab (`.pc_box`) or your AI, `pcbcraft enclosure` | A printed box around the board: a tray and a lid in VS Code from a `.pc_box` file you and your AI edit, or drawn in a solid modeller from what the board asks of it; checked against the board either way, sliced and sent to your own printer by the print skill. |

Every project lives in your **workspace**, one folder of your own, as a git repository. A KiCad project from anywhere
else is taken in first (`pcbcraft adopt`): a copy, sorted and committed with a record of where every file came from,
while the folder it came from is read and never written to. A board drawn in Eagle is taken in the same way and
converted to KiCad on the way, its names made readable. See [docs/workspace.md](docs/workspace.md).

Every stage that changes the board saves a **restore point**: a commit in the project's repository with the
parameters used and the figures of the result (open connections, rule errors, track length, vias, corners, time).
`pcbcraft points` lists them, `pcbcraft restore N` brings one back. The app writes the board file only when you save;
and before any board file is written over, what it held becomes a restore point too. **Branches** (`pcbcraft branch`)
hold different takes on one board, another layout or another outline, each with its own history.

## Quick start

```sh
cargo install --path engine                 # the pcbcraft command (Rust from rustup.rs; no other dependencies)
pcbcraft synth -o demo.kicad_pcb --parts 60         # a made-up board to try things on
pcbcraft place demo.kicad_pcb -o placed.kicad_pcb   # with -o: one file in, one file out
pcbcraft route placed.kicad_pcb -o routed.kicad_pcb
pcbcraft check routed.kicad_pcb
```

With your own design (KiCad 9 must be installed):

```sh
pcbcraft adopt ~/kicad/myboard              # a copy into your workspace; the old folder is left as it is
pcbcraft new   myboard                      # the board from the schematic, when there is none yet
pcbcraft place myboard --fit                # choose the board size too
pcbcraft route myboard
pcbcraft points myboard                     # every result so far, to compare and go back to
pcbcraft fab   myboard                      # files for a trial run: the boards say myboard r1-x
pcbcraft release myboard                    # the first revision: myboard r1 in print, its files kept under the tag r1
```

In the workspace a project goes by its name, and a command without `-o` works on the board itself and saves a
restore point. Outside the workspace nothing is changed: a board there is read, and written only to a file you name
with `-o`.

`pcbcraft help` lists every command and option.

## With Claude Code

PCBCraft is meant to be driven by your AI assistant: you say what you want, it runs the command. To set that up
with Claude Code (any assistant that runs shell commands and reads skills will do the same):

**Needs** git, and KiCad 9 for schematics, the manufacturing files and KiCad's own check. On macOS KiCad is found
in `/Applications/KiCad` without anything set.

```sh
curl -fsSL https://raw.githubusercontent.com/hardcraft-ai/pcbcraft/main/install.sh | sh
```

That puts the `pcbcraft` command into `~/.local/bin` (it says if that is not on your PATH) and the skills into
`~/.claude/skills`, from the latest release (macOS, Linux x86-64; `PCBCRAFT_VERSION=v0.0.5` for a
given one). The same line updates both. `pcbcraft version` says which you have; say it in an issue. Restore points
are git commits, so git must know who you are (`git config --global user.name`).

**From source** (other systems, or to change the code): Rust ([rustup.rs](https://rustup.rs)), then

```sh
git clone https://github.com/hardcraft-ai/pcbcraft ~/src/pcbcraft
cargo install --path ~/src/pcbcraft/engine      # the pcbcraft command into ~/.cargo/bin, which rustup put on PATH
mkdir -p ~/.claude/skills                       # the skills, for Claude Code in every folder
for s in pcbcraft new-board board-setup netclasses part-models model-make enclosure print jig logic-header bug-report board-snippet schematic board-review database-setup variants placement-groups stackup-search idle-runs emc ddr; do ln -s ~/src/pcbcraft/skill/$s ~/.claude/skills/$s; done
```

Rust from Homebrew (`brew install rustup`) puts neither `cargo` nor `~/.cargo/bin` on PATH: run the install with
`PATH=/opt/homebrew/opt/rustup/bin:$PATH`, and link the command where PATH reaches,
`ln -s ~/.cargo/bin/pcbcraft /opt/homebrew/bin/`. To update: `git -C ~/src/pcbcraft pull` and the `cargo install`
line again; the skills follow by their links.

The app (macOS) is in each release as a disk image; it is not signed by a developer certificate yet, so the first
time open it with a right click and Open.

Then, in Claude Code: *"Take ~/kicad/myboard into PCBCraft and route it."* It takes a copy into your workspace
(`~/PCBCraft`; the folder you named is never written to), checks the schematic, makes the board if there is none
(every symbol needs its footprint), places, routes and checks, and tells you what came out. Each step is a restore
point to go back to.

**What leaves your machine.** Nothing by itself. `pcbcraft parts` asks JLCPCB's (or DigiKey's) part search about
the parts' values and packages; `explore --share` and `worker` send boards to the machines you name; a workspace
remote (`pcbcraft home --remote`) receives what you push. Without those, boards, habits and lessons stay in the
workspace. To keep one employer's or customer's boards apart from your own, give them a workspace of their own:
on a work machine the default one already is; on a shared one set `PCBCRAFT_HOME` (in `~/.zshrc`, so that Claude
Code and the app see it too).

**Optional.** The desktop app (below) needs Node.js besides. For habits worked out and spots put right from the app,
name the assistant it may start: `pcbcraft home --assistant "claude -p {task} --allowedTools 'Bash(pcbcraft:*)' Read"`
(see [docs/habits.md](docs/habits.md)).

## In VS Code

The board in a tab beside your code and Claude: the extension **PCBCraft** (`hardcraft.pcbcraft`) from the VS Code
Marketplace, or from Open VSX in the editors made from VS Code; the same as `pcbcraft-X.vsix` in each release
(`code --install-extension pcbcraft-X.vsix`). It fetches the `pcbcraft` command when the machine has none, and
asks once to put the skills into `~/.claude/skills`. Open a
`.kicad_pcb` with **PCBCraft: Open the board** or Open With. The tab works on the board where it lies, in your own git
repository, and draws it again whenever the file is written; **Show Claude** puts what you see and have picked into
the chat, and Claude changes the board with `pcbcraft`. **What changed on the board** shows a commit, or what is not
committed yet, place by place before and after, as a diff of code reads; from the Changes list, the timeline and
the graph too. `ci/board-diff.yml` writes the same as a comment on every pull request that changes a board
([vscode/README.md](vscode/README.md)).

The **Schematic** button opens the project's schematic beside the board, drawn by KiCad: click a part or a wire on
either and the other shows it, double-click a sheet to go in, Cmd-F to find; Claude's highlights show on both
(`pcbcraft schematic FILE.kicad_sch --json` gives Claude where everything is on the sheets).

Claude draws the schematic too, one command at a time: `pcbcraft schematic new`, `symbols` (KiCad's libraries
searched), `add`, `connect`, `set`, `remove`. Pins are joined in the project's drawing style (labels, wires, power
rails; a style also says where parts go and the colours), one of those that come with PCBCraft or one learned from
examples ([skill/schematic/SKILL.md](skill/schematic/SKILL.md)).

## The app

`app/` is a desktop app (Tauri) on top of the same engine: the board in 3D with solder mask, pads and parts, the
placement and the routing happening live, the parameters as controls, the run as a chart and the restore points as a
table to go back to. Parts can be selected, moved, turned and locked by hand. It opens with the projects of your
workspace; a board from elsewhere is taken in before it is opened, after asking. The branches of a project are a
table beside the board: start one from what is on the screen, click another to open it.

Every track long enough carries the name of its net, along the track and as high as the track is wide, the way
KiCad shows them (*Net names* turns them off).

Ground planes and other poured copper show on their layers as the board file holds them (*Pours* turns them off), with
a ring where a via or a pin is joined to them. A zone that is not filled yet is a dashed outline.

Net classes and component classes show in colour (*Classes* turns it off): a rim around the tracks, vias and pads of
a net that has a class, the same colour on its links still to be made, a tile under a part that has one. A class of
one name wears one colour on nets and parts alike, so a part standing away from its kind, or an analog track beside
the switching ones, is seen at a glance. The classes stand as chips beside the buttons; pointing at one shows that
class alone.

A board you change by hand in KiCad is noticed when you come back: the app says what is different and asks whether
to take it, put the board back, or make a habit of it, a named way of doing things that later runs follow and that
can be switched off and on. A habit of copper at one spot (square into pads, vias clear of them) can be a finishing
pass: the spots that look like the one you put right are found by their pictures and put right the same way by your
AI, checked edit by edit. In the app you can draw copper yourself (X): when you are done, the spots that look
like what you drew are ringed, and you say yes or no to each. See [docs/habits.md](docs/habits.md).

Three views: *Realistic* (parts drawn from the 3D models of the KiCad libraries installed on your machine, where a
footprint names one), *Layers* (the copper layers pulled apart in space) and *2D*: panels side by side, first the
placement (parts only, to pick, move and lock), then what is still unrouted, then every copper layer on its own.

```sh
cd app && npm install && sh rakenna.sh
```

On macOS a build without a signing certificate is a new program to the system every time, and the system asks
again for each permission the app was given before, such as reading a workspace on a removable disk. To keep your
builds the same program, make a certificate once: Keychain Access, *Certificate Assistant*, *Create a
Certificate*, name `PCBCraft local signing`, identity type *Self Signed Root*, certificate type *Code Signing*.
`rakenna.sh` signs with it when the keychain has one by that name (another name: `PCBCRAFT_SIGN=NAME`). The first
signing asks for the keychain password; *Always Allow* makes it the last time. Such a certificate says nothing to
other machines: a build to hand out needs a Developer ID.

It also runs unattended and saves pictures of the view:

```sh
PCBCraft myboard.kicad_pcb --auto place,route,optimize --snapshot shot.png --quit
```

`--set "p_placer=gpu;p_charge=3,1,30;p_any=1"` gives fields of the panel their values before the stages run (the
names are the fields' ids in `app/dist/index.html`).

## How it works

**Placement** is simulated annealing: parts move, swap and turn at random, and a change is kept when it shortens the
wiring or reduces overlap, or, early on, sometimes even when it does not. Wiring is measured as the minimum spanning
tree of each net's pads. Parts from the same schematic sheet hold together. Styles are parameter sets: `balanced`,
`compact`, `roomy`, `grouped`, `grid`.

Small two-pad parts (resistors, capacitors) pull into rows: neighbours share a line through their middles and lie the
same way round. How many stand in line is one of the figures saved with each result.

**Placement on the GPU** tries a thousand placements of the board at once from random starts. Each moves down the
slope of a smooth wire length (log-sum-exp per net) and of the overlap of the parts' boxes; an annealing that never
lets overlap grow settles them; then generations keep the best tenth and anneal copies of them again, no line of
descent holding more than a tenth of the population. The best is made free of overlap and put on the board. It is one
WGSL shader (`engine/src/gplace/place.wgsl`) that runs in a browser with WebGPU (`app/dist/gplace.js`) and natively
with wgpu (`gplace/`); the candidates are drawn while they move, the best large in colours of how much each part still
moves. In the app: *Placer: GPU* in the Place step; in VS Code: **PCBCraft: Place the parts on the GPU** (the
rocket over the board's tab); in the sandbox: *Placer: GPU, WebGPU*; on the command line: `pcbcraft place BOARD --gpu`.
On a made-up board of 40 parts it gave 11 % less track than the annealing (471 against 527 mm, both routed whole).
Areas closed to parts, an outline that is not a rectangle, the pads of locked frames and locked copper are weighed
while the parts move, as their overlap is. The annealing on the GPU holds a candidate in a workgroup's memory, in
tables sized by the board: 230 parts with 265 nets fit the 32 kB of an Apple M4. A board that does not fit the GPU
at hand gets the smooth placement only, and the run says so.

**Manufacturers** are data: a profile (`engine/makers/*.json`) holds what a maker produces without surcharge and its
layer build-ups. JLCPCB is the first one, with the numbers read from its own pages and the date they were read:
all of its published build-ups for 4 and 6 layers at 1.6 mm, and one for 8 layers so far (`pcbcraft stackups`).
`pcbcraft check` says where a board's rules ask for more than the standard service.

**Parts** are looked up in the maker's public part search, the one its own web page uses: one question every few
seconds, every answer kept on disk. A part that carries a manufacturer's part number in its fields (`MFG_PN`, `MPN`,
`Manufacturer_Part_Number` and the like) is looked up by that number and nothing else is accepted for it. Otherwise a
resistor or capacitor is accepted only when the value and package read from the candidate's description match, and a
named part only when the part number is the same. Connectors, switches and
mechanical parts are left for you, and so is anything out of stock or only similar in name. With a passive size given
(`--passive-size 0402`), small passives move to that package, footprint included; current shunts, bulk capacitors,
inductors and parts already in large packages keep theirs.

What the maker does not have is looked up at DigiKey, through DigiKey's official product interface with your own key
(`DIGIKEY_CLIENT_ID` and `DIGIKEY_CLIENT_SECRET` in the environment, or on macOS the keychain items `digikey-api`).
The bill of materials names the supplier of every line: the first four columns are what JLCPCB reads, followed by
supplier, supplier's part number and manufacturer's part number.

**Routing** works on a fine grid (0.1 mm by default) with negotiated congestion, an idea from FPGA routers. In the
first round every net takes its cheapest path and nets may overlap. Overlaps then get more expensive round by round,
both for the moment and for good, until the nets have settled who goes where. Stage two takes that legal result and
re-routes each net around the others with the direction rule relaxed. Net classes give each net its own track width,
clearance and via size. Nets with a plane on an inner layer only get vias; `pcbcraft planes` makes the planes, ground
first and then the supplies in the order of how many pads hang on them. The pins of fine-pitch parts get an escape
via each before routing, staggered so that none stands in the way of the pin beside it.
That router is VINKA, the default; `route --router fluva` routes with FLUVA instead, which lays tracks by exact
geometry off any grid, fewer vias and less copper but slower ([docs/fluva.md](docs/fluva.md)).

**Branches** make use of the other cores: `pcbcraft explore` routes the same board with several sets of parameters, or
places it with several seeds and routes each, side by side, and ranks the results. With `--generations` the best
ones breed the next round, until as many finished boards as you asked for are there. With `--share` the branches go to a
queue in a git repository, and any machine that runs `pcbcraft worker` on that repository takes its share: a team's
idle machines add up without a server, an account or an open port. See [docs/workflow.md](docs/workflow.md).

**Spare time** is put to use: `pcbcraft optimise BOARD` flags a board, and from then on the service of the machine
works on it in the cores nobody else needs, four fifths of them by night and a quarter by day unless you say
otherwise. A board routed in full has every net laid again in turn, and the ones that came out with fewer sharp
corners, shorter or with fewer vias are kept; a board with links open has them tried with other parameters and with
a part pushed a little aside. Your board's file is never written: `pcbcraft optimise take BOARD` makes what was
found the board when you want it. Your other machines can lend their spare cores to the same work:
`pcbcraft lend HOST:PORT --key KEY` on a laptop or a server takes trials from the daemon of the machine where the
boards are, at the lowest priority and by its own hours, and gives the boards back. What goes over is a board and a
command of a known kind, checked word by word; a lender that is carried away or turns out slow costs nothing.

**Net classes** are decided outside the program, by you or by your AI from the schematic, and PCBCraft does the
rest: `pcbcraft classes --nets` lists what shows of every net (pairs by name, supplies, radio pins, fast and analog
lines), `pcbcraft calc`
works out track widths from the board's own layer build-up (for an impedance, for a pair, for a current) and the
clearance a voltage needs,
`pcbcraft classes --apply` writes the classes into the KiCad project and the lengths that must agree into KiCad's
design rules, and `pcbcraft tune` folds the shorter tracks of a pair into meanders after routing. A class can
also wish to keep away from another (analog inputs from clocks): the router moves them apart where that costs no
connection, and KiCad warns where they still run close. A class can also be insulated from the rest: one large
clearance to everything else, a smaller one among its own nets, as the mains side of a board needs. Parts are sorted
the same way, into component classes
(analog, fast digital, radio, and the parts with a foot in two of them), and the placer keeps the kinds apart that
ask for it. The method is a
skill of its own, [skill/netclasses](skill/netclasses/SKILL.md); the reference is
[docs/netclasses.md](docs/netclasses.md).

**The board's make-up** - layer count and build-up, which inner layers are planes, the direction tracks take on each
layer, the default track and via, vias tented or open - is set up by talking to your AI rather than in a form: it
reads the board, shows what it is, asks what only you know and lists the changes it proposes, each with its reason
and command ([skill/board-setup](skill/board-setup/SKILL.md)). `pcbcraft info` shows the make-up; directions agreed
are kept as a habit, so every later run follows them.

**Notes kept with the project**: `pcbcraft notes` keeps what was decided about a board and why, what was measured,
what is still open and what to watch out for in `pcbcraft-notes.md` beside the board, each note tied to the parts,
nets or places it is about. The file is plain Markdown in the project's repository, so it travels with the project
and is read by people and assistants alike; a command on the board tells the notes about what it names before it
runs, and the VS Code tab shows them as pins on the board.

**The parts' 3D models**: `pcbcraft models` lists which parts have a model from KiCad's libraries, which name a
file that is gone and which have none, with library models that look alike, each model's height and any that sit
off their pads. A model file the user downloads from the maker is taken into the project with `--set`; where
nothing is to be had, `--make` draws a plain box of the datasheet's height. KiCad's libraries now hold STEP files
only: they are read through VRML copies KiCad makes once, kept in a cache, which is what the 3D view draws
([skill/part-models](skill/part-models/SKILL.md)).

**A box** for the board is drawn outside the program too, in a solid modeller driven by a script, by you or by
your AI. `pcbcraft enclosure` lists what the board asks of a box, in one frame of coordinates with z up: the outline,
the mounting holes, how high the parts stand (from their 3D models), and the connectors, lights, buttons and
displays one by one, with the edge each looks out of. Given the drawn box as STL files it checks it against the
board: closed solids, nothing where the board and its parts are, the room left around them, which connectors can be
reached from outside, the thinnest wall, and what a way of printing (your own printer, or JLC3DP's resin and nylon)
would refuse. The method, with a worked example for build123d, is the skill
[skill/enclosure](skill/enclosure/SKILL.md).

**What the board is** stands on every board made: `pcbcraft mark` prints its name and revision (`myboard r3`) in
letters and as a QR code or Data Matrix for a camera, keeps a frame free for the sticker that tells one assembled
piece from another, and prints a logo from an SVG file if you give one. A revision is given by `pcbcraft release`,
which prints it, makes the manufacturing files from exactly that board and tags the commit `r3`; until the next
release the board is a trial and says `r4-x`. See [docs/marks.md](docs/marks.md).

**Names** on the silkscreen are set by `pcbcraft silk --place`: every part's name beside the part where there is room,
above or below first, then at a side. Where there is none a neighbour's name moves over, the name stands a little
way off with a line to its part, or a crowd of parts gets a framed table beside it with the names laid out as the
parts stand. What still finds no room gets no name. Two text sizes (1.0 and 0.8 mm unless you say otherwise), nothing
on pads, on other ink, under a part or over a via the board leaves open.

The grid decides only where a track's centre line may run. Obstacles and clearances are computed from the exact pad
shapes, with a margin for what can happen between two grid points.

**Checking** is a separate piece of code on the finished geometry that shares nothing with the router's grid. On top
of that, results are verified with KiCad's own design rule check.

Everything is deterministic: the same board, parameters and seed give the same result.

## Not there yet

- The two tracks of a pair are routed as two tracks at the right width, not side by side at the pair's gap. Their
  lengths are matched afterwards (`pcbcraft tune`).
- A class cannot hold a net to one layer or forbid it vias, as a radio line wants.
- Planes are made over the whole board, one net to a layer; several supplies sharing one layer is not there. Zones
  are filled by KiCad (`pcbcraft fab` does it through KiCad).
- The placer does not know about zones drawn for part of a board, and can leave a large part on a fixed one.
- Parts stay on the side they are on; the placer does not move parts to the back.
- Part numbers are written into the board file, not yet back into the schematic.
- The part search uses the maker's public web search until an official interface with a key is in place.
- On the silkscreen only the parts' names are placed. Values, polarity and pin-one marks stay as the footprints
  bring them.
- A test fixture ends at its pin headers, or carries a tester whose circuit you bring as a schematic of your own
  (`pcbcraft jig --tester`). The tool does not design that circuit, and it does not make the frame around the
  fixture: [skill/jig](skill/jig/SKILL.md) has the method for both.

## Repository layout

| Path | Contents | Licence |
|---|---|---|
| `engine/` | The engine and the `pcbcraft` command (Rust, no dependencies) | Apache-2.0 |
| `app/` | Desktop app (Tauri, three.js) | Apache-2.0 |
| `gplace/` | Placement on the GPU natively (wgpu): the driver of the engine's shader, for the app | Apache-2.0 |
| `sandbox/` | The engine in a web page (WebAssembly): made-up boards placed and routed in the browser, pcbcraft.hardcraft.ai | Apache-2.0 |
| `kicad-plugin/` | Actions for KiCad's board editor | Apache-2.0 |
| `skill/` | AI assistant skills: driving the command, sorting nets into classes, a printed box for the board, a test fixture for a board, headers for a logic analyser, a review by others | Apache-2.0 |
| `AGENTS.md` | Where an AI assistant starts: what to read, how to check, where to adapt | CC BY 4.0 |
| `docs/` | Documentation | CC BY 4.0 |

## Licences

Code is licensed under the [Apache License 2.0](LICENSE). Documentation is licensed under [CC BY 4.0](docs/LICENSE).

The repository contains original work only: no code, libraries or board files from other projects, not even in part.
Ideas from the published literature on placement and routing are used; the code is our own. See
[CONTRIBUTING.md](CONTRIBUTING.md).
