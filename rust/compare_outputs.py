#!/usr/bin/env python3
"""Compare a Python and a Rust revit2print output folder: report fields and
per-part mesh stats (triangles, volume, bounds, watertight)."""
import json, os, sys
import numpy as np, trimesh

a, b = sys.argv[1:3]
ra, rb = (json.load(open(os.path.join(d, "report.json"))) for d in (a, b))
for k in ["units", "clean", "model_size_mm", "rotated_90", "pieces_by_scale", "cuts_mm", "pieces", "elements_cut", "plates"]:
    same = ra.get(k) == rb.get(k)
    print(f"{'=' if same else '!'} {k}: py {ra.get(k)}" + ("" if same else f"\n    rs {rb.get(k)}"))
pa = {p["name"]: p for p in ra.get("parts", [])}; pb = {p["name"]: p for p in rb.get("parts", [])}
print(f"parts py {len(pa)} rs {len(pb)}, same names: {sorted(pa) == sorted(pb)}")
print(f"{'part':12} {'tris py/rs':>17} {'vol py':>10} {'vol rs':>10} {'dV%':>6} {'wt py/rs':>9} {'plate py/rs':>11} bounds max diff")
for n in sorted(set(pa) | set(pb)):
    if n not in pa or n not in pb:
        print(n, "missing in", "py" if n not in pa else "rs"); continue
    ma = trimesh.load(os.path.join(a, "parts", n + ".stl")); mb = trimesh.load(os.path.join(b, "parts", n + ".stl"))
    va, vb = abs(ma.volume), abs(mb.volume)
    db = np.abs(ma.bounds - mb.bounds).max()
    print(f"{n:12} {len(ma.faces):>8}/{len(mb.faces):<8} {va:10.1f} {vb:10.1f} {100*(vb-va)/max(va,1e-9):6.2f} "
          f"{str(ma.is_watertight)[0]}/{str(mb.is_watertight)[0]:>7} {pa[n].get('plate')}/{pb[n].get('plate'):<9} {db:.3f}")
for name in ["clean_full.stl"]:
    ma = trimesh.load(os.path.join(a, name)); mb = trimesh.load(os.path.join(b, name))
    print(f"{name}: tris {len(ma.faces)} / {len(mb.faces)}, bounds diff {np.abs(ma.bounds - mb.bounds).max():.3f} mm")
