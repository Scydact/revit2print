//! Axis-aligned plane cuts of an indexed element mesh, with caps.
//!
//! Replaces trimesh `slice_plane(cap=True)`. Crossing points are keyed by the
//! edge they lie on, so neighbouring triangles share them exactly and the cap
//! outline chains by vertex id (no float matching). Caps are triangulated with
//! earcut, outer loops CCW and holes CW as seen from outside the solid.

use std::collections::HashMap;

pub type P3 = [f64; 3];

#[derive(Clone, Default)]
pub struct Sub {
    pub v: Vec<P3>,
    pub t: Vec<[u32; 3]>,
}

/// Stats of one clip, for logging.
#[derive(Default, Clone, Copy)]
pub struct ClipStats {
    pub open_loops: usize,
}

impl Sub {
    /// True when every undirected edge is shared by exactly two triangles.
    pub fn is_watertight(&self) -> bool {
        let mut c: HashMap<(u32, u32), u8> = HashMap::with_capacity(self.t.len() * 2);
        for t in &self.t {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let k = if a < b { (a, b) } else { (b, a) };
                let e = c.entry(k).or_insert(0);
                *e = e.saturating_add(1);
            }
        }
        !c.is_empty() && c.values().all(|&n| n == 2)
    }

    /// Closed surface: every edge is walked as often in one direction as in the
    /// other. Unlike is_watertight this accepts closed shapes with edges shared
    /// by 4 triangles (Revit beams made of boxes touching along an edge); those
    /// still bound a volume and can be capped.
    pub fn is_closed(&self) -> bool {
        let mut c: HashMap<(u32, u32), i32> = HashMap::with_capacity(self.t.len() * 2);
        for t in &self.t {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                if a < b {
                    *c.entry((a, b)).or_insert(0) += 1;
                } else {
                    *c.entry((b, a)).or_insert(0) -= 1;
                }
            }
        }
        !c.is_empty() && c.values().all(|&n| n == 0)
    }

    /// Area the open edges enclose (mm2): 0 for a closed mesh, tiny for hair-thin gaps that
    /// slicers close when they load the file, larger for a real hole.
    pub fn open_area(&self) -> f64 {
        let mut c: HashMap<(u32, u32), i32> = HashMap::with_capacity(self.t.len() * 2);
        for t in &self.t {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                if a < b {
                    *c.entry((a, b)).or_insert(0) += 1;
                } else {
                    *c.entry((b, a)).or_insert(0) -= 1;
                }
            }
        }
        // each loop of open edges as a polygon: half the summed cross products
        let mut s = [0f64; 3];
        for (&(a, b), &n) in &c {
            if n == 0 {
                continue;
            }
            let (p, q) = (self.v[a as usize], self.v[b as usize]);
            let x = [p[1] * q[2] - p[2] * q[1], p[2] * q[0] - p[0] * q[2], p[0] * q[1] - p[1] * q[0]];
            for k in 0..3 {
                s[k] += n as f64 * x[k];
            }
        }
        0.5 * (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt()
    }

    /// Signed volume (meaningful for closed, consistently oriented meshes).
    pub fn volume(&self) -> f64 {
        self.t.iter().map(|t| {
            let (a, b, c) = (self.v[t[0] as usize], self.v[t[1] as usize], self.v[t[2] as usize]);
            (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])) / 6.0
        }).sum()
    }

    pub fn bounds(&self) -> (P3, P3) {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for t in &self.t {
            for &i in t {
                let p = self.v[i as usize];
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
        }
        (lo, hi)
    }

    /// Keep the part where sign * (x[ax] - val) >= 0. `cap` closes the cut.
    pub fn clip(&self, ax: usize, val: f64, sign: f64, cap: bool, st: &mut ClipStats) -> Sub {
        // vertices within 0.001 mm of the plane count as on it: a crossing point
        // computed next to such a vertex would land (almost) on the same spot and
        // leave zero-area slivers. Revit coordinates are f32 metres, so their noise
        // reaches ~1e-4 mm at 1:20; 0.001 mm is far below print resolution.
        let d: Vec<f64> = self.v.iter().map(|p| {
            let x = sign * (p[ax] - val);
            if x.abs() < 1e-3 { 0.0 } else { x }
        }).collect();
        let mut out = Sub::default();
        let mut remap: Vec<u32> = vec![u32::MAX; self.v.len()];
        let mut cross: HashMap<(u32, u32), u32> = HashMap::new();
        let mut seg: Vec<(u32, u32)> = vec![]; // cap edges: enter -> exit

        let keep = |i: u32, out: &mut Sub, remap: &mut Vec<u32>| -> u32 {
            let r = &mut remap[i as usize];
            if *r == u32::MAX {
                out.v.push(self.v[i as usize]);
                *r = (out.v.len() - 1) as u32;
            }
            *r
        };
        // crossing point on edge (a in, b out); a with d == 0 is the point itself
        let xpt = |a: u32, b: u32, out: &mut Sub, remap: &mut Vec<u32>, cross: &mut HashMap<(u32, u32), u32>| -> u32 {
            if d[a as usize] == 0.0 {
                return keep(a, out, remap);
            }
            *cross.entry((a, b)).or_insert_with(|| {
                let (pa, pb) = (self.v[a as usize], self.v[b as usize]);
                let (da, db) = (d[a as usize], d[b as usize]);
                let t = da / (da - db);
                let mut p: P3 = std::array::from_fn(|k| pa[k] + t * (pb[k] - pa[k]));
                p[ax] = val; // exactly on the plane
                out.v.push(p);
                (out.v.len() - 1) as u32
            })
        };

        // faces lying on the plane bound the kept part only when they face out of the
        // kept side (the material behind them is kept); the others are dropped, or they
        // would stay as a sheet over empty space. Their neighbours need to know.
        let flat = |t: &[u32; 3]| d[t[0] as usize] == 0.0 && d[t[1] as usize] == 0.0 && d[t[2] as usize] == 0.0;
        let faces_out = |t: &[u32; 3]| {
            let (a, b, c) = (self.v[t[0] as usize], self.v[t[1] as usize], self.v[t[2] as usize]);
            let (u, w) = ((ax + 1) % 3, (ax + 2) % 3);
            let n = (b[u] - a[u]) * (c[w] - a[w]) - (b[w] - a[w]) * (c[u] - a[u]);
            n * sign < 0.0
        };
        let flat_drop: Vec<bool> = self.t.iter().map(|t| flat(t) && !faces_out(t)).collect();
        for (ti, t) in self.t.iter().enumerate() {
            if flat_drop[ti] {
                continue;
            }
            let inside = [d[t[0] as usize] >= 0.0, d[t[1] as usize] >= 0.0, d[t[2] as usize] >= 0.0];
            let n_in = inside.iter().filter(|&&x| x).count();
            match n_in {
                3 => {
                    let tri = [keep(t[0], &mut out, &mut remap), keep(t[1], &mut out, &mut remap), keep(t[2], &mut out, &mut remap)];
                    out.t.push(tri);
                }
                0 => {}
                1 => {
                    // rotate so that a is the inside vertex
                    let r = inside.iter().position(|&x| x).unwrap();
                    let (a, b, c) = (t[r], t[(r + 1) % 3], t[(r + 2) % 3]);
                    let ia = keep(a, &mut out, &mut remap);
                    let xab = xpt(a, b, &mut out, &mut remap, &mut cross);
                    let xca = xpt(a, c, &mut out, &mut remap, &mut cross);
                    push_tri(&mut out, [ia, xab, xca]);
                    if xca != xab {
                        seg.push((xca, xab));
                    }
                }
                _ => {
                    // rotate so that c is the outside vertex
                    let r = inside.iter().position(|&x| !x).unwrap();
                    let (c, a, b) = (t[r], t[(r + 1) % 3], t[(r + 2) % 3]);
                    let ia = keep(a, &mut out, &mut remap);
                    let ib = keep(b, &mut out, &mut remap);
                    let xbc = xpt(b, c, &mut out, &mut remap, &mut cross);
                    let xca = xpt(a, c, &mut out, &mut remap, &mut cross);
                    push_tri(&mut out, [ia, ib, xbc]);
                    push_tri(&mut out, [ia, xbc, xca]);
                    // a and b both on the plane: handled below with the other edges
                    // between original vertices on the plane
                    let on_plane_edge = d[a as usize] == 0.0 && d[b as usize] == 0.0;
                    if xca != xbc && !on_plane_edge {
                        seg.push((xca, xbc));
                    }
                }
            }
        }
        if cap {
            weld_on_plane(&mut out, &mut seg, &remap, &d);
        }
        if cap {
            // edges between original vertices lying on the plane: a cap edge wherever
            // the kept faces leave such an edge open (faces on the plane were dropped,
            // or the face across it went to the other side)
            let mut on = vec![false; out.v.len()];
            for (i, &r) in remap.iter().enumerate() {
                if r != u32::MAX && d[i] == 0.0 {
                    on[r as usize] = true;
                }
            }
            let mut cnt: HashMap<(u32, u32), i32> = HashMap::new();
            for t in &out.t {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    if on[a as usize] && on[b as usize] {
                        if a < b {
                            *cnt.entry((a, b)).or_insert(0) += 1;
                        } else {
                            *cnt.entry((b, a)).or_insert(0) -= 1;
                        }
                    }
                }
            }
            let mut ks: Vec<_> = cnt.into_iter().filter(|(_, n)| *n != 0).collect();
            ks.sort_unstable();
            for ((a, b), n) in ks {
                for _ in 0..n.unsigned_abs() {
                    seg.push(if n > 0 { (b, a) } else { (a, b) });
                }
            }
        }
        if cap && !seg.is_empty() {
            st.open_loops += add_caps(&mut out, &seg, ax, -sign);
            heal_t_junctions(&mut out, &remap, &d, ax);
        }
        out
    }
}

