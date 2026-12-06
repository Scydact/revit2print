//! Stage 1, clean: keep the elements seen from outside (and stairs, and floor slabs in
//! floor mode), drop those too thin to print, compact to the kept elements.

use super::*;

pub(super) struct Cleaned {
    pub model: Model,
    /// floor slabs (metres), floor mode only
    pub slabs_m: Option<Vec<Slab>>,
}

pub(super) fn clean(p: &mut Prepared, o: &Opts, rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str)) -> Result<Cleaned, String> {
    let nc = p.starts.len() - 1;
    let n0 = p.mesh.f.len();
    let mut keep = vec![true; nc];
    // too thin to print: dropped below whatever else keeps them, so not scored for the
    // exterior (they still hide what is behind them, as glass does)
    let thin: Vec<bool> = match &p.thickness {
        // measured before the simplification
        Some(t) => t.iter().map(|&t| t * 1000.0 / o.scale < o.min_feature).collect(),
        None => thin_elements(&p.mesh, &p.starts, o.scale, o.min_feature),
    };
    let drop_thin = o.min_feature > 0.0;
    if !o.keep_interior {
        let need: Vec<bool> = thin.iter().map(|&t| !(drop_thin && t)).collect();
        let n_need = need.iter().filter(|&&n| n).count();
        let sc = p.scores(&need, log);
        for e in 0..nc {
            // (NaN, unscored, is not kept)
            keep[e] = sc[e] >= o.threshold;
        }
        log(&format!("exterior: {} / {n_need} elements visible from outside ({} too thin to print, not scored)", keep.iter().filter(|&&k| k).count(), nc - n_need));
    }
    // after the exterior analysis (its own progress step)
    crate::progress::start(crate::progress::CLEAN, 3);
    let (m, starts, stairs) = (&p.mesh, &p.starts, &p.stairs);
    for &s in stairs {
        keep[s as usize] = true;
    }
    log(&format!("stairs kept: {}", stairs.len()));
    // columns: a column inside a wide, low storey sees little sky and scored as hidden
    // (Tested: ESTRUCTURAL, about 40 basement columns at 0.01 to 0.04); in a structural model
    // they are the point. An element at least 2 m tall (real), at most 1.5 m across and twice
    // as tall as wide, and at least 80% of a storey tall (not a door frame), is kept like the stairs
    let mut cols = 0;
    let storey = crate::units::floor_step(&p.mesh).map(|s| s.0).unwrap_or(3.0);
    if !o.keep_interior {
        for e in 0..nc {
            if keep[e] {
                continue;
            }
            let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for t in &m.f[starts[e] as usize..starts[e + 1] as usize] {
                for &v in t {
                    let q = m.p[v as usize];
                    for k in 0..3 {
                        lo[k] = lo[k].min(q[k]);
                        hi[k] = hi[k].max(q[k]);
                    }
                }
            }
            let (h, w) = (hi[2] - lo[2], (hi[0] - lo[0]).max(hi[1] - lo[1]));
            if h as f64 >= (0.8 * storey).max(2.0) && w <= 1.5 && h >= 2.0 * w {
                keep[e] = true;
                cols += 1;
            }
        }
        log(&format!("columns kept: {cols}"));
    }
    // floor mode: storey levels from the whole model (metres), and floor slabs kept even when hidden
    let pt_m = |v: u32| m.p[v as usize].map(|x| x as f64);
    let slabs_m = if o.floors > 0 {
        // plan footprint, not the bounding box: towers or an L plan still find their floors
        let foot = crate::units::plan_area(m);
        let sl = find_slabs(&pt_m, &m.f, foot, 1.0);
        let is_slab = slab_elements(&pt_m, &m.f, starts, &sl, foot, 1.0);
        let mut n = 0;
        for e in 0..nc {
            if is_slab[e] && !keep[e] {
                keep[e] = true;
                n += 1;
            }
        }
        log(&format!("floors: {} slab level(s) in the model, {n} hidden slab element(s) kept", sl.len()));
        Some(sl)
    } else {
        None
    };
    crate::progress::add(1);
    crate::progress::add(1);
    let mut thin_dropped = 0;
    if drop_thin {
        for e in 0..nc {
            if keep[e] && thin[e] {
                thin_dropped += 1;
                keep[e] = false;
            }
        }
        log(&format!("too thin (<{} mm at 1:{}): {thin_dropped} elements dropped", g(o.min_feature), g(o.scale)));
    }
    let kept: Vec<usize> = (0..nc).filter(|&e| keep[e]).collect();
    if kept.is_empty() {
        return Err("nothing left after cleaning: try a lower threshold, without --remove-interior, or --min-feature 0".into());
    }

    // ---- compact to kept elements, metres -> model mm (f64)
    let mut vmap = vec![u32::MAX; m.p.len()];
    let mut pv: Vec<[f64; 3]> = vec![];
    let mut f: Vec<[u32; 3]> = vec![];
    let mut est: Vec<usize> = vec![0];
    let mut n_degen = 0usize;
    for &e in &kept {
        let r = starts[e] as usize..starts[e + 1] as usize;
        // triangles collapsed by the weld (two corners on one vertex) have no area;
        // slicers count them as errors, so drop them unless that empties the element
        let all_degen = m.f[r.clone()].iter().all(|t| t[0] == t[1] || t[1] == t[2] || t[0] == t[2]);
        for i in r {
            let t = m.f[i];
            if !all_degen && (t[0] == t[1] || t[1] == t[2] || t[0] == t[2]) {
                n_degen += 1;
                continue;
            }
            let tt = t.map(|v| {
                let r = &mut vmap[v as usize];
                if *r == u32::MAX {
                    let p = m.p[v as usize];
                    pv.push([p[0] as f64, p[1] as f64, p[2] as f64]);
                    *r = (pv.len() - 1) as u32;
                }
                *r
            });
            f.push(tt);
        }
        est.push(f.len());
    }
    drop(vmap);
    ground_slab(&mut pv, &mut f, &mut est, p, o, rep, log);
    let mut slabs_m = slabs_m;
    if let (Some(sl), true) = (&slabs_m, o.flatten > 0.0) {
        let moved = crate::split::flatten_under(&mut pv, sl, o.flatten);
        // triangles flattened to a line (the sides of a downstand) have no area: dropped
        let area2 = |t: &[u32; 3]| {
            let [a, b, c] = t.map(|v| pv[v as usize]);
            let (u, w) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
            let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
            n[0] * n[0] + n[1] * n[1] + n[2] * n[2]
        };
        let (mut f2, mut est2) = (Vec::with_capacity(f.len()), vec![0usize]);
        for e in 0..est.len() - 1 {
            let r = &f[est[e]..est[e + 1]];
            let k0 = f2.len();
            f2.extend(r.iter().filter(|t| area2(t) > 1e-18));
            if f2.len() == k0 {
                f2.extend_from_slice(r);
            }
            est2.push(f2.len());
        }
        let gone = f.len() - f2.len();
        (f, est) = (f2, est2);
        // the slabs again, now flat
        let pt = |v: u32| pv[v as usize];
        let foot = crate::units::plan_area(&p.mesh);
        let sl2 = find_slabs(&pt, &f, foot, 1.0);
        log(&format!("flatten: {moved} vertices up to {} m under {} slab underside(s) moved onto them, {gone} triangles flattened away", g(o.flatten), sl.len()));
        rep.insert("flatten".into(), json!({"depth_m": o.flatten, "vertices_moved": moved, "triangles_removed": gone}));
        slabs_m = Some(sl2);
    }
    let nk = kept.len();
    log(&format!("kept {nk} elements, {} / {n0} triangles{}", f.len(), if n_degen > 0 { format!(" ({n_degen} zero-area triangles dropped)") } else { String::new() }));
    rep.insert("clean".into(), json!({"elements_in": nc, "stairs_kept": stairs.len(), "thin_dropped": thin_dropped,
        "elements_out": nk, "triangles_out": f.len(), "triangles_in": n0, "columns_kept": cols}));
    Ok(Cleaned { model: Model { pv, f, est }, slabs_m })
}

