//! Regression tests on real exports: each case runs a model with the settings that once
//! broke, then checks that regression and the general rules (no overlapping pieces, volume
//! kept by the cuts, every piece fits the bed). Models live in tests/models/real (or the
//! folder in R2P_REAL_MODELS); a model that is not there is skipped, so CI runs every case
//! whose model has been published (with its owner's approval). See tests/models/real/README.md.

use r2p_core::pipeline::{self, Opts, Sink};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Default)]
struct Mem(HashMap<String, Vec<u8>>);
impl Sink for Mem {
    fn put(&mut self, path: &str, data: Vec<u8>) -> Result<(), String> {
        self.0.insert(path.to_string(), data);
        Ok(())
    }
}

fn dir() -> PathBuf {
    std::env::var("R2P_REAL_MODELS").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/models/real")))
}

/// Runs `file` (from the models folder, or `repo` for one in the repository) under the input
/// name `name` (scale models are recognised by it) with `opts`; None when the model is missing.
fn run(file: &str, name: &str, opts: Value) -> Option<Value> {
    let path = if let Some(p) = file.strip_prefix("repo:") { PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join(p) } else { dir().join(file) };
    let Ok(bytes) = std::fs::read(&path) else {
        eprintln!("skipped: {} not found (see tests/models/real/README.md)", path.display());
        return None;
    };
    let mesh = pipeline::load(bytes.len() as u64, &mut |f| {
        f(&bytes);
        Ok(())
    })
    .unwrap();
    // the cases were set with interior geometry removed (the default until 2026-12-04)
    let mut opts = opts;
    if opts.get("keep_interior").is_none() {
        opts["keep_interior"] = json!(false);
    }
    let mut o = Opts::from_json(&opts).unwrap();
    o.exploded = false;
    o.threemf = false;
    let rep = pipeline::run(mesh, name, &o, &mut Mem::default(), &mut |_| {}).unwrap();
    general(&rep, &o);
    Some(rep)
}

