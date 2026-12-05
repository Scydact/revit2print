//! Stage 2, layout: plan rotation, print scale and position, inside-out elements, floor
//! levels, the pieces estimate, and the cut grid (with whole levels in floor mode).

use super::*;

/// Intervals along axis `ax` for the cut planner: one per element (weight `w`), plus, for an
/// element longer than the bed `b` (a whole building exported as one solid, a scale model),
/// one per triangle with the element's weight shared among them. Every cut crosses such an
/// element, so its triangles steer the cut to where its section is smallest (between two
/// towers rather than through one); crossing fewer elements still comes first.
#[allow(clippy::too_many_arguments)]
fn cut_intervals(p: &[[f64; 3]], f: &[[u32; 3]], est: &[usize], mn: &[[f64; 3]], mx: &[[f64; 3]], w: &[f64], ax: usize, b: f64) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let mut lo: Vec<f64> = mn.iter().map(|v| v[ax]).collect();
    let mut hi: Vec<f64> = mx.iter().map(|v| v[ax]).collect();
    let mut ww = w.to_vec();
    for e in 0..mn.len() {
        if mx[e][ax] - mn[e][ax] <= b {
            continue;
        }
        let tris = &f[est[e]..est[e + 1]];
        let share = w[e] / tris.len().max(1) as f64;
        for t in tris {
            let v = t.map(|i| p[i as usize][ax]);
            lo.push(v[0].min(v[1]).min(v[2]));
            hi.push(v[0].max(v[1]).max(v[2]));
            ww.push(share);
        }
    }
    (lo, hi, ww)
}

/// Longest piece along X and Y for a bed `bx` x `by`: the longer bed side when the model's
/// other side fits the shorter one, since such pieces print turned 90 deg on the bed (the
/// packer turns them). Tested, reference model 1:100 on a P1S (234 x 252 usable): every X cut
/// up to 234 mm went through a staircase (a strip of steps on the other piece); up to 252 mm
/// the cut runs along the stair walls at 190 mm, crossing 17 fewer elements (2026-12-04).
pub(super) fn axis_limits(size: [f64; 3], bx: f64, by: f64) -> [f64; 2] {
    let (long, short) = (bx.max(by), bx.min(by));
    [if size[1] <= short { long } else { bx }, if size[0] <= short { long } else { by }]
}

