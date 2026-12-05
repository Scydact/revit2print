//! Split by floor where elements overlap at their joints, as Revit exports them: columns run
//! up into the floor slab, a brace runs into the beam under it. Pieces of adjacent levels
//! must not share volume (Tested regression, 2026-12-05: kept whole below the floor cut, an
//! element's top stayed inside the slab or beam that went to the piece above; ESTRUCTURAL by
//! floor, P43's braces inside P51's truss).

use r2p_core::geom::overlap_volume;
use r2p_core::pipeline::{self, Opts, Sink};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Default)]
struct Mem(HashMap<String, Vec<u8>>);
impl Sink for Mem {
    fn put(&mut self, path: &str, data: Vec<u8>) -> Result<(), String> {
        self.0.insert(path.to_string(), data);
        Ok(())
    }
}

type Tri = [[f32; 3]; 3];

/// A hexahedron from its 8 corners (bottom 4 counterclockwise from above, then top 4), as
/// 12 outward triangles.
fn hexa(c: [[f64; 3]; 8]) -> Vec<Tri> {
    let q = [(0, 3, 2, 1), (4, 5, 6, 7), (0, 1, 5, 4), (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7)];
    let p = |i: usize| c[i].map(|x| x as f32);
    q.iter().flat_map(|&(a, b, cc, d)| [[p(a), p(b), p(cc)], [p(a), p(cc), p(d)]]).collect()
}

fn cuboid(lo: [f64; 3], hi: [f64; 3]) -> Vec<Tri> {
    let [x0, y0, z0] = lo;
    let [x1, y1, z1] = hi;
    hexa([[x0, y0, z0], [x1, y0, z0], [x1, y1, z0], [x0, y1, z0], [x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]])
}

/// A square bar of side `s` from `a` to `b` (a diagonal brace), in the XZ plane.
fn bar(a: [f64; 3], b: [f64; 3], s: f64) -> Vec<Tri> {
    let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
    let l = (dx * dx + dz * dz).sqrt();
    // across the bar in XZ, and along Y
    let n = [-dz / l * s / 2.0, 0.0, dx / l * s / 2.0];
    let at = |p: [f64; 3], sn: f64, sy: f64| [p[0] + sn * n[0], p[1] + sy * s / 2.0, p[2] + sn * n[2]];
    hexa([at(a, 1.0, -1.0), at(a, -1.0, -1.0), at(a, -1.0, 1.0), at(a, 1.0, 1.0), at(b, 1.0, -1.0), at(b, -1.0, -1.0), at(b, -1.0, 1.0), at(b, 1.0, 1.0)])
}

fn stl(elements: &[Vec<Tri>]) -> Vec<u8> {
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

fn parts(mem: &Mem, rep: &Value) -> Vec<(String, i64, Vec<Tri>)> {
    rep["parts"].as_array().unwrap().iter().map(|p| {
        let name = p["name"].as_str().unwrap().to_string();
        let d = &mem.0[&format!("parts/{name}.stl")];
        let k = u32::from_le_bytes(d[80..84].try_into().unwrap()) as usize;
        let t = (0..k).map(|i| {
            let o = 84 + 50 * i + 12;
            std::array::from_fn(|v| std::array::from_fn(|c| f32::from_le_bytes(d[o + 12 * v + 4 * c..o + 12 * v + 4 * c + 4].try_into().unwrap())))
        }).collect();
        (name, p["cell"][2].as_i64().unwrap(), t)
    }).collect()
}

/// Two storeys of 3 m (mm units): slabs 200 thick, a beam 500 deep under the first floor
/// slab, columns from each slab up to the top of the next (through it, as Revit joins them),
/// and a brace from the ground up into the beam.
fn frame() -> Vec<Vec<Tri>> {
    let mut e = vec![
        cuboid([0.0, 0.0, -200.0], [12000.0, 9000.0, 0.0]),
        cuboid([0.0, 0.0, 3000.0], [12000.0, 9000.0, 3200.0]),
        cuboid([0.0, 0.0, 6000.0], [12000.0, 9000.0, 6200.0]),
        cuboid([0.0, 4350.0, 2500.0], [12000.0, 4650.0, 3000.0]),
    ];
    // away from the slab corners: a shared corner vertex would weld a column to its slab
    // into one element
    for (x, y) in [(1000.0, 1000.0), (10700.0, 1000.0), (1000.0, 7700.0), (10700.0, 7700.0), (5850.0, 4350.0)] {
        e.push(cuboid([x, y, 0.0], [x + 300.0, y + 300.0, 3200.0]));
        e.push(cuboid([x, y, 3200.0], [x + 300.0, y + 300.0, 6200.0]));
    }
    e.push(bar([2000.0, 4500.0, 0.0], [5000.0, 4500.0, 2800.0], 200.0));
    e
}

#[test]
fn floor_pieces_do_not_overlap_at_joints() {
    let bytes = stl(&frame());
    for shape in ["plane", "slabs"] {
        let m = pipeline::load(bytes.len() as u64, &mut |f| {
            f(&bytes);
            Ok(())
        })
        .unwrap();
        let mut o = Opts::from_json(&serde_json::json!({"scale": 50, "floors": 1, "floor_shape": shape})).unwrap();
        o.exploded = false;
        o.threemf = false;
        let mut mem = Mem::default();
        let rep = pipeline::run(m, "frame.stl", &o, &mut mem, &mut |_| {}).unwrap();
        assert_eq!(rep["floors"]["floor_cuts_mm"].as_array().unwrap().len(), 2, "{shape}: {}", rep["floors"]);
        let ps = parts(&mem, &rep);
        for (i, a) in ps.iter().enumerate() {
            for b in &ps[i + 1..] {
                if (a.1 - b.1).abs() == 1 {
                    let v = overlap_volume(&a.2, &b.2, 0.2);
                    assert!(v < 0.05, "{shape}: {} and {} overlap by {v:.2} mm3", a.0, b.0);
                }
            }
        }
    }
}
