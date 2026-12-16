# For an AI assistant working with this repository

PCBCraft is one working implementation and a frame to build on. The way it is meant to be used on a demanding
project: the person gives their own AI assistant this repository to read, and the assistant helps them through the
work, fits the tool to their surroundings (their board manufacturer, their part sources, their rules and taste) and
takes the board to manufacturing files. This file is for that assistant.

## Asked to set it up

When the person asks you to install PCBCraft or take it into use, follow *With Claude Code* in the README: build
and install the command, link the skills, check that git knows who they are, then take their first project in. Say
what you did and where things went. Ask before setting a workspace remote or an assistant command; neither is
needed to start.

## Read first

1. [README.md](README.md): what the tool does, the work path, what is not there yet.
2. [docs/workflow.md](docs/workflow.md): every step, and the rule behind each choice the tool makes.
   [docs/workspace.md](docs/workspace.md): where projects live, how one is taken in, branches.
3. [skill/pcbcraft/SKILL.md](skill/pcbcraft/SKILL.md): how to drive the command for a person. It says when to ask
   instead of deciding, and what never to do unasked.
4. [skill/netclasses/SKILL.md](skill/netclasses/SKILL.md): the part of the work done outside the program, with it
   as the calculator and the clerk: which nets are pairs, radio lines or supplies, and what track each needs.
5. [skill/enclosure/SKILL.md](skill/enclosure/SKILL.md): a printed box for the board, likewise done outside the
   program: you draw it in a solid modeller, the program tells you what the board asks and checks what you drew.
6. [skill/jig/SKILL.md](skill/jig/SKILL.md): a test fixture for a board. The tool lays out the probes and writes
   the pin map; what is tested, the height the board rests at and the frame are worked out with the person.
7. [skill/print/SKILL.md](skill/print/SKILL.md): printing a part on the person's own Prusa printer: material from
   what the part is for, laid on its face, sliced with the maker's profiles by name, checked for what prints in
   the air, sent over PrusaLink, logged. `skill/print/printjob.py` does it, with Python and PrusaSlicer only.
8. [skill/logic-header/SKILL.md](skill/logic-header/SKILL.md): headers a logic analyser plugs onto, for a board
   that gets no fixture: the lines chosen with the person, each pin's net and channel printed from the board's own
   data, the map of channels and nets as JSON. `skill/logic-header/logic_header.py` makes the footprint and the
   map, with Python only.
9. [skill/model-make/SKILL.md](skill/model-make/SKILL.md): a 3D model of a part made of plain shapes measured from
   the maker's drawing, in as many colours as the part comes in. `skill/model-make/model_wrl.py` writes the VRML,
   with Python only.
10. [skill/new-board/SKILL.md](skill/new-board/SKILL.md): a new board talked through before it is placed: the first
   measures (a roomy size when none is given), the checklist of what makes a board routable (area, package pitch,
   layers, widths, directions, grid, narrow passages, room round fine-pitch parts) and a check that the whole makes
   sense, with the decisions written down as notes.
11. [skill/emc/SKILL.md](skill/emc/SKILL.md): the design conditions that make a board likely to pass its EMC
   tests, gone through with the person before placing and checked after routing: what the product must meet,
   where the noise comes from and gets out, then layers and reference planes, return current, edges, clocks,
   regulators, every connector, reset lines, a radio, footprints for tuning later and room to measure, each held
   against what the command shows and written down as notes. No verdict: a test lab gives that.
   `skill/emc/emc_distances.py` works out a net's distance from the edge and its vias' from a ground via, from
   `pcbcraft scene`, with Python only.
12. `pcbcraft help`: every command and option, always up to date with the code.

## Build and check

```sh
cd engine
cargo build --release                       # the pcbcraft command; the engine has no dependencies
cargo test --release                        # unit tests and whole runs on made-up boards
cargo clippy --release -- -D warnings       # warnings are errors
```

The app is in `app/` (Tauri, plain JavaScript and three.js in `app/dist`, the commands in `app/src-tauri`);
`app/rakenna.sh` shows the build steps. KiCad 9 must be installed for everything that reads a schematic, fills zones
or writes manufacturing files; the engine calls `kicad-cli` and KiCad's Python and nothing else.

