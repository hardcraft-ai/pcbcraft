#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Print a part on a Prusa printer without touching a slicer: lay it on its face, slice it with
PrusaSlicer's own profiles by their names, read what the sliced file says, send it to the printer.

    printjob.py slice PART.stl... [--material PETG] [--quality BALANCED] [--printer PROFILE] [--out DIR] [--json]
    printjob.py check FILE.gcode... [--json]
    printjob.py send FILE.gcode --host HOST [--start]     (PrusaLink; API key from $PRUSALINK_KEY or the keychain)
    printjob.py status --host HOST
    printjob.py profiles [--printer PROFILE]              the printer, print and material profiles at hand
    printjob.py done FILE.gcode ok|failed "what happened"  one more line in the log beside the file
    (--log DIR before the command: the log in DIR)

Every sliced file and every send is a line in print-log.jsonl beside the part. Only Python's standard
library is used. PrusaSlicer is looked for in $PRUSASLICER, on the PATH and where it is usually installed;
its settings are kept in a folder of their own (~/.cache/pcbcraft/prusaslicer, or $PRUSASLICER_DATA), set
up from the profiles that come with the program, so that the person's own settings are not touched.
"""
import argparse
import base64
import datetime
import json
import math
import os
import re
import shutil
import struct
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

PRINTER = os.environ.get("PCBCRAFT_PRINTER_PROFILE", "Prusa CORE One HF0.4 nozzle")


# ------------------------------------------------------------------ PrusaSlicer and its settings

def slicer():
    tries = [os.environ.get("PRUSASLICER"), shutil.which("prusa-slicer"), shutil.which("PrusaSlicer"),
             "/Applications/PrusaSlicer.app/Contents/MacOS/PrusaSlicer",
             "/Volumes/HOMEROS/dev/prusaslicer/PrusaSlicer.app/Contents/MacOS/PrusaSlicer",
             str(Path.home() / "Applications/PrusaSlicer.app/Contents/MacOS/PrusaSlicer"),
             r"C:\Program Files\Prusa3D\PrusaSlicer\prusa-slicer-console.exe"]
    for t in tries:
        if t and Path(t).exists():
            return t
    sys.exit("PrusaSlicer was not found: install it (github.com/prusa3d/PrusaSlicer/releases) or set PRUSASLICER")


def vendor_ini(exe):
    """PrusaResearch.ini as it comes with the program."""
    p = Path(exe).resolve()
    for root in [p.parent.parent / "Resources", p.parent / "resources", p.parent.parent / "resources", p.parent.parent / "share" / "PrusaSlicer"]:
        f = root / "profiles" / "PrusaResearch.ini"
        if f.exists():
            return f
    sys.exit(f"the profiles that come with PrusaSlicer were not found beside {exe}")


def datadir(exe):
    """A settings folder of our own, every Prusa printer model and nozzle in it, made again when the
    program's profiles change."""
    d = Path(os.environ.get("PRUSASLICER_DATA", Path.home() / ".cache" / "pcbcraft" / "prusaslicer"))
    src = vendor_ini(exe)
    ini = d / "vendor" / "PrusaResearch.ini"
    if not ini.exists() or ini.read_bytes() != src.read_bytes():
        (d / "vendor").mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, ini)
        shutil.rmtree(d / "profiles", ignore_errors=True)
        models = re.findall(r"^\[printer_model:([^\]]+)\]\s*\n(?:[^\[]*?)^variants = (.*)$", src.read_text(errors="replace"), re.M)
        lines = ["[vendor:PrusaResearch]"] + [f"model:{m} = {v.strip()}" for m, v in models]
        (d / "PrusaSlicer.ini").write_text("\n".join(lines) + "\n")
    return d


