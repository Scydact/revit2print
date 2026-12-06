//! Split by floor: the storey levels, buildings side by side with floors of their own, and,
//! per element, which floor cuts it skips or where it is cut instead (`z_skips`).

use super::*;
use super::layout::{cell_range, Placed};

/// Floor mode: the storey cuts in Z and, for each, the top of the slab it is under (model mm).
/// With several buildings (`split_buildings`), each cut belongs to some of them (`mask`, one
/// bit per building) and cuts only their elements (`owner`, per element).
pub(super) struct Floors {
    pub cuts: Vec<f64>,
    pub tops: Vec<f64>,
    /// per cut: the buildings it cuts (all bits when there is one building)
    pub mask: Vec<u64>,
    /// per element: its building (empty: one building)
    pub owner: Vec<usize>,
    /// per building: its slabs (model mm), for splitting along them
    pub slabs: Vec<Vec<Slab>>,
    /// split along the slabs (`floor_shape` slabs) rather than at a plane per floor
    pub along_slabs: bool,
    /// model mm per real metre
    pub mpm: f64,
}

pub(super) const ALL: u64 = u64::MAX;

/// Floor mode with buildings side by side (plan footprints apart, a plaza or ground slab
/// under them allowed): each gets its own slabs and floor cuts, so one building's floors do
/// not cut the other's storeys in the middle (Tested: tests/models/test_two_buildings_mm.stl,
/// storeys of 3 and 3.75 m, cut at both buildings' levels). One building: `fl` unchanged.
#[allow(clippy::too_many_arguments)]
pub(super) fn split_buildings(fl: Floors, model: &Model, mn: &[[f64; 3]], mx: &[[f64; 3]], placed: &Placed, o: &Opts, rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str)) -> Floors {
    let mpm = 1000.0 / o.scale;
    let size = placed.size;
    let nk = mn.len();
    // a plan grid of 1 m (real), coarser on a huge site
    let mut cell = mpm;
    while (size[0] / cell + 2.0) * (size[1] / cell + 2.0) > 4e6 {
        cell *= 2.0;
    }
    let (nx, ny) = ((size[0] / cell) as usize + 2, (size[1] / cell) as usize + 2);
    let ci = |x: f64, n: usize| ((x / cell).floor().max(0.0) as usize).min(n - 1);
    // thin elements at ground level (a plaza, terrain, the ground slab) join buildings, so
    // they do not count for the footprints
    let ground = |b: usize| mx[b][2] - mn[b][2] < 0.5 * mpm && mn[b][2] < 0.5 * mpm;
    let mut occ = vec![false; nx * ny];
    for b in (0..nk).filter(|&b| !ground(b)) {
        for iy in ci(mn[b][1], ny)..=ci(mx[b][1], ny) {
            for ix in ci(mn[b][0], nx)..=ci(mx[b][0], nx) {
                occ[iy * nx + ix] = true;
            }
        }
    }
    // footprints: connected occupied cells
    let mut comp = vec![usize::MAX; nx * ny];
    let mut area: Vec<usize> = vec![];
    for s in 0..nx * ny {
        if !occ[s] || comp[s] != usize::MAX {
            continue;
        }
        let id = area.len();
        let (mut stack, mut n) = (vec![s], 0);
        comp[s] = id;
        while let Some(c) = stack.pop() {
            n += 1;
            let (x, y) = (c % nx, c / nx);
            for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                let (xx, yy) = (x as i64 + dx, y as i64 + dy);
                if xx < 0 || yy < 0 || xx >= nx as i64 || yy >= ny as i64 {
                    continue;
                }
                let d = yy as usize * nx + xx as usize;
                if occ[d] && comp[d] == usize::MAX {
                    comp[d] = id;
                    stack.push(d);
                }
            }
        }
        area.push(n);
    }
    let big = area.iter().copied().max().unwrap_or(0);
    // buildings: footprints of at least 15% of the largest; smaller ones (a kiosk, a tree)
    // join the nearest building
    let bld: Vec<usize> = (0..area.len()).filter(|&c| area[c] as f64 >= 0.15 * big as f64).collect();
    if bld.len() < 2 || bld.len() > 64 {
        return fl;
    }
    let mut cen = vec![[0.0f64; 3]; area.len()];
    for s in 0..nx * ny {
        if comp[s] != usize::MAX {
            let c = &mut cen[comp[s]];
            c[0] += (s % nx) as f64;
            c[1] += (s / nx) as f64;
            c[2] += 1.0;
        }
    }
    let near = |x: f64, y: f64| -> usize {
        (0..bld.len()).min_by(|&a, &b| {
            let d = |i: usize| { let c = cen[bld[i]]; (c[0] / c[2] - x).powi(2) + (c[1] / c[2] - y).powi(2) };
            d(a).partial_cmp(&d(b)).unwrap()
        }).unwrap()
    };
    let owner: Vec<usize> = (0..nk).map(|b| {
        let (x, y) = ((mn[b][0] + mx[b][0]) / 2.0 / cell, (mn[b][1] + mx[b][1]) / 2.0 / cell);
        if !ground(b) {
            let c = comp[ci(mn[b][1], ny) * nx + ci(mn[b][0], nx)];
            if let Some(i) = bld.iter().position(|&k| k == c) {
                return i;
            }
        }
        near(x, y)
    }).collect();
    // each building's own slabs and floor cuts
    let Model { pv, f, est } = model;
    let pt = |v: u32| pv[v as usize];
    let mut all: Vec<(f64, f64, u64)> = vec![];
    let mut info = vec![];
    let mut slabs_b = vec![];
    for i in 0..bld.len() {
        let els: Vec<usize> = (0..nk).filter(|&b| owner[b] == i).collect();
        let tris: Vec<[u32; 3]> = els.iter().flat_map(|&b| f[est[b]..est[b + 1]].iter().copied()).collect();
        let foot = area[bld[i]] as f64 * cell * cell;
        let top = els.iter().map(|&b| mx[b][2]).fold(0.0, f64::max);
        let slabs = find_slabs(&pt, &tris, foot, mpm);
        let (cuts, tops, _) = floor_cuts_tops(&slabs, top, mpm, o.floors, o.floor_cut);
        let ext = |k: usize| (els.iter().map(|&b| mn[b][k]).fold(f64::INFINITY, f64::min), els.iter().map(|&b| mx[b][k]).fold(f64::NEG_INFINITY, f64::max));
        let (ex, ey) = (ext(0), ext(1));
        log(&format!("floors: building {} (x {:.0}..{:.0}, y {:.0}..{:.0} mm, {} elements): {} slab(s), floor cuts at [{}] mm",
            i + 1, ex.0, ex.1, ey.0, ey.1, els.len(), slabs.len(), cuts.iter().map(|z| format!("{z:.1}")).collect::<Vec<_>>().join(", ")));
        info.push(json!({"x_mm": [r1(ex.0), r1(ex.1)], "y_mm": [r1(ey.0), r1(ey.1)], "elements": els.len(), "floor_cuts_mm": cuts.iter().map(|&z| r1(z)).collect::<Vec<_>>()}));
        all.extend(cuts.iter().zip(&tops).map(|(&z, &t)| (z, t, 1u64 << i)));
        slabs_b.push(slabs);
    }
    all.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    // a cut at the same height in two buildings is one plane for both
    let mut m: Vec<(f64, f64, u64)> = vec![];
    for c in all {
        match m.last_mut() {
            Some(l) if (c.0 - l.0).abs() < 1e-6 => l.2 |= c.2,
            _ => m.push(c),
        }
    }
    rep.insert("buildings".into(), json!(info));
    Floors { cuts: m.iter().map(|c| c.0).collect(), tops: m.iter().map(|c| c.1).collect(), mask: m.iter().map(|c| c.2).collect(), owner, slabs: slabs_b, along_slabs: fl.along_slabs, mpm }
}

