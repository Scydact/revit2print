//! WASM wrapper for revit2print, driven from a Web Worker:
//!   s = new Session(file_size); s.feed_bounds(chunk)...; s.end_bounds();
//!   (or, for a 3MF, s.load_3mf(bytes) instead of the two passes)
//!   s.feed_weld(chunk)...; s.end_weld(); s.run(name, opts_json, log_fn, cancel_fn) -> report
//!   json (up to the plates); s.write_files(log_fn, on_file(path, data), cancel_fn) -> final report;
//!   s.take_file("assembly.png") -> bytes

// the threaded build is nightly (build-std): it can catch running out of memory too
#![cfg_attr(feature = "threads", feature(alloc_error_hook))]

use r2p_core::pipeline::{self, Hooks, Opts};
use r2p_core::{Bounds, StlReader, Welder};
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

/// A JS callback as the core's hooks: log lines (timed from now when `timed`), a stop flag,
/// and files moved to the page as they are written (out of WASM memory, 4 GB at most).
fn with_hooks<T>(log: &js_sys::Function, timed: bool, cancel: Option<&js_sys::Function>, on_file: Option<&js_sys::Function>, f: impl FnOnce(&mut Hooks) -> Result<T, String>) -> Result<T, JsError> {
    let t0 = js_sys::Date::now();
    let mut lg = |s: &str| {
        let line = if timed { format!("[{:6.1}s] {s}", (js_sys::Date::now() - t0) / 1000.0) } else { s.to_string() };
        let _ = log.call1(&JsValue::NULL, &JsValue::from_str(&line));
    };
    let stop = || cancel.is_some_and(|f| f.call0(&JsValue::NULL).map(|v| v.is_truthy()).unwrap_or(false));
    let mut take = |path: &str, data: &[u8]| {
        on_file.is_some_and(|f| f.call2(&JsValue::NULL, &JsValue::from_str(path), &js_sys::Uint8Array::from(data)).is_ok())
    };
    let mut hooks = Hooks { log: &mut lg, cancelled: &stop, on_file: on_file.is_some().then_some(&mut take as &mut dyn FnMut(&str, &[u8]) -> bool) };
    f(&mut hooks).map_err(|e| JsError::new(&e))
}

fn list(l: Vec<(String, usize)>) -> String {
    serde_json::to_string(&l).unwrap()
}

/// The worker's session: the STL read in two passes (bounds, then weld), then the core's
/// `pipeline::Session` (the cached model and the outputs of its runs).
#[wasm_bindgen]
pub struct Session {
    size: u64,
    rd: StlReader,
    bd: Bounds,
    welder: Option<Welder>,
    s: pipeline::Session,
    raw_idx: Vec<u32>,
}

#[wasm_bindgen]
impl Session {
    #[wasm_bindgen(constructor)]
    pub fn new(size: f64) -> Session {
        crash_hooks();
        // (the page joins clean_full.stl from the parts when it is saved)
        Session { size: size as u64, rd: StlReader::new(size as u64), bd: Bounds::default(), welder: None, s: pipeline::Session::new(false), raw_idx: vec![] }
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
        self.s.set_mesh(m);
        n as f64
    }

    /// Reads a whole 3MF package instead of the two STL passes (plate 1 of a slicer
    /// project); returns a line for the log saying what was read.
    pub fn load_3mf(&mut self, data: &[u8]) -> Result<String, JsError> {
        let (m, note) = pipeline::load_3mf(data).map_err(|e| JsError::new(&e))?;
        self.s.set_mesh(m);
        Ok(note)
    }

    /// Prepares the loaded model and returns what the page shows before any run, as JSON
    /// (see `pipeline::Session::info`).
    pub fn prepare(&mut self, name: &str, units: &str, from_scale: f64, log: &js_sys::Function) -> Result<String, JsError> {
        with_hooks(log, false, None, None, |h| self.s.prepare(name, units, from_scale, h.log)).map(|v| v.to_string())
    }

