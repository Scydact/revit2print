//! Merge flat faces: Revit writes many flat faces (walls, frames, slabs) as a patchwork of
//! small triangles, often meeting at T-junctions (a corner in the middle of a neighbour's
//! edge). Each run of touching triangles in one plane is filled again from its outline
//! alone, so the same face takes a handful of triangles.
//!
//! Done on the finished pieces (after every other step, so it changes no decision) and on
//! cleaned.stl, element by element. Option merge_flat_early also does it with Simplify,
//! before cleaning (fewer triangles for every later step, but cut planning weighs elements
//! by their triangles, so cuts can move). The shape stays the same: the new triangles use only the face's own outline points
//! (no point moves), and a face is replaced only when it passes every check: the same area,
//! and no edge of the piece left open that was not (an edge open at a T inside the face may
//! close). So a closed part stays closed. A face that fails a check stays as it was.

use super::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::thread::LocalKey;

// Buffers reused face after face, one set per thread. Faces are many and small: a fresh map
// or list per face meant millions of allocations, and in the threaded WASM build every thread
// waits on one allocator lock, so 24 threads ran slower than one (Tested 2026-12-07: the
// client model's early merge 37 s in the page, 0.5 s native). A `Pooled` buffer goes back to
// its thread's pool, emptied, when it is dropped (early returns included).
trait Reset {
    fn reset(&mut self);
}
impl<K, V> Reset for HashMap<K, V> {
    fn reset(&mut self) {
        self.clear()
    }
}
impl<K> Reset for HashSet<K> {
    fn reset(&mut self) {
        self.clear()
    }
}
impl<T> Reset for Vec<T> {
    fn reset(&mut self) {
        self.clear()
    }
}
struct Pooled<T: Reset + Default + 'static> {
    v: T,
    key: &'static LocalKey<RefCell<T>>,
}
impl<T: Reset + Default + 'static> Drop for Pooled<T> {
    fn drop(&mut self) {
        let mut v = std::mem::take(&mut self.v);
        v.reset();
        self.key.with(|c| *c.borrow_mut() = v);
    }
}
impl<T: Reset + Default + 'static> std::ops::Deref for Pooled<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.v
    }
}
impl<T: Reset + Default + 'static> std::ops::DerefMut for Pooled<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.v
    }
}
/// The thread's buffer for `key`, empty (a fresh one when it is already out).
fn pooled<T: Reset + Default + 'static>(key: &'static LocalKey<RefCell<T>>) -> Pooled<T> {
    Pooled { v: key.with(|c| std::mem::take(&mut *c.borrow_mut())), key }
}
thread_local! {
    static P_MINE: RefCell<Vec<usize>> = RefCell::default();
    static P_DIR: RefCell<HashMap<(u32, u32), i32>> = RefCell::default();
    static P_ON: RefCell<Vec<(f64, u32)>> = RefCell::default();
    static P_SEEN: RefCell<HashSet<u32>> = RefCell::default();
    static P_STACK: RefCell<Vec<u32>> = RefCell::default();
    static P_OUTLINE: RefCell<Vec<(u32, u32)>> = RefCell::default();
    static P_OUTLINE2: RefCell<Vec<(u32, u32)>> = RefCell::default();
    static P_NB: RefCell<Vec<(u32, u32)>> = RefCell::default();
    static P_OB: RefCell<Vec<(u32, u32)>> = RefCell::default();
    static P_USED: RefCell<Vec<bool>> = RefCell::default();
    static P_BAL: RefCell<HashMap<u64, i32>> = RefCell::default();
    static P_ND: RefCell<HashMap<(u32, u32), i32>> = RefCell::default();
    static P_FLAT: RefCell<Vec<[f64; 2]>> = RefCell::default();
    static P_TRI: RefCell<Vec<usize>> = RefCell::default();
    // the triangulator, with its working memory, one per thread
    static EARCUT: RefCell<earcut::Earcut<f64>> = RefCell::new(earcut::Earcut::new());
    static P_HOLES: RefCell<Vec<usize>> = RefCell::default();
    static P_ALL: RefCell<Vec<u32>> = RefCell::default();
    static P_USEDSET: RefCell<HashSet<u32>> = RefCell::default();
    static P_MISSING: RefCell<Vec<u32>> = RefCell::default();
    static P_L2: RefCell<Vec<(f64, f64)>> = RefCell::default();
    static P_L2S: RefCell<Vec<usize>> = RefCell::default();
    static P_LA: RefCell<Vec<f64>> = RefCell::default();
    static P_OUTERS: RefCell<Vec<usize>> = RefCell::default();
    static P_HOLEOF: RefCell<Vec<(usize, usize)>> = RefCell::default();
    static P_PART: RefCell<Vec<[u32; 3]>> = RefCell::default();
}

/// Points within this of a face's plane are in it (mm at print size: half a micron, above
/// f32 rounding at 400 mm and far below any printer's resolution).
pub(super) const TOL: f64 = 5e-4;

/// The most a new triangle may lean from its face's plane (degrees): two neighbours then
/// meet under 1 degree, flat to the 3D view's edge lines and to a slicer.
const MAX_TILT_DEG: f64 = 0.25;

/// A new triangle's least height over its longest edge, x2 (twice its area over the longest
/// edge squared): under this it is a sliver.
const MIN_SHAPE: f64 = 2e-3;

/// Why faces were left (R2P_DEBUG_MERGE=1): count and triangles.
static WHY: std::sync::Mutex<std::collections::BTreeMap<&'static str, (usize, usize)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

type V = [f64; 3];
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// What merging did to one piece's mesh.
#[derive(Default, Clone, Copy)]
pub(super) struct Stats {
    pub tris_in: usize,
    pub tris_out: usize,
    pub faces: usize,
    pub kept: usize,
}

/// Compressed lists: the items of key k are `item[start[k]..start[k + 1]]`.
struct Csr {
    start: Vec<u32>,
    item: Vec<u32>,
}

