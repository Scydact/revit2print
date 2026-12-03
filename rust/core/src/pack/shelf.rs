//! Shelf packing of piece boxes: rows across the bed, largest first.

use super::{Place, GAP};

/// Greedy shelf packing of piece footprints (w, d) onto beds of bx x by.
pub fn shelf(sizes: &[(f64, f64)], bx: f64, by: f64) -> Vec<Vec<Place>> {
    let gap = GAP;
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
    fn pack_two_small() {
        let p = shelf(&[(100.0, 100.0), (100.0, 100.0)], 246.0, 246.0);
        assert_eq!(p.len(), 1);
    }
}
