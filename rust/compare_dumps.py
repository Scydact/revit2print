#!/usr/bin/env python3
"""Compare Python and Rust clean dumps: element split, scores, keep sets."""
import json, sys
import numpy as np
p, r = (json.load(open(f)) for f in sys.argv[1:3])
thr = float(sys.argv[3]) if len(sys.argv) > 3 else 0.04
print("elements py/rs:", p["elements"], r["elements"], " verts:", p["verts"], r["verts"], " units:", p["units"], r["units"])
print("starts identical:", p["starts"] == r["starts"])
if p["starts"] != r["starts"]:
    sys.exit(1)
sp, sr = np.array(p["scores"]), np.array(r["scores"])
kp, kr = np.array(p["keep"], bool), np.array(r["keep"], bool)
print(f"score corr {np.corrcoef(sp, sr)[0,1]:.4f}, mean |diff| {np.abs(sp-sr).mean():.4f}, max |diff| {np.abs(sp-sr).max():.4f}")
print("stairs identical:", sorted(p["stairs"]) == sorted(r["stairs"]), " thin identical:", p["thin"] == r["thin"])
vp, vr = sp >= thr, sr >= thr
print(f"visible py {vp.sum()} rs {vr.sum()}, agree {np.mean(vp == vr)*100:.2f}%")
print(f"kept py {kp.sum()} rs {kr.sum()}, agree {np.mean(kp == kr)*100:.2f}%  ({(kp != kr).sum()} differ)")
st = np.array(p["starts"]); n = np.diff(st)
print(f"tris out py {n[kp].sum()} rs {n[kr].sum()}")
for e in np.where(kp != kr)[0][:30]:
    print(f"  elem {e}: py {sp[e]:.4f} rs {sr[e]:.4f} keep py {int(kp[e])} rs {int(kr[e])} tris {n[e]}")