impl Csr {
    fn new(n: usize, pairs: impl Iterator<Item = (u32, u32)> + Clone) -> Csr {
        let mut start = vec![0u32; n + 1];
        for (k, _) in pairs.clone() {
            start[k as usize + 1] += 1;
        }
        for k in 0..n {
            start[k + 1] += start[k];
        }
        let mut fill = start.clone();
        let mut item = vec![0u32; start[n] as usize];
        for (k, v) in pairs {
            item[fill[k as usize] as usize] = v;
            fill[k as usize] += 1;
        }
        Csr { start, item }
    }
    fn of(&self, k: u32) -> &[u32] {
        &self.item[self.start[k as usize] as usize..self.start[k as usize + 1] as usize]
    }
}

/// Total 3D area of triangles (points in printed mm).
fn area3<'a>(t: impl Iterator<Item = &'a [u32; 3]>, p64: &[V]) -> f64 {
    t.map(|q| {
        let c = cross(sub(p64[q[1] as usize], p64[q[0] as usize]), sub(p64[q[2] as usize], p64[q[0] as usize]));
        dot(c, c).sqrt() / 2.0
    }).sum()
}

fn ekey(a: u32, b: u32) -> u64 {
    if a < b { (a as u64) << 32 | b as u64 } else { (b as u64) << 32 | a as u64 }
}

/// Edge balance as the cutter counts it (cut.rs is_closed): +1 for a -> b with a < b, -1
/// for the other way; 0 on every edge of a closed mesh.
fn balance(f: impl Iterator<Item = [u32; 3]>, into: &mut HashMap<u64, i32>, sign: i32) {
    for q in f {
        for k in 0..3 {
            let (a, b) = (q[k], q[(k + 1) % 3]);
            *into.entry(ekey(a, b)).or_insert(0) += if a < b { sign } else { -sign };
        }
    }
}

/// The piece's triangles with flat faces merged (see the module notes).
/// `k`: model units to printed mm (the checks are in printed mm).
/// `strict`: no slivers either (for a mesh that is cut afterwards).
pub(super) fn merge(t: &[Tri], k: f64, strict: bool) -> (Vec<Tri>, Stats) {
    let mut st = Stats { tris_in: t.len(), ..Default::default() };
    // points by exact position
    let mut id: HashMap<[u32; 3], u32> = HashMap::with_capacity(t.len());
    let mut pts: Vec<[f32; 3]> = vec![];
    let f: Vec<[u32; 3]> = t.iter().map(|q| q.map(|p| *id.entry(p.map(f32::to_bits)).or_insert_with(|| {
        pts.push(p);
        (pts.len() - 1) as u32
    }))).collect();
    drop(id);
    let p64: Vec<V> = pts.iter().map(|p| p.map(|x| x as f64 * k)).collect();
    let nt = f.len();
    let normal: Vec<V> = f.iter().map(|q| cross(sub(p64[q[1] as usize], p64[q[0] as usize]), sub(p64[q[2] as usize], p64[q[0] as usize]))).collect();
    let area2: Vec<f64> = normal.iter().map(|n| dot(*n, *n).sqrt()).collect();
    let vt = Csr::new(pts.len(), (0..nt).flat_map(|i| f[i].map(|v| (v, i as u32))));
    // the whole piece's edge balance: a face is taken only if it leaves every edge's balance
    // as it was or 0 (no open edge added or changed)
    let mut bal: HashMap<u64, i32> = HashMap::with_capacity(nt * 2);
    balance(f.iter().copied(), &mut bal, 1);
    // faces: grown from the largest triangles to the triangles sharing a point, while every
    // point stays in the seed's plane (a gentle curve is not one face); triangles meeting at
    // a T (a point in the middle of a neighbour's edge) join too
    let mut order: Vec<usize> = (0..nt).filter(|&i| area2[i] > 0.0).collect();
    order.sort_by(|&a, &b| area2[b].partial_cmp(&area2[a]).unwrap());
    let mut taken = vec![false; nt];
    let mut replaced = vec![false; nt];
    // merged faces: plane, outline loops, triangles
    let mut faces: Vec<(V, V, Vec<Vec<u32>>, Vec<[u32; 3]>)> = vec![];
    for &s in &order {
        if taken[s] {
            continue;
        }
        let n = normal[s].map(|x| x / area2[s]);
        let o = p64[f[s][0] as usize];
        let on = |q: &[u32; 3]| q.iter().all(|&v| dot(n, sub(p64[v as usize], o)).abs() < TOL);
        let mut list = vec![s];
        taken[s] = true;
        let mut k = 0;
        while k < list.len() {
            let i = list[k];
            k += 1;
            for v in f[i] {
                for &j in vt.of(v) {
                    let j = j as usize;
                    // zero-area triangles lying in the plane go with the face (their edges
                    // would no longer match otherwise); others must face the same way
                    if !taken[j] && on(&f[j]) && (area2[j] == 0.0 || dot(normal[j], n) > 0.0) {
                        taken[j] = true;
                        list.push(j);
                    }
                }
            }
        }
        // refused as a whole, each part of it that shares edges is tried on its own
        let mut todo = vec![(list, true)];
        while let Some((list, whole)) = todo.pop() {
            if list.len() < 3 {
                continue;
            }
            match refill(&list, n, o, &f, &p64, &vt, &bal, strict) {
                // taken even when no smaller yet: its outline points may go in the second
                // pass (a wall's narrow side, a zig-zag strip, only shrinks with its neighbours)
                Ok((loops, new)) if new.len() <= list.len() => {
                    // the piece's balance with the new triangles
                    balance(list.iter().map(|&i| f[i]), &mut bal, -1);
                    balance(new.iter().copied(), &mut bal, 1);
                    for &i in &list {
                        replaced[i] = true;
                    }
                    faces.push((n, o, loops, new));
                }
                Ok(_) => {}
                Err(_) if whole => {
                    let parts = by_edges(&list, &f);
                    if parts.len() > 1 {
                        todo.extend(parts.into_iter().map(|p| (p, false)));
                    } else {
                        st.kept += 1;
                    }
                }
                Err(why) => {
                    st.kept += 1;
                    if std::env::var_os("R2P_DEBUG_MERGE").is_some() {
                        let mut w = WHY.lock().unwrap();
                        let e = w.entry(why).or_insert((0, 0));
                        *e = (e.0 + 1, e.1 + list.len());
                    }
                }
            }
        }
    }
    straighten(&mut faces, &f, &replaced, &p64, &mut bal, strict);
    st.faces = faces.len();
    let mut out: Vec<Tri> = Vec::with_capacity(nt);
    for fc in &faces {
        out.extend(fc.3.iter().map(|q| q.map(|i| pts[i as usize])));
    }
    out.extend((0..nt).filter(|&i| !replaced[i]).map(|i| t[i]));
    st.tris_out = out.len();
    (out, st)
}