pub(super) fn floor_levels(slabs_m: &Option<Vec<Slab>>, placed: &Placed, o: &Opts, rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str)) -> Option<Floors> {
    let (base, size) = (placed.base, placed.size);
    let s = 1000.0 / o.scale;
    let mpm = 1000.0 / o.scale;
    // floor mode: storey cuts in z (each storey stack taller than the bed gets extra z cuts)
    let fl = if let Some(sl) = &slabs_m {
        // metres -> model mm, relative to the base of the kept model
        let slabs: Vec<Slab> = sl.iter().map(|x| x.map(|z| (z - base[2]) * s)).collect();
        let (fc, tops, notes) = floor_cuts_tops(&slabs, size[2], mpm, o.floors, o.floor_cut);
        for n in &notes {
            log(n);
        }
        use crate::split::FloorCut;
        let nb = slabs.iter().filter(|s| s.beams.is_some()).count();
        let at = match o.floor_cut {
            FloorCut::Top => "on slab tops".to_string(),
            FloorCut::Under => "under slab undersides".to_string(),
            FloorCut::Beams => format!("under the beams ({nb} slab(s) with beams under them; the others at their underside)"),
            FloorCut::Auto => {
                let n = slabs.iter().filter(|s| s.beams.is_some() && s.beams_better).count();
                if n == 0 { "under slab undersides (auto: no frame beams to cut under)".to_string() } else { format!("auto: under the beams at {n} slab(s) where that leaves less overhang (a frame), under the slab elsewhere") }
            }
        };
        log(&format!("floors: {} slab(s) found (tops at [{}] mm); {} floor cut(s) {at}, every {} storey(s)",
            slabs.len(), slabs.iter().map(|s| format!("{:.1}", s.top)).collect::<Vec<_>>().join(", "), fc.len(), o.floors));
        if fc.is_empty() {
            warn(rep, log, "no_floors", "floors: no floor levels found, splitting by bed size only");
        }
        rep.insert("floors".into(), json!({"every": o.floors, "cut_at": match o.floor_cut { FloorCut::Top => "slab top", FloorCut::Under => "slab underside", FloorCut::Beams => "under the beams", FloorCut::Auto => "auto" },
            "slabs_mm": slabs.iter().map(|s| json!({"underside": s.under.map(r1), "beams": s.beams.map(r1), "beams_better": s.beams_better, "top": r1(s.top)})).collect::<Vec<_>>(),
            "floor_cuts_mm": fc.iter().map(|&z| r1(z)).collect::<Vec<_>>()}));
        let n = fc.len();
        Some(Floors { cuts: fc, tops, mask: vec![ALL; n], owner: vec![], slabs: vec![slabs], along_slabs: o.floor_shape == "slabs", mpm })
    } else {
        None
    };
    fl
}

