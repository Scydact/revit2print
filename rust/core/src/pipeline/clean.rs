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
    if !o.keep_interior {
        let sc = p.scores(log);
        for e in 0..nc {
            keep[e] = sc[e] >= o.threshold;
        }
        log(&format!("exterior: {} / {nc} elements visible from outside", keep.iter().filter(|&&k| k).count()));
    }
    // after the exterior analysis (its own progress step)
    crate::progress::start(crate::progress::CLEAN, 3);
    let (m, starts, stairs) = (&p.mesh, &p.starts, &p.stairs);
    for &s in stairs {
        keep[s as usize] = true;
    }
    log(&format!("stairs kept: {}", stairs.len()));
    // floor mode: storey levels from the whole model (metres), and floor slabs kept even when hidden
    let pt_m = |v: u32| m.p[v as usize].map(|x| x as f64);
    let slabs_m = if o.floors > 0 {
        // plan footprint, not the bounding box: towers or an L plan still find their floors
        let foot = crate::mesh::plan_area(m);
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
    let thin = thin_elements(m, starts, o.scale, o.min_feature);
    crate::progress::add(1);
    let mut thin_dropped = 0;
    if o.min_feature > 0.0 {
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
        return Err("nothing left after cleaning: try a lower threshold, --keep-interior or --min-feature 0".into());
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
        let foot = crate::mesh::plan_area(&p.mesh);
        let sl2 = find_slabs(&pt, &f, foot, 1.0);
        log(&format!("flatten: {moved} vertices up to {} m under {} slab underside(s) moved onto them, {gone} triangles flattened away", g(o.flatten), sl.len()));
        rep.insert("flatten".into(), json!({"depth_m": o.flatten, "vertices_moved": moved, "triangles_removed": gone}));
        slabs_m = Some(sl2);
    }
    let nk = kept.len();
    log(&format!("kept {nk} elements, {} / {n0} triangles{}", f.len(), if n_degen > 0 { format!(" ({n_degen} zero-area triangles dropped)") } else { String::new() }));
    rep.insert("clean".into(), json!({"elements_in": nc, "stairs_kept": stairs.len(), "thin_dropped": thin_dropped,
        "elements_out": nk, "triangles_out": f.len(), "triangles_in": n0}));
    Ok(Cleaned { model: Model { pv, f, est }, slabs_m })
}
