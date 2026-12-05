//! Small geometry tests.

/// True when triangle `t` meets the open box `lo`..`hi` (separating axis test: the 3 box
/// axes, the triangle normal and the 9 edge cross products; Akenine-Moller, "Fast 3D
/// Triangle-Box Overlap Testing", 2001).
pub fn tri_box(t: [[f64; 3]; 3], lo: [f64; 3], hi: [f64; 3]) -> bool {
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    let h = [(hi[0] - lo[0]) / 2.0, (hi[1] - lo[1]) / 2.0, (hi[2] - lo[2]) / 2.0];
    let v: [[f64; 3]; 3] = t.map(|p| [p[0] - c[0], p[1] - c[1], p[2] - c[2]]);
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    // separated along `ax` when the triangle's projection misses the box's
    let apart = |ax: [f64; 3]| {
        let p = v.map(|q| dot(q, ax));
        let r = h[0] * ax[0].abs() + h[1] * ax[1].abs() + h[2] * ax[2].abs();
        p[0].min(p[1]).min(p[2]) >= r || p[0].max(p[1]).max(p[2]) <= -r
    };
    let e = [sub(v[1], v[0]), sub(v[2], v[1]), sub(v[0], v[2])];
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    if axes.iter().any(|&a| apart(a)) {
        return false;
    }
    let n = cross(e[0], e[1]);
    if dot(n, n) > 0.0 && apart(n) {
        return false;
    }
    for a in axes {
        for ed in e {
            let ax = cross(a, ed);
            if dot(ax, ax) > 1e-24 && apart(ax) {
                return false;
            }
        }
    }
    true
}

/// How many closed solids made of the triangles `tris` contain `p`: faces above it, crossed
/// by a vertical ray, counted by the sign of their normal (an outward face +1, leaving a
/// solid; -1 entering), so overlapping solids still count. Over 0: inside.
pub fn winding(tris: impl Iterator<Item = [[f64; 3]; 3]>, p: [f64; 3]) -> i32 {
    let mut w = 0;
    for v in tris {
        let d = (v[1][0] - v[0][0]) * (v[2][1] - v[0][1]) - (v[2][0] - v[0][0]) * (v[1][1] - v[0][1]);
        if d.abs() < 1e-12 {
            continue;
        }
        let a = ((v[1][0] - p[0]) * (v[2][1] - p[1]) - (v[2][0] - p[0]) * (v[1][1] - p[1])) / d;
        let b = ((v[2][0] - p[0]) * (v[0][1] - p[1]) - (v[0][0] - p[0]) * (v[2][1] - p[1])) / d;
        let c = 1.0 - a - b;
        if a < 0.0 || b < 0.0 || c < 0.0 {
            continue;
        }
        if a * v[0][2] + b * v[1][2] + c * v[2][2] > p[2] {
            w += if d > 0.0 { 1 } else { -1 };
        }
    }
    w
}

/// Volume (mm3) inside both closed meshes `a` and `b`, sampled every `h` mm where their
/// bounding boxes overlap (`winding` per sample, so overlapping solids within one mesh are
/// fine): 0 for two pieces that only touch.
pub fn overlap_volume(a: &[[[f32; 3]; 3]], b: &[[[f32; 3]; 3]], h: f64) -> f64 {
    let bx = |t: &[[[f32; 3]; 3]]| {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for v in t.iter().flatten() {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k] as f64);
                hi[k] = hi[k].max(v[k] as f64);
            }
        }
        (lo, hi)
    };
    let ((la, ha), (lb, hb)) = (bx(a), bx(b));
    let lo: [f64; 3] = std::array::from_fn(|k| la[k].max(lb[k]));
    let hi: [f64; 3] = std::array::from_fn(|k| ha[k].min(hb[k]));
    if (0..3).any(|k| hi[k] - lo[k] < h) {
        return 0.0;
    }
    // the triangles that can be over a sample
    let near = |t: &[[[f32; 3]; 3]]| -> Vec<[[f64; 3]; 3]> {
        t.iter().map(|q| q.map(|v| v.map(|x| x as f64))).filter(|q| {
            (0..2).all(|k| q.iter().map(|v| v[k]).fold(f64::INFINITY, f64::min) <= hi[k] && q.iter().map(|v| v[k]).fold(f64::NEG_INFINITY, f64::max) >= lo[k])
                && q.iter().map(|v| v[2]).fold(f64::NEG_INFINITY, f64::max) >= lo[2]
        }).collect()
    };
    let (ta, tb) = (near(a), near(b));
    let mut n = 0usize;
    let mut x = lo[0] + h / 2.0;
    while x < hi[0] {
        let mut y = lo[1] + h / 2.0;
        while y < hi[1] {
            let mut z = lo[2] + h / 2.0;
            while z < hi[2] {
                if winding(ta.iter().copied(), [x, y, z]) > 0 && winding(tb.iter().copied(), [x, y, z]) > 0 {
                    n += 1;
                }
                z += h;
            }
            y += h;
        }
        x += h;
    }
    n as f64 * h * h * h
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn triangle_and_box() {
        let (lo, hi) = ([0.0; 3], [1.0; 3]);
        // through the middle
        assert!(tri_box([[-1.0, 0.5, -1.0], [2.0, 0.5, -1.0], [0.5, 0.5, 3.0]], lo, hi));
        // beside it, and touching a face only (the box is open)
        assert!(!tri_box([[2.0, 0.0, 0.0], [3.0, 0.0, 0.0], [2.0, 1.0, 0.0]], lo, hi));
        assert!(!tri_box([[1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [1.0, 0.0, 1.0]], lo, hi));
        // its plane misses the box corner although the bounding boxes overlap
        assert!(!tri_box([[1.4, 0.0, 0.5], [0.0, 1.4, 0.5], [1.4, 1.4, 0.5]].map(|p| [p[0] + 0.6, p[1] + 0.6, p[2]]), lo, hi));
        // a big triangle with the box inside its span
        assert!(tri_box([[-5.0, -5.0, 0.5], [5.0, -5.0, 0.5], [0.0, 5.0, 0.5]], lo, hi));
    }
    #[test]
    fn winding_counts_overlapping_solids() {
        // two unit cubes, the second shifted by half: outward faces
        let cube = |o: f64| -> Vec<[[f64; 3]; 3]> {
            let v = |x: f64, y: f64, z: f64| [x + o, y, z];
            let q = |a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]| [[a, b, c], [a, c, d]];
            [q(v(0., 0., 0.), v(0., 1., 0.), v(1., 1., 0.), v(1., 0., 0.)), q(v(0., 0., 1.), v(1., 0., 1.), v(1., 1., 1.), v(0., 1., 1.)),
             q(v(0., 0., 0.), v(1., 0., 0.), v(1., 0., 1.), v(0., 0., 1.)), q(v(0., 1., 0.), v(0., 1., 1.), v(1., 1., 1.), v(1., 1., 0.)),
             q(v(0., 0., 0.), v(0., 0., 1.), v(0., 1., 1.), v(0., 1., 0.)), q(v(1., 0., 0.), v(1., 1., 0.), v(1., 1., 1.), v(1., 0., 1.))].concat()
        };
        let both: Vec<_> = cube(0.0).into_iter().chain(cube(0.5)).collect();
        assert_eq!(winding(both.iter().copied(), [0.75, 0.5, 0.5]), 2);
        assert_eq!(winding(both.iter().copied(), [0.25, 0.5, 0.5]), 1);
        assert_eq!(winding(both.iter().copied(), [2.0, 0.5, 0.5]), 0);
    }
}
