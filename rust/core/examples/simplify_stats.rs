//! What print-resolution simplification leaves of a model: triangles, elements and closed
//! elements per cell size (mm, real). cargo run --release -p r2p-core --example simplify_stats MODEL.stl [cells]
use r2p_core::simplify::simplify_elements;
use r2p_core::pipeline::{self, Prepared};
use std::collections::HashMap;

/// Closed elements as the cutter counts them (cut.rs is_closed): every edge walked as often
/// one way as the other.
fn closed(m: &r2p_core::Mesh, st: &[u32]) -> usize {
    (0..st.len() - 1).filter(|&e| {
        let mut n: HashMap<(u32, u32), i32> = HashMap::new();
        for t in &m.f[st[e] as usize..st[e + 1] as usize] {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                *n.entry((a.min(b), a.max(b))).or_insert(0) += if a < b { 1 } else { -1 };
            }
        }
        !n.is_empty() && n.values().all(|&c| c == 0)
    }).count()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let path = &a[1];
    let cells: Vec<f64> = a.get(2).map(|s| s.split(',').map(|x| x.parse().unwrap()).collect()).unwrap_or(vec![2.5, 5.0, 10.0, 25.0]);
    let m = pipeline::load_path(std::path::Path::new(path), &mut |s| eprintln!("{s}")).unwrap();
    let name = std::path::Path::new(path).file_name().unwrap().to_string_lossy().to_string();
    let p = Prepared::new(m, "auto", 0.0, &name, 0, &mut |s| eprintln!("{s}")).unwrap();
    let ne = p.starts.len() - 1;
    println!("{name}: {} triangles, {ne} elements, {} closed", p.mesh.f.len(), closed(&p.mesh, &p.starts));
    for c in cells {
        let t = std::time::Instant::now();
        let (s, st, _) = simplify_elements(&p.mesh, &p.starts, (c / 1000.0) as f32);
        let dt = t.elapsed().as_secs_f64();
        println!("  cell {c:>5} mm: {:>10} triangles ({:5.1}%), {:>6} elements, {:>6} closed, {dt:.1} s",
            s.f.len(), 100.0 * s.f.len() as f64 / p.mesh.f.len() as f64, st.len() - 1, closed(&s, &st));
    }
}