/// Points on the cut plane at the same spot (an original vertex and a crossing point, or
/// crossing points of two edges through one vertex of an earlier cap) become one vertex;
/// otherwise zero-length edges between them never pair up. Faces that collapse are dropped.
fn weld_on_plane(out: &mut Sub, seg: &mut Vec<(u32, u32)>, remap: &[u32], d: &[f64]) {
    let mut on = vec![true; out.v.len()];
    for (i, &r) in remap.iter().enumerate() {
        if r != u32::MAX && d[i] != 0.0 {
            on[r as usize] = false;
        }
    }
    let q = |x: f64| (x * 1e7).round() as i64; // 1e-7 mm
    let mut first: HashMap<[i64; 3], u32> = HashMap::new();
    let mut to: Vec<u32> = (0..out.v.len() as u32).collect();
    let mut any = false;
    for i in 0..out.v.len() {
        if on[i] {
            let k = out.v[i].map(q);
            let e = *first.entry(k).or_insert(i as u32);
            if e != i as u32 {
                to[i] = e;
                any = true;
            }
        }
    }
    if any {
        for t in out.t.iter_mut() {
            *t = t.map(|v| to[v as usize]);
        }
        out.t.retain(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0]);
        for e in seg.iter_mut() {
            *e = (to[e.0 as usize], to[e.1 as usize]);
        }
        seg.retain(|e| e.0 != e.1);
    }
}

