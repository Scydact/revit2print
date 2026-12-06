//! Welded mesh, Revit element split, units, stairs, thin elements.

use crate::stl::Bounds;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

pub type V3 = [f32; 3];

#[inline]
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
#[inline]
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
pub fn norm(a: V3) -> f32 {
    dot(a, a).sqrt()
}
#[inline]
pub fn unit(a: V3) -> V3 {
    let n = norm(a).max(1e-30);
    [a[0] / n, a[1] / n, a[2] / n]
}

pub struct Mesh {
    pub p: Vec<V3>,
    pub f: Vec<[u32; 3]>,
}

impl Mesh {
    #[inline]
    pub fn tri(&self, i: usize) -> (V3, V3, V3) {
        let t = self.f[i];
        (self.p[t[0] as usize], self.p[t[1] as usize], self.p[t[2] as usize])
    }
    /// Unnormalised face normal (length = 2 * area).
    #[inline]
    pub fn ncross(&self, i: usize) -> V3 {
        let (a, b, c) = self.tri(i);
        cross(sub(b, a), sub(c, a))
    }
    pub fn scale(&mut self, s: f32) {
        for v in &mut self.p {
            for x in v.iter_mut() {
                *x *= s;
            }
        }
    }
    pub fn bounds(&self) -> (V3, V3) {
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for v in &self.p {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
        (lo, hi)
    }
}

#[derive(Default)]
struct Fx(u64);
impl Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!()
    }
    fn write_u64(&mut self, x: u64) {
        // splitmix finaliser: good spread for packed integer keys
        let mut z = x.wrapping_add(0x9E3779B97F4A7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        self.0 = z ^ (z >> 31);
    }
}

/// Pass 2: quantised weld, same keys as revit2print.py `weld()`.
pub struct Welder {
    lo: [f64; 3],
    qstep: f64,
    map: HashMap<u64, u32, BuildHasherDefault<Fx>>,
    pub mesh: Mesh,
}

impl Welder {
    pub fn new(b: &Bounds, n_tris: usize) -> Self {
        let lo = [b.lo[0] as f64, b.lo[1] as f64, b.lo[2] as f64];
        let ext = (0..3).map(|k| (b.hi[k] - b.lo[k]) as f64).fold(0.0, f64::max);
        let qstep = (ext / 1.5e6).max(1e-9);
        Welder {
            lo,
            qstep,
            map: HashMap::with_capacity_and_hasher(n_tris / 2 + 16, Default::default()),
            mesh: Mesh { p: Vec::with_capacity(n_tris / 2 + 16), f: Vec::with_capacity(n_tris) },
        }
    }

    #[inline]
    pub fn add(&mut self, t: &[f32; 9]) {
        let mut tri = [0u32; 3];
        for (v, out) in tri.iter_mut().enumerate() {
            let mut key = 0u64;
            for k in 0..3 {
                let q = ((t[3 * v + k] as f64 - self.lo[k]) / self.qstep).round_ties_even() as i64;
                key = (key << 21) | (q as u64 & 0x1F_FFFF);
            }
            let p = &mut self.mesh.p;
            *out = *self.map.entry(key).or_insert_with(|| {
                p.push([t[3 * v], t[3 * v + 1], t[3 * v + 2]]);
                (p.len() - 1) as u32
            });
        }
        self.mesh.f.push(tri);
    }

    pub fn finish(self) -> Mesh {
        let mut m = self.mesh;
        m.p.shrink_to_fit();
        m
    }
}

fn find(par: &mut [u32], mut x: u32) -> u32 {
    while par[x as usize] != x {
        let g = par[par[x as usize] as usize];
        par[x as usize] = g;
        x = g;
    }
    x
}