/// Pieces and plates a layout would need, without cutting: the model (metres) turned by
/// `deg` in plan, scaled, given the same 90 degree choice and cut planning as the real run
/// (floor cuts left out), each cell's footprint taken from the bounds of the triangles in
/// it, then packed like the real plates. Floor mode: the floor cuts in Z, taller stacks
/// split evenly. None when the grid is too big to be worth it.
#[allow(clippy::too_many_arguments)]
fn layout_estimate(pv: &[[f64; 3]], f: &[[u32; 3]], est: &[usize], zcuts: Option<&[f64]>, deg: f64, s: f64, bed: [f64; 3], no_rotate: bool) -> Option<(usize, usize, f64)> {
    let (sn, cs) = deg.to_radians().sin_cos();
    let mut q: Vec<[f64; 3]> = pv.iter().map(|p| [(p[0] * cs - p[1] * sn) * s, (p[0] * sn + p[1] * cs) * s, p[2] * s]).collect();
    let mut lo = [f64::INFINITY; 3];
    for p in &q {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
        }
    }
    let mut size = [0f64; 3];
    for p in q.iter_mut() {
        for k in 0..3 {
            p[k] -= lo[k];
            size[k] = size[k].max(p[k]);
        }
    }
    if count(size, bed).min(count([size[1], size[0], size[2]], bed)) > 2000 {
        return None;
    }
    if !no_rotate && count([size[1], size[0], size[2]], bed) < count(size, bed) {
        for p in q.iter_mut() {
            *p = [p[1], size[0] - p[0], p[2]];
        }
        size = [size[1], size[0], size[2]];
    }
    let nk = est.len() - 1;
    let mut mn = vec![[f64::INFINITY; 3]; nk];
    let mut mx = vec![[f64::NEG_INFINITY; 3]; nk];
    for b in 0..nk {
        for t in &f[est[b]..est[b + 1]] {
            for &v in t {
                for k in 0..3 {
                    mn[b][k] = mn[b][k].min(q[v as usize][k]);
                    mx[b][k] = mx[b][k].max(q[v as usize][k]);
                }
            }
        }
    }
    let w: Vec<f64> = (0..nk).map(|b| 1.0 + (est[b + 1] - est[b]) as f64 / 5000.0).collect();
    let edges: Vec<Vec<f64>> = (0..3).map(|ax| {
        if let (2, Some(fc)) = (ax, zcuts) {
            // floor mode: storey cuts, and stacks taller than the bed split evenly
            let mut e = vec![0.0];
            let mut pts: Vec<f64> = fc.to_vec();
            pts.push(size[2]);
            for z in pts {
                let a = *e.last().unwrap();
                let k = ((z - a) / bed[2] - 1e-9).ceil().max(1.0) as usize;
                for i in 1..=k {
                    e.push(a + (z - a) * i as f64 / k as f64);
                }
            }
            return e;
        }
        let lim = if ax < 2 { axis_limits(size, bed[0], bed[1])[ax] } else { bed[2] };
        let (l, h, ww) = cut_intervals(&q, f, est, &mn, &mx, &w, ax, lim);
        let (c, _) = plan_cuts(&l, &h, size[ax], lim, &ww);
        let mut e = vec![0.0];
        e.extend(c);
        e.push(size[ax]);
        e
    }).collect();
    let n = [edges[0].len() - 1, edges[1].len() - 1, edges[2].len() - 1];
    let cell = |ax: usize, x: f64| edges[ax][1..edges[ax].len() - 1].partition_point(|&e| e <= x);
    let mut boxes = vec![([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]); n[0] * n[1] * n[2]];
    for t in f {
        let (mut a, mut b) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for &v in t {
            for k in 0..3 {
                a[k] = a[k].min(q[v as usize][k]);
                b[k] = b[k].max(q[v as usize][k]);
            }
        }
        let r: Vec<(usize, usize)> = (0..3).map(|ax| (cell(ax, a[ax]), cell(ax, b[ax]))).collect();
        for iz in r[2].0..=r[2].1 {
            for iy in r[1].0..=r[1].1 {
                for ix in r[0].0..=r[0].1 {
                    let bx = &mut boxes[ix + n[0] * (iy + n[1] * iz)];
                    for (k, i) in [(0, ix), (1, iy)] {
                        bx.0[k] = bx.0[k].min(a[k].max(edges[k][i]));
                        bx.1[k] = bx.1[k].max(b[k].min(edges[k][i + 1]));
                    }
                }
            }
        }
    }
    // floor mode: a level that fits the bed whole (turned on the plate if need be) is one
    // piece whatever the model's turn, as in the real run: its footprint at the fit angle
    let mut whole: Vec<Option<(f64, f64)>> = vec![None; n[2]];
    if zcuts.is_some() {
        for (iz, wl) in whole.iter_mut().enumerate() {
            let (z0, z1) = (edges[2][iz], edges[2][iz + 1]);
            let pts: Vec<[f64; 2]> = f.iter().filter(|t| {
                let z = t.map(|v| q[v as usize][2]);
                z[0].min(z[1]).min(z[2]) < z1 - 0.05 && z[0].max(z[1]).max(z[2]) > z0 + 0.05
            }).flat_map(|t| t.map(|v| [q[v as usize][0], q[v as usize][1]])).collect();
            if let Some(a) = crate::plates::fit_angle(&pts, bed[0], bed[1]) {
                let (sn, cs) = a.to_radians().sin_cos();
                let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
                for p in &pts {
                    let r = [p[0] * cs - p[1] * sn, p[0] * sn + p[1] * cs];
                    for k in 0..2 {
                        lo[k] = lo[k].min(r[k]);
                        hi[k] = hi[k].max(r[k]);
                    }
                }
                *wl = Some((hi[0] - lo[0], hi[1] - lo[1]));
            }
        }
    }
    let mut sizes: Vec<(f64, f64)> = boxes.iter().enumerate().filter(|(i, b)| b.0[0].is_finite() && whole[i / (n[0] * n[1])].is_none())
        .map(|(_, b)| ((b.1[0] - b.0[0]).max(0.0), (b.1[1] - b.0[1]).max(0.0))).collect();
    sizes.extend(whole.iter().flatten());
    let area: f64 = sizes.iter().map(|s| s.0 * s.1).sum();
    Some((sizes.len(), crate::pack::shelf(&sizes, bed[0], bed[1]).len(), area))
}

