// Debug helper: clip one element dumped as "x y z" vertex lines and "t a b c" triangle lines
// at plane AX = VAL (both sides, with caps) and report edges left open. Usage: clipdbg FILE AX VAL
use r2p_core::cut::{ClipStats, Sub};
use std::collections::HashMap;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let txt = std::fs::read_to_string(&a[1]).unwrap();
    let (ax, val): (usize, f64) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let mut s = Sub::default();
    for l in txt.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        if w.first() == Some(&"t") {
            s.t.push([w[1].parse().unwrap(), w[2].parse().unwrap(), w[3].parse().unwrap()]);
        } else if w.len() == 3 {
            s.v.push([w[0].parse().unwrap(), w[1].parse().unwrap(), w[2].parse().unwrap()]);
        }
    }
    println!("closed {} watertight {}", s.is_closed(), s.is_watertight());
    for sign in [1.0, -1.0] {
        let mut st = ClipStats::default();
        let o = s.clip(ax, val, sign, true, &mut st);
        let mut c: HashMap<(u32, u32), i32> = HashMap::new();
        for t in &o.t {
            for (x, y) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                if x < y { *c.entry((x, y)).or_default() += 1 } else { *c.entry((y, x)).or_default() -= 1 }
            }
        }
        let bad: Vec<_> = c.iter().filter(|(_, n)| **n != 0).collect();
        println!("sign {sign}: tris {} closed {} open_loops {} unbalanced edges {}", o.t.len(), o.is_closed(), st.open_loops, bad.len());
        for ((x, y), n) in bad.iter().take(8) {
            let r = |i: u32| o.v[i as usize].map(|q| (q * 1000.0).round() / 1000.0);
            println!("   {:?} -> {:?} net {n}", r(*x), r(*y));
        }
    }
}