/// Revit elements: welded components, split again at file-order runs.
/// Elements are contiguous face ranges; returns starts with a final sentinel.
/// Runs of one component that are open on their own and close together are one element
/// (faces reordered to keep it contiguous): Vectorworks writes the first triangle of every
/// face of a body, then other bodies, then the second triangles (Tested: ESTRUCTURAL, its
/// truss braces were two open halves, cut without caps: hollow pieces). Revit elements are
/// open by edges (they share vertices, not edges), so their runs never close and stay apart.
pub fn split_elements(m: &mut Mesh) -> Vec<u32> {
    let mut par: Vec<u32> = (0..m.p.len() as u32).collect();
    for t in &m.f {
        for (a, b) in [(t[0], t[1]), (t[1], t[2])] {
            let (ra, rb) = (find(&mut par, a), find(&mut par, b));
            if ra != rb {
                let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
                par[hi as usize] = lo;
            }
        }
    }
    let mut starts = vec![0u32];
    let mut comp = vec![];
    let mut prev = u32::MAX;
    for (i, t) in m.f.iter().enumerate() {
        let c = find(&mut par, t[0]);
        if i == 0 {
            comp.push(c);
        } else if c != prev {
            starts.push(i as u32);
            comp.push(c);
        }
        prev = c;
    }
    starts.push(m.f.len() as u32);
    drop(par);
    merge_open_runs(m, starts, &comp)
}

type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;

#[inline]
fn edge_key(a: u32, b: u32) -> u64 {
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    ((lo as u64) << 32) | hi as u64
}

/// Edges used by exactly one face of `faces`.
fn open_edges(faces: &[[u32; 3]]) -> Vec<u64> {
    let mut n: FxMap<u64, u32> = FxMap::default();
    for t in faces {
        for k in 0..3 {
            *n.entry(edge_key(t[k], t[(k + 1) % 3])).or_default() += 1;
        }
    }
    n.into_iter().filter(|&(_, c)| c == 1).map(|(e, _)| e).collect()
}

/// See split_elements: joins runs of one component (`comp` per run) that are open and
/// share open edges, when the group they form is closed.
fn merge_open_runs(m: &mut Mesh, starts: Vec<u32>, comp: &[u32]) -> Vec<u32> {
    let nr = comp.len();
    let mut runs_of: FxMap<u64, Vec<usize>> = FxMap::default();
    for (r, &c) in comp.iter().enumerate() {
        runs_of.entry(c as u64).or_default().push(r);
    }
    let mut group: Vec<usize> = (0..nr).collect(); // run -> first run of its element
    let mut merged = false;
    for runs in runs_of.values().filter(|r| r.len() > 1) {
        let faces = |r: usize| &m.f[starts[r] as usize..starts[r + 1] as usize];
        // open edge -> runs open along it
        let mut by_edge: FxMap<u64, Vec<usize>> = FxMap::default();
        for &r in runs {
            for e in open_edges(faces(r)) {
                by_edge.entry(e).or_default().push(r);
            }
        }
        // union of runs that share an open edge (smallest run index is the root)
        let mut up: FxMap<u64, usize> = runs.iter().map(|&r| (r as u64, r)).collect();
        fn root(up: &mut FxMap<u64, usize>, mut r: usize) -> usize {
            while up[&(r as u64)] != r {
                r = up[&(r as u64)];
            }
            r
        }
        for rs in by_edge.values().filter(|rs| rs.len() > 1) {
            for w in rs.windows(2) {
                let (a, b) = (root(&mut up, w[0]), root(&mut up, w[1]));
                if a != b {
                    up.insert(a.max(b) as u64, a.min(b));
                }
            }
        }
        let mut members: FxMap<u64, Vec<usize>> = FxMap::default();
        for &r in runs {
            let g = root(&mut up, r);
            members.entry(g as u64).or_default().push(r);
        }
        for (g, rs) in members {
            if rs.len() < 2 {
                continue;
            }
            let all: Vec<[u32; 3]> = rs.iter().flat_map(|&r| faces(r).iter().copied()).collect();
            if open_edges(&all).is_empty() {
                for &r in &rs {
                    group[r] = g as usize;
                }
                merged = true;
            }
        }
    }
    if !merged {
        return starts;
    }
    // reorder: each element's runs together, elements in the order of their first run
    let mut members: Vec<Vec<usize>> = vec![vec![]; nr];
    for r in 0..nr {
        members[group[r]].push(r);
    }
    let mut f = Vec::with_capacity(m.f.len());
    let mut st = vec![0u32];
    for rs in members.iter().filter(|rs| !rs.is_empty()) {
        for &r in rs {
            f.extend_from_slice(&m.f[starts[r] as usize..starts[r + 1] as usize]);
        }
        st.push(f.len() as u32);
    }
    m.f = f;
    st
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        0.5 * (v[n / 2 - 1] + v[n / 2])
    }
}

