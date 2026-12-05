//! Plate packing by outline: each piece's shadow seen from above as a 1 mm bitmap (its
//! label included), placed bottom-left on plate bitmaps that keep the gap between pieces.
//! Pieces turn in quarter turns. An L-shaped piece, a courtyard or the empty corners of a
//! level turned on the plate leave room for other pieces, which bounding boxes do not.

use crate::Tri;

/// Bitmap cell, mm.
pub const CELL: f64 = 1.0;

/// Triangles turned `k` quarter turns counterclockwise about Z and moved so that their
/// plan box starts at the origin (z unchanged).
pub fn quarter(tris: &[Tri], k: u8) -> Vec<Tri> {
    let r = |v: [f32; 3]| match k % 4 {
        0 => v,
        1 => [-v[1], v[0], v[2]],
        2 => [-v[0], -v[1], v[2]],
        _ => [v[1], -v[0], v[2]],
    };
    let mut out: Vec<Tri> = tris.iter().map(|t| t.map(r)).collect();
    let (mut mx, mut my) = (f32::INFINITY, f32::INFINITY);
    for v in out.iter().flatten() {
        mx = mx.min(v[0]);
        my = my.min(v[1]);
    }
    for v in out.iter_mut().flatten() {
        v[0] -= mx;
        v[1] -= my;
    }
    out
}

/// Plan shadow of triangles whose plan box starts at the origin: (width, height, rows of
/// bits). A cell is set when a triangle covers its centre, or when the triangle is thin
/// there (a wall seen edge-on).
pub fn shadow(tris: &[Tri]) -> (usize, usize, Vec<Vec<u64>>) {
    let (mut hx, mut hy) = (0f64, 0f64);
    for v in tris.iter().flatten() {
        hx = hx.max(v[0] as f64);
        hy = hy.max(v[1] as f64);
    }
    // cells 0..w cover [0, w) mm; a hair of float noise past a whole mm does not add one
    let (w, h) = (((hx / CELL - 1e-3).ceil() as usize).max(1), ((hy / CELL - 1e-3).ceil() as usize).max(1));
    let words = w.div_ceil(64);
    let mut rows = vec![vec![0u64; words]; h];
    for t in tris {
        let p: Vec<[f64; 2]> = t.iter().map(|v| [v[0] as f64 / CELL, v[1] as f64 / CELL]).collect();
        // clamped to the bitmap on both ends: a triangle on the far edge, within the float
        // noise allowed above, starts in the last cell, not past it
        let x0 = (p.iter().map(|q| q[0]).fold(f64::MAX, f64::min).floor().max(0.0) as usize).min(w - 1);
        let x1 = (p.iter().map(|q| q[0]).fold(f64::MIN, f64::max).ceil() as usize).min(w - 1);
        let y0 = (p.iter().map(|q| q[1]).fold(f64::MAX, f64::min).floor().max(0.0) as usize).min(h - 1);
        let y1 = (p.iter().map(|q| q[1]).fold(f64::MIN, f64::max).ceil() as usize).min(h - 1);
        let a2 = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
        let thin = x1 - x0 <= 1 || y1 - y0 <= 1;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let e = |a: [f64; 2], b: [f64; 2]| ((b[0] - a[0]) * (py - a[1]) - (b[1] - a[1]) * (px - a[0])) * a2.signum();
                if thin || (a2.abs() > 1e-12 && e(p[0], p[1]) >= 0.0 && e(p[1], p[2]) >= 0.0 && e(p[2], p[0]) >= 0.0) {
                    rows[y][x / 64] |= 1u64 << (x % 64);
                }
            }
        }
    }
    (w, h, rows)
}

/// `bits` from position `x` of a bit row, 64 at a time.
#[inline]
fn window(row: &[u64], x: usize, i: usize) -> u64 {
    let b = x + 64 * i;
    let (q, off) = (b / 64, b % 64);
    let lo = row.get(q).copied().unwrap_or(0) >> off;
    let hi = if off > 0 { row.get(q + 1).copied().unwrap_or(0) << (64 - off) } else { 0 };
    lo | hi
}

struct Plate {
    w: usize,
    h: usize,
    /// taken cells, grown by the gap
    rows: Vec<Vec<u64>>,
}

