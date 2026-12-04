//! Stage 4, plates: each piece as printed (whole levels turned, posed when optimising),
//! its plate label, and packing onto plates (boxes, by height, or by outline).

use super::*;
use super::output::Part;
use crate::plates::{label_tris, LABEL_STRIP};

/// A plate label: the piece name one layer high.
pub(super) struct Lab {
    pub tris: Vec<Tri>,
    pub size: [f64; 2],
    /// Some(spot from the piece box's min corner) inside the box; None: strip in front
    pub spot: Option<(f64, f64)>,
}

/// Pieces as printed and their plates.
pub(super) struct Layout {
    pub print_tris: Vec<Vec<Tri>>,
    /// min corner and size of each printed piece
    pub print_box: Vec<([f64; 3], [f64; 3])>,
    pub labels: Vec<Option<Lab>>,
    /// footprint and height the packer reserved: the piece, plus a label strip when used
    pub item: Vec<(f64, f64, f64)>,
    pub plates: Vec<Vec<crate::pack::Place>>,
}

pub(super) fn plates(parts: &mut [Part], piece_tris: &[Vec<Tri>], grid: &Grid, o: &Opts, b: &Bed, rep: &mut Map<String, Value>, log: &mut dyn FnMut(&str)) -> Layout {
    let Bed { bx, by, by_cut, bz, .. } = *b;
    let whole = &grid.whole;
    // posing and labels per piece, then packing
    crate::progress::start(crate::progress::PLATES, 2 * parts.len() + 1);
    let mut print_tris: Vec<Vec<Tri>> = vec![];
    let mut print_box: Vec<([f64; 3], [f64; 3])> = vec![];
    // whole levels that only fit turned in plan are turned before posing and packing
    let base_tris: Vec<Vec<Tri>> = parts.iter().map(|p| match whole[p.cell[2]] {
        Some(a) if a != 0.0 => crate::plates::turned(&piece_tris[p.id], a),
        _ => piece_tris[p.id].clone(),
    }).collect();
    let base_size: Vec<[f64; 3]> = base_tris.iter().map(|t| {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for v in t.iter().flatten() {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k] as f64);
                hi[k] = hi[k].max(v[k] as f64);
            }
        }
        [0, 1, 2].map(|k| hi[k] - lo[k])
    }).collect();
    if o.optimise_plates {
        let picks: Vec<_> = base_tris.par_iter().map(|t| {
            crate::progress::add(1);
            let up = crate::plates::pose_stats(t, crate::plates::Pose::Upright, o.overhang_deg);
            if o.lay_down { crate::plates::choose_pose(t, [bx, by_cut, bz], o.overhang_deg) } else { (up, up) }
        }).collect();
        let (mut n_turned, mut s_up, mut s_best) = (0, 0.0, 0.0);
        for (p, (best, up)) in parts.iter_mut().zip(&picks) {
            p.pose = best.pose;
            p.support = (best.support, up.support);
            n_turned += (best.pose != crate::plates::Pose::Upright) as usize;
            s_up += up.support;
            s_best += best.support;
        }
        for (p, t) in parts.iter().zip(&base_tris) {
            print_tris.push(crate::plates::posed(t, p.pose));
        }
        log(&format!("plate optimisation: {n_turned} of {} pieces turned to need less support; overhangs over {} deg: {:.0} cm2 upright, {:.0} cm2 as printed",
            parts.len(), g(o.overhang_deg), s_up / 100.0, s_best / 100.0));
        rep.insert("plate_optimisation".into(), json!({"overhang_deg": o.overhang_deg, "lay_down": o.lay_down, "pieces_turned": n_turned,
            "support_cm2_upright": (s_up / 10.0).round() / 10.0, "support_cm2_printed": (s_best / 10.0).round() / 10.0}));
    } else {
        print_tris = base_tris;
    }
    // exact bounds (not the rounded report sizes): a turned piece is placed by its size
    for t in &print_tris {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for tri in t {
            for v in tri {
                for k in 0..3 {
                    lo[k] = lo[k].min(v[k] as f64);
                    hi[k] = hi[k].max(v[k] as f64);
                }
            }
        }
        print_box.push((lo, [0, 1, 2].map(|k| hi[k] - lo[k])));
    }
    // plate labels (3MF only): the piece name, one layer high, in a free spot inside the
    // piece's own box seen from above (an L, a courtyard, the corners of a turned level),
    // else in a strip in front of the piece that the packer keeps free; else none
    let labels: Vec<Option<Lab>> = parts.par_iter().zip(&print_tris).zip(&print_box).map(|((p, pt), b)| {
        crate::progress::add(1);
        if !(o.plate_labels && o.threemf) {
            return None;
        }
        // a piece printed with supports (it carries floating slivers) gets no label: Orca
        // finds G-code conflicts between its supports and a label even 8 mm away (Tested)
        if p.needs_support {
            return None;
        }
        let (t, ls) = label_tris(p.name.split('_').next().unwrap());
        if let Some((sx, sy, turned)) = crate::plates::label_spot(pt, ls) {
            if !turned {
                return Some(Lab { tris: t, size: ls, spot: Some((sx, sy)) });
            }
            // text turned 90 degrees, moved back to the origin
            let t = crate::plates::turned(&t, 90.0);
            let (mx, my) = t.iter().flatten().fold((f32::INFINITY, f32::INFINITY), |a, v| (a.0.min(v[0]), a.1.min(v[1])));
            let t: Vec<Tri> = t.iter().map(|q| q.map(|v| [v[0] - mx, v[1] - my, v[2]])).collect();
            return Some(Lab { tris: t, size: [ls[1], ls[0]], spot: Some((sx, sy)) });
        }
        let (w, d) = (b.1[0].max(ls[0]), b.1[1] + LABEL_STRIP);
        ((w <= bx && d <= by) || (d <= bx && w <= by)).then_some(Lab { tris: t, size: ls, spot: None })
    }).collect();
    if o.plate_labels && o.threemf {
        let n = labels.iter().filter(|l| l.is_some()).count();
        let inside = labels.iter().flatten().filter(|l| l.spot.is_some()).count();
        log(&format!("plate labels: {n} of {} pieces labelled on the plate (3MF), {inside} inside the piece's own box, {} in a strip in front{}", parts.len(), n - inside,
            if n < parts.len() { "; the others leave no room for a label" } else { "" }));
        if n < parts.len() {
            let sup = parts.iter().filter(|p| p.needs_support).count();
            let room = "no free spot in their box and no room for a strip in front";
            let why = match sup {
                0 => format!(": {room}"),
                s if s == parts.len() - n => ": they print with supports, which would clash with a label".to_string(),
                s => format!(" ({s} print with supports, which would clash with a label; the others have {room})"),
            };
            warn(rep, log, "labels", &format!("{} of {} pieces get no plate label{why}", parts.len() - n, parts.len()));
        }
        rep.insert("plate_labels".into(), json!({"labelled": n, "pieces": parts.len(), "inside": inside}));
    }
    // footprint the packer reserves: the piece, plus the label strip in front when used
    let item: Vec<(f64, f64, f64)> = print_box.iter().zip(&labels).map(|(b, l)| match l {
        Some(Lab { spot: None, size, .. }) => (b.1[0].max(size[0]), b.1[1] + LABEL_STRIP, b.1[2]),
        _ => (b.1[0], b.1[1], b.1[2]),
    }).collect();
    let mut plates = if o.optimise_plates {
        let pl = crate::pack::by_height(&item, bx, by, crate::pack::GAP);
        // the same packer with every piece upright, so the support / plates trade-off is visible
        let up = crate::pack::by_height(&base_size.iter().zip(&labels).map(|(p, l)| match l {
            Some(Lab { spot: None, size, .. }) => (p[0].max(size[0]), p[1] + LABEL_STRIP, p[2]),
            _ => (p[0], p[1], p[2]),
        }).collect::<Vec<_>>(), bx, by, crate::pack::GAP).len();
        if let Some(j) = rep.get_mut("plate_optimisation") {
            j["plates"] = json!(pl.len());
            j["plates_all_upright"] = json!(up);
        }
        if up != pl.len() {
            log(&format!("plate optimisation: {} plates as posed; all upright would need {up} (with more supports; --keep-upright)", pl.len()));
        }
        pl
    } else {
        crate::pack::shelf(&item.iter().map(|i| (i.0, i.1)).collect::<Vec<_>>(), bx, by)
    };
    // outline packing: each piece's shadow from above (label included) packed on plate
    // bitmaps, quarter turns allowed; used when it needs fewer plates than the boxes
    let (mut print_tris, mut print_box, mut labels) = (print_tris, print_box, labels);
    {
        let items: Vec<(Vec<Tri>, f64)> = print_tris.iter().zip(&print_box).zip(&labels).map(|((t, b), l)| {
            let off = |dy: f64| move |q: &Tri| q.map(|v| [v[0] - b.0[0] as f32, v[1] - b.0[1] as f32 + dy as f32, v[2] - b.0[2] as f32]);
            let mut it: Vec<Tri> = match l {
                Some(Lab { spot: None, .. }) => t.iter().map(off(LABEL_STRIP)).collect(),
                _ => t.iter().map(off(0.0)).collect(),
            };
            match l {
                Some(Lab { spot: Some((sx, sy)), tris, .. }) => it.extend(tris.iter().map(|q| q.map(|v| [v[0] + *sx as f32, v[1] + *sy as f32, v[2]]))),
                Some(Lab { spot: None, tris, .. }) => it.extend(tris.iter().cloned()),
                None => {}
            }
            (it, b.1[2])
        }).collect();
        // tallest first; and in piece order (first plate with room, or only the newest plate)
        // so consecutive pieces share plates. Fewest plates wins, then fewest gaps in the
        // piece numbers on a plate; plate optimisation keeps its order (similar heights)
        use crate::pack::Order;
        let orders: &[Order] = if o.optimise_plates { &[Order::Tallest] } else { &[Order::Tallest, Order::InOrder, Order::Sequential] };
        let packs = crate::pack::outline_orders(&items, bx, by, crate::pack::GAP, orders);
        let gaps = |p: &[Vec<usize>]| crate::pack::number_gaps(p);
        let ids = |p: &Vec<Vec<(usize, f64, f64, u8)>>| p.iter().map(|pl| pl.iter().map(|x| x.0).collect()).collect::<Vec<Vec<usize>>>();
        let boxes: Vec<Vec<usize>> = plates.iter().map(|pl| pl.iter().map(|x| x.piece).collect()).collect();
        // candidates: (plates, gaps, which); boxes first so a tie keeps them
        let mut cand = vec![(plates.len(), gaps(&boxes), usize::MAX)];
        for (k, p) in packs.iter().enumerate() {
            cand.push((p.len(), gaps(&ids(p)), k));
        }
        let pick = cand.iter().min_by_key(|c| (c.0, c.1)).unwrap().2;
        let name = |k: usize| if k == usize::MAX { "boxes" } else { match orders[k] { Order::Tallest => "outline", Order::InOrder => "outline, in piece order", Order::Sequential => "outline, piece runs" } };
        log(&format!("plate packing: {} plates by boxes, {} by outline{}; used: {} ({} gaps in piece numbers on plates)", plates.len(), packs[0].len(),
            packs.iter().skip(1).zip(orders.iter().skip(1)).map(|(p, o)| format!(", {} {}", p.len(), if *o == Order::InOrder { "in piece order" } else { "as piece runs" })).collect::<String>(),
            name(pick), cand.iter().find(|c| c.2 == pick).unwrap().1));
        rep.insert("packing".into(), json!({"by_outline": packs[0].len(), "by_boxes": plates.len(), "used": name(pick)}));
        let in_order = pick != usize::MAX;
        let nested = if in_order { packs.into_iter().nth(pick).unwrap() } else { vec![] };
        if in_order {
            let mut new_plates = vec![];
            for pl in &nested {
                let mut v = vec![];
                for &(i, x, y, k) in pl {
                    // turn piece and label together, then split them again
                    let n = print_tris[i].len();
                    let all = crate::pack::quarter(&items[i].0, k);
                    let (pt, lt) = (all[..n].to_vec(), all[n..].to_vec());
                    let mut hi = [0f64; 3];
                    for q in all.iter().flatten() {
                        for d in 0..3 {
                            hi[d] = hi[d].max(q[d] as f64);
                        }
                    }
                    print_tris[i] = pt;
                    print_box[i] = ([0.0; 3], hi);
                    if let Some(l) = labels[i].as_mut() {
                        l.tris = lt;
                        l.spot = Some((0.0, 0.0));
                    }
                    v.push(crate::pack::Place { piece: i, x, y, rot: false });
                }
                new_plates.push(v);
            }
            plates = new_plates;
        }
    }
    // plates in piece order: each plate's pieces ascending, plates by their lowest piece, so
    // plate 1 carries P01 and the numbers rise together (packing itself is unchanged)
    for pl in plates.iter_mut() {
        pl.sort_by_key(|pc| pc.piece);
    }
    plates.sort_by_key(|pl| pl.first().map_or(usize::MAX, |pc| pc.piece));
    Layout { print_tris, print_box, labels, item, plates }
}