/// T-junctions on the cut plane. The cap triangulation (earcut) drops outline points that
/// are collinear with their neighbours, so a cap triangle can span an edge that the faces
/// next to it split at those points: open edges. It happens where an earlier cut's cap
/// meets this plane along a line with extra vertices (touching Revit elements, e.g. a slab
/// underside on a beam top). A cap or face edge on the plane that is unmatched and has
/// other unmatched on-plane vertices lying on it is split at those vertices.
fn heal_t_junctions(out: &mut Sub, remap: &[u32], d: &[f64], ax: usize) {
    // on the plane: original vertices with d == 0 and every crossing point
    let mut on = vec![true; out.v.len()];
    for (i, &r) in remap.iter().enumerate() {
        if r != u32::MAX && d[i] != 0.0 {
            on[r as usize] = false;
        }
    }
    let (u, w) = ((ax + 1) % 3, (ax + 2) % 3);
    for _ in 0..4 {
        let mut cnt: HashMap<(u32, u32), i32> = HashMap::new();
        for t in &out.t {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                if on[a as usize] && on[b as usize] {
                    if a < b { *cnt.entry((a, b)).or_insert(0) += 1 } else { *cnt.entry((b, a)).or_insert(0) -= 1 }
                }
            }
        }
        let open: Vec<(u32, u32)> = cnt.iter().filter(|(_, n)| **n != 0).map(|(&(a, b), &n)| if n > 0 { (a, b) } else { (b, a) }).collect();
        if open.is_empty() {
            return;
        }
        let mut ends: Vec<u32> = open.iter().flat_map(|&(a, b)| [a, b]).collect();
        ends.sort_unstable();
        ends.dedup();
        // each over-used directed edge a -> b: the unmatched vertices strictly inside it
        let mut split: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
        for &(a, b) in &open {
            let (pa, pb) = (out.v[a as usize], out.v[b as usize]);
            let (dx, dy) = (pb[u] - pa[u], pb[w] - pa[w]);
            let l2 = dx * dx + dy * dy;
            if l2 < 1e-18 {
                continue;
            }
            let mut mid: Vec<(f64, u32)> = ends.iter().copied().filter(|&m| m != a && m != b).filter_map(|m| {
                let pm = out.v[m as usize];
                let (ex, ey) = (pm[u] - pa[u], pm[w] - pa[w]);
                let t = (ex * dx + ey * dy) / l2;
                let off = (ex * dy - ey * dx).abs() / l2.sqrt();
                (t > 1e-9 && t < 1.0 - 1e-9 && off < 1e-6).then_some((t, m))
            }).collect();
            if !mid.is_empty() {
                mid.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap());
                split.insert((a, b), mid.into_iter().map(|x| x.1).collect());
            }
        }
        if split.is_empty() {
            return;
        }
        let mut done = 0;
        let mut add: Vec<[u32; 3]> = vec![];
        for t in out.t.iter_mut() {
            for k in 0..3 {
                let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                if split.get(&(a, b)).is_some_and(|m| !m.contains(&c)) {
                    let m = split.remove(&(a, b)).unwrap();
                    // a, m1, .., mn, b fanned from c
                    let chain: Vec<u32> = std::iter::once(a).chain(m).chain(std::iter::once(b)).collect();
                    *t = [chain[0], chain[1], c];
                    for p in chain[1..].windows(2) {
                        add.push([p[0], p[1], c]);
                    }
                    done += 1;
                    break;
                }
            }
        }
        out.t.extend(add);
        out.t.retain(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0]);
        if done == 0 {
            return;
        }
    }
}