def query(exe, data, printer):
    """The print and material profiles of a printer, kept beside the settings until they change."""
    kept = data / "profiles" / (re.sub(r"[^A-Za-z0-9.]+", "_", printer) + ".json")
    if kept.exists():
        return json.loads(kept.read_text())
    out = subprocess.run([exe, "--datadir", str(data), "--query-print-filament-profiles", "--printer-profile", printer],
                         capture_output=True, text=True)
    text = out.stdout
    if "{" not in text:
        sys.exit(f"PrusaSlicer does not know the printer profile \"{printer}\": printjob.py profiles lists them")
    found = json.loads(text[text.index("{"):])
    kept.parent.mkdir(parents=True, exist_ok=True)
    kept.write_text(json.dumps(found))
    return found


def printers(data):
    ini = (data / "vendor" / "PrusaResearch.ini").read_text(errors="replace")
    return [n for n in re.findall(r"^\[printer:([^\]*][^\]]*)\]", ini, re.M)]


def pick(profiles, printer, material, quality):
    """The print profile of the asked quality at 0.2 mm (or the printer's default), and Prusament of the
    material (Generic when there is none) made for it."""
    prints = profiles["print_profiles"]
    names = [p["name"] for p in prints]
    want = [n for n in names if quality.upper() in n.upper() and n.startswith("0.20mm")] or [n for n in names if quality.upper() in n.upper()] or names
    pp = want[0]
    fils = next(p for p in prints if p["name"] == pp).get("filament_profiles", [])
    mat = material.upper()
    for prefix in ("Prusament", "Generic"):
        hit = [f for f in fils if f.upper().startswith(f"{prefix} {mat} ".upper()) or f.upper() == f"{prefix} {mat}".upper()]
        if hit:
            return pp, sorted(hit, key=len)[0]
    raise SystemExit(f"no {material} profile for {printer}: printjob.py profiles --printer \"{printer}\" lists them")


# ------------------------------------------------------------------ the part on its face

def triangles(stl):
    b = Path(stl).read_bytes()
    if len(b) >= 84 and 84 + 50 * struct.unpack_from("<I", b, 80)[0] == len(b):
        n = struct.unpack_from("<I", b, 80)[0]
        for i in range(n):
            v = struct.unpack_from("<12f", b, 84 + 50 * i)
            yield (v[3:6], v[6:9], v[9:12])
    else:
        pts = [tuple(map(float, l.split()[1:4])) for l in b.decode(errors="replace").splitlines() if l.strip().startswith("vertex")]
        for i in range(0, len(pts) - 2, 3):
            yield (pts[i], pts[i + 1], pts[i + 2])


TURNS = [("as it is", None, None), ("upside down", "x", 180), ("on its front", "x", 90), ("on its back", "x", -90),
         ("on its left side", "y", 90), ("on its right side", "y", -90)]


def turned(p, axis, deg):
    if axis is None:
        return p
    a = math.radians(deg)
    c, s = round(math.cos(a)), round(math.sin(a))
    x, y, z = p
    return (x, y * c - z * s, y * s + z * c) if axis == "x" else (x * c + z * s, y, -x * s + z * c)


def lay(stl):
    """The way to lay the part on the bed with the most of it flat on the bed: a box's floor down, a
    lid's top down. The area flat on the bed for each of the six ways, the best first."""
    tris = list(triangles(stl))
    found = []
    for name, axis, deg in TURNS:
        t = [tuple(turned(p, axis, deg) for p in tri) for tri in tris]
        low = min(p[2] for tri in t for p in tri)
        area = 0.0
        for a, b, c in t:
            if max(a[2], b[2], c[2]) - low > 0.01:
                continue
            u = [b[i] - a[i] for i in range(3)]
            v = [c[i] - a[i] for i in range(3)]
            area += abs(u[0] * v[1] - u[1] * v[0]) / 2
        found.append((area, name, axis, deg))
    found.sort(key=lambda f: -f[0])
    return found


# ------------------------------------------------------------------ what a sliced file says

