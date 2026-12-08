#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""A logic analyser's header on a board: the footprint that prints what each pin carries, and the
map of headers, channels and nets for whoever makes the capture.

    logic_header.py footprint OUT.kicad_mod [--from PinHeader_2x04.kicad_mod] [--chars 12]
        The 2x4 pin header of KiCad's library (found where KiCad is installed, or named with --from)
        written under the name of OUT with texts beside the pins: the net and the analyser's channel
        left of each signal pin, GND beside the other column, the port over the header. The texts name
        the footprint's fields (CH1, CH3, CH5, CH7, SALEAE) and the nets of its pads, so KiCad prints
        what the board says. Each text stands by its middle in room for the longest, so it stays
        where it is whichever way the header is turned; the courtyard is drawn round the room, so
        nothing is placed on the texts. --chars is the longest text in letters, net and channel
        ("ADC_DRDY D7" is 11).

    logic_header.py map BOARD.kicad_pcb [-o saleae.json]
        Every header of the board that has those fields: which channel is on which net. Written as
        JSON (to the file, or printed). What a person added to the file before (levels, notes, the
        decoders of a header) is kept; decoders are guessed from the nets' names where there are none.

Only Python's standard library is used.
"""
import argparse
import glob
import json
import os
import re
import sys
import uuid

SIGNAL_PINS = ("1", "3", "5", "7")
GROUND_PINS = ("2", "4", "6", "8")
PITCH = 2.54
HEIGHT = 0.8  # of the letters, mm
ADVANCE = 0.95  # room for a letter of KiCad's own face, in letter heights: its step and a little over


def spans(text, start=0):
    """The lists directly inside the list that opens at `start`: (begin, end) of each."""
    out, depth, i, quoted, begin = [], 0, start, False, None
    while i < len(text):
        c = text[i]
        if quoted:
            if c == "\\":
                i += 1
            elif c == '"':
                quoted = False
        elif c == '"':
            quoted = True
        elif c == "(":
            depth += 1
            if depth == 2:
                begin = i
        elif c == ")":
            depth -= 1
            if depth == 1:
                out.append((begin, i + 1))
            elif depth == 0:
                break
        i += 1
    return out


def head(block):
    return re.match(r"\(\s*([A-Za-z_0-9]+)", block).group(1)


def word(block, n):
    """The n-th item after the head when it is a quoted text or a bare word."""
    items = re.findall(r'"((?:[^"\\]|\\.)*)"|([^\s()"]+)', block[: block.find("(", 1) if "(" in block[1:] else len(block)])
    items = [a if a or not b else b for a, b in items]
    return items[n] if n < len(items) else ""


def kicad_header():
    """KiCad's own 2x4 header, where KiCad usually keeps its footprints."""
    name = os.path.join("Connector_PinHeader_2.54mm.pretty", "PinHeader_2x04_P2.54mm_Vertical.kicad_mod")
    places = [os.environ.get(v, "") for v in ("KICAD10_FOOTPRINT_DIR", "KICAD9_FOOTPRINT_DIR", "KICAD_FOOTPRINT_DIR")]
    places += ["/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints", "/usr/share/kicad/footprints", "/usr/local/share/kicad/footprints"]
    places += sorted(glob.glob(r"C:\Program Files\KiCad\*\share\kicad\footprints"), reverse=True)
    for p in places:
        if p and os.path.isfile(os.path.join(p, name)):
            return os.path.join(p, name)
    sys.exit("KiCad's footprint PinHeader_2x04_P2.54mm_Vertical was not found: name the file with --from")


def text_block(text, x, y, turn=0, justify=""):
    j = f"\n\t\t\t(justify {justify})" if justify else ""
    return (
        f'\t(fp_text user "{text}"\n\t\t(at {x:g} {y:g} {turn:g})\n\t\t(layer "F.SilkS")\n\t\t(uuid "{uuid.uuid4()}")\n'
        f"\t\t(effects\n\t\t\t(font\n\t\t\t\t(size {HEIGHT:g} {HEIGHT:g})\n\t\t\t\t(thickness 0.12)\n\t\t\t){j}\n\t\t)\n\t)\n"
    )


