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
/// big downward face sits just below it, its underside; `beams`: the bottom of the
/// deepest beams hanging under it (the lowest big downward face below the underside).
#[derive(Clone, Copy, Debug)]
pub struct Slab {
    /// underside: its lowest face (a slab underside is rarely exactly flat; a cut at its
    /// main height left a film of the slab on the storey below)
    pub under: Option<f64>,
    pub beams: Option<f64>,
    pub top: f64,
    /// with beams: the cut under the beams leaves less overhang than the cut under the
    /// slab (`find_slabs`), so auto mode uses it
    pub beams_better: bool,
}

impl Slab {
    /// The same slab with every height mapped by `f`.
    pub fn map(&self, f: impl Fn(f64) -> f64) -> Slab {
        Slab { under: self.under.map(&f), beams: self.beams.map(&f), top: f(self.top), beams_better: self.beams_better }
    }
}

/// Where floor cuts go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FloorCut {
    /// per slab, under the beams when that leaves less overhang (frames), else under the slab
    Auto,
    /// at slab undersides: beams under a slab stay with the storey below
    Under,
    /// under the beams below each slab (else its underside): a piece carries its floor
    /// with its beams; the storey below ends in columns, nothing across its top. For frame
    /// models; on masonry models lintels and window heads read as beams (Tested: more
    /// overhangs on the reference model). The default, at the user's request (2026-12-03)
    #[default]
    Beams,
    /// at slab tops: the slab is the ceiling of the storey below
    Top,
}

impl FloorCut {
    pub fn parse(s: &str) -> Result<FloorCut, String> {
        match s {
            "auto" => Ok(FloorCut::Auto),
            "beams" => Ok(FloorCut::Beams),
            "under" => Ok(FloorCut::Under),
            "top" => Ok(FloorCut::Top),
            _ => Err("floor_cut: auto, under, beams or top".into()),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            FloorCut::Auto => "auto",
            FloorCut::Beams => "beams",
            FloorCut::Under => "under",
            FloorCut::Top => "top",
        }
    }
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
    // levels: (main plane, lowest plane, highest plane, area) of each group
    let levels = |m: &HashMap<i64, f64>, min_area: f64| -> Vec<(f64, f64, f64, f64)> {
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
                // lowest and highest planes within 5 cm real of the main one (a group chains
                // planes 5 cm apart and can reach much further)
                let main = p[i..j].iter().fold(p[i], |m, x| if x.1 > m.1 { *x } else { m }).0;
                let near = p[i..j].iter().map(|x| x.0).filter(|z| (z - main).abs() <= 0.05 * mpm);
                let (lo, hi) = near.fold((main, main), |(l, h), z| (l.min(z), h.max(z)));
                out.push((main, lo, hi, area));
            }
            i = j;
        }
        out
    };
    // slab tops at their highest plane, undersides and beam bottoms at their lowest: cuts
    // just past them leave no film of the slab on the wrong piece
    // A slab covers at least 15% of the plan footprint, or (5% or more) half the plan box of what
    // stands on it: the floors of a tower over a wide podium (Tested: ESTRUCTURAL, tower floors
    // of 560 m2 over a 3,900 m2 podium were missed, so its upper storeys stayed in one piece).
    let stands_on = |z: f64| -> f64 {
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for t in f {
            let [a, b, c] = t.map(pt);
            let (z0, z1) = (a[2].min(b[2]).min(c[2]), a[2].max(b[2]).max(c[2]));
            if z0 > z + 0.05 * mpm && z1 <= z + 2.0 * mpm {
                for p in [a, b, c] {
                    for k in 0..2 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                }
            }
        }
        if lo[0].is_finite() { (hi[0] - lo[0]) * (hi[1] - lo[1]) } else { 0.0 }
    };
    // Smaller levels (5% of the footprint or more) that repeat at a storey height are floors
    // too: three or more in a row, equally spaced (within 5 cm real) 2.4 to 6 m real apart
    // (Tested: PROYECTO KYLIE, a tower with wide balconies: floors of 50 to 96 m2 every 3 m
    // under a 15% threshold of about 100 m2, so ten storeys stayed in three pieces).
    let cand = levels(&planes[0], 0.05 * foot);
    let mut storey = vec![false; cand.len()];
    for i in 0..cand.len().saturating_sub(2) {
        let gap = cand[i + 1].2 - cand[i].2;
        if gap < 2.4 * mpm || gap > 6.0 * mpm {
            continue;
        }
        let mut j = i + 1;
        while j + 1 < cand.len() && ((cand[j + 1].2 - cand[j].2) - gap).abs() <= 0.05 * mpm {
            j += 1;
        }
        if j - i >= 2 {
            storey[i..=j].iter_mut().for_each(|s| *s = true);
        }
    }
    let ups: Vec<(f64, f64)> = cand.into_iter().zip(storey)
        .filter(|(l, s)| *s || l.3 >= 0.15 * foot || l.3 >= 0.5 * stands_on(l.2))
        .map(|(l, _)| (l.2, l.3)).collect();
    // undersides: of a slab's own size (half its top or more), or big
    let downs: Vec<(f64, f64)> = levels(&planes[1], 0.05 * foot).iter().map(|l| (l.1, l.3)).collect();
    // beam bottoms: downward faces of a smaller total area (a grid of beams)
    let beam_levels: Vec<f64> = levels(&planes[1], 0.05 * foot).iter().map(|l| l.1).collect();
    let mut prev_top = f64::NEG_INFINITY;
    ups.iter()
        .map(|&(top, top_area)| {
            let under = downs.iter().rev()
                .find(|&&(d, a)| d < top && d > prev_top && top - d <= 1.2 * mpm && (a >= 0.15 * foot || a >= 0.5 * top_area))
                .map(|d| d.0);
            // the lowest beam bottom below the underside, within the same 1.2 m of the top
            let beams = under.and_then(|u| beam_levels.iter().find(|&&d| d < u - 0.02 * mpm && d > prev_top && top - d <= 1.2 * mpm).copied());
            // overhang each cut leaves: under the slab, the downward faces from the beam
            // bottoms up to just under the slab end up at the top of the storey below, over
            // air; under the beams, those from just above the beam bottoms up to the slab
            // underside end up lifted above the bed. In a frame the beam bottoms outweigh the
            // slab between them; in masonry the slab underside is most of the floor.
            let beams_better = match (beams, under) {
                (Some(b), Some(u)) => {
                    let e = 0.01 * mpm;
                    let band = |lo: f64, hi: f64| planes[1].iter().filter(|(&k, _)| { let z = k as f64 / q; z >= lo && z <= hi }).map(|(_, &a)| a).sum::<f64>();
                    band(b + e, u) < 0.75 * band(b - e, u - e)
                }
                _ => false,
            };
            prev_top = top;
            Slab { under, beams, top, beams_better }
        })
        .collect()
}

