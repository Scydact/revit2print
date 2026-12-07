//! Output: part STLs, plate STL and 3MF files (centred on the bed, edge warning), the
//! all-plates project, the parts list in the report, images.

use super::*;
use super::plating::{Lab, Layout};
use crate::plates::LABEL_STRIP;

pub(super) struct Part {
    pub name: String,
    pub cell: [usize; 3],
    pub id: usize,
    pub min: [f64; 3],
    pub size: [f64; 3],
    pub plate: usize,
    /// print pose (plate optimisation) and support areas, mm2: (chosen, upright)
    pub pose: crate::plates::Pose,
    pub support: (f64, f64),
    /// carries floating slivers: the project 3MF turns supports on for it
    pub needs_support: bool,
    /// its triangles in its plate's STL: (first, count), for viewers that colour by piece
    pub plate_tris: (usize, usize),
}

/// parts/*.stl and clean_full.stl (the parts one after another, unless the sink makes it
/// itself), and the parts list.
/// A piece's number from its cell's place in the grid (`Grid::cells`): P01... Empty cells
/// keep their numbers, so numbers can skip. The part files and the piece labels both use it.
pub(super) fn piece_number(k: usize) -> String {
    format!("P{:02}", k + 1)
}

pub(super) fn write_parts(piece_tris: &[Vec<Tri>], grid: &Grid, needs_support: &[usize], sink: &mut dyn Sink) -> Result<Vec<Part>, String> {
    let cells = &grid.cells;
    let cell_id = |c: [usize; 3]| grid.id(c);
    let mut parts: Vec<Part> = vec![];
    let mut all: Vec<Tri> = vec![];
    for (k, c) in cells.iter().enumerate() {
        let id = cell_id(*c);
        let t = &piece_tris[id];
        if t.is_empty() {
            continue;
        }
        let name = format!("{}_x{}y{}z{}", piece_number(k), c[0], c[1], c[2]);
        sink.put(&format!("parts/{name}.stl"), stl_bytes(t))?;
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for tri in t {
            for v in tri {
                for q in 0..3 {
                    lo[q] = lo[q].min(v[q] as f64);
                    hi[q] = hi[q].max(v[q] as f64);
                }
            }
        }
        if sink.wants_full() {
            all.extend_from_slice(t);
        }
        parts.push(Part { name, cell: *c, id, min: lo.map(r1), size: [r1(hi[0] - lo[0]), r1(hi[1] - lo[1]), r1(hi[2] - lo[2])], plate: 0,
            pose: crate::plates::Pose::Upright, support: (0.0, 0.0), needs_support: needs_support.contains(&id), plate_tris: (0, 0) });
    }
    if sink.wants_full() {
        sink.put("clean_full.stl", stl_bytes(&all))?;
    }
    drop(all);
    Ok(parts)
}

/// plates/plate_NN.stl and .3mf, all_plates_orca_bambu*.3mf, and the report's parts list.
#[allow(clippy::too_many_arguments)]
/// Bed position of a placed piece and of its label (a turned item turns its label with it).
fn place(l: &Layout, o: &Opts, origin: [f64; 2], pc: &crate::pack::Place) -> ((f64, f64), Option<(f64, f64)>) {
    let (x, y) = (pc.x + o.margin + origin[0], pc.y + o.margin + origin[1]);
    let w = l.print_box[pc.piece].1[0];
    match &l.labels[pc.piece] {
        None => ((x, y), None),
        Some(Lab { spot: Some((sx, sy)), size, .. }) => {
            if pc.rot {
                ((x, y), Some((x + sy, y + w - sx - size[0])))
            } else {
                ((x, y), Some((x + sx, y + sy)))
            }
        }
        Some(Lab { spot: None, size, .. }) => {
            let iw = l.item[pc.piece].0;
            if pc.rot {
                ((x + LABEL_STRIP, y + iw - w), Some((x, y + iw - size[0])))
            } else {
                ((x, y + LABEL_STRIP), Some((x, y)))
            }
        }
    }
}

