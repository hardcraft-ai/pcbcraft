# PCBCraft for VS Code

The board in a tab beside your code and your AI. PCBCraft's 3D view of a KiCad board opens next to the editor
and is drawn again whenever the board file is written: by your AI running `pcbcraft` in the terminal, by KiCad, or
by hand. You watch the board come along as the work goes on, and can point at what you mean.

- **PCBCraft: Open the board** (command palette, or right click on a `.kicad_pcb`): the board in a tab beside.
- The board's `pcbcraft check` goes to the **Problems** panel: clearances, open links, fiducials. An AI in VS Code
  reads it there as well.
- **PCBCraft: Show a fault on the board**: pick a fault, the view goes to its place and marks it.

The tab is PCBCraft's own page with the app's work behind it (`pcbcraft serve`, one for each tab): place, route,
move parts, draw copper, restore points, save. Changes made in the tab stay in it until you save; changes made to the
file by somebody else (your AI, KiCad) are drawn as soon as the file is written. It needs the `pcbcraft` program, from
[the releases](https://github.com/hardcraft-ai/pcbcraft/releases), on the PATH or set in `pcbcraft.path`.
