//! Piece labels: each piece's number (P01, P02, ... as its part file has it) on
//! the piece itself, so the pieces are easy to tell apart while assembling. Where, by
//! `piece_labels`:
//! - `inside`: raised on an inside floor or wall (covered by the rest of the model: hidden
//!   once assembled), where one fits;
//! - `inside_under` (else `under`), `under` (always): engraved into the piece's underside (a
//!   cut face or the base: hidden once assembled, and the piece still sits flush);
//! - `inside_outside`: raised inside, else raised on an outside face (seen once assembled).
//!
//! Done on the pieces in assembly position, before the part files, so every later output
//! (parts, plates, 3MF, images) carries it.

use super::*;
use crate::bvh::Bvh;

/// Raised text height and engraving depth (mm): two layers at 0.2 mm.
const TEXT_H: f64 = 0.4;
/// Raised text sunk into the face (mm), so the slicer fuses text and piece.
const SINK: f64 = 0.02;
/// Free room needed in front of raised text beyond its height (mm).
const CLEAR: f64 = 0.6;
/// Engraving depths tried (mm: two layers, else one), and the material left behind one (two
/// layers): a 12 cm slab is 0.6 mm at 1:200.
const DEPTHS: [f64; 2] = [0.4, 0.2];
const BACK: f64 = 0.4;
/// Margin around the text on the face (mm).
const MARGIN: f64 = 1.0;
/// Raster cell on a face (mm), and the most cells a face is rasterised with (coarser above).
const CELL: f64 = 0.4;
const MAX_CELLS: f64 = 250_000.0;
/// Pixel sizes tried (mm): the plate labels' 0.8 (6.4 mm text), then 0.6 (4.8 mm).
const PX: [f64; 2] = [0.8, 0.6];

/// Where the label may go, in order of preference (see the module).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Inside,
    InsideUnder,
    Under,
    InsideOutside,
}

impl Mode {
    /// None for "off".
    pub fn parse(s: &str) -> Result<Option<Mode>, String> {
        Ok(Some(match s {
            "off" | "" | "false" => return Ok(None),
            "inside" | "true" => Mode::Inside,
            "inside_under" => Mode::InsideUnder,
            "under" => Mode::Under,
            "inside_outside" => Mode::InsideOutside,
            _ => return Err(format!("piece_labels: '{s}' is not off, inside, inside_under, under or inside_outside")),
        }))
    }
}

type V = [f64; 3];
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn f32v(a: V) -> [f32; 3] {
    a.map(|x| x as f32)
}

/// A piece for ray tests: its BVH and box.
struct Solid {
    bvh: Bvh,
    lo: V,
    hi: V,
}

fn solid(t: &[Tri]) -> Option<Solid> {
    if t.is_empty() {
        return None;
    }
    let p: Vec<[f32; 3]> = t.iter().flatten().copied().collect();
    let f: Vec<[u32; 3]> = (0..t.len() as u32).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect();
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for v in &p {
        for k in 0..3 {
            lo[k] = lo[k].min(v[k] as f64);
            hi[k] = hi[k].max(v[k] as f64);
        }
    }
    Some(Solid { bvh: Bvh::build(&Mesh { p, f }), lo, hi })
}

/// Any hit of the segment o + t d, t in (0, len), in the solid (box test first).
fn hits(s: &Solid, o: V, d: V, len: f64) -> bool {
    let e = add(o, mul(d, len));
    let tol = 1e-6;
    if (0..3).any(|k| o[k].min(e[k]) > s.hi[k] + tol || o[k].max(e[k]) < s.lo[k] - tol) {
        return false;
    }
    s.bvh.hit_within(f32v(o), f32v(d), len as f32)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// facing up
    Floor,
    /// upright
    Wall,
    /// facing down
    Under,
}

/// A flat face of a piece: its triangles (and their indices in the piece), its plane (unit
/// outward normal `n`, offset `d`), its kind and area.
struct Face {
    tris: Vec<[V; 3]>,
    idx: Vec<usize>,
    n: V,
    d: f64,
    kind: Kind,
    area: f64,
}

