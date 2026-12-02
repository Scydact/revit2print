// Debug helper: replay element dumps made with R2P_CORPUS=DIR (one file per cut element,
// with its cut sequences) using the current clip code; counts pieces that are not closed.
// Usage: corpus DIR [DIR...]
use r2p_core::cut::{ClipStats, Sub};
fn main() {
    let (mut tot, mut totbad) = (0, 0);
    for dir in std::env::args().skip(1) {
        let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
        files.sort();
        let (mut n, mut bad, mut names) = (0, 0, vec![]);
        for f in files {
            let txt = std::fs::read_to_string(&f).unwrap();
            let mut s = Sub::default();
            let mut seqs: Vec<Vec<(usize, f64, f64)>> = vec![];
            for l in txt.lines() {
                let w: Vec<&str> = l.split_whitespace().collect();
                match w.first() {
                    Some(&"t") => s.t.push([w[1].parse().unwrap(), w[2].parse().unwrap(), w[3].parse().unwrap()]),
                    Some(&"p") => seqs.push(vec![]),
                    Some(&"c") => seqs.last_mut().unwrap().push((w[1].parse().unwrap(), w[2].parse().unwrap(), w[3].parse().unwrap())),
                    _ if w.len() == 3 => s.v.push([w[0].parse().unwrap(), w[1].parse().unwrap(), w[2].parse().unwrap()]),
                    _ => {}
                }
            }
            let mut b = 0;
            for q in &seqs {
                let mut m = s.clone();
                let mut st = ClipStats::default();
                for &(ax, val, sign) in q {
                    if !m.t.is_empty() {
                        m = m.clip(ax, val, sign, true, &mut st);
                    }
                }
                if !m.t.is_empty() && !m.is_closed() {
                    b += 1;
                }
            }
            n += seqs.len();
            bad += b;
            if b > 0 {
                names.push(f.file_name().unwrap().to_string_lossy().to_string());
            }
        }
        println!("{dir}: {bad} / {n} pieces not closed {:?}", &names[..names.len().min(6)]);
        tot += n;
        totbad += bad;
    }
    println!("TOTAL {totbad} / {tot}");
}
