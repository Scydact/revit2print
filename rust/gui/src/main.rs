//! revit2print GUI (egui): same workflow as revit2print_gui.py, one native
//! executable, no Python. Pick an STL (or drop it on the window), check, run.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use eframe::egui;
use r2p_core::pipeline::{self, Opts, Sink, BEDS};
use r2p_core::printers;
use r2p_core::render::g;
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};

/// Loaded model + exterior analysis, kept between runs on the same file.
type Cache = Arc<Mutex<Option<(String, Option<pipeline::Prepared>)>>>;
use std::time::Instant;

const SCALES: [&str; 8] = ["50", "75", "100", "125", "150", "200", "250", "300"];
const UNITS: [&str; 6] = ["auto", "m", "mm", "cm", "ft", "in"];
const H_STL: &str = "Binary or ASCII STL exported from a Revit 3D view. Do not merge or simplify on export: the tool relies on Revit writing each element as its own block of triangles.";
const H_OUT: &str = "Folder for the print files. Empty: a new folder next to the STL, named after the scale and bed.";
const H_SCALE: &str = "Architectural scale denominator: 75 means 1:75. A bigger number gives a smaller model and fewer pieces.";
const H_BED: &str = "A real printer (from OrcaSlicer's profiles) sets the bed size, minus no-go zones such as the Bambu cutter corner, and adds all_plates_orca_bambu.3mf, which opens with that printer's settings in OrcaSlicer or Bambu Studio. A generic bed only sets the size. Pieces are cut to fit, minus the brim margin on each side.";
const GENERIC: &str = "Generic";
const H_CUSTOM: &str = "Custom bed: usable width, depth and height in mm.";
const H_UNITS: &str = "Units of the Revit export. Auto detects them from the floor-to-floor height; set them if the log shows a wrong guess.";
const H_OPT: &str = "Prints each piece in the pose that needs the fewest supports (overhangs steeper than 45 degrees): upright unless another side down is clearly better and stands stable on the bed. Plates are then packed tallest first, so pieces of similar height share plates, turning pieces 90 degrees in plan to fit more. The parts/ files stay in assembly position.";
const H_LAY: &str = "With Optimise plates: lets a piece print on its side or upside down when that needs clearly fewer supports. Off: every piece upright, which usually fits more pieces per plate but needs more supports under slabs and roofs.";
const H_PLAB: &str = "Prints each piece's name (P01, P02...) one layer high on the plate, in front of the piece, so pieces are easy to tell apart after printing even when they are too small to carry a name. In the 3MF files only; the packer keeps an 8 mm strip in front of each piece for it.";
const H_PLAN: &str = "Turns the model about the vertical axis before cutting, so cuts and the bed follow the building's own walls. Empty: auto (main wall direction; kept only if it does not need more pieces). 0: off. A number: degrees counterclockwise. Floors and walls always stay level.";
const H_FROM: &str = "For an STL that is already a scale model (in mm), its scale: it is scaled back to real size before cleaning and splitting, and kept at that scale unless you set another. Empty: auto, from the file name (e.g. _1-200) or the storey height, when units are auto.";
const H_MARGIN: &str = "Free space kept in X and Y on each side of a piece for brim or skirt. Default 2.5, so more levels print whole; keep the slicer brim within it (the log warns when pieces sit that close to the edge). 5 leaves room for a normal brim but may split more pieces.";
const H_THR: &str = "How much of the open sky an element must see to stay (0 to 1). Raise if interior walls survive; lower if exterior walls in light wells or courtyards disappear. Default 0.04.";
const H_MINF: &str = "Elements thinner than this at print scale are dropped (glass, railings, mullions). Use your nozzle width; 0 keeps everything.";
const H_KEEP: &str = "Keeps interior walls, rooms and furniture, not only what is visible from outside. With split by floor this makes floor-plan cross-sections. Parts too thin to print (min feature) are still removed.";
const H_ROT: &str = "By default the model turns 90 degrees in plan when that needs fewer pieces.";
const H_EXPL: &str = "Adds exploded.png: the pieces pulled apart, one colour each.";
const H_3MF: &str = "Also writes 3MF files: plates/plate_NN.3mf (one per plate, any slicer) and, with a real printer, all_plates_orca_bambu.3mf (every plate in one project that opens with that printer's settings in OrcaSlicer or Bambu Studio; split into files of 36 plates when there are more, since those slicers crash above 36).";
const H_LBL: &str = "Writes piece names (P01, P02...) on the exploded view.";
const H_FLOORS: &str = "Cuts between storeys so each floor lifts off: one piece per floor, or per 2 or 3 floors. Floors are found from large horizontal slab faces. Cuts for the bed size in X and Y still apply, and a stack taller than the bed gets an extra cut.";
const H_SLIVERS: &str = "Bodies that hang below a slab (beam drops, soffits) and end up in the piece under the cut, touching only the cut plane: printed upright they start in mid-air. Attach (default): moved to the piece above, or dropped when that piece would no longer fit the bed. Drop: removed. Keep: left loose. A warning says when there are any.";
const H_FLOORCUT: &str = "Under slab: each piece carries its own floor slab and the storey below stays open on top, so lifting a floor shows the rooms below; pieces stand on their slab and print without supports. Slab top: the slab stays with the storey below as its ceiling.";
const H_CHECK: &str = "Cleans the model and plans the cuts, then reports size, cut positions and pieces per scale. Writes only report.json. The slow part (reading and exterior analysis) is kept, so Run afterwards and changes of scale, bed, threshold or min feature are fast.";
const H_RUN: &str = "Cleans, scales and cuts the model, packs the plates and writes all print files.";


