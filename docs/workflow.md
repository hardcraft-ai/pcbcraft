# The work path in detail

This is the path PCBCraft is built around: what the tool does, what you decide, and what is planned.

## 1. Schematic in KiCad

Draw the schematic as usual. What PCBCraft takes from it:

- **Footprints** of every symbol.
- **Net classes**: each class gives its nets a track width, a clearance and a via size (power, RF, and so on).
- **Hierarchical sheets**: parts of one sheet are kept together by the placer.
- **Fields**: a field named `LCSC` carries the supplier part number into the bill of materials.

## 2. Parts

Planned: looking up a part for every symbol, JLCPCB's catalogue first, with a policy you choose:

- *cheapest*: the lowest price that meets the value and the footprint,
- *no obsolete*: only parts in active production,
- *best*: the tightest tolerance and the best temperature stability,
- *passive size*: one package size for resistors and capacitors (0402, 0603, and so on).

Today `pcbcraft fab` lists the parts that have no part number.

## 3. Board from the schematic

`pcbcraft new board.kicad_sch` asks KiCad for the netlist and builds a board file from the footprint libraries
installed with KiCad and those in the footprint library tables. Each footprint keeps its link to the schematic symbol,
so KiCad's "Update PCB from Schematic" still works afterwards.

## 4. Placement and board size

`pcbcraft place` with `--fit` chooses the board size: a rectangle sized so that parts cover a given share of it, drawn
tight around the result. In the app the size is a proposal that you confirm or change. With `--size WxH` the size is
yours.

Styles are starting points, not rules: `balanced`, `compact`, `roomy`, `grouped` (each schematic sheet an island) and
`grid` (coarse grid, parts the same way round). Planned: styles that also set the look of the silkscreen.

## 5. Your check

Move what has a fixed place and lock it: connectors, mounting holes, anything the enclosure decides. In the app: click,
drag, **R** to turn, **L** to lock. In KiCad: the lock in the footprint's properties. Then place again; locked parts
stay.

## 6. Routing, stage one

Every layer has a direction: front horizontal, back vertical, inner signal layers at 45° and 135° and after those
vertical and horizontal in turn, so that the layers together cover every direction. An inner layer with a zone is a plane: nothing is routed on it and the plane's nets only get vias.
`--layers h,plane,plane,v` sets the roles by hand.

## 7. Routing, stage two

Net after net is taken out and routed again around the others, with the direction rule relaxed and vias dearer. A new
route is kept only when it connects as much and costs less. Sharp corners are priced out.

## 8. Checks

`pcbcraft check` is PCBCraft's own check. KiCad's check has the last word: open the board, fill the zones (B), run DRC.

## 9. Test points and fixtures

`pcbcraft testpoints` adds a test pad to every named net, on the back by default. Planned: a bed-of-nails fixture board
generated from the same coordinates, with a controller and connectors, so that a tester comes with the board.

## 10. Manufacturing

`pcbcraft fab` writes Gerbers and drill files (plotted by KiCad, zones filled first), a bill of materials and a
placement list in the form JLCPCB takes them.

## Restore points

Every stage commits the board file with one line in `pcbcraft-log.jsonl`: stage, parameters, figures. The figures are
what a result is judged by: open connections, rule errors, track length, vias, sharp and right-angle corners, airwire
length, board size, time. Going back to a point is itself a new point, so history only grows. Git branches work as
usual for trying two directions side by side.
