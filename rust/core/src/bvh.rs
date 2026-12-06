//! Binned-SAH BVH over triangles with an any-hit (occlusion) query.
//! Nodes are 32 bytes; children of an inner node are adjacent (left, left+1).
//! Build: per-triangle boxes are partitioned in place (sequential memory),
//! all three axes are binned in one pass, big subtrees build in parallel.

use crate::mesh::{cross, dot, sub, Mesh, V3};
use rayon::prelude::*;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Node {
    pub min: V3,
    pub left_first: u32,
    pub max: V3,
    pub count: u32, // 0 = inner node
}

pub struct Bvh {
    pub nodes: Vec<Node>,
    /// Triangles in leaf order, as vertex positions (v0, e1 = v1-v0, e2 = v2-v0).
    pub tris: Vec<[V3; 3]>,
}

const BINS: usize = 16;
/// up to 16 triangles a leaf: a third of the nodes of 4 (memory: 30M triangles, peak 3.4 ->
/// 2.4 GB, the browser has 4 GB at most) and no slower, the any-hit query being exact either
/// way (Tested 2026-12-05: tiled 30M-triangle model and the reference model, same exterior)
const MAX_LEAF: usize = 16;
const PAR_MIN: usize = 64_000;

#[derive(Clone, Copy)]
struct Aabb {
    lo: V3,
    hi: V3,
}
impl Aabb {
    const EMPTY: Aabb = Aabb { lo: [f32::INFINITY; 3], hi: [f32::NEG_INFINITY; 3] };
    #[inline]
    fn grow_p(&mut self, p: V3) {
        for k in 0..3 {
            self.lo[k] = self.lo[k].min(p[k]);
            self.hi[k] = self.hi[k].max(p[k]);
        }
    }
    #[inline]
    fn grow(&mut self, b: &Aabb) {
        for k in 0..3 {
            self.lo[k] = self.lo[k].min(b.lo[k]);
            self.hi[k] = self.hi[k].max(b.hi[k]);
        }
    }
    #[inline]
    fn area(&self) -> f32 {
        let d = sub(self.hi, self.lo);
        if d[0] < 0.0 {
            return 0.0;
        }
        d[0] * d[1] + d[1] * d[2] + d[2] * d[0]
    }
}

#[derive(Clone, Copy)]
struct Item {
    b: Aabb,
    id: u32,
}
impl Item {
    #[inline]
    fn c(&self, k: usize) -> f32 {
        0.5 * (self.b.lo[k] + self.b.hi[k])
    }
}

#[derive(Clone, Copy)]
struct Bin {
    b: Aabb,
    n: u32,
}
type Bins = [[Bin; BINS]; 3];
const EMPTY_BINS: Bins = [[Bin { b: Aabb::EMPTY, n: 0 }; BINS]; 3];

fn bounds(it: &[Item]) -> (Aabb, Aabb) {
    let one = |(mut nb, mut cb): (Aabb, Aabb), x: &Item| {
        nb.grow(&x.b);
        cb.grow_p([x.c(0), x.c(1), x.c(2)]);
        (nb, cb)
    };
    let e = (Aabb::EMPTY, Aabb::EMPTY);
    if it.len() >= PAR_MIN {
        it.par_chunks(8192).map(|c| c.iter().fold(e, one)).reduce(
            || e,
            |(mut a, mut b), (c, d)| {
                a.grow(&c);
                b.grow(&d);
                (a, b)
            },
        )
    } else {
        it.iter().fold(e, one)
    }
}

fn bin_all(it: &[Item], cb: &Aabb, scale: &V3) -> Bins {
    let one = |mut acc: Bins, x: &Item| {
        for k in 0..3 {
            let bi = (((x.c(k) - cb.lo[k]) * scale[k]) as usize).min(BINS - 1);
            acc[k][bi].n += 1;
            acc[k][bi].b.grow(&x.b);
        }
        acc
    };
    if it.len() >= PAR_MIN {
        it.par_chunks(8192).map(|c| c.iter().fold(EMPTY_BINS, one)).reduce(
            || EMPTY_BINS,
            |mut a, b| {
                for k in 0..3 {
                    for i in 0..BINS {
                        a[k][i].n += b[k][i].n;
                        a[k][i].b.grow(&b[k][i].b);
                    }
                }
                a
            },
        )
    } else {
        it.iter().fold(EMPTY_BINS, one)
    }
}