#[inline]
fn push_tri(s: &mut Sub, t: [u32; 3]) {
    if t[0] != t[1] && t[1] != t[2] && t[2] != t[0] {
        s.t.push(t);
    }
}

/// 2D basis (u, v) on the plane with u x v = ncap (axis `ax`, direction `dir`).
fn plane_uv(ax: usize, dir: f64) -> (usize, usize) {
    let (u, v) = match ax {
        0 => (1, 2),
        1 => (2, 0),
        _ => (0, 1),
    };
    if dir > 0.0 {
        (u, v)
    } else {
        (v, u)
    }
}

fn area2(pts: &[[f64; 2]]) -> f64 {
    let n = pts.len();
    (0..n).map(|i| {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        a[0] * b[1] - b[0] * a[1]
    }).sum::<f64>() / 2.0
}

fn inside(p: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let mut c = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            c = !c;
        }
        j = i;
    }
    c
}

/// Chain cap edges into loops and triangulate them. Returns open chains dropped.
fn add_caps(out: &mut Sub, seg: &[(u32, u32)], ax: usize, dir: f64) -> usize {
    let (pu, pv) = plane_uv(ax, dir);
    let uv = |i: u32, out: &Sub| [out.v[i as usize][pu], out.v[i as usize][pv]];
    let mut from: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, s) in seg.iter().enumerate() {
        from.entry(s.0).or_default().push(i);
    }
    let mut used = vec![false; seg.len()];
    let mut loops: Vec<Vec<u32>> = vec![];
    let mut open = 0;
    for s0 in 0..seg.len() {
        if used[s0] {
            continue;
        }
        used[s0] = true;
        let start = seg[s0].0;
        let mut lp = vec![start];
        let mut cur = seg[s0].1;
        let mut ok = false;
        for _ in 0..seg.len() {
            if cur == start {
                ok = true;
                break;
            }
            lp.push(cur);
            // where several outline edges leave one point (parts touching there),
            // take the sharpest left turn so each loop stays around one region
            let prev = lp[lp.len() - 2];
            let nx = from.get(&cur).and_then(|v| {
                let c = uv(cur, out);
                let p = uv(prev, out);
                let din = [c[0] - p[0], c[1] - p[1]];
                v.iter().copied().filter(|&i| !used[i]).max_by(|&i, &j| {
                    let ang = |k: usize| {
                        let q = uv(seg[k].1, out);
                        let dout = [q[0] - c[0], q[1] - c[1]];
                        let a = (din[0] * dout[1] - din[1] * dout[0]).atan2(din[0] * dout[0] + din[1] * dout[1]);
                        // going straight back is the last choice
                        if a >= std::f64::consts::PI - 1e-12 { -std::f64::consts::PI } else { a }
                    };
                    ang(i).partial_cmp(&ang(j)).unwrap()
                })
            });
            match nx {
                Some(i) => {
                    used[i] = true;
                    cur = seg[i].1;
                }
                None => break,
            }
        }
        if ok && lp.len() >= 3 {
            loops.push(lp);
        } else if !ok {
            open += 1;
        }
    }
    let (u, v) = plane_uv(ax, dir);
    let pts: Vec<Vec<[f64; 2]>> = loops.iter().map(|l| l.iter().map(|&i| [out.v[i as usize][u], out.v[i as usize][v]]).collect()).collect();
    let areas: Vec<f64> = pts.iter().map(|p| area2(p)).collect();
    let outers: Vec<usize> = (0..loops.len()).filter(|&i| areas[i] > 1e-12).collect();
    let mut holes_of: Vec<Vec<usize>> = vec![vec![]; loops.len()];
    for h in (0..loops.len()).filter(|&i| areas[i] < -1e-12) {
        let p = pts[h][0];
        let best = outers.iter().copied().filter(|&o| inside(p, &pts[o])).min_by(|&a, &b| areas[a].partial_cmp(&areas[b]).unwrap());
        if let Some(o) = best {
            holes_of[o].push(h);
        }
    }
    for &o in &outers {
        let mut flat: Vec<f64> = vec![];
        let mut ids: Vec<u32> = vec![];
        let mut hole_idx: Vec<usize> = vec![];
        for (k, &l) in std::iter::once(&o).chain(holes_of[o].iter()).enumerate() {
            if k > 0 {
                hole_idx.push(ids.len());
            }
            for (j, p) in pts[l].iter().enumerate() {
                flat.extend_from_slice(p);
                ids.push(loops[l][j]);
            }
        }
        let Ok(tris) = earcutr::earcut(&flat, &hole_idx, 2) else { continue };
        // earcut gives every triangle of a polygon the same winding: read it from the
        // largest one (the sign of a sliver's area is rounding noise) and face all up
        let cr = |t: &[usize]| {
            let (pa, pb, pc) = ([flat[2 * t[0]], flat[2 * t[0] + 1]], [flat[2 * t[1]], flat[2 * t[1] + 1]], [flat[2 * t[2]], flat[2 * t[2] + 1]]);
            (pb[0] - pa[0]) * (pc[1] - pa[1]) - (pb[1] - pa[1]) * (pc[0] - pa[0])
        };
        let flip = tris.chunks_exact(3).map(cr).max_by(|x, y| x.abs().partial_cmp(&y.abs()).unwrap()).is_some_and(|c| c < 0.0);
        for t in tris.chunks_exact(3) {
            let tri = if flip { [ids[t[0]], ids[t[2]], ids[t[1]]] } else { [ids[t[0]], ids[t[1]], ids[t[2]]] };
            push_tri(out, tri);
        }
    }
    open
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> Sub {
        let v: Vec<P3> = (0..8).map(|i| [(i & 1) as f64, ((i >> 1) & 1) as f64, ((i >> 2) & 1) as f64]).collect();
        // outward CCW faces
        let q = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let mut t = vec![];
        for f in q {
            t.push([f[0], f[1], f[2]]);
            t.push([f[0], f[2], f[3]]);
        }
        Sub { v, t }
    }

    fn volume(s: &Sub) -> f64 {
        s.t.iter().map(|t| {
            let (a, b, c) = (s.v[t[0] as usize], s.v[t[1] as usize], s.v[t[2] as usize]);
            (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])) / 6.0
        }).sum()
    }

    #[test]
    fn cube_cuts_stay_closed() {
        let c = cube();
        assert!(c.is_watertight());
        assert!((volume(&c) - 1.0).abs() < 1e-12);
        let mut st = ClipStats::default();
        for ax in 0..3 {
            for sign in [1.0, -1.0] {
                let h = c.clip(ax, 0.3, sign, true, &mut st);
                assert!(h.is_watertight(), "ax {ax} sign {sign}");
                let want = if sign > 0.0 { 0.7 } else { 0.3 };
                assert!((volume(&h) - want).abs() < 1e-9, "ax {ax} sign {sign} vol {}", volume(&h));
            }
        }
        // corner piece from three successive cuts
        let p = c.clip(0, 0.5, -1.0, true, &mut st).clip(1, 0.25, 1.0, true, &mut st).clip(2, 0.6, -1.0, true, &mut st);
        assert!(p.is_watertight());
        assert!((volume(&p) - 0.5 * 0.75 * 0.6).abs() < 1e-9);
        assert_eq!(st.open_loops, 0);
    }

    fn net_open(s: &Sub) -> usize {
        let mut c: HashMap<(u32, u32), i32> = HashMap::new();
        for t in &s.t {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                if a < b { *c.entry((a, b)).or_insert(0) += 1 } else { *c.entry((b, a)).or_insert(0) -= 1 }
            }
        }
        c.values().filter(|n| **n != 0).count()
    }

    #[test]
    fn t_junction_on_plane_is_split() {
        // on z = 0: A-B is one edge of face F1 but split at M by F2, F3 (the cap of a cut
        // whose triangulation dropped M as collinear); a flat diamond A C B D, closed by an
        // under sheet without M.
        let v = vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [1.0, 1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 0.0, 0.0]];
        let (a, b, c, d, m) = (0u32, 1, 2, 3, 4);
        let mut s = Sub { v, t: vec![[a, b, c], [m, a, d], [b, m, d]] };
        s.t.extend([[a, c, b], [a, b, d]]);
        assert!(net_open(&s) > 0);
        let remap = vec![u32::MAX; 0];
        heal_t_junctions(&mut s, &remap, &[], 2);
        assert_eq!(net_open(&s), 0, "{:?}", s.t);
    }

    #[test]
    fn duplicate_points_on_plane_are_welded() {
        // two faces meeting at M, but one uses a second vertex M2 at the same spot
        let v = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.5, 1.0, 0.0], [0.5, -1.0, 0.0]];
        let mut s = Sub { v, t: vec![[0, 1, 3], [2, 0, 4], [0, 3, 1], [0, 4, 2]] };
        let before = net_open(&s);
        let mut seg = vec![(0u32, 2u32)];
        weld_on_plane(&mut s, &mut seg, &[], &[]);
        assert!(before > 0);
        assert_eq!(seg, vec![(0, 1)]);
        assert!(s.t.iter().all(|t| !t.contains(&2)));
    }

    #[test]
    fn hollow_section_gets_hole() {
        // square tube: outer cube minus inner box, built from two cubes (inner reversed)
        let o = cube();
        let mut i = cube();
        for p in &mut i.v {
            for k in 0..2 {
                p[k] = 0.25 + 0.5 * p[k];
            }
        }
        for t in &mut i.t {
            t.swap(1, 2);
        }
        let mut s = o.clone();
        let n = s.v.len() as u32;
        s.v.extend(i.v);
        s.t.extend(i.t.iter().map(|t| [t[0] + n, t[1] + n, t[2] + n]));
        let mut st = ClipStats::default();
        let h = s.clip(2, 0.5, -1.0, true, &mut st);
        assert!(h.is_watertight());
        assert!((volume(&h) - 0.5 * (1.0 - 0.25)).abs() < 1e-9, "{}", volume(&h));
    }

    #[test]
    fn closed_non_manifold_is_capped() {
        // two unit cubes touching along the edge x = 1, y = 1 (shared vertices)
        let a = cube();
        let mut s = Sub::default();
        let mut ids: HashMap<[i64; 3], u32> = HashMap::new();
        for off in [[0.0, 0.0], [1.0, 1.0]] {
            for t in &a.t {
                let tt = t.map(|i| {
                    let p = a.v[i as usize];
                    let q = [p[0] + off[0], p[1] + off[1], p[2]];
                    *ids.entry(q.map(|x| (x * 1e6) as i64)).or_insert_with(|| {
                        s.v.push(q);
                        (s.v.len() - 1) as u32
                    })
                });
                s.t.push(tt);
            }
        }
        assert!(!s.is_watertight() && s.is_closed());
        let mut st = ClipStats::default();
        let h = s.clip(2, 0.5, -1.0, true, &mut st);
        assert!(h.is_closed());
        assert!((volume(&h) - 1.0).abs() < 1e-9, "{}", volume(&h));
    }

    /// Welded union of unit cubes at the given integer offsets (shared corners merged).
    fn cubes(offs: &[[f64; 3]]) -> Sub {
        let a = cube();
        let mut s = Sub::default();
        let mut ids: HashMap<[i64; 3], u32> = HashMap::new();
        for o in offs {
            for t in &a.t {
                let tt = t.map(|i| {
                    let p = a.v[i as usize];
                    let q = [p[0] + o[0], p[1] + o[1], p[2] + o[2]];
                    *ids.entry(q.map(|x| (x * 1e6).round() as i64)).or_insert_with(|| {
                        s.v.push(q);
                        (s.v.len() - 1) as u32
                    })
                });
                s.t.push(tt);
            }
        }
        s
    }

    #[test]
    fn cut_exactly_between_stacked_blocks() {
        // two cubes stacked face to face (a Revit element made of two blocks), cut at
        // the plane where they touch: each side keeps one closed cube, no extra caps
        let s = cubes(&[[0.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
        assert!(s.is_closed());
        let mut st = ClipStats::default();
        for sign in [1.0, -1.0] {
            let h = s.clip(2, 1.0, sign, true, &mut st);
            assert!(h.is_closed(), "sign {sign}");
            assert!((volume(&h) - 1.0).abs() < 1e-9, "sign {sign} vol {}", volume(&h));
        }
        assert_eq!(st.open_loops, 0);
    }

    #[test]
    fn cut_through_a_step_face() {
        // L-shaped block: 2 x 1 x 1 bottom plus a cube on the left half on top; the
        // step's top face lies on the cut plane z = 1
        let s = cubes(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
        let mut st = ClipStats::default();
        let lo = s.clip(2, 1.0, -1.0, true, &mut st);
        let hi = s.clip(2, 1.0, 1.0, true, &mut st);
        assert!(lo.is_closed() && hi.is_closed());
        assert!((volume(&lo) - 2.0).abs() < 1e-9, "{}", volume(&lo));
        assert!((volume(&hi) - 1.0).abs() < 1e-9, "{}", volume(&hi));
        // the upper piece is cut again across, through its cap and the step
        let q = hi.clip(0, 0.5, 1.0, true, &mut st);
        assert!(q.is_closed() && (volume(&q) - 0.5).abs() < 1e-9);
        assert_eq!(st.open_loops, 0);
    }
}
