//! revit2print GUI (egui): same workflow as revit2print_gui.py, one native
//! executable, no Python. Pick an STL (or drop it on the window), check, run.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use eframe::egui;
use r2p_core::pipeline::{self, Opts, Sink, BEDS};
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

/// Loaded model + exterior analysis, kept between runs on the same file.
type Cache = Arc<Mutex<Option<(String, Option<pipeline::Prepared>)>>>;
use std::time::Instant;

const SCALES: [&str; 8] = ["50", "75", "100", "125", "150", "200", "250", "300"];
const UNITS: [&str; 6] = ["auto", "m", "mm", "cm", "ft", "in"];
const H_STL: &str = "Binary or ASCII STL exported from a Revit 3D view. Do not merge or simplify on export: the tool relies on Revit writing each element as its own block of triangles.";
const H_OUT: &str = "Folder for the print files. Empty: a new folder next to the STL, named after the scale and bed.";
const H_SCALE: &str = "Architectural scale denominator: 75 means 1:75. A bigger number gives a smaller model and fewer pieces.";
const H_BED: &str = "Usable build volume. Pieces are cut to fit it, minus the brim margin on each side.";
const H_CUSTOM: &str = "Custom bed: usable width, depth and height in mm.";
const H_UNITS: &str = "Units of the Revit export. Auto detects them from the floor-to-floor height; set them if the log shows a wrong guess.";
const H_MARGIN: &str = "Free space kept in X and Y on each side of a piece for brim or skirt. Default 5.";
const H_THR: &str = "How much of the open sky an element must see to stay (0 to 1). Raise if interior walls survive; lower if exterior walls in light wells or courtyards disappear. Default 0.04.";
const H_MINF: &str = "Elements thinner than this at print scale are dropped (glass, railings, mullions). Use your nozzle width; 0 keeps everything.";
const H_KEEP: &str = "Skips the exterior-only cleanup, so interior walls and furniture stay. For section or cutaway models.";
const H_ROT: &str = "By default the model turns 90 degrees in plan when that needs fewer pieces.";
const H_EXPL: &str = "Adds exploded.png: the pieces pulled apart, one colour each.";
const H_3MF: &str = "Also writes 3MF files: plates/plate_NN.3mf (one per plate, any slicer) and all_plates_orca_bambu.3mf (every plate in one project for OrcaSlicer and Bambu Studio; pick the same printer there first).";
const H_LBL: &str = "Writes piece names (P01, P02...) on the exploded view.";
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
    bed: String,
    custom: [String; 3],
    units: String,
    margin: String,
    threshold: String,
    min_feature: String,
    keep_interior: bool,
    no_rotate: bool,
    exploded: bool,
    labels: bool,
    threemf: bool,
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
}

impl Default for App {
    fn default() -> Self {
        App {
            input: String::new(),
            output: String::new(),
            scale: "100".into(),
            bed: "bambu".into(),
            custom: ["256".into(), "256".into(), "256".into()],
            units: "auto".into(),
            margin: "5".into(),
            threshold: "0.04".into(),
            min_feature: "0.4".into(),
            keep_interior: false,
            no_rotate: false,
            exploded: true,
            labels: true,
            threemf: true,
            log: "Pick a Revit STL (or drop it on this window), choose scale and bed, then run Check first to see piece counts per scale.\n".into(),
            rx: None,
            cache: Arc::new(Mutex::new(None)),
            started: None,
            last_out: None,
            has_run: false,
            viewers: vec![],
            auto: None,
            shot_after: None,
        }
    }
}

fn num(label: &str, s: &str) -> Result<f64, String> {
    s.trim().parse::<f64>().map_err(|_| format!("{label}: '{s}' is not a number"))
}

impl App {
    fn opts(&self, dry: bool) -> Result<(Opts, PathBuf, PathBuf), String> {
        let stl = PathBuf::from(self.input.trim());
        if !stl.is_file() {
            return Err("Choose an existing STL file.".into());
        }
        let scale = num("Scale", &self.scale)?;
        if scale <= 0.0 {
            return Err("Scale must be positive.".into());
        }
        let bed_name = if self.bed == "custom" {
            format!("{}x{}x{}", r2p_core::render::g(num("W", &self.custom[0])?), r2p_core::render::g(num("D", &self.custom[1])?), r2p_core::render::g(num("H", &self.custom[2])?))
        } else {
            self.bed.clone()
        };
        let o = Opts {
            scale,
            bed: pipeline::parse_bed(&bed_name)?,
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
            seed: 0,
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
        while let Ok(m) = rx.try_recv() {
            match m {
                Msg::Log(s) => lines.push(s),
                Msg::Done { out, dry, res } => done = Some((out, dry, res)),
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
                    if dry {
                        let best = rep["pieces_by_scale"].as_object().map(|m| m.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(", ")).unwrap_or_default();
                        self.say(&format!("\nCHECK: size {} mm, {} pieces at {}.\nPieces per scale -> {best}\n", rep["model_size_mm"], rep["pieces"], rep["scale"].as_str().unwrap_or("")));
                    } else {
                        self.has_run = true;
                        self.say(&format!("\nDONE: {} pieces on {} plate(s). Print the files in plates{}.\n", rep["parts"].as_array().map(|a| a.len()).unwrap_or(0), rep["plates"], std::path::MAIN_SEPARATOR));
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
        let mut guard = cache.lock().map_err(|_| "cache poisoned".to_string())?;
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
        let mut prep = Some(pipeline::Prepared::new(mesh, &o.units, 0, &mut log)?);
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
                ui.add(egui::TextEdit::singleline(&mut self.scale).desired_width(50.0)).on_hover_text(H_SCALE);
                egui::ComboBox::from_id_salt("scale").selected_text("presets").width(70.0).show_ui(ui, |ui| {
                    for s in SCALES {
                        ui.selectable_value(&mut self.scale, s.to_string(), format!("1:{s}"));
                    }
                }).response.on_hover_text(H_SCALE);
                ui.add_space(12.0);
                ui.label("Printer bed").on_hover_text(H_BED);
                egui::ComboBox::from_id_salt("bed").selected_text(&self.bed).show_ui(ui, |ui| {
                    for (b, d) in BEDS {
                        ui.selectable_value(&mut self.bed, b.to_string(), format!("{b}  ({}x{}x{})", d[0], d[1], d[2]));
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
                ui.add_space(12.0);
                ui.label("Export units").on_hover_text(H_UNITS);
                egui::ComboBox::from_id_salt("units").selected_text(&self.units).width(60.0).show_ui(ui, |ui| {
                    for u in UNITS {
                        ui.selectable_value(&mut self.units, u.to_string(), u);
                    }
                }).response.on_hover_text(H_UNITS);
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
                    ui.checkbox(&mut self.keep_interior, "Keep interior (cutaway models)").on_hover_text(H_KEEP);
                    ui.checkbox(&mut self.no_rotate, "Do not rotate in plan").on_hover_text(H_ROT);
                    ui.checkbox(&mut self.exploded, "Render exploded view").on_hover_text(H_EXPL);
                    ui.add_enabled(self.exploded, egui::Checkbox::new(&mut self.labels, "Label pieces in exploded view")).on_hover_text(H_LBL).on_disabled_hover_text(H_LBL);
                    ui.checkbox(&mut self.threemf, "3MF files").on_hover_text(H_3MF);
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
            if let Ok(stl) = std::env::var("R2P_AUTORUN") {
                app.auto = Some((stl, std::env::var("R2P_SHOW").unwrap_or_default()));
            }
            Ok(Box::new(app))
        }),
    )
}
