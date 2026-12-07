//! Full revit2print pipeline: clean, scale, split, write. `run_prepared` runs the stages
//! in order; each stage is a module and they pass small structs (Bed, Model, Grid, Layout).
//! Output names and the base report.json keys started from revit2print.py (now frozen).

mod clean;
mod cutting;
mod floors;
mod layout;
mod merge_flat;
mod output;
mod piece_labels;
pub use piece_labels::Mode as PieceLabels;
mod plating;
mod prepare;
mod scale_only;
mod session;
pub use session::{DisplayMesh, Hooks, Session};

pub use prepare::Prepared;
use layout::Grid;

use crate::render::{self, g, PieceView};
use crate::split::{count, find_slabs, floor_cuts, floor_cuts_tops, plan_cuts, slab_elements, Slab};
use crate::*;
use rayon::prelude::*;
use serde_json::{json, Map, Value};

pub use crate::options::{parse_bed, Opts, BEDS, MAX_PIECES};


/// Where output files go: a folder (native) or a ZIP in memory (browser).
pub trait Sink {
    fn put(&mut self, path: &str, data: Vec<u8>) -> Result<(), String>;
    /// True once the run should stop (a newer run is waiting): the pipeline checks it
    /// between stages and between output files, and returns Err(CANCELLED).
    fn cancelled(&self) -> bool {
        false
    }
    /// The cleaned model at print size, as cut (model mm), with the preview image: for a
    /// 3D preview. Ignored by default.
    fn model(&mut self, _pv: &[[f64; 3]], _f: &[[u32; 3]]) {}
    /// Extra meshes for a 3D view only, never output files (plates/plate_NN_labels.stl: the
    /// plate labels where the 3MF puts them). Ignored by default.
    fn view(&mut self, _path: &str, _data: Vec<u8>) {}
    /// False for clean_full.stl when the sink makes it itself from the parts (it is them,
    /// one after another): the browser, so that one more copy of the model is not held.
    fn wants_full(&self) -> bool {
        true
    }
    /// The whole model as simplified to print resolution (metres, before cleaning, every
    /// element), once per load: for a 3D view next to the model as loaded. Ignored by default.
    fn simplified(&mut self, _m: &Mesh) {}
}

/// The error of a cancelled run.
pub const CANCELLED: &str = "cancelled";
/// Start of the error for a run that needs the file read again (its cached model was
/// simplified for a coarser print than this one asks for): a page reloads and runs again.
pub const NEEDS_RELOAD: &str = "needs reload: ";

fn check(sink: &dyn Sink) -> Result<(), String> {
    if sink.cancelled() { Err(CANCELLED.into()) } else { Ok(()) }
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
    match run_staged(prep, input_name, o, sink, log)? {
        (rep, None) => Ok(rep),
        (_, Some(files)) => files.write(sink, log),
    }
}

/// The slow last stage of a run, still to do: 3MF files, images, report.json. The browser
/// shows the pieces and plates first and writes these in the background.
pub struct Files {
    rep: Map<String, Value>,
    ps: output::PlateSet,
    parts: Vec<output::Part>,
    piece_tris: Vec<Vec<Tri>>,
    size: [f64; 3],
    o: Opts,
    b: Bed,
    prn: Option<&'static crate::printers::Printer>,
    input_name: String,
}

impl Files {
    /// Writes the files; returns the final report.
    pub fn write(self, sink: &mut dyn Sink, log: &mut dyn FnMut(&str)) -> Result<Value, String> {
        let Files { rep, ps, parts, piece_tris, size, o, b, prn, input_name } = self;
        match o.debug_crash {
            1 => (0..64).into_par_iter().for_each(|i| assert!(i != 37, "debug_crash: a deliberate panic on a pool thread")),
            2 => (0..64).into_par_iter().for_each(|i| {
                if i == 37 {
                    // 1 GB blocks until the memory cannot grow (4 GB in a browser)
                    let mut hold = vec![];
                    loop {
                        hold.push(std::hint::black_box(Vec::<u8>::with_capacity(1 << 30)));
                    }
                }
            }),
            _ => {}
        }
        output::write_3mf(&ps, &parts, &o, &b, prn, &input_name, sink, log)?;
        check(sink)?;
        output::write_images(&parts, &piece_tris, size, &o, sink, log)?;
        let rep = finish(rep);
        sink.put("report.json", report_bytes(&rep))?;
        Ok(rep)
    }
}