/// Plan rotation to apply (degrees, counterclockwise about Z) and its report entry.
/// Auto: the main wall direction of the kept model (kakudai-orient), a candidate when the
/// walls agree (at least half of the wall area within 2 degrees) or, for a shape without
/// clear walls, when the footprint rectangle at that angle is at least 5% smaller. The
/// candidate is used when its estimated layout needs fewer plates (then pieces) than the
/// model as exported, or as many with a footprint total at least 1% smaller.
#[allow(clippy::too_many_arguments)]
fn plan_turn(pv: &[[f64; 3]], f: &[[u32; 3]], est: &[usize], zcuts: Option<&[f64]>, opt: Option<f64>, bed: [f64; 3], s: f64, no_rotate: bool, log: &mut dyn FnMut(&str)) -> (f64, Value) {
    if let Some(a) = opt {
        if a != 0.0 {
            log(&format!("plan rotation: {} deg (given)", g((a * 100.0).round() / 100.0)));
        }
        return (a, json!({"deg": a, "source": if a == 0.0 { "off" } else { "given" }}));
    }
    let v32: Vec<[f32; 3]> = pv.iter().map(|p| p.map(|x| x as f32)).collect();
    let r = crate::orient::dominant_z_rotation(&v32, f, 0.3);
    let walls = r.method == crate::orient::Method::Walls;
    let turn = -r.angle_deg;
    let area = |deg: f64| {
        let (sn, cs) = deg.to_radians().sin_cos();
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for p in pv {
            let q = [p[0] * cs - p[1] * sn, p[0] * sn + p[1] * cs];
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        (hi[0] - lo[0]) * (hi[1] - lo[1])
    };
    let agree = if walls { r.confidence >= 0.5 } else { area(turn) <= 0.95 * area(0.0) };
    let how = if walls { format!("walls, {:.0}% of the wall area agrees", 100.0 * r.confidence) } else { "footprint rectangle".to_string() };
    let mut j = json!({"source": "auto", "detected_deg": (r.angle_deg * 100.0).round() / 100.0,
        "method": if walls { "walls" } else { "footprint" }, "confidence": (r.confidence * 1000.0).round() / 1000.0});
    // candidate turns: the main walls (when they agree), the footprint's tightest rectangle,
    // and 45 degrees to the walls (a long diagonal building); each in [-45, 45)
    let norm = |d: f64| {
        let x = d.rem_euclid(90.0);
        if x >= 45.0 { x - 90.0 } else { x }
    };
    let mut cands: Vec<(f64, &str)> = vec![];
    let add = |c: &mut Vec<(f64, &str)>, d: f64, why: &'static str| {
        let d = (norm(d) * 100.0).round() / 100.0;
        if d.abs() >= 0.05 && c.iter().all(|x| (x.0 - d).abs() > 0.5) {
            c.push((d, why));
        }
    };
    if agree {
        add(&mut cands, turn, if walls { "walls" } else { "footprint rectangle" });
    }
    let plan: Vec<[f64; 2]> = pv.iter().map(|p| [p[0], p[1]]).collect();
    add(&mut cands, -crate::orient::min_area_rect(&plan).angle.to_degrees(), "footprint rectangle");
    if walls {
        add(&mut cands, turn + 45.0, "45 deg to the walls");
    }
    let mut a = 0.0;
    if cands.is_empty() {
        log(&format!("plan rotation: main walls at {:.2} deg ({how}): already aligned", r.angle_deg));
    } else {
        crate::progress::start(crate::progress::PLAN, cands.len() + 2);
        let e0 = layout_estimate(pv, f, est, zcuts, 0.0, s, bed, no_rotate);
        crate::progress::add(1);
        let es: Vec<Option<(usize, usize, f64)>> = cands.iter().map(|c| {
            let e = layout_estimate(pv, f, est, zcuts, c.0, s, bed, no_rotate);
            crate::progress::add(1);
            e
        }).collect();
        // fewer plates, then fewer pieces; on a tie, the smaller total of piece footprints
        // (boxes that pack tighter); a 1% margin keeps the model as exported when it is close
        let better = |x: Option<(usize, usize, f64)>, y: Option<(usize, usize, f64)>| match (x, y) {
            (Some((p1, l1, a1)), Some((p0, l0, a0))) => (l1, p1) < (l0, p0) || ((l1, p1) == (l0, p0) && a1 < 0.99 * a0),
            (Some(_), None) => true,
            _ => false,
        };
        // the walls angle may win on footprint alone (as before); the other candidates turn
        // the model only for a clear gain: at least 2 plates (10% of many) fewer, since the
        // estimate packs boxes and can be a plate off the real packing, or as many plates and
        // fewer pieces (the cut count is exact)
        let fewer = |x: Option<(usize, usize, f64)>, y: Option<(usize, usize, f64)>| match (x, y) {
            (Some((p1, l1, _)), Some((p0, l0, _))) => l1 + ((l0 + 5) / 10).max(2) <= l0 || (l1 <= l0 && p1 < p0),
            (Some(_), None) => true,
            _ => false,
        };
        let mut best: Option<usize> = None;
        for k in 0..cands.len() {
            let against = best.map_or(e0, |b| es[b]);
            let wins = if cands[k].1 == "walls" || (cands[k].1 == "footprint rectangle" && k == 0 && agree && !walls) { better(es[k], against) } else { fewer(es[k], against) };
            if wins || (best.is_none() && e0.is_none()) {
                best = Some(k);
            }
        }
        let est_txt = |e: Option<(usize, usize, f64)>| e.map_or("?".to_string(), |(p, l, a)| format!("{p} pieces on {l} plates ({:.0} cm2 of piece boxes)", a / 100.0));
        log(&format!("plan rotation: main walls at {:.2} deg ({how}); as exported: {}{}: {}", r.angle_deg, est_txt(e0),
            cands.iter().zip(&es).map(|(c, e)| format!("; {} {:.2} deg: {}", c.1, c.0, est_txt(*e))).collect::<String>(),
            best.map_or("not turned".to_string(), |b| format!("turned {:.2} deg ({})", cands[b].0, cands[b].1))));
        j["candidates"] = json!(cands.iter().zip(&es).map(|(c, e)| json!({"deg": c.0, "why": c.1,
            "estimate": e.map(|x| json!({"pieces": x.0, "plates": x.1, "box_cm2": (x.2 / 100.0).round()}))})).collect::<Vec<_>>());
        if let Some(x) = e0 {
            j["estimate_as_exported"] = json!({"pieces": x.0, "plates": x.1, "box_cm2": (x.2 / 100.0).round()});
        }
        if let Some(b) = best {
            a = cands[b].0;
            j["chosen"] = json!(cands[b].1);
            if let Some(y) = es[b] {
                j["estimate_turned"] = json!({"pieces": y.0, "plates": y.1, "box_cm2": (y.2 / 100.0).round()});
            }
        }
    }
    j["deg"] = json!((a * 100.0).round() / 100.0);
    (a, j)
}

