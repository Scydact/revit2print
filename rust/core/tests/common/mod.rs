//! Helpers shared by the integration tests (and the examples, through `#[path]`): an
//! in-memory sink, the test models, STL parsing, synthetic solids, the overlap check.
#![allow(dead_code)]

use r2p_core::pipeline::{self, Sink};
use r2p_core::Mesh;
use serde_json::Value;
use std::collections::HashMap;

pub type Tri = [[f32; 3]; 3];

/// Output files kept in memory, by path.
#[derive(Default)]
pub struct Mem(pub HashMap<String, Vec<u8>>);
impl Sink for Mem {
    fn put(&mut self, path: &str, data: Vec<u8>) -> Result<(), String> {
        self.0.insert(path.to_string(), data);
        Ok(())
    }
}

/// A model of the repository's tests/models, as bytes.
pub fn model(name: &str) -> Vec<u8> {
    let path = format!("{}/../../tests/models/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// An STL (binary) in memory, welded.
pub fn load(bytes: &[u8]) -> Mesh {
    pipeline::load(bytes.len() as u64, &mut |f| {
        f(bytes);
        Ok(())
    })
    .unwrap()
}

/// The triangles of a binary STL.
pub fn stl_tris(d: &[u8]) -> Vec<Tri> {
    let k = u32::from_le_bytes(d[80..84].try_into().unwrap()) as usize;
    (0..k).map(|i| {
        let o = 84 + 50 * i + 12;
        std::array::from_fn(|v| std::array::from_fn(|c| f32::from_le_bytes(d[o + 12 * v + 4 * c..o + 12 * v + 4 * c + 4].try_into().unwrap())))
    }).collect()
}

/// A binary STL of these solids, one after another.
pub fn stl_bytes(elements: &[Vec<Tri>]) -> Vec<u8> {
    let n: usize = elements.iter().map(|e| e.len()).sum();
    let mut b = vec![0u8; 80];
    b.extend((n as u32).to_le_bytes());
    for t in elements.iter().flatten() {
        b.extend([0u8; 12]);
        for v in t {
            for x in v {
                b.extend(x.to_le_bytes());
            }
        }
        b.extend([0u8; 2]);
    }
    b
}

/// The run's pieces: name, cut-grid cell and triangles (from parts/*.stl).
pub fn parts(mem: &Mem, rep: &Value) -> Vec<(String, [i64; 3], Vec<Tri>)> {
    rep["parts"].as_array().unwrap().iter().map(|p| {
        let name = p["name"].as_str().unwrap().to_string();
        let cell = std::array::from_fn(|k| p["cell"][k].as_i64().unwrap());
        let t = stl_tris(&mem.0[&format!("parts/{name}.stl")]);
        (name, cell, t)
    }).collect()
}

/// No two pieces of adjacent levels share more than `max` mm3 (sampled every `h` mm).
pub fn assert_no_overlap(ps: &[(String, [i64; 3], Vec<Tri>)], h: f64, max: f64, what: &str) {
    for (i, a) in ps.iter().enumerate() {
        for b in &ps[i + 1..] {
            if (a.1[2] - b.1[2]).abs() == 1 {
                let v = r2p_core::geom::overlap_volume(&a.2, &b.2, h);
                assert!(v < max, "{what}: {} and {} overlap by {v:.2} mm3", a.0, b.0);
            }
        }
    }
}

/// A hexahedron from its 8 corners (bottom 4 counterclockwise from above, then top 4), as
/// 12 outward triangles.
pub fn hexa(c: [[f64; 3]; 8]) -> Vec<Tri> {
    let q = [(0, 3, 2, 1), (4, 5, 6, 7), (0, 1, 5, 4), (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7)];
    let p = |i: usize| c[i].map(|x| x as f32);
    q.iter().flat_map(|&(a, b, cc, d)| [[p(a), p(b), p(cc)], [p(a), p(cc), p(d)]]).collect()
}

pub fn cuboid(lo: [f64; 3], hi: [f64; 3]) -> Vec<Tri> {
    let [x0, y0, z0] = lo;
    let [x1, y1, z1] = hi;
    hexa([[x0, y0, z0], [x1, y0, z0], [x1, y1, z0], [x0, y1, z0], [x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]])
}

/// A square bar of side `s` from `a` to `b` (a diagonal brace), in the XZ plane.
pub fn bar(a: [f64; 3], b: [f64; 3], s: f64) -> Vec<Tri> {
    let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
    let l = (dx * dx + dz * dz).sqrt();
    // across the bar in XZ, and along Y
    let n = [-dz / l * s / 2.0, 0.0, dx / l * s / 2.0];
    let at = |p: [f64; 3], sn: f64, sy: f64| [p[0] + sn * n[0], p[1] + sy * s / 2.0, p[2] + sn * n[2]];
    hexa([at(a, 1.0, -1.0), at(a, -1.0, -1.0), at(a, -1.0, 1.0), at(a, 1.0, 1.0), at(b, 1.0, -1.0), at(b, -1.0, -1.0), at(b, -1.0, 1.0), at(b, 1.0, 1.0)])
}
