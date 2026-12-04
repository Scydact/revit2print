//! Floating slivers: bodies of a piece that hang from the piece above it. A cut under a
//! slab leaves what hangs below that slab (beam drops, soffits, lintels) in the piece
//! below, touching only the cut plane: printed upright they start in mid-air.

use crate::plates::Tri;
use std::collections::HashMap;

/// How floating slivers are handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SliverMode {
    /// moved to the piece above (dropped when that piece would no longer fit the bed): it
    /// then hangs under that piece's floor, which no longer sits on the bed
    Attach,
    /// removed: the default (Tested: on d8, attached lintels 0.5 mm deep lifted whole floors
    /// off the bed, and the user asked for flat floors, 2026-12-04)
    #[default]
    Drop,
    /// left in place, loose
    Keep,
}

impl SliverMode {
    pub fn parse(s: &str) -> Result<SliverMode, String> {
        match s {
            "attach" => Ok(SliverMode::Attach),
            "drop" => Ok(SliverMode::Drop),
            "keep" => Ok(SliverMode::Keep),
            _ => Err(format!("slivers: '{s}' is not attach, drop or keep")),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            SliverMode::Attach => "attach",
            SliverMode::Drop => "drop",
            SliverMode::Keep => "keep",
        }
    }
}

/// Triangle and box overlap (separating axes: box faces, triangle normal, edge crosses).
fn tri_box(t: &Tri, lo: [f64; 3], hi: [f64; 3]) -> bool {
    let c = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let h = [0, 1, 2].map(|k| (hi[k] - lo[k]) / 2.0);
    let v: Vec<[f64; 3]> = t.iter().map(|p| [0, 1, 2].map(|k| p[k] as f64 - c[k])).collect();
    for k in 0..3 {
        let (mn, mx) = v.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p[k]), a.1.max(p[k])));
        if mn > h[k] || mx < -h[k] {
            return false;
        }
    }
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let e = [sub(v[1], v[0]), sub(v[2], v[1]), sub(v[0], v[2])];
    let mut axes = vec![cross(e[0], e[1])];
    for ei in e {
        for k in 0..3 {
            let mut u = [0.0; 3];
            u[k] = 1.0;
            axes.push(cross(u, ei));
        }
    }
    for a in axes {
        if dot(a, a) < 1e-18 {
            continue;
        }
        let r = h[0] * a[0].abs() + h[1] * a[1].abs() + h[2] * a[2].abs();
        let p: Vec<f64> = v.iter().map(|q| dot(*q, a)).collect();
        let (mn, mx) = p.iter().fold((f64::MAX, f64::MIN), |x, &q| (x.0.min(q), x.1.max(q)));
        if mn > r || mx < -r {
            return false;
        }
    }
    true
}

/// Connected bodies of a triangle soup (triangles sharing a vertex position).
fn bodies(tris: &[Tri]) -> Vec<Vec<usize>> {
    let key = |v: [f32; 3]| v.map(|x| (x as f64 * 1e4).round() as i64);
    let mut id: HashMap<[i64; 3], usize> = HashMap::new();
    let mut par: Vec<usize> = vec![];
    fn find(par: &mut [usize], mut a: usize) -> usize {
        while par[a] != a {
            par[a] = par[par[a]];
            a = par[a];
        }
        a
    }
    let tv: Vec<[usize; 3]> = tris.iter().map(|t| t.map(|v| {
        let n = id.len();
        let i = *id.entry(key(v)).or_insert(n);
        if i == par.len() {
            par.push(i);
        }
        i
    })).collect();
    for t in &tv {
        let a = find(&mut par, t[0]);
        for &v in &t[1..] {
            let b = find(&mut par, v);
            par[b] = a;
        }
    }
    let mut out: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, t) in tv.iter().enumerate() {
        let r = find(&mut par, t[0]);
        out.entry(r).or_default().push(i);
    }
    let mut v: Vec<Vec<usize>> = out.into_values().collect();
    v.sort_by_key(|b| b[0]);
    v
}

