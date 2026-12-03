#!/usr/bin/env python3
"""
revit2print.py - Revit STL export -> cleaned, scaled, bed-sized print parts.

FROZEN REFERENCE (2026-12-03), not maintained: the base pipeline only. The Rust version
(../rust) has every later feature (printers, scale models, floors, slivers, plate
optimisation, labels, 3MF, web app); use that.

  1. CLEAN  keep only elements visible from outside (+ stairs), drop features
            too thin to print at the chosen scale
  2. SCALE  detect export units (m/mm/cm/ft/in), scale to model millimetres
  3. SPLIT  fewest pieces that fit the bed; cut planes placed where they cross
            the fewest elements (usually slab tops and gaps between blocks);
            pieces packed onto as few plates as possible

Usage
  python3 revit2print.py MODEL.stl --scale 75 --bed bambu
  python3 revit2print.py MODEL.stl --scale 100 --bed 250x210x220 --units ft
  python3 revit2print.py MODEL.stl --scale 75 --dry-run      # report only

Output folder <MODEL>_print/ :
  clean_full.stl      whole cleaned model at print scale (for a look)
  parts/P01_x0y0z0.stl ...   one file per piece, in assembled position
  plates/plate_01.stl ...    pieces laid out per bed, ready to slice
  assembly.png        piece map (plan + elevation)
  report.json         everything that was decided and why

Requires: pip install trimesh rtree scipy numpy embreex pillow
"""
import argparse, json, math, os, sys, time
import numpy as np

BEDS = {  # usable X, Y, Z in mm
    "bambu": (256, 256, 256),      # X1 / P1 / A1
    "a1mini": (180, 180, 180),
    "mk4": (250, 210, 220),
    "core-one": (250, 220, 270),
    "xl": (360, 360, 360),
    "ender3": (220, 220, 250),
    "k1": (220, 220, 250),
}
UNITS = {"m": 1.0, "mm": 0.001, "cm": 0.01, "ft": 0.3048, "in": 0.0254}

T0 = time.time()
def log(*a):
    print(f"[{time.time()-T0:6.1f}s]", *a, flush=True)


def build_parser():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("stl")
    ap.add_argument("--scale", type=float, required=True, help="denominator, e.g. 75 for 1:75")
    ap.add_argument("--bed", default="bambu", help=f"preset {list(BEDS)} or WxDxH in mm")
    ap.add_argument("--units", default="auto", choices=["auto"] + list(UNITS))
    ap.add_argument("--margin", type=float, default=5.0, help="XY margin per side for brim/skirt, mm")
    ap.add_argument("--threshold", type=float, default=0.04, help="exterior visibility cut-off")
    ap.add_argument("--min-feature", type=float, default=0.4, help="drop elements thinner than this at print scale, mm (0=off)")
    ap.add_argument("--keep-interior", action="store_true", help="skip exterior-only cleanup")
    ap.add_argument("--no-rotate", action="store_true", help="do not try 90 deg rotation in plan")
    ap.add_argument("--out", help="output folder (default <stl>_print)")
    ap.add_argument("--dry-run", action="store_true", help="report only, write no meshes")
    ap.add_argument("--no-exploded", action="store_true", help="skip the exploded view image")
    ap.add_argument("--no-labels", action="store_true", help="exploded view without piece labels")
    return ap


# ---------------------------------------------------------------- load
def load_stl(path):
    size = os.path.getsize(path)
    with open(path, "rb") as f:
        f.seek(80)
        n = int(np.frombuffer(f.read(4), "<u4")[0])
    if 84 + 50 * n == size:  # binary
        dt = np.dtype([("n", "<f4", 3), ("v", "<f4", (3, 3)), ("a", "<u2")])
        t = np.memmap(path, dt, "r", offset=84, shape=(n,))
        return np.asarray(t["v"]).astype(np.float32)
    import trimesh
    m = trimesh.load(path, force="mesh", process=False)
    return m.triangles.astype(np.float32)