/// Second pass: points where merged faces only pass straight through (the same two
/// neighbours on every face's outline, used by no other triangle) are left out, and those
/// faces filled again. Faces are put back as they were until no edge of the piece is open
/// that was not after the first pass.
#[allow(clippy::type_complexity)]
fn straighten(faces: &mut [(V, V, Vec<Vec<u32>>, Vec<[u32; 3]>)], f: &[[u32; 3]], replaced: &[bool], p64: &[V], bal: &mut HashMap<u64, i32>, strict: bool) {
    let np = p64.len();
    let mut blocked = vec![false; np];
    for (i, q) in f.iter().enumerate() {
        if !replaced[i] {
            for &v in q {
                blocked[v as usize] = true;
            }
        }
    }
    // each point's neighbours on every outline it is on (u32::MAX: not straight there)
    let mut pair: Vec<(u32, u32)> = vec![(u32::MAX - 1, 0); np];
    for (n, o, loops, _) in faces.iter() {
        let (u, v) = frame(*n);
        let to2 = |i: u32| {
            let q = sub(p64[i as usize], *o);
            (dot(q, u), dot(q, v))
        };
        for lp in loops {
            let m = lp.len();
            for k in 0..m {
                let (a, b, c) = (lp[(k + m - 1) % m], lp[k], lp[(k + 1) % m]);
                let (pa, pb, pc) = (to2(a), to2(b), to2(c));
                let l2 = (pc.0 - pa.0).powi(2) + (pc.1 - pa.1).powi(2);
                let cr = (pb.0 - pa.0) * (pc.1 - pa.1) - (pb.1 - pa.1) * (pc.0 - pa.0);
                let s = ((pb.0 - pa.0) * (pc.0 - pa.0) + (pb.1 - pa.1) * (pc.1 - pa.1)) / l2;
                let straight = l2 > 0.0 && cr.abs() < TOL * l2.sqrt() && s > 0.0 && s < 1.0;
                let me = (a.min(c), a.max(c));
                let p = &mut pair[b as usize];
                *p = if !straight || (p.0 != u32::MAX - 1 && *p != me) { (u32::MAX, u32::MAX) } else { me };
            }
        }
    }
    // points that stay: a face that would not fill without them keeps them, and the faces
    // are filled again until every face fills
    let mut keep = vec![false; np];
    let gone = |b: u32, keep: &[bool]| !blocked[b as usize] && !keep[b as usize] && pair[b as usize].0 < u32::MAX - 1;
    let dbg = std::env::var_os("R2P_DEBUG_MERGE").is_some();
    let mut fills: Vec<Option<(Vec<Vec<u32>>, Vec<[u32; 3]>)>> = vec![None; faces.len()];
    for _round in 0..8 {
        let mut failed = false;
        for (k, (n, o, loops, _)) in faces.iter().enumerate() {
            if !loops.iter().any(|lp| lp.iter().any(|&b| gone(b, &keep))) {
                fills[k] = None;
                continue;
            }
            if let Some((short, _)) = &fills[k] {
                // still the same points: no need to fill again
                if short.iter().flatten().all(|&b| !gone(b, &keep)) && short.iter().map(|l| l.len()).sum::<usize>() == loops.iter().flatten().filter(|&&b| !gone(b, &keep)).count() {
                    continue;
                }
            }
            let short: Vec<Vec<u32>> = loops.iter().map(|lp| lp.iter().copied().filter(|&b| !gone(b, &keep)).collect::<Vec<u32>>()).collect();
            let res = if short.iter().any(|lp| lp.len() < 3) { Err("short loop") } else { fill(&short, *n, *o, p64, strict) };
            match res {
                Ok(new) => fills[k] = Some((short, new)),
                Err(why) => {
                    if dbg {
                        WHY.lock().unwrap().entry(match why { "earcut" => "~2 earcut", "put back" => "~2 put back", "flipped" => "~2 flipped", "area" => "~2 area", "outline" => "~2 outline", _ => "~2 other" }).or_insert((0, 0)).0 += 1;
                    }
                    for &b in loops.iter().flatten() {
                        keep[b as usize] = true;
                    }
                    fills[k] = None;
                    failed = true;
                }
            }
        }
        if !failed {
            break;
        }
    }
    let before = bal.clone();
    let mut old: Vec<Option<(Vec<Vec<u32>>, Vec<[u32; 3]>)>> = vec![None; faces.len()];
    for (k, (_, _, loops, tris)) in faces.iter_mut().enumerate() {
        let Some((short, new)) = fills[k].take() else { continue };
        let (a0, a1) = (area3(tris.iter(), p64), area3(new.iter(), p64));
        if (a1 - a0).abs() > 1e-4 * a0.max(1e-6) {
            continue;
        }
        // a point kept in a later round: this fill is stale
        if short.iter().flatten().count() != loops.iter().flatten().filter(|&&b| !gone(b, &keep)).count() {
            continue;
        }
        balance(tris.iter().copied(), bal, -1);
        balance(new.iter().copied(), bal, 1);
        old[k] = Some((std::mem::replace(loops, short), std::mem::replace(tris, new)));
    }
    // put faces back while an edge is open that was not
    loop {
        let bad: HashSet<u32> = bal.iter().filter(|&(k, &c)| c != 0 && before.get(k).copied().unwrap_or(0) != c)
            .flat_map(|(&k, _)| [(k >> 32) as u32, k as u32]).collect();
        if bad.is_empty() {
            break;
        }
        let mut any = false;
        for (k, (_, _, loops, tris)) in faces.iter_mut().enumerate() {
            let touches = old[k].as_ref().is_some_and(|(ol, _)| ol.iter().flatten().any(|b| bad.contains(b)));
            if touches {
                if dbg {
                    WHY.lock().unwrap().entry("~2 put back as was").or_insert((0, 0)).0 += 1;
                }
                let (ol, ot) = old[k].take().unwrap();
                balance(tris.iter().copied(), bal, -1);
                balance(ot.iter().copied(), bal, 1);
                *loops = ol;
                *tris = ot;
                any = true;
            }
        }
        if !any {
            // nothing left to put back: should not happen (the first pass left it so)
            break;
        }
    }
}