enum Msg {
    Log(String),
    Done { out: PathBuf, dry: bool, res: Result<Value, String> },
}

struct DirSink(PathBuf);
impl Sink for DirSink {
    fn put(&mut self, path: &str, data: Vec<u8>) -> Result<(), String> {
        let p = self.0.join(path);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        std::fs::write(&p, data).map_err(|e| format!("{}: {e}", p.display()))
    }
}

struct Viewer {
    title: String,
    tex: egui::TextureHandle,
    open: bool,
}

struct App {
    input: String,
    output: String,
    scale: String,
    /// printer vendor in the picker; "Generic" means a plain bed size
    vendor: String,
    /// Orca machine preset name of the chosen printer (vendor != Generic)
    printer: String,
    bed: String,
    custom: [String; 3],
    units: String,
    /// scale of an STL that is already a scale model; empty = detect
    from_scale: String,
    /// plan rotation about Z: empty = auto, 0 = off, else degrees
    plan_angle: String,
    /// STL path for which the user set the scale (otherwise a scale model keeps its own)
    scale_for: String,
    /// STL path the file-specific fields belong to
    last_input: String,
    margin: String,
    threshold: String,
    min_feature: String,
    keep_interior: bool,
    no_rotate: bool,
    exploded: bool,
    labels: bool,
    threemf: bool,
    optimise_plates: bool,
    lay_down: bool,
    plate_labels: bool,
    floors: usize,
    floor_cut_top: bool,
    slivers: String,
    log: String,
    rx: Option<Receiver<Msg>>,
    cache: Cache,
    started: Option<Instant>,
    last_out: Option<PathBuf>,
    has_run: bool,
    viewers: Vec<Viewer>,
    // automated screenshots for docs/tests (R2P_AUTORUN, R2P_SCREENSHOT, R2P_SHOW)
    auto: Option<(String, String)>,
    shot_after: Option<u32>,
    /// last settings written to disk
    saved: String,
}

impl Default for App {
    fn default() -> Self {
        App {
            input: String::new(),
            output: String::new(),
            scale: "100".into(),
            vendor: "BBL".into(),
            printer: "Bambu Lab P1S 0.4 nozzle".into(),
            bed: "bambu".into(),
            custom: ["256".into(), "256".into(), "256".into()],
            units: "auto".into(),
            from_scale: String::new(),
            plan_angle: String::new(),
            scale_for: String::new(),
            last_input: String::new(),
            margin: "2.5".into(),
            threshold: "0.04".into(),
            min_feature: "0.4".into(),
            keep_interior: false,
            no_rotate: false,
            exploded: true,
            labels: true,
            threemf: true,
            optimise_plates: false,
            lay_down: true,
            plate_labels: false,
            floors: 0,
            floor_cut_top: false,
            slivers: "attach".into(),
            log: "Pick a Revit STL (or drop it on this window), choose scale and bed, then run Check first to see piece counts per scale.\n".into(),
            rx: None,
            cache: Arc::new(Mutex::new(None)),
            started: None,
            last_out: None,
            has_run: false,
            viewers: vec![],
            auto: None,
            shot_after: None,
            saved: String::new(),
        }
    }
}

fn num(label: &str, s: &str) -> Result<f64, String> {
    s.trim().parse::<f64>().map_err(|_| format!("{label}: '{s}' is not a number"))
}

/// Saved options: ~/.config/revit2print/settings.json (Linux, XDG_CONFIG_HOME
/// honoured) or %APPDATA%\\revit2print\\settings.json (Windows).
fn settings_path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("revit2print").join("settings.json"))
}

