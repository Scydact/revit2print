#!/usr/bin/env python3
"""Run the CLEAN step of revit2print.py and dump per-element results as JSON,
for comparison with the Rust spike (rust/target/release/r2p-clean --dump).

  .venv/bin/python python/tools/py_clean_dump.py MODEL.stl --scale 75 --out py.json
"""
import argparse, json, os, sys, time
import numpy as np
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import revit2print as r

ap = argparse.ArgumentParser()
ap.add_argument("stl"); ap.add_argument("--scale", type=float, required=True)
ap.add_argument("--threshold", type=float, default=0.04)
ap.add_argument("--min-feature", type=float, default=0.4)
ap.add_argument("--out", required=True)
a = ap.parse_args()

T = {}; t = time.time()
def lap(k):
    global t
    n = time.time(); T[k] = round(n - t, 3); t = n; print(f"{k}: {T[k]:.2f}s", flush=True)

V = r.load_stl(a.stl); lap("load")
unit, why = r.detect_units(V); V *= r.UNITS[unit]; lap("units")
P, F = r.weld(V); del V; lap("weld")
lab, nc = r.bodies(F, len(P)); lap("elements")
N, ar = r.tri_normals(P, F); lap("normals")
stairs = r.find_stairs(P, F, N, ar, lab); lap("stairs")
score = r.visibility_scores(P, F, lab, nc, N, ar); lap("visibility")
mn = np.full((nc, 3), np.inf); mx = np.full((nc, 3), -np.inf)
for j in range(3):
    np.minimum.at(mn, lab, P[F[:, j]]); np.maximum.at(mx, lab, P[F[:, j]])
thin = (mx - mn).min(1) * 1000 / a.scale < a.min_feature
keep = score >= a.threshold
if stairs: keep[np.array(stairs)] = True
keep &= ~thin; lap("thin")
starts = np.searchsorted(lab, np.arange(nc)).tolist() + [len(F)]
json.dump({"units": unit, "verts": int(len(P)), "elements": nc, "times": T, "starts": starts,
           "scores": [round(float(s), 5) for s in score], "stairs": stairs,
           "thin": thin.astype(int).tolist(), "keep": keep.astype(int).tolist()}, open(a.out, "w"))
print(f"elements {nc}, visible {(score >= a.threshold).sum()}, stairs {len(stairs)}, kept {keep.sum()}, "
      f"tris out {int(np.diff(starts)[keep].sum())}, total {sum(T.values()):.1f}s")
