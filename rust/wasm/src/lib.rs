//! WASM wrapper for revit2print, driven from a Web Worker:
//!   s = new Session(file_size); s.feed_bounds(chunk)...; s.end_bounds();
//!   (or, for a 3MF, s.load_3mf(bytes) instead of the two passes)
//!   s.feed_weld(chunk)...; s.end_weld(); s.run(name, opts_json, log_fn, cancel_fn) -> report
//!   json (up to the plates); s.write_files(log_fn, on_file(path, data), cancel_fn) -> final report;
//!   s.take_file("assembly.png") -> bytes

// the threaded build is nightly (build-std): it can catch running out of memory too
#![cfg_attr(feature = "threads", feature(alloc_error_hook))]

use r2p_core::pipeline::{self, Opts, Prepared, Sink};
use r2p_core::{Bounds, Mesh, StlReader, Welder};
use serde_json::Value;
use wasm_bindgen::prelude::*;

#[cfg(feature = "threads")]
pub use wasm_bindgen_rayon::init_thread_pool;

/// Crashes on any thread go to the shared crash record (r2p_core::progress::CRASH), which the
/// page polls: a panic on a pool thread otherwise only kills that thread, and the page waits
/// forever. Installed once.
fn crash_hooks() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let m = info.to_string();
            r2p_core::progress::crashed(1, &[m.as_bytes()]);
            prev(info);
        }));
        #[cfg(feature = "threads")]
        std::alloc::set_alloc_error_hook(|layout| {
            // no allocation here: the size as digits on the stack
            let mut d = [0u8; 20];
            let (mut n, mut i) = (layout.size(), d.len());
            loop {
                i -= 1;
                d[i] = b'0' + (n % 10) as u8;
                n /= 10;
                if n == 0 {
                    break;
                }
            }
            r2p_core::progress::crashed(2, &[b"out of memory (", &d[i..], b" more bytes needed)"]);
        });
    });
}

/// Address of the crash record ([state, length, message]) in the WASM memory.
#[wasm_bindgen]
pub fn crash_address() -> usize {
    r2p_core::progress::crash_address()
}

#[wasm_bindgen]
pub fn threads() -> usize {
    rayon::current_num_threads()
}

/// Output files in memory. `cancel()` (JS, reads a shared flag) stops the run between
/// stages and files; `on_put(path, data)` takes each file as it is written (it is not kept).
#[derive(Default)]
struct MemSink {
    files: Vec<(String, Vec<u8>)>,
    cancel: Option<js_sys::Function>,
    on_put: Option<js_sys::Function>,
    /// keep the cleaned model for the 3D preview (positions xyz, triangle indices)
    want_model: bool,
    model: Option<(Vec<f32>, Vec<u32>)>,
    /// meshes for the 3D view only (plate labels), never output files
    views: Vec<(String, Vec<u8>)>,
    /// the model as simplified (display mesh), when this run simplified it
    simplified: Option<(Vec<f32>, Vec<u32>)>,
}
impl Sink for MemSink {
    fn put(&mut self, path: &str, data: Vec<u8>) -> Result<(), String> {
        // while writing the files, each goes to the page at once (copied out of WASM memory,
        // which is 4 GB at most, and freed here)
        if let Some(f) = &self.on_put {
            let _ = f.call2(&JsValue::NULL, &JsValue::from_str(path), &js_sys::Uint8Array::from(&data[..]));
            self.files.retain(|(p, _)| p != path);
            return Ok(());
        }
        self.files.retain(|(p, _)| p != path);
        self.files.push((path.to_string(), data));
        Ok(())
    }
    fn model(&mut self, pv: &[[f64; 3]], f: &[[u32; 3]]) {
        if self.want_model {
            self.model = Some((pv.iter().flat_map(|p| p.map(|x| x as f32)).collect(), f.iter().flatten().copied().collect()));
        }
    }
    fn view(&mut self, path: &str, data: Vec<u8>) {
        self.views.push((path.to_string(), data));
    }
    fn simplified(&mut self, m: &Mesh) {
        self.simplified = Some(r2p_core::mesh::display_mesh(m, r2p_core::mesh::VIEW_MAX_TRIS));
    }
    /// the page joins the parts into clean_full.stl when it is saved
    fn wants_full(&self) -> bool {
        false
    }
    fn cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|f| f.call0(&JsValue::NULL).map(|v| v.is_truthy()).unwrap_or(false))
    }
}

#[wasm_bindgen]
pub struct Session {
    size: u64,
    rd: StlReader,
    bd: Bounds,
    welder: Option<Welder>,
    mesh: Option<Mesh>,
    prep: Option<Prepared>,
    out: MemSink,
    /// the files still to write after `run` (see `write_files`)
    files_left: Option<pipeline::Files>,
    raw_idx: Vec<u32>,
}

