//! r2p-clean: native CLI for the Rust spike (CLEAN step only).
//!
//!   r2p-clean MODEL.stl --scale 75 [--threshold 0.04] [--min-feature 0.4]
//!             [--units auto|m|mm|cm|ft|in] [--threads N] [--seed S] [--dump out.json] [--out-stl clean.stl]

use r2p_core::*;
use std::io::Read;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut path = None;
    let mut o = CleanOpts::default();
    let mut units = "auto".to_string();
    let (mut dump, mut out_stl, mut threads) = (None, None, 0usize);
    let mut i = 1;
    while i < args.len() {
        let v = || args.get(i + 1).cloned().expect("missing value");
        match args[i].as_str() {
            "--scale" => { o.scale = v().parse().unwrap(); i += 1; }
            "--threshold" => { o.threshold = v().parse().unwrap(); i += 1; }
            "--min-feature" => { o.min_feature = v().parse().unwrap(); i += 1; }
            "--units" => { units = v(); i += 1; }
            "--threads" => { threads = v().parse().unwrap(); i += 1; }
            "--seed" => { o.seed = v().parse().unwrap(); i += 1; }
            "--dump" => { dump = Some(v()); i += 1; }
            "--out-stl" => { out_stl = Some(v()); i += 1; }
            "--keep-interior" => o.keep_interior = true,
            a if !a.starts_with("--") => path = Some(a.to_string()),
            a => panic!("unknown option {a}"),
        }
        i += 1;
    }
    let path = path.expect("usage: r2p-clean MODEL.stl --scale 75");
    if threads > 0 {
        rayon::ThreadPoolBuilder::new().num_threads(threads).build_global().unwrap();
    }
    let t0 = Instant::now();
    let mut last = 0f64;
    let mut times: Vec<(String, f64)> = vec![];
    let mut log = |s: &str| {
        let t = t0.elapsed().as_secs_f64();
        println!("[{t:6.2}s] (+{:5.2}) {s}", t - last);
        times.push((s.split(':').next().unwrap().to_string(), t - last));
        last = t;
    };

    // Two streaming passes over the file in 16 MB chunks, as the browser does.
    let chunks = |f: &mut dyn FnMut(&[u8])| {
        let mut fh = std::fs::File::open(&path).unwrap();
        let mut buf = vec![0u8; 16 << 20];
        loop {
            let n = fh.read(&mut buf).unwrap();
            if n == 0 { break; }
            f(&buf[..n]);
        }
    };
    let mut st = StlStream::new();
    let mut bd = Bounds::default();
    chunks(&mut |c| st.feed(c, &mut |t| bd.add(t)));
    let size = std::fs::metadata(&path).unwrap().len();
    assert_eq!(size, 84 + 50 * st.n_tris as u64, "only binary STL is supported in the spike");
    log(&format!("pass 1 bounds: {} tris", st.n_tris));

    let mut w = Welder::new(&bd, st.n_tris as usize);
    let mut st = StlStream::new();
    chunks(&mut |c| st.feed(c, &mut |t| w.add(t)));
    let mut m = w.finish();
    log(&format!("pass 2 weld: {} verts", m.p.len()));

    let (u, why) = if units == "auto" { detect_units(&m) } else { (UNITS.iter().find(|x| x.0 == units).unwrap().0, "given".into()) };
    m.scale(unit_factor(u).unwrap() as f32);
    log(&format!("units: {u} ({why})"));

    let starts = split_elements(&m);
    let nc = starts.len() - 1;
    log(&format!("elements: {nc}"));

    let r = clean(&m, &starts, &o, &mut log);
    let kept = r.keep.iter().filter(|&&k| k).count();
    let vis = r.scores.iter().filter(|&&s| s >= o.threshold).count();
    let thin_dropped = (0..nc).filter(|&e| r.thin[e] && (r.scores[e] >= o.threshold || r.stairs.contains(&(e as u32)))).count();
    let tris_out: u64 = (0..nc).filter(|&e| r.keep[e]).map(|e| (starts[e + 1] - starts[e]) as u64).sum();
    println!("visible {vis} / {nc}, stairs {}, thin dropped {thin_dropped}, kept {kept}, tris out {tris_out}", r.stairs.len());
    println!("total {:.2}s on {} threads", t0.elapsed().as_secs_f64(), rayon::current_num_threads());

    if let Some(p) = out_stl {
        std::fs::write(&p, write_stl(&m, &starts, &r.keep)).unwrap();
        println!("wrote {p}");
    }
    if let Some(p) = dump {
        let j = |v: &mut dyn Iterator<Item = String>| v.collect::<Vec<_>>().join(",");
        let s = format!(
            "{{\"units\":\"{u}\",\"verts\":{},\"elements\":{nc},\"threads\":{},\"times\":{{{}}},\"starts\":[{}],\"scores\":[{}],\"stairs\":[{}],\"thin\":[{}],\"keep\":[{}]}}",
            m.p.len(),
            rayon::current_num_threads(),
            j(&mut times.iter().map(|(k, t)| format!("\"{k}\":{t:.3}"))),
            j(&mut starts.iter().map(|x| x.to_string())),
            j(&mut r.scores.iter().map(|x| format!("{x:.5}"))),
            j(&mut r.stairs.iter().map(|x| x.to_string())),
            j(&mut r.thin.iter().map(|&x| (x as u8).to_string())),
            j(&mut r.keep.iter().map(|&x| (x as u8).to_string())),
        );
        std::fs::write(&p, s).unwrap();
        println!("wrote {p}");
    }
}