impl App {
    fn settings(&self) -> Value {
        serde_json::json!({
            "scale": self.scale, "vendor": self.vendor, "printer": self.printer, "bed": self.bed, "custom": self.custom,
            "units": self.units, "margin": self.margin, "threshold": self.threshold, "min_feature": self.min_feature,
            "keep_interior": self.keep_interior, "no_rotate": self.no_rotate, "plan_angle": self.plan_angle, "exploded": self.exploded, "labels": self.labels,
            "threemf": self.threemf, "optimise_plates": self.optimise_plates, "lay_down": self.lay_down, "plate_labels": self.plate_labels, "floors": self.floors, "floor_cut_top": self.floor_cut_top, "slivers": self.slivers,
        })
    }

    fn apply_settings(&mut self, v: &Value) {
        let s = |k: &str, f: &mut String| if let Some(x) = v.get(k).and_then(|x| x.as_str()) { *f = x.to_string() };
        let b = |k: &str, f: &mut bool| if let Some(x) = v.get(k).and_then(|x| x.as_bool()) { *f = x };
        s("scale", &mut self.scale);
        s("vendor", &mut self.vendor);
        s("printer", &mut self.printer);
        s("bed", &mut self.bed);
        if let Some(c) = v.get("custom").and_then(|x| x.as_array()) {
            for (i, x) in c.iter().take(3).enumerate() {
                if let Some(x) = x.as_str() {
                    self.custom[i] = x.to_string();
                }
            }
        }
        s("units", &mut self.units);
        s("plan_angle", &mut self.plan_angle);
        s("slivers", &mut self.slivers);
        s("margin", &mut self.margin);
        s("threshold", &mut self.threshold);
        s("min_feature", &mut self.min_feature);
        b("keep_interior", &mut self.keep_interior);
        b("no_rotate", &mut self.no_rotate);
        b("exploded", &mut self.exploded);
        b("labels", &mut self.labels);
        b("threemf", &mut self.threemf);
        b("optimise_plates", &mut self.optimise_plates);
        b("lay_down", &mut self.lay_down);
        b("plate_labels", &mut self.plate_labels);
        b("floor_cut_top", &mut self.floor_cut_top);
        if let Some(n) = v.get("floors").and_then(|x| x.as_u64()) {
            self.floors = (n as usize).min(3);
        }
        // a printer that is no longer in the list falls back to the default
        if self.vendor != GENERIC && !printers::all().iter().any(|p| p.name == self.printer && p.vendor == self.vendor) {
            let d = App::default();
            (self.vendor, self.printer) = (d.vendor, d.printer);
        }
    }

    /// Write the options when they changed since the last save.
    fn save_settings(&mut self) {
        let s = self.settings().to_string();
        if s != self.saved {
            if let Some(p) = settings_path() {
                let _ = p.parent().map(std::fs::create_dir_all);
                let _ = std::fs::write(&p, &s);
            }
            self.saved = s;
        }
    }

