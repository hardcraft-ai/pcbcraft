---
name: sourcing
description: Keep the user's catalogue of preferred electronic parts with pcbcraft sourcing - add a part from a link to a seller's or maker's page or from a part number, compare what DigiKey and JLCPCB offer and what it costs, follow price and stock over time, and keep count of the pieces on the shelf. Use when the user pastes a link to a part, asks to add a part to the catalogue or the preferred parts, asks what a part costs or where it is in stock, asks what is on the shelf or where a bag of parts is, or has received or used parts.
---

# Sourcing: the user's own parts catalogue

The catalogue is bookkeeping: `pcbcraft sourcing` reads the sellers, keeps every offer and how it changed, and counts
the pieces on the shelf. Choosing a part is yours and the user's: which maker's number a page means, whether a
cheaper part really is the same, whether a part is fit for the board. Nothing in the tool knows that.

There is one catalogue per organisation (`pcbcraft sourcing orgs`). Work in the one the board belongs to, `--org NAME`
when there are several. A part may be copied from the user's own catalogue to an organisation's, never the other
way without the user saying so: the organisation's parts are its own.

## 1. A part from a link

```sh
pcbcraft sourcing add "https://www.digikey.fi/en/products/detail/<maker>/<number>/<id>"
pcbcraft sourcing add C1525                     # a JLCPCB / LCSC code
pcbcraft sourcing add TPS62840DLCR --note "buck for the sensor board"
```

DigiKey, Mouser, Farnell, LCSC and JLCPCB links are read as they are. The sellers that can be asked (now DigiKey and
JLCPCB) are asked by the maker's number, and every offer is kept. Show the user what each seller said.

A maker's own page (or any other page) carries no number the tool can read. Open the page, find the exact orderable
number (with its package and packing suffix, not the family name), confirm it with the user when the page lists
several, and add it with the link: `pcbcraft sourcing add URL --mpn NUMBER --maker NAME`.

The same part added again gets the new link and offers; it does not become a second part.

## 2. Look at it

```sh
pcbcraft sourcing list [WORD] [--qty N]         # cheapest offer in stock for N pieces, own stock
pcbcraft sourcing show PART --history           # every offer, its price breaks, and how they changed
```

Prices are in each seller's own currency (JLCPCB in USD, DigiKey in what `DIGIKEY_CURRENCY` says). Say which one
when you compare; do not add up across currencies. Out of stock, NRND or Obsolete is something to tell the user,
with the alternatives you find, not a verdict.

## 3. Prices and stock over time

```sh
pcbcraft sourcing refresh [PART..]
```

Asks every seller again and writes a line to the part's history whenever price or stock changed. JLCPCB is asked
slowly on purpose (a few seconds between questions), so a large catalogue takes a while: run it in the background.

## 4. The shelf

```sh
pcbcraft sourcing stock PART --add 100 --place L03 --price 0.008 --seller digikey --order SO123
pcbcraft sourcing stock PART --take 12          # used on a board, oldest lot first
pcbcraft sourcing stock L0002 --place T1-2B-07-3
pcbcraft sourcing stock --import lots.json      # lots from another record, duplicates skipped
pcbcraft sourcing stock [WORD]
```

A place is the code on the box or drawer the bag is in. A lot whose place is not known shows `?`.

## Never without asking

- Changing which part is preferred, or removing a part.
- Copying a part from an organisation's catalogue anywhere else.
- Taking pieces off the shelf for a board nobody said is being built.

## Not yet

Mouser, Farnell and LCSC offers (their links are recorded with the code), symbols, footprints and 3D models for a
part, the KiCad library made from the catalogue and the `PCBCraft` field that ties a schematic symbol to a part,
and what a board needs set against what is on the shelf.
