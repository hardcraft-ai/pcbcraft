# SPDX-License-Identifier: Apache-2.0
"""Pictures of the box with the board in it, to look at and to show: line drawings with what is
hidden left out, the lid lifted off. Reads what box.py wrote.

    python enclosure/view.py            # writes NAME-view-1.png, NAME-view-2.png

The board is drawn as a slab and each part as the box `pcbcraft enclosure` gave it.

Needs: pip install build123d matplotlib
"""
import json
import sys
from pathlib import Path

import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
from build123d import Align, Box, Compound, GeomType, Pos, import_step

HERE = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).parent
F = json.loads((HERE / "board.json").read_text())
NAME = F["name"]
T = F["board"]["thickness"]
W, H = F["board"]["size"]
LIFT = 30.0     # how far the lid is lifted off

base = import_step(str(HERE / f"{NAME}-base.step"))
lid = import_step(str(HERE / f"{NAME}-lid.step"))
board = [Box(W, H, T, align=Align.MIN)]
for p in F["parts"]:
    lo, hi = (max(p["z"][0], T), p["z"][1]) if p["side"] == "front" else (p["z"][0], min(p["z"][1], 0.0))
    if hi - lo > 0.3 and p["x"][1] - p["x"][0] > 0.3 and p["y"][1] - p["y"][0] > 0.3:
        board.append(Pos(p["x"][0], p["y"][0], lo) * Box(p["x"][1] - p["x"][0], p["y"][1] - p["y"][0], hi - lo, align=Align.MIN))

scene = Compound(children=[base, Pos(0, 0, LIFT) * lid] + board)
far = 4 * max(W, H)
for k, eye in enumerate([(W / 2 + far * 0.7, H / 2 - far, far * 0.8), (W / 2 - far * 0.7, H / 2 + far, far * 0.8)], 1):
    visible, _ = scene.project_to_viewport(eye, look_at=(W / 2, H / 2, LIFT / 2))
    fig, ax = plt.subplots(figsize=(12, 9), dpi=120)
    for e in visible:
        pts = e.positions([0, 1] if e.geom_type == GeomType.LINE else [i / 16 for i in range(17)])
        ax.plot([p.X for p in pts], [p.Y for p in pts], color="black", linewidth=0.6)
    ax.set_aspect("equal")
    ax.axis("off")
    fig.savefig(HERE / f"{NAME}-view-{k}.png", bbox_inches="tight", facecolor="white")
    plt.close(fig)
    print(f"wrote {NAME}-view-{k}.png")
