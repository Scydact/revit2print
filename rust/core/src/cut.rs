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
        // vertices within 1e-5 mm of the plane count as on it: a crossing point
        // computed next to such a vertex would land on the same spot and leave
        // zero-area triangles (slicers report those as errors)
        let d: Vec<f64> = self.v.iter().map(|p| {
            let x = sign * (p[ax] - val);
            if x.abs() < 1e-5 { 0.0 } else { x }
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

        for t in &self.t {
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
                    if xca != xbc {
                        seg.push((xca, xbc));
                    }
                }
            }
        }
        if cap && !seg.is_empty() {
            st.open_loops += add_caps(&mut out, &seg, ax, -sign);
        }
        out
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
            let nx = from.get(&cur).and_then(|v| v.iter().copied().find(|&i| !used[i]));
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
        for t in tris.chunks_exact(3) {
            let (a, b, c) = (t[0], t[1], t[2]);
            let (pa, pb, pc) = ([flat[2 * a], flat[2 * a + 1]], [flat[2 * b], flat[2 * b + 1]], [flat[2 * c], flat[2 * c + 1]]);
            let cr = (pb[0] - pa[0]) * (pc[1] - pa[1]) - (pb[1] - pa[1]) * (pc[0] - pa[0]);
            let tri = if cr >= 0.0 { [ids[a], ids[b], ids[c]] } else { [ids[a], ids[c], ids[b]] };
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
}
