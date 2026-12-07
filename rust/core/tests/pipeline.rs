//! End-to-end run on the synthetic test house (tests/models, mm units).
//! Expected values match the first Python version (python/revit2print.py, in the `legacy` branch).

mod common;
use common::Mem;
use r2p_core::pipeline::{self, Opts};

#[test]
fn test_house_1_to_50_bambu() {
    let bytes = common::model("test_house_3storey_mm.stl");
    let mesh = common::load(&bytes);
    let o = Opts { scale: 50.0, keep_interior: false, ..Default::default() };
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
    for f in ["report.json", "clean_full.stl", "assembly.png", "exploded.png",
              "plates/plate_01.stl", "plates/plate_01.3mf", "plates/plate_02.3mf", "parts/P01_x0y0z0.stl"] {
        assert!(out.0.contains_key(f), "missing {f}");
    }
    // generic bed: no all-plates project
    assert!(!out.0.contains_key("all_plates_orca_bambu.3mf"));
}

#[test]
fn test_house_on_p1s() {
    let bytes = common::model("test_house_3storey_mm.stl");
    let mesh = common::load(&bytes);
    let o = Opts { scale: 50.0, printer: Some("Bambu Lab P1S".into()), ..Default::default() };
    let mut out = Mem::default();
    let rep = pipeline::run(mesh, "house.stl", &o, &mut out, &mut |_| {}).unwrap();
    assert_eq!(rep["printer"], "Bambu Lab P1S 0.4 nozzle");
    // cutter corner strip removed: 238 x 256 usable, 250 high
    assert_eq!(rep["bed_mm"], serde_json::json!([238, 256, 250]));
    assert_eq!(rep["pieces"], 2);
    assert!(out.0.contains_key("all_plates_orca_bambu.3mf"));
    // plate STL inside the usable area right of the excluded strip (x 18..256), the
    // pieces centred in it: equal space left and right
    let stl = &out.0["plates/plate_01.stl"];
    let n = u32::from_le_bytes(stl[80..84].try_into().unwrap()) as usize;
    let xs: Vec<f32> = (0..n).flat_map(|i| (0..3).map(move |v| 84 + 50 * i + 12 + 12 * v))
        .map(|o| f32::from_le_bytes(stl[o..o + 4].try_into().unwrap())).collect();
    let (minx, maxx) = xs.iter().fold((f32::INFINITY, f32::MIN), |a, &x| (a.0.min(x), a.1.max(x)));
    assert!(minx >= 20.49 && maxx <= 253.51 && ((minx - 18.0) - (256.0 - maxx)).abs() < 0.05, "{minx} {maxx}");
    // room to spare: no brim warning
    assert!(rep.get("edge_warning").is_none(), "{}", rep["edge_warning"]);
}