/// Ground slab (option ground_slab): when the model has no floor at its bottom, a slab under
/// it joins what stands on the bed (columns, footings), which would otherwise print as many
/// loose pieces (Tested: ESTRUCTURAL, a basement of columns only: 8 pieces of 6 to 10 loose
/// columns each). The slab: the convex outline in plan of the elements within 1 m (real) of
/// the lowest point, 0.3 m wider, GROUND_MM thick at print size, under that point. Metres.
pub(super) const GROUND_MM: f64 = 1.2;
fn ground_slab(pv: &mut Vec<[f64; 3]>, f: &mut Vec<[u32; 3]>, est: &mut Vec<usize>, p: &Prepared, o: &Opts, rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str)) {
    if o.ground_slab == "off" || f.is_empty() || o.scale <= 0.0 {
        return;
    }
    let zmin = pv.iter().map(|q| q[2]).fold(f64::INFINITY, f64::min);
    // a floor at the bottom: upward faces within 1 m of the lowest point covering 15% of the plan
    let mut up = 0.0;
    for t in f.iter() {
        let [a, b, c] = t.map(|v| pv[v as usize]);
        let (u, w) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l > 0.0 && n[2] / l > 0.99 && (a[2] + b[2] + c[2]) / 3.0 <= zmin + 1.0 {
            up += l / 2.0;
        }
    }
    let foot = crate::units::plan_area(&p.mesh);
    let has_floor = up >= 0.15 * foot;
    if o.ground_slab == "auto" && has_floor {
        return;
    }
    // plan points of the elements standing on the bed, each widened by 0.3 m (8 around it)
    let mut pts: Vec<[f64; 2]> = vec![];
    for e in 0..est.len() - 1 {
        let tris = &f[est[e]..est[e + 1]];
        let low = tris.iter().flatten().map(|&v| pv[v as usize][2]).fold(f64::INFINITY, f64::min);
        if low > zmin + 1.0 {
            continue;
        }
        for &v in tris.iter().flatten() {
            let q = pv[v as usize];
            for k in 0..8 {
                let a = k as f64 * std::f64::consts::FRAC_PI_4;
                pts.push([q[0] + 0.3 * a.cos(), q[1] + 0.3 * a.sin()]);
            }
        }
    }
    let hull = convex_hull(pts);
    if hull.len() < 3 {
        return;
    }
    let th = GROUND_MM * o.scale / 1000.0;
    let (z0, z1) = (zmin - th, zmin);
    let base = pv.len() as u32;
    let n = hull.len() as u32;
    for q in &hull {
        pv.push([q[0], q[1], z0]);
    }
    for q in &hull {
        pv.push([q[0], q[1], z1]);
    }
    // top (counterclockwise from above: faces up), bottom (reversed), sides (outward)
    for i in 1..n - 1 {
        f.push([base + n, base + n + i, base + n + i + 1]);
        f.push([base, base + i + 1, base + i]);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        f.push([base + i, base + j, base + n + j]);
        f.push([base + i, base + n + j, base + n + i]);
    }
    est.push(f.len());
    let area = hull.iter().zip(hull.iter().cycle().skip(1)).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>() / 2.0;
    log(&format!("ground slab: added ({}), {:.0} m2 under the elements on the bed, {} mm thick at 1:{}",
        if has_floor { "asked for" } else { "the model has no floor at its bottom" }, area, g(GROUND_MM), g(o.scale)));
    rep.insert("ground_slab".into(), json!({"added": true, "area_m2": (area * 10.0).round() / 10.0, "thickness_mm": GROUND_MM}));
}

/// Convex hull of plan points, counterclockwise (Andrew's monotone chain).
fn convex_hull(mut p: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    p.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap().then(a[1].partial_cmp(&b[1]).unwrap()));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut h: Vec<[f64; 2]> = vec![];
    for pass in 0..2 {
        let start = h.len();
        let it: Box<dyn Iterator<Item = &[f64; 2]>> = if pass == 0 { Box::new(p.iter()) } else { Box::new(p.iter().rev()) };
        for &q in it {
            while h.len() >= start + 2 && cross(h[h.len() - 2], h[h.len() - 1], q) <= 0.0 {
                h.pop();
            }
            h.push(q);
        }
        h.pop();
    }
    h
}