/// The 3MF objects of one plate (pieces and their labels), shifted by `sh`.
fn plate_objs<'a>(l: &'a Layout, parts: &[Part], o: &Opts, b: &Bed, pl: &[crate::pack::Place], plate: usize, sh: (f64, f64)) -> Vec<crate::threemf::Obj<'a>> {
    pl.iter().flat_map(|pc| {
        let p = &parts[pc.piece];
        let (mn, sz) = l.print_box[pc.piece];
        let ((px, py), lab) = place(l, o, b.origin, pc);
        let ((px, py), lab) = ((px + sh.0, py + sh.1), lab.map(|(lx, ly)| (lx + sh.0, ly + sh.1)));
        let (w, d) = if pc.rot { (sz[1], sz[0]) } else { (sz[0], sz[1]) };
        let mut v = vec![crate::threemf::Obj { name: p.name.clone(), tris: &l.print_tris[pc.piece], min: mn, size: sz, x: px, y: py, rot: pc.rot, plate,
            settings: piece_settings(edge_distance([px, py], [w, d], b.bed, b.origin), p.needs_support) }];
        if let (Some((lx, ly)), Some(lb)) = (lab, &l.labels[pc.piece]) {
            // one layer of text: no brim, nothing to support
            v.push(crate::threemf::Obj { name: format!("{} label", p.name.split('_').next().unwrap()), tris: &lb.tris, min: [0.0; 3],
                size: [lb.size[0], lb.size[1], crate::plates::LABEL_H], x: lx, y: ly, rot: pc.rot, plate,
                settings: vec![("brim_type", "no_brim".into()), ("enable_support", "0".into())] });
        }
        v
    }).collect()
}

/// Plates laid out and centred: what the 3MF files are written from.
pub(super) struct PlateSet {
    pub layout: Layout,
    pub shift: Vec<(f64, f64)>,
}