/// The face's triangles in groups that share edges.
fn by_edges(list: &[usize], f: &[[u32; 3]]) -> Vec<Vec<usize>> {
    let mut up: Vec<usize> = (0..list.len()).collect();
    fn root(up: &mut [usize], mut x: usize) -> usize {
        while up[x] != x {
            up[x] = up[up[x]];
            x = up[x];
        }
        x
    }
    let mut first: HashMap<u64, usize> = HashMap::with_capacity(list.len() * 3);
    for (j, &i) in list.iter().enumerate() {
        for k in 0..3 {
            let e = ekey(f[i][k], f[i][(k + 1) % 3]);
            match first.get(&e) {
                Some(&o) => {
                    let (ra, rb) = (root(&mut up, o), root(&mut up, j));
                    up[ra] = rb;
                }
                None => {
                    first.insert(e, j);
                }
            }
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for (j, &i) in list.iter().enumerate() {
        groups.entry(root(&mut up, j)).or_default().push(i);
    }
    let mut g: Vec<Vec<usize>> = groups.into_values().collect();
    g.sort_unstable_by_key(|x| x[0]);
    g
}

/// The face filled again from its outline, or why not.
#[allow(clippy::type_complexity)]
#[allow(clippy::too_many_arguments)]
fn refill(list: &[usize], n: V, o: V, f: &[[u32; 3]], p64: &[V], vt: &Csr, bal: &HashMap<u64, i32>, strict: bool) -> Result<(Vec<Vec<u32>>, Vec<[u32; 3]>), &'static str> {
    let mut mine = pooled(&P_MINE);
    mine.extend_from_slice(list);
    mine.sort_unstable();
    let (u, v) = frame(n);
    let to2 = |i: u32| {
        let q = sub(p64[i as usize], o);
        (dot(q, u), dot(q, v))
    };
    // each edge split at the face's points lying on it (where triangles meet at a T), found
    // by walking from its ends through the face's triangles
    // net count per segment (a -> b with a < b counts +1, the other way -1): a fold (a
    // zero-area sliver) cancels itself; an outline segment is +-1; more is an overlap
    let mut dir = pooled(&P_DIR);
    // reused for every edge: allocating them per edge (millions of times) made this 100x
    // slower in the threaded WASM build, where every thread waits on one allocator lock
    let mut on = pooled(&P_ON);
    let mut seen = pooled(&P_SEEN);
    let mut stack = pooled(&P_STACK);
    for &i in list {
        let q = f[i];
        for k in 0..3 {
            let (a, b) = (q[k], q[(k + 1) % 3]);
            let (pa, pb) = (to2(a), to2(b));
            let len2 = (pb.0 - pa.0).powi(2) + (pb.1 - pa.1).powi(2);
            on.clear();
            if len2 > 0.0 {
                seen.clear();
                seen.extend([a, b]);
                stack.clear();
                stack.extend([a, b]);
                while let Some(x) = stack.pop() {
                    for &j in vt.of(x) {
                        if mine.binary_search(&(j as usize)).is_err() {
                            continue;
                        }
                        for w in f[j as usize] {
                            if seen.insert(w) {
                                let p = to2(w);
                                let s = ((p.0 - pa.0) * (pb.0 - pa.0) + (p.1 - pa.1) * (pb.1 - pa.1)) / len2;
                                let off = ((pb.0 - pa.0) * (p.1 - pa.1) - (pb.1 - pa.1) * (p.0 - pa.0)).abs() / len2.sqrt();
                                if s > 1e-9 && s < 1.0 - 1e-9 && off < TOL {
                                    on.push((s, w));
                                    stack.push(w);
                                }
                            }
                        }
                    }
                }
                on.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap());
            }
            let mut prev = a;
            for w in on.iter().map(|x| x.1).chain([b]) {
                *dir.entry((prev.min(w), prev.max(w))).or_insert(0) += if prev < w { 1 } else { -1 };
                prev = w;
            }
        }
    }
    if dir.values().any(|&c| c.abs() > 1) {
        return Err("overlap");
    }
    // (sorted: the same loops, so the same triangles, on every run)
    let mut outline = pooled(&P_OUTLINE);
    outline.extend(dir.iter().filter(|(_, &c)| c != 0).map(|(&(a, b), &c)| if c > 0 { (a, b) } else { (b, a) }));
    outline.sort_unstable();
    // loops: at a point the outline passes twice, the turn that keeps the face on the left
    // tightest (the most clockwise way out)
    // (the edges out of a point are a run of the sorted outline: no map of lists to allocate)
    let mut used = pooled(&P_USED);
    used.resize(outline.len(), false);
    let out_of = |v: u32| outline.partition_point(|e| e.0 < v)..outline.partition_point(|e| e.0 <= v);
    let ang = |a: u32, b: u32| {
        let (pa, pb) = (to2(a), to2(b));
        (pb.1 - pa.1).atan2(pb.0 - pa.0)
    };
    let mut loops: Vec<Vec<u32>> = vec![];
    while let Some(si) = used.iter().position(|u| !u) {
        let start = outline[si].0;
        let mut lp = vec![start];
        let (mut prev, mut cur) = (u32::MAX, start);
        loop {
            let mut cands = out_of(cur).filter(|&k| !used[k]);
            let first = cands.next().ok_or("chain")?;
            let k = if prev == u32::MAX {
                first
            } else {
                // turn from the incoming direction: the smallest left turn is the most clockwise
                let inc = ang(prev, cur);
                let turn = |b: u32| {
                    let mut d = ang(cur, b) - inc;
                    while d <= -std::f64::consts::PI {
                        d += 2.0 * std::f64::consts::PI;
                    }
                    while d > std::f64::consts::PI {
                        d -= 2.0 * std::f64::consts::PI;
                    }
                    d
                };
                std::iter::once(first).chain(cands).min_by(|&x, &y| turn(outline[x].1).partial_cmp(&turn(outline[y].1)).unwrap()).unwrap()
            };
            used[k] = true;
            let nx = outline[k].1;
            if nx == start && (lp.len() > 1 || !out_of(start).any(|j| !used[j])) {
                break;
            }
            lp.push(nx);
            (prev, cur) = (cur, nx);
            if lp.len() > outline.len() {
                return Err("chain");
            }
        }
        if lp.len() < 3 {
            return Err("short loop");
        }
        loops.push(lp);
    }
    let new = fill(&loops, n, o, p64, strict)?;
    // the same area as the old triangles
    let (u, v) = frame(n);
    let to2 = |i: u32| {
        let q = sub(p64[i as usize], o);
        (dot(q, u), dot(q, v))
    };
    let tri_area = |q: &[u32; 3]| {
        let (a, b, c) = (to2(q[0]), to2(q[1]), to2(q[2]));
        ((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)) / 2.0
    };
    let old: f64 = list.iter().map(|&i| tri_area(&f[i])).sum();
    let got: f64 = new.iter().map(tri_area).sum();
    if (got - old).abs() > 1e-6 * old.abs().max(1e-6) {
        return Err("area");
    }
    // and the same area in 3D (not only seen along the normal; 1e-4: points up to TOL off
    // the plane, filled flat)
    let (a0, a1) = (area3(list.iter().map(|&i| &f[i]), p64), area3(new.iter(), p64));
    if (a1 - a0).abs() > 1e-4 * a0.max(1e-6) {
        return Err("area 3d");
    }
    // every edge's balance in the piece as it was or 0
    let mut d = pooled(&P_BAL);
    balance(list.iter().map(|&i| f[i]), &mut d, -1);
    balance(new.iter().copied(), &mut d, 1);
    for (&k, &dv) in d.iter() {
        let before = bal.get(&k).copied().unwrap_or(0);
        let after = before + dv;
        if after != 0 && after != before {
            return Err("opens an edge");
        }
    }
    Ok((loops, new))
}

