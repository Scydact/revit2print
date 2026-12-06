//! revit2print desktop app: the web page (rust/web) in a native window, with the core running
//! natively instead of as WASM. The page talks to these commands through `native.ts`, which
//! stands in for the web worker (same messages), so the page itself barely changes.
//!
//! Heavy commands run on the blocking pool (a plain command would run on the main thread and
//! freeze the window). Logs, read progress and written files go to the page as events
//! (`r2p-log`, `r2p-read`, `r2p-file`); step progress is polled (`progress`); `cancel` sets a
//! flag the pipeline checks between stages, files and STL chunks.
//!
//! Large results (meshes, files) are staged in an outbox and pulled by the page in 4 MB
//! chunks (`outbox`): one IPC response of hundreds of MB is slow and freezes the page while it
//! arrives (Tested, WebKitGTK: 200 MB in one response 59 MB/s with the page blocked 3 s;
//! in 4 MB chunks 528 MB/s, never blocked over 0.02 s).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use r2p_core::pipeline::{self, Opts, Prepared, Sink};
use r2p_core::Mesh;
use serde_json::{json, Value};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::Instant;
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

mod selftest;

static CANCEL: AtomicBool = AtomicBool::new(false);
const CHUNK: usize = 16 << 20;

/// One loaded model; its exterior analysis is kept between runs. Output files stay here: the
/// page gets only what it shows (meshes, images) and saves the rest with `save_outputs`.
#[derive(Default)]
struct Session {
    prep: Option<Prepared>,
    /// files of the run in progress
    files: Vec<(String, Vec<u8>)>,
    /// files of the last finished run (split or scale only), what the Files tab offers; a
    /// Clean after it leaves them
    last: Vec<(String, Vec<u8>)>,
    model: Option<(Vec<f32>, Vec<u32>)>,
    /// the model as simplified to print resolution (display mesh), when the last run did it
    simplified: Option<(Vec<f32>, Vec<u32>)>,
    files_left: Option<pipeline::Files>,
    /// meshes for the 3D view only, of the run in progress (plate labels): never output files
    views: Vec<(String, Vec<u8>)>,
}

#[derive(Default)]
struct St(Mutex<Session>, Mutex<Vec<u8>>);

struct NSink<'a> {
    files: &'a mut Vec<(String, Vec<u8>)>,
    views: &'a mut Vec<(String, Vec<u8>)>,
    model: &'a mut Option<(Vec<f32>, Vec<u32>)>,
    /// (run only)
    simplified: Option<&'a mut Option<(Vec<f32>, Vec<u32>)>>,
    want_model: bool,
    app: Option<&'a AppHandle>,
    t0: Instant,
}
impl Sink for NSink<'_> {
    fn put(&mut self, path: &str, data: Vec<u8>) -> Result<(), String> {
        if let Some(a) = self.app {
            let _ = a.emit("r2p-file", json!({"path": path, "bytes": data.len(), "t": self.t0.elapsed().as_secs_f64()}));
        }
        self.files.retain(|(p, _)| p != path);
        self.files.push((path.to_string(), data));
        Ok(())
    }
    fn model(&mut self, pv: &[[f64; 3]], f: &[[u32; 3]]) {
        if self.want_model {
            *self.model = Some((pv.iter().flat_map(|p| p.map(|x| x as f32)).collect(), f.iter().flatten().copied().collect()));
        }
    }
    fn simplified(&mut self, m: &r2p_core::Mesh) {
        if let Some(s) = self.simplified.as_mut() {
            **s = Some(r2p_core::simplify::display_mesh(m, r2p_core::simplify::VIEW_MAX_TRIS));
        }
    }
    fn view(&mut self, path: &str, data: Vec<u8>) {
        self.views.retain(|(p, _)| p != path);
        self.views.push((path.to_string(), data));
    }
    fn cancelled(&self) -> bool {
        CANCEL.load(Relaxed)
    }
}

/// Runs `f` with the session on the blocking pool.
async fn with_session<T: Send + 'static>(app: AppHandle, f: impl FnOnce(&AppHandle, &mut Session) -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let st = app.state::<St>();
        let mut s = st.0.lock().map_err(|_| "the session is broken: restart the app".to_string())?;
        f(&app, &mut s)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn logger(app: &AppHandle, timed: bool) -> impl FnMut(&str) + '_ {
    let t0 = Instant::now();
    move |s: &str| {
        let line = if timed { format!("[{:6.1}s] {s}", t0.elapsed().as_secs_f64()) } else { s.to_string() };
        let _ = app.emit("r2p-log", line);
    }
}

