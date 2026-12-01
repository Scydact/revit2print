//! Full revit2print pipeline: clean, scale, split, write. Mirrors main() in
//! revit2print.py; output names and report.json keys are the same.

use crate::cut::{ClipStats, Sub};
use crate::render::{self, g, PieceView};
use crate::split::{count, pack_plates, plan_cuts};
use crate::*;
use rayon::prelude::*;
use serde_json::{json, Map, Value};

pub const BEDS: [(&str, [f64; 3]); 7] = [
    ("bambu", [256.0, 256.0, 256.0]),
    ("a1mini", [180.0, 180.0, 180.0]),
    ("mk4", [250.0, 210.0, 220.0]),
    ("core-one", [250.0, 220.0, 270.0]),
    ("xl", [360.0, 360.0, 360.0]),
    ("ender3", [220.0, 220.0, 250.0]),
    ("k1", [220.0, 220.0, 250.0]),
];

/// Preset name or WxDxH in mm.
pub fn parse_bed(s: &str) -> Result<[f64; 3], String> {
    let s = s.trim().to_lowercase();
    if let Some((_, b)) = BEDS.iter().find(|(n, _)| *n == s) {
        return Ok(*b);
    }
    let v: Vec<f64> = s.split('x').filter_map(|x| x.trim().parse().ok()).collect();
    if v.len() == 3 && v.iter().all(|&x| x > 0.0) {
        Ok([v[0], v[1], v[2]])
    } else {
        Err(format!("bed '{s}': use a preset ({}) or WxDxH in mm", BEDS.map(|b| b.0).join(", ")))
    }
}

#[derive(Clone, Debug)]
pub struct Opts {
    pub scale: f64,
    pub bed: [f64; 3],
    pub units: String,
    pub margin: f64,
    pub threshold: f32,
    pub min_feature: f64,
    pub keep_interior: bool,
    pub no_rotate: bool,
    pub dry_run: bool,
    pub exploded: bool,
    pub labels: bool,
    /// write plates/plate_NN.3mf and all_plates_orca_bambu.3mf
    pub threemf: bool,
    pub seed: u64,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            scale: 100.0,
            bed: BEDS[0].1,
            units: "auto".into(),
            margin: 5.0,
            threshold: 0.04,
            min_feature: 0.4,
            keep_interior: false,
            no_rotate: false,
            dry_run: false,
            exploded: true,
            labels: true,
            threemf: true,
            seed: 0,
        }
    }
}

/// Where output files go: a folder (native) or a ZIP in memory (browser).
pub trait Sink {
    fn put(&mut self, path: &str, data: Vec<u8>) -> Result<(), String>;
}

type Tri = [[f32; 3]; 3];

pub fn stl_bytes(tris: &[Tri]) -> Vec<u8> {
    let mut out = Vec::with_capacity(84 + 50 * tris.len());
    let mut hdr = [0u8; 80];
    let h = b"revit2print";
    hdr[..h.len()].copy_from_slice(h);
    out.extend_from_slice(&hdr);
    out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for t in tris {
        let n = mesh::unit(mesh::cross(mesh::sub(t[1], t[0]), mesh::sub(t[2], t[0])));
        for v in [n, t[0], t[1], t[2]] {
            for x in v {
                out.extend_from_slice(&x.to_le_bytes());
            }
        }
        out.extend_from_slice(&[0, 0]);
    }
    out
}

fn r1(x: f64) -> f64 {
    (x * 10.0).round_ties_even() / 10.0
}

fn num(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        json!(x as i64)
    } else {
        json!(x)
    }
}

/// The scale-independent analysis of one STL: welded mesh in metres, Revit
/// elements, stairs and exterior visibility scores. Computed once per file and
/// export-units choice; scale, bed, threshold and min feature only affect the
/// fast steps after it, so Check and Run (and reruns) can share it.
pub struct Prepared {
    pub mesh: Mesh,
    pub starts: Vec<u32>,
    pub stairs: Vec<u32>,
    pub scores: Option<Vec<f32>>,
    /// units option this analysis was made for ("auto", "m", ...)
    pub units_opt: String,
    pub unit: String,
    pub why: String,
    factor: f64,
    seed: u64,
}

