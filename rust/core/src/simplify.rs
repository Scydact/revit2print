//! Print-resolution simplification of elements, and the simplified model the 3D view shows.

use crate::mesh::{FxMap, Mesh, V3};
use std::collections::HashMap;

/// Print-resolution simplification, element by element: an element's vertices are merged
/// on a grid of `cell` (vertex clustering, each cluster at the mean of its vertices), the
/// triangles that collapse are dropped, and coincident triangles facing opposite ways cancel
/// (a part thinner than a cell folds onto itself), so a closed element stays closed. Each
/// element has its own clusters: elements never fuse. An element smaller than a cell
/// collapses whole and is left out. Returns the mesh, its element starts and, per element,
/// the index it had.
pub fn simplify_elements(m: &Mesh, starts: &[u32], cell: f32) -> (Mesh, Vec<u32>, Vec<u32>) {
    use rayon::prelude::*;
    let inv = 1.0 / cell as f64;
    crate::progress::start(crate::progress::SIMPLIFY, starts.len() - 1);
    let parts: Vec<(Vec<V3>, Vec<[u32; 3]>)> = (0..starts.len() - 1)
        .into_par_iter()
        .with_min_len(16)
        .map(|e| {
            crate::progress::add(1);
            let faces = &m.f[starts[e] as usize..starts[e + 1] as usize];
            // cells counted from the element's own corner, 21 bits an axis in one key
            let mut lo = [f64::INFINITY; 3];
            for t in faces {
                for &v in t {
                    for k in 0..3 {
                        lo[k] = lo[k].min(m.p[v as usize][k] as f64);
                    }
                }
            }
            let mut cluster: FxMap<u64, u32> = FxMap::default();
            let mut of_vertex: FxMap<u64, u32> = FxMap::default();
            let mut sum: Vec<[f64; 4]> = vec![];
            let mut tris: Vec<[u32; 3]> = Vec::with_capacity(faces.len() / 2);
            for t in faces {
                let q = t.map(|v| {
                    *of_vertex.entry(v as u64).or_insert_with(|| {
                        let p = m.p[v as usize];
                        let c: [u64; 3] = std::array::from_fn(|k| (((p[k] as f64 - lo[k]) * inv) as u64).min((1 << 21) - 1));
                        let key = c[0] | c[1] << 21 | c[2] << 42;
                        let n = sum.len() as u32;
                        let c = *cluster.entry(key).or_insert(n);
                        if c == n {
                            sum.push([0.0; 4]);
                        }
                        let s = &mut sum[c as usize];
                        for k in 0..3 {
                            s[k] += p[k] as f64;
                        }
                        s[3] += 1.0;
                        c
                    })
                });
                if q[0] != q[1] && q[1] != q[2] && q[0] != q[2] {
                    tris.push(q);
                }
            }
            // the same three clusters: +1 one way round, -1 the other; what is left over stays
            // (as many copies as are left, so every edge stays walked both ways equally)
            let canon = |q: [u32; 3]| {
                let r = if q[0] < q[1] && q[0] < q[2] { q } else if q[1] < q[2] { [q[1], q[2], q[0]] } else { [q[2], q[0], q[1]] };
                if r[1] < r[2] { ([r[0], r[1], r[2]], 1) } else { ([r[0], r[2], r[1]], -1) }
            };
            let mut net: HashMap<[u32; 3], i32> = HashMap::with_capacity(tris.len());
            for &q in &tris {
                let (k, s) = canon(q);
                *net.entry(k).or_insert(0) += s;
            }
            let mut f = Vec::with_capacity(net.len());
            for &q in &tris {
                let (k, s) = canon(q);
                if let Some(n) = net.get_mut(&k) {
                    if *n != 0 && n.signum() == s {
                        f.push(q);
                        *n -= s;
                    }
                }
            }
            // the clusters used, renumbered
            let mut used = vec![u32::MAX; sum.len()];
            let mut p: Vec<V3> = vec![];
            for t in f.iter_mut() {
                for v in t.iter_mut() {
                    if used[*v as usize] == u32::MAX {
                        let s = sum[*v as usize];
                        p.push([(s[0] / s[3]) as f32, (s[1] / s[3]) as f32, (s[2] / s[3]) as f32]);
                        used[*v as usize] = (p.len() - 1) as u32;
                    }
                    *v = used[*v as usize];
                }
            }
            (p, f)
        })
        .collect();
    let (nv, nf) = parts.iter().fold((0, 0), |(a, b), (p, f)| (a + p.len(), b + f.len()));
    let mut out = Mesh { p: Vec::with_capacity(nv), f: Vec::with_capacity(nf) };
    let (mut st, mut was) = (vec![0u32], vec![]);
    for (e, (p, f)) in parts.into_iter().enumerate() {
        if f.is_empty() {
            continue;
        }
        let o = out.p.len() as u32;
        out.p.extend(p);
        out.f.extend(f.iter().map(|t| t.map(|v| v + o)));
        st.push(out.f.len() as u32);
        was.push(e as u32);
    }
    (out, st, was)
}