/// A mesh as one binary: [u32 count of floats][f32 xyz...][u32 indices...], little endian.
fn mesh_bin(pos: &[f32], idx: &[u32]) -> Vec<u8> {
    let mut b = Vec::with_capacity(4 + 4 * (pos.len() + idx.len()));
    b.extend_from_slice(&(pos.len() as u32).to_le_bytes());
    pos.iter().for_each(|x| b.extend_from_slice(&x.to_le_bytes()));
    idx.iter().for_each(|x| b.extend_from_slice(&x.to_le_bytes()));
    b
}

/// Stages `data` for the page to pull with `outbox`; returns its size.
fn stage(app: &AppHandle, data: Vec<u8>) -> Result<usize, String> {
    let n = data.len();
    *app.state::<St>().1.lock().map_err(|e| e.to_string())? = data;
    Ok(n)
}

/// `len` bytes from `offset` of what was staged; the last chunk frees it.
#[tauri::command]
async fn outbox(app: AppHandle, offset: usize, len: usize) -> Result<Response, String> {
    let st = app.state::<St>();
    let mut b = st.1.lock().map_err(|e| e.to_string())?;
    let end = (offset + len).min(b.len());
    let chunk = b.get(offset..end).ok_or("outbox: out of range")?.to_vec();
    if end == b.len() {
        *b = Vec::new();
    }
    Ok(Response::new(chunk))
}

#[tauri::command]
fn mode() -> String {
    format!("native, {} threads", rayon::current_num_threads())
}

/// [step, done, total] of the running step (see r2p_core::progress).
#[tauri::command]
fn progress() -> [u32; 3] {
    let (a, b, c) = r2p_core::progress::get();
    [a, b, c]
}

#[tauri::command]
fn cancel() {
    CANCEL.store(true, Relaxed);
}

/// The STL or 3MF to open, from the system's file dialog (None: cancelled).
#[tauri::command]
async fn pick_stl(app: AppHandle) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog().file().add_filter("STL or 3MF", &["stl", "STL", "3mf", "3MF"]).blocking_pick_file().map(|p| p.into_path().map(|p| p.to_string_lossy().into_owned()).map_err(|e| e.to_string())).transpose()
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Reads, welds and prepares the STL or 3MF at `path` (`r2p-read` events);
/// returns what the page shows before any run (see the WASM `prepare`).
#[tauri::command]
async fn load(app: AppHandle, path: String, name: String, units: String, from: f64) -> Result<Value, String> {
    CANCEL.store(false, Relaxed);
    with_session(app, move |app, s| {
        *s = Session::default();
        let total = std::fs::metadata(&path).map_err(|e| format!("{path}: {e}"))?.len();
        let mut lg = logger(app, false);
        let t0 = Instant::now();
        let mesh = if pipeline::is_3mf(&name) {
            // a 3MF is a ZIP: read whole, then unpacked and placed in one call
            let data = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
            let _ = app.emit("r2p-read", json!({"pass": 1, "bytes": total, "total": total}));
            let (m, note) = pipeline::load_3mf(&data)?;
            lg(&note);
            let _ = app.emit("r2p-read", json!({"pass": 2, "bytes": total, "total": total}));
            m
        } else {
            read_stl(app, &path, total)?
        };
        lg(&format!("read in {:.1} s, {} welded vertices", t0.elapsed().as_secs_f64(), mesh.p.len()));
        let p = Prepared::new(mesh, &units, from, &name, 0, &mut lg)?;
        let info = info(&p);
        s.prep = Some(p);
        Ok(info)
    })
    .await
}

