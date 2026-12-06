//! Scale only (option scale_only): the whole model as loaded, nothing cleaned or cut, at
//! print size: scaled.stl (min corner at the origin, sitting on z = 0), preview.png and
//! report.json, with a warning when it does not fit the bed.

use super::*;

pub(super) fn scale_only(p: &Prepared, o: &Opts, b: &Bed, p_from: f64, mut rep: Map<String, Value>, sink: &mut dyn Sink, log: &mut dyn FnMut(&str)) -> Result<Value, String> {
    let m = &p.mesh;
    let s = 1000.0 / o.scale;
    let mut lo = [f64::INFINITY; 3];
    for q in &m.p {
        for k in 0..3 {
            lo[k] = lo[k].min(q[k] as f64);
        }
    }
    let pv: Vec<[f64; 3]> = m.p.iter().map(|q| std::array::from_fn(|k| (q[k] as f64 - lo[k]) * s)).collect();
    // triangles the weld collapsed (two corners on one vertex) have no area: left out
    let f: Vec<[u32; 3]> = m.f.iter().copied().filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).collect();
    let mut size = [0f64; 3];
    for q in &pv {
        for k in 0..3 {
            size[k] = size[k].max(q[k]);
        }
    }
    log(&format!("scale only: no cleaning, no cuts; model size at 1:{}: {:.1} x {:.1} x {:.1} mm, {} triangles", g(o.scale), size[0], size[1], size[2], f.len()));
    let tris: Vec<Tri> = f.iter().map(|t| t.map(|v| pv[v as usize].map(|x| x as f32))).collect();
    sink.put("scaled.stl", stl_bytes(&tris))?;
    drop(tris);
    check(sink)?;
    let bed = [b.bx, b.by, b.bz];
    let fits = (size[0] <= bed[0] && size[1] <= bed[1] || size[1] <= bed[0] && size[0] <= bed[1]) && size[2] <= bed[2];
    rep.insert("scale_only".into(), json!(true));
    rep.insert("model_size_mm".into(), json!(size.map(r1)));
    rep.insert("triangles".into(), json!(f.len()));
    rep.insert("fits_bed".into(), json!(fits));
    if fits {
        log("it fits the bed in one piece (turned 90 degrees if needed)");
    } else {
        warn(&mut rep, log, "too_big_for_bed", &format!(
            "at 1:{} the model ({:.0} x {:.0} x {:.0} mm) is bigger than the bed less its margins ({:.0} x {:.0} x {:.0} mm): split it (Clean and split) or choose a smaller scale",
            g(o.scale), size[0], size[1], size[2], bed[0], bed[1], bed[2]));
    }
    if o.preview {
        sink.put("preview.png", render::preview(&pv, &f, size, o.scale, p_from, [b.bx, b.by, b.bz]).png())?;
        // the 3D view gets it simplified above VIEW_MAX_TRIS, as the model on load
        if f.len() > crate::simplify::VIEW_MAX_TRIS {
            let m = Mesh { p: pv.iter().map(|q| q.map(|x| x as f32)).collect(), f: f.clone() };
            let (vp, vi) = crate::simplify::display_mesh(&m, crate::simplify::VIEW_MAX_TRIS);
            let vp: Vec<[f64; 3]> = vp.chunks_exact(3).map(|c| [c[0] as f64, c[1] as f64, c[2] as f64]).collect();
            let vi: Vec<[u32; 3]> = vi.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
            sink.model(&vp, &vi);
        } else {
            sink.model(&pv, &f);
        }
    }
    let rep = finish(rep);
    sink.put("report.json", report_bytes(&rep))?;
    log("scaled.stl written");
    Ok(rep)
}
