//! Piece and plate counts of the real models (tests/models/real or R2P_REAL_MODELS), for
//! comparing split changes: cargo run --release -p r2p-core --example floor_stats [filter]
use r2p_core::pipeline::{self, Opts, Sink};
use serde_json::{json, Value};

struct Null;
impl Sink for Null {
    fn put(&mut self, _: &str, _: Vec<u8>) -> Result<(), String> {
        Ok(())
    }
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
    println!("{:<20} {:<7} {:>6} {:>6} {:>6} {:>8} {:>8} {:>7}", "model", "remove", "pieces", "plates", "levels", "cut_el", "uncap", "max_h");
    for (label, path, name, base) in cases {
        if !label.contains(&filter) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else { println!("{label}: missing {path}"); continue };
        for remove in [true, false] {
            let mut o = base.clone();
            o["keep_interior"] = json!(!remove);
            let mesh = pipeline::load(bytes.len() as u64, &mut |f| { f(&bytes); Ok(()) }).unwrap();
            let mut opts = Opts::from_json(&o).unwrap();
            opts.exploded = false;
            opts.threemf = false;
            opts.preview = false;
            let r = pipeline::run(mesh, name, &opts, &mut Null, &mut |_| {}).unwrap();
            let parts = r["parts"].as_array().cloned().unwrap_or_default();
            let maxh = parts.iter().map(|p| p["size"][2].as_f64().unwrap()).fold(0.0, f64::max);
            let levels = r["floors"]["slabs_mm"].as_array().map(|a| a.len()).unwrap_or(0);
            println!("{:<20} {:<7} {:>6} {:>6} {:>6} {:>8} {:>8} {:>7.1}", label, remove, parts.len(), r["plates"], levels,
                r["cut_check"]["capped"].as_u64().unwrap_or(0) + r["cut_check"]["uncapped"].as_u64().unwrap_or(0), r["cut_check"]["uncapped"], maxh);
        }
    }
}