    /// Run the pipeline up to the plates (report, part and plate STLs); the 3MF files and
    /// images are left for `write_files`. `opts` is a JSON object keyed as
    /// `r2p_core::options::OPTIONS`. `log(line)` per step; `cancel()` returning true stops the
    /// run ("cancelled" error). With `want_model`, the cleaned model is kept for
    /// `model_positions` and `model_indices`. `on_file(path, data)` takes each file as it is
    /// made (part and plate STLs: a GB for 10M triangles, kept out of WASM memory).
    pub fn run(&mut self, name: &str, opts: &str, log: &js_sys::Function, cancel: Option<js_sys::Function>, want_model: bool, on_file: Option<js_sys::Function>) -> Result<String, JsError> {
        let v: Value = serde_json::from_str(opts).map_err(|e| JsError::new(&e.to_string()))?;
        let o = Opts::from_json(&v).map_err(|e| JsError::new(&e))?;
        with_hooks(log, true, cancel.as_ref(), on_file.as_ref(), |h| self.s.run(name, &o, want_model, h)).map(|v| v.to_string())
    }

    /// Writes what `run` left (3MF files, images, report.json); returns the final report.
    /// `on_file(path, data)` takes each file as it is written; `cancel()` stops between files.
    pub fn write_files(&mut self, log: &js_sys::Function, on_file: js_sys::Function, cancel: Option<js_sys::Function>) -> Result<String, JsError> {
        with_hooks(log, true, cancel.as_ref(), Some(&on_file), |h| self.s.write_files(h)).map(|v| v.to_string())
    }

    /// The 3D-view meshes of the last run (plates/plate_NN_labels.stl), as JSON [path, bytes].
    pub fn views(&self) -> String {
        list(self.s.view_list())
    }

    /// One 3D-view mesh by path, empty if missing.
    pub fn view(&self, path: &str) -> Vec<u8> {
        self.s.views.iter().find(|(p, _)| p == path).map(|(_, d)| d.clone()).unwrap_or_default()
    }

    /// The cleaned model of the last run (with `want_model`): xyz per vertex, model mm.
    pub fn model_positions(&mut self) -> Vec<f32> {
        self.s.model.as_mut().map(|m| std::mem::take(&mut m.0)).unwrap_or_default()
    }

    /// Its triangles, three vertex indices each.
    pub fn model_indices(&mut self) -> Vec<u32> {
        self.s.model.take().map(|m| m.1).unwrap_or_default()
    }

    /// The model as simplified to print resolution (display mesh, metres), when the last run
    /// simplified it; empty otherwise.
    pub fn simplified_positions(&mut self) -> Vec<f32> {
        self.s.simplified.as_mut().map(|m| std::mem::take(&mut m.0)).unwrap_or_default()
    }

    pub fn simplified_indices(&mut self) -> Vec<u32> {
        self.s.simplified.take().map(|m| m.1).unwrap_or_default()
    }

    /// The prepared model as loaded (every element, metres), simplified to at most about
    /// `max_tris` triangles for display: xyz per vertex. Call `raw_indices` right after.
    pub fn raw_positions(&mut self, max_tris: usize) -> Vec<f32> {
        let Some((pos, idx)) = self.s.raw_mesh(max_tris) else { return vec![] };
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
        self.s.loaded()
    }

    /// Drop output files from the last run (keeps the cached analysis).
    pub fn clear_outputs(&mut self) {
        self.s.clear_outputs();
        self.s.model = None;
        self.s.simplified = None;
    }

    /// One output file by path (e.g. "assembly.png"), removed from WASM memory; empty if missing.
    pub fn take_file(&mut self, path: &str) -> Vec<u8> {
        self.s.take_file(path)
    }

    /// The run's files still here (not taken), as JSON [path, bytes].
    pub fn files(&self) -> String {
        list(self.s.file_list())
    }
}