def weld(V):
    """triangles (n,3,3) -> unique verts P, faces F"""
    n = len(V)
    lo = V.reshape(-1, 3).min(0)
    ext = (V.reshape(-1, 3).max(0) - lo).max()
    qstep = max(ext / 1.5e6, 1e-9)
    key = np.empty((n, 3), np.int64)
    for k in range(3):  # per corner, keeps memory low
        q = np.round((V[:, k, :].astype(np.float64) - lo) / qstep).astype(np.int64)
        key[:, k] = (q[:, 0] << 42) | (q[:, 1] << 21) | q[:, 2]
    del q
    u, inv = np.unique(key.ravel(), return_inverse=True)
    F = inv.reshape(n, 3).astype(np.int32)
    P = np.empty((len(u), 3), np.float32)
    P[F.ravel()] = V.reshape(-1, 3)
    return P, F


def bodies(F, nv):
    """Revit elements: welded components, split again at file-order runs
    (Revit writes one element at a time, so joined walls separate)."""
    from scipy.sparse import coo_matrix
    from scipy.sparse.csgraph import connected_components
    r = np.concatenate([F[:, 0], F[:, 1]]); c = np.concatenate([F[:, 1], F[:, 2]])
    g = coo_matrix((np.ones(len(r), np.int8), (r, c)), shape=(nv, nv))
    _, vl = connected_components(g, directed=False)
    fl = vl[F[:, 0]]
    lab = np.concatenate([[0], np.cumsum(fl[1:] != fl[:-1])])
    return lab, int(lab[-1]) + 1


# ---------------------------------------------------------------- units
def detect_units(V):
    """Floor-to-floor height from big horizontal surfaces -> unit guess."""
    P = V.reshape(-1, 3)
    ext = P.max(0) - P.min(0)
    N = np.cross(V[:, 1] - V[:, 0], V[:, 2] - V[:, 0])
    ar = np.linalg.norm(N, axis=1) / 2
    up = N[:, 2] / np.maximum(2 * ar, 1e-30) > 0.99
    z = V[up, 0, 2]; a = ar[up]
    step = ext[2] / 2000 if ext[2] > 0 else 1
    zb = np.round(z / step).astype(np.int64)
    u, inv = np.unique(zb, return_inverse=True)
    area = np.bincount(inv, a)
    foot = ext[0] * ext[1]
    lv = np.sort(u[area > 0.15 * foot] * step)
    # merge levels closer than 5% of height (slab top/bottom, finishes)
    m = []
    for v in lv:
        if not m or v - m[-1] > 0.05 * max(ext[2], 1e-9):
            m.append(v)
    guess, why = None, ""
    if len(m) >= 3:
        s = float(np.median(np.diff(m)))
        for unit, f in UNITS.items():
            if 2.4 <= s * f <= 6.0:
                guess, why = unit, f"floor-to-floor {s:.3g} {unit} = {s*f:.2f} m over {len(m)} levels"
                break
    if guess is None:  # fallback on overall size
        big = ext.max()
        guess = "mm" if big > 1500 else "m"
        why = f"fallback from overall size {big:.4g} (no clear floor levels)"
    return guess, why


# ---------------------------------------------------------------- clean
def tri_normals(P, F, chunk=2_000_000):
    N = np.empty((len(F), 3), np.float32); ar = np.empty(len(F), np.float32)
    for i in range(0, len(F), chunk):
        f = F[i:i + chunk]
        n = np.cross(P[f[:, 1]] - P[f[:, 0]], P[f[:, 2]] - P[f[:, 0]])
        a = np.linalg.norm(n, axis=1)
        N[i:i + chunk] = n / np.maximum(a, 1e-30)[:, None]; ar[i:i + chunk] = a / 2
    return N, ar


