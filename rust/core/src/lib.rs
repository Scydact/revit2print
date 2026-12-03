//! revit2print core: STL stream parse, weld, Revit element split, units,
//! BVH + exterior visibility, stairs, thin filter (clean), scale, cut
//! planning, plane cut + cap, plate packing, images, report (pipeline).

pub mod bvh;
pub mod cut;
pub mod mesh;
pub mod options;
pub mod orient;
pub mod pack;
pub mod pipeline;
pub mod plates;
pub mod printers;
pub mod render;
pub mod sliver;
pub mod split;
pub mod stl;
pub mod threemf;
pub mod visibility;
pub mod zip;

pub use bvh::Bvh;
pub use mesh::{detect_units, guess_units, Guess, find_stairs, split_elements, thin_elements, Mesh, Welder};
pub use stl::{Bounds, StlReader, StlStream};
pub use visibility::visibility_scores;
/// Re-exported so front ends build option values without their own dependency.
pub use serde_json;

/// A triangle: three corners, x y z.
pub type Tri = [[f32; 3]; 3];

pub const UNITS: [(&str, f64); 5] = [("m", 1.0), ("mm", 0.001), ("cm", 0.01), ("ft", 0.3048), ("in", 0.0254)];

/// Python "%.{prec}g" formatting.
pub fn fmt_g(x: f64, prec: usize) -> String {
    if x == 0.0 || !x.is_finite() {
        return format!("{x}");
    }
    let e = format!("{:.*e}", prec - 1, x);
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let strip = |s: &str| if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s.to_string() };
    if exp < -4 || exp >= prec as i32 {
        format!("{}e{}{:02}", strip(mant), if exp < 0 { '-' } else { '+' }, exp.abs())
    } else {
        strip(&format!("{:.*}", (prec as i32 - 1 - exp).max(0) as usize, x))
    }
}

pub fn unit_factor(u: &str) -> Option<f64> {
    UNITS.iter().find(|(n, _)| *n == u).map(|(_, f)| *f)
}

#[derive(Clone, Debug)]
pub struct CleanOpts {
    pub scale: f64,
    pub threshold: f32,
    pub min_feature: f64,
    pub keep_interior: bool,
    pub samples: usize,
    pub nrays: usize,
    pub seed: u64,
}

impl Default for CleanOpts {
    fn default() -> Self {
        CleanOpts { scale: 75.0, threshold: 0.04, min_feature: 0.4, keep_interior: false, samples: 150, nrays: 24, seed: 0 }
    }
}

pub struct CleanResult {
    pub scores: Vec<f32>,
    pub stairs: Vec<u32>,
    pub thin: Vec<bool>,
    pub keep: Vec<bool>,
}

/// Run the clean step on a mesh already in metres. `log(stage)` is called
/// after each stage so callers can time it with their own clock.
pub fn clean(m: &Mesh, starts: &[u32], o: &CleanOpts, log: &mut dyn FnMut(&str)) -> CleanResult {
    let nc = starts.len() - 1;
    let stairs = find_stairs(m, starts);
    log(&format!("stairs: {}", stairs.len()));
    let scores = if o.keep_interior {
        vec![1.0; nc]
    } else {
        let b = Bvh::build(m);
        log(&format!("bvh: {} nodes", b.nodes.len()));
        let s = visibility_scores(m, &b, starts, o.samples, o.nrays, o.seed);
        log("visibility");
        s
    };
    let mut keep: Vec<bool> = scores.iter().map(|&s| s >= o.threshold).collect();
    for &s in &stairs {
        keep[s as usize] = true;
    }
    let thin = thin_elements(m, starts, o.scale, o.min_feature);
    if o.min_feature > 0.0 {
        for (k, t) in keep.iter_mut().zip(&thin) {
            *k &= !*t;
        }
    }
    log("thin filter");
    CleanResult { scores, stairs, thin, keep }
}

/// Binary STL of kept elements (same units as the mesh).
pub fn write_stl(m: &Mesh, starts: &[u32], keep: &[bool]) -> Vec<u8> {
    let n: usize = (0..keep.len()).filter(|&e| keep[e]).map(|e| (starts[e + 1] - starts[e]) as usize).sum();
    let mut out = Vec::with_capacity(84 + 50 * n);
    let mut hdr = [0u8; 80];
    let h = b"revit2print rust spike";
    hdr[..h.len()].copy_from_slice(h);
    out.extend_from_slice(&hdr);
    out.extend_from_slice(&(n as u32).to_le_bytes());
    for e in 0..keep.len() {
        if !keep[e] {
            continue;
        }
        for f in starts[e]..starts[e + 1] {
            let t = m.f[f as usize];
            let (a, b, c) = (m.p[t[0] as usize], m.p[t[1] as usize], m.p[t[2] as usize]);
            let nn = mesh::unit(mesh::cross(mesh::sub(b, a), mesh::sub(c, a)));
            for v in [nn, a, b, c] {
                for x in v {
                    out.extend_from_slice(&x.to_le_bytes());
                }
            }
            out.extend_from_slice(&[0, 0]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn g_format() {
        assert_eq!(super::fmt_g(3.001, 3), "3");
        assert_eq!(super::fmt_g(2998.6, 3), "3e+03");
        assert_eq!(super::fmt_g(9.84, 3), "9.84");
        assert_eq!(super::fmt_g(0.000123, 2), "0.00012");
    }
}
