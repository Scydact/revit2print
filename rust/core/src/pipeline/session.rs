//! One loaded model and the outputs of its runs, in memory: what a front end keeps between
//! calls (the browser's worker through the WASM wrapper, the desktop app). The front ends only
//! adapt it: how files leave, how a stop is asked for, where the log goes.

use super::*;

/// A mesh for a 3D view: xyz per vertex, three indices per triangle.
pub type DisplayMesh = (Vec<f32>, Vec<u32>);

/// Takes a file as it is made (path, bytes): true when it took it (see `Hooks::on_file`).
pub type OnFile<'a> = dyn FnMut(&str, &[u8]) -> bool + 'a;

/// What a front end supplies for one run or file write.
pub struct Hooks<'a> {
    pub log: &'a mut dyn FnMut(&str),
    /// true once the run should stop (checked between stages and files)
    pub cancelled: &'a dyn Fn() -> bool,
    /// each file as it is made; returning true takes it (not kept here: the browser moves files
    /// out of WASM memory at once), false keeps it (the desktop app, which reports it)
    pub on_file: Option<&'a mut OnFile<'a>>,
}

#[derive(Default)]
pub struct Session {
    /// a model read but not prepared yet (`set_mesh`)
    mesh: Option<Mesh>,
    pub prep: Option<Prepared>,
    /// files of the run in progress (unless taken by `Hooks::on_file`)
    pub files: Vec<(String, Vec<u8>)>,
    /// files of the last finished run (`keep_outputs`), what a Files tab offers after a Clean
    pub last: Vec<(String, Vec<u8>)>,
    /// meshes for the 3D view only, never output files (plate labels)
    pub views: Vec<(String, Vec<u8>)>,
    /// the cleaned model of the last run (when asked for)
    pub model: Option<DisplayMesh>,
    /// the whole model as simplified to print resolution, when the last run simplified it
    pub simplified: Option<DisplayMesh>,
    /// the files still to write after `run` (see `write_files`)
    pub files_left: Option<Files>,
    /// false: clean_full.stl is left to the front end, which joins the parts when it is saved
    pub make_full: bool,
}

struct SessionSink<'a, 'h> {
    files: &'a mut Vec<(String, Vec<u8>)>,
    views: &'a mut Vec<(String, Vec<u8>)>,
    model: Option<&'a mut Option<DisplayMesh>>,
    simplified: Option<&'a mut Option<DisplayMesh>>,
    make_full: bool,
    cancelled: &'h dyn Fn() -> bool,
    on_file: Option<&'a mut OnFile<'h>>,
}

impl Sink for SessionSink<'_, '_> {
    fn put(&mut self, path: &str, data: Vec<u8>) -> Result<(), String> {
        self.files.retain(|(p, _)| p != path);
        if let Some(f) = self.on_file.as_mut() {
            if f(path, &data) {
                return Ok(());
            }
        }
        self.files.push((path.to_string(), data));
        Ok(())
    }
    fn cancelled(&self) -> bool {
        (self.cancelled)()
    }
    fn model(&mut self, pv: &[[f64; 3]], f: &[[u32; 3]]) {
        if let Some(m) = self.model.as_mut() {
            **m = Some((pv.iter().flat_map(|p| p.map(|x| x as f32)).collect(), f.iter().flatten().copied().collect()));
        }
    }
    fn view(&mut self, path: &str, data: Vec<u8>) {
        self.views.retain(|(p, _)| p != path);
        self.views.push((path.to_string(), data));
    }
    fn simplified(&mut self, m: &Mesh) {
        if let Some(s) = self.simplified.as_mut() {
            **s = Some(crate::simplify::display_mesh(m, crate::simplify::VIEW_MAX_TRIS));
        }
    }
    fn wants_full(&self) -> bool {
        self.make_full
    }
}

impl Session {
    /// `make_full`: whether runs write clean_full.stl (see the field).
    pub fn new(make_full: bool) -> Session {
        Session { make_full, ..Session::default() }
    }

    /// A model just read (welded STL or a 3MF's plate), to prepare.
    pub fn set_mesh(&mut self, m: Mesh) {
        *self = Session::new(self.make_full);
        self.mesh = Some(m);
    }

    pub fn loaded(&self) -> bool {
        self.prep.is_some() || self.mesh.is_some()
    }

