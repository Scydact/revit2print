//! Split by floor where elements overlap at their joints, as Revit exports them: columns run
//! up into the floor slab, a brace runs into the beam under it. Pieces of adjacent levels
//! must not share volume (Tested regression, 2026-12-05: kept whole below the floor cut, an
//! element's top stayed inside the slab or beam that went to the piece above; ESTRUCTURAL by
//! floor, P43's braces inside P51's truss).

mod common;
use common::{assert_no_overlap, bar, cuboid, load, parts, stl_bytes, Mem, Tri};
use r2p_core::pipeline::{self, Opts};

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
    let bytes = stl_bytes(&frame());
    for shape in ["plane", "slabs"] {
        let m = load(&bytes);
        let mut o = Opts::from_json(&serde_json::json!({"scale": 50, "floors": 1, "floor_shape": shape})).unwrap();
        o.exploded = false;
        o.threemf = false;
        let mut mem = Mem::default();
        let rep = pipeline::run(m, "frame.stl", &o, &mut mem, &mut |_| {}).unwrap();
        assert_eq!(rep["floors"]["floor_cuts_mm"].as_array().unwrap().len(), 2, "{shape}: {}", rep["floors"]);
        assert_no_overlap(&parts(&mem, &rep), 0.2, 0.05, shape);
    }
}
