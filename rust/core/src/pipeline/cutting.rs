//! Stage 3, cutting: every element clipped into the cells it crosses (cut faces capped),
//! then floating slivers handled.

use super::*;
use crate::cut::{ClipStats, Sub};

/// Triangles per cell id.
pub(super) fn cut_pieces(model: Model, mn: &[[f64; 3]], mx: &[[f64; 3]], grid: &Grid, rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str)) -> Vec<Vec<Tri>> {
    let Model { pv, f, est } = model;
    let Grid { edges, lay, cells, .. } = grid;
    let cell_id = |c: [usize; 3]| grid.id(c);
    let nk = est.len() - 1;
    let tol = 0.05;
    crate::progress::start(crate::progress::CUT, nk);
    // the cells an element reaches by more than `tol`, with the same comparisons as the clip
    // below (`mn + tol < edge`, `edge < mx - tol`): an element ending `tol` past a cut is
    // neither clipped there nor counted in the next cell (it was both counted and unclipped,
    // so copied whole into the next cell: Tested, reference 1:100 top level, 2026-12-04)
    let cell_range = |e: &Vec<f64>, lo: f64, hi: f64| layout::cell_range(e, lo, hi);
    let tri_of = |t: &[u32; 3]| -> Tri { t.map(|v| pv[v as usize].map(|x| x as f32)) };
    // per element: list of (cell id, triangles); computed in parallel, merged in order
    // per element: (cut?, open cap loops, audit (closed volume before, after, open pieces), pieces)
    #[allow(clippy::type_complexity)]
    let per: Vec<(bool, usize, Option<(f64, f64, usize)>, Vec<(usize, Vec<Tri>)>)> = (0..nk)
        .into_par_iter()
        .map(|b| {
            crate::progress::add(1);
            // pieces in Z: runs of layers between the Z edges that cut it (see `Grid::skip`),
            // each in the cells of its first layer
            // a run cut off entirely by a moved cut height (see `Grid::lift`: a slab going up
            // whole has its cut under it) has nothing in it
            let zat = |k: usize| match grid.lift[b] { Some((kk, z)) if kk == k => z, _ => edges[2][k] };
            let segs: Vec<(usize, usize)> = floors::segments(&edges[2], &grid.skip[b], mn[b][2], mx[b][2]).into_iter()
                .filter(|&(la, lb)| zat(lb + 1) > mn[b][2] + tol && zat(la) < mx[b][2] - tol).collect();
            let rs: Vec<((usize, usize), (usize, usize), (usize, usize))> = segs.iter()
                .map(|&(la, lb)| ((la, lb), cell_range(&lay[la][0], mn[b][0], mx[b][0]), cell_range(&lay[la][1], mn[b][1], mx[b][1]))).collect();
            let fb = &f[est[b]..est[b + 1]];
            if rs.len() == 1 && rs[0].1 .0 == rs[0].1 .1 && rs[0].2 .0 == rs[0].2 .1 {
                return (false, 0, None, vec![(cell_id([rs[0].1 .0, rs[0].2 .0, rs[0].0 .0]), fb.iter().map(tri_of).collect())]);
            }
            // local indexed mesh of this element
            let mut lm: std::collections::HashMap<u32, u32> = Default::default();
            let mut sub = Sub::default();
            for t in fb {
                let tt = t.map(|v| *lm.entry(v).or_insert_with(|| {
                    sub.v.push(pv[v as usize]);
                    (sub.v.len() - 1) as u32
                }));
                sub.t.push(tt);
            }
            let cap = sub.is_closed();
            let mut st = ClipStats::default();
            let mut res = vec![];
            let (v0, mut v1, mut nopen) = (if cap { sub.volume() } else { 0.0 }, 0.0, 0);
            for &((iz, lz), rx, ry) in &rs {
                for iy in ry.0..=ry.1 {
                    for ix in rx.0..=rx.1 {
                        let idx = [ix, iy, iz];
                        let mut mm = sub.clone();
                        for ax in 0..3 {
                            let (lo_e, hi_e) = if ax == 2 {
                                // a Z edge this element is cut at a little higher (see `Grid::lift`)
                                let at = |k: usize| match grid.lift[b] { Some((kk, z)) if kk == k => z, _ => edges[2][k] };
                                (at(iz), at(lz + 1))
                            } else { (lay[iz][ax][idx[ax]], lay[iz][ax][idx[ax] + 1]) };
                            for (val, sign) in [(lo_e, 1.0), (hi_e, -1.0)] {
                                if mn[b][ax] + tol < val && val < mx[b][ax] - tol && !mm.t.is_empty() {
                                    mm = mm.clip(ax, val, sign, cap, &mut st);
                                }
                            }
                        }
                        if !mm.t.is_empty() {
                            if cap {
                                v1 += mm.volume();
                                // hair-thin gaps (under 0.01 mm2 in all) are closed by slicers
                                nopen += (!mm.is_closed() && mm.open_area() >= 0.01) as usize;
                            }
                            let tris: Vec<Tri> = mm.t.iter().map(|t| t.map(|v| mm.v[v as usize].map(|x| x as f32))).collect();
                            res.push((cell_id(idx), tris));
                        }
                    }
                }
            }
            if std::env::var("R2P_DEBUG_CUTS_EL").ok().and_then(|x| x.parse::<usize>().ok()) == Some(b) {
                if let Some(dir) = std::env::var_os("R2P_DEBUG_CUTS_DUMP") {
                    let tris: Vec<Tri> = sub.t.iter().map(|t| t.map(|v| sub.v[v as usize].map(|x| x as f32))).collect();
                    let _ = std::fs::write(std::path::Path::new(&dir).join(format!("el{b}.stl")), super::stl_bytes(&tris));
                }
            }
            if cap && std::env::var_os("R2P_DEBUG_CUTS").is_some() && (nopen > 0 || (v0.abs() > 1e-9 && ((v1 - v0) / v0).abs() > 1e-3)) {
                if let Some(dir) = std::env::var_os("R2P_DEBUG_CUTS_DUMP") {
                    let tris: Vec<Tri> = sub.t.iter().map(|t| t.map(|v| sub.v[v as usize].map(|x| x as f32))).collect();
                    let _ = std::fs::write(std::path::Path::new(&dir).join(format!("el{b}.stl")), super::stl_bytes(&tris));
                }
                eprintln!("cut debug: element {b}: {} triangles, {} vertices, box {:?} - {:?} mm, volume {v0:.1} -> {v1:.1} mm3, {nopen} open piece(s)",
                    sub.t.len(), sub.v.len(), mn[b].map(|x| (x * 10.0).round() / 10.0), mx[b].map(|x| (x * 10.0).round() / 10.0));
            }
            (true, st.open_loops, cap.then_some((v0, v1, nopen)), res)
        })
        .collect();
    drop(f);
    drop(pv);
    let mut piece_tris: Vec<Vec<Tri>> = vec![vec![]; cells.len()];
    let mut n_cut = 0;
    let mut open = 0;
    let (mut n_capped, mut max_dv, mut open_pieces) = (0usize, 0f64, 0usize);
    for (was_cut, op, audit, res) in per {
        n_cut += was_cut as usize;
        open += op;
        if let Some((v0, v1, no)) = audit {
            n_capped += 1;
            open_pieces += no;
            if v0.abs() > 1e-9 {
                max_dv = max_dv.max(((v1 - v0) / v0).abs());
            }
        }
        for (c, t) in res {
            piece_tris[c].extend(t);
        }
    }
    log(&format!("elements cut across pieces: {n_cut}{}", if open > 0 { format!(" ({open} cap outlines could not be closed)") } else { String::new() }));
    if open_pieces > 0 || open > 0 {
        warn(rep, log, "open_cuts", &format!("{open_pieces} cut piece(s) are not closed and {open} cut outline(s) could not be capped: check those pieces in the slicer (it usually repairs them)"));
    }
    log(&format!("cut check: {n_capped} closed elements capped, volume kept within {:.4}%, {open_pieces} cut pieces not closed; {} open elements cut without caps", 100.0 * max_dv, n_cut - n_capped));
    rep.insert("elements_cut".into(), json!(n_cut));
    rep.insert("cut_check".into(), json!({"capped": n_capped, "max_volume_error_pct": 100.0 * max_dv, "open_pieces": open_pieces, "uncapped": n_cut - n_capped, "open_cap_loops": open}));
    piece_tris
}