    fn opts(&self, dry: bool) -> Result<(Opts, PathBuf, PathBuf), String> {
        let stl = PathBuf::from(self.input.trim());
        if !stl.is_file() {
            return Err("Choose an existing STL file.".into());
        }
        // "1:75" or "75" both mean 1:75
        let scale = num("Scale", self.scale.trim().strip_prefix("1:").unwrap_or(&self.scale))?;
        let from = self.from_scale.trim().strip_prefix("1:").unwrap_or(self.from_scale.trim());
        let from_scale = if from.is_empty() { 0.0 } else { num("File already at 1:", from)? };
        if !(from_scale.is_finite() && from_scale >= 0.0) {
            return Err("File already at 1: must be empty or a positive number.".into());
        }
        if !(scale.is_finite() && scale > 0.0) {
            return Err("Scale must be a positive number, e.g. 1 for 1:1 or 75 for 1:75.".into());
        }
        let printer = (self.vendor != GENERIC).then(|| self.printer.clone());
        let bed_name = if let Some(p) = &printer {
            p.trim_end_matches(" 0.4 nozzle").replace(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-', "-")
        } else if self.bed == "custom" {
            format!("{}x{}x{}", r2p_core::render::g(num("W", &self.custom[0])?), r2p_core::render::g(num("D", &self.custom[1])?), r2p_core::render::g(num("H", &self.custom[2])?))
        } else {
            self.bed.clone()
        };
        let o = Opts {
            scale,
            // a printer brings its own bed; the generic one is then unused
            bed: if printer.is_some() { BEDS[0].1 } else { pipeline::parse_bed(&bed_name)? },
            units: self.units.clone(),
            margin: num("Brim margin", &self.margin)?,
            threshold: num("Exterior threshold", &self.threshold)? as f32,
            min_feature: num("Min feature", &self.min_feature)?,
            keep_interior: self.keep_interior,
            no_rotate: self.no_rotate,
            dry_run: dry,
            exploded: self.exploded,
            labels: self.labels,
            threemf: self.threemf,
            optimise_plates: self.optimise_plates,
            lay_down: self.lay_down,
            plate_labels: self.plate_labels,
            floors: self.floors,
            floor_cut_top: self.floor_cut_top,
            slivers: r2p_core::sliver::SliverMode::parse(&self.slivers)?,
            printer,
            seed: 0,
            from_scale,
            plan_angle: match self.plan_angle.trim() {
                "" | "auto" => None,
                "off" => Some(0.0),
                a => Some(num("Plan rotation", a)?),
            },
            scale_from_file: self.scale_for != self.input,
            ..Opts::default()
        };
        let out = if self.output.trim().is_empty() {
            let stem = stl.file_stem().unwrap_or_default().to_string_lossy().to_string();
            stl.with_file_name(format!("{stem}_print_1-{}_{bed_name}", r2p_core::render::g(scale)))
        } else {
            PathBuf::from(self.output.trim())
        };
        Ok((o, stl, out))
    }

    fn start(&mut self, dry: bool, ctx: &egui::Context) {
        if self.rx.is_some() {
            return;
        }
        let (o, stl, out) = match self.opts(dry) {
            Ok(x) => x,
            Err(e) => {
                self.say(&format!("\nERROR: {e}\n"));
                return;
            }
        };
        self.say(&format!("\n=== {}: {} ===\n", if dry { "Check" } else { "Run" }, stl.file_name().unwrap_or_default().to_string_lossy()));
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.started = Some(Instant::now());
        let ctx = ctx.clone();
        let cache = self.cache.clone();
        std::thread::spawn(move || work(stl, out, o, dry, tx, ctx, cache));
    }

    fn say(&mut self, s: &str) {
        self.log.push_str(s);
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.rx else { return };
        let mut done = None;
        let mut lines = vec![];
        loop {
            match rx.try_recv() {
                Ok(Msg::Log(s)) => lines.push(s),
                Ok(Msg::Done { out, dry, res }) => done = Some((out, dry, res)),
                Err(TryRecvError::Empty) => break,
                // the worker thread ended without a result (it panicked): unlock the buttons
                Err(TryRecvError::Disconnected) => {
                    if done.is_none() {
                        done = Some((PathBuf::new(), false, Err("the run stopped unexpectedly (internal error); the log above shows how far it got".into())));
                    }
                    break;
                }
            }
        }
        for l in lines {
            self.say(&l);
        }
        if let Some((out, dry, res)) = done {
            self.rx = None;
            self.started = None;
            match res {
                Ok(rep) => {
                    self.last_out = Some(out.clone());
                    // a scale model keeps its scale until the user sets one for this file
                    if let (Some(k), true) = (rep["from_scale"].as_f64(), self.scale_for != self.input) {
                        if self.scale != g(k) {
                            self.scale = g(k);
                            self.say(&format!("\nThe STL is a scale model at 1:{0}: scale set to 1:{0} (same size). Set another scale to resize it.\n", g(k)));
                        }
                    }
                    if dry {
                        let best = rep["pieces_by_scale"].as_object().map(|m| m.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(", ")).unwrap_or_default();
                        self.say(&format!("\nCHECK: size {} mm, {} pieces at {}.\nPieces per scale -> {best}\n", rep["model_size_mm"], rep["pieces"], rep["scale"].as_str().unwrap_or("")));
                    } else {
                        self.has_run = true;
                        self.say(&format!("\nDONE: {} pieces on {} plate(s). Print the files in plates{}.\n", rep["parts"].as_array().map(|a| a.len()).unwrap_or(0), rep["plates"], std::path::MAIN_SEPARATOR));
                    }
                    // warnings again at the end, where they are seen
                    for w in rep["warnings"].as_array().into_iter().flatten() {
                        self.say(&format!("WARNING: {}\n", w["message"].as_str().unwrap_or("")));
                    }
                }
                Err(e) => self.say(&format!("\nERROR: {e}\n")),
            }
            if self.auto.is_some() && dry && std::env::var("R2P_THEN_RUN").is_ok() {
                self.start(false, ctx);
                return;
            }
            if let Some((_, what)) = &self.auto {
                let what = what.clone();
                match what.as_str() {
                    "assembly" => self.show_img(ctx, "assembly.png", "Assembly map"),
                    "exploded" => self.show_img(ctx, "exploded.png", "Exploded view"),
                    _ => {}
                }
                self.shot_after = Some(60);
            }
        }
    }

    fn show_img(&mut self, ctx: &egui::Context, name: &str, title: &str) {
        let Some(dir) = &self.last_out else { return };
        let p = dir.join(name);
        match load_png(&p) {
            Ok(img) => {
                let tex = ctx.load_texture(name, img, egui::TextureOptions::LINEAR);
                self.viewers.retain(|v| v.title != title);
                self.viewers.push(Viewer { title: title.into(), tex, open: true });
            }
            Err(e) => self.say(&format!("\ncannot open {}: {e}\n", p.display())),
        }
    }
}

fn load_png(p: &Path) -> Result<egui::ColorImage, String> {
    let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let mut dec = png::Decoder::new(std::io::BufReader::new(f));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; r.output_buffer_size().ok_or("png too large")?];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width as usize, info.height as usize);
    let px = &buf[..info.buffer_size()];
    Ok(match info.color_type {
        png::ColorType::Rgba => egui::ColorImage::from_rgba_unmultiplied([w, h], px),
        png::ColorType::Rgb => egui::ColorImage::from_rgb([w, h], px),
        png::ColorType::Grayscale => egui::ColorImage::from_rgb([w, h], &px.iter().flat_map(|&g| [g, g, g]).collect::<Vec<_>>()),
        c => return Err(format!("unsupported png colour type {c:?}")),
    })
}