/// The plane's 2D frame (u, v) for normal n.
fn frame(n: V) -> (V, V) {
    let a = if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let c = cross(n, a);
    let l = dot(c, c).sqrt();
    let u = c.map(|x| x / l);
    (u, cross(n, u))
}

/// The region inside `loops` in triangles (see `fill_with`): the reusable triangulator
/// (earcut, its memory kept per thread) first, earcutr where that does not pass the checks
/// (it handles some outlines better: Tested, the house by floor 82% of the triangles with
/// earcut alone, 60% with earcutr).
fn fill(loops: &[Vec<u32>], n: V, o: V, p64: &[V], strict: bool) -> Result<Vec<[u32; 3]>, &'static str> {
    fill_with(loops, n, o, p64, strict, false).or_else(|_| fill_with(loops, n, o, p64, strict, true))
}

/// The region inside `loops` (counterclockwise outers, clockwise holes, seen from where n
/// points) in triangles on the loops' points, or why not. Checked: every triangle facing n,
/// and the triangles' own outline is the loops, edge for edge, so they cover exactly the
/// region the loops bound.
fn fill_with(loops: &[Vec<u32>], n: V, o: V, p64: &[V], strict: bool, alt: bool) -> Result<Vec<[u32; 3]>, &'static str> {
    let (u, v) = frame(n);
    let to2 = |i: u32| {
        let q = sub(p64[i as usize], o);
        (dot(q, u), dot(q, v))
    };
    let area = |lp: &[(f64, f64)]| (0..lp.len()).map(|i| {
        let (a, b) = (lp[i], lp[(i + 1) % lp.len()]);
        a.0 * b.1 - b.0 * a.1
    }).sum::<f64>() / 2.0;
    let inside = |p: (f64, f64), lp: &[(f64, f64)]| {
        let mut c = false;
        for i in 0..lp.len() {
            let (a, b) = (lp[i], lp[(i + 1) % lp.len()]);
            if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) * (b.0 - a.0) / (b.1 - a.1) {
                c = !c;
            }
        }
        c
    };
    // the loops in 2D, one after another (loop r: pts[st[r]..st[r + 1]])
    let mut pts = pooled(&P_L2);
    let mut st = pooled(&P_L2S);
    st.push(0);
    for lp in loops {
        pts.extend(lp.iter().map(|&i| to2(i)));
        st.push(pts.len());
    }
    let l2 = |r: usize| &pts[st[r]..st[r + 1]];
    let mut la = pooled(&P_LA);
    la.extend((0..loops.len()).map(|r| area(l2(r))));
    // outer loops run counterclockwise seen from the side the face looks at, holes clockwise;
    // each hole goes to the smallest outer around one of its points not on that outer
    let mut outers = pooled(&P_OUTERS);
    outers.extend((0..loops.len()).filter(|&i| la[i] > 0.0));
    // (outer, hole)
    let mut holes_of = pooled(&P_HOLEOF);
    for h in (0..loops.len()).filter(|&i| la[i] <= 0.0) {
        let mut best: Option<usize> = None;
        for &oi in outers.iter() {
            let Some(k) = loops[h].iter().position(|x| !loops[oi].contains(x)) else { continue };
            if inside(l2(h)[k], l2(oi)) && best.is_none_or(|b| la[oi] < la[b]) {
                best = Some(oi);
            }
        }
        holes_of.push((best.ok_or("hole")?, h));
    }
    let mut new: Vec<[u32; 3]> = vec![];
    for &oi in outers.iter() {
        let mut flat = pooled(&P_FLAT);
        let mut holes = pooled(&P_HOLES);
        let mut all = pooled(&P_ALL);
        let hs = holes_of.iter().filter(|x| x.0 == oi).map(|x| x.1);
        for (k, r) in std::iter::once(oi).chain(hs).enumerate() {
            if k > 0 {
                holes.push(all.len());
            }
            for (j, &i) in loops[r].iter().enumerate() {
                flat.push([l2(r)[j].0, l2(r)[j].1]);
                all.push(i);
            }
        }
        let mut tri = pooled(&P_TRI);
        if alt {
            let fl: Vec<f64> = flat.iter().flat_map(|p| [p[0], p[1]]).collect();
            tri.extend(earcutr::earcut(&fl, &holes, 2).map_err(|_| "earcut")?);
        } else {
            EARCUT.with(|e| e.borrow_mut().earcut_slice(&flat, &holes, &mut tri));
        }
        if tri.is_empty() {
            return Err("earcut");
        }
        let mut used = pooled(&P_USEDSET);
        let mut part = pooled(&P_PART);
        part.extend(tri.chunks_exact(3).map(|c| [all[c[0]], all[c[1]], all[c[2]]]));
        for q in part.iter_mut() {
            let (a, b, c) = (to2(q[0]), to2(q[1]), to2(q[2]));
            if (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0) < 0.0 {
                q.swap(1, 2);
            }
            used.extend(q.iter());
        }
        // outline points earcut skipped (it drops points in a straight line): put each back
        // into the triangle edge it lies on, or that edge would no longer match its neighbour
        let mut missing = pooled(&P_MISSING);
        missing.extend(all.iter().copied().filter(|i| !used.contains(i)));
        missing.sort_unstable();
        missing.dedup();
        if !missing.is_empty() {
            let back = put_back(std::mem::take(&mut *part), &missing, &to2).ok_or("put back")?;
            *part = back;
        }
        new.extend(part.drain(..));
    }
    let tri_area = |q: &[u32; 3]| {
        let (a, b, c) = (to2(q[0]), to2(q[1]), to2(q[2]));
        ((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)) / 2.0
    };
    let old: f64 = la.iter().sum();
    let got: f64 = new.iter().map(tri_area).sum();
    if new.iter().any(|q| tri_area(q) <= 0.0) {
        return Err("flipped");
    }
    // every new triangle lies in the plane as it is drawn and sliced too: a long thin one
    // across points up to TOL off the plane would tilt by degrees (a crease line in the view)
    let cos_max = (MAX_TILT_DEG.to_radians()).cos();
    for q in &new {
        let [a, b, c] = q.map(|i| p64[i as usize]);
        let m = cross(sub(b, a), sub(c, a));
        let l = dot(m, m).sqrt();
        if l == 0.0 || dot(m, n) / l < cos_max {
            return Err("tilted");
        }
        // strict, no slivers: a cut across one gives two points almost on top of each other,
        // and the cutter's caps can go wrong there
        let lmax = [sub(b, a), sub(c, a), sub(c, b)].iter().map(|e| dot(*e, *e)).fold(0.0, f64::max);
        if strict && l < MIN_SHAPE * lmax {
            return Err("sliver");
        }
    }
    if (got - old).abs() > 1e-6 * old.abs().max(1e-6) {
        return Err("area");
    }
    // the new triangles' own outline is the loops, edge for edge: then they cover exactly
    // the region the loops bound (two fillings with one boundary differ by nothing)
    let mut outline = pooled(&P_OUTLINE2);
    outline.extend(loops.iter().flat_map(|lp| (0..lp.len()).map(move |k| (lp[k], lp[(k + 1) % lp.len()]))));
    let mut nd = pooled(&P_ND);
    for q in &new {
        for k in 0..3 {
            *nd.entry((q[k], q[(k + 1) % 3])).or_insert(0) += 1;
        }
    }
    let mut nb = pooled(&P_NB);
    for (&(a, b), &c) in nd.iter() {
        let r = nd.get(&(b, a)).copied().unwrap_or(0);
        if c > r {
            if c - r > 1 {
                return Err("outline");
            }
            nb.push((a, b));
        }
    }
    let mut ob = pooled(&P_OB);
    ob.extend_from_slice(&outline);
    nb.sort_unstable();
    ob.sort_unstable();
    if *nb != *ob {
        return Err("outline");
    }
    Ok(new)
}