/// plates/plate_NN.stl (centred on the bed), the bed edge warning and the parts list.
pub(super) fn write_plates(layout: Layout, parts: &mut [Part], piece_tris: &[Vec<Tri>], grid: &Grid, o: &Opts, b: &Bed, rep: &mut Map<String, Value>, sink: &mut dyn Sink, log: &mut dyn FnMut(&str)) -> Result<PlateSet, String> {
    let (bed, origin) = (b.bed, b.origin);
    let whole = &grid.whole;
    let l = &layout;
    let plates = &l.plates;
    let mut edge: Vec<(usize, f64)> = vec![];
    // each plate's pieces are centred in the free bed, away from the edges where they can be
    let mut shift: Vec<(f64, f64)> = vec![];
    for (pi, pl) in plates.iter().enumerate() {
        let mut tris: Vec<Tri> = vec![];
        let mut ranges = vec![];
        for pc in pl {
            let (mn, sz) = l.print_box[pc.piece];
            let ((ox, oy), _) = place(l, o, origin, pc);
            ranges.push((pc.piece, tris.len(), l.print_tris[pc.piece].len()));
            for t in &l.print_tris[pc.piece] {
                tris.push(t.map(|v| {
                    let q = [v[0] as f64 - mn[0], v[1] as f64 - mn[1], v[2] as f64 - mn[2]];
                    let q = if pc.rot { [q[1], sz[0] - q[0], q[2]] } else { q };
                    [(q[0] + ox) as f32, (q[1] + oy) as f32, q[2] as f32]
                }));
            }
        }
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for v in tris.iter().flatten() {
            for d in 0..2 {
                lo[d] = lo[d].min(v[d] as f64);
                hi[d] = hi[d].max(v[d] as f64);
            }
        }
        // labels in a strip in front of a piece lie outside it
        for pc in pl {
            if let (((_, _), Some((lx, ly))), Some(lb)) = (place(l, o, origin, pc), &l.labels[pc.piece]) {
                let (w, d) = if pc.rot { (lb.size[1], lb.size[0]) } else { (lb.size[0], lb.size[1]) };
                lo = [lo[0].min(lx), lo[1].min(ly)];
                hi = [hi[0].max(lx + w), hi[1].max(ly + d)];
            }
        }
        // half the slack on each side; never past the margin it was packed in
        let sh: Vec<f64> = (0..2).map(|d| (((origin[d] + bed[d] - hi[d]) - (lo[d] - origin[d])) / 2.0).max(0.0)).collect();
        for v in tris.iter_mut().flatten() {
            v[0] += sh[0] as f32;
            v[1] += sh[1] as f32;
        }
        shift.push((sh[0], sh[1]));
        // distance from the plate's pieces to the usable bed edge
        let (lo, hi) = ([lo[0] + sh[0], lo[1] + sh[1]], [hi[0] + sh[0], hi[1] + sh[1]]);
        let e = (lo[0] - origin[0]).min(lo[1] - origin[1]).min(origin[0] + bed[0] - hi[0]).min(origin[1] + bed[1] - hi[1]);
        if e < EDGE_SAFE - 0.05 {
            edge.push((pi + 1, e));
        }
        sink.put(&format!("plates/plate_{:02}.stl", pi + 1), stl_bytes(&tris))?;
        // the plate labels for a 3D view, placed as in the 3MF (turned with their piece)
        let mut lt: Vec<Tri> = vec![];
        for pc in pl {
            if let (((_, _), Some((lx, ly))), Some(lb)) = (place(l, o, origin, pc), &l.labels[pc.piece]) {
                lt.extend(lb.tris.iter().map(|t| t.map(|v| {
                    let q = if pc.rot { [v[1] as f64, lb.size[0] - v[0] as f64] } else { [v[0] as f64, v[1] as f64] };
                    [(q[0] + lx + sh[0]) as f32, (q[1] + ly + sh[1]) as f32, v[2]]
                })));
            }
        }
        if !lt.is_empty() {
            sink.view(&format!("plates/plate_{:02}_labels.stl", pi + 1), stl_bytes(&lt));
        }
        for pc in pl {
            parts[pc.piece].plate = pi + 1;
        }
        for (i, first, n) in ranges {
            parts[i].plate_tris = (first, n);
        }
    }
    if !edge.is_empty() {
        let min = edge.iter().map(|e| e.1).fold(f64::MAX, f64::min).max(0.0);
        let list: Vec<String> = edge.iter().map(|e| e.0.to_string()).collect();
        let m = format!("pieces on {} of {} plates (plate {}) come within {:.1} mm of the bed edge: the 3MF files set \
            a narrower brim for them (at most {:.1} mm); in another slicer keep the brim that narrow, or set the brim margin \
            to {} mm (CLI --margin {}), which may split more pieces",
            edge.len(), plates.len(), list.join(", "), min, (min - 0.5).max(0.0), g(EDGE_SAFE), g(EDGE_SAFE));
        warn(rep, log, "brim", &m);
        rep.insert("edge_warning".into(), json!({"plates": edge.iter().map(|e| e.0).collect::<Vec<_>>(), "min_edge_mm": r1(min), "message": m,
            "edge_mm": edge.iter().map(|e| r1(e.1.max(0.0))).collect::<Vec<_>>()}));
    }
    rep.insert("plates".into(), json!(plates.len()));
    log(&format!("{} pieces on {} plate(s)", parts.len(), plates.len()));
    rep.insert("parts".into(), json!(parts.iter().map(|p| json!({
        "name": p.name, "cell": p.cell, "tris": piece_tris[p.id].len(), "min": p.min, "size": p.size, "plate": p.plate, "plate_tris": [p.plate_tris.0, p.plate_tris.1],
        "print_pose": p.pose.name(), "plate_turn_deg": whole[p.cell[2]].unwrap_or(0.0), "support_mm2": if o.optimise_plates { json!({"printed": p.support.0.round(), "upright": p.support.1.round()}) } else { Value::Null },
    })).collect::<Vec<_>>()));
    Ok(PlateSet { shift, layout })
}

