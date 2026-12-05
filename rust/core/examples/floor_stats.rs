//! Piece and plate counts of the real models (tests/models/real or R2P_REAL_MODELS), for
//! comparing split changes: cargo run --release -p r2p-core --example floor_stats [filter]
use r2p_core::pipeline::{self, Opts, Sink};
use serde_json::{json, Value};

/// The parts' triangles, by name.
#[derive(Default)]
struct Parts(Vec<(String, Vec<[[f32; 3]; 3]>)>);
impl Sink for Parts {
    fn put(&mut self, path: &str, d: Vec<u8>) -> Result<(), String> {
        if let Some(n) = path.strip_prefix("parts/").and_then(|p| p.strip_suffix(".stl")) {
            let k = u32::from_le_bytes(d[80..84].try_into().unwrap()) as usize;
            let t = (0..k).map(|i| {
                let o = 84 + 50 * i + 12;
                std::array::from_fn(|v| std::array::from_fn(|c| f32::from_le_bytes(d[o + 12 * v + 4 * c..o + 12 * v + 4 * c + 4].try_into().unwrap())))
            }).collect();
            self.0.push((n.to_string(), t));
        }
        Ok(())
    }
}

/// Volume (mm3) inside two pieces of adjacent levels at once, sampled every `h` mm where
/// their boxes overlap.
fn clash(parts: &[(String, Vec<[[f32; 3]; 3]>)], cells: &[[i64; 3]], h: f64) -> (f64, Vec<String>) {
    let mut vol = 0.0;
    let mut worst = vec![];
    for i in 0..parts.len() {
        for j in i + 1..parts.len() {
            if (cells[i][2] - cells[j][2]).abs() != 1 {
                continue;
            }
            let v = r2p_core::geom::overlap_volume(&parts[i].1, &parts[j].1, h);
            if v > 0.0 {
                vol += v;
                worst.push(format!("{}+{} {v:.1}", parts[i].0.split('_').next().unwrap(), parts[j].0.split('_').next().unwrap()));
            }
        }
    }
    (vol, worst)
}

fn main() {
    let dir = std::env::var("R2P_REAL_MODELS").unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/models/real").into());
    let repo = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/models/test_house_3storey_mm.stl").to_string();
    let filter = std::env::args().nth(1).unwrap_or_default();
    let p1s = "Bambu Lab P1S";
    let cases: Vec<(&str, String, &str, Value)> = vec![
        ("house 1:25", repo, "house.stl", json!({"scale": 25, "floors": 1, "printer": p1s})),
        ("d8 1:250", format!("{dir}/d8.stl"), "d8_1-250.stl", json!({"scale": 0, "floors": 1, "printer": p1s})),
        ("ESTRUCTURAL 1:100", format!("{dir}/ESTRUCTURAL.stl"), "ESTRUCTURAL.stl", json!({"scale": 100, "floors": 1, "printer": p1s})),
        ("reference 1:100", format!("{dir}/reference.stl"), "reference.stl", json!({"scale": 100, "floors": 1, "floor_cut": "auto", "margin": 2, "printer": p1s})),
    ];
    let check = std::env::var("CLASH").is_ok();
    println!("{:<20} {:<7} {:>6} {:>6} {:>6} {:>8} {:>8} {:>7} {:>10}", "model", "remove", "pieces", "plates", "levels", "cut_el", "uncap", "max_h", "clash_mm3");
    for (label, path, name, base) in cases {
        if !label.contains(&filter) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else { println!("{label}: missing {path}"); continue };
        for remove in [true, false] {
            let mut o = base.clone();
            o["keep_interior"] = json!(!remove);
            if let Ok(v) = std::env::var("FLOOR_SHAPE") {
                o["floor_shape"] = json!(v);
            }
            let mesh = pipeline::load(bytes.len() as u64, &mut |f| { f(&bytes); Ok(()) }).unwrap();
            let mut opts = Opts::from_json(&o).unwrap();
            opts.exploded = false;
            opts.threemf = false;
            opts.preview = false;
            let mut sink = Parts::default();
            let r = pipeline::run(mesh, name, &opts, &mut sink, &mut |_| {}).unwrap();
            let parts = r["parts"].as_array().cloned().unwrap_or_default();
            let maxh = parts.iter().map(|p| p["size"][2].as_f64().unwrap()).fold(0.0, f64::max);
            let levels = r["floors"]["slabs_mm"].as_array().map(|a| a.len()).unwrap_or(0);
            let (cv, worst) = if check {
                let cells: Vec<[i64; 3]> = sink.0.iter().map(|(n, _)| {
                    let p = parts.iter().find(|p| p["name"] == n.as_str()).unwrap();
                    std::array::from_fn(|k| p["cell"][k].as_i64().unwrap())
                }).collect();
                clash(&sink.0, &cells, 0.4)
            } else {
                (f64::NAN, vec![])
            };
            println!("{:<20} {:<7} {:>6} {:>6} {:>6} {:>8} {:>8} {:>7.1} {:>10.1}", label, remove, parts.len(), r["plates"], levels,
                r["cut_check"]["capped"].as_u64().unwrap_or(0) + r["cut_check"]["uncapped"].as_u64().unwrap_or(0), r["cut_check"]["uncapped"], maxh, cv);
            if !worst.is_empty() {
                println!("    overlaps: {}", worst.iter().take(8).cloned().collect::<Vec<_>>().join(", "));
            }
        }
    }
}
