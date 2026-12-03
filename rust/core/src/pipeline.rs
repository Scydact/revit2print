//! Full revit2print pipeline: clean, scale, split, write. Mirrors main() in
//! revit2print.py; output names and report.json keys are the same.

use crate::cut::{ClipStats, Sub};
use crate::render::{self, g, PieceView};
use crate::split::{count, find_slabs, floor_cuts, pack_plates, plan_cuts, slab_elements, Slab};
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
    /// output scale denominator; 0 = the scale the file is already at (see from_scale)
    pub scale: f64,
    /// the STL is already a scale model in mm at 1:N: it is scaled back to real size
    /// first, so every step works on the real building. 0 = detect (units auto only).
    pub from_scale: f64,
    /// UIs: the user has not set a scale for this file, so a scale model keeps its own
    pub scale_from_file: bool,
    /// write preview.png: the cleaned model at print size with a scale bar and the bed
    pub preview: bool,
    /// plan rotation about Z before cutting, degrees: None = auto (align the main walls
    /// with X and Y), Some(0) = off, Some(a) = turn the model by a (counterclockwise)
    pub plan_angle: Option<f64>,
    /// plate optimisation: each piece printed in the pose that needs the fewest supports
    /// (upright unless clearly better), plates packed by height with max-rects
    pub optimise_plates: bool,
    /// overhang limit for plate optimisation, degrees from vertical
    pub overhang_deg: f64,
    /// the piece name printed one layer high on the plate in front of each piece (3MF only)
    pub plate_labels: bool,
    /// plate optimisation may lay pieces down (fewer supports); false keeps them all
    /// upright (fewest plates)
    pub lay_down: bool,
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
    /// split by floor: 0 off, N = one piece per N storeys (X/Y bed splitting still applies)
    pub floors: usize,
    /// floor cuts at slab tops instead of slab undersides
    pub floor_cut_top: bool,
    /// real printer (Orca preset or model name): sets the bed from its profile and
    /// enables all_plates_orca_bambu.3mf. None: generic `bed`, no all-plates file.
    pub printer: Option<String>,
    pub seed: u64,
    /// refuse a full run whose cut grid has more cells than this (0 = no limit);
    /// a dry run still reports the count. Guards against e.g. 1:1 on a whole building.
    pub max_pieces: usize,
    /// floating slivers under a cut: attach to the piece above (default), drop or keep
    pub slivers: crate::sliver::SliverMode,
}

/// Default for `Opts::max_pieces`.
pub const MAX_PIECES: usize = 5000;