/// Triangles the 3D view is sent at most (larger meshes go through `display_mesh`): millions
/// more freeze the page while it builds the view (Tested: Scale only of the reference model).
pub const VIEW_MAX_TRIS: usize = 2_000_000;

/// A mesh for display only, with at most about `max_tris` triangles: vertices snapped to a
/// grid (vertex clustering) when there are more, triangles that collapse dropped. Returns
/// (xyz per vertex, three indices per triangle). Tested: the reference model, 12.4M
/// triangles, becomes about 2M with its walls and floors still readable.
pub fn display_mesh(m: &Mesh, max_tris: usize) -> (Vec<f32>, Vec<u32>) {
    if m.f.len() <= max_tris {
        return (m.p.iter().flatten().copied().collect(), m.f.iter().flatten().copied().collect());
    }
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for p in &m.p {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let diag = ((0..3).map(|k| ((hi[k] - lo[k]) as f64).powi(2)).sum::<f64>()).sqrt().max(1e-9);
    // The finest cell within the budget, so a model just over it is barely touched (Tested:
    // PROYECTO KYLIE, 2.02M triangles, became 349k with its windows snapped to an 8 cm grid
    // when the cell was sized for models far over the budget). A triangle survives when its
    // corners land in three cells, which is counted without clustering; the cell is searched
    // from fine to coarse (x2 until it fits, then halved in log until 5% apart) and the mesh
    // clustered once.
    use rayon::prelude::*;
    let survivors = |cell: f64| -> usize {
        let key = |v: u32| -> [i32; 3] { std::array::from_fn(|k| ((m.p[v as usize][k] - lo[k]) as f64 / cell) as i32) };
        m.f.par_iter().filter(|t| { let [a, b, c] = t.map(key); a != b && b != c && a != c }).count()
    };
    let (mut fine, mut coarse) = (diag / (max_tris as f64).sqrt() / 16.0, None);
    while coarse.is_none() {
        if survivors(fine) <= max_tris {
            coarse = Some(fine);
            fine /= 2.0;
        } else if fine > diag {
            coarse = Some(fine);
        } else {
            fine *= 2.0;
        }
    }
    let mut coarse = coarse.unwrap();
    while coarse / fine > 1.05 {
        let mid = (fine * coarse).sqrt();
        if survivors(mid) <= max_tris { coarse = mid } else { fine = mid }
    }
    cluster(m, lo, coarse)
}

/// Vertices snapped to a grid of `cell` from `lo` (each moved to the mean of its cell);
/// triangles that collapse, or repeat, dropped.
fn cluster(m: &Mesh, lo: V3, cell: f64) -> (Vec<f32>, Vec<u32>) {
    {
        let key = |p: &V3| -> [i32; 3] { std::array::from_fn(|k| ((p[k] - lo[k]) as f64 / cell) as i32) };
        let mut id: std::collections::HashMap<[i32; 3], u32> = std::collections::HashMap::new();
        let mut sum: Vec<[f64; 4]> = vec![];
        let vmap: Vec<u32> = m.p.iter().map(|p| {
            let n = id.len() as u32;
            let i = *id.entry(key(p)).or_insert(n);
            if i as usize == sum.len() {
                sum.push([0.0; 4]);
            }
            let s = &mut sum[i as usize];
            for k in 0..3 {
                s[k] += p[k] as f64;
            }
            s[3] += 1.0;
            i
        }).collect();
        let mut seen = std::collections::HashSet::new();
        let mut f = vec![];
        for t in &m.f {
            let q = t.map(|v| vmap[v as usize]);
            if q[0] == q[1] || q[1] == q[2] || q[0] == q[2] {
                continue;
            }
            let mut s = q;
            s.sort_unstable();
            if seen.insert(s) {
                f.extend(q);
            }
        }
        let p = sum.iter().flat_map(|s| (0..3).map(|k| (s[k] / s[3]) as f32).collect::<Vec<_>>()).collect();
        (p, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{Mesh, V3};
    use std::collections::HashMap;

    /// A box from `lo` to `hi`, each face split into `n` x `n` quads (finely tessellated, as
    /// Revit exports curved or detailed parts), appended to `m`; returns its face range.
    fn fine_box(m: &mut Mesh, lo: V3, hi: V3, n: usize) -> std::ops::Range<u32> {
        let f0 = m.f.len() as u32;
        let mut id: HashMap<[i64; 3], u32> = HashMap::new();
        let mut at = |p: V3, m: &mut Mesh| *id.entry(p.map(|x| (x * 1e6) as i64)).or_insert_with(|| {
            m.p.push(p);
            (m.p.len() - 1) as u32
        });
        // each face: axis k fixed at lo or hi, the other two swept, wound outward
        for k in 0..3 {
            let (a, b) = ((k + 1) % 3, (k + 2) % 3);
            for side in [0, 1] {
                for i in 0..n {
                    for j in 0..n {
                        let q = |di: usize, dj: usize| {
                            let mut p = [0f32; 3];
                            p[k] = if side == 0 { lo[k] } else { hi[k] };
                            p[a] = lo[a] + (hi[a] - lo[a]) * (i + di) as f32 / n as f32;
                            p[b] = lo[b] + (hi[b] - lo[b]) * (j + dj) as f32 / n as f32;
                            p
                        };
                        let c = [q(0, 0), q(1, 0), q(1, 1), q(0, 1)].map(|p| at(p, m));
                        let (t1, t2) = ([c[0], c[1], c[2]], [c[0], c[2], c[3]]);
                        if side == 1 {
                            m.f.extend([t1, t2]);
                        } else {
                            m.f.extend([[t1[0], t1[2], t1[1]], [t2[0], t2[2], t2[1]]]);
                        }
                    }
                }
            }
        }
        f0..m.f.len() as u32
    }

    fn closed(f: &[[u32; 3]]) -> bool {
        let mut c: HashMap<(u32, u32), i32> = HashMap::new();
        for t in f {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *c.entry((a.min(b), a.max(b))).or_insert(0) += if a < b { 1 } else { -1 };
            }
        }
        c.values().all(|&n| n == 0)
    }

    #[test]
    fn simplify_keeps_elements_closed_and_apart() {
        let mut m = Mesh { p: vec![], f: vec![] };
        // two finely tessellated 1 m boxes 2 cm apart, and a 5 mm one
        let a = fine_box(&mut m, [0.0; 3], [1.0; 3], 20);
        let b = fine_box(&mut m, [1.02, 0.0, 0.0], [2.02, 1.0, 1.0], 20);
        let c = fine_box(&mut m, [3.0; 3], [3.005; 3], 4);
        let starts = vec![a.start, b.start, c.start, c.end];
        let (s, st, was) = simplify_elements(&m, &starts, 0.1);
        // the tiny one is gone; the two boxes stay two closed elements, far coarser
        assert_eq!(was, vec![0, 1]);
        assert_eq!(st.len(), 3);
        // (20 x 20 quads a face on a 0.1 m grid: 10 x 10 left)
        assert!(s.f.len() * 4 <= m.f.len(), "{} -> {}", m.f.len(), s.f.len());
        for e in 0..2 {
            let f = &s.f[st[e] as usize..st[e + 1] as usize];
            assert!(closed(f));
            // no vertex shared between the two (they were 2 cm apart, a fifth of a cell)
            let vs: std::collections::HashSet<u32> = f.iter().flatten().copied().collect();
            let other = &s.f[st[1 - e] as usize..st[2 - e] as usize];
            assert!(other.iter().flatten().all(|v| !vs.contains(v)));
        }
    }

    #[test]
    fn display_mesh_just_over_the_budget_is_barely_touched() {
        let mut m = Mesh { p: vec![], f: vec![] };
        // 10 m box, 40 x 40 quads a face (19,200 triangles), and a 4 cm one beside it
        fine_box(&mut m, [0.0; 3], [10.0; 3], 40);
        fine_box(&mut m, [11.0, 0.0, 0.0], [11.04, 0.04, 0.04], 2);
        let n = m.f.len();
        let (p, f) = display_mesh(&m, n - 10);
        // within the budget and nearly all of it kept (a coarse grid kept a fraction)
        assert!(f.len() / 3 <= n - 10 && f.len() / 3 >= n * 9 / 10, "{n} -> {}", f.len() / 3);
        // and the small box still there: a vertex near it
        assert!(p.chunks(3).any(|q| q[0] > 10.9));
    }
}
