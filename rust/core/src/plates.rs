//! Plate optimisation: a print orientation per piece (fewest supports, stable on the
//! bed), plan turns that fit a level on the bed, and plate labels. Packing is in `pack`.
//!
//! Orientation rules (NOTES.md, "Plate optimisation"): the six poses that put one side of
//! the piece's box on the bed are tried. Support is the projected area of downward faces
//! steeper than the overhang limit (45 degrees from vertical, the usual FDM default) that
//! do not touch the bed. A pose needs some contact with the bed and must not be slender
//! (tall on a small base). Upright (as built) is kept unless another pose needs clearly
//! less support, since upright keeps floors level and walls with vertical layer lines.

pub use crate::Tri;

/// One of the six poses: which side of the piece faces down. All are proper rotations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pose {
    Upright,
    UpsideDown,
    XPlusDown,
    XMinusDown,
    YPlusDown,
    YMinusDown,
}

impl Pose {
    pub const ALL: [Pose; 6] = [Pose::Upright, Pose::UpsideDown, Pose::XPlusDown, Pose::XMinusDown, Pose::YPlusDown, Pose::YMinusDown];
    #[inline]
    pub fn apply(self, v: [f64; 3]) -> [f64; 3] {
        let [x, y, z] = v;
        match self {
            Pose::Upright => [x, y, z],
            Pose::UpsideDown => [x, -y, -z],  // 180 about X
            Pose::XPlusDown => [z, y, -x],    // +90 about Y: +X goes to -Z
            Pose::XMinusDown => [-z, y, x],   // -90 about Y
            Pose::YPlusDown => [x, z, -y],    // -90 about X: +Y goes to -Z
            Pose::YMinusDown => [x, -z, y],   // +90 about X
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Pose::Upright => "upright",
            Pose::UpsideDown => "upside down",
            Pose::XPlusDown => "on its +X side",
            Pose::XMinusDown => "on its -X side",
            Pose::YPlusDown => "on its +Y side",
            Pose::YMinusDown => "on its -Y side",
        }
    }
}

/// What a pose costs.
#[derive(Clone, Copy, Debug)]
pub struct PoseStats {
    pub pose: Pose,
    /// projected area (mm2) of overhangs that need support
    pub support: f64,
    /// projected area (mm2) of faces resting on the bed
    pub contact: f64,
    /// size on the bed after the pose (mm)
    pub size: [f64; 3],
}