impl Default for Opts {
    fn default() -> Self {
        Opts {
            scale: 100.0,
            from_scale: 0.0,
            scale_from_file: false,
            preview: true,
            plan_angle: None,
            optimise_plates: false,
            overhang_deg: 45.0,
            plate_labels: false,
            lay_down: true,
            bed: BEDS[0].1,
            units: "auto".into(),
            margin: DEFAULT_MARGIN,
            threshold: 0.04,
            min_feature: 0.4,
            keep_interior: false,
            no_rotate: false,
            dry_run: false,
            exploded: true,
            labels: true,
            threemf: true,
            floors: 0,
            floor_cut_top: false,
            printer: None,
            seed: 0,
            max_pieces: MAX_PIECES,
            slivers: crate::sliver::SliverMode::Attach,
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
    /// units and from-scale options this analysis was made for ("auto", "m", ...; 0 = detect)
    pub units_opt: String,
    pub from_opt: f64,
    pub unit: String,
    pub why: String,
    /// the file was a scale model at 1:from_scale (0: a real-size export)
    pub from_scale: f64,
    factor: f64,
    seed: u64,
}

impl Prepared {
    /// Weld result in export units -> metres, elements, stairs (no visibility yet).
    /// `from_opt` > 0: the file is a scale model in mm at 1:from_opt. `name` (file
    /// name) can carry that scale ("..._1-200.stl") for the auto guess.
    pub fn new(mut m: Mesh, units_opt: &str, from_opt: f64, name: &str, seed: u64, log: &mut dyn FnMut(&str)) -> Result<Prepared, String> {
        if m.f.is_empty() {
            return Err("the STL has no triangles".into());
        }
        if !(from_opt.is_finite() && from_opt >= 0.0) {
            return Err(format!("file scale 1:{from_opt} is not valid"));
        }
        log(&format!("triangles {}", m.f.len()));
        let (unit, why, from_scale) = if from_opt > 0.0 {
            ("mm".to_string(), format!("given: a model already at print size, 1:{}", g(from_opt)), from_opt)
        } else if units_opt == "auto" {
            match guess_units(&m, name) {
                Guess::Unit(u, w) => (u.to_string(), w, 0.0),
                Guess::Prescaled(k, w) => ("mm".to_string(), w, k),
            }
        } else {
            unit_factor(units_opt).ok_or(format!("unknown units {units_opt}"))?;
            (units_opt.to_string(), "given".to_string(), 0.0)
        };
        // a scale model is scaled back to the real building: every later step
        // (stairs, exterior, thin elements, floors) then works in real metres
        let factor = unit_factor(&unit).unwrap() * if from_scale > 0.0 { from_scale } else { 1.0 };
        m.scale(factor as f32);
        log(&format!("units: {unit} ({why})"));
        if from_scale > 0.0 {
            log(&format!("scale model at 1:{}: scaled back to real size", g(from_scale)));
        }
        let starts = split_elements(&m);
        log(&format!("elements {}", starts.len() - 1));
        let stairs = find_stairs(&m, &starts);
        Ok(Prepared { mesh: m, starts, stairs, scores: None, units_opt: units_opt.to_string(), from_opt, unit, why, from_scale, factor, seed })
    }

    /// Redo the analysis for another units or file-scale choice (mesh is scaled back to export units first).
    fn change_units(self, units_opt: &str, from_opt: f64, name: &str, log: &mut dyn FnMut(&str)) -> Result<Prepared, String> {
        let mut m = self.mesh;
        m.scale((1.0 / self.factor) as f32);
        log("export units or file scale changed: redoing the analysis");
        Prepared::new(m, units_opt, from_opt, name, self.seed, log)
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
        let (l, h, ww) = cut_intervals(&q, f, est, &mn, &mx, &w, ax, bed[ax]);
        let (c, _) = plan_cuts(&l, &h, size[ax], bed[ax], &ww);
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
    let sizes: Vec<(f64, f64)> = boxes.iter().filter(|b| b.0[0].is_finite()).map(|b| ((b.1[0] - b.0[0]).max(0.0), (b.1[1] - b.0[1]).max(0.0))).collect();
    let area: f64 = sizes.iter().map(|s| s.0 * s.1).sum();
    Some((sizes.len(), pack_plates(&sizes, bed[0], bed[1]).len(), area))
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
    let mut a = 0.0;
    if r.angle_deg.abs() < 0.05 {
        log(&format!("plan rotation: main walls at {:.2} deg ({how}): already aligned", r.angle_deg));
    } else if !agree {
        log(&format!("plan rotation: main walls at {:.2} deg ({how}): not turned, walls disagree", r.angle_deg));
    } else {
        let (e0, e1) = (layout_estimate(pv, f, est, zcuts, 0.0, s, bed, no_rotate), layout_estimate(pv, f, est, zcuts, turn, s, bed, no_rotate));
        // fewer plates, then fewer pieces; on a tie, the smaller total of piece footprints
        // (boxes that pack tighter); a 1% margin keeps the model as exported when it is close
        let better = match (e0, e1) {
            (Some((p0, l0, a0)), Some((p1, l1, a1))) => (l1, p1) < (l0, p0) || ((l1, p1) == (l0, p0) && a1 < 0.99 * a0),
            _ => true,
        };
        let est_txt = |e: Option<(usize, usize, f64)>| e.map_or("?".to_string(), |(p, l, a)| format!("{p} pieces on {l} plates ({:.0} cm2 of piece boxes)", a / 100.0));
        log(&format!("plan rotation: main walls at {:.2} deg ({how}); estimate turned {:.2} deg: {}, as exported: {}: {}",
            r.angle_deg, turn, est_txt(e1), est_txt(e0), if better { "turned" } else { "not turned" }));
        if let (Some(x), Some(y)) = (e0, e1) {
            j["estimate_as_exported"] = json!({"pieces": x.0, "plates": x.1, "box_cm2": (x.2 / 100.0).round()});
            j["estimate_turned"] = json!({"pieces": y.0, "plates": y.1, "box_cm2": (y.2 / 100.0).round()});
        }
        if better {
            a = turn;
        }
    }
    j["deg"] = json!((a * 100.0).round() / 100.0);
    (a, j)
}

/// Run everything on a welded mesh in its export units.
/// `log` gets one human-readable line per step.
pub fn run(m: Mesh, input_name: &str, o: &Opts, sink: &mut dyn Sink, log: &mut dyn FnMut(&str)) -> Result<Value, String> {
    let mut p = Some(Prepared::new(m, &o.units, o.from_scale, input_name, o.seed, log)?);
    run_prepared(&mut p, input_name, o, sink, log)
}

/// Run on a cached analysis (updated in place if the units option changed).
pub fn run_prepared(prep: &mut Option<Prepared>, input_name: &str, o: &Opts, sink: &mut dyn Sink, log: &mut dyn FnMut(&str)) -> Result<Value, String> {
    if !(o.scale.is_finite() && o.scale >= 0.0) {
        return Err(format!("scale 1:{} is not valid: use a positive number, e.g. 1 for 1:1 or 75 for 1:75", o.scale));
    }
    let prn = o.printer.as_deref().map(crate::printers::find).transpose()?;
    let (bed, origin) = match prn {
        Some(p) => {
            let (b, org) = p.usable();
            log(&format!("printer: {} ({}), usable bed {} x {} x {} mm", p.model, p.name, g(b[0]), g(b[1]), g(b[2])));
            (b, org)
        }
        None => (o.bed, [0.0, 0.0]),
    };
    let (bx, by, bz) = (bed[0] - 2.0 * o.margin, bed[1] - 2.0 * o.margin, bed[2]);
    // plate labels need a strip in front of each piece: cut and pose for a shallower bed
    let by_cut = if o.plate_labels && o.threemf { by - crate::plates::LABEL_STRIP } else { by };
    if bx <= 10.0 || by_cut <= 10.0 {
        return Err("bed minus margins is too small".into());
    }
    if prep.as_ref().is_some_and(|p| p.units_opt != o.units || p.from_opt != o.from_scale) {
        let p = prep.take().unwrap();
        *prep = Some(p.change_units(&o.units, o.from_scale, input_name, log)?);
    }
    let p = prep.as_mut().ok_or("load the STL first")?;
    // scale 0 = keep the size of a scale model
    let resolved;
    let o = if o.scale == 0.0 || p.from_scale > 0.0 {
        let sc = if o.scale > 0.0 && !(o.scale_from_file && p.from_scale > 0.0) { o.scale } else { p.from_scale };
        if sc <= 0.0 {
            return Err("choose a scale: the file is a real-size export, not a scale model".into());
        }
        if p.from_scale > 0.0 {
            let r = p.from_scale / sc;
            log(&format!("file at 1:{}, output at 1:{}: {}", g(p.from_scale), g(sc),
                if (r - 1.0).abs() < 1e-9 { "same size".to_string() } else { format!("{} x its size", g((r * 1000.0).round() / 1000.0)) }));
        }
        resolved = Opts { scale: sc, ..o.clone() };
        &resolved
    } else {
        o
    };
    let n0 = p.mesh.f.len();
    let mut rep = Map::new();
    rep.insert("input".into(), json!(input_name));
    rep.insert("scale".into(), json!(format!("1:{}", g(o.scale))));
    if let Some(p) = prn {
        rep.insert("printer".into(), json!(p.name));
    }
    rep.insert("bed_mm".into(), json!(bed.map(num)));
    rep.insert("margin_mm".into(), json!(o.margin));
    rep.insert("engine".into(), json!(format!("rust {}", env!("CARGO_PKG_VERSION"))));
    rep.insert("units".into(), json!({"unit": p.unit, "reason": p.why}));
    if p.from_scale > 0.0 {
        rep.insert("from_scale".into(), json!(num(p.from_scale)));
    }
    let nc = p.starts.len() - 1;
    let p_from = p.from_scale;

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
    let nk = kept.len();
    log(&format!("kept {nk} elements, {} / {n0} triangles{}", f.len(), if n_degen > 0 { format!(" ({n_degen} zero-area triangles dropped)") } else { String::new() }));
    rep.insert("clean".into(), json!({"elements_in": nc, "stairs_kept": stairs.len(), "thin_dropped": thin_dropped,
        "elements_out": nk, "triangles_out": f.len(), "triangles_in": n0}));

    // ---- 2. plan rotation about Z: cuts and bed fit follow the building's own axes;
    // floors and walls stay level and plumb (Z is never tilted)
    // floor cuts (model mm from the base) for the layout estimate; Z is the same either way
    let zcuts: Option<Vec<f64>> = slabs_m.as_ref().map(|sl| {
        let z0 = pv.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
        let h = (pv.iter().map(|p| p[2]).fold(f64::NEG_INFINITY, f64::max) - z0) * s;
        let slabs: Vec<Slab> = sl.iter().map(|x| Slab { under: x.under.map(|z| (z - z0) * s), top: (x.top - z0) * s }).collect();
        floor_cuts(&slabs, h, 1000.0 / o.scale, o.floors, !o.floor_cut_top).0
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
    }
    rep.insert("rotated_90".into(), json!(rot));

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
    let w: Vec<f64> = (0..nk).map(|b| 1.0 + (est[b + 1] - est[b]) as f64 / 5000.0).collect();
    let mpm = 1000.0 / o.scale;
    // floor mode: storey cuts in z (each storey stack taller than the bed gets extra z cuts)
    let fl = if let Some(sl) = &slabs_m {
        // metres -> model mm, relative to the base of the kept model
        let slabs: Vec<Slab> = sl.iter().map(|x| Slab { under: x.under.map(|z| (z - base[2]) * s), top: (x.top - base[2]) * s }).collect();
        let (fc, notes) = floor_cuts(&slabs, size[2], mpm, o.floors, !o.floor_cut_top);
        for n in &notes {
            log(n);
        }
        log(&format!("floors: {} slab(s) found (tops at [{}] mm); {} floor cut(s) {} slab {}, every {} storey(s)",
            slabs.len(), slabs.iter().map(|s| format!("{:.1}", s.top)).collect::<Vec<_>>().join(", "), fc.len(),
            if o.floor_cut_top { "on" } else { "under" }, if o.floor_cut_top { "tops" } else { "undersides" }, o.floors));
        if fc.is_empty() {
            log("floors: no floor levels found, splitting by bed size only");
        }
        rep.insert("floors".into(), json!({"every": o.floors, "cut_at": if o.floor_cut_top { "slab top" } else { "slab underside" },
            "slabs_mm": slabs.iter().map(|s| json!({"underside": s.under.map(r1), "top": r1(s.top)})).collect::<Vec<_>>(),
            "floor_cuts_mm": fc.iter().map(|&z| r1(z)).collect::<Vec<_>>()}));
        Some(fc)
    } else {
        None
    };

    let mut scales = vec![50.0, 75.0, 100.0, 125.0, 150.0, 200.0, 250.0, 300.0];
    if !scales.contains(&o.scale) {
        scales.push(o.scale);
    }
    scales.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut tbl = Map::new();
    for sc in &scales {
        let r = o.scale / sc;
        let sz = size.map(|x| x * r);
        let n = match &fl {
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
        log(&format!("warning: {m}"));
        sink.put("report.json", report_bytes(&Value::Object(rep.clone())))?;
        log("dry run, report written (cuts not planned)");
        return Ok(Value::Object(rep));
    }
    rep.insert("pieces_by_scale".into(), Value::Object(tbl));

    let mut cuts: Vec<Vec<f64>> = vec![];
    let mut cuts_j = Map::new();
    for (ax, bm, name) in [(0, bx, "x"), (1, by_cut, "y"), (2, bz, "z")] {
        let (lo, hi, w) = cut_intervals(&pv, &f, &est, &mn, &mx, &w, ax, bm);
        let (c, cost) = match (&fl, ax) {
            (Some(fc), 2) => {
                // floor cuts, plus the fewest-crossing cuts inside any stack taller than the bed
                let mut e = vec![0.0];
                e.extend(fc);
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
    let lay: Vec<[Vec<f64>; 2]> = whole.iter().map(|w| if w.is_some() { [vec![0.0, size[0]], vec![0.0, size[1]]] } else { [edges[0].clone(), edges[1].clone()] }).collect();
    let nxy: Vec<(usize, usize)> = lay.iter().map(|l| (l[0].len() - 1, l[1].len() - 1)).collect();
    let mut base = vec![0usize; ncz + 1];
    for iz in 0..ncz {
        base[iz + 1] = base[iz] + nxy[iz].0 * nxy[iz].1;
    }
    let cells: Vec<[usize; 3]> = (0..ncz).flat_map(|iz| {
        let (nx, ny) = nxy[iz];
        (0..ny).flat_map(move |iy| (0..nx).map(move |ix| [ix, iy, iz]))
    }).collect();
    let cell_id = |c: [usize; 3]| base[c[2]] + c[0] + nxy[c[2]].0 * c[1];
    rep.insert("pieces".into(), json!(cells.len()));
    if o.dry_run {
        sink.put("report.json", report_bytes(&Value::Object(rep.clone())))?;
        log("dry run, report written");
        return Ok(Value::Object(rep));
    }

    let tol = 0.05;
    let cell_range = |e: &Vec<f64>, lo: f64, hi: f64| -> (usize, usize) {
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
            let rz = cell_range(&edges[2], mn[b][2], mx[b][2]);
            let rs: Vec<(usize, (usize, usize), (usize, usize))> = (rz.0..=rz.1)
                .map(|iz| (iz, cell_range(&lay[iz][0], mn[b][0], mx[b][0]), cell_range(&lay[iz][1], mn[b][1], mx[b][1]))).collect();
            let fb = &f[est[b]..est[b + 1]];
            if rs.len() == 1 && rs[0].1 .0 == rs[0].1 .1 && rs[0].2 .0 == rs[0].2 .1 {
                return (false, 0, None, vec![(cell_id([rs[0].1 .0, rs[0].2 .0, rs[0].0]), fb.iter().map(tri_of).collect())]);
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
            let corpus = std::env::var("R2P_CORPUS").ok();
            let mut seq = String::new();
            for &(iz, rx, ry) in &rs {
                for iy in ry.0..=ry.1 {
                    for ix in rx.0..=rx.1 {
                        let idx = [ix, iy, iz];
                        let mut mm = sub.clone();
                        if corpus.is_some() {
                            seq.push_str("p\n");
                        }
                        for ax in 0..3 {
                            let e = if ax == 2 { &edges[2] } else { &lay[iz][ax] };
                            for (val, sign) in [(e[idx[ax]], 1.0), (e[idx[ax] + 1], -1.0)] {
                                if mn[b][ax] + tol < val && val < mx[b][ax] - tol && !mm.t.is_empty() {
                                    mm = mm.clip(ax, val, sign, cap, &mut st);
                                    if corpus.is_some() {
                                        seq.push_str(&format!("c {ax} {val:.17} {sign}\n"));
                                    }
                                }
                            }
                        }
                        if !mm.t.is_empty() {
                            if cap {
                                v1 += mm.volume();
                                nopen += !mm.is_closed() as usize;
                            }
                            let tris: Vec<Tri> = mm.t.iter().map(|t| t.map(|v| mm.v[v as usize].map(|x| x as f32))).collect();
                            res.push((cell_id(idx), tris));
                        }
                    }
                }
            }
            // debug: R2P_CORPUS=DIR dumps every capped element with its cuts, for
            // core/examples/corpus.rs (replays them with the current clip code)
            if let (true, Some(dir)) = (cap, &corpus) {
                let body = sub.v.iter().map(|p| format!("{:.17} {:.17} {:.17}\n", p[0], p[1], p[2])).collect::<String>()
                    + &sub.t.iter().map(|t| format!("t {} {} {}\n", t[0], t[1], t[2])).collect::<String>() + &seq;
                let _ = std::fs::write(format!("{dir}/e{b:05}_{}.txt", if nopen > 0 { "bad" } else { "ok" }), body);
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

    // ---- floating slivers: bodies hanging from the piece above, touching only the cut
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
            log(&format!("warning: {n} floating sliver(s) under the cuts (up to {:.1} mm tall, {:.1} mm long; beam drops or soffits below a slab): {what}. \
                Setting: Floating slivers (CLI --slivers attach|drop|keep)", max_h, max_w));
            rep.insert("slivers".into(), json!({"found": n, "mode": o.slivers.name(), "attached": attached,
                "dropped": if o.slivers == SliverMode::Drop { n } else { dropped }, "kept": if o.slivers == SliverMode::Keep { n } else { 0 },
                "max_height_mm": r1(max_h), "max_length_mm": r1(max_w)}));
        }
    }

    // ---- write parts and full model
    struct Part {
        name: String,
        cell: [usize; 3],
        id: usize,
        min: [f64; 3],
        size: [f64; 3],
        plate: usize,
        /// print pose (plate optimisation) and support areas, mm2: (chosen, upright)
        pose: crate::plates::Pose,
        support: (f64, f64),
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
        parts.push(Part { name, cell: *c, id, min: lo.map(r1), size: [r1(hi[0] - lo[0]), r1(hi[1] - lo[1]), r1(hi[2] - lo[2])], plate: 0,
            pose: crate::plates::Pose::Upright, support: (0.0, 0.0) });
    }
    sink.put("clean_full.stl", stl_bytes(&all))?;
    drop(all);

    // ---- plates: print triangles (posed when optimising), their min corner and size
    let mut print_tris: Vec<Vec<Tri>> = vec![];
    let mut print_box: Vec<([f64; 3], [f64; 3])> = vec![];
    // whole levels that only fit turned in plan are turned before posing and packing
    let base_tris: Vec<Vec<Tri>> = parts.iter().map(|p| match whole[p.cell[2]] {
        Some(a) if a != 0.0 => crate::plates::turned(&piece_tris[p.id], a),
        _ => piece_tris[p.id].clone(),
    }).collect();
    let base_size: Vec<[f64; 3]> = base_tris.iter().map(|t| {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for v in t.iter().flatten() {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k] as f64);
                hi[k] = hi[k].max(v[k] as f64);
            }
        }
        [0, 1, 2].map(|k| hi[k] - lo[k])
    }).collect();
    if o.optimise_plates {
        let picks: Vec<_> = base_tris.par_iter().map(|t| {
            let up = crate::plates::pose_stats(t, crate::plates::Pose::Upright, o.overhang_deg);
            if o.lay_down { crate::plates::choose_pose(t, [bx, by_cut, bz], o.overhang_deg) } else { (up, up) }
        }).collect();
        let (mut n_turned, mut s_up, mut s_best) = (0, 0.0, 0.0);
        for (p, (best, up)) in parts.iter_mut().zip(&picks) {
            p.pose = best.pose;
            p.support = (best.support, up.support);
            n_turned += (best.pose != crate::plates::Pose::Upright) as usize;
            s_up += up.support;
            s_best += best.support;
        }
        for (p, t) in parts.iter().zip(&base_tris) {
            print_tris.push(crate::plates::posed(t, p.pose));
        }
        log(&format!("plate optimisation: {n_turned} of {} pieces turned to need less support; overhangs over {} deg: {:.0} cm2 upright, {:.0} cm2 as printed",
            parts.len(), g(o.overhang_deg), s_up / 100.0, s_best / 100.0));
        rep.insert("plate_optimisation".into(), json!({"overhang_deg": o.overhang_deg, "lay_down": o.lay_down, "pieces_turned": n_turned,
            "support_cm2_upright": (s_up / 10.0).round() / 10.0, "support_cm2_printed": (s_best / 10.0).round() / 10.0}));
    } else {
        print_tris = base_tris;
    }
    // exact bounds (not the rounded report sizes): a turned piece is placed by its size
    for t in &print_tris {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for tri in t {
            for v in tri {
                for k in 0..3 {
                    lo[k] = lo[k].min(v[k] as f64);
                    hi[k] = hi[k].max(v[k] as f64);
                }
            }
        }
        print_box.push((lo, [0, 1, 2].map(|k| hi[k] - lo[k])));
    }
    // plate labels (3MF only): the piece name, one layer high, in a free spot inside the
    // piece's own box seen from above (an L, a courtyard, the corners of a turned level),
    // else in a strip in front of the piece that the packer keeps free; else none
    use crate::plates::{label_tris, LABEL_STRIP};
    struct Lab {
        tris: Vec<Tri>,
        size: [f64; 2],
        /// Some(spot from the piece box's min corner) inside the box; None: strip in front
        spot: Option<(f64, f64)>,
    }
    let labels: Vec<Option<Lab>> = parts.par_iter().zip(&print_tris).zip(&print_box).map(|((p, pt), b)| {
        if !(o.plate_labels && o.threemf) {
            return None;
        }
        let (t, ls) = label_tris(p.name.split('_').next().unwrap());
        if let Some((sx, sy, turned)) = crate::plates::label_spot(pt, ls) {
            if !turned {
                return Some(Lab { tris: t, size: ls, spot: Some((sx, sy)) });
            }
            // text turned 90 degrees, moved back to the origin
            let t = crate::plates::turned(&t, 90.0);
            let (mx, my) = t.iter().flatten().fold((f32::INFINITY, f32::INFINITY), |a, v| (a.0.min(v[0]), a.1.min(v[1])));
            let t: Vec<Tri> = t.iter().map(|q| q.map(|v| [v[0] - mx, v[1] - my, v[2]])).collect();
            return Some(Lab { tris: t, size: [ls[1], ls[0]], spot: Some((sx, sy)) });
        }
        let (w, d) = (b.1[0].max(ls[0]), b.1[1] + LABEL_STRIP);
        ((w <= bx && d <= by) || (d <= bx && w <= by)).then_some(Lab { tris: t, size: ls, spot: None })
    }).collect();
    if o.plate_labels && o.threemf {
        let n = labels.iter().filter(|l| l.is_some()).count();
        let inside = labels.iter().flatten().filter(|l| l.spot.is_some()).count();
        log(&format!("plate labels: {n} of {} pieces labelled on the plate (3MF), {inside} inside the piece's own box, {} in a strip in front{}", parts.len(), n - inside,
            if n < parts.len() { "; the others leave no room for a label" } else { "" }));
        rep.insert("plate_labels".into(), json!({"labelled": n, "pieces": parts.len(), "inside": inside}));
    }
    // footprint the packer reserves: the piece, plus the label strip in front when used
    let item: Vec<(f64, f64, f64)> = print_box.iter().zip(&labels).map(|(b, l)| match l {
        Some(Lab { spot: None, size, .. }) => (b.1[0].max(size[0]), b.1[1] + LABEL_STRIP, b.1[2]),
        _ => (b.1[0], b.1[1], b.1[2]),
    }).collect();
    let mut plates = if o.optimise_plates {
        let pl = crate::plates::pack_by_height(&item, bx, by, 5.0);
        // the same packer with every piece upright, so the support / plates trade-off is visible
        let up = crate::plates::pack_by_height(&base_size.iter().zip(&labels).map(|(p, l)| match l {
            Some(Lab { spot: None, size, .. }) => (p[0].max(size[0]), p[1] + LABEL_STRIP, p[2]),
            _ => (p[0], p[1], p[2]),
        }).collect::<Vec<_>>(), bx, by, 5.0).len();
        if let Some(j) = rep.get_mut("plate_optimisation") {
            j["plates"] = json!(pl.len());
            j["plates_all_upright"] = json!(up);
        }
        if up != pl.len() {
            log(&format!("plate optimisation: {} plates as posed; all upright would need {up} (with more supports; --keep-upright)", pl.len()));
        }
        pl
    } else {
        pack_plates(&item.iter().map(|i| (i.0, i.1)).collect::<Vec<_>>(), bx, by)
    };
    // outline packing: each piece's shadow from above (label included) packed on plate
    // bitmaps, quarter turns allowed; used when it needs fewer plates than the boxes
    let (mut print_tris, mut print_box, mut labels) = (print_tris, print_box, labels);
    {
        let items: Vec<(Vec<Tri>, f64)> = print_tris.iter().zip(&print_box).zip(&labels).map(|((t, b), l)| {
            let off = |dy: f64| move |q: &Tri| q.map(|v| [v[0] - b.0[0] as f32, v[1] - b.0[1] as f32 + dy as f32, v[2] - b.0[2] as f32]);
            let mut it: Vec<Tri> = match l {
                Some(Lab { spot: None, .. }) => t.iter().map(off(LABEL_STRIP)).collect(),
                _ => t.iter().map(off(0.0)).collect(),
            };
            match l {
                Some(Lab { spot: Some((sx, sy)), tris, .. }) => it.extend(tris.iter().map(|q| q.map(|v| [v[0] + *sx as f32, v[1] + *sy as f32, v[2]]))),
                Some(Lab { spot: None, tris, .. }) => it.extend(tris.iter().cloned()),
                None => {}
            }
            (it, b.1[2])
        }).collect();
        let nested = crate::nest::nest(&items, bx, by, 5.0);
        log(&format!("plate packing: {} plates by outline, {} by boxes", nested.len(), plates.len()));
        rep.insert("packing".into(), json!({"by_outline": nested.len(), "by_boxes": plates.len(),
            "used": if nested.len() < plates.len() { "outline" } else { "boxes" }}));
        if nested.len() < plates.len() {
            let mut new_plates = vec![];
            for pl in &nested {
                let mut v = vec![];
                for &(i, x, y, k) in pl {
                    // turn piece and label together, then split them again
                    let n = print_tris[i].len();
                    let all = crate::nest::quarter(&items[i].0, k);
                    let (pt, lt) = (all[..n].to_vec(), all[n..].to_vec());
                    let mut hi = [0f64; 3];
                    for q in all.iter().flatten() {
                        for d in 0..3 {
                            hi[d] = hi[d].max(q[d] as f64);
                        }
                    }
                    print_tris[i] = pt;
                    print_box[i] = ([0.0; 3], hi);
                    if let Some(l) = labels[i].as_mut() {
                        l.tris = lt;
                        l.spot = Some((0.0, 0.0));
                    }
                    v.push(crate::split::Place { piece: i, x, y, rot: false });
                }
                new_plates.push(v);
            }
            plates = new_plates;
        }
    }
    // bed position of the piece and of its label for a placement (a turned item turns its
    // label with it)
    let place = |pc: &crate::split::Place| -> ((f64, f64), Option<(f64, f64)>) {
        let (x, y) = (pc.x + o.margin + origin[0], pc.y + o.margin + origin[1]);
        let w = print_box[pc.piece].1[0];
        match &labels[pc.piece] {
            None => ((x, y), None),
            Some(Lab { spot: Some((sx, sy)), size, .. }) => {
                if pc.rot {
                    ((x, y), Some((x + sy, y + w - sx - size[0])))
                } else {
                    ((x, y), Some((x + sx, y + sy)))
                }
            }
            Some(Lab { spot: None, size, .. }) => {
                let iw = item[pc.piece].0;
                if pc.rot {
                    ((x + LABEL_STRIP, y + iw - w), Some((x, y + iw - size[0])))
                } else {
                    ((x, y + LABEL_STRIP), Some((x, y)))
                }
            }
        }
    };
    let plate_objs = |parts: &[Part], pl: &[crate::split::Place], plate: usize, sh: (f64, f64)| -> Vec<crate::threemf::Obj> {
        pl.iter().flat_map(|pc| {
            let p = &parts[pc.piece];
            let (mn, sz) = print_box[pc.piece];
            let ((px, py), lab) = place(pc);
            let ((px, py), lab) = ((px + sh.0, py + sh.1), lab.map(|(lx, ly)| (lx + sh.0, ly + sh.1)));
            let mut v = vec![crate::threemf::Obj { name: p.name.clone(), tris: &print_tris[pc.piece], min: mn, size: sz, x: px, y: py, rot: pc.rot, plate }];
            if let (Some((lx, ly)), Some(l)) = (lab, &labels[pc.piece]) {
                v.push(crate::threemf::Obj { name: format!("{} label", p.name.split('_').next().unwrap()), tris: &l.tris, min: [0.0; 3],
                    size: [l.size[0], l.size[1], crate::plates::LABEL_H], x: lx, y: ly, rot: pc.rot, plate });
            }
            v
        }).collect()
    };
    let mut edge: Vec<(usize, f64)> = vec![];
    // each plate's pieces are centred in the free bed, away from the edges where they can be
    let mut shift: Vec<(f64, f64)> = vec![];
    for (pi, pl) in plates.iter().enumerate() {
        let mut tris: Vec<Tri> = vec![];
        for pc in pl {
            let (mn, sz) = print_box[pc.piece];
            let ((ox, oy), _) = place(pc);
            for t in &print_tris[pc.piece] {
                tris.push(t.map(|v| {
                    let q = [v[0] as f64 - mn[0], v[1] as f64 - mn[1], v[2] as f64 - mn[2]];
                    let q = if pc.rot { [q[1], sz[0] - q[0], q[2]] } else { q };
                    [(q[0] + ox) as f32, (q[1] + oy) as f32, q[2] as f32]
                }));
            }
        }
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for v in tris.iter().flatten() {
            for d in 0..2 {
                lo[d] = lo[d].min(v[d] as f64);
                hi[d] = hi[d].max(v[d] as f64);
            }
        }
        // labels in a strip in front of a piece lie outside it
        for pc in pl {
            if let (((_, _), Some((lx, ly))), Some(l)) = (place(pc), &labels[pc.piece]) {
                let (w, d) = if pc.rot { (l.size[1], l.size[0]) } else { (l.size[0], l.size[1]) };
                lo = [lo[0].min(lx), lo[1].min(ly)];
                hi = [hi[0].max(lx + w), hi[1].max(ly + d)];
            }
        }
        // half the slack on each side; never past the margin it was packed in
        let sh: Vec<f64> = (0..2).map(|d| (((origin[d] + bed[d] - hi[d]) - (lo[d] - origin[d])) / 2.0).max(0.0)).collect();
        for v in tris.iter_mut().flatten() {
            v[0] += sh[0] as f32;
            v[1] += sh[1] as f32;
        }
        shift.push((sh[0], sh[1]));
        // distance from the plate's pieces to the usable bed edge
        let (lo, hi) = ([lo[0] + sh[0], lo[1] + sh[1]], [hi[0] + sh[0], hi[1] + sh[1]]);
        let e = (lo[0] - origin[0]).min(lo[1] - origin[1]).min(origin[0] + bed[0] - hi[0]).min(origin[1] + bed[1] - hi[1]);
        if e < EDGE_SAFE - 0.05 {
            edge.push((pi + 1, e));
        }
        sink.put(&format!("plates/plate_{:02}.stl", pi + 1), stl_bytes(&tris))?;
        if o.threemf {
            let objs = plate_objs(&parts, pl, pi + 1, shift[pi]);
            sink.put(&format!("plates/plate_{:02}.3mf", pi + 1), crate::threemf::plate_3mf(&objs, &format!("{input_name} plate {}", pi + 1)))?;
        }
        for pc in pl {
            parts[pc.piece].plate = pi + 1;
        }
    }
    if !edge.is_empty() {
        let min = edge.iter().map(|e| e.1).fold(f64::MAX, f64::min).max(0.0);
        let list: Vec<String> = edge.iter().map(|e| e.0.to_string()).collect();
        let m = format!("pieces on {} of {} plates (plate {}) come within {:.1} mm of the bed edge: in the slicer use a brim \
            of at most {:.1} mm, or none, or set the brim margin to {} mm (CLI --margin {}), which may split more pieces",
            edge.len(), plates.len(), list.join(", "), min, min, g(EDGE_SAFE), g(EDGE_SAFE));
        log(&format!("warning: {m}"));
        rep.insert("edge_warning".into(), json!({"plates": edge.iter().map(|e| e.0).collect::<Vec<_>>(), "min_edge_mm": r1(min), "message": m}));
    }
    if let (true, Some(p)) = (o.threemf, prn) {
        // slicers crash on projects with more than MAX_PLATES plates: split
        let max = crate::threemf::MAX_PLATES;
        let mut names = vec![];
        for (ci, chunk) in plates.chunks(max).enumerate() {
            let first = ci * max + 1;
            let objs: Vec<crate::threemf::Obj> = chunk.iter().enumerate().flat_map(|(pi, pl)| plate_objs(&parts, pl, pi + 1, shift[ci * max + pi])).collect();
            let name = if plates.len() <= max {
                "all_plates_orca_bambu.3mf".to_string()
            } else {
                format!("all_plates_orca_bambu_{:02}-{:02}.3mf", first, first + chunk.len() - 1)
            };
            sink.put(&name, crate::threemf::project_3mf(&objs, chunk.len(), first, p, input_name))?;
            names.push(name);
        }
        log(&format!("3MF: plates/plate_NN.3mf (any slicer) and {} ({} plates, {} in OrcaSlicer / Bambu Studio)", names.join(", "), plates.len(), p.model));
        if names.len() > 1 {
            log(&format!("{} plates: split over {} project files, since Bambu Studio and OrcaSlicer crash on more than {max} plates in one", plates.len(), names.len()));
        }
    } else if o.threemf {
        log("3MF: plates/plate_NN.3mf (any slicer); no all-plates project for a generic bed (choose a real printer for it)");
    }
    rep.insert("plates".into(), json!(plates.len()));
    log(&format!("{} pieces on {} plate(s)", parts.len(), plates.len()));
    rep.insert("parts".into(), json!(parts.iter().map(|p| json!({
        "name": p.name, "cell": p.cell, "tris": piece_tris[p.id].len(), "min": p.min, "size": p.size, "plate": p.plate,
        "print_pose": p.pose.name(), "plate_turn_deg": whole[p.cell[2]].unwrap_or(0.0), "support_mm2": if o.optimise_plates { json!({"printed": p.support.0.round(), "upright": p.support.1.round()}) } else { Value::Null },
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
        sink.put("exploded.png", render::exploded_view(&views, o.labels, o.floors > 0).png())?;
        log("exploded view: exploded.png");
    }
    let rep = Value::Object(rep);
    sink.put("report.json", report_bytes(&rep))?;
    Ok(rep)
}

/// Default XY margin per side, mm: small enough that levels of a typical scale model
/// print whole; a slicer brim must then stay within it (see EDGE_SAFE).
pub const DEFAULT_MARGIN: f64 = 2.5;
/// Pieces closer than this to the bed edge get a warning: a typical 5 mm brim or skirt
/// could run off the bed.
pub const EDGE_SAFE: f64 = 5.0;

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
