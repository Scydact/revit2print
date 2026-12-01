//! Cut planning (fewest elements crossed) and plate packing, ported 1:1
//! from revit2print.py `plan_cuts` / `pack_plates`.

/// Pieces needed along each axis for a model of `sz` on a bed `b`.
pub fn count(sz: [f64; 3], b: [f64; 3]) -> usize {
    (0..3).map(|k| (sz[k] / b[k] - 1e-9).ceil().max(1.0) as usize).product()
}

/// Choose k-1 cut positions in [0, L] (mm) so every piece <= B, crossing as
/// few elements as possible. lo/hi: element intervals, w: weights.
/// Returns (cuts, total cost).
pub fn plan_cuts(lo: &[f64], hi: &[f64], l: f64, b: f64, w: &[f64]) -> (Vec<f64>, f64) {
    let (step, tol) = (1.0, 0.05);
    let k = ((l / b - 1e-9).ceil() as i64).max(1) as usize;
    if k == 1 {
        return (vec![], 0.0);
    }
    // np.arange(0, L + step, step)
    let ng = ((l + step) / step).ceil() as usize;
    let g: Vec<f64> = (0..ng).map(|i| i as f64 * step).collect();
    let mut cost = vec![0f64; ng + 1];
    for e in 0..lo.len() {
        let a = g.partition_point(|&x| x <= lo[e] + tol); // searchsorted right
        let bb = g.partition_point(|&x| x < hi[e] - tol); // searchsorted left
        if bb > a {
            cost[a] += w[e];
            cost[bb] -= w[e];
        }
    }
    let mut acc = 0.0;
    for c in cost.iter_mut() {
        acc += *c;
        *c = acc;
    }
    let ww = (b / step) as usize;
    let minw = (10.0 / step) as usize;
    const INF: f64 = 1e18;
    let mut prev = vec![INF; ng];
    prev[0] = 0.0;
    let mut back: Vec<Vec<usize>> = vec![];
    for j in 0..k - 1 {
        let mut cur = vec![INF; ng];
        let mut arg = vec![0usize; ng];
        for i in 0..ng {
            let lo_i = i.saturating_sub(ww);
            if i < minw || i - minw < lo_i {
                continue;
            }
            let hi_i = i - minw;
            let (mut m, mut mv) = (lo_i, prev[lo_i]);
            for (t, &p) in prev.iter().enumerate().take(hi_i + 1).skip(lo_i) {
                if p < mv {
                    mv = p;
                    m = t;
                }
            }
            if mv < INF {
                cur[i] = mv + cost[i] + 1e-3 * (g[i] - (j + 1) as f64 * l / k as f64).abs() / b;
                arg[i] = m;
            }
        }
        back.push(arg);
        prev = cur;
    }
    let end = ng - 1;
    let c0 = end.saturating_sub(ww);
    let c1 = end.saturating_sub(minw);
    let mut i = c0;
    for t in c0..=c1.max(c0) {
        if prev[t] < prev[i] {
            i = t;
        }
    }
    let total = prev[i];
    let mut cuts = vec![g[i]];
    for j in (1..k - 1).rev() {
        i = back[j][i];
        cuts.push(g[i]);
    }
    cuts.sort_by(|a, b| a.partial_cmp(b).unwrap());
    (cuts, total)
}

/// Placement of one piece on a plate.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub piece: usize,
    pub x: f64,
    pub y: f64,
    pub rot: bool,
}

/// Greedy shelf packing of piece footprints (w, d) onto beds of bx x by.
pub fn pack_plates(sizes: &[(f64, f64)], bx: f64, by: f64) -> Vec<Vec<Place>> {
    let gap = 5.0;
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    // stable sort by descending area, like Python sorted(key=-area)
    order.sort_by(|&a, &b| (sizes[b].0 * sizes[b].1).partial_cmp(&(sizes[a].0 * sizes[a].1)).unwrap());
    struct Plate {
        it: Vec<Place>,
        sh: Vec<[f64; 3]>, // y0, depth, used width
    }
    let mut plates: Vec<Plate> = vec![];
    for i in order {
        let (w, d) = sizes[i];
        let mut done = false;
        'plates: for pl in plates.iter_mut() {
            for (rot, (ww, dd)) in [(false, (w, d)), (true, (d, w))] {
                for sh in pl.sh.iter_mut() {
                    if sh[2] + ww <= bx && dd <= sh[1] {
                        pl.it.push(Place { piece: i, x: sh[2], y: sh[0], rot });
                        sh[2] += ww + gap;
                        done = true;
                        break;
                    }
                }
                if done {
                    break 'plates;
                }
                let last = pl.sh[pl.sh.len() - 1];
                let y0 = last[0] + last[1] + gap;
                if y0 + dd <= by && ww <= bx {
                    pl.sh.push([y0, dd, ww + gap]);
                    pl.it.push(Place { piece: i, x: 0.0, y: y0, rot });
                    done = true;
                    break 'plates;
                }
            }
        }
        if !done {
            let rot = !(w <= bx && d <= by);
            let (ww, dd) = if rot { (d, w) } else { (w, d) };
            plates.push(Plate { it: vec![Place { piece: i, x: 0.0, y: 0.0, rot }], sh: vec![[0.0, dd, ww + gap]] });
        }
    }
    plates.into_iter().map(|p| p.it).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cuts_avoid_elements() {
        // 600 mm long, bed 256: 3 pieces; a heavy element spans 240..260
        let (c, _) = plan_cuts(&[240.0, 0.0], &[260.0, 600.0], 600.0, 256.0, &[100.0, 0.0]);
        assert_eq!(c.len(), 2);
        assert!(c.iter().all(|&x| !(240.0..=260.0).contains(&x)), "{c:?}");
    }
    #[test]
    fn pack_two_small() {
        let p = pack_plates(&[(100.0, 100.0), (100.0, 100.0)], 246.0, 246.0);
        assert_eq!(p.len(), 1);
    }
}
