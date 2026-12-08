#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""A 3D model of a part for KiCad, made of a few plain shapes, as VRML 2.0.

    python3 model_wrl.py SPEC.json OUT_DIR

SPEC.json says, in millimetres and in the part's own frame (x right, y down as on the board, z up
from the board's face; 0,0 is the footprint's origin):

    {
      "name": "loop-mini",
      "source": "maker's drawing, rev C: 4.6 mm over the board",
      "materials": {"body": "red", "wire": "silver"},
      "shapes": [
        {"box":      {"at": [0, 0, 0], "size": [2.5, 1.2, 3.0]}, "material": "body"},
        {"cylinder": {"at": [0, 0, 0], "r": 0.3, "h": 4.6, "axis": "z"}, "material": "wire"},
        {"cone":     {"at": [0, 0, 3.0], "r1": 1.2, "r2": 0.4, "h": 0.6}, "material": "body"},
        {"ring":     {"at": [0, 0, 3.6], "r": 0.9, "t": 0.25, "axis": "y"}, "material": "wire"}
      ],
      "variants": {"red": {}, "black": {"body": "black"}, "yellow": {"body": "yellow"}}
    }

`at` is the middle of a box's or a ring's, and the middle of the bottom of a cylinder or a cone
(along its axis). A ring is a torus: `r` from its middle to the middle of the wire, `t` the
wire's radius, `axis` the line it turns round. A colour is a name below or [r, g, b] from 0 to 1.
Each variant writes NAME-VARIANT.wrl with its materials over the others; without variants one
NAME.wrl. Only the standard library is used.
"""

import json
import math
import os
import sys

COLOURS = {
    "black": [0.06, 0.06, 0.06], "white": [0.92, 0.92, 0.9], "red": [0.78, 0.08, 0.08],
    "orange": [0.95, 0.45, 0.05], "yellow": [0.95, 0.82, 0.1], "green": [0.1, 0.6, 0.2],
    "blue": [0.1, 0.25, 0.75], "brown": [0.4, 0.22, 0.1], "grey": [0.5, 0.5, 0.5],
    "violet": [0.5, 0.2, 0.65], "silver": [0.8, 0.8, 0.82], "gold": [0.85, 0.65, 0.2],
    "copper": [0.72, 0.45, 0.2], "tin": [0.75, 0.75, 0.73],
}
METALS = {"silver", "gold", "copper", "tin"}
INCH = 2.54  # KiCad reads a VRML model in tenths of an inch


def colour(c):
    if isinstance(c, str):
        if c not in COLOURS:
            sys.exit(f"model_wrl: no colour '{c}' (one of {', '.join(sorted(COLOURS))}, or [r, g, b])")
        return COLOURS[c], c in METALS
    if isinstance(c, list) and len(c) == 3:
        return c, False
    sys.exit(f"model_wrl: a colour is a name or [r, g, b], not {c!r}")


def appearance(c):
    rgb, metal = colour(c)
    spec, shine = ("0.9 0.9 0.9", 0.8) if metal else ("0.2 0.2 0.2", 0.25)
    return f"appearance Appearance {{ material Material {{ diffuseColor {rgb[0]:.3f} {rgb[1]:.3f} {rgb[2]:.3f} specularColor {spec} shininess {shine} }} }}"


def place(p):
    """A point of the part's frame in the model's: tenths of an inch, y turned (the model's y points
    away from the viewer, the board's towards them)."""
    return [p[0] / INCH, -p[1] / INCH, p[2] / INCH]


def axis_of(s):
    a = s.get("axis", "z")
    if a not in "xyz" or len(a) != 1:
        sys.exit(f"model_wrl: axis is x, y or z, not {a!r}")
    return a


def shape_box(s, app):
    (x, y, z), (w, d, h) = s["at"], s["size"]
    pts = [[x + sx * w / 2, y + sy * d / 2, z + sz * h / 2] for sz in (-1, 1) for sy in (-1, 1) for sx in (-1, 1)]
    faces = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]]
    return mesh(pts, faces, app)


