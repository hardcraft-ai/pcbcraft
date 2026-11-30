# SPDX-License-Identifier: Apache-2.0
"""A box for a board: a tray and a lid, drawn with build123d from what `pcbcraft enclosure` says.

An example to start from, not the only box there is. Copy it into the project's `enclosure`
folder, write what was decided into the block below, and run:

    pcbcraft enclosure BOARD --json > enclosure/board.json
    python enclosure/box.py
    pcbcraft enclosure BOARD enclosure/NAME-base.stl enclosure/NAME-lid.stl --process fdm

Everything is in the frame of board.json: x to the right, y away from you, z up, 0,0,0 the near
left corner of the board at its bottom face. Lengths in mm. The parts are written where they are
when the box is closed, which is what the check wants; the lid is printed the other way up.

Needs: pip install build123d
"""
import json
import sys
from pathlib import Path

from build123d import (Align, Axis, Box, Cylinder, Kind, Polygon, Pos, RectangleRounded, Rot,
                       chamfer, export_step, export_stl, extrude, offset)

HERE = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).parent
F = json.loads((HERE / "board.json").read_text())
NAME = F["name"]

# --- What was decided -------------------------------------------------------------------------
GAP = 0.5        # between the board's edge and the wall
WALL = 2.8       # the lap joint halves it: each half must be a wall the printer makes
FLOOR = 2.0
LID = 2.0
FIT = 0.25       # between printed parts that go together: the printer's or the service's figure
UNDER = 3.0      # room under the board: pins and parts of the back, and a little more
OVER = None      # room over the board; None: the tallest part and 1 mm
LAP = 2.0        # how far the tray's inner rim stands up into the lid
MARGIN = 0.5     # around a connector in its opening
REST = 1.2       # without mounting holes: how far under the board's edge the tray's ledge reaches
# The screw, from below through the board's mounting hole into the lid. M3 x 12, thread-forming.
SCREW = dict(clear=3.4, pilot=2.5, head=6.5, head_depth=2.5, post=7.5, bite=9.0)

# Reached through a wall: reference -> the body's real size across and up (from its datasheet or
# its model; the listing's courtyard is larger than the body). `plug` widens the opening outside
# the connector's face for a plug whose grip is larger than the connector.
SIDE = {
    # "J1": dict(across=9.0, up=3.3, plug=1.8),
}
# Reached through the lid: reference -> room around the part's outline.
TOP = {
    # "J4": 1.0,
}
# A round hole in the lid over the middle of a part (a light, a button): reference -> diameter.
HOLE = {
    # "D3": 2.0,
}
# A window in the lid where the listing cannot know the size (a display module on a header):
# name -> (x from, x to, y from, y to).
WINDOW = {}
# A cable let in through a wall, half in the tray and half in the lid so that it drops in:
# (wall, place along it, diameter), the wall being "left", "right", "front" or "back".
CABLE = [
    # ("left", 20.0, 5.0),
]
# Without mounting holes: where the lid presses the board down, as (x, y) of free spots.
PRESS = []
# ------------------------------------------------------------------------------------------------

T = F["board"]["thickness"]
W, H = F["board"]["size"]
R = F["board"]["corner_radius"]
PART = {p["ref"]: p for p in F["parts"]}
if OVER is None:
    OVER = max([p["z"][1] - T for p in F["parts"] if p["side"] == "front"] + [2.0]) + 1.0
Z_FLOOR, Z_BOTTOM = -UNDER, -UNDER - FLOOR
Z_SPLIT = T          # the lid begins at the board's top face: the board drops into the tray
Z_CEIL, Z_TOP = T + OVER, T + OVER + LID
OUT = GAP + WALL


def outline(grow):
    """The board's outline grown outwards (or shrunk), as a face at z = 0."""
    if R is not None:
        return Pos(W / 2, H / 2) * RectangleRounded(W + 2 * grow, H + 2 * grow, max(R + grow, 0.01))
    return offset(Polygon(*[tuple(p) for p in F["board"]["outline"]], align=None), grow, kind=Kind.ARC)


def slab(grow, z0, z1):
    return Pos(0, 0, z0) * extrude(outline(grow), z1 - z0)


def pillar(at, dia, z0, z1):
    return Pos(at[0], at[1], z0) * Cylinder(dia / 2, z1 - z0, align=(Align.CENTER, Align.CENTER, Align.MIN))


def block(x, y, z):
    return Pos(x[0], y[0], z[0]) * Box(x[1] - x[0], y[1] - y[0], z[1] - z[0], align=Align.MIN)


def through_wall(normal, middle, half, z, start=-1.0):
    """A cut from `start` mm outside the board's edge (negative: inside it) out through the wall."""
    if abs(normal[0]) > 0.9:
        x = (W + start, W + OUT + 1.0) if normal[0] > 0 else (-OUT - 1.0, -start)
        return block(x, (middle - half, middle + half), z)
    y = (H + start, H + OUT + 1.0) if normal[1] > 0 else (-OUT - 1.0, -start)
    return block((middle - half, middle + half), y, z)


