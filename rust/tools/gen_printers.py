#!/usr/bin/env python3
"""Build rust/core/src/printers.json from OrcaSlicer's printer profiles.

Usage:
  git clone --depth 1 --branch v2.5.3 --filter=blob:none --no-checkout \
      https://github.com/OrcaSlicer/OrcaSlicer.git orca
  cd orca && git sparse-checkout set --no-cone '/resources/profiles/*.json' \
      '/resources/profiles/*/machine/*.json' && git checkout v2.5.3 && cd ..
  python3 rust/tools/gen_printers.py orca/resources/profiles > rust/core/src/printers.json

One entry per printer model, the 0.4 mm nozzle variant when there is one.
Fields: v vendor, n preset name, m model, area printable_area bbox [x0, y0, x1, y1],
c 1 for round beds, h printable height, ex bed_exclude_area bbox or [], nz nozzle
diameters, var printer_variant, p default process, f default filament.
"""
import json
import os
import sys


def load_vendor(root, vendor):
    try:
        idx = json.load(open(os.path.join(root, vendor + ".json"), encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    by_name = {}
    for m in idx.get("machine_list", []):
        p = os.path.join(root, vendor, m["sub_path"])
        try:
            by_name[m["name"]] = json.load(open(p, encoding="utf-8"))
        except (OSError, ValueError):
            pass
    return by_name


def resolve(by_name, name, seen=()):
    d = by_name.get(name)
    if d is None or name in seen:
        return {}
    base = resolve(by_name, d["inherits"], seen + (name,)) if d.get("inherits") else {}
    out = dict(base)
    out.update(d)
    return out


def pts(v):
    out = []
    for s in v or []:
        try:
            x, y = s.split("x")
            out.append((float(x), float(y)))
        except ValueError:
            pass
    return out


def main():
    root = sys.argv[1]
    vendors = sorted(f[:-5] for f in os.listdir(root) if f.endswith(".json") and os.path.isdir(os.path.join(root, f[:-5])))
    rows = []
    for v in vendors:
        by_name = load_vendor(root, v)
        models = {}
        for name, d in by_name.items():
            if str(d.get("instantiation", "")).lower() != "true":
                continue
            r = resolve(by_name, name)
            area = pts(r.get("printable_area"))
            if len(area) < 3:
                continue
            xs, ys = [p[0] for p in area], [p[1] for p in area]
            try:
                h = float(r.get("printable_height", 0))
            except ValueError:
                h = 0
            if h <= 0:
                continue
            ex = pts(r.get("bed_exclude_area"))
            nz = r.get("nozzle_diameter") or ["0.4"]
            fil = r.get("default_filament_profile") or [""]
            row = {
                "v": v, "n": name, "m": r.get("printer_model") or name,
                "area": [min(xs), min(ys), max(xs), max(ys)], "c": int(len(area) > 8), "h": h,
                "ex": [min(p[0] for p in ex), min(p[1] for p in ex), max(p[0] for p in ex), max(p[1] for p in ex)] if len(ex) >= 3 else [],
                "nz": nz, "var": r.get("printer_variant", ""),
                "p": r.get("default_print_profile", ""), "f": fil[0] if isinstance(fil, list) else fil,
            }
            models.setdefault(row["m"], []).append(row)
        for m, lst in sorted(models.items()):
            # the 0.4 nozzle variant, else the first by name
            lst.sort(key=lambda r: (r["nz"][0] != "0.4", r["n"]))
            rows.append(lst[0])
    rows.sort(key=lambda r: (r["v"].lower(), r["m"].lower()))
    json.dump(rows, sys.stdout, separators=(",", ":"), ensure_ascii=False)
    sys.stdout.write("\n")
    print(f"{len(rows)} printers from {len(vendors)} vendors", file=sys.stderr)


if __name__ == "__main__":
    main()