/// The piece's faces of these kinds (within about 1 deg), triangles grouped by plane
/// (normal and offset on a 0.05 mm grid): floors before walls, undersides lowest first,
/// then the biggest.
fn faces(t: &[Tri], kinds: &[Kind]) -> Vec<Face> {
    let mut by: std::collections::HashMap<(u8, i64, i64), Face> = Default::default();
    for (i, tri) in t.iter().enumerate() {
        let q: [V; 3] = tri.map(|v| v.map(|x| x as f64));
        let c = cross(sub(q[1], q[0]), sub(q[2], q[0]));
        let l = dot(c, c).sqrt();
        if l < 1e-12 {
            continue;
        }
        let n = mul(c, 1.0 / l);
        let kind = if n[2] > 0.9998 { Kind::Floor } else if n[2] < -0.9998 { Kind::Under } else if n[2].abs() < 0.02 { Kind::Wall } else { continue };
        if !kinds.contains(&kind) {
            continue;
        }
        // grouped by the normal's heading in 1 deg steps (floors and undersides: one each)
        let (g, head) = match kind {
            Kind::Floor => ([0.0, 0.0, 1.0], 0),
            Kind::Under => ([0.0, 0.0, -1.0], 0),
            Kind::Wall => {
                let h = n[1].atan2(n[0]).to_degrees().round() as i64;
                let a = (h as f64).to_radians();
                ([a.cos(), a.sin(), 0.0], h.rem_euclid(360))
            }
        };
        let d = dot(g, q[0]);
        let f = by.entry((kind as u8, head, (d / 0.05).round() as i64)).or_insert_with(|| Face { tris: vec![], idx: vec![], n: [0.0; 3], d: 0.0, kind, area: 0.0 });
        // (exact plane below: the area-weighted normal and offset of the face's triangles)
        f.n = add(f.n, mul(c, 0.5));
        f.d += dot(n, q[0]) * l / 2.0;
        f.tris.push(q);
        f.idx.push(i);
        f.area += l / 2.0;
    }
    let mut v: Vec<Face> = by.into_values().map(|mut f| {
        let l = dot(f.n, f.n).sqrt();
        f.n = mul(f.n, 1.0 / l);
        f.d /= f.area;
        match f.kind {
            // level, so text and rays go straight up or down
            Kind::Floor => f.n = [0.0, 0.0, 1.0],
            Kind::Under => f.n = [0.0, 0.0, -1.0],
            // upright, so the text stands straight
            Kind::Wall => {
                let h = (f.n[0] * f.n[0] + f.n[1] * f.n[1]).sqrt();
                f.n = [f.n[0] / h, f.n[1] / h, 0.0];
            }
        }
        f
    }).collect();
    let rank = |f: &Face| match f.kind {
        Kind::Floor => 0,
        Kind::Wall => 1,
        Kind::Under => 2,
    };
    v.sort_by(|a, b| {
        rank(a).cmp(&rank(b))
            // undersides: the piece's bottom first (lowest; d is -z there)
            .then(if a.kind == Kind::Under { a.d.partial_cmp(&b.d).unwrap().reverse() } else { std::cmp::Ordering::Equal })
            .then(b.area.partial_cmp(&a.area).unwrap())
    });
    v
}

/// What a face cell must allow.
#[derive(Clone, Copy, PartialEq)]
enum Need {
    /// raised text, covered further out by the model (hidden once assembled)
    RaisedCovered,
    /// raised text, anywhere free
    Raised,
    /// engraved this deep (mm): material behind the face
    Engraved(f64),
}

/// Where the label goes on a face: the text's corner (on the face plane), its across and up
/// directions (unit, across x up = the face's outward normal), the pixel size, and the
/// margin around the text (mm; whole pixels for an engraving).
struct Spot {
    at: V,
    u: V,
    v: V,
    px: f64,
    margin: f64,
    /// engraving depth (mm)
    depth: f64,
}

