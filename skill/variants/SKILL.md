---
name: variants
description: Make and name the assembly variants of a KiCad board with the user, with pcbcraft variant - find out by talking which builds of the board go out (measured boards with their test header, a cheaper one without the radio, a sensor with another resistor), name each one short and lasting, choose which build is the board itself (the default), say part by part what each build fits and with which value, and check that no part left out cuts a net. KiCad 10's own variants, written into the board and its schematic both. Use when the user speaks of variants, fittings, builds, options, "the same board without…", DNP or "do not populate", a cheaper or a test version of a board, or wants to rename, merge or take away a variant.
---

# Variants of a board, by talking

A variant is the same copper fitted in another way: some parts left out, some fitted only in it, some with another
value or part number. PCBCraft keeps variants as KiCad 10 does, in the board and in its schematic, so KiCad shows
and changes them too. Here the user says what the builds are; you turn that into names and ticks.

Do it as a short conversation, not a form. The user knows their builds by what they are for, not by references.

## 1. What is there now

```
pcbcraft variant BOARD          # the variants, the parts each fits, what each does differently
pcbcraft variant BOARD --json   # the same as a table: each part fitted or not in each, its values
```

If the board was saved by KiCad 9, say that once it holds a variant it opens only in KiCad 10, and ask before the
first one.

## 2. Which builds go out

Ask what boards are made of this design and what each is for. Listen for the differences:

- a part only some builds need: a radio, a display, a connector, a logic or test header, test loops, a second sensor;
- a part only one build has another value of: a gain resistor, a crystal load, a 0 Ω bridge in place of a filter;
- a part no build fits today (a footprint kept for later): that is the default leaving it out, not a variant.

Then choose with the user which build is **the default**: the board as it is, with no variant asked. Make it the
build ordered most, or the fullest one if they cannot say. Every other build is a variant: what it does
differently from the default, nothing more.

## 3. Names

Propose the names, the user decides. A name goes into file names (`board-r2-x-Lite-bom.csv`), the release folders
(`releases/r2/Lite/`) and a review's title, and stays as long as the board does, so:

- short, one word, letters and digits (`-` `_` `.` allowed): `Lite`, `Measured`, `Radio`, `Base`, `Pro`;
- named by what the build is for or has, not by a customer, an order or a date;
- not the default's name: the default has none, it is the board itself;
- in the language the team writes its files in; keep one language across one board's variants.

The name is not printed on the board: the label on the board or on its box tells which build it is.

## 4. Making them

```
pcbcraft variant BOARD Lite --add                       # a new variant, fitting what the default fits
pcbcraft variant BOARD Radio --add --from Lite          # a new one starting as another
pcbcraft variant BOARD Lite --set U4,C20-C23 --dnp      # left out in it
pcbcraft variant BOARD Measured --set J5,TP1-TP9 --fit  # fitted in it although the default leaves them out
pcbcraft variant BOARD Lite --set R12 --value 0R        # another value in it
pcbcraft variant BOARD Lite --set R12 --field LCSC=C21189   # its part number for that value
pcbcraft variant BOARD default --set J5,TP1-TP9 --dnp   # the board itself leaves them out
pcbcraft variant BOARD Lite --rename Base               # a better name, in both files
pcbcraft variant BOARD Old --remove                     # gone from both files
```

References take lists and ranges (`R1,R4,TP1-TP9`). After a value changes in a variant, `pcbcraft parts BOARD
--variant NAME --apply` finds part numbers for it and keeps them in the variant.

Show the user the result after each change, in their words: "Lite leaves out the radio (U4, C20–C23) and fits
R12 as 0 Ω". In VS Code the same table is **PCBCraft: Assembly variants**, a tick a part a variant: tell the user
it is there for small changes they want to make themselves.

## 5. Check

```
pcbcraft variant BOARD    # its warnings at the end
pcbcraft check BOARD      # the same warnings among the board's
```

A warning is a part left out that was a net's only way to the rest of the board: a 0 Ω bridge, a series
resistor, a ferrite between two supplies. Read each one to the user: often it is meant (the radio's supply cut
off with the radio), sometimes it is a mistake (the bridge that also carries the sensor's ground). When it is
meant, nothing needs to change; when not, fit the part in that variant or fit another in its place.

Then the variants go on with the board: `pcbcraft fab BOARD --variant all`, `pcbcraft quote BOARD --variant NAME`,
`pcbcraft review BOARD --variant NAME`, and `pcbcraft release` releases every variant with the revision.
