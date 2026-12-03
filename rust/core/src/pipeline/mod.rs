//! Full revit2print pipeline: clean, scale, split, write. `run_prepared` runs the stages
//! in order; each stage is a module and they pass small structs (Bed, Model, Grid, Layout).
//! Output names and report.json keys match revit2print.py.

mod clean;
mod cutting;
mod layout;
mod output;
mod plating;
mod prepare;

pub use prepare::Prepared;
use layout::Grid;

use crate::render::{self, g, PieceView};
use crate::split::{count, find_slabs, floor_cuts, plan_cuts, slab_elements, Slab};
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

/// Usable bed: its size and origin on the printer's bed, and the box a piece must fit in
/// (bed minus margins; `by_cut` also minus the label strip).
#[derive(Clone, Copy)]
struct Bed {
    bed: [f64; 3],
    origin: [f64; 2],
    bx: f64,
    by: f64,
    by_cut: f64,
    bz: f64,
}

/// Kept model: vertices (metres, then model mm) and triangles grouped by element
/// (element e is f[est[e]..est[e + 1]]).
struct Model {
    pv: Vec<[f64; 3]>,
    f: Vec<[u32; 3]>,
    est: Vec<usize>,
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
    let p_from = p.from_scale;
    let b = Bed { bed, origin, bx, by, by_cut, bz };

    let clean::Cleaned { mut model, slabs_m } = clean::clean(p, o, &mut rep, log)?;
    let placed = layout::orient_and_scale(&mut model, &slabs_m, o, &b, p_from, &mut rep, sink, log)?;
    let (mn, mx) = layout::fix_inside_out(&mut model, &mut rep, log);
    let fl = layout::floor_levels(&slabs_m, &placed, o, &mut rep, log);
    if layout::estimate_pieces(&placed, &fl, o, &b, &mut rep, sink, log)? {
        return Ok(finish(rep));
    }
    let grid = layout::plan_grid(&model, &mn, &mx, &placed, &fl, &b, &mut rep, log);
    rep.insert("pieces".into(), json!(grid.cells.len()));
    if o.dry_run {
        let rep = finish(rep);
        sink.put("report.json", report_bytes(&rep))?;
        log("dry run, report written");
        return Ok(rep);
    }
    let mut piece_tris = cutting::cut_pieces(model, &mn, &mx, &grid, &mut rep, log);
    cutting::slivers(&mut piece_tris, &grid, o, &b, &mut rep, log);
    let mut parts = output::write_parts(&piece_tris, &grid, sink)?;
    let lay = plating::plates(&mut parts, &piece_tris, &grid, o, &b, &mut rep, log);
    output::write_plates(lay, &mut parts, &piece_tris, &grid, o, &b, prn, input_name, &mut rep, sink, log)?;
    output::write_images(&parts, &piece_tris, placed.size, o, sink, log)?;
    let rep = finish(rep);
    sink.put("report.json", report_bytes(&rep))?;
    Ok(rep)
}

/// Default XY margin per side, mm: small enough that levels of a typical scale model
/// print whole; a slicer brim must then stay within it (see EDGE_SAFE).
pub const DEFAULT_MARGIN: f64 = 2.5;
/// Pieces closer than this to the bed edge get a warning: a typical 5 mm brim or skirt
/// could run off the bed.
pub const EDGE_SAFE: f64 = 5.0;

/// A warning for the user: logged as "warning: ..." and listed in report.json `warnings`
/// as {code, message}. Front ends show that list as it is, so a new warning needs no
/// front-end code.
fn warn(rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str), code: &str, message: &str) {
    log(&format!("warning: {message}"));
    let w = rep.entry("warnings").or_insert_with(|| json!([]));
    if let Some(a) = w.as_array_mut() {
        a.push(json!({"code": code, "message": message}));
    }
}

/// The report as written and returned: `warnings` always present, last.
fn finish(mut rep: Map<String, Value>) -> Value {
    let w = rep.shift_remove("warnings").unwrap_or_else(|| json!([]));
    rep.insert("warnings".into(), w);
    Value::Object(rep)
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