/// Two streaming passes over an STL (bounds, then weld), with `r2p-read` events per chunk.
fn read_stl(app: &AppHandle, path: &str, total: u64) -> Result<Mesh, String> {
        let mut pass = 0;
        pipeline::load(total, &mut |feed| {
            pass += 1;
            let mut f = std::fs::File::open(&path).map_err(|e| format!("{path}: {e}"))?;
            let mut buf = vec![0u8; CHUNK];
            let mut done = 0u64;
            loop {
                if CANCEL.load(Relaxed) {
                    return Err(pipeline::CANCELLED.into());
                }
                let n = read_full(&mut f, &mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                feed(&buf[..n]);
                done += n as u64;
                let _ = app.emit("r2p-read", json!({"pass": pass, "bytes": done, "total": total}));
            }
            Ok(())
        })
}

fn read_full(f: &mut std::fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

fn info(p: &Prepared) -> Value {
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

/// The loaded model for display (every element, metres, simplified above VIEW_MAX_TRIS), as
/// `mesh_bin`, staged (returns the size).
#[tauri::command]
async fn raw_mesh(app: AppHandle) -> Result<usize, String> {
    with_session(app, |app, s| {
        let p = s.prep.as_ref().ok_or("load the STL first")?;
        let (pos, idx) = r2p_core::simplify::display_mesh(&p.mesh, r2p_core::simplify::VIEW_MAX_TRIS);
        stage(app, mesh_bin(&pos, &idx))
    })
    .await
}

/// Runs the pipeline up to the plates (see the WASM `run`); returns the report.
#[tauri::command]
async fn run(app: AppHandle, name: String, opts: Value, want_model: bool) -> Result<Value, String> {
    CANCEL.store(false, Relaxed);
    with_session(app, move |app, s| {
        let o = Opts::from_json(&opts)?;
        s.files.clear();
        s.views.clear();
        s.model = None;
        s.simplified = None;
        s.files_left = None;
        let mut lg = logger(app, true);
        if s.prep.is_none() {
            return Err("load the STL first".into());
        }
        let Session { prep, files, views, model, simplified, files_left, .. } = s;
        let mut sink = NSink { files, views, model, simplified: Some(simplified), want_model, app: None, t0: Instant::now() };
        let (rep, left) = pipeline::run_staged(prep, &name, &o, &mut sink, &mut lg)?;
        *files_left = left;
        Ok(rep)
    })
    .await
}

/// Writes what `run` left (3MF files, images, report.json), with an `r2p-file` event per
/// file; returns the final report.
#[tauri::command]
async fn write_files(app: AppHandle) -> Result<Value, String> {
    with_session(app, |app, s| {
        let left = s.files_left.take().ok_or("nothing to write: run first")?;
        let mut lg = logger(app, true);
        let Session { files, views, model, .. } = s;
        let mut sink = NSink { files, views, model, simplified: None, want_model: false, app: Some(app), t0: Instant::now() };
        left.write(&mut sink, &mut lg)
    })
    .await
}

/// The cleaned model of the last run (when asked for), as `mesh_bin`, staged.
/// The model as simplified to print resolution, when the last run simplified it (else empty).
#[tauri::command]
async fn simplified_mesh(app: AppHandle) -> Result<usize, String> {
    with_session(app, |app, s| {
        let (p, i) = s.simplified.take().unwrap_or_default();
        stage(app, mesh_bin(&p, &i))
    })
    .await
}

#[tauri::command]
async fn model_mesh(app: AppHandle) -> Result<usize, String> {
    with_session(app, |app, s| {
        let (p, i) = s.model.take().unwrap_or_default();
        stage(app, mesh_bin(&p, &i))
    })
    .await
}

/// Output files of the last run: [path, bytes].
#[tauri::command]
async fn files(app: AppHandle) -> Result<Vec<(String, usize)>, String> {
    with_session(app, |_, s| Ok(s.files.iter().map(|(p, d)| (p.clone(), d.len())).collect())).await
}

/// The view-only meshes of the run (plate labels): [path, bytes].
#[tauri::command]
async fn views(app: AppHandle) -> Result<Vec<(String, usize)>, String> {
    with_session(app, |_, s| Ok(s.views.iter().map(|(p, d)| (p.clone(), d.len())).collect())).await
}

/// The output files (or view meshes) `paths`, one after the other (sizes as `files` and
/// `views` give them), staged.
#[tauri::command]
async fn files_bin(app: AppHandle, paths: Vec<String>) -> Result<usize, String> {
    with_session(app, move |app, s| {
        let mut b = vec![];
        for p in &paths {
            let d = s.files.iter().chain(&s.views).chain(&s.last).find(|(q, _)| q == p).ok_or_else(|| format!("no file {p}"))?;
            b.extend_from_slice(&d.1);
        }
        stage(app, b)
    })
    .await
}

/// The run's files become the ones the Files tab offers (a split or scale only finished).
#[tauri::command]
async fn keep_outputs(app: AppHandle) -> Result<(), String> {
    with_session(app, |_, s| {
        s.last = std::mem::take(&mut s.files);
        Ok(())
    })
    .await
}

/// Drops the files of a run that stopped.
#[tauri::command]
async fn clear_outputs(app: AppHandle) -> Result<(), String> {
    with_session(app, |_, s| {
        s.files.clear();
        s.files_left = None;
        Ok(())
    })
    .await
}

/// Saves output files of the last finished run where the user picks: one file as itself,
/// several as a ZIP named `zip_name`, each under the folder `prefix` (may be empty). Written
/// straight from here, no copy through the page. False when the dialog was cancelled.
#[tauri::command]
async fn save_outputs(app: AppHandle, paths: Vec<String>, zip_name: Option<String>, prefix: String) -> Result<bool, String> {
    let (name, data) = with_session(app.clone(), move |_, s| {
        let get = |p: &String| s.last.iter().find(|(q, _)| q == p).map(|f| &f.1).ok_or_else(|| format!("no file {p}: run again"));
        match (&zip_name, paths.as_slice()) {
            (None, [p]) => Ok((p.rsplit('/').next().unwrap_or(p).to_string(), get(p)?.clone())),
            _ => {
                let mut z = r2p_core::zip::ZipWriter::default();
                for p in &paths {
                    z.add(&if prefix.is_empty() { p.clone() } else { format!("{prefix}/{p}") }, get(p)?);
                }
                Ok((zip_name.clone().unwrap_or_else(|| "files.zip".into()), z.finish()))
            }
        }
    })
    .await?;
    save_dialog(app, name, data).await
}

async fn save_dialog(app: AppHandle, name: String, data: Vec<u8>) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_string());
        let mut d = app.dialog().file().set_file_name(&name);
        if let Some(e) = &ext {
            d = d.add_filter(e.to_uppercase(), &[e.as_str()]);
        }
        let p = match selftest::save_dir() {
            Some(dir) => dir.join(&name),
            None => {
                let Some(p) = d.blocking_save_file() else { return Ok(false) };
                p.into_path().map_err(|e| e.to_string())?
            }
        };
        std::fs::write(&p, &data).map_err(|e| format!("{}: {e}", p.display()))?;
        Ok(true)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Saves the request body (raw bytes) where the user picks, the name in header x-name
/// (URI-encoded). Returns false when the dialog was cancelled.
#[tauri::command]
async fn save_bytes(app: AppHandle, request: Request<'_>) -> Result<bool, String> {
    let InvokeBody::Raw(data) = request.body() else { return Err("expected raw bytes".into()) };
    let data = data.clone();
    let name = request.headers().get("x-name").and_then(|v| v.to_str().ok()).map(uri_decode).unwrap_or_else(|| "file".into());
    save_dialog(app, name, data).await
}

fn uri_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Release builds abort on a panic (workspace profile), which would close the window with no
/// word: the message is shown first, in a dialog (printed instead in a self-test).
fn crash_dialog(app: &AppHandle) {
    let h = app.clone();
    let main = std::thread::current().id();
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let m = info.to_string();
        prev(info);
        if selftest::on() {
            println!("[selftest] CRASH {}", m.replace('\n', " "));
            return;
        }
        // (the core runs off the main thread, which shows the dialog; a panic on the main
        // thread itself cannot wait for it)
        if std::thread::current().id() != main {
            h.dialog()
                .message(format!("revit2print stopped with an error and will close:\n\n{m}\n\nYour input file is unchanged. Please report this with the steps that led to it."))
                .title("revit2print stopped")
                .kind(tauri_plugin_dialog::MessageDialogKind::Error)
                .blocking_show();
        }
    }));
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            crash_dialog(app.handle());
            Ok(())
        })
        .manage(St::default())
        .invoke_handler(tauri::generate_handler![mode, progress, cancel, pick_stl, load, raw_mesh, run, write_files, model_mesh, simplified_mesh, files, views, files_bin, outbox, keep_outputs, clear_outputs, save_outputs, save_bytes, selftest::selftest_out, selftest::selftest_exit])
        .on_page_load(selftest::on_page_load)
        .run(tauri::generate_context!())
        .expect("error while running revit2print");
}