/// Triangles with the `missing` points put back on the edges they lie on: each such
/// triangle, with its edge points, is a convex polygon cut into ears with area (no new
/// points, no zero-area triangles).
fn put_back(part: Vec<[u32; 3]>, missing: &[u32], to2: &dyn Fn(u32) -> (f64, f64)) -> Option<Vec<[u32; 3]>> {
    let mut left: HashSet<u32> = missing.iter().copied().collect();
    let mut out = Vec::with_capacity(part.len() + missing.len() * 2);
    let a2 = |a: u32, b: u32, c: u32| {
        let (a, b, c) = (to2(a), to2(b), to2(c));
        (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
    };
    for q in part {
        let mut poly = vec![];
        for k in 0..3 {
            let (pa, pb) = (to2(q[k]), to2(q[(k + 1) % 3]));
            poly.push(q[k]);
            let len2 = (pb.0 - pa.0).powi(2) + (pb.1 - pa.1).powi(2);
            if len2 == 0.0 {
                continue;
            }
            let mut on: Vec<(f64, u32)> = vec![];
            for &m in missing {
                let p = to2(m);
                let s = ((p.0 - pa.0) * (pb.0 - pa.0) + (p.1 - pa.1) * (pb.1 - pa.1)) / len2;
                let off = ((pb.0 - pa.0) * (p.1 - pa.1) - (pb.1 - pa.1) * (p.0 - pa.0)).abs() / len2.sqrt();
                if s > 1e-9 && s < 1.0 - 1e-9 && off < TOL {
                    on.push((s, m));
                }
            }
            on.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap());
            for &(_, m) in &on {
                left.remove(&m);
            }
            poly.extend(on.into_iter().map(|x| x.1));
        }
        if poly.len() == 3 {
            out.push(q);
            continue;
        }
        // ears: a corner whose triangle with its neighbours has area (in a convex polygon
        // the cut between them then lies inside it)
        let eps = 1e-12 * a2(q[0], q[1], q[2]).abs().max(1e-12);
        while poly.len() > 3 {
            let n = poly.len();
            let k = (0..n).find(|&k| a2(poly[(k + n - 1) % n], poly[k], poly[(k + 1) % n]) > eps)?;
            out.push([poly[(k + n - 1) % n], poly[k], poly[(k + 1) % n]]);
            poly.remove(k);
        }
        if a2(poly[0], poly[1], poly[2]) <= eps {
            return None;
        }
        out.push([poly[0], poly[1], poly[2]]);
    }
    left.is_empty().then_some(out)
}