## Working for a person

- Check the schematic before anything else (`pcbcraft erc`). Do not place, route or start helpers on a board whose
  schematic the person has not accepted.
- Look before spending effort (`pcbcraft probe`), show the levels, and let the person choose. They get what they
  order: do not raise the effort on your own.
- A person's old project folders are an archive: never write to them. Take a project into the workspace
  (`pcbcraft adopt`, with `--dry-run` first for a large folder) and work on the copy. For a quick trial on one file,
  write to a scratch folder with `-o`, or point `PCBCRAFT_HOME` at a scratch folder.
- At first use, ask where their repositories are to go (their git service, or nowhere) and set it once with
  `pcbcraft home --remote`. Making a repository at the service and pushing to it is theirs to ask for.
- A person's board file is theirs. Results are kept as restore points; nothing they made is written over without a
  copy, and the app writes the file only when they save. Another layout or outline is tried on a branch
  (`pcbcraft branch`), not over the one they have.
- A result is finished when the tool's own check and KiCad's design rule check after filling the zones both pass.
  Say which of the two you ran. Do not call a board ready for manufacturing on the first alone.
- When a net stays open the tool says why: other nets in the way (more room or more effort may help), or fixed
  copper in the way (only a change to the board helps). Pass that on as it is.

## Where to fit it to another setting

