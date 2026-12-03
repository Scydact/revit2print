//! Max-rects packing (best short side fit), tallest pieces first so pieces of similar
//! height share a plate; pieces may turn 90 degrees in plan.

use super::Place;

#[derive(Clone, Copy, Debug)]
struct R {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// One bed for max-rects packing (best short side fit), sizes include the gap.
struct Bin {
    free: Vec<R>,
}

impl Bin {
    fn new(w: f64, h: f64) -> Bin {
        Bin { free: vec![R { x: 0.0, y: 0.0, w, h }] }
    }
    /// best spot for a w x h rectangle (either way round): (score, x, y, turned)
    fn find(&self, w: f64, h: f64) -> Option<(f64, f64, f64, bool)> {
        let mut best: Option<(f64, f64, f64, bool)> = None;
        for f in &self.free {
            for (ww, hh, turned) in [(w, h, false), (h, w, true)] {
                if ww <= f.w + 1e-9 && hh <= f.h + 1e-9 {
                    let score = (f.w - ww).min(f.h - hh);
                    if best.is_none_or(|b| score < b.0 - 1e-9 || (score <= b.0 + 1e-9 && (f.y, f.x) < (b.2, b.1))) {
                        best = Some((score, f.x, f.y, turned));
                    }
                }
            }
        }
        best
    }
    fn place(&mut self, r: R) {
        let mut out = vec![];
        for f in &self.free {
            if r.x >= f.x + f.w || r.x + r.w <= f.x || r.y >= f.y + f.h || r.y + r.h <= f.y {
                out.push(*f);
                continue;
            }
            if r.x > f.x {
                out.push(R { x: f.x, y: f.y, w: r.x - f.x, h: f.h });
            }
            if r.x + r.w < f.x + f.w {
                out.push(R { x: r.x + r.w, y: f.y, w: f.x + f.w - r.x - r.w, h: f.h });
            }
            if r.y > f.y {
                out.push(R { x: f.x, y: f.y, w: f.w, h: r.y - f.y });
            }
            if r.y + r.h < f.y + f.h {
                out.push(R { x: f.x, y: r.y + r.h, w: f.w, h: f.y + f.h - r.y - r.h });
            }
        }
        // drop free rectangles inside another
        let inside = |a: &R, b: &R| a.x >= b.x - 1e-9 && a.y >= b.y - 1e-9 && a.x + a.w <= b.x + b.w + 1e-9 && a.y + a.h <= b.y + b.h + 1e-9;
        let mut keep = vec![true; out.len()];
        for i in 0..out.len() {
            for j in 0..out.len() {
                if i != j && keep[j] && inside(&out[i], &out[j]) && !(inside(&out[j], &out[i]) && j > i) {
                    keep[i] = false;
                    break;
                }
            }
        }
        self.free = out.into_iter().zip(keep).filter(|(_, k)| *k).map(|(r, _)| r).collect();
    }
}

/// Plates for pieces of size (w, d, h): tallest first, so pieces of similar height share
/// plates; each goes on the first plate with room (best short side fit), turned 90 degrees
/// in plan when that fits better. `gap` mm between pieces.
pub fn by_height(sizes: &[(f64, f64, f64)], bx: f64, by: f64, gap: f64) -> Vec<Vec<Place>> {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by(|&a, &b| {
        let (sa, sb) = (sizes[a], sizes[b]);
        sb.2.partial_cmp(&sa.2).unwrap().then((sb.0 * sb.1).partial_cmp(&(sa.0 * sa.1)).unwrap())
    });
    let mut bins: Vec<(Bin, Vec<Place>)> = vec![];
    for i in order {
        let (w, d, _) = sizes[i];
        let (w, d) = (w + gap, d + gap);
        let mut placed = false;
        for (bin, items) in bins.iter_mut() {
            if let Some((_, x, y, turned)) = bin.find(w, d) {
                let (ww, dd) = if turned { (d, w) } else { (w, d) };
                bin.place(R { x, y, w: ww, h: dd });
                items.push(Place { piece: i, x, y, rot: turned });
                placed = true;
                break;
            }
        }
        if !placed {
            let mut bin = Bin::new(bx + gap, by + gap);
            // a piece too big for the bed either way still gets its own plate
            let (x, y, turned) = bin.find(w, d).map_or((0.0, 0.0, !(w <= bx + gap && d <= by + gap)), |b| (b.1, b.2, b.3));
            let (ww, dd) = if turned { (d, w) } else { (w, d) };
            bin.place(R { x, y, w: ww, h: dd });
            bins.push((bin, vec![Place { piece: i, x, y, rot: turned }]));
        }
    }
    bins.into_iter().map(|b| b.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::shelf;

    #[test]
    fn packs_more_than_shelves() {
        // 10 pieces of 120 x 60: two shelves of 2 per 246 bed would give 4 per plate;
        // max-rects fits 2 x 3 + turned ones
        let sizes = vec![(120.0, 60.0, 30.0); 10];
        let p = by_height(&sizes, 246.0, 246.0, 5.0);
        assert!(p.len() <= 2, "{}", p.len());
        // nothing overlaps or leaves the bed
        for pl in &p {
            let r: Vec<[f64; 4]> = pl.iter().map(|q| {
                let (w, d) = if q.rot { (60.0, 120.0) } else { (120.0, 60.0) };
                [q.x, q.y, q.x + w, q.y + d]
            }).collect();
            for (i, a) in r.iter().enumerate() {
                assert!(a[2] <= 246.0 + 1e-9 && a[3] <= 246.0 + 1e-9, "{a:?}");
                for b in &r[i + 1..] {
                    assert!(a[2] + 5.0 - 1e-9 <= b[0] || b[2] + 5.0 - 1e-9 <= a[0] || a[3] + 5.0 - 1e-9 <= b[1] || b[3] + 5.0 - 1e-9 <= a[1], "{a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn similar_heights_share_plates() {
        // 4 tall and 4 short pieces, 2 fit a plate: tall ones together, short together
        let mut s = vec![(200.0, 100.0, 200.0); 4];
        s.extend(vec![(200.0, 100.0, 10.0); 4]);
        let p = by_height(&s, 246.0, 246.0, 5.0);
        assert_eq!(p.len(), 4);
        for pl in &p {
            let tall = pl.iter().filter(|q| q.piece < 4).count();
            assert!(tall == 0 || tall == pl.len(), "{pl:?}");
        }
    }
}