/// Support and bed contact of the piece in a pose.
pub fn pose_stats(tris: &[Tri], pose: Pose, overhang_deg: f64) -> PoseStats {
    let pts = |t: &Tri| t.map(|v| pose.apply([v[0] as f64, v[1] as f64, v[2] as f64]));
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for t in tris {
        for p in pts(t) {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
    }
    // a face needs support when it points down by more than the overhang limit
    // (measured from vertical); within 0.2 mm of the bed it rests on the bed
    let lim = -(overhang_deg.to_radians()).sin();
    // touching elements (a slab on a wall, a tabletop on its legs) leave coincident faces
    // inside the solid: a flat downward face with a flat upward face at the same height
    // under its centre is internal and needs no support. Upward faces binned by height
    // (0.01 mm) and a 10 mm plan grid.
    let normal = |a: [f64; 3], b: [f64; 3], c: [f64; 3]| {
        let n = [
            (b[1] - a[1]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[1] - a[1]),
            (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]),
            (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]),
        ];
        (n, (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt())
    };
    let zk = |z: f64| (z * 100.0).round() as i64;
    let cell = |x: f64| (x / 10.0).floor() as i64;
    let mut ups: std::collections::HashMap<(i64, i64, i64), Vec<[[f64; 2]; 3]>> = Default::default();
    for t in tris {
        let [a, b, c] = pts(t);
        let (n, l) = normal(a, b, c);
        if l > 0.0 && n[2] / l > 0.99 {
            let tri = [[a[0], a[1]], [b[0], b[1]], [c[0], c[1]]];
            let (x0, x1) = (cell(a[0].min(b[0]).min(c[0])), cell(a[0].max(b[0]).max(c[0])));
            let (y0, y1) = (cell(a[1].min(b[1]).min(c[1])), cell(a[1].max(b[1]).max(c[1])));
            if (x1 - x0 + 1) * (y1 - y0 + 1) <= 4096 {
                for cx in x0..=x1 {
                    for cy in y0..=y1 {
                        ups.entry((zk(a[2]), cx, cy)).or_default().push(tri);
                    }
                }
            }
        }
    }
    let covered = |p: [f64; 2], z: f64| {
        let inside = |t: &[[f64; 2]; 3]| {
            let e = |a: [f64; 2], b: [f64; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
            let (d0, d1, d2) = (e(t[0], t[1]), e(t[1], t[2]), e(t[2], t[0]));
            (d0 >= 0.0 && d1 >= 0.0 && d2 >= 0.0) || (d0 <= 0.0 && d1 <= 0.0 && d2 <= 0.0)
        };
        (-1..=1).any(|dz| ups.get(&(zk(z) + dz, cell(p[0]), cell(p[1]))).is_some_and(|v| v.iter().any(inside)))
    };
    let (mut support, mut contact) = (0.0, 0.0);
    for t in tris {
        let [a, b, c] = pts(t);
        let n = [
            (b[1] - a[1]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[1] - a[1]),
            (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]),
            (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]),
        ];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l <= 0.0 || n[2] >= 0.0 {
            continue;
        }
        let proj = -n[2] / 2.0; // projected area on the bed
        let on_bed = a[2].max(b[2]).max(c[2]) - lo[2] < 0.2;
        if on_bed && n[2] / l < -0.99 {
            contact += proj;
        } else if n[2] / l < lim && !on_bed {
            let flat = n[2] / l < -0.99;
            if !(flat && covered([(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0], a[2])) {
                support += proj;
            }
        }
    }
    PoseStats { pose, support, contact, size: [0, 1, 2].map(|k| (hi[k] - lo[k]).max(0.0)) }
}

/// The print pose for a piece: the upright pose unless another pose that fits the bed,
/// rests on it and is not slender needs at least 20% and 25 mm2 less support.
/// Returns the chosen pose and the upright stats (for the report).
pub fn choose_pose(tris: &[Tri], bed: [f64; 3], overhang_deg: f64) -> (PoseStats, PoseStats) {
    let up = pose_stats(tris, Pose::Upright, overhang_deg);
    let fits = |s: [f64; 3]| s[2] <= bed[2] && ((s[0] <= bed[0] && s[1] <= bed[1]) || (s[1] <= bed[0] && s[0] <= bed[1]));
    let mut best = up;
    for pose in Pose::ALL.into_iter().skip(1) {
        let st = pose_stats(tris, pose, overhang_deg);
        let foot = st.size[0] * st.size[1];
        // stable: some real contact with the bed, and not much taller than its base is wide
        let stable = st.contact >= (0.02 * foot).max(20.0) && st.size[2] <= 4.0 * st.size[0].min(st.size[1]).max(1.0);
        if !fits(st.size) || !stable {
            continue;
        }
        let better = st.support < best.support - 1e-9 || (st.support <= best.support + 1e-9 && st.contact > best.contact);
        if better {
            best = st;
        }
    }
    if best.pose != Pose::Upright && !(best.support <= 0.8 * up.support && best.support <= up.support - 25.0) {
        best = up;
    }
    (best, up)
}

/// Piece triangles in a pose, moved so that its box starts at the origin.
pub fn posed(tris: &[Tri], pose: Pose) -> Vec<Tri> {
    let mut out: Vec<Tri> = tris.iter().map(|t| t.map(|v| pose.apply([v[0] as f64, v[1] as f64, v[2] as f64]).map(|x| x as f32))).collect();
    let mut lo = [f32::INFINITY; 3];
    for t in &out {
        for v in t {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k]);
            }
        }
    }
    for t in out.iter_mut() {
        for v in t.iter_mut() {
            for k in 0..3 {
                v[k] -= lo[k];
            }
        }
    }
    out
}