#[wasm_bindgen]
impl Session {
    #[wasm_bindgen(constructor)]
    pub fn new(size: f64) -> Session {
        crash_hooks();
        Session { size: size as u64, rd: StlReader::new(size as u64), bd: Bounds::default(), welder: None, mesh: None, prep: None, out: MemSink::default(), files_left: None, raw_idx: vec![] }
    }

    pub fn feed_bounds(&mut self, chunk: &[u8]) {
        let bd = &mut self.bd;
        self.rd.feed(chunk, &mut |t| bd.add(t));
    }

    /// Ends pass 1; returns the triangle count.
    pub fn end_bounds(&mut self) -> Result<f64, JsError> {
        let bd = &mut self.bd;
        self.rd.finish(&mut |t| bd.add(t));
        let n = self.rd.n_tris;
        if n == 0 {
            return Err(JsError::new("no triangles found (is this an STL file?)"));
        }
        self.welder = Some(Welder::new(&self.bd, n as usize));
        self.rd = StlReader::new(self.size);
        Ok(n as f64)
    }

    pub fn feed_weld(&mut self, chunk: &[u8]) {
        let w = self.welder.as_mut().unwrap();
        self.rd.feed(chunk, &mut |t| w.add(t));
    }

    /// Ends pass 2; returns the welded vertex count.
    pub fn end_weld(&mut self) -> f64 {
        let mut w = self.welder.take().unwrap();
        self.rd.finish(&mut |t| w.add(t));
        let m = w.finish();
        let n = m.p.len();
        self.mesh = Some(m);
        n as f64
    }

    /// Run the pipeline up to the plates (report, part and plate STLs); the 3MF files and
    /// images are left for `write_files`. `opts` is a JSON object keyed as
    /// `r2p_core::options::OPTIONS` (scale, printer, bed, margin, floors, ...). `log(line)` is
    /// called per step; `cancel()` returning true stops the run ("cancelled" error).
    /// With `want_model`, the cleaned model at print size is kept for `model_positions` and
    /// `model_indices` (a 3D preview).
    /// `on_file(path, data)`, if given, takes each file as it is made (part and plate STLs: a
    /// GB for 10M triangles, kept out of WASM memory); otherwise they wait for `take_file`.
    pub fn run(&mut self, name: &str, opts: &str, log: &js_sys::Function, cancel: Option<js_sys::Function>, want_model: bool, on_file: Option<js_sys::Function>) -> Result<String, JsError> {
        let v: Value = serde_json::from_str(opts).map_err(|e| JsError::new(&e.to_string()))?;
        let o = Opts::from_json(&v).map_err(|e| JsError::new(&e))?;
        self.out = MemSink { cancel, want_model, on_put: on_file, ..MemSink::default() };
        self.files_left = None;
        let t0 = js_sys::Date::now();
        let mut lg = |s: &str| {
            let line = format!("[{:6.1}s] {s}", (js_sys::Date::now() - t0) / 1000.0);
            let _ = log.call1(&JsValue::NULL, &JsValue::from_str(&line));
        };
        if self.prep.is_none() {
            let mesh = self.mesh.take().ok_or_else(|| JsError::new("load the STL first"))?;
            self.prep = Some(Prepared::new(mesh, &o.units, o.from_scale, name, 0, &mut lg).map_err(|e| JsError::new(&e))?);
        }
        let r = pipeline::run_staged(&mut self.prep, name, &o, &mut self.out, &mut lg);
        self.out.on_put = None;
        let (rep, left) = r.map_err(|e| JsError::new(&e))?;
        self.files_left = left;
        Ok(rep.to_string())
    }

    /// Writes what `run` left (3MF files, images, report.json); returns the final report.
    /// `on_file(path, data)` takes each file as it is written; `cancel()` stops between files.
    pub fn write_files(&mut self, log: &js_sys::Function, on_file: js_sys::Function, cancel: Option<js_sys::Function>) -> Result<String, JsError> {
        let left = self.files_left.take().ok_or_else(|| JsError::new("nothing to write: run first"))?;
        self.out.cancel = cancel;
        self.out.on_put = Some(on_file);
        let t0 = js_sys::Date::now();
        let mut lg = |s: &str| {
            let line = format!("[{:6.1}s] {s}", (js_sys::Date::now() - t0) / 1000.0);
            let _ = log.call1(&JsValue::NULL, &JsValue::from_str(&line));
        };
        let r = left.write(&mut self.out, &mut lg);
        self.out.on_put = None;
        Ok(r.map_err(|e| JsError::new(&e))?.to_string())
    }

    /// The 3D-view meshes of the last run (plates/plate_NN_labels.stl), as JSON [path, bytes].
    pub fn views(&self) -> String {
        serde_json::to_string(&self.out.views.iter().map(|(p, d)| (p.clone(), d.len())).collect::<Vec<_>>()).unwrap()
    }