def visibility_scores(P, F, lab, nc, N, ar, samples=150, nrays=24, seed=0):
    import trimesh
    try:
        from trimesh.ray.ray_pyembree import RayMeshIntersector
    except Exception:
        from trimesh.ray.ray_triangle import RayMeshIntersector
    n = len(F)
    o = np.argsort(lab, kind="stable"); cum = np.cumsum(ar[o].astype(np.float64))
    st = np.searchsorted(lab[o], np.arange(nc)); en = np.searchsorted(lab[o], np.arange(nc), "right")
    c0 = np.where(st > 0, cum[np.maximum(st - 1, 0)], 0.0); tot = cum[en - 1] - c0
    rng = np.random.default_rng(seed)
    S = samples
    score = np.zeros(nc)
    R = RayMeshIntersector(trimesh.Trimesh(P.astype(np.float64), F, process=False, validate=False))
    k = np.arange(nrays) + 0.5
    ph = np.arccos(1 - 2 * k / nrays); th = np.pi * (1 + 5 ** 0.5) * k
    dirs = np.c_[np.cos(th) * np.sin(ph), np.sin(th) * np.sin(ph), np.cos(ph)]
    eps = 1e-3  # metres
    chunk = max(1, 400000 // S)
    for b0 in range(0, nc, chunk):
        bs = np.arange(b0, min(nc, b0 + chunk))
        u = c0[bs, None] + rng.random((len(bs), S)) * tot[bs, None]
        pick = o[np.minimum(np.searchsorted(cum, u.ravel()), n - 1)]
        w1 = rng.random(len(pick)); w2 = rng.random(len(pick)); m = w1 + w2 > 1
        w1[m] = 1 - w1[m]; w2[m] = 1 - w2[m]
        p0 = P[F[pick, 0]].astype(np.float64)
        pts = p0 + w1[:, None] * (P[F[pick, 1]] - p0) + w2[:, None] * (P[F[pick, 2]] - p0)
        nrm = N[pick].astype(np.float64)
        esc = np.zeros((2, len(pts))); cnt = np.zeros(len(pts))
        for d in dirs:
            for s, sg in enumerate((1, -1)):
                f = (nrm @ d) * sg > 0
                if not f.any():
                    continue
                hit = R.intersects_any(pts[f] + nrm[f] * sg * eps, np.tile(d, (f.sum(), 1)))
                esc[s, f] += ~hit; cnt[f] += 0.5
        pp = esc.max(0) / np.maximum(cnt, 1)
        score[bs] = pp.reshape(len(bs), S).mean(1)
    return score


def find_stairs(P, F, N, ar, lab):
    up = (N[:, 2] > 0.99) & (ar > 1e-6)
    zl = np.round(P[F[up, 0], 2] * 100).astype(np.int64)  # cm, metres input
    k2 = np.unique(np.c_[lab[up], zl], axis=0)
    out = []
    starts = np.r_[0, np.where(np.diff(k2[:, 0]) != 0)[0] + 1, len(k2)]
    for i in range(len(starts) - 1):
        seg = k2[starts[i]:starts[i + 1]]
        zs = seg[:, 1] / 100
        if len(zs) < 10 or zs.max() - zs.min() < 1.5:
            continue
        lv = [zs[0]]
        for v in zs[1:]:
            if v - lv[-1] > 0.05:
                lv.append(v)
        rises = np.diff(lv)
        if len(lv) >= 8 and np.median(rises) < 0.25:
            out.append(int(seg[0, 0]))
    return out


# ---------------------------------------------------------------- split
def plan_cuts(lo, hi, L, B, w, step=1.0, tol=0.05):
    """Choose k-1 cut positions in [0,L] (mm) so every piece <= B, crossing
    as few elements as possible. lo/hi: element intervals, w: weights."""
    k = max(1, math.ceil(L / B - 1e-9))
    if k == 1:
        return [], 0.0
    G = np.arange(0, L + step, step)
    cost = np.zeros(len(G))
    # elements straddling p: lo+tol < p < hi-tol  (difference-array trick)
    a = np.searchsorted(G, lo + tol, "right"); b = np.searchsorted(G, hi - tol, "left")
    ok = b > a
    np.add.at(cost, a[ok], w[ok]); np.add.at(cost, b[ok], -w[ok])
    cost = np.cumsum(cost)
    W = int(B / step); minw = int(10 / step)
    INF = 1e18
    # dp over cut index j and grid position
    prev = np.full(len(G), INF); prev[0] = 0.0
    back = []
    for j in range(k - 1):
        cur = np.full(len(G), INF); arg = np.zeros(len(G), int)
        for i in range(len(G)):
            lo_i, hi_i = max(0, i - W), i - minw
            if hi_i < lo_i:
                continue
            seg = prev[lo_i:hi_i + 1]
            m = int(np.argmin(seg))
            if seg[m] < INF:
                # tiny tie-break toward even pieces
                cur[i] = seg[m] + cost[i] + 1e-3 * abs(G[i] - (j + 1) * L / k) / B; arg[i] = lo_i + m
        back.append(arg); prev = cur
    # last piece must reach L
    end = len(G) - 1
    cand = np.arange(max(0, end - W), end - minw + 1)
    i = cand[np.argmin(prev[cand])]
    total = prev[i]
    cuts = [G[i]]
    for j in range(k - 2, 0, -1):
        i = back[j][i]; cuts.append(G[i])
    return sorted(float(c) for c in cuts), float(total)


def pack_plates(sizes, bx, by, gap=5.0):
    """Greedy shelf packing of piece footprints (w,d) onto beds.
    Returns per plate a list of (piece, x, y, rotated)."""
    order = sorted(range(len(sizes)), key=lambda i: -sizes[i][0] * sizes[i][1])
    plates = []
    for i in order:
        w, d = sizes[i]; done = False
        for pl in plates:
            for rot, (ww, dd) in ((0, (w, d)), (1, (d, w))):
                for sh in pl["sh"]:
                    if sh[2] + ww <= bx and dd <= sh[1]:
                        pl["it"].append((i, sh[2], sh[0], rot)); sh[2] += ww + gap; done = True; break
                if done: break
                y0 = pl["sh"][-1][0] + pl["sh"][-1][1] + gap
                if y0 + dd <= by and ww <= bx:
                    pl["sh"].append([y0, dd, ww + gap]); pl["it"].append((i, 0, y0, rot)); done = True; break
            if done: break
        if not done:
            rot = 0 if (w <= bx and d <= by) else 1
            ww, dd = (w, d) if rot == 0 else (d, w)
            plates.append({"it": [(i, 0, 0, rot)], "sh": [[0, dd, ww + gap]]})
    return [p["it"] for p in plates]


# ---------------------------------------------------------------- exploded view
PIECE_COLOURS = np.array([[230, 90, 70], [70, 140, 220], [90, 180, 90], [220, 170, 50], [160, 100, 200],
                          [60, 190, 190], [240, 130, 170], [130, 110, 80], [120, 160, 40], [90, 90, 170]])


def render_exploded(pieces, path, W=900, H=640, labels=True):
    """Two iso views of the pieces pulled apart along their cut grid, one
    colour per piece, labelled. pieces: list of (label, (ix,iy,iz), tris (n,3,3) mm).
    Uses Embree ray casting when available, else a numpy z-buffer."""
    from PIL import Image, ImageDraw
    sizes = np.array([np.ptp(t.reshape(-1, 3), 0) for _, _, t in pieces])
    gap = max(10.0, 0.12 * float(np.median(sizes.max(1))))
    T, C, cen = [], [], []
    for k, (_, (ix, iy, iz), t) in enumerate(pieces):
        tt = t.astype(np.float32) + np.array([ix, iy, iz], np.float32) * gap
        T.append(tt); C.append(np.repeat(PIECE_COLOURS[[k % len(PIECE_COLOURS)]], len(tt), 0))
        cen.append(tt.reshape(-1, 3).mean(0))
    T = np.concatenate(T); C = np.concatenate(C); cen = np.array(cen)
    N = np.cross(T[:, 1] - T[:, 0], T[:, 2] - T[:, 0])
    N /= np.maximum(np.linalg.norm(N, axis=1), 1e-30)[:, None]
    P = T.reshape(-1, 3); lo, hi = P.min(0), P.max(0); c = (lo + hi) / 2
    L = np.array([.4, -.5, .75]); L /= np.linalg.norm(L)
    shade = (0.35 + 0.65 * np.abs(N @ L))[:, None]
    try:
        import embreex  # noqa: F401  (fast path only when Embree is present)
        import trimesh
        from trimesh.ray.ray_pyembree import RayMeshIntersector
        R = RayMeshIntersector(trimesh.Trimesh(P, np.arange(len(P)).reshape(-1, 3), process=False, validate=False))
    except Exception:
        R = None

    def basis(dirv):
        d = np.array(dirv, float); d /= np.linalg.norm(d)
        r = np.cross(d, [0, 0, 1.]); r /= np.linalg.norm(r); u = np.cross(r, d)
        return d, r, u

    def shot(dirv):
        d, r, u = basis(dirv)
        # fit the projected bounding box to the image
        corners = np.array([[x, y, z] for x in (lo[0], hi[0]) for y in (lo[1], hi[1]) for z in (lo[2], hi[2])]) - c
        span = max(np.ptp(corners @ r) / W, np.ptp(corners @ u) / H) * 1.06  # mm per pixel
        img = np.full((H * W, 3), 255, np.uint8)
        if R is not None:
            X, Y = np.meshgrid((np.arange(W) - W / 2) * span, -(np.arange(H) - H / 2) * span)
            O = (c - d * 4 * np.ptp(P, 0).max() + X[..., None] * r + Y[..., None] * u).reshape(-1, 3)
            tri = R.intersects_first(O, np.tile(d, (len(O), 1)))
            h = tri >= 0
            img[h] = (C[tri[h]] * shade[tri[h]]).astype(np.uint8)
        else:  # z-buffer: sample each triangle densely enough to cover its pixels
            px = ((P - c) @ r) / span + W / 2; py = -((P - c) @ u) / span + H / 2; pz = (P - c) @ d
            px, py, pz = (a.reshape(-1, 3) for a in (px, py, pz))
            ext = np.maximum(np.ptp(px, 1), np.ptp(py, 1))
            zbuf = np.full(H * W, np.inf)
            col = (C * shade).astype(np.uint8)
            # samples per edge: 1.5 per pixel, bucketed to powers of 1.25 to keep loops few
            kk = np.ceil(1.25 ** np.ceil(np.log(np.maximum(1.5 * ext, 1)) / np.log(1.25))).astype(int)
            for k in np.unique(kk):
                sel = np.where(kk == k)[0]
                g = np.linspace(0, 1, k + 2)
                a_, b_ = np.meshgrid(g, g); m_ = a_ + b_ <= 1; a_, b_ = a_[m_], b_[m_]
                for s0 in range(0, len(sel), max(1, 2_000_000 // len(a_))):
                    s = sel[s0:s0 + max(1, 2_000_000 // len(a_))]
                    def bar(q):
                        return q[s, 0, None] + a_ * (q[s, 1, None] - q[s, 0, None]) + b_ * (q[s, 2, None] - q[s, 0, None])
                    xi = bar(px).astype(int); yi = bar(py).astype(int); zz = bar(pz)
                    ok = (xi >= 0) & (xi < W) & (yi >= 0) & (yi < H)
                    pix = (yi * W + xi)[ok]; zz = zz[ok]; tid = np.broadcast_to(s[:, None], ok.shape)[ok]
                    o = np.lexsort((zz, pix)); pix, zz, tid = pix[o], zz[o], tid[o]
                    first = np.r_[True, pix[1:] != pix[:-1]]
                    pix, zz, tid = pix[first], zz[first], tid[first]
                    better = zz < zbuf[pix]
                    zbuf[pix[better]] = zz[better]; img[pix[better]] = col[tid[better]]
        im = Image.fromarray(img.reshape(H, W, 3))
        dr = ImageDraw.Draw(im)
        for (lbl, _, _), q in zip(pieces, cen if labels else []):
            x = (q - c) @ r / span + W / 2; y = -((q - c) @ u) / span + H / 2
            dr.rectangle([x - 14, y - 7, x + 14, y + 7], fill="white", outline="black")
            dr.text((x - 11, y - 6), lbl, fill="black")
        return im

    a, b = shot([-1, 1.3, -.8]), shot([1, -1.3, -.8])
    out = Image.new("RGB", (2 * W, H + 22), "white")
    out.paste(a, (0, 22)); out.paste(b, (W, 22))
    ImageDraw.Draw(out).text((8, 5), f"EXPLODED VIEW  {len(pieces)} pieces  (front-left and back-right)", fill="black")
    out.save(path)


# ---------------------------------------------------------------- main
def main(argv=None):
    """Run the full pipeline. argv: list of CLI args (None = sys.argv)."""
    global T0
    T0 = time.time()
    a = build_parser().parse_args(argv)

    bed = BEDS.get(a.bed.lower()) or tuple(float(x) for x in a.bed.lower().split("x"))
    Bx, By, Bz = bed[0] - 2 * a.margin, bed[1] - 2 * a.margin, bed[2]
    out = a.out or os.path.splitext(a.stl)[0] + "_print"
    rep = {"input": os.path.basename(a.stl), "scale": f"1:{a.scale:g}", "bed_mm": bed, "margin_mm": a.margin}

    V = load_stl(a.stl); n0 = len(V); log("triangles", n0)
    unit, why = (a.units, "given") if a.units != "auto" else detect_units(V)
    V *= UNITS[unit]  # -> metres
    log(f"units: {unit} ({why})"); rep["units"] = {"unit": unit, "reason": why}

    P, F = weld(V); del V
    lab, nc = bodies(F, len(P)); log("elements", nc)

    # ---- 1. clean
    keep = np.ones(nc, bool)
    Nn, ar = tri_normals(P, F)
    stairs = find_stairs(P, F, Nn, ar, lab)
    if not a.keep_interior:
        score = visibility_scores(P, F, lab, nc, Nn, ar)
        keep = score >= a.threshold
        log(f"exterior: {keep.sum()} / {nc} elements visible from outside")
    if stairs:
        keep[np.array(stairs)] = True
    log(f"stairs kept: {len(stairs)}")
    # thin features at print scale
    del Nn, ar
    mn = np.full((nc, 3), np.inf); mx = np.full((nc, 3), -np.inf)
    for j in range(3):
        for i in range(0, len(F), 2_000_000):
            sl = slice(i, i + 2_000_000)
            np.minimum.at(mn, lab[sl], P[F[sl, j]]); np.maximum.at(mx, lab[sl], P[F[sl, j]])
    thin_mm = (mx - mn).min(1) * 1000 / a.scale
    thin = thin_mm < a.min_feature
    if a.min_feature > 0:
        thin_dropped = int((keep & thin).sum()); keep &= ~thin
        log(f"too thin (<{a.min_feature} mm at 1:{a.scale:g}): {thin_dropped} elements dropped")
    else:
        thin_dropped = 0
    rep["clean"] = {"elements_in": nc, "stairs_kept": len(stairs), "thin_dropped": thin_dropped,
                    "elements_out": int(keep.sum())}

    kf = keep[lab]
    F = F[kf]; lab = lab[kf]
    rel = -np.ones(nc, int); rel[np.where(keep)[0]] = np.arange(keep.sum()); lab = rel[lab]; nc = int(keep.sum())
    mn, mx = mn[keep], mx[keep]
    rep["clean"]["triangles_out"] = int(len(F)); rep["clean"]["triangles_in"] = n0
    log(f"kept {nc} elements, {len(F)} / {n0} triangles")

    # ---- 2. scale  (metres -> model mm), sit on z=0, min corner at origin
    s = 1000.0 / a.scale
    used = np.unique(F)
    base = P[used].min(0)
    P = ((P.astype(np.float64) - base) * s).astype(np.float64); mn = (mn - base) * s; mx = (mx - base) * s
    size = P[used].max(0)
    # rotation in plan if it gives fewer pieces
    def count(sz):
        return math.ceil(sz[0] / Bx - 1e-9) * math.ceil(sz[1] / By - 1e-9) * math.ceil(sz[2] / Bz - 1e-9)
    rot = (not a.no_rotate) and count([size[1], size[0], size[2]]) < count(size)
    if rot:
        P[:, [0, 1]] = np.c_[P[:, 1], size[0] - P[:, 0]]
        mn2 = np.c_[mn[:, 1], size[0] - mx[:, 0], mn[:, 2]]; mx2 = np.c_[mx[:, 1], size[0] - mn[:, 0], mx[:, 2]]
        mn, mx = mn2, mx2; size = np.array([size[1], size[0], size[2]])
    log(f"model size at 1:{a.scale:g}: {size.round(1)} mm{' (rotated 90 deg)' if rot else ''}")
    rep["model_size_mm"] = size.round(1).tolist(); rep["rotated_90"] = bool(rot)

    # pieces vs scale, so the user can pick a friendlier scale next time
    tbl = {}
    for sc in sorted({50, 75, 100, 125, 150, 200, 250, 300, a.scale}):
        sz = size * a.scale / sc
        tbl[f"1:{sc:g}"] = min(count(sz), count([sz[1], sz[0], sz[2]]))
    rep["pieces_by_scale"] = tbl
    log("pieces by scale:", tbl)

    # ---- 3. split
    tri_per = np.bincount(lab, minlength=nc)
    w = 1.0 + tri_per / 5000.0
    cuts = {}
    for ax, Bm, name in ((0, Bx, "x"), (1, By, "y"), (2, Bz, "z")):
        c, cost = plan_cuts(mn[:, ax], mx[:, ax], size[ax], Bm, w)
        cuts[name] = c
        log(f"{name}: {len(c)+1} piece(s), cuts at {[round(v,1) for v in c]} mm, crossing cost {cost:.1f}")
    rep["cuts_mm"] = cuts
    edges = [np.r_[0, cuts[k], size[i]] for i, k in enumerate("xyz")]
    cells = [(ix, iy, iz) for iz in range(len(edges[2]) - 1) for iy in range(len(edges[1]) - 1) for ix in range(len(edges[0]) - 1)]
    rep["pieces"] = len(cells)

    if a.dry_run:
        os.makedirs(out, exist_ok=True)
        json.dump(rep, open(os.path.join(out, "report.json"), "w"), indent=1)
        log("dry run, report written"); return rep

    import trimesh
    os.makedirs(os.path.join(out, "parts"), exist_ok=True); os.makedirs(os.path.join(out, "plates"), exist_ok=True)
    order = np.argsort(lab, kind="stable"); ls = lab[order]
    st = np.searchsorted(ls, np.arange(nc)); en = np.searchsorted(ls, np.arange(nc), "right")
    tol = 0.05
    def cell_range(ax, lo, hi):
        e = edges[ax]
        i0 = max(0, np.searchsorted(e, lo + tol, "right") - 1)
        i1 = min(len(e) - 2, np.searchsorted(e, hi - tol, "right") - 1)
        return range(i0, max(i0, i1) + 1)
    piece_tris = {c: [] for c in cells}
    n_cut = 0
    for b in range(nc):
        fb = F[order[st[b]:en[b]]]
        rx, ry, rz = (cell_range(i, mn[b, i], mx[b, i]) for i in range(3))
        if len(rx) * len(ry) * len(rz) == 1:
            piece_tris[(rx[0], ry[0], rz[0])].append(P[fb]); continue
        n_cut += 1
        uu, ii = np.unique(fb, return_inverse=True)
        m = trimesh.Trimesh(P[uu], ii.reshape(-1, 3), process=True, validate=False)
        cap = m.is_watertight
        for ix in rx:
            for iy in ry:
                for iz in rz:
                    mm = m
                    for ax, i in ((0, ix), (1, iy), (2, iz)):
                        e = edges[ax]
                        for val, sign in ((e[i], 1), (e[i + 1], -1)):
                            if mn[b, ax] < val < mx[b, ax] and len(mm.faces):
                                nrm = np.zeros(3); nrm[ax] = sign; org = np.zeros(3); org[ax] = val
                                try:
                                    mm = mm.slice_plane(org, nrm, cap=cap)
                                except Exception:
                                    mm = mm.slice_plane(org, nrm, cap=False)
                    if len(mm.faces):
                        piece_tris[(ix, iy, iz)].append(mm.triangles)
    log(f"elements cut across pieces: {n_cut}")
    rep["elements_cut"] = n_cut

    # write parts and full model
    parts = []
    allt = []
    for k, c in enumerate(cells, 1):
        if not piece_tris[c]:
            continue
        T = np.concatenate(piece_tris[c]); allt.append(T)
        name = f"P{k:02d}_x{c[0]}y{c[1]}z{c[2]}"
        trimesh.Trimesh(T.reshape(-1, 3), np.arange(len(T) * 3).reshape(-1, 3), process=False).export(os.path.join(out, "parts", name + ".stl"))
        lo = T.reshape(-1, 3).min(0); hi = T.reshape(-1, 3).max(0)
        parts.append({"name": name, "cell": c, "tris": len(T), "min": lo.round(1).tolist(), "size": (hi - lo).round(1).tolist()})
    T = np.concatenate(allt)
    trimesh.Trimesh(T.reshape(-1, 3), np.arange(len(T) * 3).reshape(-1, 3), process=False).export(os.path.join(out, "clean_full.stl"))

    # plates
    plates = pack_plates([(p["size"][0], p["size"][1]) for p in parts], Bx, By)
    for pi, pl in enumerate(plates, 1):
        tris = []
        for (i, x, y, r) in pl:
            Tp = piece_tris[tuple(parts[i]["cell"])]
            Tp = np.concatenate(Tp).reshape(-1, 3) - np.array(parts[i]["min"])
            if r:
                Tp = np.c_[Tp[:, 1], parts[i]["size"][0] - Tp[:, 0], Tp[:, 2]]
            tris.append(Tp + np.array([x + a.margin, y + a.margin, 0]))
            parts[i]["plate"] = pi
        Tq = np.concatenate(tris)
        trimesh.Trimesh(Tq, np.arange(len(Tq)).reshape(-1, 3), process=False).export(os.path.join(out, "plates", f"plate_{pi:02d}.stl"))
    rep["plates"] = len(plates); rep["parts"] = parts
    log(f"{len(parts)} pieces on {len(plates)} plate(s)")

    # assembly map
    try:
        from PIL import Image, ImageDraw
        S = 2.0; pad = 20
        W = int(size[0] * S) + 2 * pad; H1 = int(size[1] * S); H2 = int(size[2] * S)
        im = Image.new("RGB", (W, H1 + H2 + 3 * pad + 20), "white"); d = ImageDraw.Draw(im)
        d.text((pad, 2), f"PLAN (top)  1:{a.scale:g}  {size[0]:.0f} x {size[1]:.0f} x {size[2]:.0f} mm", fill="black")
        d.text((pad, H1 + 2 * pad + 2), "ELEVATION (front, -Y)", fill="black")
        for p in parts:
            x0, y0, z0 = p["min"]; sx, sy, sz = p["size"]
            r = [pad + x0 * S, pad + 12 + (size[1] - y0 - sy) * S, pad + (x0 + sx) * S, pad + 12 + (size[1] - y0) * S]
            d.rectangle(r, outline="blue")
            r2 = [pad + x0 * S, H1 + 3 * pad + 12 + (size[2] - z0 - sz) * S, pad + (x0 + sx) * S, H1 + 3 * pad + 12 + (size[2] - z0) * S]
            d.rectangle(r2, outline="red")
            lbl = f"{p['name'].split('_')[0]} pl{p.get('plate')}"
            d.text((r[0] + 4, r[1] + 4 + 10 * p["cell"][2]), lbl, fill="blue")
            d.text((r2[0] + 4, r2[1] + 4 + 10 * p["cell"][1]), lbl, fill="red")
        im.save(os.path.join(out, "assembly.png"))
    except Exception as e:
        log("assembly map skipped:", e)
    if not a.no_exploded:
        try:
            render_exploded([(p["name"].split("_")[0], p["cell"], np.concatenate(piece_tris[tuple(p["cell"])]))
                             for p in parts], os.path.join(out, "exploded.png"), labels=not a.no_labels)
            log("exploded view: exploded.png")
        except Exception as e:
            log("exploded view skipped:", e)
    json.dump(rep, open(os.path.join(out, "report.json"), "w"), indent=1, default=lambda o: o.tolist() if hasattr(o, "tolist") else str(o))
    log("done ->", out)
    return rep


if __name__ == "__main__":
    main()