/// An element's pieces in Z: runs of layers `(first, last)` between the Z edges that cut it
/// (all it crosses but those in `skip`); each piece belongs to its first layer.
pub(super) fn segments(ez: &[f64], skip: &[usize], lo: f64, hi: f64) -> Vec<(usize, usize)> {
    let (i0, i1) = cell_range(ez, lo, hi);
    let mut out = vec![];
    let mut la = i0;
    for k in i0 + 1..=i1 {
        if !skip.contains(&k) {
            out.push((la, k - 1));
            la = k;
        }
    }
    out.push((la, i1));
    out
}

/// Floor mode: per element, the Z edges that do not cut it, and the elements cut a little
/// above a floor cut. Another building's cuts pass through an element. An element crossing a
/// floor cut that ends at or under the top of the slab above (a column or wall ending under
/// the slab, a brace up to the beams), mostly below the cut, with its storey still fitting
/// the bed, stays whole below when its top overlaps nothing that goes above; else it is cut
/// where it first meets the piece above (a column at the slab underside instead of under the
/// beams), or at the floor cut when that is where it meets it.
#[allow(clippy::too_many_arguments)]
pub(super) fn z_skips(model: &Model, mn: &[[f64; 3]], mx: &[[f64; 3]], ez: &[f64], zmask: &[u64], floors: &Option<Floors>, bz: f64, rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str)) -> (Vec<Vec<usize>>, Vec<Option<(usize, f64)>>) {
    let nk = mn.len();
    let Some(fl) = floors else { return (vec![vec![]; nk], vec![None; nk]) };
    let tol = 0.05;
    let debug = std::env::var("R2P_DEBUG_FLOORS").is_ok();
    let mut skip: Vec<Vec<usize>> = vec![vec![]; nk];
    let mut lift: Vec<Option<(usize, f64)>> = vec![None; nk];
    let mut out: Vec<Option<usize>> = vec![None; nk];
    let mut other = 0;
    let Model { pv, f, est } = model;
    // split along the slabs: each level's slab elements go up whole (`up`, by Z edge)
    let along = fl.along_slabs;
    let is_floor: Vec<bool> = if along {
        let starts: Vec<u32> = est.iter().map(|&x| x as u32).collect();
        let pt = |v: u32| pv[v as usize];
        let mut fl_el = vec![false; nk];
        for (bi, sl) in fl.slabs.iter().enumerate() {
            let els: Vec<usize> = (0..nk).filter(|&e| fl.owner.get(e).is_none_or(|&o| o == bi)).collect();
            if els.is_empty() {
                continue;
            }
            let ext = |k: usize| els.iter().map(|&e| mx[e][k]).fold(f64::NEG_INFINITY, f64::max) - els.iter().map(|&e| mn[e][k]).fold(f64::INFINITY, f64::min);
            let foot = 0.3 * ext(0) * ext(1);
            let is = crate::split::slab_elements(&pt, f, &starts, sl, foot, fl.mpm);
            for &e in &els {
                fl_el[e] = is[e];
            }
        }
        fl_el
    } else {
        vec![]
    };
    let mut up: Vec<Option<usize>> = vec![None; nk];
    for b in 0..nk {
        // another building's cuts pass through this element
        if let Some(&ob) = fl.owner.get(b) {
            let (i0, i1) = cell_range(ez, mn[b][2], mx[b][2]);
            for k in i0 + 1..=i1 {
                if zmask[k - 1] & (1u64 << ob) == 0 {
                    skip[b].push(k);
                    other += 1;
                }
            }
        }
        // the highest of its own Z edges it crosses (by more than `tol`, as the clip does)
        let Some(k) = (1..ez.len() - 1).rev().find(|&k| mn[b][2] + tol < ez[k] && ez[k] < mx[b][2] - tol && !skip[b].contains(&k)) else { continue };
        let Some(i) = fl.cuts.iter().position(|&c| (c - ez[k]).abs() < 1e-6) else { continue };
        let (z, top) = (ez[k], fl.tops[i]);
        // the bottom of the storey it stands in: its own Z edge below this one
        let below = (0..k).rev().find(|&j| j == 0 || !skip[b].contains(&j)).map_or(0.0, |j| ez[j]);
        if along && is_floor[b] {
            // a slab of this floor reaching below the cut (a step, a ramp): up whole; not
            // an element a storey deep (a remeshed model's whole floor plate and walls)
            if (mx[b][2] - top).abs() <= 0.05 * fl.mpm + tol && mx[b][2] - mn[b][2] <= 1.0 * fl.mpm && mn[b][2] > ez[k - 1] + tol {
                up[b] = Some(k);
            }
            continue;
        }
        // along the slabs, whatever crosses the floor is cut where it meets it
        let ok = if along { mx[b][2] - below <= bz } else { mx[b][2] <= top + tol && mx[b][2] - z <= z - mn[b][2] && mx[b][2] - below <= bz };
        if debug {
            eprintln!("cut {z:.2} (slab top {top:.2}): element {b} z {:.2}..{:.2}, plan {:.1} x {:.1} -> {}", mn[b][2], mx[b][2],
                mx[b][0] - mn[b][0], mx[b][1] - mn[b][1], if ok { "kept below" } else { "cut" });
        }
        if ok {
            out[b] = Some(k);
        }
    }
    // kept whole only when its part above the cut overlaps nothing that goes to the piece
    // above: Revit elements overlap at their joints (a brace into a truss diagonal), and
    // split between two pieces the overlap would be in both (Tested: ESTRUCTURAL by floor,
    // P43's V braces into P51's truss)
    let mut clash = 0;
    // Each candidate gets a cut height h, from its top (kept whole) down to the floor cut:
    // what it keeps below h must not overlap anything in the piece above (another element's
    // part above its own cut). Heights only go down, so a few rounds settle it.
    let mut h: Vec<f64> = (0..nk).map(|b| out[b].map_or(f64::NAN, |_| mx[b][2])).collect();
    // per Z edge: the lowest slab going up whole at it (what is kept below must clear it)
    let mut low: Vec<f64> = ez.to_vec();
    for b in 0..nk {
        if let Some(k) = up[b] {
            low[k] = low[k].min(mn[b][2]);
        }
    }
    let cut_of = |b: usize| out[b].map(|k| ez[k]);
    // the box of an element's part between heights a and c (vertices inside, edge crossings)
    let part_box = |b: usize, a: f64, c: f64| -> Option<([f64; 3], [f64; 3])> {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        let mut add = |q: [f64; 3]| for k in 0..3 { lo[k] = lo[k].min(q[k]); hi[k] = hi[k].max(q[k]); };
        for t in &f[est[b]..est[b + 1]] {
            let v = t.map(|i| pv[i as usize]);
            for j in 0..3 {
                let (p, q) = (v[j], v[(j + 1) % 3]);
                if p[2] >= a && p[2] <= c {
                    add(p);
                }
                for zz in [a, c] {
                    if (p[2] - zz) * (q[2] - zz) < 0.0 {
                        let u = (zz - p[2]) / (q[2] - p[2]);
                        add([p[0] + u * (q[0] - p[0]), p[1] + u * (q[1] - p[1]), zz]);
                    }
                }
            }
        }
        (lo[0] <= hi[0]).then_some((lo, hi))
    };
    let cands: Vec<usize> = (0..nk).filter(|&b| out[b].is_some()).collect();
    for _round in 0..6 {
        let new: Vec<f64> = cands.par_iter().map(|&b| {
            let k = out[b].unwrap();
            let z = low[k].min(cut_of(b).unwrap());
            let Some((lo, hi)) = part_box(b, z, h[b]) else { return h[b] };
            // shrunk a little: touching is fine
            let lo = [lo[0] + tol, lo[1] + tol, z + tol];
            let hi = [hi[0] - tol, hi[1] - tol, hi[2] - tol];
            if lo.iter().zip(&hi).any(|(a, c)| a >= c) {
                return h[b];
            }
            let mut at = h[b];
            for c in 0..nk {
                if c == b || !(mx[c][2] > lo[2] && (0..3).all(|k| mn[c][k] < hi[k] && mx[c][k] > lo[k])) {
                    continue;
                }
                // what of c goes to the piece above this cut: above its own height (a candidate
                // at this cut), above the cut (crossing it), or all of it (above the cut)
                let th = if up[c].is_some() && up[c] == out[b] { mn[c][2] - 1.0 } else if out[c] == out[b] { h[c] } else { ez[k] };
                if mx[c][2] <= th + tol {
                    continue;
                }
                let lo2 = [lo[0], lo[1], lo[2].max(th)];
                if lo2[2] >= hi[2] {
                    continue;
                }
                // b's section just above the bottom of that part inside c (a column through
                // the slab, whose faces the part's box does not meet): overlap from there
                let zs = lo2[2] + tol;
                let sec: Vec<[f64; 3]> = f[est[b]..est[b + 1]].iter().flat_map(|t| {
                    let v = t.map(|i| pv[i as usize]);
                    (0..3).filter_map(move |j| {
                        let (p, q) = (v[j], v[(j + 1) % 3]);
                        ((p[2] - zs) * (q[2] - zs) < 0.0).then(|| { let u = (zs - p[2]) / (q[2] - p[2]); [p[0] + u * (q[0] - p[0]), p[1] + u * (q[1] - p[1]), zs] })
                    })
                }).collect();
                if !sec.is_empty() {
                    // the section's middle, nudged off its outline
                    let m = sec.iter().fold([0.0; 3], |a, q| [a[0] + q[0], a[1] + q[1], zs]).map(|x| x / 1.0);
                    let m = [m[0] / sec.len() as f64, m[1] / sec.len() as f64, zs];
                    if crate::geom::winding(f[est[c]..est[c + 1]].iter().map(|t| t.map(|i| pv[i as usize])), m) > 0 {
                        at = at.min(lo2[2] - tol);
                        continue;
                    }
                }
                for t in &f[est[c]..est[c + 1]] {
                    let t = t.map(|i| pv[i as usize]);
                    if crate::geom::tri_box(t, lo2, hi) {
                        at = at.min(t[0][2].min(t[1][2]).min(t[2][2]).max(lo2[2] - tol));
                    }
                }
            }
            at
        }).collect();
        let mut changed = false;
        for (&b, &v) in cands.iter().zip(&new) {
            if v < h[b] - 1e-9 {
                h[b] = v;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // a slab going up whole must not run into what stays below: walls ending inside its
    // step, a column kept below (else it is cut at the floor as usual)
    let ups: Vec<usize> = (0..nk).filter(|&c| up[c].is_some()).collect();
    let bad: Vec<bool> = ups.par_iter().map(|&c| {
        let k = up[c].unwrap();
        let Some((lo, hi)) = part_box(c, mn[c][2], ez[k]) else { return false };
        let lo = [lo[0] + tol, lo[1] + tol, lo[2] + tol];
        let hi0 = [hi[0] - tol, hi[1] - tol, hi[2] - tol];
        if lo.iter().zip(&hi0).any(|(a, b)| a >= b) {
            return false;
        }
        (0..nk).any(|d| {
            if d == c || up[d] == Some(k) || !(0..3).all(|j| mn[d][j] < hi0[j] && mx[d][j] > lo[j]) {
                return false;
            }
            // what of d stays below: under its own height (a candidate at this cut), or
            // under the cut
            let th = if out[d] == Some(k) { h[d] } else { ez[k] };
            let hi = [hi0[0], hi0[1], hi0[2].min(th)];
            if hi[2] <= lo[2] {
                return false;
            }
            f[est[d]..est[d + 1]].iter().any(|t| crate::geom::tri_box(t.map(|i| pv[i as usize]), lo, hi))
        })
    }).collect();
    let mut stepped = 0;
    for (&c, &b) in ups.iter().zip(&bad) {
        if !b {
            lift[c] = Some((up[c].unwrap(), mn[c][2] - 1.0));
            stepped += 1;
        }
    }
    if stepped > 0 {
        log(&format!("floors: {stepped} slab element(s) reaching below their floor's cut go up whole with it"));
        rep.insert("slabs_up_whole".into(), json!(stepped));
    }
    let top_of = |k: usize| fl.cuts.iter().position(|&c| (c - ez[k]).abs() < 1e-6).map_or(f64::INFINITY, |i| fl.tops[i]);
    let mut moved = 0;
    for &b in &cands {
        let k = out[b].unwrap();
        // along the slabs, an element through the floor that never meets it (in a void) is
        // cut at the floor as usual
        // (or meets something only above this floor's slab: the next floor up)
        if along && h[b] > top_of(k) + tol {
            out[b] = None;
            clash += 1;
            continue;
        }
        if h[b] >= mx[b][2] - tol {
            skip[b].push(k);
        } else if h[b] > ez[k] + tol {
            // cut where it meets the piece above, above the floor cut
            lift[b] = Some((k, h[b]));
            moved += 1;
        } else {
            out[b] = None;
            clash += 1;
        }
    }
    if debug {
        eprintln!("keep whole: {} candidates, {moved} cut where they meet the piece above, {clash} cut at the floor", cands.len());
    }
    let n = out.iter().flatten().count() - moved;
    if n > 0 {
        log(&format!("floors: {n} element(s) end under the slab above their storey: kept whole on it, not cut at the floor{}",
            if moved > 0 { format!("; {moved} more cut higher, where they meet the piece above (the slab or beam they run into)") } else { String::new() }));
        rep.insert("cut_where_they_meet_above".into(), json!(moved));
        rep.insert("kept_below_floor_cuts".into(), json!(n));
    }
    if other > 0 {
        log(&format!("floors: {other} crossing(s) of another building's floor cut left uncut"));
    }
    (skip, lift)
}