def read_gcode(path):
    """Time, material, temperatures and the bed from the file's own notes; where it prints in the air."""
    text = Path(path).read_text(errors="replace")
    notes = dict(re.findall(r"^; ([^=\n]+?) = (.*)$", text, re.M))
    kind, z, x, y = "", 0.0, 0.0, 0.0
    length, air = {}, {}
    lo, hi = [1e9, 1e9], [-1e9, -1e9]
    first = None
    for line in text.splitlines():
        if line.startswith(";TYPE:"):
            kind = line[6:].strip()
            continue
        if line.startswith(";Z:"):
            z = float(line[3:])
            if first is None:
                first = z
            continue
        if not line.startswith("G1 "):
            continue
        m = dict((k, float(v)) for k, v in re.findall(r"([XYE])(-?\d*\.?\d+)", line.split(";")[0]))
        nx, ny = m.get("X", x), m.get("Y", y)
        if m.get("E", 0) > 0 and (nx, ny) != (x, y) and kind not in ("Custom", "Skirt/Brim", "Wipe tower"):
            d = math.hypot(nx - x, ny - y)
            length[kind] = length.get(kind, 0) + d
            lo = [min(lo[0], x, nx), min(lo[1], y, ny)]
            hi = [max(hi[0], x, nx), max(hi[1], y, ny)]
            if kind in ("Overhang perimeter", "Support material", "Support material interface"):
                s = air.setdefault((kind, round(z, 2)), [0.0, [1e9, 1e9], [-1e9, -1e9]])
                s[0] += d
                s[1] = [min(s[1][0], nx), min(s[1][1], ny)]
                s[2] = [max(s[2][0], nx), max(s[2][1], ny)]
        x, y = nx, ny
    bed = [tuple(map(float, p.split("x"))) for p in notes.get("bed_shape", "").split(",") if "x" in p]
    fits = not bed or (lo[0] >= min(p[0] for p in bed) - 0.01 and hi[0] <= max(p[0] for p in bed) + 0.01 and lo[1] >= min(p[1] for p in bed) - 0.01 and hi[1] <= max(p[1] for p in bed) + 0.01)
    g = lambda k: notes[k].strip('"') if k in notes else None
    over = sum(v[0] for (k, _), v in air.items() if k == "Overhang perimeter")
    out = {
        "file": str(path),
        "printer": g("printer_settings_id"), "print": g("print_settings_id"), "material": g("filament_settings_id"),
        "time": g("estimated printing time (normal mode)"), "first_layer_time": g("estimated first layer printing time (normal mode)"),
        "grams": float(g("total filament used [g]") or g("filament used [g]") or 0), "cost": float(g("total filament cost") or 0),
        "nozzle": g("temperature"), "bed": g("bed_temperature"), "chamber": g("chamber_temperature"), "chamber_min": g("chamber_minimal_temperature"),
        "layers": g("layer_height"), "on_bed": [lo, hi], "fits_bed": fits,
        "supports_mm": round(sum(v for k, v in length.items() if k.startswith("Support")), 1),
        "overhang_mm": round(over, 1),
        "air": [{"kind": k, "z": zz, "mm": round(v[0], 1), "x": [round(v[1][0], 1), round(v[2][0], 1)], "y": [round(v[1][1], 1), round(v[2][1], 1)]} for (k, zz), v in sorted(air.items(), key=lambda i: i[0][1])],
    }
    out["verdict"] = verdict(out)
    return out


def verdict(c):
    """What to do about the file: a list of things, empty when it can go to the printer."""
    say = []
    if not c["fits_bed"]:
        say.append("does not fit on the bed")
    if c["supports_mm"] > 0:
        say.append(f"prints {c['supports_mm']:.0f} mm of supports: turn it or change the part")
    if c["overhang_mm"] > 300:
        say.append(f"{c['overhang_mm']:.0f} mm printed in the air without support (overhang perimeters): look at where, and turn the part or change it")
    return say