/// Runs every stage up to the plates (part and plate STLs, the full report but for the
/// files); returns that report and, unless the run ended early (dry run, too many pieces),
/// the files still to write.
pub fn run_staged(prep: &mut Option<Prepared>, input_name: &str, o: &Opts, sink: &mut dyn Sink, log: &mut dyn FnMut(&str)) -> Result<(Value, Option<Files>), String> {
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
        if prep.as_ref().is_some_and(|p| p.cell_m > 0.0 || p.merge_tol_m > 0.0) {
            return Err(format!("{NEEDS_RELOAD}the units changed and the model was simplified"));
        }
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
    rep.insert("bed_origin_mm".into(), json!(origin.map(num)));
    rep.insert("margin_mm".into(), json!(o.margin));
    rep.insert("engine".into(), json!(format!("rust {}", env!("CARGO_PKG_VERSION"))));
    rep.insert("units".into(), json!({"unit": p.unit, "reason": p.why}));
    if p.from_scale > 0.0 {
        rep.insert("from_scale".into(), json!(num(p.from_scale)));
    }
    let p_from = p.from_scale;
    let b = Bed { bed, origin, bx, by, by_cut, bz };
    // print resolution: detail under a quarter of the smallest printable feature merged away
    // (not for Scale only: it gives the model as it is). With min feature 0 (thin parts kept)
    // the grid still follows a 0.4 mm nozzle: nothing finer prints either way.
    let cell_m = if o.simplify && !o.scale_only { simplify_cell_mm(o.min_feature) * o.scale / 1000.0 } else { 0.0 };
    if !o.simplify && !o.scale_only {
        log("print resolution: off (Simplify to print resolution unticked): every triangle of the export kept");
    }
    let simplified = p.simplify(cell_m, &mut rep, log)?;
    // flat faces merged before cleaning too (option merge_flat_early), element by element, flat
    // to half a micron printed
    let tol_m = if o.merge_flat && o.merge_flat_early && !o.scale_only { merge_flat::TOL * o.scale / 1000.0 } else { 0.0 };
    if p.merge_flat(tol_m, &mut rep, log)? || simplified {
        sink.simplified(&p.mesh);
    }
    if o.scale_only {
        check(sink)?;
        return Ok((scale_only::scale_only(p, o, &b, p_from, rep, sink, log)?, None));
    }

    check(sink)?;
    let clean::Cleaned { mut model, slabs_m } = clean::clean(p, o, &mut rep, log)?;
    check(sink)?;
    let placed = layout::orient_and_scale(&mut model, &slabs_m, o, &b, p_from, &mut rep, sink, log)?;
    check(sink)?;
    let (mn, mx) = layout::fix_inside_out(&mut model, &mut rep, log);
    let fl = floors::floor_levels(&slabs_m, &placed, o, &mut rep, log);
    let fl = fl.map(|f| floors::split_buildings(f, &model, &mn, &mx, &placed, o, &mut rep, log));
    if layout::estimate_pieces(&placed, &fl, o, &b, &mut rep, sink, log)? {
        return Ok((finish(rep), None));
    }
    check(sink)?;
    let grid = layout::plan_grid(&model, &mn, &mx, &placed, &fl, &b, &mut rep, log);
    rep.insert("pieces".into(), json!(grid.cells.len()));
    if o.dry_run {
        // the cleaned model at print size, as placed on the bed
        check(sink)?;
        output::write_cleaned(&model, o, &mut rep, sink, log)?;
        let rep = finish(rep);
        sink.put("report.json", report_bytes(&rep))?;
        log("dry run, report written");
        return Ok((rep, None));
    }
    check(sink)?;
    let mut piece_tris = cutting::cut_pieces(model, &mn, &mx, &grid, &mut rep, log);
    check(sink)?;
    let needs_support = cutting::slivers(&mut piece_tris, &grid, o, &b, &mut rep, log);
    if let Some(mode) = piece_labels::Mode::parse(&o.piece_labels)? {
        check(sink)?;
        piece_labels::label_pieces(&mut piece_tris, &grid, mode, &mut rep, log);
    }
    if o.merge_flat {
        check(sink)?;
        merge_flat::merge_pieces(&mut piece_tris, &mut rep, log);
    }
    let mut parts = output::write_parts(&piece_tris, &grid, &needs_support, sink)?;
    check(sink)?;
    let lay = plating::plates(&mut parts, &piece_tris, &grid, o, &b, &mut rep, log);
    check(sink)?;
    let ps = output::write_plates(lay, &mut parts, &piece_tris, &grid, o, &b, &mut rep, sink, log)?;
    let now = finish(rep.clone());
    Ok((now, Some(Files { rep, ps, parts, piece_tris, size: placed.size, o: o.clone(), b, prn, input_name: input_name.to_string() })))
}

pub use crate::options::DEFAULT_MARGIN;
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

/// A mesh from loose triangles (mm or any unit), welded as an STL is.
pub fn mesh_of(tris: &[[f32; 9]]) -> Mesh {
    let mut bd = Bounds::default();
    tris.iter().for_each(|t| bd.add(t));
    let mut w = Welder::new(&bd, tris.len());
    tris.iter().for_each(|t| w.add(t));
    w.finish()
}

/// A 3MF package in memory (plate 1 of a slicer project): its mesh in mm, and a log line
/// saying what was read.
pub fn load_3mf(data: &[u8]) -> Result<(Mesh, String), String> {
    let (tris, note) = crate::read3mf::read_3mf(data)?;
    Ok((mesh_of(&tris), note))
}

/// True for a file name that is read as 3MF (else STL).
pub fn is_3mf(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".3mf")
}

/// Reads a model file from disk: a 3MF whole, an STL in two streaming passes.
pub fn load_path(path: &std::path::Path, log: &mut dyn FnMut(&str)) -> Result<Mesh, String> {
    use std::io::Read;
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    if is_3mf(&path.to_string_lossy()) {
        let data = std::fs::read(path).map_err(err)?;
        let (m, note) = load_3mf(&data)?;
        log(&note);
        return Ok(m);
    }
    let size = std::fs::metadata(path).map_err(err)?.len();
    load(size, &mut |f| {
        let mut fh = std::fs::File::open(path).map_err(err)?;
        let mut buf = vec![0u8; 16 << 20];
        loop {
            let n = fh.read(&mut buf).map_err(err)?;
            if n == 0 {
                return Ok(());
            }
            f(&buf[..n]);
        }
    })
}

/// The Simplify grid cell in printed mm: a quarter of the min feature, or of a 0.4 mm nozzle
/// when the min feature is 0 (thin parts kept, the print resolution unchanged).
pub(crate) fn simplify_cell_mm(min_feature: f64) -> f64 {
    (if min_feature > 0.0 { min_feature } else { 0.4 }) / 4.0
}
