// SPDX-License-Identifier: Apache-2.0
//! Command line front end of the PCBCraft engine.

use pcbcraft::board::Board;
use pcbcraft::place::{self, PlaceParams};
use pcbcraft::json::Json;
use pcbcraft::project::{self, Project};
use pcbcraft::route::{self, LayerRole, RouteParams};
use pcbcraft::{drc, explore, kicad, svg, workspace};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
pcbcraft: automatic placement and routing for KiCad boards

  pcbcraft home   [--remote URL|none] [--label WxH|none] [--assistant COMMAND|none] [--json]
                                           the workspace: the one folder where PCBCraft keeps every
                                           project it works on, each a git repository of its own
                                           (PCBCraft in your home folder, or where PCBCRAFT_HOME says),
                                           and the projects in it. --remote sets where the repository of
                                           a new project is to be pushed, with {name} for the project:
                                           git@host:you/{name}.git. --label is the size in mm of
                                           the sticker your boards get after assembly: room for it
                                           is kept on every board that is marked. --assistant names
                                           the command of your own AI assistant, which gets its task
                                           as its last argument, or where the command says {task},
                                           and may run pcbcraft: it works out the habits you make of
                                           your changes by hand
  pcbcraft adopt  FOLDER|FILE [--name NAME] [--max-mb N] [--with-ignored] [--as-converted] [--dry-run] [--json]
                                           take a KiCad project, or a board drawn in Eagle (.brd), into
                                           the workspace: its files are
                                           copied and become the first commit of a new repository. The
                                           project with everything that may be read by its place goes
                                           to kicad/ as it was laid out; papers and pictures go to
                                           doc/, old plots, drill files and archives to fab-old/.
                                           Where and when every file came from is written down in
                                           pcbcraft-origin.json, and the netlist of the copy is
                                           compared with the original's. The folder taken from is
                                           read, never written to. Files over N MB (default 50),
                                           backups and git history stay behind, and so does what the
                                           repository the folder was in ignored (--with-ignored takes
                                           that too). --dry-run shows where every file would go.
                                           An Eagle board keeps its files under eagle/ and is converted
                                           to a KiCad board by KiCad, as a second commit (needs KiCad);
                                           from a folder of many boards only the files named after the
                                           one given are taken. The parts' names are then placed anew
                                           on the silkscreen so that they can be read, as a restore
                                           point of its own (--as-converted leaves them as they came)
  pcbcraft branch BOARD [NAME] [--new NAME] [--delete NAME] [--json]
                                           the branches of the project's repository: other takes on
                                           the same board, each with its own history (another layout,
                                           another outline). Without a name they are listed; NAME goes
                                           over to that branch, after committing everything as it
                                           stands to the one being left; --new starts a branch from
                                           where the board stands now
  pcbcraft erc    SCHEMATIC [--json]       KiCad's electrical rules check on a schematic: every error and
                                           warning listed, and how many of each kind
  pcbcraft new    SCHEMATIC [-o BOARD] [--layers N] [--like OLD_BOARD] [--accept-erc] [--force]
                                           board file from a KiCad schematic: every footprint and net,
                                           ready for placing (needs KiCad installed). The schematic is
                                           checked first, and no board is made from one with electrical
                                           rule errors unless --accept-erc is given
  pcbcraft parts  BOARD [--policy cheapest|stocked|best] [--passive-size 0402] [--only R1,C3] [--variant NAME] [--apply]
                 [--interval S]
                                           find a part to buy for every part, from JLCPCB's part search
                                           (asked slowly, answers kept on disk); what JLCPCB does not have
                                           is looked up at DigiKey (DIGIKEY_CLIENT_ID and
                                           DIGIKEY_CLIENT_SECRET in the environment). --apply writes the
                                           part numbers, the supplier, and footprints of a new passive
                                           size, into the board. A capacitor rated below the voltage its
                                           nets' names say (+3V3, +5V, VBUS) is no candidate. Large and
                                           low-value parts keep their package when going smaller; a larger
                                           size, or a part named with --only, is changed as asked. On a
                                           routed board a few new footprints get their nets laid again where
                                           they stand, or at the nearest place with room, the rest stays
  pcbcraft like   BOARD OLD_BOARD [-o OUT]
                                           take the size and shape, layers and build-up, design rules and
                                           net classes, mounting holes and zones from an earlier board
  pcbcraft layers BOARD N [-o OUT] [--stackup NAME | --hdi STRUCT] [--thickness MM] [--vias covered|open]
                  [--drop-locked]
  pcbcraft layers BOARD --refit            the widths of the classes held to an impedance, for the build-up
                                           the board has now (layers N does it itself)
                                           change the number of copper layers (2, 4, 6 …) and write the
                                           fab's layer build-up into the board; route again afterwards.
                                           With the number the board has already only the build-up changes,
                                           and the tracks stay. With another number locked tracks and
                                           vias stay on the layers of the same name (F.Cu, B.Cu, In1.Cu …)
                                           and the rest is taken up; locked copper on an inner layer the
                                           new board has not is refused with its nets named, or taken up
                                           with --drop-locked. A plane on the last inner layer moves to
                                           the new last inner layer (In4.Cu to In6.Cu from 6 to 8), and a
                                           keep-out over every copper layer covers the new ones; each is
                                           said. --vias says whether the vias are covered
                                           by solder mask (tented) or open in it: names are printed over
                                           covered vias only, and the pictures show them so. Without N
                                           it changes that alone. --hdi STRUCT (1+N+1, 2+N+2 …, as for
                                           route --hdi) writes a build-up for blind and buried vias: the
                                           fab's own if one takes them, else one made for them (laser
                                           prepreg in the steps), to agree with the fab, and how the
                                           board is made, step by step
  pcbcraft planes BOARD --island LAYER:NET[:X0,Y0,X1,Y1]... [-o OUT]
                                           islands of other supplies on a plane layer (In2.Cu:+1V35):
                                           a zone over the rectangle, or over the net's pads, above the
                                           plane in priority so KiCad pours it there; the rest of the
                                           layer keeps its plane. Vias of the plane left in an island
                                           are said: route --rest gives them new ones
  pcbcraft planes BOARD [--count N] [--net NAME]... [--list] [-o OUT]
                                           give inner layers over to planes and bind nets to them: ground
                                           first, then the supplies by how many pads hang on them. N planes
                                           (default 2) go next to the front, next to the back, then
                                           inwards; --net names the nets by hand, in order, one plane each
                                           (--count more fills the rest with the first); --list only
                                           shows the ranking. A zone over the whole board is drawn on each
                                           layer (layers with zones are left alone); route again afterwards
  pcbcraft grow   BOARD PERCENT | --by WIDER,HIGHER [-o OUT]
                                           make the board larger where it is tight: it is cut from edge to
                                           edge beside the links that find no way through, and the halves
                                           are moved apart by PERCENT of each side, or by so many mm.
                                           Parts, holes and the shape of the edge on each half stay as they
                                           are to each other. Route it again after (route --grow does both)
  pcbcraft move   BOARD REF (--to X,Y | --by DX,DY | --swap REF2) [--rot DEG] [--no-route] [--no-tighten] [-o OUT]
                                           move one part on a routed board and give it its tracks back:
                                           the tracks that went to it are taken up and only its nets are
                                           routed again, around everything that stays. Refused when the
                                           part would lie on another part or too near other copper.
                                           With --no-route, or on a board without copper, its nets are
                                           left open. --swap REF2: the two parts change places in one
                                           step, each keeping its own turn. Takes the options of route
  pcbcraft silk   BOARD [--min-height MM]  the silkscreen as it stands: how many reference texts show, and
                                           which of them cannot be read where they are (on a pad, on
                                           another text, off the board, smaller than MM, default 0.8)
  pcbcraft silk   BOARD --off [-o OUT]     take every line, shape and text off the silkscreen; a part's
                                           name stays in its footprint, hidden
  pcbcraft silk   BOARD --place [-o OUT] [options]
                                           give every part its name on the silkscreen: beside the part
                                           where there is room (a neighbour's name moves over for it), a
                                           little way off with a line to it where there is not, in a table
                                           beside a crowd of parts laid out as they stand, and otherwise
                                           not at all. Clear of pads, of other ink and of part bodies.
                                           Running it again moves nothing
      --height MM          text height where there is room, default 1.0
      --min-height MM      the other size, used where the first does not fit, default 0.8
      --no-vias            no ink over vias (default: over them where the board covers them with
                           solder mask; where the board leaves them open, never)
      --pad-gap MM         ink keeps this far from pads, default 0.15
      --leader MM          how far off a text may stand with a line, default 5 (0 = never)
      --no-table           no tables for crowds
  pcbcraft stackups [N]                    the fab's layer build-ups, for N layers or for all
  pcbcraft classes BOARD                   the net classes as they stand: their figures, how many nets
                                           each has, the lengths that must agree, and where classes that
                                           wish to keep apart come nearer than wished. The component
                                           classes likewise: their parts, and which stand too near
  pcbcraft classes BOARD --nets [--all]    the nets with what shows of them, for whoever sorts them into
                                           classes: pairs by name, supplies, radio pins, analog pins,
                                           clocks and fast data, the narrowest pad.
                                           Without --all only the nets that show something
  pcbcraft classes BOARD --parts [--all]   the parts with what their pins show: radio, analog, fast
                                           digital, switching, or mixed for a part with pins of more
                                           than one kind
  pcbcraft classes BOARD --minimums [--fab NAME]
                                           write the fab's smallest features (clearance, track, copper
                                           to edge, hole clearance, hole to hole, the smallest via) into
                                           the project's board minimums where it sets none, so that
                                           KiCad's check and pcbcraft hold the board to the fab and not
                                           to KiCad's defaults (hole clearance 0.25 mm). A minimum the
                                           project sets is kept and told
  pcbcraft classes BOARD --apply FILE [-o OUT]
                                           write the classes in FILE (JSON, see docs/netclasses.md) into the
                                           project file, lengths that must agree and wishes to keep apart
                                           into the design rules file beside it, where KiCad's own check
                                           reads them too, and component classes onto the parts of the board.
                                           A class with z0 or zdiff (ohm) is held to an impedance: its
                                           widths are worked out from the board's build-up, and again by
                                           pcbcraft layers whenever the build-up changes.
                                           Warns of ground left in a narrower class than the supplies.
                                           With -o the board goes to OUT with its project file and rules
                                           beside it, and the project is left as it was (pcbcraft try
                                           classes BOARD --apply FILE shows what the file would change)
  pcbcraft tune   BOARD [-o OUT] [--match NAME,…] [--amplitude MM] [--spacing N]
                                           after routing: make the nets of every match as long as its
                                           longest, by folding straight runs into meanders. Bumps stand
                                           out at most --amplitude mm (default 1), their legs --spacing
                                           track widths apart (default 3). Only where everything keeps
                                           its clearance; a net with no room stays short and is named.
                                           --match: only the matches of those classes (DDR_B0) or with
                                           those nets; a tighter match inside one (a pair in its byte)
                                           still holds its nets together. Meanders that would bring a
                                           fault are named and not written over the board; with -o
                                           they are written to OUT for a look, and the command ends
                                           with 1
  pcbcraft calc   BOARD [options]          the numbers a net class is made of, worked out from the
                                           board's own layer build-up. Without options: the build-up
                                           and what every copper layer runs over
      --z0 OHM             track width for this impedance, on every layer that carries tracks
      --diff OHM           width of a pair for this differential impedance, at --gap
      --gap MM             gap between the two tracks of a pair, default the board's clearance
      --coplanar MM        with --z0: ground on the track's own layer this far away on both
                           sides (for 50 ohms on a thick two layer board)
      --amps A             track width and number of vias for this current
      --rise K             temperature rise allowed for it, default 10
      --volts V            how far apart conductors must be for this voltage between them
      --width MM           the other way round: what a track this wide gives
      --layer NAME         one layer only
      --plating MM         copper in a via's barrel, default 0.018
  pcbcraft bom    BOARD [--boards N] [--prices] [--from STATE] [-o FILE.csv|.md|.json] [--json]
                  [--catalogue [--org ORG]]
                                           the bill of materials on its own: one line per thing to buy
                                           (quantity, value, footprint, references, supplier's and
                                           manufacturer's number), the parts without a number and those
                                           left out (not fitted, board only). --prices: price, stock and
                                           basic or extended library of each number at the fab (slowly,
                                           kept on disk), what is short for N boards, and the cost.
                                           --from: what changed since a restore point (point:N), a git
                                           commit or tag, or another board file. Nothing is written but -o.
                                           Each line's footprint is checked against the public facts of
                                           its part (SourceCraft's). --catalogue: the JSON with each line
                                           as the SourceCraft catalogue sees it (part, offers, shelf,
                                           warnings, facts), as PCBCraft's view of the BOM shows it
  pcbcraft quote  BOARD [--boards N] [--thickness MM] [--prices] [--variant NAME] [--json]
                                           what a fab's price for the board depends on, as its order
                                           form asks: size, shape and what the mill cuts, layers,
                                           thickness, the narrowest track and smallest hole, vias; for
                                           assembly the parts fitted on each side, their kinds and their
                                           joints. --prices adds the kinds in the fab's basic and
                                           extended library and the parts' cost for N boards (default
                                           5). --json is what a quote is kept with: with the price the
                                           fab gave, sourcecraft product quote records it, and later
                                           boards are priced from the quotes kept. --thickness is for
                                           a quote asked at another thickness than the board file
                                           says. Nothing is written
  pcbcraft update BOARD [--schematic SCH] [--apply] [-o OUT]
                                           a changed schematic into a placed and routed board, as KiCad's
                                           Update PCB from Schematic: values, footprints (exchanged in
                                           place), pads onto other nets, nets renamed (most of a net's pads
                                           go to one new name: its copper stays),
                                           parts new (beside the board) or gone, parts the symbol says are
                                           not populated or kept out of the BOM, symbols moved to another
                                           sheet (the footprint's link follows; renamed nets take their
                                           class patterns and names in the project's JSON files along).
                                           Without --apply only the
                                           list. With it the copper that ends in a changed pad is taken up
                                           and its nets are left open for route --link; the rest stays.
                                           pcbcraft try update BOARD does it on a copy and tells what
                                           would change
  pcbcraft info   BOARD                    what is on the board, and its make-up: thickness, vias tented
                                           or open, each copper layer's role, routing direction and zones,
                                           the net classes, the habits that change routing
  pcbcraft check  BOARD [--json] [--kicad] design rule check: clearances, connections, courtyards;
                                           also test points and parts far from the chip they serve,
                                           and the ways in for a probe: a logic header or test
                                           points, ground points near the corners, the colours of the
                                           loops on supplies (probe in the workspace's settings.json),
                                           and tracks and vias under a part that isolates two circuits
                                           (field PCBCraft Barrier: yes or no decides over the nets),
                                           and sheets copied from ModuleCraft that have moved on there
                                           (where modulecraft is installed);
                                           --kind dangling[,clearance…] lists every fault of those kinds;
                                           --hot [--cell 3] [--top 8]: where the open links gather, the
                                           ends counted on a grid of cells, with the parts they are at
                                           (place --area takes a cell)
                                           --yards shared|apart: the rule of the courtyards for this
                                           check, whatever the project says (a trial, see place)
  pcbcraft render BOARD -o FILE.svg        picture of the board
  pcbcraft render BOARD --at X,Y [--radius R] [--layer L] [--net NAME] [--point N] -o FILE.png
                                           a close look at one place: the copper of layer L (default the
                                           front) within R mm (default 2), the net picked out, as a PNG;
                                           --point draws the board as restore point N holds it
  pcbcraft copper BOARD --at X,Y [--radius R] [--point N]
                                           the tracks (t.3fa2c1), vias (v.9b01e2) and pads within R mm
                                           (default 1.5), named for the edit below by what they are: a
                                           name holds while its piece stays, through writes of the board
  pcbcraft copper BOARD [--drop t.3fa2c1,v.9b01e2] [--track LAYER:[WIDTH:]NET:X,Y;X,Y…]… [--via NET:X,Y[:DIA/DRILL|like]]…
                [--open-ok] [--move v.9b01e2:X,Y]… [-m NOTE]
                                           put copper right a few pieces at a time: take tracks and vias
                                           up, lay a track through points (as wide as its net is drawn
                                           where it starts, unless WIDTH is given), set or move a via (the
                                           net class's size, DIA/DRILL, or like: the size most of the net's
                                           vias not of the class's size have, as the router's from pads
                                           to a plane). Refused, and
                                           nothing written, when a connection is lost or a fault is new
                                           (--open-ok: taking copper up may leave links open, a fault is
                                           still refused); otherwise the board is written and kept as a
                                           restore point
  pcbcraft serve [--here BOARD]            a board worked on for a page that draws it (an editor's
                                           tab): one JSON line in per command, with id, cmd and args,
                                           and out its answer, with id and value or error, and the
                                           events of the work, with event and payload. The
                                           commands are those of PCBCraft's page. --here: that
                                           board is worked on in its own folder, outside the
                                           workspace, its restore points in its git repository
  pcbcraft scene  BOARD [--view]           the board as JSON, for viewers and scripts; --view as the
                                           page shows it, with its figures, restore points and standing
  pcbcraft start-over BOARD
                                           back to the board, project and rules as the project was taken
                                           into the workspace, with no restore points listed; the git
                                           history keeps every one
  pcbcraft reset  BOARD [--dry-run] [--json]
                                           the branch brought in line with its remote repository: fetched,
                                           and the restore points, commits and changes not on the remote
                                           gone, the board as the remote has it. The history as it was is
                                           kept first in a bundle in the git folder. --dry-run says what
                                           would go and come. Other branches stay
  pcbcraft snap   BOARD [PART]... [--grid MM] [--json] [-o OUT]
                                           put the parts on the routing grid and do nothing else: each
                                           part not locked (those named, J1 or R*, else all) moves by
                                           less than half a step of the grid (default 0.1, as route
                                           --grid) so that the middles of its pads stand on grid
                                           points, the small pads first. A track meets a pad that stands
                                           off the grid through a short piece at a slant, and leaves a
                                           sharp corner there: snap before routing. A part stays when
                                           locked copper ends on its pads, or when the move would bring
                                           its courtyard onto another's; other copper stays where it
                                           lay, joined still (route again, or tighten)
  pcbcraft lock   BOARD [PART]... [--class NAME]... [--net-class NAME]... [--net NAME]... [-o OUT]
  pcbcraft unlock BOARD [PART]... [--class NAME]... [--net-class NAME]... [--net NAME]... [-o OUT]
                                           lock parts where they stand, or free them: by reference (J1,
                                           with * and ? as in J*; as words or a comma list J1,J2; a
                                           name that matches no part is an error), by component class, or with
                                           --net-class the parts on the nets of a net class (RF). A locked part is
                                           left alone by the placer, so that what must stay (connectors
                                           at their edge, mounting holes) stays while the rest is tried
                                           in other ways. Tracks are kept. --net locks the tracks and
                                           vias of the nets named (RF_*): routing, placing and the other
                                           steps that take copper up never touch them; a net its locked
                                           copper joins completely is not routed again
  pcbcraft place  BOARD -o OUT [options]   place the unlocked parts (existing tracks are removed)
      --make-room IC4,IC7 [--radius 8] [--reach 15] [--clear-copper] [--free-rf]
                           on a board placed (and routed) already: the small parts within
                           R mm of those chips, and those beside the board, are taken off and
                           put back one at a time on the nearest place that fits (as room finds
                           it, copper kept clear) by the pin they serve: crystals, capacitors,
                           then the rest by where they stood; what serves the chips is freed
                           wherever it stands. Every other part stays; only the copper at the
                           freed parts' pads is taken up, with --clear-copper all within R mm
                           of the chips (route --link open lays it again). Locked parts stay;
                           so do parts on nets of a class kept to its layers or without vias
                           (RF), copper and all, unless --free-rf
      --from-here [--radius 2] [--reach 15]
                           on a board placed near a fit already (by hand, or every part
                           where an earlier revision has it): only the small parts that stand
                           in one another's way (courtyards, pads too near) and those within
                           R mm of them are put back as --make-room does, by the pins they
                           serve; chips, connectors and locked parts stay and are named
      --area X0,Y0,X1,Y1 [--reach 15] [--clear-copper] [--free-rf]
                           the same for the small parts that stand in a rectangle of the board
                           (a crowded cell that check --hot names): they are taken off and put
                           back by the pin they serve, nearest first, where room is
      --fit                choose the board size: a rectangle drawn around the result
                           (always when the board has no outline)
      --size WxH           board size in mm, when you have decided it
      --corner R           corner radius of the outline drawn, mm; 0 leaves the corners sharp.
                           Default: as the board had them, or 3 (a tenth of the shorter side on
                           a small board). Less where a pad or a part stands in the corner
      --utilization X      share of a chosen board covered by parts, default 0.3
      --aspect X           width to height ratio of a chosen board, default 1.4
      --spacing MM         free space between courtyards, default 0.5
      --snap MM            the routing grid the parts are snapped to at the end, default 0.1: each
                           part not locked moves by less than half a step so that the middles of its
                           pads stand on grid points, the small pads first (route --grid MM for
                           another grid; 0 = off). With --make-room, --from-here and --area only
                           when given, and then every part not locked is snapped, those that
                           stayed too. To snap a board and do nothing else: pcbcraft snap
      --sides front        bring the unlocked parts on the back to the front first (needs KiCad);
                           without it every part stays on the side it is on
      --style NAME         balanced (default), compact, roomy, grouped, grid
      --group X            how strongly the parts of one schematic sheet hold together, default 0.5
      --tie X              how strongly a bypass capacitor is pulled to the supply pin it serves, a
                           crystal to its chip and a load capacitor to its crystal, default 3 (0 = no pull)
      --align X            how strongly small two-pad parts form rows, default 2.5 (0 = not at all)
      --shy X              what a millimetre missing between two parts that wish to stand apart
                           costs, in mm of wiring (default 1, 0 = wishes ignored)
      --seed N --effort X --no-rotate
      --gpu [--cands 1024] [--gens 10]
                           place on this machine's GPU instead: that many placements at once from
                           random starts, the best bred on for that many generations, the winner
                           made free of overlap. Keeps off locked copper and areas closed to parts.
                           Goes with --seed, --snap and --fit; takes seconds, so try several seeds
      --charge S[,POWER[,REACH[,EDGE]]]
                           with --gpu: every pin is a charge, and pins of different nets
                           push each other apart, so that the nets get room between them. S is
                           the strength (3 is a start), POWER how fast it falls with distance
                           (2; 1 reaches far), REACH where it ends, mm (4; 30 goes with power 1),
                           EDGE the board's edge as that many charges pushing the pins inward (0).
                           The pins of a net a plane carries (a ground or a supply with a layer
                           of its own) carry no charge: a via joins them where they stand.
                           3,1,30 unless told on boards of up to 170 parts, where the routing
                           left fewer nets open after it; none leaves the charges out
      --net-charge FILE    with --gpu --charge, a trial: each net's charge times a factor of its
                           own, so that the nets named get more room round their pins (or less).
                           FILE has a net on a line: NET FACTOR, the net's name, blanks, a number
                           of 0 or more. Nets it does not name have 1. route --raise-open FILE
                           makes the file from the nets a routing left open
      --yards shared|apart with --gpu, a trial: the rule of the courtyards. shared: courtyards
                           may lie over one another, and no pad or body of a part (its pads and
                           what the footprint draws on F.Fab) may stand on the courtyard of
                           another, so that the room between two parts is the larger of theirs
                           and not the sum. The choice is kept in the project beside the board
                           (KiCad's courtyard overlaps ignored there), and check, probe and route
                           read it from there. apart: as KiCad checks them, the default
      --angle DEG[,ROUND[,LEAST]]
                           with --gpu, a trial: parts stand at any angle, to a tenth of a degree,
                           not at quarter turns only, and the angle is found with the place. DEG
                           is how far a part may turn for each mm it would move (5 is a start),
                           ROUND how far a courtyard's corners are rounded for it, mm (1; 0 keeps
                           them square, as KiCad checks them), LEAST the turn off its quarter
                           turn below which a part is left at the quarter turn, degrees (2; 0
                           keeps every turn). Parts bound to an edge, parts
                           whose turn is fixed and parts of several boxes keep quarter turns.
                           Route such a board with --router fluva --any-angle
      --settle STEP[,ROUNDS[,ROUND[,MOVES]]]
                           with --gpu, a trial: after the placement every part is turned where it
                           stands to the angle that brings its pins nearest those they join, in
                           steps of STEP degrees and then to a tenth (1 is a start; 90 keeps
                           quarter turns), ROUNDS times (4), corners rounded by ROUND mm (1; 0
                           keeps them square, as KiCad checks them: --settle 1,4,0).
                           With MOVES (300 is a start) parts are shifted and turned at once as
                           well, that many sweeps, where no connection gets longer
      --anyway             with --gpu: take the new placement also where it is more crowded than the
                           parts as they stood, or has more pads too near each other. Otherwise
                           a board already placed is then left as it is, for the routing leaves
                           more nets open on the new one; up to 1.5 times as crowded is taken
                           where it leaves half the courtyard overlaps or fewer
      --loose-zones        with --gpu: let parts leave the zone of their ground or supply where it
                           covers a part of the board only; they stand on it otherwise
      --loose-rows         with --gpu: move also the parts that stand in regular rows or grids
                           on the board already (keys, lamps); they stay where they are without it
      --halo ADD[,FILL]    with --gpu, a trial: ADD mm more room round every part than the
                           engine's own (below nought less: -0.125), and FILL the most of the
                           board the parts with their room may take before it is drawn in
                           (0.8). The placement's line says what was asked
      --svg FILE           picture of the result
  pcbcraft route  BOARD --link NET|REF.PAD|open [--link …] [--avoid X1,Y1,X2,Y2]… [--on LAYER,…]
                 [--corridor X1,Y1,X2,Y2,… [--corridor-width MM] [--change-at X,Y]] [--width MM] [--gap MM] [--via DIA/DRILL] [--anew]
                 [-o OUT]
                                           add what joins up the nets named and touch nothing else: their
                                           own copper stays and is built on, every other net's stays where
                                           it is. --avoid keeps the new copper out of a rectangle, --on to
                                           those layers (one layer: no vias). --corridor leads the nets
                                           as a bundle along a path you give, from their pads at one end
                                           to their pads at the other, side by side on the first layer
                                           of --on (more than fit side by side cut across onto
                                           the next layers of --on; with --change-at X,Y on the first
                                           of --on up to that point of the path and on the second after
                                           it, a via for each lane in a row across the bundle, or along
                                           it where the far pads stand in another order and the lanes
                                           cross over there; a part the path passes between its ends
                                           gets a via on each pad's lane and a stub to the pad, fly-by),
                                           their old copper up first: the new copper stays in a strip
                                           --corridor-width wide along the points (room for the bundle
                                           twice over when not given) and round the nets' own pads, and
                                           a leg that would run into other copper is moved aside in it; with
                                           --pair too. --width and --gap: the new
                                           copper this wide and this far from other nets (an impedance
                                           line; a pad too small for the width needs a neck laid first
                                           with copper --track). --via: the new vias this size, a via
                                           into a ball too (--in-pad), over the nets' class. --anew takes the nets' copper up first
                                           and lays them again. Per net: links open before and after,
                                           pieces kept, tracks and vias added, and why one failed
                                           --name NAME with --corridor keeps the corridor with the
                                           project (one that was not laid is not kept): a whole route lays it first, held while the rest is
                                           routed round it (--no-corridors leaves the kept ones out);
                                           a later --link or --pair of other nets goes round its strip
  pcbcraft corridors BOARD [--remove NAME] [--json]
                                           the corridors kept with the board, as the runs that laid them
  pcbcraft route  BOARD --pair NET,NET [--width MM] [--gap MM] [--via DIA/DRILL] [--avoid …]… [--on LAYER,…] [-o OUT]
                                           a differential pair as a pair: two tracks --width wide (the
                                           class's track) --gap apart (the class's clearance) side by side
                                           all the way, changing layer only together through a via pair,
                                           into the two pads at each end; where an end's two pins stand
                                           apart (two rows), each line goes its own way to its pin from the
                                           part's front (a fan-out). Their copper is laid anew; the
                                           rest of the board stays. Refused, with the reason, where the pair
                                           would cross, branch or has no room; tune then evens their lengths
  pcbcraft route  BOARD --sense FROM:TO[,FROM:TO…] [--width MM] [--avoid …]… [--on LAYER,…] [-o OUT]
                                           a sense (Kelvin) line from pad FROM to pad TO of the same net,
                                           as from a header pin to a shunt's pad: it touches no other
                                           copper of the net on its way, keeps the net's clearance from it,
                                           and comes into TO from the side away from where the net's own
                                           copper comes in, by a short stub. What joined FROM to the net
                                           before is taken up. The line is locked, so later routing and
                                           tighten leave it; a zone of the net on its layer would pour up
                                           to it and is named
  pcbcraft route  BOARD -o OUT [options]   route the board (existing tracks are replaced). With links
                                           left open it ends with what would cure them, kind by kind:
                                           fill (a zone not filled joins them), walled (a pad with no
                                           way out: room or a via by it, not more layers), room (more
                                           signal layers, a larger board or another placement)
      --router vinka|fluva the router. VINKA, the grid router, the default: a search on a fine
                           raster, the nets negotiating for its points. FLUVA: tracks by exact
                           geometry, off any raster; every piece checked against the rules as it
                           is laid, so the board it hands back has no fault it answers for. It moves
                           other nets' copper only where the board comes out better, and tells every
                           link it leaves open with the reason (needs the room of NET, the search
                           spent its casts, walled in by pads or kept copper). Try it for fewer vias
                           and less copper (about a third fewer vias than VINKA on dense boards);
                           it is slower and still leaves more open. The escape vias of dense parts
                           and the vias in pads named (--fanout-pitch, --in-pad, --learn) it takes
                           from VINKA's own planning (a ball its neighbours wall in gets its via
                           without being named; one walled in by routed copper needs --learn);
                           after its passes a rescue tries the nets left
                           open once more with deeper moves. Not yet: blind and buried vias, a
                           narrower track into a narrow pad, pairs. Its search
                           lays any angle; runs keep to 45° steps (--any-angle: any). Its knobs: --via-cost and
                           --dir-penalty (unset, its own prices: via 2.5, dir 0.3), --max-iter
                           (its passes, 8 at most), --passes 0 (no polish sweep), --no-centre.
                           docs/fluva.md tells how it works. grid and free, the old names, are
                           taken too
      --any-angle          with --router fluva, a trial: tracks run at any angle, not in 45° steps;
                           for a board whose parts stand at any angle (place --gpu --angle)
      --terrain W[,POWER[,REACH[,EDGE[,DROP]]]]
                           with --router fluva, a trial: every pad is a charge of its net, all of
                           them a terrain of hills, and a track costs more the higher it runs
                           among other nets' charges (the clearance stays the hard rule). W is
                           the weight (1 is a start), POWER and REACH as place --charge (2 and
                           4 mm), EDGE the board's edge as a slope (0), DROP 1: a net that is
                           joined lets its charges go
      --replace STAGES[,CANDS[,GENS]]
                           with --router fluva, a trial: the placement is asked again of the GPU
                           while the board is routed. The nets are routed in STAGES stages (3 is
                           a start), shortest first; after each the parts no copper has come to
                           yet are placed again, the others and the copper standing in the way,
                           nets that are joined without their charge; then the whole board is
                           routed anew on the placement that came of it. CANDS and GENS of each
                           asking (128 and 2). It moves parts: the output holds the new
                           placement. --charge and --angle as place --gpu takes them say how the
                           parts are placed again (give those the board was placed with), and
                           --net-charge FILE with --charge gives the nets' charges their factors
      --balance BETA       with --router fluva, a trial: the copper is spread evenly over the
                           layers for tracks. Before each net a layer costs its own cost times
                           1 + BETA x (the copper area on it - that on the emptiest layer) / the
                           mean of them, pads and vias counted. 1 is a start: shorter copper,
                           more vias. 3 was too much
      --raise-open FILE[,FACTOR]
                           a trial, with any router: after the routing every net left with open
                           links has its charge factor in FILE multiplied by FACTOR (1.5; 2 was
                           too much). Nets a plane carries are left aside. FILE is made if it is
                           not there, and the other nets' lines stay as they are. place --gpu
                           --charge 3 --net-charge FILE then gives those nets room, and the two
                           commands are a loop. Keep the best round, not the last (two or three
                           rounds help on a large board, then the rounds swing), and count
                           clearance faults and dangling tracks with the open links
      --yards shared|apart a trial: the rule of the courtyards for this routing, whatever the
                           project says (see place)
      --grid MM            routing grid, default 0.1
      --layers h,v,45,135,x,any,plane   direction per copper layer, front first; x is both
                           diagonals (default: front h, back v, inner layers in turn 45, 135, any, h, v
                           and round again; inner layers whose zones cover the board are planes)
      --plane NET          net carried by a plane: surface pads only get a via
                           (default: nets with a zone covering half the board on an inner plane layer)
      --no-planes          route plane nets as tracks too
      --skip NET           leave a net alone
      --width MM --clearance MM --via DIA/DRILL   override the design rules of the Default class (a net in a class of its own keeps its class's; --link takes --gap for this run)
      --max-iter N         negotiation rounds, default 120
      --via-cost MM --dir-penalty X --turn-cost MM
      --layer-cost F.Cu=2  a step on that layer costs that many times one on the others: the copper
                           goes on the other layers where it can (a two-layer board with leaded
                           parts is routed by hand on the side they are soldered on)
      --fanout-pitch MM    parts with pads closer than this get an escape via for every pin before
                           routing, neighbours in turn near and far (default 0.8, 0 = off)
      --rescue-seconds S   how long the rescue of the nets left open may take (default: as long as
                           the routing before it, 10 minutes at the least; none = no limit); it
                           tries the cheapest nets first, tells how far it is every 30 s, and
                           names what it left (route --rest goes on from there)
      --max-minutes M      how long the routing, the rescue and what follows may take together
                           (default 120; none = no limit; the tidying and the late joining get a
                           twentieth of it each at the least): a board far too crowded otherwise goes on for hours.
                           What is laid by then is kept, free of overlap, and it is told
      --jobs J             the rescue tries open nets on J cores side by side, then keeps for
                           good only what gained there (default: the cores but one, as many as
                           the memory holds copies of the router; 1 = one after another). FLUVA:
                           J runs side by side, each a little differently (how far it looks
                           ahead, the order of the nets), and the best is kept (default 10, the
                           same result on any machine; 1 = one run)
      --in-pad U1.A3,U1.B4 those balls of fine-pitch parts get a via in the pad (filled and
                           capped) before anything else, as the balls boxed in by their
                           neighbours do; a named ball that cannot get one is told, with why.
                           The pads in the rows of a leadless part (DFN, QFN) too: the via
                           towards one end, neighbours by turns. --in-pad Q11 names every
                           such pad of the part.
                           With --rest and --link too: a ball gets its via in the run that
                           routes its net
      --learn N            route, give the balls and row pads of fine-pitch parts that the
                           failure is walled in at, and the balls of a plane net its plane did not reach, a via in
                           the pad, and route again from the start, at most N more
                           rounds, until a round no longer lowers the open links; the best round
                           is kept and its pads are told as --in-pad for the next route. Then
                           each pad still walled in gets a via of its own beside it where that
                           helps: 24 places round it tried side by side, other nets' copper in
                           the way taken up and routed again, kept when the open links fall
                           (or as many and fewer pads walled in); as long as the rounds took.
                           With --link too (--link open --learn 2): the nets asked are linked
                           again from the same start each round
      --one-way            route the board once. Otherwise a routing that leaves links open is made
                           once more without the straight pieces out of the pads (see --no-axial),
                           and the one with less undone is taken
      --no-thin            keep the default class at its width. Otherwise a routing that leaves
                           links open is made again with that class at the project's least track
                           (the fab's where the project names none, 0.1 mm at the least), the
                           clearance as it was, and the tracks are widened to the class's width
                           after it where they keep clear; pairs and matched nets keep theirs
      --no-heat-vias       leave the heat pad of a chip with the via that joins it. Otherwise it gets
                           more once all is routed, a millimetre apart, down to the plane or pour of
                           its net, where they clear everything: they carry the chip's heat away
      --no-beside          leave a pad walled in as it is. Otherwise a whole routing that leaves
                           links open ends with the last step of --learn: a via beside each
                           pad walled in, never in it, kept where fewer links are open for
                           it; a minute, or a tenth of the routing's time if that is more
      --grow MAX           where links between two parts found no way through, make the board
                           larger and route it again, 5 % a side at a time, up to MAX percent
                           more area. The board is cut from edge to edge beside those links and
                           the halves moved apart: connectors stay at their edges, screws in
                           their corners, notches as they are. Kept is the smallest board with
                           the fewest links open; two steps that gain nothing end it. Not for a
                           board whose size is given (a shield, a box): locked parts move too.
                           The size and the reason go into the board's notes
      --layers-to N        where links are still open for want of room (after --grow, when both
                           are given), add two copper layers at a time, up to N, and route the
                           board again on each. The layers added are free in direction, a plane
                           on the last inner layer stays next to the back, the build-up is the
                           fab's usual one at the board's thickness, and classes held to an
                           impedance get their widths for it. Kept is the board with the fewest
                           layers and the fewest links open; the reason goes into its notes
      --shy N              how much dearer a step is inside the distance two classes wish to keep
                           apart, per net near by and twice that within half the distance
                           (default 1 = twice and three times as dear, 0 = wishes ignored)
      --cut-pour N         how much dearer a step is across another net's pour on a signal layer,
                           where no plane of that net joins what the track cuts apart (default 1 =
                           twice as dear, 0 = pours left out of account)
      --no-mend            leave planes cut apart. Otherwise the nets of vias that cut one are
                           joined again round those places, with --link and after a whole routing,
                           and pieces of a plane that do not meet are joined with a track
      --passes N           optimisation passes after the first routing, default 3 (0 = stage one only)
      --no-centre          leave tracks where the search laid them. Otherwise stage two ends by
                           sliding every stretch of track that has copper or the edge on both
                           sides to the middle between them
      --no-axial           tracks may come into pads any way. Otherwise every surface pad gets a
                           short straight piece out of its middle along its length before routing,
                           where it fits, and the router meets the pad at its end; a net left open
                           so loses its pieces and is routed again freely. After routing (also
                           with --link, --rest) an entry from the side, at a slant or off the middle
                           is laid again so where there is room
      --blind              vias may be blind or buried, as the fab makes them on the board's
                           build-up (1+N+1: laser holes from each outer layer to the next one in,
                           buried holes through the middle, stacked on one another where a via goes
                           deeper): each joins only the layers it must, and the escape of a ball
                           under a dense part goes only as deep as its ring needs. A board in
                           several pressings, quoted by the fab after review
      --hdi STRUCT         blind vias of this structure: 1+N+1, 2+N+2 or 3+N+3 (laser steps on each
                           side), with the words no-buried (none through the middle), cores (buried
                           through each core too), steps (buried after each pressing), staggered
                           (no hole stacked on another); no-laser: buried holes only, through the
                           middle (and its cores with cores; the cores alone, pressed once, with
                           cores no-buried), on any build-up; or holes one by one, L1-L2,L2-L5; or any
                           (any hole, which no fab builds). A build-up the laser cannot go through
                           is refused, with the fab's build-ups that it can
      --rest               route only what is open and keep every other track where it is: for a
                           board where some nets were taken up by hand, or did not get through
      --svg FILE           picture of the result
      --no-tighten         leave the copper as routed: route, route --link, --rest and a move that
                           routes pull what they laid tight (tighten); a net that costs a link or a
                           clearance when pulled tight keeps the copper it was routed with, and is named
                           for it; the copper the board had before, pairs, nets held to a length and
                           lines laid with --width or --gap stay as they are

  pcbcraft explore BOARD [--branches N] [--place] [--generations G] [--keep K] [--jobs J] [--stale S] [-o DIR]
                                           many branches at once, each on its own processor core, and
                                           the results ranked. The branches route the board as it is
                                           placed, each with other routing parameters; with --place each
                                           branch places with its own seed first (place options apply).
                                           Takes the options of route, --rest too: then every branch
                                           routes what is open around the copper there is. The best K (default 3) become
                                           restore points, the best one last; with -o DIR they are
                                           written there instead.
      --generations G      breed: the best K of each generation are the parents of the next, whose
                           branches are their placements shaken a little (with --place) or their
                           routing parameters with a knob or two turned. Stops early when all K
                           have nothing left to settle. K is how many boards you want in the end.
      --jobs J             branches run side by side here (default: all cores but two). Through
                           the service every branch is a run of its own in the same queue
                           (pcbcraft queue --rank --batch N, N the explore's own number): the
                           daemon decides how many go at once, two branches in the room of one
                           other run, and --jobs only holds this explore back to J at a time
      --share REMOTE       put the branches in a queue at a git remote (a name such as origin, a URL
                           or a path) so that other machines can take some: see worker
      --effort NAME        look, normal, thorough or relentless: the branches and generations that
                           `pcbcraft probe` lists for that name. --hurry uses every core.
  pcbcraft probe  BOARD [--hurry] [--json]
                                           a quick look before work is spent: one round of routing, an
                                           estimate of how hard the board is and why, how long a run takes
                                           here, and what each amount of effort would run and cost in time
  pcbcraft daemon [--listen ADDR] [--jobs N] [--host NAME]... [--store DIR] [--view-only]
                  [--user-header NAME]
                                           the service of this machine: every route, place and explore
                                           goes through it. It queues the runs (N side by side,
                                           default half the cores; the branches of an explore are
                                           runs of their own, two in the room of one other run),
                                           gives each its share of the cores,
                                           and keeps of every run the board, schematic and rules that
                                           went in, the parameters in full, and the board, log and
                                           figures that came out. A command starts one when none
                                           runs; run it yourself to keep it up or to set it up. It
                                           listens on this machine only (default 127.0.0.1:7262) and
                                           shows its runs to a browser there; --host NAME lets a
                                           proxy in front use that name. The page lists the runs
                                           (newest first, a page at a time as the list is scrolled,
                                           or the best first), shows one with its files, picture
                                           and log, sets runs side by side, and makes a run again
                                           with other parameters, on the files the store kept and in
                                           the store alone; --view-only takes that away, and
                                           --user-header NAME is the header the proxy names the
                                           person with. A daemon whose pcbcraft was replaced on disk
                                           makes way for the new one when nothing runs. settings.json
                                           in the store ({\"listen\": \"ADDR:PORT\", \"hosts\": [NAME..],
                                           \"jobs\": N, \"view_only\": true, \"user_header\": NAME}) sets
                                           the same for every daemon of the store, whoever starts it:
                                           the way to give the page an address in the local network
  pcbcraft daemon status | stop            whether one runs and how busy it is; end it and its runs
  pcbcraft db     [init | import [--runs|--releases] [--replace] [--from DIR] | export DIR [--host H|--all]
                  | log [N] [--json] | releases [N] [--json]]
                                           the service's runs and the releases also in a PostgreSQL
                                           database, for every machine in one place: where it is and
                                           what it holds (as JSON), the tables made or brought up, the
                                           runs kept in files and the releases of the workspace's
                                           projects (their tags) taken in, written out again, the last
                                           ones. pcbcraft release keeps each new release and every part
                                           on it there by itself. Set
                                           with \"db\": \"postgresql://USER@HOST/DB?sslmode=verify-full&
                                           sslrootcert=CA.pem\" in the store's settings.json or
                                           PCBCRAFT_DB; the password from PGPASSWORD, ~/.pgpass or
                                           the Keychain entry pcbcraft-pg. Spoken to by the program
                                           pcbcraft-store beside pcbcraft; without a database the
                                           files are the store, as before
  pcbcraft queue  [--all] [--board NAME] [--batch N] [--json]
                                           the runs of the service, the newest last: number, state,
                                           command, board, open links, vias, copper, seconds
  pcbcraft queue  --rank [--board NAME] [--batch N] [--top 10] [--json]
                                           the runs that left a board, the best first: fewest open
                                           links, then faults, vias and copper. With --board the
                                           trials of one board, whatever made them: other parameters,
                                           other placements, the page
  pcbcraft queue  add BOARD|FOLDER... [--note TEXT] [--idle] -- route|place [OPTIONS]
                                           one run for every board named (a folder: the boards in
                                           it), all with the command and options after --, left with
                                           the daemon as a batch. For trying several placements of
                                           one design side by side. The boards the runs write stay
                                           in the store: none of yours is written over. Then
                                           queue wait --batch N, queue --rank --batch N, queue take.
                                           --idle leaves them for the machine's spare time: one core
                                           each, the lowest priority, only while the hour's share of
                                           the cores (settings: optimise.night, night_share,
                                           day_share) is free of other work, and with away_min not
                                           while someone works at the machine; every other run goes
                                           first. They run a copy of this build, kept in the store,
                                           so a build made meanwhile does not change them
  pcbcraft queue  take N BOARD [-m NOTE] | take N -o FILE
                                           the board run N wrote, out of the store: made the board
                                           of the project BOARD (what was there is kept as a restore
                                           point, the new one is a point with the run's parameters
                                           and figures), or written to FILE
  pcbcraft queue  show N [--json]          one run: its command, what it read and wrote (kept by
                                           content, the first letters of each file's SHA-256), the
                                           parameters in full and the figures
  pcbcraft queue  log N                    what run N said
  pcbcraft queue  wait [N]... | --batch N  wait for these runs, for the runs of a batch, or for
                                           every run not yet over
  pcbcraft queue  cancel N                 end a run that waits or runs
  pcbcraft optimise BOARD [--weights acute=10,right=1,via=3,power=2,neck=1,style=1] [--off]
                                           flag the board: from now on the service of this machine
                                           works on it whenever it has cores to spare, and writes
                                           nothing to it. A board routed in full has every net in
                                           turn taken up and laid again with the rest as it is, all
                                           of them side by side; the nets that came out better
                                           (fewer sharp corners, shorter, fewer vias; supply nets
                                           weigh more, and so does a track narrower than its class
                                           asks) go into the board, each widened where it has room
                                           and checked there, and rounds follow until one gains
                                           nothing. Before that, what is narrower than its class
                                           is widened where it lies and has room. A board with
                                           links open has them routed again with other parameters,
                                           and with a part or two that is not locked pushed a
                                           little aside near the trouble; the best board of a round
                                           starts the next. What is found stays in the store; when
                                           the board's file changes the work starts anew from it.
                                           --off takes the flag off
      --weights LIST       what a sharp corner, a right angle, a via and a millimetre of a supply
                           net (a class with a wider track than the board's default) weigh, in
                           millimetres of plain track; neck is how much a track narrower than its
                           class asks counts for it: at 1 as its resistance does (at half the
                           width a millimetre counts as two), at 0 as any other; style=1 (the
                           default) lets the style a hand would rate the copper by (pcbcraft
                           style) decide before the copper, style=0 leaves it out
  pcbcraft optimise [--json]               the flagged boards: which is worked on, which is settled,
                                           what was found, and how much of the machine they have
                                           now. The store's settings.json says when and how much:
                                           \"optimise\": {\"night\": \"22-7\", \"night_share\": 0.8,
                                           \"day_share\": 0.25}, a share of the cores by night and by
                                           day, less what else keeps the machine busy; other runs
                                           never wait for this work
  pcbcraft optimise take BOARD [-m NOTE] | take BOARD -o FILE
                                           what the service found, made the board (what was there
                                           is kept as a restore point) or written to FILE. Refused
                                           when the board was changed since the work read it
  pcbcraft optimise BOARD --now [--rounds N] [--jobs J] [--weights LIST] [-o OUT]
                                           the same work done here and now, on J cores, and the
                                           board written when it is over
  pcbcraft lend [HOST:PORT] [--key KEY] [--name NAME] [--jobs J] [--min-free MB] [--follow]
                [--store DIR]
                                           lend this machine's spare cores to the daemon of another:
                                           it takes trials of the work on that daemon's flagged
                                           boards (pcbcraft optimise), does them at the lowest
                                           priority and gives the boards back. Runs until stopped.
                                           The daemon must listen where this machine reaches it and
                                           name a key in the settings.json of its store:
                                           \"helpers\": {\"key\": \"16 characters or more\"}. Here
                                           the same file may say it all, for a service that starts
                                           with the machine: \"lend\": {\"to\": \"HOST:PORT\",
                                           \"key\": \"...\"}, and \"optimise\" the hours and shares
                                           of this machine's own cores as for a daemon. What comes
                                           in is a board and a command of a known kind, checked
                                           word by word; the daemon measures every board it gets
                                           back itself. A machine that goes away or is slow costs
                                           nothing: its trials are done elsewhere
      --key KEY            the key the daemon's settings name (or PCBCRAFT_LEND_KEY)
      --name NAME          what this machine is called at the daemon (its own name otherwise)
      --jobs J             never more than J trials at once
      --min-free MB        the memory that must be free for each trial started (500)
      --night H-H, --night-share S, --day-share S
                           the hours of the night here and the share of the cores by night and
                           by day (22-7, 0.8, 0.25)
      --follow             when the daemon holds a pcbcraft of another build for machines like
                           this one (builds/OS-ARCH/ in its store), take it in the place of this
                           one and go on as that
      --store DIR          where the settings.json is read and the boards at work are kept
                           (the daemon's store on this machine otherwise)
  pcbcraft worker REMOTE [--jobs J] [--idle LOAD] [--poll S] [--stale S] [--once]
                                           lend this machine to the runs queued at a git remote you may
                                           push to. Runs until stopped. A worker runs nothing it
                                           receives: a job is a board file and numbers.
      --idle LOAD          take jobs only while everything else on the machine keeps fewer than
                           LOAD cores busy (for example 1)
      --once               stop when the queue is empty
      --clean              take every run out of the queue and stop

  place and route take --record FILE: the run as JSON lines (the board first, then one event per
  round), for replaying in the viewer.

  pcbcraft fiducial BOARD [-o OUT] [--count N] [--side front|back|both] [--dia MM] [--mask MM]
                      [--clear MM] [--edge MM] [--at X,Y]... [--rail X0,Y0,X1,Y1]... [--remove] [--json]
                                           add the round copper marks an assembly machine finds the
                                           board by, until each side with parts to place has three
                                           (--count), in three corners of four so the board turned
                                           round or over does not look the same: copper 1 mm (--dia)
                                           in a mask opening of 2 mm (--mask), the area 3 mm across
                                           (--clear) bare of copper, holes, parts and print, at least
                                           3 mm (--edge) from the edge and from a V-cut. On a panel
                                           they go on its rails (the strips past the V-cuts without
                                           a board's copper, or those given by --rail), in the middle
                                           of a rail narrower than twice --edge. --at puts them where
                                           told. Not in the BOM nor the placement file (FID1 …).
                                           --remove takes away the marks made here; check says
                                           whether the board has its marks and they are sound

  pcbcraft testpoints BOARD [-o OUT] [--all] [--net NAME]... [--front] [--size MM] [--pitch MM]
                      [--guides [N]] [--pin MM] [--collar MM] [--pin-mount MM]
  pcbcraft testpoints BOARD --turn back|front [-o OUT]
                                           turn the board's test points over to one side, the side a
                                           bed of nails touches: their tracks on the side they leave
                                           are taken up; route --link open lays them again
                                           add a test pad to every named net (with --all also to
                                           nets without a name of their own); route again afterwards.
                                           --pitch keeps the pads that far apart, centre to centre,
                                           for the probes of a fixture (2.54 for P100; what is made
                                           without it suits P75). --guides makes holes for the guide
                                           pins of a fixture near three corners (or N), 0.1 mm larger
                                           than the pin (--pin, default 1.6), each in a ring bare of
                                           copper for the pin's collar to rest on (--collar, its
                                           diameter, default 5.5); the pads keep off the room the
                                           pin's nut takes on the fixture (--pin-mount, the hole for
                                           the pin's shank there, default 3.7)
  pcbcraft jig    BOARD [-o OUT] [--probe P50|P75|P100] [--sockets] [--pin MM] [--collar MM]
                      [--pin-mount MM] [--margin MM] [--no-headers] [--module auto|WxD]
                      [--unit MM] [--room MM] [--tester BOARD] [--bridge A=B]... [--guides H1,H2]
                      [--json]
                                           a bed-of-nails fixture for the board, as a board of its own:
                                           a spring probe under every test point on the probed side
                                           (mirrored: the board lies on it face down), a hole for a
                                           guide pin under every hole of the board that fits one, pin
                                           headers that bring every probed net out, and mounting holes.
                                           Beside it the pin map (.pins.json): probe, net, place on the
                                           board and on the fixture, header pin. Points too near each
                                           other for the probes stop it. In the workspace the fixture
                                           is a project of its own, NAME_jig; route it like any board.
                                           --sockets: probes in sockets, not soldered in. --pin-mount:
                                           the hole for a guide pin's shank (default 3.7). --module
                                           takes the fixture's size from a grid, so that fixtures stand
                                           side by side on a shelf and share frames: auto is the
                                           smallest standard module (2x3, 2x6, 3x4, 4x6, 6x6, 6x12)
                                           that holds the board, and names a smaller one of any steps
                                           when there is; 6x4 that many steps wide and deep, turned
                                           only when the board does not go in so. A step is 36 mm
                                           (--unit): twelve go across a 19-inch rack. --room keeps a
                                           strip at least that wide free above the board, for what the
                                           fixture carries besides probes.
                                           --tester seats a tester on the fixture: a board made from a
                                           schematic of its own, with a part named after every test
                                           point (TP1 …). Those parts go under the points and are
                                           locked, the fixture's holes, outline and print are added, and
                                           no headers are made. The tester's parts keep out from under
                                           the board, and the fixture gets a module with a strip of
                                           60 mm for them and 20 mm around the board unless --module,
                                           --room or --margin say otherwise;
                                           place and route the rest. BOARD may be a project's name.
                                           A panel (nets T-…, M-…: KiKit's) gets a section for each
                                           board in the pin map, guide pins only in its rails' holes,
                                           and --bridge joins its boards as the product's cable does,
                                           each by a DIP switch: M-J5=T-J1 pin for pin, or two nets
                                           by name (M-/CAN_H=T-/CAN_H); repeat for more cables.
                                           --guides names the holes for guide pins (default: all that
                                           fit; on a panel those beyond its boards, in the rails)
  pcbcraft fill   BOARD [-o OUT]           pour the zones (KiCad does it; needs KiCad installed). The
                                           check then counts what a pour joins: a ground pour on an outer
                                           layer connects pads no track goes to. A pour is dropped again
                                           when tracks, vias or parts change, since it no longer fits
  pcbcraft fab    BOARD [-o DIR] [--variant NAME|all]
                                           manufacturing files for JLCPCB: Gerbers and drills in a zip,
                                           bill of materials, placement list (angles and places as
                                           JLCPCB's library counts them, told from its footprints;
                                           names the parts to look at in its preview; a part's field
                                           JLCPCB Rotation Offset, degrees, or JLCPCB Position
                                           Offset, x,y in mm, wins), assembly drawings (a
                                           page a face with parts, not fitted crossed out), the
                                           fabrication drawing (size, holes, build-up, notes;
                                           default DIR: fab), and
                                           the papers for whoever reviews the design: the schematic as
                                           a PDF, the board on paper at its true size and the report
                                           of the board (pcbcraft report). Says where
                                           the board has no way in for a probe (release refuses it),
                                           and where
                                           the board is not what the schematic beside it says. The
                                           files are named after the board and its revision. A board
                                           that is not a release is made as a trial of the next
                                           revision, and the boards say so in print: r4-x
  pcbcraft mark   BOARD [-o OUT] [options]
                                           print on the board what it is: its name and revision in
                                           letters, and the same as a code a camera reads. Each mark
                                           gets a clear spot near the edge, off pads, parts and other
                                           ink, on the front where there is room, else on the back;
                                           where the parts' names leave no spot, the marks go first
                                           and the names are placed around them. A mark that is on
                                           the board stays where it stands (move it in KiCad as you
                                           like) and only says something new. The name is the one in
                                           the board's title block, else the project's. Corner tags
                                           too, the corner codes of pcbcraft frame without the frame:
                                           a small Data Matrix F1-F4 (B1-B4 mirrored on the back) in
                                           the clear spot nearest each corner, for a camera or glasses
                                           to find where the board lies and which side is up; a corner
                                           without room is told and goes without
      --name NAME          another name, written into the title block too
      --code qr|dm|none    QR code (default), Data Matrix (smaller, for a tight board) or no code
      --module MM          side of one square of the code, default 0.5
      --tags both|front|back|none   the sides that get corner tags (default both)
      --corners tl,tr,br,bl  the corners that get one (default all four; three are enough to tell
                           how the board is turned). A tag keeps its number: F1 is top left as
                           the front is seen, F2 top right, F3 bottom right, F4 bottom left
      --tag-module MM      side of one square of a corner tag, default 0.3 (3.6 mm a tag)
      --dark-ink           the ink is the dark colour (a white board printed in black); otherwise
                           the code is a patch of light ink with the dark squares left open
                           (--light-ink says so outright)
      --label WxH|none     keep a frame free for a sticker of this size in mm, put on after
                           assembly: what was fitted, the serial number (default: the workspace's)
      --logo FILE.svg|none a drawing of one colour, --logo-width MM wide (default 10). Paths and
                           plain shapes are read; letters must have been turned into paths
      --height MM          height of the letters of the name, default 1.5
      --side front|back    where marks without a spot go; marks that stand stay
      --again              find new spots for all of them
  pcbcraft release BOARD [--rev rN] [-m NOTE] [--accept] [--no-probe WHY] [options of mark]
                                           give the board its next revision (r1, r2 …) for good: the
                                           revision is printed on it, the manufacturing files are made
                                           from exactly that into releases/rN of the project, and all
                                           of it is committed under a git tag of the same name. A
                                           board that says r3 is from then on what the tag r3 holds.
                                           Refused while links are missing, copper is too near or the
                                           board is not what its schematic says (pcbcraft update),
                                           unless --accept says they are as they should be. Refused
                                           too when the made board could be measured only with wires
                                           soldered on: no logic header, no test points (the
                                           logic-header skill, pcbcraft jig), unless --no-probe says
                                           why; the reason goes into the notes and the release. The
                                           next change to the board makes it a trial of the revision
                                           after: r4-x, in print too
  pcbcraft code   TEXT [--kind qr|dm]      a code for any text, shown in the terminal
  pcbcraft proof  BOARD [--paper a4|a3] [-o FILE.pdf]
                                           the board on paper at its true size, as a PDF: where the
                                           parts stand, what is printed on each face, and every copper
                                           layer, side by side on as many pages as it takes (default:
                                           A4, into the fab folder). For laying real parts on, and
                                           holding against a box. Print at 100 %; every page has a
                                           ruler to check that the printer did
  pcbcraft report BOARD [--text] [--json] [-o FILE.pdf]
                                           the report of the board as a PDF, for whoever reviews it
                                           (default: into the fab folder; fab and release write it
                                           too): why the board exists, the design decisions, what to
                                           look out for, what was measured, how it stands (revision,
                                           check, history, open questions) and what is done with it
                                           once it is made, with a picture of the board and the list
                                           of the manufacturing files. The telling comes from the
                                           project's notes; says which part of it nobody has written.
                                           --text prints the words of the report and writes nothing
  pcbcraft review BOARD [-o DIR] [--send URL] [--challenge URL] [--widget URL] [--questions FILE]
                 [--no-checklist] [--no-models] [--by NAME] [--page DIR] [--rc] [--days N] [--variant NAME] [--json]
                                           the board for others to review, as a folder of plain files
                                           that any web server serves as it is (default: review in the
                                           fab folder): the board to turn in 3D and 2D, the schematic,
                                           the Gerbers drawn as made, every manufacturing file to take,
                                           and questions to answer: a checklist, the project's open
                                           notes and warnings, and those of --questions (one a line,
                                           # group lines, @U3 or @net:VCC for what it is about).
                                           --send: the address the answers are posted to (a form
                                           service; --challenge and --widget for one that asks for a
                                           proof of work), else the reviewer saves them as a file.
                                           --rc: a candidate of the next revision: the project is
                                           committed and tagged r2-rc1, r2-rc2 … (the same one again
                                           while the board is unchanged), and the boards say so in print.
                                           --days N: open for answers N days; the page says until when.
                                           Whoever has the folder's address sees the board: put it
                                           where only those you give the address find it
  pcbcraft variant BOARD [NAME [--add [--from OTHER] | --remove | --rename NEW]] [--set REFS (--dnp | --fit |
                 --value V | --field NAME=VALUE)] [--json]
                                           design variants: one board fitted in several ways (KiCad 10's
                                           own, kept in the board and its schematic). Without NAME the
                                           variants and what each does differently from the default;
                                           --set changes parts in NAME (REFS: R1,R2 or TP1-TP9; NAME
                                           default: the parts themselves, --dnp or --fit). --json: the
                                           variants, every part fitted or not in each, and the links a
                                           variant cuts (also told by pcbcraft check).
                                           pcbcraft fab --variant NAME|all makes each one's files
  pcbcraft reviewers BOARD [--add NAME [--required] [--area GROUP …] | --remove NAME] [--json]
                                           the named reviewers of the project (reviewers.json, names
                                           only): each review gives each of them a link of their own
                                           (ADDRESS#k=KEY), so the page and the answers say who it
                                           is. --required: their answer is needed before a release.
                                           --area: the groups of questions that are theirs, shown
                                           to them first
  pcbcraft enclosure BOARD [--all] [--json]
                                           what the board asks of a box around it, for whoever designs
                                           one: the outline, the thickness, the mounting holes, how
                                           high the parts stand (from their 3D models; a guess is
                                           marked ~), and the parts a box has to know one by one:
                                           those at the edge and those for the hand, the eye and the
                                           ear. All in one frame: x to the right, y away from you, z
                                           up, the near left corner of the board at its bottom face
                                           as 0,0,0. The box itself is drawn outside this program:
                                           see skill/enclosure
  pcbcraft enclosure BOARD PART.stl... [--process NAME] [--json]
                                           check a box drawn in that frame, each printed part its own
                                           file, standing where it does when the box is closed: is
                                           each a closed solid in one piece, do the board and its
                                           parts go in, how much room is left over, under and beside
                                           them, which connectors, lights and buttons can be reached
                                           from outside, and where is the material thinnest.
                                           --process holds the parts against what a way of printing
                                           takes: fdm (a printer of your own), jlc3dp-sla, jlc3dp-mjf,
                                           jlc3dp-sls, jlc3dp-fdm
  pcbcraft synth -o OUT [--parts N] [--seed N] [--layers 2|4] [--plcc N] [--leds N] [--circuit] [--placed]
                                           a made-up board for trying things out (.kicad_pcb is
                                           added to OUT when it lacks it); --plcc: N of its chips in
                                           PLCC packages, pins on all four sides; --leds: N LEDs
                                           with leads, each with its resistor; --circuit: resistors
                                           on the pins of the chips (--leds asks for it too)
  pcbcraft snippet BOARD -o OUT [--around REF,REF… [--margin 3] | --at X,Y [--margin 5]] [--hide-classes] [--map FILE] [--note 'PLACE: TEXT']… [--notes all|N,…]
                                           a piece of the board that may be shown to others, for a bug
                                           report: the parts round REF (or a square round X,Y, or the
                                           whole board) with their copper, pads, courtyards, zones,
                                           layers and rules, every name replaced (nets N1…, GND, VCC1…;
                                           references by their letters; values that are not plain
                                           quantities; footprint names from libraries of one's own),
                                           texts, drawings, models and schematic links left out, moved
                                           to (10, 10). Writes OUT and OUT's project file. --map writes
                                           which new name was which old one: for you, never to be sent.
                                           --note 'PLACE: TEXT' (again for more) points at what goes wrong:
                                           a ring (a box round an area), a line and the words on Dwgs.User;
                                           PLACE as in pcbcraft notes (REF, a net, X,Y, X0,Y0,X1,Y1) or
                                           REF.PAD, of the board; write the words without its names.
                                           --notes all puts the project's open notes on the piece too
                                           (--notes N3,N5 those only); the leak check reads every note's words

  pcbcraft changes BOARD [--json]          what was changed by hand (in KiCad) since the last restore point:
                                           parts that stand elsewhere, nets with other copper, the rest
  pcbcraft changes BOARD --take [--lock] [-m NOTE]
                                           keep them: the board as it is becomes a restore point; --lock
                                           locks the parts that were moved, so that placing leaves them
  pcbcraft changes BOARD --back            put the board back as it was; what was made by hand is kept
                                           as a restore point
  pcbcraft changes BOARD --habit NAME [--scope board|project|all] [-m WHAT YOU MEANT] [--lock]
                                           keep them and make a habit of them: the way such things are
                                           to be done from now on, on this board, on every board of the
                                           project, or in every project of the workspace
  pcbcraft habits BOARD [--json]           the habits that hold for the board, with what each does
  pcbcraft habits BOARD --off NAME | --on NAME | --drop NAME
                                           switch one off or on, to compare a run with it and without,
                                           or drop it for good
  pcbcraft habits BOARD --show NAME        what was changed and said, and how to work the habit out
  pcbcraft habits BOARD --set NAME ANSWER  say what the habit does: options of place, route and silk,
                                           as JSON or a file that holds it (--show says how). A habit of
                                           that name is made if there is none (--scope board|project|all):
                                           a standing setting, such as the direction per layer
  pcbcraft habits BOARD --work NAME        hand it to your assistant (pcbcraft home --assistant COMMAND)
  pcbcraft habits BOARD --alike NAME [--least L] [--most N] [--json]
                                           the spots of the board that look like the one the person put
                                           right when the habit was made, by their pictures and not by a
                                           rule: much like it before (at least L, default 0.6), less like
                                           it after; the likest N (default 20) first
  pcbcraft habits BOARD --finish NAME [--most N]
                                           a finishing pass: your assistant puts those spots right one
                                           by one, the way the example shows (--finish-brief NAME prints
                                           what it is told); for a habit worked out with \"finish\": true
  pcbcraft habits BOARD --point NAME N     the habit's example is the change kept in restore point N
                                           place, route and silk follow the habits that are on;
                                           --no-habits runs one of them without
  pcbcraft room   BOARD (REF | --footprint LIB:NAME|FILE.kicad_mod) [--near X,Y|REF|REF.PAD] [--count N]
                 [--within MM] [--step MM] [--rot any|keep|DEG,DEG…] [--apart MM] [--pad NAME]
                 [--clear REF:MM]… [--json]
                                           where a part fits, nearest first: the N places (5) within MM
                                           (10) of X,Y (default: where the part stands) where its
                                           courtyard is clear of the others and inside the outline,
                                           its pads keep their clearance to other nets' copper and the
                                           edge, and no keep-out forbids parts. A question only: nothing
                                           moves. Each place with the move that puts the part there.
                                           --footprint asks for a part that is not on the board yet.
                                           --rot any (default) tries four turns, the part's own first;
                                           --step is the grid searched (0.25); --apart MM counts two
                                           places closer than that as one (half the courtyard). Also
                                           how many places the courtyards, copper, edge and keep-outs refused
                                           --pad NAME ranks by where that pad of the part stands, not
                                           its middle: the part serving a pin, with the turn that brings
                                           the pad nearest (--near U1.E5 is that pin's centre).
                                           --clear U2:0.3 keeps the courtyard that far from U2's, for
                                           the ways out of pins at a part's rim
  pcbcraft notes BOARD [ABOUT]... [--kind K] [--all] [--json]
                                           the project's notes (pcbcraft-notes.md beside the board, in
                                           its repository): decisions, warnings, open questions,
                                           measurements, each tied to parts, nets, points X,Y or areas
                                           X0,Y0,X1,Y1; ABOUT picks those about them; settled ones with
                                           --all. A command on the board tells the decisions, warnings
                                           and open questions about what it names, before it runs
  pcbcraft notes BOARD --add TEXT [--about A,B...] [--kind K] [--by WHO]
                                           write a note: K is decision, warn, open, measure or note
                                           (default note), or about the board as a whole: purpose (why
                                           it exists, what for and for whom) or plan (what is done
                                           with it once it is made); those two open and close the
                                           board's report. WHO defaults to PCBCRAFT_BY, else git's name
  pcbcraft notes BOARD --done N [--say HOW]
                                           settle note N, saying how
  pcbcraft models BOARD [--json] [--set REF:FILE]... [--offset X,Y,Z] [--rotate X,Y,Z]
                [--seat REF]... [--fetch REF[:LCSC]]... [--make REF:HEIGHT]... [--inset MM] [-o OUT]
                                           the parts' 3D models: found in KiCad's libraries, in the
                                           project, elsewhere, missing, or none named; for a part
                                           without a file, library models that look like it. STEP
                                           files are read through VRML copies KiCad makes once, kept
                                           in a cache; each model's height, and where one sits off its
                                           pads, turned or sunk into the board. --set gives a part a
                                           model file (a library one as listed, or a file anywhere,
                                           copied into the 3dmodels folder beside the board written);
                                           --offset in mm as KiCad: x right, y up the board (towards
                                           smaller board y), z up; --seat puts a part with pins by its
                                           pins into the holes, moved and turned, any other down or up
                                           onto the board's face (not a connector that holds the
                                           board's edge); --fetch takes the model of the part's
                                           LCSC number (or the one given) from LCSC's library into
                                           3dmodels, seated; --make draws a plain box of the
                                           courtyard, HEIGHT mm high, into 3dmodels
  pcbcraft fields BOARD [--schematic SCH] [--remove NAME,..] [-o OUT]
                                           every field of the schematic's symbols onto their footprints,
                                           as KiCad's update from the schematic does for fields (its check
                                           holds a footprint to its symbol's fields): missing ones added
                                           hidden, differing values taken from the symbol; nothing else
                                           changes. The schematic is the board's own .kicad_sch by default.
                                           Fields the footprints have and their symbols do not are listed
                                           (extra) and stay: one may have been set on the board. --remove
                                           takes the named ones away where the symbol has none: a field
                                           taken out of the schematic is taken off the board with it
  pcbcraft packages FILE [--json]        each part's package as its footprint's name says it (0603,
                                           SOT-23-5, LQFP-64 …; chip sizes in inches, metric beside),
                                           with its datasheet and part number: what the datasheet says
                                           is to be compared with it. FILE is a schematic or a board.
                                           A part with public facts (SourceCraft's, by its number) is
                                           checked: the footprint and its pads against the datasheet's
                                           package and pins, the marking. A conflict ends it with 1
  pcbcraft entries BOARD [NET]... [--fix] [--json] [-o OUT]
                                           the surface pads a track comes into from the side, at a slant
                                           or off the pad's middle line, by kind, for the nets named (all
                                           without). --fix lays each again where there is room, from the
                                           pad's middle along its length and a turn after a short straight
                                           piece, and names those that stay (a wish, not a fault)
  pcbcraft widen  BOARD [NET]... [--to MM] [--piece MM] [--json] [-o OUT]
                                           widens the tracks narrower than their net class's width, where
                                           they lie, as far as they keep their clearance: the run at the
                                           class's width, narrow only by a pad smaller than it or through
                                           a tight pass (a neck, no longer than --piece, 1 mm). For the
                                           nets named, all without. --to another width than the class's.
                                           Nothing is moved; refused if the board would check worse
  pcbcraft tighten BOARD [NET]... [--json] [-o OUT]
                                           pulls the copper tight where it lies, for the nets named (all
                                           without): a piece laid on another of its net is taken away, a
                                           run that goes out of its way is cut short, a corner of 90
                                           degrees or sharper is eased into corners of 135, and a track
                                           that comes into a pad at a slant, from its side or beside its
                                           middle is laid again from the middle along the pad's length,
                                           out of the part (so the two pads of a small part have their
                                           copper the same way). Each where it keeps its clearance; what
                                           has no room stays and check names it. Nothing is routed: every
                                           stretch stays between the pads, vias and branches that hold
                                           it. Locked copper stays. Also taken out: the short piece at a
                                           slant by which a track met the straight piece out of a pad
                                           that stands off the routing grid, with its sharp corner, and a
                                           track that left a pad and came back over it. A net that would
                                           cost a link or a clearance when pulled tight keeps the copper
                                           it had and is named; the others keep what they gained
  pcbcraft style  BOARD [--json]
                                           how the copper looks beside boards routed by hand: vias for
                                           each link, detour, sharp corners, odd angles, tracks laid
                                           alone or side by side, broken runs, entries from the side,
                                           copper on the wrong side of a two-layer board, planes in
                                           pieces; each scored 0..1 against the range hand-routed boards
                                           fall in, and a score 0..100 for ranking boards that pass the
                                           check. A measure, not a rule: nothing is written
  pcbcraft pads   BOARD [REF | REF.PAD | NET]... [--json]
                                           where pads are: part, pad, net, centre, size, turn, layers
                                           and kind, for the parts, pads and nets named (all without)
  pcbcraft schematic FILE.kicad_sch [--json] [--svg DIR] [--no-kicad]
                                           the schematic and its sheets as they are used, for looking
                                           at beside the board: symbols with their pins on the page,
                                           wires, labels and sheet boxes, each on its net by the
                                           board's names (KiCad's netlist; --no-kicad: from the
                                           labels). --svg DIR draws each sheet there (kicad-cli)
  pcbcraft schematic sheet FILE --new NAME --parts REF,REF… [--file F.kicad_sch] [--at X,Y] [--sheet S] [--json]
                                           move parts with their wires off a sheet into a new sheet of
                                           their own (NAME.kicad_sch beside it), its box where they
                                           stood (--at puts it elsewhere). Each net that crosses the
                                           box's edge gets a pin and keeps the name it had (an unnamed
                                           one is named after a moved pin), a net wholly inside gets
                                           the sheet's path (/NAME/…), a supply gets its own symbol
                                           inside. The circuit is compared before and after: when it
                                           is not the same, nothing is kept. Then pcbcraft update
                                           takes the new names and paths into the board
  pcbcraft schematic sheet FILE --add SRC.kicad_sch [--name NAME] [--at X,Y] [--sheet S] [--nets PORT=NET,…] [--json]
                                           take a sheet drawn elsewhere (a sheet archive) in as a
                                           hierarchical sheet: a copy NAME.kicad_sch (SRC's name
                                           without --name) beside the sheet it goes on, its symbols'
                                           uses rewritten for this project, a reference taken
                                           anywhere in the design given the next free number (R1 →
                                           R7), and a box with a pin for each hierarchical label of
                                           SRC, at --at or in free room. The box keeps where the copy
                                           came from, hidden: Source (git remote, path@commit, or the
                                           path), Source_sha256, Source_version (sheet.toml beside
                                           SRC). --nets puts pins on nets: a supply by its power
                                           symbol, any other name by a label; the rest stay open and
                                           are listed. The schematic is read back to see each pin on
                                           its net; on any failure the files are as they were
  pcbcraft schematic sheet FILE --update NAME [--from SRC.kicad_sch] [--nets PORT=NET,…] [--sheet S] [--discard] [--dry-run] [--json]
                                           bring a sheet taken in with --add up to what its original
                                           is now, in place: found by the box's Source (ModuleCraft
                                           says where the module is) or --from. A part the original
                                           still has keeps its reference and its footprint on the
                                           board; new parts get free references; the box keeps its
                                           place, its pins and their nets, new pins come under the
                                           last (--nets joins them), pins no more there go with their
                                           stubs. Values, footprints, fields and DNP changed in the
                                           copy are kept, told by the original as it was taken (from
                                           its git history). Parts or joins changed in the copy stop
                                           it: --discard lets them go. The change of circuit is
                                           listed. --dry-run says all this and writes nothing
  pcbcraft schematic same A B [--names] [--json] [--no-kicad]
  pcbcraft schematic same FILE --rev REV [--names] [--json] [--no-kicad]
                                           whether two schematics, or a schematic and a board
                                           (.kicad_pcb), are the same circuit: the same parts with the
                                           same values and footprints, and every net joining the same
                                           pins. Nets are matched by their pins, so a net renamed is
                                           told as a name, not as a change (--names: a name counts
                                           too). --rev REV compares FILE with what git has of its
                                           project at REV (HEAD: before the edits not committed).
                                           Exit 1 when they differ: for checking that tidying a
                                           drawing or moving parts into a sheet changed no wire
  pcbcraft schematic symbols WORDS... [--project DIR] [--limit N] [--json]
                                           find symbols in KiCad's libraries (and the project's):
                                           every word in the name, description, key words or
                                           footprint. stm32f072 lqfp64, db15, usb c receptacle.
                                           The organisation's preferred parts (SourceCraft) first:
                                           ★ nothing missing, ☆ something (sourcecraft preferred)
  pcbcraft schematic new FILE.kicad_sch [--title T] [--paper A4] [--style NAME]
                                           a new empty schematic and its project
  pcbcraft schematic add FILE LIB:NAME [--ref R] [--value V] [--footprint LIB:FP] [--field K=V]...
                     [--at X,Y | --near REF | --near REF.PIN] [--rot DEG] [--mirror x|y] [--unit N] [--dnp] [--sheet S]
                                           put a symbol on the sheet, numbered on, in free room (near a
                                           part or pin when asked), every unit unless --unit. --ref TP70+
                                           numbers on from TP70: a series of its own (boards of one panel)
  pcbcraft schematic set FILE REF [--ref NEW] [--value V] [--footprint F] [--field K=V]... [--dnp yes|no]
                     [--at X,Y | --by DX,DY] [--rot DEG] [--mirror x|y|none] [--unit N] [--sheet S]
                                           change a part; --field K= takes a field away. Moved or
                                           turned, its stubs, labels and power symbols go with it,
                                           and a wire that went further is drawn again to the pin,
                                           square and crossing nothing; where it cannot follow, the
                                           move is refused
  pcbcraft schematic group FILE NAME REF... | --remove REF... [--sheet S]
                                           the parts one placement group (field PCBCraft Group): placed
                                           together round their anchor (the one bound to an edge, else
                                           the one of most pins). NAME none keeps them out of groups
  pcbcraft schematic edge FILE REF top|bottom|left|right|none [--sheet S]
                                           the part bound to that edge of the board (field PCBCraft
                                           Edge), before the edge its component classes wish for.
                                           pcbcraft fields carries both to the board
  pcbcraft schematic move FILE ITEM... [--plan FILE] [--sheet S]
                                           several parts moved as one change, all or none: R3@X,Y
                                           (the part's point there), R3.2@X,Y (that pin there),
                                           R3+DX,DY, each with /ROT after it to turn (C25.1@96.52,66.04/90);
                                           R3/90 only turns. --plan reads them from a file, one on
                                           a line (# and a space start a remark). A part may come
                                           to rest where another of them stood, not on one that
                                           stays; a supply symbol or flag moves by its reference
                                           (#PWR86@X,Y), which a refusal names. A port moves by
                                           its name (PWR_EN@X,Y): off the pin it hung at, to
                                           stand on clear paper until connect wires a pin to it
  pcbcraft schematic connect FILE REF.PIN... [--net NAME] [--as labels|wires|mixed] [--via X,Y]... [--sheet S]
                                           join pins on one net the way the project's style says:
                                           stubs and labels, wires, power symbols for supplies.
                                           U1.GND is every pin called GND. A global label beside
                                           a plain name on the next pin stands further out, clear
                                           of it; labels that lie on each other are told. A wire
                                           keeps off parts and their texts and goes round other
                                           wires, however far, where there is a way round (the
                                           style's crossings=avoid; free: the shortest way). With
                                           --as wires it crosses when nothing else reaches, and
                                           says so; wires that cross are told after every change.
                                           --via X,Y (as many as wanted, in order) says where the
                                           wire between two pins runs: from the first pin by each
                                           point to the second, every leg finding its own way.
                                           With one pin and --net NAME the wire ends at the last
                                           point and the name stands there: the place of a port.
                                           Ports of one name on one run of wire become one, the
                                           newest. A port that stands joined to nothing is where
                                           connect leads the net of its name: a wire to it. A wired net's name stands on a level stretch
                                           of the wire where there is room, else at the first pin
  pcbcraft schematic disconnect FILE REF.PIN...   take away what joins the pins
  pcbcraft schematic shunt FILE REF[.PIN] [--pins 1,8] [--caps C1,C2|none] [--with TP4] [--value 1R] [--net NAME]
                           [--current A] [--at X,Y] [--footprint LIB:NAME]
                                                put a current-sense resistor into the part's supply;
                                                REF.PIN,REF.PIN… puts pins of several parts behind one
                                                (U22.7,U22.15,U21.2); --current sizes the package by the
                                                peak; refused, nothing written, if any other net joins
  pcbcraft schematic noconnect FILE REF.PIN...    flag pins that stay open
  pcbcraft schematic pins FILE REF [--json]       a part's pins: number, name, kind, place, net
  pcbcraft schematic remove FILE REF...           take parts away, with their stubs and labels
  pcbcraft schematic remove FILE --loose-labels   take away the labels joined to nothing (a sheet's
                                           ports stay: hierarchical labels)
  pcbcraft schematic text FILE WORDS --at X,Y [--size MM]   a heading or a note on the sheet
  pcbcraft schematic text FILE WORDS --remove [--at X,Y]   the texts with those words taken away (--at: the
                                           one nearest there)
  pcbcraft schematic text FILE WORDS --to SHEET [--at X,Y]   the texts moved onto another sheet, where
                                           they stood (sheet --new takes a heading by its parts along)
  pcbcraft schematic tidy FILE [--sheet S] [--dry-run] [--json]
                                           texts moved off each other: a part's reference or value over
                                           another part, a wire or another text goes the least way to
                                           where it is clear, as KiCad draws them (kicad-cli). Labels
                                           stay on their wires and are only said. --dry-run lists what
                                           collides and writes nothing
  pcbcraft schematic snap FILE [--sheet S] [--grid MM] [--dry-run] [--json]
                                           the sheet back on its grid (the style's, 1.27 mm), and
                                           every sheet below it unless --sheet names one: each
                                           part by the step that puts its pins on it, wire ends and
                                           corners, junctions, labels and no-connect flags to the
                                           grid point nearest. A part dragged by hand in KiCad comes
                                           to rest off it: run this after tidying by hand. The
                                           circuit is checked to be the same. --dry-run lists what is
                                           off the grid, where, and writes nothing (exit 1 if any)
  pcbcraft schematic check FILE [BOARD] [--sheet S] [--no-kicad] [--json]
                                           everything looked at after a sheet was drawn or tidied by
                                           hand, in one run and on every sheet: KiCad's electrical
                                           check, the circuit against the board's when BOARD is named,
                                           the grid, wires of two nets across each other, wires
                                           through a part or over a label, labels on each other, texts
                                           over something. Each thing found with its sheet and place;
                                           exit 1 if any. Wires that turn more than once on the way
                                           are told too (bends), not counted. Changes nothing
  pcbcraft schematic sheets FILE --layout [--sheet S] [--hub NAME] [--size W,H] [--no-colours] [--rename] [--dry-run] [--json]
                                           the sheet boxes of a sheet (the top one without --sheet) as
                                           a block diagram: the box with the most links in the middle
                                           (--hub names it), the boxes it joins round it, the rest in
                                           the corners, all one size, each a colour; pins on the side
                                           that faces the box they join, opposite each other, each
                                           link one straight wire. A net that goes on elsewhere, or
                                           had a name on the sheet, gets its name on the wire (--rename:
                                           only where it goes on); what else is on the sheet moves below
                                           the boxes, a part wired to a box gets its net's name. The
                                           circuit is compared before and after: when it is not the
                                           same, nothing is written. The smallest paper then
  pcbcraft schematic layout FILE [--sheet S] [--paper A4] [--no-edges] [--max MM] [--dry-run] [--json]
                                           the page put in order: hierarchical labels out to the
                                           edge they face with a wire from where they stood (they
                                           stay where no clear wire of --max, 127 mm, reaches; a
                                           second label of a name joins the first), the smallest
                                           paper the drawing fits (or --paper) and the drawing in its
                                           middle. Parts keep their places to each other
  pcbcraft schematic rewire FILE [--sheet S] [--nets A,B] [--max MM] [--dry-run] [--json]
                                           labels of a net on the same sheet joined by wires where a
                                           wire runs clear of parts, their texts, wires and other
                                           labels, crosses no wire (the style's crossings) and is no
                                           longer than --max (50.8 mm); the label it stands for goes.
                                           One label of each net stays for its name; hierarchical and
                                           global labels stay. The circuit is checked to be the same
  pcbcraft schematic page FILE [--paper A3] [--portrait] [--title T] [--rev R] [--date D] [--company C] [--comment1 T]
                                           the paper and the title block
  pcbcraft schematic style FILE [NAME] [--set KEY=VALUE]... [--save-as NAME] [--learn EXAMPLE.kicad_sch] [--json]
                                           how the project's schematic is drawn: where parts go, how
                                           pins are joined, its colours. NAME picks one (labels, wires,
                                           tube-radio, instrument, phone, dark, or your own); --set
                                           changes a value; --save-as keeps it as your own style;
                                           --learn measures a drawn schematic's habits into one
  pcbcraft groups BOARD [--share 0.8] [--conn 0.4] [--json]
                                           placement groups to propose, with why for each part: a
                                           small part most of whose signal nets go to one other part
                                           joins it (a regulator and its capacitors, a relay and its
                                           transistor), one that serves a chip's pin joins the chip,
                                           a part whose nets go mostly to a connector sits by it (a
                                           level shifter, an ESD array); connectors drawn at an edge
                                           proposed for it. Groups and edges the schematic sets
                                           (PCBCraft Group, PCBCraft Edge) are listed and left be.
                                           Prints the commands that write the proposal into the
                                           schematic; the skill placement-groups agrees them first
  pcbcraft follow BOARD REF [--show] [--json]
                                           follow a part's signals out: from each pin along its net,
                                           through parts of two pins in series (a resistor, a bead),
                                           to the pins at the far end, stopping at supplies and
                                           grounds. What drives an LED: follow LED1. --show marks the
                                           way on the board in the editor
  pcbcraft exits  BOARD REF.PAD [--width MM] [--reach MM] [--json]
                                           the ways out of a pad: for eight directions on each of its
                                           layers, whether a track of its net's width (or --width) gets
                                           --reach mm (0.5) clear of it keeping its clearance, and if not,
                                           what is in the way, how far and how far it must be. A pad with
                                           no way out on a layer is walled in, and the line says by what
  pcbcraft session BOARD [--since N] [--script FILE] [--json]
                                           the commands that made the board, restore point by restore point,
                                           as a script that runs them again (after a change of the
                                           schematic, on a branch, on another board: BOARD=… sh FILE).
                                           Each line with what it gave; points made in the app or by hand
                                           have no command and say so. --since N starts after point N
  pcbcraft try    COMMAND BOARD ARGS… [--keep]
                                           run a command that writes the board on a copy, then say what it
                                           changed (diff) and how the check moved, and leave the board as
                                           it was; --keep takes the result as a restore point. For
                                           example: pcbcraft try route widget --link SDA --on F.Cu, or
                                           pcbcraft try classes widget --apply classes.json
  pcbcraft recipes DIR [NAME…] [--record] [--summary FILE] [--json]
                                           put the recipes in DIR (recipes/) to the test: each on every test
                                           board of its job (DIR/jobs/JOB.targets), held to its expect line,
                                           and set against the job's record, the best so far on each board
                                           (DIR/jobs/JOB.record.json): better, the same or worse, by open
                                           links, errors, other nets touched, copper taken up, copper (a
                                           via as 2 mm), time.
                                           --record keeps what beat the record; --summary writes the table
                                           as Markdown (for CI). Exit 1: a recipe broke or missed its promise
  pcbcraft line   BOARD NET… [--ground NET] [--reach MM] [--json]
                                           what a line is (a radio line, one of a pair, a fast signal); for
                                           several nets (a pair, a bundle) also how far their lengths part,
                                           in mm and ps (pcbcraft tune matches them). Of each: its
                                           length, its widths on each layer with the impedance each gives
                                           there (from the board's build-up), its vias, whether the ground
                                           under it on its reference layer is whole (and where it is not:
                                           no ground, or another net's copper), and how far it runs with no
                                           ground via within --reach mm (1) of it
  pcbcraft frame  BOARD [--margin MM] [--no-tags] [--no-rulers] [--pins MM|none] [--no-legend] [--name NAME]
                                           a frame round a prototype board, --margin mm (20) on every side,
                                           holding what helps to look at it and measure on it: codes in the
                                           corners on both sides (NAME F1-F4, B1-B4 mirrored), rulers in mm
                                           along two edges, three guide pin holes for a fixture (1.7 mm, for
                                           the 1.6 mm pins of pcbcraft jig; placed so the board goes in one
                                           way only), and a legend. The outline grows by the margin; copper
                                           is not touched. A second run replaces the frame
  pcbcraft fence  BOARD NET… [--ground NET] [--pitch MM] [--gap MM] [--side both|left|right] [-o OUT]
                                           vias to ground in a row along the line's tracks, every --pitch
                                           mm (1), --gap mm (the clearance) from its edge: each kept clear
                                           of every other net's copper, the edge, other holes and areas
                                           without vias, and standing in a ground zone, or left out and
                                           counted by why
  pcbcraft highlight BOARD [--at X,Y[,R] [--label TEXT]]… [--parts R1,U2] [--nets A,B] [--check KIND] [--title T] | --clear
                                           mark places, parts and nets for the person on the board in
                                           their editor (the VS Code tab): rings with their labels,
                                           parts lit, nets glowing, the view moved to them, a list to
                                           click through. --check courtyard (or
                                           clearance, via_pad, all) marks what the check finds. The
                                           marks stay until marked anew or --clear; kept in the git
                                           repository's .git/pcbcraft
  pcbcraft diff   BEFORE AFTER [--json] [--svg FILE] [-o FILE.html]
  pcbcraft diff   BOARD [FROM [TO]] [...]  the same for two states of one board: FROM and TO are anything
                                           git names (HEAD, HEAD~2, a branch, a commit), point:N, or work
                                           for the file as it lies; defaults HEAD and work. -o writes a
                                           page of each place that changed, before and after, the change
                                           picked out
      --pictures DIR       a picture of each place (place-N.svg), the first --most (30)
      --markdown FILE      a comment for a pull request: the places, their pictures linked as
                           --picture-url followed by place-N.svg, and their lines; --title
                                           what differs between two boards, in the board's terms: parts
                                           moved, turned, added or gone; for each net whose copper
                                           differs, its pieces kept, new and gone; the outline, zones,
                                           rules and classes; and how many nets kept their copper as it
                                           was. --svg draws AFTER with the copper that came in green, the
                                           copper that went in red and moved parts as arrows. --json
                                           lists every new and gone piece with its place. Exit code 0:
                                           the same, 1: different
  pcbcraft version                         the version of this command and the commit it was built from
  pcbcraft point   BOARD [-m NOTE]         save the board as it is as a restore point (after hand edits)
  pcbcraft points  BOARD                   list the restore points with their numbers
  pcbcraft points  BOARD --rank [--all] [--top 10] [--json]
                                           the ledger of trials: the routed restore points, of this
                                           branch or (--all) of every branch, the best first by open
                                           links, faults, vias and copper, with the holes in pads and
                                           the cell where the open links gather most (check --hot)
  pcbcraft restore BOARD N                 bring back restore point N

BOARD is a .kicad_pcb file, or the name of a project of the workspace. Design rules and net
classes come from the .kicad_pro next to it.
--fab NAME picks the board fab whose limits and layer build-ups are used (default and for now
the only one: jlcpcb; none turns the checks off). They come from SourceCraft's catalogue of fabs.
--maker NAME, its old name, still works; a maker is the maker of a part.
route, place and explore run through the service of this machine (pcbcraft daemon), which keeps
every run: --queue leaves the run with it and returns at once (pcbcraft queue), --no-daemon (or
PCBCRAFT_NO_DAEMON=1) makes the run here and keeps nothing.
Without -o a command writes the board file itself and saves a restore point, a commit in the
project's git repository. That happens only in the workspace: a board anywhere else is read, and
written to nothing but a file named with -o. Take such a project in with adopt.
";

struct Args {
    pos: Vec<String>,
    opts: HashMap<String, Vec<String>>,
}

impl Args {
    /// Options listed in `flags` take no value; every other option takes one.
    fn parse(argv: &[String], flags: &[&str]) -> Result<Args, String> {
        let mut a = Args { pos: Vec::new(), opts: HashMap::new() };
        let mut i = 0;
        while i < argv.len() {
            let s = &argv[i];
            if let Some(name) = s.strip_prefix("--").or_else(|| s.strip_prefix('-').filter(|n| n.len() == 1)) {
                if flags.contains(&name) {
                    a.opts.entry(name.to_string()).or_default().push(String::new());
                } else {
                    i += 1;
                    let v = argv.get(i).ok_or_else(|| format!("option {s} needs a value"))?;
                    a.opts.entry(name.to_string()).or_default().push(v.clone());
                }
            } else {
                a.pos.push(s.clone());
            }
            i += 1;
        }
        Ok(a)
    }
    fn has(&self, name: &str) -> bool {
        self.opts.contains_key(name)
    }
    fn get(&self, name: &str) -> Option<&str> {
        self.opts.get(name).and_then(|v| v.last()).map(|s| s.as_str())
    }
    fn all(&self, name: &str) -> Vec<String> {
        self.opts.get(name).cloned().unwrap_or_default()
    }
    fn num(&self, name: &str) -> Result<Option<f64>, String> {
        match self.get(name) {
            None => Ok(None),
            Some(v) => v.parse().map(Some).map_err(|_| format!("--{name}: '{v}' is not a number")),
        }
    }
    /// The board: a file, or a project of the workspace by its name.
    fn board(&self) -> Result<PathBuf, String> {
        let arg = self.pos.first().ok_or_else(|| "board file missing".to_string())?;
        let board = if !Path::new(arg).is_file() && workspace::find(arg).is_some() {
            let several = workspace::undecided(arg);
            if !several.is_empty() {
                let names: Vec<String> = several.iter().map(|p| p.display().to_string()).collect();
                return Err(format!("the project {arg} has several boards and none is named after it, give the file: {}", names.join(", ")));
            }
            workspace::find(arg).and_then(|p| p.board).ok_or_else(|| format!("the project {arg} has no board yet: pcbcraft new {arg}"))?
        } else {
            PathBuf::from(arg)
        };
        // Inside a run of the service: the board as it is read is kept, once.
        pcbcraft::service::note_input(&board);
        Ok(board)
    }
    /// Where a command writes its board: the file named with -o, or the board it read when that
    /// one is in the workspace. Boards elsewhere are not written over.
    fn out(&self, board: &Path) -> Result<PathBuf, String> {
        match self.get("o") {
            Some(o) => Ok(PathBuf::from(o)),
            None => workspace::guard(board).map(|_| board.to_path_buf()),
        }
    }
}

/// The help of one command: its lines of USAGE, with what holds for every command.
fn usage_of(cmd: &str) -> Option<String> {
    let cmd = match cmd {
        "drc" => "check",
        "import" => "new",
        "fixture" => "jig",
        "habit" => "habits",
        "note" => "notes",
        "optimize" => "optimise",
        c => c,
    };
    let mut out = String::new();
    let mut inside = false;
    for line in USAGE.lines() {
        if let Some(rest) = line.strip_prefix("  pcbcraft ") {
            inside = rest.split_whitespace().next() == Some(cmd);
        } else if !line.starts_with("    ") {
            inside = false;
        }
        if inside {
            out.push_str(line);
            out.push('\n');
        }
    }
    if out.is_empty() {
        return None;
    }
    let common = USAGE.rsplit_once("\n\n").map(|(_, t)| t).unwrap_or("");
    Some(format!("{out}\n{common}"))
}

/// Each command: its name, the first sentence of what it does, and the options its help names,
/// so that a search of this list finds the command an option belongs to.
fn usage_index() -> String {
    let mut seen: Vec<String> = Vec::new();
    let mut out = String::from("pcbcraft: automatic placement and routing for KiCad boards\n\n");
    let lines: Vec<&str> = USAGE.lines().collect();
    // Lines no wider than this, the text from column 14 on.
    let wrap = |text: &str, first: &str, rest: &str| -> String {
        let mut s = String::new();
        let mut line = first.to_string();
        for w in text.split_whitespace() {
            if line.len() + 1 + w.len() > 110 && !line.trim().is_empty() && line.len() > rest.len() {
                s.push_str(line.trim_end());
                s.push('\n');
                line = rest.to_string();
            }
            if !line.ends_with(' ') && !line.is_empty() {
                line.push(' ');
            }
            line.push_str(w);
        }
        s.push_str(line.trim_end());
        s.push('\n');
        s
    };
    for (i, line) in lines.iter().enumerate() {
        let Some(rest) = line.strip_prefix("  pcbcraft ") else { continue };
        let Some(name) = rest.split_whitespace().next() else { continue };
        if seen.iter().any(|n| n == name) {
            continue;
        }
        seen.push(name.to_string());
        // The description starts in column 43: on this line, or on a later one when the usage
        // runs on (lock and unlock share theirs). Its first sentence, as far as the first stop.
        let col = |l: &str| (l.len() > 43 && l.is_char_boundary(43) && l[..43].ends_with("  ") && !l[43..].starts_with(' ')).then(|| l[43..].trim().to_string());
        let mut what = String::new();
        for l in std::iter::once(*line).chain(lines[i + 1..].iter().copied().take_while(|l| l.starts_with(' ') && l.strip_prefix("  pcbcraft ").is_none_or(|r| r.split_whitespace().next() == Some(name)) && !(l.trim_start().starts_with("--") && l.len() - l.trim_start().len() <= 8))) {
            if let Some(t) = col(l) {
                if !what.is_empty() {
                    what.push(' ');
                }
                what.push_str(&t);
            }
        }
        // As far as the first stop, ". " or "; " (or some 240 characters).
        if let Some(k) = [". ", "; "].iter().filter_map(|stop| what.find(stop)).min() {
            what.truncate(k + 1);
        } else if what.len() > 240 {
            let k = what[..240].rfind(' ').unwrap_or(240);
            what.truncate(k);
            what.push_str(" …");
        }
        out.push_str(&wrap(&what, &format!("  {name:<11} "), &" ".repeat(14)));
        // The options its own help names.
        if let Some(own) = usage_of(name) {
            let own = own.rsplit_once("\n\n").map(|(o, _)| o).unwrap_or(&own).to_string();
            let mut opts: Vec<String> = Vec::new();
            for (k, _) in own.match_indices("--") {
                let w: String = own[k + 2..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
                if w.len() > 1 && !w.ends_with('-') && !opts.iter().any(|o| o[2..] == w) && !matches!(w.as_str(), "help" | "json") {
                    opts.push(format!("--{w}"));
                }
            }
            if !opts.is_empty() {
                out.push_str(&wrap(&opts.join(" "), &format!("{}options: ", " ".repeat(14)), &" ".repeat(23)));
            }
        }
    }
    out.push_str("\npcbcraft help COMMAND (or pcbcraft COMMAND --help) for one command, pcbcraft help COMMAND WORD for the parts of\nits help that name WORD (pcbcraft help route corridor), pcbcraft help all for everything\n");
    out
}

/// The parts of a command's help that name one of `words`: each use and each option with the
/// lines that go on from it.
fn usage_about(cmd: &str, words: &[String]) -> Option<String> {
    let text = usage_of(cmd)?;
    let own = text.rsplit_once("\n\n").map(|(o, _)| o).unwrap_or(&text);
    let mut blocks: Vec<String> = Vec::new();
    for line in own.lines() {
        let starts = line.starts_with("  pcbcraft ") || line.trim_start().starts_with("--") && line.len() - line.trim_start().len() <= 8;
        if starts || blocks.is_empty() {
            blocks.push(String::new());
        }
        let b = blocks.last_mut().unwrap();
        b.push_str(line);
        b.push('\n');
    }
    let low: Vec<String> = words.iter().map(|w| w.trim_start_matches('-').to_lowercase()).collect();
    let hits: Vec<&String> = blocks.iter().filter(|b| low.iter().any(|w| b.to_lowercase().contains(w.as_str()))).collect();
    if hits.is_empty() {
        return Some(format!("nothing in the help of {cmd} names {}: pcbcraft help {cmd} shows it all\n", words.join(" ")));
    }
    Some(hits.iter().map(|b| b.as_str()).collect::<Vec<_>>().join(""))
}

/// The first option among `words` that `cmd` does not know, as the complaint about it. The
/// words after a bare `--` belong to another command (`queue add ... -- route ...`).
fn unknown_option(cmd: &str, words: &[String]) -> Option<String> {
    let known = known_options(cmd)?;
    for w in words.iter().take_while(|w| *w != "--") {
        let Some(name) = w.strip_prefix("--") else { continue };
        if !name.is_empty() && !known.contains(name) {
            let near = known.iter().min_by_key(|k| edit_distance(k, name)).filter(|k| {
                let d = edit_distance(k, name);
                d <= 2 && d * 3 <= name.len()
            });
            return Some(format!("{cmd} has no option --{name}{}; pcbcraft {cmd} --help lists them", near.map(|k| format!(" (did you mean --{k}?)")).unwrap_or_default()));
        }
    }
    None
}

/// The options a command takes: those its help names, those of the commands whose options it
/// takes too, and the few every command knows. None for a command that hands its words on.
fn known_options(cmd: &str) -> Option<std::collections::BTreeSet<String>> {
    if matches!(cmd, "try" | "help" | "--help" | "-h" | "version" | "--version" | "-V") {
        return None;
    }
    let also: &[&str] = match cmd {
        "move" | "probe" => &["route"],
        "explore" | "worker" => &["route", "place"],
        "release" => &["mark"],
        "habits" | "habit" | "changes" => &["place", "route", "silk"],
        _ => &[],
    };
    let mut text = usage_of(cmd)?;
    for c in also {
        text.push_str(&usage_of(c).unwrap_or_default());
    }
    let mut known: std::collections::BTreeSet<String> = ["fab", "maker", "quiet", "help"].iter().map(|s| s.to_string()).collect();
    if cmd == "explore" {
        // How an explore names a branch to the run of the service that makes it: not for people.
        known.insert("run-branch".to_string());
    }
    if cmd == "optimise" {
        // How the service names the work on a flagged board and each thing that work tries.
        for k in ["run", "trial", "push", "neck", "stub", "o", "m"] {
            known.insert(k.to_string());
        }
    }
    let b = text.as_bytes();
    let mut i = 0;
    while let Some(k) = text[i..].find("--") {
        let start = i + k + 2;
        let end = start + text[start..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).unwrap_or(text.len() - start);
        if end > start && b[start].is_ascii_alphabetic() {
            known.insert(text[start..end].to_string());
        }
        i = end.max(start);
    }
    Some(known)
}

/// How many letters apart two words are.
fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut prev = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let here = row[j];
            row[j] = (row[j] + 1).min(row[j - 1] + 1).min(prev + usize::from(a[i - 1] != b[j - 1]));
            prev = here;
        }
    }
    row[b.len()]
}

fn main() -> ExitCode {
    // Output cut short by a reader that has seen enough (| head) ends the run quietly.
    #[cfg(unix)]
    {
        extern "C" {
            fn signal(sig: i32, handler: usize) -> usize;
        }
        // SIGPIPE back to its default: end the process.
        unsafe { signal(13, 0) };
    }
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // Words for the service, taken out before the command reads its own: --queue leaves the run
    // with the daemon and returns, --no-daemon makes the run here.
    let queue_only = argv.iter().any(|w| w == "--queue");
    let no_daemon = argv.iter().any(|w| w == "--no-daemon") || std::env::var_os(pcbcraft::service::NO_DAEMON_ENV).is_some_and(|v| !v.is_empty());
    let argv: Vec<String> = argv.into_iter().filter(|w| w != "--queue" && w != "--no-daemon").collect();
    // A fault of pcbcraft writes a report that holds nothing of the board.
    pcbcraft::crash::install();
    if std::env::var_os("PCBCRAFT_TEST_CRASH").is_some() {
        panic!("a test of the crash report (PCBCRAFT_TEST_CRASH is set)");
    }
    project::set_command(argv.clone());
    let Some(cmd) = argv.first() else {
        print!("{}", usage_index());
        return ExitCode::SUCCESS;
    };
    if cmd != "help" && argv[1..].iter().any(|s| s == "--help" || s == "-h") {
        // pcbcraft route --help corridor: the parts of the help that name it.
        let words: Vec<String> = argv[1..].iter().skip_while(|s| *s != "--help" && *s != "-h").skip(1).cloned().collect();
        if !words.is_empty() {
            if let Some(u) = usage_about(cmd, &words) {
                print!("{u}");
                return ExitCode::SUCCESS;
            }
        }
        return match usage_of(cmd) {
            Some(u) => {
                print!("{u}");
                ExitCode::SUCCESS
            }
            None => {
                eprintln!("pcbcraft: unknown command '{cmd}'\n\n{}", usage_index());
                ExitCode::from(2)
            }
        };
    }
    // An option the command does not know is a mistake, not something to pass over in silence.
    if let Some(wrong) = unknown_option(cmd, &argv[1..]) {
        eprintln!("pcbcraft: {wrong}");
        return ExitCode::from(2);
    }
    // The long runs go through the service of this machine, which queues them and keeps what
    // went in and what came out. Inside such a run the command works as it always did.
    let queued = pcbcraft::service::queued_command(&argv) && pcbcraft::service::job_dir().is_none();
    if queue_only && (!queued || no_daemon) {
        eprintln!("pcbcraft: --queue leaves a run of route, place or explore with the daemon{}", if no_daemon { ": not with --no-daemon" } else { "" });
        return ExitCode::from(2);
    }
    if queued && !no_daemon {
        if let Some(code) = through_daemon(&argv, queue_only) {
            return code;
        }
    }
    // An editor showing the board is told where the command works, and when it is done.
    let watched = pcbcraft::watch::begin(&argv);
    // The project's notes on what the command is about: decided, to watch out for, still open.
    let told = pcbcraft::notes::remind(&argv);
    if !told.is_empty() {
        for t in &told {
            eprintln!("{t}");
        }
        eprintln!("           (from {}: pcbcraft notes BOARD for all)", pcbcraft::notes::FILE);
    }
    let r = match cmd.as_str() {
        "info" => info(&argv[1..]),
        "update" => update_cmd(&argv[1..]),
        "check" | "drc" => check(&argv[1..]),
        "render" => render(&argv[1..]),
        "copper" => copper_cmd(&argv[1..]),
        "scene" => scene_cmd(&argv[1..]),
        "serve" => serve_cmd(&argv[1..]),
        "synth" => synth_cmd(&argv[1..]),
        "snippet" => snippet_cmd(&argv[1..]),
        "home" => home_cmd(&argv[1..]),
        "adopt" => adopt_cmd(&argv[1..]),
        "branch" => branch_cmd(&argv[1..]),
        "new" | "import" => new_cmd(&argv[1..]),
        "fab" => fab_cmd(&argv[1..]),
        "enclosure" => enclosure_cmd(&argv[1..]),
        "fill" => fill_cmd(&argv[1..]),
        "code" => code_cmd(&argv[1..]),
        "proof" => proof_cmd(&argv[1..]),
        "report" => report_cmd(&argv[1..]),
        "review" => review_cmd(&argv[1..]),
        "reviewers" => reviewers_cmd(&argv[1..]),
        "variant" | "variants" => variant_cmd(&argv[1..]),
        "mark" => mark_cmd(&argv[1..]),
        "release" => release_cmd(&argv[1..]),
        "testpoints" => testpoints_cmd(&argv[1..]),
        "fiducial" => fiducial_cmd(&argv[1..]),
        "highlight" => highlight_cmd(&argv[1..]),
        "jig" | "fixture" => jig_cmd(&argv[1..]),
        "layers" => layers_cmd(&argv[1..]),
        "like" => like_cmd(&argv[1..]),
        "stackups" => stackups_cmd(&argv[1..]),
        "calc" => calc_cmd(&argv[1..]),
        "classes" => classes_cmd(&argv[1..]),
        "tune" => tune_cmd(&argv[1..]),
        "parts" => parts_cmd(&argv[1..]),
        "route" => route_cmd(&argv[1..]),
        "explore" => explore_cmd(&argv[1..]),
        "optimise" | "optimize" => optimise_cmd(&argv[1..]),
        "probe" => probe_cmd(&argv[1..]),
        "planes" => planes_cmd(&argv[1..]),
        "silk" => silk_cmd(&argv[1..]),
        "move" => move_cmd(&argv[1..]),
        "erc" => erc_cmd(&argv[1..]),
        "worker" => worker_cmd(&argv[1..]),
        "lend" => lend_cmd(&argv[1..]),
        "daemon" => daemon_cmd(&argv[1..]),
        "queue" => queue_cmd(&argv[1..]),
        "db" => db_cmd(&argv[1..]),
        "place" => place_cmd(&argv[1..]),
        "point" => point_cmd(&argv[1..]),
        "snap" => snap_cmd(&argv[1..]),
        "lock" => lock_cmd(&argv[1..], true),
        "corridors" => corridors_cmd(&argv[1..]),
        "start-over" => start_over_cmd(&argv[1..]),
        "reset" => reset_cmd(&argv[1..]),
        "unlock" => lock_cmd(&argv[1..], false),
        "points" => points_cmd(&argv[1..]),
        "restore" => restore_cmd(&argv[1..]),
        "changes" => changes_cmd(&argv[1..]),
        "diff" => diff_cmd(&argv[1..]),
        "room" => room_cmd(&argv[1..]),
        "exits" => exits_cmd(&argv[1..]),
        "pads" => pads_cmd(&argv[1..]),
        "follow" => follow_cmd(&argv[1..]),
        "groups" => groups_cmd(&argv[1..]),
        "grow" => grow_cmd(&argv[1..]),
        "schematic" | "sch" => schematic_cmd(&argv[1..]),
        "entries" => entries_cmd(&argv[1..]),
        "widen" => widen_cmd(&argv[1..]),
        "tighten" => tighten_cmd(&argv[1..]),
        "style" => style_cmd(&argv[1..]),
        "fields" => fields_cmd(&argv[1..]),
        "packages" => packages_cmd(&argv[1..]),
        "quote" => quote_cmd(&argv[1..]),
        "models" => models_cmd(&argv[1..]),
        "notes" | "note" => notes_cmd(&argv[1..]),
        "bom" => bom_cmd(&argv[1..]),
        "session" => session_cmd(&argv[1..]),
        "try" => try_cmd(&argv[1..]),
        "recipes" => recipes_cmd(&argv[1..]),
        "fence" => fence_cmd(&argv[1..]),
        "frame" => frame_cmd(&argv[1..]),
        "line" | "lines" => line_cmd(&argv[1..]),
        "habits" | "habit" => habits_cmd(&argv[1..]),
        "version" | "--version" | "-V" => {
            println!("pcbcraft {} ({})", env!("CARGO_PKG_VERSION"), pcbcraft::service::commit().map(|c| format!("commit {}{}", &c[..c.len().min(7)], if pcbcraft::service::build().ends_with("-dirty") { ", with changes beside it" } else { "" })).unwrap_or_else(|| "a local build".into()));
            Ok(true)
        }
        "help" | "--help" | "-h" => match argv.get(1).map(|s| s.as_str()) {
            None => {
                print!("{}", usage_index());
                Ok(true)
            }
            Some("all") => {
                print!("{USAGE}");
                Ok(true)
            }
            Some(c) if argv.len() > 2 => usage_about(c, &argv[2..]).map(|u| print!("{u}")).map(|_| true).ok_or_else(|| format!("unknown command '{c}'\n\n{}", usage_index())),
            Some(c) => usage_of(c).map(|u| print!("{u}")).map(|_| true).ok_or_else(|| format!("unknown command '{c}'\n\n{}", usage_index())),
        },
        other => Err(format!("unknown command '{other}'\n\n{}", usage_index())),
    };
    if let Some(w) = &watched {
        w.end(r.is_ok());
    }
    match r {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        // Nothing to work on: the command's own help says what it wants.
        Err(e) if argv.len() == 1 && e == "board file missing" => {
            eprint!("pcbcraft: {cmd} needs a board\n\n{}", usage_of(cmd).unwrap_or_else(usage_index));
            ExitCode::from(2)
        }
        Err(e) => {
            eprintln!("pcbcraft: {e}");
            ExitCode::from(2)
        }
    }
}

fn print_info(b: &Board) {
    let bb = b.bbox();
    let pads: usize = b.parts.iter().map(|p| p.pads.len()).sum();
    let nets = b.net_pads().iter().filter(|p| p.len() >= 2).count();
    println!("board      {:.1} x {:.1} mm, layers {}", bb.w(), bb.h(), b.layers.join(" "));
    println!(
        "parts      {} ({} locked), pads {}, nets {}",
        b.parts.len(),
        b.parts.iter().filter(|p| p.locked).count(),
        pads,
        nets
    );
    println!("copper     {} tracks {:.1} mm, {} vias, airwires {:.1} mm", b.tracks.len(), b.track_length(), b.vias.len(), b.airwire_length());
    let r = &b.rules;
    println!(
        "rules      clearance {} track {} via {}/{} edge {}",
        r.clearance, r.track_width, r.via_dia, r.via_drill, r.edge_clearance
    );
    let zone_nets = b.zone_nets();
    if !zone_nets.is_empty() {
        let names: Vec<&str> = zone_nets.iter().map(|&n| b.net_name(n)).collect();
        println!("zones      {}", names.join(" "));
    }
}

fn info(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let (b, _) = kicad::load(&a.board()?)?;
    print_info(&b);
    print_density(&b);
    print_setup(&b, &a.board()?);
    print_marks(&b, &a.board()?);
    Ok(true)
}

/// How full the board is: its `fill` line, and on a tight board what can be done about it. A
/// board without an outline has its size still to choose: the parts' area is all there is to say.
fn print_fill(b: &Board) {
    match place::fill(b) {
        Some(f) => f.lines().iter().for_each(|l| println!("{l}")),
        None => {
            let parts: f64 = b.parts.iter().map(|q| q.body.area()).sum();
            if parts > 0.0 {
                println!("fill       the parts' courtyards {:.1} cm2; no outline yet", parts / 100.0);
            }
        }
    }
}

/// How much of the board the parts take, and the finest pitch among them: the first figures of a
/// new board's room (the new-board skill).
fn print_density(b: &Board) {
    print_fill(b);
    // The finest pitch: the least distance between the middles of two pads of one part, among
    // parts of four pads or more.
    let pads = b.abs_pads();
    let mut fine: Vec<(f64, String)> = Vec::new();
    for (i, q) in b.parts.iter().enumerate() {
        let mine: Vec<pcbcraft::geom::Pt> = pads.iter().filter(|ap| ap.part == i).map(|ap| ap.shape.c).collect();
        if mine.len() < 4 {
            continue;
        }
        let mut least = f64::INFINITY;
        for x in 0..mine.len() {
            for y in x + 1..mine.len() {
                least = least.min(mine[x].dist(mine[y]));
            }
        }
        if least.is_finite() && least > 1e-3 {
            fine.push(((least * 1000.0).round() / 1000.0, q.refdes.clone()));
        }
    }
    fine.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    if let Some(&(p, _)) = fine.first() {
        let finest: Vec<&str> = fine.iter().filter(|f| (f.0 - p).abs() < 1e-6).map(|f| f.1.as_str()).collect();
        let next: Vec<String> = {
            let mut v: Vec<f64> = fine.iter().map(|f| f.0).collect();
            v.dedup_by(|x, y| (*x - *y).abs() < 1e-6);
            v.iter().skip(1).take(3).map(|x| format!("{x}")).collect()
        };
        println!(
            "pitch      finest {p} mm: {}{}{}",
            finest.iter().take(8).cloned().collect::<Vec<_>>().join(" "),
            if finest.len() > 8 { " …" } else { "" },
            if next.is_empty() { String::new() } else { format!("; then {} mm", next.join(", ")) }
        );
    }
}

/// The board's make-up as whoever sets it up reads it: thickness and vias in the mask, then each
/// copper layer with what it is for, the direction the router takes on it (the habits' word over
/// the default) and the zones on it; the net classes; the habits that change routing.
fn print_setup(b: &Board, path: &Path) {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let thickness = text.find("(general").and_then(|i| {
        let rest = &text[i..];
        let t = rest.find("(thickness ")? + "(thickness ".len();
        rest[t..].split(')').next()?.trim().parse::<f64>().ok()
    });
    let vias = match b.open_vias {
        [false, false] => "covered by solder mask (tented)".to_string(),
        [true, true] => "open in the solder mask".to_string(),
        [f, _] => format!("open on the {} only", if f { "front" } else { "back" }),
    };
    println!("build-up   {}, vias {vias}", thickness.map(|t| format!("{t} mm thick")).unwrap_or_else(|| "thickness not said".into()));
    let mut p = pcbcraft::route::RouteParams::default();
    let mut copy = b.clone();
    let habit = pcbcraft::habits::apply_route(&mut p, &mut copy, &pcbcraft::habits::options(path, "route")).is_ok() && !p.roles.is_empty();
    let roles = if habit { p.roles.clone() } else { pcbcraft::route::default_roles(b) };
    for (l, name) in b.layers.iter().enumerate() {
        let zones: Vec<&str> = b.zones.iter().filter(|z| z.layers & (1 << l) != 0).map(|z| b.net_name(z.net)).collect();
        let role = roles.get(l).map(|r| r.name()).unwrap_or("?");
        let what = if role == "plane" { "plane".to_string() } else { format!("signal, route {role}") };
        let line = format!("layer      {name:<8} {what:<18}{}", if zones.is_empty() { String::new() } else { format!(" zones {}", zones.join(" ")) });
        println!("{}", line.trim_end());
    }
    println!("directions {}", if habit { "from a habit (pcbcraft habits)" } else { "the router's default: front h, back v, inner 45, 135, any …; planes where zones cover the board" });
    if !b.classes.is_empty() {
        let names: Vec<String> = b.classes.iter().map(|c| format!("{} {}/{}", c.name, c.track_width, c.clearance)).collect();
        println!("classes    {} besides Default (track/clearance): {}", b.classes.len(), names.join(", "));
    }
    for (name, opts) in pcbcraft::habits::asked(path, "route") {
        let o: Vec<String> = opts.iter().map(|(k, v)| format!("--{k}{}", v.as_deref().map(|v| format!(" {v}")).unwrap_or_default())).collect();
        println!("habit      '{name}' routes with {}", o.join(" "));
    }
}

/// What the pass that brings tracks into pads along their length did.
fn print_axial(done: (usize, usize)) {
    if let Some(l) = pcbcraft::entries::axial_line(done) {
        println!("{l}");
    }
}

fn print_check(b: &Board, rep: &drc::Report) {
    println!(
        "check      {} nets, {} missing links in {} nets, clearance {}, edge {}, courtyard {}, keep-out {}, via by pad {}, dangling {}, holes {}",
        rep.nets_total,
        rep.missing_links(),
        rep.unconnected.len(),
        rep.count("clearance"),
        rep.count("edge"),
        rep.count("courtyard"),
        rep.count("keepout"),
        rep.count("via_pad"),
        rep.count("dangling"),
        rep.count("hole_to_hole")
    );
    // Frames: parts that other parts may stand inside, and how many do.
    let frames: Vec<String> = b
        .parts
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let h = f.abs_hollow()?;
            let inside = b.parts.iter().enumerate().filter(|(j, q)| *j != i && h.contains(q.abs_body().lo) && h.contains(q.abs_body().hi)).count();
            Some(format!("{} ({:.1} x {:.1} mm free, {inside} part(s) inside)", f.refdes, h.w(), h.h()))
        })
        .collect();
    if !frames.is_empty() {
        println!("frames     {}: a courtyard drawn as a ring, or no courtyard and pads of one net round an empty middle; parts may stand inside, clear of the pads", frames.join(", "));
    }
    println!(
        "copper     {:.1} mm, {} vias, corners: {} acute, {} right angle",
        rep.track_length, rep.vias, rep.acute_corners, rep.right_corners
    );
    // Where the acute corners are; the right angles are many and are listed by --json.
    // Three tracks meeting at a point make two corners there: the place is said once.
    let mut acute: Vec<String> = rep.corners.iter().filter(|c| c.acute).map(|c| format!("  acute      {} on {} at {:.2} {:.2}", b.net_name(c.net), b.layers.get(c.layer).map(|l| l.as_str()).unwrap_or("?"), c.at.x, c.at.y)).collect();
    acute.dedup();
    for l in acute.iter().take(12) {
        println!("{l}");
    }
    if acute.len() > 12 {
        println!("  … {} more (check --json lists every corner, the right angles too)", acute.len() - 12);
    }
    // Vias under the project's own minimums: KiCad's check calls each one an error (PCB-463).
    let under = drc::vias_under_minimums(b);
    if !under.is_empty() {
        let r = &b.rules;
        let sizes: Vec<String> = under.iter().map(|&(d, h, n)| format!("{n} of {d}/{h}")).collect();
        println!(
            "vias       {} under the project's minimums (via {}, hole {}, ring {} mm): {}; KiCad's check calls them errors: the minimums lowered to the fab's smallest (KiCad's Board Setup, Constraints; pcbcraft classes BOARD --minimums shows them), or larger vias",
            under.iter().map(|u| u.2).sum::<usize>(),
            r.min_via,
            r.min_drill,
            r.min_ring,
            sizes.join(", ")
        );
    }
    let necks = pcbcraft::widen::necks(b);
    if necks.stretches > 0 {
        println!(
            "widths     {:.1} of {:.1} mm on {} net(s) narrower than the net class's width, in {} stretch(es) (necks; pcbcraft widen BOARD widens those with room)",
            necks.narrow_mm, necks.of_mm, necks.nets, necks.stretches
        );
    }
    if let Some(w) = pcbcraft::classes::thin_grounds(b) {
        println!("classes    {w}");
    }
    let entries = pcbcraft::entries::entries(b);
    if !entries.is_empty() {
        let mut seen: Vec<(usize, usize)> = Vec::new();
        let named: Vec<String> = entries
            .iter()
            .filter(|e| {
                let new = !seen.contains(&(e.part, e.pad));
                seen.push((e.part, e.pad));
                new
            })
            .map(|e| format!("{}.{} {}", b.parts[e.part].refdes, b.parts[e.part].pads[e.pad].name, e.kind.name()))
            .collect();
        println!("entries    {} pad(s) a track comes into not along its length from its middle (a wish, not a fault): {}{}", named.len(), named.iter().take(8).cloned().collect::<Vec<_>>().join(", "), if named.len() > 8 { " … (pcbcraft entries BOARD names them all)" } else { "" });
    }
    if rep.waiting > 0 {
        println!("waiting    {} part(s) beside the board, not placed yet: {} fault(s) among them not counted", rep.waiting, rep.waiting_faults);
    }
    if b.rules.shared_yards {
        println!("yards      shared: courtyards may lie over one another, and courtyard counts the parts with a pad or their body on the courtyard of another (a trial; the project ignores KiCad's courtyard overlaps)");
    }
    if b.edges.is_empty() {
        println!("outline    none: the board has no edge (Edge.Cuts), so nothing was checked against it; KiCad's check will refuse it. place --fit or like draws one");
    }
    for v in rep.violations.iter().take(15) {
        println!("{}", violation_line(v));
    }
    if rep.violations.len() > 15 {
        println!("  … {} more", rep.violations.len() - 15);
    }
    for (n, k) in rep.unconnected.iter().take(15) {
        let filled = b.zones.iter().any(|z| z.net == *n && !z.fills.is_empty());
        let zone = match (b.zone_layers(*n) != 0, filled) {
            (true, false) => " (has a zone that is not filled: pcbcraft fill, and check again)",
            (true, true) => " (its zone is filled and does not reach: after a change of copper fill again, pcbcraft fill; else it wants a via or a track there)",
            _ => "",
        };
        // Where a pour does not reach is hard to see: say where the nearest gap is.
        let gap = if filled { rep.airwires.iter().find(|w| w.2 == *n) } else { None };
        let gap = gap.map_or_else(String::new, |w| {
            let at = |p: pcbcraft::geom::Pt| {
                let pad = b.abs_pads().iter().find(|q| q.net == *n && q.shape.sdf(p) <= 0.0).map(|q| format!(" {}.{}", b.parts[q.part].refdes, b.parts[q.part].pads[q.pad].name));
                format!("({:.2}, {:.2}){}", p.x, p.y, pad.unwrap_or_default())
            };
            format!(", from {} to {}", at(w.0), at(w.1))
        });
        // Pads nothing comes to account for the links: another pour would not help them.
        let bare = if filled || b.zone_layers(*n) == 0 { drc::bare_pads(b, *n) } else { Vec::new() };
        let zone = if (1..=*k).contains(&bare.len()) {
            let names: Vec<String> = bare.iter().map(|&(q, d)| format!("{}.{}", b.parts[q].refdes, b.parts[q].pads[d].name)).collect();
            format!(" (no track, via or pour comes to pad {}: pcbcraft exits BOARD {} says what is in its way)", short_list(&names, 6), names[0])
        } else {
            zone.to_string()
        };
        println!("  open       {} needs {} more link(s){gap}{}", b.net_name(*n), k, zone);
    }
    if rep.unconnected.len() > 15 {
        println!("  … {} more", rep.unconnected.len() - 15);
    }
}

/// The fab named on the command line: JLCPCB unless told otherwise, none with `--fab none` (`--maker`, the old name, works too).
fn maker_of(a: &Args) -> Result<Option<pcbcraft::maker::Maker>, String> {
    match a.get("fab").or(a.get("maker")).unwrap_or("jlcpcb") {
        "none" => Ok(None),
        name => pcbcraft::maker::Maker::load(name).map(Some),
    }
}

fn print_maker(b: &Board, a: &Args) -> Result<(), String> {
    if let Some(m) = maker_of(a)? {
        let stack = a.board().ok().and_then(|p| kicad::load(&p).ok()).and_then(|(_, doc)| pcbcraft::maker::stack_of(&doc)).filter(|st| st.copper_layers() == b.layers.len());
        for w in m.check_with(b, stack.as_ref()) {
            println!("  fab        {w}");
        }
    }
    Ok(())
}

/// A board without its project file is checked and routed by KiCad's default rules: say so. And
/// a project that sets no board minimums: the hole clearance, hole to hole and copper to edge are
/// KiCad's defaults then, not the fab's.
fn note_rules(board: &Path) {
    let pro = board.with_extension("kicad_pro");
    let name = pro.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    match std::fs::read_to_string(&pro) {
        Err(_) => println!("rules      no {name} beside the board: KiCad's default rules and classes are used, not the project's"),
        Ok(t) if Json::parse(&t).is_ok_and(|j| j.path(&["board", "design_settings", "rules"]).is_none()) => {
            let r = pcbcraft::board::Rules::default();
            println!(
                "rules      {name} sets no board minimums: KiCad's defaults are used (hole clearance {}, hole to hole {}, copper to edge {} mm), not the fab's; pcbcraft classes BOARD --minimums writes the fab's",
                r.hole_clearance, r.hole_to_hole, r.edge_clearance
            );
        }
        Ok(_) => {}
    }
}

/// Pin types and names from the schematic beside the board, when the board does not carry them:
/// which pins are supply inputs and outputs, for what serves a chip (`support`).
fn learn_from_schematic(b: &mut Board, board: &Path) {
    let sch = board.with_extension("kicad_sch");
    if sch.exists() {
        if let Ok(s) = pcbcraft::schematic::load(&sch, false) {
            pcbcraft::support::learn_pins(b, &s);
            pcbcraft::support::learn_owners(b, &s);
        }
    }
}

fn check(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json", "kicad", "hot"])?;
    yards_option(&a)?;
    let (mut b, doc) = kicad::load(&a.board()?)?;
    if a.has("kicad") {
        return kicad_check(&a.board()?, a.has("json"));
    }
    learn_from_schematic(&mut b, &a.board()?);
    if !a.has("json") {
        note_rules(&a.board()?);
        let sch = a.board()?.with_extension("kicad_sch");
        if !sch.exists() {
            println!("schematic  none beside the board ({}): pin types and which chip a capacitor serves are guessed from net names", sch.file_name().unwrap_or_default().to_string_lossy());
        }
    }
    let rep = drc::check_poured(&b);
    // --hot: where the open links gather (GitHub #13).
    if a.has("hot") {
        let cell = a.num("cell")?.unwrap_or(project::HOT_CELL);
        if cell <= 0.0 {
            return Err("--cell: a size in mm above 0".into());
        }
        let top = a.num("top")?.unwrap_or(8.0) as usize;
        let hot = project::hot_cells(&b, &rep, cell);
        let ends: usize = hot.iter().map(|h| h.ends).sum();
        if a.has("json") {
            println!("{}", Json::obj(vec![("cell", cell.into()), ("ends", ends.into()), ("cells", Json::Arr(hot.iter().take(top).map(|h| h.to_json()).collect()))]).pretty());
            return Ok(true);
        }
        if hot.is_empty() {
            println!("hot        nothing open");
            return Ok(true);
        }
        println!("hot        {ends} ends of {} open link(s) in {} cell(s) of {cell} mm; the fullest:", rep.airwires.len(), hot.len());
        let mut shown = 0;
        for h in hot.iter().take(top) {
            shown += h.ends;
            let parts: Vec<String> = h.parts.iter().take(6).map(|(r, n)| format!("{r} {n}")).collect();
            println!("  {:>4} ends  ({:.1}, {:.1})-({:.1}, {:.1})  {:>3.0} %  {}", h.ends, h.x, h.y, h.x + h.cell, h.y + h.cell, 100.0 * h.ends as f64 / ends as f64, parts.join(", "));
        }
        println!("           these {} hold {:.0} % of the ends; room in one: pcbcraft place {} --area {} -o …", hot.len().min(top), 100.0 * shown as f64 / ends as f64, a.board()?.display(), hot[0].area());
        return Ok(true);
    }
    // --kind dangling[,clearance…]: every fault of those kinds, none left out for the others.
    if let Some(kinds) = a.get("kind") {
        let kinds: Vec<&str> = kinds.split(',').map(str::trim).collect();
        let known = ["clearance", "edge", "courtyard", "keepout", "via_pad", "hole_to_hole", "dangling"];
        if let Some(k) = kinds.iter().find(|k| !rep.violations.iter().any(|v| v.kind == **k) && !known.contains(k)) {
            return Err(format!("--kind {k}: one of {}", known.join(", ")));
        }
        let only: Vec<&drc::Violation> = rep.violations.iter().filter(|v| kinds.contains(&v.kind)).collect();
        if a.has("json") {
            println!("{}", Json::obj(vec![("kinds", Json::Arr(kinds.iter().map(|k| (*k).into()).collect())), ("count", only.len().into()), ("violations", Json::Arr(only.iter().map(|v| drc::violation_json(v)).collect()))]).pretty());
        } else {
            println!("check      {} fault(s) of {}", only.len(), kinds.join(", "));
            for v in &only {
                println!("{}", violation_line(v));
            }
        }
        return Ok(only.is_empty());
    }
    let skews = match_skews(&b, &doc, &a)?;
    let against = against_misses(&b, &doc, &a)?;
    if a.has("json") {
        let mut j = rep.to_json(&b);
        let st = pcbcraft::fiducial::status(&b, &doc, pcbcraft::fiducial::Params::default().clear);
        j.set(
            "fiducials",
            Json::Arr(
                st.iter()
                    .map(|s| {
                        Json::obj(vec![
                            ("side", pcbcraft::fiducial::side_name(s.back).into()),
                            ("needed", s.needed.into()),
                            ("marks", Json::Arr(s.fids.iter().map(|f| Json::obj(vec![("ref", f.refdes.as_str().into()), ("x", f.at.x.into()), ("y", f.at.y.into()), ("dia", f.dia.into()), ("mask", f.mask.into())])).collect())),
                            ("faults", Json::Arr(s.faults.iter().map(|x| x.as_str().into()).collect())),
                        ])
                    })
                    .collect(),
            ),
        );
        j.set("test_points", Json::Arr(pcbcraft::testpoints::review(&b).into_iter().map(Json::from).collect()));
        j.set("support", Json::Arr(pcbcraft::support::review(&b).into_iter().map(Json::from).collect()));
        j.set("modules", Json::Arr(pcbcraft::outdated::moved_on(&a.board()?.with_extension("kicad_sch")).iter().map(|m| m.to_json()).collect()));
        j.set("isolation", Json::Arr(pcbcraft::barrier::review(&b).into_iter().map(Json::from).collect()));
        j.set("probe", pcbcraft::access::review_excusing(&b, &pcbcraft::access::Settings::of_workspace(), &pcbcraft::access::excused(&a.board()?)).to_json());
        j.set("skew", Json::Arr(skews.iter().map(|(nets, within, lens)| Json::obj(vec![("nets", Json::Arr(nets.iter().map(|n| n.as_str().into()).collect())), ("within", (*within).into()), ("mm", Json::Arr(lens.iter().map(|l| ((l * 100.0).round() / 100.0).into()).collect()))])).collect()));
        j.set("variant_cuts", cuts_json(&pcbcraft::variant::cuts(&b)));
        j.set("against", Json::Arr(against.iter().map(|(net, len, lo, hi)| Json::obj(vec![("net", net.as_str().into()), ("mm", ((len * 100.0).round() / 100.0).into()), ("from", ((lo * 100.0).round() / 100.0).into()), ("to", ((hi * 100.0).round() / 100.0).into())])).collect()));
        println!("{}", j.pretty());
    } else {
        print_check(&b, &rep);
        print_skews(&skews);
        for (net, len, lo, hi) in &against {
            println!("  against    {net} {len:.2} mm, the clock's window {lo:.2} to {hi:.2} mm: {}", if len < lo { "pcbcraft tune BOARD lengthens it" } else { "longer than the clock allows: route it shorter, or the clock longer" });
        }
        print_near(&b, &pcbcraft::classes::near(&b));
        print_marks(&b, &a.board()?);
        for n in pcbcraft::testpoints::review(&b) {
            println!("  test point {n}");
        }
        for n in pcbcraft::support::review(&b) {
            println!("  support    {n}");
        }
        for n in pcbcraft::barrier::review(&b) {
            println!("  isolation  {n}");
        }
        let moved = pcbcraft::outdated::moved_on(&a.board()?.with_extension("kicad_sch"));
        for m in &moved {
            println!("  module     {}", m.say());
        }
        if !moved.is_empty() {
            println!("             what changed: modulecraft outdated {} (for the next revision, or before this one is ordered)", a.board()?.with_extension("kicad_sch").display());
        }
        print_access(&b, &a.board()?);
        print_fiducials(&b, &doc);
        print_maker(&b, &a)?;
        for c in pcbcraft::variant::cuts(&b) {
            println!("  variant    {}", c.say());
        }
    }
    Ok(rep.clean() && skews.is_empty() && against.is_empty())
}

/// The nets held against a clock that lie outside its window: name, length, the window (PCB-425).
fn against_misses(b: &Board, doc: &kicad::Doc, a: &Args) -> Result<Vec<(String, f64, f64, f64)>, String> {
    let dru = a.board()?.with_extension("kicad_dru");
    let list = std::fs::read_to_string(&dru).map(|t| pcbcraft::classes::read_against(&t)).unwrap_or_default();
    let stack = stack_for(b, doc, a).ok().map(|s| s.0);
    let routed = |n: usize| b.tracks.iter().any(|t| t.net == n);
    let mut out = Vec::new();
    for (_, g) in &list {
        let clock = g.clock.iter().filter_map(|n| b.net_id(n)).filter(|&n| routed(n)).map(|n| pcbcraft::tune::length(b, n, stack.as_ref())).fold(f64::INFINITY, f64::min);
        if !clock.is_finite() {
            continue;
        }
        let (lo, hi) = (clock + g.from, clock + g.to);
        for n in g.nets.iter().filter_map(|n| b.net_id(n)).filter(|&n| routed(n)) {
            let len = pcbcraft::tune::length(b, n, stack.as_ref());
            if len < lo - 1e-6 || len > hi + 1e-6 {
                out.push((b.net_name(n).to_string(), len, lo, hi));
            }
        }
    }
    Ok(out)
}

/// The length matches of the board's classes that are out of range: their nets, the range, and the
/// lengths, through the vias too by the build-up, as `tune` and `line` measure them.
/// KiCad's own check of the board, with the board held to its schematic, counted by kind.
fn kicad_check(path: &Path, json: bool) -> Result<bool, String> {
    let tmp = std::env::temp_dir().join(format!("pcbcraft-drc-{}.json", std::process::id()));
    let mut args = vec!["pcb", "drc", "--format", "json", "--severity-error", "--severity-warning"];
    let sch = path.with_extension("kicad_sch");
    if sch.exists() {
        args.push("--schematic-parity");
    }
    let (o, p) = (tmp.to_string_lossy().to_string(), path.to_string_lossy().to_string());
    args.extend(["-o", o.as_str(), p.as_str()]);
    kicad::run_cli(&args)?;
    let text = std::fs::read_to_string(&tmp).map_err(|e| format!("KiCad's report: {e}"))?;
    let _ = std::fs::remove_file(&tmp);
    if json {
        println!("{text}");
    }
    let j = Json::parse(&text)?;
    let version = j.get("kicad_version").and_then(|v| v.as_str()).unwrap_or("?").to_string();
    let mut bad = false;
    for (key, what) in [("violations", "rules"), ("unconnected_items", "unconnected"), ("schematic_parity", "parity")] {
        let list = j.get(key).map(|l| l.as_arr().to_vec()).unwrap_or_default();
        let mut kinds: Vec<(String, String, usize)> = Vec::new();
        for v in &list {
            let (t, sev) = (v.get("type").and_then(|x| x.as_str()).unwrap_or("?"), v.get("severity").and_then(|x| x.as_str()).unwrap_or("error"));
            match kinds.iter_mut().find(|k| k.0 == t) {
                Some(k) => k.2 += 1,
                None => kinds.push((t.to_string(), sev.to_string(), 1)),
            }
            bad |= sev == "error";
        }
        kinds.sort_by_key(|k| std::cmp::Reverse(k.2));
        if !json {
            let parts: Vec<String> = kinds.iter().map(|(t, sev, n)| format!("{t} {n}{}", if sev == "warning" { " (warning)" } else { "" })).collect();
            println!("kicad      {what}: {}", if parts.is_empty() { "none".to_string() } else { parts.join(", ") });
            for v in list.iter().take(3) {
                let d = v.get("description").and_then(|x| x.as_str()).unwrap_or("");
                let items: Vec<&str> = v.get("items").map(|i| i.as_arr().iter().filter_map(|x| x.get("description").and_then(|d| d.as_str())).collect()).unwrap_or_default();
                println!("  {d}: {}", items.join(" – "));
            }
        }
    }
    if !json {
        println!("kicad      checked by KiCad {version}{}", if sch.exists() { ", the board held to its schematic" } else { "; no schematic beside the board, so not held to one" });
    }
    Ok(!bad)
}

use pcbcraft::report::Skew;

fn print_skews(skews: &[Skew]) {
    for l in pcbcraft::report::skew_lines(skews) {
        println!("{l}");
    }
}

fn print_near(b: &Board, near: &[pcbcraft::classes::Near]) {
    for l in pcbcraft::report::near_lines(b, near) {
        println!("{l}");
    }
}

/// After nets were laid again beside copper that stays: what of their classes' wishes the new
/// copper does not keep, and the matched lengths it has put out of range. Neither is a fault of
/// the check; both are what the full routing would have looked after.
fn print_wishes(b: &Board, doc: &kicad::Doc, a: &Args, nets: &[usize], out: &Path) -> Result<(), String> {
    // Measured on the board as it was written, so that pcbcraft classes gives the same figures.
    let written = kicad::load(out).map(|x| x.0);
    let near: Vec<pcbcraft::classes::Near> = pcbcraft::classes::near(written.as_ref().unwrap_or(b)).into_iter().filter(|n| nets.contains(&n.a) || nets.contains(&n.b)).collect();
    print_near(b, &near);
    let names: Vec<&str> = nets.iter().map(|&n| b.net_name(n)).collect();
    let skews: Vec<Skew> = match_skews(b, doc, a)?.into_iter().filter(|s| s.0.iter().any(|n| names.contains(&n.as_str()))).collect();
    print_skews(&skews);
    Ok(())
}

use pcbcraft::report::violation_line;

fn match_skews(b: &Board, doc: &kicad::Doc, a: &Args) -> Result<Vec<Skew>, String> {
    let dru = a.board()?.with_extension("kicad_dru");
    let matches = std::fs::read_to_string(&dru).map(|t| pcbcraft::classes::read_matches(&t)).unwrap_or_default();
    let stack = stack_for(b, doc, a).ok().map(|s| s.0);
    let mut out = Vec::new();
    for m in &matches {
        let ids: Vec<usize> = m.nets.iter().filter_map(|n| b.net_id(n)).collect();
        // Not routed yet: nothing to hold to a length.
        if ids.len() < 2 || ids.iter().any(|&n| !b.tracks.iter().any(|t| t.net == n)) {
            continue;
        }
        let lens: Vec<f64> = ids.iter().map(|&n| pcbcraft::tune::length(b, n, stack.as_ref())).collect();
        let spread = lens.iter().cloned().fold(f64::MIN, f64::max) - lens.iter().cloned().fold(f64::MAX, f64::min);
        if spread > m.within + 1e-6 {
            out.push((ids.iter().map(|&n| b.net_name(n).to_string()).collect(), m.within, lens));
        }
    }
    Ok(out)
}

fn write_svg(b: &Board, path: &Path) -> Result<(), String> {
    let rep = drc::check(b);
    std::fs::write(path, svg::render(b, &rep.airwires)).map_err(|e| format!("{}: {e}", path.display()))
}

/// The board, or the board as restore point --point holds it.
fn board_at_point(a: &Args) -> Result<pcbcraft::board::Board, String> {
    let path = a.board()?;
    match a.get("point") {
        None => Ok(kicad::load(&path)?.0),
        Some(n) => {
            let id: usize = n.parse().map_err(|_| format!("--point: '{n}' is not a number"))?;
            Ok(kicad::from_texts(&Project::of(&path).point_text(id)?, None, None)?.0)
        }
    }
}

fn render(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let b = board_at_point(&a)?;
    let out = a.get("o").ok_or("-o FILE.svg missing")?;
    if let Some(at) = a.get("at") {
        let at = pcbcraft::copper::parse_pt(at)?;
        let layer = match a.get("layer") {
            None => 0,
            Some(l) => b.layers.iter().position(|x| x == l).ok_or_else(|| format!("no copper layer {l}: {}", b.layers.join(" ")))?,
        };
        let net = match a.get("net") {
            None => pcbcraft::board::NO_NET,
            Some(n) => b.net_id(n).ok_or_else(|| format!("no net named '{n}'"))?,
        };
        let radius = a.num("radius")?.unwrap_or(2.0).clamp(0.2, 50.0);
        let px = (600.0 / (2.0 * radius)).clamp(20.0, 200.0);
        if let Some(dir) = Path::new(out).parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(out, pcbcraft::alike::png(&b, at, radius, layer, net, px)).map_err(|e| format!("{out}: {e}"))?;
        println!("wrote {out}: {:.1} mm around ({:.2}, {:.2}) on {}, {:.0} pixels per mm", 2.0 * radius, at.x, at.y, b.layers.get(layer).map(|s| s.as_str()).unwrap_or("?"), px);
        return Ok(true);
    }
    // The corridors kept with the board, over it (PCB-435).
    let kept: Vec<(String, Vec<pcbcraft::geom::Pt>, f64)> = a.board().ok().and_then(|p| pcbcraft::corridor::saved(&p).ok()).unwrap_or_default().iter().filter_map(|c| pcbcraft::corridor::drawn(&b, c).map(|(p, w)| (c.name.clone(), p, w))).collect();
    if kept.is_empty() {
        write_svg(&b, Path::new(out))?;
    } else {
        let rep = drc::check(&b);
        std::fs::write(out, svg::render_corridors(&b, &rep.airwires, &kept)).map_err(|e| format!("{out}: {e}"))?;
    }
    println!("wrote {out}{}", if kept.is_empty() { String::new() } else { format!(", with the corridor(s) {}", kept.iter().map(|k| k.0.as_str()).collect::<Vec<_>>().join(", ")) });
    Ok(true)
}

/// A state of the board: the file as it lies ("work"), another board file, a restore point
/// ("point:N") or anything git names (HEAD, HEAD~2, a branch, a commit). With it, whether the
/// state has its project file, which carries the rules and classes.
fn board_state(path: &Path, what: &str) -> Result<(pcbcraft::board::Board, bool), String> {
    let pro = |p: &Path| p.with_extension("kicad_pro").exists();
    if what == "work" {
        return Ok((kicad::load(path)?.0, pro(path)));
    }
    if what.ends_with(".kicad_pcb") && Path::new(what).is_file() {
        return Ok((kicad::load(Path::new(what))?.0, pro(Path::new(what))));
    }
    if let Some(n) = what.strip_prefix("point:") {
        let id: usize = n.parse().map_err(|_| format!("'{what}': point:N wants a number"))?;
        let text = Project::of(path).point_text(id)?;
        let side = |ext: &str| std::fs::read_to_string(path.with_extension(ext)).ok();
        let (p, r) = (side("kicad_pro"), side("kicad_dru"));
        return Ok((kicad::from_texts(&text, p.as_deref(), r.as_deref())?.0, p.is_some()));
    }
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let git = |args: &[&str]| -> Result<String, String> {
        let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().map_err(|e| format!("git: {e}"))?;
        if !out.status.success() {
            return Err(format!("{what}: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        String::from_utf8(out.stdout).map_err(|_| format!("{what}: not text"))
    };
    let prefix = git(&["rev-parse", "--show-prefix"])?;
    let at = |ext: &str| {
        let name = path.with_extension(ext).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        git(&["show", &format!("{what}:{}{name}", prefix.trim())])
    };
    let text = at("kicad_pcb")?;
    let (p, r) = (at("kicad_pro").ok(), at("kicad_dru").ok());
    Ok((kicad::from_texts(&text, p.as_deref(), r.as_deref())?.0, p.is_some()))
}

/// Places and parts marked for the person on the board in their editor.
fn highlight_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::watch::Mark;
    let a = Args::parse(argv, &["clear"])?;
    let path = a.board()?;
    let labels = a.all("label");
    let mut marks = Vec::new();
    for (i, v) in a.all("at").iter().enumerate() {
        let n: Vec<f64> = v.split(',').map(|s| s.trim().parse::<f64>().map_err(|_| format!("--at {v}: X,Y or X,Y,R in mm"))).collect::<Result<_, _>>()?;
        if n.len() < 2 || n.len() > 3 {
            return Err(format!("--at {v}: X,Y or X,Y,R in mm"));
        }
        marks.push(Mark { x: n[0], y: n[1], r: n.get(2).copied().unwrap_or(1.5), label: labels.get(i).cloned().unwrap_or_default() });
    }
    let refs: Vec<String> = a.all("parts").iter().flat_map(|s| s.split(',').map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).collect::<Vec<_>>()).collect();
    let nets: Vec<String> = a.all("nets").iter().flat_map(|s| s.split(',').map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).collect::<Vec<_>>()).collect();
    if !nets.is_empty() {
        let (b, _) = kicad::load(&path)?;
        net_list(&b, &nets)?;
    }
    if let Some(kind) = a.get("check") {
        let (b, _) = kicad::load(&path)?;
        let rep = drc::check(&b);
        let kinds: Vec<&str> = kind.split(',').collect();
        for v in rep.violations.iter().filter(|v| kinds.contains(&v.kind) || kinds.contains(&"all")) {
            marks.push(Mark { x: v.at.x, y: v.at.y, r: 1.5, label: v.what.clone() });
        }
        if marks.is_empty() && refs.is_empty() {
            println!("highlight  the check finds no {kind}: nothing to mark");
        }
    }
    if !a.has("clear") && marks.is_empty() && refs.is_empty() && nets.is_empty() && a.get("check").is_none() {
        return Err("say what to mark: --at X,Y[,R] [--label TEXT], --parts R1,U2, --nets A,B, --check courtyard; or --clear".into());
    }
    let title = a.get("title").unwrap_or("").to_string();
    let file = pcbcraft::watch::highlight(&path, &marks, &refs, &nets, &title)?;
    for (i, m) in marks.iter().enumerate() {
        println!("mark {:>3}   ({:.2}, {:.2}) r {:.1}{}", i + 1, m.x, m.y, m.r, if m.label.is_empty() { String::new() } else { format!(": {}", m.label) });
    }
    if !refs.is_empty() {
        println!("parts      {}", refs.join(" "));
    }
    if !nets.is_empty() {
        println!("nets       {}", nets.join(" "));
    }
    let shown = if pcbcraft::watch::watched(&path) { "shown on the board in the editor now" } else { "no editor shows the board now: a tab opened on it shows them" };
    println!("highlight  {} mark(s), {} part(s), {} net(s): {shown} ({})", marks.len(), refs.len(), nets.len(), file.display());
    Ok(true)
}

fn net_list(b: &Board, names: &[String]) -> Result<Vec<usize>, String> {
    names.iter().map(|n| b.net_id(n).ok_or_else(|| format!("no net named '{n}'"))).collect()
}

/// `--via DIA/DRILL` for the nets of a --link or --pair run.
fn link_via(a: &Args) -> Result<Option<(f64, f64)>, String> {
    let Some(v) = a.get("via") else { return Ok(None) };
    let (d, h) = v.split_once('/').ok_or("--via wants DIA/DRILL, for example 0.6/0.3")?;
    Ok(Some((d.parse().map_err(|_| "--via: bad diameter")?, h.parse().map_err(|_| "--via: bad drill")?)))
}

fn apply_rules(b: &mut Board, a: &Args) -> Result<(), String> {
    if let Some(v) = a.num("width")? {
        b.rules.track_width = v;
    }
    if let Some(v) = a.num("clearance")? {
        b.rules.clearance = v;
    }
    if let Some(v) = a.get("via") {
        let (d, h) = v.split_once('/').ok_or("--via wants DIA/DRILL, for example 0.6/0.3")?;
        b.rules.via_dia = d.parse().map_err(|_| "--via: bad diameter")?;
        b.rules.via_drill = h.parse().map_err(|_| "--via: bad drill")?;
        note_via_minimums(b, b.rules.via_dia, b.rules.via_drill);
    }
    Ok(())
}

/// A via asked for under the project's minimums: KiCad's check calls each one an error (PCB-463).
fn note_via_minimums(b: &Board, dia: f64, drill: f64) {
    let r = &b.rules;
    if dia < r.min_via - 1e-9 || drill < r.min_drill - 1e-9 || (dia - drill) / 2.0 < r.min_ring - 1e-9 {
        println!("rules      --via {dia}/{drill} is under the project's minimums (via {}, hole {}, ring {} mm): KiCad's check calls every such via an error", r.min_via, r.min_drill, r.min_ring);
    }
}

/// The memory a run took: the router's maps, and the most the process held.
fn print_memory(r: Option<&route::Router>) {
    use pcbcraft::memory;
    let mut parts = Vec::new();
    if let Some(r) = r {
        let (nx, ny, nl) = r.grid_size();
        parts.push(format!("the router's maps {} ({:.1} M cells)", memory::text(r.bytes() as u64), (nx * ny * nl) as f64 / 1e6));
    }
    if let Some(p) = memory::peak() {
        let of = memory::installed().map(|m| format!(" of {}", memory::text(m))).unwrap_or_default();
        parts.push(format!("at the most {}{of}", memory::text(p)));
    }
    if !parts.is_empty() {
        println!("memory     {}", parts.join(", "));
    }
}

/// What the habits that are on ask of a stage, said aloud, less what the command line says
/// itself: the word given now is the last one.
fn habit_options(a: &Args, stage: &str) -> Vec<(String, Option<String>)> {
    if a.has("no-habits") {
        return Vec::new();
    }
    let Ok(path) = a.board() else { return Vec::new() };
    let asked = pcbcraft::habits::asked(&path, stage);
    for (name, opts) in &asked {
        let text: Vec<String> = opts.iter().map(|(k, v)| format!("--{k}{}", v.as_ref().map(|v| format!(" {v}")).unwrap_or_default())).collect();
        println!("habit      '{name}': {}", text.join(" "));
    }
    asked.into_iter().flat_map(|x| x.1).filter(|(k, _)| !a.has(k)).collect()
}

/// The blind and buried holes a route may use: the structure `--hdi` names (default 1+N+1), as
/// the fab makes it on the board's build-up. A build-up the laser cannot go through is refused,
/// with the fab's build-ups that it can.
fn hdi_of(b: &Board, a: &Args) -> Result<pcbcraft::hdi::Structure, String> {
    use pcbcraft::hdi::{stackups_for, Limits, Structure};
    let nl = b.layers.len();
    let spec = a.get("hdi").unwrap_or("");
    let Some(m) = maker_of(a)? else {
        return Ok(Structure::free(nl));
    };
    let Some(lim) = Limits::of(&m) else {
        return Err(format!("{} has no blind or buried vias in its profile: --fab none for any hole (no fab builds most of them)", m.name));
    };
    let stack = a.board().ok().and_then(|p| kicad::load(&p).ok()).and_then(|(_, doc)| pcbcraft::maker::stack_of(&doc)).filter(|st| st.copper_layers() == nl);
    let fits = || -> String {
        // Only when the build-up is what stands in the way.
        if Structure::parse(spec, nl, None, &lim).is_err() {
            return String::new();
        }
        match stackups_for(&m, nl, spec).first() {
            Some((st, _)) => format!(" - {}'s build-up {} {:.1} mm takes it: pcbcraft layers BOARD {nl} --stackup {}", m.name, st.name, st.nominal, st.name),
            None => format!(" - none of {}'s build-ups for {nl} layers takes it: pcbcraft layers BOARD {nl} --hdi {} writes one for it, to agree with the fab", m.name, if spec.is_empty() { "1+N+1" } else { spec }),
        }
    };
    // Buried holes alone need no laser and take the build-up the board has.
    let no_laser = || -> String {
        match (&stack, spec.contains("no-laser")) {
            (Some(st), false) if Structure::parse("no-laser", nl, Some(st), &lim).is_ok() => " - or --hdi no-laser: buried holes only, no laser, on the build-up as it is".into(),
            _ => String::new(),
        }
    };
    let s = match &stack {
        Some(st) => Structure::parse(spec, nl, Some(st), &lim).map_err(|e| format!("--blind: {e}{}{}", fits(), no_laser()))?,
        None => {
            let (st, s) = stackups_for(&m, nl, spec).into_iter().next().ok_or_else(|| format!("--blind: {}", Structure::parse(spec, nl, None, &lim).err().unwrap_or_default() + &fits()))?;
            println!("vias       the board names no build-up: {}'s {} {:.1} mm taken (pcbcraft layers BOARD {nl} --stackup {} writes it in)", m.name, st.name, st.nominal, st.name);
            s
        }
    };
    println!("vias       {}", s.describe());
    Ok(s)
}

/// The options of the trials (charges, any angle, the placement asked again while routing, the
/// layers kept even). Each is a setting the engine reads from the environment (PCBCRAFT_GPLACE_…,
/// PCBCRAFT_FREE_…), put there from the option so that a run the daemon makes has it too, and
/// pcbcraft-gpu with it. `place`: the command places (else it routes).
/// `--yards shared|apart`: the rule of the courtyards for this run (a trial, PCB-408), said before
/// the board is read. Shared: courtyards may lie over one another, and no pad or body of a part
/// may stand on the courtyard of another. Apart: as KiCad checks them.
fn yards_option(a: &Args) -> Result<(), String> {
    match a.get("yards") {
        None => Ok(()),
        Some(y @ ("shared" | "apart")) => {
            std::env::set_var("PCBCRAFT_YARDS", y);
            Ok(())
        }
        Some(other) => Err(format!("--yards: shared or apart, not '{other}'")),
    }
}

/// The rule of the courtyards given with `--yards` is kept with the board: the project beside it
/// ignores KiCad's courtyard overlaps (shared) or takes them for errors again (apart), and every
/// command after reads the rule from there.
fn keep_yards(a: &Args, out: &Path) {
    let Some(y) = a.get("yards") else { return };
    let shared = y == "shared";
    let pro = out.with_extension("kicad_pro");
    let rule = if shared { "shared: courtyards may lie over one another, no pad or body of a part on the courtyard of another (a trial)" } else { "apart: no two courtyards overlap, as KiCad checks them" };
    match std::fs::read_to_string(&pro).ok().and_then(|t| kicad::project_with_yards(&t, shared)) {
        Some(t) if std::fs::write(&pro, &t).is_ok() => println!("yards      {rule}; kept in {}, where KiCad's courtyard overlaps are {}", pro.display(), if shared { "ignored" } else { "errors" }),
        _ => println!("yards      {rule}; for this run only, as no project lies beside the board to keep it in: PCBCRAFT_YARDS={y} says it to the commands after"),
    }
}

fn trials(a: &Args, place: bool) -> Result<(), String> {
    yards_option(a)?;
    if place && a.has("yards") && !a.has("gpu") {
        return Err("--yards is for placing on the GPU: give --gpu with it (the processor's placer keeps courtyards apart)".into());
    }
    // So many numbers, none below nothing.
    let numbers = |v: &str, most: usize| {
        let f: Vec<&str> = v.split(',').collect();
        f.len() <= most && f.iter().all(|x| x.trim().parse::<f64>().is_ok_and(|n| n >= 0.0 && n.is_finite())) && f[0].trim().parse::<f64>().is_ok_and(|n| n > 0.0)
    };
    let fluva = a.get("router").is_some_and(|r| route::RouterKind::named(r).is_ok_and(|k| k == route::RouterKind::Free));
    let all: [(&str, &str, usize, &str, bool); 7] = [
        ("charge", "PCBCRAFT_GPLACE_CHARGE", 4, "STRENGTH[,POWER[,REACH[,EDGE]]]", true),
        ("angle", "PCBCRAFT_GPLACE_ANGLE", 3, "DEGREES[,ROUND[,LEAST]]", true),
        ("settle", "PCBCRAFT_GPLACE_ANYTURN", 4, "STEP[,ROUNDS[,ROUND[,MOVES]]]", true),
        ("terrain", "PCBCRAFT_FREE_CHARGE", 5, "WEIGHT[,POWER[,REACH[,EDGE[,DROP]]]]", false),
        ("replace", "PCBCRAFT_FREE_REPLACE", 3, "STAGES[,CANDS[,GENS]]", false),
        ("balance", "PCBCRAFT_FREE_BALANCE", 1, "BETA, one number above 0", false),
        ("any-angle", "PCBCRAFT_FREE_ANGLES", 0, "", false),
    ];
    // Where a trial's option goes: the placer's (`placing`) with place --gpu, and with route where
    // --replace places the parts again; the router's with route --router fluva.
    let goes = |opt: &str, placing: bool| -> Result<(), String> {
        if place {
            if !placing {
                return Err(format!("--{opt} is the router's (route --router fluva): place takes --charge, --net-charge, --angle, --settle and --halo with --gpu"));
            }
            if !a.has("gpu") {
                return Err(format!("--{opt} is for placing on the GPU: give --gpu with it"));
            }
        } else {
            if opt == "settle" {
                return Err("--settle is place --gpu's: route takes --any-angle, --terrain, --balance and --replace with --router fluva".into());
            }
            if !fluva {
                return Err(format!("--{opt} is FLUVA's: give --router fluva with it"));
            }
            if placing && !a.has("replace") {
                return Err(format!("--{opt} says how --replace places the parts again: give --replace with it"));
            }
        }
        Ok(())
    };
    // --net-charge FILE: a factor for each net's charge (gplace::netq). The file is read here once,
    // so that a line that is no net and number is told before any work; the placement reads it again.
    if let Some(f) = a.get("net-charge") {
        goes("net-charge", true)?;
        if !a.has("charge") {
            return Err("--net-charge gives the nets' charges their factors: give --charge with it".into());
        }
        let file = std::path::absolute(f).map_err(|e| format!("--net-charge {f}: {e}"))?;
        pcbcraft::gplace::netq::read(&file).map_err(|e| format!("--net-charge: {e}"))?;
        std::env::set_var(pcbcraft::gplace::netq::ENV, &file);
    }
    // --halo ADD[,FILL]: the room round each part on the GPU, ADD mm more (or less) than the
    // engine's, and the most of the board the parts with it may fill (PCB-421).
    if let Some(v) = a.get("halo") {
        goes("halo", true)?;
        if pcbcraft::gplace::problem::halo_of(v).is_none() {
            return Err(format!("--halo: '{v}' is not ADD[,FILL]: mm more round each part (below nought less), and the most of the board they may fill, above 0 and at most 1 ({} unless given)", pcbcraft::gplace::problem::FILL));
        }
        std::env::set_var("PCBCRAFT_GPLACE_HALO", v);
    }
    if a.has("loose-rows") {
        goes("loose-rows", true)?;
        std::env::set_var(pcbcraft::gplace::rows::ENV, "loose");
    }
    if a.has("loose-zones") {
        goes("loose-zones", true)?;
        std::env::set_var(pcbcraft::gplace::homes::ENV, "loose");
    }
    for (opt, env, most, form, placing) in all {
        let Some(v) = a.get(opt) else { continue };
        goes(opt, placing)?;
        if opt == "charge" && v == "none" {
            std::env::set_var(env, "0");
            continue;
        }
        if opt == "any-angle" {
            std::env::set_var(env, "any");
            continue;
        }
        if !numbers(v, most) || (opt == "replace" && !v.split(',').next().is_some_and(|s| s.trim().parse::<usize>().is_ok_and(|n| (2..=64).contains(&n)))) {
            return Err(format!("--{opt}: '{v}' is not {form}{}", if opt == "replace" { " with 2 to 64 stages" } else { "" }));
        }
        std::env::set_var(env, v);
    }
    Ok(())
}

/// `route --raise-open FILE[,FACTOR]`: the file of the nets' charge factors (gplace::netq) and
/// what an open net's factor is multiplied by, 1.5 unless given. Read before the routing, so that
/// a file with a bad line costs no work.
fn raise_open_of(a: &Args) -> Result<Option<(PathBuf, f32)>, String> {
    use pcbcraft::gplace::netq;
    let Some(v) = a.get("raise-open") else { return Ok(None) };
    let (file, by) = match v.rsplit_once(',') {
        Some((f, n)) => (f, n.trim().parse::<f32>().ok()),
        None => (v, Some(netq::RAISE)),
    };
    let by = by.filter(|by| *by > 1.0 && by.is_finite() && !file.is_empty()).ok_or_else(|| format!("--raise-open {v}: FILE[,FACTOR] with a factor above 1 ({} unless given)", netq::RAISE))?;
    let file = PathBuf::from(file);
    if file.exists() {
        netq::read(&file).map_err(|e| format!("--raise-open: {e}"))?;
    }
    Ok(Some((file, by)))
}

/// After a routing, for the next placement (`place --gpu --charge … --net-charge FILE`): every net
/// the routing left with open links has its charge factor raised in the file, which is made if it
/// is not there; the other nets' lines stay. Nets a plane carries are left aside (their pins are
/// all over the board, and the fill joins them), and so are nets the routing was told to skip.
fn raise_open(file: &Path, by: f32, b: &Board, p: &RouteParams, rep: &drc::Report) -> Result<(), String> {
    use pcbcraft::gplace::netq;
    let zones = b.zone_nets();
    let routed: Vec<usize> = route::nets_to_route(b, p).into_iter().filter(|n| !n.1 && !zones.contains(&n.0)).map(|n| n.0).collect();
    let mut open: Vec<&str> = rep.unconnected.iter().filter(|u| u.1 > 0 && routed.contains(&u.0)).map(|u| b.net_name(u.0)).collect();
    open.sort();
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("--raise-open {}: {e}", file.display())),
    };
    let (text, most) = netq::raised(&text, &open, by).map_err(|e| format!("--raise-open: {}, {e}", file.display()))?;
    std::fs::write(file, &text).map_err(|e| format!("--raise-open {}: {e}", file.display()))?;
    let largest = if text.trim().is_empty() { "it names no net".to_string() } else { format!("the largest factor there is now {most}") };
    println!("raise-open {} net(s) left open have their charge factor raised {by} times in {}; {largest}", open.len(), file.display());
    Ok(())
}

fn route_params(b: &Board, a: &Args) -> Result<RouteParams, String> {
    trials(a, false)?;
    let mut p = RouteParams::default();
    if let Some(v) = a.get("router") {
        p.router = route::RouterKind::named(v)?;
    }
    if let Some(v) = a.num("grid")? {
        p.grid = v;
    }
    if let Some(v) = a.num("max-iter")? {
        p.max_iter = v as usize;
    }
    if let Some(v) = a.num("via-cost")? {
        p.via_cost = v;
    }
    if let Some(v) = a.num("dir-penalty")? {
        p.dir_penalty = v;
    }
    if let Some(v) = a.num("turn-cost")? {
        p.turn_cost = v;
    }
    if let Some(v) = a.num("passes")? {
        p.optimize_passes = v as usize;
    }
    if let Some(v) = a.num("shy")? {
        p.shy = v.max(0.0);
    }
    if let Some(v) = a.num("cut-pour")? {
        p.cut_pour = v.max(0.0);
    }
    if let Some(spec) = a.get("layer-cost") {
        p.layer_cost = vec![1.0; b.layers.len()];
        for part in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (name, f) = part.split_once('=').ok_or_else(|| format!("--layer-cost {part}: LAYER=FACTOR"))?;
            let l = b.layers.iter().position(|x| x == name.trim()).ok_or_else(|| format!("--layer-cost: no copper layer {name}: {}", b.layers.join(" ")))?;
            p.layer_cost[l] = f.trim().parse().ok().filter(|f: &f64| f.is_finite() && *f >= 1.0).ok_or_else(|| format!("--layer-cost {part}: a factor of 1 or more (the others stay at 1)"))?;
        }
    }
    p.centre = !a.has("no-centre");
    p.axial = !a.has("no-axial");
    p.blind = a.has("blind") || a.has("hdi");
    if p.blind {
        p.vias = Some(hdi_of(b, a)?);
    }
    if let Some(v) = a.num("fanout-pitch")? {
        p.fanout_pitch = v;
    }
    match a.get("max-minutes") {
        Some("none" | "off") => p.max_minutes = -1.0,
        Some(_) => p.max_minutes = a.num("max-minutes")?.filter(|m| *m > 0.0).ok_or("--max-minutes: a number of minutes above 0, or none")?,
        None => {}
    }
    // --rescue-seconds none: no limit (stored as a negative number).
    match a.get("rescue-seconds") {
        Some("none" | "off") => p.rescue_seconds = -1.0,
        Some(_) => p.rescue_seconds = a.num("rescue-seconds")?.unwrap_or(0.0).max(0.0),
        None => {}
    }
    if let Some(v) = a.num("jobs")? {
        p.rescue_jobs = v.max(1.0) as usize;
    }
    // --in-pad U1.A3,U1.B4: those balls get a via in the pad (what route --learn found walled in).
    // --in-pad Q11: every pad of the part that can have one (its balls, or the pads in its rows).
    for list in a.all("in-pad") {
        for w in list.split(',').map(str::trim).filter(|w| !w.is_empty()) {
            let names: Vec<String> = match w.split_once('.') {
                Some((r, n)) => {
                    if !b.parts.iter().any(|q| q.refdes == r && q.pads.iter().any(|d| d.name == n)) {
                        return Err(format!("--in-pad {w}: no such pad"));
                    }
                    vec![w.to_string()]
                }
                None => {
                    let Some(qi) = b.parts.iter().position(|q| q.refdes == w) else {
                        return Err(format!("--in-pad {w}: no such part (REF, or REF.PAD as U1.A3)"));
                    };
                    let q = &b.parts[qi];
                    let fit: Vec<String> = (0..q.pads.len()).filter(|&d| pcbcraft::link::fine_in_pad(b, qi, d, p.fanout_pitch)).map(|d| format!("{w}.{}", q.pads[d].name)).collect();
                    if fit.is_empty() {
                        return Err(format!(
                            "--in-pad {w}: none of its pads can have a via in the pad (a part with 8 or more surface pads at a pitch of --fanout-pitch {} mm or less: its balls, or the pads in its rows)",
                            p.fanout_pitch
                        ));
                    }
                    fit
                }
            };
            for n in names {
                if !p.in_pad.contains(&n) {
                    p.in_pad.push(n);
                }
            }
        }
    }
    if let Some(v) = a.get("layers") {
        p.roles = v.split(',').map(|s| LayerRole::parse(s).ok_or_else(|| format!("--layers: unknown role '{s}'"))).collect::<Result<_, _>>()?;
        if a.has("layers-to") && p.roles.len() < b.layers.len() {
            p.roles = route::widened_roles(&p.roles, b.layers.len());
        }
        if p.roles.len() != b.layers.len() {
            return Err(format!("--layers: the board has {} copper layers", b.layers.len()));
        }
    }
    p.auto_planes = !a.has("no-planes");
    p.plane_nets = net_list(b, &a.all("plane"))?;
    p.skip_nets = net_list(b, &a.all("skip"))?;
    Ok(p)
}

/// What the router warns of, the plane nets, and every net that did not get through with the
/// reason why.
fn print_failed(b: &Board, r: &route::Router) {
    for l in pcbcraft::link::failed_lines(b, r) {
        println!("{l}");
    }
}

/// `route --link`: add what joins up the nets named, and touch nothing else.
/// What a `route --link` or `--pair` run came to: whether the board was written, and whether what
/// was written is whole and without faults. A run that would only add copper joined to nothing
/// writes nothing.
struct Linked {
    written: bool,
    good: bool,
}

fn route_link(a: &Args) -> Result<Linked, String> {
    use pcbcraft::link;
    let path = a.board()?;
    // Where it goes is settled before any work is spent.
    let out = a.out(&path)?;
    let (mut b, doc) = kicad::load(&path)?;
    let before = b.clone();
    apply_rules(&mut b, a)?;
    let mut p = route_params(&b, a)?;
    pcbcraft::habits::apply_route(&mut p, &mut b, &habit_options(a, "route"))?;
    if a.has("width") || a.has("gap") {
        p.knee = false;
    }
    let mut ask = link::Ask { nets: link::nets_named(&b, &a.all("link"))?, fence: link::fence(&b, &a.all("avoid"), a.get("on"))?, anew: a.has("anew"), width: a.num("width")?, gap: a.num("gap")?, via: link_via(a)?, ..Default::default() };
    // --clearance is the Default class's: nets of a class of their own keep their class's (PCB-453).
    if let Some(c) = a.num("clearance")? {
        let own: Vec<String> = ask.nets.iter().filter(|&&n| b.class_of(n).name != "Default").map(|&n| format!("{} ({} {})", b.net_name(n), b.class_of(n).name, b.class_of(n).clearance)).collect();
        if !own.is_empty() {
            println!("rules      --clearance {c} is the Default class's: {} of the nets named keep their own class's clearance: {}{}; --gap MM sets it for this run", own.len(), own.iter().take(6).cloned().collect::<Vec<_>>().join(", "), if own.len() > 6 { ", …" } else { "" });
        }
    }
    // "open" leaves alone the nets a zone of theirs is to join: open only while the zone is not
    // poured (GitHub #21). A zone joins them when, poured over its whole outline, it would leave
    // nothing of the net open; a plane that only vias reach is no such zone, and its net is
    // routed. Named by their names they are routed.
    if a.all("link").iter().any(|w| w.split(',').any(|w| w.trim() == "open")) {
        let named: Vec<usize> = link::nets_named(&b, &a.all("link").iter().flat_map(|w| w.split(',')).map(|w| w.trim().to_string()).filter(|w| w != "open" && !w.is_empty()).collect::<Vec<_>>())?;
        let waiting: Vec<usize> = ask.nets.iter().copied().filter(|n| !named.contains(n) && b.zones.iter().any(|z| z.net == *n && z.fills.is_empty())).collect();
        let mut poured = b.clone();
        for z in poured.zones.iter_mut().filter(|z| z.fills.is_empty() && waiting.contains(&z.net)) {
            let nl = b.layers.len();
            z.fills = (0..nl).filter(|l| z.layers & (1 << l) != 0).flat_map(|l| z.polys.iter().map(move |p| (l, p.clone()))).collect();
        }
        let open_then = if waiting.is_empty() { Vec::new() } else { drc::check(&poured).unconnected };
        let unpoured: Vec<usize> = waiting.into_iter().filter(|n| !open_then.iter().any(|(m, k)| m == n && *k > 0)).collect();
        if !unpoured.is_empty() {
            ask.nets.retain(|n| !unpoured.contains(n));
            let names: Vec<String> = unpoured.iter().map(|&n| b.net_name(n).to_string()).collect();
            println!("link       {} left alone: a zone of theirs is not poured and may join them (pcbcraft fill first, or name them to have them routed)", short_list(&names, 6));
        }
    }
    // A pair: its two nets, laid together anew.
    if let Some(v) = a.get("pair") {
        let (x, y) = link::pair_named(&b, v)?;
        (ask.nets, ask.pair) = (vec![x, y], Some((x, y)));
    }
    // The corridors kept with the board hold their strips against a run of other nets, laid
    // or not (PCB-477): a pair or a link laid before them goes round where their bundles go.
    // Those whose bundles join the same two parts as these nets are held too, but let go when
    // the run finds no way round them (PCB-485): `along`, after the fence they leave.
    let mut along: (usize, Vec<String>) = (0, Vec::new());
    if !a.has("corridor") && !a.has("no-corridors") {
        let r = pcbcraft::corridor::reserved(&b, &pcbcraft::corridor::saved(&path)?, &ask.nets);
        for (name, f) in r.held {
            println!("corridor   {name} is kept: its strip is held for its bundle, and these nets go round it (--no-corridors lets them through)");
            ask.fence.extend(f);
        }
        along.0 = ask.fence.len();
        for (name, [x, y], f) in r.along {
            println!("corridor   {name} is kept: its strip is held for its bundle; these nets join {x} and {y} as it does, and go through it if they find no way round");
            ask.fence.extend(f);
            along.1.push(name);
        }
    }
    // A corridor: the new copper of these nets stays in a strip along the path given, and round
    // their own pads (PCB-289); the bundle laid along it here (pcbcraft::corridor::prepare).
    let mut walls: Vec<pcbcraft::board::Keepout> = Vec::new();
    if let Some(spec) = a.get("corridor") {
        use pcbcraft::corridor;
        let on: Vec<String> = a.get("on").map(|on| on.split(',').map(str::to_string).collect()).unwrap_or_default();
        let change_at = match a.get("change-at") {
            Some(at) => {
                let xy: Vec<f64> = at.split(',').map(|w| w.trim().parse::<f64>()).collect::<Result<_, _>>().map_err(|_| format!("--change-at {at}: a point X,Y on the path, mm"))?;
                let [x, y] = xy[..] else { return Err(format!("--change-at {at}: a point X,Y on the path, mm")) };
                Some(pcbcraft::geom::Pt::new(x, y))
            }
            None => None,
        };
        let spec = corridor::Spec::from_parts(&b, corridor::parse(spec)?, a.num("corridor-width")?, &on, change_at)?;
        let laid = corridor::prepare(&b, &mut ask, &spec, &mut |l| println!("{l}"))?;
        walls = laid.walls;
    } else if a.has("corridor-width") {
        return Err("--corridor-width goes with --corridor X1,Y1,X2,Y2,…".into());
    }
    if let Some(on) = a.get("on") {
        for line in link::on_beside_classes(&b, &ask.nets, on)? {
            println!("{line}");
        }
    }
    let rounds = a.num("learn")?.map(|n| n.max(0.0) as usize).unwrap_or(0);
    let start = b.clone();
    let t0 = std::time::Instant::now();
    // The links to pads away from a corridor (ask.away) are told as left by the run itself.
    let mut done = link::run(&mut b, &ask, &p, &|line| println!("{line}"));
    if !along.1.is_empty() && (done.unlaid || done.report.nets.iter().any(|x| x.2 > 0)) {
        println!("corridor   no way round {}: these nets are laid again, through their strips", along.1.join(", "));
        b = start.clone();
        ask.fence.truncate(along.0);
        done = link::run(&mut b, &ask, &p, &|line| println!("{line}"));
    }
    // What --anew took up is the board's no more: a piece laid again just where one lay is this
    // run's to pull tight and to settle (issue #29, PCB-427). The first run's, as the board came:
    // the rounds of learning take up only what a run before them laid.
    let before = pcbcraft::finish::without(&before, &done.taken_up);
    if rounds > 0 {
        done = link_learning(&start, &mut b, &ask, &mut p, rounds, t0.elapsed().as_secs_f64(), done);
    }
    // Nets laid anew that join nothing more are not written (link::not_worth_keeping).
    if let Some(why) = link::not_worth_keeping(&start, &done, &ask) {
        println!("{why}");
        return Ok(Linked { written: false, good: false });
    }
    if !a.has("no-mend") {
        link::mend(&mut b, &start, &mut done, &ask, &p, 60.0f64.max(t0.elapsed().as_secs_f64() * 0.1), &|l| println!("{l}"));
    }
    pcbcraft::finish::finish_run(&mut b, &before, &done, &ask, &walls, &p, &finish_of(a), &|l| println!("{l}"));
    if !a.has("no-mend") {
        link::bridge(&mut b, &start, &ask, &p, 60.0).iter().for_each(|l| println!("{l}"));
    }
    if let Some(l) = link::torn_line(&start, &b) {
        println!("{l}");
    }
    save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
    for &n in &done.reopened {
        println!("  open again {}: joined, then open after the tidy", b.net_name(n));
    }
    // The board as it is written: pulling tight changed its copper and its corners.
    done.check = drc::check(&b);
    print_check(&b, &done.check);
    print_wishes(&b, &doc, a, &ask.nets, &out)?;
    println!("wrote {}", out.display());
    let names: Vec<&str> = ask.nets.iter().map(|&n| b.net_name(n)).collect();
    record(a, &out, &b, &done.check, "route", &format!("link {}", names.join(" ")), route_params_json(&p))?;
    Ok(Linked { written: true, good: done.good() })
}

/// The cores this run may use: those the service gave it, or the machine's.
fn cores() -> usize {
    pcbcraft::service::cores().unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1))
}

/// `route --link … --learn N` (PCB-377): the rounds of `route --learn` for the nets asked. The
/// walled-in balls and row pads of fine-pitch parts at the ends of what is left open get a via in
/// the pad and the nets are linked again from the same start, at most N rounds, while a round
/// lowers the open links; then a via of its own beside each pad still walled in.
fn link_learning(start: &Board, b: &mut Board, ask: &pcbcraft::link::Ask, p: &mut RouteParams, rounds: usize, first_s: f64, mut done: pcbcraft::link::Done) -> pcbcraft::link::Done {
    use pcbcraft::link;
    let new_pads = |b: &Board, chk: &drc::Report, in_pad: &[String], pitch: f64| -> Vec<String> {
        pcbcraft::learn::walled(b, chk)
            .into_iter()
            .filter(|&(q, d)| link::fine_in_pad(b, q, d, pitch))
            .map(|(q, d)| format!("{}.{}", b.parts[q].refdes, b.parts[q].pads[d].name))
            .filter(|w| !in_pad.contains(w))
            .collect()
    };
    let walled = |b: &Board, chk: &drc::Report| pcbcraft::learn::walled(b, chk).len();
    let open = done.check.airwires.len();
    let mut new = new_pads(b, &done.check, &p.in_pad, p.fanout_pitch);
    println!("learn      round 1: {open} open link(s), {} walled pad(s), {} pad(s) of fine-pitch parts walled not yet given a via in the pad", walled(b, &done.check), new.len());
    let mut kept = 1;
    for round in 2..=rounds + 1 {
        if new.is_empty() {
            break;
        }
        let mut q = p.clone();
        q.in_pad.extend(new.iter().cloned());
        let mut nb = start.clone();
        let nd = link::run(&mut nb, ask, &q, &|_| {});
        let o = nd.check.airwires.len();
        println!("learn      round {round}: {o} open link(s), {} walled pad(s), {} via(s) in pads by name", walled(&nb, &nd.check), q.in_pad.len());
        if o >= done.check.airwires.len() {
            println!("learn      round {round}: no better than before");
            break;
        }
        new = new_pads(&nb, &nd.check, &q.in_pad, q.fanout_pitch);
        (*b, done, *p, kept) = (nb, nd, q, round);
    }
    println!("learn      round {kept} kept: {} open link(s), {} pad(s) given a via in the pad by name", done.check.airwires.len(), p.in_pad.len());
    if !p.in_pad.is_empty() {
        println!("           the next route gives them again with: --in-pad {}", p.in_pad.join(","));
    }
    // A via of its own beside each pad still walled in, the nets in its way linked again.
    let Some((_, _, gained)) = pcbcraft::learn::beside_walled(b, p, cores(), (first_s * rounds as f64).max(60.0), &|l| println!("{l}")) else { return done };
    if gained > 0 {
        done.check = drc::check(b);
        let left: std::collections::HashMap<usize, usize> = done.check.unconnected.iter().map(|u| (u.0, u.1)).collect();
        for x in done.report.nets.iter_mut() {
            x.2 = left.get(&x.0).copied().unwrap_or(0);
        }
    }
    done
}

/// `route --sense FROM:TO`: Kelvin lines, each from a pad to a pad of its net that touches no
/// other copper of the net on the way (GitHub #21).
fn route_sense(a: &Args) -> Result<bool, String> {
    let path = a.board()?;
    let out = a.out(&path)?;
    let (mut b, doc) = kicad::load(&path)?;
    apply_rules(&mut b, a)?;
    let mut p = route_params(&b, a)?;
    pcbcraft::habits::apply_route(&mut p, &mut b, &habit_options(a, "route"))?;
    let asks = pcbcraft::sense::parse(&a.all("sense"))?;
    let fence = pcbcraft::link::fence(&b, &a.all("avoid"), a.get("on"))?;
    let t0 = std::time::Instant::now();
    let mut laid = 0;
    let mut names = Vec::new();
    for ask in &asks {
        let l = pcbcraft::sense::lay(&mut b, ask, &fence, a.num("width")?, &p);
        laid += l.why.is_none() as usize;
        names.push(format!("{}:{}", ask.from, ask.to));
        for line in pcbcraft::sense::lines(&l) {
            println!("{line}");
        }
    }
    println!("sense      {laid} of {} line(s) laid, {:.1} s; the copper of every other net kept as it was", asks.len(), t0.elapsed().as_secs_f64());
    save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
    let rep = drc::check(&b);
    print_check(&b, &rep);
    println!("wrote {}", out.display());
    record(a, &out, &b, &rep, "route", &format!("sense {}", names.join(" ")), route_params_json(&p))?;
    Ok(laid == asks.len())
}

/// `route --rest`: route what is open, keep everything else.
fn route_rest(a: &Args) -> Result<bool, String> {
    let path = a.board()?;
    let out = a.out(&path)?;
    let (mut b, doc) = kicad::load(&path)?;
    let before = b.clone();
    apply_rules(&mut b, a)?;
    let mut p = route_params(&b, a)?;
    pcbcraft::habits::apply_route(&mut p, &mut b, &habit_options(a, "route"))?;
    let t0 = std::time::Instant::now();
    let raise = raise_open_of(a)?;
    let (nets, router) = pcbcraft::rework::complete(&mut b, &p, &mut |_, _| true);
    println!("route      {} net(s) with something open routed again, the rest kept, {:.1} s", nets.len(), t0.elapsed().as_secs_f64());
    // The nets taken up whole and laid again came with copper that is the board's no more: a
    // piece laid again where one lay is this run's (issue #29).
    let before = pcbcraft::finish::came_with(&before, &nets.iter().copied().filter(|&n| b.plane_layers(n) == 0).collect::<Vec<_>>());
    if p.axial {
        print_axial(pcbcraft::entries::straighten(&mut b, &nets));
    }
    match &router {
        Some(r) => {
            for l in pcbcraft::link::escape_lines(&p, r) {
                println!("{l}");
            }
            print_failed(&b, r);
        }
        None if !p.in_pad.is_empty() => println!("  named      0 of {} pad(s) named with --in-pad got their via in the pad: nothing is open, so nothing was routed", p.in_pad.len()),
        None => {}
    }
    pcbcraft::finish::tighten_after(&mut b, &before, &finish_of(a), p.router == route::RouterKind::Free, &|l| println!("{l}"));
    for l in router.iter().flat_map(|r| pcbcraft::link::lay_kept(&mut b, &r.in_pad_kept, &p)) {
        println!("{l}");
    }
    save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
    let rep = drc::check(&b);
    print_check(&b, &rep);
    if let Some((file, by)) = &raise {
        raise_open(file, *by, &b, &p, &rep)?;
    }
    print_wishes(&b, &doc, a, &nets, &out)?;
    println!("wrote {}", out.display());
    record(a, &out, &b, &rep, "route", "the rest", route_params_json(&p))?;
    Ok(rep.faults() == 0)
}

/// `pcbcraft corridors BOARD [--remove NAME] [--json]`: the corridors kept with the board (PCB-434).
fn corridors_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json"])?;
    let board = a.board()?;
    let mut list = pcbcraft::corridor::saved(&board)?;
    if let Some(name) = a.get("remove") {
        let n = list.len();
        list.retain(|c| c.name != name);
        if list.len() == n {
            return Err(format!("--remove {name}: no corridor of that name ({})", if list.is_empty() { "none is kept".to_string() } else { list.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ") }));
        }
        pcbcraft::corridor::save(&board, &list)?;
        println!("corridor   {name} let go: a whole routing lays its nets with the rest");
    }
    if a.has("json") {
        println!("{}", Json::Arr(list.iter().map(|c| Json::obj(vec![("name", c.name.as_str().into()), ("args", Json::Arr(c.args.iter().map(|w| w.as_str().into()).collect()))])).collect()).pretty());
        return Ok(true);
    }
    if list.is_empty() {
        println!("corridors  none kept: pcbcraft route BOARD --link NETS --corridor X1,Y1,X2,Y2,… --name NAME keeps one");
    }
    for c in &list {
        println!("corridor   {}: pcbcraft route BOARD {}", c.name, c.args.join(" "));
    }
    Ok(true)
}

/// The words of route that stand alone.
const ROUTE_FLAGS: &[&str] = &["no-planes", "quiet", "rest", "no-centre", "no-axial", "no-habits", "blind", "anew", "no-tighten", "any-angle", "no-corridors", "no-beside", "one-way", "no-heat-vias", "no-thin", "no-mend"];

/// The words of a run to keep with a corridor: all but the board, where it is written and the
/// corridor's own name.
fn corridor_words(argv: &[String], a: &Args) -> Vec<String> {
    let board = a.pos.first().cloned().unwrap_or_default();
    let mut out = Vec::new();
    let mut skip_board = true;
    let mut i = 0;
    while i < argv.len() {
        let w = &argv[i];
        if matches!(w.as_str(), "-o" | "--name" | "-m" | "--record") {
            i += 2;
            continue;
        }
        if skip_board && *w == board {
            skip_board = false;
            i += 1;
            continue;
        }
        out.push(w.clone());
        i += 1;
    }
    out
}

fn route_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, ROUTE_FLAGS)?;
    note_rules(&a.board()?);
    if a.has("raise-open") && ["sense", "link", "pair"].into_iter().any(|o| a.has(o)) {
        return Err("--raise-open goes with a whole routing or with --rest: --link, --pair and --sense lay what they are told and leave the rest".into());
    }
    if a.has("grow") && ["sense", "link", "pair", "rest"].into_iter().any(|o| a.has(o)) {
        return Err("--grow goes with a whole routing: the parts move and all is routed again".into());
    }
    if a.has("layers-to") && ["sense", "link", "pair", "rest"].into_iter().any(|o| a.has(o)) {
        return Err("--layers-to goes with a whole routing: with more layers all is routed again".into());
    }
    if a.has("sense") {
        return route_sense(&a);
    }
    if a.get("name").is_some() && !a.has("corridor") {
        return Err("--name keeps a corridor with the project: it goes with --link NETS --corridor X1,Y1,X2,Y2,…".into());
    }
    if a.has("link") || a.has("pair") {
        let done = route_link(&a)?;
        let ok = done.good;
        // A corridor named is kept: a whole routing of the board lays it again first. One that
        // was not laid is not kept: it would hold its strip against other runs and be tried
        // again by every whole routing.
        if let (Some(name), true, false) = (a.get("name"), a.has("corridor"), done.written) {
            println!("corridor   {name} not kept: it was not laid. Lead the path another way and name it again");
        } else if let (Some(name), true) = (a.get("name"), a.has("corridor")) {
            // With the board written: the one routed again later.
            let board = a.out(&a.board()?)?;
            let had = pcbcraft::corridor::keep(&board, pcbcraft::corridor::Saved::new(name.to_string(), corridor_words(argv, &a)))?;
            println!(
                "corridor   {name} {} in {}: pcbcraft route {} lays it first, before the rest (--no-corridors leaves it out; pcbcraft corridors BOARD lists them)",
                if had { "kept anew" } else { "kept" },
                pcbcraft::corridor::saved_file(&board).display(),
                board.display()
            );
        }
        return Ok(ok);
    }
    if a.has("rest") {
        return route_rest(&a);
    }
    let board_path = a.board()?;
    let out = a.out(&board_path)?;
    // The corridors kept with the board are laid first, in memory, each as it was laid when named,
    // with this routing's settings, and held while the rest is routed round them (PCB-434).
    let kept = if a.has("no-corridors") { Vec::new() } else { pcbcraft::corridor::saved(&board_path)? };
    let (b, doc) = kicad::load(&board_path)?;
    let raise = raise_open_of(&a)?;
    let t0 = std::time::Instant::now();
    let grow = a.num("grow")?.filter(|g| *g > 0.0);
    if grow.is_some() && !kept.is_empty() {
        return Err("--grow moves parts, and the corridors kept with the board (pcbcraft corridors BOARD) run where they stood: --no-corridors leaves those out".into());
    }
    let layers_to = match a.num("layers-to")? {
        Some(n) if n < 2.0 || n > 16.0 || n % 2.0 != 0.0 => return Err("--layers-to: an even number of copper layers from 2 to 16".into()),
        n => n.map(|n| n as usize).filter(|n| *n > b.layers.len()),
    };
    if layers_to.is_some() && !kept.is_empty() {
        return Err("--layers-to routes on other layers, and the corridors kept with the board (pcbcraft corridors BOARD) were led on those it has: --no-corridors leaves those out".into());
    }
    let mut run = RouteRun { a: &a, path: &board_path, kept: &kept, rec: Recorder::new(a.get("record"), &b)?, t0, minutes: 0.0, last: 0.0, roles: Vec::new() };
    let first = run.best(b.clone())?;
    let (routed, doc, grown) = match grow {
        Some(most) => run.grow(b, doc, first, most)?,
        None => (first, doc, None),
    };
    let (Routed { b, r, p }, doc, added) = match layers_to {
        Some(most) => run.add_layers(doc, routed, most)?,
        None => (routed, doc, None),
    };
    save_over(&b, &doc, &board_path, &out, &kicad::SaveOptions::default())?;
    if added.is_some() {
        refit_impedance(&out, &a)?;
    }
    let rep = drc::check(&b);
    print_check(&b, &rep);
    // What would get the links left open routed, kind by kind (GitHub #33).
    for l in pcbcraft::cure::lines(&b, &pcbcraft::cure::cures(&b, &rep), &p, &out.display().to_string()) {
        println!("{l}");
    }
    if let Some((file, by)) = &raise {
        raise_open(file, *by, &b, &p, &rep)?;
    }
    if let Some(f) = a.get("svg") {
        std::fs::write(f, svg::render(&b, &rep.airwires)).map_err(|e| format!("{f}: {e}"))?;
    }
    println!("wrote {}", out.display());
    let paid: Vec<String> = grown.iter().map(|g| format!("{:+.0} % area", 100.0 * g.area())).chain(added.iter().map(|g| format!("{} -> {} copper layers", g.from, g.to))).collect();
    if !paid.is_empty() {
        println!("cost       {}: the price is the fab's to tell, pcbcraft quote {} gives the figures its form asks for", paid.join(", "), out.display());
    }
    let mut m = project::characterize(&b, &rep);
    m.set("seconds", ((t0.elapsed().as_secs_f64() * 10.0).round() / 10.0).into());
    m.set("rounds", r.stats.iter().filter(|s| s.stage == "negotiate").count().into());
    m.set("escapes", r.fans_used.into());
    m.set("in_pad", r.in_pad.into());
    m.set("walled_links", r.walled.iter().map(|w| w.1).sum::<usize>().into());
    if let Some(g) = &grown {
        m.set("grown", ((g.area() * 1000.0).round() / 10.0).into());
    }
    if let Some(g) = &added {
        m.set("layers_added", (g.to - g.from).into());
    }
    if a.has("o") {
        // No restore point for a board written elsewhere, but the service keeps the figures.
        pcbcraft::service::note_result("route", &route_params_json(&p), &m);
    } else {
        let reasons: Vec<String> = grown.iter().map(Grown::note).chain(added.iter().map(Added::note)).collect();
        if !reasons.is_empty() {
            let mut notes = pcbcraft::notes::Notes::read(&out)?;
            for n in &reasons {
                notes.add("decision", Vec::new(), &pcbcraft::notes::default_by(&out), n, &out);
            }
            notes.save()?;
        }
        save_point(&out, "route", a.get("m").unwrap_or(""), route_params_json(&p), m)?;
    }
    Ok(rep.faults() == 0)
}

/// A board routed: with its router, and the settings it was routed with.
struct Routed {
    b: Board,
    r: route::Router,
    p: RouteParams,
}

/// What the board was grown for and by how much (`route --grow`).
struct Grown {
    from: pcbcraft::geom::Aabb,
    to: pcbcraft::geom::Aabb,
    /// Links open that found no way through, before and after, and the nets of those before.
    open: (usize, usize),
    nets: Vec<String>,
}

impl Grown {
    fn area(&self) -> f64 {
        self.to.area() / self.from.area() - 1.0
    }

    fn note(&self) -> String {
        format!(
            "Board grown from {:.1} x {:.1} mm to {:.1} x {:.1} mm ({:+.0} % area) by route --grow: at the first size {} link(s) were left open ({}), now {}. To come back to that size: more signal layers, smaller parts or another placement.",
            self.from.w(),
            self.from.h(),
            self.to.w(),
            self.to.h(),
            100.0 * self.area(),
            self.open.0,
            short_list(&self.nets, 8),
            self.open.1
        )
    }
}

/// The copper layers a board was given and what for (`route --layers-to`).
struct Added {
    from: usize,
    to: usize,
    open: (usize, usize),
    nets: Vec<String>,
}

impl Added {
    fn note(&self) -> String {
        format!(
            "Board taken from {} to {} copper layers by route --layers-to: with {} layers {} link(s) were left open ({}), now {}. The layers added carry tracks in any direction and no plane; where the return current of fast nets matters, look at which plane each signal layer has beside it. To come back to {} layers: a larger board, smaller parts or another placement.",
            self.from,
            self.to,
            self.from,
            self.open.0,
            short_list(&self.nets, 8),
            self.open.1,
            self.from
        )
    }
}

/// Open links and faults together, and the open links of them: what one routing is held against
/// another by.
fn undone(rep: &drc::Report) -> (usize, usize) {
    (rep.missing_links() + rep.faults(), rep.missing_links())
}

/// The board of `doc` with `n` copper layers, more than it has: the fab's build-up at the board's
/// thickness, and the classes held to an impedance at the widths that build-up asks for.
fn with_layers(doc: &kicad::Doc, path: &Path, n: usize, a: &Args) -> Result<(Board, kicad::Doc), String> {
    let mut doc = doc.clone();
    let thick = pcbcraft::enclosure::board_thickness(&doc);
    for l in pcbcraft::maker::set_copper_layers(&mut doc, n)?.lines() {
        println!("zones      {l}");
    }
    if let Some(m) = maker_of(a)? {
        let usual = m.stackup(n);
        let as_thick = |s: &&pcbcraft::maker::Stackup| (s.nominal - thick).abs() < 1e-6;
        match usual.clone().filter(|s| as_thick(&s)).or_else(|| m.stackups(n).into_iter().find(as_thick).cloned()).or(usual) {
            Some(st) => {
                pcbcraft::maker::set_stackup(&mut doc, &st)?;
                println!("stackup    {} {} ({:.2} mm)", m.name, st.name, st.thickness());
            }
            None => println!("  fab        {} has no build-up for {n} layers in its profile", m.name),
        }
    }
    let (b, doc) = kicad::reparse(&doc, path)?;
    let text = |ext: &str| std::fs::read_to_string(path.with_extension(ext)).ok();
    let (Some(pro), Some(dru)) = (text("kicad_pro"), text("kicad_dru")) else { return Ok((b, doc)) };
    match refitted(&b, &doc, a, &pro, &dru)? {
        Some((pro, dru)) => kicad::reparse_with(&doc, Some(&pro), Some(&dru)),
        None => Ok((b, doc)),
    }
}

/// The routings of one `route`.
struct RouteRun<'a> {
    a: &'a Args,
    path: &'a Path,
    kept: &'a [pcbcraft::corridor::Saved],
    rec: Recorder,
    t0: std::time::Instant,
    /// The time the whole run has, as `RouteParams::max_minutes` has it, and what the last routing
    /// of it took, s.
    minutes: f64,
    last: f64,
    /// The directions of the layers the board came with, once it is given more.
    roles: Vec<LayerRole>,
}

impl RouteRun<'_> {
    /// The board a little larger each time, as long as links that found no way through become
    /// fewer for it, up to `most` percent more area. What is returned is the smallest board with
    /// the fewest open links and faults, and its document.
    fn grow(&mut self, start: Board, doc: kicad::Doc, first: Routed, most: f64) -> Result<(Routed, kicad::Doc, Option<Grown>), String> {
        use pcbcraft::grow;
        if let Some(why) = grow::fixed(&start, &doc) {
            println!("grow       not grown: {why}");
            return Ok((first, doc, None));
        }
        let left = |b: &Board| {
            let rep = drc::check(b);
            let cures = pcbcraft::cure::cures(b, &rep);
            let (all, open) = cures.beside_fill(undone(&rep));
            let links = grow::helped(b, &cures.room_links);
            (all, open, links, rep)
        };
        let (mut score, open, mut links, rep) = left(&first.b);
        let from = start.bbox();
        let nets: Vec<String> = rep.unconnected.iter().map(|u| start.net_name(u.0).to_string()).collect();
        let mut best = (first, doc.clone(), from, open);
        let (mut b, mut doc) = (start, doc);
        let mut idle = 0;
        while !links.is_empty() && idle < grow::PATIENCE {
            let Some(by) = grow::step(&b.bbox(), from.area() * (1.0 + most / 100.0)) else {
                println!("grow       no larger: {most:.0} % more area was the most allowed");
                break;
            };
            if self.no_time() {
                println!("grow       no larger: the time left is less than the last routing took (--max-minutes)");
                break;
            }
            let cuts = grow::cuts(&b, &links, by);
            if cuts.is_empty() {
                println!("grow       no larger: no straight cut goes across the board clear of its notches, holes, curves, keep-outs and the parts at its edge");
                break;
            }
            for c in &cuts {
                grow::cut(&b, &mut doc, c);
            }
            let (larger, grown) = kicad::reparse(&doc, self.path)?;
            if !grow::whole(&b, &larger) {
                println!("grow       no larger: a side of the outline is drawn in a footprint and does not grow");
                break;
            }
            (b, doc) = (larger, grown);
            let to = b.bbox();
            println!(
                "grow       {} link(s) found no way through: {}. The board {:.1} x {:.1} mm -> {:.1} x {:.1} mm, area {:+.0} % in all, routed again",
                links.len(),
                cuts.iter().map(|c| c.words()).collect::<Vec<_>>().join(", "),
                from.w(),
                from.h(),
                to.w(),
                to.h(),
                100.0 * (to.area() / from.area() - 1.0)
            );
            let now = self.best(b.clone())?;
            let (s, open, l, _) = left(&now.b);
            links = l;
            // More board is paid for with links closed, not with a fault less elsewhere.
            if s < score && open < best.3 {
                score = s;
                idle = 0;
                best = (now, doc.clone(), to, open);
            } else {
                idle += 1;
            }
        }
        let (routed, doc, to, now) = best;
        let grown = (to != from).then_some(Grown { from, to, open: (open, now), nets });
        match &grown {
            Some(g) => println!("grown      {:.1} x {:.1} mm -> {:.1} x {:.1} mm, area {:+.0} %: open links {} -> {}", from.w(), from.h(), to.w(), to.h(), 100.0 * g.area(), g.open.0, g.open.1),
            None if idle > 0 => println!("grown      not at all: the larger boards left as much undone, and the first size is kept"),
            None => {}
        }
        Ok((routed, doc, grown))
    }

    /// The board with two more copper layers at a time, up to `most`, as long as links find no way
    /// through for want of room. What is returned is the board with the fewest layers and the
    /// fewest open links and faults, and its document.
    fn add_layers(&mut self, mut doc: kicad::Doc, first: Routed, most: usize) -> Result<(Routed, kicad::Doc, Option<Added>), String> {
        let from = first.b.layers.len();
        self.roles = route::roles_for(&first.b, &first.p);
        let rep = drc::check(&first.b);
        let cures = pcbcraft::cure::cures(&first.b, &rep);
        let (mut score, open) = cures.beside_fill(undone(&rep));
        let mut room = cures.room;
        let nets: Vec<String> = rep.unconnected.iter().map(|u| first.b.net_name(u.0).to_string()).collect();
        let mut best = (first, doc.clone(), open);
        let (mut n, mut idle) = (from, 0);
        while room > 0 && n + 2 <= most && idle < pcbcraft::grow::PATIENCE {
            if self.no_time() {
                println!("layers     no more: the time left is less than the last routing took (--max-minutes)");
                break;
            }
            println!("layers     {room} link(s) found no way through: {n} -> {} copper layers, routed again", n + 2);
            n += 2;
            let (b, wider) = with_layers(&doc, self.path, n, self.a)?;
            doc = wider;
            let now = self.best(b)?;
            let rep = drc::check(&now.b);
            let cures = pcbcraft::cure::cures(&now.b, &rep);
            let (s, open) = cures.beside_fill(undone(&rep));
            room = cures.room;
            // Layers are paid for with links closed, not with a fault less elsewhere.
            if s < score && open < best.2 {
                score = s;
                idle = 0;
                best = (now, doc.clone(), open);
            } else {
                idle += 1;
            }
        }
        let (routed, doc, now) = best;
        let to = routed.b.layers.len();
        let added = (to != from).then_some(Added { from, to, open: (open, now), nets });
        match &added {
            Some(g) => println!("added      {from} -> {to} copper layers: open links {} -> {}", g.open.0, g.open.1),
            None if n > from => println!("added      no layers: as much was left undone with them, and the board keeps its {from}"),
            None => {}
        }
        Ok((routed, doc, added))
    }

    /// The board routed, and where links are left open routed once more from its start without the
    /// straight pieces out of the pads, which stand in the way of the pads beside them where those
    /// want another way out (PCB-540): the one with less undone. The second only where what is left
    /// of the run's time is no less than what the first took.
    fn best(&mut self, b: Board) -> Result<Routed, String> {
        let t0 = std::time::Instant::now();
        let r = self.better_of_two(b);
        self.last = t0.elapsed().as_secs_f64();
        r
    }

    fn no_time(&self) -> bool {
        route::no_time_for(self.minutes, self.t0.elapsed().as_secs_f64(), self.last)
    }

    fn better_of_two(&mut self, b: Board) -> Result<Routed, String> {
        let t0 = std::time::Instant::now();
        let first = self.whole(b.clone(), true, None)?;
        let was = undone(&drc::check(&first.b));
        let took = t0.elapsed().as_secs_f64();
        let left = route::minutes_left(first.p.max_minutes, took) * 60.0;
        let once = self.a.has("one-way") || self.a.num("learn")?.is_some_and(|n| n >= 1.0);
        if was.1 == 0 || once || !first.p.axial || first.p.router == route::RouterKind::Free || (left > 0.0 && left < took) {
            return Ok(first);
        }
        // Where the default class may lie thinner, that is the other way: it closes more, and the
        // copper is wide again after it wherever there is room (PCB-219).
        if let Some(w) = self.thin_width(&b)? {
            println!("thin       {} link(s) open: the board once more with the default class at {w} mm, then widened to its {} mm where that keeps clear (--no-thin leaves it out)", was.1, b.rules.track_width);
            let second = self.whole(b.clone(), true, Some(w))?;
            let now = undone(&drc::check(&second.b));
            let spent = t0.elapsed().as_secs_f64();
            println!("thin       open {} → {}, {:.1} s: {}", was.1, now.1, spent - took, if now < was { "taken" } else { "the first is kept" });
            let left = route::minutes_left(first.p.max_minutes, spent) * 60.0;
            let thinner = now < was;
            let (best, was) = if thinner { (second, now) } else { (first, was) };
            // What closed links thin seldom closes more without the pieces too (4 of 18 boards),
            // and that takes as long again: the third try is for the board the thin one left as it was.
            if thinner || was.1 == 0 || (left > 0.0 && left < spent - took) {
                return Ok(best);
            }
            return self.other_way(b, best, was, Some(w));
        }
        self.other_way(b, first, was, None)
    }

    /// The board once more without the straight pieces out of the pads; `best`, which left `was`
    /// undone, where that is no better.
    fn other_way(&mut self, b: Board, best: Routed, was: (usize, usize), thin: Option<f64>) -> Result<Routed, String> {
        let t0 = std::time::Instant::now();
        println!("other way  {} link(s) open: the board once more without the straight pieces laid out of the pads (--one-way leaves it out)", was.1);
        let second = self.whole(b, false, thin)?;
        let now = undone(&drc::check(&second.b));
        let better = now < was;
        println!("other way  open {} → {}, {:.1} s: {}", was.1, now.1, t0.elapsed().as_secs_f64(), if better { "taken" } else { "the first is kept" });
        Ok(if better { second } else { best })
    }

    /// The width the default class may be routed at to close more, unless the run was told its
    /// width or is to leave it.
    fn thin_width(&self, b: &Board) -> Result<Option<f64>, String> {
        if self.a.has("no-thin") || self.a.has("width") {
            return Ok(None);
        }
        let fab = maker_of(self.a)?.and_then(|m| m.limits(b.layers.len())).map(|l| l.track);
        Ok(pcbcraft::thin::width(b, fab))
    }

    /// One whole routing of the board, with all that is done to the copper after it.
    /// `pieces`: with the straight pieces out of the pads laid first, as --no-axial has its say.
    /// `thin`: the default class routed at this width, and widened when all is laid.
    fn whole(&mut self, mut b: Board, pieces: bool, thin: Option<f64>) -> Result<Routed, String> {
        let a = self.a;
        let (board_path, kept) = (self.path, self.kept);
        let spent = self.t0.elapsed().as_secs_f64();
        apply_rules(&mut b, a)?;
        let thinned = thin.map(|w| pcbcraft::thin::thin(&mut b, w, &pcbcraft::finish::matched_nets(board_path)));
        let mut p = route_params(&b, a)?;
        pcbcraft::habits::apply_route(&mut p, &mut b, &habit_options(a, "route"))?;
        if !self.roles.is_empty() {
            p.roles = route::widened_roles(&self.roles, b.layers.len());
        }
        p.axial &= pieces;
        self.minutes = p.max_minutes;
        if p.max_minutes > 0.0 {
            p.max_minutes = (p.max_minutes - spent / 60.0).max(0.1);
        }
        let held = pcbcraft::corridor::lay_kept_first(&mut b, kept, &p, &pcbcraft::finish::matched_nets(board_path), &|l| println!("{l}"));
        b.drop_copper();
        // What the board keeps of the copper it came with: the locked. A board that was routed
        // before comes with that routing in it, and a piece laid again just where one lay then is
        // this run's all the same: taken for the board's own it was held while the rest was pulled
        // tight, and neither settled nor named when it ended in nothing (issue #29).
        let before = b.clone();
        print_info(&b);
        print_maker(&b, a)?;
        for n in make_up_notes(&b, board_path) {
            println!("  note       {n}");
        }
        let quiet = a.has("quiet");
        let t0 = std::time::Instant::now();
        let rounds = a.num("learn")?.map(|n| n.max(0.0) as usize).unwrap_or(0);
        let r = if rounds == 0 {
            let mut r = route_whole(&mut b, &p, &mut self.rec, quiet);
            if !a.has("no-beside") {
                free_walled(&mut b, &mut r, &p, t0.elapsed().as_secs_f64());
            }
            r
        } else {
            let (nb, r) = route_learning(&b, &mut p, &mut self.rec, rounds)?;
            b = nb;
            r
        };
        let roles: Vec<&str> = r.roles.iter().map(|x| x.name()).collect();
        let free = r.kind() == route::RouterKind::Free;
        if free {
            // No grid to tell of, and no maps: the layers it may lay tracks on, and the planes.
            let planes = r.roles.iter().filter(|x| **x == LayerRole::Plane).count();
            println!("route      FLUVA, no grid: {} of {} layers for tracks, {} nets, {:.1} s", r.nl - planes, r.nl, r.net_count(), t0.elapsed().as_secs_f64());
        } else {
            println!(
                "route      grid {} mm ({} x {} x {}), layers {}, {} nets, {:.1} s",
                p.grid,
                r.nx,
                r.ny,
                r.nl,
                roles.join(","),
                r.net_count(),
                t0.elapsed().as_secs_f64()
            );
        }
        print_memory(if free { None } else { Some(&r) });
        if r.rescue_side.0 > 1 {
            let (n, side, tried) = r.rescue_side;
            println!("rescue     {tried} open net(s) tried, first on {n} cores side by side: {side} gained nothing there and were not tried again");
        }
        print_failed(&b, &r);
        // The tidying after it within what is left of the run's time, a twentieth of it at the least.
        let finish = || {
            let left = route::minutes_left(p.max_minutes, t0.elapsed().as_secs_f64());
            pcbcraft::finish::Finish { until: (left > 0.0).then(|| std::time::Instant::now() + std::time::Duration::from_secs_f64(left * 60.0)), ..finish_of(a) }
        };
        pcbcraft::finish::tighten_after(&mut b, &before, &finish(), p.router == route::RouterKind::Free, &|l| println!("{l}"));
        // What the tightening freed: the nets left open, tried once more one by one.
        {
            let t1 = std::time::Instant::now();
            let left = route::minutes_left(p.max_minutes, t0.elapsed().as_secs_f64()) * 60.0;
            let seconds = 60.0f64.max(t0.elapsed().as_secs_f64() * 0.1);
            let late = pcbcraft::link::late(&mut b, &p, if left > 0.0 { seconds.min(left) } else { seconds });
            if !late.is_empty() {
                let names: Vec<String> = late.iter().map(|&n| b.net_name(n).to_string()).collect();
                println!("late       {} net(s) joined once the copper was pulled tight, each on its own with the rest kept: {}, {:.1} s", late.len(), short_list(&names, 8), t1.elapsed().as_secs_f64());
                pcbcraft::finish::tighten_after(&mut b, &before, &finish(), p.router == route::RouterKind::Free, &|l| println!("{l}"));
            }
        }
        if !a.has("no-mend") {
            let left = route::minutes_left(p.max_minutes, t0.elapsed().as_secs_f64()) * 60.0;
            let seconds = 60.0f64.max(t0.elapsed().as_secs_f64() * 0.1);
            pcbcraft::link::mend_whole(&mut b, &before, &p, if left > 0.0 { seconds.min(left) } else { seconds }, &|l| println!("{l}"));
        }
        for l in pcbcraft::link::lay_kept(&mut b, &r.in_pad_kept, &p) {
            println!("{l}");
        }
        if !a.has("no-heat-vias") {
            let laid = pcbcraft::heat::lay(&mut b, &p);
            if !laid.is_empty() {
                let each: Vec<String> = laid.iter().map(|(w, n)| format!("{w} {n}")).collect();
                println!("heat       vias down from the heat pads of chips to the copper of their net: {} (--no-heat-vias leaves them out)", short_list(&each, 8));
            }
        }
        if let Some(was) = thinned {
            let r = pcbcraft::thin::grow_back(&mut b, was);
            println!("widened    {:.1} mm of track to its class's width, {:.1} mm part of the way, {:.1} mm left thin for want of room", r.full_mm, r.wider_mm, r.kept_mm);
        }
        if !a.has("no-mend") {
            let left = route::minutes_left(p.max_minutes, t0.elapsed().as_secs_f64()) * 60.0;
            pcbcraft::link::bridge(&mut b, &before, &Default::default(), &p, if left > 0.0 { left.min(60.0) } else { 60.0 }).iter().for_each(|l| println!("{l}"));
        }
        if let Some(l) = pcbcraft::link::torn_line(&before, &b) {
            println!("{l}");
        }
        b.release(&held);
        Ok(Routed { b, r, p })
    }
}

/// After a whole routing that left nets open: a via beside each pad walled in, the nets in its way
/// routed again (PCB-537). For a minute, or a tenth of what the routing took if that is more, within
/// what is left of the run's time. Kept only where fewer links are open for it.
fn free_walled(b: &mut Board, r: &mut route::Router, p: &RouteParams, took: f64) {
    if r.failed().is_empty() {
        return;
    }
    let left = route::minutes_left(p.max_minutes, took) * 60.0;
    let seconds = 60.0f64.max(took * 0.1);
    let was = b.clone();
    let t0 = std::time::Instant::now();
    let Some((first, now, _)) = pcbcraft::learn::beside_walled(b, p, cores(), if left > 0.0 { seconds.min(left) } else { seconds }, &|_| {}) else { return };
    if now.value() >= first.value() {
        *b = was;
        return;
    }
    println!("beside     a via beside walled pads, the nets in their way routed again: open {} → {}, {:.1} s (--no-beside leaves it out)", first.open, now.open, t0.elapsed().as_secs_f64());
    let open: std::collections::HashMap<usize, usize> = drc::check(b).unconnected.iter().map(|u| (u.0, u.1)).collect();
    r.settle_open(&open);
}

/// One whole routing of a board with its copper taken up: straight pieces out of the pads first,
/// the router, the tidying after it. What it does is told as it goes.
fn route_whole(b: &mut Board, p: &RouteParams, rec: &mut Recorder, quiet: bool) -> route::Router {
    let t0 = std::time::Instant::now();
    // Every surface pad gets its straight piece out first, where it fits, and the router meets it
    // there. Nets that stay open lose their pieces and are routed again freely.
    let axial_first = p.axial;
    let stub_keys: Vec<(i64, i64, usize)> = if axial_first {
        let planes = b.zones.iter().map(|z| z.net).collect::<Vec<_>>();
        let st = pcbcraft::entries::stubs(b, &planes, 0.3);
        println!("  stubs      {} pads given a straight piece out before routing", st.len());
        let keys = st.iter().map(|t| ((t.b.x * 1e4).round() as i64, (t.b.y * 1e4).round() as i64, t.net)).collect();
        b.tracks.extend(st);
        keys
    } else {
        Vec::new()
    };
    // The free router takes up itself the pieces no path of it met, and routes their pads again
    // in its own passes: it is told which they are.
    let free = p.router == route::RouterKind::Free;
    let fp;
    let p = if free && axial_first {
        fp = RouteParams { stub_ends: stub_keys.clone(), ..p.clone() };
        &fp
    } else {
        p
    };
    let r = route::route(b, p, &mut |r, st| {
        rec.event(|| pcbcraft::scene::route_event(r, st));
        // The rescue tells how far it is every half minute, quiet or not: it can take long.
        if st.stage == "rescuing" {
            println!("  rescuing  {:>2}: {} of {} open net(s) tried, {} got through, open {}, {:.0} s", st.iter, st.conflict_nets, st.conflict_cells, st.rerouted, st.missing, st.ms as f64 / 1000.0);
        } else if !quiet {
            println!(
                "  {:<9} {:>2}: rerouted {:>4}, overlaps {:>5} in {:>3} nets, open {:>3}, {:>8.1} mm, {:>4} vias, {} ms",
                st.stage, st.iter, st.rerouted, st.conflict_cells, st.conflict_nets, st.missing, st.length, st.vias, st.ms
            );
        }
        true
    });
    for l in pcbcraft::link::escape_lines(p, &r) {
        println!("{l}");
    }
    let blind = b.vias.iter().filter(|v| !v.through(b.layers.len())).count();
    if blind > 0 {
        let nl = b.layers.len();
        let laser = b.vias.iter().filter(|v| v.laser()).count();
        let mut stacks: std::collections::HashMap<(i64, i64), usize> = std::collections::HashMap::new();
        for v in b.vias.iter().filter(|v| !v.through(nl)) {
            *stacks.entry(((v.pos.x * 1e4).round() as i64, (v.pos.y * 1e4).round() as i64)).or_default() += 1;
        }
        let stacked = stacks.values().filter(|&&n| n > 1).count();
        println!("  blind      {blind} of {} holes blind or buried: {laser} laser, {} buried; {stacked} place(s) with holes stacked", b.vias.len(), blind - laser);
    }
    if r.centred.moved > 0 {
        println!("  centred    {} stretches of track slid to the middle between what they pass, the farthest by {:.2} mm", r.centred.moved, r.centred.farthest);
    }
    if r.centred.undone {
        println!("  centred    nothing: the board checked worse with its tracks in the middle, and they were put back");
    }
    if axial_first && free {
        let is_stub = |t: &pcbcraft::board::Track| stub_keys.contains(&((t.b.x * 1e4).round() as i64, (t.b.y * 1e4).round() as i64, t.net));
        let left = b.tracks.iter().filter(|t| t.locked && is_stub(t)).count();
        for t in b.tracks.iter_mut().filter(|t| t.locked && is_stub(t)) {
            t.locked = false;
        }
        if left < stub_keys.len() {
            println!("  stubs      {} piece(s) no path met taken up, their pads routed again", stub_keys.len() - left);
        }
    }
    if axial_first && !free {
        let is_stub = |t: &pcbcraft::board::Track| stub_keys.contains(&((t.b.x * 1e4).round() as i64, (t.b.y * 1e4).round() as i64, t.net));
        let open: Vec<usize> = drc::check(b).unconnected.iter().map(|u| u.0).collect();
        // The board as the router left it, its pieces no longer held: what a net routed again
        // without its pieces is measured against.
        let mut routed = b.clone();
        for t in routed.tracks.iter_mut().filter(|t| t.locked && is_stub(t)) {
            t.locked = false;
        }
        let dropped = b.tracks.iter().filter(|t| t.locked && is_stub(t) && open.contains(&t.net)).count();
        b.tracks.retain(|t| !(t.locked && is_stub(t) && open.contains(&t.net)));
        for t in b.tracks.iter_mut().filter(|t| t.locked && is_stub(t)) {
            t.locked = false;
        }
        if !open.is_empty() {
            // Within the time of the whole routing, not with as much again.
            let p = &RouteParams { max_minutes: route::minutes_left(p.max_minutes, t0.elapsed().as_secs_f64()), ..p.clone() };
            let (again, _) = pcbcraft::rework::link(b, &open, &[], p, &mut |_, _| true);
            println!("  stubs      {} net(s) open with their pieces: {dropped} piece(s) taken up and the nets routed again, {} still open", open.len(), again.nets.iter().filter(|x| x.2 > 0).count());
            // What was routed to a piece now taken up leads nowhere (GitHub #15).
            let tidy = drc::drop_dangling(b, &open);
            if tidy > 0 {
                println!("  stubs      {tidy} track(s) that led to a piece taken up");
            }
            let back = keep_the_better(b, &routed, &open);
            if back > 0 {
                println!("  stubs      {back} net(s) came out worse without their pieces and have the copper they were routed with again");
            }
        }
    }
    // The free router's entries are its own and judged as laid; straightening them again would
    // lay copper the queries never saw (design.md §5, §7).
    if p.axial && p.router != route::RouterKind::Free {
        let all: Vec<usize> = (1..b.nets.len()).collect();
        print_axial(pcbcraft::entries::straighten(b, &all));
    }
    // A piece laid twice is laid once: straightening an entry may lay it again where the piece
    // out of the pad already lies (GitHub #22).
    let twins = drop_twins(b);
    if twins > 0 {
        println!("  twins      {twins} piece(s) laid twice, laid once");
    }
    if axial_first {
        let is_stub = |t: &pcbcraft::board::Track| stub_keys.contains(&((t.b.x * 1e4).round() as i64, (t.b.y * 1e4).round() as i64, t.net));
        // A piece that the routing did not meet ends in nothing: it goes, on any net (GitHub #15).
        // Looked at after the entries are straightened, which may leave a piece unmet (#22).
        let ends: Vec<pcbcraft::geom::Pt> = drc::check(b).violations.iter().filter(|v| v.kind == "dangling").map(|v| v.at).collect();
        let near = |p: pcbcraft::geom::Pt| ends.iter().any(|e| e.dist(p) < 0.05);
        let before = b.tracks.len();
        let was = if ends.is_empty() { Default::default() } else { open_by_net(b) };
        let mut gone = Vec::new();
        b.tracks.retain(|t| {
            let go = is_stub(t) && (near(t.b) || near(t.a));
            if go {
                gone.push(t.clone());
            }
            !go
        });
        // A dangling end beside a piece is not always the piece's own: another track of the net
        // may end there (a twin taken away), with the route going on through the piece. A net the
        // taking opened has its pieces back.
        if !gone.is_empty() {
            let now = open_by_net(b);
            let worse: Vec<usize> = now.iter().filter(|(n, k)| **k > was.get(*n).copied().unwrap_or(0)).map(|(n, _)| *n).collect();
            b.tracks.extend(gone.into_iter().filter(|t| worse.contains(&t.net)));
        }
        if b.tracks.len() < before {
            println!("  stubs      {} piece(s) the routing did not meet taken up", before - b.tracks.len());
        }
    }
    r
}

/// Open links by net, as the check counts them.
fn open_by_net(b: &Board) -> std::collections::HashMap<usize, usize> {
    let mut m = std::collections::HashMap::new();
    for u in drc::check(b).unconnected {
        *m.entry(u.0).or_insert(0usize) += u.1;
    }
    m
}

/// What the run's words ask of the tidying after it.
fn finish_of(a: &Args) -> pcbcraft::finish::Finish {
    pcbcraft::finish::Finish {
        no_tighten: a.has("no-tighten"),
        own_size: a.has("width") || a.has("gap"),
        pair: a.has("pair"),
        matched: a.board().map(|p| pcbcraft::finish::matched_nets(&p)).unwrap_or_default(),
        until: None,
    }
}

/// After `nets` were routed again on `b`, give each that came out with more open links than it had
/// on `before` its copper from there, where that brings no new fault; and if the board as a whole
/// is still worse off, take `before` as it was. How many nets went back.
fn keep_the_better(b: &mut Board, before: &Board, nets: &[usize]) -> usize {
    let was = open_by_net(before);
    let now = open_by_net(b);
    let total = |m: &std::collections::HashMap<usize, usize>| m.values().sum::<usize>();
    let worse: Vec<usize> = nets.iter().copied().filter(|n| now.get(n).copied().unwrap_or(0) > was.get(n).copied().unwrap_or(0)).collect();
    let mut back = 0;
    if !worse.is_empty() {
        let mut c = b.clone();
        c.tracks.retain(|t| !worse.contains(&t.net));
        c.vias.retain(|v| !worse.contains(&v.net));
        c.tracks.extend(before.tracks.iter().filter(|t| worse.contains(&t.net)).cloned());
        c.vias.extend(before.vias.iter().filter(|v| worse.contains(&v.net)).cloned());
        if total(&open_by_net(&c)) < total(&now) && pcbcraft::finish::hard_faults(&c) <= pcbcraft::finish::hard_faults(b) {
            *b = c;
            back = worse.len();
        }
    }
    if total(&open_by_net(b)) > total(&was) && pcbcraft::finish::hard_faults(before) <= pcbcraft::finish::hard_faults(b) {
        let changed = nets.iter().filter(|n| b.tracks.iter().filter(|t| t.net == **n).count() != before.tracks.iter().filter(|t| t.net == **n).count()).count();
        *b = before.clone();
        back = back.max(changed);
    }
    back
}

/// Take away the second of two tracks laid end on end on one layer of one net, unless it is
/// locked. How many went.
fn drop_twins(b: &mut Board) -> usize {
    let key = |t: &pcbcraft::board::Track| {
        let (p, q) = ((t.a.x * 1e4).round() as i64, (t.a.y * 1e4).round() as i64);
        let (r, s) = ((t.b.x * 1e4).round() as i64, (t.b.y * 1e4).round() as i64);
        let (x, y) = if (p, q) <= (r, s) { ((p, q), (r, s)) } else { ((r, s), (p, q)) };
        (t.net, t.layer, x, y)
    };
    let mut seen = std::collections::HashSet::new();
    let before = b.tracks.len();
    // The locked come first, so that the copy that goes is not one.
    let mut order: Vec<usize> = (0..b.tracks.len()).collect();
    order.sort_by_key(|&i| !b.tracks[i].locked);
    let mut keep = vec![false; b.tracks.len()];
    for i in order {
        keep[i] = seen.insert(key(&b.tracks[i])) || b.tracks[i].locked;
    }
    let mut k = keep.into_iter();
    b.tracks.retain(|_| k.next().unwrap());
    before - b.tracks.len()
}

/// `route --learn N` (GitHub #13): route, give the walled-in balls of fine-pitch parts a via in the
/// pad, route again from the same start, and stop when a round no longer lowers the open links or
/// finds no ball to help, at most N rounds after the first. The best round is kept, and its pads
/// stay in the parameters (`--in-pad`) for the restore point.
fn route_learning(start: &Board, p: &mut RouteParams, rec: &mut Recorder, rounds: usize) -> Result<(Board, route::Router), String> {
    struct Round {
        n: usize,
        open: usize,
        board: Board,
        router: route::Router,
        pads: Vec<String>,
    }
    // A round's result: its open links, its walled pads, and the balls among them not yet given a
    // via in the pad.
    let measure = |b: &Board, r: &route::Router, in_pad: &[String], pitch: f64| {
        let chk = drc::check(b);
        let mut walled: Vec<(usize, usize)> = Vec::new();
        for (n, _) in r.failed() {
            for w in pcbcraft::link::walled_pads(b, &chk, n) {
                if !walled.contains(&w) {
                    walled.push(w);
                }
            }
        }
        // Balls of a plane net the plane did not reach (GitHub #17): a via in the pad takes them
        // straight down to it, walled or not.
        let pads = b.abs_pads();
        let mut unreached: Vec<(usize, usize)> = Vec::new();
        for (n, _) in r.failed().into_iter().filter(|&(n, _)| b.zones.iter().any(|z| z.net == n)) {
            for &(e1, e2, _) in chk.airwires.iter().filter(|w| w.2 == n) {
                for end in [e1, e2] {
                    let Some(ap) = pads.iter().find(|ap| ap.net == n && ap.shape.sdf(end) <= 1e-6) else { continue };
                    let w = (ap.part, ap.pad);
                    if !walled.contains(&w) && !unreached.contains(&w) && !b.vias.iter().any(|v| v.net == n && ap.shape.sdf(v.pos) <= 1e-6) {
                        unreached.push(w);
                    }
                }
            }
        }
        let name = |&(q, d): &(usize, usize)| format!("{}.{}", b.parts[q].refdes, b.parts[q].pads[d].name);
        let new: Vec<String> = walled.iter().chain(&unreached).filter(|&&(q, d)| pcbcraft::link::fine_in_pad(b, q, d, pitch)).map(name).filter(|w| !in_pad.contains(w)).collect();
        (chk.airwires.len(), walled.len(), new)
    };
    let cores = cores();
    let mut b = start.clone();
    let t_first = std::time::Instant::now();
    let r = route_whole(&mut b, p, rec, true);
    let first_s = t_first.elapsed().as_secs_f64();
    let (open, walled, mut new) = measure(&b, &r, &p.in_pad, p.fanout_pitch);
    println!("learn      round 1: {open} open link(s), {walled} walled pad(s), {} pad(s) of fine-pitch parts walled or off their plane not yet given a via in the pad, {} via(s) in pads", new.len(), r.in_pad);
    let mut best = Round { n: 1, open, board: b, router: r, pads: p.in_pad.clone() };
    for round in 2..=rounds + 1 {
        if new.is_empty() {
            break;
        }
        // On many cores a round tries more than one way side by side: every walled ball given a
        // via in the pad, only those of the part with the most of them, the first half of them.
        let mut ways: Vec<Vec<String>> = vec![new.clone()];
        if cores >= 2 {
            let part = |w: &String| w.rsplit_once('.').map(|x| x.0.to_string()).unwrap_or_default();
            let mut parts: Vec<String> = new.iter().map(part).collect();
            parts.sort();
            parts.dedup();
            if let Some(most) = parts.iter().max_by_key(|q| new.iter().filter(|w| part(w) == **q).count()) {
                ways.push(new.iter().filter(|w| part(w) == *most).cloned().collect());
            }
        }
        if cores >= 3 && new.len() >= 4 {
            ways.push(new[..new.len() / 2].to_vec());
        }
        ways.dedup();
        let jobs = (cores.saturating_sub(1) / ways.len()).max(1);
        let tries: Vec<(RouteParams, Board, route::Router)> = if ways.len() == 1 {
            let mut q = p.clone();
            q.in_pad.extend(ways[0].iter().cloned());
            let mut b = start.clone();
            let r = route_whole(&mut b, &q, rec, true);
            vec![(q, b, r)]
        } else {
            println!("learn      round {round}: {} ways side by side, the rescue of each on {jobs} core(s)", ways.len());
            std::thread::scope(|s| {
                let handles: Vec<_> = ways
                    .iter()
                    .map(|w| {
                        let mut q = p.clone();
                        q.in_pad.extend(w.iter().cloned());
                        q.rescue_jobs = jobs;
                        s.spawn(move || {
                            let mut b = start.clone();
                            let mut quiet_rec = Recorder(None);
                            let r = route_whole(&mut b, &q, &mut quiet_rec, true);
                            (q, b, r)
                        })
                    })
                    .collect();
                handles.into_iter().filter_map(|h| h.join().ok()).collect()
            })
        };
        // The way with the fewest open links; of equals, the first (the most balls given).
        let mut kept: Option<(usize, usize, Vec<String>, RouteParams, Board, route::Router)> = None;
        for (k, (q, b, r)) in tries.into_iter().enumerate() {
            let (open, walled, new) = measure(&b, &r, &q.in_pad, q.fanout_pitch);
            let way = if ways.len() > 1 { format!(".{}", k + 1) } else { String::new() };
            println!(
                "learn      round {round}{way}: {open} open link(s), {walled} walled pad(s), {} pad(s) of fine-pitch parts walled or off their plane not yet given a via in the pad, {} via(s) in pads",
                new.len(),
                r.in_pad
            );
            if kept.as_ref().is_none_or(|x| open < x.0) {
                kept = Some((open, walled, new, q, b, r));
            }
        }
        let Some((open, _, next, q, b, r)) = kept else { break };
        if open >= best.open {
            println!("learn      round {round}: no better than before");
            break;
        }
        p.in_pad = q.in_pad.clone();
        best = Round { n: round, open, board: b, router: r, pads: q.in_pad };
        new = next;
    }
    let Round { n: round, open, board: mut b, router: mut r, pads } = best;
    p.in_pad = pads;
    println!("learn      round {round} kept: {open} open link(s), {} pad(s) given a via in the pad by name", p.in_pad.len());
    if !p.in_pad.is_empty() {
        println!("           the next route gives them again with: --in-pad {}", p.in_pad.join(","));
    }
    // Then a via of its own beside each pad still walled in, with the nets in its way routed
    // again (GitHub #19). As long as the rounds took, a minute at the least.
    if let Some((_, _, 1..)) = pcbcraft::learn::beside_walled(&mut b, p, cores, (first_s * rounds as f64).max(60.0), &|l| println!("{l}")) {
        let open: std::collections::HashMap<usize, usize> = drc::check(&b).unconnected.iter().map(|u| (u.0, u.1)).collect();
        r.settle_open(&open);
    }
    Ok((b, r))
}

/// One result of a branch: the job that made it, how it measures, and its board once we hold it.
struct Branch {
    job: explore::Job,
    generation: usize,
    metrics: Json,
    board: Option<String>,
    shared: Option<pcbcraft::share::Done>,
}

fn metric(m: &Json, k: &str) -> f64 {
    m.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0)
}

fn branch_line(job: &explore::Job, m: &Json) {
    let n = |k: &str| metric(m, k);
    // Where it was made: another machine by its name, a run of the service by its number.
    let who = m.get("worker").and_then(|w| w.as_str()).map(|w| format!(" [{w}]")).or_else(|| m.get("run").and_then(|r| r.as_f64()).map(|r| format!(" [run #{r:.0}]"))).unwrap_or_default();
    match m.get("error").and_then(|e| e.as_str()) {
        Some(e) => println!("  branch {:>3}: failed: {e}{who}  ({})", job.n, job.label),
        None => println!(
            "  branch {:>3}: {:>3} open, {:>2} errors,{} {:>8.1} mm, {:>4} vias, {:>5.1} s{who}  ({})",
            job.n,
            n("unconnected_links"),
            n("clearance") + n("edge") + n("keepout") + n("via_pad") + n("hole_to_hole"),
            if job.place.is_some() { format!(" {:>2} overlaps,", n("courtyard") - n("courtyard_fixed")) } else { String::new() },
            n("track_mm"),
            n("vias"),
            n("seconds"),
            job.label
        ),
    }
}

/// One branch of an explore as a run of the service of its own (`explore --run-branch SPEC`,
/// left with the daemon by the explore): the board and the job are read from where the explore
/// laid them, the board that comes out stays in the run's folder in the store.
fn explore_branch(spec: &str) -> Result<bool, String> {
    let j = Json::parse(&std::fs::read_to_string(spec).map_err(|e| format!("{spec}: {e}"))?).map_err(|e| format!("{spec}: {e}"))?;
    let board = PathBuf::from(j.get("board").and_then(|b| b.as_str()).ok_or("branch: no board")?);
    pcbcraft::service::note_input(&board);
    let src = std::fs::read_to_string(&board).map_err(|e| format!("{}: {e}", board.display()))?;
    let project = std::fs::read_to_string(board.with_extension("kicad_pro")).ok();
    let job = explore::Job::from_json(j.get("job").ok_or("branch: no job")?)?;
    let o = explore::run_guarded(&src, project.as_deref(), &job, &std::sync::atomic::AtomicBool::new(false))?;
    let dir = pcbcraft::service::job_dir().map(|d| d.join("work")).unwrap_or_else(|| board.with_extension("out"));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let out = dir.join(board.file_name().unwrap_or_default());
    std::fs::write(&out, &o.board).map_err(|e| format!("{}: {e}", out.display()))?;
    if let Some(p) = &project {
        let _ = std::fs::write(out.with_extension("kicad_pro"), p);
    }
    pcbcraft::service::note_output(&out);
    pcbcraft::service::note_result("explore", &job.to_json(), &o.metrics);
    branch_line(&job, &o.metrics);
    Ok(true)
}

/// Where an explore that is a run of the service leaves its branches: the daemon, the run's own
/// folder and number, the name of the board's file, and how many branches at once (--jobs).
struct Branches {
    client: pcbcraft::service::Client,
    home: PathBuf,
    run: u64,
    name: String,
    at_once: Option<usize>,
}

impl Branches {
    /// The branches of one generation as runs of the service, side by side with whatever else
    /// is queued there. `each` hears of every branch as it ends; the results in the jobs' order.
    fn run(&self, generation: usize, boards: &[String], project: Option<&str>, jobs: &[explore::Job], each: &mut dyn FnMut(&explore::Job, &Result<explore::Outcome, String>)) -> Vec<Result<explore::Outcome, String>> {
        let dir = self.home.join("branches").join(format!("g{generation}"));
        let lay = || -> Result<Vec<PathBuf>, String> {
            let mut paths = Vec::new();
            for (k, text) in boards.iter().enumerate() {
                let d = dir.join(format!("b{k}"));
                std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
                let f = d.join(&self.name);
                std::fs::write(&f, text).map_err(|e| format!("{}: {e}", f.display()))?;
                if let Some(p) = project {
                    std::fs::write(f.with_extension("kicad_pro"), p).map_err(|e| format!("{}: {e}", f.display()))?;
                }
                paths.push(f);
            }
            Ok(paths)
        };
        let paths = match lay() {
            Ok(p) => p,
            Err(e) => return jobs.iter().map(|_| Err(e.clone())).collect(),
        };
        let mut results: Vec<Option<Result<explore::Outcome, String>>> = jobs.iter().map(|_| None).collect();
        let mut ids: Vec<Option<u64>> = vec![None; jobs.len()];
        let (mut next, mut silent) = (0, 0);
        loop {
            // Leave with the daemon what is not there yet, as many at once as was asked.
            while next < jobs.len() && self.at_once.is_none_or(|n| ids.iter().zip(&results).filter(|(i, r)| i.is_some() && r.is_none()).count() < n.max(1)) {
                let job = &jobs[next];
                let left = (|| {
                    let board = paths.get(job.board).ok_or("job: no such board")?;
                    let spec = dir.join(format!("n{}.json", job.n));
                    std::fs::write(&spec, Json::obj(vec![("board", board.to_string_lossy().to_string().into()), ("job", job.to_json())]).pretty()).map_err(|e| format!("{}: {e}", spec.display()))?;
                    self.client.submit_branch(&["explore".to_string(), "--run-branch".to_string(), spec.to_string_lossy().to_string()], &dir, self.run, &job.label)
                })();
                match left {
                    Ok(id) => ids[next] = Some(id),
                    Err(e) => {
                        let r = Err(e);
                        each(job, &r);
                        results[next] = Some(r);
                    }
                }
                next += 1;
            }
            if next >= jobs.len() && results.iter().all(|r| r.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
            let list = match self.client.batch(self.run) {
                Ok(l) => {
                    silent = 0;
                    l
                }
                Err(e) => {
                    // A daemon that stays away took the branches with it.
                    silent += 1;
                    if silent > 40 {
                        for (i, job) in jobs.iter().enumerate() {
                            if results[i].is_some() {
                                continue;
                            }
                            let r = Err(format!("the service went away: {e}"));
                            each(job, &r);
                            results[i] = Some(r);
                        }
                        break;
                    }
                    continue;
                }
            };
            for (i, job) in jobs.iter().enumerate() {
                let (Some(id), None) = (ids[i], &results[i]) else { continue };
                let Some(j) = list.iter().find(|j| j.get("id").and_then(|v| v.as_f64()) == Some(id as f64)) else { continue };
                let state = j.get("state").and_then(|s| s.as_str()).unwrap_or("");
                if matches!(state, "queued" | "running") {
                    continue;
                }
                let rec = j.get("record");
                let board = rec
                    .and_then(|r| r.get("outputs"))
                    .and_then(|o| o.as_arr().iter().rev().find(|f| f.get("role").and_then(|r| r.as_str()) == Some("board")))
                    .and_then(|f| f.get("path"))
                    .and_then(|p| p.as_str())
                    .and_then(|p| std::fs::read_to_string(p).ok());
                let metrics = rec.and_then(|r| r.get("results")).and_then(|r| r.as_arr().last()).and_then(|r| r.get("metrics")).cloned();
                let r = match (state, board, metrics) {
                    ("done", Some(board), Some(mut metrics)) => {
                        metrics.set("run", (id as usize).into());
                        Ok(explore::Outcome { board, metrics })
                    }
                    _ => {
                        // What the branch said last is why it has no board.
                        let said = self.client.text(id, "err").unwrap_or_default();
                        let why = said.lines().rev().find(|l| !l.trim().is_empty()).map(|l| l.trim_start_matches("pcbcraft: ").to_string());
                        Err(why.unwrap_or_else(|| format!("the run of the branch (#{id}) was {state}")))
                    }
                };
                each(job, &r);
                results[i] = Some(r);
            }
        }
        results.into_iter().map(|r| r.unwrap_or_else(|| Err("stopped".into()))).collect()
    }
}

/// One thing tried in a round of `optimise`: the command that makes it, what it is called, and
/// where its board comes out.
struct Trial {
    /// The words of the command, the files in them by their names alone: the round's folder is
    /// where it runs, on this machine or on one that lends its cores.
    argv: Vec<String>,
    label: String,
    out: PathBuf,
    /// The net laid again, when the trial is that.
    net: Option<String>,
}

/// Where the trials of a round are run: as branches of this run in the queue of the service
/// (each a run of its own on one core, as many at once as the daemon has cores to spare), or
/// here, as commands side by side.
enum Bench {
    Service { client: pcbcraft::service::Client, run: u64 },
    Here { threads: usize },
}

impl Bench {
    /// Run the trials; of each the board it wrote, as text.
    fn run(&self, dir: &Path, needs: &[String], trials: &[Trial]) -> Vec<Result<String, String>> {
        let read = |t: &Trial, why: Option<String>| std::fs::read_to_string(&t.out).map_err(|_| why.unwrap_or_else(|| "it left no board".into()));
        match self {
            Bench::Here { threads } => {
                let exe = match std::env::current_exe() {
                    Ok(e) => e,
                    Err(e) => return trials.iter().map(|_| Err(e.to_string())).collect(),
                };
                let next = std::sync::atomic::AtomicUsize::new(0);
                let results: Vec<std::sync::Mutex<Option<Result<String, String>>>> = trials.iter().map(|_| std::sync::Mutex::new(None)).collect();
                std::thread::scope(|s| {
                    for _ in 0..(*threads).clamp(1, trials.len().max(1)) {
                        s.spawn(|| loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            let Some(t) = trials.get(i) else { break };
                            let done = std::process::Command::new(&exe)
                                .args(&t.argv)
                                .current_dir(dir)
                                .env(pcbcraft::service::NO_DAEMON_ENV, "1")
                                .env("PCBCRAFT_NO_KICAD_CHECK", "1")
                                .env_remove(pcbcraft::service::JOB_DIR_ENV)
                                .stdin(std::process::Stdio::null())
                                .stdout(std::process::Stdio::null())
                                .stderr(std::process::Stdio::piped())
                                .output();
                            let why = done.ok().and_then(|o| String::from_utf8_lossy(&o.stderr).lines().rev().find(|l| !l.trim().is_empty()).map(|l| l.trim_start_matches("pcbcraft: ").to_string()));
                            *results[i].lock().unwrap_or_else(|e| e.into_inner()) = Some(read(t, why));
                        });
                    }
                });
                results.into_iter().map(|r| r.into_inner().unwrap_or_else(|e| e.into_inner()).unwrap_or_else(|| Err("stopped".into()))).collect()
            }
            Bench::Service { client, run } => {
                let gives = |t: &Trial| t.out.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let ids: Vec<Result<u64, String>> = trials.iter().map(|t| client.submit_trial(&t.argv, dir, *run, &t.label, needs, &gives(t))).collect();
                let mut results: Vec<Option<Result<String, String>>> = ids.iter().map(|i| i.as_ref().err().map(|e| Err(e.clone()))).collect();
                let mut silent = 0;
                while results.iter().any(|r| r.is_none()) {
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    for (i, t) in trials.iter().enumerate() {
                        let (Ok(id), None) = (&ids[i], &results[i]) else { continue };
                        match client.job(*id) {
                            Ok(j) => {
                                silent = 0;
                                let state = j.get("state").and_then(|s| s.as_str()).unwrap_or("");
                                if matches!(state, "queued" | "running") {
                                    continue;
                                }
                                let why = (state != "done").then(|| {
                                    let said = client.text(*id, "err").unwrap_or_default();
                                    said.lines().rev().find(|l| !l.trim().is_empty()).map(|l| l.trim_start_matches("pcbcraft: ").to_string()).unwrap_or_else(|| format!("its run (#{id}) was {state}"))
                                });
                                results[i] = Some(match why {
                                    Some(w) => Err(w),
                                    None => read(t, None),
                                });
                            }
                            Err(e) => {
                                // A daemon that stays away took the trials with it.
                                silent += 1;
                                if silent > 150 {
                                    results[i] = Some(Err(format!("the service went away: {e}")));
                                }
                            }
                        }
                    }
                }
                // Looked at, and not worth keeping: hundreds a round would bury the runs people made.
                let _ = client.forget(&ids.iter().filter_map(|i| i.as_ref().ok().copied()).collect::<Vec<_>>());
                results.into_iter().map(|r| r.unwrap_or_else(|| Err("stopped".into()))).collect()
            }
        }
    }
}

/// What `optimise` came to.
struct Optimised {
    board: Board,
    doc: kicad::Doc,
    first: pcbcraft::optimise::Cost,
    last: pcbcraft::optimise::Cost,
    rounds: usize,
    gains: usize,
    /// The board's file was changed while the work was on: what was found is for the old one.
    changed: bool,
}

/// The work on one board: rounds of trials, each from the best board so far, until a round gains
/// nothing. The board's own file is read, never written; `home` is where the rounds are laid out
/// and, with `keep`, where the best board so far stays (`work/NAME`) for the service to show and
/// for `optimise take`.
fn optimise_work(a: &Args, path: &Path, bench: &Bench, home: &Path, keep: bool) -> Result<Optimised, String> {
    use pcbcraft::optimise::{self, Cost, Weights};
    let w = match a.get("weights") {
        Some(t) => Weights::parse(t)?,
        None => Weights::default(),
    };
    let max_rounds = a.num("rounds")?.map(|v| v as usize).unwrap_or(200).max(1);
    let name = path.file_name().ok_or("board file missing")?.to_string_lossy().to_string();
    let beside = |ext: &str| std::fs::read_to_string(path.with_extension(ext)).ok();
    let (pro, dru, classes) = (beside("kicad_pro"), beside("kicad_dru"), beside("classes.json"));
    let load = |text: &str| kicad::from_texts(text, pro.as_deref(), dru.as_deref());
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let sha0 = pcbcraft::service::sha256(&bytes);
    let src = String::from_utf8_lossy(&bytes).to_string();
    let (b0, _) = load(&src)?;
    let first = optimise::cost(&b0, &drc::check(&b0), &w);
    // Work a daemon before this one left off goes on from the board it had reached.
    let work = home.join("work").join(&name);
    let progress = home.join("progress.json");
    let resumed = Json::parse(&std::fs::read_to_string(&progress).unwrap_or_default()).ok().filter(|j| j.get("board").and_then(|s| s.as_str()) == Some(sha0.as_str())).and_then(|j| Some((std::fs::read_to_string(&work).ok()?, j.get("rounds")?.as_f64()? as usize, j.get("gains")?.as_f64()? as usize)));
    let (mut text, mut rounds, mut gains) = resumed.unwrap_or((src, 0, 0));
    let (mut b, mut doc) = load(&text)?;
    let mut rep = drc::check(&b);
    let mut c = optimise::cost(&b, &rep, &w);
    let thin = |b: &Board| optimise::narrow(b).iter().sum::<f64>();
    let figures = |c: &Cost, rep: &drc::Report, b: &Board| {
        let narrow = thin(b);
        format!(
            "{} open, {} fault(s), {}{} sharp and {} right corner(s), {} vias, {:.1} mm{}",
            c.open,
            c.faults,
            if c.style > 0.0 { format!("style {:.1}, ", c.style) } else { String::new() },
            rep.acute_corners,
            rep.right_corners,
            rep.vias,
            rep.track_length,
            if narrow > 0.05 { format!(", {narrow:.1} mm of it narrower than its class asks") } else { String::new() }
        )
    };
    println!("optimise   {name}: {}", figures(&c, &rep, &b));
    if rounds > 0 {
        println!("  resumed    after round {rounds}, from the board reached then");
    }
    let mut barren = 0;
    let mut changed = false;
    let params = |rounds: usize, gains: usize| Json::obj(vec![("weights", w.to_json()), ("rounds", rounds.into()), ("gains", gains.into())]);
    while rounds < max_rounds {
        if std::fs::read(path).map(|now| pcbcraft::service::sha256(&now) != sha0).unwrap_or(true) {
            println!("  changed    the board's file is not the one this started from: what was found is for the old one");
            changed = true;
            break;
        }
        rounds += 1;
        let dir = home.join(format!("r{rounds}"));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let base = dir.join(&name);
        std::fs::write(&base, &text).map_err(|e| format!("{}: {e}", base.display()))?;
        for (ext, t) in [("kicad_pro", &pro), ("kicad_dru", &dru), ("classes.json", &classes)] {
            if let Some(t) = t {
                std::fs::write(base.with_extension(ext), t).map_err(|e| format!("{}: {e}", base.display()))?;
            }
        }
        // What a trial reads: the board and the files of its rules beside it, all in the round's folder.
        let needs: Vec<String> = std::iter::once(name.clone()).chain(["kicad_pro", "kicad_dru", "classes.json"].iter().filter_map(|ext| base.with_extension(ext).file_name().filter(|_| base.with_extension(ext).is_file()).map(|n| n.to_string_lossy().to_string()))).collect();
        let base_s = name.clone();
        let out_name = |k: usize| format!("t{k}.kicad_pcb");
        let out_of = |k: usize| dir.join(out_name(k));
        let words = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        let full = c.open == 0;
        // Routed in full: first what is narrower than its class is widened where it lies and has
        // room. Nothing moves, so this is done here; what stays narrow is laid again below.
        let mut widened = None;
        if full {
            let (mut nb, was) = (b.clone(), thin(&b));
            let all: Vec<usize> = (1..nb.nets.len()).collect();
            pcbcraft::widen::widen(&mut nb, &all, &pcbcraft::widen::Params::default());
            let nrep = drc::check(&nb);
            let nc = optimise::cost(&nb, &nrep, &w);
            if nc.better_than(&c) {
                widened = Some((was, thin(&nb)));
                (b, rep, c) = (nb, nrep, nc);
                text = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
                std::fs::write(&base, &text).map_err(|e| format!("{}: {e}", base.display()))?;
            }
        }
        let mut trials: Vec<Trial> = Vec::new();
        if full {
            // Routed in full: every net laid again on its own, the rest of the board as it is.
            for (k, &n) in optimise::relay_order(&b, &rep).iter().enumerate() {
                let net = b.net_name(n).to_string();
                let out = out_of(k);
                let mut argv = words(&["route", &base_s, "--link", &net, "--anew", "-o"]);
                argv.push(out_name(k));
                trials.push(Trial { argv, label: format!("{net} laid again"), out, net: Some(net) });
            }
            // Two layers with copper on the side a hand would not route on: each net with copper
            // there laid again with that side dearer; the style says whether it came out better.
            if b.layers.len() == 2 && w.style > 0.0 {
                let off = if pcbcraft::style::expect_back(&b) { 0 } else { 1 };
                let on_off: std::collections::HashSet<usize> = b.tracks.iter().filter(|t| t.layer == off && !t.locked).map(|t| t.net).collect();
                for &n in optimise::relay_order(&b, &rep).iter().filter(|n| on_off.contains(n)) {
                    let (net, k) = (b.net_name(n).to_string(), trials.len());
                    let mut argv = words(&["route", &base_s, "--link", &net, "--anew", "--layer-cost", &format!("{}=2", b.layers[off]), "-o"]);
                    argv.push(out_name(k));
                    trials.push(Trial { argv, label: format!("{net} laid again off {}", b.layers[off]), out: out_of(k), net: Some(net) });
                }
            }
            // A net with track narrower than its class asks: laid again from stubs at its pads,
            // which lets the router lay the rest at the class's width.
            let narrow = optimise::narrow(&b);
            for &n in optimise::relay_order(&b, &rep).iter().filter(|&&n| narrow[n] >= 1.0) {
                for stub in optimise::STUBS {
                    let (net, k) = (b.net_name(n).to_string(), trials.len());
                    let mut argv = words(&["optimise", "--trial", &base_s, "--neck", &net, "--stub", &stub.to_string(), "-o"]);
                    argv.push(out_name(k));
                    trials.push(Trial { argv, label: format!("{net} laid again wide from its pads"), out: out_of(k), net: Some(net) });
                }
            }
        } else {
            // Links open: what is open routed again with other parameters, and with a part or
            // two near the trouble pushed a little aside first.
            let knobs: [&[&str]; 10] = [&[], &["--via-cost", "1"], &["--via-cost", "3"], &["--via-cost", "4"], &["--dir-penalty", "0.5"], &["--dir-penalty", "2"], &["--turn-cost", "0.025"], &["--turn-cost", "0.1"], &["--no-axial"], &["--fanout-pitch", "0"]];
            for knob in knobs.iter().skip(if rounds == 1 { 0 } else { 1 }) {
                let out = out_of(trials.len());
                let mut argv = words(&["route", &base_s, "--rest"]);
                argv.extend(words(knob));
                argv.extend(["-o".to_string(), out_name(trials.len())]);
                trials.push(Trial { argv, label: if knob.is_empty() { "the rest routed".into() } else { format!("the rest routed, {}", knob.join(" ").trim_start_matches("--")) }, out, net: None });
            }
            // Three times the pushes that are tried are planned: those that cannot be made on
            // this board (the part would lie on another or too near its pads) are left out here,
            // not handed out to end with no board.
            for set in optimise::fitting(&b, optimise::nudges(&b, &rep, rounds as u64, 36), 12) {
                let out = out_of(trials.len());
                let mut argv = words(&["optimise", "--trial", &base_s]);
                for n in &set {
                    argv.extend(["--push".to_string(), format!("{}:{},{}", n.part, n.dx, n.dy)]);
                }
                argv.extend(["-o".to_string(), out_name(trials.len())]);
                trials.push(Trial { argv, label: format!("pushed {}", optimise::Nudge::label(&set)), out, net: None });
            }
        }
        if trials.is_empty() {
            println!("  round {rounds:<4} nothing on this board that can be tried");
            break;
        }
        let t0 = std::time::Instant::now();
        let results = bench.run(&dir, &needs, &trials);
        // Each board is measured here: the board is the evidence, not what the trial said of it.
        let mut scored: Vec<(Cost, usize, Board, kicad::Doc)> = Vec::new();
        let mut failed = 0;
        let mut first_fail: Option<String> = None;
        for (i, r) in results.into_iter().enumerate() {
            match r.and_then(|t| load(&t)) {
                Ok((tb, td)) => {
                    // A net laid again is counted as it would lie widened: it is laid narrow when
                    // a pad of it is smaller than its class's track.
                    let mut wide = tb.clone();
                    if let Some(n) = trials[i].net.as_ref().and_then(|net| wide.nets.iter().position(|x| x == net)) {
                        optimise::widen_net(&mut wide, n);
                    }
                    let tc = optimise::cost(&wide, &drc::check(&wide), &w);
                    if tc.better_than(&c) {
                        scored.push((tc, i, tb, td));
                    }
                }
                Err(e) => {
                    failed += 1;
                    if first_fail.is_none() {
                        first_fail = Some(format!("{}: {}", trials[i].label, e.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim()));
                    }
                }
            }
        }
        scored.sort_by(|x, y| x.0.order(&y.0).then(x.1.cmp(&y.1)));
        // The trials of a round are not kept: the board they led to is.
        let _ = std::fs::remove_dir_all(&dir);
        let before = (c, rep.acute_corners, rep.right_corners, rep.vias, rep.track_length, widened.map(|(was, _)| was).unwrap_or_else(|| thin(&b)));
        let mut taken: Vec<String> = Vec::new();
        if full {
            // The nets that came out better go into the board one by one, the best first, each
            // checked on the board as it then is: two of them may want the same room.
            for (_, i, tb, _) in &scored {
                let Some(net) = &trials[*i].net else { continue };
                let mut nb = b.clone();
                if !optimise::take_net(&mut nb, tb, net) {
                    continue;
                }
                // Widened on the board as it now is: another net taken before may have its room.
                if let Some(n) = nb.nets.iter().position(|x| x == net) {
                    optimise::widen_net(&mut nb, n);
                }
                let nrep = drc::check(&nb);
                let nc = optimise::cost(&nb, &nrep, &w);
                if nc.better_than(&c) {
                    (b, rep, c) = (nb, nrep, nc);
                    taken.push(net.clone());
                }
            }
        } else if let Some((tc, i, tb, td)) = scored.into_iter().next() {
            taken.push(trials[i].label.clone());
            rep = drc::check(&tb);
            (b, doc, c) = (tb, td, tc);
        }
        let secs = t0.elapsed().as_secs_f64();
        if let Some((was, now)) = widened.filter(|_| taken.is_empty()) {
            // Nothing laid again came out better, but the widening did: that is the round's gain.
            gains += 1;
            println!("  round {rounds:<4} widened where it lay: {was:.1} → {now:.1} mm narrower than its class asks; {} trial(s) of a net laid again, none better, {secs:.0} s", trials.len());
            if keep {
                if let Some(d) = work.parent() {
                    std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
                }
                std::fs::write(&work, &text).map_err(|e| format!("{}: {e}", work.display()))?;
                let _ = std::fs::write(&progress, Json::obj(vec![("board", sha0.as_str().into()), ("rounds", rounds.into()), ("gains", gains.into())]).pretty());
                pcbcraft::service::note_output(&work);
                pcbcraft::service::note_result("optimise", &params(rounds, gains), &project::characterize(&b, &rep));
            }
            break;
        }
        if taken.is_empty() {
            barren += 1;
            println!("  round {rounds:<4} {} trial(s), none better{}, {secs:.0} s", trials.len(), if failed > 0 { format!(" ({failed} left no board)") } else { String::new() });
            if let Some(f) = &first_fail {
                println!("             no board from {f}");
            }
            // A board routed in full has had every net tried; one with links open gets other
            // pushes each round, a few rounds more.
            if full || barren >= 3 {
                break;
            }
            continue;
        }
        barren = 0;
        gains += taken.len();
        text = kicad::to_string(&b, &doc, &kicad::SaveOptions::default());
        if full {
            println!("  round {rounds:<4} {} trial(s) of a net laid again, {} taken into the board: {}, {secs:.0} s", trials.len(), taken.len(), short_list(&taken, 6));
        } else {
            println!("  round {rounds:<4} {} trial(s), the best taken: {}, {secs:.0} s", trials.len(), taken[0]);
        }
        println!(
            "             open {} → {}, faults {} → {}, style {:.1} → {:.1}, sharp corners {} → {}, right {} → {}, vias {} → {}, copper {:.1} → {:.1} mm, narrower than its class {:.1} → {:.1} mm",
            before.0.open,
            c.open,
            before.0.faults,
            c.faults,
            before.0.style,
            c.style,
            before.1,
            rep.acute_corners,
            before.2,
            rep.right_corners,
            before.3,
            rep.vias,
            before.4,
            rep.track_length,
            before.5,
            thin(&b)
        );
        if keep {
            if let Some(d) = work.parent() {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            std::fs::write(&work, &text).map_err(|e| format!("{}: {e}", work.display()))?;
            let _ = std::fs::write(&progress, Json::obj(vec![("board", sha0.as_str().into()), ("rounds", rounds.into()), ("gains", gains.into())]).pretty());
            pcbcraft::service::note_output(&work);
            pcbcraft::service::note_result("optimise", &params(rounds, gains), &project::characterize(&b, &rep));
        }
    }
    if c.open > 0 {
        let mut nets: Vec<&str> = rep.unconnected.iter().map(|(n, _)| b.net_name(*n)).collect();
        nets.sort();
        println!("  open       {} link(s) in {}: a placement to change, or a route to lay by hand", c.open, short_list(&nets.iter().map(|s| s.to_string()).collect::<Vec<_>>(), 8));
    }
    // The parts that stand elsewhere than on the board as it was read.
    let moved: Vec<String> = b
        .parts
        .iter()
        .filter_map(|p| {
            let was = b0.parts.iter().find(|q| q.refdes == p.refdes)?;
            let by = p.pos - was.pos;
            (by.len() > 1e-6).then(|| format!("{} by {:+.1}, {:+.1} mm", p.refdes, by.x, by.y))
        })
        .collect();
    if !moved.is_empty() {
        println!("  moved      {}", short_list(&moved, 12));
    }
    println!("optimised  {}{}", figures(&c, &rep, &b), if gains == 0 { ": nothing found that is better".to_string() } else { format!(", in {rounds} round(s)") });
    Ok(Optimised { board: b, doc, first, last: c, rounds, gains, changed })
}

/// The zones whose fill is not written, since copper near them changed: taken off the board too,
/// so that the check said agrees with the file (GitHub #21), and told.
fn stale_fills(b: &mut Board, doc: &kicad::Doc, out: &Path) {
    let nets = kicad::drop_stale_fills(b, doc);
    if !nets.is_empty() {
        let names: Vec<String> = nets.iter().map(|&n| b.net_name(n).to_string()).collect();
        println!("zones      the fill of the zones of {} is not written, as copper near them changed: pcbcraft fill {} pours them again", short_list(&names, 6), out.display());
    }
}

/// The first few of a list, and how many more.
fn short_list(v: &[String], n: usize) -> String {
    let mut s = v.iter().take(n).cloned().collect::<Vec<_>>().join(", ");
    if v.len() > n {
        s.push_str(&format!(" and {} more", v.len() - n));
    }
    s
}

/// One trial of `optimise` (not for people). On a board with links open (`optimise --trial BASE
/// --push REF:DX,DY -o OUT`): the parts named are pushed aside, their nets taken up, and what is
/// open routed around the copper that stayed. On a board routed in full (`optimise --trial BASE
/// --neck NET --stub MM -o OUT`): the net is taken up but for a stub out of each of its pads, and
/// laid again from those, at its class's width where the stubs let it.
fn optimise_trial(a: &Args) -> Result<bool, String> {
    let path = a.board()?;
    let out = PathBuf::from(a.get("o").ok_or("optimise --trial: -o OUT")?);
    let (mut b, doc) = kicad::load(&path)?;
    apply_rules(&mut b, a)?;
    let p = route_params(&b, a)?;
    if let Some(name) = a.get("neck") {
        let net = b.net_id(name).ok_or_else(|| format!("no net named {name}"))?;
        let stubs = pcbcraft::optimise::to_stubs(&mut b, net, a.num("stub")?.filter(|l| *l >= 0.0).unwrap_or(pcbcraft::optimise::STUBS[0]));
        let mut done = pcbcraft::link::run(&mut b, &pcbcraft::link::Ask { nets: vec![net], ..Default::default() }, &p, &|_| {});
        // What the wide track could not join is joined at the board's default width: a neck
        // where the room ends, and the rest of the net wide.
        if done.check.unconnected.iter().any(|u| u.0 == net) {
            let narrow = b.rules.track_width;
            done = pcbcraft::link::run(&mut b, &pcbcraft::link::Ask { nets: vec![net], width: Some(narrow), ..Default::default() }, &p, &|_| {});
        }
        kicad::save(&b, &doc, &out, &kicad::SaveOptions::default())?;
        pcbcraft::service::note_output(&out);
        print_check(&b, &done.check);
        println!("wrote {} ({name} laid again from {stubs} stub(s) at its pads)", out.display());
        return Ok(true);
    }
    for push in a.all("push") {
        let (name, by) = push.split_once(':').ok_or("--push REF:DX,DY")?;
        let by = pair(by, "--push")?;
        let index = b.parts.iter().position(|q| q.refdes == name).ok_or_else(|| format!("no part named {name}"))?;
        let (to, rot) = (b.parts[index].pos + by, b.parts[index].rot);
        pcbcraft::rework::move_part_unrouted(&mut b, index, to, rot)?;
    }
    let (nets, _) = pcbcraft::rework::complete(&mut b, &p, &mut |_, _| true);
    drc::drop_dangling(&mut b, &nets);
    kicad::save(&b, &doc, &out, &kicad::SaveOptions::default())?;
    pcbcraft::service::note_output(&out);
    let rep = drc::check(&b);
    print_check(&b, &rep);
    pcbcraft::service::note_result("optimise", &route_params_json(&p), &project::characterize(&b, &rep));
    println!("wrote {}", out.display());
    Ok(true)
}

/// One line of a flagged board for the list: where it stands and what was gained.
fn flag_line(f: &Json) -> String {
    let s = |k: &str| f.get(k).and_then(|v| v.as_str()).unwrap_or("");
    let job = f.get("job");
    let state = job.and_then(|j| j.get("state")).and_then(|v| v.as_str()).unwrap_or("");
    let id = job.and_then(|j| j.get("id")).and_then(|v| v.as_f64()).map(|n| format!("#{n:.0}")).unwrap_or_default();
    let results = job.and_then(|j| j.get("record")).and_then(|r| r.get("results")).map(|r| r.as_arr().to_vec()).unwrap_or_default();
    let working = f.get("run").and_then(|v| v.as_f64()).is_some();
    let stands = match (working, state) {
        (true, "queued") => format!("waits for spare cores (run {id})"),
        (true, _) => format!("being worked on (run {id})"),
        (false, "") => "not looked at yet".to_string(),
        (false, "done") => format!("settled (run {id}): looked at again when the board changes"),
        (false, st) => format!("its run {id} was {st}"),
    };
    let found = match results.last().and_then(|r| r.get("metrics")) {
        Some(m) => format!(
            "; a better board is kept: {} open, {} sharp corner(s), {} vias, {:.1} mm after {} round(s) (pcbcraft optimise take)",
            metric(m, "unconnected_links"),
            metric(m, "acute_corners"),
            metric(m, "vias"),
            metric(m, "track_mm"),
            results.last().and_then(|r| r.get("params")).map(|p| metric(p, "rounds")).unwrap_or(0.0)
        ),
        None => String::new(),
    };
    format!("  {:<28} {stands}{found}", Path::new(s("board")).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
}

fn optimise_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::service::Client;
    let a = Args::parse(argv, &["now", "off", "run", "trial", "json", "quiet"])?;
    if a.has("trial") {
        return optimise_trial(&a);
    }
    // The work itself, as a run of the service: what it tries are runs of the same queue.
    if a.has("run") {
        let path = a.board()?;
        let home = pcbcraft::service::job_dir().ok_or("optimise --run is the work the service does on a flagged board: pcbcraft optimise BOARD flags one, --now does the work here")?;
        let run = home.file_name().and_then(|n| n.to_string_lossy().parse::<u64>().ok()).ok_or("optimise --run: not in a run of the service")?;
        // What is tried is looked at here and never becomes the user's file: KiCad is shown the
        // board that is taken, not every trial.
        std::env::set_var("PCBCRAFT_NO_KICAD_CHECK", "1");
        let bench = Bench::Service { client: Client::connect(false)?, run };
        optimise_work(&a, &path, &bench, &home, true)?;
        return Ok(true);
    }
    // The flagged boards.
    if a.pos.is_empty() {
        let c = Client::connect(true)?;
        let j = c.flags()?;
        if a.has("json") {
            println!("{}", j.pretty());
            return Ok(true);
        }
        let flags = j.get("flags").map(|f| f.as_arr().to_vec()).unwrap_or_default();
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
        println!(
            "optimise   {} board(s) flagged; it is {} now: {:.0} % of the {cores} cores for them, {} at work, room for {} more",
            flags.len(),
            if j.get("night").and_then(|v| v.as_bool()) == Some(true) { "night" } else { "day" },
            100.0 * metric(&j, "share"),
            metric(&j, "working"),
            metric(&j, "room")
        );
        for f in &flags {
            println!("{}", flag_line(f));
        }
        if flags.is_empty() {
            println!("  none       pcbcraft optimise BOARD flags one");
        }
        for l in lender_lines(&j) {
            println!("{l}");
        }
        return Ok(true);
    }
    // optimise take BOARD: what the service found becomes the board.
    if a.pos[0] == "take" {
        let c = Client::connect(false)?;
        let rest: Vec<String> = argv.iter().skip_while(|w| *w != "take").skip(1).cloned().collect();
        let ta = Args::parse(&rest, &[])?;
        let path = std::fs::canonicalize(ta.board()?).map_err(|e| e.to_string())?;
        let j = c.flags()?;
        let flag = j.get("flags").and_then(|f| f.as_arr().iter().find(|f| f.get("board").and_then(|b| b.as_str()).is_some_and(|b| Path::new(b) == path)).cloned()).ok_or_else(|| format!("{} is not flagged: pcbcraft optimise BOARD flags it", path.display()))?;
        let job = flag.get("job").ok_or("nothing has been found for this board yet")?;
        let id = job.get("id").and_then(|v| v.as_f64()).ok_or("nothing has been found for this board yet")? as u64;
        if job.get("record").and_then(|r| r.get("outputs")).is_none_or(|o| o.as_arr().is_empty()) {
            return Err(format!("run #{id} has found nothing better than the board as it is{}", if flag.get("run").and_then(|v| v.as_f64()).is_some() { " yet" } else { "" }));
        }
        // What was found is for the board as the run read it.
        let read = job.get("record").and_then(|r| r.get("inputs")).and_then(|i| i.as_arr().iter().find(|x| x.get("role").and_then(|r| r.as_str()) == Some("board")).and_then(|b| b.get("sha256")).and_then(|v| v.as_str()).map(str::to_string));
        let now = std::fs::read(&path).map(|b| pcbcraft::service::sha256(&b)).map_err(|e| format!("{}: {e}", path.display()))?;
        if read.as_deref() != Some(now.as_str()) {
            return Err(format!("the board was changed after run #{id} read it: what that run found would undo the change (pcbcraft queue take {id} BOARD takes it all the same)"));
        }
        let mut words = rest.clone();
        if ta.get("m").is_none() && ta.get("o").is_none() {
            words.extend(["-m".to_string(), format!("optimised by the service in its spare time (run #{id})")]);
        }
        return queue_take(&c, id, &words);
    }
    let path = a.board()?;
    if a.has("off") {
        let c = Client::connect(false)?;
        let done = c.unflag(&path)?;
        println!("optimise   {}", if done { format!("{}: the flag is off, what was found stays in the store (pcbcraft queue)", path.display()) } else { format!("{} was not flagged", path.display()) });
        return Ok(true);
    }
    if a.has("now") {
        // Here and now, the trials as commands side by side: the board is written at the end.
        let out = a.out(&path)?;
        let home = std::env::temp_dir().join(format!("pcbcraft-optimise-{}", std::process::id()));
        let threads = a.num("jobs")?.map(|v| v as usize).or(pcbcraft::service::cores()).unwrap_or_else(explore::default_threads).max(1);
        let done = optimise_work(&a, &path, &Bench::Here { threads }, &home, false);
        let _ = std::fs::remove_dir_all(&home);
        let o = done?;
        if o.gains == 0 || o.changed {
            return Ok(o.last.open == 0);
        }
        save_over(&o.board, &o.doc, &path, &out, &kicad::SaveOptions::default())?;
        let rep = drc::check(&o.board);
        print_check(&o.board, &rep);
        println!("wrote {}", out.display());
        let w = a.get("weights").map(pcbcraft::optimise::Weights::parse).transpose()?.unwrap_or_default();
        record(&a, &out, &o.board, &rep, "optimise", &format!("optimised in {} round(s): style {:.1} → {:.1}, copper as weighed {:.1} → {:.1}", o.rounds, o.first.style, o.last.style, o.first.copper, o.last.copper), Json::obj(vec![("weights", w.to_json()), ("rounds", o.rounds.into())]))?;
        return Ok(o.last.open == 0);
    }
    // Flag it: from now on the service works on it whenever the machine has cores to spare.
    let mut words: Vec<String> = Vec::new();
    if let Some(w) = a.get("weights") {
        pcbcraft::optimise::Weights::parse(w)?;
        words.extend(["--weights".to_string(), w.to_string()]);
    }
    let c = Client::connect(true)?;
    let board = c.flag(&path, &words)?;
    println!("optimise   {board} is flagged: the service works on it when the machine has cores to spare, and writes nothing to it");
    println!("           pcbcraft optimise lists the flagged boards and what was found, optimise take BOARD makes that the board, optimise BOARD --off ends it");
    Ok(true)
}

fn explore_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["no-planes", "quiet", "fit", "no-rotate", "place", "hurry", "no-centre", "blind", "rest", "any-angle"])?;
    if let Some(spec) = a.get("run-branch") {
        return explore_branch(spec);
    }
    let path = a.board()?;
    note_rules(&path);
    if !a.has("o") {
        workspace::guard(&path)?;
    }
    let board_src = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let project_src = std::fs::read_to_string(path.with_extension("kicad_pro")).ok();
    // Wishes for classes to keep apart go along with the project settings: a branch on another
    // machine has no rules file to read them from.
    let branch_src = match std::fs::read_to_string(path.with_extension("kicad_dru")).map(|t| (pcbcraft::classes::read_aparts(&t), pcbcraft::classes::read_part_aparts(&t), pcbcraft::classes::read_amongs(&t))) {
        Ok((w, pw, own)) if !w.is_empty() || !pw.is_empty() || !own.is_empty() => {
            let mut j = project_src.as_deref().and_then(|t| Json::parse(t).ok()).unwrap_or_else(|| Json::obj(vec![]));
            let list = |w: &[(String, String, f64)]| Json::Arr(w.iter().map(|(a, b, by)| Json::Arr(vec![a.as_str().into(), b.as_str().into(), (*by).into()])).collect());
            j.set("pcbcraft_apart", list(&w));
            j.set("pcbcraft_part_apart", list(&pw));
            j.set("pcbcraft_among", Json::Arr(own.iter().map(|(c, v)| Json::Arr(vec![c.as_str().into(), (*v).into()])).collect()));
            Some(j.write())
        }
        _ => project_src.clone(),
    };
    let (b, _) = kicad::load(&path)?;
    let mut rp = route_params(&b, &a)?;
    let pp = if a.has("place") { Some(place_params(&b, &a)?) } else { None };
    if a.has("rest") {
        if pp.is_some() {
            return Err("--rest keeps the copper there is; --place would move the parts from under it".into());
        }
        rp.keep = true;
    }
    let all = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    let threads = a.num("jobs")?.map(|v| v as usize).unwrap_or(if a.has("hurry") { all } else { explore::default_threads() });
    // An amount of effort by name sets the branches and generations; either can still be given.
    let ordered = match a.get("effort") {
        None => None,
        Some(name) => Some(pcbcraft::probe::level(name, threads.max(1)).ok_or_else(|| format!("--effort: look, normal, thorough or relentless, not '{name}'"))?),
    };
    let count = a.num("branches")?.map(|v| v as usize).or(ordered.map(|o| o.0)).unwrap_or(8).max(1);
    let generations = a.num("generations")?.map(|v| v as usize).or(ordered.map(|o| o.1)).unwrap_or(1).max(1);
    let keep = a.num("keep")?.map(|v| v as usize).unwrap_or(3).max(1);
    let seed = a.num("seed")?.unwrap_or(0.0) as u64;
    let stale = a.num("stale")?.unwrap_or(900.0) as u64;
    print_info(&b);
    println!(
        "explore    {count} branches{}, {}",
        if generations > 1 { format!(" in each of up to {generations} generations, the best {keep} breed the next") } else { String::new() },
        if pp.is_some() { "each placed with its own seed and then routed" } else { "each routed with its own parameters" }
    );
    let t0 = std::time::Instant::now();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let service = match (pcbcraft::service::job_dir(), a.get("share")) {
        (Some(home), None) => pcbcraft::service::Client::connect(false).ok().and_then(|client| {
            let run = home.file_name()?.to_string_lossy().parse::<u64>().ok()?;
            let name = path.file_name()?.to_string_lossy().to_string();
            Some(Branches { client, home, run, name, at_once: a.num("jobs").ok().flatten().map(|n| n as usize) })
        }),
        _ => None,
    };
    if let Some(s) = &service {
        println!("service    the branches are runs of the service, batch {0}: pcbcraft queue --rank --batch {0} sets them in order", s.run);
    }

    let queue = match a.get("share") {
        None => None,
        Some(remote) => {
            // A remote of the board's own repository by name, or any git URL or path.
            let dir = Project::of(&path).dir;
            let named = std::process::Command::new("git").arg("-C").arg(&dir).args(["remote", "get-url", remote]).output();
            let url = match named {
                Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
                _ => remote.to_string(),
            };
            let q = pcbcraft::share::Queue::open(&url)?;
            println!("shared     runs are queued at {url}");
            println!("           other machines join with: pcbcraft worker {url}");
            Some(std::sync::Mutex::new(q))
        }
    };

    // Everything made so far, best first. Survivors hold their boards.
    let mut pool: Vec<Branch> = Vec::new();
    let mut total = 0;
    let mut tried: std::collections::HashSet<String> = std::collections::HashSet::new();
    // What is left for a person to settle. Overlapping courtyards count only when we place: on a
    // board placed by hand they are the designer's choice.
    let left = |m: &Json| metric(m, "unconnected_links") + if pp.is_some() { metric(m, "courtyard") - metric(m, "courtyard_fixed") } else { 0.0 };
    let finished = |m: &Json| m.get("error").is_none() && left(m) + metric(m, "clearance") + metric(m, "edge") + metric(m, "keepout") == 0.0;
    for generation in 1..=generations {
        let (boards, jobs) = if generation == 1 {
            (vec![board_src.clone()], explore::variants(count, &rp, pp.as_ref(), seed, b.layers.len()))
        } else {
            let parents: Vec<&Branch> = pool.iter().filter(|r| r.board.is_some()).take(keep).collect();
            let boards: Vec<String> = if pp.is_some() { parents.iter().map(|r| r.board.clone().unwrap_or_default()).collect() } else { vec![board_src.clone()] };
            let list: Vec<(usize, &explore::Job)> = parents.iter().enumerate().map(|(i, r)| (i, &r.job)).collect();
            (boards, explore::children(count, &list, pp.as_ref(), generation, total, seed, &mut tried, b.layers.len()))
        };
        if generation == 1 {
            tried.extend(jobs.iter().map(|j| explore::route_to_json(&j.route).write()));
        }
        if jobs.is_empty() {
            break;
        }
        total += jobs.len();
        if generations > 1 {
            println!("generation {generation}");
        }
        let mut fresh: Vec<Branch> = Vec::new();
        let mut run_name = None;
        match &queue {
            None => {
                let said = &mut |job: &explore::Job, r: &Result<explore::Outcome, String>| match r {
                    Ok(o) => branch_line(job, &o.metrics),
                    Err(e) => branch_line(job, &Json::obj(vec![("error", e.as_str().into())])),
                };
                // As a run of the service the explore leaves its branches in the same queue: each
                // is a run with its own record, and the daemon decides how many go side by side.
                let results = match &service {
                    Some(s) => s.run(generation, &boards, branch_src.as_deref(), &jobs, said),
                    None => explore::run_local(&boards, branch_src.as_deref(), &jobs, threads.max(1), &stop, said),
                };
                for (job, r) in jobs.iter().zip(results) {
                    fresh.push(match r {
                        Ok(o) => Branch { job: job.clone(), generation, metrics: o.metrics, board: Some(o.board), shared: None },
                        Err(e) => Branch { job: job.clone(), generation, metrics: Json::obj(vec![("error", e.into())]), board: None, shared: None },
                    });
                }
            }
            Some(q) => {
                let run = format!("{}-{}-g{generation}", project::now_iso().replace([':', '-'], "").to_lowercase(), std::process::id());
                q.lock().unwrap_or_else(|e| e.into_inner()).publish(&run, &boards, branch_src.as_deref(), &jobs)?;
                let opts = pcbcraft::share::WorkOptions { threads, poll: 2, idle: None, only: Some(run.clone()), once: false, help: true, stale };
                let mut seen: HashMap<usize, pcbcraft::share::Done> = HashMap::new();
                let done = std::sync::atomic::AtomicBool::new(false);
                std::thread::scope(|s| {
                    s.spawn(|| pcbcraft::share::work(q, &opts, &done, &|_| {}));
                    while seen.len() < jobs.len() {
                        std::thread::sleep(std::time::Duration::from_secs(2));
                        let q = q.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = q.sync();
                        for (n, d) in q.results(&run) {
                            if let (false, Some(job)) = (seen.contains_key(&n), jobs.iter().find(|j| j.n == n)) {
                                branch_line(job, &d.metrics);
                                seen.insert(n, d);
                            }
                        }
                    }
                    done.store(true, std::sync::atomic::Ordering::Relaxed);
                });
                for job in &jobs {
                    if let Some(d) = seen.remove(&job.n) {
                        fresh.push(Branch { job: job.clone(), generation, metrics: d.metrics.clone(), board: None, shared: Some(d) });
                    }
                }
                run_name = Some(run);
            }
        }
        pool.append(&mut fresh);
        pool.sort_by(|x, y| explore::better(&x.metrics, &y.metrics).then(x.job.n.cmp(&y.job.n)));

        // The survivors' boards are fetched and, when they came from elsewhere, measured here:
        // the board is the evidence, not the figures sent with it.
        let mut held = 0;
        let mut i = 0;
        while i < pool.len() && held < keep {
            let r = &mut pool[i];
            i += 1;
            if r.metrics.get("error").is_some() {
                continue;
            }
            if r.board.is_none() {
                let (Some(q), Some(d)) = (&queue, &r.shared) else { continue };
                let fetched = q.lock().unwrap_or_else(|e| e.into_inner()).result_board(d);
                let measured = fetched.and_then(|text| explore::measure(&text, branch_src.as_deref()).map(|m| (text, m)));
                match measured {
                    Ok((text, m)) if ["unconnected_links", "clearance", "edge", "keepout", "courtyard", "vias"].iter().all(|k| metric(&m, k) == metric(&r.metrics, k)) => r.board = Some(text),
                    Ok(_) => {
                        println!("  branch {:>3}: left out: the figures sent with it do not match its board", r.job.n);
                        r.metrics = Json::obj(vec![("error", "figures do not match the board".into())]);
                        continue;
                    }
                    Err(e) => {
                        println!("  branch {:>3}: left out: {e}", r.job.n);
                        r.metrics = Json::obj(vec![("error", e.into())]);
                        continue;
                    }
                }
            }
            held += 1;
        }
        pool.sort_by(|x, y| explore::better(&x.metrics, &y.metrics).then(x.job.n.cmp(&y.job.n)));
        if let (Some(q), Some(run)) = (&queue, &run_name) {
            let _ = q.lock().unwrap_or_else(|e| e.into_inner()).remove(Some(run));
        }
        let top: Vec<&Branch> = pool.iter().filter(|r| r.board.is_some()).take(keep).collect();
        if generations > 1 {
            let line: Vec<String> = top.iter().map(|r| format!("{} ({} left)", r.job.n, left(&r.metrics))).collect();
            println!("  survivors  {}", line.join(", "));
        }
        if top.len() >= keep && top.iter().all(|r| finished(&r.metrics)) {
            if generation < generations {
                println!("  all {keep} survivors are finished boards: no further generation needed");
            }
            break;
        }
    }

    let good = pool.iter().filter(|r| r.metrics.get("error").is_none()).count();
    println!("explore    {good} of {total} branches finished in {:.1} s; best first:", t0.elapsed().as_secs_f64());
    for r in pool.iter().take(keep.max(8)) {
        branch_line(&r.job, &r.metrics);
    }
    if pool.len() > keep.max(8) {
        println!("  … {} more", pool.len() - keep.max(8));
    }
    // A net open in most branches is not bad luck: it is hard on this board whatever the placement
    // or the parameters, and worth a look by a person.
    let mut open_in: HashMap<String, usize> = HashMap::new();
    for r in pool.iter().filter(|r| r.metrics.get("error").is_none()) {
        for n in r.metrics.get("open_nets").map(|n| n.as_arr()).unwrap_or(&[]) {
            *open_in.entry(n.as_str().unwrap_or("").to_string()).or_default() += 1;
        }
    }
    let mut stubborn: Vec<(String, usize)> = open_in.into_iter().filter(|(_, c)| good >= 4 && *c * 2 >= good).collect();
    stubborn.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
    for (net, c) in &stubborn {
        println!("  stubborn   {net} stayed open in {c} of {good} branches");
    }
    let kept: Vec<&Branch> = pool.iter().filter(|r| r.board.is_some() && r.metrics.get("error").is_none()).take(keep).collect();
    if let Some(dir) = a.get("o") {
        let dir = PathBuf::from(dir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for r in &kept {
            let f = dir.join(format!("branch-{:02}.kicad_pcb", r.job.n));
            std::fs::write(&f, r.board.as_deref().unwrap_or_default()).map_err(|e| format!("{}: {e}", f.display()))?;
            if let Some(p) = &project_src {
                let _ = std::fs::write(f.with_extension("kicad_pro"), p);
            }
            // The service keeps each board with the branch's parameters and figures, the best last.
            pcbcraft::service::note_output(&f);
        }
        for r in kept.iter().rev() {
            pcbcraft::service::note_result("explore", &r.job.to_json(), &r.metrics);
        }
        println!("wrote {} boards to {}", kept.len(), dir.display());
    } else {
        // The best ones become restore points, the best of all last: it is the board on disk.
        pcbcraft::changes::not_open(&path)?;
        keep_original(&path, &path)?;
        for r in kept.iter().rev() {
            std::fs::write(&path, r.board.as_deref().unwrap_or_default()).map_err(|e| format!("{}: {e}", path.display()))?;
            let note = format!("branch {} of {total}{}: {}", r.job.n, if generations > 1 { format!(", generation {}", r.generation) } else { String::new() }, r.job.label);
            save_point(&path, "explore", &note, r.job.to_json(), r.metrics.clone())?;
        }
        pcbcraft::service::note_output(&path);
    }
    let done = kept.iter().filter(|r| finished(&r.metrics)).count();
    println!("explore    {done} of the {} boards kept have nothing left to settle", kept.len());
    Ok(kept.first().is_some_and(|r| metric(&r.metrics, "clearance") + metric(&r.metrics, "edge") + metric(&r.metrics, "keepout") == 0.0))
}

fn clock(seconds: f64) -> String {
    match seconds {
        s if s < 90.0 => format!("{s:.0} s"),
        s if s < 5400.0 => format!("{:.0} min", s / 60.0),
        s => format!("{:.1} h", s / 3600.0),
    }
}

/// "about 2 min", or "2 min to 12 min" when the two part.
fn span(low: f64, high: f64) -> String {
    if high > 1.5 * low + 5.0 {
        format!("{} to {}", clock(low), clock(high))
    } else {
        format!("about {}", clock(low))
    }
}

fn probe_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["no-planes", "json", "hurry", "no-centre", "blind", "any-angle"])?;
    let path = a.board()?;
    let (b, _) = kicad::load(&path)?;
    let p = route_params(&b, &a)?;
    let pr = pcbcraft::probe::probe(&b, &p);
    let hurry = a.has("hurry");
    let all = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    let cores = a.num("jobs")?.map(|v| v as usize).unwrap_or(if hurry { all } else { explore::default_threads() });
    let levels = pcbcraft::probe::levels(pr.run_s, pr.run_max_s, cores, hurry);
    // Parts on each other: the board is not placed yet, and its figures say little.
    // Those between two locked parts are put so and say nothing of it (GitHub #31).
    let chk = drc::check(&b);
    let fixed = chk.courtyard_fixed(&b);
    let overlaps = chk.count("courtyard") - fixed;
    // The look is one round of VINKA, whichever router was asked for.
    let free = p.router == route::RouterKind::Free;
    if a.has("json") {
        let mut j = pr.to_json();
        if free {
            j.set("router", p.router.name().into());
            j.set("figures_of", route::RouterKind::Grid.name().into());
        }
        j.set("courtyard_overlaps", overlaps.into());
        j.set("courtyard_fixed", fixed.into());
        j.set("placed", (overlaps == 0).into());
        j.set("cores", cores.into());
        j.set("hurry", hurry.into());
        j.set(
            "levels",
            Json::Arr(
                levels
                    .iter()
                    .map(|l| {
                        Json::obj(vec![
                            ("name", l.name.into()),
                            ("what", l.what.into()),
                            ("branches", l.branches.into()),
                            ("generations", l.generations.into()),
                            ("agents", l.agents.into()),
                            ("seconds", l.seconds.round().into()),
                            ("seconds_max", l.seconds_max.round().into()),
                        ])
                    })
                    .collect(),
            ),
        );
        println!("{}", j.pretty());
        return Ok(true);
    }
    print_info(&b);
    if free {
        println!("router     fluva: it has no look of its own yet, the figures, times and levels below are VINKA's");
    }
    println!("probe      {} links, {} of {} layers for signals, wiring at best {:.0} mm", pr.links, pr.signal_layers, pr.layers, pr.wiring_mm);
    println!(
        "           demand {:.1} %, crowding {:.1} cells per net, walled links {}, finest pitch {:.2} mm ({} fine parts)",
        pr.demand * 100.0,
        pr.crowding,
        pr.walled,
        pr.finest_pitch,
        pr.fine_parts
    );
    if pr.run_max_s > 1.5 * pr.run_s + 5.0 {
        println!(
            "           one round {:.2} s here, a whole run {}: the routing alone, and with the rescue of the nets it may leave open ({}; --rescue-seconds sets it)",
            pr.round_s,
            span(pr.run_s, pr.run_max_s),
            if pr.rescue_max_s.is_finite() { format!("at most {}", clock(pr.rescue_max_s)) } else { "no limit".to_string() }
        );
    } else {
        println!("           one round {:.2} s here, a whole run about {}", pr.round_s, clock(pr.run_s));
    }
    if overlaps > 0 {
        println!("placed     not yet: {overlaps} courtyard overlap(s){}. The figures below are for the parts where they stand now; place first (pcbcraft place) and probe again", if fixed == 0 { String::new() } else { format!(", and {fixed} between locked parts or with a locked part the size of the board, which do not count") });
    }
    println!("difficulty {} ({:.2}): an estimate from one round, not a promise", pr.grade(), pr.difficulty);
    for r in &pr.reasons {
        println!("  because  {r}");
    }
    // A board with fine parts, routed with through vias only: what blind ones would change.
    if !p.blind && b.layers.len() >= 4 && pr.fine_parts > 0 {
        if let Some(m) = maker_of(&a)? {
            let stack = pcbcraft::maker::stack_of(&kicad::load(&path)?.1).filter(|st| st.copper_layers() == b.layers.len());
            let lim = pcbcraft::hdi::Limits::of(&m);
            let made = lim.as_ref().and_then(|lim| match &stack {
                Some(st) => pcbcraft::hdi::Structure::parse("", b.layers.len(), Some(st), lim).or_else(|_| pcbcraft::hdi::Structure::parse("no-laser", b.layers.len(), Some(st), lim)).ok().map(|s| (s, None)),
                None => pcbcraft::hdi::stackups_for(&m, b.layers.len(), "").into_iter().next().map(|(st, s)| (s, Some(st.name))),
            });
            match made {
                Some((s, on)) => {
                    let p2 = RouteParams { blind: true, vias: Some(s.clone()), ..p.clone() };
                    let pb = pcbcraft::probe::probe(&b, &p2);
                    println!(
                        "blind      with {}{}: difficulty {} ({:.2}) against {:.2}, walled links {} against {}; quoted as HDI after review: pcbcraft route {} --blind",
                        s.describe(),
                        on.map(|n| format!(" on {} {n}", m.name)).unwrap_or_default(),
                        pb.grade(),
                        pb.difficulty,
                        pr.difficulty,
                        pb.walled,
                        pr.walled,
                        path.display()
                    );
                }
                None if lim.is_some() => println!("blind      the board's build-up takes no laser holes: pcbcraft layers BOARD {} --hdi 1+N+1 writes one that does", b.layers.len()),
                None => {}
            }
        }
    }
    println!("effort     what you can order, on {cores} cores of this machine{}:", if hurry { ", in a hurry" } else { "" });
    let name = path.display();
    for l in &levels {
        let cmd = if l.branches == 1 { format!("pcbcraft route {name}") } else { format!("pcbcraft explore {name} --effort {}{}", l.name, if hurry { " --hurry" } else { "" }) };
        println!("  {:<10} {:>18}  {:>3} branches x {} generation(s), {} assistant(s) on what stays open: {}", l.name, span(l.seconds, l.seconds_max), l.branches, l.generations, l.agents, l.what);
        println!("             {cmd}");
    }
    println!("           add --place to vary the placement too (each branch then also places: longer). Every other");
    println!("           machine running `pcbcraft worker` on a shared queue (--share) shortens the wait.");
    Ok(true)
}

fn print_erc(erc: &pcbcraft::import::Erc, most: usize) {
    let kinds: Vec<String> = erc.kinds.iter().map(|(k, n)| format!("{n} {k}")).collect();
    let warned: Vec<String> = erc.warning_kinds.iter().map(|(k, n)| format!("{n} {k}")).collect();
    println!(
        "erc        {} error(s), {} warning(s){}{}",
        erc.errors.len(),
        erc.warnings,
        if kinds.is_empty() { String::new() } else { format!(": {}", kinds.join(", ")) },
        if warned.is_empty() { String::new() } else { format!("; warnings: {}", warned.join(", ")) }
    );
    for e in erc.errors.iter().take(most) {
        println!("  error    {e}");
    }
    if erc.errors.len() > most {
        println!("  … {} more: pcbcraft erc SCHEMATIC lists them all", erc.errors.len() - most);
    }
}

fn erc_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json"])?;
    let arg = a.pos.first().ok_or("schematic file missing")?;
    // A project of the workspace by its name, or a schematic file.
    let sch = match workspace::find(arg).filter(|_| !Path::new(arg).is_file()) {
        Some(p) => p.schematic.ok_or_else(|| format!("the project {arg} has no schematic"))?,
        None => PathBuf::from(arg),
    };
    let erc = pcbcraft::import::erc(&sch)?;
    if a.has("json") {
        let j = Json::obj(vec![
            ("errors", Json::Arr(erc.errors.iter().map(|e| e.as_str().into()).collect())),
            ("kinds", Json::Arr(erc.kinds.iter().map(|(k, n)| Json::obj(vec![("kind", k.as_str().into()), ("count", (*n).into())])).collect())),
            ("warnings", erc.warnings.into()),
            ("warning_kinds", Json::Arr(erc.warning_kinds.iter().map(|(k, n)| Json::obj(vec![("kind", k.as_str().into()), ("count", (*n).into())])).collect())),
            ("warned", Json::Arr(erc.warned.iter().map(|e| e.as_str().into()).collect())),
        ]);
        println!("{}", j.pretty());
    } else {
        print_erc(&erc, usize::MAX);
        for w in &erc.warned {
            println!("  warning  {w}");
        }
    }
    Ok(erc.errors.is_empty())
}

/// `pcbcraft grow`: a strip of new board put in beside the links that find no way through.
fn grow_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let path = a.board()?;
    let out = a.out(&path)?;
    let (b, mut doc) = kicad::load(&path)?;
    if let Some(why) = pcbcraft::grow::fixed(&b, &doc) {
        return Err(why);
    }
    let bb = b.bbox();
    let by = match (a.get("by"), a.pos.get(1)) {
        (Some(v), _) => pair(v, "--by")?,
        (None, Some(v)) => {
            let k = v.trim_end_matches('%').parse::<f64>().map_err(|_| format!("'{v}' is not a percentage"))? / 100.0;
            pcbcraft::geom::Pt::new(bb.w() * k, bb.h() * k)
        }
        (None, None) => return Err("how much? pcbcraft grow BOARD PERCENT, or --by WIDER,HIGHER in mm".into()),
    };
    let rep = drc::check(&b);
    let open = pcbcraft::cure::cures(&b, &rep).room_links;
    let open = pcbcraft::grow::helped(&b, &open);
    let cuts = pcbcraft::grow::cuts(&b, &open, by);
    if cuts.is_empty() {
        return Err("no straight cut goes across the board clear of its notches, holes, curves and the parts at its edge".into());
    }
    for c in &cuts {
        pcbcraft::grow::cut(&b, &mut doc, c);
        println!("cut        {}", c.words());
    }
    let (nb, doc) = kicad::reparse(&doc, &path)?;
    if !pcbcraft::grow::whole(&b, &nb) {
        return Err("a side of the outline is drawn in a footprint and does not grow: nothing written".into());
    }
    save_over(&nb, &doc, &path, &out, &kicad::SaveOptions::default())?;
    let now = nb.bbox();
    println!("size       {:.1} x {:.1} mm -> {:.1} x {:.1} mm, area {:+.0} %", bb.w(), bb.h(), now.w(), now.h(), 100.0 * (now.area() / bb.area() - 1.0));
    println!("wrote {}", out.display());
    Ok(true)
}

fn move_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["no-planes", "quiet", "no-centre", "blind", "no-route", "no-tighten", "any-angle"])?;
    let path = a.board()?;
    let (mut b, doc) = kicad::load(&path)?;
    let before = b.clone();
    let name = a.pos.get(1).ok_or("which part? pcbcraft move BOARD REF --by DX,DY")?;
    let index = b.parts.iter().position(|p| &p.refdes == name).ok_or_else(|| format!("no part named {name}"))?;
    let from = b.parts[index].pos;
    let to = match (a.get("to"), a.get("by")) {
        (Some(v), _) => pair(v, "--to")?,
        (None, Some(v)) => from + pair(v, "--by")?,
        (None, None) => from,
    };
    let rot = a.num("rot")?.unwrap_or(b.parts[index].rot);
    let p = route_params(&b, &a)?;
    // A board without copper has nothing to give back: the part is only moved.
    let unrouted = a.has("no-route") || (b.tracks.is_empty() && b.vias.is_empty());
    // --swap: the two parts change places in one step, each keeping its own turn.
    let other = match a.get("swap") {
        Some(o) => {
            if a.get("to").is_some() || a.get("by").is_some() || a.get("rot").is_some() {
                return Err("--swap takes no --to, --by or --rot: the two parts take each other's places as they are turned".into());
            }
            Some(b.parts.iter().position(|q| q.refdes == o).ok_or_else(|| format!("--swap {o}: no part by that name"))?)
        }
        None => None,
    };
    let (to, with) = match other {
        Some(o) => (b.parts[o].pos, format!(" (and {} to where {name} stood)", b.parts[o].refdes)),
        None => (to, String::new()),
    };
    let rep = match (other, unrouted) {
        (Some(o), true) => pcbcraft::rework::swap_parts_unrouted(&mut b, index, o)?,
        (Some(o), false) => pcbcraft::rework::swap_parts(&mut b, index, o, &p, &mut |_, _| true)?,
        (None, true) => pcbcraft::rework::move_part_unrouted(&mut b, index, to, rot)?,
        (None, false) => pcbcraft::rework::move_part(&mut b, index, to, rot, &p, &mut |_, _| true)?,
    };
    println!(
        "move       {name} from ({:.2}, {:.2}) to ({:.2}, {:.2}){with}: {} net(s) {}, {} tracks and {} vias taken up, {} and {} laid, {:.1} s",
        from.x,
        from.y,
        to.x,
        to.y,
        rep.nets.len(),
        if unrouted { "left open" } else { "routed again" },
        rep.tracks_removed,
        rep.vias_removed,
        rep.tracks_added,
        rep.vias_added,
        rep.ms as f64 / 1000.0
    );
    if rep.others > 0 {
        println!(
            "  room       {} net(s) not on {name} were taken up and routed again too{}",
            rep.others,
            if rep.widened > 0.0 { format!(": everything within {} mm of it", rep.widened) } else { ": their copper lay where it went".to_string() }
        );
    }
    if !unrouted {
        for (n, k) in &rep.open {
            println!("  failed     {} ({} link(s))", b.net_name(*n), k);
        }
    }
    if !unrouted {
        // What led to the part where it stood, and nowhere now.
        let tidy = drc::drop_dangling(&mut b, &rep.nets);
        if tidy > 0 {
            println!("  tidy       {tidy} track(s) that led nowhere taken up");
        }
    }
    let out = a.out(&path)?;
    if !unrouted {
        pcbcraft::finish::tighten_after(&mut b, &before, &finish_of(&a), false, &|l| println!("{l}"));
    }
    stale_fills(&mut b, &doc, &out);
    save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
    let chk = drc::check(&b);
    print_check(&b, &chk);
    println!("wrote {}", out.display());
    let note = match other {
        Some(o) => format!("{name} and {} changed places", b.parts[o].refdes),
        None => format!("{name} moved"),
    };
    record(&a, &out, &b, &chk, "move", &note, Json::Null)?;
    Ok(rep.open.is_empty())
}

fn silk_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["place", "no-vias", "no-table", "no-habits", "off"])?;
    let few = |v: &[String]| {
        let mut s = v.iter().take(12).cloned().collect::<Vec<_>>().join(" ");
        if v.len() > 12 {
            s.push_str(&format!(" … {} more", v.len() - 12));
        }
        s
    };
    let path = a.board()?;
    let (mut b, mut doc) = kicad::load(&path)?;
    if a.has("off") {
        let n = pcbcraft::silk::strip(&mut doc);
        let (b2, doc2) = kicad::reparse(&doc, &path)?;
        let out = a.out(&path)?;
        save_over(&b2, &doc2, &path, &out, &kicad::SaveOptions::default())?;
        println!("silk       {n} lines, shapes and texts taken off the silkscreen or hidden");
        println!("wrote {}", out.display());
        return Ok(true);
    }
    let min = a.num("min-height")?.unwrap_or(pcbcraft::silk::MIN_HEIGHT);
    if a.has("place") {
        let mut p = pcbcraft::silk::SilkParams {
            min_height: min,
            height: a.num("height")?.unwrap_or(1.0).max(min),
            over_vias: !a.has("no-vias"),
            pad_gap: a.num("pad-gap")?.unwrap_or(0.15),
            leader: a.num("leader")?.unwrap_or(5.0),
            matrix: !a.has("no-table"),
        };
        pcbcraft::habits::apply_silk(&mut p, &habit_options(&a, "silk"))?;
        let plan = pcbcraft::silk::plan(&b, &p);
        pcbcraft::silk::apply(&b, &mut doc, &plan)?;
        println!(
            "silk       {} parts named: {} beside the part, {} with a line, {} in {} table(s); {} left without a name, {} not named at all",
            plan.beside + plan.led + plan.tabled,
            plan.beside,
            plan.led,
            plan.tabled,
            plan.tables.len(),
            plan.omitted.len(),
            plan.skipped
        );
        if !plan.omitted.is_empty() {
            let names: Vec<String> = plan.omitted.iter().map(|&i| b.parts[i].refdes.clone()).collect();
            println!("  no room    {}", few(&names));
        }
        if b.rules.text_height > p.min_height + 1e-9 {
            println!("  note       the project's own rules ask for texts of {} mm or more: KiCad's check will remark on the smaller ones", b.rules.text_height);
        }
        let out = a.out(&path)?;
        save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
        println!("wrote {}", out.display());
        (b, _) = kicad::load(&out)?;
        if !a.has("o") {
            let chk = drc::check(&b);
            save_point(&out, "silk", "texts placed", Json::Null, project::characterize(&b, &chk))?;
        }
    }
    let r = pcbcraft::silk::report(&b, min);
    println!("silk       {} parts: {} reference texts shown, {} hidden, {} parts without one; {} strokes of drawing", b.parts.len(), r.shown, r.hidden, r.none, r.strokes);
    println!("  readable   {} of the {} shown stand clear", r.clean, r.shown);
    if !r.too_small.is_empty() {
        println!("  small      {} below {min} mm: {}", r.too_small.len(), few(&r.too_small));
    }
    if !r.on_pads.is_empty() {
        println!("  on pads    {}: {}", r.on_pads.len(), few(&r.on_pads));
    }
    if !r.on_text.is_empty() {
        let pairs: Vec<String> = r.on_text.iter().map(|(x, y)| format!("{x}/{y}")).collect();
        println!("  on text    {} pairs: {}", pairs.len(), few(&pairs));
    }
    if !r.off_board.is_empty() {
        println!("  off board  {}: {}", r.off_board.len(), few(&r.off_board));
    }
    Ok(true)
}

fn planes_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["list"])?;
    let path = a.board()?;
    let (mut b, mut doc) = kicad::load(&path)?;
    let ranked = pcbcraft::planes::rank(&b);
    println!("planes     nets a plane could carry, the first plane's first:");
    for (i, c) in ranked.iter().take(8).enumerate() {
        println!("  {:>2}  {:<28} {:>4} pads, {:>3} supply pins{}", i + 1, c.name, c.pads, c.power_pins, if c.ground { "  (ground)" } else { "" });
    }
    if ranked.is_empty() {
        println!("  none: no ground or supply net with three pads or more was found");
    }
    // What the inner layers carry now.
    let zone_nets = |l: usize| -> Vec<String> {
        let mut v: Vec<String> = b.zones.iter().filter(|z| z.layers & (1 << l) != 0).map(|z| b.net_name(z.net).to_string()).collect();
        v.sort();
        v.dedup();
        v
    };
    let inner_layers = b.layers.len().saturating_sub(2);
    for (l, name) in b.layers.iter().enumerate().skip(1).take(inner_layers) {
        let nets = zone_nets(l);
        println!("  now      {}: {}", name, if nets.is_empty() { "no zone: free for signals or a plane".to_string() } else { format!("zones of {}", nets.join(", ")) });
    }
    if a.has("list") {
        return Ok(true);
    }
    let islands = a.all("island");
    if !islands.is_empty() {
        return planes_islands(&a, &path, b, doc, &islands);
    }
    let inner = b.layers.len().saturating_sub(2);
    if inner == 0 {
        return Err("a two layer board has no inner layer for a plane: pcbcraft layers BOARD 4 first".into());
    }
    // One plane per net named; --count is for the planes chosen (or a net named once filling more).
    let nets = net_list(&b, &a.all("net"))?;
    let count = a.num("count")?.map(|v| v as usize).unwrap_or(if nets.is_empty() { 2 } else { nets.len() }).min(inner);
    let plan = pcbcraft::planes::plan(&b, count, &nets);
    let rep = pcbcraft::planes::apply(&b, &mut doc, &plan)?;
    for (layer, net, pads) in &rep.made {
        println!("  plane    {layer}: {net} ({pads} pads)");
    }
    for layer in &rep.skipped {
        let l = b.layers.iter().position(|x| x == layer).unwrap_or(0);
        println!("  kept     {layer} has zones of {} already: left as it is", zone_nets(l).join(", "));
    }
    if rep.made.is_empty() {
        return Ok(true);
    }
    // Tracks may lie where the planes now are.
    b.drop_copper();
    let out = a.out(&path)?;
    save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
    println!("wrote {} (tracks removed: route again; KiCad fills the planes, or pcbcraft fab does)", out.display());
    let made: Vec<String> = rep.made.iter().map(|(l, n, _)| format!("{n} on {l}")).collect();
    record(&a, &out, &b, &drc::check(&b), "planes", &format!("planes {}", made.join(", ")), Json::Null)?;
    Ok(true)
}

/// `planes BOARD --island LAYER:NET[:X0,Y0,X1,Y1]...`: islands of supplies on a plane layer
/// (PCB-426), each over the rectangle given or over its net's pads.
fn planes_islands(a: &Args, path: &Path, b: Board, mut doc: kicad::Doc, islands: &[String]) -> Result<bool, String> {
    let mut made: Vec<String> = Vec::new();
    let mut on_layer: HashMap<usize, i64> = HashMap::new();
    for spec in islands {
        let bad = || format!("--island {spec}: LAYER:NET, or LAYER:NET:X0,Y0,X1,Y1 for the rectangle (In2.Cu:+1V35)");
        let mut it = spec.splitn(3, ':');
        let (Some(ln), Some(nn)) = (it.next(), it.next()) else { return Err(bad()) };
        let layer = b.layers.iter().position(|l| l == ln).ok_or_else(|| format!("--island {spec}: no layer {ln} (the board has {})", b.layers.join(", ")))?;
        let net = b.net_id(nn).ok_or_else(|| format!("--island {spec}: no net named '{nn}'"))?;
        let rect = match it.next() {
            None => None,
            Some(r) => {
                let v: Vec<f64> = r.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                if v.len() != 4 {
                    return Err(bad());
                }
                Some([v[0], v[1], v[2], v[3]])
            }
        };
        if b.plane_layer_mask() & (1 << layer) == 0 && !on_layer.contains_key(&layer) {
            println!("  note     {ln} has no plane: an island is taken as its net's plane only on a plane layer; pcbcraft planes BOARD --net NET gives the layer its plane first");
        }
        let after = on_layer.entry(layer).or_insert(0);
        let i = pcbcraft::planes::island(&b, &mut doc, layer, net, rect, *after)?;
        *after += 1;
        println!(
            "  island   {}: {} over ({:.2}, {:.2})–({:.2}, {:.2}), {:.0} % of the board, priority {}; {} of its pads inside{}",
            i.layer,
            i.net,
            i.rect[0],
            i.rect[1],
            i.rect[2],
            i.rect[3],
            i.share * 100.0,
            i.priority,
            i.pads_in,
            if i.pads_out > 0 { format!(", {} outside reach it by tracks", i.pads_out) } else { String::new() }
        );
        if rect.is_none() && i.share > 0.5 {
            println!("  note     the pads of {} spread over most of the board: give the island's rectangle (--island {}:{}:X0,Y0,X1,Y1)", i.net, i.layer, i.net);
        }
        for (n, k) in &i.cut_off {
            println!("  cut off  {k} via(s) of {n} stand in the island and reach its plane there no more: pcbcraft route {} --rest gives them new ones", path.display());
        }
        made.push(format!("{} on {}", i.net, i.layer));
    }
    let out = a.out(path)?;
    save_over(&b, &doc, path, &out, &kicad::SaveOptions::default())?;
    println!("wrote {} (KiCad fills the islands, or pcbcraft fab does; route again for their vias)", out.display());
    let (b2, _) = kicad::load(&out)?;
    record(a, &out, &b2, &drc::check(&b2), "planes", &format!("islands {}", made.join(", ")), Json::Null)?;
    Ok(true)
}

/// Hand a long run to the service of this machine and follow it: what the run says comes out
/// here as it comes, and its exit code is this command's. With `detach` the run is left with the
/// daemon. None when the service cannot be reached: the run is then made here, and not kept.
fn through_daemon(argv: &[String], detach: bool) -> Option<ExitCode> {
    use pcbcraft::service::Client;
    let reach = || -> Result<(Client, u64), String> {
        let c = Client::connect(true)?;
        let id = c.submit(argv, !detach)?;
        Ok((c, id))
    };
    let (c, id) = match reach() {
        Ok(x) => x,
        Err(e) if detach => {
            eprintln!("pcbcraft: {e}");
            return Some(ExitCode::from(2));
        }
        Err(e) => {
            eprintln!("pcbcraft: the service of this machine could not be reached ({e}): the run is made here and not kept");
            return None;
        }
    };
    if detach {
        println!("queued     run #{id}: pcbcraft queue shows the runs, pcbcraft queue wait {id} waits for this one");
        return Some(ExitCode::SUCCESS);
    }
    let mut told = false;
    let mut waiting = |n: usize| {
        if n > 0 && !told {
            told = true;
            eprintln!("queued     run #{id} waits behind {n} other run(s) (pcbcraft queue)");
        }
    };
    match c.follow(id, &mut std::io::stdout(), &mut std::io::stderr(), &mut waiting) {
        Ok(code) => {
            eprintln!("run        #{id} kept by the service (pcbcraft queue show {id})");
            Some(ExitCode::from(code.clamp(0, 255) as u8))
        }
        Err(e) => {
            eprintln!("pcbcraft: {e}");
            Some(ExitCode::from(1))
        }
    }
}

/// `pcbcraft db …`: what pcbcraft-store does, run as a command. The engine has no dependencies;
/// speaking to PostgreSQL takes some, so that is a program of its own beside pcbcraft.
fn db_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::service;
    let exe = service::store_exe().ok_or("pcbcraft-store is neither beside pcbcraft nor on the path (PCBCRAFT_STORE names it): it comes with pcbcraft; sh rakenna.sh builds both")?;
    let store = match std::env::var_os(service::STORE_ENV).filter(|d| !d.is_empty()) {
        Some(d) => std::path::PathBuf::from(d),
        None => service::store_dir(),
    };
    // import takes in the releases of the workspace's projects too: reading a board takes the
    // engine, which pcbcraft-store does not have.
    let import = argv.first().is_some_and(|w| w == "import");
    let has = |f: &str| argv.iter().any(|w| w == f);
    let from = has("--from");
    let (runs, releases) = match (has("--runs"), has("--releases")) {
        (true, false) => (true, false),
        (false, true) => (false, true),
        _ => (true, !from),
    };
    if !import || runs {
        let mut c = std::process::Command::new(&exe);
        c.args(argv.iter().filter(|w| !matches!(w.as_str(), "--runs" | "--releases" | "--replace")));
        service::store_env(&mut c, &store);
        let st = c.status().map_err(|e| format!("{}: {e}", exe.display()))?;
        if !st.success() {
            std::process::exit(st.code().unwrap_or(1));
        }
    }
    if import && releases {
        let mut db = service::db_for_command().ok_or("no database is set: pcbcraft db says where to set one")??;
        let (mut written, mut there, mut failed) = (0, 0, 0);
        for p in pcbcraft::workspace::projects() {
            let Some(board) = p.board else { continue };
            for n in Project::of(&board).revs() {
                let rev = format!("r{n}");
                match pcbcraft::release::to_database(&mut db, &board, &rev, has("--replace")) {
                    Ok(true) => {
                        written += 1;
                        println!("release    {} {rev} kept", p.name);
                    }
                    Ok(false) => there += 1,
                    Err(e) => {
                        failed += 1;
                        println!("release    {} {rev} not kept: {e}", p.name);
                    }
                }
            }
        }
        println!("releases   {written} kept, {there} there already{}", if failed > 0 { format!(", {failed} not kept") } else { String::new() });
        if failed > 0 {
            std::process::exit(1);
        }
    }
    Ok(true)
}

fn daemon_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::service;
    let a = Args::parse(argv, &["view-only"])?;
    match a.pos.first().map(String::as_str) {
        Some("stop") => {
            service::Client::connect(false)?.stop()?;
            println!("daemon     stopped");
            return Ok(true);
        }
        Some("status") => {
            let c = service::Client::connect(false)?;
            let h = c.health()?;
            let n = |k: &str| h.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
            println!(
                "daemon     at {}, version {}{}: {} running, {} queued, room for {} side by side",
                c.addr,
                h.get("version").and_then(|v| v.as_str()).unwrap_or("?"),
                if h.get("stale").and_then(|v| v.as_bool()) == Some(true) { " (a newer pcbcraft is on disk: it makes way when nothing runs)" } else { "" },
                n("running"),
                n("queued"),
                n("capacity")
            );
            println!("           store {}", service::store_dir().display());
            if let Ok(o) = c.flags() {
                let m = |k: &str| o.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
                println!(
                    "           flagged boards (pcbcraft optimise): {}, {} at work on the cores to spare, room for {} more ({}, {:.0} % of the cores, {:.1} busy in all)",
                    o.get("flags").map(|f| f.as_arr().len()).unwrap_or(0),
                    m("working"),
                    m("room"),
                    if o.get("night").and_then(|v| v.as_bool()) == Some(true) { "night" } else { "day" },
                    100.0 * m("share"),
                    m("load")
                );
                // The machine's own share may be nothing while others work for it.
                let lent: f64 = o.get("helpers").map(|h| h.as_arr().iter().filter_map(|x| x.get("working").and_then(|v| v.as_f64())).sum()).unwrap_or(0.0);
                if m("working") == 0.0 && lent > 0.0 {
                    println!(
                        "           only the machines that lend their cores work on them now ({lent:.0} trial(s)){}",
                        if m("room") == 0.0 { ": this machine has no cores to spare at this hour with what else runs on it" } else { "" }
                    );
                }
                for l in lender_lines(&o) {
                    println!("{l}");
                }
            }
            return Ok(true);
        }
        Some(w) => return Err(format!("daemon {w}: pcbcraft daemon, daemon status or daemon stop")),
        None => {}
    }
    // The daemon of the user's own store is the installed pcbcraft's: a build of a working copy
    // runs one in a store of its own.
    let me = std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| e.to_string())?;
    let installed = service::daemon_exe()?;
    if installed != me {
        return Err(format!(
            "the daemon of {} is the installed pcbcraft ({}), not this one ({}): a build to try runs its own with PCBCRAFT_SERVICE=FOLDER (and PCBCRAFT_DAEMON=127.0.0.1:PORT), or PCBCRAFT_NO_DAEMON=1; {} names another to be the machine's",
            service::store_dir().display(),
            installed.display(),
            me.display(),
            service::DAEMON_EXE_ENV
        ));
    }
    let mut o = service::Options::new();
    if let Some(d) = a.get("store") {
        o.store = PathBuf::from(d);
    }
    // The store's settings first, then what this command line says.
    o.take_settings()?;
    if let Some(l) = a.get("listen") {
        o.listen = l.to_string();
    }
    if let Some(n) = a.num("jobs")? {
        o.capacity = (n as usize).max(1);
    }
    o.hosts.extend(a.all("host").iter().map(|s| s.to_string()));
    o.view_only |= a.has("view-only");
    if let Some(u) = a.get("user-header") {
        o.user_header = Some(u.to_string());
    }
    // What the page may set when it makes a run again: the command's options, less those that
    // name a file or belong to the command line.
    for cmd in ["route", "place"] {
        let not = ["svg", "record", "o", "m", "help", "quiet", "json", "queue", "no-daemon", "share"];
        let opts: Vec<String> = known_options(cmd).unwrap_or_default().into_iter().filter(|k| !not.contains(&k.as_str())).collect();
        o.again.push((cmd.to_string(), opts));
    }
    println!("daemon     pcbcraft {} listening on http://{}, {} run(s) side by side, store {}", env!("CARGO_PKG_VERSION"), o.listen, o.capacity, o.store.display());
    service::run(o)?;
    println!("daemon     stopped");
    Ok(true)
}

/// The board a run was about: the file it read, by its name.
fn run_board(j: &Json) -> String {
    pcbcraft::service::board_of(j)
}

/// A figure of the board a run left, by its name in the record.
fn run_figure(j: &Json, key: &str) -> Option<f64> {
    j.get("record")?.get("results")?.as_arr().last()?.get("metrics")?.get(key)?.as_f64()
}

/// One line of a run for the list: what it is, how it stands, how its board measures.
fn run_line(j: &Json) -> String {
    let s = |k: &str| j.get(k).and_then(|v| v.as_str()).unwrap_or("");
    let argv: Vec<&str> = j.get("argv").map(|a| a.as_arr().iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
    let board = run_board(j);
    let n = |k: &str| run_figure(j, k);
    let figures = match (n("unconnected_links"), n("vias"), n("track_mm")) {
        (Some(o), Some(v), Some(t)) => format!("open {o:.0}, vias {v:.0}, {t:.0} mm"),
        _ => String::new(),
    };
    let state = match (s("state"), j.get("ahead").and_then(|v| v.as_f64())) {
        ("queued", Some(a)) if a > 0.0 => format!("queued ({a:.0} before)"),
        (st, _) => st.to_string(),
    };
    let secs = j.get("seconds").and_then(|v| v.as_f64()).map(|x| format!("{x:.0} s")).unwrap_or_default();
    let line = format!("#{:<5} {:<19} {:<8} {:<28} {:<34} {:>7}  {}  {}", j.get("id").and_then(|v| v.as_f64()).unwrap_or(0.0), state, argv.first().copied().unwrap_or(""), board, figures, secs, s("queued"), s("who"));
    if s("note").is_empty() { line } else { format!("{line}  ({})", s("note")) }
}

/// `pcbcraft queue add BOARD|FOLDER... [--note TEXT] -- route|place [options]`: one run for
/// every board, left with the daemon as a batch. The boards the runs write stay in the store.
fn queue_add(argv: &[String]) -> Result<bool, String> {
    const HOW: &str = "pcbcraft queue add BOARD|FOLDER... [--note TEXT] [--idle] -- route [options]: the boards first, then -- and the command every one of them is run with (route or place)";
    let cut = argv.iter().position(|w| w == "--").ok_or(HOW)?;
    let (a, cmd) = (Args::parse(&argv[..cut], &["idle"])?, &argv[cut + 1..]);
    if !matches!(cmd.first().map(String::as_str), Some("route" | "place")) {
        return Err(HOW.into());
    }
    if let Some(wrong) = unknown_option(&cmd[0], &cmd[1..]) {
        return Err(wrong);
    }
    if cmd.iter().any(|w| w == "-o") {
        return Err("no -o here: the boards these runs write stay with the service, and pcbcraft queue take N BOARD takes the one you pick".into());
    }
    let mut boards: Vec<String> = Vec::new();
    for w in &a.pos {
        let p = Path::new(w);
        if p.is_dir() {
            let mut inside: Vec<String> = std::fs::read_dir(p)
                .map_err(|e| format!("{w}: {e}"))?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|f| f.is_file() && f.extension().is_some_and(|x| x == "kicad_pcb"))
                .map(|f| f.to_string_lossy().to_string())
                .collect();
            if inside.is_empty() {
                return Err(format!("{w}: no board (.kicad_pcb) in that folder"));
            }
            inside.sort();
            boards.extend(inside);
        } else if p.is_file() || workspace::find(w).is_some() {
            boards.push(w.clone());
        } else {
            return Err(format!("{w}: no such board, folder of boards or project"));
        }
    }
    if boards.is_empty() {
        return Err(HOW.into());
    }
    let c = pcbcraft::service::Client::connect(true)?;
    let (mut batch, mut last) = (0, 0);
    for b in &boards {
        let mut run = vec![cmd[0].clone(), b.clone()];
        run.extend(cmd[1..].iter().cloned());
        last = c.submit_kept(&run, batch, a.get("note").unwrap_or(""), a.has("idle"))?;
        if batch == 0 {
            batch = last;
        }
    }
    println!("queued     {} run(s), #{batch} to #{last}, as batch {batch}{}", boards.len(), if a.has("idle") { ", for spare time: one core each, at the lowest priority, while the hour's share of the cores is free" } else { "" });
    println!("           pcbcraft queue wait --batch {batch} waits for them, pcbcraft queue --rank --batch {batch} sets them in order,");
    println!("           pcbcraft queue take N BOARD makes the board run N wrote the board BOARD");
    Ok(true)
}

/// `pcbcraft queue take N BOARD` or `take N -o FILE`: the board run N wrote, out of the store.
/// Over a board of the workspace it goes as any command's result does: what was there is kept
/// as a restore point, and the new board is a point with the run's parameters and figures.
fn queue_take(c: &pcbcraft::service::Client, id: u64, argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let j = c.job(id)?;
    let rec = j.get("record");
    let sha = rec
        .and_then(|r| r.get("outputs"))
        .and_then(|o| o.as_arr().iter().rev().find(|f| f.get("role").and_then(|r| r.as_str()) == Some("board")))
        .and_then(|f| f.get("sha256"))
        .and_then(|v| v.as_str())
        .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| format!("run #{id} left no board (pcbcraft queue show {id})"))?;
    let store = pcbcraft::service::Store { dir: pcbcraft::service::store_dir() };
    let text = std::fs::read_to_string(store.blob_path(sha)).map_err(|e| format!("run #{id}: the store no longer holds its board ({e})"))?;
    let out = match (a.pos.first(), a.get("o")) {
        (Some(_), _) => a.out(&a.board()?)?,
        (None, Some(o)) => PathBuf::from(o),
        (None, None) => return Err(format!("pcbcraft queue take {id} BOARD makes it the board BOARD (a project of the workspace), take {id} -o FILE writes it to a file")),
    };
    // The board is read by the rules it was made under: those beside the file it becomes, or,
    // for a file that has none, those the run read.
    let read = |role: &str| {
        rec.and_then(|r| r.get("inputs"))
            .and_then(|i| i.as_arr().iter().find(|f| f.get("role").and_then(|r| r.as_str()) == Some(role)))
            .and_then(|f| f.get("sha256"))
            .and_then(|v| v.as_str())
            .and_then(|sha| std::fs::read_to_string(store.blob_path(sha)).ok())
    };
    let beside = |ext: &str, role: &str| std::fs::read_to_string(out.with_extension(ext)).ok().or_else(|| read(role));
    let (b, doc) = kicad::from_texts(&text, beside("kicad_pro", "project").as_deref(), beside("kicad_dru", "rules").as_deref())?;
    save_over(&b, &doc, &out, &out, &kicad::SaveOptions::default())?;
    println!("wrote {}", out.display());
    let rep = drc::check(&b);
    print_check(&b, &rep);
    if !a.has("o") {
        let last = rec.and_then(|r| r.get("results")).and_then(|r| r.as_arr().last().cloned());
        let part = |k: &str| last.as_ref().and_then(|r| r.get(k)).cloned().unwrap_or_else(|| Json::obj(vec![]));
        let stage = last.as_ref().and_then(|r| r.get("stage")).and_then(|s| s.as_str()).unwrap_or("route").to_string();
        save_point(&out, &stage, a.get("m").unwrap_or(&format!("run #{id} of the service")), part("params"), part("metrics"))?;
    }
    Ok(true)
}

fn queue_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::service::Client;
    if argv.first().is_some_and(|w| w == "add") {
        return queue_add(&argv[1..]);
    }
    let number = |w: Option<&String>| -> Result<u64, String> { w.and_then(|n| n.trim_start_matches('#').parse().ok()).ok_or_else(|| "which run? its number, as pcbcraft queue lists them".to_string()) };
    if argv.first().is_some_and(|w| w == "take") {
        return queue_take(&Client::connect(false)?, number(argv.get(1))?, &argv[2..]);
    }
    let a = Args::parse(argv, &["json", "all", "rank"])?;
    let c = Client::connect(false)?;
    let in_batch = |j: &Json, b: f64| j.get("batch").and_then(|v| v.as_f64()) == Some(b);
    match a.pos.first().map(String::as_str) {
        None | Some("list") => {
            let wide = a.has("all") || a.has("rank") || a.has("board") || a.has("batch");
            // A batch or a board is looked for in the whole store: a night of short runs may
            // have put thousands of runs after it.
            let (batch, board) = (a.num("batch")?.map(|b| b as u64), a.get("board"));
            let mut jobs = if batch.is_some() || board.is_some() { c.jobs_of(1000, batch, board)? } else { c.jobs(if wide { 1000 } else { 300 })? };
            let capped = jobs.len() >= 1000;
            // --batch N: the runs queued together with queue add.
            if let Some(b) = a.num("batch")? {
                jobs.retain(|j| in_batch(j, b));
            } else if !a.has("all") && !a.has("rank") {
                // The branches of an explore are listed with their batch, not among the runs
                // a person made.
                jobs.retain(|j| j.get("parent").and_then(|p| p.as_f64()).is_none());
            }
            if !wide {
                // The newest twenty.
                jobs.truncate(20);
            }
            // --board NAME: the runs of one board, by the name of its file (with or without .kicad_pcb).
            if let Some(b) = a.get("board") {
                jobs.retain(|j| run_board(j) == b || run_board(j).strip_suffix(".kicad_pcb") == Some(b));
            }
            // --rank: the runs that left a board, the best first: open links, faults, the style
            // (whole points, best first; runs from before it have none), vias, copper.
            if a.has("rank") {
                jobs.retain(|j| run_figure(j, "unconnected_links").is_some());
                let key = |j: &Json| {
                    let n = |k: &str| run_figure(j, k).unwrap_or(0.0);
                    (n("unconnected_links"), n("clearance") + n("edge") + n("keepout") + n("via_pad") + n("hole_to_hole"), -run_figure(j, "style").unwrap_or(0.0).round(), n("vias"), n("track_mm"))
                };
                jobs.sort_by(|x, y| key(x).partial_cmp(&key(y)).unwrap_or(std::cmp::Ordering::Equal));
                jobs.truncate(a.num("top")?.map(|n| n as usize).unwrap_or(10).max(1));
                // Printed in this order: the list below turns its own around.
                jobs.reverse();
            }
            if a.has("json") {
                if a.has("rank") {
                    jobs.reverse();
                }
                println!("{}", Json::Arr(jobs).pretty());
                return Ok(true);
            }
            if jobs.is_empty() {
                match (batch, board) {
                    (Some(b), _) => println!("queue      no run of batch {b}{} that left a board{}", board.map(|n| format!(" on {n}")).unwrap_or_default(), if a.has("rank") { "" } else { " or is queued" }),
                    (None, Some(n)) => println!("queue      no run of {n}{}", if a.has("rank") { " that left a board" } else { "" }),
                    (None, None) => println!("queue      no runs yet"),
                }
            } else if capped && !a.has("rank") {
                println!("queue      the newest 1000; --batch N or --board NAME reach older ones");
            }
            for j in jobs.iter().rev() {
                println!("{}", run_line(j));
            }
            Ok(true)
        }
        Some("show") => {
            let j = c.job(number(a.pos.get(1))?)?;
            if a.has("json") {
                println!("{}", j.pretty());
                return Ok(true);
            }
            println!("{}", run_line(&j));
            let s = |k: &str| j.get(k).and_then(|v| v.as_str()).unwrap_or("");
            let argv: Vec<&str> = j.get("argv").map(|x| x.as_arr().iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
            println!("  command    pcbcraft {}", argv.join(" "));
            println!("  in         {}", s("cwd"));
            println!("  times      queued {}, started {}, ended {}", s("queued"), s("started"), s("ended"));
            if let Some(rec) = j.get("record") {
                for (list, word) in [("inputs", "read"), ("outputs", "wrote")] {
                    for f in rec.get(list).map(|x| x.as_arr()).unwrap_or_default() {
                        let g = |k: &str| f.get(k).and_then(|v| v.as_str()).unwrap_or("");
                        println!("  {word:<10} {:<10} {}  ({})", g("role"), g("path"), &g("sha256")[..12.min(g("sha256").len())]);
                    }
                }
                for r in rec.get("results").map(|x| x.as_arr()).unwrap_or_default() {
                    println!("  {:<10} parameters {}", r.get("stage").and_then(|v| v.as_str()).unwrap_or(""), r.get("params").map(|p| p.write()).unwrap_or_default());
                    println!("  {:<10} figures    {}", "", r.get("metrics").map(|p| p.write()).unwrap_or_default());
                }
            }
            Ok(true)
        }
        Some("log") => {
            let id = number(a.pos.get(1))?;
            print!("{}", c.text(id, "out")?);
            eprint!("{}", c.text(id, "err")?);
            Ok(true)
        }
        Some("wait") => {
            // The runs named, or every run not yet over.
            let ids: Vec<u64> = if let Some(b) = a.num("batch")? {
                c.jobs(1000)?.iter().rev().filter(|j| in_batch(j, b)).filter_map(|j| j.get("id").and_then(|v| v.as_f64())).map(|n| n as u64).collect()
            } else if a.pos.len() > 1 {
                a.pos[1..].iter().map(|w| number(Some(w))).collect::<Result<_, _>>()?
            } else {
                c.jobs(1000)?.iter().rev().filter(|j| matches!(j.get("state").and_then(|s| s.as_str()), Some("queued" | "running"))).filter_map(|j| j.get("id").and_then(|v| v.as_f64())).map(|n| n as u64).collect()
            };
            let mut good = true;
            for id in ids {
                let code = c.follow(id, &mut std::io::sink(), &mut std::io::sink(), &mut |_| {})?;
                println!("{}", run_line(&c.job(id)?));
                good &= code == 0;
            }
            Ok(good)
        }
        Some("cancel") => {
            let id = number(a.pos.get(1))?;
            if c.cancel(id)? {
                println!("queue      run #{id} is being ended");
                Ok(true)
            } else {
                Err(format!("run #{id} is not waiting or running"))
            }
        }
        Some(w) => Err(format!("queue {w}: pcbcraft queue, queue add BOARD... -- route, queue show N, queue log N, queue wait [N]..., queue take N BOARD, queue cancel N")),
    }
}

/// The machines that lend their cores to the daemon, a line each, as the daemon tells them.
fn lender_lines(j: &Json) -> Vec<String> {
    let helpers = j.get("helpers").map(|h| h.as_arr().to_vec()).unwrap_or_default();
    let mut out = Vec::new();
    for h in &helpers {
        let s = |k: &str| h.get(k).and_then(|v| v.as_str()).unwrap_or("");
        let n = |k: &str| h.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
        let silent = n("silent");
        out.push(format!(
            "  lends      {:<14} {}-{}, {} cores, pcbcraft {}: {} trial(s) at work, {} done, {} given back undone{}{}",
            s("name"),
            s("os"),
            s("arch"),
            n("cores"),
            s("build"),
            n("working"),
            n("done"),
            n("failed"),
            if s("said").is_empty() { String::new() } else { format!(" (the last: {})", s("said")) },
            if silent > 60.0 { format!("; not heard of for {}", if silent > 7200.0 { format!("{:.0} h", silent / 3600.0) } else { format!("{:.0} min", silent / 60.0) }) } else { String::new() }
        ));
    }
    if helpers.is_empty() && j.get("lending").and_then(|v| v.as_bool()) == Some(true) {
        out.push("  lends      no other machine yet: pcbcraft lend ADDR --key KEY on one that has cores to spare".into());
    }
    out
}

/// `pcbcraft lend [ADDR]`: this machine's spare cores work for the daemon of another.
fn lend_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::lend;
    let a = Args::parse(argv, &["follow"])?;
    let mut o = lend::Options::new();
    let store = a.get("store").map(PathBuf::from).unwrap_or_else(pcbcraft::service::store_dir);
    o.dir = store.join("lend");
    o.take_settings(&store)?;
    if let Some(to) = a.pos.first() {
        o.to = to.clone();
    }
    if let Some(k) = a.get("key").map(str::to_string).or_else(|| std::env::var("PCBCRAFT_LEND_KEY").ok().filter(|k| !k.is_empty())) {
        o.key = k;
    }
    if let Some(n) = a.get("name") {
        o.name = n.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')).take(40).collect();
    }
    if let Some(n) = a.num("jobs")? {
        o.jobs = Some(n as usize);
    }
    if let Some(n) = a.num("min-free")? {
        o.min_free = n.max(0.0) as u64;
    }
    if let Some(n) = a.get("night") {
        o.hours = pcbcraft::optimise::Hours::from_json(&Json::obj(vec![("night", n.into()), ("night_share", o.hours.night_share.into()), ("day_share", o.hours.day_share.into())]))?;
    }
    if let Some(v) = a.num("night-share")? {
        o.hours.night_share = v.clamp(0.0, 1.0);
    }
    if let Some(v) = a.num("day-share")? {
        o.hours.day_share = v.clamp(0.0, 1.0);
    }
    o.follow |= a.has("follow");
    if o.to.is_empty() {
        return Err("lend: which daemon are the cores lent to? pcbcraft lend HOST:PORT --key KEY, or \"lend\": {\"to\": \"HOST:PORT\", \"key\": \"KEY\"} in the settings.json of the store here".into());
    }
    if o.name.is_empty() {
        return Err("lend: --name is what this machine is called at the daemon: letters, digits, . - _".into());
    }
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    println!(
        "lend       {}: the cores to spare here work for the daemon at {}: {:.0} % of the {cores} from {} to {}, {:.0} % otherwise, less what else keeps the machine busy{}{}",
        o.name,
        o.to,
        100.0 * o.hours.night_share,
        o.hours.night.0,
        o.hours.night.1,
        100.0 * o.hours.day_share,
        o.jobs.map(|j| format!(", {j} trial(s) at once at the most")).unwrap_or_default(),
        if o.follow { "; the daemon's pcbcraft is taken when it is another build" } else { "" }
    );
    // Where this pcbcraft is, asked now: once another file has taken its place, Linux no longer
    // names the path it was started from.
    let me = match &o.exe {
        Some(e) => e.clone(),
        None => std::env::current_exe().map_err(|e| e.to_string())?,
    };
    o.exe = Some(me.clone());
    let stop = std::sync::atomic::AtomicBool::new(false);
    let tally = pcbcraft::lend::run(&o, &stop, &|msg| println!("{} {msg}", project::now_iso()))?;
    // The daemon's pcbcraft took the place of this one: go on as that, with the same words.
    if let Some(build) = tally.followed {
        let mut c = std::process::Command::new(&me);
        c.args(std::env::args_os().skip(1)).env("PCBCRAFT_LEND_FOLLOWED", build);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            return Err(format!("the new pcbcraft could not be started: {}", c.exec()));
        }
        // Where one process cannot become another, the new one is started and this one ends.
        #[cfg(not(unix))]
        c.spawn().map_err(|e| format!("the new pcbcraft could not be started: {e}"))?;
    }
    Ok(true)
}

fn worker_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["once", "clean"])?;
    let remote = a.pos.first().ok_or("worker: which git remote holds the queue?")?;
    let q = pcbcraft::share::Queue::open(remote)?;
    if a.has("clean") {
        println!("worker     {} refs taken out of the queue at {remote}", q.remove(None)?);
        return Ok(true);
    }
    q.sync()?;
    let opts = pcbcraft::share::WorkOptions {
        threads: a.num("jobs")?.map(|v| v as usize).unwrap_or_else(explore::default_threads).max(1),
        poll: a.num("poll")?.unwrap_or(15.0).max(1.0) as u64,
        idle: a.num("idle")?,
        only: None,
        once: a.has("once"),
        help: false,
        stale: a.num("stale")?.unwrap_or(900.0) as u64,
    };
    println!(
        "worker     {} on {remote}: {} job(s) at a time{}",
        q.id,
        opts.threads,
        opts.idle.map(|l| format!(", only while the machine is otherwise under load {l}")).unwrap_or_default()
    );
    let stop = std::sync::atomic::AtomicBool::new(false);
    pcbcraft::share::work(&std::sync::Mutex::new(q), &opts, &stop, &|msg| println!("{} {msg}", project::now_iso()));
    Ok(true)
}

fn place_params(b: &Board, a: &Args) -> Result<PlaceParams, String> {
    let mut p = match a.get("style") {
        Some(s) => PlaceParams::style(s).ok_or_else(|| format!("--style: one of {}", place::STYLES.join(", ")))?,
        None => PlaceParams::default(),
    };
    if let Some(v) = a.num("group")? {
        p.group_weight = v;
    }
    if let Some(v) = a.num("tie")? {
        p.tie_weight = v;
    }
    if let Some(v) = a.num("align")? {
        p.align_weight = v;
    }
    if let Some(v) = a.num("shy")? {
        p.shy = v;
    }
    if let Some(v) = a.num("seed")? {
        p.seed = v as u64;
    }
    if let Some(v) = a.num("effort")? {
        p.effort = v;
    }
    if let Some(v) = a.num("spacing")? {
        p.spacing = v;
    }
    if let Some(v) = a.num("snap")? {
        p.snap = v.max(0.0);
    }
    if let Some(v) = a.num("utilization")? {
        p.utilization = v;
    }
    if let Some(v) = a.num("aspect")? {
        p.aspect = v;
    }
    if let Some(v) = a.get("size") {
        let (w, h) = v.split_once('x').ok_or("--size wants WxH in mm, for example 80x50")?;
        p.size = Some((w.parse().map_err(|_| "--size: bad width")?, h.parse().map_err(|_| "--size: bad height")?));
    }
    if let Some(v) = a.num("corner")? {
        if v < 0.0 {
            return Err("--corner wants a radius in mm, 0 for sharp corners".into());
        }
        p.corner = Some(v);
    }
    p.rotate = !a.has("no-rotate");
    p.fit = a.has("fit");
    p.weak_nets = b.zone_nets();
    Ok(p)
}

fn place_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["fit", "no-rotate", "quiet", "no-habits", "clear-copper", "free-rf", "from-here", "gpu", "loose-rows", "loose-zones", "anyway"])?;
    if !a.has("gpu") {
        if let Some(o) = ["cands", "gens", "charge", "net-charge", "angle", "settle", "halo", "loose-rows", "loose-zones", "anyway"].into_iter().find(|o| a.has(o)) {
            return Err(format!("--{o} is for placing on the GPU: give --gpu with it"));
        }
    } else if let Some(o) = ["make-room", "area", "from-here", "size", "utilization", "aspect", "spacing", "style", "group", "tie", "align", "shy", "effort", "no-rotate"].into_iter().find(|o| a.has(o)) {
        return Err(format!("--{o} is the processor's placer's: it does not go with --gpu (which takes --cands, --gens, --seed, --snap and --fit, and the trials --charge, --net-charge, --angle, --settle and --halo)"));
    }
    trials(&a, true)?;
    let source = a.board()?;
    let mut turned = None;
    let (mut b, doc) = match a.get("sides") {
        Some("front") => {
            // KiCad turns the parts into a copy next to the board; the copy is what gets placed.
            let tmp = source.with_extension("front.kicad_pcb");
            let n = pcbcraft::fab::parts_to_front(&source, &tmp)?;
            let pro = source.with_extension("kicad_pro");
            if pro.exists() {
                let _ = std::fs::copy(&pro, tmp.with_extension("kicad_pro"));
            }
            let loaded = kicad::load(&tmp);
            for f in [tmp.clone(), tmp.with_extension("kicad_pro"), tmp.with_extension("kicad_prl")] {
                let _ = std::fs::remove_file(f);
            }
            turned = Some(n);
            loaded?
        }
        Some("keep") | None => kicad::load(&source)?,
        Some(other) => return Err(format!("--sides: front or keep, not '{other}'")),
    };
    if let Some(n) = turned {
        println!("sides      {n} parts brought from the back to the front");
    }
    learn_from_schematic(&mut b, &source);
    let mut p = place_params(&b, &a)?;
    pcbcraft::habits::apply_place(&mut p, &habit_options(&a, "place"))?;
    let board_path = a.board()?;
    let out = a.out(&board_path)?;
    // --make-room IC4,IC7: room by those chips on a board placed (and routed) already. The small
    // parts within --radius of them, and those waiting beside the board, are free for this run;
    // every other part stays where it is, and only the copper at the freed parts' pads is taken up.
    let say = |line: String| println!("{line}");
    // --from-here: the same, round the parts that stand in one another's way, on a board placed
    // near a fit already (by hand, or from an earlier revision).
    let from_here = a.has("from-here");
    // --area X0,Y0,X1,Y1: the same, for the small parts standing in that rectangle (a crowded
    // cell that check --hot names), each put back by the pin it serves (GitHub #13).
    let area = a.get("area").map(pcbcraft::room::parse_area).transpose()?;
    let making = match a.get("make-room") {
        None if !from_here && area.is_none() => None,
        list => {
            let chips = match list {
                Some(list) => pcbcraft::room::chips_named(&b, list)?,
                None => pcbcraft::room::all_chips(&b),
            };
            let m = pcbcraft::room::MakeRoom { chips, radius: a.num("radius")?.unwrap_or(if from_here { 2.0 } else { 8.0 }), reach: a.num("reach")?.unwrap_or(15.0), clear_copper: a.has("clear-copper"), free_rf: a.has("free-rf"), from_here: from_here && list.is_none() && area.is_none(), area: if list.is_none() { area } else { None } };
            let freed = pcbcraft::room::free_parts(&mut b, &m, &say)?;
            Some((m, freed))
        }
    };
    if making.is_none() {
        b.drop_copper();
    }
    let had_outline = !b.edges.is_empty();
    let old_outline = b.bbox();
    print_info(&b);
    // The parts are placed inside the outline there is: say how full it is before the work.
    if had_outline && !p.fit && p.size.is_none() {
        print_fill(&b);
    }
    note_rules(&board_path);
    if let Some((m, freed)) = making {
        // Not annealed: each freed part, one at a time, on the nearest place that fits by its pin.
        let t0 = std::time::Instant::now();
        let (placed, missed) = pcbcraft::room::place_freed(&mut b, &m, freed, &say);
        // --snap given outright: every part not locked onto the routing grid, those that stayed too.
        if let Some(g) = a.num("snap")?.filter(|g| *g > 0.0) {
            for l in place::snap_lines(&place::snap_to_grid(&mut b, g, None), g) {
                println!("{l}");
            }
        }
        save_over(&b, &doc, &board_path, &out, &kicad::SaveOptions::default())?;
        let chk = drc::check(&b);
        let fixed = chk.courtyard_fixed(&b);
        println!("place      {placed} part(s) placed again in {:.1} s, {} left; courtyard overlaps {}{}, clearance {}", t0.elapsed().as_secs_f64(), missed.len(), chk.count("courtyard"), fixed_note(fixed), chk.count("clearance"));
        println!("next       pcbcraft route {} --link open lays what the freed parts left open", out.display());
        println!("wrote {}", out.display());
        let what = match (a.get("make-room"), a.get("area")) {
            (Some(l), _) => format!("make room by {l}"),
            (None, Some(r)) => format!("make room in {r}"),
            _ => "make legal from here".to_string(),
        };
        record(&a, &out, &b, &chk, "place", &what, Json::Null)?;
        return Ok(missed.is_empty() && chk.count("courtyard") == fixed);
    }
    let quiet = a.has("quiet");
    if a.has("gpu") {
        return place_on_gpu(&a, b, &doc, &p, &board_path, &out, had_outline);
    }
    let mut rec = Recorder::new(a.get("record"), &b)?;
    let rep = place::place(&mut b, &p, &mut |pb, st| {
        rec.event(|| pcbcraft::scene::place_event(pb, st));
        if !quiet && st.step % 20 == 0 {
            println!(
                "  anneal   {:>3}/{}: wiring {:>8.1} mm, overlap {:>8.1} mm2, accepted {:>3.0} %",
                st.step,
                st.steps,
                st.wire,
                st.overlap,
                st.accepted * 100.0
            );
        }
        true
    });
    println!(
        "place      {} parts placed, {} fixed, wiring {:.1} -> {:.1} mm, overlap {:.2} mm2, board {:.1} x {:.1} mm, {:.1} s",
        rep.movable,
        rep.fixed,
        rep.wire_before,
        rep.wire_after,
        rep.overlap,
        rep.region.w(),
        rep.region.h(),
        rep.ms as f64 / 1000.0
    );
    if rep.small > 0 {
        println!("tidiness   {} of {} small parts stand in line with a neighbour", rep.in_line, rep.small);
    }
    if rep.wished > 0 {
        println!("apart      {} of {} pairs of parts that wish to stand apart do", rep.wished - rep.close, rep.wished);
    }
    if rep.homed > 0 {
        println!("areas      {} of {} part(s) stand in the rule area named for them", rep.homed - rep.astray.len(), rep.homed);
        for (r, a) in &rep.astray {
            println!("  warning  {r} stands outside {a}, the area named for it: give it room there, or move it by hand and lock it");
        }
    }
    for l in place::snap_lines(&rep.snapped, p.snap) {
        println!("{l}");
    }
    let opts = kicad::SaveOptions { outline: rep.outline };
    if let Some(o) = &opts.outline {
        let r = o.bb;
        if had_outline {
            println!(
                "outline    replaced: was {:.1} x {:.1} mm, now {:.1} x {:.1} mm ({}); leave out --fit and --size to keep it",
                old_outline.w(),
                old_outline.h(),
                r.w(),
                r.h(),
                if p.fit { "--fit" } else { "--size" }
            );
        } else {
            println!("outline    drawn: {:.1} x {:.1} mm (the board had none)", r.w(), r.h());
        }
        println!("{}", corner_line(o, p.corner));
    }
    save_over(&b, &doc, &board_path, &out, &opts)?;
    let chk = drc::check(&b);
    println!("check      courtyard overlaps {}{}, airwires {:.1} mm", chk.count("courtyard"), fixed_note(chk.courtyard_fixed(&b)), b.airwire_length());

    if let Some(f) = a.get("svg") {
        std::fs::write(f, svg::render(&b, &chk.airwires)).map_err(|e| format!("{f}: {e}"))?;
    }
    print_memory(None);
    println!("wrote {}", out.display());
    let mut m = project::characterize(&b, &chk);
    m.set("seconds", ((rep.ms as f64 / 100.0).round() / 10.0).into());
    if a.has("o") {
        pcbcraft::service::note_result("place", &place_params_json(&p), &m);
    } else {
        save_point(&out, "place", a.get("m").unwrap_or(""), place_params_json(&p), m)?;
    }
    Ok(rep.overlap < 1e-6)
}

/// `place --gpu`: many placements at once from random starts on this machine's GPU, the best one
/// made free of overlap, snapped and written as the processor's would be.
fn place_on_gpu(a: &Args, mut b: Board, doc: &kicad::Doc, p: &place::PlaceParams, path: &std::path::Path, out: &std::path::Path, had_outline: bool) -> Result<bool, String> {
    let quiet = a.has("quiet");
    let cands = a.num("cands")?.unwrap_or(1024.0).max(8.0) as usize;
    let gens = a.num("gens")?.unwrap_or(10.0).max(0.0) as usize;
    let before = b.airwire_length();
    let crowd = pcbcraft::crowd::crowd(&b);
    let start = b.clone();
    let mut kept = false;
    let fit = p.fit || !had_outline;
    let was = pcbcraft::outline::corner_of(&b.edges);
    // --net-charge: a name in the file that is no net of this board changes nothing, and is told.
    if let Some(table) = pcbcraft::gplace::netq::from_env()? {
        let odd = pcbcraft::gplace::netq::strangers(&b, &table);
        if !odd.is_empty() {
            println!("  note     net-charge: {} of the file's {} name(s) are no nets of this board and change nothing: {}{}", odd.len(), table.len(), odd.iter().take(5).copied().collect::<Vec<_>>().join(", "), if odd.len() > 5 { ", …" } else { "" });
        }
    }
    let mut done = pcbcraft::gplace::ask::place(&mut b, cands, gens, p.seed, fit, &mut |l| {
        if !quiet || l.starts_with("  note") {
            println!("{l}");
        }
    })?;
    println!(
        "place      {} parts placed on the GPU ({}), the best of {} candidates after {} generation(s), airwires {:.1} -> {:.1} mm, {:.1} s",
        done.moved_parts,
        done.gpu,
        done.cands,
        done.gens,
        before,
        b.airwire_length(),
        done.seconds
    );
    if done.looked > 1 {
        println!("picked     the least crowded of {} unlike placements", done.looked);
    }
    println!("legal      {}", done.words);
    if p.snap > 0.0 {
        let (free, was) = (b.clone(), drc::check(&b).count("clearance"));
        for l in place::snap_lines(&place::snap_to_grid(&mut b, p.snap, None), p.snap) {
            println!("{l}");
        }
        let back = unsnap(&mut b, &free, was);
        if back > 0 {
            println!("  off grid   {back} part(s) stay where they were found: on the grid their pads came too near another's");
        }
    }
    if done.outline.is_none() {
        let now = pcbcraft::crowd::crowd(&b);
        let hint = if crowd > 0.0 && now > 1.05 * crowd { ": more crowded than it was, the tracks may find it harder" } else { "" };
        println!("crowd      {crowd:.1} -> {now:.1}, wires wanted where the pins stand thick (less is better){hint}");
        if let Some(why) = (!a.has("anyway")).then(|| pcbcraft::crowd::better_before(&start, &b)).flatten() {
            b = start;
            kept = true;
            println!("kept       the parts as they stood: {why}. --anyway takes the new one; another --seed, or more --cands, looks further");
        }
    }
    if let Some(o) = &mut done.outline {
        // Again after the grid: a part snapped may stand nearer a corner, and --corner has its say.
        *o = pcbcraft::outline::draw(&mut b, o.bb, p.corner, was);
        println!("outline    drawn round the parts: {:.1} x {:.1} mm", o.bb.w(), o.bb.h());
        println!("{}", corner_line(o, p.corner));
    }
    save_over(&b, doc, path, out, &kicad::SaveOptions { outline: done.outline })?;
    let chk = drc::check(&b);
    let fixed = chk.courtyard_fixed(&b);
    println!("check      courtyard overlaps {}{}, clearance {}, edge {}, keep-out {}, airwires {:.1} mm", chk.count("courtyard"), fixed_note(fixed), chk.count("clearance"), chk.count("edge"), chk.count("keepout"), b.airwire_length());
    if let Some(f) = a.get("svg") {
        std::fs::write(f, svg::render(&b, &chk.airwires)).map_err(|e| format!("{f}: {e}"))?;
    }
    println!("wrote {}", out.display());
    keep_yards(a, out);
    let mut m = project::characterize(&b, &chk);
    m.set("seconds", ((done.seconds * 10.0).round() / 10.0).into());
    let params = Json::obj(vec![
        ("placer", "gpu".into()),
        ("gpu", done.gpu.as_str().into()),
        ("cands", done.cands.into()),
        ("gens", done.gens.into()),
        ("seed", (p.seed as f64).into()),
        ("snap", p.snap.into()),
        ("fit", fit.into()),
        ("legalizer", done.words.as_str().into()),
        ("kept", kept.into()),
    ]);
    if a.has("o") {
        pcbcraft::service::note_result("place", &params, &m);
    } else {
        save_point(out, "place", a.get("m").unwrap_or(""), params, m)?;
    }
    Ok(kept || done.legal.stuck.is_empty() && chk.count("courtyard") == fixed)
}

/// After the snap: the parts whose pads came too near others' by it stand again as on `free`, until
/// there are no more such faults than the `was` there were. How many went back.
fn unsnap(b: &mut Board, free: &Board, was: usize) -> usize {
    let mut back = std::collections::BTreeSet::new();
    loop {
        let chk = drc::check(b);
        if chk.count("clearance") <= was {
            return back.len();
        }
        let n = back.len();
        for v in chk.violations.iter().filter(|v| v.kind == "clearance") {
            // "pad U20.6 – pad R187.2": the parts of the pads.
            for r in v.what.split(' ').filter_map(|w| w.rsplit_once('.').map(|x| x.0)) {
                if let Some(i) = b.parts.iter().position(|q| q.refdes == r && !q.locked) {
                    back.insert(i);
                }
            }
        }
        if back.len() == n {
            return n;
        }
        for &i in &back {
            b.parts[i].pos = free.parts[i].pos;
        }
    }
}

/// The overlaps between two locked parts, named apart: no placement changes them, and they do not
/// fail the command.
fn fixed_note(n: usize) -> String {
    if n == 0 { String::new() } else { format!(" ({n} between locked parts or with a locked part the size of the board: not counted against the placement)") }
}

/// What a board lacks before routing that the result would show only afterwards: net classes, and
/// planes on inner layers that have nothing on them.
fn make_up_notes(b: &Board, path: &std::path::Path) -> Vec<String> {
    let mut notes = Vec::new();
    let shown = path.display();
    if b.classes.is_empty() {
        let beside = path.with_extension("classes.json");
        let how = if beside.exists() { format!("pcbcraft classes {shown} --apply {}", beside.display()) } else { format!("sort them first (pcbcraft classes {shown} --apply FILE, skill netclasses)") };
        notes.push(format!("no net classes: every net goes with the Default track, supplies and pairs too; {how}"));
    }
    let n = b.layers.len();
    if n > 2 {
        let inner = ((1u32 << n) - 1) & !1 & !(1 << (n - 1));
        if !b.zones.iter().any(|z| z.layers & inner != 0) {
            notes.push(format!("the {} inner layer(s) are empty: pcbcraft planes {shown} gives them to ground and the biggest supply", n - 2));
        }
    }
    notes.extend(pcbcraft::classes::thin_grounds(b));
    notes
}

/// A route's parameters as a run keeps them, with the name of the router that laid the copper
/// (`RouterKind::name`: vinka or fluva).
fn route_params_json(p: &RouteParams) -> Json {
    explore::route_to_json(p)
}

/// How the corners of an outline drawn came out.
fn corner_line(o: &pcbcraft::outline::Outline, want: Option<f64>) -> String {
    let less = match want {
        Some(w) if o.corner < w - 0.1 => format!(", not the {w} mm asked: a pad or a part stands in a corner, or a side is too short"),
        _ => String::new(),
    };
    if o.corner > 0.0 {
        format!("corners    rounded to {:.1} mm{less}; --corner R for another radius, 0 for sharp", o.corner)
    } else {
        format!("corners    sharp{less}")
    }
}

fn place_params_json(p: &PlaceParams) -> Json {
    Json::obj(vec![
        ("seed", (p.seed as usize).into()),
        ("effort", p.effort.into()),
        ("spacing", p.spacing.into()),
        ("snap", p.snap.into()),
        ("pin_space", p.pin_space.into()),
        ("utilization", p.utilization.into()),
        ("aspect", p.aspect.into()),
        ("group", p.group_weight.into()),
        ("tie", p.tie_weight.into()),
        ("align", p.align_weight.into()),
        ("shy", p.shy.into()),
        ("rotate", p.rotate.into()),
    ])
}

/// A board written elsewhere takes its project's rules along (.kicad_pro, .kicad_dru), so that
/// KiCad and the next command check it by the same rules. What is there already is left alone,
/// and named where it differs from the project's.
fn carry_project(from: &Path, out: &Path) {
    let name = |p: &Path| p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    for ext in ["kicad_pro", "kicad_dru"] {
        let (src, dst) = (from.with_extension(ext), out.with_extension(ext));
        if !src.exists() || src == dst {
            continue;
        }
        if !dst.exists() {
            if std::fs::copy(&src, &dst).is_ok() {
                println!("rules      {} copied beside the output, so that KiCad checks it by the project's rules", name(&dst));
            }
        } else if std::fs::read(&src).ok() != std::fs::read(&dst).ok() {
            println!("rules      {} beside the output is not the same as {}: kept, and the board there is checked by it; remove it to take the project's rules along", name(&dst), name(&src));
        }
    }
}

/// Before any board is written: over the board it was read from, what is on disk is kept as a
/// restore point first; elsewhere, the project's rules go along. Every command that writes a
/// board comes through here, whatever it does to the board after.
fn prepare_to_write(from: &Path, out: &Path) -> Result<(), String> {
    keep_original(from, out)?;
    carry_project(from, out);
    Ok(())
}

/// Write a board. When that goes over the board it was read from, what is on disk is kept as a
/// restore point first, unless a point holds it already.
fn save_over(b: &Board, doc: &kicad::Doc, from: &Path, out: &Path, opts: &kicad::SaveOptions) -> Result<(), String> {
    prepare_to_write(from, out)?;
    // What stands there now, to put back should KiCad not read what is written.
    let before = std::fs::read(out).ok();
    // A board that was released is not that revision any more once it is changed: what it
    // says of itself moves on to a trial of the next.
    if let Some((nb, nd, rev)) = pcbcraft::release::moved_on(b, doc, out)? {
        println!("revision   {} was released and is being changed: the board says {rev} from now on, until it is released", b.rev);
        kicad::save(&nb, &nd, out, opts)?;
    } else {
        kicad::save(b, doc, out, opts)?;
    }
    kicad_reads_or_back(from, out, before)?;
    pcbcraft::service::note_output(out);
    Ok(())
}

/// Why KiCad cannot load the board file, if it cannot. None when it loads, and when it cannot be
/// told: no KiCad on the machine, or `PCBCRAFT_NO_KICAD_CHECK` set.
fn kicad_cannot_read(file: &Path) -> Option<String> {
    static CLI: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    if std::env::var_os("PCBCRAFT_NO_KICAD_CHECK").is_some() {
        return None;
    }
    // KiCad that does not answer is said once, and the check is left out: the board is not held
    // back for a question nobody is there to answer.
    let skip = |e: String| eprintln!("  kicad      not checked whether KiCad reads the board: {e}");
    let cli = CLI
        .get_or_init(|| match kicad::cli() {
            Ok(c) => Some(c),
            Err(e) if e.starts_with(kicad::NO_ANSWER) => {
                skip(e);
                None
            }
            Err(_) => None,
        })
        .as_ref()?;
    // Any export loads the board first; the placement list is the lightest of them.
    let tmp = std::env::temp_dir().join(format!("pcbcraft-reads-{}.csv", std::process::id()));
    let mut c = std::process::Command::new(cli);
    c.args(["pcb", "export", "pos", "--format", "csv", "-o"]).arg(&tmp).arg(file);
    let o = match kicad::output_within(&mut c, std::time::Duration::from_secs(60)) {
        Ok(o) => o,
        Err(e) if e.starts_with(kicad::NO_ANSWER) => {
            skip(e);
            return None;
        }
        Err(_) => return None,
    };
    let _ = std::fs::remove_file(&tmp);
    let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    said.lines().find(|l| l.contains("Failed to load board")).map(|l| l.trim().to_string())
}

/// pcbcraft's own reader is forgiving, KiCad's is not: a board just written is shown to KiCad
/// (a third of a second), and one it cannot load does not stay. What stood there is put back,
/// the file that failed is kept beside the temporary files for the report, and the command ends
/// with the fault. A board KiCad could not read before the command either is let through: that
/// is not this command's doing.
fn kicad_reads_or_back(from: &Path, out: &Path, before: Option<Vec<u8>>) -> Result<(), String> {
    let Some(why) = kicad_cannot_read(out) else { return Ok(()) };
    let tmp = std::env::temp_dir();
    // What the command read: the file it came from, or what stood here before it was written over.
    let came = match (&before, from == out) {
        (Some(bytes), true) => {
            let f = tmp.join(format!("pcbcraft-before-{}.kicad_pcb", std::process::id()));
            std::fs::write(&f, bytes).ok().map(|_| f)
        }
        _ => from.exists().then(|| from.to_path_buf()),
    };
    let was_bad = came.as_ref().is_some_and(|f| kicad_cannot_read(f).is_some());
    if let (Some(f), true) = (&came, from == out) {
        let _ = std::fs::remove_file(f);
    }
    if was_bad {
        println!("  warning: KiCad cannot load {} ({why}), and could not load the board this command read either", out.display());
        return Ok(());
    }
    let kept = tmp.join(format!("pcbcraft-unreadable-{}.kicad_pcb", std::process::id()));
    let _ = std::fs::copy(out, &kept);
    match before {
        Some(bytes) => std::fs::write(out, bytes).map_err(|e| format!("{}: {e}", out.display()))?,
        None => {
            let _ = std::fs::remove_file(out);
        }
    }
    Err(format!(
        "the board this command wrote is one KiCad cannot load ({why}). That is a fault of pcbcraft, not of the board: {} is left as it was, and what was written is kept as {} for a report (the skill bug-report)",
        out.display(),
        kept.display()
    ))
}

/// What the board says about itself, and whether that is true.
/// The board's marks for the assembly machine, side by side, and what is wrong with them: a
/// wish, not a fault of the board, since a panel can carry them instead.
fn print_fiducials(b: &Board, doc: &kicad::Doc) {
    let st = pcbcraft::fiducial::status(b, doc, pcbcraft::fiducial::Params::default().clear);
    let says: Vec<String> = st
        .iter()
        .filter(|s| s.needed || !s.fids.is_empty())
        .map(|s| format!("{} {}", pcbcraft::fiducial::side_name(s.back), if s.fids.is_empty() { "none".to_string() } else { s.fids.iter().map(|f| f.refdes.as_str()).collect::<Vec<_>>().join(" ") }))
        .collect();
    if says.is_empty() {
        return;
    }
    let none = st.iter().all(|s| s.fids.is_empty());
    println!("fiducials  {}{}", says.join(", "), if none { " (pcbcraft fiducial adds them; on a panel its rails carry them)" } else { "" });
    if !none {
        for s in &st {
            for f in &s.faults {
                println!("  {:<10} {f}", pcbcraft::fiducial::side_name(s.back));
            }
        }
    }
}

fn print_marks(b: &Board, path: &Path) {
    let st = pcbcraft::marks::status(b);
    let name = pcbcraft::marks::name_of(b, path);
    let Some(printed) = &st.printed else {
        println!("marks      the board does not say its name and revision: pcbcraft mark");
        return;
    };
    let mut says = format!("'{printed}' printed on it");
    if let Some((kind, text)) = &st.code {
        says.push_str(&format!(", {} '{text}'", if kind == "dm" { "Data Matrix" } else { "QR code" }));
    }
    if let Some((size, _)) = &st.label {
        says.push_str(&format!(", room for a sticker of {size} mm"));
    }
    if st.logo {
        says.push_str(", a logo");
    }
    if !st.tags.is_empty() {
        says.push_str(&format!(", corner tags {}", st.tags.join(" ")));
    }
    println!("marks      {says}");
    let wanted = format!("{name} {}", b.rev).trim().to_string();
    if *printed != wanted {
        println!("  stale      the board is '{wanted}' by its title block: pcbcraft mark");
    }
    if let Some((_, on)) = st.label.as_ref().filter(|l| !l.1.is_empty()) {
        println!("  sticker    parts stand on the room kept for it: {}", on.join(" "));
    }
    if workspace::holds(path) {
        let proj = Project::of(path);
        let last = proj.revs().last().map(|n| format!("r{n}"));
        if proj.is_release(&b.rev) {
            println!("  revision   {}, released: the file is the one the tag {} names", b.rev, b.rev);
        } else if proj.has_rev(&b.rev) {
            println!("  revision   says {} but has changed since that was released: boards made now are {} (pcbcraft fab marks them so)", b.rev, proj.working_rev(&b.rev));
        } else {
            println!("  revision   {}, not released{}", if b.rev.is_empty() { "none" } else { &b.rev }, last.map(|l| format!(" (the last release is {l})")).unwrap_or_default());
        }
    }
}

/// The options of mark as parameters; name and revision come from the caller.
fn mark_params(a: &Args, b: &Board, name: String, rev: String) -> Result<pcbcraft::marks::MarkParams, String> {
    use pcbcraft::marks;
    let mut p = marks::MarkParams { name, rev, again: a.has("again"), ..Default::default() };
    match a.get("code") {
        Some("none") => p.no_code = true,
        Some(k) => p.code = Some(pcbcraft::code2d::Kind::parse(k).ok_or_else(|| format!("--code {k}: say qr, dm or none"))?),
        None => {}
    }
    p.module = a.num("module")?;
    if p.module.is_some_and(|m| !(0.2..=2.0).contains(&m)) {
        return Err("--module: a square of a code is between 0.2 and 2 mm".into());
    }
    if a.has("dark-ink") || a.has("light-ink") {
        p.dark_ink = Some(a.has("dark-ink"));
    }
    match a.get("label") {
        Some("none") => p.no_label = true,
        Some(l) => p.label = Some(marks::parse_size(l)?),
        // The sticker of the workspace, on a board that has no room kept for one yet.
        None if !b.marks.iter().any(|m| m.kind == "label") => p.label = workspace::Settings::load().label.and_then(|l| marks::parse_size(&l).ok()),
        None => {}
    }
    match a.get("logo") {
        Some("none") => p.no_logo = true,
        Some(f) => {
            let logo = pcbcraft::svgin::logo(Path::new(f), a.num("logo-width")?.unwrap_or(10.0))?;
            for n in &logo.notes {
                println!("  logo       {n}");
            }
            p.logo = Some(logo);
        }
        None => {}
    }
    p.tags = match a.get("tags") {
        None | Some("both") => None,
        Some("front") => Some([true, false]),
        Some("back") => Some([false, true]),
        Some("none") => Some([false, false]),
        Some(t) => return Err(format!("--tags {t}: say both, front, back or none")),
    };
    p.tag_corners = a.get("corners").map(marks::parse_corners).transpose()?;
    p.tag_module = a.num("tag-module")?;
    if p.tag_module.is_some_and(|m| !(0.2..=1.0).contains(&m)) {
        return Err("--tag-module: a square of a corner tag is between 0.2 and 1 mm".into());
    }
    p.height = a.num("height")?;
    p.back = match a.get("side") {
        None => None,
        Some("front") => Some(false),
        Some("back") => Some(true),
        Some(s) => return Err(format!("--side {s}: say front or back")),
    };
    Ok(p)
}

fn print_mark_report(rep: &pcbcraft::marks::MarkReport) {
    for (kind, what, at, back, stayed) in &rep.drawn {
        println!("  {:<10} {what} on the {} at ({:.1}, {:.1}){}", kind, if *back { "back" } else { "front" }, at.x, at.y, if *stayed { ", where it stood" } else { "" });
    }
    for what in &rep.no_room {
        println!("  no room    {what}: nowhere clear of pads, parts and the edge on the side(s) asked for");
    }
    if !rep.tags_short.is_empty() {
        println!("  corners    no clear spot of a tag's size near the corner for {}: the board goes without (a smaller --tag-module, or room made there)", rep.tags_short.join(", "));
    }
    if rep.names_in_the_way {
        println!("  names      the parts' names stood in the way and were placed again around the marks");
    }
}

fn mark_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["again", "dark-ink", "light-ink"])?;
    let path = a.board()?;
    let (b, mut doc) = kicad::load(&path)?;
    let name = a.get("name").map(|n| n.trim().to_string()).unwrap_or_else(|| pcbcraft::marks::name_of(&b, &path));
    if name.chars().count() > 12 {
        println!("  note       '{name}' is {} letters, long for print on a board: --name gives it a shorter one", name.chars().count());
    }
    // A released board that gets other marks is changed: it is a trial of the next revision.
    let rev = if workspace::holds(&path) { Project::of(&path).working_rev(&b.rev) } else { pcbcraft::release::standing(&b, &path).0 };
    let p = mark_params(&a, &b, name.clone(), rev.clone())?;
    doc.set_identity(&name, &rev, &pcbcraft::release::today())?;
    let (nb, nd, rep) = pcbcraft::marks::stamp(&b, &doc, &p)?;
    println!("mark       '{}', and '{}' as a code", rep.text, rep.code_text);
    print_mark_report(&rep);
    let out = a.out(&path)?;
    prepare_to_write(&path, &out)?;
    kicad::save(&nb, &nd, &out, &kicad::SaveOptions::default())?;
    println!("wrote {}", out.display());
    if !a.has("o") {
        let (nb, _) = kicad::load(&out)?;
        let chk = drc::check(&nb);
        save_point(&out, "mark", &rep.text, Json::Null, project::characterize(&nb, &chk))?;
    }
    Ok(rep.no_room.is_empty())
}

/// Which parts the placement list turns to JLCPCB's zero, and which to look at in its preview.
fn print_zeros(z: &pcbcraft::zero::Zeros) {
    let n = pcbcraft::sexpr::fmt_num;
    let mut turns: Vec<(f64, Vec<&str>)> = Vec::new();
    for (r, f) in z.fixed.iter().filter(|f| f.1.turn != 0.0) {
        match turns.iter_mut().find(|t| t.0 == f.turn) {
            Some(t) => t.1.push(r),
            None => turns.push((f.turn, vec![r])),
        }
    }
    turns.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (t, v) in &turns {
        println!("  turned {:<4} to JLCPCB's zero angle ({}): {}", n(*t), v.len(), v.join(" "));
    }
    let moved: Vec<String> = z.fixed.iter().filter(|f| f.1.x != 0.0 || f.1.y != 0.0).map(|(r, f)| format!("{r} by {},{}", n(f.x), n(f.y))).collect();
    if !moved.is_empty() {
        println!("  moved       to JLCPCB's origin ({}): {}", moved.len(), moved.join("; "));
    }
    let mut why: Vec<(&str, Vec<&str>)> = Vec::new();
    for (r, w) in &z.look {
        match why.iter_mut().find(|x| x.0 == w) {
            Some(x) => x.1.push(r),
            None => why.push((w, vec![r])),
        }
    }
    if !why.is_empty() {
        println!("  look at     these {} in JLCPCB's placement preview before the order:", z.look.len());
        for (w, v) in &why {
            println!("    {}: {w}", v.join(" "));
        }
    }
}

fn print_fab(rep: &pcbcraft::fab::FabReport) {
    println!("fab        {} lines in the bill of materials, {} parts in the placement list", rep.bom_lines, rep.placed);
    if !rep.no_part_number.is_empty() {
        println!("  no part number ({}): {}", rep.no_part_number.len(), rep.no_part_number.join(" "));
    }
    print_zeros(&rep.zeros);
    for w in &rep.warnings {
        println!("  warning: {w}");
    }
    for (what, kind) in &rep.untold {
        println!("  report     does not say {what}: pcbcraft notes BOARD --add TEXT --kind {kind}, then pcbcraft report BOARD");
    }
    for f in &rep.files {
        println!("wrote {}", f.display());
    }
}

/// What the schematic beside the board says and the board does not, in the lines of `pcbcraft
/// update`. Nothing when there is no schematic there, or KiCad cannot read it.
fn behind_schematic(path: &Path, b: &Board) -> Vec<String> {
    let sch = path.with_extension("kicad_sch");
    if !sch.exists() {
        return Vec::new();
    }
    pcbcraft::import::netlist(&sch).map(|n| pcbcraft::update::plan(b, &n).changes.iter().map(|c| c.line()).collect()).unwrap_or_default()
}

fn release_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["accept", "again", "dark-ink", "light-ink"])?;
    let path = a.board()?;
    let (b, _) = kicad::load(&path)?;
    print_check(&b, &drc::check_poured(&b));
    // A release is of the design, not of the board alone: what the schematic says must be on it.
    let behind = behind_schematic(&path, &b);
    if !behind.is_empty() {
        println!("schematic  {} difference(s) between the schematic and the board:", behind.len());
        for l in &behind {
            println!("  {l}");
        }
        if !a.has("accept") {
            return Err(format!("the board is not what the schematic says: pcbcraft update {} --apply brings it over (--accept releases it as it is)", path.display()));
        }
    }
    let marked = mark_params(&a, &b, String::new(), String::new())?;
    let r = pcbcraft::release::release(&path, a.get("rev"), a.get("name"), marked, a.get("m").unwrap_or(""), a.has("accept"), a.get("no-probe"))?;
    println!("mark       '{}', and '{}' as a code", r.marks.text, r.marks.code_text);
    print_mark_report(&r.marks);
    println!("point      #{} saved (release)", r.point);
    print_fab(&r.fab);
    println!("released   {} {}: the tag {} in the project's repository names this board and its manufacturing files for good", r.name, r.rev, r.rev);
    // The release and every part on it, kept where the releases of every board can be asked.
    match pcbcraft::service::db_for_command().map(|db| db.and_then(|mut db| pcbcraft::release::to_database(&mut db, &path, &r.rev, true))) {
        None => {}
        Some(Ok(_)) => println!("database   {} {} and its parts kept", r.name, r.rev),
        Some(Err(e)) => println!("database   not kept: {e}. The release stands; pcbcraft db import takes it in later"),
    }
    Ok(r.fab.warnings.is_empty())
}


fn keep_original(from: &Path, out: &Path) -> Result<(), String> {
    pcbcraft::changes::not_open(out)?;
    let same = match (std::fs::canonicalize(from), std::fs::canonicalize(out)) {
        (Ok(a), Ok(c)) => a == c,
        _ => false,
    };
    if same {
        // Outside the workspace there is no restore point to take it back by: the board itself
        // is not written over there, -o or not.
        if !workspace::holds(out) {
            return Err(format!(
                "{} is outside the workspace ({}), and PCBCraft does not write over a board there, -o or not: nothing could take it back. Take the project in (pcbcraft adopt FOLDER) to change it in place with restore points, or write to another file",
                out.display(),
                workspace::root().display()
            ));
        }
        if let Some(pt) = Project::of(out).keep_before_change()? {
            println!("point      #{} saved (the board as it was before this run)", pt.id);
        }
    }
    Ok(())
}

/// A restore point of the board just written, when it went to the project's own board: with -o
/// the board went elsewhere and the project has nothing to take back.
/// The figures go to the service's record of the run either way, so that `queue --rank` can set
/// the run among the others (a run of the queue always writes with -o).
fn record(a: &Args, out: &Path, b: &Board, chk: &drc::Report, stage: &str, note: &str, params: Json) -> Result<(), String> {
    let metrics = project::characterize(b, chk);
    if a.has("o") {
        pcbcraft::service::note_result(stage, &params, &metrics);
        return Ok(());
    }
    save_point(out, stage, note, params, metrics)
}

fn save_point(board: &Path, stage: &str, note: &str, params: Json, metrics: Json) -> Result<(), String> {
    pcbcraft::service::note_result(stage, &params, &metrics);
    let pt = Project::of(board).save_point(stage, note, params, metrics)?;
    println!("point      #{} saved ({})", pt.id, pt.stage);
    Ok(())
}

/// `pcbcraft snap`: the parts onto the routing grid, and nothing else.
fn snap_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json"])?;
    let path = a.board()?;
    let out = a.out(&path)?;
    let (mut b, doc) = kicad::load(&path)?;
    let g = a.num("grid")?.or(a.num("snap")?).unwrap_or(0.1);
    if g <= 0.0 {
        return Err("--grid: the step of the routing grid in mm, as 0.1".into());
    }
    let patterns: Vec<String> = a.pos[1..].iter().flat_map(|w| w.split(',')).map(str::trim).filter(|w| !w.is_empty()).map(str::to_string).collect();
    let unknown: Vec<&str> = patterns.iter().filter(|p| !b.parts.iter().any(|q| kicad::glob(p, &q.refdes))).map(String::as_str).collect();
    if !unknown.is_empty() {
        return Err(format!("no part on the board is called {}: nothing moved", unknown.join(", ")));
    }
    let only: Option<Vec<usize>> = (!patterns.is_empty()).then(|| (0..b.parts.len()).filter(|&i| patterns.iter().any(|p| kicad::glob(p, &b.parts[i].refdes))).collect());
    let was: Vec<pcbcraft::geom::Pt> = b.parts.iter().map(|q| q.pos).collect();
    let sn = place::snap_to_grid(&mut b, g, only.as_deref());
    if a.has("json") {
        let moved: Vec<Json> = b.parts.iter().zip(&was).filter(|(q, w)| q.pos.dist(**w) > 1e-9).map(|(q, w)| Json::obj(vec![("ref", q.refdes.as_str().into()), ("dx", (((q.pos.x - w.x) * 1e4).round() / 1e4).into()), ("dy", (((q.pos.y - w.y) * 1e4).round() / 1e4).into())])).collect();
        println!(
            "{}",
            Json::obj(vec![
                ("grid", g.into()),
                ("moved", sn.moved.into()),
                ("pads", sn.pads.into()),
                ("on_grid_before", sn.on_before.into()),
                ("on_grid", sn.on_after.into()),
                ("held_by_locked_copper", sn.held.into()),
                ("held_by_courtyard", sn.blocked.into()),
                ("moved_with_copper", sn.with_copper.into()),
                ("farthest_mm", ((sn.farthest * 1e4).round() / 1e4).into()),
                ("parts", Json::Arr(moved)),
            ])
            .pretty()
        );
    } else {
        for l in place::snap_lines(&sn, g) {
            println!("{l}");
        }
        if sn.pads == 0 {
            println!("snapped    nothing: {}", if only.is_some() { "the parts named have no pads with copper" } else { "the board has no part with pads" });
        }
    }
    if sn.moved == 0 {
        return Ok(true);
    }
    save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
    let chk = drc::check(&b);
    if !a.has("json") {
        println!("check      courtyard overlaps {}{}, clearance {}, open links {}", chk.count("courtyard"), fixed_note(chk.courtyard_fixed(&b)), chk.count("clearance"), chk.missing_links());
    }
    println!("wrote {}", out.display());
    record(&a, &out, &b, &chk, "snap", &format!("{} part(s) onto the {g} mm grid", sn.moved), Json::Null)?;
    Ok(true)
}

fn lock_cmd(argv: &[String], lock: bool) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let path = a.board()?;
    let out = a.out(&path)?;
    let (mut b, doc) = kicad::load(&path)?;
    // Names as separate words or as a comma list (as --in-pad and --around take them).
    let patterns: Vec<String> = a.pos[1..].iter().flat_map(|w| w.split(',')).map(str::trim).filter(|w| !w.is_empty()).map(str::to_string).collect();
    let (classes, nets) = (a.all("class"), a.all("net"));
    let net_classes = a.all("net-class");
    // A name that matches no part is a mistake, not a part locked already.
    let unknown: Vec<&str> = patterns.iter().filter(|p| !b.parts.iter().any(|q| kicad::glob(p, &q.refdes))).map(String::as_str).collect();
    if !unknown.is_empty() {
        return Err(format!("no part on the board is called {}: nothing {}", unknown.join(", "), if lock { "locked" } else { "unlocked" }));
    }
    if patterns.is_empty() && classes.is_empty() && nets.is_empty() && net_classes.is_empty() {
        return Err("say which parts: references (J1, J*), --class NAME (component class) or --net-class NAME (parts on its nets); or which copper: --net NAME".into());
    }
    // --net-class RF: the parts with a pad on a net of that class.
    let on_class: Vec<bool> = b.parts.iter().map(|q| q.pads.iter().any(|d| d.net != 0 && net_classes.iter().any(|c| b.class_of(d.net).name == *c))).collect();
    for c in &net_classes {
        if !on_class.iter().any(|x| *x) && !b.classes.iter().any(|k| k.name == *c) {
            return Err(format!("--net-class {c}: no net class of that name ({})", b.classes.iter().map(|k| k.name.as_str()).collect::<Vec<_>>().join(", ")));
        }
    }
    let mut changed: Vec<String> = Vec::new();
    let held = b.held();
    for (i, q) in b.parts.iter_mut().enumerate() {
        let named = patterns.iter().any(|p| kicad::glob(p, &q.refdes)) || classes.iter().any(|c| q.classes.contains(c)) || on_class[i];
        if let (true, false, Some(n)) = (named, lock, held[i]) {
            println!("held       {} by the locked copper of {}: unlock --net first", q.refdes, b.nets[n]);
            continue;
        }
        if named && q.locked != lock {
            q.locked = lock;
            changed.push(q.refdes.clone());
        }
    }
    // The copper of the nets named: tracks and vias.
    let named: Vec<usize> = (0..b.nets.len()).filter(|&n| n != 0 && nets.iter().any(|p| kicad::glob(p, &b.nets[n]))).collect();
    let mut pieces = 0;
    for t in b.tracks.iter_mut().filter(|t| named.contains(&t.net) && t.locked != lock) {
        t.locked = lock;
        pieces += 1;
    }
    for v in b.vias.iter_mut().filter(|v| named.contains(&v.net) && v.locked != lock) {
        v.locked = lock;
        pieces += 1;
    }
    if pieces > 0 {
        let mut names: Vec<&str> = named.iter().filter(|&&n| b.tracks.iter().any(|t| t.net == n) || b.vias.iter().any(|v| v.net == n)).map(|&n| b.nets[n].as_str()).collect();
        names.sort_unstable();
        changed.push(format!("copper of {} ({pieces} pieces)", names.join(" ")));
    }
    // The parts the copper ends on are held by it.
    let before: Vec<bool> = b.parts.iter().map(|p| p.locked).collect();
    if b.hold_parts() > 0 {
        changed.extend(b.parts.iter().zip(before).filter(|(p, was)| p.locked && !was).map(|(p, _)| p.refdes.clone()));
    }
    let word = if lock { "locked" } else { "unlocked" };
    if changed.is_empty() {
        let state = if lock { "locked already" } else { "not locked: free for place to move" };
        println!("{word}     nothing to change: the parts named are {state}");
        return Ok(true);
    }
    pcbcraft::changes::not_open(&out)?;
    carry_project(&path, &out);
    std::fs::write(&out, kicad::to_string(&b, &doc, &kicad::SaveOptions::default())).map_err(|e| format!("{}: {e}", out.display()))?;
    let parts: Vec<&String> = changed.iter().filter(|c| !c.starts_with("copper ")).collect();
    if !parts.is_empty() {
        println!("{word}     {} parts: {}{}", parts.len(), parts.iter().take(12).map(|s| s.as_str()).collect::<Vec<_>>().join(" "), if parts.len() > 12 { " …" } else { "" });
    }
    for c in changed.iter().filter(|c| c.starts_with("copper ")) {
        println!("{word}     {c}");
    }
    if !a.has("o") {
        let (nb, _) = kicad::load(&out)?;
        save_point(&out, word, &changed.join(" "), Json::Null, project::characterize(&nb, &drc::check(&nb)))?;
    }
    Ok(true)
}

/// The branch brought in line with its remote: the restore points and other work not on the
/// remote go, the history as it was kept in a bundle.
fn reset_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["dry-run", "json"])?;
    let path = a.board()?;
    let project = pcbcraft::project::Project::of(&path);
    if a.has("dry-run") {
        let plan = project.reset_plan()?;
        if a.has("json") {
            println!("{}", plan.to_json().pretty());
        } else {
            println!("reset      would bring {}", plan.describe());
            println!("           nothing changed yet; without --dry-run the history as it is now is kept in a bundle first");
        }
        return Ok(true);
    }
    let (plan, bundle) = project.reset()?;
    if a.has("json") {
        let mut j = plan.to_json();
        j.set("bundle", bundle.to_string_lossy().to_string().into());
        println!("{}", j.pretty());
    } else {
        println!("reset      {}", plan.describe());
        println!("kept       the history as it was: {} (git fetch it to take something back)", bundle.display());
    }
    Ok(true)
}

/// Back to the board as it was taken in, with no restore points listed.
fn start_over_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let path = a.board()?;
    pcbcraft::project::Project::of(&path).start_over()?;
    println!("start over {}: the board, project and rules as they were taken in, no restore points (the git history keeps them)", path.display());
    Ok(true)
}

fn point_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let path = a.board()?;
    let (b, _) = kicad::load(&path)?;
    let rep = drc::check_poured(&b);
    print_check(&b, &rep);
    save_point(&path, "manual", a.get("m").unwrap_or(""), Json::Null, project::characterize(&b, &rep))?;
    Ok(true)
}

/// What was changed by hand since the last restore point, and what is to become of it.
/// A point given as X,Y in mm.
fn pair(v: &str, what: &str) -> Result<pcbcraft::geom::Pt, String> {
    let (x, y) = v.split_once(',').ok_or_else(|| format!("{what} wants X,Y in mm"))?;
    Ok(pcbcraft::geom::Pt::new(x.trim().parse().map_err(|_| format!("{what}: bad X"))?, y.trim().parse().map_err(|_| format!("{what}: bad Y"))?))
}

/// A word as the shell reads it back: quoted when it has to be.
fn shell_word(w: &str) -> String {
    if !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:,=+@%".contains(c)) {
        w.to_string()
    } else {
        format!("'{}'", w.replace('\'', "'\\''"))
    }
}

/// The commands that made the board, as a script.
fn session_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json"])?;
    let path = a.board()?;
    let since = a.num("since")?.map(|v| v as usize).unwrap_or(0);
    let points: Vec<project::Point> = Project::of(&path).points().into_iter().filter(|p| p.id > since).collect();
    let summary = |m: &Json| {
        let n = |k: &str| m.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
        format!("{} open, {} errors, {:.0} mm, {} vias", n("unconnected_links"), n("clearance") + n("edge") + n("courtyard") + n("keepout"), n("track_mm"), n("vias"))
    };
    if a.has("json") {
        let j = Json::Arr(
            points
                .iter()
                .map(|p| Json::obj(vec![("id", p.id.into()), ("stage", p.stage.as_str().into()), ("note", p.note.as_str().into()), ("cmd", Json::Arr(p.cmd.iter().map(|c| c.as_str().into()).collect())), ("result", summary(&p.metrics).into())]))
                .collect(),
        );
        println!("{}", j.pretty());
        return Ok(true);
    }
    // The board as the commands named it is the script's BOARD.
    let mut out = format!("#!/bin/sh\n# The commands that made {} (pcbcraft session), point by point.\n# Run again: BOARD=board-or-project sh this-file\nset -e\nBOARD=\"${{BOARD:-{}}}\"\n", path.display(), path.display());
    let (mut with, mut without, mut detours) = (0, 0, 0);
    // The way the board went: a restore to an earlier point leaves out what came after that
    // point, so the script goes the way that was kept, not the detours.
    let mut steps: Vec<(usize, String)> = Vec::new();
    for p in &points {
        if p.stage == "restore" {
            if let Some(k) = p.note.strip_prefix("back to #").and_then(|r| r.split_whitespace().next()).and_then(|n| n.parse::<usize>().ok()) {
                let n0 = steps.len();
                steps.retain(|(id, _)| *id <= k);
                detours += n0 - steps.len();
                steps.push((p.id, format!("\n# #{} back to #{k}: the {} step(s) after it left out\n", p.id, n0 - steps.len())));
                continue;
            }
        }
        let note = if p.note.is_empty() { String::new() } else { format!(" ({})", p.note) };
        let mut text = format!("\n# #{} {}{note}: {}\n", p.id, p.stage, summary(&p.metrics));
        if p.stage == "before" {
            // The board as it stood before a command changed it: the command is the next point's.
            text.push_str("# the board as it was before the next command (changed by hand or elsewhere)\n");
        } else if p.cmd.len() < 2 {
            without += 1;
            text.push_str("# no command recorded: made in the app, by hand in KiCad, or before commands were recorded\n");
        } else {
            with += 1;
            let board_arg = &p.cmd[1];
            let words: Vec<String> = p.cmd.iter().enumerate().map(|(i, w)| if i > 0 && w == board_arg { "\"$BOARD\"".to_string() } else { shell_word(w) }).collect();
            text.push_str(&format!("pcbcraft {}\n", words.join(" ")));
        }
        steps.push((p.id, text));
    }
    if since == 0 && !points.first().is_some_and(|p| matches!(p.stage.as_str(), "new" | "import" | "adopt")) {
        out.push_str("\n# The board's first state was not made by a command here: start from a copy of it as it was at the first point.\n");
    }
    for (_, t) in &steps {
        out.push_str(t);
    }
    match a.get("script") {
        Some(f) => {
            std::fs::write(f, &out).map_err(|e| format!("{f}: {e}"))?;
            println!("session    {} point(s) since #{since}: {with} with their command, {without} without, {detours} left out as detours undone by restore; wrote {f}", points.len());
        }
        None => print!("{out}"),
    }
    Ok(true)
}

/// Run a command on a copy of the board, and tell what it changed.
fn try_cmd(argv: &[String]) -> Result<bool, String> {
    let keep = argv.iter().any(|w| w == "--keep");
    let inner: Vec<String> = argv.iter().filter(|w| *w != "--keep").cloned().collect();
    let (cmd, rest) = inner.split_first().ok_or("pcbcraft try COMMAND BOARD ARGS…")?;
    if matches!(cmd.as_str(), "try" | "session" | "diff" | "check" | "room" | "exits" | "help") {
        return Err(format!("{cmd} changes nothing: run it as it is"));
    }
    // The board is the command's first word, as every command takes it.
    let bi = rest.iter().position(|w| !w.starts_with('-'));
    let bi = bi.filter(|&i| i == 0).ok_or("pcbcraft try COMMAND BOARD ARGS…: the board comes right after the command")?;
    let probe = Args { pos: vec![rest[bi].clone()], opts: HashMap::new() };
    let board = probe.board()?;
    // An update writes the names into the project's own files too, which a copy taken over does not.
    if cmd == "update" && keep {
        return Err("try update --keep: once the trial is right, run it itself: pcbcraft update BOARD --apply".into());
    }
    let tmp = std::env::temp_dir().join(format!("pcbcraft-try-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let copy = tmp.join("board.kicad_pcb");
    let out = tmp.join("tried.kicad_pcb");
    for (ext, to) in [("kicad_pcb", &copy), ("kicad_pro", &copy.with_extension("kicad_pro")), ("kicad_dru", &copy.with_extension("kicad_dru"))] {
        let f = board.with_extension(ext);
        if f.exists() {
            std::fs::copy(&f, to).map_err(|e| format!("{}: {e}", f.display()))?;
        }
    }
    let mut args: Vec<String> = vec![cmd.clone()];
    let mut skip_o = false;
    for (k, w) in rest.iter().enumerate() {
        if skip_o {
            skip_o = false;
            continue;
        }
        if w == "-o" {
            skip_o = true;
            continue;
        }
        args.push(if k == bi { copy.to_string_lossy().to_string() } else { w.clone() });
    }
    // The schematic stays where it is, with its sheets and its project's libraries.
    if cmd == "update" {
        if !args.iter().any(|w| w == "--schematic") {
            let sch = board.with_extension("kicad_sch");
            let sch = std::fs::canonicalize(&sch).unwrap_or(sch);
            args.extend(["--schematic".to_string(), sch.to_string_lossy().to_string()]);
        }
        if !args.iter().any(|w| w == "--apply") {
            args.push("--apply".to_string());
        }
    }
    args.extend(["-o".to_string(), out.to_string_lossy().to_string()]);
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let run = std::process::Command::new(&me).args(&args).status().map_err(|e| format!("{cmd}: {e}"))?;
    if !out.exists() {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(format!("{cmd} wrote nothing (exit {}): nothing to try", run.code().unwrap_or(-1)));
    }
    println!("try        {cmd} on a copy (exit {}); the board is as it was", run.code().unwrap_or(-1));
    let (before, _) = kicad::load(&board)?;
    let (after, after_doc) = kicad::load(&out)?;
    let c = pcbcraft::changes::between(&before, &after);
    let pz = pcbcraft::changes::pieces(&before, &after);
    println!("diff       {}", c.headline());
    for l in c.lines().iter().take(12) {
        println!("  {l}");
    }
    println!("copper     tracks +{} -{}, vias +{} -{}", pz.added_tracks.len(), pz.removed_tracks.len(), pz.added_vias.len(), pz.removed_vias.len());
    let (cb, ca) = (drc::check(&before), drc::check(&after));
    let open = |r: &drc::Report| r.unconnected.iter().map(|u| u.1).sum::<usize>();
    let errs = |r: &drc::Report| r.count("clearance") + r.count("edge") + r.count("courtyard") + r.count("keepout");
    println!("check      open links {} -> {}, errors {} -> {}, via by pad {} -> {}", open(&cb), open(&ca), errs(&cb), errs(&ca), cb.count("via_pad"), ca.count("via_pad"));
    if keep {
        workspace::guard(&board)?;
        save_over(&after, &after_doc, &out, &board, &kicad::SaveOptions::default())?;
        // What the command wrote into the project file and the rules beside the copy goes with
        // the board (classes --apply writes little else).
        for ext in ["kicad_pro", "kicad_dru"] {
            let (tried, mine) = (out.with_extension(ext), board.with_extension(ext));
            if tried.exists() && std::fs::read(&tried).ok() != std::fs::read(&mine).ok() {
                std::fs::copy(&tried, &mine).map_err(|e| format!("{}: {e}", mine.display()))?;
                println!("kept       {}", mine.display());
            }
        }
        // The point records the command that was tried, as it would have been run on the board.
        project::set_command(inner.iter().filter(|w| *w != "-o").cloned().collect());
        save_point(&board, cmd, "kept from try", Json::Null, project::characterize(&after, &ca))?;
        println!("kept       the result is the board now");
    } else {
        println!("kept       nothing; {}", if cmd == "update" { "pcbcraft update BOARD --apply takes it" } else { "run it again with --keep to take it" });
    }
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(errs(&ca) <= errs(&cb) && open(&ca) <= open(&cb))
}

/// Recipes on their test boards, against the record.
fn recipes_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::bench;
    let a = Args::parse(argv, &["record", "json"])?;
    let dir = PathBuf::from(a.pos.first().ok_or("pcbcraft recipes DIR [NAME…]")?);
    let only: Vec<&String> = a.pos.iter().skip(1).collect();
    let all = bench::recipes(&dir)?;
    let chosen: Vec<&bench::Recipe> = all.iter().filter(|r| only.is_empty() || only.contains(&&r.name)).collect();
    if chosen.is_empty() {
        return Err(format!("no recipe {} in {}", only.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" "), dir.display()));
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut jobs: Vec<&str> = chosen.iter().map(|r| r.job.as_str()).collect();
    jobs.sort();
    jobs.dedup();
    let mut md = String::from("## Recipes on their test boards\n\n| job | recipe | board | open | errors | others touched | taken up | copper mm | vias | s | against the record |\n|---|---|---|---|---|---|---|---|---|---|---|\n");
    let mut json_rows = Vec::new();
    let mut ok = true;
    for job in jobs {
        let targets = bench::targets(&dir, job)?;
        let mut rec = bench::record(&dir, job);
        let mut changed = false;
        for r in chosen.iter().filter(|r| r.job == job) {
            let (mut better, mut same, mut worse, mut new) = (0, 0, 0, 0);
            for t in &targets {
                let (s, unmet) = bench::run(&exe, r, t)?;
                let held = rec.iter().find(|x| x.0 == t.name);
                let verdict = match held {
                    None => {
                        new += 1;
                        "first".to_string()
                    }
                    Some((_, who, best)) => match s.against(best) {
                        -1 => {
                            better += 1;
                            format!("better than {who}")
                        }
                        0 => {
                            same += 1;
                            format!("as {who}")
                        }
                        _ => {
                            worse += 1;
                            format!("worse than {who}")
                        }
                    },
                };
                let promise = if unmet.is_empty() { String::new() } else { format!("; NOT AS PROMISED: {}", unmet.join("; ")) };
                ok &= unmet.is_empty();
                println!(
                    "{:<14} {:<18} {:<16} open {:>3}, errors {:>2}, others {:>2}, taken {:>3}, {:>8.1} mm, {:>3} vias, {:>5.1} s{}  {verdict}{promise}",
                    job, r.name, t.name, s.open, s.errors, s.others, s.taken, s.mm, s.vias, s.seconds,
                    if r.line.is_some() { format!(", line: ground broken {:.1} mm, longest bare {:.1} mm", s.line_broken, s.line_bare) } else { String::new() }
                );
                md.push_str(&format!("| {job} | {} | {} | {} | {} | {} | {} | {:.1} | {} | {:.1} | {verdict}{promise} |\n", r.name, t.name, s.open, s.errors, s.others, s.taken, s.mm, s.vias, s.seconds));
                json_rows.push(Json::obj(vec![("job", job.into()), ("recipe", r.name.as_str().into()), ("target", t.name.as_str().into()), ("score", s.to_json()), ("verdict", verdict.as_str().into()), ("unmet", Json::Arr(unmet.iter().map(|u| u.as_str().into()).collect()))]));
                if a.has("record") && unmet.is_empty() && held.is_none_or(|h| s.against(&h.2) < 0) {
                    rec.retain(|x| x.0 != t.name);
                    rec.push((t.name.clone(), r.name.clone(), s.clone()));
                    changed = true;
                }
            }
            let overall = match (better, worse) {
                (0, 0) if new > 0 && same == 0 => "first on its boards".to_string(),
                (0, 0) => "the same as the record".to_string(),
                (b, 0) => format!("BETTER: better on {b}, the same on {same} board(s)"),
                (0, w) => format!("WORSE: worse on {w}, the same on {same} board(s)"),
                (b, w) => format!("MIXED: better on {b}, worse on {w}, the same on {same} board(s)"),
            };
            println!("{:<14} {:<18} {overall}", job, r.name);
            md.push_str(&format!("| {job} | **{}** | all | | | | | | | | **{overall}** |\n", r.name));
        }
        if changed {
            rec.sort_by(|x, y| x.0.cmp(&y.0));
            bench::write_record(&dir, job, &rec)?;
            println!("{:<14} record written: {}", job, dir.join("jobs").join(format!("{job}.record.json")).display());
        }
    }
    if let Some(f) = a.get("summary") {
        let mut prev = std::fs::read_to_string(f).unwrap_or_default();
        prev.push_str(&md);
        std::fs::write(f, prev).map_err(|e| format!("{f}: {e}"))?;
    }
    if a.has("json") {
        println!("{}", Json::Arr(json_rows).pretty());
    }
    Ok(ok)
}

fn frame_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["no-tags", "no-rulers", "no-legend"])?;
    let path = a.board()?;
    let out = a.out(&path)?;
    let (b, mut doc) = kicad::load(&path)?;
    let name = a.get("name").map(|n| n.trim().to_string()).unwrap_or_else(|| pcbcraft::marks::name_of(&b, &path));
    let pins = match a.get("pins") {
        Some("none") => None,
        Some(v) => Some(v.parse::<f64>().map_err(|_| format!("--pins: '{v}' is not a diameter in mm"))?),
        None => Some(1.7),
    };
    let p = pcbcraft::frame::FrameParams { margin: a.num("margin")?.unwrap_or(20.0), tags: !a.has("no-tags"), rulers: !a.has("no-rulers"), pins, legend: !a.has("no-legend"), name };
    let rep = pcbcraft::frame::apply(&b, &mut doc, &p)?;
    keep_original(&path, &out)?;
    pcbcraft::changes::not_open(&out)?;
    std::fs::write(&out, doc.root.write()).map_err(|e| format!("{}: {e}", out.display()))?;
    carry_project(&path, &out);
    println!("frame      board {:.1} x {:.1} mm in a frame of {} mm: {:.1} x {:.1} mm", rep.inner.w(), rep.inner.h(), p.margin, rep.outer.w(), rep.outer.h());
    if !rep.tags.is_empty() {
        let names: Vec<&str> = rep.tags.iter().map(|t| t.0.as_str()).collect();
        println!("  codes    {}", names.join(", "));
    }
    if rep.ruler_mm > 0.0 {
        println!("  rulers   mm along the top and the left, from the board's corner");
    }
    for (n, at, d) in &rep.holes {
        println!("  hole     {n} {d} mm at ({:.2}, {:.2}): a guide pin for a fixture", at.x, at.y);
    }
    let (after, _) = kicad::load(&out)?;
    let chk = drc::check(&after);
    print_check(&after, &chk);
    println!("wrote {}", out.display());
    record(&a, &out, &after, &chk, "frame", &format!("{} mm", p.margin), Json::Null)?;
    Ok(true)
}

/// The ground net: named, or the one called GND.
fn ground_of(b: &Board, a: &Args) -> Result<usize, String> {
    let name = a.get("ground").unwrap_or("GND");
    b.net_id(name).or_else(|| b.net_id(&format!("/{name}"))).ok_or_else(|| format!("no ground net '{name}': name it with --ground"))
}

/// The nets named on the command line (after the board), by name or with a leading /.
fn nets_named(b: &Board, a: &Args) -> Result<Vec<usize>, String> {
    let mut v = Vec::new();
    for w in a.pos.iter().skip(1).flat_map(|w| w.split(',')).filter(|w| !w.is_empty()) {
        v.push(b.net_id(w).or_else(|| b.net_id(&format!("/{w}"))).ok_or_else(|| format!("no net '{w}'"))?);
    }
    if v.is_empty() {
        return Err("name the line's nets after the board".into());
    }
    Ok(v)
}

fn line_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json"])?;
    let path = a.board()?;
    let (b, doc) = kicad::load(&path)?;
    let ground = ground_of(&b, &a)?;
    let nets = nets_named(&b, &a)?;
    let stack = stack_for(&b, &doc, &a).ok().map(|s| s.0);
    let reach = a.num("reach")?.unwrap_or(1.0);
    let reps: Vec<_> = nets.iter().map(|&n| pcbcraft::lines::report(&b, n, ground, stack.as_ref(), reach)).collect();
    if a.has("json") {
        println!("{}", Json::Arr(reps.iter().map(|r| r.to_json()).collect()).pretty());
    } else {
        for r in &reps {
            for l in r.lines() {
                println!("line       {l}");
            }
        }
        // Several nets: a pair or a bundle, and how far their lengths part.
        if reps.len() > 1 {
            let (lo, hi) = reps.iter().fold((f64::INFINITY, 0.0f64), |(lo, hi), r| (lo.min(r.length), hi.max(r.length)));
            let planes = b.plane_layer_mask();
            let delay = stack.as_ref().and_then(|st| pcbcraft::calc::seat(st, 0, planes)).map(|s| s.delay(b.class_of(nets[0]).track_width));
            let longest = reps.iter().max_by(|x, y| x.length.total_cmp(&y.length)).unwrap();
            let shortest = reps.iter().min_by(|x, y| x.length.total_cmp(&y.length)).unwrap();
            println!(
                "lengths    {} longest {:.2} mm, {} shortest {:.2} mm: apart by {:.2} mm{}",
                longest.net,
                hi,
                shortest.net,
                lo,
                hi - lo,
                delay.map(|d| format!(", about {:.1} ps on the front", (hi - lo) * d)).unwrap_or_default()
            );
        }
    }
    Ok(reps.iter().all(|r| r.broken == 0.0))
}

fn fence_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let path = a.board()?;
    let out = a.out(&path)?;
    let (mut b, doc) = kicad::load(&path)?;
    let ground = ground_of(&b, &a)?;
    let nets = nets_named(&b, &a)?;
    let gc = b.class_of(ground);
    let p = pcbcraft::lines::FenceParams {
        ground,
        pitch: a.num("pitch")?.unwrap_or(1.0),
        gap: a.num("gap")?.unwrap_or(0.0),
        side: match a.get("side").unwrap_or("both") {
            "both" => 0,
            "left" => -1,
            "right" => 1,
            o => return Err(format!("--side: both, left or right, not '{o}'")),
        },
        dia: gc.via_dia,
        drill: gc.via_drill,
    };
    let r = pcbcraft::lines::fence(&mut b, &nets, &p);
    println!(
        "fence      {} via(s) to {} laid; left out: other copper {}, edge {}, keep-out {}, another hole {}, no ground zone there {}, beside a ground pad {}, in a pad's way out {}; {} place(s) had one already. They are locked: taking up and --anew leave them (pcbcraft unlock BOARD --net {} frees them)",
        r.placed,
        b.net_name(ground),
        r.near_copper,
        r.edge,
        r.keepout,
        r.hole,
        r.no_ground,
        r.by_pad,
        r.way_out,
        r.had_one,
        b.net_name(ground)
    );
    save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
    let chk = drc::check(&b);
    print_check(&b, &chk);
    println!("wrote {}", out.display());
    let names: Vec<&str> = nets.iter().map(|&n| b.net_name(n)).collect();
    record(&a, &out, &b, &chk, "fence", &names.join(" "), Json::Null)?;
    Ok(r.placed > 0 && chk.count("clearance") == 0)
}

/// A pad by its name, REF.PAD: the part's index and the pad's.
fn pad_by_name(b: &Board, name: &str) -> Result<(usize, usize), String> {
    let (r, pad) = name.split_once('.').ok_or_else(|| format!("{name}: a pad is named REF.PAD (U1.12)"))?;
    let pi = b.parts.iter().position(|p| p.refdes == r).ok_or_else(|| format!("{name}: no part {r}"))?;
    let di = b.parts[pi].pads.iter().position(|p| p.name == pad).ok_or_else(|| format!("{name}: {r} has no pad {pad}"))?;
    Ok((pi, di))
}

/// The symbols' fields onto their footprints.
/// The bill of materials on its own: the lines, what is missing or short, with --prices what the
/// parts cost for N boards, with --from what changed since another state of the board.
fn bom_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::fab::{bom_lines, csv, left_out, ref_key};
    let a = Args::parse(argv, &["prices", "json", "catalogue"])?;
    let path = a.board()?;
    let (b, _) = kicad::load(&path)?;
    let boards = a.num("boards")?.unwrap_or(1.0).max(1.0) as usize;
    let (lines, none) = bom_lines(&b);
    // Price, stock and library of each line with a maker's number, asked slowly and kept on disk.
    let p = pcbcraft::parts::PartsParams::default();
    let mut info: Vec<Option<pcbcraft::parts::Candidate>> = vec![None; lines.len()];
    if a.has("prices") {
        let todo = lines.iter().filter(|l| l.supplier == "JLCPCB" && !l.number.is_empty()).count();
        eprintln!("prices     {todo} part number(s) to look up, at most one question every {} s (answers kept on disk)", p.interval);
        for (i, l) in lines.iter().enumerate() {
            if l.supplier == "JLCPCB" && !l.number.is_empty() {
                info[i] = pcbcraft::parts::by_code(&l.number, &p)?.0;
            }
        }
    }
    let parts: usize = lines.iter().map(|l| l.refs.len()).sum();
    let cost = |i: usize| info[i].as_ref().map(|c| c.price * (lines[i].refs.len() * boards) as f64);
    let total: f64 = (0..lines.len()).filter_map(cost).sum();
    let unknown: Vec<usize> = (0..lines.len()).filter(|&i| a.has("prices") && lines[i].supplier == "JLCPCB" && !lines[i].number.is_empty() && info[i].is_none()).collect();
    // The set-up fee is per part type: a number on several lines counts once.
    let mut extended: Vec<String> = (0..lines.len()).filter(|&i| info[i].as_ref().is_some_and(|c| !c.basic)).map(|i| lines[i].number.clone()).collect();
    extended.sort();
    extended.dedup();
    let short: Vec<usize> = (0..lines.len()).filter(|&i| info[i].as_ref().is_some_and(|c| c.stock < (lines[i].refs.len() * boards) as f64)).collect();
    // A chip size in the footprint that the number's package does not have: the number is another
    // part's (left from a change of footprint, or chosen for another size).
    let misfit: Vec<(usize, String, String)> = (0..lines.len())
        .filter_map(|i| {
            let size = pcbcraft::parts::chip_size(&lines[i].footprint)?;
            let c = info[i].as_ref()?;
            pcbcraft::parts::other_chip_size(&c.package, &size).then(|| (i, size, c.package.clone()))
        })
        .collect();
    let row = |i: usize| -> Vec<String> {
        let l = &lines[i];
        let c = info[i].as_ref();
        vec![
            l.refs.len().to_string(),
            (l.refs.len() * boards).to_string(),
            l.value.clone(),
            l.footprint.clone(),
            l.refs.join(","),
            l.supplier.clone(),
            l.number.clone(),
            l.mpn.clone(),
            c.map(|c| if c.basic { "basic" } else { "extended" }.to_string()).unwrap_or_default(),
            c.map(|c| format!("{}", c.stock)).unwrap_or_default(),
            c.map(|c| format!("{:.4}", c.price)).unwrap_or_default(),
            cost(i).map(|v| format!("{v:.2}")).unwrap_or_default(),
        ]
    };
    let head = ["qty", "for boards", "value", "footprint", "references", "supplier", "number", "manufacturer number", "library", "stock", "unit price", "line cost"];
    // With --catalogue, each line as the organisation's SourceCraft catalogue and the public facts
    // see it: its part, the sellers' offers, the shelf, the watch's warnings and the facts.
    let through_catalogue = |j: Json| -> Json {
        if !a.has("catalogue") {
            return j;
        }
        let facts = pcbcraft::datasheet::all();
        let cat = sourcecraft::catalog::Catalog::open(a.get("org")).ok();
        let watch = cat.as_ref().map(|c| sourcecraft::products::watch(c, &facts)).unwrap_or_default();
        let Ok(sj) = sourcecraft::json::Json::parse(&j.pretty()) else { return j };
        Json::parse(&sourcecraft::bom::enrich(&sj, cat.as_ref(), &facts, &watch).pretty()).unwrap_or(j)
    };
    // Each line's footprint against the public facts of its part (SourceCraft's).
    let facts = pcbcraft::datasheet::all();
    let cat = if facts.is_empty() { Vec::new() } else { pcbcraft::datasheet::catalogue() };
    let checks: Vec<Option<pcbcraft::datasheet::Checked>> = lines
        .iter()
        .map(|l| {
            let number = if l.mpn.is_empty() { &l.number } else { &l.mpn };
            let pads = l.refs.first().and_then(|r| b.parts.iter().find(|p| &p.refdes == r)).map(pcbcraft::datasheet::numbered_pads);
            pcbcraft::datasheet::check(&l.footprint, &pcbcraft::datasheet::numbers_of(number, &l.value, &cat), pads, &facts)
        })
        .collect();
    let line_json = |i: usize| {
        let mut j = Json::Obj(head.iter().zip(row(i)).map(|(h, v)| (h.replace(' ', "_"), Json::from(v.as_str()))).collect());
        if let Some(c) = &checks[i] {
            j.set("datasheet_check", Json::obj(vec![("conflict", c.conflict().into()), ("said", c.say().into()), ("package", c.package.as_str().into())]));
        }
        j
    };
    let json = || {
        through_catalogue(Json::obj(vec![
            ("boards", boards.into()),
            ("lines", Json::Arr((0..lines.len()).map(line_json).collect())),
            ("parts", parts.into()),
            ("no_number", Json::Arr(none.iter().map(|r| r.as_str().into()).collect())),
            ("left_out", Json::Arr(left_out(&b).iter().map(|(r, why)| Json::obj(vec![("ref", r.as_str().into()), ("why", (*why).into())])).collect())),
            ("cost", if a.has("prices") { ((total * 100.0).round() / 100.0).into() } else { Json::Null }),
        ]))
    };
    if let Some(o) = a.get("o") {
        let text = if o.ends_with(".json") {
            json().pretty() + "\n"
        } else if o.ends_with(".md") {
            let mut t = format!("| {} |\n|{}|\n", head.join(" | "), head.iter().map(|_| "---").collect::<Vec<_>>().join("|"));
            for i in 0..lines.len() {
                t.push_str(&format!("| {} |\n", row(i).iter().map(|c| c.replace('|', "\\|")).collect::<Vec<_>>().join(" | ")));
            }
            t
        } else {
            let mut t = head.join(",") + "\n";
            for i in 0..lines.len() {
                t.push_str(&(row(i).iter().map(|c| csv(c)).collect::<Vec<_>>().join(",") + "\n"));
            }
            t
        };
        std::fs::write(o, text).map_err(|e| format!("{o}: {e}"))?;
    }
    if a.has("json") {
        println!("{}", json().pretty());
        return Ok(none.is_empty());
    }
    println!("bom        {} line(s), {} part(s) a board{}", lines.len(), parts, if boards > 1 { format!(", {} for {boards} boards", parts * boards) } else { String::new() });
    for (i, line) in lines.iter().enumerate() {
        let r = row(i);
        let refs = if line.refs.len() > 6 { format!("{} +{}", line.refs[..5].join(","), line.refs.len() - 5) } else { r[4].clone() };
        println!(
            "  {:>3} {:<14} {:<22} {:<26} {:<10}{}",
            r[if boards > 1 { 1 } else { 0 }],
            r[2].chars().take(14).collect::<String>(),
            r[3].chars().take(22).collect::<String>(),
            refs,
            if r[6].is_empty() { "-".to_string() } else { r[6].clone() },
            if a.has("prices") { format!(" {:<8} {:>9} {:>8} {:>8}", r[8], r[9], r[10], r[11]) } else { String::new() }
        );
    }
    if !none.is_empty() {
        println!("no number  {} part(s) without a supplier's number: {} (pcbcraft parts BOARD finds them)", none.len(), none.join(" "));
    }
    if !facts.is_empty() {
        let n = checks.iter().flatten().count();
        let bad: Vec<String> = lines.iter().zip(&checks).filter_map(|(l, c)| c.as_ref().filter(|c| c.conflict()).map(|c| format!("{} ({}): {}", l.refs.join(","), l.value, c.say()))).collect();
        println!("datasheet  {n} of {} line(s) checked against the public facts of their part{}", lines.len(), if bad.is_empty() { String::new() } else { format!("; {} conflict(s), pcbcraft packages BOARD tells more:", bad.len()) });
        for w in &bad {
            println!("  conflict {w}");
        }
    }
    let out = left_out(&b);
    if !out.is_empty() {
        println!("left out   {}", out.iter().map(|(r, why)| format!("{r} ({why})")).collect::<Vec<_>>().join(", "));
    }
    if a.has("prices") {
        if !unknown.is_empty() {
            println!("unknown    the fab does not know: {}", unknown.iter().map(|&i| lines[i].number.clone()).collect::<Vec<_>>().join(" "));
        }
        for (i, size, package) in &misfit {
            println!("misfit     {} ({}): the footprint is {size}, {} is {package}: pcbcraft parts BOARD --only {} finds the right one", lines[*i].refs.join(","), lines[*i].value, lines[*i].number, lines[*i].refs.join(","));
        }
        if !short.is_empty() {
            println!("short      not enough in stock for {boards} board(s): {}", short.iter().map(|&i| format!("{} ({} wanted, {} there)", lines[i].number, lines[i].refs.len() * boards, info[i].as_ref().unwrap().stock)).collect::<Vec<_>>().join(", "));
        }
        println!("extended   {} part type(s) outside the fab's basic library: each is a set-up fee at assembly{}", extended.len(), if extended.is_empty() { String::new() } else { format!(" ({})", extended.join(" ")) });
        println!("cost       {:.2} for the parts of {boards} board(s), {:.2} a board, at the fab's small-quantity prices in its currency; boards, assembly and fees come on top", total, total / boards as f64);
    } else {
        println!("next       --prices looks up price, stock and library of each number (slowly, kept on disk); --boards N for N boards");
    }
    if let Some(from) = a.get("from") {
        let (old, _) = board_state(&path, from)?;
        let (was, _) = bom_lines(&old);
        let find = |ls: &[pcbcraft::fab::BomLine], r: &str| ls.iter().find(|l| l.refs.iter().any(|x| x == r)).cloned();
        let mut refs: Vec<String> = lines.iter().chain(was.iter()).flat_map(|l| l.refs.clone()).collect();
        refs.sort_by_key(|r| ref_key(r));
        refs.dedup();
        let mut changed = 0;
        for r in refs {
            match (find(&was, &r), find(&lines, &r)) {
                (None, Some(n)) => println!("  new      {r}: {} {} {}", n.value, n.footprint, n.number),
                (Some(o), None) => println!("  gone     {r}: {} {} {}", o.value, o.footprint, o.number),
                (Some(o), Some(n)) if (o.value.as_str(), o.footprint.as_str(), o.number.as_str()) != (n.value.as_str(), n.footprint.as_str(), n.number.as_str()) => {
                    let mut what = Vec::new();
                    if o.value != n.value {
                        what.push(format!("{} → {}", o.value, n.value));
                    }
                    if o.footprint != n.footprint {
                        what.push(format!("{} → {}", o.footprint, n.footprint));
                    }
                    if o.number != n.number {
                        what.push(format!("{} → {}", if o.number.is_empty() { "-" } else { &o.number }, if n.number.is_empty() { "-" } else { &n.number }));
                    }
                    println!("  changed  {r}: {}", what.join(", "));
                }
                _ => continue,
            }
            changed += 1;
        }
        println!("since {from}  {changed} part(s) changed in the bill of materials");
    }
    if let Some(o) = a.get("o") {
        println!("wrote {o}");
    }
    Ok(none.is_empty())
}

/// A changed schematic into a routed board: what differs, in the board's terms, and with --apply
/// written, the copper of changed pads taken up and those nets left open for `route --link`.
fn update_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["apply"])?;
    let path = a.board()?;
    let sch = a.get("schematic").map(PathBuf::from).unwrap_or_else(|| path.with_extension("kicad_sch"));
    if !sch.exists() {
        return Err(format!("{}: no schematic there; give it with --schematic", sch.display()));
    }
    let apply = a.has("apply");
    // Where it goes is settled before any work is spent; the list alone writes nothing.
    let out = if apply { a.out(&path)? } else { path.clone() };
    if apply && out == path {
        if pcbcraft::changes::since_last_point(&path)?.is_some_and(|c| !c.is_empty()) {
            return Err("the board was changed by hand since the last restore point: say first what is done with that (pcbcraft changes)".into());
        }
        if pcbcraft::changes::open_in_kicad(&path) {
            return Err("KiCad has the board open: close it there first, so that the two do not write over each other".into());
        }
    }
    let (b, doc, plan, done) = pcbcraft::update::update(&path, &sch, apply)?;
    println!("update     {} change(s) from {}", plan.changes.len(), sch.display());
    for c in &plan.changes {
        println!("  {}", c.line());
    }
    for c in &plan.skipped {
        println!("  not done   {}", c.line().trim_start());
    }
    for n in &plan.notes {
        println!("  note       {n}");
    }
    if plan.changes.is_empty() {
        if !plan.skipped.is_empty() {
            println!("nothing written: no change could be made");
            return Ok(false);
        }
        println!("nothing to do: the board is as the schematic says");
        return Ok(true);
    }
    let renames: Vec<(String, String)> = plan.changes.iter().filter_map(|c| match c {
        pcbcraft::update::Change::Rename { from, to } => Some((from.clone(), to.clone())),
        _ => None,
    }).collect();
    if !apply {
        for l in pcbcraft::update::carry_names(&path, &renames, &plan.living, false)? {
            println!("  {l}");
        }
        println!("next       --apply writes them; the copper that ends in a changed pad is taken up and its nets left open");
        return Ok(true);
    }
    save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
    // The project's files follow the names when the board written is the project's own.
    let mut b = b;
    if out == path && !renames.is_empty() {
        for l in pcbcraft::update::carry_names(&path, &renames, &plan.living, true)? {
            println!("  {l}");
        }
        // The classes as the project now has them, for the check.
        b = kicad::load(&out)?.0;
    }
    let chk = drc::check(&b);
    println!("copper     {} track(s) and {} via(s) taken up where pads changed", done.tracks, done.vias);
    print_check(&b, &chk);
    println!("wrote {}", out.display());
    if !done.open.is_empty() {
        let links: Vec<String> = done.open.iter().map(|n| format!("--link '{n}'")).collect();
        println!("next       pcbcraft route {} {}", out.display(), links.join(" "));
    }
    if b.waiting().iter().any(|w| *w) {
        println!("next       new parts wait beside the board: pcbcraft room BOARD REF --near X,Y finds them a place, move puts them there");
    }
    record(&a, &out, &b, &chk, "update", &format!("{} change(s) from the schematic", plan.changes.len()), Json::Null)?;
    // A change not made is a failure the caller sees, though the rest was written.
    Ok(plan.skipped.is_empty())
}

fn fields_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let path = a.board()?;
    let sch = a.get("schematic").map(PathBuf::from).unwrap_or_else(|| path.with_extension("kicad_sch"));
    if !sch.exists() {
        return Err(format!("{}: no schematic there; give it with --schematic", sch.display()));
    }
    let out = a.out(&path)?;
    let (b, mut doc) = kicad::load(&path)?;
    let remove: Vec<String> = a.get("remove").map(|r| r.split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect()).unwrap_or_default();
    let rep = pcbcraft::import::sync_fields(&mut doc.root, &sch, &remove)?;
    let list = |v: &[(String, usize)]| if v.is_empty() { "none".to_string() } else { v.iter().map(|(n, k)| format!("{n} {k}")).collect::<Vec<_>>().join(", ") };
    println!("fields     from {}: added {}; changed {}{}", sch.display(), list(&rep.added), list(&rep.changed), if remove.is_empty() { String::new() } else { format!("; removed {}", list(&rep.removed)) });
    if !rep.extra.is_empty() {
        println!("  extra      {} on footprints, not on their symbols: set on the board, or left from a field the schematic no longer has.", list(&rep.extra));
        println!("             They stay; --remove {} takes the named ones away where the symbol has none", rep.extra.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join(","));
    }
    if !rep.no_symbol.is_empty() {
        println!("  no symbol  {} part(s) on the board: {}", rep.no_symbol.len(), rep.no_symbol.iter().take(10).cloned().collect::<Vec<_>>().join(" "));
    }
    if !rep.no_part.is_empty() {
        println!("  no part    {} symbol(s) not on the board: {}", rep.no_part.len(), rep.no_part.iter().take(10).cloned().collect::<Vec<_>>().join(" "));
    }
    if rep.added.is_empty() && rep.changed.is_empty() && rep.removed.is_empty() {
        println!("nothing to write: the footprints have their symbols' fields");
        return Ok(true);
    }
    save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
    println!("wrote {}", out.display());
    if !a.has("o") {
        let chk = drc::check(&b);
        save_point(&out, "fields", "the symbols' fields onto the footprints", Json::Null, project::characterize(&b, &chk))?;
    }
    Ok(true)
}

/// `pcbcraft quote BOARD`: the figures a fab's price depends on, for the order form and to keep
/// a quote with.
fn quote_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["prices", "json"])?;
    let path = a.board()?;
    let (b, doc) = kicad::load(&path)?;
    // A design variant: the parts as fitted in it; the board itself is the same.
    let variant = pcbcraft::variant::find(&b, a.get("variant").unwrap_or(""))?;
    let b = pcbcraft::variant::apply(&b, &variant)?;
    if !variant.is_empty() && !a.has("json") {
        println!("variant    {variant}: {} part(s) fitted", b.parts.iter().filter(|p| pcbcraft::fab::fitted(p)).count());
    }
    let boards = a.num("boards")?.unwrap_or(5.0).max(1.0) as usize;
    // A fab's form lets the thickness be chosen: a quote asked for another one than the board
    // file says is kept with the thickness it was asked for.
    let thickness = match a.num("thickness")? {
        Some(t) if t > 0.0 => t,
        Some(_) => return Err("--thickness: a thickness in mm".into()),
        None => pcbcraft::enclosure::board_thickness(&doc),
    };
    let f = pcbcraft::quote::figures(&b, thickness);
    let (lines, none) = pcbcraft::fab::bom_lines(&b);
    let mut j = Json::obj(vec![("board", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into()), ("boards", boards.into()), ("figures", f.to_json())]);
    if !variant.is_empty() {
        j.set("variant", variant.as_str().into());
    }
    // The fab's own view of the parts: which kinds cost a set-up fee, and what the parts cost.
    let mut parts_line = String::new();
    if a.has("prices") {
        let p = pcbcraft::parts::PartsParams::default();
        let todo = lines.iter().filter(|l| l.supplier == "JLCPCB" && !l.number.is_empty()).count();
        eprintln!("prices     {todo} part number(s) to look up, at most one question every {} s (answers kept on disk)", p.interval);
        let (mut basic, mut extended, mut unknown, mut cost) = (Vec::new(), Vec::new(), 0usize, 0.0);
        for l in &lines {
            if l.supplier != "JLCPCB" || l.number.is_empty() {
                continue;
            }
            match pcbcraft::parts::by_code(&l.number, &p)?.0 {
                Some(c) => {
                    cost += c.price * l.refs.len() as f64;
                    if c.basic { basic.push(l.number.clone()) } else { extended.push(l.number.clone()) }
                }
                None => unknown += 1,
            }
        }
        // A number on several lines is one kind to the maker.
        for v in [&mut basic, &mut extended] {
            v.sort();
            v.dedup();
        }
        let other = lines.iter().filter(|l| l.supplier != "JLCPCB" || l.number.is_empty()).count();
        j.set("parts", Json::obj(vec![("fab", "jlcpcb".into()), ("basic_kinds", basic.len().into()), ("extended_kinds", extended.len().into()), ("unknown", unknown.into()), ("without_makers_number", other.into()), ("cost_a_board", ((cost * 10000.0).round() / 10000.0).into()), ("currency", "USD".into())]));
        let unnamed = if none.is_empty() { String::new() } else { format!(" ({} part(s): {})", none.len(), none.join(" ")) };
        parts_line = format!(
            "parts      {} kind(s) in the fab's basic library, {} extended (a fee each), {} it does not know, {} kind(s) without its number{unnamed}\n           {:.2} USD a board, {:.2} USD for {boards}, at the fab's price for a few pieces (its own line is lower for many boards), without the kinds that have no number",
            basic.len(),
            extended.len(),
            unknown,
            other,
            cost,
            cost * boards as f64
        );
    }
    if a.has("json") {
        println!("{}", j.pretty());
        return Ok(true);
    }
    println!("quote      {}, {boards} board(s)", path.display());
    println!("board      {:.1} x {:.1} mm ({:.1} cm2), {} layers, {:.1} mm thick", f.width, f.height, f.area(), f.layers, f.thickness);
    println!("outline    {}, {} cut(s) inside it, {:.0} mm for the mill in all", if f.shaped { "shaped (not its own box)" } else { "a rectangle" }, f.cutouts, f.milled);
    println!("copper     narrowest track {} mm, clearance {} mm by the rules, smallest hole {} mm; {} vias{}, {} drilled holes in all", f.track, f.clearance, f.hole, f.vias, if f.blind > 0 { format!(" ({} blind or buried)", f.blind) } else { String::new() }, f.holes);
    println!("assembly   {} part(s) on the front, {} on the back ({} side(s)); {} kind(s); {} surface-mount joints, {} through-hole joints on {} part(s); {} not fitted", f.front, f.back, f.sides(), f.kinds, f.smd_joints, f.hole_joints, f.hole_parts, f.not_fitted);
    if !parts_line.is_empty() {
        println!("{parts_line}");
    } else if !none.is_empty() {
        println!("parts      {} part(s) without a supplier's number; --prices asks the fab about the rest", none.len());
    }
    println!("next       when the fab has quoted {boards} board(s), keep the quote with these figures (the lines and the choices as its page names them):");
    println!("           pcbcraft quote {} --boards {boards} --prices --json | sourcecraft product quote PRODUCT - --fab NAME --total PRICE --lines board=PRICE,assembly=PRICE,parts=PRICE,shipping=PRICE --options finish=enig,colour=green", path.display());
    Ok(true)
}

/// Each part's package as its footprint's name tells it, beside its datasheet and part number:
/// the AI reads the datasheet and says whether the two agree (the schematic skill).
fn packages_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json"])?;
    let path = a.board()?;
    // [ref, value, footprint, datasheet, part number, marking]
    let mut rows: Vec<[String; 6]> = Vec::new();
    // The numbered pads of each part on a board, held against the datasheet's pins.
    let mut pads: Vec<Option<usize>> = Vec::new();
    let datasheet = |fields: &[(String, String)]| fields.iter().find(|(k, v)| k.eq_ignore_ascii_case("datasheet") && v.trim() != "~").map(|f| f.1.trim().to_string()).unwrap_or_default();
    let number = |fields: &[(String, String)]| {
        fields
            .iter()
            .find(|(k, v)| matches!(k.to_lowercase().replace([' ', '_', '-', '#'], "").as_str(), "mpn" | "manufacturerpartnumber" | "mfgpn" | "mfrpn" | "partnumber" | "lcsc") && !v.trim().is_empty())
            .map(|f| f.1.trim().to_string())
            .unwrap_or_default()
    };
    if path.extension().is_some_and(|e| e == "kicad_sch") {
        let s = pcbcraft::schematic::load(&path, false)?;
        let mut seen = std::collections::HashSet::new();
        for y in s.sheets.iter().flat_map(|sh| sh.symbols.iter()) {
            if y.power || y.reference.is_empty() || y.reference.starts_with('#') || !seen.insert(y.reference.clone()) {
                continue;
            }
            rows.push([y.reference.clone(), y.value.clone(), y.footprint.clone(), datasheet(&y.fields), number(&y.fields), pcbcraft::package::marking(&y.fields)]);
            pads.push(None);
        }
    } else {
        let (b, _) = kicad::load(&path)?;
        for p in &b.parts {
            rows.push([p.refdes.clone(), p.value.clone(), p.footprint.clone(), datasheet(&p.fields), pcbcraft::parts::manufacturer_number(p).map(str::to_string).unwrap_or_else(|| number(&p.fields)), pcbcraft::package::marking(&p.fields)]);
            pads.push(Some(pcbcraft::datasheet::numbered_pads(p)));
        }
    }
    // R2 before R10.
    let key = |r: &str| {
        let head: String = r.chars().take_while(|c| !c.is_ascii_digit()).collect();
        let num: usize = r[head.len()..].chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0);
        (head, num, r.to_string())
    };
    let mut rows: Vec<([String; 6], Option<usize>)> = rows.into_iter().zip(pads).collect();
    rows.sort_by_key(|r| key(&r.0[0]));
    // Against the public facts read from each part's datasheet (SourceCraft's).
    let facts = pcbcraft::datasheet::all();
    let cat = if facts.is_empty() { Vec::new() } else { pcbcraft::datasheet::catalogue() };
    let checked: Vec<Option<pcbcraft::datasheet::Checked>> = rows.iter().map(|(r, n)| pcbcraft::datasheet::check(&r[2], &pcbcraft::datasheet::numbers_of(&r[4], &r[1], &cat), *n, &facts)).collect();
    let conflicts = checked.iter().flatten().filter(|c| c.conflict()).count();
    let rows: Vec<[String; 6]> = rows.into_iter().map(|r| r.0).collect();
    if a.has("json") {
        let list = rows
            .iter()
            .zip(&checked)
            .map(|(r, c)| {
                let mut j = Json::obj(vec![
                    ("ref", r[0].as_str().into()),
                    ("value", r[1].as_str().into()),
                    ("footprint", r[2].as_str().into()),
                    ("package", pcbcraft::package::json(&r[2])),
                    ("datasheet", r[3].as_str().into()),
                    ("number", r[4].as_str().into()),
                    ("marking", r[5].as_str().into()),
                ]);
                if let Some(c) = c {
                    let verdict = match &c.verdict {
                        pcbcraft::datasheet::Verdict::Listed => "listed",
                        pcbcraft::datasheet::Verdict::SamePackage => "same package",
                        pcbcraft::datasheet::Verdict::Conflict(_) => "conflict",
                        pcbcraft::datasheet::Verdict::NotCompared => "not compared",
                    };
                    j.set("datasheet_check", Json::obj(vec![("verdict", verdict.into()), ("said", c.say().into()), ("package", c.package.as_str().into()), ("marking", c.marking.as_str().into()), ("doc", c.doc.as_str().into())]));
                }
                j
            })
            .collect();
        println!("{}", Json::Arr(list).pretty());
        return Ok(conflicts == 0);
    }
    let mut unknown = 0;
    let mut unsure = 0;
    for (r, c) in rows.iter().zip(&checked) {
        let p = pcbcraft::package::of(&r[2]);
        let name = match &p {
            Some(p) if p.sure => p.name.clone(),
            Some(p) => {
                unsure += 1;
                format!("{}?", p.name)
            }
            None => {
                unknown += 1;
                "-".to_string()
            }
        };
        println!("{:<6} {:<12} {:<16} {}", r[0], r[1], name, p.map(|p| p.about).unwrap_or_default());
        println!("{:<6} footprint {}", "", if r[2].is_empty() { "none" } else { &r[2] });
        if !r[4].is_empty() {
            println!("{:<6} number    {}", "", r[4]);
        }
        if !r[3].is_empty() {
            println!("{:<6} datasheet {}", "", r[3]);
        }
        if !r[5].is_empty() {
            println!("{:<6} marking   {}", "", r[5]);
        }
        if let Some(c) = c {
            println!("{:<6} checked   {}", "", c.say());
            if r[5].is_empty() && !c.marking.is_empty() {
                println!("{:<6} marking   {} (from the datasheet)", "", c.marking);
            }
        }
    }
    let unsure = if unsure > 0 { format!("; {unsure} not sure (?)") } else { String::new() };
    println!("{} part(s); {} with no package in the footprint's name{unsure}", rows.len(), unknown);
    let n_checked = checked.iter().flatten().count();
    if n_checked > 0 || !facts.is_empty() {
        println!("datasheet  {n_checked} of {} checked against the public facts of their number{}", rows.len(), if conflicts > 0 { format!("; {conflicts} CONFLICT(S): the footprint does not fit the part, put it right before the board is made") } else { String::new() });
    }
    Ok(conflicts == 0)
}

/// The project's notes on the board: read, written, settled.
fn notes_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::notes::{Anchor, Notes, KINDS};
    let a = Args::parse(argv, &["json", "all"])?;
    let path = a.board()?;
    if !path.is_file() {
        return Err(format!("{}: no such board", path.display()));
    }
    let mut n = Notes::read(&path)?;
    let written = if let Some(text) = a.get("add") {
        let kind = a.get("kind").unwrap_or("note");
        if !KINDS.iter().any(|k| k.0 == kind) || kind == "done" {
            return Err(format!("--kind {kind}: one of {}", KINDS.iter().filter(|k| k.0 != "done").map(|k| k.0).collect::<Vec<_>>().join(", ")));
        }
        if text.trim().is_empty() {
            return Err("--add: the note says nothing".into());
        }
        // Points and areas hold commas of their own: --about takes words by the comma unless
        // they are all numbers, and may be given more than once.
        let mut about = Vec::new();
        for v in a.all("about") {
            let words: Vec<&str> = v.split(',').map(|w| w.trim()).filter(|w| !w.is_empty()).collect();
            if words.iter().all(|w| w.parse::<f64>().is_ok()) && (words.len() == 2 || words.len() == 4) {
                about.push(Anchor::parse(&words.join(",")));
            } else {
                about.extend(words.iter().map(|w| Anchor::parse(w)));
            }
        }
        let by = a.get("by").map(String::from).unwrap_or_else(|| pcbcraft::notes::default_by(&path));
        let id = n.add(kind, about, &by, text, &path);
        Some(format!("noted      N{id} {kind}"))
    } else if let Some(id) = a.get("done") {
        let id: u32 = id.trim_start_matches(['N', 'n']).parse().map_err(|_| format!("--done {id}: give the note's number"))?;
        n.settle(id, a.get("say"))?;
        Some(format!("settled    N{id}"))
    } else {
        None
    };
    if let Some(w) = written {
        workspace::guard(&path)?;
        n.save()?;
        println!("{w}");
        println!("wrote {}", n.file.display());
        // In the workspace the note goes into the project's history at once, on its own: a
        // restore point brings the board back, never the notes.
        if workspace::holds(&path) {
            let dir = n.file.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
            let name = pcbcraft::notes::FILE;
            let git = |args: &[&str]| std::process::Command::new("git").current_dir(dir).args(args).output().map(|o| o.status.success()).unwrap_or(false);
            if git(&["add", "--", name]) && git(&["commit", "-q", "-m", &format!("notes: {}", w.split_whitespace().skip(1).collect::<Vec<_>>().join(" ")), "--", name]) {
                println!("committed  to the project's history");
            }
        }
        return Ok(true);
    }
    let want: Vec<String> = a.pos.iter().skip(1).cloned().collect();
    let ab = pcbcraft::watch::About {
        refs: want.iter().filter(|w| matches!(Anchor::parse(w), Anchor::Part(_))).cloned().collect(),
        nets: want.iter().filter(|w| matches!(Anchor::parse(w), Anchor::Net(_))).cloned().collect(),
        at: want.iter().filter_map(|w| match Anchor::parse(w) { Anchor::Point(x, y) => Some((x, y, 0.0)), _ => None }).collect(),
        boxes: want.iter().filter_map(|w| match Anchor::parse(w) { Anchor::Area(b) => Some(b), _ => None }).collect(),
    };
    let shown: Vec<&pcbcraft::notes::Note> = n
        .notes
        .iter()
        .filter(|m| a.has("all") || m.kind != "done")
        .filter(|m| a.get("kind").is_none_or(|k| m.kind == k))
        .filter(|m| want.is_empty() || m.concerns(&ab))
        .collect();
    if a.has("json") {
        let j = Json::Arr(
            shown
                .iter()
                .map(|m| {
                    Json::obj(vec![
                        ("id", (m.id as f64).into()),
                        ("kind", m.kind.as_str().into()),
                        ("about", Json::Arr(m.about.iter().map(|x| Json::from(x.text().as_str())).collect())),
                        ("date", m.date.as_str().into()),
                        ("by", m.by.as_str().into()),
                        ("text", m.text.as_str().into()),
                    ])
                })
                .collect(),
        );
        println!("{}", j.write());
        return Ok(true);
    }
    let settled = n.notes.iter().filter(|m| m.kind == "done").count();
    println!(
        "notes      {} in {}{}",
        shown.len(),
        n.file.display(),
        if settled > 0 && !a.has("all") { format!(" ({settled} settled not shown: --all)") } else { String::new() }
    );
    if n.notes.is_empty() {
        println!("  none yet: pcbcraft notes BOARD --add TEXT --about U8 --kind decision");
    }
    for m in shown {
        let about: Vec<String> = m.about.iter().map(|x| x.text()).collect();
        let mut lines = m.text.lines();
        println!("  N{:<3} {:<8} {:<16} {} {}: {}", m.id, m.kind, about.join(" "), m.date, m.by, lines.next().unwrap_or(""));
        for l in lines {
            println!("{:>40}{l}", "");
        }
    }
    Ok(true)
}

/// The parts' 3D models: where they are, and models given or made where they are not.
fn models_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::models;
    let a = Args::parse(argv, &["json"])?;
    let path = a.board()?;
    // Models of the project are named by ${KIPRJMOD}, the folder of the board KiCad opens: the one
    // written, so they are copied beside that.
    let writes = a.has("set") || a.has("make") || a.has("seat") || a.has("fetch");
    let out = if writes { a.out(&path)? } else { path.clone() };
    let project = out.parent().map(|p| if p.as_os_str().is_empty() { Path::new(".") } else { p }).unwrap_or(Path::new(".")).to_path_buf();
    let (b, mut doc) = kicad::load(&path)?;
    let triple = |name: &str| -> Result<[f64; 3], String> {
        match a.get(name) {
            None => Ok([0.0; 3]),
            Some(v) => {
                let n: Vec<f64> = v.split(',').map(|x| x.trim().parse::<f64>()).collect::<Result<_, _>>().map_err(|_| format!("--{name}: '{v}' is not X,Y,Z"))?;
                (n.len() == 3).then(|| [n[0], n[1], n[2]]).ok_or(format!("--{name}: '{v}' is not X,Y,Z"))
            }
        }
    };
    let part_of = |r: &str| b.parts.iter().position(|p| p.refdes == r).ok_or(format!("no part {r} on the board"));
    let mut wrote = Vec::new();
    for s in a.all("set") {
        let (r, f) = s.split_once(':').ok_or(format!("--set {s}: give REF:FILE"))?;
        let i = part_of(r)?;
        let mut file = PathBuf::from(f);
        // A path as the project names it: from the board's folder, or the one written to.
        let board_dir = path.parent().map(|p| if p.as_os_str().is_empty() { Path::new(".") } else { p }).unwrap_or(Path::new(".")).to_path_buf();
        for d in [&board_dir, &project] {
            if !file.is_file() && d.join(f).is_file() {
                file = d.join(f);
            }
        }
        if !file.is_file() {
            if let Some(lib) = pcbcraft::enclosure::model_dir() {
                if lib.join(f).is_file() {
                    file = lib.join(f);
                }
            }
        }
        if !file.is_file() {
            return Err(format!("--set {s}: no file {f}, here, beside the board or in KiCad's model libraries"));
        }
        let (name, copy) = models::name_for(&file, &b, &project)?;
        models::set_model(doc.part_node_mut(i).ok_or("the part's footprint was not found in the file")?, &name, triple("offset")?, triple("rotate")?);
        wrote.push(format!("{r} {name}{}", copy.map(|c| format!(" (copied to {})", c.display())).unwrap_or_default()));
    }
    let inset = a.num("inset")?.unwrap_or(0.25);
    for m in a.all("make") {
        let (r, h) = m.split_once(':').ok_or(format!("--make {m}: give REF:HEIGHT"))?;
        let h: f64 = h.parse().map_err(|_| format!("--make {m}: '{h}' is not a height in mm"))?;
        let i = part_of(r)?;
        let p = &b.parts[i];
        let stem: String = p.footprint.rsplit(':').next().unwrap_or(r).chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
        let dir = project.join("3dmodels");
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let file = dir.join(format!("{stem}.box.wrl"));
        std::fs::write(&file, models::box_model(p, h, inset, [0.15, 0.15, 0.16])).map_err(|e| format!("{}: {e}", file.display()))?;
        let name = format!("${{KIPRJMOD}}/3dmodels/{stem}.box.wrl");
        models::set_model(doc.part_node_mut(i).ok_or("the part's footprint was not found in the file")?, &name, [0.0; 3], [0.0; 3]);
        wrote.push(format!("{r} {name} (a box {h} mm high)"));
    }
    // From LCSC's library by the part's number (its LCSC field, or the one given): the STEP file
    // into the project's 3dmodels, then seated, as LCSC's models have their origin in the middle.
    let mut seats = a.all("seat");
    for f in a.all("fetch") {
        let (r, given) = match f.split_once(':') {
            Some((r, c)) => (r.to_string(), Some(c.to_string())),
            None => (f.clone(), None),
        };
        let i = part_of(&r)?;
        let code = given.or_else(|| pcbcraft::fab::part_number(&b.parts[i]).map(String::from)).ok_or(format!("--fetch {r}: the part has no LCSC number: give one, --fetch {r}:C12345"))?;
        match models::fetch_lcsc(&code, &project.join("3dmodels"), &r) {
            Ok((file, title)) => {
                let name = format!("${{KIPRJMOD}}/3dmodels/{}", file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                models::set_model(doc.part_node_mut(i).ok_or("the part's footprint was not found in the file")?, &name, [0.0; 3], [0.0; 3]);
                wrote.push(format!("{r} {name} (LCSC {code}, {title})"));
                seats.push(r);
            }
            Err(e) => println!("fetch      {r}: {e}; a part of the same series and body may have one: --fetch {r}:C…"),
        }
    }
    // Seated: the model's lowest point on the board's face, as a model made with its origin in its
    // middle (EasyEDA's, many makers') needs.
    for r in seats {
        let i = part_of(&r)?;
        let (now, _) = kicad::reparse(&doc, &path)?;
        let p = &now.parts[i];
        let m = p.model.clone().ok_or(format!("--seat {r}: the part has no model"))?;
        let _ = models::prepare(&now, &project);
        let (_, z0, _) = pcbcraft::enclosure::model_box(p, &project, &mut HashMap::new()).ok_or(format!("--seat {r}: its model cannot be read"))?;
        // A part with pins by its pins: the tips into the holes, the body's bottom on the board. An
        // edge connector holds the board between its legs and reaches below the face on purpose.
        let points = if p.is_through() { pcbcraft::enclosure::model_points(p, &project) } else { None };
        if let Some(f) = points.and_then(|v| pcbcraft::pinfit::fit(p, &v)) {
            models::set_model(doc.part_node_mut(i).ok_or("the part's footprint was not found in the file")?, &m.path, f.offset, f.rotate);
            let n = |v: [f64; 3]| v.map(pcbcraft::sexpr::fmt_num).join(",");
            let also = if f.also.is_empty() { String::new() } else { format!("; its pins fit as well turned by {} degrees: look where pin 1 is", f.also.iter().map(|t| pcbcraft::sexpr::fmt_num(*t)).collect::<Vec<_>>().join(", ")) };
            wrote.push(format!("{r} seated by its pins, {} of {} holes: --offset {} --rotate {}{also}", f.filled, f.holes, n(f.offset), n(f.rotate)));
            continue;
        }
        if pcbcraft::pinfit::edge_mounted(p) {
            wrote.push(format!("{r} left at its height: it holds the board's edge between its pads and reaches below the face; set it with --set and --offset X,Y,Z if it stands wrong"));
            continue;
        }
        let offset = [m.offset[0], m.offset[1], m.offset[2] - z0];
        models::set_model(doc.part_node_mut(i).ok_or("the part's footprint was not found in the file")?, &m.path, offset, m.rotate);
        wrote.push(format!("{r} seated: --offset {},{},{}", pcbcraft::sexpr::fmt_num(offset[0]), pcbcraft::sexpr::fmt_num(offset[1]), pcbcraft::sexpr::fmt_num(offset[2])));
    }
    let b = if wrote.is_empty() {
        b
    } else {
        let (b2, doc2) = kicad::reparse(&doc, &path)?;
        save_over(&b2, &doc2, &path, &out, &kicad::SaveOptions::default())?;
        // Written to another folder: the project's own models come along, or ${KIPRJMOD} finds none.
        let from = path.parent().map(|p| if p.as_os_str().is_empty() { Path::new(".") } else { p }).unwrap_or(Path::new("."));
        if std::fs::canonicalize(from).ok() != std::fs::canonicalize(&project).ok() {
            let mut carried = 0;
            for m in b2.parts.iter().filter_map(|p| p.model.as_ref()) {
                let Some(rest) = m.path.strip_prefix("${KIPRJMOD}/") else { continue };
                for ext in ["", "wrl", "step", "stp"] {
                    let src = if ext.is_empty() { from.join(rest) } else { from.join(rest).with_extension(ext) };
                    let dst = if ext.is_empty() { project.join(rest) } else { project.join(rest).with_extension(ext) };
                    if src.is_file() && !dst.is_file() {
                        if let Some(d) = dst.parent() {
                            let _ = std::fs::create_dir_all(d);
                        }
                        if std::fs::copy(&src, &dst).is_ok() {
                            carried += 1;
                        }
                    }
                }
            }
            if carried > 0 {
                println!("carried    {carried} model file(s) of the project to {}", project.join("3dmodels").display());
            }
        }
        for w in &wrote {
            println!("model      {w}");
        }
        println!("wrote {}", out.display());
        if !a.has("o") {
            let chk = drc::check(&b2);
            save_point(&out, "models", "3D models given to parts", Json::Null, project::characterize(&b2, &chk))?;
        }
        b2
    };
    // STEP models are read through VRML copies KiCad makes once; without KiCad they are not read.
    match models::prepare(&b, &project) {
        Ok(0) => {}
        Ok(made) if !a.has("json") => println!("convert    {made} STEP model(s) made drawable, kept in {}", models::cache_dir().display()),
        Ok(_) => {}
        Err(e) if !a.has("json") => println!("convert    the STEP models could not be read: {e}"),
        Err(_) => {}
    }
    let rows = models::survey(&b, &project);
    if a.has("json") {
        let j = Json::Arr(
            rows.iter()
                .map(|r| {
                    let p = &b.parts[r.part];
                    Json::obj(vec![
                        ("ref", p.refdes.as_str().into()),
                        ("footprint", p.footprint.as_str().into()),
                        ("model", p.model.as_ref().map(|m| Json::from(m.path.as_str())).unwrap_or(Json::Null)),
                        ("state", r.state.into()),
                        ("file", r.file.as_ref().map(|f| Json::from(f.to_string_lossy().as_ref())).unwrap_or(Json::Null)),
                        ("drawn", r.drawn.into()),
                        ("wanted", models::wanted(p).into()),
                        ("like", Json::Arr(r.like.iter().map(|l| Json::from(l.as_str())).collect())),
                        ("height", r.height.map(|h| Json::from((h * 100.0).round() / 100.0)).unwrap_or(Json::Null)),
                        ("fit", r.fit.as_deref().map(Json::from).unwrap_or(Json::Null)),
                    ])
                })
                .collect(),
        );
        println!("{}", j.write());
        return Ok(true);
    }
    let count = |st: &str| rows.iter().filter(|r| r.state == st && models::wanted(&b.parts[r.part])).count();
    let wanted = rows.iter().filter(|r| models::wanted(&b.parts[r.part])).count();
    println!(
        "models     {} parts to model: {} from KiCad's libraries, {} from the project, {} from elsewhere, {} missing, {} with none{}",
        wanted,
        count("library"),
        count("project"),
        count("elsewhere"),
        count("missing") + count("unresolved"),
        count("none"),
        if rows.iter().any(|r| r.state != "none" && !r.drawn && r.file.is_some() && !matches!(r.state, "missing")) { "; some could not be read by KiCad" } else { "" }
    );
    for r in rows.iter().filter(|r| matches!(r.state, "missing" | "unresolved" | "none" | "elsewhere") && models::wanted(&b.parts[r.part])) {
        let p = &b.parts[r.part];
        let what = match r.state {
            "missing" => format!("missing   {}", p.model.as_ref().map(|m| m.path.as_str()).unwrap_or("")),
            "unresolved" => format!("unset var {}", p.model.as_ref().map(|m| m.path.as_str()).unwrap_or("")),
            "elsewhere" => format!("elsewhere {} (not carried with the project: --set {}:FILE copies it in)", r.file.as_ref().map(|f| f.display().to_string()).unwrap_or_default(), p.refdes),
            _ => "none named".to_string(),
        };
        println!("  {:<6} {:<40} {}", p.refdes, p.footprint, what);
        for l in &r.like {
            println!("           like    {l}");
        }
    }
    for r in rows.iter().filter(|r| r.fit.is_some()) {
        let p = &b.parts[r.part];
        println!("  {:<6} {:<40} sits wrong: {}", p.refdes, p.footprint, r.fit.as_deref().unwrap_or(""));
    }
    // The parts given a model now: how high it stands, and that it sits right.
    let given: Vec<String> = wrote.iter().filter_map(|w| w.split_whitespace().next().map(String::from)).collect();
    for r in rows.iter().filter(|r| r.fit.is_none() && given.contains(&b.parts[r.part].refdes)) {
        let p = &b.parts[r.part];
        println!("  {:<6} {:<40} {}sits right", p.refdes, p.footprint, r.height.map(|h| format!("{h:.1} mm high, ")).unwrap_or_default());
    }
    let skipped = rows.len() - wanted;
    if skipped > 0 {
        println!("  ({skipped} holes, fiducials, logos and test points need none)");
    }
    Ok(true)
}

/// How tracks come into pads, and laid again along them on asking.
fn entries_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::entries;
    let a = Args::parse(argv, &["json", "fix"])?;
    let path = a.board()?;
    let (mut b, doc) = kicad::load(&path)?;
    let nets: Vec<usize> = if a.pos.len() > 1 { net_list(&b, &a.pos[1..])? } else { (1..b.nets.len()).collect() };
    let list = |b: &Board| entries::entries(b).into_iter().filter(|e| nets.contains(&b.tracks[e.track].net)).collect::<Vec<_>>();
    let before = list(&b);
    if a.has("fix") {
        let out = a.out(&path)?;
        let chk0 = drc::check(&b);
        let (done, left) = entries::straighten(&mut b, &nets);
        let chk = drc::check(&b);
        let errs = |r: &drc::Report| r.faults();
        if errs(&chk) > errs(&chk0) || chk.missing_links() > chk0.missing_links() {
            return Err(format!("laying the entries again brought {} fault(s) and {} open link(s) more: nothing written", errs(&chk).saturating_sub(errs(&chk0)), chk.missing_links().saturating_sub(chk0.missing_links())));
        }
        println!("entries    {done} laid again from the pad's middle along its length, {left} left for want of room");
        save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
        print_check(&b, &chk);
        println!("wrote {}", out.display());
        record(&a, &out, &b, &chk, "entries", &format!("{done} entries laid along their pads"), Json::Null)?;
    }
    let now = list(&b);
    if a.has("json") {
        let j: Vec<Json> = now
            .iter()
            .map(|e| {
                let part = &b.parts[e.part];
                Json::obj(vec![("pad", format!("{}.{}", part.refdes, part.pads[e.pad].name).into()), ("net", b.net_name(b.tracks[e.track].net).into()), ("kind", format!("{:?}", e.kind).to_lowercase().into()), ("track", pcbcraft::copper::track_id(&b, &b.tracks[e.track]).into())])
            })
            .collect();
        println!("{}", Json::Arr(j).pretty());
        return Ok(now.is_empty());
    }
    let count = |k: entries::Kind| now.iter().filter(|e| e.kind == k).count();
    println!(
        "entries    {} not along the pad from its middle{}: {} from the side, {} at a slant, {} off the middle line",
        now.len(),
        if a.has("fix") { format!(" (were {})", before.len()) } else { String::new() },
        count(entries::Kind::Side),
        count(entries::Kind::Corner),
        count(entries::Kind::OffCentre)
    );
    for e in now.iter().take(30) {
        let part = &b.parts[e.part];
        println!("  {}.{:<6} {:<16} {}  {}", part.refdes, part.pads[e.pad].name, b.net_name(b.tracks[e.track].net), e.kind.name(), pcbcraft::copper::track_id(&b, &b.tracks[e.track]));
    }
    if now.len() > 30 {
        println!("  … {} more (--json for all)", now.len() - 30);
    }
    Ok(now.is_empty())
}

/// Tracks narrower than their class widened where they lie.
fn widen_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::widen;
    let a = Args::parse(argv, &["json"])?;
    let path = a.board()?;
    let (mut b, doc) = kicad::load(&path)?;
    let nets: Vec<usize> = if a.pos.len() > 1 { net_list(&b, &a.pos[1..])? } else { (1..b.nets.len()).collect() };
    let mut p = widen::Params { to: a.num("to")?, ..Default::default() };
    if let Some(l) = a.num("piece")? {
        if l < 0.2 {
            return Err("--piece is the longest neck, at least 0.2 mm".into());
        }
        p.piece = l;
    }
    if p.to.is_some_and(|w| w <= 0.0) {
        return Err("--to is a width in mm".into());
    }
    let out = a.out(&path)?;
    let chk0 = drc::check(&b);
    let before = widen::necks(&b);
    let rep = widen::widen(&mut b, &nets, &p);
    let chk = drc::check(&b);
    let errs = |r: &drc::Report| r.faults();
    if errs(&chk) > errs(&chk0) || chk.missing_links() > chk0.missing_links() {
        return Err(format!("widening brought {} fault(s) and {} open link(s) more: nothing written", errs(&chk).saturating_sub(errs(&chk0)), chk.missing_links().saturating_sub(chk0.missing_links())));
    }
    let after = widen::necks(&b);
    if a.has("json") {
        println!(
            "{}",
            Json::obj(vec![
                ("nets", rep.nets.into()),
                ("full_mm", ((rep.full_mm * 10.0).round() / 10.0).into()),
                ("wider_mm", ((rep.wider_mm * 10.0).round() / 10.0).into()),
                ("kept_mm", ((rep.kept_mm * 10.0).round() / 10.0).into()),
                ("necks", after.stretches.into()),
                ("narrow_mm", ((after.narrow_mm * 10.0).round() / 10.0).into()),
                ("narrow_before_mm", ((before.narrow_mm * 10.0).round() / 10.0).into()),
            ])
            .pretty()
        );
    } else if rep.full_mm + rep.wider_mm + rep.kept_mm < 1e-6 {
        println!("widen      nothing to widen: no track of {} is narrower than its width asks", if a.pos.len() > 1 { "the nets named" } else { "the board" });
    } else {
        println!(
            "widen      {} net(s): {:.1} mm now at {}, {:.1} mm wider but not that wide, {:.1} mm as it was, for want of room or by a pad smaller than the width",
            rep.nets,
            rep.full_mm,
            if p.to.is_some() { "the width asked" } else { "the class's width" },
            rep.wider_mm,
            rep.kept_mm
        );
    }
    if rep.nets == 0 {
        return Ok(true);
    }
    if b.zones.iter().any(|z| !z.fills.is_empty()) {
        println!("  fill       the board has filled zones: fill them again (pcbcraft fill), the wider tracks take more room in them");
    }
    save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
    if !a.has("json") {
        print_check(&b, &chk);
    }
    println!("wrote {}", out.display());
    record(&a, &out, &b, &chk, "widen", &format!("{:.0} mm widened to the class's width, {} neck(s)", rep.full_mm, after.stretches), Json::Null)?;
    Ok(true)
}

fn style_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json"])?;
    let (b, _) = kicad::load(&a.board()?)?;
    let st = pcbcraft::style::measure(&b);
    if a.has("json") {
        println!("{}", st.json().pretty());
        return Ok(true);
    }
    for f in &st.figures {
        let mark = if f.score >= 0.999 { "as a hand" } else if f.score <= 0.001 { "worse than a hand" } else { "" };
        let v = if f.value.abs() < 0.005 { 0.0 } else { f.value };
        println!("  {:<22} {:>8.2}   {:.2}  (good to {}, bad from {}) {mark}", f.key, v, f.score, f.good, f.bad);
    }
    for l in &st.left_out {
        println!("  left out   {l}");
    }
    println!("style      {:.0} of 100 (bands {})", st.score, pcbcraft::style::bands_made());
    if st.open > 0 {
        println!("  note       {} link(s) open: the style of a board not joined in full is not to be compared with one that is", st.open);
    }
    Ok(true)
}

fn tighten_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::tighten;
    let a = Args::parse(argv, &["json"])?;
    let path = a.board()?;
    let (mut b, doc) = kicad::load(&path)?;
    let nets: Vec<usize> = if a.pos.len() > 1 { net_list(&b, &a.pos[1..])? } else { Vec::new() };
    let out = a.out(&path)?;
    let chk0 = drc::check(&b);
    let (rep, kept, chk) = tighten::tighten_kept(&mut b, &nets, &["clearance", "edge", "keepout", "via_pad", "hole_to_hole"], None);
    if kept.all {
        return Err("tightening made the board check worse (a fault or an open link more), and giving the nets at fault their copper back did not mend it: nothing written. Name the nets to pull tight (pcbcraft tighten BOARD NET...) to find which".into());
    }
    let wrong = |b: &Board| pcbcraft::entries::entries(b).len();
    if a.has("json") {
        println!(
            "{}",
            Json::obj(vec![
                ("nets", rep.nets.into()),
                ("cuts", rep.cuts.into()),
                ("corners", rep.corners.into()),
                ("entries", rep.entries.into()),
                ("doubles", rep.doubles.into()),
                ("twins", rep.twins.into()),
                ("dead", rep.dead.into()),
                ("before_mm", ((rep.before_mm * 10.0).round() / 10.0).into()),
                ("after_mm", ((rep.after_mm * 10.0).round() / 10.0).into()),
                ("acute_before", chk0.acute_corners.into()),
                ("acute", chk.acute_corners.into()),
                ("right_before", chk0.right_corners.into()),
                ("right", chk.right_corners.into()),
                ("entries_left", wrong(&b).into()),
                ("given_back", Json::Arr(kept.back.iter().map(|&n| b.net_name(n).into()).collect())),
            ])
            .pretty()
        );
    } else if rep.nets == 0 {
        println!("tighten    nothing to pull tighter on {}", if a.pos.len() > 1 { "the nets named" } else { "the board" });
    } else {
        println!("tighten    {}", pcbcraft::finish::tighten_line(&rep));
        println!("  corners    sharp {} → {}, right angles {} → {}", chk0.acute_corners, chk.acute_corners, chk0.right_corners, chk.right_corners);
    }
    if !a.has("json") {
        if let Some(l) = pcbcraft::finish::given_back(&b, &kept) {
            println!("{l}");
        }
    }
    if rep.nets == 0 {
        return Ok(true);
    }
    if b.zones.iter().any(|z| !z.fills.is_empty()) {
        println!("  fill       the board has filled zones: fill them again (pcbcraft fill), the copper has moved in them");
    }
    save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
    if !a.has("json") {
        print_check(&b, &chk);
    }
    println!("wrote {}", out.display());
    record(&a, &out, &b, &chk, "tighten", &pcbcraft::finish::tighten_line(&rep), Json::Null)?;
    Ok(true)
}

/// Where pads are, as lines or as data.
fn xy_of(v: &str, what: &str) -> Result<(f64, f64), String> {
    let (a, b) = v.split_once(',').ok_or_else(|| format!("--{what}: X,Y in mm, as 100,50"))?;
    Ok((a.trim().parse().map_err(|_| format!("--{what}: {v}"))?, b.trim().parse().map_err(|_| format!("--{what}: {v}"))?))
}

fn fields_of(a: &Args) -> Result<Vec<(String, String)>, String> {
    a.all("field").iter().map(|f| f.split_once('=').map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).ok_or_else(|| format!("--field {f}: NAME=VALUE"))).collect()
}

fn mirror_of(a: &Args) -> Result<Option<char>, String> {
    match a.get("mirror") {
        None => Ok(None),
        Some("x") => Ok(Some('x')),
        Some("y") => Ok(Some('y')),
        Some("none") => Ok(Some('-')),
        Some(m) => Err(format!("--mirror {m}: x, y or none")),
    }
}

/// Changing a schematic: `pcbcraft schematic VERB FILE …`.
fn schematic_edit(verb: &str, argv: &[String]) -> Result<bool, String> {
    use pcbcraft::schedit::{self, AddOptions, SetOptions};
    use pcbcraft::schstyle;
    let a = Args::parse(argv, &["json", "dnp", "portrait", "remove", "loose-labels"])?;
    if verb == "symbols" {
        let project = a.get("project").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        let limit = a.num("limit")?.unwrap_or(15.0) as usize;
        let hits = schedit::search(&project, &a.pos, limit);
        // The organisation's preferred parts first (SourceCraft's catalogue): ★ nothing missing, ☆ something.
        let cat = pcbcraft::datasheet::catalogue();
        let facts = if cat.is_empty() { Vec::new() } else { pcbcraft::datasheet::all() };
        let mut hits: Vec<(schedit::Found, Option<pcbcraft::datasheet::Preferred>)> = hits.into_iter().map(|f| {
            let p = pcbcraft::datasheet::preferred_for(&f.id, &cat, &facts);
            (f, p)
        }).collect();
        hits.sort_by_key(|(_, p)| match p {
            Some((_, _, true)) => 0,
            Some(_) => 1,
            None => 2,
        });
        if a.has("json") {
            let list: Vec<Json> = hits
                .iter()
                .map(|(f, p)| {
                    let mut j = Json::obj(vec![("id", f.id.as_str().into()), ("description", f.description.as_str().into()), ("footprint", f.footprint.as_str().into()), ("filters", f.filters.as_str().into()), ("reference", f.reference.as_str().into()), ("pins", f.pins.into()), ("power", f.power.into())]);
                    if let Some((id, mpn, whole)) = p {
                        j.set("preferred", Json::obj(vec![("part", id.as_str().into()), ("mpn", mpn.as_str().into()), ("nothing_missing", (*whole).into())]));
                    }
                    j
                })
                .collect();
            println!("{}", Json::Arr(list).pretty());
            return Ok(true);
        }
        if hits.is_empty() {
            println!("symbols    none with every word; try fewer, or the part's family (stm32f072 → STM32F072R)");
            return Ok(false);
        }
        for (f, p) in &hits {
            let fp = if f.footprint.is_empty() { if f.filters.is_empty() { String::new() } else { format!("  footprints {}", f.filters) } } else { format!("  {}", f.footprint) };
            let star = match p {
                Some((_, _, true)) => "★",
                Some(_) => "☆",
                None => " ",
            };
            let pref = p.as_ref().map(|(id, mpn, _)| format!("  preferred {mpn} ({id})")).unwrap_or_default();
            println!("{star} {:<44} {:>3} pins  {}{fp}{pref}", f.id, f.pins, f.description.chars().take(90).collect::<String>());
        }
        return Ok(true);
    }
    let file = a.pos.first().map(PathBuf::from).ok_or_else(|| format!("which schematic? pcbcraft schematic {verb} FILE.kicad_sch …"))?;
    if verb == "new" {
        let paper = a.get("paper").unwrap_or("A4");
        let title = a.get("title").map(|s| s.to_string()).unwrap_or_else(|| file.file_stem().unwrap_or_default().to_string_lossy().to_string());
        schedit::create(&file, &title, paper)?;
        if let Some(st) = a.get("style") {
            schstyle::named(st).ok_or_else(|| format!("no style called {st}: {}", schstyle::names().join(", ")))?;
            schstyle::save(&file, st, &[])?;
        }
        println!("new        {} ({paper}), style {}", file.display(), schstyle::of(&file)?.name);
        println!("next       pcbcraft schematic symbols WORDS finds parts; pcbcraft schematic add {} LIB:NAME puts one on", file.display());
        return Ok(true);
    }
    if !file.is_file() {
        return Err(format!("{}: no such file", file.display()));
    }
    if verb == "style" {
        let root = pcbcraft::schematic::root_of(&file);
        if let Some(ex) = a.get("learn") {
            let learned = schedit::learn(Path::new(ex))?;
            let (base, _) = schstyle::choice(&root);
            let name = a.get("save-as").ok_or("--learn takes --save-as NAME: the style is kept as your own under that name")?;
            let f = schstyle::save_own(name, &base, &learned)?;
            for (k, v) in &learned {
                println!("  {k:<10} {}", v.as_str().map(|s| s.to_string()).unwrap_or_else(|| v.write()));
            }
            println!("wrote {} (starts from {base}; set its rules and colours there, or with --set)", f.display());
            return Ok(true);
        }
        let (mut base, mut changes) = schstyle::choice(&root);
        let mut changed = false;
        if let Some(n) = a.pos.get(1) {
            schstyle::named(n).ok_or_else(|| format!("no style called {n}: {}", schstyle::names().join(", ")))?;
            base = n.clone();
            changes.clear();
            changed = true;
        }
        for kv in a.all("set") {
            let (k, v) = kv.split_once('=').ok_or_else(|| format!("--set {kv}: KEY=VALUE"))?;
            let val = Json::parse(v).unwrap_or_else(|_| Json::str(v));
            changes.retain(|(c, _)| c != k);
            changes.push((k.to_string(), val));
            changed = true;
        }
        if let Some(name) = a.get("save-as") {
            let f = schstyle::save_own(name, &base, &changes)?;
            println!("wrote {}", f.display());
            schstyle::save(&root, name, &[])?;
            base = name.to_string();
            changes.clear();
            changed = true;
        }
        if changed {
            let f = schstyle::save(&root, &base, &changes)?;
            println!("wrote {}", f.display());
        }
        let st = schstyle::of(&root)?;
        if a.has("json") {
            let mut j = schstyle::to_json(&st);
            j.set("styles", Json::Arr(schstyle::all().iter().map(|s| Json::obj(vec![("name", s.name.as_str().into()), ("about", s.about.as_str().into())])).collect()));
            println!("{}", j.pretty());
            return Ok(true);
        }
        println!("style      {}: {}", st.name, st.about);
        println!("  joins      {} (stub {} mm{}), labels {}, supplies by {}", st.connect, st.stub, if st.connect == "mixed" { format!(", wires up to {} mm", st.wire_max) } else { String::new() }, st.labels, st.power);
        println!("  room       {} mm around parts, signals run {}", st.spacing, st.flow);
        for r in &st.rules {
            println!("  rule       {r}");
        }
        println!("  colours    {}", st.colours.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", "));
        println!("styles     {}", schstyle::all().iter().map(|s| s.name.clone()).collect::<Vec<_>>().join(", "));
        return Ok(true);
    }
    if verb == "shunt" {
        return schematic_shunt(&a, &file);
    }
    let mut d = schedit::open(&file, a.get("sheet"))?;
    // What was joined before: an edit may not join two nets that were apart (a wire's end put on
    // another wire runs them together, and KiCad's check does not say so). The pins `connect`
    // names go where it is told.
    let joins_before = d.sch.clone();
    // The pins a connect names, as the part's reference and the pin's number: a pin may be named
    // by its name (U1.PA9), and what was joined is told by number (GitHub #25).
    let named: Vec<String> = if verb == "connect" { d.pin_numbers(&a.pos[1..]) } else { Vec::new() };
    match verb {
        "pins" => {
            let r = &d.first_ref(a.pos.get(1).ok_or("pins of which part? pcbcraft schematic pins FILE REF")?);
            let parts: Vec<schedit::Placed> = d.placed().into_iter().filter(|p| &p.reference == r).collect();
            if parts.is_empty() {
                return Err(format!("{r}: no such part on this sheet"));
            }
            let sch = &d.sch;
            let sheet = sch.sheets.iter().find(|s| s.path == d.paths[0]);
            let net_of = |num: &str| -> String {
                sheet
                    .and_then(|s| s.symbols.iter().find(|y| &y.reference == r && y.pins.iter().any(|q| q.number == num)))
                    .and_then(|y| y.pins.iter().find(|q| q.number == num))
                    .map(|q| sch.nets.get(q.net).cloned().unwrap_or_default())
                    .unwrap_or_default()
            };
            let loose: std::collections::HashSet<(String, String)> = pcbcraft::schematic::loose_pins(sch).into_iter().map(|(_, r, p)| (r, p)).collect();
            let mut rows = Vec::new();
            for p in &parts {
                for q in &p.pins {
                    let loose = loose.contains(&(r.clone(), q.number.clone()));
                    let net = if loose { String::new() } else { net_of(&q.number) };
                    rows.push((p.unit, q.clone(), net));
                }
            }
            if a.has("json") {
                let list: Vec<Json> = rows
                    .iter()
                    .map(|(u, q, n)| Json::obj(vec![("unit", (*u as f64).into()), ("number", q.number.as_str().into()), ("name", q.name.as_str().into()), ("type", q.kind.as_str().into()), ("x", q.x.into()), ("y", q.y.into()), ("out", match q.out { (x, _) if x > 0.5 => "right", (x, _) if x < -0.5 => "left", (_, y) if y < -0.5 => "up", _ => "down" }.into()), ("net", n.as_str().into())]))
                    .collect();
                println!("{}", Json::Arr(list).pretty());
                return Ok(true);
            }
            println!("{r}        {} {} ({} unit(s) on the sheet)", parts[0].lib_id, parts[0].value, parts.len());
            for (u, q, n) in rows {
                let dir = match q.out { (x, _) if x > 0.5 => "→", (x, _) if x < -0.5 => "←", (_, y) if y < -0.5 => "↑", _ => "↓" };
                let net = if n.is_empty() || n.starts_with("unconnected-") { "-".to_string() } else { n };
                println!("  {:>5} {:<16} {:<14} {dir} ({}, {})  {net}{}", q.number, q.name, q.kind, schedit::fmt(q.x), schedit::fmt(q.y), if parts.len() > 1 { format!("  unit {u}") } else { String::new() });
            }
            return Ok(true);
        }
        "add" => {
            let id = a.pos.get(1).ok_or("add which symbol? pcbcraft schematic add FILE Library:Name (pcbcraft schematic symbols WORDS finds one)")?;
            let o = AddOptions {
                reference: a.get("ref").map(|s| s.to_string()),
                value: a.get("value").map(|s| s.to_string()),
                footprint: a.get("footprint").map(|s| s.to_string()),
                fields: fields_of(&a)?,
                at: a.get("at").map(|v| xy_of(v, "at")).transpose()?,
                near: a.get("near").map(|s| s.to_string()),
                rot: a.num("rot")?.unwrap_or(0.0),
                mirror: mirror_of(&a)?.filter(|m| *m != '-'),
                unit: a.num("unit")?.map(|u| u as u32),
                dnp: a.has("dnp"),
            };
            d.add(id, &o)?;
        }
        "set" => {
            let r = a.pos.get(1).ok_or("set which part? pcbcraft schematic set FILE REF --value 10k")?.clone();
            let o = SetOptions {
                reference: a.get("ref").map(|s| s.to_string()),
                value: a.get("value").map(|s| s.to_string()),
                footprint: a.get("footprint").map(|s| s.to_string()),
                fields: fields_of(&a)?,
                at: a.get("at").map(|v| xy_of(v, "at")).transpose()?,
                by: a.get("by").map(|v| xy_of(v, "by")).transpose()?,
                rot: a.num("rot")?,
                mirror: mirror_of(&a)?,
                unit: a.num("unit")?.map(|u| u as u32),
                dnp: match a.get("dnp") {
                    None if a.has("dnp") => Some(true),
                    None => None,
                    Some(v) => Some(matches!(v, "yes" | "true" | "1" | "")),
                },
            };
            d.set(&r, &o)?;
        }
        "move" => {
            // The parts named, and those of a plan: a file with one on a line. A # starts a
            // remark, but not the one a supply symbol's reference begins with (#PWR86@X,Y).
            let mut items: Vec<String> = a.pos[1..].to_vec();
            if let Some(f) = a.get("plan") {
                let text = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
                let remark = |w: &&str| w.starts_with('#') && !w.contains(['@', '+', '/']);
                items.extend(text.lines().flat_map(|l| l.split_whitespace().take_while(|w| !remark(w)).map(String::from).collect::<Vec<_>>()));
            }
            d.move_many(&items)?;
        }
        "remove" if a.has("loose-labels") => {
            if a.pos.len() > 1 {
                d.remove(&a.pos[1..])?;
            }
            d.remove_loose_labels();
        }
        "remove" => d.remove(&a.pos[1..])?,
        "connect" => {
            let mut via: Vec<(f64, f64)> = Vec::new();
            for v in a.all("via") {
                let xy = v.split_once(',').and_then(|(x, y)| Some((x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?)));
                via.push(xy.ok_or(format!("--via {v}? A point is X,Y in millimetres: --via 60.96,83.82"))?);
            }
            d.connect(&a.pos[1..], a.get("net"), a.get("as"), &via)?
        }
        "disconnect" => d.disconnect(&a.pos[1..])?,
        "noconnect" => d.noconnect(&a.pos[1..])?,
        "text" => {
            let words = a.pos.get(1).ok_or("what text? pcbcraft schematic text FILE \"Power\" --at 20,20")?;
            if a.has("remove") {
                let near = a.get("at").map(|s| xy_of(s, "at")).transpose()?;
                d.remove_text(words, near)?;
            } else if let Some(to) = a.get("to") {
                // Onto another sheet, where it stood on this one.
                let near = a.get("at").map(|s| xy_of(s, "at")).transpose()?;
                let mut t = schedit::open(&file, Some(to))?;
                if t.paths == d.paths {
                    return Err(format!("--to {to} is the sheet the text is on"));
                }
                let moved = d.take_text(words, near)?;
                let n = moved.len();
                for it in moved {
                    t.push_item(it);
                }
                t.save()?;
                d.said.push(format!("text       \"{words}\" moved to {to}{}", if n > 1 { format!(" ({n} of them)") } else { String::new() }));
            } else {
                let (x, y) = xy_of(a.get("at").ok_or("--at X,Y: where the text goes")?, "at")?;
                d.text(words, x, y, a.num("size")?.unwrap_or(1.27));
            }
        }
        "page" => {
            let mut fields = Vec::new();
            for k in ["title", "date", "rev", "company", "comment1", "comment2", "comment3", "comment4"] {
                if let Some(v) = a.get(k) {
                    fields.push((k.to_string(), v.to_string()));
                }
            }
            d.page(a.get("paper"), a.has("portrait"), &fields)?;
        }
        _ => unreachable!(),
    }
    // Written, unless the change joined nets that were apart.
    let after = d.save_apart(&joins_before, &named)?;
    for s in &d.said {
        println!("{s}");
    }
    // What it is now: pins left with nothing at them on this sheet.
    let sheet_name = after.sheets.iter().find(|s| s.path == d.paths[0]).map(|s| s.names.join("/")).unwrap_or_default();
    let loose: Vec<String> = pcbcraft::schematic::loose_pins(&after).into_iter().filter(|(sh, _, _)| *sh == sheet_name).map(|(_, r, p)| format!("{r}.{p}")).collect();
    if loose.is_empty() {
        println!("check      every pin on the sheet is joined or flagged");
    } else {
        println!("check      {} pin(s) with nothing at them yet: {}{}", loose.len(), loose.iter().take(16).cloned().collect::<Vec<_>>().join(" "), if loose.len() > 16 { " …" } else { "" });
    }
    // Wires of two nets across each other.
    let across: Vec<String> = pcbcraft::schematic::crossings(&after).into_iter().filter(|(sh, _, _, _)| *sh == sheet_name).map(|(_, (x, y), a, b)| format!("{a} and {b} at ({}, {})", pcbcraft::schedit::fmt(x), pcbcraft::schedit::fmt(y))).collect();
    if !across.is_empty() {
        println!("check      {} wire(s) cross: {}{}", across.len(), across.iter().take(8).cloned().collect::<Vec<_>>().join(", "), if across.len() > 8 { " …" } else { "" });
    }
    // Labels drawn on top of each other: joined right, and not to be read.
    let on_top = d.labels_on_each_other();
    if !on_top.is_empty() {
        let which: Vec<String> = on_top.iter().take(8).map(|(a, b, (x, y))| format!("{a} and {b} at ({}, {})", pcbcraft::schedit::fmt(*x), pcbcraft::schedit::fmt(*y))).collect();
        println!("check      {} label(s) lie on another: {}{} (a longer stub clears them: pcbcraft schematic disconnect the pin and connect it again, or move the label in KiCad)", on_top.len(), which.join(", "), if on_top.len() > 8 { " …" } else { "" });
    }
    // Names of supply symbols written over each other, as when two parts stand close above one another.
    let names = d.supply_names_on_each_other();
    if !names.is_empty() {
        let which: Vec<String> = names.iter().take(8).map(|(a, b, (x, y))| format!("{a} and {b} at ({}, {})", pcbcraft::schedit::fmt(*x), pcbcraft::schedit::fmt(*y))).collect();
        println!("check      {} supply name(s) lie on another: {}{} (pcbcraft schematic tidy moves one clear; parts farther apart read better)", names.len(), which.join(", "), if names.len() > 8 { " …" } else { "" });
    }
    // Labels left hanging, as when the part their wire went to was taken away.
    let hanging: Vec<String> = pcbcraft::schematic::loose_labels(&after).into_iter().filter(|(sh, _, _, _)| *sh == sheet_name).map(|(_, t, kind, _)| format!("{t} ({kind})")).collect();
    if !hanging.is_empty() {
        println!("check      {} label(s) joined to nothing: {} (pcbcraft schematic connect a pin to it, or pcbcraft schematic remove FILE --loose-labels)", hanging.len(), hanging.join(", "));
    }
    println!("wrote {}", d.file.display());
    if !d.refs.is_empty() || !d.nets.is_empty() {
        let _ = pcbcraft::watch::highlight(&d.file, &[], &d.refs, &d.nets, verb);
    }
    Ok(true)
}

/// A shunt in the supply of one part: its supply pins and its own capacitors moved onto a net of
/// their own, a resistor of the Shunt class between that net and the rail, so that a fixture
/// measures the part's current across it. Done as the edits a user would make, one after another.
fn schematic_shunt(a: &Args, file: &Path) -> Result<bool, String> {
    let spec = a.pos.get(1).ok_or("shunt which part? pcbcraft schematic shunt FILE U3 [--pins 1,8] [--caps C1,C2|none] [--with TP4] [--value 1R] [--current A] [--at X,Y] [--net NAME] [--sheet S]")?;
    let own = |k: &str| a.get(k).map(|s| s.to_string());
    let p = pcbcraft::shunt::Params {
        spec: spec.clone(),
        sheet: own("sheet"),
        pins: own("pins"),
        caps: own("caps"),
        with: own("with"),
        net: own("net"),
        value: own("value"),
        reference: own("ref"),
        footprint: own("footprint"),
        current: a.num("current")?,
        at: a.get("at").map(|v| xy_of(v, "at")).transpose()?,
    };
    let target = pcbcraft::shunt::shunt(file, &p, &|line| println!("{line}"))?;
    println!("wrote {}", target.display());
    Ok(true)
}

/// Whether part `i` stands within `radius` of one of the chips' courtyards.
fn schematic_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::schematic;
    if let Some(verb) = argv.first().map(|s| s.as_str()).filter(|v| ["symbols", "new", "add", "set", "move", "remove", "connect", "disconnect", "noconnect", "pins", "text", "page", "style", "shunt"].contains(v)) {
        return schematic_edit(verb, &argv[1..]);
    }
    if let Some(verb @ ("group" | "edge")) = argv.first().map(|s| s.as_str()) {
        return schematic_placement(verb, &argv[1..]);
    }
    if argv.first().map(|s| s.as_str()) == Some("same") {
        return schematic_same(&argv[1..]);
    }
    if argv.first().map(|s| s.as_str()) == Some("sheet") {
        return schematic_sheet(&argv[1..]);
    }
    if argv.first().map(|s| s.as_str()) == Some("tidy") {
        return schematic_tidy(&argv[1..]);
    }
    if argv.first().map(|s| s.as_str()) == Some("rewire") {
        return schematic_rewire(&argv[1..]);
    }
    if argv.first().map(|s| s.as_str()) == Some("layout") {
        return schematic_layout(&argv[1..]);
    }
    if argv.first().map(|s| s.as_str()) == Some("sheets") {
        return schematic_sheets(&argv[1..]);
    }
    if argv.first().map(|s| s.as_str()) == Some("snap") {
        return schematic_snap(&argv[1..]);
    }
    if argv.first().map(|s| s.as_str()) == Some("check") {
        return schematic_check(&argv[1..]);
    }
    let a = Args::parse(argv, &["json", "no-kicad"])?;
    let file = a.pos.first().map(PathBuf::from).ok_or("which schematic? pcbcraft schematic FILE.kicad_sch")?;
    if !file.is_file() {
        return Err(format!("{}: no such file", file.display()));
    }
    let s = schematic::load(&file, !a.has("no-kicad"))?;
    let svg = a.get("svg").map(PathBuf::from);
    if let Some(d) = &svg {
        schematic::draw(&s.root, d)?;
    }
    if a.has("json") {
        let mut j = s.to_json(svg.as_deref());
        let st = pcbcraft::schstyle::of(&s.root)?;
        j.set("style", pcbcraft::schstyle::to_json(&st));
        j.set("styles", Json::Arr(pcbcraft::schstyle::names().into_iter().map(Json::from).collect()));
        println!("{}", j.write());
        return Ok(true);
    }
    for sh in &s.sheets {
        let name = if sh.names.is_empty() { "(top)".to_string() } else { sh.names.join("/") };
        let parts = sh.symbols.iter().filter(|y| !y.power).count();
        println!("sheet      {:>3} {name} ({}): {parts} symbols, {} wires, {} labels, {} sheets", sh.page, sh.file.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default(), sh.wires.len(), sh.labels.len(), sh.boxes.len());
    }
    let loose = schematic::loose_pins(&s);
    println!("nets       {} ({})", s.nets.len() - 1, if s.kicad_names { "named as KiCad names them" } else { "named from the labels" });
    if !loose.is_empty() {
        let list: Vec<String> = loose.iter().take(12).map(|(sh, r, p)| format!("{r}.{p}{}", if sh.is_empty() { String::new() } else { format!(" ({sh})") })).collect();
        println!("loose      {} pin(s) with nothing at them: {}{}", loose.len(), list.join(", "), if loose.len() > 12 { " …" } else { "" });
    }
    placement_summary(&s);
    Ok(true)
}

/// What the symbols' fields ask of placement: the groups (PCBCraft Group) and edges (PCBCraft Edge).
fn placement_summary(s: &pcbcraft::schematic::Schematic) {
    let mut groups: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    let mut edges: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for y in s.sheets.iter().flat_map(|sh| &sh.symbols).filter(|y| !y.power && seen.insert(y.reference.clone())) {
        let f = |k: &str| y.fields.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.trim().to_string());
        if let Some(g) = f(pcbcraft::classes::GROUP_FIELD) {
            groups.entry(g).or_default().push(y.reference.clone());
        }
        if let Some(e) = f(pcbcraft::classes::EDGE_FIELD) {
            edges.push(format!("{} {e}", y.reference));
        }
    }
    let key = |r: &String| {
        let k = r.find(|c: char| c.is_ascii_digit()).unwrap_or(r.len());
        (r[..k].to_string(), r[k..].parse::<u64>().unwrap_or(0))
    };
    for (g, refs) in groups.iter_mut() {
        refs.sort_by_key(key);
        println!("group      {g}: {}", refs.join(" "));
    }
    if !edges.is_empty() {
        println!("edges      {}", edges.join(", "));
    }
}

/// `pcbcraft schematic group FILE NAME REF…` / `--remove REF…` and `pcbcraft schematic edge FILE
/// REF SIDE`: the fields placement reads, set on each part on whichever sheet it is drawn.
fn schematic_placement(verb: &str, argv: &[String]) -> Result<bool, String> {
    use pcbcraft::schedit::{self, SetOptions};
    let a = Args::parse(argv, &["remove"])?;
    let file = a.pos.first().map(PathBuf::from).ok_or("which schematic? pcbcraft schematic group FILE.kicad_sch NAME REF…")?;
    let (field, sets): (&str, Vec<(String, String)>) = if verb == "group" {
        let (name, refs) = if a.has("remove") {
            (String::new(), &a.pos[1..])
        } else {
            let n = a.pos.get(1).ok_or("pcbcraft schematic group FILE NAME REF… (or --remove REF…)")?;
            (n.clone(), a.pos.get(2..).unwrap_or(&[]))
        };
        if refs.is_empty() {
            return Err("which parts? pcbcraft schematic group FILE NAME U5 J1".into());
        }
        if name.contains(char::is_whitespace) {
            return Err(format!("group \"{name}\": a name of one word (regulator, usb-in, shifter-j1)"));
        }
        (pcbcraft::classes::GROUP_FIELD, refs.iter().map(|r| (r.clone(), name.clone())).collect())
    } else {
        let usage = "pcbcraft schematic edge FILE REF top|bottom|left|right|none";
        let (r, e) = (a.pos.get(1).ok_or(usage)?, a.pos.get(2).ok_or(usage)?.to_ascii_lowercase());
        let v = if e == "none" { String::new() } else if pcbcraft::classes::EDGES.contains(&e.as_str()) { e } else { return Err(format!("edge {e}? {usage}")) };
        (pcbcraft::classes::EDGE_FIELD, vec![(r.clone(), v)])
    };
    // The sheet each part is drawn on (the first, for a part of several units or a sheet used twice).
    let s = pcbcraft::schematic::load(&file, false)?;
    let mut by_sheet: Vec<(String, Vec<(String, String)>)> = Vec::new();
    let mut unknown = Vec::new();
    for (r, v) in sets {
        let Some(sh) = s.sheets.iter().find(|sh| sh.symbols.iter().any(|y| y.reference == r)) else {
            unknown.push(r);
            continue;
        };
        let name = if sh.names.is_empty() { "(top)".to_string() } else { sh.names.join("/") };
        match by_sheet.iter_mut().find(|x| x.0 == name) {
            Some(x) => x.1.push((r, v)),
            None => by_sheet.push((name, vec![(r, v)])),
        }
    }
    if !unknown.is_empty() {
        return Err(format!("no symbol {} in the schematic; nothing written", unknown.join(", ")));
    }
    let mut refs = Vec::new();
    for (sheet, list) in &by_sheet {
        let mut d = schedit::open(&file, Some(sheet))?;
        for (r, v) in list {
            d.set(r, &SetOptions { fields: vec![(field.to_string(), v.clone())], ..Default::default() })?;
            refs.push(r.clone());
        }
        d.save()?;
        for l in &d.said {
            println!("{l}");
        }
        println!("wrote {} (sheet {sheet})", d.file.display());
    }
    // What the parts named now are part of: their group, whole, or their edge.
    let now = pcbcraft::schematic::load(&file, false)?;
    let syms: Vec<&pcbcraft::schematic::Symbol> = now.sheets.iter().flat_map(|sh| &sh.symbols).collect();
    let fld = |y: &pcbcraft::schematic::Symbol, k: &str| y.fields.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.trim().to_string());
    let mut told = std::collections::BTreeSet::new();
    for r in &refs {
        let Some(y) = syms.iter().find(|y| &y.reference == r) else { continue };
        if verb == "edge" {
            println!("edge       {r}: {}", fld(y, field).unwrap_or_else(|| "none".into()));
            continue;
        }
        match fld(y, field) {
            Some(g) if !g.eq_ignore_ascii_case("none") => {
                if told.insert(g.clone()) {
                    let mut all: Vec<String> = syms.iter().filter(|z| fld(z, field).as_deref() == Some(g.as_str())).map(|z| z.reference.clone()).collect();
                    all.sort_by_key(|r| pcbcraft::fab::ref_key(r));
                    all.dedup();
                    println!("group      {g}: {}", all.join(" "));
                }
            }
            Some(_) => println!("group      {r}: kept out of groups"),
            None => println!("group      {r}: in no group"),
        }
    }
    println!("then       pcbcraft fields BOARD carries the fields onto the footprints");
    let _ = pcbcraft::watch::highlight(&file, &[], &refs, &[], verb);
    Ok(true)
}

fn groups_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::groups;
    let a = Args::parse(argv, &["json"])?;
    let path = a.board()?;
    let (mut b, _) = kicad::load(&path)?;
    let own_field = |p: &pcbcraft::board::Part, k: &str| p.fields.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.trim().to_string());
    let on_board: Vec<(String, Option<String>, Option<String>)> = b.parts.iter().map(|p| (p.refdes.clone(), own_field(p, pcbcraft::classes::GROUP_FIELD), own_field(p, pcbcraft::classes::EDGE_FIELD))).collect();
    // The schematic is what the person set: its groups and edges count even before `pcbcraft
    // fields` has carried them onto the footprints.
    let sch = path.with_extension("kicad_sch");
    if sch.is_file() {
        let s = pcbcraft::schematic::load(&sch, false)?;
        let own = [pcbcraft::classes::GROUP_FIELD, pcbcraft::classes::EDGE_FIELD];
        for p in b.parts.iter_mut() {
            let Some(y) = s.sheets.iter().flat_map(|sh| &sh.symbols).find(|y| y.reference == p.refdes) else { continue };
            p.fields.retain(|(k, _)| !own.iter().any(|o| k.eq_ignore_ascii_case(o)));
            p.fields.extend(y.fields.iter().filter(|(k, _)| own.iter().any(|o| k.eq_ignore_ascii_case(o))).cloned());
        }
    }
    let mut o = groups::Opts::default();
    if let Some(v) = a.num("share")? {
        o.share = v;
    }
    if let Some(v) = a.num("conn")? {
        o.conn = v;
    }
    let plan = groups::propose(&b, &o);
    let r = |i: usize| b.parts[i].refdes.as_str();
    let rv = |i: usize| format!("{} {}", b.parts[i].refdes, b.parts[i].value);
    let edge = |k: u8| pcbcraft::classes::EDGES[k as usize];
    let shown = |p: &Path| p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    if a.has("json") {
        let j = Json::obj(vec![
            ("set", Json::Arr(plan.set.iter().map(|(n, m)| Json::obj(vec![("name", n.as_str().into()), ("parts", Json::Arr(m.iter().map(|&i| r(i).into()).collect()))])).collect())),
            ("kept_out", Json::Arr(plan.kept_out.iter().map(|&i| r(i).into()).collect())),
            (
                "proposed",
                Json::Arr(
                    plan.proposed
                        .iter()
                        .map(|p| {
                            Json::obj(vec![
                                ("name", groups::name_for(&b, p.anchor).into()),
                                ("anchor", r(p.anchor).into()),
                                ("anchor_value", b.parts[p.anchor].value.as_str().into()),
                                ("members", Json::Arr(p.members.iter().map(|(i, why)| Json::obj(vec![("ref", r(*i).into()), ("value", b.parts[*i].value.as_str().into()), ("why", why.as_str().into())])).collect())),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("edges_set", Json::Arr(plan.edges_set.iter().map(|&(i, k)| Json::obj(vec![("ref", r(i).into()), ("edge", edge(k).into())])).collect())),
            ("alone", Json::Arr(plan.alone.iter().map(|&i| Json::obj(vec![("ref", r(i).into()), ("value", b.parts[i].value.as_str().into())])).collect())),
            ("edges_proposed", Json::Arr(plan.edges_proposed.iter().map(|(i, k, why)| Json::obj(vec![("ref", r(*i).into()), ("edge", edge(*k).into()), ("why", why.as_str().into())])).collect())),
        ]);
        println!("{}", j.pretty());
        return Ok(true);
    }
    for (n, m) in &plan.set {
        println!("set        group {n}: {} (from the schematic)", m.iter().map(|&i| r(i)).collect::<Vec<_>>().join(" "));
    }
    if !plan.kept_out.is_empty() {
        println!("set        kept out of groups: {}", plan.kept_out.iter().map(|&i| r(i)).collect::<Vec<_>>().join(" "));
    }
    for &(i, k) in &plan.edges_set {
        println!("set        {} at the {} edge (from the schematic)", r(i), edge(k));
    }
    // Whether the board has what the schematic sets (pcbcraft fields carries it over).
    let behind = b.parts.iter().zip(&on_board).filter(|(p, (_, g, e))| own_field(p, pcbcraft::classes::GROUP_FIELD) != *g || own_field(p, pcbcraft::classes::EDGE_FIELD) != *e).count();
    if behind > 0 {
        println!("board      {behind} part(s) not yet as the schematic says: pcbcraft fields {} carries the fields onto the footprints", shown(&path));
    } else if !plan.set.is_empty() || !plan.edges_set.is_empty() {
        println!("board      the footprints carry what the schematic sets");
    }
    if !plan.alone.is_empty() {
        println!("alone      in no group: {}", plan.alone.iter().map(|&i| rv(i)).collect::<Vec<_>>().join(", "));
    }
    if plan.proposed.is_empty() && plan.edges_proposed.is_empty() {
        println!("proposed   nothing more");
        return Ok(true);
    }
    for p in &plan.proposed {
        println!("proposed   group {} round {}:", groups::name_for(&b, p.anchor), rv(p.anchor));
        for (i, why) in &p.members {
            println!("             {:<18} {why}", rv(*i));
        }
    }
    for (i, k, why) in &plan.edges_proposed {
        println!("proposed   {} at the {} edge: {why}", rv(*i), edge(*k));
    }
    println!("\nTo write them into the schematic as they stand (agree them with the person first; skill placement-groups):");
    for p in &plan.proposed {
        let refs: Vec<&str> = std::iter::once(r(p.anchor)).chain(p.members.iter().map(|(i, _)| r(*i))).collect();
        println!("  pcbcraft schematic group {} {} {}", shown(&sch), groups::name_for(&b, p.anchor), refs.join(" "));
    }
    for (i, k, _) in &plan.edges_proposed {
        println!("  pcbcraft schematic edge {} {} {}", shown(&sch), r(*i), edge(*k));
    }
    println!("then: pcbcraft fields {} (the fields onto the footprints), and place", shown(&path));
    Ok(true)
}

fn follow_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::follow::{self, End};
    let a = Args::parse(argv, &["json", "show"])?;
    let path = a.board()?;
    let (b, _) = kicad::load(&path)?;
    let want = a.pos.get(1).ok_or("follow which part? pcbcraft follow BOARD REF")?;
    let part = b.parts.iter().position(|p| &p.refdes == want).ok_or(format!("{want}: no part by that name"))?;
    let ways = follow::follow(&b, part);
    if a.has("json") {
        let pin = |p: &follow::Pin| Json::obj(vec![("ref", b.parts[p.part].refdes.as_str().into()), ("pad", p.pad.as_str().into()), ("func", p.func.as_str().into())]);
        let list: Vec<Json> = ways
            .iter()
            .map(|w| {
                let (kind, to) = match &w.end {
                    End::Pin(q) => ("pin", pin(q)),
                    End::Supply(n) => ("supply", b.net_name(*n).into()),
                    End::Open => ("open", Json::Null),
                    End::Far => ("far", Json::Null),
                };
                Json::obj(vec![
                    ("from", pin(&w.from)),
                    ("nets", Json::Arr(w.nets.iter().map(|n| b.net_name(*n).into()).collect())),
                    ("through", Json::Arr(w.through.iter().map(|q| b.parts[*q].refdes.as_str().into()).collect())),
                    ("end", kind.into()),
                    ("to", to),
                    ("text", follow::path_text(&b, w).into()),
                ])
            })
            .collect();
        println!("{}", Json::Arr(list).pretty());
    } else {
        for w in &ways {
            println!("way        {}", follow::path_text(&b, w));
        }
        if ways.is_empty() {
            println!("follow     {want} has no pin on a net");
        }
    }
    if a.has("show") {
        // The part, what it is wired to in series, the parts at the far ends, and the nets between.
        let mut refs = vec![want.clone()];
        let mut nets: Vec<String> = Vec::new();
        for w in &ways {
            let ends = match &w.end {
                End::Pin(q) => vec![q.part],
                _ => vec![],
            };
            for q in w.through.iter().chain(&ends) {
                let r = &b.parts[*q].refdes;
                if !refs.contains(r) {
                    refs.push(r.clone());
                }
            }
            let last = if matches!(w.end, End::Supply(_)) { w.nets.len().saturating_sub(1) } else { w.nets.len() };
            for n in &w.nets[..last] {
                let name = b.net_name(*n).to_string();
                if !nets.contains(&name) {
                    nets.push(name);
                }
            }
        }
        let file = pcbcraft::watch::highlight(&path, &[], &refs, &nets, &format!("Followed from {want}"))?;
        let shown = if pcbcraft::watch::watched(&path) { "shown on the board in the editor now" } else { "no editor shows the board now: a tab opened on it shows them" };
        println!("highlight  {} part(s), {} net(s): {shown} ({})", refs.len(), nets.len(), file.display());
    }
    Ok(true)
}

fn pads_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json"])?;
    let (b, _) = kicad::load(&a.board()?)?;
    let pads = b.abs_pads();
    let names = &a.pos[1..];
    for n in names {
        let known = b.parts.iter().any(|p| &p.refdes == n) || pad_by_name(&b, n).is_ok() || b.net_id(n).is_some();
        if !known {
            return Err(format!("{n}: no part, pad (REF.PAD) or net by that name"));
        }
    }
    let picked: Vec<_> = pads
        .iter()
        .filter(|p| {
            let part = &b.parts[p.part];
            names.is_empty() || names.iter().any(|n| *n == part.refdes || *n == format!("{}.{}", part.refdes, part.pads[p.pad].name) || (p.net != pcbcraft::board::NO_NET && n == b.net_name(p.net)))
        })
        .collect();
    let layers = |m: u32| b.layers.iter().enumerate().filter(|(i, _)| m & (1 << i) != 0).map(|(_, l)| l.as_str()).collect::<Vec<_>>();
    let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
    if a.has("json") {
        let list: Vec<Json> = picked
            .iter()
            .map(|p| {
                let part = &b.parts[p.part];
                let pad = &part.pads[p.pad];
                Json::obj(vec![
                    ("ref", part.refdes.as_str().into()),
                    ("pad", pad.name.as_str().into()),
                    ("net", b.net_name(p.net).into()),
                    ("x", r3(p.shape.c.x).into()),
                    ("y", r3(p.shape.c.y).into()),
                    ("w", r3(2.0 * p.shape.hx).into()),
                    ("h", r3(2.0 * p.shape.hy).into()),
                    ("rot", r3(pcbcraft::geom::norm_angle(p.shape.rot)).into()),
                    ("layers", Json::Arr(layers(p.layers).into_iter().map(Json::from).collect())),
                    ("kind", format!("{:?}", pad.kind).to_lowercase().into()),
                ])
            })
            .collect();
        println!("{}", Json::Arr(list).pretty());
    } else {
        for p in &picked {
            let part = &b.parts[p.part];
            println!(
                "pad        {}.{} {} ({:.3}, {:.3}) {:.2} × {:.2} mm, turned {:.0}°, {}",
                part.refdes,
                part.pads[p.pad].name,
                b.net_name(p.net),
                p.shape.c.x,
                p.shape.c.y,
                2.0 * p.shape.hx,
                2.0 * p.shape.hy,
                pcbcraft::geom::norm_angle(p.shape.rot),
                layers(p.layers).join(" ")
            );
        }
    }
    Ok(true)
}

/// The ways out of a pad.
fn exits_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::room;
    let a = Args::parse(argv, &["json"])?;
    let (b, _) = kicad::load(&a.board()?)?;
    let name = a.pos.get(1).ok_or("pcbcraft exits BOARD REF.PAD")?;
    let (pi, di) = pad_by_name(&b, name)?;
    let net = b.parts[pi].pads[di].net;
    let width = a.num("width")?.unwrap_or_else(|| b.class_of(net).track_width);
    let reach = a.num("reach")?.unwrap_or(0.5);
    let ex = room::exits(&b, pi, di, width, reach);
    let open = ex.iter().filter(|e| e.blocked.is_none()).count();
    if a.has("json") {
        let j = Json::obj(vec![
            ("pad", name.as_str().into()),
            ("net", b.net_name(net).into()),
            ("width", width.into()),
            ("reach", reach.into()),
            (
                "exits",
                Json::Arr(
                    ex.iter()
                        .map(|e| {
                            let mut v = vec![("layer", b.layers[e.layer].as_str().into()), ("dir", room::compass(e.dir).into()), ("open", e.blocked.is_none().into())];
                            if let Some((what, gap, need)) = &e.blocked {
                                v.extend([("by", what.as_str().into()), ("gap", ((gap * 1e4).round() / 1e4).into()), ("needs", (*need).into())]);
                            }
                            v.push(("free_mm", ((e.free * 10.0).round() / 10.0).into()));
                            if let Some(w) = &e.stop {
                                v.push(("stopped_by", w.as_str().into()));
                            }
                            Json::obj(v)
                        })
                        .collect(),
                ),
            ),
        ]);
        println!("{}", j.pretty());
        return Ok(open > 0);
    }
    println!("exits      {name} ({}), a {width} mm track {reach} mm out: {open} of {} ways open", b.net_name(net), ex.len());
    for l in room::exits_lines(&b, &ex) {
        println!("  {l}");
    }
    Ok(open > 0)
}

/// Where a part fits, nearest first.
fn room_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::room;
    let a = Args::parse(argv, &["json"])?;
    let path = a.board()?;
    let (b, _) = kicad::load(&path)?;
    let (part, skip, name) = match (a.get("footprint"), a.pos.get(1)) {
        (Some(fp), _) => (kicad::footprint(fp, &b.layers)?, None, fp.to_string()),
        (None, Some(r)) => {
            let i = b.parts.iter().position(|p| &p.refdes == r).ok_or_else(|| format!("no part {r} on the board"))?;
            (b.parts[i].clone(), Some(i), r.clone())
        }
        (None, None) => return Err("pcbcraft room BOARD REF, or --footprint LIB:NAME".into()),
    };
    let near = match a.get("near") {
        // A pad by name: its centre.
        Some(v) if v.contains('.') && !v.contains(',') => {
            let (pi, di) = pad_by_name(&b, v)?;
            b.parts[pi].to_abs(b.parts[pi].pads[di].pos)
        }
        // A part by name: its middle.
        Some(v) if !v.contains(',') => b.parts.iter().find(|q| q.refdes == v).map(|q| q.center()).ok_or_else(|| format!("--near {v}: no part by that name. It takes X,Y in mm, a part (RS6) or a pad of one (RS6.2)"))?,
        Some(v) => pair(v, "--near")?,
        None if skip.is_some() => part.abs_body().center(),
        None => return Err("--near X,Y: where to look for room".into()),
    };
    let own = if skip.is_some() { part.rot } else { 0.0 };
    let rots = match a.get("rot").unwrap_or("any") {
        "any" => (0..4).map(|k| norm_rot(own + 90.0 * k as f64)).collect(),
        "keep" => vec![own],
        list => list.split(',').map(|v| v.trim().parse::<f64>().map_err(|_| format!("--rot: '{v}' is not an angle"))).collect::<Result<Vec<_>, _>>()?,
    };
    let half = part.body.w().min(part.body.h()) / 2.0;
    let step = a.num("step")?.unwrap_or(0.25);
    let p = room::Params {
        near,
        count: a.num("count")?.map(|v| v as usize).unwrap_or(5).max(1),
        within: a.num("within")?.unwrap_or(10.0),
        step,
        rots,
        apart: a.num("apart")?.unwrap_or(half.max(step)),
        pad: match a.get("pad") {
            Some(n) => Some(part.pads.iter().position(|p| p.name == n).ok_or_else(|| format!("--pad {n}: {name} has no pad by that name"))?),
            None => None,
        },
        clear: a
            .all("clear")
            .iter()
            .map(|c| {
                let (r, d) = c.split_once(':').ok_or_else(|| format!("--clear {c}: REF:MM"))?;
                let i = b.parts.iter().position(|p| p.refdes == r).ok_or_else(|| format!("--clear {c}: no part {r}"))?;
                Ok((i, d.parse::<f64>().map_err(|_| format!("--clear {c}: REF:MM"))?))
            })
            .collect::<Result<Vec<_>, String>>()?,
    };
    let t0 = std::time::Instant::now();
    let found = room::find(&b, &part, skip, &p);
    if a.has("json") {
        let mut j = found.to_json(&name);
        j.set("near", Json::Arr(vec![near.x.into(), near.y.into()]));
        j.set("ms", (t0.elapsed().as_millis() as usize).into());
        println!("{}", j.pretty());
        return Ok(!found.spots.is_empty());
    }
    println!(
        "room       {name} ({:.2} x {:.2} mm courtyard) near ({:.2}, {:.2}): {} place(s) within {} mm, {} tried in {} ms",
        found.size.0,
        found.size.1,
        near.x,
        near.y,
        found.spots.len(),
        p.within,
        found.tried,
        t0.elapsed().as_millis()
    );
    println!("refused    courtyard {}, copper {}, edge {}, keep-out {}", found.courtyard, found.copper, found.edge, found.keepout);
    if let Some(w) = &found.first_refusal {
        println!("nearest    {w}");
    }
    for (i, s) in found.spots.iter().enumerate() {
        let mv = if skip.is_some() { format!("   pcbcraft move {} {name} --to {:.4},{:.4} --rot {}", path.display(), s.pos.x, s.pos.y, s.rot) } else { String::new() };
        let by = a.get("pad").map(|n| format!("pad {n} ")).unwrap_or_default();
        println!("  {:>2}  middle ({:.2}, {:.2}) rot {:>3}  {by}{:.2} mm away{mv}", i + 1, s.mid.x, s.mid.y, s.rot, s.dist);
    }
    Ok(!found.spots.is_empty())
}

fn norm_rot(r: f64) -> f64 {
    let r = r.rem_euclid(360.0);
    if (r - 360.0).abs() < 1e-9 {
        0.0
    } else {
        r
    }
}

/// Two boards side by side: what came, what went, what stayed.
fn diff_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::changes;
    let a = Args::parse(argv, &["json"])?;
    // Two board files; or one board and two of its states, by default the last commit and the
    // file as it lies.
    let two_files = a.pos.len() == 2 && a.pos.iter().all(|p| p.ends_with(".kicad_pcb") && Path::new(p).is_file());
    let (from, to, board) = if two_files {
        (a.pos[0].clone(), a.pos[1].clone(), PathBuf::from(&a.pos[0]))
    } else {
        let board = a.board()?;
        (a.pos.get(1).cloned().unwrap_or_else(|| "HEAD".into()), a.pos.get(2).cloned().unwrap_or_else(|| "work".into()), board)
    };
    let (before, before_pro) = board_state(&board, &from)?;
    let (after, after_pro) = board_state(&board, &to)?;
    let mut c = changes::between(&before, &after);
    // Rules and classes come from the project file beside a board: with one of them missing the
    // two boards are read by different rules, and that is no change of the boards.
    let missing: Vec<&String> = [(&from, before_pro), (&to, after_pro)].into_iter().filter(|(_, has)| !has).map(|(n, _)| n).collect();
    let mut rules_note = None;
    if !missing.is_empty() {
        let rule_like = |n: &str| ["design rules", "net class", "a net class", "the net class", "nets in another class", "what the classes"].iter().any(|k| n.starts_with(k));
        let before_len = c.notes.len();
        c.notes.retain(|n| !rule_like(n));
        let names: Vec<String> = missing.iter().map(|p| Path::new(p).with_extension("kicad_pro").file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()).collect();
        rules_note = Some(format!(
            "rules and classes not compared: no {} beside the board{}",
            names.join(", no "),
            if c.notes.len() < before_len { " (the differences they would show come from that)" } else { "" }
        ));
    }
    let pz = changes::pieces(&before, &after);
    // Nets with copper on either board whose copper is just as it was.
    let with_copper: std::collections::BTreeSet<&str> = before
        .tracks
        .iter()
        .map(|t| before.net_name(t.net))
        .chain(before.vias.iter().map(|v| before.net_name(v.net)))
        .chain(after.tracks.iter().map(|t| after.net_name(t.net)))
        .chain(after.vias.iter().map(|v| after.net_name(v.net)))
        .filter(|n| !n.is_empty())
        .collect();
    let untouched = with_copper.iter().filter(|n| !c.nets.iter().any(|x| x.name == **n)).count();
    if let Some(f) = a.get("svg") {
        std::fs::write(f, diff_svg(&after, &c, &pz)).map_err(|e| format!("{f}: {e}"))?;
    }
    let places = pcbcraft::diff::gather(c.clone(), pz.clone(), &before, &after);
    if let Some(f) = a.get("o") {
        std::fs::write(f, pcbcraft::diff::html(&places, &before, &after, &from, &to)).map_err(|e| format!("{f}: {e}"))?;
    }
    // For a comment on a pull request: a picture of each place, and the comment.
    let most = a.num("most")?.unwrap_or(30.0).max(0.0) as usize;
    if let Some(dir) = a.get("pictures") {
        std::fs::create_dir_all(dir).map_err(|e| format!("{dir}: {e}"))?;
        for i in 0..places.spots.len().min(most) {
            let f = Path::new(dir).join(format!("place-{}.svg", i + 1));
            std::fs::write(&f, pcbcraft::diff::picture(&places, &before, &after, i, &from, &to).unwrap_or_default()).map_err(|e| format!("{}: {e}", f.display()))?;
        }
    }
    if let Some(f) = a.get("markdown") {
        let title = board.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        std::fs::write(f, pcbcraft::diff::markdown(&places, a.get("title").unwrap_or(&title), &from, &to, a.get("picture-url").unwrap_or(""), most)).map_err(|e| format!("{f}: {e}"))?;
    }
    if a.has("json") {
        const MOST: usize = 500;
        let track = |b: &Board, t: &pcbcraft::board::Track| {
            Json::obj(vec![
                ("net", b.net_name(t.net).into()),
                ("layer", b.layers.get(t.layer).map(|l| l.as_str()).unwrap_or("").into()),
                ("from", Json::Arr(vec![t.a.x.into(), t.a.y.into()])),
                ("to", Json::Arr(vec![t.b.x.into(), t.b.y.into()])),
                ("width", t.width.into()),
            ])
        };
        let via = |b: &Board, v: &pcbcraft::board::Via| Json::obj(vec![("net", b.net_name(v.net).into()), ("at", Json::Arr(vec![v.pos.x.into(), v.pos.y.into()])), ("dia", v.dia.into())]);
        let mut j = c.to_json();
        j.set("same", c.is_empty().into());
        j.set("rules_compared", rules_note.is_none().into());
        j.set("from", from.as_str().into());
        j.set("to", to.as_str().into());
        j.set("places", places.places_json());
        j.set("nets_with_copper", with_copper.len().into());
        j.set("nets_untouched", untouched.into());
        j.set(
            "pieces",
            Json::obj(vec![
                ("new_tracks", Json::Arr(pz.added_tracks.iter().take(MOST).map(|t| track(&after, t)).collect())),
                ("gone_tracks", Json::Arr(pz.removed_tracks.iter().take(MOST).map(|t| track(&before, t)).collect())),
                ("new_vias", Json::Arr(pz.added_vias.iter().take(MOST).map(|v| via(&after, v)).collect())),
                ("gone_vias", Json::Arr(pz.removed_vias.iter().take(MOST).map(|v| via(&before, v)).collect())),
                ("cut_at", MOST.into()),
            ]),
        );
        println!("{}", j.pretty());
        return Ok(c.is_empty());
    }
    if let Some(n) = &rules_note {
        println!("rules      {n}");
    }
    if c.is_empty() {
        println!("diff       the same: no part, copper, outline, zone or rule differs");
        return Ok(true);
    }
    println!("diff       {} → {}: {}", from, to, c.headline());
    for l in c.lines() {
        println!("  {l}");
    }
    for (i, s) in places.spots.iter().enumerate() {
        println!("place {:>3}  around ({:.1}, {:.1}), {:.1} × {:.1} mm: {}", i + 1, s.area.center().x, s.area.center().y, s.area.w(), s.area.h(), s.lines.join("; "));
    }
    println!(
        "copper     tracks +{} -{}, vias +{} -{}; nets with copper on either board {}, of them unchanged {}",
        pz.added_tracks.len(),
        pz.removed_tracks.len(),
        pz.added_vias.len(),
        pz.removed_vias.len(),
        with_copper.len(),
        untouched
    );
    if let Some(f) = a.get("svg") {
        println!("wrote {f}");
    }
    if let Some(f) = a.get("o") {
        println!("wrote {f}: each place before and after, the change picked out");
    }
    Ok(false)
}

/// AFTER as a picture, dimmed, with what came in green, what went in red and moved parts as arrows.
fn diff_svg(after: &Board, c: &pcbcraft::changes::Changes, pz: &pcbcraft::changes::Pieces) -> String {
    use std::fmt::Write as _;
    let base = svg::render(after, &[]);
    let bb = after.bbox().grow(2.0);
    let u = bb.w().max(bb.h()) / 300.0;
    let mut o = String::new();
    let _ = write!(o, r##"<rect x="{:.3}" y="{:.3}" width="{:.3}" height="{:.3}" fill="#000" opacity="0.5"/>"##, bb.lo.x, bb.lo.y, bb.w(), bb.h());
    for (list, colour) in [(&pz.removed_tracks, "#ff4d5e"), (&pz.added_tracks, "#3dff8f")] {
        let _ = write!(o, r##"<g stroke="{colour}" stroke-linecap="round" fill="none">"##);
        for t in list.iter() {
            let _ = write!(o, r#"<line x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}" stroke-width="{:.3}"/>"#, t.a.x, t.a.y, t.b.x, t.b.y, t.width.max(2.0 * u));
        }
        o.push_str("</g>");
    }
    for (list, colour) in [(&pz.removed_vias, "#ff4d5e"), (&pz.added_vias, "#3dff8f")] {
        for v in list.iter() {
            let _ = write!(o, r##"<circle cx="{:.3}" cy="{:.3}" r="{:.3}" fill="none" stroke="{colour}" stroke-width="{:.3}"/>"##, v.pos.x, v.pos.y, v.dia / 2.0 + u, 1.5 * u);
        }
    }
    for p in &c.parts {
        match (p.from, p.to) {
            (Some(a), Some(b)) if a.0.dist(b.0) > 0.005 => {
                let _ = write!(
                    o,
                    r##"<line x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}" stroke="#ffb020" stroke-width="{:.3}" stroke-dasharray="{:.3} {:.3}"/><circle cx="{:.3}" cy="{:.3}" r="{:.3}" fill="#ffb020"/>"##,
                    a.0.x, a.0.y, b.0.x, b.0.y, 1.5 * u, 4.0 * u, 3.0 * u, b.0.x, b.0.y, 3.0 * u
                );
            }
            (None, Some(b)) => {
                let _ = write!(o, r##"<circle cx="{:.3}" cy="{:.3}" r="{:.3}" fill="none" stroke="#3dff8f" stroke-width="{:.3}"/>"##, b.0.x, b.0.y, 8.0 * u, 2.0 * u);
            }
            (Some(a), None) => {
                let r = 6.0 * u;
                let _ = write!(o, r##"<path d="M{:.3} {:.3}l{:.3} {:.3}M{:.3} {:.3}l{:.3} {:.3}" stroke="#ff4d5e" stroke-width="{:.3}"/>"##, a.0.x - r, a.0.y - r, 2.0 * r, 2.0 * r, a.0.x + r, a.0.y - r, -2.0 * r, 2.0 * r, 2.0 * u);
            }
            _ => {}
        }
        if let Some(b) = p.to.or(p.from) {
            let _ = write!(o, r##"<text x="{:.3}" y="{:.3}" font-size="{:.3}" fill="#ffd27a" font-family="monospace">{}</text>"##, b.0.x + 4.0 * u, b.0.y - 4.0 * u, 9.0 * u, p.refdes);
        }
    }
    let fs = 6.0 * u;
    let _ = write!(
        o,
        r##"<g font-family="sans-serif" font-size="{fs:.3}"><text x="{:.3}" y="{:.3}" fill="#3dff8f">+ {} tracks, {} vias</text><text x="{:.3}" y="{:.3}" fill="#ff4d5e">− {} tracks, {} vias</text><text x="{:.3}" y="{:.3}" fill="#ffb020">{} part(s) changed</text></g>"##,
        bb.lo.x + fs, bb.lo.y + 1.5 * fs, pz.added_tracks.len(), pz.added_vias.len(),
        bb.lo.x + fs, bb.lo.y + 2.8 * fs, pz.removed_tracks.len(), pz.removed_vias.len(),
        bb.lo.x + fs, bb.lo.y + 4.1 * fs, c.parts.len()
    );
    match base.rfind("</svg>") {
        Some(i) => format!("{}{o}{}", &base[..i], &base[i..]),
        None => base,
    }
}

fn changes_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::{changes, habits};
    let a = Args::parse(argv, &["json", "take", "back", "lock"])?;
    let path = a.board()?;
    let found = changes::since_last_point(&path)?;
    let busy = changes::open_in_kicad(&path);
    if a.has("json") {
        let mut j = found.as_ref().map(|c| c.to_json()).unwrap_or_else(|| changes::Changes::default().to_json());
        j.set("changed", found.is_some().into());
        j.set("open_in_kicad", busy.into());
        println!("{}", j.pretty());
        return Ok(true);
    }
    let Some(c) = found else {
        println!("changes    none: the board is as its last restore point has it");
        return Ok(true);
    };
    if c.is_empty() {
        println!("changes    the files were saved by another program, and nothing in them is different");
    } else {
        println!("changes    by hand since the last restore point: {}", c.headline());
        for l in c.lines() {
            println!("  {l}");
        }
    }
    if busy {
        println!("  note       KiCad has the board open: what it has not saved yet is not seen here");
    }
    let wants = a.has("take") || a.has("back") || a.has("habit");
    if !wants {
        if !c.is_empty() {
            println!("next       --take keeps them (--lock holds the moved parts in place), --back puts the board back,");
            println!("           --habit NAME [--scope board|project|all] [-m WHAT YOU MEANT] keeps them and makes a habit of them");
        }
        return Ok(true);
    }
    workspace::guard(&path)?;
    if busy {
        return Err("KiCad has the board open: close it there first, so that the two do not write over each other".into());
    }
    if a.has("back") {
        let pt = changes::put_back(&path, &c)?;
        println!("back       the board is as it was (#{}); what was made by hand is kept as the restore point before it", pt.id);
        return Ok(true);
    }
    let scope = match a.get("scope") {
        None => habits::Scope::Board,
        Some(s) => habits::Scope::parse(s).ok_or("--scope: board, project or all")?,
    };
    // The habit first: a name that is taken is found out before anything is recorded.
    let habit = match a.get("habit") {
        Some(_) if c.is_empty() => return Err("nothing was changed that a habit could be made of".into()),
        Some(name) => Some(habits::add(&path, name, scope, a.get("m").unwrap_or(""), c.to_json())?),
        None => None,
    };
    let pt = changes::take(&path, &c, a.has("lock"), if habit.is_some() { "" } else { a.get("m").unwrap_or("") })?;
    println!("taken      the board as it was made by hand is restore point #{}{}", pt.id, if a.has("lock") && !c.moved().is_empty() { format!("; locked: {}", c.moved().join(" ")) } else { String::new() });
    if let Some(h) = habit {
        habits::set_point(&path, &h.name, pt.id)?;
        println!("habit      '{}' for {}: not worked out yet, so it does nothing", h.name, h.scope.words());
        println!("next       pcbcraft habits {} --show '{}' says what to do; --work '{}' hands it to your assistant", a.pos[0], h.name, h.name);
    }
    Ok(true)
}

/// Copper near a place listed, or put right a few pieces at a time.
fn copper_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::copper::{self, Edit};
    let a = Args::parse(argv, &["json", "open-ok"])?;
    let path = a.board()?;
    if let Some(at) = a.get("at") {
        let b = board_at_point(&a)?;
        let at = copper::parse_pt(at)?;
        let r = a.num("radius")?.unwrap_or(1.5);
        let lines = copper::list(&b, at, r);
        println!("copper     within {r} mm of ({:.3}, {:.3}): {}", at.x, at.y, if lines.is_empty() { "nothing" } else { "" });
        for l in lines {
            println!("  {l}");
        }
        return Ok(true);
    }
    let (board, doc) = kicad::load(&path)?;
    let mut e = Edit::default();
    for d in a.all("drop") {
        copper::parse_ids(&board, &d, &mut e)?;
    }
    let layer = |l: &str| board.layers.iter().position(|x| x == l).ok_or_else(|| format!("no copper layer {l}: {}", board.layers.join(" ")));
    let net = |n: &str| board.net_id(n).ok_or_else(|| format!("no net named '{n}'"));
    for t in a.all("track") {
        // LAYER:NET:POINTS, as wide as the net is drawn there; LAYER:WIDTH:NET:POINTS on purpose.
        let f: Vec<&str> = t.splitn(4, ':').collect();
        let given = f.len() == 4 && f[1].parse::<f64>().is_ok();
        let f: Vec<&str> = if given { f } else { t.splitn(3, ':').collect() };
        if f.len() < 3 {
            return Err(format!("--track '{t}': LAYER:NET:X,Y;X,Y… (or LAYER:WIDTH:NET:X,Y;X,Y…)"));
        }
        let (l, n, pts) = if given { (layer(f[0])?, net(f[2])?, f[3]) } else { (layer(f[0])?, net(f[1])?, f[2]) };
        let pts: Vec<_> = pts.split(';').filter(|p| !p.trim().is_empty()).map(copper::parse_pt).collect::<Result<_, _>>()?;
        if pts.len() < 2 {
            return Err(format!("--track '{t}': a track runs through two points at least"));
        }
        let width = if given { f[1].parse().unwrap() } else { pcbcraft::alike::width_at(&board, &pcbcraft::alike::Spot { at: pts[0], turn: 0.0, layer: l, net: n, radius: 0.3, pad: String::new() }) };
        e.tracks.push((l, width, n, pts));
    }
    for v in a.all("via") {
        // NET:X,Y, and a size after it when wanted: DIA/DRILL, or "like" for the size most of the
        // net's vias have that are not of its class's size (those the router set from pads to a
        // plane, often smaller than the class's).
        let (head, last) = v.rsplit_once(':').ok_or_else(|| format!("--via '{v}': NET:X,Y[:DIA/DRILL|like]"))?;
        let (n, p, size) = if last.contains('/') || last == "like" {
            let (n, p) = head.rsplit_once(':').ok_or_else(|| format!("--via '{v}': NET:X,Y[:DIA/DRILL|like]"))?;
            (n, p, Some(last))
        } else {
            (head, last, None)
        };
        let n = net(n)?;
        let c = board.class_of(n);
        let (dia, drill) = match size {
            None => (c.via_dia, c.via_drill),
            Some("like") => {
                // The class's own size is what no size gives already: "like" is the size most of
                // the net's other vias have, the router's from pads to a plane among them.
                let class = ((c.via_dia * 1000.0).round() as i64, (c.via_drill * 1000.0).round() as i64);
                let mut sizes: Vec<((i64, i64), usize)> = Vec::new();
                for x in board.vias.iter().filter(|x| x.net == n) {
                    let k = ((x.dia * 1000.0).round() as i64, (x.drill * 1000.0).round() as i64);
                    if k == class {
                        continue;
                    }
                    match sizes.iter_mut().find(|s| s.0 == k) {
                        Some(s) => s.1 += 1,
                        None => sizes.push((k, 1)),
                    }
                }
                let best = sizes.iter().max_by_key(|s| s.1).ok_or_else(|| format!("--via '{v}': the net has no vias but of its class's size ({}/{}); give DIA/DRILL", c.via_dia, c.via_drill))?;
                (best.0 .0 as f64 / 1000.0, best.0 .1 as f64 / 1000.0)
            }
            Some(t) => {
                let (d, h) = t.split_once('/').unwrap();
                let (d, h): (f64, f64) = (d.parse().map_err(|_| format!("--via '{v}': bad diameter"))?, h.parse().map_err(|_| format!("--via '{v}': bad drill"))?);
                if h >= d {
                    return Err(format!("--via '{v}': the drill must be smaller than the diameter"));
                }
                (d, h)
            }
        };
        e.vias.push((copper::parse_pt(p)?, n, dia, drill));
    }
    for m in a.all("move") {
        let (id, p) = m.split_once(':').ok_or_else(|| format!("--move '{m}': v.9b01e2:X,Y"))?;
        match copper::resolve(&board, id)? {
            ('v', n) => e.move_vias.push((n[0], copper::parse_pt(p)?)),
            _ => return Err(format!("--move: '{id}' is not a via: v.9b01e2")),
        }
    }
    if e.is_empty() {
        return Err("nothing to do: --at X,Y lists the copper near a place; --drop, --track, --via and --move change it".into());
    }
    let out = a.out(&path)?;
    if out == path {
        if pcbcraft::changes::since_last_point(&path)?.is_some_and(|c| !c.is_empty()) {
            return Err("the board was changed by hand since the last restore point: say first what is done with that (pcbcraft changes)".into());
        }
        if pcbcraft::changes::open_in_kicad(&path) {
            return Err("KiCad has the board open: close it there first, so that the two do not write over each other".into());
        }
    }
    let after = e.apply(&board)?;
    // --open-ok: copper taken up on purpose may leave links open; a fault is still refused.
    let said = copper::judge_with(&board, &after, a.has("open-ok"))?;
    carry_project(&path, &out);
    kicad::save(&after, &doc, &out, &kicad::SaveOptions::default())?;
    println!("copper     {said}");
    if out == path {
        let note = a.get("m").map(|m| format!("copper by hand: {m}")).unwrap_or_else(|| "copper by hand".into());
        let rep = drc::check(&after);
        let pt = Project::of(&path).save_point("copper", &note, Json::Null, pcbcraft::project::characterize(&after, &rep))?;
        println!("saved      restore point #{}", pt.id);
    } else {
        println!("wrote      {}", out.display());
    }
    Ok(true)
}

/// The habits that hold for a board: listed, switched, worked out.
fn habits_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::habits;
    let a = Args::parse(argv, &["json"])?;
    let path = a.board()?;
    if let Some(name) = a.get("show") {
        print!("{}", habits::brief(&path, name)?);
        return Ok(true);
    }
    let said = |h: &habits::Habit, what: &str| println!("habit      '{}' {what}", h.name);
    if let Some(name) = a.get("on") {
        said(&habits::switch(&path, name, true)?, "is on");
    }
    if let Some(name) = a.get("off") {
        said(&habits::switch(&path, name, false)?, "is off");
    }
    if let Some(name) = a.get("drop") {
        said(&habits::drop(&path, name)?, "is dropped");
    }
    if let Some(name) = a.get("set") {
        let file = a.pos.get(1).ok_or("--set NAME ANSWER: the answer is missing, as JSON or as a file that holds it")?;
        // The answer itself, or a file that holds it.
        let text = if file.trim_start().starts_with('{') { file.clone() } else { std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))? };
        let j = Json::parse(&text).map_err(|e| format!("the answer: {e}"))?;
        // A standing setting of the board needs no example: the habit is made when there is none.
        if !habits::for_board(&path).iter().any(|h| h.name.eq_ignore_ascii_case(name)) {
            let scope = match a.get("scope") {
                None => habits::Scope::Board,
                Some(s) => habits::Scope::parse(s).ok_or("--scope: board, project or all")?,
            };
            habits::add(&path, name, scope, a.get("m").unwrap_or(""), Json::Null)?;
            println!("habit      '{name}' made, for {}", scope.words());
        }
        let h = habits::set(&path, name, &j)?;
        said(&h, "is worked out");
    }
    if let Some(name) = a.get("work") {
        println!("assistant  working out '{name}' …");
        let h = habits::work(&path, name, &mut |l| println!("  {l}"))?;
        said(&h, "is worked out");
    }
    if let Some(name) = a.get("point") {
        let n = a.pos.get(1).ok_or("--point NAME N: the number of the restore point is missing")?;
        let id: usize = n.parse().map_err(|_| format!("--point: '{n}' is not a number"))?;
        pcbcraft::alike::example(&path, id, &[])?;
        said(&habits::set_point(&path, name, id)?, &format!("was shown in restore point #{id}"));
    }
    if let Some(name) = a.get("alike") {
        let h = habits::for_board(&path).into_iter().find(|h| h.name.eq_ignore_ascii_case(name)).ok_or_else(|| format!("no habit called '{name}' here"))?;
        let ex = habits::example_of(&path, &h)?;
        let (now, _) = kicad::load(&path)?;
        let least = a.num("least")?.unwrap_or(0.6);
        let most = a.num("most")?.unwrap_or(20.0) as usize;
        let found = pcbcraft::alike::find(&now, &ex, least, most);
        if a.has("json") {
            let spots = Json::Arr(ex.spots.iter().map(|s| s.to_json(&ex.before)).collect());
            let j = Json::obj(vec![("before", ex.points.0.into()), ("after", ex.points.1.into()), ("example", spots), ("alike", Json::Arr(found.iter().map(|f| f.to_json(&now)).collect()))]);
            println!("{}", j.pretty());
            return Ok(true);
        }
        println!("example    restore point #{} → #{}: {} spot(s) changed by hand", ex.points.0, ex.points.1, ex.spots.len());
        for (k, s) in ex.spots.iter().enumerate() {
            println!("  {:>2}. {}, {:.1} mm around, the change is {:.0} % of its picture", k + 1, s.text(&ex.before), s.radius, 100.0 * pcbcraft::alike::change_seen(&ex, k));
        }
        if found.is_empty() {
            println!("alike      none: no spot whose surroundings look at least {least} like the example's looks like it before it was put right");
            return Ok(true);
        }
        println!("alike      {} spot(s), the likest first (surroundings like the example's; where the change is, like it before → after):", found.len());
        for (k, f) in found.iter().enumerate() {
            println!("  {:>2}. {}  {:.2}; {:.2} → {:.2}  (example spot {})", k + 1, f.spot.text(&now), f.context, f.before, f.after, f.example + 1);
        }
        return Ok(true);
    }
    if let Some(name) = a.get("finish-brief") {
        print!("{}", habits::finish_brief(&path, name, a.num("most")?.unwrap_or(20.0) as usize)?);
        return Ok(true);
    }
    if let Some(name) = a.get("finish") {
        println!("assistant  a finishing pass with '{name}' …");
        let n = habits::finish(&path, name, a.num("most")?.unwrap_or(20.0) as usize, &mut |l| println!("  {l}"))?;
        println!("finish     {n} restore point(s) made");
        return Ok(true);
    }
    let all = habits::for_board(&path);
    if a.has("json") {
        println!("{}", Json::Arr(all.iter().map(|h| h.to_json()).collect()).pretty());
        return Ok(true);
    }
    if all.is_empty() {
        println!("habits     none: one is made of a change by hand (pcbcraft changes BOARD --habit NAME)");
        return Ok(true);
    }
    println!("habits     {}, {} on", all.len(), all.iter().filter(|h| h.on).count());
    for h in &all {
        println!("  {:<3} {:<24} {:<8} {}", if h.on { "on" } else { "off" }, format!("'{}'", h.name), h.scope.name(), if h.open() { "not worked out yet: it does nothing".to_string() } else if h.does.is_empty() { h.options_text() } else { h.does.clone() });
        if !h.open() && !h.does.is_empty() && !h.options_text().is_empty() {
            println!("      {}", h.options_text());
        }
        if !h.needs.is_empty() {
            println!("      needs: {}", h.needs);
        }
    }
    Ok(true)
}

fn points_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json", "rank", "all"])?;
    if a.has("rank") || a.has("all") {
        return points_ranked(&a);
    }
    let pts = Project::of(&a.board()?).points();
    if a.has("json") {
        println!("{}", Json::Arr(pts.iter().map(|p| p.to_json()).collect()).pretty());
        return Ok(true);
    }
    println!("  #  time                  stage     open  errors  track mm  vias  board mm      note");
    for p in &pts {
        let n = |k: &str| p.metrics.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
        println!(
            "{:>3}  {}  {:<8} {:>5} {:>7} {:>9.1} {:>5}  {:>5.1} x {:<5.1} {}",
            p.id,
            p.time,
            p.stage,
            n("unconnected_links"),
            n("clearance") + n("edge") + n("courtyard"),
            n("track_mm"),
            n("vias"),
            n("board_w"),
            n("board_h"),
            p.note
        );
    }
    Ok(true)
}

/// `points --rank [--all]`: the ledger of trials (GitHub #13). The routed restore points, of this
/// branch or of every branch, the best first: by open links, then faults, then vias and copper;
/// each with where its open links gather.
fn points_ranked(a: &Args) -> Result<bool, String> {
    let proj = Project::of(&a.board()?);
    let mut pts: Vec<(String, project::Point)> = if a.has("all") { proj.all_points()? } else { proj.points().into_iter().map(|p| (String::new(), p)).collect() };
    pts.retain(|(_, p)| p.metrics.get("unconnected_links").is_some() && p.metrics.get("track_mm").and_then(|v| v.as_f64()).unwrap_or(0.0) > 0.0);
    let n = |p: &project::Point, k: &str| p.metrics.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
    let faults = |p: &project::Point| n(p, "clearance") + n(p, "edge") + n(p, "keepout") + n(p, "via_pad") + n(p, "hole_to_hole");
    pts.sort_by(|(_, x), (_, y)| n(x, "unconnected_links").total_cmp(&n(y, "unconnected_links")).then(faults(x).total_cmp(&faults(y))).then(n(x, "vias").total_cmp(&n(y, "vias"))).then(n(x, "track_mm").total_cmp(&n(y, "track_mm"))));
    let top = a.num("top")?.unwrap_or(10.0) as usize;
    let shown: Vec<&(String, project::Point)> = pts.iter().take(top).collect();
    let hot_of = |p: &project::Point| -> String {
        let Some(Json::Arr(h)) = p.metrics.get("hot") else { return String::new() };
        let Some(c) = h.first() else { return String::new() };
        let f = |k: &str| c.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
        let parts: Vec<String> = match c.get("parts") {
            Some(Json::Arr(v)) => v.iter().take(3).filter_map(|x| x.as_arr().first().and_then(|r| r.as_str()).map(str::to_string)).collect(),
            _ => vec![],
        };
        format!("{} at ({:.0}, {:.0}) {}", f("ends"), f("x0"), f("y0"), parts.join(" "))
    };
    if a.has("json") {
        println!("{}", Json::Arr(shown.iter().map(|(br, p)| {
            let mut j = p.to_json();
            j.set("branch", br.as_str().into());
            j
        }).collect()).pretty());
        return Ok(true);
    }
    println!("{} routed restore point(s){}, the best {}:", pts.len(), if a.has("all") { " on every branch" } else { "" }, shown.len());
    println!("  {:<14} {:>4}  {:>5} {:>6} {:>5} {:>7} {:>9}  {:<6}  {:<28} note", "branch", "#", "open", "faults", "vias", "in pad", "track mm", "layers", "most ends");
    for (br, p) in &shown {
        println!(
            "  {:<14} {:>4}  {:>5} {:>6} {:>5} {:>7} {:>9.1}  {:<6}  {:<28} {}",
            if br.is_empty() { "-" } else { br.as_str() },
            p.id,
            n(p, "unconnected_links"),
            faults(p),
            n(p, "vias"),
            n(p, "in_pad"),
            n(p, "track_mm"),
            n(p, "layers"),
            hot_of(p),
            p.note
        );
    }
    Ok(true)
}

fn restore_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let id: usize = a.pos.get(1).and_then(|s| s.parse().ok()).ok_or("restore point number missing")?;
    let pt = Project::of(&a.board()?).restore(id)?;
    println!("point      #{} saved: {}", pt.id, pt.note);
    Ok(true)
}

fn home_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json"])?;
    if let Some(r) = a.get("remote") {
        let remote = Some(r).filter(|r| !matches!(*r, "none" | "")).map(|r| r.to_string());
        if remote.as_ref().is_some_and(|r| !r.contains("{name}")) {
            return Err("the remote needs {name} where the project's name goes, as in git@host:you/{name}.git".into());
        }
        workspace::Settings { remote, ..workspace::Settings::load() }.save()?;
    }
    if let Some(l) = a.get("label") {
        let label = match l {
            "none" | "" => None,
            l => Some(pcbcraft::marks::parse_size(l).map(|_| l.to_string())?),
        };
        workspace::Settings { label, ..workspace::Settings::load() }.save()?;
    }
    if let Some(c) = a.get("assistant") {
        let assistant = Some(c.trim()).filter(|c| !matches!(*c, "none" | "")).map(|c| c.to_string());
        workspace::Settings { assistant, ..workspace::Settings::load() }.save()?;
    }
    let root = workspace::root();
    let settings = workspace::Settings::load();
    let projects = workspace::projects();
    if a.has("json") {
        let j = Json::obj(vec![
            ("root", root.to_string_lossy().to_string().into()),
            ("remote", settings.remote.as_deref().map(Json::from).unwrap_or(Json::Null)),
            ("label", settings.label.as_deref().map(Json::from).unwrap_or(Json::Null)),
            ("assistant", settings.assistant.as_deref().map(Json::from).unwrap_or(Json::Null)),
            ("projects", Json::Arr(projects.iter().map(|p| p.to_json()).collect())),
        ]);
        println!("{}", j.pretty());
        return Ok(true);
    }
    println!("workspace  {}{}", root.display(), if root.is_dir() { "" } else { " (not there yet: the first project taken in makes it)" });
    if let Some(service) = workspace::synced(&root) {
        println!("  warning    this folder is copied back and forth by {service}, which breaks git repositories: set PCBCRAFT_HOME to a folder that is not");
    }
    match &settings.remote {
        Some(r) => println!("remote     {r}"),
        None => println!("remote     none: projects stay on this machine"),
    }
    if let Some(l) = &settings.label {
        println!("sticker    room for one of {l} mm is kept on every board that is marked");
    }
    if let Some(c) = &settings.assistant {
        println!("assistant  {c}  (works habits out: pcbcraft habits BOARD --work NAME)");
    }
    println!("projects   {}", projects.len());
    for p in &projects {
        let rel = |f: &Option<PathBuf>| f.as_ref().and_then(|f| f.strip_prefix(&p.dir).ok()).map(|f| f.display().to_string());
        let what = rel(&p.board).or_else(|| rel(&p.schematic).map(|s| format!("{s} (no board yet)"))).unwrap_or_else(|| "no board".into());
        let branch = p.board.as_ref().or(p.schematic.as_ref()).and_then(|f| Project::of(f).branch().ok()).unwrap_or_default();
        let from = if p.from.is_empty() { String::new() } else { format!("  taken {} from {}", p.taken.get(..10).unwrap_or(&p.taken), p.from) };
        println!("  {:<18} {:<12} {what}{from}", p.name, branch);
    }
    Ok(true)
}

fn adopt_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["dry-run", "json", "with-ignored", "as-converted"])?;
    let source = a.pos.first().map(PathBuf::from).ok_or("the folder or file of a KiCad project is missing")?;
    let mut p = workspace::AdoptParams { name: a.get("name").map(|n| n.to_string()), dry: a.has("dry-run"), ignored: a.has("with-ignored"), tidy: !a.has("as-converted"), ..Default::default() };
    if let Some(mb) = a.num("max-mb")? {
        p.max_bytes = (mb * 1048576.0) as u64;
    }
    let rep = workspace::adopt(&source, &p)?;
    if a.has("json") {
        println!("{}", rep.to_json().pretty());
        return Ok(rep.netlist != "differs");
    }
    println!("{}  {} from {}{}", if rep.written { "adopted  " } else { "would take" }, rep.name, rep.from.display(), if rep.eagle { " (an Eagle board)" } else { "" });
    if rep.name.chars().count() > 12 {
        println!("  note       '{}' is {} letters, long for print on a board: --name gives the project a shorter one", rep.name, rep.name.chars().count());
    }
    println!("  into       {}", rep.dir.display());
    for (top, n) in rep.counts() {
        println!("  {:<10} {n} file{}", top, if n == 1 { "" } else { "s" });
    }
    let rel = |f: &Option<PathBuf>| f.as_ref().and_then(|f| f.strip_prefix(&rep.dir).ok()).map(|f| f.display().to_string());
    println!("  board      {}{}", rel(&rep.board).unwrap_or_else(|| "none yet: pcbcraft new makes one from the schematic".into()), if rep.eagle && !rep.written { " (KiCad's conversion of the Eagle board)" } else { "" });
    if !rep.left.is_empty() {
        println!("  left behind ({}):", rep.left.len());
        for (f, why) in rep.left.iter().take(if a.has("dry-run") { usize::MAX } else { 12 }) {
            println!("    {f}: {why}");
        }
        if !a.has("dry-run") && rep.left.len() > 12 {
            println!("    … and {} more, all in pcbcraft-origin.json", rep.left.len() - 12);
        }
    }
    for o in &rep.outside {
        println!("  warning    the project refers to {o}, outside its own folder: that was not taken");
    }
    if a.has("dry-run") {
        for f in &rep.files {
            println!("    {} -> {}", f.from, f.to);
        }
        return Ok(true);
    }
    if let Some(c) = &rep.converted {
        println!("  converted  the Eagle board to KiCad with {}: {} parts (Eagle: {} elements and holes), {} nets (Eagle: {} signals), {} track pieces, {} zones", c.tool, c.kicad.parts, c.eagle.parts, c.kicad.nets, c.eagle.nets, c.tracks, c.zones);
        if c.stray > 0 {
            println!("  note       {} drawings were on Eagle layers that KiCad has no counterpart for: they are on the layer Eco2.User", c.stray);
        }
        if c.kicad.parts != c.eagle.parts {
            println!("  warning    the number of parts changed in the conversion: look at the board before trusting it");
        }
        match (rep.names, &rep.names_note) {
            (Some((was, of, now, shown)), _) => println!("  names      placed anew on the silkscreen: {was} of {of} could be read, now {now} of {shown} (the board as KiCad converted it is one restore step back)"),
            (None, Some(why)) => println!("  names      left as converted: {why}"),
            _ => {}
        }
        println!("  note       the Eagle files are kept under eagle/. The schematic is not converted: KiCad does that only in its own window (File, Import, Non-KiCad Project)");
    }
    match rep.netlist.as_str() {
        _ if rep.eagle => {}
        "same" => println!("  netlist    the same as the original's"),
        "differs" => println!("  warning    the netlist of the copy differs from the original's: something the schematic reads did not come along"),
        other => println!("  netlist    {other}"),
    }
    if let Some(r) = &rep.remote {
        println!("  remote     origin = {r} (nothing pushed: make the repository there and push when you want it there)");
    }
    if let Some(bd) = &rep.board {
        if rep.written && !bd.with_extension("kicad_pro").exists() {
            println!("  warning    no project file (.kicad_pro) came with the board: KiCad's default rules and classes are used until there is one");
        }
    }
    println!("The original folder was not changed. From here on the project lives in the workspace as {}: pcbcraft check {}", rep.name, rep.name);
    Ok(rep.netlist != "differs")
}

fn branch_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json"])?;
    let path = a.board()?;
    let project = Project::of(&path);
    if let Some(name) = a.get("new") {
        project.branch_new(name)?;
        println!("branch     {name} started from where the board stands, and in use");
    } else if let Some(name) = a.get("delete") {
        project.branch_delete(name)?;
        println!("branch     {name} removed");
    } else if let Some(name) = a.pos.get(1) {
        if project.branch_switch(name)? {
            println!("kept       everything as it stood, as a commit on the branch left");
        }
        println!("branch     {name} in use");
    }
    let list = project.branches()?;
    if a.has("json") {
        println!("{}", Json::Arr(list.iter().map(|b| b.to_json()).collect()).pretty());
        return Ok(true);
    }
    println!("     branch              points  last result");
    for b in &list {
        let last = match &b.last {
            Some(p) => {
                let n = |k: &str| p.metrics.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
                format!("#{} {}: {} open, {:.0} mm, {} vias, {:.1} x {:.1} mm", p.id, p.stage, n("unconnected_links"), n("track_mm"), n("vias"), n("board_w"), n("board_h"))
            }
            None => "no restore point yet".into(),
        };
        println!("  {}  {:<18} {:>6}  {last}", if b.current { "*" } else { " " }, b.name, b.points);
    }
    Ok(true)
}

/// The app's work for a page in another program: commands in on stdin, answers and events out on
/// stdout, one JSON object a line. Each command runs on a thread of its own, so that a stop
/// reaches a run that is going.
fn serve_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::session::{self, App, Events};
    use std::io::{BufRead, Write};
    use std::sync::{Arc, Mutex};
    let a = Args::parse(argv, &[])?;
    // --here BOARD: the board is worked on where it lies, as an editor has it open.
    if let Some(b) = a.get("here") {
        pcbcraft::workspace::work_here(Path::new(b));
    }
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let say = {
        let out = out.clone();
        move |j: Json| {
            if let Ok(mut o) = out.lock() {
                let _ = writeln!(o, "{}", j.write());
                let _ = o.flush();
            }
        }
    };
    let events = {
        let say = say.clone();
        Events::new(move |event, payload| say(Json::obj(vec![("event", event.into()), ("payload", payload.into())])))
    };
    let app = Arc::new(App::default());
    let mut running = Vec::new();
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let (app, events, say) = (app.clone(), events.clone(), say.clone());
        running.retain(|h: &std::thread::JoinHandle<()>| !h.is_finished());
        running.push(std::thread::spawn(move || {
            let (id, answer) = match Json::parse(&line) {
                Ok(j) => {
                    let id = j.get("id").cloned().unwrap_or(Json::Null);
                    let cmd = j.get("cmd").and_then(|c| c.as_str()).unwrap_or("").to_string();
                    let args = j.get("args").cloned().unwrap_or(Json::obj(vec![]));
                    (id, session::call(&app, &events, &cmd, &args))
                }
                Err(e) => (Json::Null, Err(format!("not a command: {e}"))),
            };
            say(match answer {
                Ok(v) => Json::obj(vec![("id", id), ("value", v)]),
                Err(e) => Json::obj(vec![("id", id), ("error", e.into())]),
            });
        }));
    }
    // The input is over: what was asked is answered before going.
    for h in running {
        let _ = h.join();
    }
    Ok(true)
}

fn scene_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["view"])?;
    let path = a.board()?;
    let (b, _) = kicad::load(&path)?;
    // --view: as the page shows it, with its figures, restore points and standing.
    let j = if a.has("view") { pcbcraft::scene::view(&b, &path, false) } else { pcbcraft::scene::scene(&b) };
    println!("{}", j.write());
    Ok(true)
}

/// Writes a run as JSON lines: the starting board, then one event per round.
struct Recorder(Option<std::fs::File>);

impl Recorder {
    fn new(path: Option<&str>, b: &Board) -> Result<Recorder, String> {
        use std::io::Write;
        let Some(path) = path else { return Ok(Recorder(None)) };
        let mut f = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
        let mut s = pcbcraft::scene::scene(b);
        s.set("kind", "scene".into());
        writeln!(f, "{}", s.write()).map_err(|e| e.to_string())?;
        Ok(Recorder(Some(f)))
    }

    fn event(&mut self, make: impl FnOnce() -> Json) {
        use std::io::Write;
        if let Some(f) = &mut self.0 {
            let _ = writeln!(f, "{}", make().write());
        }
    }
}

fn snippet_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["hide-classes"])?;
    let path = a.board()?;
    let out = PathBuf::from(a.get("o").ok_or("snippet: -o OUT, a new file (the board itself is never written)")?);
    if out.exists() || out.with_extension("kicad_pro").exists() {
        return Err(format!("{} is there already: give a new name", out.display()));
    }
    let src = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let project = std::fs::read_to_string(path.with_extension("kicad_pro")).ok();
    let (b, _) = kicad::load(&path)?;
    let window = match (a.get("around"), a.get("at")) {
        (Some(_), Some(_)) => return Err("snippet: --around or --at, not both".into()),
        (Some(list), None) => pcbcraft::snippet::Window::Parts(list.split(',').map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).collect(), a.num("margin")?.unwrap_or(3.0)),
        (None, Some(at)) => { let (x, y) = xy_of(at, "at")?; pcbcraft::snippet::Window::Point(pcbcraft::geom::Pt::new(x, y), a.num("margin")?.unwrap_or(5.0)) },
        (None, None) => pcbcraft::snippet::Window::All,
    };
    let mut notes = a.all("note").iter().map(|t| pcbcraft::snippet::Note::parse(t)).collect::<Result<Vec<_>, _>>()?;
    // --notes all: the project's own notes (pcbcraft notes) on the piece; --notes N3,N5 those only.
    if a.has("notes") {
        let pick: Vec<u32> = a.get("notes").unwrap_or("").split(',').filter_map(|n| n.trim().trim_start_matches(['N', 'n']).parse().ok()).collect();
        let project_notes = pcbcraft::notes::Notes::read(&path)?;
        notes.extend(pcbcraft::snippet::Note::of_project(&project_notes, &pick));
    }
    let s = pcbcraft::snippet::make(&b, &src, project.as_deref(), &window, a.has("hide-classes"), &notes)?;
    std::fs::write(&out, &s.board).map_err(|e| format!("{}: {e}", out.display()))?;
    if let Some(p) = &s.project {
        std::fs::write(out.with_extension("kicad_pro"), p).map_err(|e| format!("{}: {e}", out.with_extension("kicad_pro").display()))?;
    }
    if let Some(o) = s.outline {
        println!("snippet    {:.1} x {:.1} mm: {} parts, {} tracks, {} vias, {} zones, {} nets", o.w(), o.h(), s.parts, s.tracks, s.vias, s.zones, s.nets);
    }
    println!("renamed    nets (GND, VCC1…, N1…), references, values that are not plain quantities, footprints from libraries of one's own");
    for (what, n) in &s.dropped {
        println!("  left out {what}: {n}");
    }
    if path.with_extension("kicad_dru").exists() {
        println!("  left out the custom rules file (.kicad_dru): it names nets and classes; when the fault needs a rule, write it again with the new names");
    }
    if s.notes > 0 {
        println!("notes      {} on the drawing layer (Dwgs.User): a ring at the place (a box round an area), a line and the words", s.notes);
    }
    if s.notes_off > 0 {
        println!("  left out {} place(s) of the project's notes: not on the piece", s.notes_off);
    }
    if !s.classes.is_empty() && !a.has("hide-classes") {
        println!("kept       net class names {}: --hide-classes renames them, if they say too much", s.classes.join(", "));
    }
    if let Some(m) = a.get("map") {
        let j = Json::Obj(s.map.iter().map(|(n, o)| (n.clone(), o.as_str().into())).collect());
        std::fs::write(m, j.pretty()).map_err(|e| format!("{m}: {e}"))?;
        println!("map        {m}: new names to old, for you only; do not send it with the piece");
    }
    if s.leaks.is_empty() {
        println!("checked    no name of the board is left in the piece's text");
    } else {
        println!("LEFT IN    {}: these names of the board are still in the piece; do not send it as it is", s.leaks.join(", "));
    }
    let (nb, _) = kicad::load(&out).map_err(|e| format!("the piece does not read back: {e}"))?;
    let chk = drc::check(&nb);
    println!("piece      reads back: {} parts, {} nets; check finds {} courtyard, {} clearance", nb.parts.len(), nb.nets.len().saturating_sub(1), chk.count("courtyard"), chk.count("clearance"));
    println!("next       run the command that failed on {} the same way; when it fails there too, the piece can go with the report", out.display());
    println!("wrote {}", out.display());
    Ok(s.leaks.is_empty())
}

fn synth_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["placed", "circuit"])?;
    let mut p = pcbcraft::synth::SynthParams::default();
    if let Some(v) = a.num("parts")? {
        p.parts = v as usize;
    }
    if let Some(v) = a.num("seed")? {
        p.seed = v as u64;
    }
    if let Some(v) = a.num("layers")? {
        p.layers = v as usize;
    }
    if let Some(v) = a.num("plcc")? {
        p.plcc = v as usize;
    }
    if let Some(v) = a.num("leds")? {
        p.leds = v as usize;
    }
    p.circuit = a.has("circuit");
    p.placed = a.has("placed");
    let out = a.get("o").ok_or("-o OUT.kicad_pcb missing")?;
    // A name without the board's extension gets it: the other commands know a board by it.
    let out = &if out.ends_with(".kicad_pcb") { out.to_string() } else { format!("{out}.kicad_pcb") };
    std::fs::write(out, pcbcraft::synth::board(&p)).map_err(|e| format!("{out}: {e}"))?;
    println!("wrote {out}");
    Ok(true)
}

fn new_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["force", "accept-erc"])?;
    let arg = a.pos.first().ok_or("schematic file missing")?;
    // A project of the workspace by its name, or a schematic file.
    let sch = match workspace::find(arg).filter(|_| !Path::new(arg).is_file()) {
        Some(p) => p.schematic.ok_or_else(|| format!("the project {arg} has no schematic"))?,
        None => PathBuf::from(arg),
    };
    let out = match a.get("o") {
        Some(o) => PathBuf::from(o),
        None => {
            let out = sch.with_extension("kicad_pcb");
            workspace::guard(&out)?;
            out
        }
    };
    if out.exists() && !a.has("force") {
        return Err(format!("{} exists already: pass --force to replace it", out.display()));
    }
    // The schematic is checked before any work goes into its board.
    match pcbcraft::import::erc(&sch) {
        Ok(erc) => {
            print_erc(&erc, 10);
            if !erc.errors.is_empty() && !a.has("accept-erc") {
                return Err(format!(
                    "the schematic has {} electrical rule error(s). Fix them in KiCad (a pin meant to stay open takes a no-connect flag), or pass --accept-erc to make the board all the same",
                    erc.errors.len()
                ));
            }
        }
        Err(e) => println!("erc        not run: {e}"),
    }
    let layers = a.num("layers")?.unwrap_or(2.0) as usize;
    let rep = pcbcraft::import::import(&sch, &out, layers)?;
    println!("new        {} parts, {} nets, {} copper layers", rep.parts, rep.nets, layers.max(2));
    for (r, f) in &rep.missing {
        println!("  missing    {r}: footprint {f} not found in the libraries");
    }
    for r in &rep.unassigned {
        println!("  no footprint  {r}: assign one in the schematic");
    }
    let (b, mut doc) = kicad::load(&out)?;
    if let Some(m) = maker_of(&a)? {
        match m.stackup(b.layers.len()) {
            Some(st) => {
                pcbcraft::maker::set_stackup(&mut doc, &st)?;
                kicad::save(&b, &doc, &out, &kicad::SaveOptions::default())?;
                println!("stackup    {} {} ({:.2} mm)", m.name, st.name, st.thickness());
            }
            None => println!("  fab        {} has no standard build-up for {} layers in its profile", m.name, b.layers.len()),
        }
    }
    println!("wrote {}", out.display());
    if let Some(old) = a.get("like") {
        make_like(&out, Path::new(old), &out)?;
    }
    let (b, _) = kicad::load(&out)?;
    print_info(&b);
    print_maker(&b, &a)?;
    Ok(rep.missing.is_empty() && rep.unassigned.is_empty())
}

/// What the board asks of a box, or a drawn box held against the board.
fn enclosure_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::enclosure as enc;
    let a = Args::parse(argv, &["all", "json"])?;
    let path = a.board()?;
    let (b, doc) = kicad::load(&path)?;
    let f = enc::facts(&b, enc::board_thickness(&doc), path.parent().unwrap_or(Path::new(".")));
    let at = |p: [f64; 3]| format!("{:.1}, {:.1}, {:.1}", p[0], p[1], p[2]);
    let guessed = |name: &str| f.parts.iter().any(|p| p.refdes == name && p.from == enc::HeightFrom::Guess);

    if a.pos.len() > 1 {
        let process = match a.get("process") {
            None => None,
            Some(name) => {
                let all = enc::processes();
                let names = all.iter().map(|p| p.name.clone()).collect::<Vec<_>>().join(", ");
                Some(all.into_iter().find(|p| p.name == name).ok_or_else(|| format!("--process: '{name}' is none of {names}"))?)
            }
        };
        let meshes = a.pos[1..].iter().map(|file| enc::read_stl(Path::new(file))).collect::<Result<Vec<_>, _>>()?;
        let c = enc::check(&f, &meshes);
        let mut ok = !c.clashes.iter().any(|k| k.certain);
        let mut solids = Vec::new();
        for enc::Printed { name, solid: s, thin: enc::Thin { wall: thin, ridge } } in &c.solids {
            let whole = s.open_edges == 0 && s.shells.len() == 1 && s.volume() > 0.0;
            let wont = process.as_ref().map(|p| enc::against(p, s, thin.map(|t| t.0))).unwrap_or_default();
            ok &= whole && wont.is_empty();
            let size = s.size();
            if a.has("json") {
                solids.push(Json::obj(vec![
                    ("file", name.as_str().into()),
                    ("closed", (s.open_edges == 0).into()),
                    ("open_edges", s.open_edges.into()),
                    ("pieces", s.shells.len().into()),
                    ("volume_cm3", ((s.volume() / 10.0).round() / 100.0).into()),
                    ("size", Json::Arr(size.iter().map(|v| ((v * 100.0).round() / 100.0).into()).collect())),
                    ("triangles", s.triangles.into()),
                    ("thinnest", thin.map(|t| Json::obj(vec![("mm", ((t.0 * 100.0).round() / 100.0).into()), ("at", Json::Arr(t.1.iter().map(|v| ((v * 10.0).round() / 10.0).into()).collect()))])).unwrap_or(Json::Null)),
                    ("ridge", ridge.map(|t| Json::obj(vec![("mm", ((t.0 * 100.0).round() / 100.0).into()), ("high", ((t.1 * 10.0).round() / 10.0).into()), ("at", Json::Arr(t.2.iter().map(|v| ((v * 10.0).round() / 10.0).into()).collect()))])).unwrap_or(Json::Null)),
                    ("process", Json::Arr(wont.iter().map(|w| w.as_str().into()).collect())),
                ]));
                continue;
            }
            println!("{name}");
            println!("  solid    {}, {:.1} cm3, {:.1} x {:.1} x {:.1} mm, {} triangles", if whole { "closed, in one piece" } else { "NOT A SOLID TO PRINT" }, s.volume() / 1000.0, size[0], size[1], size[2], s.triangles);
            if s.open_edges > 0 {
                println!("  open     {} edges where the surface does not close", s.open_edges);
            }
            if s.shells.len() > 1 {
                println!("  pieces   {} separate pieces in one file ({}): a file is one part", s.shells.len(), s.shells.iter().take(6).map(|v| format!("{:.2} cm3", v / 1000.0)).collect::<Vec<_>>().join(", "));
            }
            if s.volume() <= 0.0 {
                println!("  inside out: the triangles face inwards");
            }
            if let Some((t, p)) = thin {
                println!("  thinnest {t:.2} mm at {} (from the middle of a face straight through, over a sample of the faces)", at(*p));
            }
            if let Some((t, high, p)) = ridge.filter(|r| thin.is_none_or(|w| r.0 < w.0)) {
                println!("  ridge    {t:.2} mm wide and {high:.1} mm high at {}: what engraved letters or the like leave standing, not a wall and not held against the process; too thin to print, it is left out", at(p));
            }
            for w in &wont {
                println!("  process  {w}");
            }
        }
        let way = |w: &enc::Way| match w.wall {
            None => "open".to_string(),
            Some((first, thick)) => format!("behind {thick:.1} mm of material that begins {first:.1} mm from it"),
        };
        if a.has("json") {
            let room = |r: &Option<(f64, String)>| r.as_ref().map(|r| Json::obj(vec![("mm", ((r.0 * 100.0).round() / 100.0).into()), ("at", r.1.as_str().into())])).unwrap_or(Json::Null);
            let j = Json::obj(vec![
                ("ok", ok.into()),
                ("solids", Json::Arr(solids)),
                ("clashes", Json::Arr(c.clashes.iter().map(|k| Json::obj(vec![("what", k.what.as_str().into()), ("file", k.mesh.as_str().into()), ("at", Json::Arr(k.at.iter().map(|v| ((v * 10.0).round() / 10.0).into()).collect())), ("certain", k.certain.into())])).collect())),
                ("room", Json::obj(vec![("over", room(&c.over)), ("under", room(&c.under)), ("beside", c.beside.map(|v| ((v * 100.0).round() / 100.0).into()).unwrap_or(Json::Null))])),
                ("ways", Json::Arr(c.ways.iter().map(|w| Json::obj(vec![("ref", w.refdes.as_str().into()), ("kind", w.kind.into()), ("towards", w.towards.into()), ("open", w.wall.is_none().into()), ("material", w.wall.map(|v| ((v.1 * 100.0).round() / 100.0).into()).unwrap_or(Json::Null)), ("begins", w.wall.map(|v| ((v.0 * 100.0).round() / 100.0).into()).unwrap_or(Json::Null))])).collect())),
            ]);
            println!("{}", j.pretty());
            return Ok(ok);
        }
        if c.clashes.is_empty() {
            println!("fit        the board and its parts go in: nothing of the box is where they are");
        }
        for k in c.clashes.iter().filter(|k| k.certain) {
            println!("CLASH      {} is where {} is, at {}", k.mesh, k.what, at(k.at));
        }
        for k in c.clashes.iter().filter(|k| !k.certain) {
            println!("near       {} is inside the courtyard of {}, at {}: the part has no 3D model, so its body is{}", k.mesh, k.what, at(k.at), if guessed(&k.what) { " not known, nor its height" } else { " not known" });
        }
        let room = |r: &Option<(f64, String)>| r.as_ref().map(|r| format!("{:.1} mm ({})", r.0, r.1)).unwrap_or_else(|| "open".into());
        println!("room       over the front {}, under the back {}, beside the board {}", room(&c.over), room(&c.under), c.beside.map(|v| format!("{v:.1} mm")).unwrap_or_else(|| "open".into()));
        for w in &c.ways {
            println!("way        {:<6} {:<9} {:<5} {}", w.refdes, w.kind, w.towards, way(w));
        }
        return Ok(ok);
    }

    if a.has("json") {
        let mut j = f.to_json();
        j.set("name", path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default().into());
        println!("{}", j.pretty());
        return Ok(true);
    }
    let shape = match (f.closed, f.corner_radius) {
        (false, _) => "no closed outline is drawn: the box around what is on the board".to_string(),
        (true, Some(0.0)) => "a rectangle".to_string(),
        (true, Some(r)) => format!("a rectangle with corners rounded {r:.2} mm"),
        (true, None) => format!("an outline of {} points (--json has them)", f.outline.len()),
    };
    println!("board      {:.2} x {:.2} mm, {:.2} mm thick, {shape}", f.size.0, f.size.1, f.thickness);
    if !f.cutouts.is_empty() {
        println!("           {} cut-outs inside the outline (--json has them)", f.cutouts.len());
    }
    println!("frame      x to the right, y away from you, z up, in mm. 0,0,0 is the near left corner of the");
    println!("           board at its bottom face (KiCad {:.3}, {:.3}); the front side is up, from z = {:.2}", f.origin.x, f.origin.y, f.thickness);
    let mounting: Vec<&enc::Hole> = f.holes.iter().filter(|h| h.mounting).collect();
    if mounting.is_empty() {
        println!("holes      none for mounting");
    }
    for (i, h) in mounting.iter().enumerate() {
        println!("{:<10} {:<5} {:.2} mm{} at {:.2}, {:.2}", if i == 0 { "holes" } else { "" }, h.refdes, h.drill, if h.plated { " plated" } else { "" }, h.at.x, h.at.y);
    }
    let mark = |p: &enc::PartFact| if p.from == enc::HeightFrom::Guess { " ~" } else { "" };
    let tall = |back: bool| f.tallest(back).map(|p| format!("{:.2} mm ({}{})", p.height, p.refdes, mark(p))).unwrap_or_else(|| "nothing".into());
    println!("tallest    on the front {}, on the back {}", tall(false), tall(true));
    if f.pins_through {
        println!("           pins of parts on the front come through the board: they stand out of the back");
    }
    let count = |from: enc::HeightFrom| f.parts.iter().filter(|p| p.from == from && p.height > 0.0).count();
    println!("heights    {} from 3D models, {} from a Height field, {} guessed from the kind of part (~)", count(enc::HeightFrom::Model), count(enc::HeightFrom::Field), count(enc::HeightFrom::Guess));
    let shown: Vec<&enc::PartFact> = f.parts.iter().filter(|p| a.has("all") || f.notable(p)).collect();
    println!("{}", if a.has("all") { "parts" } else { "parts a box has to know one by one (--all for every part)" });
    println!("  {:<7}{:<10}{:<6}{:<6}{:>6}  {:<15}{:<15}{:<13}", "ref", "kind", "side", "faces", "edge", "x", "y", "z");
    for p in shown {
        let mut b = pcbcraft::geom::Aabb::empty();
        for c in p.corners {
            b.add(c);
        }
        let near = p.reach > -enc::NEAR;
        println!(
            "  {:<7}{:<10}{:<6}{:<6}{:>6}  {:<15}{:<15}{:<13}{}  {}",
            p.refdes,
            p.kind,
            if p.back { "back" } else { "front" },
            if near && !p.upright { p.faces() } else if p.upright { "up" } else { "" },
            if near { format!("{:+.1}", p.reach) } else { String::new() },
            format!("{:.1}..{:.1}", b.lo.x, b.hi.x),
            format!("{:.1}..{:.1}", b.lo.y, b.hi.y),
            format!("{:.1}..{:.1}", p.z.0 + 0.0, p.z.1 + 0.0),
            mark(p),
            if p.value.is_empty() { p.footprint.rsplit(':').next().unwrap_or("") } else { p.value.as_str() },
        );
    }
    println!("edge: how far the part's body hangs over the board's edge (+) or stays inside it (-), for parts within {:.0} mm of it", enc::NEAR);
    Ok(true)
}

fn proof_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let path = a.board()?;
    let (b, _) = kicad::load(&path)?;
    let paper = a.get("paper").unwrap_or("a4");
    let paper = pcbcraft::proof::Paper::parse(paper).ok_or_else(|| format!("--paper {paper}: say a4 or a3"))?;
    let (name, rev) = (pcbcraft::marks::name_of(&b, &path), pcbcraft::release::standing(&b, &path).0);
    let (file, made) = match a.get("o") {
        // A file named outright: written there and nowhere else.
        Some(o) => {
            let made = pcbcraft::proof::proof(&b, paper, &format!("{name} {rev}"), &pcbcraft::release::today(), &drc::check(&b).airwires)?;
            std::fs::write(o, &made.pdf).map_err(|e| format!("{o}: {e}"))?;
            (PathBuf::from(o), made)
        }
        None => {
            workspace::guard(&path)?;
            pcbcraft::release::write_proof(&b, &name, &rev, paper, &workspace::fab_dir(&path))?
        }
    };
    println!("proof      {name} {rev} at 1:1: {} panels on {} page(s) of {}, {}", made.panels.len(), made.pages, paper.name().to_uppercase(), if made.landscape { "lying" } else { "standing" });
    println!("  panels     {}", made.panels.join("; "));
    println!("  print      at 100 %, not fitted to the page, and measure the ruler at the top");
    println!("wrote {}", file.display());
    Ok(true)
}

/// The report of the board for whoever reviews it, from the project's notes and the board itself.
fn report_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::board_report::{self, Subject};
    let a = Args::parse(argv, &["json", "text"])?;
    let path = a.board()?;
    let (b, _) = kicad::load(&path)?;
    let name = pcbcraft::marks::name_of(&b, &path);
    let (rev, released) = pcbcraft::release::standing(&b, &path);
    let date = pcbcraft::release::today();
    let fab_dir = workspace::fab_dir(&path);
    let sub = Subject { name: &name, rev: &rev, released, date: &date, fab_dir: &fab_dir, fab: None };
    // The words alone, to read: nothing is written.
    if a.has("text") {
        print!("{}", board_report::report(&b, &path, &sub)?.text);
        return Ok(true);
    }
    let (file, made) = match a.get("o") {
        // A file named outright: written there and nowhere else.
        Some(o) => {
            let made = board_report::report(&b, &path, &sub)?;
            std::fs::write(o, &made.pdf).map_err(|e| format!("{o}: {e}"))?;
            (PathBuf::from(o), made)
        }
        None => {
            workspace::guard(&path)?;
            board_report::write(&b, &path, &sub)?
        }
    };
    if a.has("json") {
        println!(
            "{}",
            Json::obj(vec![
                ("file", file.to_string_lossy().to_string().into()),
                ("name", name.as_str().into()),
                ("rev", rev.as_str().into()),
                ("released", released.into()),
                ("pages", made.pages.into()),
                ("told", Json::obj(made.told.iter().map(|(k, n)| (*k, (*n).into())).collect())),
                ("missing", Json::Arr(made.missing.iter().map(|(what, kind)| Json::obj(vec![("what", (*what).into()), ("kind", (*kind).into())])).collect())),
            ])
            .pretty()
        );
        return Ok(true);
    }
    println!("report     {name} {rev}: {}", made.line());
    for (what, kind) in &made.missing {
        println!("  missing    {what}: pcbcraft notes BOARD --add TEXT --kind {kind}");
    }
    println!("wrote {}", file.display());
    Ok(true)
}

fn review_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::review::{self, Options};
    let a = Args::parse(argv, &["json", "no-checklist", "no-models", "rc"])?;
    let path = a.board()?;
    let days = match a.get("days") {
        Some(d) => Some(d.parse::<f64>().map_err(|_| format!("--days {d}: a number of days"))?),
        None => None,
    };
    let out = match a.get("o") {
        Some(o) => PathBuf::from(o),
        None => {
            workspace::guard(&path)?;
            workspace::fab_dir(&path).join("review")
        }
    };
    let opt = Options {
        send: a.get("send").map(String::from),
        challenge: a.get("challenge").map(String::from),
        widget: a.get("widget").map(String::from),
        questions: a.get("questions").map(PathBuf::from),
        no_checklist: a.has("no-checklist"),
        no_models: a.has("no-models"),
        by: a.get("by").map(String::from),
        page: a.get("page").map(PathBuf::from),
        rc: a.has("rc"),
        days,
        variant: a.get("variant").map(String::from),
    };
    let made = review::make(&path, &out, &opt)?;
    if a.has("json") {
        println!(
            "{}",
            Json::obj(vec![
                ("dir", made.dir.to_string_lossy().to_string().into()),
                ("id", made.id.as_str().into()),
                ("files", made.files.into()),
                ("bytes", (made.bytes as f64).into()),
                ("questions", made.questions.into()),
                ("models", made.models.into()),
                ("sheets", made.sheets.into()),
                ("warnings", Json::Arr(made.warnings.iter().map(|w| w.as_str().into()).collect())),
                ("candidate", made.candidate.as_ref().map(|c| Json::obj(vec![("tag", c.tag.as_str().into()), ("commit", c.commit.as_str().into()), ("new", c.new.into()), ("branch", c.branch.as_str().into())])).unwrap_or(Json::Null)),
                ("deadline", made.deadline.clone().map(Json::from).unwrap_or(Json::Null)),
                (
                    "reviewers",
                    Json::Arr(
                        made.keys
                            .iter()
                            .map(|(r, k)| {
                                let mut j = r.to_json();
                                j.set("key", k.as_str().into());
                                j.set("link", format!("#k={k}").into());
                                j
                            })
                            .collect(),
                    ),
                ),
            ])
            .pretty()
        );
        return Ok(made.warnings.is_empty());
    }
    println!("review     {}: {} file(s) to take, {} question(s), {} sheet(s), {} 3D model(s), {:.1} MB in all", made.dir.display(), made.files, made.questions, made.sheets, made.models, made.bytes as f64 / 1e6);
    if let Some(c) = &made.candidate {
        let short = &c.commit[..c.commit.len().min(10)];
        if c.new {
            println!("  candidate {} tagged on {} ({short}): the boards of the review say {} in print", c.tag, if c.branch.is_empty() { "the project" } else { &c.branch }, c.tag);
        } else {
            println!("  candidate {} again ({short}): the board has not changed since it was tagged", c.tag);
        }
    }
    if let Some(d) = &made.deadline {
        println!("  open     for answers until {d} (UTC); the page says so and takes none after");
    }
    for (r, k) in &made.keys {
        println!("  reviewer {}{}: ADDRESS#k={k}", r.name, if r.required { " (required)" } else { "" });
    }
    if !made.keys.is_empty() {
        println!("           each their own link: the review's address and the key after it. The key is not kept anywhere else: send the links now");
    }
    for w in &made.warnings {
        println!("  warning  {w}");
    }
    println!("  serve    the folder as it is from any web server; the page is index.html. Its address is the review: give it to those who should see the board");
    if opt.send.is_none() {
        println!("  answers  no --send address: the reviewer saves the answers as a file and sends it to you");
    }
    println!("  look     python3 -m http.server -d {} 8000, then http://localhost:8000/", made.dir.display());
    Ok(made.warnings.is_empty())
}

fn cuts_json(cuts: &[pcbcraft::variant::Cut]) -> Json {
    Json::Arr(
        cuts.iter()
            .map(|c| Json::obj(vec![("variant", c.variant.as_str().into()), ("part", c.part.as_str().into()), ("net", c.net.as_str().into()), ("left", c.left.clone().map(Json::from).unwrap_or(Json::Null)), ("text", c.say().into())]))
            .collect(),
    )
}

/// References as asked: R1,R2 and ranges TP1-TP9.
fn refs_asked(spec: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for item in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let split = |r: &str| {
            let k = r.find(|c: char| c.is_ascii_digit()).unwrap_or(r.len());
            (r[..k].to_string(), r[k..].parse::<u32>().ok())
        };
        match item.split_once('-') {
            Some((a, b)) => {
                let (pa, na) = split(a);
                let (pb, nb) = split(b);
                let pb = if pb.is_empty() { pa.clone() } else { pb };
                match (na, nb) {
                    (Some(x), Some(y)) if pa == pb && x <= y && y - x < 1000 => out.extend((x..=y).map(|n| format!("{pa}{n}"))),
                    _ => return Err(format!("'{item}' is no range of references: as in TP1-TP9")),
                }
            }
            None => out.push(item.to_string()),
        }
    }
    Ok(out)
}

fn variant_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::variant::{self, Change};
    let a = Args::parse(argv, &["json", "add", "remove", "dnp", "fit"])?;
    let path = a.board()?;
    let (mut b, mut doc) = kicad::load(&path)?;
    let name = a.pos.get(1).cloned();
    let mut wrote: Option<String> = None;
    let mut gone: Vec<String> = Vec::new();
    let mut own: Vec<String> = Vec::new();
    if let Some(n) = &name {
        if a.has("add") {
            let made = variant::add(&mut b, &mut doc, n, a.get("from"))?;
            wrote = Some(format!("variant {made} added{}", a.get("from").map(|f| format!(", as {f}")).unwrap_or_default()));
        } else if a.has("remove") {
            let old = variant::remove(&mut b, &mut doc, n)?;
            gone.push(old.clone());
            wrote = Some(format!("variant {old} taken away"));
        } else if let Some(new) = a.get("rename") {
            let (old, new) = variant::rename(&mut b, &mut doc, n, new)?;
            gone.push(old.clone());
            wrote = Some(format!("variant {old} is {new} now"));
        }
        if let Some(spec) = a.get("set") {
            if a.has("dnp") && a.has("fit") {
                return Err("--dnp or --fit, not both".into());
            }
            let mut fields: Vec<(String, String)> = Vec::new();
            if let Some(v) = a.get("value") {
                fields.push(("Value".into(), v.to_string()));
            }
            for f in a.all("field") {
                let (k, v) = f.split_once('=').ok_or_else(|| format!("--field {f}: NAME=VALUE"))?;
                fields.push((k.trim().to_string(), v.trim().to_string()));
            }
            // Fitted or not, and the value and fields: what KiCad 10 keeps of a variant in both files.
            let change = Change { dnp: if a.has("dnp") { Some(true) } else if a.has("fit") { Some(false) } else { None }, fields, ..Default::default() };
            if change.dnp.is_none() && change.fields.is_empty() {
                return Err("--set REFS with what changes: --dnp, --fit, --value V, --field NAME=VALUE".into());
            }
            let done = variant::set(&mut b, &mut doc, n, &refs_asked(spec)?, &change)?;
            let in_v = variant::find(&b, n)?;
            if in_v.is_empty() {
                own = done.clone();
            }
            wrote = Some(format!("{}{} part(s) changed in {}", wrote.map(|w| format!("{w}; ")).unwrap_or_default(), done.len(), if in_v.is_empty() { "the default" } else { &in_v }));
        }
    }
    if let Some(w) = &wrote {
        workspace::guard(&path)?;
        keep_original(&path, &path)?;
        kicad::save(&b, &doc, &path, &kicad::SaveOptions::default())?;
        let sch = variant::to_schematic_with(&b, &path, &gone, &own)?;
        println!("variant    {w}; wrote {}{}", path.display(), sch.iter().map(|f| format!(", {}", f.display())).collect::<String>());
        if variant::before_kicad10(&path.with_extension("kicad_sch")) || variant::before_kicad10(&path) {
            println!("  note     the files were written by KiCad 9 or older: with design variants in them, only KiCad 10 opens them");
        }
        let (nb, _) = kicad::load(&path)?;
        save_point(&path, "variant", w, Json::Null, project::characterize(&nb, &drc::check(&nb)))?;
        b = nb;
    }
    let names = variant::all(&b);
    if a.has("json") {
        let one = |n: &str| {
            let fitted = variant::apply(&b, n).unwrap_or_else(|_| b.clone());
            Json::obj(vec![
                ("name", n.into()),
                ("fitted", fitted.parts.iter().filter(|p| pcbcraft::fab::fitted(p)).count().into()),
                ("differences", Json::Arr(variant::differences(&b, n).into_iter().map(|(r, w)| Json::obj(vec![("ref", r.into()), ("what", w.into())])).collect())),
            ])
        };
        // Part by part, fitted or not in each (the default by its name ""), and the values a variant
        // gives it: the table a tool shows to tick.
        let fitted: Vec<(String, pcbcraft::board::Board)> = std::iter::once(String::new()).chain(names.iter().cloned()).filter_map(|n| variant::apply(&b, &n).ok().map(|f| (n, f))).collect();
        let mut parts: Vec<&pcbcraft::board::Part> = b.parts.iter().filter(|p| !p.pads.is_empty() && !p.has_attr("board_only")).collect();
        parts.sort_by_key(|p| pcbcraft::fab::ref_key(&p.refdes));
        let rows: Vec<Json> = parts
            .iter()
            .map(|p| {
                let mut fit = Json::obj(vec![]);
                let mut values = Json::obj(vec![]);
                for (n, f) in &fitted {
                    if let Some(q) = f.parts.iter().find(|q| q.refdes == p.refdes) {
                        fit.set(n, pcbcraft::fab::fitted(q).into());
                        if q.value != p.value {
                            values.set(n, q.value.as_str().into());
                        }
                    }
                }
                Json::obj(vec![("ref", p.refdes.as_str().into()), ("value", p.value.as_str().into()), ("footprint", p.footprint.rsplit(':').next().unwrap_or("").into()), ("fitted", fit), ("values", values)])
            })
            .collect();
        println!(
            "{}",
            Json::obj(vec![
                ("variants", Json::Arr(std::iter::once(String::new()).chain(names.iter().cloned()).map(|n| one(&n)).collect())),
                ("parts", Json::Arr(rows)),
                ("cuts", cuts_json(&variant::cuts(&b))),
            ])
            .pretty()
        );
        return Ok(true);
    }
    if wrote.is_some() && name.is_some() {
        if let Ok(n) = variant::find(&b, name.as_deref().unwrap_or("")) {
            if !n.is_empty() {
                for (r, what) in variant::differences(&b, &n) {
                    println!("  {r:<8} {what}");
                }
            }
        }
        return Ok(true);
    }
    let fitted = |n: &str| variant::apply(&b, n).map(|f| f.parts.iter().filter(|p| pcbcraft::fab::fitted(p)).count()).unwrap_or(0);
    println!("variants   {} besides the default (KiCad's design variants, in the board and its schematic)", names.len());
    println!("  default  {} part(s) fitted: the board as it is", fitted(""));
    for n in &names {
        let d = variant::differences(&b, n);
        println!("  {n:<8} {} part(s) fitted, {} difference(s) from the default", fitted(n), d.len());
        for (r, what) in d.iter().take(if name.is_some() { usize::MAX } else { 12 }) {
            println!("    {r:<8} {what}");
        }
        if name.is_none() && d.len() > 12 {
            println!("    … {} more: pcbcraft variant BOARD {n}", d.len() - 12);
        }
    }
    for c in variant::cuts(&b) {
        println!("  warning  {}", c.say());
    }
    Ok(true)
}

fn reviewers_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::reviewers::{self, Reviewer};
    let a = Args::parse(argv, &["json", "required"])?;
    let path = a.board()?;
    let (list, wrote) = if let Some(name) = a.get("add") {
        let areas = a.all("area").iter().flat_map(|s| s.split(',')).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        let (l, f) = reviewers::add(&path, Reviewer { name: name.trim().to_string(), required: a.has("required"), areas })?;
        (l, Some(f))
    } else if let Some(name) = a.get("remove") {
        let (l, f) = reviewers::remove(&path, name)?;
        (l, Some(f))
    } else {
        (reviewers::read(&path)?, None)
    };
    if a.has("json") {
        println!("{}", Json::obj(vec![("file", reviewers::file_of(&path).to_string_lossy().to_string().into()), ("reviewers", Json::Arr(list.iter().map(Reviewer::to_json).collect()))]).pretty());
        return Ok(true);
    }
    if list.is_empty() {
        println!("reviewers  none named: a review is open to whoever has its address, each writes their name (pcbcraft reviewers BOARD --add NAME)");
    } else {
        println!("reviewers  {} named{}", list.len(), wrote.map(|f| format!(", kept in {}", f.display())).unwrap_or_default());
        for r in &list {
            println!("  {}{}{}", r.name, if r.required { "  required" } else { "" }, if r.areas.is_empty() { String::new() } else { format!("  {}", r.areas.join(", ")) });
        }
    }
    Ok(true)
}

fn code_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let text = a.pos.first().ok_or("text missing")?;
    let kind = match a.get("kind") {
        None => pcbcraft::code2d::Kind::Qr,
        Some(k) => pcbcraft::code2d::Kind::parse(k).ok_or_else(|| format!("--kind {k}: say qr or dm"))?,
    };
    let c = pcbcraft::code2d::encode(kind, text)?;
    // Dark squares as #, with the light band the symbol needs around it.
    let side = c.size + 2 * c.quiet;
    for y in 0..side {
        let row: String = (0..side).map(|x| if x >= c.quiet && y >= c.quiet && x < c.quiet + c.size && y < c.quiet + c.size && c.at(x - c.quiet, y - c.quiet) { "##" } else { "  " }).collect();
        println!("{}", row.trim_end());
    }
    println!("{} of {} squares a side for '{text}'", if kind == pcbcraft::code2d::Kind::Qr { "QR code" } else { "Data Matrix" }, c.size);
    Ok(true)
}

fn fill_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let path = a.board()?;
    let out = a.out(&path)?;
    prepare_to_write(&path, &out)?;
    // Zones that overlap on a layer get priorities of their own first, as KiCad 10 asks.
    let (b0, mut doc0) = kicad::load(&path)?;
    let shared = kicad::distinct_zone_priorities(&mut doc0.root);
    let from = if shared > 0 {
        kicad::save(&b0, &doc0, &out, &kicad::SaveOptions::default())?;
        println!("zones      {shared} pair(s) of zones overlapped with one priority: every zone has a priority of its own now, in the order they had");
        out.clone()
    } else {
        path.clone()
    };
    pcbcraft::fab::fill_zones(&from, &out)?;
    // KiCad leaves the state of its windows beside what it saves.
    let _ = std::fs::remove_file(out.with_extension("kicad_prl"));
    let (b, _) = kicad::load(&out)?;
    let pieces: usize = b.zones.iter().map(|z| z.fills.len()).sum();
    println!("fill       {} zones poured by KiCad, {pieces} pieces of copper", b.zones.len());
    let rep = drc::check_poured(&b);
    print_check(&b, &rep);
    println!("wrote {}", out.display());
    record(&a, &out, &b, &rep, "fill", "zones poured", Json::Null)?;
    Ok(true)
}

fn fab_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let path = a.board()?;
    let dir = match a.get("o") {
        Some(o) => PathBuf::from(o),
        None => {
            workspace::guard(&path)?;
            workspace::fab_dir(&path)
        }
    };
    let (b, _) = kicad::load(&path)?;
    let chk = drc::check_poured(&b);
    print_check(&b, &chk);
    let behind = behind_schematic(&path, &b);
    // Design variants: each into a folder of its own, named after it; "all" is every one.
    let mut variants: Vec<String> = Vec::new();
    for v in a.all("variant") {
        if v.eq_ignore_ascii_case("all") {
            variants.push(String::new());
            variants.extend(pcbcraft::variant::all(&b));
        } else {
            variants.push(pcbcraft::variant::find(&b, &v)?);
        }
    }
    variants.dedup();
    for v in variants.iter().filter(|v| !v.is_empty()) {
        let vdir = dir.join(v);
        let (_, _, rep, _) = pcbcraft::release::fab_variant(&path, &vdir, v)?;
        let fitted = pcbcraft::variant::apply(&b, v)?;
        let n = fitted.parts.iter().filter(|p| pcbcraft::fab::fitted(p)).count();
        println!("variant    {v}: {n} part(s) fitted, files in {}", vdir.display());
        for (r, what) in pcbcraft::variant::differences(&b, v) {
            println!("  {r:<8} {what}");
        }
        print_zeros(&rep.zeros);
        for w in &rep.warnings {
            println!("  warning  {w}");
        }
    }
    if !variants.is_empty() && !variants.iter().any(|v| v.is_empty()) {
        return Ok(true);
    }
    let (rev, released, rep, marked) = pcbcraft::release::fab(&path, &dir)?;
    if !behind.is_empty() {
        println!("schematic  {} difference(s) between the schematic and the board, so these files are not what the schematic says (pcbcraft update {} shows them, --apply brings them over):", behind.len(), path.display());
        for l in &behind {
            println!("  {l}");
        }
    }
    if workspace::holds(&path) {
        if released {
            println!("revision   {rev}, as released");
        } else {
            println!("revision   not a release: these boards say {rev} (pcbcraft release makes the next revision of them)");
        }
        if marked.drawn.iter().any(|d| !d.4) || !marked.no_room.is_empty() {
            println!("mark       '{}' on the boards made, not in the board file", marked.text);
            print_mark_report(&marked);
        }
    }
    print_fab(&rep);
    print_access(&b, &path);
    // Blind and buried vias: a drill file for each pair of layers drilled, and the board is
    // ordered as HDI.
    if b.vias.iter().any(|v| !v.through(b.layers.len())) {
        println!("  drills     a drill file for each pair of layers drilled or burned (…-front-in1.drl and so on), beside the through holes");
        print_maker(&b, &a)?;
    }
    Ok(rep.warnings.is_empty())
}

/// The ways into the made board for a probe, and the advice about them (`access`).
fn print_access(b: &Board, path: &Path) {
    let way = pcbcraft::access::review_excusing(b, &pcbcraft::access::Settings::of_workspace(), &pcbcraft::access::excused(path));
    println!("probe      {}{}", way.summary(), if way.way_in() { "" } else { "; pcbcraft release refuses it without --no-probe \"why\"" });
    for n in &way.notes {
        println!("  probe    {n}");
    }
}

/// Marks for the assembly machine's camera: added, taken away, and what the board has.
fn fiducial_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::fiducial;
    let a = Args::parse(argv, &["remove", "json"])?;
    let path = a.board()?;
    let (mut b, mut doc) = kicad::load(&path)?;
    let out = a.out(&path)?;
    if a.has("remove") {
        let gone = fiducial::remove(&mut b, &mut doc);
        save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
        if !gone.is_empty() {
            let (nb, _) = kicad::load(&out)?;
            record(&a, &out, &nb, &drc::check(&nb), "fiducial", &format!("{} mark(s) taken away", gone.len()), Json::Null)?;
        }
        println!("fiducial   {} mark(s) made by pcbcraft taken away{}{}; wrote {}", gone.len(), if gone.is_empty() { "" } else { ": " }, gone.join(" "), out.display());
        return Ok(true);
    }
    let mut p = fiducial::Params::default();
    for (name, v) in [("dia", &mut p.dia), ("mask", &mut p.mask), ("clear", &mut p.clear), ("edge", &mut p.edge)] {
        if let Some(x) = a.num(name)? {
            *v = x;
        }
    }
    if let Some(n) = a.num("count")? {
        p.count = n as usize;
    }
    match a.get("side") {
        None => {}
        Some("front") => (p.front, p.back) = (Some(true), Some(false)),
        Some("back") => (p.front, p.back) = (Some(false), Some(true)),
        Some("both") => (p.front, p.back) = (Some(true), Some(true)),
        Some(s) => return Err(format!("--side: '{s}' is not front, back or both")),
    }
    if p.mask < p.dia || p.clear < p.mask {
        return Err(format!("the mask opening ({}) must be at least the copper ({}), and the bare area ({}) at least the opening", p.mask, p.dia, p.clear));
    }
    p.at = a.all("at").iter().map(|s| pcbcraft::copper::parse_pt(s)).collect::<Result<_, _>>()?;
    for s in a.all("rail") {
        let v: Vec<f64> = s.split(',').map(|x| x.trim().parse::<f64>()).collect::<Result<_, _>>().map_err(|_| format!("--rail: '{s}' is not X0,Y0,X1,Y1"))?;
        if v.len() != 4 {
            return Err(format!("--rail: '{s}' is not X0,Y0,X1,Y1"));
        }
        let (lo, hi) = (pcbcraft::geom::Pt::new(v[0].min(v[2]), v[1].min(v[3])), pcbcraft::geom::Pt::new(v[0].max(v[2]), v[1].max(v[3])));
        p.rails.push(pcbcraft::geom::Aabb { lo, hi });
    }
    let rep = fiducial::add(&b, &mut doc, &p);
    if !rep.added.is_empty() {
        save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
        // A restore point of its own: the marks are not left for the next command to save as
        // "edited by hand".
        let (nb, _) = kicad::load(&out)?;
        record(&a, &out, &nb, &drc::check(&nb), "fiducial", &format!("{} mark(s): {}", rep.added.len(), rep.added.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join(" ")), Json::Null)?;
    }
    if a.has("json") {
        let added = rep.added.iter().map(|(r, at, back)| Json::obj(vec![("ref", r.as_str().into()), ("x", at.x.into()), ("y", at.y.into()), ("side", fiducial::side_name(*back).into())])).collect();
        let short = rep.short.iter().map(|(back, n)| Json::obj(vec![("side", fiducial::side_name(*back).into()), ("missing", (*n as f64).into())])).collect();
        println!("{}", Json::obj(vec![("added", Json::Arr(added)), ("short", Json::Arr(short)), ("on_rails", rep.on_rails.into()), ("had_front", (rep.had[0] as f64).into()), ("had_back", (rep.had[1] as f64).into()), ("refill", Json::Arr(rep.refill.iter().map(|&n| b.net_name(n).into()).collect()))]).pretty());
        return Ok(rep.short.is_empty());
    }
    let where_ = if rep.on_rails { "on the panel's rails" } else { "on the board" };
    println!("fiducial   {} mark(s) added {where_}, copper {} mm in a mask opening of {} mm, {} mm kept bare", rep.added.len(), p.dia, p.mask, p.clear);
    for (r, at, back) in &rep.added {
        println!("  {:<6} {:<5} at ({:.2}, {:.2})", r, fiducial::side_name(*back), at.x, at.y);
    }
    for (back, had) in [(false, rep.had[0]), (true, rep.had[1])] {
        if had > 0 {
            println!("  had        {had} on the {} already", fiducial::side_name(back));
        }
    }
    for (back, n) in &rep.short {
        println!("  short      {n} on the {}: no bare spot {} mm across near a corner{}; --at X,Y puts one where told", fiducial::side_name(*back), p.clear, if rep.on_rails { " of the rails" } else { "" });
    }
    if !rep.refill.is_empty() {
        let names: Vec<&str> = rep.refill.iter().map(|&n| b.net_name(n)).collect();
        println!("  refill     the fill of {} reaches a mark: pcbcraft fill keeps it off", names.join(" "));
    }
    if !rep.added.is_empty() {
        println!("wrote {}", out.display());
    }
    Ok(rep.short.is_empty())
}

/// The copper of other nets that comes too near the pads of these parts is taken up (the rest
/// stays), what was taken up is named, and the board is written again. Returns the board as written.
fn take_up_near(out: &Path, refs: &[String]) -> Result<pcbcraft::board::Board, String> {
    let (mut nb, nd) = kicad::load(out)?;
    let parts: Vec<usize> = (0..nb.parts.len()).filter(|&i| refs.contains(&nb.parts[i].refdes)).collect();
    let (nt, nv, taken) = drc::take_up_near(&mut nb, &parts);
    if nt + nv > 0 {
        kicad::save(&nb, &nd, out, &kicad::SaveOptions::default())?;
        let names: Vec<&str> = taken.iter().map(|&n| nb.net_name(n)).collect();
        println!("taken up   {nt} track(s) and {nv} via(s) too near the new pads, of {}: route --link open lays them again", names.join(" "));
    }
    Ok(nb)
}
/// Test points turned over to one side, the side a bed of nails touches: each one on the other side
/// is turned (its pad and marks to the twin layers), its tracks on the side it left are taken up,
/// copper too near it on the new side as well, and the board says what to route again.
fn turn_points(a: &Args, path: &Path, mut b: pcbcraft::board::Board, mut doc: kicad::Doc, side: &str) -> Result<bool, String> {
    let back = match side {
        "back" | "bottom" => true,
        "front" | "top" => false,
        other => return Err(format!("--turn {other}: back or front")),
    };
    let turned: Vec<usize> = (0..b.parts.len()).filter(|&i| pcbcraft::jig::is_point(&b.parts[i]) && b.parts[i].back != back).collect();
    if turned.is_empty() {
        println!("testpoints all on the {} already", side);
        return Ok(true);
    }
    // The tracks that reached a turned pad on the side it leaves would end in nothing.
    let pads: Vec<_> = b.abs_pads().into_iter().filter(|ap| turned.contains(&ap.part)).collect();
    let before = b.tracks.len();
    b.tracks.retain(|t| !pads.iter().any(|ap| ap.net == t.net && ap.holds_end(t, 0.05)));
    let cut = before - b.tracks.len();
    for &i in &turned {
        if let Some(n) = doc.part_node_mut(i) {
            kicad::turn_over(n);
        }
    }
    let out = a.out(path)?;
    save_over(&b, &doc, path, &out, &kicad::SaveOptions::default())?;
    let refs: Vec<String> = turned.iter().map(|&i| b.parts[i].refdes.clone()).collect();
    let nb = take_up_near(&out, &refs)?;
    println!("testpoints {} turned to the {side}: {}", refs.len(), refs.join(", "));
    if cut > 0 {
        println!("taken up   {cut} track(s) that reached them on the other side: route --link open lays them again, fill pours the zones again");
    }
    let open = drc::check(&nb).missing_links();
    if open > 0 {
        println!("open       {open} links to route again");
    }
    if !a.has("o") {
        save_point(&out, "testpoints", "turned", Json::obj(vec![("side", side.into()), ("turned", Json::Arr(refs.iter().map(|r| r.as_str().into()).collect()))]), project::characterize(&nb, &drc::check(&nb)))?;
    }
    Ok(true)
}

fn testpoints_cmd(argv: &[String]) -> Result<bool, String> {
    let mut argv = argv.to_vec();
    // --guides alone means three.
    if let Some(i) = argv.iter().position(|s| s == "--guides") {
        if argv.get(i + 1).is_none_or(|n| n.parse::<usize>().is_err()) {
            argv.insert(i + 1, "3".into());
        }
    }
    let a = Args::parse(&argv, &["all", "front"])?;
    let path = a.board()?;
    let (b, mut doc) = kicad::load(&path)?;
    if let Some(side) = a.get("turn") {
        return turn_points(&a, &path, b, doc, side);
    }
    let mut p = pcbcraft::testpoints::TestPointParams { all: a.has("all"), back: !a.has("front"), nets: net_list(&b, &a.all("net"))?, ..Default::default() };
    if let Some(v) = a.num("size")? {
        p.size = v;
    }
    if let Some(v) = a.num("pitch")? {
        p.pitch = v;
    }
    // The holes first: they must be near the corners, and the points find room around them.
    let pin = a.num("pin")?.unwrap_or(1.6);
    // Under a guide hole the fixture has the pin's nut: no probe can stand there.
    let mut fixture = pcbcraft::jig::JigParams { pin, ..Default::default() };
    if let Some(v) = a.num("pin-mount")? {
        fixture.pin_mount = v;
    }
    if let Some(v) = a.num("collar")? {
        fixture.collar = v;
    }
    let guides = match a.num("guides")? {
        Some(n) => pcbcraft::testpoints::add_guides(&b, &mut doc, n as usize, pin, fixture.collar),
        None => Vec::new(),
    };
    p.keep_clear = guides.iter().map(|g| (g.1, g.2.max(fixture.guide_room()))).collect();
    let rep = pcbcraft::testpoints::add(&b, &mut doc, &p);
    let out = a.out(&path)?;
    save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
    let nb = take_up_near(&out, &rep.added.iter().map(|x| x.0.clone()).collect::<Vec<_>>())?;
    println!("testpoints {} added on the {}, {} nets had no free spot", rep.added.len(), if p.back { "back" } else { "front" }, rep.no_room.len());
    for (r, net, at) in rep.added.iter().take(12) {
        println!("  {:<6} {} at ({:.1}, {:.1})", r, b.net_name(*net), at.x, at.y);
    }
    if rep.added.len() > 12 {
        println!("  … {} more", rep.added.len() - 12);
    }
    for (tp, shunt, net, d) in &rep.far {
        println!(
            "  note       {tp} for the shunt {shunt} on {} is {d:.1} mm from its pad, further than the {} mm that measure at the shunt itself: no nearer spot was free. Turned or moved, the shunt may have room by both ends (pcbcraft room BOARD {shunt} --rot any, pcbcraft move), then testpoints again",
            b.net_name(*net),
            pcbcraft::testpoints::KELVIN
        );
    }
    if a.has("guides") {
        println!("guides     {} holes made for pins of {pin} mm", guides.len());
        for (r, at, _) in &guides {
            println!("  {:<6} at ({:.1}, {:.1})", r, at.x, at.y);
        }
    }
    let open = drc::check(&nb).missing_links();
    println!("wrote {}{}", out.display(), if open > 0 { format!(" ({open} link(s) open, the new points' among them: route --link open)") } else { String::new() });
    if !a.has("o") && (!rep.added.is_empty() || !guides.is_empty()) {
        let (nb, _) = kicad::load(&out)?;
        save_point(&out, "testpoints", "", Json::obj(vec![("size", p.size.into()), ("back", p.back.into()), ("all", p.all.into())]), project::characterize(&nb, &drc::check(&nb)))?;
    }
    Ok(true)
}

/// A bed-of-nails fixture for a board, written as a board of its own with its pin map.
fn jig_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::jig;
    let a = Args::parse(argv, &["sockets", "no-headers", "json"])?;
    let path = a.board()?;
    let (b, _) = kicad::load(&path)?;
    // A tester on the fixture takes the nets where it needs them: no headers then.
    let mut p = jig::JigParams { sockets: a.has("sockets"), headers: !a.has("no-headers") && !a.has("tester"), ..Default::default() };
    if let Some(name) = a.get("probe") {
        p.probe = jig::probe_named(name).ok_or_else(|| format!("--probe: '{name}' is not one of {}", jig::PROBES.map(|q| q.name).join(", ")))?;
    }
    if let Some(v) = a.num("pin")? {
        p.pin = v;
    }
    if let Some(v) = a.num("pin-mount")? {
        p.pin_mount = v;
    }
    if let Some(v) = a.num("collar")? {
        p.collar = v;
    }
    if let Some(v) = a.num("margin")? {
        p.margin = v;
    }
    p.bridges = a.all("bridge");
    p.guides = a.get("guides").map(|g| g.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
    if !p.bridges.is_empty() && a.has("tester") {
        return Err("--bridge with --tester: the tester's schematic joins the boards' nets itself (a switch or a relay between the two parts named after their points)".into());
    }
    if a.has("module") || a.has("unit") || a.has("room") {
        let mut m = jig::Modules::default();
        match a.get("module") {
            None | Some("auto") => {}
            Some(v) => {
                let steps = v.split_once(['x', 'X']).and_then(|(w, d)| Some((w.parse::<usize>().ok()?, d.parse::<usize>().ok()?))).filter(|s| s.0 > 0 && s.1 > 0);
                m.fixed = Some(steps.ok_or_else(|| format!("--module: '{v}' is neither auto nor steps wide and deep, as in 6x4"))?);
            }
        }
        if let Some(v) = a.num("unit")? {
            m.unit = v;
        }
        if let Some(v) = a.num("room")? {
            m.room = v;
        }
        p.modules = Some(m);
    }
    let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    // A tester's board may be named as a project of the workspace.
    let tester = a.get("tester").map(|t| match workspace::find(t).and_then(|p| p.board) {
        Some(b) if !Path::new(t).is_file() => b,
        _ => PathBuf::from(t),
    });
    // The fixture is a project of its own in the workspace, NAME_jig, so that it is opened,
    // looked at and kept like any board. With a tester the fixture is the tester's own board,
    // seated. Elsewhere it goes only where -o says.
    let out = match (a.get("o"), &tester) {
        (Some(o), _) => PathBuf::from(o),
        (None, Some(t)) => workspace::guard(t).map(|_| t.clone())?,
        (None, None) => {
            workspace::guard(&path)?;
            workspace::root().join(format!("{name}_jig")).join("kicad").join(format!("{name}_jig.kicad_pcb"))
        }
    };
    // A tester brings its own parts: it gets a module with a strip for them unless told otherwise,
    // and a margin wide enough for lamps and a button at the front edge.
    if tester.is_some() && p.modules.is_none() {
        p.modules = Some(jig::Modules { room: 60.0, ..Default::default() });
    }
    // A module named for a tester keeps the strip too, unless --room says otherwise.
    if tester.is_some() && !a.has("room") {
        if let Some(m) = p.modules.as_mut() {
            m.room = 60.0;
        }
    }
    if tester.is_some() && !a.has("margin") {
        p.margin = 20.0;
    }
    let plan = jig::plan(&b, &p)?;
    let map = jig::pin_map(&b, &plan, &p, &name);
    if a.has("json") {
        println!("{}", map.pretty());
    } else {
        let mut nets: Vec<usize> = plan.points.iter().map(|t| t.net).collect();
        nets.sort_unstable();
        nets.dedup();
        println!("jig        {} probes ({}{}) on the {} of {name}, {} nets, {} guide pins", plan.points.len(), p.probe.name, if p.sockets { " in sockets" } else { "" }, if plan.back { "back" } else { "front" }, nets.len(), plan.guides.len());
        println!("  fixture    {:.1} x {:.1} mm, probe holes {:.2} mm in pads of {:.2} mm, nearest two points {:.2} mm apart", plan.outline.w(), plan.outline.h(), p.drill(), p.pad(), nearest(&plan));
        if let (Some((wide, deep)), Some(m), Some(r)) = (plan.module, &p.modules, plan.room) {
            println!("  module     {wide} x {deep} steps of {} mm (wide x deep), {:.1} mm free above the board", m.unit, r.h());
            if let Some((tw, td, free)) = plan.tighter {
                let (fw, fh) = m.size(tw, td);
                println!("  smaller    {tw} x {td} steps ({fw:.1} x {fh:.1} mm) holds it with {free:.1} mm free above the board: --module {tw}x{td} (not one of the standard sizes, which share frames and shelves)");
            }
        }
        for h in &plan.headers {
            println!("  {:<10} 2 x {} pins, {} nets", h.refdes, h.nets.len().div_ceil(2).max(2), h.nets.len());
        }
        for s in &plan.sections {
            println!("  board      {}: {} probes", s.prefix, plan.points.iter().filter(|t| t.section.as_deref() == Some(&s.prefix)).count());
        }
        for br in &plan.bridges {
            let pairs: Vec<String> = br.pairs.iter().map(|(x, y)| format!("{}={}", b.nets[*x], b.nets[*y])).collect();
            let common: Vec<String> = br.common.iter().map(|(x, y)| format!("{}={}", b.nets[*x], b.nets[*y])).collect();
            let grounds = if common.is_empty() { String::new() } else { format!("; joined outright: {}", common.join(", ")) };
            if br.pairs.is_empty() {
                println!("  {:<10} {}: grounds joined outright: {}", "bridge", br.spec, common.join(", "));
            } else {
                println!("  {:<10} DIP switch of {} for {}: {}{grounds}", br.refdes, br.pairs.len(), br.spec, pairs.join(", "));
            }
        }
        for sh in &plan.shunts {
            let ends: Vec<String> = sh.ends.iter().map(|(n, t)| format!("{} at {}", b.nets[*n], t.as_deref().unwrap_or("no point"))).collect();
            println!("  {:<10} {} {}: {}", "shunt", sh.refdes, sh.value, ends.join(", "));
        }
        for n in &plan.notes {
            println!("  note       {n}");
        }
    }
    if !plan.tight.is_empty() {
        for (x, y, d) in plan.tight.iter().take(12) {
            eprintln!("  {x} and {y} are {d:.2} mm apart");
        }
        let finer = jig::PROBES.iter().rev().find(|q| jig::JigParams { probe: **q, ..p.clone() }.reach() <= nearest(&plan) + 1e-6);
        return Err(format!(
            "{} pairs of test points are nearer than {} probes can stand ({:.2} mm{}){}",
            plan.tight.len(),
            p.probe.name,
            p.reach(),
            if p.sockets { " in sockets" } else { "" },
            match finer {
                Some(q) => format!(": --probe {} reaches them", q.name),
                None => ": move the points apart (pcbcraft testpoints --pitch)".into(),
            }
        ));
    }
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let text = match &tester {
        Some(t) => {
            let (mut tb, mut tdoc) = kicad::load(t)?;
            if tb.parts.iter().any(|q| q.refdes.starts_with("LOC") || q.value.starts_with("guide pin")) || tb.areas.iter().any(|a| a.0 == jig::UNDER_BOARD) {
                return Err(format!("{} is seated already: make the tester's board anew from its schematic (pcbcraft new) and seat that", t.display()));
            }
            let seated = jig::seat(&mut tb, &mut tdoc, &b, &plan, &p, &name)?;
            if !a.has("json") {
                println!("  tester     {seated} probes of {} seated and locked, {} parts left to place", t.display(), tb.parts.iter().filter(|q| !q.locked).count());
                for n in make_up_notes(&tb, &out) {
                    println!("  note       {n}");
                }
            }
            kicad::to_string(&tb, &tdoc, &kicad::SaveOptions { outline: Some(plan.outline.into()) })
        }
        None => jig::board_text(&b, &plan, &p, &name),
    };
    pcbcraft::changes::not_open(&out)?;
    std::fs::write(&out, text).map_err(|e| format!("{}: {e}", out.display()))?;
    let pins = out.with_extension("pins.json");
    std::fs::write(&pins, map.pretty() + "\n").map_err(|e| format!("{}: {e}", pins.display()))?;
    // A project file makes the folder a project that the workspace lists and KiCad opens.
    let pro = out.with_extension("kicad_pro");
    if !pro.exists() {
        let stem = out.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        std::fs::write(&pro, format!("{{\n  \"meta\": {{\n    \"filename\": \"{stem}.kicad_pro\",\n    \"version\": 3\n  }}\n}}\n")).map_err(|e| format!("{}: {e}", pro.display()))?;
    }
    if !a.has("json") {
        println!("wrote {} and {} (route it: pcbcraft route)", out.display(), pins.display());
    }
    if !a.has("o") {
        let (nb, _) = kicad::load(&out)?;
        save_point(&out, if tester.is_some() { "seat" } else { "jig" }, &name, Json::obj(vec![("probe", p.probe.name.into()), ("sockets", p.sockets.into()), ("pin", p.pin.into())]), project::characterize(&nb, &drc::check(&nb)))?;
    }
    Ok(true)
}

/// The two test points nearest to each other, mm.
fn nearest(plan: &pcbcraft::jig::Plan) -> f64 {
    let mut d = f64::INFINITY;
    for (i, x) in plan.points.iter().enumerate() {
        for y in &plan.points[i + 1..] {
            d = d.min(x.at.dist(y.at));
        }
    }
    d
}

/// The classes held to an impedance get the widths the board's build-up gives them, in the
/// project file and in the rules beside it. Nothing is written when no class asks for one.
fn refit_impedance(path: &Path, a: &Args) -> Result<(), String> {
    let (pro, dru) = (path.with_extension("kicad_pro"), path.with_extension("kicad_dru"));
    let Ok(rules) = std::fs::read_to_string(&dru) else { return Ok(()) };
    if pcbcraft::classes::read_impedances(&rules).is_empty() {
        return Ok(());
    }
    let (b, doc) = kicad::load(path)?;
    let project = std::fs::read_to_string(&pro).map_err(|e| format!("{}: {e}", pro.display()))?;
    let Some((project, rules)) = refitted(&b, &doc, a, &project, &rules).map_err(|e| format!("{}: {e}", pro.display()))? else { return Ok(()) };
    std::fs::write(&pro, project).map_err(|e| format!("{}: {e}", pro.display()))?;
    std::fs::write(&dru, rules).map_err(|e| format!("{}: {e}", dru.display()))?;
    println!("wrote {} and {}", pro.display(), dru.display());
    Ok(())
}

/// The texts of a project and its design rules with the classes held to an impedance at the widths
/// the board's build-up asks for. None when no class is.
fn refitted(b: &Board, doc: &kicad::Doc, a: &Args, project: &str, rules: &str) -> Result<Option<(String, String)>, String> {
    use pcbcraft::classes;
    let mut held = classes::read_impedances(rules);
    if held.is_empty() {
        return Ok(None);
    }
    let (st, from) = stack_for(b, doc, a)?;
    let before: Vec<Option<f64>> = held.iter().map(|s| b.classes.iter().find(|c| c.name == s.name).map(|c| c.track_width)).collect();
    println!("impedance  widths worked out again for the build-up, {:.2} mm, {from}", st.thickness());
    for (line, was) in classes::fit_impedance(&mut held, &st, b.plane_layer_mask(), &b.layers).iter().zip(before) {
        println!("  {line}{}", was.map(|w| format!(" (was {w} mm)")).unwrap_or_default());
    }
    let mut project = Json::parse(project)?;
    // Only the widths: the class keeps its nets, clearance and vias.
    let widths: Vec<classes::ClassSpec> = held.iter().map(|s| classes::ClassSpec { name: s.name.clone(), track_width: s.track_width, diff_pair_width: s.diff_pair_width, diff_pair_gap: s.diff_pair_gap, ..Default::default() }).collect();
    classes::write_project(&mut project, &widths);
    Ok(Some((project.pretty() + "\n", classes::refit_rules(rules, &held))))
}

fn layers_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["refit", "drop-locked"])?;
    let path = a.board()?;
    // Only the widths of the classes held to an impedance, for the build-up the board has now.
    if a.pos.get(1).is_none() && a.has("refit") && !a.has("vias") {
        workspace::guard(&path)?;
        refit_impedance(&path, &a)?;
        return Ok(true);
    }
    let (mut b, mut doc) = kicad::load(&path)?;
    // Only the vias asked about: the layers and the build-up stay as they are.
    let vias_only = a.pos.get(1).is_none() && a.has("vias");
    let n: usize = match a.pos.get(1) {
        Some(s) => s.parse().map_err(|_| format!("'{s}' is not a number of copper layers"))?,
        None if vias_only => b.layers.len(),
        None => return Err("number of copper layers missing".into()),
    };
    if let Some(v) = a.get("vias") {
        let covered = match v {
            "covered" | "tented" => true,
            "open" => false,
            other => return Err(format!("--vias {other}: say covered or open")),
        };
        doc.set_vias_covered(covered)?;
        println!("vias       {}", if covered { "covered by solder mask on both faces" } else { "open in the solder mask on both faces" });
    }
    // The same number of layers and another build-up: the copper stays as it is.
    let same = n == b.layers.len();
    if !same {
        // Locked copper stays on the layers of the same name; the rest was made for the old
        // layers and is routed again.
        let was = b.tracks.len() + b.vias.len();
        let (kept, lost) = pcbcraft::maker::keep_locked(&mut b, n, a.has("drop-locked"))?;
        let change = pcbcraft::maker::set_copper_layers(&mut doc, n)?;
        if kept + lost > 0 {
            println!("copper     {kept} locked piece(s) stay on their layers{}; {} unlocked taken up", if lost > 0 { format!(", {lost} on layers that are gone taken up") } else { String::new() }, was - kept - lost);
        }
        for l in change.lines() {
            println!("zones      {l}");
        }
    }
    if let (Some(spec), Some(m)) = (a.get("hdi"), maker_of(&a)?) {
        // A build-up for blind and buried vias: the fab's own if one takes them, else one made.
        let (st, s, own) = pcbcraft::hdi::build_up(&m, n, spec, a.num("thickness")?)?;
        pcbcraft::maker::set_stackup(&mut doc, &st)?;
        if own {
            println!("stackup    {} {} ({:.2} mm) takes {}", m.name, st.name, st.thickness(), s.name);
        } else {
            println!("stackup    {} ({:.2} mm): none of {}'s own takes {}; this one is made for it, to agree with the fab before ordering", st.name, st.thickness(), m.name, s.name);
            for l in &st.layers {
                if l.kind != "copper" {
                    println!("  {:<8} {:.3} mm {}", l.kind, l.thickness, l.material);
                }
            }
        }
        println!("vias       {}", s.describe());
        for (i, step) in s.steps.iter().enumerate() {
            println!("  step {}   {step}", i + 1);
        }
    } else if let Some(m) = maker_of(&a)?.filter(|_| !vias_only) {
        let st = match a.get("stackup") {
            Some(name) => Some(m.stackup_named(n, name, a.num("thickness")?).ok_or_else(|| format!("{} has no {n}-layer build-up named '{name}': see pcbcraft stackups {n}", m.name))?),
            None => match a.num("thickness")? {
                Some(t) => m.stackups(n).into_iter().find(|s| (s.nominal - t).abs() < 1e-6).cloned(),
                None => m.stackup(n),
            },
        };
        match st {
            Some(st) => {
                pcbcraft::maker::set_stackup(&mut doc, &st)?;
                println!("stackup    {} {} ({:.2} mm)", m.name, st.name, st.thickness());
            }
            None => {
                let mut have: Vec<String> = m.stackups(n).iter().map(|s| format!("{}", s.nominal)).collect();
                have.sort();
                have.dedup();
                if have.is_empty() {
                    println!("  fab        {} has no build-up for {n} layers in its profile", m.name)
                } else {
                    println!("  fab        {} has {n}-layer build-ups in its profile only in {} mm (pcbcraft stackups {n}); the fab may make more, the profile holds what was fetched", m.name, have.join(", "))
                }
            }
        }
    }
    let out = a.out(&path)?;
    save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
    let (nb, _) = kicad::load(&out)?;
    print_info(&nb);
    print_maker(&nb, &a)?;
    println!("wrote {}{}", out.display(), if same { "" } else { " (route it again)" });
    // Another build-up gives the classes held to an impedance other widths.
    refit_impedance(&out, &a)?;
    if !a.has("o") {
        let note = match a.get("vias") {
            Some(v) if vias_only => format!("vias {v}"),
            Some(v) => format!("{n} layers, vias {v}"),
            None => format!("{n} layers"),
        };
        save_point(&out, "layers", &note, Json::obj(vec![("layers", n.into())]), project::characterize(&nb, &drc::check(&nb)))?;
    }
    Ok(true)
}

/// Take over what an earlier board shares with this one, and report what came along.
fn make_like(board: &Path, old: &Path, out: &Path) -> Result<(), String> {
    let (mut b, mut doc) = kicad::load(board)?;
    let old_txt = std::fs::read_to_string(old).map_err(|e| format!("{}: {e}", old.display()))?;
    let rep = pcbcraft::template::apply(&mut doc, &pcbcraft::sexpr::Sx::parse(&old_txt)?)?;
    b.drop_copper();
    kicad::save(&b, &doc, out, &kicad::SaveOptions::default())?;
    let nets: Vec<String> = b.nets.iter().skip(1).cloned().collect();
    let (rules, left) = pcbcraft::template::adopt_rules(&out.with_extension("kicad_pro"), &old.with_extension("kicad_pro"), &nets)?;
    println!(
        "like       {}: outline {} pieces, {} copper layers{}, {} fixed parts, {} zones{}",
        old.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        rep.outline,
        rep.copper_layers,
        if rep.stackup { " with build-up" } else { "" },
        rep.fixtures.len(),
        rep.zones.len(),
        if rules { ", design rules and net classes" } else { "" }
    );
    if !rep.fixtures.is_empty() {
        println!("  fixed      {}", rep.fixtures.join(" "));
    }
    if !rep.zones.is_empty() {
        println!("  zones      {}", rep.zones.join(" "));
    }
    if !rep.zones_skipped.is_empty() {
        println!("  no such net here, zone left behind: {}", rep.zones_skipped.join(" "));
    }
    if !left.is_empty() {
        println!("  no such net here, net class left behind: {}", left.join(" "));
    }
    for n in &rep.notes {
        println!("  note       {n}");
    }
    Ok(())
}

fn like_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let path = a.board()?;
    let old = a.pos.get(1).map(PathBuf::from).ok_or("the earlier board to take after is missing")?;
    let out = a.out(&path)?;
    make_like(&path, &old, &out)?;
    let (nb, _) = kicad::load(&out)?;
    print_info(&nb);
    println!("wrote {} (place and route it again)", out.display());
    if !a.has("o") {
        save_point(&out, "like", &old.to_string_lossy(), Json::Null, project::characterize(&nb, &drc::check(&nb)))?;
    }
    Ok(true)
}

fn stackups_cmd(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &[])?;
    let m = maker_of(&a)?.ok_or("no fab")?;
    let counts = match a.pos.first().and_then(|s| s.parse::<usize>().ok()) {
        Some(n) => vec![n],
        None => m.layer_counts(),
    };
    println!("{}: layer build-ups", m.name);
    for n in counts {
        let list = m.stackups(n);
        println!("{n} layers ({})", list.len());
        for s in list {
            let diel: Vec<String> = s.layers.iter().filter(|l| l.kind != "copper").map(|l| format!("{} {:.4}", if l.material.is_empty() { &l.kind } else { &l.material }, l.thickness)).collect();
            println!(
                "  {:<34} {:>4} mm  {}/{} oz {} {}",
                s.name,
                s.nominal,
                s.outer_oz,
                s.inner_oz,
                if s.default { "default " } else { "        " },
                diel.join(" | ")
            );
        }
    }
    Ok(true)
}

/// The board's build-up: its own, or the fab's usual one for its layer count when the file
/// has none.
fn stack_for(b: &Board, doc: &kicad::Doc, a: &Args) -> Result<(pcbcraft::maker::Stackup, String), String> {
    if let Some(st) = pcbcraft::maker::stack_of(doc).filter(|st| st.copper_layers() == b.layers.len()) {
        return Ok((st, "from the board file".into()));
    }
    let m = maker_of(a)?.ok_or("the board file has no layer build-up, and no fab is given to take one from")?;
    let st = m.stackup(b.layers.len()).ok_or_else(|| format!("{} has no build-up for {} layers", m.name, b.layers.len()))?;
    let from = format!("{}'s usual one ({}): the board file has none", m.name, st.name);
    Ok((st, from))
}

/// `classes BOARD --minimums`: the fab's smallest features into the project's board minimums,
/// where the project sets none; a minimum it sets is kept, and told where it differs.
fn classes_minimums(a: &Args, b: &Board, pro: &Path) -> Result<bool, String> {
    let fab = maker_of(a)?.ok_or("--fab none: no fab to take the minimums from")?;
    let mins = fab.minimums(b.layers.len());
    if mins.is_empty() {
        return Err(format!("{} gives no limits for {} layers", fab.name, b.layers.len()));
    }
    let mut project = match std::fs::read_to_string(pro) {
        Ok(t) => Json::parse(&t).map_err(|e| format!("{}: {e}", pro.display()))?,
        Err(_) => Json::obj(vec![("meta", Json::obj(vec![("filename", pro.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default().into()), ("version", 3.0.into())]))]),
    };
    let of = |j: &Json, k: &str| j.get(k).cloned().filter(|v| matches!(v, Json::Obj(_))).unwrap_or_else(|| Json::obj(vec![]));
    let mut board = of(&project, "board");
    let mut settings = of(&board, "design_settings");
    let mut rules = of(&settings, "rules");
    let (mut set, mut kept) = (0, 0);
    for (k, v) in mins {
        match rules.get(k).and_then(|x| x.as_f64()) {
            Some(have) if (have - v).abs() > 1e-9 => {
                println!("  kept       {k} {have} mm ({}: {v})", fab.name);
                kept += 1;
            }
            Some(_) => {}
            None => {
                println!("  set        {k} {v} mm");
                rules.set(k, v.into());
                set += 1;
            }
        }
    }
    settings.set("rules", rules);
    board.set("design_settings", settings);
    project.set("board", board);
    if set > 0 {
        std::fs::write(pro, project.pretty() + "\n").map_err(|e| format!("{}: {e}", pro.display()))?;
    }
    println!("minimums   {set} of the board's minimums set to {}'s for {} layers, {kept} the project sets otherwise kept{}", fab.name, b.layers.len(), if set > 0 { format!("; wrote {}", pro.display()) } else { String::new() });
    Ok(true)
}

fn classes_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::classes;
    let a = Args::parse(argv, &["nets", "parts", "all", "minimums"])?;
    let path = a.board()?;
    let (pro, dru) = (path.with_extension("kicad_pro"), path.with_extension("kicad_dru"));
    let (mut b, mut doc) = kicad::load(&path)?;

    if a.has("minimums") {
        return classes_minimums(&a, &b, &pro);
    }
    if let Some(file) = a.get("apply") {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
        let asked = Json::parse(&text).map_err(|e| format!("{file}: {e}"))?;
        let part_specs = classes::parse_part_specs(&asked)?;
        // A file may hold only component classes.
        let mut specs = if part_specs.is_empty() || asked.get("classes").is_some() { classes::parse_specs(&asked)? } else { Vec::new() };
        // Widths for an impedance follow from the build-up the board carries.
        let planes = b.plane_layer_mask();
        if specs.iter().any(|s| s.has_impedance()) {
            let (st, from) = stack_for(&b, &doc, &a)?;
            println!("build-up   {:.2} mm, {from}", st.thickness());
            for line in classes::fit_impedance(&mut specs, &st, planes, &b.layers) {
                println!("impedance  {line}");
            }
        }
        classes::expand_matches(&mut specs, &b.nets);
        let fab = maker_of(&a)?;
        for w in classes::check(&b, &specs, fab.as_ref()) {
            println!("  warning    {w}");
        }
        // With -o the board goes elsewhere with its project file and rules beside it, and the
        // project it was read from stays as it was (issue #36: so `try` can show what a classes
        // file would change).
        let out = a.out(&path)?;
        let aside = a.has("o") && !matches!((std::fs::canonicalize(&path), std::fs::canonicalize(&out)), (Ok(x), Ok(y)) if x == y);
        keep_original(&path, &out)?;
        let (changed, odd) = classes::apply_parts(&mut b, &part_specs);
        for w in odd {
            println!("  warning    {w}");
        }
        if !changed.is_empty() || aside {
            for &i in &changed {
                doc.set_classes(i, &b.parts[i].classes);
            }
            kicad::save(&b, &doc, &out, &kicad::SaveOptions::default())?;
            println!("wrote {} ({} parts with other component classes than before)", out.display(), changed.len());
        }
        let mut project = match std::fs::read_to_string(&pro) {
            Ok(t) => Json::parse(&t).map_err(|e| format!("{}: {e}", pro.display()))?,
            Err(_) => Json::obj(vec![("meta", Json::obj(vec![("filename", pro.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default().into()), ("version", 3.0.into())]))]),
        };
        classes::write_project(&mut project, &specs);
        let old = std::fs::read_to_string(&dru).unwrap_or_default();
        // From here on the files are those beside the board that was written.
        let (path, pro, dru) = (out.clone(), out.with_extension("kicad_pro"), out.with_extension("kicad_dru"));
        std::fs::write(&pro, project.pretty() + "\n").map_err(|e| format!("{}: {e}", pro.display()))?;
        println!("wrote {}", pro.display());
        let block = format!("{}{}{}", classes::rules(&specs), classes::impedance_rules(&specs, &b.layers, planes), classes::part_rules(&part_specs));
        // Lengths and wishes of classes not asked for this time stay as they are.
        let named: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
        let named_parts: Vec<&str> = part_specs.iter().map(|s| s.name.as_str()).collect();
        let block = format!("{}{block}", classes::kept_rules(&old, &named, &named_parts));
        if !block.is_empty() || !old.is_empty() {
            std::fs::write(&dru, classes::merge_rules(&old, &block)).map_err(|e| format!("{}: {e}", dru.display()))?;
            println!("wrote {}", dru.display());
        }
        (b, _) = kicad::load(&path)?;
        if let Some(w) = classes::thin_grounds(&b) {
            println!("  warning    {w}");
        }
        let names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).chain(part_specs.iter().map(|s| s.name.as_str())).collect();
        record(&a, &path, &b, &drc::check(&b), "classes", &names.join(", "), Json::Null)?;
        if aside {
            // The listing below is of the project as it stands: what was written is elsewhere.
            return Ok(true);
        }
    }

    let info = classes::digest(&b);
    if a.has("nets") {
        let shows = |i: &classes::NetInfo| i.pair.is_some() || !i.signs.is_empty() || i.class != "Default" || i.volts.is_some_and(|v| v > 30.0);
        let listed: Vec<&classes::NetInfo> = info.iter().filter(|i| a.has("all") || shows(i)).collect();
        println!("nets       {} with two pads or more; {} listed{}", info.len(), listed.len(), if a.has("all") { "" } else { " (those that show something: --all for the rest)" });
        for i in listed {
            let mut says: Vec<String> = i.signs.clone();
            if let Some(p) = i.pair {
                says.insert(0, format!("pair with {}", b.net_name(p)));
            }
            println!("{}", i.name);
            if let Some(v) = i.volts {
                says.push(format!("{v} V by its name"));
            }
            println!("    {} pads, class {}, narrowest pad {:.2} mm{}{}", i.pads, i.class, i.narrow, if i.length > 0.0 { format!(", routed {:.1} mm", i.length) } else { String::new() }, if says.is_empty() { String::new() } else { format!("; {}", says.join(", ")) });
            let pins: Vec<&str> = i.pins.iter().take(8).map(|s| s.as_str()).collect();
            println!("    {}{}", pins.join(", "), if i.pins.len() > 8 { format!(", … {} more", i.pins.len() - 8) } else { String::new() });
        }
        return Ok(true);
    }
    if a.has("parts") {
        let parts = classes::part_digest(&b, &info);
        let listed: Vec<&classes::PartInfo> = parts.iter().filter(|i| a.has("all") || i.kind.is_some() || !b.parts[i.part].classes.is_empty()).collect();
        println!("parts      {}; {} listed{}", b.parts.len(), listed.len(), if a.has("all") { "" } else { " (those that show something: --all for the rest)" });
        for i in listed {
            let part = &b.parts[i.part];
            let pins: Vec<String> = [("radio", i.radio), ("analog", i.analog), ("fast", i.fast), ("switching", i.switching)].iter().filter(|k| k.1 > 0).map(|k| format!("{} {}", k.1, k.0)).collect();
            println!(
                "  {:<8} {:<9} {} pads{}{}{}",
                part.refdes,
                i.kind.unwrap_or("-"),
                part.pads.len(),
                if pins.is_empty() { String::new() } else { format!(": {}", pins.join(", ")) },
                if part.value.is_empty() || part.value == part.refdes { String::new() } else { format!("; {}", part.value) },
                if part.classes.is_empty() { String::new() } else { format!("; class {}", part.classes.join(", ")) }
            );
        }
        return Ok(true);
    }

    println!("classes    {} nets with two pads or more", info.len());
    let default = b.class_of(0);
    let mut all = vec![default];
    all.extend(b.classes.iter().cloned());
    for c in &all {
        let members: Vec<&classes::NetInfo> = info.iter().filter(|i| i.class == c.name).collect();
        let few: Vec<&str> = members.iter().take(6).map(|i| i.name.as_str()).collect();
        let own = b.among_of(&c.name).map(|v| format!(" ({v} among its own)")).unwrap_or_default();
        println!("  {:<12} track {} clearance {}{own} via {}/{}  {} nets{}", c.name, c.track_width, c.clearance, c.via_dia, c.via_drill, members.len(), if c.name == "Default" || few.is_empty() { String::new() } else { format!(": {}{}", few.join(" "), if members.len() > 6 { " …" } else { "" }) });
    }
    let matches = std::fs::read_to_string(&dru).map(|t| classes::read_matches(&t)).unwrap_or_default();
    // Lengths as they are matched: through the vias too, by the board's build-up.
    let stack = stack_for(&b, &doc, &a).ok().map(|s| s.0);
    for m in &matches {
        let lengths: Vec<String> = m.nets.iter().map(|n| b.nets.iter().position(|x| x == n).map(|i| format!("{n} {:.2} mm", pcbcraft::tune::length(&b, i, stack.as_ref()))).unwrap_or_else(|| format!("{n} (no such net)"))).collect();
        println!("  match      within {} mm: {}", m.within, lengths.join(", "));
    }
    for (class, g) in std::fs::read_to_string(&dru).map(|t| classes::read_against(&t)).unwrap_or_default() {
        let len = |n: &String| b.nets.iter().position(|x| x == n).filter(|&i| b.tracks.iter().any(|t| t.net == i)).map(|i| pcbcraft::tune::length(&b, i, stack.as_ref()));
        let clock = g.clock.iter().filter_map(len).fold(f64::INFINITY, f64::min);
        let window = if clock.is_finite() { format!(" ({:.2} to {:.2} mm now)", clock + g.from, clock + g.to) } else { " (the clock not routed yet)".to_string() };
        println!("  against    {class}: {} nets {} to {} mm beside the clock {}{window}", g.nets.len(), g.from, g.to, g.clock.join(" "));
    }
    // Classes held to an impedance: does their width still agree with the build-up?
    let held = std::fs::read_to_string(&dru).map(|t| classes::read_impedances(&t)).unwrap_or_default();
    if let (false, Some(st)) = (held.is_empty(), stack.as_ref()) {
        for s in held {
            let mut one = [s];
            let said = classes::fit_impedance(&mut one, st, b.plane_layer_mask(), &b.layers);
            let now = b.classes.iter().find(|c| c.name == one[0].name).map(|c| c.track_width);
            let off = match (now, one[0].track_width) {
                (Some(n), Some(w)) if (n - w).abs() > 0.0015 => format!("; the class has {n} mm: the build-up changed, pcbcraft layers BOARD --refit sets it"),
                _ => String::new(),
            };
            println!("  impedance  {}{off}", said.join("; "));
        }
    }
    for (x, y, by) in &b.apart {
        // A wish between classes that have no nets here asks nothing.
        let empty: Vec<&str> = [x, y].into_iter().filter(|c| !info.iter().any(|i| &i.class == *c)).map(|c| c.as_str()).collect();
        println!("  apart      {x} from {y} by {by} mm, where there is room{}", if empty.is_empty() { String::new() } else { format!(" (no net is of class {} on this board)", empty.join(" or ")) });
    }
    let near = classes::near(&b);
    for n in near.iter().take(12) {
        println!("  near       {} and {} on {}: {:.1} mm of track nearer than {} mm, {:.2} mm at the nearest", b.net_name(n.a), b.net_name(n.b), b.layers[n.layer], n.length, n.by, n.least.max(0.0));
    }
    if near.len() > 12 {
        println!("  near       … and {} more pairs of nets", near.len() - 12);
    }
    if near.len() > 1 {
        println!("  near       in all {:.1} mm of track, in {} pairs of nets", near.iter().map(|n| n.length).sum::<f64>(), near.len());
    }
    let asked = b.apart.iter().any(|(x, y, _)| info.iter().any(|i| &i.class == x) && info.iter().any(|i| &i.class == y));
    if asked && near.is_empty() && !b.tracks.is_empty() {
        println!("  near       nothing: every wish is kept");
    }

    // The parts by their kind.
    let mut kinds: Vec<&String> = b.parts.iter().flat_map(|p| &p.classes).collect();
    kinds.sort();
    kinds.dedup();
    if !kinds.is_empty() {
        println!("component classes");
    }
    for k in kinds {
        let members: Vec<&str> = b.parts.iter().filter(|p| p.classes.contains(k)).map(|p| p.refdes.as_str()).collect();
        println!("  {:<12} {} parts: {}{}", k, members.len(), members.iter().take(10).cloned().collect::<Vec<_>>().join(" "), if members.len() > 10 { " …" } else { "" });
    }
    for (x, y, by) in &b.part_apart {
        println!("  apart      parts of {x} from parts of {y} by {by} mm, where there is room");
    }
    let close = classes::close(&b);
    for c in close.iter().take(12) {
        println!("  close      {} and {}: {:.1} mm between them, {} mm wished", b.parts[c.a].refdes, b.parts[c.b].refdes, c.gap, c.by);
    }
    if close.len() > 12 {
        println!("  close      … and {} more pairs of parts", close.len() - 12);
    }
    if !b.part_apart.is_empty() && close.is_empty() {
        println!("  close      nothing: every part stands as far as wished");
    }
    Ok(true)
}

fn tune_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::tune::{self, TuneParams};
    let a = Args::parse(argv, &[])?;
    let path = a.board()?;
    let (mut b, doc) = kicad::load(&path)?;
    let dru = path.with_extension("kicad_dru");
    let named = std::fs::read_to_string(&dru).map(|t| pcbcraft::classes::read_matches_named(&t)).unwrap_or_default();
    let matches: Vec<pcbcraft::classes::Match> = named.iter().map(|x| x.1.clone()).collect();
    let against = std::fs::read_to_string(&dru).map(|t| pcbcraft::classes::read_against(&t)).unwrap_or_default();
    if matches.is_empty() && against.is_empty() {
        println!("tune       no lengths are asked to agree: give a class \"pairs\", a \"match\" or an \"against\" (pcbcraft classes BOARD --apply FILE)");
        return Ok(true);
    }
    // --match: the matches of the classes named, or with the nets named.
    let mut only = Vec::new();
    let mut only_against: Vec<usize> = Vec::new();
    if let Some(list) = a.get("match") {
        for want in list.split(',').map(str::trim).filter(|w| !w.is_empty()) {
            let hit: Vec<usize> = named.iter().enumerate().filter(|(_, (class, m))| class == want || m.nets.iter().any(|n| n == want || n.trim_start_matches('/') == want.trim_start_matches('/'))).map(|(i, _)| i).collect();
            let by_clock: Vec<usize> = against.iter().enumerate().filter(|(_, (class, g))| class == want || g.nets.iter().any(|n| n == want || n.trim_start_matches('/') == want.trim_start_matches('/'))).map(|(i, _)| i).collect();
            only_against.extend(by_clock.iter().copied());
            if hit.is_empty() && by_clock.is_empty() {
                let mut classes: Vec<&str> = named.iter().map(|x| x.0.as_str()).collect();
                classes.dedup();
                return Err(format!("--match {want}: no match of that class nor with that net; the classes with matches: {}", classes.join(", ")));
            }
            only.extend(hit);
        }
        only.sort();
        only.dedup();
    }
    let d = TuneParams::default();
    let p = TuneParams { amplitude: a.num("amplitude")?.unwrap_or(d.amplitude), spacing: a.num("spacing")?.unwrap_or(d.spacing).max(1.5), only };
    let stack = stack_for(&b, &doc, &a).ok().map(|s| s.0);
    let before = drc::check(&b);
    // A net not joined yet has the length of the copper laid so far, not its own.
    let open: std::collections::BTreeSet<usize> = before.unconnected.iter().map(|u| u.0).collect();
    // --match that names only lengths held against a clock tunes no match.
    let done = if a.get("match").is_some() && p.only.is_empty() { Vec::new() } else { tune::tune(&mut b, &matches, stack.as_ref(), &p) };
    let mut all = true;
    for t in &done {
        let pairs: Vec<String> = t.nets.iter().zip(t.before.iter().zip(&t.after)).map(|(n, (x, y))| if (x - y).abs() < 1e-6 { format!("{n} {y:.2}") } else { format!("{n} {x:.2} -> {y:.2}") }).collect();
        if !t.missing.is_empty() {
            println!("  no track   {}: nothing to match", t.missing.join(", "));
            all = false;
        } else {
            println!("  {}  within {} mm: {} mm ({} bumps){}", if t.ok() { "match   " } else { "SHORT   " }, t.within, pairs.join(", "), t.bumps, if t.ok() { String::new() } else { format!(": {:.2} mm apart, no room for more", t.spread()) });
            all &= t.ok();
        }
        let unjoined: Vec<&str> = t.nets.iter().filter(|n| b.nets.iter().position(|x| x == *n).is_some_and(|i| open.contains(&i))).map(|n| n.as_str()).collect();
        if !unjoined.is_empty() {
            println!("  open       {}: not joined yet, so the length is of the copper laid so far; route it first (pcbcraft route BOARD --link NET)", unjoined.join(", "));
            all = false;
        }
    }
    // Each group once, though the rules may name it twice.
    let mut held: Vec<&(String, pcbcraft::classes::Against)> = Vec::new();
    for (k, x) in against.iter().enumerate() {
        if (a.get("match").is_none() || only_against.contains(&k)) && !held.contains(&x) {
            held.push(x);
        }
    }
    // The clocks that stay as they are: those of the groups --match leaves out, and those not joined
    // yet, whose length is not known.
    let mut keep: Vec<String> = against.iter().filter(|x| !held.contains(x)).flat_map(|x| x.1.clock.clone()).collect();
    keep.extend(open.iter().map(|&i| b.nets[i].clone()));
    let groups: Vec<pcbcraft::classes::Against> = held.iter().map(|x| x.1.clone()).collect();
    let (tuned, raised) = tune::tune_all_against(&mut b, &groups, &matches, &keep, stack.as_ref(), &p);
    for r in &raised {
        let nets: Vec<String> = r.clock.iter().zip(r.before.iter().zip(&r.after)).map(|(n, (x, y))| format!("{n} {x:.2} -> {y:.2}")).collect();
        println!("  clock      {} mm ({} bumps): longer, as nets held against it are; {} net(s) outside their window instead of {}", nets.join(", "), r.bumps, r.outside.1, r.outside.0);
    }
    let mut held_bumps: usize = raised.iter().map(|r| r.bumps).sum();
    for ((class, _), t) in held.iter().zip(&tuned) {
        held_bumps += t.bumps;
        if !t.missing.is_empty() {
            println!("  no track   {}: nothing to hold against the clock ({class})", t.missing.join(", "));
            all = false;
            continue;
        }
        let out = t.outside();
        let changed: Vec<String> = t.nets.iter().zip(t.before.iter().zip(&t.after)).filter(|(_, (x, y))| (*x - *y).abs() > 1e-6).map(|(n, (x, y))| format!("{n} {x:.2} -> {y:.2}")).collect();
        println!(
            "  {}  {class}: {} nets {:.2} to {:.2} mm beside the clock's {:.2} ({} bumps){}{}",
            if out.is_empty() { "against " } else { "OUTSIDE " },
            t.nets.len(),
            t.clock + t.from,
            t.clock + t.to,
            t.clock,
            t.bumps,
            if changed.is_empty() { String::new() } else { format!(": {}", changed.join(", ")) },
            if out.is_empty() { String::new() } else { format!("; outside still: {}", out.iter().map(|(n, l)| format!("{n} {l:.2}{}", if *l > t.clock + t.to { " (longer)" } else { " (no room for more)" })).collect::<Vec<_>>().join(", ")) }
        );
        all &= out.is_empty();
    }
    let after = drc::check(&b);
    let errors = |r: &drc::Report| r.violations.len() + r.missing_links();
    if errors(&after) > errors(&before) {
        // The faults the meanders bring, by what they are and where.
        let key = |v: &drc::Violation| format!("{} {}", v.kind, v.what);
        let mut had: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for v in &before.violations {
            *had.entry(key(v)).or_default() += 1;
        }
        let mut new = Vec::new();
        for v in &after.violations {
            match had.get_mut(&key(v)) {
                Some(n) if *n > 0 => *n -= 1,
                _ => new.push(v),
            }
        }
        for v in new.iter().take(12) {
            println!("  new fault  {}: {} at ({:.2}, {:.2}){}", v.kind, v.what, v.at.x, v.at.y, if v.required > 0.0 { format!(": {:.3} mm, needs {:.3}", v.actual, v.required) } else { String::new() });
        }
        if new.len() > 12 {
            println!("  new fault  … and {} more", new.len() - 12);
        }
        if after.missing_links() > before.missing_links() {
            println!("  new open   {} link(s) more", after.missing_links() - before.missing_links());
        }
        let said = format!("the meanders would break rules ({} errors before, {} after)", errors(&before), errors(&after));
        if let Some(o) = a.get("o").map(PathBuf::from).filter(|o| o != &path) {
            save_over(&b, &doc, &path, &o, &kicad::SaveOptions::default())?;
            println!("wrote {} for a look, with the faults named above; the board itself is left as it was", o.display());
            println!("tune       {said}");
            return Ok(false);
        }
        return Err(format!("{said}: nothing written (-o OUT writes them to another file for a look)"));
    }
    if done.iter().any(|t| t.bumps > 0) || held_bumps > 0 {
        let out = a.out(&path)?;
        save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
        println!("wrote {}", out.display());
        record(&a, &out, &b, &after, "tune", &format!("{} matches", done.len()), Json::Null)?;
    } else {
        let why = if all {
            "every match is within its tolerance already"
        } else if done.iter().any(|t| !t.missing.is_empty()) {
            "a net of a match has no track (named above)"
        } else if done.iter().all(|t| t.ok()) {
            "what is named above is longer than its clock allows, or had no room for a bump"
        } else {
            "no straight run of the short nets had room for a bump (named above)"
        };
        println!("tune       nothing laid: {why}");
    }
    Ok(all)
}

fn calc_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::calc::{self, Line};
    let a = Args::parse(argv, &[])?;
    let path = a.board()?;
    let (b, doc) = kicad::load(&path)?;
    let (st, from) = stack_for(&b, &doc, &a)?;
    let planes = b.plane_layer_mask();
    let n = b.layers.len();
    let only = match a.get("layer") {
        Some(name) => Some(b.layers.iter().position(|l| l == name).ok_or_else(|| format!("no copper layer '{name}': one of {}", b.layers.join(", ")))?),
        None => None,
    };
    let seats: Vec<calc::Seat> = (0..n).filter(|&l| only.is_none_or(|o| o == l) && planes & (1 << l) == 0).filter_map(|l| calc::seat(&st, l, planes)).collect();
    let limit = maker_of(&a)?.and_then(|m| m.limits(n).map(|l| (m.name.clone(), l.track, l.space)));
    let thin = |w: f64| match &limit {
        Some((name, track, _)) if w < *track - 1e-9 => format!("  (narrower than {name} makes: {track} mm)"),
        _ => String::new(),
    };

    println!("build-up   {:.2} mm, {from}", st.thickness());
    let mut k = 0;
    for l in &st.layers {
        if l.kind != "copper" {
            println!("             {:<8} {:.4} mm  er {}", if l.material.is_empty() { &l.kind } else { &l.material }, l.thickness, if l.epsilon_r > 0.0 { l.epsilon_r.to_string() } else { "not given, 4.5 taken".into() });
            continue;
        }
        let what = if planes & (1 << k) != 0 {
            "plane".to_string()
        } else {
            match calc::seat(&st, k, planes) {
                Some(s) => {
                    let names: Vec<&str> = s.refs.iter().map(|&r| b.layers[r].as_str()).collect();
                    match s.line {
                        Line::Microstrip { h, er } => format!("runs over {}, {:.3} mm away (er {:.2})", names[0], h, er),
                        Line::Stripline { h1, h2, .. } => format!("runs between {} ({:.3} mm) and {} ({:.3} mm)", names[0], h2, names[1], h1),
                    }
                }
                None => "no reference".into(),
            }
        };
        println!("  {:<10} {:>3.0} um  {what}", b.layers.get(k).map(|s| s.as_str()).unwrap_or("?"), l.thickness * 1000.0);
        k += 1;
    }
    if planes == 0 {
        println!("  note       the board has no plane: the figures below hold where the layer named has unbroken copper under the track");
    }
    if let Some(l) = maker_of(&a)?.and_then(|m| m.limits(n).map(|l| (m.name.clone(), l))) {
        println!("  fab        {} makes tracks from {} mm, gaps from {} mm, vias from {} mm with a {} mm hole", l.0, l.1.track, l.1.space, l.1.via_dia, l.1.via_drill);
    }
    // A build-up nobody makes gives widths nobody can use: KiCad's own starting values are one.
    if let Some(m) = maker_of(&a)? {
        let gaps = |s: &pcbcraft::maker::Stackup| -> Vec<f64> {
            let mut v = vec![0.0];
            for l in &s.layers[1..] {
                match l.kind == "copper" {
                    true => v.push(0.0),
                    false => *v.last_mut().unwrap() += l.thickness,
                }
            }
            v.pop();
            v
        };
        let mine = gaps(&st);
        let same = |s: &&pcbcraft::maker::Stackup| gaps(s).iter().zip(&mine).all(|(x, y)| (x - y).abs() < 0.02);
        if !m.stackups(n).iter().any(same) {
            let usual = m.stackup(n).map(|s| s.name).unwrap_or_default();
            println!("  note       this is none of {}'s build-ups for {n} layers: set the one the board will be made with first (pcbcraft stackups {n}, then pcbcraft layers BOARD {n} --stackup NAME; the usual one is {usual})", m.name);
        }
    }

    let gap = a.num("gap")?.unwrap_or(b.rules.clearance);
    let name = |s: &calc::Seat| b.layers[s.layer].clone();
    if let Some(z) = a.num("z0")? {
        match a.num("coplanar")? {
            Some(side) => {
                println!("{z} ohm, ground {side} mm away on both sides of the track");
                for s in &seats {
                    match calc::width_for(|w| s.z0_coplanar(w, side).unwrap_or(0.0), z, 0.05, 10.0) {
                        Some(w) => println!("  {:<10} {:.3} mm{}", name(s), w, thin(w)),
                        None => println!("  {:<10} no width gives it{}", name(s), if matches!(s.line, Line::Stripline { .. }) { ": the layer lies between two planes" } else { "" }),
                    }
                }
            }
            None => {
                println!("{z} ohm, one track");
                for s in &seats {
                    match calc::width_for(|w| s.z0(w), z, 0.05, 10.0) {
                        Some(w) => println!("  {:<10} {:.3} mm, {:.2} ps/mm{}", name(s), w, s.delay(w), thin(w)),
                        None => println!("  {:<10} no width between 0.05 and 10 mm gives it", name(s)),
                    }
                }
            }
        }
    }
    if let Some(z) = a.num("diff")? {
        println!("{z} ohm between the two tracks of a pair, {gap} mm apart");
        for s in &seats {
            match calc::width_for(|w| s.zdiff(w, gap), z, 0.05, 10.0) {
                Some(w) => println!("  {:<10} {:.3} mm each ({:.1} ohm alone){}", name(s), w, s.z0(w), thin(w)),
                None => println!("  {:<10} no width between 0.05 and 10 mm gives it", name(s)),
            }
        }
    }
    let rise = a.num("rise")?.unwrap_or(10.0);
    let plating = a.num("plating")?.unwrap_or(0.018);
    if let Some(amps) = a.num("amps")? {
        println!("{amps} A with a rise of {rise} K");
        for s in &seats {
            let outer = s.layer == 0 || s.layer == n - 1;
            let w = calc::area_for_current(amps, rise, outer) / s.t;
            println!("  {:<10} {:.3} mm  ({:.1} mohm and {:.1} mV per 10 mm)", name(s), w, calc::resistance(w, s.t, 10.0, 20.0 + rise) * 1e3, calc::resistance(w, s.t, 10.0, 20.0 + rise) * amps * 1e3);
        }
        let mut drills = vec![b.rules.via_drill];
        drills.extend(b.classes.iter().map(|c| c.via_drill));
        drills.sort_by(|x, y| x.total_cmp(y));
        drills.dedup_by(|x, y| (*x - *y).abs() < 1e-9);
        for d in drills {
            let one = calc::via_current(d, plating, rise);
            println!("  via {d} mm  {:.2} A each: {} of them", one, (amps / one).ceil().max(1.0));
        }
    }
    if let Some(v) = a.num("volts")? {
        let s = calc::spacing(v);
        println!("{v} V between two conductors (DC, or the peak of AC)");
        println!("  inside the board                  {} mm", s.inner);
        println!("  outer layer, under solder mask    {} mm", s.coated);
        println!("  outer layer, bare copper (pads)   {} mm", s.bare);
        println!("  leads and terminals of parts      {} mm  (a matter of the footprint, not of the tracks)", s.lead);
        println!("  for a class {} mm: tracks run into bare pads, so the bare figure holds for the net", s.bare);
        if s.bare <= b.rules.clearance + 1e-9 {
            println!("  note       the board's default clearance of {} mm covers that: this voltage needs no class of its own", b.rules.clearance);
        }
        println!("  note       spacing for function, by IPC-2221. Insulation that protects people follows the product's safety standard instead, which asks for more");
    }
    if let Some(w) = a.num("width")? {
        println!("a track {w} mm wide");
        for s in &seats {
            let outer = s.layer == 0 || s.layer == n - 1;
            println!("  {:<10} {:.1} ohm, a pair {gap} mm apart {:.1} ohm, {:.2} A at {rise} K, {:.2} ps/mm", name(s), s.z0(w), s.zdiff(w, gap), calc::current_of_area(w * s.t, rise, outer), s.delay(w));
        }
    }
    Ok(true)
}

/// Part numbers for what a design variant changes: the parts whose value or fields it sets, looked
/// up as fitted in it; with --apply the numbers go into the variant, not onto the parts.
fn parts_of_variant(a: &Args, path: &Path, b: &mut Board, doc: &mut kicad::Doc, name: &str, mut p: pcbcraft::parts::PartsParams) -> Result<bool, String> {
    use pcbcraft::variant::{self, Change};
    let name = variant::find(b, name)?;
    if name.is_empty() {
        return Err("--variant default: that is the board itself, pcbcraft parts BOARD".into());
    }
    let fitted = variant::apply(b, &name)?;
    if p.only.is_empty() {
        p.only = b.parts.iter().filter(|q| q.variants.iter().any(|v| v.name == name && !v.fields.is_empty())).map(|q| q.refdes.clone()).collect();
    }
    if p.only.is_empty() {
        println!("parts      {name} changes no value or field: its parts are the board's own (pcbcraft parts BOARD)");
        return Ok(true);
    }
    let mut lines = pcbcraft::parts::lines(&fitted, &p);
    println!("parts      {} different part(s) of {name} to find, policy {}", lines.len(), p.policy.name());
    for line in lines.iter_mut() {
        pcbcraft::parts::find(line, &p)?;
        match line.found.first() {
            Some(c) => println!("  {:<18} {:<14} -> {}{} {}", line.refs.join(","), line.query, if line.sure { "" } else { "? " }, c.code, c.mpn),
            None => println!("  {:<18} {:<14} -> nothing  {}", line.refs.join(","), line.query, line.note),
        }
    }
    if a.has("json") {
        println!("{}", Json::Arr(lines.iter().map(|l| l.to_json()).collect()).pretty());
    }
    if !a.has("apply") {
        return Ok(true);
    }
    let mut n = 0;
    for line in lines.iter().filter(|l| l.sure) {
        let Some(best) = line.found.first() else { continue };
        let field = if best.supplier == "DigiKey" { pcbcraft::parts::digikey::FIELD } else { "LCSC" };
        let change = Change { fields: vec![(field.to_string(), best.code.clone()), ("Supplier".into(), best.supplier.clone())], ..Default::default() };
        n += variant::set(b, doc, &name, &line.refs, &change)?.len();
    }
    if n > 0 {
        workspace::guard(path)?;
        keep_original(path, path)?;
        kicad::save(b, doc, path, &kicad::SaveOptions::default())?;
        variant::to_schematic(b, path, &[])?;
        let (nb, _) = kicad::load(path)?;
        save_point(path, "parts", &format!("{n} number(s) in variant {name}"), Json::Null, project::characterize(&nb, &drc::check(&nb)))?;
    }
    println!("parts      {n} part(s) numbered in {name} (another size than the board's footprint is not taken in a variant)");
    Ok(true)
}

fn parts_cmd(argv: &[String]) -> Result<bool, String> {
    use pcbcraft::parts::{self, PartsParams, Policy};
    let a = Args::parse(argv, &["apply", "json"])?;
    let path = a.board()?;
    let (mut b, mut doc) = kicad::load(&path)?;
    let mut p = PartsParams::default();
    if let Some(v) = a.get("policy") {
        p.policy = Policy::parse(v).ok_or("--policy: cheapest, stocked or best")?;
    }
    if let Some(v) = a.num("interval")? {
        p.interval = v.max(1.0);
    }
    p.passive_size = a.get("passive-size").map(String::from);
    p.only = a.get("only").map(|s| s.split(',').map(String::from).collect()).unwrap_or_default();
    if let Some(v) = a.get("variant") {
        return parts_of_variant(&a, &path, &mut b, &mut doc, v, p);
    }
    let mut lines = parts::lines(&b, &p);
    println!("parts      {} different parts to find, policy {}; asking at most once every {} s", lines.len(), p.policy.name(), p.interval);
    let total = lines.len();
    for (n, line) in lines.iter_mut().enumerate() {
        let asked = parts::find(line, &p)?;
        if a.has("json") {
            continue;
        }
        let refs = if line.refs.len() > 4 { format!("{} +{}", line.refs[..3].join(","), line.refs.len() - 3) } else { line.refs.join(",") };
        match line.found.first() {
            Some(c) => println!(
                "  {:>3}/{} {:<18} {:<14} -> {}{:<10} {:<24} {:<6} {:>9.4}  stock {:>9}  {}{}{}",
                n + 1,
                total,
                refs,
                if line.mpn.is_empty() { &line.query } else { &line.mpn },
                if line.sure { "" } else { "? " },
                if c.supplier == "DigiKey" { format!("DK {}", c.code) } else { c.code.clone() },
                c.mpn.chars().take(24).collect::<String>(),
                if c.basic { "basic" } else { "ext" },
                c.price,
                c.stock,
                if asked { "" } else { "(kept) " },
                if line.have.is_empty() || line.have == c.code { String::new() } else { format!("board has {} ", line.have) },
                line.note
            ),
            None => println!("  {:>3}/{} {:<18} {:<14} -> nothing  {}", n + 1, total, refs, if line.mpn.is_empty() { &line.query } else { &line.mpn }, line.note),
        }
    }
    if a.has("json") {
        println!("{}", Json::Arr(lines.iter().map(|l| l.to_json()).collect()).pretty());
    }
    let found = lines.iter().filter(|l| l.sure).count();
    let by_hand = lines.iter().filter(|l| !l.sure).count();
    println!("parts      {found} of {total} found and in stock, {by_hand} to choose by hand (marked ? or nothing)");
    if a.has("apply") {
        let project = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        let done = parts::apply(&b, &mut doc, &lines, &project);
        let routed = !b.tracks.is_empty() || !b.vias.is_empty();
        if !done.resized.is_empty() && routed && done.resized.len() <= 8 {
            // A few new footprints on a routed board: each part's nets are laid again where it
            // stands, as a move to the same place would, and the rest of the copper stays. Where
            // the larger part meets copper of other nets there, the nearest places with room are
            // tried in turn, and the first that brings no new fault is kept.
            let (mut nb, ndoc) = kicad::reparse(&doc, &path)?;
            let mut rp = route_params(&nb, &a)?;
            pcbcraft::habits::apply_route(&mut rp, &mut nb, &habit_options(&a, "route"))?;
            let faults = |x: &pcbcraft::board::Board| {
                let r = drc::check(x);
                (r.violations.iter().filter(|v| v.kind != "dangling").count(), r.missing_links())
            };
            let (was_faults, was_open) = faults(&b);
            for r in &done.resized {
                let Some(i) = nb.parts.iter().position(|q| &q.refdes == r) else { continue };
                let (at, rot) = (nb.parts[i].pos, nb.parts[i].rot);
                let mut spots = vec![(at, rot)];
                let half = nb.parts[i].body.w().min(nb.parts[i].body.h()) / 2.0;
                let room = pcbcraft::room::find(&nb, &nb.parts[i], Some(i), &pcbcraft::room::Params { near: nb.parts[i].abs_body().center(), count: 6, within: 8.0, step: 0.25, rots: vec![rot, (rot + 180.0) % 360.0, (rot + 90.0) % 360.0, (rot + 270.0) % 360.0], apart: half.max(0.25), pad: None, clear: Vec::new() });
                spots.extend(room.spots.iter().map(|s| (s.pos, s.rot)));
                let mut kept = None;
                for (k, &(to, turn)) in spots.iter().enumerate() {
                    let mut tryb = nb.clone();
                    let rep = pcbcraft::rework::move_part(&mut tryb, i, to, turn, &rp, &mut |_, _| true)?;
                    let tidy = drc::drop_dangling(&mut tryb, &rep.nets);
                    let (f, o) = faults(&tryb);
                    let good = f <= was_faults && o <= was_open;
                    if good || k + 1 == spots.len() {
                        kept = Some((tryb, rep, tidy, to, turn, good));
                        break;
                    }
                }
                let Some((tryb, rep, tidy, to, turn, good)) = kept else { continue };
                nb = tryb;
                let moved = to.dist(at) > 1e-6 || (turn - rot).abs() > 1e-6;
                println!(
                    "  resized    {r}{}: {} net(s) laid again, {} tracks taken up, {} laid{}{}",
                    if moved { format!(" moved {:.2} mm to ({:.2}, {:.2}) rot {turn}, for room", to.dist(at), to.x, to.y) } else { String::new() },
                    rep.nets.len(),
                    rep.tracks_removed,
                    rep.tracks_added,
                    if tidy > 0 { format!(", {tidy} stub(s) tidied") } else { String::new() },
                    if good { String::new() } else { "; no place near brought it in without a new fault: check names it".to_string() }
                );
                for (n, k) in &rep.open {
                    println!("  failed     {} ({} link(s))", nb.net_name(*n), k);
                }
            }
            b = nb;
            doc = ndoc;
        } else if !done.resized.is_empty() {
            // New footprints: the old tracks no longer meet the pads.
            b.drop_copper();
        }
        let out = a.out(&path)?;
        save_over(&b, &doc, &path, &out, &kicad::SaveOptions::default())?;
        println!("applied    part number written to {} parts{}", done.numbered, if done.resized.is_empty() { String::new() } else { format!(", {} footprints changed size{}", done.resized.len(), if routed && done.resized.len() <= 8 { "" } else { ": place and route again" }) });
        for n in &done.notes {
            println!("  note       {n}");
        }
        println!("wrote {}", out.display());
        if !a.has("o") {
            let (nb, _) = kicad::load(&out)?;
            save_point(&out, "parts", p.policy.name(), Json::obj(vec![("policy", p.policy.name().into())]), project::characterize(&nb, &drc::check(&nb)))?;
        }
    }
    Ok(found == total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_knows_the_options_its_help_names() {
        let route = known_options("route").unwrap();
        for o in ["link", "width", "anew", "rest", "grid", "router", "fab", "maker", "quiet"] {
            assert!(route.contains(o), "route --{o}");
        }
        // The commands that take the options of route take its choice of router with them.
        for cmd in ["explore", "probe", "move"] {
            assert!(known_options(cmd).unwrap().contains("router"), "{cmd} --router");
        }
        assert!(!route.contains("seed"), "route has no seed; place has");
        assert!(known_options("explore").unwrap().contains("seed"), "explore takes the options of place");
        assert!(known_options("release").unwrap().contains("dark-ink"), "release takes the options of mark");
        assert!(known_options("try").is_none());
        assert_eq!(edit_distance("lnk", "link"), 1);
        assert_eq!(edit_distance("pich", "pitch"), 1);
    }
}

/// One side of `schematic same`: a schematic or a board, as its netlist.
fn netlist_of(file: &Path, kicad: bool) -> Result<pcbcraft::same::Netlist, String> {
    if !file.is_file() {
        return Err(format!("{}: no such file", file.display()));
    }
    if file.extension().is_some_and(|x| x == "kicad_pcb") {
        let (b, _) = pcbcraft::kicad::load(file)?;
        Ok(pcbcraft::same::of_board(&b))
    } else {
        let root = pcbcraft::schematic::root_of(file);
        Ok(pcbcraft::same::of_schematic(&pcbcraft::schematic::load(&root, kicad)?))
    }
}

/// The folder a file is in (with the folders under it), as git has it at REV, written out to a
/// folder of its own: the file's path there.
fn file_at_rev(file: &Path, rev: &str, into: &Path) -> Result<PathBuf, String> {
    let dir = file.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let git = |args: &[&str]| -> Result<Vec<u8>, String> {
        let o = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().map_err(|e| format!("git: {e}"))?;
        if !o.status.success() {
            return Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&o.stderr).trim()));
        }
        Ok(o.stdout)
    };
    // Run in the file's folder, git archive writes that folder's paths from there.
    let tar = git(&["archive", "--format=tar", rev, "--", "."])?;
    std::fs::create_dir_all(into).map_err(|e| e.to_string())?;
    let mut child = std::process::Command::new("tar").arg("-x").arg("-C").arg(into).stdin(std::process::Stdio::piped()).spawn().map_err(|e| format!("tar: {e}"))?;
    {
        use std::io::Write;
        child.stdin.take().ok_or("tar: no input")?.write_all(&tar).map_err(|e| format!("tar: {e}"))?;
    }
    if !child.wait().map_err(|e| e.to_string())?.success() {
        return Err("tar could not write out the old files".into());
    }
    let name = file.file_name().ok_or("which file?")?;
    let old = into.join(name);
    if !old.is_file() {
        return Err(format!("{} is not in git at {rev}", file.display()));
    }
    Ok(old)
}

fn schematic_same(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json", "no-kicad", "names"])?;
    let kicad = !a.has("no-kicad");
    let names = a.has("names");
    let tmp = std::env::temp_dir().join(format!("pcbcraft-same-{}", std::process::id()));
    let (fa, fb, rev) = match (a.pos.first(), a.pos.get(1), a.get("rev")) {
        (Some(f), None, Some(rev)) => {
            let f = PathBuf::from(f);
            (file_at_rev(&f, rev, &tmp)?, f, Some(rev.to_string()))
        }
        (Some(x), Some(y), None) => (PathBuf::from(x), PathBuf::from(y), None),
        _ => return Err("pcbcraft schematic same A B, or pcbcraft schematic same FILE --rev REV".into()),
    };
    let sides = netlist_of(&fa, kicad).and_then(|na| netlist_of(&fb, kicad).map(|nb| (na, nb)));
    let _ = std::fs::remove_dir_all(&tmp);
    let (na, nb) = sides?;
    let d = pcbcraft::same::compare(&na, &nb);
    let same = d.same(names);
    if a.has("json") {
        println!("{}", d.to_json(names).write());
        return Ok(same);
    }
    let a_name = match &rev {
        Some(r) => format!("{} at {r}", fb.display()),
        None => fa.display().to_string(),
    };
    println!("A          {a_name}");
    println!("B          {}", fb.display());
    for (side, n) in [("A", &na), ("B", &nb)] {
        if !n.board_only.is_empty() {
            println!("board only {side}: {} (no symbol stands for them: not compared)", n.board_only.join(", "));
        }
    }
    for l in pcbcraft::same::lines(&d, names) {
        println!("{l}");
    }
    let renamed = if d.renamed.is_empty() { String::new() } else { format!(", {} under another name", d.renamed.len()) };
    if same {
        println!("same       the same circuit: {} parts, {} nets joining the same pins{renamed}", na.parts.len(), d.same_nets);
    } else {
        let n = d.only_a.len() + d.only_b.len() + d.values.len() + d.footprints.len() + d.pins_only_a.len() + d.pins_only_b.len() + d.nets.len() + if names { d.renamed.len() } else { 0 };
        println!("differs    {n} difference(s); {} nets the same{renamed}", d.same_nets);
    }
    Ok(same)
}

fn schematic_sheet(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json", "discard", "dry-run"])?;
    let file = a.pos.first().map(PathBuf::from).ok_or("which schematic? pcbcraft schematic sheet FILE --new NAME --parts REF,REF…, --add SHEET.kicad_sch, or --update NAME")?;
    if let Some(name) = a.get("update") {
        return schematic_sheet_update(&a, &file, name);
    }
    if a.has("discard") || a.has("dry-run") || a.get("from").is_some() {
        return Err("--from, --discard and --dry-run go with --update NAME".into());
    }
    if let Some(src) = a.get("add") {
        return schematic_sheet_add(&a, &file, Path::new(src));
    }
    let name = a.get("new").ok_or("--new NAME: the new sheet's name")?.to_string();
    let parts: Vec<String> = a.get("parts").ok_or("--parts REF,REF…: the parts that go into it")?.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    let at = match a.get("at") {
        Some(s) => {
            let v: Vec<f64> = s.split(',').map(|x| x.trim().parse::<f64>().map_err(|_| format!("--at {s}: X,Y in mm"))).collect::<Result<_, _>>()?;
            if v.len() != 2 {
                return Err(format!("--at {s}: X,Y in mm"));
            }
            Some((v[0], v[1]))
        }
        None => None,
    };
    let o = pcbcraft::schedit::SheetOptions { name, file: a.get("file").map(String::from), at };
    let done = pcbcraft::schedit::make_sheet(&file, a.get("sheet"), &parts, &o)?;
    if a.has("json") {
        let j = Json::obj(vec![
            ("file", done.file.to_string_lossy().to_string().into()),
            ("parts", Json::Arr(done.parts.iter().map(|s| s.as_str().into()).collect())),
            ("pins", Json::Arr(done.pins.iter().map(|(n, s)| Json::obj(vec![("name", n.as_str().into()), ("shape", s.as_str().into())])).collect())),
            ("renamed", Json::Arr(done.renamed.iter().map(|(x, y)| Json::obj(vec![("from", x.as_str().into()), ("to", y.as_str().into())])).collect())),
        ]);
        println!("{}", j.write());
        return Ok(true);
    }
    println!("sheet      {} with {} part(s): {}", done.file.display(), done.parts.len(), done.parts.join(", "));
    for (n, s) in &done.pins {
        println!("pin        {n} ({s})");
    }
    for l in &done.said {
        println!("{l}");
    }
    for (x, y) in &done.renamed {
        println!("name       {x} → {y}");
    }
    println!("same       the circuit is the same as before");
    println!("next       pcbcraft erc {}; pcbcraft update BOARD takes the names and paths into the board", file.display());
    Ok(true)
}

/// The sheet boxes of a sheet laid out as a block diagram (PCB-324).
fn schematic_sheets(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json", "dry-run", "layout", "no-colours", "rename"])?;
    let file = a.pos.first().map(PathBuf::from).ok_or("which schematic? pcbcraft schematic sheets FILE --layout [--sheet S] [--hub NAME] [--size W,H]")?;
    if !a.has("layout") {
        return Err("pcbcraft schematic sheets FILE --layout: the sheet boxes as a block diagram (pcbcraft schematic FILE lists the sheets)".into());
    }
    let size = match a.get("size") {
        Some(s) => {
            let v: Vec<f64> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if v.len() != 2 || v.iter().any(|x| *x <= 0.0) {
                return Err(format!("--size {s}: W,H in mm"));
            }
            Some((v[0], v[1]))
        }
        None => None,
    };
    let write = !a.has("dry-run");
    let o = pcbcraft::schedit::BoxesOptions { hub: a.get("hub").map(String::from), size, colours: !a.has("no-colours"), rename: a.has("rename"), write };
    let done = pcbcraft::schedit::lay_out_boxes(&file, a.get("sheet"), &o)?;
    if a.has("json") {
        println!(
            "{}",
            Json::obj(vec![
                ("hub", done.hub.as_str().into()),
                ("size", Json::Arr(vec![done.size.0.into(), done.size.1.into()])),
                ("places", Json::Arr(done.places.iter().map(|(b, p)| Json::obj(vec![("sheet", b.as_str().into()), ("place", p.as_str().into())])).collect())),
                ("links", Json::Arr(done.links.iter().map(|(x, y, n)| Json::obj(vec![("a", x.as_str().into()), ("b", y.as_str().into()), ("nets", (*n).into())])).collect())),
                ("named", Json::Arr(done.named.iter().map(|s| s.as_str().into()).collect())),
                ("renamed", Json::Arr(done.renamed.iter().map(|(x, y)| Json::Arr(vec![x.as_str().into(), y.as_str().into()])).collect())),
                ("written", write.into()),
            ])
            .write()
        );
        return Ok(true);
    }
    for (b, p) in &done.places {
        println!("box        {b}: {p}");
    }
    for (x, y, n) in &done.links {
        println!("link       {x} - {y}: {n} net(s)");
    }
    println!("size       every box {} × {} mm", done.size.0, done.size.1);
    if !done.named.is_empty() {
        println!("named      {}", done.named.join(", "));
    }
    for l in &done.said {
        println!("{l}");
    }
    for (x, y) in &done.renamed {
        println!("name       {x} → {y}");
    }
    println!("same       the circuit is the same as before");
    if !write {
        println!("dry run    nothing written");
    } else {
        println!("next       pcbcraft schematic check {}; pcbcraft update BOARD when names changed", file.display());
    }
    Ok(true)
}

/// `--nets PORT=NET,…`.
fn port_nets(a: &Args) -> Result<Vec<(String, String)>, String> {
    let mut nets = Vec::new();
    for pair in a.get("nets").unwrap_or("").split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (port, net) = pair.split_once('=').ok_or_else(|| format!("--nets {pair}: PORT=NET"))?;
        nets.push((port.trim().to_string(), net.trim().to_string()));
    }
    Ok(nets)
}

/// `schematic sheet FILE --update NAME`: a sheet taken in with --add brought up to its original.
fn schematic_sheet_update(a: &Args, file: &Path, name: &str) -> Result<bool, String> {
    if ["new", "parts", "add", "at", "name"].iter().any(|k| a.get(k).is_some()) {
        return Err("--update NAME brings a sheet that is here up to date: --from, --nets, --sheet, --discard and --dry-run go with it".into());
    }
    let dry = a.has("dry-run");
    let o = pcbcraft::schedit::UpdateSheetOptions { from: a.get("from").map(PathBuf::from), nets: port_nets(a)?, discard: a.has("discard"), dry_run: dry };
    let d = pcbcraft::schedit::update_sheet(file, a.get("sheet"), name, &o)?;
    let version = |v: &Option<String>| v.as_deref().map(Json::from).unwrap_or(Json::Null);
    if a.has("json") {
        let strs = |v: &[String]| Json::Arr(v.iter().map(|s| s.as_str().into()).collect());
        let settings = |v: &[pcbcraft::schedit::Setting]| Json::Arr(v.iter().map(|s| Json::obj(vec![("part", s.part.as_str().into()), ("key", s.key.as_str().into()), ("was", s.was.as_str().into()), ("is", s.is.as_str().into()), ("original", version(&s.theirs))])).collect());
        println!(
            "{}",
            Json::obj(vec![
                ("name", d.name.as_str().into()),
                ("file", d.file.to_string_lossy().to_string().into()),
                ("from", d.source_file.to_string_lossy().to_string().into()),
                ("current", d.current.into()),
                ("written", (!dry && !d.current).into()),
                ("source", d.source.as_str().into()),
                ("source_sha256", d.sha256.as_str().into()),
                ("was_version", version(&d.was_version)),
                ("source_version", version(&d.version)),
                ("parts", d.parts.into()),
                ("original_found", d.base.into()),
                ("added", Json::Arr(d.added.iter().map(|(x, y)| Json::obj(vec![("from", x.as_str().into()), ("to", y.as_str().into())])).collect())),
                ("removed", strs(&d.removed)),
                ("pins_new", Json::Arr(d.pins_new.iter().map(|(n, s, net)| Json::obj(vec![("name", n.as_str().into()), ("shape", s.as_str().into()), ("net", version(net))])).collect())),
                ("pins_gone", Json::Arr(d.pins_gone.iter().map(|(n, net)| Json::obj(vec![("name", n.as_str().into()), ("net", net.as_str().into())])).collect())),
                ("kept", settings(&d.kept)),
                ("set", settings(&d.set)),
                ("lost", strs(&d.lost)),
                ("circuit", d.diff.to_json(false)),
                ("said", strs(&d.said)),
            ])
            .write()
        );
        return Ok(true);
    }
    let from = |v: &Option<String>| v.clone().unwrap_or_else(|| "no version".into());
    if d.current {
        println!("sheet      {} is as its original is now ({}, {}): nothing to do", d.name, d.source_file.display(), from(&d.version));
        return Ok(true);
    }
    println!("sheet      {} from {}: {} → {} ({} parts)", d.file.file_name().unwrap_or_default().to_string_lossy(), d.source_file.display(), from(&d.was_version), from(&d.version), d.parts);
    for (x, y) in &d.added {
        println!("new        {y}{}", if x == y { String::new() } else { format!(" ({x} in the original)") });
    }
    if !d.removed.is_empty() {
        println!("gone       {}", d.removed.join(", "));
    }
    for (n, s, net) in &d.pins_new {
        println!("pin new    {n} ({s}){}", net.as_ref().map(|x| format!(" → {x}")).unwrap_or_default());
    }
    for (n, net) in &d.pins_gone {
        println!("pin gone   {n}{}", if net.is_empty() { String::new() } else { format!(" (it was on {net})") });
    }
    let word = |s: &str| if s.is_empty() { "nothing".to_string() } else { s.to_string() };
    for s in &d.set {
        println!("set        {} {}: {} → {}", s.part, s.key, word(&s.was), word(&s.is));
    }
    // Fields the original leaves empty (part numbers) are many: a line for each field.
    let mut filled: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
    for s in &d.kept {
        if s.was.is_empty() && s.theirs.is_none() {
            filled.entry(s.key.as_str()).or_default().push(s.part.as_str());
            continue;
        }
        let both = s.theirs.as_ref().map(|t| format!("; changed there too, to {}", word(t))).unwrap_or_default();
        println!("kept       {} {}: {} (the original had {}{both})", s.part, s.key, word(&s.is), word(&s.was));
    }
    for (key, parts) in &filled {
        println!("kept       {key} of {} (the original has none)", parts.join(", "));
    }
    for l in &d.lost {
        println!("let go     {l}");
    }
    for l in &d.said {
        println!("{l}");
    }
    let circuit = pcbcraft::same::lines(&d.diff, false);
    if circuit.is_empty() {
        println!("same       the circuit is the same as before");
    } else {
        println!("circuit    A before, B after:");
        for l in circuit {
            println!("{l}");
        }
    }
    let open: Vec<&str> = d.pins_new.iter().filter(|p| p.2.is_none()).map(|p| p.0.as_str()).collect();
    if !open.is_empty() {
        println!("open       {}: --nets PORT=NET, or pcbcraft schematic connect", open.join(", "));
    }
    if dry {
        println!("dry run    nothing written");
    } else {
        println!("next       pcbcraft schematic check {}; pcbcraft update BOARD takes it into the board", file.display());
    }
    Ok(true)
}

/// `schematic sheet FILE --add SHEET.kicad_sch`: a sheet drawn elsewhere taken in as a copy.
fn schematic_sheet_add(a: &Args, file: &Path, src: &Path) -> Result<bool, String> {
    if a.get("new").is_some() || a.get("parts").is_some() {
        return Err("--add takes a sheet in; --new NAME --parts makes one of parts drawn here: one of the two".into());
    }
    let at = match a.get("at") {
        Some(s) => {
            let v: Vec<f64> = s.split(',').map(|x| x.trim().parse::<f64>().map_err(|_| format!("--at {s}: X,Y in mm"))).collect::<Result<_, _>>()?;
            if v.len() != 2 {
                return Err(format!("--at {s}: X,Y in mm"));
            }
            Some((v[0], v[1]))
        }
        None => None,
    };
    let nets = port_nets(a)?;
    let o = pcbcraft::schedit::AddSheetOptions { name: a.get("name").map(String::from), at, nets };
    let done = pcbcraft::schedit::add_sheet(file, a.get("sheet"), src, &o)?;
    let open: Vec<&str> = done.pins.iter().filter(|p| p.2.is_none()).map(|p| p.0.as_str()).collect();
    if a.has("json") {
        let mut v = vec![
            ("name", done.name.as_str().into()),
            ("file", done.file.to_string_lossy().to_string().into()),
            ("from", done.source_file.to_string_lossy().to_string().into()),
            ("parts", done.parts.into()),
            ("pins", Json::Arr(done.pins.iter().map(|(n, s, net)| Json::obj(vec![("name", n.as_str().into()), ("shape", s.as_str().into()), ("net", net.as_deref().map(Json::from).unwrap_or(Json::Null))])).collect())),
            ("refs", Json::Arr(done.refs.iter().map(|(x, y)| Json::obj(vec![("from", x.as_str().into()), ("to", y.as_str().into())])).collect())),
            ("source", done.source.as_str().into()),
            ("source_sha256", done.sha256.as_str().into()),
            ("open", Json::Arr(open.iter().map(|s| (*s).into()).collect())),
        ];
        if let Some(ver) = &done.version {
            v.push(("source_version", ver.as_str().into()));
        }
        println!("{}", Json::obj(v).write());
        return Ok(true);
    }
    println!("sheet      {} from {} ({} parts)", done.file.file_name().unwrap_or_default().to_string_lossy(), done.source_file.display(), done.parts);
    for (n, s, net) in &done.pins {
        match net {
            Some(net) => println!("pin        {n} ({s}) → {net}"),
            None => println!("pin        {n} ({s})"),
        }
    }
    for (x, y) in &done.refs {
        println!("ref        {x} → {y}");
    }
    for l in &done.said {
        println!("{l}");
    }
    println!("source     {}", done.source);
    println!("sha256     {}", done.sha256);
    if let Some(ver) = &done.version {
        println!("version    {ver}");
    }
    if !open.is_empty() {
        println!("open       {}", open.join(", "));
    }
    println!("next       pcbcraft erc {}; pcbcraft update BOARD", file.display());
    Ok(true)
}

fn schematic_layout(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json", "dry-run", "no-edges"])?;
    let file = a.pos.first().map(PathBuf::from).ok_or("which schematic? pcbcraft schematic layout FILE [--sheet S] [--paper A4]")?;
    let write = !a.has("dry-run");
    let max = match a.get("max") {
        Some(m) => m.parse::<f64>().map_err(|_| format!("--max {m}: a length in mm"))?,
        None => 127.0,
    };
    let done = pcbcraft::schedit::layout(&file, a.get("sheet"), a.get("paper"), !a.has("no-edges"), max, write)?;
    if a.has("json") {
        let strs = |v: &[String]| Json::Arr(v.iter().map(|s| s.as_str().into()).collect());
        println!(
            "{}",
            Json::obj(vec![
                ("paper", done.paper.1.as_str().into()),
                ("paper_was", done.paper.0.as_str().into()),
                ("moved", Json::Arr(vec![done.moved.0.into(), done.moved.1.into()])),
                ("ports", strs(&done.ports)),
                ("stayed", strs(&done.stayed)),
                ("apart", strs(&done.apart)),
                ("written", write.into()),
            ])
            .write()
        );
        return Ok(true);
    }
    for p in &done.ports {
        println!("port       {p}");
    }
    for p in &done.stayed {
        println!("stayed     {p}");
    }
    for p in &done.apart {
        println!("apart      {p}");
    }
    if done.paper.0 != done.paper.1 {
        println!("paper      {} (was {})", done.paper.1, done.paper.0);
    } else {
        println!("paper      {}", done.paper.1);
    }
    println!("moved      {}, {} mm{}", pcbcraft::schedit::fmt(done.moved.0), pcbcraft::schedit::fmt(done.moved.1), if write { "" } else { " (--dry-run: nothing written)" });
    Ok(true)
}

fn schematic_rewire(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json", "dry-run"])?;
    let file = a.pos.first().map(PathBuf::from).ok_or("which schematic? pcbcraft schematic rewire FILE [--sheet S] [--nets A,B] [--max MM]")?;
    let write = !a.has("dry-run");
    let only: Vec<String> = a.get("nets").map(|s| s.split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect()).unwrap_or_default();
    let max = match a.get("max") {
        Some(m) => m.parse::<f64>().map_err(|_| format!("--max {m}: a length in mm"))?,
        None => 50.8,
    };
    let done = pcbcraft::schedit::rewire(&file, a.get("sheet"), &only, max, write)?;
    if a.has("json") {
        let nets = Json::Arr(done.nets.iter().map(|(n, w, l)| Json::obj(vec![("net", n.as_str().into()), ("wires", (*w as f64).into()), ("labels_taken", (*l as f64).into())])).collect());
        let left = Json::Arr(done.left.iter().map(|s| s.as_str().into()).collect());
        println!("{}", Json::obj(vec![("nets", nets), ("left", left), ("written", (write && !done.nets.is_empty()).into())]).write());
        return Ok(true);
    }
    let word = if write { "wired     " } else { "would wire" };
    for (n, w, l) in &done.nets {
        println!("{word} {n}: {w} wire(s) for {l} label(s)");
    }
    for l in &done.left {
        println!("left       {l}");
    }
    if done.nets.is_empty() {
        println!("rewire     no two labels of a net on this sheet can be joined by a clear wire");
    } else if !write {
        println!("rewire     --dry-run: nothing written");
    }
    Ok(true)
}

fn schematic_snap(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json", "dry-run"])?;
    let file = a.pos.first().map(PathBuf::from).ok_or("which schematic? pcbcraft schematic snap FILE [--sheet S] [--grid MM] [--dry-run]")?;
    let write = !a.has("dry-run");
    // The sheet named, or the file and every sheet below it: each file once, however often used.
    let files = match a.get("sheet") {
        Some(_) => vec![(String::new(), file.clone())],
        None => pcbcraft::schedit::sheet_files(&file)?,
    };
    // To the thousandth: what is off the grid is off it by a quarter of a millimetre or less.
    let mm = |v: f64| {
        let t = format!("{v:.3}");
        t.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    let many = files.len() > 1;
    let (mut total, mut clean, mut grid) = (0, true, 0.0);
    let mut sheets: Vec<Json> = Vec::new();
    for (name, f) in &files {
        let sheet = if many { None } else { a.get("sheet") };
        let done = pcbcraft::schedit::to_grid(f, sheet, a.num("grid")?, write)?;
        grid = done.grid;
        total += done.moved.len();
        clean &= done.left.is_empty();
        let shown = f.file_name().unwrap_or_default().to_string_lossy().to_string();
        if a.has("json") {
            let pt = |p: (f64, f64)| Json::Arr(vec![p.0.into(), p.1.into()]);
            let moved = Json::Arr(done.moved.iter().map(|o| Json::obj(vec![("what", o.what.as_str().into()), ("from", pt(o.from)), ("to", pt(o.to))])).collect());
            let left = Json::Arr(done.left.iter().map(|s| s.as_str().into()).collect());
            sheets.push(Json::obj(vec![("sheet", name.as_str().into()), ("file", shown.as_str().into()), ("off_grid", moved), ("left", left), ("written", (write && !done.moved.is_empty()).into())]));
            continue;
        }
        if many && (!done.moved.is_empty() || !done.left.is_empty()) {
            println!("sheet      {} ({shown})", if name.is_empty() { "the top sheet" } else { name.as_str() });
        }
        let word = if write { "moved     " } else { "off grid  " };
        for o in &done.moved {
            println!("{word} {} at ({}, {}) → ({}, {})", o.what, mm(o.from.0), mm(o.from.1), mm(o.to.0), mm(o.to.1));
        }
        for l in &done.left {
            println!("left       {l}");
        }
        if write && !done.moved.is_empty() {
            println!("wrote {}", f.display());
        }
    }
    if a.has("json") {
        println!("{}", Json::obj(vec![("grid", grid.into()), ("off_grid", (total as f64).into()), ("sheets", Json::Arr(sheets))]).write());
        return Ok(clean && (write || total == 0));
    }
    let g = mm(grid);
    let where_ = if many { format!(" on the {} sheets", files.len()) } else { String::new() };
    if total == 0 {
        println!("snap       everything that joins stands on the {g} mm grid{where_}");
    } else if write {
        println!("snap       {total} thing(s) moved onto the {g} mm grid{where_}; the circuit is the same as it was");
    } else {
        println!("snap       {total} thing(s) off the {g} mm grid{where_}; --dry-run: nothing written");
    }
    Ok(clean && (write || total == 0))
}

/// Everything that is looked at after a sheet was drawn or tidied by hand, in one run: KiCad's
/// electrical check, the circuit against the board's, the grid, wires across each other, wires
/// through parts and labels, labels and texts on each other. Each thing found with its place.
fn schematic_check(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json", "no-kicad"])?;
    let file = a.pos.first().map(PathBuf::from).ok_or("which schematic? pcbcraft schematic check FILE [BOARD] [--sheet S]")?;
    if !file.is_file() {
        return Err(format!("{}: no such file", file.display()));
    }
    let board = a.pos.get(1).map(PathBuf::from);
    let kicad = !a.has("no-kicad");
    let root = pcbcraft::schematic::root_of(&file);
    let sch = pcbcraft::schematic::load(&root, false)?;
    let only = a.get("sheet");
    let files: Vec<(String, PathBuf)> = pcbcraft::schedit::sheet_files(&root)?.into_iter().filter(|(n, _)| only.is_none_or(|o| o == n || (n.is_empty() && o == "/"))).collect();
    if files.is_empty() {
        return Err(format!("no sheet named {}: {}", only.unwrap_or(""), sch.sheets.iter().map(|s| if s.names.is_empty() { "/".to_string() } else { s.names.join("/") }).collect::<Vec<_>>().join(", ")));
    }
    let named = |n: &str| if n.is_empty() { "top".to_string() } else { n.to_string() };
    let pt = |p: (f64, f64)| format!("({}, {})", pcbcraft::schedit::fmt(p.0), pcbcraft::schedit::fmt(p.1));
    // To the thousandth: what is off the grid is off it by a quarter of a millimetre or less.
    let fine = |p: (f64, f64)| {
        let t = |v: f64| format!("{v:.3}").trim_end_matches('0').trim_end_matches('.').to_string();
        format!("({}, {})", t(p.0), t(p.1))
    };

    // kind, sheet, what, place.
    let mut found: Vec<(&str, String, String, (f64, f64))> = Vec::new();
    // Wires that turn more than once: said, not counted as something wrong.
    let mut bends: Vec<(String, String, (f64, f64))> = Vec::new();
    // Pins on a line where it branches: said, not counted.
    let mut tees: Vec<(String, String, (f64, f64))> = Vec::new();
    let mut grid = 0.0;
    for (name, f) in &files {
        let g = pcbcraft::schedit::to_grid(f, None, a.num("grid")?, false)?;
        grid = g.grid;
        found.extend(g.moved.iter().map(|o| ("off grid", named(name), o.what.clone(), o.from)));
        let d = pcbcraft::schedit::open(f, None)?;
        found.extend(d.wires_through().into_iter().map(|x| ("through", named(name), x.what, x.at)));
        found.extend(d.parts_on_each_other().into_iter().map(|x| ("through", named(name), x.what, x.at)));
        found.extend(d.pins_off_wires().into_iter().map(|x| ("loose", named(name), x.what, x.at)));
        tees.extend(d.pins_on_lines().into_iter().map(|x| (named(name), x.what, x.at)));
        found.extend(d.dots_missing().into_iter().map(|at| ("dot", named(name), "three or more lines join with no dot".to_string(), at)));
        bends.extend(d.bends().into_iter().map(|x| (named(name), x.what, x.at)));
        if kicad {
            // As KiCad draws them: every text, the labels among them, to the stroke.
            let t = pcbcraft::schedit::tidy(f, None, false)?;
            found.extend(t.found.into_iter().map(|(what, at)| ("text", named(name), what, at)));
        } else {
            found.extend(d.labels_on_each_other().into_iter().map(|(x, y, at)| ("on top", named(name), format!("the labels {x} and {y} lie on each other"), at)));
        }
    }
    for (sheet, at, x, y) in pcbcraft::schematic::crossings(&sch) {
        if files.iter().any(|(n, _)| *n == sheet) {
            let short = |n: &str| n.rsplit('/').next().unwrap_or(n).to_string();
            found.push(("cross", named(&sheet), format!("wires of {} and {} cross", short(&x), short(&y)), at));
        }
    }
    if !kicad {
        // KiCad's check names the open pins; without it they are named here.
        for (sheet, r, p) in pcbcraft::schematic::loose_pins(&sch) {
            let at = sch.sheets.iter().filter(|s| s.names.join("/") == sheet).flat_map(|s| &s.symbols).filter(|y| y.reference == r).flat_map(|y| &y.pins).find(|q| q.number == p).map(|q| (q.x, q.y));
            if let (Some(at), true) = (at, files.iter().any(|(n, _)| *n == sheet)) {
                found.push(("open", named(&sheet), format!("{r}.{p} has nothing at it"), at));
            }
        }
    }
    let erc = if kicad { Some(pcbcraft::import::erc(&root)?) } else { None };
    let same = match &board {
        Some(b) => {
            let (na, nb) = (netlist_of(&root, kicad)?, netlist_of(b, kicad)?);
            let d = pcbcraft::same::compare(&na, &nb);
            Some((d.same(false), pcbcraft::same::lines(&d, false), na.parts.len(), d.same_nets))
        }
        None => None,
    };
    let errors = erc.as_ref().map(|e| e.errors.len()).unwrap_or(0);
    let differs = same.as_ref().is_some_and(|s| !s.0);
    let clean = errors == 0 && !differs && found.is_empty();

    if a.has("json") {
        let strs = |v: &[String]| Json::Arr(v.iter().map(|s| s.as_str().into()).collect());
        let mut j = vec![
            ("clean", clean.into()),
            ("grid", grid.into()),
            ("sheets", Json::Arr(files.iter().map(|(n, _)| named(n).as_str().into()).collect())),
            ("found", Json::Arr(found.iter().map(|(k, sh, what, at)| Json::obj(vec![("kind", (*k).into()), ("sheet", sh.as_str().into()), ("what", what.as_str().into()), ("at", Json::Arr(vec![at.0.into(), at.1.into()]))])).collect())),
            ("bends", Json::Arr(bends.iter().map(|(sh, what, at)| Json::obj(vec![("sheet", sh.as_str().into()), ("what", what.as_str().into()), ("at", Json::Arr(vec![at.0.into(), at.1.into()]))])).collect())),
            ("branches", Json::Arr(tees.iter().map(|(sh, what, at)| Json::obj(vec![("sheet", sh.as_str().into()), ("what", what.as_str().into()), ("at", Json::Arr(vec![at.0.into(), at.1.into()]))])).collect())),
        ];
        if let Some(e) = &erc {
            j.push(("erc", Json::obj(vec![("errors", strs(&e.errors)), ("warnings", strs(&e.warned))])));
        }
        if let Some((ok, lines, _, _)) = &same {
            j.push(("same", Json::obj(vec![("same", (*ok).into()), ("lines", strs(lines))])));
        }
        println!("{}", Json::obj(j).write());
        return Ok(clean);
    }

    match &erc {
        Some(e) => {
            println!("erc        {} error(s), {} warning(s)", e.errors.len(), e.warnings);
            for l in &e.errors {
                println!("  error    {l}");
            }
            for l in &e.warned {
                println!("  warning  {l}");
            }
        }
        None => println!("erc        not run (--no-kicad)"),
    }
    match (&same, &board) {
        (Some((ok, lines, parts, nets)), Some(b)) => {
            let name = b.file_name().unwrap_or_default().to_string_lossy();
            if *ok {
                println!("same       the same circuit as {name}: {parts} parts, {nets} nets joining the same pins");
            } else {
                println!("same       not the circuit of {name}:");
                for l in lines {
                    println!("  {l}");
                }
            }
        }
        _ => println!("same       no board named: pcbcraft schematic check FILE BOARD compares the circuit with the board's"),
    }
    let g = format!("{grid:.3}").trim_end_matches('0').trim_end_matches('.').to_string();
    let heads: [(&str, &str, String, String); 8] = [
        ("off grid", "grid", format!("everything that joins stands on the {g} mm grid"), format!("off the {g} mm grid (pcbcraft schematic snap FILE puts them back)")),
        ("cross", "crossings", "no wires across each other".into(), "place(s) where wires of two nets cross".into()),
        ("through", "through", "no wire through a part or over a label, no part on another".into(), "wire(s) through a part or over a label, or part(s) on each other".into()),
        ("on top", "labels", "no labels on each other".into(), "label(s) on another, by a rough measure of their names".into()),
        ("text", "texts", "every text and label clear of the others, the parts and the wires".into(), "text(s) or label(s) over something (pcbcraft schematic tidy FILE moves references and values clear)".into()),
        ("open", "pins", "every pin joined or flagged".into(), "pin(s) with nothing at them".into()),
        ("dot", "dots", "a dot at every join of three or more lines".into(), "join(s) of three or more lines with no dot (pcbcraft schematic snap FILE, or any change pcbcraft makes to the sheet, puts them in)".into()),
        ("loose", "moved off", "no pin stands loose beside the free end of a wire".into(), "pin(s) loose beside the free end of a wire, as if moved off it".into()),
    ];
    for (kind, head, none, some) in &heads {
        // Texts are measured from KiCad's drawing; without it the labels are by a rough measure,
        // and the open pins, which KiCad's check would name, are named here.
        if (*kind == "text") != kicad && matches!(*kind, "text" | "on top" | "open") {
            if *kind == "text" {
                println!("texts      not looked at (--no-kicad): KiCad draws them");
            }
            continue;
        }
        let these: Vec<_> = found.iter().filter(|f| f.0 == *kind).collect();
        if these.is_empty() {
            println!("{head:<10} {none}");
            continue;
        }
        println!("{head:<10} {} {some}", these.len());
        for (_, sheet, what, at) in these {
            println!("  {kind:<8} {sheet}: {what} at {}", if *kind == "off grid" { fine(*at) } else { pt(*at) });
        }
    }
    if bends.is_empty() {
        println!("bends      every wire runs straight or with one corner from one thing to the next");
    } else {
        println!("bends      {} wire(s) that turn more than once on the way (not counted as wrong: a part moved in line makes each straight)", bends.len());
        for (sheet, what, at) in &bends {
            println!("  bend     {sheet}: {what}, first at {}", pt(*at));
        }
    }
    if tees.is_empty() {
        println!("branches   every part leaves a line by a short wire from a dot");
    } else {
        println!("branches   {} pin(s) on a line where it branches (not counted as wrong: a short wire from the dot to the pin reads better)", tees.len());
        for (sheet, what, at) in &tees {
            println!("  branch   {sheet}: {what} at {}", pt(*at));
        }
    }
    let on = if files.len() == 1 { format!("the sheet {}", named(&files[0].0)) } else { format!("the {} sheets", files.len()) };
    if clean {
        println!("check      nothing found on {on}");
    } else {
        let n = errors + found.len() + usize::from(differs);
        println!("check      {n} thing(s) found on {on}{}", if differs { ", the circuit differs from the board's" } else { "" });
    }
    Ok(clean)
}

fn schematic_tidy(argv: &[String]) -> Result<bool, String> {
    let a = Args::parse(argv, &["json", "dry-run"])?;
    let file = a.pos.first().map(PathBuf::from).ok_or("which schematic? pcbcraft schematic tidy FILE [--sheet S]")?;
    let write = !a.has("dry-run");
    let done = pcbcraft::schedit::tidy(&file, a.get("sheet"), write)?;
    if a.has("json") {
        let strs = |v: &[String]| Json::Arr(v.iter().map(|s| s.as_str().into()).collect());
        println!("{}", Json::obj(vec![("moved", strs(&done.moved)), ("left", strs(&done.left)), ("written", (write && !done.moved.is_empty()).into())]).write());
        return Ok(done.left.is_empty());
    }
    let word = if write { "moved     " } else { "would move" };
    for m in &done.moved {
        println!("{word} {m}");
    }
    for l in &done.left {
        println!("left       {l}");
    }
    if done.moved.is_empty() && done.left.is_empty() {
        println!("tidy       no text lies over another, a part or a wire");
    } else {
        println!("tidy       {} text(s) {}, {} collision(s) left", done.moved.len(), if write { "moved" } else { "to move (--dry-run: nothing written)" }, done.left.len());
    }
    Ok(done.left.is_empty())
}