def show(c):
    lines = [f"{Path(c['file']).name}: {c['time']}, {c['grams']:.1f} g, {c['cost']:.2f} (the profile's material price), {c['material']}",
             f"  nozzle {c['nozzle']} °C, bed {c['bed']} °C" + (f", chamber {c['chamber']} °C" + (f" (waits for {c['chamber_min']} °C)" if c.get("chamber_min") not in (None, "0") else "") if c.get("chamber") not in (None, "0") else "") + f", first layer {c['first_layer_time']}",
             f"  on the bed x {c['on_bed'][0][0]:.0f}…{c['on_bed'][1][0]:.0f}, y {c['on_bed'][0][1]:.0f}…{c['on_bed'][1][1]:.0f} mm" + ("" if c["fits_bed"] else "  NOT ON THE BED")]
    for a in c["air"]:
        lines.append(f"  in the air: {a['kind'].lower()} {a['mm']:.0f} mm at z {a['z']}, x {a['x'][0]}…{a['x'][1]}, y {a['y'][0]}…{a['y'][1]}")
    lines.append("  ready to print" if not c["verdict"] else "  " + "; ".join(c["verdict"]))
    return "\n".join(lines)


# ------------------------------------------------------------------ the log

LOG_DIR = None


def log(beside, entry):
    entry = {"at": datetime.datetime.now().isoformat(timespec="seconds"), **entry}
    with open(Path(LOG_DIR or Path(beside).parent) / "print-log.jsonl", "a") as f:
        f.write(json.dumps(entry, ensure_ascii=False) + "\n")


# ------------------------------------------------------------------ PrusaLink

def key(host):
    k = os.environ.get("PRUSALINK_KEY")
    if k:
        return k
    if sys.platform == "darwin":
        r = subprocess.run(["security", "find-generic-password", "-s", f"prusalink-{host}", "-w"], capture_output=True, text=True)
        if r.returncode == 0:
            return r.stdout.strip()
    sys.exit(f"no API key for {host}: the printer shows it under Settings > Network > PrusaLink; put it in PRUSALINK_KEY or in the keychain as prusalink-{host}")


def call(host, method, path, body=None, headers=None):
    req = urllib.request.Request(f"http://{host}{path}", data=body, method=method, headers={"X-Api-Key": key(host), **(headers or {})})
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            return r.status, r.read()
    except urllib.error.HTTPError as e:
        return e.code, e.read()
    except (urllib.error.URLError, OSError) as e:
        sys.exit(f"the printer {host} does not answer: {getattr(e, 'reason', e)} (is it on, and on this network?)")


# ------------------------------------------------------------------ commands

def cmd_slice(a):
    exe = slicer()
    data = datadir(exe)
    profiles = query(exe, data, a.printer)
    pp, fp = pick(profiles, a.printer, a.material, a.quality)
    results = []
    for stl in a.parts:
        stl = Path(stl)
        ways = lay(stl)
        area, way, axis, deg = ways[0]
        out = Path(a.out or stl.parent) / f"{stl.stem}-{a.material.lower()}.gcode"
        args = [exe, "--datadir", str(data), "--printer-profile", a.printer, "--print-profile", pp, "--material-profile", fp, "--binary-gcode=0"]
        if axis:
            args.append(f"--rotate-{axis}={deg}")
        args += ["--export-gcode", "-o", str(out), str(stl)]
        r = subprocess.run(args, capture_output=True, text=True)
        warn = [l for l in (r.stdout + r.stderr).splitlines() if re.search(r"warn|error|support|fail", l, re.I) and "=>" not in l]
        if r.returncode or not out.exists():
            sys.exit(f"PrusaSlicer did not slice {stl.name}:\n" + (r.stderr or r.stdout)[-2000:])
        c = read_gcode(out)
        c.update(part=str(stl), laid=way, flat_mm2=round(area), slicer_said=warn)
        if warn:
            c["verdict"].append("PrusaSlicer said: " + " / ".join(warn))
        log(stl, {"event": "sliced", "part": stl.name, "file": out.name, "material": fp, "print": pp, "printer": a.printer, "laid": way, "time": c["time"], "grams": c["grams"], "verdict": c["verdict"]})
        results.append(c)
    if a.json:
        print(json.dumps(results, indent=2, ensure_ascii=False))
    else:
        for c in results:
            print(f"{Path(c['part']).name} laid {c['laid']} ({c['flat_mm2']} mm² on the bed)")
            print(show(c))
    return 0 if all(not c["verdict"] for c in results) else 1


