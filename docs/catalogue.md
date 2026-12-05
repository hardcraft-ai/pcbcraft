# The parts catalogue: plan

What PCBCraft keeps about parts, and why. Decided 5.12.2026; built in steps (PCB-140 … PCB-144).

## Two layers

**Facts about a part** are the same for everyone, and public: the package as its datasheet gives it (family, pins,
pitch, body, exposed pad), the marking printed on it, the footprint and 3D model that fit it, its lifecycle, and for
each fact where it was read (the datasheet's address and the page or table) and when. Facts are written in our own
words and measures, never copied from a datasheet. Being public, the same facts serve every organisation and
every project that uses the part: checked once, checked for all.

**An organisation's own** stays with it: which parts it prefers, the alternates it has approved, prices it paid,
stock on its shelves, needs and orders, and which of its products use which part.

Both are JSON files in git repositories: easy to read for a person and an AI, easy to start with, every change
with its history. An index built from them makes lookups quick; it is never the truth.

## Parts and generic parts

A part with a maker's number (an STM32F072C8T6, a USBLC6-4SC6) is one file.

Generic parts are not handled one by one: a 10 kΩ 1 % 0603 resistor is one generic part (kind, value, tolerance,
package, rating) with the makers' numbers that are fit for it. Any of them may be fitted; the cheapest in stock is
bought.

## Preferred

A part is preferred when the organisation says so and the facts let it:

- its package and marking are checked against the datasheet, without a conflict;
- its lifecycle is active;
- it can be had from two sources at least, or it has a drop-in alternate.

What is missing is said ("single source", "not checked"). Choosing parts for a schematic looks at preferred ones
first.

## Alternates

- **drop-in**: same package, same pins, same ratings: may be fitted on a product in production without a review.
- **pin-compatible**: same package and pins, ratings to be checked.
- **functional**: does the same job; the board changes.

The AI proposes from datasheets; a person approves.

## Products and their state

A product is a board design and its revisions. Its state is the product's, not a single board's: **dev**, **pilot**,
**prod**, **obsolete** (more may come). A release (`pcbcraft release`) keeps the bill of materials of that revision
in the catalogue, so where each part is used is known without bookkeeping.

## Watching

A scheduled refresh asks the sellers for stock, price and lifecycle (NRND, obsolete, last-time-buy date). The
risks that matter are those of parts in products in pilot or prod: obsolete or a last-time-buy near, a single
source, too little stock everywhere for a year of building. Each is a warning with the products it touches and the
approved alternates.

## The bill of materials in VS Code

The board's bill of materials as a view of its own in VS Code: a table of the lines (references, value, package,
part, marking, sources with price and stock for the number of boards, preferred and lifecycle marks), sortable and
filtered, the problems first. Buttons export it as CSV, the assembly house's files and JSON, the same as
`pcbcraft bom` writes.