#[test]
fn test_house_split_by_floor() {
    let bytes = common::model("test_house_3storey_mm.stl");
    let load = || common::load(&bytes);
    // under each slab: 3 storeys + roof, the 2 hidden floor slabs kept
    let o = Opts { scale: 50.0, floors: 1, keep_interior: false, ..Default::default() };
    let rep = pipeline::run(load(), "house.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    assert_eq!(rep["clean"]["elements_out"], 19);
    // a hair (0.05 mm) under the slab undersides at 64, 124, 184 mm
    assert_eq!(rep["floors"]["floor_cuts_mm"], serde_json::json!([64.0, 124.0, 184.0]));
    assert_eq!(rep["cuts_mm"]["z"], serde_json::json!([63.95, 123.95, 183.95]));
    assert_eq!(rep["pieces"], 8);
    assert_eq!(rep["cut_check"]["open_pieces"], 0);
    // on slab tops: no cut on the roof
    let o = Opts { scale: 50.0, floors: 1, floor_cut: r2p_core::split::FloorCut::Top, ..Default::default() };
    let rep = pipeline::run(load(), "house.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    assert_eq!(rep["cuts_mm"]["z"], serde_json::json!([68.05, 128.05]));
    // every 2 storeys
    let o = Opts { scale: 50.0, floors: 2, dry_run: true, ..Default::default() };
    let rep = pipeline::run(load(), "house.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    assert_eq!(rep["cuts_mm"]["z"], serde_json::json!([123.95]));
}

#[test]
fn two_buildings_own_floors() {
    // two houses side by side, storeys of 3 m and 3.75 m, a plaza under both
    // (tests/make_two_buildings.py): each building is cut at its own floors only
    let bytes = common::model("test_two_buildings_mm.stl");
    let m = common::load(&bytes);
    let o = Opts { scale: 100.0, floors: 1, ..Default::default() };
    let rep = pipeline::run(m, "two.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    let b = rep["buildings"].as_array().expect("two buildings");
    assert_eq!(b.len(), 2, "{}", rep["buildings"]);
    let cuts = |i: usize| b[i]["floor_cuts_mm"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<f64>>();
    let near = |a: Vec<f64>, w: &[f64]| a.len() == w.len() && a.iter().zip(w).all(|(x, y)| (x - y).abs() < 0.2);
    assert!(near(cuts(0), &[33.0, 63.0, 93.0]), "{:?}", cuts(0));
    assert!(near(cuts(1), &[40.5, 78.0, 115.5]), "{:?}", cuts(1));
    // one piece per storey and building (the plaza split between the two ground floors);
    // nothing but the plaza cut
    assert_eq!(rep["pieces"], 8);
    assert!(rep["elements_cut"].as_u64().unwrap() <= 1, "{}", rep["elements_cut"]);
    // every piece is one storey of one building: 30 or 37.5 mm high (roofs, ground floors
    // with the plaza aside)
    for p in rep["parts"].as_array().unwrap() {
        let h = p["size"][2].as_f64().unwrap();
        assert!(h <= 41.0, "{} is {h} mm high", p["name"]);
    }
}

/// 1:1 is a valid scale: Check reports the piece count, Run refuses past the
/// piece limit with a message instead of cutting for minutes; bad scales error.
#[test]
fn full_size_scale() {
    let load = || {
        let bytes = common::model("test_house_3storey_mm.stl");
        common::load(&bytes)
    };
    let o = Opts { scale: 1.0, dry_run: true, ..Default::default() };
    let rep = pipeline::run(load(), "house.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    assert_eq!(rep["scale"], "1:1");
    assert!(rep["pieces"].as_u64().unwrap() > pipeline::MAX_PIECES as u64);
    assert!(rep["too_many_pieces"].is_string());
    let o = Opts { scale: 1.0, ..Default::default() };
    let e = pipeline::run(load(), "house.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap_err();
    assert!(e.contains("more than the limit"), "{e}");
    // 1:10 fits under the limit and runs
    let o = Opts { scale: 10.0, exploded: false, threemf: false, ..Default::default() };
    let rep = pipeline::run(load(), "house.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    assert!(rep["too_many_pieces"].is_null());
    for bad in [0.0, -5.0, f64::NAN] {
        let o = Opts { scale: bad, dry_run: true, ..Default::default() };
        assert!(pipeline::run(load(), "house.stl", &o, &mut Mem::default(), &mut |_| {}).is_err());
    }
}

/// A scale model (the test house at 1:100, in mm): scaled back to real size, so
/// the 1:100 file and the real export give the same floors and pieces.
#[test]
fn scale_model_file() {
    let bytes = common::model("test_house_3storey_mm.stl");
    let load = |k: f32| {
        let mut m = common::load(&bytes);
        m.scale(k);
        m
    };
    let real = Opts { scale: 50.0, floors: 1, dry_run: true, ..Default::default() };
    let want = pipeline::run(load(1.0), "house.stl", &real, &mut Mem::default(), &mut |_| {}).unwrap();
    // given scale; scale 0 = keep the file's own
    let o = Opts { scale: 0.0, from_scale: 100.0, floors: 1, dry_run: true, ..Default::default() };
    let rep = pipeline::run(load(0.01), "house.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    assert_eq!(rep["scale"], "1:100");
    assert_eq!(rep["from_scale"], 100);
    let sz: Vec<f64> = rep["model_size_mm"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    assert!((sz.iter().cloned().fold(0.0, f64::max) - 202.5).abs() < 0.5, "{sz:?}");
    // resized to 1:50: same as the real export at 1:50, floors included
    let o = Opts { scale: 50.0, from_scale: 100.0, ..real.clone() };
    let rep = pipeline::run(load(0.01), "house.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    assert_eq!(rep["pieces"], want["pieces"]);
    assert_eq!(rep["floors"]["floor_cuts_mm"], want["floors"]["floor_cuts_mm"]);
    assert_eq!(rep["clean"]["elements_out"], want["clean"]["elements_out"]);
    // auto: scale read from the file name; UIs keep it while the user has not set one
    let o = Opts { scale: 75.0, scale_from_file: true, floors: 1, dry_run: true, ..Default::default() };
    let rep = pipeline::run(load(0.01), "house_1-100.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    assert_eq!(rep["from_scale"], 100);
    assert_eq!(rep["scale"], "1:100");
    // at 1:250 the 3 m storeys are 12 mm, which also read as 12 ft: the name wins
    let o = Opts { scale: 0.0, scale_from_file: true, floors: 1, dry_run: true, ..Default::default() };
    let rep = pipeline::run(load(0.004), "house_1-250.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    assert_eq!(rep["from_scale"], 250, "{}", rep["units"]);
    // auto from the storey height (3 m storeys at 1:100 = 30 mm -> 3.5 m guess -> 1:125 nearest)
    let rep = pipeline::run(load(0.01), "house.stl", &Opts { scale: 0.0, dry_run: true, ..Default::default() }, &mut Mem::default(), &mut |_| {}).unwrap();
    assert!(rep["from_scale"].as_f64().is_some(), "{}", rep["units"]);
    // a real export with no scale is an error, not a guess
    assert!(pipeline::run(load(1.0), "house.stl", &Opts { scale: 0.0, dry_run: true, ..Default::default() }, &mut Mem::default(), &mut |_| {}).is_err());
}

#[test]
fn scale_from_name() {
    use r2p_core::units::scale_from_name;
    assert_eq!(scale_from_name("block_a_1-200.stl"), Some(200.0));
    assert_eq!(scale_from_name("model 1:75"), Some(75.0));
    assert_eq!(scale_from_name("tower_1_100_v2.stl"), Some(100.0));
    assert_eq!(scale_from_name("house.stl"), None);
    assert_eq!(scale_from_name("x11-200.stl"), None);
}

/// Auto plan rotation: the test house turned by any angle in plan is turned back to
/// its own axes, giving the same model size and pieces as the unrotated house.
#[test]
fn plan_rotation_undoes_a_turned_house() {
    let bytes = common::model("test_house_3storey_mm.stl");
    let load = |deg: f64| {
        let mut m = common::load(&bytes);
        let (s, c) = deg.to_radians().sin_cos();
        for p in m.p.iter_mut() {
            let (x, y) = (p[0] as f64, p[1] as f64);
            p[0] = (x * c - y * s) as f32;
            p[1] = (x * s + y * c) as f32;
        }
        m
    };
    let o = Opts { scale: 50.0, dry_run: true, ..Default::default() };
    let want = pipeline::run(load(0.0), "house.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    assert_eq!(want["plan_rotation"]["deg"], 0.0);
    let size = |r: &serde_json::Value| {
        let mut v: Vec<f64> = r["model_size_mm"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
        v[..2].sort_by(|a, b| a.partial_cmp(b).unwrap());
        v
    };
    for deg in [7.0, 17.0, 33.0, -25.0, 60.0] {
        let rep = pipeline::run(load(deg), "house.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
        let turned = rep["plan_rotation"]["deg"].as_f64().unwrap();
        let back = (deg + turned).rem_euclid(90.0);
        assert!(back < 0.05 || back > 89.95, "{deg}: turned {turned}");
        let (a, b) = (size(&rep), size(&want));
        assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 0.2), "{deg}: {a:?} vs {b:?}");
        assert_eq!(rep["pieces"], want["pieces"], "{deg}");
    }
    // off, and a given angle
    let off = pipeline::run(load(33.0), "house.stl", &Opts { plan_angle: Some(0.0), ..o.clone() }, &mut Mem::default(), &mut |_| {}).unwrap();
    assert_eq!(off["plan_rotation"]["source"], "off");
    assert!(size(&off)[1] > size(&want)[1] + 10.0);
    let given = pipeline::run(load(33.0), "house.stl", &Opts { plan_angle: Some(-33.0), ..o.clone() }, &mut Mem::default(), &mut |_| {}).unwrap();
    assert!(size(&given).iter().zip(&size(&want)).all(|(x, y)| (x - y).abs() < 0.2));
}

/// Plate optimisation on the test house: every plate stays inside the usable bed, and it
/// needs no more plates than the plain packer; with plate labels every piece is labelled.
#[test]
fn optimised_plates_fit_the_bed() {
    let bytes = common::model("test_house_3storey_mm.stl");
    let load = || common::load(&bytes);
    let base = Opts { scale: 25.0, floors: 1, exploded: false, threemf: false, ..Default::default() };
    let plain = pipeline::run(load(), "house.stl", &base, &mut Mem::default(), &mut |_| {}).unwrap();
    for (lay_down, plate_labels) in [(true, false), (false, false), (true, true)] {
        let mut out = Mem::default();
        let o = Opts { optimise_plates: true, lay_down, plate_labels, threemf: plate_labels, ..base.clone() };
        let rep = pipeline::run(load(), "house.stl", &o, &mut out, &mut |_| {}).unwrap();
        if plate_labels {
            // every piece gets its label: cuts leave room for the strip
            assert_eq!(rep["plate_labels"]["labelled"], rep["plate_labels"]["pieces"]);
        } else {
            assert!(rep["plates"].as_u64() <= plain["plates"].as_u64(), "{} vs {}", rep["plates"], plain["plates"]);
            assert_eq!(rep["parts"].as_array().unwrap().len(), plain["parts"].as_array().unwrap().len());
        }
        let bed = rep["bed_mm"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<_>>();
        for (name, data) in out.0.iter().filter(|(k, _)| k.starts_with("plates/") && k.ends_with(".stl")) {
            let n = u32::from_le_bytes(data[80..84].try_into().unwrap()) as usize;
            for i in 0..n {
                for k in 0..3 {
                    let o = 84 + 50 * i + 12 + 12 * k;
                    let p: Vec<f32> = (0..3).map(|j| f32::from_le_bytes(data[o + 4 * j..o + 4 * j + 4].try_into().unwrap())).collect();
                    assert!(p[0] >= -0.01 && p[0] as f64 <= bed[0] + 0.01 && p[1] >= -0.01 && p[1] as f64 <= bed[1] + 0.01 && p[2] >= -0.01 && p[2] as f64 <= bed[2] + 0.01, "{name}: {p:?}");
                }
            }
        }
    }
}

/// Floor mode, one piece per level: a long narrow block of four storeys (28 x 4 m, 1:100,
/// so 280 x 40 mm) fits the P1S only on the diagonal, so each level prints whole, turned
/// on the plate, and every plate stays inside the bed.
#[test]
fn whole_levels_turn_to_fit() {
    use r2p_core::Mesh;
    let mut m = Mesh { p: vec![], f: vec![] };
    let mut boxm = |lo: [f32; 3], s: [f32; 3]| {
        let n = m.p.len() as u32;
        for i in 0..8u32 {
            m.p.push([lo[0] + (i & 1) as f32 * s[0], lo[1] + ((i >> 1) & 1) as f32 * s[1], lo[2] + ((i >> 2) & 1) as f32 * s[2]]);
        }
        for q in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
            m.f.push([n + q[0], n + q[1], n + q[2]]);
            m.f.push([n + q[0], n + q[2], n + q[3]]);
        }
    };
    // slabs every 3 m (mm units), walls along both long sides between them
    for k in 0..4 {
        let z = k as f32 * 3000.0;
        boxm([0.0, 0.0, z], [28000.0, 4000.0, 200.0]);
        if k < 3 {
            boxm([0.0, 0.0, z + 200.0], [28000.0, 200.0, 2800.0]);
            boxm([0.0, 3800.0, z + 200.0], [28000.0, 200.0, 2800.0]);
        }
    }
    let o = Opts { scale: 100.0, floors: 1, keep_interior: true, printer: Some("Bambu Lab P1S".into()), exploded: false, threemf: false, ..Default::default() };
    let mut out = Mem::default();
    let rep = pipeline::run(m, "block.stl", &o, &mut out, &mut |_| {}).unwrap();
    let wl = rep["whole_levels"].as_array().expect("whole levels");
    assert_eq!(wl.len(), rep["floors"]["floor_cuts_mm"].as_array().unwrap().len() + 1, "{}", rep["floors"]);
    assert!(wl.iter().all(|w| w["turn_deg"].as_f64().unwrap() != 0.0), "{wl:?}");
    assert_eq!(rep["parts"].as_array().unwrap().len(), wl.len());
    assert_eq!(rep["cut_check"]["open_pieces"], 0);
    // P1S usable area: x 18..256, y 0..256, minus the 2.5 mm margin
    for (name, data) in out.0.iter().filter(|(k, _)| k.starts_with("plates/") && k.ends_with(".stl")) {
        let n = u32::from_le_bytes(data[80..84].try_into().unwrap()) as usize;
        for i in 0..n {
            for k in 0..3 {
                let at = 84 + 50 * i + 12 + 12 * k;
                let p: Vec<f32> = (0..2).map(|j| f32::from_le_bytes(data[at + 4 * j..at + 4 * j + 4].try_into().unwrap())).collect();
                assert!(p[0] >= 20.49 && p[0] <= 253.51 && p[1] >= 2.49 && p[1] <= 253.51, "{name}: {p:?}");
            }
        }
    }
}

/// The default 2.5 mm margin lets a piece that barely fits stay whole; then the report
/// warns that a normal brim may run off the bed. A 5 mm margin splits it instead.
#[test]
fn brim_warning_when_tight() {
    let bytes = common::model("test_house_3storey_mm.stl");
    let load = || common::load(&bytes);
    // 202.5 x 122.5 mm at 1:100 on a 208 x 128 bed
    let o = Opts { scale: 100.0, bed: [208.0, 128.0, 200.0], exploded: false, threemf: false, ..Default::default() };
    let rep = pipeline::run(load(), "house.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    assert_eq!(rep["pieces"], 1);
    let e = rep["edge_warning"]["min_edge_mm"].as_f64().expect("brim warning");
    assert_eq!(rep["warnings"][0]["code"], "brim", "{}", rep["warnings"]);
    assert!((2.5..3.0).contains(&e), "{e}");
    let rep = pipeline::run(load(), "house.stl", &Opts { margin: 5.0, ..o }, &mut Mem::default(), &mut |_| {}).unwrap();
    assert!(rep["pieces"].as_u64().unwrap() > 1);
    assert!(rep.get("edge_warning").is_none());
    assert_eq!(rep["warnings"], serde_json::json!([]));
}

/// A beam hanging under a slab, not touching the walls, ends up under the floor cut in
/// the storey below: dropped by default, or attached to the piece above, or kept.
#[test]
fn floating_slivers() {
    use r2p_core::sliver::SliverMode;
    use r2p_core::Mesh;
    let build = || {
        let mut m = Mesh { p: vec![], f: vec![] };
        let mut boxm = |lo: [f32; 3], s: [f32; 3]| {
            let n = m.p.len() as u32;
            for i in 0..8u32 {
                m.p.push([lo[0] + (i & 1) as f32 * s[0], lo[1] + ((i >> 1) & 1) as f32 * s[1], lo[2] + ((i >> 2) & 1) as f32 * s[2]]);
            }
            for q in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
                m.f.push([n + q[0], n + q[1], n + q[2]]);
                m.f.push([n + q[0], n + q[2], n + q[3]]);
            }
        };
        for k in 0..4 {
            let z = k as f32 * 3000.0;
            boxm([0.0, 0.0, z], [12000.0, 8000.0, 200.0]);
            if k < 3 {
                boxm([0.0, 0.0, z + 200.0], [12000.0, 200.0, 2800.0]);
                boxm([0.0, 7800.0, z + 200.0], [12000.0, 200.0, 2800.0]);
            }
        }
        // beam drop under the second slab, clear of the walls
        boxm([2000.0, 3000.0, 2600.0], [8000.0, 300.0, 400.0]);
        m
    };
    let run = |mode: SliverMode| {
        let o = Opts { scale: 100.0, floors: 1, keep_interior: true, slivers: mode, floor_cut: r2p_core::split::FloorCut::Under, exploded: false, threemf: false, ..Default::default() };
        pipeline::run(build(), "block.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap()
    };
    let size_z = |r: &serde_json::Value, i: usize| r["parts"][i]["size"][2].as_f64().unwrap();
    let keep = run(SliverMode::Keep);
    assert_eq!(keep["slivers"]["found"], 1, "{}", keep["floors"]);
    assert!(keep["warnings"].as_array().unwrap().iter().any(|w| w["code"] == "slivers"), "{}", keep["warnings"]);
    let att = run(SliverMode::Attach);
    assert_eq!(att["slivers"]["attached"], 1);
    // the piece above reaches 4 mm lower; the piece below is no taller than before
    // sizes in the report are rounded to 0.1 mm
    assert!((size_z(&att, 1) - size_z(&keep, 1) - 4.0).abs() < 0.15, "{} {}", att["parts"], keep["parts"]);
    let drop = run(SliverMode::Drop);
    assert_eq!(drop["slivers"]["dropped"], 1);
    assert_eq!(drop["parts"][1]["size"], keep["parts"][1]["size"]);
    // a bed 32 mm high: 30 mm storeys fit, the piece above with the beam would not: dropped
    let o = Opts { scale: 100.0, floors: 1, keep_interior: true, bed: [256.0, 256.0, 32.0], slivers: SliverMode::Attach, floor_cut: r2p_core::split::FloorCut::Under, exploded: false, threemf: false, ..Default::default() };
    let low = pipeline::run(build(), "block.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    assert_eq!(low["slivers"]["attached"], 0, "{}", low["slivers"]);
    assert_eq!(low["slivers"]["dropped"], 1);
    // flatten 0.5 m: the 0.4 m beam goes up into the slab, no sliver is left
    let o = Opts { scale: 100.0, floors: 1, keep_interior: true, flatten: 0.5, floor_cut: r2p_core::split::FloorCut::Under, exploded: false, threemf: false, ..Default::default() };
    let flat = pipeline::run(build(), "block.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    assert!(flat["flatten"]["vertices_moved"].as_u64().unwrap() >= 4, "{}", flat["flatten"]);
    assert!(flat["slivers"].is_null(), "{}", flat["slivers"]);
}

/// Floor cuts on a frame (slabs with beams under them, columns between): under the slab,
/// the beams stay with the storey below; under the beams (the default), each storey ends in
/// columns with nothing across their tops.
#[test]
fn floor_cut_under_the_beams() {
    use r2p_core::split::FloorCut;
    use r2p_core::Mesh;
    let build = || {
        let mut m = Mesh { p: vec![], f: vec![] };
        let mut boxm = |lo: [f32; 3], s: [f32; 3]| {
            let n = m.p.len() as u32;
            for i in 0..8u32 {
                m.p.push([lo[0] + (i & 1) as f32 * s[0], lo[1] + ((i >> 1) & 1) as f32 * s[1], lo[2] + ((i >> 2) & 1) as f32 * s[2]]);
            }
            for q in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
                m.f.push([n + q[0], n + q[1], n + q[2]]);
                m.f.push([n + q[0], n + q[2], n + q[3]]);
            }
        };
        // levels every 3 m (mm units): 200 slab, three 300 x 300 beams under it, columns
        for k in 0..4 {
            let z = k as f32 * 3000.0;
            boxm([0.0, 0.0, z], [12000.0, 8000.0, 200.0]);
            if k > 0 {
                for y in [0.0, 3850.0, 7700.0] {
                    boxm([0.0, y, z - 300.0], [12000.0, 300.0, 300.0]);
                }
            }
            if k < 3 {
                for (x, y) in [(0.0, 0.0), (11700.0, 0.0), (0.0, 7700.0), (11700.0, 7700.0)] {
                    boxm([x, y, z + 200.0], [300.0, 300.0, 2500.0]);
                }
            }
        }
        m
    };
    let cuts = |mode: FloorCut| {
        let o = Opts { scale: 100.0, floors: 1, keep_interior: true, floor_cut: mode, dry_run: true, ..Default::default() };
        let rep = pipeline::run(build(), "frame.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
        rep["floors"]["floor_cuts_mm"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect::<Vec<f64>>()
    };
    let near = |a: &[f64], b: &[f64]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.11);
    // slab undersides at 30, 60, 90 mm (1:100)
    let u = cuts(FloorCut::Under);
    assert!(near(&u, &[30.0, 60.0, 90.0]), "{u:?}");
    // beam bottoms 3 mm lower, cut a hair below them
    let b = cuts(FloorCut::Beams);
    assert!(near(&b, &[27.0, 57.0, 87.0]), "{b:?}");
    assert_eq!(Opts::default().floor_cut, FloorCut::Beams);
    // auto: a full slab over three beams is mostly slab underside, not a frame: under the slab
    let a = cuts(FloorCut::Auto);
    assert!(near(&a, &u), "{a:?}");
}

/// Auto floor cut on a frame: deep beams with only a strip of slab between them. The beam
/// bottoms outweigh the slab underside, so the cut goes under the beams.
#[test]
fn floor_cut_auto_finds_a_frame() {
    use r2p_core::split::FloorCut;
    use r2p_core::Mesh;
    let mut m = Mesh { p: vec![], f: vec![] };
    let mut boxm = |lo: [f32; 3], s: [f32; 3]| {
        let n = m.p.len() as u32;
        for i in 0..8u32 {
            m.p.push([lo[0] + (i & 1) as f32 * s[0], lo[1] + ((i >> 1) & 1) as f32 * s[1], lo[2] + ((i >> 2) & 1) as f32 * s[2]]);
        }
        for q in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
            m.f.push([n + q[0], n + q[1], n + q[2]]);
            m.f.push([n + q[0], n + q[2], n + q[3]]);
        }
    };
    for k in 0..4 {
        let z = k as f32 * 3000.0;
        // six 600 wide beams up to the slab top, 400 deeper than it, and a 2 m strip of
        // slab between two of them
        boxm([0.0, 3000.0, z], [12000.0, 2000.0, 200.0]);
        for i in 0..6 {
            boxm([0.0, i as f32 * 1480.0, z - 400.0], [12000.0, 600.0, 600.0]);
        }
        if k < 3 {
            for (x, y) in [(0.0, 0.0), (11700.0, 0.0), (0.0, 7400.0), (11700.0, 7400.0)] {
                boxm([x, y, z + 200.0], [300.0, 300.0, 2400.0]);
            }
        }
    }
    let o = Opts { scale: 100.0, floors: 1, keep_interior: true, dry_run: true, floor_cut: FloorCut::Auto, ..Default::default() };
    let rep = pipeline::run(m, "frame.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    let c: Vec<f64> = rep["floors"]["floor_cuts_mm"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    // the model starts at the ground beams' bottom: slab undersides at 34, 64, 94 mm (1:100),
    // beam bottoms 4 mm lower; cut just under them
    assert!(c.len() == 3 && c.iter().zip([30.0, 60.0, 90.0]).all(|(x, y)| (x - y).abs() < 0.11), "{c:?} {}", rep["floors"]);
    assert!(rep["floors"]["slabs_mm"][1]["beams_better"].as_bool().unwrap());
}

/// A building whose walls run along X and Y but which steps along a diagonal (blocks offset
/// in both directions): turned 45 degrees it is long and narrow, 4 pieces instead of 7 and
/// 2 plates instead of 4 (estimate; 2 instead of 3 in a full run), so auto plan rotation
/// turns it although its walls are already aligned.
#[test]
fn plan_rotation_turns_a_diagonal_staircase() {
    use r2p_core::Mesh;
    let mut m = Mesh { p: vec![], f: vec![] };
    let mut boxm = |lo: [f32; 3], s: [f32; 3]| {
        let n = m.p.len() as u32;
        for i in 0..8u32 {
            m.p.push([lo[0] + (i & 1) as f32 * s[0], lo[1] + ((i >> 1) & 1) as f32 * s[1], lo[2] + ((i >> 2) & 1) as f32 * s[2]]);
        }
        for q in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
            m.f.push([n + q[0], n + q[1], n + q[2]]);
            m.f.push([n + q[0], n + q[2], n + q[3]]);
        }
    };
    for i in 0..16 {
        let o = i as f32 * 4000.0;
        boxm([o, o, 0.0], [6000.0, 6000.0, 6000.0]);
    }
    let o = Opts { scale: 100.0, keep_interior: true, dry_run: true, ..Default::default() };
    let rep = pipeline::run(m, "steps.stl", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    let pr = &rep["plan_rotation"];
    // found by the footprint rectangle (the same angle as 45 degrees to the walls)
    assert_ne!(pr["chosen"], "walls", "{pr}");
    assert!((pr["deg"].as_f64().unwrap().abs() - 45.0).abs() < 0.5, "{pr}");
    assert!(pr["estimate_turned"]["pieces"].as_u64() < pr["estimate_as_exported"]["pieces"].as_u64(), "{pr}");
}

#[test]
fn scale_only_writes_the_whole_model_and_warns_when_too_big() {
    let bytes = common::model("test_house_3storey_mm.stl");
    let mesh = common::load(&bytes);
    let n_in = mesh.f.len();
    let o = Opts { scale: 50.0, scale_only: true, ..Default::default() };
    let mut out = Mem::default();
    let rep = pipeline::run(mesh, "house.stl", &o, &mut out, &mut |_| {}).unwrap();
    assert_eq!(rep["scale_only"], true);
    // nothing cleaned: every triangle (bar any the weld collapsed) is in scaled.stl
    let stl = &out.0["scaled.stl"];
    let n = u32::from_le_bytes(stl[80..84].try_into().unwrap()) as usize;
    assert_eq!(n, rep["triangles"].as_u64().unwrap() as usize);
    assert!(n + 10 >= n_in && n <= n_in, "{n} of {n_in}");
    // the house at 1:50 is longer than the bed: not split, a warning instead
    assert_eq!(rep["fits_bed"], false);
    assert_eq!(rep["warnings"][0]["code"], "too_big_for_bed");
    assert!(out.0.contains_key("report.json") && out.0.contains_key("preview.png"));
    assert!(!out.0.keys().any(|k| k.starts_with("parts/") || k.starts_with("plates/")));
}

#[test]
fn a_plate_3mf_reads_back_as_its_plate_stl() {
    let bytes = common::model("test_house_3storey_mm.stl");
    let mesh = common::load(&bytes);
    let o = Opts { scale: 50.0, keep_interior: false, exploded: false, ..Default::default() };
    let mut out = Mem::default();
    pipeline::run(mesh, "house.stl", &o, &mut out, &mut |_| {}).unwrap();
    let stl = &out.0["plates/plate_01.stl"];
    let n_stl = u32::from_le_bytes(stl[80..84].try_into().unwrap()) as usize;
    let (m, note) = pipeline::load_3mf(&out.0["plates/plate_01.3mf"]).unwrap();
    assert_eq!(m.f.len(), n_stl, "{note}");
    // read as a 3MF it is in mm, and it runs through the pipeline like an STL
    let o = Opts { scale: 1.0, scale_only: true, ..Default::default() };
    let rep = pipeline::run(m, "plate_01.3mf", &o, &mut Mem::default(), &mut |_| {}).unwrap();
    assert_eq!(rep["units"]["unit"], "mm");
    assert_eq!(rep["units"]["reason"], "a 3MF, in millimetres as its file says");
    assert_eq!(rep["fits_bed"], true);
}

#[test]
fn session_keeps_or_hands_over_files() {
    let bytes = common::model("test_house_3storey_mm.stl");
    let o = Opts { scale: 50.0, ..Default::default() };
    // the desktop app: files kept, clean_full.stl written
    let mut s = pipeline::Session::new(true);
    s.set_mesh(common::load(&bytes));
    let info = s.prepare("house.stl", "auto", 0.0, &mut |_| {}).unwrap();
    assert_eq!(info["elements"], 28);
    let mut lg = |_: &str| {};
    let rep = s.run("house.stl", &o, true, &mut pipeline::Hooks { log: &mut lg, cancelled: &|| false, on_file: None }).unwrap();
    assert!(s.model.is_some() && rep["parts"].as_array().unwrap().len() == 2);
    s.write_files(&mut pipeline::Hooks { log: &mut lg, cancelled: &|| false, on_file: None }).unwrap();
    for f in ["clean_full.stl", "parts/P01_x0y0z0.stl", "plates/plate_01.3mf", "report.json"] {
        assert!(s.find(f).is_some(), "missing {f}");
    }
    // the browser: every file taken as it is made, clean_full.stl left to the page
    let mut s = pipeline::Session::new(false);
    s.set_mesh(common::load(&bytes));
    s.prepare("house.stl", "auto", 0.0, &mut |_| {}).unwrap();
    let mut taken = vec![];
    let mut take = |p: &str, _: &[u8]| {
        taken.push(p.to_string());
        true
    };
    s.run("house.stl", &o, false, &mut pipeline::Hooks { log: &mut lg, cancelled: &|| false, on_file: Some(&mut take) }).unwrap();
    s.write_files(&mut pipeline::Hooks { log: &mut lg, cancelled: &|| false, on_file: Some(&mut take) }).unwrap();
    assert!(s.file_list().is_empty() && s.model.is_none());
    assert!(taken.iter().any(|p| p == "plates/plate_01.3mf") && !taken.iter().any(|p| p == "clean_full.stl"));
    // a stop asked for ends the run
    let mut s = pipeline::Session::new(true);
    s.set_mesh(common::load(&bytes));
    let e = s.run("house.stl", &o, false, &mut pipeline::Hooks { log: &mut lg, cancelled: &|| true, on_file: None }).unwrap_err();
    assert_eq!(e, pipeline::CANCELLED);
}

#[test]
fn tall_tower_in_metres_reads_as_metres() {
    // 20 storeys of 4 m (80 m, in metres), a 15 x 35 m slab on each and walls between: the
    // levels are 5% of the height apart, which once merged them in pairs into 8 m storeys,
    // read as feet (2.44 m), so the building came out a third of its size and its walls too
    // thin to print (Tested 2026-12-05 on an 80.95 m client export)
    let mut e = vec![];
    for k in 0..20 {
        let z = 4.0 * k as f64;
        e.push(common::cuboid([0.0, 0.0, z], [15.0, 35.0, z + 0.25]));
        e.push(common::cuboid([0.0, 0.0, z + 0.25], [0.2, 35.0, z + 4.0]));
        e.push(common::cuboid([14.8, 0.0, z + 0.25], [15.0, 35.0, z + 4.0]));
    }
    let m = common::load(&common::stl_bytes(&e));
    match r2p_core::guess_units(&m, "tower.stl") {
        r2p_core::Guess::Unit(u, why) => {
            assert_eq!(u, "m", "{why}");
            assert!(why.contains("floor-to-floor 4 m") && why.contains("20 levels"), "{why}");
        }
        g => panic!("{g:?}"),
    }
}

#[test]
fn piece_labels_inside_the_storeys() {
    let bytes = common::model("test_house_3storey_mm.stl");
    let run = |labels: &str| {
        let o = Opts { scale: 25.0, floors: 1, piece_labels: labels.into(), exploded: false, threemf: false, ..Default::default() };
        let mut out = Mem::default();
        let rep = pipeline::run(common::load(&bytes), "house.stl", &o, &mut out, &mut |_| {}).unwrap();
        (rep, out)
    };
    let (plain, plain_out) = run("off");
    let (rep, out) = run("inside");
    // the same pieces; labels on most (the roof pieces have no covered floor)
    assert_eq!(rep["parts"].as_array().unwrap().len(), plain["parts"].as_array().unwrap().len());
    assert!(plain.get("piece_labels").is_none());
    let pl = &rep["piece_labels"];
    let labels = pl["labels"].as_array().unwrap();
    assert!(labels.len() >= 20 && labels.iter().any(|l| l["on"] == "inside floor"), "{pl}");
    // never on a floor cut (the next storey rests there)
    let cuts: Vec<f64> = rep["floors"]["floor_cuts_mm"].as_array().unwrap().iter().map(|c| c.as_f64().unwrap()).collect();
    for l in labels.iter().filter(|l| l["on"] == "inside floor") {
        let z = l["at_mm"][2].as_f64().unwrap();
        assert!(cuts.iter().all(|c| (c - z).abs() > 0.1), "{} on the cut at {z}", l["piece"]);
    }
    // each labelled part: more triangles than without, and still closed (every edge walked
    // both ways, corners matched by position)
    for l in labels {
        let name = l["piece"].as_str().unwrap();
        let file = |m: &Mem| m.0.iter().find(|(k, _)| k.starts_with(&format!("parts/{name}_"))).map(|(_, d)| common::stl_tris(d)).unwrap();
        let (with, without) = (file(&out), file(&plain_out));
        assert!(with.len() > without.len(), "{name}");
        let key = |v: [f32; 3]| v.map(|x| (x as f64 * 1e4).round() as i64);
        let mut e: std::collections::HashMap<([i64; 3], [i64; 3]), i32> = Default::default();
        for t in &with {
            for k in 0..3 {
                let (a, b) = (key(t[k]), key(t[(k + 1) % 3]));
                if a < b { *e.entry((a, b)).or_insert(0) += 1 } else { *e.entry((b, a)).or_insert(0) -= 1 }
            }
        }
        assert!(e.values().all(|&n| n == 0), "{name} is not closed with its label");
    }
    // inside, else engraved underneath: every piece numbered, every part still closed
    let (rep, out) = run("inside_under");
    let pl = &rep["piece_labels"];
    assert_eq!(pl["labelled"], pl["pieces"], "{pl}");
    assert!(pl["labels"].as_array().unwrap().iter().any(|l| l["on"] == "engraved under"), "{pl}");
    for (k, d) in out.0.iter().filter(|(k, _)| k.starts_with("parts/")) {
        let key = |v: [f32; 3]| v.map(|x| x.to_bits());
        let mut e: std::collections::HashMap<([u32; 3], [u32; 3]), i32> = Default::default();
        for t in common::stl_tris(d) {
            for i in 0..3 {
                let (a, b) = (key(t[i]), key(t[(i + 1) % 3]));
                if a < b { *e.entry((a, b)).or_insert(0) += 1 } else { *e.entry((b, a)).or_insert(0) -= 1 }
            }
        }
        assert!(e.values().all(|&n| n == 0), "{k} is not closed");
    }
}

#[test]
fn min_feature_0_still_simplifies() {
    // min feature 0 keeps thin parts; Simplify once skipped itself then too, so a 30M triangle
    // export ran whole and the browser ran out of memory (Tested 2026-12-07 on a client export)
    let bytes = common::model("test_house_3storey_mm.stl");
    let run = |o: &Opts| {
        let mut out = Mem::default();
        pipeline::run(common::load(&bytes), "house.stl", o, &mut out, &mut |_| {}).unwrap()
    };
    let o = Opts { scale: 50.0, min_feature: 0.0, dry_run: true, ..Default::default() };
    let rep = run(&o);
    assert_eq!(rep["simplify"]["cell_mm"], 5.0, "{}", rep["simplify"]);
    let off = run(&Opts { simplify: false, ..o });
    assert!(off.get("simplify").is_none());
}