fn work(stl: PathBuf, out: PathBuf, o: Opts, dry: bool, tx: Sender<Msg>, ctx: egui::Context, cache: Cache) {
    let t0 = Instant::now();
    let txl = tx.clone();
    let ctxl = ctx.clone();
    let mut log = move |s: &str| {
        let _ = txl.send(Msg::Log(format!("[{:6.1}s] {s}\n", t0.elapsed().as_secs_f64())));
        ctxl.request_repaint();
    };
    let res = (|| {
        let md = std::fs::metadata(&stl).map_err(|e| e.to_string())?;
        let size = md.len();
        let key = format!("{}|{size}|{:?}", stl.display(), md.modified().ok());
        // a run that panicked poisons the lock: drop its half-updated model and go on
        let mut guard = cache.lock().unwrap_or_else(|e| {
            let mut g = e.into_inner();
            *g = None;
            g
        });
        let name = stl.file_name().unwrap_or_default().to_string_lossy().to_string();
        if let Some((k, prep)) = guard.as_mut() {
            if *k == key && prep.is_some() {
                log("model already loaded, reusing it");
                let r = pipeline::run_prepared(prep, &name, &o, &mut DirSink(out.clone()), &mut log);
                if r.is_err() && prep.is_none() {
                    *guard = None;
                }
                let r = r?;
                log(&format!("done -> {}", out.display()));
                return Ok(r);
            }
        }
        *guard = None; // free the previous model before reading a new one
        log(&format!("reading {:.0} MB", size as f64 / 1e6));
        let mesh = pipeline::load(size, &mut |f| {
            let mut fh = std::fs::File::open(&stl).map_err(|e| e.to_string())?;
            let mut buf = vec![0u8; 16 << 20];
            loop {
                let n = fh.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    return Ok(());
                }
                f(&buf[..n]);
            }
        })?;
        let mut prep = Some(pipeline::Prepared::new(mesh, &o.units, o.from_scale, &name, 0, &mut log)?);
        let r = pipeline::run_prepared(&mut prep, &name, &o, &mut DirSink(out.clone()), &mut log);
        *guard = Some((key, prep));
        let r = r?;
        log(&format!("done -> {}", out.display()));
        Ok(r)
    })();
    let _ = tx.send(Msg::Done { out, dry, res });
    ctx.request_repaint();
}