/// Plan footprint: area of the union of all triangles projected on the XY plane,
/// in squared mesh units (raster of 256 cells on the long side). A slab level is
/// measured against this, not the bounding box, so two towers or an L-shaped plan
/// still count their floors.
pub fn plan_area(m: &Mesh) -> f64 {
    let (lo, hi) = m.bounds();
    let (w, d) = ((hi[0] - lo[0]) as f64, (hi[1] - lo[1]) as f64);
    if w <= 0.0 || d <= 0.0 {
        return 0.0;
    }
    let c = w.max(d) / 256.0;
    let (nx, ny) = (((w / c).ceil() as usize).max(1), ((d / c).ceil() as usize).max(1));
    let mut cell = vec![false; nx * ny];
    for t in &m.f {
        let p = t.map(|v| {
            let q = m.p[v as usize];
            [(q[0] - lo[0]) as f64 / c, (q[1] - lo[1]) as f64 / c]
        });
        let area2 = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
        if area2.abs() < 1e-12 {
            continue;
        }
        let x0 = p.iter().map(|q| q[0]).fold(f64::MAX, f64::min).floor().max(0.0) as usize;
        let x1 = (p.iter().map(|q| q[0]).fold(f64::MIN, f64::max).ceil() as usize).min(nx);
        let y0 = p.iter().map(|q| q[1]).fold(f64::MAX, f64::min).floor().max(0.0) as usize;
        let y1 = (p.iter().map(|q| q[1]).fold(f64::MIN, f64::max).ceil() as usize).min(ny);
        for iy in y0..y1 {
            for ix in x0..x1 {
                let (x, y) = (ix as f64 + 0.5, iy as f64 + 0.5);
                let e = |a: [f64; 2], b: [f64; 2]| ((b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])) * area2.signum();
                if e(p[0], p[1]) >= 0.0 && e(p[1], p[2]) >= 0.0 && e(p[2], p[0]) >= 0.0 {
                    cell[iy * nx + ix] = true;
                }
            }
        }
    }
    cell.iter().filter(|&&x| x).count() as f64 * c * c
}

/// Floor-to-floor spacing (file units) and level count: levels are big horizontal
/// surfaces (at least 15% of the plan footprint) more than 5% of the height apart.
pub fn floor_step(m: &Mesh) -> Option<(f64, usize)> {
    let (lo, hi) = m.bounds();
    let ext: Vec<f64> = (0..3).map(|k| (hi[k] - lo[k]) as f64).collect();
    let step = if ext[2] > 0.0 { ext[2] / 2000.0 } else { 1.0 };
    let mut area: HashMap<i64, f64> = HashMap::new();
    for i in 0..m.f.len() {
        let n = m.ncross(i);
        let a2 = norm(n);
        if n[2] / a2.max(1e-30) > 0.99 {
            let z = m.p[m.f[i][0] as usize][2] as f64;
            *area.entry((z / step).round_ties_even() as i64).or_default() += a2 as f64 / 2.0;
        }
    }
    let foot = plan_area(m);
    let mut lv: Vec<f64> = area.iter().filter(|(_, &a)| a > 0.15 * foot).map(|(&b, _)| b as f64 * step).collect();
    lv.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut mg: Vec<f64> = vec![];
    for v in lv {
        if mg.is_empty() || v - mg[mg.len() - 1] > 0.05 * ext[2].max(1e-9) {
            mg.push(v);
        }
    }
    if mg.len() < 3 {
        return None;
    }
    let mut d: Vec<f64> = mg.windows(2).map(|w| w[1] - w[0]).collect();
    Some((median(&mut d), mg.len()))
}