/// Choose a split; returns index `mid` with it[..mid] left, it[mid..] right,
/// or None to make a leaf.
fn split(it: &mut [Item], nb: &Aabb, cb: &Aabb) -> Option<usize> {
    let n = it.len();
    if n <= MAX_LEAF {
        return None;
    }
    let mut scale = [0f32; 3];
    for k in 0..3 {
        let d = cb.hi[k] - cb.lo[k];
        scale[k] = if d > 1e-12 { BINS as f32 / d } else { 0.0 };
    }
    let bins = bin_all(it, cb, &scale);
    let mut best = (f32::INFINITY, 0usize, 0usize);
    for k in 0..3 {
        if scale[k] == 0.0 {
            continue;
        }
        let b = &bins[k];
        let mut la = [0f32; BINS];
        let mut ln = [0u32; BINS];
        let (mut acc, mut c) = (Aabb::EMPTY, 0);
        for i in 0..BINS {
            acc.grow(&b[i].b);
            c += b[i].n;
            la[i] = acc.area();
            ln[i] = c;
        }
        let (mut acc, mut c) = (Aabb::EMPTY, 0);
        for i in (1..BINS).rev() {
            acc.grow(&b[i].b);
            c += b[i].n;
            let cost = la[i - 1] * ln[i - 1] as f32 + acc.area() * c as f32;
            if ln[i - 1] > 0 && c > 0 && cost < best.0 {
                best = (cost, k, i);
            }
        }
    }
    if !best.0.is_finite() {
        // all centroids coincide: halve big nodes, leaf small ones
        return if n > 16 { Some(n / 2) } else { None };
    }
    if best.0 >= nb.area() * n as f32 && n <= 16 {
        return None;
    }
    let (k, s) = (best.1, best.2);
    let (lo, sc) = (cb.lo[k], scale[k]);
    let mid = partition(it, |x| ((((x.c(k) - lo) * sc) as usize).min(BINS - 1)) < s);
    if mid == 0 || mid == n {
        Some(n / 2)
    } else {
        Some(mid)
    }
}

fn partition(it: &mut [Item], left: impl Fn(&Item) -> bool) -> usize {
    let (mut i, mut j) = (0, it.len());
    while i < j {
        if left(&it[i]) {
            i += 1;
        } else {
            j -= 1;
            it.swap(i, j);
        }
    }
    i
}

/// Build the subtree for `it` (which starts at global item offset `first`).
/// Returns nodes with local indices; node 0 is the subtree root.
fn build_rec(it: &mut [Item], first: u32) -> Vec<Node> {
    let (nb, cb) = bounds(it);
    let n = it.len();
    let mut root = Node { min: nb.lo, left_first: first, max: nb.hi, count: n as u32 };
    let Some(mid) = split(it, &nb, &cb) else {
        return vec![root];
    };
    if n < PAR_MIN {
        return build_serial(it, first, root, mid);
    }
    let (l, r) = it.split_at_mut(mid);
    let (ln, rn) = rayon::join(|| build_rec(l, first), || build_rec(r, first + mid as u32));
    // layout: [root, L0, R0, L1.., R1..]
    let map_l = |i: u32| if i == 0 { 1 } else { i + 2 };
    let lb = ln.len() as u32;
    let map_r = move |i: u32| if i == 0 { 2 } else { i + lb + 1 };
    let mut out = Vec::with_capacity(ln.len() + rn.len() + 1);
    root.left_first = 1;
    root.count = 0;
    out.push(root);
    let fix = |mut x: Node, m: &dyn Fn(u32) -> u32| {
        if x.count == 0 {
            x.left_first = m(x.left_first);
        }
        x
    };
    out.push(fix(ln[0], &map_l));
    out.push(fix(rn[0], &map_r));
    out.extend(ln[1..].iter().map(|&x| fix(x, &map_l)));
    out.extend(rn[1..].iter().map(|&x| fix(x, &map_r)));
    out
}

fn build_serial(it: &mut [Item], first: u32, root: Node, mid: usize) -> Vec<Node> {
    let mut nodes = Vec::with_capacity(it.len() / 2 + 1);
    nodes.push(root);
    // stack of (node index, local start, len, split already chosen)
    let mut stack = vec![(0usize, 0usize, it.len(), Some(mid))];
    while let Some((ni, s, len, pre)) = stack.pop() {
        let sl = &mut it[s..s + len];
        let mid = match pre {
            Some(m) => Some(m),
            None => {
                let (nb, cb) = bounds(sl);
                nodes[ni].min = nb.lo;
                nodes[ni].max = nb.hi;
                split(sl, &nb, &cb)
            }
        };
        let Some(mid) = mid else { continue };
        let l = nodes.len();
        nodes.push(Node { min: [0.0; 3], left_first: first + s as u32, max: [0.0; 3], count: mid as u32 });
        nodes.push(Node { min: [0.0; 3], left_first: first + (s + mid) as u32, max: [0.0; 3], count: (len - mid) as u32 });
        nodes[ni].left_first = l as u32;
        nodes[ni].count = 0;
        stack.push((l + 1, s + mid, len - mid, None));
        stack.push((l, s, mid, None));
    }
    nodes
}