/// Distance (mm) from a footprint at `at` of size `wd` to the edge of the usable bed.
fn edge_distance(at: [f64; 2], wd: [f64; 2], bed: [f64; 3], origin: [f64; 2]) -> f64 {
    (at[0] - origin[0]).min(at[1] - origin[1]).min(origin[0] + bed[0] - at[0] - wd[0]).min(origin[1] + bed[1] - at[1] - wd[1])
}

/// How far the printer preset's auto brim can reach, mm: OrcaSlicer 2.5.3 gave a 188 mm tall
/// piece a brim of about 10 mm (Tested, Bambu Lab P1S preset).
const AUTO_BRIM_REACH: f64 = 10.0;
/// Width of the brim set for a piece near the edge, at most (Orca's default brim width), mm.
const BRIM_MAX: f64 = 5.0;

/// Per-object settings for a piece: brim by its distance to the edge, supports on when it
/// carries floating slivers.
fn piece_settings(e: f64, support: bool) -> Vec<(&'static str, String)> {
    let mut s = brim_settings(e);
    if support {
        s.push(("enable_support", "1".into()));
    }
    s
}

/// Per-object brim for a piece `e` mm from the bed edge: none set (the preset's auto brim)
/// when even a wide auto brim stays on the bed; else an outer brim up to BRIM_MAX that
/// stays 0.5 mm inside the bed, or no brim when that would be under 1 mm.
fn brim_settings(e: f64) -> Vec<(&'static str, String)> {
    if e >= AUTO_BRIM_REACH {
        return vec![];
    }
    let w = (((e - 0.5) * 10.0).floor() / 10.0).min(BRIM_MAX);
    if w < 1.0 {
        vec![("brim_type", "no_brim".into())]
    } else {
        vec![("brim_type", "outer_only".into()), ("brim_width", render::g(w))]
    }
}

/// plates/plate_NN.3mf and, with a real printer, the all-plates project. Stops between
/// files when the run is cancelled.
pub(super) fn write_3mf(ps: &PlateSet, parts: &[Part], o: &Opts, b: &Bed, prn: Option<&crate::printers::Printer>, input_name: &str, sink: &mut dyn Sink, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    if !o.threemf {
        return Ok(());
    }
    let l = &ps.layout;
    let plates = &l.plates;
    // progress in triangles written: every piece goes into its plate's file, and again into
    // the project with a real printer
    let tris: usize = l.print_tris.iter().map(|t| t.len()).sum();
    crate::progress::start(crate::progress::FILES, tris * if prn.is_some() { 2 } else { 1 });
    // plate files in parallel, a few at a time (a cancel is seen between batches)
    use rayon::prelude::*;
    let idx: Vec<usize> = (0..plates.len()).collect();
    for batch in idx.chunks(8) {
        check(sink)?;
        let files: Vec<Vec<u8>> = batch.par_iter().map(|&pi| {
            let objs = plate_objs(l, parts, o, b, &plates[pi], pi + 1, ps.shift[pi]);
            crate::threemf::plate_3mf(&objs, &format!("{input_name} plate {}", pi + 1))
        }).collect();
        for (&pi, f) in batch.iter().zip(files) {
            sink.put(&format!("plates/plate_{:02}.3mf", pi + 1), f)?;
        }
    }
    if let (true, Some(p)) = (o.threemf, prn) {
        // slicers crash on projects with more than MAX_PLATES plates: split
        let max = crate::threemf::MAX_PLATES;
        let mut names = vec![];
        for (ci, chunk) in plates.chunks(max).enumerate() {
            let first = ci * max + 1;
            let objs: Vec<crate::threemf::Obj> = chunk.iter().enumerate().flat_map(|(pi, pl)| plate_objs(l, parts, o, b, pl, pi + 1, ps.shift[ci * max + pi])).collect();
            let name = if plates.len() <= max {
                "all_plates_orca_bambu.3mf".to_string()
            } else {
                format!("all_plates_orca_bambu_{:02}-{:02}.3mf", first, first + chunk.len() - 1)
            };
            check(sink)?;
            sink.put(&name, crate::threemf::project_3mf(&objs, chunk.len(), first, p, input_name))?;
            names.push(name);
        }
        log(&format!("3MF: plates/plate_NN.3mf (any slicer) and {} ({} plates, {} in OrcaSlicer / Bambu Studio)", names.join(", "), plates.len(), p.model));
        if names.len() > 1 {
            log(&format!("{} plates: split over {} project files, since Bambu Studio and OrcaSlicer crash on more than {max} plates in one", plates.len(), names.len()));
        }
    } else if o.threemf {
        log("3MF: plates/plate_NN.3mf (any slicer); no all-plates project for a generic bed (choose a real printer for it)");
    }
    Ok(())
}