impl Prepared {
    /// Weld result in export units -> metres, elements, stairs (no visibility yet).
    pub fn new(mut m: Mesh, units_opt: &str, seed: u64, log: &mut dyn FnMut(&str)) -> Result<Prepared, String> {
        if m.f.is_empty() {
            return Err("the STL has no triangles".into());
        }
        log(&format!("triangles {}", m.f.len()));
        let (unit, why) = if units_opt == "auto" {
            let (u, w) = detect_units(&m);
            (u.to_string(), w)
        } else {
            unit_factor(units_opt).ok_or(format!("unknown units {units_opt}"))?;
            (units_opt.to_string(), "given".to_string())
        };
        let factor = unit_factor(&unit).unwrap();
        m.scale(factor as f32);
        log(&format!("units: {unit} ({why})"));
        let starts = split_elements(&m);
        log(&format!("elements {}", starts.len() - 1));
        let stairs = find_stairs(&m, &starts);
        Ok(Prepared { mesh: m, starts, stairs, scores: None, units_opt: units_opt.to_string(), unit, why, factor, seed })
    }

    /// Redo the analysis for another units choice (mesh is scaled back to export units first).
    fn change_units(self, units_opt: &str, log: &mut dyn FnMut(&str)) -> Result<Prepared, String> {
        let mut m = self.mesh;
        m.scale((1.0 / self.factor) as f32);
        log("export units changed: redoing the analysis");
        Prepared::new(m, units_opt, self.seed, log)
    }

    /// Visibility scores, computed on first use and kept.
    pub fn scores(&mut self, log: &mut dyn FnMut(&str)) -> &[f32] {
        if self.scores.is_none() {
            let b = Bvh::build(&self.mesh);
            self.scores = Some(visibility_scores(&self.mesh, &b, &self.starts, 150, 24, self.seed));
        } else {
            log("exterior analysis reused from the previous run");
        }
        self.scores.as_ref().unwrap()
    }
}

/// Run everything on a welded mesh in its export units.
/// `log` gets one human-readable line per step.
pub fn run(m: Mesh, input_name: &str, o: &Opts, sink: &mut dyn Sink, log: &mut dyn FnMut(&str)) -> Result<Value, String> {
    let mut p = Some(Prepared::new(m, &o.units, o.seed, log)?);
    run_prepared(&mut p, input_name, o, sink, log)
}