/// Rules every run keeps.
fn general(rep: &Value, o: &Opts) {
    let parts = rep["parts"].as_array().expect("parts");
    // cut pieces keep the volume of what was cut (Tested regression: elements copied whole
    // into the next level, "volume kept within 100%")
    let dv = rep["cut_check"]["max_volume_error_pct"].as_f64().unwrap();
    assert!(dv < 0.01, "volume error {dv}%");
    // no two pieces overlap (the same regression: the top level overlapped the one below).
    // In floor mode a storey may reach up past the floor cut into the slab band above (the
    // elements kept whole under the slab), so adjacent levels may overlap in Z by that band.
    let band = floor_band(rep);
    let b = |p: &Value, k: usize| (p["min"][k].as_f64().unwrap(), p["min"][k].as_f64().unwrap() + p["size"][k].as_f64().unwrap());
    for (i, p) in parts.iter().enumerate() {
        for q in &parts[i + 1..] {
            let adjacent = (p["cell"][2].as_i64().unwrap() - q["cell"][2].as_i64().unwrap()).abs() == 1;
            let over = (0..3).all(|k| {
                let ((a0, a1), (b0, b1)) = (b(p, k), b(q, k));
                a1.min(b1) - a0.max(b0) > 0.5 + if k == 2 && adjacent { band } else { 0.0 }
            });
            assert!(!over, "{} overlaps {}", p["name"], q["name"]);
        }
    }
    // every piece fits the usable bed, turned if need be
    let bed = rep["bed_mm"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect::<Vec<_>>();
    let (bx, by) = (bed[0] - 2.0 * o.margin, bed[1] - 2.0 * o.margin);
    for p in parts {
        let s = |k: usize| p["size"][k].as_f64().unwrap();
        let fits = (s(0) <= bx + 0.5 && s(1) <= by + 0.5) || (s(1) <= bx + 0.5 && s(0) <= by + 0.5);
        assert!(fits && s(2) <= bed[2] + 0.5, "{} ({} x {}) does not fit {bx} x {by}", p["name"], s(0), s(1));
    }
}

/// Floor mode: the deepest band between a floor cut and the top of the slab above it, mm.
fn floor_band(rep: &Value) -> f64 {
    let f = &rep["floors"];
    let tops: Vec<f64> = f["slabs_mm"].as_array().map(|a| a.iter().filter_map(|s| s["top"].as_f64()).collect()).unwrap_or_default();
    let cuts: Vec<f64> = f["floor_cuts_mm"].as_array().map(|a| a.iter().filter_map(|c| c.as_f64()).collect()).unwrap_or_default();
    cuts.iter().filter_map(|&c| tops.iter().copied().filter(|&t| t >= c).fold(None, |m: Option<f64>, t| Some(m.map_or(t, |m| m.min(t)))).map(|t| t - c)).fold(0.0, f64::max)
}

const P1S: &str = "Bambu Lab P1S";

/// Test house at 1:25 by floor: its roof level was copied whole into the level above
/// (volume kept within 100%): the general rules catch it. In the repository, so CI runs it.
#[test]
fn house_floors_1_to_25() {
    run("repo:tests/models/test_house_3storey_mm.stl", "house.stl", json!({"scale": 25, "floors": 1, "printer": P1S})).unwrap();
}

/// d8 (a remeshed model at 1:250): junk of the next floor on piece tops (a film of a slab
/// that is not flat), floating slivers lifting floors off the bed. Slivers are dropped by
/// default and every storey is one piece.
#[test]
fn d8_floors() {
    let Some(r) = run("d8.stl", "d8_1-250.stl", json!({"scale": 0, "floors": 1, "printer": P1S})) else { return };
    assert_eq!(r["scale"], "1:250");
    assert_eq!(r["parts"].as_array().unwrap().len(), 15);
    assert_eq!(r["slivers"]["mode"], "drop");
    assert!(r["slivers"]["found"].as_u64().unwrap() >= 100, "{}", r["slivers"]);
}

/// ESTRUCTURAL (Vectorworks frame): tower floors were not slabs (P74..P79 four storeys high),
/// thin strips from the building's cuts, basement columns cleaned away, loose columns at the
/// bottom (ground slab), hollow braces (interleaved element runs), columns and braces cut at
/// every floor with their tops left hanging under the slab above.
#[test]
fn estructural_floors() {
    let Some(r) = run("ESTRUCTURAL.stl", "ESTRUCTURAL.stl", json!({"scale": 100, "floors": 1, "printer": P1S})) else { return };
    assert_eq!(r["floors"]["slabs_mm"].as_array().unwrap().len(), 15, "{}", r["floors"]);
    for p in r["parts"].as_array().unwrap() {
        let w = p["size"][0].as_f64().unwrap().min(p["size"][1].as_f64().unwrap());
        assert!(w >= 20.0, "{} is a strip {w} mm wide", p["name"]);
    }
    assert_eq!(r["ground_slab"]["added"], true);
    assert!(r["clean"]["columns_kept"].as_u64().unwrap() >= 35, "{}", r["clean"]);
    assert!(r["cut_check"]["uncapped"].as_u64().unwrap() <= 6, "{}", r["cut_check"]);
    // floor cuts keep whole the columns and braces that end under the slab above (Tested
    // 2026-12-05: 540 elements cut before, 32 after; their tops hung under the next slab)
    assert!(r["elements_cut"].as_u64().unwrap() <= 60, "elements cut: {}", r["elements_cut"]);
}

/// The reference model at 1:100 on a P1S, margin 2, floor cut auto: the top level overlapped
/// the two below it (general rules), and the X cut went through the staircase (now along the
/// stair walls at 190 mm, pieces printed turned).
#[test]
fn reference_floors_1_to_100() {
    let Some(r) = run("reference.stl", "reference.stl", json!({"scale": 100, "floors": 1, "floor_cut": "auto", "margin": 2, "printer": P1S})) else { return };
    assert_eq!(r["cuts_mm"]["x"], json!([190.0]));
    // columns ending under the slab above stay whole (485 elements cut before, 94 after)
    assert!(r["elements_cut"].as_u64().unwrap() <= 150, "elements cut: {}", r["elements_cut"]);
}
