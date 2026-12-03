//! WASM wrapper for revit2print, driven from a Web Worker:
//!   s = new Session(file_size); s.feed_bounds(chunk)...; s.end_bounds();
//!   s.feed_weld(chunk)...; s.end_weld(); s.run(opts_json, log_fn) -> report json;
//!   s.zip() -> bytes; s.file("assembly.png") -> bytes

use r2p_core::pipeline::{self, Opts, Prepared, Sink};
use r2p_core::{zip::ZipWriter, Bounds, Mesh, StlReader, Welder};
use serde_json::Value;
use wasm_bindgen::prelude::*;

#[cfg(feature = "threads")]
pub use wasm_bindgen_rayon::init_thread_pool;

#[wasm_bindgen]
pub fn threads() -> usize {
    rayon::current_num_threads()
}

#[derive(Default)]
struct MemSink(Vec<(String, Vec<u8>)>);
impl Sink for MemSink {
    fn put(&mut self, path: &str, data: Vec<u8>) -> Result<(), String> {
        self.0.retain(|(p, _)| p != path);
        self.0.push((path.to_string(), data));
        Ok(())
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
}

#[wasm_bindgen]
impl Session {
    #[wasm_bindgen(constructor)]
    pub fn new(size: f64) -> Session {
        Session { size: size as u64, rd: StlReader::new(size as u64), bd: Bounds::default(), welder: None, mesh: None, prep: None, out: MemSink::default() }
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

    /// Run the pipeline. `opts` is JSON with the CLI option names
    /// (scale, bed, units, margin, threshold, min_feature, keep_interior,
    /// no_rotate, dry_run, exploded, labels, threemf, floors, floor_cut "under"|"top"). `log(line)` is called per step.
    pub fn run(&mut self, name: &str, opts: &str, log: &js_sys::Function) -> Result<String, JsError> {
        let v: Value = serde_json::from_str(opts).map_err(|e| JsError::new(&e.to_string()))?;
        let d = Opts::default();
        let f = |k: &str, def: f64| v.get(k).and_then(|x| x.as_f64()).unwrap_or(def);
        let b = |k: &str, def: bool| v.get(k).and_then(|x| x.as_bool()).unwrap_or(def);
        let o = Opts {
            scale: f("scale", d.scale),
            from_scale: f("from_scale", 0.0),
            scale_from_file: b("scale_from_file", false),
            preview: b("preview", true),
            // "plan_angle": "auto" / absent = auto, a number = degrees (0 = off)
            plan_angle: v.get("plan_angle").and_then(|x| x.as_f64()),
            bed: pipeline::parse_bed(v.get("bed").and_then(|x| x.as_str()).unwrap_or("bambu")).map_err(|e| JsError::new(&e))?,
            units: v.get("units").and_then(|x| x.as_str()).unwrap_or("auto").to_string(),
            margin: f("margin", d.margin),
            threshold: f("threshold", d.threshold as f64) as f32,
            min_feature: f("min_feature", d.min_feature),
            keep_interior: b("keep_interior", false),
            no_rotate: b("no_rotate", false),
            dry_run: b("dry_run", false),
            exploded: b("exploded", true),
            labels: b("labels", true),
            threemf: b("threemf", true),
            optimise_plates: b("optimise_plates", false),
            overhang_deg: f("overhang_deg", 45.0),
            lay_down: b("lay_down", true),
            plate_labels: b("plate_labels", false),
            floors: f("floors", 0.0).max(0.0) as usize,
            floor_cut_top: v.get("floor_cut").and_then(|x| x.as_str()) == Some("top"),
            printer: v.get("printer").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).map(String::from),
            seed: 0,
            slivers: r2p_core::sliver::SliverMode::parse(v.get("slivers").and_then(|x| x.as_str()).unwrap_or("attach")).map_err(|e| JsError::new(&e))?,
            max_pieces: v.get("max_pieces").and_then(|x| x.as_u64()).map_or(d.max_pieces, |x| x as usize),
        };
        self.out = MemSink::default();
        let t0 = js_sys::Date::now();
        let mut lg = |s: &str| {
            let line = format!("[{:6.1}s] {s}", (js_sys::Date::now() - t0) / 1000.0);
            let _ = log.call1(&JsValue::NULL, &JsValue::from_str(&line));
        };
        if self.prep.is_none() {
            let mesh = self.mesh.take().ok_or_else(|| JsError::new("load the STL first"))?;
            self.prep = Some(Prepared::new(mesh, &o.units, o.from_scale, name, 0, &mut lg).map_err(|e| JsError::new(&e))?);
        }
        let rep = pipeline::run_prepared(&mut self.prep, name, &o, &mut self.out, &mut lg).map_err(|e| JsError::new(&e))?;
        Ok(rep.to_string())
    }

    /// True when a loaded model (and possibly its exterior analysis) is cached.
    pub fn loaded(&self) -> bool {
        self.prep.is_some() || self.mesh.is_some()
    }

    /// Drop output files from the last run (keeps the cached analysis).
    pub fn clear_outputs(&mut self) {
        self.out = MemSink::default();
    }

    /// All outputs as a ZIP (stored, no compression), under folder `root`.
    pub fn zip(&self, root: &str) -> Vec<u8> {
        let mut z = ZipWriter::default();
        for (p, d) in &self.out.0 {
            z.add(&format!("{root}/{p}"), d);
        }
        z.finish()
    }

    /// One output file by path (e.g. "assembly.png"), empty if missing.
    pub fn file(&self, path: &str) -> Vec<u8> {
        self.out.0.iter().find(|(p, _)| p == path).map(|(_, d)| d.clone()).unwrap_or_default()
    }

    pub fn files(&self) -> String {
        serde_json::to_string(&self.out.0.iter().map(|(p, d)| (p.clone(), d.len())).collect::<Vec<_>>()).unwrap()
    }
}