/// A spot for `name` on `f` of piece `me`, or None: the cells of the face whose centre is on
/// it and that allow the label (`need`), then a free rectangle of the text size plus its
/// margin, nearest the face's middle.
/// - raised: nothing of the piece within the text and clearance out from the face, nothing of
///   another piece either (which also rules out cut faces: the next piece touches them), and
///   for `RaisedCovered` something of the model further out (a ceiling, the wall opposite);
/// - engraved: material behind the face for the depth and clearance.
fn spot(f: &Face, name: &str, me: usize, solids: &[Option<Solid>], need: Need) -> Option<Spot> {
    let n = f.n;
    // in the plane: across `u0`, up `v0`; walls: up is +z (the text stands upright); floors
    // and undersides: across x (undersides read from below, so across is -x)
    let (u0, v0): (V, V) = match f.kind {
        Kind::Floor => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        Kind::Under => ([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        Kind::Wall => (cross([0.0, 0.0, 1.0], n), [0.0, 0.0, 1.0]),
    };
    let st = |p: V| (dot(p, u0), dot(p, v0));
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for q in f.tris.iter().flatten() {
        let (s, t) = st(*q);
        lo = [lo[0].min(s), lo[1].min(t)];
        hi = [hi[0].max(s), hi[1].max(t)];
    }
    let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
    let chars = name.chars().count() as f64;
    let flat = f.kind != Kind::Wall;
    // the smallest text that could fit, either way round on a level face
    let (sw, sh) = (chars * 8.0 * PX[1] + 2.0 * MARGIN, 8.0 * PX[1] + 2.0 * MARGIN);
    if !((w >= sw && h >= sh) || (flat && w >= sh && h >= sw)) {
        return None;
    }
    let cell = CELL.max((w * h / MAX_CELLS).sqrt());
    let (nx, ny) = ((w / cell).ceil() as usize + 1, (h / cell).ceil() as usize + 1);
    let mut on = vec![false; nx * ny];
    for q in &f.tris {
        let p: Vec<(f64, f64)> = q.iter().map(|&x| st(x)).collect();
        let (smin, smax) = (p.iter().map(|a| a.0).fold(f64::INFINITY, f64::min), p.iter().map(|a| a.0).fold(f64::NEG_INFINITY, f64::max));
        let (tmin, tmax) = (p.iter().map(|a| a.1).fold(f64::INFINITY, f64::min), p.iter().map(|a| a.1).fold(f64::NEG_INFINITY, f64::max));
        let i0 = ((smin - lo[0]) / cell).floor().max(0.0) as usize;
        let i1 = (((smax - lo[0]) / cell).ceil() as usize).min(nx - 1);
        let j0 = ((tmin - lo[1]) / cell).floor().max(0.0) as usize;
        let j1 = (((tmax - lo[1]) / cell).ceil() as usize).min(ny - 1);
        for j in j0..=j1 {
            for i in i0..=i1 {
                let (s, t) = (lo[0] + (i as f64 + 0.5) * cell, lo[1] + (j as f64 + 0.5) * cell);
                let e = |a: (f64, f64), b: (f64, f64)| (b.0 - a.0) * (t - a.1) - (b.1 - a.1) * (s - a.0);
                let (e0, e1, e2) = (e(p[0], p[1]), e(p[1], p[2]), e(p[2], p[0]));
                if (e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0) || (e0 <= 0.0 && e1 <= 0.0 && e2 <= 0.0) {
                    on[j * nx + i] = true;
                }
            }
        }
    }
    let room = TEXT_H + CLEAR;
    let eps = 0.01;
    let me_s = solids[me].as_ref()?;
    let others = || solids.iter().enumerate().filter(move |&(k, _)| k != me).filter_map(|(_, s)| s.as_ref());
    let free: Vec<bool> = (0..nx * ny).map(|c| {
        if !on[c] {
            return false;
        }
        let (i, j) = (c % nx, c / nx);
        let p = add(add(mul(u0, lo[0] + (i as f64 + 0.5) * cell), mul(v0, lo[1] + (j as f64 + 0.5) * cell)), mul(n, f.d));
        if let Need::Engraved(depth) = need {
            // material behind the face: nothing of the piece within the depth and what must
            // stay behind it (a hair less: the far face at exactly that depth is fine)
            return !hits(me_s, sub(p, mul(n, eps)), mul(n, -1.0), depth + BACK - 2.0 * eps);
        }
        // room in the piece itself, out from just above the face
        if hits(me_s, add(p, mul(n, eps)), n, room) {
            return false;
        }
        // nothing of another piece there, from just behind the face (a piece touching it:
        // this face is a cut)
        if others().any(|s| hits(s, sub(p, mul(n, eps)), n, room + eps)) {
            return false;
        }
        if need == Need::Raised {
            return true;
        }
        // covered further out (a ceiling, the wall opposite): inside, hidden once assembled
        let far = add(p, mul(n, room));
        hits(me_s, far, n, 1e9) || others().any(|s| hits(s, far, n, 1e9))
    }).collect();
    // free rectangles by prefix sums
    let mut sum = vec![0u32; (nx + 1) * (ny + 1)];
    for j in 0..ny {
        for i in 0..nx {
            sum[(j + 1) * (nx + 1) + i + 1] = free[j * nx + i] as u32 + sum[j * (nx + 1) + i + 1] + sum[(j + 1) * (nx + 1) + i] - sum[j * (nx + 1) + i];
        }
    }
    let all_free = |i: usize, j: usize, a: usize, b: usize| {
        let s = sum[(j + b) * (nx + 1) + i + a] + sum[j * (nx + 1) + i] - sum[j * (nx + 1) + i + a] - sum[(j + b) * (nx + 1) + i];
        s as usize == a * b
    };
    for px in PX {
        let (tw, th) = (chars * 8.0 * px, 8.0 * px);
        // an engraving's margin is whole pixels (its grid meets the face's triangulation)
        let margin = if matches!(need, Need::Engraved(_)) { (MARGIN / px).ceil() * px } else { MARGIN };
        // level faces: as is, then turned a quarter (across along +v, up along -u)
        let turns: &[bool] = if flat { &[false, true] } else { &[false] };
        for &turned in turns {
            let (rw, rh) = if turned { (th, tw) } else { (tw, th) };
            let (a, b) = (((rw + 2.0 * margin) / cell).ceil() as usize, ((rh + 2.0 * margin) / cell).ceil() as usize);
            if a > nx || b > ny {
                continue;
            }
            let (ci, cj) = (nx as f64 / 2.0, ny as f64 / 2.0);
            let mut best: Option<(f64, usize, usize)> = None;
            for j in 0..=ny - b {
                for i in 0..=nx - a {
                    if all_free(i, j, a, b) {
                        let dd = (i as f64 + a as f64 / 2.0 - ci).powi(2) + (j as f64 + b as f64 / 2.0 - cj).powi(2);
                        if best.is_none_or(|x| dd < x.0) {
                            best = Some((dd, i, j));
                        }
                    }
                }
            }
            if let Some((_, i, j)) = best {
                // the rectangle's corner, then the text's (the margin in)
                let corner = add(add(mul(u0, lo[0] + i as f64 * cell + margin), mul(v0, lo[1] + j as f64 * cell + margin)), mul(n, f.d));
                let (u, v, at) = if turned { (v0, mul(u0, -1.0), add(corner, mul(u0, rw))) } else { (u0, v0, corner) };
                let depth = if let Need::Engraved(d) = need { d } else { 0.0 };
                return Some(Spot { at, u, v, px, margin, depth });
            }
        }
    }
    None
}

/// Raised text at `sp`, out along the face normal (sunk SINK into the face).
fn raised(name: &str, sp: &Spot) -> Vec<Tri> {
    let (t, _) = crate::plates::text_tris(name, sp.px, TEXT_H + SINK);
    let n = cross(sp.u, sp.v);
    t.into_iter().map(|tri| tri.map(|p| {
        let (x, y, z) = (p[0] as f64, p[1] as f64, p[2] as f64 - SINK);
        f32v(add(add(add(sp.at, mul(sp.u, x)), mul(sp.v, y)), mul(n, z)))
    })).collect()
}

/// Engraves `name` at `sp` into face `f` of the piece `t`: the face is triangulated again with
/// a hole where the text goes (its outline kept, so the piece stays closed), and the hole is
/// filled with the text's pixel grid, flat where there is no text and pockets `sp.depth`
/// deep where there is. False (and nothing changed) when the face cannot be redone cleanly.
fn engrave(t: &mut Vec<Tri>, f: &Face, sp: &Spot, name: &str) -> bool {
    let n = cross(sp.u, sp.v);
    let (gw, gh, bits) = crate::plates::text_bitmap(name);
    let m = (sp.margin / sp.px).round() as i64;
    let (x0, y0, x1, y1) = (-m, -m, gw as i64 + m, gh as i64 + m);
    // grid point (x, y) at depth k (0 the face, 1 the pocket bottom), exactly the same f32
    // every time it is made
    let gp = |x: i64, y: i64, k: i64| f32v(add(add(add(sp.at, mul(sp.u, x as f64 * sp.px)), mul(sp.v, y as f64 * sp.px)), mul(n, -(k as f64) * sp.depth)));
    // 2D (grid units) of any point
    let to2 = |p: [f32; 3]| {
        let q = sub(p.map(|x| x as f64), sp.at);
        (dot(q, sp.u) / sp.px, dot(q, sp.v) / sp.px)
    };
    // the face's outline: directed edges with no reverse in the face, chained into loops
    let key = |p: [f32; 3]| p.map(|x| x.to_bits());
    let mut id: std::collections::HashMap<[u32; 3], usize> = Default::default();
    let mut pts: Vec<[f32; 3]> = vec![];
    // the face's triangles, and any zero-area ones lying in its plane (slivers the cut caps
    // leave along an outline): they go too, or their edges would no longer match
    // (the text's corner is on the face plane)
    let on_plane = |p: [f32; 3]| (dot(n, p.map(|x| x as f64)) - dot(n, sp.at)).abs() < 1e-3;
    let mut face: std::collections::HashSet<usize> = f.idx.iter().copied().collect();
    for (i, q) in t.iter().enumerate() {
        let c = cross(sub(q[1].map(|x| x as f64), q[0].map(|x| x as f64)), sub(q[2].map(|x| x as f64), q[0].map(|x| x as f64)));
        if dot(c, c) < 1e-18 && q.iter().all(|&p| on_plane(p)) {
            face.insert(i);
        }
    }
    // only the connected part of the face under the text (triangles sharing edges): other
    // elements' faces in the plane, even overlapping it, are left as they are
    {
        let mut list: Vec<usize> = face.iter().copied().collect();
        list.sort_unstable();
        let mut up: Vec<usize> = (0..list.len()).collect();
        fn root(up: &mut [usize], mut x: usize) -> usize {
            while up[x] != x {
                up[x] = up[up[x]];
                x = up[x];
            }
            x
        }
        let mut by_edge: std::collections::HashMap<([u32; 3], [u32; 3]), usize> = Default::default();
        for (j, &i) in list.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = (key(t[i][k]), key(t[i][(k + 1) % 3]));
                let e = if a < b { (a, b) } else { (b, a) };
                if let Some(&o) = by_edge.get(&e) {
                    let (ra, rb) = (root(&mut up, o), root(&mut up, j));
                    up[ra] = rb;
                } else {
                    by_edge.insert(e, j);
                }
            }
        }
        let c = ((x0 + x1) as f64 / 2.0, (y0 + y1) as f64 / 2.0);
        let under = list.iter().position(|&i| {
            let (a, b, d) = (to2(t[i][0]), to2(t[i][1]), to2(t[i][2]));
            let e = |p: (f64, f64), q: (f64, f64)| (q.0 - p.0) * (c.1 - p.1) - (q.1 - p.1) * (c.0 - p.0);
            let (e0, e1, e2) = (e(a, b), e(b, d), e(d, a));
            (e0 > 0.0 && e1 > 0.0 && e2 > 0.0) || (e0 < 0.0 && e1 < 0.0 && e2 < 0.0)
        });
        let Some(j0) = under else { return false };
        let r0 = root(&mut up, j0);
        face = list.iter().enumerate().filter(|&(j, _)| root(&mut up, j) == r0).map(|(_, &i)| i).collect();
    }
    let mut edges: std::collections::HashSet<(usize, usize)> = Default::default();
    let mut face_list: Vec<usize> = face.iter().copied().collect();
    face_list.sort_unstable();
    for &i in &face_list {
        let v = t[i].map(|p| *id.entry(key(p)).or_insert_with(|| {
            pts.push(p);
            pts.len() - 1
        }));
        for k in 0..3 {
            edges.insert((v[k], v[(k + 1) % 3]));
        }
    }
    // edges the rest of the piece also uses stay outline (where two elements' faces meet in
    // the plane, each element's own wall runs along the seam)
    let mut rest: std::collections::HashSet<([u32; 3], [u32; 3])> = Default::default();
    for (i, q) in t.iter().enumerate() {
        if !face.contains(&i) {
            for k in 0..3 {
                let (a, b) = (key(q[k]), key(q[(k + 1) % 3]));
                rest.insert(if a < b { (a, b) } else { (b, a) });
            }
        }
    }
    let used = |a: usize, b: usize| {
        let (ka, kb) = (key(pts[a]), key(pts[b]));
        rest.contains(&if ka < kb { (ka, kb) } else { (kb, ka) })
    };
    // (in a fixed order: the same loops, so the same triangles, on every run)
    let mut sorted: Vec<(usize, usize)> = edges.iter().copied().collect();
    sorted.sort_unstable();
    let mut next: std::collections::HashMap<usize, Vec<usize>> = Default::default();
    for &(a, b) in &sorted {
        if !edges.contains(&(b, a)) || used(a, b) {
            next.entry(a).or_default().push(b);
        }
    }
    let mut loops: Vec<Vec<usize>> = vec![];
    while let Some(start) = next.iter().filter(|(_, v)| !v.is_empty()).map(|(&k, _)| k).min() {
        let mut lp = vec![start];
        let mut cur = start;
        loop {
            let Some(nx) = next.get_mut(&cur).and_then(|v| v.pop()) else { return false };
            if nx == start {
                break;
            }
            lp.push(nx);
            cur = nx;
            if lp.len() > edges.len() {
                return false;
            }
        }
        loops.push(lp);
    }
    let area2 = |lp: &[(f64, f64)]| (0..lp.len()).map(|i| {
        let (a, b) = (lp[i], lp[(i + 1) % lp.len()]);
        a.0 * b.1 - b.0 * a.1
    }).sum::<f64>();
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
    let l2: Vec<Vec<(f64, f64)>> = loops.iter().map(|lp| lp.iter().map(|&i| to2(pts[i])).collect()).collect();
    // outer loops run counterclockwise seen from outside the face, holes clockwise
    let outers: Vec<usize> = (0..loops.len()).filter(|&i| area2(&l2[i]) > 0.0).collect();
    // the text's hole: the grid's border, every grid point on it, clockwise
    let mut ring: Vec<(i64, i64)> = vec![];
    for y in y0..y1 {
        ring.push((x0, y));
    }
    for x in x0..x1 {
        ring.push((x, y1));
    }
    for y in (y0 + 1..=y1).rev() {
        ring.push((x1, y));
    }
    for x in (x0 + 1..=x1).rev() {
        ring.push((x, y0));
    }
    let centre = ((x0 + x1) as f64 / 2.0, (y0 + y1) as f64 / 2.0);
    let mut new: Vec<[[f32; 3]; 3]> = vec![];
    let mut ring_pts: Vec<[f32; 3]> = vec![];
    let mut holed = false;
    for &o in &outers {
        // its holes: the clockwise loops inside it (and the text's, if it is here)
        let mut rings: Vec<Vec<[f32; 3]>> = vec![loops[o].iter().map(|&i| pts[i]).collect()];
        for h in (0..loops.len()).filter(|&h| area2(&l2[h]) < 0.0 && inside(l2[h][0], &l2[o])) {
            rings.push(loops[h].iter().map(|&i| pts[i]).collect());
        }
        if !holed && inside(centre, &l2[o]) {
            rings.push(ring.iter().map(|&(x, y)| gp(x, y, 0)).collect());
            holed = true;
        }
        let mut flat2 = vec![];
        let mut holes = vec![];
        let mut all: Vec<[f32; 3]> = vec![];
        for (k, r) in rings.iter().enumerate() {
            if k > 0 {
                holes.push(all.len());
            }
            for &p in r {
                let (x, y) = to2(p);
                flat2.extend([x, y]);
                all.push(p);
            }
        }
        let Ok(tri) = earcutr::earcut(&flat2, &holes, 2) else { return false };
        for c in tri.chunks_exact(3) {
            new.push([all[c[0]], all[c[1]], all[c[2]]]);
        }
        ring_pts.extend(all);
    }
    if !holed {
        return false;
    }
    // the same area as the face less the text's hole, or it went wrong
    let tri_area = |q: &[[f32; 3]; 3]| {
        let (a, b, c) = (to2(q[0]), to2(q[1]), to2(q[2]));
        ((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)) / 2.0
    };
    let face_area: f64 = face.iter().map(|&i| tri_area(&t[i]).abs()).sum();
    let hole = ((x1 - x0) * (y1 - y0)) as f64;
    let got: f64 = new.iter().map(|q| tri_area(q).abs()).sum();
    if (got + hole - face_area).abs() > 1e-4 * face_area.max(1.0) {
        return false;
    }
    // every triangle facing out; split at outline points earcut left lying on its edges
    let mut out: Vec<Tri> = vec![];
    for q in new {
        let q = if tri_area(&q) < 0.0 { [q[0], q[2], q[1]] } else { q };
        let mut poly = vec![];
        for k in 0..3 {
            let (a, b) = (q[k], q[(k + 1) % 3]);
            poly.push(a);
            let (pa, pb) = (to2(a), to2(b));
            let len2 = (pb.0 - pa.0).powi(2) + (pb.1 - pa.1).powi(2);
            if len2 < 1e-18 {
                continue;
            }
            let mut on: Vec<(f64, [f32; 3])> = ring_pts.iter().filter_map(|&p| {
                if p == a || p == b {
                    return None;
                }
                let pp = to2(p);
                let s = ((pp.0 - pa.0) * (pb.0 - pa.0) + (pp.1 - pa.1) * (pb.1 - pa.1)) / len2;
                let off = ((pb.0 - pa.0) * (pp.1 - pa.1) - (pb.1 - pa.1) * (pp.0 - pa.0)).abs() / len2.sqrt();
                // (grid units: 1e-3 is under a micron, above f32 rounding far from the origin)
                (s > 1e-9 && s < 1.0 - 1e-9 && off < 1e-3).then_some((s, p))
            }).collect();
            on.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap());
            on.dedup_by(|x, y| x.1 == y.1);
            poly.extend(on.into_iter().map(|x| x.1));
        }
        if poly.len() == 3 {
            out.push(q);
        } else {
            // a fan from the middle: no sliver along the split edges
            let c = f32v(mul(poly.iter().fold([0.0; 3], |s, p| add(s, p.map(|x| x as f64))), 1.0 / poly.len() as f64));
            for k in 0..poly.len() {
                out.push([c, poly[k], poly[(k + 1) % poly.len()]]);
            }
        }
    }
    // the text's grid: flat cells, pockets, and the pockets' walls (facing into them)
    let text = |x: i64, y: i64| x >= 0 && y >= 0 && (x as usize) < gw && (y as usize) < gh && bits[y as usize * gw + x as usize];
    for y in y0..y1 {
        for x in x0..x1 {
            let k = text(x, y) as i64;
            let (a, b, c, d) = (gp(x, y, k), gp(x + 1, y, k), gp(x + 1, y + 1, k), gp(x, y + 1, k));
            out.push([a, b, c]);
            out.push([a, c, d]);
            if k == 1 {
                // walls where a pocket meets the face: below, right, above, left
                for (dx, dy, p0, p1) in [(0, -1, (x, y), (x + 1, y)), (1, 0, (x + 1, y), (x + 1, y + 1)), (0, 1, (x + 1, y + 1), (x, y + 1)), (-1, 0, (x, y + 1), (x, y))] {
                    if !text(x + dx, y + dy) {
                        let (t0, t1, b0, b1) = (gp(p0.0, p0.1, 0), gp(p1.0, p1.1, 0), gp(p0.0, p0.1, 1), gp(p1.0, p1.1, 1));
                        out.push([t0, t1, b1]);
                        out.push([t0, b1, b0]);
                    }
                }
            }
        }
    }
    // the face's old triangles out, the new ones in
    let kept: Vec<Tri> = t.iter().enumerate().filter(|(i, _)| !face.contains(i)).map(|(_, q)| *q).collect();
    *t = kept;
    t.extend(out);
    true
}

