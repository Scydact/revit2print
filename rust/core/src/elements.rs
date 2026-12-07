//! Revit elements (connected runs of triangles), stairs, and the thin check.

use crate::mesh::{edge_key, norm, FxMap, Mesh};
use crate::units::median;

fn find(par: &mut [u32], mut x: u32) -> u32 {
    while par[x as usize] != x {
        let g = par[par[x as usize] as usize];
        par[x as usize] = g;
        x = g;
    }
    x
}

/// Revit elements: welded components, split again at file-order runs.
/// Elements are contiguous face ranges; returns starts with a final sentinel.
/// Runs of one component that are open on their own and close together are one element
/// (faces reordered to keep it contiguous): Vectorworks writes the first triangle of every
/// face of a body, then other bodies, then the second triangles (Tested: ESTRUCTURAL, its
/// truss braces were two open halves, cut without caps: hollow pieces). Revit elements are
/// open by edges (they share vertices, not edges), so their runs never close and stay apart.
pub fn split_elements(m: &mut Mesh) -> Vec<u32> {
    let mut par: Vec<u32> = (0..m.p.len() as u32).collect();
    crate::progress::start(crate::progress::ELEMENTS, m.f.len());
    for (i, t) in m.f.iter().enumerate() {
        if i % 65536 == 65535 {
            crate::progress::add(65536);
        }
        for (a, b) in [(t[0], t[1]), (t[1], t[2])] {
            let (ra, rb) = (find(&mut par, a), find(&mut par, b));
            if ra != rb {
                let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
                par[hi as usize] = lo;
            }
        }
    }
    let mut starts = vec![0u32];
    let mut comp = vec![];
    let mut prev = u32::MAX;
    for (i, t) in m.f.iter().enumerate() {
        let c = find(&mut par, t[0]);
        if i == 0 {
            comp.push(c);
        } else if c != prev {
            starts.push(i as u32);
            comp.push(c);
        }
        prev = c;
    }
    starts.push(m.f.len() as u32);
    drop(par);
    merge_open_runs(m, starts, &comp)
}

/// Edges used by exactly one face of `faces`.
fn open_edges(faces: &[[u32; 3]]) -> Vec<u64> {
    let mut n: FxMap<u64, u32> = FxMap::default();
    for t in faces {
        for k in 0..3 {
            *n.entry(edge_key(t[k], t[(k + 1) % 3])).or_default() += 1;
        }
    }
    n.into_iter().filter(|&(_, c)| c == 1).map(|(e, _)| e).collect()
}

/// See split_elements: joins runs of one component (`comp` per run) that are open and
/// share open edges, when the group they form is closed.
fn merge_open_runs(m: &mut Mesh, starts: Vec<u32>, comp: &[u32]) -> Vec<u32> {
    let nr = comp.len();
    let mut runs_of: FxMap<u64, Vec<usize>> = FxMap::default();
    for (r, &c) in comp.iter().enumerate() {
        runs_of.entry(c as u64).or_default().push(r);
    }
    let mut group: Vec<usize> = (0..nr).collect(); // run -> first run of its element
    let mut merged = false;
    for runs in runs_of.values().filter(|r| r.len() > 1) {
        let faces = |r: usize| &m.f[starts[r] as usize..starts[r + 1] as usize];
        // open edge -> runs open along it
        let mut by_edge: FxMap<u64, Vec<usize>> = FxMap::default();
        for &r in runs {
            for e in open_edges(faces(r)) {
                by_edge.entry(e).or_default().push(r);
            }
        }
        // union of runs that share an open edge (smallest run index is the root)
        let mut up: FxMap<u64, usize> = runs.iter().map(|&r| (r as u64, r)).collect();
        fn root(up: &mut FxMap<u64, usize>, mut r: usize) -> usize {
            while up[&(r as u64)] != r {
                r = up[&(r as u64)];
            }
            r
        }
        for rs in by_edge.values().filter(|rs| rs.len() > 1) {
            for w in rs.windows(2) {
                let (a, b) = (root(&mut up, w[0]), root(&mut up, w[1]));
                if a != b {
                    up.insert(a.max(b) as u64, a.min(b));
                }
            }
        }
        let mut members: FxMap<u64, Vec<usize>> = FxMap::default();
        for &r in runs {
            let g = root(&mut up, r);
            members.entry(g as u64).or_default().push(r);
        }
        for (g, rs) in members {
            if rs.len() < 2 {
                continue;
            }
            let all: Vec<[u32; 3]> = rs.iter().flat_map(|&r| faces(r).iter().copied()).collect();
            if open_edges(&all).is_empty() {
                for &r in &rs {
                    group[r] = g as usize;
                }
                merged = true;
            }
        }
    }
    if !merged {
        return starts;
    }
    // reorder: each element's runs together, elements in the order of their first run
    let mut members: Vec<Vec<usize>> = vec![vec![]; nr];
    for r in 0..nr {
        members[group[r]].push(r);
    }
    let mut f = Vec::with_capacity(m.f.len());
    let mut st = vec![0u32];
    for rs in members.iter().filter(|rs| !rs.is_empty()) {
        for &r in rs {
            f.extend_from_slice(&m.f[starts[r] as usize..starts[r + 1] as usize]);
        }
        st.push(f.len() as u32);
    }
    m.f = f;
    st
}