/// Splits a piece between `z_bot` and the cut `z_top` into (the rest, slivers): bodies
/// that touch the cut above, stay clear of the piece's floor, are at most `max_h` tall and
/// touch no other body (resting on it, abutting it or set into it), apart from the cut plane.
pub fn split_slivers(tris: &[Tri], z_bot: f64, z_top: f64, max_h: f64) -> (Vec<Tri>, Vec<Vec<Tri>>) {
    let tol = 0.02;
    let bs = bodies(tris);
    if bs.len() < 2 {
        return (tris.to_vec(), vec![]);
    }
    let bounds = |b: &[usize]| {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for &i in b {
            for v in &tris[i] {
                for k in 0..3 {
                    lo[k] = lo[k].min(v[k] as f64);
                    hi[k] = hi[k].max(v[k] as f64);
                }
            }
        }
        (lo, hi)
    };
    let bb: Vec<([f64; 3], [f64; 3])> = bs.iter().map(|b| bounds(b)).collect();
    let cand: Vec<usize> = (0..bs.len()).filter(|&k| {
        let (lo, hi) = bb[k];
        hi[2] > z_top - tol && lo[2] > z_bot + tol && hi[2] - lo[2] <= max_h
    }).collect();
    let mut is_sliver = vec![false; bs.len()];
    for &k in &cand {
        let (lo, hi) = bb[k];
        // another body touching it or passing through it (an element resting on, or set
        // into, another); the cut plane on top does not count
        let (bl, bh) = ([lo[0] - tol, lo[1] - tol, lo[2] - tol], [hi[0] + tol, hi[1] + tol, hi[2] - tol]);
        let rests = (0..bs.len()).filter(|&j| j != k).any(|j| {
            let (ol, oh) = bb[j];
            if (0..3).any(|a| ol[a] > bh[a] || oh[a] < bl[a]) {
                return false;
            }
            bs[j].iter().any(|&i| tri_box(&tris[i], bl, bh))
        });
        is_sliver[k] = !rests;
    }
    let mut rest = vec![];
    let mut sl = vec![];
    for (k, b) in bs.iter().enumerate() {
        let t: Vec<Tri> = b.iter().map(|&i| tris[i]).collect();
        if is_sliver[k] {
            sl.push(t);
        } else {
            rest.extend(t);
        }
    }
    (rest, sl)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(lo: [f32; 3], s: [f32; 3]) -> Vec<Tri> {
        let p = |i: u32| [lo[0] + (i & 1) as f32 * s[0], lo[1] + ((i >> 1) & 1) as f32 * s[1], lo[2] + ((i >> 2) & 1) as f32 * s[2]];
        let mut out = vec![];
        for q in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
            out.push([p(q[0]), p(q[1]), p(q[2])]);
            out.push([p(q[0]), p(q[2]), p(q[3])]);
        }
        out
    }

    #[test]
    fn beam_drop_under_the_cut_is_a_sliver() {
        // a storey 0..16 (floor slab and a wall) and a 0.6 mm beam drop under the cut at 16
        let mut t = cube([0.0, 0.0, 0.0], [50.0, 50.0, 1.0]);
        t.extend(cube([0.0, 0.0, 1.0], [1.0, 50.0, 15.0]));
        let n = t.len();
        t.extend(cube([20.0, 10.0, 15.4], [2.0, 30.0, 0.6]));
        let (rest, sl) = split_slivers(&t, 0.0, 16.0, 4.0);
        assert_eq!(rest.len(), n);
        assert_eq!(sl.len(), 1);
    }

    #[test]
    fn a_beam_set_into_walls_is_not() {
        // a separate beam under the cut whose ends sit inside two walls (overlapping, no
        // shared vertices, as Revit exports them)
        let mut t = cube([0.0, 0.0, 0.0], [50.0, 50.0, 1.0]);
        t.extend(cube([0.0, 0.0, 1.0], [1.0, 50.0, 15.0]));
        t.extend(cube([40.0, 0.0, 1.0], [1.0, 50.0, 15.0]));
        t.extend(cube([0.5, 20.0, 15.4], [40.0, 2.0, 0.6]));
        let (_, sl) = split_slivers(&t, 0.0, 16.0, 4.0);
        assert!(sl.is_empty());
    }

    #[test]
    fn a_block_resting_on_another_is_not() {
        // a separate element standing on the slab, up to the cut: it rests on the slab
        let mut t = cube([0.0, 0.0, 0.0], [50.0, 50.0, 1.0]);
        t.extend(cube([20.0, 20.0, 1.0], [2.0, 2.0, 15.0]));
        let (_, sl) = split_slivers(&t, 0.0, 16.0, 20.0);
        assert!(sl.is_empty());
    }
}