/// Model size at print scale and the base it was moved from (metres, rotated).
pub(super) struct Placed {
    pub size: [f64; 3],
    pub base: [f64; 3],
}

/// Plan rotation, then scale to model mm with the min corner at the origin, and the 90 degree
/// turn when it needs fewer pieces. Writes preview.png.
#[allow(clippy::too_many_arguments)]
pub(super) fn orient_and_scale(model: &mut Model, slabs_m: &Option<Vec<Slab>>, o: &Opts, b: &Bed, p_from: f64, rep: &mut Map<String, Value>, sink: &mut dyn Sink, log: &mut dyn FnMut(&str)) -> Result<Placed, String> {
    let Bed { bx, by, by_cut, bz, .. } = *b;
    let Model { pv, f, est } = model;
    let s = 1000.0 / o.scale;
    // ---- 2. plan rotation about Z: cuts and bed fit follow the building's own axes;
    // floors and walls stay level and plumb (Z is never tilted)
    // floor cuts (model mm from the base) for the layout estimate; Z is the same either way
    let zcuts: Option<Vec<f64>> = slabs_m.as_ref().map(|sl| {
        let z0 = pv.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
        let h = (pv.iter().map(|p| p[2]).fold(f64::NEG_INFINITY, f64::max) - z0) * s;
        let slabs: Vec<Slab> = sl.iter().map(|x| x.map(|z| (z - z0) * s)).collect();
        floor_cuts(&slabs, h, 1000.0 / o.scale, o.floors, o.floor_cut).0
    });
    let turn = plan_turn(&pv, &f, &est, zcuts.as_deref(), o.plan_angle, [bx, by_cut, bz], s, o.no_rotate, log);
    rep.insert("plan_rotation".into(), turn.1);
    if turn.0 != 0.0 {
        let (sn, cs) = turn.0.to_radians().sin_cos();
        for p in pv.iter_mut() {
            *p = [p[0] * cs - p[1] * sn, p[0] * sn + p[1] * cs, p[2]];
        }
    }

    // ---- 3. scale, sit on z = 0, min corner at origin
    let mut base = [f64::INFINITY; 3];
    for p in pv.iter() {
        for k in 0..3 {
            base[k] = base[k].min(p[k]);
        }
    }
    let mut size = [0f64; 3];
    for p in pv.iter_mut() {
        for k in 0..3 {
            p[k] = (p[k] - base[k]) * s;
            size[k] = size[k].max(p[k]);
        }
    }
    let bed3 = [bx, by_cut, bz];
    let rot = !o.no_rotate && count([size[1], size[0], size[2]], bed3) < count(size, bed3);
    if rot {
        for p in pv.iter_mut() {
            *p = [p[1], size[0] - p[0], p[2]];
        }
        size = [size[1], size[0], size[2]];
    }
    log(&format!("model size at 1:{}: {:.1} x {:.1} x {:.1} mm{}", g(o.scale), size[0], size[1], size[2], if rot { " (rotated 90 deg)" } else { "" }));
    rep.insert("model_size_mm".into(), json!(size.map(r1)));
    if o.preview {
        sink.put("preview.png", render::preview(&pv, &f, size, o.scale, p_from, [bx, by, bz]).png())?;
        sink.model(pv, f);
    }
    rep.insert("rotated_90".into(), json!(rot));
    // how the model as loaded (metres) maps to these model mm, for viewers that show both:
    // turn about Z, minus base, times 1000/scale, then the 90 degree turn (x, y) -> (y, size_x - x)
    rep.insert("model_frame".into(), json!({"turn_deg": turn.0, "base_m": base, "size_m": if rot { [size[1] / s, size[0] / s, size[2] / s] } else { [size[0] / s, size[1] / s, size[2] / s] }, "rotated_90": rot}));
    Ok(Placed { size, base })
}