/// Every element with its flat faces merged (elements never merge into each other), with
/// its points welded within it; `k`: mesh units to printed mm. Logs and reports how many
/// triangles that saved.
pub(super) fn merge_elements(m: &Mesh, starts: &[u32], k: f64, strict: bool, key: &str, rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str)) -> (Mesh, Vec<u32>) {
    crate::progress::start(if key == "merge_flat_early" { crate::progress::MERGE_EARLY } else { crate::progress::EXPORT }, starts.len() - 1);
    let res: Vec<(Vec<Tri>, Stats)> = (0..starts.len() - 1).into_par_iter().with_min_len(16).map(|e| {
        crate::progress::add(1);
        let t: Vec<Tri> = m.f[starts[e] as usize..starts[e + 1] as usize].iter().map(|q| q.map(|v| m.p[v as usize])).collect();
        merge(&t, k, strict)
    }).collect();
    let sum = res.iter().fold(Stats::default(), |a, (_, s)| Stats { tris_in: a.tris_in + s.tris_in, tris_out: a.tris_out + s.tris_out, faces: a.faces + s.faces, kept: a.kept + s.kept });
    let mut out = Mesh { p: vec![], f: Vec::with_capacity(sum.tris_out) };
    let mut st = vec![0u32];
    for (t, _) in &res {
        let mut id: HashMap<[u32; 3], u32> = HashMap::with_capacity(t.len());
        for q in t {
            let f = q.map(|p| *id.entry(p.map(f32::to_bits)).or_insert_with(|| {
                out.p.push(p);
                (out.p.len() - 1) as u32
            }));
            out.f.push(f);
        }
        st.push(out.f.len() as u32);
    }
    if std::env::var_os("R2P_DEBUG_MERGE").is_some() {
        log(&format!("merge_flat left: {:?}", WHY.lock().unwrap()));
    }
    report(sum, key, rep, log);
    (out, st)
}

fn report(sum: Stats, key: &str, rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str)) {
    let what = match key {
        "merge_flat_early" => "before cleaning",
        "merge_flat_cleaned" => "in cleaned.stl",
        _ => "in the pieces",
    };
    log(&format!("flat faces merged {what}: {} -> {} triangles ({:.0}%), {} faces filled from their outline, {} left as they were (would not refill exactly)",
        sum.tris_in, sum.tris_out, 100.0 * sum.tris_out as f64 / sum.tris_in.max(1) as f64, sum.faces, sum.kept));
    rep.insert(key.into(), json!({"triangles_in": sum.tris_in, "triangles": sum.tris_out, "faces": sum.faces, "left": sum.kept}));
}