/// Plan turn (degrees, counterclockwise about Z) that lets a footprint fit a bed of
/// bx x by (either way round): 0 when it fits as it is, else the angle with the most room,
/// searched in 0.25 degree steps on the convex hull. None when it fits at no angle.
pub fn fit_angle(pts: &[[f64; 2]], bx: f64, by: f64) -> Option<f64> {
    let h = crate::orient::hull_2d(pts);
    if h.is_empty() {
        return Some(0.0);
    }
    let ratio = |deg: f64| {
        let (s, c) = deg.to_radians().sin_cos();
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for p in &h {
            let q = [p[0] * c - p[1] * s, p[0] * s + p[1] * c];
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        let (w, d) = (hi[0] - lo[0], hi[1] - lo[1]);
        (w / bx).max(d / by).min((w / by).max(d / bx))
    };
    if ratio(0.0) <= 1.0 {
        return Some(0.0);
    }
    let (r, a) = (1..720).map(|i| i as f64 * 0.25).map(|a| (ratio(a), a)).min_by(|x, y| x.0.partial_cmp(&y.0).unwrap()).unwrap();
    (r <= 1.0).then_some(a)
}

/// Triangles turned by `deg` counterclockwise about Z (plan only; floors stay level).
pub fn turned(tris: &[Tri], deg: f64) -> Vec<Tri> {
    let (s, c) = deg.to_radians().sin_cos();
    tris.iter().map(|t| t.map(|v| {
        let (x, y) = (v[0] as f64, v[1] as f64);
        [(x * c - y * s) as f32, (x * s + y * c) as f32, v[2]]
    })).collect()
}

/// Label font pixel (mm): two extrusion lines of a 0.4 mm nozzle.
pub const LABEL_PX: f64 = 0.8;
/// Label height (mm): one layer at the usual 0.2 mm first layer.
pub const LABEL_H: f64 = 0.2;
/// Strip kept in front of a labelled piece (mm): text 6.4 mm plus a gap to the piece.
pub const LABEL_STRIP: f64 = 8.0;

/// One-layer text in the 8x8 bitmap font (the one the images use), readable from the
/// front of the printer, min corner at the origin. Returns the triangles and the plan size.
/// Built pixel by pixel on a shared grid, so it is closed and every edge has two faces.
pub fn label_tris(text: &str) -> (Vec<Tri>, [f64; 2]) {
    text_tris(text, LABEL_PX, LABEL_H)
}

/// The text in the 8x8 bitmap font as pixels: (columns, rows, on), row 0 at the bottom.
pub fn text_bitmap(text: &str) -> (usize, usize, Vec<bool>) {
    use font8x8::UnicodeFonts;
    let chars: Vec<char> = text.chars().collect();
    let (gw, gh) = (8 * chars.len(), 8usize);
    let mut on = vec![false; gw * gh];
    for (k, ch) in chars.iter().enumerate() {
        let g = font8x8::BASIC_FONTS.get(*ch).or_else(|| font8x8::BASIC_FONTS.get('?')).unwrap();
        for (row, bits) in g.iter().enumerate() {
            for col in 0..8 {
                if bits & (1 << col) != 0 {
                    // row 0 is the top of the glyph: highest y on the bed
                    on[(gh - 1 - row) * gw + 8 * k + col] = true;
                }
            }
        }
    }
    (gw, gh, on)
}

/// Raised text in the 8x8 bitmap font: pixels of `px` mm, `h` mm high, min corner at the
/// origin, reading from above (+y up). Returns the triangles (closed) and the plan size.
pub fn text_tris(text: &str, px: f64, h: f64) -> (Vec<Tri>, [f64; 2]) {
    let (gw, gh, on) = text_bitmap(text);
    let filled = |x: i64, y: i64| x >= 0 && y >= 0 && (x as usize) < gw && (y as usize) < gh && on[y as usize * gw + x as usize];
    let p = |x: i64, y: i64, z: f64| [(x as f64 * px) as f32, (y as f64 * px) as f32, z as f32];
    let mut t: Vec<Tri> = vec![];
    let quad = |t: &mut Vec<Tri>, a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3]| {
        t.push([a, b, c]);
        t.push([a, c, d]);
    };
    for y in 0..gh as i64 {
        for x in 0..gw as i64 {
            if !filled(x, y) {
                continue;
            }
            quad(&mut t, p(x, y, h), p(x + 1, y, h), p(x + 1, y + 1, h), p(x, y + 1, h)); // top, +z
            quad(&mut t, p(x, y, 0.0), p(x, y + 1, 0.0), p(x + 1, y + 1, 0.0), p(x + 1, y, 0.0)); // bottom, -z
            if !filled(x, y - 1) {
                quad(&mut t, p(x, y, 0.0), p(x + 1, y, 0.0), p(x + 1, y, h), p(x, y, h)); // -y
            }
            if !filled(x, y + 1) {
                quad(&mut t, p(x + 1, y + 1, 0.0), p(x, y + 1, 0.0), p(x, y + 1, h), p(x + 1, y + 1, h)); // +y
            }
            if !filled(x - 1, y) {
                quad(&mut t, p(x, y + 1, 0.0), p(x, y, 0.0), p(x, y, h), p(x, y + 1, h)); // -x
            }
            if !filled(x + 1, y) {
                quad(&mut t, p(x + 1, y, 0.0), p(x + 1, y + 1, 0.0), p(x + 1, y + 1, h), p(x + 1, y, h)); // +x
            }
        }
    }
    (t, [gw as f64 * px, gh as f64 * px])
}