def footprint(args):
    src = args.source or kicad_header()
    text = open(src, encoding="utf-8").read()
    name = os.path.splitext(os.path.basename(args.out))[0]
    kids = spans(text)
    if head(text) not in ("footprint", "module") or not kids:
        sys.exit(f"{src}: not a footprint")
    pads = {word(text[a:b], 1): text[a:b] for a, b in kids if head(text[a:b]) == "pad"}
    at = {}
    for n, block in pads.items():
        m = re.search(r"\(at\s+(-?[\d.]+)\s+(-?[\d.]+)", block)
        at[n] = (float(m.group(1)), float(m.group(2)))
    if sorted(pads) != sorted(SIGNAL_PINS + GROUND_PINS) or any(abs(at[n][0] - at["1"][0]) > 0.01 for n in SIGNAL_PINS):
        sys.exit(f"{src}: not a 2x4 header with the odd pins in one column")
    x0, y0 = at["1"]
    gx = at["2"][0]
    side = 1 if gx > x0 else -1  # the ground column is on this side of the signals
    left = x0 - side * (PITCH / 2 + 0.63)  # where the signal texts end, clear of the outline
    far = left - side * (args.chars * HEIGHT * ADVANCE + 0.3)
    top, bottom = y0 - 3.3, at["7"][1] + 3.4
    edge = gx + side * 2.9
    # Each list with what stands before it; the new ones go in before the first pad.
    first = re.sub(r'^\(\s*(footprint|module)\s+"[^"]*"', lambda m: f'({m.group(1)} "{name}"', text[: kids[0][0]])
    sep = "\n\t"
    # Each text by its middle, in room for the longest: a text hung by an edge would lie over the pins
    # once the header is turned half round, as KiCad keeps texts upright without moving the edge.
    extra = [text_block(f"${{SHORT_NET_NAME({n})}} D${{CH{n}}}", (left + far) / 2, at[n][1]) for n in SIGNAL_PINS]
    extra.append(text_block("GND", gx + side * 2.2, (at["1"][1] + at["7"][1]) / 2, 90))
    extra.append(text_block("${SALEAE}", (far + edge) / 2, y0 - 2.6))  # over the whole of it: room for a long heading
    xs = sorted((far, edge))
    extra.append(
        f'\t(fp_rect\n\t\t(start {xs[0]:.2f} {top:.2f})\n\t\t(end {xs[1]:.2f} {bottom:.2f})\n\t\t(stroke\n\t\t\t(width 0.05)\n\t\t\t(type solid)\n\t\t)\n'
        f'\t\t(fill no)\n\t\t(layer "F.CrtYd")\n\t\t(uuid "{uuid.uuid4()}")\n\t)\n'
    )
    out, put = [first], False
    for i, (a, b) in enumerate(kids):
        block = text[a:b]
        lead = text[kids[i - 1][1] : a] if i else ""
        if '(layer "F.CrtYd")' in block:
            continue
        if head(block) == "descr":
            block = '(descr "Header for a logic analyser, 2x4, 2.54 mm: signals on the odd pins (1 = the top channel of the port, 7 = its first), ground on the even ones. The texts tell the net and the channel of each pin")'
        if head(block) == "property" and word(block, 1) in ("Reference", "Value"):
            y = bottom - 1.2 if word(block, 1) == "Reference" else bottom + 0.7
            block = re.sub(r"\(at\s+-?[\d.]+\s+-?[\d.]+", f"(at {(x0 + gx) / 2:g} {y:g}", block, count=1)
        if head(block) == "pad" and not put:
            put = True
            for e in extra:
                out.append(sep + e.strip())
        out.append((lead or sep) if i else "")
        out.append(block)
    made = "".join(out) + text[kids[-1][1] :]
    os.makedirs(os.path.dirname(os.path.abspath(args.out)), exist_ok=True)
    with open(args.out, "w", encoding="utf-8") as f:
        f.write(made)
    print(f"wrote {args.out}: {name}, from {src}")
    print(f"  texts      net and channel beside pins {', '.join(SIGNAL_PINS)}, GND, the port: room for {args.chars} letters")
    print(f"  fields     CH1 CH3 CH5 CH7 (the analyser's channel on that pin) and SALEAE (the port, as printed)")


def decoders(channels):
    """What the nets' names suggest: a guess to start from, not a fact."""
    by = {net.rsplit("/", 1)[-1].upper(): int(ch) for ch, net in channels.items()}
    out = []
    for n, ch in by.items():
        if n.endswith("SCL") and n[:-3] + "SDA" in by:
            out.append({"type": "i2c", "scl": ch, "sda": by[n[:-3] + "SDA"]})
        if re.search(r"(^|_)(SCK|SCLK)$", n):
            spi = {"type": "spi", "clock": ch}
            stem = re.sub(r"(SCK|SCLK)$", "", n)
            for key, names in (("mosi", ("MOSI", "SDO", "COPI")), ("miso", ("MISO", "SDI", "CIPO")), ("enable", ("CS", "NCS", "SS", "NSS"))):
                for m in names:
                    if stem + m in by:
                        spi[key] = by[stem + m]
            out.append(spi)
        if re.search(r"(^|_)(TX|RX|TXD|RXD)$", n):
            out.append({"type": "uart", "line": ch})
    return out