/// Run on a cached analysis (updated in place if the units option changed).
pub fn run_prepared(prep: &mut Option<Prepared>, input_name: &str, o: &Opts, sink: &mut dyn Sink, log: &mut dyn FnMut(&str)) -> Result<Value, String> {
    let (bx, by, bz) = (o.bed[0] - 2.0 * o.margin, o.bed[1] - 2.0 * o.margin, o.bed[2]);
    if bx <= 10.0 || by <= 10.0 {
        return Err("bed minus margins is too small".into());
    }
    if prep.as_ref().is_some_and(|p| p.units_opt != o.units) {
        let p = prep.take().unwrap();
        *prep = Some(p.change_units(&o.units, log)?);
    }
    let p = prep.as_mut().ok_or("load the STL first")?;
    let n0 = p.mesh.f.len();
    let mut rep = Map::new();
    rep.insert("input".into(), json!(input_name));
    rep.insert("scale".into(), json!(format!("1:{}", g(o.scale))));
    rep.insert("bed_mm".into(), json!(o.bed.map(num)));
    rep.insert("margin_mm".into(), json!(o.margin));
    rep.insert("engine".into(), json!(format!("rust {}", env!("CARGO_PKG_VERSION"))));
    rep.insert("units".into(), json!({"unit": p.unit, "reason": p.why}));
    let nc = p.starts.len() - 1;

    // ---- 1. clean
    let mut keep = vec![true; nc];
    if !o.keep_interior {
        let sc = p.scores(log);
        for e in 0..nc {
            keep[e] = sc[e] >= o.threshold;
        }
        log(&format!("exterior: {} / {nc} elements visible from outside", keep.iter().filter(|&&k| k).count()));
    }
    let (m, starts, stairs) = (&p.mesh, &p.starts, &p.stairs);
    for &s in stairs {
        keep[s as usize] = true;
    }
    log(&format!("stairs kept: {}", stairs.len()));
    let thin = thin_elements(m, starts, o.scale, o.min_feature);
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
    let s = 1000.0 / o.scale;
    let mut vmap = vec![u32::MAX; m.p.len()];
    let mut pv: Vec<[f64; 3]> = vec![];
    let mut f: Vec<[u32; 3]> = vec![];
    let mut est: Vec<usize> = vec![0];
    for &e in &kept {
        for i in starts[e] as usize..starts[e + 1] as usize {
            let t = m.f[i];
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
    let nk = kept.len();
    log(&format!("kept {nk} elements, {} / {n0} triangles", f.len()));
    rep.insert("clean".into(), json!({"elements_in": nc, "stairs_kept": stairs.len(), "thin_dropped": thin_dropped,
        "elements_out": nk, "triangles_out": f.len(), "triangles_in": n0}));

    // ---- 2. scale, sit on z = 0, min corner at origin
    let mut base = [f64::INFINITY; 3];
    for p in &pv {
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
    let bed3 = [bx, by, bz];
    let rot = !o.no_rotate && count([size[1], size[0], size[2]], bed3) < count(size, bed3);
    if rot {
        for p in pv.iter_mut() {
            *p = [p[1], size[0] - p[0], p[2]];
        }
        size = [size[1], size[0], size[2]];
    }
    log(&format!("model size at 1:{}: {:.1} x {:.1} x {:.1} mm{}", g(o.scale), size[0], size[1], size[2], if rot { " (rotated 90 deg)" } else { "" }));
    rep.insert("model_size_mm".into(), json!(size.map(r1)));
    rep.insert("rotated_90".into(), json!(rot));

    let mut scales = vec![50.0, 75.0, 100.0, 125.0, 150.0, 200.0, 250.0, 300.0];
    if !scales.contains(&o.scale) {
        scales.push(o.scale);
    }
    scales.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut tbl = Map::new();
    for sc in &scales {
        let sz = size.map(|x| x * o.scale / sc);
        tbl.insert(format!("1:{}", g(*sc)), json!(count(sz, bed3).min(count([sz[1], sz[0], sz[2]], bed3))));
    }
    log(&format!("pieces by scale: {}", tbl.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(", ")));
    rep.insert("pieces_by_scale".into(), Value::Object(tbl));

    // ---- 3. split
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
    let w: Vec<f64> = (0..nk).map(|b| 1.0 + (est[b + 1] - est[b]) as f64 / 5000.0).collect();
    let mut cuts: Vec<Vec<f64>> = vec![];
    let mut cuts_j = Map::new();
    for (ax, bm, name) in [(0, bx, "x"), (1, by, "y"), (2, bz, "z")] {
        let lo: Vec<f64> = mn.iter().map(|v| v[ax]).collect();
        let hi: Vec<f64> = mx.iter().map(|v| v[ax]).collect();
        let (c, cost) = plan_cuts(&lo, &hi, size[ax], bm, &w);
        log(&format!("{name}: {} piece(s), cuts at [{}] mm, crossing cost {cost:.1}", c.len() + 1, c.iter().map(|x| format!("{x:.1}")).collect::<Vec<_>>().join(", ")));
        cuts_j.insert(name.into(), json!(c));
        cuts.push(c);
    }
    rep.insert("cuts_mm".into(), Value::Object(cuts_j));
    let edges: Vec<Vec<f64>> = (0..3).map(|k| {
        let mut e = vec![0.0];
        e.extend(&cuts[k]);
        e.push(size[k]);
        e
    }).collect();
    let (ncx, ncy, ncz) = (edges[0].len() - 1, edges[1].len() - 1, edges[2].len() - 1);
    let cells: Vec<[usize; 3]> = (0..ncz).flat_map(|iz| (0..ncy).flat_map(move |iy| (0..ncx).map(move |ix| [ix, iy, iz]))).collect();
    let cell_id = |c: [usize; 3]| c[0] + ncx * (c[1] + ncy * c[2]);
    rep.insert("pieces".into(), json!(cells.len()));

    if o.dry_run {
        sink.put("report.json", report_bytes(&Value::Object(rep.clone())))?;
        log("dry run, report written");
        return Ok(Value::Object(rep));
    }

    let tol = 0.05;
    let cell_range = |ax: usize, lo: f64, hi: f64| -> (usize, usize) {
        let e = &edges[ax];
        let ss = |x: f64| e.partition_point(|&v| v <= x); // searchsorted right
        let i0 = ss(lo + tol).saturating_sub(1).min(e.len() - 2);
        let i1 = (ss(hi - tol) as i64 - 1).clamp(0, e.len() as i64 - 2) as usize;
        (i0, i1.max(i0))
    };
    let tri_of = |t: &[u32; 3]| -> Tri { t.map(|v| pv[v as usize].map(|x| x as f32)) };
    // per element: list of (cell id, triangles); computed in parallel, merged in order
    // per element: (cut?, open cap loops, audit (closed volume before, after, open pieces), pieces)
    #[allow(clippy::type_complexity)]
    let per: Vec<(bool, usize, Option<(f64, f64, usize)>, Vec<(usize, Vec<Tri>)>)> = (0..nk)
        .into_par_iter()
        .map(|b| {
            let r: Vec<(usize, usize)> = (0..3).map(|k| cell_range(k, mn[b][k], mx[b][k])).collect();
            let fb = &f[est[b]..est[b + 1]];
            if r.iter().all(|x| x.0 == x.1) {
                return (false, 0, None, vec![(cell_id([r[0].0, r[1].0, r[2].0]), fb.iter().map(tri_of).collect())]);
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
            let cap = sub.is_watertight();
            let mut st = ClipStats::default();
            let mut res = vec![];
            let (v0, mut v1, mut nopen) = (if cap { sub.volume() } else { 0.0 }, 0.0, 0);
            for iz in r[2].0..=r[2].1 {
                for iy in r[1].0..=r[1].1 {
                    for ix in r[0].0..=r[0].1 {
                        let idx = [ix, iy, iz];
                        let mut mm = sub.clone();
                        for ax in 0..3 {
                            let e = &edges[ax];
                            for (val, sign) in [(e[idx[ax]], 1.0), (e[idx[ax] + 1], -1.0)] {
                                if mn[b][ax] < val && val < mx[b][ax] && !mm.t.is_empty() {
                                    mm = mm.clip(ax, val, sign, cap, &mut st);
                                }
                            }
                        }
                        if !mm.t.is_empty() {
                            if cap {
                                v1 += mm.volume();
                                nopen += !mm.is_watertight() as usize;
                            }
                            let tris: Vec<Tri> = mm.t.iter().map(|t| t.map(|v| mm.v[v as usize].map(|x| x as f32))).collect();
                            res.push((cell_id(idx), tris));
                        }
                    }
                }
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
    log(&format!("cut check: {n_capped} closed elements capped, volume kept within {:.4}%, {open_pieces} cut pieces not closed; {} open elements cut without caps", 100.0 * max_dv, n_cut - n_capped));
    rep.insert("elements_cut".into(), json!(n_cut));
    rep.insert("cut_check".into(), json!({"capped": n_capped, "max_volume_error_pct": 100.0 * max_dv, "open_pieces": open_pieces, "uncapped": n_cut - n_capped, "open_cap_loops": open}));

    // ---- write parts and full model
    struct Part {
        name: String,
        cell: [usize; 3],
        id: usize,
        min: [f64; 3],
        size: [f64; 3],
        plate: usize,
    }
    let mut parts: Vec<Part> = vec![];
    let mut all: Vec<Tri> = vec![];
    for (k, c) in cells.iter().enumerate() {
        let id = cell_id(*c);
        let t = &piece_tris[id];
        if t.is_empty() {
            continue;
        }
        let name = format!("P{:02}_x{}y{}z{}", k + 1, c[0], c[1], c[2]);
        sink.put(&format!("parts/{name}.stl"), stl_bytes(t))?;
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for tri in t {
            for v in tri {
                for q in 0..3 {
                    lo[q] = lo[q].min(v[q] as f64);
                    hi[q] = hi[q].max(v[q] as f64);
                }
            }
        }
        all.extend_from_slice(t);
        parts.push(Part { name, cell: *c, id, min: lo.map(r1), size: [r1(hi[0] - lo[0]), r1(hi[1] - lo[1]), r1(hi[2] - lo[2])], plate: 0 });
    }
    sink.put("clean_full.stl", stl_bytes(&all))?;
    drop(all);

    // ---- plates
    let plate_objs = |parts: &[Part], pl: &[crate::split::Place], plate: usize| -> Vec<crate::threemf::Obj> {
        pl.iter().map(|pc| {
            let p = &parts[pc.piece];
            crate::threemf::Obj { name: p.name.clone(), tris: &piece_tris[p.id], min: p.min, size: p.size, x: pc.x + o.margin, y: pc.y + o.margin, rot: pc.rot, plate }
        }).collect()
    };
    let plates = pack_plates(&parts.iter().map(|p| (p.size[0], p.size[1])).collect::<Vec<_>>(), bx, by);
    for (pi, pl) in plates.iter().enumerate() {
        let mut tris: Vec<Tri> = vec![];
        for pc in pl {
            let p = &parts[pc.piece];
            let (ox, oy) = (pc.x + o.margin, pc.y + o.margin);
            for t in &piece_tris[p.id] {
                tris.push(t.map(|v| {
                    let q = [v[0] as f64 - p.min[0], v[1] as f64 - p.min[1], v[2] as f64 - p.min[2]];
                    let q = if pc.rot { [q[1], p.size[0] - q[0], q[2]] } else { q };
                    [(q[0] + ox) as f32, (q[1] + oy) as f32, q[2] as f32]
                }));
            }
        }
        sink.put(&format!("plates/plate_{:02}.stl", pi + 1), stl_bytes(&tris))?;
        if o.threemf {
            let objs = plate_objs(&parts, pl, pi + 1);
            sink.put(&format!("plates/plate_{:02}.3mf", pi + 1), crate::threemf::plate_3mf(&objs, &format!("{input_name} plate {}", pi + 1)))?;
        }
        for pc in pl {
            parts[pc.piece].plate = pi + 1;
        }
    }
    if o.threemf {
        let all: Vec<crate::threemf::Obj> = plates.iter().enumerate().flat_map(|(pi, pl)| plate_objs(&parts, pl, pi + 1)).collect();
        sink.put("all_plates_orca_bambu.3mf", crate::threemf::project_3mf(&all, plates.len(), o.bed, input_name))?;
        log(&format!("3MF: plates/plate_NN.3mf (any slicer) and all_plates_orca_bambu.3mf ({} plates, OrcaSlicer / Bambu Studio)", plates.len()));
    }
    rep.insert("plates".into(), json!(plates.len()));
    log(&format!("{} pieces on {} plate(s)", parts.len(), plates.len()));
    rep.insert("parts".into(), json!(parts.iter().map(|p| json!({
        "name": p.name, "cell": p.cell, "tris": piece_tris[p.id].len(), "min": p.min, "size": p.size, "plate": p.plate,
    })).collect::<Vec<_>>()));

    // ---- images
    let views: Vec<PieceView> = parts.iter().map(|p| PieceView {
        label: p.name.split('_').next().unwrap().to_string(),
        plate: p.plate,
        cell: p.cell,
        min: p.min,
        size: p.size,
        tris: &piece_tris[p.id],
    }).collect();
    sink.put("assembly.png", render::assembly_map(&views, size, o.scale).png())?;
    if o.exploded {
        sink.put("exploded.png", render::exploded_view(&views, o.labels).png())?;
        log("exploded view: exploded.png");
    }
    let rep = Value::Object(rep);
    sink.put("report.json", report_bytes(&rep))?;
    Ok(rep)
}

pub fn report_bytes(v: &Value) -> Vec<u8> {
    use serde::Serialize;
    let mut out = vec![];
    let fmt = serde_json::ser::PrettyFormatter::with_indent(b" ");
    let mut ser = serde_json::Serializer::with_formatter(&mut out, fmt);
    v.serialize(&mut ser).unwrap();
    out.push(b'\n');
    out
}

/// Two passes over a byte source (bounds, then weld). `pass` must feed the
/// whole file to the callback, in order, each time it is called.
pub fn load(size: u64, pass: &mut dyn FnMut(&mut dyn FnMut(&[u8])) -> Result<(), String>) -> Result<Mesh, String> {
    let mut rd = StlReader::new(size);
    let mut bd = Bounds::default();
    pass(&mut |c| rd.feed(c, &mut |t| bd.add(t)))?;
    rd.finish(&mut |t| bd.add(t));
    let n = rd.n_tris as usize;
    if n == 0 {
        return Err("no triangles found (is this an STL file?)".into());
    }
    let mut w = Welder::new(&bd, n);
    let mut rd = StlReader::new(size);
    pass(&mut |c| rd.feed(c, &mut |t| w.add(t)))?;
    rd.finish(&mut |t| w.add(t));
    Ok(w.finish())
}
