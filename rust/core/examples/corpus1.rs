// Debug helper: replay one R2P_CORPUS element dump cut by cut. Usage: corpus1 FILE
use r2p_core::cut::{ClipStats, Sub};
use std::collections::HashMap;
fn open_edges(m: &Sub) -> Vec<(u32, u32, i32)> {
    let mut c: HashMap<(u32, u32), i32> = HashMap::new();
    for t in &m.t {
        for (x, y) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if x < y { *c.entry((x, y)).or_default() += 1 } else { *c.entry((y, x)).or_default() -= 1 }
        }
    }
    c.into_iter().filter(|e| e.1 != 0).map(|((a, b), n)| (a, b, n)).collect()
}
fn main() {
    let f = std::env::args().nth(1).unwrap();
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
    let (lo, hi) = s.bounds();
    println!("tris {} closed {} watertight {} bbox {:?} .. {:?}", s.t.len(), s.is_closed(), s.is_watertight(), lo, hi);
    // vertices close to each cut plane value
    for q in &seqs {
        let mut m = s.clone();
        let mut st = ClipStats::default();
        let mut line = String::new();
        for &(ax, val, sign) in q {
            let near = s.v.iter().filter(|p| (p[ax] - val).abs() < 1e-3).count();
            let on = s.t.iter().filter(|t| t.iter().all(|&i| (s.v[i as usize][ax] - val).abs() < 1e-5)).count();
            m = m.clip(ax, val, sign, true, &mut st);
            line += &format!(" [{}{}{val:.3}: near {near} onplane-faces {on} -> closed {} open {}]", if sign > 0.0 { "+" } else { "-" }, ["x", "y", "z"][ax], m.is_closed(), open_edges(&m).len());
        }
        println!("piece{line} loops_open {}", st.open_loops);
        if !m.is_closed() {
            for (a, b, n) in open_edges(&m).iter().take(4) {
                let r = |i: u32| m.v[i as usize];
                println!("     {:?} -> {:?} {n}", r(*a), r(*b));
            }
        }
    }
}