def board_map(args):
    text = open(args.board, encoding="utf-8").read()
    headers, warnings = {}, []
    for a, b in spans(text):
        block = text[a:b]
        if head(block) != "footprint":
            continue
        fields, nets = {}, {}
        for c, d in spans(block):
            kid = block[c:d]
            if head(kid) == "property":
                fields[word(kid, 1)] = word(kid, 2)
            elif head(kid) == "pad":
                m = re.search(r'\(net\s+(?:\d+\s+)?"((?:[^"\\]|\\.)*)"', kid)
                nets[word(kid, 1)] = m.group(1) if m else ""
        if not any(f"CH{n}" in fields for n in SIGNAL_PINS):
            continue
        ref = fields.get("Reference", "?")
        channels = {}
        for n in SIGNAL_PINS:
            ch = fields.get(f"CH{n}", "").strip()
            if not ch.isdigit():
                warnings.append(f"{ref}: the field CH{n} is not a channel number ({ch!r})")
            elif not nets.get(n):
                warnings.append(f"{ref}: pin {n} (channel {ch}) is joined to nothing")
            else:
                channels[ch] = nets[n]
        for n in GROUND_PINS:
            if not nets.get(n, "").rsplit("/", 1)[-1].upper().startswith(("GND", "VSS", "0V")):
                warnings.append(f"{ref}: pin {n} is {nets.get(n) or 'joined to nothing'}, and the analyser has ground there")
        want = [fields.get(f"CH{n}", "") for n in ("7", "5", "3", "1")]
        if all(w.isdigit() for w in want) and [int(w) for w in want] != list(range(int(want[0]), int(want[0]) + 4)):
            warnings.append(f"{ref}: a port's channels go up from pin 7 to pin 1 ({', '.join(want)} here)")
        headers[ref] = {"port": fields.get("SALEAE", ""), "channels": dict(sorted(channels.items(), key=lambda kv: int(kv[0])))}
    old = {}
    if args.out and os.path.isfile(args.out):
        try:
            old = json.load(open(args.out, encoding="utf-8"))
        except ValueError:
            warnings.append(f"{args.out}: not read (not JSON), written anew")
    seen = {}
    for ref, h in headers.items():
        for ch, net in h["channels"].items():
            if ch in seen:
                warnings.append(f"channel {ch} is on {seen[ch]} and on {ref}")
            seen[ch] = ref
        kept = (old.get("headers") or {}).get(ref, {}).get("decode")
        h["decode"] = kept if kept is not None else decoders(h["channels"])
    made = {"pinout": "2x4, 2.54 mm: pins 1, 3, 5, 7 are the port's channels 3, 2, 1, 0; pins 2, 4, 6, 8 are ground"}
    for key in ("levels", "notes"):
        if key in old:
            made[key] = old[key]
    made["headers"] = dict(sorted(headers.items()))
    out = json.dumps(made, indent=2, ensure_ascii=False) + "\n"
    if args.out:
        with open(args.out, "w", encoding="utf-8") as f:
            f.write(out)
        print(f"wrote {args.out}: {len(headers)} header(s), {len(seen)} channel(s)")
    else:
        sys.stdout.write(out)
    for w in warnings:
        print(f"  warning    {w}", file=sys.stderr)
    if not headers:
        print("  no footprint of the board has the fields CH1, CH3, CH5, CH7: pcbcraft fields BOARD brings them from the schematic", file=sys.stderr)
    return 1 if warnings or not headers else 0


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="cmd", required=True)
    f = sub.add_parser("footprint")
    f.add_argument("out")
    f.add_argument("--from", dest="source")
    f.add_argument("--chars", type=int, default=12)
    f.set_defaults(run=footprint)
    m = sub.add_parser("map")
    m.add_argument("board")
    m.add_argument("-o", dest="out")
    m.set_defaults(run=board_map)
    args = p.parse_args()
    sys.exit(args.run(args) or 0)


if __name__ == "__main__":
    main()