/// A label put on a piece: which, how and where its text starts (model mm).
struct Placed {
    name: String,
    how: &'static str,
    at: V,
    px: f64,
}

/// Labels the pieces that have a name (in assembly position, as their triangles) as `mode`
/// says; returns what was placed, in piece order.
fn label_named(piece_tris: &mut [Vec<Tri>], names: &[Option<String>], mode: Mode) -> Vec<Placed> {
    let solids: Vec<Option<Solid>> = piece_tris.par_iter().map(|t| solid(t)).collect();
    let debug = std::env::var_os("R2P_DEBUG_LABELS").is_some();
    let done: Vec<Option<(Vec<Tri>, Placed)>> = (0..piece_tris.len()).into_par_iter().map(|id| {
        let name = names[id].as_ref()?;
        let t = &piece_tris[id];
        let note = |how: &'static str, sp: &Spot| {
            if debug {
                let r = |a: V| a.map(|x| (x * 100.0).round() / 100.0);
                eprintln!("label {name}: {how} at {:?}, across {:?}, up {:?}, {} mm pixels", r(sp.at), r(sp.u), r(sp.v), sp.px);
            }
            Placed { name: name.clone(), how, at: sp.at, px: sp.px }
        };
        let raise = |need: Need| faces(t, &[Kind::Floor, Kind::Wall]).iter().find_map(|f| spot(f, name, id, &solids, need).map(|sp| {
            let mut t2 = t.clone();
            t2.extend(raised(name, &sp));
            let how = match (f.kind, need) {
                (Kind::Floor, Need::RaisedCovered) => "inside floor",
                (_, Need::RaisedCovered) => "inside wall",
                (Kind::Floor, _) => "outside, on top",
                _ => "outside wall",
            };
            (t2, note(how, &sp))
        }));
        // two layers deep on any underside first, then one
        let unders = faces(t, &[Kind::Under]);
        let under = || DEPTHS.iter().flat_map(|&dp| unders.iter().map(move |f| (dp, f))).find_map(|(dp, f)| {
            let sp = spot(f, name, id, &solids, Need::Engraved(dp))?;
            let mut t2 = t.clone();
            let ok = engrave(&mut t2, f, &sp, name);
            if !ok && debug {
                eprintln!("label {name}: an underside at {:.2} mm could not be engraved cleanly", -f.d);
            }
            ok.then(|| (t2, note("engraved under", &sp)))
        });
        match mode {
            Mode::Inside => raise(Need::RaisedCovered),
            Mode::InsideUnder => raise(Need::RaisedCovered).or_else(under),
            Mode::Under => under(),
            Mode::InsideOutside => raise(Need::RaisedCovered).or_else(|| raise(Need::Raised)),
        }
    }).collect();
    let mut out = vec![];
    for (id, l) in done.into_iter().enumerate() {
        if let Some((t, p)) = l {
            piece_tris[id] = t;
            out.push(p);
        }
    }
    out
}

