//! End-to-end run on the synthetic test house (tests/models, mm units).
//! Expected values match the Python reference (python/revit2print.py).

use r2p_core::pipeline::{self, Opts, Sink};
use std::collections::HashMap;

#[derive(Default)]
struct Mem(HashMap<String, Vec<u8>>);
impl Sink for Mem {
    fn put(&mut self, path: &str, data: Vec<u8>) -> Result<(), String> {
        self.0.insert(path.to_string(), data);
        Ok(())
    }
}

#[test]
fn test_house_1_to_50_bambu() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/models/test_house_3storey_mm.stl");
    let bytes = std::fs::read(path).expect("test model");
    let mesh = pipeline::load(bytes.len() as u64, &mut |f| {
        f(&bytes);
        Ok(())
    })
    .unwrap();
    let o = Opts { scale: 50.0, ..Default::default() };
    let mut out = Mem::default();
    let rep = pipeline::run(mesh, "house.stl", &o, &mut out, &mut |_| {}).unwrap();
    assert_eq!(rep["units"]["unit"], "mm");
    assert_eq!(rep["clean"]["elements_in"], 28);
    assert_eq!(rep["clean"]["elements_out"], 17);
    assert_eq!(rep["clean"]["stairs_kept"], 3);
    assert_eq!(rep["model_size_mm"], serde_json::json!([405.0, 245.0, 188.0]));
    assert_eq!(rep["cuts_mm"]["x"], serde_json::json!([203.0]));
    assert_eq!(rep["pieces"], 2);
    assert_eq!(rep["plates"], 2);
    assert_eq!(rep["cut_check"]["open_pieces"], 0);
    for f in ["report.json", "clean_full.stl", "assembly.png", "exploded.png", "all_plates_orca_bambu.3mf",
              "plates/plate_01.stl", "plates/plate_01.3mf", "plates/plate_02.3mf", "parts/P01_x0y0z0.stl"] {
        assert!(out.0.contains_key(f), "missing {f}");
    }
}