/// assembly.png and exploded.png.
pub(super) fn write_images(parts: &[Part], piece_tris: &[Vec<Tri>], size: [f64; 3], o: &Opts, sink: &mut dyn Sink, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    let views: Vec<PieceView> = parts.iter().map(|p| PieceView {
        label: p.name.split('_').next().unwrap().to_string(),
        plate: p.plate,
        cell: p.cell,
        min: p.min,
        size: p.size,
        tris: &piece_tris[p.id],
    }).collect();
    sink.put("assembly.png", render::assembly_map(&views, size, o.scale).png())?;
    if o.exploded {
        sink.put("exploded.png", render::exploded_view(&views, o.labels, o.floors > 0).png())?;
        log("exploded view: exploded.png");
    }
    if !o.render.is_empty() {
        let (names, view) = o.render.split_once('@').unwrap_or((&o.render, ""));
        let names: Vec<String> = names.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        let v: Vec<f64> = view.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        let (az, el) = (v.first().copied().unwrap_or(-35.0), v.get(1).copied().unwrap_or(30.0));
        let path = format!("render_{}.png", names.join("-"));
        sink.put(&path, render::pieces_view(&views, &names, o.floors > 0, az, el, 1600, 1100).png())?;
        log(&format!("render: {path}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brim_fits_the_space_to_the_edge() {
        // room for any auto brim: the preset decides
        assert!(brim_settings(12.0).is_empty());
        // near the edge: an outer brim 0.5 mm short of it, at most BRIM_MAX
        assert_eq!(brim_settings(3.2), vec![("brim_type", "outer_only".to_string()), ("brim_width", "2.7".to_string())]);
        assert_eq!(brim_settings(8.0)[1].1, "5");
        // under 1 mm of brim: none
        assert_eq!(brim_settings(1.2), vec![("brim_type", "no_brim".to_string())]);
        // supports on for a piece carrying slivers
        assert!(piece_settings(12.0, true).contains(&("enable_support", "1".to_string())));
    }
}

/// cleaned.stl (Clean): the cleaned model at print size as placed on the bed, its flat faces
/// merged element by element when merge_flat is on.
pub(super) fn write_cleaned(model: &Model, o: &Opts, rep: &mut Map<String, Value>, sink: &mut dyn Sink, log: &mut dyn FnMut(&str)) -> Result<(), String> {
    let mesh = Mesh { p: model.pv.iter().map(|q| q.map(|x| x as f32)).collect(), f: model.f.clone() };
    let starts: Vec<u32> = model.est.iter().map(|&x| x as u32).collect();
    let (mesh, _) = if o.merge_flat {
        super::merge_flat::merge_elements(&mesh, &starts, 1.0, false, "merge_flat_cleaned", rep, log)
    } else {
        (mesh, starts)
    };
    let tris: Vec<Tri> = mesh.f.iter().filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).map(|t| t.map(|v| mesh.p[v as usize])).collect();
    log(&format!("cleaned.stl: the cleaned model at 1:{}, {} triangles", g(o.scale), tris.len()));
    rep.insert("cleaned_triangles".into(), json!(tris.len()));
    sink.put("cleaned.stl", stl_bytes(&tris))
}