/// Labels the pieces as `mode` says (see the module); a piece with no spot gets none.
pub(super) fn label_pieces(piece_tris: &mut [Vec<Tri>], grid: &Grid, mode: Mode, rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str)) {
    // the part files' numbers (by cell, so they can skip empty cells)
    let mut names = vec![None; piece_tris.len()];
    for (k, c) in grid.cells.iter().enumerate() {
        let id = grid.id(*c);
        if !piece_tris[id].is_empty() {
            names[id] = Some(output::piece_number(k));
        }
    }
    let placed = label_named(piece_tris, &names, mode);
    let n = names.iter().filter(|n| n.is_some()).count();
    let count = |h: &str| placed.iter().filter(|l| l.how == h).count();
    let kinds = ["inside floor", "inside wall", "engraved under", "outside, on top", "outside wall"];
    let parts: Vec<String> = kinds.iter().filter(|h| count(h) > 0).map(|h| format!("{} {h}", count(h))).collect();
    log(&format!("piece labels: {} of {n} pieces labelled{}", placed.len(), if parts.is_empty() { String::new() } else { format!(" ({})", parts.join(", ")) }));
    let r = |a: V| a.map(|x| (x * 100.0).round() / 100.0);
    rep.insert("piece_labels".into(), json!({"mode": format!("{mode:?}"), "pieces": n, "labelled": placed.len(),
        "labels": placed.iter().map(|l| json!({"piece": l.name, "on": l.how, "at_mm": r(l.at), "pixel_mm": l.px})).collect::<Vec<_>>()}));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A closed box as outward triangles.
    fn cuboid(lo: V, hi: V) -> Vec<Tri> {
        let c = |i: usize| [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }].map(|x| x as f32);
        // faces as corner indices, counterclockwise seen from outside
        let q = [(0, 2, 3, 1), (4, 5, 7, 6), (0, 1, 5, 4), (2, 6, 7, 3), (0, 4, 6, 2), (1, 3, 7, 5)];
        q.iter().flat_map(|&(a, b, cc, d)| [[c(a), c(b), c(cc)], [c(a), c(cc), c(d)]]).collect()
    }

    /// A room 60 x 40 mm inside, 2 mm walls, a 2 mm floor slab, walls 30 mm high.
    fn room() -> Vec<Tri> {
        let mut t = cuboid([0.0, 0.0, 0.0], [64.0, 44.0, 2.0]);
        t.extend(cuboid([0.0, 0.0, 2.0], [2.0, 44.0, 32.0]));
        t.extend(cuboid([62.0, 0.0, 2.0], [64.0, 44.0, 32.0]));
        t.extend(cuboid([2.0, 0.0, 2.0], [62.0, 2.0, 32.0]));
        t.extend(cuboid([2.0, 42.0, 2.0], [62.0, 44.0, 32.0]));
        t
    }

    fn label(pieces: &mut [Vec<Tri>], mode: Mode) -> Vec<Placed> {
        let names: Vec<Option<String>> = (0..pieces.len()).map(|i| Some(format!("P{:02}", i + 1))).collect();
        label_named(pieces, &names, mode)
    }

    /// Every edge walked as often one way as the other (corners matched by position).
    fn closed(t: &[Tri]) -> bool {
        let key = |v: [f32; 3]| v.map(|x| x.to_bits());
        let mut e: std::collections::HashMap<([u32; 3], [u32; 3]), i32> = Default::default();
        for q in t {
            for k in 0..3 {
                let (a, b) = (key(q[k]), key(q[(k + 1) % 3]));
                if a < b { *e.entry((a, b)).or_insert(0) += 1 } else { *e.entry((b, a)).or_insert(0) -= 1 }
            }
        }
        let bad: Vec<_> = e.iter().filter(|(_, &n)| n != 0).take(12).map(|(k, n)| (k.0.map(f32::from_bits), k.1.map(f32::from_bits), *n)).collect();
        if !bad.is_empty() {
            eprintln!("{} open edges, e.g. {:?}", e.values().filter(|&&n| n != 0).count(), bad);
        }
        bad.is_empty()
    }

    fn volume(t: &[Tri]) -> f64 {
        t.iter().map(|q| {
            let [a, b, c] = q.map(|v| v.map(|x| x as f64));
            dot(a, cross(b, c)) / 6.0
        }).sum()
    }

    #[test]
    fn a_covered_room_gets_its_label_on_the_floor() {
        // the room, and the storey above resting on its walls (its slab is the ceiling)
        let mut p = vec![room(), cuboid([0.0, 0.0, 32.0], [64.0, 44.0, 34.0])];
        let n0 = p[0].len();
        let l = label(&mut p, Mode::Inside);
        let r = l.iter().find(|x| x.name == "P01").expect("room labelled");
        assert!(r.how == "inside floor" && (r.at[2] - 2.0).abs() < 1e-6, "on the floor at 2 mm: {:?}", r.at);
        assert!(r.at[0] > 2.0 && r.at[1] > 2.0 && r.at[0] < 62.0 && r.at[1] < 42.0, "{:?}", r.at);
        assert!(p[0].len() > n0);
        // the slab above: its top is open sky, its underside faces down: none inside
        assert!(!l.iter().any(|x| x.name == "P02"));
    }

    #[test]
    fn an_open_room_is_labelled_on_a_wall_not_its_floor() {
        let mut p = vec![room()];
        let l = label(&mut p, Mode::Inside);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].how, "inside wall", "{:?}", l[0].at);
    }

    #[test]
    fn nothing_inside_on_an_open_slab_or_a_cut_top() {
        assert!(label(&mut [cuboid([0.0, 0.0, 0.0], [80.0, 60.0, 3.0])], Mode::Inside).is_empty());
        // a block with the next one resting on its top (a cut): the top is not inside
        let mut p = vec![cuboid([0.0, 0.0, 0.0], [80.0, 60.0, 20.0]), cuboid([0.0, 0.0, 20.0], [80.0, 60.0, 40.0])];
        assert!(!label(&mut p, Mode::Inside).iter().any(|x| x.name == "P01"));
    }

    #[test]
    fn engraved_under_when_nothing_inside_and_the_piece_stays_closed() {
        // two stacked blocks: nothing inside; each engraved into its underside
        let mut p = vec![cuboid([0.0, 0.0, 0.0], [80.0, 60.0, 20.0]), cuboid([0.0, 0.0, 20.0], [80.0, 60.0, 40.0])];
        let v0: Vec<f64> = p.iter().map(|t| volume(t)).collect();
        let l = label(&mut p, Mode::InsideUnder);
        assert_eq!(l.len(), 2, "{:?}", l.iter().map(|x| (&x.name, x.how)).collect::<Vec<_>>());
        for (k, t) in p.iter().enumerate() {
            assert_eq!(l[k].how, "engraved under");
            assert!(closed(t), "P{:02} not closed after engraving", k + 1);
            // the text's pockets take some volume out, a little
            let dv = v0[k] - volume(t);
            assert!(dv > 1.0 && dv < 60.0, "P{:02}: volume taken {dv:.2} mm3", k + 1);
            // on the underside
            assert!((l[k].at[2] - 20.0 * k as f64).abs() < 1e-6, "{:?}", l[k].at);
        }
    }

    #[test]
    fn under_always_and_raised_outside_as_asked() {
        // the covered room, engraved under all the same
        let mut p = vec![room(), cuboid([0.0, 0.0, 32.0], [64.0, 44.0, 34.0])];
        let l = label(&mut p, Mode::Under);
        assert!(l.iter().all(|x| x.how == "engraved under") && l.len() == 2, "{:?}", l.iter().map(|x| (&x.name, x.how)).collect::<Vec<_>>());
        assert!(p.iter().all(|t| closed(t)));
        // an open slab: raised on its top, outside
        let mut p = vec![cuboid([0.0, 0.0, 0.0], [80.0, 60.0, 3.0])];
        let l = label(&mut p, Mode::InsideOutside);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].how, "outside, on top");
    }

    #[test]
    fn no_engraving_where_the_material_is_too_thin() {
        // a slab 0.5 mm thick: even one layer deep would leave under two behind it
        assert!(label(&mut [cuboid([0.0, 0.0, 0.0], [80.0, 60.0, 0.5])], Mode::Under).is_empty());
        // 0.7 mm: one layer deep (0.2), not two
        let mut p = vec![cuboid([0.0, 0.0, 0.0], [80.0, 60.0, 0.7])];
        let v0 = volume(&p[0]);
        assert_eq!(label(&mut p, Mode::Under).len(), 1);
        assert!(closed(&p[0]));
        let dv = v0 - volume(&p[0]);
        assert!(dv > 0.5 && dv < 30.0, "one layer deep: {dv:.2} mm3");
    }
}
