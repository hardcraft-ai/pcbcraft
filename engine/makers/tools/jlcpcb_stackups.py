#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Refresh the JLCPCB layer build-up catalogue (../jlcpcb-stackups.json).

  jlcpcb_stackups.py fetch DIR          ask JLCPCB for its build-ups, slowly, and keep each answer in DIR
  jlcpcb_stackups.py build DIR          turn the answers in DIR into the catalogue

The build-ups come from the same place JLCPCB's own impedance page reads them. `fetch` asks one
question about every five seconds, never asks twice for what DIR already holds, and stops at the
first refusal. Dielectric constants are those of JLCPCB's impedance page (see SOURCE below); the
data itself does not carry them.
"""
import glob
import json
import os
import random
import subprocess
import sys
import time

URL = "https://jlcpcb.com/api/overseas-core-platform/shoppingCart/getImpedanceTemplateSettings"
SOURCE = "https://jlcpcb.com/impedance"
EPSILON = {"7628": 4.4, "3313": 4.1, "1080": 3.91, "2116": 4.16}
CORE_EPSILON = 4.6
LAYERS = (4, 6, 8, 10, 12)
THICKNESSES = (1.6, 1.0, 0.8, 1.2, 2.0)
OUTER_OZ = (1, 2)
INNER_OZ = (0.5, 1, 2)


def fetch(out):
    os.makedirs(out, exist_ok=True)
    combos = [(l, t, o, i) for l in LAYERS for t in THICKNESSES for o in OUTER_OZ for i in INNER_OZ]
    for n, (l, t, o, i) in enumerate(combos):
        f = os.path.join(out, f"t-{l}-{t}-{o}-{i}.json")
        if os.path.exists(f) and os.path.getsize(f) > 20:
            continue
        body = json.dumps({"stencilLayer": l, "stencilPly": t, "cuprumThickness": o, "insideCuprumThickness": i})
        r = subprocess.run(
            ["curl", "-s", "-m", "40", "-o", f + ".part", "-w", "%{http_code}", "-X", "POST", URL,
             "-H", "Content-Type: application/json", "-H", "Accept: application/json",
             "-A", "pcbcraft (build-up catalogue, one request every few seconds)", "-d", body],
            capture_output=True, text=True)
        ok = False
        if r.stdout.strip() == "200":
            try:
                ok = json.load(open(f + ".part")).get("success") is True
            except Exception:
                ok = False
        print(n + 1, len(combos), l, t, o, i, r.stdout.strip(), "ok" if ok else "refused", flush=True)
        if not ok:
            sys.exit("stopping: the maker did not answer normally")
        os.replace(f + ".part", f)
        time.sleep(4.5 + random.random() * 1.5)


def mm(text):
    return round(float(text.replace("mm", "")), 5)


def entry(e):
    stack = []
    for it in sorted(e["iaminationList"], key=lambda x: x["sort"]):
        c = json.loads(it["content"])
        if it["iaminationType"] == 1:
            stack.append({"type": "copper", "thickness": mm(c["LineThickness"])})
        elif it["iaminationType"] == 2:
            material = c["preMaterialType"].split("*")[0]
            ply = {"type": "prepreg", "thickness": mm(c["preThickness"]), "material": material}
            if material in EPSILON:
                ply["epsilon_r"] = EPSILON[material]
            stack.append(ply)
        elif it["iaminationType"] == 3:
            stack.append({"type": "copper", "thickness": mm(c["coreBoardThickness1"])})
            stack.append({"type": "core", "thickness": mm(c["coreBoardThickness2"]), "material": "FR4", "epsilon_r": CORE_EPSILON})
            stack.append({"type": "copper", "thickness": mm(c["coreBoardThickness3"])})
        elif it["iaminationType"] == 9:
            # A core without copper on it (JLCPCB: "light plate"), in thick build-ups of many layers.
            stack.append({"type": "core", "thickness": mm(c["lightPlateThickness"]), "material": "FR4", "epsilon_r": CORE_EPSILON})
        else:
            raise ValueError("unknown layer kind %r in %s" % (it["iaminationType"], e["templateName"]))
    out = {
        "layers": e["stencilLayer"], "thickness": e["stencilPly"], "outer_oz": e["cuprumThickness"],
        "inner_oz": e["insideCuprumThickness"], "name": e["showName"], "default": bool(e["defaultFlag"]), "source": SOURCE,
    }
    if e["templateName"] != e["showName"]:
        out["template"] = e["templateName"]
    out["stack"] = stack
    if sum(1 for s in stack if s["type"] == "copper") != e["stencilLayer"]:
        raise ValueError("copper count does not match the layer count in %s" % e["templateName"])
    return out


def num(x):
    return int(x) if float(x) == int(x) else float(x)


def build(src):
    here = os.path.dirname(os.path.abspath(__file__))
    target = os.path.join(here, "..", "jlcpcb-stackups.json")
    old = json.load(open(target))
    new = []
    for f in sorted(glob.glob(os.path.join(src, "t-*.json"))):
        for e in json.load(open(f)).get("data") or []:
            if e.get("enableFlag", True):
                new.append(entry(e))
    for e in new:
        for k in ("thickness", "outer_oz", "inner_oz"):
            e[k] = num(e[k])
    key = lambda e: (e["layers"], float(e["thickness"]), float(e["outer_oz"]), float(e["inner_oz"]))
    fetched = {key(e) for e in new}
    # What the maker's data does not cover stays as it was: the 2-layer board and anything typed in by hand.
    kept = [e for e in old if key(e) not in fetched]
    out = sorted(kept + new, key=lambda e: (e["layers"], abs(float(e["thickness"]) - 1.6), float(e["outer_oz"]), float(e["inner_oz"]), not e["default"]))
    with open(target, "w") as f:
        f.write("[\n" + ",\n".join(" " + json.dumps(e) for e in out) + "\n]\n")
    print(f"{len(new)} build-ups from the maker, {len(kept)} kept from before, {len(out)} in the catalogue")


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] not in ("fetch", "build"):
        sys.exit(__doc__)
    (fetch if sys.argv[1] == "fetch" else build)(sys.argv[2])