impl Plate {
    fn new(w: usize, h: usize) -> Plate {
        Plate { w, h, rows: vec![vec![0u64; w.div_ceil(64) + 1]; h] }
    }
    fn collides(&self, s: &(usize, usize, Vec<Vec<u64>>), x: usize, y: usize) -> bool {
        for (r, sr) in s.2.iter().enumerate() {
            let row = &self.rows[y + r];
            for (i, &bits) in sr.iter().enumerate() {
                if bits != 0 && window(row, x, i) & bits != 0 {
                    return true;
                }
            }
        }
        false
    }
    /// lowest, then leftmost free spot
    fn find(&self, s: &(usize, usize, Vec<Vec<u64>>)) -> Option<(usize, usize)> {
        if s.0 > self.w || s.1 > self.h {
            return None;
        }
        for y in 0..=self.h - s.1 {
            for x in 0..=self.w - s.0 {
                if !self.collides(s, x, y) {
                    return Some((x, y));
                }
            }
        }
        None
    }
    /// mark a shape at (x, y), grown by `g` cells all round
    fn put(&mut self, s: &(usize, usize, Vec<Vec<u64>>), x: usize, y: usize, g: usize) {
        for (r, sr) in s.2.iter().enumerate() {
            // the shape row's set cells, as x positions
            for (i, &bits) in sr.iter().enumerate() {
                let mut b = bits;
                while b != 0 {
                    let c = x + 64 * i + b.trailing_zeros() as usize;
                    b &= b - 1;
                    let (cx0, cx1) = (c.saturating_sub(g), (c + g).min(self.w - 1));
                    let (cy0, cy1) = ((y + r).saturating_sub(g), (y + r + g).min(self.h - 1));
                    for yy in cy0..=cy1 {
                        for xx in cx0..=cx1 {
                            self.rows[yy][xx / 64] |= 1u64 << (xx % 64);
                        }
                    }
                }
            }
        }
    }
}

/// Item order for `outline`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// tallest first, then biggest shadow; each item on the first plate with room
    Tallest,
    /// item order; each item on the first plate with room (small late items fill gaps early)
    InOrder,
    /// item order; each item on the newest plate or a new one, so plates hold runs of
    /// consecutive items
    Sequential,
}

/// Plates for items (triangles with min corner at the origin, print height), in `order`:
/// lowest then leftmost spot where one of the item's quarter turns has room. Returns per
/// plate (item, x mm, y mm, quarter turns); positions are for the item turned by `quarter`.
/// `gap` mm between items.
pub fn outline(items: &[(Vec<Tri>, f64)], bx: f64, by: f64, gap: f64, order: Order) -> Vec<Vec<(usize, f64, f64, u8)>> {
    outline_orders(items, bx, by, gap, &[order]).pop().unwrap()
}

/// `outline` for several orders, the shadows made once.
pub fn outline_orders(items: &[(Vec<Tri>, f64)], bx: f64, by: f64, gap: f64, orders: &[Order]) -> Vec<Vec<Vec<(usize, f64, f64, u8)>>> {
    let (w, h) = ((bx / CELL).floor() as usize, (by / CELL).floor() as usize);
    let g = (gap / CELL).ceil() as usize;
    use rayon::prelude::*;
    let shapes: Vec<Vec<(usize, usize, Vec<Vec<u64>>)>> = items.par_iter().map(|(t, _)| (0..4u8).map(|k| shadow(&quarter(t, k))).collect()).collect();
    let area = |i: usize| shapes[i][0].2.iter().flatten().map(|b| b.count_ones() as usize).sum::<usize>();
    orders.iter().map(|&ord| {
        let mut order: Vec<usize> = (0..items.len()).collect();
        if ord == Order::Tallest {
            order.sort_by(|&a, &b| items[b].1.partial_cmp(&items[a].1).unwrap().then(area(b).cmp(&area(a))));
        }
        let mut plates: Vec<(Plate, Vec<(usize, f64, f64, u8)>)> = vec![];
        for i in order {
            let mut done = false;
            let skip = if ord == Order::Sequential { plates.len().saturating_sub(1) } else { 0 };
            for (pl, list) in plates.iter_mut().skip(skip) {
                let best = (0..4u8).filter_map(|k| pl.find(&shapes[i][k as usize]).map(|(x, y)| (y, x, k))).min();
                if let Some((y, x, k)) = best {
                    pl.put(&shapes[i][k as usize], x, y, g);
                    list.push((i, x as f64 * CELL, y as f64 * CELL, k));
                    done = true;
                    break;
                }
            }
            if !done {
                let mut pl = Plate::new(w, h);
                let best = (0..4u8).filter_map(|k| pl.find(&shapes[i][k as usize]).map(|(x, y)| (y, x, k))).min();
                // an item too big for the bed either way still gets its own plate
                let (y, x, k) = best.unwrap_or((0, 0, 0));
                if best.is_some() {
                    pl.put(&shapes[i][k as usize], x, y, g);
                } else {
                    // too big for the bed either way: it gets the plate to itself
                    for row in pl.rows.iter_mut() {
                        row.iter_mut().for_each(|b| *b = u64::MAX);
                    }
                }
                plates.push((pl, vec![(i, x as f64 * CELL, y as f64 * CELL, k)]));
            }
        }
        plates.into_iter().map(|p| p.1).collect()
    }).collect()
}

