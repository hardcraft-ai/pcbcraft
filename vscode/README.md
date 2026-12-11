# PCBCraft for VS Code

The board in a tab beside your code and your AI. PCBCraft's 3D view of a KiCad board opens next to the editor
and is drawn again whenever the board file is written: by your AI running `pcbcraft` in the terminal, by KiCad, or
by hand. You watch the board come along as the work goes on, and can point at what you mean.

![A board in 3D and its schematic side by side in VS Code: the part picked in one is marked in the other](docs/board-and-schematic.png)

## Start

1. Install the extension and open a folder that has a KiCad project in it.
2. The extension looks for the `pcbcraft` program, which does the work behind the tabs, and offers to fetch it from
   [the project's releases](https://github.com/hardcraft-ai/pcbcraft/releases) when there is none. It asks once
   whether to put PCBCraft's skills where Claude finds them (`~/.claude/skills`).
3. Right click on a `.kicad_pcb`: **PCBCraft: Open the board**.

From there the bigger work is asked of your AI in the chat ("place the parts", "route the board", "make the
manufacturing files"): it runs `pcbcraft` in the terminal, and the tab shows what it did.

## What it needs

- The `pcbcraft` program: ready-made for macOS (Apple silicon and Intel), Linux on x86-64 and Windows on x86-64;
  elsewhere it builds from [the source](https://github.com/hardcraft-ai/pcbcraft#with-claude-code) with Rust alone.
  **PCBCraft: Install or update the pcbcraft program** fetches the latest one at any time.
- KiCad 9 or newer, for schematics, zone fills, manufacturing files and KiCad's own design rule check.
- git: restore points are commits beside your branches.
- A folder you trust. The extension runs `pcbcraft` and git where the board lies, so it stays off in VS Code's
  Restricted Mode.

## What it does

- **PCBCraft: Open the board** (command palette, or right click on a `.kicad_pcb`): the board in a tab beside.
- The board's `pcbcraft check` goes to the **Problems** panel: clearances, open links, fiducials. An AI in VS Code
  reads it there as well.
- **PCBCraft: Show a fault on the board**: pick a fault, the view goes to its place and marks it.
- **PCBCraft: What changed on the board** (the button on the board's tab, or right click): pick a commit of the board,
  or what is not committed yet, and read it as a diff of code: each place that changed as a detail before and after,
  the change picked out. Click a place and the board's tab goes there.
- **PCBCraft: Bill of materials** (the button on the board's tab, right click, or Open With…): the board's bill of
  materials in a tab of its own, read again whenever the board is written. One line per thing to buy, what it costs
  for the number of boards you ask and where, the problems first; **Ask prices** asks JLCPCB. With
  [SourceCraft](https://github.com/hardcraft-ai/sourcecraft) installed, each line is seen through your parts
  catalogue: your sellers' offers, the pieces on your shelf, preferred parts, the watch's warnings (end of life, a
  single source, too little stock) and the public facts of the part. Out as CSV, JLCPCB's assembly BOM or JSON.
- **PCBCraft: Assembly variants** (the button on the board's tab, right click, or Open With…): which parts each
  build of the board fits, as a table of ticks - a part a row, a variant a column, the board itself first. Untick a
  part to leave it out of that build, click under a tick to give it another value there, add, rename or take away a
  variant. The variants are KiCad 10's own, written into the board and its schematic alike. A part left out that was
  a net's only way to the rest of the board is warned of above the table.
- **PCBCraft: Make a box for the board** (right click on a `.kicad_pcb`, or the button on the board's tab): a printed
  box for the board, a tray and a lid held by its screws, in a `.pc_box` file beside it that opens in a tab of its
  own. The tab shows the box round the board in 3D (open, closed, the tray alone, cut through, seen through), its
  numbers and its openings by the parts they are for; it starts with an opening for each connector at an edge and a
  hole over each light, button and display. What you change in the tab is written into the file, and what your AI
  writes into the file is drawn at once: ask it in the chat ("make the USB opening 2 mm wider for the plug"). The
  check (`pcbcraft enclosure`: the board goes in, every part that has to be reached is, the walls are what the
  printer makes) is in the tab and in the **Problems** panel. **Export STL** writes the tray and the lid beside the
  file. **Slice** (process `fdm`) slices them for your own printer with PrusaSlicer and the printer maker's
  profiles, in the material the file says: time, grams, which way each lies, what prints in the air. With
  `pcbcraft.printerHost` set, a part ready to print goes to the printer over PrusaLink, asked first. Markings (sunk or raised text on any face, in PCBCraft's own stroke font) and the
  spool's colour for the picture are in the file too; **+ Text** puts one where you clicked. The solids are made by [Manifold](https://github.com/elalish/manifold), packed with the extension.
- The same from git's own views, by right click: a commit in the **Source Control** graph (the boards it changed), a
  commit of the board in the **Timeline**, or a board among the changes not committed yet (also its button there).

The tab works on the board where it lies, its schematic beside it: nothing is copied into a workspace. Its bar
shows the board (views, layers, names, missing links); you move parts, draw copper and save in the tab, and the
bigger work (place, route, panels, fabrication) you ask of your AI, which runs `pcbcraft` and its skills. Behind
the tab is PCBCraft's own work (`pcbcraft serve --here BOARD`, one for each tab). Changes made in the tab stay in it
until you save; changes made to the file by somebody else (your AI, KiCad) are drawn as soon as the file is
written. Restore points need the board to be in a git repository; they go on a line of commits beside your
branches (`refs/pcbcraft/here/<board>`), and your branches and folder are left for you to commit.

The program is looked for on the PATH, in `~/.local/bin` and in `~/.cargo/bin`, or is the one set in
`pcbcraft.path`. Where its folder is not on the PATH, the extension adds it for VS Code's own terminals, so that
an AI working there finds it; tools started elsewhere need it on the PATH themselves.

## What it sends and keeps

The extension collects nothing about you or your boards, and has no telemetry. The network is used when you ask:

- the `pcbcraft` program is fetched from the project's releases at GitHub when you say **Install**;
- prices and stock of parts are asked of the part sellers' public services when you press **Ask prices**, or when
  your AI runs a command that looks parts or their 3D models up;
- a sliced part goes to your own printer on your own network, asked first.

Everything else stays in the folder of the board and in its git repository.

## Names

KiCad, Visual Studio Code, Claude, JLCPCB, PrusaSlicer and the other product names here belong to their owners.
PCBCraft is an independent project, not affiliated with or endorsed by them. The code is under Apache-2.0
([the repository](https://github.com/hardcraft-ai/pcbcraft)).