/// Where a label of plan size `ls` (mm) can lie inside a piece's own box without touching
/// the piece seen from above (1 mm clearance): (x, y, turned 90 deg) from the box's min
/// corner, as near the front (low y) as possible. `tris` are the piece in print position.
pub fn label_spot(tris: &[Tri], ls: [f64; 2]) -> Option<(f64, f64, bool)> {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for v in tris.iter().flatten() {
        for k in 0..2 {
            lo[k] = lo[k].min(v[k] as f64);
            hi[k] = hi[k].max(v[k] as f64);
        }
    }
    let c = 1.0; // grid cell, mm
    let (nx, ny) = (((hi[0] - lo[0]) / c).ceil() as usize + 1, ((hi[1] - lo[1]) / c).ceil() as usize + 1);
    if nx * ny > 4_000_000 {
        return None;
    }
    // cells the piece covers from above: every triangle's plan shadow, cell centres and corners
    let mut occ = vec![false; nx * ny];
    for t in tris {
        let p: Vec<[f64; 2]> = t.iter().map(|v| [(v[0] as f64 - lo[0]) / c, (v[1] as f64 - lo[1]) / c]).collect();
        let (x0, x1) = (p.iter().map(|q| q[0]).fold(f64::MAX, f64::min).floor().max(0.0) as usize, (p.iter().map(|q| q[0]).fold(f64::MIN, f64::max).ceil() as usize).min(nx - 1));
        let (y0, y1) = (p.iter().map(|q| q[1]).fold(f64::MAX, f64::min).floor().max(0.0) as usize, (p.iter().map(|q| q[1]).fold(f64::MIN, f64::max).ceil() as usize).min(ny - 1));
        let a2 = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
        for y in y0..=y1 {
            for x in x0..=x1 {
                if occ[y * nx + x] {
                    continue;
                }
                // a cell is covered when the triangle reaches it: its centre inside, or (for
                // thin shadows) the triangle's box overlapping a cell it barely spans
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let e = |a: [f64; 2], b: [f64; 2]| ((b[0] - a[0]) * (py - a[1]) - (b[1] - a[1]) * (px - a[0])) * a2.signum();
                let inside = a2.abs() > 1e-12 && e(p[0], p[1]) >= 0.0 && e(p[1], p[2]) >= 0.0 && e(p[2], p[0]) >= 0.0;
                let thin = (x1 - x0 <= 1) || (y1 - y0 <= 1);
                if inside || thin {
                    occ[y * nx + x] = true;
                }
            }
        }
    }
    // free-cell prefix sums; a label needs its cells plus a 1 mm ring free
    let mut ps = vec![0u32; (nx + 1) * (ny + 1)];
    for y in 0..ny {
        for x in 0..nx {
            ps[(y + 1) * (nx + 1) + x + 1] = occ[y * nx + x] as u32 + ps[y * (nx + 1) + x + 1] + ps[(y + 1) * (nx + 1) + x] - ps[y * (nx + 1) + x];
        }
    }
    let used = |x: usize, y: usize, w: usize, h: usize| ps[(y + h) * (nx + 1) + x + w] + ps[y * (nx + 1) + x] - ps[y * (nx + 1) + x + w] - ps[(y + h) * (nx + 1) + x];
    let mut best: Option<(usize, usize, bool)> = None;
    for turned in [false, true] {
        let (lw, lh) = if turned { (ls[1], ls[0]) } else { (ls[0], ls[1]) };
        let (w, h) = (((lw + 2.0) / c).ceil() as usize, ((lh + 2.0) / c).ceil() as usize);
        if w > nx || h > ny {
            continue;
        }
        'scan: for y in 0..=ny - h {
            for x in 0..=nx - w {
                if used(x, y, w, h) == 0 {
                    if best.is_none_or(|b| y < b.1) {
                        best = Some((x, y, turned));
                    }
                    break 'scan;
                }
            }
        }
    }
    // within the piece's box: the label (without its ring) from the min corner
    best.map(|(x, y, t)| {
        let (lw, lh) = if t { (ls[1], ls[0]) } else { (ls[0], ls[1]) };
        let fx = (x as f64 * c + 1.0).min((hi[0] - lo[0] - lw).max(0.0));
        let fy = (y as f64 * c + 1.0).min((hi[1] - lo[1] - lh).max(0.0));
        (fx, fy, t)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Closed box (12 triangles, outward) at `lo` with size `s`.
    fn boxm(lo: [f32; 3], s: [f32; 3]) -> Vec<Tri> {
        let v = |i: usize| [lo[0] + (i & 1) as f32 * s[0], lo[1] + ((i >> 1) & 1) as f32 * s[1], lo[2] + ((i >> 2) & 1) as f32 * s[2]];
        let q = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        q.iter().flat_map(|f| [[v(f[0]), v(f[1]), v(f[2])], [v(f[0]), v(f[2]), v(f[3])]]).collect()
    }

    #[test]
    fn long_footprint_fits_diagonally() {
        // a 270 x 40 bar does not fit 228 x 246 straight, but does on the diagonal
        let bar = [[0.0, 0.0], [270.0, 0.0], [270.0, 40.0], [0.0, 40.0]];
        let a = fit_angle(&bar, 228.0, 246.0).expect("fits turned");
        assert!(a > 0.0 && a < 180.0);
        let (s, c) = a.to_radians().sin_cos();
        let xs: Vec<f64> = bar.iter().map(|p| p[0] * c - p[1] * s).collect();
        let ys: Vec<f64> = bar.iter().map(|p| p[0] * s + p[1] * c).collect();
        let (w, d) = (xs.iter().cloned().fold(f64::MIN, f64::max) - xs.iter().cloned().fold(f64::MAX, f64::min), ys.iter().cloned().fold(f64::MIN, f64::max) - ys.iter().cloned().fold(f64::MAX, f64::min));
        assert!((w <= 228.0 && d <= 246.0) || (w <= 246.0 && d <= 228.0), "{w} x {d}");
        // a square that fits as it is is not turned; a 300 x 300 one fits at no angle
        assert_eq!(fit_angle(&[[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]], 228.0, 246.0), Some(0.0));
        assert_eq!(fit_angle(&[[0.0, 0.0], [300.0, 0.0], [300.0, 300.0], [0.0, 300.0]], 228.0, 246.0), None);
    }

    #[test]
    fn label_spot_found_in_an_l_but_not_in_a_block() {
        // an L of two 10 mm bars, 100 x 100 overall: lots of room in its inside corner
        let mut l = boxm([0.0, 0.0, 0.0], [100.0, 10.0, 20.0]);
        l.extend(boxm([0.0, 0.0, 0.0], [10.0, 100.0, 20.0]));
        let (x, y, _) = label_spot(&l, [19.2, 6.4]).expect("room in the corner");
        assert!(x >= 11.0 - 1e-9 && y >= 11.0 - 1e-9, "{x} {y}");
        // a solid block has none
        assert!(label_spot(&boxm([0.0, 0.0, 0.0], [100.0, 100.0, 20.0]), [19.2, 6.4]).is_none());
    }

    #[test]
    fn label_is_closed_and_one_layer() {
        let (t, size) = label_tris("P07");
        assert!((size[0] - 19.2).abs() < 1e-9 && (size[1] - 6.4).abs() < 1e-9);
        // every directed edge has its reverse (closed, consistently wound)
        let key = |p: [f32; 3]| p.map(|x| (x * 1000.0).round() as i64);
        let mut c: std::collections::HashMap<([i64; 3], [i64; 3]), i32> = Default::default();
        for tri in &t {
            for i in 0..3 {
                *c.entry((key(tri[i]), key(tri[(i + 1) % 3]))).or_default() += 1;
            }
        }
        for ((a, b), n) in &c {
            assert_eq!(c.get(&(*b, *a)).copied().unwrap_or(0), *n, "{a:?} {b:?}");
        }
        assert!(t.iter().flatten().all(|v| v[2] == 0.0 || (v[2] as f64 - LABEL_H).abs() < 1e-6));
        // positive volume: outward faces
        let vol: f64 = t.iter().map(|q| {
            let [a, b, c] = q.map(|v| v.map(|x| x as f64));
            (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])) / 6.0
        }).sum();
        assert!(vol > 0.0, "{vol}");
    }

    #[test]
    fn poses_are_rotations() {
        for p in Pose::ALL {
            // keeps lengths and handedness: e_x x e_y = e_z
            let (x, y, z) = (p.apply([1.0, 0.0, 0.0]), p.apply([0.0, 1.0, 0.0]), p.apply([0.0, 0.0, 1.0]));
            let c = [x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0]];
            assert_eq!(c, z, "{p:?}");
        }
    }

    #[test]
    fn table_prints_upside_down() {
        // a table: top 100 x 100 x 5 on four 10 x 10 legs 60 high. Upright, the top's
        // underside needs support; upside down it rests on its top and needs none.
        let mut t = boxm([0.0, 0.0, 60.0], [100.0, 100.0, 5.0]);
        for (x, y) in [(0.0, 0.0), (90.0, 0.0), (0.0, 90.0), (90.0, 90.0)] {
            t.extend(boxm([x, y, 0.0], [10.0, 10.0, 60.0]));
        }
        let (best, up) = choose_pose(&t, [250.0, 250.0, 250.0], 45.0);
        assert!(up.support > 9000.0, "{up:?}");
        assert_eq!(best.pose, Pose::UpsideDown, "{best:?}");
        assert!(best.support < 1.0);
    }

    #[test]
    fn plain_box_stays_upright() {
        let t = boxm([0.0, 0.0, 0.0], [40.0, 20.0, 30.0]);
        let (best, _) = choose_pose(&t, [250.0, 250.0, 250.0], 45.0);
        assert_eq!(best.pose, Pose::Upright);
    }

    #[test]
    fn slender_poses_are_refused() {
        // an L lying flat (long bar plus short upright tab) would stand on the tab's end
        // only in a slender pose; it stays upright
        let mut t = boxm([0.0, 0.0, 0.0], [200.0, 10.0, 10.0]);
        t.extend(boxm([0.0, 0.0, 10.0], [10.0, 10.0, 30.0]));
        let (best, _) = choose_pose(&t, [250.0, 250.0, 250.0], 45.0);
        assert!(best.size[2] <= 4.0 * best.size[0].min(best.size[1]), "{best:?}");
    }
}