| To change | Look at |
|---|---|
| Board manufacturer: limits, layer build-ups | `engine/makers/*.json`, registered in `engine/src/maker.rs` (`PROFILES`); `--maker NAME` |
| Where parts are looked up, and how one is chosen | `engine/src/parts.rs`: the policies (cheapest, stocked, best), the fields read from the schematic, the second source |
| Bill of materials, placement list, Gerbers | `engine/src/fab.rs` |
| Placement: styles, spacing, alignment | `engine/src/place.rs` (`STYLES`, `PlaceParams`) |
| Routing: layer directions, escapes, planes, costs | `engine/src/route.rs` (`RouteParams`), `engine/src/planes.rs` |
| FLUVA, the router off the grid (`--router fluva`) | `engine/src/free/` (`mod.rs` control, `search.rs`, `world.rs` the exact rules); `engine/tests/free.rs`; `docs/fluva.md` |
| Tracks moved to the middle of their gaps after routing | `engine/src/centre.rs` (`CentreParams`) |
| A change to a routed board | `engine/src/rework.rs` |
| Net classes and component classes: what is listed of a net or a part, how a class is written down | `engine/src/classes.rs`; the method in `skill/netclasses/SKILL.md` |
| Parts of different kinds placed apart | `engine/src/place.rs` (`shy`, `State::crowd`) |
| Track widths for an impedance or a current | `engine/src/calc.rs` |
| Meanders for lengths that must agree | `engine/src/tune.rs` (`TuneParams`) |
| Names on the silkscreen: sizes, gaps, where a name may go | `engine/src/silk.rs` (`SilkParams`, `plan`) |
| What a text of a footprint shows: `${REFERENCE}`, a field, the net or pin name of a pad put in | `engine/src/kicad.rs` (`shown_text`, and what is known in `parse_footprint`) |
| The ways in for a probe (logic header or test points) that `release` asks for, ground points near the corners, the colours of loops (`probe` in the workspace's settings.json) | `engine/src/access.rs` |
| Test points, guide pin holes, the fixture: probe sizes and their holes, headers, what goes into the pin map | `engine/src/testpoints.rs`, `engine/src/jig.rs` (`PROBES`, `JigParams`; `Modules` for the grid of fixture sizes); the method in `skill/jig/SKILL.md` |
| What a board says about itself: name, code, sticker frame, logo, and where they go | `engine/src/marks.rs` (`MarkParams`, `apply`), the codes in `engine/src/code2d.rs`, logos in `engine/src/svgin.rs` |
| Proofs on paper: the panels, their colours, the PDF itself | `engine/src/proof.rs` |
| The report of a board: its sections, what is told from which kind of note, the layout of the pages | `engine/src/board_report.rs` (`report`, `Subject`; note kinds in `engine/src/notes.rs` `KINDS`; written with the other papers in `engine/src/release.rs` `papers`) |
| What a person changed by hand, and the habits made of it | `engine/src/changes.rs` (`between`, `take`, `put_back`), `engine/src/habits.rs` (`OPTIONS`, `apply_route` …, `brief`, `work`, `finish_brief`, `finish`); see `docs/habits.md` |
| Spots like one put right by hand, found by their pictures; copper edits checked before they are written | `engine/src/alike.rs` (`example`, `spots_of`, `Near::picture`, `find`, `png`), `engine/src/copper.rs` (`list`, `Edit::apply`, `judge`, `judge_with`); lessons `alike::record`, `refused` |
| Drawing copper in the app, and the spots like it while you draw | `app/dist/trace.js` (`Tracer`: posture, clearance, vias, delete, hit rings), `app/src-tauri/src/lib.rs` (`copper_edit`, `hits_answer`, `hits_habit`, `Streak`) |
| Revisions and releases | `engine/src/release.rs`, tags in `engine/src/project.rs` (`release`, `working_rev`) |
| What counts as an error | `engine/src/drc.rs` |
| Trying many variants, on one machine or several | `engine/src/explore.rs`, `engine/src/share.rs`, `engine/src/probe.rs` |
| Copper pulled tight where it lies: detours, corners, entries to pads, copper laid twice | `engine/src/tighten.rs` (`chains`, `cut`, `ease`, `enter`, `twins`), the app's Optimise step in `engine/src/session.rs` (`run_optimize`); `engine/tests/tighten.rs`, `engine/tests/app_optimise.rs` |
| A flagged board made better in the machine's spare time | `engine/src/optimise.rs` (`cost`, `Weights`, `relay_order`, `take_net`, `nudges`, `Hours::room`), the work in `engine/src/main.rs` (`optimise_work`, `Bench`), the flags and the spare cores in `engine/src/service.rs` (`Flag`, `tend`, `idle_room`, `schedule`) |
| Other machines lending their cores to that work | `engine/src/lend.rs` (`run`, `check`: the words a trial may have), the daemon's side in `engine/src/service.rs` (`work_take`, `work_done`, `work_fail`, `leases`, the `/api/work` routes, `helpers.key`), the trials named by file names alone in `engine/src/main.rs` (`optimise_work`, `Client::submit_trial`); `engine/tests/lend.rs` |
| What a box is told of the board, and how a drawn box is checked | `engine/src/enclosure.rs`; the method in `skill/enclosure/SKILL.md` |
| What a way of 3D printing takes: walls, holes, sizes | `engine/makers/printing.json` |
| Reading and writing KiCad files | `engine/src/kicad.rs`, `engine/src/sexpr.rs` |
| The workspace: where it is, what a take-in sorts where and leaves behind | `engine/src/workspace.rs` (`place_of`, `skipped_file`) |
| Restore points and branches | `engine/src/project.rs` |
| The app's views and controls | `app/dist/app.js`, `view.js`, `panels.js`, `pull.js` |

Keep to the manner of the code when you change it: comments that say why, plain English, no new dependencies in the
engine, a test on a made-up board (`engine/src/synth.rs`) for anything the router or placer learns to do. Run a
change on more than one board and one placement before trusting it: `pcbcraft explore --place` with a handful of
seeds finds mistakes that a single board hides.

## Sending improvements back

When a way of doing a job worked better than the skill says, or the command line was missing something, send it
back: a recipe (`recipes/`, checked by `sh recipes/check.sh`), words for a skill, or a wish for the command line.
[CONTRIBUTING.md](CONTRIBUTING.md#from-an-ai-assistant) says how and what is checked. Ask the person first; their
board stays out of it.

## Ground rules

- Licences: code Apache-2.0, documentation CC BY 4.0. See [README.md](README.md#licences) and [NOTICE](NOTICE).
- Original work only, in this repository and in what you send back to it: no code, libraries, datasheets or board
  files from elsewhere, not even in part. See [CONTRIBUTING.md](CONTRIBUTING.md).
- A person's own designs stay with them. Do not put their boards, schematics or part lists into a fork that is
  meant to come back here; made-up boards from `pcbcraft synth` are what tests and examples use.
- Part searches ask public services slowly and keep the answers on disk. Do not speed them up or run them in
  parallel.