/// Floating slivers: bodies hanging from the piece above, touching only the cut. Returns the
/// cell ids of pieces that now carry slivers (attached under them, or kept loose): printed
/// upright they need supports, which the project 3MF turns on for them.
pub(super) fn slivers(piece_tris: &mut [Vec<Tri>], grid: &Grid, o: &Opts, b: &Bed, rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str)) -> Vec<usize> {
    let mut needs = vec![];
    let Bed { bx, by, by_cut, bz, .. } = *b;
    let Grid { edges, whole, lay, nxy, base, .. } = grid;
    let ncz = grid.layers();
    let cell_id = |c: [usize; 3]| grid.id(c);
    if ncz > 1 {
        use crate::sliver::SliverMode;
        let max_h = 1000.0 / o.scale; // 1 m real
        let mut found: Vec<(usize, Vec<Tri>)> = vec![];
        for iz in 0..ncz - 1 {
            let (z0, z1) = (edges[2][iz], edges[2][iz + 1]);
            for k in 0..nxy[iz].0 * nxy[iz].1 {
                let id = base[iz] + k;
                let (rest, sl) = crate::sliver::split_slivers(&piece_tris[id], z0, z1, max_h.min(0.5 * (z1 - z0)));
                if sl.is_empty() {
                    continue;
                }
                if o.slivers != SliverMode::Keep {
                    piece_tris[id] = rest;
                } else {
                    needs.push(id);
                }
                found.extend(sl.into_iter().map(|t| (iz, t)));
            }
        }
        if !found.is_empty() {
            let (mut attached, mut dropped) = (0usize, 0usize);
            let (mut max_h, mut max_w) = (0f64, 0f64);
            for (iz, t) in &found {
                let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                for v in t.iter().flatten() {
                    for k in 0..3 {
                        lo[k] = lo[k].min(v[k] as f64);
                        hi[k] = hi[k].max(v[k] as f64);
                    }
                }
                max_h = max_h.max(hi[2] - lo[2]);
                max_w = max_w.max((hi[0] - lo[0]).max(hi[1] - lo[1]));
                if o.slivers != SliverMode::Attach {
                    continue;
                }
                // the piece above, where the sliver's centre is
                let up = iz + 1;
                let (cx, cy) = ((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0);
                let col = |e: &Vec<f64>, x: f64| e.partition_point(|&v| v <= x).saturating_sub(1).min(e.len() - 2);
                let id = cell_id([col(&lay[up][0], cx), col(&lay[up][1], cy), up]);
                // still fits: height, and plan (turned as its level is, or as cut)
                let a = whole[up].unwrap_or(0.0).to_radians();
                let (sa, ca) = a.sin_cos();
                let (mut pl, mut ph) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                for v in piece_tris[id].iter().chain(t.iter()).flatten() {
                    let (x, y) = (v[0] as f64, v[1] as f64);
                    let q = [x * ca - y * sa, x * sa + y * ca, v[2] as f64];
                    for k in 0..3 {
                        pl[k] = pl[k].min(q[k]);
                        ph[k] = ph[k].max(q[k]);
                    }
                }
                let (w, d, h) = (ph[0] - pl[0], ph[1] - pl[1], ph[2] - pl[2]);
                let bd = if whole[up].is_some() { by } else { by_cut };
                let fits = !piece_tris[id].is_empty() && h <= bz + 1e-6 && ((w <= bx + 1e-6 && d <= bd + 1e-6) || (w <= bd + 1e-6 && d <= bx + 1e-6));
                if fits {
                    piece_tris[id].extend_from_slice(t);
                    attached += 1;
                    needs.push(id);
                } else {
                    dropped += 1;
                }
            }
            let n = found.len();
            let what = match o.slivers {
                SliverMode::Attach => format!("{attached} attached to the piece above{}", if dropped > 0 { format!(", {dropped} dropped (the piece above would not fit the bed)") } else { String::new() }),
                SliverMode::Drop => format!("all {n} dropped"),
                SliverMode::Keep => format!("all {n} kept loose: printed upright they start in mid-air"),
            };
            needs.sort_unstable();
            needs.dedup();
            let sup = if needs.is_empty() { String::new() } else { format!(" The {} piece(s) carrying them need supports: the 3MF project turns supports on for them.", needs.len()) };
            warn(rep, log, "slivers", &format!("{n} floating sliver(s) under the cuts (up to {:.1} mm tall, {:.1} mm long; beam drops or soffits below a slab): {what}.{sup} \
                Setting: Floating slivers (CLI --slivers attach|drop|keep)", max_h, max_w));
            rep.insert("slivers".into(), json!({"found": n, "mode": o.slivers.name(), "attached": attached,
                "dropped": if o.slivers == SliverMode::Drop { n } else { dropped }, "kept": if o.slivers == SliverMode::Keep { n } else { 0 },
                "max_height_mm": r1(max_h), "max_length_mm": r1(max_w)}));
        }
    }
    needs
}