/// How far plates are from holding runs of consecutive items: per plate, the item numbers
/// missing between its lowest and highest item, summed (0 = every plate a run).
pub fn number_gaps(plates: &[Vec<usize>]) -> usize {
    plates.iter().filter(|p| !p.is_empty()).map(|p| p.iter().max().unwrap() - p.iter().min().unwrap() + 1 - p.len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Tri> {
        vec![[[x0, y0, 0.0], [x1, y0, 0.0], [x1, y1, 0.0]], [[x0, y0, 0.0], [x1, y1, 0.0], [x0, y1, 0.0]]]
    }

    #[test]
    fn quarter_turns_keep_size() {
        let t = rect(0.0, 0.0, 30.0, 10.0);
        let s1 = shadow(&quarter(&t, 1));
        assert!(s1.0 <= 12 && s1.1 >= 30, "{} x {}", s1.0, s1.1);
        let s2 = shadow(&quarter(&t, 2));
        assert!(s2.0 >= 30 && s2.1 <= 12);
    }

    #[test]
    fn triangle_on_the_far_edge() {
        // a sliver at x = 2.0005: inside the float noise, so the shadow is 2 cells wide and
        // the sliver lands in the last one (it used to start past it: overflow in debug)
        let mut t = rect(0.0, 0.0, 2.0, 2.0);
        t.push([[2.0005, 0.0, 0.0], [2.0005, 2.0005, 0.0], [2.0, 1.0, 0.0]]);
        let (w, h, rows) = shadow(&t);
        assert_eq!((w, h), (2, 2));
        assert!(rows.iter().all(|r| r[0] == 0b11));
    }

    #[test]
    fn small_piece_goes_inside_an_l() {
        // an L of two 200 x 20 arms on a 228 x 246 bed and a 120 x 120 block: by boxes
        // they need two plates (the L's box is the whole bed); by outline one
        let mut l = rect(0.0, 0.0, 200.0, 20.0);
        l.extend(rect(0.0, 0.0, 20.0, 200.0));
        let block = rect(0.0, 0.0, 120.0, 120.0);
        let p = outline(&[(l, 10.0), (block, 10.0)], 228.0, 246.0, 5.0, Order::Tallest);
        // (the bigger block goes first; the L wraps round it, turned)
        assert_eq!(p.len(), 1, "{p:?}");
        assert_eq!(p[0].len(), 2);
    }

    #[test]
    fn oversize_piece_keeps_its_plate() {
        let p = outline(&[(rect(0.0, 0.0, 300.0, 300.0), 10.0), (rect(0.0, 0.0, 20.0, 20.0), 5.0)], 228.0, 246.0, 5.0, Order::Tallest);
        assert_eq!(p.len(), 2);
    }

    #[test]
    fn exact_bed_depth_fits() {
        // 246.00003 mm deep on a 246 mm bed: float noise, it fits
        let p = outline(&[(rect(0.0, 0.0, 200.0, 246.00003), 10.0)], 228.0, 246.0, 5.0, Order::Tallest);
        assert_eq!(p[0][0].3, 0);
    }

    #[test]
    fn in_order_keeps_consecutive_items_together() {
        // two big and two small pieces: tallest first puts a big and a small on each plate;
        // in item order 0 and 1 share plate 1
        let (big, small) = (rect(0.0, 0.0, 200.0, 120.0), rect(0.0, 0.0, 200.0, 100.0));
        let items = [(big.clone(), 5.0), (small.clone(), 20.0), (big, 5.0), (small, 20.0)];
        let p = outline(&items, 228.0, 246.0, 5.0, Order::InOrder);
        let mut first: Vec<usize> = p[0].iter().map(|x| x.0).collect();
        first.sort();
        assert_eq!(first, vec![0, 1], "{p:?}");
    }

    #[test]
    fn full_pieces_do_not_share() {
        let big = rect(0.0, 0.0, 200.0, 200.0);
        let p = outline(&[(big.clone(), 10.0), (big, 10.0)], 228.0, 246.0, 5.0, Order::Tallest);
        assert_eq!(p.len(), 2);
    }
}