/// Element bounds (min, max), after turning closed elements exported inside out.
pub(super) fn fix_inside_out(model: &mut Model, rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str)) -> (Vec<[f64; 3]>, Vec<[f64; 3]>) {
    let Model { pv, f, est } = model;
    let nk = est.len() - 1;
    let mut mn = vec![[f64::INFINITY; 3]; nk];
    let mut mx = vec![[f64::NEG_INFINITY; 3]; nk];
    for b in 0..nk {
        for t in &f[est[b]..est[b + 1]] {
            for &v in t {
                let p = pv[v as usize];
                for k in 0..3 {
                    mn[b][k] = mn[b][k].min(p[k]);
                    mx[b][k] = mx[b][k].max(p[k]);
                }
            }
        }
    }
    // closed elements exported inside out (negative volume) are turned the right way:
    // slicers report reversed faces, and their cut outlines would read as holes
    let flip: Vec<bool> = (0..nk).into_par_iter().map(|b| {
        let fb = &f[est[b]..est[b + 1]];
        let mut c: std::collections::HashMap<(u32, u32), i32> = Default::default();
        let mut vol = 0.0;
        for t in fb {
            for (x, y) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                if x < y {
                    *c.entry((x, y)).or_insert(0) += 1;
                } else {
                    *c.entry((y, x)).or_insert(0) -= 1;
                }
            }
            let (p, q, r) = (pv[t[0] as usize], pv[t[1] as usize], pv[t[2] as usize]);
            vol += p[0] * (q[1] * r[2] - q[2] * r[1]) - p[1] * (q[0] * r[2] - q[2] * r[0]) + p[2] * (q[0] * r[1] - q[1] * r[0]);
        }
        vol < 0.0 && !c.is_empty() && c.values().all(|&n| n == 0)
    }).collect();
    let n_flip = flip.iter().filter(|&&x| x).count();
    for b in (0..nk).filter(|&b| flip[b]) {
        for t in &mut f[est[b]..est[b + 1]] {
            t.swap(1, 2);
        }
    }
    if n_flip > 0 {
        log(&format!("inside-out elements turned the right way: {n_flip}"));
    }
    rep.insert("inside_out_fixed".into(), json!(n_flip));
    (mn, mx)
}

/// Floor mode: the floor cuts in Z (model mm).
/// Floor mode: the storey cuts in Z and, for each, the top of the slab it is under (model mm).
pub(super) struct Floors {
    pub cuts: Vec<f64>,
    pub tops: Vec<f64>,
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
        Some(Floors { cuts: fc, tops })
    } else {
        None
    };
    fl
}

/// Pieces needed per scale, and the piece limit: Ok(true) when the run stops here (a dry run
/// over the limit; its report is written).
#[allow(clippy::too_many_arguments)]
pub(super) fn estimate_pieces(placed: &Placed, fl: &Option<Floors>, o: &Opts, b: &Bed, rep: &mut Map<String, Value>, sink: &mut dyn Sink, log: &mut dyn FnMut(&str)) -> Result<bool, String> {
    let Bed { bx, by_cut, bz, .. } = *b;
    let size = placed.size;
    let bed3 = [bx, by_cut, bz];
    let mut scales = vec![50.0, 75.0, 100.0, 125.0, 150.0, 200.0, 250.0, 300.0];
    if !scales.contains(&o.scale) {
        scales.push(o.scale);
    }
    scales.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut tbl = Map::new();
    for sc in &scales {
        let r = o.scale / sc;
        let sz = size.map(|x| x * r);
        let n = match fl.as_ref().map(|f| &f.cuts) {
            // storey stacks scale with the model; each needs ceil(height / bed) layers
            Some(fc) => {
                let mut e = vec![0.0];
                e.extend(fc);
                e.push(size[2]);
                let nz: usize = e.windows(2).map(|w| ((w[1] - w[0]) * r / bz - 1e-9).ceil().max(1.0) as usize).sum();
                count([sz[0], sz[1], 1.0], bed3).min(count([sz[1], sz[0], 1.0], bed3)) * nz
            }
            None => count(sz, bed3).min(count([sz[1], sz[0], sz[2]], bed3)),
        };
        tbl.insert(format!("1:{}", g(*sc)), json!(n));
    }
    log(&format!("pieces by scale: {}", tbl.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(", ")));
    // too many pieces: stop before planning the cuts (on a huge grid that alone takes minutes)
    let n_est = tbl.get(&format!("1:{}", g(o.scale))).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    if o.max_pieces > 0 && n_est > o.max_pieces {
        let fit = tbl.iter().filter(|(_, v)| v.as_u64().is_some_and(|n| n as usize <= o.max_pieces))
            .max_by_key(|(_, v)| v.as_u64()).map(|(k, v)| format!(" At {k} it needs {v}.")).unwrap_or_default();
        let m = format!("1:{} needs about {n_est} pieces on this bed ({:.0} x {:.0} x {:.0} mm), more than the limit of {}. \
            Use a bigger scale number for a smaller model, or if the file is already a scale model set its scale \
            (File already at 1:N, CLI --from-scale N).{fit} (CLI: --max-pieces N raises the limit, 0 = none.)",
            g(o.scale), size[0], size[1], size[2], o.max_pieces);
        rep.insert("pieces_by_scale".into(), Value::Object(tbl));
        rep.insert("pieces".into(), json!(n_est));
        rep.insert("too_many_pieces".into(), json!(m));
        if !o.dry_run {
            return Err(m);
        }
        warn(rep, log, "too_many_pieces", &m);
        sink.put("report.json", report_bytes(&finish(rep.clone())))?;
        log("dry run, report written (cuts not planned)");
        return Ok(true);
    }
    rep.insert("pieces_by_scale".into(), Value::Object(tbl));
    Ok(false)
}