/// Every finished piece with its flat faces merged (print mm; nothing is cut afterwards).
pub(super) fn merge_pieces(piece_tris: &mut [Vec<Tri>], rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str)) {
    crate::progress::start(crate::progress::MERGE, piece_tris.len());
    let res: Vec<Stats> = piece_tris.par_iter_mut().map(|t| {
        crate::progress::add(1);
        let (m, s) = merge(t, 1.0, false);
        *t = m;
        s
    }).collect();
    let sum = res.iter().fold(Stats::default(), |a, s| Stats { tris_in: a.tris_in + s.tris_in, tris_out: a.tris_out + s.tris_out, faces: a.faces + s.faces, kept: a.kept + s.kept });
    if std::env::var_os("R2P_DEBUG_MERGE").is_some() {
        log(&format!("merge_flat left: {:?}", WHY.lock().unwrap()));
    }
    report(sum, "merge_flat", rep, log);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Edge balance as the cutter counts it (cut.rs is_closed), on exact positions.
    fn closed(t: &[Tri]) -> bool {
        let mut c: HashMap<([u32; 3], [u32; 3]), i32> = HashMap::new();
        for q in t {
            for k in 0..3 {
                let (a, b) = (q[k].map(f32::to_bits), q[(k + 1) % 3].map(f32::to_bits));
                if a < b {
                    *c.entry((a, b)).or_insert(0) += 1;
                } else {
                    *c.entry((b, a)).or_insert(0) -= 1;
                }
            }
        }
        c.values().all(|&n| n == 0)
    }

    fn volume(t: &[Tri]) -> f64 {
        t.iter().map(|q| {
            let [a, b, c] = q.map(|p| p.map(|x| x as f64));
            dot(a, cross(b, c)) / 6.0
        }).sum()
    }

    /// A box whose faces are each an n x n grid of squares (two triangles each).
    fn grid_box(lo: [f32; 3], hi: [f32; 3], n: usize) -> Vec<Tri> {
        let mut t = vec![];
        // each face: axis it is normal to, which end, and two in-plane axes giving the outward
        // normal by their cross product
        for (ax, hi_side) in [(0, false), (0, true), (1, false), (1, true), (2, false), (2, true)] {
            let (mut a, mut b) = ((ax + 1) % 3, (ax + 2) % 3);
            if !hi_side {
                std::mem::swap(&mut a, &mut b);
            }
            let at = |i: usize, j: usize| {
                let mut p = [0f32; 3];
                p[ax] = if hi_side { hi[ax] } else { lo[ax] };
                p[a] = lo[a] + (hi[a] - lo[a]) * i as f32 / n as f32;
                p[b] = lo[b] + (hi[b] - lo[b]) * j as f32 / n as f32;
                p
            };
            for i in 0..n {
                for j in 0..n {
                    t.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
                    t.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
                }
            }
        }
        t
    }

    #[test]
    fn a_grid_box_becomes_twelve_triangles() {
        let t = grid_box([0.0, 0.0, 0.0], [20.0, 10.0, 5.0], 6);
        assert!(closed(&t));
        let (m, s) = merge(&t, 1.0, false);
        // the grid points along the box's edges pass straight through both faces there: they
        // go too, so the box is 12 triangles again
        assert_eq!(s.faces, 6);
        assert!(closed(&m), "still closed");
        assert!((volume(&m) - 1000.0).abs() < 1e-3, "{}", volume(&m));
        assert_eq!(m.len(), 12);
        assert!(m.len() < t.len());
    }

    #[test]
    fn a_box_with_a_square_hole_through_it() {
        // a 30 x 30 x 10 frame (a 10 x 10 hole), each face a grid: the top and bottom have a
        // hole in their outline
        let mut t = vec![];
        for (lo, hi) in [([0.0, 0.0], [10.0, 30.0]), ([20.0, 0.0], [30.0, 30.0]), ([10.0, 0.0], [20.0, 10.0]), ([10.0, 20.0], [20.0, 30.0])] {
            t.extend(grid_box([lo[0], lo[1], 0.0], [hi[0], hi[1], 10.0], 2));
        }
        // the four blocks' touching faces cancel out: drop pairs of opposite triangles
        let key = |q: &Tri| {
            let mut k: Vec<[u32; 3]> = q.iter().map(|p| p.map(f32::to_bits)).collect();
            k.sort();
            k
        };
        let mut count: HashMap<Vec<[u32; 3]>, usize> = HashMap::new();
        for q in &t {
            *count.entry(key(q)).or_insert(0) += 1;
        }
        let t: Vec<Tri> = t.into_iter().filter(|q| count[&key(q)] == 1).collect();
        let v0 = volume(&t);
        let (m, s) = merge(&t, 1.0, false);
        assert!(s.faces > 0);
        assert!((volume(&m) - v0).abs() < 1e-3 * v0, "{} vs {v0}", volume(&m));
        assert_eq!(closed(&m), closed(&t));
        assert!(m.len() < t.len());
    }

    #[test]
    fn a_curve_is_not_flattened() {
        // a strip bent by a tiny angle along its middle: two faces, not one
        let t: Vec<Tri> = vec![
            [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0]],
            [[0.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0]],
            [[10.0, 0.0, 0.0], [20.0, 0.0, 0.01], [20.0, 10.0, 0.01]],
            [[10.0, 0.0, 0.0], [20.0, 10.0, 0.01], [10.0, 10.0, 0.0]],
        ];
        let (m, _) = merge(&t, 1.0, false);
        assert_eq!(m.len(), 4);
    }

    #[test]
    fn a_patchwork_meeting_at_ts_becomes_its_outline() {
        // a 20 x 10 x 5 box whose top is a 10 x 10 square (two triangles) beside a 4 x 4 grid:
        // the grid's points along the middle line sit in the square's edge (T-junctions), so
        // the box counts as open; merged, the top is its outline and the box is closed
        let mut t: Vec<Tri> = grid_box([0.0, 0.0, 0.0], [20.0, 10.0, 5.0], 4).into_iter().filter(|q| q.iter().any(|p| p[2] < 5.0)).collect();
        let at = |x: f32, y: f32| [x, y, 5.0f32];
        // the side faces of grid_box put 5 points on each top edge (x every 5, y every 2.5)
        t.push([at(0.0, 0.0), at(10.0, 0.0), at(10.0, 10.0)]);
        t.push([at(0.0, 0.0), at(10.0, 10.0), at(0.0, 10.0)]);
        for i in 0..4 {
            for j in 0..4 {
                let (x0, x1, y0, y1) = (10.0 + 2.5 * i as f32, 10.0 + 2.5 * (i + 1) as f32, 2.5 * j as f32, 2.5 * (j + 1) as f32);
                t.push([at(x0, y0), at(x1, y0), at(x1, y1)]);
                t.push([at(x0, y0), at(x1, y1), at(x0, y1)]);
            }
        }
        assert!(!closed(&t), "Ts make it open");
        let v0 = volume(&t);
        let (m, s) = merge(&t, 1.0, false);
        assert!(s.faces >= 1);
        assert!((volume(&m) - v0).abs() < 1e-3, "{} vs {v0}", volume(&m));
        let top = m.iter().filter(|q| q.iter().all(|p| p[2] == 5.0)).count();
        assert!(top < 20, "top {top} triangles (was 34)");
    }
}
