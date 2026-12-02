//! Cut planning (fewest elements crossed) and plate packing, ported 1:1
//! from revit2print.py `plan_cuts` / `pack_plates`.

/// Pieces needed along each axis for a model of `sz` on a bed `b`.
pub fn count(sz: [f64; 3], b: [f64; 3]) -> usize {
    (0..3).map(|k| (sz[k] / b[k] - 1e-9).ceil().max(1.0) as usize).product()
}

/// Choose k-1 cut positions in [0, L] (mm) so every piece <= B, crossing as
/// few elements as possible. lo/hi: element intervals, w: weights.
/// Returns (cuts, total cost).
pub fn plan_cuts(lo: &[f64], hi: &[f64], l: f64, b: f64, w: &[f64]) -> (Vec<f64>, f64) {
    let (step, tol) = (1.0, 0.05);
    let k = ((l / b - 1e-9).ceil() as i64).max(1) as usize;
    if k == 1 {
        return (vec![], 0.0);
    }
    // np.arange(0, L + step, step)
    let ng = ((l + step) / step).ceil() as usize;
    let g: Vec<f64> = (0..ng).map(|i| i as f64 * step).collect();
    let mut cost = vec![0f64; ng + 1];
    for e in 0..lo.len() {
        let a = g.partition_point(|&x| x <= lo[e] + tol); // searchsorted right
        let bb = g.partition_point(|&x| x < hi[e] - tol); // searchsorted left
        if bb > a {
            cost[a] += w[e];
            cost[bb] -= w[e];
        }
    }
    let mut acc = 0.0;
    for c in cost.iter_mut() {
        acc += *c;
        *c = acc;
    }
    let ww = (b / step) as usize;
    let minw = (10.0 / step) as usize;
    const INF: f64 = 1e18;
    let mut prev = vec![INF; ng];
    prev[0] = 0.0;
    let mut back: Vec<Vec<usize>> = vec![];
    for j in 0..k - 1 {
        let mut cur = vec![INF; ng];
        let mut arg = vec![0usize; ng];
        for i in 0..ng {
            let lo_i = i.saturating_sub(ww);
            if i < minw || i - minw < lo_i {
                continue;
            }
            let hi_i = i - minw;
            let (mut m, mut mv) = (lo_i, prev[lo_i]);
            for (t, &p) in prev.iter().enumerate().take(hi_i + 1).skip(lo_i) {
                if p < mv {
                    mv = p;
                    m = t;
                }
            }
            if mv < INF {
                cur[i] = mv + cost[i] + 1e-3 * (g[i] - (j + 1) as f64 * l / k as f64).abs() / b;
                arg[i] = m;
            }
        }
        back.push(arg);
        prev = cur;
    }
    let end = ng - 1;
    let c0 = end.saturating_sub(ww);
    let c1 = end.saturating_sub(minw);
    let mut i = c0;
    for t in c0..=c1.max(c0) {
        if prev[t] < prev[i] {
            i = t;
        }
    }
    let total = prev[i];
    let mut cuts = vec![g[i]];
    for j in (1..k - 1).rev() {
        i = back[j][i];
        cuts.push(g[i]);
    }
    cuts.sort_by(|a, b| a.partial_cmp(b).unwrap());
    (cuts, total)
}

/// One floor slab of the scaled model, in model mm: its top face and, when a
/// big downward face sits just below it, its underside.
#[derive(Clone, Copy, Debug)]
pub struct Slab {
    pub under: Option<f64>,
    pub top: f64,
}

/// Floor slabs from big horizontal faces, like the unit detection: a level is
/// a group of coplanar faces (within 5 cm real) whose area is at least 15% of
/// the plan footprint. Each upward level is a slab top; its underside is the
/// closest big downward level up to 1.2 m real below it. Units are those of
/// `pt`; `mpm` is units per real metre. `foot` is the plan footprint area.
pub fn find_slabs(pt: &dyn Fn(u32) -> [f64; 3], f: &[[u32; 3]], foot: f64, mpm: f64) -> Vec<Slab> {
    use std::collections::HashMap;
    let mut planes: [HashMap<i64, f64>; 2] = Default::default(); // 0 up, 1 down
    let q = 1e5 / mpm; // plane key: 0.01 mm real
    for t in f {
        let Some((dir, z, area)) = horizontal(pt, t) else { continue };
        *planes[dir].entry((z * q).round() as i64).or_default() += area;
    }
    let min_area = 0.15 * foot;
    let levels = |m: &HashMap<i64, f64>| -> Vec<f64> {
        let mut p: Vec<(f64, f64)> = m.iter().map(|(&k, &a)| (k as f64 / q, a)).collect();
        p.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        let mut out = vec![];
        let mut i = 0;
        while i < p.len() {
            // group planes closer than 5 cm real; the level is the biggest plane of the group
            let mut j = i + 1;
            while j < p.len() && p[j].0 - p[j - 1].0 < 0.05 * mpm {
                j += 1;
            }
            let area: f64 = p[i..j].iter().map(|x| x.1).sum();
            if area >= min_area {
                out.push(p[i..j].iter().fold(p[i], |m, x| if x.1 > m.1 { *x } else { m }).0);
            }
            i = j;
        }
        out
    };
    let (ups, downs) = (levels(&planes[0]), levels(&planes[1]));
    let mut prev_top = f64::NEG_INFINITY;
    ups.iter()
        .map(|&top| {
            let under = downs.iter().rev().find(|&&d| d < top && d > prev_top && top - d <= 1.2 * mpm).copied();
            prev_top = top;
            Slab { under, top }
        })
        .collect()
}

