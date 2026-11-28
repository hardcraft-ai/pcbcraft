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

- `cargo test --release` runs the whole chain on made-up boards and must pass.
- Routed boards must pass `pcbcraft check` and, where KiCad is at hand, KiCad's own design rule check.
- Say in the pull request which boards you tried and what changed in open connections, vias and track length.

## Pull request checklist

- [ ] Only original work, nothing copied from other projects or documents.
- [ ] Sources of ideas listed as references.
- [ ] New dependencies listed in NOTICE, SPDX identifier in new files.
- [ ] Tests pass; results checked as above.