/// Flattens what hangs just under each slab: every vertex less than `depth` under a slab's
/// underside is moved up onto it (z only, so walls stay vertical; a map of z that never
/// reverses the order of heights keeps a closed mesh closed). Shallow downstands, lintels,
/// edge beams and a wavy underside (models remeshed or subdivided in a sculpting program,
/// Tested: d8) then merge into a flat slab. Returns how many vertices moved.
pub fn flatten_under(pv: &mut [[f64; 3]], slabs: &[Slab], depth: f64) -> usize {
    let unders: Vec<f64> = slabs.iter().filter_map(|s| s.under).collect();
    let mut n = 0;
    for p in pv.iter_mut() {
        if let Some(&u) = unders.iter().find(|&&u| p[2] < u && p[2] >= u - depth) {
            p[2] = u;
            n += 1;
        }
    }
    n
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

/// Distance (model mm) a floor cut keeps from the slab or beam faces it follows.
pub const CUT_CLEAR: f64 = 0.05;

/// Floor cut heights (model mm) for `every` storeys per piece. Beams: under the beams
/// below each slab (its underside when it has none); under: at slab undersides; in both
/// each piece carries its floor slab and the storey below stays open (lift-off model);
/// top: at slab tops. Cuts less than 0.5 m real above the base, or with no storey above
/// them, are skipped. Returns (cuts, notes for the log).
pub fn floor_cuts(slabs: &[Slab], height: f64, mpm: f64, every: usize, mode: FloorCut) -> (Vec<f64>, Vec<String>) {
    let (c, _, notes) = floor_cuts_tops(slabs, height, mpm, every, mode);
    (c, notes)
}

/// `floor_cuts`, with the top of the slab each cut is under (the cut itself in top mode).
pub fn floor_cuts_tops(slabs: &[Slab], height: f64, mpm: f64, every: usize, mode: FloorCut) -> (Vec<f64>, Vec<f64>, Vec<String>) {
    let mut notes = vec![];
    let mut all: Vec<(f64, f64)> = vec![];
    let under = mode != FloorCut::Top;
    for s in slabs {
        let beams = mode == FloorCut::Beams || (mode == FloorCut::Auto && s.beams_better);
        // a hair (CUT_CLEAR) past the faces the cut follows: a cut plane on them could not be
        // capped cleanly, and on a slab that is not exactly flat it left a film of the slab on
        // the other piece; the hair of wall or column it moves is less than a layer
        let z = if let (true, Some(b)) = (beams, s.beams) {
            b - CUT_CLEAR
        } else if under {
            s.under.map(|u| u - CUT_CLEAR).unwrap_or_else(|| {
                notes.push(format!("slab top at {:.1} mm has no underside found: cut at its top", s.top));
                s.top + CUT_CLEAR
            })
        } else {
            s.top + CUT_CLEAR
        };
        // above the ground slab; in top mode a cut needs a real storey above it (not just a parapet)
        let above = if under { 0.1 } else { 1.5 } * mpm;
        if z < 0.5 * mpm || height - z < above {
            continue;
        }
        if all.last().is_some_and(|&(l, _)| z - l < 1.0 * mpm) {
            continue; // split levels or double slabs: one cut per storey
        }
        all.push((z, s.top.max(z)));
    }
    let every = every.max(1);
    let kept: Vec<(f64, f64)> = all.iter().enumerate().filter(|(i, _)| (i + 1) % every == 0).map(|(_, &z)| z).collect();
    (kept.iter().map(|c| c.0).collect(), kept.iter().map(|c| c.1).collect(), notes)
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

    /// A horizontal rectangle at height z, facing up or down, as two triangles.
    fn plate(p: &mut Vec<[f64; 3]>, f: &mut Vec<[u32; 3]>, x: f64, y: f64, z: f64, up: bool) {
        let i = p.len() as u32;
        p.extend([[0.0, 0.0, z], [x, 0.0, z], [x, y, z], [0.0, y, z]]);
        f.extend(if up { [[i, i + 1, i + 2], [i, i + 2, i + 3]] } else { [[i, i + 2, i + 1], [i, i + 3, i + 2]] });
    }

    #[test]
    fn small_floors_every_storey_are_slabs() {
        // a 20 x 20 m ground floor, then five 8 x 8 m floors every 3 m: 64 m2, under 15% of a
        // 500 m2 footprint and under half of what stands on each (a 20 x 20 m storey,
        // here its underside 1.5 m up)
        let (mut p, mut f) = (vec![], vec![]);
        plate(&mut p, &mut f, 20.0, 20.0, 0.3, true);
        plate(&mut p, &mut f, 20.0, 20.0, 0.0, false);
        for k in 1..=5 {
            plate(&mut p, &mut f, 8.0, 8.0, 3.0 * k as f64 + 0.3, true);
            plate(&mut p, &mut f, 8.0, 8.0, 3.0 * k as f64, false);
            plate(&mut p, &mut f, 20.0, 20.0, 3.0 * k as f64 + 1.5, false);
        }
        let foot = 500.0;
        let pt = |v: u32| p[v as usize];
        let tops: Vec<f64> = find_slabs(&pt, &f, foot, 1.0).iter().map(|s| s.top).collect();
        assert_eq!(tops.len(), 6, "{tops:?}");
        // a small level off the storey rhythm (3.7 m, then 2.3 m) is not a floor
        let (mut p2, mut f2) = (vec![], vec![]);
        plate(&mut p2, &mut f2, 20.0, 20.0, 0.3, true);
        plate(&mut p2, &mut f2, 8.0, 8.0, 4.0, true);
        plate(&mut p2, &mut f2, 20.0, 20.0, 5.5, false);
        plate(&mut p2, &mut f2, 20.0, 20.0, 6.3, true);
        let pt2 = |v: u32| p2[v as usize];
        let tops2: Vec<f64> = find_slabs(&pt2, &f2, foot, 1.0).iter().map(|s| s.top).collect();
        assert_eq!(tops2, vec![0.3, 6.3]);
    }
}
