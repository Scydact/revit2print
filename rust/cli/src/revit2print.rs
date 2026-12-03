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
  --scale N          scale denominator, e.g. 75 for 1:75, 1 for full size (required, except
                     for a scale model, which keeps its own scale by default)
  --printer P        real printer from OrcaSlicer's profiles, e.g. 'Bambu Lab P1S' or
                     'Prusa CORE One': bed size from its profile (minus no-go zones), and
                     all_plates_orca_bambu.3mf opens with its presets
  --list-printers [T]  list printers (optionally only those containing T) and exit
  --bed B            generic bed instead of a printer: bambu a1mini mk4 core-one xl
                     ender3 k1, or WxDxH in mm (default bambu); no all-plates 3MF
  --units U          auto m mm cm ft in (default auto)
  --from-scale N     the STL is already a scale model in mm at 1:N: it is scaled back to
                     real size before cleaning and splitting. Auto (units auto) reads it
                     from the file name (_1-200) or the storey height
  --margin MM        XY margin per side for brim/skirt (default 2.5, so more levels print
                     whole; a warning names plates with pieces within 5 mm of the edge)
  --threshold T      exterior visibility cut-off (default 0.04)
  --min-feature MM   drop elements thinner than this at print scale (default 0.4, 0 = off)
  --keep-interior    skip exterior-only cleanup
  --plan-angle A     plan rotation about Z before cutting: auto (default: align the main
                     walls with X and Y), off, or degrees counterclockwise
  --no-rotate        do not try 90 deg rotation in plan
  --floors N         split by floor: one piece per N storeys (X/Y bed cuts still apply)
  --floor-cut C      under (default): cut under each slab, so a piece carries its floor
                     and the storey below is open on top (lift-off model); top: on slab tops
  --slivers M        floating slivers under a cut (beam drops, soffits left touching only the
                     cut, in mid-air when printed upright): attach (default; moved to the piece
                     above, dropped if it would then not fit), drop, keep; a warning says when
  --out DIR          output folder (default <stl>_print)
  --dry-run          report only, write no meshes
  --no-exploded      skip the exploded view image
  --no-labels        exploded view without piece labels
  --optimise-plates  print each piece in the pose that needs the fewest supports (upright
                     unless clearly better; stable on the bed) and pack plates by height
  --overhang DEG     overhang limit for --optimise-plates, degrees from vertical (default 45)
  --keep-upright     with --optimise-plates: no laying down, all upright (fewest plates)
  --plate-labels     print each piece's name (P01...) one layer high on the plate in front of
                     the piece, in the 3MF files only; the packer keeps an 8 mm strip for it
  --no-3mf           skip the 3MF files (plates/plate_NN.3mf and all_plates_orca_bambu.3mf)
  --max-pieces N     refuse a run that needs more pieces than this (default 5000, 0 = no limit)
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
        println!("{HELP}");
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
            "--from-scale" => o.from_scale = num(val()),
            "--bed" => o.bed = pipeline::parse_bed(&val()).unwrap_or_else(|e| fail(&e)),
            "--printer" => {
                let p = r2p_core::printers::find(&val()).unwrap_or_else(|e| fail(&e));
                o.printer = Some(p.name.clone())
            }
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
            "--floors" => o.floors = num(val()).max(0.0) as usize,
            "--floor-cut" => match val().as_str() {
                "under" => o.floor_cut_top = false,
                "top" => o.floor_cut_top = true,
                _ => fail("--floor-cut must be under or top"),
            },
            "--slivers" => o.slivers = r2p_core::sliver::SliverMode::parse(&val()).unwrap_or_else(|e| fail(&e)),
            "--out" => out = Some(val()),
            "--dry-run" => o.dry_run = true,
            "--no-exploded" => o.exploded = false,
            "--no-labels" => o.labels = false,
            "--no-3mf" => o.threemf = false,
            "--optimise-plates" | "--optimize-plates" => o.optimise_plates = true,
            "--overhang" => o.overhang_deg = num(val()),
            "--keep-upright" => o.lay_down = false,
            "--plate-labels" => o.plate_labels = true,
            "--threads" => threads = num(val()) as usize,
            "--seed" => o.seed = num(val()) as u64,
            "--plan-angle" => {
                let a = val();
                o.plan_angle = match a.as_str() {
                    "auto" => None,
                    "off" => Some(0.0),
                    x => Some(x.parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or_else(|| fail("--plan-angle: auto, off or degrees"))),
                };
            }
            "--max-pieces" => o.max_pieces = num(val()).max(0.0) as usize,
            s if s.starts_with("--") => fail(&format!("unknown option {s}")),
            s => stl = Some(s.to_string()),
        }
        i += 1;
    }
    let stl = stl.unwrap_or_else(|| fail("missing STL file"));
    // no --scale: a scale model keeps its scale; a real-size export gets an error from the run
    o.scale = scale.unwrap_or(0.0);
    if !(o.scale.is_finite() && o.scale >= 0.0) || scale == Some(0.0) {
        fail("--scale must be a positive number, e.g. 1 for 1:1 or 75 for 1:75");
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
