#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Two distances the emc skill asks for and no pcbcraft command gives yet, worked out from the
board as `pcbcraft scene` prints it:

    pcbcraft scene BOARD | python3 emc_distances.py NET… [--ground GND] [--edge 2] [--via 2.5] [--json]

For each net named: how near its tracks and vias come to the edge of the board, and where; and for
each of its vias (a layer change) how far the nearest via of the ground net is. A net whose copper
comes nearer to the edge than --edge mm, and a via with no ground via within --via mm, is marked
with `<`. --ground names the ground net (GND); a net is found with or without its leading `/`.

What it does not see: ground pads of through-hole parts (a ground via only), a capacitor between
two planes, and which layers a via joins. The edge is the outline in straight pieces, as the scene
has it. It reads and prints; nothing is written.

Only Python's standard library is used.
"""
import argparse
import json
import math
import sys


def point_segment(px, py, ax, ay, bx, by):
    """Distance from a point to a straight piece, and the nearest point on the piece."""
    dx, dy = bx - ax, by - ay
    d2 = dx * dx + dy * dy
    t = 0.0 if d2 == 0 else max(0.0, min(1.0, ((px - ax) * dx + (py - ay) * dy) / d2))
    qx, qy = ax + t * dx, ay + t * dy
    return math.hypot(px - qx, py - qy), (qx, qy)


def segment_segment(a, b):
    """Distance between two straight pieces that do not cross, and the point of `a` nearest `b`."""
    best = (float("inf"), (a[0], a[1]))
    for px, py in ((a[0], a[1]), (a[2], a[3])):
        d, _ = point_segment(px, py, b[0], b[1], b[2], b[3])
        if d < best[0]:
            best = (d, (px, py))
    for px, py in ((b[0], b[1]), (b[2], b[3])):
        d, q = point_segment(px, py, a[0], a[1], a[2], a[3])
        if d < best[0]:
            best = (d, q)
    return best


def net_index(nets, name):
    for n in (name, "/" + name, name.lstrip("/")):
        if n in nets:
            return nets.index(n)
    return None


def main():
    ap = argparse.ArgumentParser(description="A net's distance from the board edge and its vias' distance from a ground via, from pcbcraft scene.")
    ap.add_argument("nets", nargs="+", metavar="NET")
    ap.add_argument("--ground", default="GND", help="the ground net (GND)")
    ap.add_argument("--edge", type=float, default=2.0, help="mm from the edge a net should keep (2)")
    ap.add_argument("--via", type=float, default=2.5, help="mm within which each via should have a ground via (2.5)")
    ap.add_argument("--json", action="store_true", help="the same as JSON")
    args = ap.parse_args()

    try:
        scene = json.load(sys.stdin)
    except ValueError:
        sys.exit("emc_distances: no scene on standard input: pcbcraft scene BOARD | python3 emc_distances.py NET…")
    nets, layers = scene["nets"], scene["layers"]
    edges = scene.get("edges") or []
    ground = net_index(nets, args.ground)
    if ground is None:
        sys.exit(f"emc_distances: no ground net '{args.ground}' on the board: name it with --ground")
    ground_vias = [v for v in scene["vias"] if v[4] == ground]

    out = []
    for name in args.nets:
        n = net_index(nets, name)
        if n is None:
            sys.exit(f"emc_distances: no net '{name}' on the board")
        row = {"net": nets[n], "edge_mm": None, "edge_at": None, "edge_layer": None, "vias": []}
        # Tracks: x1, y1, x2, y2, width, layer, net. The distance is from the copper's rim.
        for t in scene["tracks"]:
            if t[6] != n:
                continue
            for e in edges:
                d, at = segment_segment(t[:4], e[:4])
                d -= t[4] / 2
                if row["edge_mm"] is None or d < row["edge_mm"]:
                    row.update(edge_mm=d, edge_at=at, edge_layer=layers[t[5]])
        # Vias: x, y, diameter, drill, net.
        for v in scene["vias"]:
            if v[4] != n:
                continue
            for e in edges:
                d, _ = point_segment(v[0], v[1], e[0], e[1], e[2], e[3])
                d -= v[2] / 2
                if row["edge_mm"] is None or d < row["edge_mm"]:
                    row.update(edge_mm=d, edge_at=(v[0], v[1]), edge_layer="via")
            near = min(ground_vias, key=lambda g: math.hypot(g[0] - v[0], g[1] - v[1]), default=None)
            row["vias"].append({
                "at": (v[0], v[1]),
                "ground_via_mm": None if near is None else math.hypot(near[0] - v[0], near[1] - v[1]),
                "ground_via_at": None if near is None else (near[0], near[1]),
            })
        out.append(row)

    if args.json:
        json.dump(out, sys.stdout, indent=1)
        print()
        return
    if not edges:
        print("edge       the scene has no outline: no distance from the edge")
    for row in out:
        if row["edge_mm"] is None:
            print(f"{row['net']:<10} no tracks or vias" if edges else row["net"])
        else:
            x, y = row["edge_at"]
            mark = f"  < {args.edge:g}" if row["edge_mm"] < args.edge else ""
            where = "a via" if row["edge_layer"] == "via" else f"on {row['edge_layer']}"
            print(f"{row['net']:<10} nearest to the edge {row['edge_mm']:.2f} mm at ({x:.2f}, {y:.2f}), {where}{mark}")
        for v in row["vias"]:
            x, y = v["at"]
            if v["ground_via_mm"] is None:
                print(f"  via      ({x:.2f}, {y:.2f}): the board has no via on {args.ground}  <")
            else:
                gx, gy = v["ground_via_at"]
                mark = "" if v["ground_via_mm"] <= args.via else f"  < none within {args.via:g}"
                print(f"  via      ({x:.2f}, {y:.2f}): nearest ground via {v['ground_via_mm']:.2f} mm at ({gx:.2f}, {gy:.2f}){mark}")
        if not row["vias"]:
            print("  via      none: the net does not change layer")
    near = sum(1 for r in out if r["edge_mm"] is not None and r["edge_mm"] < args.edge)
    bare = sum(1 for r in out for v in r["vias"] if v["ground_via_mm"] is None or v["ground_via_mm"] > args.via)
    total = sum(len(r["vias"]) for r in out)
    print(f"distances  {len(out)} net(s): {near} nearer to the edge than {args.edge:g} mm; {bare} of {total} via(s) with no ground via within {args.via:g} mm")


if __name__ == "__main__":
    main()