impl Bvh {
    pub fn build(m: &Mesh) -> Bvh {
        let mut items: Vec<Item> = (0..m.f.len())
            .into_par_iter()
            .map(|i| {
                let (a, b, c) = m.tri(i);
                let mut x = Aabb::EMPTY;
                x.grow_p(a);
                x.grow_p(b);
                x.grow_p(c);
                Item { b: x, id: i as u32 }
            })
            .collect();
        let mut nodes = build_rec(&mut items, 0);
        nodes.shrink_to_fit();
        // the leaf order only, so the boxes (28 bytes a triangle) are freed before the
        // triangles (36) are copied: the browser's memory is 4 GB at most
        let ids: Vec<u32> = items.par_iter().map(|x| x.id).collect();
        drop(items);
        let tris: Vec<[V3; 3]> = ids
            .par_iter()
            .map(|&i| {
                let (a, b, c) = m.tri(i as usize);
                [a, sub(b, a), sub(c, a)]
            })
            .collect();
        Bvh { nodes, tris }
    }

    /// Any hit along the ray o + t d, t in (0, inf).
    pub fn occluded(&self, o: V3, d: V3) -> bool {
        self.hit_within(o, d, f32::INFINITY)
    }

    /// Any hit along the ray o + t d, t in (0, tmax) (d unit: tmax is a distance).
    pub fn hit_within(&self, o: V3, d: V3, tmax: f32) -> bool {
        let inv = [1.0 / d[0], 1.0 / d[1], 1.0 / d[2]];
        let neg = [inv[0] < 0.0, inv[1] < 0.0, inv[2] < 0.0];
        let mut stack = [0u32; 128];
        let mut sp = 0usize;
        let mut ni = 0u32;
        loop {
            let n = &self.nodes[ni as usize];
            if n.count > 0 {
                let f = n.left_first as usize;
                for t in &self.tris[f..f + n.count as usize] {
                    if hit_tri(o, d, t) < tmax {
                        return true;
                    }
                }
            } else {
                let l = n.left_first;
                let dl = box_t(&self.nodes[l as usize], o, inv, neg).filter(|&t| t < tmax);
                let dr = box_t(&self.nodes[l as usize + 1], o, inv, neg).filter(|&t| t < tmax);
                match (dl, dr) {
                    (Some(a), Some(b)) => {
                        let (near, far) = if a <= b { (l, l + 1) } else { (l + 1, l) };
                        stack[sp] = far;
                        sp += 1;
                        ni = near;
                        continue;
                    }
                    (Some(_), None) => {
                        ni = l;
                        continue;
                    }
                    (None, Some(_)) => {
                        ni = l + 1;
                        continue;
                    }
                    _ => {}
                }
            }
            if sp == 0 {
                return false;
            }
            sp -= 1;
            ni = stack[sp];
        }
    }
}

#[inline]
fn box_t(n: &Node, o: V3, inv: V3, neg: [bool; 3]) -> Option<f32> {
    let mut tmin = 0f32;
    let mut tmax = f32::INFINITY;
    for k in 0..3 {
        let (a, b) = if neg[k] { (n.max[k], n.min[k]) } else { (n.min[k], n.max[k]) };
        let t0 = (a - o[k]) * inv[k];
        let t1 = (b - o[k]) * inv[k];
        // NaN-safe: max/min ignore NaN from 0*inf
        tmin = if t0 > tmin { t0 } else { tmin };
        tmax = if t1 < tmax { t1 } else { tmax };
    }
    if tmin <= tmax {
        Some(tmin)
    } else {
        None
    }
}

/// Moller-Trumbore, two-sided: hit distance t > tiny, else infinity.
#[inline]
fn hit_tri(o: V3, d: V3, t: &[V3; 3]) -> f32 {
    let (v0, e1, e2) = (t[0], t[1], t[2]);
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-20 {
        return f32::INFINITY;
    }
    let inv = 1.0 / det;
    let s = sub(o, v0);
    let u = dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return f32::INFINITY;
    }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return f32::INFINITY;
    }
    let t = dot(e2, q) * inv;
    if t > 1e-7 { t } else { f32::INFINITY }
}