def shape_round(s, app, cone):
    a = axis_of(s)
    r1, r2 = (s["r1"], s["r2"]) if cone else (s["r"], s["r"])
    return faces_frustum({"at": s["at"], "h": s["h"], "r1": r1, "r2": r2}, a, app)


def frame(a):
    """Two directions across the axis and the axis itself, in the part's frame."""
    e = {"x": [1, 0, 0], "y": [0, 1, 0], "z": [0, 0, 1]}
    u, v = {"x": ("y", "z"), "y": ("z", "x"), "z": ("x", "y")}[a]
    return e[u], e[v], e[a]


def mesh(points, faces, app):
    pts = ", ".join(" ".join(f"{c:.5f}" for c in place(p)) for p in points)
    idx = " ".join(" ".join(str(i) for i in f) + " -1" for f in faces)
    return f"Shape {{ {app} geometry IndexedFaceSet {{ coord Coordinate {{ point [ {pts} ] }} coordIndex [ {idx} ] solid FALSE creaseAngle 0.8 }} }}"


def faces_frustum(s, a, app, n=24):
    u, v, w = frame(a)
    at, h, r1, r2 = s["at"], s["h"], s["r1"], s["r2"]
    pts = []
    for k in range(n):
        t = 2 * math.pi * k / n
        for r, z in ((r1, 0), (r2, h)):
            pts.append([at[i] + r * (math.cos(t) * u[i] + math.sin(t) * v[i]) + z * w[i] for i in range(3)])
    faces = [[2 * k, 2 * ((k + 1) % n), 2 * ((k + 1) % n) + 1, 2 * k + 1] for k in range(n)]
    faces.append([2 * k for k in range(n)][::-1])
    faces.append([2 * k + 1 for k in range(n)])
    return mesh(pts, faces, app)


def shape_ring(s, app, n=32, m=12):
    u, v, w = frame(axis_of(s))
    at, r, t = s["at"], s["r"], s["t"]
    pts = []
    for i in range(n):
        a = 2 * math.pi * i / n
        radial = [math.cos(a) * u[k] + math.sin(a) * v[k] for k in range(3)]
        for j in range(m):
            b = 2 * math.pi * j / m
            pts.append([at[k] + (r + t * math.cos(b)) * radial[k] + t * math.sin(b) * w[k] for k in range(3)])
    faces = [[i * m + j, ((i + 1) % n) * m + j, ((i + 1) % n) * m + (j + 1) % m, i * m + (j + 1) % m] for i in range(n) for j in range(m)]
    return mesh(pts, faces, app)


def model(spec, materials):
    out = ["#VRML V2.0 utf8", f"# {spec.get('name', 'model')}: made of plain shapes by model_wrl.py"]
    if spec.get("source"):
        out.append(f"# measures: {spec['source']}")
    for s in spec["shapes"]:
        m = s.get("material")
        if m not in materials:
            sys.exit(f"model_wrl: material '{m}' is not in materials ({', '.join(materials)})")
        app = appearance(materials[m])
        if "box" in s:
            out.append(shape_box(s["box"], app))
        elif "cylinder" in s:
            out.append(shape_round(s["cylinder"], app, False))
        elif "cone" in s:
            out.append(shape_round(s["cone"], app, True))
        elif "ring" in s:
            out.append(shape_ring(s["ring"], app))
        else:
            sys.exit(f"model_wrl: a shape is a box, cylinder, cone or ring: {s}")
    return "\n".join(out) + "\n"


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    spec = json.load(open(sys.argv[1]))
    out_dir = sys.argv[2]
    os.makedirs(out_dir, exist_ok=True)
    name = spec.get("name") or os.path.splitext(os.path.basename(sys.argv[1]))[0]
    base = spec.get("materials", {})
    variants = spec.get("variants") or {None: {}}
    for v, over in variants.items():
        f = os.path.join(out_dir, f"{name}-{v}.wrl" if v else f"{name}.wrl")
        with open(f, "w") as w:
            w.write(model(spec, {**base, **over}))
        print(f"wrote {f}")


if __name__ == "__main__":
    main()