mounting = [h["at"] for h in F["holes"] if h["mounting"]]
tongue = GAP + (WALL - FIT) / 2

# --- The tray ---------------------------------------------------------------------------------
base = slab(OUT, Z_BOTTOM, Z_SPLIT) + slab(tongue, Z_SPLIT, Z_SPLIT + LAP - FIT)
base -= slab(GAP, Z_FLOOR, Z_SPLIT + LAP)
if mounting:
    for at in mounting:
        base += pillar(at, SCREW["post"], Z_FLOOR, 0)
    for at in mounting:
        base -= pillar(at, SCREW["clear"], Z_BOTTOM, 0)
        base -= pillar(at, SCREW["head"], Z_BOTTOM, Z_BOTTOM + SCREW["head_depth"])
else:
    # No holes: the board lies on a ledge all the way round. The check shows where a part or a
    # pin of the back is in its way; cut the ledge there.
    base += slab(GAP, Z_FLOOR, 0) - slab(-REST, Z_FLOOR, 0)

# --- The lid ----------------------------------------------------------------------------------
lid = slab(OUT, Z_SPLIT, Z_TOP)
lid -= slab(tongue + FIT, Z_SPLIT, Z_SPLIT + LAP)
lid -= slab(GAP, Z_SPLIT + LAP, Z_CEIL)
for at in mounting:
    lid += pillar(at, SCREW["post"], Z_SPLIT + 0.1, Z_CEIL)
for at in mounting:
    lid -= pillar(at, SCREW["pilot"], Z_SPLIT, Z_SPLIT + SCREW["bite"])
for at in PRESS:
    lid += pillar(at, 3.0, Z_SPLIT + 0.1, Z_CEIL)

# --- Openings: cut from both, so that an opening at the joint is open in both -------------------
cuts = []
for ref, size in SIDE.items():
    p = PART[ref]
    n = p["normal"]
    middle = sum(p["y"]) / 2 if abs(n[0]) > 0.9 else sum(p["x"]) / 2
    back = p["side"] == "back"
    # A part of the front stands on the board's top face, one of the back hangs from the bottom.
    z = (-size["up"] - MARGIN, Z_SPLIT) if back else (Z_SPLIT, Z_SPLIT + size["up"] + MARGIN)
    cuts.append(through_wall(n, middle, size["across"] / 2 + MARGIN, z))
    if size.get("plug"):
        g = size["plug"]
        cuts.append(through_wall(n, middle, size["across"] / 2 + g, (z[0] - g, z[1] + g), start=max(p["reach"], 0.0) + 0.2))
for ref, room in TOP.items():
    p = PART[ref]
    cuts.append(block((p["x"][0] - room, p["x"][1] + room), (p["y"][0] - room, p["y"][1] + room), (Z_CEIL - 0.1, Z_TOP + 0.1)))
for ref, dia in HOLE.items():
    p = PART[ref]
    cuts.append(pillar((sum(p["x"]) / 2, sum(p["y"]) / 2), dia, Z_CEIL - 0.1, Z_TOP + 0.1))
for x0, x1, y0, y1 in WINDOW.values():
    cuts.append(block((x0, x1), (y0, y1), (Z_CEIL - 0.1, Z_TOP + 0.1)))
for wall, at, dia in CABLE:
    length = OUT + 2.0
    if wall in ("left", "right"):
        x = -OUT - 1.0 if wall == "left" else W - 1.0
        cuts.append(Pos(x, at, Z_SPLIT) * Rot(0, 90, 0) * Cylinder(dia / 2, length, align=(Align.CENTER, Align.CENTER, Align.MIN)))
    else:
        y = -OUT - 1.0 if wall == "front" else H - 1.0
        cuts.append(Pos(at, y, Z_SPLIT) * Rot(-90, 0, 0) * Cylinder(dia / 2, length, align=(Align.CENTER, Align.CENTER, Align.MIN)))
for c in cuts:
    base -= c
    lid -= c

# The outer edges of the floor and of the lid's top: a chamfer prints cleanly on the bed, where a
# rounding would not, and is kind to the hand.
base = chamfer(base.edges().group_by(Axis.Z)[0], 0.6)
lid = chamfer(lid.edges().group_by(Axis.Z)[-1], 0.6)

for part, name in ((base, "base"), (lid, "lid")):
    export_stl(part, str(HERE / f"{NAME}-{name}.stl"), tolerance=0.01, angular_tolerance=0.2)
    export_step(part, str(HERE / f"{NAME}-{name}.step"))
    print(f"{NAME}-{name}: {part.volume / 1000:.1f} cm3, {len(part.solids())} solid")
if mounting:
    reach = Z_SPLIT + SCREW["bite"] - (Z_BOTTOM + SCREW["head_depth"])
    print(f"screws: {len(mounting)}, under the head at most {reach - 0.5:.0f} mm and at least {reach - SCREW['bite'] + 4.5:.0f} mm")