    /// Prepares the model read (units, elements, stairs; fast: the exterior analysis waits for
    /// the first run), or redoes it for other units; returns `info`.
    pub fn prepare(&mut self, name: &str, units: &str, from_scale: f64, log: &mut dyn FnMut(&str)) -> Result<Value, String> {
        let p = match self.prep.take() {
            Some(p) if p.units_opt == units && p.from_opt == from_scale => p,
            Some(p) => p.change_units(units, from_scale, name, log)?,
            None => Prepared::new(self.mesh.take().ok_or("load the STL first")?, units, from_scale, name, 0, log)?,
        };
        self.prep = Some(p);
        Ok(self.info())
    }

    /// What a page shows before any run: {unit, why, from_scale, factor (to metres), min_m,
    /// size_m, elements, stairs, triangles}.
    pub fn info(&self) -> Value {
        let Some(p) = &self.prep else { return Value::Null };
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for q in &p.mesh.p {
            for k in 0..3 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        json!({"unit": p.unit, "why": p.why, "from_scale": p.from_scale, "factor": p.factor,
            "min_m": lo, "size_m": [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]], "elements": p.starts.len() - 1,
            "stairs": p.stairs.len(), "triangles": p.mesh.f.len()})
    }

    /// The prepared model as loaded (every element, metres) for display, at most about
    /// `max_tris` triangles.
    pub fn raw_mesh(&self, max_tris: usize) -> Option<DisplayMesh> {
        self.prep.as_ref().map(|p| crate::simplify::display_mesh(&p.mesh, max_tris))
    }

    /// Runs the pipeline up to the plates (report, part and plate STLs); the 3MF files and
    /// images are left for `write_files`. With `want_model`, the cleaned model is kept in
    /// `model` for a 3D preview.
    pub fn run(&mut self, name: &str, o: &Opts, want_model: bool, hooks: &mut Hooks) -> Result<Value, String> {
        self.files.clear();
        self.views.clear();
        self.model = None;
        self.simplified = None;
        self.files_left = None;
        if self.prep.is_none() {
            let mesh = self.mesh.take().ok_or("load the STL first")?;
            self.prep = Some(Prepared::new(mesh, &o.units, o.from_scale, name, 0, hooks.log)?);
        }
        let Session { prep, files, views, model, simplified, files_left, make_full, .. } = self;
        let Hooks { log, cancelled, on_file } = hooks;
        let mut sink = SessionSink { files, views, model: want_model.then_some(model), simplified: Some(simplified), make_full: *make_full, cancelled: *cancelled, on_file: on_file.as_deref_mut() };
        let (rep, left) = run_staged(prep, name, o, &mut sink, &mut **log)?;
        *files_left = left;
        Ok(rep)
    }

    /// Writes what `run` left (3MF files, images, report.json); returns the final report.
    pub fn write_files(&mut self, hooks: &mut Hooks) -> Result<Value, String> {
        let left = self.files_left.take().ok_or("nothing to write: run first")?;
        let Session { files, views, make_full, .. } = self;
        let Hooks { log, cancelled, on_file } = hooks;
        let mut sink = SessionSink { files, views, model: None, simplified: None, make_full: *make_full, cancelled: *cancelled, on_file: on_file.as_deref_mut() };
        left.write(&mut sink, &mut **log)
    }

    /// The run's files become the ones of the last finished run (`last`).
    pub fn keep_outputs(&mut self) {
        self.last = std::mem::take(&mut self.files);
    }

    /// Drops the files of the run in progress (it stopped).
    pub fn clear_outputs(&mut self) {
        self.files.clear();
        self.views.clear();
        self.files_left = None;
    }

    /// [path, bytes] of the run's files.
    pub fn file_list(&self) -> Vec<(String, usize)> {
        self.files.iter().map(|(p, d)| (p.clone(), d.len())).collect()
    }

    /// [path, bytes] of the view-only meshes.
    pub fn view_list(&self) -> Vec<(String, usize)> {
        self.views.iter().map(|(p, d)| (p.clone(), d.len())).collect()
    }

    /// A file of the run, removed from the session; empty if missing.
    pub fn take_file(&mut self, path: &str) -> Vec<u8> {
        let i = self.files.iter().position(|(p, _)| p == path);
        i.map(|i| self.files.remove(i).1).unwrap_or_default()
    }

    /// A file of the run, a view mesh or a file of the last finished run, by path.
    pub fn find(&self, path: &str) -> Option<&[u8]> {
        self.files.iter().chain(&self.views).chain(&self.last).find(|(p, _)| p == path).map(|(_, d)| &d[..])
    }
}