/// Horizontal triangle: (0 up / 1 down, z, area).
fn horizontal(pt: &dyn Fn(u32) -> [f64; 3], t: &[u32; 3]) -> Option<(usize, f64, f64)> {
    let [a, b, c] = t.map(pt);
    let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
    let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    let a2 = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if a2 <= 0.0 {
        return None;
    }
    let nz = n[2] / a2;
    let dir = if nz > 0.99 { 0 } else if nz < -0.99 { 1 } else { return None };
    Some((dir, (a[2] + b[2] + c[2]) / 3.0, a2 / 2.0))
}

/// Slab elements: those with at least 5% of the footprint as upward faces
/// within 5 cm real of a slab top. Kept in floor mode even when hidden from
/// outside, so each storey has its floor.
pub fn slab_elements(pt: &dyn Fn(u32) -> [f64; 3], f: &[[u32; 3]], starts: &[u32], slabs: &[Slab], foot: f64, mpm: f64) -> Vec<bool> {
    (0..starts.len() - 1)
        .map(|e| {
            let mut area = 0.0;
            for t in &f[starts[e] as usize..starts[e + 1] as usize] {
                if let Some((0, z, a)) = horizontal(pt, t) {
                    if slabs.iter().any(|s| (s.top - z).abs() < 0.05 * mpm) {
                        area += a;
                    }
                }
            }
            area >= 0.05 * foot
        })
        .collect()
}

/// Floor cut heights (model mm) for `every` storeys per piece. `under`: cut at
/// slab undersides, so each piece carries its floor slab and the storey below
/// stays open (lift-off model); otherwise cut at slab tops. Cuts less than
/// 0.5 m real above the base, or with no storey above them, are skipped.
/// Returns (cuts, notes for the log).
pub fn floor_cuts(slabs: &[Slab], height: f64, mpm: f64, every: usize, under: bool) -> (Vec<f64>, Vec<String>) {
    let mut notes = vec![];
    let mut all: Vec<f64> = vec![];
    for s in slabs {
        let z = if under {
            s.under.unwrap_or_else(|| {
                notes.push(format!("slab top at {:.1} mm has no underside found: cut at its top", s.top));
                s.top
            })
        } else {
            s.top
        };
        // above the ground slab; in top mode a cut needs a real storey above it (not just a parapet)
        let above = if under { 0.1 } else { 1.5 } * mpm;
        if z < 0.5 * mpm || height - z < above {
            continue;
        }
        if all.last().is_some_and(|&l| z - l < 1.0 * mpm) {
            continue; // split levels or double slabs: one cut per storey
        }
        all.push(z);
    }
    let every = every.max(1);
    let cuts = all.iter().enumerate().filter(|(i, _)| (i + 1) % every == 0).map(|(_, &z)| z).collect();
    (cuts, notes)
}

/// Placement of one piece on a plate.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub piece: usize,
    pub x: f64,
    pub y: f64,
    pub rot: bool,
}

/// Greedy shelf packing of piece footprints (w, d) onto beds of bx x by.
pub fn pack_plates(sizes: &[(f64, f64)], bx: f64, by: f64) -> Vec<Vec<Place>> {
    let gap = 5.0;
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    // stable sort by descending area, like Python sorted(key=-area)
    order.sort_by(|&a, &b| (sizes[b].0 * sizes[b].1).partial_cmp(&(sizes[a].0 * sizes[a].1)).unwrap());
    struct Plate {
        it: Vec<Place>,
        sh: Vec<[f64; 3]>, // y0, depth, used width
    }
    let mut plates: Vec<Plate> = vec![];
    for i in order {
        let (w, d) = sizes[i];
        let mut done = false;
        'plates: for pl in plates.iter_mut() {
            for (rot, (ww, dd)) in [(false, (w, d)), (true, (d, w))] {
                for sh in pl.sh.iter_mut() {
                    if sh[2] + ww <= bx && dd <= sh[1] {
                        pl.it.push(Place { piece: i, x: sh[2], y: sh[0], rot });
                        sh[2] += ww + gap;
                        done = true;
                        break;
                    }
                }
                if done {
                    break 'plates;
                }
                let last = pl.sh[pl.sh.len() - 1];
                let y0 = last[0] + last[1] + gap;
                if y0 + dd <= by && ww <= bx {
                    pl.sh.push([y0, dd, ww + gap]);
                    pl.it.push(Place { piece: i, x: 0.0, y: y0, rot });
                    done = true;
                    break 'plates;
                }
            }
        }
        if !done {
            let rot = !(w <= bx && d <= by);
            let (ww, dd) = if rot { (d, w) } else { (w, d) };
            plates.push(Plate { it: vec![Place { piece: i, x: 0.0, y: 0.0, rot }], sh: vec![[0.0, dd, ww + gap]] });
        }
    }
    plates.into_iter().map(|p| p.it).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cuts_avoid_elements() {
        // 600 mm long, bed 256: 3 pieces; a heavy element spans 240..260
        let (c, _) = plan_cuts(&[240.0, 0.0], &[260.0, 600.0], 600.0, 256.0, &[100.0, 0.0]);
        assert_eq!(c.len(), 2);
        assert!(c.iter().all(|&x| !(240.0..=260.0).contains(&x)), "{c:?}");
    }
    #[test]
    fn pack_two_small() {
        let p = pack_plates(&[(100.0, 100.0), (100.0, 100.0)], 246.0, 246.0);
        assert_eq!(p.len(), 1);
    }
}
