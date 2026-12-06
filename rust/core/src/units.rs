//! Export units and print scale from the model itself: storey height, plan area, a 1:N in
//! the file name.

use crate::mesh::{norm, Mesh};
use std::collections::HashMap;

pub(crate) fn median(v: &mut [f64]) -> f64 {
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
    // one floor's faces a little apart (finishes, a step) are one level: first within 0.5% of
    // the height, then any level closer to the one below than a third of the usual storey.
    // (A fixed 5% of the height merged the 4 m storeys of an 81 m tower in pairs: 8 m
    // storeys read as feet; Tested 2026-12-05.)
    let merge = |lv: &[f64], tol: f64| {
        let mut mg: Vec<f64> = vec![];
        for &v in lv {
            if mg.last().is_none_or(|&l| v - l > tol) {
                mg.push(v);
            }
        }
        mg
    };
    let mg = merge(&lv, 0.005 * ext[2].max(1e-9));
    if mg.len() < 3 {
        return None;
    }
    let mut d: Vec<f64> = mg.windows(2).map(|w| w[1] - w[0]).collect();
    let mg = merge(&mg, median(&mut d) / 3.0);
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
