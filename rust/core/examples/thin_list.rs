//! The elements the thin check drops at a scale, with their size: cargo run --release -p
//! r2p-core --example thin_list MODEL.stl SCALE [min_feature_mm]
use r2p_core::elements::element_thickness;
use r2p_core::pipeline::{self, Prepared};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (path, scale) = (&a[1], a[2].parse::<f64>().unwrap());
    let minf: f64 = a.get(3).map(|s| s.parse().unwrap()).unwrap_or(0.4);
    let m = pipeline::load_path(std::path::Path::new(path), &mut |_| {}).unwrap();
    let name = std::path::Path::new(path).file_name().unwrap().to_string_lossy().to_string();
    let p = Prepared::new(m, "auto", 0.0, &name, 0, &mut |s| eprintln!("{s}")).unwrap();
    let t = element_thickness(&p.mesh, &p.starts);
    let mut rows = vec![];
    for e in 0..p.starts.len() - 1 {
        if t[e] * 1000.0 / scale >= minf {
            continue;
        }
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for f in &p.mesh.f[p.starts[e] as usize..p.starts[e + 1] as usize] {
            for &v in f {
                for k in 0..3 {
                    lo[k] = lo[k].min(p.mesh.p[v as usize][k]);
                    hi[k] = hi[k].max(p.mesh.p[v as usize][k]);
                }
            }
        }
        rows.push((t[e], [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]], lo[2], p.starts[e + 1] - p.starts[e]));
    }
    rows.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    println!("{} elements under {minf} mm at 1:{scale} (thinnest dimension, real m; box m; base z m; triangles):", rows.len());
    for (t, b, z, n) in rows {
        println!("  {:.3} m = {:.2} mm   box {:.2} x {:.2} x {:.2}   z {:.2}   {n} tris", t, t * 1000.0 / scale, b[0], b[1], b[2], z);
    }
}
