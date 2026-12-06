//! Welded mesh: vector helpers, the mesh, the welder, a fast map for integer keys. Elements,
//! units and print-resolution simplification are in `elements`, `units` and `simplify`.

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
pub(crate) struct Fx(u64);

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

pub(crate) type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;

#[inline]
pub(crate) fn edge_key(a: u32, b: u32) -> u64 {
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    ((lo as u64) << 32) | hi as u64
}
