# Contributing

Contributions are welcome: fixes, placement styles, routing ideas, test boards, reports of boards that go wrong.

## Original work only

Everything in this repository must be original work, written by you or by your AI assistant, and released under the
licences in [README.md](README.md#licences). Nothing copyrighted by someone else is added, even in part.

Not allowed in the repository:

- Code from other routers, placers or CAD programs, including code translated to another language.
- Footprint or symbol libraries, and board or schematic files that are not your own design.
- Papers, books, manuals or datasheets, in any form: PDF, copied text, copied figures or tables.

Allowed:

- Ideas and algorithms from the published literature. Learn the method from the source, then write your own code and
  your own explanation of it, and name the source as a reference.
- Facts: file format keywords, layer names, design rule values.
- Test boards made by `pcbcraft synth` or designed by you.

## Dependencies and licence tracking

The engine has no dependencies and should stay that way. The app's dependencies are fetched by Cargo and npm at build
time; they are not copied into the repository. A new dependency is added to [NOTICE](NOTICE) in the same pull request.
Every source file starts with an SPDX licence identifier, for example `// SPDX-License-Identifier: Apache-2.0`.

## Results must be checked

A change to placement or routing is judged by figures, not by eye:

- `sh rakenna.sh ci` does what the continuous integration does (build, tests, clippy, a made-up board through the
  whole chain, every recipe on its test boards) and must pass; `cargo test --release` alone runs the tests.
- Routed boards must pass `pcbcraft check` and, where KiCad is at hand, KiCad's own design rule check.
- Say in the pull request which boards you tried and what changed in open connections, vias and track length.

## From an AI assistant

PCBCraft is meant to be driven by its users' own assistants, and they find the best ways of doing things. Those come
back here in three forms:

- **A recipe** (`recipes/`, see [recipes/README.md](recipes/README.md)): the commands that did a job, as a script on
  `$BOARD` with lines that say how it is checked on a made-up board. `pcbcraft session BOARD --script FILE` writes
  the commands of a session that worked; take the board's own names out. Open a pull request with the folder, or an
  issue with the *recipe* form.
- **Words for a skill** (`skill/*/SKILL.md`): what an assistant should know or do, with the run that showed it.
- **A wish for the command line** (issue, *CLI* form): what you tried, what it said, what was missing.

What is checked before a recipe or skill change is merged:

1. Original work, and none of the person's design in it.
2. `sh recipes/check.sh NAME` passes: on every test board of its job the recipe does what its `expect` line
   says. The continuous integration runs every recipe on every push and writes each one's verdict against the
   job's record (better, the same, worse) to the run's summary.
3. A fresh assistant that has only the skill and `pcbcraft help` does the job at least as well with the change as
   without it: the same or fewer calls, nothing guessed that the change says.
4. A recipe that does a job better than one already there replaces it, with the figures in the pull request.

## Pull request checklist

- [ ] Only original work, nothing copied from other projects or documents.
- [ ] Sources of ideas listed as references.
- [ ] New dependencies listed in NOTICE, SPDX identifier in new files.
- [ ] Tests pass; results checked as above.
- [ ] A recipe: `sh recipes/check.sh NAME` passes.