/// Storey height assumed when guessing the scale of a file already at print size.
pub const STOREY_M: f64 = 3.5;
/// Scales a guess from the storey height is rounded to.
pub const STD_SCALES: [f64; 19] = [20., 25., 50., 75., 100., 125., 150., 200., 250., 300., 400., 500., 750., 1000., 1250., 1500., 2000., 2500., 3000.];

/// "..._1-200.stl", "tower 1_75", "model 1:100" -> 200, 75, 100.
pub fn scale_from_name(name: &str) -> Option<f64> {
    let b = name.as_bytes();
    let mut found = None;
    for i in 0..b.len().saturating_sub(2) {
        if b[i] == b'1' && matches!(b[i + 1], b'-' | b'_' | b':') && (i == 0 || !b[i - 1].is_ascii_digit()) {
            let digits: String = name[i + 2..].chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = digits.parse::<f64>() {
                if (5.0..=5000.0).contains(&n) {
                    found = Some(n);
                }
            }
        }
    }
    found
}

/// What the export units look like: a Revit export in some unit, or a model
/// already scaled to print size (mm) at 1:N.
#[derive(Clone, Debug)]
pub enum Guess {
    Unit(&'static str, String),
    Prescaled(f64, String),
}

/// Floor-to-floor height from big horizontal surfaces -> unit guess; when no unit
/// gives a storey of 2.4 to 6 m but millimetre storeys fit a scale model, the file
/// is already at print size: its scale comes from the file name, else from the
/// storey height (3.5 m storeys, rounded to a standard scale).
pub fn guess_units(m: &Mesh, name: &str) -> Guess {
    let (lo, hi) = m.bounds();
    let ext: Vec<f64> = (0..3).map(|k| (hi[k] - lo[k]) as f64).collect();
    let big = ext.iter().cloned().fold(0.0, f64::max);
    let from_name = scale_from_name(name);
    let fl = floor_step(m);
    if let Some((s, n)) = fl {
        // a 1:N in the name that gives mm storeys of a sensible height wins over a unit
        // that happens to fit too (16 mm storeys are 4 m at 1:250, but also 16 ft)
        if let Some(k) = from_name.filter(|&k| big <= 1500.0 && (2.0..=7.0).contains(&(s * 0.001 * k))) {
            return Guess::Prescaled(k, format!("floor-to-floor {} mm over {n} levels: a model already at print size, \
                1:{} from the file name ({:.2} m storeys)", crate::fmt_g(s, 3), crate::fmt_g(k, 4), s * 0.001 * k));
        }
        for (u, f) in crate::UNITS {
            if (2.4..=6.0).contains(&(s * f)) {
                return Guess::Unit(u, format!("floor-to-floor {} {} = {:.2} m over {} levels", crate::fmt_g(s, 3), u, s * f, n));
            }
        }
        if (2.0..=120.0).contains(&s) && big <= 1500.0 {
            let storey_m = |k: f64| s * 0.001 * k;
            let (k, how) = match from_name {
                Some(k) if (2.0..=7.0).contains(&storey_m(k)) => (k, "the file name".to_string()),
                _ => {
                    let raw = STOREY_M / (s * 0.001);
                    let k = STD_SCALES.iter().cloned().min_by(|a, b| (a / raw).ln().abs().partial_cmp(&(b / raw).ln().abs()).unwrap()).unwrap();
                    (k, format!("{} m storeys{}", STOREY_M, if from_name.is_some() { "; the file name's scale gives no sensible storey" } else { "" }))
                }
            };
            return Guess::Prescaled(k, format!("floor-to-floor {} mm over {n} levels: a model already at print size, \
                1:{} from {how} ({:.2} m storeys)", crate::fmt_g(s, 3), crate::fmt_g(k, 4), storey_m(k)));
        }
    }
    if big > 1500.0 {
        return Guess::Unit("mm", format!("fallback from overall size {} (no clear floor levels)", crate::fmt_g(big, 4)));
    }
    // read as metres this would be a building over 100 m tall or 400 m long with no floor
    // levels: far more likely a model already scaled to print size, in mm
    if ext[2] > 100.0 || big > 400.0 {
        let (k, how) = from_name.map_or((100.0, "assumed, no floor levels or scale in the file name"), |k| (k, "the file name"));
        return Guess::Prescaled(k, format!("no floor levels, and read as metres it would be a {:.0} m tall building: \
            a model already at print size, 1:{} ({how})", ext[2], crate::fmt_g(k, 4)));
    }
    Guess::Unit("m", format!("fallback from overall size {} (no clear floor levels)", crate::fmt_g(big, 4)))
}

/// Unit guess only (a file already at print size reports mm).
pub fn detect_units(m: &Mesh) -> (&'static str, String) {
    match guess_units(m, "") {
        Guess::Unit(u, w) => (u, w),
        Guess::Prescaled(_, w) => ("mm", w),
    }
}

/// Stairs: 8+ evenly spaced horizontal levels over 1.5 m (mesh in metres).
pub fn find_stairs(m: &Mesh, starts: &[u32]) -> Vec<u32> {
    let mut out = vec![];
    let mut zl: Vec<i64> = vec![];
    for e in 0..starts.len() - 1 {
        zl.clear();
        for i in starts[e] as usize..starts[e + 1] as usize {
            let n = m.ncross(i);
            let a2 = norm(n);
            if a2 / 2.0 > 1e-6 && n[2] / a2 > 0.99 {
                zl.push((m.p[m.f[i][0] as usize][2] as f64 * 100.0).round_ties_even() as i64);
            }
        }
        zl.sort_unstable();
        zl.dedup();
        if zl.len() < 10 || (zl[zl.len() - 1] - zl[0]) as f64 / 100.0 < 1.5 {
            continue;
        }
        let mut lv = vec![zl[0] as f64 / 100.0];
        for &v in &zl[1..] {
            let v = v as f64 / 100.0;
            if v - lv[lv.len() - 1] > 0.05 {
                lv.push(v);
            }
        }
        if lv.len() >= 8 {
            let mut r: Vec<f64> = lv.windows(2).map(|w| w[1] - w[0]).collect();
            if median(&mut r) < 0.25 {
                out.push(e as u32);
            }
        }
    }
    out
}

/// Elements whose smallest bbox side is under `min_feature` mm at 1:scale.
pub fn thin_elements(m: &Mesh, starts: &[u32], scale: f64, min_feature: f64) -> Vec<bool> {
    element_thickness(m, starts).iter().map(|&t| t * 1000.0 / scale < min_feature).collect()
}

/// Each element's thinnest dimension (model units): its height, or its plan thickness from
/// its own minimum-area rectangle, so a pane or railing counts as thin at any angle in plan
/// (Z is never tilted).
pub fn element_thickness(m: &Mesh, starts: &[u32]) -> Vec<f64> {
    use rayon::prelude::*;
    (0..starts.len() - 1)
        .into_par_iter()
        .map(|e| {
            let (mut zlo, mut zhi) = (f32::INFINITY, f32::NEG_INFINITY);
            let mut xy: Vec<[f64; 2]> = vec![];
            for t in &m.f[starts[e] as usize..starts[e + 1] as usize] {
                for &v in t {
                    let p = m.p[v as usize];
                    zlo = zlo.min(p[2]);
                    zhi = zhi.max(p[2]);
                    xy.push([p[0] as f64, p[1] as f64]);
                }
            }
            let r = crate::orient::min_area_rect(&xy);
            r.size[0].min(r.size[1]).min((zhi - zlo) as f64)
        })
        .collect()
}

/// Print-resolution simplification, element by element: an element's vertices are merged
/// on a grid of `cell` (vertex clustering, each cluster at the mean of its vertices), the
/// triangles that collapse are dropped, and coincident triangles facing opposite ways cancel
/// (a part thinner than a cell folds onto itself), so a closed element stays closed. Each
/// element has its own clusters: elements never fuse. An element smaller than a cell
/// collapses whole and is left out. Returns the mesh, its element starts and, per element,
/// the index it had.
pub fn simplify_elements(m: &Mesh, starts: &[u32], cell: f32) -> (Mesh, Vec<u32>, Vec<u32>) {
    use rayon::prelude::*;
    let inv = 1.0 / cell as f64;
    let parts: Vec<(Vec<V3>, Vec<[u32; 3]>)> = (0..starts.len() - 1)
        .into_par_iter()
        .with_min_len(16)
        .map(|e| {
            let faces = &m.f[starts[e] as usize..starts[e + 1] as usize];
            // cells counted from the element's own corner, 21 bits an axis in one key
            let mut lo = [f64::INFINITY; 3];
            for t in faces {
                for &v in t {
                    for k in 0..3 {
                        lo[k] = lo[k].min(m.p[v as usize][k] as f64);
                    }
                }
            }
            let mut cluster: FxMap<u64, u32> = FxMap::default();
            let mut of_vertex: FxMap<u64, u32> = FxMap::default();
            let mut sum: Vec<[f64; 4]> = vec![];
            let mut tris: Vec<[u32; 3]> = Vec::with_capacity(faces.len() / 2);
            for t in faces {
                let q = t.map(|v| {
                    *of_vertex.entry(v as u64).or_insert_with(|| {
                        let p = m.p[v as usize];
                        let c: [u64; 3] = std::array::from_fn(|k| (((p[k] as f64 - lo[k]) * inv) as u64).min((1 << 21) - 1));
                        let key = c[0] | c[1] << 21 | c[2] << 42;
                        let n = sum.len() as u32;
                        let c = *cluster.entry(key).or_insert(n);
                        if c == n {
                            sum.push([0.0; 4]);
                        }
                        let s = &mut sum[c as usize];
                        for k in 0..3 {
                            s[k] += p[k] as f64;
                        }
                        s[3] += 1.0;
                        c
                    })
                });
                if q[0] != q[1] && q[1] != q[2] && q[0] != q[2] {
                    tris.push(q);
                }
            }
            // the same three clusters: +1 one way round, -1 the other; what is left over stays
            // (as many copies as are left, so every edge stays walked both ways equally)
            let canon = |q: [u32; 3]| {
                let r = if q[0] < q[1] && q[0] < q[2] { q } else if q[1] < q[2] { [q[1], q[2], q[0]] } else { [q[2], q[0], q[1]] };
                if r[1] < r[2] { ([r[0], r[1], r[2]], 1) } else { ([r[0], r[2], r[1]], -1) }
            };
            let mut net: HashMap<[u32; 3], i32> = HashMap::with_capacity(tris.len());
            for &q in &tris {
                let (k, s) = canon(q);
                *net.entry(k).or_insert(0) += s;
            }
            let mut f = Vec::with_capacity(net.len());
            for &q in &tris {
                let (k, s) = canon(q);
                if let Some(n) = net.get_mut(&k) {
                    if *n != 0 && n.signum() == s {
                        f.push(q);
                        *n -= s;
                    }
                }
            }
            // the clusters used, renumbered
            let mut used = vec![u32::MAX; sum.len()];
            let mut p: Vec<V3> = vec![];
            for t in f.iter_mut() {
                for v in t.iter_mut() {
                    if used[*v as usize] == u32::MAX {
                        let s = sum[*v as usize];
                        p.push([(s[0] / s[3]) as f32, (s[1] / s[3]) as f32, (s[2] / s[3]) as f32]);
                        used[*v as usize] = (p.len() - 1) as u32;
                    }
                    *v = used[*v as usize];
                }
            }
            (p, f)
        })
        .collect();
    let (nv, nf) = parts.iter().fold((0, 0), |(a, b), (p, f)| (a + p.len(), b + f.len()));
    let mut out = Mesh { p: Vec::with_capacity(nv), f: Vec::with_capacity(nf) };
    let (mut st, mut was) = (vec![0u32], vec![]);
    for (e, (p, f)) in parts.into_iter().enumerate() {
        if f.is_empty() {
            continue;
        }
        let o = out.p.len() as u32;
        out.p.extend(p);
        out.f.extend(f.iter().map(|t| t.map(|v| v + o)));
        st.push(out.f.len() as u32);
        was.push(e as u32);
    }
    (out, st, was)
}

/// Triangles the 3D view is sent at most (larger meshes go through `display_mesh`): millions
/// more freeze the page while it builds the view (Tested: Scale only of the reference model).
pub const VIEW_MAX_TRIS: usize = 2_000_000;

/// A mesh for display only, with at most about `max_tris` triangles: vertices snapped to a
/// grid (vertex clustering) when there are more, triangles that collapse dropped. Returns
/// (xyz per vertex, three indices per triangle). Tested: the reference model, 12.4M
/// triangles, becomes about 2M with its walls and floors still readable.
pub fn display_mesh(m: &Mesh, max_tris: usize) -> (Vec<f32>, Vec<u32>) {
    if m.f.len() <= max_tris {
        return (m.p.iter().flatten().copied().collect(), m.f.iter().flatten().copied().collect());
    }
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for p in &m.p {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let diag = ((0..3).map(|k| ((hi[k] - lo[k]) as f64).powi(2)).sum::<f64>()).sqrt().max(1e-9);
    // from a cell that leaves about max_tris / 2 triangles on a model's surface, coarser
    // (1.5 x) until under the budget
    let mut cell = diag / (max_tris as f64).sqrt() * 2.0;
    loop {
        let key = |p: &V3| -> [i32; 3] { std::array::from_fn(|k| ((p[k] - lo[k]) as f64 / cell) as i32) };
        let mut id: std::collections::HashMap<[i32; 3], u32> = std::collections::HashMap::new();
        let mut sum: Vec<[f64; 4]> = vec![];
        let vmap: Vec<u32> = m.p.iter().map(|p| {
            let n = id.len() as u32;
            let i = *id.entry(key(p)).or_insert(n);
            if i as usize == sum.len() {
                sum.push([0.0; 4]);
            }
            let s = &mut sum[i as usize];
            for k in 0..3 {
                s[k] += p[k] as f64;
            }
            s[3] += 1.0;
            i
        }).collect();
        let mut seen = std::collections::HashSet::new();
        let mut f = vec![];
        for t in &m.f {
            let q = t.map(|v| vmap[v as usize]);
            if q[0] == q[1] || q[1] == q[2] || q[0] == q[2] {
                continue;
            }
            let mut s = q;
            s.sort_unstable();
            if seen.insert(s) {
                f.extend(q);
            }
        }
        if f.len() / 3 <= max_tris || cell > diag {
            let p = sum.iter().flat_map(|s| (0..3).map(|k| (s[k] / s[3]) as f32).collect::<Vec<_>>()).collect();
            return (p, f);
        }
        cell *= 1.5;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box from `lo` to `hi`, each face split into `n` x `n` quads (finely tessellated, as
    /// Revit exports curved or detailed parts), appended to `m`; returns its face range.
    fn fine_box(m: &mut Mesh, lo: V3, hi: V3, n: usize) -> std::ops::Range<u32> {
        let f0 = m.f.len() as u32;
        let mut id: HashMap<[i64; 3], u32> = HashMap::new();
        let mut at = |p: V3, m: &mut Mesh| *id.entry(p.map(|x| (x * 1e6) as i64)).or_insert_with(|| {
            m.p.push(p);
            (m.p.len() - 1) as u32
        });
        // each face: axis k fixed at lo or hi, the other two swept, wound outward
        for k in 0..3 {
            let (a, b) = ((k + 1) % 3, (k + 2) % 3);
            for side in [0, 1] {
                for i in 0..n {
                    for j in 0..n {
                        let q = |di: usize, dj: usize| {
                            let mut p = [0f32; 3];
                            p[k] = if side == 0 { lo[k] } else { hi[k] };
                            p[a] = lo[a] + (hi[a] - lo[a]) * (i + di) as f32 / n as f32;
                            p[b] = lo[b] + (hi[b] - lo[b]) * (j + dj) as f32 / n as f32;
                            p
                        };
                        let c = [q(0, 0), q(1, 0), q(1, 1), q(0, 1)].map(|p| at(p, m));
                        let (t1, t2) = ([c[0], c[1], c[2]], [c[0], c[2], c[3]]);
                        if side == 1 {
                            m.f.extend([t1, t2]);
                        } else {
                            m.f.extend([[t1[0], t1[2], t1[1]], [t2[0], t2[2], t2[1]]]);
                        }
                    }
                }
            }
        }
        f0..m.f.len() as u32
    }

    fn closed(f: &[[u32; 3]]) -> bool {
        let mut c: HashMap<(u32, u32), i32> = HashMap::new();
        for t in f {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *c.entry((a.min(b), a.max(b))).or_insert(0) += if a < b { 1 } else { -1 };
            }
        }
        c.values().all(|&n| n == 0)
    }

    #[test]
    fn simplify_keeps_elements_closed_and_apart() {
        let mut m = Mesh { p: vec![], f: vec![] };
        // two finely tessellated 1 m boxes 2 cm apart, and a 5 mm one
        let a = fine_box(&mut m, [0.0; 3], [1.0; 3], 20);
        let b = fine_box(&mut m, [1.02, 0.0, 0.0], [2.02, 1.0, 1.0], 20);
        let c = fine_box(&mut m, [3.0; 3], [3.005; 3], 4);
        let starts = vec![a.start, b.start, c.start, c.end];
        let (s, st, was) = simplify_elements(&m, &starts, 0.1);
        // the tiny one is gone; the two boxes stay two closed elements, far coarser
        assert_eq!(was, vec![0, 1]);
        assert_eq!(st.len(), 3);
        // (20 x 20 quads a face on a 0.1 m grid: 10 x 10 left)
        assert!(s.f.len() * 4 <= m.f.len(), "{} -> {}", m.f.len(), s.f.len());
        for e in 0..2 {
            let f = &s.f[st[e] as usize..st[e + 1] as usize];
            assert!(closed(f));
            // no vertex shared between the two (they were 2 cm apart, a fifth of a cell)
            let vs: std::collections::HashSet<u32> = f.iter().flatten().copied().collect();
            let other = &s.f[st[1 - e] as usize..st[2 - e] as usize];
            assert!(other.iter().flatten().all(|v| !vs.contains(v)));
        }
    }

    /// A unit box at x offset `x0`: 8 vertices from `base`, 12 triangles as 6 quads (a, b).
    fn box_quads(p: &mut Vec<V3>, x0: f32) -> Vec<([u32; 3], [u32; 3])> {
        let base = p.len() as u32;
        for k in 0..8 {
            p.push([x0 + (k & 1) as f32, ((k >> 1) & 1) as f32, ((k >> 2) & 1) as f32]);
        }
        let q = |a: u32, b: u32, c: u32, d: u32| ([base + a, base + b, base + c], [base + a, base + c, base + d]);
        vec![q(0, 2, 3, 1), q(4, 5, 7, 6), q(0, 1, 5, 4), q(2, 6, 7, 3), q(0, 4, 6, 2), q(1, 3, 7, 5)]
    }

    #[test]
    fn interleaved_halves_join_into_one_element() {
        // Vectorworks order: first triangles of box A, then box B whole, then the second
        // triangles of box A. A's halves are open alone and closed together.
        let mut p = vec![];
        let a = box_quads(&mut p, 0.0);
        let b = box_quads(&mut p, 5.0);
        let mut f: Vec<[u32; 3]> = a.iter().map(|q| q.0).collect();
        f.extend(b.iter().flat_map(|q| [q.0, q.1]));
        f.extend(a.iter().map(|q| q.1));
        let mut m = Mesh { p, f };
        let st = split_elements(&mut m);
        assert_eq!(st, vec![0, 12, 24]);
        assert!(open_edges(&m.f[0..12]).is_empty() && open_edges(&m.f[12..24]).is_empty());
    }

    #[test]
    fn open_runs_that_stay_open_stay_apart() {
        // two runs of one component that do not close together (Revit-like): kept as two
        let mut p = vec![];
        let a = box_quads(&mut p, 0.0);
        let f: Vec<[u32; 3]> = vec![a[0].0, a[1].0, a[0].1];
        let mut m = Mesh { p, f: f.clone() };
        // a[1].0 is not connected to a[0]: three runs, nothing closes
        let st = split_elements(&mut m);
        assert_eq!(st.len() - 1, 3);
        assert_eq!(m.f, f);
    }
}