fn open_folder(p: &Path) {
    #[cfg(windows)]
    let cmd = "explorer";
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(all(not(windows), not(target_os = "macos")))]
    let cmd = "xdg-open";
    let _ = std::process::Command::new(cmd).arg(p).spawn();
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        self.poll(ctx);
        if self.auto.is_none() {
            self.save_settings();
        }
        // drag and drop
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if let Some(p) = dropped.into_iter().find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("stl"))) {
            self.input = p.display().to_string();
        }
        // automation: start once
        if let Some((stl, _)) = self.auto.clone() {
            if self.input.is_empty() {
                self.input = stl;
                self.scale = std::env::var("R2P_SCALE").unwrap_or_else(|_| "75".into());
                let dry = std::env::var("R2P_DRY").is_ok();
                self.start(dry, ctx);
            }
        }
        if let Some(n) = self.shot_after {
            if n == 0 {
                let c2 = ctx.clone();
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                    if let Ok(path) = std::env::var("R2P_SCREENSHOT") {
                        if let Ok(f) = std::fs::File::create(&path) {
                            let mut e = png::Encoder::new(f, img.size[0] as u32, img.size[1] as u32);
                            e.set_color(png::ColorType::Rgba);
                            e.set_depth(png::BitDepth::Eight);
                            if let Ok(mut w) = e.write_header() {
                                let _ = w.write_image_data(img.as_raw());
                            }
                        }
                    }
                    c2.send_viewport_cmd(egui::ViewportCommand::Close);
                    c2.request_repaint();
                })));
                self.shot_after = None;
            } else {
                self.shot_after = Some(n - 1);
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
            }
        }

        let running = self.rx.is_some();
        egui::Panel::top("setup").show(ui, |ui| {
            ui.add_space(6.0);
            for (label, is_in) in [("Revit STL", true), ("Output folder", false)] {
                let help = if is_in { H_STL } else { H_OUT };
                ui.horizontal(|ui| {
                    ui.add_sized([96.0, 20.0], egui::Label::new(label)).on_hover_text(help);
                    let w = (ui.available_width() - 90.0).max(120.0);
                    let (field, hint) = if is_in { (&mut self.input, "pick or drop an .stl file") } else { (&mut self.output, "empty = next to the STL") };
                    ui.add(egui::TextEdit::singleline(field).desired_width(w).hint_text(hint)).on_hover_text(help);
                    if ui.button("Browse...").on_hover_text(help).clicked() {
                        let picked = if is_in {
                            rfd::FileDialog::new().set_title("Revit STL export").add_filter("STL", &["stl", "STL"]).pick_file()
                        } else {
                            rfd::FileDialog::new().set_title("Output folder").pick_folder()
                        };
                        if let Some(p) = picked {
                            *field = p.display().to_string();
                        }
                    }
                });
            }
            ui.add_space(4.0);
            ui.separator();
            ui.strong("Print setup");
            ui.horizontal_wrapped(|ui| {
                ui.label("Scale 1 :").on_hover_text(H_SCALE);
                if self.input != self.last_input {
                    // a new file: its own scale-model scale is detected again
                    self.last_input = self.input.clone();
                    self.from_scale.clear();
                }
                let before = self.scale.clone();
                ui.add(egui::TextEdit::singleline(&mut self.scale).desired_width(50.0)).on_hover_text(H_SCALE);
                egui::ComboBox::from_id_salt("scale").selected_text("presets").width(70.0).show_ui(ui, |ui| {
                    for s in SCALES {
                        ui.selectable_value(&mut self.scale, s.to_string(), format!("1:{s}"));
                    }
                }).response.on_hover_text(H_SCALE);
                if self.scale != before {
                    self.scale_for = self.input.clone();
                }
                ui.add_space(12.0);
                ui.label("Printer").on_hover_text(H_BED);
                let vname = |v: &str| if v == "BBL" { "Bambu Lab".to_string() } else { v.to_string() };
                let before = self.vendor.clone();
                egui::ComboBox::from_id_salt("vendor").selected_text(vname(&self.vendor)).width(120.0).height(500.0).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.vendor, GENERIC.to_string(), "Generic bed (no all-plates 3MF)");
                    let mut last = "";
                    for p in printers::all() {
                        if p.vendor != last {
                            ui.selectable_value(&mut self.vendor, p.vendor.clone(), vname(&p.vendor));
                            last = &p.vendor;
                        }
                    }
                }).response.on_hover_text(H_BED);
                if self.vendor != before && self.vendor != GENERIC {
                    if let Some(p) = printers::all().iter().find(|p| p.vendor == self.vendor) {
                        self.printer = p.name.clone();
                    }
                }
                if self.vendor == GENERIC {
                    egui::ComboBox::from_id_salt("bed").selected_text(&self.bed).show_ui(ui, |ui| {
                        for (b, d) in BEDS {
                            ui.selectable_value(&mut self.bed, b.to_string(), format!("{}x{}x{}", d[0], d[1], d[2]));
                        }
                        ui.selectable_value(&mut self.bed, "custom".to_string(), "custom");
                    }).response.on_hover_text(H_BED);
                    ui.add_enabled_ui(self.bed == "custom", |ui| {
                        for (l, v) in ["W", "D", "H"].iter().zip(self.custom.iter_mut()) {
                            ui.label(*l).on_hover_text(H_CUSTOM);
                            ui.add(egui::TextEdit::singleline(v).desired_width(36.0)).on_hover_text(H_CUSTOM);
                        }
                        ui.label("mm");
                    });
                } else {
                    let cur = printers::all().iter().find(|p| p.name == self.printer).map(|p| p.model.clone()).unwrap_or_default();
                    egui::ComboBox::from_id_salt("printer").selected_text(cur).width(180.0).height(500.0).show_ui(ui, |ui| {
                        for p in printers::all().iter().filter(|p| p.vendor == self.vendor) {
                            let (b, _) = p.usable();
                            ui.selectable_value(&mut self.printer, p.name.clone(), format!("{}  ({}x{}x{})", p.model, g(b[0]), g(b[1]), g(b[2])));
                        }
                    }).response.on_hover_text(H_BED);
                }
                ui.add_space(12.0);
                ui.label("Export units").on_hover_text(H_UNITS);
                egui::ComboBox::from_id_salt("units").selected_text(&self.units).width(60.0).show_ui(ui, |ui| {
                    for u in UNITS {
                        ui.selectable_value(&mut self.units, u.to_string(), u);
                    }
                }).response.on_hover_text(H_UNITS);
                ui.add_space(12.0);
                ui.label("File already at 1 :").on_hover_text(H_FROM);
                ui.add(egui::TextEdit::singleline(&mut self.from_scale).desired_width(50.0).hint_text("auto")).on_hover_text(H_FROM);
                ui.add_space(12.0);
                ui.label("Plan rotation").on_hover_text(H_PLAN);
                ui.add(egui::TextEdit::singleline(&mut self.plan_angle).desired_width(50.0).hint_text("auto")).on_hover_text(H_PLAN);
                ui.label("deg");
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Split by floor").on_hover_text(H_FLOORS);
                let fl = |n: usize| match n { 0 => "off".to_string(), 1 => "every floor".to_string(), n => format!("every {n} floors") };
                egui::ComboBox::from_id_salt("floors").selected_text(fl(self.floors)).width(110.0).show_ui(ui, |ui| {
                    for n in 0..=3 {
                        ui.selectable_value(&mut self.floors, n, fl(n));
                    }
                }).response.on_hover_text(H_FLOORS);
                ui.add_enabled_ui(self.floors > 0, |ui| {
                    ui.label("cut").on_hover_text(H_FLOORCUT).on_disabled_hover_text(H_FLOORCUT);
                    ui.radio_value(&mut self.floor_cut_top, false, "under slab").on_hover_text(H_FLOORCUT).on_disabled_hover_text(H_FLOORCUT);
                    ui.radio_value(&mut self.floor_cut_top, true, "on slab top").on_hover_text(H_FLOORCUT).on_disabled_hover_text(H_FLOORCUT);
                });
                ui.add_space(12.0);
                ui.label("Floating slivers").on_hover_text(H_SLIVERS);
                egui::ComboBox::from_id_salt("slivers").selected_text(self.slivers.clone()).width(70.0).show_ui(ui, |ui| {
                    for m in ["attach", "drop", "keep"] {
                        ui.selectable_value(&mut self.slivers, m.to_string(), m);
                    }
                }).response.on_hover_text(H_SLIVERS);
                ui.add_space(12.0);
                ui.checkbox(&mut self.keep_interior, "Keep interior geometry (cross-sections)").on_hover_text(H_KEEP);
            });
            egui::CollapsingHeader::new("Advanced").default_open(false).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Brim margin mm").on_hover_text(H_MARGIN);
                    ui.add(egui::TextEdit::singleline(&mut self.margin).desired_width(40.0)).on_hover_text(H_MARGIN);
                    ui.label("Exterior threshold").on_hover_text(H_THR);
                    ui.add(egui::TextEdit::singleline(&mut self.threshold).desired_width(40.0)).on_hover_text(H_THR);
                    ui.label("Min feature mm").on_hover_text(H_MINF);
                    ui.add(egui::TextEdit::singleline(&mut self.min_feature).desired_width(40.0)).on_hover_text(H_MINF);
                });
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.no_rotate, "Do not rotate in plan").on_hover_text(H_ROT);
                    ui.checkbox(&mut self.exploded, "Render exploded view").on_hover_text(H_EXPL);
                    ui.add_enabled(self.exploded, egui::Checkbox::new(&mut self.labels, "Label pieces in exploded view")).on_hover_text(H_LBL).on_disabled_hover_text(H_LBL);
                    ui.checkbox(&mut self.threemf, "3MF files").on_hover_text(H_3MF);
                    ui.checkbox(&mut self.optimise_plates, "Optimise plates").on_hover_text(H_OPT);
                    ui.add_enabled(self.optimise_plates, egui::Checkbox::new(&mut self.lay_down, "Lay pieces down")).on_hover_text(H_LAY).on_disabled_hover_text(H_LAY);
                    ui.add_enabled(self.threemf, egui::Checkbox::new(&mut self.plate_labels, "Label pieces on the plate")).on_hover_text(H_PLAB).on_disabled_hover_text(H_PLAB);
                });
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(!running, egui::Button::new("1. Check (dry run)")).on_hover_text(H_CHECK).clicked() {
                    self.start(true, ctx);
                }
                if ui.add_enabled(!running, egui::Button::new("2. Clean, scale and split")).on_hover_text(H_RUN).clicked() {
                    self.start(false, ctx);
                }
                if ui.add_enabled(!running, egui::Button::new("Reset settings")).on_hover_text("Forget the saved options and go back to the defaults (the STL path stays).").clicked() {
                    let d = App::default();
                    self.apply_settings(&d.settings());
                }
                let has_out = self.last_out.as_ref().is_some_and(|p| p.is_dir());
                if ui.add_enabled(has_out, egui::Button::new("Open output folder")).on_hover_text("Opens the folder with the print files.").clicked() {
                    open_folder(self.last_out.as_ref().unwrap());
                }
                let can = |n: &str| self.has_run && self.last_out.as_ref().is_some_and(|p| p.join(n).is_file());
                let (ca, ce) = (can("assembly.png"), can("exploded.png"));
                if ui.add_enabled(ca, egui::Button::new("Assembly map")).on_hover_text("Plan and elevation: which piece goes where, and on which plate.").clicked() {
                    self.show_img(ctx, "assembly.png", "Assembly map");
                }
                if ui.add_enabled(ce, egui::Button::new("Exploded view")).on_hover_text("The pieces pulled apart, one colour each.").clicked() {
                    self.show_img(ctx, "exploded.png", "Exploded view");
                }
                if let Some(t) = self.started {
                    ui.add(egui::Spinner::new());
                    ui.label(format!("{:.0} s", t.elapsed().as_secs_f64()));
                    ctx.request_repaint_after(std::time::Duration::from_millis(250));
                }
            });
            ui.label(egui::RichText::new("1. Check: clean and plan the cuts, report pieces per scale, no print files.   2. Run: also cut, pack plates and write all files. The analysis is reused between runs on the same file.   Hover any option for help.").size(12.0).weak());
            ui.add_space(6.0);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.strong("Log");
            egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(&self.log).monospace().size(12.0)).wrap());
            });
        });
        for v in self.viewers.iter_mut() {
            let sz = v.tex.size_vec2();
            let max_w = (ctx.content_rect().width() - 40.0).max(200.0);
            let f = (max_w / sz.x).min((ctx.content_rect().height() - 80.0) / sz.y).min(1.0);
            egui::Window::new(&v.title).open(&mut v.open).resizable(true).default_size(sz * f).show(ctx, |ui| {
                egui::ScrollArea::both().show(ui, |ui| {
                    let w = ui.available_width().min(sz.x);
                    ui.add(egui::Image::new(&v.tex).fit_to_exact_size(egui::vec2(w, w * sz.y / sz.x)));
                });
            });
        }
        self.viewers.retain(|v| v.open);
    }
}

fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("revit2print - Revit STL to 3D print parts")
            .with_inner_size([900.0, 680.0])
            .with_min_inner_size([720.0, 520.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "revit2print",
        opts,
        Box::new(|_cc| {
            let mut app = App::default();
            // saved options (not for the automated screenshot runs, which need the defaults)
            if std::env::var("R2P_AUTORUN").is_err() {
                if let Some(v) = settings_path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
                    app.apply_settings(&v);
                }
                app.saved = app.settings().to_string();
            }
            if let Ok(stl) = std::env::var("R2P_AUTORUN") {
                app.auto = Some((stl, std::env::var("R2P_SHOW").unwrap_or_default()));
            }
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_round_trip_and_unknown_printer() {
        let mut a = App::default();
        (a.vendor, a.printer, a.scale, a.floors, a.keep_interior) = ("Prusa".into(), "Prusa CORE One 0.4 nozzle".into(), "75".into(), 2, true);
        let mut b = App::default();
        b.apply_settings(&a.settings());
        assert_eq!(b.settings(), a.settings());
        // a printer missing from the list falls back to the default printer
        let mut c = App::default();
        c.apply_settings(&serde_json::json!({"vendor": "Nope", "printer": "Nope 9000"}));
        assert_eq!((c.vendor.as_str(), c.printer.as_str()), ("BBL", "Bambu Lab P1S 0.4 nozzle"));
        let o = { let mut d = App::default(); d.input = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/models/test_house_3storey_mm.stl").into(); d.opts(true).unwrap() };
        assert_eq!(o.0.printer.as_deref(), Some("Bambu Lab P1S 0.4 nozzle"));
        assert!(o.2.to_string_lossy().ends_with("_print_1-100_Bambu-Lab-P1S"));
    }
}
