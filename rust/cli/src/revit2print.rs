//! revit2print: Revit STL export -> cleaned, scaled, bed-sized print parts.
//! Same options and outputs as revit2print.py.

use r2p_core::pipeline::{self, Opts, Sink};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

const HELP: &str = "revit2print: Revit STL export -> cleaned, scaled, bed-sized print parts

  1. CLEAN  keep only elements visible from outside (+ stairs), drop features
            too thin to print at the chosen scale
  2. SCALE  detect export units (m/mm/cm/ft/in), scale to model millimetres
  3. SPLIT  fewest pieces that fit the bed; cut planes placed where they cross
            the fewest elements; pieces packed onto as few plates as possible

Usage
  revit2print MODEL.stl --scale 75 [--bed bambu] [options]

Options
  --scale N          scale denominator, e.g. 75 for 1:75 (required)
  --bed B            bambu a1mini mk4 core-one xl ender3 k1, or WxDxH in mm (default bambu)
  --units U          auto m mm cm ft in (default auto)
  --margin MM        XY margin per side for brim/skirt (default 5)
  --threshold T      exterior visibility cut-off (default 0.04)
  --min-feature MM   drop elements thinner than this at print scale (default 0.4, 0 = off)
  --keep-interior    skip exterior-only cleanup
  --no-rotate        do not try 90 deg rotation in plan
  --out DIR          output folder (default <stl>_print)
  --dry-run          report only, write no meshes
  --no-exploded      skip the exploded view image
  --no-labels        exploded view without piece labels
  --no-3mf           skip the 3MF files (plates/plate_NN.3mf and all_plates_orca_bambu.3mf)
  --threads N        worker threads (default all cores)

Output folder: clean_full.stl, parts/*.stl, plates/plate_NN.stl + .3mf,
all_plates_orca_bambu.3mf, assembly.png, exploded.png, report.json";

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
        println!("{HELP}");
        return;
    }
    let mut o = Opts::default();
    let (mut stl, mut out, mut scale, mut threads) = (None, None, None, 0usize);
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let mut val = || {
            i += 1;
            args.get(i).cloned().unwrap_or_else(|| fail(&format!("{a} needs a value")))
        };
        let num = |s: String| s.parse::<f64>().unwrap_or_else(|_| fail(&format!("{a}: '{s}' is not a number")));
        match a {
            "--scale" => scale = Some(num(val())),
            "--bed" => o.bed = pipeline::parse_bed(&val()).unwrap_or_else(|e| fail(&e)),
            "--units" => {
                let u = val();
                if u != "auto" && r2p_core::unit_factor(&u).is_none() {
                    fail("--units must be auto, m, mm, cm, ft or in");
                }
                o.units = u
            }
            "--margin" => o.margin = num(val()),
            "--threshold" => o.threshold = num(val()) as f32,
            "--min-feature" => o.min_feature = num(val()),
            "--keep-interior" => o.keep_interior = true,
            "--no-rotate" => o.no_rotate = true,
            "--out" => out = Some(val()),
            "--dry-run" => o.dry_run = true,
            "--no-exploded" => o.exploded = false,
            "--no-labels" => o.labels = false,
            "--no-3mf" => o.threemf = false,
            "--threads" => threads = num(val()) as usize,
            "--seed" => o.seed = num(val()) as u64,
            s if s.starts_with("--") => fail(&format!("unknown option {s}")),
            s => stl = Some(s.to_string()),
        }
        i += 1;
    }
    let stl = stl.unwrap_or_else(|| fail("missing STL file"));
    o.scale = scale.unwrap_or_else(|| fail("--scale is required"));
    if o.scale <= 0.0 {
        fail("--scale must be positive");
    }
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