/// Stairs: 8+ evenly spaced horizontal levels over 1.5 m (mesh in metres).
pub fn find_stairs(m: &Mesh, starts: &[u32]) -> Vec<u32> {
    let mut out = vec![];
    let mut zl: Vec<i64> = vec![];
    crate::progress::start(crate::progress::STAIRS, starts.len() - 1);
    for e in 0..starts.len() - 1 {
        crate::progress::add(1);
        zl.clear();
        for i in starts[e] as usize..starts[e + 1] as usize {
            let n = m.ncross(i);
            let a2 = norm(n);
            if a2 / 2.0 > 1e-6 && n[2] / a2 > 0.99 {
                zl.push((m.p[m.f[i][0] as usize][2] as f64 * 100.0).round_ties_even() as i64);
            }
        }
        zl.sort_unstable();
        zl.dedup();
        if zl.len() < 10 || (zl[zl.len() - 1] - zl[0]) as f64 / 100.0 < 1.5 {
            continue;
        }
        let mut lv = vec![zl[0] as f64 / 100.0];
        for &v in &zl[1..] {
            let v = v as f64 / 100.0;
            if v - lv[lv.len() - 1] > 0.05 {
                lv.push(v);
            }
        }
        if lv.len() >= 8 {
            let mut r: Vec<f64> = lv.windows(2).map(|w| w[1] - w[0]).collect();
            if median(&mut r) < 0.25 {
                out.push(e as u32);
            }
        }
    }
    out
}

/// Elements whose smallest bbox side is under `min_feature` mm at 1:scale.
pub fn thin_elements(m: &Mesh, starts: &[u32], scale: f64, min_feature: f64) -> Vec<bool> {
    element_thickness(m, starts).iter().map(|&t| t * 1000.0 / scale < min_feature).collect()
}

/// Each element's thinnest dimension (model units): its height, or its plan thickness from
/// its own minimum-area rectangle, so a pane or railing counts as thin at any angle in plan
/// (Z is never tilted).
pub fn element_thickness(m: &Mesh, starts: &[u32]) -> Vec<f64> {
    use rayon::prelude::*;
    (0..starts.len() - 1)
        .into_par_iter()
        .map(|e| {
            let (mut zlo, mut zhi) = (f32::INFINITY, f32::NEG_INFINITY);
            let mut xy: Vec<[f64; 2]> = vec![];
            for t in &m.f[starts[e] as usize..starts[e + 1] as usize] {
                for &v in t {
                    let p = m.p[v as usize];
                    zlo = zlo.min(p[2]);
                    zhi = zhi.max(p[2]);
                    xy.push([p[0] as f64, p[1] as f64]);
                }
            }
            let r = crate::orient::min_area_rect(&xy);
            r.size[0].min(r.size[1]).min((zhi - zlo) as f64)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{Mesh, V3};

    /// A unit box at x offset `x0`: 8 vertices from `base`, 12 triangles as 6 quads (a, b).
    fn box_quads(p: &mut Vec<V3>, x0: f32) -> Vec<([u32; 3], [u32; 3])> {
        let base = p.len() as u32;
        for k in 0..8 {
            p.push([x0 + (k & 1) as f32, ((k >> 1) & 1) as f32, ((k >> 2) & 1) as f32]);
        }
        let q = |a: u32, b: u32, c: u32, d: u32| ([base + a, base + b, base + c], [base + a, base + c, base + d]);
        vec![q(0, 2, 3, 1), q(4, 5, 7, 6), q(0, 1, 5, 4), q(2, 6, 7, 3), q(0, 4, 6, 2), q(1, 3, 7, 5)]
    }

    #[test]
    fn interleaved_halves_join_into_one_element() {
        // Vectorworks order: first triangles of box A, then box B whole, then the second
        // triangles of box A. A's halves are open alone and closed together.
        let mut p = vec![];
        let a = box_quads(&mut p, 0.0);
        let b = box_quads(&mut p, 5.0);
        let mut f: Vec<[u32; 3]> = a.iter().map(|q| q.0).collect();
        f.extend(b.iter().flat_map(|q| [q.0, q.1]));
        f.extend(a.iter().map(|q| q.1));
        let mut m = Mesh { p, f };
        let st = split_elements(&mut m);
        assert_eq!(st, vec![0, 12, 24]);
        assert!(open_edges(&m.f[0..12]).is_empty() && open_edges(&m.f[12..24]).is_empty());
    }

    #[test]
    fn open_runs_that_stay_open_stay_apart() {
        // two runs of one component that do not close together (Revit-like): kept as two
        let mut p = vec![];
        let a = box_quads(&mut p, 0.0);
        let f: Vec<[u32; 3]> = vec![a[0].0, a[1].0, a[0].1];
        let mut m = Mesh { p, f: f.clone() };
        // a[1].0 is not connected to a[0]: three runs, nothing closes
        let st = split_elements(&mut m);
        assert_eq!(st.len() - 1, 3);
        assert_eq!(m.f, f);
    }
}
