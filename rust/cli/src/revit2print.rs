//! revit2print: Revit STL export -> cleaned, scaled, bed-sized print parts.
//! Options come from r2p_core::options (one table for every front end).

use r2p_core::pipeline::{self, Opts, Sink};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

const HELP_TOP: &str = "revit2print: Revit STL export -> cleaned, scaled, bed-sized print parts

  1. CLEAN  keep only elements visible from outside (+ stairs), drop features
            too thin to print at the chosen scale
  2. SCALE  detect export units (m/mm/cm/ft/in), scale to model millimetres
  3. SPLIT  fewest pieces that fit the bed; cut planes placed where they cross
            the fewest elements; pieces packed onto as few plates as possible

Usage
  revit2print MODEL.stl --scale 75 [--printer 'Bambu Lab P1S'] [options]

Options
";

const HELP_CLI: &str = "  --list-printers [T]  list printers (optionally only those containing T) and exit
  --out DIR          output folder (default <stl>_print)
  --threads N        worker threads (default all cores)

Output folder: clean_full.stl, parts/*.stl, plates/plate_NN.stl + .3mf,
all_plates_orca_bambu.3mf (printer only; over 36 plates split into
all_plates_orca_bambu_01-36.3mf, _37-72, ..., the most Bambu Studio / Orca open), assembly.png, exploded.png, report.json";

pub struct DirSink(pub PathBuf);

impl Sink for DirSink {
    fn put(&mut self, path: &str, data: Vec<u8>) -> Result<(), String> {
        let p = self.0.join(path);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        std::fs::write(&p, data).map_err(|e| format!("{}: {e}", p.display()))
    }
}

fn fail(msg: &str) -> ! {
    eprintln!("error: {msg}\n\nrun with --help for usage");
    std::process::exit(2)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{HELP_TOP}{}{HELP_CLI}", r2p_core::options::cli_help(94));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--list-printers") {
        let t = args.get(i + 1).filter(|s| !s.starts_with("--")).map(|s| s.to_lowercase()).unwrap_or_default();
        for p in r2p_core::printers::all().iter().filter(|p| p.name.to_lowercase().contains(&t) || p.vendor.to_lowercase().contains(&t)) {
            let (b, _) = p.usable();
            println!("{:<44} {:>4} x {:>4} x {:>4} mm   {}", p.model, r2p_core::render::g(b[0]), r2p_core::render::g(b[1]), r2p_core::render::g(b[2]), p.name);
        }
        return;
    }
    let mut o = Opts::default();
    // no --scale: a scale model keeps its scale; a real-size export gets an error from the run
    o.scale = 0.0;
    let (mut stl, mut out, mut threads) = (None, None, 0usize);
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let mut val = || {
            i += 1;
            args.get(i).cloned().unwrap_or_else(|| fail(&format!("{a} needs a value")))
        };
        match a {
            "--out" => out = Some(val()),
            "--threads" => threads = val().parse().unwrap_or_else(|_| fail("--threads: a number")),
            "--seed" => o.set("seed", &r2p_core::serde_json::Value::String(val())).unwrap_or_else(|e| fail(&e)),
            s if s.starts_with("--") => {
                let info = r2p_core::options::by_flag(s).unwrap_or_else(|| fail(&format!("unknown option {s}")));
                let v = if info.arg.is_empty() { r2p_core::serde_json::Value::Bool(info.switch_to) } else { r2p_core::serde_json::Value::String(val()) };
                o.set(info.key, &v).unwrap_or_else(|e| fail(&e.replacen(info.key, s, 1)));
                if s == "--scale" && o.scale <= 0.0 {
                    fail("--scale must be a positive number, e.g. 1 for 1:1 or 75 for 1:75");
                }
            }
            s => stl = Some(s.to_string()),
        }
        i += 1;
    }
    let stl = stl.unwrap_or_else(|| fail("missing STL file"));
    if threads > 0 {
        rayon::ThreadPoolBuilder::new().num_threads(threads).build_global().ok();
    }
    let out = out.map(PathBuf::from).unwrap_or_else(|| {
        let p = Path::new(&stl);
        p.with_file_name(format!("{}_print", p.file_stem().unwrap_or_default().to_string_lossy()))
    });

    let t0 = Instant::now();
    let mut log = |s: &str| println!("[{:6.1}s] {s}", t0.elapsed().as_secs_f64());
    let size = std::fs::metadata(&stl).map(|m| m.len()).unwrap_or_else(|e| fail(&format!("{stl}: {e}")));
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
    })
    .unwrap_or_else(|e| fail(&e));
    let name = Path::new(&stl).file_name().unwrap_or_default().to_string_lossy().to_string();
    match pipeline::run(mesh, &name, &o, &mut DirSink(out.clone()), &mut log) {
        Ok(_) => log(&format!("done -> {}", out.display())),
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1)
        }
    }
}