/// The cut grid: Z layers, X/Y cuts per layer.
pub(super) struct Grid {
    /// cut positions per axis, model mm, 0 and the size included
    pub edges: Vec<Vec<f64>>,
    /// per Z layer: Some(plan turn, degrees) when the level prints whole
    pub whole: Vec<Option<f64>>,
    /// per Z layer: X and Y edges (a whole level spans the model)
    pub lay: Vec<[Vec<f64>; 2]>,
    /// per Z layer: cells in X and Y
    pub nxy: Vec<(usize, usize)>,
    /// per Z layer: id of its first cell
    pub base: Vec<usize>,
    /// every cell, layer by layer, row by row
    pub cells: Vec<[usize; 3]>,
    /// per element: Some(k) when it stays whole in the layer below Z edge k instead of being
    /// cut there (floor mode: it stands on that storey and ends under the slab above)
    pub keep_down: Vec<Option<usize>>,
}

impl Grid {
    pub fn id(&self, c: [usize; 3]) -> usize {
        self.base[c[2]] + c[0] + self.nxy[c[2]].0 * c[1]
    }
    pub fn layers(&self) -> usize {
        self.edges[2].len() - 1
    }
}

/// Cut planning on each axis (fewest elements crossed), floor cuts in Z, whole levels.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_grid(model: &Model, mn: &[[f64; 3]], mx: &[[f64; 3]], placed: &Placed, floors: &Option<Floors>, b: &Bed, rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str)) -> Grid {
    let fl = floors.as_ref().map(|f| &f.cuts);
    let Bed { bx, by, by_cut, bz, .. } = *b;
    let Model { pv, f, est } = model;
    let size = placed.size;
    let nk = est.len() - 1;
    let w: Vec<f64> = (0..nk).map(|b| 1.0 + (est[b + 1] - est[b]) as f64 / 5000.0).collect();
    let mut cuts: Vec<Vec<f64>> = vec![];
    let mut cuts_j = Map::new();
    let lim = axis_limits(size, bx, by_cut);
    if lim[0] > bx {
        log(&format!("x: pieces up to {:.0} mm long (the model is {:.0} mm deep: they print turned 90 deg on the bed)", lim[0], size[1]));
    }
    for (ax, bm, name) in [(0, lim[0], "x"), (1, lim[1], "y"), (2, bz, "z")] {
        let (lo, hi, w) = cut_intervals(&pv, &f, &est, &mn, &mx, &w, ax, bm);
        let (c, cost) = match (&fl, ax) {
            (Some(fc), 2) => {
                // floor cuts, plus the fewest-crossing cuts inside any stack taller than the bed
                let mut e = vec![0.0];
                e.extend(fc.iter().copied());
                e.push(size[2]);
                let (mut c, mut cost) = (vec![], 0.0);
                for (i, wz) in e.windows(2).enumerate() {
                    if i > 0 {
                        c.push(wz[0]);
                    }
                    let (a, l) = (wz[0], wz[1] - wz[0]);
                    if l > bm {
                        let lo2: Vec<f64> = lo.iter().map(|&v| (v - a).clamp(0.0, l)).collect();
                        let hi2: Vec<f64> = hi.iter().map(|&v| (v - a).clamp(0.0, l)).collect();
                        let (c2, k2) = plan_cuts(&lo2, &hi2, l, bm, &w);
                        log(&format!("floors: storey stack {:.1}..{:.1} mm is taller than the bed, extra z cuts at [{}] mm",
                            wz[0], wz[1], c2.iter().map(|x| format!("{:.1}", x + a)).collect::<Vec<_>>().join(", ")));
                        c.extend(c2.iter().map(|x| x + a));
                        cost += k2;
                    }
                }
                (c, cost)
            }
            _ => plan_cuts(&lo, &hi, size[ax], bm, &w),
        };
        log(&format!("{name}: {} piece(s), cuts at [{}] mm, crossing cost {cost:.1}", c.len() + 1, c.iter().map(|x| format!("{x:.1}")).collect::<Vec<_>>().join(", ")));
        cuts_j.insert(name.into(), json!(c.iter().map(|x| (x * 100.0).round() / 100.0).collect::<Vec<_>>()));
        cuts.push(c);
    }
    rep.insert("cuts_mm".into(), Value::Object(cuts_j));
    let edges: Vec<Vec<f64>> = (0..3).map(|k| {
        let mut e = vec![0.0];
        e.extend(&cuts[k]);
        e.push(size[k]);
        e
    }).collect();
    let ncz = edges[2].len() - 1;
    // floor mode: a storey layer whose footprint fits the bed whole, turned in plan if need
    // be, gets no X/Y cuts: one piece per level, split only where a level does not fit
    let mut whole: Vec<Option<f64>> = vec![None; ncz];
    if fl.is_some() && (edges[0].len() > 2 || edges[1].len() > 2) {
        for (iz, wl) in whole.iter_mut().enumerate() {
            let (z0, z1) = (edges[2][iz], edges[2][iz + 1]);
            let pts: Vec<[f64; 2]> = f.iter().filter(|t| {
                let z = t.map(|v| pv[v as usize][2]);
                z[0].min(z[1]).min(z[2]) < z1 - 0.05 && z[0].max(z[1]).max(z[2]) > z0 + 0.05
            }).flat_map(|t| t.map(|v| [pv[v as usize][0], pv[v as usize][1]])).collect();
            // the full bed: a whole level's label goes in a free spot of its box when it has one
            *wl = crate::plates::fit_angle(&pts, bx, by);
        }
        let n = whole.iter().filter(|w| w.is_some()).count();
        log(&format!("floors: {n} of {ncz} level(s) fit the bed whole{}: no plan cuts there{}", if whole.iter().flatten().any(|&a| a != 0.0) { " (some turned on the plate)" } else { "" },
            if n < ncz { "; the others keep the plan cuts" } else { "" }));
        for (iz, wl) in whole.iter().enumerate() {
            if let Some(a) = wl.filter(|a| *a != 0.0) {
                log(&format!("floors: level {:.1}..{:.1} mm prints whole turned {} deg", edges[2][iz], edges[2][iz + 1], g(a)));
            }
        }
        rep.insert("whole_levels".into(), json!(whole.iter().enumerate().filter_map(|(iz, w)| w.map(|a| json!({"z_mm": [r1(edges[2][iz]), r1(edges[2][iz + 1])], "turn_deg": a}))).collect::<Vec<_>>()));
    }
    // X/Y edges per layer (whole layers span the model), cells numbered layer by layer
    // floor mode: each level that does not print whole gets its own X/Y cuts, planned on its own
    // elements and extent (Tested: ESTRUCTURAL, a tower over a wide podium; cuts planned for
    // the whole building left strips of the tower 11 mm wide)
    let lay: Vec<[Vec<f64>; 2]> = whole.iter().enumerate().map(|(iz, wh)| {
        if wh.is_some() {
            return [vec![0.0, size[0]], vec![0.0, size[1]]];
        }
        if fl.is_none() || ncz < 2 {
            return [edges[0].clone(), edges[1].clone()];
        }
        let (z0, z1) = (edges[2][iz], edges[2][iz + 1]);
        let tol = 0.05;
        let els: Vec<usize> = (0..nk).filter(|&e| mn[e][2] < z1 - tol && mx[e][2] > z0 + tol).collect();
        if els.is_empty() {
            return [edges[0].clone(), edges[1].clone()];
        }
        let ext = |k: usize| (els.iter().map(|&e| mn[e][k]).fold(f64::INFINITY, f64::min).max(0.0), els.iter().map(|&e| mx[e][k]).fold(f64::NEG_INFINITY, f64::max).min(size[k]));
        let (ex, ey) = (ext(0), ext(1));
        let lim = axis_limits([ex.1 - ex.0, ey.1 - ey.0, size[2]], bx, by_cut);
        let mut out: [Vec<f64>; 2] = [vec![], vec![]];
        for (ax, (a, b)) in [(0usize, ex), (1, ey)] {
            let lo: Vec<f64> = els.iter().map(|&e| (mn[e][ax] - a).max(0.0)).collect();
            let hi: Vec<f64> = els.iter().map(|&e| (mx[e][ax] - a).min(b - a)).collect();
            let ww: Vec<f64> = els.iter().map(|&e| w[e]).collect();
            let (c, _) = plan_cuts(&lo, &hi, b - a, lim[ax], &ww);
            let mut e = vec![0.0];
            e.extend(c.iter().map(|x| x + a));
            e.push(size[ax]);
            out[ax] = e;
        }
        // the building's cuts stay (pieces aligned from level to level, sizes that pack well)
        // unless on this level they leave a strip under 10% of the bed, or more pieces
        let seg = |e: &[f64], (a, b): (f64, f64)| -> Vec<f64> {
            let mut v = vec![a];
            v.extend(e.iter().copied().filter(|&x| x > a + tol && x < b - tol));
            v.push(b);
            v.windows(2).map(|w| w[1] - w[0]).collect()
        };
        let (gx, gy) = (seg(&edges[0], ex), seg(&edges[1], ey));
        let thin = gx.iter().any(|&l| l < 0.1 * bx) || gy.iter().any(|&l| l < 0.1 * by_cut);
        let more = gx.len() * gy.len() > (out[0].len() - 1) * (out[1].len() - 1);
        if !thin && !more {
            return [edges[0].clone(), edges[1].clone()];
        }
        if out[0] != edges[0] || out[1] != edges[1] {
            let f = |v: &[f64]| v[1..v.len() - 1].iter().map(|x| format!("{x:.1}")).collect::<Vec<_>>().join(", ");
            log(&format!("floors: level {:.1}..{:.1} mm has its own plan cuts: x [{}], y [{}] mm", z0, z1, f(&out[0]), f(&out[1])));
        }
        out
    }).collect();
    let nxy: Vec<(usize, usize)> = lay.iter().map(|l| (l[0].len() - 1, l[1].len() - 1)).collect();
    let mut base = vec![0usize; ncz + 1];
    for iz in 0..ncz {
        base[iz + 1] = base[iz] + nxy[iz].0 * nxy[iz].1;
    }
    let cells: Vec<[usize; 3]> = (0..ncz).flat_map(|iz| {
        let (nx, ny) = nxy[iz];
        (0..ny).flat_map(move |iy| (0..nx).map(move |ix| [ix, iy, iz]))
    }).collect();
    let keep_down = keep_down(mn, mx, &edges[2], floors, bz, rep, log);
    Grid { edges, whole, lay, nxy, base, cells, keep_down }
}

