//! Welded mesh, Revit element split, units, stairs, thin elements.

use crate::stl::Bounds;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

pub type V3 = [f32; 3];

#[inline]
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
#[inline]
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
pub fn norm(a: V3) -> f32 {
    dot(a, a).sqrt()
}
#[inline]
pub fn unit(a: V3) -> V3 {
    let n = norm(a).max(1e-30);
    [a[0] / n, a[1] / n, a[2] / n]
}

pub struct Mesh {
    pub p: Vec<V3>,
    pub f: Vec<[u32; 3]>,
}

impl Mesh {
    #[inline]
    pub fn tri(&self, i: usize) -> (V3, V3, V3) {
        let t = self.f[i];
        (self.p[t[0] as usize], self.p[t[1] as usize], self.p[t[2] as usize])
    }
    /// Unnormalised face normal (length = 2 * area).
    #[inline]
    pub fn ncross(&self, i: usize) -> V3 {
        let (a, b, c) = self.tri(i);
        cross(sub(b, a), sub(c, a))
    }
    pub fn scale(&mut self, s: f32) {
        for v in &mut self.p {
            for x in v.iter_mut() {
                *x *= s;
            }
        }
    }
    pub fn bounds(&self) -> (V3, V3) {
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for v in &self.p {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
        (lo, hi)
    }
}

#[derive(Default)]
struct Fx(u64);
impl Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!()
    }
    fn write_u64(&mut self, x: u64) {
        // splitmix finaliser: good spread for packed integer keys
        let mut z = x.wrapping_add(0x9E3779B97F4A7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        self.0 = z ^ (z >> 31);
    }
}

/// Pass 2: quantised weld, same keys as revit2print.py `weld()`.
pub struct Welder {
    lo: [f64; 3],
    qstep: f64,
    map: HashMap<u64, u32, BuildHasherDefault<Fx>>,
    pub mesh: Mesh,
}

impl Welder {
    pub fn new(b: &Bounds, n_tris: usize) -> Self {
        let lo = [b.lo[0] as f64, b.lo[1] as f64, b.lo[2] as f64];
        let ext = (0..3).map(|k| (b.hi[k] - b.lo[k]) as f64).fold(0.0, f64::max);
        let qstep = (ext / 1.5e6).max(1e-9);
        Welder {
            lo,
            qstep,
            map: HashMap::with_capacity_and_hasher(n_tris / 2 + 16, Default::default()),
            mesh: Mesh { p: Vec::with_capacity(n_tris / 2 + 16), f: Vec::with_capacity(n_tris) },
        }
    }

    #[inline]
    pub fn add(&mut self, t: &[f32; 9]) {
        let mut tri = [0u32; 3];
        for (v, out) in tri.iter_mut().enumerate() {
            let mut key = 0u64;
            for k in 0..3 {
                let q = ((t[3 * v + k] as f64 - self.lo[k]) / self.qstep).round_ties_even() as i64;
                key = (key << 21) | (q as u64 & 0x1F_FFFF);
            }
            let p = &mut self.mesh.p;
            *out = *self.map.entry(key).or_insert_with(|| {
                p.push([t[3 * v], t[3 * v + 1], t[3 * v + 2]]);
                (p.len() - 1) as u32
            });
        }
        self.mesh.f.push(tri);
    }

    pub fn finish(self) -> Mesh {
        let mut m = self.mesh;
        m.p.shrink_to_fit();
        m
    }
}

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
pub fn split_elements(m: &Mesh) -> Vec<u32> {
    let mut par: Vec<u32> = (0..m.p.len() as u32).collect();
    for t in &m.f {
        for (a, b) in [(t[0], t[1]), (t[1], t[2])] {
            let (ra, rb) = (find(&mut par, a), find(&mut par, b));
            if ra != rb {
                let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
                par[hi as usize] = lo;
            }
        }
    }
    let mut starts = vec![0u32];
    let mut prev = u32::MAX;
    for (i, t) in m.f.iter().enumerate() {
        let c = find(&mut par, t[0]);
        if i > 0 && c != prev {
            starts.push(i as u32);
        }
        prev = c;
    }
    starts.push(m.f.len() as u32);
    starts
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    }
}

/// Floor-to-floor height from big horizontal surfaces -> unit guess.
pub fn detect_units(m: &Mesh) -> (&'static str, String) {
    let (lo, hi) = m.bounds();
    let ext: Vec<f64> = (0..3).map(|k| (hi[k] - lo[k]) as f64).collect();
    let step = if ext[2] > 0.0 { ext[2] / 2000.0 } else { 1.0 };
    let mut area: HashMap<i64, f64> = HashMap::new();
    for i in 0..m.f.len() {
        let n = m.ncross(i);
        let a2 = norm(n);
        if n[2] / a2.max(1e-30) > 0.99 {
            let z = m.p[m.f[i][0] as usize][2] as f64;
            *area.entry((z / step).round_ties_even() as i64).or_default() += a2 as f64 / 2.0;
        }
    }
    let foot = ext[0] * ext[1];
    let mut lv: Vec<f64> = area.iter().filter(|(_, &a)| a > 0.15 * foot).map(|(&b, _)| b as f64 * step).collect();
    lv.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut mg: Vec<f64> = vec![];
    for v in lv {
        if mg.is_empty() || v - mg[mg.len() - 1] > 0.05 * ext[2].max(1e-9) {
            mg.push(v);
        }
    }
    if mg.len() >= 3 {
        let mut d: Vec<f64> = mg.windows(2).map(|w| w[1] - w[0]).collect();
        let s = median(&mut d);
        for (u, f) in crate::UNITS {
            if (2.4..=6.0).contains(&(s * f)) {
                return (u, format!("floor-to-floor {} {} = {:.2} m over {} levels", crate::fmt_g(s, 3), u, s * f, mg.len()));
            }
        }
    }
    let big = ext.iter().cloned().fold(0.0, f64::max);
    if big > 1500.0 {
        return ("mm", format!("fallback from overall size {} (no clear floor levels)", crate::fmt_g(big, 4)));
    }
    // read as metres this would be a building over 100 m tall or 400 m long with no floor
    // levels: far more likely a model already scaled to print size, in mm
    if ext[2] > 100.0 || big > 400.0 {
        return ("print", format!("no floor levels, and {} x {} x {} read as metres would be a {:.0} m tall building: \
            taken as already at print size, in mm (choose units m if it really is in metres)",
            crate::fmt_g(ext[0], 4), crate::fmt_g(ext[1], 4), crate::fmt_g(ext[2], 4), ext[2]));
    }
    ("m", format!("fallback from overall size {} (no clear floor levels)", crate::fmt_g(big, 4)))
}

/// Stairs: 8+ evenly spaced horizontal levels over 1.5 m (mesh in metres).
pub fn find_stairs(m: &Mesh, starts: &[u32]) -> Vec<u32> {
    let mut out = vec![];
    let mut zl: Vec<i64> = vec![];
    for e in 0..starts.len() - 1 {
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
    (0..starts.len() - 1)
        .map(|e| {
            let mut lo = [f32::INFINITY; 3];
            let mut hi = [f32::NEG_INFINITY; 3];
            for t in &m.f[starts[e] as usize..starts[e + 1] as usize] {
                for &v in t {
                    let p = m.p[v as usize];
                    for k in 0..3 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                }
            }
            let t = (0..3).map(|k| (hi[k] - lo[k]) as f64).fold(f64::INFINITY, f64::min);
            t * 1000.0 / scale < min_feature
        })
        .collect()
}