def cmd_check(a):
    cs = [read_gcode(f) for f in a.files]
    print(json.dumps(cs, indent=2, ensure_ascii=False) if a.json else "\n".join(show(c) for c in cs))
    return 0 if all(not c["verdict"] for c in cs) else 1


def cmd_send(a):
    f = Path(a.file)
    c = read_gcode(f)
    if c["verdict"] and not a.anyway:
        sys.exit(f"not sent: {'; '.join(c['verdict'])} (--anyway sends it all the same)")
    status, body = call(a.host, "PUT", f"/api/v1/files/usb/{urllib.parse.quote(f.name)}", f.read_bytes(),
                        {"Content-Type": "application/octet-stream", "Print-After-Upload": "?1" if a.start else "?0", "Overwrite": "?1"})
    if status not in (200, 201, 204):
        sys.exit(f"the printer answered {status}: {body[:400].decode(errors='replace')}")
    log(f, {"event": "sent", "file": f.name, "host": a.host, "started": a.start, "time": c["time"], "grams": c["grams"]})
    print(f"{f.name} is on the printer {a.host}" + (" and printing: watch the first layer" if a.start else "; start it on the printer or with --start"))
    return 0


def cmd_status(a):
    status, body = call(a.host, "GET", "/api/v1/status")
    print(body.decode(errors="replace") if status == 200 else f"the printer answered {status}")
    return 0 if status == 200 else 1


def cmd_profiles(a):
    exe = slicer()
    data = datadir(exe)
    if not a.printer:
        print("\n".join(printers(data)))
        return 0
    p = query(exe, data, a.printer)
    for pp in p["print_profiles"]:
        print(pp["name"])
    first = p["print_profiles"][0].get("filament_profiles", [])
    print("\nmaterials: " + ", ".join(f for f in first if f.startswith(("Prusament", "Generic"))))
    return 0


def cmd_done(a):
    log(Path(a.file), {"event": a.result, "file": Path(a.file).name, "note": a.note})
    print(f"written into {Path(LOG_DIR or Path(a.file).parent) / 'print-log.jsonl'}")
    return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("slice")
    s.add_argument("parts", nargs="+")
    s.add_argument("--material", default="PETG")
    s.add_argument("--quality", default="BALANCED", help="BALANCED, STRUCTURAL, SPEED, DRAFT, DETAIL")
    s.add_argument("--printer", default=PRINTER)
    s.add_argument("--out")
    s.add_argument("--json", action="store_true")
    c = sub.add_parser("check")
    c.add_argument("files", nargs="+")
    c.add_argument("--json", action="store_true")
    se = sub.add_parser("send")
    se.add_argument("file")
    se.add_argument("--host", required=True)
    se.add_argument("--start", action="store_true")
    se.add_argument("--anyway", action="store_true")
    st = sub.add_parser("status")
    st.add_argument("--host", required=True)
    pr = sub.add_parser("profiles")
    pr.add_argument("--printer")
    d = sub.add_parser("done")
    d.add_argument("file")
    d.add_argument("result", choices=["ok", "failed"])
    d.add_argument("note", nargs="?", default="")
    ap.add_argument("--log", help="the folder of print-log.jsonl; left out: beside the part")
    a = ap.parse_args()
    global LOG_DIR
    LOG_DIR = a.log
    return {"slice": cmd_slice, "check": cmd_check, "send": cmd_send, "status": cmd_status, "profiles": cmd_profiles, "done": cmd_done}[a.cmd](a)


if __name__ == "__main__":
    sys.exit(main())
