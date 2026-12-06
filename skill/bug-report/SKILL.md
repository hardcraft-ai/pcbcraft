---
name: bug-report
description: Report a fault of pcbcraft - a crash ("pcbcraft hit a fault of its own", a panic, exit code 101), a wrong result, a refusal that makes no sense - to its makers without giving away the user's board, by reading the crash report pcbcraft wrote, trying the newest version, making the fault happen again on a small board made up for the purpose, and writing an issue the user reads and approves before it is sent. Use when pcbcraft crashes or misbehaves, the user asks to report a bug or send a crash report, or a board's owner must not share the board.
---

# Reporting a fault of pcbcraft

A board is often its owner's secret: the file, its name, the part values, net names, the layout. None of it goes
into a report unless the user says so for that board. What the makers need is where in the code it failed and a
board on which it fails, and a made-up board does as well as the real one.

## 1. What pcbcraft wrote

A crash prints

```
pcbcraft hit a fault of its own, not of the board: MESSAGE
  at src/FILE.rs:LINE, version X (commit Y)
  a report is in .../pcbcraft/crashes/crash-....txt
```

The report holds the version, the system, the command with the board's names taken out (files become
`FILE.kicad_pcb`, words that are not numbers or references become `…`), the place in the code and the backtrace.
Read it. The message itself may name a part or a net (a panic message is written by the code, and some print a
name): if it does, write that name as something neutral in the issue.

The reports are kept in `~/Library/Caches/pcbcraft/crashes` (macOS), `%LOCALAPPDATA%\pcbcraft\crashes`
(Windows), `~/.cache/pcbcraft/crashes` (Linux).

A wrong result or an odd refusal leaves no report: write down the command, what it printed and what was expected.

## 2. The newest version first

`pcbcraft version`, and the newest at https://github.com/hardcraft-ai/pcbcraft/releases. When the user's is older,
ask to update and try again: it may be mended already. Look in the open and closed issues for the same place in
the code (`gh issue list -R hardcraft-ai/pcbcraft --state all --search "FILE.rs"`).

## 3. Make it happen again on a board that can be shown

First try a piece of the user's own board with every name replaced: `pcbcraft snippet BOARD --around REF,REF -o
piece.kicad_pcb` (the board-snippet skill tells how to cut it, check that it still fails and check that nothing of
the owner is left), with `--note 'PLACE: TEXT'` on the place where it goes wrong. A real board's crowd of pads and
rules brings on faults that made-up boards miss. The user decides whether the piece may go.

When the piece may not go, or does not fail, find what in the board brings the fault on, then build the least
board that has it:

- Narrow it on a copy of the user's board, never the board itself (`-o` to a scratch file): leave out parts
  and nets, try the command on one part or one net, until the fault goes. What was last taken out is the cause.
- Then write a new board with only that, with made-up names and round numbers. A KiCad board file is text; a
  footprint needs only its pads:

  ```
  (kicad_pcb (version 20260206) (generator "pcbnew")
    (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
    (gr_rect (start 0 0) (end 30 20) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts"))
    (footprint "QFN-16" (layer "F.Cu") (at 15 10)
      (property "Reference" "U1" (at 0 -3) (layer "F.SilkS"))
      (pad "1" smd rect (at -1.45 -0.75) (size 0.8 0.25) (layers "F.Cu" "F.Mask") (net "A")))
    (via (at 13.7 9.25) (size 0.3) (drill 0.15) (layers "F.Cu" "B.Cu") (net "A")))
  ```

  `pcbcraft synth -o FILE --parts N` makes a whole made-up board when the fault needs a crowd.
- Run the same command on it. When it fails the same way (the same place in the code), that board goes with
  the report. When it does not, say in the report what the board had (in words: "vias in the pads of a
  0.4 mm QFN, with 0402 parts 0.3 mm in front of the pins") and that it did not fail on a made-up one.

## 4. The report

Write it as an issue, show it to the user in full and send it only when they agree:

```sh
gh issue create -R hardcraft-ai/pcbcraft --title "route: panic at src/route.rs:1441 with vias in QFN pads" --body-file report.md
```

The body:
- version and system;
- the command, as in the crash report;
- the place in the code and the message (names made neutral), and the backtrace's first lines from `pcbcraft::`;
- what the board had that brought it on, in words;
- the piece (`pcbcraft snippet`) or the made-up board, attached, or inline in a fenced block when it is short;
- what was expected.

Without `gh` or a GitHub account, give the user the text and the link
https://github.com/hardcraft-ai/pcbcraft/issues/new to paste it in.

## Do not

- Do not attach, paste or describe the user's own board, its file name, project name, part values or net names,
  unless the user says that this board may be shared. A piece made with `pcbcraft snippet` goes only with the
  user's yes, and its name map never.
- Do not send anything without the user's yes.
- Do not work around a crash quietly and go on: tell the user it happened and offer the report.