    /// One 3D-view mesh by path, empty if missing.
    pub fn view(&self, path: &str) -> Vec<u8> {
        self.out.views.iter().find(|(p, _)| p == path).map(|(_, d)| d.clone()).unwrap_or_default()
    }

    /// The cleaned model of the last run (with `want_model`): xyz per vertex, model mm.
    pub fn model_positions(&mut self) -> Vec<f32> {
        self.out.model.as_mut().map(|m| std::mem::take(&mut m.0)).unwrap_or_default()
    }

    /// Its triangles, three vertex indices each.
    /// The model as simplified to print resolution (display mesh, metres), when the last run
    /// simplified it; empty otherwise.
    pub fn simplified_positions(&mut self) -> Vec<f32> {
        self.out.simplified.as_mut().map(|m| std::mem::take(&mut m.0)).unwrap_or_default()
    }

    pub fn simplified_indices(&mut self) -> Vec<u32> {
        self.out.simplified.take().map(|m| m.1).unwrap_or_default()
    }

    pub fn model_indices(&mut self) -> Vec<u32> {
        self.out.model.take().map(|m| m.1).unwrap_or_default()
    }

    /// Reads a whole 3MF package instead of the two STL passes (plate 1 of a slicer
    /// project); returns a line for the log saying what was read.
    pub fn load_3mf(&mut self, data: &[u8]) -> Result<String, JsError> {
        let (m, note) = pipeline::load_3mf(data).map_err(|e| JsError::new(&e))?;
        self.mesh = Some(m);
        Ok(note)
    }

    /// Prepares the loaded model (units, elements, stairs; fast: the exterior analysis waits
    /// for the first run) and returns what the page shows before any run, as JSON: {unit, why,
    /// from_scale, factor (to metres), size_m, elements, stairs, triangles}.
    pub fn prepare(&mut self, name: &str, units: &str, from_scale: f64, log: &js_sys::Function) -> Result<String, JsError> {
        let mut lg = |s: &str| {
            let _ = log.call1(&JsValue::NULL, &JsValue::from_str(s));
        };
        let p = match self.prep.take() {
            Some(p) if p.units_opt == units && p.from_opt == from_scale => p,
            Some(p) => p.change_units(units, from_scale, name, &mut lg).map_err(|e| JsError::new(&e))?,
            None => {
                let mesh = self.mesh.take().ok_or_else(|| JsError::new("load the STL first"))?;
                Prepared::new(mesh, units, from_scale, name, 0, &mut lg).map_err(|e| JsError::new(&e))?
            }
        };
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for q in &p.mesh.p {
            for k in 0..3 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        let info = serde_json::json!({"unit": p.unit, "why": p.why, "from_scale": p.from_scale, "factor": p.factor,
            "min_m": lo, "size_m": [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]], "elements": p.starts.len() - 1,
            "stairs": p.stairs.len(), "triangles": p.mesh.f.len()});
        self.prep = Some(p);
        Ok(info.to_string())
    }

    /// The prepared model as loaded (every element, metres), simplified to at most about
    /// `max_tris` triangles for display: xyz per vertex. Call `raw_indices` right after.
    pub fn raw_positions(&mut self, max_tris: usize) -> Vec<f32> {
        let Some(p) = &self.prep else { return vec![] };
        let (pos, idx) = r2p_core::mesh::display_mesh(&p.mesh, max_tris);
        self.raw_idx = idx;
        pos
    }

    pub fn raw_indices(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.raw_idx)
    }

    /// Address of the progress counters (four u32: step, done, total, generation) in the WASM
    /// memory, for a page that reads the shared memory while a run is busy.
    pub fn progress_address(&self) -> usize {
        r2p_core::progress::address()
    }

    /// True when a loaded model (and possibly its exterior analysis) is cached.
    pub fn loaded(&self) -> bool {
        self.prep.is_some() || self.mesh.is_some()
    }

    /// Drop output files from the last run (keeps the cached analysis).
    pub fn clear_outputs(&mut self) {
        self.out = MemSink::default();
        self.files_left = None;
    }

    /// One output file by path (e.g. "assembly.png"), removed from WASM memory; empty if missing.
    pub fn take_file(&mut self, path: &str) -> Vec<u8> {
        let i = self.out.files.iter().position(|(p, _)| p == path);
        i.map(|i| self.out.files.remove(i).1).unwrap_or_default()
    }

    pub fn file(&self, path: &str) -> Vec<u8> {
        self.out.files.iter().find(|(p, _)| p == path).map(|(_, d)| d.clone()).unwrap_or_default()
    }

    pub fn files(&self) -> String {
        serde_json::to_string(&self.out.files.iter().map(|(p, d)| (p.clone(), d.len())).collect::<Vec<_>>()).unwrap()
    }
}
