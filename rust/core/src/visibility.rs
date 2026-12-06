//! Exterior visibility per element: mean over area-weighted surface samples
//! of the open-sky fraction (best of the two sides), as in revit2print.py.

use crate::bvh::Bvh;
use crate::mesh::{dot, norm, Mesh, V3};
use rayon::prelude::*;

struct Rng(u64);
impl Rng {
    #[inline]
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^= z >> 31;
        (z >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }
}

pub fn fib_dirs(n: usize) -> Vec<V3> {
    (0..n)
        .map(|i| {
            let k = i as f64 + 0.5;
            let ph = (1.0 - 2.0 * k / n as f64).acos();
            let th = std::f64::consts::PI * (1.0 + 5f64.sqrt()) * k;
            [(th.cos() * ph.sin()) as f32, (th.sin() * ph.sin()) as f32, ph.cos() as f32]
        })
        .collect()
}

/// Elements not in `need` are not sampled (NaN) but still block the rays of the others.
pub fn visibility_scores(m: &Mesh, b: &Bvh, starts: &[u32], need: &[bool], samples: usize, nrays: usize, seed: u64) -> Vec<f32> {
    let dirs = fib_dirs(nrays);
    let eps = 1e-3f32; // metres
    let nc = starts.len() - 1;
    crate::progress::start(crate::progress::ANALYSE, nc);
    (0..nc)
        .into_par_iter()
        .with_min_len(4)
        .map_init(Vec::<f64>::new, |cum, e| {
            let (s0, s1) = (starts[e] as usize, starts[e + 1] as usize);
            crate::progress::add(1);
            if !need[e] {
                return f32::NAN;
            }
            cum.clear();
            let mut acc = 0f64;
            for i in s0..s1 {
                acc += norm(m.ncross(i)) as f64 / 2.0;
                cum.push(acc);
            }
            let tot = acc;
            let mut rng = Rng(seed ^ (e as u64).wrapping_mul(0xD1B54A32D192ED03));
            let mut sum = 0f64;
            for _ in 0..samples {
                let u = rng.next() * tot;
                let j = cum.partition_point(|&c| c < u).min(s1 - s0 - 1);
                let f = s0 + j;
                let (mut w1, mut w2) = (rng.next() as f32, rng.next() as f32);
                if w1 + w2 > 1.0 {
                    w1 = 1.0 - w1;
                    w2 = 1.0 - w2;
                }
                let (a, bb, c) = m.tri(f);
                let p: V3 = std::array::from_fn(|k| a[k] + w1 * (bb[k] - a[k]) + w2 * (c[k] - a[k]));
                let nn = m.ncross(f);
                let l = norm(nn).max(1e-30);
                let n: V3 = [nn[0] / l, nn[1] / l, nn[2] / l];
                let mut esc = [0u32; 2];
                let mut cnt = 0f32;
                for d in &dirs {
                    let dn = dot(n, *d);
                    let (s, sg) = if dn > 0.0 {
                        (0, 1.0)
                    } else if dn < 0.0 {
                        (1, -1.0)
                    } else {
                        continue;
                    };
                    let o: V3 = std::array::from_fn(|k| p[k] + n[k] * sg * eps);
                    if !b.occluded(o, *d) {
                        esc[s] += 1;
                    }
                    cnt += 0.5;
                }
                sum += (esc[0].max(esc[1]) as f32 / cnt.max(1.0)) as f64;
            }
            (sum / samples as f64) as f32
        })
        .collect()
}