/// Floor mode: the elements that stay whole in the storey below a floor cut instead of being
/// cut by it. An element crossing the cut stays below when it ends at or under the top of the
/// slab above (it does not go through the slab: a column or wall ending under the slab, a
/// brace up to the beams), most of it is below the cut, and that storey still fits the bed
/// with it. Cut, its top would hang under the slab above (Tested: ESTRUCTURAL by floor, the
/// braces and lift shaft between P12 and P14 were cut at the beams).
fn keep_down(mn: &[[f64; 3]], mx: &[[f64; 3]], ez: &[f64], floors: &Option<Floors>, bz: f64, rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str)) -> Vec<Option<usize>> {
    let nk = mn.len();
    let Some(fl) = floors else { return vec![None; nk] };
    let tol = 0.05;
    let debug = std::env::var("R2P_DEBUG_FLOORS").is_ok();
    let mut out = vec![None; nk];
    for b in 0..nk {
        // the highest Z edge the element crosses (by more than `tol`, as the clip does)
        let Some(k) = (1..ez.len() - 1).rev().find(|&k| mn[b][2] + tol < ez[k] && ez[k] < mx[b][2] - tol) else { continue };
        let Some(i) = fl.cuts.iter().position(|&c| (c - ez[k]).abs() < 1e-6) else { continue };
        let (z, top) = (ez[k], fl.tops[i]);
        let ok = mx[b][2] <= top + tol && mx[b][2] - z <= z - mn[b][2] && mx[b][2] - ez[k - 1] <= bz;
        if debug {
            eprintln!("cut {z:.2} (slab top {top:.2}): element {b} z {:.2}..{:.2}, plan {:.1} x {:.1} -> {}", mn[b][2], mx[b][2],
                mx[b][0] - mn[b][0], mx[b][1] - mn[b][1], if ok { "kept below" } else { "cut" });
        }
        if ok {
            out[b] = Some(k);
        }
    }
    let n = out.iter().flatten().count();
    if n > 0 {
        log(&format!("floors: {n} element(s) end under the slab above their storey: kept whole on it, not cut at the floor"));
        rep.insert("kept_below_floor_cuts".into(), json!(n));
    }
    out
}
